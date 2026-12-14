//! Room geometry and a low-frequency room model: predict where to move a speaker next.
//!
//! Below ~200 Hz a room is a resonator with a countable set of modes. For a rectangular room
//! with rigid-ish walls each mode is a product of cosines, and the pressure at a receiver from a
//! source is the modal sum (Kuttruff, *Room Acoustics*, ch. 3)
//!
//! ```text
//!   G(r, r₀, ω) = 4π c²/V · Σₙ ψₙ(r) ψₙ(r₀) / (Λₙ (ωₙ² − ω² + 2jδω)),   ψₙ = Π cos(nᵢ π xᵢ / Lᵢ)
//! ```
//!
//! When the ceiling slopes along one horizontal axis (mono-pitch / slanted, or symmetric gable /
//! cathedral), the 3D Helmholtz equation stays separable along the flat horizontal axis, and the
//! 2D cross-section along the sloped axis is solved once (and cached) by [`crate::modal2d`].
//!
//! The damping is not the same for every mode ([`mode_damping_factor`]): a mode loses energy where
//! its pressure meets an absorbing surface, and an axial mode runs parallel to four of the six
//! surfaces (grazing incidence), so with the absorption on the boundaries it decays about 1.5×
//! slower than an oblique mode, which decays as Sabine's diffuse field does: δ = 6.91 / RT60
//! (Morse & Ingard 1968, §9.5; Kuttruff, *Room Acoustics*, §3.5). Real rooms are not perfect
//! enclosures, so the model is *calibrated* against what was measured: RT60 is fitted, and each
//! speaker gets a smooth (½-octave) correction for its own low-frequency response and the model's
//! broad errors. What the model is trusted for is the fine structure — where the peaks and nulls
//! go when a speaker moves — which is what decides placement.
//!
//! Coordinates: x from the left wall, y from the front wall (behind the speakers), z from the
//! floor, all in metres, "left" as seen from the seat facing the speakers.

use crate::modal2d::CrossSection2D;
use crate::modal_fem::{FloorModes2D, Modal3D};
use crate::response::log_grid;
use crate::score::{bass_roughness, EqPlan};
use crate::sum::{MemberCfg, Xover};
use crate::SPEED_OF_SOUND;
use rustfft::num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Point3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn dist(&self, o: &Point3) -> f64 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2) + (self.z - o.z).powi(2)).sqrt()
    }
}

/// Which wall a single-slope (mono-pitch) ceiling rises toward, or which side of the room
/// holds a U-shaped recess or a wall segment faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SlopeWall {
    /// Highest at the back wall (`y = length`), lowest at the front wall (`y = 0`).
    #[default]
    Back,
    /// Highest at the front wall (`y = 0`), lowest at the back wall (`y = length`).
    Front,
    /// Highest at the right wall (`x = width`), lowest at the left wall (`x = 0`).
    Right,
    /// Highest at the left wall (`x = 0`), lowest at the right wall (`x = width`).
    Left,
}

impl SlopeWall {
    pub const ALL: [SlopeWall; 4] = [SlopeWall::Front, SlopeWall::Back, SlopeWall::Left, SlopeWall::Right];

    pub const fn opposite(self) -> Self {
        match self {
            SlopeWall::Front => SlopeWall::Back,
            SlopeWall::Back => SlopeWall::Front,
            SlopeWall::Left => SlopeWall::Right,
            SlopeWall::Right => SlopeWall::Left,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            SlopeWall::Front => "Front",
            SlopeWall::Back => "Back",
            SlopeWall::Left => "Left",
            SlopeWall::Right => "Right",
        }
    }

    /// Index into `[Front, Back, Left, Right]` for UI selectors.
    pub const fn index(self) -> usize {
        match self {
            SlopeWall::Front => 0,
            SlopeWall::Back => 1,
            SlopeWall::Left => 2,
            SlopeWall::Right => 3,
        }
    }

    pub const fn from_index(i: usize) -> Self {
        match i {
            0 => SlopeWall::Front,
            1 => SlopeWall::Back,
            2 => SlopeWall::Left,
            _ => SlopeWall::Right,
        }
    }
}

/// Which corner is removed from the bounding box in an L-shaped room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CutoutCorner {
    /// Cutout at `(0, 0)` (front-left corner).
    FrontLeft,
    /// Cutout at `(width, 0)` (front-right corner).
    FrontRight,
    /// Cutout at `(0, length)` (back-left corner).
    BackLeft,
    /// Cutout at `(width, length)` (back-right corner).
    #[default]
    BackRight,
}

impl CutoutCorner {
    pub const ALL: [CutoutCorner; 4] =
        [CutoutCorner::FrontLeft, CutoutCorner::FrontRight, CutoutCorner::BackLeft, CutoutCorner::BackRight];

    pub const fn name(self) -> &'static str {
        match self {
            CutoutCorner::FrontLeft => "Front-left",
            CutoutCorner::FrontRight => "Front-right",
            CutoutCorner::BackLeft => "Back-left",
            CutoutCorner::BackRight => "Back-right",
        }
    }

    /// Index into `[FrontLeft, FrontRight, BackLeft, BackRight]` for UI selectors.
    pub const fn index(self) -> usize {
        match self {
            CutoutCorner::FrontLeft => 0,
            CutoutCorner::FrontRight => 1,
            CutoutCorner::BackLeft => 2,
            CutoutCorner::BackRight => 3,
        }
    }

    pub const fn from_index(i: usize) -> Self {
        match i {
            0 => CutoutCorner::FrontLeft,
            1 => CutoutCorner::FrontRight,
            2 => CutoutCorner::BackLeft,
            _ => CutoutCorner::BackRight,
        }
    }

    pub const fn opposite(self) -> Self {
        match self {
            CutoutCorner::FrontLeft => CutoutCorner::BackRight,
            CutoutCorner::FrontRight => CutoutCorner::BackLeft,
            CutoutCorner::BackLeft => CutoutCorner::FrontRight,
            CutoutCorner::BackRight => CutoutCorner::FrontLeft,
        }
    }
}

/// Floor-plan shape inside the `[0, width] × [0, length]` bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Footprint {
    /// Standard rectangular floor plan.
    #[default]
    Rectangle,
    /// L-shaped room: `[0, width] × [0, length]` minus a rectangular corner cutout of
    /// size `cut_width × cut_length` at `corner`.
    LShape {
        corner: CutoutCorner,
        /// Missing width along `x`, m.
        cut_width: f64,
        /// Missing length along `y`, m.
        cut_length: f64,
    },
    /// U-shaped room: `[0, width] × [0, length]` minus a rectangular recess on `side`
    /// of width `notch_width` (parallel to `side`) and depth `notch_depth` (into the room),
    /// shifted by `notch_offset` along the wall (0 = centred).
    UShape {
        side: SlopeWall,
        notch_width: f64,
        notch_depth: f64,
        #[serde(default)]
        notch_offset: f64,
    },
}

/// A bay window: the room reaches out through part of one outer wall, closed by three panes of
/// glass: two side panes at an angle to the wall and a front pane parallel to it (a box bay when
/// the front pane is as wide as the opening). Its floor is part of the room: [`RoomDims::width`]
/// and [`RoomDims::length`] include it, and the main room (with any L or U cutout) is the rest,
/// [`RoomDims::main_box`]. The main room keeps the ceiling it has without the bay, and the bay has
/// a flat ceiling at the lowest height of that ceiling along the opening.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bay {
    /// The wall it reaches out through.
    pub wall: SlopeWall,
    /// Its centre along that wall from the wall's centre, m (positive toward the right on the
    /// front and back walls, toward the back on the side walls).
    #[serde(default)]
    pub offset: f64,
    /// Width where it meets the room, m.
    pub opening: f64,
    /// Width of the front pane, m (as wide as `opening` for a box bay).
    pub front: f64,
    /// How far it reaches out from the wall, m.
    pub depth: f64,
    /// Gap between the top of the glass and the ceiling, m.
    #[serde(default = "Bay::default_head_gap")]
    pub head_gap: f64,
    /// Glazing, drapes and the sill height of its panes.
    #[serde(default = "Bay::default_glass")]
    pub glass: crate::planner::WindowSpec,
}

/// Shallowest bay, m.
pub const MIN_BAY_DEPTH_M: f64 = 0.15;
/// Narrowest bay opening, m.
pub const MIN_BAY_OPENING_M: f64 = 0.6;
/// Narrowest front pane, m.
pub const MIN_BAY_FRONT_M: f64 = 0.2;
/// Deepest bay, m.
pub const MAX_BAY_DEPTH_M: f64 = 3.0;
/// How much shorter than the room's side along its wall a bay's opening must be, m.
pub const BAY_OPENING_MARGIN_M: f64 = 0.2;
/// Least distance from a bay's opening to each end of the stretch of wall it sits on, m.
pub const BAY_END_GAP_M: f64 = 0.05;
/// Largest gap between the top of a bay's glass and the ceiling, m.
pub const MAX_BAY_HEAD_GAP_M: f64 = 1.5;
/// Highest sill of a bay's glass, m.
pub const MAX_BAY_SILL_M: f64 = 2.0;
/// A bay sits only on a stretch of wall longer than this, m.
const MIN_BAY_STRETCH_M: f64 = 0.3;
/// Shortest the main room can be across the bay's wall, m.
const MIN_MAIN_M: f64 = 1.0;

impl Bay {
    /// Glass up to this far below the ceiling unless set, m (about 1 ft).
    pub const DEFAULT_HEAD_GAP_M: f64 = 0.30;

    fn default_head_gap() -> f64 {
        Self::DEFAULT_HEAD_GAP_M
    }

    fn default_glass() -> crate::planner::WindowSpec {
        crate::planner::WindowSpec { sill: 0.0, ..crate::planner::WindowSpec::DEFAULT }
    }

    /// A typical angled bay in `wall`: 2.4 m opening, 1.4 m front pane, 0.6 m deep, glass from
    /// the floor to 30 cm below the ceiling.
    pub fn new(wall: SlopeWall) -> Self {
        Self {
            wall,
            offset: 0.0,
            opening: 2.4,
            front: 1.4,
            depth: 0.6,
            head_gap: Self::DEFAULT_HEAD_GAP_M,
            glass: Self::default_glass(),
        }
    }

    /// Angle between each side pane and the wall it leaves, degrees (90 for a box bay).
    pub fn side_angle_deg(&self) -> f64 {
        self.depth.atan2(0.5 * (self.opening - self.front).max(0.0)).to_degrees()
    }

    /// Kept within legal ranges for a bounding box `along` the bay's wall and `perp` across it.
    /// The offset is only made finite here: [`RoomDims::normalized`] then fits the opening and
    /// offset to the stretch of wall the bay sits on ([`RoomDims::fit_bay`]).
    fn normalized(self, along: f64, perp: f64) -> Self {
        let fin = |v: f64, d: f64| if v.is_finite() { v } else { d };
        let typical = Self::new(self.wall);
        let max_depth = (perp - MIN_MAIN_M).clamp(MIN_BAY_DEPTH_M, MAX_BAY_DEPTH_M);
        let depth = fin(self.depth, typical.depth).clamp(MIN_BAY_DEPTH_M, max_depth);
        let max_open = (along - BAY_OPENING_MARGIN_M).max(MIN_BAY_OPENING_M);
        let opening = fin(self.opening, typical.opening).clamp(MIN_BAY_OPENING_M.min(max_open), max_open);
        let front = fin(self.front, 0.5 * opening).clamp(MIN_BAY_FRONT_M.min(opening), opening);
        let offset = fin(self.offset, 0.0);
        let head_gap = fin(self.head_gap, Self::DEFAULT_HEAD_GAP_M).clamp(0.0, MAX_BAY_HEAD_GAP_M);
        let mut glass = self.glass;
        glass.sill = fin(glass.sill, 0.0).clamp(0.0, MAX_BAY_SILL_M);
        Self { wall: self.wall, offset, opening, front, depth, head_gap, glass }
    }
}

/// How a room with a bay splits its ceiling ([`RoomDims::bay_split`]).
#[derive(Clone, Copy, Debug)]
struct BaySplit {
    /// The main room as a room of its own.
    main: RoomDims,
    /// Where the main room's origin is in the room.
    origin: [f64; 2],
    /// The bay's wall.
    wall: SlopeWall,
    /// Where the opening's line is across that wall, m.
    m: f64,
    /// Where the opening starts and ends along that wall, m.
    a0: f64,
    a1: f64,
    /// Height of the bay's flat ceiling, m.
    height: f64,
}

impl BaySplit {
    /// How far past the opening's line a point must be to count as in the bay, m. Points worked
    /// out on that line (on the main wall beside the opening, or on the face above it) can land
    /// a rounding error to either side of it, and belong to the main room.
    const LINE_TOL_M: f64 = 1e-9;

    /// How far `(x, y)` is past the opening's line towards the bay, m, and where it is along the
    /// bay's wall.
    #[inline]
    fn past_and_along(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, p] = bay_xy(self.wall, x, y);
        match self.wall {
            SlopeWall::Back | SlopeWall::Right => (p - self.m, a),
            SlopeWall::Front | SlopeWall::Left => (self.m - p, a),
        }
    }

    /// Whether `(x, y)` is in the bay (under its flat ceiling): past the opening's line by more
    /// than [`Self::LINE_TOL_M`] and within the opening's span along the wall.
    #[inline]
    fn in_bay(&self, x: f64, y: f64) -> bool {
        let (past, a) = self.past_and_along(x, y);
        past > Self::LINE_TOL_M && a >= self.a0 && a <= self.a1
    }

    /// Whether `(x, y)` is on the opening itself, within [`Self::LINE_TOL_M`] of its line.
    #[inline]
    fn on_opening(&self, x: f64, y: f64) -> bool {
        let (past, a) = self.past_and_along(x, y);
        past.abs() <= Self::LINE_TOL_M && a >= self.a0 && a <= self.a1
    }

    /// Whether the axis-aligned rectangle `[x0, x1] × [y0, y1]` reaches into the bay: past the
    /// opening's line and overlapping the opening's span.
    fn rect_reaches_bay(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
        let (p0, a0) = self.past_and_along(x0, y0);
        let (p1, a1) = self.past_and_along(x1, y1);
        p0.max(p1) > Self::LINE_TOL_M && a0.max(a1) >= self.a0 && a0.min(a1) <= self.a1
    }

    /// Height of the main room's ceiling at `(x, y)` in the room's coordinates, m.
    fn main_height_at(&self, x: f64, y: f64) -> f64 {
        self.main.ceiling_height_at(x - self.origin[0], y - self.origin[1])
    }

    /// Height of the ceiling at `(x, y)`, m ([`RoomDims::ceiling_height_at`]).
    #[inline]
    fn height_at(&self, x: f64, y: f64) -> f64 {
        if self.in_bay(x, y) {
            self.height
        } else {
            self.main_height_at(x, y)
        }
    }

    /// Whether the point `p` over the floor is on the ceiling ([`RoomDims::on_ceiling`]). The
    /// main room's planes run on over the bay and the bay's plane over the main room, so the
    /// point must be at the ceiling height there (on the opening itself, either one).
    fn on_ceiling(&self, p: [f64; 3]) -> bool {
        (p[2] - self.height_at(p[0], p[1])).abs() <= 1e-5
            || (self.on_opening(p[0], p[1]) && (p[2] - self.height).abs() <= 1e-5)
    }
}

/// A room with a bay, worked out once ([`RoomDims::bay_parts`]).
#[derive(Clone, Copy, Debug)]
struct BayParts {
    /// The room these are for, as given.
    room: RoomDims,
    /// That room normalized ([`RoomDims::normalized`]).
    norm: RoomDims,
    /// The bay's outline ([`RoomDims::bay_outline`]).
    outline: Option<[[f64; 2]; 4]>,
    /// The L or U cutout ([`RoomDims::cutout_rect`]).
    cutout: Option<[f64; 4]>,
    /// How the ceiling splits between the main room and the bay.
    split: BaySplit,
}

impl BayParts {
    /// [`RoomDims::contains_xy`] for a point already inside the bounding box.
    #[inline]
    fn contains_in_box(&self, x: f64, y: f64) -> bool {
        let eps = 1e-9;
        let [mx0, my0, mx1, my1] = self.norm.main_box_raw();
        if x >= mx0 - eps && x <= mx1 + eps && y >= my0 - eps && y <= my1 + eps {
            return !self
                .cutout
                .is_some_and(|[cx0, cy0, cx1, cy1]| x > cx0 + eps && x < cx1 - eps && y > cy0 + eps && y < cy1 - eps);
        }
        self.outline.is_some_and(|q| in_convex(&q, x, y, 1e-9))
    }
}

/// A room's floor and ceiling worked out once, for asking about very many points (as ray
/// tracing does): [`Self::contains_xy`], [`Self::ceiling_height_at`] and [`Self::on_ceiling`]
/// give the same answers as the [`RoomDims`] methods of the same names.
#[derive(Clone, Copy, Debug)]
pub struct RoomShape {
    room: RoomDims,
    /// [`RoomDims::cutout_rect`].
    cutout: Option<[f64; 4]>,
    bay: Option<BayParts>,
}

impl RoomShape {
    pub fn new(room: RoomDims) -> Self {
        Self { room, cutout: room.cutout_rect(), bay: room.bay_parts() }
    }

    /// [`RoomDims::contains_xy`].
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64) -> bool {
        let eps = 1e-9;
        if x < -eps || x > self.room.width + eps || y < -eps || y > self.room.length + eps {
            return false;
        }
        if let Some(p) = &self.bay {
            return p.contains_in_box(x, y);
        }
        !self
            .cutout
            .is_some_and(|[cx0, cy0, cx1, cy1]| x > cx0 + eps && x < cx1 - eps && y > cy0 + eps && y < cy1 - eps)
    }

    /// [`RoomDims::ceiling_height_at`].
    #[inline]
    pub fn ceiling_height_at(&self, x: f64, y: f64) -> f64 {
        match &self.bay {
            Some(p) => p.split.height_at(x, y),
            None => self.room.ceiling_height_at(x, y),
        }
    }

    /// [`RoomDims::on_ceiling`].
    pub fn on_ceiling(&self, planes: &[RoomPlane], p: [f64; 3]) -> bool {
        match &self.bay {
            Some(b) => self.contains_xy(p[0], p[1]) && b.split.on_ceiling(p),
            None => self.contains_xy(p[0], p[1]) && planes.iter().all(|other| other.signed_dist(p) >= -1e-5),
        }
    }
}

/// `(along, perp)` coordinates of a bay on `wall` → `(x, y)`; also the other way round,
/// `(x, y)` → `(along, perp)`, as it only swaps them for a side wall.
#[inline]
pub fn bay_xy(wall: SlopeWall, along: f64, perp: f64) -> [f64; 2] {
    match wall {
        SlopeWall::Front | SlopeWall::Back => [along, perp],
        SlopeWall::Left | SlopeWall::Right => [perp, along],
    }
}

/// [`RoomDims::ray_hit_wall_2d`] against a room's [`RoomDims::wall_segments`] already worked out.
pub fn ray_hit_walls_2d(walls: &[WallSegment], ox: f64, oy: f64, dx: f64, dy: f64) -> Option<(f64, WallSegment)> {
    let mut best_t = f64::INFINITY;
    let mut best_seg = None;
    for &seg in walls {
        let denom = seg.normal[0] * dx + seg.normal[1] * dy;
        if denom >= -1e-12 {
            continue;
        }
        let t = -seg.signed_dist(ox, oy) / denom;
        if t < -1e-9 || t >= best_t {
            continue;
        }
        let hx = ox + t.max(0.0) * dx;
        let hy = oy + t.max(0.0) * dy;
        if seg.covers(hx, hy, 1e-6) {
            best_t = t.max(0.0);
            best_seg = Some(seg);
        }
    }
    best_seg.map(|s| (best_t, s))
}

/// Whether `(x, y)` is inside the convex polygon `poly` (either winding), within `eps`.
fn in_convex(poly: &[[f64; 2]], x: f64, y: f64, eps: f64) -> bool {
    let n = poly.len();
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let [x0, y0] = poly[i];
        let [x1, y1] = poly[(i + 1) % n];
        let len = (x1 - x0).hypot(y1 - y0);
        if len < 1e-12 {
            continue;
        }
        let cross = ((x1 - x0) * (y - y0) - (y1 - y0) * (x - x0)) / len;
        if cross > eps {
            pos = true;
        } else if cross < -eps {
            neg = true;
        }
    }
    !(pos && neg)
}

/// Twice the signed area of `poly` (positive counter-clockwise with `y` up).
fn signed_area2(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let [x0, y0] = poly[i];
            let [x1, y1] = poly[(i + 1) % n];
            x0 * y1 - x1 * y0
        })
        .sum()
}

/// Whether the open segment `(ax, ay) → (bx, by)` passes through the open box `cut`
/// (Liang–Barsky clipping); `false` without one.
fn segment_crosses_open_box(cut: Option<[f64; 4]>, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
    let Some([cx0, cy0, cx1, cy1]) = cut else {
        return false;
    };
    let (dx, dy) = (bx - ax, by - ay);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-dx, ax - cx0), (dx, cx1 - ax), (-dy, ay - cy0), (dy, cy1 - ay)] {
        if p.abs() < 1e-12 {
            if q <= 1e-9 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    t1 - t0 > 1e-5
}

/// The parts of a room's bounding box that are not floor, from [`RoomDims::floor_blockers`]:
/// the same test as [`RoomDims::segment_blocked_2d`] without working them out on every call.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorBlockers {
    /// The main room's box, with a bay.
    main: Option<[f64; 4]>,
    /// The bay's wings.
    wings: Vec<[[f64; 2]; 4]>,
    /// The L or U cutout.
    cutout: Option<[f64; 4]>,
}

impl FloorBlockers {
    /// [`RoomDims::segment_blocked_2d`] for the room these came from.
    pub fn segment_blocked_2d(&self, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
        if let Some([mx0, my0, mx1, my1]) = self.main {
            let in_main = |x: f64, y: f64| x >= mx0 && x <= mx1 && y >= my0 && y <= my1;
            if !(in_main(ax, ay) && in_main(bx, by))
                && self.wings.iter().any(|wing| segment_crosses_convex([ax, ay], [bx, by], wing))
            {
                return true;
            }
        }
        segment_crosses_open_box(self.cutout, ax, ay, bx, by)
    }
}

/// Whether the open segment `a → b` passes through the open interior of the convex polygon
/// `poly` (Cyrus–Beck clipping); touching its edges does not count.
fn segment_crosses_convex(a: [f64; 2], b: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let area2 = signed_area2(poly);
    if area2.abs() < 1e-9 {
        return false;
    }
    let sign = area2.signum();
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let n = poly.len();
    for i in 0..n {
        let [x0, y0] = poly[i];
        let [x1, y1] = poly[(i + 1) % n];
        let len = (x1 - x0).hypot(y1 - y0);
        if len < 1e-12 {
            continue;
        }
        // Inward unit normal.
        let (nx, ny) = (-sign * (y1 - y0) / len, sign * (x1 - x0) / len);
        let q = nx * (a[0] - x0) + ny * (a[1] - y0);
        let p = nx * dx + ny * dy;
        if p.abs() < 1e-12 {
            if q <= 1e-9 {
                return false;
            }
        } else {
            let r = (1e-9 - q) / p;
            if p > 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    t1 - t0 > 1e-5
}

/// One bounded vertical wall segment of the room footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallSegment {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Inward-pointing unit normal in the floor plane: `(±1, 0)` or `(0, ±1)`.
    pub normal: [f64; 2],
    /// Cardinal orientation matching `normal` (`Left` for `+x`, `Right` for `-x`,
    /// `Front` for `+y`, `Back` for `-y`).
    pub side: SlopeWall,
    /// True when this wall bounds an inner cutout/notch rather than the outer bounding box.
    pub is_inner: bool,
    /// One of a [`Bay`]'s three panes.
    pub bay: bool,
}

impl WallSegment {
    /// Length of this wall segment, m.
    #[inline]
    pub fn len(&self) -> f64 {
        (self.x1 - self.x0).hypot(self.y1 - self.y0)
    }

    /// True if the wall runs parallel to `x` or `y` (every wall but a bay's angled panes).
    #[inline]
    pub fn is_axis(&self) -> bool {
        self.normal[0].abs() > 1.0 - 1e-9 || self.normal[1].abs() > 1.0 - 1e-9
    }

    /// Whether the point `(x, y)` on this wall's line lies within the segment's ends, within
    /// `tol`, m.
    #[inline]
    pub fn covers(&self, x: f64, y: f64, tol: f64) -> bool {
        let (dx, dy) = (self.x1 - self.x0, self.y1 - self.y0);
        let len = dx.hypot(dy);
        if len < 1e-12 {
            return (x - self.x0).hypot(y - self.y0) <= tol;
        }
        let t = ((x - self.x0) * dx + (y - self.y0) * dy) / len;
        t >= -tol && t <= len + tol
    }

    /// True if the wall runs parallel to `y` (constant `x = x0`).
    #[inline]
    pub fn is_constant_x(&self) -> bool {
        self.normal[0].abs() > 0.5
    }

    /// Fixed coordinate of this wall (`x0` for a left/right wall, `y0` for a front/back wall), m.
    #[inline]
    pub fn coord(&self) -> f64 {
        if self.is_constant_x() {
            self.x0
        } else {
            self.y0
        }
    }

    /// Sorted coordinate span `(lo, hi)` along the wall's running axis, m.
    #[inline]
    pub fn span(&self) -> (f64, f64) {
        if self.is_constant_x() {
            (self.y0.min(self.y1), self.y0.max(self.y1))
        } else {
            (self.x0.min(self.x1), self.x0.max(self.x1))
        }
    }

    /// Signed distance from `(x, y)` to the infinite line of this wall (`>= 0` on the inward side).
    #[inline]
    pub fn signed_dist(&self, x: f64, y: f64) -> f64 {
        self.normal[0] * (x - self.x0) + self.normal[1] * (y - self.y0)
    }

    /// Minimum Euclidean distance from `(x, y)` to this finite wall segment, m.
    #[inline]
    pub fn dist_xy(&self, x: f64, y: f64) -> f64 {
        let dx = self.x1 - self.x0;
        let dy = self.y1 - self.y0;
        let l2 = dx * dx + dy * dy;
        if l2 < 1e-18 {
            return (x - self.x0).hypot(y - self.y0);
        }
        let t = (((x - self.x0) * dx + (y - self.y0) * dy) / l2).clamp(0.0, 1.0);
        (x - (self.x0 + t * dx)).hypot(y - (self.y0 + t * dy))
    }

    /// Whether `(x, y)` lies on this finite wall segment within `tol`, m.
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64, tol: f64) -> bool {
        self.dist_xy(x, y) <= tol
    }

    /// Mirror `(x, y)` across this wall's infinite line.
    #[inline]
    pub fn reflect_xy(&self, x: f64, y: f64) -> (f64, f64) {
        let d = 2.0 * self.signed_dist(x, y);
        (x - d * self.normal[0], y - d * self.normal[1])
    }

    /// Convert to a 3D inward-facing [`RoomPlane`].
    #[inline]
    pub fn to_plane(&self) -> RoomPlane {
        let offset = -(self.normal[0] * self.x0 + self.normal[1] * self.y0);
        let kind = match self.side {
            SlopeWall::Left => RoomPlaneKind::Left,
            SlopeWall::Right => RoomPlaneKind::Right,
            SlopeWall::Front => RoomPlaneKind::Front,
            SlopeWall::Back => RoomPlaneKind::Back,
        };
        RoomPlane { normal: [self.normal[0], self.normal[1], 0.0], offset, kind }
    }
}

