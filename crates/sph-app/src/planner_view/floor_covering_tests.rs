//! The floor covering in the Room planner: the Floor chooser, undo, saved files, what waits for
//! a new simulation, the floor reflection markers and a rug's card.

use super::*;
use sph_core::floor_covering::FloorCovering;

/// `layout` as planner.json holds it.
fn saved_planner(layout: Layout) -> SavedPlanner {
    SavedPlanner { area_index: layout.area as i32, eq_index: layout.eq.index(), layout, ..SavedPlanner::default() }
}

/// The sample room with a small rug in the back-left corner, away from the floor reflections.
fn layout_with_rug() -> Layout {
    let mut lay = sample_layout();
    lay.objects.push(RoomObject::sized(ObjectKind::Rug, 0.2, 4.8, 1.0, 1.0));
    lay
}

#[test]
fn files_saved_without_a_floor_covering_load_and_save_unchanged() {
    // What this version writes for a hard floor: the floor covering is nowhere in it, as in a
    // file from before there was one. (The core tests read a fixed old layout text.)
    let saved = saved_planner(layout_with_rug());
    let old_json = serde_json::to_string_pretty(&saved).unwrap();
    assert!(!old_json.contains("floor_covering"), "{old_json}");
    let mut back: SavedPlanner = serde_json::from_str(&old_json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.floor_covering, FloorCovering::Hard);
    assert_eq!(back, saved);
    // Once read, it is written back and read again without a change.
    let json = serde_json::to_string_pretty(&back).unwrap();
    assert_eq!(json, old_json);
    let file = serde_json::to_string_pretty(&LayoutFile::new(back.layout.clone())).unwrap();
    assert!(!file.contains("floor_covering"));
    assert_eq!(LayoutFile::parse(&file).unwrap(), back.layout);

    // A carpet is saved with the room, in planner.json and in an exported room file.
    for (covering, written) in [
        (FloorCovering::ThinCarpet, "ThinCarpet"),
        (FloorCovering::Carpet, "Carpet"),
        (FloorCovering::CarpetOnUnderlay, "CarpetOnUnderlay"),
    ] {
        let mut lay = layout_with_rug();
        assert!(lay.set_floor_covering(covering));
        let json = serde_json::to_string_pretty(&saved_planner(lay.clone())).unwrap();
        assert!(json.contains(&format!("\"floor_covering\": \"{written}\"")), "{json}");
        let mut back: SavedPlanner = serde_json::from_str(&json).unwrap();
        back.sanitize();
        assert_eq!(back.layout, lay);
        assert_eq!(serde_json::to_string_pretty(&back).unwrap(), json);
        let file = serde_json::to_string_pretty(&LayoutFile::new(lay.clone())).unwrap();
        assert_eq!(LayoutFile::parse(&file).unwrap().floor_covering, covering);
        // Back on the hard floor the file is the old one again.
        assert!(back.layout.set_floor_covering(FloorCovering::Hard));
        assert_eq!(serde_json::to_string_pretty(&back).unwrap(), old_json);
    }
}

#[test]
fn the_floor_chooser_sets_the_covering_as_one_undo_step() {
    let (names, tips) = item_ops::floor_covering_choices();
    assert_eq!(names, ["Hard floor", "Thin carpet", "Carpet", "Carpet on underlay"]);
    assert_eq!(
        tips,
        ["Wood, laminate or tiles", "Thin carpet, glued down", "Carpet, no underlay", "Pile carpet on underlay"]
    );

    let mut c = test_controller(layout_with_rug());
    assert_eq!(prepare_full_patch(&mut c, true).floor_covering, Some(0));
    // The entry in use and one that is not in the list change nothing.
    assert!(!item_ops::apply_floor_covering(&mut c, 0));
    assert!(!item_ops::apply_floor_covering(&mut c, 4));
    assert!(!item_ops::apply_floor_covering(&mut c, -1));
    assert_eq!(c.layout, layout_with_rug());

    let hard = c.layout.clone();
    assert!(item_ops::apply_floor_covering(&mut c, 2));
    assert_eq!(c.layout.floor_covering, FloorCovering::Carpet);
    c.push_undo_step(hard.clone());
    let carpet = c.layout.clone();
    assert!(item_ops::apply_floor_covering(&mut c, 3));
    assert!(!item_ops::apply_floor_covering(&mut c, 3));
    c.push_undo_step(carpet.clone());
    assert_eq!(c.layout.floor_covering, FloorCovering::CarpetOnUnderlay);
    assert_eq!(prepare_full_patch(&mut c, false).floor_covering, Some(3));
    let underlay = c.layout.clone();
    // Nothing but the covering changed.
    assert_eq!(Layout { floor_covering: FloorCovering::Hard, ..underlay.clone() }, hard);

    // Undo goes back one covering at a time, redo forward again.
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, carpet);
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, hard);
    assert_eq!(prepare_full_patch(&mut c, true).floor_covering, Some(0));
    assert!(!c.undo.can_undo());
    let current = c.layout.clone();
    c.layout = c.undo.redo(current).unwrap();
    assert_eq!(c.layout, carpet);
    let current = c.layout.clone();
    c.layout = c.undo.redo(current).unwrap();
    assert_eq!(c.layout, underlay);
}

