use super::group_actions::{center_selected, rotate_selected, selection_flags, toggle_pin_selected};
use super::group_tools::move_dragged;
use super::item_ops::duplicate_objects_in_layout;
use super::selection_actions::nudge_selection;
use super::spatial::apply_height_drag_for_test;
use super::tests::test_controller_pub;
use super::{object_item, Controller};
use sph_core::planner::{Layout, LayoutPreset, ObjectKind, RoomObject, SpeakerKind};
use sph_core::room::RoomDims;

fn base_layout() -> Layout {
    Layout::preset(RoomDims::new(6.0, 6.0, 2.6), LayoutPreset::StereoSub)
}

fn ctrl_with(layout: Layout, items: &[usize]) -> Controller {
    let mut c = test_controller_pub(layout);
    c.selection.clear();
    for &idx in items {
        c.selection.toggle_item(idx);
    }
    c
}

#[test]
fn rotating_a_single_item_matches_per_item_rotation() {
    let mut lay = base_layout();
    lay.objects = vec![
        RoomObject::sized(ObjectKind::Desk, 2.0, 2.0, 1.4, 0.7),
        // Mid-wall door (not in corner): cannot rotate alone.
        RoomObject::sized(ObjectKind::Door, 0.0, 2.5, 0.1, 0.9),
        // Corner door: jumps to the other wall of the corner.
        RoomObject::sized(ObjectKind::Door, 0.0, 0.0, 0.1, 0.9),
    ];
    let desk = object_item(&lay, 0);
    let mid_door = object_item(&lay, 1);
    let corner_door = object_item(&lay, 2);

    let mut c = ctrl_with(lay.clone(), &[desk]);
    let old_c = c.layout.objects[0].centre();
    assert!(rotate_selected(&mut c));
    let next = c.layout.objects[0];
    assert!((next.w - 0.7).abs() < 1e-9 && (next.d - 1.4).abs() < 1e-9);
    assert!((next.centre().0 - old_c.0).abs() < 1e-9 && (next.centre().1 - old_c.1).abs() < 1e-9);
    assert_eq!(next.facing_steps(), 1);

    let mut c = ctrl_with(lay.clone(), &[mid_door]);
    assert!(!rotate_selected(&mut c));

    let mut c = ctrl_with(lay.clone(), &[corner_door]);
    assert!(rotate_selected(&mut c));
    assert!(c.layout.objects[2].side_wall != lay.objects[2].side_wall);

    // Seat or main speaker alone cannot rotate.
    let mut c = ctrl_with(lay.clone(), &[0]);
    assert!(!rotate_selected(&mut c));
    let mut c = ctrl_with(lay.clone(), &[1]);
    assert!(!rotate_selected(&mut c));

    // Subwoofer alone cycles sub_facing clockwise.
    let sub_item = 1 + lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    let mut c = ctrl_with(lay, &[sub_item]);
    let wall_before = c.layout.sub_facing_wall(sub_item - 1);
    assert!(rotate_selected(&mut c));
    assert_eq!(c.layout.sub_facing_wall(sub_item - 1), wall_before.cw());
}

