use super::*;
use crate::planner::{LayoutPreset, AIR_GAP_MAX_M};
use crate::room::{CutoutCorner, Footprint};

fn room() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// A 10 cm panel flush on the left wall, its middle `y` m from the front wall.
fn left_panel(y: f64) -> RoomObject {
    RoomObject::sized(ObjectKind::Panel10, 0.0, y - 0.3, 0.10, 0.60)
}

/// A 5 cm panel flush on the right wall of [`room`].
fn right_panel(y: f64) -> RoomObject {
    RoomObject::sized(ObjectKind::Panel5, 4.45, y - 0.3, 0.05, 0.60)
}

fn ceiling_panel(x: f64, y: f64) -> RoomObject {
    RoomObject::ceiling_panel(ObjectKind::Panel10, x, y, true)
}

fn layout(objects: Vec<RoomObject>) -> Layout {
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    lay.objects = objects;
    lay
}

fn all(lay: &Layout) -> Vec<usize> {
    (0..lay.objects.len()).collect()
}

fn group(objects: Vec<RoomObject>) -> ObjectGroup {
    let lay = layout(objects);
    lay.object_group(&all(&lay)).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn a_group_needs_two_or_more_objects_that_are_in_the_layout_once() {
    let lay = layout(vec![left_panel(1.0), left_panel(2.0), RoomObject::new(ObjectKind::Sofa, 2.25, 4.0)]);
    assert!(lay.object_group(&[]).is_none());
    assert!(lay.object_group(&[1]).is_none());
    assert!(lay.object_group(&[0, 3]).is_none());
    assert!(lay.object_group(&[1, 1]).is_none());
    let g = lay.object_group(&[2, 0]).unwrap();
    assert_eq!((g.count, g.name), (2, GroupName::Items));
}

#[test]
fn a_group_is_named_after_what_its_objects_are() {
    let sofa = RoomObject::new(ObjectKind::Sofa, 2.25, 4.0);
    let rug = RoomObject::new(ObjectKind::Rug, 2.25, 3.0);
    let soffit = RoomObject::new(ObjectKind::Soffit, 0.21, 0.21);
    let door = RoomObject::new(ObjectKind::Door, 1.0, 0.45);
    let window = RoomObject::sized(ObjectKind::Window, 2.0, 0.0, 1.2, 0.10);
    let title = |objects: Vec<RoomObject>| group(objects).title();
    assert_eq!(
        title(vec![ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0), ceiling_panel(3.0, 2.0)]),
        "3 ceiling panels"
    );
    // Wall panels of different thicknesses are still wall panels.
    assert_eq!(title(vec![left_panel(1.0), right_panel(1.0), left_panel(2.0), right_panel(2.0)]), "4 wall panels");
    assert_eq!(title(vec![sofa, sofa]), "2 sofas");
    assert_eq!(title(vec![door, door]), "2 doors");
    assert_eq!(title(vec![window, window, window]), "3 windows");
    assert_eq!(title(vec![soffit, soffit]), "2 soffit traps");
    assert_eq!(title(vec![left_panel(1.0), ceiling_panel(2.0, 2.0)]), "2 treatment pieces");
    assert_eq!(title(vec![left_panel(1.0), soffit, ceiling_panel(2.0, 2.0)]), "3 treatment pieces");
    assert_eq!(title(vec![sofa, left_panel(1.0)]), "2 items");
    assert_eq!(title(vec![door, window]), "2 items");
    assert_eq!(title(vec![sofa, rug]), "2 items");
    // Every kind has a name for several of it.
    for kind in ObjectKind::ALL {
        assert!(GroupName::Kind(kind).plural().ends_with('s'), "{kind:?}");
    }
    assert_eq!(GroupName::of(&[]), GroupName::Items);
}

