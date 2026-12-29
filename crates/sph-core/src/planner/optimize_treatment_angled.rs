//! Auto-place wall-panel placement helpers for solid non-axis-aligned walls (45° cut corners,
//! splayed rooms, and custom polygon footprints).

use super::{
    angled_wall_backing, movable_clear_of_objects, normalize_angle_deg, obb_overlaps_xy, speaker_clear_of_objects,
    wall_from_side, Layout, ObjectKind, OptimizeWhat, RoomObject, Wall, OBJECT_SEAT_GAP_M,
};
use crate::acoustics::{EarlyReflection, Surface};
use crate::mounting::{backing_wall_coord, mounting};
use crate::room::{RoomDims, WallSegment};

/// Build a wall panel flush against solid angled wall segment `seg` centred at distance `along_m`
/// from `(seg.x0, seg.y0)` along the wall tangent.
pub(super) fn on_angled_wall(panel: &RoomObject, seg: &WallSegment, along_m: f64) -> RoomObject {
    let (long, thick) = (panel.w.max(panel.d), panel.w.min(panel.d));
    let (dx, dy) = (seg.x1 - seg.x0, seg.y1 - seg.y0);
    let len = dx.hypot(dy).max(1e-6);
    let (tx, ty) = (dx / len, dy / len);
    let half = (0.5 * long).min(0.49 * len);
    let proj = along_m.clamp(half, (len - half).max(half));
    let inset = 0.5 * thick + 0.002;
    let cx = seg.x0 + tx * proj + seg.normal[0] * inset;
    let cy = seg.y0 + ty * proj + seg.normal[1] * inset;
    let ang = normalize_angle_deg(dy.atan2(dx).to_degrees());
    RoomObject { x: cx - 0.5 * long, y: cy - 0.5 * thick, w: long, d: thick, angle_deg: ang, ..*panel }
}

/// Candidate spots for `panel` on solid angled walls (`!seg.is_axis() && !seg.bay`) covering
/// strong early reflections.
pub(super) fn angled_reflection_spots(
    room: RoomDims,
    panel: &RoomObject,
    reflections: &[Vec<EarlyReflection>],
    min_energy: f64,
    off_centre_cost: f64,
    energy_of: impl Fn(&EarlyReflection) -> f64,
    is_clear: impl Fn(&RoomObject) -> bool,
) -> Vec<(f64, RoomObject)> {
    let span = panel.w.max(panel.d);
    let half = 0.5 * span;
    let mut out = Vec::new();
    for seg in room.wall_segments().into_iter().filter(|s| !s.is_axis() && !s.bay && s.len() >= span - 1e-3) {
        let len = seg.len().max(1e-6);
        let (tx, ty) = ((seg.x1 - seg.x0) / len, (seg.y1 - seg.y0) / len);
        let pts: Vec<f64> = reflections
            .iter()
            .flatten()
            .filter(|r| matches!(r.surface, Surface::Wall(_)) && energy_of(r) >= min_energy)
            .filter(|r| seg.contains_xy(r.point.x, r.point.y, 0.02))
            .map(|r| (r.point.x - seg.x0) * tx + (r.point.y - seg.y0) * ty)
            .collect();
        if pts.is_empty() {
            continue;
        }
        let mut targets = pts.clone();
        for (i, &a) in pts.iter().enumerate() {
            for &b in &pts[i + 1..] {
                if (a - b).abs() < span {
                    targets.push(0.5 * (a + b));
                }
            }
        }
        for at in targets {
            let centre = at.clamp(half, (len - half).max(half));
            if (centre - at).abs() <= half + 0.02 {
                let spot = on_angled_wall(panel, &seg, centre);
                if is_clear(&spot) {
                    out.push((off_centre_cost * (centre - at).abs(), spot));
                }
            }
        }
    }
    out
}

/// Evenly spaced candidate spots on solid angled walls for spare panels with no specific reflection.
pub(super) fn angled_spare_spots(
    room: RoomDims,
    panel: &RoomObject,
    max_spots: usize,
    is_clear: impl Fn(&RoomObject) -> bool,
) -> Vec<RoomObject> {
    let span = panel.w.max(panel.d);
    let half = 0.5 * span;
    let segs: Vec<WallSegment> =
        room.wall_segments().into_iter().filter(|s| !s.is_axis() && !s.bay && s.len() >= span - 1e-3).collect();
    if segs.is_empty() {
        return Vec::new();
    }
    let total: f64 = segs.iter().map(|s| (s.len() - span).max(0.0)).sum();
    let step = (total / max_spots.max(1) as f64).max(0.25);
    let mut out = Vec::new();
    for seg in segs {
        let usable = (seg.len() - span).max(0.0);
        let n = (usable / step).ceil().max(1.0) as usize;
        for i in 0..=n {
            let at = half + usable * i as f64 / n as f64;
            let spot = on_angled_wall(panel, &seg, at);
            if is_clear(&spot) {
                out.push(spot);
            }
        }
    }
    out
}

