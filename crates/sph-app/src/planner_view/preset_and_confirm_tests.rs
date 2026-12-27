//! Speaker layout preset preservation, delete-count notes, Reset/Import confirmations, and
//! start-up backup / unreadable `planner.json` recovery tests.

use super::*;

#[test]
fn saved_speakers_taken_away_by_a_layout_switch_load_cleaned() {
    let lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Surround51)
        .with_speaker_preset(LayoutPreset::Stereo);
    assert_eq!(lay.set_aside.len(), 4);
    let saved = SavedPlanner { layout: lay, ..SavedPlanner::default() };
    let mut json: serde_json::Value = serde_json::to_value(&saved).unwrap();
    // A hand-edited file: too many remembered speakers, one sub with a wild gain.
    let list = json["layout"]["set_aside"].as_array_mut().unwrap();
    let extra = list[0].clone();
    list.extend(std::iter::repeat_n(extra, sph_core::planner::SET_ASIDE_MAX));
    json["layout"]["set_aside"][1]["speaker"]["sub_tune"]["gain_db"] = serde_json::json!(500.0);
    let mut back: SavedPlanner = serde_json::from_value(json).unwrap_or_else(|e| panic!("{e}"));
    back.sanitize();
    assert_eq!(back.layout.set_aside.len(), sph_core::planner::SET_ASIDE_MAX);
    assert!(back.layout.set_aside.iter().all(|s| s.speaker.sub_tune.gain_db.abs() < 100.0));
    // Switching back after loading still brings the centre, sub and surrounds back.
    let five = back.layout.with_speaker_preset(LayoutPreset::Surround51);
    assert_eq!(five.speakers.len(), 6);
}

#[test]
fn a_layout_switch_keeps_the_same_items_selected() {
    let mut stereo = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    stereo.objects = vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.5), RoomObject::new(ObjectKind::Rug, 2.25, 3.0)];
    // Stereo: seat 0, L 1, R 2, sofa 3, rug 4. Select the sofa, the rug and R, the sofa last.
    let mut sel = SelectionState::single(2);
    sel.toggle_item(4);
    sel.toggle_item(3);
    sel.toggle_collapsed(4);

    let five = stereo.with_speaker_preset(LayoutPreset::Surround51);
    sel.remap(&item_map_after_speaker_switch(&stereo, &five));
    let sofa = object_item(&five, 0);
    let rug = object_item(&five, 1);
    assert_eq!(five.objects[0].kind, ObjectKind::Sofa);
    assert_eq!(sel.primary(), Some(sofa));
    assert_eq!(five.speakers[sel.items()[0] - 1], stereo.speakers[1]);
    assert_eq!(&sel.items()[1..], &[rug, sofa]);
    assert!(sel.is_collapsed(rug));

    // Back to stereo: the extra speakers go; a selected centre is dropped, the rest follow.
    sel.toggle_item(3);
    assert_eq!(five.speakers[2].role, sph_core::channels::Role::Center);
    let back = five.with_speaker_preset(LayoutPreset::Stereo);
    sel.remap(&item_map_after_speaker_switch(&five, &back));
    assert_eq!(sel.items(), &[2, 4, 3]);
    assert_eq!(sel.primary(), Some(3), "the centre was primary, so the last remaining item is");
    assert!(sel.is_collapsed(4));
}

#[test]
fn deleting_several_items_notes_how_many_and_that_ctrl_z_undoes_it() {
    assert_eq!(selection_actions::multi_delete_note(0), None);
    assert_eq!(selection_actions::multi_delete_note(1), None, "one item needs no note");
    assert_eq!(selection_actions::multi_delete_note(2).as_deref(), Some("Deleted 2 items (Ctrl+Z to undo)."));
    assert_eq!(selection_actions::multi_delete_note(27).as_deref(), Some("Deleted 27 items (Ctrl+Z to undo)."));
}

