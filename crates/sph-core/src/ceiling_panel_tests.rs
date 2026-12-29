use super::*;
use crate::acoustics::{object_absorption_on, obstacle_box, Scene, CEILING, WALLS};
use crate::channels::Role;
use crate::floor_covering::FloorCovering;
use crate::mounting::{
    air_gap_limit, backing_wall, lf_alpha_gap, material_gap, mounting, occupied, CEILING_PANEL_MIN_UNDERSIDE_M,
};
use crate::planner::{
    analyze, blocked_by_objects, LayoutPreset, Liveliness, MapKind, MapMask, Mount, Wall, AIR_GAP_MAX_M,
    CEILING_PANEL_SIZE_M,
};
use crate::room::{CutoutCorner, Footprint, ModalModel, Point3, RoomDims, SlopeWall};
use crate::treatment::{
    apply_modal_damping_typed, covers_wall_reflection, lf_alpha, material_of, placement_zone, treatment_box,
    TreatmentZone, PANEL_10_MAT,
};
use std::f64::consts::PI;

fn room() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// A 10 cm ceiling panel, 0.6 m × 1.2 m, above the middle of the room, `gap` above it.
fn ceiling_panel(gap: Option<f64>) -> RoomObject {
    RoomObject { air_gap: gap, ..RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true) }
}

/// A bare stereo room with `objects`, the Left speaker and the seat at set points.
fn layout_with(objects: Vec<RoomObject>) -> Layout {
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    lay.rt60_s = Liveliness::Bare.rt60_s();
    lay.speakers[0].pos = Point3::new(1.25, 1.0, 1.0);
    lay.speakers[1].pos = Point3::new(3.25, 1.0, 1.0);
    lay.seat = Point3::new(2.25, 4.0, 1.2);
    lay.objects = objects;
    lay
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn near_box(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> bool {
    (0..3).all(|i| near(a.0[i], b.0[i]) && near(a.1[i], b.1[i]))
}

#[test]
fn a_layout_saved_before_ceiling_panels_loads_and_saves_unchanged() {
    // An object as it was saved before has no key for the mount (the text of one is read and
    // written back in the mounting tests): it is a panel on a wall.
    let o = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60);
    assert!(o.is_wall_panel() && !o.is_ceiling_panel());

    // A whole layout without one: no key anywhere, and making it safe adds none.
    let mut lay = layout_with(vec![o, RoomObject::new(ObjectKind::Soffit, 0.21, 0.21)]);
    let sofa = lay.new_object(ObjectKind::Sofa);
    lay.objects.push(sofa);
    let lay: Layout = serde_json::from_str(&serde_json::to_string(&lay).unwrap()).unwrap();
    let old = serde_json::to_string(&lay).unwrap();
    assert!(!old.contains("mount"), "{old}");
    let mut loaded: Layout = serde_json::from_str(&old).unwrap();
    assert_eq!(loaded, lay);
    loaded.clamp_into_room();
    assert_eq!(serde_json::to_string(&loaded).unwrap(), old);

    // A ceiling panel is saved as one and comes back.
    let hung = ceiling_panel(Some(0.1));
    let json = serde_json::to_string(&hung).unwrap();
    assert!(json.contains("\"mount\":\"Ceiling\""), "{json}");
    assert_eq!(serde_json::from_str::<RoomObject>(&json).unwrap(), hung);
}

#[test]
fn only_a_panel_can_be_under_the_ceiling() {
    let room = room();
    // On any other kind the mount is dropped when the object is made safe.
    for kind in [ObjectKind::Sofa, ObjectKind::Soffit, ObjectKind::Rug, ObjectKind::Window, ObjectKind::Door] {
        let o = RoomObject { mount: Mount::Ceiling, ..RoomObject::new(kind, 2.0, 3.0) };
        assert!(!o.is_ceiling_panel(), "{kind:?}");
        assert_eq!(o.blocks_speakers(), RoomObject::new(kind, 2.0, 3.0).blocks_speakers(), "{kind:?}");
        let safe = o.clamped(room);
        assert_eq!(safe.mount, Mount::Wall, "{kind:?}");
        assert!(!serde_json::to_string(&safe).unwrap().contains("mount"), "{kind:?}");
    }
    // On a panel it stays, and the values it has no use for are cleared.
    for kind in [ObjectKind::Panel5, ObjectKind::Panel10, ObjectKind::Panel15] {
        let o = RoomObject { h: 0.8, bottom: Some(0.4), ..RoomObject::ceiling_panel(kind, 2.0, 3.0, true) };
        let safe = o.clamped(room);
        assert!(safe.is_ceiling_panel() && !safe.is_wall_panel());
        assert_eq!((safe.h, safe.bottom), (0.0, None));
        assert_eq!((safe.w, safe.d), CEILING_PANEL_SIZE_M);
    }
}

#[test]
fn thickness_goes_by_the_kind_not_the_footprint() {
    let cases = [(ObjectKind::Panel5, 0.05, 0), (ObjectKind::Panel10, 0.10, 1), (ObjectKind::Panel15, 0.15, 2)];
    for (kind, thick, preset) in cases {
        let mut p = RoomObject::ceiling_panel(kind, 2.0, 3.0, true);
        assert_eq!(p.panel_thickness_m(), thick);
        assert_eq!(p.panel_thickness_preset(), Some(preset));
        // Resizing the face changes neither the thickness nor the kind.
        for (w, d) in [(0.08, 1.2), (1.8, 0.04), (2.4, 2.4)] {
            assert_eq!(p.kind_for_footprint(w, d), kind);
            (p.w, p.d) = (w, d);
            assert_eq!(p.panel_thickness_m(), thick);
            assert_eq!(p.clamped(room()).kind, kind);
        }
    }
    let p = ceiling_panel(None);
    assert_eq!(p.short_label_in(false), "10 cm");
    assert_eq!(p.display_name_in(false), "10 cm ceiling panel");
    assert_eq!(p.display_name_in(true), "4″ ceiling panel");
    // A wall panel still goes by its thinner side.
    let wall = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60);
    assert_eq!(wall.kind_for_footprint(0.05, 0.60), ObjectKind::Panel5);
    assert_eq!(RoomObject::new(ObjectKind::Sofa, 2.0, 3.0).kind_for_footprint(0.05, 0.6), ObjectKind::Sofa);
}

