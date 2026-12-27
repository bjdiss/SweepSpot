//! Window focus, tab switching, Room Planner view/overlay, and Measure position navigation for live reload.

use crate::app::{self, Shared};
use crate::AppWindow;
use serde_json::json;
use slint::ComponentHandle;
use sph_core::live_reload::{self, AppTab, LiveReloadAck, PlannerMapOverlay, PlannerViewMode};
use std::path::Path;

pub(super) struct NavigateOpts {
    pub(super) tab: Option<AppTab>,
    pub(super) focus_window: bool,
    pub(super) room_view: Option<PlannerViewMode>,
    pub(super) map_overlay: Option<PlannerMapOverlay>,
    pub(super) position: Option<String>,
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

pub(super) fn handle_navigate(ui: &AppWindow, shared: &Shared, data_dir: &Path, request_id: &str, opts: NavigateOpts) {
    if opts.focus_window {
        bring_window_to_front(ui);
    }
    let effective_tab = opts.tab.or_else(|| opts.position.as_ref().map(|_| AppTab::Measure));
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

    let mut selected_position = None;
    if let Some(ref sel) = opts.position {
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
            "selected_position": selected_position,
        }),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

fn bring_window_to_front(ui: &AppWindow) {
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
        if let Ok(handle) = w.window_handle() {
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
