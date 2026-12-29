//! Live-reload watcher for the SweepSpot desktop app.
//!
//! Advertises a lightweight heartbeat in `<data_dir>/.live-reload/app.json` and polls for
//! atomic live-reload and navigation requests written by `sweepspot --mcp` / `sweepspot-mcp`,
//! applying room layouts, measurement sessions, calibrations, hardware profiles, and tab
//! navigation directly inside the running Slint UI without restarting.

mod handlers;
mod handlers_extra;
#[cfg(test)]
pub(crate) use handlers::desktop_reload_rescore_flags;
mod nav;
mod planner_ui;

#[derive(Clone)]
pub(super) struct PresenceCtx {
    pub(super) data_dir: PathBuf,
    pub(super) registry_dir: Option<PathBuf>,
    pub(super) pid: u32,
    pub(super) started_unix_ms: u64,
}

impl PresenceCtx {
    pub(super) fn publish(&self, ui: &AppWindow, shared: &Shared) {
        publish_ui_presence(ui, shared, &self.data_dir, self.registry_dir.as_deref(), self.pid, self.started_unix_ms);
    }

    pub(super) fn publish_with_state(&self, ui: &AppWindow, demo_session: bool, position_count: usize) {
        let active_tab = Some(nav::mode_name(ui.get_app_mode()).to_string());
        let room_view = Some(nav::room_view_name(ui.global::<crate::RoomView>().get_mode()).to_string());
        publish_presence(
            &self.data_dir,
            self.registry_dir.as_deref(),
            self.pid,
            self.started_unix_ms,
            demo_session,
            active_tab,
            room_view,
            Some(position_count),
        );
    }
}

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
    let init_tab = nav::mode_name(ui.get_app_mode()).to_string();
    let init_rv = nav::room_view_name(ui.global::<crate::RoomView>().get_mode()).to_string();
    let init_pos = shared.lock().ok().map(|st| st.positions.len());

    publish_presence(
        &data_dir,
        registry_dir.as_deref(),
        pid,
        started_unix_ms,
        demo_session,
        Some(init_tab),
        Some(init_rv),
        init_pos,
    );
    live_reload::cleanup_stale_files(&data_dir, started_unix_ms);

    let timer = Timer::default();
    let weak = ui.as_weak();
    let pctx = PresenceCtx { data_dir: data_dir.clone(), registry_dir: registry_dir.clone(), pid, started_unix_ms };
    let in_flight = Arc::new(AtomicBool::new(false));
    let mut tick: u64 = 0;

    timer.start(TimerMode::Repeated, POLL_INTERVAL, move || {
        let Some(ui) = weak.upgrade() else { return };
        tick = tick.wrapping_add(1);
        let now_ms = live_reload::now_unix_ms();

        if tick.is_multiple_of(HEARTBEAT_EVERY_TICKS) {
            pctx.publish(&ui, &shared);
        }
        if tick.is_multiple_of(CLEANUP_EVERY_TICKS) {
            live_reload::cleanup_stale_files(&pctx.data_dir, now_ms);
        }
        if poll_next_request(&ui, &shared, &pctx, now_ms, &in_flight) {
            pctx.publish(&ui, &shared);
        }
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

fn publish_ui_presence(
    ui: &AppWindow,
    shared: &Shared,
    data_dir: &Path,
    registry_dir: Option<&Path>,
    pid: u32,
    started_unix_ms: u64,
) {
    let Ok(st) = shared.try_lock() else { return };
    let (demo, pos_count) = (st.demo_session, Some(st.positions.len()));
    drop(st);
    let active_tab = Some(nav::mode_name(ui.get_app_mode()).to_string());
    let room_view = Some(nav::room_view_name(ui.global::<crate::RoomView>().get_mode()).to_string());
    publish_presence(data_dir, registry_dir, pid, started_unix_ms, demo, active_tab, room_view, pos_count);
}

#[allow(clippy::too_many_arguments)]
fn publish_presence(
    data_dir: &Path,
    registry_dir: Option<&Path>,
    pid: u32,
    started_unix_ms: u64,
    demo_session: bool,
    active_tab: Option<String>,
    room_view: Option<String>,
    position_count: Option<usize>,
) {
    let presence = AppPresence {
        version: PROTOCOL_VERSION,
        pid,
        started_unix_ms,
        heartbeat_unix_ms: live_reload::now_unix_ms(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: data_dir.to_path_buf(),
        demo_session,
        active_tab,
        room_view,
        position_count,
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
            snapshots,
            session,
            calibration_path,
            clear_calibration,
            settings,
            ..
        } => {
            ((*planner || *snapshots) && planner_view::is_live_reload_blocked())
                || ((*session || calibration_path.is_some() || *clear_calibration || settings.is_some())
                    && measure_busy(shared, measure_in_flight))
        }
        LiveReloadCommand::AppendTakeDelta { planner, .. } => {
            (*planner && planner_view::is_live_reload_blocked()) || measure_busy(shared, measure_in_flight)
        }
        LiveReloadCommand::ApplyEq { .. } => false,
        LiveReloadCommand::SyncDemoRoom { select_demo_devices, .. } => {
            *select_demo_devices && measure_busy(shared, measure_in_flight)
        }
        LiveReloadCommand::CaptureUiState { .. } | LiveReloadCommand::PlannerUi(_) => false,
    }
}

fn activity_label(cmd: &LiveReloadCommand) -> &'static str {
    match cmd {
        LiveReloadCommand::LoadFile { kind, .. } => match kind {
            LiveFileKind::Layout => "Loaded room layout",
            LiveFileKind::Session => "Loaded measurement session",
            LiveFileKind::Calibration => "Loaded mic calibration",
            LiveFileKind::HardwareProfile => "Loaded hardware profile",
        },
        LiveReloadCommand::ClearCalibration { .. } => "Cleared mic calibration",
        LiveReloadCommand::ReloadDesktopState { planner, snapshots, session, settings, .. } => {
            if *session {
                "Synced measurement session"
            } else if *planner {
                "Updated Room Planner"
            } else if *snapshots {
                "Updated snapshots"
            } else if settings.is_some() {
                "Updated Measure settings"
            } else {
                "Synced desktop state"
            }
        }
        LiveReloadCommand::AppendTakeDelta { .. } => "Appended live measurement",
        LiveReloadCommand::Navigate { soundlab_lab, .. } => {
            if soundlab_lab.is_some() {
                "Opened Sound Lab lesson"
            } else {
                "Navigated workspace"
            }
        }
        LiveReloadCommand::ApplyEq { .. } => "Applied solved EQ",
        LiveReloadCommand::SyncDemoRoom { .. } => "Synced demo room",
        LiveReloadCommand::CaptureUiState { include_screenshot, .. } => {
            if *include_screenshot {
                "Captured UI screenshot"
            } else {
                "Inspected live UI state"
            }
        }
        LiveReloadCommand::PlannerUi(_) => "Updated Room Planner view",
    }
}

fn poll_next_request(
    ui: &AppWindow,
    shared: &Shared,
    pctx: &PresenceCtx,
    now_ms: u64,
    in_flight: &Arc<AtomicBool>,
) -> bool {
    let data_dir = &pctx.data_dir;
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
        crate::mcp_view::record_live_activity(ui, activity_label(&req.command));
        execute_request(ui, shared, pctx, req, in_flight);
        return true;
    }
    false
}

