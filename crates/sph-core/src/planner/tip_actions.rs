//! Structured spotlights, 1-click actions, and payoff score estimation for Room planner tips.

use super::*;
use crate::channels::Role;
use crate::room::{RoomDims, SlopeWall, WallSegment};

/// A visual segment drawn on the floor plan when hovering a tip (e.g., blocked sightline,
/// reflection bounce leg, or preview move arrow).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipSegment {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// When true, draws an arrowhead at `(x2, y2)` to preview a recommended move.
    pub arrow: bool,
}

impl TipSegment {
    pub const fn line(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Self { x1, y1, x2, y2, arrow: false }
    }

    pub const fn arrow(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Self { x1, y1, x2, y2, arrow: true }
    }
}

/// Visual spotlight targets rendered on the floor plan and/or Bass-at-seat chart while a user
/// hovers a [`Tip`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TipSpotlight {
    /// Highlight the listening seat (item 0).
    pub seat: bool,
    /// Highlight specific speakers (indices into `Layout::speakers`).
    pub speakers: Vec<usize>,
    /// Highlight specific objects (indices into `Layout::objects`).
    pub objects: Vec<usize>,
    /// Optional target/problem point on the floor plan, m.
    pub point: Option<(f64, f64)>,
    /// Optional line/arrow segments on the floor plan, m.
    pub segments: Vec<TipSegment>,
    /// Optional frequency in Hz to highlight on the Bass-at-seat chart (20–250 Hz).
    pub freq_hz: Option<f64>,
    /// Short caption shown near the spotlight point or chart frequency marker.
    pub badge: String,
}

impl TipSpotlight {
    pub fn is_empty(&self) -> bool {
        !self.seat
            && self.speakers.is_empty()
            && self.objects.is_empty()
            && self.point.is_none()
            && self.segments.is_empty()
            && self.freq_hz.is_none()
    }
}

/// One-click action attached to a [`Tip`].
#[derive(Clone, Debug, PartialEq)]
pub enum TipAction {
    /// Smoothly move the listening seat to `(x, y)` m.
    MoveSeat { x: f64, y: f64, label: String },
    /// Smoothly move one or more speakers `(speaker_idx, x, y)` m.
    MoveSpeakers { moves: Vec<(usize, f64, f64)>, label: String },
    /// Swap Left and Right speaker roles when channels are reversed.
    SwapLeftRight,
    /// Turn a subwoofer driver away from a tight wall or pull it clear.
    FixSubClearance { speaker: usize, facing: Option<Wall>, pos: Option<(f64, f64)>, label: String },
    /// Place a 10 cm wall panel at a specific first-reflection point.
    PlaceWallPanel { speaker: usize, wall: Wall, coord: Option<f64>, x: f64, y: f64, z: f64 },
    /// Place a ceiling panel over a specific ceiling first-reflection point.
    PlaceCeilingPanel(CeilingReflection),
    /// Slide an existing rug to cover the front speakers' floor reflection points.
    MoveRug { object: usize, x: f64, y: f64 },
    /// Add a main speaker or subwoofer.
    AddSpeaker { is_sub: bool, label: String },
    /// Add a room object or acoustic treatment piece (rug, soffit bass trap, wall panel…).
    AddObject { kind: ObjectKind, label: String },
    /// Place 10 cm wall panels at all untreated strong early side-wall reflections.
    TreatReflections,
    /// Switch the floor-plan map to Best Seat (`0`).
    ShowBestSeatMap,
    /// Focus a speaker and switch the floor-plan map to Speaker Spot (`1`).
    ShowSpeakerMap { speaker: usize },
    /// Switch the floor-plan map to Standing Waves at `freq_hz` (`2`).
    ShowStandingWave { freq_hz: f64 },
    /// Select a room object (and optionally open Properties).
    SelectObject { object: usize, open_props: bool, label: String },
    /// Select a speaker (and optionally open Properties).
    SelectSpeaker { speaker: usize, open_props: bool, label: String },
    /// Jump directly to the Equalisation workspace (synced with Room planner).
    OpenEq,
}

