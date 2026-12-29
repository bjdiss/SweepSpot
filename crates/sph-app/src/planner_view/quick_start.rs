//! Interactive Room Quick-Start wizard backend: converts dimensions across units, builds clean
//! starter layouts (Empty, Living room, Desk / nearfield, Bedroom), and auto-opens shape/ceiling
//! controls when a loaded room uses non-default architecture.

use super::*;
use sph_core::floor_covering::FloorCovering;
use sph_core::planner::SpeakerKind;

/// Starter room size presets in metres: Small, Medium, Living room, Large.
pub(super) const SIZE_PRESETS: [RoomDims; 4] = [
    RoomDims::new(3.2, 3.8, 2.5),
    RoomDims::new(4.0, 5.0, 2.5),
    RoomDims::new(4.5, 6.0, 2.6),
    RoomDims::new(5.5, 7.5, 2.8),
];

/// True when `layout` uses non-rectangular floor shape, bay window, non-flat ceiling, or carpet.
pub(super) fn has_custom_architecture(layout: &Layout) -> bool {
    let r = layout.room;
    !matches!(r.footprint, Footprint::Rectangle)
        || r.has_any_notch()
        || r.has_any_bay()
        || !matches!(r.ceiling, Ceiling::Flat)
        || layout.floor_covering != FloorCovering::Hard
}

/// Infer the closest speaker preset index (`0` Stereo, `1` 2.1, `2` Dual subs, `3` 5.1) for `layout`.
pub(super) fn detect_speaker_preset(layout: &Layout) -> i32 {
    let has_surround_or_center = layout.speakers.iter().any(|s| {
        matches!(s.role, Role::Center | Role::SurroundLeft | Role::SurroundRight | Role::RearLeft | Role::RearRight)
    });
    if has_surround_or_center {
        return 3;
    }
    let subs = layout.speakers.iter().filter(|s| s.role.is_sub()).count();
    match subs {
        0 => 0,
        1 => 1,
        _ => 2,
    }
}

fn preset_from_index(idx: i32) -> LayoutPreset {
    match idx {
        0 => LayoutPreset::Stereo,
        2 => LayoutPreset::StereoTwoSubs,
        3 => LayoutPreset::Surround51,
        _ => LayoutPreset::StereoSub,
    }
}

/// Build a physically valid starter [`Layout`] from dimensions, speaker preset, and room template.
///
/// `room_template`: `0` = Empty, `1` = Living room, `2` = Desk / nearfield, `3` = Bedroom.
pub(super) fn build_quick_start_layout(
    current: &Layout,
    dims: RoomDims,
    speaker_preset: i32,
    room_template: i32,
) -> Layout {
    let room = dims.normalized();
    let mut layout = Layout::preset(room, preset_from_index(speaker_preset));
    layout.bass_shelf_db = current.bass_shelf_db;
    layout.rating_limits = current.rating_limits;
    layout.panel_types = current.panel_types.clone();

    match room_template {
        1 => populate_living_room(&mut layout),
        2 => populate_desk_nearfield(&mut layout),
        3 => populate_bedroom(&mut layout),
        _ => {}
    }

    layout.clamp_into_room();
    layout
}

fn populate_living_room(layout: &mut Layout) {
    let w = layout.room.width;
    let l = layout.room.length;
    let f = layout.facing();

    // Sofa centered on the listening seat, facing the speakers.
    let sofa_w = 2.1_f64.min((w - 0.6).max(1.2));
    let sofa_d = 0.90_f64.min((l * 0.25).max(0.65));
    let mut sofa = RoomObject::sized(
        ObjectKind::Sofa,
        (layout.seat.x - 0.5 * sofa_w).clamp(0.05, (w - sofa_w - 0.05).max(0.05)),
        (layout.seat.y - 0.35 * sofa_d).clamp(0.05, (l - sofa_d - 0.05).max(0.05)),
        sofa_w,
        sofa_d,
    );
    sofa.facing = RoomObject::facing_for_dir(f.0, f.1);
    layout.objects.push(sofa.clamped(layout.room));

    // Low TV console against the front wall + flat-screen TV above it.
    let con_w = 1.6_f64.min((w * 0.45).max(0.9));
    let con_d = 0.42;
    let mut console = RoomObject::sized(ObjectKind::TvConsole, 0.5 * (w - con_w), 0.05, con_w, con_d);
    console.facing = RoomObject::facing_for_dir(-f.0, -f.1);
    let console = console.clamped(layout.room);
    let tv = RoomObject::tv_above_console(&console).clamped(layout.room);
    layout.objects.push(console);
    layout.objects.push(tv);

    // Rug centered between the speakers and the listening seat.
    let rug_w = (w * 0.55).clamp(1.2, 2.8);
    let rug_d = ((layout.seat.y - 0.9) * 0.72).clamp(1.0, 2.2);
    let rug_y = (0.5 * (0.8 + layout.seat.y) - 0.5 * rug_d).clamp(0.1, (l - rug_d - 0.1).max(0.1));
    let rug = RoomObject::sized(ObjectKind::Rug, 0.5 * (w - rug_w), rug_y, rug_w, rug_d);
    layout.objects.push(rug.clamped(layout.room));
}

