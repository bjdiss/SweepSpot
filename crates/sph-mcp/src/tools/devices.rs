//! Tools for audio device discovery, mic/SPL level checks, mic calibration, signal-chain
//! verification, and live EQ audition playback.

use crate::safety::{
    check_live_audio_allowed, round_f64, validate_audition_level, validate_sweep_level, MediaPauseGuard,
    DEFAULT_AUDITION_LEVEL_DBFS, DEFAULT_SWEEP_LEVEL_DBFS,
};
use crate::state::ServerState;
use crate::tools::desktop_sync::resolve_desktop_data_dir;
use crate::tools::helpers::{opt_bool, opt_f64, opt_str, opt_usize};
use crate::tools::live_reload::{attach_live_reload, maybe_live_reload_clear_calibration, maybe_live_reload_file};
use serde_json::{json, Value};
use sph_audio::{
    is_demo_id, list_devices, output_format, play_and_record_with, suggest_microphone, AuditionChain, AuditionPlayer,
    AuditionSignal, InputMeter, Monitor, RunOptions, DEMO_ID, DEMO_STEREO_SUB_ID, DEMO_SURROUND_ID,
};
use sph_core::analysis::{analyze, AnalysisSettings};
use sph_core::calibration::Calibration;
use sph_core::chain;
use sph_core::level::{assess_level, dbfs_to_spl, noise_program_channels, spl_offset_from_calibration, Weighting};
use sph_core::lin_to_db;
use sph_core::live_reload::LiveFileKind;
use sph_core::plan::{MeasurementPlan, PlanSettings};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

pub fn list_audio_devices(state: &ServerState, _args: &Value) -> Result<Value, String> {
    let inputs = list_devices(true);
    let outputs = list_devices(false);
    let suggested_idx = suggest_microphone(&inputs);
    let suggested_mic = suggested_idx.and_then(|i| inputs.get(i));
    let default_out = outputs.iter().find(|d| d.is_default).or_else(|| outputs.first());
    let warnings = match (default_out, suggested_mic) {
        (Some(o), Some(i)) => chain::device_warnings(&o.name, &i.name),
        _ => Vec::new(),
    };

    Ok(json!({
        "demo_only_mode": state.config.demo_only,
        "suggested_microphone": suggested_mic.map(|d| json!({
            "id": d.id, "name": d.name, "channels": d.channels, "sample_rate": d.sample_rate
        })),
        "built_in_demo_ids": {
            "microphone": DEMO_ID,
            "stereo": DEMO_ID,
            "stereo_shared_sub_2_1": DEMO_STEREO_SUB_ID,
            "surround_5_1": DEMO_SURROUND_ID,
        },
        "device_warnings": warnings,
        "inputs": inputs.iter().map(|d| json!({
            "id": d.id,
            "name": d.name,
            "display_name": d.display_name(),
            "channels": d.channels,
            "sample_rate": d.sample_rate,
            "is_default": d.is_default,
            "is_demo": d.is_demo(),
        })).collect::<Vec<_>>(),
        "outputs": outputs.iter().map(|d| json!({
            "id": d.id,
            "name": d.name,
            "display_name": d.display_name(),
            "channels": d.channels,
            "sample_rate": d.sample_rate,
            "is_default": d.is_default,
            "is_demo": d.is_demo(),
        })).collect::<Vec<_>>(),
    }))
}

