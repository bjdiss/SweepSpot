//! Room EQ / MSO / Mixed-Phase FIR / MIMO ART tools: `solve_eq`, `modify_and_evaluate_eq`.

use crate::compact::{resample_multi, DEFAULT_CURVE_POINTS};
use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{
    assess_options_for_position, build_position_reports, make_take_inputs, opt_bool, opt_f64, opt_str, opt_usize,
    parse_target_curve,
};
use serde_json::{json, Value};
use sph_core::assess::{assess, AssessOptions, TakeInput};
use sph_core::eq::{
    evaluate_eq, input_from_measured, input_from_planner_layout, optimize_eq, EqAggression, EqConfig, EqFilter,
    EqInput, EqMode, EqResult, EqScope, FilterKind, SpatialPoolMode,
};

pub fn solve_eq(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let source = opt_str(args, "source").unwrap_or("measured").to_ascii_lowercase();
    let sample_rate = opt_f64(args, "sample_rate")
        .or_else(|| state.hardware.as_ref().and_then(|h| h.sample_rate_hz))
        .unwrap_or(48_000.0)
        .clamp(8_000.0, 384_000.0);

    state.report_progress(10.0, Some(100.0), "Preparing EQ input...");
    let eq_input = match source.as_str() {
        "planner" => {
            crate::tools::live_reload::ensure_desktop_layout_handover(state, args);
            let mut inp = input_from_planner_layout(&state.layout, sample_rate)
                .ok_or("could not build EQ input from active room layout (ensure at least one active speaker)")?;
            let mode = parse_eq_mode(opt_str(args, "mode"))?;
            if matches!(mode, EqMode::AutoPeq | EqMode::MixedPhase) {
                apply_planner_sub_alignment(&mut inp, &state.layout);
            }
            inp
        }
        "measured" => {
            let pos_idx = state.resolve_position_index(args.get("position"))?;
            let pos = state.position(pos_idx)?;
            let cal = state.active_calibration();
            let reports = build_position_reports(pos, cal, args)?;
            let takes = make_take_inputs(pos, &reports, cal);
            let opts = assess_options_for_position(state, pos, args)?;
            let room_schroeder = opt_f64(args, "room_schroeder_hz").or_else(|| {
                let vol = state.layout.room.volume();
                let rt = sph_core::planner::effective_rt60_s(&state.layout);
                (vol > 1.0 && rt > 0.05).then(|| (2000.0 * (rt / vol).sqrt()).clamp(90.0, 450.0))
            });
            let mut inp = input_from_measured(&pos.name, &takes, &opts, room_schroeder)
                .ok_or("could not build EQ input from measured position")?;
            let mode = parse_eq_mode(opt_str(args, "mode"))?;
            if matches!(mode, EqMode::AutoPeq | EqMode::MixedPhase) {
                apply_measured_sub_alignment(&mut inp, &takes, &opts);
            }
            inp
        }
        other => return Err(format!("unknown source '{other}' (expected measured or planner)")),
    };

    let mut cfg = parse_eq_config(args, eq_input.fs)?;
    let hw_warnings = if let Some(ref hw) = state.hardware {
        crate::hardware::apply_hardware_eq_defaults(hw, args, &mut cfg);
        hw.eq_capability_warnings(&cfg)
    } else {
        Vec::new()
    };
    state.report_progress(40.0, Some(100.0), "Solving EQ filters...");
    let res = optimize_eq(&eq_input, &cfg);
    let curve_pts = opt_usize(args, "curve_points").unwrap_or(DEFAULT_CURVE_POINTS);
    let mut out = serialize_eq_result(&eq_input.source_name, &res, curve_pts);
    if !hw_warnings.is_empty() {
        if let Some(obj) = out.as_object_mut() {
            obj.insert("hardware_warnings".into(), json!(hw_warnings));
        }
    }
    if opt_bool(args, "include_png", false) {
        crate::tools::chart_helpers::attach_eq_result_png(&mut out, &eq_input.source_name, &res, args)?;
    }
    state.report_progress(100.0, Some(100.0), "EQ solve complete");
    state.last_eq_input = Some(eq_input);
    state.last_eq_result = Some(res);
    let live = crate::tools::eq_sync::sync_eq_to_desktop(state, args, opt_bool(args, "switch_tab", false))?;
    Ok(crate::tools::live_reload::attach_live_reload(out, live))
}

