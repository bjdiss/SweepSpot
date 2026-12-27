// Hide the console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

pub use sph_ui::*;

mod app;
mod bass_view;
mod build_info;
mod debug_snapshot;
mod eq_view;
mod file_dialog;
mod live_reload;
mod mcp_install;
mod mcp_view;
mod measure_sub;
mod model;
mod planner_view;
mod plot;
mod session;
mod settings;
mod setup_sheet;
mod soundlab;
mod storage;
mod view;

fn main() -> Result<(), slint::PlatformError> {
    if let Some(code) = maybe_run_mcp_cli() {
        std::process::exit(code);
    }
    if let Some(code) = debug_snapshot::maybe_run_cli() {
        std::process::exit(code);
    }
    // `--demo`: start with the simulated devices and run two measurements automatically.
    // `--demo=N` runs N measurements instead (0 = just select the demo devices).
    let demo_runs = std::env::args_os().find_map(|os| {
        let a = os.to_string_lossy();
        match a.as_ref() {
            "--demo" => Some(2),
            _ => a.strip_prefix("--demo=").and_then(|n| n.parse::<u32>().ok()),
        }
    });
    select_backend()?;
    let ui = AppWindow::new()?;
    plot::setup_probe(&ui);
    center_on_screen(&ui);
    setup_window_chrome(&ui);
    let _app = app::setup(&ui, demo_runs);
    let _planner = planner_view::setup(&ui, _app.rating_limits());
    let _bass = bass_view::setup(&ui, _app.shared());
    let _eq = eq_view::setup(&ui, _app.shared());
    let _soundlab = soundlab::setup(&ui);
    mcp_view::setup(&ui);
    setup_sheet::setup(&ui, _app.shared());
    let _live_reload = live_reload::setup(&ui, _app.shared());
    let start_mode = ui.get_app_mode();
    if start_mode == 2 || start_mode == 3 {
        eq_view::on_tune_mode_entered(&ui, start_mode, 0);
    } else if start_mode == 4 {
        soundlab::on_app_mode_changed(&ui, true, None);
    } else if start_mode == 5 {
        mcp_view::on_app_mode_changed(&ui, true, None);
    }
    build_info::setup(&ui);
    {
        let weak = ui.as_weak();
        let shared = _app.shared();
        ui.on_export_debug_snapshot(move || {
            if let Some(ui) = weak.upgrade() {
                debug_snapshot::export_live_dialog(&ui, &shared);
            }
        });
    }
    #[cfg(windows)]
    let _icons = window_icons::apply_when_shown(&ui);
    let res = ui.run();
    settings::flush_saves();
    res
}

/// Dispatch `sweepspot --mcp [...]` or `sweepspot mcp [...]` headlessly before GUI init.
fn maybe_run_mcp_cli() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    let first = args.next()?;
    if !matches!(first.as_str(), "--mcp" | "mcp") {
        return None;
    }
    let exit = sph_mcp::run_cli("sweepspot --mcp", args);
    Some(if exit == std::process::ExitCode::SUCCESS { 0 } else { 1 })
}

/// Prefer WGPU (needed for 3D and Side views), falling back cleanly to OpenGL or software
/// rendering when no WGPU adapter/driver is available so 2D Plan, Measure, Bass, EQ, and
/// Sound Lab still open with the built-in 3D fallback banner instead of crashing at startup.
fn select_backend() -> Result<(), slint::PlatformError> {
    if std::env::var_os("SLINT_BACKEND").is_some() {
        return Ok(());
    }
    if slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg-wgpu".into())
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
        .is_ok()
    {
        return Ok(());
    }
    for renderer in ["femtovg", "software"] {
        if slint::BackendSelector::new().backend_name("winit".into()).renderer_name(renderer.into()).select().is_ok() {
            return Ok(());
        }
    }
    slint::BackendSelector::new().select()
}

/// Gives the window the exe's own icon (assets/app.ico, embedded by build.rs) for the taskbar
/// and Alt+Tab. Slint sets the window icon from one bitmap that Windows scales down roughly;
/// the icon resource holds a hand-tuned image per size and Windows picks the one it needs.
#[cfg(windows)]
mod window_icons {
    use std::rc::Rc;
    use std::time::Duration;

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::{ComponentHandle, Timer, TimerMode};