#[test]
fn a_group_offers_the_fields_all_of_its_objects_have() {
    let sofa = RoomObject::new(ObjectKind::Sofa, 2.25, 4.0);
    let rug = RoomObject::new(ObjectKind::Rug, 2.25, 3.0);
    let soffit = RoomObject::new(ObjectKind::Soffit, 0.21, 0.21);
    let door = RoomObject::new(ObjectKind::Door, 1.0, 0.45);
    let window = RoomObject::sized(ObjectKind::Window, 2.0, 0.0, 1.2, 0.10);
    let none = GroupFields::default();

    // Four wall panels of one thickness on walls: everything a wall panel has.
    let f = group(vec![left_panel(1.0), left_panel(2.0), left_panel(3.0), left_panel(4.0)]).fields;
    let wall =
        GroupFields { air_gap: true, panel_type: true, thickness_choice: true, size: true, height: true, ..none };
    assert_eq!(f, wall);

    // Wall panels of two thicknesses are two kinds: no sizes.
    let f = group(vec![left_panel(1.0), right_panel(1.0)]).fields;
    assert_eq!(f, GroupFields { size: false, height: false, ..wall });

    // One of them stands in the room, where an air gap does nothing.
    let free = RoomObject::sized(ObjectKind::Panel10, 2.0, 2.7, 0.10, 0.60);
    let f = group(vec![left_panel(1.0), free]).fields;
    assert_eq!(f, GroupFields { air_gap: false, ..wall });

    // Ceiling panels: what their card had before, and their sizes.
    let f = group(vec![ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0)]).fields;
    let ceiling = GroupFields {
        air_gap: true,
        panel_type: true,
        thickness: true,
        size: true,
        size_is_length: true,
        grid: true,
        ..none
    };
    assert_eq!(f, ceiling);
    // Of two kinds once their thicknesses differ.
    let thick = ceiling_panel(3.0, 2.0).with_thickness(Some(0.15));
    assert_eq!(
        group(vec![ceiling_panel(1.0, 2.0), thick]).fields,
        GroupFields { size: false, size_is_length: false, ..ceiling }
    );

    // Wall panels with ceiling panels, and a panel with a soffit: the panel type only.
    let f = group(vec![left_panel(1.0), left_panel(2.0), ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0)]).fields;
    assert_eq!(f, GroupFields { panel_type: true, ..none });
    assert_eq!(group(vec![left_panel(1.0), soffit]).fields, GroupFields { panel_type: true, ..none });

    // Furniture of one kind: its sizes and height. A rug has no height to set; a door does.
    assert_eq!(group(vec![sofa, sofa]).fields, GroupFields { size: true, height: true, ..none });
    assert_eq!(group(vec![rug, rug]).fields, GroupFields { size: true, ..none });
    assert_eq!(group(vec![door, door]).fields, GroupFields { size: true, height: true, ..none });
    assert_eq!(group(vec![window, window]).fields, GroupFields { size: true, height: true, ..none });
    assert_eq!(group(vec![soffit, soffit]).fields, GroupFields { panel_type: true, size: true, height: true, ..none });

    // Nothing in common.
    assert_eq!(group(vec![sofa, left_panel(1.0)]).fields, none);
    assert_eq!(group(vec![door, window]).fields, none);
    assert_eq!(group(vec![sofa, rug]).fields, none);
    assert_eq!(GroupFields::of(room(), &[sofa]), none);
}

#[test]
fn a_group_counts_as_disabled_when_every_object_is() {
    let mut lay = layout(vec![left_panel(1.0), RoomObject::new(ObjectKind::Sofa, 2.25, 4.0), ceiling_panel(2.0, 2.0)]);
    lay.objects[1].disabled = true;
    assert!(!lay.object_group(&[0, 1]).unwrap().all_disabled);
    lay.objects[0].disabled = true;
    assert!(lay.object_group(&[0, 1]).unwrap().all_disabled);
    assert!(!lay.object_group(&[0, 1, 2]).unwrap().all_disabled);
}

