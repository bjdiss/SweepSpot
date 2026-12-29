//! Window focus, tab switching, Room Planner view/overlay, and Measure position navigation for live reload.

use crate::app::{self, Shared};
use crate::AppWindow;
use serde_json::{json, Value};
use slint::ComponentHandle;
use sph_core::live_reload::{self, AppTab, LiveReloadAck, PlannerMapOverlay, PlannerViewMode};
use std::path::Path;

pub(super) struct NavigateOpts {
    pub(super) tab: Option<AppTab>,
    pub(super) focus_window: bool,
    pub(super) room_view: Option<PlannerViewMode>,
    pub(super) map_overlay: Option<PlannerMapOverlay>,
    pub(super) map_freq_hz: Option<f64>,
    pub(super) position: Option<String>,
    pub(super) compare_position: Option<String>,
    pub(super) graph_tab: Option<String>,
    pub(super) tune_source: Option<String>,
    pub(super) soundlab_lab: Option<String>,
}

pub(super) fn mode_name(mode: i32) -> &'static str {
    match mode {
        0 => "planner",
        1 => "measure",
        2 => "bass",
        3 => "eq",
        4 => "soundlab",
        5 => "mcp",
        _ => "planner",
    }
}

pub(super) fn room_view_name(mode: i32) -> &'static str {
    match mode {
        0 => "2d",
        1 => "3d",
        2 => "side",
        _ => "2d",
    }
}

pub(super) fn graph_tab_name(idx: i32) -> &'static str {
    match idx {
        1 => "system",
        2 => "time_frequency",
        3 => "room",
        _ => "response",
    }
}

fn parse_graph_tab(raw: &str) -> Result<i32, String> {
    match raw.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "response" | "fr" | "freq" | "0" => Ok(0),
        "system" | "bass" | "sub" | "1" => Ok(1),
        "time_frequency" | "waterfall" | "spectrogram" | "decay" | "group_delay" | "2" => Ok(2),
        "room" | "3" => Ok(3),
        other => Err(format!("unknown graph_tab '{other}' (expected response, system, time_frequency, room)")),
    }
}