fn populate_desk_nearfield(layout: &mut Layout) {
    let w = layout.room.width;
    let l = layout.room.length;
    let h = layout.room.mean_height();

    layout.seat_style = SeatStyle::Head;
    layout.area = 0;

    // Desk centered near the front wall.
    let desk_w = 1.50_f64.min((w - 0.4).max(1.0));
    let desk_d = 0.75_f64.min((l * 0.28).max(0.55));
    let desk_x = 0.5 * (w - desk_w);
    let desk_y = 0.08_f64.min((l - desk_d - 0.8).max(0.05));
    let desk = RoomObject::sized(ObjectKind::Desk, desk_x, desk_y, desk_w, desk_d).clamped(layout.room);
    let desk_top_z = desk.h;
    layout.objects.push(desk);

    // Seat right behind the desk; nearfield mains perched on the desk without floor stands.
    let spk_half_span = (desk_w * 0.38).clamp(0.38, 0.65);
    let spk_y = (desk_y + desk_d * 0.42).clamp(0.15, l - 0.5);
    let spk_z = (desk_top_z + 0.24).min((h - 0.15).max(0.4));
    let seat_y = (desk_y + desk_d + 0.48).clamp(spk_y + 0.55, l - 0.35);
    let seat_z = (desk_top_z + 0.42).min((h - 0.15).max(0.5));
    layout.seat = Point3::new(0.5 * w, seat_y, seat_z);

    let mut sub_idx = 0usize;
    for sp in &mut layout.speakers {
        match sp.role {
            Role::Left => {
                sp.pos = Point3::new(0.5 * w - spk_half_span, spk_y, spk_z);
                sp.kind = SpeakerKind::StandMount;
                sp.stand_disabled = true;
            }
            Role::Right => {
                sp.pos = Point3::new(0.5 * w + spk_half_span, spk_y, spk_z);
                sp.kind = SpeakerKind::StandMount;
                sp.stand_disabled = true;
            }
            Role::Center => {
                sp.pos = Point3::new(0.5 * w, spk_y, spk_z);
                sp.kind = SpeakerKind::StandMount;
                sp.stand_disabled = true;
            }
            Role::Sub => {
                let side_x = if sub_idx.is_multiple_of(2) {
                    (desk_x - 0.30).max(0.28)
                } else {
                    (desk_x + desk_w + 0.30).min(w - 0.28)
                };
                sp.pos = Point3::new(side_x, (desk_y + 0.30).min(l - 0.3), 0.30_f64.min((h - 0.1).max(0.15)));
                sub_idx += 1;
            }
            _ => {}
        }
    }
}

fn populate_bedroom(layout: &mut Layout) {
    let w = layout.room.width;
    let l = layout.room.length;

    // Bed centered at the back wall; listening seat on the bed facing the front speakers.
    let bed_w = 1.60_f64.min((w - 0.5).max(1.0));
    let bed_d = 2.00_f64.min((l * 0.48).max(1.3));
    let bed_x = 0.5 * (w - bed_w);
    let bed_y = (l - bed_d - 0.08).max(0.5 * l);
    let bed = RoomObject::sized(ObjectKind::Bed, bed_x, bed_y, bed_w, bed_d).clamped(layout.room);
    layout.seat.x = 0.5 * w;
    layout.seat.y = (bed.y + bed.d * 0.45).clamp(0.4 * l, l - 0.45);
    layout.objects.push(bed);

    // Soft rug in front of the speakers.
    let rug_w = (w * 0.52).clamp(1.1, 2.4);
    let rug_d = ((bed_y - 0.85) * 0.65).clamp(0.8, 1.8);
    let rug_y = (0.5 * (0.75 + bed_y) - 0.5 * rug_d).clamp(0.15, (l - rug_d - 0.1).max(0.1));
    let rug = RoomObject::sized(ObjectKind::Rug, 0.5 * (w - rug_w), rug_y, rug_w, rug_d);
    layout.objects.push(rug.clamped(layout.room));
}

