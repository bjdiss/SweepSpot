//! SVG path generation and interactive Wall Editor geometry models for polygonal rooms:
//! exact floor polygon paths, polygon-clipped gridlines, front-wall accent bar, and per-corner /
//! per-wall metadata for direct canvas editing.

use crate::{WallEdge, WallVert};
use slint::SharedString;
use sph_core::room::{RoomDims, RoomPolygon, MAX_POLY_VERTS, MIN_POLY_EDGE_M};
use sph_core::units;
use std::fmt::Write as _;

/// SVG path commands (`M x0 y0 L x1 y1 ... Z`) for `room`'s floor polygon in room-metre coordinates.
pub(super) fn room_floor_path(room: RoomDims) -> String {
    let pts = room.floor_polygon();
    if pts.len() < 3 {
        return String::new();
    }
    let mut s = String::with_capacity(pts.len() * 20);
    for (i, &[x, y]) in pts.iter().enumerate() {
        let cmd = if i == 0 { "M" } else { "L" };
        let _ = write!(s, "{cmd} {x:.4} {y:.4} ");
    }
    s.push('Z');
    s
}

/// SVG path commands for the front-most top wall edge(s) (`y ≈ 0`) so the front-wall accent remains
/// clearly visible on custom polygon rooms.
pub(super) fn room_front_accent_path(room: RoomDims) -> String {
    let mut s = String::new();
    for seg in room.wall_segments() {
        if seg.y0 <= 0.02 && seg.y1 <= 0.02 && seg.len() >= 0.15 {
            let _ = write!(s, "M {:.4} {:.4} L {:.4} {:.4} ", seg.x0, seg.y0, seg.x1, seg.y1);
        }
    }
    s
}

/// Exact clipped `(minor_grid_path, major_grid_path)` inside `room`'s polygon in room-metre coords.
pub(super) fn room_grid_paths(room: RoomDims, imperial: bool) -> (String, String) {
    let Some(poly) = room.custom_polygon() else {
        return (String::new(), String::new());
    };
    let pts = poly.as_slice();
    let step = if imperial { 0.3048 } else { 0.5 };
    let major_mod = if imperial { 5 } else { 2 };
    let mut minor = String::new();
    let mut major = String::new();

    let nx = (room.width / step).floor() as usize;
    for k in 1..=nx {
        let x = k as f64 * step;
        if x <= 0.02 || x >= room.width - 0.02 {
            continue;
        }
        let ys = vertical_line_crossings(pts, x);
        let dst = if k % major_mod == 0 { &mut major } else { &mut minor };
        for &pair in ys.as_chunks::<2>().0 {
            if pair[1] - pair[0] > 0.02 {
                let _ = write!(dst, "M {x:.4} {:.4} L {x:.4} {:.4} ", pair[0], pair[1]);
            }
        }
    }

    let ny = (room.length / step).floor() as usize;
    for k in 1..=ny {
        let y = k as f64 * step;
        if y <= 0.02 || y >= room.length - 0.02 {
            continue;
        }
        let xs = horizontal_line_crossings(pts, y);
        let dst = if k % major_mod == 0 { &mut major } else { &mut minor };
        for &pair in xs.as_chunks::<2>().0 {
            if pair[1] - pair[0] > 0.02 {
                let _ = write!(dst, "M {:.4} {y:.4} L {:.4} {y:.4} ", pair[0], pair[1]);
            }
        }
    }
    (minor, major)
}

fn vertical_line_crossings(pts: &[[f64; 2]], x: f64) -> Vec<f64> {
    let n = pts.len();
    let mut ys = Vec::new();
    for i in 0..n {
        let [x0, y0] = pts[i];
        let [x1, y1] = pts[(i + 1) % n];
        if (x0 > x) != (x1 > x) {
            ys.push(y0 + (x - x0) * (y1 - y0) / (x1 - x0));
        }
    }
    ys.sort_by(f64::total_cmp);
    ys
}

fn horizontal_line_crossings(pts: &[[f64; 2]], y: f64) -> Vec<f64> {
    let n = pts.len();
    let mut xs = Vec::new();
    for i in 0..n {
        let [x0, y0] = pts[i];
        let [x1, y1] = pts[(i + 1) % n];
        if (y0 > y) != (y1 > y) {
            xs.push(x0 + (y - y0) * (x1 - x0) / (y1 - y0));
        }
    }
    xs.sort_by(f64::total_cmp);
    xs
}

