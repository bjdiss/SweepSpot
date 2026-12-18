//! A ceiling panel's thickness, several ceiling panels at once (selection, group edits, Arrange
//! as grid, moving together), and how long the plan takes to build with many of them.

use super::ceiling_tools::*;
use super::*;
use sph_core::planner::Mount;

/// `n` ceiling panels (10 cm, 0.6 m × 1.2 m) in rows of `per_row`, a step apart.
fn cloud(n: usize, per_row: usize) -> Vec<RoomObject> {
    (0..n)
        .map(|i| {
            let (col, row) = ((i % per_row) as f64, (i / per_row) as f64);
            RoomObject::ceiling_panel(ObjectKind::Panel10, 0.5 + 0.65 * col, 0.9 + 1.3 * row, true)
        })
        .collect()
}

/// The sample room with a sofa, a wall panel and `n` ceiling panels after them.
fn cloud_layout(n: usize) -> Layout {
    let mut lay = sample_layout();
    lay.objects = vec![
        RoomObject::new(ObjectKind::Sofa, 2.25, 4.6),
        RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60),
    ];
    lay.objects.extend(cloud(n, 5));
    lay.clamp_into_room();
    lay
}

/// A controller for `layout` with every ceiling panel selected.
fn cloud_controller(layout: Layout) -> Controller {
    let mut c = test_controller(layout);
    select_ceiling_panels(&mut c);
    c
}

/// Whether every ceiling panel lies inside the room's outline.
fn all_inside(lay: &Layout) -> bool {
    let bars = lay.room.rect_bars();
    lay.objects.iter().filter(|o| o.is_ceiling_panel()).all(|o| {
        bars.iter()
            .any(|b| o.x >= b[0] - 1e-9 && o.y >= b[1] - 1e-9 && o.x + o.w <= b[2] + 1e-9 && o.y + o.d <= b[3] + 1e-9)
    })
}

fn saved_planner(layout: Layout) -> SavedPlanner {
    SavedPlanner { area_index: layout.area as i32, eq_index: layout.eq.index(), layout, ..SavedPlanner::default() }
}

#[test]
fn files_saved_without_a_thickness_load_and_save_unchanged() {
    // What a version without the thickness wrote: no such text anywhere in it.
    let saved = saved_planner(cloud_layout(3));
    let old_json = serde_json::to_string_pretty(&saved).unwrap();
    assert!(!old_json.contains("thickness"), "{old_json}");
    let mut back: SavedPlanner = serde_json::from_str(&old_json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.objects, saved.layout.objects);
    assert!(back.layout.objects.iter().all(|o| o.thickness.is_none()));
    assert_eq!(serde_json::to_string_pretty(&back).unwrap(), old_json);
    let file = serde_json::to_string_pretty(&LayoutFile::new(back.layout.clone())).unwrap();
    assert!(!file.contains("thickness"));
    assert_eq!(LayoutFile::parse(&file).unwrap(), back.layout);

    // A thickness is saved with its panel, in planner.json and in an exported room file.
    let mut lay = cloud_layout(3);
    lay.objects[2] = lay.objects[2].with_thickness(Some(0.025));
    let json = serde_json::to_string_pretty(&saved_planner(lay.clone())).unwrap();
    assert_eq!(json.matches("\"thickness\"").count(), 1, "{json}");
    let mut back: SavedPlanner = serde_json::from_str(&json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.objects, lay.objects);
    assert_eq!(back.layout.objects[2].kind, ObjectKind::Panel5);
    let file = serde_json::to_string_pretty(&LayoutFile::new(lay.clone())).unwrap();
    assert_eq!(LayoutFile::parse(&file).unwrap().objects, lay.objects);

    // In a file, a thickness on anything but a ceiling panel is dropped on loading, one out of
    // range is brought into it, and one that is its kind's own is not kept.
    lay.objects[0].thickness = Some(0.07);
    lay.objects[1].thickness = Some(0.07);
    lay.objects[3].thickness = Some(0.9);
    lay.objects[4].thickness = Some(0.1004);
    let edited = serde_json::to_string_pretty(&saved_planner(lay.clone())).unwrap();
    assert_eq!(edited.matches("\"thickness\"").count(), 5, "{edited}");
    let mut back: SavedPlanner = serde_json::from_str(&edited).unwrap();
    back.sanitize();
    let o = &back.layout.objects;
    assert_eq!((o[0].thickness, o[1].thickness, o[4].thickness), (None, None, None));
    assert_eq!((o[2].thickness, o[3].thickness), (Some(0.025), Some(0.30)));
    assert_eq!((o[3].kind, o[4].kind), (ObjectKind::Panel15, ObjectKind::Panel10));
    assert!(o[1].mount == Mount::Wall && o[1].kind == ObjectKind::Panel10);
}

