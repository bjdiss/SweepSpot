//! Auto-place for the acoustic panels: where the panels that are in the plan do the most good.
//!
//! The panels first go where the strongest early reflections bounce on their way to the listener,
//! found as the 3D simulation finds them ([`crate::acoustics`]), one panel at a time. Panels left
//! over go where they raise the score, or stay where they are. Wall panels go on walls, also those
//! that stand in the room, and ceiling panels stay on the ceiling; a panel keeps its size, height,
//! air gap and type.
//!
//! A wall panel only goes on open wall: clear of windows, doors, bays, bass traps and other
//! panels, and not behind or just in front of anything that reaches above its bottom edge.

use super::*;
use crate::acoustics::{first_reflections_at, EarlyReflection, Surface};
use crate::mounting::{backing_wall_coord, mounting};

/// Reflections that arrive later than this after the direct sound are not "early", ms.
const EARLY_MS: f64 = 20.0;
/// The octave bands a reflection is weighed over: 250 Hz to 4 kHz.
const BANDS: std::ops::Range<usize> = 1..6;
/// A panel goes to a reflection if that takes away at least this much energy, relative to the
/// direct sound of one speaker (about −17 dB).
const MIN_GAIN: f64 = 0.02;
/// Panels without a reflection to treat only move for this many points of the score.
const MIN_POINTS: f64 = 0.25;
/// An object this close to a wall stands in front of it, m.
const IN_FRONT_M: f64 = 0.5;
/// How far the bounce may be off the middle of a panel costs this much energy per metre: it only
/// decides between spots that are equally good otherwise.
const OFF_CENTRE: f64 = 0.002;
/// What moving at all costs, so that a panel that already does its work stays.
const MOVING: f64 = 0.001;
/// How many spots are tried for a panel that has no reflection to treat.
const SPARE_SPOTS: usize = 40;

/// What [`auto_place`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub layout: Layout,
    /// How many panels it moved.
    pub panels_moved: usize,
    /// How much weaker the early reflections at the seat are than before, dB (with `panels_moved`).
    pub reflections_drop_db: f64,
}

/// Whether Auto-place may move the object: an active 5/10/15 cm panel that is not pinned.
pub fn movable_panel(o: &RoomObject) -> bool {
    !o.disabled && !o.pinned && o.kind.is_wall_panel()
}

/// Whether `o` is a panel that Auto-place may move and that is not on a wall yet, nor under the
/// ceiling: it goes on a wall wherever there is room for it.
pub fn panel_off_the_wall(room: RoomDims, o: &RoomObject) -> bool {
    movable_panel(o) && !o.is_ceiling_panel() && backing_wall_coord(safe_room(room), o).is_none()
}

/// Whether `layout` has anything that [`auto_place`] may move with these choices.
pub fn anything_to_place(layout: &Layout, what: OptimizeWhat, treatment: bool) -> bool {
    let speakers = |sub: bool| layout.speakers.iter().any(|s| !s.pinned && !s.disabled && s.role.is_sub() == sub);
    !layout.speakers.is_empty()
        && ((what.seat && !layout.seat_pinned)
            || (what.mains && speakers(false))
            || (what.subs && speakers(true))
            || (treatment && has_mains(layout) && layout.objects.iter().any(movable_panel)))
}

/// Whether a main speaker plays: without one there are no reflections to treat.
fn has_mains(layout: &Layout) -> bool {
    layout.speakers.iter().any(|s| !s.disabled && !s.role.is_sub())
}

