use super::*;
use crate::acoustics::{object_absorption_on, obstacle_box, simulate, Scene, SimOptions};
use crate::floor_covering::FloorCovering;
use crate::panel_type::report_type;
use crate::planner::{analyze, Layout, LayoutPreset, Liveliness, ObjectKind};
use crate::room::ModalModel;
use crate::treatment::{apply_modal_damping_typed, covers_wall_reflection, lf_alpha, PANEL_10_MAT};
use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;

fn room() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// A 10 cm panel, 60 cm wide and 1.2 m tall, flush with the left wall, `gap` behind it.
fn left_wall_panel(gap: Option<f64>) -> RoomObject {
    RoomObject { air_gap: gap, ..RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60) }
}

/// The same panel standing in the middle of the room.
fn free_panel(gap: Option<f64>) -> RoomObject {
    RoomObject { x: 2.0, ..left_wall_panel(gap) }
}

/// A bare stereo room with `objects` and `types`.
fn layout_with(objects: Vec<RoomObject>, types: Vec<PanelType>) -> Layout {
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    lay.rt60_s = Liveliness::Bare.rt60_s();
    lay.objects = objects;
    lay.panel_types = types;
    lay
}

/// The damping of every mode of the room with `objects` in it.
fn damped(objects: &[RoomObject], types: &[PanelType]) -> Vec<f64> {
    let mut m = ModalModel::new(room(), 300.0, 0.7, crate::SPEED_OF_SOUND);
    apply_modal_damping_typed(&mut m, objects, types);
    m.modes.iter().map(|m| m.delta).collect()
}

