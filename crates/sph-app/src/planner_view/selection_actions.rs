//! Per-item and multi-selection editing actions and Slint callbacks for the Room planner.

#[cfg(test)]
pub(super) use super::item_edits::parse_item_height;
pub(super) use super::item_edits::{
    apply_air_gap_for_item, apply_center_for_item, apply_height_for_item, apply_kind_for_item,
    apply_panel_bottom_for_item, apply_panel_centre_on_ear, apply_pin_for_item, apply_position_for_item,
    apply_rotate_for_item, apply_sill_for_item, apply_woofer_for_item, toggle_disable_selected,
};
use super::selection::prepare_cards_update;
use super::{
    apply_item_move, build_selection_card_with_locks, commit_edit, item_count, item_locks, object_index,
    orientation_of, prepare_full_patch, prepare_guides_and_markers, prepare_items_update, request_heatmap,
    schedule_save, shift_axis_locks_removed, sub_controls, toe_controls, Controller, UiPatch,
};
use crate::{AppWindow, Planner};
use slint::ComponentHandle;
use sph_core::planner::{DoorBuild, Drapes, ObjectKind, RoomObject, WindowSpec};
use sph_core::sub_config::parse_phase_deg;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

/// Take the items `indices` out of the layout (the seat stays; repeats and indices that are
/// not there are skipped). The selection and the axis locks follow the items that are left.
/// Returns whether anything went.
pub(super) fn remove_items(c: &mut Controller, indices: &[usize]) -> bool {
    let count = item_count(&c.layout);
    let mut valid: Vec<usize> = indices.iter().copied().filter(|&i| i >= 1 && i < count).collect();
    valid.sort_unstable();
    valid.dedup();
    // From the last one down, so the indices still to go stay right.
    for &idx in valid.iter().rev() {
        if let Some(k) = object_index(&c.layout, idx) {
            c.layout.objects.remove(k);
        } else {
            c.layout.speakers.remove(idx - 1);
        }
        shift_axis_locks_removed(&mut c.axis_locks, idx);
        c.selection.on_item_removed(idx);
    }
    !valid.is_empty()
}

/// The marquee: select what the box from `(x0, y0)` to `(x1, y1)`, m, touches (the seat and the
/// speakers by their centre, objects and ceiling panels by any part of them), and nothing else.
pub(super) fn select_in_box(c: &mut Controller, x0: f64, y0: f64, x1: f64, y1: f64) {
    let (lo_x, hi_x) = (x0.min(x1), x0.max(x1));
    let (lo_y, hi_y) = (y0.min(y1), y0.max(y1));
    c.selection.clear();
    if c.layout.seat.x >= lo_x && c.layout.seat.x <= hi_x && c.layout.seat.y >= lo_y && c.layout.seat.y <= hi_y {
        c.selection.toggle_item(0);
    }
    for (k, sp) in c.layout.speakers.iter().enumerate() {
        if sp.pos.x >= lo_x && sp.pos.x <= hi_x && sp.pos.y >= lo_y && sp.pos.y <= hi_y {
            c.selection.toggle_item(1 + k);
        }
    }
    let base = 1 + c.layout.speakers.len();
    for (k, obj) in c.layout.objects.iter().enumerate() {
        if obj.x + obj.w >= lo_x && obj.x <= hi_x && obj.y + obj.d >= lo_y && obj.y <= hi_y {
            c.selection.toggle_item(base + k);
        }
    }
}

