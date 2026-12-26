//! Pure geometric fix calculators for actionable Room planner tips.

use super::tip_actions::{wall_inward, TipAction, TipSegment};
use super::*;
use crate::room::{Point3, RoomDims, SlopeWall, WallSegment};

pub(super) type SpeakerMoves = Vec<(usize, f64, f64)>;

/// Clamp a speaker moved to `pos` so its entire oriented cabinet stays inside `room`.
fn clamp_sp(layout: &Layout, room: RoomDims, sp: &PlannedSpeaker, pos: Point3) -> Point3 {
    let frame = AimFrame::of(room, layout.seat, &layout.speakers, |i| layout.speakers[i].pos);
    let probe = PlannedSpeaker { pos, ..*sp };
    clamp_speaker_pos(room, layout.seat, frame, &probe, 0.0)
}

/// True if the listening seat is unpinned and `cand` fits under the ceiling and clears furniture.
fn seat_target_ok(layout: &Layout, room: RoomDims, cand: Point3) -> bool {
    if layout.seat_pinned || !room.fits_under_ceiling(cand.x, cand.y, cand.z, 0.05) {
        return false;
    }
    let mut probe = layout.clone();
    probe.seat = cand;
    movable_clear_of_objects(&probe, room, OptimizeWhat { seat: true, mains: false, subs: false })
}

/// True if speaker `idx` is unpinned, active, and `pos` fits under the ceiling and clears furniture.
fn speaker_target_ok(layout: &Layout, room: RoomDims, idx: usize, pos: Point3) -> bool {
    let Some(sp) = layout.speakers.get(idx) else { return false };
    if sp.pinned || sp.disabled || !room.fits_under_ceiling(pos.x, pos.y, pos.z, 0.05) {
        return false;
    }
    let frame = AimFrame::of(room, layout.seat, &layout.speakers, |i| layout.speakers[i].pos);
    let probe = PlannedSpeaker { pos, ..*sp };
    cabinet_fits_oriented(room, layout.seat, frame, &probe)
        && speaker_clear_of_objects(room, &layout.objects, layout.seat, frame, &probe)
}

/// Inward normal for pulling away from `wall` near `pos` (uses exact angled-wall normal on
/// custom polygons/bays rather than a cardinal axis).
fn wall_pull_normal(room: RoomDims, pos: Point3, wall: Wall) -> (f64, f64) {
    if !room.is_rectangular() {
        let side = match wall {
            Wall::Left => SlopeWall::Left,
            Wall::Right => SlopeWall::Right,
            Wall::Front => SlopeWall::Front,
            Wall::Back => SlopeWall::Back,
        };
        if let Some(seg) = room
            .wall_segments()
            .into_iter()
            .filter(|s| s.side == side)
            .min_by(|a, b| a.dist_xy(pos.x, pos.y).total_cmp(&b.dist_xy(pos.x, pos.y)))
        {
            return (seg.normal[0], seg.normal[1]);
        }
    }
    wall_inward(wall)
}

/// Target seat `(x, y)` at least `1.05 m` off the back wall, kept safely behind front main speakers.
pub(super) fn seat_off_back_wall_target(
    layout: &Layout,
    room: RoomDims,
    axis: (f64, f64),
    back_gap: f64,
) -> Option<(f64, f64)> {
    if layout.seat_pinned {
        return None;
    }
    let want_shift = (1.05 - back_gap).max(0.0);
    if want_shift < 0.05 {
        return None;
    }
    let mut max_shift = want_shift;
    let mains: Vec<Point3> =
        layout.speakers.iter().filter(|s| s.is_active_main() && is_front_main(s.role)).map(|s| s.pos).collect();
    if !mains.is_empty() {
        let mean_proj =
            mains.iter().map(|p| (p.x - layout.seat.x) * axis.0 + (p.y - layout.seat.y) * axis.1).sum::<f64>()
                / mains.len() as f64;
        if mean_proj > 0.5 {
            max_shift = max_shift.min((mean_proj - 0.85).max(0.0));
        }
    }
    if max_shift < 0.05 {
        return None;
    }
    let cand = room.clamp(
        Point3::new(layout.seat.x + axis.0 * max_shift, layout.seat.y + axis.1 * max_shift, layout.seat.z),
        0.15,
    );
    let (_, _, new_gap) = ray_to_wall(room, cand, (-axis.0, -axis.1));
    (seat_target_ok(layout, room, cand)
        && (new_gap - back_gap) >= 0.05
        && (cand.x - layout.seat.x).hypot(cand.y - layout.seat.y) >= 0.05)
        .then_some((cand.x, cand.y))
}

