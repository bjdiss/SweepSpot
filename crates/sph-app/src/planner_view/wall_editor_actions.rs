//! Inspector Wall Editor actions (split wall, 45° cut corner, delete corner, exact length/angle,
//! starter polygon presets) and rotatable object actions (`angle_deg` and angled-wall snapping).

use super::wall_editor::{commit_polygon_edit, push_wall_state_only};
use super::wall_editor_paths::editable_polygon;
use super::{commit_edit, commit_room, object_index, parse_len, Controller};
use crate::Planner;
use sph_core::planner::{normalize_angle_deg, RoomObject};
use sph_core::room::{CutoutCorner, Footprint, RoomDims, RoomPolygon, MIN_POLY_EDGE_M};
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn connect_actions(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    connect_topology_actions(p, ctrl);
    connect_dimension_actions(p, ctrl);
    connect_preset_actions(p, ctrl);
    connect_object_angle_actions(p, ctrl);
}

fn connect_topology_actions(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    p.on_wall_split_edge(move |idx| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(ei) = usize::try_from(idx) else { return };
        let next = editable_polygon(ctrl.borrow().layout.room).and_then(|poly| poly.split_edge(ei));
        if let Some(poly) = next {
            {
                let mut c = ctrl.borrow_mut();
                c.wall_edit.selected_vert = Some(ei + 1);
                c.wall_edit.selected_edge = None;
            }
            commit_polygon_edit(&ctrl, poly);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_cut_corner(move |idx, leg_text| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(vi) = usize::try_from(idx) else { return };
        let (leg, next) = {
            let c = ctrl.borrow();
            let leg = parse_len(leg_text.as_str(), c.wall_edit.cut_leg_m, MIN_POLY_EDGE_M, 6.0)
                .unwrap_or(c.wall_edit.cut_leg_m);
            (leg, editable_polygon(c.layout.room).and_then(|poly| poly.cut_corner(vi, leg)))
        };
        if let Some(poly) = next {
            {
                let mut c = ctrl.borrow_mut();
                c.wall_edit.cut_leg_m = leg;
                c.wall_edit.selected_vert = None;
                c.wall_edit.selected_edge = Some(vi);
            }
            commit_polygon_edit(&ctrl, poly);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_delete_vert(move |idx| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(vi) = usize::try_from(idx) else { return };
        let next = editable_polygon(ctrl.borrow().layout.room).and_then(|poly| poly.delete_vertex(vi));
        if let Some(poly) = next {
            {
                let mut c = ctrl.borrow_mut();
                c.wall_edit.selected_vert = None;
                c.wall_edit.selected_edge = None;
            }
            commit_polygon_edit(&ctrl, poly);
        }
    });
}

fn connect_dimension_actions(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    p.on_wall_edge_len_entered(move |text| {
        let Some(ctrl) = weak.upgrade() else { return };
        let next = {
            let c = ctrl.borrow();
            c.wall_edit.selected_edge.zip(editable_polygon(c.layout.room)).and_then(|(i, q)| {
                let len = parse_len(text.as_str(), q.edge_len(i), MIN_POLY_EDGE_M, 15.0)?;
                q.set_edge_length(i, len)
            })
        };
        if let Some(poly) = next {
            commit_polygon_edit(&ctrl, poly);
        } else {
            push_wall_state_only(&ctrl);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_edge_angle_entered(move |text| {
        let Some(ctrl) = weak.upgrade() else { return };
        let deg = text.trim().trim_end_matches('°').parse::<f64>().ok().filter(|v| v.is_finite());
        let next = deg.and_then(|d| {
            let c = ctrl.borrow();
            c.wall_edit.selected_edge.zip(editable_polygon(c.layout.room)).and_then(|(i, q)| q.set_edge_angle(i, d))
        });
        if let Some(poly) = next {
            commit_polygon_edit(&ctrl, poly);
        } else {
            push_wall_state_only(&ctrl);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_edge_angle_picked(move |deg| {
        let Some(ctrl) = weak.upgrade() else { return };
        let next = {
            let c = ctrl.borrow();
            c.wall_edit
                .selected_edge
                .zip(editable_polygon(c.layout.room))
                .and_then(|(i, q)| q.set_edge_angle(i, deg as f64))
        };
        if let Some(poly) = next {
            commit_polygon_edit(&ctrl, poly);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_vert_pos_entered(move |x_text, y_text| {
        let Some(ctrl) = weak.upgrade() else { return };
        let next = {
            let c = ctrl.borrow();
            c.wall_edit.selected_vert.zip(editable_polygon(c.layout.room)).and_then(|(vi, q)| {
                let cur = q.as_slice().get(vi).copied()?;
                let nx = parse_len(x_text.as_str(), cur[0], -2.0, 15.0)?;
                let ny = parse_len(y_text.as_str(), cur[1], -2.0, 15.0)?;
                q.move_vertex(vi, nx, ny)
            })
        };
        if let Some(poly) = next {
            commit_polygon_edit(&ctrl, poly);
        } else {
            push_wall_state_only(&ctrl);
        }
    });
}

/// Compute a 45° chamfer polygon on outer corner `corner` without discarding the origin shift.
pub(super) fn quick_corner_cut_poly(room: RoomDims, corner: CutoutCorner, leg_m: f64) -> Option<RoomPolygon> {
    let base = room.to_polygon();
    let Footprint::Polygon(poly) = base.footprint else { return None };
    let target = match corner {
        CutoutCorner::FrontLeft => [0.0, 0.0],
        CutoutCorner::FrontRight => [base.width, 0.0],
        CutoutCorner::BackLeft => [0.0, base.length],
        CutoutCorner::BackRight => [base.width, base.length],
    };
    let (vi, _) = poly.as_slice().iter().enumerate().min_by(|(_, a), (_, b)| {
        let da = (a[0] - target[0]).powi(2) + (a[1] - target[1]).powi(2);
        let db = (b[0] - target[0]).powi(2) + (b[1] - target[1]).powi(2);
        da.total_cmp(&db)
    })?;
    poly.cut_corner(vi, leg_m)
}

fn connect_preset_actions(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    p.on_wall_quick_corner_cut(move |corner_idx, leg_text| {
        let Some(ctrl) = weak.upgrade() else { return };
        let corner = CutoutCorner::from_index(corner_idx.clamp(0, 3) as usize);
        let (leg, next) = {
            let c = ctrl.borrow();
            let leg = parse_len(leg_text.as_str(), c.wall_edit.cut_leg_m, MIN_POLY_EDGE_M, 6.0)
                .unwrap_or(c.wall_edit.cut_leg_m);
            (leg, quick_corner_cut_poly(c.layout.room, corner, leg))
        };
        if let Some(poly) = next {
            {
                let mut c = ctrl.borrow_mut();
                c.wall_edit.cut_leg_m = leg;
                c.wall_edit.selected_vert = None;
                c.wall_edit.selected_edge = None;
            }
            commit_polygon_edit(&ctrl, poly);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_preset_picked(move |preset| {
        let Some(ctrl) = weak.upgrade() else { return };
        let next_poly = {
            let c = ctrl.borrow();
            let r = c.layout.room;
            let leg = (0.20 * r.width.min(r.length)).clamp(0.50, 1.40);
            match preset {
                0 => RoomPolygon::chamfer_rect(r.width, r.length, [leg, 0.0, 0.0, 0.0]),
                1 => RoomPolygon::chamfer_rect(r.width, r.length, [leg, leg, 0.0, 0.0]),
                2 => RoomPolygon::chamfer_rect(r.width, r.length, [leg, leg, leg, leg]),
                3 => RoomPolygon::splayed_rect(r.width, r.length, (0.14 * r.width).clamp(0.30, 1.0)),
                _ => None,
            }
        };
        if let Some(poly) = next_poly {
            {
                let mut c = ctrl.borrow_mut();
                c.wall_edit.active = true;
                c.wall_edit.selected_vert = None;
                c.wall_edit.selected_edge = None;
            }
            commit_polygon_edit(&ctrl, poly);
        }
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_reset_rect(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        let next = {
            let mut c = ctrl.borrow_mut();
            c.wall_edit.selected_vert = None;
            c.wall_edit.selected_edge = None;
            let mut r = c.layout.room;
            r.extra_notches = [None; 4];
            r.bay = None;
            r.extra_bays = [None; 4];
            r.with_footprint(Footprint::Rectangle).normalized()
        };
        commit_room(&ctrl, Some(next));
    });
}

fn connect_object_angle_actions(p: &Planner<'_>, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    p.on_item_angle_entered(move |idx, text| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(i) = usize::try_from(idx) else { return };
        let Some(deg) = text.trim().trim_end_matches('°').parse::<f64>().ok().filter(|v| v.is_finite()) else {
            return;
        };
        commit_edit(&ctrl, None, move |c| apply_object_angle(c, i, deg));
    });

    let weak = Rc::downgrade(ctrl);
    p.on_item_angle_picked(move |idx, deg| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(i) = usize::try_from(idx) else { return };
        commit_edit(&ctrl, None, move |c| apply_object_angle(c, i, deg as f64));
    });

    let weak = Rc::downgrade(ctrl);
    p.on_item_snap_wall(move |idx| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Ok(i) = usize::try_from(idx) else { return };
        commit_edit(&ctrl, None, move |c| {
            let Some(k) = object_index(&c.layout, i) else { return false };
            let o = c.layout.objects[k];
            let Some(snapped) = o.snap_to_angled_wall(c.layout.room, f64::INFINITY) else { return false };
            c.layout.objects[k] = snapped;
            snapped != o
        });
    });
}

pub(super) fn apply_object_angle(c: &mut Controller, idx: usize, deg: f64) -> bool {
    let Some(k) = object_index(&c.layout, idx) else { return false };
    let o = c.layout.objects[k];
    let norm = normalize_angle_deg(deg);
    let next = RoomObject { angle_deg: norm, ..o }.clamped(c.layout.room);
    c.layout.objects[k] = next;
    next != o
}
