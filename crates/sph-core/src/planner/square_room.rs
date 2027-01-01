//! Square-room stacked-mode detection and 1-click non-destructive playbook layouts.

use super::frame::{around, left_of, Dir, CORNER_GAP_M};
use super::layout::{arrange_rect, corner_half_spacing, surround_angle};
use super::*;
use crate::channels::Role;
use crate::room::{Point3, RoomDims};
use crate::units;
use std::f64::consts::SQRT_2;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq)]
pub struct StackedModeInfo {
    pub freq_hz: f64,
    pub label: String,
    pub modes_text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SquareRoomDiagnosis {
    pub active: bool,
    pub ratio_label: String,
    pub headline: String,
    pub detail: String,
    pub stacked_modes: Vec<StackedModeInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquarePlaybookAction {
    DiagonalCorner,
    AsymmetricOffset,
    SeatOnlyShift,
    SecondSubPreview,
}

impl SquarePlaybookAction {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::DiagonalCorner),
            1 => Some(Self::AsymmetricOffset),
            2 => Some(Self::SeatOnlyShift),
            3 => Some(Self::SecondSubPreview),
            _ => None,
        }
    }
}

/// Detect whether `room` is nearly square (`0.88 ≤ L/W ≤ 1.12`) or stacks two or more low-order
/// axial modes (`≤ 180 Hz`) within `4.5%` frequency.
pub fn diagnose_square_room(room: RoomDims) -> SquareRoomDiagnosis {
    let [x0, y0, x1, y1] = room.main_box();
    let w = (x1 - x0).max(0.5);
    let l = (y1 - y0).max(0.5);
    let h = room.height.max(0.5);
    let ratio = l / w;
    let is_square = (0.88..=1.12).contains(&ratio);

    let c = SPEED_OF_SOUND;
    let mut axial: Vec<(f64, String)> = Vec::new();
    for (axis_name, dim) in [("Length", l), ("Width", w), ("Height", h)] {
        for n in 1..=3_u32 {
            let f = n as f64 * c / (2.0 * dim);
            if f <= 180.0 {
                let idx = match axis_name {
                    "Length" => format!("({n},0,0)"),
                    "Width" => format!("(0,{n},0)"),
                    _ => format!("(0,0,{n})"),
                };
                axial.push((f, format!("{axis_name} {idx}")));
            }
        }
    }
    axial.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut clusters: Vec<StackedModeInfo> = Vec::new();
    let mut i = 0;
    while i < axial.len() {
        let f0 = axial[i].0;
        let mut names = vec![axial[i].1.clone()];
        let mut sum = f0;
        let mut j = i + 1;
        while j < axial.len() && (axial[j].0 - f0) / f0 <= 0.045 {
            names.push(axial[j].1.clone());
            sum += axial[j].0;
            j += 1;
        }
        if names.len() >= 2 {
            let avg = sum / names.len() as f64;
            clusters.push(StackedModeInfo {
                freq_hz: avg,
                label: format!("{avg:.0} Hz"),
                modes_text: names.join(" + "),
            });
        }
        i = j;
    }

    let active = is_square || !clusters.is_empty();
    if !active {
        return SquareRoomDiagnosis { ratio_label: format!("{ratio:.2}:1"), ..Default::default() };
    }

    clusters.truncate(3);
    let headline = if is_square {
        format!("Square room ({w:.1} × {l:.1} m) · stacked modes")
    } else {
        "Stacked room modes detected".to_string()
    };
    let detail = if is_square {
        "Length and width excite the same bass frequencies together. Try a non-destructive layout preview below (Ctrl+Z undoes immediately).".to_string()
    } else {
        "Two or more axial resonances coincide in this room. Preview a quick placement shift below to see if it tames the worst nulls.".to_string()
    };
    SquareRoomDiagnosis {
        active: true,
        ratio_label: format!("{ratio:.2}:1"),
        headline,
        detail,
        stacked_modes: clusters,
    }
}

/// Build a non-destructive preview layout for one of the four square-room playbook moves, with what
/// it did; or say why there is none. Pinned items and the distances in `keep` stay as they are, and
/// what it moves keeps clear of the walls and the furniture.
pub fn build_playbook_layout(
    layout: &Layout,
    action: SquarePlaybookAction,
    keep: KeepDistances,
) -> Result<(Layout, String), &'static str> {
    let room = safe_room(layout.room);
    match action {
        SquarePlaybookAction::DiagonalCorner => build_diagonal_corner(layout, room, keep),
        SquarePlaybookAction::AsymmetricOffset => build_asymmetric_offset(layout, room, keep),
        SquarePlaybookAction::SeatOnlyShift => build_seat_only_shift(layout, keep),
        SquarePlaybookAction::SecondSubPreview => build_second_sub_preview(layout, room),
    }
}

/// The active Left and Right speakers, if they and the seat are free to move together.
fn free_lr(layout: &Layout) -> Result<(usize, usize), &'static str> {
    let (li, ri) = active_lr(layout).ok_or("Add Left and Right speakers first to preview this layout.")?;
    if layout.seat_pinned || layout.speakers[li].pinned || layout.speakers[ri].pinned {
        return Err("This moves the seat and the Left and Right speakers together: unpin them first.");
    }
    Ok((li, ri))
}

/// Whether the seat is on a sofa or clear of it, not half on its edge.
fn seat_off_sofa_edge(layout: &Layout) -> bool {
    const ON_IT_M: f64 = 0.2;
    let clear = RoomRules::default().off_sofa - 1e-6;
    let gap = |o: &RoomObject| o.gap(layout.seat.x, layout.seat.y);
    let sofas = layout.objects.iter().filter(|o| !o.disabled && o.kind == ObjectKind::Sofa);
    sofas.map(gap).all(|gap| gap >= clear || gap <= -ON_IT_M)
}