/// [`optimize`] the seat and speakers in `what`, then, with `treatment`, place the panels for
/// the result. Returns the layout as it is if nothing better is found, `None` if cancelled.
pub fn auto_place(layout: &Layout, what: OptimizeWhat, treatment: bool, cancel: &AtomicBool) -> Option<Placement> {
    let unmoved = |layout: Layout| Placement { layout, panels_moved: 0, reflections_drop_db: 0.0 };
    if !treatment {
        return optimize(layout, what, cancel).map(unmoved);
    }
    let what = OptimizeWhat { seat: what.seat && !layout.seat_pinned, ..what };
    let here = place_panels(layout, false, cancel)?;
    if !what.seat && !what.mains && !what.subs {
        return Some(here);
    }
    // The panels will move to suit the new positions, so they must not hold the search back.
    let room = safe_room(layout.room);
    let mut without = layout.clone();
    for o in without.objects.iter_mut().filter(|o| movable_panel(o)) {
        o.disabled = true;
    }
    let with_panels = |found: Layout| Layout { objects: layout.objects.clone(), ..found };
    let mut moved = place_panels(&with_panels(optimize(&without, what, cancel)?), true, cancel)?;
    if !movable_clear_of_objects(&moved.layout, room, what) {
        // A panel has nowhere else to go: search around the panels as they are.
        moved = place_panels(&optimize(layout, what, cancel)?, true, cancel)?;
    }
    let (old, new) = (analyze(&here.layout).scores.overall, analyze(&moved.layout).scores.overall);
    let freed = !movable_clear_of_objects(layout, room, what) && movable_clear_of_objects(&moved.layout, room, what);
    if new <= old + MIN_POINTS && !freed {
        return Some(here);
    }
    // Against the layout as it was, not against the new positions with the old panels.
    moved.reflections_drop_db = reflections_drop(layout, &moved.layout);
    Some(moved)
}

/// How much weaker the early reflections at the seat are in `now` than in `before`, dB; 0 if they
/// are not.
fn reflections_drop(before: &Layout, now: &Layout) -> f64 {
    let energy = |l: &Layout| {
        let ears = Ears::new(l, safe_room(l.room));
        ears.energy(&ears.reflections(l)).max(1e-9)
    };
    (10.0 * (energy(before) / energy(now)).log10()).max(0.0)
}

/// Panels that are the same in everything but their place, as indices into the objects: which of
/// them goes where makes no difference.
struct Kind {
    /// Not placed yet.
    left: Vec<usize>,
}

/// Place the movable panels of `layout` ([`movable_panel`]). `people_moved`: the seat or the
/// speakers have just been moved, so a panel may be too close to them where it is.
fn place_panels(layout: &Layout, people_moved: bool, cancel: &AtomicBool) -> Option<Placement> {
    let mut fixed = Vec::new();
    loop {
        match try_to_place(layout, people_moved, &fixed, cancel)? {
            Ok(placement) => return Some(placement),
            // Others took the room that this panel needs: again, with it where it is.
            Err(stuck) => fixed.push(stuck),
        }
    }
}

