//! Bay window geometry, splits, outlines, and main-room coordinate mapping.

use super::{in_convex, pack_cutouts, signed_area2, Footprint, RoomDims, RoomPlane, RoomShape, SlopeWall, WallSegment};
use serde::{Deserialize, Serialize};
use std::cell::Cell;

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
pub(super) const MIN_BAY_STRETCH_M: f64 = MIN_BAY_OPENING_M + 2.0 * BAY_END_GAP_M;
/// Shortest the main room can be across the bay's wall, m.
pub(super) const MIN_MAIN_M: f64 = 1.0;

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
    pub(super) fn normalized(self, along: f64, perp: f64) -> Self {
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

/// Ceiling split parameters for one bay window.
#[derive(Clone, Copy, Debug)]
pub(super) struct OneBaySplit {
    pub(super) wall: SlopeWall,
    m: f64,
    a0: f64,
    a1: f64,
    pub(super) height: f64,
}

impl OneBaySplit {
    const LINE_TOL_M: f64 = 1e-9;

    #[inline]
    fn past_and_along(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, p] = bay_xy(self.wall, x, y);
        match self.wall {
            SlopeWall::Back | SlopeWall::Right => (p - self.m, a),
            SlopeWall::Front | SlopeWall::Left => (self.m - p, a),
        }
    }

    #[inline]
    pub(super) fn in_bay(&self, x: f64, y: f64) -> bool {
        let (past, a) = self.past_and_along(x, y);
        past > Self::LINE_TOL_M && a >= self.a0 - Self::LINE_TOL_M && a <= self.a1 + Self::LINE_TOL_M
    }

    #[inline]
    pub(super) fn on_opening(&self, x: f64, y: f64) -> bool {
        let (past, a) = self.past_and_along(x, y);
        past.abs() <= Self::LINE_TOL_M && a >= self.a0 - Self::LINE_TOL_M && a <= self.a1 + Self::LINE_TOL_M
    }

    pub(super) fn rect_reaches_bay(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
        let (p0, a0) = self.past_and_along(x0, y0);
        let (p1, a1) = self.past_and_along(x1, y1);
        p0.max(p1) > Self::LINE_TOL_M && a0.max(a1) >= self.a0 && a0.min(a1) <= self.a1
    }
}

/// How a room with one or more bays splits its ceiling ([`RoomDims::bay_split`]).
#[derive(Clone, Copy, Debug)]
pub(super) struct BaySplit {
    /// The main room as a room of its own.
    pub(super) main: RoomDims,
    /// Where the main room's origin is in the room.
    pub(super) origin: [f64; 2],
    /// Per-wall bay ceiling splits indexed by `SlopeWall::index()`.
    pub(super) bays: [Option<OneBaySplit>; 4],
}

impl BaySplit {
    #[inline]
    pub(super) fn bay_at(&self, x: f64, y: f64) -> Option<OneBaySplit> {
        self.bays.into_iter().flatten().find(|b| b.in_bay(x, y))
    }

    #[inline]
    pub(super) fn in_bay(&self, x: f64, y: f64) -> bool {
        self.bay_at(x, y).is_some()
    }

    /// Height of the main room's ceiling at `(x, y)` in the room's coordinates, m.
    pub(super) fn main_height_at(&self, x: f64, y: f64) -> f64 {
        self.main.ceiling_height_at(x - self.origin[0], y - self.origin[1])
    }

    /// Height of the ceiling at `(x, y)`, m ([`RoomDims::ceiling_height_at`]).
    #[inline]
    pub(super) fn height_at(&self, x: f64, y: f64) -> f64 {
        match self.bay_at(x, y) {
            Some(b) => b.height,
            None => self.main_height_at(x, y),
        }
    }

    /// Whether the point `p` over the floor is on the ceiling ([`RoomDims::on_ceiling`]).
    pub(super) fn on_ceiling(&self, p: [f64; 3]) -> bool {
        if (p[2] - self.height_at(p[0], p[1])).abs() <= 1e-5 {
            return true;
        }
        self.bays.into_iter().flatten().any(|b| b.on_opening(p[0], p[1]) && (p[2] - b.height).abs() <= 1e-5)
    }
}

