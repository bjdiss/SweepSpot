//! Tools for synchronized acoustic measurements (`run_measurement`) and two-pass shared
//! subwoofer extraction (`extract_shared_sub`).

use crate::compact::{resample_curve, DEFAULT_CURVE_POINTS};
use crate::safety::{
    check_live_audio_allowed, round_f64, validate_sweep_level, MediaPauseGuard, DEFAULT_SWEEP_LEVEL_DBFS,
};
use crate::state::{PendingSpeakerMove, ServerState};
use crate::tools::desktop_settings::{sync_measurement_to_desktop, MeasurementLiveSyncParams};
use crate::tools::desktop_sync::{resolve_desktop_data_dir, write_planner_json};
use crate::tools::helpers::{
    opt_bool, opt_f64, opt_length_m, opt_str, opt_usize, parse_stereo_sub_kind, report_options_for_take,
};
use crate::tools::live_reload::{attach_live_reload, ensure_desktop_layout_handover};
use crate::tools::move_verify::{verify_measurement_move, BaselineRef};
use crate::tools::planner_moves::{apply_speaker_move_spec, AppliedSpeakerMove};
use serde_json::{json, Value};
use sph_audio::{demo, is_demo_id, list_devices, output_format, play_and_record_with, Capture, RunOptions, DEMO_ID};
use sph_core::analysis::{analyze, AnalysisSettings};
use sph_core::channels::Role;
use sph_core::freq_limits::SweepFreqLimits;
use sph_core::insights::build_report;
use sph_core::linking::splice_anchored;
use sph_core::plan::{MeasurementPlan, PlanSettings, Program};
use sph_core::planner::Layout;
use sph_core::room::speed_of_sound;
use sph_core::session_file::{PositionData, Provenance, TakeData, TakeKind};
use sph_core::stereo_sub::{extract_stereo_sub, StereoSubKind};
use std::sync::Arc;

struct PrevalidatedMeasurement {
    take_kind: TakeKind,
    point: usize,
    stereo_sub: StereoSubKind,
    explicit_exp: Option<f64>,
    staged_planner: Option<(Layout, AppliedSpeakerMove)>,
}

fn prevalidate_measurement_args(state: &mut ServerState, args: &Value) -> Result<PrevalidatedMeasurement, String> {
    let take_kind = match opt_str(args, "take_kind").unwrap_or("new").to_ascii_lowercase().as_str() {
        "new" => TakeKind::New,
        "repeat" => TakeKind::Repeat,
        "point" => TakeKind::Point,
        other => return Err(format!("unknown take_kind '{other}' (expected new, repeat, point)")),
    };
    let point = opt_usize(args, "point_index").unwrap_or(0);
    let stereo_sub = parse_stereo_sub_kind(opt_str(args, "stereo_sub_mode"))?;
    let explicit_exp = opt_length_m(args, &["expected_distance_delta", "expected_distance_delta_m"], None)?;
    if let Some(pos_sel) = args.get("position") {
        let _ = state.resolve_position_index(Some(pos_sel))?;
    }
    let staged_planner = stage_planner_move(state, args)?;
    Ok(PrevalidatedMeasurement { take_kind, point, stereo_sub, explicit_exp, staged_planner })
}

