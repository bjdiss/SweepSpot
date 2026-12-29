//! Pure unsaved-room detection, autosave naming, and confirmation copy for snapshot switching.

use super::confirm;
use super::distance_locks::{locks_of, remember_locks};
use super::distance_ops::show_locks;
use super::item_ops::{show_toast, show_undo_toast};
use super::snapshots_store::{SnapshotIndex, SnapshotStore, MAX_NAME_LEN};
use super::{commit_edit, finish_move, room_summary, Controller, SavedPlanner};
use crate::{AppWindow, Planner};
use slint::ComponentHandle;
use sph_core::planner::Layout;
use std::cell::RefCell;
use std::rc::Rc;

/// Relationship between the currently open working room and saved snapshots on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CurrentRoomState {
    /// Current room is identical to the untouched default room.
    DefaultRoom,
    /// Current room matches an existing saved snapshot (ignoring global prefs).
    MatchesSnapshot { id: String, name: String },
    /// Current room has unsaved edits since the active snapshot was saved or loaded.
    ModifiedFromActive { id: String, name: String },
    /// Current room has custom work and is not saved in any snapshot.
    UnsavedNew,
}

/// Copy for the 3-choice dialog shown when switching away from an unsaved room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LoadGuardPrompt {
    pub(super) title: String,
    pub(super) text: String,
    pub(super) save_label: String,
    pub(super) discard_label: String,
    pub(super) autosave_name: String,
}

/// Outcome of checking whether loading a target snapshot needs user confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LoadGuardAction {
    /// The target snapshot is already open with identical room state.
    AlreadyLoaded,
    /// Safe to load right away (current room is already saved or untouched default).
    LoadImmediately,
    /// Current room has unsaved changes; offer Save & Load vs Load anyway vs Cancel.
    Confirm(LoadGuardPrompt),
}

/// Outcome of checking whether starting a blank room needs user confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BlankRoomGuardAction {
    /// Current room is already the default blank room.
    AlreadyBlank,
    /// Safe to start blank right away (current room matches a saved snapshot).
    StartImmediately,
    /// Current room has unsaved changes; offer Save & Start blank vs Start blank anyway vs Cancel.
    Confirm(LoadGuardPrompt),
}

/// Remembers the last snapshot switch so Undo/Redo keeps `snapshot_index.active_id` accurate.
#[derive(Clone, Debug)]
pub(super) struct SnapshotSwitchRecord {
    pub(super) before_layout: Layout,
    pub(super) before_active: Option<String>,
    pub(super) after_layout: Layout,
    pub(super) after_active: Option<String>,
}

/// Compare two room layouts ignoring global preference fields (`bass_shelf_db`, `rating_limits`)
/// that persist across snapshot switches.
pub(super) fn same_room_layout(a: &Layout, b: &Layout) -> bool {
    let mut b_norm = b.clone();
    b_norm.bass_shelf_db = a.bass_shelf_db;
    b_norm.rating_limits = a.rating_limits;
    *a == b_norm
}

/// Inspect the working room against saved snapshots to determine whether switching would lose work.
pub(super) fn detect_room_state(current: &Layout, idx: &SnapshotIndex, store: &SnapshotStore) -> CurrentRoomState {
    // Check the active snapshot first (1 file read in the common case).
    let active_meta = idx.active_id.as_deref().and_then(|id| idx.snapshots.iter().find(|m| m.id == id));
    if let Some(meta) = active_meta {
        if let Ok(saved) = store.load_item(&meta.id) {
            if same_room_layout(current, &saved.layout) {
                return CurrentRoomState::MatchesSnapshot { id: meta.id.clone(), name: meta.name.clone() };
            }
        }
    }
    // Check if the working room matches any other saved snapshot on disk.
    for meta in &idx.snapshots {
        if active_meta.is_some_and(|a| a.id == meta.id) {
            continue;
        }
        if let Ok(saved) = store.load_item(&meta.id) {
            if same_room_layout(current, &saved.layout) {
                return CurrentRoomState::MatchesSnapshot { id: meta.id.clone(), name: meta.name.clone() };
            }
        }
    }
    if confirm::reset_warning(current, &confirm::fresh_layout(current)).is_none() {
        return CurrentRoomState::DefaultRoom;
    }
    match active_meta {
        Some(meta) => CurrentRoomState::ModifiedFromActive { id: meta.id.clone(), name: meta.name.clone() },
        None => CurrentRoomState::UnsavedNew,
    }
}

