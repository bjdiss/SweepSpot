//! MCP-side live-reload orchestration for the running SweepSpot desktop app.

use crate::hardware::HardwareProfile;
use crate::state::ServerState;
use crate::tools::desktop_sync::{resolve_desktop_data_dir, write_planner_json};
use crate::tools::helpers::{opt_bool, opt_str, req_str};
use serde_json::{json, Value};
use sph_core::calibration::Calibration;
use sph_core::layout_file::LayoutFile;
use sph_core::live_reload::{
    self, AppTab, LiveFileKind, LiveReloadAck, LiveReloadAckStatus, LiveReloadCommand, PlannerMapOverlay,
    PlannerViewMode, DEFAULT_REQUEST_TTL_MS, DEFAULT_SESSION_WAIT_MS, DEFAULT_WAIT_MS, MAX_WAIT_MS,
};
use sph_core::session_file;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct LiveReloadOutcome {
    pub app_running: bool,
    pub live_reloaded: bool,
    pub in_progress: bool,
    pub timed_out: bool,
    pub data_dir: Option<PathBuf>,
    pub ack: Option<LiveReloadAck>,
    pub hint: String,
}

impl LiveReloadOutcome {
    pub fn to_json(&self) -> Value {
        json!({
            "app_running": self.app_running,
            "live_reloaded": self.live_reloaded,
            "in_progress": self.in_progress,
            "timed_out": self.timed_out,
            "status": self.ack.as_ref().map(|a| a.status.as_str()),
            "data_dir": self.data_dir,
            "ack": self.ack,
            "hint": self.hint,
        })
    }
}

pub fn wait_ms_from_args(args: &Value) -> u64 {
    wait_ms_from_args_with_default(args, DEFAULT_WAIT_MS)
}

pub fn wait_ms_from_args_with_default(args: &Value, default_ms: u64) -> u64 {
    args.get("wait_ms").and_then(Value::as_u64).unwrap_or(default_ms).min(MAX_WAIT_MS)
}

pub fn inspect_live_app(dir: Option<&Path>) -> Value {
    let Some(d) = dir else {
        return json!({ "running": false });
    };
    let now = live_reload::now_unix_ms();
    match live_reload::read_app_presence(d) {
        Some(p) if live_reload::is_presence_live(&p, now) => json!({
            "running": true,
            "pid": p.pid,
            "app_version": p.app_version,
            "demo_session": p.demo_session,
            "data_dir": p.data_dir,
            "heartbeat_age_ms": now.saturating_sub(p.heartbeat_unix_ms),
        }),
        _ => json!({ "running": false }),
    }
}

/// Resolve a user-provided file path into an absolute existing path so `sph-app` can read it
/// regardless of working directory differences between MCP host and desktop app.
pub fn resolve_input_path(state: &ServerState, raw: &str, explicit_dir: Option<&str>) -> Result<PathBuf, String> {
    let direct = PathBuf::from(raw);
    if direct.is_file() {
        return Ok(live_reload::canonical_clean_path(&direct));
    }
    if direct.is_relative() {
        let mut bases = Vec::new();
        if let Some(ref d) = state.config.data_dir {
            bases.push(d.clone());
        }
        if let Some(d) = resolve_desktop_data_dir(state, explicit_dir) {
            bases.push(d);
        }
        for base in bases {
            let cand = base.join(&direct);
            if cand.is_file() {
                return Ok(live_reload::canonical_clean_path(&cand));
            }
        }
    }
    Err(format!("file not found: '{raw}'"))
}

pub fn dispatch_live_reload(
    dir: Option<&Path>,
    command: LiveReloadCommand,
    wait_ms: u64,
) -> Result<LiveReloadOutcome, String> {
    dispatch_live_reload_with_options(dir, command, wait_ms, true)
}