/// Target seat `(x, y)` moved off the 50% axial room midpoint toward the 38% rule.
pub(super) fn seat_off_midpoint_target(
    layout: &Layout,
    room: RoomDims,
    axis: (f64, f64),
    front_gap: f64,
    back_gap: f64,
) -> Option<(f64, f64)> {
    if layout.seat_pinned {
        return None;
    }
    let span = front_gap + back_gap;
    if span < 1.8 {
        return None;
    }
    let shift_back = -(0.62 * span - front_gap);
    let shift_front = 0.62 * span - back_gap;
    for shift in [shift_back, shift_front] {
        let cand = room
            .clamp(Point3::new(layout.seat.x + axis.0 * shift, layout.seat.y + axis.1 * shift, layout.seat.z), 0.20);
        let (_, _, new_back) = ray_to_wall(room, cand, (-axis.0, -axis.1));
        let (_, _, new_front) = ray_to_wall(room, cand, axis);
        let new_frac = new_front / (new_front + new_back).max(1e-6);
        if seat_target_ok(layout, room, cand)
            && new_back >= 0.90
            && (new_frac - 0.5).abs() >= 0.08
            && (cand.x - layout.seat.x).hypot(cand.y - layout.seat.y) >= 0.08
        {
            return Some((cand.x, cand.y));
        }
    }
    None
}

/// Target seat `(x, y)` projected onto the perpendicular bisector of Left and Right speakers.
pub(super) fn seat_center_lr_target(layout: &Layout, room: RoomDims, li: usize, ri: usize) -> Option<(f64, f64)> {
    if layout.seat_pinned {
        return None;
    }
    let l = layout.speakers[li].pos;
    let r = layout.speakers[ri].pos;
    let dx = r.x - l.x;
    let dy = r.y - l.y;
    let sep = dx.hypot(dy);
    if sep < 0.2 {
        return None;
    }
    let (ux, uy) = (dx / sep, dy / sep);
    let mx = 0.5 * (l.x + r.x);
    let my = 0.5 * (l.y + r.y);
    let along = (layout.seat.x - mx) * ux + (layout.seat.y - my) * uy;
    let cand = room.clamp(Point3::new(layout.seat.x - along * ux, layout.seat.y - along * uy, layout.seat.z), 0.10);
    let old_diff = (l.dist(&layout.seat) - r.dist(&layout.seat)).abs();
    let new_diff = (l.dist(&cand) - r.dist(&cand)).abs();
    (seat_target_ok(layout, room, cand)
        && new_diff + 0.02 < old_diff
        && (cand.x - layout.seat.x).hypot(cand.y - layout.seat.y) >= 0.02)
        .then_some((cand.x, cand.y))
}

/// Shift L and R equally along their separation axis so their side-wall gaps match.
pub(super) fn match_side_wall_gaps_target(
    layout: &Layout,
    room: RoomDims,
    li: usize,
    ri: usize,
) -> Option<SpeakerMoves> {
    let l = layout.speakers[li];
    let r = layout.speakers[ri];
    if l.pinned || r.pinned {
        return None;
    }
    let ((_, l_gap), (_, r_gap)) = side_gaps(room, layout.seat, l.pos, r.pos);
    let old_diff = (l_gap - r_gap).abs();
    let dx = r.pos.x - l.pos.x;
    let dy = r.pos.y - l.pos.y;
    let sep = dx.hypot(dy);
    if sep < 0.2 || old_diff < 0.05 {
        return None;
    }
    let (ux, uy) = (dx / sep, dy / sep);
    let half = 0.5 * (l_gap - r_gap);
    let mut best: Option<(f64, SpeakerMoves)> = None;
    for sign in [-1.0, 1.0] {
        let s = sign * half;
        let nl = clamp_sp(layout, room, &l, Point3::new(l.pos.x + ux * s, l.pos.y + uy * s, l.pos.z));
        let nr = clamp_sp(layout, room, &r, Point3::new(r.pos.x + ux * s, r.pos.y + uy * s, r.pos.z));
        if !speaker_target_ok(layout, room, li, nl) || !speaker_target_ok(layout, room, ri, nr) {
            continue;
        }
        let ((_, ng_l), (_, ng_r)) = side_gaps(room, layout.seat, nl, nr);
        let new_diff = (ng_l - ng_r).abs();
        if new_diff + 0.04 < old_diff && best.as_ref().is_none_or(|(bd, _)| new_diff < *bd) {
            best = Some((new_diff, vec![(li, nl.x, nl.y), (ri, nr.x, nr.y)]));
        }
    }
    best.map(|(_, m)| m)
}