#[test]
fn it_hangs_flat_under_the_ceiling() {
    let room = room();
    // Flush: its top on the ceiling, its underside its thickness below.
    let m = mounting(room, &ceiling_panel(None));
    assert!(m.ceiling && m.backing.is_none() && m.gap == 0.0);
    assert!(near_box(m.flush, ([1.95, 2.4, 2.5], [2.55, 3.6, 2.6])), "{m:?}");
    assert_eq!((m.panel, m.solid), (m.flush, m.flush));
    assert_eq!(treatment_box(room, &ceiling_panel(None)), m.flush);
    assert_eq!(backing_wall(room, &ceiling_panel(None)), None);
    assert_eq!(placement_zone(room, &ceiling_panel(None)), TreatmentZone::Ceiling);

    // With a gap: lowered by it, and nothing passes between it and the ceiling.
    let m = mounting(room, &ceiling_panel(Some(0.2)));
    assert!(near(m.gap, 0.2));
    assert!(near_box(m.flush, ([1.95, 2.4, 2.5], [2.55, 3.6, 2.6])), "{m:?}");
    assert!(near_box(m.panel, ([1.95, 2.4, 2.3], [2.55, 3.6, 2.4])), "{m:?}");
    assert_eq!(m.solid, (m.panel.0, m.flush.1));
    assert_eq!(obstacle_box(room, &ceiling_panel(Some(0.2))), Some(m.solid));

    // The other thicknesses.
    for (kind, t) in [(ObjectKind::Panel5, 0.05), (ObjectKind::Panel15, 0.15)] {
        let m = mounting(room, &RoomObject { kind, ..ceiling_panel(None) });
        assert!(near(m.panel.0[2], 2.6 - t) && near(m.panel.1[2], 2.6));
    }
}

#[test]
fn under_a_sloped_ceiling_it_hangs_level_from_the_lowest_point() {
    // 2.2 m at the front wall rising to 3.0 m at the back wall.
    let attic = RoomDims::slanted(4.5, 6.0, 2.2, 3.0, SlopeWall::Back);
    let low = 2.2 + 0.8 * 2.4 / 6.0;
    assert!(near(attic.min_ceiling_over_rect(1.95, 2.4, 2.55, 3.6), low));
    let m = mounting(attic, &ceiling_panel(None));
    assert!(near(m.panel.1[2], low) && near(m.panel.0[2], low - 0.10), "{m:?}");
    let m = mounting(attic, &ceiling_panel(Some(0.2)));
    assert!(near(m.gap, 0.2) && near(m.panel.1[2], low - 0.2) && near(m.panel.0[2], low - 0.3), "{m:?}");
    assert!(near(m.solid.1[2], low) && near(m.solid.0[2], low - 0.3));
    // Under a gable it is the eave side of the panel that decides.
    let gable = RoomDims::gable(4.5, 6.0, 2.0, 3.2, crate::room::RidgeAxis::FrontToBack);
    let side = RoomObject::ceiling_panel(ObjectKind::Panel10, 1.0, 3.0, true);
    let m = mounting(gable, &side);
    assert!(near(m.panel.1[2], gable.ceiling_height_at(0.7, 3.0)), "{m:?}");
}

#[test]
fn the_gap_keeps_the_underside_above_head_height() {
    assert_eq!(CEILING_PANEL_MIN_UNDERSIDE_M, 1.9);
    // Plenty of height: the whole range.
    assert!(near(mounting(room(), &ceiling_panel(Some(0.5))).gap, AIR_GAP_MAX_M));
    assert!(near(air_gap_limit(room(), &ceiling_panel(None)), AIR_GAP_MAX_M));
    // A 2.2 m ceiling: the 10 cm panel is 2.1 m up when flush, so 20 cm is the most.
    let low = RoomDims::new(4.5, 6.0, 2.2);
    let m = mounting(low, &ceiling_panel(Some(0.30)));
    assert!(near(m.gap, 0.2) && near(m.panel.0[2], 1.9), "{m:?}");
    assert!(near(air_gap_limit(low, &ceiling_panel(None)), 0.2));
    assert!(near(mounting(low, &ceiling_panel(Some(0.05))).gap, 0.05));
    // A ceiling too low for any gap: flush.
    let lower = RoomDims::new(4.5, 6.0, 1.95);
    let m = mounting(lower, &ceiling_panel(Some(0.30)));
    assert_eq!(m.gap, 0.0);
    assert_eq!(m.panel, m.flush);
    assert!(near(m.panel.0[2], 1.85));
    assert_eq!(air_gap_limit(lower, &ceiling_panel(None)), 0.0);
    // Nothing, or not a number: flush.
    for none in [0.0, -0.1, f64::NAN, f64::INFINITY] {
        assert_eq!(mounting(room(), &ceiling_panel(Some(none))).gap, 0.0, "{none}");
    }
}

