//! Several ceiling panels at once: laying them out as an even grid ([`arrange_grid`]), and
//! finding the ceiling panels of a layout and the middle of a set of objects.

use crate::planner::{Layout, RoomObject};
use crate::room::RoomDims;

/// How [`arrange_grid`] lays the panels out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridOptions {
    /// Rows asked for. The panels in a row (columns) follow from the count; rows left empty by
    /// that are not kept.
    pub rows: usize,
    /// Space between neighbouring panels, m (0 = edge to edge).
    pub spacing_m: f64,
    /// Every panel's long side runs along the room's length (else along its width).
    pub long_side_along_length: bool,
    /// Where the middle of the grid should be, m: `(x, y)`.
    pub centre: (f64, f64),
}

/// Why [`arrange_grid`] gave no grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridError {
    /// Fewer than two panels.
    TooFewPanels,
    /// One of the objects is not a ceiling panel (or an index is out of range or repeated).
    NotCeilingPanels,
    /// The grid does not fit inside the room wherever it is put.
    DoesNotFit,
}

impl GridError {
    /// A short note for the user.
    pub const fn message(self) -> &'static str {
        match self {
            GridError::TooFewPanels => "Select two or more ceiling panels.",
            GridError::NotCeilingPanels => "Only ceiling panels can be arranged as a grid.",
            GridError::DoesNotFit => "This grid does not fit in the room. Try more or fewer rows, or less spacing.",
        }
    }
}

/// A grid of ceiling panels ([`arrange_grid`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CeilingGrid {
    /// The panels in the order they were given, each with its new place and size.
    pub panels: Vec<RoomObject>,
    /// The middle of the grid, m: the centre asked for, or the nearest point where the grid fits.
    pub centre: (f64, f64),
    /// Rows in use, and panels in a full row.
    pub rows: usize,
    pub columns: usize,
}

/// Rows in use and panels in a full row for `count` panels in `rows` rows asked for: the columns
/// are the fewest that hold them all, and rows that would then stay empty are left out.
pub fn grid_shape(count: usize, rows: usize) -> (usize, usize) {
    if count == 0 {
        return (0, 0);
    }
    let rows = rows.clamp(1, count);
    let columns = count.div_ceil(rows);
    (count.div_ceil(columns), columns)
}

