//! Distance-lock kinematics for dragging and nudging speakers and the listening group.

use super::{clamp_xy, object_index, Controller, WALL_MARGIN_M};
use sph_core::channels::Role;
use sph_core::planner::{clamp_speaker_pos, AimFrame, Layout, PlannedSpeaker, RoomObject};
use sph_core::room::{Point3, RoomDims};
use std::f64::consts::PI;

pub(super) const FIT_TOL_M: f64 = 1e-3;

/// Interactive distance-locking constraints for dragging/nudging the listening triangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct DistanceLocks {
    /// Lock Left ↔ Right speaker spacing (drag L or R to move the pair rigidly).
    pub(super) lr: bool,
    /// Lock Head ↔ Speakers distance (drag Seat to move the group; drag L/R to orbit or move group if L–R also locked).
    pub(super) head: bool,
}

/// The mirror lock and the distance locks.
pub(super) type Locks = (bool, DistanceLocks);

/// A step that replaced the room and its locks: undo and redo, which only know layouts, bring the
/// locks back with it.
#[derive(Clone, Debug)]
pub(super) struct LockSwitch {
    before: (Layout, Locks),
    after: (Layout, Locks),
    undone: bool,
}

/// How many [`LockSwitch`]es are remembered: as many as steps that can be undone.
const MAX_LOCK_SWITCHES: usize = 100;

pub(super) fn locks_of(c: &Controller) -> Locks {
    (c.mirror_lock, c.distance_locks())
}

/// Remember that the step from `before` to the layout now shown changed the locks.
pub(super) fn remember_locks(c: &mut Controller, before: (Layout, Locks)) {
    let after = (c.layout.clone(), locks_of(c));
    if before.0 != after.0 {
        c.lock_switches.push(LockSwitch { before, after, undone: false });
        let extra = c.lock_switches.len().saturating_sub(MAX_LOCK_SWITCHES);
        c.lock_switches.drain(..extra);
    }
}

/// After a new room replaced the one in `before` and turned the distance locks off: remember that
/// for undo. If it is the same room as before, there is no step to undo, and the locks stay on.
pub(super) fn locks_after_new_room(c: &mut Controller, before: (Layout, Locks)) -> Locks {
    if before.0 == c.layout {
        (c.mirror_lock, c.lr_distance_lock, c.head_distance_lock) = (before.1 .0, before.1 .1.lr, before.1 .1.head);
    } else {
        remember_locks(c, before);
    }
    locks_of(c)
}

/// A new step: what was undone cannot be redone any more.
pub(super) fn forget_undone(steps: &mut Vec<LockSwitch>) {
    steps.retain(|s| !s.undone);
}

/// After undo or redo from `was` to the layout now shown: if that step had changed the locks, put
/// them back, and keep those it had for the way back.
pub(super) fn locks_on_history(c: &mut Controller, was: &Layout, is_undo: bool) {
    // Settings that change without a step of their own.
    let same = |a: &Layout, b: &Layout| {
        *a == Layout { rating_limits: a.rating_limits, bass_shelf_db: a.bass_shelf_db, ..b.clone() }
    };
    let now = locks_of(c);
    let (steps, shown) = (&mut c.lock_switches, &c.layout);
    let found = if is_undo {
        // The last one that is not undone yet.
        steps.iter_mut().rev().find(|s| !s.undone && same(was, &s.after.0) && same(shown, &s.before.0)).map(|s| {
            (s.after.1, s.undone) = (now, true);
            s.before.1
        })
    } else {
        steps.iter_mut().find(|s| s.undone && same(was, &s.before.0) && same(shown, &s.after.0)).map(|s| {
            (s.before.1, s.undone) = (now, false);
            s.after.1
        })
    };
    if let Some((mirror, locks)) = found {
        (c.mirror_lock, c.lr_distance_lock, c.head_distance_lock) = (mirror, locks.lr, locks.head);
    }
}