/// [`place_panels`] with the panels `fixed` left where they are. `Err` names a panel for which
/// there is no place left.
fn try_to_place(
    layout: &Layout,
    people_moved: bool,
    fixed: &[usize],
    cancel: &AtomicBool,
) -> Option<Result<Placement, usize>> {
    let room = safe_room(layout.room);
    let is_free = |plan: &Layout, o: &RoomObject| is_free(plan, room, o, people_moved);
    let unmoved = Placement { layout: layout.clone(), panels_moved: 0, reflections_drop_db: 0.0 };
    let movable: Vec<usize> =
        (0..layout.objects.len()).filter(|k| !fixed.contains(k) && movable_panel(&layout.objects[*k])).collect();
    if movable.is_empty() || !has_mains(layout) {
        return Some(Ok(unmoved));
    }
    let off_the_wall = |k: usize| panel_off_the_wall(room, &layout.objects[k]);
    let ears = Ears::new(layout, room);
    // The plan without them; a panel comes back once it has its place.
    let mut plan = layout.clone();
    for &k in &movable {
        plan.objects[k].disabled = true;
    }
    let mut kinds: Vec<Kind> = Vec::new();
    for &k in &movable {
        match kinds.iter_mut().find(|kind| same_panel(&layout.objects[kind.left[0]], &layout.objects[k])) {
            Some(kind) => kind.left.push(k),
            None => kinds.push(Kind { left: vec![k] }),
        }
    }

    // 1. One panel at a time to where it takes away the most reflected energy.
    loop {
        let reflections = ears.reflections(&plan);
        let energy = ears.energy(&reflections);
        let mut best: Option<(f64, usize, usize, RoomObject)> = None;
        for (i, kind) in kinds.iter().enumerate() {
            let Some(&first) = kind.left.first() else { continue };
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let panel = RoomObject { disabled: false, ..layout.objects[first] };
            let mut spots: Vec<(f64, usize, RoomObject)> = kind
                .left
                .iter()
                .filter(|&&k| !off_the_wall(k))
                .map(|&k| (0.0, k, RoomObject { disabled: false, ..layout.objects[k] }))
                .filter(|(_, _, o)| is_free(&plan, o))
                .collect();
            spots.extend(
                reflection_spots(&plan, room, &panel, &reflections)
                    .into_iter()
                    .map(|(off, o)| (MOVING + off, first, o)),
            );
            for (cost, k, spot) in spots {
                let gain = energy - ears.energy(&ears.reflections(&with(&plan, k, spot)));
                if gain >= MIN_GAIN && best.as_ref().is_none_or(|b| gain - cost > b.0 + 1e-9) {
                    best = Some((gain - cost, i, k, spot));
                }
            }
        }
        let Some((_, i, k, spot)) = best else { break };
        // Of the panels of this kind, the nearest one goes there, first of those that have to move.
        let distance = |&k: &usize| {
            let (a, b) = (layout.objects[k].centre(), spot.centre());
            (a.0 - b.0).hypot(a.1 - b.1)
        };
        let stays = same_place(&layout.objects[k], &spot);
        let left = &mut kinds[i].left;
        let goes = if stays {
            k
        } else {
            *left
                .iter()
                .min_by(|a, b| off_the_wall(**b).cmp(&off_the_wall(**a)).then(distance(a).total_cmp(&distance(b))))?
        };
        left.retain(|&other| other != goes);
        plan.objects[goes] = take_place(&layout.objects[goes], &spot);
    }

    // 2. The others where they raise the score, if that is worth a move. Those that have to move
    // come last, so that they do not take the place of one that can stay.
    let mut left: Vec<usize> = kinds.into_iter().flat_map(|kind| kind.left).collect();
    left.sort_by_key(|&k| off_the_wall(k));
    for k in left {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let here = RoomObject { disabled: false, ..layout.objects[k] };
        let score = |o: RoomObject| quick_score(&with(&plan, k, o), room);
        let stays = !off_the_wall(k) && is_free(&plan, &here);
        let mut best = (if stays { score(here) + MIN_POINTS } else { f64::NEG_INFINITY }, here);
        let mut scored = Vec::new();
        for spot in spare_spots(&plan, room, &here) {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let points = score(spot);
            scored.push((points, spot));
            if points > best.0 {
                best = (points, spot);
            }
        }
        if off_the_wall(k) {
            // It has to go somewhere: to the nearest of the spots that are about as good.
            let away = |o: &RoomObject| {
                let (a, b) = (here.centre(), o.centre());
                (a.0 - b.0).hypot(a.1 - b.1)
            };
            let good = scored.into_iter().filter(|s| s.0 >= best.0 - MIN_POINTS);
            best = good.min_by(|a, b| away(&a.1).total_cmp(&away(&b.1))).unwrap_or(best);
        }
        if best.0 == f64::NEG_INFINITY && is_free(&without(layout, k), &here) {
            return Some(Err(k));
        }
        plan.objects[k] = take_place(&layout.objects[k], &best.1);
    }

    let moved = movable.iter().filter(|&&k| !same_place(&layout.objects[k], &plan.objects[k])).count();
    if moved == 0 {
        return Some(Ok(unmoved));
    }
    let energy = |l: &Layout| ears.energy(&ears.reflections(l));
    let (before, after) = (energy(layout), energy(&plan));
    let worth_it = before - after >= MIN_GAIN
        || (after - before < MIN_GAIN && quick_score(&plan, room) > quick_score(layout, room) + MIN_POINTS)
        // A panel was not on a wall, or something else is where it was.
        || movable.iter().any(|&k| {
            !same_place(&layout.objects[k], &plan.objects[k])
                && (off_the_wall(k) || !is_free(&without(layout, k), &layout.objects[k]))
        });
    if !worth_it {
        return Some(Ok(unmoved));
    }
    let reflections_drop_db = reflections_drop(layout, &plan);
    Some(Ok(Placement { layout: plan, panels_moved: moved, reflections_drop_db }))
}