#[test]
fn rotating_a_group_of_objects_rotates_rigidly_90_cw_and_four_turns_restore_it() {
    let mut lay = base_layout();
    // 1x3 horizontal row of ceiling panels centred at (3.0, 3.0).
    lay.objects = vec![
        RoomObject::ceiling_panel(ObjectKind::Panel10, 1.8, 3.0, true),
        RoomObject::ceiling_panel(ObjectKind::Panel10, 3.0, 3.0, true),
        RoomObject::ceiling_panel(ObjectKind::Panel10, 4.2, 3.0, true),
    ];
    let items = [object_item(&lay, 0), object_item(&lay, 1), object_item(&lay, 2)];
    let orig = lay.clone();
    let mut c = ctrl_with(lay, &items);

    assert!(rotate_selected(&mut c));
    // All three panels now form a vertical column along x = 3.0, facing clockwise.
    let (p0, p1, p2) = (c.layout.objects[0].centre(), c.layout.objects[1].centre(), c.layout.objects[2].centre());
    assert!((p0.0 - 3.0).abs() < 1e-9 && (p1.0 - 3.0).abs() < 1e-9 && (p2.0 - 3.0).abs() < 1e-9);
    assert!((p0.1 - 1.8).abs() < 1e-9 && (p1.1 - 3.0).abs() < 1e-9 && (p2.1 - 4.2).abs() < 1e-9);
    assert!((c.layout.objects[0].w - orig.objects[0].d).abs() < 1e-9);
    assert!((c.layout.objects[0].d - orig.objects[0].w).abs() < 1e-9);
    assert_eq!(c.layout.objects[0].facing_steps(), 1);

    for _ in 0..3 {
        assert!(rotate_selected(&mut c));
    }
    for k in 0..3 {
        let (a, b) = (orig.objects[k], c.layout.objects[k]);
        assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
        assert!((a.w - b.w).abs() < 1e-9 && (a.d - b.d).abs() < 1e-9);
        assert_eq!(a.facing_steps(), b.facing_steps());
    }
}

#[test]
fn rotating_a_group_near_a_wall_shifts_together_without_squishing() {
    let mut lay = base_layout();
    // Horizontal pair near the left wall; rotating CW moves one above y = 0 if unshifted.
    lay.objects = vec![
        RoomObject::sized(ObjectKind::Desk, 0.2, 0.4, 1.0, 0.5),
        RoomObject::sized(ObjectKind::Sofa, 2.2, 0.4, 1.2, 0.7),
    ];
    let items = [object_item(&lay, 0), object_item(&lay, 1)];
    let sep_before = lay.objects[1].centre().0 - lay.objects[0].centre().0;
    let mut c = ctrl_with(lay, &items);

    assert!(rotate_selected(&mut c));
    let (a, b) = (c.layout.objects[0], c.layout.objects[1]);
    assert!(a.y >= -1e-9 && b.y >= -1e-9);
    assert!(a.y.abs() < 1e-9, "group shifted flush to front wall instead of squishing");
    assert!((b.centre().1 - a.centre().1 - sep_before).abs() < 1e-9);
    assert_eq!((a.facing_steps(), b.facing_steps()), (1, 1));
}

#[test]
fn rotating_a_mixed_group_moves_seat_speakers_sub_and_objects_and_respects_pins() {
    let mut lay = base_layout();
    let sub_sp = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    let sofa_k = 0;
    lay.objects = vec![RoomObject::sized(ObjectKind::Sofa, 2.2, 4.1, 1.6, 0.8)];
    let sofa_item = object_item(&lay, sofa_k);
    let sub_item = 1 + sub_sp;
    let items = [0, 1, 2, sub_item, sofa_item];
    let sub_wall_before = lay.sub_facing_wall(sub_sp);

    let mut c = ctrl_with(lay.clone(), &items);
    let dist_lr_before = c.layout.speakers[0].pos.dist(&c.layout.speakers[1].pos);
    assert!(rotate_selected(&mut c));
    let dist_lr_after = c.layout.speakers[0].pos.dist(&c.layout.speakers[1].pos);
    assert!((dist_lr_before - dist_lr_after).abs() < 1e-6);
    assert_eq!(c.layout.sub_facing_wall(sub_sp), sub_wall_before.cw());
    assert_eq!(c.layout.objects[sofa_k].facing_steps(), 1);
    assert!((c.layout.objects[sofa_k].w - 0.8).abs() < 1e-9);

    // Pinned seat and speakers stay put; unpinned sofa still rotates in place.
    let mut pinned = lay.clone();
    pinned.seat_pinned = true;
    for sp in &mut pinned.speakers {
        sp.pinned = true;
    }
    let mut c = ctrl_with(pinned.clone(), &items);
    let sofa_centre = pinned.objects[sofa_k].centre();
    assert!(rotate_selected(&mut c));
    assert_eq!(c.layout.seat, pinned.seat);
    for (a, b) in pinned.speakers.iter().zip(&c.layout.speakers) {
        assert_eq!(a.pos, b.pos);
    }
    assert!((c.layout.objects[sofa_k].centre().0 - sofa_centre.0).abs() < 1e-9);
    assert!((c.layout.objects[sofa_k].centre().1 - sofa_centre.1).abs() < 1e-9);
    assert_eq!(c.layout.objects[sofa_k].facing_steps(), 1);

    // All selected items pinned -> no rotation.
    let mut c = ctrl_with(pinned, &[0, 1, 2]);
    assert!(!selection_flags(&c.layout, &c.selection, &c.axis_locks).can_rotate);
    assert!(!rotate_selected(&mut c));
}

