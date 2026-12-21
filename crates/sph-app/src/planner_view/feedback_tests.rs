use super::*;

#[test]
fn default_tv_resizes_width_depth_and_after_rotation() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    let tv = RoomObject::new(ObjectKind::Tv, 1.5, 0.2);
    lay.objects.push(tv);
    let idx = object_item(&lay, 0);
    let mut c = test_controller(lay);

    // Changing only width succeeds even though default TV depth (8 cm) is under 10 cm.
    assert!(item_edits::apply_position_for_item(&mut c, idx, "150", "20", "180", "8"));
    let updated = c.layout.objects[0];
    assert!((updated.w - 1.8).abs() < 1e-3 && (updated.d - 0.08).abs() < 1e-3, "{updated:?}");

    // Moving a default TV via LEFT/FRONT edge succeeds without touching depth.
    assert!(item_edits::apply_position_for_item(&mut c, idx, "120", "25", "180", "8"));
    let moved = c.layout.objects[0];
    assert!((moved.x - 1.2).abs() < 1e-3 && (moved.y - 0.25).abs() < 1e-3, "{moved:?}");

    // Thinning depth down to 3 cm works.
    assert!(item_edits::apply_position_for_item(&mut c, idx, "120", "25", "180", "3"));
    assert!((c.layout.objects[0].d - 0.03).abs() < 1e-3);

    // Rotated TV (thin side on width) can still be resized along its screen width.
    assert!(item_edits::apply_rotate_for_item(&mut c, idx));
    let r = c.layout.objects[0];
    let (rx, ry, rw, rd) = (units::field(r.x), units::field(r.y), units::field(r.w), "160");
    assert!(item_edits::apply_position_for_item(&mut c, idx, &rx, &ry, &rw, rd));
    assert!((c.layout.objects[0].d - 1.6).abs() < 1e-3);
}

#[test]
fn speaker_labels_use_main_lr_and_numbered_subs() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoTwoSubs);
    let items = build_items_with_locks(&lay, &SelectionState::default(), &HashMap::new());
    let labels: Vec<&str> =
        items.iter().filter(|it| it.kind == 1 || it.kind == 2).map(|it| it.label.as_str()).collect();
    assert_eq!(labels, vec!["Main L", "Main R", "Sub 1", "Sub 2"]);

    // Center and surround short labels stay unchanged; single sub is still "Sub 1".
    lay.speakers.retain(|s| !s.role.is_sub());
    let mut sub = PlannedSpeaker::new(Role::Sub, Point3::new(1.0, 1.0, 0.2));
    sub.cabinet_m = 0.30;
    lay.speakers.push(sub);
    lay.speakers.push(PlannedSpeaker::new(Role::Center, Point3::new(2.25, 0.8, 0.9)));
    lay.speakers.push(PlannedSpeaker::new(Role::SurroundLeft, Point3::new(0.4, 3.8, 1.1)));
    let items2 = build_items_with_locks(&lay, &SelectionState::default(), &HashMap::new());
    let labels2: Vec<&str> =
        items2.iter().filter(|it| it.kind == 1 || it.kind == 2).map(|it| it.label.as_str()).collect();
    assert_eq!(labels2, vec!["Main L", "Main R", "Sub 1", "C", "SL"]);
}

#[test]
fn sub_card_clarifies_driver_height_cube_size_and_preserves_lift_on_resize() {
    let _units = test_units::metric();
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    let idx = 1 + sub_idx;
    lay.speakers[sub_idx].cabinet_m = 0.3048; // 12" cube
    lay.speakers[sub_idx].pos = Point3::new(1.0, 0.5, 0.1524); // resting on floor: driver 6", top 12"
    let mut c = test_controller(lay);

    // Lift to 2" (5.08 cm) -> driver centre moves to 8" (20.32 cm), top to 14" (35.56 cm).
    assert!(mount_controls::apply_lift_for_item(&mut c, idx, 0.0508));
    let sp = c.layout.speakers[sub_idx];
    assert!((sp.pos.z - 0.2032).abs() < 1e-4, "driver z {}", sp.pos.z);

    let a = analyze(&c.layout);
    let card = build_selection_card(&c.layout, &a, Some(idx));
    assert_eq!(card.labels[2], "DRIVER HEIGHT");
    assert_eq!(card.labels[3], "CUBE SIZE");
    assert!(card.reference.contains("Lift + ½ Cube size"), "{}", card.reference);
    assert!(card.detail.contains("Vertical: bottom") && card.detail.contains("top"), "{}", card.detail);

    // Setting DRIVER HEIGHT to 14" (35.56 cm) sets lift to 8" (20.32 cm).
    let (sx, sy, sd) = (units::field(sp.pos.x), units::field(sp.pos.y), units::field(sp.depth()));
    assert!(item_edits::apply_position_for_item(&mut c, idx, &sx, &sy, "35.56", &sd));
    let sp2 = c.layout.speakers[sub_idx];
    assert!((sp2.support_z() - 0.2032).abs() < 1e-3, "lift {}", sp2.support_z());

    // Changing only CUBE SIZE to 40 cm keeps lift at ~20.32 cm and raises driver centre to ~40.32 cm.
    let kept_lift = sp2.support_z();
    let (sx2, sy2, sz2) = (units::field(sp2.pos.x), units::field(sp2.pos.y), units::field(sp2.pos.z));
    assert!(item_edits::apply_position_for_item(&mut c, idx, &sx2, &sy2, &sz2, "40"));
    let sp3 = c.layout.speakers[sub_idx];
    assert!((sp3.depth() - 0.40).abs() < 1e-4);
    assert!((sp3.support_z() - kept_lift).abs() < 1e-3, "expected lift {kept_lift}, got {}", sp3.support_z());
    assert!((sp3.pos.z - (kept_lift + 0.20)).abs() < 1e-3, "driver z {}", sp3.pos.z);
}

#[test]
fn rug_card_points_to_room_floor_for_wall_to_wall_carpet() {
    let mut lay = sample_layout();
    lay.objects.push(RoomObject::new(ObjectKind::Rug, 1.0, 2.0));
    let a = analyze(&lay);
    let card = build_selection_card(&lay, &a, Some(object_item(&lay, 0)));
    assert!(card.detail.contains("Room → Floor"), "{}", card.detail);
}