pub fn check_mic_level(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let input_id = match opt_str(args, "input_id") {
        Some(id) => id.to_string(),
        None if state.config.demo_only => DEMO_ID.to_string(),
        None => match state
            .hardware
            .as_ref()
            .and_then(|h| h.routing.input_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(id) => id.to_string(),
            None => {
                let inputs = list_devices(true);
                let idx = suggest_microphone(&inputs).ok_or("no input audio devices available")?;
                inputs[idx].id.clone()
            }
        },
    };
    let output_id = opt_str(args, "output_id").map(ToOwned::to_owned);
    check_live_audio_allowed(state.config.demo_only, Some(&input_id), output_id.as_deref())?;

    let weighting = match opt_str(args, "weighting").unwrap_or("Z").to_ascii_uppercase().as_str() {
        "A" => Weighting::A,
        "C" => Weighting::C,
        _ => Weighting::Z,
    };
    let spl_offset = state.active_calibration().and_then(spl_offset_from_calibration);

    // Optional active pink-noise playback level check when `output_id` is supplied.
    if let Some(out_id) = output_id {
        state.stop_audition();
        let level_dbfs = validate_sweep_level(
            opt_f64(args, "level_dbfs").unwrap_or(DEFAULT_SWEEP_LEVEL_DBFS),
            opt_bool(args, "force_loud", false),
        )?;
        let duration_s = (opt_f64(args, "duration_ms").unwrap_or(2000.0) / 1000.0).clamp(0.5, 8.0);
        let channels: Vec<usize> = args
            .get("channels")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect())
            .filter(|v: &Vec<usize>| !v.is_empty())
            .unwrap_or_else(|| vec![0]);

        let fmt = output_format(&out_id).map_err(|e| format!("output device error: {e}"))?;
        let prog =
            Arc::new(noise_program_channels(fmt.sample_rate, &channels, level_dbfs, duration_s, 1.5, 0x1E7E_1C00));
        let is_demo = is_demo_id(&out_id) && is_demo_id(&input_id);
        let pause_guard = MediaPauseGuard::engage(opt_bool(args, "pause_media", true), is_demo);
        let meter = Arc::new(InputMeter::new());
        meter.set_weighting(weighting);
        let meter_bg = meter.clone();
        let in_id_bg = input_id.clone();
        let out_id_bg = out_id.clone();

        let cap = std::thread::Builder::new()
            .name("sph-mcp-level-check".into())
            .spawn(move || {
                let cancel = AtomicBool::new(false);
                let opts = RunOptions { meter: Some(meter_bg), demo_realtime: false };
                play_and_record_with(&in_id_bg, &out_id_bg, prog, &mut |_| {}, &cancel, &opts)
            })
            .map_err(|e| format!("failed to spawn audio worker: {e}"))?
            .join()
            .map_err(|_| "level check worker thread panicked".to_string())?
            .map_err(|e| format!("level check failed: {e}"))?;

        let resumed = pause_guard.resume_now();
        let reading = assess_level(&cap.samples, cap.input_rate);
        let spl = spl_offset.map(|k| dbfs_to_spl(reading.rms_dbfs, k));

        return Ok(json!({
            "mode": "pink_noise_check",
            "input_id": input_id,
            "output_id": out_id,
            "channels": channels,
            "playback_level_dbfs": level_dbfs,
            "sample_rate": cap.input_rate,
            "rms_dbfs": round_f64(reading.rms_dbfs, 2),
            "peak_dbfs": round_f64(reading.peak_dbfs, 2),
            "estimated_spl_db": spl.and_then(|v| round_f64(v, 1)),
            "verdict": format!("{:?}", reading.verdict),
            "ok": reading.verdict.is_ok(),
            "message": reading.verdict.message(),
            "xruns": cap.xruns,
            "overflowed": cap.overflowed,
            "resumed_media": resumed,
        }));
    }

    // Passive ambient microphone level monitor.
    let duration_ms = opt_usize(args, "duration_ms").unwrap_or(800).clamp(150, 5000);
    let meter = Arc::new(InputMeter::new());
    meter.set_weighting(weighting);
    let monitor = Monitor::start(&input_id, meter.clone());
    let mut frames = 0usize;
    let mut sum_sq = 0.0f64;
    let mut w_sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    let mut clipped = 0usize;
    let mut sr = 0.0f64;

    let steps = (duration_ms / 50).max(1);
    for _ in 0..steps {
        std::thread::sleep(Duration::from_millis(50));
        let r = meter.take();
        if r.frames > 0 {
            sum_sq += r.mean_square * r.frames as f64;
            w_sum_sq += r.weighted_mean_square * r.frames as f64;
            frames += r.frames;
            peak = peak.max(r.peak);
            clipped += r.clipped;
            sr = r.sample_rate;
        }
    }
    drop(monitor);
    if let Some(err) = meter.error() {
        return Err(format!("microphone monitor failed: {err}"));
    }
    if frames == 0 {
        return Err("microphone delivered 0 samples (check permissions, mute switch, or device ID)".into());
    }

    let rms = (sum_sq / frames as f64).sqrt();
    let w_rms = (w_sum_sq / frames as f64).sqrt();
    let rms_dbfs = lin_to_db(rms);
    let weighted_dbfs = lin_to_db(w_rms);
    let peak_dbfs = lin_to_db(peak as f64);
    let clipping = clipped > 0 || peak_dbfs >= -0.5;
    let silent = rms_dbfs < -115.0;
    let health = if clipping {
        "clipping"
    } else if silent {
        "silent"
    } else {
        "ok"
    };

    Ok(json!({
        "mode": "ambient_monitor",
        "input_id": input_id,
        "duration_ms": duration_ms,
        "sample_rate": sr,
        "frames": frames,
        "weighting": weighting.suffix(),
        "rms_dbfs": round_f64(rms_dbfs, 2),
        "weighted_rms_dbfs": round_f64(weighted_dbfs, 2),
        "peak_dbfs": round_f64(peak_dbfs, 2),
        "clipped_samples": clipped,
        "clipping": clipping,
        "silent": silent,
        "health": health,
        "estimated_spl_db": spl_offset.and_then(|k| round_f64(dbfs_to_spl(weighted_dbfs, k), 1)),
    }))
}