/// The damping of the modes below 120 Hz added up.
fn bass_damping(objects: &[RoomObject], types: &[PanelType]) -> f64 {
    let mut m = ModalModel::new(room(), 300.0, 0.7, crate::SPEED_OF_SOUND);
    apply_modal_damping_typed(&mut m, objects, types);
    m.modes.iter().filter(|m| m.omega < 2.0 * PI * 120.0).map(|m| m.delta).sum()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn a_layout_saved_before_the_air_gap_loads_and_saves_unchanged() {
    // An object as it was saved before: no key for the gap, nor for anything else added since
    // (the mount, the thickness, the panel type, the height it hangs at): read, it is the plain
    // wall panel, and it is written back letter for letter.
    let old_object = r#"{"kind":"Panel10","x":0.0,"y":2.0,"w":0.1,"d":0.6,"h":0.0,"disabled":false,"open":false,"side_wall":false,"double_door":false,"hinge_flip":false,"window":{"double":false,"drapes":"None","drapes_closed":false,"sill":0.9}}"#;
    let o: RoomObject = serde_json::from_str(old_object).unwrap();
    assert_eq!(o, left_wall_panel(None));
    assert_eq!(o.air_gap, None);
    assert_eq!(serde_json::to_string(&o).unwrap(), old_object);

    // A whole layout that never sets it: no key anywhere, and making it safe adds none.
    let mut lay = layout_with(vec![left_wall_panel(None), RoomObject::new(ObjectKind::Soffit, 0.21, 0.21)], vec![]);
    let sofa = lay.new_object(ObjectKind::Sofa);
    lay.objects.push(sofa);
    let lay: Layout = serde_json::from_str(&serde_json::to_string(&lay).unwrap()).unwrap();
    let old = serde_json::to_string(&lay).unwrap();
    assert!(!old.contains("air_gap"), "{old}");
    let mut loaded: Layout = serde_json::from_str(&old).unwrap();
    assert_eq!(loaded, lay);
    assert_eq!(serde_json::to_string(&loaded).unwrap(), old);
    loaded.clamp_into_room();
    assert_eq!(serde_json::to_string(&loaded).unwrap(), old);

    // A gap is saved with its object and comes back.
    let spaced = left_wall_panel(Some(0.1));
    let json = serde_json::to_string(&spaced).unwrap();
    assert!(json.contains("\"air_gap\":0.1"), "{json}");
    assert_eq!(serde_json::from_str::<RoomObject>(&json).unwrap(), spaced);
}

#[test]
fn the_gap_is_kept_in_its_range() {
    let gap = |g: f64| left_wall_panel(Some(g)).clamped(room()).air_gap;
    assert_eq!(gap(0.1), Some(0.1));
    assert_eq!(gap(0.5), Some(AIR_GAP_MAX_M));
    // Nothing, less than nothing, or not a number: flush.
    for none in [0.0, -0.2, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(gap(none), None, "{none}");
    }
    assert_eq!(left_wall_panel(None).clamped(room()).air_gap, None);
    // The same range on a piece that has no use for a gap.
    let soffit = |g: f64| RoomObject { air_gap: Some(g), kind: ObjectKind::Soffit, ..left_wall_panel(None) };
    assert_eq!(soffit(0.1).clamped(room()).air_gap, Some(0.1));
    assert_eq!(soffit(5.0).clamped(room()).air_gap, Some(AIR_GAP_MAX_M));
    for none in [0.0, -1.0, f64::NAN] {
        assert_eq!(soffit(none).clamped(room()).air_gap, None, "{none}");
    }
    // The calculations keep to the range whatever the object says.
    assert!(near(mounting(room(), &left_wall_panel(Some(0.5))).gap, AIR_GAP_MAX_M));
    for none in [0.0, -0.2, f64::NAN, f64::INFINITY] {
        assert_eq!(mounting(room(), &left_wall_panel(Some(none))), mounting(room(), &left_wall_panel(None)));
    }
    assert_eq!(gap_frequency_scale(0.10, f64::NAN), 1.0);
    assert_eq!(gap_frequency_scale(0.10, 0.0), 1.0);
    assert!(near(gap_frequency_scale(0.10, 5.0), 0.10 / 0.25));
}

#[test]
fn the_panel_stands_off_its_wall_and_blocks_the_space_behind_it() {
    let room = room();
    let x = |b: Box3| (b.0[0], b.1[0]);
    let y = |b: Box3| (b.0[1], b.1[1]);
    let same = |a: (f64, f64), b: (f64, f64)| near(a.0, b.0) && near(a.1, b.1);

    let left = left_wall_panel(Some(0.10));
    let m = mounting(room, &left);
    assert_eq!(m.backing, Some(Wall::Left));
    assert!(near(m.gap, 0.10));
    // The footprint and the flush box stay on the wall.
    assert_eq!(m.flush, treatment_box(room, &left));
    assert_eq!(m.flush, treatment_box(room, &left_wall_panel(None)));
    assert!(same(x(m.flush), (0.0, 0.10)) && same(x(m.panel), (0.10, 0.20)) && same(x(m.solid), (0.0, 0.20)));
    // Along the wall and in height nothing moves.
    for b in [m.panel, m.solid] {
        assert!(same(y(b), (2.0, 2.6)) && near(b.0[2], 0.5) && near(b.1[2], 1.7), "{b:?}");
    }
    // The obstacle is the whole space, from the wall to the front face.
    assert_eq!(obstacle_box(room, &left), Some(m.solid));
    assert_eq!(obstacle_box(room, &left_wall_panel(None)), Some(treatment_box(room, &left)));

    // The other three walls: always into the room.
    let right = RoomObject { x: 4.4, ..left };
    let m = mounting(room, &right);
    assert_eq!(m.backing, Some(Wall::Right));
    assert!(same(x(m.panel), (4.3, 4.4)) && same(x(m.solid), (4.3, 4.5)), "{m:?}");
    let front = RoomObject { air_gap: Some(0.25), ..RoomObject::sized(ObjectKind::Panel5, 1.8, 0.0, 0.60, 0.05) };
    let m = mounting(room, &front);
    assert_eq!(m.backing, Some(Wall::Front));
    assert!(same(y(m.panel), (0.25, 0.30)) && same(y(m.solid), (0.0, 0.30)), "{m:?}");
    let back = RoomObject { y: 5.95, ..front };
    let m = mounting(room, &back);
    assert_eq!(m.backing, Some(Wall::Back));
    assert!(same(y(m.panel), (5.70, 5.75)) && same(y(m.solid), (5.70, 6.0)), "{m:?}");
    assert!(same(x(m.panel), (1.8, 2.4)));

    // A panel mounted a little off its wall (within the flush tolerance): the space behind it
    // still reaches the wall.
    let nearly = RoomObject { x: 0.02, ..left };
    let m = mounting(room, &nearly);
    assert!(same(x(m.panel), (0.12, 0.22)) && same(x(m.solid), (0.0, 0.22)), "{m:?}");

    // What other things keep off: the same space on the floor.
    let o = occupied(room, &left);
    assert!(near(o.x, 0.0) && near(o.w, 0.20) && near(o.y, 2.0) && near(o.d, 0.60));
    assert_eq!(o.air_gap, None);
    assert_eq!(occupied(room, &left_wall_panel(None)), left_wall_panel(None));
    assert!(left.gap(0.25, 2.3) > 0.12 && o.gap(0.25, 2.3) < 0.12);
}

#[test]
fn the_gap_stops_where_the_room_does() {
    // A thick piece on the left wall of a narrow room: 20 cm between it and the right wall.
    let narrow = RoomDims::new(1.5, 6.0, 2.6);
    let thick = RoomObject { air_gap: Some(0.30), ..RoomObject::sized(ObjectKind::Panel15, 0.0, 2.0, 1.30, 2.0) };
    let m = mounting(narrow, &thick);
    assert_eq!(m.backing, Some(Wall::Left));
    assert!((m.gap - 0.20).abs() < 1e-5, "{}", m.gap);
    assert!(m.panel.1[0] <= 1.5 + 1e-9 && m.solid.1[0] <= 1.5 + 1e-9, "{m:?}");
    assert!((air_gap_limit(narrow, &thick) - 0.20).abs() < 1e-5);
    // A smaller gap fits as asked.
    assert!(near(mounting(narrow, &RoomObject { air_gap: Some(0.15), ..thick }).gap, 0.15));
    // Room to spare: the whole range, whatever the object has now.
    assert!(near(air_gap_limit(room(), &left_wall_panel(None)), AIR_GAP_MAX_M));
    assert_eq!(air_gap_limit(room(), &free_panel(Some(0.1))), 0.0);

    // Under a ceiling that comes down away from the wall the panel stays under it.
    let attic = RoomDims::slanted(4.5, 6.0, 1.5, 2.6, crate::room::SlopeWall::Left);
    let tall = RoomObject { h: 2.4, ..left_wall_panel(Some(0.30)) };
    let m = mounting(attic, &tall);
    let low = attic.min_ceiling_over_rect(m.solid.0[0], m.solid.0[1], m.solid.1[0], m.solid.1[1]);
    assert!(m.gap > 0.0 && m.panel.1[2] <= low - 0.02 + 1e-9, "{m:?} under {low}");
}

#[test]
fn the_gap_works_on_the_inner_walls_of_a_cutout_and_on_the_walls_of_a_bay() {
    use crate::room::{Bay, CutoutCorner, Footprint, SlopeWall};
    // The panel `o` is mounted on `wall` at `coord` and stands `gap` off it, into the room: it
    // and the space behind it stay inside the floor plan, and that space reaches the wall.
    let check = |room: RoomDims, o: RoomObject, wall: Wall, coord: f64, gap: f64| {
        let (on, at) = backing_wall_coord(room, &o).expect("it is on a wall");
        assert!(on == wall && near(at, coord), "{on:?} at {at}: {o:?}");
        let m = mounting(room, &o);
        assert_eq!(m.backing, Some(wall), "{o:?}");
        assert!(near(m.gap, gap), "{m:?}");
        for b in [m.panel, m.solid] {
            let (w, d) = (b.1[0] - b.0[0], b.1[1] - b.0[1]);
            let (x, y, cw, cd) = room.clamp_rect(b.0[0], b.0[1], w, d);
            assert!(near(x, b.0[0]) && near(y, b.0[1]) && near(cw, w) && near(cd, d), "{b:?} is not inside");
            assert!(b.1[2] <= room.min_ceiling_over_rect(b.0[0], b.0[1], b.1[0], b.1[1]) + 1e-9, "{b:?}");
        }
        let (axis, into) = match wall {
            Wall::Left => (0, 1.0),
            Wall::Right => (0, -1.0),
            Wall::Front => (1, 1.0),
            Wall::Back => (1, -1.0),
        };
        // From the wall to the front face, the panel's own thickness after the gap.
        let (at_wall, face) =
            if into > 0.0 { (m.solid.0[axis], m.solid.1[axis]) } else { (m.solid.1[axis], m.solid.0[axis]) };
        let thickness = m.flush.1[axis] - m.flush.0[axis];
        assert!(near(at_wall, coord) && near((face - coord) * into, gap + thickness), "{m:?}");
        assert!(near((m.panel.0[axis] - m.flush.0[axis]) * into, gap), "{m:?}");
        // What other things keep off is that space, and the box in the way of the sound too.
        let taken = occupied(room, &o);
        assert!(near(taken.x, m.solid.0[0]) && near(taken.y, m.solid.0[1]), "{taken:?}");
        assert!(near(taken.x + taken.w, m.solid.1[0]) && near(taken.y + taken.d, m.solid.1[1]), "{taken:?}");
        assert_eq!(obstacle_box(room, &o), Some(m.solid));
    };
    let gapped = |gap: f64, x: f64, y: f64, w: f64, d: f64| RoomObject {
        air_gap: Some(gap),
        ..RoomObject::sized(ObjectKind::Panel10, x, y, w, d)
    };

    // An L-shaped room: the back right corner is cut out, 1.5 m wide and 2 m long. Its inner
    // walls are at x = 3 m (facing left) and at y = 4 m (facing the front).
    let l_room = RoomDims::new(4.5, 6.0, 2.6)
        .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 1.5, cut_length: 2.0 })
        .normalized();
    for gap in [0.10, 0.30] {
        check(l_room, gapped(gap, 2.9, 4.6, 0.10, 0.60), Wall::Right, 3.0, gap);
        check(l_room, gapped(gap, 3.4, 3.9, 0.60, 0.10), Wall::Back, 4.0, gap);
        assert!(near(air_gap_limit(l_room, &gapped(gap, 2.9, 4.6, 0.10, 0.60)), AIR_GAP_MAX_M));
    }
    // A wing too narrow for the whole range: a piece 60 cm thick on the inner wall of a wing
    // 80 cm wide has 20 cm left.
    let narrow = RoomDims::new(4.5, 6.0, 2.6)
        .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 3.7, cut_length: 2.0 })
        .normalized();
    let deep = RoomObject { air_gap: Some(0.30), ..RoomObject::sized(ObjectKind::Panel15, 0.2, 4.5, 0.60, 1.0) };
    assert!((air_gap_limit(narrow, &deep) - 0.20).abs() < 1e-5, "{}", air_gap_limit(narrow, &deep));
    check(narrow, RoomObject { air_gap: Some(0.15), ..deep }, Wall::Right, 0.8, 0.15);
    let cut_short = mounting(narrow, &deep);
    assert!((cut_short.gap - 0.20).abs() < 1e-5 && cut_short.panel.0[0] >= -1e-9, "{cut_short:?}");

    // A box bay in the right wall of a room 4.6 m wide, 2.4 m wide and 0.6 m deep: its outer wall is at x = 5.2 m and
    // its side walls at y = 1.7 m and y = 4.1 m.
    let bay = Bay { front: 2.4, ..Bay::new(SlopeWall::Right) };
    let bay_room = RoomDims::new(5.2, 5.8, 2.5).with_bay(Some(bay)).normalized();
    assert!(near(bay_room.main_box()[2], 4.6), "{:?}", bay_room.main_box());
    for gap in [0.10, 0.30] {
        check(bay_room, gapped(gap, 5.1, 2.6, 0.10, 0.60), Wall::Right, 5.2, gap);
    }
    check(bay_room, gapped(0.10, 4.7, 1.7, 0.40, 0.10), Wall::Front, 1.7, 0.10);
    check(bay_room, gapped(0.10, 4.7, 4.0, 0.40, 0.10), Wall::Back, 4.1, 0.10);
}

