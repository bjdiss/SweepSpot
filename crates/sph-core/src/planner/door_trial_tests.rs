//! The door trial in the planner ([`Layout::door_trial`]): saved files, the switch, and a
//! harness that times it and writes its predictions for a saved layout.

use super::planner_sub::source_factors_for_mode;
use super::*;
use crate::room::{CutoutCorner, Footprint};
use std::time::Instant;

/// A made-up 4.6 × 5.8 × 2.5 m stereo room with `doors` in it.
fn room_with(doors: Vec<RoomObject>) -> Layout {
    let mut lay = Layout::preset(RoomDims::new(4.6, 5.8, 2.5), LayoutPreset::Stereo);
    lay.area = 0;
    lay.objects = doors;
    lay
}

/// A 0.9 m door in the left wall, its doorway from y = 2.0 to 2.9 m.
fn side_door(open: bool) -> RoomObject {
    RoomObject { open, ..RoomObject::sized(ObjectKind::Door, 0.0, 2.0, 0.9, 0.9) }
}

fn with_trial(lay: &Layout) -> Layout {
    Layout { door_trial: true, ..lay.clone() }
}

/// The curves [`analyze`] gives: the sum, then each speaker's.
fn curves(lay: &Layout) -> Vec<Vec<(f64, f64)>> {
    let a = analyze(lay);
    std::iter::once(a.curve).chain(a.bass_components.into_iter().map(|c| c.curve)).collect()
}

/// Largest difference between two sets of curves, dB.
fn max_diff(a: &[Vec<(f64, f64)>], b: &[Vec<(f64, f64)>]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().flatten().zip(b.iter().flatten()).map(|(x, y)| (x.1 - y.1).abs()).fold(0.0, f64::max)
}

#[test]
fn a_layout_without_the_trial_saves_and_loads_as_before() {
    // A door as it was saved before: no key for its build.
    let old_door = r#"{"kind":"Door","x":0.0,"y":2.0,"w":0.9,"d":0.9,"h":0.0,"disabled":false,"open":true,"side_wall":false,"double_door":false,"hinge_flip":false,"window":{"double":false,"drapes":"None","drapes_closed":false,"sill":0.9}}"#;
    let door: RoomObject = serde_json::from_str(old_door).unwrap();
    assert_eq!(door, side_door(true));
    assert_eq!(serde_json::to_string(&door).unwrap(), old_door);

    // A layout without the trial: neither key is written, and it loads as it was.
    let lay = room_with(vec![door]);
    let old = serde_json::to_string(&lay).unwrap();
    assert!(!old.contains("door_trial") && !old.contains("door_build"), "{old}");
    let loaded: Layout = serde_json::from_str(&old).unwrap();
    assert_eq!(loaded, lay);
    assert!(!loaded.door_trial);
    assert_eq!(serde_json::to_string(&loaded).unwrap(), old);

    // With the trial and a build chosen, both are written and read back.
    let mut tried = with_trial(&lay);
    tried.objects[0].door_build = DoorBuild::Solid;
    let json = serde_json::to_string(&tried).unwrap();
    assert!(json.contains(r#""door_trial":true"#) && json.contains(r#""door_build":"Solid""#), "{json}");
    assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), tried);
    for (i, build) in DoorBuild::ALL.into_iter().enumerate() {
        assert_eq!(build as usize, i);
    }
}

#[test]
fn the_trial_off_ignores_the_build_and_the_trial_on_needs_a_door_on_a_wall() {
    // Off: a door's build changes nothing.
    let lay = room_with(vec![side_door(false)]);
    let base = curves(&lay);
    for build in DoorBuild::ALL {
        let mut other = lay.clone();
        other.objects[0].door_build = build;
        assert_eq!(curves(&other), base, "{build:?}");
    }

    // On, with no door on a wall: the same numbers as off, to the last bit.
    let disabled = RoomObject { disabled: true, ..side_door(true) };
    let mid_room = RoomObject { open: true, ..RoomObject::sized(ObjectKind::Door, 2.0, 2.5, 0.9, 0.9) };
    let window = RoomObject::sized(ObjectKind::Window, 0.0, 3.5, 0.1, 1.2);
    let trap = RoomObject::new(ObjectKind::Soffit, 0.21, 0.21);
    for objects in [vec![], vec![disabled], vec![mid_room], vec![window, trap], vec![disabled, mid_room, trap]] {
        let lay = room_with(objects);
        let (off, on) = (analyze(&lay), analyze(&with_trial(&lay)));
        assert_eq!(on.curve, off.curve);
        assert_eq!(on.scores.bass, off.scores.bass);
        assert_eq!(on.scores.overall, off.scores.overall);
        for (a, b) in on.bass_components.iter().zip(&off.bass_components) {
            assert_eq!(a.curve, b.curve);
        }
        assert!(layout_kernel_cache_key(lay.room, &lay) == layout_kernel_cache_key(lay.room, &with_trial(&lay)));
    }
}

