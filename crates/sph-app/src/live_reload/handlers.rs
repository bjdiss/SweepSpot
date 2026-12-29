//! Command handlers for live-reload file loading, desktop sync, and window navigation.

use super::nav::mode_name;
use super::PresenceCtx;
use crate::app::{self, Shared, INFO, OK};
use crate::{eq_view, mcp_view, planner_view, session, view, AppWindow};
use serde_json::{json, Value};
use slint::ComponentHandle;
use sph_core::live_reload::{self, DesktopSettingsPatch, LiveReloadAck};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub(super) struct DesktopReloadOpts {
    pub(super) planner: bool,
    pub(super) snapshots: bool,
    pub(super) session: bool,
    pub(super) session_is_demo: bool,
    pub(super) calibration_path: Option<PathBuf>,
    pub(super) clear_calibration: bool,
    pub(super) hardware_profile: bool,
    pub(super) settings: Option<DesktopSettingsPatch>,
    pub(super) switch_tab: bool,
}

pub(super) struct DeltaReloadOpts {
    pub(super) delta_path: PathBuf,
    pub(super) planner: bool,
    pub(super) settings: Option<DesktopSettingsPatch>,
    pub(super) switch_tab: bool,
}

fn switch_mode_if_requested(ui: &AppWindow, switch_tab: bool, target: i32) -> Option<String> {
    if !switch_tab {
        return None;
    }
    if ui.get_app_mode() != target {
        ui.set_app_mode(target);
        ui.invoke_app_mode_changed(target);
    }
    Some(mode_name(target).to_string())
}

fn sync_measure_after_layout_reload(ui: &AppWindow, shared: &Shared) {
    let layout = planner_view::current_layout();
    let synced_room = {
        let mut st = shared.lock().unwrap();
        let synced = if !st.is_demo() && (st.geometry.is_none() || st.positions.is_empty()) {
            st.geometry = Some(app::geometry_from_planner(&st, &layout));
            st.room.invalidate();
            view::push_room(ui, &st);
            true
        } else {
            false
        };
        eq_view::refresh_planner_source(ui, &st);
        synced
    };
    if synced_room {
        view::maybe_compute_room(ui, shared);
    }
}

pub(super) fn handle_layout_file(
    ui: &AppWindow,
    shared: &Shared,
    data_dir: &Path,
    request_id: &str,
    path: &Path,
    switch_tab: bool,
    persist: bool,
) {
    let switched = switch_mode_if_requested(ui, switch_tab, 0);
    let persist = persist && !same_path(path, &data_dir.join("planner.json"));
    let ack = match planner_view::reload_layout_from_path(ui, path, persist) {
        Ok(info) => {
            sync_measure_after_layout_reload(ui, shared);
            let name = path.file_name().map_or_else(|| "layout".into(), |n| n.to_string_lossy().into_owned());
            LiveReloadAck::ok(
                request_id,
                format!("Live-reloaded {name} into Room Planner ({}).", info.summary),
                vec!["layout".into()],
                switched,
                json!({
                    "path": path,
                    "width_m": info.width_m,
                    "length_m": info.length_m,
                    "height_m": info.height_m,
                    "speakers": info.speakers,
                    "objects": info.objects,
                    "panels": info.panels,
                    "changed": info.changed,
                }),
            )
        }
        Err(e) => LiveReloadAck::error(request_id, e),
    };
    let _ = live_reload::write_ack(data_dir, &ack);
}