#[test]
fn a_panel_that_is_not_on_a_wall_ignores_its_gap() {
    let room = room();
    let types = [report_type(1)];
    // In the middle of the room, or with only its end against a wall.
    let end_on = RoomObject { air_gap: Some(0.10), ..RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.60, 0.10) };
    for o in [free_panel(Some(0.10)), end_on, RoomObject { panel_type: Some(1), ..free_panel(Some(0.10)) }] {
        let flush = RoomObject { air_gap: None, ..o };
        let m = mounting(room, &o);
        assert_eq!((m.backing, m.gap), (None, 0.0));
        assert_eq!(m, mounting(room, &flush));
        assert_eq!((m.panel, m.solid), (m.flush, m.flush));
        assert_eq!(backing_wall(room, &o), None);
        assert_eq!(obstacle_box(room, &o), obstacle_box(room, &flush));
        assert_eq!(occupied(room, &o), o);
        assert_eq!(material_mounted(room, &o, &types), material_of(&flush, &types));
        assert_eq!(
            object_absorption_on(room, &o, &types, FloorCovering::Hard),
            object_absorption_on(room, &flush, &types, FloorCovering::Hard)
        );
        for f in [40.0, 80.0, 125.0, 250.0] {
            assert_eq!(lf_alpha_mounted(room, &o, &types, f), lf_alpha_typed(&flush, &types, f));
        }
        assert_eq!(damped(&[o], &types), damped(&[flush], &types));
    }
    // In a corner with its broad face on the left wall: that is its backing wall.
    let corner = RoomObject { y: 0.0, ..left_wall_panel(Some(0.10)) };
    assert_eq!(backing_wall(room, &corner), Some(Wall::Left));
    assert_eq!(backing_wall(room, &left_wall_panel(None)), Some(Wall::Left));
    // A soffit has no gap.
    let soffit = RoomObject { air_gap: Some(0.2), ..RoomObject::sized(ObjectKind::Soffit, 0.0, 0.0, 0.42, 0.42) };
    let m = mounting(room, &soffit);
    assert_eq!((m.backing, m.gap, m.solid), (None, 0.0, m.flush));
    assert_eq!(material_mounted(room, &soffit, &[]), material_of(&soffit, &[]));
    assert_eq!(lf_alpha_gap(&soffit, &[], 0.2, 60.0), lf_alpha(&soffit, 60.0));
    assert_eq!(damped(&[soffit], &[]), damped(&[RoomObject { air_gap: None, ..soffit }], &[]));
}

