use super::distance_locks::{apply_item_move_with_locks, lr_indices, DistanceLocks};
use super::distance_ops::{build_stereo_geometry, set_head_to_lr_distance, set_lr_distance, set_speaker_head_distance};
use super::*;
use sph_core::planner::{analyze, Anchor, Layout, LayoutPreset, ObjectKind, PlannedSpeaker};
use sph_core::room::{CutoutCorner, Point3, RoomDims, SlopeWall};

fn stereo_layout() -> Layout {
    Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub)
}

#[test]
fn set_lr_distance_exact_symmetric_and_wall_shift() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    let old_mid_x = 0.5 * (lay.speakers[li].pos.x + lay.speakers[ri].pos.x);

    let res = set_lr_distance(&mut lay, 2.60, false);
    assert!(res.changed);
    assert!(res.clamped_note.is_none());
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - 2.60).abs() < 1e-3);
    let new_mid_x = 0.5 * (lay.speakers[li].pos.x + lay.speakers[ri].pos.x);
    assert!((new_mid_x - old_mid_x).abs() < 1e-3);

    // Move pair near left wall, then ask for 2.80 m: right speaker should extend further so exact 2.80 m is achieved.
    lay.speakers[li].pos.x = 0.30;
    lay.speakers[ri].pos.x = 1.50;
    let res2 = set_lr_distance(&mut lay, 2.80, false);
    assert!(res2.changed);
    assert!(res2.clamped_note.is_none());
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - 2.80).abs() < 1e-3);

    // Requesting wider than room clamps cleanly with an informative note.
    let res3 = set_lr_distance(&mut lay, 10.0, false);
    assert!(res3.clamped_note.is_some());
    assert!(lay.speakers[li].pos.x >= WALL_MARGIN_M - 1e-4);
    assert!(lay.speakers[ri].pos.x <= lay.room.width - WALL_MARGIN_M + 1e-4);
}

#[test]
fn set_lr_distance_with_head_lock_preserves_head_distance() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    // Equalize head distance first.
    set_head_to_lr_distance(&mut lay, 2.80, false);
    let d_head_before = lay.speakers[li].pos.dist(&lay.seat);
    assert!((d_head_before - 2.80).abs() < 1e-3);

    // Widen L–R to 2.80 m (equilateral 60° triangle) while head distance is locked.
    let res = set_lr_distance(&mut lay, 2.80, true);
    assert!(res.changed);
    assert!(res.clamped_note.is_none());
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - 2.80).abs() < 1e-3);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - 2.80).abs() < 1e-2);
    assert!((lay.speakers[ri].pos.dist(&lay.seat) - 2.80).abs() < 1e-2);

    // Asking for L–R wider than 2 * head_dist triggers a geometry clamp notice.
    let res_too_wide = set_lr_distance(&mut lay, 6.0, true);
    assert!(res_too_wide.clamped_note.is_some());
}

#[test]
fn tape_measure_two_step_lr_then_head_distance_is_exact_in_3d() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    // Distinct ear vs tweeter height to verify 3D Euclidean distance accuracy.
    lay.seat.z = 1.25;
    lay.speakers[li].pos.z = 0.85;
    lay.speakers[ri].pos.z = 0.85;

    let r1 = set_lr_distance(&mut lay, 2.10, false);
    assert!(r1.clamped_note.is_none());
    let r2 = set_head_to_lr_distance(&mut lay, 2.45, false);
    assert!(r2.clamped_note.is_none());

    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - 2.10).abs() < 1e-3);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - 2.45).abs() < 1e-3);
    assert!((lay.speakers[ri].pos.dist(&lay.seat) - 2.45).abs() < 1e-3);
}

#[test]
fn head_distance_shifts_speakers_when_seat_pinned_or_at_back_wall() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    let lr_before = lay.speakers[li].pos.dist(&lay.speakers[ri].pos);

    // Put seat right against back wall and ask for a longer head-to-speaker distance.
    lay.seat.y = 5.80;
    lay.speakers[li].pos.y = 2.50;
    lay.speakers[ri].pos.y = 2.50;
    let res = set_head_to_lr_distance(&mut lay, 4.20, false);
    assert!(res.changed);
    assert!(res.clamped_note.is_none());
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - lr_before).abs() < 1e-3);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - 4.20).abs() < 1e-3);
    assert!(lay.speakers[li].pos.y < 2.50, "speakers should slide forward when seat hits back wall");

    // Pinned seat: seat must not move at all; speakers shift instead.
    lay.seat_pinned = true;
    let pinned_seat = lay.seat;
    let res2 = set_head_to_lr_distance(&mut lay, 3.00, false);
    assert!(res2.changed);
    assert_eq!(lay.seat, pinned_seat);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - 3.00).abs() < 1e-3);
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - lr_before).abs() < 1e-3);
}