#[test]
fn the_trial_changes_the_prediction_for_a_door_on_a_wall() {
    let grid = BassGrid::new();
    let open = room_with(vec![side_door(true)]);
    let closed = room_with(vec![side_door(false)]);
    let key = |l: &Layout| layout_kernel_cache_key(l.room, l);

    // The switch is part of what the kernel depends on.
    assert!(key(&open) != key(&with_trial(&open)));
    let (k_off, k_on) =
        (RoomKernel::for_layout(open.room, &open, &grid), RoomKernel::for_layout(open.room, &with_trial(&open), &grid));
    assert!(k_off.door.is_none() && k_on.door.is_some());
    // On, the door is no longer in the modes' damping; off, it is.
    let bare = RoomKernel::for_layout(open.room, &room_with(vec![]), &grid);
    assert!(k_on.model.modes.iter().zip(&bare.model.modes).all(|(a, b)| a.delta == b.delta));
    assert!(k_off.model.modes.iter().zip(&bare.model.modes).any(|(a, b)| a.delta != b.delta));

    // Open against closed: more with the trial than without.
    let (off, on) = (
        max_diff(&curves(&open), &curves(&closed)),
        max_diff(&curves(&with_trial(&open)), &curves(&with_trial(&closed))),
    );
    println!("open against closed, largest difference: {off:.2} dB without the trial, {on:.2} dB with it");
    assert!(on > off && on > 1.0, "{off} {on}");

    // A closed door's build is part of the key and of the result.
    let mut solid = with_trial(&closed);
    solid.objects[0].door_build = DoorBuild::Solid;
    assert!(key(&solid) != key(&with_trial(&closed)));
    assert!(max_diff(&curves(&solid), &curves(&with_trial(&closed))) > 0.01);
}

/// The door trial, a wall panel with an air gap and a panel type, a ceiling panel hung below the
/// ceiling and a carpet, all in one room with a bay.
#[test]
fn the_trial_works_together_with_treatment_a_carpet_and_a_bay() {
    use crate::floor_covering::FloorCovering;
    use crate::room::{Bay, SlopeWall};
    let room = RoomDims::new(4.6, 5.8, 2.5).with_bay(Some(Bay::new(SlopeWall::Right))).normalized();
    assert!(room.bay.is_some() && !room.is_rectangular());
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.area = 0;
    lay.panel_types = vec![crate::panel_type::report_type(1)];
    let wall_panel = RoomObject {
        air_gap: Some(0.10),
        panel_type: Some(1),
        ..RoomObject::sized(ObjectKind::Panel10, 0.0, 3.6, 0.10, 1.20)
    };
    let hung = RoomObject { air_gap: Some(0.05), ..RoomObject::ceiling_panel(ObjectKind::Panel10, 2.3, 2.6, true) };
    lay.objects = vec![side_door(false), wall_panel, hung];
    assert!(lay.set_floor_covering(FloorCovering::CarpetOnUnderlay));
    lay.clamp_into_room();
    // Each piece is what it was set up to be: the door in a wall, the panel off its wall, the
    // ceiling panel below the ceiling.
    assert_eq!(crate::openings::door_wall(room, &lay.objects[0]), Some(Wall::Left));
    let on_wall = crate::mounting::mounting(room, &lay.objects[1]);
    assert!(on_wall.backing == Some(Wall::Left) && (on_wall.gap - 0.10).abs() < 1e-9, "{on_wall:?}");
    assert!((crate::mounting::mounting(room, &lay.objects[2]).gap - 0.05).abs() < 1e-9);

    let (off, on) = (analyze(&lay), analyze(&with_trial(&lay)));
    let all_curves = |a: &Analysis| -> Vec<Vec<(f64, f64)>> {
        std::iter::once(a.curve.clone()).chain(a.bass_components.iter().map(|c| c.curve.clone())).collect()
    };
    assert!(all_curves(&on).iter().flatten().all(|p| p.0.is_finite() && p.1.is_finite()));
    // The trial changes the bass and nothing else.
    assert!(max_diff(&all_curves(&on), &all_curves(&off)) > 0.01);
    assert_eq!(on.reflections, off.reflections);
    assert_eq!(on.floor_reflections, off.floor_reflections);
    assert_eq!(on.ceiling_reflections, off.ceiling_reflections);
    assert!(on.floor_reflections.iter().all(|r| r.treated) && !on.floor_reflections.is_empty());
    assert!(on.ceiling_reflections.iter().any(|r| r.treated));

    // With the trial on, each treatment setting is still part of the bass result.
    let tried = with_trial(&lay);
    let differs = |other: &Layout| max_diff(&curves(other), &all_curves(&on)) > 1e-6;
    let mut other_values = tried.clone();
    other_values.panel_types[0].alpha = [Some(0.30); 21];
    assert!(differs(&other_values), "the panel type's values");
    let mut built_in = tried.clone();
    built_in.objects[1].panel_type = None;
    assert!(differs(&built_in), "the panel type");
    let mut flush = tried.clone();
    flush.objects[1].air_gap = None;
    assert!(differs(&flush), "the wall panel's air gap");
    let mut no_ceiling_panel = tried.clone();
    no_ceiling_panel.objects[2].disabled = true;
    assert!(differs(&no_ceiling_panel), "the ceiling panel");
    let mut solid = tried.clone();
    solid.objects[0].door_build = DoorBuild::Solid;
    assert!(differs(&solid), "the door's build");
    // The carpet changes no bass result, with the trial or without it.
    let mut hard = lay.clone();
    assert!(hard.set_floor_covering(FloorCovering::Hard));
    assert_eq!(curves(&hard), all_curves(&off));
    assert_eq!(curves(&with_trial(&hard)), all_curves(&on));

    // With the trial off the door's build changes nothing, as before the trial.
    let mut heavy = lay.clone();
    heavy.objects[0].door_build = DoorBuild::SealedHeavy;
    assert_eq!(curves(&heavy), all_curves(&off));
}

