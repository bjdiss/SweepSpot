//! What makes a layout one to live with, whatever it scores: Auto-place looks for the best sound
//! among the layouts that face a wall squarely, with the speakers at the front, in the middle
//! between the side walls, a way to walk from the door to the seat, and a place to sit.

use super::frame::{left_of, ray_to_wall_in, Anchor, Dir};
use super::*;
use crate::room::SlopeWall;

/// The rules for a usable room (lengths in metres).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomRules {
    /// Left and Right stand within this share of the room's depth from the wall they are at.
    pub front_share: f64,
    /// The gaps to the two side walls, and those to the wall ahead, differ by no more than this.
    pub uneven: f64,
    /// The way from each door and wall opening to the seat is as wide as this (0: not looked at).
    pub walkway: f64,
    /// The seat is on a sofa, or this far off it.
    pub off_sofa: f64,
    /// The seat is this far off every wall.
    pub off_wall: f64,
    /// Optional fixed cap on how far front speakers may sit from the wall ahead, m (`0` = off).
    #[serde(default)]
    pub max_front_m: f64,
    /// Optional living-room leash on max XY shift from starting positions, m (`0` = off).
    #[serde(default)]
    pub max_shift_m: f64,
}

impl Default for RoomRules {
    fn default() -> Self {
        Self {
            front_share: 1.0 / 3.0,
            uneven: 0.3048,
            walkway: 0.9144,
            off_sofa: 0.4572,
            off_wall: 0.6096,
            max_front_m: 0.0,
            max_shift_m: 0.0,
        }
    }
}

/// How far inside its edge a head is that is on a sofa, m.
const ON_SOFA_M: f64 = 0.2;
/// How far round the head a chair takes the floor, m.
const CHAIR_M: f64 = 0.35;
/// Furniture round a seat (a low table) keeps one no further off it than this, m.
const ROUND_SEAT_M: f64 = 2.0;
/// The grid that ways to walk are looked for on, m.
const CELL_M: f64 = 0.15;

/// [`RoomRules`] for one search.
#[derive(Clone, Debug)]
pub(super) struct Usable {
    rules: RoomRules,
    lr: (usize, usize),
    pair_moves: bool,
    seat_moves: bool,
    /// The way the listener faces, and whether that is into a corner.
    axis: Dir,
    corner: bool,
    /// The way from Left and from Right to the wall each stands at.
    ahead: [Dir; 2],
    /// The walls of the room, those with the interior walls that part it, and with the low ones too.
    outer: Vec<WallSegment>,
    walls: Vec<WallSegment>,
    all_walls: Vec<WallSegment>,
    sofas: Vec<RoomObject>,
    walk: Option<Walk>,
    start_seat: Point3,
    start_lr: [Point3; 2],
}

impl Usable {
    pub(super) fn new(
        layout: &Layout,
        room: RoomDims,
        rules: RoomRules,
        lr: (usize, usize),
        (pair_moves, seat_moves): (bool, bool),
        home: Point3,
    ) -> Self {
        let axis = layout.mirror_axis();
        Self {
            rules,
            lr,
            pair_moves,
            seat_moves,
            axis,
            corner: is_corner(axis),
            ahead: walls_ahead(axis),
            outer: room.wall_segments().to_vec(),
            walls: walls_of(layout, room),
            all_walls: all_walls_of(layout, room),
            sofas: layout.objects.iter().filter(|o| !o.disabled && o.kind == ObjectKind::Sofa).copied().collect(),
            walk: Walk::new(layout, room, lr, rules.walkway, home),
            start_seat: layout.seat,
            start_lr: [layout.speakers[lr.0].pos, layout.speakers[lr.1].pos],
        }
    }

    /// How far it is from `p` to the wall that way and to the one behind. A bay is a hole in its
    /// wall, not more of the room.
    fn ahead_and_behind(&self, room: RoomDims, p: Point3, way: Dir) -> (f64, f64) {
        (to_wall(room, &self.walls, p, way), to_wall(room, &self.walls, p, (-way.0, -way.1)))
    }

