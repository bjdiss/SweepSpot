//! Per-item and multi-selection editing actions and Slint callbacks for the Room planner.

use super::selection::prepare_cards_update;
use super::{
    apply_item_move, build_selection_card_with_locks, commit_edit, item_count, item_locks, object_index,
    orientation_of, parse_len, prepare_full_patch, prepare_guides_and_markers, prepare_items_update, request_heatmap,
    schedule_save, shift_axis_locks_removed, sub_controls, Controller, UiPatch, WALL_MARGIN_M,
};
use crate::{AppWindow, Planner};
use slint::ComponentHandle;
use sph_core::planner::{Drapes, ObjectKind, RoomObject, SpeakerKind, WindowSpec};
use sph_core::room::RoomDims;
use sph_core::sub_config::parse_phase_deg;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

pub(super) fn apply_position_for_item(c: &mut Controller, idx: usize, x: &str, y: &str, z: &str, depth: &str) -> bool {
    let room = c.layout.room;
    let mirror = c.mirror_lock;
    // Typed distances are from the main room's left and front walls (a bay is not part of them).
    let (mx, my, ..) = super::main_frame(room);
    let from_left = |text: &str, cur: f64| parse_len(text, cur - mx, -mx, room.width - mx).map(|v| v + mx);
    let from_front = |text: &str, cur: f64| parse_len(text, cur - my, -my, room.length - my).map(|v| v + my);
    if let Some(k) = object_index(&c.layout, idx) {
        let o = c.layout.objects[k];
        let parsed = (
            from_left(x, o.x),
            from_front(y, o.y),
            parse_len(z, o.w, 0.1, room.width),
            parse_len(depth, o.d, 0.1, room.length),
        );
        let (Some(nx), Some(ny), Some(nw), Some(nd)) = parsed else { return false };
        let next = RoomObject { x: nx, y: ny, w: nw, d: nd, ..o }.clamped(room);
        c.layout.objects[k] = next;
        return next != o;
    }
    let (cur, cur_depth) = if idx == 0 {
        (c.layout.seat, 0.0)
    } else {
        match c.layout.speakers.get(idx - 1) {
            Some(sp) => (sp.pos, sp.depth()),
            None => return false,
        }
    };
    let max_z = room.ceiling_height_at(cur.x, cur.y);
    let parsed = (from_left(x, cur.x), from_front(y, cur.y), parse_len(z, cur.z, 0.0, room.max_height().max(max_z)));
    let (Some(nx), Some(ny), Some(nz)) = parsed else { return false };
    let ceil_at = room.ceiling_height_at(nx, ny);
    let nz = nz.clamp(WALL_MARGIN_M, (ceil_at - WALL_MARGIN_M).max(WALL_MARGIN_M));
    let before = c.layout.clone();
    if nx != cur.x || ny != cur.y {
        apply_item_move(&mut c.layout, idx, nx, ny, mirror);
    }
    let partner = if idx > 0 && mirror { c.layout.mirror_of(idx - 1) } else { None };
    if idx == 0 {
        c.layout.seat.z = nz;
    } else {
        let new_depth = if !depth.trim().is_empty() { parse_len(depth, cur_depth, 0.05, 1.5) } else { None };
        for k in std::iter::once(idx - 1).chain(partner) {
            let sp = &mut c.layout.speakers[k];
            if nz != cur.z {
                sp.pos.z = nz;
            }
            if let Some(d) = new_depth.filter(|d| *d != cur_depth) {
                sp.cabinet_m = d;
            }
        }
    }
    c.layout != before
}

