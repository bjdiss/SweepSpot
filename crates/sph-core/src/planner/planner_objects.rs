//! Room planner objects (furniture, rugs, doors, acoustic treatment), wall panels, and seat style.

use super::Wall;
use crate::room::RoomDims;
use serde::{Deserialize, Serialize};

/// Furniture, rugs, doors, and acoustic treatment components in the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObjectKind {
    Bed,
    Desk,
    /// A sideboard, bookcase, TV stand, wardrobe…
    Cabinet,
    /// A door and the floor its swing needs.
    Door,
    /// A rug: things can stand on it; it softens floor reflections that land on it.
    Rug,
    /// A sofa or armchair: the seat may be on it, speakers keep off it.
    Sofa,
    /// Floor-to-ceiling broadband corner / boundary soffit bass trap (~42 × 42 cm).
    Soffit,
    /// Standard 5 cm (2") porous acoustic wall panel (60 × 5 × 120 cm).
    Panel5,
    /// Standard 10 cm (4") broadband porous acoustic panel (60 × 10 × 120 cm).
    Panel10,
    /// Deep 15 cm (6") broadband / upper-bass porous acoustic panel (60 × 15 × 120 cm).
    Panel15,
    /// A window in a wall: glass, maybe with drapes ([`WindowSpec`], [`crate::openings`]).
    Window,
    /// A low media unit / TV console under or near the screen; speakers can sit on top.
    TvConsole,
    /// A flat-screen TV: thin, elevated hard reflective screen (glass/acrylic) at ear/tweeter height.
    Tv,
}

impl ObjectKind {
    pub const ALL: [ObjectKind; 13] = [
        ObjectKind::Bed,
        ObjectKind::Desk,
        ObjectKind::Cabinet,
        ObjectKind::Door,
        ObjectKind::Rug,
        ObjectKind::Sofa,
        ObjectKind::Soffit,
        ObjectKind::Panel5,
        ObjectKind::Panel10,
        ObjectKind::Panel15,
        ObjectKind::Window,
        ObjectKind::TvConsole,
        ObjectKind::Tv,
    ];