impl TipAction {
    /// Short button text displayed on the tip row's action pill.
    pub fn button_label(&self) -> String {
        match self {
            Self::MoveSeat { label, .. }
            | Self::MoveSpeakers { label, .. }
            | Self::FixSubClearance { label, .. }
            | Self::AddSpeaker { label, .. }
            | Self::AddObject { label, .. }
            | Self::SelectObject { label, .. }
            | Self::SelectSpeaker { label, .. } => label.clone(),
            Self::SwapLeftRight => "Swap L ↔ R".to_string(),
            Self::PlaceWallPanel { .. } | Self::PlaceCeilingPanel(_) => "Place panel".to_string(),
            Self::MoveRug { .. } => "Move rug".to_string(),
            Self::TreatReflections => "Treat reflections".to_string(),
            Self::ShowBestSeatMap => "Best seat map".to_string(),
            Self::ShowSpeakerMap { .. } => "Speaker map".to_string(),
            Self::ShowStandingWave { freq_hz } => format!("See {:.0} Hz wave", freq_hz.clamp(20.0, 200.0)),
            Self::OpenEq => "Cut in EQ →".to_string(),
        }
    }

    /// Plain-language tooltip explaining what clicking the action button does.
    pub fn button_tip(&self) -> String {
        match self {
            Self::MoveSeat { .. } => "Move the listening seat here (Ctrl+Z to undo)".to_string(),
            Self::MoveSpeakers { .. } => "Move speaker(s) to this improved position (Ctrl+Z to undo)".to_string(),
            Self::SwapLeftRight => "Swap the Left and Right speaker channels (Ctrl+Z to undo)".to_string(),
            Self::FixSubClearance { facing: Some(_), .. } => {
                "Rotate the subwoofer so its driver faces into the room (Ctrl+Z to undo)".to_string()
            }
            Self::FixSubClearance { .. } => {
                "Pull the subwoofer clear of the wall for unrestricted output (Ctrl+Z to undo)".to_string()
            }
            Self::PlaceWallPanel { .. } => {
                "Place a 10 cm wall panel at this reflection marker (Ctrl+Z to undo)".to_string()
            }
            Self::PlaceCeilingPanel(_) => {
                "Place a ceiling panel at this reflection marker (Ctrl+Z to undo)".to_string()
            }
            Self::MoveRug { .. } => {
                "Slide the rug under the front speakers' floor reflection points (Ctrl+Z to undo)".to_string()
            }
            Self::AddSpeaker { is_sub: true, .. } => "Add a subwoofer to the room plan (Ctrl+Z to undo)".to_string(),
            Self::AddSpeaker { is_sub: false, .. } => {
                "Add a main speaker to the room plan (Ctrl+Z to undo)".to_string()
            }
            Self::AddObject { kind, .. } => {
                format!("Add a {} to the room plan (Ctrl+Z to undo)", kind.name().to_lowercase())
            }
            Self::TreatReflections => {
                "Place 10 cm wall panels at all untreated strong early reflection points (Ctrl+Z to undo)".to_string()
            }
            Self::ShowBestSeatMap => "Switch the heatmap to Best seat to see where bass is smoothest".to_string(),
            Self::ShowSpeakerMap { .. } => "Select this speaker and switch the heatmap to Speaker spot".to_string(),
            Self::ShowStandingWave { freq_hz } => {
                format!("Switch the heatmap to Standing waves at {:.0} Hz", freq_hz.clamp(20.0, 200.0))
            }
            Self::SelectObject { open_props: true, .. } => "Select this item and open Properties".to_string(),
            Self::SelectObject { open_props: false, .. } => "Select this item on the floor plan".to_string(),
            Self::SelectSpeaker { open_props: true, .. } => "Select this speaker and open Properties".to_string(),
            Self::SelectSpeaker { open_props: false, .. } => "Select this speaker on the floor plan".to_string(),
            Self::OpenEq => "Open Equalisation (Ctrl+4) synced to this room to trim room-mode peaks".to_string(),
        }
    }

    /// True if executing this action modifies the room layout (so a score delta can be previewed).
    pub fn mutates_layout(&self) -> bool {
        matches!(
            self,
            Self::MoveSeat { .. }
                | Self::MoveSpeakers { .. }
                | Self::SwapLeftRight
                | Self::FixSubClearance { .. }
                | Self::PlaceWallPanel { .. }
                | Self::PlaceCeilingPanel(_)
                | Self::MoveRug { .. }
                | Self::AddSpeaker { is_sub: true, .. }
                | Self::AddObject { .. }
                | Self::TreatReflections
        )
    }
}