/// Which horizontal axis a symmetric gable (cathedral / pitched attic) ridge runs along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RidgeAxis {
    /// Ridge runs front-to-back along `y` (at `x = width / 2`); slopes drop to the left and right walls.
    #[default]
    FrontToBack,
    /// Ridge runs left-to-right along `x` (at `y = length / 2`); slopes drop to the front and back walls.
    LeftToRight,
}

impl RidgeAxis {
    pub const fn perpendicular(self) -> Self {
        match self {
            RidgeAxis::FrontToBack => RidgeAxis::LeftToRight,
            RidgeAxis::LeftToRight => RidgeAxis::FrontToBack,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            RidgeAxis::FrontToBack => 0,
            RidgeAxis::LeftToRight => 1,
        }
    }

    pub const fn from_index(i: usize) -> Self {
        match i {
            0 => RidgeAxis::FrontToBack,
            _ => RidgeAxis::LeftToRight,
        }
    }
}

/// Ceiling profile of the room above [`RoomDims::height`].
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Ceiling {
    /// Flat horizontal ceiling at `RoomDims::height`.
    #[default]
    Flat,
    /// Single-slope (mono-pitch / shed) ceiling from `RoomDims::height` at the low wall up to
    /// `high_height` at `high_wall`.
    Slanted { high_wall: SlopeWall, high_height: f64 },
    /// Symmetric gable (cathedral / pitched attic) ceiling from `RoomDims::height` at both eave
    /// walls up to `peak_height` along the centred ridge.
    Gable { ridge: RidgeAxis, peak_height: f64 },
    /// Four-sided gable (hipped attic) ceiling: slopes rise inward from all four outer walls
    /// (Front, Back, Left and Right) starting at `RoomDims::height` (knee wall / eave), reaching
    /// a flat horizontal ceiling at `flat_height` after `slope_run` metres inward from each wall.
    DoubleGable { flat_height: f64, slope_run: f64 },
}

/// Which room boundary a [`RoomPlane`] belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomPlaneKind {
    Left,
    Right,
    Front,
    Back,
    Floor,
    /// Ceiling facet (`0` for flat/slanted, `0..=1` for gable slopes, `0..=4` for double gable;
    /// with a bay, the bay's flat ceiling comes after the main room's).
    Ceiling(usize),
}

/// One inward-facing plane of the room enclosure: `dot(normal, p) + offset >= 0` on the inward side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomPlane {
    pub normal: [f64; 3],
    pub offset: f64,
    pub kind: RoomPlaneKind,
}

impl RoomPlane {
    /// Signed distance from `p` into the room (`>= 0` inside, `0` on the plane).
    #[inline]
    pub fn signed_dist(&self, p: [f64; 3]) -> f64 {
        self.normal[0] * p[0] + self.normal[1] * p[1] + self.normal[2] * p[2] + self.offset
    }

    /// Mirror reflection of point `p` across this plane.
    #[inline]
    pub fn reflect_point(&self, p: [f64; 3]) -> [f64; 3] {
        let d = 2.0 * self.signed_dist(p);
        [p[0] - d * self.normal[0], p[1] - d * self.normal[1], p[2] - d * self.normal[2]]
    }

    /// Mirror reflection of a direction vector `v` across this plane.
    #[inline]
    pub fn reflect_dir(&self, v: [f64; 3]) -> [f64; 3] {
        let d = 2.0 * (self.normal[0] * v[0] + self.normal[1] * v[1] + self.normal[2] * v[2]);
        [v[0] - d * self.normal[0], v[1] - d * self.normal[1], v[2] - d * self.normal[2]]
    }
}

/// Minimum wing width / depth kept when validating or normalizing an L- or U-shaped room, m.
pub const MIN_WING_M: f64 = 0.8;
/// Minimum cutout width / depth for an L- or U-shaped room, m.
pub const MIN_CUTOUT_M: f64 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomDims {
    /// Bounding-box width along x (left wall → right wall), m.
    pub width: f64,
    /// Bounding-box length along y (front wall → back wall), m.
    pub length: f64,
    /// Ceiling height when flat, or low-wall (eave / knee-wall) height when sloped / gable / attic, m.
    pub height: f64,
    /// Ceiling profile (defaults to flat when absent in saved files).
    #[serde(default)]
    pub ceiling: Ceiling,
    /// Floor-plan shape (defaults to rectangle when absent in saved files).
    #[serde(default)]
    pub footprint: Footprint,
    /// A bay window reaching out through one wall, inside the bounding box (none in older files).
    #[serde(default)]
    pub bay: Option<Bay>,
}

impl RoomDims {
    /// A rectangular room with a flat ceiling.
    pub const fn new(width: f64, length: f64, height: f64) -> Self {
        Self { width, length, height, ceiling: Ceiling::Flat, footprint: Footprint::Rectangle, bay: None }
    }

    /// A room with a single-slope ceiling from `low_height` up to `high_height` at `high_wall`.
    pub const fn slanted(width: f64, length: f64, low_height: f64, high_height: f64, high_wall: SlopeWall) -> Self {
        Self {
            width,
            length,
            height: low_height,
            ceiling: Ceiling::Slanted { high_wall, high_height },
            footprint: Footprint::Rectangle,
            bay: None,
        }
    }

    /// A room with a symmetric gable (cathedral) ceiling from `eave_height` up to `peak_height`.
    pub const fn gable(width: f64, length: f64, eave_height: f64, peak_height: f64, ridge: RidgeAxis) -> Self {
        Self {
            width,
            length,
            height: eave_height,
            ceiling: Ceiling::Gable { ridge, peak_height },
            footprint: Footprint::Rectangle,
            bay: None,
        }
    }

    /// A room with a four-sided gable (attic) ceiling rising from `eave_height` at all four walls
    /// to a flat centre roof at `flat_height` after `slope_run` metres horizontally from each wall.
    pub const fn double_gable(width: f64, length: f64, eave_height: f64, flat_height: f64, slope_run: f64) -> Self {
        Self {
            width,
            length,
            height: eave_height,
            ceiling: Ceiling::DoubleGable { flat_height, slope_run },
            footprint: Footprint::Rectangle,
            bay: None,
        }
    }

    /// Return a copy with a different [`Footprint`].
    pub const fn with_footprint(mut self, footprint: Footprint) -> Self {
        self.footprint = footprint;
        self
    }

    /// Return a copy with a different [`Bay`] (or none).
    pub const fn with_bay(mut self, bay: Option<Bay>) -> Self {
        self.bay = bay;
        self
    }

    /// Return a copy with a different [`Ceiling`].
    pub const fn with_ceiling(mut self, ceiling: Ceiling) -> Self {
        self.ceiling = ceiling;
        self
    }

    /// True if the floor footprint is a simple rectangle (no cutout, no bay).
    #[inline]
    pub fn is_rectangular(&self) -> bool {
        matches!(self.footprint, Footprint::Rectangle) && self.bay.is_none()
    }

    /// The main room, without the bay, inside the bounding box: `[x0, y0, x1, y1]` (the whole box
    /// when there is no bay). Any L or U cutout is inside it.
    pub fn main_box(&self) -> [f64; 4] {
        match self.bay_parts() {
            Some(p) => p.norm.main_box_raw(),
            None => self.main_box_raw(),
        }
    }

    /// [`Self::main_box`] of a room already normalized.
    fn main_box_raw(&self) -> [f64; 4] {
        let (w, l) = (self.width, self.length);
        match self.bay {
            None => [0.0, 0.0, w, l],
            Some(b) => match b.wall {
                SlopeWall::Front => [0.0, b.depth, w, l],
                SlopeWall::Back => [0.0, 0.0, w, l - b.depth],
                SlopeWall::Left => [b.depth, 0.0, w, l],
                SlopeWall::Right => [0.0, 0.0, w - b.depth, l],
            },
        }
    }

    /// The main room of a normalized room as a room of its own (its cutout in its own
    /// coordinates), and where its origin is in this room.
    fn main_room(&self) -> (RoomDims, [f64; 2]) {
        let [x0, y0, x1, y1] = self.main_box_raw();
        (RoomDims { width: x1 - x0, length: y1 - y0, bay: None, ..*self }, [x0, y0])
    }

    /// The bay's outline in this room, `[opening start, front start, front end, opening end]`
    /// along its wall (increasing `x` on the front and back walls, `y` on the side walls), or
    /// `None` without a bay. The opening is kept on the stretch of wall it was centred on,
    /// clear of any L or U cutout on the same side ([`Self::normalized`] fits the stored opening,
    /// front pane and offset to it, so they describe this outline).
    pub fn bay_outline(&self) -> Option<[[f64; 2]; 4]> {
        self.bay_parts()?.outline
    }

    /// [`Self::bay_outline`] of a room already normalized.
    fn bay_outline_normalized(&self) -> Option<[[f64; 2]; 4]> {
        let r = self;
        let b = r.fit_bay(r.bay?)?;
        let (lo, hi, m, e) = r.bay_wall_line(&b);
        let a0 = 0.5 * (lo + hi) + b.offset - 0.5 * b.opening;
        let a1 = a0 + b.opening;
        let f = b.front;
        let fc = 0.5 * (a0 + a1);
        Some([
            bay_xy(b.wall, a0, m),
            bay_xy(b.wall, fc - 0.5 * f, e),
            bay_xy(b.wall, fc + 0.5 * f, e),
            bay_xy(b.wall, a1, m),
        ])
    }

    /// The two parts of the bay's strip of the bounding box that are outside the room (beside
    /// the bay), as convex polygons; empty without a bay.
    pub fn bay_wings(&self) -> Vec<[[f64; 2]; 4]> {
        let Some(BayParts { norm: r, outline: Some(q), .. }) = self.bay_parts() else { return Vec::new() };
        let Some(b) = r.bay else { return Vec::new() };
        let ([_, m], [_, e]) = (bay_xy(b.wall, q[0][0], q[0][1]), bay_xy(b.wall, q[1][0], q[1][1]));
        let [end, _] = bay_xy(b.wall, r.width, r.length);
        let xy = |a: f64, p: f64| bay_xy(b.wall, a, p);
        // (The outline starts at least 5 cm along the wall, so each wing runs forward.)
        vec![[xy(0.0, m), q[0], q[1], xy(0.0, e)], [q[3], xy(end, m), xy(end, e), q[2]]]
            .into_iter()
            .filter(|w| signed_area2(w).abs() > 1e-9)
            .collect()
    }

    /// How the ceiling of a room with a bay is made up (`None` without a bay): over the main room
    /// ([`Self::main_box`]) it is the ceiling the main room has as a room of its own, and the bay
    /// has a flat ceiling at the lowest height of that ceiling along the opening.
    fn bay_split(&self) -> Option<BaySplit> {
        self.bay_parts().map(|p| p.split)
    }

    /// The normalized room, the bay's outline and how the ceiling splits, for a room with a bay
    /// (`None` without one). Ray tracing asks about the same room very many times, so each thread
    /// keeps these for the last room it was asked about instead of normalizing it every time.
    fn bay_parts(&self) -> Option<BayParts> {
        self.bay?;
        thread_local! {
            static LAST: Cell<Option<BayParts>> = const { Cell::new(None) };
        }
        LAST.with(|last| {
            // (A room already normalized has the same parts as the room it came from.)
            if let Some(p) = last.get().filter(|p| p.room == *self || p.norm == *self) {
                return Some(p);
            }
            let norm = self.normalized();
            let outline = norm.bay_outline_normalized();
            let (main, [ox, oy]) = norm.main_room();
            let cutout = main.cutout_rect().map(|[x0, y0, x1, y1]| [x0 + ox, y0 + oy, x1 + ox, y1 + oy]);
            let p = BayParts { room: *self, norm, outline, cutout, split: norm.bay_split_normalized()? };
            last.set(Some(p));
            Some(p)
        })
    }

    /// [`Self::bay_split`] of a room already normalized.
    fn bay_split_normalized(&self) -> Option<BaySplit> {
        let r = self;
        let b = r.bay?;
        let (main, origin) = r.main_room();
        let (lo, hi, m, _) = r.bay_wall_line(&b);
        let a0 = 0.5 * (lo + hi) + b.offset - 0.5 * b.opening;
        let a1 = a0 + b.opening;
        let mut s = BaySplit { main, origin, wall: b.wall, m, a0, a1, height: 0.0 };
        // The ceiling along a wall is concave, so its lowest point along the opening is at an end.
        let ([x0, y0], [x1, y1]) = (bay_xy(b.wall, a0, m), bay_xy(b.wall, a1, m));
        s.height = s.main_height_at(x0, y0).min(s.main_height_at(x1, y1));
        Some(s)
    }

    /// Area of the vertical face above a bay's opening, between the bay's flat ceiling and the
    /// main room's ceiling, m².
    fn bay_header_area(s: &BaySplit) -> f64 {
        let ([x0, y0], [x1, y1]) = (bay_xy(s.wall, s.a0, s.m), bay_xy(s.wall, s.a1, s.m));
        let [ox, oy] = s.origin;
        let seg = WallSegment {
            x0: x0 - ox,
            y0: y0 - oy,
            x1: x1 - ox,
            y1: y1 - oy,
            normal: [0.0, 0.0],
            side: s.wall,
            is_inner: true,
            bay: false,
        };
        (s.main.wall_segment_area(seg) - s.height * (s.a1 - s.a0)).max(0.0)
    }

    /// The vertical face above a bay's opening, from the bay's flat ceiling up to the main room's
    /// ceiling, facing into the main room, and the bay's ceiling height: a point `p` on the
    /// segment is on the face when `height <= p.z <= ceiling_height_at(p)`. `None` without a bay
    /// or when the main room's ceiling is at the bay's height all along the opening.
    pub fn bay_header(&self) -> Option<(WallSegment, f64)> {
        let s = self.bay_split()?;
        if Self::bay_header_area(&s) < 1e-9 {
            return None;
        }
        // Ends ordered so that the inward normal `(-dy, dx) / len` points into the main room.
        let (a, b) = match s.wall {
            SlopeWall::Front | SlopeWall::Right => (s.a0, s.a1),
            SlopeWall::Back | SlopeWall::Left => (s.a1, s.a0),
        };
        let ([x0, y0], [x1, y1]) = (bay_xy(s.wall, a, s.m), bay_xy(s.wall, b, s.m));
        let len = (x1 - x0).hypot(y1 - y0);
        let normal = [-(y1 - y0) / len, (x1 - x0) / len];
        Some((WallSegment { x0, y0, x1, y1, normal, side: s.wall, is_inner: true, bay: false }, s.height))
    }

    /// Whether the point `p`, on one of `planes` (this room's [`Self::ceiling_planes`]), is on the
    /// ceiling itself: over the floor and not above another part of the ceiling.
    pub fn on_ceiling(&self, planes: &[RoomPlane], p: [f64; 3]) -> bool {
        RoomShape::new(*self).on_ceiling(planes, p)
    }

    /// True if the ceiling is flat (either `Ceiling::Flat` or zero slope difference).
    pub fn is_flat(&self) -> bool {
        match self.ceiling {
            Ceiling::Flat => true,
            Ceiling::Slanted { high_height, .. } => (high_height - self.height).abs() < 1e-4,
            Ceiling::Gable { peak_height, .. } => (peak_height - self.height).abs() < 1e-4,
            Ceiling::DoubleGable { flat_height, slope_run } => {
                (flat_height - self.height).abs() < 1e-4 || slope_run <= 1e-4
            }
        }
    }

    /// Lowest ceiling height anywhere in the room, m.
    pub fn min_height(&self) -> f64 {
        match self.ceiling {
            Ceiling::Flat => self.height,
            Ceiling::Slanted { high_height, .. } => self.height.min(high_height),
            Ceiling::Gable { peak_height, .. } => self.height.min(peak_height),
            Ceiling::DoubleGable { flat_height, .. } => self.height.min(flat_height),
        }
    }

    /// Highest ceiling height anywhere in the room, m.
    pub fn max_height(&self) -> f64 {
        match self.ceiling {
            Ceiling::Flat => self.height,
            Ceiling::Slanted { high_height, .. } => self.height.max(high_height),
            Ceiling::Gable { peak_height, .. } => self.height.max(peak_height),
            Ceiling::DoubleGable { flat_height, .. } => self.height.max(flat_height),
        }
    }

    /// Volume-averaged ceiling height, m.
    pub fn mean_height(&self) -> f64 {
        let area = self.floor_area().max(1e-6);
        self.volume() / area
    }

    /// Return a copy with heights ordered (`low <= high`) and cutout/slope dimensions clamped
    /// into legal ranges for `(width, length)`.
    pub fn normalized(&self) -> Self {
        let mut r = *self;
        let w = r.width.max(1e-3);
        let l = r.length.max(1e-3);
        if let Some(b) = r.bay {
            let [along, perp] = bay_xy(b.wall, w, l);
            r.bay = Some(b.normalized(along, perp));
        }
        // A double gable's slopes start at the main room's walls (the whole box without a bay).
        let (cw, cl) = match r.bay {
            None => (w, l),
            Some(_) => {
                let [mx0, my0, mx1, my1] = r.main_box_raw();
                ((mx1 - mx0).max(1e-3), (my1 - my0).max(1e-3))
            }
        };
        match r.ceiling {
            Ceiling::Flat => {}
            Ceiling::Slanted { high_wall, high_height } if high_height < r.height => {
                r.ceiling = Ceiling::Slanted { high_wall: high_wall.opposite(), high_height: r.height };
                r.height = high_height;
            }
            Ceiling::Gable { ridge, peak_height } if peak_height < r.height => {
                r.ceiling = Ceiling::Gable { ridge, peak_height: r.height };
                r.height = peak_height;
            }
            Ceiling::DoubleGable { mut flat_height, mut slope_run } => {
                if flat_height < r.height {
                    std::mem::swap(&mut r.height, &mut flat_height);
                }
                let max_run = (0.5 * cw.min(cl)).max(0.1);
                let min_run = 0.10_f64.min(max_run);
                if !slope_run.is_finite() || slope_run <= 0.0 {
                    slope_run = (0.25 * cw.min(cl)).clamp(min_run, max_run);
                } else {
                    slope_run = slope_run.clamp(min_run, max_run);
                }
                r.ceiling = Ceiling::DoubleGable { flat_height, slope_run };
            }
            _ => {}
        }
        // An L or U cutout lives in the main room beside the bay.
        let [mx0, my0, mx1, my1] = r.main_box_raw();
        let (w, l) = ((mx1 - mx0).max(1e-3), (my1 - my0).max(1e-3));
        r.footprint = match r.footprint {
            Footprint::Rectangle => Footprint::Rectangle,
            Footprint::LShape { corner, cut_width, cut_length } => {
                let max_cw = (w - MIN_WING_M).max(0.1);
                let max_cl = (l - MIN_WING_M).max(0.1);
                let cw =
                    if cut_width.is_finite() { cut_width.clamp(MIN_CUTOUT_M.min(max_cw), max_cw) } else { 0.4 * w };
                let cl =
                    if cut_length.is_finite() { cut_length.clamp(MIN_CUTOUT_M.min(max_cl), max_cl) } else { 0.4 * l };
                Footprint::LShape { corner, cut_width: cw, cut_length: cl }
            }
            Footprint::UShape { side, notch_width, notch_depth, notch_offset } => {
                let (along, perp) = match side {
                    SlopeWall::Front | SlopeWall::Back => (w, l),
                    SlopeWall::Left | SlopeWall::Right => (l, w),
                };
                let max_nw = (along - 2.0 * MIN_WING_M).max(0.1);
                let max_nd = (perp - MIN_WING_M).max(0.1);
                let nw = if notch_width.is_finite() {
                    notch_width.clamp(MIN_CUTOUT_M.min(max_nw), max_nw)
                } else {
                    (0.36 * along).clamp(MIN_CUTOUT_M.min(max_nw), max_nw)
                };
                let nd = if notch_depth.is_finite() {
                    notch_depth.clamp(MIN_CUTOUT_M.min(max_nd), max_nd)
                } else {
                    (0.36 * perp).clamp(MIN_CUTOUT_M.min(max_nd), max_nd)
                };
                let max_off = (0.5 * (along - nw) - MIN_WING_M).max(0.0);
                let off = if notch_offset.is_finite() { notch_offset.clamp(-max_off, max_off) } else { 0.0 };
                Footprint::UShape { side, notch_width: nw, notch_depth: nd, notch_offset: off }
            }
        };
        if let Some(b) = r.bay {
            r.bay = Some(r.fit_bay(b).unwrap_or(b));
        }
        r
    }

    /// The bay's wall line in a room whose bay depth and footprint are already normalized:
    /// `(lo, hi, m, e)`: the main room's wall runs from `lo` to `hi` along the wall at `m` across
    /// it, and the bay's front pane is at `e` across it.
    fn bay_wall_line(&self, b: &Bay) -> (f64, f64, f64, f64) {
        let [mx0, my0, mx1, my1] = self.main_box_raw();
        match b.wall {
            SlopeWall::Front => (mx0, mx1, my0, 0.0),
            SlopeWall::Back => (mx0, mx1, my1, self.length),
            SlopeWall::Left => (my0, my1, mx0, 0.0),
            SlopeWall::Right => (my0, my1, mx1, self.width),
        }
    }

    /// `b` with its opening, front pane and offset fitted to the stretch of the main room's wall
    /// it sits on, in a room whose bay depth and footprint are already normalized: the stretch
    /// the opening overlaps most (an L or U cutout on that side splits the wall in two), at least
    /// [`BAY_END_GAP_M`] from its ends. `None` when no stretch is longer than
    /// [`MIN_BAY_STRETCH_M`].
    ///
    /// Fitting a bay that already fits returns it unchanged, so [`Self::normalized`] gives the
    /// same room when run again.
    fn fit_bay(&self, b: Bay) -> Option<Bay> {
        let (p0, p1) = self.bay_stretch_of(&b)?;
        let (lo, hi, _, _) = self.bay_wall_line(&b);
        let mid = 0.5 * (lo + hi);
        let c = mid + b.offset;
        let width = b.opening.min(p1 - p0 - 2.0 * BAY_END_GAP_M);
        let (first, last) = (p0 + BAY_END_GAP_M, (p1 - BAY_END_GAP_M - width).max(p0 + BAY_END_GAP_M));
        let a0 = c - 0.5 * width;
        // Kept as it is when it fits, so that fitting again changes nothing.
        let offset = if a0 >= first && a0 <= last { b.offset } else { a0.max(first).min(last) + 0.5 * width - mid };
        Some(Bay { offset, opening: width, front: b.front.min(width), ..b })
    }

