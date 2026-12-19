//! Panels under the ceiling in the Room planner: the card, the plan items and markers, the
//! marker click, the picker entry, and saved files.

use super::*;
use sph_core::planner::Mount;

/// A 10 cm ceiling panel, 0.6 m × 1.2 m, above the middle of the room.
fn ceiling_panel() -> RoomObject {
    RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true)
}

fn cards(c: &Controller) -> Vec<PlannerSelectedCard> {
    build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
}

/// The ceiling reflection markers of the layout and what a click on each does.
pub(super) fn ceiling_markers(c: &Controller) -> Vec<(PlannerMarker, sph_core::planner::CeilingReflection)> {
    let (_, markers, actions) = build_guides_and_markers(&c.layout, &c.analysis, None, true, None);
    assert_eq!(markers.len(), actions.len());
    let mut out = Vec::new();
    for (m, action) in markers.into_iter().zip(actions) {
        match action {
            MarkerAction::ToggleCeilingPanel(r) => {
                assert_eq!(m.kind, 6, "{}", m.label);
                out.push((m, r));
            }
            _ => assert_ne!(m.kind, 6, "{}", m.label),
        }
    }
    out
}

/// `layout` as planner.json holds it.
fn saved_planner(layout: Layout) -> SavedPlanner {
    SavedPlanner { area_index: layout.area as i32, eq_index: layout.eq.index(), layout, ..SavedPlanner::default() }
}

#[test]
fn files_saved_without_ceiling_panels_load_and_save_unchanged() {
    // What a version without ceiling panels wrote: no such text anywhere in it.
    let saved = saved_planner(treated_layout());
    let old_json = serde_json::to_string_pretty(&saved).unwrap();
    assert!(!old_json.contains("mount"), "{old_json}");
    let mut back: SavedPlanner = serde_json::from_str(&old_json).unwrap();
    back.sanitize();
    assert!(back.layout.objects.iter().all(|o| o.mount == Mount::Wall));
    assert_eq!(back.layout.objects, saved.layout.objects);
    // Once read, it is written back and read again without a change.
    let json = serde_json::to_string_pretty(&back).unwrap();
    assert_eq!(json, old_json);
    let mut again: SavedPlanner = serde_json::from_str(&json).unwrap();
    again.sanitize();
    assert_eq!(again, back);
    assert_eq!(serde_json::to_string_pretty(&again).unwrap(), json);
    let file = serde_json::to_string_pretty(&LayoutFile::new(back.layout.clone())).unwrap();
    assert!(!file.contains("mount"));
    assert_eq!(LayoutFile::parse(&file).unwrap(), back.layout);

    // A ceiling panel is saved as one, in planner.json and in an exported room file.
    let mut lay = treated_layout();
    lay.objects.push(RoomObject { air_gap: Some(0.10), ..ceiling_panel() });
    let saved = saved_planner(lay.clone());
    let json = serde_json::to_string_pretty(&saved).unwrap();
    assert_eq!(json.matches("\"mount\": \"Ceiling\"").count(), 1, "{json}");
    let mut back: SavedPlanner = serde_json::from_str(&json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.objects, lay.objects);
    assert!(back.layout.objects[3].is_ceiling_panel() && !back.layout.objects[0].is_ceiling_panel());
    let file = serde_json::to_string_pretty(&LayoutFile::new(lay.clone())).unwrap();
    assert_eq!(LayoutFile::parse(&file).unwrap().objects, lay.objects);

    // In a file, the mount on anything but a 5/10/15 cm panel is dropped on loading, and so are
    // a ceiling panel's height and the height it would hang at on a wall.
    lay.objects[2].mount = Mount::Ceiling;
    lay.objects[3].h = 1.4;
    lay.objects[3].bottom = Some(0.5);
    let edited = serde_json::to_string_pretty(&saved_planner(lay.clone())).unwrap();
    assert_eq!(edited.matches("\"mount\": \"Ceiling\"").count(), 2, "{edited}");
    let mut back: SavedPlanner = serde_json::from_str(&edited).unwrap();
    back.sanitize();
    assert_eq!(back.layout.objects[2].mount, Mount::Wall);
    assert_eq!(back.layout.objects[2].kind, ObjectKind::Desk);
    assert_eq!((back.layout.objects[3].h, back.layout.objects[3].bottom), (0.0, None));
    assert_eq!(serde_json::to_string_pretty(&back).unwrap(), json);
}