pub fn dispatch_live_reload_with_options(
    dir: Option<&Path>,
    command: LiveReloadCommand,
    wait_ms: u64,
    wait_for_complete: bool,
) -> Result<LiveReloadOutcome, String> {
    let Some(dir) = dir else {
        return Ok(LiveReloadOutcome {
            app_running: false,
            live_reloaded: false,
            in_progress: false,
            timed_out: false,
            data_dir: None,
            ack: None,
            hint: "Could not locate SweepSpot desktop data folder; pass 'data_dir' or open SweepSpot first.".into(),
        });
    };

    let Some(presence) = live_reload::read_live_app(dir) else {
        return Ok(LiveReloadOutcome {
            app_running: false,
            live_reloaded: false,
            in_progress: false,
            timed_out: false,
            data_dir: Some(dir.to_path_buf()),
            ack: None,
            hint: format!(
                "SweepSpot desktop app is not currently running (no active instance in '{}'). Open SweepSpot and retry, or use sync_desktop_app_state(action='push') to save for next startup.",
                dir.display()
            ),
        });
    };

    let target_dir = if presence.data_dir.is_dir() { presence.data_dir.clone() } else { dir.to_path_buf() };
    let req = live_reload::enqueue_request(&target_dir, command, DEFAULT_REQUEST_TTL_MS)?;
    let wait_dur = Duration::from_millis(wait_ms);
    let ack = live_reload::wait_for_ack_with_options(&target_dir, &req.id, wait_dur, wait_ms > 0, wait_for_complete);

    match ack {
        Some(a) if a.status == LiveReloadAckStatus::Ok => Ok(LiveReloadOutcome {
            app_running: true,
            live_reloaded: true,
            in_progress: false,
            timed_out: false,
            data_dir: Some(target_dir),
            hint: a.message.clone(),
            ack: Some(a),
        }),
        Some(a) if a.status == LiveReloadAckStatus::Accepted => Ok(LiveReloadOutcome {
            app_running: true,
            live_reloaded: true,
            in_progress: true,
            timed_out: false,
            data_dir: Some(target_dir),
            hint: a.message.clone(),
            ack: Some(a),
        }),
        Some(a) => Ok(LiveReloadOutcome {
            app_running: true,
            live_reloaded: false,
            in_progress: false,
            timed_out: false,
            data_dir: Some(target_dir),
            hint: format!("Running SweepSpot app could not complete live reload: {}", a.message),
            ack: Some(a),
        }),
        None if wait_ms == 0 => Ok(LiveReloadOutcome {
            app_running: true,
            live_reloaded: false,
            in_progress: false,
            timed_out: false,
            data_dir: Some(target_dir),
            ack: None,
            hint: "Live-reload request queued for the running SweepSpot app (wait_ms=0).".into(),
        }),
        None => Ok(LiveReloadOutcome {
            app_running: true,
            live_reloaded: false,
            in_progress: false,
            timed_out: true,
            data_dir: Some(target_dir),
            ack: None,
            hint: "Timed out waiting for the running SweepSpot app to acknowledge live reload (it may be busy measuring or dragging).".into(),
        }),
    }
}