#[test]
fn a_new_floor_covering_waits_for_a_new_simulation() {
    let mut c = test_controller(layout_with_rug());
    c.show_reflections = true;
    let cancel = AtomicBool::new(false);
    let hard = acoustics::simulate(&c.layout, &SimOptions::default(), &cancel).unwrap();
    c.acoustics = Some(hard.clone());
    c.acoustics_for = Some(c.layout.clone());
    assert!(c.acoustics_for.as_ref() == Some(&c.layout));

    // The simulation of the hard floor is not that of the carpeted room.
    assert!(item_ops::apply_floor_covering(&mut c, 3));
    assert!(c.acoustics_for.as_ref() != Some(&c.layout));
    let carpet = acoustics::simulate(&c.layout, &SimOptions::default(), &cancel).unwrap();
    let mid = |a: &Acoustics| 0.5 * (a.rt60[2] + a.rt60[3]);
    assert!(mid(&carpet) < 0.8 * mid(&hard), "{} {}", mid(&carpet), mid(&hard));
    let row = |a: &Acoustics, name: &str| a.absorption.iter().any(|r| r.0 == name);
    assert!(row(&hard, "Floor") && !row(&hard, "Carpet on underlay"));
    assert!(row(&carpet, "Carpet on underlay") && !row(&carpet, "Floor"));
    // Back on the hard floor the earlier result holds again.
    assert!(item_ops::apply_floor_covering(&mut c, 0));
    assert!(c.acoustics_for.as_ref() == Some(&c.layout));
}

#[test]
fn only_a_carpet_that_absorbs_as_a_rug_does_treats_the_floor_reflections() {
    // Floor reflection markers (kind 3) show once there is a rug; this one lies off them.
    let treated = |covering: FloorCovering| -> Vec<bool> {
        let mut lay = layout_with_rug();
        lay.set_floor_covering(covering);
        let (_, markers, _) = build_guides_and_markers(&lay, &analyze(&lay), None, true, None);
        // The tooltip names the rug only for a point on the rug; none is here.
        assert!(markers.iter().all(|m| !m.on_rug), "{covering:?}");
        markers.iter().filter(|m| m.kind == 3).map(|m| m.treated).collect()
    };
    assert_eq!(treated(FloorCovering::Hard), [false, false]);
    assert_eq!(treated(FloorCovering::ThinCarpet), [false, false]);
    assert_eq!(treated(FloorCovering::Carpet), [false, false]);
    assert_eq!(treated(FloorCovering::CarpetOnUnderlay), [true, true]);

    // A rug under the points is named as the rug on a hard floor and on a carpet that absorbs
    // less than a rug. On carpet on underlay the rug adds next to nothing there, so the carpet
    // is named, and the rug's card says so.
    for covering in FloorCovering::ALL {
        let mut lay = sample_layout();
        lay.set_floor_covering(covering);
        let (w, l) = (lay.room.width, lay.room.length);
        lay.objects.push(RoomObject::sized(ObjectKind::Rug, 0.0, 0.0, w, l));
        let analysis = analyze(&lay);
        let (_, markers, _) = build_guides_and_markers(&lay, &analysis, None, true, None);
        let floor: Vec<_> = markers.iter().filter(|m| m.kind == 3).collect();
        let by_carpet = covering == FloorCovering::CarpetOnUnderlay;
        assert_eq!(floor.len(), 2, "{covering:?}");
        assert!(floor.iter().all(|m| m.treated && m.on_rug != by_carpet), "{covering:?}");
        assert_eq!(analysis.tips.iter().any(|t| t.text.contains("The rug covers")), !by_carpet, "{covering:?}");
        let card = build_selection_card(&lay, &analysis, Some(object_item(&lay, 0))).detail.to_string();
        assert_eq!(card.contains("The carpet under it already softens"), by_carpet, "{card}");
        assert_eq!(card.contains("Where it lies under a floor reflection"), !by_carpet, "{card}");
    }

    // Without a rug there are no floor markers, whatever the covering.
    let mut lay = sample_layout();
    lay.set_floor_covering(FloorCovering::Carpet);
    let (_, markers, _) = build_guides_and_markers(&lay, &analyze(&lay), None, true, None);
    assert!(markers.iter().all(|m| m.kind != 3));

    // The tip to move the rug under its marker goes with the markers that are not treated.
    let moves_rug = |covering: FloorCovering| {
        let mut lay = layout_with_rug();
        lay.set_floor_covering(covering);
        analyze(&lay).tips.iter().any(|t| t.text.contains("off the rug"))
    };
    assert!(moves_rug(FloorCovering::Hard) && moves_rug(FloorCovering::ThinCarpet) && moves_rug(FloorCovering::Carpet));
    assert!(!moves_rug(FloorCovering::CarpetOnUnderlay));
}

