//! App controller: owns the state, wires UI callbacks, runs measurements on worker threads.
//!
//! Threading model: all state lives in `Shared` (Arc<Mutex<State>>) and is only *mutated*
//! on the UI thread. Measurements, re-analysis and room predictions run on spawned threads
//! that own their inputs; they report back with `upgrade_in_event_loop`. The live input meter
//! is fed from audio threads into a lock-light [`InputMeter`] and drained by a UI timer.

mod checks;
mod command_palette;
mod connect;
mod connect_positions;
mod devices;
mod experiments;
mod freq_limits;
mod live_sync;
mod measure;
mod measure_run;
mod multi_select;
mod session_io;
mod setup;
mod speakers;
mod ui_extras;

#[cfg(test)]
mod tests;

pub use devices::default_geometry;
pub(crate) use devices::geometry_from_planner;
pub(crate) use live_sync::{
    live_reload_settings, live_reload_take_delta, live_select_demo_devices, live_select_position, live_set_compare,
    live_set_graph_tab, resolve_live_position_selector,
};
pub(crate) use multi_select::visible_multi_select_count;
pub(crate) use session_io::{install_session_with_callback, live_reload_calibration, SessionInstallKind};
pub use setup::{hide_tip, model, set_status, setup};
pub(crate) use speakers::options_changed;
pub use speakers::{push_speakers, reevaluate};
pub(crate) use ui_extras::{show_undo_toast, UndoTarget};

use checks::*;
use connect::connect;
use connect_positions::connect_positions;
use devices::*;
use measure::*;
use measure_run::run_measure_worker;
use session_io::{
    autosave, install_session_selecting, new_session, open_session, restore_autosave, save_session_as,
    scroll_to_selected, SessionSelectTarget,
};
use setup::schedule_measure;
use speakers::*;

use crate::model::{Options, Position, Ranking};
use crate::session::{Provenance, SessionFile, TakeData};
use crate::settings::Settings;
use crate::view;
use sph_audio::media::PausedMedia;
use sph_audio::{DeviceInfo, InputMeter, Monitor};
use sph_core::analysis::Measurement;
use sph_core::assess::{mic_pattern, AssessOptions, MicPoint};
use sph_core::calibration::Calibration;
use sph_core::chain::ChainReport;
use sph_core::channels::{default_role, role_label, Role};
use sph_core::insights::ReportOptions;
use sph_core::level::Weighting;
use sph_core::preference::TargetCurve;
use sph_core::room::{speed_of_sound, Geometry};
use sph_core::score::EqPlan;
use sph_core::stereo_sub::StereoSubKind;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SMOOTHING: [f64; 4] = [3.0, 6.0, 12.0, 24.0];

pub const INFO: i32 = 0;
pub const OK: i32 = 1;
pub const WARN: i32 = 2;
pub const ERROR: i32 = 3;

/// Length of the level-check noise (it can be stopped earlier).
pub(super) const NOISE_SECONDS: f64 = 45.0;
/// SPL offset the demo microphone pretends to have (94 dB SPL reads −18 dBFS), so the demo
/// shows dB SPL too.
pub(super) const DEMO_SPL_OFFSET_DB: f64 = 112.0;
/// Autosave this long after the last change.
pub(super) const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);
/// Floor for the live meter bar and peak-hold levels (dBFS).
pub(super) const METER_FLOOR_DB: f64 = -120.0;
/// Grace period (s) before empty 33 ms UI ticks start decaying the meter bar and peak hold.
/// Covers normal audio callback periods (~10–45 ms) and scheduler jitter without breathing,
/// while staying well below [`METER_INACTIVE_S`].
pub(super) const METER_DECAY_GRACE_S: f64 = 0.12;
/// Seconds without audio data before the live meter is considered inactive.
pub(super) const METER_INACTIVE_S: f64 = 0.6;

/// Display state of the live meter (ballistics live here, not in the audio thread).
pub(super) struct MeterUi {
    pub(super) level_db: f64,
    pub(super) hold_db: f64,
    pub(super) hold_age: f64,
    /// Unweighted mean square, ~0.3 s averaging (dBFS readout, level-check verdict).
    pub(super) readout_ms: f64,
    /// Weighted mean square, 1 s ("slow") averaging (SPL readout).
    pub(super) spl_ms: f64,
    /// Highest peak while the test noise plays.
    pub(super) noise_peak: f64,
    pub(super) clip: bool,
    pub(super) silent_for: f64,
    pub(super) no_data_for: f64,
    pub(super) last: Instant,
}