    /// The stretch of the main room's wall that the bay sits on, `(start, end)` along its wall
    /// (as in [`Self::bay_outline`]), and the middle of the main room's whole wall there, which
    /// [`Bay::offset`] is measured from; `None` without a bay. [`Self::normalized`] keeps the
    /// opening on that stretch, at least [`BAY_END_GAP_M`] from each end.
    pub fn bay_stretch(&self) -> Option<((f64, f64), f64)> {
        let r = self.bay_parts()?.norm;
        let b = r.bay?;
        let (lo, hi, _, _) = r.bay_wall_line(&b);
        Some((r.bay_stretch_of(&b)?, 0.5 * (lo + hi)))
    }

    /// The stretch of the main room's wall that `b` sits on, in a room whose bay depth and
    /// footprint are already normalized ([`Self::fit_bay`]).
    fn bay_stretch_of(&self, b: &Bay) -> Option<(f64, f64)> {
        let (lo, hi, m, _) = self.bay_wall_line(b);
        // Stretches of the main room's wall on that line (a cutout on that side splits it).
        let mut parts = [(lo, hi), (0.0, -1.0)];
        let (main, [ox, oy]) = self.main_room();
        if let Some([cx0, cy0, cx1, cy1]) = main.cutout_rect().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy]) {
            let (touch, c0, c1) = match b.wall {
                SlopeWall::Front => ((cy0 - m).abs() < 1e-6, cx0, cx1),
                SlopeWall::Back => ((cy1 - m).abs() < 1e-6, cx0, cx1),
                SlopeWall::Left => ((cx0 - m).abs() < 1e-6, cy0, cy1),
                SlopeWall::Right => ((cx1 - m).abs() < 1e-6, cy0, cy1),
            };
            if touch {
                parts = [(lo, c0.max(lo)), (c1.min(hi), hi)];
            }
        }
        let mid = 0.5 * (lo + hi);
        let c = mid + b.offset;
        let (want0, want1) = (c - 0.5 * b.opening, c + 0.5 * b.opening);
        let overlap = |&(p0, p1): &(f64, f64)| (want1.min(p1) - want0.max(p0)).max(0.0);
        // On equal overlap, the stretch whose centre is nearer the bay's centre, then the one on
        // the side the offset points to (so a room turned round picks the same stretch).
        let key = |s: &(f64, f64)| {
            let d = (0.5 * (s.0 + s.1) - c).abs();
            (overlap(s), -d, (0.5 * (s.0 + s.1) - mid) * b.offset.signum())
        };
        parts.iter().copied().filter(|&(p0, p1)| p1 - p0 > MIN_BAY_STRETCH_M).max_by(|x, y| {
            let (kx, ky) = (key(x), key(y));
            kx.0.total_cmp(&ky.0).then(kx.1.total_cmp(&ky.1)).then(kx.2.total_cmp(&ky.2))
        })
    }

    /// Axis-aligned missing cutout rectangle `[x0, y0, x1, y1]` for L- and U-shaped rooms, or
    /// `None` for a rectangular room.
    pub fn cutout_rect(&self) -> Option<[f64; 4]> {
        if let Some(p) = self.bay_parts() {
            return p.cutout;
        }
        let r = self.normalized();
        let (w, l) = (r.width, r.length);
        match r.footprint {
            Footprint::Rectangle => None,
            Footprint::LShape { corner, cut_width: cw, cut_length: cl } => Some(match corner {
                CutoutCorner::FrontLeft => [0.0, 0.0, cw, cl],
                CutoutCorner::FrontRight => [w - cw, 0.0, w, cl],
                CutoutCorner::BackLeft => [0.0, l - cl, cw, l],
                CutoutCorner::BackRight => [w - cw, l - cl, w, l],
            }),
            Footprint::UShape { side, notch_width: nw, notch_depth: nd, notch_offset: off } => Some(match side {
                SlopeWall::Front => {
                    let cx = 0.5 * w + off;
                    [cx - 0.5 * nw, 0.0, cx + 0.5 * nw, nd]
                }
                SlopeWall::Back => {
                    let cx = 0.5 * w + off;
                    [cx - 0.5 * nw, l - nd, cx + 0.5 * nw, l]
                }
                SlopeWall::Left => {
                    let cy = 0.5 * l + off;
                    [0.0, cy - 0.5 * nw, nd, cy + 0.5 * nw]
                }
                SlopeWall::Right => {
                    let cy = 0.5 * l + off;
                    [w - nd, cy - 0.5 * nw, w, cy + 0.5 * nw]
                }
            }),
        }
    }

    /// Projected floor area of the room, m².
    pub fn floor_area(&self) -> f64 {
        if self.bay.is_some() {
            return 0.5 * signed_area2(&self.floor_polygon()).abs();
        }
        let full = self.width * self.length;
        match self.cutout_rect() {
            None => full,
            Some([x0, y0, x1, y1]) => (full - (x1 - x0).max(0.0) * (y1 - y0).max(0.0)).max(0.0),
        }
    }

    /// Disjoint decomposition of the floor plan into 1 (Rect), 2 (L), or 3 (U) axis-aligned
    /// rectangles `[x0, y0, x1, y1]`.
    pub fn floor_rects(&self) -> Vec<[f64; 4]> {
        let r = self.normalized();
        if r.bay.is_some() {
            return r.with_bay_core(r.main_room().0.floor_rects());
        }
        let (w, l) = (r.width, r.length);
        let Some([cx0, cy0, cx1, cy1]) = r.cutout_rect() else {
            return vec![[0.0, 0.0, w, l]];
        };
        match r.footprint {
            Footprint::Rectangle => vec![[0.0, 0.0, w, l]],
            Footprint::LShape { corner, .. } => match corner {
                CutoutCorner::FrontLeft => vec![[cx1, 0.0, w, cy1], [0.0, cy1, w, l]],
                CutoutCorner::FrontRight => vec![[0.0, 0.0, cx0, cy1], [0.0, cy1, w, l]],
                CutoutCorner::BackLeft => vec![[0.0, 0.0, w, cy0], [cx1, cy0, w, l]],
                CutoutCorner::BackRight => vec![[0.0, 0.0, w, cy0], [0.0, cy0, cx0, l]],
            },
            Footprint::UShape { side, .. } => match side {
                SlopeWall::Front => vec![[0.0, 0.0, cx0, cy1], [cx1, 0.0, w, cy1], [0.0, cy1, w, l]],
                SlopeWall::Back => vec![[0.0, 0.0, w, cy0], [0.0, cy0, cx0, l], [cx1, cy0, w, l]],
                SlopeWall::Left => vec![[0.0, 0.0, cx1, cy0], [0.0, cy1, cx1, l], [cx1, 0.0, w, l]],
                SlopeWall::Right => vec![[0.0, 0.0, cx0, l], [cx0, 0.0, w, cy0], [cx0, cy1, w, l]],
            },
        }
    }

    /// Maximal overlapping axis-aligned bars whose union equals the floor plan (1 for Rect,
    /// 2 for L, 3 for U). Any axis-aligned rectangle lying inside the room lies completely inside
    /// at least one maximal bar.
    ///
    /// With a bay these are the main room's bars and the rectangle in the bay in front of its
    /// front pane. They leave out the floor beside an angled bay's side panes, and a rectangle
    /// that crosses the bay's opening lies in none of them ([`Self::bay_bars`] has those).
    pub fn maximal_rects(&self) -> Vec<[f64; 4]> {
        let r = self.normalized();
        if r.bay.is_some() {
            return r.with_bay_core(r.main_room().0.maximal_rects());
        }
        let (w, l) = (r.width, r.length);
        let Some([cx0, cy0, cx1, cy1]) = r.cutout_rect() else {
            return vec![[0.0, 0.0, w, l]];
        };
        match r.footprint {
            Footprint::Rectangle => vec![[0.0, 0.0, w, l]],
            Footprint::LShape { corner, .. } => match corner {
                CutoutCorner::FrontLeft => vec![[cx1, 0.0, w, l], [0.0, cy1, w, l]],
                CutoutCorner::FrontRight => vec![[0.0, 0.0, cx0, l], [0.0, cy1, w, l]],
                CutoutCorner::BackLeft => vec![[0.0, 0.0, w, cy0], [cx1, 0.0, w, l]],
                CutoutCorner::BackRight => vec![[0.0, 0.0, w, cy0], [0.0, 0.0, cx0, l]],
            },
            Footprint::UShape { side, .. } => match side {
                SlopeWall::Front => vec![[0.0, cy1, w, l], [0.0, 0.0, cx0, l], [cx1, 0.0, w, l]],
                SlopeWall::Back => vec![[0.0, 0.0, w, cy0], [0.0, 0.0, cx0, l], [cx1, 0.0, w, l]],
                SlopeWall::Left => vec![[cx1, 0.0, w, l], [0.0, 0.0, w, cy0], [0.0, cy1, w, l]],
                SlopeWall::Right => vec![[0.0, 0.0, cx0, l], [0.0, 0.0, w, cy0], [0.0, cy1, w, l]],
            },
        }
    }

    /// The main room's rectangles `rects` (in its own coordinates) moved into this normalized
    /// room, plus the rectangle in the bay in front of its front pane.
    fn with_bay_core(&self, rects: Vec<[f64; 4]>) -> Vec<[f64; 4]> {
        let [ox, oy, ..] = self.main_box_raw();
        let mut out: Vec<[f64; 4]> = rects.into_iter().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy]).collect();
        if let Some(q) = self.bay_outline() {
            let (xs, ys) = ([q[1][0], q[2][0], q[0][0], q[3][0]], [q[1][1], q[2][1], q[0][1], q[3][1]]);
            // Front pane's span, from the opening's line to the front pane's.
            let core = match self.bay.map(|b| b.wall) {
                Some(SlopeWall::Front | SlopeWall::Back) => {
                    [xs[0].min(xs[1]), ys[0].min(ys[2]), xs[0].max(xs[1]), ys[0].max(ys[2])]
                }
                _ => [xs[0].min(xs[2]), ys[0].min(ys[1]), xs[0].max(xs[2]), ys[0].max(ys[1])],
            };
            if core[2] - core[0] > 1e-3 && core[3] - core[1] > 1e-3 {
                out.push(core);
            }
        }
        out
    }

    /// Rectangles that cross a bay's opening (empty without a bay): as wide as the front pane,
    /// from the front pane back into the main room as far as the main room's opposite wall. Where
    /// an L or U cutout is in the way, one stops at the cutout's near edge and the others run
    /// beside the cutout. An axis-aligned rectangle inside the room that reaches into the bay
    /// within the front pane's width lies inside one of them. (One that reaches into an angled
    /// bay beside its front pane lies in none.)
    fn bay_bars(&self) -> Vec<[f64; 4]> {
        let r = self.normalized();
        let (Some(b), Some(q)) = (r.bay, r.bay_outline()) else { return Vec::new() };
        // `[along, across]` the bay's wall.
        let ap = |x: f64, y: f64| bay_xy(b.wall, x, y);
        let ([_, m], [f0, e], [f1, _]) = (ap(q[0][0], q[0][1]), ap(q[1][0], q[1][1]), ap(q[2][0], q[2][1]));
        let [mx0, my0, mx1, my1] = r.main_box_raw();
        // The main room's wall opposite the bay.
        let far = match b.wall {
            SlopeWall::Front => my1,
            SlopeWall::Back => my0,
            SlopeWall::Left => mx1,
            SlopeWall::Right => mx0,
        };
        // Spans along the wall, and how far back each runs.
        let mut spans = vec![(f0, f1, far)];
        if let Some([cx0, cy0, cx1, cy1]) = r.cutout_rect() {
            let ([c0, p0], [c1, p1]) = (ap(cx0, cy0), ap(cx1, cy1));
            if c0 < f1 - 1e-6 && c1 > f0 + 1e-6 {
                let near = if (p0 - m).abs() < (p1 - m).abs() { p0 } else { p1 };
                spans = vec![(f0, f1, near), (f0, c0.min(f1), far), (c1.max(f0), f1, far)];
            }
        }
        spans
            .into_iter()
            .filter(|&(a0, a1, p)| a1 - a0 > 1e-3 && (p - e).abs() > 1e-3)
            .map(|(a0, a1, p)| {
                let ([x0, y0], [x1, y1]) = (bay_xy(b.wall, a0, p.min(e)), bay_xy(b.wall, a1, p.max(e)));
                [x0, y0, x1, y1]
            })
            .collect()
    }

    /// Largest single maximal rectangle in the floor plan (useful for default layout placement).
    pub fn main_rect(&self) -> [f64; 4] {
        self.maximal_rects()
            .into_iter()
            .max_by(|a, b| {
                let aa = (a[2] - a[0]) * (a[3] - a[1]);
                let bb = (b[2] - b[0]) * (b[3] - b[1]);
                aa.total_cmp(&bb)
            })
            .unwrap_or([0.0, 0.0, self.width, self.length])
    }

    /// Simple polygon vertices of the floor plan in clockwise screen order (`+x` right, `+y` down),
    /// so every directed edge `(p0 → p1)` has inward normal `(-(y1 - y0), (x1 - x0)) / len`.
    pub fn floor_polygon(&self) -> Vec<[f64; 2]> {
        let r = self.normalized();
        if let Some(b) = r.bay {
            let (main, [ox, oy]) = r.main_room();
            let mut poly: Vec<[f64; 2]> = main.floor_polygon().into_iter().map(|[x, y]| [x + ox, y + oy]).collect();
            let Some(q) = r.bay_outline() else { return poly };
            let along = |p: [f64; 2]| bay_xy(b.wall, p[0], p[1])[0];
            let perp = |p: [f64; 2]| bay_xy(b.wall, p[0], p[1])[1];
            let m = perp(q[0]);
            let n = poly.len();
            for i in 0..n {
                let (u, v) = (poly[i], poly[(i + 1) % n]);
                if (perp(u) - m).abs() > 1e-6 || (perp(v) - m).abs() > 1e-6 {
                    continue;
                }
                let (ua, va) = (along(u), along(v));
                if ua.min(va) > along(q[0]) + 1e-6 || ua.max(va) < along(q[3]) - 1e-6 {
                    continue;
                }
                let pts = if va > ua { q } else { [q[3], q[2], q[1], q[0]] };
                for (k, pt) in pts.into_iter().enumerate() {
                    poly.insert(i + 1 + k, pt);
                }
                break;
            }
            return poly;
        }
        let (w, l) = (r.width, r.length);
        let Some([cx0, cy0, cx1, cy1]) = r.cutout_rect() else {
            return vec![[0.0, 0.0], [w, 0.0], [w, l], [0.0, l]];
        };
        match r.footprint {
            Footprint::Rectangle => vec![[0.0, 0.0], [w, 0.0], [w, l], [0.0, l]],
            Footprint::LShape { corner, .. } => match corner {
                CutoutCorner::FrontLeft => vec![[cx1, 0.0], [w, 0.0], [w, l], [0.0, l], [0.0, cy1], [cx1, cy1]],
                CutoutCorner::FrontRight => vec![[0.0, 0.0], [cx0, 0.0], [cx0, cy1], [w, cy1], [w, l], [0.0, l]],
                CutoutCorner::BackLeft => vec![[0.0, 0.0], [w, 0.0], [w, l], [cx1, l], [cx1, cy0], [0.0, cy0]],
                CutoutCorner::BackRight => vec![[0.0, 0.0], [w, 0.0], [w, cy0], [cx0, cy0], [cx0, l], [0.0, l]],
            },
            Footprint::UShape { side, .. } => match side {
                SlopeWall::Front => {
                    vec![[0.0, 0.0], [cx0, 0.0], [cx0, cy1], [cx1, cy1], [cx1, 0.0], [w, 0.0], [w, l], [0.0, l]]
                }
                SlopeWall::Back => {
                    vec![[0.0, 0.0], [w, 0.0], [w, l], [cx1, l], [cx1, cy0], [cx0, cy0], [cx0, l], [0.0, l]]
                }
                SlopeWall::Left => {
                    vec![[0.0, 0.0], [w, 0.0], [w, l], [0.0, l], [0.0, cy1], [cx1, cy1], [cx1, cy0], [0.0, cy0]]
                }
                SlopeWall::Right => {
                    vec![[0.0, 0.0], [w, 0.0], [w, cy0], [cx0, cy0], [cx0, cy1], [w, cy1], [w, l], [0.0, l]]
                }
            },
        }
    }

    /// All bounded vertical wall segments (4 for Rectangle, 6 for L-shape, 8 for U-shape).
    pub fn wall_segments(&self) -> Vec<WallSegment> {
        let poly = self.floor_polygon();
        let (w, l) = (self.width, self.length);
        let main = self.bay.map(|_| self.main_box());
        let n = poly.len();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let [x0, y0] = poly[i];
            let [x1, y1] = poly[(i + 1) % n];
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len = dx.hypot(dy);
            if len < 1e-9 {
                continue;
            }
            let (nx, ny) = (-dy / len, dx / len);
            // The side it mostly faces (a bay's angled pane: the nearer of the two).
            let (side, is_inner) = if nx.abs() >= ny.abs() && nx > 0.0 {
                (SlopeWall::Left, x0.max(x1) > 1e-6)
            } else if nx.abs() >= ny.abs() {
                (SlopeWall::Right, (w - x0.min(x1)).abs() > 1e-6)
            } else if ny > 0.0 {
                (SlopeWall::Front, y0.max(y1) > 1e-6)
            } else {
                (SlopeWall::Back, (l - y0.min(y1)).abs() > 1e-6)
            };
            // A bay pane lies outside the main room.
            let bay = main.is_some_and(|[a, b, c, d]| {
                let (mx, my) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
                mx < a - 1e-6 || mx > c + 1e-6 || my < b - 1e-6 || my > d + 1e-6
            });
            out.push(WallSegment { x0, y0, x1, y1, normal: [nx, ny], side, is_inner, bay });
        }
        out
    }

    /// Whether `(x, y)` lies inside or on the boundary of the floor footprint.
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64) -> bool {
        let eps = 1e-9;
        if x < -eps || x > self.width + eps || y < -eps || y > self.length + eps {
            return false;
        }
        if let Some(p) = self.bay_parts() {
            return p.contains_in_box(x, y);
        }
        if let Some([cx0, cy0, cx1, cy1]) = self.cutout_rect() {
            if x > cx0 + eps && x < cx1 - eps && y > cy0 + eps && y < cy1 - eps {
                return false;
            }
        }
        true
    }

    /// Exact signed distance from `(x, y)` to the nearest wall in the floor plane, m
    /// (positive inside the room, negative outside or inside a cutout).
    pub fn signed_wall_distance_xy(&self, x: f64, y: f64) -> f64 {
        self.signed_wall_distance_xy_in(&self.wall_segments(), x, y)
    }

    /// [`Self::signed_wall_distance_xy`] given this room's [`Self::wall_segments`], for testing
    /// many points without working them out each time.
    pub fn signed_wall_distance_xy_in(&self, walls: &[WallSegment], x: f64, y: f64) -> f64 {
        let mut min_d = f64::INFINITY;
        for seg in walls {
            min_d = min_d.min(seg.dist_xy(x, y));
        }
        if self.contains_xy(x, y) {
            min_d
        } else {
            -min_d
        }
    }

    /// First vertical wall segment hit by the 2D ray `(ox, oy) + t · (dx, dy)` (`t > 1e-9`),
    /// returning `(t, segment)`.
    pub fn ray_hit_wall_2d(&self, ox: f64, oy: f64, dx: f64, dy: f64) -> Option<(f64, WallSegment)> {
        ray_hit_walls_2d(&self.wall_segments(), ox, oy, dx, dy)
    }

    /// True if the open 2D segment `(ax, ay) → (bx, by)` crosses outside the floor footprint
    /// (e.g. cuts across a re-entrant corner of an L- or U-shaped room).
    pub fn segment_blocked_2d(&self, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
        if let Some(p) = self.bay_parts() {
            // The bay's wings lie outside the main room, so a segment with both ends in it cannot
            // pass through them (and this skips building them for most segments).
            let [mx0, my0, mx1, my1] = p.norm.main_box_raw();
            let in_main = |x: f64, y: f64| x >= mx0 && x <= mx1 && y >= my0 && y <= my1;
            if !(in_main(ax, ay) && in_main(bx, by))
                && self.bay_wings().iter().any(|wing| segment_crosses_convex([ax, ay], [bx, by], wing))
            {
                return true;
            }
        }
        segment_crosses_open_box(self.cutout_rect(), ax, ay, bx, by)
    }

    /// What [`Self::segment_blocked_2d`] tests segments against, worked out once for testing many.
    pub fn floor_blockers(&self) -> FloorBlockers {
        let main = self.bay.map(|_| self.main_box());
        let wings = if self.bay.is_some() { self.bay_wings() } else { Vec::new() };
        FloorBlockers { main, wings, cutout: self.cutout_rect() }
    }

    /// Re-entrant (270°) inner corner vertices of an L- or U-shaped footprint (1 for L, 2 for U).
    pub fn inner_corners(&self) -> Vec<[f64; 2]> {
        if self.bay.is_some() {
            // Reflex vertices of the outline (counter-clockwise with `y` up: a right turn).
            let poly = self.floor_polygon();
            let n = poly.len();
            return (0..n)
                .filter(|&i| {
                    let [px, py] = poly[(i + n - 1) % n];
                    let [x, y] = poly[i];
                    let [nx, ny] = poly[(i + 1) % n];
                    (x - px) * (ny - y) - (y - py) * (nx - x) < -1e-9
                })
                .map(|i| poly[i])
                .collect();
        }
        let Some([cx0, cy0, cx1, cy1]) = self.cutout_rect() else {
            return Vec::new();
        };
        let (w, l) = (self.width, self.length);
        let eps = 1e-6;
        let mut out = Vec::new();
        for [x, y] in [[cx0, cy0], [cx1, cy0], [cx1, cy1], [cx0, cy1]] {
            if x > eps && x < w - eps && y > eps && y < l - eps {
                out.push([x, y]);
            }
        }
        out
    }

    /// Exact flat centre deck rectangle `[x0, y0, x1, y1]` for a [`Ceiling::DoubleGable`] room,
    /// or `None` for other ceiling types (or when slopes meet at a ridge/apex).
    pub fn flat_deck_rect(&self) -> Option<[f64; 4]> {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            return s.main.flat_deck_rect().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy]);
        }
        let r = self.normalized();
        let Ceiling::DoubleGable { slope_run, .. } = r.ceiling else {
            return None;
        };
        let x0 = slope_run;
        let x1 = r.width - slope_run;
        let y0 = slope_run;
        let y1 = r.length - slope_run;
        if x1 > x0 + 1e-4 && y1 > y0 + 1e-4 {
            Some([x0, y0, x1, y1])
        } else {
            None
        }
    }

    /// Exact ceiling height above the floor at `(x, y)`, m. With a bay, the main room's ceiling
    /// is the one it has without the bay (worked out over [`Self::main_box`]) and the bay's
    /// ceiling is flat (see [`Self::bay_header`]).
    pub fn ceiling_height_at(&self, x: f64, y: f64) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.height_at(x, y);
        }
        let w = self.width.max(1e-6);
        let l = self.length.max(1e-6);
        match self.ceiling {
            Ceiling::Flat => self.height,
            Ceiling::Slanted { high_wall, high_height } => {
                let t = match high_wall {
                    SlopeWall::Back => (y / l).clamp(0.0, 1.0),
                    SlopeWall::Front => (1.0 - y / l).clamp(0.0, 1.0),
                    SlopeWall::Right => (x / w).clamp(0.0, 1.0),
                    SlopeWall::Left => (1.0 - x / w).clamp(0.0, 1.0),
                };
                self.height + (high_height - self.height) * t
            }
            Ceiling::Gable { ridge, peak_height } => {
                let u = match ridge {
                    RidgeAxis::FrontToBack => (x / w).clamp(0.0, 1.0),
                    RidgeAxis::LeftToRight => (y / l).clamp(0.0, 1.0),
                };
                let t = 1.0 - (2.0 * u - 1.0).abs();
                self.height + (peak_height - self.height) * t
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let r = slope_run.max(1e-6);
                let dx = x.clamp(0.0, w).min((w - x).clamp(0.0, w));
                let dy = y.clamp(0.0, l).min((l - y).clamp(0.0, l));
                let t = (dx.min(dy) / r).clamp(0.0, 1.0);
                self.height + (flat_height - self.height) * t
            }
        }
    }

    /// Exact weak gradient `(∂h/∂x, ∂h/∂y)` of the ceiling height at `(x, y)`.
    pub(crate) fn ceiling_gradient_at(&self, x: f64, y: f64) -> (f64, f64) {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            return if s.in_bay(x, y) { (0.0, 0.0) } else { s.main.ceiling_gradient_at(x - ox, y - oy) };
        }
        let r = self.normalized();
        let w = r.width.max(1e-6);
        let l = r.length.max(1e-6);
        match r.ceiling {
            Ceiling::Flat => (0.0, 0.0),
            Ceiling::Slanted { high_wall, high_height } => {
                let dh = high_height - r.height;
                match high_wall {
                    SlopeWall::Back => (0.0, dh / l),
                    SlopeWall::Front => (0.0, -dh / l),
                    SlopeWall::Right => (dh / w, 0.0),
                    SlopeWall::Left => (-dh / w, 0.0),
                }
            }
            Ceiling::Gable { ridge, peak_height } => {
                let dh = peak_height - r.height;
                match ridge {
                    RidgeAxis::FrontToBack => {
                        let s = dh / (0.5 * w);
                        if x <= 0.5 * w {
                            (s, 0.0)
                        } else {
                            (-s, 0.0)
                        }
                    }
                    RidgeAxis::LeftToRight => {
                        let s = dh / (0.5 * l);
                        if y <= 0.5 * l {
                            (0.0, s)
                        } else {
                            (0.0, -s)
                        }
                    }
                }
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let run = slope_run.max(1e-6);
                let s = (flat_height - r.height) / run;
                let dx = x.min(w - x);
                let dy = y.min(l - y);
                let d = dx.min(dy);
                if d >= run {
                    (0.0, 0.0)
                } else if dx <= dy {
                    (if x <= 0.5 * w { s } else { -s }, 0.0)
                } else {
                    (0.0, if y <= 0.5 * l { s } else { -s })
                }
            }
        }
    }

    /// Lowest ceiling height anywhere over the axis-aligned rectangle `[x0, x1] × [y0, y1]`, m.
    ///
    /// Because all supported ceilings are concave piecewise-linear functions of `(x, y)`, the
    /// minimum over a rectangle is always attained at one of its four corners. With a bay, that
    /// holds for the part over the main room, and a rectangle reaching into the bay also has the
    /// bay's flat ceiling over it.
    pub fn min_ceiling_over_rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        if let Some(s) = self.bay_split() {
            // The part over the main room, then the bay's flat ceiling if the rectangle reaches it.
            let [ox, oy] = s.origin;
            let (mw, ml) = (s.main.width, s.main.length);
            let (ax0, ay0, ax1, ay1) = ((x0 - ox).max(0.0), (y0 - oy).max(0.0), (x1 - ox).min(mw), (y1 - oy).min(ml));
            let mut h =
                if ax0 <= ax1 && ay0 <= ay1 { s.main.min_ceiling_over_rect(ax0, ay0, ax1, ay1) } else { f64::INFINITY };
            if s.rect_reaches_bay(x0, y0, x1, y1) || !h.is_finite() {
                h = h.min(s.height);
            }
            return h;
        }
        self.ceiling_height_at(x0, y0)
            .min(self.ceiling_height_at(x1, y0))
            .min(self.ceiling_height_at(x0, y1))
            .min(self.ceiling_height_at(x1, y1))
    }

    /// Perpendicular distance from `p` to the nearest ceiling plane, m (`0` if on or above it).
    ///
    /// With a bay: in the bay, the height of its flat ceiling above `p`; over the main room, the
    /// distance to the main room's ceiling planes (the face above the opening is not counted).
    pub fn ceiling_clearance(&self, p: Point3) -> f64 {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            return if s.in_bay(p.x, p.y) {
                (s.height - p.z).max(0.0)
            } else {
                s.main.ceiling_clearance(Point3 { x: p.x - ox, y: p.y - oy, z: p.z })
            };
        }
        let q = [p.x, p.y, p.z];
        self.ceiling_planes().into_iter().map(|pl| pl.signed_dist(q)).fold(f64::INFINITY, f64::min).max(0.0)
    }

    /// Whether a point at `(x, y, z)` fits under the ceiling with at least `margin` vertical clearance.
    pub fn fits_under_ceiling(&self, x: f64, y: f64, z: f64, margin: f64) -> bool {
        z <= self.ceiling_height_at(x, y) - margin
    }

    /// Inward-facing ceiling plane(s) (1 for flat/slanted, 2 for gable, 5 for double gable).
    ///
    /// With a bay: the main room's planes, then the bay's flat ceiling unless one of those is
    /// already that plane (a flat ceiling). Each runs on past its own part of the room;
    /// [`Self::on_ceiling`] tells whether a point on one is on the ceiling.
    pub fn ceiling_planes(&self) -> Vec<RoomPlane> {
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            let mut planes: Vec<RoomPlane> = s
                .main
                .ceiling_planes()
                .into_iter()
                .map(|p| RoomPlane { offset: p.offset - p.normal[0] * ox - p.normal[1] * oy, ..p })
                .collect();
            // (The same plane twice would reflect sound off it twice.)
            let level = |p: &RoomPlane| p.normal == [0.0, 0.0, -1.0] && (p.offset - s.height).abs() < 1e-12;
            if !planes.iter().any(level) {
                let kind = RoomPlaneKind::Ceiling(planes.len());
                planes.push(RoomPlane { normal: [0.0, 0.0, -1.0], offset: s.height, kind });
            }
            return planes;
        }
        let r = self.normalized();
        let w = r.width.max(1e-6);
        let l = r.length.max(1e-6);
        match r.ceiling {
            Ceiling::Flat => {
                vec![RoomPlane { normal: [0.0, 0.0, -1.0], offset: r.height, kind: RoomPlaneKind::Ceiling(0) }]
            }
            Ceiling::Slanted { high_wall, high_height } => {
                let dh = high_height - r.height;
                let (nx, ny, off) = match high_wall {
                    SlopeWall::Back => {
                        let s = dh / l;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (0.0, s * inv, r.height * inv)
                    }
                    SlopeWall::Front => {
                        let s = dh / l;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (0.0, -s * inv, high_height * inv)
                    }
                    SlopeWall::Right => {
                        let s = dh / w;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (s * inv, 0.0, r.height * inv)
                    }
                    SlopeWall::Left => {
                        let s = dh / w;
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        (-s * inv, 0.0, high_height * inv)
                    }
                };
                let nz = -(1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                vec![RoomPlane { normal: [nx, ny, nz], offset: off, kind: RoomPlaneKind::Ceiling(0) }]
            }
            Ceiling::Gable { ridge, peak_height } => {
                let dh = peak_height - r.height;
                match ridge {
                    RidgeAxis::FrontToBack => {
                        let s = dh / (0.5 * w);
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        vec![
                            RoomPlane {
                                normal: [s * inv, 0.0, -inv],
                                offset: r.height * inv,
                                kind: RoomPlaneKind::Ceiling(0),
                            },
                            RoomPlane {
                                normal: [-s * inv, 0.0, -inv],
                                offset: (r.height + s * w) * inv,
                                kind: RoomPlaneKind::Ceiling(1),
                            },
                        ]
                    }
                    RidgeAxis::LeftToRight => {
                        let s = dh / (0.5 * l);
                        let inv = 1.0 / (1.0 + s * s).sqrt();
                        vec![
                            RoomPlane {
                                normal: [0.0, s * inv, -inv],
                                offset: r.height * inv,
                                kind: RoomPlaneKind::Ceiling(0),
                            },
                            RoomPlane {
                                normal: [0.0, -s * inv, -inv],
                                offset: (r.height + s * l) * inv,
                                kind: RoomPlaneKind::Ceiling(1),
                            },
                        ]
                    }
                }
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let run = slope_run.max(1e-6);
                let s = (flat_height - r.height) / run;
                let inv = 1.0 / (1.0 + s * s).sqrt();
                let mut planes = vec![
                    RoomPlane { normal: [s * inv, 0.0, -inv], offset: r.height * inv, kind: RoomPlaneKind::Ceiling(1) },
                    RoomPlane {
                        normal: [-s * inv, 0.0, -inv],
                        offset: (r.height + s * w) * inv,
                        kind: RoomPlaneKind::Ceiling(2),
                    },
                    RoomPlane { normal: [0.0, s * inv, -inv], offset: r.height * inv, kind: RoomPlaneKind::Ceiling(3) },
                    RoomPlane {
                        normal: [0.0, -s * inv, -inv],
                        offset: (r.height + s * l) * inv,
                        kind: RoomPlaneKind::Ceiling(4),
                    },
                ];
                if r.flat_deck_rect().is_some() {
                    planes.insert(
                        0,
                        RoomPlane { normal: [0.0, 0.0, -1.0], offset: flat_height, kind: RoomPlaneKind::Ceiling(0) },
                    );
                }
                planes
            }
        }
    }

    /// All inward-facing boundary planes of the room (walls + floor + ceiling planes).
    pub fn all_planes(&self) -> Vec<RoomPlane> {
        let mut out: Vec<RoomPlane> = self.wall_segments().into_iter().map(|s| s.to_plane()).collect();
        out.push(RoomPlane { normal: [0.0, 0.0, 1.0], offset: 0.0, kind: RoomPlaneKind::Floor });
        out.extend(self.ceiling_planes());
        out
    }

    /// Integrate `(volume, ceiling_surface_area)` over an axis-aligned rectangle `[x0, y0, x1, y1]`
    /// to high accuracy, respecting all ceiling crease lines.
    fn integrate_ceiling_over_rect(&self, rect: [f64; 4]) -> (f64, f64) {
        let r = self.normalized();
        let [x0, y0, x1, y1] = rect;
        if x1 <= x0 + 1e-12 || y1 <= y0 + 1e-12 {
            return (0.0, 0.0);
        }
        let area = (x1 - x0) * (y1 - y0);
        match r.ceiling {
            Ceiling::Flat => (area * r.height, area),
            Ceiling::Slanted { .. } => {
                let h_mid = r.ceiling_height_at(0.5 * (x0 + x1), 0.5 * (y0 + y1));
                let (hx, hy) = r.ceiling_gradient_at(0.5 * (x0 + x1), 0.5 * (y0 + y1));
                (area * h_mid, area * (1.0 + hx * hx + hy * hy).sqrt())
            }
            Ceiling::Gable { ridge, .. } => {
                // Split along the centre ridge if it crosses this rectangle.
                let mut vol = 0.0;
                let mut surf = 0.0;
                let pieces: Vec<[f64; 4]> = match ridge {
                    RidgeAxis::FrontToBack => {
                        let xm = 0.5 * r.width;
                        if x0 < xm && xm < x1 {
                            vec![[x0, y0, xm, y1], [xm, y0, x1, y1]]
                        } else {
                            vec![rect]
                        }
                    }
                    RidgeAxis::LeftToRight => {
                        let ym = 0.5 * r.length;
                        if y0 < ym && ym < y1 {
                            vec![[x0, y0, x1, ym], [x0, ym, x1, y1]]
                        } else {
                            vec![rect]
                        }
                    }
                };
                for [ax, ay, bx, by] in pieces {
                    let a = (bx - ax) * (by - ay);
                    let mx = 0.5 * (ax + bx);
                    let my = 0.5 * (ay + by);
                    let h_mid = r.ceiling_height_at(mx, my);
                    let (hx, hy) = r.ceiling_gradient_at(mx, my);
                    vol += a * h_mid;
                    surf += a * (1.0 + hx * hx + hy * hy).sqrt();
                }
                (vol, surf)
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                // Exact closed form when rect is the full box; composite split + Gauss for sub-rects.
                if x0.abs() < 1e-9 && y0.abs() < 1e-9 && (x1 - r.width).abs() < 1e-9 && (y1 - r.length).abs() < 1e-9 {
                    let (w, l) = (r.width, r.length);
                    let reff = slope_run.min(0.5 * w.min(l));
                    let dh = flat_height - r.height;
                    let s = if slope_run > 1e-6 { dh / slope_run } else { 0.0 };
                    let h_top = r.height + s * reff;
                    let vol =
                        w * l * r.height + (h_top - r.height) * (w * l - reff * (w + l) + (4.0 / 3.0) * reff * reff);
                    let flat_a = (w - 2.0 * reff).max(0.0) * (l - 2.0 * reff).max(0.0);
                    let sloped_proj = (w * l - flat_a).max(0.0);
                    let surf = flat_a + sloped_proj * (1.0 + s * s).sqrt();
                    return (vol, surf);
                }
                // General sub-rectangle (for L/U cutouts): split along axis-aligned seams
                // (`slope_run`, mid-lines, `dim - slope_run`) so each sub-cell sits inside a
                // single quadrant and on one side of `slope_run`, then integrate exactly in closed
                // form (handling the 45° hip crease `min(u, v)` analytically via its antiderivative).
                let reff = slope_run.min(0.5 * r.width.min(r.length));
                let dh = flat_height - r.height;
                let s = if slope_run > 1e-6 { dh / slope_run } else { 0.0 };
                let sec = (1.0 + s * s).sqrt();
                let mut xs = vec![x0, x1];
                let mut ys = vec![y0, y1];
                for cx in [reff, 0.5 * r.width, r.width - reff] {
                    if cx > x0 + 1e-9 && cx < x1 - 1e-9 {
                        xs.push(cx);
                    }
                }
                for cy in [reff, 0.5 * r.length, r.length - reff] {
                    if cy > y0 + 1e-9 && cy < y1 - 1e-9 {
                        ys.push(cy);
                    }
                }
                xs.sort_by(f64::total_cmp);
                ys.sort_by(f64::total_cmp);
                // Exact antiderivative F(u, v) = ∫₀ᵘ ∫₀ᵛ min(a, b) db da = m²(3M − m)/6.
                let f_min = |u: f64, v: f64| -> f64 {
                    let m = u.min(v);
                    let big = u.max(v);
                    m * m * (3.0 * big - m) / 6.0
                };
                let mut vol = 0.0;
                let mut surf = 0.0;
                for wx in xs.windows(2) {
                    let dx = wx[1] - wx[0];
                    if dx < 1e-12 {
                        continue;
                    }
                    let mid_x = 0.5 * (wx[0] + wx[1]);
                    let (u0, u1) =
                        if mid_x <= 0.5 * r.width { (wx[0], wx[1]) } else { (r.width - wx[1], r.width - wx[0]) };
                    for wy in ys.windows(2) {
                        let dy = wy[1] - wy[0];
                        if dy < 1e-12 {
                            continue;
                        }
                        let mid_y = 0.5 * (wy[0] + wy[1]);
                        let (v0, v1) =
                            if mid_y <= 0.5 * r.length { (wy[0], wy[1]) } else { (r.length - wy[1], r.length - wy[0]) };
                        let cell_a = dx * dy;
                        let in_u = u1 <= reff + 1e-9;
                        let in_v = v1 <= reff + 1e-9;
                        if !in_u && !in_v {
                            // Central flat deck: h = r.height + s * reff.
                            vol += cell_a * (r.height + s * reff);
                            surf += cell_a;
                        } else if in_u && !in_v {
                            // Pure x-slope strip: h = r.height + s * u.
                            vol += cell_a * (r.height + s * 0.5 * (u0 + u1));
                            surf += cell_a * sec;
                        } else if !in_u && in_v {
                            // Pure y-slope strip: h = r.height + s * v.
                            vol += cell_a * (r.height + s * 0.5 * (v0 + v1));
                            surf += cell_a * sec;
                        } else {
                            // Corner hip region: h = r.height + s * min(u, v).
                            let int_min = f_min(u1, v1) - f_min(u0, v1) - f_min(u1, v0) + f_min(u0, v0);
                            vol += cell_a * r.height + s * int_min;
                            surf += cell_a * sec;
                        }
                    }
                }
                (vol, surf)
            }
        }
    }

    /// Area of the ceiling (sloped surface area, not projected floor area), m². With a bay it
    /// includes the bay's flat ceiling and the vertical face above its opening.
    pub fn ceiling_area(&self) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.main.ceiling_area() + self.bay_floor_area() + Self::bay_header_area(&s);
        }
        let r = self.normalized();
        let (_, full_surf) = r.integrate_ceiling_over_rect([0.0, 0.0, r.width, r.length]);
        match r.cutout_rect() {
            None => full_surf.max(0.0),
            Some(cut) => (full_surf - r.integrate_ceiling_over_rect(cut).1).max(0.0),
        }
    }

    /// Floor area of the bay alone (outside the main room), m².
    fn bay_floor_area(&self) -> f64 {
        self.bay_outline().map_or(0.0, |q| 0.5 * signed_area2(&q).abs())
    }

    /// Exact area of one vertical wall segment under the room's ceiling, m².
    pub fn wall_segment_area(&self, seg: WallSegment) -> f64 {
        if let Some(s) = self.bay_split() {
            // A bay pane stands under the bay's flat ceiling; any other wall is the main room's.
            if seg.bay {
                return seg.len() * s.height;
            }
            let [ox, oy] = s.origin;
            let main_seg = WallSegment { x0: seg.x0 - ox, y0: seg.y0 - oy, x1: seg.x1 - ox, y1: seg.y1 - oy, ..seg };
            return s.main.wall_segment_area(main_seg);
        }
        let r = self.normalized();
        let len = seg.len();
        if len < 1e-9 {
            return 0.0;
        }
        // Collect parameter breakpoints t ∈ [0, 1] where ceiling creases intersect this segment.
        let mut ts = vec![0.0_f64, 1.0_f64];
        let mut push_t = |t: f64| {
            if t > 1e-6 && t < 1.0 - 1e-6 {
                ts.push(t);
            }
        };
        let (dx, dy) = (seg.x1 - seg.x0, seg.y1 - seg.y0);
        match r.ceiling {
            Ceiling::Flat | Ceiling::Slanted { .. } => {}
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack if dx.abs() > 1e-9 => push_t((0.5 * r.width - seg.x0) / dx),
                RidgeAxis::LeftToRight if dy.abs() > 1e-9 => push_t((0.5 * r.length - seg.y0) / dy),
                _ => {}
            },
            Ceiling::DoubleGable { slope_run, .. } if dx.abs() > 1e-9 && dy.abs() > 1e-9 => {
                // A segment at an angle to the walls: where it crosses each crease line.
                let (w, l) = (r.width, r.length);
                for cx in [slope_run, 0.5 * w, w - slope_run] {
                    push_t((cx - seg.x0) / dx);
                }
                for cy in [slope_run, 0.5 * l, l - slope_run] {
                    push_t((cy - seg.y0) / dy);
                }
                // The hip creases x = y, w - x = y, x = l - y and w - x = l - y.
                if (dx - dy).abs() > 1e-12 {
                    push_t((seg.y0 - seg.x0) / (dx - dy));
                    push_t((w - l - seg.x0 + seg.y0) / (dx - dy));
                }
                if (dx + dy).abs() > 1e-12 {
                    push_t((w - seg.x0 - seg.y0) / (dx + dy));
                    push_t((l - seg.x0 - seg.y0) / (dx + dy));
                }
            }
            Ceiling::DoubleGable { slope_run, .. } => {
                if dx.abs() > 1e-9 {
                    for cx in [
                        slope_run,
                        0.5 * r.width,
                        r.width - slope_run,
                        seg.y0,
                        r.length - seg.y0,
                        r.width - seg.y0,
                        r.width - (r.length - seg.y0),
                    ] {
                        push_t((cx - seg.x0) / dx);
                    }
                }
                if dy.abs() > 1e-9 {
                    for cy in [
                        slope_run,
                        0.5 * r.length,
                        r.length - slope_run,
                        seg.x0,
                        r.width - seg.x0,
                        r.length - seg.x0,
                        r.length - (r.width - seg.x0),
                    ] {
                        push_t((cy - seg.y0) / dy);
                    }
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        let mut area = 0.0;
        for w in ts.windows(2) {
            let dt = w[1] - w[0];
            if dt < 1e-9 {
                continue;
            }
            let h0 = r.ceiling_height_at(seg.x0 + w[0] * dx, seg.y0 + w[0] * dy);
            let h1 = r.ceiling_height_at(seg.x0 + w[1] * dx, seg.y0 + w[1] * dy);
            area += 0.5 * (h0 + h1) * dt * len;
        }
        area
    }

    /// Total area of all vertical walls, m².
    pub fn wall_area_total(&self) -> f64 {
        self.wall_segments().into_iter().map(|s| self.wall_segment_area(s)).sum()
    }

    pub fn volume(&self) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.main.volume() + s.height * self.bay_floor_area();
        }
        let r = self.normalized();
        let (full_vol, _) = r.integrate_ceiling_over_rect([0.0, 0.0, r.width, r.length]);
        match r.cutout_rect() {
            None => full_vol.max(0.0),
            Some(cut) => (full_vol - r.integrate_ceiling_over_rect(cut).0).max(0.0),
        }
    }

    pub fn surface(&self) -> f64 {
        self.floor_area() + self.ceiling_area() + self.wall_area_total()
    }

    /// `p` moved inside the room, at least `margin` from every wall (including L/U inner walls),
    /// the floor and the ceiling.
    pub fn clamp(&self, p: Point3, margin: f64) -> Point3 {
        let c = |v: f64, lo: f64, hi: f64| {
            if lo <= hi {
                v.clamp(lo, hi)
            } else {
                0.5 * (lo + hi)
            }
        };
        let (x, y) = if self.is_rectangular() {
            (
                c(p.x, margin.min(self.width * 0.5), (self.width - margin).max(self.width * 0.5)),
                c(p.y, margin.min(self.length * 0.5), (self.length - margin).max(self.length * 0.5)),
            )
        } else if self.signed_wall_distance_xy(p.x, p.y) >= margin - 1e-9 {
            (p.x, p.y)
        } else {
            // Project onto the eroded maximal bars and pick the nearest valid interior point.
            let mut best = (p.x.clamp(0.0, self.width), p.y.clamp(0.0, self.length));
            let mut best_d2 = f64::INFINITY;
            for [x0, y0, x1, y1] in self.maximal_rects() {
                let mx = margin.min(0.5 * (x1 - x0));
                let my = margin.min(0.5 * (y1 - y0));
                let cx = c(p.x, x0 + mx, x1 - mx);
                let cy = c(p.y, y0 + my, y1 - my);
                let d2 = (cx - p.x).powi(2) + (cy - p.y).powi(2);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best = (cx, cy);
                }
            }
            best
        };
        let h = self.ceiling_height_at(x, y);
        let mz = margin.min(h * 0.5);
        let z = c(p.z, mz, (h - mz).max(mz));
        Point3 { x, y, z }
    }

    /// Clamp an axis-aligned rectangle `(x, y, w, d)` completely inside the floor plan (shrinking
    /// only if it does not fit inside any maximal wing), keeping the smallest move from `(x, y)`.
    /// It can lie across a bay's opening where it is no wider than the bay's front pane
    /// ([`Self::bay_bars`]).
    pub fn clamp_rect(&self, x: f64, y: f64, w: f64, d: f64) -> (f64, f64, f64, f64) {
        let w_in = if w.is_finite() { w.max(0.1) } else { 0.5 };
        let d_in = if d.is_finite() { d.max(0.1) } else { 0.5 };
        let x_in = if x.is_finite() { x } else { 0.0 };
        let y_in = if y.is_finite() { y } else { 0.0 };
        if self.is_rectangular() {
            let cw = w_in.min(self.width);
            let cd = d_in.min(self.length);
            return (x_in.clamp(0.0, self.width - cw), y_in.clamp(0.0, self.length - cd), cw, cd);
        }
        let mut best: Option<(f64, f64, f64, f64, f64, f64)> = None; // (shrink_loss, dist2, cx, cy, cw, cd)
        for [rx0, ry0, rx1, ry1] in self.maximal_rects().into_iter().chain(self.bay_bars()) {
            let rw = (rx1 - rx0).max(0.1);
            let rd = (ry1 - ry0).max(0.1);
            let cw = w_in.min(rw);
            let cd = d_in.min(rd);
            // (`rx1 - cw` can round to just below `rx0` when the object fills the bar.)
            let cx = x_in.clamp(rx0, (rx1 - cw).max(rx0));
            let cy = y_in.clamp(ry0, (ry1 - cd).max(ry0));

            let shrink = (w_in - cw) + (d_in - cd);
            let d2 = (cx - x_in).powi(2) + (cy - y_in).powi(2);
            let better =
                best.is_none_or(|(bs, bd2, ..)| shrink < bs - 1e-6 || ((shrink - bs).abs() <= 1e-6 && d2 < bd2));
            if better {
                best = Some((shrink, d2, cx, cy, cw, cd));
            }
        }
        match best {
            Some((_, _, cx, cy, cw, cd)) => (cx, cy, cw, cd),
            None => (0.0, 0.0, w_in.min(self.width), d_in.min(self.length)),
        }
    }

    pub fn is_valid(&self) -> bool {
        let xy_ok = [self.width, self.length].iter().all(|v| v.is_finite() && *v >= 1.5 && *v <= 40.0);
        if !xy_ok || !self.height.is_finite() {
            return false;
        }
        let ceil_ok = match self.ceiling {
            Ceiling::Flat => (1.5..=40.0).contains(&self.height),
            Ceiling::Slanted { high_height, .. } => {
                high_height.is_finite()
                    && self.height.min(high_height) >= 0.5
                    && self.height.max(high_height) >= 1.5
                    && self.height.max(high_height) <= 40.0
            }
            Ceiling::Gable { peak_height, .. } => {
                peak_height.is_finite()
                    && self.height.min(peak_height) >= 0.5
                    && self.height.max(peak_height) >= 1.5
                    && self.height.max(peak_height) <= 40.0
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                flat_height.is_finite()
                    && slope_run.is_finite()
                    && slope_run > 0.0
                    && slope_run <= 0.5 * self.width.min(self.length) + 1e-6
                    && self.height.min(flat_height) >= 0.5
                    && self.height.max(flat_height) >= 1.5
                    && self.height.max(flat_height) <= 40.0
            }
        };
        if !ceil_ok {
            return false;
        }
        let bay_ok = self.bay.is_none_or(|b| {
            let [along, perp] = bay_xy(b.wall, self.width, self.length);
            [b.offset, b.opening, b.front, b.depth, b.head_gap, b.glass.sill].iter().all(|v| v.is_finite())
                && b.depth >= MIN_BAY_DEPTH_M - 1e-6
                && perp - b.depth >= MIN_MAIN_M - 1e-6
                && b.opening >= MIN_BAY_OPENING_M - 1e-6
                && b.opening <= along + 1e-6
                && b.front >= MIN_BAY_FRONT_M - 1e-6
                && b.front <= b.opening + 1e-6
        });
        if !bay_ok {
            return false;
        }
        let [mx0, my0, mx1, my1] = self.main_box_raw();
        let main = RoomDims { width: mx1 - mx0, length: my1 - my0, ..*self };
        match self.footprint {
            Footprint::Rectangle => true,
            Footprint::LShape { cut_width, cut_length, .. } => {
                cut_width.is_finite()
                    && cut_length.is_finite()
                    && cut_width >= MIN_CUTOUT_M - 1e-6
                    && cut_length >= MIN_CUTOUT_M - 1e-6
                    && main.width - cut_width >= MIN_WING_M - 1e-6
                    && main.length - cut_length >= MIN_WING_M - 1e-6
            }
            Footprint::UShape { side, notch_width, notch_depth, notch_offset } => {
                let (along, perp) = match side {
                    SlopeWall::Front | SlopeWall::Back => (main.width, main.length),
                    SlopeWall::Left | SlopeWall::Right => (main.length, main.width),
                };
                notch_width.is_finite()
                    && notch_depth.is_finite()
                    && notch_offset.is_finite()
                    && notch_width >= MIN_CUTOUT_M - 1e-6
                    && notch_depth >= MIN_CUTOUT_M - 1e-6
                    && perp - notch_depth >= MIN_WING_M - 1e-6
                    && 0.5 * (along - notch_width) - notch_offset.abs() >= MIN_WING_M - 1e-6
            }
        }
    }

    /// Horizontal distance over which the ceiling rises from low to high (full wall-to-wall span
    /// for a slanted ceiling, half-span to the centre ridge for a symmetric gable, or the
    /// horizontal slope run from each wall for a double gable), m.
    pub fn slope_run(&self) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.main.slope_run();
        }
        match self.ceiling {
            Ceiling::Flat => 0.0,
            Ceiling::Slanted { high_wall, .. } => match high_wall {
                SlopeWall::Front | SlopeWall::Back => self.length,
                SlopeWall::Left | SlopeWall::Right => self.width,
            },
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => 0.5 * self.width,
                RidgeAxis::LeftToRight => 0.5 * self.length,
            },
            Ceiling::DoubleGable { slope_run, .. } => slope_run.clamp(0.0, 0.5 * self.width.min(self.length)),
        }
    }

    /// Full horizontal wall-to-wall span along the ceiling's sloped axis, m (`0` when flat).
    pub fn slope_span(&self) -> f64 {
        if let Some(s) = self.bay_split() {
            return s.main.slope_span();
        }
        match self.ceiling {
            Ceiling::Flat => 0.0,
            Ceiling::Slanted { high_wall, .. } => match high_wall {
                SlopeWall::Front | SlopeWall::Back => self.length,
                SlopeWall::Left | SlopeWall::Right => self.width,
            },
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => self.width,
                RidgeAxis::LeftToRight => self.length,
            },
            Ceiling::DoubleGable { .. } => self.width.min(self.length),
        }
    }

    /// Ceiling pitch angle from horizontal, degrees (`0.0` when flat).
    pub fn slope_angle_deg(&self) -> f64 {
        let run = self.slope_run();
        if run <= 1e-6 || self.is_flat() {
            return 0.0;
        }
        (self.max_height() - self.min_height()).atan2(run).to_degrees()
    }

    /// Copy with the ceiling recalculated from `angle_deg` (degrees from horizontal, `0..=75°`).
    /// For slanted/gable, recomputes the high/peak height keeping the low wall fixed.
    /// For double gable (attic), recomputes `slope_run` keeping eave and flat-top heights fixed
    /// (lowering `flat_height` only if the slope is too shallow to reach it before mid-room).
    pub fn with_slope_angle_deg(&self, angle_deg: f64, max_height: f64) -> Option<Self> {
        if !angle_deg.is_finite() || !(0.0..=75.0).contains(&angle_deg) {
            return None;
        }
        let r = self.normalized();
        let lo = r.min_height();
        let tan = angle_deg.to_radians().tan();
        let next = match r.ceiling {
            Ceiling::Flat => return None,
            Ceiling::Slanted { high_wall, .. } => {
                let run = r.slope_run();
                if run <= 1e-6 {
                    return None;
                }
                let hi = (lo + run * tan).clamp(lo.max(1.5), max_height.max(1.5));
                Self::slanted(r.width, r.length, lo, hi, high_wall).with_footprint(r.footprint).with_bay(r.bay)
            }
            Ceiling::Gable { ridge, .. } => {
                let run = r.slope_run();
                if run <= 1e-6 {
                    return None;
                }
                let hi = (lo + run * tan).clamp(lo.max(1.5), max_height.max(1.5));
                Self::gable(r.width, r.length, lo, hi, ridge).with_footprint(r.footprint).with_bay(r.bay)
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                // The slopes start at the main room's walls (the whole box without a bay).
                let [mx0, my0, mx1, my1] = r.main_box_raw();
                let max_run = (0.5 * (mx1 - mx0).min(my1 - my0)).max(0.1);
                let dh = (flat_height - lo).max(0.0);
                let (hi, new_run) = if tan <= 1e-4 {
                    (lo.max(1.5), max_run)
                } else if dh <= 1e-4 {
                    let hi = (lo + slope_run * tan).clamp(lo.max(1.5), max_height.max(1.5));
                    (hi, slope_run)
                } else {
                    let wanted_run = dh / tan;
                    if wanted_run <= max_run {
                        (flat_height, wanted_run.clamp(0.10_f64.min(max_run), max_run))
                    } else {
                        // Angle too shallow to reach flat_height before mid-room: clamp run to max_run
                        // and lower flat_height to match the requested pitch angle.
                        let hi = (lo + max_run * tan).clamp(lo.max(1.5), max_height.max(1.5));
                        (hi, max_run)
                    }
                };
                Self::double_gable(r.width, r.length, lo, hi, new_run).with_footprint(r.footprint).with_bay(r.bay)
            }
        }
        .normalized();
        next.is_valid().then_some(next)
    }

    /// Copy with a new horizontal `slope_run` for a [`Ceiling::DoubleGable`] room.
    pub fn with_double_gable_run(&self, slope_run: f64) -> Option<Self> {
        if !slope_run.is_finite() || slope_run <= 0.0 {
            return None;
        }
        let r = self.normalized();
        let Ceiling::DoubleGable { flat_height, .. } = r.ceiling else {
            return None;
        };
        let next = Self::double_gable(r.width, r.length, r.height, flat_height, slope_run)
            .with_footprint(r.footprint)
            .with_bay(r.bay)
            .normalized();
        next.is_valid().then_some(next)
    }

    /// Describe the 2D cross-section along the sloped axis, if rectangular and separable:
    /// `(slope_axis: 0=x | 1=y, span, h0, h1, is_gable)`.
    pub(crate) fn sloped_section(&self) -> Option<(usize, f64, f64, f64, bool)> {
        if !self.is_rectangular() || self.is_flat() {
            return None;
        }
        match self.ceiling {
            Ceiling::Flat | Ceiling::DoubleGable { .. } => None,
            Ceiling::Slanted { high_wall, high_height } => match high_wall {
                SlopeWall::Back => Some((1, self.length, self.height, high_height, false)),
                SlopeWall::Front => Some((1, self.length, high_height, self.height, false)),
                SlopeWall::Right => Some((0, self.width, self.height, high_height, false)),
                SlopeWall::Left => Some((0, self.width, high_height, self.height, false)),
            },
            Ceiling::Gable { ridge, peak_height } => {
                let (eave, peak) = (self.height.min(peak_height), self.height.max(peak_height));
                match ridge {
                    RidgeAxis::FrontToBack => Some((0, self.width, eave, peak, true)),
                    RidgeAxis::LeftToRight => Some((1, self.length, eave, peak, true)),
                }
            }
        }
    }
}