#[test]
fn it_absorbs_with_its_underside_and_edges_and_covers_ceiling() {
    let room = room();
    let (face, edges) = (0.6 * 1.2, 2.0 * (0.6 + 1.2) * 0.10);
    for gap in [None, Some(0.2)] {
        let p = ceiling_panel(gap);
        let mat = material_gap(&p, &[], gap.unwrap_or(0.0)).unwrap();
        let got = object_absorption_on(room, &p, &[], FloorCovering::Hard).unwrap();
        for (b, &g) in got.iter().enumerate() {
            let want = (face + edges) * mat.alpha[b] - face * CEILING.alpha[b];
            assert!(near(g, want), "band {b}: {g} vs {want}");
        }
    }

    // In the absorption list: that much less ceiling, the walls and floor as they were.
    let bare = Scene::new(&layout_with(vec![])).absorption();
    let with = Scene::new(&layout_with(vec![ceiling_panel(None)])).absorption();
    let row = |list: &(Vec<(String, [f64; 6])>, f64), name: &str| {
        list.0.iter().find(|(n, _)| n == name).map(|(_, a)| *a).unwrap_or([0.0; 6])
    };
    for b in 0..6 {
        assert!(near(row(&bare, CEILING.name)[b] - row(&with, CEILING.name)[b], face * CEILING.alpha[b]));
        assert!(near(row(&with, PANEL_10_MAT.name)[b], (face + edges) * PANEL_10_MAT.alpha[b]));
        assert_eq!(row(&with, WALLS.name)[b], row(&bare, WALLS.name)[b]);
        assert_eq!(row(&with, "Floor")[b], row(&bare, "Floor")[b]);
    }
    assert_eq!(row(&bare, PANEL_10_MAT.name), [0.0; 6]);
    assert!(near(with.1 - bare.1, edges), "surface {} vs {}", with.1, bare.1);

    // Hung lower, the same areas at the values the gap gives.
    let hung = Scene::new(&layout_with(vec![ceiling_panel(Some(0.2))])).absorption();
    let mat = material_gap(&ceiling_panel(None), &[], 0.2).unwrap();
    for (b, alpha) in mat.alpha.iter().enumerate() {
        assert!(near(row(&hung, PANEL_10_MAT.name)[b], (face + edges) * alpha));
        assert!(near(row(&hung, CEILING.name)[b], row(&with, CEILING.name)[b]));
    }
    assert!(mat.alpha[0] > PANEL_10_MAT.alpha[0]);

    // In a corner the two edge faces against the walls cover wall instead of absorbing.
    let corner = RoomObject { x: 0.0, y: 0.0, ..ceiling_panel(None) };
    let against = (0.6 + 1.2) * 0.10;
    let cornered = Scene::new(&layout_with(vec![corner])).absorption();
    let got = object_absorption_on(room, &corner, &[], FloorCovering::Hard).unwrap();
    for (b, &g) in got.iter().enumerate() {
        assert!(near(row(&bare, WALLS.name)[b] - row(&cornered, WALLS.name)[b], against * WALLS.alpha[b]));
        assert!(near(row(&cornered, CEILING.name)[b], row(&with, CEILING.name)[b]));
        assert!(near(row(&cornered, PANEL_10_MAT.name)[b], (face + edges - against) * PANEL_10_MAT.alpha[b]));
        let want =
            (face + edges - against) * PANEL_10_MAT.alpha[b] - face * CEILING.alpha[b] - against * WALLS.alpha[b];
        assert!(near(g, want), "band {b}: {g} vs {want}");
    }
}

#[test]
fn under_a_slope_it_covers_the_sloped_ceiling_over_its_face() {
    // 2.2 m at the front wall rising to 3.0 m at the back wall: the ceiling over the face is
    // larger than the face by the slope.
    let attic = RoomDims::slanted(4.5, 6.0, 2.2, 3.0, SlopeWall::Back);
    let face = 0.6 * 1.2;
    let sloped = face * (1.0 + (0.8_f64 / 6.0).powi(2)).sqrt();
    assert!(near(attic.ceiling_area_over_rect(1.95, 2.4, 2.55, 3.6), sloped));
    assert!(near(room().ceiling_area_over_rect(1.95, 2.4, 2.55, 3.6), face));
    let with = |objects: Vec<RoomObject>| {
        let lay = Layout { room: attic, ..layout_with(objects) };
        let list = Scene::new(&lay).absorption().0;
        list.iter().find(|(n, _)| n == CEILING.name).unwrap().1
    };
    let (bare, covered) = (with(vec![]), with(vec![ceiling_panel(None)]));
    for b in 0..6 {
        assert!(near(bare[b] - covered[b], sloped * CEILING.alpha[b]), "band {b}");
    }
}

