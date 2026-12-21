//! Builders converting Measure & App state (`State`, `Position`, `Ranking`, `MeasurementReport`)
//! into [`AppSnapshot`] and [`MeasureSnapshot`].

use super::schema::{
    fin, fin_opt, fin_vec, AlignmentSnapshot, AppSnapshot, AudioSetupSnapshot, ChainProbeSnapshot, ChainReportSnapshot,
    ChannelSettingSnapshot, CrossoverCandidateSnapshot, CrossoverRecommendationSnapshot, EffectiveOptionsSnapshot,
    FeatureSnapshot, GroupDelaySnapshot, HintSnapshot, MainReportSnapshot, MeasureSnapshot, MeasureUiStateSnapshot,
    MeasuredPositionSnapshot, PairReportSnapshot, PositionEvalSnapshot, PreferenceScoreSnapshot,
    RankingSummarySnapshot, RingingSnapshot, ScoreComponentSnapshot, SpeakerReportSnapshot, SystemViewSnapshot,
    TakeSummarySnapshot,
};
use crate::app::{State, StereoTuneMode, SMOOTHING};
use crate::model::{Eval, Options, Position, Ranking};
use crate::settings::Settings;
use sph_core::assess::{Component, SystemView};
use sph_core::calibration::Calibration;
use sph_core::chain::ChainReport;
use sph_core::crossover::CrossoverRecommendation;
use sph_core::groupdelay::{GroupDelay, Ringing};
use sph_core::insights::{bass_grid, HintKind, MeasurementReport};
use sph_core::ranking::Verdict;
use sph_core::room::Geometry;

pub fn app_mode_name(mode: i32) -> String {
    match mode {
        0 => "planner",
        1 => "measure",
        2 => "bass",
        3 => "eq",
        4 => "sound_lab",
        _ => "unknown",
    }
    .to_string()
}

fn stereo_tune_name(mode: StereoTuneMode) -> String {
    match mode {
        StereoTuneMode::Both => "both",
        StereoTuneMode::Left => "left",
        StereoTuneMode::Right => "right",
    }
    .to_string()
}

fn verdict_name(v: Verdict) -> String {
    match v {
        Verdict::ClearBest => "clear_best",
        Verdict::Tied => "tied",
        Verdict::Behind => "behind",
        Verdict::Only => "only",
    }
    .to_string()
}

fn hint_kind_name(k: HintKind) -> String {
    match k {
        HintKind::Dip => "dip",
        HintKind::Peak => "peak",
        HintKind::Reflection => "reflection",
        HintKind::BassLevel => "bass_level",
        HintKind::Noise => "noise",
        HintKind::Info => "info",
    }
    .to_string()
}

pub fn build_ringing(r: Ringing) -> RingingSnapshot {
    RingingSnapshot { freq_hz: fin(r.freq_hz), decay_ms: fin(r.decay_ms), open: r.open }
}

pub fn build_group_delay(gd: &GroupDelay) -> GroupDelaySnapshot {
    GroupDelaySnapshot {
        total_ms: fin_vec(&gd.total_ms),
        min_phase_ms: fin_vec(&gd.min_phase_ms),
        excess_ms: fin_vec(&gd.excess_ms),
    }
}

pub fn build_effective_options(settings: &Settings, opts: &Options) -> EffectiveOptionsSnapshot {
    EffectiveOptionsSnapshot {
        smoothing_oct: opts.report.smoothing,
        speed_of_sound_m_s: opts.speed_of_sound(),
        temperature_c: settings.temperature_c(),
        target: opts.report.target,
        eq_plan: opts.report.eq_plan,
        crossover_hz: opts.assess.crossover_hz,
        crossover_auto: opts.assess.auto_crossover,
        crossover_mode: opts.assess.crossover_mode,
        align_subs: opts.assess.align_subs,
        include_image: opts.assess.include_image,
        rating_limits: settings.rating_limits(),
        sweep_limits: settings.sweep_limits(),
        mic_points: settings.mic_points(),
        mic_spacing_m: settings.mic_spacing_m(),
    }
}