#[test]
fn the_gap_shifts_the_bass_curve_down_in_frequency() {
    // A 10 cm panel with a 10 cm gap: s = 0.10 / 0.15.
    let p = left_wall_panel(Some(0.10));
    let s = gap_frequency_scale(p.panel_thickness_m(), 0.10);
    assert!((s - 0.6667).abs() < 1e-4, "{s}");
    // Flush at 80 Hz: 0.99 r / (1 + r) with r = (80 / 128)².
    assert!((lf_alpha(&p, 80.0) - 0.278).abs() < 5e-4);
    // With the gap, the flush value at 120 Hz.
    let with_gap = lf_alpha_gap(&p, &[], 0.10, 80.0);
    assert!((with_gap - 0.463).abs() < 5e-4, "{with_gap}");
    let r = (120.0_f64 / 128.0).powi(2);
    assert!((with_gap - 0.99 * r / (1.0 + r)).abs() < 1e-12);
    assert_eq!(lf_alpha_mounted(room(), &p, &[], 80.0), with_gap);
    for f in [30.0, 50.0, 80.0, 125.0, 200.0, 400.0] {
        assert!((lf_alpha_gap(&p, &[], 0.10, f) - lf_alpha(&p, f / s)).abs() < 1e-12);
        assert!(lf_alpha_gap(&p, &[], 0.10, f) > lf_alpha(&p, f));
        assert!(lf_alpha_gap(&p, &[], 0.30, f) > lf_alpha_gap(&p, &[], 0.10, f));
        assert!(lf_alpha_gap(&p, &[], 0.30, f) <= 0.99);
        // No gap: the flush curve exactly.
        assert_eq!(lf_alpha_gap(&p, &[], 0.0, f), lf_alpha(&p, f));
        assert_eq!(lf_alpha_mounted(room(), &left_wall_panel(None), &[], f), lf_alpha(&p, f));
    }
    // A thinner panel gains more from the same gap.
    let thin = RoomObject { w: 0.05, kind: ObjectKind::Panel5, ..p };
    assert!(near(gap_frequency_scale(thin.panel_thickness_m(), 0.10), 0.5));
}

#[test]
fn the_gap_raises_the_two_lowest_octave_bands_only() {
    let room = room();
    let p = left_wall_panel(Some(0.10));
    let s = 0.10 / 0.15;
    let mat = material_mounted(room, &p, &[]).unwrap();
    for (b, &fc) in BANDS_HZ.iter().enumerate() {
        let flush = PANEL_10_MAT.alpha[b];
        if b < 2 {
            let want = (flush + lf_alpha(&p, fc / s) - lf_alpha(&p, fc)).clamp(flush, 0.99);
            assert!((mat.alpha[b] - want).abs() < 1e-12 && mat.alpha[b] > flush + 0.05, "{fc} Hz: {}", mat.alpha[b]);
        } else {
            assert_eq!(mat.alpha[b], flush);
        }
    }
    assert!((mat.alpha[0] - 0.672).abs() < 1e-3 && (mat.alpha[1] - 0.952).abs() < 1e-3, "{:?}", mat.alpha);
    assert_eq!((mat.name, mat.scattering), (PANEL_10_MAT.name, PANEL_10_MAT.scattering));
    assert_eq!(material_gap(&p, &[], 0.10), Some(mat));
    // A band never goes over the limit, or under its flush value.
    let deep = RoomObject { w: 0.15, kind: ObjectKind::Panel15, ..left_wall_panel(Some(0.30)) };
    let m = material_mounted(room, &deep, &[]).unwrap();
    assert!(m.alpha[0] > 0.72 && m.alpha[0] <= 0.99 && m.alpha[1] <= 0.99 && m.alpha[1] >= 0.95, "{:?}", m.alpha);

    // The piece counts the area of the flush panel: the bands from 500 Hz up are what they
    // were, the two below are up.
    let (with_gap, flush) = (
        object_absorption_on(room, &p, &[], FloorCovering::Hard).unwrap(),
        object_absorption_on(room, &left_wall_panel(None), &[], FloorCovering::Hard).unwrap(),
    );
    assert!(with_gap[0] > flush[0] + 0.05 && with_gap[1] > flush[1] + 0.05);
    assert_eq!(with_gap[2..], flush[2..]);
    let (lo, hi) = treatment_box(room, &p);
    let area = crate::treatment::exposed_and_covered_areas(room, lo, hi);
    let want = area.0 * mat.alpha[0] - area.1 * crate::acoustics::WALLS.alpha[0];
    assert!((with_gap[0] - want).abs() < 1e-12);

    // The absorption list and the reverberation estimates follow.
    let rows = |o: RoomObject| Scene::new(&layout_with(vec![o], vec![])).absorption();
    let ((gap_rows, gap_surface), (flush_rows, flush_surface)) = (rows(p), rows(left_wall_panel(None)));
    assert_eq!(gap_surface, flush_surface);
    assert_eq!(gap_rows.len(), flush_rows.len());
    for ((name, a), (flush_name, f)) in gap_rows.iter().zip(&flush_rows) {
        assert_eq!(name, flush_name);
        if name == PANEL_10_MAT.name {
            assert!(a[0] > f[0] + 0.05 && a[1] > f[1] + 0.05 && a[2..] == f[2..], "{a:?} vs {f:?}");
            assert!((a[0] - area.0 * mat.alpha[0]).abs() < 1e-12);
        } else {
            assert_eq!(a, f, "{name}");
        }
    }
    // Standing on the floor, it covers the floor the flush panel covers, not that under the gap.
    let on_floor = |gap: Option<f64>| rows(RoomObject { bottom: Some(0.0), ..left_wall_panel(gap) });
    let ((gap_rows, gap_surface), (flush_rows, flush_surface)) = (on_floor(Some(0.30)), on_floor(None));
    assert_eq!(gap_surface, flush_surface);
    let floor = |rows: &[(String, crate::acoustics::Bands)]| {
        rows.iter().find(|(name, _)| name == crate::acoustics::FLOOR.name).map(|(_, a)| *a)
    };
    assert!(floor(&gap_rows).is_some());
    assert_eq!(floor(&gap_rows), floor(&flush_rows));
    let (e_gap, e_flush) = (
        Scene::new(&layout_with(vec![p], vec![])).eyring(),
        Scene::new(&layout_with(vec![left_wall_panel(None)], vec![])).eyring(),
    );
    assert!(e_gap[0] < e_flush[0] && e_gap[1] < e_flush[1] && e_gap[2..] == e_flush[2..]);
}