pub fn run_measurement(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let (output_id, input_id) = crate::hardware::resolve_io_ids(state.hardware.as_ref(), args, DEMO_ID);
    check_live_audio_allowed(state.config.demo_only, Some(&input_id), Some(&output_id))?;

    let level_dbfs = validate_sweep_level(
        opt_f64(args, "level_dbfs").unwrap_or(DEFAULT_SWEEP_LEVEL_DBFS),
        opt_bool(args, "force_loud", false),
    )?;
    let fmt = output_format(&output_id).map_err(|e| format!("output device error: {e}"))?;
    let total_ch = fmt.channels as usize;
    let (channels, roles) = crate::hardware::resolve_channels_and_roles(state.hardware.as_ref(), args, total_ch)?;

    // Ensure reference channel (speakers[0]) is not a subwoofer unless all channels are subs.
    let mut ordered_channels = channels.clone();
    if let Some(first_non_sub) = ordered_channels.iter().position(|&c| !roles.get(c).is_some_and(|r| r.is_sub())) {
        if first_non_sub > 0 {
            let ref_ch = ordered_channels.remove(first_non_sub);
            ordered_channels.insert(0, ref_ch);
        }
    }

    let mut plan_settings = PlanSettings { level_dbfs, ..Default::default() };
    if let Some(dur) = opt_f64(args, "sweep_duration_s") {
        plan_settings.sweep.duration_s = dur.clamp(0.5, 15.0);
    }
    if opt_f64(args, "sweep_min_hz").is_some() || opt_f64(args, "sweep_max_hz").is_some() {
        let lim = SweepFreqLimits {
            min_hz: opt_f64(args, "sweep_min_hz").unwrap_or(10.0),
            max_hz: opt_f64(args, "sweep_max_hz").unwrap_or(20_000.0),
        }
        .validate()?;
        plan_settings.sweep = lim.apply_to(plan_settings.sweep);
    }
    if let Some(v) = opt_f64(args, "pre_roll_s") {
        plan_settings.pre_roll_s = v.clamp(0.1, 3.0);
    }
    if let Some(v) = opt_f64(args, "gap_s") {
        plan_settings.gap_s = v.clamp(0.2, 3.0);
    }
    if let Some(v) = opt_f64(args, "tail_s") {
        plan_settings.tail_s = v.clamp(0.3, 4.0);
    }

    let mode = opt_str(args, "mode").unwrap_or("full").to_ascii_lowercase();
    let mut anchored_pair: Option<(usize, usize)> = None;
    let plan = match mode.as_str() {
        "full" => MeasurementPlan::new(fmt.sample_rate, &ordered_channels, &plan_settings)
            .map_err(|e| format!("invalid measurement plan: {e}"))?,
        "fast_tail" | "fast" => MeasurementPlan::fast_tail(fmt.sample_rate, &ordered_channels, &plan_settings)
            .map_err(|e| format!("invalid fast_tail plan: {e}"))?,
        "single_anchored" => {
            let moved = opt_usize(args, "moved_channel").ok_or("single_anchored requires 'moved_channel'")?;
            let anchor = opt_usize(args, "anchor_channel")
                .or_else(|| ordered_channels.iter().copied().find(|&c| c != moved))
                .ok_or("single_anchored requires an unmoved 'anchor_channel'")?;
            if moved >= total_ch {
                return Err(format!("moved_channel {moved} out of range for device with {total_ch} channels"));
            }
            if anchor >= total_ch {
                return Err(format!("anchor_channel {anchor} out of range for device with {total_ch} channels"));
            }
            anchored_pair = Some((moved, anchor));
            MeasurementPlan::single_anchored(fmt.sample_rate, moved, anchor, &plan_settings)
                .map_err(|e| format!("invalid single_anchored plan: {e}"))?
        }
        other => return Err(format!("unknown measurement mode '{other}' (expected full, fast_tail, single_anchored)")),
    };

    let pre = prevalidate_measurement_args(state, args)?;
    let stopped_audition = state.stop_audition();

    let program = Arc::new(plan.program());
    let is_demo = is_demo_id(&output_id) && is_demo_id(&input_id);
    let (cap, paused_media, resumed_media, preflight) =
        capture_recording(state, &input_id, &output_id, program, is_demo, args)?;

    state.report_progress(85.0, Some(100.0), "Deconvolving & drift-correcting...");
    let meas = analyze(&cap.samples, cap.input_rate, &plan, &AnalysisSettings::default()).map_err(|e| {
        crate::tools::measure_diag::diagnose_analysis_failure(&e, &cap.samples, cap.input_rate, &plan, &roles)
    })?;

    let ref_distance_m = opt_f64(args, "ref_distance_m");
    let temperature_c = opt_f64(args, "temperature_c");
    let mut moved: Option<Vec<usize>> = args
        .get("moved_channels")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect());
    if moved.is_none() {
        if let Some((m, _)) = anchored_pair {
            moved = Some(vec![m]);
        }
    }

    let geometry = if is_demo { Some(demo::geometry_for(&output_id)) } else { state.session.geometry.clone() };
    let (in_name, out_name) = resolve_device_names(&input_id, &output_id);
    let cal_meta = state.active_calibration().map(|c| (c.fingerprint(), c.summary()));

    let mut take = TakeData {
        measurement: meas,
        kind: pre.take_kind,
        point: pre.point,
        channel_count: total_ch,
        roles,
        moved: moved.clone(),
        ref_distance_m,
        geometry: geometry.clone(),
        stereo_sub: pre.stereo_sub,
        stereo_sub_crossover_hz: None,
        provenance: Provenance {
            unix_time: Provenance::now(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            input_id: input_id.clone(),
            input_name: in_name,
            output_id: output_id.clone(),
            output_name: out_name,
            level_dbfs,
            calibration: cal_meta,
            temperature_c,
        },
    };

    let inline_expectation = pre.staged_planner.as_ref().map(|(preview, applied)| applied.to_pending(preview.seat));
    let move_expectation = inline_expectation.as_ref().or(state.pending_move.as_ref());
    let layout_for_verify = pre.staged_planner.as_ref().map_or(&state.layout, |(preview, _)| preview);
    let (move_verification, spliced) = verify_and_maybe_splice(
        state,
        &mut take,
        anchored_pair,
        move_expectation,
        pre.explicit_exp,
        layout_for_verify,
        opt_bool(args, "splice_onto_baseline", true),
    )?;

    let prev_positions = state.session.positions.len();
    let (pos_idx, pos_name, take_idx) = append_take_to_session(state, args, take, pre.take_kind, geometry)?;
    let is_new_position = state.session.positions.len() > prev_positions;
    let (planner_update, planner_updated) = if let Some((next_layout, applied)) = pre.staged_planner {
        commit_planner_move(state, args, next_layout, applied)?
    } else {
        state.pending_move.take();
        (Value::Null, false)
    };
    if let Some(note) = opt_str(args, "note") {
        if let Ok(pos) = state.position_mut(pos_idx) {
            pos.note = note.to_string();
        }
    }
    let autosaved_path = state.autosave_session()?;
    let live_sync = sync_measurement_to_desktop(
        state,
        args,
        MeasurementLiveSyncParams {
            pos_idx,
            take_idx,
            is_new_position,
            input_id: &input_id,
            output_id: &output_id,
            channels: &ordered_channels,
            roles: &state.position(pos_idx)?.takes[take_idx].roles,
            stereo_sub: pre.stereo_sub,
            planner_updated,
            fallback_session_path: autosaved_path.clone(),
        },
    )?;

    let stored_take = &state.position(pos_idx)?.takes[take_idx];
    let ropts = report_options_for_take(stored_take, args)?;
    let report = build_report(&stored_take.measurement, state.active_calibration(), &ropts);
    let curve_pts = opt_usize(args, "curve_points").unwrap_or(DEFAULT_CURVE_POINTS);

    let payload = build_measurement_payload(MeasurementPayloadCtx {
        pos_idx,
        pos_name,
        take_idx,
        point: pre.point,
        take_kind: pre.take_kind,
        stopped_audition,
        spliced,
        planner_update,
        move_verification,
        preflight,
        autosaved_path,
        output_id,
        input_id,
        stored_take,
        plan_duration_s: plan.duration_s(),
        level_dbfs,
        xruns: cap.xruns,
        overflowed: cap.overflowed,
        paused_media,
        resumed_media,
        report: &report,
        curve_pts,
    });
    state.report_progress(100.0, Some(100.0), "Complete");
    Ok(attach_live_reload(payload, live_sync))
}

