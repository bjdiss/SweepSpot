//! A wall panel standing off its wall by an air gap ([`RoomObject::air_gap`]), and a panel
//! hanging under the ceiling ([`RoomObject::mount`]).
//!
//! The object's footprint stays where the panel is mounted, flush against its backing wall, so
//! that everything that asks "is it on a wall" keeps working on the footprint. Where the panel
//! then stands, the space it takes up, and how the gap changes its absorption are all worked out
//! here ([`mounting`]).
//!
//! The gap lowers the frequency at which the panel absorbs bass: with a panel `t` thick and a
//! gap `g`, the bass curve of the flush panel is shifted down by the factor `t / (t + g/2)`
//! ([`gap_frequency_scale`]).
//!
//! A ceiling panel lies flat under the lowest point of the ceiling over it, its top face the
//! air gap below that. It may hang over furniture, the seat and the speakers: it takes up no
//! floor, only the space from the ceiling down to its underside.

use crate::acoustics::{Material, BANDS_HZ};
use crate::panel_type::{panel_type_of, PanelType, PANEL_TYPE_ALPHA_LIMIT};
use crate::planner::{RoomObject, Wall, AIR_GAP_MAX_M};
use crate::room::{RoomDims, SlopeWall};
use crate::treatment::{
    flush_wall_coords, lf_alpha, lf_alpha_typed, material_of, treatment_box, z_bounds, WALL_FLUSH_M,
};

/// A 3D box `(lo, hi)`.
pub type Box3 = ([f64; 3], [f64; 3]);

/// How many of the octave bands ([`BANDS_HZ`]) an air gap changes: 125 Hz and 250 Hz.
const GAP_BANDS: usize = 2;

/// Where a treatment piece is mounted and the space it takes up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mounting {
    /// The wall a wall panel is mounted on: the one its broad face is parallel to and flush
    /// with. `None` for a panel standing free in the room, for a soffit, and for a ceiling panel
    /// (see `ceiling`).
    pub backing: Option<Wall>,
    /// The piece is a ceiling panel: the ceiling is what it is mounted on.
    pub ceiling: bool,
    /// The air gap in effect, m: [`RoomObject::air_gap`] kept in its range and short of pushing
    /// the panel out of the room; 0 without a backing wall. Under the ceiling, short of bringing
    /// the underside below [`CEILING_PANEL_MIN_UNDERSIDE_M`].
    pub gap: f64,
    /// The piece flush on its backing wall, as its footprint says
    /// ([`crate::treatment::treatment_box`]). Its absorbing area and the wall it covers are those
    /// of this box, whatever the gap.
    pub flush: Box3,
    /// The piece itself, standing off its backing wall by the gap (hanging below the ceiling
    /// by it).
    pub panel: Box3,
    /// What it blocks: from the backing wall to its front face, the air gap included (from the
    /// ceiling down to its underside).
    pub solid: Box3,
}

/// Lowest the underside of a ceiling panel may hang above the floor, m: an air gap that would
/// bring it lower is cut short.
pub const CEILING_PANEL_MIN_UNDERSIDE_M: f64 = 1.9;

impl Mounting {
    /// The bottom edge and the top edge of the piece above the floor as it is mounted, m.
    pub fn panel_z(&self) -> (f64, f64) {
        (self.panel.0[2], self.panel.1[2])
    }
}

/// The backing wall of a wall panel with the flush box `flush`
/// ([`crate::treatment::treatment_box`]), and where that wall is.
pub(crate) fn backing(room: RoomDims, o: &RoomObject, flush: Box3) -> Option<(Wall, f64)> {
    if !o.is_wall_panel() {
        return None;
    }
    let (lo, hi) = flush;
    let (w, d) = (hi[0] - lo[0], hi[1] - lo[1]);
    let [left, right, front, back] = flush_wall_coords(room, lo, hi);
    let pick = |a: (Wall, Option<f64>), b: (Wall, Option<f64>)| [a, b].into_iter().find_map(|(w, c)| Some((w, c?)));
    let side = || pick((Wall::Left, left), (Wall::Right, right));
    let end = || pick((Wall::Front, front), (Wall::Back, back));
    // Its thin side is across the wall it hangs on.
    if w < d - 1e-9 {
        side()
    } else if d < w - 1e-9 {
        end()
    } else {
        side().or_else(end)
    }
}