#[test]
fn a_ceiling_panel_card_has_a_thickness_field() {
    let _units = test_units::metric();
    let mut c = test_controller(cloud_layout(1));
    let (sofa, wall_panel, panel) = (object_item(&c.layout, 0), object_item(&c.layout, 1), object_item(&c.layout, 2));
    let cards = |c: &Controller| {
        build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
    };
    let thickness = |c: &Controller| c.layout.objects[2].panel_thickness_m();
    let shown = cards(&c);
    assert_eq!(shown[panel].thickness_text.as_str(), "10 cm");
    assert!(shown[sofa].thickness_text.is_empty() && shown[wall_panel].thickness_text.is_empty());

    // What the field shows, or something that is not a length, is no edit.
    assert!(!apply_thickness_for_item(&mut c, panel, "10 cm"));
    assert!(!apply_thickness_for_item(&mut c, panel, "10"));
    assert!(!apply_thickness_for_item(&mut c, panel, "thin"));
    // Only a ceiling panel has the field.
    assert!(!apply_thickness_for_item(&mut c, wall_panel, "2.5"));
    assert!(!apply_thickness_for_item(&mut c, sofa, "2.5"));
    assert_eq!(c.layout, cloud_layout(1));

    // A number alone is centimetres; the kind follows as the nearest of 5/10/15 cm.
    assert!(edit(&mut c, |c| apply_thickness_for_item(c, panel, "2.5")));
    let o = c.layout.objects[2];
    assert_eq!((o.kind, o.thickness), (ObjectKind::Panel5, Some(0.025)));
    let shown = cards(&c);
    assert_eq!(shown[panel].thickness_text.as_str(), "2.5 cm");
    assert_eq!(shown[panel].title.as_str(), "2.5 cm ceiling panel");
    assert_eq!(shown[panel].air_gap_note.as_str(), format!("Underside at {}", units::len(2.6 - 0.025)));
    assert!(shown[panel].detail.contains("2.5 cm thick"), "{}", shown[panel].detail);
    let item = build_items(&c.layout, None)[panel].clone();
    assert!(item.ceiling && item.name.as_str() == "2.5 cm ceiling panel", "{}", item.name);
    // Typing what is shown again is no edit.
    assert!(!apply_thickness_for_item(&mut c, panel, "2.5 cm"));
    // One undo step brings the 10 cm panel back.
    undo(&mut c);
    assert_eq!(c.layout, cloud_layout(1));

    // Lengths with a unit and sums.
    for (text, m) in [("1 in", 0.0254), ("25 mm", 0.025), ("3.5 cm", 0.035), ("1 in + 1/8 in", 0.028575), ("7", 0.07)] {
        assert!(apply_thickness_for_item(&mut c, panel, text), "{text}");
        assert!((thickness(&c) - m).abs() < 1e-9, "{text}: {}", thickness(&c));
    }
    // Out of range: the nearest end of it.
    assert!(apply_thickness_for_item(&mut c, panel, "1"));
    assert!((thickness(&c) - 0.02).abs() < 1e-9);
    assert!(apply_thickness_for_item(&mut c, panel, "2 m"));
    assert!((thickness(&c) - 0.30).abs() < 1e-9);
    assert_eq!(c.layout.objects[2].kind, ObjectKind::Panel15);
    // A built-in thickness is the plain panel of that kind again.
    assert!(apply_thickness_for_item(&mut c, panel, "15"));
    assert_eq!(c.layout.objects[2], RoomObject { kind: ObjectKind::Panel15, ..cloud_layout(1).objects[2] });

    // The geometry and the built-in absorption follow the thickness.
    assert!(apply_thickness_for_item(&mut c, panel, "2.5"));
    let room = c.layout.room;
    let m = sph_core::mounting::mounting(room, &c.layout.objects[2]);
    assert!((m.panel.0[2] - 2.575).abs() < 1e-9 && (m.panel.1[2] - 2.6).abs() < 1e-9);
    let thin = sph_core::treatment::material_of(&c.layout.objects[2], &[]).unwrap().alpha;
    let five = sph_core::acoustics::object_material(ObjectKind::Panel5).unwrap().alpha;
    assert!(thin.iter().zip(five).all(|(t, f)| *t < f), "{thin:?} {five:?}");
}

#[test]
fn a_small_air_gap_is_shown_and_typed_back_without_a_change() {
    let _units = test_units::metric();
    let mut c = test_controller(cloud_layout(1));
    let (wall_panel, panel) = (object_item(&c.layout, 1), object_item(&c.layout, 2));
    let cards = |c: &Controller| {
        build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
    };
    let eighth = 0.125 * 0.0254;
    for (item, k) in [(wall_panel, 1), (panel, 2)] {
        assert!(selection_actions::apply_air_gap_for_item(&mut c, item, "1/8 in"));
        assert!((c.layout.objects[k].air_gap.unwrap() - eighth).abs() < 1e-12);
        // Metric shows it to a millimetre; typing that back keeps the value as it is.
        let shown = cards(&c)[item].air_gap_text.to_string();
        assert_eq!(shown, "0.3 cm");
        assert!(!selection_actions::apply_air_gap_for_item(&mut c, item, &shown));
        assert!((c.layout.objects[k].air_gap.unwrap() - eighth).abs() < 1e-12);
    }
    // Imperial shows the eighth of an inch, and reads its own text back as the same value.
    assert_eq!(units::small_in(eighth, true), "0.125″");
    assert_eq!(units::parse_small_in("0.125″", eighth, true), Some(eighth));
    assert_eq!(units::parse_small_in("0.125", 0.0, true), Some(eighth));
}