    /// Whether `cand`, with the gaps `sides` beside its speakers, is a room to live with, as far
    /// as the search can change it.
    pub(super) fn allow(&self, cand: &Layout, room: RoomDims, sides: (f64, f64)) -> bool {
        const TOL: f64 = 1e-6;
        let rules = &self.rules;
        if self.seat_moves && !self.seat_fits(cand, room) {
            return false;
        }
        if self.seat_moves && rules.max_shift_m > 0.0 {
            let ds = (cand.seat.x - self.start_seat.x).hypot(cand.seat.y - self.start_seat.y);
            if ds > rules.max_shift_m + TOL {
                return false;
            }
        }
        if self.pair_moves {
            if self.seat_moves && !self.corner && (sides.0 - sides.1).abs() > rules.uneven + TOL {
                return false;
            }
            let (l, r) = (cand.speakers[self.lr.0].pos, cand.speakers[self.lr.1].pos);
            let (la, lb) = self.ahead_and_behind(room, l, self.ahead[0]);
            let (ra, rb) = self.ahead_and_behind(room, r, self.ahead[1]);
            // An interior wall ends the room behind them only if it stands behind both.
            let open = |p: Point3, way: Dir| to_wall(room, &self.outer, p, (-way.0, -way.1));
            let (ob, rb_open) = (open(l, self.ahead[0]), open(r, self.ahead[1]));
            let (lb, rb) = if lb < ob - TOL && rb < rb_open - TOL { (lb, rb) } else { (ob, rb_open) };
            let far = |ahead: f64, behind: f64| ahead > rules.front_share * (ahead + behind) + TOL;
            if far(la, lb) || far(ra, rb) || (la - ra).abs() > rules.uneven + TOL {
                return false;
            }
            if rules.max_front_m > 0.0 && (la > rules.max_front_m + TOL || ra > rules.max_front_m + TOL) {
                return false;
            }
            if rules.max_shift_m > 0.0 {
                let dl = (l.x - self.start_lr[0].x).hypot(l.y - self.start_lr[0].y);
                let dr = (r.x - self.start_lr[1].x).hypot(r.y - self.start_lr[1].y);
                if dl > rules.max_shift_m + TOL || dr > rules.max_shift_m + TOL {
                    return false;
                }
            }
        }
        self.walk.as_ref().is_none_or(|w| w.is_clear(cand, false))
    }

    /// Whether the seat of `cand` is on a sofa or clear of it, and clear of the walls.
    fn seat_fits(&self, cand: &Layout, room: RoomDims) -> bool {
        let p = cand.seat;
        let sofa = |o: &RoomObject| {
            let gap = o.gap(p.x, p.y);
            // Someone on a sofa looks across it (along its shorter/depth axis), not along it.
            let across = if o.is_rotated() {
                let (s, c) = o.yaw_rad().sin_cos();
                let short = if o.d <= o.w { (-s, c) } else { (c, s) };
                (short.0 * self.axis.0 + short.1 * self.axis.1).abs() >= 0.5
            } else if self.axis.0.abs() > self.axis.1.abs() {
                o.w <= o.d
            } else {
                o.d <= o.w
            };
            gap >= self.rules.off_sofa - 1e-6 || (gap <= -ON_SOFA_M && (across || self.corner))
        };
        room.signed_wall_distance_xy_in(&self.all_walls, p.x, p.y) >= self.rules.off_wall - 1e-6
            && self.sofas.iter().all(sofa)
    }

    /// Whether the way from the doors to the seat is clear of the subwoofers of `cand` too.
    pub(super) fn clear_of_subs(&self, cand: &Layout) -> bool {
        self.walk.as_ref().is_none_or(|w| w.is_clear(cand, true))
    }