/// `layout` with the object `k` left out of account.
fn without(layout: &Layout, k: usize) -> Layout {
    let mut out = layout.clone();
    out.objects[k].disabled = true;
    out
}

/// The overall score, worked out without the parts of the analysis that only the window shows.
fn quick_score(layout: &Layout, room: RoomDims) -> f64 {
    let grid = BassGrid::for_limits(layout.rating_limits);
    let kernel = RoomKernel::for_layout(room, layout, &grid);
    eval_overall_with_kernel_align(layout, &kernel, &grid)
}

/// Whether two panels are the same but for where they are.
fn same_panel(a: &RoomObject, b: &RoomObject) -> bool {
    let turned = |o: &RoomObject| if o.is_ceiling_panel() { (o.w, o.d) } else { (o.w.min(o.d), o.w.max(o.d)) };
    let ((aw, ad), (bw, bd)) = (turned(a), turned(b));
    a.kind == b.kind
        && a.mount == b.mount
        && (aw - bw).abs() < 1e-3
        && (ad - bd).abs() < 1e-3
        && (a.height() - b.height()).abs() < 1e-3
        && a.bottom == b.bottom
        && a.air_gap == b.air_gap
        && a.thickness == b.thickness
        && a.panel_type == b.panel_type
}

fn same_place(a: &RoomObject, b: &RoomObject) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.d, b.d)].iter().all(|(p, q)| (p - q).abs() < 1e-6)
}

/// `panel` at the place of `spot`.
fn take_place(panel: &RoomObject, spot: &RoomObject) -> RoomObject {
    RoomObject { x: spot.x, y: spot.y, w: spot.w, d: spot.d, ..*panel }
}

/// `plan` with the object `k` replaced by `o`.
fn with(plan: &Layout, k: usize, o: RoomObject) -> Layout {
    let mut out = plan.clone();
    out.objects[k] = o;
    out
}

/// The listening points and how much each counts.
struct Ears {
    points: Vec<Point3>,
    weights: Vec<f64>,
}

impl Ears {
    fn new(layout: &Layout, room: RoomDims) -> Self {
        let (points, n) = layout_points(room, layout);
        let weights = crate::seat_weights::normalize(layout.seat_weights, n)[..n].to_vec();
        Self { points: points[..n].to_vec(), weights }
    }

    /// The early reflections that a panel could treat, per listening point.
    fn reflections(&self, layout: &Layout) -> Vec<Vec<EarlyReflection>> {
        let mut all = first_reflections_at(layout, &self.points);
        for point in &mut all {
            point.retain(|r| r.delay_ms <= EARLY_MS && r.surface != Surface::Floor);
        }
        all
    }

    /// Their energy relative to the direct sound, added up over the speakers.
    fn energy(&self, reflections: &[Vec<EarlyReflection>]) -> f64 {
        reflections.iter().zip(&self.weights).map(|(point, w)| w * point.iter().map(energy_of).sum::<f64>()).sum()
    }
}

/// Energy of a reflection relative to the direct sound, averaged over [`BANDS`].
fn energy_of(r: &EarlyReflection) -> f64 {
    BANDS.map(|b| 10f64.powf(r.level_db[b] / 10.0)).sum::<f64>() / BANDS.len() as f64
}