fn execute_request(
    ui: &AppWindow,
    shared: &Shared,
    pctx: &PresenceCtx,
    req: LiveReloadRequest,
    in_flight: &Arc<AtomicBool>,
) {
    let data_dir = &pctx.data_dir;
    match req.command {
        LiveReloadCommand::LoadFile { path, kind, switch_tab } => match kind {
            LiveFileKind::Layout => {
                handlers::handle_layout_file(ui, shared, data_dir, &req.id, &path, switch_tab, true)
            }
            LiveFileKind::Session => {
                handlers::handle_session_file(ui, shared, pctx, req.id, &path, switch_tab, in_flight)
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
            snapshots,
            session: reload_session,
            session_is_demo,
            calibration_path,
            clear_calibration,
            hardware_profile,
            settings,
            switch_tab,
        } => {
            handlers::handle_reload_desktop_state(
                ui,
                shared,
                pctx,
                req.id,
                handlers::DesktopReloadOpts {
                    planner,
                    snapshots,
                    session: reload_session,
                    session_is_demo,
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
                pctx,
                req.id,
                handlers::DeltaReloadOpts { delta_path, planner, settings, switch_tab },
                in_flight,
            );
        }
        LiveReloadCommand::Navigate {
            tab,
            focus_window,
            room_view,
            map_overlay,
            map_freq_hz,
            position,
            compare_position,
            graph_tab,
            tune_source,
            soundlab_lab,
        } => {
            nav::handle_navigate(
                ui,
                shared,
                data_dir,
                &req.id,
                nav::NavigateOpts {
                    tab,
                    focus_window,
                    room_view,
                    map_overlay,
                    map_freq_hz,
                    position,
                    compare_position,
                    graph_tab,
                    tune_source,
                    soundlab_lab,
                },
            );
        }
        LiveReloadCommand::ApplyEq { eq_path, switch_tab } => {
            handlers_extra::handle_apply_eq(ui, data_dir, &req.id, &eq_path, switch_tab);
        }
        LiveReloadCommand::SyncDemoRoom { scene_path, select_demo_devices, demo_output_id, switch_tab } => {
            handlers_extra::handle_sync_demo_room(
                ui,
                shared,
                data_dir,
                &req.id,
                scene_path,
                select_demo_devices,
                demo_output_id,
                switch_tab,
            );
        }
        LiveReloadCommand::CaptureUiState {
            include_snapshot,
            include_screenshot,
            include_eq_transfer,
            output_path,
        } => {
            handlers_extra::handle_capture_ui_state(
                ui,
                shared,
                data_dir,
                &req.id,
                include_snapshot,
                include_screenshot,
                include_eq_transfer,
                output_path,
            );
        }
        LiveReloadCommand::PlannerUi(patch) => {
            planner_ui::handle_planner_ui(ui, data_dir, &req.id, patch);
        }
    }
}