    /// For a room seen with the wall ahead at the top: rows (y) to try Left and Right on for a
    /// seat at `(x, y)`.
    pub(super) fn rows(&self, room: RoomDims, x: f64, y: f64) -> Vec<f64> {
        let (ahead, behind) = self.ahead_and_behind(room, Point3::new(x, y, 1.0), self.axis);
        let deep = self.rules.front_share * (ahead + behind);
        let off = [0.35, 0.6, 0.3 * deep, 0.5 * deep, 0.7 * deep, 0.85 * deep, 0.98 * deep];
        [y - ahead, room.main_box()[1]].into_iter().flat_map(|wall| off.map(|d| wall + d)).collect()
    }

    /// For the same room: the middles between the side walls, seen from places at the front, and with
    /// interior walls from `home` too.
    pub(super) fn middles(&self, room: RoomDims, xs: &[f64], home: Option<Point3>) -> Vec<f64> {
        let [_, y0, _, y1] = room.main_box();
        let mut out = Vec::new();
        let at_front = [0.05, 0.15, 0.3].into_iter().flat_map(|k| xs.iter().map(move |&x| (x, y0 + k * (y1 - y0))));
        for (x, y) in at_front.chain(home.map(|h| (h.x, h.y))).filter(|&(x, y)| room.contains_xy(x, y)) {
            let to = |u: Dir| ray_to_wall_in(room, &self.walls, Point3::new(x, y, 1.0), u).1;
            out.push(x + 0.5 * (to((1.0, 0.0)) - to((-1.0, 0.0))));
        }
        out
    }
}

/// The walls of `room` and the faces of the interior walls of `layout` that end it ([`tall_walls`]).
pub(super) fn walls_of(layout: &Layout, room: RoomDims) -> Vec<WallSegment> {
    let mut walls = room.wall_segments().to_vec();
    walls.extend(tall_walls(layout));
    walls
}

/// The same with the low interior walls too: no one can stand in one or walk through it.
fn all_walls_of(layout: &Layout, room: RoomDims) -> Vec<WallSegment> {
    let mut walls = room.wall_segments().to_vec();
    walls.extend(interior_walls(layout));
    walls
}

/// The faces of all interior walls of `layout`, however low.
fn interior_walls(layout: &Layout) -> Vec<WallSegment> {
    faces_above(layout, 0.0)
}

/// The faces of the interior walls of `layout` that part one side of the room from the other. Over
/// one that is lower than Left, Right and the listener's head they are in sight of each other.
pub(super) fn tall_walls(layout: &Layout) -> Vec<WallSegment> {
    let speakers = optimize::active_lr(layout).map(|(l, r)| [l, r].map(|i| layout.speakers[i].pos.z));
    faces_above(layout, speakers.into_iter().flatten().fold(layout.seat.z, f64::min))
}

/// `layout` with its low interior walls ([`tall_walls`]) as high as the room; `None` without any.
pub(super) fn with_low_walls_raised(layout: &Layout) -> Option<Layout> {
    let has_low = tall_walls(layout).len() < interior_walls(layout).len();
    has_low.then(|| {
        let mut raised = layout.clone();
        raised.objects.iter_mut().filter(|o| o.kind == ObjectKind::Wall).for_each(|o| o.h = 0.0);
        raised
    })
}

/// The faces of the interior walls of `layout` higher than `z`, each seen from its own side.
fn faces_above(layout: &Layout, z: f64) -> Vec<WallSegment> {
    let faces = |o: &RoomObject| {
        let c = o.obb_corners();
        (0..4).filter_map(move |i| {
            let ([x0, y0], [x1, y1]) = (c[i], c[(i + 1) % 4]);
            let len = (x1 - x0).hypot(y1 - y0);
            let normal = [(y1 - y0) / len, (x0 - x1) / len];
            let side = match (normal[0].abs() > normal[1].abs(), normal[0] > 0.0, normal[1] > 0.0) {
                (true, true, _) => SlopeWall::Left,
                (true, false, _) => SlopeWall::Right,
                (false, _, true) => SlopeWall::Front,
                (false, _, false) => SlopeWall::Back,
            };
            (len > 1e-6).then_some(WallSegment { x0, y0, x1, y1, normal, side, is_inner: true, bay: false })
        })
    };
    let there = |o: &&RoomObject| !o.disabled && o.kind == ObjectKind::Wall && o.wall_height(layout.room) > z;
    layout.objects.iter().filter(there).flat_map(faces).collect()
}

