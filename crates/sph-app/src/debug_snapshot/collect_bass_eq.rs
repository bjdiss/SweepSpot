//! Builders converting Bass Graphs and EQ Studio controller state into snapshot structs.

use super::collect_measure::{build_group_delay, build_ringing};
use super::schema::{
    fin, fin_opt, fin_vec, BassBreakdownSnapshot, BassComponentSnapshot, BassGraphsSnapshot, BassOverrideSnapshot,
    EqChannelInputSnapshot, EqInputSummarySnapshot, EqResultSnapshot, EqStudioSnapshot, MimoFirSummarySnapshot,
};
use sph_core::bass_breakdown::{BassBreakdown, ComponentOverride, ImpactVerdict};
use sph_core::eq::{EqConfig, EqInput, EqResult};

/// Live controller snapshot pulled from `bass_view`.
#[derive(Clone, Debug)]
pub struct BassLiveData {
    pub source_mode: i32,
    pub measured_pos_id: Option<usize>,
    pub range_index: i32,
    pub show_target: bool,
    pub show_power_sum: bool,
    pub bottom_mode: i32,
    pub layout_mode: i32,
    pub focused_planner: Option<usize>,
    pub focused_measured: Option<usize>,
    pub overrides_planner: Vec<ComponentOverride>,
    pub overrides_measured: Vec<ComponentOverride>,
    pub planner_breakdown: Option<BassBreakdown>,
    pub measured_breakdown: Option<BassBreakdown>,
}

/// Live controller snapshot pulled from `eq_view`.
#[derive(Clone, Debug)]
pub struct EqLiveData {
    pub source_mode: i32,
    pub measured_pos_id: Option<usize>,
    pub range_index: i32,
    pub bottom_tab: i32,
    pub show_before: bool,
    pub show_target: bool,
    pub show_filter_curve: bool,
    pub bypass: bool,
    pub cfg: EqConfig,
    pub input: Option<EqInput>,
    pub result: Option<EqResult>,
}

fn source_mode_str(mode: i32) -> String {
    if mode == 1 {
        "measured".to_string()
    } else {
        "planner".to_string()
    }
}

fn verdict_str(v: ImpactVerdict) -> String {
    match v {
        ImpactVerdict::Helps => "helps",
        ImpactVerdict::Neutral => "neutral",
        ImpactVerdict::Hurts => "hurts",
        ImpactVerdict::Solo => "solo",
        ImpactVerdict::Muted => "muted",
    }
    .to_string()
}

fn build_override(o: ComponentOverride) -> BassOverrideSnapshot {
    BassOverrideSnapshot { enabled: o.enabled, gain_db: o.gain_db, delay_ms: o.delay_ms, invert: o.invert }
}

pub fn build_bass_breakdown_snapshot(bd: &BassBreakdown) -> BassBreakdownSnapshot {
    let (spread_lo_db, spread_hi_db) = match &bd.spread_db {
        Some((lo, hi)) => (Some(fin_vec(lo)), Some(fin_vec(hi))),
        None => (None, None),
    };
    let components = bd
        .components
        .iter()
        .map(|c| BassComponentSnapshot {
            id: c.id,
            label: c.label.clone(),
            short_label: c.short_label.clone(),
            is_sub: c.is_sub,
            enabled: c.enabled,
            overrides: build_override(c.overrides),
            base_delay_ms: fin(c.base_delay_ms),
            base_gain_db: fin(c.base_gain_db),
            base_invert: c.base_invert,
            roughness_delta_db: fin_opt(c.roughness_delta_db),
            worst_cancel: c.worst_cancel.and_then(|(f, v)| Some((fin(f)?, fin(v)?))),
            best_boost: c.best_boost.and_then(|(f, v)| Some((fin(f)?, fin(v)?))),
            verdict: verdict_str(c.verdict),
            curve_db: fin_vec(&c.curve_db),
            compare_sum_db: fin_vec(&c.compare_sum_db),
            impact_db: fin_vec(&c.impact_db),
            phase_vs_rest_deg: fin_vec(&c.phase_vs_rest_deg),
        })
        .collect();

    BassBreakdownSnapshot {
        source_label: bd.source_label.clone(),
        grid_hz: bd.grid.clone(),
        band_hz: bd.band,
        crossover_hz: fin_opt(bd.crossover_hz),
        active_count: bd.active_count,
        has_overrides: bd.has_overrides,
        roughness_db: fin(bd.roughness_db),
        baseline_roughness_db: fin(bd.baseline_roughness_db),
        mean_interference_db: fin(bd.mean_interference_db),
        worst_cancellation: bd.worst_cancellation.and_then(|(f, v)| Some((fin(f)?, fin(v)?))),
        note: bd.note.clone(),
        coherent_sum_db: fin_vec(&bd.coherent_sum_db),
        power_sum_db: fin_vec(&bd.power_sum_db),
        interference_db: fin_vec(&bd.interference_db),
        baseline_sum_db: fin_vec(&bd.baseline_sum_db),
        spread_lo_db,
        spread_hi_db,
        target_db: bd.target_db.as_deref().map(fin_vec),
        components,
    }
}