/// Map `CurrentRoomState` to UI properties for `SnapshotsPopup`:
/// `(status_code, status_text, highlight_id, active_is_dirty)`.
/// `status_code`: 0 = default, 1 = matches snapshot, 2 = modified from active, 3 = unsaved new room.
pub(super) fn room_status_ui(current: &Layout, state: &CurrentRoomState) -> (i32, String, Option<String>, bool) {
    match state {
        CurrentRoomState::DefaultRoom => {
            let core_n = current.speakers.len() + current.objects.len() + current.panels.len();
            let txt = if core_n == 0 {
                format!("Empty room ({})", room_summary(current.room))
            } else {
                format!("Starter room ({} · {} items)", room_summary(current.room), core_n + 1)
            };
            (0, txt, None, false)
        }
        CurrentRoomState::MatchesSnapshot { id, name } => {
            (1, format!("Current room matches \"{name}\""), Some(id.clone()), false)
        }
        CurrentRoomState::ModifiedFromActive { id, name } => {
            (2, format!("Unsaved changes since \"{name}\""), Some(id.clone()), true)
        }
        CurrentRoomState::UnsavedNew => {
            (3, format!("Current room ({}) isn't saved as a snapshot yet", room_summary(current.room)), None, false)
        }
    }
}

/// Build a descriptive, collision-free snapshot name when the user chooses "Save & Load".
pub(super) fn next_autosave_name(idx: &SnapshotIndex, active_name: Option<&str>, target_name: Option<&str>) -> String {
    let raw_base = match (active_name, target_name) {
        (Some(act), _) => {
            let trimmed = act.trim();
            if trimmed.ends_with(" (saved)") {
                trimmed.to_string()
            } else {
                format!("{trimmed} (saved)")
            }
        }
        (None, Some(target)) => format!("Before {}", target.trim()),
        (None, None) => "Previous room".to_string(),
    };
    let base = truncate_chars(&raw_base, MAX_NAME_LEN.saturating_sub(6));
    if !name_exists(idx, &base) {
        return base;
    }
    for n in 2..1000 {
        let cand = format!("{base} {n}");
        if !name_exists(idx, &cand) {
            return cand;
        }
    }
    format!("Saved room {}", idx.snapshots.len() + 1)
}

fn name_exists(idx: &SnapshotIndex, candidate: &str) -> bool {
    idx.snapshots.iter().any(|m| m.name.eq_ignore_ascii_case(candidate))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect::<String>().trim().to_string()
}

fn items_clause(current: &Layout) -> String {
    let removed = confirm::removed_phrase(current);
    if removed.is_empty() {
        String::new()
    } else {
        format!(" (including {removed})")
    }
}

/// Decide whether loading `target_id` / `target_name` should happen immediately or ask first.
pub(super) fn load_snapshot_guard(
    current: &Layout,
    idx: &SnapshotIndex,
    state: &CurrentRoomState,
    target_id: &str,
    target_name: &str,
    target_layout: &Layout,
) -> LoadGuardAction {
    if same_room_layout(current, target_layout) {
        return LoadGuardAction::AlreadyLoaded;
    }
    match state {
        CurrentRoomState::DefaultRoom | CurrentRoomState::MatchesSnapshot { .. } => LoadGuardAction::LoadImmediately,
        CurrentRoomState::ModifiedFromActive { id, name } if id == target_id => {
            let extra = items_clause(current);
            LoadGuardAction::Confirm(LoadGuardPrompt {
                title: format!("Revert unsaved changes to \"{target_name}\"?"),
                text: format!(
                    "Your current room has unsaved changes since \"{name}\"{extra}. Save a copy as a new snapshot first, or discard your edits and reload \"{target_name}\"?"
                ),
                save_label: "Save copy & Reload".into(),
                discard_label: "Discard edits".into(),
                autosave_name: next_autosave_name(idx, Some(name), Some(target_name)),
            })
        }
        CurrentRoomState::ModifiedFromActive { name, .. } => {
            let extra = items_clause(current);
            LoadGuardAction::Confirm(LoadGuardPrompt {
                title: format!("Save current room before loading \"{target_name}\"?"),
                text: format!(
                    "Your current room has unsaved changes since \"{name}\"{extra}. Save it as a snapshot first so you can switch back anytime, or load \"{target_name}\" without saving?"
                ),
                save_label: "Save & Load".into(),
                discard_label: "Load anyway".into(),
                autosave_name: next_autosave_name(idx, Some(name), Some(target_name)),
            })
        }
        CurrentRoomState::UnsavedNew => {
            let summary = room_summary(current.room);
            let removed = confirm::removed_phrase(current);
            let desc = if removed.is_empty() { summary } else { format!("{summary}, {removed}") };
            LoadGuardAction::Confirm(LoadGuardPrompt {
                title: format!("Save current room before loading \"{target_name}\"?"),
                text: format!(
                    "Your current room ({desc}) isn't saved as a snapshot. Save it first so you can switch back anytime, or load \"{target_name}\" without saving?"
                ),
                save_label: "Save & Load".into(),
                discard_label: "Load anyway".into(),
                autosave_name: next_autosave_name(idx, None, Some(target_name)),
            })
        }
    }
}