#[test]
fn a_typed_panel_with_a_gap_uses_its_type_shifted() {
    let room = room();
    let types = [report_type(1)];
    let typed = RoomObject { panel_type: Some(1), ..left_wall_panel(Some(0.10)) };
    let flush = RoomObject { air_gap: None, ..typed };
    let s = 0.10 / 0.15;
    // The bass curve: the type's own, read at f / s.
    for f in [40.0, 63.0, 80.0, 100.0, 160.0] {
        let want = types[0].bass_alpha(f / s).min(0.99);
        assert!((lf_alpha_mounted(room, &typed, &types, f) - want).abs() < 1e-12, "{f}");
        assert!(lf_alpha_mounted(room, &typed, &types, f) >= lf_alpha_typed(&flush, &types, f));
        assert_eq!(lf_alpha_mounted(room, &flush, &types, f), types[0].bass_alpha(f));
    }
    assert!((lf_alpha_mounted(room, &typed, &types, 80.0) - types[0].bass_alpha(120.0)).abs() < 1e-12);
    assert!(lf_alpha_mounted(room, &typed, &types, 80.0) > 0.5 && types[0].bass_alpha(80.0) < 0.15);
    // The thickness in the scale is the panel's own, as drawn, type or not.
    let thick = RoomObject { w: 0.20, ..typed };
    assert!((lf_alpha_mounted(room, &thick, &types, 80.0) - types[0].bass_alpha(80.0 * 1.25)).abs() < 1e-12);

    // The octave bands: the type's flush values, the two lowest raised by the type's curve.
    let (mat, flush_mat) = (material_mounted(room, &typed, &types).unwrap(), material_of(&flush, &types).unwrap());
    for (b, &fc) in BANDS_HZ.iter().enumerate() {
        let want = if b < 2 {
            let gain = types[0].bass_alpha(fc / s) - types[0].bass_alpha(fc);
            (flush_mat.alpha[b] + gain).clamp(flush_mat.alpha[b], 0.99)
        } else {
            flush_mat.alpha[b]
        };
        assert!((mat.alpha[b] - want).abs() < 1e-12, "{fc} Hz");
    }
    assert!(mat.alpha[0] > flush_mat.alpha[0] + 0.1, "{:?} vs {:?}", mat.alpha, flush_mat.alpha);
    // Without the type in the layout: the built-in panel with the gap.
    assert_eq!(material_mounted(room, &typed, &[]), material_mounted(room, &left_wall_panel(Some(0.10)), &[]));

    // Modal damping uses the shifted type too: more than flush, and not what the built-in
    // panel with the same gap gives.
    assert!(bass_damping(&[typed], &types) > bass_damping(&[flush], &types) + 1e-6);
    assert!((bass_damping(&[typed], &types) - bass_damping(&[typed], &[])).abs() > 1e-6);
}

#[test]
fn the_gap_damps_the_modes_from_where_the_panel_stands() {
    let (flush, spaced) = (left_wall_panel(None), left_wall_panel(Some(0.10)));
    let (bare, d_flush, d_gap) = (damped(&[], &[]), damped(&[flush], &[]), damped(&[spaced], &[]));
    let room = room();
    let m = mounting(room, &spaced);
    // Each mode's added damping: the area of the flush panel, the shifted curve, and the mode's
    // shape integrated with tensor-product midpoint quadrature on the backing wall boundary (`m.flush`).
    let model = ModalModel::new(room, 300.0, 0.7, crate::SPEED_OF_SOUND);
    let area = crate::treatment::exposed_and_covered_areas(room, m.flush.0, m.flush.1).0;
    let (lo, hi) = m.flush;
    let nodes = |extent: f64| -> &'static [f64] {
        if extent < 0.25 {
            &[0.5]
        } else if extent < 1.5 {
            &[1.0 / 6.0, 0.5, 5.0 / 6.0]
        } else {
            &[0.125, 0.375, 0.625, 0.875]
        }
    };
    let (us, vs, ws) = (nodes(hi[0] - lo[0]), nodes(hi[1] - lo[1]), nodes(hi[2] - lo[2]));
    let mut points = Vec::with_capacity(us.len() * vs.len() * ws.len());
    for &u in us {
        for &v in vs {
            for &w in ws {
                points.push(crate::room::Point3::new(
                    lo[0] + u * (hi[0] - lo[0]),
                    lo[1] + v * (hi[1] - lo[1]),
                    lo[2] + w * (hi[2] - lo[2]),
                ));
            }
        }
    }
    let wt = 1.0 / points.len() as f64;
    let n = model.modes.len();
    let mut psi2 = vec![0.0; n];
    let mut shapes = vec![0.0; n];
    for p in points {
        model.shapes_into(&room.clamp(p, 0.01), &mut shapes);
        psi2.iter_mut().zip(&shapes).for_each(|(acc, v)| *acc += wt * v * v);
    }
    let coeff = model.c / (16.0 * room.volume());
    let mut checked = 0;
    for (i, mode) in model.modes.iter().enumerate() {
        let f = mode.omega / (2.0 * PI);
        let added = d_gap[i] - bare[i];
        if mode.omega <= 1e-6 || added < 1e-9 {
            continue;
        }
        let want = coeff * area * lf_alpha(&spaced, f / (0.10 / 0.15)).min(0.99) * (psi2[i] / mode.lambda).min(8.0);
        assert!((added - want).abs() < 1e-9 * want.max(1.0), "{f:.1} Hz: {added} vs {want}");
        checked += 1;
    }
    assert!(checked > 20, "{checked}");
    // Over the bass it damps more than the flush panel.
    assert!(bass_damping(&[spaced], &[]) > bass_damping(&[flush], &[]) + 1e-6);
    assert!(bass_damping(&[flush], &[]) > bass_damping(&[], &[]) + 1e-6);
    assert_ne!(d_gap, d_flush);
}

