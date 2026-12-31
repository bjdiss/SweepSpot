//! Saved room snapshot controller wiring, startup loading, and UI synchronization.

use super::item_ops::show_toast;
use super::snapshots_compare::{build_compare, clear_compare_ui, compute_diff, push_compare_ui};
use super::snapshots_guard::{
    detect_room_state, request_load_snapshot_by_id, request_new_blank_room, room_status_ui, CurrentRoomState,
};
use super::snapshots_store::SnapshotStore;
use super::{confirm, show_banner, Controller};
use crate::{AppWindow, Planner, PlannerSnapshot};
use slint::{ComponentHandle, ModelRc, VecModel};
use sph_core::planner::Layout;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) use super::snapshots_guard::{finish_load_snapshot, finish_new_blank_room};
pub(crate) use super::snapshots_store::SnapshotIndex;

fn ui_of(ctrl: &Rc<RefCell<Controller>>) -> Option<AppWindow> {
    ctrl.borrow().ui.upgrade()
}

pub(super) fn init_at_startup(ctrl: &Rc<RefCell<Controller>>, ui: &AppWindow) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let (idx, unreadable) = store.load_index();
    let pinned_id = idx.pinned_compare_id.clone();
    {
        let mut c = ctrl.borrow_mut();
        c.snapshot_index = idx;
        if let Some(id) = pinned_id.as_deref() {
            if let Ok(saved) = store.load_item(id) {
                let name = c
                    .snapshot_index
                    .snapshots
                    .iter()
                    .find(|m| m.id == id)
                    .map_or_else(|| "Snapshot".into(), |m| m.name.clone());
                let shelf = c.layout.bass_shelf_db;
                let limits = c.layout.rating_limits;
                c.compare = Some(build_compare(id.to_string(), name, saved, shelf, limits));
            } else {
                c.snapshot_index.pinned_compare_id = None;
            }
        }
    }
    push_list_and_compare(ctrl, ui);
    if unreadable {
        show_banner(
            ctrl,
            super::tip_actions::banner_tip(2, "Saved snapshots index could not be read and was kept aside.", ""),
        );
    }
}

pub(super) fn push_list_and_compare(ctrl: &Rc<RefCell<Controller>>, ui: &AppWindow) {
    let store = SnapshotStore::default_store();
    let (rows, count, active_name, status_code, status_text, active_id_out, active_dirty, compare_diff, tape_guides) = {
        let mut c = ctrl.borrow_mut();
        let room_state = match store.as_ref() {
            Some(st) => detect_room_state(&c.layout, &c.snapshot_index, st),
            None => CurrentRoomState::DefaultRoom,
        };
        let (status_code, status_text, highlight_id, active_dirty) = room_status_ui(&c.layout, &room_state);
        let active_ref = highlight_id.as_deref();
        let cmp_id = c.compare.as_ref().map(|a| a.id.as_str());
        let rows: Vec<PlannerSnapshot> = c
            .snapshot_index
            .snapshots
            .iter()
            .map(|m| PlannerSnapshot {
                id: m.id.clone().into(),
                name: m.name.clone().into(),
                room_summary: m.room_summary.clone().into(),
                score_text: m.overall_score.map_or_else(|| "—".into(), |s| format!("{s:.0}").into()),
                has_score: m.overall_score.is_some(),
                active: active_ref == Some(m.id.as_str()),
                comparing: cmp_id == Some(m.id.as_str()),
            })
            .collect();
        let count = rows.len() as i32;
        let active_name = active_ref
            .and_then(|id| c.snapshot_index.snapshots.iter().find(|m| m.id == id))
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let diff = c.compare.as_ref().map(|cmp| compute_diff(cmp, &c.layout, &c.analysis, c.bass_view_mode));
        let tape_guides = c.tape_measure_mode.then(|| super::prepare_guides_and_markers(&mut c));
        (
            rows,
            count,
            active_name,
            status_code,
            status_text,
            highlight_id.unwrap_or_default(),
            active_dirty,
            diff,
            tape_guides,
        )
    };
    let p = ui.global::<Planner>();
    p.set_snapshots(ModelRc::new(VecModel::from(rows)));
    p.set_snapshot_count(count);
    p.set_active_snapshot_name(active_name.into());
    p.set_snapshot_room_status(status_code);
    p.set_snapshot_room_status_text(status_text.into());
    p.set_snapshot_active_id(active_id_out.into());
    p.set_snapshot_active_dirty(active_dirty);
    match compare_diff {
        Some(d) => push_compare_ui(&p, d),
        None => clear_compare_ui(&p),
    }
    if let Some((guides, markers)) = tape_guides {
        let mut patch = super::UiPatch::empty();
        patch.guides = Some(guides);
        patch.markers = Some(markers);
        patch.apply(ui);
    }
}

pub(super) fn refresh_compare_globals(c: &mut Controller) {
    let shelf = c.layout.bass_shelf_db;
    let limits = c.layout.rating_limits;
    if let Some(cmp) = c.compare.take() {
        c.compare = Some(build_compare(cmp.id, cmp.name, cmp.saved, shelf, limits));
    }
}