    /// Display name in the current [length units](crate::units): "5 cm panel" or "2″ panel".
    pub fn name(self) -> &'static str {
        self.name_in(crate::units::imperial())
    }

    /// Display name in metric (`false`) or imperial (`true`) units. Panels are named by their
    /// nominal thickness, which is sold as 5/10/15 cm or 2/4/6 inches.
    pub const fn name_in(self, imperial: bool) -> &'static str {
        match (self, imperial) {
            (ObjectKind::Bed, _) => "Bed",
            (ObjectKind::Desk, _) => "Desk",
            (ObjectKind::Cabinet, _) => "Cabinet",
            (ObjectKind::Door, _) => "Door",
            (ObjectKind::Window, _) => "Window",
            (ObjectKind::TvConsole, _) => "TV console",
            (ObjectKind::Tv, _) => "TV",
            (ObjectKind::Rug, _) => "Rug",
            (ObjectKind::Sofa, _) => "Sofa",
            (ObjectKind::Soffit, _) => "Soffit trap",
            (ObjectKind::Panel5, false) => "5 cm panel",
            (ObjectKind::Panel10, false) => "10 cm panel",
            (ObjectKind::Panel15, false) => "15 cm panel",
            (ObjectKind::Panel5, true) => "2″ panel",
            (ObjectKind::Panel10, true) => "4″ panel",
            (ObjectKind::Panel15, true) => "6″ panel",
        }
    }

    /// Compact label drawn on the floor plan icon, in the current length units.
    pub fn short_label(self) -> &'static str {
        self.short_label_in(crate::units::imperial())
    }

    /// Compact floor plan label in metric (`false`) or imperial (`true`) units.
    pub const fn short_label_in(self, imperial: bool) -> &'static str {
        match (self, imperial) {
            (ObjectKind::Soffit, _) => "Soffit",
            (ObjectKind::Panel5, false) => "5 cm",
            (ObjectKind::Panel10, false) => "10 cm",
            (ObjectKind::Panel15, false) => "15 cm",
            (ObjectKind::Panel5, true) => "2″",
            (ObjectKind::Panel10, true) => "4″",
            (ObjectKind::Panel15, true) => "6″",
            _ => self.name_in(imperial),
        }
    }

    /// Whether this object is an acoustic treatment component (bass trap or absorber panel).
    pub const fn is_treatment(self) -> bool {
        matches!(self, ObjectKind::Soffit | ObjectKind::Panel5 | ObjectKind::Panel10 | ObjectKind::Panel15)
    }

    /// Whether this object is a wall-hung porous absorber panel (5/10/15 cm).
    pub const fn is_wall_panel(self) -> bool {
        matches!(self, ObjectKind::Panel5 | ObjectKind::Panel10 | ObjectKind::Panel15)
    }

    /// Whether it is part of a wall when flush with one: a door or a window ([`crate::openings`]).
    pub const fn is_opening(self) -> bool {
        matches!(self, ObjectKind::Door | ObjectKind::Window)
    }

    /// Nominal thickness of a 5/10/15 cm panel, m; `None` for every other kind.
    pub const fn nominal_thickness_m(self) -> Option<f64> {
        match self {
            ObjectKind::Panel5 => Some(0.05),
            ObjectKind::Panel10 => Some(0.10),
            ObjectKind::Panel15 => Some(0.15),
            _ => None,
        }
    }

    /// Closest wall-panel acoustic preset for a physical panel thickness in metres.
    pub fn wall_panel_for_thickness(thick_m: f64) -> Self {
        if thick_m < 0.075 {
            ObjectKind::Panel5
        } else if thick_m < 0.125 {
            ObjectKind::Panel10
        } else {
            ObjectKind::Panel15
        }
    }

    /// Typical size (along the room's width, along its length), m.
    pub const fn default_size(self) -> (f64, f64) {
        match self {
            ObjectKind::Bed => (1.6, 2.0),
            ObjectKind::Desk => (1.2, 0.6),
            ObjectKind::Cabinet => (1.0, 0.45),
            ObjectKind::Door => (0.9, 0.9),
            ObjectKind::Rug => (2.0, 1.4),
            ObjectKind::Sofa => (2.0, 0.9),
            ObjectKind::Soffit => (0.42, 0.42),
            ObjectKind::Panel5 => (0.60, 0.05),
            ObjectKind::Panel10 => (0.60, 0.10),
            ObjectKind::Panel15 => (0.60, 0.15),
            ObjectKind::Window => (1.2, 0.10),
            ObjectKind::TvConsole => (1.60, 0.45),
            ObjectKind::Tv => (1.45, 0.08),
        }
    }

    /// Typical height (its top above the floor), m. For a window, the top of the glass; for a TV,
    /// the top of the screen; for a door, the top of the doorway ([`crate::openings::DOOR_HEIGHT_M`]).
    pub const fn default_height(self) -> f64 {
        match self {
            ObjectKind::Bed => 0.55,
            ObjectKind::Desk => 0.75,
            ObjectKind::Cabinet => 0.9,
            ObjectKind::Door => crate::openings::DOOR_HEIGHT_M,
            ObjectKind::Rug => 0.01,
            ObjectKind::Sofa => 0.85,
            ObjectKind::Soffit => 2.40,
            ObjectKind::Panel5 | ObjectKind::Panel10 | ObjectKind::Panel15 => 1.20,
            ObjectKind::Window => 2.10,
            ObjectKind::TvConsole => 0.50,
            ObjectKind::Tv => 1.47,
        }
    }

    /// Whether its height can be set (everything except a flat rug).
    pub const fn has_height(self) -> bool {
        !matches!(self, ObjectKind::Rug)
    }

    /// Whether speakers must stay off it (everything but a rug or a window: a speaker can stand
    /// in front of a window).
    pub const fn blocks(self) -> bool {
        !matches!(self, ObjectKind::Rug | ObjectKind::Window)
    }

    /// Whether the seat must stay off it (a rug or a sofa is where you sit; a window is in the
    /// wall).
    pub const fn blocks_seat(self) -> bool {
        !matches!(self, ObjectKind::Rug | ObjectKind::Sofa | ObjectKind::Window)
    }

    /// Whether a speaker may rest on top of this object (a desk, table, sideboard, TV console, or
    /// cabinet) when its assembly bottom (`support_z`) sits at or above the object's top surface.
    pub const fn supports_speaker(self) -> bool {
        matches!(self, ObjectKind::Desk | ObjectKind::Cabinet | ObjectKind::TvConsole)
    }
}

/// What a 5/10/15 cm panel is mounted on ([`RoomObject::mount`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mount {
    /// On a wall, or standing in the room.
    #[default]
    Wall,
    /// Under the ceiling, lying flat.
    Ceiling,
}

impl Mount {
    pub const fn is_wall(&self) -> bool {
        matches!(self, Mount::Wall)
    }
}