/// Format Quick-Start dimension inputs in the active length units from `layout`.
pub(super) fn sync_fields(ui: &AppWindow, layout: &Layout, is_reopen: bool) {
    let p = ui.global::<Planner>();
    let (_, _, mw, ml) = main_frame(layout.room);
    p.set_qs_w_text(units::field(mw).into());
    p.set_qs_l_text(units::field(ml).into());
    p.set_qs_h_text(units::field(layout.room.height).into());
    p.set_qs_speaker_preset(detect_speaker_preset(layout));
    p.set_qs_room_template(0);
    p.set_qs_error("".into());
    p.set_qs_is_reopen(is_reopen);
}

/// Convert currently typed Quick-Start W/L/H values after switching metric ↔ imperial.
pub(super) fn refresh_units(ui: &AppWindow, prev_imperial: bool) {
    let p = ui.global::<Planner>();
    let cur_imp = units::imperial();
    let convert = |s: SharedString, fallback_m: f64| -> SharedString {
        units::set_imperial(prev_imperial);
        let parsed = parse_len(s.as_str(), fallback_m, 0.5, 40.0);
        units::set_imperial(cur_imp);
        match parsed {
            Some(m) => units::field(m).into(),
            None => s,
        }
    };
    let w = convert(p.get_qs_w_text(), 4.5);
    let l = convert(p.get_qs_l_text(), 6.0);
    let h = convert(p.get_qs_h_text(), 2.6);
    p.set_qs_w_text(w);
    p.set_qs_l_text(l);
    p.set_qs_h_text(h);
}

