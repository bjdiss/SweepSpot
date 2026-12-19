//! Serializable schema for SweepSpot's global debug snapshot (root, app, planner, and
//! simulated-vs-measured comparison).
//!
//! Every floating-point value passes through [`fin`] before serialization so non-finite numbers
//! (`NaN`, `±Inf`) become explicit JSON `null`s instead of silently breaking downstream parsers.

use crate::planner_view::SavedPlanner;
use crate::session::SessionFile;
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use sph_core::channels::Role;
use sph_core::freq_limits::{RatingFreqLimits, SweepFreqLimits};
use sph_core::planner::Wall;
use sph_core::preference::TargetCurve;
use sph_core::room::{Geometry, Point3};
use sph_core::score::EqPlan;
use sph_core::sub_config::CrossoverFilterMode;

pub use super::schema_measure::{
    AlignmentSnapshot, BassBreakdownSnapshot, BassComponentSnapshot, BassGraphsSnapshot, BassOverrideSnapshot,
    ChainProbeSnapshot, ChainReportSnapshot, ChannelSettingSnapshot, CrossoverCandidateSnapshot,
    CrossoverRecommendationSnapshot, EqChannelInputSnapshot, EqInputSummarySnapshot, EqResultSnapshot,
    EqStudioSnapshot, FeatureSnapshot, GroupDelaySnapshot, HintSnapshot, MainReportSnapshot, MeasureSnapshot,
    MeasuredPositionSnapshot, MimoFirSummarySnapshot, PairReportSnapshot, PositionEvalSnapshot,
    PreferenceScoreSnapshot, RankingSummarySnapshot, RingingSnapshot, ScoreComponentSnapshot, SpeakerReportSnapshot,
    SystemViewSnapshot, TakeSummarySnapshot,
};

pub const SNAPSHOT_FORMAT: &str = "sweepspot-debug-snapshot";
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

/// Convert a float to `Some(v)` if finite, or `None` (`null` in JSON) if `NaN`/`Inf`.
#[inline]
pub fn fin(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// Convert a slice of floats into JSON-safe `Option<f64>` values.
pub fn fin_vec(vs: &[f64]) -> Vec<Option<f64>> {
    vs.iter().copied().map(fin).collect()
}

/// Convert an optional float into a JSON-safe `Option<f64>`.
#[inline]
pub fn fin_opt(v: Option<f64>) -> Option<f64> {
    v.and_then(fin)
}

/// Convert a fixed-size octave-band array into JSON-safe `Option<f64>` values.
pub fn fin_bands<const N: usize>(vs: [f64; N]) -> Vec<Option<f64>> {
    vs.into_iter().map(fin).collect()
}

/// Top-level global debug snapshot containing all app configuration, live controller state,
/// derived acoustic metrics, plot curves, and simulated-vs-measured comparison.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DebugSnapshot {
    pub format: String,
    pub schema_version: u32,
    pub app_version: String,
    pub exported_unix: u64,
    /// `"gui"` when captured from a live window, `"cli"` when generated headlessly.
    pub source: String,
    pub data_folder: Option<String>,
    pub include_raw_irs: bool,
    /// `true` when personal/identifying metadata (paths, device IDs/names, calibration serials,
    /// position names/notes, timestamps) has been stripped so the file is safe to share publicly.
    #[serde(default)]
    pub anonymized: bool,
    pub app: AppSnapshot,
    pub planner: PlannerSnapshot,
    pub measure: MeasureSnapshot,
    pub bass_graphs: BassGraphsSnapshot,
    pub eq_studio: EqStudioSnapshot,
    pub sim_vs_measured: Option<SimVsMeasuredSnapshot>,
    /// Embedded only when `include_raw_irs == true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_session: Option<SessionFile>,
}

