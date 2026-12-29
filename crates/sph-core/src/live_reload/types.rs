//! Protocol message types and payloads for file-based live reload between `sph-app` and `sph-mcp`.

use crate::calibration::Calibration;
use crate::channels::Role;
use crate::room::Geometry;
use crate::session_file::TakeData;
use crate::stereo_sub::StereoSubKind;
use crate::sub_config::CrossoverFilterMode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{now_unix_ms, PROTOCOL_VERSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveFileKind {
    Layout,
    Session,
    Calibration,
    HardwareProfile,
}

impl LiveFileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Session => "session",
            Self::Calibration => "calibration",
            Self::HardwareProfile => "hardware_profile",
        }
    }

    pub fn parse_hint(raw: &str) -> Result<Option<Self>, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(None),
            "layout" | "room" | "planner" | "sphroom" => Ok(Some(Self::Layout)),
            "session" | "sphs" | "measurement" => Ok(Some(Self::Session)),
            "calibration" | "cal" | "mic" => Ok(Some(Self::Calibration)),
            "hardware" | "hardware_profile" | "rig" => Ok(Some(Self::HardwareProfile)),
            other => {
                Err(format!("unknown file_kind '{other}' (expected auto, layout, session, calibration, hardware)"))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPresence {
    pub version: u32,
    pub pid: u32,
    pub started_unix_ms: u64,
    pub heartbeat_unix_ms: u64,
    pub app_version: String,
    pub data_dir: PathBuf,
    #[serde(default)]
    pub demo_session: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_count: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppTab {
    Planner,
    Measure,
    Bass,
    Eq,
    Soundlab,
    Mcp,
}

impl AppTab {
    pub fn mode_index(self) -> i32 {
        match self {
            Self::Planner => 0,
            Self::Measure => 1,
            Self::Bass => 2,
            Self::Eq => 3,
            Self::Soundlab => 4,
            Self::Mcp => 5,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Measure => "measure",
            Self::Bass => "bass",
            Self::Eq => "eq",
            Self::Soundlab => "soundlab",
            Self::Mcp => "mcp",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "planner" | "room_planner" | "room" | "plan" => Ok(Self::Planner),
            "measure" | "measurements" | "measurement" => Ok(Self::Measure),
            "bass" | "subs" | "subwoofer" | "bass_subs" | "bass_and_subs" => Ok(Self::Bass),
            "eq" | "dsp" | "eq_dsp" | "eq_and_dsp" | "tune" => Ok(Self::Eq),
            "soundlab" | "sound_lab" | "learn" => Ok(Self::Soundlab),
            "mcp" | "ai" => Ok(Self::Mcp),
            other => Err(format!("unknown tab '{other}' (expected planner, measure, bass, eq, soundlab, mcp)")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannerViewMode {
    Plan2d,
    View3d,
    Side,
}

impl PlannerViewMode {
    pub fn mode_index(self) -> i32 {
        match self {
            Self::Plan2d => 0,
            Self::View3d => 1,
            Self::Side => 2,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plan2d => "2d",
            Self::View3d => "3d",
            Self::Side => "side",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "2d" | "plan" | "plan_2d" | "plan2d" | "top" | "floor" => Ok(Self::Plan2d),
            "3d" | "view_3d" | "view3d" | "spatial" => Ok(Self::View3d),
            "side" | "elevation" | "profile" => Ok(Self::Side),
            other => Err(format!("unknown room_view '{other}' (expected 2d, 3d, side)")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannerMapOverlay {
    BestSeat,
    SpeakerSpot,
    StandingWaves,
    Clarity,
    Off,
}

impl PlannerMapOverlay {
    pub fn mode_index(self) -> i32 {
        match self {
            Self::BestSeat => 0,
            Self::SpeakerSpot => 1,
            Self::StandingWaves => 2,
            Self::Clarity => 3,
            Self::Off => 4,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BestSeat => "best_seat",
            Self::SpeakerSpot => "speaker_spot",
            Self::StandingWaves => "standing_waves",
            Self::Clarity => "clarity",
            Self::Off => "off",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "best_seat" | "seat" => Ok(Self::BestSeat),
            "speaker_spot" | "speaker" | "sub" | "sub_spot" => Ok(Self::SpeakerSpot),
            "standing_waves" | "waves" | "modes" | "frequency" => Ok(Self::StandingWaves),
            "clarity" | "c50" => Ok(Self::Clarity),
            "off" | "none" => Ok(Self::Off),
            other => Err(format!(
                "unknown map_overlay '{other}' (expected best_seat, speaker_spot, standing_waves, clarity, off)"
            )),
        }
    }
}

/// Partial update to the SweepSpot desktop app's Measure setup & scoring settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_channels: Option<BTreeMap<String, Vec<usize>>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "nested_role_map_serde")]
    pub roles: Option<BTreeMap<String, BTreeMap<usize, Role>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stereo_sub: Option<BTreeMap<String, StereoSubKind>>,
    /// Virtual LR24 crossover in Hz (`Some(0)` = in-chain/hardware crossover, `Some(30..=200)` = Hz).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossover_hz: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossover_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossover_mode: Option<CrossoverFilterMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bass_shelf_db: Option<i32>,
}

impl DesktopSettingsPatch {
    pub fn is_empty(&self) -> bool {
        self.input_id.is_none()
            && self.output_id.is_none()
            && self.enabled_channels.is_none()
            && self.roles.is_none()
            && self.stereo_sub.is_none()
            && self.crossover_hz.is_none()
            && self.crossover_auto.is_none()
            && self.crossover_mode.is_none()
            && self.bass_shelf_db.is_none()
    }

    pub fn merge_from(&mut self, other: Self) {
        if other.input_id.is_some() {
            self.input_id = other.input_id;
        }
        if other.output_id.is_some() {
            self.output_id = other.output_id;
        }
        if let Some(chs) = other.enabled_channels {
            self.enabled_channels.get_or_insert_with(BTreeMap::new).extend(chs);
        }
        if let Some(roles) = other.roles {
            let dst = self.roles.get_or_insert_with(BTreeMap::new);
            for (out_id, ch_roles) in roles {
                dst.entry(out_id).or_default().extend(ch_roles);
            }
        }
        if let Some(sub) = other.stereo_sub {
            self.stereo_sub.get_or_insert_with(BTreeMap::new).extend(sub);
        }
        if other.crossover_hz.is_some() {
            self.crossover_hz = other.crossover_hz;
        }
        if other.crossover_auto.is_some() {
            self.crossover_auto = other.crossover_auto;
        }
        if other.crossover_mode.is_some() {
            self.crossover_mode = other.crossover_mode;
        }
        if other.bass_shelf_db.is_some() {
            self.bass_shelf_db = other.bass_shelf_db;
        }
    }
}

/// Incremental payload representing one newly captured take appended to a measurement session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionTakeDelta {
    pub version: u32,
    pub position_index: usize,
    pub position_name: String,
    #[serde(default)]
    pub note: String,
    pub is_new_position: bool,
    pub expected_total_positions: usize,
    pub expected_position_takes: usize,
    pub next_position: u32,
    pub take: TakeData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<Calibration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Geometry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_session_path: Option<PathBuf>,
}

/// Complete solved EQ transfer payload pushed live between `sph-mcp` and `sph-app`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EqLiveTransfer {
    pub version: u32,
    /// `"planner"` or `"measured"`.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_name: Option<String>,
    pub config: crate::eq::EqConfig,
    pub channels: Vec<crate::eq::ChannelEq>,
    pub shared_filters: Vec<crate::eq::EqFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mimo_fir: Option<crate::eq::MimoFirMatrix>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveReloadCommand {
    LoadFile {
        path: PathBuf,
        kind: LiveFileKind,
        #[serde(default = "default_true")]
        switch_tab: bool,
    },
    ClearCalibration {
        #[serde(default)]
        switch_tab: bool,
    },
    ReloadDesktopState {
        #[serde(default)]
        planner: bool,
        #[serde(default)]
        snapshots: bool,
        #[serde(default)]
        session: bool,
        #[serde(default)]
        session_is_demo: bool,
        #[serde(default)]
        calibration_path: Option<PathBuf>,
        #[serde(default)]
        clear_calibration: bool,
        #[serde(default)]
        hardware_profile: bool,
        #[serde(default)]
        settings: Option<DesktopSettingsPatch>,
        #[serde(default)]
        switch_tab: bool,
    },
    AppendTakeDelta {
        delta_path: PathBuf,
        #[serde(default)]
        planner: bool,
        #[serde(default)]
        settings: Option<DesktopSettingsPatch>,
        #[serde(default)]
        switch_tab: bool,
    },
    Navigate {
        #[serde(default)]
        tab: Option<AppTab>,
        #[serde(default = "default_true")]
        focus_window: bool,
        #[serde(default)]
        room_view: Option<PlannerViewMode>,
        #[serde(default)]
        map_overlay: Option<PlannerMapOverlay>,
        /// Optional Room Planner standing-wave overlay frequency (Hz, clamped 20..=200).
        #[serde(default)]
        map_freq_hz: Option<f64>,
        /// Optional Measure position selector (`"latest"`, `"best"`, 0-based index, or position name).
        #[serde(default)]
        position: Option<String>,
        /// Optional Measure A/B compare selector (`"none"`, `"best"`, 0-based index, or position name).
        #[serde(default)]
        compare_position: Option<String>,
        /// Optional Measure graph tab (`"response"`, `"system"`, `"time_frequency"`, `"room"`).
        #[serde(default)]
        graph_tab: Option<String>,
        /// Optional Tune (Bass & Subs / EQ & DSP) source (`"planner"` or `"measured"`).
        #[serde(default)]
        tune_source: Option<String>,
        /// Optional Sound Lab lesson index (0..39), alias, or search phrase.
        #[serde(default)]
        soundlab_lab: Option<String>,
    },
    ApplyEq {
        eq_path: PathBuf,
        #[serde(default)]
        switch_tab: bool,
    },
    SyncDemoRoom {
        #[serde(default)]
        scene_path: Option<PathBuf>,
        #[serde(default)]
        select_demo_devices: bool,
        #[serde(default)]
        demo_output_id: Option<String>,
        #[serde(default)]
        switch_tab: bool,
    },
    CaptureUiState {
        #[serde(default)]
        include_snapshot: bool,
        #[serde(default)]
        include_screenshot: bool,
        #[serde(default)]
        include_eq_transfer: bool,
        #[serde(default)]
        output_path: Option<PathBuf>,
    },
    PlannerUi(super::PlannerUiPatch),
}

fn default_true() -> bool {
    true
}

// Internally tagged enums (`LiveReloadCommand`) buffer fields through serde's `Content` value,
// which does not coerce JSON string keys ("0") into `usize` automatically.
mod nested_role_map_serde {
    use crate::channels::Role;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    type Nested = Option<BTreeMap<String, BTreeMap<usize, Role>>>;

    pub fn serialize<S: Serializer>(val: &Nested, s: S) -> Result<S::Ok, S::Error> {
        let converted: Option<BTreeMap<&String, BTreeMap<String, Role>>> = val.as_ref().map(|outer| {
            outer
                .iter()
                .map(|(out_id, inner)| (out_id, inner.iter().map(|(ch, role)| (ch.to_string(), *role)).collect()))
                .collect()
        });
        converted.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Nested, D::Error> {
        let raw: Option<BTreeMap<String, BTreeMap<String, Role>>> = Option::deserialize(d)?;
        let Some(raw) = raw else { return Ok(None) };
        let mut out = BTreeMap::new();
        for (out_id, inner) in raw {
            let mut parsed = BTreeMap::new();
            for (k, role) in inner {
                let ch = k.parse::<usize>().map_err(serde::de::Error::custom)?;
                parsed.insert(ch, role);
            }
            out.insert(out_id, parsed);
        }
        Ok(Some(out))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveReloadRequest {
    pub version: u32,
    pub id: String,
    pub created_unix_ms: u64,
    pub ttl_ms: u64,
    pub command: LiveReloadCommand,
}

impl LiveReloadRequest {
    pub fn is_expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.created_unix_ms) > self.ttl_ms
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveReloadAckStatus {
    Ok,
    Accepted,
    Error,
}

impl LiveReloadAckStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Accepted => "accepted",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveReloadAck {
    pub version: u32,
    pub request_id: String,
    pub completed_unix_ms: u64,
    pub status: LiveReloadAckStatus,
    pub message: String,
    #[serde(default)]
    pub reloaded: Vec<String>,
    #[serde(default)]
    pub switched_tab: Option<String>,
    #[serde(default)]
    pub details: Value,
}

impl LiveReloadAck {
    pub fn ok(
        request_id: impl Into<String>,
        message: impl Into<String>,
        reloaded: Vec<String>,
        switched_tab: Option<String>,
        details: Value,
    ) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            completed_unix_ms: now_unix_ms(),
            status: LiveReloadAckStatus::Ok,
            message: message.into(),
            reloaded,
            switched_tab,
            details,
        }
    }

    pub fn accepted(
        request_id: impl Into<String>,
        message: impl Into<String>,
        reloaded: Vec<String>,
        switched_tab: Option<String>,
        details: Value,
    ) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            completed_unix_ms: now_unix_ms(),
            status: LiveReloadAckStatus::Accepted,
            message: message.into(),
            reloaded,
            switched_tab,
            details,
        }
    }

    pub fn error(request_id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            completed_unix_ms: now_unix_ms(),
            status: LiveReloadAckStatus::Error,
            message: message.into(),
            reloaded: Vec::new(),
            switched_tab: None,
            details: Value::Null,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_from_preserves_other_channel_roles_on_same_output() {
        let mut base = DesktopSettingsPatch {
            roles: Some(BTreeMap::from([("out0".to_string(), BTreeMap::from([(0, Role::Left), (1, Role::Right)]))])),
            ..Default::default()
        };
        let patch = DesktopSettingsPatch {
            roles: Some(BTreeMap::from([("out0".to_string(), BTreeMap::from([(2, Role::Sub)]))])),
            ..Default::default()
        };
        base.merge_from(patch);
        let roles = &base.roles.unwrap()["out0"];
        assert_eq!(roles.get(&0), Some(&Role::Left));
        assert_eq!(roles.get(&1), Some(&Role::Right));
        assert_eq!(roles.get(&2), Some(&Role::Sub));
    }
}
