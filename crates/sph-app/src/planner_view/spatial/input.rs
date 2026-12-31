use super::*;

pub(super) struct Drag {
    at: Vec2,
    projection: Projection,
    camera: Camera,
    action: i32,
    item: Option<(usize, Point3)>,
    moved: bool,
}

fn position(layout: &Layout, idx: usize) -> Option<Point3> {
    if idx == 0 {
        return Some(layout.seat);
    }
    if let Some(sp) = layout.speakers.get(idx - 1) {
        return Some(sp.pos);
    }
    let o = &layout.objects[object_index(layout, idx)?];
    let (x, y) = o.centre();
    Some(Point3::new(x, y, o.h))
}

fn snap_step(base: f64, d: f32, locked: bool) -> f64 {
    let step = if units::imperial() { 0.0127 } else { 0.01 };
    if locked || d == 0. {
        base
    } else {
        ((base + d as f64) / step).round() * step
    }
}

fn xy_target(c: &Controller, idx: usize, start: Point3, delta: Vec3) -> (f32, f32) {
    let (lx, ly) = item_locks(&c.axis_locks, idx);
    (snap_step(start.x, delta.x, lx) as f32, snap_step(start.y, delta.y, ly) as f32)
}

/// Apply a vertical drag delta rigidly across the dragged seat/speaker and either all unpinned
/// selected seat/speakers (in multi-selection) or its mirror partner, starting from
/// `drag_start_layout` so repeated drag ticks never ratchet or lose relative heights.
pub(in crate::planner_view) fn apply_height_drag(c: &mut Controller, idx: usize, start_z: f64, delta_z: f32) -> bool {
    if idx > c.layout.speakers.len() {
        return false;
    }
    let base = c.drag_start_layout.clone().unwrap_or_else(|| c.layout.clone());
    if idx > base.speakers.len() {
        return false;
    }
    let selected = c.selection.items();
    let multi = selected.len() > 1 && selected.contains(&idx);
    let mut targets = Vec::new();
    let mut push_unique = |i: usize| {
        if i <= base.speakers.len() && !targets.contains(&i) {
            targets.push(i);
        }
    };
    if multi {
        for &i in selected {
            if i <= base.speakers.len() && !group_tools::stays_pinned(&base, selected, Some(idx), i) {
                push_unique(i);
                if i > 0 && c.mirror_lock {
                    if let Some(p) = base.mirror_of(i - 1) {
                        if !group_tools::stays_pinned(&base, selected, Some(idx), 1 + p) {
                            push_unique(1 + p);
                        }
                    }
                }
            }
        }
    } else {
        push_unique(idx);
        if idx > 0 && c.mirror_lock {
            if let Some(p) = base.mirror_of(idx - 1) {
                push_unique(1 + p);
            }
        }
    }
    if targets.is_empty() {
        return false;
    }
    let want_dz = snap_step(start_z, delta_z, false) - start_z;
    let mut lo_dz = f64::NEG_INFINITY;
    let mut hi_dz = f64::INFINITY;
    for &i in &targets {
        let base_z = if i == 0 { base.seat.z } else { base.speakers[i - 1].pos.z };
        let (x, y) = if i == 0 {
            (c.layout.seat.x, c.layout.seat.y)
        } else {
            (c.layout.speakers[i - 1].pos.x, c.layout.speakers[i - 1].pos.y)
        };
        let ceil = c.layout.room.ceiling_height_at(x, y);
        let mut low = WALL_MARGIN_M;
        let mut high = (ceil - WALL_MARGIN_M).max(low);
        if i > 0 {
            let (below, above) = interior::driver_clearances(&c.layout.speakers[i - 1]);
            low = low.max(below.min(base_z));
            high = high.min((ceil - above).max(base_z));
        }
        lo_dz = lo_dz.max(low.min(high) - base_z);
        hi_dz = hi_dz.min(high - base_z);
    }
    let dz = if lo_dz <= hi_dz { want_dz.clamp(lo_dz, hi_dz) } else { 0.0 };
    let mut changed = false;
    for i in targets {
        if i == 0 {
            let nz = base.seat.z + dz;
            if (c.layout.seat.z - nz).abs() > 1e-9 {
                c.layout.seat.z = nz;
                changed = true;
            }
        } else {
            let bsp = &base.speakers[i - 1];
            let sp = &mut c.layout.speakers[i - 1];
            let nz = bsp.pos.z + dz;
            if (sp.pos.z - nz).abs() > 1e-9 {
                sp.pos.z = nz;
                if bsp.is_tower() && bsp.woofer_z.is_finite() && bsp.woofer_z > 0.0 {
                    sp.woofer_z = (bsp.woofer_z + dz).clamp(0.05, nz.max(0.05));
                }
                changed = true;
            }
        }
    }
    changed
}