/// Decide whether starting a blank default room should happen immediately or ask first.
pub(super) fn new_blank_room_guard(
    current: &Layout,
    idx: &SnapshotIndex,
    state: &CurrentRoomState,
) -> BlankRoomGuardAction {
    match state {
        CurrentRoomState::DefaultRoom => BlankRoomGuardAction::AlreadyBlank,
        CurrentRoomState::MatchesSnapshot { .. } => BlankRoomGuardAction::StartImmediately,
        CurrentRoomState::ModifiedFromActive { name, .. } => {
            let extra = items_clause(current);
            BlankRoomGuardAction::Confirm(LoadGuardPrompt {
                title: "Save current room before starting a blank room?".into(),
                text: format!(
                    "Your current room has unsaved changes since \"{name}\"{extra}. Save it as a snapshot first, or start a blank room without saving?"
                ),
                save_label: "Save & Start blank".into(),
                discard_label: "Start blank anyway".into(),
                autosave_name: next_autosave_name(idx, Some(name), None),
            })
        }
        CurrentRoomState::UnsavedNew => {
            let summary = room_summary(current.room);
            let removed = confirm::removed_phrase(current);
            let desc = if removed.is_empty() { summary } else { format!("{summary}, {removed}") };
            BlankRoomGuardAction::Confirm(LoadGuardPrompt {
                title: "Save current room before starting a blank room?".into(),
                text: format!(
                    "Your current room ({desc}) isn't saved as a snapshot. Save it first so you can return to it anytime, or start a blank room without saving?"
                ),
                save_label: "Save & Start blank".into(),
                discard_label: "Start blank anyway".into(),
                autosave_name: next_autosave_name(idx, None, None),
            })
        }
    }
}

/// Restore `snapshot_index.active_id` when Undo/Redo traverses the last snapshot switch.
pub(super) fn sync_active_on_history(c: &mut Controller) {
    let Some(rec) = c.last_snapshot_switch.as_ref() else { return };
    let next_active = if same_room_layout(&c.layout, &rec.before_layout) {
        Some(rec.before_active.clone())
    } else if same_room_layout(&c.layout, &rec.after_layout) {
        Some(rec.after_active.clone())
    } else {
        None
    };
    if let Some(active) = next_active {
        if c.snapshot_index.active_id != active {
            c.snapshot_index.active_id = active;
            if let Some(store) = SnapshotStore::default_store() {
                let _ = store.save_index(&c.snapshot_index);
            }
        }
    }
}

fn ui_of(ctrl: &Rc<RefCell<Controller>>) -> Option<AppWindow> {
    ctrl.borrow().ui.upgrade()
}

fn save_backup_before_switch(ctrl: &Rc<RefCell<Controller>>, backup_name: &str) -> Result<String, String> {
    let Some(store) = SnapshotStore::default_store() else {
        return Err("snapshot storage is unavailable".into());
    };
    let (saved, score) = {
        let c = ctrl.borrow();
        let sc = (!c.layout.speakers.is_empty()).then_some(c.analysis.scores.overall as f32);
        (c.saved_state(), sc)
    };
    let meta = store.save_backup(&mut ctrl.borrow_mut().snapshot_index, backup_name, &saved, score)?;
    Ok(meta.name)
}