pub fn modify_and_evaluate_eq(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let input = state.last_eq_input.clone().ok_or("no active EQ input in state; run solve_eq first")?;
    let prev = state.last_eq_result.clone().ok_or("no active EQ result in state; run solve_eq first")?;

    let mut cfg = prev.config.clone();
    if args.get("bass_shelf_db").is_some() || args.get("tilt_db_per_oct").is_some() {
        cfg.target = parse_target_curve(args);
    }
    if let Some(s) = opt_str(args, "scope") {
        cfg.scope = parse_eq_scope(Some(s))?;
    }
    if let Some(oct) = opt_f64(args, "smoothing_oct") {
        cfg.smoothing_oct = oct.clamp(3.0, 24.0);
    }

    let mut channels = prev.channels.clone();
    let mut shared = prev.shared_filters.clone();
    let mut mimo = if opt_bool(args, "clear_mimo_fir", false) { None } else { prev.mimo_fir.clone() };

    if let Some(v) = args.get("shared_filters") {
        shared = parse_filter_list(v, None)?;
    }
    if let Some(arr) = args.get("channel_updates").and_then(Value::as_array) {
        for upd in arr {
            let obj = upd.as_object().ok_or("channel_updates entries must be objects")?;
            let ch_id = obj
                .get("channel")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .ok_or("channel_updates entry requires integer 'channel'")?;
            let ch = channels
                .iter_mut()
                .find(|c| c.channel == ch_id)
                .ok_or_else(|| format!("channel {ch_id} not found in active EQ"))?;
            if let Some(d) = obj.get("delay_ms").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                ch.delay_ms = d.clamp(-50.0, 50.0);
            }
            if let Some(g) = obj.get("gain_db").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                ch.gain_db = g.clamp(-24.0, 12.0);
            }
            if let Some(inv) = obj.get("invert").and_then(Value::as_bool) {
                ch.invert = inv;
            }
            if let Some(ph) = obj.get("phase_deg").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                ch.phase_deg = ph.rem_euclid(360.0);
            }
            if let Some(flts) = obj.get("filters") {
                ch.filters = parse_filter_list(flts, Some(ch_id))?;
            }
        }
    }
    if opt_bool(args, "bypass_all_filters", false) {
        for f in &mut shared {
            f.enabled = false;
        }
        for c in &mut channels {
            for f in &mut c.filters {
                f.enabled = false;
            }
        }
        mimo = None;
    }

    let mut notes = prev.metrics.notes.clone();
    notes.push("Re-evaluated after manual EQ adjustments.".into());
    let res = evaluate_eq(&input, &cfg, channels, shared, mimo, notes);
    let curve_pts = opt_usize(args, "curve_points").unwrap_or(DEFAULT_CURVE_POINTS);
    let out = serialize_eq_result(&input.source_name, &res, curve_pts);
    state.last_eq_result = Some(res);
    let live = crate::tools::eq_sync::sync_eq_to_desktop(state, args, opt_bool(args, "switch_tab", false))?;
    Ok(crate::tools::live_reload::attach_live_reload(out, live))
}

fn parse_eq_mode(s: Option<&str>) -> Result<EqMode, String> {
    match s.unwrap_or("auto_peq").to_ascii_lowercase().replace('-', "_").as_str() {
        "auto_peq" | "peq" => Ok(EqMode::AutoPeq),
        "mso" | "multi_sub_mso" => Ok(EqMode::MultiSubMso),
        "mimo_art" | "art" | "cabs" => Ok(EqMode::MimoArt),
        "mixed_phase" | "fir" | "mixed" => Ok(EqMode::MixedPhase),
        other => Err(format!("unknown EQ mode '{other}' (expected auto_peq, mso, mimo_art, mixed_phase)")),
    }
}