/// Where everything is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    pub room: RoomDims,
    /// The main seat (mic point 0).
    pub listener: Point3,
    /// Speaker positions by output channel.
    pub speakers: BTreeMap<usize, Point3>,
}

impl Geometry {
    pub fn distance(&self, channel: usize) -> Option<f64> {
        self.speakers.get(&channel).map(|p| p.dist(&self.listener))
    }

    /// Angle the two speakers span at the seat (horizontal plane), degrees (`0..=180`).
    pub fn stereo_angle_deg(&self, left: usize, right: usize) -> Option<f64> {
        let (l, r) = (self.speakers.get(&left)?, self.speakers.get(&right)?);
        let (lx, ly) = (l.x - self.listener.x, l.y - self.listener.y);
        let (rx, ry) = (r.x - self.listener.x, r.y - self.listener.y);
        let dl = lx.hypot(ly);
        let dr = rx.hypot(ry);
        if dl < 1e-9 || dr < 1e-9 {
            return Some(0.0);
        }
        let cos = ((lx * rx + ly * ry) / (dl * dr)).clamp(-1.0, 1.0);
        Some(cos.acos().to_degrees())
    }

    /// Absolute position of a mic point offset (dx to the right, dy toward the back).
    pub fn offset(&self, dx: f64, dy: f64) -> Point3 {
        self.room.clamp(Point3 { x: self.listener.x + dx, y: self.listener.y + dy, z: self.listener.z }, 0.1)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mode {
    /// For flat rooms: `[nx, ny, nz]`.
    /// For sloped rooms along `y`: `[nx, m2d, 0]`.
    /// For sloped rooms along `x`: `[m2d, ny, 0]`.
    pub(crate) n: [u32; 3],
    pub(crate) omega: f64,
    pub(crate) lambda: f64,
    /// Damping constant δₙ, 1/s (the mode's amplitude decays as e^(−δₙ t)).
    pub(crate) delta: f64,
    /// Relative damping factor vs an oblique/diffuse mode (cached so RT60 sweeps can rescale `delta`
    /// without re-solving the geometry).
    pub(crate) damp_factor: f64,
}

#[derive(Clone, Debug)]
pub(crate) enum ModalBasis {
    /// Rectangular box: separable cosines along x, y and z.
    Box,
    /// Rectangular sloped/gable room: 1D cosine along the flat axis, 2D eigenmodes along `(slope_axis, z)`.
    Sloped {
        /// `0` if ceiling varies with `x`, `1` if ceiling varies with `y`.
        slope_axis: usize,
        cs: Arc<CrossSection2D>,
    },
    /// Non-rectangular (L/U) room with a flat ceiling: 2D FEM floor modes × 1D vertical cosines.
    Floor2D { floor: Arc<FloorModes2D> },
    /// General non-separable 3D room (DoubleGable attic, or L/U with slanted/gable/attic ceiling).
    Full3D { modal3d: Arc<Modal3D> },
}

/// Share of a room's low-frequency absorption that sits on its boundaries (walls, floor and
/// ceiling flexing, windows, bass traps) rather than in what stands in the volume (upholstery).
/// Below ~150 Hz panel and membrane absorption of the construction dominates in homes; the rest
/// damps every mode alike. A modelling assumption, not a measured constant.
pub const BOUNDARY_ABSORPTION_SHARE: f64 = 0.7;

/// Damping of mode `n` relative to an oblique mode (which decays like the diffuse field, at the
/// room's RT60): 1 for oblique modes, ≈ 0.8–0.95 for tangential and ≈ 0.7–0.85 for axial ones in a living room.
///
/// For absorption spread evenly over the boundaries, first-order perturbation of the rigid-wall
/// modes gives δₙ = (c/2) Σᵢ εᵢ (βᵢ₀ + βᵢ₁) / Lᵢ with εᵢ = 2 if nᵢ > 0 and 1 if nᵢ = 0 (Morse &
/// Ingard, *Theoretical Acoustics*, §9.5): an axial mode only grazes four of the six surfaces.
/// Relative to an oblique mode that is κ = Σ εᵢ/Lᵢ / (2 Σ 1/Lᵢ); the share of the absorption not on
/// the boundaries ([`BOUNDARY_ABSORPTION_SHARE`]) damps every mode alike.
pub fn mode_damping_factor(room: RoomDims, n: [u32; 3]) -> f64 {
    let l = [room.width, room.length, room.mean_height()];
    let inv: f64 = l.iter().map(|li| 1.0 / li.max(1e-3)).sum();
    let eps: f64 = (0..3).map(|i| if n[i] > 0 { 2.0 } else { 1.0 } / l[i].max(1e-3)).sum();
    let kappa = eps / (2.0 * inv);
    1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa)
}

/// Modal model of a room (rectangular box, mono-pitch slanted ceiling, or symmetric gable ceiling).
#[derive(Clone, Debug)]
pub struct ModalModel {
    pub room: RoomDims,
    pub c: f64,
    /// Reverberation time of the diffuse field (and of the oblique modes), s.
    pub rt60_s: f64,
    pub(crate) basis: ModalBasis,
    pub(crate) modes: Vec<Mode>,
}

impl ModalModel {
    /// All modes up to `f_max`, damped for a diffuse-field reverberation time `rt60_s`.
    pub fn new(room: RoomDims, f_max: f64, rt60_s: f64, c: f64) -> Self {
        let room = room.normalized();
        let delta0 = 6.91 / rt60_s.max(0.05);
        // Diffuse-field boundary-to-volume reference ratio 2S/V (Morse & Ingard §9.5).
        let diffuse_r = (2.0 * room.surface() / room.volume().max(1e-6)).max(1e-6);

        // 1. Rectangular + Slanted or Single Gable: separable 1D cosine × 2D Legendre.
        if let Some((slope_axis, span, h0, h1, is_gable)) = room.sloped_section() {
            let cs = CrossSection2D::solve_cached(span, h0, h1, is_gable, f_max, c);
            let par_len = if slope_axis == 0 { room.length } else { room.width }.max(1e-3);
            let n_par_max = (2.0 * f_max * par_len / c).floor() as u32;
            let k_max = 2.0 * PI * f_max / c;
            let k_max_sq = k_max * k_max;

            let mut modes = Vec::new();
            for n_par in 0..=n_par_max {
                let k_par = n_par as f64 * PI / par_len;
                let k_par_sq = k_par * k_par;
                let lam_par = if n_par == 0 { 1.0 } else { 0.5 };
                let eps_par = if n_par == 0 { 1.0 } else { 2.0 };
                let r_par = 2.0 * eps_par / par_len;
                for (m2d, m) in cs.modes.iter().enumerate() {
                    let k2 = k_par_sq + m.k2;
                    if k2 > k_max_sq * (1.0 + 1e-6) {
                        continue;
                    }
                    let omega = c * k2.sqrt();
                    let kappa = ((r_par + m.gamma) / diffuse_r).clamp(0.4, 1.5);
                    let damp_factor = 1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa);
                    let delta = delta0 * damp_factor;
                    let n = if slope_axis == 0 { [m2d as u32, n_par, 0] } else { [n_par, m2d as u32, 0] };
                    modes.push(Mode { n, omega, lambda: lam_par, delta, damp_factor });
                }
            }
            return Self { room, c, rt60_s, basis: ModalBasis::Sloped { slope_axis, cs }, modes };
        }