pub(super) fn handle_session_file(
    ui: &AppWindow,
    shared: &Shared,
    pctx: &PresenceCtx,
    request_id: String,
    path: &Path,
    switch_tab: bool,
    in_flight: &Arc<AtomicBool>,
) {
    let data_dir = &pctx.data_dir;
    let file = match session::load(path) {
        Ok(f) => f,
        Err(e) => {
            let ack = LiveReloadAck::error(&request_id, format!("could not load session '{}': {e}", path.display()));
            let _ = live_reload::write_ack(data_dir, &ack);
            return;
        }
    };
    let switched = switch_mode_if_requested(ui, switch_tab, 1);
    let is_demo_autosave = session::autosave_path(true).is_some_and(|a| same_path(path, &a));
    let is_autosave = is_demo_autosave || session::autosave_path(false).is_some_and(|a| same_path(path, &a));
    let bind_path = (!is_autosave).then(|| path.to_path_buf());
    let file_name = path.file_name().map_or_else(|| "session".into(), |n| n.to_string_lossy().into_owned());
    let ack_dir = data_dir.to_path_buf();
    let display_path = path.to_path_buf();
    let take_count = file.take_count();
    let _ = live_reload::write_accepted_ack(
        data_dir,
        &LiveReloadAck::accepted(
            &request_id,
            format!("Accepted {file_name} ({take_count} takes); re-analysing in background."),
            vec!["session".into()],
            switched.clone(),
            json!({ "path": display_path, "take_count": take_count, "in_progress": true }),
        ),
    );
    let flag = in_flight.clone();
    flag.store(true, Ordering::Release);
    let weak = ui.as_weak();
    let pctx_cb = pctx.clone();

    app::install_session_with_callback(
        ui,
        shared,
        file,
        bind_path,
        app::SessionInstallKind::LiveReload { is_demo_autosave },
        Some(Box::new(move |res| {
            flag.store(false, Ordering::Release);
            let ack = match res {
                Ok((positions, takes)) => {
                    if let Some(ui) = weak.upgrade() {
                        pctx_cb.publish_with_state(&ui, is_demo_autosave, positions);
                    }
                    LiveReloadAck::ok(
                        request_id,
                        format!(
                            "Live-reloaded {file_name}: {positions} position{}, {takes} take{}.",
                            if positions == 1 { "" } else { "s" },
                            if takes == 1 { "" } else { "s" }
                        ),
                        vec!["session".into()],
                        switched,
                        json!({
                            "path": display_path,
                            "position_count": positions,
                            "take_count": takes,
                        }),
                    )
                }
                Err(e) => LiveReloadAck::error(request_id, e),
            };
            let _ = live_reload::write_ack(&ack_dir, &ack);
        })),
    );
}

pub(super) fn handle_calibration_file(
    ui: &AppWindow,
    shared: &Shared,
    data_dir: &Path,
    request_id: &str,
    path: Option<PathBuf>,
    switch_tab: bool,
) {
    let switched = switch_mode_if_requested(ui, switch_tab, 1);
    let display_path = path.clone();
    let ack = match app::live_reload_calibration(ui, shared, path, true) {
        Ok(Some(summary)) => LiveReloadAck::ok(
            request_id,
            format!("Live-reloaded microphone calibration: {summary}."),
            vec!["calibration".into()],
            switched,
            json!({ "path": display_path, "summary": summary }),
        ),
        Ok(None) => LiveReloadAck::ok(
            request_id,
            "Cleared microphone calibration.",
            vec!["calibration_cleared".into()],
            switched,
            json!({ "cleared": true }),
        ),
        Err(e) => LiveReloadAck::error(request_id, e),
    };
    let _ = live_reload::write_ack(data_dir, &ack);
}