#[test]
fn a_sealed_heavy_closed_door_stays_close_to_the_older_model() {
    let mut closed = room_with(vec![side_door(false)]);
    closed.objects[0].door_build = DoorBuild::SealedHeavy;
    let (old, new) = (curves(&closed), curves(&with_trial(&closed)));
    let sq: Vec<f64> = old.iter().flatten().zip(new.iter().flatten()).map(|(x, y)| (x.1 - y.1).powi(2)).collect();
    let (d, rms) = (max_diff(&old, &new), (sq.iter().sum::<f64>() / sq.len() as f64).sqrt());
    println!("sealed heavy closed door, trial against the older model: largest difference {d:.2} dB, rms {rms:.2} dB");
    assert!(d < 2.0 && rms < 0.5, "{d} {rms}");
}

#[test]
fn a_door_on_the_rooms_centre_line_treats_left_and_right_alike() {
    // A double door centred in the front wall of a symmetric room.
    let centred =
        RoomObject { open: true, double_door: true, ..RoomObject::sized(ObjectKind::Door, 1.6, 0.0, 1.4, 0.7) };
    let comps = |door: RoomObject| analyze(&with_trial(&room_with(vec![door]))).bass_components;
    let c = comps(centred);
    assert_eq!(c.len(), 2);
    let diff = |c: &[PlannerBassComponent]| max_diff(&[c[0].curve.clone()], &[c[1].curve.clone()]);
    assert!(diff(&c) < 1e-6, "{}", diff(&c));
    // Moved to one side, it does not.
    let aside = comps(RoomObject { x: 0.2, ..centred });
    assert!(diff(&aside) > 0.2, "{}", diff(&aside));
}