impl Default for MeterUi {
    fn default() -> Self {
        Self {
            level_db: METER_FLOOR_DB,
            hold_db: METER_FLOOR_DB,
            hold_age: 0.0,
            readout_ms: 0.0,
            spl_ms: 0.0,
            noise_peak: 0.0,
            clip: false,
            silent_for: 0.0,
            no_data_for: 0.0,
            last: Instant::now(),
        }
    }
}

impl MeterUi {
    /// Advance meter ballistics by `dt` seconds given the reading drained from [`InputMeter`].
    pub(super) fn update(&mut self, r: sph_audio::MeterReading, dt: f64, noise: bool) {
        let dt = dt.clamp(0.001, 0.5);
        if r.frames > 0 {
            // Fold any empty-tick grace time into `step_dt` so the 0.3 s / 1.0 s averaging,
            // 1.5 s peak hold, 24 dB/s release and 2.0 s silence timer stay true to wall time
            // even when audio callbacks arrive slightly slower than the 33 ms UI timer. Cap at
            // `METER_DECAY_GRACE_S` so time already decayed past grace is never double-counted.
            let step_dt = (dt + self.no_data_for.min(METER_DECAY_GRACE_S)).clamp(0.001, 0.5);
            self.no_data_for = 0.0;
            let db = ms_to_db(r.mean_square);
            // Fast attack, 24 dB/s release.
            self.level_db = if db > self.level_db { db } else { (self.level_db - 24.0 * step_dt).max(db) };
            let peak_db = 20.0 * (r.peak.max(1e-7) as f64).log10();
            if peak_db >= self.hold_db {
                self.hold_db = peak_db;
                self.hold_age = 0.0;
            } else {
                self.hold_age += step_dt;
                if self.hold_age > 1.5 {
                    self.hold_db = (self.hold_db - 20.0 * step_dt).max(peak_db);
                }
            }
            let a_fast = 1.0 - (-step_dt / 0.3).exp();
            let a_slow = 1.0 - (-step_dt / 1.0).exp();
            self.readout_ms = if self.readout_ms <= 0.0 {
                r.mean_square
            } else {
                self.readout_ms + (r.mean_square - self.readout_ms) * a_fast
            };
            self.spl_ms = if self.spl_ms <= 0.0 {
                r.weighted_mean_square
            } else {
                self.spl_ms + (r.weighted_mean_square - self.spl_ms) * a_slow
            };
            if r.clipped > 0 {
                self.clip = true;
            }
            if noise {
                self.noise_peak = self.noise_peak.max(r.peak as f64);
            }
            if db < -100.0 {
                self.silent_for += step_dt;
            } else {
                self.silent_for = 0.0;
            }
        } else {
            self.no_data_for += dt;
            if self.no_data_for > METER_DECAY_GRACE_S {
                let decay_dt = (self.no_data_for - METER_DECAY_GRACE_S).min(dt);
                self.level_db = (self.level_db - 24.0 * decay_dt).max(METER_FLOOR_DB);
                self.hold_db = (self.hold_db - 20.0 * decay_dt).max(METER_FLOOR_DB);
            }
        }
    }
}

/// A listening-area sequence in progress: the remaining mic points of one position.
#[derive(Clone, Debug)]
pub struct Sequence {
    /// Index of the position the points belong to.
    pub position: usize,
    pub points: Vec<MicPoint>,
    /// Index into `points` of the next one to measure.
    pub next: usize,
}

impl Sequence {
    pub fn current(&self) -> Option<&MicPoint> {
        self.points.get(self.next)
    }
}

/// What a measurement run is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    NewPosition,
    Repeat { position: usize, point: usize },
    Point { position: usize, point: MicPoint },
}