#[test]
fn per_speaker_head_distance_supports_asymmetric_lr_and_subwoofer() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    let r_before = lay.speakers[ri].pos;

    // Unmirrored & L–R unlocked: move ONLY Left to 2.20 m from head.
    let res = set_speaker_head_distance(&mut lay, 1 + li, 2.20, false, false);
    assert!(res.changed);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - 2.20).abs() < 1e-3);
    assert_eq!(lay.speakers[ri].pos, r_before, "right speaker must stay put when unmirrored");

    // Stereo geometry readout should flag the asymmetry.
    let a = analyze(&lay);
    let sg = build_stereo_geometry(&lay, &a);
    assert!(!sg.head_distance_note.is_empty());

    // Subwoofer distance to head: moves sub along Seat -> Sub ray.
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    let res_sub = set_speaker_head_distance(&mut lay, 1 + sub_idx, 3.10, true, false);
    assert!(res_sub.changed);
    assert!((lay.speakers[sub_idx].pos.dist(&lay.seat) - 3.10).abs() < 1e-3);
}

#[test]
fn lr_lock_drags_pair_rigidly_and_slides_along_walls_without_squishing() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    let seat_before = lay.seat;
    let lr_before = lay.speakers[li].pos.dist(&lay.speakers[ri].pos);
    let locks = DistanceLocks { lr: true, head: false };

    // Drag Left 40 cm right and 30 cm back: both L and R move rigidly, Seat stays put.
    let lx = lay.speakers[li].pos.x + 0.40;
    let ly = lay.speakers[li].pos.y + 0.30;
    apply_item_move_with_locks(&mut lay, 1 + li, lx, ly, true, locks);
    assert_eq!(lay.seat, seat_before);
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - lr_before).abs() < 1e-6);

    // Drag Left violently past the left wall and toward the back: must slide in Y without squishing L–R!
    let y_before = lay.speakers[li].pos.y;
    apply_item_move_with_locks(&mut lay, 1 + li, -2.0, y_before + 0.80, true, locks);
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - lr_before).abs() < 1e-4);
    assert!(lay.speakers[li].pos.y > y_before + 0.50, "pair should slide along wall in Y");
    assert!(lay.speakers[li].pos.x >= WALL_MARGIN_M - 1e-4);
}

#[test]
fn head_lock_drags_whole_group_from_seat_and_orbits_when_dragging_speaker() {
    let mut lay = stereo_layout();
    let (li, ri) = lr_indices(&lay).unwrap();
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    let sub_before = lay.speakers[sub_idx].pos;
    let lr_before = lay.speakers[li].pos.dist(&lay.speakers[ri].pos);
    let dl_before = lay.speakers[li].pos.dist(&lay.seat);
    let dr_before = lay.speakers[ri].pos.dist(&lay.seat);
    let locks = DistanceLocks { lr: false, head: true };

    // Drag Seat by (+0.50, +0.40): Seat + L + R move rigidly, Sub stays put.
    let sx = lay.seat.x + 0.50;
    let sy = lay.seat.y + 0.40;
    apply_item_move_with_locks(&mut lay, 0, sx, sy, true, locks);
    assert!((lay.seat.x - sx).abs() < 1e-6);
    assert!((lay.seat.y - sy).abs() < 1e-6);
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - lr_before).abs() < 1e-6);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - dl_before).abs() < 1e-6);
    assert!((lay.speakers[ri].pos.dist(&lay.seat) - dr_before).abs() < 1e-6);
    assert_eq!(lay.speakers[sub_idx].pos, sub_before);

    // Drag Left sideways with Head–Spk locked & L–R unlocked: L & R orbit Seat at constant distance!
    let l_target_x = lay.speakers[li].pos.x - 0.35;
    let l_target_y = lay.speakers[li].pos.y;
    apply_item_move_with_locks(&mut lay, 1 + li, l_target_x, l_target_y, true, locks);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - dl_before).abs() < 1e-4);
    assert!((lay.speakers[ri].pos.dist(&lay.seat) - dr_before).abs() < 1e-4);
    assert!(lay.speakers[li].pos.dist(&lay.speakers[ri].pos) > lr_before + 0.10, "orbit should widen L–R");
}