#[test]
fn a_rug_card_quotes_what_the_rug_adds_to_the_floor_under_it() {
    let _units = test_units::metric();
    let mut lay = layout_with_rug();
    let rug = object_item(&lay, 0);
    let detail = |lay: &Layout| build_selection_card(lay, &analyze(lay), Some(rug)).detail.to_string();
    // 1 m² of rug on the hard floor: (0.30 − 0.07 + 0.45 − 0.06) / 2 = 0.31 m² in the mids.
    assert!(detail(&lay).contains("as 0.3 m² of open window"), "{}", detail(&lay));
    // On a carpet without underlay: (0.30 − 0.21 + 0.45 − 0.26) / 2 = 0.14 m².
    lay.set_floor_covering(FloorCovering::Carpet);
    assert!(detail(&lay).contains("as 0.1 m² of open window"), "{}", detail(&lay));
    // On carpet with underlay the rug adds nothing in the mids, so nothing is quoted.
    lay.set_floor_covering(FloorCovering::CarpetOnUnderlay);
    assert!(!detail(&lay).contains("open window"), "{}", detail(&lay));
}

#[test]
fn a_speaker_preset_keeps_the_floor_covering_and_a_new_room_has_a_hard_floor() {
    let mut lay = layout_with_rug();
    lay.set_floor_covering(FloorCovering::ThinCarpet);
    for preset in LAYOUT_PRESETS {
        let next = lay.with_speaker_preset(preset);
        assert_eq!(next.floor_covering, FloorCovering::ThinCarpet);
        assert_eq!((next.room, next.rt60_s, next.area), (lay.room, lay.rt60_s, lay.area));
        assert_eq!(next.objects, lay.objects);
    }
    assert_eq!(Layout::default().floor_covering, FloorCovering::Hard);
}

/// The bass maps do not read the covering: the one that is shown stays. The clarity map and the
/// 3D simulation do read it, and so does the analysis (the floor reflection markers).
#[test]
fn a_new_floor_covering_keeps_the_bass_maps_and_renews_clarity() {
    let mut c = test_controller(layout_with_rug());
    c.acoustics_for = Some(c.layout.clone());
    let hard = c.layout.clone();
    let ask = |c: &mut Controller, map_mode: i32| {
        c.map_mode = map_mode;
        let kind = c.current_map_kind().expect("a map");
        let cells_per_m = c.idle_cells_per_m();
        c.heatmap_asked = Some(HeatmapJobRequest { layout: c.layout.clone(), kind, cells_per_m, is_coarse: false });
        assert!(c.map_is_current());
    };
    // Single-frequency bass map (mode 2) ignores the floor covering and stays current.
    c.layout = hard.clone();
    ask(&mut c, 2);
    for index in [3, 1, 2] {
        assert!(item_ops::apply_floor_covering(&mut c, index));
        assert!(c.map_is_current(), "map 2, covering {index}");
        assert!(c.acoustics_for.as_ref() != Some(&c.layout));
    }
    // Another edit next to the covering needs a new map.
    c.layout.speakers[0].pos.x += 0.2;
    assert!(!c.map_is_current());
    // Seat (0), Speaker (1), and Clarity maps include early-reflection scoring and follow the covering.
    for map_mode in [0, 1, MAP_CLARITY] {
        c.layout = hard.clone();
        ask(&mut c, map_mode);
        assert!(item_ops::apply_floor_covering(&mut c, 3));
        assert!(!c.map_is_current() && c.acoustics_for.as_ref() != Some(&c.layout), "map {map_mode}");
    }
    // The analysis follows the covering: carpet on underlay treats the floor reflections.
    let before = c.analysis.clone();
    c.run_analyze();
    assert!(before.floor_reflections.iter().all(|f| !f.treated));
    assert!(!c.analysis.floor_reflections.is_empty() && c.analysis.floor_reflections.iter().all(|f| f.treated));
}