#[test]
fn it_absorbs_as_the_wall_panel_of_its_kind() {
    let types = [crate::panel_type::report_type(1)];
    for (kind, thick) in [(ObjectKind::Panel5, 0.05), (ObjectKind::Panel10, 0.10), (ObjectKind::Panel15, 0.15)] {
        for panel_type in [None, Some(1)] {
            // The wall panel of the same kind at its nominal thickness.
            let wall = RoomObject { panel_type, ..RoomObject::sized(kind, 0.0, 2.0, thick, 0.60) };
            let ceil = RoomObject { kind, panel_type, ..ceiling_panel(None) };
            assert_eq!(material_of(&ceil, &types), material_of(&wall, &types));
            for gap in [0.0, 0.1, 0.3] {
                assert_eq!(material_gap(&ceil, &types, gap), material_gap(&wall, &types, gap));
                for f in [40.0, 63.0, 100.0, 160.0, 250.0] {
                    assert_eq!(lf_alpha_gap(&ceil, &types, gap, f), lf_alpha_gap(&wall, &types, gap, f));
                }
            }
            // The gap rule with the nominal thickness: s = t / (t + g/2).
            if panel_type.is_none() {
                let s = thick / (thick + 0.05);
                assert!(near(lf_alpha_gap(&ceil, &[], 0.10, 80.0), lf_alpha(&ceil, 80.0 / s)));
            }
        }
    }
    // A panel type can be given to a ceiling panel.
    let mut lay = layout_with(vec![ceiling_panel(None)]);
    lay.panel_types = types.to_vec();
    assert!(lay.set_object_panel_type(0, Some(1)));
    lay.clamp_into_room();
    assert_eq!(lay.objects[0].panel_type, Some(1));
    assert!(lay.objects[0].is_ceiling_panel());
}