/// The planner's own path for a room with two doors on different walls, one open and one
/// closed: each end's sums once and one join per pair ([`RoomKernel::door_sums`],
/// [`RoomKernel::subtract_doors`]) against the same sums worked out for every pair, and against
/// the known answer of [`crate::door_coupling::DoorCoupling::transfer`].
#[test]
fn the_kernels_door_correction_is_the_transfer_with_two_doors() {
    let grid = BassGrid::new();
    let back_door =
        RoomObject { door_build: DoorBuild::Solid, ..RoomObject::sized(ObjectKind::Door, 2.0, 5.1, 0.9, 0.9) };
    let one = with_trial(&room_with(vec![side_door(true)]));
    let two = with_trial(&room_with(vec![side_door(true), back_door]));
    let points = [
        Point3::new(2.3, 3.9, 1.1),
        Point3::new(0.7, 0.9, 0.5),
        Point3::new(3.9, 1.1, 0.9),
        Point3::new(1.6, 4.8, 1.6),
        Point3::new(4.2, 5.3, 0.3),
    ];
    let zero = Complex64::new(0.0, 0.0);
    let plain = |kernel: &RoomKernel, r: &[f64], s: &[f64]| -> [Complex64; FINE_POINTS] {
        let n = r.len();
        std::array::from_fn(|fi| {
            (0..n).fold(zero, |h, m| {
                let c = r[m] * s[m];
                h + Complex64::new(c * kernel.k_re[fi * n + m], c * kernel.k_im[fi * n + m])
            })
        })
    };
    for (lay, doors) in [(&one, 1), (&two, 2)] {
        let kernel = RoomKernel::for_layout(lay.room, lay, &grid);
        let coupling = crate::door_coupling::DoorCoupling::for_objects(&kernel.model, &lay.objects).unwrap();
        assert_eq!(coupling.patches.len(), doors);
        let shapes: Vec<Vec<f64>> = points.iter().map(|p| kernel.model.shapes(p)).collect();
        let sums: Vec<Vec<Complex64>> = shapes.iter().map(|s| kernel.door_sums(s)).collect();
        assert!(sums.iter().all(|g| g.len() == FINE_POINTS * doors));
        for (ri, r) in shapes.iter().enumerate() {
            for (si, s) in shapes.iter().enumerate().filter(|(si, _)| *si != ri) {
                let bare = plain(&kernel, r, s);
                let (mut pair, mut steps) = (bare, bare);
                kernel.correct_for_doors(r, s, &mut pair);
                kernel.subtract_doors(&sums[ri], &sums[si], &mut steps);
                assert!(pair.iter().zip(&bare).any(|(a, b)| (a - b).norm() > 1e-3 * b.norm()));
                let exact = coupling.transfer(&kernel.model, s, r, &grid.fine);
                for fi in 0..FINE_POINTS {
                    let (a, b, e) = (steps[fi], pair[fi], exact[fi]);
                    assert!((a - b).norm() <= 1e-12 * b.norm(), "{doors} doors, {} Hz: {a} {b}", grid.fine[fi]);
                    assert!((a - e).norm() < 1e-9 * e.norm(), "{doors} doors, {} Hz: {a} {e}", grid.fine[fi]);
                }
                // Source and receiver swapped: the same transfer.
                let mut back = plain(&kernel, s, r);
                kernel.subtract_doors(&sums[si], &sums[ri], &mut back);
                assert!(back.iter().zip(&steps).all(|(a, b)| (a - b).norm() < 1e-10 * b.norm()));
            }
        }
    }

    // With the trial off there is nothing to subtract: no sums, and a transfer is left as it is.
    let off = room_with(vec![side_door(true), back_door]);
    let kernel = RoomKernel::for_layout(off.room, &off, &grid);
    let (r, s) = (kernel.model.shapes(&points[0]), kernel.model.shapes(&points[1]));
    assert!(kernel.door.is_none() && kernel.door_sums(&r).is_empty() && kernel.door_sums(&s).is_empty());
    let bare = plain(&kernel, &r, &s);
    let mut h = bare;
    kernel.subtract_doors(&[], &[], &mut h);
    assert!(h.iter().zip(&bare).all(|(a, b)| a.re.to_bits() == b.re.to_bits() && a.im.to_bits() == b.im.to_bits()));
}

#[test]
fn a_door_change_needs_no_new_mode_solve() {
    let room = RoomDims::new(5.2, 6.1, 2.5).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 1.9,
        cut_length: 2.3,
    });
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.objects = vec![RoomObject::sized(ObjectKind::Door, 0.0, 2.0, 0.9, 0.9)];
    prepare_analyze(&lay);
    assert!(analyze_ready(&lay));
    let grid = BassGrid::new();
    let off = RoomKernel::for_layout(lay.room, &lay, &grid);
    lay.door_trial = true;
    lay.objects[0].open = true;
    assert!(analyze_ready(&lay));
    let on = RoomKernel::for_layout(lay.room, &lay, &grid);
    assert!(off.door.is_none() && on.door.is_some());
    // The kernels with the trial off and on hold the same solved modes: their frequencies,
    // their norms and their shapes at a point, to the last bit. Only the damping differs, and
    // the doors' corrections stand beside it.
    assert!(!on.model.modes.is_empty() && on.model.modes.len() == off.model.modes.len());
    for (a, b) in on.model.modes.iter().zip(&off.model.modes) {
        assert_eq!((a.omega.to_bits(), a.lambda.to_bits()), (b.omega.to_bits(), b.lambda.to_bits()));
    }
    assert!(on.model.modes.iter().zip(&off.model.modes).any(|(a, b)| a.delta != b.delta));
    let p = Point3::new(1.3, 2.2, 1.1);
    assert!(on.model.shapes(&p).iter().zip(&off.model.shapes(&p)).all(|(a, b)| a.to_bits() == b.to_bits()));
}