fn begin(ui: &AppWindow, state: &mut State, pos: Vec2, action: i32, c: &Rc<RefCell<Controller>>) -> bool {
    let Some(mesh) = &state.mesh else { return false };
    let v = ui.global::<RoomView>();
    let p = ui.global::<Planner>();
    let hit = state
        .tags
        .iter()
        .rev()
        .find(|t| t.item >= 0 && (t.x - pos.x).abs() < 17. && (t.y - pos.y).abs() < 10.)
        .map(|t| t.item as usize)
        .or_else(|| {
            let seat = mesh.projection.screen(point(c.borrow().layout.seat)).truncate();
            (mesh.projection.side && seat.distance(pos) <= 8.).then_some(0)
        })
        .or_else(|| mesh.pick(pos));
    let mut item = None;
    if let Some(i) = hit.filter(|_| action != 1) {
        v.set_path_row(-1);
        if action == 2 {
            p.invoke_item_toggle_select(i as i32);
            return true;
        }
        p.invoke_item_pressed(i as i32);
        item = position(&c.borrow().layout, i).map(|p| (i, p));
    }
    state.drag = Some(Drag {
        at: pos,
        projection: mesh.projection,
        camera: state.cameras[usize::from(mesh.projection.side)],
        action,
        item,
        moved: false,
    });
    true
}

fn motion(ui: &AppWindow, state: &mut State, pos: Vec2, c: &Rc<RefCell<Controller>>) -> bool {
    let Some(drag) = &mut state.drag else { return false };
    let pixels = pos - drag.at;
    if !drag.moved && pixels.length() < 3. {
        return false;
    }
    drag.moved = true;
    let projection = drag.projection;
    if let Some((idx, start)) = drag.item {
        if idx >= item_count(&c.borrow().layout) {
            return false;
        }
        let delta = projection.delta(pixels, drag.action == 3);
        let (x, y) = xy_target(&c.borrow(), idx, start, delta);
        let want_z = delta.z != 0. || drag.action == 3 || projection.side;
        let z_changed = if want_z { apply_height_drag(&mut c.borrow_mut(), idx, start.z, delta.z) } else { false };
        ui.global::<Planner>().invoke_item_moved(idx as i32, x, y);
        if z_changed {
            let (ui_opt, patch, schedule_trailing) = {
                let mut ctrl = c.borrow_mut();
                let ui_opt = ctrl.ui.upgrade();
                let mut p = UiPatch::empty();
                p.items_update = Some(prepare_items_update(&mut ctrl));
                p.orientation = Some(orientation_of(&ctrl.layout));
                let do_analyze = ctrl.last_drag_analyze.elapsed() >= Duration::from_millis(DRAG_ANALYZE_MS);
                if do_analyze {
                    ctrl.drag_analyze_timer.stop();
                    drag::fill_drag_analysis_patch(&mut ctrl, ui_opt.as_ref(), &mut p);
                } else {
                    p.selection_card = Some(build_selection_card_with_locks(
                        &ctrl.layout,
                        &ctrl.analysis,
                        ctrl.selection.primary(),
                        ctrl.mirror_lock,
                        &ctrl.axis_locks,
                    ));
                    p.cards_update = Some(selection::prepare_cards_update(&mut ctrl));
                }
                (ui_opt, Some(p), !do_analyze)
            };
            if let (Some(u), Some(p)) = (ui_opt, patch) {
                p.apply(&u);
            }
            if schedule_trailing {
                drag::schedule_trailing_analyze(c);
            }
        }
        let at = position(&c.borrow().layout, idx);
        if let Some(at) = at {
            ui.global::<RoomView>().set_coordinates(coords(at).into());
        }
    } else {
        let camera = &mut state.cameras[usize::from(projection.side)];
        if projection.side || drag.action == 1 {
            camera.pan = drag.camera.pan + pixels;
        } else {
            camera.yaw = drag.camera.yaw - pixels.x * 0.009;
            camera.tilt = (drag.camera.tilt + pixels.y * 0.007).clamp(0.18, 1.42);
        }
    }
    true
}