#[test]
fn reset_asks_first_only_when_it_would_remove_or_reset_something() {
    let fresh = Layout::default();
    assert_eq!(confirm::reset_warning(&fresh, &fresh), None, "a default room resets at once");

    // Other settings alone do not ask.
    let mut tuned = fresh.clone();
    tuned.crossover_hz = 100.0;
    assert_eq!(confirm::reset_warning(&tuned, &fresh), None);

    let mut furnished = fresh.clone();
    for k in 0..27 {
        furnished.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 0.5 + 0.1 * k as f64));
    }
    assert_eq!(
        confirm::reset_warning(&furnished, &fresh).as_deref(),
        Some("This removes 27 objects (Ctrl+Z to undo).")
    );

    let mut one = fresh.clone();
    one.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    one.room = RoomDims::new(5.0, 7.0, 2.6);
    assert_eq!(
        confirm::reset_warning(&one, &fresh).as_deref(),
        Some("This removes 1 object and resets the room (Ctrl+Z to undo).")
    );

    let mut moved = fresh.clone();
    moved.room = RoomDims::new(5.0, 7.0, 2.6);
    moved.speakers[0].pos.x += 0.3;
    moved.seat.y -= 0.4;
    assert_eq!(
        confirm::reset_warning(&moved, &fresh).as_deref(),
        Some("This resets the room, the speakers and the seat (Ctrl+Z to undo).")
    );

    // Wall panels alone ask too, and are named with the objects.
    let mut paneled = fresh.clone();
    for k in 0..8 {
        paneled.panels.push(sph_core::planner::Panel {
            wall: Wall::Left,
            at: 0.5 + 0.6 * k as f64,
            width: 0.6,
            coord: None,
        });
    }
    assert_eq!(
        confirm::reset_warning(&paneled, &fresh).as_deref(),
        Some("This removes 8 wall panels (Ctrl+Z to undo).")
    );
    paneled.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    paneled.seat.y -= 0.4;
    assert_eq!(
        confirm::reset_warning(&paneled, &fresh).as_deref(),
        Some("This removes 1 object and 8 wall panels, and resets the seat (Ctrl+Z to undo).")
    );

    // A changed floor covering alone asks too (Reset puts back the hard floor).
    let mut carpeted = fresh.clone();
    carpeted.set_floor_covering(sph_core::floor_covering::FloorCovering::Carpet);
    assert_eq!(confirm::reset_warning(&carpeted, &fresh).as_deref(), Some("This resets the room (Ctrl+Z to undo)."));
}

#[test]
fn import_asks_first_unless_the_room_is_the_default_one() {
    let fresh = Layout::default();
    let imported = Layout::preset(RoomDims::new(5.0, 7.0, 2.6), LayoutPreset::Stereo);
    assert_eq!(confirm::import_warning(&fresh, &imported, "room.json"), None, "a default room is replaced at once");

    let mut furnished = fresh.clone();
    furnished.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    furnished.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 2.0));
    assert_eq!(
        confirm::import_warning(&furnished, &imported, "room.json").as_deref(),
        Some("Importing room.json replaces the current room, including its 2 objects (Ctrl+Z to undo).")
    );
    assert_eq!(confirm::import_warning(&furnished, &furnished, "room.json"), None, "nothing would change");

    let mut moved = fresh.clone();
    moved.seat.y -= 0.4;
    assert_eq!(
        confirm::import_warning(&moved, &imported, "room.json").as_deref(),
        Some("Importing room.json replaces the current room, its speakers and its seat (Ctrl+Z to undo).")
    );

    let mut paneled = fresh.clone();
    paneled.panels.push(sph_core::planner::Panel { wall: Wall::Back, at: 2.0, width: 0.6, coord: None });
    assert_eq!(
        confirm::import_warning(&paneled, &imported, "room.json").as_deref(),
        Some("Importing room.json replaces the current room, including its 1 wall panel (Ctrl+Z to undo).")
    );
}