#[test]
fn it_damps_the_modes_with_its_underside_where_it_hangs() {
    let room = room();
    let p = ceiling_panel(Some(0.2));
    let damped = |objects: &[RoomObject]| {
        let mut m = ModalModel::new(room, 300.0, 0.7, crate::SPEED_OF_SOUND);
        apply_modal_damping_typed(&mut m, objects, &[]);
        m.modes.iter().map(|m| m.delta).collect::<Vec<f64>>()
    };
    let (bare, with) = (damped(&[]), damped(&[p]));
    let m = mounting(room, &p);
    // Each mode's added damping: the area of the underside, the shifted curve, and the mode's
    // shape integrated with tensor-product midpoint quadrature on the backing ceiling boundary (`m.flush`).
    let model = ModalModel::new(room, 300.0, 0.7, crate::SPEED_OF_SOUND);
    let area = 0.6 * 1.2;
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
                points.push(Point3::new(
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
    for q in points {
        model.shapes_into(&room.clamp(q, 0.01), &mut shapes);
        psi2.iter_mut().zip(&shapes).for_each(|(acc, v)| *acc += wt * v * v);
    }
    let coeff = model.c / (16.0 * room.volume());
    let mut checked = 0;
    for (i, mode) in model.modes.iter().enumerate() {
        let f = mode.omega / (2.0 * PI);
        let added = with[i] - bare[i];
        if mode.omega <= 1e-6 || added < 1e-9 {
            continue;
        }
        let want = coeff * area * lf_alpha_gap(&p, &[], 0.2, f) * (psi2[i] / mode.lambda).min(8.0);
        assert!((added - want).abs() < 1e-9 * want.max(1.0), "{f:.1} Hz: {added} vs {want}");
        checked += 1;
    }
    assert!(checked > 20, "{checked}");
    // A disabled one does nothing.
    assert_eq!(damped(&[RoomObject { disabled: true, ..p }]), bare);
}

#[test]
fn the_ceiling_reflection_point_is_where_the_mirror_image_says() {
    let lay = layout_with(vec![]);
    let a = analyze(&lay);
    // One for each main speaker under a flat ceiling.
    assert_eq!(a.ceiling_reflections.len(), 2);
    let r = a.ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    // Ceiling H = 2.6, speaker at zs = 1.0, ears at ze = 1.2: the point is the fraction
    // (H − zs) / ((H − zs) + (H − ze)) = 1.6 / 3.0 of the way from the speaker to the seat.
    let t = 1.6 / 3.0;
    assert!(near(r.x, 1.25 + t * 1.0) && near(r.y, 1.0 + t * 3.0) && near(r.z, 2.6), "{r:?}");
    let d = 1.0_f64.hypot(3.0);
    assert!(near((r.x - 1.25).hypot(r.y - 1.0), d * t));
    // Path: the horizontal distance and the two heights below the ceiling added up.
    let extra = d.hypot(3.0) - d.hypot(0.2);
    assert!(near(r.extra_m, extra) && near(r.delay_ms, extra / crate::SPEED_OF_SOUND * 1000.0), "{r:?}");
    assert!(!r.treated);
    // The other speaker's is its mirror image about the centre line.
    let other = a.ceiling_reflections.iter().find(|r| r.speaker == 1).unwrap();
    assert!(near(other.x, 4.5 - r.x) && near(other.y, r.y));

    // A subwoofer has none.
    let sub = Layout::preset(room(), LayoutPreset::StereoSub);
    let subs = analyze(&sub);
    assert_eq!(subs.ceiling_reflections.len(), 2);
    assert!(subs.ceiling_reflections.iter().all(|r| !sub.speakers[r.speaker].role.is_sub()));

    // Under a slanted ceiling the point is on the slope, and the two legs are mirror images.
    let mut attic = layout_with(vec![]);
    attic.room = RoomDims::slanted(4.5, 6.0, 2.2, 3.0, SlopeWall::Back);
    let a = analyze(&attic);
    let r = a.ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    assert!(near(r.z, attic.room.ceiling_height_at(r.x, r.y)), "{r:?}");
    let (s, e, p) = (attic.speakers[0].pos, attic.seat, Point3::new(r.x, r.y, r.z));
    assert!(near(s.dist(&p) + p.dist(&e) - s.dist(&e), r.extra_m), "{r:?}");
}

#[test]
fn a_ceiling_panel_over_the_point_treats_it() {
    let bare = analyze(&layout_with(vec![]));
    let r = *bare.ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    let over = RoomObject::ceiling_panel(ObjectKind::Panel10, r.x, r.y, true);
    let lay = layout_with(vec![over]);
    let a = analyze(&lay);
    assert!(a.ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap().treated);
    assert!(!a.ceiling_reflections.iter().find(|r| r.speaker == 1).unwrap().treated);
    assert_eq!(lay.ceiling_panel_over(r.x, r.y), Some(0));
    // Not a disabled one, one somewhere else, or a wall panel standing under the point.
    let elsewhere = RoomObject::ceiling_panel(ObjectKind::Panel10, r.x, r.y + 1.5, true);
    let standing = RoomObject { mount: Mount::Wall, ..over };
    for o in [RoomObject { disabled: true, ..over }, elsewhere, standing] {
        let lay = layout_with(vec![o]);
        assert!(analyze(&lay).ceiling_reflections.iter().all(|r| !r.treated), "{o:?}");
        assert_eq!(lay.ceiling_panel_over(r.x, r.y), None);
    }
    // The wall reflections do not count a ceiling panel that reaches a wall as covering them.
    let at_wall = RoomObject { x: 0.0, ..over };
    assert_eq!(covers_wall_reflection(room(), &[at_wall], Wall::Left, 0.0, 0.0, at_wall.y + 0.3, 2.55), None);
    assert_eq!(analyze(&layout_with(vec![at_wall])).reflections, bare.reflections);
}

#[test]
fn toggling_a_marker_adds_and_removes_a_panel() {
    let mut lay = layout_with(vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.2)]);
    let r = *analyze(&lay).ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    assert_eq!(lay.toggle_ceiling_panel(&r), CeilingToggle::Added(1));
    let p = lay.objects[1];
    // A 10 cm panel centred on the point, its long side along the room's length, as the line
    // from this speaker to the seat runs mostly that way.
    assert!(p.is_ceiling_panel() && p.kind == ObjectKind::Panel10 && p.air_gap.is_none());
    assert_eq!((p.w, p.d), (0.60, 1.20));
    let (cx, cy) = p.centre();
    assert!(near(cx, r.x) && near(cy, r.y));
    assert_eq!(p, lay.ceiling_panel_for(&r));
    let after = analyze(&lay);
    assert!(after.ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap().treated);
    // Again: the panel goes, the rest stays.
    assert_eq!(lay.toggle_ceiling_panel(&r), CeilingToggle::Removed(1));
    assert_eq!(lay.objects, vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.2)]);
    assert!(analyze(&lay).ceiling_reflections.iter().all(|r| !r.treated));

    // A line running mostly across the room turns the panel, and a point by a wall keeps the
    // panel inside the room.
    lay.speakers[0].pos = Point3::new(0.4, 3.6, 1.0);
    let r = *analyze(&lay).ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    let p = lay.ceiling_panel_for(&r);
    assert_eq!((p.w, p.d), (1.20, 0.60));
    let by_wall = CeilingReflection { x: 0.1, y: 5.9, ..r };
    let p = lay.ceiling_panel_for(&by_wall);
    assert!(near(p.x, 0.0) && near(p.y + p.d, 6.0), "{p:?}");
    assert_eq!(p, p.clamped(lay.room));
}

#[test]
fn a_marker_by_a_cutout_gets_a_panel_that_covers_its_point() {
    // An L-shaped room, cut out at x > 3, y > 4. The point is just beside the cutout: the
    // nearest place inside the room would leave it uncovered.
    let room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 2.0,
        cut_length: 2.0,
    });
    let mut lay = Layout { room, ..layout_with(vec![]) };
    lay.speakers[0].pos = Point3::new(3.05, 1.0, 1.0);
    lay.seat = Point3::new(3.05, 3.5, 1.2);
    let r = CeilingReflection { x: 3.05, y: 3.9, ..analyze(&lay).ceiling_reflections[0] };
    let (x, _, _, _) = room.clamp_rect(2.75, 3.3, 0.6, 1.2);
    assert!(near(x, 2.4), "{x}");
    assert_eq!(lay.toggle_ceiling_panel(&r), CeilingToggle::Added(0));
    let p = lay.objects[0];
    assert!(near(p.x, 2.75) && near(p.y, 2.8) && (p.w, p.d) == (0.60, 1.20), "{p:?}");
    assert_eq!(p, p.clamped(room));
    assert_eq!(lay.ceiling_panel_over(r.x, r.y), Some(0));
    // The next click takes it away again; no second panel.
    assert_eq!(lay.toggle_ceiling_panel(&r), CeilingToggle::Removed(0));
    assert!(lay.objects.is_empty());
}