/// Where the treatment object `o` is mounted in `room` and the space it takes up.
pub fn mounting(room: RoomDims, o: &RoomObject) -> Mounting {
    let flush = treatment_box(room, o);
    if o.is_ceiling_panel() {
        return ceiling_mounting(o, flush);
    }
    let found = backing(room, o, flush);
    let mut m =
        Mounting { backing: found.map(|(wall, _)| wall), ceiling: false, gap: 0.0, flush, panel: flush, solid: flush };
    let wanted = o.air_gap.filter(|g| g.is_finite()).map_or(0.0, |g| g.clamp(0.0, AIR_GAP_MAX_M));
    let Some((wall, coord)) = found.filter(|_| wanted > 0.0) else { return m };
    // The axis across the wall, and which way along it leads into the room.
    let (axis, into) = match wall {
        Wall::Left => (0, 1.0),
        Wall::Right => (0, -1.0),
        Wall::Front => (1, 1.0),
        Wall::Back => (1, -1.0),
    };
    let moved = |gap: f64| {
        let (mut lo, mut hi) = flush;
        lo[axis] += into * gap;
        hi[axis] += into * gap;
        (lo, hi)
    };
    // The front face stays inside the room: the largest gap up to the one asked for that does.
    let fits = |gap: f64| {
        let (lo, hi) = moved(gap);
        let (w, d) = (hi[0] - lo[0], hi[1] - lo[1]);
        let (x, y, cw, cd) = room.clamp_rect(lo[0], lo[1], w, d);
        (x - lo[0]).abs() < 1e-9 && (y - lo[1]).abs() < 1e-9 && (cw - w).abs() < 1e-9 && (cd - d).abs() < 1e-9
    };
    let gap = if fits(wanted) {
        wanted
    } else {
        let (mut ok, mut over) = (0.0, wanted);
        for _ in 0..20 {
            let mid = 0.5 * (ok + over);
            if fits(mid) {
                ok = mid;
            } else {
                over = mid;
            }
        }
        ok
    };
    if gap <= 1e-6 {
        return m;
    }
    let mut panel = moved(gap);
    let mut solid = panel;
    if into > 0.0 {
        solid.0[axis] = coord.min(flush.0[axis]);
    } else {
        solid.1[axis] = coord.max(flush.1[axis]);
    }
    // Under the lowest ceiling over the whole space it takes up.
    let c = o.clamped(room);
    let max_h = room.min_ceiling_over_rect(solid.0[0], solid.0[1], solid.1[0], solid.1[1]);
    let (lo_z, hi_z) = z_bounds(c.kind, c.height(), c.bottom, max_h);
    for b in [&mut panel, &mut solid] {
        b.0[2] = lo_z;
        b.1[2] = hi_z;
    }
    m.gap = gap;
    m.panel = panel;
    m.solid = solid;
    m
}

/// The ceiling panel `o` whose box flat against the ceiling is `flush`: lowered by its air gap,
/// as far as its underside stays [`CEILING_PANEL_MIN_UNDERSIDE_M`] above the floor.
fn ceiling_mounting(o: &RoomObject, flush: Box3) -> Mounting {
    let wanted = o.air_gap.filter(|g| g.is_finite()).map_or(0.0, |g| g.clamp(0.0, AIR_GAP_MAX_M));
    let room_for = (flush.0[2] - CEILING_PANEL_MIN_UNDERSIDE_M).max(0.0);
    let gap = wanted.min(room_for);
    let gap = if gap > 1e-6 { gap } else { 0.0 };
    let mut panel = flush;
    panel.0[2] -= gap;
    panel.1[2] -= gap;
    Mounting { backing: None, ceiling: true, gap, flush, panel, solid: (panel.0, flush.1) }
}

/// The wall the wall panel `o` is mounted on in `room` ([`Mounting::backing`]); `None` if it
/// stands free, where an air gap has no effect.
pub fn backing_wall(room: RoomDims, o: &RoomObject) -> Option<Wall> {
    backing_wall_coord(room, o).map(|(wall, _)| wall)
}