/// Spots for `panel` where it covers one of `reflections`, or two of them on the same wall, each
/// with what being off the middle of the panel costs.
fn reflection_spots(
    plan: &Layout,
    room: RoomDims,
    panel: &RoomObject,
    reflections: &[Vec<EarlyReflection>],
) -> Vec<(f64, RoomObject)> {
    let strong = || reflections.iter().flatten().filter(|r| energy_of(r) >= 0.25 * MIN_GAIN);
    let mut out = Vec::new();
    if panel.is_ceiling_panel() {
        let points: Vec<(f64, f64)> =
            strong().filter(|r| r.surface == Surface::Ceiling).map(|r| (r.point.x, r.point.y)).collect();
        for &(x, y) in &with_middles(&points, |a, b| {
            let near = (a.0 - b.0).abs() < panel.w && (a.1 - b.1).abs() < panel.d;
            near.then_some((0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1)))
        }) {
            out.extend(ceiling_spots(plan, room, panel, x, y));
        }
        return out;
    }
    let half = 0.5 * panel.w.max(panel.d);
    for seg in room.wall_segments().iter().filter(|s| s.is_axis() && !s.bay) {
        let points: Vec<f64> = strong()
            .filter(|r| matches!(r.surface, Surface::Wall(w) if w == wall_from_side(seg.side)))
            .filter(|r| seg.covers(r.point.x, r.point.y, 1e-3))
            .map(|r| if seg.is_constant_x() { r.point.y } else { r.point.x })
            .collect();
        if points.is_empty() {
            continue;
        }
        let open = open_stretches(plan, room, panel, seg);
        for &at in &with_middles(&points, |a, b| ((a - b).abs() < 2.0 * half).then_some(0.5 * (a + b))) {
            for &(lo, hi) in &open {
                let centre = at.clamp(lo + half, (hi - half).max(lo + half));
                if (centre - at).abs() <= half + 0.02 {
                    let spot = on_wall(panel, seg, centre);
                    out.extend(is_clear(plan, room, &spot).then_some((OFF_CENTRE * (centre - at).abs(), spot)));
                }
            }
        }
    }
    out
}

/// The `points`, and the middle of each pair that `middle` gives one for.
fn with_middles<T: Copy>(points: &[T], middle: impl Fn(T, T) -> Option<T>) -> Vec<T> {
    let mut out = points.to_vec();
    for (i, &a) in points.iter().enumerate() {
        out.extend(points[i + 1..].iter().filter_map(|&b| middle(a, b)));
    }
    out
}

/// Spots under the ceiling where `panel` covers `(x, y)`: with the point in its middle, or else
/// beside the ceiling panel that is in the way.
fn ceiling_spots(plan: &Layout, room: RoomDims, panel: &RoomObject, x: f64, y: f64) -> Vec<(f64, RoomObject)> {
    let at = |px: f64, py: f64| RoomObject { x: px, y: py, ..*panel }.clamped(room);
    let covers = |o: &RoomObject| x >= o.x && x <= o.x + o.w && y >= o.y && y <= o.y + o.d;
    let cost = |o: &RoomObject| {
        let (cx, cy) = o.centre();
        OFF_CENTRE * (cx - x).hypot(cy - y)
    };
    let middle = at(x - 0.5 * panel.w, y - 0.5 * panel.d);
    let mut spots = vec![middle];
    for other in plan.objects.iter().filter(|o| !o.disabled && o.is_ceiling_panel()) {
        spots.extend([
            at(other.x - panel.w, middle.y),
            at(other.x + other.w, middle.y),
            at(middle.x, other.y - panel.d),
            at(middle.x, other.y + other.d),
        ]);
    }
    let fits = |o: &RoomObject| covers(o) && is_clear(plan, room, o) && same_size(o, panel);
    spots.into_iter().filter(fits).map(|o| (cost(&o), o)).collect()
}

fn same_size(a: &RoomObject, b: &RoomObject) -> bool {
    (a.w - b.w).abs() < 1e-6 && (a.d - b.d).abs() < 1e-6
}

/// Spots all over the walls, or the ceiling, for a panel that has no reflection to treat.
fn spare_spots(plan: &Layout, room: RoomDims, panel: &RoomObject) -> Vec<RoomObject> {
    if panel.is_ceiling_panel() {
        let n = (SPARE_SPOTS as f64).sqrt() as usize;
        let step = |size: f64, taken: f64, i: usize| (size - taken).max(0.0) * i as f64 / (n - 1) as f64;
        return (0..n * n)
            .map(|i| {
                let (x, y) = (step(room.width, panel.w, i % n), step(room.length, panel.d, i / n));
                RoomObject { x, y, ..*panel }.clamped(room)
            })
            .filter(|o| same_size(o, panel) && is_clear(plan, room, o))
            .collect();
    }
    let half = 0.5 * panel.w.max(panel.d);
    let stretches: Vec<(WallSegment, f64, f64)> = room
        .wall_segments()
        .into_iter()
        .filter(|s| s.is_axis() && !s.bay)
        .flat_map(|s| open_stretches(plan, room, panel, &s).into_iter().map(move |(lo, hi)| (s, lo + half, hi - half)))
        .collect();
    let total: f64 = stretches.iter().map(|(_, lo, hi)| hi - lo).sum();
    let step = (total / SPARE_SPOTS as f64).max(0.2);
    let mut out = Vec::new();
    for (seg, lo, hi) in stretches {
        let n = ((hi - lo) / step).ceil().max(1.0) as usize;
        for i in 0..=n {
            let spot = on_wall(panel, &seg, lo + (hi - lo) * i as f64 / n as f64);
            if is_clear(plan, room, &spot) {
                out.push(spot);
            }
        }
    }
    out
}