/// Whether the seat and the speakers `moved` stand where they can in `cand`, with Left and Right in
/// sight of the seat. The other speakers stay where they were: the seat only keeps clear of them.
fn stands(cand: &Layout, room: RoomDims, moved: &[usize], what: OptimizeWhat) -> bool {
    let mut check = cand.clone();
    let seat = cand.seat;
    for (_, sp) in check.speakers.iter_mut().enumerate().filter(|(i, s)| !moved.contains(i) && !s.disabled) {
        if what.seat && (sp.pos.x - seat.x).hypot(sp.pos.y - seat.y) < 0.6 {
            return false;
        }
        sp.pinned = true;
        // One that stays need not stand in front of the listener.
        sp.disabled = what.seat;
    }
    if !candidate_valid(&check, room, what) || (what.seat && !seat_off_sofa_edge(cand)) {
        return false;
    }
    let obstacles = direct_obstacles(room, &cand.objects);
    !what.seat
        || active_lr(cand).is_none_or(|(li, ri)| {
            [li, ri].into_iter().map(|i| cand.speakers[i].pos).all(|p| {
                !room.segment_blocked_2d(p.x, p.y, seat.x, seat.y)
                    && objects_blocking_segment(p, seat, &obstacles, None).next().is_none()
            })
        })
}

/// [`stands`] for a seat that is only shifted: a bed or a sofa it was on in `before` and stays on, and
/// what it was too near to and does not come nearer to, is no obstacle to it, only to the speakers.
fn stands_as_before(before: &Layout, cand: &Layout, room: RoomDims, moved: &[usize]) -> bool {
    let (from, to) = (before.seat, cand.seat);
    let mut rest = cand.clone();
    rest.objects.retain(|&o| {
        // How far it is from the seat, part `t` of the way.
        let gap = |t: f64| o.gap(from.x + t * (to.x - from.x), from.y + t * (to.y - from.y));
        let was = gap(0.0);
        let no_worse =
            if was <= 0.0 { gap(1.0) <= 0.0 } else { (1..=8).all(|k| gap(f64::from(k) / 8.0) >= was - 1e-9) };
        let alone = Layout { objects: vec![o], ..before.clone() };
        let seat = OptimizeWhat { seat: true, mains: false, subs: false };
        !no_worse || (seat_off_sofa_edge(&alone) && movable_clear_of_objects(&alone, room, seat))
    });
    let mut speakers = cand.clone();
    for (i, sp) in speakers.speakers.iter_mut().enumerate() {
        sp.pinned |= !moved.contains(&i);
    }
    let mains = OptimizeWhat { seat: false, mains: true, subs: false };
    stands(&rest, room, moved, SEAT_AND_MAINS) && movable_clear_of_objects(&speakers, room, mains)
}

/// Pull speaker `i` in until its cabinet is inside the walls.
fn pull_in(cand: &mut Layout, room: RoomDims, i: usize) {
    cand.speakers[i].pos = fit_cabinet_oriented(room, cand.seat, cand.aim_frame(), &cand.speakers[i]);
}

const SEAT_AND_MAINS: OptimizeWhat = OptimizeWhat { seat: true, mains: true, subs: false };

/// The main speakers that go along when the seat, Left and Right move.
fn free_mains(layout: &Layout) -> Vec<usize> {
    let goes = |s: &PlannedSpeaker| !s.pinned && !s.disabled && !s.role.is_sub() && s.role != Role::Other;
    layout.speakers.iter().enumerate().filter(|(_, s)| goes(s)).map(|(i, _)| i).collect()
}

/// Where the walls of `corner` meet: at the corner of the rectangle to arrange in, or of the main
/// room where that rectangle ends in the middle of a wall. `None` where there is no such corner.
fn corner_point(room: RoomDims, corner: Anchor) -> Option<(f64, f64)> {
    let d = corner.dir();
    let (sx, sy) = (d.0.signum(), d.1.signum());
    let of = |[x0, y0, x1, y1]: [f64; 4]| (if sx < 0.0 { x0 } else { x1 }, if sy < 0.0 { y0 } else { y1 });
    // Floor on the near side of both walls, and none beyond either.
    let meet = |&(x, y): &(f64, f64)| {
        room.contains_xy(x - 0.3 * sx, y - 0.3 * sy)
            && !room.contains_xy(x + 0.05 * sx, y - 0.3 * sy)
            && !room.contains_xy(x - 0.3 * sx, y + 0.05 * sy)
    };
    [of(arrange_rect(room, corner)), of(room.main_box())].into_iter().find(meet)
}

