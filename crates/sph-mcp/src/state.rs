//! In-memory state of a `sweepspot-mcp` server instance.

use crate::hardware::HardwareProfile;
use sph_audio::AuditionPlayer;
use sph_core::calibration::Calibration;
use sph_core::channels::Role;
use sph_core::eq::{EqInput, EqResult};
use sph_core::layout_file::LayoutFile;
use sph_core::planner::{Layout, LayoutPreset};
use sph_core::room::{Point3, RoomDims};
use sph_core::session_file::{self, PositionData, SessionFile};
use std::path::{Path, PathBuf};

/// Expected geometric/acoustic shift from a recent speaker move in the 3D Room Planner,
/// automatically verified by the next `run_measurement` take against an unmoved anchor speaker.
#[derive(Clone, Debug)]
pub struct PendingSpeakerMove {
    pub speaker_index: usize,
    pub role: Role,
    pub old_pos: Point3,
    pub new_pos: Point3,
    pub seat: Point3,
    pub old_distance_m: f64,
    pub new_distance_m: f64,
    pub expected_distance_delta_m: f64,
    pub description: String,
}

/// Boot configuration parsed from CLI flags or provided by tests.
#[derive(Clone, Debug, Default)]
pub struct ServerConfig {
    /// Block physical audio devices and allow only built-in `demo:*` devices.
    pub demo_only: bool,
    /// Optional directory for default session/export output paths.
    pub data_dir: Option<PathBuf>,
    /// Optional `.sphs` session to load on startup.
    pub initial_session: Option<PathBuf>,
    /// Optional `.sphroom` or `planner.json` layout to load on startup.
    pub initial_room: Option<PathBuf>,
    /// Optional microphone calibration `.txt` file to load on startup.
    pub initial_cal: Option<PathBuf>,
    /// Optional universal hardware profile `.json` file to load on startup.
    pub initial_hardware: Option<PathBuf>,
}

/// Complete live state owned by one MCP server session.
pub struct ServerState {
    pub config: ServerConfig,
    pub session: SessionFile,
    pub session_path: Option<PathBuf>,
    pub calibration: Option<Calibration>,
    pub calibration_path: Option<PathBuf>,
    pub layout: Layout,
    pub layout_path: Option<PathBuf>,
    pub hardware: Option<HardwareProfile>,
    pub hardware_path: Option<PathBuf>,
    pub last_eq_input: Option<EqInput>,
    pub last_eq_result: Option<EqResult>,
    pub audition: Option<AuditionPlayer>,
    /// Saved PipeWire EQ node gains before live A/B bypass, keyed by filter-chain `node.name`.
    pub pipewire_bypass_saved: std::collections::BTreeMap<String, std::collections::BTreeMap<String, f64>>,
    /// True once this MCP session has synced/handed over the desktop app's live `planner.json`.
    pub desktop_layout_linked: bool,
    /// Last resolved SweepSpot desktop data folder used for live sync.
    pub desktop_data_dir: Option<PathBuf>,
    /// True when `state.layout` was edited in MCP since the last push/pull with the desktop app.
    pub layout_modified_since_desktop_sync: bool,
    /// Most recent unverified speaker move in `state.layout`, ready for acoustic confirmation.
    pub pending_move: Option<PendingSpeakerMove>,
}

impl ServerState {
    pub fn new(config: ServerConfig) -> Result<Self, String> {
        let mut calibration = None;
        let mut calibration_path = None;
        if let Some(ref p) = config.initial_cal {
            let cal = Calibration::load(p).map_err(|e| format!("failed to load calibration {}: {e}", p.display()))?;
            calibration = Some(cal);
            calibration_path = Some(p.clone());
        }

        let (session, session_path) = if let Some(ref p) = config.initial_session {
            let s = session_file::load(p).map_err(|e| format!("failed to load session {}: {e}", p.display()))?;
            if calibration.is_none() {
                calibration = s.calibration.clone();
            }
            (s, Some(p.clone()))
        } else {
            (SessionFile::new(Vec::new(), 1, calibration.clone(), None), None)
        };

        let (layout, layout_path) = if let Some(ref p) = config.initial_room {
            let l = LayoutFile::load(p).map_err(|e| format!("failed to load room layout {}: {e}", p.display()))?;
            (l, Some(p.clone()))
        } else {
            (Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub), None)
        };

