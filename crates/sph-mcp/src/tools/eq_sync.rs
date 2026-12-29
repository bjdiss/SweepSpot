//! Live EQ transfer, cross-process demo room sync, and live GUI UI-state/screenshot capture.

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::desktop_sync::resolve_desktop_data_dir;
use crate::tools::helpers::{assess_options_for_position, build_position_reports, make_take_inputs, opt_bool, opt_str};
use crate::tools::live_reload::{dispatch_live_reload_with_options, wait_ms_from_args, wait_ms_from_args_with_default};
use serde_json::{json, Value};
use sph_audio::demo;
use sph_core::eq::{evaluate_eq, input_from_measured, input_from_planner_layout};
use sph_core::live_reload::{self, EqLiveTransfer, LiveReloadCommand, DEFAULT_WAIT_MS, PROTOCOL_VERSION};
use std::path::{Path, PathBuf};

/// Push the active solved EQ (`state.last_eq_result`) live into the running SweepSpot GUI.
pub fn sync_eq_to_desktop(
    state: &ServerState,
    args: &Value,
    default_switch_tab: bool,
) -> Result<Option<Value>, String> {
    let explicit_flag = args.get("live_reload").and_then(Value::as_bool);
    if explicit_flag == Some(false) {
        return Ok(None);
    }
    let (Some(ref inp), Some(ref res)) = (&state.last_eq_input, &state.last_eq_result) else {
        return Ok(None);
    };
    let dir = resolve_desktop_data_dir(state, opt_str(args, "data_dir")).or_else(|| state.desktop_data_dir.clone());
    let Some(dir) = dir else {
        return Ok(None);
    };
    let Some(presence) = live_reload::read_live_app(&dir) else {
        return if explicit_flag == Some(true) {
            Ok(Some(json!({
                "app_running": false,
                "live_reloaded": false,
                "hint": "SweepSpot desktop app is not currently running."
            })))
        } else {
            Ok(None)
        };
    };
    let target_dir = if presence.data_dir.is_dir() { presence.data_dir } else { dir };
    let transfer = EqLiveTransfer {
        version: PROTOCOL_VERSION,
        source: if inp.is_measured { "measured".into() } else { "planner".into() },
        position_name: inp.is_measured.then(|| inp.source_name.clone()),
        config: res.config.clone(),
        channels: res.channels.clone(),
        shared_filters: res.shared_filters.clone(),
        mimo_fir: res.mimo_fir.clone(),
        notes: res.metrics.notes.clone(),
    };
    let eq_path = live_reload::write_eq_transfer(&target_dir, &transfer)?;
    let cmd = LiveReloadCommand::ApplyEq {
        eq_path: eq_path.clone(),
        switch_tab: opt_bool(args, "switch_tab", default_switch_tab),
    };
    let outcome = dispatch_live_reload_with_options(Some(&target_dir), cmd, wait_ms_from_args(args), true)?;
    if outcome.timed_out {
        let _ = std::fs::remove_file(&eq_path);
    }
    Ok(Some(outcome.to_json()))
}

/// Pull the live EQ displayed in SweepSpot's `EQ & DSP` tab back into MCP state.
pub fn pull_eq_from_desktop(state: &mut ServerState, args: &Value, dir: &Path) -> Result<Option<Value>, String> {
    if live_reload::read_live_app(dir).is_none() {
        return Ok(None);
    }
    let cmd = LiveReloadCommand::CaptureUiState {
        include_snapshot: false,
        include_screenshot: false,
        include_eq_transfer: true,
        output_path: None,
    };
    let outcome = dispatch_live_reload_with_options(Some(dir), cmd, wait_ms_from_args(args), true)?;
    let Some(export_path) =
        outcome.ack.as_ref().and_then(|a| a.details.get("eq_export_path")).and_then(Value::as_str).map(PathBuf::from)
    else {
        return Ok(None);
    };
    if !export_path.is_file() {
        return Ok(None);
    }
    let transfer: EqLiveTransfer = live_reload::read_eq_transfer_and_remove(&export_path)?;
    let fs = transfer.config.sample_rate.clamp(8_000.0, 384_000.0);
    let inp = if transfer.source.eq_ignore_ascii_case("measured") {
        let sel = transfer.position_name.as_deref().map(|n| Value::String(n.to_string()));
        let pos_idx = state.resolve_position_index(sel.as_ref()).or_else(|_| state.resolve_position_index(None))?;
        let pos = state.position(pos_idx)?;
        let cal = state.active_calibration();
        let reports = build_position_reports(pos, cal, args)?;
        let takes = make_take_inputs(pos, &reports, cal);
        let opts = assess_options_for_position(state, pos, args)?;
        input_from_measured(&pos.name, &takes, &opts, None)
            .ok_or("could not reconstruct measured EQ input from session")?
    } else {
        input_from_planner_layout(&state.layout, fs).ok_or("could not reconstruct planner EQ input from layout")?
    };
    let res = evaluate_eq(
        &inp,
        &transfer.config,
        transfer.channels,
        transfer.shared_filters,
        transfer.mimo_fir,
        transfer.notes,
    );
    let summary = json!({
        "source": transfer.source,
        "source_name": inp.source_name,
        "mode": res.config.mode.label(),
        "active_filter_count": res.metrics.active_filter_count,
        "roughness_before_db": round_f64(res.metrics.roughness_before_db, 2),
        "roughness_after_db": round_f64(res.metrics.roughness_after_db, 2),
        "preamp_db": round_f64(res.metrics.preamp_db, 2),
        "has_fir": res.mimo_fir.is_some(),
    });
    state.last_eq_input = Some(inp);
    state.last_eq_result = Some(res);
    Ok(Some(summary))
}