#[test]
fn a_ceiling_panel_card_has_size_thickness_type_and_air_gap() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    lay.objects = vec![ceiling_panel(), RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60)];
    let mut c = test_controller(lay);
    let (panel, wall_panel) = (object_item(&c.layout, 0), object_item(&c.layout, 1));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;

    let shown = cards(&c);
    let card = &shown[panel];
    assert_eq!(card.title.as_str(), "10 cm ceiling panel");
    assert!(card.is_ceiling_panel && card.is_wall_panel && card.is_treatment && card.rotatable);
    assert_eq!(card.panel_thickness_index, 1);
    assert_eq!((card.label_2.as_str(), card.label_3.as_str()), ("WIDTH", "LENGTH"));
    assert_eq!((card.z_text.as_str(), card.depth_text.as_str()), ("0.60", "1.20"));
    // No panel height, no height above the floor, no "Top at" line.
    assert!(card.height_text.is_empty() && card.panel_bottom_text.is_empty() && card.panel_top_text.is_empty());
    assert!(card.air_gap_enabled);
    assert_eq!(card.air_gap_text.as_str(), "0 cm");
    assert_eq!(card.air_gap_note.as_str(), format!("Underside at {}", units::len(2.5)));
    assert!(card.detail.contains("Flush under the ceiling") && !card.detail.contains("Air gap"), "{}", card.detail);
    assert!(card.detail.contains("ceiling absorber") && card.detail.contains("10 cm thick"), "{}", card.detail);
    // The wall panel next to it keeps its own card.
    assert!(shown[wall_panel].is_wall_panel && !shown[wall_panel].is_ceiling_panel);
    assert!(!shown[wall_panel].height_text.is_empty() && !shown[wall_panel].panel_top_text.is_empty());

    // The fields of a wall panel's card do nothing to it.
    assert!(!selection_actions::apply_height_for_item(&mut c, panel, "1.0"));
    assert!(!selection_actions::apply_panel_bottom_for_item(&mut c, panel, "0.5"));
    assert!(!selection_actions::apply_panel_centre_on_ear(&mut c, panel));
    assert_eq!(c.layout.objects[0], ceiling_panel());

    // The air gap lowers the panel: units and sums as in the wall panel's field.
    let prev = c.layout.clone();
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "20cm"));
    assert!(near(c.layout.objects[0].air_gap.unwrap(), 0.20));
    c.push_undo_step(prev.clone());
    let shown = cards(&c);
    assert_eq!(shown[panel].air_gap_text.as_str(), "20 cm");
    assert_eq!(shown[panel].air_gap_note.as_str(), format!("Underside at {}", units::len(2.3)));
    let detail = shown[panel].detail.to_string();
    assert!(detail.contains(&format!("Air gap of {} above it", units::short(0.20))), "{detail}");
    assert!(detail.contains("Hung under the ceiling"), "{detail}");
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "5+5"));
    assert!(near(c.layout.objects[0].air_gap.unwrap(), 0.10));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "2 m"));
    assert!(near(c.layout.objects[0].air_gap.unwrap(), sph_core::planner::AIR_GAP_MAX_M));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "0"));
    assert_eq!(c.layout.objects[0].air_gap, None);
    // One undo step brings the first gap's layout back.
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, prev);
    // Under a 2.15 m ceiling the underside stays 1.9 m above the floor: 15 cm at most.
    c.layout.room = RoomDims::new(4.5, 6.0, 2.15);
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "25cm"));
    assert!((c.layout.objects[0].air_gap.unwrap() - 0.15).abs() < 1e-9);
    assert_eq!(cards(&c)[panel].air_gap_note.as_str(), format!("Underside at {}", units::len(1.9)));
    c.layout.room = RoomDims::new(4.5, 6.0, 2.6);
    c.layout.objects[0].air_gap = None;

    // The thickness selector changes the kind and nothing else.
    assert!(item_ops::apply_panel_thickness(&mut c, panel, 2));
    assert_eq!(c.layout.objects[0], RoomObject { kind: ObjectKind::Panel15, ..ceiling_panel() });
    assert!(!item_ops::apply_panel_thickness(&mut c, panel, 2));
    let shown = cards(&c);
    assert_eq!(shown[panel].title.as_str(), "15 cm ceiling panel");
    assert_eq!(shown[panel].panel_thickness_index, 2);
    assert_eq!(shown[panel].air_gap_note.as_str(), format!("Underside at {}", units::len(2.45)));

    // Resizing it through the card keeps its kind, however narrow it gets; a wall panel's kind
    // follows its thinner side.
    let (x, y) = (shown[panel].x_text.to_string(), shown[panel].y_text.to_string());
    assert!(selection_actions::apply_position_for_item(&mut c, panel, &x, &y, "0.10", "0.90"));
    let o = c.layout.objects[0];
    assert!(near(o.w, 0.10) && near(o.d, 0.90));
    assert!(o.kind == ObjectKind::Panel15 && o.is_ceiling_panel());
    let shown = cards(&c);
    let (x, y) = (shown[wall_panel].x_text.to_string(), shown[wall_panel].y_text.to_string());
    assert!(selection_actions::apply_position_for_item(&mut c, wall_panel, &x, &y, "0.05", "0.60"));
    assert_eq!(c.layout.objects[1].kind, ObjectKind::Panel5);

    // Rotate 90° swaps its sides and leaves it under the ceiling.
    assert!(selection_actions::apply_rotate_for_item(&mut c, panel));
    let o = c.layout.objects[0];
    assert!(near(o.w, 0.90) && near(o.d, 0.10) && o.is_ceiling_panel() && o.kind == ObjectKind::Panel15);

    // A panel type can be given to it like to a wall panel.
    let id = c.layout.add_panel_type("Hard board");
    assert!(c.layout.set_object_panel_type(0, Some(id)));
    assert_eq!(cards(&c)[panel].panel_type_index, panel_types::chooser_index(&c.layout, 0));
    assert!(cards(&c)[panel].panel_type_index > 0);
}