    use crate::AppWindow;

    type Handle = isize;
    #[link(name = "user32")]
    extern "system" {
        fn LoadImageW(instance: Handle, name: *const u16, kind: u32, cx: i32, cy: i32, flags: u32) -> Handle;
        fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
        fn GetDpiForWindow(hwnd: Handle) -> u32;
        fn SendMessageW(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> isize;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }
    const IMAGE_ICON: u32 = 1;
    const LR_DEFAULTCOLOR: u32 = 0;
    const SM_CXICON: i32 = 11;
    const SM_CYICON: i32 = 12;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    /// `1 ICON "app.ico"` in build.rs.
    const ICON_ID: usize = 1;

    /// The native window only exists once the event loop runs, so this checks every few ms
    /// until it does (giving up after 3 s). Keep the returned timer alive.
    pub fn apply_when_shown(ui: &AppWindow) -> Rc<Timer> {
        let timer = Rc::new(Timer::default());
        let (ui, this) = (ui.as_weak(), Rc::downgrade(&timer));
        let mut tries = 0;
        timer.start(TimerMode::Repeated, Duration::from_millis(30), move || {
            tries += 1;
            if ui.upgrade().is_none_or(|ui| apply(&ui)) || tries >= 100 {
                if let Some(t) = this.upgrade() {
                    t.stop();
                }
            }
        });
        timer
    }

    /// False while the window does not exist yet.
    fn apply(ui: &AppWindow) -> bool {
        let handle = ui.window().window_handle();
        let Ok(handle) = handle.window_handle() else { return false };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else { return true };
        let hwnd = win32.hwnd.get();
        // SAFETY: plain Win32 calls on our own window and module. The icon is named by its
        // resource id passed as the name pointer (MAKEINTRESOURCE).
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let dpi = GetDpiForWindow(hwnd).max(96);
            const LR_SHARED: u32 = 0x8000;
            for (which, cx, cy) in [(ICON_BIG, SM_CXICON, SM_CYICON), (ICON_SMALL, SM_CXSMICON, SM_CYSMICON)] {
                let (w, h) = (GetSystemMetricsForDpi(cx, dpi), GetSystemMetricsForDpi(cy, dpi));
                let icon = LoadImageW(module, ICON_ID as *const u16, IMAGE_ICON, w, h, LR_DEFAULTCOLOR | LR_SHARED);
                if icon != 0 {
                    SendMessageW(hwnd, WM_SETICON, which, icon);
                }
            }
        }
        true
    }
}