pub fn build_ranking_summary(ranking: &Ranking) -> Option<RankingSummarySnapshot> {
    let r = ranking.ranked.as_ref()?;
    Some(RankingSummarySnapshot {
        sigma_take: fin(ranking.sigma_take),
        evidence: fin(ranking.evidence),
        leader_position_index: Some(r.leader),
        lead_pts: fin(r.lead),
        lead_sigma: fin(r.lead_sigma),
        suggest_repeat: r.suggest_repeat,
        tied_position_indices: r.tied.clone(),
    })
}

fn build_chain_report(chain: &ChainReport) -> ChainReportSnapshot {
    ChainReportSnapshot {
        ok: chain.ok,
        problems: chain.problems.clone(),
        thd_bass_hz: chain.thd_bass.and_then(|t| fin(t.freq_hz)),
        thd_bass_pct: chain.thd_bass.and_then(|t| fin(t.percent)),
        thd_mid_hz: chain.thd_mid.and_then(|t| fin(t.freq_hz)),
        thd_mid_pct: chain.thd_mid.and_then(|t| fin(t.percent)),
        probes: chain
            .probes
            .iter()
            .map(|p| ChainProbeSnapshot {
                gain_db: fin(p.gain_db),
                level_error_db: fin(p.level_error_db),
                bass_tilt_db: fin(p.bass_tilt_db),
                treble_tilt_db: fin(p.treble_tilt_db),
                shape_rms_db: fin(p.shape_rms_db),
                snr_db: fin(p.snr_db),
            })
            .collect(),
    }
}

/// Build [`AppSnapshot`] from live app [`State`].
pub fn build_app_snapshot_live(st: &State, active_tab_index: i32) -> AppSnapshot {
    let opts = st.options();
    let input_dev = st.inputs.get(st.input);
    let output_dev = st.outputs.get(st.output);
    let audio_setup = AudioSetupSnapshot {
        input_id: input_dev.map(|d| d.id.clone()).or_else(|| st.settings.input_id.clone()),
        input_name: input_dev.map(|d| d.name.clone()),
        output_id: output_dev.map(|d| d.id.clone()).or_else(|| st.settings.output_id.clone()),
        output_name: output_dev.map(|d| d.name.clone()),
        output_channels: st.output_channels,
        enabled_channels: st.enabled_channels(),
        roles: st.roles.clone(),
        effective_reference_channel: st.effective_reference(),
        calibration_path: st.settings.calibration_path.as_ref().map(|p| p.display().to_string()),
        calibration_fingerprint: st.calibration.as_ref().map(|c| c.fingerprint()),
        calibration_summary: st.calibration.as_ref().map(|c| c.summary()),
        demo_session: st.demo_session,
        session_path: st.session_path.as_ref().map(|p| p.display().to_string()),
        geometry: st.geometry.clone(),
    };
    let ui_state = MeasureUiStateSnapshot {
        selected_position: st.selected,
        selected_position_name: st.selected.and_then(|i| st.positions.get(i)).map(|p| p.name.clone()),
        compare_position: st.compare,
        compare_position_name: st.compare.and_then(|i| st.positions.get(i)).map(|p| p.name.clone()),
        focus_channel: st.focus,
        stereo_tune: stereo_tune_name(st.stereo_tune),
        pending_note: st.pending_note.clone(),
        busy: st.busy,
        reanalysing: st.reanalysing,
        state_version: st.version,
        moved_channels: st.moved.iter().copied().collect(),
    };
    AppSnapshot {
        active_tab: app_mode_name(active_tab_index),
        settings: st.settings.clone(),
        effective_options: build_effective_options(&st.settings, &opts),
        audio_setup,
        ui_state,
        ranking: build_ranking_summary(&st.ranking),
        chain_report: st.chain.as_ref().map(build_chain_report),
    }
}