#[test]
fn an_air_gap_goes_to_every_panel_up_to_its_own_limit() {
    let mut lay = layout(vec![left_panel(1.0), right_panel(1.0), left_panel(2.0), right_panel(2.0)]);
    let ids = all(&lay);
    assert!(lay.set_group_air_gap(&ids, 0.08));
    assert!(lay.objects.iter().all(|o| o.air_gap == Some(0.08)));
    assert!(lay.objects.iter().all(|o| near(shown_air_gap(lay.room, o), 0.08)));
    // The same again changes nothing; more than the largest gap is brought down to it.
    assert!(!lay.set_group_air_gap(&ids, 0.08));
    assert!(lay.set_group_air_gap(&ids, 5.0));
    assert!(lay.objects.iter().all(|o| o.air_gap == Some(AIR_GAP_MAX_M)));
    assert!(lay.set_group_air_gap(&ids, -1.0));
    assert!(lay.objects.iter().all(|o| o.air_gap.is_none()));
    assert!(!lay.set_group_air_gap(&ids, f64::NAN));

    // Ceiling panels: under a low ceiling the gap stops where the underside would be too low.
    let low = RoomDims::new(4.5, 6.0, 2.1);
    let mut lay = Layout::preset(low, LayoutPreset::Stereo);
    lay.objects = vec![ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0)];
    let limit = air_gap_limit(low, &lay.objects[0]);
    assert!(limit > 0.0 && limit < 0.2, "{limit}");
    assert!(lay.set_group_air_gap(&[0, 1], 0.2));
    assert!(lay.objects.iter().all(|o| near(o.air_gap.unwrap(), limit)));

    // Not for wall panels with ceiling panels, nor for a panel that is not on a wall.
    let standing = RoomObject::sized(ObjectKind::Panel10, 2.0, 2.7, 0.10, 0.60);
    for objects in [vec![left_panel(1.0), ceiling_panel(2.0, 2.0)], vec![left_panel(1.0), standing]] {
        let mut lay = layout(objects);
        let before = lay.clone();
        assert!(!lay.set_group_air_gap(&[0, 1], 0.05));
        assert_eq!(lay, before);
    }
}

#[test]
fn a_panel_type_goes_to_every_treatment_piece() {
    let soffit = RoomObject::new(ObjectKind::Soffit, 0.21, 0.21);
    let sofa = RoomObject::new(ObjectKind::Sofa, 2.25, 4.0);
    let mut lay = layout(vec![left_panel(1.0), ceiling_panel(2.0, 2.0), soffit, sofa]);
    let id = lay.add_panel_type("Type A");
    assert!(lay.set_group_panel_type(&[0, 1, 2], Some(id)));
    assert!(lay.objects[..3].iter().all(|o| o.panel_type == Some(id)));
    assert!(!lay.set_group_panel_type(&[0, 1, 2], Some(id)));
    // A type the layout does not have, and a group with furniture in it: nothing changes.
    let before = lay.clone();
    assert!(!lay.set_group_panel_type(&[0, 1, 2], Some(id + 1)));
    assert!(!lay.set_group_panel_type(&[0, 3], None));
    assert_eq!(lay, before);
    assert!(lay.set_group_panel_type(&[2, 0], None));
    assert_eq!(lay.objects.iter().map(|o| o.panel_type).collect::<Vec<_>>(), [None, Some(id), None, None]);
}

#[test]
fn a_thickness_goes_to_every_ceiling_panel() {
    let mut lay = layout(vec![ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0).with_thickness(Some(0.15))]);
    assert!(lay.set_group_thickness(&[0, 1], 0.07, false));
    assert!(lay.objects.iter().all(|o| near(o.panel_thickness_m(), 0.07) && o.kind == ObjectKind::Panel5));
    assert!(!lay.set_group_thickness(&[0, 1], 0.07, false));
    // Kept in its range; four inches typed in imperial is the 10 cm panel.
    assert!(lay.set_group_thickness(&[0, 1], 2.0, false));
    assert!(lay.objects.iter().all(|o| near(o.panel_thickness_m(), CEILING_PANEL_THICKNESS_RANGE_M.1)));
    assert!(lay.set_group_thickness(&[0, 1], 4.0 * 0.0254, true));
    assert!(lay.objects.iter().all(|o| o.kind == ObjectKind::Panel10 && o.thickness.is_none()));
    // Not for wall panels.
    let mut lay = layout(vec![left_panel(1.0), left_panel(2.0)]);
    let before = lay.clone();
    assert!(!lay.set_group_thickness(&[0, 1], 0.07, false));
    assert_eq!(lay, before);
}