/// Pass 1 (mains only, sub off) waiting for Pass 2 (sub on) in `StereoSubKind::Separated` mode.
pub(super) struct PendingMainsPass {
    pub(super) kind: Kind,
    pub(super) template: Option<TakeData>,
    pub(super) input_id: String,
    pub(super) output_id: String,
    pub(super) level_dbfs: f64,
    pub(super) sweep_band_hz: Option<(f64, f64)>,
    pub(super) sample_rate: u32,
    pub(super) left_ch: usize,
    pub(super) right_ch: usize,
    pub(super) sub_ch: usize,
    pub(super) mains_measurement: Measurement,
    pub(super) mains_notes: Vec<String>,
    pub(super) ref_distance_m: Option<f64>,
    pub(super) moved: Option<Vec<usize>>,
    pub(super) geometry_demo: Option<Geometry>,
}

/// Cached mains-only pass at the main seat (`point == 0`), reused during a sub crawl when the
/// user declares only the subwoofer moved (always verified acoustically above 500 Hz).
pub(super) struct MainsBaseline {
    pub(super) input_id: String,
    pub(super) output_id: String,
    pub(super) level_dbfs: f64,
    pub(super) sweep_band_hz: Option<(f64, f64)>,
    pub(super) sample_rate: u32,
    pub(super) left_ch: usize,
    pub(super) right_ch: usize,
    pub(super) measurement: Measurement,
}

/// Active walk-away countdown before launching a sweep.
#[derive(Clone, Copy, Debug)]
pub struct PendingCountdown {
    pub deadline: Instant,
    pub repeat: bool,
    pub repeat_pos: Option<usize>,
    pub force_full: bool,
}

/// Sticky move target in simple 2.0 stereo mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StereoTuneMode {
    /// Measure both speakers (~8 s fast tail after Position 1) and score full stereo image.
    #[default]
    Both,
    /// Measure Left only (~5 s, chirp-anchored on Right) and rank on Left without false Image penalty.
    Left,
    /// Measure Right only (~5 s, chirp-anchored on Left) and rank on Right without false Image penalty.
    Right,
}

impl StereoTuneMode {
    pub fn index(self) -> i32 {
        match self {
            StereoTuneMode::Both => 0,
            StereoTuneMode::Left => 1,
            StereoTuneMode::Right => 2,
        }
    }

    pub fn from_index(i: i32) -> Self {
        match i {
            1 => StereoTuneMode::Left,
            2 => StereoTuneMode::Right,
            _ => StereoTuneMode::Both,
        }
    }
}

/// How a `start_measure` worker run handles stereo 2.1 or fast single-speaker stereo moves.
pub(super) enum StereoRunMode {
    Normal {
        stereo_sub: StereoSubKind,
    },
    /// Fast single-speaker move: short HF anchor chirps on `anchor_ch` + full sweep on `moved_ch`,
    /// verified against and spliced onto `baseline` on a phase-accurate common time axis.
    SingleAnchored {
        baseline: Box<Measurement>,
        moved_ch: usize,
        anchor_ch: usize,
    },
    /// Pass 1 of 2: mains only (subwoofer off / turned down).
    SeparatePass1 {
        left_ch: usize,
        right_ch: usize,
        sub_ch: usize,
    },
    /// Pass 2 of 2: mains + subwoofer on, subtracted against `mains_measurement`.
    SeparatePass2 {
        mains_measurement: Box<Measurement>,
        mains_notes: Vec<String>,
        left_ch: usize,
        right_ch: usize,
        sub_ch: usize,
        reused_baseline: bool,
        ref_distance_m: Option<f64>,
        moved: Option<Vec<usize>>,
        geometry_demo: Option<Box<Geometry>>,
    },
}

/// Room view state.
pub struct RoomUi {
    /// What a click on the room view places: -1 none, 0 the seat, k ≥ 1 the k-th speaker.
    pub place_index: i32,
    /// Which speaker the prediction map moves (index into `view::map_targets`).
    pub map_index: i32,
    /// Monotonic generation bumped on every room-geometry or invalidation change so an in-flight
    /// worker cannot cache stale predictions after geometry edits.
    pub gen: u64,
    /// Last computed map: (position index, take count, map target, options version, room gen).
    pub cache_key: Option<(usize, usize, i32, u64, u64)>,
    pub cache: Option<view::RoomPrediction>,
    pub computing: bool,
}

impl RoomUi {
    pub fn invalidate(&mut self) {
        self.cache_key = None;
        self.gen = self.gen.wrapping_add(1);
    }
}