pub fn load_file_in_desktop(
    state: &mut ServerState,
    args: &Value,
    explicit_dir: Option<&str>,
) -> Result<Value, String> {
    let raw_path = req_str(args, "path")?;
    let abs_path = resolve_input_path(state, raw_path, explicit_dir)?;
    let kind = match LiveFileKind::parse_hint(opt_str(args, "file_kind").unwrap_or("auto"))? {
        Some(k) => k,
        None => live_reload::detect_file_kind(&abs_path)?,
    };
    let sync_mcp = opt_bool(args, "sync_mcp", true);
    let switch_tab = opt_bool(args, "switch_tab", true);
    let default_wait = if kind == LiveFileKind::Session { DEFAULT_SESSION_WAIT_MS } else { DEFAULT_WAIT_MS };
    let wait_ms = wait_ms_from_args_with_default(args, default_wait);
    let wait_for_complete = opt_bool(args, "wait_for_complete", true);
    let desktop_dir = resolve_desktop_data_dir(state, explicit_dir);

    let summary = validate_and_sync_mcp(state, &abs_path, kind, sync_mcp)?;
    let outcome = dispatch_live_reload_with_options(
        desktop_dir.as_deref(),
        LiveReloadCommand::LoadFile { path: abs_path.clone(), kind, switch_tab },
        wait_ms,
        wait_for_complete,
    )?;
    if kind == LiveFileKind::Layout && outcome.live_reloaded {
        state.desktop_layout_linked = true;
        state.desktop_data_dir = outcome.data_dir.clone();
        state.layout_modified_since_desktop_sync = false;
    }

    Ok(json!({
        "action": "load_file",
        "path": abs_path,
        "file_kind": kind.as_str(),
        "loaded_in_mcp": sync_mcp,
        "summary": summary,
        "data_dir": outcome.data_dir,
        "app_running": outcome.app_running,
        "live_reloaded": outcome.live_reloaded,
        "in_progress": outcome.in_progress,
        "timed_out": outcome.timed_out,
        "ack": outcome.ack,
        "hint": outcome.hint,
    }))
}

fn validate_and_sync_mcp(
    state: &mut ServerState,
    abs_path: &Path,
    kind: LiveFileKind,
    sync_mcp: bool,
) -> Result<Value, String> {
    match kind {
        LiveFileKind::Layout => {
            let layout =
                LayoutFile::load(abs_path).map_err(|e| format!("invalid room layout '{}': {e}", abs_path.display()))?;
            let summary = json!({
                "width_m": layout.room.width,
                "length_m": layout.room.length,
                "height_m": layout.room.height,
                "speakers": layout.speakers.len(),
                "objects": layout.objects.len(),
                "panels": layout.panels.len(),
                "crossover_hz": layout.crossover_hz,
            });
            if sync_mcp {
                state.layout = layout;
                state.layout_path = Some(abs_path.to_path_buf());
            }
            Ok(summary)
        }
        LiveFileKind::Session => {
            let sess =
                session_file::load(abs_path).map_err(|e| format!("invalid session '{}': {e}", abs_path.display()))?;
            let summary = json!({
                "position_count": sess.positions.len(),
                "take_count": sess.take_count(),
                "has_calibration": sess.calibration.is_some(),
                "has_geometry": sess.geometry.is_some(),
            });
            if sync_mcp {
                if state.calibration.is_none() {
                    state.calibration = sess.calibration.clone();
                }
                state.session = sess;
                state.session_path = Some(abs_path.to_path_buf());
            }
            Ok(summary)
        }
        LiveFileKind::Calibration => {
            let cal = Calibration::load(abs_path)
                .map_err(|e| format!("invalid calibration '{}': {e}", abs_path.display()))?;
            let summary = json!({
                "source_name": cal.source_name,
                "points": cal.points.len(),
                "sens_factor_db": cal.sens_factor_db,
                "summary": cal.summary(),
            });
            if sync_mcp {
                state.calibration = Some(cal.clone());
                state.calibration_path = Some(abs_path.to_path_buf());
                state.session.calibration = Some(cal);
            }
            Ok(summary)
        }
        LiveFileKind::HardwareProfile => {
            let hw = HardwareProfile::load(abs_path)?;
            let summary = json!({
                "name": hw.name,
                "dsp_target": hw.dsp_target,
                "speakers": hw.speakers.len(),
                "peq_band_limit": hw.peq_band_limit,
            });
            if sync_mcp {
                if state.calibration.is_none() {
                    if let Some(ref cp) = hw.routing.calibration_path {
                        if let Ok(cal) = Calibration::load(Path::new(cp)) {
                            state.calibration = Some(cal);
                            state.calibration_path = Some(PathBuf::from(cp));
                        }
                    }
                }
                state.hardware = Some(hw);
                state.hardware_path = Some(abs_path.to_path_buf());
            }
            Ok(summary)
        }
    }
}