fn apply_loaded_snapshot(
    ctrl: &Rc<RefCell<Controller>>,
    id: String,
    name: String,
    saved: SavedPlanner,
    saved_backup: Option<&str>,
) {
    // A move still shown ends first, so that this is what undo goes back to.
    finish_move(ctrl);
    let (before_layout, before_active, before_locks) = {
        let c = ctrl.borrow();
        (c.layout.clone(), c.snapshot_index.active_id.clone(), locks_of(&c))
    };
    let msg = match saved_backup {
        Some(bk) => format!("Saved \"{bk}\" and loaded \"{name}\"."),
        None => format!("Loaded snapshot \"{name}\"."),
    };
    let tip = super::tip_actions::banner_tip(1, format!("{msg} (Ctrl+Z to undo)"), "");
    let next_id = id.clone();
    commit_edit(ctrl, Some(tip), move |c| {
        c.selection.clear();
        c.axis_locks.clear();
        c.sub_drag_start_layout = None;
        c.orient_drag_start_layout = None;
        let shelf = c.layout.bass_shelf_db;
        let limits = c.layout.rating_limits;
        c.layout = saved.layout;
        c.layout.bass_shelf_db = shelf;
        c.layout.rating_limits = limits;
        c.last_bay = saved.last_bay;
        c.last_bays = [None; 4];
        if let Some(b) = saved.last_bay {
            c.last_bays[b.wall.index()] = Some(b);
        }
        c.mirror_lock = saved.mirror_lock;
        c.lr_distance_lock = saved.lr_distance_lock;
        c.head_distance_lock = saved.head_distance_lock;
        c.snapshot_index.active_id = Some(next_id);
        c.sync_active_walls();
        true
    });
    {
        let mut c = ctrl.borrow_mut();
        remember_locks(&mut c, (before_layout.clone(), before_locks));
        c.last_snapshot_switch = Some(SnapshotSwitchRecord {
            before_layout,
            before_active,
            after_layout: c.layout.clone(),
            after_active: Some(id),
        });
    }
    if let Some(store) = SnapshotStore::default_store() {
        let idx = ctrl.borrow().snapshot_index.clone();
        let _ = store.save_index(&idx);
    }
    if let Some(ui) = ui_of(ctrl) {
        let locks = locks_of(&ctrl.borrow());
        show_locks(&ui, locks);
        super::snapshots::push_list_and_compare(ctrl, &ui);
    }
    show_undo_toast(ctrl, 1, msg);
}

pub(super) fn finish_load_snapshot(
    ctrl: &Rc<RefCell<Controller>>,
    id: String,
    name: String,
    saved: SavedPlanner,
    save_current_as: Option<&str>,
) {
    let saved_backup = match save_current_as {
        Some(backup_name) => match save_backup_before_switch(ctrl, backup_name) {
            Ok(saved_name) => Some(saved_name),
            Err(e) => {
                if let Some(ui) = ui_of(ctrl) {
                    ui.global::<Planner>()
                        .set_snapshot_note(format!("Could not save current room before loading: {e}").into());
                }
                return;
            }
        },
        None => None,
    };
    apply_loaded_snapshot(ctrl, id, name, saved, saved_backup.as_deref());
    if let Some(ui) = ui_of(ctrl) {
        ui.global::<Planner>().set_snapshots_open(false);
    }
}

pub(super) fn request_load_snapshot_by_id(ctrl: &Rc<RefCell<Controller>>, id: &str) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let name = ctrl
        .borrow()
        .snapshot_index
        .snapshots
        .iter()
        .find(|m| m.id == id)
        .map_or_else(|| "Snapshot".into(), |m| m.name.clone());
    let saved = match store.load_item(id) {
        Ok(s) => s,
        Err(e) => {
            if let Some(ui) = ui_of(ctrl) {
                ui.global::<Planner>().set_snapshot_note(format!("Could not open snapshot: {e}").into());
            }
            return;
        }
    };
    let guard = {
        let c = ctrl.borrow();
        let state = detect_room_state(&c.layout, &c.snapshot_index, &store);
        load_snapshot_guard(&c.layout, &c.snapshot_index, &state, id, &name, &saved.layout)
    };
    match guard {
        LoadGuardAction::AlreadyLoaded => {
            {
                let mut c = ctrl.borrow_mut();
                if c.snapshot_index.active_id.as_deref() != Some(id) {
                    c.snapshot_index.active_id = Some(id.to_string());
                    let _ = store.save_index(&c.snapshot_index);
                }
            }
            if let Some(ui) = ui_of(ctrl) {
                ui.global::<Planner>().set_snapshots_open(false);
                super::snapshots::push_list_and_compare(ctrl, &ui);
            }
            show_toast(ctrl, 0, format!("Already viewing \"{name}\"."));
        }
        LoadGuardAction::LoadImmediately => {
            finish_load_snapshot(ctrl, id.to_string(), name, saved, None);
        }
        LoadGuardAction::Confirm(prompt) => {
            confirm::request_load_snapshot(ctrl, id.to_string(), name, saved, prompt);
        }
    }
}