#[test]
fn no_gap_gives_exactly_the_results_it_gave() {
    let mut plain = layout_with(vec![left_wall_panel(None)], vec![report_type(1)]);
    for kind in [ObjectKind::Soffit, ObjectKind::Panel15, ObjectKind::Panel5, ObjectKind::Sofa] {
        let o = plain.new_object(kind);
        plain.objects.push(o);
    }
    plain.objects[2].panel_type = Some(1);
    // A gap of nothing, and one that is not a number.
    let mut zero = plain.clone();
    zero.objects.iter_mut().for_each(|o| o.air_gap = Some(0.0));
    let mut nan = plain.clone();
    nan.objects.iter_mut().for_each(|o| o.air_gap = Some(f64::NAN));

    let bits = |l: &Layout| damped(&l.objects, &l.panel_types).iter().map(|d| d.to_bits()).collect::<Vec<_>>();
    let opts = SimOptions { rays: 1200, seed: 5 };
    let (a, s) = (analyze(&plain), simulate(&plain, &opts, &AtomicBool::new(false)).unwrap());
    for other in [&zero, &nan] {
        assert_eq!(bits(other), bits(&plain));
        let b = analyze(other);
        assert_eq!((&b.curve, &b.modes, &b.reflections), (&a.curve, &a.modes, &a.reflections));
        assert_eq!(b.scores.rough_db.to_bits(), a.scores.rough_db.to_bits());
        assert_eq!(simulate(other, &opts, &AtomicBool::new(false)).unwrap(), s);
        assert_eq!(Scene::new(other).absorption(), Scene::new(&plain).absorption());
        for (o, p) in other.objects.iter().zip(&plain.objects) {
            let room = other.room;
            assert_eq!(material_mounted(room, o, &other.panel_types), material_of(p, &plain.panel_types));
            assert_eq!(
                object_absorption_on(room, o, &other.panel_types, FloorCovering::Hard),
                object_absorption_on(room, p, &plain.panel_types, FloorCovering::Hard)
            );
            assert_eq!(obstacle_box(room, o), obstacle_box(room, p));
            if o.kind.is_treatment() {
                assert_eq!(obstacle_box(room, o), Some(treatment_box(room, p)));
            }
        }
    }
    // With a real gap the bass and the ray trace do change.
    let mut spaced = plain.clone();
    spaced.objects.iter_mut().for_each(|o| o.air_gap = Some(0.15));
    assert_ne!(bits(&spaced), bits(&plain));
    assert_ne!(simulate(&spaced, &opts, &AtomicBool::new(false)).unwrap(), s);
}

#[test]
fn a_reflection_behind_a_panel_with_a_gap_is_still_treated() {
    let room = room();
    // A bounce on the left wall at 1.1 m, behind the panel.
    let covers = |o: RoomObject| covers_wall_reflection(room, &[o], Wall::Left, 0.0, 0.0, 2.3, 1.1).is_some();
    assert!(
        covers(left_wall_panel(None)) && covers(left_wall_panel(Some(0.10))) && covers(left_wall_panel(Some(0.30)))
    );

    // The planner's reflection list: the panels placed on the bounces treat them, gap or not.
    let mut lay = layout_with(vec![], vec![]);
    let before = analyze(&lay).reflections.iter().filter(|r| r.treated).count();
    for _ in 0..2 {
        let p = lay.new_object(ObjectKind::Panel10);
        lay.objects.push(p);
    }
    let flush = analyze(&lay).reflections;
    assert!(flush.iter().filter(|r| r.treated).count() > before);
    lay.objects.iter_mut().for_each(|o| o.air_gap = Some(0.20));
    assert!(lay.objects.iter().all(|o| mounting(room, o).gap > 0.19));
    let spaced = analyze(&lay).reflections;
    assert_eq!(
        spaced.iter().map(|r| r.treated).collect::<Vec<_>>(),
        flush.iter().map(|r| r.treated).collect::<Vec<_>>()
    );
    // Each treated one is on the front face of its panel, 10 cm from the wall flush and 30 cm
    // with the gap; the others are as they were.
    let off_wall = |r: &crate::planner::Reflection| (r.x - r.wall_x).abs();
    for (f, s) in flush.iter().zip(&spaced) {
        if f.treated {
            assert!(f.panel.is_some() && f.panel == s.panel);
            assert!(near(off_wall(f), 0.10) && near(off_wall(s), 0.30), "{f:?} {s:?}");
        } else {
            assert_eq!(s, f);
        }
    }
}

#[test]
fn a_reflection_whose_path_passes_through_a_spaced_panel_stays_and_is_treated() {
    let room = room();
    let mut lay = layout_with(vec![], vec![]);
    let bare = analyze(&lay).reflections;
    // A side-wall bounce of a speaker that stands nearer the front wall than the bounce.
    let r = *bare
        .iter()
        .find(|r| matches!(r.wall, Wall::Left | Wall::Right) && lay.speakers[r.speaker].pos.y < r.y - 0.5)
        .expect("a side-wall reflection");
    assert!(!r.treated);
    // A panel on that wall that ends 5 cm short of the bounce, on the speaker's side of it.
    let x = if r.wall == Wall::Left { 0.0 } else { room.width - 0.10 };
    let mut panel = RoomObject::sized(ObjectKind::Panel10, x, r.y - 0.05 - 0.60, 0.10, 0.60);
    let same = |list: &[crate::planner::Reflection]| {
        list.iter().find(|q| q.speaker == r.speaker && q.wall == r.wall && (q.y - r.y).abs() < 1e-6).copied()
    };
    lay.objects.push(panel);
    assert!(covers_wall_reflection(room, &lay.objects, r.wall, r.x, r.x, r.y, 1.1).is_none());
    assert_eq!(analyze(&lay).reflections.len(), bare.len());
    // Stood 20 cm off the wall, the panel is in the way of the sound going to the bounce: the
    // reflection is still listed, now as treated.
    panel.air_gap = Some(0.20);
    lay.objects[0] = panel;
    assert!(mounting(room, &panel).gap > 0.19);
    let spaced = analyze(&lay).reflections;
    assert_eq!(spaced.len(), bare.len());
    let q = same(&spaced).expect("the reflection is still listed");
    assert!(q.treated && q.level_db < r.level_db);
    // It names the panel that takes it, off its face or not, so that a click can remove it.
    assert_eq!(q.panel.or(q.through), Some(0));
    assert!(q.panel.is_none() || q.through.is_none());
    // Flush, the 10 cm panel is still in the way of the sound to the bounce, which misses its
    // face: the reflection is treated, on the wall, and the panel is the one that takes it.
    lay.objects[0].air_gap = None;
    let q = same(&analyze(&lay).reflections).expect("the reflection is still listed");
    assert!(q.treated && q.panel.is_none() && q.through == Some(0), "{q:?}");
    assert!((q.x, q.y) == (q.wall_x, q.wall_y));
    let coord = if r.wall == Wall::Left { 0.0 } else { room.width };
    let treating = |objects: &[RoomObject]| {
        crate::treatment::wall_panel_treating(room, objects, q.panel, q.wall, coord, q.wall_x, q.wall_y, q.z)
            .or_else(|| crate::treatment::wall_panel_through(room, objects, q.through, q.wall, coord))
    };
    assert_eq!(treating(&lay.objects), Some(0));
    // Not once the panel is disabled, off its wall or on another wall, or gone.
    assert_eq!(treating(&[RoomObject { disabled: true, ..panel }]), None);
    assert_eq!(treating(&[RoomObject { x: 2.0, air_gap: None, ..panel }]), None);
    assert_eq!(treating(&[RoomObject::new(ObjectKind::Cabinet, 2.0, 3.0)]), None);
    assert_eq!(treating(&[]), None);
    // Furniture in the way still removes the reflection.
    let mut sofa = RoomObject::sized(ObjectKind::Cabinet, x.min(room.width - 0.5), r.y - 0.05 - 0.60, 0.50, 0.60);
    sofa.h = 2.0;
    lay.objects[0] = sofa;
    assert!(same(&analyze(&lay).reflections).is_none());
}

