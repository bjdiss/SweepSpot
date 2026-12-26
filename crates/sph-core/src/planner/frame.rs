//! Listener orientation, cardinal/diagonal room frames, and wall ray helpers.

use super::*;
use crate::channels::Role;
use crate::room::{Ceiling, CutoutCorner, Footprint, Point3, RoomDims, SlopeWall, WallSegment};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};

// Listener orientation
// ---------------------------------------------------------------------------

/// A direction in the floor plane (unit vector, x toward the right wall, y toward the back wall).
pub type Dir = (f64, f64);

/// Facing when nothing says otherwise: toward the front wall.
pub(super) const DEFAULT_FACING: Dir = (0.0, -1.0);
/// The L/R midpoint closer to the seat than this counts as level with it.
pub(super) const LEVEL_M: f64 = 0.15;
/// Gap between each speaker's front baffle and its nearer wall in a corner arrangement, metres
/// (close enough to push the wall dip above 300 Hz while keeping a typical cabinet inside the wall).
pub(super) const CORNER_GAP_M: f64 = 0.28;
pub(super) const R2: f64 = FRAC_1_SQRT_2;
/// The eight 45° directions, counter-clockwise from +x in the maths sense (y grows downward on
/// screen, so on screen it runs clockwise): index k is at k · 45°.
pub(super) const DIRS8: [Dir; 8] =
    [(1.0, 0.0), (R2, R2), (0.0, 1.0), (-R2, R2), (-1.0, 0.0), (-R2, -R2), (0.0, -1.0), (R2, -R2)];

pub(super) fn unit(x: f64, y: f64) -> Option<Dir> {
    let n = x.hypot(y);
    (n.is_finite() && n > 1e-9).then_some((x / n, y / n))
}

/// The listener's left when facing `d`.
#[inline]
pub(super) fn left_of(d: Dir) -> Dir {
    (d.1, -d.0)
}

/// Index into [`DIRS8`] of `d` snapped to 45°, favouring the walls: within 30° of a wall's
/// direction it snaps to the wall, so a seat moved off the centre line of a front-wall setup
/// keeps mirroring left/right; only a clearly diagonal facing (within 15° of 45°) counts as
/// aimed into a corner.
#[inline]
pub(super) fn snap8_index(d: Dir) -> usize {
    let q = d.1.atan2(d.0) / FRAC_PI_4; // in units of 45°
    let wall = 2.0 * (q * 0.5).round();
    let k = if (q - wall).abs() <= 30.0 / 45.0 { wall } else { q.round() };
    (k as i64).rem_euclid(8) as usize
}

/// `d` snapped to a multiple of 45° (exact components: 0, ±1, ±1/√2); see [`snap8_index`].
pub fn snap8(d: Dir) -> Dir {
    DIRS8[snap8_index(d)]
}

/// `p` mirrored about the line through `seat` along the snapped direction `a` (height kept).
pub(super) fn reflect(seat: Point3, a: Dir, p: Point3) -> Point3 {
    let (x, y) = if a.0 == 0.0 {
        (2.0 * seat.x - p.x, p.y)
    } else if a.1 == 0.0 {
        (p.x, 2.0 * seat.y - p.y)
    } else if a.0 * a.1 > 0.0 {
        (seat.x + (p.y - seat.y), seat.y + (p.x - seat.x))
    } else {
        (seat.x - (p.y - seat.y), seat.y - (p.x - seat.x))
    };
    Point3::new(x, y, p.z)
}

/// Direction a listener at `seat` faces with Left at `l` and Right at `r`: toward their
/// midpoint, so the seat turns to the speakers wherever they are. With the pair level with the
/// seat (midpoint within 15 cm) it faces square to the L→R line with Left on its left.
pub(super) fn facing_lr(seat: Point3, l: Point3, r: Point3) -> Dir {
    let mx = 0.5 * (l.x + r.x) - seat.x;
    let my = 0.5 * (l.y + r.y) - seat.y;
    if mx.hypot(my) >= LEVEL_M {
        if let Some(d) = unit(mx, my) {
            return d;
        }
    }
    unit(r.y - l.y, -(r.x - l.x)).unwrap_or(DEFAULT_FACING)
}