fn capture_recording(
    state: &ServerState,
    input_id: &str,
    output_id: &str,
    program: Arc<Program>,
    is_demo: bool,
    args: &Value,
) -> Result<(Capture, Vec<String>, Vec<String>, Value), String> {
    let preflight = if opt_bool(args, "preflight_check", false) {
        state.report_progress(5.0, Some(100.0), "Running preflight mic check...");
        crate::tools::measure_diag::run_preflight_mic_check(input_id, is_demo)?
    } else {
        Value::Null
    };
    let pause_guard = MediaPauseGuard::engage(opt_bool(args, "pause_media", true), is_demo);
    let paused_media = pause_guard.paused_names().to_vec();

    let in_bg = input_id.to_string();
    let out_bg = output_id.to_string();
    let cancel = state.cancel_flag.clone();
    let progress_sink = state.progress_sink.clone();
    let cap = std::thread::Builder::new()
        .name("sph-mcp-measure".into())
        .spawn(move || {
            let mut last_pct = -10.0_f64;
            let mut last_emit: Option<std::time::Instant> = None;
            play_and_record_with(
                &in_bg,
                &out_bg,
                program,
                &mut |p| {
                    if let Some(ref sink) = progress_sink {
                        let pct = (p.clamp(0.0, 1.0) as f64) * 75.0;
                        let elapsed_ok = last_emit.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(120));
                        if (pct - last_pct).abs() >= 2.0 || p >= 0.999 || elapsed_ok {
                            last_pct = pct;
                            last_emit = Some(std::time::Instant::now());
                            sink(pct, Some(100.0), "Sweeping speakers...");
                        }
                    }
                },
                &cancel,
                &RunOptions::default(),
            )
        })
        .map_err(|e| format!("failed to spawn measurement thread: {e}"))?
        .join()
        .map_err(|_| "measurement worker thread panicked".to_string())?
        .map_err(|e| format!("measurement capture failed: {e}"))?;

    let resumed_media = pause_guard.resume_now();
    Ok((cap, paused_media, resumed_media, preflight))
}

