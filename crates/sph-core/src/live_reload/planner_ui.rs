//! Optional Room Planner UI state patch for deterministic automated visual inspection.

use super::types::{AppTab, PlannerMapOverlay, PlannerViewMode};
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

/// Drives Room Planner UI state (theme, window size, rails, inspector tabs, selection,
/// view modes, wall/tape tools, left-rail subsections, and popups) over live-reload IPC.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlannerUiPatch {
    #[serde(default = "default_true")]
    pub focus_window: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<AppTab>,
    /// Theme mode: `0` = System, `1` = Light, `2` = Dark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_mode: Option<i32>,
    /// Target logical window size `[width, height]` in Slint logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_view: Option<PlannerViewMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_overlay: Option<PlannerMapOverlay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_freq_hz: Option<f64>,
    /// Right inspector tab: `0` = Analysis, `1` = Props, `2` = Acoustics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspector_tab: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls_open: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspector_open: Option<bool>,
    /// Primary item index to select (`-1` clears selection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select_item: Option<i32>,
    /// Popup/modal selector: `"none"`, `"room_menu"`, `"snapshots"`, `"auto_rules"`,
    /// `"panel_editor"`, `"ceiling_grid"`, `"intro"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub popup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_edit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tape_measure: Option<bool>,
    /// Side-view wall selector (`0` Left, `1` Right, `2` Front, `3` Back).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_wall: Option<i32>,
    /// 3D / Side view layer (`0..=4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_layer: Option<i32>,
    /// Left-rail subsection to expand (`"default"`, `"room"`, `"shape"`, `"surfaces"`,
    /// `"layout"`, `"add_furniture"`, `"add_walls"`, `"add_treatment"`, `"seats"`, `"sub"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_section: Option<String>,
    /// Canvas overlay preset (`"clean"`, `"standard"`, `"full"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_preset: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_reload::LiveReloadCommand;

    #[test]
    fn planner_ui_patch_roundtrips_as_tagged_command() {
        let patch = PlannerUiPatch {
            focus_window: false,
            tab: Some(AppTab::Planner),
            theme_mode: Some(1),
            window_size: Some([640.0, 800.0]),
            room_view: Some(PlannerViewMode::Side),
            map_overlay: Some(PlannerMapOverlay::StandingWaves),
            map_freq_hz: Some(63.0),
            inspector_tab: Some(1),
            controls_open: Some(true),
            inspector_open: Some(false),
            select_item: Some(2),
            popup: Some("snapshots".into()),
            wall_edit: Some(false),
            tape_measure: Some(true),
            side_wall: Some(2),
            room_layer: Some(4),
            left_section: Some("surfaces".into()),
            layer_preset: Some("clean".into()),
        };
        let cmd = LiveReloadCommand::PlannerUi(patch);
        let json = serde_json::to_string(&cmd).unwrap();
        assert!(json.contains("\"type\":\"planner_ui\""));
        let decoded: LiveReloadCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, cmd);

        let minimal: LiveReloadCommand =
            serde_json::from_str(r#"{"type":"planner_ui","theme_mode":2,"popup":"none"}"#).unwrap();
        match minimal {
            LiveReloadCommand::PlannerUi(p) => {
                assert!(p.focus_window);
                assert_eq!(p.theme_mode, Some(2));
                assert_eq!(p.popup.as_deref(), Some("none"));
                assert_eq!(p.window_size, None);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }
}