/// Direction a listener at `seat` faces: toward the middle of Left and Right when both exist,
/// else toward the centre speaker, else toward the middle of the other front speakers, else the
/// front wall.
pub fn listener_facing(seat: Point3, speakers: &[PlannedSpeaker]) -> Dir {
    listener_facing_by(seat, speakers, |i| speakers[i].pos)
}

/// [`listener_facing`] with speaker positions taken from `pos_of` (to try a move).
pub(super) fn listener_facing_by(seat: Point3, speakers: &[PlannedSpeaker], pos_of: impl Fn(usize) -> Point3) -> Dir {
    if let Some((li, ri)) = find_lr(speakers) {
        return facing_lr(seat, pos_of(li), pos_of(ri));
    }
    if let Some(ci) = speakers.iter().position(|s| !s.disabled && s.role == Role::Center) {
        let c = pos_of(ci);
        if let Some(d) = unit(c.x - seat.x, c.y - seat.y).filter(|_| (c.x - seat.x).hypot(c.y - seat.y) >= LEVEL_M) {
            return d;
        }
    }
    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0usize);
    for (i, sp) in speakers.iter().enumerate() {
        if !sp.disabled && is_front_main(sp.role) {
            let p = pos_of(i);
            sx += p.x;
            sy += p.y;
            n += 1;
        }
    }
    if n > 0 {
        let mx = sx / n as f64 - seat.x;
        let my = sy / n as f64 - seat.y;
        if mx.hypot(my) >= LEVEL_M {
            if let Some(d) = unit(mx, my) {
                return d;
            }
        }
    }
    DEFAULT_FACING
}

pub(super) fn wall_from_side(side: SlopeWall) -> Wall {
    match side {
        SlopeWall::Left => Wall::Left,
        SlopeWall::Right => Wall::Right,
        SlopeWall::Front => Wall::Front,
        SlopeWall::Back => Wall::Back,
    }
}

/// First wall hit going from `p` along `u`: the wall, ray distance `t`, and perpendicular gap to it.
pub(super) fn ray_to_wall(room: RoomDims, p: Point3, u: Dir) -> (Wall, f64, f64) {
    ray_to_wall_in(room, &room.wall_segments(), p, u)
}

/// [`ray_to_wall`] given `room.wall_segments()`.
pub(super) fn ray_to_wall_in(room: RoomDims, walls: &[WallSegment], p: Point3, u: Dir) -> (Wall, f64, f64) {
    if let Some((t, seg)) = crate::room::ray_hit_walls_2d(walls, p.x, p.y, u.0, u.1) {
        return (wall_from_side(seg.side), t, seg.signed_dist(p.x, p.y).max(0.0));
    }
    let mut best = (Wall::Front, f64::INFINITY, p.y.max(0.0));
    let mut consider = |wall: Wall, gap: f64, comp: f64| {
        let t = gap.max(0.0) / comp;
        if t < best.1 {
            best = (wall, t, gap.max(0.0));
        }
    };
    if u.0 < -1e-12 {
        consider(Wall::Left, p.x, -u.0);
    }
    if u.0 > 1e-12 {
        consider(Wall::Right, room.width - p.x, u.0);
    }
    if u.1 < -1e-12 {
        consider(Wall::Front, p.y, -u.1);
    }
    if u.1 > 1e-12 {
        consider(Wall::Back, room.length - p.y, u.1);
    }
    best
}

