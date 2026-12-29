//! Helpers for demo-aware desktop session autosaves, divergence-safe live session sync,
//! and live Room Planner snapshot index synchronization.

use crate::state::ServerState;
use crate::tools::desktop_sync::resolve_desktop_data_dir;
use crate::tools::helpers::{opt_bool, opt_str};
use crate::tools::live_reload::{dispatch_live_reload_with_options, wait_ms_from_args, wait_ms_from_args_with_default};
use serde_json::{json, Value};
use sph_audio::is_demo_id;
use sph_core::live_reload::{self, AppPresence, LiveReloadCommand, DEFAULT_SESSION_WAIT_MS};
use sph_core::session_file;
use std::path::{Path, PathBuf};

pub fn autosave_filename(is_demo: bool) -> &'static str {
    if is_demo {
        "autosave-demo.sphs"
    } else {
        "autosave.sphs"
    }
}

/// True when the active session contains only simulated `demo:*` takes, or when it is empty
/// and this MCP server runs in `--demo-only` mode.
pub fn session_is_all_demo(state: &ServerState) -> bool {
    let mut saw_take = false;
    for pos in &state.session.positions {
        for take in &pos.takes {
            saw_take = true;
            if !is_demo_id(&take.provenance.input_id) || !is_demo_id(&take.provenance.output_id) {
                return false;
            }
        }
    }
    if saw_take {
        true
    } else {
        state.config.demo_only
    }
}

/// Decide whether a session written to or loaded by the desktop app belongs to the demo autosave.
pub fn resolve_is_demo_session(state: &ServerState, presence: Option<&AppPresence>, args: &Value) -> bool {
    if let Some(explicit) = args.get("demo_session").and_then(Value::as_bool) {
        return explicit;
    }
    if presence.is_some_and(|p| p.demo_session) {
        return true;
    }
    session_is_all_demo(state)
}

/// Save the active MCP session to `dir/autosave[-demo].sphs` without altering `state.session_path`.
pub fn persist_desktop_autosave(state: &ServerState, dir: &Path, is_demo: bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create '{}': {e}", dir.display()))?;
    let mut snap = state.session.clone();
    snap.saved_unix = session_file::Provenance::now();
    snap.calibration = state.active_calibration().cloned();
    let dest = dir.join(autosave_filename(is_demo));
    session_file::save(&dest, &snap).map_err(|e| format!("save {}: {e}", dest.display()))?;
    Ok(dest)
}

/// Push an edited MCP session to a running SweepSpot desktop app so the GUI stays in sync
/// (preventing future `AppendTakeDelta` divergence errors).
pub fn sync_modified_session_to_desktop(
    state: &mut ServerState,
    args: &Value,
    default_switch_tab: bool,
) -> Result<Option<Value>, String> {
    let explicit_flag = args.get("live_reload").and_then(Value::as_bool);
    if explicit_flag == Some(false) {
        return Ok(None);
    }
    let dir = resolve_desktop_data_dir(state, opt_str(args, "data_dir")).or_else(|| state.desktop_data_dir.clone());
    let Some(dir) = dir else {
        return if explicit_flag == Some(true) {
            Ok(Some(json!({
                "app_running": false,
                "live_reloaded": false,
                "in_progress": false,
                "timed_out": false,
                "data_dir": Value::Null,
                "ack": Value::Null,
                "hint": "Could not locate SweepSpot desktop data folder.",
            })))
        } else {
            Ok(None)
        };
    };

    let presence = live_reload::read_live_app(&dir);
    if presence.is_none() {
        return if explicit_flag == Some(true) {
            Ok(Some(json!({
                "app_running": false,
                "live_reloaded": false,
                "in_progress": false,
                "timed_out": false,
                "data_dir": dir,
                "ack": Value::Null,
                "hint": "SweepSpot desktop app is not currently running.",
            })))
        } else {
            Ok(None)
        };
    }

    let presence = presence.unwrap();
    let target_dir = if presence.data_dir.is_dir() { presence.data_dir.clone() } else { dir };
    let is_demo = resolve_is_demo_session(state, Some(&presence), args);
    persist_desktop_autosave(state, &target_dir, is_demo)?;

    let wait_ms = wait_ms_from_args_with_default(args, DEFAULT_SESSION_WAIT_MS);
    let wait_for_complete = opt_bool(args, "wait_for_complete", true);
    let cmd = LiveReloadCommand::ReloadDesktopState {
        planner: false,
        snapshots: false,
        session: true,
        session_is_demo: is_demo,
        calibration_path: None,
        clear_calibration: false,
        hardware_profile: false,
        settings: None,
        switch_tab: opt_bool(args, "switch_tab", default_switch_tab),
    };
    let outcome = dispatch_live_reload_with_options(Some(&target_dir), cmd, wait_ms, wait_for_complete)?;
    Ok(Some(outcome.to_json()))
}

/// Signal the running SweepSpot desktop app to reload `snapshots.json` and pinned comparison state.
pub fn sync_snapshots_to_desktop(state: &ServerState, args: &Value, store_dir: &Path) -> Result<Option<Value>, String> {
    let explicit_flag = args.get("live_reload").and_then(Value::as_bool);
    if explicit_flag == Some(false) {
        return Ok(None);
    }
    let dir = if live_reload::read_live_app(store_dir).is_some() {
        Some(store_dir.to_path_buf())
    } else {
        resolve_desktop_data_dir(state, opt_str(args, "data_dir"))
    };
    let Some(target_dir) = dir else {
        return Ok(None);
    };
    let Some(presence) = live_reload::read_live_app(&target_dir) else {
        return Ok(None);
    };
    let live_dir = if presence.data_dir.is_dir() { presence.data_dir } else { target_dir };
    if !same_path(&live_dir, store_dir) {
        return Ok(None);
    }
    let cmd = LiveReloadCommand::ReloadDesktopState {
        planner: false,
        snapshots: true,
        session: false,
        session_is_demo: false,
        calibration_path: None,
        clear_calibration: false,
        hardware_profile: false,
        settings: None,
        switch_tab: opt_bool(args, "switch_tab", false),
    };
    let outcome = dispatch_live_reload_with_options(Some(&live_dir), cmd, wait_ms_from_args(args), true)?;
    Ok(Some(outcome.to_json()))
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}