#[test]
fn the_plan_marks_ceiling_reflections_and_a_click_adds_or_removes_a_panel() {
    let _units = test_units::metric();
    let mut c = test_controller(sample_layout());
    c.show_reflections = true;

    // One marker per main speaker, with no ceiling panel in the room; none for the subwoofer.
    let marks = ceiling_markers(&c);
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[0].0.label.as_str(), "L ceiling reflection");
    assert_eq!(marks[1].0.label.as_str(), "R ceiling reflection");
    assert!(marks.iter().all(|(m, r)| !m.treated && !r.treated));
    // The point by hand: ceiling 2.6 m, tweeter 1.0 m, ears 1.1 m.
    let t = 1.6 / (1.6 + 1.5);
    let (px, py) = (1.1 + t * (2.25 - 1.1), 0.9 + t * (3.7 - 0.9));
    assert!((f64::from(marks[0].0.x) - px).abs() < 1e-5 && (f64::from(marks[0].0.y) - py).abs() < 1e-5);
    // Not shown with the reflections switched off.
    let (_, off, _) = build_guides_and_markers(&c.layout, &c.analysis, None, false, None);
    assert!(off.iter().all(|m| m.kind != 6));

    // A desk under the point, selected: the panel goes above it all the same.
    c.layout.objects.push(RoomObject::new(ObjectKind::Desk, px, py));
    c.run_analyze();
    let desk = object_item(&c.layout, 0);
    c.selection.select_single(desk);
    let prev = c.layout.clone();
    let r = ceiling_markers(&c)[0].1;
    let msg = item_ops::toggle_ceiling_panel_in_controller(&mut c, &r);
    c.push_undo_step(prev.clone());
    c.run_analyze();
    assert_eq!(msg, "Placed 10 cm ceiling panel (adjust thickness in Props).");
    assert_eq!(c.layout.objects.len(), 2);
    let o = c.layout.objects[1];
    assert!(o.is_ceiling_panel() && o.kind == ObjectKind::Panel10);
    // Long side along the room's length, as the line from the speaker to the seat mostly runs.
    assert!((o.w - 0.60).abs() < 1e-9 && (o.d - 1.20).abs() < 1e-9);
    let (cx, cy) = o.centre();
    assert!((cx - px).abs() < 1e-6 && (cy - py).abs() < 1e-6);
    let panel = object_item(&c.layout, 1);
    assert_eq!((c.selection.primary(), c.selection.items()), (Some(panel), &[panel][..]));
    let marks = ceiling_markers(&c);
    assert!(marks[0].0.treated && !marks[1].0.treated);
    // Above the line from the speaker to the seat, it is not in the way of the direct sound.
    assert!(c.analysis.occluded.is_empty(), "{:?}", c.analysis.occluded);

    // A second click takes the panel away; the selection goes with it.
    let with_panel = c.layout.clone();
    c.selection.toggle_item(desk);
    let r = marks[0].1;
    let msg = item_ops::toggle_ceiling_panel_in_controller(&mut c, &r);
    c.push_undo_step(with_panel.clone());
    c.run_analyze();
    assert_eq!(msg, "Removed 10 cm ceiling panel.");
    assert_eq!(c.layout, prev);
    assert_eq!(c.selection.items(), &[desk]);
    assert!(ceiling_markers(&c).iter().all(|(m, _)| !m.treated));

    // Each click is one undo step.
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, with_panel);
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, prev);

    // Taking away a panel that is before another object keeps that object selected.
    c.layout.objects.insert(0, with_panel.objects[1]);
    c.run_analyze();
    let desk = object_item(&c.layout, 1);
    c.selection.select_single(desk);
    let r = ceiling_markers(&c)[0].1;
    assert!(r.treated);
    item_ops::toggle_ceiling_panel_in_controller(&mut c, &r);
    assert_eq!(c.layout.objects.len(), 1);
    assert_eq!(c.selection.primary(), Some(object_item(&c.layout, 0)));
    assert_eq!(c.layout.objects[0].kind, ObjectKind::Desk);

    // Near a wall the new panel is kept inside the room.
    c.layout.speakers[0].pos = Point3::new(0.2, 0.9, 1.0);
    c.layout.seat = Point3::new(0.3, 3.7, 1.1);
    c.run_analyze();
    let r = ceiling_markers(&c)[0].1;
    item_ops::toggle_ceiling_panel_in_controller(&mut c, &r);
    let o = *c.layout.objects.last().unwrap();
    assert!(o.is_ceiling_panel() && o.x.abs() < 1e-9 && (o.w - 0.60).abs() < 1e-9);
    assert_eq!(c.layout.ceiling_panel_over(r.x, r.y), Some(c.layout.objects.len() - 1));
}