/// A point `radius` from `seat` at `angle_deg` from the facing `d` (positive = to the
/// listener's right), pulled in to stay 0.25 m off the walls.
pub(super) fn around(room: RoomDims, seat: Point3, d: Dir, angle_deg: f64, radius: f64, z: f64) -> Point3 {
    let a = angle_deg.to_radians();
    let rv = (-d.1, d.0);
    let u = (d.0 * a.cos() + rv.0 * a.sin(), d.1 * a.cos() + rv.1 * a.sin());
    let (_, reach, _) = ray_to_wall(room, seat, u);
    let r = radius.min(reach - 0.25).max(0.3);
    room.clamp(Point3::new(seat.x + u.0 * r, seat.y + u.1 * r, z), 0.1)
}

/// What a layout can be aimed at: a wall or a corner (clockwise from the front wall as seen on
/// the plan, front wall at the top).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    FrontWall,
    FrontRight,
    RightWall,
    BackRight,
    BackWall,
    BackLeft,
    LeftWall,
    FrontLeft,
}

impl Anchor {
    pub const ALL: [Anchor; 8] = [
        Anchor::FrontWall,
        Anchor::FrontRight,
        Anchor::RightWall,
        Anchor::BackRight,
        Anchor::BackWall,
        Anchor::BackLeft,
        Anchor::LeftWall,
        Anchor::FrontLeft,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&a| a == self).unwrap_or(0)
    }

    /// Direction the listener faces when aimed at this anchor.
    pub fn dir(self) -> Dir {
        match self {
            Anchor::FrontWall => DIRS8[6],
            Anchor::FrontRight => DIRS8[7],
            Anchor::RightWall => DIRS8[0],
            Anchor::BackRight => DIRS8[1],
            Anchor::BackWall => DIRS8[2],
            Anchor::BackLeft => DIRS8[3],
            Anchor::LeftWall => DIRS8[4],
            Anchor::FrontLeft => DIRS8[5],
        }
    }

    /// The anchor whose direction is nearest to `d`.
    pub fn from_dir(d: Dir) -> Anchor {
        Self::ALL
            .into_iter()
            .max_by(|a, b| {
                let da = a.dir().0 * d.0 + a.dir().1 * d.1;
                let db = b.dir().0 * d.0 + b.dir().1 * d.1;
                da.total_cmp(&db)
            })
            .unwrap_or(Anchor::FrontWall)
    }

    /// The wall, or `None` for a corner.
    pub fn wall(self) -> Option<Wall> {
        match self {
            Anchor::FrontWall => Some(Wall::Front),
            Anchor::RightWall => Some(Wall::Right),
            Anchor::BackWall => Some(Wall::Back),
            Anchor::LeftWall => Some(Wall::Left),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Anchor::FrontWall => "front wall",
            Anchor::FrontRight => "front-right corner",
            Anchor::RightWall => "right wall",
            Anchor::BackRight => "back-right corner",
            Anchor::BackWall => "back wall",
            Anchor::BackLeft => "back-left corner",
            Anchor::LeftWall => "left wall",
            Anchor::FrontLeft => "front-left corner",
        }
    }
}

/// A rotation of the room that turns a layout facing a wall into one facing the front wall, so
/// the optimiser (written for that case) serves all four walls. Left/right stay left/right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Frame {
    Front,
    Back,
    Left,
    Right,
}

impl Frame {
    /// The frame for a snapped facing, or `None` when it points into a corner.
    pub(super) fn of(axis: Dir) -> Option<Frame> {
        if axis == DIRS8[6] {
            Some(Frame::Front)
        } else if axis == DIRS8[2] {
            Some(Frame::Back)
        } else if axis == DIRS8[4] {
            Some(Frame::Left)
        } else if axis == DIRS8[0] {
            Some(Frame::Right)
        } else {
            None
        }
    }

