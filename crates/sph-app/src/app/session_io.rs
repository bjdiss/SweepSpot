//! Session persistence, autosave restoration, open/save dialogs, and new-session reset.

use super::{
    maybe_sync_planner_geometry, options_changed, push_calibration, push_speakers, relink, resume_media, set_status,
    RoomUi, Shared, State, StereoTuneMode, ERROR, INFO, OK, WARN,
};
use crate::model::{evaluate, Position, Ranking};
use crate::session::{self, PositionData, Provenance, SessionFile};
use crate::view;
use crate::AppWindow;
use slint::ComponentHandle;
use sph_core::calibration::Calibration;
use std::fmt::Write as _;
use std::path::PathBuf;

pub(crate) type SessionLoadDone = Box<dyn FnOnce(Result<(usize, usize), String>) + Send + 'static>;

/// How a newly installed session should affect backup archiving, `demo_session`, and status text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionInstallKind {
    Open,
    RestoreAutosave,
    LiveReload { is_demo_autosave: bool },
}

/// Which position to select once a loaded session finishes evaluating.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SessionSelectTarget {
    /// Select the most recently recorded active position (ideal for iterative / MCP workflows).
    Latest,
    /// Select a specific 0-based position index if valid and active, falling back to `Latest`.
    Index(usize),
}

pub(crate) fn select_loaded_position(positions: &[Position], select: SessionSelectTarget) -> Option<usize> {
    let latest_active = positions.iter().rposition(|p| !p.hidden);
    match select {
        SessionSelectTarget::Index(idx) if idx < positions.len() && !positions[idx].hidden => Some(idx),
        _ => latest_active,
    }
}

/// Scroll the Positions list to `st.selected` both immediately and after one Slint layout tick,
/// so newly appended rows and freshly opened Measure tabs always scroll into view cleanly.
pub(crate) fn scroll_to_selected(ui: &AppWindow, st: &State) {
    let Some(vis) = st.selected.and_then(|s| view::visible_index(st, s)) else { return };
    let vis_i32 = vis as i32;
    ui.invoke_scroll_positions_to(vis_i32);
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(35), move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_scroll_positions_to(vis_i32);
        }
    });
}

pub(super) fn autosave(st: &State) {
    let Some(path) = session::autosave_path(st.demo_session) else { return };
    if st.positions.is_empty() {
        let _ = std::fs::remove_file(&path);
        if let Some(p) = &st.session_path {
            let _ = session::save(p, &st.session_file());
        }
        return;
    }
    let _ = session::save(&path, &st.session_file());
    if let Some(p) = &st.session_path {
        let _ = session::save(p, &st.session_file());
    }
}

/// Load the last session at start-up.
pub(super) fn restore_autosave(ui: &AppWindow, shared: &Shared) {
    let Some(path) = session::autosave_path(false).filter(|p| p.exists()) else { return };
    match session::load(&path) {
        Ok(file) if !file.positions.is_empty() => install_session(ui, shared, file, None, true),
        Ok(_) => {}
        Err(e) => set_status(ui, WARN, format!("Could not restore the last session: {e}")),
    }
}

/// Replace the current positions with a loaded session (reports are rebuilt on a worker).
pub(super) fn install_session(
    ui: &AppWindow,
    shared: &Shared,
    file: SessionFile,
    path: Option<PathBuf>,
    restored: bool,
) {
    install_session_with_callback(
        ui,
        shared,
        file,
        path,
        if restored { SessionInstallKind::RestoreAutosave } else { SessionInstallKind::Open },
        None,
    );
}

/// Replace the current positions with a loaded session and invoke `on_done` on the UI thread once
/// evaluation and view updates finish, selecting the latest active position.
pub(crate) fn install_session_with_callback(
    ui: &AppWindow,
    shared: &Shared,
    file: SessionFile,
    path: Option<PathBuf>,
    kind: SessionInstallKind,
    on_done: Option<SessionLoadDone>,
) {
    install_session_selecting(ui, shared, file, path, kind, SessionSelectTarget::Latest, on_done);
}