#[test]
fn a_size_goes_to_every_object_of_one_kind() {
    let mut lay =
        layout(vec![RoomObject::new(ObjectKind::Sofa, 1.2, 4.0), RoomObject::new(ObjectKind::Sofa, 3.3, 2.0)]);
    let before = lay.objects.clone();
    assert!(lay.set_group_size(&[0, 1], Some(1.5), None));
    for (o, b) in lay.objects.iter().zip(&before) {
        assert!(near(o.w, 1.5) && near(o.d, b.d) && near(o.x, b.x) && near(o.y, b.y), "{o:?}");
    }
    assert!(lay.set_group_size(&[0, 1], None, Some(1.1)));
    assert!(lay.objects.iter().all(|o| near(o.w, 1.5) && near(o.d, 1.1)));
    assert!(!lay.set_group_size(&[0, 1], Some(1.5), Some(1.1)));
    assert!(!lay.set_group_size(&[0, 1], None, None));
    // Kept in its limits and inside the room.
    assert!(lay.set_group_size(&[0, 1], Some(0.01), Some(50.0)));
    assert!(lay.objects.iter().all(|o| near(o.w, 0.1) && near(o.d, 6.0) && near(o.y, 0.0)));
    assert!(!lay.set_group_size(&[0, 1], Some(f64::NAN), None));

    // Ceiling panels keep their kind whatever their face; wall panels go by their thinner side.
    let mut lay = layout(vec![ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0)]);
    assert!(lay.set_group_size(&[0, 1], Some(0.9), Some(0.9)));
    assert!(lay.objects.iter().all(|o| o.is_ceiling_panel() && o.kind == ObjectKind::Panel10 && near(o.w, 0.9)));
    let mut lay = layout(vec![left_panel(1.0), left_panel(2.0)]);
    assert!(lay.set_group_size(&[0, 1], Some(0.05), None));
    assert!(lay.objects.iter().all(|o| o.kind == ObjectKind::Panel5 && near(o.w, 0.05) && near(o.x, 0.0)));
    // A panel on the right or the back wall keeps the edge on its wall, so it stays mounted.
    let back = RoomObject::sized(ObjectKind::Panel10, 2.0, 5.9, 0.60, 0.10);
    let mut lay = layout(vec![right_panel(1.0), right_panel(2.0), back, back]);
    lay.objects[3].x = 3.0;
    assert!(lay.set_group_size(&[0, 1], Some(0.15), None));
    assert!(lay.objects[..2].iter().all(|o| o.kind == ObjectKind::Panel15 && near(o.x + o.w, 4.5)), "{lay:?}");
    assert!(lay.set_group_size(&[2, 3], None, Some(0.05)));
    assert!(lay.objects[2..].iter().all(|o| o.kind == ObjectKind::Panel5 && near(o.y + o.d, 6.0)));
    assert!(lay.objects.iter().all(|o| backing_wall(lay.room, o).is_some()));
    // Made narrower with its left edge kept, it would no longer count as mounted.
    let thick = |y: f64| RoomObject::sized(ObjectKind::Panel15, 4.35, y, 0.15, 0.60);
    assert!(backing_wall(room(), &RoomObject { kind: ObjectKind::Panel5, w: 0.05, ..thick(1.0) }).is_none());
    let mut lay = layout(vec![thick(1.0), thick(2.0)]);
    assert!(lay.set_group_size(&[0, 1], Some(0.05), None));
    assert!(lay.objects.iter().all(|o| near(o.x, 4.45) && backing_wall(lay.room, o).is_some()));

    // Not for objects of two kinds.
    let mut lay =
        layout(vec![RoomObject::new(ObjectKind::Sofa, 1.2, 4.0), RoomObject::new(ObjectKind::Desk, 3.3, 2.0)]);
    let before = lay.clone();
    assert!(!lay.set_group_size(&[0, 1], Some(1.5), None));
    assert_eq!(lay, before);
}

