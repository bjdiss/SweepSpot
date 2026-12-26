//! Interactive Wall Editor controller state, polygon synchronization, and live vertex/edge drag
//! callbacks.

use super::wall_editor_paths::{
    build_wall_models, editable_polygon, room_floor_path, room_front_accent_path, room_grid_paths,
};
use super::{
    prepare_full_patch, prepare_resize_preview_patch, request_heatmap, schedule_ghost_clear, schedule_save, sync_model,
    Controller, UiPatch, GHOST_CLEAR_MS,
};
use crate::Planner;
use slint::{ComponentHandle, SharedString};
use sph_core::planner::Layout;
use sph_core::room::{RoomDims, RoomPolygon};
use sph_core::units;
use std::cell::RefCell;
use std::rc::Rc;

/// Interactive state for the on-canvas Wall Editor.
#[derive(Clone, Debug)]
pub(super) struct WallEditState {
    pub(super) active: bool,
    pub(super) snap_angle: bool,
    pub(super) selected_vert: Option<usize>,
    pub(super) selected_edge: Option<usize>,
    pub(super) cut_leg_m: f64,
    pub(super) drag_start_layout: Option<Layout>,
    pub(super) drag_start_poly: Option<RoomPolygon>,
    pub(super) snap_guide: Option<[f64; 4]>,
    pub(super) drag_pill: Option<(String, f64, f64)>,
}

impl Default for WallEditState {
    fn default() -> Self {
        Self {
            active: false,
            snap_angle: true,
            selected_vert: None,
            selected_edge: None,
            cut_leg_m: 0.80,
            drag_start_layout: None,
            drag_start_poly: None,
            snap_guide: None,
            drag_pill: None,
        }
    }
}

impl WallEditState {
    pub(super) fn clear_drag(&mut self) {
        self.drag_start_layout = None;
        self.drag_start_poly = None;
        self.snap_guide = None;
        self.drag_pill = None;
    }

    pub(super) fn clamp_selection(&mut self, room: RoomDims) {
        let n = editable_polygon(room).map_or(0, |p| p.len());
        if self.selected_vert.is_some_and(|i| i >= n) {
            self.selected_vert = None;
        }
        if self.selected_edge.is_some_and(|i| i >= n) {
            self.selected_edge = None;
        }
    }
}

/// Push polygon paths and interactive Wall Editor models/fields to the `Planner` global.
pub(super) fn push_wall_editor(p: &Planner<'_>, r: RoomDims, st: &WallEditState) {
    let is_poly = r.is_polygon();
    p.set_is_polygon_room(is_poly);
    if is_poly {
        let (minor, major) = room_grid_paths(r, units::imperial());
        p.set_room_floor_path(room_floor_path(r).into());
        p.set_room_grid_minor_path(minor.into());
        p.set_room_grid_major_path(major.into());
        p.set_room_front_accent_path(room_front_accent_path(r).into());
    } else {
        p.set_room_floor_path(SharedString::default());
        p.set_room_grid_minor_path(SharedString::default());
        p.set_room_grid_major_path(SharedString::default());
        p.set_room_front_accent_path(SharedString::default());
    }
    p.set_wall_edit_mode(st.active);
    p.set_wall_snap_angle(st.snap_angle);
    p.set_wall_cut_leg_text(units::field(st.cut_leg_m).into());

    if st.active || is_poly {
        let (verts, edges) = build_wall_models(r, st.selected_vert, st.selected_edge);
        sync_model(p.get_wall_verts(), |m| p.set_wall_verts(m), verts);
        sync_model(p.get_wall_edges(), |m| p.set_wall_edges(m), edges);
    } else {
        sync_model(p.get_wall_verts(), |m| p.set_wall_verts(m), Vec::new());
        sync_model(p.get_wall_edges(), |m| p.set_wall_edges(m), Vec::new());
    }
    push_wall_selection_fields(p, r, st);
    push_wall_drag_feedback(p, st);
}