/// Replace the current positions with a loaded session, selecting `select` once evaluation finishes.
pub(crate) fn install_session_selecting(
    ui: &AppWindow,
    shared: &Shared,
    file: SessionFile,
    path: Option<PathBuf>,
    kind: SessionInstallKind,
    select: SessionSelectTarget,
    on_done: Option<SessionLoadDone>,
) {
    let take_count = file.take_count();
    let (opts, version, cal) = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.countdown.is_some() {
            let msg = if st.countdown.is_some() {
                "Cancel the countdown first (Space/Esc)."
            } else {
                "Wait for the current measurement to finish."
            };
            set_status(ui, WARN, msg);
            if let Some(cb) = on_done {
                cb(Err("SweepSpot is busy with another measurement or re-analysis.".into()));
            }
            return;
        }
        match kind {
            SessionInstallKind::Open => {
                if !st.positions.is_empty() {
                    autosave(&st);
                    session::archive_autosave(st.demo_session);
                }
                st.demo_session = false;
            }
            SessionInstallKind::RestoreAutosave => {}
            SessionInstallKind::LiveReload { is_demo_autosave } => {
                st.demo_session = is_demo_autosave;
            }
        }
        resume_media(&mut st);
        st.busy = true;
        st.reanalysing = true;
        st.version += 1;
        ui.set_busy(true);
        ui.set_reanalysing(true);
        st.positions.clear();
        st.deleted_undo = None;
        super::ui_extras::dismiss_measure_toast(ui);
        st.sequence = None;
        st.pending_mains = None;
        st.mains_baseline = None;
        st.moved.clear();
        st.pending_note.clear();
        ui.set_pending_note("".into());
        st.focus = None;
        ui.set_focus_index(0);
        st.autosave_due = None;
        st.stereo_tune = StereoTuneMode::Both;
        st.countdown = None;
        ui.set_countdown_remaining(0);
        st.selected = None;
        st.clear_multi_select();
        st.selection_anchor = None;
        st.compare = None;
        st.room = RoomUi::default();
        st.session_path = path.clone();
        st.next_position = file.next_position.max(file.positions.len() as u32 + 1);
        st.geometry = file.geometry.clone();
        st.room_revisions = file.room_revisions.clone();
        maybe_sync_planner_geometry(&mut st);
        if let Some(c) = &file.calibration {
            if st.calibration.as_ref().map(|x| x.fingerprint()) != Some(c.fingerprint()) {
                st.calibration = Some(c.clone());
                push_calibration(ui, &st);
            }
        }
        (st.options(), st.version, st.calibration.clone())
    };
    set_status(ui, INFO, format!("Opening the session ({} takes)…", file.take_count()));
    let weak = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut positions: Vec<Position> = file
                .positions
                .into_iter()
                .filter_map(|d: PositionData| Position::from_data(d, cal.as_ref(), &opts))
                .collect();
            relink(&mut positions, cal.as_ref(), &opts);
            let ranking = evaluate(&mut positions, cal.as_ref(), &opts, version);
            (positions, ranking)
        }));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let again = {
                let mut st = shared.lock().unwrap();
                st.busy = false;
                st.reanalysing = false;
                ui.set_busy(false);
                ui.set_reanalysing(false);
                match loaded {
                    Ok((positions, ranking)) => {
                        let n = positions.len();
                        st.positions = positions;
                        st.ranking = ranking;
                        st.selected = select_loaded_position(&st.positions, select);
                        st.clear_multi_select();
                        st.selection_anchor = st.selected;
                        if view::active_count(&st) == 0 && !st.positions.is_empty() {
                            ui.set_stash_expanded(true);
                        }
                        ui.global::<crate::MeasureUi>().set_results_tab(0);
                        view::push_all(&ui, &st);
                        push_speakers(&ui, &st);
                        crate::eq_view::refresh_with_state(&ui, &st);
                        let what = match kind {
                            SessionInstallKind::Open => "Session opened",
                            SessionInstallKind::RestoreAutosave => "Restored your last session",
                            SessionInstallKind::LiveReload { .. } => "Live-reloaded session",
                        };
                        set_status(&ui, OK, format!("{what}: {n} position{}.", if n == 1 { "" } else { "s" }));
                        scroll_to_selected(&ui, &st);
                        if let Some(cb) = on_done {
                            cb(Ok((n, take_count)));
                        }
                    }
                    Err(_) => {
                        view::push_all(&ui, &st);
                        push_speakers(&ui, &st);
                        set_status(&ui, ERROR, "Failed to load session data.");
                        if let Some(cb) = on_done {
                            cb(Err("Failed to load session data.".into()));
                        }
                    }
                }
                std::mem::take(&mut st.reanalyse_again)
            };
            if again {
                options_changed(&ui, &shared);
            } else {
                view::maybe_compute_room(&ui, &shared);
            }
        });
    });
}

/// Live-reload (or clear) the active microphone calibration file and optionally re-analyse
/// existing positions. Pass `run_rescore = false` when settings or a session reload follows.
pub(crate) fn live_reload_calibration(
    ui: &AppWindow,
    shared: &Shared,
    path: Option<PathBuf>,
    run_rescore: bool,
) -> Result<Option<String>, String> {
    let mut st = shared.lock().unwrap();
    if st.busy || st.reanalysing {
        return Err("SweepSpot is busy with a measurement or re-analysis.".into());
    }
    let summary = match path {
        Some(p) => {
            let cal =
                Calibration::load(&p).map_err(|e| format!("could not load calibration '{}': {e}", p.display()))?;
            let summary = cal.summary();
            let spl = if cal.sens_factor_db.is_some() { " The meter now shows dB SPL." } else { "" };
            let n = st.positions.len();
            let rescored = if n > 0 {
                format!(" All {n} position{} re-analysed with it.", if n == 1 { "" } else { "s" })
            } else {
                String::new()
            };
            set_status(ui, OK, format!("Calibration live-reloaded: {summary}.{spl}{rescored}"));
            st.calibration = Some(cal);
            st.settings.calibration_path = Some(p);
            st.settings.save();
            push_calibration(ui, &st);
            Some(summary)
        }
        None => {
            st.calibration = None;
            st.settings.calibration_path = None;
            st.settings.save();
            push_calibration(ui, &st);
            set_status(ui, INFO, "Calibration cleared via live reload.");
            None
        }
    };
    drop(st);
    if run_rescore {
        options_changed(ui, shared);
    }
    Ok(summary)
}