pub(super) fn finish_new_blank_room(ctrl: &Rc<RefCell<Controller>>, save_current_as: Option<&str>) {
    let saved_backup = match save_current_as {
        Some(backup_name) => match save_backup_before_switch(ctrl, backup_name) {
            Ok(saved_name) => Some(saved_name),
            Err(e) => {
                if let Some(ui) = ui_of(ctrl) {
                    ui.global::<Planner>().set_snapshot_note(format!("Could not save current room first: {e}").into());
                }
                return;
            }
        },
        None => None,
    };
    let (before_layout, before_active) = {
        let c = ctrl.borrow();
        (c.layout.clone(), c.snapshot_index.active_id.clone())
    };
    let msg = match saved_backup.as_deref() {
        Some(bk) => format!("Saved \"{bk}\" and started a blank room."),
        None => "Started a blank default room.".into(),
    };
    let tip = super::tip_actions::banner_tip(0, format!("{msg} (Ctrl+Z to undo)"), "");
    commit_edit(ctrl, Some(tip), |c| {
        c.selection.clear();
        c.axis_locks.clear();
        c.last_bay = None;
        c.last_bays = [None; 4];
        c.snapshot_index.active_id = None;
        c.layout = confirm::fresh_layout(&c.layout);
        c.sync_active_walls();
        true
    });
    {
        let mut c = ctrl.borrow_mut();
        c.last_snapshot_switch = Some(SnapshotSwitchRecord {
            before_layout,
            before_active,
            after_layout: c.layout.clone(),
            after_active: None,
        });
    }
    if let Some(store) = SnapshotStore::default_store() {
        let _ = store.save_index(&ctrl.borrow().snapshot_index);
    }
    if let Some(ui) = ui_of(ctrl) {
        ui.global::<Planner>().set_snapshots_open(false);
        super::snapshots::push_list_and_compare(ctrl, &ui);
    }
    show_undo_toast(ctrl, 0, msg);
}