#[test]
fn a_height_goes_to_every_object_of_one_kind_within_its_own_limits() {
    let mut lay =
        layout(vec![RoomObject::new(ObjectKind::Cabinet, 1.0, 4.0), RoomObject::new(ObjectKind::Cabinet, 3.3, 2.0)]);
    assert!(lay.set_group_height(&[0, 1], 1.4));
    assert!(lay.objects.iter().all(|o| near(o.height(), 1.4)));
    assert!(!lay.set_group_height(&[0, 1], 1.4));
    assert!(lay.set_group_height(&[0, 1], 9.0));
    assert!(lay.objects.iter().all(|o| near(o.height(), OBJECT_HEIGHT_RANGE_M.1)));
    assert!(lay.set_group_height(&[0, 1], 0.0));
    assert!(lay.objects.iter().all(|o| near(o.height(), OBJECT_HEIGHT_RANGE_M.0)));

    // Wall panels stop 2 cm under the ceiling; one hung at a set height is brought down to fit.
    let mut lay = layout(vec![left_panel(1.0), RoomObject { bottom: Some(1.3), ..left_panel(2.0) }]);
    assert!(lay.set_group_height(&[0, 1], 2.0));
    for o in &lay.objects {
        assert!(near(shown_height(lay.room, o), 2.0), "{o:?}");
        let (lo, hi) = mounting(lay.room, o).panel;
        assert!(lo[2] >= 0.0 && hi[2] <= 2.58 + 1e-9, "{lo:?} {hi:?}");
    }
    assert!(near(lay.objects[1].bottom.unwrap(), 0.58));
    assert!(lay.set_group_height(&[0, 1], 3.0));
    assert!(lay.objects.iter().all(|o| near(shown_height(lay.room, o), 2.58)));

    // Windows: the top of the glass.
    let window = RoomObject::sized(ObjectKind::Window, 2.0, 0.0, 1.2, 0.10);
    let mut lay = layout(vec![window, RoomObject { x: 0.2, ..window }]);
    assert!(lay.set_group_height(&[0, 1], 1.8));
    assert!(lay.objects.iter().all(|o| near(crate::openings::window_z(lay.room, o).1, 1.8)));

    // Not for rugs, ceiling panels or objects of two kinds.
    for objects in [
        vec![RoomObject::new(ObjectKind::Rug, 2.0, 3.0), RoomObject::new(ObjectKind::Rug, 2.0, 4.5)],
        vec![ceiling_panel(1.0, 2.0), ceiling_panel(2.0, 2.0)],
        vec![RoomObject::new(ObjectKind::Sofa, 1.2, 4.0), RoomObject::new(ObjectKind::Desk, 3.3, 2.0)],
    ] {
        let mut lay = layout(objects);
        let before = lay.clone();
        assert!(!lay.set_group_height(&[0, 1], 1.0));
        assert_eq!(lay, before);
    }
    assert_eq!(height_limits(room(), &ceiling_panel(1.0, 2.0)), None);
}

#[test]
fn objects_can_move_together_until_the_first_reaches_a_wall() {
    // Panels on opposite walls cannot leave them: they can only slide along their walls.
    let panels = [left_panel(1.0), right_panel(2.0)];
    assert_eq!(shared_offset(room(), &panels, 0.7, 0.5), (0.0, 0.5));
    let (_, dy) = shared_offset(room(), &panels, 0.0, -9.0);
    assert!(near(dy, -panels[0].y));

    // Furniture and a rug.
    let floor = [RoomObject::new(ObjectKind::Sofa, 2.25, 4.0), RoomObject::new(ObjectKind::Rug, 2.25, 2.5)];
    assert_eq!(shared_offset(room(), &floor, -0.4, 0.3), (-0.4, 0.3));
    let (dx, dy) = shared_offset(room(), &floor, 9.0, 9.0);
    assert!(floor.iter().all(|o| o.x + o.w + dx < 4.5 + 1e-9 && o.y + o.d + dy < 6.0 + 1e-9), "{dx} {dy}");
    assert!(floor.iter().any(|o| near(o.x + o.w + dx, 4.5)) && floor.iter().any(|o| near(o.y + o.d + dy, 6.0)));

    // Objects that do not all fit along an axis get no move along it.
    let wide = [
        RoomObject::sized(ObjectKind::Rug, 0.0, 1.0, 4.5, 1.0),
        RoomObject::sized(ObjectKind::Rug, 0.5, 3.0, 4.5, 1.0),
    ];
    assert_eq!(shared_offset(room(), &wide, 0.3, 0.2), (0.0, 0.2));
}

#[test]
fn an_object_held_on_an_axis_does_not_stop_the_others_on_it() {
    // A sofa against the right wall and a rug with room to its right.
    let sofa = RoomObject::sized(ObjectKind::Sofa, 2.5, 4.0, 2.0, 0.9);
    let rug = RoomObject::sized(ObjectKind::Rug, 1.0, 2.0, 2.0, 1.5);
    assert_eq!(shared_offset(room(), [&sofa, &rug], 1.0, 0.5), (0.0, 0.5));
    // Held across the room, the sofa stays where it is and the rug goes on.
    let held = [(&sofa, (true, false)), (&rug, (false, false))];
    assert_eq!(shared_offset_held(room(), held, 1.0, 0.5), (1.0, 0.5));
    // Along the room it still moves, and stops both at the back wall.
    let (dx, dy) = shared_offset_held(room(), held, 1.0, 9.0);
    assert!(near(dx, 1.0) && near(dy, 6.0 - 4.9), "{dx} {dy}");
    // Held on both, it stops nothing.
    let held = [(&sofa, (true, true)), (&rug, (false, false))];
    assert_eq!(shared_offset_held(room(), held, 1.0, 2.0), (1.0, 2.0));
}