/// Adjust L/R width (or seat distance if the room is too narrow) toward a 60° stereo triangle.
pub(super) fn stereo_angle_60_action(
    layout: &Layout,
    room: RoomDims,
    li: usize,
    ri: usize,
    cur_angle: f64,
) -> Option<(TipAction, Vec<TipSegment>)> {
    let l = layout.speakers[li];
    let r = layout.speakers[ri];
    let seat = layout.seat;
    let dx = r.pos.x - l.pos.x;
    let dy = r.pos.y - l.pos.y;
    let sep = dx.hypot(dy);
    if sep < 0.2 {
        return None;
    }
    let (ux, uy) = (dx / sep, dy / sep);
    let mx = 0.5 * (l.pos.x + r.pos.x);
    let my = 0.5 * (l.pos.y + r.pos.y);
    let d_ms = (mx - seat.x).hypot(my - seat.y);
    if d_ms < 0.4 {
        return None;
    }
    let half = d_ms / 3.0_f64.sqrt();
    let nl = clamp_sp(layout, room, &l, Point3::new(mx - ux * half, my - uy * half, l.pos.z));
    let nr = clamp_sp(layout, room, &r, Point3::new(mx + ux * half, my + uy * half, r.pos.z));
    let new_angle = angle_between(seat, nl, nr);
    if speaker_target_ok(layout, room, li, nl)
        && speaker_target_ok(layout, room, ri, nr)
        && (new_angle - 60.0).abs() + 3.0 < (cur_angle - 60.0).abs()
    {
        let segs =
            vec![TipSegment::arrow(l.pos.x, l.pos.y, nl.x, nl.y), TipSegment::arrow(r.pos.x, r.pos.y, nr.x, nr.y)];
        return Some((
            TipAction::MoveSpeakers { moves: vec![(li, nl.x, nl.y), (ri, nr.x, nr.y)], label: "Aim for 60°".into() },
            segs,
        ));
    }
    let want_d = 0.5 * sep * 3.0_f64.sqrt();
    let fx = (mx - seat.x) / d_ms;
    let fy = (my - seat.y) / d_ms;
    let shift = d_ms - want_d;
    let ns = room.clamp(Point3::new(seat.x + fx * shift, seat.y + fy * shift, seat.z), 0.25);
    let seat_angle = angle_between(ns, l.pos, r.pos);
    if seat_target_ok(layout, room, ns) && (seat_angle - 60.0).abs() + 3.0 < (cur_angle - 60.0).abs() {
        let segs = vec![TipSegment::arrow(seat.x, seat.y, ns.x, ns.y)];
        return Some((TipAction::MoveSeat { x: ns.x, y: ns.y, label: "Aim for 60°".into() }, segs));
    }
    None
}

fn angle_between(seat: Point3, l: Point3, r: Point3) -> f64 {
    let a = (l.x - seat.x).atan2(seat.y - l.y);
    let b = (r.x - seat.x).atan2(seat.y - r.y);
    let diff = (b - a).abs();
    (if diff > std::f64::consts::PI { 2.0 * std::f64::consts::PI - diff } else { diff }).to_degrees()
}

/// Shift a speaker (or L/R pair symmetrically) to `target_dist` from `wall` to spread an Allison dip.
pub(super) fn boundary_end_move_target(
    layout: &Layout,
    room: RoomDims,
    targets: &[usize],
    wall: Wall,
    cur_dist: f64,
    target_dist: f64,
) -> Option<Vec<(usize, f64, f64)>> {
    let delta = target_dist - cur_dist;
    if delta.abs() < 0.05 {
        return None;
    }
    let mut moves = Vec::with_capacity(targets.len());
    for &idx in targets {
        let sp = layout.speakers.get(idx)?;
        if sp.pinned {
            return None;
        }
        let (nx, ny) = wall_pull_normal(room, sp.pos, wall);
        let np = clamp_sp(layout, room, sp, Point3::new(sp.pos.x + nx * delta, sp.pos.y + ny * delta, sp.pos.z));
        if !speaker_target_ok(layout, room, idx, np) {
            return None;
        }
        if (np.x - sp.pos.x).hypot(np.y - sp.pos.y) >= 0.04 {
            moves.push((idx, np.x, np.y));
        }
    }
    (!moves.is_empty()).then_some(moves)
}