struct MeasurementPayloadCtx<'a> {
    pos_idx: usize,
    pos_name: String,
    take_idx: usize,
    point: usize,
    take_kind: TakeKind,
    stopped_audition: bool,
    spliced: bool,
    planner_update: Value,
    move_verification: Value,
    preflight: Value,
    autosaved_path: Option<std::path::PathBuf>,
    output_id: String,
    input_id: String,
    stored_take: &'a TakeData,
    plan_duration_s: f64,
    level_dbfs: f64,
    xruns: usize,
    overflowed: bool,
    paused_media: Vec<String>,
    resumed_media: Vec<String>,
    report: &'a sph_core::insights::MeasurementReport,
    curve_pts: usize,
}

fn build_measurement_payload(c: MeasurementPayloadCtx<'_>) -> Value {
    json!({
        "position_index": c.pos_idx,
        "position_name": c.pos_name,
        "take_index": c.take_idx,
        "point_index": c.point,
        "take_kind": format!("{:?}", c.take_kind),
        "stopped_audition": c.stopped_audition,
        "spliced_onto_baseline": c.spliced,
        "planner_update": c.planner_update,
        "move_verification": c.move_verification,
        "preflight": c.preflight,
        "autosaved_path": c.autosaved_path,
        "capture": {
            "output_id": c.output_id,
            "input_id": c.input_id,
            "sample_rate": c.stored_take.measurement.fs,
            "input_rate": c.stored_take.measurement.input_rate,
            "duration_s": round_f64(c.plan_duration_s, 2),
            "level_dbfs": c.level_dbfs,
            "clock_drift_ppm": round_f64(c.report.clock_drift_ppm, 2),
            "latency_ms": round_f64(c.report.latency_ms, 2),
            "repeatability_db": c.report.repeatability_db.and_then(|v| round_f64(v, 2)),
            "min_snr_db": round_f64(c.report.min_snr_db, 1),
            "input_peak_dbfs": round_f64(c.report.input_peak_dbfs, 2),
            "xruns": c.xruns,
            "overflowed": c.overflowed,
            "paused_media": c.paused_media,
            "resumed_media": c.resumed_media,
        },
        "warnings": c.report.warnings,
        "chain_notes": c.report.chain_notes,
        "shared_sub_detected": c.report.shared_sub.map(|d| json!({
            "detected": d.detected,
            "common_mode_db": round_f64(d.common_mode_db, 1),
            "upper_diff_db": round_f64(d.upper_diff_db, 1),
            "deep_corr": round_f64(d.deep_corr, 3),
            "estimated_crossover_hz": d.estimated_crossover_hz.and_then(|v| round_f64(v, 1)),
        })),
        "speakers": c.report.speakers.iter().map(|s| json!({
            "channel": s.channel,
            "label": s.label,
            "role": s.role.name(),
            "is_sub": s.is_sub,
            "delay_ms": round_f64(s.delay_ms, 2),
            "distance_m": s.distance_m.and_then(|v| round_f64(v, 3)),
            "level_db": round_f64(s.level_db, 2),
            "level_abs_db": round_f64(s.level_abs_db, 2),
            "bass_rough_db": round_f64(s.bass_rough_db, 2),
            "snr_db": round_f64(s.snr_db, 1),
            "score": round_f64(s.score.total, 1),
            "curve": resample_curve(&c.report.grid, &s.curve_db, c.curve_pts),
        })).collect::<Vec<_>>(),
    })
}