pub fn load_calibration(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    if opt_bool(args, "clear", false) {
        state.calibration = None;
        state.calibration_path = None;
        state.session.calibration = None;
        let live = maybe_live_reload_clear_calibration(state, args)?;
        return Ok(attach_live_reload(json!({ "loaded": false, "cleared": true }), live));
    }

    let (cal, path_opt) = if let Some(path_str) = opt_str(args, "path") {
        let p = PathBuf::from(path_str);
        let c = Calibration::load(&p).map_err(|e| format!("failed to load calibration '{}': {e}", p.display()))?;
        (c, Some(p))
    } else if let Some(text) = opt_str(args, "text") {
        let name = opt_str(args, "source_name").unwrap_or("inline_cal.txt");
        let c = Calibration::parse(text, name).map_err(|e| format!("failed to parse calibration text: {e}"))?;
        let materialized = if opt_bool(args, "live_reload", false) {
            let base = resolve_desktop_data_dir(state, opt_str(args, "data_dir"))
                .unwrap_or_else(|| state.resolve_output_dir(None));
            let _ = std::fs::create_dir_all(&base);
            let p = base.join("mcp-calibration.txt");
            std::fs::write(&p, text).map_err(|e| format!("failed to write '{}': {e}", p.display()))?;
            Some(p)
        } else {
            None
        };
        (c, materialized)
    } else {
        return Err("provide 'path', 'text', or clear=true".into());
    };

    let info = json!({
        "loaded": true,
        "path": path_opt,
        "source_name": cal.source_name,
        "serial": cal.serial,
        "is_umik": cal.is_umik(),
        "sens_factor_db": cal.sens_factor_db,
        "analog_gain_db": cal.analog_gain_db,
        "spl_offset_db": spl_offset_from_calibration(&cal).and_then(|v| round_f64(v, 2)),
        "points": cal.points.len(),
        "min_hz": cal.points.first().and_then(|p| round_f64(p.0, 2)),
        "max_hz": cal.points.last().and_then(|p| round_f64(p.0, 2)),
        "fingerprint": cal.fingerprint(),
        "summary": cal.summary(),
    });
    let live_path = path_opt.clone();
    state.calibration = Some(cal.clone());
    state.calibration_path = path_opt;
    state.session.calibration = Some(cal);
    let live = match live_path {
        Some(ref p) => maybe_live_reload_file(state, args, p, LiveFileKind::Calibration, false)?,
        None => None,
    };
    Ok(attach_live_reload(info, live))
}