    pub(super) fn room_to(self, room: RoomDims) -> RoomDims {
        // Bays are first fitted to their wall stretches so the turned room keeps them there.
        let room = if room.has_any_bay() { room.normalized() } else { room };
        let rot_side = |s: SlopeWall| match self {
            Frame::Front => s,
            Frame::Back => s.opposite(),
            Frame::Left => match s {
                SlopeWall::Front => SlopeWall::Right,
                SlopeWall::Back => SlopeWall::Left,
                SlopeWall::Left => SlopeWall::Front,
                SlopeWall::Right => SlopeWall::Back,
            },
            Frame::Right => match s {
                SlopeWall::Front => SlopeWall::Left,
                SlopeWall::Back => SlopeWall::Right,
                SlopeWall::Left => SlopeWall::Back,
                SlopeWall::Right => SlopeWall::Front,
            },
        };
        let ceiling = match (self, room.ceiling) {
            (Frame::Front, c) => c,
            (_, Ceiling::Flat) => Ceiling::Flat,
            (_, Ceiling::DoubleGable { flat_height, slope_run }) => Ceiling::DoubleGable { flat_height, slope_run },
            (_, Ceiling::Slanted { high_wall, high_height }) => {
                Ceiling::Slanted { high_wall: rot_side(high_wall), high_height }
            }
            (Frame::Back, Ceiling::Gable { ridge, peak_height }) => Ceiling::Gable { ridge, peak_height },
            (Frame::Left | Frame::Right, Ceiling::Gable { ridge, peak_height }) => {
                Ceiling::Gable { ridge: ridge.perpendicular(), peak_height }
            }
        };
        let footprint = match (self, room.footprint) {
            (Frame::Front, f) => f,
            (_, Footprint::Rectangle) => Footprint::Rectangle,
            (Frame::Back, Footprint::LShape { corner, cut_width, cut_length }) => {
                Footprint::LShape { corner: corner.opposite(), cut_width, cut_length }
            }
            (Frame::Left, Footprint::LShape { corner, cut_width, cut_length }) => {
                let corner = match corner {
                    CutoutCorner::FrontLeft => CutoutCorner::FrontRight,
                    CutoutCorner::FrontRight => CutoutCorner::BackRight,
                    CutoutCorner::BackRight => CutoutCorner::BackLeft,
                    CutoutCorner::BackLeft => CutoutCorner::FrontLeft,
                };
                Footprint::LShape { corner, cut_width: cut_length, cut_length: cut_width }
            }
            (Frame::Right, Footprint::LShape { corner, cut_width, cut_length }) => {
                let corner = match corner {
                    CutoutCorner::FrontLeft => CutoutCorner::BackLeft,
                    CutoutCorner::BackLeft => CutoutCorner::BackRight,
                    CutoutCorner::BackRight => CutoutCorner::FrontRight,
                    CutoutCorner::FrontRight => CutoutCorner::FrontLeft,
                };
                Footprint::LShape { corner, cut_width: cut_length, cut_length: cut_width }
            }
            (Frame::Back, Footprint::UShape { side, notch_width, notch_depth, notch_offset }) => {
                Footprint::UShape { side: side.opposite(), notch_width, notch_depth, notch_offset: -notch_offset }
            }
            (Frame::Left, Footprint::UShape { side, notch_width, notch_depth, notch_offset }) => {
                let off = match side {
                    SlopeWall::Left | SlopeWall::Right => -notch_offset,
                    SlopeWall::Front | SlopeWall::Back => notch_offset,
                };
                Footprint::UShape { side: rot_side(side), notch_width, notch_depth, notch_offset: off }
            }
            (Frame::Right, Footprint::UShape { side, notch_width, notch_depth, notch_offset }) => {
                let off = match side {
                    SlopeWall::Front | SlopeWall::Back => -notch_offset,
                    SlopeWall::Left | SlopeWall::Right => notch_offset,
                };
                Footprint::UShape { side: rot_side(side), notch_width, notch_depth, notch_offset: off }
            }
            (frame, Footprint::Polygon(poly)) => {
                let fk = match frame {
                    Frame::Front => 0,
                    Frame::Back => 1,
                    Frame::Left => 2,
                    Frame::Right => 3,
                };
                Footprint::Polygon(poly.rotate_frame(room.width, room.length, fk))
            }
        };
        // Rotate extra wall notches and all bay windows alongside the room.
        let rot_offset = |wall: SlopeWall, off: f64| match (self, wall) {
            (Frame::Front, _) => off,
            (Frame::Back, _) => -off,
            (Frame::Left, SlopeWall::Left | SlopeWall::Right) | (Frame::Right, SlopeWall::Front | SlopeWall::Back) => {
                -off
            }
            _ => off,
        };
        let mut extra_notches = [None; 4];
        for wall in SlopeWall::ALL {
            if let Some(n) = room.extra_notches[wall.index()] {
                let nw = rot_side(wall);
                extra_notches[nw.index()] = Some(crate::room::WallNotch { offset: rot_offset(wall, n.offset), ..n });
            }
        }
        let mut rot_bays = [None; 4];
        for wall in SlopeWall::ALL {
            if let Some(b) = room.bay_on(wall) {
                let nw = rot_side(wall);
                rot_bays[nw.index()] = Some(crate::room::Bay { wall: nw, offset: rot_offset(wall, b.offset), ..b });
            }
        }
        let base = match self {
            Frame::Front | Frame::Back => {
                RoomDims { ceiling, footprint, extra_notches, bay: None, extra_bays: [None; 4], ..room }
            }
            Frame::Left | Frame::Right => RoomDims {
                width: room.length,
                length: room.width,
                height: room.height,
                ceiling,
                footprint,
                extra_notches,
                bay: None,
                extra_bays: [None; 4],
            },
        };
        base.with_bays(rot_bays)
    }