#[test]
fn the_marquee_and_the_buttons_select_ceiling_panels() {
    let mut c = test_controller(cloud_layout(20));
    let first = object_item(&c.layout, 2);
    // A box over the front of the room: the speakers in it and the panels it touches.
    selection_actions::select_in_box(&mut c, 0.0, 0.0, 4.5, 1.0);
    let picked: Vec<usize> = c.selection.items().to_vec();
    assert!(picked.contains(&1) && picked.contains(&2) && !picked.contains(&0), "{picked:?}");
    let panels: Vec<usize> = picked.iter().copied().filter(|&i| i >= first).collect();
    assert_eq!(panels, (first..first + 5).collect::<Vec<_>>(), "the first row of the cloud");
    // With a speaker in the selection there is no card for the panels as a group.
    assert_eq!(build_ceiling_tools(&c.layout, &c.selection).group.count, 0);

    // Select all ceiling panels: those 20 and nothing else, in their order.
    select_ceiling_panels(&mut c);
    assert_eq!(c.selection.items(), (first..first + 20).collect::<Vec<_>>().as_slice());
    let tools = build_ceiling_tools(&c.layout, &c.selection);
    assert!(tools.has_panels);
    assert_eq!((tools.group.count, tools.group.first_item), (20, first as i32));
    assert_eq!(tools.group.grid_rows, 4);
    // Ctrl-click takes one out and puts it back.
    c.selection.toggle_item(first + 3);
    assert_eq!(build_ceiling_tools(&c.layout, &c.selection).group.count, 19);
    c.selection.toggle_item(first + 3);
    assert_eq!(build_ceiling_tools(&c.layout, &c.selection).group.count, 20);
    // One ceiling panel alone, or a room without any: no group, and no button without any.
    c.selection.select_single(first);
    assert_eq!(build_ceiling_tools(&c.layout, &c.selection).group.count, 0);
    let none = build_ceiling_tools(&cloud_layout(0), &SelectionState::default());
    assert!(!none.has_panels && none.group.count == 0);
}

#[test]
fn a_selection_of_ceiling_panels_is_disabled_enabled_and_deleted_together() {
    let mut c = cloud_controller(cloud_layout(20));
    let first = object_item(&c.layout, 2);
    let without = analyze(&cloud_layout(0));
    let with = analyze(&c.layout);
    assert_ne!(with.curve, without.curve, "the panels damp the bass modes");

    // Disable: all 20 in one undo step, drawn as disabled and left out of the calculations.
    assert!(edit(&mut c, selection_actions::toggle_disable_selected));
    assert!(c.layout.objects[2..].iter().all(|o| o.disabled) && !c.layout.objects[0].disabled);
    let tools = build_ceiling_tools(&c.layout, &c.selection);
    assert!(tools.has_panels && tools.group.all_disabled);
    let items = build_items(&c.layout, None);
    assert!(items[first..].iter().all(|it| it.ceiling && it.disabled && it.name.ends_with("(disabled)")));
    let off = analyze(&c.layout);
    assert_eq!(off.curve, without.curve);
    assert_eq!(off.modes.len(), without.modes.len());
    undo(&mut c);
    assert_eq!(c.layout, cloud_layout(20));
    assert!(!c.undo.can_undo());

    // One panel off, the rest on: the action switches the rest off, then all on.
    c.layout.objects[5].disabled = true;
    assert!(edit(&mut c, selection_actions::toggle_disable_selected));
    assert!(c.layout.objects[2..].iter().all(|o| o.disabled));
    assert!(edit(&mut c, selection_actions::toggle_disable_selected));
    assert!(c.layout.objects.iter().all(|o| !o.disabled));
    assert_eq!(analyze(&c.layout).curve, with.curve);

    // Delete: the whole selection in one step; what is left keeps its place in the item list.
    let prev = c.layout.clone();
    let picked: Vec<usize> = c.selection.items().to_vec();
    assert!(selection_actions::remove_items(&mut c, &picked));
    c.push_undo_step(prev);
    assert_eq!(c.layout.objects, cloud_layout(0).objects);
    assert!(c.selection.is_empty() && c.selection.primary().is_none());
    assert!(!build_ceiling_tools(&c.layout, &c.selection).has_panels);
    undo(&mut c);
    assert_eq!(c.layout.objects.len(), 22);
}

#[test]
fn selection_indices_follow_the_items_after_several_are_deleted() {
    let mut c = test_controller(cloud_layout(20));
    c.show_reflections = true;
    let item = |k: usize| object_item(&c.layout, k);
    let (sofa, keep_a, keep_b) = (item(0), item(4), item(19));
    let gone = [item(2), item(3), item(7), item(12), item(21)];
    let kept_objects = [c.layout.objects[0], c.layout.objects[4], c.layout.objects[19]];
    // The sofa, two panels that stay and five that go, selected in a mixed order; a lock on one
    // that stays and on one that goes.
    for i in [gone[0], keep_b, gone[3], sofa, gone[1], keep_a, gone[4], gone[2]] {
        c.selection.toggle_item(i);
    }
    c.axis_locks.insert(keep_b, (true, false));
    c.axis_locks.insert(gone[2], (false, true));
    c.selection.toggle_collapsed(keep_a);
    // Repeats, the seat and an index that is not there are skipped.
    let mut asked = gone.to_vec();
    asked.extend([gone[1], 0, 999]);
    assert!(selection_actions::remove_items(&mut c, &asked));
    assert_eq!(c.layout.objects.len(), 17);
    assert_eq!(c.layout.speakers.len(), 3);

    // Each selected index names the object it named before.
    let picked: Vec<RoomObject> =
        c.selection.items().iter().map(|&i| c.layout.objects[object_index(&c.layout, i).unwrap()]).collect();
    assert_eq!(picked, vec![kept_objects[2], kept_objects[0], kept_objects[1]]);
    let primary = c.selection.primary().unwrap();
    assert!(c.selection.contains(primary) && primary < item_count(&c.layout));
    let lock_at = *c.axis_locks.keys().next().unwrap();
    assert_eq!(c.axis_locks.len(), 1);
    assert_eq!(c.layout.objects[object_index(&c.layout, lock_at).unwrap()], kept_objects[2]);
    let collapsed = c.selection.items().iter().copied().find(|&i| c.selection.is_collapsed(i)).unwrap();
    assert_eq!(c.layout.objects[object_index(&c.layout, collapsed).unwrap()], kept_objects[1]);

    // The plan, the cards and the markers build for what is left, one action per marker.
    c.analysis = analyze(&c.layout);
    let items = build_items_with_locks(&c.layout, &c.selection, &c.axis_locks);
    assert_eq!(items.len(), item_count(&c.layout));
    assert_eq!(items.iter().filter(|it| it.selected).count(), 3);
    let cards = build_selected_cards(&c.layout, &c.analysis, &c.selection, false, false, &c.axis_locks);
    assert_eq!(cards.len(), 3);
    let (_, markers) = prepare_guides_and_markers(&mut c);
    assert_eq!(markers.len(), c.marker_actions.len());

    // Deleting everything that can go leaves the seat, with nothing selected.
    let all: Vec<usize> = (0..item_count(&c.layout)).collect();
    assert!(selection_actions::remove_items(&mut c, &all));
    assert_eq!(item_count(&c.layout), 1);
    assert!(c.selection.is_empty() && c.axis_locks.is_empty());
    assert!(!selection_actions::remove_items(&mut c, &all));
    c.analysis = analyze(&c.layout);
    assert_eq!(build_items_with_locks(&c.layout, &c.selection, &c.axis_locks).len(), 1);
    let (_, markers) = prepare_guides_and_markers(&mut c);
    assert_eq!(markers.len(), c.marker_actions.len());
}