fn append_take_to_session(
    state: &mut ServerState,
    args: &Value,
    take: TakeData,
    take_kind: TakeKind,
    geometry: Option<sph_core::room::Geometry>,
) -> Result<(usize, String, usize), String> {
    if let Some(g) = geometry {
        if state.session.geometry.is_none() {
            state.session.geometry = Some(g);
        }
    }
    if let Some(pos_sel) = args.get("position") {
        let idx = state.resolve_position_index(Some(pos_sel))?;
        let pos = state.position_mut(idx)?;
        pos.takes.push(take);
        return Ok((idx, pos.name.clone(), pos.takes.len() - 1));
    }
    if matches!(take_kind, TakeKind::Repeat | TakeKind::Point) && !state.session.positions.is_empty() {
        let idx = state.session.positions.len() - 1;
        let pos = state.position_mut(idx)?;
        pos.takes.push(take);
        return Ok((idx, pos.name.clone(), pos.takes.len() - 1));
    }
    let name = opt_str(args, "position_name").map(ToOwned::to_owned).unwrap_or_else(|| {
        let n = state.session.next_position.max(1);
        state.session.next_position = n + 1;
        format!("Position {n}")
    });
    if let Some(existing_idx) = state.session.positions.iter().position(|p| p.name == name) {
        let pos = state.position_mut(existing_idx)?;
        pos.takes.push(take);
        return Ok((existing_idx, pos.name.clone(), pos.takes.len() - 1));
    }
    state.session.positions.push(PositionData { name: name.clone(), takes: vec![take], ..Default::default() });
    Ok((state.session.positions.len() - 1, name, 0))
}

fn resolve_device_names(input_id: &str, output_id: &str) -> (String, String) {
    let in_name = list_devices(true)
        .into_iter()
        .find(|d| d.id == input_id)
        .map(|d| d.name)
        .unwrap_or_else(|| input_id.to_string());
    let out_name = list_devices(false)
        .into_iter()
        .find(|d| d.id == output_id)
        .map(|d| d.name)
        .unwrap_or_else(|| output_id.to_string());
    (in_name, out_name)
}

