//! Side-view vertical cross-section slice wall builder for all four viewing walls
//! (Left, Right, Front, Back), tracking sloped ceilings, L/U cutouts, and bay windows.

use super::mesh::{Mesh, MAT_SIDE_SLICE};
use super::openings;
use glam::{vec3, Vec3};
use sph_core::room::{RoomDims, SlopeWall};

/// `(min, max)` along the orthogonal axis across all bay polygons at coordinate `coord`.
fn bay_span_at(room: RoomDims, coord_is_x: bool, coord: f64) -> Option<(f64, f64)> {
    let mut best = None::<(f64, f64)>;
    let mut push = |v: f64| {
        best = Some(best.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
    };
    for (_, q) in room.bay_outlines() {
        for i in 0..4 {
            let p0 = q[i];
            let p1 = q[(i + 1) % 4];
            let (c0, o0) = if coord_is_x { (p0[0], p0[1]) } else { (p0[1], p0[0]) };
            let (c1, o1) = if coord_is_x { (p1[0], p1[1]) } else { (p1[1], p1[0]) };
            if coord < c0.min(c1) - 1e-6 || coord > c0.max(c1) + 1e-6 {
                continue;
            }
            let dc = c1 - c0;
            if dc.abs() < 1e-9 {
                push(o0);
                push(o1);
            } else {
                push(o0 + ((coord - c0) / dc).clamp(0.0, 1.0) * (o1 - o0));
            }
        }
    }
    best
}

/// Collect horizontal cut coordinates where the slice plane intersects bay edges or vertices.
fn push_bay_slice_cuts(room: RoomDims, slice_is_y: bool, slice_pos: f64, span: f64, cuts: &mut Vec<f64>) {
    for (_, q) in room.bay_outlines() {
        for i in 0..4 {
            let p0 = q[i];
            let p1 = q[(i + 1) % 4];
            let (s0, u0) = if slice_is_y { (p0[1], p0[0]) } else { (p0[0], p0[1]) };
            let (s1, u1) = if slice_is_y { (p1[1], p1[0]) } else { (p1[0], p1[1]) };
            if u0 > 1e-5 && u0 < span - 1e-5 {
                cuts.push(u0);
            }
            if (s0 - slice_pos).abs() < 1e-6 {
                cuts.push(u0);
            }
            if (s1 - slice_pos).abs() < 1e-6 {
                cuts.push(u1);
            }
            let ds = s1 - s0;
            if ds.abs() > 1e-9 {
                let t = (slice_pos - s0) / ds;
                if t > 0.0 && t < 1.0 {
                    cuts.push(u0 + t * (u1 - u0));
                }
            }
        }
    }
}

/// Emit the vertical heatmap backdrop quad(s) just in front of the viewed wall (`m.projection.side_wall`).
pub(super) fn side_slice_mesh(m: &mut Mesh, slice_pos: f64, paint: Vec3, outline: Vec3) {
    let r = m.room;
    let wall = m.projection.side_wall;
    let slice_is_y = matches!(wall, SlopeWall::Front | SlopeWall::Back);
    let far_side = matches!(wall, SlopeWall::Right | SlopeWall::Back);
    let span = if slice_is_y { r.width } else { r.length };
    let rects = r.maximal_rects();
    let planes = openings::main_ceiling_planes(r);
    let (s_ax, u_ax) = if slice_is_y { (1usize, 0usize) } else { (0usize, 1usize) };

    let mut cuts = vec![0.0_f64, span];
    let walls = r.wall_segments();
    if r.is_polygon() {
        for seg in &walls {
            let (s0, u0) = if slice_is_y { (seg.y0, seg.x0) } else { (seg.x0, seg.y0) };
            let (s1, u1) = if slice_is_y { (seg.y1, seg.x1) } else { (seg.x1, seg.y1) };
            if u0 > 1e-5 && u0 < span - 1e-5 {
                cuts.push(u0);
            }
            let ds = s1 - s0;
            if ds.abs() > 1e-9 {
                let t = (slice_pos - s0) / ds;
                if (0.0..=1.0).contains(&t) {
                    cuts.push(u0 + t * (u1 - u0));
                }
            }
        }
    } else {
        for rect in &rects {
            cuts.push(rect[u_ax]);
            cuts.push(rect[u_ax + 2]);
        }
        push_bay_slice_cuts(r, slice_is_y, slice_pos, span, &mut cuts);
    }
    for i in 0..planes.len() {
        for j in (i + 1)..planes.len() {
            let (p, q) = (&planes[i], &planes[j]);
            let a = p.normal[u_ax] / p.normal[2] - q.normal[u_ax] / q.normal[2];
            if a.abs() > 1e-9 {
                let b = (p.normal[s_ax] * slice_pos + p.offset) / p.normal[2]
                    - (q.normal[s_ax] * slice_pos + q.offset) / q.normal[2];
                let u = -b / a;
                if u > 1e-5 && u < span - 1e-5 {
                    cuts.push(u);
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-5);

    let wall_pos_at = |u: f64| -> Option<f64> {
        let mut best = None::<f64>;
        let mut update = |v: f64| {
            best = Some(match (best, far_side) {
                (None, _) => v,
                (Some(cur), true) => cur.max(v),
                (Some(cur), false) => cur.min(v),
            });
        };
        if r.is_polygon() {
            for seg in &walls {
                let (s0, u0) = if slice_is_y { (seg.y0, seg.x0) } else { (seg.x0, seg.y0) };
                let (s1, u1) = if slice_is_y { (seg.y1, seg.x1) } else { (seg.x1, seg.y1) };
                if u < u0.min(u1) - 1e-6 || u > u0.max(u1) + 1e-6 {
                    continue;
                }
                let du = u1 - u0;
                if du.abs() < 1e-9 {
                    update(s0);
                    update(s1);
                } else {
                    update(s0 + ((u - u0) / du).clamp(0.0, 1.0) * (s1 - s0));
                }
            }
            return best;
        }
        for rect in &rects {
            if u >= rect[u_ax] - 1e-6 && u <= rect[u_ax + 2] + 1e-6 {
                update(if far_side { rect[s_ax + 2] } else { rect[s_ax] });
            }
        }
        if let Some((bmin, bmax)) = bay_span_at(r, slice_is_y, u) {
            update(if far_side { bmax } else { bmin });
        }
        best
    };

    let xy = |u: f64, w: f64| if slice_is_y { (u, w) } else { (w, u) };
    let inset = if far_side { -0.004_f32 } else { 0.004_f32 };

    for pair in cuts.windows(2) {
        let (u0, u1) = (pair[0], pair[1]);
        let um = 0.5 * (u0 + u1);
        let (sx, sy) = if slice_is_y { (um, slice_pos) } else { (slice_pos, um) };
        if !r.contains_xy(sx, sy) {
            continue;
        }
        let eps = 1e-5_f64.min(0.25 * (u1 - u0));
        let (Some(w0), Some(w1)) = (wall_pos_at(u0 + eps), wall_pos_at(u1 - eps)) else {
            continue;
        };
        let (x0, y0) = xy(u0, w0);
        let (x1, y1) = xy(u1, w1);
        let (sx0, sy0) = if slice_is_y { (u0 + eps, slice_pos) } else { (slice_pos, u0 + eps) };
        let (sx1, sy1) = if slice_is_y { (u1 - eps, slice_pos) } else { (slice_pos, u1 - eps) };
        let z0 = r.ceiling_height_at(sx0, sy0) as f32;
        let z1 = r.ceiling_height_at(sx1, sy1) as f32;
        let (px0, py0) = if slice_is_y { (x0 as f32, y0 as f32 + inset) } else { (x0 as f32 + inset, y0 as f32) };
        let (px1, py1) = if slice_is_y { (x1 as f32, y1 as f32 + inset) } else { (x1 as f32 + inset, y1 as f32) };
        let a = vec3(px0, py0, 0.);
        let b = vec3(px1, py1, 0.);
        let c = vec3(px1, py1, z1);
        let d = vec3(px0, py0, z0);
        m.face([a, b, c, d], paint, MAT_SIDE_SLICE);
        m.stroke(d, c, 1.1, outline, false);
    }
}
