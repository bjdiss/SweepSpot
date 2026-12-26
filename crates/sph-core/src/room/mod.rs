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

mod bay;
mod ceiling;
mod fit;
mod modal;
mod multi;
mod polygon;
mod polygon_clamp;
mod polygon_ops;
mod shape;
mod validate;
mod volume;

#[cfg(test)]
mod tests;

pub use bay::{
    bay_xy, Bay, BAY_END_GAP_M, BAY_OPENING_MARGIN_M, MAX_BAY_DEPTH_M, MAX_BAY_HEAD_GAP_M, MAX_BAY_SILL_M,
    MIN_BAY_DEPTH_M, MIN_BAY_FRONT_M, MIN_BAY_OPENING_M,
};
pub use fit::{
    bass_map, describe_move, fit, fit_in_band, speed_of_sound, BassMap, Geometry, MapRequest, PredictMember, RoomFit,
    Suggestion, FIT_BAND, NEAR_M,
};
pub use modal::{mode_damping_factor, ModalModel, BOUNDARY_ABSORPTION_SHARE};
pub use polygon::{RoomPolygon, MAX_POLY_VERTS, MIN_POLY_AREA_M2, MIN_POLY_EDGE_M};
pub use polygon_ops::VertexSnap;
pub use shape::{ray_hit_walls_2d, FloorBlockers, RoomShape, WallSegment};

use bay::{BayParts, MIN_MAIN_M};
use modal::{fine_grid, smooth_db, smooth_log};
use shape::{in_convex, pack_cutouts, signed_area2};

use serde::{Deserialize, Serialize};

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
#[allow(clippy::large_enum_variant)]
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
    /// General simple closed 2D polygon room (cut corners, 45° / angled walls, custom floor plans).
    Polygon(RoomPolygon),
}

/// A rectangular recess (notch) cut into one outer wall of the main room.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallNotch {
    /// Width parallel to the wall, m.
    pub width: f64,
    /// Depth cutting inward from the wall, m.
    pub depth: f64,
    /// Centre shift along the wall from its midpoint, m (0 = centred; positive toward right on
    /// front/back walls, toward back on left/right walls).
    #[serde(default)]
    pub offset: f64,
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
    /// Additional rectangular wall notches on walls `[Front, Back, Left, Right]` (at most one per wall).
    #[serde(default)]
    pub extra_notches: [Option<WallNotch>; 4],
    /// Primary bay window reaching out through one wall, inside the bounding box (none in older files).
    #[serde(default)]
    pub bay: Option<Bay>,
    /// Additional bay windows on other walls `[Front, Back, Left, Right]` (at most one per wall).
    #[serde(default)]
    pub extra_bays: [Option<Bay>; 4],
}

impl RoomDims {
    /// A rectangular room with a flat ceiling.
    pub const fn new(width: f64, length: f64, height: f64) -> Self {
        Self {
            width,
            length,
            height,
            ceiling: Ceiling::Flat,
            footprint: Footprint::Rectangle,
            extra_notches: [None; 4],
            bay: None,
            extra_bays: [None; 4],
        }
    }

    /// A room with a single-slope ceiling from `low_height` up to `high_height` at `high_wall`.
    pub const fn slanted(width: f64, length: f64, low_height: f64, high_height: f64, high_wall: SlopeWall) -> Self {
        Self {
            width,
            length,
            height: low_height,
            ceiling: Ceiling::Slanted { high_wall, high_height },
            footprint: Footprint::Rectangle,
            extra_notches: [None; 4],
            bay: None,
            extra_bays: [None; 4],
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
            extra_notches: [None; 4],
            bay: None,
            extra_bays: [None; 4],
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
            extra_notches: [None; 4],
            bay: None,
            extra_bays: [None; 4],
        }
    }

    /// Return a copy with a different [`Footprint`].
    pub const fn with_footprint(mut self, footprint: Footprint) -> Self {
        self.footprint = footprint;
        self
    }

    /// Return a copy with one [`Bay`] (clearing any extra bays) or no bays.
    pub const fn with_bay(mut self, bay: Option<Bay>) -> Self {
        self.bay = bay;
        self.extra_bays = [None; 4];
        self
    }

    /// Return a copy preserving `src`'s footprint, wall notches, and bay windows.
    pub const fn with_shape_from(mut self, src: RoomDims) -> Self {
        self.footprint = src.footprint;
        self.extra_notches = src.extra_notches;
        self.bay = src.bay;
        self.extra_bays = src.extra_bays;
        self
    }

    /// Return a copy with a different [`Ceiling`].
    pub const fn with_ceiling(mut self, ceiling: Ceiling) -> Self {
        self.ceiling = ceiling;
        self
    }

    /// True if this room uses a custom polygon floor plan ([`Footprint::Polygon`]).
    #[inline]
    pub const fn is_polygon(&self) -> bool {
        matches!(self.footprint, Footprint::Polygon(_))
    }

    /// The custom polygon floor plan, if this room uses [`Footprint::Polygon`].
    #[inline]
    pub const fn custom_polygon(&self) -> Option<&RoomPolygon> {
        match &self.footprint {
            Footprint::Polygon(p) => Some(p),
            _ => None,
        }
    }

    /// All active wall notches indexed by `SlopeWall::index()` (`[Front, Back, Left, Right]`).
    pub fn all_notches(&self) -> [Option<WallNotch>; 4] {
        if self.is_polygon() {
            return [None; 4];
        }
        let mut out = self.extra_notches;
        if let Footprint::UShape { side, notch_width, notch_depth, notch_offset } = self.footprint {
            out[side.index()] = Some(WallNotch { width: notch_width, depth: notch_depth, offset: notch_offset });
        }
        out
    }

    /// The wall notch on `wall`, if any.
    pub fn notch_on(&self, wall: SlopeWall) -> Option<WallNotch> {
        self.all_notches()[wall.index()]
    }

    /// True if at least one wall has a notch.
    pub fn has_any_notch(&self) -> bool {
        self.all_notches().iter().any(Option::is_some)
    }

    /// Set or clear the notch on `wall`, keeping all other walls' notches intact and syncing
    /// `Footprint::UShape` canonically.
    pub fn with_notch_on(mut self, wall: SlopeWall, notch: Option<WallNotch>) -> Self {
        let mut all = self.all_notches();
        all[wall.index()] = notch;
        match self.footprint {
            Footprint::Polygon(_) => {
                self.extra_notches = [None; 4];
            }
            Footprint::LShape { .. } => {
                self.extra_notches = all;
            }
            Footprint::Rectangle | Footprint::UShape { .. } => {
                let primary_wall = match self.footprint {
                    Footprint::UShape { side, .. } if all[side.index()].is_some() => Some(side),
                    _ if all[wall.index()].is_some() => Some(wall),
                    _ => SlopeWall::ALL.into_iter().find(|w| all[w.index()].is_some()),
                };
                if let Some(pw) = primary_wall {
                    let pn = all[pw.index()].unwrap();
                    self.footprint = Footprint::UShape {
                        side: pw,
                        notch_width: pn.width,
                        notch_depth: pn.depth,
                        notch_offset: pn.offset,
                    };
                    all[pw.index()] = None;
                    self.extra_notches = all;
                } else {
                    self.footprint = Footprint::Rectangle;
                    self.extra_notches = [None; 4];
                }
            }
        }
        self
    }
}