pub(super) fn remove_items_in_order(ctrl: &Rc<RefCell<Controller>>, indices: Vec<usize>) {
    let (ui, patch) = {
        let mut c = ctrl.borrow_mut();
        let prev = c.layout.clone();
        if !remove_items(&mut c, &indices) {
            return;
        }
        let opt_stopped = c.cancel_optimize();
        c.stop_move_animation();
        c.banner_tip = None;
        c.ghost_curve.clear();
        c.push_undo_step(prev);
        c.run_analyze();
        let mut patch = prepare_full_patch(&mut c, false);
        if opt_stopped {
            patch.optimizing = Some(false);
        }
        (c.ui.upgrade(), patch)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    request_heatmap(ctrl, false, true);
    schedule_save(ctrl);
}

pub(super) fn nudge_selection(c: &mut Controller, dx: f64, dy: f64) -> bool {
    if c.selection.is_empty() {
        return false;
    }
    let before = c.layout.clone();
    let mirror = c.mirror_lock;
    let selected: Vec<usize> = c.selection.items().to_vec();
    let mut moved_speakers = HashSet::new();
    for idx in selected {
        if idx > 0 && object_index(&c.layout, idx).is_none() {
            let sp_idx = idx - 1;
            if moved_speakers.contains(&sp_idx) {
                continue;
            }
            moved_speakers.insert(sp_idx);
            if mirror {
                if let Some(p) = c.layout.mirror_of(sp_idx) {
                    moved_speakers.insert(p);
                }
            }
        }
        let (lx, ly) = item_locks(&c.axis_locks, idx);
        let step_x = if lx { 0.0 } else { dx };
        let step_y = if ly { 0.0 } else { dy };
        if step_x == 0.0 && step_y == 0.0 {
            continue;
        }
        let (cur_x, cur_y) = if idx == 0 {
            (c.layout.seat.x, c.layout.seat.y)
        } else if let Some(k) = object_index(&c.layout, idx) {
            c.layout.objects[k].centre()
        } else {
            match c.layout.speakers.get(idx - 1) {
                Some(sp) => (sp.pos.x, sp.pos.y),
                None => continue,
            }
        };
        apply_item_move(&mut c.layout, idx, cur_x + step_x, cur_y + step_y, mirror);
    }
    c.layout != before
}

pub(super) fn refresh_selection_only(
    ctrl: &Rc<RefCell<Controller>>,
    open_panel: bool,
    mutate: impl FnOnce(&mut Controller),
) {
    let (ui, patch, need_hm) = {
        let mut c = ctrl.borrow_mut();
        let prev_kind = c.current_map_kind();
        mutate(&mut c);
        let new_kind = c.current_map_kind();
        let mut patch = UiPatch::empty();
        patch.items_update = Some(prepare_items_update(&mut c));
        patch.orientation = Some(orientation_of(&c.layout));
        patch.selected = Some(c.selection.primary().map_or(-1, |i| i as i32));
        patch.selection_card = Some(build_selection_card_with_locks(
            &c.layout,
            &c.analysis,
            c.selection.primary(),
            c.mirror_lock,
            &c.axis_locks,
        ));
        patch.cards_update = Some(prepare_cards_update(&mut c));
        patch.sub_panel = Some(sub_controls::build_sub_panel(&c.layout, &c.analysis, c.selection.primary(), |i| {
            c.selection.contains(i)
        }));
        let (guides, markers) = prepare_guides_and_markers(&mut c);
        patch.guides = Some(guides);
        patch.markers = Some(markers);
        let need_hm = c.map_mode == 1 && new_kind != prev_kind;
        (c.ui.upgrade(), patch, need_hm)
    };
    if let Some(ui) = ui {
        let _ = open_panel;
        patch.apply(&ui);
    }
    if need_hm {
        request_heatmap(ctrl, false, true);
    }
}

/// A callback that names an item by index, running `edit` on it as one undo step.
fn on_item(ctrl: &Rc<RefCell<Controller>>, edit: impl Fn(&mut Controller, usize) -> bool + 'static) -> impl Fn(i32) {
    let weak = Rc::downgrade(ctrl);
    move |index| {
        let (Some(ctrl), Ok(idx)) = (weak.upgrade(), usize::try_from(index)) else { return };
        commit_edit(&ctrl, None, |c| edit(c, idx));
    }
}

/// Apply `f` to item `idx` if it is an object of `kind`; whether that changed it.
fn edit_object(c: &mut Controller, idx: usize, kind: ObjectKind, f: impl FnOnce(&mut RoomObject)) -> bool {
    let Some(o) = object_index(&c.layout, idx).map(|k| &mut c.layout.objects[k]).filter(|o| o.kind == kind) else {
        return false;
    };
    let before = *o;
    f(o);
    *o != before
}

/// Turn the layout's door trial on or off ([`sph_core::planner::Layout::door_trial`]).
pub(super) fn toggle_door_trial(c: &mut Controller) -> bool {
    c.layout.door_trial = !c.layout.door_trial;
    true
}

/// Give the door at item `idx` the leaf build at `index` (0 hollow-core, 1 solid, 2 sealed and
/// heavy); whether that changed it.
pub(super) fn apply_door_build(c: &mut Controller, idx: usize, index: i32) -> bool {
    let Some(&build) = usize::try_from(index).ok().and_then(|i| DoorBuild::ALL.get(i)) else {
        return false;
    };
    edit_object(c, idx, ObjectKind::Door, |o| o.door_build = build)
}

pub(super) fn connect_selection_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();

    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_toggle_select(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            let opening = {
                let c = ctrl.borrow();
                index >= 0 && (index as usize) < item_count(&c.layout) && !c.selection.contains(index as usize)
            };
            refresh_selection_only(&ctrl, opening, move |c| {
                if index >= 0 && (index as usize) < item_count(&c.layout) {
                    c.selection.toggle_item(index as usize);
                }
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_focus(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, true, move |c| {
                if index >= 0 && (index as usize) < item_count(&c.layout) {
                    c.selection.focus_item(index as usize);
                }
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_select_all_items(move || {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, true, |c| {
                let n = item_count(&c.layout);
                c.selection.select_all(n);
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_select_in_box(move |x0, y0, x1, y1| {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, true, move |c| {
                select_in_box(c, f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_clear_selection(move || {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, false, |c| c.selection.clear());
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_card_collapse_toggled(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, false, move |c| {
                if index >= 0 {
                    c.selection.toggle_collapsed(index as usize);
                }
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_cards_collapse_all(move |collapsed| {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, false, move |c| {
                let total = item_count(&c.layout);
                let show_all = c.properties_show_all;
                c.selection.set_all_collapsed(collapsed, total, show_all);
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_properties_show_all_toggled(move |show_all| {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, false, move |c| {
                c.properties_show_all = show_all;
            });
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_remove(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            if let Ok(idx) = usize::try_from(index) {
                remove_items_in_order(&ctrl, vec![idx]);
            }
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_position_entered(move |index, x, y, z, depth| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_position_for_item(c, idx, &x, &y, &z, &depth));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_kind_chosen(move |index, tower| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_kind_for_item(c, idx, tower));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_woofer_entered(move |index, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_woofer_for_item(c, idx, &text));
        });
    }
    toe_controls::register_callbacks(&p, ctrl);
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_height_entered(move |index, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_height_for_item(c, idx, &text));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_center(move |index, axis| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_center_for_item(c, idx, axis));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_rotate(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_rotate_for_item(c, idx));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_toggle_disable(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| {
                if let Some(k) = object_index(&c.layout, idx) {
                    c.layout.objects[k].disabled = !c.layout.objects[k].disabled;
                    return true;
                }
                if let Some(sp_idx) = idx.checked_sub(1).filter(|&i| i < c.layout.speakers.len()) {
                    if c.layout.speakers[sp_idx].role.is_sub() {
                        c.layout.speakers[sp_idx].disabled = !c.layout.speakers[sp_idx].disabled;
                        return true;
                    }
                }
                false
            });
        });
    }
    p.on_item_toggle_open(on_item(ctrl, |c, idx| edit_object(c, idx, ObjectKind::Door, |o| o.open = !o.open)));
    p.on_item_toggle_double_door(on_item(ctrl, |c, idx| {
        edit_object(c, idx, ObjectKind::Door, |o| o.double_door = !o.double_door)
    }));
    p.on_item_flip_hinge(on_item(ctrl, |c, idx| {
        edit_object(c, idx, ObjectKind::Door, |o| o.hinge_flip = !o.hinge_flip)
    }));
    let weak = Rc::downgrade(ctrl);
    p.on_door_trial_toggled(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        commit_edit(&ctrl, None, toggle_door_trial);
    });
    let weak = Rc::downgrade(ctrl);
    p.on_item_door_build_chosen(move |index, build| {
        let (Some(ctrl), Ok(idx)) = (weak.upgrade(), usize::try_from(index)) else { return };
        commit_edit(&ctrl, None, |c| apply_door_build(c, idx, build));
    });
    let window = |f: fn(&mut WindowSpec)| {
        on_item(ctrl, move |c, idx| edit_object(c, idx, ObjectKind::Window, |o| f(&mut o.window)))
    };
    p.on_item_toggle_double_glazed(window(|w| w.double = !w.double));
    p.on_item_toggle_drapes_closed(window(|w| w.drapes_closed = !w.drapes_closed));
    let weak = Rc::downgrade(ctrl);
    p.on_item_drapes_chosen(move |index, drapes| {
        let (Some(ctrl), Ok(idx)) = (weak.upgrade(), usize::try_from(index)) else { return };
        let drapes = Drapes::from_index(drapes);
        commit_edit(&ctrl, None, |c| edit_object(c, idx, ObjectKind::Window, |o| o.window.drapes = drapes));
    });
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_sill_entered(move |index, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_sill_for_item(c, idx, &text));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_panel_bottom_entered(move |index, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_panel_bottom_for_item(c, idx, &text));
        });
    }
    p.on_item_panel_centre_on_ear(on_item(ctrl, apply_panel_centre_on_ear));
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_air_gap_entered(move |index, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_air_gap_for_item(c, idx, &text));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_toggle_pin(move |index| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            commit_edit(&ctrl, None, move |c| apply_pin_for_item(c, idx));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_toggle_axis_lock(move |index, axis| {
            let Some(ctrl) = weak.upgrade() else { return };
            let Ok(idx) = usize::try_from(index) else { return };
            refresh_selection_only(&ctrl, false, move |c| {
                let entry = c.axis_locks.entry(idx).or_insert((false, false));
                if axis == 0 {
                    entry.0 = !entry.0;
                } else {
                    entry.1 = !entry.1;
                }
                if !entry.0 && !entry.1 {
                    c.axis_locks.remove(&idx);
                }
            });
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_delay_live(move |index, v| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::live_edit_sub_at_item(&ctrl, idx, |t| t.delay_ms = v as f64);
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_delay_changed(move |index, v| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::finish_sub_edit_at_item(&ctrl, idx, |t| t.delay_ms = v as f64);
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_gain_live(move |index, v| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::live_edit_sub_at_item(&ctrl, idx, |t| t.gain_db = v as f64);
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_gain_changed(move |index, v| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::finish_sub_edit_at_item(&ctrl, idx, |t| t.gain_db = v as f64);
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_phase_live(move |index, v| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::live_edit_sub_at_item(&ctrl, idx, |t| t.set_phase_deg(v as f64));
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_phase_changed(move |index, v| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::finish_sub_edit_at_item(&ctrl, idx, |t| t.set_phase_deg(v as f64));
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_phase_text_entered(move |index, txt| {
            let Ok(idx) = usize::try_from(index) else { return };
            let Some(deg) = parse_phase_deg(&txt) else {
                commit_edit(&ctrl, None, |_| false);
                return;
            };
            sub_controls::edit_sub_at_item(&ctrl, idx, |t| t.set_phase_deg(deg));
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_invert_toggled(move |index, inv| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::edit_sub_at_item(&ctrl, idx, |t| t.set_phase_deg(if inv { 180.0 } else { 0.0 }));
            }
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_item_sub_reset(move |index| {
            if let Ok(idx) = usize::try_from(index) {
                sub_controls::edit_sub_at_item(&ctrl, idx, |t| *t = sph_core::sub_config::SubTune::default());
            }
        });
    }
}
