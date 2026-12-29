//! Geometric surface area, wall-flush contact, sloped-ceiling clearance, and placement-zone
//! helpers for acoustic treatment pieces (supporting both axis-aligned and rotated OBB panels
//! on rectangular, L/U, bay, and custom polygon rooms).

use crate::planner::RoomObject;
use crate::room::{RoomDims, SlopeWall};
use crate::treatment::{treatment_box, TreatmentZone, WALL_FLUSH_M};

/// Lowest ceiling height anywhere over the oriented 3D box `(lo, hi, yaw_rad)`, m.
pub(crate) fn min_ceiling_over_box_obb(room: RoomDims, lo: [f64; 3], hi: [f64; 3], yaw_rad: f64) -> f64 {
    if yaw_rad.abs() <= 1e-9 {
        return room.min_ceiling_over_rect(lo[0], lo[1], hi[0], hi[1]);
    }
    let mut h = f64::INFINITY;
    for [cx, cy] in crate::planner::box_obb_corners_xy(lo, hi, yaw_rad) {
        h = h.min(room.ceiling_height_at(cx, cy));
    }
    if h.is_finite() {
        h
    } else {
        room.min_height()
    }
}

/// Which outer/inner wall sides `[left, right, front, back]` the box `[lo, hi]` touches flush.
pub fn flush_walls(room: RoomDims, lo: [f64; 3], hi: [f64; 3]) -> [bool; 4] {
    flush_wall_coords(room, lo, hi).map(|c| c.is_some())
}

/// [`flush_walls`] with where each touched wall is: its fixed coordinate, m.
pub(crate) fn flush_wall_coords(room: RoomDims, lo: [f64; 3], hi: [f64; 3]) -> [Option<f64>; 4] {
    let mut touched = [None; 4];
    // Things are only mounted on walls that run along `x` or `y` (not a bay's angled panes).
    for seg in room.wall_segments().into_iter().filter(|s| s.is_axis()) {
        let (s_lo, s_hi) = seg.span();
        match seg.side {
            SlopeWall::Left => {
                if (lo[0] - seg.coord()).abs() <= WALL_FLUSH_M && hi[1] > s_lo + 0.01 && lo[1] < s_hi - 0.01 {
                    touched[0] = Some(seg.coord());
                }
            }
            SlopeWall::Right => {
                if (hi[0] - seg.coord()).abs() <= WALL_FLUSH_M && hi[1] > s_lo + 0.01 && lo[1] < s_hi - 0.01 {
                    touched[1] = Some(seg.coord());
                }
            }
            SlopeWall::Front => {
                if (lo[1] - seg.coord()).abs() <= WALL_FLUSH_M && hi[0] > s_lo + 0.01 && lo[0] < s_hi - 0.01 {
                    touched[2] = Some(seg.coord());
                }
            }
            SlopeWall::Back => {
                if (hi[1] - seg.coord()).abs() <= WALL_FLUSH_M && hi[0] > s_lo + 0.01 && lo[0] < s_hi - 0.01 {
                    touched[3] = Some(seg.coord());
                }
            }
        }
    }
    touched
}

/// `(exposed_room_area_m2, covered_wall_area_m2)` of a box `[lo, hi]` inside `room`.
pub fn exposed_and_covered_areas(room: RoomDims, lo: [f64; 3], hi: [f64; 3]) -> (f64, f64) {
    let w = (hi[0] - lo[0]).max(0.0);
    let d = (hi[1] - lo[1]).max(0.0);
    let h = (hi[2] - lo[2]).max(0.0);
    let flush = flush_walls(room, lo, hi);
    let ceil = room.min_ceiling_over_rect(lo[0], lo[1], hi[0], hi[1]);
    let mut exposed = 0.0;
    let mut covered_wall = 0.0;
    for is_flush in [flush[0], flush[1]] {
        if is_flush {
            covered_wall += d * h;
        } else {
            exposed += d * h;
        }
    }
    for is_flush in [flush[2], flush[3]] {
        if is_flush {
            covered_wall += w * h;
        } else {
            exposed += w * h;
        }
    }
    if hi[2] < ceil - 0.04 {
        exposed += w * d;
    }
    if lo[2] > 0.01 {
        exposed += w * d;
    }
    (exposed, covered_wall)
}