        let (hardware, hardware_path) = if let Some(ref p) = config.initial_hardware {
            let hw = HardwareProfile::load(p)?;
            if calibration.is_none() {
                if let Some(ref cp) = hw.routing.calibration_path {
                    if let Ok(cal) = Calibration::load(Path::new(cp)) {
                        calibration = Some(cal);
                        calibration_path = Some(PathBuf::from(cp));
                    }
                }
            }
            (Some(hw), Some(p.clone()))
        } else {
            (None, None)
        };

        Ok(Self {
            config,
            session,
            session_path,
            calibration,
            calibration_path,
            layout,
            layout_path,
            hardware,
            hardware_path,
            last_eq_input: None,
            last_eq_result: None,
            audition: None,
            pipewire_bypass_saved: std::collections::BTreeMap::new(),
            desktop_layout_linked: false,
            desktop_data_dir: None,
            layout_modified_since_desktop_sync: false,
            pending_move: None,
        })
    }

    /// Stop any running real-time audition playback before taking a measurement or shutting down.
    pub fn stop_audition(&mut self) -> bool {
        self.audition.take().is_some()
    }

    /// Active microphone calibration (prefers server-loaded calibration, falls back to session's).
    pub fn active_calibration(&self) -> Option<&Calibration> {
        self.calibration.as_ref().or(self.session.calibration.as_ref())
    }

    /// Look up a position by 0-based index OR exact/case-insensitive name.
    pub fn resolve_position_index(&self, selector: Option<&serde_json::Value>) -> Result<usize, String> {
        if self.session.positions.is_empty() {
            return Err(
                "no measured positions in the active session yet; run run_measurement or open a .sphs session first"
                    .into(),
            );
        }
        let Some(val) = selector else {
            return Ok(self.session.positions.len() - 1);
        };
        if let Some(idx) = val.as_u64() {
            let i = idx as usize;
            return if i < self.session.positions.len() {
                Ok(i)
            } else {
                Err(format!("position index {i} out of range (0..{})", self.session.positions.len()))
            };
        }
        if let Some(name) = val.as_str() {
            if let Ok(idx) = name.parse::<usize>() {
                if idx < self.session.positions.len() {
                    return Ok(idx);
                }
            }
            if let Some(i) = self.session.positions.iter().position(|p| p.name == name) {
                return Ok(i);
            }
            let lower = name.to_ascii_lowercase();
            if let Some(i) = self.session.positions.iter().position(|p| p.name.to_ascii_lowercase() == lower) {
                return Ok(i);
            }
            return Err(format!("no position named '{name}' in session"));
        }
        Err("position selector must be a 0-based integer index or position name string".into())
    }

    pub fn position(&self, index: usize) -> Result<&PositionData, String> {
        self.session.positions.get(index).ok_or_else(|| format!("position index {index} out of range"))
    }

    pub fn position_mut(&mut self, index: usize) -> Result<&mut PositionData, String> {
        self.session.positions.get_mut(index).ok_or_else(|| format!("position index {index} out of range"))
    }

    /// Auto-save the active session to `session_path` if one is bound.
    pub fn autosave_session(&mut self) -> Result<Option<PathBuf>, String> {
        self.session.saved_unix = session_file::Provenance::now();
        self.session.calibration = self.active_calibration().cloned();
        let Some(ref path) = self.session_path else {
            return Ok(None);
        };
        session_file::save(path, &self.session)
            .map_err(|e| format!("failed to autosave session to {}: {e}", path.display()))?;
        Ok(Some(path.clone()))
    }

    /// Resolve an optional output directory, falling back to `data_dir` or temp dir.
    pub fn resolve_output_dir(&self, explicit: Option<&str>) -> PathBuf {
        if let Some(dir) = explicit.filter(|s| !s.trim().is_empty()) {
            return PathBuf::from(dir);
        }
        if let Some(ref d) = self.config.data_dir {
            return d.clone();
        }
        if let Some(ref sp) = self.session_path {
            if let Some(parent) = sp.parent().filter(|p| !p.as_os_str().is_empty()) {
                return parent.to_path_buf();
            }
        }
        Path::new(".").to_path_buf()
    }
}