/// The locked distance that differs between `before` and `after`, by the name the plan uses.
pub(super) fn locked_distance_changed(before: &Layout, after: &Layout, locks: DistanceLocks) -> Option<&'static str> {
    const TOL_M: f64 = 0.01;
    let differs = |a: f64, b: f64| (a - b).abs() > TOL_M;
    let apart = |l: &Layout| lr_indices(l).map(|(li, ri)| l.speakers[li].pos.dist(&l.speakers[ri].pos));
    if locks.lr && apart(before).zip(apart(after)).is_some_and(|(a, b)| differs(a, b)) {
        return Some("L–R");
    }
    let to_head = |l: &Layout, i: usize| l.speakers[i].pos.dist(&l.seat);
    let head =
        locks.head && head_group_speakers(before).iter().any(|&i| differs(to_head(before, i), to_head(after, i)));
    head.then_some("Head–Spk")
}

/// Indices of the primary `(Left, Right)` speaker pair, if both exist.
pub(super) fn lr_indices(layout: &Layout) -> Option<(usize, usize)> {
    let li = layout.speakers.iter().position(|s| s.role == Role::Left)?;
    let ri = layout.speakers.iter().position(|s| s.role == Role::Right)?;
    Some((li, ri))
}

/// Main speakers coupled to the listening head when `head` distance lock is enabled.
///
/// Uses `{Left, Right}` (+ `Center` if present) when a stereo pair exists, matching the front
/// soundstage without letting side-wall surrounds block lateral drags. Falls back to all
/// non-subwoofer speakers when no L/R pair exists.
pub(super) fn head_group_speakers(layout: &Layout) -> Vec<usize> {
    if let Some((li, ri)) = lr_indices(layout) {
        let mut out = vec![li, ri];
        if let Some(ci) = layout.speakers.iter().position(|s| s.role == Role::Center) {
            out.push(ci);
        }
        out.sort_unstable();
        out.dedup();
        out
    } else {
        layout.speakers.iter().enumerate().filter(|(_, s)| !s.role.is_sub()).map(|(i, _)| i).collect()
    }
}

/// Item indices (`0` = seat, `1 + sp_idx` = speaker) moved together when `item_idx` is moved.
pub(super) fn coupled_move_items(
    layout: &Layout,
    item_idx: usize,
    mirror_lock: bool,
    locks: DistanceLocks,
) -> Vec<usize> {
    if object_index(layout, item_idx).is_some() {
        return vec![item_idx];
    }
    if item_idx == 0 {
        if locks.head {
            let mut items = vec![0];
            items.extend(head_group_speakers(layout).into_iter().map(|i| 1 + i));
            return items;
        }
        return vec![0];
    }
    let sp_idx = item_idx - 1;
    if sp_idx >= layout.speakers.len() {
        return Vec::new();
    }
    let lr = lr_indices(layout);
    let in_lr = lr.is_some_and(|(li, ri)| sp_idx == li || sp_idx == ri);
    let head_group = head_group_speakers(layout);
    let in_head_group = head_group.contains(&sp_idx);
    if locks.head && locks.lr && in_head_group {
        let mut items = vec![0];
        items.extend(head_group.into_iter().map(|i| 1 + i));
        return items;
    }
    if locks.lr && !locks.head && in_lr {
        if let Some((li, ri)) = lr {
            return vec![1 + li, 1 + ri];
        }
    }
    let mut items = vec![item_idx];
    if mirror_lock {
        if let Some(partner) = layout.mirror_of(sp_idx) {
            items.push(1 + partner);
        }
    }
    items
}

pub(super) fn seat_fits_at(room: RoomDims, seat: Point3, x: f64, y: f64) -> bool {
    let clamped = room.clamp(Point3::new(x, y, seat.z), WALL_MARGIN_M);
    (clamped.x - x).hypot(clamped.y - y) <= FIT_TOL_M
}

pub(super) fn speaker_fits_at(
    room: RoomDims,
    seat: Point3,
    frame: AimFrame,
    sp: &PlannedSpeaker,
    x: f64,
    y: f64,
) -> bool {
    let mut probe = *sp;
    probe.pos.x = x;
    probe.pos.y = y;
    let clamped = clamp_speaker_pos(room, seat, frame, &probe, 0.0);
    (clamped.x - x).hypot(clamped.y - y) <= FIT_TOL_M
}

pub(super) fn clamp_z_to_ceiling(room: RoomDims, p: &mut Point3) {
    let ceil = room.ceiling_height_at(p.x, p.y);
    let max_z = (ceil - WALL_MARGIN_M).max(WALL_MARGIN_M);
    p.z = p.z.clamp(WALL_MARGIN_M, max_z);
}