    /// Room coordinates → this frame (`room` is the real room).
    pub(super) fn point_to(self, p: Point3, room: RoomDims) -> Point3 {
        let (w, l) = (room.width, room.length);
        match self {
            Frame::Front => p,
            Frame::Back => Point3::new(w - p.x, l - p.y, p.z),
            Frame::Left => Point3::new(l - p.y, p.x, p.z),
            Frame::Right => Point3::new(p.y, w - p.x, p.z),
        }
    }

    /// This frame → room coordinates (`room` is the real room).
    pub(super) fn point_from(self, p: Point3, room: RoomDims) -> Point3 {
        let (w, l) = (room.width, room.length);
        match self {
            Frame::Front => p,
            Frame::Back => Point3::new(w - p.x, l - p.y, p.z),
            Frame::Left => Point3::new(p.y, l - p.x, p.z),
            Frame::Right => Point3::new(w - p.y, p.x, p.z),
        }
    }

    pub(super) fn wall_to(self, w: Wall) -> Wall {
        match (self, w) {
            (Frame::Front, w) => w,
            (Frame::Back, Wall::Front) => Wall::Back,
            (Frame::Back, Wall::Back) => Wall::Front,
            (Frame::Back, Wall::Left) => Wall::Right,
            (Frame::Back, Wall::Right) => Wall::Left,
            (Frame::Left, Wall::Left) => Wall::Front,
            (Frame::Left, Wall::Right) => Wall::Back,
            (Frame::Left, Wall::Front) => Wall::Right,
            (Frame::Left, Wall::Back) => Wall::Left,
            (Frame::Right, Wall::Left) => Wall::Back,
            (Frame::Right, Wall::Right) => Wall::Front,
            (Frame::Right, Wall::Front) => Wall::Left,
            (Frame::Right, Wall::Back) => Wall::Right,
        }
    }

