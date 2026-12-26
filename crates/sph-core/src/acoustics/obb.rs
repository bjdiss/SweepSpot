//! Oriented bounding box (OBB) ray intersection, reflection, and diffraction helpers for
//! rotated room objects (such as 45° interior partition walls and angled acoustic panels).

use super::{box_face_bounce, clip_2d, dist, lerp3, ray_box, sub, V3};
use crate::room::RoomDims;

#[inline]
fn rot_xy(x: f64, y: f64, c: f64, s: f64) -> (f64, f64) {
    (x * c - y * s, x * s + y * c)
}

#[inline]
fn to_local_point(p: V3, cx: f64, cy: f64, c: f64, s: f64) -> V3 {
    let (dx, dy) = (p[0] - cx, p[1] - cy);
    // Rotate by `-yaw`: `(dx*c + dy*s, -dx*s + dy*c)`.
    [cx + dx * c + dy * s, cy - dx * s + dy * c, p[2]]
}

#[inline]
fn to_world_point(p: V3, cx: f64, cy: f64, c: f64, s: f64) -> V3 {
    let (dx, dy) = (p[0] - cx, p[1] - cy);
    let (wx, wy) = rot_xy(dx, dy, c, s);
    [cx + wx, cy + wy, p[2]]
}

#[inline]
fn to_local_dir(d: V3, c: f64, s: f64) -> V3 {
    [d[0] * c + d[1] * s, -d[0] * s + d[1] * c, d[2]]
}

#[inline]
fn to_world_dir(d: V3, c: f64, s: f64) -> V3 {
    let (wx, wy) = rot_xy(d[0], d[1], c, s);
    [wx, wy, d[2]]
}

/// True if `p` lies strictly inside the (possibly rotated) box `[lo, hi]` with yaw `yaw_rad`.
#[inline]
pub(crate) fn obb_contains(p: V3, lo: V3, hi: V3, yaw_rad: f64) -> bool {
    let q = if yaw_rad.abs() <= 1e-9 {
        p
    } else {
        let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
        let (s, c) = yaw_rad.sin_cos();
        to_local_point(p, cx, cy, c, s)
    };
    (0..3).all(|i| q[i] > lo[i] && q[i] < hi[i])
}

/// Ray intersection against a (possibly rotated) box `[lo, hi]`: returns `(t_in, world_normal, t_out)`.
#[inline]
pub(super) fn ray_obb(o: V3, d: V3, lo: V3, hi: V3, yaw_rad: f64) -> Option<(f64, V3, f64)> {
    if yaw_rad.abs() <= 1e-9 {
        let (t0, ax, t1) = ray_box(o, d, lo, hi)?;
        let mut n = [0.0; 3];
        n[ax] = if d[ax] < 0.0 { 1.0 } else { -1.0 };
        return Some((t0, n, t1));
    }
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (s, c) = yaw_rad.sin_cos();
    let ol = to_local_point(o, cx, cy, c, s);
    let dl = to_local_dir(d, c, s);
    let (t0, ax, t1) = ray_box(ol, dl, lo, hi)?;
    let mut nl = [0.0; 3];
    nl[ax] = if dl[ax] < 0.0 { 1.0 } else { -1.0 };
    Some((t0, to_world_dir(nl, c, s), t1))
}

/// 2D clip `[u0, u1]` of segment `a → b` inside the (possibly rotated) box footprint `[lo, hi]`.
#[inline]
pub(super) fn clip_2d_obb(a: V3, b: V3, lo: V3, hi: V3, yaw_rad: f64) -> Option<(f64, f64)> {
    if yaw_rad.abs() <= 1e-9 {
        return clip_2d(a, b, lo, hi);
    }
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (s, c) = yaw_rad.sin_cos();
    clip_2d(to_local_point(a, cx, cy, c, s), to_local_point(b, cx, cy, c, s), lo, hi)
}

/// If the 3D segment `s → r` passes through the axis-aligned box `[lo, hi]`, return the shortest
/// detour over, under (a desk) or around the box compared to the direct distance `|r − s|`, m.
pub(crate) fn box_detour_m(s: V3, r: V3, lo: V3, hi: V3) -> Option<f64> {
    box_detour_with_room(s, r, lo, hi, None)
}