/// A rectangular object on the floor, edges parallel to the walls.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomObject {
    pub kind: ObjectKind,
    /// Left edge (distance from the left wall), m.
    pub x: f64,
    /// Front edge (distance from the front wall), m.
    pub y: f64,
    /// Size along the room's width, m.
    pub w: f64,
    /// Size along the room's length, m.
    pub d: f64,
    /// Height of its top above the floor, m; for a wall panel, the panel's own height, bottom
    /// edge to top edge. 0 = the kind's typical height ([`RoomObject::height`]).
    #[serde(default)]
    pub h: f64,
    /// Height of a wall panel's bottom edge above the floor, m; `None` = hung at the usual
    /// height, centred near ear level ([`crate::treatment::z_bounds`]). Ignored for every other
    /// kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f64>,
    /// Air space between a wall panel and the wall it is mounted on, m; `None` = flush. The
    /// footprint stays where the panel is mounted, flush against the wall; where the panel then
    /// stands is worked out from it ([`crate::mounting::mounting`]). Ignored while the panel is
    /// not on a wall, and for every other kind. For a ceiling panel, the air space between the
    /// ceiling and the panel's top face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub air_gap: Option<f64>,
    /// A 5/10/15 cm panel hangs under the ceiling instead of on a wall: `w` and `d` are then the
    /// face seen from below, its thickness is that of its kind
    /// ([`ObjectKind::nominal_thickness_m`]) unless `thickness` is set, and `h` and `bottom` are
    /// not used. Ignored for
    /// every other kind.
    #[serde(default, skip_serializing_if = "Mount::is_wall")]
    pub mount: Mount,
    /// Thickness of a ceiling panel, m, when it is not that of its kind
    /// ([`CEILING_PANEL_THICKNESS_RANGE_M`]); `None` = the kind's nominal thickness. The kind is
    /// then the nearest of 5/10/15 cm ([`RoomObject::with_thickness`]). Ignored for every other
    /// object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// The panel type a treatment object takes its absorption from
    /// ([`crate::panel_type::PanelType::id`]); `None` = the built-in values of its kind. Ignored
    /// for every other kind, and when the layout has no such type.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::panel_type::saved_reference")]
    pub panel_type: Option<u32>,
    /// Temporarily disabled (greyed out): kept on the plan so the user can toggle it back on,
    /// but ignored by Auto-place, heatmaps, line-of-sight, reflections and 3D acoustics.
    #[serde(default)]
    pub disabled: bool,
    /// Auto-place leaves an acoustic panel where it is. Ignored for every other kind: Auto-place
    /// never moves those.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// A door stands open: its doorway is an opening into the next room instead of the leaf
    /// ([`crate::openings`]). Ignored for every other kind.
    #[serde(default)]
    pub open: bool,
    /// A door in a corner is in the side wall rather than the front or back wall
    /// ([`crate::openings::door_wall`]). Ignored for every other kind.
    #[serde(default)]
    pub side_wall: bool,
    /// A pair of doors meeting in the middle of the doorway; open, both fold flat against the
    /// wall ([`crate::openings`]). Ignored for every other kind.
    #[serde(default)]
    pub double_door: bool,
    /// A single door is hinged at the far end of its doorway instead of the end nearer a corner of
    /// the room ([`crate::openings::door_hinge`]). Ignored for every other kind.
    #[serde(default)]
    pub hinge_flip: bool,
    /// A window's glazing and drapes. Ignored for every other kind.
    #[serde(default)]
    pub window: WindowSpec,
    /// Orientation in 90° clockwise steps in top view (`0` = facing +Y / back wall, `1` = facing
    /// −X / left wall, `2` = facing −Y / front wall, `3` = facing +X / right wall).
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub facing: u8,
    /// Bottom elevation above the floor for elevated objects such as a [`ObjectKind::Tv`], m.
    /// `None` uses the kind's default ([`TV_BOTTOM_M`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_z: Option<f64>,
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

/// What hangs over a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Drapes {
    #[default]
    None,
    /// Thin curtains (about 340 g/m², 10 oz/sq yd).
    Light,
    /// Heavy, lined drapes (about 610 g/m², 18 oz/sq yd).
    Heavy,
}

impl Drapes {
    /// From its position in the order above (as the UI numbers them: `drapes as i32`).
    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => Drapes::Light,
            2 => Drapes::Heavy,
            _ => Drapes::None,
        }
    }
}

/// A window's glazing and drapes ([`crate::openings::window_material`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSpec {
    /// Double glazing (two panes with an air gap) instead of a single pane.
    pub double: bool,
    pub drapes: Drapes,
    /// The drapes are drawn across the glass (otherwise gathered at the sides).
    pub drapes_closed: bool,
    /// Height of the bottom of the glass above the floor, m (0 for a glass door).
    pub sill: f64,
}