    pub(super) fn layout_to(self, layout: &Layout) -> Layout {
        let mut out = layout.clone();
        out.room = self.room_to(layout.room);
        out.seat = self.point_to(layout.seat, layout.room);
        for sp in &mut out.speakers {
            sp.pos = self.point_to(sp.pos, layout.room);
            sp.sub_facing = sp.sub_facing.map(|w| self.wall_to(w));
        }
        let rot_facing = match self {
            Frame::Front => 0u8,
            Frame::Left => 1,
            Frame::Back => 2,
            Frame::Right => 3,
        };
        for (o, src) in out.objects.iter_mut().zip(&layout.objects) {
            if o.is_rotated() {
                let (cx, cy) = o.centre();
                let c = self.point_to(Point3::new(cx, cy, 0.0), layout.room);
                let d_ang = match self {
                    Frame::Front => 0.0,
                    Frame::Left => 90.0,
                    Frame::Back => 180.0,
                    Frame::Right => -90.0,
                };
                *o = RoomObject {
                    x: c.x - 0.5 * o.w,
                    y: c.y - 0.5 * o.d,
                    angle_deg: super::normalize_angle_deg(o.angle_deg + d_ang),
                    ..*o
                };
                continue;
            }
            let a = self.point_to(Point3::new(o.x, o.y, 0.0), layout.room);
            let b = self.point_to(Point3::new(o.x + o.w, o.y + o.d, 0.0), layout.room);
            *o = RoomObject {
                x: a.x.min(b.x),
                y: a.y.min(b.y),
                w: (a.x - b.x).abs(),
                d: (a.y - b.y).abs(),
                // Turned a quarter, the side walls become the front and back walls.
                side_wall: o.side_wall != matches!(self, Frame::Left | Frame::Right),
                facing: o.facing.wrapping_add(rot_facing) & 3,
                ..*o
            };
            // A single door keeps its hinge at the same end of the doorway. A door half way
            // along its wall has no end nearer a corner, and the turned room can pick the other.
            if o.kind == ObjectKind::Door && !o.double_door {
                let (right, back) = crate::openings::door_hinge(layout.room, src);
                let corner = Point3::new(
                    if right { src.x + src.w } else { src.x },
                    if back { src.y + src.d } else { src.y },
                    0.0,
                );
                let h = self.point_to(corner, layout.room);
                let want = (h.x > o.x + 0.5 * o.w, h.y > o.y + 0.5 * o.d);
                let got = crate::openings::door_hinge(out.room, o);
                let same_end =
                    if crate::openings::leaf_on_side_wall(out.room, o) { got.1 == want.1 } else { got.0 == want.0 };
                if !same_end {
                    o.hinge_flip = !o.hinge_flip;
                }
            }
        }
        for p in &mut out.panels {
            let (wx, wy) = match p.wall {
                Wall::Left => (p.coord.unwrap_or(0.0), p.at),
                Wall::Right => (p.coord.unwrap_or(layout.room.width), p.at),
                Wall::Front => (p.at, p.coord.unwrap_or(0.0)),
                Wall::Back => (p.at, p.coord.unwrap_or(layout.room.length)),
            };
            let tp = self.point_to(Point3::new(wx, wy, 0.0), layout.room);
            let nw = self.wall_to(p.wall);
            p.wall = nw;
            p.at = if matches!(nw, Wall::Left | Wall::Right) { tp.y } else { tp.x };
            p.coord = p.coord.map(|_| if matches!(nw, Wall::Left | Wall::Right) { tp.x } else { tp.y });
        }
        out
    }

    /// Map `canon` (from [`Frame::layout_to`] of `orig`) back; positions it did not change are
    /// copied from `orig` bit for bit.
    pub(super) fn layout_from(self, canon: &Layout, orig: &Layout) -> Layout {
        let before = self.layout_to(orig);
        let mut out = orig.clone();
        if canon.seat != before.seat {
            out.seat = self.point_from(canon.seat, orig.room);
        }
        for ((dst, c), b) in out.speakers.iter_mut().zip(&canon.speakers).zip(&before.speakers) {
            if c.pos != b.pos {
                dst.pos = self.point_from(c.pos, orig.room);
            }
        }
        out
    }
}
