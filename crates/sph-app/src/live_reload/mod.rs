//! Live-reload watcher for the SweepSpot desktop app.
//!
//! Advertises a lightweight heartbeat in `<data_dir>/.live-reload/app.json` and polls for
//! atomic live-reload and navigation requests written by `sweepspot --mcp` / `sweepspot-mcp`,
//! applying room layouts, measurement sessions, calibrations, hardware profiles, and tab
//! navigation directly inside the running Slint UI without restarting.

mod handlers;
pub(crate) use handlers::desktop_reload_rescore_flags;
mod nav;

use crate::app::Shared;
use crate::{planner_view, storage, AppWindow};
use slint::{ComponentHandle, Timer, TimerMode};
use sph_core::live_reload::{
    self, AppPresence, LiveFileKind, LiveReloadAck, LiveReloadCommand, LiveReloadRequest, PROTOCOL_VERSION,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const HEARTBEAT_EVERY_TICKS: u64 = 15;
const CLEANUP_EVERY_TICKS: u64 = 150;

pub struct LiveReloadHandle {
    _timer: Option<Timer>,
    data_dir: Option<PathBuf>,
    registry_dir: Option<PathBuf>,
    pid: u32,
}

impl Drop for LiveReloadHandle {
    fn drop(&mut self) {
        if let Some(ref dir) = self.data_dir {
            live_reload::remove_app_presence(dir, self.pid);
        }
        if let Some(ref reg) = self.registry_dir {
            live_reload::remove_app_presence(reg, self.pid);
        }
    }
}

pub fn setup(ui: &AppWindow, shared: Shared) -> LiveReloadHandle {
    let pid = std::process::id();
    let Some(data_dir) = storage::folder().map(Path::to_path_buf) else {
        return LiveReloadHandle { _timer: None, data_dir: None, registry_dir: None, pid };
    };
    let registry_dir = per_user_registry_dir(&data_dir);
    let started_unix_ms = live_reload::now_unix_ms();
    let demo_session = shared.lock().is_ok_and(|st| st.demo_session);

    publish_presence(&data_dir, registry_dir.as_deref(), pid, started_unix_ms, demo_session);
    live_reload::cleanup_stale_files(&data_dir, started_unix_ms);

    let timer = Timer::default();
    let weak = ui.as_weak();
    let dir_clone = data_dir.clone();
    let reg_clone = registry_dir.clone();
    let in_flight = Arc::new(AtomicBool::new(false));
    let mut tick: u64 = 0;

    timer.start(TimerMode::Repeated, POLL_INTERVAL, move || {
        let Some(ui) = weak.upgrade() else { return };
        tick = tick.wrapping_add(1);
        let now_ms = live_reload::now_unix_ms();

        if tick.is_multiple_of(HEARTBEAT_EVERY_TICKS) {
            let demo = shared.try_lock().is_ok_and(|st| st.demo_session);
            publish_presence(&dir_clone, reg_clone.as_deref(), pid, started_unix_ms, demo);
        }
        if tick.is_multiple_of(CLEANUP_EVERY_TICKS) {
            live_reload::cleanup_stale_files(&dir_clone, now_ms);
        }
        poll_next_request(&ui, &shared, &dir_clone, now_ms, &in_flight);
    });

    LiveReloadHandle { _timer: Some(timer), data_dir: Some(data_dir), registry_dir, pid }
}

/// Mirror presence into the OS per-user folder when running in portable mode (and not isolated
/// by `SWEEPSPOT_DATA_DIR`), so a standalone `sweepspot-mcp` binary still discovers this window.
fn per_user_registry_dir(data_dir: &Path) -> Option<PathBuf> {
    if std::env::var_os("SWEEPSPOT_DATA_DIR").is_some_and(|v| !v.is_empty()) {
        return None;
    }
    let per_user = directories::ProjectDirs::from("", "", "SweepSpot")?.data_dir().to_path_buf();
    let same = match (std::fs::canonicalize(&per_user), std::fs::canonicalize(data_dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => per_user == data_dir,
    };
    (!same).then_some(per_user)
}

fn publish_presence(data_dir: &Path, registry_dir: Option<&Path>, pid: u32, started_unix_ms: u64, demo_session: bool) {
    let presence = AppPresence {
        version: PROTOCOL_VERSION,
        pid,
        started_unix_ms,
        heartbeat_unix_ms: live_reload::now_unix_ms(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: data_dir.to_path_buf(),
        demo_session,
    };
    let _ = live_reload::write_app_presence(data_dir, &presence);
    if let Some(reg) = registry_dir {
        let _ = live_reload::write_app_presence(reg, &presence);
    }
}

fn measure_busy(shared: &Shared, measure_in_flight: &Arc<AtomicBool>) -> bool {
    measure_in_flight.load(Ordering::Acquire)
        || shared.try_lock().map_or(true, |st| st.busy || st.reanalysing || st.noise_playing || st.countdown.is_some())
}

fn is_command_blocked(cmd: &LiveReloadCommand, shared: &Shared, measure_in_flight: &Arc<AtomicBool>) -> bool {
    match cmd {
        LiveReloadCommand::LoadFile { kind: LiveFileKind::Layout, .. } => planner_view::is_live_reload_blocked(),
        LiveReloadCommand::LoadFile { kind: LiveFileKind::Session | LiveFileKind::Calibration, .. }
        | LiveReloadCommand::ClearCalibration { .. } => measure_busy(shared, measure_in_flight),
        LiveReloadCommand::LoadFile { kind: LiveFileKind::HardwareProfile, .. } => false,
        LiveReloadCommand::Navigate { position, .. } => position.is_some() && measure_busy(shared, measure_in_flight),
        LiveReloadCommand::ReloadDesktopState {
            planner,
            session,
            calibration_path,
            clear_calibration,
            settings,
            ..
        } => {
            (*planner && planner_view::is_live_reload_blocked())
                || ((*session || calibration_path.is_some() || *clear_calibration || settings.is_some())
                    && measure_busy(shared, measure_in_flight))
        }
        LiveReloadCommand::AppendTakeDelta { planner, .. } => {
            (*planner && planner_view::is_live_reload_blocked()) || measure_busy(shared, measure_in_flight)
        }
    }
}

fn poll_next_request(ui: &AppWindow, shared: &Shared, data_dir: &Path, now_ms: u64, in_flight: &Arc<AtomicBool>) {
    let pending = live_reload::list_pending_requests(data_dir);
    for (req_path, req) in pending {
        if req.is_expired(now_ms) {
            let _ = std::fs::remove_file(&req_path);
            let ack = LiveReloadAck::error(&req.id, "Live-reload request expired before SweepSpot became idle.");
            let _ = live_reload::write_ack(data_dir, &ack);
            continue;
        }
        if is_command_blocked(&req.command, shared, in_flight) {
            continue;
        }
        // Claim before executing so the request is never processed twice.
        if std::fs::remove_file(&req_path).is_err() {
            continue;
        }
        execute_request(ui, shared, data_dir, req, in_flight);
        return;
    }
}

fn execute_request(
    ui: &AppWindow,
    shared: &Shared,
    data_dir: &Path,
    req: LiveReloadRequest,
    in_flight: &Arc<AtomicBool>,
) {
    match req.command {
        LiveReloadCommand::LoadFile { path, kind, switch_tab } => match kind {
            LiveFileKind::Layout => {
                handlers::handle_layout_file(ui, shared, data_dir, &req.id, &path, switch_tab, true)
            }
            LiveFileKind::Session => {
                handlers::handle_session_file(ui, shared, data_dir, req.id, &path, switch_tab, in_flight)
            }
            LiveFileKind::Calibration => {
                handlers::handle_calibration_file(ui, shared, data_dir, &req.id, Some(path), switch_tab)
            }
            LiveFileKind::HardwareProfile => handlers::handle_hardware_file(ui, data_dir, &req.id, &path, switch_tab),
        },
        LiveReloadCommand::ClearCalibration { switch_tab } => {
            handlers::handle_calibration_file(ui, shared, data_dir, &req.id, None, switch_tab);
        }
        LiveReloadCommand::ReloadDesktopState {
            planner,
            session: reload_session,
            calibration_path,
            clear_calibration,
            hardware_profile,
            settings,
            switch_tab,
        } => {
            handlers::handle_reload_desktop_state(
                ui,
                shared,
                data_dir,
                req.id,
                handlers::DesktopReloadOpts {
                    planner,
                    session: reload_session,
                    calibration_path,
                    clear_calibration,
                    hardware_profile,
                    settings,
                    switch_tab,
                },
                in_flight,
            );
        }
        LiveReloadCommand::AppendTakeDelta { delta_path, planner, settings, switch_tab } => {
            handlers::handle_append_take_delta(
                ui,
                shared,
                data_dir,
                req.id,
                handlers::DeltaReloadOpts { delta_path, planner, settings, switch_tab },
                in_flight,
            );
        }
        LiveReloadCommand::Navigate { tab, focus_window, room_view, map_overlay, position } => {
            nav::handle_navigate(
                ui,
                shared,
                data_dir,
                &req.id,
                nav::NavigateOpts { tab, focus_window, room_view, map_overlay, position },
            );
        }
    }
}