enum EndAction {
    None,
    ReleaseItem(i32),
    BackgroundClick,
}

impl EndAction {
    fn dispatch(self, ui: &AppWindow) {
        let p = ui.global::<Planner>();
        let v = ui.global::<RoomView>();
        match self {
            EndAction::None => {}
            EndAction::ReleaseItem(idx) => p.invoke_item_released(idx, f32::NAN, f32::NAN),
            EndAction::BackgroundClick => {
                v.set_path_row(-1);
                p.invoke_background_clicked();
            }
        }
    }
}

fn end(ui: &AppWindow, state: &mut State) -> (bool, EndAction) {
    let Some(drag) = state.drag.take() else { return (false, EndAction::None) };
    ui.global::<RoomView>().set_coordinates("".into());
    let act = if let Some((idx, _)) = drag.item {
        EndAction::ReleaseItem(idx as i32)
    } else if drag.action == 0 && !drag.moved {
        EndAction::BackgroundClick
    } else {
        EndAction::None
    };
    (true, act)
}

pub(super) fn connect(ui: &AppWindow, state: Rc<RefCell<State>>) {
    let v = ui.global::<RoomView>();
    let weak = ui.as_weak();
    let shared = state.clone();
    v.on_pointer(move |kind, x, y, action| {
        let Some(ui) = weak.upgrade() else { return };
        let pos = vec2(x, y);
        let (changed, end_act) = if kind == 0 {
            // End any active drag outside the RefCell borrow so EndAction::ReleaseItem runs
            // drag::finish (and pushes undo) before begin() overwrites drag_start_layout.
            let prev_end = {
                let mut state = shared.borrow_mut();
                state.drag.is_some().then(|| end(&ui, &mut state))
            };
            let prev_changed = if let Some((ch, act)) = prev_end {
                act.dispatch(&ui);
                ch
            } else {
                false
            };
            let mut state = shared.borrow_mut();
            let mut changed = false;
            with_active(|c| changed = begin(&ui, &mut state, pos, action, &c));
            (changed || prev_changed, EndAction::None)
        } else {
            let mut state = shared.borrow_mut();
            let mut changed = false;
            let mut end_act = EndAction::None;
            with_active(|c| match kind {
                1 => changed = motion(&ui, &mut state, pos, &c),
                _ => {
                    let (ch, act) = end(&ui, &mut state);
                    changed = ch;
                    end_act = act;
                }
            });
            (changed, end_act)
        };
        end_act.dispatch(&ui);
        if changed {
            ui.window().request_redraw();
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    v.on_view_changed(move || {
        if let Some(ui) = weak.upgrade() {
            let (_, end_act) = end(&ui, &mut shared.borrow_mut());
            end_act.dispatch(&ui);
            // Wall Editor operates in 2D Plan only; exit it cleanly when switching to 3D/Side.
            if ui.global::<RoomView>().get_mode() != 0 && ui.global::<Planner>().get_wall_edit_mode() {
                ui.global::<Planner>().invoke_wall_edit_toggled(false);
            }
            ui.window().request_redraw();
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    v.on_side_wall_changed(move || {
        if let Some(ui) = weak.upgrade() {
            let end_act = {
                let mut s = shared.borrow_mut();
                let (_, act) = end(&ui, &mut s);
                s.cameras[1].pan = Vec2::ZERO;
                act
            };
            end_act.dispatch(&ui);
            ui.window().request_redraw();
        }
    });
    let weak = ui.as_weak();
    v.on_camera(move |factor| {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = state.borrow_mut();
        let mode = ui.global::<RoomView>().get_mode();
        let camera = &mut s.cameras[usize::from(mode == 2)];
        if factor == 0. {
            *camera = Camera::default();
        } else {
            camera.zoom = (camera.zoom * factor).clamp(0.45, 5.);
        }
        ui.window().request_redraw();
    });
}