pub(super) fn apply_center_for_item(c: &mut Controller, idx: usize, axis: i32) -> bool {
    let room = c.layout.room;
    let mirror = c.mirror_lock;
    // The centre of the main room (a bay is not part of it).
    let (mx, my, mw, ml) = super::main_frame(room);
    let (centre_x, centre_y) = (mx + 0.5 * mw, my + 0.5 * ml);
    if let Some(k) = object_index(&c.layout, idx) {
        let o = c.layout.objects[k];
        let (cx, cy) = o.centre();
        let (nx, ny) = if axis == 0 { (centre_x, cy) } else { (cx, centre_y) };
        let next = RoomObject { x: nx - 0.5 * o.w, y: ny - 0.5 * o.d, ..o }.clamped(room);
        c.layout.objects[k] = next;
        return next != o;
    }
    let (cur_x, cur_y) = if idx == 0 {
        (c.layout.seat.x, c.layout.seat.y)
    } else {
        match c.layout.speakers.get(idx - 1) {
            Some(sp) => (sp.pos.x, sp.pos.y),
            None => return false,
        }
    };
    let (nx, ny) = if axis == 0 { (centre_x, cur_y) } else { (cur_x, centre_y) };
    let before = c.layout.clone();
    apply_item_move(&mut c.layout, idx, nx, ny, mirror && axis != 0);
    c.layout != before
}

pub(super) fn toggle_disable_selected(c: &mut Controller) -> bool {
    let obj_indices: Vec<usize> = c.selection.items().iter().filter_map(|&i| object_index(&c.layout, i)).collect();
    let sub_indices: Vec<usize> = c
        .selection
        .items()
        .iter()
        .filter_map(|&i| {
            i.checked_sub(1).filter(|&s| s < c.layout.speakers.len() && c.layout.speakers[s].role.is_sub())
        })
        .collect();
    if obj_indices.is_empty() && sub_indices.is_empty() {
        return false;
    }
    let next_disabled = obj_indices.iter().any(|&k| !c.layout.objects[k].disabled)
        || sub_indices.iter().any(|&s| !c.layout.speakers[s].disabled);
    for k in obj_indices {
        c.layout.objects[k].disabled = next_disabled;
    }
    for s in sub_indices {
        c.layout.speakers[s].disabled = next_disabled;
    }
    true
}

pub(super) fn apply_rotate_for_item(c: &mut Controller, idx: usize) -> bool {
    let Some(k) = object_index(&c.layout, idx) else { return false };
    let o = c.layout.objects[k];
    if o.kind == ObjectKind::Door {
        // Rotating moves a door in a corner to the other wall of the corner, with the same
        // doorway width. Elsewhere it does nothing.
        let Some(next) = sph_core::openings::turned_in_corner(c.layout.room, &o) else { return false };
        c.layout.objects[k] = next;
        return true;
    }
    let (cx, cy) = o.centre();
    let next = RoomObject { x: cx - 0.5 * o.d, y: cy - 0.5 * o.w, w: o.d, d: o.w, ..o }.clamped(c.layout.room);
    c.layout.objects[k] = next;
    next != o
}

pub(super) fn apply_pin_for_item(c: &mut Controller, idx: usize) -> bool {
    match idx {
        0 => c.layout.seat_pinned = !c.layout.seat_pinned,
        i => {
            let Some(sp) = c.layout.speakers.get(i - 1) else { return false };
            let pin = !sp.pinned;
            let partner = c.layout.mirror_of(i - 1);
            for k in std::iter::once(i - 1).chain(partner) {
                c.layout.speakers[k].pinned = pin;
            }
        }
    }
    true
}

pub(super) fn apply_kind_for_item(c: &mut Controller, idx: usize, tower: bool) -> bool {
    if idx == 0 {
        return false;
    }
    let kind = if tower { SpeakerKind::Tower } else { SpeakerKind::StandMount };
    if !c.layout.speakers.get(idx - 1).is_some_and(|sp| !sp.role.is_sub() && sp.kind != kind) {
        return false;
    }
    let partner = if c.mirror_lock { c.layout.mirror_of(idx - 1) } else { None };
    for k in std::iter::once(idx - 1).chain(partner) {
        c.layout.speakers[k].kind = kind;
    }
    true
}

