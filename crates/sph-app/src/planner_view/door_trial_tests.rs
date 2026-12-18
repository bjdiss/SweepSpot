//! The door trial in the Room planner: the switch and the build chooser on a door's card, undo,
//! and saved files.

use super::*;
use sph_core::planner::DoorBuild;

/// The sample room with a closed door in the left wall and one in the back wall.
fn layout_with_doors() -> Layout {
    let mut lay = sample_layout();
    lay.objects.push(RoomObject::sized(ObjectKind::Door, 0.0, 2.0, 0.9, 0.9));
    lay.objects.push(RoomObject::sized(ObjectKind::Door, 2.0, 5.1, 0.9, 0.9));
    lay
}

fn cards(c: &Controller) -> Vec<PlannerSelectedCard> {
    build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
}

#[test]
fn the_door_card_switches_the_trial_and_picks_the_build_as_undo_steps() {
    let mut c = test_controller(layout_with_doors());
    let door = object_item(&c.layout, 0);
    let other = object_item(&c.layout, 1);
    let start = c.layout.clone();
    assert!(cards(&c).iter().all(|k| !k.door_trial && k.door_build == 0));

    // The switch is the layout's: every door's card shows it.
    assert!(selection_actions::toggle_door_trial(&mut c));
    c.push_undo_step(start.clone());
    assert!(c.layout.door_trial);
    assert_eq!(Layout { door_trial: false, ..c.layout.clone() }, start);
    let shown = cards(&c);
    assert!(shown[door].openable && shown[door].door_trial && shown[other].door_trial);

    // The build is the door's own. One not in the list, the one in use, or an item that is not
    // a door changes nothing.
    let trial_on = c.layout.clone();
    assert!(!selection_actions::apply_door_build(&mut c, door, 3));
    assert!(!selection_actions::apply_door_build(&mut c, door, -1));
    assert!(!selection_actions::apply_door_build(&mut c, door, 0));
    assert!(!selection_actions::apply_door_build(&mut c, 0, 1));
    assert_eq!(c.layout, trial_on);
    assert!(selection_actions::apply_door_build(&mut c, door, 2));
    c.push_undo_step(trial_on.clone());
    assert_eq!(c.layout.objects[0].door_build, DoorBuild::SealedHeavy);
    assert_eq!(c.layout.objects[1].door_build, DoorBuild::HollowCore);
    let shown = cards(&c);
    assert_eq!((shown[door].door_build, shown[other].door_build), (2, 0));

    // Undo goes back one step at a time.
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, trial_on);
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, start);
    assert!(!c.undo.can_undo());
}

#[test]
fn the_trial_changes_the_analysis_and_a_new_speaker_preset_keeps_it() {
    let mut lay = layout_with_doors();
    lay.objects[0].open = true;
    let off = analyze(&lay);
    lay.door_trial = true;
    let on = analyze(&lay);
    assert!(on.curve.iter().zip(&off.curve).any(|(a, b)| (a.1 - b.1).abs() > 0.1));
    assert!(connect_selection::preset_layout(&lay, LayoutPreset::Stereo).door_trial);
}

#[test]
fn files_saved_without_the_trial_load_and_save_unchanged() {
    let saved = |layout: Layout| SavedPlanner {
        area_index: layout.area as i32,
        eq_index: layout.eq.index(),
        layout,
        ..SavedPlanner::default()
    };
    let plain = saved(layout_with_doors());
    let old_json = serde_json::to_string_pretty(&plain).unwrap();
    assert!(!old_json.contains("door_trial") && !old_json.contains("door_build"), "{old_json}");
    let mut back: SavedPlanner = serde_json::from_str(&old_json).unwrap();
    back.sanitize();
    assert_eq!(back, plain);
    assert_eq!(serde_json::to_string_pretty(&back).unwrap(), old_json);

    // With the trial on and a build chosen, both are kept.
    let mut lay = layout_with_doors();
    lay.door_trial = true;
    lay.objects[1].door_build = DoorBuild::Solid;
    let json = serde_json::to_string_pretty(&saved(lay.clone())).unwrap();
    assert!(json.contains("\"door_trial\": true") && json.contains("\"door_build\": \"Solid\""), "{json}");
    let mut back: SavedPlanner = serde_json::from_str(&json).unwrap();
    back.sanitize();
    assert_eq!(back.layout, lay);
}