/// Whether one of `faces` stands between `a` and `b` on the floor.
pub(super) fn wall_between(faces: &[WallSegment], a: Point3, b: Point3) -> bool {
    crate::room::ray_hit_walls_2d(faces, a.x, a.y, b.x - a.x, b.y - a.y).is_some_and(|(t, _)| t < 1.0)
}

/// How far it is from `p` along `way`, one of the walls' directions, to the wall there, or to where
/// it would be in front of a bay.
pub(super) fn to_wall(room: RoomDims, walls: &[WallSegment], p: Point3, way: Dir) -> f64 {
    let [x0, y0, x1, y1] = room.main_box();
    let edge = if way.0 > 0.5 {
        x1 - p.x
    } else if way.0 < -0.5 {
        p.x - x0
    } else if way.1 > 0.0 {
        y1 - p.y
    } else {
        p.y - y0
    };
    ray_to_wall_in(room, walls, p, way).1.min(edge.max(0.0))
}

pub(super) fn is_corner(axis: Dir) -> bool {
    axis.0 != 0.0 && axis.1 != 0.0
}

/// The way from Left and from Right to the wall each stands at, facing `axis`: the same wall, or
/// in a corner the one on its own side.
fn walls_ahead(axis: Dir) -> [Dir; 2] {
    if !is_corner(axis) {
        return [axis; 2];
    }
    let (along_x, along_y) = ((axis.0.signum(), 0.0), (0.0, axis.1.signum()));
    if left_of(axis).0 * axis.0 > 0.0 {
        [along_x, along_y]
    } else {
        [along_y, along_x]
    }
}

/// Where in a room someone can walk, on a grid.
#[derive(Clone, Debug)]
struct Walk {
    /// Half the width of the way, m.
    half: f64,
    /// The cells across and down the room, and the middle of the first one. They lie evenly about
    /// the middle of the room, so they are the same ones when the room is seen from another side.
    across: usize,
    first: (f64, f64),
    /// Whether the middle of the way can be in each cell, as far as walls and furniture go.
    free: Vec<bool>,
    /// The cells just inside each door or wall opening that opens on the room.
    doors: Vec<Vec<usize>>,
    /// The interior walls.
    inside: Vec<WallSegment>,
    /// Left and Right, and the subwoofers that may move.
    lr: (usize, usize),
    subs: Vec<usize>,
}