impl WindowSpec {
    /// Single glazing, no drapes, a 0.9 m sill.
    pub const DEFAULT: Self = Self { double: false, drapes: Drapes::None, drapes_closed: false, sill: 0.9 };
}

impl Default for WindowSpec {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The largest air gap a wall panel can have behind it, m ([`RoomObject::air_gap`]).
pub const AIR_GAP_MAX_M: f64 = 0.30;

/// Thinnest and thickest a ceiling panel can be, m ([`RoomObject::thickness`]).
pub const CEILING_PANEL_THICKNESS_RANGE_M: (f64, f64) = (0.02, 0.30);

/// A ceiling panel's thickness this close to the nominal thickness of its kind is that
/// thickness, m.
const THICKNESS_SAME_M: f64 = 0.001;

/// Face of a new ceiling panel, m: short side, long side.
pub const CEILING_PANEL_SIZE_M: (f64, f64) = (0.60, 1.20);

/// Lowest and highest height an object can be given, m.
pub const OBJECT_HEIGHT_RANGE_M: (f64, f64) = (0.1, 2.6);
/// Default bottom edge height of a [`ObjectKind::Tv`] above the floor, m (clears a 0.50 m TV console).
pub const TV_BOTTOM_M: f64 = 0.65;
/// Minimum vertical screen height of a [`ObjectKind::Tv`], m.
pub const MIN_TV_HEIGHT_M: f64 = 0.20;

impl RoomObject {
    /// A `kind` of its typical size with its centre at `(cx, cy)`.
    pub fn new(kind: ObjectKind, cx: f64, cy: f64) -> Self {
        let (w, d) = kind.default_size();
        Self::sized(kind, cx - 0.5 * w, cy - 0.5 * d, w, d)
    }

    /// A `kind` with its left-front corner at `(x, y)` and size `w` × `d`, everything else as
    /// a new object has it (its kind's height, active, a closed single door).
    pub const fn sized(kind: ObjectKind, x: f64, y: f64, w: f64, d: f64) -> Self {
        Self {
            kind,
            x,
            y,
            w,
            d,
            h: 0.0,
            bottom: None,
            air_gap: None,
            mount: Mount::Wall,
            thickness: None,
            panel_type: None,
            disabled: false,
            pinned: false,
            open: false,
            side_wall: false,
            double_door: false,
            hinge_flip: false,
            window: WindowSpec::DEFAULT,
            facing: 0,
            mount_z: None,
        }
    }

    /// A `kind` panel (5/10/15 cm) under the ceiling with the centre of its face above
    /// `(cx, cy)`, its long side along the room's length (`along_length`) or its width.
    pub fn ceiling_panel(kind: ObjectKind, cx: f64, cy: f64, along_length: bool) -> Self {
        let (short, long) = CEILING_PANEL_SIZE_M;
        let (w, d) = if along_length { (short, long) } else { (long, short) };
        Self { mount: Mount::Ceiling, ..Self::sized(kind, cx - 0.5 * w, cy - 0.5 * d, w, d) }
    }

    /// Whether this is a 5/10/15 cm panel under the ceiling ([`Mount::Ceiling`]).
    pub const fn is_ceiling_panel(&self) -> bool {
        self.kind.is_wall_panel() && matches!(self.mount, Mount::Ceiling)
    }

    /// Whether this is a 5/10/15 cm panel on a wall or standing in the room (not under the
    /// ceiling).
    pub const fn is_wall_panel(&self) -> bool {
        self.kind.is_wall_panel() && !self.is_ceiling_panel()
    }

    /// The thickness set on a ceiling panel, m, kept in its range: `None` when none is set, when
    /// it is the nominal thickness of its kind, and for every other object.
    pub fn thickness_override(&self) -> Option<f64> {
        if !self.is_ceiling_panel() {
            return None;
        }
        let (lo, hi) = CEILING_PANEL_THICKNESS_RANGE_M;
        let t = self.thickness.filter(|t| t.is_finite())?.clamp(lo, hi);
        let nominal = self.kind.nominal_thickness_m()?;
        ((t - nominal).abs() > THICKNESS_SAME_M).then_some(t)
    }

    /// This ceiling panel `thickness_m` thick (kept in [`CEILING_PANEL_THICKNESS_RANGE_M`]): its
    /// kind becomes the nearest of 5/10/15 cm, and a thickness within 1 mm of that kind's is not
    /// stored. `None`, or a value that is not a number, gives the thickness of its kind. Any
    /// other object comes back without a thickness.
    pub fn with_thickness(self, thickness_m: Option<f64>) -> Self {
        let mut out = Self { thickness: None, ..self };
        if !self.is_ceiling_panel() {
            return out;
        }
        let (lo, hi) = CEILING_PANEL_THICKNESS_RANGE_M;
        let Some(t) = thickness_m.filter(|t| t.is_finite()).map(|t| t.clamp(lo, hi)) else { return out };
        out.kind = ObjectKind::wall_panel_for_thickness(t);
        let nominal = out.kind.nominal_thickness_m().unwrap_or(t);
        out.thickness = ((t - nominal).abs() > THICKNESS_SAME_M).then_some(t);
        out
    }