#[test]
fn center_selected_moves_group_together_and_skips_pinned_items() {
    let mut lay = base_layout();
    lay.objects = vec![
        RoomObject::sized(ObjectKind::Desk, 0.4, 1.0, 1.0, 0.6),
        RoomObject::sized(ObjectKind::Rug, 1.6, 1.2, 1.2, 0.8),
    ];
    let items = [object_item(&lay, 0), object_item(&lay, 1)];
    let sep_x = lay.objects[1].centre().0 - lay.objects[0].centre().0;

    let mut c = ctrl_with(lay.clone(), &items);
    assert!(center_selected(&mut c, 0));
    let (a, b) = (c.layout.objects[0], c.layout.objects[1]);
    assert!((b.centre().0 - a.centre().0 - sep_x).abs() < 1e-9);
    let mid_x = 0.5 * (a.x.min(b.x) + (a.x + a.w).max(b.x + b.w));
    assert!((mid_x - 3.0).abs() < 1e-9);

    // Selected mirror pair moves together without collapsing onto the symmetry line.
    let mut lay2 = base_layout();
    lay2.speakers[0].pos.x = 1.0;
    lay2.speakers[1].pos.x = 2.6;
    let sep_lr = lay2.speakers[1].pos.x - lay2.speakers[0].pos.x;
    let mut c = ctrl_with(lay2, &[1, 2]);
    assert!(center_selected(&mut c, 0));
    assert!((c.layout.speakers[1].pos.x - c.layout.speakers[0].pos.x - sep_lr).abs() < 1e-9);
    let mid_lr = 0.5 * (c.layout.speakers[0].pos.x + c.layout.speakers[1].pos.x);
    assert!((mid_lr - 3.0).abs() < 1e-9);

    // Pinned seat stays put when centered with an unpinned object.
    let mut lay3 = lay;
    lay3.seat_pinned = true;
    let seat_before = lay3.seat;
    let mut c = ctrl_with(lay3, &[0, items[0]]);
    assert!(center_selected(&mut c, 0));
    assert_eq!(c.layout.seat, seat_before);
    assert!((c.layout.objects[0].centre().0 - 3.0).abs() < 1e-9);
}