/// True when wall panel `o` sits cleanly on a solid angled wall segment, isn't squeezed by a
/// sloped ceiling, stays within the wall segment's endpoints, is clear of furniture in front of
/// the wall (`0.50 m`), and does not cover an opening.
pub(super) fn is_clear_angled(plan: &Layout, room: RoomDims, o: &RoomObject) -> bool {
    const IN_FRONT_M: f64 = 0.50;
    let Some(seg) = angled_wall_backing(room, o) else {
        return false;
    };
    let (bottom, top) = mounting(room, o).panel_z();
    if top - bottom < o.height() - 0.02 {
        return false;
    }
    let span = o.w.max(o.d);
    let (cx, cy) = o.centre();
    let len = seg.len().max(1e-6);
    let (tx, ty) = ((seg.x1 - seg.x0) / len, (seg.y1 - seg.y0) / len);
    let proj = (cx - seg.x0) * tx + (cy - seg.y0) * ty;
    if proj < 0.5 * span - 0.02 || proj > len - 0.5 * span + 0.02 || panel_over_opening(plan, room, o, 0.25) {
        return false;
    }
    // Check 0.50 m in-front clearance against furniture / non-treatment obstacles (matching axis walls).
    let zone_cx = seg.x0 + tx * proj + seg.normal[0] * (0.5 * IN_FRONT_M);
    let zone_cy = seg.y0 + ty * proj + seg.normal[1] * (0.5 * IN_FRONT_M);
    let zone_lo = [zone_cx - 0.5 * span, zone_cy - 0.5 * IN_FRONT_M, bottom];
    let zone_hi = [zone_cx + 0.5 * span, zone_cy + 0.5 * IN_FRONT_M, top];
    let zone_yaw = (seg.y1 - seg.y0).atan2(seg.x1 - seg.x0);
    for other in &plan.objects {
        if other.disabled
            || other.is_ceiling_panel()
            || other.kind == ObjectKind::Rug
            || other.kind.is_treatment()
            || matches!(other.kind, ObjectKind::Window | ObjectKind::Opening | ObjectKind::Door)
        {
            continue;
        }
        if let Some((lo, hi, other_yaw)) = crate::acoustics::obstacle_obb(room, other) {
            if lo[2] < top - 0.01
                && hi[2] > bottom + 0.01
                && obb_overlaps_xy(zone_lo, zone_hi, zone_yaw, lo, hi, other_yaw)
            {
                return false;
            }
        }
    }
    true
}

/// Whether nothing is where the panel `o`, not in `plan` yet, is: it is inside the room and clear
/// of other pieces (via exact 2D OBB SAT + Z overlap), and of the speakers and seat.
pub(super) fn is_free_panel(plan: &Layout, room: RoomDims, o: &RoomObject, at_a_distance: bool) -> bool {
    let mine = mounting(room, o);
    let overlaps = |other: &RoomObject| {
        !other.disabled
            && crate::acoustics::obstacle_obb(room, other).is_some_and(|(lo, hi, other_yaw)| {
                mine.solid.0[2] < hi[2] - 1e-6
                    && mine.solid.1[2] > lo[2] + 1e-6
                    && obb_overlaps_xy(mine.solid.0, mine.solid.1, o.yaw_rad(), lo, hi, other_yaw)
            })
    };
    let c = o.clamped(room);
    let same = [(o.x, c.x), (o.y, c.y), (o.w, c.w), (o.d, c.d), (o.angle_deg, c.angle_deg)]
        .iter()
        .all(|(p, q)| (p - q).abs() < 1e-4);
    same && !plan.objects.iter().any(overlaps) && clear_of_people(plan, room, o, at_a_distance)
}