#[test]
fn the_group_card_edits_every_selected_ceiling_panel_in_one_undo_step() {
    let _units = test_units::metric();
    let mut lay = cloud_layout(6);
    let id = lay.add_panel_type("Hard board");
    let start = lay.clone();
    let mut c = cloud_controller(lay);
    let panels = |c: &Controller| c.layout.objects[2..].to_vec();
    let group = |c: &Controller| build_ceiling_tools(&c.layout, &c.selection).group;
    let g = group(&c);
    assert_eq!((g.thickness_text.as_str(), g.air_gap_text.as_str(), g.panel_type_index), ("10 cm", "0 cm", 0));
    assert!(!g.all_disabled && g.grid_along_length);
    assert_eq!((g.grid_rows, g.grid_spacing_text.as_str()), (2, "5 cm"));

    // Thickness: all six, one undo step.
    assert!(edit(&mut c, |c| apply_group_thickness(c, "2.5")));
    assert!(panels(&c).iter().all(|o| o.thickness == Some(0.025) && o.kind == ObjectKind::Panel5));
    assert!(c.layout.objects[1].thickness.is_none() && c.layout.objects[1].kind == ObjectKind::Panel10);
    assert_eq!(group(&c).thickness_text.as_str(), "2.5 cm");
    assert!(!edit(&mut c, |c| apply_group_thickness(c, "2.5 cm")));
    undo(&mut c);
    assert_eq!(c.layout, start);
    assert!(!c.undo.can_undo());

    // Air gap: all six, one undo step; each is limited by its own ceiling.
    assert!(edit(&mut c, |c| apply_group_air_gap(c, "1 in")));
    assert!(panels(&c).iter().all(|o| o.air_gap.is_some_and(|g| (g - 0.0254).abs() < 1e-12)));
    assert!(c.layout.objects[1].air_gap.is_none());
    assert_eq!(group(&c).air_gap_text.as_str(), "2.5 cm");
    assert!(!edit(&mut c, |c| apply_group_air_gap(c, "2.5 cm")));
    assert!(edit(&mut c, |c| apply_group_air_gap(c, "2 m")));
    let max = sph_core::planner::AIR_GAP_MAX_M;
    assert!(panels(&c).iter().all(|o| o.air_gap.is_some_and(|g| (g - max).abs() < 1e-9)));
    undo(&mut c);
    undo(&mut c);
    assert_eq!(c.layout, start);

    // Panel type: all six, one undo step.
    assert!(edit(&mut c, |c| apply_group_panel_type(c, 1)));
    assert!(panels(&c).iter().all(|o| o.panel_type == Some(id)));
    assert!(c.layout.objects[1].panel_type.is_none());
    assert_eq!(group(&c).panel_type_index, 1);
    assert!(!edit(&mut c, |c| apply_group_panel_type(c, 1)));
    assert!(!edit(&mut c, |c| apply_group_panel_type(c, 7)));
    undo(&mut c);
    assert_eq!(c.layout, start);

    // Panels that differ show "mixed"; typing that back, or no length, changes nothing.
    c.layout.objects[3] = c.layout.objects[3].with_thickness(Some(0.04));
    c.layout.objects[4].air_gap = Some(0.10);
    c.layout.objects[5].panel_type = Some(id);
    let mixed = c.layout.clone();
    let g = group(&c);
    assert_eq!((g.thickness_text.as_str(), g.air_gap_text.as_str(), g.panel_type_index), (MIXED, MIXED, -1));
    assert!(!edit(&mut c, |c| apply_group_thickness(c, MIXED)));
    assert!(!edit(&mut c, |c| apply_group_air_gap(c, MIXED)));
    assert!(!edit(&mut c, |c| apply_group_thickness(c, "")));
    assert_eq!(c.layout, mixed);
    // A value typed over "mixed" goes to all of them, also to the ones that had it.
    assert!(edit(&mut c, |c| apply_group_thickness(c, "10")));
    assert!(panels(&c).iter().all(|o| o.thickness.is_none() && o.kind == ObjectKind::Panel10));
    assert!(edit(&mut c, |c| apply_group_air_gap(c, "0")));
    assert!(panels(&c).iter().all(|o| o.air_gap.is_none()));
    assert!(edit(&mut c, |c| apply_group_panel_type(c, 0)));
    assert_eq!(c.layout, start);

    // Without a selection of ceiling panels only, the group edits do nothing.
    c.selection.toggle_item(0);
    assert!(!edit(&mut c, |c| apply_group_thickness(c, "5")));
    assert!(!edit(&mut c, |c| apply_group_air_gap(c, "5")));
    assert!(!edit(&mut c, |c| apply_group_panel_type(c, 1)));
    assert_eq!(c.layout, start);
}