fn verify_and_maybe_splice(
    state: &ServerState,
    take: &mut TakeData,
    anchored_pair: Option<(usize, usize)>,
    expectation: Option<&PendingSpeakerMove>,
    explicit_exp: Option<f64>,
    layout: &Layout,
    splice_onto_baseline: bool,
) -> Result<(Value, bool), String> {
    let baseline = state.session.positions.iter().enumerate().rev().find_map(|(pi, p)| {
        if p.hidden {
            return None;
        }
        let bt = p.takes.iter().rev().find(|t| {
            if let Some((moved, anchor)) = anchored_pair {
                t.measurement.capture(moved).is_some()
                    && t.measurement.capture(anchor).is_some()
                    && (t.measurement.fs - take.measurement.fs).abs() <= 1.0
            } else {
                t.measurement.speakers.iter().any(|s| take.measurement.capture(s.channel).is_some())
            }
        })?;
        Some((pi, p.name.as_str(), bt))
    });

    let Some((base_idx, base_name, base_take)) = baseline else {
        return Ok((Value::Null, false));
    };

    let c = take.provenance.temperature_c.map(speed_of_sound).unwrap_or(sph_core::SPEED_OF_SOUND);
    let declared = take.moved.as_deref().unwrap_or(&[]);
    let cal = state.active_calibration();

    // Verify against raw capture before splicing so the anchor speaker's live chirp is checked truthfully.
    let verification = verify_measurement_move(
        &BaselineRef { position_index: base_idx, position_name: base_name, take: base_take, calibration: cal },
        take,
        cal,
        layout,
        expectation,
        explicit_exp,
        declared,
        anchored_pair.is_some(),
        c,
    );

    let mut spliced = false;
    if let Some((moved, anchor)) = anchored_pair {
        if splice_onto_baseline {
            if let Ok(sp) = splice_anchored(&base_take.measurement, &take.measurement, moved, anchor) {
                let carries_extra = base_take.channel_count > take.channel_count
                    || base_take.roles.len() > take.roles.len()
                    || sp.measurement.speakers.iter().any(|s| s.channel >= take.roles.len());
                take.measurement = sp.measurement;
                if carries_extra {
                    take.roles = base_take.roles.clone();
                    take.channel_count = base_take.channel_count.max(take.roles.len());
                    take.stereo_sub = base_take.stereo_sub;
                    take.stereo_sub_crossover_hz = base_take.stereo_sub_crossover_hz;
                }
                spliced = true;
            }
        }
    }
    Ok((verification, spliced))
}

fn stage_planner_move(state: &mut ServerState, args: &Value) -> Result<Option<(Layout, AppliedSpeakerMove)>, String> {
    let Some(obj) = args.get("planner_move").and_then(Value::as_object) else {
        return Ok(None);
    };
    ensure_desktop_layout_handover(state, args);
    let mut preview = state.layout.clone();
    let applied = apply_speaker_move_spec(&mut preview, obj)?;
    Ok(Some((preview, applied)))
}

fn commit_planner_move(
    state: &mut ServerState,
    args: &Value,
    next_layout: Layout,
    applied: AppliedSpeakerMove,
) -> Result<(Value, bool), String> {
    let mut planner_updated = false;
    if args.get("live_reload").and_then(Value::as_bool) != Some(false) {
        if let Some(dir) =
            resolve_desktop_data_dir(state, opt_str(args, "data_dir")).or_else(|| state.desktop_data_dir.clone())
        {
            if let Some(p) = sph_core::live_reload::read_live_app(&dir) {
                let target_dir = if p.data_dir.is_dir() { p.data_dir } else { dir };
                let written = write_planner_json(&target_dir, &next_layout)?;
                state.layout_path = Some(written);
                state.desktop_layout_linked = true;
                state.desktop_data_dir = Some(target_dir);
                state.layout_modified_since_desktop_sync = false;
                planner_updated = true;
            }
        }
    }
    state.layout = next_layout;
    if !planner_updated {
        state.layout_modified_since_desktop_sync = true;
    }
    let summary = json!({
        "speaker_index": applied.speaker_index,
        "role": applied.role.name(),
        "description": applied.description,
        "x_m": round_f64(applied.new_pos.x, 3),
        "y_m": round_f64(applied.new_pos.y, 3),
        "z_m": round_f64(applied.new_pos.z, 3),
        "expected_distance_delta_cm": round_f64(applied.expected_distance_delta_m * 100.0, 1),
        "expected_delay_delta_ms": round_f64(applied.expected_delay_delta_ms, 2),
    });
    Ok((summary, planner_updated))
}