/// Capture the layout state right before Auto-place moves items so the user can compare before/after in 1 click.
pub(super) fn stash_auto_place_before(c: &mut Controller, start_layout: &Layout) {
    let mut saved = c.saved_state();
    saved.layout = start_layout.clone();
    c.auto_place_before = Some(saved);
    c.auto_place_offer_compare = true;
}

/// Activate an ephemeral A/B comparison against the layout captured right before Auto-place.
pub(super) fn activate_auto_place_compare(ctrl: &Rc<RefCell<Controller>>) {
    let activated = {
        let mut c = ctrl.borrow_mut();
        let Some(saved) = c.auto_place_before.clone() else { return };
        let shelf = c.layout.bass_shelf_db;
        let limits = c.layout.rating_limits;
        c.compare = Some(build_compare("__auto_before__".into(), "Before Auto-place".into(), saved, shelf, limits));
        true
    };
    if activated {
        super::item_ops::dismiss_toast(ctrl);
        if let Some(ui) = ui_of(ctrl) {
            push_list_and_compare(ctrl, &ui);
        }
    }
}

pub(super) fn finish_delete_snapshot(ctrl: &Rc<RefCell<Controller>>, id: &str, name: &str) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let res = {
        let mut c = ctrl.borrow_mut();
        let out = store.delete_item(&mut c.snapshot_index, id);
        if out.is_ok() && c.compare.as_ref().is_some_and(|a| a.id == id) {
            c.compare = None;
        }
        out
    };
    let ui = ui_of(ctrl);
    match (res, ui) {
        (Ok(()), Some(ui)) => {
            push_list_and_compare(ctrl, &ui);
            show_toast(ctrl, 0, format!("Deleted snapshot \"{name}\"."));
        }
        (Err(e), Some(ui)) => ui.global::<Planner>().set_snapshot_note(e.into()),
        _ => {}
    }
}

fn save_current_snapshot(ctrl: &Rc<RefCell<Controller>>, raw_name: &str, also_compare: bool) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let (saved, score, shelf, limits) = {
        let c = ctrl.borrow();
        let sc = (!c.layout.speakers.is_empty()).then_some(c.analysis.scores.overall as f32);
        (c.saved_state(), sc, c.layout.bass_shelf_db, c.layout.rating_limits)
    };
    let res = {
        let mut c = ctrl.borrow_mut();
        let out = store.save_new_opt(&mut c.snapshot_index, raw_name, &saved, score, also_compare);
        if let Ok(ref meta) = out {
            if also_compare {
                c.compare = Some(build_compare(meta.id.clone(), meta.name.clone(), saved, shelf, limits));
            }
        }
        out
    };
    if let Some(ui) = ui_of(ctrl) {
        match res {
            Ok(meta) => {
                ui.global::<Planner>().set_snapshot_note("".into());
                push_list_and_compare(ctrl, &ui);
                let msg = if also_compare {
                    format!("Saved & comparing vs \"{}\".", meta.name)
                } else {
                    format!("Saved snapshot \"{}\".", meta.name)
                };
                show_toast(ctrl, 1, &msg);
            }
            Err(e) => ui.global::<Planner>().set_snapshot_note(e.into()),
        }
    }
}

fn rename_snapshot(ctrl: &Rc<RefCell<Controller>>, id: &str, raw_name: &str) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let res = {
        let mut c = ctrl.borrow_mut();
        let out = store.rename_item(&mut c.snapshot_index, id, raw_name);
        if let Ok(ref name) = out {
            if let Some(cmp) = c.compare.as_mut().filter(|a| a.id == id) {
                cmp.name = name.clone();
            }
        }
        out
    };
    if let Some(ui) = ui_of(ctrl) {
        match res {
            Ok(_) => {
                ui.global::<Planner>().set_snapshot_note("".into());
                push_list_and_compare(ctrl, &ui);
            }
            Err(e) => ui.global::<Planner>().set_snapshot_note(e.into()),
        }
    }
}

fn duplicate_snapshot(ctrl: &Rc<RefCell<Controller>>, id: &str) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let res = store.duplicate_item(&mut ctrl.borrow_mut().snapshot_index, id);
    if let Some(ui) = ui_of(ctrl) {
        match res {
            Ok(meta) => {
                ui.global::<Planner>().set_snapshot_note("".into());
                push_list_and_compare(ctrl, &ui);
                show_toast(ctrl, 0, format!("Duplicated as \"{}\".", meta.name));
            }
            Err(e) => ui.global::<Planner>().set_snapshot_note(e.into()),
        }
    }
}