impl Walk {
    /// The ways through `layout` without its seat, Left, Right and what goes with them, `width`
    /// wide or as wide as the furniture leaves them. `None` if no door or wall opening opens on such
    /// a way; a wall opening that is in no wall is none. Interior walls may close off part of the room: only the part with `home` counts.
    fn new(layout: &Layout, room: RoomDims, lr: (usize, usize), width: f64, home: Point3) -> Option<Self> {
        let active = || layout.objects.iter().filter(|o| !o.disabled);
        let doors: Vec<RoomObject> = active()
            .filter(|o| match o.kind {
                ObjectKind::Door => true,
                ObjectKind::Opening => crate::openings::is_mounted_opening(room, o),
                _ => false,
            })
            .map(|o| o.clamped(room))
            .collect();
        if doors.is_empty() || width <= 0.0 {
            return None;
        }
        // What stands on the floor: not a panel on a wall, nor one that Auto-place hangs there.
        let hung = |o: &RoomObject| o.kind.is_wall_panel() && (!o.pinned || crate::mounting::is_wall_mounted(room, o));
        let in_the_way: Vec<RoomObject> = active()
            .filter(|o| o.blocks_speakers() && !matches!(o.kind, ObjectKind::Door | ObjectKind::Tv) && !hung(o))
            .map(|o| crate::mounting::occupied(room, o))
            .collect();
        // Surrounds and the like stay about where they are.
        let speakers = || layout.speakers.iter().enumerate().filter(|(_, s)| !s.disabled);
        let subs: Vec<usize> = speakers().filter(|(_, s)| s.role.is_sub() && !s.pinned).map(|(i, _)| i).collect();
        let stay = |i: usize, s: &PlannedSpeaker| {
            i != lr.0 && i != lr.1 && !subs.contains(&i) && (s.role != Role::Center || s.pinned)
        };
        let others: Vec<(f64, f64, f64)> =
            speakers().filter(|(i, s)| stay(*i, s)).map(|(_, s)| (s.pos.x, s.pos.y, size_of(s))).collect();
        let walls = room.wall_segments();
        let (across, down) = ((room.width / CELL_M).ceil() as usize, (room.length / CELL_M).ceil() as usize);
        let first = |size: f64, n: usize| 0.5 * size - 0.5 * (n as f64 - 1.0) * CELL_M;
        let first = (first(room.width, across), first(room.length, down));
        let places: Vec<(f64, f64)> = (0..across * down).map(|i| place(first, across, i)).collect();
        let space: Vec<f64> = places
            .iter()
            .map(|&(x, y)| {
                let wall = room.signed_wall_distance_xy_in(&walls, x, y);
                let furniture = in_the_way.iter().map(|o| o.gap(x, y));
                let speaker = others.iter().map(|&(sx, sy, r)| (x - sx).abs().max((y - sy).abs()) - r);
                furniture.chain(speaker).fold(wall, f64::min) + 1e-9
            })
            .collect();
        let inside = interior_walls(layout);
        let all_walls = all_walls_of(layout, room);
        // As wide as it can be with the most doors opening on it. One that furniture closes off
        // opens on nothing.
        let mut best: Option<Self> = None;
        for half in [1.0, 0.8, 0.65].map(|k| 0.5 * k * width) {
            let free: Vec<bool> = space.iter().map(|&d| d >= half).collect();
            let mut walk =
                Self { half, across, first, free, doors: Vec::new(), inside: inside.clone(), lr, subs: subs.clone() };
            if !inside.is_empty() {
                let apart = |&(x, y): &(f64, f64)| room.signed_wall_distance_xy_in(&all_walls, x, y) + 1e-9 >= half;
                let open: Vec<bool> = places.iter().map(apart).collect();
                let away = |i: usize| (places[i].0 - home.x).hypot(places[i].1 - home.y);
                let here = |i: &usize| !wall_between(&inside, home, Point3::new(places[*i].0, places[*i].1, home.z));
                let start =
                    (0..open.len()).filter(|&i| open[i]).filter(here).min_by(|a, b| away(*a).total_cmp(&away(*b)));
                let part = walk.reach(&open, start.as_slice());
                walk.free.iter_mut().zip(part).for_each(|(f, p)| *f &= p);
            }
            let all = walk.free.iter().filter(|f| **f).count();
            for door in &doors {
                // In the doorway, or as near to it as the way can come.
                // One on the other side of an interior wall is no way in here.
                let gap = |i: usize| {
                    let at = Point3::new(places[i].0, places[i].1, 0.0);
                    match door.gap(at.x, at.y).max(0.0) {
                        d if d <= half + CELL_M && wall_between(&inside, at, nearest_of(door, at)) => f64::INFINITY,
                        d => d,
                    }
                };
                let open = || (0..walk.free.len()).filter(|&i| walk.free[i]);
                let nearest = open().map(gap).fold(f64::INFINITY, f64::min);
                let near = if nearest <= half + CELL_M { nearest + 0.5 * CELL_M } else { -1.0 };
                let mut cells: Vec<usize> = open().filter(|&i| gap(i) <= near).collect();
                // Through a wall opening the whole way goes, or its middle where that is narrower.
                if door.kind == ObjectKind::Opening {
                    let through = |i: &usize| off_middle(door, places[*i]) <= 0.5 * CELL_M + 1e-9;
                    let off = |i: &usize| off_middle(door, places[*i]) - (0.5 * door.w.max(door.d) - half).max(0.0);
                    let whole: Vec<usize> = cells.iter().copied().filter(|i| through(i) || off(i) <= 1e-9).collect();
                    if !whole.is_empty() {
                        cells = whole;
                    }
                }
                if !cells.is_empty() && walk.reach(&walk.free, &cells).iter().filter(|r| **r).count() * 2 >= all {
                    walk.doors.push(cells);
                }
            }
            if walk.doors.len() > best.as_ref().map_or(0, |b| b.doors.len()) {
                best = Some(walk);
            }
        }
        best
    }