impl Default for RoomUi {
    fn default() -> Self {
        Self { place_index: -1, map_index: 0, gen: 0, cache_key: None, cache: None, computing: false }
    }
}

pub struct State {
    pub settings: Settings,
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
    pub input: usize,
    pub output: usize,
    pub output_channels: usize,
    pub enabled: Vec<bool>,
    /// Role of every output channel of the current device.
    pub roles: Vec<Role>,
    /// Timing reference (first enabled speaker if unset or disabled).
    pub reference: Option<usize>,
    pub calibration: Option<Calibration>,
    pub positions: Vec<Position>,
    pub ranking: Ranking,
    pub selected: Option<usize>,
    /// Positions currently highlighted via Shift+click range or Ctrl+click toggle.
    pub multi_selected: BTreeSet<usize>,
    /// Anchor position index for extending a Shift+click / Shift+arrow selection range.
    pub selection_anchor: Option<usize>,
    /// Explicitly chosen comparison baseline position (B) in A vs B comparison.
    pub compare: Option<usize>,
    /// Quick note typed before starting the next measurement (applied automatically on finish).
    pub pending_note: String,
    pub next_position: u32,
    pub busy: bool,
    /// Re-analysing positions on a worker (`positions` is empty meanwhile).
    pub reanalysing: bool,
    pub reanalyse_again: bool,
    /// Bumped whenever options or the calibration change (keys cached assessments).
    pub version: u64,
    pub cancel: Arc<AtomicBool>,
    /// Measurements still to run automatically (`--demo`).
    pub autorun: u32,
    /// Rank positions by one speaker (output channel) instead of the whole position.
    pub focus: Option<usize>,
    pub meter: Arc<InputMeter>,
    monitor: Option<Monitor>,
    meter_ui: MeterUi,
    pub noise_playing: bool,
    pub level_ok: bool,
    /// Speakers the user says they moved for the next position (multichannel / 2.1).
    pub moved: BTreeSet<usize>,
    /// Sticky move target in simple 2.0 stereo mode (`Both | Left | Right`).
    pub stereo_tune: StereoTuneMode,
    /// Active walk-away countdown before launching a sweep.
    pub countdown: Option<PendingCountdown>,
    pub sequence: Option<Sequence>,
    /// Pending Pass 1 (Sub OFF) waiting for Pass 2 (Sub ON) in separated stereo 2.1 mode.
    pending_mains: Option<PendingMainsPass>,
    /// Cached mains-only pass at the main seat for single-sweep sub crawls.
    mains_baseline: Option<MainsBaseline>,
    /// Players we paused and will resume.
    pub paused: Option<PausedMedia>,
    /// The room as entered (latest layout).
    pub geometry: Option<Geometry>,
    pub chain: Option<ChainReport>,
    pub room: RoomUi,
    pub autosave_due: Option<Instant>,
    pub session_path: Option<PathBuf>,
    /// Started with `--demo`: autosave to the demo file.
    pub demo_session: bool,
    /// Snapshot of the last permanently deleted measurement position for Undo toast recovery.
    pub(super) deleted_undo: Option<ui_extras::DeletedPositionUndo>,
    /// Deduplicated frozen Room Planner layout JSON keyed by FNV-1a hash.
    pub room_revisions: BTreeMap<String, String>,
    pub pending_change_tags: Vec<String>,
    pub pending_system_settings: String,
    pub pending_software_settings: String,
    pub pos_filter_query: String,
    pub pos_filter_revision: String,
    pub pos_filter_tag: String,
    pub pos_group_by_revision: bool,
}

impl State {
    pub fn options(&self) -> Options {
        let s = &self.settings;
        let target = TargetCurve::harman(s.bass_shelf_db.clamp(0, 10) as f64);
        let eq_plan = EqPlan::from_index(s.eq_plan);
        let smoothing = SMOOTHING[s.smoothing_index.clamp(0, 3) as usize];
        Options {
            report: ReportOptions {
                smoothing,
                speed_of_sound: speed_of_sound(s.temperature_c().unwrap_or(20.0)),
                target,
                eq_plan,
                freq_limits: s.rating_limits(),
                ..Default::default()
            },
            assess: AssessOptions {
                target,
                eq_plan,
                crossover_hz: s.crossover_hz(),
                crossover_mode: s.crossover_mode,
                auto_crossover: s.crossover_auto,
                align_crossover_hz: None,
                shared_sub: false,
                align_subs: s.align_subs,
                manual_subs: BTreeMap::new(),
                stereo_angle_deg: None,
                include_image: s.include_image,
                display_smoothing: smoothing,
                freq_limits: s.rating_limits(),
            },
        }
    }

