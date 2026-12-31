//! Live-reload handlers for live EQ transfer, cross-process demo room sync, and UI capture.

use super::nav::{graph_tab_name, mode_name, room_view_name};
use crate::app::{self, Shared};
use crate::{eq_view, view, AppWindow};
use serde_json::{json, Value};
use slint::ComponentHandle;
use sph_audio::demo::DemoSceneSnapshot;
use sph_core::live_reload::{self, EqLiveTransfer, LiveReloadAck};
use std::path::{Path, PathBuf};

fn switch_mode(ui: &AppWindow, switch_tab: bool, target: i32) -> Option<String> {
    if !switch_tab {
        return None;
    }
    if ui.get_app_mode() != target {
        ui.set_app_mode(target);
        ui.invoke_app_mode_changed(target);
    }
    Some(mode_name(target).to_string())
}

pub(super) fn handle_apply_eq(ui: &AppWindow, data_dir: &Path, request_id: &str, eq_path: &Path, switch_tab: bool) {
    let transfer: EqLiveTransfer = match live_reload::read_eq_transfer_and_remove(eq_path) {
        Ok(t) => t,
        Err(e) => {
            let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
            return;
        }
    };
    let switched = switch_mode(ui, switch_tab, 3);
    let ack = match eq_view::apply_live_eq(ui, transfer) {
        Ok(summary) => LiveReloadAck::ok(
            request_id,
            format!(
                "Live-applied {} EQ ({} active filters).",
                summary["mode"].as_str().unwrap_or("EQ"),
                summary["active_filter_count"].as_u64().unwrap_or(0)
            ),
            vec!["eq".into()],
            switched,
            summary,
        ),
        Err(e) => LiveReloadAck::error(request_id, e),
    };
    let _ = live_reload::write_ack(data_dir, &ack);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_sync_demo_room(
    ui: &AppWindow,
    shared: &Shared,
    data_dir: &Path,
    request_id: &str,
    scene_path: Option<PathBuf>,
    select_demo_devices: bool,
    demo_output_id: Option<String>,
    switch_tab: bool,
) {
    let mut scene_imported = false;
    if let Some(ref p) = scene_path {
        let snap: DemoSceneSnapshot = match live_reload::read_payload_and_remove(p) {
            Ok(s) => s,
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                return;
            }
        };
        sph_audio::demo::import_snapshot(snap);
        scene_imported = true;
    }

    let mut active_out: Option<String> = None;
    if select_demo_devices {
        match app::live_select_demo_devices(ui, shared, demo_output_id.as_deref()) {
            Ok(out_id) => active_out = Some(out_id),
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                return;
            }
        }
    } else if scene_imported {
        let refreshed = {
            let mut st = shared.lock().unwrap();
            if st.is_demo() {
                let out_id = st.output_id();
                st.geometry = Some(sph_audio::demo::geometry_for(&out_id));
                st.room.invalidate();
                view::push_room(ui, &st);
                active_out = Some(out_id);
                true
            } else {
                false
            }
        };
        if refreshed {
            view::maybe_compute_room(ui, shared);
        }
    }

    let switched = switch_mode(ui, switch_tab, 1);
    let geom = sph_audio::demo::geometry_for(active_out.as_deref().unwrap_or(sph_audio::DEMO_SURROUND_ID));
    let ack = LiveReloadAck::ok(
        request_id,
        if select_demo_devices {
            "Switched SweepSpot to simulated Demo Mode."
        } else {
            "Synced simulated demo room with MCP."
        },
        vec!["demo_room".into()],
        switched,
        json!({
            "scene_imported": scene_imported,
            "selected_demo_devices": select_demo_devices,
            "demo_output_id": active_out,
            "geometry": geom,
        }),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_capture_ui_state(
    ui: &AppWindow,
    shared: &Shared,
    data_dir: &Path,
    request_id: &str,
    include_snapshot: bool,
    include_screenshot: bool,
    include_eq_transfer: bool,
    output_path: Option<PathBuf>,
) {
    let active_tab = mode_name(ui.get_app_mode());
    let rv = room_view_name(ui.global::<crate::RoomView>().get_mode());
    let planner = ui.global::<crate::Planner>();
    let map_overlay = match planner.get_map_mode() {
        1 => "speaker_spot",
        2 => "standing_waves",
        3 => "clarity",
        4 => "off",
        _ => "best_seat",
    };
    let map_freq_hz = planner.get_map_freq();
    let learning = ui.global::<crate::Learning>();
    let soundlab_lab_id = learning.get_selected_lab();
    let soundlab_lab_title = learning.get_lab_title().to_string();
    let eq_studio = ui.global::<crate::EqStudio>();
    let eq_has_result = eq_studio.get_has_data();
    let eq_source_mode = if eq_studio.get_source_mode() == 1 { "measured" } else { "planner" };
    let win_size = ui.window().size();
    let scale = ui.window().scale_factor().max(0.5);

    let (demo_session, position_count, selected_position, compare_position, graph_tab) = match shared.try_lock() {
        Ok(st) => {
            let sel = st.selected.and_then(|i| st.positions.get(i).map(|p| json!({ "index": i, "name": p.name })));
            let cmp = st.compare.and_then(|i| st.positions.get(i).map(|p| json!({ "index": i, "name": p.name })));
            (st.demo_session, st.positions.len(), sel, cmp, graph_tab_name(st.settings.graph_tab))
        }
        Err(_) => (false, 0, None, None, graph_tab_name(ui.get_graph_tab())),
    };

    let mut details = serde_json::Map::new();
    details.insert(
        "ui_state".into(),
        json!({
            "active_tab": active_tab,
            "room_view": rv,
            "map_overlay": map_overlay,
            "map_freq_hz": (map_freq_hz * 10.0).round() / 10.0,
            "demo_session": demo_session,
            "position_count": position_count,
            "selected_position": selected_position,
            "compare_position": compare_position,
            "graph_tab": graph_tab,
            "eq_has_result": eq_has_result,
            "eq_source_mode": eq_source_mode,
            "soundlab_lab_id": soundlab_lab_id,
            "soundlab_lab_title": soundlab_lab_title,
            "window_logical_size": [(win_size.width as f32 / scale).round(), (win_size.height as f32 / scale).round()],
        }),
    );

    if include_snapshot {
        let snap = crate::debug_snapshot::capture_live(ui, shared, false);
        let dest =
            output_path.as_ref().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))).cloned();
        let path_res = match dest {
            Some(p) => live_reload::atomic_write_json(&p, &snap)
                .map(|()| p.clone())
                .map_err(|e| format!("failed to write snapshot '{}': {e}", p.display())),
            None => live_reload::write_payload_file(data_dir, "ui-snapshot", &snap),
        };
        match path_res {
            Ok(p) => {
                details.insert("snapshot_path".into(), json!(p));
            }
            Err(e) => {
                let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                return;
            }
        }
    }

    if include_eq_transfer {
        if let Some(transfer) = eq_view::export_live_eq() {
            match live_reload::write_payload_file(data_dir, "eq-export", &transfer) {
                Ok(p) => {
                    details.insert("eq_export_path".into(), json!(p));
                }
                Err(e) => {
                    let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
                    return;
                }
            }
        } else {
            details.insert("eq_export_path".into(), Value::Null);
        }
    }

    if include_screenshot {
        match capture_window_png(ui) {
            Ok((png, w, h)) => {
                let dest = output_path
                    .as_ref()
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
                    .cloned()
                    .unwrap_or_else(|| live_reload::channel_dir(data_dir).join(format!("ui-shot-{request_id}.png")));
                if let Some(parent) = dest.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(&dest, &png) {
                    Ok(()) => {
                        details.insert("screenshot_available".into(), json!(true));
                        details.insert("screenshot_path".into(), json!(dest));
                        details.insert("screenshot_width".into(), json!(w));
                        details.insert("screenshot_height".into(), json!(h));
                        details.insert("screenshot_bytes".into(), json!(png.len()));
                    }
                    Err(e) => {
                        details.insert("screenshot_available".into(), json!(false));
                        details.insert("screenshot_note".into(), json!(format!("could not save screenshot: {e}")));
                    }
                }
            }
            Err(note) => {
                details.insert("screenshot_available".into(), json!(false));
                details.insert("screenshot_note".into(), json!(note));
            }
        }
    }

    let ack = LiveReloadAck::ok(
        request_id,
        format!("Captured SweepSpot UI state ('{active_tab}')."),
        vec!["capture_ui".into()],
        None,
        Value::Object(details),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

#[cfg(windows)]
fn capture_window_png(ui: &AppWindow) -> Result<(Vec<u8>, u32, u32), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }
    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
        fn GetDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
        fn PrintWindow(hwnd: isize, hdc_blt: isize, flags: u32) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            bmi: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut c_void,
            h_section: isize,
            offset: u32,
        ) -> isize;
        fn SelectObject(hdc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
    }

    const PW_RENDERFULLCONTENT: u32 = 2;
    const DIB_RGB_COLORS: u32 = 0;

    let w = ui.window();
    let binding = w.window_handle();
    let handle = binding.window_handle().map_err(|e| format!("no window handle: {e}"))?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return Err("non-Win32 window handle".into());
    };
    let hwnd = win32.hwnd.get();

    // SAFETY: plain Win32 GDI calls on our own live window handle with balanced resource cleanup.
    unsafe {
        if IsIconic(hwnd) != 0 {
            return Err("window is minimized; call show_app first".into());
        }
        let mut rect = Rect::default();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("GetWindowRect failed".into());
        }
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        if width < 8 || height < 8 || width > 4096 || height > 4096 {
            return Err(format!("unsupported window dimensions {width}x{height}"));
        }
        let screen_dc = GetDC(hwnd);
        if screen_dc == 0 {
            return Err("GetDC failed".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc == 0 {
            ReleaseDC(hwnd, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let bmi = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: width as i32,
                bi_height: -(height as i32),
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            colors: [0],
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bmp == 0 || bits.is_null() {
            if bmp != 0 {
                DeleteObject(bmp);
            }
            DeleteDC(mem_dc);
            ReleaseDC(hwnd, screen_dc);
            return Err("CreateDIBSection failed".into());
        }
        let old = SelectObject(mem_dc, bmp);
        let ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT) != 0;
        let byte_len = (width as usize) * (height as usize) * 4;
        let mut rgba = Vec::with_capacity(byte_len);
        if ok {
            let src = std::slice::from_raw_parts(bits as *const u8, byte_len);
            for bgra in src.as_chunks::<4>().0 {
                rgba.push(bgra[2]);
                rgba.push(bgra[1]);
                rgba.push(bgra[0]);
                rgba.push(255);
            }
        }
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(hwnd, screen_dc);
        if !ok {
            return Err("PrintWindow failed".into());
        }
        let png = sph_mcp::image_blocks::encode_rgba_png(width, height, &rgba)?;
        Ok((png, width, height))
    }
}

#[cfg(not(windows))]
fn capture_window_png(_ui: &AppWindow) -> Result<(Vec<u8>, u32, u32), String> {
    Err("window screenshot capture is currently implemented on Windows".into())
}