    /// [`RoomObject::with_thickness`] for a thickness typed in a field. In imperial the whole
    /// inches a built-in panel is sold as (2, 4 and 6 in, to the 1/1000 inch a field shows) give
    /// that panel: 5, 10 and 15 cm.
    pub fn with_typed_thickness_in(self, thickness_m: f64, imperial: bool) -> Self {
        let sold_as = |inches: f64| (thickness_m / 0.0254 - inches).abs() < 0.0005;
        let t = match () {
            () if !imperial => thickness_m,
            () if sold_as(2.0) => 0.05,
            () if sold_as(4.0) => 0.10,
            () if sold_as(6.0) => 0.15,
            () => thickness_m,
        };
        self.with_thickness(Some(t))
    }

    /// A ceiling panel's thickness as an edit field shows it ([`crate::units::small_in`]). In
    /// imperial a panel with the thickness of its kind shows the whole inches it is sold as
    /// ("2″", "4″", "6″"), as its name does.
    pub fn thickness_text_in(&self, imperial: bool) -> String {
        if imperial && self.is_ceiling_panel() && self.thickness_override().is_none() {
            return self.short_label_in(true);
        }
        crate::units::small_in(self.panel_thickness_m(), imperial)
    }

    /// [`RoomObject::thickness_text_in`] in the units of the setting.
    pub fn thickness_text(&self) -> String {
        self.thickness_text_in(crate::units::imperial())
    }

    /// The kind this object has once its footprint is `w` × `d`: a wall panel goes by its
    /// thinner side ([`ObjectKind::wall_panel_for_thickness`]); a ceiling panel and every other
    /// object keep their kind.
    pub fn kind_for_footprint(&self, w: f64, d: f64) -> ObjectKind {
        if self.is_wall_panel() {
            ObjectKind::wall_panel_for_thickness(w.min(d))
        } else {
            self.kind
        }
    }

    /// Orientation in 90° clockwise steps (`0..=3`).
    pub const fn facing_steps(&self) -> u8 {
        self.facing & 3
    }

    /// Nearest cardinal `facing` step (`0` = +Y, `1` = −X, `2` = −Y, `3` = +X) for a floor-plane vector.
    pub fn facing_for_dir(dx: f64, dy: f64) -> u8 {
        if dx.abs() > dy.abs() {
            if dx < 0.0 {
                1
            } else {
                3
            }
        } else if dy < 0.0 {
            2
        } else {
            0
        }
    }

    /// Build a [`ObjectKind::Tv`] aligned along the rear edge of an existing TV console `tc`.
    pub fn tv_above_console(tc: &Self) -> Self {
        let facing = tc.facing_steps();
        let (bw, bd) = ObjectKind::Tv.default_size();
        let (w, d) = if facing % 2 == 1 { (bd, bw) } else { (bw, bd) };
        let (tcx, tcy) = tc.centre();
        let (x, y) = match facing {
            1 => (tc.x + tc.w - w, tcy - 0.5 * d),
            2 => (tcx - 0.5 * w, tc.y + tc.d - d),
            3 => (tc.x, tcy - 0.5 * d),
            _ => (tcx - 0.5 * w, tc.y),
        };
        Self { facing, ..Self::sized(ObjectKind::Tv, x, y, w, d) }
    }

    /// Vertical `[bottom, top]` bounds of a [`ObjectKind::Tv`] in `room`, m.
    pub fn tv_z(&self, room: RoomDims) -> (f64, f64) {
        let c = self.clamped(room);
        let ceil = (room.min_ceiling_over_rect(c.x, c.y, c.x + c.w, c.y + c.d) - 0.02).max(MIN_TV_HEIGHT_M + 0.05);
        let top = c.height().min(ceil).max(MIN_TV_HEIGHT_M);
        let raw_lo = self.mount_z.filter(|v| v.is_finite()).unwrap_or(TV_BOTTOM_M);
        let lo = raw_lo.clamp(0.0, (top - MIN_TV_HEIGHT_M).max(0.0));
        (lo, top)
    }
    /// Whether this object is active (not disabled).
    pub const fn is_active(&self) -> bool {
        !self.disabled
    }