#[test]
fn arrange_as_grid_lays_the_selected_panels_out_in_one_undo_step() {
    let _units = test_units::metric();
    let mut lay = cloud_layout(0);
    // 20 panels scattered over the room, some turned, one thinner and one with an air gap.
    lay.objects.extend((0..20).map(|i| {
        let (cx, cy) = (0.9 + 0.31 * (i % 9) as f64, 1.0 + 0.47 * (i % 8) as f64);
        RoomObject::ceiling_panel(ObjectKind::Panel10, cx, cy, i % 3 != 0)
    }));
    lay.objects[5] = lay.objects[5].with_thickness(Some(0.025));
    lay.objects[6].air_gap = Some(0.05);
    lay.clamp_into_room();
    let start = lay.clone();
    let mut c = cloud_controller(lay);
    let was_at = c.layout.objects_centre(&c.layout.ceiling_panel_indices()).unwrap();

    // What cannot be read, or cannot fit, leaves everything as it is and says why.
    for (rows, spacing) in [("", "5"), ("0", "5"), ("four", "5"), ("2.5", "5"), ("4", "wide"), ("4", "-1")] {
        let note = arrange_selected_as_grid(&mut c, rows, spacing, true, false).unwrap_err();
        assert!(note.starts_with("Rows") || note.starts_with("Spacing"), "{rows} {spacing}: {note}");
    }
    let note = arrange_selected_as_grid(&mut c, "1", "5", true, false).unwrap_err();
    assert_eq!(note, sph_core::ceiling_grid::GridError::DoesNotFit.message());
    assert_eq!(c.layout, start);

    // 4 rows of 5, long side along the room's length, 5 cm apart, centred where they were.
    assert!(edit(&mut c, |c| arrange_selected_as_grid(c, "4", "5", true, false).is_ok()));
    let panels = c.layout.objects[2..].to_vec();
    assert!(all_inside(&c.layout));
    assert!(panels.iter().all(|o| (o.w - 0.6).abs() < 1e-9 && (o.d - 1.2).abs() < 1e-9));
    for (i, o) in panels.iter().enumerate() {
        let (row, col) = ((i / 5) as f64, (i % 5) as f64);
        assert!((o.x - (panels[0].x + 0.65 * col)).abs() < 1e-9, "{i}: {o:?}");
        assert!((o.y - (panels[0].y + 1.25 * row)).abs() < 1e-9, "{i}: {o:?}");
    }
    // The grid is 3.2 m × 4.95 m: it fits in the 4.5 m × 6 m room around where the panels were.
    let now_at = c.layout.objects_centre(&c.layout.ceiling_panel_indices()).unwrap();
    assert!((now_at.0 - was_at.0).abs() < 1e-9 && (now_at.1 - was_at.1).abs() < 1e-9, "{was_at:?} {now_at:?}");
    // Each panel keeps what is its own; nothing else in the room moves.
    assert_eq!(panels[3].thickness, Some(0.025));
    assert_eq!(panels[4].air_gap, Some(0.05));
    assert_eq!(c.layout.objects[..2], start.objects[..2]);
    assert_eq!(c.selection.len(), 20);
    undo(&mut c);
    assert_eq!(c.layout, start);
    assert!(!c.undo.can_undo());

    // 3 rows of 7, 7 and 6: the last row is centred. Long side along the room's width does not
    // fit in three rows (7 × 1.2 m), in seven it does.
    assert!(arrange_selected_as_grid(&mut c, "3", "0", false, true).is_err());
    assert!(edit(&mut c, |c| arrange_selected_as_grid(c, "3", "0", true, true).is_ok()));
    let panels = c.layout.objects[2..].to_vec();
    assert!(all_inside(&c.layout));
    assert!((panels[14].x - (panels[0].x + 0.3)).abs() < 1e-9 && (panels[19].x - (panels[14].x + 3.0)).abs() < 1e-9);
    // Centred on the listening area, as near as the walls allow: the middle of the room across.
    let spot = c.layout.ceiling_panel_spot();
    let now_at = c.layout.objects_centre(&c.layout.ceiling_panel_indices()).unwrap();
    assert!((now_at.0 - spot.0).abs() < 1e-9, "{spot:?} {now_at:?}");
    assert!(edit(&mut c, |c| arrange_selected_as_grid(c, "7", "2 in", false, true).is_ok()));
    let panels = c.layout.objects[2..].to_vec();
    assert!(all_inside(&c.layout));
    assert!(panels.iter().all(|o| (o.w - 1.2).abs() < 1e-9 && (o.d - 0.6).abs() < 1e-9));
    assert!((panels[1].x - panels[0].x - 1.2508).abs() < 1e-9 && (panels[3].y - panels[0].y - 0.6508).abs() < 1e-9);

    // In an L-shaped room every panel stays inside the outline.
    let mut lay = start.clone();
    lay.room = RoomDims::new(4.5, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 1.5,
        cut_length: 2.0,
    });
    lay.clamp_into_room();
    let l_start = lay.clone();
    let mut c = cloud_controller(lay);
    // 4 rows of 5 are 3.2 m wide and 4.95 m long: too long beside the cutout, too wide before it.
    assert!(arrange_selected_as_grid(&mut c, "4", "5", true, false).is_err());
    assert_eq!(c.layout, l_start);
    // 5 rows of 4 (2.55 m × 6.2 m) are too long as well; 3 rows of 7 fit in front of the cutout.
    assert!(arrange_selected_as_grid(&mut c, "5", "5", true, false).is_err());
    assert!(edit(&mut c, |c| arrange_selected_as_grid(c, "3", "2", true, false).is_ok()));
    assert!(all_inside(&c.layout), "{:?}", &c.layout.objects[2..]);
    let panels = c.layout.objects[2..].to_vec();
    assert!(panels.iter().all(|o| o.y + o.d <= 4.0 + 1e-9), "all in front of the cutout");
    assert!((panels[1].x - panels[0].x - 0.62).abs() < 1e-9 && (panels[7].y - panels[0].y - 1.22).abs() < 1e-9);
    undo(&mut c);
    assert_eq!(c.layout, l_start);
}