#[test]
fn toggle_pin_selected_and_selection_flags_agree_across_group() {
    let mut lay = base_layout();
    lay.objects = vec![RoomObject::sized(ObjectKind::Sofa, 2.0, 4.0, 1.6, 0.8)];
    lay.seat_pinned = true;
    let sofa = object_item(&lay, 0);
    let mut c = ctrl_with(lay, &[0, 1, sofa]);

    // Seat pinned, L/R unpinned -> flags say not all pinned, toggle pins all (including mirror R).
    let flags = selection_flags(&c.layout, &c.selection, &c.axis_locks);
    assert!(flags.any_pinnable && !flags.all_pinned);
    assert!(flags.any_disableable && !flags.all_disabled);
    assert!(flags.any_removable && flags.can_rotate);
    assert!(toggle_pin_selected(&mut c));
    assert!(c.layout.seat_pinned && c.layout.speakers[0].pinned && c.layout.speakers[1].pinned);

    // Now all pinnable items are pinned -> flags match, toggle unpins all of them.
    let flags = selection_flags(&c.layout, &c.selection, &c.axis_locks);
    assert!(flags.all_pinned);
    assert!(toggle_pin_selected(&mut c));
    assert!(!c.layout.seat_pinned && !c.layout.speakers[0].pinned && !c.layout.speakers[1].pinned);

    // An acoustic panel is pinned with the rest, and the sofa is not.
    let mut lay = c.layout.clone();
    lay.objects.push(RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.1, 0.6));
    let panel = object_item(&lay, lay.objects.len() - 1);
    let mut c2 = ctrl_with(lay, &[0, sofa, panel]);
    assert!(toggle_pin_selected(&mut c2));
    assert!(c2.layout.seat_pinned && c2.layout.objects.iter().all(|o| o.pinned == o.kind.is_wall_panel()));
    assert!(selection_flags(&c2.layout, &c2.selection, &c2.axis_locks).all_pinned);
    let mut c2 = ctrl_with(c2.layout, &[panel]);
    assert!(toggle_pin_selected(&mut c2));
    assert!(c2.layout.objects.iter().all(|o| !o.pinned));

    // Furniture only: not pinnable, toggle returns false.
    let mut c = ctrl_with(c.layout, &[sofa]);
    assert!(!selection_flags(&c.layout, &c.selection, &c.axis_locks).any_pinnable);
    assert!(!toggle_pin_selected(&mut c));

    // Axis lock aggregate flags.
    let mut c = ctrl_with(c.layout, &[0, 1]);
    c.axis_locks.insert(0, (true, false));
    let flags = selection_flags(&c.layout, &c.selection, &c.axis_locks);
    assert!(!flags.all_locked_x && !flags.all_locked_y);
    c.axis_locks.insert(1, (true, true));
    let flags = selection_flags(&c.layout, &c.selection, &c.axis_locks);
    assert!(flags.all_locked_x && !flags.all_locked_y);
}

#[test]
fn duplicating_multiple_non_treatment_objects_keeps_relative_positions() {
    let mut lay = base_layout();
    // Sofa flush against right wall (x + w = 6.0); desk in the middle.
    let sofa = RoomObject::sized(ObjectKind::Sofa, 4.4, 2.0, 1.6, 0.8);
    let desk = RoomObject::sized(ObjectKind::Desk, 2.0, 2.0, 1.2, 0.6);
    lay.objects = vec![sofa, desk];
    let added = duplicate_objects_in_layout(&mut lay, &[sofa, desk]);
    assert_eq!(added, vec![2, 3]);
    let (sc, dc) = (lay.objects[added[0]], lay.objects[added[1]]);
    let dx_s = sc.x - sofa.x;
    let dy_s = sc.y - sofa.y;
    let dx_d = dc.x - desk.x;
    let dy_d = dc.y - desk.y;
    assert!((dx_s - dx_d).abs() < 1e-9 && (dy_s - dy_d).abs() < 1e-9);
    assert!((dx_s - (-0.25)).abs() < 1e-9 && (dy_s - 0.25).abs() < 1e-9);
}