    /// Whether this object currently blocks speakers (active and its kind blocks). A ceiling
    /// panel takes up no floor.
    pub const fn blocks_speakers(&self) -> bool {
        !self.disabled && self.kind.blocks() && !self.is_ceiling_panel()
    }

    /// Whether this object blocks a speaker whose assembly bottom rests at `support_z` above the
    /// floor.
    ///
    /// A speaker resting on or above the top of a [`ObjectKind::Desk`] or [`ObjectKind::Cabinet`]
    /// (e.g. a desktop speaker with its stand disabled / on a short desktop riser, or a tower
    /// lifted onto a table/cabinet) is not blocked by that surface.
    pub fn blocks_speaker_at(&self, support_z: f64) -> bool {
        if !self.blocks_speakers() {
            return false;
        }
        if self.kind.supports_speaker() && support_z >= self.height() - super::SUPPORT_SURFACE_TOL_M {
            return false;
        }
        true
    }

    /// Whether this object currently blocks the listening seat (active and its kind blocks the
    /// seat). A ceiling panel takes up no floor.
    pub const fn blocks_seat(&self) -> bool {
        !self.disabled && self.kind.blocks_seat() && !self.is_ceiling_panel()
    }

    /// Whether this object currently blocks the listening location at ear height `seat_z`
    /// under `seat_style`.
    ///
    /// In [`SeatStyle::Head`] mode, a desk whose top is below the listener's ears does not block
    /// the head (you can sit right at or over a desk while Auto-place still keeps speakers off it).
    pub fn blocks_seat_for(&self, seat_z: f64, seat_style: SeatStyle) -> bool {
        if !self.blocks_seat() {
            return false;
        }
        if seat_style.is_head() && self.kind == ObjectKind::Desk && seat_z > self.height() {
            return false;
        }
        true
    }

    /// Height of its top above the floor, m (the kind's typical height unless set). For a wall
    /// panel, the panel's own height.
    pub fn height(&self) -> f64 {
        if self.kind.has_height() && self.h.is_finite() && self.h > 0.0 {
            self.h.clamp(OBJECT_HEIGHT_RANGE_M.0, OBJECT_HEIGHT_RANGE_M.1)
        } else {
            self.kind.default_height()
        }
    }

    pub fn centre(&self) -> (f64, f64) {
        (self.x + 0.5 * self.w, self.y + 0.5 * self.d)
    }

    /// Signed distance from `(px, py)` to the object, m: positive outside, negative inside.
    pub fn gap(&self, px: f64, py: f64) -> f64 {
        let (cx, cy) = self.centre();
        let dx = (px - cx).abs() - 0.5 * self.w;
        let dy = (py - cy).abs() - 0.5 * self.d;
        if dx > 0.0 || dy > 0.0 {
            dx.max(0.0).hypot(dy.max(0.0))
        } else {
            dx.max(dy)
        }
    }

    /// The same object kept inside `room` (shrunk only if it does not fit inside any wing).
    pub fn clamped(&self, room: RoomDims) -> Self {
        let (x, y, w, d) = room.clamp_rect(self.x, self.y, self.w, self.d);
        let max_h = room.min_ceiling_over_rect(x, y, x + w, y + d);
        let h = if self.h.is_finite() { self.h.clamp(0.0, max_h) } else { 0.0 };
        let mut out = Self { x, y, w, d, h, ..*self };
        // Only a 5/10/15 cm panel can be under the ceiling; there its height and the height it
        // hangs at on a wall mean nothing.
        if !self.kind.is_wall_panel() {
            out.mount = Mount::Wall;
        }
        if out.is_ceiling_panel() {
            out.h = 0.0;
            out.bottom = None;
        }
        // The height a panel is hung at is kept as it was set, so that it is still there after
        // the panel has been under a lower ceiling: where the panel's box is worked out the top
        // is kept under the ceiling ([`crate::treatment::z_bounds`]). A value that is not a
        // number means "not set".
        out.bottom = out.bottom.filter(|b| b.is_finite());
        if out.is_wall_panel() {
            out.bottom = out.bottom.map(|b| b.max(0.0));
        }
        // An air gap stays in its range; none, or one that is not a number, means flush.
        out.air_gap = self.air_gap.filter(|g| g.is_finite()).map(|g| g.min(AIR_GAP_MAX_M)).filter(|&g| g > 0.0);
        // Only a ceiling panel has a thickness of its own.
        if out.thickness.is_some() {
            out = out.with_thickness(out.thickness);
        }
        out.facing &= 3;
        out.mount_z =
            if out.kind == ObjectKind::Tv { out.mount_z.filter(|z| z.is_finite()).map(|z| z.max(0.0)) } else { None };
        out
    }

