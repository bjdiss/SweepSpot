//! Bridge between Measure mode and the Room Planner: captures the active room revision on every
//! measurement, jumps straight to Standing Waves for any bass peak/null, and loads or diffs frozen
//! layouts saved inside a `.sphs` session.

use super::item_ops::show_toast;
use super::snapshots_compare::build_compare;
use super::snapshots_guard::{detect_room_state, CurrentRoomState};
use super::snapshots_store::SnapshotStore;
use super::*;
use sph_core::experiment::{layout_fingerprint, RoomRevisionRef};
use sph_core::planner::Layout;

/// Frozen room-revision snapshot captured when a measurement completes.
pub struct ActiveRevisionCapture {
    pub rev: RoomRevisionRef,
    pub layout_json: String,
}

/// Capture the currently open Room Planner layout and its relationship to saved snapshots.
pub fn capture_active_revision() -> Option<ActiveRevisionCapture> {
    ACTIVE.with(|slot| {
        let ctrl = slot.borrow().upgrade()?;
        let c = ctrl.borrow();
        if c.layout.speakers.is_empty() && c.layout.objects.is_empty() {
            return None;
        }
        let layout_json = serde_json::to_string(&c.layout).ok()?;
        let hash = layout_fingerprint(&layout_json);
        let summary = room_summary(c.layout.room);
        let (snapshot_id, snapshot_name, modified) = match SnapshotStore::default_store() {
            Some(store) => match detect_room_state(&c.layout, &c.snapshot_index, &store) {
                CurrentRoomState::MatchesSnapshot { id, name } => (Some(id), name, false),
                CurrentRoomState::ModifiedFromActive { id, name } => (Some(id), name, true),
                CurrentRoomState::UnsavedNew => (None, "Unsaved room".to_string(), false),
                CurrentRoomState::DefaultRoom => (None, "Default room".to_string(), false),
            },
            None => (None, "Unsaved room".to_string(), false),
        };
        Some(ActiveRevisionCapture {
            rev: RoomRevisionRef { snapshot_id, snapshot_name, modified, summary, layout_hash: Some(hash) },
            layout_json,
        })
    })
}

/// Save the live Room Planner layout as a named snapshot without switching away from Measure mode.
pub fn quick_save_snapshot_from_measure(ui: &AppWindow, raw_name: &str) -> Result<String, String> {
    let ctrl = ACTIVE.with(|slot| slot.borrow().upgrade()).ok_or_else(|| "Room Planner is not active.".to_string())?;
    let store = SnapshotStore::default_store().ok_or_else(|| "Storage folder is unavailable.".to_string())?;
    let (saved, score) = {
        let c = ctrl.borrow();
        let sc = (!c.layout.speakers.is_empty()).then_some(c.analysis.scores.overall as f32);
        (c.saved_state(), sc)
    };
    let res = {
        let mut c = ctrl.borrow_mut();
        store.save_new_opt(&mut c.snapshot_index, raw_name, &saved, score, false)
    };
    match res {
        Ok(meta) => {
            snapshots::push_list_and_compare(&ctrl, ui);
            show_toast(&ctrl, 1, format!("Saved room revision \"{}\".", meta.name));
            Ok(meta.name)
        }
        Err(e) => Err(e),
    }
}

/// Load a frozen `.sphs` room layout JSON into the Room Planner (undoable via Ctrl+Z).
pub fn load_revision_in_planner(ui: &AppWindow, layout_json: &str, label: &str) -> Result<(), String> {
    let mut layout: Layout =
        serde_json::from_str(layout_json).map_err(|e| format!("Could not read saved room layout ({e})."))?;
    sph_core::layout_file::sanitize_layout(&mut layout);
    let ctrl = ACTIVE.with(|slot| slot.borrow().upgrade()).ok_or_else(|| "Room Planner is not active.".to_string())?;
    finish_move(&ctrl);
    let patch = {
        let mut c = ctrl.borrow_mut();
        let opt_stopped = c.cancel_optimize();
        layout.bass_shelf_db = c.layout.bass_shelf_db;
        layout.rating_limits = c.layout.rating_limits;
        let prev = std::mem::replace(&mut c.layout, layout);
        c.push_undo_step(prev);
        c.selection.clear();
        c.banner_tip = None;
        c.run_analyze();
        let mut patch = prepare_full_patch(&mut c, true);
        if opt_stopped {
            patch.optimizing = Some(false);
        }
        patch
    };
    ui.set_app_mode(0);
    patch.apply(ui);
    request_heatmap(&ctrl, false, true);
    request_acoustics(&ctrl);
    schedule_save(&ctrl);
    show_toast(&ctrl, 1, format!("Loaded room from {label} (Ctrl+Z to undo)."));
    Ok(())
}

/// Pin a frozen `.sphs` room layout JSON as Reference A in the Room Planner for visual diffing.
pub fn compare_revision_in_planner(ui: &AppWindow, layout_json: &str, label: &str) -> Result<(), String> {
    let mut layout: Layout =
        serde_json::from_str(layout_json).map_err(|e| format!("Could not read saved room layout ({e})."))?;
    sph_core::layout_file::sanitize_layout(&mut layout);
    let ctrl = ACTIVE.with(|slot| slot.borrow().upgrade()).ok_or_else(|| "Room Planner is not active.".to_string())?;
    {
        let mut c = ctrl.borrow_mut();
        let mut saved = c.saved_state();
        saved.layout = layout;
        let shelf = c.layout.bass_shelf_db;
        let limits = c.layout.rating_limits;
        c.compare = Some(build_compare("__meas_rev__".into(), label.to_string(), saved, shelf, limits));
    }
    ui.set_app_mode(0);
    snapshots::push_list_and_compare(&ctrl, ui);
    show_toast(&ctrl, 0, format!("Comparing live Room Planner against {label}."));
    Ok(())
}

/// Switch to Room Planner and open the Standing Waves map tuned to `freq_hz`.
pub fn jump_to_standing_wave(ui: &AppWindow, freq_hz: f64) {
    let hz = if freq_hz.is_finite() { freq_hz.clamp(20.0, 200.0) } else { 60.0 };
    ui.set_app_mode(0);
    with_active(|ctrl| {
        let patch = {
            let mut c = ctrl.borrow_mut();
            c.map_mode = 2;
            c.map_freq = hz;
            c.stop_wave_animation();
            let mut p = UiPatch::empty();
            p.sync_map = Some((2, hz as f32));
            p.legend = Some(prepare_legend_patch(&c, None));
            p
        };
        patch.apply(ui);
        request_heatmap(&ctrl, false, true);
        schedule_save(&ctrl);
        show_toast(&ctrl, 0, format!("Standing waves at {hz:.0} Hz (from Measure)"));
    });
}