    pub fn enabled_channels(&self) -> Vec<usize> {
        self.enabled.iter().enumerate().filter(|(_, e)| **e).map(|(i, _)| i).collect()
    }

    /// The measurement order: the timing reference first (never a subwoofer if avoidable).
    pub fn measure_order(&self) -> Vec<usize> {
        let mut list = self.enabled_channels();
        let reference = self.effective_reference();
        if let Some(r) = reference {
            list.retain(|c| *c != r);
            list.insert(0, r);
        }
        list
    }

    pub fn effective_reference(&self) -> Option<usize> {
        let en = self.enabled_channels();
        self.reference
            .filter(|r| en.contains(r))
            .or_else(|| en.iter().copied().find(|c| !self.role(*c).is_sub()))
            .or_else(|| en.first().copied())
    }

    pub fn role(&self, channel: usize) -> Role {
        self.roles.get(channel).copied().unwrap_or_else(|| default_role(channel, self.output_channels))
    }

    pub fn label(&self, channel: usize) -> String {
        role_label(channel, self.output_channels, self.role(channel))
    }

    pub(crate) fn output_id(&self) -> String {
        self.outputs.get(self.output).map(|d| d.id.clone()).unwrap_or_default()
    }

    pub fn is_demo(&self) -> bool {
        self.outputs.get(self.output).is_some_and(|d| d.is_demo())
    }

    pub fn is_demo_stereo_sub(&self) -> bool {
        self.output_id() == sph_audio::DEMO_STEREO_SUB_ID
    }

    /// True if an explicit discrete output channel is assigned `Role::Sub` and enabled.
    pub fn has_discrete_sub(&self) -> bool {
        self.enabled_channels().iter().any(|c| self.role(*c).is_sub())
    }

    /// Enabled `(Left, Right)` channel pair when both are active.
    pub fn stereo_pair_channels(&self) -> Option<(usize, usize)> {
        let en = self.enabled_channels();
        let l = en.iter().copied().find(|&c| self.role(c) == Role::Left)?;
        let r = en.iter().copied().find(|&c| self.role(c) == Role::Right)?;
        Some((l, r))
    }

    /// True when the active output is a plain 2-channel stereo pair (Left + Right, no subwoofer).
    /// Unlocks the streamlined stereo UI (no REF clutter, sticky Both/Left/Right fast tuning).
    pub fn is_simple_stereo(&self) -> bool {
        self.output_channels == 2
            && !self.has_discrete_sub()
            && !self.stereo_sub_mode().is_active()
            && self.stereo_pair_channels().is_some()
            && self.enabled_channels().len() == 2
    }

    /// When in simple stereo single-speaker tuning mode, returns `Some((moved_ch, anchor_ch))`.
    pub fn stereo_tune_channels(&self) -> Option<(usize, usize)> {
        if !self.is_simple_stereo() {
            return None;
        }
        let (l, r) = self.stereo_pair_channels()?;
        match self.stereo_tune {
            StereoTuneMode::Both => None,
            StereoTuneMode::Left => Some((l, r)),
            StereoTuneMode::Right => Some((r, l)),
        }
    }

    /// Latest active position's seat measurement compatible with fast single-speaker splicing.
    pub fn single_anchor_baseline(&self, moved_ch: usize, anchor_ch: usize) -> Option<&Measurement> {
        let in_id = self.inputs.get(self.input).map(|d| d.id.as_str()).unwrap_or("");
        let out_id = self.output_id();
        let sweep = self.settings.plan_settings().sweep;
        self.positions.iter().rev().filter(|p| !p.hidden).find_map(|p| {
            let t = p.takes.iter().find(|t| t.data.point == 0)?;
            let m = &t.data.measurement;
            (t.data.provenance.output_id == out_id
                && t.data.provenance.input_id == in_id
                && (t.data.provenance.level_dbfs - self.settings.level_dbfs).abs() <= 0.05
                && m.sweep_band_hz
                    .is_none_or(|(lo, hi)| (lo - sweep.f_start).abs() <= 0.5 && (hi - sweep.f_end).abs() <= 0.5)
                && t.data.stereo_sub == StereoSubKind::None
                && m.capture(moved_ch).is_some()
                && m.capture(anchor_ch).is_some())
            .then_some(m)
        })
    }