/// Inward unit normal `(nx, ny)` pointing into the room from `wall`.
pub(super) const fn wall_inward(wall: Wall) -> (f64, f64) {
    match wall {
        Wall::Left => (1.0, 0.0),
        Wall::Right => (-1.0, 0.0),
        Wall::Front => (0.0, 1.0),
        Wall::Back => (0.0, -1.0),
    }
}

fn reflection_wall_segment(walls: &[WallSegment], wall: Wall, x: f64, y: f64) -> Option<WallSegment> {
    let side = match wall {
        Wall::Left => SlopeWall::Left,
        Wall::Right => SlopeWall::Right,
        Wall::Front => SlopeWall::Front,
        Wall::Back => SlopeWall::Back,
    };
    walls
        .iter()
        .filter(|s| s.side == side && s.contains_xy(x, y, 0.03))
        .min_by(|a, b| a.dist_xy(x, y).total_cmp(&b.dist_xy(x, y)))
        .copied()
}

/// Whether a wall panel can be placed at `(wall_x, wall_y)` on `wall`, and its inner-wall
/// coordinate (if on an L/U inner wall). Returns `None` on bay window glass panes (solid custom
/// angled walls are allowed).
pub fn wall_reflection_panel_coord(room: RoomDims, wall: Wall, wall_x: f64, wall_y: f64) -> Option<Option<f64>> {
    let walls = room.wall_segments();
    let seg = reflection_wall_segment(&walls, wall, wall_x, wall_y);
    if seg.is_some_and(|s| s.bay) {
        return None;
    }
    let coord = if room.is_rectangular() { None } else { seg.filter(|s| s.is_inner && s.is_axis()).map(|s| s.coord()) };
    Some(coord)
}

/// Build a 10 cm wall panel positioned at `(x, y)` along `wall` (straight or custom angled).
pub fn wall_panel_object(room: RoomDims, wall: Wall, coord: Option<f64>, x: f64, y: f64) -> RoomObject {
    let kind = ObjectKind::Panel10;
    let (def_w, def_d) = kind.default_size();
    let span = def_w.max(def_d);
    let thick = def_w.min(def_d);
    let walls = room.wall_segments();
    if let Some(seg) = reflection_wall_segment(&walls, wall, x, y).filter(|s| !s.is_axis() && !s.bay) {
        let base = RoomObject::sized(kind, x - 0.5 * span, y - 0.5 * thick, span, thick);
        if let Some(snapped) = base.snap_to_wall_segment(room, seg) {
            return snapped;
        }
    }
    let wall_coord = coord.unwrap_or(match wall {
        Wall::Left | Wall::Front => 0.0,
        Wall::Right => room.width,
        Wall::Back => room.length,
    });
    let (px, py, pw, pd) = match wall {
        Wall::Left => (wall_coord, y - 0.5 * span, thick, span),
        Wall::Right => (wall_coord - thick, y - 0.5 * span, thick, span),
        Wall::Front => (x - 0.5 * span, wall_coord, span, thick),
        Wall::Back => (x - 0.5 * span, wall_coord - thick, span, thick),
    };
    RoomObject::sized(kind, px, py, pw, pd).clamped(room)
}

// ---------------------------------------------------------------------------
// Pure layout preview & fast payoff score delta
// ---------------------------------------------------------------------------