pub(super) fn new_session(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    if !super::can_mutate_positions(&st) {
        if st.countdown.is_some() {
            set_status(ui, WARN, "Cancel the countdown first (Space/Esc).");
        }
        return;
    }
    if !st.positions.is_empty() {
        autosave(&st);
        session::archive_autosave(st.demo_session);
    }
    st.positions.clear();
    st.deleted_undo = None;
    super::ui_extras::dismiss_measure_toast(ui);
    st.version = st.version.wrapping_add(1);
    st.ranking = Ranking::default();
    st.selected = None;
    st.clear_multi_select();
    st.selection_anchor = None;
    st.compare = None;
    st.pending_note.clear();
    ui.set_pending_note("".into());
    st.focus = None;
    st.sequence = None;
    st.pending_mains = None;
    st.mains_baseline = None;
    st.moved.clear();
    st.stereo_tune = StereoTuneMode::Both;
    st.countdown = None;
    ui.set_countdown_remaining(0);
    st.next_position = 1;
    st.session_path = None;
    st.room_revisions.clear();
    st.pos_filter_query.clear();
    st.pos_filter_revision.clear();
    st.pos_filter_tag.clear();
    st.room = RoomUi::default();
    st.autosave_due = None;
    resume_media(&mut st);
    if st.is_demo() {
        sph_audio::demo::reset(0xD3E0_0000 + Provenance::now() % 1000);
        st.geometry = None;
    }
    ui.set_focus_index(0);
    view::push_all(ui, &st);
    push_speakers(ui, &st);
    set_status(ui, INFO, "New session. (The previous one was kept as a backup.)");
}

pub(super) fn open_session(ui: &AppWindow, shared: &Shared) {
    {
        let st = shared.lock().unwrap();
        if !super::can_mutate_positions(&st) {
            if st.countdown.is_some() {
                set_status(ui, WARN, "Cancel the countdown first (Space/Esc).");
            }
            return;
        }
    }
    let shared = shared.clone();
    crate::file_dialog::pick_file(
        ui,
        |d| {
            d.set_title("Open a session")
                .add_filter("SweepSpot session", &[session::EXTENSION])
                .add_filter("All files", &["*"])
        },
        move |ui, path| match session::load(&path) {
            Ok(file) => install_session(&ui, &shared, file, Some(path), false),
            Err(e) => set_status(&ui, ERROR, format!("Could not open that session: {e}")),
        },
    );
}

pub(super) fn save_session_as(ui: &AppWindow, shared: &Shared) {
    {
        let st = shared.lock().unwrap();
        if st.reanalysing || st.countdown.is_some() {
            let msg = if st.countdown.is_some() {
                "Cancel the countdown first (Space/Esc)."
            } else {
                "Wait for re-analysis to finish before saving."
            };
            set_status(ui, WARN, msg);
            return;
        }
        if st.positions.is_empty() {
            set_status(ui, INFO, "Nothing to save yet.");
            return;
        }
    }
    let shared = shared.clone();
    crate::file_dialog::save_file(
        ui,
        |d| {
            d.set_title("Save the session")
                .set_file_name(format!("speaker-positions.{}", session::EXTENSION))
                .add_filter("SweepSpot session", &[session::EXTENSION])
        },
        move |ui, path| {
            let path = crate::file_dialog::ensure_extension(path, session::EXTENSION);
            let file = {
                let st = shared.lock().unwrap();
                if st.reanalysing {
                    set_status(&ui, WARN, "Wait for re-analysis to finish before saving.");
                    return;
                }
                if st.positions.is_empty() {
                    set_status(&ui, INFO, "Nothing to save yet.");
                    return;
                }
                st.session_file()
            };
            match session::save(&path, &file) {
                Ok(()) => {
                    let mut st = shared.lock().unwrap();
                    st.session_path = Some(path.clone());
                    view::push_session_label(&ui, &st);
                    let mut msg = format!("Saved {}.", path.display());
                    let _ = write!(msg, " Further changes are saved to it automatically.");
                    set_status(&ui, OK, msg);
                }
                Err(e) => set_status(&ui, ERROR, format!("Could not save: {e}")),
            }
        },
    );
}