#[test]
fn a_panel_added_at_a_marker_does_not_lie_over_another_ceiling_panel() {
    let mut lay = layout_with(vec![]);
    let r = *analyze(&lay).ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    assert_eq!(lay.toggle_ceiling_panel(&r), CeilingToggle::Added(0));
    let first = lay.objects[0];
    let apart = |a: &RoomObject, b: &RoomObject| {
        a.x + a.w <= b.x + 1e-9 || b.x + b.w <= a.x + 1e-9 || a.y + a.d <= b.y + 1e-9 || b.y + b.d <= a.y + 1e-9
    };
    // The next point is half a metre to the right: a panel centred on it would lie 10 cm over
    // the first one. It is put beside the first instead, and is still over its point.
    let next = CeilingReflection { x: r.x + 0.5, ..r };
    assert_eq!(lay.ceiling_panel_treating(&next), None);
    assert_eq!(lay.toggle_ceiling_panel(&next), CeilingToggle::Added(1));
    let second = lay.objects[1];
    assert!(apart(&first, &second), "{first:?} {second:?}");
    assert!(near(second.x, first.x + first.w) && near(second.y, first.y), "{second:?}");
    assert_eq!((second.w, second.d), (first.w, first.d));
    assert_eq!(second, second.clamped(lay.room));
    assert_eq!(lay.ceiling_panel_over(next.x, next.y), Some(1));
    // Each click on a marker still takes its own panel away.
    assert_eq!(lay.toggle_ceiling_panel(&next), CeilingToggle::Removed(1));
    assert_eq!(lay.objects, vec![first]);

    // With panels on both sides and less than a panel's width between them there is no free
    // place over the point: the panel is centred on it, as before.
    let other = RoomObject { x: first.x + first.w + 0.3, ..first };
    lay.objects.push(other);
    let between = CeilingReflection { x: first.x + first.w + 0.1, ..r };
    assert_eq!(lay.ceiling_panel_treating(&between), None);
    let p = lay.ceiling_panel_for(&between);
    let (cx, cy) = p.centre();
    assert!(near(cx, between.x) && near(cy, between.y), "{p:?}");

    // A panel that is clear of the others where it is centred stays centred.
    let far = CeilingReflection { x: r.x, y: r.y + 2.0, ..r };
    let (cx, cy) = lay.ceiling_panel_for(&far).centre();
    assert!(near(cx, far.x) && near(cy, far.y));
}

#[test]
fn a_new_ceiling_panel_counts_the_front_speakers_only() {
    // 5.1: the surrounds are beside the seat and would pull the middle of the speakers back.
    let lay = Layout::preset(room(), LayoutPreset::Surround51);
    let front: Vec<_> = lay
        .speakers
        .iter()
        .filter(|sp| matches!(sp.role, Role::Left | Role::Right | Role::Center))
        .map(|sp| sp.pos)
        .collect();
    assert_eq!(front.len(), 3);
    assert!(lay.speakers.iter().any(|sp| sp.role == Role::SurroundLeft));
    let n = front.len() as f64;
    let (fx, fy) = front.iter().fold((0.0, 0.0), |(x, y), p| (x + p.x / n, y + p.y / n));
    let (sx, sy) = lay.ceiling_panel_spot();
    assert!(near(sx, 0.5 * (fx + lay.seat.x)) && near(sy, 0.5 * (fy + lay.seat.y)), "{sx} {sy}");
    let (cx, cy) = lay.new_ceiling_panel().centre();
    assert!(near(cx, sx) && near(cy, sy));
    // With no front speaker the others are what there is.
    let mut rear = lay.clone();
    rear.speakers.retain(|sp| matches!(sp.role, Role::SurroundLeft | Role::SurroundRight));
    let mean_y = 0.5 * (rear.speakers[0].pos.y + rear.speakers[1].pos.y);
    assert!(near(rear.ceiling_panel_spot().1, 0.5 * (mean_y + rear.seat.y)));
}

#[test]
fn a_new_ceiling_panel_goes_between_the_speakers_and_the_seat() {
    let lay = layout_with(vec![]);
    let p = lay.new_ceiling_panel();
    assert!(p.is_ceiling_panel() && p.kind == CEILING_PANEL_KIND);
    // Speakers centred at (2.25, 1.0), seat at (2.25, 4.0).
    let (cx, cy) = p.centre();
    assert!(near(cx, 2.25) && near(cy, 2.5), "{p:?}");
    assert_eq!((p.w, p.d), (0.60, 1.20));
    // Without a main speaker: above the middle of the room.
    let mut empty = lay.clone();
    empty.speakers.clear();
    let (cx, cy) = empty.new_ceiling_panel().centre();
    assert!(near(cx, 2.25) && near(cy, 3.0));
}