/// `(exposed_room_area_m2, covered_wall_area_m2)` of a (possibly rotated) box `(lo, hi, yaw_rad)`
/// inside `room`, testing all 4 vertical faces against both axis-aligned and angled wall segments.
pub fn exposed_and_covered_areas_obb(room: RoomDims, lo: [f64; 3], hi: [f64; 3], yaw_rad: f64) -> (f64, f64) {
    if yaw_rad.abs() <= 1e-9 && !room.is_polygon() {
        return exposed_and_covered_areas(room, lo, hi);
    }
    let w = (hi[0] - lo[0]).max(0.0);
    let d = (hi[1] - lo[1]).max(0.0);
    let h = (hi[2] - lo[2]).max(0.0);
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (s, c) = yaw_rad.sin_cos();
    let walls = room.wall_segments();
    let faces = [
        ([cx - 0.5 * w * c, cy - 0.5 * w * s], [-c, -s], d),
        ([cx + 0.5 * w * c, cy + 0.5 * w * s], [c, s], d),
        ([cx + 0.5 * d * s, cy - 0.5 * d * c], [s, -c], w),
        ([cx - 0.5 * d * s, cy + 0.5 * d * c], [-s, c], w),
    ];
    let mut exposed = 0.0;
    let mut covered_wall = 0.0;
    for (fc, out, span) in faces {
        let is_flush = walls.iter().any(|seg| {
            let into_wall = -(out[0] * seg.normal[0] + out[1] * seg.normal[1]);
            into_wall >= 0.96 && seg.signed_dist(fc[0], fc[1]).abs() <= WALL_FLUSH_M && seg.covers(fc[0], fc[1], 0.03)
        });
        if is_flush {
            covered_wall += span * h;
        } else {
            exposed += span * h;
        }
    }
    let ceil = min_ceiling_over_box_obb(room, lo, hi, yaw_rad);
    if hi[2] < ceil - 0.04 {
        exposed += w * d;
    }
    if lo[2] > 0.01 {
        exposed += w * d;
    }
    (exposed, covered_wall)
}

/// `(absorbing_area_m2, covered_ceiling_area_m2, covered_wall_area_m2)` of a ceiling panel that
/// is the box `[lo, hi]` in `room`.
pub fn ceiling_panel_areas(room: RoomDims, lo: [f64; 3], hi: [f64; 3]) -> (f64, f64, f64) {
    ceiling_panel_areas_obb(room, lo, hi, 0.0)
}

/// `(absorbing_area_m2, covered_ceiling_area_m2, covered_wall_area_m2)` of a (possibly rotated)
/// ceiling panel `(lo, hi, yaw_rad)` in `room`, checking its 4 perimeter edges against all walls
/// (straight and angled).
pub fn ceiling_panel_areas_obb(room: RoomDims, lo: [f64; 3], hi: [f64; 3], yaw_rad: f64) -> (f64, f64, f64) {
    let w = (hi[0] - lo[0]).max(0.0);
    let d = (hi[1] - lo[1]).max(0.0);
    let t = (hi[2] - lo[2]).max(0.0);
    if yaw_rad.abs() <= 1e-9 && !room.is_polygon() {
        let [left, right, front, back] = flush_walls(room, lo, hi);
        let mut exposed = w * d;
        let mut covered_wall = 0.0;
        for (is_flush, area) in [(left, d * t), (right, d * t), (front, w * t), (back, w * t)] {
            if is_flush {
                covered_wall += area;
            } else {
                exposed += area;
            }
        }
        return (exposed, room.ceiling_area_over_rect(lo[0], lo[1], hi[0], hi[1]).max(w * d), covered_wall);
    }
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (s, c) = yaw_rad.sin_cos();
    let walls = room.wall_segments();
    let faces = [
        ([cx - 0.5 * w * c, cy - 0.5 * w * s], [-c, -s], d * t),
        ([cx + 0.5 * w * c, cy + 0.5 * w * s], [c, s], d * t),
        ([cx + 0.5 * d * s, cy - 0.5 * d * c], [s, -c], w * t),
        ([cx - 0.5 * d * s, cy + 0.5 * d * c], [-s, c], w * t),
    ];
    let mut exposed = w * d;
    let mut covered_wall = 0.0;
    for (fc, out, area) in faces {
        let is_flush = walls.iter().any(|seg| {
            let into_wall = -(out[0] * seg.normal[0] + out[1] * seg.normal[1]);
            into_wall >= 0.96 && seg.signed_dist(fc[0], fc[1]).abs() <= WALL_FLUSH_M && seg.covers(fc[0], fc[1], 0.03)
        });
        if is_flush {
            covered_wall += area;
        } else {
            exposed += area;
        }
    }
    let (gx, gy) = room.ceiling_gradient_at(cx, cy);
    let ceil_cov = (w * d * (1.0 + gx * gx + gy * gy).sqrt()).max(w * d);
    (exposed, ceil_cov, covered_wall)
}