#[test]
fn drag_and_nudge_both_respect_distance_locks_for_partial_group() {
    let mut lay = base_layout();
    lay.objects = vec![RoomObject::sized(ObjectKind::Sofa, 2.2, 4.4, 1.4, 0.7)];
    let sofa = object_item(&lay, 0);

    // Nudge Seat + Sofa with head lock ON -> L and R follow Seat.
    let mut c_nudge = ctrl_with(lay.clone(), &[0, sofa]);
    c_nudge.head_distance_lock = true;
    assert!(nudge_selection(&mut c_nudge, 0.15, 0.0));
    assert!((c_nudge.layout.seat.x - lay.seat.x - 0.15).abs() < 1e-9);
    assert!((c_nudge.layout.speakers[0].pos.x - lay.speakers[0].pos.x - 0.15).abs() < 1e-9);
    assert!((c_nudge.layout.speakers[1].pos.x - lay.speakers[1].pos.x - 0.15).abs() < 1e-9);
    assert!((c_nudge.layout.objects[0].x - lay.objects[0].x - 0.15).abs() < 1e-9);

    // Drag Seat + Sofa with head lock ON -> identical result, and dragging back is idempotent.
    let mut c_drag = ctrl_with(lay.clone(), &[0, sofa]);
    c_drag.head_distance_lock = true;
    c_drag.drag_start_layout = Some(lay.clone());
    move_dragged(&mut c_drag, 0, lay.seat.x + 0.10, lay.seat.y);
    move_dragged(&mut c_drag, 0, lay.seat.x + 0.15, lay.seat.y);
    assert!((c_drag.layout.seat.x - c_nudge.layout.seat.x).abs() < 1e-9);
    assert!((c_drag.layout.speakers[0].pos.x - c_nudge.layout.speakers[0].pos.x).abs() < 1e-9);
    assert!((c_drag.layout.speakers[1].pos.x - c_nudge.layout.speakers[1].pos.x).abs() < 1e-9);
    assert!((c_drag.layout.objects[0].x - c_nudge.layout.objects[0].x).abs() < 1e-9);

    move_dragged(&mut c_drag, 0, lay.seat.x, lay.seat.y);
    assert!((c_drag.layout.seat.x - lay.seat.x).abs() < 1e-9);
    assert!((c_drag.layout.speakers[0].pos.x - lay.speakers[0].pos.x).abs() < 1e-9);
    assert!((c_drag.layout.objects[0].x - lay.objects[0].x).abs() < 1e-9);
}

#[test]
fn spatial_height_drag_moves_selected_group_rigidly_and_skips_pinned() {
    let mut lay = base_layout();
    lay.speakers[0].kind = SpeakerKind::Tower;
    lay.speakers[0].woofer_z = 0.45;
    lay.speakers[0].pos.z = 1.00;
    lay.speakers[1].pos.z = 1.15;
    lay.seat.z = 1.05;
    lay.speakers[1].pinned = true;

    let mut c = ctrl_with(lay.clone(), &[0, 1, 2]);
    c.drag_start_layout = Some(lay.clone());
    // Tick 1: lift by +0.20 m -> Seat and L lift together, pinned R stays put, L woofer shifts too.
    assert!(apply_height_drag_for_test(&mut c, 1, lay.speakers[0].pos.z, 0.20));
    assert!((c.layout.seat.z - 1.25).abs() < 1e-9);
    assert!((c.layout.speakers[0].pos.z - 1.20).abs() < 1e-9);
    assert!((c.layout.speakers[0].woofer_z - 0.65).abs() < 1e-9);
    assert!((c.layout.speakers[1].pos.z - 1.15).abs() < 1e-9);

    // Tick 2: drag back to delta 0 -> returns cleanly without ratcheting.
    assert!(apply_height_drag_for_test(&mut c, 1, lay.speakers[0].pos.z, 0.0));
    assert!((c.layout.seat.z - lay.seat.z).abs() < 1e-9);
    assert!((c.layout.speakers[0].pos.z - lay.speakers[0].pos.z).abs() < 1e-9);
    assert!((c.layout.speakers[0].woofer_z - lay.speakers[0].woofer_z).abs() < 1e-9);
}