pub(super) fn handle_navigate(ui: &AppWindow, shared: &Shared, data_dir: &Path, request_id: &str, opts: NavigateOpts) {
    if opts.focus_window {
        bring_window_to_front(ui);
    }

    let mut opened_lab: Option<(i32, &'static str)> = None;
    if let Some(ref q) = opts.soundlab_lab {
        let Some((id, title)) = crate::soundlab::resolve_lab_query(q) else {
            let _ = live_reload::write_ack(
                data_dir,
                &LiveReloadAck::error(request_id, format!("no Sound Lab lesson matching '{q}'")),
            );
            return;
        };
        ui.global::<crate::Learning>().invoke_open_lab(id);
        opened_lab = Some((id, title));
    }

    let effective_tab = opts.tab.or_else(|| {
        if opened_lab.is_some() {
            Some(AppTab::Soundlab)
        } else if opts.position.is_some() || opts.compare_position.is_some() || opts.graph_tab.is_some() {
            Some(AppTab::Measure)
        } else {
            None
        }
    });
    let switched = effective_tab.map(|t| {
        let mode = t.mode_index();
        if ui.get_app_mode() != mode {
            ui.set_app_mode(mode);
            ui.invoke_app_mode_changed(mode);
        }
        t.as_str().to_string()
    });
    if let Some(rv) = opts.room_view {
        let g = ui.global::<crate::RoomView>();
        let m = rv.mode_index();
        if g.get_mode() != m {
            g.set_mode(m);
            g.invoke_view_changed();
        }
    }
    if let Some(mo) = opts.map_overlay {
        let p = ui.global::<crate::Planner>();
        let m = mo.mode_index();
        p.set_map_mode(m);
        p.invoke_map_mode_changed(m);
    }
    let mut applied_freq_hz: Option<f64> = None;
    if let Some(hz) = opts.map_freq_hz.filter(|v| v.is_finite()) {
        let clamped = hz.clamp(20.0, 200.0);
        let p = ui.global::<crate::Planner>();
        p.set_map_freq(clamped as f32);
        p.invoke_map_freq_changed(clamped as f32);
        applied_freq_hz = Some(clamped);
    }

    let mut selected_position = None;
    if let Some(ref sel) = opts.position {
        if opts.tune_source.is_none() {
            match app::live_select_position(ui, shared, sel) {
                Ok((idx, name)) => {
                    selected_position = Some(json!({ "index": idx, "name": name }));
                }
                Err(e) => {
                    let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                    return;
                }
            }
        }
    }

    let mut compare_result = None;
    if let Some(ref cmp) = opts.compare_position {
        match app::live_set_compare(ui, shared, cmp) {
            Ok(Some((idx, name))) => compare_result = Some(json!({ "index": idx, "name": name })),
            Ok(None) => compare_result = Some(Value::Null),
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                return;
            }
        }
    }

    let mut applied_graph_tab = None;
    if let Some(ref gt) = opts.graph_tab {
        match parse_graph_tab(gt) {
            Ok(idx) => {
                app::live_set_graph_tab(ui, shared, idx);
                applied_graph_tab = Some(graph_tab_name(idx));
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                return;
            }
        }
    }

    let mut applied_tune_source = None;
    if let Some(ref src) = opts.tune_source {
        let mode = match src.trim().to_ascii_lowercase().as_str() {
            "planner" | "room" | "0" => 0,
            "measured" | "measure" | "1" => 1,
            other => {
                let _ = live_reload::write_ack(
                    data_dir,
                    &LiveReloadAck::error(
                        request_id,
                        format!("unknown tune_source '{other}' (expected planner, measured)"),
                    ),
                );
                return;
            }
        };
        match crate::eq_view::set_live_source(ui, mode, opts.position.as_deref()) {
            Ok((m, pos_id)) => {
                applied_tune_source = Some(json!({
                    "mode": if m == 1 { "measured" } else { "planner" },
                    "position_index": pos_id,
                }));
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                return;
            }
        }
    }

    ui.window().request_redraw();
    let active_tab = mode_name(ui.get_app_mode());
    let ack = LiveReloadAck::ok(
        request_id,
        format!("SweepSpot window ready on '{active_tab}'."),
        vec!["navigate".into()],
        switched,
        json!({
            "active_tab": active_tab,
            "focused": opts.focus_window,
            "room_view": opts.room_view.map(PlannerViewMode::as_str),
            "map_overlay": opts.map_overlay.map(PlannerMapOverlay::as_str),
            "map_freq_hz": applied_freq_hz,
            "selected_position": selected_position,
            "compare_position": compare_result,
            "graph_tab": applied_graph_tab,
            "tune_source": applied_tune_source,
            "soundlab_lab": opened_lab.map(|(id, title)| json!({ "id": id, "title": title })),
        }),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

pub(super) fn bring_window_to_front(ui: &AppWindow) {
    let w = ui.window();
    if w.is_minimized() {
        w.set_minimized(false);
    }
    let _ = w.show();
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "user32")]
        extern "system" {
            fn IsIconic(hwnd: isize) -> i32;
            fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
            fn SetForegroundWindow(hwnd: isize) -> i32;
            fn BringWindowToTop(hwnd: isize) -> i32;
        }
        const SW_SHOW: i32 = 5;
        const SW_RESTORE: i32 = 9;
        if let Ok(handle) = w.window_handle().window_handle() {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                let hwnd = win32.hwnd.get();
                // SAFETY: plain Win32 window activation calls on our own live window handle.
                unsafe {
                    let cmd = if w.is_minimized() || IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW };
                    ShowWindow(hwnd, cmd);
                    BringWindowToTop(hwnd);
                    SetForegroundWindow(hwnd);
                }
            }
        }
    }
}