pub fn run_signal_chain_check(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    // Mode 1: Evaluate an already-captured take's chain probes in the active session.
    if args.get("position").is_some() || args.get("take_index").is_some() {
        let pos_idx = state.resolve_position_index(args.get("position"))?;
        let pos = state.position(pos_idx)?;
        let take_idx = opt_usize(args, "take_index").unwrap_or_else(|| pos.takes.len().saturating_sub(1));
        let take = pos.takes.get(take_idx).ok_or_else(|| format!("take_index {take_idx} out of range"))?;
        let cal = state.active_calibration();
        let rep = chain::evaluate(&take.measurement, cal)
            .ok_or("could not evaluate signal chain (reference capture missing)")?;
        let dev_warnings = chain::device_warnings(&take.provenance.output_name, &take.provenance.input_name);
        return Ok(format_chain_report(&rep, dev_warnings, None));
    }

    // Mode 2: Run live chain-check probe sweeps (-10 dB and -20 dB) on hardware or demo.
    let output_id = opt_str(args, "output_id").unwrap_or(DEMO_ID).to_string();
    let input_id = opt_str(args, "input_id").unwrap_or(DEMO_ID).to_string();
    check_live_audio_allowed(state.config.demo_only, Some(&input_id), Some(&output_id))?;
    state.stop_audition();

    let reference_channel = opt_usize(args, "reference_channel").unwrap_or(0);
    let level_dbfs = validate_sweep_level(
        opt_f64(args, "level_dbfs").unwrap_or(DEFAULT_SWEEP_LEVEL_DBFS),
        opt_bool(args, "force_loud", false),
    )?;
    let probes_db: Vec<f64> = args
        .get("probes_db")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_f64).filter(|v| v.is_finite() && *v < 0.0 && *v >= -40.0).collect())
        .filter(|v: &Vec<f64>| !v.is_empty())
        .unwrap_or_else(|| vec![-10.0, -20.0]);

    let fmt = output_format(&output_id).map_err(|e| format!("output device error: {e}"))?;
    let mut settings = PlanSettings { level_dbfs, ..Default::default() };
    if let Some(dur) = opt_f64(args, "sweep_duration_s") {
        settings.sweep.duration_s = dur.clamp(1.0, 10.0);
    }
    let plan = MeasurementPlan::chain_check(fmt.sample_rate, reference_channel, &settings, &probes_db);
    let program = Arc::new(plan.program());

    let is_demo = is_demo_id(&output_id) && is_demo_id(&input_id);
    let pause_guard = MediaPauseGuard::engage(opt_bool(args, "pause_media", true), is_demo);
    let in_bg = input_id.clone();
    let out_bg = output_id.clone();

    let cap = std::thread::Builder::new()
        .name("sph-mcp-chain-check".into())
        .spawn(move || {
            let cancel = AtomicBool::new(false);
            play_and_record_with(&in_bg, &out_bg, program, &mut |_| {}, &cancel, &RunOptions::default())
        })
        .map_err(|e| format!("failed to spawn audio worker: {e}"))?
        .join()
        .map_err(|_| "chain-check worker panicked".to_string())?
        .map_err(|e| format!("chain-check capture failed: {e}"))?;

    let _ = pause_guard.resume_now();
    let meas = analyze(&cap.samples, cap.input_rate, &plan, &AnalysisSettings::default())
        .map_err(|e| format!("chain-check analysis failed: {e}"))?;
    let rep = chain::evaluate(&meas, state.active_calibration())
        .ok_or("chain-check analysis produced no reference capture")?;

    let dev_warnings = chain::device_warnings(&output_id, &input_id);
    Ok(format_chain_report(
        &rep,
        dev_warnings,
        Some(json!({
            "output_id": output_id,
            "input_id": input_id,
            "reference_channel": reference_channel,
            "level_dbfs": level_dbfs,
            "clock_drift_ppm": round_f64(meas.clock_drift_ppm, 2),
            "input_peak_dbfs": round_f64(meas.input_peak_dbfs, 2),
            "xruns": cap.xruns,
        })),
    ))
}

fn format_chain_report(rep: &chain::ChainReport, device_warnings: Vec<String>, run_info: Option<Value>) -> Value {
    json!({
        "ok": rep.ok,
        "problems": rep.problems,
        "device_warnings": device_warnings,
        "thd_bass": rep.thd_bass.map(|t| json!({
            "freq_hz": round_f64(t.freq_hz, 1),
            "percent": round_f64(t.percent, 2),
            "noise_limited": t.noise_limited,
        })),
        "thd_mid": rep.thd_mid.map(|t| json!({
            "freq_hz": round_f64(t.freq_hz, 1),
            "percent": round_f64(t.percent, 2),
            "noise_limited": t.noise_limited,
        })),
        "probes": rep.probes.iter().map(|p| json!({
            "gain_db": round_f64(p.gain_db, 1),
            "level_error_db": round_f64(p.level_error_db, 2),
            "bass_tilt_db": round_f64(p.bass_tilt_db, 2),
            "treble_tilt_db": round_f64(p.treble_tilt_db, 2),
            "shape_rms_db": round_f64(p.shape_rms_db, 2),
            "snr_db": round_f64(p.snr_db, 1),
        })).collect::<Vec<_>>(),
        "run": run_info,
    })
}