/// The wall the wall panel `o` is mounted on in `room` and where that wall is: its fixed
/// coordinate, m.
pub fn backing_wall_coord(room: RoomDims, o: &RoomObject) -> Option<(Wall, f64)> {
    // Only a wall panel has one: nothing is worked out for anything else.
    if !o.is_wall_panel() {
        return None;
    }
    backing(room, o, treatment_box(room, o))
}

/// The largest air gap the wall panel `o` can have in `room`, m: up to [`AIR_GAP_MAX_M`], less
/// where the room is too small for it; 0 for a panel that stands free. For a ceiling panel, less
/// where the ceiling is too low for it.
pub fn air_gap_limit(room: RoomDims, o: &RoomObject) -> f64 {
    mounting(room, &RoomObject { air_gap: Some(AIR_GAP_MAX_M), ..*o }).gap
}

/// The object `o` with the footprint of the floor it keeps other things off: for a wall panel
/// with an air gap, from its backing wall to its front face ([`Mounting::solid`]); otherwise `o`
/// as it is.
pub fn occupied(room: RoomDims, o: &RoomObject) -> RoomObject {
    if !o.is_wall_panel() || !o.air_gap.is_some_and(|g| g > 0.0) {
        return *o;
    }
    let m = mounting(room, o);
    if m.gap <= 0.0 {
        return *o;
    }
    let (lo, hi) = m.solid;
    RoomObject { x: lo[0], y: lo[1], w: hi[0] - lo[0], d: hi[1] - lo[1], air_gap: None, ..*o }
}

/// Where the footprint of the wall panel `o` has to be, m `(x, y)` of its corner, for the panel to
/// stand with its corner at `(x, y)` in `room`: what a drag on the plan, which holds the panel
/// where it is drawn, stores.
///
/// A panel standing its air gap or less in front of a wall it can be mounted on is on that wall:
/// its footprint is flush on the wall, and the panel stands the gap off it and cannot be nearer.
/// Up to [`WALL_FLUSH_M`] further out it is still on the wall, its footprint that much off it, so
/// that the panel stands where it was asked for. Beyond that it stands free, footprint and panel
/// in the same place. The panel therefore moves evenly as it is taken off a wall or brought back
/// to one. Anything else than a wall panel with an air gap stays at `(x, y)`.
pub fn footprint_for_panel_at(room: RoomDims, o: &RoomObject, x: f64, y: f64) -> (f64, f64) {
    let wanted = o.air_gap.filter(|g| g.is_finite()).map_or(0.0, |g| g.clamp(0.0, AIR_GAP_MAX_M));
    if !o.is_wall_panel() || wanted <= 0.0 || !x.is_finite() || !y.is_finite() {
        return (x, y);
    }
    let c = RoomObject { x, y, ..*o }.clamped(room);
    // The wall the panel is on, as (how far from where it is asked for it then stands, distance
    // of its back from the wall, footprint): of several, the one it stands nearest to where it is
    // asked for, then the nearest wall.
    let mut on_wall: Option<(f64, f64, (f64, f64))> = None;
    for seg in room.wall_segments().into_iter().filter(|s| s.is_axis()) {
        // The axis across the wall, which way along it leads into the room, and the panel's back.
        let (wall, axis, into, back) = match seg.side {
            SlopeWall::Left => (Wall::Left, 0, 1.0, c.x),
            SlopeWall::Right => (Wall::Right, 0, -1.0, c.x + c.w),
            SlopeWall::Front => (Wall::Front, 1, 1.0, c.y),
            SlopeWall::Back => (Wall::Back, 1, -1.0, c.y + c.d),
        };
        let dist = into * (back - seg.coord());
        if !(-WALL_FLUSH_M..=wanted + WALL_FLUSH_M).contains(&dist) {
            continue;
        }
        // The footprint `off` in front of this wall.
        let footprint = |off: f64| {
            let mut at = [c.x, c.y];
            at[axis] += into * (off - dist);
            RoomObject { x: at[0], y: at[1], ..c }
        };
        let on_this = |f: &RoomObject| backing(room, f, treatment_box(room, f)) == Some((wall, seg.coord()));
        let flush = footprint(0.0);
        if !on_this(&flush) {
            continue;
        }
        let off = dist - mounting(room, &flush).gap;
        let away = (-off).max(0.0);
        if off > WALL_FLUSH_M || on_wall.is_some_and(|(a, d, _)| (a, d) <= (away, dist)) {
            continue;
        }
        // At the very end of the wall's reach the footprint may no longer count as on it: the
        // panel then stands free where it is asked for.
        let f = footprint(off.max(0.0));
        if on_this(&f) {
            on_wall = Some((away, dist, (f.x, f.y)));
        }
    }
    on_wall.map_or((x, y), |(_, _, at)| at)
}