pub fn maybe_live_reload_file(
    state: &ServerState,
    args: &Value,
    path: &Path,
    kind: LiveFileKind,
    default_switch_tab: bool,
) -> Result<Option<Value>, String> {
    if !opt_bool(args, "live_reload", false) {
        return Ok(None);
    }
    let abs = live_reload::canonical_clean_path(path);
    let dir = resolve_desktop_data_dir(state, opt_str(args, "data_dir"));
    let switch_tab = opt_bool(args, "switch_tab", default_switch_tab);
    let default_wait = if kind == LiveFileKind::Session { DEFAULT_SESSION_WAIT_MS } else { DEFAULT_WAIT_MS };
    let wait_ms = wait_ms_from_args_with_default(args, default_wait);
    let wait_for_complete = opt_bool(args, "wait_for_complete", true);
    let outcome = dispatch_live_reload_with_options(
        dir.as_deref(),
        LiveReloadCommand::LoadFile { path: abs, kind, switch_tab },
        wait_ms,
        wait_for_complete,
    )?;
    Ok(Some(outcome.to_json()))
}

pub fn maybe_live_reload_clear_calibration(state: &ServerState, args: &Value) -> Result<Option<Value>, String> {
    if !opt_bool(args, "live_reload", false) {
        return Ok(None);
    }
    let dir = resolve_desktop_data_dir(state, opt_str(args, "data_dir"));
    let switch_tab = opt_bool(args, "switch_tab", false);
    let wait_ms = wait_ms_from_args(args);
    let outcome = dispatch_live_reload(dir.as_deref(), LiveReloadCommand::ClearCalibration { switch_tab }, wait_ms)?;
    Ok(Some(outcome.to_json()))
}

pub fn attach_live_reload(mut response: Value, live: Option<Value>) -> Value {
    if let (Some(info), Some(obj)) = (live, response.as_object_mut()) {
        obj.insert("desktop_live_reload".into(), info);
    }
    response
}

/// If MCP is still holding its untouched default room and a live SweepSpot desktop window is
/// running with a saved `planner.json`, automatically pull that live room before editing or
/// inspecting so the user never has to manually say "pull my room first".
pub fn ensure_desktop_layout_handover(state: &mut ServerState, args: &Value) -> bool {
    if !opt_bool(args, "sync_desktop", true) || state.layout_path.is_some() || state.layout_modified_since_desktop_sync
    {
        return false;
    }
    let Some(dir) = resolve_desktop_data_dir(state, opt_str(args, "data_dir")) else {
        return false;
    };
    let Some(presence) = live_reload::read_live_app(&dir) else {
        return false;
    };
    let live_dir = if presence.data_dir.is_dir() { presence.data_dir } else { dir };
    let planner_path = live_dir.join("planner.json");
    if !planner_path.is_file() {
        state.desktop_layout_linked = true;
        state.desktop_data_dir = Some(live_dir);
        return false;
    }
    if let Ok(layout) = LayoutFile::load(&planner_path) {
        state.layout = layout;
        state.layout_path = Some(planner_path);
        state.desktop_layout_linked = true;
        state.desktop_data_dir = Some(live_dir);
        return true;
    }
    false
}