        // 2. Non-rectangular (L/U) + Flat ceiling: exact 2D FEM × 1D vertical cosines.
        if !room.is_rectangular() && room.is_flat() {
            let floor = FloorModes2D::solve_cached(room, f_max, c);
            let h = room.height.max(1e-3);
            let nz_max = (2.0 * f_max * h / c).floor() as u32;
            let k_max = 2.0 * PI * f_max / c;
            let k_max_sq = k_max * k_max;
            let mut modes = Vec::new();
            for nz in 0..=nz_max {
                let kz = nz as f64 * PI / h;
                let kz_sq = kz * kz;
                let lam_z = if nz == 0 { 1.0 } else { 0.5 };
                let eps_z = if nz == 0 { 1.0 } else { 2.0 };
                let r_z = 2.0 * eps_z / h;
                for (m2d, m) in floor.modes.iter().enumerate() {
                    let k2 = kz_sq + m.k2;
                    if k2 > k_max_sq * (1.0 + 1e-6) {
                        continue;
                    }
                    let omega = c * k2.sqrt();
                    let kappa = ((r_z + m.gamma) / diffuse_r).clamp(0.4, 1.5);
                    let damp_factor = 1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa);
                    let delta = delta0 * damp_factor;
                    modes.push(Mode { n: [m2d as u32, 0, nz], omega, lambda: lam_z, delta, damp_factor });
                }
            }
            return Self { room, c, rt60_s, basis: ModalBasis::Floor2D { floor }, modes };
        }