/// Active editable polygon vertices for `room` (works on Rect, L, U, Bay, or Polygon).
pub(super) fn editable_polygon(room: RoomDims) -> Option<RoomPolygon> {
    if let Some(&poly) = room.custom_polygon() {
        return Some(poly);
    }
    RoomPolygon::from_slice(&room.floor_polygon())
}

/// Build the `WallVert` and `WallEdge` models for the canvas Wall Editor overlay.
pub(super) fn build_wall_models(
    room: RoomDims,
    selected_vert: Option<usize>,
    selected_edge: Option<usize>,
) -> (Vec<WallVert>, Vec<WallEdge>) {
    let Some(poly) = editable_polygon(room) else {
        return (Vec::new(), Vec::new());
    };
    let pts = poly.as_slice();
    let n = pts.len();
    let mut verts = Vec::with_capacity(n);
    let mut edges = Vec::with_capacity(n);

    for i in 0..n {
        let [x, y] = pts[i];
        let ang = poly.vertex_angle_deg(i);
        let prev = pts[(i + n - 1) % n];
        let next = pts[(i + 1) % n];
        let (dx0, dy0) = (x - prev[0], y - prev[1]);
        let (dx1, dy1) = (next[0] - x, next[1] - y);
        let lp = dx0.hypot(dy0).max(1e-6);
        let ln = dx1.hypot(dy1).max(1e-6);
        // Outward unit normals of incoming and outgoing edges; their sum always points exterior
        // for convex, straight, and reflex corners alike.
        let (n0x, n0y) = (dy0 / lp, -dx0 / lp);
        let (n1x, n1y) = (dy1 / ln, -dx1 / ln);
        let (sx, sy) = (n0x + n1x, n0y + n1y);
        let sl = sx.hypot(sy);
        let (bx, by) = if sl > 1e-6 { (sx / sl, sy / sl) } else { (n0x, n0y) };
        let can_cut = n < MAX_POLY_VERTS && lp.min(ln) >= 2.2 * MIN_POLY_EDGE_M;
        let can_delete = n > 3 && poly.delete_vertex(i).is_some();
        verts.push(WallVert {
            x: x as f32,
            y: y as f32,
            bx: bx as f32,
            by: by as f32,
            angle_deg: ang as f32,
            angle_label: SharedString::from(format!("{ang:.0}°")),
            selected: selected_vert == Some(i),
            can_cut,
            can_delete,
        });
    }

    for i in 0..n {
        let [x0, y0] = pts[i];
        let [x1, y1] = pts[(i + 1) % n];
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = dx.hypot(dy).max(1e-6);
        let (nx, ny) = (dy / len, -dx / len); // outward unit normal
        let ang = poly.edge_angle_deg(i);
        let angled = (ang % 90.0).min(90.0 - (ang % 90.0)) > 1.5;
        let len_text = units::len(len);
        let len_label = if angled { format!("{len_text} · {ang:.0}°") } else { len_text };
        let can_split = n < MAX_POLY_VERTS && len >= 2.2 * MIN_POLY_EDGE_M;
        edges.push(WallEdge {
            x0: x0 as f32,
            y0: y0 as f32,
            x1: x1 as f32,
            y1: y1 as f32,
            mx: (0.5 * (x0 + x1)) as f32,
            my: (0.5 * (y0 + y1)) as f32,
            nx: nx as f32,
            ny: ny as f32,
            len_m: len as f32,
            len_label: SharedString::from(len_label),
            angle_deg: ang as f32,
            selected: selected_edge == Some(i),
            can_split,
            angled,
        });
    }

    (verts, edges)
}

/// Summary label for a custom polygon room (e.g. `"5 walls · 1 angled · 26.4 m²"`).
pub(super) fn polygon_shape_hint(room: RoomDims) -> String {
    let Some(poly) = room.custom_polygon() else {
        return String::new();
    };
    let n = poly.len();
    let angled = (0..n)
        .filter(|&i| {
            let a = poly.edge_angle_deg(i);
            (a % 90.0).min(90.0 - (a % 90.0)) > 1.5
        })
        .count();
    let tag = if angled == 0 {
        format!("{n} straight walls")
    } else if angled == 1 {
        format!("{n} walls · 1 angled wall")
    } else {
        format!("{n} walls · {angled} angled walls")
    };
    format!(
        "{tag} · drag corners (snaps 45°/90°) or walls on the plan, click + to split, or click a corner to cut 45°."
    )
}