/// A room with one or more bays, worked out once ([`RoomDims::bay_parts`]).
#[derive(Clone, Copy, Debug)]
pub(super) struct BayParts {
    /// The room these are for, as given.
    room: RoomDims,
    /// That room normalized ([`RoomDims::normalized`]).
    pub(super) norm: RoomDims,
    /// Per-wall bay outlines indexed by `SlopeWall::index()`.
    pub(super) outlines: [Option<[[f64; 2]; 4]>; 4],
    /// Main-room cutouts shifted into room coordinates (at most 5: L-corner + 4 wall notches).
    pub(super) cutouts: [[f64; 4]; 5],
    pub(super) n_cutouts: u8,
    /// How the ceiling splits between the main room and each bay.
    pub(super) split: BaySplit,
}

impl BayParts {
    #[inline]
    pub(super) fn cutout_slice(&self) -> &[[f64; 4]] {
        &self.cutouts[..self.n_cutouts as usize]
    }

    /// [`RoomDims::contains_xy`] for a point already inside the bounding box.
    #[inline]
    pub(super) fn contains_in_box(&self, x: f64, y: f64) -> bool {
        let eps = 1e-9;
        let [mx0, my0, mx1, my1] = self.norm.main_box_raw();
        if x >= mx0 - eps && x <= mx1 + eps && y >= my0 - eps && y <= my1 + eps {
            return !self
                .cutout_slice()
                .iter()
                .any(|&[cx0, cy0, cx1, cy1]| x > cx0 + eps && x < cx1 - eps && y > cy0 + eps && y < cy1 - eps);
        }
        self.outlines.into_iter().flatten().any(|q| in_convex(&q, x, y, 1e-9))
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

impl RoomDims {
    /// All active bay windows indexed by `SlopeWall::index()` (`[Front, Back, Left, Right]`).
    pub fn all_bays(&self) -> [Option<Bay>; 4] {
        let mut out = [None; 4];
        for (i, b) in self.extra_bays.into_iter().enumerate() {
            if let Some(mut b) = b {
                b.wall = SlopeWall::from_index(i);
                out[i] = Some(b);
            }
        }
        if let Some(b) = self.bay {
            out[b.wall.index()] = Some(b);
        }
        out
    }

    /// Active bay windows in canonical wall order (`Front, Back, Left, Right`).
    pub fn bays(&self) -> Vec<Bay> {
        self.all_bays().into_iter().flatten().collect()
    }

    /// The bay window on `wall`, if any.
    pub fn bay_on(&self, wall: SlopeWall) -> Option<Bay> {
        self.all_bays()[wall.index()]
    }

    /// True if at least one wall has a bay window.
    #[inline]
    pub fn has_any_bay(&self) -> bool {
        self.bay.is_some() || self.extra_bays.iter().any(Option::is_some)
    }

    /// Set or clear the bay window on `wall`, leaving bays on other walls intact and keeping
    /// `self.bay` populated whenever any bay is active.
    pub fn with_bay_on(self, wall: SlopeWall, bay: Option<Bay>) -> Self {
        let mut all = self.all_bays();
        all[wall.index()] = bay.map(|mut b| {
            b.wall = wall;
            b
        });
        self.with_bays(all)
    }

    /// Replace all per-wall bay slots canonically (`self.bay` stores the first active bay).
    pub fn with_bays(mut self, mut all: [Option<Bay>; 4]) -> Self {
        let first = self
            .bay
            .map(|b| b.wall)
            .filter(|w| all[w.index()].is_some())
            .or_else(|| SlopeWall::ALL.into_iter().find(|w| all[w.index()].is_some()));
        if let Some(fw) = first {
            self.bay = all[fw.index()].take();
            self.extra_bays = all;
        } else {
            self.bay = None;
            self.extra_bays = [None; 4];
        }
        self
    }

    /// True if the floor footprint is a simple rectangle (no cutouts, no bays).
    #[inline]
    pub fn is_rectangular(&self) -> bool {
        matches!(self.footprint, Footprint::Rectangle) && !self.has_any_notch() && !self.has_any_bay()
    }

    /// The main room, without any bays, inside the bounding box: `[x0, y0, x1, y1]` (the whole
    /// box when there are no bays). Any L or U cutouts are inside it.
    pub fn main_box(&self) -> [f64; 4] {
        match self.bay_parts() {
            Some(p) => p.norm.main_box_raw(),
            None => self.main_box_raw(),
        }
    }

    /// [`Self::main_box`] of a room already normalized.
    pub(super) fn main_box_raw(&self) -> [f64; 4] {
        let (w, l) = (self.width, self.length);
        let all = self.all_bays();
        let left = all[SlopeWall::Left.index()].map_or(0.0, |b| b.depth);
        let right = all[SlopeWall::Right.index()].map_or(0.0, |b| b.depth);
        let front = all[SlopeWall::Front.index()].map_or(0.0, |b| b.depth);
        let back = all[SlopeWall::Back.index()].map_or(0.0, |b| b.depth);
        [left, front, (w - right).max(left), (l - back).max(front)]
    }

    /// The main room of a normalized room as a room of its own (its cutouts in its own
    /// coordinates), and where its origin is in this room.
    pub(super) fn main_room(&self) -> (RoomDims, [f64; 2]) {
        let [x0, y0, x1, y1] = self.main_box_raw();
        (RoomDims { width: x1 - x0, length: y1 - y0, bay: None, extra_bays: [None; 4], ..*self }, [x0, y0])
    }

    /// The first active bay's outline, or `None` without a bay.
    pub fn bay_outline(&self) -> Option<[[f64; 2]; 4]> {
        let p = self.bay_parts()?;
        if let Some(b) = p.norm.bay {
            if let Some(q) = p.outlines[b.wall.index()] {
                return Some(q);
            }
        }
        p.outlines.into_iter().flatten().next()
    }

    /// All active bays and their 4-vertex outlines `[opening start, front start, front end, opening end]`.
    pub fn bay_outlines(&self) -> Vec<(Bay, [[f64; 2]; 4])> {
        let Some(p) = self.bay_parts() else { return Vec::new() };
        let all = p.norm.all_bays();
        SlopeWall::ALL.into_iter().filter_map(|w| Some((all[w.index()]?, p.outlines[w.index()]?))).collect()
    }

    /// The active [`Bay`] whose polygon or wall segment contains `(x, y)` (outside the main room).
    pub fn bay_for_point(&self, x: f64, y: f64) -> Option<Bay> {
        let p = self.bay_parts()?;
        let all = p.norm.all_bays();
        for w in SlopeWall::ALL {
            if let (Some(b), Some(q)) = (all[w.index()], p.outlines[w.index()]) {
                if in_convex(&q, x, y, 1e-4) {
                    return Some(b);
                }
            }
        }
        let mut best: Option<(f64, Bay)> = None;
        for w in SlopeWall::ALL {
            if let (Some(b), Some(q)) = (all[w.index()], p.outlines[w.index()]) {
                if in_convex(&q, x, y, 0.05) {
                    let cx = 0.25 * (q[0][0] + q[1][0] + q[2][0] + q[3][0]);
                    let cy = 0.25 * (q[0][1] + q[1][1] + q[2][1] + q[3][1]);
                    let d2 = (x - cx).powi(2) + (y - cy).powi(2);
                    if best.is_none_or(|(bd, _)| d2 < bd) {
                        best = Some((d2, b));
                    }
                }
            }
        }
        best.map(|(_, b)| b)
    }

    /// Outline of one bay `b` in a room already normalized.
    fn bay_outline_of(&self, b: &Bay) -> Option<[[f64; 2]; 4]> {
        let b = self.fit_bay(*b)?;
        let (lo, hi, m, e) = self.bay_wall_line(&b);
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

    /// All parts of the bay strips (and corner voids between adjacent bays) that are outside the
    /// room, as convex polygons; empty without a bay.
    pub fn bay_wings(&self) -> Vec<[[f64; 2]; 4]> {
        let Some(p) = self.bay_parts() else { return Vec::new() };
        let r = p.norm;
        let [mx0, my0, mx1, my1] = r.main_box_raw();
        let mut out = Vec::new();
        for (b, q) in self.bay_outlines() {
            let (lo, hi, m, e) = r.bay_wall_line(&b);
            let xy = |a: f64, p: f64| bay_xy(b.wall, a, p);
            for w in [[xy(lo, m), q[0], q[1], xy(lo, e)], [q[3], xy(hi, m), xy(hi, e), q[2]]] {
                if signed_area2(&w).abs() > 1e-9 {
                    out.push(w);
                }
            }
        }
        // Corner void boxes when two adjacent walls both carry a bay.
        for [x0, y0, x1, y1] in
            [[0.0, 0.0, mx0, my0], [mx1, 0.0, r.width, my0], [0.0, my1, mx0, r.length], [mx1, my1, r.width, r.length]]
        {
            if x1 - x0 > 1e-6 && y1 - y0 > 1e-6 {
                out.push([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
            }
        }
        out
    }

    /// How the ceiling of a room with bay(s) is made up (`None` without any bay).
    pub(super) fn bay_split(&self) -> Option<BaySplit> {
        self.bay_parts().map(|p| p.split)
    }

    /// The normalized room, bay outlines, shifted cutouts, and ceiling splits (`None` without any
    /// bay), cached per-thread for fast ray tracing.
    pub(super) fn bay_parts(&self) -> Option<BayParts> {
        if !self.has_any_bay() {
            return None;
        }
        thread_local! {
            static LAST: Cell<Option<BayParts>> = const { Cell::new(None) };
        }
        LAST.with(|last| {
            if let Some(p) = last.get().filter(|p| p.room == *self || p.norm == *self) {
                return Some(p);
            }
            let norm = self.normalized();
            let (main, [ox, oy]) = norm.main_room();
            let shifted_cuts: Vec<[f64; 4]> = super::multi::main_cutout_rects(&main)
                .into_iter()
                .map(|[x0, y0, x1, y1]| [x0 + ox, y0 + oy, x1 + ox, y1 + oy])
                .collect();
            let (cutouts, n_cutouts) = pack_cutouts(&shifted_cuts);
            let mut outlines = [None; 4];
            let all = norm.all_bays();
            for w in SlopeWall::ALL {
                if let Some(b) = all[w.index()] {
                    outlines[w.index()] = norm.bay_outline_of(&b);
                }
            }
            let p = BayParts { room: *self, norm, outlines, cutouts, n_cutouts, split: norm.bay_split_normalized()? };
            last.set(Some(p));
            Some(p)
        })
    }

    /// [`Self::bay_split`] of a room already normalized.
    pub(super) fn bay_split_normalized(&self) -> Option<BaySplit> {
        if !self.has_any_bay() {
            return None;
        }
        let (main, origin) = self.main_room();
        let all = self.all_bays();
        let mut bays = [None; 4];
        for w in SlopeWall::ALL {
            let Some(b) = all[w.index()] else { continue };
            let (lo, hi, m, _) = self.bay_wall_line(&b);
            let a0 = 0.5 * (lo + hi) + b.offset - 0.5 * b.opening;
            let a1 = a0 + b.opening;
            let ([x0, y0], [x1, y1]) = (bay_xy(b.wall, a0, m), bay_xy(b.wall, a1, m));
            let h0 = main.ceiling_height_at(x0 - origin[0], y0 - origin[1]);
            let h1 = main.ceiling_height_at(x1 - origin[0], y1 - origin[1]);
            bays[w.index()] = Some(OneBaySplit { wall: b.wall, m, a0, a1, height: h0.min(h1) });
        }
        Some(BaySplit { main, origin, bays })
    }

    /// Area of the vertical face above one bay's opening, between its flat ceiling and the main
    /// room's ceiling, m².
    pub(super) fn one_bay_header_area(main: &RoomDims, origin: [f64; 2], s: &OneBaySplit) -> f64 {
        let ([x0, y0], [x1, y1]) = (bay_xy(s.wall, s.a0, s.m), bay_xy(s.wall, s.a1, s.m));
        let [ox, oy] = origin;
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
        (main.wall_segment_area(seg) - s.height * (s.a1 - s.a0)).max(0.0)
    }

    /// Vertical header faces above all bay openings whose flat ceiling sits below the main room's
    /// ceiling.
    pub fn bay_headers(&self) -> Vec<(WallSegment, f64)> {
        let Some(split) = self.bay_split() else { return Vec::new() };
        let mut out = Vec::new();
        for s in split.bays.into_iter().flatten() {
            if Self::one_bay_header_area(&split.main, split.origin, &s) < 1e-9 {
                continue;
            }
            let (a, b) = match s.wall {
                SlopeWall::Front | SlopeWall::Right => (s.a0, s.a1),
                SlopeWall::Back | SlopeWall::Left => (s.a1, s.a0),
            };
            let ([x0, y0], [x1, y1]) = (bay_xy(s.wall, a, s.m), bay_xy(s.wall, b, s.m));
            let len = (x1 - x0).hypot(y1 - y0);
            let normal = [-(y1 - y0) / len, (x1 - x0) / len];
            out.push((WallSegment { x0, y0, x1, y1, normal, side: s.wall, is_inner: true, bay: false }, s.height));
        }
        out
    }

    /// First bay header face, if any (compatibility helper; prefer [`Self::bay_headers`] for
    /// multi-bay rooms).
    pub fn bay_header(&self) -> Option<(WallSegment, f64)> {
        self.bay_headers().into_iter().next()
    }

    /// Whether the point `p`, on one of `planes` (this room's [`Self::ceiling_planes`]), is on the
    /// ceiling itself: over the floor and not above another part of the ceiling.
    pub fn on_ceiling(&self, planes: &[RoomPlane], p: [f64; 3]) -> bool {
        RoomShape::new(*self).on_ceiling(planes, p)
    }

    /// The bay's wall line in a room whose bay depth and footprint are already normalized:
    /// `(lo, hi, m, e)`: the main room's wall runs from `lo` to `hi` along the wall at `m` across
    /// it, and the bay's front pane is at `e` across it.
    pub(super) fn bay_wall_line(&self, b: &Bay) -> (f64, f64, f64, f64) {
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
    pub(super) fn fit_bay(&self, b: Bay) -> Option<Bay> {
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

    /// The stretch of the main room's wall that the bay on `wall` sits on, `(start, end)` along
    /// its wall, and the middle of the main room's whole wall there; `None` if no bay is on `wall`.
    pub fn bay_stretch_for(&self, wall: SlopeWall) -> Option<((f64, f64), f64)> {
        let r = self.bay_parts()?.norm;
        let b = r.bay_on(wall)?;
        let (lo, hi, _, _) = r.bay_wall_line(&b);
        Some((r.bay_stretch_of(&b)?, 0.5 * (lo + hi)))
    }

    /// The stretch of the main room's wall that the primary bay sits on.
    pub fn bay_stretch(&self) -> Option<((f64, f64), f64)> {
        let r = self.bay_parts()?.norm;
        let b = r.bay?;
        let (lo, hi, _, _) = r.bay_wall_line(&b);
        Some((r.bay_stretch_of(&b)?, 0.5 * (lo + hi)))
    }

    /// The stretch of the main room's wall that `b` sits on, in a room whose bay depths and
    /// footprint are already normalized ([`Self::fit_bay`]).
    fn bay_stretch_of(&self, b: &Bay) -> Option<(f64, f64)> {
        let (lo, hi, m, _) = self.bay_wall_line(b);
        let (main, [ox, oy]) = self.main_room();
        let mut blocked = Vec::new();
        for [cx0, cy0, cx1, cy1] in
            super::multi::main_cutout_rects(&main).into_iter().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy])
        {
            let (touch, c0, c1) = match b.wall {
                SlopeWall::Front => ((cy0 - m).abs() < 1e-6, cx0, cx1),
                SlopeWall::Back => ((cy1 - m).abs() < 1e-6, cx0, cx1),
                SlopeWall::Left => ((cx0 - m).abs() < 1e-6, cy0, cy1),
                SlopeWall::Right => ((cx1 - m).abs() < 1e-6, cy0, cy1),
            };
            if touch {
                blocked.push((c0, c1));
            }
        }
        let parts = super::multi::subtract_wall_intervals(lo, hi, &blocked, MIN_BAY_STRETCH_M);
        let mid = 0.5 * (lo + hi);
        let c = mid + b.offset;
        let (want0, want1) = (c - 0.5 * b.opening, c + 0.5 * b.opening);
        let overlap = |&(p0, p1): &(f64, f64)| (want1.min(p1) - want0.max(p0)).max(0.0);
        let key = |s: &(f64, f64)| {
            let d = (0.5 * (s.0 + s.1) - c).abs();
            (overlap(s), -d, (0.5 * (s.0 + s.1) - mid) * b.offset.signum())
        };
        parts.into_iter().max_by(|x, y| {
            let (kx, ky) = (key(x), key(y));
            kx.0.total_cmp(&ky.0).then(kx.1.total_cmp(&ky.1)).then(kx.2.total_cmp(&ky.2))
        })
    }

    /// The main room's rectangles `rects` (in its own coordinates) moved into this normalized
    /// room, plus the front-pane core rectangle inside each active bay.
    pub(super) fn with_bay_core(&self, rects: Vec<[f64; 4]>) -> Vec<[f64; 4]> {
        let [ox, oy, ..] = self.main_box_raw();
        let mut out: Vec<[f64; 4]> = rects.into_iter().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy]).collect();
        for (b, q) in self.bay_outlines() {
            let (xs, ys) = ([q[1][0], q[2][0], q[0][0], q[3][0]], [q[1][1], q[2][1], q[0][1], q[3][1]]);
            let core = match b.wall {
                SlopeWall::Front | SlopeWall::Back => {
                    [xs[0].min(xs[1]), ys[0].min(ys[2]), xs[0].max(xs[1]), ys[0].max(ys[2])]
                }
                SlopeWall::Left | SlopeWall::Right => {
                    [xs[0].min(xs[2]), ys[0].min(ys[1]), xs[0].max(xs[2]), ys[0].max(ys[1])]
                }
            };
            if core[2] - core[0] > 1e-3 && core[3] - core[1] > 1e-3 {
                out.push(core);
            }
        }
        out
    }

    /// Rectangles that cross each active bay's opening back into the main room.
    pub(super) fn bay_bars(&self) -> Vec<[f64; 4]> {
        let r = self.normalized();
        let [mx0, my0, mx1, my1] = r.main_box_raw();
        let cuts = r.cutout_rects();
        let mut out = Vec::new();
        for (b, q) in r.bay_outlines() {
            let ap = |x: f64, y: f64| bay_xy(b.wall, x, y);
            let ([_, m], [f0, e], [f1, _]) = (ap(q[0][0], q[0][1]), ap(q[1][0], q[1][1]), ap(q[2][0], q[2][1]));
            let far = match b.wall {
                SlopeWall::Front => my1,
                SlopeWall::Back => my0,
                SlopeWall::Left => mx1,
                SlopeWall::Right => mx0,
            };
            let mut spans = vec![(f0, f1, far)];
            for &[cx0, cy0, cx1, cy1] in &cuts {
                let ([c0, p0], [c1, p1]) = (ap(cx0, cy0), ap(cx1, cy1));
                let mut next = Vec::with_capacity(spans.len() + 2);
                for (s0, s1, sfar) in spans {
                    if c0 < s1 - 1e-6 && c1 > s0 + 1e-6 {
                        let near = if (p0 - m).abs() < (p1 - m).abs() { p0 } else { p1 };
                        let closer = if (near - m).abs() < (sfar - m).abs() { near } else { sfar };
                        next.push((s0, s1, closer));
                        if c0 > s0 + 1e-3 {
                            next.push((s0, c0.min(s1), sfar));
                        }
                        if c1 < s1 - 1e-3 {
                            next.push((c1.max(s0), s1, sfar));
                        }
                    } else {
                        next.push((s0, s1, sfar));
                    }
                }
                spans = next;
            }
            for (a0, a1, p) in spans {
                if a1 - a0 > 1e-3 && (p - e).abs() > 1e-3 {
                    let ([x0, y0], [x1, y1]) = (bay_xy(b.wall, a0, p.min(e)), bay_xy(b.wall, a1, p.max(e)));
                    out.push([x0, y0, x1, y1]);
                }
            }
        }
        out
    }
}