pub fn audition_eq(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").unwrap_or("status").to_ascii_lowercase();
    match action.as_str() {
        "status" => Ok(json!({
            "active": state.audition.is_some(),
            "sample_rate": state.audition.as_ref().map(AuditionPlayer::sample_rate),
            "error": state.audition.as_ref().and_then(AuditionPlayer::error),
        })),
        "stop" => {
            let was_active = state.stop_audition();
            Ok(json!({ "active": false, "stopped": was_active }))
        }
        "start" => {
            let output_id = opt_str(args, "output_id");
            if state.config.demo_only {
                return Err("audition_eq requires live audio output and is blocked in --demo-only mode".into());
            }
            check_live_audio_allowed(state.config.demo_only, None, output_id)?;
            let eq = state.last_eq_result.clone().ok_or("no solved EQ in memory; call solve_eq first")?;
            let level = validate_audition_level(
                opt_f64(args, "level_dbfs").map(|v| v as f32).unwrap_or(DEFAULT_AUDITION_LEVEL_DBFS),
            )?;
            let bypass = opt_bool(args, "bypass", false);
            let signal = parse_audition_signal(opt_str(args, "signal"))?;

            state.stop_audition();
            let fs =
                output_id.and_then(|id| output_format(id).ok()).map_or(eq.config.sample_rate, |f| f.sample_rate as f64);
            let chain = AuditionChain::from_eq_result(&eq, fs);
            let (player, started) = AuditionPlayer::start(output_id, level, bypass, signal, chain)
                .map_err(|e| format!("failed to start EQ audition: {e}"))?;
            if (started.sample_rate as f64 - fs).abs() > 0.5 {
                player.update_chain(AuditionChain::from_eq_result(&eq, started.sample_rate as f64));
            }
            state.audition = Some(player);
            Ok(json!({
                "active": true,
                "device_name": started.device_name,
                "sample_rate": started.sample_rate,
                "channels": started.channels,
                "level_dbfs": level,
                "bypass": bypass,
                "signal": format!("{signal:?}"),
            }))
        }
        "update" => {
            let has_bypass = args.get("bypass").and_then(Value::as_bool);
            let sig_opt = opt_str(args, "signal").map(|s| parse_audition_signal(Some(s))).transpose()?;
            let refresh = opt_bool(args, "refresh_eq", false);
            let eq_snapshot = refresh.then(|| state.last_eq_result.clone()).flatten();

            let player = state.audition.as_mut().ok_or("audition is not running; call action='start' first")?;
            if let Some(b) = has_bypass {
                player.set_bypass(b);
            }
            if let Some(s) = sig_opt {
                player.set_signal(s);
            }
            if let Some(eq) = eq_snapshot {
                let chain = AuditionChain::from_eq_result(&eq, player.sample_rate() as f64);
                player.update_chain(chain);
            }
            Ok(json!({
                "active": true,
                "sample_rate": player.sample_rate(),
                "error": player.error(),
            }))
        }
        other => Err(format!("unknown audition action '{other}' (expected start, update, stop, status)")),
    }
}

fn parse_audition_signal(s: Option<&str>) -> Result<AuditionSignal, String> {
    match s.unwrap_or("pink_full").trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "pink_full" | "pink_noise" | "pink" | "full" => Ok(AuditionSignal::PinkFull),
        "pink_bass" | "bass_sweep" | "bass" => Ok(AuditionSignal::PinkBass),
        other => Err(format!("unknown audition signal '{other}' (expected pink_full or pink_bass)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;

    #[test]
    fn mcp15_check_mic_level_demo_only_defaults_to_demo_id() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let res = check_mic_level(&mut state, &json!({ "duration_ms": 150 }));
        match res {
            Ok(v) => assert_eq!(v["input_id"], DEMO_ID),
            Err(e) => assert!(!e.contains("--demo-only"), "unexpected demo-only block: {e}"),
        }
    }
}