        // 3. General 3D non-separable room: DoubleGable attic, or L/U with non-flat ceiling.
        if !room.is_flat() || !room.is_rectangular() {
            let modal3d = Modal3D::solve_cached(room, f_max, c);
            let mut modes = Vec::with_capacity(modal3d.modes.len());
            for (mi, m) in modal3d.modes.iter().enumerate() {
                let omega = c * m.k2.sqrt();
                let kappa = (m.gamma / diffuse_r).clamp(0.4, 1.5);
                let damp_factor = 1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa);
                let delta = delta0 * damp_factor;
                modes.push(Mode { n: [mi as u32, 0, 0], omega, lambda: 1.0, delta, damp_factor });
            }
            return Self { room, c, rt60_s, basis: ModalBasis::Full3D { modal3d }, modes };
        }

        // 4. Rectangular + Flat ceiling: exact analytical 3D cosines.
        let h = room.mean_height();
        let l = [room.width, room.length, h];
        let nmax: Vec<u32> = l.iter().map(|li| (2.0 * f_max * li / c).floor() as u32).collect();
        let mut modes = Vec::new();
        for nx in 0..=nmax[0] {
            for ny in 0..=nmax[1] {
                for nz in 0..=nmax[2] {
                    let n = [nx, ny, nz];
                    let f = c / 2.0
                        * ((nx as f64 / l[0]).powi(2) + (ny as f64 / l[1]).powi(2) + (nz as f64 / l[2]).powi(2)).sqrt();
                    if f > f_max {
                        continue;
                    }
                    let lambda = n.iter().map(|&k| if k == 0 { 1.0 } else { 0.5 }).product();
                    let damp_factor = mode_damping_factor(room, n);
                    let delta = delta0 * damp_factor;
                    modes.push(Mode { n, omega: 2.0 * PI * f, lambda, delta, damp_factor });
                }
            }
        }
        Self { room, c, rt60_s, basis: ModalBasis::Box, modes }
    }

    /// True if [`Self::new`] with these arguments returns without solving for the modes: the room
    /// is a box with a flat ceiling and no bay (closed-form modes), or its solved modes are cached.
    pub fn is_ready(room: RoomDims, f_max: f64, c: f64) -> bool {
        let room = room.normalized();
        if let Some((_, span, h0, h1, is_gable)) = room.sloped_section() {
            return CrossSection2D::is_cached(span, h0, h1, is_gable, f_max, c);
        }
        if !room.is_rectangular() && room.is_flat() {
            return FloorModes2D::is_cached(room, f_max, c);
        }
        if !room.is_flat() || !room.is_rectangular() {
            return Modal3D::is_cached(room, f_max, c);
        }
        true
    }

    /// True if mode shapes factor as `f_x(x, z) * f_y(y, z) * f_z(z)` (fast separable heatmap path).
    #[inline]
    pub(crate) fn is_separable_xy(&self) -> bool {
        matches!(self.basis, ModalBasis::Box | ModalBasis::Sloped { .. })
    }

    /// Return a clone with a different diffuse-field `rt60_s` without re-solving the modes.
    pub fn with_rt60(&self, rt60_s: f64) -> Self {
        let delta0 = 6.91 / rt60_s.max(0.05);
        let mut out = self.clone();
        out.rt60_s = rt60_s;
        for m in &mut out.modes {
            m.delta = delta0 * m.damp_factor;
        }
        out
    }

    pub fn mode_count(&self) -> usize {
        self.modes.len()
    }

    /// Number of x-axis basis entries (`n[0]`) for separable heatmap evaluation.
    pub(crate) fn ix_count(&self) -> usize {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 0, cs } => cs.modes.len().max(1),
            ModalBasis::Floor2D { floor } => floor.modes.len().max(1),
            ModalBasis::Full3D { modal3d } => modal3d.modes.len().max(1),
            _ => self.modes.iter().map(|m| m.n[0] as usize).max().unwrap_or(0) + 1,
        }
    }

    /// Number of y-axis basis entries (`n[1]`) for separable heatmap evaluation.
    pub(crate) fn iy_count(&self) -> usize {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 1, cs } => cs.modes.len().max(1),
            ModalBasis::Floor2D { .. } | ModalBasis::Full3D { .. } => 1,
            _ => self.modes.iter().map(|m| m.n[1] as usize).max().unwrap_or(0) + 1,
        }
    }

    /// Number of z-axis basis entries (`n[2]`; `1` for sloped/3D rooms since `z` is in the basis).
    pub(crate) fn iz_count(&self) -> usize {
        match &self.basis {
            ModalBasis::Box | ModalBasis::Floor2D { .. } => {
                self.modes.iter().map(|m| m.n[2] as usize).max().unwrap_or(0) + 1
            }
            ModalBasis::Sloped { .. } | ModalBasis::Full3D { .. } => 1,
        }
    }

    /// Evaluate the x-index basis factors at `(x, z)` into `out[..self.ix_count()]` (separable modes only).
    pub(crate) fn eval_x_into(&self, x: f64, z: f64, out: &mut [f64]) {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 0, cs } => cs.eval_into(x, z, &mut out[..cs.modes.len()]),
            ModalBasis::Box | ModalBasis::Sloped { .. } => {
                let step = PI * x / self.room.width;
                for (k, dst) in out[..self.ix_count()].iter_mut().enumerate() {
                    *dst = (k as f64 * step).cos();
                }
            }
            ModalBasis::Floor2D { .. } | ModalBasis::Full3D { .. } => {}
        }
    }

    /// Evaluate the y-index basis factors at `(y, z)` into `out[..self.iy_count()]` (separable modes only).
    pub(crate) fn eval_y_into(&self, y: f64, z: f64, out: &mut [f64]) {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 1, cs } => cs.eval_into(y, z, &mut out[..cs.modes.len()]),
            ModalBasis::Box | ModalBasis::Sloped { .. } => {
                let step = PI * y / self.room.length;
                for (k, dst) in out[..self.iy_count()].iter_mut().enumerate() {
                    *dst = (k as f64 * step).cos();
                }
            }
            ModalBasis::Floor2D { .. } | ModalBasis::Full3D { .. } => {}
        }
    }

    /// Evaluate the z-index basis factors at `z` into `out[..self.iz_count()]`.
    pub(crate) fn eval_z_into(&self, z: f64, out: &mut [f64]) {
        match &self.basis {
            ModalBasis::Box | ModalBasis::Floor2D { .. } => {
                let step = PI * z / self.room.height.max(1e-3);
                for (k, dst) in out[..self.iz_count()].iter_mut().enumerate() {
                    *dst = (k as f64 * step).cos();
                }
            }
            ModalBasis::Sloped { .. } | ModalBasis::Full3D { .. } => {
                if !out.is_empty() {
                    out[0] = 1.0;
                }
            }
        }
    }

    /// Evaluate all mode shapes at `p` directly into `out` (`out.len() == self.modes.len()`).
    pub(crate) fn shapes_into(&self, p: &Point3, out: &mut [f64]) {
        debug_assert_eq!(out.len(), self.modes.len());
        match &self.basis {
            ModalBasis::Box | ModalBasis::Sloped { .. } => {
                let mut tx = vec![0.0; self.ix_count()];
                let mut ty = vec![0.0; self.iy_count()];
                let mut tz = vec![0.0; self.iz_count()];
                self.eval_x_into(p.x, p.z, &mut tx);
                self.eval_y_into(p.y, p.z, &mut ty);
                self.eval_z_into(p.z, &mut tz);
                for (dst, m) in out.iter_mut().zip(&self.modes) {
                    *dst = tx[m.n[0] as usize] * ty[m.n[1] as usize] * tz[m.n[2] as usize];
                }
            }
            ModalBasis::Floor2D { floor } => {
                let mut f2d = vec![0.0; floor.modes.len()];
                floor.eval_into(p.x, p.y, &mut f2d);
                let mut tz = vec![0.0; self.iz_count()];
                self.eval_z_into(p.z, &mut tz);
                for (dst, m) in out.iter_mut().zip(&self.modes) {
                    *dst = f2d[m.n[0] as usize] * tz[m.n[2] as usize];
                }
            }
            ModalBasis::Full3D { modal3d } => {
                modal3d.eval_into(p.x, p.y, p.z, out);
            }
        }
    }

    /// For `Floor2D`, evaluate the 2D floor basis `φ_a(x, y)` into `out[..floor_mode_count]`.
    pub(crate) fn eval_floor2d_into(&self, x: f64, y: f64, out: &mut [f64]) -> bool {
        if let ModalBasis::Floor2D { floor } = &self.basis {
            floor.eval_into(x, y, &mut out[..floor.modes.len()]);
            true
        } else {
            false
        }
    }

    /// Number of 2D floor modes (for `Floor2D`), or `0` for other bases.
    pub(crate) fn floor2d_count(&self) -> usize {
        if let ModalBasis::Floor2D { floor } = &self.basis {
            floor.modes.len()
        } else {
            0
        }
    }

    /// Lowest non-zero mode frequencies (Hz) and their index triples, sorted.
    pub fn lowest_modes(&self, n: usize) -> Vec<(f64, [u32; 3])> {
        self.lowest_mode_indices(n).into_iter().map(|i| (self.modes[i].omega / (2.0 * PI), self.modes[i].n)).collect()
    }

    /// Indices into `self.modes` of the `n` lowest non-zero modes, sorted ascending by frequency.
    pub(crate) fn lowest_mode_indices(&self, n: usize) -> Vec<usize> {
        let mut v: Vec<(f64, usize)> =
            self.modes.iter().enumerate().filter(|(_, m)| m.omega > 1e-3).map(|(i, m)| (m.omega, i)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.truncate(n);
        v.into_iter().map(|(_, i)| i).collect()
    }

    /// Time mode `n` takes to decay by 60 dB once excited, s (6.91 / δₙ).
    pub fn mode_t60(&self, n: [u32; 3]) -> f64 {
        if let Some(m) = self.modes.iter().find(|m| m.n == n) {
            return 6.91 / m.delta.max(1e-6);
        }
        6.91 / (6.91 / self.rt60_s.max(0.05) * mode_damping_factor(self.room, n))
    }

    /// Time `self.modes[idx]` takes to decay by 60 dB once excited, s.
    pub(crate) fn mode_t60_at(&self, idx: usize) -> f64 {
        6.91 / self.modes[idx].delta.max(1e-6)
    }

    /// Normalised modal pressure magnitude at `p` in `0..=1` for `self.modes[idx]`.
    pub(crate) fn mode_strength_at(&self, idx: usize, p: &Point3) -> f64 {
        let m = self.modes[idx];
        match &self.basis {
            ModalBasis::Box => {
                let h = self.room.mean_height();
                ((m.n[0] as f64 * PI * p.x / self.room.width).cos()
                    * (m.n[1] as f64 * PI * p.y / self.room.length).cos()
                    * (m.n[2] as f64 * PI * p.z / h).cos())
                .abs()
            }
            ModalBasis::Sloped { slope_axis, cs } => {
                let (m2d, n_par, par_pos, par_len, u) = if *slope_axis == 0 {
                    (m.n[0] as usize, m.n[1], p.y, self.room.length, p.x)
                } else {
                    (m.n[1] as usize, m.n[0], p.x, self.room.width, p.y)
                };
                let vals = cs.eval(u, p.z);
                let phi = vals.get(m2d).copied().unwrap_or(0.0);
                let pk = cs.modes.get(m2d).map_or(1.0, |md| md.max_abs).max(1e-6);
                let par = (n_par as f64 * PI * par_pos / par_len).cos();
                ((phi / pk) * par).abs().clamp(0.0, 1.0)
            }
            ModalBasis::Floor2D { floor } => {
                let m2d = m.n[0] as usize;
                let nz = m.n[2];
                let phi = floor.eval_one(m2d, p.x, p.y);
                let pk = floor.modes.get(m2d).map_or(1.0, |md| md.max_abs).max(1e-6);
                let cz = (nz as f64 * PI * p.z / self.room.height.max(1e-3)).cos();
                ((phi / pk) * cz).abs().clamp(0.0, 1.0)
            }
            ModalBasis::Full3D { modal3d } => {
                let mi = m.n[0] as usize;
                let val = modal3d.eval_one(mi, p.x, p.y, p.z);
                let pk = modal3d.modes.get(mi).map_or(1.0, |md| md.max_abs).max(1e-6);
                (val / pk).abs().clamp(0.0, 1.0)
            }
        }
    }

    /// Human-readable label for `self.modes[idx]`.
    pub(crate) fn mode_label(&self, idx: usize) -> String {
        let m = self.modes[idx];
        let ord = |k: u32| match k {
            1 => "1st".to_string(),
            2 => "2nd".to_string(),
            3 => "3rd".to_string(),
            _ => format!("{k}th"),
        };
        match &self.basis {
            ModalBasis::Box => {
                let n = m.n;
                match (n[0] > 0, n[1] > 0, n[2] > 0) {
                    (true, false, false) => format!("Width {}", ord(n[0])),
                    (false, true, false) => format!("Length {}", ord(n[1])),
                    (false, false, true) => format!("Height {}", ord(n[2])),
                    (true, true, true) => format!("Oblique ({},{},{})", n[0], n[1], n[2]),
                    _ => format!("Tangential ({},{},{})", n[0], n[1], n[2]),
                }
            }
            ModalBasis::Sloped { slope_axis, cs } => {
                let (m2d, n_par, par_name, slope_name, pair_tag) = if *slope_axis == 0 {
                    (m.n[0] as usize, m.n[1], "Length", "Width", "W–H")
                } else {
                    (m.n[1] as usize, m.n[0], "Width", "Length", "L–H")
                };
                if m2d == 0 {
                    return format!("{par_name} {}", ord(n_par));
                }
                let u_frac = cs.modes.get(m2d).map_or(0.5, |md| md.u_energy_frac);
                if n_par == 0 {
                    if u_frac > 0.80 {
                        let k = cs.modes[1..=m2d].iter().filter(|md| md.u_energy_frac > 0.80).count() as u32;
                        format!("{slope_name} {} (sloped)", ord(k.max(1)))
                    } else if u_frac < 0.20 {
                        let k = cs.modes[1..=m2d].iter().filter(|md| md.u_energy_frac < 0.20).count() as u32;
                        format!("Height {} (sloped)", ord(k.max(1)))
                    } else {
                        format!("Sloped ({pair_tag})")
                    }
                } else if u_frac > 0.85 {
                    format!("Tangential ({par_name}/{slope_name})")
                } else {
                    "Oblique (sloped)".to_string()
                }
            }
            ModalBasis::Floor2D { floor } => {
                let m2d = m.n[0] as usize;
                let nz = m.n[2];
                if m2d == 0 {
                    return format!("Height {}", ord(nz));
                }
                let shape_tag = match self.room.footprint {
                    Footprint::LShape { .. } => "L-room",
                    Footprint::UShape { .. } => "U-room",
                    Footprint::Rectangle => "Room",
                };
                let xf = floor.modes.get(m2d).map_or(0.5, |md| md.x_energy_frac);
                if nz == 0 {
                    if xf > 0.80 {
                        format!("Width mode ({shape_tag})")
                    } else if xf < 0.20 {
                        format!("Length mode ({shape_tag})")
                    } else {
                        format!("Coupled {} ({shape_tag})", ord(m2d as u32))
                    }
                } else {
                    format!("3D mode ({shape_tag}, H{})", nz)
                }
            }
            ModalBasis::Full3D { modal3d } => {
                let mi = m.n[0] as usize;
                let [fx, fy, fz] = modal3d.modes.get(mi).map_or([0.33, 0.33, 0.34], |md| md.energy_frac);
                let tag = if matches!(self.room.ceiling, Ceiling::DoubleGable { .. }) { "attic" } else { "3D" };
                if fx > 0.78 {
                    let k = modal3d.modes[1..=mi].iter().filter(|md| md.energy_frac[0] > 0.78).count() as u32;
                    format!("Width {} ({tag})", ord(k.max(1)))
                } else if fy > 0.78 {
                    let k = modal3d.modes[1..=mi].iter().filter(|md| md.energy_frac[1] > 0.78).count() as u32;
                    format!("Length {} ({tag})", ord(k.max(1)))
                } else if fz > 0.75 {
                    let k = modal3d.modes[1..=mi].iter().filter(|md| md.energy_frac[2] > 0.75).count() as u32;
                    format!("Height {} ({tag})", ord(k.max(1)))
                } else if fz < 0.15 {
                    format!("Tangential ({tag})")
                } else {
                    format!("Oblique ({tag})")
                }
            }
        }
    }

    /// Mode shapes at `p` (one value per mode).
    pub fn shapes(&self, p: &Point3) -> Vec<f64> {
        let mut out = vec![0.0; self.modes.len()];
        self.shapes_into(p, &mut out);
        out
    }

    /// Transfer function at `freqs`, normalised so a free-field source would give 1/r.
    pub fn transfer(&self, src: &[f64], rcv: &[f64], freqs: &[f64]) -> Vec<Complex64> {
        let v = self.room.volume();
        let scale = 4.0 * PI * self.c * self.c / v;
        let weights: Vec<f64> =
            self.modes.iter().zip(src.iter().zip(rcv)).map(|(m, (s, r))| s * r / m.lambda).collect();
        freqs
            .iter()
            .map(|&f| {
                let w = 2.0 * PI * f;
                let mut acc = Complex64::new(0.0, 0.0);
                for (m, &g) in self.modes.iter().zip(&weights) {
                    if g == 0.0 {
                        continue;
                    }
                    acc += g / Complex64::new(m.omega * m.omega - w * w, 2.0 * m.delta * w);
                }
                acc * scale
            })
            .collect()
    }
}

/// Fine grid the model is evaluated on before smoothing (1/48 octave).
fn fine_grid() -> Vec<f64> {
    let n = (48.0 * (330.0f64 / 18.0).log2()).ceil() as usize + 1;
    log_grid(18.0, 330.0, n)
}

/// Smooth a power curve on the log-spaced `fine` grid to 1/`frac` octave on `grid`, dB.
fn smooth_log(fine: &[f64], power: &[f64], grid: &[f64], frac: f64) -> Vec<f64> {
    let k = 2f64.powf(1.0 / (2.0 * frac));
    grid.iter()
        .map(|&f| {
            let (mut s, mut n) = (0.0, 0usize);
            for (ff, p) in fine.iter().zip(power) {
                if *ff >= f / k && *ff <= f * k {
                    s += p;
                    n += 1;
                }
            }
            10.0 * (s / n.max(1) as f64).max(1e-30).log10()
        })
        .collect()
}

/// Local linear regression in log frequency over a window `octaves` wide (for the smooth source
/// corrections). Unlike a moving average it follows slopes without bias, also at the band edges
/// — a speaker's 24 dB/octave roll-off must not leak into the room's fine structure.
fn smooth_db(grid: &[f64], y: &[f64], octaves: f64) -> Vec<f64> {
    grid.iter()
        .map(|&f| {
            let pts: Vec<(f64, f64)> = grid
                .iter()
                .zip(y)
                .map(|(g, v)| ((g / f).log2(), *v))
                .filter(|(x, _)| x.abs() <= octaves / 2.0)
                .collect();
            let n = pts.len().max(1) as f64;
            let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
            let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
            let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
            let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
            let b = if sxx > 1e-12 { sxy / sxx } else { 0.0 };
            my - b * mx
        })
        .collect()
}

/// Band of the fit and of the predictions, Hz.
pub const FIT_BAND: (f64, f64) = (25.0, 250.0);

/// The model calibrated to one measurement.
#[derive(Clone, Debug)]
pub struct RoomFit {
    pub geometry: Geometry,
    pub model: ModalModel,
    /// Grid the corrections live on ([`crate::insights::bass_grid`] within [`FIT_BAND`]).
    pub grid: Vec<f64>,
    /// Smooth correction per channel, dB.
    pub corrections: BTreeMap<usize, Vec<f64>>,
    /// RMS of measured − calibrated prediction across channels, dB (how far to trust it).
    pub residual_db: f64,
}

/// Fit RT60 and per-speaker corrections. `measured` holds each channel's 1/6-octave bass curve
/// on `bass_grid` at the main seat.
pub fn fit(geometry: &Geometry, bass_grid: &[f64], measured: &BTreeMap<usize, Vec<f64>>, c: f64) -> Option<RoomFit> {
    if !geometry.room.is_valid() {
        return None;
    }
    let sel: Vec<usize> =
        (0..bass_grid.len()).filter(|&i| bass_grid[i] >= FIT_BAND.0 && bass_grid[i] <= FIT_BAND.1).collect();
    let grid: Vec<f64> = sel.iter().map(|&i| bass_grid[i]).collect();
    let chans: Vec<usize> = measured.keys().copied().filter(|ch| geometry.speakers.contains_key(ch)).collect();
    if chans.is_empty() || grid.len() < 8 {
        return None;
    }
    let fine = fine_grid();
    let is_non_separable_3d = !geometry.room.is_flat()
        && (!geometry.room.is_rectangular() || matches!(geometry.room.ceiling, Ceiling::DoubleGable { .. }));
    let fit_fmax = if is_non_separable_3d { 340.0 } else { 450.0 };
    let base_model = ModalModel::new(geometry.room, fit_fmax, 0.4, c);
    let rcv = base_model.shapes(&geometry.listener);
    let srcs: Vec<(usize, Vec<f64>)> =
        chans.iter().map(|&ch| (ch, base_model.shapes(&geometry.speakers[&ch]))).collect();

    let mut best: Option<(f64, RoomFit)> = None;
    for rt in [0.2, 0.25, 0.3, 0.35, 0.4, 0.5, 0.6, 0.7, 0.85, 1.0, 1.2] {
        let model = base_model.with_rt60(rt);
        let mut corrections = BTreeMap::new();
        let mut err = 0.0;
        let mut count = 0usize;
        for (ch, src) in &srcs {
            let h = model.transfer(src, &rcv, &fine);
            let pred = smooth_log(&fine, &h.iter().map(|v| v.norm_sqr()).collect::<Vec<_>>(), &grid, 6.0);
            let meas: Vec<f64> = sel.iter().map(|&i| measured[ch][i]).collect();
            let diff: Vec<f64> = meas.iter().zip(&pred).map(|(m, p)| m - p).collect();
            let corr = smooth_db(&grid, &diff, 0.5);
            for (d, k) in diff.iter().zip(&corr) {
                err += (d - k).powi(2);
                count += 1;
            }
            corrections.insert(*ch, corr);
        }
        let rms = (err / count.max(1) as f64).sqrt();
        if best.as_ref().is_none_or(|(e, _)| rms < *e) {
            best = Some((
                rms,
                RoomFit { geometry: geometry.clone(), model, grid: grid.clone(), corrections, residual_db: rms },
            ));
        }
    }
    best.map(|(_, f)| f)
}

/// A member of a predicted sum: which channel (for its correction), where it is, how it plays.
#[derive(Clone, Copy, Debug)]
pub struct PredictMember {
    pub channel: usize,
    pub pos: Point3,
    pub cfg: MemberCfg,
}

impl RoomFit {
    fn correction_lin(&self, ch: usize, f: f64) -> f64 {
        let Some(c) = self.corrections.get(&ch) else { return 1.0 };
        // Linear interpolation in log f, held at the ends.
        let g = &self.grid;
        let db = if f <= g[0] {
            c[0]
        } else if f >= g[g.len() - 1] {
            c[c.len() - 1]
        } else {
            let i = g.partition_point(|x| *x < f).max(1);
            let t = (f / g[i - 1]).ln() / (g[i] / g[i - 1]).ln();
            c[i - 1] + t * (c[i] - c[i - 1])
        };
        crate::db_to_lin(db)
    }

    /// Predicted 1/6-octave curve (dB, on `self.grid`) of the coherent sum of `members`,
    /// power-averaged over `points`.
    pub fn predict(&self, members: &[PredictMember], points: &[Point3]) -> Vec<f64> {
        let fine = fine_grid();
        let srcs: Vec<(Vec<f64>, &PredictMember)> = members.iter().map(|m| (self.model.shapes(&m.pos), m)).collect();
        let mut power = vec![0.0; fine.len()];
        for p in points {
            let rcv = self.model.shapes(p);
            let mut sum = vec![Complex64::new(0.0, 0.0); fine.len()];
            for (src, m) in &srcs {
                let h = self.model.transfer(src, &rcv, &fine);
                for ((acc, v), f) in sum.iter_mut().zip(h).zip(&fine) {
                    *acc += v * self.correction_lin(m.channel, *f) * cfg_factor(&m.cfg, *f);
                }
            }
            for (pw, v) in power.iter_mut().zip(&sum) {
                *pw += v.norm_sqr() / points.len() as f64;
            }
        }
        smooth_log(&fine, &power, &self.grid, 6.0)
    }

    /// Predicted bass roughness (dB) of a sum, over `band`.
    pub fn roughness(&self, members: &[PredictMember], points: &[Point3], plan: EqPlan, band: (f64, f64)) -> f64 {
        let y = self.predict(members, points);
        let (g, v): (Vec<f64>, Vec<f64>) =
            self.grid.iter().zip(&y).filter(|(f, _)| **f >= band.0 && **f <= band.1).map(|(f, v)| (*f, *v)).unzip();
        bass_roughness(&g, &v, plan)
    }
}

fn cfg_factor(cfg: &MemberCfg, f: f64) -> Complex64 {
    let g = crate::db_to_lin(cfg.gain_db) * if cfg.invert { -1.0 } else { 1.0 };
    let x = match cfg.xover {
        Xover::None => Complex64::new(1.0, 0.0),
        x => x.response(f),
    };
    x * Complex64::from_polar(g, -2.0 * PI * f * cfg.delay_ms * 1e-3)
}

/// A predicted map of bass roughness for moving one speaker (and, optionally, its mirror
/// partner symmetrically about the seat) around the room.
#[derive(Clone, Debug)]
pub struct BassMap {
    pub nx: usize,
    pub ny: usize,
    /// Cell centres, m.
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    /// Predicted roughness per cell (row-major, y rows), dB; NaN where not allowed.
    pub rough_db: Vec<f64>,
    pub channel: usize,
    pub mirror: Option<usize>,
    pub current: Point3,
    pub current_db: f64,
    /// Best cell near the current position (within `NEAR_M`).
    pub suggestion: Option<Suggestion>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suggestion {
    pub to: Point3,
    pub predicted_db: f64,
    /// Movement toward the right wall (+) / left wall (−), m.
    pub dx_m: f64,
    /// Movement toward the back (+) / front wall (−), m.
    pub dy_m: f64,
}

/// Radius of a "next move" suggestion, m.
pub const NEAR_M: f64 = 0.6;

/// Request for [`bass_map`].
#[derive(Clone, Debug)]
pub struct MapRequest<'a> {
    /// All members of the bass sum with their current positions and settings.
    pub members: &'a [PredictMember],
    /// Index into `members` of the speaker to move.
    pub moving: usize,
    /// Index into `members` of its mirror partner, moved symmetrically about the seat.
    pub mirror: Option<usize>,
    /// Mic points (listening area).
    pub points: &'a [Point3],
    pub plan: EqPlan,
    pub band: (f64, f64),
    /// Cells per metre.
    pub resolution: f64,
    /// Main speakers stay in front of the seat (y ≤ seat − 0.8 m).
    pub front_only: bool,
}

/// Predict the bass roughness for every cell of the room.
pub fn bass_map(fit: &RoomFit, req: &MapRequest) -> BassMap {
    let room = fit.geometry.room;
    let seat = fit.geometry.listener;
    let nx = ((room.width * req.resolution).round() as usize).clamp(8, 80);
    let ny = ((room.length * req.resolution).round() as usize).clamp(8, 80);
    let xs: Vec<f64> = (0..nx).map(|i| (i as f64 + 0.5) * room.width / nx as f64).collect();
    let ys: Vec<f64> = (0..ny).map(|j| (j as f64 + 0.5) * room.length / ny as f64).collect();
    let current = req.members[req.moving].pos;
    let mirror_pos = |p: Point3| Point3 { x: 2.0 * seat.x - p.x, ..p };
    let eval = |p: Point3| -> f64 {
        let mut m = req.members.to_vec();
        m[req.moving].pos = p;
        if let Some(k) = req.mirror {
            m[k].pos = room.clamp(mirror_pos(p), 0.1);
        }
        fit.roughness(&m, req.points, req.plan, req.band)
    };
    let current_db = fit.roughness(req.members, req.points, req.plan, req.band);
    let mut rough_db = Vec::with_capacity(nx * ny);
    for &y in &ys {
        for &x in &xs {
            let p = Point3 { x, y, z: current.z };
            let mirror_fits = req.mirror.is_none_or(|_| {
                let mp = mirror_pos(p);
                room.signed_wall_distance_xy(mp.x, mp.y) > 0.1 && room.fits_under_ceiling(mp.x, mp.y, mp.z, 0.05)
            });
            let allowed = p.dist(&Point3 { z: current.z, ..seat }) > 0.7
                && (!req.front_only || y <= seat.y - 0.8)
                && req.mirror.is_none_or(|_| (x - seat.x).abs() > 0.3)
                && room.signed_wall_distance_xy(x, y) > 0.1
                && room.fits_under_ceiling(x, y, current.z, 0.05)
                && mirror_fits;
            rough_db.push(if allowed { eval(p) } else { f64::NAN });
        }
    }
    let mut suggestion: Option<Suggestion> = None;
    for (j, &y) in ys.iter().enumerate() {
        for (i, &x) in xs.iter().enumerate() {
            let v = rough_db[j * nx + i];
            let d = ((x - current.x).powi(2) + (y - current.y).powi(2)).sqrt();
            if v.is_finite() && d <= NEAR_M && suggestion.is_none_or(|s| v < s.predicted_db) {
                suggestion = Some(Suggestion {
                    to: Point3 { x, y, z: current.z },
                    predicted_db: v,
                    dx_m: x - current.x,
                    dy_m: y - current.y,
                });
            }
        }
    }
    let suggestion = suggestion.filter(|s| s.predicted_db < current_db - 0.4);
    BassMap {
        nx,
        ny,
        xs,
        ys,
        rough_db,
        channel: req.members[req.moving].channel,
        mirror: req.mirror.map(|k| req.members[k].channel),
        current,
        current_db,
        suggestion,
    }
}

/// "30 cm toward the front wall and 10 cm toward the left wall".
pub fn describe_move(dx_m: f64, dy_m: f64) -> String {
    let mut parts = Vec::new();
    let cm = |v: f64| (v.abs() * 100.0 / 5.0).round() * 5.0;
    if cm(dy_m) >= 5.0 {
        parts.push(format!(
            "{:.0} cm {}",
            cm(dy_m),
            if dy_m < 0.0 { "toward the front wall" } else { "away from the front wall" }
        ));
    }
    if cm(dx_m) >= 5.0 {
        parts.push(format!(
            "{:.0} cm {}",
            cm(dx_m),
            if dx_m < 0.0 { "toward the left wall" } else { "toward the right wall" }
        ));
    }
    if parts.is_empty() {
        "stay where it is".to_string()
    } else {
        parts.join(" and ")
    }
}