#[test]
fn the_picker_adds_a_ceiling_panel_between_the_speakers_and_the_seat() {
    let mut c = test_controller(sample_layout());
    // A sofa where the panel goes: it is no obstacle.
    c.layout.objects.push(RoomObject::new(ObjectKind::Sofa, 2.25, 2.3));
    let prev = c.layout.clone();
    assert!(item_ops::add_ceiling_panel(&mut c));
    c.push_undo_step(prev.clone());
    let o = c.layout.objects[1];
    assert!(o.is_ceiling_panel() && o.kind == ObjectKind::Panel10);
    // Halfway between the middle of Left and Right (2.25, 0.9) and the seat (2.25, 3.7).
    let (cx, cy) = o.centre();
    assert!((cx - 2.25).abs() < 1e-9 && (cy - 2.3).abs() < 1e-9, "{cx} {cy}");
    assert!((o.w - 0.60).abs() < 1e-9 && (o.d - 1.20).abs() < 1e-9);
    assert_eq!(c.selection.primary(), Some(object_item(&c.layout, 1)));
    // Making the layout safe, as every edit does, leaves it where it is.
    let placed = c.layout.clone();
    c.layout.clamp_into_room();
    assert_eq!(c.layout, placed);
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, prev);
}

#[test]
fn a_ceiling_panel_on_the_plan_lies_over_other_items_and_lets_clicks_through() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    let rug = RoomObject::sized(ObjectKind::Rug, 1.0, 2.0, 2.5, 2.0);
    let desk = RoomObject::sized(ObjectKind::Desk, 1.5, 2.5, 1.2, 0.6);
    let wall_panel = RoomObject::sized(ObjectKind::Panel5, 0.0, 2.5, 0.05, 0.60);
    lay.objects = vec![desk, rug, RoomObject::ceiling_panel(ObjectKind::Panel10, 2.0, 3.0, true), wall_panel];
    let (desk_i, rug_i, panel_i, wall_i) =
        (object_item(&lay, 0), object_item(&lay, 1), object_item(&lay, 2), object_item(&lay, 3));

    let items = build_items(&lay, Some(panel_i));
    assert!(items[panel_i].ceiling && items[panel_i].kind == 7 && items[panel_i].selected);
    assert_eq!(items[panel_i].label.as_str(), "10 cm");
    assert_eq!(items[panel_i].name.as_str(), "10 cm ceiling panel");
    assert!((items[panel_i].width - 0.60).abs() < 1e-6 && (items[panel_i].depth - 1.20).abs() < 1e-6);
    assert!(items[panel_i].gap_x == 0.0 && items[panel_i].gap_y == 0.0);
    assert!(!items[wall_i].ceiling && !items[desk_i].ceiling && !items[0].ceiling && !items[1].ceiling);

    // Under the pointer on the panel: the desk over the rug, the rug alone, nothing; a ceiling
    // panel itself is never what is under one.
    assert_eq!(item_ops::floor_object_under(&lay, 2.0, 2.8, 0.0), Some(desk_i));
    assert_eq!(item_ops::floor_object_under(&lay, 2.0, 3.4, 0.0), Some(rug_i));
    lay.objects[1].y = 0.2;
    lay.objects[1].d = 1.0;
    assert_eq!(item_ops::floor_object_under(&lay, 2.0, 3.4, 0.0), None);
    // A thin panel is reached a little outside its edge, as it is drawn wider than it is.
    assert_eq!(item_ops::floor_object_under(&lay, 0.08, 2.8, 0.0), None);
    assert_eq!(item_ops::floor_object_under(&lay, 0.08, 2.8, 0.05), Some(wall_i));
    assert_eq!(item_ops::floor_object_under(&lay, 0.08, 2.8, f64::NAN), None);
    // With an air gap it is reached where it is drawn, off the wall, and not in the gap.
    lay.objects[3].air_gap = Some(0.30);
    let (gx, _) = items::plan_gap_offset(lay.room, &lay.objects[3]);
    assert!((gx - 0.30).abs() < 1e-6, "{gx}");
    assert_eq!(item_ops::floor_object_under(&lay, 0.32, 2.8, 0.0), Some(wall_i));
    assert_eq!(item_ops::floor_object_under(&lay, 0.02, 2.8, 0.0), None);
    lay.objects[3].air_gap = None;

    // Dragged over the seat, a speaker and the desk it goes where it is put.
    for (x, y) in [(lay.seat.x, lay.seat.y), (lay.speakers[0].pos.x, lay.speakers[0].pos.y), (2.1, 2.8)] {
        apply_item_move(&mut lay, panel_i, x, y, false);
        let (cx, cy) = lay.objects[2].centre();
        assert!((cx - x).abs() < 1e-9 && (cy - y).abs() < 1e-9, "{x} {y}: {cx} {cy}");
    }
    // Its footprint stays inside the room.
    apply_item_move(&mut lay, panel_i, 9.0, 9.0, false);
    let o = lay.objects[2];
    assert!((o.x + o.w - 4.5).abs() < 1e-9 && (o.y + o.d - 6.0).abs() < 1e-9 && o.is_ceiling_panel());
}

#[test]
fn a_ceiling_marker_knows_how_near_the_next_reflection_marker_is() {
    let mut c = test_controller(sample_layout());
    c.show_reflections = true;
    // Without a rug there are no floor markers: nothing near.
    assert!(ceiling_markers(&c).iter().all(|(m, _)| m.neighbour > 0.3 || m.neighbour < 0.0));
    // Tweeters at ear height over a rug: each floor point is right under its ceiling point.
    for sp in &mut c.layout.speakers {
        sp.pos.z = c.layout.seat.z;
    }
    c.layout.objects.push(RoomObject::sized(ObjectKind::Rug, 0.5, 1.0, 3.5, 4.0));
    c.run_analyze();
    let marks = ceiling_markers(&c);
    assert_eq!(marks.len(), 2);
    for (m, _) in &marks {
        assert!((0.0..1e-4).contains(&m.neighbour), "{}", m.neighbour);
    }
}