pub fn build_bass_graphs_snapshot(data: &BassLiveData) -> BassGraphsSnapshot {
    BassGraphsSnapshot {
        source_mode: source_mode_str(data.source_mode),
        measured_pos_id: data.measured_pos_id,
        range_index: data.range_index,
        show_target: data.show_target,
        show_power_sum: data.show_power_sum,
        bottom_mode: data.bottom_mode,
        layout_mode: data.layout_mode,
        focused_planner: data.focused_planner,
        focused_measured: data.focused_measured,
        overrides_planner: data.overrides_planner.iter().copied().map(build_override).collect(),
        overrides_measured: data.overrides_measured.iter().copied().map(build_override).collect(),
        planner_breakdown: data.planner_breakdown.as_ref().map(build_bass_breakdown_snapshot),
        measured_breakdown: data.measured_breakdown.as_ref().map(build_bass_breakdown_snapshot),
    }
}

pub fn build_eq_input_summary(inp: &EqInput) -> EqInputSummarySnapshot {
    EqInputSummarySnapshot {
        fs_hz: inp.fs,
        source_name: inp.source_name.clone(),
        is_measured: inp.is_measured,
        room_schroeder_hz: fin_opt(inp.room_schroeder_hz),
        crossover_hz: fin_opt(inp.crossover_hz),
        seat_labels: inp.seat_labels.clone(),
        seat_weights: fin_vec(&inp.seat_weights),
        has_calibration: inp.calibration.is_some(),
        channels: inp
            .channels
            .iter()
            .map(|c| EqChannelInputSnapshot {
                channel: c.channel,
                label: c.label.clone(),
                is_sub: c.is_sub,
                xover: c.xover,
                f_low_hz: fin(c.f_low_hz),
                f_high_hz: fin(c.f_high_hz),
                base_delay_ms: fin(c.base_delay_ms),
                base_gain_db: fin(c.base_gain_db),
                base_invert: c.base_invert,
                seat_count: c.seat_irs.len(),
                ir_len: c.seat_irs.first().map_or(0, Vec::len),
            })
            .collect(),
    }
}

pub fn build_eq_result_snapshot(res: &EqResult) -> EqResultSnapshot {
    let mimo_fir = res.mimo_fir.as_ref().map(|m| MimoFirSummarySnapshot {
        fs_hz: m.fs,
        tap_len: m.tap_len,
        causal_delay_samples: m.causal_delay_samples,
        active_band_hz: m.active_band_hz,
        embeds_channel_dsp: m.embeds_channel_dsp,
        entry_count: m.entries.len(),
    });
    EqResultSnapshot {
        metrics: res.metrics.clone(),
        channels: res.channels.clone(),
        shared_filters: res.shared_filters.clone(),
        mimo_fir,
        grid_hz: res.grid_hz.clone(),
        before_system_db: fin_vec(&res.before_system_db),
        after_system_db: fin_vec(&res.after_system_db),
        target_aligned_db: fin_vec(&res.target_aligned_db),
        target_lo_db: fin_vec(&res.target_lo_db),
        target_hi_db: fin_vec(&res.target_hi_db),
        filter_transfer_db: fin_vec(&res.filter_transfer_db),
        before_seats_db: res.before_seats_db.iter().map(|s| fin_vec(s)).collect(),
        after_seats_db: res.after_seats_db.iter().map(|s| fin_vec(s)).collect(),
        per_channel_before_db: res
            .per_channel_before_db
            .iter()
            .map(|(ch, lbl, v)| (*ch, lbl.clone(), fin_vec(v)))
            .collect(),
        per_channel_after_db: res
            .per_channel_after_db
            .iter()
            .map(|(ch, lbl, v)| (*ch, lbl.clone(), fin_vec(v)))
            .collect(),
        decay_grid_hz: res.decay_grid_hz.clone(),
        before_decay: res.before_decay.iter().copied().map(build_ringing).collect(),
        after_decay: res.after_decay.iter().copied().map(build_ringing).collect(),
        gd_grid_hz: res.gd_grid_hz.clone(),
        before_gd: build_group_delay(&res.before_gd),
        after_gd: build_group_delay(&res.after_gd),
    }
}

pub fn build_eq_studio_snapshot(data: &EqLiveData) -> EqStudioSnapshot {
    EqStudioSnapshot {
        source_mode: source_mode_str(data.source_mode),
        measured_pos_id: data.measured_pos_id,
        range_index: data.range_index,
        bottom_tab: data.bottom_tab,
        show_before: data.show_before,
        show_target: data.show_target,
        show_filter_curve: data.show_filter_curve,
        bypass: data.bypass,
        config: data.cfg.clone(),
        input_summary: data.input.as_ref().map(build_eq_input_summary),
        result: data.result.as_ref().map(build_eq_result_snapshot),
    }
}