    /// The same object with the height a wall panel is hung at ([`RoomObject::bottom`]) brought
    /// to where its top is under the ceiling over it in `room`
    /// ([`crate::treatment::panel_bottom_limit`]): for an edit of the panel's height or size,
    /// after which the panel hangs where it is shown. Other objects, and a panel hung at the
    /// usual height, are returned as they are.
    pub fn with_bottom_under_ceiling(&self, room: RoomDims) -> Self {
        match self.bottom.filter(|b| b.is_finite() && self.is_wall_panel()) {
            Some(b) => Self { bottom: Some(b.clamp(0.0, crate::treatment::panel_bottom_limit(room, self))), ..*self },
            None => *self,
        }
    }

    /// Physical thickness of a wall panel (its thinner footprint side), m. A ceiling panel is as
    /// thick as its kind says, unless a thickness is set on it ([`RoomObject::thickness`]).
    pub fn panel_thickness_m(&self) -> f64 {
        match self.kind.nominal_thickness_m() {
            Some(t) if self.is_ceiling_panel() => self.thickness_override().unwrap_or(t),
            _ => self.w.min(self.d),
        }
    }

    /// Matching preset index (`0` = 5 cm/2″, `1` = 10 cm/4″, `2` = 15 cm/6″) when a wall panel's
    /// actual thickness matches one of the standard presets, or `None` for custom thicknesses.
    pub fn panel_thickness_preset(&self) -> Option<i32> {
        if !self.kind.is_wall_panel() {
            return None;
        }
        let thick = self.panel_thickness_m();
        const TOL_M: f64 = 0.006;
        if (thick - 0.05).abs() <= TOL_M {
            Some(0)
        } else if (thick - 0.10).abs() <= TOL_M {
            Some(1)
        } else if (thick - 0.15).abs() <= TOL_M {
            Some(2)
        } else {
            None
        }
    }

    /// Compact floor-plan label reflecting a wall panel's actual resized thickness.
    pub fn short_label(&self) -> String {
        self.short_label_in(crate::units::imperial())
    }

    /// Compact floor-plan label in metric (`false`) or imperial (`true`) units.
    pub fn short_label_in(&self, imperial: bool) -> String {
        if !self.kind.is_wall_panel() {
            return self.kind.short_label_in(imperial).to_string();
        }
        // A ceiling panel with a thickness of its own: to the millimetre or 1/1000 inch.
        if let Some(t) = self.thickness_override() {
            return crate::units::small_in(t, imperial);
        }
        let thick = self.panel_thickness_m();
        if imperial {
            let inches = (thick / 0.0254).round().max(1.0) as i64;
            if inches < 24 {
                format!("{inches}″")
            } else {
                let (ft, rem) = (inches / 12, inches % 12);
                if rem == 0 {
                    format!("{ft}′")
                } else {
                    format!("{ft}′ {rem}″")
                }
            }
        } else {
            let cm = (thick * 100.0).round().max(1.0) as i64;
            format!("{cm} cm")
        }
    }

    /// Display name reflecting a wall panel's actual resized thickness (e.g. "40 cm panel").
    pub fn display_name(&self) -> String {
        self.display_name_in(crate::units::imperial())
    }

    /// Display name in metric (`false`) or imperial (`true`) units.
    pub fn display_name_in(&self, imperial: bool) -> String {
        if !self.kind.is_wall_panel() {
            return self.kind.name_in(imperial).to_string();
        }
        if self.is_ceiling_panel() {
            return format!("{} ceiling panel", self.short_label_in(imperial));
        }
        format!("{} panel", self.short_label_in(imperial))
    }
}

/// An absorbing panel on a wall, where first reflections land.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    pub wall: Wall,
    /// Its centre along the wall, m (from the front wall on a side wall, from the left wall on
    /// the front and back walls).
    pub at: f64,
    /// Its width along the wall, m.
    pub width: f64,
    /// Optional fixed coordinate of the wall line (`x` for Left/Right, `y` for Front/Back), m.
    /// `None` means the outer bounding wall (`0`, `width`, or `length`).
    #[serde(default)]
    pub coord: Option<f64>,
}

/// Width of a panel added at a reflection point, m (covers it with room to spare for small
/// speaker moves).
pub const PANEL_WIDTH_M: f64 = 0.6;

impl Panel {
    /// Fixed wall-line coordinate (`x` for Left/Right, `y` for Front/Back) in `room`.
    pub fn wall_coord(&self, room: RoomDims) -> f64 {
        self.coord.unwrap_or(match self.wall {
            Wall::Left | Wall::Front => 0.0,
            Wall::Right => room.width,
            Wall::Back => room.length,
        })
    }