    /// Whether the stereo-fed 2.1 shared-subwoofer option applies to the current output.
    pub fn can_stereo_sub(&self) -> bool {
        self.output_channels >= 2 && !self.has_discrete_sub() && self.stereo_pair_channels().is_some()
    }

    /// Active stereo 2.1 mode for the current output device.
    pub fn stereo_sub_mode(&self) -> StereoSubKind {
        if !self.can_stereo_sub() {
            return StereoSubKind::None;
        }
        let id = self.output_id();
        self.settings.stereo_sub.get(&id).copied().unwrap_or(if id == sph_audio::DEMO_STEREO_SUB_ID {
            StereoSubKind::Separated
        } else {
            StereoSubKind::None
        })
    }

    /// Channel index used for a virtual stereo-2.1 subwoofer (one past the physical outputs).
    pub fn virtual_sub_channel(&self) -> usize {
        self.output_channels
    }

    /// Whether subwoofer alignment applies (discrete sub, separated stereo 2.1, or selected position has a sub).
    pub fn has_sub(&self) -> bool {
        self.has_discrete_sub()
            || self.stereo_sub_mode() == StereoSubKind::Separated
            || self
                .selected
                .and_then(|s| self.positions.get(s))
                .filter(|p| !p.hidden)
                .is_some_and(|p| !p.main().subs().is_empty())
    }

    /// True when moving only the subwoofer in separated 2.1 mode can reuse the cached mains-only
    /// baseline at the main seat (verified acoustically above 500 Hz).
    fn can_reuse_mains_baseline(&self) -> bool {
        if self.stereo_sub_mode() != StereoSubKind::Separated
            || self.pending_mains.is_some()
            || self.sequence.is_some()
            || self.positions.is_empty()
        {
            return false;
        }
        let Some(b) = &self.mains_baseline else { return false };
        let Some((l, r)) = self.stereo_pair_channels() else { return false };
        let in_id = self.inputs.get(self.input).map(|d| d.id.as_str()).unwrap_or("");
        let sweep = self.settings.plan_settings().sweep;
        let vsub = self.virtual_sub_channel();
        b.output_id == self.output_id()
            && b.input_id == in_id
            && (b.level_dbfs - self.settings.level_dbfs).abs() <= 0.05
            && b.sweep_band_hz
                .is_none_or(|(lo, hi)| (lo - sweep.f_start).abs() <= 0.5 && (hi - sweep.f_end).abs() <= 0.5)
            && b.left_ch == l
            && b.right_ch == r
            && self.moved.len() == 1
            && self.moved.contains(&vsub)
    }

    /// Channel list shown in the "What did you move?" chips (same order as keys 1..9).
    pub fn moved_chip_channels(&self) -> Vec<usize> {
        if self.positions.iter().all(|p| p.hidden) || self.sequence.is_some() || self.pending_mains.is_some() {
            return Vec::new();
        }
        let mut chs = self.enabled_channels();
        if !chs.is_empty() && self.stereo_sub_mode().is_active() {
            chs.push(self.virtual_sub_channel());
        }
        chs
    }

    pub fn mic_points(&self) -> Vec<MicPoint> {
        mic_pattern(self.settings.mic_points(), self.settings.mic_spacing_m())
    }

    /// Mark the session as changed: autosave soon.
    pub fn touch(&mut self) {
        self.autosave_due = Some(Instant::now() + AUTOSAVE_DELAY);
    }

    pub fn clear_multi_select(&mut self) {
        self.multi_selected.clear();
    }

    pub fn session_file(&self) -> SessionFile {
        let mut f = SessionFile::new(
            self.positions.iter().map(|p| p.to_data()).collect(),
            self.next_position,
            self.calibration.clone(),
            self.geometry.clone(),
        );
        f.room_revisions = self.room_revisions.clone();
        f
    }
}

pub type Shared = Arc<Mutex<State>>;