/// App-wide configuration, effective options, audio setup, and measure UI state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub active_tab: String,
    pub settings: Settings,
    pub effective_options: EffectiveOptionsSnapshot,
    pub audio_setup: AudioSetupSnapshot,
    pub ui_state: MeasureUiStateSnapshot,
    pub ranking: Option<RankingSummarySnapshot>,
    pub chain_report: Option<ChainReportSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EffectiveOptionsSnapshot {
    pub smoothing_oct: f64,
    pub speed_of_sound_m_s: f64,
    pub temperature_c: Option<f64>,
    pub target: TargetCurve,
    pub eq_plan: EqPlan,
    pub crossover_hz: Option<f64>,
    pub crossover_auto: bool,
    pub crossover_mode: CrossoverFilterMode,
    pub align_subs: bool,
    pub include_image: bool,
    pub rating_limits: RatingFreqLimits,
    pub sweep_limits: SweepFreqLimits,
    pub mic_points: usize,
    pub mic_spacing_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudioSetupSnapshot {
    pub input_id: Option<String>,
    pub input_name: Option<String>,
    pub output_id: Option<String>,
    pub output_name: Option<String>,
    pub output_channels: usize,
    pub enabled_channels: Vec<usize>,
    pub roles: Vec<Role>,
    pub effective_reference_channel: Option<usize>,
    pub calibration_path: Option<String>,
    pub calibration_fingerprint: Option<String>,
    pub calibration_summary: Option<String>,
    pub demo_session: bool,
    pub session_path: Option<String>,
    pub geometry: Option<Geometry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeasureUiStateSnapshot {
    pub selected_position: Option<usize>,
    pub selected_position_name: Option<String>,
    pub compare_position: Option<usize>,
    pub compare_position_name: Option<String>,
    pub focus_channel: Option<usize>,
    pub stereo_tune: String,
    pub pending_note: String,
    pub busy: bool,
    pub reanalysing: bool,
    pub state_version: u64,
    pub moved_channels: Vec<usize>,
}

// ---- Room Planner ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerSnapshot {
    pub saved_state: SavedPlanner,
    pub ui_flags: PlannerUiFlagsSnapshot,
    pub analysis: PlannerAnalysisSnapshot,
    pub acoustics: Option<AcousticsSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerUiFlagsSnapshot {
    pub bass_view_mode: i32,
    pub wave_playing: bool,
    pub acoustics_matches_layout: bool,
    pub acoustics_running: bool,
    pub heatmap_running: bool,
    pub optimizing: bool,
    pub modes_pending: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerScoresSnapshot {
    pub overall: Option<f64>,
    pub bass: Option<f64>,
    pub bass_band_hz: Option<(f64, f64)>,
    pub consistency: Option<f64>,
    pub image: Option<f64>,
    pub boundary: Option<f64>,
    pub boundary_available: bool,
    #[serde(default)]
    pub reflections: Option<f64>,
    pub rough_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannedSubAlignmentSnapshot {
    pub speaker_index: usize,
    pub delay_ms: Option<f64>,
    pub total_delay_ms: Option<f64>,
    pub invert: bool,
    pub tune_phase_deg: Option<f64>,
    pub gain_db: Option<f64>,
    pub distance_m: Option<f64>,
    pub avr_distance_m: Option<f64>,
    pub phase_deg: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoomModeSnapshot {
    pub hz: Option<f64>,
    pub n: [u32; 3],
    pub label: String,
    pub at_seat: Option<f64>,
    pub t60_s: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoundarySnapshot {
    pub speaker: usize,
    pub wall: Wall,
    pub distance_m: Option<f64>,
    pub side_wall: Wall,
    pub side_distance_m: Option<f64>,
    pub end_wall: Wall,
    pub end_distance_m: Option<f64>,
    pub floor_m: Option<f64>,
    pub dip_hz: Option<f64>,
    pub dip_db: Option<f64>,
    pub ripple_db: Option<f64>,
    pub floor_hz: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerReflectionSnapshot {
    pub speaker: usize,
    pub wall: Wall,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub extra_m: Option<f64>,
    pub delay_ms: Option<f64>,
    pub level_db: Option<f64>,
    pub treated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FloorReflectionSnapshot {
    pub speaker: usize,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub on_rug: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OccludedSpeakerSnapshot {
    pub speaker: usize,
    pub by_object: Option<usize>,
    pub loss_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerTipSnapshot {
    pub kind: String,
    pub text: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerBassComponentSnapshot {
    pub speaker_index: usize,
    pub label: String,
    pub short_label: String,
    pub is_sub: bool,
    pub rough_db: Option<f64>,
    pub curve_db: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerPlotsSnapshot {
    pub grid_hz: Vec<f64>,
    pub system_curve_db: Vec<Option<f64>>,
    pub target_curve_db: Vec<Option<f64>>,
    pub seat_spread_lo_db: Option<Vec<Option<f64>>>,
    pub seat_spread_hi_db: Option<Vec<Option<f64>>>,
    pub components: Vec<PlannerBassComponentSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlannerAnalysisSnapshot {
    pub scores: PlannerScoresSnapshot,
    pub schroeder_hz: Option<f64>,
    pub effective_crossover_hz: Option<f64>,
    pub stereo_angle_deg: Option<f64>,
    pub distance_diff_m: Option<f64>,
    pub sub_alignments: Vec<PlannedSubAlignmentSnapshot>,
    pub sub_align_rms_before_db: Option<f64>,
    pub sub_align_eff_before_db: Option<f64>,
    pub sub_align_eff_after_db: Option<f64>,
    pub modes: Vec<RoomModeSnapshot>,
    pub boundaries: Vec<BoundarySnapshot>,
    pub reflections: Vec<PlannerReflectionSnapshot>,
    pub floor_reflections: Vec<FloorReflectionSnapshot>,
    pub occluded: Vec<OccludedSpeakerSnapshot>,
    pub tips: Vec<PlannerTipSnapshot>,
    pub plots: PlannerPlotsSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AcousticsEarlyReflectionSnapshot {
    pub speaker: usize,
    pub surface: String,
    pub material: String,
    pub point: Point3,
    pub delay_ms: Option<f64>,
    pub level_db: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpeakerAcousticsSnapshot {
    pub speaker: usize,
    pub distance_m: Option<f64>,
    pub wall_blocked: bool,
    pub blocked_by: Vec<usize>,
    pub shadow_db: Vec<Option<f64>>,
    pub clear_below_m: Vec<Option<f64>>,
    pub rt60: Vec<Option<f64>>,
    pub edt: Vec<Option<f64>>,
    pub c50: Vec<Option<f64>>,
    pub c80: Vec<Option<f64>>,
    pub dr_db: Vec<Option<f64>>,
    pub reflections: Vec<AcousticsEarlyReflectionSnapshot>,
    pub echogram_1ms_db: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AbsorptionEntrySnapshot {
    pub name: String,
    pub sabins_m2: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AcousticsSnapshot {
    pub bands_hz: Vec<f64>,
    pub volume_m3: Option<f64>,
    pub surface_m2: Option<f64>,
    pub schroeder_hz: Option<f64>,
    pub rt_mid_s: Option<f64>,
    pub eyring_s: Vec<Option<f64>>,
    pub sabine_s: Vec<Option<f64>>,
    pub rt60_s: Vec<Option<f64>>,
    pub edt_s: Vec<Option<f64>>,
    pub c50_db: Vec<Option<f64>>,
    pub c80_db: Vec<Option<f64>>,
    pub dr_db: Vec<Option<f64>>,
    pub absorption: Vec<AbsorptionEntrySnapshot>,
    pub echogram_1ms_db: Vec<Option<f64>>,
    pub speakers: Vec<SpeakerAcousticsSnapshot>,
    pub tips: Vec<PlannerTipSnapshot>,
}

// ---- Simulated vs. Measured Comparison ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeakResidualSnapshot {
    pub freq_hz: f64,
    /// `measured_aligned_db - simulated_db` at `freq_hz`.
    pub delta_db: f64,
    pub simulated_db: f64,
    pub measured_aligned_db: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BandErrorSnapshot {
    pub label: String,
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub sample_count: usize,
    pub rms_error_db: Option<f64>,
    pub mae_db: Option<f64>,
    pub mean_bias_db: Option<f64>,
    pub pearson_r: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CurveComparisonSnapshot {
    pub label: String,
    pub overlap_band_hz: (f64, f64),
    /// Constant dB added to the raw measured curve to match mean level with the simulated curve.
    pub level_offset_db: Option<f64>,
    pub rms_error_db: Option<f64>,
    pub mae_db: Option<f64>,
    pub pearson_r: Option<f64>,
    /// Point where simulated exceeds measured by the largest margin (most negative residual).
    pub max_overpredict: Option<PeakResidualSnapshot>,
    /// Point where measured exceeds simulated by the largest margin (most positive residual).
    pub max_underpredict: Option<PeakResidualSnapshot>,
    pub band_errors: Vec<BandErrorSnapshot>,
    pub grid_hz: Vec<f64>,
    pub simulated_db: Vec<Option<f64>>,
    pub measured_aligned_db: Vec<Option<f64>>,
    pub residual_db: Vec<Option<f64>>,
    pub target_db: Option<Vec<Option<f64>>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpeakerDistanceComparisonSnapshot {
    pub role: Role,
    pub planner_label: String,
    pub measured_label: String,
    pub simulated_m: Option<f64>,
    pub measured_m: Option<f64>,
    pub delta_m: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScalarComparisonSnapshot {
    pub simulated_score_overall: Option<f64>,
    pub measured_score_overall: Option<f64>,
    pub simulated_score_bass: Option<f64>,
    pub measured_score_bass: Option<f64>,
    pub simulated_score_image: Option<f64>,
    pub measured_score_image: Option<f64>,
    #[serde(default)]
    pub simulated_score_reflections: Option<f64>,
    #[serde(default)]
    pub measured_score_reflections: Option<f64>,
    pub simulated_roughness_db: Option<f64>,
    pub measured_roughness_db: Option<f64>,
    pub simulated_schroeder_hz: Option<f64>,
    pub simulated_crossover_hz: Option<f64>,
    pub measured_crossover_hz: Option<f64>,
    pub simulated_stereo_angle_deg: Option<f64>,
    pub measured_stereo_angle_deg: Option<f64>,
    pub simulated_strongest_early_delay_ms: Option<f64>,
    pub simulated_strongest_early_level_db: Option<f64>,
    pub measured_strongest_early_delay_ms: Option<f64>,
    pub measured_strongest_early_level_db: Option<f64>,
    pub speaker_distances: Vec<SpeakerDistanceComparisonSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimVsMeasuredSnapshot {
    pub measured_position_index: usize,
    pub measured_position_name: String,
    pub measured_source: String,
    pub system_bass: Option<CurveComparisonSnapshot>,
    pub per_speaker_bass: Vec<CurveComparisonSnapshot>,
    pub scalars: ScalarComparisonSnapshot,
    /// Configuration differences between Room Planner and Measure that could affect comparison.
    pub config_mismatches: Vec<String>,
}