    /// Whether it covers the point `(x, y)` of `wall` (on an outer wall).
    pub fn covers(&self, wall: Wall, x: f64, y: f64) -> bool {
        let along = match wall {
            Wall::Left | Wall::Right => y,
            Wall::Front | Wall::Back => x,
        };
        self.wall == wall && (along - self.at).abs() <= 0.5 * self.width.max(0.0) + 1e-9
    }

    /// Whether it covers the point `(x, y)` on `wall` at wall line `coord` (handles inner L/U walls).
    pub fn covers_on_coord(&self, wall: Wall, coord: Option<f64>, room: RoomDims, x: f64, y: f64) -> bool {
        if !self.covers(wall, x, y) {
            return false;
        }
        match coord {
            Some(c) => (self.wall_coord(room) - c).abs() <= 0.08,
            None => true,
        }
    }

    /// The panel's two ends in room coordinates (on its wall).
    pub fn ends(&self, room: RoomDims) -> ((f64, f64), (f64, f64)) {
        let (a, b) = (self.at - 0.5 * self.width, self.at + 0.5 * self.width);
        let c = self.wall_coord(room);
        match self.wall {
            Wall::Left | Wall::Right => ((c, a), (c, b)),
            Wall::Front | Wall::Back => ((a, c), (b, c)),
        }
    }
}

/// How the listening location is drawn on the floor plan and how it interacts with desks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatStyle {
    /// Chair (1 seat) or sofa (3 / 5 seats): Auto-place keeps it clear of desks and other
    /// blocking furniture.
    #[default]
    Seat,
    /// Compact top-down head marker(s) centred on the listener's ears: may sit at or over a desk
    /// when ear height is above the desk top.
    Head,
}

impl SeatStyle {
    pub const fn index(self) -> i32 {
        match self {
            SeatStyle::Seat => 0,
            SeatStyle::Head => 1,
        }
    }

    pub const fn from_index(i: i32) -> Self {
        match i {
            1 => SeatStyle::Head,
            _ => SeatStyle::Seat,
        }
    }

    pub const fn is_head(self) -> bool {
        matches!(self, SeatStyle::Head)
    }
}

#[cfg(test)]
mod tests {
    use super::{ObjectKind, RoomObject};

    #[test]
    fn panel_names_follow_length_units() {
        assert_eq!(ObjectKind::Panel5.name_in(false), "5 cm panel");
        assert_eq!(ObjectKind::Panel10.name_in(true), "4″ panel");
        assert_eq!(ObjectKind::Panel15.short_label_in(false), "15 cm");
        assert_eq!(ObjectKind::Panel5.short_label_in(true), "2″");
        // Names without a length are the same in both systems.
        for kind in [ObjectKind::Bed, ObjectKind::Door, ObjectKind::Soffit] {
            assert_eq!(kind.name_in(false), kind.name_in(true));
            assert_eq!(kind.short_label_in(false), kind.short_label_in(true));
        }
    }

    #[test]
    fn resized_wall_panel_display_name_tracks_actual_thickness() {
        let mut p = RoomObject::new(ObjectKind::Panel15, 1.0, 1.0);
        assert_eq!(p.display_name_in(false), "15 cm panel");
        assert_eq!(p.display_name_in(true), "6″ panel");
        assert_eq!(p.panel_thickness_preset(), Some(2));

        // Wider along the wall while still 15 cm thick keeps the 15 cm preset and name.
        p.w = 1.80;
        assert_eq!(p.display_name_in(false), "15 cm panel");
        assert_eq!(p.panel_thickness_preset(), Some(2));

        // Manually resized much thicker updates display name, short label, and clears preset match.
        p.d = 0.45;
        assert_eq!(p.display_name_in(false), "45 cm panel");
        assert_eq!(p.short_label_in(false), "45 cm");
        assert_eq!(p.display_name_in(true), "18″ panel");
        assert_eq!(p.panel_thickness_preset(), None);

        // Over 100 cm stays in whole centimetres in metric, switches to feet in imperial.
        p.d = 1.20;
        assert_eq!(p.display_name_in(false), "120 cm panel");
        assert_eq!(p.short_label_in(false), "120 cm");
        assert_eq!(p.display_name_in(true), "3′ 11″ panel");
        assert_eq!(ObjectKind::wall_panel_for_thickness(0.05), ObjectKind::Panel5);
        assert_eq!(ObjectKind::wall_panel_for_thickness(0.10), ObjectKind::Panel10);
        assert_eq!(ObjectKind::wall_panel_for_thickness(0.45), ObjectKind::Panel15);
    }
}
