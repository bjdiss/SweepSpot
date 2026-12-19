//! Serializable schema structs for Measure, Bass Graphs, and EQ Studio debug snapshot sections.

use crate::session::{Provenance, TakeKind};
use serde::{Deserialize, Serialize};
use sph_core::channels::Role;
use sph_core::eq::{ChannelEq, EqConfig, EqFilter, EqMetrics};
use sph_core::score::{EarlyReflections, SpeakerScore, TonalFit};
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::SubTune;
use sph_core::sum::{MemberCfg, SubSetting, Xover};
use std::collections::BTreeMap;

// ---- Ranking & Chain ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RankingSummarySnapshot {
    pub sigma_take: Option<f64>,
    pub evidence: Option<f64>,
    pub leader_position_index: Option<usize>,
    pub lead_pts: Option<f64>,
    pub lead_sigma: Option<f64>,
    pub suggest_repeat: bool,
    pub tied_position_indices: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChainProbeSnapshot {
    pub gain_db: Option<f64>,
    pub level_error_db: Option<f64>,
    pub bass_tilt_db: Option<f64>,
    pub treble_tilt_db: Option<f64>,
    pub shape_rms_db: Option<f64>,
    pub snr_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChainReportSnapshot {
    pub ok: bool,
    pub problems: Vec<String>,
    pub thd_bass_hz: Option<f64>,
    pub thd_bass_pct: Option<f64>,
    pub thd_mid_hz: Option<f64>,
    pub thd_mid_pct: Option<f64>,
    pub probes: Vec<ChainProbeSnapshot>,
}

// ---- Measure ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeasureSnapshot {
    pub position_count: usize,
    pub active_count: usize,
    pub hidden_count: usize,
    pub positions: Vec<MeasuredPositionSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeasuredPositionSnapshot {
    pub index: usize,
    pub name: String,
    pub note: String,
    pub auto_note: String,
    pub speaker_notes: BTreeMap<usize, String>,
    pub hidden: bool,
    pub is_selected: bool,
    pub is_compare: bool,
    pub is_best: bool,
    pub sub_align_manual: bool,
    pub manual_subs: BTreeMap<usize, SubTune>,
    pub take_count: usize,
    pub points: Vec<usize>,
    pub takes: Vec<TakeSummarySnapshot>,
    pub eval: Option<PositionEvalSnapshot>,
    pub main_report: MainReportSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TakeSummarySnapshot {
    pub index: usize,
    pub kind: TakeKind,
    pub point: usize,
    pub channel_count: usize,
    pub roles: Vec<Role>,
    pub moved: Option<Vec<usize>>,
    pub ref_distance_m: Option<f64>,
    pub stereo_sub: StereoSubKind,
    pub stereo_sub_crossover_hz: Option<f64>,
    pub provenance: Provenance,
    pub sample_rate_hz: Option<f64>,
    pub input_rate_hz: Option<f64>,
    pub reference_channel: usize,
    pub ir_lengths: Vec<(usize, usize)>,
    pub clock_drift_ppm: Option<f64>,
    pub latency_ms: Option<f64>,
    pub repeatability_db: Option<f64>,
    pub min_snr_db: Option<f64>,
    pub input_peak_dbfs: Option<f64>,
    pub warnings: Vec<String>,
    pub chain_notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScoreComponentSnapshot {
    pub kind: String,
    pub label: String,
    pub weight: f64,
    pub value_01: Option<f64>,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlignmentSnapshot {
    pub cfg: Vec<MemberCfg>,
    pub subs: Vec<SubSetting>,
    pub rms_before_db: Option<f64>,
    pub rms_after_db: Option<f64>,
    pub efficiency_before_db: Option<f64>,
    pub efficiency_after_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RingingSnapshot {
    pub freq_hz: Option<f64>,
    pub decay_ms: Option<f64>,
    pub open: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemViewSnapshot {
    pub label: String,
    pub channels: Vec<usize>,
    pub effective_crossover_hz: Option<f64>,
    pub active_subs: Vec<SubSetting>,
    pub alignment: Option<AlignmentSnapshot>,
    pub band_hz: (f64, f64),
    pub extension_hz: Option<f64>,
    pub roughness_db: Option<f64>,
    pub consistency_db: Option<f64>,
    pub level_vs_target_db: Option<f64>,
    pub ringing: Option<RingingSnapshot>,
    pub notes: Vec<String>,
    pub grid_hz: Vec<f64>,
    pub curve_db: Vec<Option<f64>>,
    pub curve_as_measured_db: Option<Vec<Option<f64>>>,
    pub power_sum_db: Vec<Option<f64>>,
    pub spread_lo_db: Option<Vec<Option<f64>>>,
    pub spread_hi_db: Option<Vec<Option<f64>>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrossoverCandidateSnapshot {
    pub freq_hz: f64,
    pub assess_score: Option<f64>,
    pub rank_score: Option<f64>,
    pub roughness_db: Option<f64>,
    pub consistency_db: Option<f64>,
    pub ringing_ms: Option<f64>,
    pub summation_db: Option<f64>,
    pub penalty_pts: Option<f64>,
    pub cautions: Vec<String>,
    pub caution_detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrossoverRecommendationSnapshot {
    pub recommended_hz: f64,
    pub recommended_index: usize,
    pub current_index: Option<usize>,
    pub current_is_good: bool,
    pub mains_extension_hz: Option<f64>,
    pub mains_safe_floor_hz: Option<f64>,
    pub sub_upper_hz: Option<f64>,
    pub sub_safe_ceiling_hz: Option<f64>,
    pub mains_thd_alert_hz: Option<f64>,
    pub mains_thd_alert_pct: Option<f64>,
    pub bass_management_suspected: bool,
    pub sub_count: usize,
    pub capability_line: String,
    pub summary: String,
    pub warning: Option<String>,
    pub candidates: Vec<CrossoverCandidateSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PositionEvalSnapshot {
    pub score: Option<f64>,
    pub full_score: Option<f64>,
    pub sigma: Option<f64>,
    pub p_best: Option<f64>,
    pub verdict: String,
    pub extra_points: bool,
    pub points_used: Vec<usize>,
    pub takes_used: usize,
    pub components: Vec<ScoreComponentSnapshot>,
    pub system: Option<SystemViewSnapshot>,
    pub crossover_recommendation: Option<CrossoverRecommendationSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureSnapshot {
    pub freq_hz: Option<f64>,
    pub level_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HintSnapshot {
    pub kind: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreferenceScoreSnapshot {
    pub score: Option<f64>,
    pub nbd_on_db: Option<f64>,
    pub nbd_pir_db: Option<f64>,
    pub lfx_hz: Option<f64>,
    pub sm_pir: Option<f64>,
    pub bass_vs_target_db: Option<f64>,
    pub target_rms_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupDelaySnapshot {
    pub total_ms: Vec<Option<f64>>,
    pub min_phase_ms: Vec<Option<f64>>,
    pub excess_ms: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpeakerReportSnapshot {
    pub channel: usize,
    pub label: String,
    pub role: Role,
    pub is_sub: bool,
    pub is_reference: bool,
    pub level_abs_db: Option<f64>,
    pub level_db: Option<f64>,
    pub delay_ms: Option<f64>,
    pub distance_m: Option<f64>,
    pub bass_rough_db: Option<f64>,
    pub bass_band_hz: Option<(f64, f64)>,
    pub dip: Option<FeatureSnapshot>,
    pub peak: Option<FeatureSnapshot>,
    pub snr_db: Option<f64>,
    pub preference: Option<PreferenceScoreSnapshot>,
    pub tonal: Option<TonalFit>,
    pub tonal_band_hz: Option<(f64, f64)>,
    pub early: Option<EarlyReflections>,
    pub ringing: Option<RingingSnapshot>,
    pub score: SpeakerScore,
    pub notes: Vec<HintSnapshot>,
    pub curve_db: Vec<Option<f64>>,
    pub bass_db: Vec<Option<f64>>,
    pub group_delay: Option<GroupDelaySnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairReportSnapshot {
    pub left_index: usize,
    pub right_index: usize,
    pub name: String,
    pub distance_diff_cm: Option<f64>,
    pub level_diff_db: Option<f64>,
    pub response_diff_db: Option<f64>,
    pub symmetry: Option<f64>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelSettingSnapshot {
    pub channel: usize,
    pub label: String,
    pub distance_m: Option<f64>,
    pub delay_ms: Option<f64>,
    pub trim_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MainReportSnapshot {
    pub grid_hz: Vec<f64>,
    pub bass_grid_hz: Vec<f64>,
    pub speakers: Vec<SpeakerReportSnapshot>,
    pub pairs: Vec<PairReportSnapshot>,
    pub channel_settings: Vec<ChannelSettingSnapshot>,
}

// ---- Bass Graphs ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BassOverrideSnapshot {
    pub enabled: bool,
    pub gain_db: f64,
    pub delay_ms: f64,
    pub invert: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BassComponentSnapshot {
    pub id: usize,
    pub label: String,
    pub short_label: String,
    pub is_sub: bool,
    pub enabled: bool,
    pub overrides: BassOverrideSnapshot,
    pub base_delay_ms: Option<f64>,
    pub base_gain_db: Option<f64>,
    pub base_invert: bool,
    pub roughness_delta_db: Option<f64>,
    pub worst_cancel: Option<(f64, f64)>,
    pub best_boost: Option<(f64, f64)>,
    pub verdict: String,
    pub curve_db: Vec<Option<f64>>,
    pub compare_sum_db: Vec<Option<f64>>,
    pub impact_db: Vec<Option<f64>>,
    pub phase_vs_rest_deg: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BassBreakdownSnapshot {
    pub source_label: String,
    pub grid_hz: Vec<f64>,
    pub band_hz: (f64, f64),
    pub crossover_hz: Option<f64>,
    pub active_count: usize,
    pub has_overrides: bool,
    pub roughness_db: Option<f64>,
    pub baseline_roughness_db: Option<f64>,
    pub mean_interference_db: Option<f64>,
    pub worst_cancellation: Option<(f64, f64)>,
    pub note: Option<String>,
    pub coherent_sum_db: Vec<Option<f64>>,
    pub power_sum_db: Vec<Option<f64>>,
    pub interference_db: Vec<Option<f64>>,
    pub baseline_sum_db: Vec<Option<f64>>,
    pub spread_lo_db: Option<Vec<Option<f64>>>,
    pub spread_hi_db: Option<Vec<Option<f64>>>,
    pub target_db: Option<Vec<Option<f64>>>,
    pub components: Vec<BassComponentSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BassGraphsSnapshot {
    pub source_mode: String,
    pub measured_pos_id: Option<usize>,
    pub range_index: i32,
    pub show_target: bool,
    pub show_power_sum: bool,
    pub bottom_mode: i32,
    pub layout_mode: i32,
    pub focused_planner: Option<usize>,
    pub focused_measured: Option<usize>,
    pub overrides_planner: Vec<BassOverrideSnapshot>,
    pub overrides_measured: Vec<BassOverrideSnapshot>,
    pub planner_breakdown: Option<BassBreakdownSnapshot>,
    pub measured_breakdown: Option<BassBreakdownSnapshot>,
}

// ---- EQ Studio ----

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EqChannelInputSnapshot {
    pub channel: usize,
    pub label: String,
    pub is_sub: bool,
    pub xover: Xover,
    pub f_low_hz: Option<f64>,
    pub f_high_hz: Option<f64>,
    pub base_delay_ms: Option<f64>,
    pub base_gain_db: Option<f64>,
    pub base_invert: bool,
    pub seat_count: usize,
    pub ir_len: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EqInputSummarySnapshot {
    pub fs_hz: f64,
    pub source_name: String,
    pub is_measured: bool,
    pub room_schroeder_hz: Option<f64>,
    pub crossover_hz: Option<f64>,
    pub seat_labels: Vec<String>,
    pub seat_weights: Vec<Option<f64>>,
    pub has_calibration: bool,
    pub channels: Vec<EqChannelInputSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MimoFirSummarySnapshot {
    pub fs_hz: f64,
    pub tap_len: usize,
    pub causal_delay_samples: usize,
    pub active_band_hz: (f64, f64),
    pub embeds_channel_dsp: bool,
    pub entry_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EqResultSnapshot {
    pub metrics: EqMetrics,
    pub channels: Vec<ChannelEq>,
    pub shared_filters: Vec<EqFilter>,
    pub mimo_fir: Option<MimoFirSummarySnapshot>,
    pub grid_hz: Vec<f64>,
    pub before_system_db: Vec<Option<f64>>,
    pub after_system_db: Vec<Option<f64>>,
    pub target_aligned_db: Vec<Option<f64>>,
    pub target_lo_db: Vec<Option<f64>>,
    pub target_hi_db: Vec<Option<f64>>,
    pub filter_transfer_db: Vec<Option<f64>>,
    pub before_seats_db: Vec<Vec<Option<f64>>>,
    pub after_seats_db: Vec<Vec<Option<f64>>>,
    pub per_channel_before_db: Vec<(usize, String, Vec<Option<f64>>)>,
    pub per_channel_after_db: Vec<(usize, String, Vec<Option<f64>>)>,
    pub decay_grid_hz: Vec<f64>,
    pub before_decay: Vec<RingingSnapshot>,
    pub after_decay: Vec<RingingSnapshot>,
    pub gd_grid_hz: Vec<f64>,
    pub before_gd: GroupDelaySnapshot,
    pub after_gd: GroupDelaySnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EqStudioSnapshot {
    pub source_mode: String,
    pub measured_pos_id: Option<usize>,
    pub range_index: i32,
    pub bottom_tab: i32,
    pub show_before: bool,
    pub show_target: bool,
    pub show_filter_curve: bool,
    pub bypass: bool,
    pub config: EqConfig,
    pub input_summary: Option<EqInputSummarySnapshot>,
    pub result: Option<EqResultSnapshot>,
}