/// Export the in-process simulated demo room snapshot and sync it live to the running GUI.
pub fn sync_demo_room_to_desktop(
    state: &ServerState,
    args: &Value,
    select_demo_devices: bool,
    demo_output_id: Option<String>,
    switch_tab: bool,
) -> Result<Option<Value>, String> {
    let explicit_flag = args.get("live_reload").and_then(Value::as_bool);
    if explicit_flag == Some(false) {
        return Ok(None);
    }
    let dir = resolve_desktop_data_dir(state, opt_str(args, "data_dir")).or_else(|| state.desktop_data_dir.clone());
    let Some(dir) = dir else {
        return Ok(None);
    };
    let Some(presence) = live_reload::read_live_app(&dir) else {
        return if explicit_flag == Some(true) {
            Ok(Some(json!({
                "app_running": false,
                "live_reloaded": false,
                "hint": "SweepSpot desktop app is not currently running."
            })))
        } else {
            Ok(None)
        };
    };
    let target_dir = if presence.data_dir.is_dir() { presence.data_dir } else { dir };
    let snap = demo::export_snapshot();
    let scene_path = live_reload::write_payload_file(&target_dir, "demo-scene", &snap)?;
    let cmd = LiveReloadCommand::SyncDemoRoom {
        scene_path: Some(scene_path.clone()),
        select_demo_devices,
        demo_output_id,
        switch_tab: opt_bool(args, "switch_tab", switch_tab),
    };
    let outcome = dispatch_live_reload_with_options(Some(&target_dir), cmd, wait_ms_from_args(args), true)?;
    if outcome.timed_out {
        let _ = std::fs::remove_file(&scene_path);
    }
    Ok(Some(outcome.to_json()))
}

/// Capture live UI state, optional `DebugSnapshot` JSON, and optional PNG window screenshot.
pub fn capture_desktop_ui(state: &ServerState, args: &Value, explicit_dir: Option<&str>) -> Result<Value, String> {
    let dir = resolve_desktop_data_dir(state, explicit_dir)
        .ok_or("could not locate SweepSpot desktop data folder; pass 'data_dir' or open SweepSpot first")?;
    let include_snapshot = opt_bool(args, "include_snapshot", false);
    let include_screenshot = opt_bool(args, "include_screenshot", false);
    let explicit_out = opt_str(args, "output_path").map(PathBuf::from);
    let cmd = LiveReloadCommand::CaptureUiState {
        include_snapshot,
        include_screenshot,
        include_eq_transfer: false,
        output_path: explicit_out.clone(),
    };
    let wait_ms = wait_ms_from_args_with_default(args, DEFAULT_WAIT_MS.max(8_000));
    let outcome = dispatch_live_reload_with_options(Some(&dir), cmd, wait_ms, true)?;

    let mut out = json!({
        "action": "capture_ui",
        "data_dir": outcome.data_dir,
        "app_running": outcome.app_running,
        "captured": outcome.live_reloaded,
        "timed_out": outcome.timed_out,
        "hint": outcome.hint,
    });

    if let Some(ref ack) = outcome.ack {
        if let Some(obj) = out.as_object_mut() {
            if let Some(ui_state) = ack.details.get("ui_state") {
                obj.insert("ui_state".into(), ui_state.clone());
            }
            if let Some(sp) = ack.details.get("snapshot_path") {
                obj.insert("snapshot_path".into(), sp.clone());
            }
            if let Some(avail) = ack.details.get("screenshot_available") {
                obj.insert("screenshot_available".into(), avail.clone());
            }
            if let Some(note) = ack.details.get("screenshot_note") {
                obj.insert("screenshot_note".into(), note.clone());
            }
            if let Some(w) = ack.details.get("screenshot_width") {
                obj.insert("screenshot_width".into(), w.clone());
            }
            if let Some(h) = ack.details.get("screenshot_height") {
                obj.insert("screenshot_height".into(), h.clone());
            }
            if let Some(b) = ack.details.get("screenshot_bytes") {
                obj.insert("screenshot_bytes".into(), b.clone());
            }
        }
        if let Some(shot_path) = ack.details.get("screenshot_path").and_then(Value::as_str).map(PathBuf::from) {
            if shot_path.is_file() {
                let keep_file =
                    explicit_out.as_ref().is_some_and(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")));
                if keep_file {
                    out["screenshot_path"] = json!(shot_path);
                }
                if let Ok(bytes) = std::fs::read(&shot_path) {
                    crate::image_blocks::attach_png_block(&mut out, &bytes);
                }
                if !keep_file {
                    let _ = std::fs::remove_file(&shot_path);
                }
            }
        }
    }
    Ok(out)
}