pub fn extract_shared_sub(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let mains_idx = opt_usize(args, "mains_only_take_index").unwrap_or(0);
    let full_idx = opt_usize(args, "full_21_take_index").unwrap_or(1);

    let (mains_take, full_take) = {
        let pos = state.position(pos_idx)?;
        let m =
            pos.takes.get(mains_idx).ok_or_else(|| format!("mains_only_take_index {mains_idx} out of range"))?.clone();
        let f = pos.takes.get(full_idx).ok_or_else(|| format!("full_21_take_index {full_idx} out of range"))?.clone();
        (m, f)
    };

    let left_ch =
        opt_usize(args, "left_channel").or_else(|| mains_take.roles.iter().position(|r| *r == Role::Left)).unwrap_or(0);
    let right_ch = opt_usize(args, "right_channel")
        .or_else(|| mains_take.roles.iter().position(|r| *r == Role::Right))
        .unwrap_or(1);
    let sub_ch = opt_usize(args, "sub_channel").unwrap_or(2);

    let extracted = extract_stereo_sub(&mains_take.measurement, &full_take.measurement, left_ch, right_ch, sub_ch)
        .map_err(|e| format!("shared-sub extraction failed: {e}"))?;

    let mut roles = mains_take.roles.clone();
    while roles.len() <= sub_ch {
        roles.push(Role::Other);
    }
    roles[sub_ch] = Role::Sub;

    let mut combined_take = mains_take.clone();
    combined_take.measurement = extracted.measurement;
    combined_take.channel_count = roles.len();
    combined_take.roles = roles;
    combined_take.stereo_sub = StereoSubKind::Separated;
    combined_take.stereo_sub_crossover_hz = Some(extracted.estimated_crossover_hz);

    let replace = opt_bool(args, "replace_position_takes", false);
    let target_name = opt_str(args, "new_position_name").map(ToOwned::to_owned);
    let (out_pos_idx, out_take_idx) = if let Some(name) = target_name {
        state.session.positions.push(PositionData { name, takes: vec![combined_take], ..Default::default() });
        (state.session.positions.len() - 1, 0)
    } else {
        let pos = state.position_mut(pos_idx)?;
        if replace {
            pos.takes = vec![combined_take];
            (pos_idx, 0)
        } else {
            pos.takes.push(combined_take);
            (pos_idx, pos.takes.len() - 1)
        }
    };
    let autosaved = state.autosave_session()?;
    let live = crate::tools::session_sync::sync_modified_session_to_desktop(state, args, false)?;

    Ok(attach_live_reload(
        json!({
            "position_index": out_pos_idx,
            "take_index": out_take_idx,
            "sub_channel": sub_ch,
            "estimated_crossover_hz": round_f64(extracted.estimated_crossover_hz, 1),
            "alignment_shift_ms": round_f64(extracted.alignment_shift_ms, 3),
            "hf_match_rms_db": round_f64(extracted.hf_match_rms_db, 2),
            "hf_level_diff_db": round_f64(extracted.hf_level_diff_db, 2),
            "sub_snr_db": round_f64(extracted.sub_snr_db, 1),
            "warnings": extracted.warnings,
            "autosaved_path": autosaved,
        }),
        live,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::room::Point3;

    #[test]
    fn mcp07_and_mcp13_prevalidate_before_capture_and_check_single_anchored_bounds() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let orig_pos = state.layout.speakers[0].pos;
        state.pending_move = Some(PendingSpeakerMove {
            speaker_index: 0,
            role: Role::Left,
            old_pos: orig_pos,
            new_pos: Point3::new(orig_pos.x + 0.1, orig_pos.y, orig_pos.z),
            seat: state.layout.seat,
            old_distance_m: 2.0,
            new_distance_m: 2.05,
            expected_distance_delta_m: 0.05,
            description: "pending".into(),
        });

        let bad_cases = [
            json!({ "stereo_sub_mode": "invalid", "planner_move": { "role": "left", "dx": "10cm" } }),
            json!({ "expected_distance_delta": "not-a-length", "planner_move": { "role": "left", "dx": "10cm" } }),
            json!({ "position": 99, "planner_move": { "role": "left", "dx": "10cm" } }),
            json!({ "take_kind": "bogus", "planner_move": { "role": "left", "dx": "10cm" } }),
            json!({ "mode": "single_anchored", "moved_channel": 99, "anchor_channel": 0 }),
            json!({ "mode": "single_anchored", "moved_channel": 0, "anchor_channel": 99 }),
        ];

        for args in bad_cases {
            assert!(run_measurement(&mut state, &args).is_err(), "expected err for {args}");
            assert_eq!(state.layout.speakers[0].pos, orig_pos);
            assert!(state.pending_move.is_some());
            assert!(state.session.positions.is_empty());
        }
    }
}