#[test]
fn values_worked_out_from_a_mounting_at_hand_are_those_worked_out_from_the_object() {
    use crate::acoustics::treatment_absorption_on;
    use crate::object_group::{shown_height, shown_height_mounted};
    let attic = RoomDims::slanted(4.5, 6.0, 1.5, 2.6, crate::room::SlopeWall::Left);
    let types = [report_type(1)];
    let hung = RoomObject { air_gap: Some(0.05), ..RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true) };
    let pieces = [
        left_wall_panel(None),
        left_wall_panel(Some(0.10)),
        RoomObject { panel_type: Some(1), bottom: Some(0.2), h: 1.0, ..left_wall_panel(Some(0.30)) },
        free_panel(Some(0.10)),
        hung,
        hung.with_thickness(Some(0.025)),
        RoomObject::new(ObjectKind::Soffit, 0.21, 0.21),
    ];
    for room in [room(), attic] {
        for o in pieces {
            let m = mounting(room, &o);
            for floor in [FloorCovering::Hard, FloorCovering::CarpetOnUnderlay] {
                assert_eq!(
                    treatment_absorption_on(room, &o, &types, floor, &m),
                    object_absorption_on(room, &o, &types, floor),
                    "{o:?}"
                );
            }
            assert_eq!(shown_height_mounted(room, &o, Some(&m)), shown_height(room, &o), "{o:?}");
            assert_eq!(shown_height_mounted(room, &o, None), shown_height(room, &o), "{o:?}");
            // The bass curve behind the gap in effect: the flush curve read at a higher
            // frequency, as it is written in the module's description, at every frequency.
            let scale = scale_of(&o, m.gap);
            for f in [20.0, 31.5, 50.0, 80.0, 125.0, 200.0, 250.0] {
                let direct = if scale >= 1.0 {
                    lf_alpha_typed(&o, &types, f)
                } else {
                    lf_alpha_typed(&o, &types, f / scale).min(PANEL_TYPE_ALPHA_LIMIT)
                };
                assert_eq!(lf_alpha_gap(&o, &types, m.gap, f), direct, "{o:?} at {f} Hz");
                assert_eq!(lf_alpha_scaled(&o, panel_type_of(&types, &o), scale, f), direct, "{o:?} at {f} Hz");
            }
        }
    }
    // Furniture has no mounting to work from.
    let sofa = RoomObject::new(ObjectKind::Sofa, 2.25, 4.6);
    assert_eq!(treatment_absorption_on(room(), &sofa, &[], FloorCovering::Hard, &mounting(room(), &sofa)), None);
    assert!(object_absorption_on(room(), &sofa, &[], FloorCovering::Hard).is_some());

    // The ceiling panel over a point, from the faces worked out once or from the objects.
    let objects = [left_wall_panel(None), hung, RoomObject { disabled: true, ..hung }, RoomObject { x: 3.0, ..hung }];
    let faces = crate::treatment::ceiling_panel_faces(room(), &objects);
    assert_eq!(faces.iter().map(|f| f.0).collect::<Vec<_>>(), [1, 3]);
    for (x, y) in [(2.25, 3.0), (1.94, 3.0), (1.92, 3.0), (3.3, 3.0), (3.61, 3.61), (0.5, 0.5)] {
        let over = objects.iter().position(|o| {
            let c = o.clamped(room());
            let inside = x >= c.x - 0.02 && x <= c.x + c.w + 0.02 && y >= c.y - 0.02 && y <= c.y + c.d + 0.02;
            !o.disabled && o.is_ceiling_panel() && inside
        });
        assert_eq!(crate::treatment::ceiling_face_over(&faces, x, y), over, "{x} {y}");
        assert_eq!(crate::treatment::covers_ceiling_reflection(room(), &objects, x, y), over, "{x} {y}");
    }
}

/// A 10 cm panel 60 cm wide on `wall` of `room`, its back `off` from the wall and its low end
/// `along` along it, with the air gap `gap`.
fn panel_on(room: RoomDims, wall: Wall, off: f64, along: f64, gap: f64) -> RoomObject {
    let (t, len) = (0.10, 0.60);
    let o = match wall {
        Wall::Left => RoomObject::sized(ObjectKind::Panel10, off, along, t, len),
        Wall::Right => RoomObject::sized(ObjectKind::Panel10, room.width - t - off, along, t, len),
        Wall::Front => RoomObject::sized(ObjectKind::Panel10, along, off, len, t),
        Wall::Back => RoomObject::sized(ObjectKind::Panel10, along, room.length - t - off, len, t),
    };
    RoomObject { air_gap: Some(gap), ..o }
}

/// Where the panel `o` stands on the plan: the corner of its footprint moved by its air gap.
fn stands_at(room: RoomDims, o: &RoomObject) -> (f64, f64) {
    let m = mounting(room, o);
    (o.x + m.panel.0[0] - m.flush.0[0], o.y + m.panel.0[1] - m.flush.0[1])
}

/// The panel `o` after a drag that asks for it to stand with its corner where the panel `to`
/// has its footprint.
fn dragged_to(room: RoomDims, o: &RoomObject, to: &RoomObject) -> RoomObject {
    let (x, y) = footprint_for_panel_at(room, o, to.x, to.y);
    RoomObject { x, y, ..*o }.clamped(room)
}

