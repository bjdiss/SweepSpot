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
use std::fmt::Write as _;
use std::path::PathBuf;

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
    let (opts, version, cal) = {
        let mut st = shared.lock().unwrap();
        if st.busy {
            set_status(ui, WARN, "Wait for the current measurement to finish.");
            return;
        }
        if !restored && !st.positions.is_empty() {
            autosave(&st);
            session::archive_autosave(st.demo_session);
        }
        if !restored {
            st.demo_session = false;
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
        st.compare = None;
        st.room = RoomUi::default();
        st.session_path = path.clone();
        st.next_position = file.next_position.max(file.positions.len() as u32 + 1);
        st.geometry = file.geometry.clone();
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
                        st.selected = st
                            .ranking
                            .ranked
                            .as_ref()
                            .map(|r| r.leader)
                            .or_else(|| view::active_indices(&st).last().copied());
                        if view::active_count(&st) == 0 && !st.positions.is_empty() {
                            ui.set_stash_expanded(true);
                        }
                        view::push_all(&ui, &st);
                        push_speakers(&ui, &st);
                        let what = if restored { "Restored your last session" } else { "Session opened" };
                        set_status(&ui, OK, format!("{what}: {n} position{}.", if n == 1 { "" } else { "s" }));
                        if let Some(vis) = st.selected.and_then(|s| view::visible_index(&st, s)) {
                            ui.invoke_scroll_positions_to(vis as i32);
                        }
                    }
                    Err(_) => {
                        view::push_all(&ui, &st);
                        push_speakers(&ui, &st);
                        set_status(&ui, ERROR, "Failed to load session data.");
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

pub(super) fn new_session(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    if st.busy {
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
        if st.reanalysing {
            set_status(ui, WARN, "Wait for re-analysis to finish before saving.");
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