/// Left, Right and the seat turned to a corner of the room: the one that sounds best of the two
/// beside the way the listener faces, else of the others. They keep their distances if there is
/// room, or stand closer together where those are not locked.
fn build_diagonal_corner(
    layout: &Layout,
    room: RoomDims,
    keep: KeepDistances,
) -> Result<(Layout, String), &'static str> {
    let (li, ri) = free_lr(layout)?;
    let moved = free_mains(layout);
    let now = KeptLengths::of(layout, KeepDistances { lr: true, head: true }, None);
    let (Some(spacing), Some(head)) = (now.spacing, now.head()) else {
        return Err("Add Left and Right speakers first to preview this layout.");
    };
    let up = |i: usize| layout.speakers[i].pos.z - layout.seat.z;
    let facing = layout.facing();
    let along = |a: &Anchor| a.dir().0 * facing.0 + a.dir().1 * facing.1;
    let diagonal = Anchor::ALL.into_iter().filter(|a| a.wall().is_none());
    let mut corners: Vec<(Anchor, (f64, f64))> =
        diagonal.clone().filter_map(|a| corner_point(room, a).map(|at| (a, at))).collect();
    if corners.is_empty() {
        // No two walls square to each other, in a room drawn with slanted ones.
        corners.extend(diagonal.map(|a| {
            let [x0, y0, x1, y1] = arrange_rect(room, a);
            (a, (if a.dir().0 < 0.0 { x0 } else { x1 }, if a.dir().1 < 0.0 { y0 } else { y1 }))
        }));
    }
    corners.sort_by(|a, b| along(&b.0).total_cmp(&along(&a.0)));

    // `half` the spacing and `ahead` of the seat, as near the corner as there is room.
    let place = |corner: Anchor, (ax, ay): (f64, f64), half: f64, ahead: f64| -> Option<Layout> {
        let d = corner.dir();
        let lv = left_of(d);
        (0..=30).find_map(|step| {
            let off = half + CORNER_GAP_M * SQRT_2 + 0.05 * step as f64;
            let (mx, my) = (ax - d.0 * off, ay - d.1 * off);
            let mut cand = layout.clone();
            (cand.seat.x, cand.seat.y) = (mx - d.0 * ahead, my - d.1 * ahead);
            for &i in &moved {
                let role = cand.speakers[i].role;
                let side = if i == li {
                    half
                } else if i == ri {
                    -half
                } else {
                    0.0
                };
                let p = cand.speakers[i].pos;
                cand.speakers[i].pos = match surround_angle(role) {
                    Some(angle) => around(room, cand.seat, d, angle, half.hypot(ahead), p.z),
                    None => Point3::new(mx + lv.0 * side, my + lv.1 * side, p.z),
                };
            }
            keep_centre(layout, &mut cand, keep);
            for &i in moved.iter().filter(|&&i| i != li && i != ri) {
                pull_in(&mut cand, room, i);
            }
            stands(&cand, room, &moved, SEAT_AND_MAINS).then_some(cand)
        })
    };
    let (beside, others): (Vec<_>, Vec<_>) = corners.into_iter().partition(|(a, _)| along(a) > 0.2);
    for scale in [1.0, 0.85, 0.7, 0.55, 0.0] {
        for tier in [&beside, &others] {
            let found = tier.iter().filter_map(|&(corner, at)| {
                let [x0, y0, x1, y1] = arrange_rect(room, corner);
                let small = corner_half_spacing(x1 - x0, y1 - y0);
                let half = if keep.lr { 0.5 * spacing } else { (0.5 * spacing * scale).max(small.min(0.5 * spacing)) };
                // Not so far that the two seem to stand close together.
                let head = if keep.head { head } else { (head * scale).min(2.4 * half).max((2.0 * half).min(head)) };
                let ahead = floor_dist_sq(head, up(li), up(ri)) - half * half;
                place(corner, at, half, (ahead > 0.0).then(|| ahead.sqrt())?)
            });
            let best = found.map(|l| (analyze(&l).scores.overall, l)).reduce(|a, b| if b.0 > a.0 { b } else { a });
            if let Some((_, best)) = best {
                return Ok((best, "45° corner diagonal preview (breaks stacked length/width modes)".to_string()));
            }
        }
    }
    Err("No corner of this room has space for the seat and the Left and Right speakers.")
}

/// With the distance to the seat locked, a centre speaker that moved is as far from it as before.
fn keep_centre(before: &Layout, cand: &mut Layout, keep: KeepDistances) {
    let centre = before.speakers.iter().position(|s| s.role == Role::Center && !s.disabled && !s.pinned);
    let Some(ci) = centre.filter(|_| keep.head) else { return };
    let (seat, facing) = (cand.seat, cand.facing());
    let pos = &mut cand.speakers[ci].pos;
    let floor = (before.speakers[ci].pos.dist(&before.seat).powi(2) - (pos.z - seat.z).powi(2)).max(0.0).sqrt();
    (pos.x, pos.y) = (seat.x + floor * facing.0, seat.y + floor * facing.1);
}

/// The seat and the main speakers moved sideways together, off the middle between the walls beside
/// the seat, and a little away from the wall ahead.
fn build_asymmetric_offset(
    layout: &Layout,
    room: RoomDims,
    keep: KeepDistances,
) -> Result<(Layout, String), &'static str> {
    free_lr(layout)?;
    let moved = free_mains(layout);
    let axis = layout.mirror_axis();
    let lv = left_of(axis);
    let gap = |way: Dir| ray_to_wall(room, layout.seat, way).1;
    let (left, right) = (gap(lv), gap((-lv.0, -lv.1)));
    let behind = gap((-axis.0, -axis.1));
    let (wide, deep) = (left + right, gap(axis) + behind);
    let back = (0.06 * deep).clamp(0.12, 0.30);
    // To the side with more room first.
    let first = if left >= right { 1.0 } else { -1.0 };
    for share in [0.10, 0.075, 0.05] {
        for side in [first, -first] {
            let shift = share * wide * side;
            // How far off the middle that leaves the seat: no use if it goes to it.
            if (0.5 * (left - right) - shift).abs() < 0.05 * wide - 1e-6 {
                continue;
            }
            // A seat too near to the wall behind it comes forward to where it may be.
            for depth in [back, 0.5 * back, (behind - 0.301).min(0.0)] {
                let by = |p: &mut Point3, depth: f64| {
                    p.x += shift * lv.0 - depth * axis.0;
                    p.y += shift * lv.1 - depth * axis.1;
                };
                let mut cand = layout.clone();
                by(&mut cand.seat, depth);
                for &i in &moved {
                    let with_seat = keep.head || surround_angle(cand.speakers[i].role).is_some();
                    by(&mut cand.speakers[i].pos, if with_seat { depth } else { 0.5 * depth });
                    if surround_angle(cand.speakers[i].role).is_some() {
                        pull_in(&mut cand, room, i);
                    }
                }
                if stands_as_before(layout, &cand, room, &moved) {
                    let by = units::short(shift.abs());
                    return Ok((cand, format!("Off-center preview (shifted {by} to break symmetry)")));
                }
            }
        }
    }
    Err("There is no space beside the seat and the speakers to shift them off-center.")
}