/// An empty folder of its own under the system's temporary folder.
fn fresh_temp_folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sph-startup-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn startup_load_backs_up_a_good_room_file_and_opens_the_default_room_without_one() {
    let dir = fresh_temp_folder("good");
    let path = dir.join("planner.json");
    let backup = dir.join("planner.backup.json");

    // No file yet: the default room, no message and no backup.
    let (s, note) = SavedPlanner::load_at_startup_from(&path);
    assert!(s.layout.objects.is_empty() && s.show_intro);
    assert!(note.is_none());
    assert!(!backup.exists());

    let mut layout = sample_layout();
    layout.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    let saved = SavedPlanner { layout, map_freq: 52.0, show_intro: false, ..SavedPlanner::default() };
    saved.save_to(&path).unwrap();
    let (s, note) = SavedPlanner::load_at_startup_from(&path);
    assert!(note.is_none());
    assert_eq!(s.layout.objects.len(), 1);
    assert!((s.map_freq - 52.0).abs() < 1e-9 && !s.show_intro);
    assert_eq!(std::fs::read(&backup).unwrap(), std::fs::read(&path).unwrap(), "the backup is a copy of the file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_load_keeps_an_unreadable_room_file_and_the_backup_aside() {
    let dir = fresh_temp_folder("unreadable");
    let path = dir.join("planner.json");
    let backup = dir.join("planner.backup.json");
    let good = SavedPlanner { layout: sample_layout(), ..SavedPlanner::default() };
    good.save_to(&backup).unwrap();
    std::fs::write(&path, "{ \"layout\": [not json").unwrap();

    let (s, note) = SavedPlanner::load_at_startup_from(&path);
    let note = note.expect("a message about the unreadable file");
    assert!(s.layout.objects.is_empty() && s.show_intro, "the default room opens");
    let kept = dir.join("planner.unreadable.json");
    let earlier = dir.join("planner.earlier.json");
    assert_eq!(note.kept.as_deref(), Some(kept.as_path()));
    assert_eq!(note.earlier.as_deref(), Some(earlier.as_path()));
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{ \"layout\": [not json");
    assert_eq!(std::fs::read(&earlier).unwrap(), std::fs::read(&backup).unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"layout\": [not json", "loading leaves the file as it is");
    let text = note.message();
    assert!(text.starts_with("The default room is open instead."));
    assert!(!text.contains("could not be read"), "the title already says that");
    assert!(text.contains(&kept.display().to_string()));
    assert!(text.contains(&earlier.display().to_string()) && text.contains("Import"));

    // A second unreadable start numbers the copies instead of overwriting the first ones.
    std::fs::write(&path, [0xff_u8, 0xfe, 0x00]).unwrap();
    let (_, note) = SavedPlanner::load_at_startup_from(&path);
    let note = note.unwrap();
    assert_eq!(note.kept.as_deref(), Some(dir.join("planner.unreadable-2.json").as_path()));
    assert_eq!(note.earlier.as_deref(), Some(dir.join("planner.earlier-2.json").as_path()));
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{ \"layout\": [not json", "the first copy is unchanged");
    assert_eq!(std::fs::read(dir.join("planner.unreadable-2.json")).unwrap(), [0xff_u8, 0xfe, 0x00]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_unreadable_room_message_says_when_the_file_could_not_be_kept() {
    let note = storage::UnreadableRoom { kept: None, earlier: None };
    let text = note.message();
    assert!(text.contains("could not be copied aside"));
    assert!(!text.contains("Import"));
}

#[test]
fn load_from_handles_sphroom_bare_layout_and_startup_rejects_empty_object() {
    let dir = fresh_temp_folder("rp03");
    let backup = dir.join("planner.backup.json");
    let good = SavedPlanner { layout: sample_layout(), ..SavedPlanner::default() };
    good.save_to(&backup).unwrap();

    // Empty JSON object must be quarantined on startup instead of overwriting backup.
    let empty_path = dir.join("planner.json");
    std::fs::write(&empty_path, "{}").unwrap();
    let (_, note) = SavedPlanner::load_at_startup_from(&empty_path);
    assert!(note.is_some(), "empty JSON object must be treated as unreadable");
    assert_eq!(std::fs::read(&backup).unwrap(), std::fs::read(dir.join("planner.earlier.json")).unwrap());

    // `.sphroom` LayoutFile preserves layout.area and layout.eq rather than resetting to defaults.
    let mut custom = sample_layout();
    custom.room = RoomDims::new(5.3, 6.8, 2.75);
    custom.area = 2;
    custom.eq = EqPlan::Full;
    let sphroom_path = dir.join("custom.sphroom");
    LayoutFile::new(custom.clone()).save(&sphroom_path).unwrap();
    let loaded = SavedPlanner::load_from(&sphroom_path).unwrap();
    assert!((loaded.layout.room.width - 5.3).abs() < 1e-9);
    assert_eq!(loaded.layout.area, 2);
    assert_eq!(loaded.layout.eq, EqPlan::Full);

    // Bare Layout JSON keeps the room dimensions instead of silently returning the default room.
    let bare_path = dir.join("bare.json");
    std::fs::write(&bare_path, serde_json::to_string(&custom).unwrap()).unwrap();
    let bare = SavedPlanner::load_from(&bare_path).unwrap();
    assert!((bare.layout.room.width - 5.3).abs() < 1e-9);
    assert_eq!(bare.layout.area, 2);
    assert_eq!(bare.layout.eq, EqPlan::Full);

    // SavedPlanner JSON without explicit area_index/eq_index keeps layout.area/eq intact.
    let partial_path = dir.join("partial.json");
    let partial = serde_json::json!({ "layout": custom });
    std::fs::write(&partial_path, serde_json::to_string(&partial).unwrap()).unwrap();
    let from_partial = SavedPlanner::load_from(&partial_path).unwrap();
    assert_eq!(from_partial.layout.area, 2);
    assert_eq!(from_partial.layout.eq, EqPlan::Full);

    let _ = std::fs::remove_dir_all(&dir);
}