/// Best 1-click fix for a subwoofer whose driver is choked against a wall: rotate away if an
/// open direction exists, otherwise pull inward to clear the wall.
#[allow(clippy::too_many_arguments)]
pub(super) fn sub_clearance_fix(
    layout: &Layout,
    room: RoomDims,
    walls: &[WallSegment],
    axis: (f64, f64),
    sp_idx: usize,
    tight_wall: Wall,
    cur_gap: f64,
    g_free: f64,
) -> Option<TipAction> {
    let sp = layout.speakers.get(sp_idx)?;
    let mut best_rot: Option<(Wall, f64)> = None;
    for w in [Wall::Front, Wall::Back, Wall::Left, Wall::Right] {
        let probe = PlannedSpeaker { sub_facing: Some(w), ..*sp };
        let (_, gap) = sub_driver_wall_gap_in(room, walls, axis, &probe);
        if gap >= g_free && best_rot.is_none_or(|(_, bg)| gap > bg) {
            best_rot = Some((w, gap));
        }
    }
    if let Some((facing, _)) = best_rot {
        return Some(TipAction::FixSubClearance {
            speaker: sp_idx,
            facing: Some(facing),
            pos: None,
            label: "Turn away".into(),
        });
    }
    if sp.pinned {
        return None;
    }
    let (nx, ny) = wall_pull_normal(room, sp.pos, tight_wall);
    let shift = (g_free + 0.02 - cur_gap).max(0.05);
    let np = clamp_sp(layout, room, sp, Point3::new(sp.pos.x + nx * shift, sp.pos.y + ny * shift, sp.pos.z));
    (speaker_target_ok(layout, room, sp_idx, np) && (np.x - sp.pos.x).hypot(np.y - sp.pos.y) >= 0.03).then(|| {
        TipAction::FixSubClearance { speaker: sp_idx, facing: None, pos: Some((np.x, np.y)), label: "Pull out".into() }
    })
}

/// Opposite wall midpoints for two active subwoofers (Welti & Devantier, JAES 2006).
pub(super) fn dual_sub_midpoints_target(layout: &Layout, room: RoomDims) -> Option<Vec<(usize, f64, f64)>> {
    let subs: Vec<usize> =
        layout.speakers.iter().enumerate().filter(|(_, s)| s.is_active_sub()).map(|(i, _)| i).collect();
    if subs.len() != 2 {
        return None;
    }
    let s0 = layout.speakers[subs[0]];
    let s1 = layout.speakers[subs[1]];
    if s0.pinned || s1.pinned {
        return None;
    }
    let [mx0, my0, mx1, my1] = room.main_box();
    let cx = 0.5 * (mx0 + mx1);
    let cy = 0.5 * (my0 + my1);
    let m0 = 0.5 * s0.depth() + 0.08;
    let m1 = 0.5 * s1.depth() + 0.08;
    let candidates = [
        [
            clamp_sp(layout, room, &s0, Point3::new(cx, my0 + m0, s0.pos.z)),
            clamp_sp(layout, room, &s1, Point3::new(cx, my1 - m1, s1.pos.z)),
        ],
        [
            clamp_sp(layout, room, &s0, Point3::new(mx0 + m0, cy, s0.pos.z)),
            clamp_sp(layout, room, &s1, Point3::new(mx1 - m1, cy, s1.pos.z)),
        ],
    ];
    let moved = |pair: &[Point3; 2]| {
        (pair[0].x - s0.pos.x).hypot(pair[0].y - s0.pos.y) + (pair[1].x - s1.pos.x).hypot(pair[1].y - s1.pos.y)
    };
    let pair_ok = |pair: &[Point3; 2]| {
        room.contains_xy(pair[0].x, pair[0].y)
            && room.contains_xy(pair[1].x, pair[1].y)
            && speaker_target_ok(layout, room, subs[0], pair[0])
            && speaker_target_ok(layout, room, subs[1], pair[1])
            && moved(pair) >= 0.15
    };
    let chosen = candidates.into_iter().find(pair_ok)?;
    Some(vec![(subs[0], chosen[0].x, chosen[0].y), (subs[1], chosen[1].x, chosen[1].y)])
}

/// Slide the first active, unpinned rug to centre under the front speakers' floor reflection points.
pub(super) fn rug_cover_target(
    layout: &Layout,
    room: RoomDims,
    front_floors: &[&FloorReflection],
) -> Option<(usize, f64, f64)> {
    let (rug_k, rug) =
        layout.objects.iter().enumerate().find(|(_, o)| !o.disabled && !o.pinned && o.kind == ObjectKind::Rug)?;
    if front_floors.is_empty() {
        return None;
    }
    let cx = front_floors.iter().map(|f| f.x).sum::<f64>() / front_floors.len() as f64;
    let cy = front_floors.iter().map(|f| f.y).sum::<f64>() / front_floors.len() as f64;
    let moved = RoomObject { x: cx - 0.5 * rug.w, y: cy - 0.5 * rug.d, ..*rug }.clamped(room);
    let (ox, oy) = rug.centre();
    let (nx, ny) = moved.centre();
    ((nx - ox).hypot(ny - oy) >= 0.04).then_some((rug_k, moved.x, moved.y))
}