/// Room-aware variant of [`box_detour_m`]: prevents diffracting over full-height partitions
/// (touching the ceiling) or around box corners that sit flush against/outside outer room walls.
/// `world_ctx` maps local `(x, y)` coordinates back to world space via `(room, cx, cy, cos, sin)`.
pub(crate) fn box_detour_with_room(
    s: V3,
    r: V3,
    lo: V3,
    hi: V3,
    world_ctx: Option<(RoomDims, f64, f64, f64, f64)>,
) -> Option<f64> {
    let d = sub(r, s);
    let (t0, _, t1) = ray_box(s, d, lo, hi)?;
    if t1.min(1.0) - t0.max(0.0) <= 1e-6 {
        return None;
    }
    let direct = dist(s, r);
    let (u0, u1) = clip_2d(s, r, lo, hi).unwrap_or((0.0, 1.0));
    let (a, b) = (lerp3(s, r, u0), lerp3(s, r, u1));
    let to_world_xy = |lx: f64, ly: f64| -> (f64, f64) {
        if let Some((_, cx, cy, cs, sn)) = world_ctx {
            let (dx, dy) = (lx - cx, ly - cy);
            (cx + dx * cs - dy * sn, cy + dx * sn + dy * cs)
        } else {
            (lx, ly)
        }
    };
    let over = |z: f64| {
        let (a, b) = ([a[0], a[1], z], [b[0], b[1], z]);
        dist(s, a) + dist(a, b) + dist(b, r)
    };
    let can_go_over = match world_ctx {
        Some((room, ..)) => {
            let (mx, my) = to_world_xy(0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]));
            hi[2] < room.ceiling_height_at(mx, my) - 0.02
        }
        None => true,
    };
    let mut best = if can_go_over { over(hi[2]) } else { f64::INFINITY };
    if lo[2] > 0.05 {
        best = best.min(over(lo[2]));
    }
    // Around a vertical edge on either side of the line (top view).
    let (dx, dy) = (r[0] - s[0], r[1] - s[1]);
    let len2 = (dx * dx + dy * dy).max(1e-12);
    let box_cx = 0.5 * (lo[0] + hi[0]);
    let box_cy = 0.5 * (lo[1] + hi[1]);
    let corners = [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]];
    for side in [1.0, -1.0] {
        let far = corners
            .iter()
            .map(|c| (side * (dx * (c[1] - s[1]) - dy * (c[0] - s[0])), c))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, c)) = far.filter(|f| f.0 > 0.0) {
            if let Some((room, ..)) = world_ctx {
                let nx = if c[0] >= box_cx { 0.02 } else { -0.02 };
                let ny = if c[1] >= box_cy { 0.02 } else { -0.02 };
                let (wx, wy) = to_world_xy(c[0] + nx, c[1] + ny);
                if !room.contains_xy(wx, wy) {
                    continue;
                }
            }
            let u = (((c[0] - s[0]) * dx + (c[1] - s[1]) * dy) / len2).clamp(0.0, 1.0);
            let p = [c[0], c[1], s[2] + u * (r[2] - s[2])];
            best = best.min(dist(s, p) + dist(p, r));
        }
    }
    if best.is_finite() {
        Some((best - direct).max(0.0))
    } else {
        // Completely sealed (e.g. floor-to-ceiling wall spanning wall-to-wall): large barrier loss.
        Some(4.0)
    }
}

/// Shortest diffraction detour over/under/around a (possibly rotated) box `[lo, hi]`, m.
pub(crate) fn obb_detour_m(s: V3, r: V3, lo: V3, hi: V3, yaw_rad: f64) -> Option<f64> {
    if yaw_rad.abs() <= 1e-9 {
        return box_detour_m(s, r, lo, hi);
    }
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (sn, cs) = yaw_rad.sin_cos();
    box_detour_m(to_local_point(s, cx, cy, cs, sn), to_local_point(r, cx, cy, cs, sn), lo, hi)
}

/// Room-aware diffraction detour around a (possibly rotated) box `[lo, hi]` inside `room`, m.
pub(crate) fn obb_detour_in_room(room: RoomDims, s: V3, r: V3, lo: V3, hi: V3, yaw_rad: f64) -> Option<f64> {
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    if yaw_rad.abs() <= 1e-9 {
        return box_detour_with_room(s, r, lo, hi, Some((room, cx, cy, 1.0, 0.0)));
    }
    let (sn, cs) = yaw_rad.sin_cos();
    box_detour_with_room(
        to_local_point(s, cx, cy, cs, sn),
        to_local_point(r, cx, cy, cs, sn),
        lo,
        hi,
        Some((room, cx, cy, cs, sn)),
    )
}

/// First-order specular reflection off one face of a (possibly rotated) box `[lo, hi]`.
pub(crate) fn obb_face_bounce(s: V3, r: V3, lo: V3, hi: V3, yaw_rad: f64, ax: usize, high: bool) -> Option<(V3, V3)> {
    if yaw_rad.abs() <= 1e-9 {
        return box_face_bounce(s, r, lo, hi, ax, high);
    }
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (sn, cs) = yaw_rad.sin_cos();
    let sl = to_local_point(s, cx, cy, cs, sn);
    let rl = to_local_point(r, cx, cy, cs, sn);
    let (img_l, p_l) = box_face_bounce(sl, rl, lo, hi, ax, high)?;
    Some((to_world_point(img_l, cx, cy, cs, sn), to_world_point(p_l, cx, cy, cs, sn)))
}