/// `panel` flush on the wall `seg` with its middle at `centre` along it.
fn on_wall(panel: &RoomObject, seg: &WallSegment, centre: f64) -> RoomObject {
    let (thick, span) = (panel.w.min(panel.d), panel.w.max(panel.d));
    let (along, c) = (centre - 0.5 * span, seg.coord());
    let (x, y, w, d) = match wall_from_side(seg.side) {
        Wall::Left => (c, along, thick, span),
        Wall::Right => (c - thick, along, thick, span),
        Wall::Front => (along, c, span, thick),
        Wall::Back => (along, c - thick, span, thick),
    };
    RoomObject { x, y, w, d, ..*panel }
}

/// The parts of the wall `seg` where `panel` can hang: from where to where along it. Each is at
/// least as long as the panel is wide.
fn open_stretches(plan: &Layout, room: RoomDims, panel: &RoomObject, seg: &WallSegment) -> Vec<(f64, f64)> {
    let (lo, hi) = seg.span();
    let width = panel.w.max(panel.d);
    let mut taken: Vec<(f64, f64)> = plan.objects.iter().filter_map(|o| taken_by(room, panel, seg, o)).collect();
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut from = lo;
    for (a, b) in taken.into_iter().chain([(hi, hi)]) {
        if a.min(hi) - from >= width - 1e-6 {
            out.push((from, a.min(hi)));
        }
        from = from.max(b);
    }
    out
}

/// The part of the wall `seg` that `o` takes from `panel`.
fn taken_by(room: RoomDims, panel: &RoomObject, seg: &WallSegment, o: &RoomObject) -> Option<(f64, f64)> {
    if o.disabled || o.is_ceiling_panel() || o.kind == ObjectKind::Rug {
        return None;
    }
    let (low, high) = heights_on(room, panel, seg);
    // A box in front of the wall, at the height of the panel: its extent along the wall.
    let in_front = |reach: f64, (lo, hi): ([f64; 3], [f64; 3])| {
        let (across, along) = if seg.is_constant_x() { (0, 1) } else { (1, 0) };
        let inward = seg.normal[across];
        let (a, b) = ((lo[across] - seg.coord()) * inward, (hi[across] - seg.coord()) * inward);
        let (near, far) = (a.min(b), a.max(b));
        let there = near < reach - 1e-6 && far > 1e-6 && lo[2] < high - 0.01 && hi[2] > low + 0.01;
        there.then_some((lo[along], hi[along]))
    };
    match o.kind {
        ObjectKind::Window => crate::openings::window_box(room, o)
            .filter(|_| crate::openings::window_wall(room, o) == wall_of(seg))
            .and_then(|b| in_front(IN_FRONT_M, b)),
        ObjectKind::Door => {
            // Its doorway and the floor it swings over.
            let c = o.clamped(room);
            let top = crate::openings::door_top(room, &c);
            let (a, b) = in_front(IN_FRONT_M, ([c.x, c.y, 0.0], [c.x + c.w, c.y + c.d, top]))?;
            // The leaves of a double door fold back flat on the wall beside it.
            let leaf =
                if o.double_door && crate::openings::door_wall(room, o) == wall_of(seg) { 0.5 * (b - a) } else { 0.0 };
            Some((a - leaf, b + leaf))
        }
        _ => {
            // Another panel or a trap is only in the way where this one would touch it.
            let depth = panel.w.min(panel.d) + panel.air_gap.unwrap_or(0.0).clamp(0.0, AIR_GAP_MAX_M);
            let reach = if o.kind.is_treatment() { depth } else { IN_FRONT_M };
            crate::acoustics::obstacle_box(room, o).and_then(|b| in_front(reach, b))
        }
    }
}