/// Wire Quick-Start callbacks and initialize progressive-disclosure defaults on startup.
pub(super) fn connect(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    {
        let c = ctrl.borrow();
        let p = ui.global::<Planner>();
        p.set_room_shape_open(has_custom_architecture(&c.layout));
        sync_fields(ui, &c.layout, false);
    }

    let p = ui.global::<Planner>();

    {
        let weak = Rc::downgrade(ctrl);
        p.on_open_quick_start(move || {
            let Some(ctrl) = weak.upgrade() else { return };
            let (ui, layout) = {
                let c = ctrl.borrow();
                (c.ui.upgrade(), c.layout.clone())
            };
            if let Some(ui) = ui {
                sync_fields(&ui, &layout, true);
                ui.global::<Planner>().set_show_intro(true);
            }
        });
    }

    {
        let weak = ui.as_weak();
        p.on_qs_size_preset(move |idx| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(dims) = SIZE_PRESETS.get(idx.clamp(0, 3) as usize) else { return };
            let p = ui.global::<Planner>();
            p.set_qs_w_text(units::field(dims.width).into());
            p.set_qs_l_text(units::field(dims.length).into());
            p.set_qs_h_text(units::field(dims.height).into());
            p.set_qs_error("".into());
        });
    }

    {
        let weak = ui.as_weak();
        p.on_qs_units_toggled(move |imperial| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_imperial() == imperial {
                return;
            }
            ui.set_imperial(imperial);
            ui.invoke_units_changed(imperial);
        });
    }

    {
        let weak = Rc::downgrade(ctrl);
        p.on_qs_apply(move |w_txt, l_txt, h_txt, spk_preset, template, run_auto| {
            let Some(ctrl) = weak.upgrade() else { return };
            let parsed = parse_room_dims(w_txt.as_str(), l_txt.as_str(), h_txt.as_str(), living_room_dims());
            let Some(dims) = parsed else {
                let ui = ctrl.borrow().ui.upgrade();
                if let Some(ui) = ui {
                    let msg = if units::imperial() {
                        "Enter room width & length (5′–49′) and ceiling height (5′–130′)."
                    } else {
                        "Enter room width & length (150–1500 cm) and ceiling height (150–4000 cm)."
                    };
                    ui.global::<Planner>().set_qs_error(msg.into());
                }
                return;
            };

            let next_layout = {
                let c = ctrl.borrow();
                build_quick_start_layout(&c.layout, dims, spk_preset, template)
            };

            let ui = {
                let mut c = ctrl.borrow_mut();
                c.show_intro = false;
                c.ui.upgrade()
            };
            if let Some(ref ui) = ui {
                let pg = ui.global::<Planner>();
                pg.set_show_intro(false);
                pg.set_qs_error("".into());
                pg.set_room_shape_open(false);
            }

            // A move still shown ends first, so that this is what undo goes back to.
            finish_move(&ctrl);
            let before = {
                let c = ctrl.borrow();
                (c.layout.clone(), distance_locks::locks_of(&c))
            };
            commit_edit(&ctrl, None, |c| {
                c.layout = next_layout;
                c.selection.clear();
                c.axis_locks.clear();
                c.lr_distance_lock = false;
                c.head_distance_lock = false;
                c.wall_edit.active = false;
                c.wall_edit.clear_drag();
                c.wall_edit.selected_vert = None;
                c.wall_edit.selected_edge = None;
                c.snapshot_index.active_id = None;
                true
            });
            if let Some(store) = super::snapshots_store::SnapshotStore::default_store() {
                let _ = store.save_index(&ctrl.borrow().snapshot_index);
            }
            let locks = {
                let mut c = ctrl.borrow_mut();
                distance_locks::remember_locks(&mut c, before);
                distance_locks::locks_of(&c)
            };
            if let Some(ref ui) = ui {
                distance_ops::show_locks(ui, locks);
                super::snapshots::push_list_and_compare(&ctrl, ui);
            }
            // Persist `show_intro = false` even when the chosen dims match the default room.
            schedule_save(&ctrl);

            // Desk / Nearfield (template == 2) already places speakers on the desk; far-field
            // Auto-place would pull them off the desk, so skip auto-placing for that preset.
            let run_auto_eff = run_auto && template != 2;
            if run_auto_eff {
                if let Some(ui) = ui {
                    ui.global::<Planner>().invoke_auto_place();
                }
            } else {
                let label = match template {
                    1 => "Living room ready — drag items or click Auto-place (Ctrl+Z to undo).",
                    2 => "Nearfield desk ready — monitors placed on desk (Ctrl+Z to undo).",
                    3 => "Bedroom ready — drag items or click Auto-place (Ctrl+Z to undo).",
                    _ => "Your room is ready — drag items or click Auto-place (Ctrl+Z to undo).",
                };
                item_ops::show_toast(&ctrl, 1, label);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_start_templates_produce_valid_clamped_layouts() {
        let base = Layout::default();
        for dims in SIZE_PRESETS {
            for spk in 0..4 {
                for tpl in 0..4 {
                    let built = build_quick_start_layout(&base, dims, spk, tpl);
                    assert_eq!(built.room.width, dims.width);
                    assert_eq!(built.room.length, dims.length);
                    assert_eq!(built.room.height, dims.height);
                    assert!(built.room.contains_xy(built.seat.x, built.seat.y));
                    for sp in &built.speakers {
                        assert!(built.room.contains_xy(sp.pos.x, sp.pos.y));
                    }
                    match tpl {
                        0 => assert!(built.objects.is_empty()),
                        1 => assert!(built.objects.iter().any(|o| o.kind == ObjectKind::Sofa)),
                        2 => {
                            assert!(built.objects.iter().any(|o| o.kind == ObjectKind::Desk));
                            assert_eq!(built.seat_style, SeatStyle::Head);
                            assert_eq!(built.area, 0);
                            assert!(built
                                .speakers
                                .iter()
                                .filter(|s| matches!(s.role, Role::Left | Role::Right))
                                .all(|s| s.stand_disabled));
                        }
                        3 => assert!(built.objects.iter().any(|o| o.kind == ObjectKind::Bed)),
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn quick_start_preserves_user_target_and_panel_types() {
        let base = Layout { bass_shelf_db: 6.0, ..Layout::default() };
        let built = build_quick_start_layout(&base, RoomDims::new(3.5, 4.2, 2.4), 0, 1);
        assert_eq!(built.bass_shelf_db, 6.0);
        assert_eq!(built.speakers.len(), 2);
    }

    #[test]
    fn detect_speaker_preset_matches_all_presets() {
        let r = living_room_dims();
        assert_eq!(detect_speaker_preset(&Layout::preset(r, LayoutPreset::Stereo)), 0);
        assert_eq!(detect_speaker_preset(&Layout::preset(r, LayoutPreset::StereoSub)), 1);
        assert_eq!(detect_speaker_preset(&Layout::preset(r, LayoutPreset::StereoTwoSubs)), 2);
        assert_eq!(detect_speaker_preset(&Layout::preset(r, LayoutPreset::Surround51)), 3);
    }

    #[test]
    fn custom_architecture_detection_flags_non_defaults() {
        let mut l = Layout::default();
        assert!(!has_custom_architecture(&l));
        l.floor_covering = FloorCovering::Carpet;
        assert!(has_custom_architecture(&l));
    }
}