/// Build [`AppSnapshot`] from offline/CLI components (no live audio devices or window).
#[allow(clippy::too_many_arguments)]
pub fn build_app_snapshot_offline(
    settings: &Settings,
    opts: &Options,
    calibration: Option<&Calibration>,
    geometry: Option<&Geometry>,
    session_path: Option<&std::path::Path>,
    positions: &[Position],
    selected: Option<usize>,
    ranking: &Ranking,
) -> AppSnapshot {
    let audio_setup = AudioSetupSnapshot {
        input_id: settings.input_id.clone(),
        input_name: None,
        output_id: settings.output_id.clone(),
        output_name: None,
        output_channels: positions.first().map(|p| p.main().data.channel_count).unwrap_or(2),
        enabled_channels: Vec::new(),
        roles: positions.first().map(|p| p.main().data.roles.clone()).unwrap_or_default(),
        effective_reference_channel: positions.first().map(|p| p.main().data.measurement.reference_channel),
        calibration_path: settings.calibration_path.as_ref().map(|p| p.display().to_string()),
        calibration_fingerprint: calibration.map(|c| c.fingerprint()),
        calibration_summary: calibration.map(|c| c.summary()),
        demo_session: false,
        session_path: session_path.map(|p| p.display().to_string()),
        geometry: geometry.cloned(),
    };
    let ui_state = MeasureUiStateSnapshot {
        selected_position: selected,
        selected_position_name: selected.and_then(|i| positions.get(i)).map(|p| p.name.clone()),
        compare_position: None,
        compare_position_name: None,
        focus_channel: None,
        stereo_tune: "both".to_string(),
        pending_note: String::new(),
        busy: false,
        reanalysing: false,
        state_version: 1,
        moved_channels: Vec::new(),
    };
    AppSnapshot {
        active_tab: app_mode_name(settings.app_mode),
        settings: settings.clone(),
        effective_options: build_effective_options(settings, opts),
        audio_setup,
        ui_state,
        ranking: build_ranking_summary(ranking),
        chain_report: None,
    }
}

/// Build [`MeasureSnapshot`] across every measured position.
pub fn build_measure_snapshot(
    positions: &[Position],
    selected: Option<usize>,
    compare: Option<usize>,
    ranking: &Ranking,
    smoothing_index: i32,
) -> MeasureSnapshot {
    let smoothing = SMOOTHING[smoothing_index.clamp(0, 3) as usize];
    let best_idx = ranking.ranked.as_ref().map(|r| r.leader);
    let mut active_count = 0usize;
    let mut hidden_count = 0usize;
    let mut out = Vec::with_capacity(positions.len());

    for (idx, pos) in positions.iter().enumerate() {
        if pos.hidden {
            hidden_count += 1;
        } else {
            active_count += 1;
        }
        out.push(build_position_snapshot(
            idx,
            pos,
            selected == Some(idx),
            compare == Some(idx),
            best_idx == Some(idx),
            smoothing,
        ));
    }

    MeasureSnapshot { position_count: positions.len(), active_count, hidden_count, positions: out }
}

fn build_position_snapshot(
    index: usize,
    pos: &Position,
    is_selected: bool,
    is_compare: bool,
    is_best: bool,
    smoothing: f64,
) -> MeasuredPositionSnapshot {
    let takes = pos
        .takes
        .iter()
        .enumerate()
        .map(|(ti, t)| TakeSummarySnapshot {
            index: ti,
            kind: t.data.kind,
            point: t.data.point,
            channel_count: t.data.channel_count,
            roles: t.data.roles.clone(),
            moved: t.data.moved.clone(),
            ref_distance_m: fin_opt(t.data.ref_distance_m),
            stereo_sub: t.data.stereo_sub,
            stereo_sub_crossover_hz: fin_opt(t.data.stereo_sub_crossover_hz),
            provenance: t.data.provenance.clone(),
            sample_rate_hz: fin(t.data.measurement.fs),
            input_rate_hz: fin(t.data.measurement.input_rate),
            reference_channel: t.data.measurement.reference_channel,
            ir_lengths: t.data.measurement.speakers.iter().map(|s| (s.channel, s.ir.len())).collect(),
            clock_drift_ppm: fin(t.report.clock_drift_ppm),
            latency_ms: fin(t.report.latency_ms),
            repeatability_db: fin_opt(t.report.repeatability_db),
            min_snr_db: fin(t.report.min_snr_db),
            input_peak_dbfs: fin(t.report.input_peak_dbfs),
            warnings: t.report.warnings.clone(),
            chain_notes: t.report.chain_notes.clone(),
        })
        .collect();

    let eval = pos.eval.as_ref().map(build_eval_snapshot);
    let gds = pos.group_delays(smoothing);
    let main_report = build_main_report(pos.report(), &gds);

    MeasuredPositionSnapshot {
        index,
        name: pos.name.clone(),
        note: pos.note.clone(),
        auto_note: pos.auto_note(),
        speaker_notes: pos.speaker_notes.clone(),
        hidden: pos.hidden,
        is_selected,
        is_compare,
        is_best,
        sub_align_manual: pos.sub_align_manual,
        manual_subs: pos.manual_subs.clone(),
        take_count: pos.takes.len(),
        points: pos.points(),
        takes,
        eval,
        main_report,
    }
}