/// From where to where `panel` can reach on the wall `seg`, m above the floor: a sloped ceiling
/// can push it down, along a gable wall more in one place than in another.
fn heights_on(room: RoomDims, panel: &RoomObject, seg: &WallSegment) -> (f64, f64) {
    let depth = panel.w.min(panel.d);
    let at = |i: usize, off: f64| {
        let t = i as f64 / 8.0;
        let (x, y) = (seg.x0 + t * (seg.x1 - seg.x0), seg.y0 + t * (seg.y1 - seg.y0));
        let max_h = room.ceiling_height_at(x + off * seg.normal[0], y + off * seg.normal[1]);
        crate::treatment::z_bounds(panel.kind, panel.height(), panel.bottom, max_h)
    };
    (0..=8)
        .flat_map(|i| [at(i, 0.0), at(i, depth)])
        .fold((f64::INFINITY, 0.0), |(low, high), (a, b)| (low.min(a), high.max(b)))
}

fn wall_of(seg: &WallSegment) -> Option<Wall> {
    Some(wall_from_side(seg.side))
}

/// Whether nothing is where the panel `o`, not in `plan` yet, is: it is inside the room and clear
/// of other pieces, and of the speakers and the seat by the distance Auto-place keeps. For the
/// place where a panel was put by hand it is enough that it does not touch them (`at_a_distance`
/// off).
fn is_free(plan: &Layout, room: RoomDims, o: &RoomObject, at_a_distance: bool) -> bool {
    let mine = mounting(room, o);
    let overlaps = |other: &RoomObject| {
        !other.disabled
            && crate::acoustics::obstacle_box(room, other).is_some_and(|(lo, hi)| {
                (0..3).all(|i| mine.solid.0[i] < hi[i] - 1e-6 && mine.solid.1[i] > lo[i] + 1e-6)
            })
    };
    same_place(o, &o.clamped(room))
        && !plan.objects.iter().any(overlaps)
        && clear_of_people(plan, room, o, at_a_distance)
}

/// Whether Auto-place may put the panel `o`, not in `plan` yet, where it is: the place is free
/// ([`is_free`]) and, for a wall panel, on open wall.
fn is_clear(plan: &Layout, room: RoomDims, o: &RoomObject) -> bool {
    if !is_free(plan, room, o, true) {
        return false;
    }
    if o.is_ceiling_panel() {
        return true;
    }
    let Some((wall, coord)) = backing_wall_coord(room, o) else { return false };
    let (bottom, top) = mounting(room, o).panel_z();
    if top - bottom < o.height() - 0.02 {
        return false; // squeezed by a sloped ceiling
    }
    let (from, to) = if matches!(wall, Wall::Left | Wall::Right) { (o.y, o.y + o.d) } else { (o.x, o.x + o.w) };
    room.wall_segments().iter().any(|seg| {
        seg.is_axis()
            && !seg.bay
            && wall_from_side(seg.side) == wall
            && (seg.coord() - coord).abs() < 1e-3
            && open_stretches(plan, room, o, seg).iter().any(|&(a, b)| from >= a - 1e-3 && to <= b + 1e-3)
    })
}

/// Whether `o` is clear of the seat and of every speaker: by the distance that the search for
/// their places keeps too, or just not touching them.
fn clear_of_people(plan: &Layout, room: RoomDims, o: &RoomObject, at_a_distance: bool) -> bool {
    let speakers = || plan.speakers.iter().filter(|s| !s.disabled);
    if o.is_ceiling_panel() {
        // Only a speaker up there can be in its way.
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
    let axis = plan.mirror_axis();
    movable_clear_of_objects(&alone, room, seat)
        && speakers().all(|s| speaker_clear_of_objects(room, &alone.objects, plan.seat, axis, s))
}

#[cfg(test)]
#[path = "optimize_treatment_tests.rs"]
mod tests;