pub(super) fn apply_woofer_for_item(c: &mut Controller, idx: usize, text: &str) -> bool {
    if idx == 0 {
        return false;
    }
    let Some(sp) = c.layout.speakers.get(idx - 1).filter(|sp| sp.is_tower()) else { return false };
    let cur = sp.bass_z();
    let top = (c.layout.room.ceiling_height_at(sp.pos.x, sp.pos.y) - WALL_MARGIN_M).max(WALL_MARGIN_M);
    let Some(z) = parse_len(text, cur, 0.05, top) else { return false };
    if z == cur {
        return false;
    }
    let partner = if c.mirror_lock { c.layout.mirror_of(idx - 1) } else { None };
    for k in std::iter::once(idx - 1).chain(partner) {
        c.layout.speakers[k].woofer_z = z;
    }
    true
}

pub(super) fn apply_height_for_item(c: &mut Controller, idx: usize, text: &str) -> bool {
    let Some(k) = object_index(&c.layout, idx) else { return false };
    let Some(h) = parse_item_height(c.layout.room, &c.layout.objects[k], text) else { return false };
    c.layout.objects[k].h = h;
    true
}

/// The new height of `o` typed as `text` in its height field, or `None` if it does not parse or
/// is what the field shows ([`super::shown_height`]). A window's height is the top of its glass,
/// which stays 2 cm under the ceiling.
pub(super) fn parse_item_height(room: RoomDims, o: &RoomObject, text: &str) -> Option<f64> {
    if !o.kind.has_height() {
        return None;
    }
    let (lo, hi) = sph_core::planner::OBJECT_HEIGHT_RANGE_M;
    let cur = super::shown_height(room, o);
    let ceiling = room.min_ceiling_over_rect(o.x, o.y, o.x + o.w, o.y + o.d);
    let max_h = if o.kind == ObjectKind::Window { ceiling - sph_core::openings::GLASS_CEILING_GAP_M } else { ceiling };
    let h = parse_len(text, cur, lo, hi.min(max_h))?;
    ((h - cur).abs() >= 1e-9).then_some(h)
}

/// A window's sill height typed in the Properties panel: from the floor up to 10 cm under the
/// top of the glass.
pub(super) fn apply_sill_for_item(c: &mut Controller, idx: usize, text: &str) -> bool {
    let Some(k) = object_index(&c.layout, idx) else { return false };
    let o = c.layout.objects[k];
    if o.kind != ObjectKind::Window {
        return false;
    }
    let (cur, top) = sph_core::openings::window_z(c.layout.room, &o);
    let Some(sill) = parse_len(text, cur, 0.0, top - sph_core::openings::MIN_GLASS_M) else { return false };
    if (sill - cur).abs() < 1e-9 {
        return false;
    }
    c.layout.objects[k].window.sill = sill;
    true
}

pub(super) fn remove_items_in_order(ctrl: &Rc<RefCell<Controller>>, indices: Vec<usize>) {
    let (ui, patch) = {
        let mut c = ctrl.borrow_mut();
        let count = item_count(&c.layout);
        let mut valid: Vec<usize> = indices.into_iter().filter(|&i| i >= 1 && i < count).collect();
        valid.sort_unstable();
        valid.dedup();
        if valid.is_empty() {
            return;
        }
        let opt_stopped = c.cancel_optimize();
        c.stop_move_animation();
        c.banner_tip = None;
        c.ghost_curve.clear();
        let prev = c.layout.clone();
        for &idx in valid.iter().rev() {
            if let Some(k) = object_index(&c.layout, idx) {
                c.layout.objects.remove(k);
            } else {
                c.layout.speakers.remove(idx - 1);
            }
            shift_axis_locks_removed(&mut c.axis_locks, idx);
            c.selection.on_item_removed(idx);
        }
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
        if open_panel {
            ui.global::<Planner>().set_properties_open(true);
        }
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