#[test]
fn objects_stop_together_at_an_inner_wall() {
    // An L-shaped room, cut out at x > 3, y > 4, with two ceiling panels side by side: one in
    // front of the cutout, one beside it.
    let room =
        room().with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 1.5, cut_length: 2.0 });
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let panels = [ceiling_panel(1.3, 2.6), ceiling_panel(3.5, 2.6)];
    // Towards the back the right one is stopped by the cutout after 0.8 m, and the left one,
    // which could go on, stops with it.
    let (dx, dy) = shared_offset(room, &panels, 0.0, 2.0);
    assert!(close(dx, 0.0) && close(dy, 0.8), "{dx} {dy}");
    assert_eq!(shared_offset(room, &panels[..1], 0.0, 2.0), (0.0, 2.0));
    // Each is then where it is put: none is pushed aside.
    for p in &panels {
        let moved = RoomObject { x: p.x + dx, y: p.y + dy, ..*p };
        let c = moved.clamped(room);
        assert!(close(c.x, moved.x) && close(c.y, moved.y), "{moved:?} {c:?}");
    }
    // Stopped towards the back, they still go sideways along the inner wall.
    let (dx, dy) = shared_offset(room, &panels, -0.5, 2.0);
    assert!(close(dx, -0.5) && close(dy, 0.8), "{dx} {dy}");
    // A move that ends inside the room is made in full.
    assert_eq!(shared_offset(room, &panels, -0.3, 0.5), (-0.3, 0.5));
    // A move the room's width and length stop is stopped as in a room without a cutout.
    let (dx, dy) = shared_offset(room, &panels, 9.0, -9.0);
    assert!(near(dx, 4.5 - 3.8) && near(dy, -2.0), "{dx} {dy}");
}

#[test]
fn wall_panels_on_walls_of_two_directions_share_no_size() {
    let front = RoomObject::sized(ObjectKind::Panel10, 2.0, 0.0, 0.60, 0.10);
    let back = RoomObject::sized(ObjectKind::Panel10, 2.0, 5.9, 0.60, 0.10);
    // On the same wall and on opposite walls a width means the same for all.
    assert!(group(vec![left_panel(1.0), left_panel(2.0)]).fields.size);
    assert!(group(vec![left_panel(1.0), RoomObject { kind: ObjectKind::Panel10, ..right_panel(2.0) }]).fields.size);
    assert!(group(vec![front, back]).fields.size);
    // On a side wall and on the front wall it is the thickness of one and the length of the
    // other: no shared field, and a size set anyway changes nothing.
    let g = group(vec![left_panel(1.0), front]);
    assert!(!g.fields.size && g.fields.thickness_choice && g.fields.air_gap && g.fields.height);
    let mut lay = layout(vec![left_panel(1.0), front]);
    let before = lay.clone();
    assert!(!lay.set_group_size(&[0, 1], Some(0.60), None));
    assert_eq!(lay, before);
}

#[test]
fn a_resized_wall_panel_keeps_the_edge_on_its_wall() {
    let right = RoomObject::sized(ObjectKind::Panel15, 4.35, 1.0, 0.15, 0.60);
    let thin = resized(room(), &right, Some(0.05), None);
    assert!(near(thin.x, 4.45) && near(thin.w, 0.05) && thin.kind == ObjectKind::Panel5, "{thin:?}");
    assert_eq!(backing_wall(room(), &thin), Some(Wall::Right));
    let back = RoomObject::sized(ObjectKind::Panel10, 2.0, 5.9, 0.60, 0.10);
    let thick = resized(room(), &back, None, Some(0.15));
    assert!(near(thick.y, 5.85) && thick.kind == ObjectKind::Panel15, "{thick:?}");
    assert_eq!(backing_wall(room(), &thick), Some(Wall::Back));
    // Anything else keeps its left and front edges.
    let sofa = RoomObject::new(ObjectKind::Sofa, 3.4, 5.4);
    let small = resized(room(), &sofa, Some(1.0), Some(0.5));
    assert!(near(small.x, sofa.x) && near(small.y, sofa.y) && near(small.w, 1.0) && near(small.d, 0.5));
    assert_eq!(resized(room(), &sofa, None, None), sofa.clamped(room()));
}