/// Fit the window to the primary screen's work area and open it in the middle (Windows
/// otherwise puts it near the top-left corner). On a small or highly scaled screen (e.g. 1366×768
/// at 125 %, 1080p at 150–175 %) the preferred size would not fit: the window shrinks to the
/// work area, and is maximized if even the minimum size does not fit.
#[cfg(windows)]
fn center_on_screen(ui: &AppWindow) {
    use slint::ComponentHandle;

    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    #[derive(Copy, Clone)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, out: *mut Rect, win_ini: u32) -> i32;
        fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
        fn GetDpiForSystem() -> u32;
    }
    #[link(name = "shcore")]
    extern "system" {
        fn GetDpiForMonitor(hmonitor: isize, dpi_type: u32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
    }
    const SPI_GETWORKAREA: u32 = 0x0030;
    const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
    const MDT_EFFECTIVE_DPI: u32 = 0;
    // AppWindow's preferred and minimum size in app.slint, logical px.
    const PREFERRED: (f32, f32) = (1480.0, 800.0);
    const MINIMUM: (f32, f32) = (1024.0, 560.0);
    // Room left around the window for its shadow / resize border, logical px.
    const MARGIN: f32 = 16.0;

    let mut area = Rect::default();
    // SAFETY: plain Win32 queries writing into properly sized local structs.
    let (ok, dpi) = unsafe {
        let ok = SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area, 0) != 0;
        let hmon = MonitorFromPoint(Point { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut dpi_x = 0u32;
        let mut dpi_y = 0u32;
        let live_dpi =
            if hmon != 0 && GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0 && dpi_x > 0 {
                dpi_x
            } else {
                GetDpiForSystem()
            };
        (ok, live_dpi)
    };
    if !ok || area.right <= area.left || area.bottom <= area.top {
        return;
    }
    let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
    let (aw, ah) = (area.right - area.left, area.bottom - area.top);
    // The largest logical size up to the preferred one that fits the work area.
    let fit_w = (aw as f32 / scale - MARGIN).min(PREFERRED.0);
    let fit_h = (ah as f32 / scale - MARGIN).min(PREFERRED.1);
    if fit_w < MINIMUM.0 || fit_h < MINIMUM.1 {
        // Set bounded restore size & centered position before maximizing so unmaximizing fits cleanly.
        let rw = fit_w.max(320.0).min(MINIMUM.0);
        let rh = fit_h.max(240.0).min(MINIMUM.1);
        ui.window().set_size(slint::LogicalSize::new(rw, rh));
        let (w, h) = ((rw * scale).round() as i32, (rh * scale).round() as i32);
        let x = area.left + ((aw - w) / 2).max(0);
        let y = area.top + ((ah - h) / 2).max(0);
        ui.window().set_position(slint::PhysicalPosition::new(x, y));
        ui.window().set_maximized(true);
        return;
    }
    if fit_w < PREFERRED.0 || fit_h < PREFERRED.1 {
        ui.window().set_size(slint::LogicalSize::new(fit_w, fit_h));
    }
    let (w, h) = ((fit_w * scale).round() as i32, (fit_h * scale).round() as i32);
    let x = area.left + ((aw - w) / 2).max(0);
    let y = area.top + ((ah - h) / 2).max(0);
    ui.window().set_position(slint::PhysicalPosition::new(x, y));
}

#[cfg(not(windows))]
fn center_on_screen(_ui: &AppWindow) {}

/// Wire the custom title bar's minimize and maximize/restore actions through `Window`'s
/// synchronous Rust API.
///
/// Mutating `root.minimized` / `root.maximized` from `.slint` only schedules a deferred
/// `single_shot(0)` property sync; in Slint's winit backend, `about_to_wait()` runs before
/// that timer whenever an animation is active (such as a caption button's hover/press
/// transition) and calls `is_minimized_on_screen()` -> `window_state_event()`, overwriting
/// the pending state back to the OS's previous state. Calling `Window::set_minimized` /
/// `Window::set_maximized` from Rust flushes `update_window_properties()` synchronously.
fn setup_window_chrome(ui: &AppWindow) {
    use slint::ComponentHandle;

    let weak = ui.as_weak();
    ui.on_request_minimize(move || {
        let Some(ui) = weak.upgrade() else { return };
        let w = ui.window();
        // On Wayland winit's `is_minimized()` always returns `None`, leaving Slint's cached
        // flag stuck at `true` after the first minimize; resetting it first (a no-op on
        // Wayland) guarantees subsequent clicks still dispatch `set_minimized(true)`.
        if w.is_minimized() {
            w.set_minimized(false);
        }
        w.set_minimized(true);
    });

    let weak = ui.as_weak();
    ui.on_request_toggle_maximize(move || {
        let Some(ui) = weak.upgrade() else { return };
        let w = ui.window();
        if w.is_minimized() {
            w.set_minimized(false);
        }
        let currently_maximized = is_window_maximized(w);
        if w.is_maximized() != currently_maximized {
            w.set_maximized(currently_maximized);
        }
        w.set_maximized(!currently_maximized);
    });
}

#[cfg(windows)]
fn is_window_maximized(window: &slint::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "user32")]
    extern "system" {
        fn IsZoomed(hwnd: isize) -> i32;
    }

    let handle = window.window_handle();
    if let Ok(handle) = handle.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            // SAFETY: plain Win32 query on our own live window handle.
            return unsafe { IsZoomed(win32.hwnd.get()) != 0 };
        }
    }
    window.is_maximized()
}

#[cfg(not(windows))]
fn is_window_maximized(window: &slint::Window) -> bool {
    window.is_maximized()
}