#[test]
fn dragging_a_selected_ceiling_panel_moves_the_selection_with_it() {
    let mut c = cloud_controller(cloud_layout(10));
    let start = c.layout.clone();
    let first = object_item(&c.layout, 2);
    let dragged = first + 6;
    let centre = |lay: &Layout, i: usize| lay.objects[object_index(lay, i).unwrap()].centre();
    let offsets = |lay: &Layout| -> Vec<(f64, f64)> {
        let (x0, y0) = centre(lay, first);
        (first..first + 10).map(|i| (centre(lay, i).0 - x0, centre(lay, i).1 - y0)).collect()
    };
    let near = |a: &[(f64, f64)], b: &[(f64, f64)]| {
        a.iter().zip(b).all(|(p, q)| (p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9)
    };

    // The press keeps the selection; the move takes all ten panels along by the same step.
    c.selection.press_item(dragged);
    assert_eq!(c.selection.len(), 10);
    c.drag_start_layout = Some(c.layout.clone());
    let (px, py) = centre(&c.layout, dragged);
    move_dragged(&mut c, dragged, px + 0.30, py + 0.20);
    for i in first..first + 10 {
        let (a, b) = (centre(&start, i), centre(&c.layout, i));
        assert!((b.0 - a.0 - 0.30).abs() < 1e-9 && (b.1 - a.1 - 0.20).abs() < 1e-9, "{i}: {a:?} {b:?}");
    }
    // The sofa and the wall panel are not selected: they stay.
    assert_eq!(c.layout.objects[..2], start.objects[..2]);
    // Each move starts from where the drag began, not from the last move.
    move_dragged(&mut c, dragged, px - 0.10, py);
    assert!((centre(&c.layout, first).0 - centre(&start, first).0 + 0.10).abs() < 1e-9);

    // At a wall the whole selection stops: the panels keep their places among themselves.
    move_dragged(&mut c, dragged, px + 3.0, py + 5.0);
    assert!(near(&offsets(&c.layout), &offsets(&start)));
    let right = c.layout.objects[2..].iter().map(|o| o.x + o.w).fold(0.0, f64::max);
    let back = c.layout.objects[2..].iter().map(|o| o.y + o.d).fold(0.0, f64::max);
    assert!((right - 4.5).abs() < 1e-9 && (back - 6.0).abs() < 1e-9, "{right} {back}");
    // What the plan reads back for the dragged panel is where it is.
    let item = build_items_with_locks(&c.layout, &c.selection, &c.axis_locks)[dragged].clone();
    assert!((f64::from(item.x) - centre(&c.layout, dragged).0).abs() < 1e-5);

    // The seat and a speaker in the selection go along; a panel with a locked axis stays on it.
    c.layout = start.clone();
    c.selection.toggle_item(0);
    c.selection.toggle_item(1);
    c.axis_locks.insert(first, (true, false));
    move_dragged(&mut c, dragged, px + 0.25, py + 0.15);
    assert!(
        (c.layout.seat.x - start.seat.x - 0.25).abs() < 1e-9 && (c.layout.seat.y - start.seat.y - 0.15).abs() < 1e-9
    );
    let (sp0, sp1) = (start.speakers[0].pos, c.layout.speakers[0].pos);
    assert!((sp1.x - sp0.x - 0.25).abs() < 1e-9 && (sp1.y - sp0.y - 0.15).abs() < 1e-9);
    assert_eq!(c.layout.speakers[1].pos, start.speakers[1].pos);
    let (a, b) = (centre(&start, first), centre(&c.layout, first));
    assert!((b.0 - a.0).abs() < 1e-9 && (b.1 - a.1 - 0.15).abs() < 1e-9);
    c.axis_locks.clear();

    // A ceiling panel that is the only selected item moves alone, as before.
    c.layout = start.clone();
    c.selection.select_single(dragged);
    move_dragged(&mut c, dragged, px + 0.30, py);
    assert!((centre(&c.layout, dragged).0 - px - 0.30).abs() < 1e-9);
    assert_eq!(centre(&c.layout, first), centre(&start, first));
    // So does a floor object dragged while several items are selected.
    c.layout = start.clone();
    select_ceiling_panels(&mut c);
    let sofa = object_item(&c.layout, 0);
    c.selection.toggle_item(sofa);
    let (sx, sy) = centre(&c.layout, sofa);
    move_dragged(&mut c, sofa, sx - 0.4, sy);
    assert!((centre(&c.layout, sofa).0 - sx + 0.4).abs() < 1e-9);
    assert_eq!(c.layout.objects[2..], start.objects[2..]);
}

/// The room of [`plan_timings_with_many_ceiling_panels`]: a 5.2 m × 7.4 m 5.1 room with a sofa,
/// a rug, a cabinet and a wall panel, then `n` ceiling panels 2.5 cm thick with a 5 cm air gap.
fn timing_layout(room: RoomDims, n: usize) -> Layout {
    let mut lay = Layout::preset(room, LayoutPreset::Surround51);
    lay.objects = vec![
        RoomObject::new(ObjectKind::Sofa, 2.6, 5.4),
        RoomObject::new(ObjectKind::Rug, 2.6, 3.4),
        RoomObject::new(ObjectKind::Cabinet, 2.6, 0.4),
        RoomObject::sized(ObjectKind::Panel10, 0.0, 3.0, 0.10, 1.20),
    ];
    lay.objects.extend((0..n).map(|i| {
        let (col, row) = ((i % 5) as f64, (i / 5) as f64);
        let p = RoomObject::ceiling_panel(ObjectKind::Panel5, 0.5 + 0.62 * col, 0.45 + 0.62 * row, false);
        RoomObject { w: 0.6, d: 0.6, air_gap: Some(0.05), ..p }.with_thickness(Some(0.025))
    }));
    lay.clamp_into_room();
    lay
}

/// Prints how long the plan's own work takes with 0, 20 and 40 ceiling panels, all selected.
/// `cargo test -p sph-app plan_timings_with_many_ceiling_panels -- --ignored --nocapture`
#[test]
#[ignore]
fn plan_timings_with_many_ceiling_panels() {
    let ms = timing_ms;
    let box_room = RoomDims::new(5.2, 7.4, 2.7);
    let l_room =
        box_room.with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 1.2, cut_length: 1.2 });
    let sloped = l_room.with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.3 });
    let cancel = AtomicBool::new(false);
    println!("=== Plan timings with ceiling panels, all selected (ms) ===");
    println!(
        "room     panels  analyze*  drag*  items  markers  cards  group  move  under  cost  |  analyze(cached)  simulate"
    );
    for (name, room) in [("box", box_room), ("L", l_room), ("L+slope", sloped)] {
        for n in [0, 20, 40] {
            let lay = timing_layout(room, n);
            assert_eq!(lay.ceiling_panel_indices().len(), n);
            let mut c = cloud_controller(lay.clone());
            c.show_reflections = true;
            if n == 0 {
                c.selection.select_all(item_count(&lay));
            }
            // A treatment piece a little further along at every run, as while one is dragged:
            // the room's bass model is worked out anew each time.
            let moved = lay.objects.len() - 1;
            let mut step = 0;
            let mut nudged = || {
                step += 1;
                let mut l = lay.clone();
                l.objects[moved].y += 1e-4 * f64::from(step);
                l
            };
            let analyze_ms = ms(&mut || drop(analyze(&nudged())), 5);
            let drag_ms = ms(&mut || drop(analyze_drag(&nudged(), Some(80.0))), 5);
            let cached_ms = ms(&mut || drop(analyze(&lay)), 5);
            let sim_ms = ms(&mut || drop(acoustics::simulate(&lay, &SimOptions::default(), &cancel)), 2);
            let items_ms = ms(&mut || drop(build_items_with_locks(&c.layout, &c.selection, &c.axis_locks)), 50);
            let markers_ms = ms(&mut || drop(prepare_guides_and_markers(&mut c)), 50);
            let cards_ms = ms(
                &mut || drop(build_selected_cards(&c.layout, &c.analysis, &c.selection, false, false, &c.axis_locks)),
                20,
            );
            let group_ms = ms(&mut || drop(build_ceiling_tools(&c.layout, &c.selection)), 50);
            let dragged = item_count(&lay) - 1;
            let (px, py) = lay.objects[moved].centre();
            let items: Vec<usize> = c.selection.items().to_vec();
            let move_ms = ms(
                &mut || {
                    let mut l = lay.clone();
                    move_selection(&mut l, &lay, &items, dragged, px + 0.1, py + 0.1, false, &c.axis_locks);
                },
                50,
            );
            let under_ms = ms(&mut || assert!(item_ops::floor_object_under(&lay, 2.6, 3.4, 0.02).is_some()), 200);
            let cost_ms = ms(&mut || drop(sim_cost::estimate_sim_cost(&lay)), 200);
            println!(
                "{name:<7}  {n:>6}  {analyze_ms:>8.2}  {drag_ms:>5.2}  {items_ms:>5.3}  {markers_ms:>7.3}  \
                 {cards_ms:>5.3}  {group_ms:>5.3}  {move_ms:>4.3}  {under_ms:>5.4}  {cost_ms:>4.4}  |  \
                 {cached_ms:>15.2}  {sim_ms:>8.1}"
            );
        }
    }
    println!("* analyze and drag: with a treatment piece moved since the last run");
}