/// Push an edited MCP room layout back to the running SweepSpot desktop app when live sync is
/// linked (or explicitly requested via `live_reload=true`).
pub fn sync_modified_layout_to_desktop(state: &mut ServerState, args: &Value) -> Result<Option<Value>, String> {
    state.layout_modified_since_desktop_sync = true;
    let explicit_flag = args.get("live_reload").and_then(Value::as_bool);
    if explicit_flag == Some(false) {
        return Ok(None);
    }
    let explicit_dir = opt_str(args, "data_dir");
    let dir = resolve_desktop_data_dir(state, explicit_dir).or_else(|| state.desktop_data_dir.clone());
    let Some(dir) = dir else {
        return if explicit_flag == Some(true) {
            Ok(Some(
                dispatch_live_reload(
                    None,
                    LiveReloadCommand::ReloadDesktopState {
                        planner: true,
                        session: false,
                        calibration_path: None,
                        clear_calibration: false,
                        hardware_profile: false,
                        settings: None,
                        switch_tab: opt_bool(args, "switch_tab", false),
                    },
                    wait_ms_from_args(args),
                )?
                .to_json(),
            ))
        } else {
            Ok(None)
        };
    };

    let app_live = live_reload::read_live_app(&dir);
    let should_push = explicit_flag == Some(true) || (state.desktop_layout_linked && app_live.is_some());
    if !should_push {
        return Ok(None);
    }
    let target_dir = app_live.as_ref().filter(|p| p.data_dir.is_dir()).map_or(dir, |p| p.data_dir.clone());
    let written = write_planner_json(&target_dir, &state.layout)?;
    state.layout_path = Some(written);
    state.desktop_layout_linked = true;
    state.desktop_data_dir = Some(target_dir.clone());
    state.layout_modified_since_desktop_sync = false;

    let cmd = LiveReloadCommand::ReloadDesktopState {
        planner: true,
        session: false,
        calibration_path: None,
        clear_calibration: false,
        hardware_profile: false,
        settings: None,
        switch_tab: opt_bool(args, "switch_tab", explicit_flag == Some(true)),
    };
    let outcome = dispatch_live_reload(Some(&target_dir), cmd, wait_ms_from_args(args))?;
    Ok(Some(outcome.to_json()))
}