fn update_snapshot(ctrl: &Rc<RefCell<Controller>>, id: &str) {
    let Some(store) = SnapshotStore::default_store() else { return };
    let (saved, score, shelf, limits) = {
        let c = ctrl.borrow();
        let sc = (!c.layout.speakers.is_empty()).then_some(c.analysis.scores.overall as f32);
        (c.saved_state(), sc, c.layout.bass_shelf_db, c.layout.rating_limits)
    };
    let res = {
        let mut c = ctrl.borrow_mut();
        let out = store.update_item(&mut c.snapshot_index, id, &saved, score);
        if let Ok(ref meta) = out {
            if c.compare.as_ref().is_some_and(|a| a.id == meta.id) {
                c.compare = Some(build_compare(meta.id.clone(), meta.name.clone(), saved, shelf, limits));
            }
        }
        out
    };
    if let Some(ui) = ui_of(ctrl) {
        match res {
            Ok(meta) => {
                ui.global::<Planner>().set_snapshot_note("".into());
                push_list_and_compare(ctrl, &ui);
                show_toast(ctrl, 1, format!("Updated snapshot \"{}\".", meta.name));
            }
            Err(e) => ui.global::<Planner>().set_snapshot_note(e.into()),
        }
    }
}

fn toggle_compare(ctrl: &Rc<RefCell<Controller>>, id: &str) {
    let Some(store) = SnapshotStore::default_store() else { return };
    if ctrl.borrow().compare.as_ref().is_some_and(|a| a.id == id) {
        clear_compare(ctrl);
        return;
    }
    let name = ctrl
        .borrow()
        .snapshot_index
        .snapshots
        .iter()
        .find(|m| m.id == id)
        .map_or_else(|| "Snapshot".into(), |m| m.name.clone());
    match store.load_item(id) {
        Ok(saved) => {
            {
                let mut c = ctrl.borrow_mut();
                let shelf = c.layout.bass_shelf_db;
                let limits = c.layout.rating_limits;
                c.compare = Some(build_compare(id.to_string(), name.clone(), saved, shelf, limits));
                c.snapshot_index.pinned_compare_id = Some(id.to_string());
                let _ = store.save_index(&c.snapshot_index);
            }
            if let Some(ui) = ui_of(ctrl) {
                ui.global::<Planner>().set_snapshot_note("".into());
                push_list_and_compare(ctrl, &ui);
                show_toast(ctrl, 0, format!("Comparing live plan against \"{name}\"."));
            }
        }
        Err(e) => {
            if let Some(ui) = ui_of(ctrl) {
                ui.global::<Planner>().set_snapshot_note(format!("Could not compare snapshot: {e}").into());
            }
        }
    }
}

fn clear_compare(ctrl: &Rc<RefCell<Controller>>) {
    {
        let mut c = ctrl.borrow_mut();
        c.compare = None;
        c.snapshot_index.pinned_compare_id = None;
        if let Some(store) = SnapshotStore::default_store() {
            let _ = store.save_index(&c.snapshot_index);
        }
    }
    if let Some(ui) = ui_of(ctrl) {
        push_list_and_compare(ctrl, &ui);
    }
}

pub(super) fn connect(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    let weak = Rc::downgrade(ctrl);
    p.on_open_snapshots(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        if let Some(ui) = ui_of(&ctrl) {
            ui.global::<Planner>().set_snapshot_note("".into());
            push_list_and_compare(&ctrl, &ui);
            ui.global::<Planner>().set_snapshots_open(true);
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_save_new(move |name| {
        if let Some(ctrl) = weak.upgrade() {
            save_current_snapshot(&ctrl, name.as_str(), false);
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_save_and_compare(move |name| {
        if let Some(ctrl) = weak.upgrade() {
            save_current_snapshot(&ctrl, name.as_str(), true);
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_load(move |id| {
        if let Some(ctrl) = weak.upgrade() {
            request_load_snapshot_by_id(&ctrl, id.as_str());
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_update(move |id| {
        if let Some(ctrl) = weak.upgrade() {
            update_snapshot(&ctrl, id.as_str());
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_rename(move |id, raw_name| {
        if let Some(ctrl) = weak.upgrade() {
            rename_snapshot(&ctrl, id.as_str(), raw_name.as_str());
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_duplicate(move |id| {
        if let Some(ctrl) = weak.upgrade() {
            duplicate_snapshot(&ctrl, id.as_str());
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_delete(move |id| {
        let Some(ctrl) = weak.upgrade() else { return };
        let name = ctrl.borrow().snapshot_index.snapshots.iter().find(|m| m.id == id.as_str()).map(|m| m.name.clone());
        if let Some(name) = name {
            confirm::request_delete_snapshot(&ctrl, id.to_string(), name);
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_compare_toggle(move |id| {
        if let Some(ctrl) = weak.upgrade() {
            toggle_compare(&ctrl, id.as_str());
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_clear_compare(move || {
        if let Some(ctrl) = weak.upgrade() {
            clear_compare(&ctrl);
        }
    });
    let weak = Rc::downgrade(ctrl);
    p.on_snapshot_new_room(move || {
        if let Some(ctrl) = weak.upgrade() {
            request_new_blank_room(&ctrl);
        }
    });
}