#[test]
fn a_wall_panel_near_its_wall_given_the_size_it_has_stays_where_it_is() {
    // A few millimetres off the right or the back wall a panel still counts as mounted there.
    // With its size unchanged it does not move, not even by a rounding step.
    let room = RoomDims::new(4.05, 4.05, 2.6);
    for k in 1..=30 {
        let off = 0.001 * k as f64;
        let right = RoomObject::sized(ObjectKind::Panel10, 3.95 - off, 1.0, 0.10, 0.60);
        let back = RoomObject::sized(ObjectKind::Panel10, 2.0, 3.95 - off, 0.60, 0.10);
        for o in [right, back] {
            assert!(backing_wall(room, &o).is_some(), "{o:?}");
            assert_eq!(resized(room, &o, None, None), o);
            assert_eq!(resized(room, &o, Some(o.w), Some(o.d)), o);
        }
    }
}

#[test]
fn a_layout_saved_before_groups_loads_and_saves_unchanged() {
    // Objects as they were saved before: a wall panel with an air gap, a ceiling panel, a sofa.
    let old = concat!(
        r#"[{"kind":"Panel10","x":0.0,"y":0.7,"w":0.1,"d":0.6,"h":0.0,"air_gap":0.05,"disabled":false,"open":false,"side_wall":false,"double_door":false,"hinge_flip":false,"window":{"double":false,"drapes":"None","drapes_closed":false,"sill":0.9}},"#,
        r#"{"kind":"Panel10","x":1.95,"y":2.4,"w":0.6,"d":1.2,"h":0.0,"mount":"Ceiling","disabled":false,"open":false,"side_wall":false,"double_door":false,"hinge_flip":false,"window":{"double":false,"drapes":"None","drapes_closed":false,"sill":0.9}},"#,
        r#"{"kind":"Sofa","x":1.25,"y":3.55,"w":2.0,"d":0.9,"h":0.0,"disabled":false,"open":false,"side_wall":false,"double_door":false,"hinge_flip":false,"window":{"double":false,"drapes":"None","drapes_closed":false,"sill":0.9}}]"#
    );
    let objects: Vec<RoomObject> = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_string(&objects).unwrap(), old);

    // A whole layout read and written again is the same text, and asking about its groups
    // changes nothing in it.
    let lay: Layout = serde_json::from_str(&serde_json::to_string(&layout(objects)).unwrap()).unwrap();
    let saved = serde_json::to_string(&lay).unwrap();
    let mut loaded: Layout = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded, lay);
    let g = loaded.object_group(&[0, 1, 2]).unwrap();
    assert_eq!((g.title().as_str(), g.fields), ("3 items", GroupFields::default()));
    assert_eq!(loaded.object_group(&[0, 1]).unwrap().title(), "2 treatment pieces");
    assert_eq!(serde_json::to_string(&loaded).unwrap(), saved);

    // An edit that changes nothing leaves the text as it was.
    assert!(!loaded.set_group_panel_type(&[0, 1], None));
    assert_eq!(serde_json::to_string(&loaded).unwrap(), saved);
}

#[test]
fn tv_allows_thin_depth_and_width_resize() {
    let tv = RoomObject::new(ObjectKind::Tv, 1.5, 0.2);
    assert!(near(tv.d, 0.08));
    let (min, _, _) = size_limits(room(), &tv);
    assert!(near(min, 0.02), "unexpected TV min dim: {min}");

    let wider = resized(room(), &tv, Some(1.9), Some(tv.d));
    assert!(near(wider.w, 1.9) && near(wider.d, 0.08), "{wider:?}");

    let thinner = resized(room(), &tv, None, Some(0.03));
    assert!(near(thinner.d, 0.03), "{thinner:?}");

    // Rotated TV keeps its thin dimension on width.
    let rot = RoomObject { w: tv.d, d: tv.w, facing: 1, ..tv };
    let taller = resized(room(), &rot, Some(rot.w), Some(1.8));
    assert!(near(taller.w, 0.08) && near(taller.d, 1.8), "{taller:?}");
}