#[test]
fn duplicating_wall_panels_on_matching_walls_keeps_spacing_and_wall_flush() {
    let mut lay = base_layout();
    // Side walls: Left and Right panels with 0.8 m spacing along Y.
    let left_a = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60);
    let right_b = RoomObject::sized(ObjectKind::Panel10, 5.90, 2.8, 0.10, 0.60);
    lay.objects = vec![left_a, right_b];
    let added = duplicate_objects_in_layout(&mut lay, &[left_a, right_b]);
    let (ca, cb) = (lay.objects[added[0]], lay.objects[added[1]]);
    assert!(ca.x.abs() < 1e-9 && (cb.x + cb.w - 6.0).abs() < 1e-9);
    assert!((ca.y - left_a.y - 0.25).abs() < 1e-9 && (cb.y - right_b.y - 0.25).abs() < 1e-9);

    // Front wall: two panels near the right corner step left together along X.
    let front_a = RoomObject::sized(ObjectKind::Panel10, 4.0, 0.0, 0.60, 0.10);
    let front_b = RoomObject::sized(ObjectKind::Panel10, 5.4, 0.0, 0.60, 0.10);
    lay.objects = vec![front_a, front_b];
    let added = duplicate_objects_in_layout(&mut lay, &[front_a, front_b]);
    let (fa, fb) = (lay.objects[added[0]], lay.objects[added[1]]);
    assert!(fa.y.abs() < 1e-9 && fb.y.abs() < 1e-9);
    assert!((fa.x - front_a.x + 0.25).abs() < 1e-9 && (fb.x - front_b.x + 0.25).abs() < 1e-9);
}

#[test]
fn center_goes_by_the_walls_beside_the_item_not_the_outline() {
    use sph_core::room::{CutoutCorner, Footprint, RoomDims};
    // The front part is 4 to 9.5 m across, the back part 0 to 9.5 m.
    let l_shape = Footprint::LShape { corner: CutoutCorner::FrontLeft, cut_width: 4.0, cut_length: 6.0 };
    let room = RoomDims::new(9.5, 10.0, 2.7).with_footprint(l_shape);
    for room in [room, room.to_polygon()] {
        let mut lay = base_layout();
        lay.room = room;
        lay.seat = sph_core::room::Point3::new(5.0, 5.0, 1.1);
        lay.speakers.truncate(2);
        lay.speakers[0].pos = sph_core::room::Point3::new(4.6, 1.5, 1.0);
        lay.speakers[1].pos = sph_core::room::Point3::new(7.0, 1.5, 1.0);
        lay.objects = vec![RoomObject::sized(ObjectKind::Rug, 4.2, 3.0, 2.0, 1.0)];
        let rug = object_item(&lay, 0);

        // The seat, a rug, and the two speakers together: the middle between the walls beside them.
        for (items, at) in [(vec![0], 6.75), (vec![rug], 6.75), (vec![1, 2], 6.75)] {
            let mut c = ctrl_with(lay.clone(), &items);
            assert!(center_selected(&mut c, 0));
            let l = &c.layout;
            let x = match items[0] {
                0 => l.seat.x,
                1 => 0.5 * (l.speakers[0].pos.x + l.speakers[1].pos.x),
                _ => l.objects[0].centre().0,
            };
            assert!((x - at).abs() < 1e-6, "{items:?} {x}");
            assert!(!center_selected(&mut c, 0), "{items:?} moved again");
        }
        // Front to back that part goes the whole way; the part behind the cutout does not.
        let mut c = ctrl_with(lay.clone(), &[0]);
        assert!(!center_selected(&mut c, 1) && c.layout.seat.y == 5.0);
        lay.seat = sph_core::room::Point3::new(2.0, 9.0, 1.1);
        let mut c = ctrl_with(lay.clone(), &[0]);
        assert!(center_selected(&mut c, 1));
        assert!((c.layout.seat.y - 8.0).abs() < 1e-6, "{:?}", c.layout.seat);
        assert!(center_selected(&mut c, 0));
        assert!((c.layout.seat.x - 4.75).abs() < 1e-6, "{:?}", c.layout.seat);
    }
}