fn push_wall_selection_fields(p: &Planner<'_>, r: RoomDims, st: &WallEditState) {
    p.set_wall_selected_vert(st.selected_vert.map_or(-1, |i| i as i32));
    p.set_wall_selected_edge(st.selected_edge.map_or(-1, |i| i as i32));
    let poly = editable_polygon(r);
    if let (Some(poly), Some(ei)) = (poly, st.selected_edge.filter(|&i| poly.is_some_and(|q| i < q.len()))) {
        let len = poly.edge_len(ei);
        let ang = poly.edge_angle_deg(ei);
        p.set_wall_edge_len_text(units::field(len).into());
        p.set_wall_edge_angle_text(format!("{ang:.0}").into());
        p.set_wall_edge_angle_deg(ang as f32);
        p.set_wall_edge_can_split(poly.split_edge(ei).is_some());
    } else {
        p.set_wall_edge_len_text(SharedString::default());
        p.set_wall_edge_angle_text(SharedString::default());
        p.set_wall_edge_angle_deg(0.0);
        p.set_wall_edge_can_split(false);
    }
    if let (Some(poly), Some(vi)) = (poly, st.selected_vert.filter(|&i| poly.is_some_and(|q| i < q.len()))) {
        let pt = poly.as_slice()[vi];
        let ang = poly.vertex_angle_deg(vi);
        p.set_wall_vert_x_text(units::field(pt[0]).into());
        p.set_wall_vert_y_text(units::field(pt[1]).into());
        p.set_wall_vert_angle_text(format!("{ang:.0}°").into());
        p.set_wall_vert_can_cut(poly.cut_corner(vi, st.cut_leg_m).is_some());
        p.set_wall_vert_can_delete(poly.delete_vertex(vi).is_some());
    } else {
        p.set_wall_vert_x_text(SharedString::default());
        p.set_wall_vert_y_text(SharedString::default());
        p.set_wall_vert_angle_text(SharedString::default());
        p.set_wall_vert_can_cut(false);
        p.set_wall_vert_can_delete(false);
    }
}

fn push_wall_drag_feedback(p: &Planner<'_>, st: &WallEditState) {
    if let Some([x1, y1, x2, y2]) = st.snap_guide {
        p.set_wall_snap_guide_active(true);
        p.set_wall_snap_x1(x1 as f32);
        p.set_wall_snap_y1(y1 as f32);
        p.set_wall_snap_x2(x2 as f32);
        p.set_wall_snap_y2(y2 as f32);
    } else {
        p.set_wall_snap_guide_active(false);
    }
    if let Some((text, px, py)) = &st.drag_pill {
        p.set_wall_drag_pill(text.clone().into());
        p.set_wall_drag_pill_x(*px as f32);
        p.set_wall_drag_pill_y(*py as f32);
    } else {
        p.set_wall_drag_pill(SharedString::default());
    }
}

pub(super) fn push_wall_state_only(ctrl: &Rc<RefCell<Controller>>) {
    let (ui, room, st) = {
        let mut c = ctrl.borrow_mut();
        let room = c.layout.room;
        c.wall_edit.clamp_selection(room);
        (c.ui.upgrade(), room, c.wall_edit.clone())
    };
    if let Some(ui) = ui {
        push_wall_editor(&ui.global::<Planner>(), room, &st);
    }
}

pub(super) fn clear_wall_selection(ctrl: &Rc<RefCell<Controller>>) {
    let needs_push = {
        let mut c = ctrl.borrow_mut();
        if c.wall_edit.selected_vert.is_some() || c.wall_edit.selected_edge.is_some() {
            c.wall_edit.selected_vert = None;
            c.wall_edit.selected_edge = None;
            true
        } else {
            false
        }
    };
    if needs_push {
        push_wall_state_only(ctrl);
    }
}

/// Apply a polygon edit cleanly as a single undoable room change (preserving contents on origin shift).
pub(super) fn commit_polygon_edit(ctrl: &Rc<RefCell<Controller>>, poly: RoomPolygon) -> bool {
    let parsed = ctrl.borrow().layout.room.with_polygon_shifted(poly);
    let Some((next_room, dx, dy)) = parsed else {
        return false;
    };
    commit_room_with_shift_xy(ctrl, next_room, dx, dy);
    true
}