fn build_seat_only_shift(layout: &Layout, keep: KeepDistances) -> Result<(Layout, String), &'static str> {
    if layout.seat_pinned {
        return Err("The seat is pinned: unpin it first to preview this layout.");
    }
    let saved_pins: Vec<bool> = layout.speakers.iter().map(|s| s.pinned).collect();
    let mut pinned = layout.clone();
    for sp in &mut pinned.speakers {
        sp.pinned = true;
    }
    let cancel = AtomicBool::new(false);
    let what = OptimizeWhat { seat: true, mains: false, subs: false };
    let best = optimize_keeping(&pinned, what, keep, &cancel);
    let moved = |l: &Layout| (l.seat.x - layout.seat.x).hypot(l.seat.y - layout.seat.y);
    let Some(mut best) = best.filter(|l| moved(l) >= 0.01) else {
        return Err(if keep.head {
            "The seat stays: no better place keeps its distance to the speakers, which is locked."
        } else {
            "The seat is already at the best place the model finds."
        });
    };
    if !seat_off_sofa_edge(&best) {
        return Err("The best place the model finds for the seat is at the edge of the sofa.");
    }
    for (sp, was_pinned) in best.speakers.iter_mut().zip(saved_pins) {
        sp.pinned = was_pinned;
    }
    let by = units::short(moved(&best));
    Ok((best, format!("Seat-only shift preview (moved {by}; speakers stayed put)")))
}

/// The first wall from `from` straight on `way`: how far it is, and from where to where it goes
/// across that way. What hangs in line with it on the far side of a bay or a chimney breast is the
/// same wall, and behind a breast it is the wall the breast stands out from.
fn wall_past_breast(
    room: RoomDims,
    walls: &[crate::room::WallSegment],
    from: (f64, f64),
    way: Dir,
) -> Option<(f64, f64, f64)> {
    let across = |x: f64, y: f64| if way.0 == 0.0 { x } else { y };
    let see = |from: (f64, f64)| -> Option<(f64, f64, f64)> {
        let (depth, hit) = crate::room::ray_hit_walls_2d(walls, from.0, from.1, way.0, way.1)?;
        let at = across(from.0, from.1);
        let (a, b) = walls
            .iter()
            .filter(|s| hit.signed_dist(s.x0, s.y0).abs() < 0.01 && hit.signed_dist(s.x1, s.y1).abs() < 0.01)
            .map(|s| (across(s.x0, s.y0), across(s.x1, s.y1)))
            .fold((at, at), |(a, b), (p, q)| (a.min(p).min(q), b.max(p).max(q)));
        Some((depth, a, b))
    };
    let first = see(from)?;
    let beside = |at: f64| {
        let p = if way.0 == 0.0 { (at, from.1) } else { (from.0, at) };
        room.contains_xy(p.0, p.1).then(|| see(p)).flatten().filter(|w| w.0 > first.0 + 0.05)
    };
    match (beside(first.1 - 0.05), beside(first.2 + 0.05)) {
        (Some(p), Some(q)) => Some(if p.0 <= q.0 { p } else { q }),
        _ => Some(first),
    }
}