fn can_apply_base_sub_alignment(eq_input: &EqInput) -> bool {
    let has_mains = eq_input.channels.iter().any(|c| !c.is_sub);
    let has_subs = eq_input.channels.iter().any(|c| c.is_sub);
    has_mains
        && has_subs
        && eq_input
            .channels
            .iter()
            .filter(|c| c.is_sub)
            .all(|c| c.base_delay_ms == 0.0 && c.base_gain_db == 0.0 && !c.base_invert && c.base_phase_deg == 0.0)
}

fn normalize_base_phase(eff_phase_deg: f64) -> (bool, f64) {
    let eff = eff_phase_deg.rem_euclid(360.0);
    if (eff - 180.0).abs() < 0.5 {
        (true, 0.0)
    } else {
        (false, eff)
    }
}

/// Populate base subwoofer alignment settings (delay/gain/polarity/phase) from `assess()` when
/// `opts.align_subs` is active and `sph_core::eq::input_from_measured` left them at zero.
fn apply_measured_sub_alignment(eq_input: &mut EqInput, takes: &[TakeInput<'_>], opts: &AssessOptions) {
    if !opts.align_subs || !can_apply_base_sub_alignment(eq_input) {
        return;
    }
    let Some(sys) = assess(takes, opts).system else {
        return;
    };
    for sub in sys.active_subs {
        if let Some(ch) = eq_input.channels.iter_mut().find(|c| c.is_sub && c.channel == sub.channel) {
            let (base_invert, base_phase_deg) =
                normalize_base_phase(sub.phase_deg + if sub.invert { 180.0 } else { 0.0 });
            ch.base_delay_ms = sub.delay_ms;
            ch.base_gain_db = sub.gain_db;
            ch.base_invert = base_invert;
            ch.base_phase_deg = base_phase_deg;
        }
    }
}

/// Populate base subwoofer alignment settings (delay/gain/polarity/phase) from planner
/// `analyze()` when `layout.auto_align_subs` is active and `input_from_planner_layout` left
/// them at zero.
fn apply_planner_sub_alignment(eq_input: &mut EqInput, layout: &sph_core::planner::Layout) {
    if !layout.auto_align_subs || !can_apply_base_sub_alignment(eq_input) {
        return;
    }
    let an = sph_core::planner::analyze(layout);
    for sub in an.sub_alignments {
        if let Some(ch) = eq_input.channels.iter_mut().find(|c| c.is_sub && c.channel == sub.speaker_index) {
            let (base_invert, base_phase_deg) = normalize_base_phase(sub.tune_phase_deg);
            ch.base_delay_ms = sub.delay_ms;
            ch.base_gain_db = sub.gain_db;
            ch.base_invert = base_invert;
            ch.base_phase_deg = base_phase_deg;
        }
    }
}

fn parse_eq_config(args: &Value, fs: f64) -> Result<EqConfig, String> {
    let mode = parse_eq_mode(opt_str(args, "mode"))?;
    let scope = parse_eq_scope(opt_str(args, "scope"))?;
    let aggression =
        match opt_str(args, "aggression").unwrap_or("balanced").to_ascii_lowercase().replace('-', "_").as_str() {
            "cut_only" | "gentle" | "cut" => EqAggression::CutOnly,
            "balanced" => EqAggression::Balanced,
            "full" | "strong" => EqAggression::Full,
            other => return Err(format!("unknown aggression '{other}' (expected cut_only, balanced, full)")),
        };
    let spatial_mode = match opt_str(args, "spatial_mode")
        .unwrap_or("capz_spatial_guard")
        .to_ascii_lowercase()
        .replace('-', "_")
        .as_str()
    {
        "center_seat" | "center" => SpatialPoolMode::CenterSeat,
        "multi_seat_power" | "multi_seat" => SpatialPoolMode::MultiSeatPower,
        "capz_spatial_guard" | "capz" => SpatialPoolMode::CapzSpatialGuard,
        other => {
            return Err(format!(
                "unknown spatial_mode '{other}' (expected center_seat, multi_seat_power, capz_spatial_guard)"
            ))
        }
    };
    let mut cfg = EqConfig {
        sample_rate: fs,
        mode,
        scope,
        aggression,
        spatial_mode,
        target: parse_target_curve(args),
        ..Default::default()
    };
    if let Some(hz) = opt_f64(args, "schroeder_hz").or_else(|| opt_f64(args, "max_eq_hz")) {
        cfg.schroeder_hz = hz.clamp(90.0, 450.0);
        cfg.auto_schroeder = false;
    } else if let Some(auto) = args.get("auto_schroeder").and_then(Value::as_bool) {
        cfg.auto_schroeder = auto;
    }
    if let Some(v) = opt_f64(args, "fdw_cycles") {
        cfg.fdw_cycles = v.clamp(2.0, 30.0);
    }
    if let Some(v) = opt_f64(args, "smoothing_oct") {
        cfg.smoothing_oct = v.clamp(3.0, 24.0);
    }
    if let Some(v) = opt_f64(args, "subsonic_hpf_hz") {
        cfg.subsonic_hpf_hz = v.clamp(0.0, 50.0);
    }
    if let Some(v) = opt_usize(args, "max_filters") {
        cfg.max_filters = v.clamp(1, 24);
    }
    if let Some(v) = opt_usize(args, "peq_point_limit") {
        cfg.peq_point_limit = Some(v.clamp(1, 16));
    }
    if let Some(v) = opt_f64(args, "max_q") {
        cfg.max_q = v.clamp(1.0, 15.0);
    }
    if let Some(v) = opt_f64(args, "art_ceiling_hz") {
        cfg.art_ceiling_hz = v.clamp(80.0, 250.0);
    }
    if let Some(v) = opt_f64(args, "art_decay_strength") {
        cfg.art_decay_strength = v.clamp(0.0, 2.0);
    }
    if let Some(v) = opt_f64(args, "art_headroom_db") {
        cfg.art_headroom_db = v.clamp(0.0, 12.0);
    }
    if let Some(v) = opt_usize(args, "fir_taps") {
        cfg.fir_taps = v.clamp(1024, 32_768).next_power_of_two();
    }
    if let Some(arr) = args.get("art_excluded_channels").and_then(Value::as_array) {
        cfg.art_excluded_channels = arr.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect();
    }
    Ok(cfg)
}

fn parse_eq_scope(s: Option<&str>) -> Result<EqScope, String> {
    match s.unwrap_or("bass_only").to_ascii_lowercase().replace('-', "_").as_str() {
        "bass_only" | "bass" => Ok(EqScope::BassOnly),
        "bass_and_tilt" | "tilt" => Ok(EqScope::BassAndTilt),
        "full_range" | "full" => Ok(EqScope::FullRange),
        other => Err(format!("unknown scope '{other}' (expected bass_only, bass_and_tilt, full_range)")),
    }
}

fn parse_filter_list(v: &Value, channel: Option<usize>) -> Result<Vec<EqFilter>, String> {
    let arr = v.as_array().ok_or("filters must be an array")?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let obj = item.as_object().ok_or("filter entry must be an object")?;
        let kind_str = obj.get("kind").and_then(Value::as_str).unwrap_or("peaking");
        let kind = match kind_str.to_ascii_lowercase().replace('-', "_").as_str() {
            "peaking" | "pk" => FilterKind::Peaking,
            "low_shelf" | "lowshelf" | "ls" | "lsc" => FilterKind::LowShelf,
            "high_shelf" | "highshelf" | "hs" | "hsc" => FilterKind::HighShelf,
            "low_pass" | "lowpass" | "lp" => FilterKind::LowPass,
            "high_pass" | "highpass" | "hp" => FilterKind::HighPass,
            "all_pass_1" | "allpass1" | "ap1" => FilterKind::AllPass1,
            "all_pass_2" | "allpass2" | "ap2" | "ap" => FilterKind::AllPass2,
            "notch" | "no" => FilterKind::Notch,
            other => return Err(format!("unknown filter kind '{other}'")),
        };
        let freq_hz = obj
            .get("freq_hz")
            .and_then(Value::as_f64)
            .filter(|f| f.is_finite() && *f > 5.0 && *f < 24_000.0)
            .ok_or("filter requires valid freq_hz (5..24000)")?;
        let gain_db = obj.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0).clamp(-24.0, 12.0);
        let q = obj.get("q").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.1, 25.0);
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let id = obj.get("id").and_then(Value::as_u64).map(|n| n as u32).unwrap_or((idx + 1) as u32);
        out.push(EqFilter { id, channel, kind, freq_hz, gain_db, q, enabled });
    }
    Ok(out)
}