#[test]
fn center_across_a_cutout_out_of_a_bay_and_beside_a_wall() {
    use crate::planner_view::guides::wall_middle;
    use sph_core::room::{Bay, CutoutCorner, Footprint, Point3, RoomDims, SlopeWall};
    // One item behind the cutout and one beside it: the middle between the walls beyond them.
    let l_shape = Footprint::LShape { corner: CutoutCorner::FrontLeft, cut_width: 4.0, cut_length: 6.0 };
    let mut lay = base_layout();
    lay.room = RoomDims::new(9.5, 10.0, 2.7).with_footprint(l_shape);
    lay.seat = Point3::new(1.0, 7.0, 1.1);
    lay.speakers.truncate(1);
    lay.speakers[0].pos = Point3::new(5.0, 1.0, 1.0);
    lay.objects.clear();
    let mut c = ctrl_with(lay, &[0, 1]);
    assert!(center_selected(&mut c, 0));
    assert!((0.5 * (c.layout.seat.x + c.layout.speakers[0].pos.x) - 4.75).abs() < 1e-6);
    assert!(!center_selected(&mut c, 0));

    c.layout.seat = Point3::new(0.5, 9.0, 1.1);
    c.layout.speakers[0].pos = Point3::new(4.5, 2.0, 1.0);
    assert!(center_selected(&mut c, 0));
    assert!((0.5 * (c.layout.seat.x + c.layout.speakers[0].pos.x) - 4.75).abs() < 1e-6);
    assert!(!center_selected(&mut c, 0));
    // One item in each arm of a U: the middle between the outer walls.
    let mut lay = base_layout();
    lay.room = RoomDims::new(6.0, 6.0, 2.6).with_footprint(Footprint::UShape {
        side: SlopeWall::Front,
        notch_width: 2.0,
        notch_depth: 2.0,
        notch_offset: 0.0,
    });
    lay.speakers.truncate(2);
    lay.speakers[0].pos = Point3::new(0.5, 1.0, 1.0);
    lay.speakers[1].pos = Point3::new(5.3, 1.0, 1.0);
    lay.objects.clear();
    let mut c = ctrl_with(lay, &[1, 2]);
    assert!(center_selected(&mut c, 0));
    assert!((c.layout.speakers[0].pos.x - 0.6).abs() < 1e-6, "{:?}", c.layout.speakers[0].pos);
    assert!(!center_selected(&mut c, 0));

    // The same on either side of a chimney breast off the middle, whatever part their middle is in.
    for (x, moves) in [(4.5, false), (4.3, true)] {
        c.layout.room = RoomDims::new(5.0, 6.0, 2.6)
            .with_notch_on(SlopeWall::Front, Some(sph_core::room::WallNotch { width: 1.4, depth: 0.5, offset: -0.8 }));
        c.layout.speakers[0].pos = Point3::new(0.5, 0.4, 1.0);
        c.layout.speakers[1].pos = Point3::new(x, 0.4, 1.0);
        assert_eq!(center_selected(&mut c, 0), moves);
        let middle = 0.5 * (c.layout.speakers[0].pos.x + c.layout.speakers[1].pos.x);
        assert!((middle - 2.5).abs() < 1e-6, "{middle}");
        assert!(!center_selected(&mut c, 0));
    }

    // From inside a bay, the middle is that of the main room at once.
    let room = RoomDims::new(4.5, 6.0, 2.6).with_bay(Some(Bay::new(SlopeWall::Back)));
    let [_, y0, _, y1] = room.main_box();
    let (_, y) = wall_middle(room, 2.25, y1 + 0.2);
    assert!((y - 0.5 * (y0 + y1)).abs() < 1e-6, "{y}");

    // Just past a wall the middle is the one of the floor beside it.
    let room = RoomDims::new(9.5, 10.0, 2.7).with_footprint(l_shape);
    let (_, y) = wall_middle(room, 3.95, 3.0);
    assert!((y - 5.0).abs() < 1e-6, "{y}");
    assert!((wall_middle(room, 2.0, 5.95).0 - 4.75).abs() < 1e-6);
}