/// Apply a layout-mutating [`TipAction`] to a cloned [`Layout`] so both the score-payoff
/// preview and the UI click handler execute the exact same geometry.
pub fn preview_layout_for_action(layout: &Layout, action: &TipAction) -> Option<Layout> {
    let mut out = layout.clone();
    match action {
        TipAction::MoveSeat { x, y, .. } => {
            out.seat.x = *x;
            out.seat.y = *y;
            out.clamp_into_room();
        }
        TipAction::MoveSpeakers { moves, .. } => {
            for &(idx, x, y) in moves {
                let sp = out.speakers.get_mut(idx)?;
                sp.pos.x = x;
                sp.pos.y = y;
            }
            out.clamp_into_room();
        }
        TipAction::SwapLeftRight => {
            let (li, ri) = find_lr(&out.speakers)?;
            out.speakers[li].role = Role::Right;
            out.speakers[ri].role = Role::Left;
            if let Some(t) = out.speakers[li].toe_deg {
                out.speakers[li].toe_deg = Some(-t);
            }
            if let Some(t) = out.speakers[ri].toe_deg {
                out.speakers[ri].toe_deg = Some(-t);
            }
        }
        TipAction::FixSubClearance { speaker, facing, pos, .. } => {
            let sp = out.speakers.get_mut(*speaker)?;
            if let Some(w) = facing {
                sp.sub_facing = Some(*w);
            }
            if let Some((x, y)) = pos {
                sp.pos.x = *x;
                sp.pos.y = *y;
            }
            out.clamp_into_room();
        }
        TipAction::PlaceWallPanel { wall, coord, x, y, .. } => {
            let room = safe_room(out.room);
            let panel = wall_panel_object(room, *wall, *coord, *x, *y);
            if super::optimize_treatment_angled::panel_over_opening(&out, room, &panel, 0.25) {
                return None;
            }
            out.objects.push(panel);
        }
        TipAction::PlaceCeilingPanel(r) => {
            out.toggle_ceiling_panel(r);
        }
        TipAction::MoveRug { object, x, y } => {
            let obj = out.objects.get_mut(*object)?;
            obj.x = *x;
            obj.y = *y;
            *obj = obj.clamped(out.room);
        }
        TipAction::AddSpeaker { is_sub, .. } => {
            let role = if *is_sub { Role::Sub } else { Role::Left };
            let pos = out.spot_for_new(role);
            out.speakers.push(PlannedSpeaker::new(role, pos));
            out.clamp_into_room();
        }
        TipAction::AddObject { kind, .. } => {
            let obj = out.new_object(*kind);
            out.objects.push(obj);
        }
        TipAction::TreatReflections => {
            let room = safe_room(out.room);
            let seat = room.clamp(out.seat, 0.05);
            let obstacles = direct_obstacles(room, &out.objects);
            let refls = compute_reflections(
                room,
                seat,
                &out.speakers,
                &out.panels,
                &out.objects,
                &out.panel_types,
                &obstacles,
                false,
            );
            let mut added = 0usize;
            for r in refls {
                if r.covered || r.delay_ms > EARLY_REFLECTION_MS || r.level_db <= EARLY_REFLECTION_DB {
                    continue;
                }
                let Some(coord) = wall_reflection_panel_coord(room, r.wall, r.wall_x, r.wall_y) else {
                    continue;
                };
                // Avoid stacking duplicate panels or covering doors/windows/openings.
                let near_existing = out.objects.iter().any(|o| {
                    !o.disabled && o.is_wall_panel() && (o.centre().0 - r.wall_x).hypot(o.centre().1 - r.wall_y) < 0.45
                });
                if !near_existing {
                    let panel = wall_panel_object(room, r.wall, coord, r.wall_x, r.wall_y);
                    if !super::optimize_treatment_angled::panel_over_opening(&out, room, &panel, 0.25) {
                        out.objects.push(panel);
                        added += 1;
                    }
                }
            }
            if added == 0 {
                return None;
            }
        }
        TipAction::ShowBestSeatMap
        | TipAction::ShowSpeakerMap { .. }
        | TipAction::ShowStandingWave { .. }
        | TipAction::SelectObject { .. }
        | TipAction::SelectSpeaker { .. }
        | TipAction::OpenEq => return None,
    }
    (out != *layout).then_some(out)
}

/// Populate `expected_delta_pts` for layout-mutating tips using fast score-only re-evaluation
/// (reusing the already-cached `RoomKernel`, skipping nested tip generation).
pub(super) fn attach_payoff_deltas(layout: &Layout, base_overall: f64, eff_xo: f64, tips: &mut [Tip]) {
    if !layout.speakers.iter().any(|s| !s.disabled) || !base_overall.is_finite() {
        return;
    }
    for tip in tips.iter_mut() {
        let Some(action) = tip.action.as_ref().filter(|a| a.mutates_layout()) else {
            continue;
        };
        let Some(candidate) = preview_layout_for_action(layout, action) else {
            continue;
        };
        let next = analyze::quick_overall_score(&candidate, eff_xo);
        let delta = next - base_overall;
        if delta.is_finite() && delta >= 1.0 {
            tip.expected_delta_pts = Some(delta);
        }
    }
}