/// The trial does not cover the maps, the mode list's decay times or the Schroeder frequency:
/// with it on they are the older door model's, to the last bit, and still follow the door.
#[test]
fn the_maps_and_the_mode_list_keep_the_older_door_model() {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let l_room = RoomDims::new(5.2, 6.1, 2.5).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 1.9,
        cut_length: 2.3,
    });
    let bits = |m: Option<Heatmap>| -> Vec<u64> {
        let m = m.expect("a map");
        m.values.iter().chain(m.phase.iter().flatten()).map(|v| v.to_bits()).collect()
    };
    for room in [RoomDims::new(4.6, 5.8, 2.5), l_room] {
        let layout = |open: bool| {
            let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
            lay.objects = vec![side_door(open), RoomObject::new(ObjectKind::Soffit, 0.21, 0.21)];
            lay
        };
        let mut kinds =
            vec![MapKind::Seat, MapKind::Frequency { hz: 47.6 }, MapKind::Speaker { index: 0, mirror: true }];
        kinds.extend((0..layout(true).speakers.len()).map(|index| MapKind::Speaker { index, mirror: false }));
        for open in [true, false] {
            let off = layout(open);
            let on = with_trial(&off);
            assert!(RoomKernel::for_layout(room, &on, &BassGrid::new()).door.is_some());
            for &kind in &kinds {
                assert!(bits(heatmap(&on, kind, 2.0, &cancel)) == bits(heatmap(&off, kind, 2.0, &cancel)), "{kind:?}");
                assert!(
                    bits(side_heatmap(&on, kind, 2.0, &cancel)) == bits(side_heatmap(&off, kind, 2.0, &cancel)),
                    "side view, {kind:?}"
                );
                let (m_on, m_off) =
                    (heatmap(&on, kind, 2.0, &cancel).unwrap(), heatmap(&off, kind, 2.0, &cancel).unwrap());
                assert_eq!((m_on.best, m_on.current.map(f64::to_bits)), (m_off.best, m_off.current.map(f64::to_bits)));
            }
            let (v_on, v_off) =
                (wave_volume(&on, 47.6, 2.0, &cancel).unwrap(), wave_volume(&off, 47.6, 2.0, &cancel).unwrap());
            assert!(format!("{v_on:?}") == format!("{v_off:?}"), "3D wave view");
            let (a_on, a_off) = (analyze(&on), analyze(&off));
            assert_eq!(a_on.schroeder_hz.to_bits(), a_off.schroeder_hz.to_bits());
            assert_eq!(a_on.modes.len(), a_off.modes.len());
            for (m_on, m_off) in a_on.modes.iter().zip(&a_off.modes) {
                assert_eq!((m_on.hz.to_bits(), m_on.t60_s.to_bits()), (m_off.hz.to_bits(), m_off.t60_s.to_bits()));
            }
            // The curve does change with the switch, so the comparison above is not empty.
            assert!(max_diff(&curves(&on), &curves(&off)) > 0.05);
        }
        // With the trial on, opening the door still shortens the listed decay times, lowers the
        // Schroeder frequency and changes the maps.
        let (open, closed) = (with_trial(&layout(true)), with_trial(&layout(false)));
        let (a_open, a_closed) = (analyze(&open), analyze(&closed));
        assert!(a_open.schroeder_hz < a_closed.schroeder_hz, "{} {}", a_open.schroeder_hz, a_closed.schroeder_hz);
        assert!(a_open.modes.iter().zip(&a_closed.modes).all(|(o, c)| o.t60_s <= c.t60_s));
        assert!(a_open.modes.iter().zip(&a_closed.modes).any(|(o, c)| o.t60_s < c.t60_s));
        assert!(
            bits(heatmap(&open, MapKind::Seat, 2.0, &cancel)) != bits(heatmap(&closed, MapKind::Seat, 2.0, &cancel))
        );
    }
}