    /// The cells of `free` that can be reached from `from`.
    fn reach(&self, free: &[bool], from: &[usize]) -> Vec<bool> {
        let mut seen = vec![false; free.len()];
        let mut todo: Vec<usize> = from.iter().copied().filter(|&i| free[i]).collect();
        for &i in &todo {
            seen[i] = true;
        }
        while let Some(i) = todo.pop() {
            let x = i % self.across;
            let next = [
                (x > 0).then(|| i - 1),
                (x + 1 < self.across).then_some(i + 1),
                i.checked_sub(self.across),
                Some(i + self.across).filter(|&n| n < free.len()),
            ];
            for n in next.into_iter().flatten() {
                if free[n] && !seen[n] {
                    seen[n] = true;
                    todo.push(n);
                }
            }
        }
        seen
    }

    /// Whether every door has a way to the seat of `cand` past Left and Right (`subs`: past the
    /// subwoofers as well). Where furniture stands round the seat, to as near as it lets one come.
    fn is_clear(&self, cand: &Layout, subs: bool) -> bool {
        let moved = [self.lr.0, self.lr.1].into_iter().chain(self.subs.iter().copied().filter(|_| subs));
        let speakers: Vec<(f64, f64, f64)> =
            moved.map(|i| &cand.speakers[i]).map(|s| (s.pos.x, s.pos.y, size_of(s) + self.half)).collect();
        let chair = CHAIR_M + self.half;
        let to_seat = |i: usize| {
            let (x, y) = place(self.first, self.across, i);
            (x - cand.seat.x).hypot(y - cand.seat.y)
        };
        // Beside the seat, not behind an interior wall there.
        let in_sight = |i: usize| {
            let (x, y) = place(self.first, self.across, i);
            self.inside.is_empty() || !wall_between(&self.inside, cand.seat, Point3::new(x, y, cand.seat.z))
        };
        let nearest = (0..self.free.len())
            .filter(|&i| self.free[i] && in_sight(i))
            .map(to_seat)
            .filter(|d| *d >= chair)
            .fold(f64::INFINITY, f64::min);
        let near = (chair + 2.5 * CELL_M).max(nearest.min(ROUND_SEAT_M) + 1.5 * CELL_M);
        let mut free = self.free.clone();
        let mut beside = Vec::new();
        for (i, free) in free.iter_mut().enumerate().filter(|(_, f)| **f) {
            let (x, y) = place(self.first, self.across, i);
            let taken = speakers.iter().any(|&(sx, sy, r)| (x - sx).abs() < r && (y - sy).abs() < r);
            let away = to_seat(i);
            if away < chair || taken {
                *free = false;
            } else if away <= near && in_sight(i) {
                beside.push(i);
            }
        }
        let reached = self.reach(&free, &beside);
        self.doors.iter().all(|cells| cells.iter().any(|&i| reached[i]))
    }
}