fn build_eval_snapshot(ev: &Eval) -> PositionEvalSnapshot {
    let shown = ev.full_assessment.as_ref().unwrap_or(&ev.assessment);
    let components = shown.components.iter().map(build_score_component).collect();
    PositionEvalSnapshot {
        score: fin(ev.assessment.score),
        full_score: ev.full_assessment.as_ref().and_then(|a| fin(a.score)),
        sigma: fin(ev.sigma),
        p_best: fin(ev.p_best),
        verdict: verdict_name(ev.verdict),
        extra_points: ev.extra_points,
        points_used: shown.points.clone(),
        takes_used: shown.takes,
        components,
        system: shown.system.as_ref().map(build_system_view),
        crossover_recommendation: ev.crossover.as_ref().map(build_crossover_rec),
    }
}

fn build_score_component(c: &Component) -> ScoreComponentSnapshot {
    ScoreComponentSnapshot {
        kind: format!("{:?}", c.kind),
        label: c.kind.label().to_string(),
        weight: c.kind.weight(),
        value_01: fin_opt(c.value),
        detail: c.detail.clone(),
    }
}

fn build_system_view(sv: &SystemView) -> SystemViewSnapshot {
    let alignment = sv.alignment.as_ref().map(|al| AlignmentSnapshot {
        cfg: al.cfg.clone(),
        subs: al.subs.clone(),
        rms_before_db: fin(al.rms_before_db),
        rms_after_db: fin(al.rms_after_db),
        efficiency_before_db: fin(al.efficiency_before_db),
        efficiency_after_db: fin(al.efficiency_after_db),
    });
    let (spread_lo_db, spread_hi_db) = match &sv.spread_db {
        Some((lo, hi)) => (Some(fin_vec(lo)), Some(fin_vec(hi))),
        None => (None, None),
    };
    SystemViewSnapshot {
        label: sv.label.clone(),
        channels: sv.channels.clone(),
        effective_crossover_hz: fin_opt(sv.effective_crossover_hz),
        active_subs: sv.active_subs.clone(),
        alignment,
        band_hz: sv.band,
        extension_hz: fin(sv.extension_hz),
        roughness_db: fin(sv.roughness_db),
        consistency_db: fin_opt(sv.consistency_db),
        level_vs_target_db: fin_opt(sv.level_vs_target_db),
        ringing: sv.ringing.map(build_ringing),
        notes: sv.notes.clone(),
        grid_hz: sv.grid.clone(),
        curve_db: fin_vec(&sv.curve_db),
        curve_as_measured_db: sv.curve_as_measured_db.as_deref().map(fin_vec),
        power_sum_db: fin_vec(&sv.power_sum_db),
        spread_lo_db,
        spread_hi_db,
    }
}