#[test]
fn both_locks_drag_whole_group_from_any_member_including_l_shaped_room() {
    let l_room = RoomDims {
        footprint: Footprint::LShape { corner: CutoutCorner::FrontRight, cut_width: 2.0, cut_length: 2.0 },
        ..RoomDims::new(6.0, 6.0, 2.6)
    }
    .normalized();
    let mut lay = Layout::preset(l_room, LayoutPreset::Stereo);
    let (li, ri) = lr_indices(&lay).unwrap();
    // Place comfortably inside main region.
    lay.seat = Point3::new(2.0, 4.5, 1.1);
    lay.speakers[li].pos = Point3::new(1.0, 2.5, 1.0);
    lay.speakers[ri].pos = Point3::new(3.0, 2.5, 1.0);
    let lr0 = lay.speakers[li].pos.dist(&lay.speakers[ri].pos);
    let dl0 = lay.speakers[li].pos.dist(&lay.seat);
    let dr0 = lay.speakers[ri].pos.dist(&lay.seat);
    let locks = DistanceLocks { lr: true, head: true };

    // Drag Right speaker diagonally toward the FrontRight cutout — group must stop cleanly without squishing!
    apply_item_move_with_locks(&mut lay, 1 + ri, 5.5, 0.5, true, locks);
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - lr0).abs() < 1e-4);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - dl0).abs() < 1e-4);
    assert!((lay.speakers[ri].pos.dist(&lay.seat) - dr0).abs() < 1e-4);
    assert!(l_room.contains_xy(lay.seat.x, lay.seat.y));
    assert!(l_room.contains_xy(lay.speakers[li].pos.x, lay.speakers[li].pos.y));
    assert!(l_room.contains_xy(lay.speakers[ri].pos.x, lay.speakers[ri].pos.y));
}

#[test]
fn surround_51_group_drag_moves_front_stage_without_side_surrounds_blocking() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Surround51);
    let (li, ri) = lr_indices(&lay).unwrap();
    let ci = lay.speakers.iter().position(|s| s.role == Role::Center).unwrap();
    let sl = lay.speakers.iter().position(|s| s.role == Role::SurroundLeft).unwrap();
    let sl_before = lay.speakers[sl].pos;
    let c_dist_before = lay.speakers[ci].pos.dist(&lay.seat);
    let locks = DistanceLocks { lr: true, head: true };

    // Move Seat 40 cm right: L, R, C, Seat all move 40 cm right (SL near side wall doesn't block!).
    let target_x = lay.seat.x + 0.40;
    let target_y = lay.seat.y;
    apply_item_move_with_locks(&mut lay, 0, target_x, target_y, true, locks);
    assert!((lay.seat.x - target_x).abs() < 1e-4);
    assert!((lay.speakers[ci].pos.dist(&lay.seat) - c_dist_before).abs() < 1e-4);
    assert_eq!(lay.speakers[sl].pos.x, sl_before.x);
    assert!((lay.speakers[li].pos.x - (4.5 * 0.25 + 0.40)).abs() < 1e-3);
    assert!((lay.speakers[ri].pos.x - (4.5 * 0.75 + 0.40)).abs() < 1e-3);
}

#[test]
fn nudge_multi_selected_locked_group_moves_once_not_three_times() {
    let mut c = super::tests::test_controller_pub(stereo_layout());
    c.lr_distance_lock = true;
    c.head_distance_lock = true;
    // Select Seat (0), Left (1), and Right (2) simultaneously.
    c.selection.select_single(0);
    c.selection.toggle_item(1);
    c.selection.toggle_item(2);
    let seat_x0 = c.layout.seat.x;
    let left_x0 = c.layout.speakers[0].pos.x;

    assert!(selection_actions::nudge_selection(&mut c, 0.10, 0.0));
    assert!((c.layout.seat.x - (seat_x0 + 0.10)).abs() < 1e-6);
    assert!((c.layout.speakers[0].pos.x - (left_x0 + 0.10)).abs() < 1e-6);
}

#[test]
fn rotated_corner_layout_distance_edits_stay_aligned() {
    let mut lay = stereo_layout().arrange(Anchor::FrontRight);
    let (li, ri) = lr_indices(&lay).unwrap();
    let r1 = set_lr_distance(&mut lay, 2.00, false);
    assert!(r1.clamped_note.is_none());
    let r2 = set_head_to_lr_distance(&mut lay, 2.20, false);
    assert!(r2.clamped_note.is_none());
    assert!((lay.speakers[li].pos.dist(&lay.speakers[ri].pos) - 2.00).abs() < 1e-3);
    assert!((lay.speakers[li].pos.dist(&lay.seat) - 2.20).abs() < 1e-3);
    assert!((lay.speakers[ri].pos.dist(&lay.seat) - 2.20).abs() < 1e-3);
}