#[test]
fn it_takes_up_no_floor() {
    let room = room();
    let lay = layout_with(vec![]);
    // Over the seat and over a speaker.
    let over_seat = RoomObject::ceiling_panel(ObjectKind::Panel10, lay.seat.x, lay.seat.y, true);
    let sp = lay.speakers[0].pos;
    let over_speaker =
        RoomObject { air_gap: Some(0.2), ..RoomObject::ceiling_panel(ObjectKind::Panel15, sp.x, sp.y, true) };
    let hung = layout_with(vec![over_seat, over_speaker]);
    for o in &hung.objects {
        assert!(!o.blocks_speakers() && !o.blocks_seat() && !o.blocks_seat_for(1.2, hung.seat_style));
        assert_eq!(occupied(room, o), *o);
    }
    assert!(!blocked_by_objects(&hung));
    for kind in [MapKind::Seat, MapKind::Speaker { index: 0, mirror: true }] {
        assert!(MapMask::new(&hung, kind).unwrap().objects.is_empty());
    }
    // The same panels standing on the floor there are in the way.
    let stood: Vec<RoomObject> = hung.objects.iter().map(|o| RoomObject { mount: Mount::Wall, ..*o }).collect();
    assert!(blocked_by_objects(&layout_with(stood)));
    // A new piece of furniture or treatment is placed as if the ceiling panels were not there.
    for kind in [ObjectKind::Cabinet, ObjectKind::Soffit, ObjectKind::Panel10] {
        assert_eq!(hung.new_object(kind), lay.new_object(kind), "{kind:?}");
    }
    // Scores and the paths to the seat are those of the room without them: the panels hang
    // above every line from a speaker to the ears.
    let (a, b) = (analyze(&lay), analyze(&hung));
    assert!(b.occluded.is_empty());
    assert_eq!(
        (a.stereo_angle_deg, a.distance_diff_m, &a.floor_reflections),
        (b.stereo_angle_deg, b.distance_diff_m, &b.floor_reflections)
    );
    assert_eq!(a.reflections, b.reflections);
    // It is in the way of a line that passes through the space it takes up.
    let (lo, hi) = obstacle_box(room, &over_speaker).unwrap();
    assert!(near(lo[2], 2.6 - 0.15 - 0.2) && near(hi[2], 2.6));
}

#[test]
fn an_untreated_ceiling_reflection_gets_a_tip() {
    let lay = layout_with(vec![]);
    let a = analyze(&lay);
    let tip = |a: &crate::planner::Analysis| a.tips.iter().any(|t| t.text.contains("ceiling reflection is untreated"));
    assert!(tip(&a), "{:?}", a.tips);
    // With a panel over each point it goes, and the scores stay as they were.
    let mut treated = lay.clone();
    for r in &a.ceiling_reflections {
        treated.toggle_ceiling_panel(r);
    }
    let b = analyze(&treated);
    assert!(b.ceiling_reflections.iter().all(|r| r.treated));
    assert!(!tip(&b), "{:?}", b.tips);
    assert_eq!((a.scores.image, a.scores.boundary), (b.scores.image, b.scores.boundary));
}

#[test]
fn the_3d_simulation_meets_the_panel_instead_of_the_ceiling() {
    use crate::acoustics::{describe_surface, simulate, SimOptions, Surface};
    use std::sync::atomic::AtomicBool;
    let bare = layout_with(vec![]);
    let r = *analyze(&bare).ceiling_reflections.iter().find(|r| r.speaker == 0).unwrap();
    let mut hung = bare.clone();
    hung.toggle_ceiling_panel(&r);
    hung.objects[0].air_gap = Some(0.2);
    let opts = SimOptions { rays: 1200, seed: 5 };
    let early = |l: &Layout| simulate(l, &opts, &AtomicBool::new(false)).unwrap().speakers[0].reflections.clone();
    // Bare: the Left speaker's ceiling bounce, at the planner's point.
    let before = early(&bare);
    let off_ceiling = before.iter().find(|e| e.surface == Surface::Ceiling).unwrap();
    assert!(near(off_ceiling.point.x, r.x) && near(off_ceiling.point.y, r.y) && near(off_ceiling.point.z, r.z));
    // Hung under it: that bounce is gone, and one off the panel's underside takes its place,
    // weaker in the treble.
    let after = early(&hung);
    assert!(!after.iter().any(|e| e.surface == Surface::Ceiling), "{after:?}");
    let off_panel = after.iter().find(|e| matches!(e.surface, Surface::Object { index: 0, .. })).unwrap();
    assert!(near(off_panel.point.z, 2.6 - 0.2 - 0.10), "{off_panel:?}");
    assert!(off_panel.level_db[4] < off_ceiling.level_db[4] - 6.0);
    assert_eq!(describe_surface(&hung, off_panel), "10 cm ceiling panel");
}