pub(super) fn request_new_blank_room(ctrl: &Rc<RefCell<Controller>>) {
    let guard = match SnapshotStore::default_store() {
        Some(store) => {
            let c = ctrl.borrow();
            let state = detect_room_state(&c.layout, &c.snapshot_index, &store);
            new_blank_room_guard(&c.layout, &c.snapshot_index, &state)
        }
        None => BlankRoomGuardAction::StartImmediately,
    };
    match guard {
        BlankRoomGuardAction::AlreadyBlank => {
            if let Some(ui) = ui_of(ctrl) {
                ui.global::<Planner>().set_snapshots_open(false);
            }
            show_toast(ctrl, 0, "Room is already a blank default room.");
        }
        BlankRoomGuardAction::StartImmediately => finish_new_blank_room(ctrl, None),
        BlankRoomGuardAction::Confirm(prompt) => confirm::request_new_blank_room(ctrl, prompt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner_view::SavedPlanner;
    use sph_core::planner::{LayoutPreset, ObjectKind, RoomObject};
    use sph_core::room::RoomDims;
    use std::path::Path;

    fn temp_store(tag: &str) -> (std::path::PathBuf, SnapshotStore) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/snapshot-guard-test")
            .join(format!("{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SnapshotStore::in_dir(&dir);
        (dir, store)
    }

    #[test]
    fn clean_room_and_default_room_load_without_prompt() {
        let (dir, store) = temp_store("clean");
        let mut idx = SnapshotIndex::default();

        let default_lay = Layout::default();
        assert_eq!(detect_room_state(&default_lay, &idx, &store), CurrentRoomState::DefaultRoom);

        let room_a = Layout::preset(RoomDims::new(5.0, 6.5, 2.7), LayoutPreset::StereoSub);
        let room_b = Layout::preset(RoomDims::new(3.8, 4.8, 2.4), LayoutPreset::Stereo);
        let meta_a = store
            .save_new(
                &mut idx,
                "Living room",
                &SavedPlanner { layout: room_a.clone(), ..SavedPlanner::default() },
                Some(72.0),
            )
            .unwrap();
        let meta_b = store
            .save_new(
                &mut idx,
                "Bedroom",
                &SavedPlanner { layout: room_b.clone(), ..SavedPlanner::default() },
                Some(65.0),
            )
            .unwrap();

        // Global preference difference (bass shelf) must NOT count as unsaved room changes.
        let mut room_a_diff_shelf = room_a.clone();
        room_a_diff_shelf.bass_shelf_db = 8.0;
        let state_a = detect_room_state(&room_a_diff_shelf, &idx, &store);
        assert_eq!(state_a, CurrentRoomState::MatchesSnapshot { id: meta_a.id.clone(), name: "Living room".into() });

        // Loading the exact same room reports AlreadyLoaded.
        assert_eq!(
            load_snapshot_guard(&room_a_diff_shelf, &idx, &state_a, &meta_a.id, "Living room", &room_a),
            LoadGuardAction::AlreadyLoaded
        );
        // Switching to Bedroom when current room already matches Living room loads immediately.
        assert_eq!(
            load_snapshot_guard(&room_a_diff_shelf, &idx, &state_a, &meta_b.id, "Bedroom", &room_b),
            LoadGuardAction::LoadImmediately
        );
        // Starting a blank room when current room already matches Living room starts immediately.
        assert_eq!(new_blank_room_guard(&room_a_diff_shelf, &idx, &state_a), BlankRoomGuardAction::StartImmediately);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsaved_and_modified_rooms_prompt_with_save_option_and_unique_names() {
        let (dir, store) = temp_store("unsaved");
        let mut idx = SnapshotIndex::default();

        let room_a = Layout::preset(RoomDims::new(5.0, 6.5, 2.7), LayoutPreset::StereoSub);
        let room_b = Layout::preset(RoomDims::new(3.8, 4.8, 2.4), LayoutPreset::Stereo);
        let meta_a = store
            .save_new(
                &mut idx,
                "Living room",
                &SavedPlanner { layout: room_a.clone(), ..SavedPlanner::default() },
                Some(72.0),
            )
            .unwrap();
        let meta_b = store
            .save_new(
                &mut idx,
                "Bedroom",
                &SavedPlanner { layout: room_b.clone(), ..SavedPlanner::default() },
                Some(65.0),
            )
            .unwrap();

        // 1. Modified from active snapshot -> prompts to save copy.
        idx.active_id = Some(meta_a.id.clone());
        let mut edited_a = room_a.clone();
        edited_a.objects.push(RoomObject::new(ObjectKind::Sofa, 2.5, 4.2));
        let state = detect_room_state(&edited_a, &idx, &store);
        assert_eq!(state, CurrentRoomState::ModifiedFromActive { id: meta_a.id.clone(), name: "Living room".into() });

        // Loading another snapshot offers Save & Load.
        match load_snapshot_guard(&edited_a, &idx, &state, &meta_b.id, "Bedroom", &room_b) {
            LoadGuardAction::Confirm(p) => {
                assert!(p.title.contains("Bedroom"));
                assert!(p.text.contains("Living room"));
                assert!(p.text.contains("1 object"));
                assert_eq!(p.save_label, "Save & Load");
                assert_eq!(p.discard_label, "Load anyway");
                assert_eq!(p.autosave_name, "Living room (saved)");
            }
            other => panic!("expected Confirm, got {other:?}"),
        }

        // Reloading the SAME active snapshot offers Revert wording.
        match load_snapshot_guard(&edited_a, &idx, &state, &meta_a.id, "Living room", &room_a) {
            LoadGuardAction::Confirm(p) => {
                assert!(p.title.contains("Revert"));
                assert_eq!(p.save_label, "Save copy & Reload");
                assert_eq!(p.discard_label, "Discard edits");
            }
            other => panic!("expected Confirm, got {other:?}"),
        }

        // 2. Unsaved room with no active snapshot -> prompts with "Before <target>".
        idx.active_id = None;
        let state_new = detect_room_state(&edited_a, &idx, &store);
        assert_eq!(state_new, CurrentRoomState::UnsavedNew);
        match load_snapshot_guard(&edited_a, &idx, &state_new, &meta_b.id, "Bedroom", &room_b) {
            LoadGuardAction::Confirm(p) => {
                assert_eq!(p.autosave_name, "Before Bedroom");
            }
            other => panic!("expected Confirm, got {other:?}"),
        }

        // 3. Autosave names deduplicate cleanly when a snapshot with that name already exists.
        store
            .save_new(
                &mut idx,
                "Before Bedroom",
                &SavedPlanner { layout: edited_a.clone(), ..SavedPlanner::default() },
                None,
            )
            .unwrap();
        assert_eq!(next_autosave_name(&idx, None, Some("Bedroom")), "Before Bedroom 2");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