/// What a map or the 3D simulation is kept by: the switch and a door's build are no part of it,
/// since neither result reads them, and everything else about a door still is.
#[test]
fn the_switch_and_the_build_leave_the_maps_and_the_simulation_as_they_are() {
    use crate::acoustics::{simulate, SimOptions};
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let base = {
        let mut lay = Layout::preset(RoomDims::new(4.6, 5.8, 2.5), LayoutPreset::StereoSub);
        lay.objects = vec![side_door(false), RoomObject::new(ObjectKind::Soffit, 0.21, 0.21)];
        lay
    };
    let tried = with_trial(&base);
    let mut solid = tried.clone();
    solid.objects[0].door_build = DoorBuild::Solid;
    let mut solid_off = base.clone();
    solid_off.objects[0].door_build = DoorBuild::SealedHeavy;
    let mut open = base.clone();
    open.objects[0].open = true;

    let kinds = [MapKind::Seat, MapKind::Speaker { index: 0, mirror: true }, MapKind::Frequency { hz: 47.6 }];
    let bits = |m: Option<Heatmap>| -> Vec<u64> {
        let m = m.expect("a map");
        m.values.iter().chain(m.phase.iter().flatten()).map(|v| v.to_bits()).collect()
    };
    let sim = |l: &Layout| simulate(l, &SimOptions::default(), &cancel).expect("a simulation");
    let (sim_base, clarity_base) = (sim(&base), bits(heatmap(&base, MapKind::Clarity, 2.0, &cancel)));
    for other in [&tried, &solid, &solid_off] {
        assert!(other != &base);
        for kind in kinds {
            assert!(base.same_map_as(other, kind) && other.same_map_as(&base, kind), "{kind:?}");
            assert!(bits(heatmap(other, kind, 2.0, &cancel)) == bits(heatmap(&base, kind, 2.0, &cancel)), "{kind:?}");
            assert!(bits(side_heatmap(other, kind, 2.0, &cancel)) == bits(side_heatmap(&base, kind, 2.0, &cancel)));
        }
        let (v, v_base) =
            (wave_volume(other, 47.6, 2.0, &cancel).unwrap(), wave_volume(&base, 47.6, 2.0, &cancel).unwrap());
        assert!(format!("{v:?}") == format!("{v_base:?}"));
        assert!(base.same_map_as(other, MapKind::Clarity) && base.same_simulation_as(other));
        assert!(bits(heatmap(other, MapKind::Clarity, 2.0, &cancel)) == clarity_base);
        assert!(sim(other) == sim_base);
        let (mut a, mut b) = (base.clone(), (*other).clone());
        a.keep_simulation_inputs();
        b.keep_simulation_inputs();
        assert!(a == b && a == base);
    }
    // What does read them is not the same: the bass curve, and with the trial on the kernel.
    assert!(max_diff(&curves(&tried), &curves(&base)) > 0.05);
    assert!(max_diff(&curves(&solid), &curves(&tried)) > 0.01);
    let key = |l: &Layout| layout_kernel_cache_key(l.room, l);
    assert!(key(&tried) != key(&base) && key(&solid) != key(&tried));
    // With the trial off a door's build is no part of the kernel either.
    assert!(key(&solid_off) == key(&base));
    assert!(kernel_cache_key(base.room, base.rt60_s, &solid.objects, &[]) == key(&base));

    // Opening the door is another map and another simulation, with the trial off or on.
    for (a, b) in [(&base, &open), (&tried, &with_trial(&open)), (&tried, &open)] {
        for kind in kinds.into_iter().chain([MapKind::Clarity]) {
            assert!(!a.same_map_as(b, kind), "{kind:?}");
        }
        assert!(!a.same_simulation_as(b));
        assert!(bits(heatmap(a, MapKind::Seat, 2.0, &cancel)) != bits(heatmap(b, MapKind::Seat, 2.0, &cancel)));
    }
    assert!(sim(&open) != sim_base);
    // So is any other change next to a switched trial.
    let mut moved = tried.clone();
    moved.seat.y += 0.2;
    assert!(!base.same_map_as(&moved, MapKind::Seat) && !base.same_simulation_as(&moved));
}