/// Clamp a speaker's acoustic height and Tower woofer height under the local ceiling without
/// perturbing rigid-locked `(x, y)` coordinates.
pub(super) fn clamp_speaker_z_to_ceiling(room: RoomDims, sp: &mut PlannedSpeaker) {
    let prev_z = sp.pos.z;
    clamp_z_to_ceiling(room, &mut sp.pos);
    if sp.woofer_z > 0.0 {
        let dz = sp.pos.z - prev_z;
        sp.woofer_z = (sp.woofer_z + dz).clamp(WALL_MARGIN_M, sp.pos.z);
    }
}

/// Unit baseline vector from Left to Right speaker (fallback: right of listener's facing).
pub(super) fn lr_baseline_unit(layout: &Layout, l: Point3, r: Point3) -> (f64, f64) {
    let dx = r.x - l.x;
    let dy = r.y - l.y;
    let len = dx.hypot(dy);
    if len > 1e-6 {
        (dx / len, dy / len)
    } else {
        let (fx, fy) = layout.facing();
        (-fy, fx)
    }
}

/// Unit normal perpendicular to `u`, pointing from midpoint `m` toward `seat` (fallback `-facing`).
pub(super) fn bisector_to_seat_unit(layout: &Layout, m: (f64, f64), u: (f64, f64)) -> (f64, f64) {
    let n1 = (-u.1, u.0);
    let to_seat = (layout.seat.x - m.0, layout.seat.y - m.1);
    let dot = to_seat.0 * n1.0 + to_seat.1 * n1.1;
    if dot.abs() > 1e-6 {
        if dot > 0.0 {
            n1
        } else {
            (-n1.0, -n1.1)
        }
    } else {
        let (fx, fy) = layout.facing();
        if -fx * n1.0 - fy * n1.1 >= 0.0 {
            n1
        } else {
            (-n1.0, -n1.1)
        }
    }
}