#[test]
fn the_tip_for_a_ceiling_panel_that_blocks_a_speaker_does_not_say_to_lower_it() {
    // A speaker high on a shelf and a panel hung 30 cm under the ceiling just in front of it:
    // the line to the seat passes through the panel.
    let panel = RoomObject { air_gap: Some(0.30), ..RoomObject::ceiling_panel(ObjectKind::Panel10, 1.35, 1.72, true) };
    let mut lay = layout_with(vec![panel]);
    lay.speakers[0].pos.z = 2.4;
    let a = analyze(&lay);
    assert!(a.occluded.iter().any(|o| o.speaker == 0 && o.by_object == Some(0)), "{:?}", a.occluded);
    let tip = a.tips.iter().find(|t| t.text.contains("blocks the")).expect("a tip about the blocked speaker");
    assert!(tip.text.contains("ceiling panel blocks the Left speaker"), "{}", tip.text);
    assert!(tip.text.contains("hang it closer to the ceiling") && !tip.text.contains("lower it"), "{}", tip.text);
    assert!(tip.detail.starts_with("It hangs directly between"), "{}", tip.detail);
    // The simulation's tip for the same panel.
    let opts = crate::acoustics::SimOptions { rays: 64, seed: 1 };
    let sim = crate::acoustics::simulate(&lay, &opts, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(sim.speakers[0].blocked_by, vec![0]);
    let tip = sim.tips.iter().find(|t| t.text.contains("blocks")).expect("a tip about the blocked speaker");
    assert!(tip.text.contains("Hang it closer to the ceiling"), "{}", tip.text);
    assert!(!tip.text.contains("lower than") && tip.detail.starts_with("It hangs between"), "{}", tip.full());

    // Furniture standing in the line is still to be moved or lowered.
    let (s, e) = (lay.speakers[1].pos, lay.seat);
    let cabinet = RoomObject { h: 1.8, ..RoomObject::new(ObjectKind::Cabinet, 0.5 * (s.x + e.x), 0.5 * (s.y + e.y)) };
    let stood = analyze(&layout_with(vec![cabinet]));
    let tip = stood.tips.iter().find(|t| t.text.contains("blocks the")).expect("a tip about the blocked speaker");
    assert!(tip.text.ends_with("Move it out of the line or lower it."), "{}", tip.text);
    assert!(tip.detail.starts_with("It stands directly between"), "{}", tip.detail);
}

/// A room object as the release before these additions reads it: only the fields it had then.
/// A key it does not know is passed over, as that reader does.
#[derive(Debug, PartialEq, serde::Deserialize)]
struct ObjectBefore {
    kind: ObjectKind,
    x: f64,
    y: f64,
    w: f64,
    d: f64,
    #[serde(default)]
    h: f64,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    open: bool,
    #[serde(default)]
    side_wall: bool,
    #[serde(default)]
    double_door: bool,
    #[serde(default)]
    hinge_flip: bool,
    #[serde(default)]
    window: crate::planner::WindowSpec,
}

/// What a reader without the newer fields gets from a layout that uses every one of them. This
/// only writes down what is in the file for such a reader; it cannot say what an older program
/// then does with it.
#[test]
fn a_reader_without_the_new_fields_still_reads_a_layout_that_uses_them() {
    let mut lay = layout_with(vec![]);
    lay.panel_types = vec![crate::panel_type::report_type(1)];
    let hung = RoomObject { panel_type: Some(1), ..ceiling_panel(Some(0.05)) }.with_thickness(Some(0.025));
    let on_wall = RoomObject {
        air_gap: Some(0.10),
        bottom: Some(0.4),
        ..RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60)
    };
    let door = RoomObject { open: true, ..RoomObject::sized(ObjectKind::Door, 0.0, 4.0, 0.9, 0.9) };
    lay.objects = vec![hung, on_wall, door, RoomObject::new(ObjectKind::Sofa, 2.25, 4.6)];
    assert!(lay.set_floor_covering(FloorCovering::Carpet));
    lay.clamp_into_room();
    let written = serde_json::to_value(&lay).unwrap();
    let plain = serde_json::to_value(layout_with(vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.6)])).unwrap();

    // What the newer fields add to the file, and nothing else: these keys, which an older
    // reader passes over.
    let keys = |v: &serde_json::Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    let added = |new: &serde_json::Value, old: &serde_json::Value| -> Vec<String> {
        let old = keys(old);
        let mut extra: Vec<String> = keys(new).into_iter().filter(|k| !old.contains(k)).collect();
        extra.sort();
        extra
    };
    assert_eq!(added(&written, &plain), ["floor_covering", "panel_types"]);
    assert!(added(&plain, &written).is_empty());
    let (objects, sofa) = (written["objects"].as_array().unwrap(), &plain["objects"][0]);
    assert_eq!(added(&objects[0], sofa), ["air_gap", "mount", "panel_type", "thickness"]);
    assert_eq!(added(&objects[1], sofa), ["air_gap", "bottom"]);
    assert!(added(&objects[2], sofa).is_empty());
    assert_eq!(objects[3], *sofa);
    assert!(objects.iter().all(|o| added(sofa, o).is_empty()));

    // Every object still reads, and the fields that reader has hold what they did before.
    let read: Vec<ObjectBefore> = objects.iter().map(|o| serde_json::from_value(o.clone()).unwrap()).collect();
    for (old, new) in read.iter().zip(&lay.objects) {
        assert_eq!((old.kind, old.x, old.y, old.w, old.d, old.h), (new.kind, new.x, new.y, new.w, new.d, new.h));
        assert_eq!((old.disabled, old.open, old.window), (new.disabled, new.open, new.window));
    }
    // A ceiling panel, to that reader: a panel of the kind it is saved as (for one 2.5 cm thick,
    // the 5 cm kind) with the same face on the floor plan and no height set. That it hangs under
    // the ceiling, its thickness, its air gap and its panel type are not there for it.
    assert_eq!((read[0].kind, read[0].h), (ObjectKind::Panel5, 0.0));
    assert_eq!((read[0].w, read[0].d), CEILING_PANEL_SIZE_M);
    assert!(near(read[0].x + 0.5 * read[0].w, 2.25) && near(read[0].y + 0.5 * read[0].d, 3.0));
    // A wall panel with an air gap: flush on its wall. An open door: an open door.
    assert_eq!((read[1].x, read[1].w, read[1].d), (0.0, 0.10, 0.60));
    assert!(read[2].kind == ObjectKind::Door && read[2].open);
}