fn build_crossover_rec(rec: &CrossoverRecommendation) -> CrossoverRecommendationSnapshot {
    CrossoverRecommendationSnapshot {
        recommended_hz: rec.recommended_hz,
        recommended_index: rec.recommended_index,
        current_index: rec.current_index,
        current_is_good: rec.current_is_good,
        mains_extension_hz: fin(rec.mains_extension_hz),
        mains_safe_floor_hz: fin(rec.mains_safe_floor_hz),
        sub_upper_hz: fin(rec.sub_upper_hz),
        sub_safe_ceiling_hz: fin(rec.sub_safe_ceiling_hz),
        mains_thd_alert_hz: rec.mains_thd_alert.and_then(|a| fin(a.freq_hz)),
        mains_thd_alert_pct: rec.mains_thd_alert.and_then(|a| fin(a.percent)),
        bass_management_suspected: rec.bass_management_suspected,
        sub_count: rec.sub_count,
        capability_line: rec.capability_line.clone(),
        summary: rec.summary.clone(),
        warning: rec.warning.clone(),
        candidates: rec
            .candidates
            .iter()
            .map(|c| CrossoverCandidateSnapshot {
                freq_hz: c.freq_hz,
                assess_score: fin(c.assess_score),
                rank_score: fin(c.rank_score),
                roughness_db: fin(c.roughness_db),
                consistency_db: fin_opt(c.consistency_db),
                ringing_ms: fin_opt(c.ringing_ms),
                summation_db: fin_opt(c.summation_db),
                penalty_pts: fin(c.penalty_pts),
                cautions: c.cautions.iter().map(|x| format!("{x:?}")).collect(),
                caution_detail: c.caution_detail.clone(),
            })
            .collect(),
    }
}

fn build_main_report(rep: &MeasurementReport, gds: &[GroupDelay]) -> MainReportSnapshot {
    let speakers = rep
        .speakers
        .iter()
        .enumerate()
        .map(|(i, s)| SpeakerReportSnapshot {
            channel: s.channel,
            label: s.label.clone(),
            role: s.role,
            is_sub: s.is_sub,
            is_reference: s.is_reference,
            level_abs_db: fin(s.level_abs_db),
            level_db: fin(s.level_db),
            delay_ms: fin(s.delay_ms),
            distance_m: fin_opt(s.distance_m),
            bass_rough_db: fin(s.bass_rough_db),
            bass_band_hz: s.bass_band,
            dip: s.dip.map(|d| FeatureSnapshot { freq_hz: fin(d.freq_hz), level_db: fin(d.level_db) }),
            peak: s.peak.map(|p| FeatureSnapshot { freq_hz: fin(p.freq_hz), level_db: fin(p.level_db) }),
            snr_db: fin(s.snr_db),
            preference: s.preference.map(|p| PreferenceScoreSnapshot {
                score: fin(p.score),
                nbd_on_db: fin_opt(p.nbd_on_db),
                nbd_pir_db: fin(p.nbd_pir_db),
                lfx_hz: fin(p.lfx_hz),
                sm_pir: fin(p.sm_pir),
                bass_vs_target_db: fin(p.bass_vs_target_db),
                target_rms_db: fin(p.target_rms_db),
            }),
            tonal: s.tonal,
            tonal_band_hz: s.tonal_band,
            early: s.early,
            ringing: s.ringing.map(build_ringing),
            score: s.score,
            notes: s
                .notes
                .iter()
                .map(|h| HintSnapshot { kind: hint_kind_name(h.kind), text: h.text.clone() })
                .collect(),
            curve_db: fin_vec(&s.curve_db),
            bass_db: fin_vec(&s.bass_db),
            group_delay: gds.get(i).map(build_group_delay),
        })
        .collect();

    let pairs = rep
        .pairs
        .iter()
        .map(|p| PairReportSnapshot {
            left_index: p.left,
            right_index: p.right,
            name: p.name.clone(),
            distance_diff_cm: fin(p.distance_diff_cm),
            level_diff_db: fin(p.level_diff_db),
            response_diff_db: fin(p.response_diff_db),
            symmetry: fin(p.symmetry),
            notes: p.notes.clone(),
        })
        .collect();

    let channel_settings = rep
        .channel_settings
        .iter()
        .map(|c| ChannelSettingSnapshot {
            channel: c.channel,
            label: c.label.clone(),
            distance_m: fin_opt(c.distance_m),
            delay_ms: fin(c.delay_ms),
            trim_db: fin(c.trim_db),
        })
        .collect();

    MainReportSnapshot { grid_hz: rep.grid.clone(), bass_grid_hz: bass_grid(), speakers, pairs, channel_settings }
}