#[test]
fn guides_cards_and_old_saved_json_backward_compat() {
    let lay = stereo_layout();
    let a = analyze(&lay);
    let locks = DistanceLocks { lr: true, head: false };
    let (guides, _, _) = build_guides_and_markers_with_locks(&lay, &a, Some(1), false, false, None, locks, false);
    let lr_guide = guides.iter().find(|g| g.edit_kind == 1).expect("L-R guide");
    assert!(lr_guide.locked);
    assert!(lr_guide.label.contains('·'), "L-R guide should show distance and angle");
    let l_head_guide = guides.iter().find(|g| g.edit_kind == 2).expect("L-Head guide");
    assert!(!l_head_guide.locked);
    assert_eq!(l_head_guide.edit_item, 1);

    // Speaker cards have head_dist_text; seat and object cards keep it empty.
    let mut lay_obj = lay.clone();
    let desk = lay_obj.new_object(ObjectKind::Desk);
    lay_obj.objects.push(desk);
    let a2 = analyze(&lay_obj);
    let cards = build_selected_cards(&lay_obj, &a2, &SelectionState::default(), true, true, &HashMap::new());
    assert!(cards[0].head_dist_text.is_empty(), "seat card has no per-item head_dist_text");
    assert!(!cards[1].head_dist_text.is_empty(), "left speaker card has head_dist_text");
    assert!(cards.last().unwrap().head_dist_text.is_empty(), "object card has no head_dist_text");

    // Legacy planner.json without new lock fields deserializes cleanly with locks = false.
    let legacy_json = r#"{"map_mode":0,"map_freq":45.0,"mirror_lock":true}"#;
    let parsed: SavedPlanner = serde_json::from_str(legacy_json).unwrap();
    assert!(!parsed.lr_distance_lock);
    assert!(!parsed.head_distance_lock);

    // Mono / empty speaker layout doesn't panic.
    let mut mono = lay.clone();
    mono.speakers = vec![PlannedSpeaker::new(Role::Center, Point3::new(2.25, 1.0, 1.0))];
    let sg = build_stereo_geometry(&mono, &analyze(&mono));
    assert!(!sg.has_lr_pair);
    assert!(sg.has_any_speaker);
    assert!(!sg.head_distance_text.is_empty());
    let res = set_head_to_lr_distance(&mut mono, 2.50, false);
    assert!(res.changed);
    assert!((mono.speakers[0].pos.dist(&mono.seat) - 2.50).abs() < 1e-3);

    // Sloped ceiling: dragging locked group under low wall keeps z clamped safely under ceiling.
    let sloped = RoomDims::slanted(4.5, 6.0, 1.2, 3.0, SlopeWall::Back);
    let mut slay = Layout::preset(sloped, LayoutPreset::Stereo);
    let locks_all = DistanceLocks { lr: true, head: true };
    let seat_x = slay.seat.x;
    apply_item_move_with_locks(&mut slay, 0, seat_x, 2.2, true, locks_all);
    assert!(slay.seat.z <= sloped.ceiling_height_at(slay.seat.x, slay.seat.y) - WALL_MARGIN_M + 1e-6);
    for sp in &slay.speakers {
        assert!(sp.pos.z <= sloped.ceiling_height_at(sp.pos.x, sp.pos.y) - WALL_MARGIN_M + 1e-6);
    }
}