fn median_ms(mut run: impl FnMut(usize)) -> f64 {
    let mut t: Vec<f64> = (0..3)
        .map(|i| {
            let t0 = Instant::now();
            run(i);
            t0.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    t.sort_by(f64::total_cmp);
    t[1]
}

/// Times the door trial and writes its predictions for a saved layout. Not part of the normal
/// test run. It reads the layout from the file named by `SWEEPSPOT_DOOR_TRIAL_LAYOUT` (a
/// planner file, or a bare layout) and writes one CSV per main speaker, and one for their sum,
/// into the folder named by `SWEEPSPOT_DOOR_TRIAL_OUT`. It opens and closes every door itself.
///
/// `cargo test --release -p sph-core door_trial_harness -- --ignored --nocapture`
#[test]
#[ignore = "needs SWEEPSPOT_DOOR_TRIAL_LAYOUT and SWEEPSPOT_DOOR_TRIAL_OUT"]
fn door_trial_harness() {
    let path = std::env::var("SWEEPSPOT_DOOR_TRIAL_LAYOUT").expect("set SWEEPSPOT_DOOR_TRIAL_LAYOUT to a layout file");
    let out_dir = std::env::var("SWEEPSPOT_DOOR_TRIAL_OUT").expect("set SWEEPSPOT_DOOR_TRIAL_OUT to a folder");
    let text = std::fs::read_to_string(&path).expect("read the layout file");
    let json: serde_json::Value = serde_json::from_str(&text).expect("the layout file is JSON");
    let saved: Layout =
        serde_json::from_value(json.get("layout").cloned().unwrap_or(json)).expect("the file holds a layout");
    std::fs::create_dir_all(&out_dir).expect("create the output folder");

    let room = safe_room(saved.room);
    let grid = BassGrid::new();
    // One layout per case: the trial off or on, every door open or closed, one build.
    let case = |trial: bool, open: bool, build: Option<DoorBuild>| {
        let mut lay = saved.clone();
        lay.door_trial = trial;
        for o in lay.objects.iter_mut().filter(|o| o.kind == ObjectKind::Door) {
            o.open = open;
            if let Some(b) = build {
                o.door_build = b;
            }
        }
        lay
    };
    let doors = saved.objects.iter().filter(|o| crate::openings::doorway_box(room, o).is_some()).count();
    let model = ModalModel::new(room, MODAL_MAX_HZ, safe_rt60(saved.rt60_s), SPEED_OF_SOUND);
    println!("doors on a wall: {doors}; modes to {MODAL_MAX_HZ} Hz: {}", model.mode_count());
    if let Some(cp) = crate::door_coupling::DoorCoupling::for_objects(&model, &case(true, true, None).objects) {
        for p in &cp.patches {
            println!(
                "doorway {:.2} m2: air length each side {:.2} m, of which {:.2} m is added for modes above the limit",
                p.area, p.end_length_m, p.residual_length_m
            );
        }
    }

    // Timing, median of 3 runs each.
    println!("times, ms (median of 3):");
    let solve = median_ms(|i| {
        // A width 1 µm larger each run: a new solve, not the cached one.
        let mut r = room;
        r.width += 1e-6 * (i + 1) as f64;
        std::hint::black_box(ModalModel::new(r, MODAL_MAX_HZ, 0.4, SPEED_OF_SOUND));
    });
    println!("  mode solve (does not depend on the doors or the switch): {solve:.2}");
    for open in [true, false] {
        let name = if open { "open" } else { "closed" };
        let mut row = Vec::new();
        for trial in [false, true] {
            let lay = case(trial, open, None);
            let build = median_ms(|_| {
                std::hint::black_box(RoomKernel::new_for(
                    room,
                    lay.rt60_s,
                    &lay.objects,
                    &lay.panel_types,
                    trial,
                    &grid,
                ));
            });
            // A reverberation time a hair different each run: the kernel is rebuilt, as after a
            // door change, and the modes are not solved again.
            let cold = median_ms(|i| {
                let mut l = lay.clone();
                l.rt60_s *= 1.0 + 1e-9 * (i + 1 + usize::from(trial) * 8 + usize::from(open) * 16) as f64;
                std::hint::black_box(analyze(&l));
            });
            std::hint::black_box(analyze(&lay));
            let warm = median_ms(|_| {
                std::hint::black_box(analyze(&lay));
            });
            row.push((build, cold, warm));
        }
        println!("  doors {name}: kernel build off {:.2}, on {:.2}", row[0].0, row[1].0);
        println!("  doors {name}: analysis after a door change off {:.2}, on {:.2}", row[0].1, row[1].1);
        println!("  doors {name}: analysis after any other edit off {:.2}, on {:.2}", row[0].2, row[1].2);
    }

    // Predictions.
    let cases: [(&str, Layout); 6] = [
        ("off_closed", case(false, false, None)),
        ("off_open", case(false, true, None)),
        ("on_closed_hollow", case(true, false, Some(DoorBuild::HollowCore))),
        ("on_closed_solid", case(true, false, Some(DoorBuild::Solid))),
        ("on_closed_sealed", case(true, false, Some(DoorBuild::SealedHeavy))),
        ("on_open", case(true, true, None)),
    ];
    let header = |kinds: &[&str]| {
        let mut h = String::from("freq_hz");
        for kind in kinds {
            for (name, _) in &cases {
                h.push_str(&format!(",{name}_{kind}_db"));
            }
        }
        h
    };
    let (roles, n_mains, n_subs) = bass_roles(&saved.speakers);
    let (pts, _) = layout_points(room, &saved);
    let seat = pts[0];
    let axis = snap8(listener_facing(seat, &saved.speakers));
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len().max(1) as f64).sqrt();
    for (idx, sp) in saved.speakers.iter().enumerate().filter(|(i, _)| roles[*i] == BassRole::Main) {
        // Smoothed as the app's curves are (not shifted to a 0 dB mean), then unsmoothed.
        let mut smooth = Vec::new();
        let mut raw = Vec::new();
        for (_, lay) in &cases {
            let kernel = RoomKernel::for_layout(room, lay, &grid);
            let n = kernel.model.modes.len();
            let (mut tx, mut ty, mut tz) =
                (vec![0.0; kernel.nx_count], vec![0.0; kernel.ny_count], vec![0.0; kernel.nz_count]);
            let (mut s_shp, mut r_shp) = (vec![0.0; n], vec![0.0; n]);
            kernel.shapes_into(speaker_bass_pos_in(room, &walls, axis, sp), &mut s_shp, &mut tx, &mut ty, &mut tz);
            kernel.shapes_into(seat, &mut r_shp, &mut tx, &mut ty, &mut tz);
            let mut h = [Complex64::new(0.0, 0.0); FINE_POINTS];
            for (fi, dst) in h.iter_mut().enumerate() {
                for m in 0..n {
                    let c = r_shp[m] * s_shp[m];
                    *dst += Complex64::new(c * kernel.k_re[fi * n + m], c * kernel.k_im[fi * n + m]);
                }
            }
            kernel.correct_for_doors(&r_shp, &s_shp, &mut h);
            let power: [f64; FINE_POINTS] = std::array::from_fn(|fi| {
                let g =
                    source_factors_for_mode(grid.fine[fi], n_mains, n_subs, lay.crossover_hz, lay.crossover_mode, 0.0)
                        .0;
                (h[fi] * g).norm_sqr()
            });
            smooth.push(smooth_sixth_oct(&power));
            raw.push(power.map(|p| 10.0 * p.max(1e-30).log10()));
        }
        let mut csv = header(&["smoothed", "unsmoothed"]) + "\n";
        for i in 0..OUT_POINTS {
            csv.push_str(&format!("{:.3}", grid.out[i]));
            for s in &smooth {
                csv.push_str(&format!(",{:.3}", s[i]));
            }
            for r in &raw {
                csv.push_str(&format!(",{:.3}", r[i + SMOOTH_PAD]));
            }
            csv.push('\n');
        }
        let file = format!("{out_dir}/door_trial_speaker{}_{}.csv", idx + 1, sp.role.short());
        std::fs::write(&file, csv).expect("write a CSV file");
        let band: Vec<usize> = (0..OUT_POINTS).filter(|&i| grid.out[i] >= 30.0).collect();
        let diff = |a: usize, b: usize, v: &[[f64; OUT_POINTS]]| {
            rms(&band.iter().map(|&i| v[a][i] - v[b][i]).collect::<Vec<_>>())
        };
        println!(
            "{} (speaker {}): open minus closed, 30-250 Hz, smoothed, rms: off {:.2} dB, on {:.2} dB (hollow), {:.2} dB (sealed) -> {file}",
            sp.role.name(),
            idx + 1,
            diff(1, 0, &smooth),
            diff(5, 2, &smooth),
            diff(5, 4, &smooth),
        );
    }
    // The app's own curve for the speakers together.
    let sums: Vec<Vec<(f64, f64)>> = cases.iter().map(|(_, lay)| analyze(lay).curve).collect();
    let mut csv = header(&["sum"]) + "\n";
    for i in 0..OUT_POINTS {
        csv.push_str(&format!("{:.3}", grid.out[i]));
        for s in &sums {
            csv.push_str(&format!(",{:.3}", s[i].1));
        }
        csv.push('\n');
    }
    let file = format!("{out_dir}/door_trial_sum.csv");
    std::fs::write(&file, csv).expect("write a CSV file");
    println!("sum of the speakers, as the app draws it -> {file}");
}