/// How far `(x, y)` is from the middle of `o`, along its longer side.
fn off_middle(o: &RoomObject, (x, y): (f64, f64)) -> f64 {
    let (cx, cy) = o.centre();
    let (s, c) = o.yaw_rad().sin_cos();
    let along = if o.w >= o.d { (c, s) } else { (-s, c) };
    ((x - cx) * along.0 + (y - cy) * along.1).abs()
}

/// The place of `o` nearest to `p`; of one that is turned, its middle.
fn nearest_of(o: &RoomObject, p: Point3) -> Point3 {
    let (x, y) = if o.is_rotated() { o.centre() } else { (p.x.clamp(o.x, o.x + o.w), p.y.clamp(o.y, o.y + o.d)) };
    Point3::new(x, y, p.z)
}

/// The middle of cell `i` of a grid `across` cells wide whose first cell is at `first`.
fn place(first: (f64, f64), across: usize, i: usize) -> (f64, f64) {
    (first.0 + (i % across) as f64 * CELL_M, first.1 + (i / across) as f64 * CELL_M)
}

/// Half the side of the square of floor a speaker takes up, m.
fn size_of(s: &PlannedSpeaker) -> f64 {
    0.5 * s.width().max(s.depth())
}

/// The layouts to search from so that the listener faces a wall squarely, the likeliest first:
/// `layout` itself if it does, or if its speakers are set up across a corner; else turned to the
/// wall that Left and Right stand along. Where the seat is does not count: a chair moved aside
/// turns nothing.
pub(super) fn squared(layout: &Layout, moves: (bool, bool), rules: &RoomRules) -> Vec<Layout> {
    let as_it_is = || vec![layout.clone()];
    let Some((li, ri)) = optimize::active_lr(layout).filter(|_| moves.0 || moves.1) else { return as_it_is() };
    let (l, r) = (layout.speakers[li].pos, layout.speakers[ri].pos);
    let len = (l.x - r.x).hypot(l.y - r.y);
    if len < 1e-6 {
        return as_it_is();
    }
    let room = safe_room(layout.room);
    let walls = walls_of(layout, room);
    // The way someone looks who has Left on the left, square to the line between the two.
    let ahead: Dir = (-(l.y - r.y) / len, (l.x - r.x) / len);
    let along = |a: &Anchor| a.dir().0 * ahead.0 + a.dir().1 * ahead.1;
    let sorted = |of_a_wall: bool| {
        let mut all: Vec<Anchor> = Anchor::ALL.into_iter().filter(|a| a.wall().is_some() == of_a_wall).collect();
        all.sort_by(|a, b| along(b).total_cmp(&along(a)));
        all
    };
    let mut facing = sorted(true);
    let mut starts = Vec::new();
    if along(&facing[0]) >= 30.0_f64.to_radians().cos() {
        // They stand along two walls that face each other: it is the one that they are at.
        let (this, other) = (facing[0], facing[3]);
        let mid = Point3::new(0.5 * (l.x + r.x), 0.5 * (l.y + r.y), l.z);
        let (a, b) = (to_wall(room, &walls, mid, this.dir()), to_wall(room, &walls, mid, other.dir()));
        let at = if b < 0.4 * (a + b) { other } else { this };
        // The one they are set up for, if it is one of these and the seat or the two of them are
        // pinned, or they may stand that far from it.
        let set_up = layout.anchor();
        let off = if set_up == this { a } else { b };
        let stays = !(moves.0 && moves.1) || off <= rules.front_share * (a + b) + 1e-6;
        facing = vec![if stays && (set_up == this || set_up == other) { set_up } else { at }];
    } else {
        for corner in sorted(false).into_iter().take(1) {
            let ways = walls_ahead(corner.dir());
            let uneven = to_wall(room, &walls, l, ways[0]) - to_wall(room, &walls, r, ways[1]);
            if along(&corner) >= 10.0_f64.to_radians().cos() && uneven.abs() <= rules.uneven {
                return faced(layout, corner, (li, ri), moves);
            }
        }
        if !moves.0 {
            return as_it_is();
        }
        facing.truncate(2);
        // Between two walls the front one is the likelier.
        facing.sort_by_key(|a| *a != Anchor::FrontWall);
    }
    for anchor in facing {
        starts.extend(faced(layout, anchor, (li, ri), moves));
    }
    starts
}