/// The factor `t / (t + g/2)` an air gap `gap_m` behind a panel `thickness_m` thick shifts its
/// bass absorption down in frequency by: 1 with no gap.
pub fn gap_frequency_scale(thickness_m: f64, gap_m: f64) -> f64 {
    let t = thickness_m.max(0.02);
    let g = if gap_m.is_finite() { gap_m.clamp(0.0, AIR_GAP_MAX_M) } else { 0.0 };
    t / (t + 0.5 * g)
}

/// The frequency scale of the wall panel `o` with the air gap `gap_m` in effect behind it; 1
/// for any other object.
pub(crate) fn scale_of(o: &RoomObject, gap_m: f64) -> f64 {
    if o.kind.is_wall_panel() {
        gap_frequency_scale(o.panel_thickness_m(), gap_m)
    } else {
        1.0
    }
}

/// Low-frequency absorption coefficient `α(f)` of the treatment object `o` with the air gap
/// `gap_m` in effect behind it ([`Mounting::gap`]): the curve of the flush panel
/// ([`lf_alpha_typed`]) shifted down in frequency by [`gap_frequency_scale`].
pub fn lf_alpha_gap(o: &RoomObject, types: &[PanelType], gap_m: f64, f_hz: f64) -> f64 {
    lf_alpha_scaled(o, panel_type_of(types, o), scale_of(o, gap_m), f_hz)
}

/// [`lf_alpha_gap`] for an object whose panel type `panel_type` ([`panel_type_of`]) and
/// frequency scale `scale` ([`scale_of`]) are already worked out, for callers that ask at many
/// frequencies.
pub(crate) fn lf_alpha_scaled(o: &RoomObject, panel_type: Option<&PanelType>, scale: f64, f_hz: f64) -> f64 {
    let flush = |f: f64| match panel_type {
        Some(t) => t.bass_alpha(f),
        None => lf_alpha(o, f),
    };
    if scale >= 1.0 {
        return flush(f_hz);
    }
    flush(f_hz / scale).min(PANEL_TYPE_ALPHA_LIMIT)
}

/// [`lf_alpha_gap`] with the air gap the object `o` has in effect in `room`.
#[cfg(test)]
fn lf_alpha_mounted(room: RoomDims, o: &RoomObject, types: &[PanelType], f_hz: f64) -> f64 {
    lf_alpha_gap(o, types, mounting(room, o).gap, f_hz)
}

/// Octave-band material of the treatment object `o` with the air gap `gap_m` in effect behind
/// it: the flush material ([`material_of`]) with the 125 Hz and 250 Hz bands raised by what the
/// bass curve gains at the band's centre, never below the flush value. The bands from 500 Hz up
/// stay as they are.
pub fn material_gap(o: &RoomObject, types: &[PanelType], gap_m: f64) -> Option<Material> {
    let mut mat = material_of(o, types)?;
    let s = scale_of(o, gap_m);
    if s >= 1.0 {
        return Some(mat);
    }
    for (a, &fc) in mat.alpha.iter_mut().zip(&BANDS_HZ).take(GAP_BANDS) {
        let gain = lf_alpha_typed(o, types, fc / s) - lf_alpha_typed(o, types, fc);
        *a = (*a + gain).clamp(*a, PANEL_TYPE_ALPHA_LIMIT.max(*a));
    }
    Some(mat)
}

/// [`material_gap`] with the air gap the object `o` has in effect in `room`.
#[cfg(test)]
fn material_mounted(room: RoomDims, o: &RoomObject, types: &[PanelType]) -> Option<Material> {
    material_gap(o, types, mounting(room, o).gap)
}

#[cfg(test)]
#[path = "mounting_tests.rs"]
mod tests;