#[test]
fn a_value_typed_on_the_group_card_goes_only_to_the_selection_it_was_typed_for() {
    let _units = test_units::metric();
    let mut c = test_controller(cloud_layout(4));
    let first = object_item(&c.layout, 2);
    for i in 0..2 {
        c.selection.toggle_item(first + i);
    }
    let tag = build_ceiling_tools(&c.layout, &c.selection).group.tag;
    assert!(group_is(&c, tag));
    // Another panel joins the selection before the typed value arrives: it is not theirs.
    c.selection.toggle_item(first + 2);
    assert!(!group_is(&c, tag));
    assert_ne!(build_ceiling_tools(&c.layout, &c.selection).group.tag, tag);
    // Back to the two it was typed for.
    c.selection.toggle_item(first + 2);
    assert!(group_is(&c, tag));
    // Two others, or no group at all.
    c.selection.clear();
    assert!(!group_is(&c, tag));
    for i in 2..4 {
        c.selection.toggle_item(first + i);
    }
    assert!(!group_is(&c, tag));
}

#[test]
fn a_selection_that_is_not_all_ceiling_panels_says_why_there_is_no_grid() {
    use sph_core::ceiling_grid::GridError;
    let mut c = cloud_controller(cloud_layout(4));
    let start = c.layout.clone();
    // Four ceiling panels and a sofa: enough is selected, but not only ceiling panels.
    let sofa = object_item(&c.layout, 0);
    c.selection.toggle_item(sofa);
    let note = arrange_selected_as_grid(&mut c, "2", "5", true, false).unwrap_err();
    assert_eq!(note, GridError::NotCeilingPanels.message());
    // The seat with the panels: the same.
    c.selection.toggle_item(sofa);
    c.selection.toggle_item(0);
    let note = arrange_selected_as_grid(&mut c, "2", "5", true, false).unwrap_err();
    assert_eq!(note, GridError::NotCeilingPanels.message());
    // One ceiling panel alone: too few.
    c.selection.select_single(object_item(&c.layout, 2));
    let note = arrange_selected_as_grid(&mut c, "2", "5", true, false).unwrap_err();
    assert_eq!(note, GridError::TooFewPanels.message());
    assert_eq!(c.layout, start);
}