/// Speed of sound in air at `celsius`, m/s (331.3·√(1 + T/273.15)).
pub fn speed_of_sound(celsius: f64) -> f64 {
    if !celsius.is_finite() {
        return SPEED_OF_SOUND;
    }
    331.3 * (1.0 + celsius.clamp(-20.0, 50.0) / 273.15).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> RoomDims {
        RoomDims::new(4.0, 5.0, 2.5)
    }

    #[test]
    fn modes_of_a_box() {
        let m = ModalModel::new(room(), 120.0, 0.4, 343.0);
        let low = m.lowest_modes(3);
        // Axial length, width, (length 2nd) modes: c/2L.
        assert!((low[0].0 - 343.0 / 10.0).abs() < 1e-9 && low[0].1 == [0, 1, 0]);
        assert!((low[1].0 - 343.0 / 8.0).abs() < 1e-9 && low[1].1 == [1, 0, 0]);
    }

    #[test]
    fn axial_modes_ring_longer_than_oblique_ones() {
        // A cube with all its absorption on the walls: κ = 4/6 (axial), 5/6 (tangential), 1.
        let cube = RoomDims::new(4.0, 4.0, 4.0);
        let k = |n| 1.0 - (1.0 - mode_damping_factor(cube, n)) / BOUNDARY_ABSORPTION_SHARE;
        assert!((k([1, 0, 0]) - 4.0 / 6.0).abs() < 1e-12);
        assert!((k([1, 1, 0]) - 5.0 / 6.0).abs() < 1e-12);
        assert!((k([1, 2, 1]) - 1.0).abs() < 1e-12);
        let m = ModalModel::new(room(), 120.0, 0.4, 343.0);
        assert!((m.mode_t60([1, 1, 1]) - 0.4).abs() < 1e-9);
        let axial = m.mode_t60([0, 1, 0]);
        assert!(axial > 0.5 && axial < 0.6, "{axial}");
        assert!(m.mode_t60([1, 1, 0]) > 0.4 && m.mode_t60([1, 1, 0]) < axial);
        // The model uses those decays: the length mode's peak is sharper than with uniform damping.
        let f0 = 343.0 / 10.0;
        let freqs: Vec<f64> = (0..400).map(|i| f0 * (0.85 + 0.3 * i as f64 / 399.0)).collect();
        let (s, r) = (Point3::new(0.3, 0.3, 0.3), Point3::new(3.7, 4.7, 2.2));
        let h = m.transfer(&m.shapes(&s), &m.shapes(&r), &freqs);
        let peak = h.iter().map(|v| v.norm()).fold(0.0, f64::max);
        let uniform = {
            let mut u = m.clone();
            u.modes.iter_mut().for_each(|md| md.delta = 6.91 / 0.4);
            u.transfer(&u.shapes(&s), &u.shapes(&r), &freqs).iter().map(|v| v.norm()).fold(0.0, f64::max)
        };
        assert!(peak > uniform * 1.15, "{peak} vs {uniform}");
    }

    #[test]
    fn symmetric_pair_cancels_odd_width_modes() {
        // Two speakers mirrored about the room's centre line, mic on the centre line: the first
        // width mode (1,0,0) is antisymmetric, so their sum has no peak there; one alone does.
        let r = room();
        let m = ModalModel::new(r, 300.0, 0.6, 343.0);
        let seat = Point3::new(2.0, 3.5, 1.1);
        let l = Point3::new(1.0, 1.0, 1.0);
        let rr = Point3::new(3.0, 1.0, 1.0);
        let f = [343.0 / 8.0];
        let rcv = m.shapes(&seat);
        let one = m.transfer(&m.shapes(&l), &rcv, &f)[0];
        let two = m.transfer(&m.shapes(&rr), &rcv, &f)[0];
        // On the centre line the (1,0,0) shape is 0 at the mic already; move the mic off-centre.
        let seat2 = Point3::new(1.3, 3.5, 1.1);
        let rcv2 = m.shapes(&seat2);
        let a = m.transfer(&m.shapes(&l), &rcv2, &f)[0];
        let b = m.transfer(&m.shapes(&rr), &rcv2, &f)[0];
        // The antisymmetric mode's contributions are equal and opposite.
        let mode_only = |p: &Point3, q: &Point3| (PI * p.x / r.width).cos() * (PI * q.x / r.width).cos();
        assert!((mode_only(&l, &seat2) + mode_only(&rr, &seat2)).abs() < 1e-12);
        assert!((a + b).norm() < a.norm().max(b.norm()), "{a} {b}");
        assert!(one.norm().is_finite() && two.norm().is_finite());
    }

    #[test]
    fn far_field_level_is_near_one_over_r_above_the_modes() {
        // Well damped, at ~200 Hz the modal sum's power averaged over a band should be within a
        // few dB of the direct sound plus the diffuse field, not wildly off: a scale check.
        let r = RoomDims::new(5.0, 6.0, 2.6);
        let m = ModalModel::new(r, 700.0, 0.4, 343.0);
        let src = Point3::new(1.5, 1.0, 1.0);
        let rcv = Point3::new(2.5, 3.5, 1.1);
        let freqs = log_grid(150.0, 250.0, 200);
        let h = m.transfer(&m.shapes(&src), &m.shapes(&rcv), &freqs);
        let p = h.iter().map(|v| v.norm_sqr()).sum::<f64>() / h.len() as f64;
        let direct = 1.0 / src.dist(&rcv).powi(2);
        // Reverberant field (omni, Sabine): 16π / (S·α / (1 − α)) on this normalisation.
        let alpha = 0.161 * r.volume() / (r.surface() * 0.4);
        let rev = 16.0 * PI * (1.0 - alpha) / (r.surface() * alpha);
        // One source/receiver pair varies by a few dB around the statistical mean (and the
        // truncated sum runs ~3 dB low on average), so this only guards the scale.
        let ratio_db = 10.0 * (p / (direct + rev)).log10();
        assert!(ratio_db.abs() < 7.0, "{ratio_db}");
    }

    #[test]
    fn slanted_room_geometry_reciprocity_and_fit() {
        let r = RoomDims::slanted(4.2, 5.5, 1.8, 3.4, SlopeWall::Back);
        assert!(r.is_valid() && !r.is_flat());
        assert!((r.volume() - 4.2 * 5.5 * 2.6).abs() < 1e-9);
        assert!((r.ceiling_height_at(2.0, 0.0) - 1.8).abs() < 1e-9);
        assert!((r.ceiling_height_at(2.0, 5.5) - 3.4).abs() < 1e-9);
        assert!((r.ceiling_height_at(2.0, 2.75) - 2.6).abs() < 1e-9);

        // Reciprocity: G(s, r) == G(r, s).
        let truth = ModalModel::new(r, 320.0, 0.5, 343.0);
        let s = Point3::new(1.1, 1.0, 1.0);
        let l = Point3::new(2.1, 3.4, 1.1);
        let freqs = log_grid(25.0, 220.0, 60);
        let h_sr = truth.transfer(&truth.shapes(&s), &truth.shapes(&l), &freqs);
        let h_rs = truth.transfer(&truth.shapes(&l), &truth.shapes(&s), &freqs);
        for (a, b) in h_sr.iter().zip(&h_rs) {
            assert!((a - b).norm() < 1e-12);
        }

        // Far-field scale check for slanted room.
        let p = h_sr.iter().skip(40).map(|v| v.norm_sqr()).sum::<f64>() / 20.0;
        let direct = 1.0 / s.dist(&l).powi(2);
        let alpha = 0.161 * r.volume() / (r.surface() * 0.5);
        let rev = 16.0 * PI * (1.0 - alpha) / (r.surface() * alpha);
        let ratio_db = 10.0 * (p / (direct + rev)).log10();
        assert!(ratio_db.abs() < 8.0, "slanted level scale off: {ratio_db:.1} dB");

        // Fit recovers RT60 and fits the slanted room far better than a flat box of the same volume.
        let mut speakers = BTreeMap::new();
        speakers.insert(0, Point3::new(1.1, 1.0, 1.0));
        speakers.insert(1, Point3::new(3.1, 1.0, 1.0));
        let geom = Geometry { room: r, listener: l, speakers };
        let bg = crate::insights::bass_grid();
        let fine = fine_grid();
        let truth_hi = ModalModel::new(r, 450.0, 0.5, 343.0);
        let rcv = truth_hi.shapes(&geom.listener);
        let measured: BTreeMap<usize, Vec<f64>> = geom
            .speakers
            .iter()
            .map(|(ch, pos)| {
                let h = truth_hi.transfer(&truth_hi.shapes(pos), &rcv, &fine);
                let pw: Vec<f64> = h.iter().map(|v| v.norm_sqr()).collect();
                (*ch, smooth_log(&fine, &pw, &bg, 6.0))
            })
            .collect();
        let fit_slanted = fit(&geom, &bg, &measured, 343.0).unwrap();
        assert!((fit_slanted.model.rt60_s - 0.5).abs() < 0.11, "{}", fit_slanted.model.rt60_s);
        assert!(fit_slanted.residual_db < 0.8, "{}", fit_slanted.residual_db);

        let flat_geom = Geometry { room: RoomDims::new(4.2, 5.5, 2.6), ..geom };
        let fit_flat = fit(&flat_geom, &bg, &measured, 343.0).unwrap();
        assert!(
            fit_slanted.residual_db < fit_flat.residual_db,
            "slanted {:.2} vs flat {:.2}",
            fit_slanted.residual_db,
            fit_flat.residual_db
        );
    }

    #[test]
    fn gable_room_geometry_and_old_json_compat() {
        // Existing JSON without `ceiling` deserialises as Flat.
        let old: RoomDims = serde_json::from_str(r#"{"width":4.5,"length":6.0,"height":2.6}"#).unwrap();
        assert_eq!(old, RoomDims::new(4.5, 6.0, 2.6));

        let g = RoomDims::gable(4.4, 5.6, 1.5, 3.3, RidgeAxis::FrontToBack);
        assert!((g.ceiling_height_at(0.0, 2.0) - 1.5).abs() < 1e-9);
        assert!((g.ceiling_height_at(2.2, 2.0) - 3.3).abs() < 1e-9);
        assert!((g.ceiling_height_at(4.4, 2.0) - 1.5).abs() < 1e-9);
        assert!((g.volume() - 4.4 * 5.6 * 2.4).abs() < 1e-9);
        // Clamping respects low eave.
        let clamped = g.clamp(Point3::new(0.2, 2.0, 2.5), 0.1);
        assert!(clamped.z <= g.ceiling_height_at(clamped.x, clamped.y) - 0.09);

        let json = serde_json::to_string(&g).unwrap();
        let back: RoomDims = serde_json::from_str(&json).unwrap();
        assert_eq!(back, g);
    }

    #[test]
    fn fit_recovers_its_own_model_and_maps() {
        let r = RoomDims::new(4.2, 5.5, 2.5);
        let mut speakers = BTreeMap::new();
        speakers.insert(0, Point3::new(1.1, 1.0, 1.0));
        speakers.insert(1, Point3::new(3.1, 1.0, 1.0));
        let geom = Geometry { room: r, listener: Point3::new(2.1, 3.4, 1.1), speakers };
        let truth = ModalModel::new(r, 450.0, 0.5, 343.0);
        let bg = crate::insights::bass_grid();
        let fine = fine_grid();
        let rcv = truth.shapes(&geom.listener);
        let measured: BTreeMap<usize, Vec<f64>> = geom
            .speakers
            .iter()
            .map(|(ch, p)| {
                let h = truth.transfer(&truth.shapes(p), &rcv, &fine);
                // A sealed speaker roll-off as the "source" part the fit must absorb.
                let pw: Vec<f64> =
                    h.iter().zip(&fine).map(|(v, f)| v.norm_sqr() / (1.0 + (45.0 / f).powi(4))).collect();
                (*ch, smooth_log(&fine, &pw, &bg, 6.0))
            })
            .collect();
        let fit = fit(&geom, &bg, &measured, 343.0).unwrap();
        assert!((fit.model.rt60_s - 0.5).abs() < 0.11, "{}", fit.model.rt60_s);
        assert!(fit.residual_db < 1.0, "{}", fit.residual_db);
        let members: Vec<PredictMember> = geom
            .speakers
            .iter()
            .map(|(ch, p)| PredictMember { channel: *ch, pos: *p, cfg: MemberCfg::default() })
            .collect();
        let points = [geom.listener];
        let req = MapRequest {
            members: &members,
            moving: 0,
            mirror: Some(1),
            points: &points,
            plan: EqPlan::None,
            band: (35.0, 200.0),
            resolution: 4.0,
            front_only: true,
        };
        let map = bass_map(&fit, &req);
        assert_eq!(map.rough_db.len(), map.nx * map.ny);
        assert!(map.rough_db.iter().any(|v| v.is_finite()));
        assert!(map.rough_db.iter().any(|v| v.is_nan()));
        if let Some(s) = map.suggestion {
            assert!(s.predicted_db < map.current_db);
            assert!((s.dx_m.powi(2) + s.dy_m.powi(2)).sqrt() <= NEAR_M + 1e-9);
        }
        assert_eq!(geom.stereo_angle_deg(0, 1).map(|a| a.round()), Some(45.0));
        assert_eq!(describe_move(-0.3, 0.1), "10 cm away from the front wall and 30 cm toward the left wall");
        assert!((speed_of_sound(20.0) - 343.2).abs() < 0.2);
    }

    #[test]
    fn slope_angle_and_inverse_round_trip() {
        let flat = RoomDims::new(4.5, 6.0, 2.6);
        assert_eq!(flat.slope_run(), 0.0);
        assert_eq!(flat.slope_angle_deg(), 0.0);
        assert!(flat.with_slope_angle_deg(20.0, 10.0).is_none());

        // 45° slanted ceiling over 4.0 m width: 1.5 m → 5.5 m.
        let sl = RoomDims::slanted(4.0, 6.0, 1.5, 5.5, SlopeWall::Right);
        assert!((sl.slope_run() - 4.0).abs() < 1e-12);
        assert!((sl.slope_span() - 4.0).abs() < 1e-12);
        assert!((sl.slope_angle_deg() - 45.0).abs() < 1e-9);
        let sl30 = sl.with_slope_angle_deg(30.0, 10.0).unwrap();
        assert!((sl30.min_height() - 1.5).abs() < 1e-9);
        assert!((sl30.slope_angle_deg() - 30.0).abs() < 1e-9);

        // Symmetric gable: ridge FrontToBack in 4.0 m wide room → half-run 2.0 m.
        let gb = RoomDims::gable(4.0, 6.0, 1.8, 3.8, RidgeAxis::FrontToBack);
        assert!((gb.slope_run() - 2.0).abs() < 1e-12);
        assert!((gb.slope_span() - 4.0).abs() < 1e-12);
        assert!((gb.slope_angle_deg() - 45.0).abs() < 1e-9);
        let gb25 = gb.with_slope_angle_deg(25.0, 10.0).unwrap();
        assert!((gb25.min_height() - 1.8).abs() < 1e-9);
        assert!((gb25.slope_angle_deg() - 25.0).abs() < 1e-9);

        // Out-of-range angles rejected; steep angles clamped to max_height.
        assert!(gb.with_slope_angle_deg(-5.0, 10.0).is_none());
        assert!(gb.with_slope_angle_deg(80.0, 10.0).is_none());
        let steep = sl.with_slope_angle_deg(70.0, 10.0).unwrap();
        assert!((steep.max_height() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn l_u_and_double_gable_geometry_reciprocity_and_fit() {
        // 1. Geometry & JSON round-trip / backward compatibility.
        let old: RoomDims = serde_json::from_str(r#"{"width":4.5,"length":6.0,"height":2.6}"#).unwrap();
        assert_eq!(old.footprint, Footprint::Rectangle);
        assert!(old.is_rectangular());

        let l_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
            corner: CutoutCorner::BackRight,
            cut_width: 2.0,
            cut_length: 2.5,
        });
        assert!((l_room.floor_area() - (30.0 - 5.0)).abs() < 1e-9);
        assert!((l_room.volume() - 25.0 * 2.6).abs() < 1e-9);
        assert!(l_room.contains_xy(1.5, 4.5));
        assert!(!l_room.contains_xy(4.0, 4.5));
        assert!(l_room.segment_blocked_2d(2.2, 5.5, 4.5, 2.8));
        assert!(!l_room.segment_blocked_2d(1.5, 5.0, 1.5, 1.0));
        assert_eq!(l_room.inner_corners(), vec![[3.0, 3.5]]);
        let clamped = l_room.clamp(Point3::new(4.5, 5.0, 1.0), 0.1);
        assert!(l_room.contains_xy(clamped.x, clamped.y));

        let u_room = RoomDims::new(6.0, 5.0, 2.6).with_footprint(Footprint::UShape {
            side: SlopeWall::Back,
            notch_width: 2.0,
            notch_depth: 2.0,
            notch_offset: 0.0,
        });
        assert!((u_room.floor_area() - (30.0 - 4.0)).abs() < 1e-9);
        assert!(!u_room.contains_xy(3.0, 4.0));
        assert!(u_room.contains_xy(1.0, 4.0));
        assert!(u_room.contains_xy(5.0, 4.0));
        assert_eq!(u_room.inner_corners().len(), 2);

        // 4-sided DoubleGable (Attic): eave 1.4 m, flat top 2.8 m, slope_run 1.4 m -> 45° pitch!
        let attic = RoomDims::double_gable(5.0, 6.0, 1.4, 2.8, 1.4);
        assert!((attic.slope_angle_deg() - 45.0).abs() < 1e-9);
        assert!((attic.ceiling_height_at(0.0, 3.0) - 1.4).abs() < 1e-9);
        assert!((attic.ceiling_height_at(2.5, 0.0) - 1.4).abs() < 1e-9);
        assert!((attic.ceiling_height_at(2.5, 3.0) - 2.8).abs() < 1e-9);
        assert!((attic.ceiling_height_at(0.7, 3.0) - 2.1).abs() < 1e-9);
        assert!((attic.ceiling_height_at(2.5, 0.7) - 2.1).abs() < 1e-9);
        let attic30 = attic.with_slope_angle_deg(30.0, 10.0).unwrap();
        assert!((attic30.slope_angle_deg() - 30.0).abs() < 1e-6);
        let attic_r = attic.with_double_gable_run(1.0).unwrap();
        assert!((attic_r.slope_run() - 1.0).abs() < 1e-9);

        let combo = attic.with_footprint(l_room.footprint);
        let json = serde_json::to_string(&combo).unwrap();
        let back: RoomDims = serde_json::from_str(&json).unwrap();
        assert_eq!(back, combo);

        // 2. Exact acoustic reciprocity G(s, r, f) == G(r, s, f) for all new modal branches.
        let freqs = [35.0, 58.0, 92.0, 145.0];
        for (label, r, p1, p2) in [
            ("L-shape flat", l_room, Point3::new(1.1, 1.2, 1.0), Point3::new(1.4, 4.6, 1.1)),
            ("U-shape flat", u_room, Point3::new(1.0, 4.1, 1.0), Point3::new(4.9, 3.9, 1.1)),
            ("DoubleGable rect", attic, Point3::new(1.3, 1.4, 1.0), Point3::new(3.2, 4.1, 1.2)),
            ("L-shape + DoubleGable", combo, Point3::new(1.2, 1.3, 1.0), Point3::new(1.6, 4.4, 1.1)),
        ] {
            let model = ModalModel::new(r, 220.0, 0.45, 343.0);
            let s1 = model.shapes(&p1);
            let s2 = model.shapes(&p2);
            let h12 = model.transfer(&s1, &s2, &freqs);
            let h21 = model.transfer(&s2, &s1, &freqs);
            for (a, b) in h12.iter().zip(&h21) {
                assert!((*a - *b).norm() < 1e-10, "{label}: reciprocity mismatch {a:?} vs {b:?}");
                assert!(a.re.is_finite() && a.im.is_finite());
            }
        }

        // 3. Measure-tab fit() and bass_map() work accurately on L-shape and DoubleGable rooms.
        for r in [l_room, attic] {
            let mut speakers = BTreeMap::new();
            speakers.insert(0, Point3::new(1.1, 1.0, 1.0));
            speakers.insert(1, Point3::new(2.6, 1.0, 1.0));
            let geom = Geometry { room: r, listener: Point3::new(1.8, 2.8, 1.1), speakers };
            let truth = ModalModel::new(r, 260.0, 0.45, 343.0);
            let bg = crate::insights::bass_grid();
            let fine = fine_grid();
            let rcv = truth.shapes(&geom.listener);
            let measured: BTreeMap<usize, Vec<f64>> = geom
                .speakers
                .iter()
                .map(|(ch, p)| {
                    let h = truth.transfer(&truth.shapes(p), &rcv, &fine);
                    let pw: Vec<f64> =
                        h.iter().zip(&fine).map(|(v, f)| v.norm_sqr() / (1.0 + (45.0 / f).powi(4))).collect();
                    (*ch, smooth_log(&fine, &pw, &bg, 6.0))
                })
                .collect();
            let fitted = fit(&geom, &bg, &measured, 343.0).unwrap();
            assert!(fitted.residual_db < 1.2, "{r:?} residual {}", fitted.residual_db);
            let members: Vec<PredictMember> = geom
                .speakers
                .iter()
                .map(|(ch, p)| PredictMember { channel: *ch, pos: *p, cfg: MemberCfg::default() })
                .collect();
            let points = [geom.listener];
            let map = bass_map(
                &fitted,
                &MapRequest {
                    members: &members,
                    moving: 0,
                    mirror: None,
                    points: &points,
                    plan: EqPlan::None,
                    band: (35.0, 180.0),
                    resolution: 3.0,
                    front_only: false,
                },
            );
            assert!(map.rough_db.iter().any(|v| v.is_finite()));
            if !r.is_rectangular() {
                // Bottom-right corner of L-shape is inside the cutout -> NaN.
                assert!(map.rough_db[map.rough_db.len() - 1].is_nan());
            }
        }
    }

    #[test]
    fn stereo_angle_deg_handles_all_facings_without_branch_cut() {
        let room = RoomDims::new(6.0, 6.0, 2.6);
        let seat = Point3::new(3.0, 3.0, 1.1);
        let d = 2.0;
        let half = 30.0_f64.to_radians();
        for (label, fx, fy) in [
            ("front", 0.0, -1.0),
            ("back", 0.0, 1.0),
            ("left", -1.0, 0.0),
            ("right", 1.0, 0.0),
            ("diag_back_right", std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2),
        ] {
            let (lx, ly) = (fy, -fx); // perpendicular left vector
            let l = Point3::new(
                seat.x + d * (fx * half.cos() + lx * half.sin()),
                seat.y + d * (fy * half.cos() + ly * half.sin()),
                1.0,
            );
            let r = Point3::new(
                seat.x + d * (fx * half.cos() - lx * half.sin()),
                seat.y + d * (fy * half.cos() - ly * half.sin()),
                1.0,
            );
            let mut speakers = BTreeMap::new();
            speakers.insert(0, l);
            speakers.insert(1, r);
            let geom = Geometry { room, listener: seat, speakers };
            let ang = geom.stereo_angle_deg(0, 1).unwrap();
            assert!((ang - 60.0).abs() < 1e-6, "{label}: expected 60°, got {ang}°");
        }
    }

    #[test]
    fn double_gable_subrect_volume_and_area_are_exact_across_45_deg_hip_crease() {
        let attic = RoomDims::double_gable(5.0, 6.0, 1.2, 3.0, 1.8);
        let (full_v, full_s) = attic.integrate_ceiling_over_rect([0.0, 0.0, attic.width, attic.length]);
        // Partitioning [0, W] × [0, L] across sub-rectangles that cut right through the 45° hip
        // diagonals must sum to the analytic full-room volume and ceiling area to machine precision.
        let xs = [0.0, 1.1, 2.5, 3.9, 5.0];
        let ys = [0.0, 1.3, 3.0, 4.4, 6.0];
        let (mut sum_v, mut sum_s) = (0.0, 0.0);
        for wx in xs.windows(2) {
            for wy in ys.windows(2) {
                let (v, s) = attic.integrate_ceiling_over_rect([wx[0], wy[0], wx[1], wy[1]]);
                sum_v += v;
                sum_s += s;
            }
        }
        assert!((sum_v - full_v).abs() < 1e-11, "sum_v={sum_v} vs full_v={full_v}");
        assert!((sum_s - full_s).abs() < 1e-11, "sum_s={sum_s} vs full_s={full_s}");
    }

    #[test]
    fn angled_bay_outline_area_walls_and_paths() {
        // 4.5 × 6.0 m main room with a back bay: 2.4 m opening, 1.4 m front pane, 0.6 m deep.
        let room = RoomDims::new(4.5, 6.6, 2.5).with_bay(Some(Bay::new(SlopeWall::Back)));
        assert!(room.is_valid() && !room.is_rectangular());
        assert_eq!(room.main_box(), [0.0, 0.0, 4.5, 6.0]);
        let q = room.bay_outline().unwrap();
        let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        assert!(
            close(q[0], [1.05, 6.0])
                && close(q[1], [1.55, 6.6])
                && close(q[2], [2.95, 6.6])
                && close(q[3], [3.45, 6.0])
        );
        assert!((Bay::new(SlopeWall::Back).side_angle_deg() - (0.6f64).atan2(0.5).to_degrees()).abs() < 1e-9);
        // Main room plus a trapezoid.
        let area = 4.5 * 6.0 + 0.5 * (2.4 + 1.4) * 0.6;
        assert!((room.floor_area() - area).abs() < 1e-9, "{}", room.floor_area());
        assert!((room.volume() - area * 2.5).abs() < 1e-6, "{}", room.volume());
        // Eight walls, three of them glass, two of those at an angle.
        let segs = room.wall_segments();
        assert_eq!(segs.len(), 8);
        assert_eq!(segs.iter().filter(|s| s.bay).count(), 3);
        assert_eq!(segs.iter().filter(|s| s.bay && !s.is_axis()).count(), 2);
        let perim: f64 = segs.iter().map(|s| s.len()).sum();
        let side = 0.5f64.hypot(0.6);
        assert!((perim - (2.0 * 4.5 + 2.0 * 6.0 - 2.4 + 1.4 + 2.0 * side)).abs() < 1e-9);
        // Inside: the main room and the bay; outside: beside the bay.
        assert!(room.contains_xy(2.25, 6.5) && room.contains_xy(1.2, 6.1) && room.contains_xy(2.0, 3.0));
        assert!(!room.contains_xy(0.5, 6.3) && !room.contains_xy(1.1, 6.5) && !room.contains_xy(4.0, 6.3));
        // Into the bay is clear; across the corner beside it is not.
        assert!(!room.segment_blocked_2d(2.25, 3.0, 2.25, 6.5));
        assert!(room.contains_xy(1.7, 6.55) && room.segment_blocked_2d(0.3, 5.9, 1.7, 6.55));
        assert!(!room.segment_blocked_2d(0.5, 6.0, 4.0, 6.0));
        // Two re-entrant corners, where the side panes leave the wall.
        let corners = room.inner_corners();
        assert_eq!(corners.len(), 2);
        assert!(corners.iter().any(|&c| close(c, q[0])) && corners.iter().any(|&c| close(c, q[3])));
        // A ray up the middle hits the front pane.
        let (t, seg) = room.ray_hit_wall_2d(2.25, 3.0, 0.0, 1.0).unwrap();
        assert!((t - 3.6).abs() < 1e-9 && seg.bay && seg.is_axis());
        // Things stay inside.
        let p = room.clamp(Point3::new(0.4, 6.4, 1.0), 0.05);
        assert!(room.contains_xy(p.x, p.y));
    }

    #[test]
    fn bay_beside_a_cutout_and_on_every_wall() {
        // Back-right L cutout and a back bay: the bay stays on the stretch of back wall left of it.
        let room = RoomDims::new(5.0, 6.6, 2.5)
            .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2.0, cut_length: 2.0 })
            .with_bay(Some(Bay { opening: 2.0, front: 1.0, depth: 0.6, ..Bay::new(SlopeWall::Back) }));
        assert!(room.is_valid());
        assert_eq!(room.cutout_rect(), Some([3.0, 4.0, 5.0, 6.0]));
        let q = room.bay_outline().unwrap();
        assert!(q[0][0] >= 0.05 - 1e-9 && q[3][0] <= 3.0 - 0.05 + 1e-9, "{q:?}");
        let area = 5.0 * 6.0 - 4.0 + 0.5 * (2.0 + 1.0) * 0.6;
        assert!((room.floor_area() - area).abs() < 1e-9);
        assert!((room.volume() - area * 2.5).abs() < 1e-6);
        assert_eq!(room.inner_corners().len(), 3);
        // On every wall, the outline closes and the area adds up.
        for wall in SlopeWall::ALL {
            let r = RoomDims::new(5.6, 5.6, 2.5).with_bay(Some(Bay { offset: 0.4, ..Bay::new(wall) }));
            let area = 5.6 * 5.0 + 0.5 * (2.4 + 1.4) * 0.6;
            assert!((r.floor_area() - area).abs() < 1e-9, "{wall:?}");
            assert_eq!(r.wall_segments().iter().filter(|s| s.bay).count(), 3, "{wall:?}");
            let q = r.bay_outline().unwrap();
            let mid = [0.25 * (q[0][0] + q[1][0] + q[2][0] + q[3][0]), 0.25 * (q[0][1] + q[1][1] + q[2][1] + q[3][1])];
            assert!(r.contains_xy(mid[0], mid[1]), "{wall:?}");
        }
        // A bay too deep for the room is pulled back to leave 1 m of main room.
        let deep = RoomDims::new(4.0, 2.0, 2.5).with_bay(Some(Bay { depth: 3.0, ..Bay::new(SlopeWall::Back) }));
        assert!((deep.normalized().bay.unwrap().depth - 1.0).abs() < 1e-9);
    }

    #[test]
    fn bay_survives_json_and_old_files_have_none() {
        let room = RoomDims::new(4.5, 6.6, 2.5).with_bay(Some(Bay::new(SlopeWall::Back)));
        let json = serde_json::to_string(&room).unwrap();
        let back: RoomDims = serde_json::from_str(&json).unwrap();
        assert_eq!(back, room);
        let old: RoomDims = serde_json::from_str(r#"{"width":4.5,"length":6.0,"height":2.5}"#).unwrap();
        assert!(old.bay.is_none() && old.is_rectangular());
        let sparse: RoomDims = serde_json::from_str(
            r#"{"width":4.5,"length":6.6,"height":2.5,"bay":{"wall":"Back","opening":2.4,"front":1.4,"depth":0.6}}"#,
        )
        .unwrap();
        let b = sparse.bay.unwrap();
        assert!((b.head_gap - Bay::DEFAULT_HEAD_GAP_M).abs() < 1e-12 && b.glass.sill == 0.0);
    }

    #[test]
    fn bay_room_bass_modes_come_from_the_floor_mesh() {
        let main = RoomDims::new(4.5, 6.0, 2.5);
        let bay = RoomDims::new(4.5, 6.6, 2.5).with_bay(Some(Bay::new(SlopeWall::Back)));
        let m_main = ModalModel::new(main, 200.0, 0.4, 343.0);
        let m_bay = ModalModel::new(bay, 200.0, 0.4, 343.0);
        assert!(m_bay.mode_count() > 0);
        // The lowest mode along the length drops a little: the room is longer through the bay.
        let low = |m: &ModalModel| m.modes.iter().map(|m| m.omega).filter(|&w| w > 1.0).fold(f64::INFINITY, f64::min);
        let (f_main, f_bay) = (low(&m_main) / (2.0 * PI), low(&m_bay) / (2.0 * PI));
        assert!(f_bay < f_main && f_bay > 343.0 / (2.0 * 6.6) - 0.5, "{f_main} {f_bay}");
    }

    /// A room with `bay` whose main room is `main` (the bounding box grows by the bay's depth).
    fn with_bay_on(main: RoomDims, bay: Bay) -> RoomDims {
        let [dw, dl] = bay_xy(bay.wall, 0.0, bay.depth);
        RoomDims { width: main.width + dw, length: main.length + dl, bay: Some(bay), ..main }
    }

    /// Checks that the stored bay of `room` describes the outline it builds, that normalizing
    /// again changes nothing and that the floor is the main room plus the bay's trapezoid.
    fn assert_bay_matches_outline(room: RoomDims) {
        let r = room.normalized();
        assert_eq!(r.normalized(), r, "{room:?}");
        let b = r.bay.unwrap();
        let q = r.bay_outline().unwrap_or_else(|| panic!("no outline: {room:?}"));
        let along = |p: [f64; 2]| bay_xy(b.wall, p[0], p[1])[0];
        let (lo, hi, _, _) = r.bay_wall_line(&b);
        assert!((along(q[3]) - along(q[0]) - b.opening).abs() < 1e-9, "{room:?} {q:?}");
        assert!((along(q[2]) - along(q[1]) - b.front).abs() < 1e-9, "{room:?} {q:?}");
        assert!((0.5 * (along(q[0]) + along(q[3])) - 0.5 * (lo + hi) - b.offset).abs() < 1e-9, "{room:?}");
        let side = (along(q[1]) - along(q[0])).abs();
        assert!((b.depth.atan2(side).to_degrees() - b.side_angle_deg()).abs() < 1e-6, "{room:?}");
        let main = r.main_room().0.floor_area();
        let area = main + 0.5 * (b.opening + b.front) * b.depth;
        assert!((r.floor_area() - area).abs() < 1e-6, "{room:?} {} {area}", r.floor_area());
        assert!(r.volume().is_finite() && r.wall_segments().iter().filter(|s| s.bay).count() == 3, "{room:?}");
    }

    #[test]
    fn bay_beside_a_cutout_that_nearly_fills_its_wall_does_not_panic() {
        // 3 × 3 m main room with a U notch on the bay's wall: neither stretch beside the notch
        // holds the default opening.
        for wall in SlopeWall::ALL {
            let notch = Footprint::UShape { side: wall, notch_width: 1.2, notch_depth: 1.0, notch_offset: 0.5 };
            let room = with_bay_on(RoomDims::new(3.0, 3.0, 2.5).with_footprint(notch), Bay::new(wall)).normalized();
            assert!(room.is_valid(), "{wall:?}");
            assert_bay_matches_outline(room);
            let q = room.bay_outline().unwrap();
            let mid = [0.25 * (q[0][0] + q[1][0] + q[2][0] + q[3][0]), 0.25 * (q[0][1] + q[1][1] + q[2][1] + q[3][1])];
            assert!(room.contains_xy(mid[0], mid[1]), "{wall:?}");
        }
        // L cutout beside a right bay whose opening fills the 4.5 m of wall left beside it.
        let l_room = RoomDims::new(5.0, 6.5, 2.6)
            .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 1.8, cut_length: 2.0 })
            .with_bay(Some(Bay { opening: 4.45, front: 3.0, depth: 0.6, ..Bay::new(SlopeWall::Right) }));
        assert_bay_matches_outline(l_room);
        assert!((l_room.normalized().bay.unwrap().opening - 4.4).abs() < 1e-9);
        // U notch on the front wall, front bay pushed to the left end.
        let u_room = RoomDims::new(5.6, 6.2, 2.5)
            .with_footprint(Footprint::UShape {
                side: SlopeWall::Front,
                notch_width: 1.6,
                notch_depth: 1.0,
                notch_offset: -1.0,
            })
            .with_bay(Some(Bay { offset: -3.0, ..Bay::new(SlopeWall::Front) }));
        assert_bay_matches_outline(u_room);
        // Every wall, cutout and size of opening and offset.
        let mut shapes = vec![Footprint::Rectangle];
        for corner in CutoutCorner::ALL {
            shapes.push(Footprint::LShape { corner, cut_width: 1.8, cut_length: 2.0 });
        }
        for side in SlopeWall::ALL {
            for notch_offset in [-0.7, 0.0, 0.7] {
                shapes.push(Footprint::UShape { side, notch_width: 1.4, notch_depth: 1.2, notch_offset });
            }
        }
        for wall in SlopeWall::ALL {
            for &shape in &shapes {
                for opening in [0.6, 1.5, 2.4, 3.9, 4.45, 20.0] {
                    for offset in [-3.0, -1.0, -0.4, 0.0, 0.4, 1.0, 3.0] {
                        let bay = Bay { opening, offset, front: 0.6 * opening, ..Bay::new(wall) };
                        let main = RoomDims::gable(4.6, 5.2, 2.2, 3.4, RidgeAxis::FrontToBack).with_footprint(shape);
                        assert_bay_matches_outline(with_bay_on(main, bay));
                    }
                }
            }
        }
    }

    /// Ceiling height at `(x, y)` integrated along `seg` with the midpoint rule, m².
    fn numeric_wall_area(room: &RoomDims, seg: WallSegment) -> f64 {
        let n = 20_000;
        let (dx, dy) = (seg.x1 - seg.x0, seg.y1 - seg.y0);
        let sum: f64 = (0..n)
            .map(|i| {
                let t = (i as f64 + 0.5) / n as f64;
                room.ceiling_height_at(seg.x0 + t * dx, seg.y0 + t * dy)
            })
            .sum();
        sum / n as f64 * seg.len()
    }

    #[test]
    fn bay_keeps_the_main_room_ceiling_and_has_a_flat_one_of_its_own() {
        let main_rooms = [
            RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Back),
            RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Front),
            RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Left),
            RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Right),
            RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::FrontToBack),
            RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::LeftToRight),
            RoomDims::double_gable(4.5, 6.0, 2.4, 3.2, 1.0),
        ];
        for main in main_rooms {
            for wall in SlopeWall::ALL {
                let room = with_bay_on(main, Bay { offset: 0.3, ..Bay::new(wall) });
                let [ox, oy, mx1, my1] = room.main_box();
                assert!((mx1 - ox - 4.5).abs() < 1e-12 && (my1 - oy - 6.0).abs() < 1e-12);
                // Over the main room (its walls, corners and centre included) nothing changes.
                for i in 0..=18 {
                    for j in 0..=24 {
                        let (x, y) = (0.25 * i as f64, 0.25 * j as f64);
                        let (h0, h1) = (main.ceiling_height_at(x, y), room.ceiling_height_at(x + ox, y + oy));
                        assert!((h0 - h1).abs() < 1e-12, "{main:?} {wall:?} at ({x}, {y}): {h0} vs {h1}");
                        // (Off the creases, where the slope changes.)
                        let (x, y) = (x.min(4.4) + 0.013, y.min(5.9) + 0.029);
                        let (g0, g1) = (main.ceiling_gradient_at(x, y), room.ceiling_gradient_at(x + ox, y + oy));
                        assert!((g0.0 - g1.0).abs() < 1e-12 && (g0.1 - g1.1).abs() < 1e-12, "{main:?} {wall:?}");
                    }
                }
                assert!((room.min_height() - main.min_height()).abs() < 1e-12);
                assert!((room.max_height() - main.max_height()).abs() < 1e-12);
                assert!((room.slope_angle_deg() - main.slope_angle_deg()).abs() < 1e-9, "{main:?} {wall:?}");
                // The bay's ceiling is flat at the lowest height along the opening.
                let q = room.bay_outline().unwrap();
                let lowest = (0..=2000)
                    .map(|k| {
                        let t = k as f64 / 2000.0;
                        let (x, y) = (q[0][0] + t * (q[3][0] - q[0][0]), q[0][1] + t * (q[3][1] - q[0][1]));
                        main.ceiling_height_at(x - ox, y - oy)
                    })
                    .fold(f64::INFINITY, f64::min);
                for (u, v) in [(0.5, 0.1), (0.5, 0.5), (0.3, 0.9), (0.7, 0.95)] {
                    // A point `u` of the way along the opening and `v` of the way to the front.
                    let a = [q[0][0] + u * (q[3][0] - q[0][0]), q[0][1] + u * (q[3][1] - q[0][1])];
                    let f = [q[1][0] + u * (q[2][0] - q[1][0]), q[1][1] + u * (q[2][1] - q[1][1])];
                    let (x, y) = (a[0] + v * (f[0] - a[0]), a[1] + v * (f[1] - a[1]));
                    assert!(room.contains_xy(x, y));
                    assert!((room.ceiling_height_at(x, y) - lowest).abs() < 1e-9, "{main:?} {wall:?}");
                    assert_eq!(room.ceiling_gradient_at(x, y), (0.0, 0.0));
                }
                // Volume: the main room's plus the bay's floor times its height (checked on a grid).
                let bay_area = room.floor_area() - main.floor_area();
                assert!((room.volume() - (main.volume() + lowest * bay_area)).abs() < 1e-6, "{main:?} {wall:?}");
                let step = 0.01;
                let (nx, ny) = ((room.width / step).round() as usize, (room.length / step).round() as usize);
                let mut vol = 0.0;
                for i in 0..nx {
                    for j in 0..ny {
                        let (x, y) = ((i as f64 + 0.5) * step, (j as f64 + 0.5) * step);
                        if room.contains_xy(x, y) {
                            vol += room.ceiling_height_at(x, y) * step * step;
                        }
                    }
                }
                assert!((vol - room.volume()).abs() < 0.05, "{main:?} {wall:?}: {vol} vs {}", room.volume());
                // Wall areas, the bay's panes included, match the ceiling along each wall.
                for seg in room.wall_segments() {
                    let (a, n) = (room.wall_segment_area(seg), numeric_wall_area(&room, seg));
                    assert!((a - n).abs() < 1e-5 * seg.len().max(1.0), "{main:?} {wall:?} {seg:?}: {a} vs {n}");
                }
                // The ceiling's area is the main room's, the bay's and the face above the opening.
                let header = room.bay_header().map_or(0.0, |(seg, h)| room.wall_segment_area(seg) - h * seg.len());
                let ceiling = main.ceiling_area() + bay_area + header;
                assert!((room.ceiling_area() - ceiling).abs() < 1e-9, "{main:?} {wall:?}");
                // The lowest ceiling over a rectangle across the opening.
                let a = [0.5 * (q[0][0] + q[3][0]), 0.5 * (q[0][1] + q[3][1])];
                let (x0, y0, x1, y1) = (a[0] - 0.3, a[1] - 0.3, a[0] + 0.3, a[1] + 0.3);
                let mut lowest_here = f64::INFINITY;
                for i in 0..=60 {
                    for j in 0..=60 {
                        let (x, y) = (x0 + 0.01 * i as f64, y0 + 0.01 * j as f64);
                        if room.contains_xy(x, y) {
                            lowest_here = lowest_here.min(room.ceiling_height_at(x, y));
                        }
                    }
                }
                let got = room.min_ceiling_over_rect(x0, y0, x1, y1);
                assert!((got - lowest_here).abs() < 1e-9, "{main:?} {wall:?}: {got} vs {lowest_here}");
            }
        }
    }

    #[test]
    fn a_rectangle_can_lie_across_a_bay_opening() {
        // Whether the whole rectangle is on the floor (sampled on a 5 cm grid).
        let inside = |room: RoomDims, [x0, y0, x1, y1]: [f64; 4]| {
            let (nx, ny) = (((x1 - x0) / 0.05).ceil() as usize, ((y1 - y0) / 0.05).ceil() as usize);
            (0..=nx).all(|i| {
                (0..=ny).all(|j| {
                    let (x, y) = (x0 + (x1 - x0) * i as f64 / nx as f64, y0 + (y1 - y0) * j as f64 / ny as f64);
                    room.contains_xy(x, y)
                })
            })
        };
        // A 1.2 m deep box bay in the back wall of a 4.5 x 6.0 m room (x 1.05..3.45, y 6.0..7.2).
        let boxed = with_bay_on(
            RoomDims::new(4.5, 6.0, 2.6),
            Bay { opening: 2.4, front: 2.4, depth: 1.2, ..Bay::new(SlopeWall::Back) },
        );
        assert_eq!(boxed.maximal_rects().len(), 2);
        assert_eq!(boxed.bay_bars(), vec![[1.05, 0.0, 3.45, 7.2]]);
        // A 2.0 x 0.9 m sofa reaching 0.4 m into the bay stays where it is.
        assert_eq!(boxed.clamp_rect(1.25, 5.5, 2.0, 0.9), (1.25, 5.5, 2.0, 0.9));
        // One wider than the bay is moved wholly into the main room (the smaller move).
        let (x, y, w, d) = boxed.clamp_rect(1.0, 5.5, 3.0, 0.9);
        assert!((w, d) == (3.0, 0.9) && (x - 1.0).abs() < 1e-9 && (y - 5.1).abs() < 1e-9, "{x} {y} {w} {d}");
        // One wholly in the main room or wholly in the bay stays where it is.
        assert_eq!(boxed.clamp_rect(0.2, 0.3, 4.0, 1.0), (0.2, 0.3, 4.0, 1.0));
        assert_eq!(boxed.clamp_rect(1.2, 6.2, 2.0, 0.9), (1.2, 6.2, 2.0, 0.9));

        // An angled bay: across the opening within the front pane's width (x 1.55..2.95).
        let angled = with_bay_on(RoomDims::new(4.5, 6.0, 2.6), Bay::new(SlopeWall::Back));
        assert_eq!(angled.clamp_rect(1.6, 5.0, 1.3, 1.5), (1.6, 5.0, 1.3, 1.5));
        // Wider than the front pane: moved until all of it is on the floor.
        let (x, y, w, d) = angled.clamp_rect(1.2, 5.6, 2.0, 0.9);
        assert!((w, d) == (2.0, 0.9) && inside(angled, [x, y, x + w, y + d]), "{x} {y}");

        // On every wall, with and without a cutout in the way, each bar is on the floor and
        // reaches from the front pane into the main room.
        for wall in SlopeWall::ALL {
            let [w, l] = bay_xy(wall, 5.0, 6.0);
            let plain = RoomDims::new(w, l, 2.6);
            let l_cut = |corner| Footprint::LShape { corner, cut_width: 0.45 * w, cut_length: 0.4 * l };
            let rooms = [
                plain,
                plain.with_footprint(l_cut(CutoutCorner::FrontLeft)),
                plain.with_footprint(l_cut(CutoutCorner::BackRight)),
                plain.with_footprint(Footprint::UShape {
                    side: wall.opposite(),
                    notch_width: 1.0,
                    notch_depth: 1.5,
                    notch_offset: 0.3,
                }),
            ];
            for main in rooms {
                let room = with_bay_on(main, Bay::new(wall));
                let bars = room.bay_bars();
                assert!(!bars.is_empty(), "{wall:?} {main:?}");
                let [mx0, my0, mx1, my1] = room.main_box();
                for bar in bars {
                    assert!(inside(room, bar), "{wall:?} {main:?} {bar:?}");
                    // It has floor on both sides of the opening's line.
                    let (in_main, in_bay) = match wall {
                        SlopeWall::Front => (bar[3] > my0 + 0.1, bar[1] < my0 - 0.1),
                        SlopeWall::Back => (bar[1] < my1 - 0.1, bar[3] > my1 + 0.1),
                        SlopeWall::Left => (bar[2] > mx0 + 0.1, bar[0] < mx0 - 0.1),
                        SlopeWall::Right => (bar[0] < mx1 - 0.1, bar[2] > mx1 + 0.1),
                    };
                    assert!(in_main && in_bay, "{wall:?} {main:?} {bar:?}");
                }
            }
        }
        // The U notch opposite the bay's front pane: one bar stops at the notch, two run past it.
        let notched = with_bay_on(
            RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::UShape {
                side: SlopeWall::Front,
                notch_width: 0.6,
                notch_depth: 1.5,
                notch_offset: 0.0,
            }),
            Bay::new(SlopeWall::Back),
        );
        let bars = notched.bay_bars();
        assert_eq!(bars.len(), 3, "{bars:?}");
        assert!(
            bars.iter().any(|b| (b[1] - 1.5).abs() < 1e-9) && bars.iter().filter(|b| b[1].abs() < 1e-9).count() == 2
        );
    }

    #[test]
    fn bay_ceiling_planes_and_header_bound_the_room() {
        // Gable ridge running front to back over a back bay: the ceiling is higher over the middle
        // of the opening than at its ends, so there is a face above the opening.
        let room = with_bay_on(RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::FrontToBack), Bay::new(SlopeWall::Back));
        let (seg, h) = room.bay_header().unwrap();
        let q = room.bay_outline().unwrap();
        assert!((h - room.ceiling_height_at(q[1][0], q[1][1])).abs() < 1e-12);
        assert_eq!(seg.normal, [0.0, -1.0]);
        assert!(seg.signed_dist(2.25, 3.0) > 0.0);
        // Every point on the ceiling is on one of its planes, and on_ceiling accepts it.
        let planes = room.ceiling_planes();
        assert_eq!(planes.len(), 3);
        for (x, y) in [(1.0, 1.0), (2.25, 3.0), (4.0, 5.9), (2.25, 6.3), (1.6, 6.5)] {
            let p = [x, y, room.ceiling_height_at(x, y)];
            assert!(planes.iter().any(|pl| pl.signed_dist(p).abs() < 1e-9), "({x}, {y})");
            assert!(room.on_ceiling(&planes, p), "({x}, {y})");
            assert!(!room.on_ceiling(&planes, [x, y, p[2] - 0.1]), "({x}, {y})");
        }
        // No face above the opening when the ceiling is level along it.
        let level = with_bay_on(RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Back), Bay::new(SlopeWall::Back));
        assert!(level.bay_header().is_none());
        // Under a flat ceiling the bay's ceiling is the main room's plane, listed once.
        let flat = with_bay_on(RoomDims::new(4.5, 6.0, 2.5), Bay::new(SlopeWall::Left));
        assert_eq!(flat.ceiling_planes(), RoomDims::new(4.5, 6.0, 2.5).ceiling_planes());
        assert!(flat.on_ceiling(&flat.ceiling_planes(), [0.3, 3.0, 2.5]));
        // Rooms without a bay are unchanged.
        let plain = RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::FrontToBack);
        assert!(plain.bay_header().is_none() && plain.ceiling_planes().len() == 2);
    }

    #[test]
    fn angled_wall_area_under_a_double_gable_matches_integration() {
        // Angled bay panes under a double gable (the bay's flat ceiling) ...
        let room = RoomDims::double_gable(5.0, 5.0, 2.4, 3.2, 1.5).with_bay(Some(Bay {
            offset: -1.0,
            depth: 1.2,
            front: 0.6,
            ..Bay::new(SlopeWall::Back)
        }));
        for seg in room.wall_segments() {
            let (a, n) = (room.wall_segment_area(seg), numeric_wall_area(&room, seg));
            assert!((a - n).abs() < 1e-5, "{seg:?}: {a} vs {n}");
        }
        // ... and segments at an angle across the hip creases of a room without a bay.
        let attic = RoomDims::double_gable(5.0, 4.0, 2.0, 3.0, 1.2);
        for (x0, y0, x1, y1) in [(0.2, 3.8, 4.7, 0.3), (0.1, 0.4, 3.9, 3.7), (1.0, 0.1, 1.9, 3.9), (4.9, 1.0, 0.3, 2.5)]
        {
            let seg =
                WallSegment { x0, y0, x1, y1, normal: [0.0, 0.0], side: SlopeWall::Back, is_inner: true, bay: false };
            let (a, n) = (attic.wall_segment_area(seg), numeric_wall_area(&attic, seg));
            assert!((a - n).abs() < 1e-5, "{seg:?}: {a} vs {n}");
        }
    }
}