/// Show/focus the SweepSpot desktop app (launching it detached if closed) and navigate to a
/// workspace tab (default: Room Planner), optionally switching 2D/3D/Side view or map overlay
/// and synchronizing the active room layout.
pub fn show_desktop_app(state: &mut ServerState, args: &Value, explicit_dir: Option<&str>) -> Result<Value, String> {
    let position = args.get("position").and_then(|v| {
        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s.to_string())
        } else {
            v.as_u64().map(|n| n.to_string())
        }
    });
    let tab = match opt_str(args, "tab") {
        Some(t) => Some(AppTab::parse_str(t)?),
        None => Some(if position.is_some() { AppTab::Measure } else { AppTab::Planner }),
    };
    let room_view = opt_str(args, "room_view").map(PlannerViewMode::parse_str).transpose()?;
    let map_overlay = opt_str(args, "map_overlay").map(PlannerMapOverlay::parse_str).transpose()?;
    let focus_window = opt_bool(args, "focus_window", true);
    let launch_if_closed = opt_bool(args, "launch_if_closed", true);
    let sync_layout = opt_bool(args, "sync_layout", true);

    let desktop_dir = resolve_desktop_data_dir(state, explicit_dir)
        .or_else(|| explicit_dir.map(PathBuf::from))
        .or_else(|| directories::ProjectDirs::from("", "", "SweepSpot").map(|d| d.data_dir().to_path_buf()));

    let mut launched = false;
    let mut layout_sync = "none";
    let mut live_presence = desktop_dir.as_deref().and_then(live_reload::read_live_app);

    if live_presence.is_none() {
        let launch_blocked = std::env::var_os("SWEEPSPOT_NO_GUI_LAUNCH").is_some_and(|v| v == "1");
        if !launch_if_closed || launch_blocked {
            return Ok(json!({
                "action": "show_app",
                "app_running": false,
                "launched": false,
                "navigated": false,
                "data_dir": desktop_dir,
                "hint": "SweepSpot desktop app is not currently running (launch_if_closed=false)."
            }));
        }
        let exe = find_desktop_gui_executable()
            .ok_or("could not locate the 'sweepspot' GUI executable to launch automatically")?;
        if let Some(ref d) = desktop_dir {
            if sync_layout && state.layout_modified_since_desktop_sync {
                let written = write_planner_json(d, &state.layout)?;
                state.layout_path = Some(written);
                state.layout_modified_since_desktop_sync = false;
                layout_sync = "pushed_before_launch";
            }
        }
        let mut cmd = Command::new(&exe);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(ref d) = desktop_dir {
            if explicit_dir.is_some() || std::env::var_os("SWEEPSPOT_DATA_DIR").is_some() {
                cmd.env("SWEEPSPOT_DATA_DIR", d);
            }
        }
        if opt_bool(args, "demo", false) {
            cmd.arg("--demo=0");
        }
        cmd.spawn().map_err(|e| format!("failed to launch SweepSpot GUI '{}': {e}", exe.display()))?;
        launched = true;

        let launch_wait_ms = args.get("wait_ms").and_then(Value::as_u64).unwrap_or(6_000).min(MAX_WAIT_MS);
        let deadline = Instant::now() + Duration::from_millis(launch_wait_ms);
        while Instant::now() < deadline {
            if let Some(p) = desktop_dir.as_deref().and_then(live_reload::read_live_app) {
                live_presence = Some(p);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if live_presence.is_none() {
            return Ok(json!({
                "action": "show_app",
                "launched": true,
                "app_running": false,
                "navigated": false,
                "executable": exe,
                "data_dir": desktop_dir,
                "layout_sync": layout_sync,
                "hint": "Launched SweepSpot GUI; the window is still starting up. Call show_app again once it finishes opening."
            }));
        }
    }

    let presence = live_presence.unwrap();
    let live_dir = if presence.data_dir.is_dir() {
        presence.data_dir.clone()
    } else {
        desktop_dir.clone().unwrap_or_else(|| presence.data_dir.clone())
    };
    state.desktop_layout_linked = true;
    state.desktop_data_dir = Some(live_dir.clone());

    let wait_ms = wait_ms_from_args(args);
    if !launched && sync_layout {
        if state.layout_modified_since_desktop_sync || opt_bool(args, "push_layout", false) {
            let written = write_planner_json(&live_dir, &state.layout)?;
            state.layout_path = Some(written);
            state.layout_modified_since_desktop_sync = false;
            let _ = dispatch_live_reload(
                Some(&live_dir),
                LiveReloadCommand::ReloadDesktopState {
                    planner: true,
                    session: false,
                    calibration_path: None,
                    clear_calibration: false,
                    hardware_profile: false,
                    settings: None,
                    switch_tab: false,
                },
                wait_ms,
            )?;
            layout_sync = "pushed_live";
        } else if state.layout_path.is_none() {
            let planner_path = live_dir.join("planner.json");
            if planner_path.is_file() {
                if let Ok(layout) = LayoutFile::load(&planner_path) {
                    state.layout = layout;
                    state.layout_path = Some(planner_path);
                    layout_sync = "pulled_from_desktop";
                }
            }
        }
    }

    let nav = dispatch_live_reload(
        Some(&live_dir),
        LiveReloadCommand::Navigate { tab, focus_window, room_view, map_overlay, position: position.clone() },
        wait_ms,
    )?;

    Ok(json!({
        "action": "show_app",
        "launched": launched,
        "app_running": nav.app_running,
        "navigated": nav.live_reloaded,
        "timed_out": nav.timed_out,
        "tab": tab.map(AppTab::as_str),
        "position": position,
        "room_view": room_view.map(PlannerViewMode::as_str),
        "map_overlay": map_overlay.map(PlannerMapOverlay::as_str),
        "layout_sync": layout_sync,
        "data_dir": live_dir,
        "ack": nav.ack,
        "hint": nav.hint,
    }))
}

fn find_desktop_gui_executable() -> Option<PathBuf> {
    let gui_name = if cfg!(windows) { "sweepspot.exe" } else { "sweepspot" };
    if let Ok(cur) = std::env::current_exe() {
        let stem = cur.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        if stem == "sweepspot" {
            return Some(cur);
        }
        if let Some(parent) = cur.parent() {
            let sibling = parent.join(gui_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(gui_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}