fn commit_room_with_shift_xy(ctrl: &Rc<RefCell<Controller>>, dims: RoomDims, shift_dx: f64, shift_dy: f64) {
    let (ui, patch, changed) = {
        let mut c = ctrl.borrow_mut();
        if dims == c.layout.room {
            c.wall_edit.clamp_selection(dims);
            let st = c.wall_edit.clone();
            if let Some(ui) = c.ui.upgrade() {
                push_wall_editor(&ui.global::<Planner>(), dims, &st);
            }
            return;
        }
        let opt_stopped = c.cancel_optimize();
        c.stop_move_animation();
        c.banner_tip = None;
        c.ghost_curve.clear();
        let prev = c.layout.clone();
        if shift_dx.abs() > 1e-9 || shift_dy.abs() > 1e-9 {
            c.layout.shift_contents(prev.room, shift_dx, shift_dy);
        }
        c.layout.room = dims;
        c.layout.clamp_into_room();
        c.wall_edit.clamp_selection(dims);
        c.push_undo_step(prev);
        c.run_analyze();
        let mut patch = prepare_full_patch(&mut c, true);
        if opt_stopped {
            patch.optimizing = Some(false);
        }
        (c.ui.upgrade(), patch, true)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    if changed {
        request_heatmap(ctrl, false, true);
        schedule_save(ctrl);
    }
}

fn finish_wall_drag(ctrl: &Rc<RefCell<Controller>>) {
    let (ui, patch, changed) = {
        let mut c = ctrl.borrow_mut();
        let start = c.wall_edit.drag_start_layout.take();
        c.wall_edit.clear_drag();
        let room = c.layout.room;
        c.wall_edit.clamp_selection(room);
        let changed = start.as_ref().is_some_and(|s| *s != c.layout);
        let patch = if let Some(prev) = start {
            if changed {
                c.push_undo_step(prev);
                c.run_analyze();
                prepare_full_patch(&mut c, true)
            } else {
                let mut p = UiPatch::empty();
                p.history = Some((c.undo.can_undo(), c.undo.can_redo()));
                p.wall_editor = Some((c.layout.room, c.wall_edit.clone()));
                p
            }
        } else {
            let mut p = UiPatch::empty();
            p.wall_editor = Some((c.layout.room, c.wall_edit.clone()));
            p
        };
        (c.ui.upgrade(), patch, changed)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    if changed {
        request_heatmap(ctrl, false, true);
        schedule_save(ctrl);
    }
    schedule_ghost_clear(ctrl, GHOST_CLEAR_MS);
}

fn apply_live_drag_poly(
    c: &mut Controller,
    next_poly: RoomPolygon,
    pill: Option<(String, f64, f64)>,
    guide: Option<[f64; 4]>,
) -> Option<UiPatch> {
    let start_layout = c.wall_edit.drag_start_layout.as_ref()?.clone();
    let (next_room, dx, dy) = start_layout.room.with_polygon_shifted(next_poly)?;
    let opt_stopped = c.cancel_optimize();
    c.stop_move_animation();
    c.ghost_timer.stop();
    c.banner_tip = None;
    c.layout = start_layout;
    if dx.abs() > 1e-9 || dy.abs() > 1e-9 {
        let prev_room = c.layout.room;
        c.layout.shift_contents(prev_room, dx, dy);
    }
    c.layout.room = next_room;
    c.layout.clamp_into_room();
    c.wall_edit.snap_guide = guide.map(|[x1, y1, x2, y2]| [x1 + dx, y1 + dy, x2 + dx, y2 + dy]);
    c.wall_edit.drag_pill = pill.map(|(t, x, y)| (t, x + dx, y + dy));
    let mut patch = prepare_resize_preview_patch(c);
    patch.wall_editor = Some((c.layout.room, c.wall_edit.clone()));
    if opt_stopped {
        patch.optimizing = Some(false);
    }
    Some(patch)
}

/// Wire all interactive Wall Editor and rotatable-object callbacks on `Planner`.
pub(super) fn connect(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    connect_wall_toggle_and_select(p, ctrl);
    connect_wall_drag_callbacks(p, ctrl);
    super::wall_editor_actions::connect_actions(p, ctrl);
}

fn connect_wall_toggle_and_select(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    p.on_wall_edit_toggled(move |on| {
        let Some(ctrl) = weak.upgrade() else { return };
        let finalized_patch = {
            let mut c = ctrl.borrow_mut();
            let had_drag = c.wall_edit.drag_start_layout.take();
            c.wall_edit.active = on;
            c.wall_edit.clear_drag();
            if !on {
                c.wall_edit.selected_vert = None;
                c.wall_edit.selected_edge = None;
            } else {
                let room = c.layout.room;
                c.wall_edit.clamp_selection(room);
            }
            if let Some(start_layout) = had_drag {
                if start_layout != c.layout {
                    c.undo.push(start_layout);
                }
                c.run_analyze();
                let mut patch = prepare_full_patch(&mut c, true);
                patch.wall_editor = Some((c.layout.room, c.wall_edit.clone()));
                Some((c.ui.upgrade(), patch))
            } else {
                None
            }
        };
        if let Some((ui, patch)) = finalized_patch {
            if let Some(ui) = ui {
                patch.apply(&ui);
            }
            request_heatmap(&ctrl, false, true);
            schedule_save(&ctrl);
        } else {
            push_wall_state_only(&ctrl);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_snap_toggled(move |on| {
        let Some(ctrl) = weak.upgrade() else { return };
        ctrl.borrow_mut().wall_edit.snap_angle = on;
        push_wall_state_only(&ctrl);
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_vert_clicked(move |idx| {
        let Some(ctrl) = weak.upgrade() else { return };
        {
            let mut c = ctrl.borrow_mut();
            c.wall_edit.selected_vert = usize::try_from(idx).ok();
            c.wall_edit.selected_edge = None;
        }
        push_wall_state_only(&ctrl);
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_edge_clicked(move |idx| {
        let Some(ctrl) = weak.upgrade() else { return };
        {
            let mut c = ctrl.borrow_mut();
            c.wall_edit.selected_edge = usize::try_from(idx).ok();
            c.wall_edit.selected_vert = None;
        }
        push_wall_state_only(&ctrl);
    });
}

fn connect_wall_drag_callbacks(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    p.on_wall_vert_dragged(move |idx, dx_m, dy_m, free_angle| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(vi) = usize::try_from(idx) else { return };
        if !dx_m.is_finite() || !dy_m.is_finite() {
            return;
        }
        let (ui, patch) = {
            let mut c = ctrl.borrow_mut();
            if c.wall_edit.drag_start_layout.is_none() {
                let Some(base_poly) = editable_polygon(c.layout.room) else { return };
                c.wall_edit.drag_start_layout = Some(c.layout.clone());
                c.wall_edit.drag_start_poly = Some(base_poly);
                c.ghost_curve = c.current_curve.clone();
            }
            c.wall_edit.selected_vert = Some(vi);
            c.wall_edit.selected_edge = None;
            let Some(start_poly) = c.wall_edit.drag_start_poly else { return };
            if vi >= start_poly.len() {
                return;
            }
            let start_pt = start_poly.as_slice()[vi];
            let step = if units::imperial() { 0.0254 } else { 0.05 };
            let snap = start_poly.snap_vertex(
                vi,
                start_pt[0] + dx_m as f64,
                start_pt[1] + dy_m as f64,
                step,
                c.wall_edit.snap_angle && !free_angle,
            );
            let Some(next_poly) = start_poly.move_vertex(vi, snap.x, snap.y) else { return };
            let n = next_poly.len();
            let l_prev = next_poly.edge_len((vi + n - 1) % n);
            let l_next = next_poly.edge_len(vi);
            let ang = next_poly.vertex_angle_deg(vi);
            let pill_text = if let Some(sd) = snap.snapped_deg {
                format!("{} · {} · snap {sd:.0}° ({ang:.0}°)", units::len(l_prev), units::len(l_next))
            } else {
                format!("{} · {} · {ang:.0}°", units::len(l_prev), units::len(l_next))
            };
            let patch = apply_live_drag_poly(&mut c, next_poly, Some((pill_text, snap.x, snap.y)), snap.guide);
            (c.ui.upgrade(), patch)
        };
        if let (Some(ui), Some(patch)) = (ui, patch) {
            patch.apply(&ui);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_vert_drag_done(move || {
        if let Some(ctrl) = weak.upgrade() {
            finish_wall_drag(&ctrl);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_edge_dragged(move |idx, delta_out_m| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(ei) = usize::try_from(idx) else { return };
        if !delta_out_m.is_finite() {
            return;
        }
        let (ui, patch) = {
            let mut c = ctrl.borrow_mut();
            if c.wall_edit.drag_start_layout.is_none() {
                let Some(base_poly) = editable_polygon(c.layout.room) else { return };
                c.wall_edit.drag_start_layout = Some(c.layout.clone());
                c.wall_edit.drag_start_poly = Some(base_poly);
                c.ghost_curve = c.current_curve.clone();
            }
            c.wall_edit.selected_edge = Some(ei);
            c.wall_edit.selected_vert = None;
            let Some(start_poly) = c.wall_edit.drag_start_poly else { return };
            let step = if units::imperial() { 0.0254 } else { 0.05 };
            let snapped_d = (delta_out_m as f64 / step).round() * step;
            let Some(next_poly) = start_poly.move_edge(ei, snapped_d) else { return };
            let pts = next_poly.as_slice();
            let n = pts.len();
            let (a, b) = (pts[ei], pts[(ei + 1) % n]);
            let pill_text =
                format!("Wall {} · {:.0}°", units::len(next_poly.edge_len(ei)), next_poly.edge_angle_deg(ei));
            let patch = apply_live_drag_poly(
                &mut c,
                next_poly,
                Some((pill_text, 0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]))),
                None,
            );
            (c.ui.upgrade(), patch)
        };
        if let (Some(ui), Some(patch)) = (ui, patch) {
            patch.apply(&ui);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_edge_drag_done(move || {
        if let Some(ctrl) = weak.upgrade() {
            finish_wall_drag(&ctrl);
        }
    });
}