#[test]
fn a_copy_of_a_ceiling_panel_does_not_lie_over_a_ceiling_panel() {
    let apart = |a: &RoomObject, b: &RoomObject| {
        a.x + a.w <= b.x + 1e-9 || b.x + b.w <= a.x + 1e-9 || a.y + a.d <= b.y + 1e-9 || b.y + b.d <= a.y + 1e-9
    };
    let all_apart = |lay: &Layout| {
        let panels: Vec<_> = lay.objects.iter().filter(|o| o.is_ceiling_panel()).collect();
        panels.iter().enumerate().all(|(i, a)| panels[i + 1..].iter().all(|b| apart(a, b)))
    };
    // One panel: the copy hangs beside it, a small gap away.
    let mut lay = cloud_layout(1);
    let src = lay.objects[2];
    assert_eq!(item_ops::duplicate_objects_in_layout(&mut lay, &[src]), vec![3]);
    let copy = lay.objects[3];
    assert!((copy.x - src.x - src.w - 0.05).abs() < 1e-9 && (copy.y - src.y).abs() < 1e-9, "{copy:?}");
    assert_eq!(RoomObject { x: src.x, y: src.y, ..copy }, src);
    assert!(all_apart(&lay));
    // Copied again, the next one goes to the nearest place that is still free.
    item_ops::duplicate_objects_in_layout(&mut lay, &[src]);
    assert!(all_apart(&lay));
    assert_eq!(lay.objects[4], lay.objects[4].clamped(lay.room));

    // A row of five that leaves no room beside it: the copies go behind it by one step, so they
    // are a row as well.
    let mut lay = cloud_layout(5);
    let sources = lay.objects[2..].to_vec();
    let added = item_ops::duplicate_objects_in_layout(&mut lay, &sources);
    assert_eq!(added, vec![7, 8, 9, 10, 11]);
    let step = |k: usize| {
        let (a, b) = (sources[k], lay.objects[added[k]]);
        (((b.x - a.x) * 1e6).round() / 1e6, ((b.y - a.y) * 1e6).round() / 1e6)
    };
    assert_eq!(step(0), (0.0, 1.25));
    assert!((1..5).all(|k| step(k) == step(0)));
    assert!(all_apart(&lay));
    assert!(lay.objects.iter().all(|o| *o == o.clamped(lay.room)));

    // A sofa copied with a ceiling panel is placed as before, a step from its own.
    let mut lay = cloud_layout(1);
    let (sofa, panel) = (lay.objects[0], lay.objects[2]);
    let added = item_ops::duplicate_objects_in_layout(&mut lay, &[sofa, panel]);
    let copy = lay.objects[added[0]];
    assert!((copy.x - sofa.x - 0.25).abs() < 1e-9 && (copy.y - sofa.y - 0.25).abs() < 1e-9, "{copy:?}");
    assert!(all_apart(&lay));

    // No free place under the ceiling: the copy is placed as before, inside the room.
    let mut lay = cloud_layout(0);
    let full = RoomObject {
        x: 0.0,
        y: 0.0,
        w: 4.5,
        d: 6.0,
        ..RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true)
    };
    lay.objects.push(full);
    let added = item_ops::duplicate_objects_in_layout(&mut lay, &[full]);
    let copy = lay.objects[added[0]];
    assert!(copy.is_ceiling_panel() && copy == copy.clamped(lay.room), "{copy:?}");
}