/// Classify whether a treatment piece sits in a corner (two non-parallel walls), along a wall,
/// freestanding in the room, or under the ceiling.
pub fn placement_zone(room: RoomDims, o: &RoomObject) -> TreatmentZone {
    if o.is_ceiling_panel() {
        return TreatmentZone::Ceiling;
    }
    if o.is_ceiling_soffit() {
        return TreatmentZone::CeilingCorner;
    }
    let (lo, hi) = treatment_box(room, o);
    if !o.is_rotated() && !room.is_polygon() {
        let [l, r, f, b] = flush_walls(room, lo, hi);
        let has_x = l || r;
        let has_y = f || b;
        return if has_x && has_y {
            TreatmentZone::Corner
        } else if has_x || has_y {
            TreatmentZone::Wall
        } else {
            TreatmentZone::Freestanding
        };
    }
    let w = (hi[0] - lo[0]).max(0.0);
    let d = (hi[1] - lo[1]).max(0.0);
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (s, c) = o.yaw_rad().sin_cos();
    let walls = room.wall_segments();
    let faces = [
        ([cx - 0.5 * w * c, cy - 0.5 * w * s], [-c, -s]),
        ([cx + 0.5 * w * c, cy + 0.5 * w * s], [c, s]),
        ([cx + 0.5 * d * s, cy - 0.5 * d * c], [s, -c]),
        ([cx - 0.5 * d * s, cy + 0.5 * d * c], [-s, c]),
    ];
    let mut normals: Vec<[f64; 2]> = Vec::new();
    for (fc, out) in faces {
        if let Some(seg) = walls.iter().find(|seg| {
            let into_wall = -(out[0] * seg.normal[0] + out[1] * seg.normal[1]);
            into_wall >= 0.96 && seg.signed_dist(fc[0], fc[1]).abs() <= WALL_FLUSH_M && seg.covers(fc[0], fc[1], 0.03)
        }) {
            if !normals.iter().any(|n| (n[0] * seg.normal[0] + n[1] * seg.normal[1]).abs() > 0.92) {
                normals.push(seg.normal);
            }
        }
    }
    if normals.len() < 2 {
        let corners = o.clamped(room).obb_corners();
        for seg in &walls {
            if corners.iter().any(|&[px, py]| seg.dist_xy(px, py) <= WALL_FLUSH_M)
                && !normals.iter().any(|n| (n[0] * seg.normal[0] + n[1] * seg.normal[1]).abs() > 0.92)
            {
                normals.push(seg.normal);
            }
        }
    }
    match normals.len() {
        0 => TreatmentZone::Freestanding,
        1 => TreatmentZone::Wall,
        _ => TreatmentZone::Corner,
    }
}

/// Accumulate normalized particle-velocity coupling `|∇ψ_m|² / k_m²` at sample point `p`
/// using centered finite differences (`eps = 0.01 m`, falling back to one-sided near walls)
/// for freestanding porous absorbers without a rigid backing boundary.
pub(crate) fn accumulate_velocity_coupling(
    room: RoomDims,
    model: &crate::room::ModalModel,
    p: crate::room::Point3,
    weight: f64,
    out: &mut [f64],
    scratch_a: &mut [f64],
    scratch_b: &mut [f64],
) {
    use crate::room::Point3;
    let eps = 0.01_f64;
    let c = model.c.max(1.0);
    let axes = [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)];
    let mut grad2 = vec![0.0_f64; out.len()];
    for (ax, ay, az) in axes {
        let pm = room.clamp(Point3::new(p.x - eps * ax, p.y - eps * ay, p.z - eps * az), 0.005);
        let pp = room.clamp(Point3::new(p.x + eps * ax, p.y + eps * ay, p.z + eps * az), 0.005);
        let step = (pp.x - pm.x) * ax + (pp.y - pm.y) * ay + (pp.z - pm.z) * az;
        if step.abs() < 1e-4 {
            continue;
        }
        model.shapes_into(&pm, scratch_a);
        model.shapes_into(&pp, scratch_b);
        let inv_step = 1.0 / step;
        for (g2, (&va, &vb)) in grad2.iter_mut().zip(scratch_a.iter().zip(scratch_b.iter())) {
            let d = (vb - va) * inv_step;
            *g2 += d * d;
        }
    }
    for (acc, (&g2, m)) in out.iter_mut().zip(grad2.iter().zip(&model.modes)) {
        let k2 = (m.omega / c).powi(2);
        if k2 > 1e-8 {
            *acc += weight * (g2 / k2);
        }
    }
}