fn serialize_eq_result(source_name: &str, res: &EqResult, curve_pts: usize) -> Value {
    let (freq_hz, curves) = resample_multi(
        &res.grid_hz,
        &[&res.before_system_db, &res.after_system_db, &res.target_aligned_db, &res.filter_transfer_db],
        curve_pts,
    );
    let m = &res.metrics;
    json!({
        "source_name": source_name,
        "mode": res.config.mode.label(),
        "sample_rate": res.config.sample_rate,
        "peq_point_limit": res.config.peq_point_limit,
        "metrics": {
            "roughness_before_db": round_f64(m.roughness_before_db, 2),
            "roughness_after_db": round_f64(m.roughness_after_db, 2),
            "roughness_improvement_db": round_f64(m.roughness_before_db - m.roughness_after_db, 2),
            "msv_before_db": m.msv_before_db.and_then(|v| round_f64(v, 2)),
            "msv_after_db": m.msv_after_db.and_then(|v| round_f64(v, 2)),
            "fazenda_ratio_before": round_f64(m.fazenda_ratio_before, 2),
            "fazenda_ratio_after": round_f64(m.fazenda_ratio_after, 2),
            "worst_ring_before": m.worst_ring_before.map(|r| json!({ "freq_hz": round_f64(r.freq_hz, 1), "decay_ms": round_f64(r.decay_ms, 1) })),
            "worst_ring_after": m.worst_ring_after.map(|r| json!({ "freq_hz": round_f64(r.freq_hz, 1), "decay_ms": round_f64(r.decay_ms, 1) })),
            "iso_t20_before_ms": m.iso_t20_before_ms.and_then(|v| round_f64(v, 1)),
            "iso_t20_after_ms": m.iso_t20_after_ms.and_then(|v| round_f64(v, 1)),
            "c50_before_db": m.c50_before_db.and_then(|v| round_f64(v, 2)),
            "c50_after_db": m.c50_after_db.and_then(|v| round_f64(v, 2)),
            "max_boost_db": round_f64(m.max_boost_db, 2),
            "max_cut_db": round_f64(m.max_cut_db, 2),
            "preamp_db": round_f64(m.preamp_db, 2),
            "active_filter_count": m.active_filter_count,
            "fir_taps": m.fir_taps,
            "schroeder_hz": round_f64(m.schroeder_hz, 1),
            "eval_band_hz": [round_f64(m.eval_band_hz.0, 1), round_f64(m.eval_band_hz.1, 1)],
            "support_contributions": m.support_contributions,
            "notes": m.notes,
        },
        "shared_filters": res.shared_filters,
        "channels": res.channels,
        "mimo_fir_summary": res.mimo_fir.as_ref().map(|mat| json!({
            "fs": mat.fs,
            "tap_len": mat.tap_len,
            "causal_delay_samples": mat.causal_delay_samples,
            "causal_latency_ms": round_f64(mat.causal_delay_samples as f64 / mat.fs.max(1.0) * 1000.0, 2),
            "active_band_hz": [round_f64(mat.active_band_hz.0, 1), round_f64(mat.active_band_hz.1, 1)],
            "embeds_channel_dsp": mat.embeds_channel_dsp,
            "entries": mat.entries.iter().map(|e| json!({
                "from_channel": e.from_channel,
                "to_channel": e.to_channel,
                "from_label": e.from_label,
                "to_label": e.to_label,
                "taps": e.taps.len(),
                "energy_share": round_f64(e.energy_share, 3),
                "peak_gain_db": round_f64(e.peak_gain_db, 2),
            })).collect::<Vec<_>>(),
        })),
        "curves": {
            "freq_hz": freq_hz,
            "before_db": curves[0],
            "after_db": curves[1],
            "target_db": curves[2],
            "filter_transfer_db": curves[3],
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;

    #[test]
    fn auto_peq_with_point_limit_applies_measured_sub_alignment_on_2_1() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        crate::tools::measure::run_measurement(
            &mut state,
            &json!({
                "output_id": "demo:simulated-5.1",
                "input_id": "demo:simulated",
                "channels": [0, 1, 3],
                "roles": { "0": "left", "1": "right", "3": "sub" },
                "mode": "fast_tail",
                "sweep_duration_s": 1.0,
                "position_name": "Aligned21",
                "live_reload": false
            }),
        )
        .unwrap();

        let eq_args = json!({
            "source": "measured",
            "position": "Aligned21",
            "mode": "auto_peq",
            "peq_point_limit": 3,
            "crossover_hz": 80.0
        });
        let pos_idx = state.resolve_position_index(eq_args.get("position")).unwrap();
        let pos = state.position(pos_idx).unwrap();
        let cal = state.active_calibration();
        let reports = build_position_reports(pos, cal, &eq_args).unwrap();
        let takes = make_take_inputs(pos, &reports, cal);
        let opts = assess_options_for_position(&state, pos, &eq_args).unwrap();
        assert!(opts.align_subs);
        let expected_sub = sph_core::assess::assess(&takes, &opts)
            .system
            .unwrap()
            .active_subs
            .into_iter()
            .find(|s| s.channel == 3)
            .unwrap();

        let out = solve_eq(&mut state, &eq_args).unwrap();
        assert_eq!(out["peq_point_limit"], 3);
        assert!(out["metrics"]["active_filter_count"].as_u64().unwrap() <= 3);

        let inp_sub =
            state.last_eq_input.as_ref().unwrap().channels.iter().find(|c| c.is_sub && c.channel == 3).unwrap();
        assert!((inp_sub.base_delay_ms - expected_sub.delay_ms).abs() < 1e-6);
        assert!((inp_sub.base_gain_db - expected_sub.gain_db).abs() < 1e-6);
        let out_sub = out["channels"].as_array().unwrap().iter().find(|c| c["channel"].as_u64() == Some(3)).unwrap();
        assert!((out_sub["delay_ms"].as_f64().unwrap() - expected_sub.delay_ms).abs() < 1e-6);
        assert!((out_sub["gain_db"].as_f64().unwrap() - expected_sub.gain_db).abs() < 1e-6);
    }

    #[test]
    fn auto_peq_with_point_limit_applies_planner_sub_alignment_on_2_1() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        state.layout = sph_core::planner::Layout::preset(
            sph_core::room::RoomDims::new(4.5, 6.0, 2.6),
            sph_core::planner::LayoutPreset::StereoSub,
        );
        state.layout_path = None;
        assert!(state.layout.auto_align_subs);

        let expected_an = sph_core::planner::analyze(&state.layout);
        assert!(!expected_an.sub_alignments.is_empty());

        let out = solve_eq(
            &mut state,
            &json!({
                "source": "planner",
                "mode": "auto_peq",
                "peq_point_limit": 3,
                "sync_desktop": false
            }),
        )
        .unwrap();
        assert_eq!(out["peq_point_limit"], 3);
        assert!(out["metrics"]["active_filter_count"].as_u64().unwrap() <= 3);

        let eq_input = state.last_eq_input.as_ref().unwrap();
        let out_channels = out["channels"].as_array().unwrap();
        for expected_sub in &expected_an.sub_alignments {
            let (exp_inv, exp_phase) = normalize_base_phase(expected_sub.tune_phase_deg);
            let inp_sub =
                eq_input.channels.iter().find(|c| c.is_sub && c.channel == expected_sub.speaker_index).unwrap();
            assert!((inp_sub.base_delay_ms - expected_sub.delay_ms).abs() < 1e-6);
            assert!((inp_sub.base_gain_db - expected_sub.gain_db).abs() < 1e-6);
            assert_eq!(inp_sub.base_invert, exp_inv);
            assert!((inp_sub.base_phase_deg - exp_phase).abs() < 1e-6);

            let out_sub =
                out_channels.iter().find(|c| c["channel"].as_u64() == Some(expected_sub.speaker_index as u64)).unwrap();
            assert!((out_sub["delay_ms"].as_f64().unwrap() - expected_sub.delay_ms).abs() < 1e-6);
            assert!((out_sub["gain_db"].as_f64().unwrap() - expected_sub.gain_db).abs() < 1e-6);
        }
    }
}