fn build_second_sub_preview(layout: &Layout, room: RoomDims) -> Result<(Layout, String), &'static str> {
    const NO_SPACE: &str = "There is no space for a subwoofer in the middle of the front or back wall.";
    // From a bay, the walls are those of the main room beside it.
    let [bx0, by0, bx1, by1] = room.main_box();
    let seat = layout.seat;
    let seat = Point3 { x: seat.x.clamp(bx0 + 0.01, bx1 - 0.01), y: seat.y.clamp(by0 + 0.01, by1 - 0.01), ..seat };
    let to_wall = |from: Point3, way: Dir| ray_to_wall(room, from, way).1;
    let (front, behind) = ((0.0, -1.0), (0.0, 1.0));
    let walls = room.wall_segments();
    let wall = |way: Dir| wall_past_breast(room, &walls, (seat.x, seat.y), way);
    // The room from side to side where the seat is, and the middle there of the wall `way`.
    let x0 = wall((-1.0, 0.0)).map_or(bx0, |w| (seat.x - w.0).max(bx0));
    let x1 = wall((1.0, 0.0)).map_or(bx1, |w| (seat.x + w.0).min(bx1));
    let middle = |way: Dir| wall(way).map_or(0.5 * (x0 + x1), |(_, a, b)| 0.5 * (a.max(x0) + b.min(x1)));
    // Subwoofer `idx` at the middle of the front or the back wall, or as near it as there is space.
    // Those in `moving` are still to be moved, so they are not in its way.
    let place = |from: &Layout, idx: usize, back: bool, moving: &[usize]| -> Option<Layout> {
        let way = if back { behind } else { front };
        let mid = middle(way);
        let steps = (0.4 * (x1 - x0) / 0.1) as i32;
        (0..=2 * steps).find_map(|k| {
            let aside = 0.1 * ((k + 1) / 2) as f64 * if k % 2 == 0 { 1.0 } else { -1.0 };
            let mut cand = from.clone();
            let x = (mid + aside).clamp(x0, x1);
            let gap = to_wall(Point3 { x, ..seat }, way) - 0.35;
            let p = &mut cand.speakers[idx].pos;
            (p.x, p.y) = (x, if back { seat.y + gap } else { seat.y - gap });
            pull_in(&mut cand, room, idx);
            let at = cand.speakers[idx].pos;
            let apart = cand.speakers.iter().enumerate().all(|(i, s)| {
                let other = i != idx && !s.disabled && s.role.is_sub() && !moving.contains(&i);
                !other || (s.pos.x - at.x).hypot(s.pos.y - at.y) >= 0.5
            });
            if !apart {
                return None;
            }
            stands(&cand, room, &[idx], OptimizeWhat { seat: false, mains: false, subs: true }).then_some(cand)
        })
    };
    let at_back = |l: &Layout, i: usize| {
        let p = l.speakers[i].pos;
        to_wall(p, front) > to_wall(p, behind)
    };
    let subs: Vec<usize> =
        layout.speakers.iter().enumerate().filter(|(_, s)| !s.disabled && s.role.is_sub()).map(|(i, _)| i).collect();
    let mut out = layout.clone();
    let text = match subs[..] {
        [] => {
            out.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(seat.x, seat.y, 0.25)));
            out = place(&out, layout.speakers.len(), false, &[]).ok_or(NO_SPACE)?;
            "Added sub preview at front-wall midpoint"
        }
        [only] => {
            let back = !at_back(layout, only);
            out.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(seat.x, seat.y, 0.25)));
            out = place(&out, layout.speakers.len(), back, &[]).ok_or(NO_SPACE)?;
            "Added 2nd sub preview at opposite wall midpoint (Welti)"
        }
        _ => {
            // One that is pinned stays, and another goes to the wall across from it.
            let (stay, free): (Vec<usize>, Vec<usize>) = subs.iter().partition(|&&i| out.speakers[i].pinned);
            let to = match (stay.first(), &free[..]) {
                (_, []) => return Err("The subwoofers are pinned: unpin them first to preview this layout."),
                (Some(&stays), [goes, ..]) => vec![(*goes, !at_back(layout, stays))],
                (None, [a, b, ..]) => vec![(*a, false), (*b, true)],
                (None, [a]) => vec![(*a, false)],
            };
            for (k, &(i, back)) in to.iter().enumerate() {
                let moving: Vec<usize> = to[k + 1..].iter().map(|m| m.0).collect();
                out = place(&out, i, back, &moving).ok_or(NO_SPACE)?;
            }
            "Moved subs to opposite wall midpoints (Welti)"
        }
    };
    Ok((out, text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_square_room_and_ignores_golden_ratio() {
        let sq = RoomDims::new(4.0, 4.0, 2.6);
        let d = diagnose_square_room(sq);
        assert!(d.active);
        assert!(!d.stacked_modes.is_empty());

        let rect = RoomDims::new(3.1, 5.0, 2.7);
        let d2 = diagnose_square_room(rect);
        assert!(!d2.active || d2.ratio_label != "1.00:1");
    }

    #[test]
    fn playbook_actions_produce_valid_layouts() {
        let base = Layout::preset(RoomDims::new(4.0, 4.0, 2.6), LayoutPreset::Stereo);
        for action in [
            SquarePlaybookAction::DiagonalCorner,
            SquarePlaybookAction::AsymmetricOffset,
            SquarePlaybookAction::SeatOnlyShift,
            SquarePlaybookAction::SecondSubPreview,
        ] {
            let (cand, msg) = build_playbook_layout(&base, action, KeepDistances::default()).expect("preview layout");
            assert!(!msg.is_empty());
            assert!(safe_room(cand.room).contains_xy(cand.seat.x, cand.seat.y));
        }
        let (with_sub, _) =
            build_playbook_layout(&base, SquarePlaybookAction::SecondSubPreview, KeepDistances::default()).unwrap();
        assert_eq!(with_sub.speakers.iter().filter(|s| s.role.is_sub()).count(), 1);
    }

    const ALL: [SquarePlaybookAction; 4] = [
        SquarePlaybookAction::DiagonalCorner,
        SquarePlaybookAction::AsymmetricOffset,
        SquarePlaybookAction::SeatOnlyShift,
        SquarePlaybookAction::SecondSubPreview,
    ];
    const TOGETHER: [SquarePlaybookAction; 2] =
        [SquarePlaybookAction::DiagonalCorner, SquarePlaybookAction::AsymmetricOffset];

    /// An L-shaped room, nearly square around its cutout, with a sofa along the wall of the cutout
    /// and the seat and the speakers in the longer part.
    fn l_room() -> Layout {
        let room = RoomDims::new(9.5, 10.2, 2.7).with_footprint(crate::room::Footprint::LShape {
            corner: crate::room::CutoutCorner::FrontLeft,
            cut_width: 4.0,
            cut_length: 6.4,
        });
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        lay.speakers[0].pos = Point3::new(4.95, 1.8, 1.0);
        lay.speakers[1].pos = Point3::new(8.55, 1.8, 1.0);
        lay.seat = Point3::new(6.75, 5.2, 1.1);
        lay.objects.push(RoomObject::sized(ObjectKind::Sofa, 4.2, 2.9, 0.95, 2.1));
        lay
    }

    fn lengths(l: &Layout) -> (f64, f64) {
        let now = KeptLengths::of(l, KeepDistances { lr: true, head: true }, None);
        (now.spacing.unwrap(), now.head().unwrap())
    }

    #[test]
    fn moves_stay_in_the_room_and_off_the_furniture() {
        for square in [false, true] {
            let mut lay =
                if square { Layout::preset(RoomDims::new(4.6, 4.6, 2.6), LayoutPreset::Surround51) } else { l_room() };
            assert!(diagnose_square_room(lay.room).active);
            for anchor in [None, Some(Anchor::BackWall), Some(Anchor::RightWall)] {
                if let Some(anchor) = anchor {
                    lay = lay.arrange(anchor);
                }
                for action in ALL {
                    let ctx = format!("square {square} {anchor:?} {action:?}");
                    let (now, _) = match build_playbook_layout(&lay, action, KeepDistances::default()) {
                        Ok(found) => found,
                        // The search for a seat may find that it is at the best place.
                        Err(why) => {
                            assert_eq!(action, SquarePlaybookAction::SeatOnlyShift, "{ctx}: {why}");
                            continue;
                        }
                    };
                    let what = match action {
                        SquarePlaybookAction::SeatOnlyShift => OptimizeWhat { seat: true, mains: false, subs: false },
                        SquarePlaybookAction::SecondSubPreview => {
                            OptimizeWhat { seat: false, mains: false, subs: true }
                        }
                        _ => SEAT_AND_MAINS,
                    };
                    assert!(candidate_valid(&now, safe_room(now.room), what), "{ctx} {now:?}");
                    assert!(seat_off_sofa_edge(&now) || action == SquarePlaybookAction::SecondSubPreview, "{ctx}");
                    if TOGETHER.contains(&action) {
                        // As good for the stereo image as it was, or good.
                        let (was, a) = (analyze(&lay), analyze(&now));
                        let (angle, image) = (a.stereo_angle_deg.unwrap(), a.scores.image.unwrap());
                        assert!(angle > 40.0_f64.min(was.stereo_angle_deg.unwrap() - 5.0), "{ctx} {angle}");
                        assert!(image > 60.0_f64.min(was.scores.image.unwrap() - 10.0), "{ctx} {image}");
                    }
                    if action == SquarePlaybookAction::DiagonalCorner {
                        assert!(now.anchor().wall().is_none(), "{ctx} {:?}", now.anchor());
                    }
                }
            }
        }
    }

    #[test]
    fn locked_distances_stay_as_they_are() {
        for base in [l_room(), Layout::preset(RoomDims::new(4.6, 4.6, 2.6), LayoutPreset::Surround51)] {
            let (spacing, head) = lengths(&base);
            for keep in [(true, false), (false, true), (true, true)] {
                let keep = KeepDistances { lr: keep.0, head: keep.1 };
                for action in ALL {
                    let Ok((now, _)) = build_playbook_layout(&base, action, keep) else { continue };
                    let (s, h) = lengths(&now);
                    assert!(!keep.lr || (s - spacing).abs() < 0.01, "{action:?} {keep:?} {s} {spacing}");
                    assert!(!keep.head || (h - head).abs() < 0.01, "{action:?} {keep:?} {h} {head}");
                }
            }
        }
        // There is space for both moves in the L-shaped room without changing any distance.
        for action in TOGETHER {
            assert!(build_playbook_layout(&l_room(), action, KeepDistances { lr: true, head: true }).is_ok());
        }
    }

    #[test]
    fn pinned_items_stay_where_they_are() {
        let keep = KeepDistances::default();
        for pin in 0..3 {
            let mut lay = l_room();
            match pin {
                0 => lay.seat_pinned = true,
                _ => lay.speakers[pin - 1].pinned = true,
            }
            for action in TOGETHER {
                assert!(build_playbook_layout(&lay, action, keep).unwrap_err().contains("unpin"));
            }
            match build_playbook_layout(&lay, SquarePlaybookAction::SeatOnlyShift, keep) {
                Ok((now, _)) => {
                    assert!(pin > 0 && !now.seat_pinned);
                    let as_before = |(a, b): (&PlannedSpeaker, &PlannedSpeaker)| a.pos == b.pos && a.pinned == b.pinned;
                    assert!(now.speakers.iter().zip(&lay.speakers).all(as_before));
                }
                Err(_) => assert_eq!(pin, 0),
            }
        }
        // A pinned surround speaker does not hold the others back, nor do they take it along.
        let mut lay = Layout::preset(RoomDims::new(4.6, 4.6, 2.6), LayoutPreset::Surround51);
        let i = lay.speakers.iter().position(|s| s.role == Role::SurroundLeft).unwrap();
        lay.speakers[i].pinned = true;
        for action in TOGETHER {
            let (now, _) = build_playbook_layout(&lay, action, keep).unwrap();
            assert!(now.speakers[i].pos == lay.speakers[i].pos && now.speakers[i].pinned, "{action:?}");
        }
    }

    #[test]
    fn a_new_subwoofer_stands_at_a_wall_of_the_part_the_seat_is_in() {
        let sub = SquarePlaybookAction::SecondSubPreview;
        let mut lay = l_room();
        for back in [false, true] {
            (lay, _) = build_playbook_layout(&lay, sub, KeepDistances::default()).unwrap();
            let p = lay.speakers.last().unwrap().pos;
            assert!((p.x - 6.75).abs() < 0.05, "{p:?}");
            assert!(if back { p.y > 9.4 } else { p.y < 0.8 }, "{p:?}");
        }
        // Where something stands in the middle, it goes beside it.
        let mut lay = l_room();
        lay.objects.push(RoomObject::sized(ObjectKind::Cabinet, 6.25, 0.0, 1.0, 0.45));
        let (now, _) = build_playbook_layout(&lay, sub, KeepDistances::default()).unwrap();
        let p = now.speakers.last().unwrap().pos;
        assert!((0.4..1.5).contains(&(p.x - 6.75).abs()) && p.y < 0.8, "{p:?}");
    }

    #[test]
    fn a_subwoofer_goes_to_a_wall_and_across_from_a_pinned_one() {
        let sub = SquarePlaybookAction::SecondSubPreview;
        let keep = KeepDistances::default();
        // The largest rectangle in this room ends in open floor beside the small cutout.
        let room = RoomDims::new(5.0, 5.0, 2.6).with_footprint(crate::room::Footprint::LShape {
            corner: crate::room::CutoutCorner::FrontLeft,
            cut_width: 2.0,
            cut_length: 1.5,
        });
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        lay.seat = Point3::new(2.5, 3.2, 1.1);
        let (now, _) = build_playbook_layout(&lay, sub, keep).unwrap();
        let p = now.speakers.last().unwrap().pos;
        // The front wall goes from 2 to 5 m.
        assert!((p.x - 3.5).abs() < 0.05 && p.y < 0.5, "{p:?}");

        let mut lay = Layout::preset(RoomDims::new(4.6, 4.6, 2.6), LayoutPreset::Stereo);
        for (x, y) in [(2.3, 4.25), (0.5, 0.35)] {
            lay.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(x, y, 0.25)));
        }
        lay.speakers[2].pinned = true;
        let (now, _) = build_playbook_layout(&lay, sub, keep).unwrap();
        assert_eq!(now.speakers[2].pos, lay.speakers[2].pos);
        assert!(now.speakers[3].pos.y < 0.8, "{:?}", now.speakers[3].pos);
        lay.speakers[3].pinned = true;
        assert!(build_playbook_layout(&lay, sub, keep).is_err());
    }

    #[test]
    fn a_speaker_that_stays_behind_the_listener_is_no_obstacle() {
        let mut lay = Layout::preset(RoomDims::new(4.6, 4.6, 2.6), LayoutPreset::Stereo);
        lay.speakers.push(PlannedSpeaker::new(Role::Other, Point3::new(2.3, 4.2, 1.0)));
        for action in TOGETHER {
            let (now, _) = build_playbook_layout(&lay, action, KeepDistances::default()).unwrap();
            assert!(now.speakers[2].pos == lay.speakers[2].pos && !now.speakers[2].disabled, "{action:?}");
        }
    }

    #[test]
    fn a_corner_is_where_two_walls_meet() {
        // Two breasts in the middle of the front and back walls, and a room with a cutout, also drawn.
        let breast = crate::room::WallNotch { width: 1.5, depth: 0.4, offset: 0.0 };
        let mut notched = RoomDims::new(5.0, 5.0, 2.6);
        notched.extra_notches[crate::room::SlopeWall::Front.index()] = Some(breast);
        notched.extra_notches[crate::room::SlopeWall::Back.index()] = Some(breast);
        let l = l_room().room;
        for room in [RoomDims::new(5.0, 5.0, 2.6), notched, l, l.to_polygon()] {
            for a in Anchor::ALL.into_iter().filter(|a| a.wall().is_none()) {
                assert!(corner_point(room, a).is_some(), "{room:?} {a:?}");
            }
        }
    }

    #[test]
    fn a_corner_move_stands_in_a_corner_whatever_the_room_is_held_as() {
        for room in [l_room().room, l_room().room.to_polygon()] {
            let lay = Layout { room, ..l_room() }.arrange(Anchor::BackWall);
            let (now, _) =
                build_playbook_layout(&lay, SquarePlaybookAction::DiagonalCorner, KeepDistances::default()).unwrap();
            for sp in &now.speakers[..2] {
                assert!(room.signed_wall_distance_xy(sp.pos.x, sp.pos.y) < 1.8, "{:?}", sp.pos);
            }
            let (l, r) = (now.speakers[0].pos, now.speakers[1].pos);
            let at = corner_point(room, now.anchor()).unwrap();
            assert!((0.5 * (l.x + r.x) - at.0).hypot(0.5 * (l.y + r.y) - at.1) < 3.5, "{l:?} {r:?} {at:?}");
        }
    }

    #[test]
    fn subwoofers_go_by_the_walls_of_a_drawn_room_and_round_a_bay() {
        let sub = SquarePlaybookAction::SecondSubPreview;
        let keep = KeepDistances::default();
        // The seat is in the arm that is not the largest rectangle.
        let room = RoomDims::new(10.0, 10.0, 2.6)
            .with_footprint(crate::room::Footprint::LShape {
                corner: crate::room::CutoutCorner::FrontLeft,
                cut_width: 6.0,
                cut_length: 5.0,
            })
            .to_polygon();
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        lay.seat = Point3::new(8.0, 2.5, 1.1);
        let (now, _) = build_playbook_layout(&lay, sub, keep).unwrap();
        let p = now.speakers.last().unwrap().pos;
        assert!((p.x - 8.0).abs() < 0.05 && p.y < 0.6, "{p:?}");

        // The seat is in a bay in the back wall, one subwoofer at that wall beside the bay.
        let bay = crate::room::Bay {
            wall: crate::room::SlopeWall::Back,
            offset: 0.0,
            opening: 2.4,
            front: 1.8,
            depth: 1.5,
            head_gap: 0.3,
            glass: crate::planner::WindowSpec::default(),
        };
        let room = RoomDims { bay: Some(bay), length: 6.5, ..RoomDims::new(5.0, 5.0, 2.6) };
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        lay.seat = Point3::new(2.5, 5.6, 1.1);
        lay.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(0.4, 4.65, 0.25)));
        let (now, _) = build_playbook_layout(&lay, sub, keep).unwrap();
        assert!(now.speakers.last().unwrap().pos.y < 0.8, "{:?}", now.speakers.last().unwrap().pos);
    }

    #[test]
    fn a_subwoofer_goes_to_the_middle_of_the_whole_wall() {
        let sub = SquarePlaybookAction::SecondSubPreview;
        let keep = KeepDistances::default();
        let added = |room: RoomDims, seat: (f64, f64)| {
            let mut lay = Layout::preset(room, LayoutPreset::Stereo);
            lay.seat = Point3::new(seat.0, seat.1, 1.1);
            build_playbook_layout(&lay, sub, keep).unwrap().0.speakers.last().unwrap().pos
        };
        // A chimney breast beside the middle, and one just off it.
        for (offset, y) in [(1.0, 0.35), (0.2, 0.75)] {
            let mut room = RoomDims::new(5.0, 5.0, 2.6);
            room.extra_notches[crate::room::SlopeWall::Front.index()] =
                Some(crate::room::WallNotch { width: 1.0, depth: 0.4, offset });
            let p = added(room, (2.5, 3.2));
            assert!((p.x - 2.5).abs() < 0.05 && (p.y - y).abs() < 0.1, "{offset} {p:?}");
        }
        // A chimney breast in the left wall moves nothing.
        let mut room = RoomDims::new(5.0, 5.0, 2.6);
        room.extra_notches[crate::room::SlopeWall::Left.index()] =
            Some(crate::room::WallNotch { width: 1.2, depth: 0.4, offset: 0.0 });
        let p = added(room, (2.5, 3.0));
        assert!((p.x - 2.5).abs() < 0.05 && p.y < 0.5, "{p:?}");
        // The cutout is wider than half the room, and the seat faces the front wall beside it.
        let l = crate::room::Footprint::LShape {
            corner: crate::room::CutoutCorner::FrontLeft,
            cut_width: 3.0,
            cut_length: 1.5,
        };
        let p = added(RoomDims::new(5.0, 5.0, 2.6).with_footprint(l), (3.5, 3.2));
        assert!((p.x - 4.0).abs() < 0.05 && p.y < 0.5, "{p:?}");
        // The seat is in a bay in the left wall.
        let bay = crate::room::Bay {
            wall: crate::room::SlopeWall::Left,
            offset: 0.0,
            opening: 2.4,
            front: 1.8,
            depth: 1.5,
            head_gap: 0.3,
            glass: crate::planner::WindowSpec::default(),
        };
        let p = added(RoomDims { bay: Some(bay), width: 6.5, ..RoomDims::new(5.0, 5.0, 2.6) }, (0.9, 2.5));
        assert!((p.x - 4.0).abs() < 0.05 && p.y < 0.5, "{p:?}");

        // Two more subwoofers already stand where the first two go.
        let mut lay = Layout::preset(RoomDims::new(5.0, 5.0, 2.6), LayoutPreset::Stereo);
        for (x, y) in [(0.35, 2.5), (4.65, 2.5), (2.5, 0.35), (2.5, 4.65)] {
            lay.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(x, y, 0.25)));
        }
        let (now, _) = build_playbook_layout(&lay, sub, keep).unwrap();
        for (a, b) in [(2, 4), (3, 5)] {
            let (a, b) = (now.speakers[a].pos, now.speakers[b].pos);
            assert!((a.y - b.y).abs() < 0.1 && (0.5..0.8).contains(&(a.x - b.x).abs()), "{a:?} {b:?}");
        }
        // The first two are pinned in front: the third goes to the back wall.
        lay.speakers.truncate(5);
        (lay.speakers[2].pos.x, lay.speakers[2].pos.y) = (0.35, 0.35);
        (lay.speakers[3].pos.x, lay.speakers[3].pos.y) = (4.65, 0.35);
        (lay.speakers[2].pinned, lay.speakers[3].pinned) = (true, true);
        let (now, _) = build_playbook_layout(&lay, sub, keep).unwrap();
        let p = now.speakers[4].pos;
        assert!((p.x - 2.5).abs() < 0.05 && p.y > 4.5, "{p:?}");
        assert_eq!(now.speakers[2].pos, lay.speakers[2].pos);
    }

    #[test]
    fn a_seat_on_a_bed_can_be_shifted_with_the_speakers() {
        let mut lay = Layout::preset(RoomDims::new(4.0, 4.0, 2.6), LayoutPreset::Stereo);
        lay.seat = Point3::new(2.0, 2.864, 1.1);
        lay.objects = vec![RoomObject::sized(ObjectKind::Bed, 1.2, 2.0, 1.6, 1.92)];
        let offset = SquarePlaybookAction::AsymmetricOffset;
        let (now, _) = build_playbook_layout(&lay, offset, KeepDistances::default()).unwrap();
        assert!((now.seat.x - 2.0).abs() > 0.15, "{:?}", now.seat);
        // It stays on a narrow one.
        let mut narrow =
            Layout { room: RoomDims::new(5.0, 5.0, 2.6), ..Layout::preset(lay.room, LayoutPreset::Stereo) };
        narrow.seat = Point3::new(2.5, 3.1, 1.1);
        narrow.objects = vec![RoomObject::sized(ObjectKind::Bed, 2.05, 2.9, 0.9, 2.0)];
        if let Ok((now, _)) = build_playbook_layout(&narrow, offset, KeepDistances::default()) {
            let gap = narrow.objects[0].gap(now.seat.x, now.seat.y);
            assert!(gap <= 0.0 || gap >= 0.3, "{:?}", now.seat);
        }
        // With its back near a wall it comes forward a little.
        let mut near = Layout { objects: Vec::new(), ..lay.clone() };
        near.seat.y = 3.75;
        let (now, _) = build_playbook_layout(&near, offset, KeepDistances::default()).unwrap();
        assert!((now.seat.x - 2.0).abs() > 0.15 && (3.6..3.71).contains(&now.seat.y), "{:?}", now.seat);
        // Another thing beside it is still an obstacle: there is one on either side.
        lay.objects = [0.7, 2.3].map(|x| RoomObject::sized(ObjectKind::Cabinet, x, 2.4, 1.0, 1.0)).to_vec();
        assert!(build_playbook_layout(&lay, offset, KeepDistances::default()).is_err());
    }

    #[test]
    fn the_seat_is_not_put_on_the_edge_of_a_sofa() {
        let mut lay = l_room();
        let before = build_playbook_layout(&lay, SquarePlaybookAction::DiagonalCorner, KeepDistances::default());
        let seat = before.unwrap().0.seat;
        // Its long side is just beside where the seat would go.
        lay.objects = vec![RoomObject::sized(ObjectKind::Sofa, seat.x - 1.0, seat.y - 1.0, 0.95, 2.1)];
        assert!(!seat_off_sofa_edge(&Layout { seat, ..lay.clone() }));
        for keep in [false, true] {
            let keep = KeepDistances { lr: keep, head: keep };
            let (now, _) = build_playbook_layout(&lay, SquarePlaybookAction::DiagonalCorner, keep).unwrap();
            assert!(seat_off_sofa_edge(&now), "{:?}", now.seat);
        }
    }
}