/// Whether wall panel `o`, not in `plan` yet, hangs over a window, door, opening, bay glass,
/// or on no wall at all (works for both straight axis-aligned walls and custom angled walls,
/// including 90°/180° rotated panels and openings on straight walls).
pub(super) fn panel_over_opening(plan: &Layout, room: RoomDims, o: &RoomObject, in_front_m: f64) -> bool {
    let seg_opt = angled_wall_backing(room, o).or_else(|| {
        let (wall, coord) = backing_wall_coord(room, o)?;
        // Seen on the wall itself: a thick panel, or one a little off the wall, has its middle further in.
        let (cx, cy) = o.centre();
        let (cx, cy) = if matches!(wall, Wall::Left | Wall::Right) { (coord, cy) } else { (cx, coord) };
        room.wall_segments().into_iter().find(|s| {
            s.is_axis()
                && !s.bay
                && wall_from_side(s.side) == wall
                && (s.coord() - coord).abs() <= 1e-3
                && s.contains_xy(cx, cy, 0.08)
        })
    });
    let Some(seg) = seg_opt else {
        return true;
    };
    let len = seg.len().max(1e-6);
    let (tx, ty) = ((seg.x1 - seg.x0) / len, (seg.y1 - seg.y0) / len);
    let (cx, cy) = o.centre();
    let half = 0.5 * o.w.max(o.d);
    let proj = (cx - seg.x0) * tx + (cy - seg.y0) * ty;
    let (p_lo, p_hi) = (proj - half, proj + half);
    let (bottom, top) = mounting(room, o).panel_z();

    let overlaps_angled = |other: &RoomObject| -> bool {
        let Some(m) = crate::openings::angled_opening_mount(room, other) else { return false };
        if !crate::openings::same_wall_segment(m.seg, seg) {
            return false;
        }
        let c = other.clamped(room);
        let (o_z0, o_z1) = match other.kind {
            ObjectKind::Window => crate::openings::window_z(room, other),
            ObjectKind::Opening => (0.0, crate::openings::opening_top(room, &c)),
            ObjectKind::Door => (0.0, crate::openings::door_top(room, &c)),
            _ => return false,
        };
        if bottom >= o_z1 - 0.01 || top <= o_z0 + 0.01 {
            return false;
        }
        let leaf = if other.kind == ObjectKind::Door && other.double_door { 0.5 * m.width } else { 0.0 };
        p_lo < m.s1 + leaf - 1e-3 && p_hi > m.s0 - leaf + 1e-3
    };

    if !seg.is_axis() {
        return plan.objects.iter().filter(|other| !other.disabled && other.kind.is_opening()).any(overlaps_angled);
    }

    let wall = wall_from_side(seg.side);
    let coord = seg.coord();
    let (across, along) = if matches!(wall, Wall::Left | Wall::Right) { (0, 1) } else { (1, 0) };
    let [x0, y0, x1, y1] = o.clamped(room).obb_aabb();
    let (from, to) = if along == 1 { (y0, y1) } else { (x0, x1) };
    let glass = room.wall_segments().iter().any(|s| {
        let (lo, hi) = s.span();
        let same = s.is_axis() && wall_from_side(s.side) == wall && (s.coord() - coord).abs() < 1e-3;
        s.bay && same && from < hi - 1e-3 && to > lo + 1e-3
    });
    let covers = |(lo, hi): ([f64; 3], [f64; 3])| {
        lo[across] < coord + in_front_m
            && hi[across] > coord - in_front_m
            && from < hi[along] - 1e-3
            && to > lo[along] + 1e-3
            && bottom < hi[2] - 0.01
            && top > lo[2] + 0.01
    };
    glass
        || plan.objects.iter().filter(|other| !other.disabled && other.kind.is_opening()).any(|other| {
            overlaps_angled(other)
                || match other.kind {
                    ObjectKind::Window => {
                        crate::openings::window_wall(room, other) == Some(wall)
                            && crate::openings::window_box(room, other).is_some_and(covers)
                    }
                    ObjectKind::Opening => {
                        crate::openings::wall_opening_wall(room, other) == Some(wall)
                            && crate::openings::wall_opening_box(room, other).is_some_and(covers)
                    }
                    ObjectKind::Door => {
                        let c = other.clamped(room);
                        let top = crate::openings::door_top(room, &c);
                        crate::openings::door_wall(room, other) == Some(wall)
                            && covers(([c.x, c.y, 0.0], [c.x + c.w, c.y + c.d, top]))
                    }
                    _ => false,
                }
        })
}

/// World-space 3D axis-aligned enclosing box of `o` (respecting rotation) for straight-wall
/// clearance checks in [`super::optimize_treatment::taken_by`].
pub(super) fn obstacle_aabb(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3])> {
    let (lo, hi, yaw) = crate::acoustics::obstacle_obb(room, o)?;
    if yaw.abs() <= 1e-9 {
        return Some((lo, hi));
    }
    let cs = super::box_obb_corners_xy(lo, hi, yaw);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for [x, y] in cs {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    Some(([x0, y0, lo[2]], [x1, y1, hi[2]]))
}

fn clear_of_people(plan: &Layout, room: RoomDims, o: &RoomObject, at_a_distance: bool) -> bool {
    let speakers = || plan.speakers.iter().filter(|s| !s.disabled);
    if o.is_ceiling_panel() {
        let underside = mounting(room, o).solid.0[2];
        return speakers()
            .all(|s| s.pos.z + s.top_clearance() < underside || o.gap(s.pos.x, s.pos.y) > OBJECT_SEAT_GAP_M);
    }
    if !at_a_distance {
        let o = crate::mounting::occupied(room, o);
        return o.gap(plan.seat.x, plan.seat.y) > 0.0 && speakers().all(|s| o.gap(s.pos.x, s.pos.y) > 0.0);
    }
    let alone = Layout { objects: vec![*o], ..plan.clone() };
    let seat = OptimizeWhat { seat: true, mains: false, subs: false };
    let frame = plan.aim_frame();
    movable_clear_of_objects(&alone, room, seat)
        && speakers().all(|s| speaker_clear_of_objects(room, &alone.objects, plan.seat, frame, s))
}