#[test]
fn free_drag_under_sloped_ceiling_clamps_seat_speaker_and_woofer_height() {
    let sloped = RoomDims::slanted(4.5, 6.0, 0.85, 2.8, SlopeWall::Back);
    let mut lay = Layout::preset(sloped, LayoutPreset::Stereo);
    let no_locks = DistanceLocks::default();

    // Seat free drag toward low front wall clamps seat.z under local ceiling.
    lay.seat = Point3::new(2.25, 4.5, 1.20);
    apply_item_move_with_locks(&mut lay, 0, 2.25, 0.30, false, no_locks);
    assert!(
        lay.seat.z <= sloped.ceiling_height_at(lay.seat.x, lay.seat.y) - WALL_MARGIN_M + 1e-6,
        "seat.z={} ceil={}",
        lay.seat.z,
        sloped.ceiling_height_at(lay.seat.x, lay.seat.y)
    );

    // Tower speaker free drag (with mirror partner) toward low front wall clamps pos.z and woofer_z.
    lay.seat = Point3::new(2.25, 4.5, 1.0);
    for sp in &mut lay.speakers {
        sp.kind = sph_core::planner::SpeakerKind::Tower;
        sp.pos.z = 1.20;
        sp.woofer_z = 0.65;
    }
    apply_item_move_with_locks(&mut lay, 1, 1.2, 0.25, true, no_locks);
    for sp in &lay.speakers {
        let ceil = sloped.ceiling_height_at(sp.pos.x, sp.pos.y);
        assert!(sp.pos.z <= ceil - WALL_MARGIN_M + 1e-6, "sp.pos.z={} ceil={ceil}", sp.pos.z);
        assert!(sp.woofer_z <= sp.pos.z + 1e-6 && sp.woofer_z >= WALL_MARGIN_M - 1e-6);
    }
}

#[test]
fn set_lr_distance_does_not_collapse_speakers_when_midpoint_is_in_notch() {
    let u_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::UShape {
        side: SlopeWall::Front,
        notch_width: 1.5,
        notch_depth: 1.6,
        notch_offset: 0.0,
    });
    let mut lay = Layout::preset(u_room, LayoutPreset::Stereo);
    let (li, ri) = lr_indices(&lay).unwrap();
    lay.speakers[li].pos = Point3::new(0.9, 1.0, 1.0);
    lay.speakers[ri].pos = Point3::new(4.1, 1.0, 1.0);
    let mid = (0.5 * (lay.speakers[li].pos.x + lay.speakers[ri].pos.x), 1.0);
    assert!(!u_room.contains_xy(mid.0, mid.1), "midpoint must lie inside front-wall notch");

    // Expanding pushes outward from each speaker's valid position.
    let res_wide = set_lr_distance(&mut lay, 3.8, false);
    assert!(res_wide.changed);
    assert!(lay.speakers[li].pos.dist(&lay.speakers[ri].pos) > 3.5);

    // Shrinking into the notch keeps L and R separated on opposite sides instead of collapsing to 0 cm.
    let _res_narrow = set_lr_distance(&mut lay, 1.2, false);
    let sep = lay.speakers[li].pos.dist(&lay.speakers[ri].pos);
    assert!(sep > 1.4, "speakers must not collapse onto notch edge, sep={sep}");
}

#[test]
fn undo_and_redo_bring_the_locks_of_a_replaced_room_back() {
    let first = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let other = Layout::preset(RoomDims::new(3.5, 4.5, 2.5), LayoutPreset::Stereo);
    let mut c = super::tests::test_controller_pub(first.clone());
    (c.mirror_lock, c.lr_distance_lock, c.head_distance_lock) = (true, true, false);
    let ctrl = Rc::new(RefCell::new(c));
    let before = (first.clone(), distance_locks::locks_of(&ctrl.borrow()));
    commit_edit(&ctrl, None, |c| {
        c.layout = other.clone();
        (c.mirror_lock, c.lr_distance_lock, c.head_distance_lock) = (false, false, false);
        true
    });
    distance_locks::remember_locks(&mut ctrl.borrow_mut(), before);
    let locks = || distance_locks::locks_of(&ctrl.borrow());
    // A later edit and a lock set by hand are no part of that step.
    commit_edit(&ctrl, None, |c| {
        c.layout.seat.y += 0.1;
        true
    });
    ctrl.borrow_mut().head_distance_lock = true;
    workers::apply_history_step(&ctrl, true);
    assert_eq!(locks(), (false, DistanceLocks { lr: false, head: true }));
    workers::apply_history_step(&ctrl, true);
    assert_eq!(ctrl.borrow().layout.seat, first.seat);
    assert_eq!(locks(), (true, DistanceLocks { lr: true, head: false }));
    workers::apply_history_step(&ctrl, false);
    assert_eq!(locks(), (false, DistanceLocks { lr: false, head: true }));
}