/// A full map of the current kind, asked for the layout as it is now.
fn ask_for_map(c: &mut Controller, map_mode: i32) {
    c.map_mode = map_mode;
    let kind = c.current_map_kind().expect("a map");
    c.heatmap_asked =
        Some(HeatmapJobRequest { layout: c.layout.clone(), kind, cells_per_m: c.idle_cells_per_m(), is_coarse: false });
    assert!(c.map_is_current());
}

/// The switch and a door's build change the bass analysis and nothing else: the map that is
/// shown and the 3D simulation's result stay, and the analysis is new.
#[test]
fn the_switch_and_the_build_keep_the_map_and_the_simulation_and_renew_the_analysis() {
    let mut c = test_controller(layout_with_doors());
    let door = object_item(&c.layout, 0);
    c.show_reflections = true;
    let cancel = AtomicBool::new(false);
    c.acoustics = acoustics::simulate(&c.layout, &SimOptions::default(), &cancel);
    c.acoustics_for = Some(c.layout.clone());
    let start = c.layout.clone();
    let curve = |c: &Controller| c.analysis.curve.clone();
    let differ = |a: &[(f64, f64)], b: &[(f64, f64)]| a.iter().zip(b).any(|(x, y)| (x.1 - y.1).abs() > 0.01);

    for map_mode in [0, 1, 2, MAP_CLARITY] {
        c.layout = start.clone();
        c.run_analyze();
        let off = curve(&c);
        ask_for_map(&mut c, map_mode);

        // The switch.
        assert!(selection_actions::toggle_door_trial(&mut c));
        c.run_analyze();
        assert!(c.layout != start && c.map_is_current() && c.acoustics_current_for(&c.layout), "map {map_mode}");
        assert_eq!(c.analysis, analyze(&c.layout));
        let on = curve(&c);
        assert!(differ(&on, &off), "the bass curve follows the switch");
        // A door's build, with the trial on.
        assert!(selection_actions::apply_door_build(&mut c, door, 2));
        c.run_analyze();
        assert!(c.map_is_current() && c.acoustics_current_for(&c.layout), "map {map_mode}");
        assert!(differ(&curve(&c), &on), "the bass curve follows the build");
        // The reflections of the simulation are still drawn: the same guides as at the start.
        let guides = prepare_guides_and_markers(&mut c).0.len();
        let mut at_start = test_controller(start.clone());
        at_start.show_reflections = true;
        at_start.acoustics = c.acoustics.clone();
        at_start.acoustics_for = Some(start.clone());
        assert_eq!(guides, prepare_guides_and_markers(&mut at_start).0.len());

        // Opening a door is read by every map and by the simulation.
        let before = c.layout.clone();
        c.layout.objects[0].open = true;
        assert!(!c.map_is_current() && !c.acoustics_current_for(&c.layout), "map {map_mode}");
        c.layout = before;
        // So is a move of the seat next to the switch.
        c.layout.seat.y += 0.2;
        assert!(!c.map_is_current() && !c.acoustics_current_for(&c.layout));
    }

    // No map asked for, a coarse one, one of another kind or resolution: a new map is needed.
    c.layout = start.clone();
    ask_for_map(&mut c, 0);
    let asked = c.heatmap_asked.clone().unwrap();
    assert!(selection_actions::toggle_door_trial(&mut c));
    assert!(c.map_is_current());
    c.heatmap_asked = None;
    assert!(!c.map_is_current());
    c.heatmap_asked = Some(HeatmapJobRequest { is_coarse: true, ..asked.clone() });
    assert!(!c.map_is_current());
    c.heatmap_asked = Some(HeatmapJobRequest { cells_per_m: DRAG_CELLS_PER_M, ..asked.clone() });
    assert!(!c.map_is_current());
    c.heatmap_asked = Some(asked);
    c.map_mode = 2;
    assert!(!c.map_is_current());
    c.map_mode = MAP_OFF;
    assert!(!c.map_is_current());
}

/// With the trial on, the Open row's note says what an open door is for the bass curve.
#[test]
fn the_open_rows_note_follows_the_trial() {
    let card = include_str!("../../ui/planner_item_card.slint");
    let open_row = card.split("label: \"Open\";").nth(1).expect("the Open row");
    let open_row = &open_row[..open_row.find("toggled =>").expect("the end of the Open row")];
    assert!(open_row.contains("note-tip: root.card.door-trial"), "{open_row}");
    let (on, off) = open_row.split_once(": \"Open: the doorway absorbs everything").expect("both texts");
    assert!(on.contains("opening onto a large space") && on.contains("moves the room's bass resonances"), "{on}");
    assert!(off.contains("the bass prediction gets less reliable"), "{off}");
}