fn search_max_t(mut fits: impl FnMut(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..22 {
        let mid = 0.5 * (lo + hi);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Translate `seat` (if `include_seat`) and `speaker_indices` rigidly by as much of
/// `(req_dx, req_dy)` as fits inside the room, sliding smoothly along walls without squishing
/// any locked inter-item distance.
pub(super) fn translate_group(
    layout: &mut Layout,
    include_seat: bool,
    speaker_indices: &[usize],
    req_dx: f64,
    req_dy: f64,
) -> (f64, f64) {
    if req_dx.abs() < 1e-9 && req_dy.abs() < 1e-9 {
        return (0.0, 0.0);
    }
    let room = layout.room;
    let base_seat = layout.seat;
    let frame = layout.aim_frame();
    let fits = |dx: f64, dy: f64| -> bool {
        let seat_cand =
            if include_seat { Point3::new(base_seat.x + dx, base_seat.y + dy, base_seat.z) } else { base_seat };
        if include_seat && !seat_fits_at(room, base_seat, seat_cand.x, seat_cand.y) {
            return false;
        }
        speaker_indices.iter().all(|&i| {
            let sp = &layout.speakers[i];
            speaker_fits_at(room, seat_cand, frame, sp, sp.pos.x + dx, sp.pos.y + dy)
        })
    };

    let (cx, cy) = if fits(req_dx, req_dy) {
        (req_dx, req_dy)
    } else if !fits(0.0, 0.0) {
        (0.0, 0.0)
    } else {
        let slide_xy = |start_x: f64, start_y: f64| -> (f64, f64) {
            let mut x = start_x;
            let mut y = start_y;
            let rx = req_dx - x;
            if rx.abs() > 1e-6 {
                x += search_max_t(|s| fits(x + s * rx, y)) * rx;
            }
            let ry = req_dy - y;
            if ry.abs() > 1e-6 {
                y += search_max_t(|s| fits(x, y + s * ry)) * ry;
            }
            (x, y)
        };
        let slide_yx = |start_x: f64, start_y: f64| -> (f64, f64) {
            let mut x = start_x;
            let mut y = start_y;
            let ry = req_dy - y;
            if ry.abs() > 1e-6 {
                y += search_max_t(|s| fits(x, y + s * ry)) * ry;
            }
            let rx = req_dx - x;
            if rx.abs() > 1e-6 {
                x += search_max_t(|s| fits(x + s * rx, y)) * rx;
            }
            (x, y)
        };
        let t = search_max_t(|s| fits(s * req_dx, s * req_dy));
        let candidates = [slide_xy(t * req_dx, t * req_dy), slide_xy(0.0, 0.0), slide_yx(0.0, 0.0)];
        candidates
            .into_iter()
            .min_by(|a, b| {
                let da = (a.0 - req_dx).hypot(a.1 - req_dy);
                let db = (b.0 - req_dx).hypot(b.1 - req_dy);
                da.total_cmp(&db)
            })
            .unwrap_or((0.0, 0.0))
    };

    if cx.abs() < 1e-9 && cy.abs() < 1e-9 {
        return (0.0, 0.0);
    }
    if include_seat {
        layout.seat.x += cx;
        layout.seat.y += cy;
        clamp_z_to_ceiling(room, &mut layout.seat);
    }
    for &i in speaker_indices {
        layout.speakers[i].pos.x += cx;
        layout.speakers[i].pos.y += cy;
        clamp_speaker_z_to_ceiling(room, &mut layout.speakers[i]);
    }
    if include_seat {
        let new_frame = layout.aim_frame();
        let new_seat = layout.seat;
        for (i, sp) in layout.speakers.iter_mut().enumerate() {
            if !speaker_indices.contains(&i) {
                sp.pos = clamp_speaker_pos(room, new_seat, new_frame, sp, 0.0);
            }
        }
    }
    (cx, cy)
}

/// Orbit speaker `sp_idx` (and its mirror partner if `mirror_lock`) around `layout.seat` at a
/// constant horizontal radius so `Head ↔ Speaker` distance stays locked while L–R widens/narrows.
fn orbit_speaker_around_seat(layout: &mut Layout, sp_idx: usize, x: f64, y: f64, mirror_lock: bool) {
    let room = layout.room;
    let seat = layout.seat;
    let frame = layout.aim_frame();
    let cur = layout.speakers[sp_idx].pos;
    let radius = (cur.x - seat.x).hypot(cur.y - seat.y);
    let vx = x - seat.x;
    let vy = y - seat.y;
    if radius < 1e-4 || vx.hypot(vy) < 1e-5 {
        return;
    }
    let cur_ang = (cur.y - seat.y).atan2(cur.x - seat.x);
    let tgt_ang = vy.atan2(vx);
    let d_ang = (tgt_ang - cur_ang + PI).rem_euclid(2.0 * PI) - PI;
    let partner = if mirror_lock { layout.mirror_of(sp_idx) } else { None };

    type OrbitPos = ((f64, f64), Option<(f64, f64)>);
    let eval = |t: f64| -> Option<OrbitPos> {
        let ang = cur_ang + t * d_ang;
        let px = seat.x + radius * ang.cos();
        let py = seat.y + radius * ang.sin();
        if !speaker_fits_at(room, seat, frame, &layout.speakers[sp_idx], px, py) {
            return None;
        }
        if let Some(p_idx) = partner {
            let mp = layout.mirror_point(Point3::new(px, py, layout.speakers[p_idx].pos.z));
            if !speaker_fits_at(room, seat, frame, &layout.speakers[p_idx], mp.x, mp.y) {
                return None;
            }
            Some(((px, py), Some((mp.x, mp.y))))
        } else {
            Some(((px, py), None))
        }
    };

    let chosen = eval(1.0).or_else(|| {
        eval(0.0)?;
        let t = search_max_t(|s| eval(s).is_some());
        eval(t)
    });

    if let Some(((px, py), partner_xy)) = chosen {
        layout.speakers[sp_idx].pos.x = px;
        layout.speakers[sp_idx].pos.y = py;
        clamp_speaker_z_to_ceiling(room, &mut layout.speakers[sp_idx]);
        if let (Some(p_idx), Some((mx, my))) = (partner, partner_xy) {
            layout.speakers[p_idx].pos.x = mx;
            layout.speakers[p_idx].pos.y = my;
            clamp_speaker_z_to_ceiling(room, &mut layout.speakers[p_idx]);
        }
    }
}

/// Move item `item_idx` to `(x, y)` respecting both `mirror_lock` and interactive `DistanceLocks`.
pub(super) fn apply_item_move_with_locks(
    layout: &mut Layout,
    item_idx: usize,
    x: f64,
    y: f64,
    mirror_lock: bool,
    locks: DistanceLocks,
) {
    if let Some(k) = object_index(layout, item_idx) {
        let o = layout.objects[k];
        let moved = RoomObject { x: x - 0.5 * o.w, y: y - 0.5 * o.d, ..o };
        if o.auto_snaps_to_wall() && layout.room.is_polygon() {
            // An air-gapped wall panel dragged along or gently off its current wall has already
            // been mapped to its exact offset footprint by `footprint_for_panel_at`; don't snap it
            // back to 0 offset while it stays within `WALL_FLUSH_M` of its wall.
            let already_mounted_with_gap = o.is_wall_panel()
                && o.air_gap.is_some_and(|g| g > 0.0)
                && sph_core::mounting::is_wall_mounted(layout.room, &moved);
            if !already_mounted_with_gap {
                let snap_dist = if o.kind.is_opening() {
                    0.18
                } else if o.is_wall_panel() && o.air_gap.is_some() {
                    0.05
                } else {
                    0.09
                };
                if let Some(snapped) = moved.snap_to_nearest_wall(layout.room, snap_dist) {
                    let keep_straight_door_corner = !o.is_rotated()
                        && !snapped.is_rotated()
                        && o.kind == sph_core::planner::ObjectKind::Door
                        && sph_core::openings::standing_wall(layout.room, &moved).is_some();
                    if !keep_straight_door_corner {
                        layout.objects[k] = snapped;
                        return;
                    }
                }
            }
        }
        layout.objects[k] = moved.clamped(layout.room);
        return;
    }
    if item_idx == 0 {
        if locks.head {
            let group = head_group_speakers(layout);
            if !group.is_empty() {
                translate_group(layout, true, &group, x - layout.seat.x, y - layout.seat.y);
                return;
            }
        }
        let (nx, ny) = clamp_xy(layout.room, x, y);
        layout.seat.x = nx;
        layout.seat.y = ny;
        clamp_z_to_ceiling(layout.room, &mut layout.seat);
        let frame = layout.aim_frame();
        let room = layout.room;
        let seat = layout.seat;
        for sp in &mut layout.speakers {
            let clamped = clamp_speaker_pos(room, seat, frame, sp, 0.0);
            sp.pos.x = clamped.x;
            sp.pos.y = clamped.y;
            clamp_speaker_z_to_ceiling(room, sp);
        }
        return;
    }
    let sp_idx = item_idx - 1;
    if sp_idx >= layout.speakers.len() {
        return;
    }
    let lr = lr_indices(layout);
    let in_lr = lr.is_some_and(|(li, ri)| sp_idx == li || sp_idx == ri);
    let head_group = head_group_speakers(layout);
    let in_head_group = head_group.contains(&sp_idx);

    if locks.head && locks.lr && in_head_group {
        let cur = layout.speakers[sp_idx].pos;
        translate_group(layout, true, &head_group, x - cur.x, y - cur.y);
        return;
    }
    if locks.lr && !locks.head && in_lr {
        if let Some((li, ri)) = lr {
            let cur = layout.speakers[sp_idx].pos;
            translate_group(layout, false, &[li, ri], x - cur.x, y - cur.y);
            return;
        }
    }
    if locks.head && !locks.lr && in_head_group {
        orbit_speaker_around_seat(layout, sp_idx, x, y, mirror_lock);
        return;
    }

    let frame = layout.aim_frame();
    let partner = if mirror_lock { layout.mirror_of(sp_idx) } else { None };
    let mut probe = layout.speakers[sp_idx];
    probe.pos.x = x;
    probe.pos.y = y;
    let clamped = clamp_speaker_pos(layout.room, layout.seat, frame, &probe, 0.0);
    let mirrored = layout.mirror_point(clamped);
    layout.speakers[sp_idx].pos.x = clamped.x;
    layout.speakers[sp_idx].pos.y = clamped.y;
    clamp_speaker_z_to_ceiling(layout.room, &mut layout.speakers[sp_idx]);
    if let Some(partner) = partner {
        let mut partner_probe = layout.speakers[partner];
        partner_probe.pos.x = mirrored.x;
        partner_probe.pos.y = mirrored.y;
        let mc = clamp_speaker_pos(layout.room, layout.seat, frame, &partner_probe, 0.0);
        layout.speakers[partner].pos.x = mc.x;
        layout.speakers[partner].pos.y = mc.y;
        clamp_speaker_z_to_ceiling(layout.room, &mut layout.speakers[partner]);
    }
}