#[test]
fn a_dragged_panel_with_an_air_gap_stands_where_it_is_held_on_and_off_its_wall() {
    const IN: f64 = 0.0254;
    let metric = (room(), 0.10, 0.001);
    // A room of 15 by 20 by 8 feet, a gap of 3 inches, moved a sixteenth of an inch at a time.
    let imperial = (RoomDims::new(15.0 * 12.0 * IN, 20.0 * 12.0 * IN, 8.0 * 12.0 * IN), 3.0 * IN, IN / 16.0);
    for (room, gap, step) in [metric, imperial] {
        for wall in [Wall::Left, Wall::Right, Wall::Front, Wall::Back] {
            let across = |o: &RoomObject| match wall {
                Wall::Left => o.x,
                Wall::Right => room.width - o.x - o.w,
                Wall::Front => o.y,
                Wall::Back => room.length - o.y - o.d,
            };
            // How far the back of the panel as it stands is from the wall.
            let stands_off = |o: &RoomObject| {
                let (x, y) = stands_at(room, o);
                across(&RoomObject { x, y, ..*o })
            };
            let label = |off: f64| format!("{wall:?}, gap {gap}, {off} from the wall");
            let mounted = panel_on(room, wall, 0.0, 2.0, gap);
            assert_eq!(mounting(room, &mounted).backing, Some(wall));
            assert!(near(stands_off(&mounted), gap), "{}", label(0.0));

            // Along the wall: the footprint stays flush on the wall and goes along with the
            // pointer, and the panel stays the gap off the wall.
            for along in [0.5, 1.25, 2.0, 3.1] {
                let o = dragged_to(room, &mounted, &panel_on(room, wall, gap, along, gap));
                assert_eq!(mounting(room, &o).backing, Some(wall), "{}", label(gap));
                assert!(across(&o).abs() < 1e-9 && near(stands_off(&o), gap), "{}", label(gap));
                let want = panel_on(room, wall, 0.0, along, gap);
                assert!(near(o.x, want.x) && near(o.y, want.y), "{o:?}");
            }

            // Off the wall and back on, a step at a time: beyond the gap the panel stands where
            // it is asked for; nearer than the gap it stays the gap off the wall, mounted flush.
            // From step to step it never moves further than the pointer did.
            let steps = (0.60 / step) as usize;
            let out = (0..=steps).map(|i| i as f64 * step);
            let back = (0..=steps).rev().map(|i| i as f64 * step);
            let mut o = mounted;
            let mut last = stands_off(&o);
            let mut was_free = false;
            for off in out.chain(back) {
                o = dragged_to(room, &o, &panel_on(room, wall, off, 2.0, gap));
                let now = stands_off(&o);
                assert!(near(now, off.max(gap)), "{}: stands {now}", label(off));
                assert!((now - last).abs() <= step + 1e-9, "{}: moved from {last} to {now}", label(off));
                last = now;
                let m = mounting(room, &o);
                if off <= gap + 1e-9 {
                    assert!(m.backing == Some(wall) && near(m.gap, gap), "{}", label(off));
                    assert!(across(&o).abs() < 1e-9, "{}: footprint {}", label(off), across(&o));
                } else if off > gap + 0.035 + 1e-9 {
                    assert!(m.backing.is_none() && near(across(&o), off), "{}", label(off));
                    was_free = true;
                } else if off < gap + 0.035 - 1e-9 {
                    // Up to 3.5 cm further out it is still on the wall, its footprint that much
                    // off it.
                    assert!(m.backing == Some(wall) && near(across(&o), off - gap), "{}", label(off));
                }
                // Along the wall it has not moved.
                let want = panel_on(room, wall, 0.0, 2.0, gap);
                assert!(near(if matches!(wall, Wall::Left | Wall::Right) { o.y - want.y } else { o.x - want.x }, 0.0));
            }
            assert!(was_free && mounting(room, &o).backing == Some(wall) && across(&o).abs() < 1e-9);
        }
    }
}

#[test]
fn only_a_wall_panel_with_an_air_gap_is_stored_away_from_where_it_stands() {
    let room = room();
    // No gap, a gap of nothing, end-on to the wall, under the ceiling, furniture: as asked for.
    let end_on = RoomObject { air_gap: Some(0.10), ..RoomObject::sized(ObjectKind::Panel10, 0.05, 2.0, 0.60, 0.10) };
    let hung = RoomObject { air_gap: Some(0.10), ..RoomObject::ceiling_panel(ObjectKind::Panel10, 0.4, 2.0, true) };
    let sofa = RoomObject::new(ObjectKind::Sofa, 1.0, 2.0);
    for o in [left_wall_panel(None), left_wall_panel(Some(0.0)), left_wall_panel(Some(f64::NAN)), end_on, hung, sofa] {
        for (x, y) in [(0.0, 2.0), (0.02, 2.0), (0.05, 1.0), (0.12, 3.0), (2.0, 2.0)] {
            assert_eq!(footprint_for_panel_at(room, &o, x, y), (x, y), "{o:?}");
        }
    }
    // A place that is not a number is passed on as it is.
    let (x, y) = footprint_for_panel_at(room, &left_wall_panel(Some(0.10)), f64::NAN, 2.0);
    assert!(x.is_nan() && y == 2.0);
    // In a corner a panel is on the wall its broad face is along, not the one its end touches.
    let o = left_wall_panel(Some(0.10));
    let (x, y) = footprint_for_panel_at(room, &o, 0.10, 0.0);
    assert!(near(x, 0.0) && near(y, 0.0), "{x} {y}");
    // Where the room has no space for the whole gap, the panel stands as far out as it can, and
    // is on the wall it is asked for nearest to where it then stands.
    let narrow = RoomDims::new(0.38, 6.0, 2.6);
    let wide_gap = left_wall_panel(Some(0.30));
    let limit = air_gap_limit(narrow, &wide_gap);
    assert!(limit > 0.25 && limit < 0.29, "{limit}");
    for x in [0.20, 0.25, limit] {
        let (fx, fy) = footprint_for_panel_at(narrow, &wide_gap, x, 2.0);
        assert!(near(fx, 0.0) && near(fy, 2.0), "{x}: {fx} {fy}");
    }
}

#[test]
fn wall_panel_through_rejects_panel_on_parallel_wall_segment_with_different_coord() {
    let room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(crate::room::Footprint::LShape {
        corner: crate::room::CutoutCorner::BackRight,
        cut_width: 2.0,
        cut_length: 2.5,
    });
    // Panel mounted on the inner cutout's Right wall at x = 3.0, not the outer Right wall at x = 5.0.
    let inner = RoomObject::sized(ObjectKind::Panel10, 2.9, 4.0, 0.10, 0.60);
    assert_eq!(backing_wall_coord(room, &inner), Some((Wall::Right, 3.0)));
    assert_eq!(crate::treatment::wall_panel_through(room, &[inner], Some(0), Wall::Right, 3.0), Some(0));
    assert_eq!(crate::treatment::wall_panel_through(room, &[inner], Some(0), Wall::Right, 5.0), None);
}