pub(super) fn handle_hardware_file(ui: &AppWindow, data_dir: &Path, request_id: &str, path: &Path, switch_tab: bool) {
    let raw = match std::fs::read_to_string(path) {
        Ok(r) => r,
        Err(e) => {
            let ack =
                LiveReloadAck::error(request_id, format!("could not read hardware profile '{}': {e}", path.display()));
            let _ = live_reload::write_ack(data_dir, &ack);
            return;
        }
    };
    let parsed: Value = match serde_json::from_str::<Value>(raw.trim_start_matches('\u{FEFF}')) {
        Ok(v) if v.is_object() => v,
        Ok(_) => {
            let ack = LiveReloadAck::error(request_id, "hardware profile JSON must be an object");
            let _ = live_reload::write_ack(data_dir, &ack);
            return;
        }
        Err(e) => {
            let ack = LiveReloadAck::error(request_id, format!("invalid hardware profile JSON: {e}"));
            let _ = live_reload::write_ack(data_dir, &ack);
            return;
        }
    };

    let dest = data_dir.join("hardware-profile.json");
    if !same_path(path, &dest) {
        if let Err(e) = live_reload::atomic_write_json(&dest, &parsed) {
            let ack = LiveReloadAck::error(request_id, format!("could not save hardware-profile.json: {e}"));
            let _ = live_reload::write_ack(data_dir, &ack);
            return;
        }
    }
    let switched = switch_mode_if_requested(ui, switch_tab, 5);
    mcp_view::refresh_live(ui);
    app::set_status(ui, OK, "Hardware profile live-reloaded.");
    let name = parsed.get("name").and_then(Value::as_str).unwrap_or("hardware-profile.json");
    let ack = LiveReloadAck::ok(
        request_id,
        format!("Live-reloaded hardware profile ({name})."),
        vec!["hardware_profile".into()],
        switched,
        json!({ "path": dest, "name": name }),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

pub(super) fn handle_reload_desktop_state(
    ui: &AppWindow,
    shared: &Shared,
    pctx: &PresenceCtx,
    request_id: String,
    opts: DesktopReloadOpts,
    in_flight: &Arc<AtomicBool>,
) {
    let data_dir = &pctx.data_dir;
    let target_mode = if opts.session && !opts.planner {
        Some(1)
    } else if opts.planner && !opts.session {
        Some(0)
    } else if opts.planner && opts.session {
        let cur = ui.get_app_mode();
        Some(if cur == 0 || cur == 1 { cur } else { 1 })
    } else if opts.calibration_path.is_some() || opts.clear_calibration || opts.settings.is_some() {
        Some(1)
    } else if opts.hardware_profile {
        Some(5)
    } else {
        None
    };
    let switched = target_mode.and_then(|m| switch_mode_if_requested(ui, opts.switch_tab, m));

    let mut reloaded = Vec::new();
    let mut details = serde_json::Map::new();

    if opts.planner {
        let planner_path = data_dir.join("planner.json");
        match planner_view::reload_layout_from_path(ui, &planner_path, false) {
            Ok(info) => {
                sync_measure_after_layout_reload(ui, shared);
                reloaded.push("planner".to_string());
                details.insert(
                    "planner".into(),
                    json!({
                        "width_m": info.width_m,
                        "length_m": info.length_m,
                        "height_m": info.height_m,
                        "speakers": info.speakers,
                        "summary": info.summary,
                    }),
                );
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
                return;
            }
        }
    }

    let (cal_should_rescore, settings_should_rescore) =
        desktop_reload_rescore_flags(opts.settings.is_some(), opts.session);
    let mut deferred_rescore = false;

    if opts.clear_calibration {
        match app::live_reload_calibration(ui, shared, None, cal_should_rescore) {
            Ok(_) => {
                deferred_rescore = !opts.session && !cal_should_rescore;
                reloaded.push("calibration_cleared".to_string());
                details.insert("calibration".into(), json!({ "cleared": true }));
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
                return;
            }
        }
    } else if let Some(cal_path) = opts.calibration_path {
        match app::live_reload_calibration(ui, shared, Some(cal_path.clone()), cal_should_rescore) {
            Ok(summary) => {
                deferred_rescore = !opts.session && !cal_should_rescore;
                reloaded.push("calibration".to_string());
                details.insert("calibration".into(), json!({ "path": cal_path, "summary": summary }));
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
                return;
            }
        }
    }

    if let Some(patch) = opts.settings {
        match app::live_reload_settings(ui, shared, patch, settings_should_rescore) {
            Ok(out) => {
                if !opts.session && out.needs_rescore && !settings_should_rescore {
                    deferred_rescore = true;
                }
                if !out.applied.is_empty() {
                    reloaded.push("settings".to_string());
                    details.insert("settings".into(), json!({ "applied": out.applied }));
                }
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
                return;
            }
        }
    }

    if deferred_rescore {
        app::options_changed(ui, shared);
    }

    if opts.snapshots && !opts.planner {
        if let Err(e) = reload_desktop_snapshots(ui, &mut reloaded, &mut details) {
            let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
            return;
        }
    }

    if opts.hardware_profile {
        mcp_view::refresh_live(ui);
        reloaded.push("hardware_profile".to_string());
    }

    if opts.session {
        reload_desktop_session(
            ui,
            shared,
            pctx,
            request_id,
            opts.session_is_demo,
            reloaded,
            details,
            switched,
            in_flight,
        );
        return;
    }

    if reloaded.is_empty() {
        app::set_status(ui, INFO, "Live reload received (nothing to update).");
    }
    let ack = LiveReloadAck::ok(
        request_id,
        format!("Live-reloaded desktop state ({}).", reloaded.join(", ")),
        reloaded,
        switched,
        Value::Object(details),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

fn reload_desktop_snapshots(
    ui: &AppWindow,
    reloaded: &mut Vec<String>,
    details: &mut serde_json::Map<String, Value>,
) -> Result<(), String> {
    let count = planner_view::reload_snapshots_from_disk(ui)?;
    reloaded.push("snapshots".to_string());
    details.insert("snapshots".into(), json!({ "count": count }));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn reload_desktop_session(
    ui: &AppWindow,
    shared: &Shared,
    pctx: &PresenceCtx,
    request_id: String,
    session_is_demo: bool,
    mut reloaded: Vec<String>,
    mut details: serde_json::Map<String, Value>,
    switched: Option<String>,
    in_flight: &Arc<AtomicBool>,
) {
    let data_dir = &pctx.data_dir;
    let file_name = if session_is_demo { "autosave-demo.sphs" } else { "autosave.sphs" };
    let sess_path = data_dir.join(file_name);
    let file = match session::load(&sess_path) {
        Ok(f) => f,
        Err(e) => {
            let ack = LiveReloadAck::error(&request_id, format!("could not load '{}': {e}", sess_path.display()));
            let _ = live_reload::write_ack(data_dir, &ack);
            return;
        }
    };
    let take_count = file.take_count();
    let mut accepted_reloaded = reloaded.clone();
    accepted_reloaded.push("session".to_string());
    let mut accepted_details = details.clone();
    accepted_details.insert("session".into(), json!({ "take_count": take_count, "in_progress": true }));
    let _ = live_reload::write_accepted_ack(
        data_dir,
        &LiveReloadAck::accepted(
            &request_id,
            format!("Accepted {file_name} ({take_count} takes); re-analysing in background."),
            accepted_reloaded,
            switched.clone(),
            Value::Object(accepted_details),
        ),
    );
    let ack_dir = data_dir.to_path_buf();
    let flag = in_flight.clone();
    flag.store(true, Ordering::Release);
    let weak = ui.as_weak();
    let pctx_cb = pctx.clone();
    app::install_session_with_callback(
        ui,
        shared,
        file,
        None,
        app::SessionInstallKind::LiveReload { is_demo_autosave: session_is_demo },
        Some(Box::new(move |res| {
            flag.store(false, Ordering::Release);
            let ack = match res {
                Ok((positions, takes)) => {
                    if let Some(ui) = weak.upgrade() {
                        pctx_cb.publish_with_state(&ui, session_is_demo, positions);
                    }
                    reloaded.push("session".to_string());
                    details.insert(
                        "session".into(),
                        json!({
                            "position_count": positions,
                            "take_count": takes,
                            "demo_session": session_is_demo,
                        }),
                    );
                    LiveReloadAck::ok(
                        request_id,
                        format!("Live-reloaded desktop state ({}).", reloaded.join(", ")),
                        reloaded,
                        switched,
                        Value::Object(details),
                    )
                }
                Err(e) => LiveReloadAck::error(request_id, e),
            };
            let _ = live_reload::write_ack(&ack_dir, &ack);
        })),
    );
}

pub(super) fn handle_append_take_delta(
    ui: &AppWindow,
    shared: &Shared,
    pctx: &PresenceCtx,
    request_id: String,
    opts: DeltaReloadOpts,
    in_flight: &Arc<AtomicBool>,
) {
    let data_dir = &pctx.data_dir;
    let delta = match live_reload::read_take_delta_and_remove(&opts.delta_path) {
        Ok(d) => d,
        Err(e) => {
            let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
            return;
        }
    };

    let switched = switch_mode_if_requested(ui, opts.switch_tab, 1);
    let mut reloaded = Vec::new();
    let mut details = serde_json::Map::new();
    let mut force_rescore_all = false;

    if opts.planner {
        let planner_path = data_dir.join("planner.json");
        if let Ok(info) = planner_view::reload_layout_from_path(ui, &planner_path, false) {
            sync_measure_after_layout_reload(ui, shared);
            reloaded.push("planner".to_string());
            details.insert("planner".into(), json!({ "summary": info.summary }));
        }
    }

    if let Some(patch) = opts.settings {
        match app::live_reload_settings(ui, shared, patch, false) {
            Ok(out) => {
                force_rescore_all = out.needs_rescore;
                if !out.applied.is_empty() {
                    reloaded.push("settings".to_string());
                    details.insert("settings".into(), json!({ "applied": out.applied }));
                }
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(&request_id, e));
                return;
            }
        }
    }

    let pos_name = delta.position_name.clone();
    let mut accepted_reloaded = reloaded.clone();
    accepted_reloaded.push("session_delta".to_string());
    let mut accepted_details = details.clone();
    accepted_details.insert("session_delta".into(), json!({ "position_name": pos_name, "in_progress": true }));
    let _ = live_reload::write_accepted_ack(
        data_dir,
        &LiveReloadAck::accepted(
            &request_id,
            format!("Accepted live measurement '{pos_name}'; updating Measure workspace."),
            accepted_reloaded,
            switched.clone(),
            Value::Object(accepted_details),
        ),
    );

    let ack_dir = data_dir.to_path_buf();
    let flag = in_flight.clone();
    flag.store(true, Ordering::Release);
    let weak = ui.as_weak();
    let demo_now = shared.try_lock().is_ok_and(|st| st.demo_session);
    let pctx_cb = pctx.clone();
    app::live_reload_take_delta(
        ui,
        shared,
        delta,
        force_rescore_all,
        Box::new(move |res| {
            flag.store(false, Ordering::Release);
            let ack = match res {
                Ok((positions, takes, mode)) => {
                    if let Some(ui) = weak.upgrade() {
                        pctx_cb.publish_with_state(&ui, demo_now, positions);
                    }
                    reloaded.push("session_delta".to_string());
                    details.insert(
                        "session_delta".into(),
                        json!({
                            "mode": mode,
                            "position_name": pos_name,
                            "position_count": positions,
                            "take_count": takes,
                        }),
                    );
                    LiveReloadAck::ok(
                        request_id,
                        format!("Live-reloaded '{pos_name}' ({mode}: {positions} positions, {takes} takes)."),
                        reloaded,
                        switched,
                        Value::Object(details),
                    )
                }
                Err(e) => LiveReloadAck::error(request_id, e),
            };
            let _ = live_reload::write_ack(&ack_dir, &ack);
        }),
    );
}

/// Decide whether `live_reload_calibration` and `live_reload_settings` should immediately
/// trigger `options_changed` during a combined `handle_reload_desktop_state`.
pub(crate) fn desktop_reload_rescore_flags(has_settings: bool, has_session: bool) -> (bool, bool) {
    if has_session {
        (false, false)
    } else if has_settings {
        (false, true)
    } else {
        (true, false)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}