/// Lay the ceiling panels `panels` out as an even grid in `room`. Each gets the size of the
/// first one, turned as `opts` says. The rows run across the room's width and follow one another
/// along its length, filled in the order the panels are given; a last row that is not full is
/// centred. The grid is centred on `opts.centre`, or, where it does not fit inside the room's
/// outline there, on the nearest point where every panel does. Nothing but each panel's place and
/// size changes.
pub fn arrange_grid(room: RoomDims, panels: &[RoomObject], opts: GridOptions) -> Result<CeilingGrid, GridError> {
    if panels.len() < 2 {
        return Err(GridError::TooFewPanels);
    }
    if panels.iter().any(|p| !p.is_ceiling_panel()) {
        return Err(GridError::NotCeilingPanels);
    }
    let first = panels[0];
    let (short, long) = (first.w.min(first.d), first.w.max(first.d));
    if !(short.is_finite() && long.is_finite() && short > 0.0) {
        return Err(GridError::DoesNotFit);
    }
    let (w, d) = if opts.long_side_along_length { (short, long) } else { (long, short) };
    if opts.spacing_m.is_infinite() && opts.spacing_m > 0.0 {
        return Err(GridError::DoesNotFit);
    }
    let gap = if opts.spacing_m.is_finite() { opts.spacing_m.max(0.0) } else { 0.0 };
    let (rows, columns) = grid_shape(panels.len(), opts.rows);
    let (step_x, step_y) = (w + gap, d + gap);
    let total_d = rows as f64 * d + (rows - 1) as f64 * gap;
    let max_row_w = columns as f64 * w + (columns - 1) as f64 * gap;
    if !(step_x.is_finite() && step_y.is_finite() && total_d.is_finite() && max_row_w.is_finite())
        || max_row_w > room.width + FIT_TOL_M
        || total_d > room.length + FIT_TOL_M
    {
        return Err(GridError::DoesNotFit);
    }
    // Each panel's left-front corner, measured from the middle of the grid.
    let offsets: Vec<(f64, f64)> = (0..panels.len())
        .map(|i| {
            let (row, col) = (i / columns, i % columns);
            let in_row = if row + 1 == rows { panels.len() - row * columns } else { columns };
            let row_w = in_row as f64 * w + (in_row - 1) as f64 * gap;
            (-0.5 * row_w + col as f64 * step_x, -0.5 * total_d + row as f64 * step_y)
        })
        .collect();

    // Where the middle of the grid can be: for each panel, one rectangle of places per part of
    // the room it can lie in; every panel has to be in one of its own.
    let bars = room.rect_bars();
    let mut places: Vec<[f64; 4]> = vec![[f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY]];
    for &(ox, oy) in &offsets {
        let mut next: Vec<[f64; 4]> = Vec::new();
        for &[bx0, by0, bx1, by1] in &bars {
            let own = [bx0 - ox, by0 - oy, bx1 - ox - w, by1 - oy - d];
            for p in &places {
                let both = [p[0].max(own[0]), p[1].max(own[1]), p[2].min(own[2]), p[3].min(own[3])];
                if both[0] > both[2] + FIT_TOL_M || both[1] > both[3] + FIT_TOL_M {
                    continue;
                }
                let inside = |a: &[f64; 4], b: &[f64; 4]| a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3];
                if next.iter().any(|n| inside(&both, n)) {
                    continue;
                }
                next.retain(|n| !inside(n, &both));
                next.push(both);
            }
        }
        if next.is_empty() {
            return Err(GridError::DoesNotFit);
        }
        places = next;
    }

    let (cx, cy) = opts.centre;
    let (cx, cy) = (if cx.is_finite() { cx } else { 0.0 }, if cy.is_finite() { cy } else { 0.0 });
    // The nearest place to the centre asked for. (A place can be a hair narrower than nothing.)
    let nearest = |p: &[f64; 4]| {
        let x = if p[0] > p[2] { 0.5 * (p[0] + p[2]) } else { cx.clamp(p[0], p[2]) };
        let y = if p[1] > p[3] { 0.5 * (p[1] + p[3]) } else { cy.clamp(p[1], p[3]) };
        (x, y)
    };
    let dist2 = |(x, y): (f64, f64)| (x - cx).powi(2) + (y - cy).powi(2);
    let centre =
        places.iter().map(nearest).min_by(|a, b| dist2(*a).total_cmp(&dist2(*b))).ok_or(GridError::DoesNotFit)?;
    let panels = panels.iter().zip(&offsets).map(|(p, &(ox, oy))| RoomObject {
        x: centre.0 + ox,
        y: centre.1 + oy,
        w,
        d,
        angle_deg: 0.0,
        ..*p
    });
    Ok(CeilingGrid { panels: panels.collect(), centre, rows, columns })
}

/// How far a panel may reach past the room's outline and still count as inside it, m.
const FIT_TOL_M: f64 = 1e-9;

impl Layout {
    /// The ceiling panels' indices in [`Layout::objects`], disabled ones included.
    pub fn ceiling_panel_indices(&self) -> Vec<usize> {
        self.objects.iter().enumerate().filter(|(_, o)| o.is_ceiling_panel()).map(|(k, _)| k).collect()
    }

    /// The middle of the rectangle around the objects at `indices`, m; `None` when none of them
    /// is in the layout.
    pub fn objects_centre(&self, indices: &[usize]) -> Option<(f64, f64)> {
        let mut bounds: Option<[f64; 4]> = None;
        for o in indices.iter().filter_map(|&k| self.objects.get(k)) {
            let [x0, y0, x1, y1] = o.obb_aabb();
            let b = bounds.get_or_insert([x0, y0, x1, y1]);
            *b = [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)];
        }
        bounds.map(|b| (0.5 * (b[0] + b[2]), 0.5 * (b[1] + b[3])))
    }

    /// Lay the ceiling panels at `indices` out as a grid ([`arrange_grid`]), in the order the
    /// indices are given. Returns the middle of the grid; on an error nothing changes.
    pub fn arrange_ceiling_panels(&mut self, indices: &[usize], opts: GridOptions) -> Result<(f64, f64), GridError> {
        let panels = self.objects_at(indices).ok_or(GridError::NotCeilingPanels)?;
        let grid = arrange_grid(self.room, &panels, opts)?;
        for (&k, p) in indices.iter().zip(grid.panels) {
            self.objects[k] = p;
        }
        Ok(grid.centre)
    }
}

#[cfg(test)]
#[path = "ceiling_grid_tests.rs"]
mod tests;