#[test]
fn a_quick_start_that_changes_nothing_leaves_the_locks_on() {
    let first = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let other = Layout::preset(RoomDims::new(3.5, 4.5, 2.5), LayoutPreset::Stereo);
    let on = (false, DistanceLocks { lr: true, head: true });
    let off = (false, DistanceLocks::default());
    for (room, after) in [(first.clone(), on), (other, off)] {
        let mut c = super::tests::test_controller_pub(first.clone());
        (c.mirror_lock, c.lr_distance_lock, c.head_distance_lock) = (false, true, true);
        let ctrl = Rc::new(RefCell::new(c));
        let before = (first.clone(), distance_locks::locks_of(&ctrl.borrow()));
        commit_edit(&ctrl, None, |c| {
            c.layout = room;
            (c.lr_distance_lock, c.head_distance_lock) = (false, false);
            true
        });
        assert_eq!(distance_locks::locks_after_new_room(&mut ctrl.borrow_mut(), before), after);
        workers::apply_history_step(&ctrl, true);
        assert_eq!(distance_locks::locks_of(&ctrl.borrow()), on);
    }
}

#[test]
fn only_a_locked_distance_counts_as_changed() {
    let lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let changed = |to: &Layout, lr, head| distance_locks::locked_distance_changed(&lay, to, DistanceLocks { lr, head });
    let mut seat = lay.clone();
    seat.seat.y += 0.3;
    assert_eq!((changed(&seat, true, false), changed(&seat, false, true)), (None, Some("Head–Spk")));
    let mut wide = lay.clone();
    wide.speakers[0].pos.x -= 0.2;
    wide.speakers[1].pos.x += 0.2;
    assert_eq!((changed(&wide, true, false), changed(&wide, false, false)), (Some("L–R"), None));
    let mut all = lay.clone();
    for p in all.speakers.iter_mut().map(|s| &mut s.pos).chain([&mut all.seat]) {
        p.y += 0.2;
    }
    assert_eq!(changed(&all, true, true), None);
}

#[test]
fn undo_brings_back_the_locks_of_each_step_when_rooms_repeat() {
    let rooms = [(4.5, 6.0), (3.5, 4.5)].map(|(w, l)| Layout::preset(RoomDims::new(w, l, 2.6), LayoutPreset::Stereo));
    let ctrl = Rc::new(RefCell::new(super::tests::test_controller_pub(rooms[0].clone())));
    // A, B, A, B: each with its own locks when it is left.
    let locks_at = [(true, true), (false, true), (true, false), (false, false)];
    let set = |(lr, head): (bool, bool)| {
        let mut c = ctrl.borrow_mut();
        (c.lr_distance_lock, c.head_distance_lock) = (lr, head);
    };
    let now = || (ctrl.borrow().lr_distance_lock, ctrl.borrow().head_distance_lock);
    set(locks_at[0]);
    for k in 1..4 {
        let before = (ctrl.borrow().layout.clone(), distance_locks::locks_of(&ctrl.borrow()));
        commit_edit(&ctrl, None, |c| {
            c.layout = Layout { bass_shelf_db: c.layout.bass_shelf_db, ..rooms[k % 2].clone() };
            true
        });
        set(locks_at[k]);
        distance_locks::remember_locks(&mut ctrl.borrow_mut(), before);
    }
    // The bass shelf changes without a step to undo.
    ctrl.borrow_mut().layout.bass_shelf_db += 2.0;
    for k in [2, 1, 0] {
        workers::apply_history_step(&ctrl, true);
        assert_eq!(now(), locks_at[k], "undo to {k}");
    }
    for (k, locks) in locks_at.iter().enumerate().skip(1) {
        workers::apply_history_step(&ctrl, false);
        assert_eq!(now(), *locks, "redo to {k}");
    }
}

#[test]
fn a_new_step_forgets_the_locks_of_what_was_undone() {
    let rooms = [(4.5, 6.0), (3.5, 4.5)].map(|(w, l)| Layout::preset(RoomDims::new(w, l, 2.6), LayoutPreset::Stereo));
    let ctrl = Rc::new(RefCell::new(super::tests::test_controller_pub(rooms[0].clone())));
    let go = || {
        commit_edit(&ctrl, None, |c| {
            c.layout = rooms[1].clone();
            true
        })
    };
    let before = (rooms[0].clone(), distance_locks::locks_of(&ctrl.borrow()));
    go();
    ctrl.borrow_mut().head_distance_lock = true;
    distance_locks::remember_locks(&mut ctrl.borrow_mut(), before);
    workers::apply_history_step(&ctrl, true);
    assert!(!ctrl.borrow().head_distance_lock);
    // The same room by a step that leaves the locks alone.
    go();
    workers::apply_history_step(&ctrl, true);
    workers::apply_history_step(&ctrl, false);
    assert!(!ctrl.borrow().head_distance_lock);
}