/// Whether a subwoofer of `before` stands in the way from a door to the seat, and none of `now` does.
pub(super) fn way_cleared(before: &Layout, now: &Layout, rules: &RoomRules) -> bool {
    let clear = |l: &Layout| {
        let Some(lr) = optimize::active_lr(l) else { return true };
        Usable::new(l, safe_room(l.room), *rules, lr, (false, false), l.seat).clear_of_subs(l)
    };
    before.speakers != now.speakers && !clear(before) && clear(now)
}

/// `layout` made to face `anchor`: as it is if it does. If Left and Right stand square to it, only
/// the seat goes in front of them (or they in front of a pinned seat); else everything is arranged
/// there, and then also with the surrounds where they were, in case something stands in their way.
fn faced(
    layout: &Layout,
    anchor: Anchor,
    (li, ri): (usize, usize),
    (pair_moves, seat_moves): (bool, bool),
) -> Vec<Layout> {
    let d = anchor.dir();
    let (l, r, seat) = (layout.speakers[li].pos, layout.speakers[ri].pos, layout.seat);
    // In a corner the search moves the seat along its own line only, which has to be the one
    // through the middle of the two.
    let lv = left_of(d);
    let aside = (0.5 * (l.x + r.x) - seat.x) * lv.0 + (0.5 * (l.y + r.y) - seat.y) * lv.1;
    let off_line = anchor.wall().is_none() && seat_moves && aside.abs() > 0.02;
    if layout.mirror_axis() == d && !off_line {
        return vec![layout.clone()];
    }
    let apart = (l.x - r.x).hypot(l.y - r.y);
    let half = 0.5 * apart;
    let to_seat = 0.5 * ((l.x - seat.x).hypot(l.y - seat.y) + (r.x - seat.x).hypot(r.y - seat.y));
    let ahead = (to_seat * to_seat - half * half).max(0.0).sqrt().max(0.6);
    let across = ((l.x - r.x) * lv.0 + (l.y - r.y) * lv.1) / apart;
    let square = across.abs() >= 30.0_f64.to_radians().cos();
    let mut out = layout.clone();
    if square && seat_moves {
        let at = Point3 { x: 0.5 * (l.x + r.x) - ahead * d.0, y: 0.5 * (l.y + r.y) - ahead * d.1, ..seat };
        let at = safe_room(layout.room).clamp(at, 0.35);
        (out.seat.x, out.seat.y) = (at.x, at.y);
        return vec![out];
    }
    if !pair_moves {
        return vec![out];
    }
    if square || !seat_moves {
        let room = safe_room(layout.room);
        for (i, side) in [(li, half), (ri, -half)] {
            let raw = Point3::new(
                seat.x + ahead * d.0 + side * lv.0,
                seat.y + ahead * d.1 + side * lv.1,
                out.speakers[i].pos.z,
            );
            out.speakers[i].pos = room.clamp(raw, 0.12);
        }
        return vec![out];
    }
    let mut out = layout.arrange(anchor);
    let held = |i: usize| {
        let stays = |k: usize| layout.speakers[k].pinned || layout.speakers[k].disabled;
        stays(i) || layout.mirror_of(i).is_some_and(stays)
    };
    for i in (0..out.speakers.len()).filter(|&i| held(i)) {
        out.speakers[i].pos = layout.speakers[i].pos;
    }
    let mut as_before = out.clone();
    for (now, was) in as_before.speakers.iter_mut().zip(&layout.speakers) {
        if !matches!(was.role, Role::Left | Role::Right | Role::Center) {
            now.pos = was.pos;
        }
    }
    if as_before == out {
        vec![out]
    } else {
        vec![out, as_before]
    }
}

#[cfg(test)]
#[path = "usable_tests.rs"]
mod tests;
