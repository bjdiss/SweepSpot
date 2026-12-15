use super::*;
use crate::response::log_grid;
use crate::score::EqPlan;
use crate::sum::MemberCfg;
use std::collections::BTreeMap;
use std::f64::consts::PI;

fn room() -> RoomDims {
    RoomDims::new(4.0, 5.0, 2.5)
}

#[test]
fn modes_of_a_box() {
    let m = ModalModel::new(room(), 120.0, 0.4, 343.0);
    let low = m.lowest_modes(3);
    // Axial length, width, (length 2nd) modes: c/2L.
    assert!((low[0].0 - 343.0 / 10.0).abs() < 1e-9 && low[0].1 == [0, 1, 0]);
    assert!((low[1].0 - 343.0 / 8.0).abs() < 1e-9 && low[1].1 == [1, 0, 0]);
}

#[test]
fn axial_modes_ring_longer_than_oblique_ones() {
    // A cube with all its absorption on the walls: κ = 4/6 (axial), 5/6 (tangential), 1.
    let cube = RoomDims::new(4.0, 4.0, 4.0);
    let k = |n| 1.0 - (1.0 - mode_damping_factor(cube, n)) / BOUNDARY_ABSORPTION_SHARE;
    assert!((k([1, 0, 0]) - 4.0 / 6.0).abs() < 1e-12);
    assert!((k([1, 1, 0]) - 5.0 / 6.0).abs() < 1e-12);
    assert!((k([1, 2, 1]) - 1.0).abs() < 1e-12);
    let m = ModalModel::new(room(), 120.0, 0.4, 343.0);
    assert!((m.mode_t60([1, 1, 1]) - 0.4).abs() < 1e-9);
    let axial = m.mode_t60([0, 1, 0]);
    assert!(axial > 0.5 && axial < 0.6, "{axial}");
    assert!(m.mode_t60([1, 1, 0]) > 0.4 && m.mode_t60([1, 1, 0]) < axial);
    // The model uses those decays: the length mode's peak is sharper than with uniform damping.
    let f0 = 343.0 / 10.0;
    let freqs: Vec<f64> = (0..400).map(|i| f0 * (0.85 + 0.3 * i as f64 / 399.0)).collect();
    let (s, r) = (Point3::new(0.3, 0.3, 0.3), Point3::new(3.7, 4.7, 2.2));
    let h = m.transfer(&m.shapes(&s), &m.shapes(&r), &freqs);
    let peak = h.iter().map(|v| v.norm()).fold(0.0, f64::max);
    let uniform = {
        let mut u = m.clone();
        u.modes.iter_mut().for_each(|md| md.delta = 6.91 / 0.4);
        u.transfer(&u.shapes(&s), &u.shapes(&r), &freqs).iter().map(|v| v.norm()).fold(0.0, f64::max)
    };
    assert!(peak > uniform * 1.15, "{peak} vs {uniform}");
}

#[test]
fn symmetric_pair_cancels_odd_width_modes() {
    // Two speakers mirrored about the room's centre line, mic on the centre line: the first
    // width mode (1,0,0) is antisymmetric, so their sum has no peak there; one alone does.
    let r = room();
    let m = ModalModel::new(r, 300.0, 0.6, 343.0);
    let seat = Point3::new(2.0, 3.5, 1.1);
    let l = Point3::new(1.0, 1.0, 1.0);
    let rr = Point3::new(3.0, 1.0, 1.0);
    let f = [343.0 / 8.0];
    let rcv = m.shapes(&seat);
    let one = m.transfer(&m.shapes(&l), &rcv, &f)[0];
    let two = m.transfer(&m.shapes(&rr), &rcv, &f)[0];
    // On the centre line the (1,0,0) shape is 0 at the mic already; move the mic off-centre.
    let seat2 = Point3::new(1.3, 3.5, 1.1);
    let rcv2 = m.shapes(&seat2);
    let a = m.transfer(&m.shapes(&l), &rcv2, &f)[0];
    let b = m.transfer(&m.shapes(&rr), &rcv2, &f)[0];
    // The antisymmetric mode's contributions are equal and opposite.
    let mode_only = |p: &Point3, q: &Point3| (PI * p.x / r.width).cos() * (PI * q.x / r.width).cos();
    assert!((mode_only(&l, &seat2) + mode_only(&rr, &seat2)).abs() < 1e-12);
    assert!((a + b).norm() < a.norm().max(b.norm()), "{a} {b}");
    assert!(one.norm().is_finite() && two.norm().is_finite());
}

#[test]
fn far_field_level_is_near_one_over_r_above_the_modes() {
    // Well damped, at ~200 Hz the modal sum's power averaged over a band should be within a
    // few dB of the direct sound plus the diffuse field, not wildly off: a scale check.
    let r = RoomDims::new(5.0, 6.0, 2.6);
    let m = ModalModel::new(r, 700.0, 0.4, 343.0);
    let src = Point3::new(1.5, 1.0, 1.0);
    let rcv = Point3::new(2.5, 3.5, 1.1);
    let freqs = log_grid(150.0, 250.0, 200);
    let h = m.transfer(&m.shapes(&src), &m.shapes(&rcv), &freqs);
    let p = h.iter().map(|v| v.norm_sqr()).sum::<f64>() / h.len() as f64;
    let direct = 1.0 / src.dist(&rcv).powi(2);
    // Reverberant field (omni, Sabine): 16π / (S·α / (1 − α)) on this normalisation.
    let alpha = 0.161 * r.volume() / (r.surface() * 0.4);
    let rev = 16.0 * PI * (1.0 - alpha) / (r.surface() * alpha);
    // One source/receiver pair varies by a few dB around the statistical mean (and the
    // truncated sum runs ~3 dB low on average), so this only guards the scale.
    let ratio_db = 10.0 * (p / (direct + rev)).log10();
    assert!(ratio_db.abs() < 7.0, "{ratio_db}");
}

#[test]
fn slanted_room_geometry_reciprocity_and_fit() {
    let r = RoomDims::slanted(4.2, 5.5, 1.8, 3.4, SlopeWall::Back);
    assert!(r.is_valid() && !r.is_flat());
    assert!((r.volume() - 4.2 * 5.5 * 2.6).abs() < 1e-9);
    assert!((r.ceiling_height_at(2.0, 0.0) - 1.8).abs() < 1e-9);
    assert!((r.ceiling_height_at(2.0, 5.5) - 3.4).abs() < 1e-9);
    assert!((r.ceiling_height_at(2.0, 2.75) - 2.6).abs() < 1e-9);

    // Reciprocity: G(s, r) == G(r, s).
    let truth = ModalModel::new(r, 320.0, 0.5, 343.0);
    let s = Point3::new(1.1, 1.0, 1.0);
    let l = Point3::new(2.1, 3.4, 1.1);
    let freqs = log_grid(25.0, 220.0, 60);
    let h_sr = truth.transfer(&truth.shapes(&s), &truth.shapes(&l), &freqs);
    let h_rs = truth.transfer(&truth.shapes(&l), &truth.shapes(&s), &freqs);
    for (a, b) in h_sr.iter().zip(&h_rs) {
        assert!((a - b).norm() < 1e-12);
    }

    // Far-field scale check for slanted room.
    let p = h_sr.iter().skip(40).map(|v| v.norm_sqr()).sum::<f64>() / 20.0;
    let direct = 1.0 / s.dist(&l).powi(2);
    let alpha = 0.161 * r.volume() / (r.surface() * 0.5);
    let rev = 16.0 * PI * (1.0 - alpha) / (r.surface() * alpha);
    let ratio_db = 10.0 * (p / (direct + rev)).log10();
    assert!(ratio_db.abs() < 8.0, "slanted level scale off: {ratio_db:.1} dB");

    // Fit recovers RT60 and fits the slanted room far better than a flat box of the same volume.
    let mut speakers = BTreeMap::new();
    speakers.insert(0, Point3::new(1.1, 1.0, 1.0));
    speakers.insert(1, Point3::new(3.1, 1.0, 1.0));
    let geom = Geometry { room: r, listener: l, speakers };
    let bg = crate::insights::bass_grid();
    let fine = fine_grid();
    let truth_hi = ModalModel::new(r, 450.0, 0.5, 343.0);
    let rcv = truth_hi.shapes(&geom.listener);
    let measured: BTreeMap<usize, Vec<f64>> = geom
        .speakers
        .iter()
        .map(|(ch, pos)| {
            let h = truth_hi.transfer(&truth_hi.shapes(pos), &rcv, &fine);
            let pw: Vec<f64> = h.iter().map(|v| v.norm_sqr()).collect();
            (*ch, smooth_log(&fine, &pw, &bg, 6.0))
        })
        .collect();
    let fit_slanted = fit(&geom, &bg, &measured, 343.0).unwrap();
    assert!((fit_slanted.model.rt60_s - 0.5).abs() < 0.11, "{}", fit_slanted.model.rt60_s);
    assert!(fit_slanted.residual_db < 0.8, "{}", fit_slanted.residual_db);

    let flat_geom = Geometry { room: RoomDims::new(4.2, 5.5, 2.6), ..geom };
    let fit_flat = fit(&flat_geom, &bg, &measured, 343.0).unwrap();
    assert!(
        fit_slanted.residual_db < fit_flat.residual_db,
        "slanted {:.2} vs flat {:.2}",
        fit_slanted.residual_db,
        fit_flat.residual_db
    );
}

#[test]
fn gable_room_geometry_and_old_json_compat() {
    // Existing JSON without `ceiling` deserialises as Flat.
    let old: RoomDims = serde_json::from_str(r#"{"width":4.5,"length":6.0,"height":2.6}"#).unwrap();
    assert_eq!(old, RoomDims::new(4.5, 6.0, 2.6));

    let g = RoomDims::gable(4.4, 5.6, 1.5, 3.3, RidgeAxis::FrontToBack);
    assert!((g.ceiling_height_at(0.0, 2.0) - 1.5).abs() < 1e-9);
    assert!((g.ceiling_height_at(2.2, 2.0) - 3.3).abs() < 1e-9);
    assert!((g.ceiling_height_at(4.4, 2.0) - 1.5).abs() < 1e-9);
    assert!((g.volume() - 4.4 * 5.6 * 2.4).abs() < 1e-9);
    // Clamping respects low eave.
    let clamped = g.clamp(Point3::new(0.2, 2.0, 2.5), 0.1);
    assert!(clamped.z <= g.ceiling_height_at(clamped.x, clamped.y) - 0.09);

    let json = serde_json::to_string(&g).unwrap();
    let back: RoomDims = serde_json::from_str(&json).unwrap();
    assert_eq!(back, g);
}

#[test]
fn fit_recovers_its_own_model_and_maps() {
    let r = RoomDims::new(4.2, 5.5, 2.5);
    let mut speakers = BTreeMap::new();
    speakers.insert(0, Point3::new(1.1, 1.0, 1.0));
    speakers.insert(1, Point3::new(3.1, 1.0, 1.0));
    let geom = Geometry { room: r, listener: Point3::new(2.1, 3.4, 1.1), speakers };
    let truth = ModalModel::new(r, 450.0, 0.5, 343.0);
    let bg = crate::insights::bass_grid();
    let fine = fine_grid();
    let rcv = truth.shapes(&geom.listener);
    let measured: BTreeMap<usize, Vec<f64>> = geom
        .speakers
        .iter()
        .map(|(ch, p)| {
            let h = truth.transfer(&truth.shapes(p), &rcv, &fine);
            // A sealed speaker roll-off as the "source" part the fit must absorb.
            let pw: Vec<f64> = h.iter().zip(&fine).map(|(v, f)| v.norm_sqr() / (1.0 + (45.0 / f).powi(4))).collect();
            (*ch, smooth_log(&fine, &pw, &bg, 6.0))
        })
        .collect();
    let fit = fit(&geom, &bg, &measured, 343.0).unwrap();
    assert!((fit.model.rt60_s - 0.5).abs() < 0.11, "{}", fit.model.rt60_s);
    assert!(fit.residual_db < 1.0, "{}", fit.residual_db);
    let members: Vec<PredictMember> = geom
        .speakers
        .iter()
        .map(|(ch, p)| PredictMember { channel: *ch, pos: *p, cfg: MemberCfg::default() })
        .collect();
    let points = [geom.listener];
    let req = MapRequest {
        members: &members,
        moving: 0,
        mirror: Some(1),
        points: &points,
        plan: EqPlan::None,
        band: (35.0, 200.0),
        resolution: 4.0,
        front_only: true,
    };
    let map = bass_map(&fit, &req);
    assert_eq!(map.rough_db.len(), map.nx * map.ny);
    assert!(map.rough_db.iter().any(|v| v.is_finite()));
    assert!(map.rough_db.iter().any(|v| v.is_nan()));
    if let Some(s) = map.suggestion {
        assert!(s.predicted_db < map.current_db);
        assert!((s.dx_m.powi(2) + s.dy_m.powi(2)).sqrt() <= NEAR_M + 1e-9);
    }
    assert_eq!(geom.stereo_angle_deg(0, 1).map(|a| a.round()), Some(45.0));
    assert_eq!(describe_move(-0.3, 0.1), "10 cm away from the front wall and 30 cm toward the left wall");
    assert!((speed_of_sound(20.0) - 343.2).abs() < 0.2);
}

#[test]
fn slope_angle_and_inverse_round_trip() {
    let flat = RoomDims::new(4.5, 6.0, 2.6);
    assert_eq!(flat.slope_run(), 0.0);
    assert_eq!(flat.slope_angle_deg(), 0.0);
    assert!(flat.with_slope_angle_deg(20.0, 10.0).is_none());

    // 45° slanted ceiling over 4.0 m width: 1.5 m → 5.5 m.
    let sl = RoomDims::slanted(4.0, 6.0, 1.5, 5.5, SlopeWall::Right);
    assert!((sl.slope_run() - 4.0).abs() < 1e-12);
    assert!((sl.slope_span() - 4.0).abs() < 1e-12);
    assert!((sl.slope_angle_deg() - 45.0).abs() < 1e-9);
    let sl30 = sl.with_slope_angle_deg(30.0, 10.0).unwrap();
    assert!((sl30.min_height() - 1.5).abs() < 1e-9);
    assert!((sl30.slope_angle_deg() - 30.0).abs() < 1e-9);

    // Symmetric gable: ridge FrontToBack in 4.0 m wide room → half-run 2.0 m.
    let gb = RoomDims::gable(4.0, 6.0, 1.8, 3.8, RidgeAxis::FrontToBack);
    assert!((gb.slope_run() - 2.0).abs() < 1e-12);
    assert!((gb.slope_span() - 4.0).abs() < 1e-12);
    assert!((gb.slope_angle_deg() - 45.0).abs() < 1e-9);
    let gb25 = gb.with_slope_angle_deg(25.0, 10.0).unwrap();
    assert!((gb25.min_height() - 1.8).abs() < 1e-9);
    assert!((gb25.slope_angle_deg() - 25.0).abs() < 1e-9);

    // Out-of-range angles rejected; steep angles clamped to max_height.
    assert!(gb.with_slope_angle_deg(-5.0, 10.0).is_none());
    assert!(gb.with_slope_angle_deg(80.0, 10.0).is_none());
    let steep = sl.with_slope_angle_deg(70.0, 10.0).unwrap();
    assert!((steep.max_height() - 10.0).abs() < 1e-9);
}

#[test]
fn l_u_and_double_gable_geometry_reciprocity_and_fit() {
    // 1. Geometry & JSON round-trip / backward compatibility.
    let old: RoomDims = serde_json::from_str(r#"{"width":4.5,"length":6.0,"height":2.6}"#).unwrap();
    assert_eq!(old.footprint, Footprint::Rectangle);
    assert!(old.is_rectangular());

    let l_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 2.0,
        cut_length: 2.5,
    });
    assert!((l_room.floor_area() - (30.0 - 5.0)).abs() < 1e-9);
    assert!((l_room.volume() - 25.0 * 2.6).abs() < 1e-9);
    assert!(l_room.contains_xy(1.5, 4.5));
    assert!(!l_room.contains_xy(4.0, 4.5));
    assert!(l_room.segment_blocked_2d(2.2, 5.5, 4.5, 2.8));
    assert!(!l_room.segment_blocked_2d(1.5, 5.0, 1.5, 1.0));
    assert_eq!(l_room.inner_corners(), vec![[3.0, 3.5]]);
    let clamped = l_room.clamp(Point3::new(4.5, 5.0, 1.0), 0.1);
    assert!(l_room.contains_xy(clamped.x, clamped.y));

    let u_room = RoomDims::new(6.0, 5.0, 2.6).with_footprint(Footprint::UShape {
        side: SlopeWall::Back,
        notch_width: 2.0,
        notch_depth: 2.0,
        notch_offset: 0.0,
    });
    assert!((u_room.floor_area() - (30.0 - 4.0)).abs() < 1e-9);
    assert!(!u_room.contains_xy(3.0, 4.0));
    assert!(u_room.contains_xy(1.0, 4.0));
    assert!(u_room.contains_xy(5.0, 4.0));
    assert_eq!(u_room.inner_corners().len(), 2);

    // 4-sided DoubleGable (Attic): eave 1.4 m, flat top 2.8 m, slope_run 1.4 m -> 45° pitch!
    let attic = RoomDims::double_gable(5.0, 6.0, 1.4, 2.8, 1.4);
    assert!((attic.slope_angle_deg() - 45.0).abs() < 1e-9);
    assert!((attic.ceiling_height_at(0.0, 3.0) - 1.4).abs() < 1e-9);
    assert!((attic.ceiling_height_at(2.5, 0.0) - 1.4).abs() < 1e-9);
    assert!((attic.ceiling_height_at(2.5, 3.0) - 2.8).abs() < 1e-9);
    assert!((attic.ceiling_height_at(0.7, 3.0) - 2.1).abs() < 1e-9);
    assert!((attic.ceiling_height_at(2.5, 0.7) - 2.1).abs() < 1e-9);
    let attic30 = attic.with_slope_angle_deg(30.0, 10.0).unwrap();
    assert!((attic30.slope_angle_deg() - 30.0).abs() < 1e-6);
    let attic_r = attic.with_double_gable_run(1.0).unwrap();
    assert!((attic_r.slope_run() - 1.0).abs() < 1e-9);

    let combo = attic.with_footprint(l_room.footprint);
    let json = serde_json::to_string(&combo).unwrap();
    let back: RoomDims = serde_json::from_str(&json).unwrap();
    assert_eq!(back, combo);

    // 2. Exact acoustic reciprocity G(s, r, f) == G(r, s, f) for all new modal branches.
    let freqs = [35.0, 58.0, 92.0, 145.0];
    for (label, r, p1, p2) in [
        ("L-shape flat", l_room, Point3::new(1.1, 1.2, 1.0), Point3::new(1.4, 4.6, 1.1)),
        ("U-shape flat", u_room, Point3::new(1.0, 4.1, 1.0), Point3::new(4.9, 3.9, 1.1)),
        ("DoubleGable rect", attic, Point3::new(1.3, 1.4, 1.0), Point3::new(3.2, 4.1, 1.2)),
        ("L-shape + DoubleGable", combo, Point3::new(1.2, 1.3, 1.0), Point3::new(1.6, 4.4, 1.1)),
    ] {
        let model = ModalModel::new(r, 220.0, 0.45, 343.0);
        let s1 = model.shapes(&p1);
        let s2 = model.shapes(&p2);
        let h12 = model.transfer(&s1, &s2, &freqs);
        let h21 = model.transfer(&s2, &s1, &freqs);
        for (a, b) in h12.iter().zip(&h21) {
            assert!((*a - *b).norm() < 1e-10, "{label}: reciprocity mismatch {a:?} vs {b:?}");
            assert!(a.re.is_finite() && a.im.is_finite());
        }
    }

    // 3. Measure-tab fit() and bass_map() work accurately on L-shape and DoubleGable rooms.
    for r in [l_room, attic] {
        let mut speakers = BTreeMap::new();
        speakers.insert(0, Point3::new(1.1, 1.0, 1.0));
        speakers.insert(1, Point3::new(2.6, 1.0, 1.0));
        let geom = Geometry { room: r, listener: Point3::new(1.8, 2.8, 1.1), speakers };
        let truth = ModalModel::new(r, 260.0, 0.45, 343.0);
        let bg = crate::insights::bass_grid();
        let fine = fine_grid();
        let rcv = truth.shapes(&geom.listener);
        let measured: BTreeMap<usize, Vec<f64>> = geom
            .speakers
            .iter()
            .map(|(ch, p)| {
                let h = truth.transfer(&truth.shapes(p), &rcv, &fine);
                let pw: Vec<f64> =
                    h.iter().zip(&fine).map(|(v, f)| v.norm_sqr() / (1.0 + (45.0 / f).powi(4))).collect();
                (*ch, smooth_log(&fine, &pw, &bg, 6.0))
            })
            .collect();
        let fitted = fit(&geom, &bg, &measured, 343.0).unwrap();
        assert!(fitted.residual_db < 1.2, "{r:?} residual {}", fitted.residual_db);
        let members: Vec<PredictMember> = geom
            .speakers
            .iter()
            .map(|(ch, p)| PredictMember { channel: *ch, pos: *p, cfg: MemberCfg::default() })
            .collect();
        let points = [geom.listener];
        let map = bass_map(
            &fitted,
            &MapRequest {
                members: &members,
                moving: 0,
                mirror: None,
                points: &points,
                plan: EqPlan::None,
                band: (35.0, 180.0),
                resolution: 3.0,
                front_only: false,
            },
        );
        assert!(map.rough_db.iter().any(|v| v.is_finite()));
        if !r.is_rectangular() {
            // Bottom-right corner of L-shape is inside the cutout -> NaN.
            assert!(map.rough_db[map.rough_db.len() - 1].is_nan());
        }
    }
}

#[test]
fn stereo_angle_deg_handles_all_facings_without_branch_cut() {
    let room = RoomDims::new(6.0, 6.0, 2.6);
    let seat = Point3::new(3.0, 3.0, 1.1);
    let d = 2.0;
    let half = 30.0_f64.to_radians();
    for (label, fx, fy) in [
        ("front", 0.0, -1.0),
        ("back", 0.0, 1.0),
        ("left", -1.0, 0.0),
        ("right", 1.0, 0.0),
        ("diag_back_right", std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2),
    ] {
        let (lx, ly) = (fy, -fx); // perpendicular left vector
        let l = Point3::new(
            seat.x + d * (fx * half.cos() + lx * half.sin()),
            seat.y + d * (fy * half.cos() + ly * half.sin()),
            1.0,
        );
        let r = Point3::new(
            seat.x + d * (fx * half.cos() - lx * half.sin()),
            seat.y + d * (fy * half.cos() - ly * half.sin()),
            1.0,
        );
        let mut speakers = BTreeMap::new();
        speakers.insert(0, l);
        speakers.insert(1, r);
        let geom = Geometry { room, listener: seat, speakers };
        let ang = geom.stereo_angle_deg(0, 1).unwrap();
        assert!((ang - 60.0).abs() < 1e-6, "{label}: expected 60°, got {ang}°");
    }
}

#[test]
fn double_gable_subrect_volume_and_area_are_exact_across_45_deg_hip_crease() {
    let attic = RoomDims::double_gable(5.0, 6.0, 1.2, 3.0, 1.8);
    let (full_v, full_s) = attic.integrate_ceiling_over_rect([0.0, 0.0, attic.width, attic.length]);
    // Partitioning [0, W] × [0, L] across sub-rectangles that cut right through the 45° hip
    // diagonals must sum to the analytic full-room volume and ceiling area to machine precision.
    let xs = [0.0, 1.1, 2.5, 3.9, 5.0];
    let ys = [0.0, 1.3, 3.0, 4.4, 6.0];
    let (mut sum_v, mut sum_s) = (0.0, 0.0);
    for wx in xs.windows(2) {
        for wy in ys.windows(2) {
            let (v, s) = attic.integrate_ceiling_over_rect([wx[0], wy[0], wx[1], wy[1]]);
            sum_v += v;
            sum_s += s;
        }
    }
    assert!((sum_v - full_v).abs() < 1e-11, "sum_v={sum_v} vs full_v={full_v}");
    assert!((sum_s - full_s).abs() < 1e-11, "sum_s={sum_s} vs full_s={full_s}");
}

#[test]
fn angled_bay_outline_area_walls_and_paths() {
    // 4.5 × 6.0 m main room with a back bay: 2.4 m opening, 1.4 m front pane, 0.6 m deep.
    let room = RoomDims::new(4.5, 6.6, 2.5).with_bay(Some(Bay::new(SlopeWall::Back)));
    assert!(room.is_valid() && !room.is_rectangular());
    assert_eq!(room.main_box(), [0.0, 0.0, 4.5, 6.0]);
    let q = room.bay_outline().unwrap();
    let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
    assert!(
        close(q[0], [1.05, 6.0]) && close(q[1], [1.55, 6.6]) && close(q[2], [2.95, 6.6]) && close(q[3], [3.45, 6.0])
    );
    assert!((Bay::new(SlopeWall::Back).side_angle_deg() - (0.6f64).atan2(0.5).to_degrees()).abs() < 1e-9);
    // Main room plus a trapezoid.
    let area = 4.5 * 6.0 + 0.5 * (2.4 + 1.4) * 0.6;
    assert!((room.floor_area() - area).abs() < 1e-9, "{}", room.floor_area());
    assert!((room.volume() - area * 2.5).abs() < 1e-6, "{}", room.volume());
    // Eight walls, three of them glass, two of those at an angle.
    let segs = room.wall_segments();
    assert_eq!(segs.len(), 8);
    assert_eq!(segs.iter().filter(|s| s.bay).count(), 3);
    assert_eq!(segs.iter().filter(|s| s.bay && !s.is_axis()).count(), 2);
    let perim: f64 = segs.iter().map(|s| s.len()).sum();
    let side = 0.5f64.hypot(0.6);
    assert!((perim - (2.0 * 4.5 + 2.0 * 6.0 - 2.4 + 1.4 + 2.0 * side)).abs() < 1e-9);
    // Inside: the main room and the bay; outside: beside the bay.
    assert!(room.contains_xy(2.25, 6.5) && room.contains_xy(1.2, 6.1) && room.contains_xy(2.0, 3.0));
    assert!(!room.contains_xy(0.5, 6.3) && !room.contains_xy(1.1, 6.5) && !room.contains_xy(4.0, 6.3));
    // Into the bay is clear; across the corner beside it is not.
    assert!(!room.segment_blocked_2d(2.25, 3.0, 2.25, 6.5));
    assert!(room.contains_xy(1.7, 6.55) && room.segment_blocked_2d(0.3, 5.9, 1.7, 6.55));
    assert!(!room.segment_blocked_2d(0.5, 6.0, 4.0, 6.0));
    // Two re-entrant corners, where the side panes leave the wall.
    let corners = room.inner_corners();
    assert_eq!(corners.len(), 2);
    assert!(corners.iter().any(|&c| close(c, q[0])) && corners.iter().any(|&c| close(c, q[3])));
    // A ray up the middle hits the front pane.
    let (t, seg) = room.ray_hit_wall_2d(2.25, 3.0, 0.0, 1.0).unwrap();
    assert!((t - 3.6).abs() < 1e-9 && seg.bay && seg.is_axis());
    // Things stay inside.
    let p = room.clamp(Point3::new(0.4, 6.4, 1.0), 0.05);
    assert!(room.contains_xy(p.x, p.y));
}

#[test]
fn bay_beside_a_cutout_and_on_every_wall() {
    // Back-right L cutout and a back bay: the bay stays on the stretch of back wall left of it.
    let room = RoomDims::new(5.0, 6.6, 2.5)
        .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2.0, cut_length: 2.0 })
        .with_bay(Some(Bay { opening: 2.0, front: 1.0, depth: 0.6, ..Bay::new(SlopeWall::Back) }));
    assert!(room.is_valid());
    assert_eq!(room.cutout_rect(), Some([3.0, 4.0, 5.0, 6.0]));
    let q = room.bay_outline().unwrap();
    assert!(q[0][0] >= 0.05 - 1e-9 && q[3][0] <= 3.0 - 0.05 + 1e-9, "{q:?}");
    let area = 5.0 * 6.0 - 4.0 + 0.5 * (2.0 + 1.0) * 0.6;
    assert!((room.floor_area() - area).abs() < 1e-9);
    assert!((room.volume() - area * 2.5).abs() < 1e-6);
    assert_eq!(room.inner_corners().len(), 3);
    // On every wall, the outline closes and the area adds up.
    for wall in SlopeWall::ALL {
        let r = RoomDims::new(5.6, 5.6, 2.5).with_bay(Some(Bay { offset: 0.4, ..Bay::new(wall) }));
        let area = 5.6 * 5.0 + 0.5 * (2.4 + 1.4) * 0.6;
        assert!((r.floor_area() - area).abs() < 1e-9, "{wall:?}");
        assert_eq!(r.wall_segments().iter().filter(|s| s.bay).count(), 3, "{wall:?}");
        let q = r.bay_outline().unwrap();
        let mid = [0.25 * (q[0][0] + q[1][0] + q[2][0] + q[3][0]), 0.25 * (q[0][1] + q[1][1] + q[2][1] + q[3][1])];
        assert!(r.contains_xy(mid[0], mid[1]), "{wall:?}");
    }
    // A bay too deep for the room is pulled back to leave 1 m of main room.
    let deep = RoomDims::new(4.0, 2.0, 2.5).with_bay(Some(Bay { depth: 3.0, ..Bay::new(SlopeWall::Back) }));
    assert!((deep.normalized().bay.unwrap().depth - 1.0).abs() < 1e-9);
}

#[test]
fn bay_survives_json_and_old_files_have_none() {
    let room = RoomDims::new(4.5, 6.6, 2.5).with_bay(Some(Bay::new(SlopeWall::Back)));
    let json = serde_json::to_string(&room).unwrap();
    let back: RoomDims = serde_json::from_str(&json).unwrap();
    assert_eq!(back, room);
    let old: RoomDims = serde_json::from_str(r#"{"width":4.5,"length":6.0,"height":2.5}"#).unwrap();
    assert!(old.bay.is_none() && old.is_rectangular());
    let sparse: RoomDims = serde_json::from_str(
        r#"{"width":4.5,"length":6.6,"height":2.5,"bay":{"wall":"Back","opening":2.4,"front":1.4,"depth":0.6}}"#,
    )
    .unwrap();
    let b = sparse.bay.unwrap();
    assert!((b.head_gap - Bay::DEFAULT_HEAD_GAP_M).abs() < 1e-12 && b.glass.sill == 0.0);
}

#[test]
fn bay_room_bass_modes_come_from_the_floor_mesh() {
    let main = RoomDims::new(4.5, 6.0, 2.5);
    let bay = RoomDims::new(4.5, 6.6, 2.5).with_bay(Some(Bay::new(SlopeWall::Back)));
    let m_main = ModalModel::new(main, 200.0, 0.4, 343.0);
    let m_bay = ModalModel::new(bay, 200.0, 0.4, 343.0);
    assert!(m_bay.mode_count() > 0);
    // The lowest mode along the length drops a little: the room is longer through the bay.
    let low = |m: &ModalModel| m.modes.iter().map(|m| m.omega).filter(|&w| w > 1.0).fold(f64::INFINITY, f64::min);
    let (f_main, f_bay) = (low(&m_main) / (2.0 * PI), low(&m_bay) / (2.0 * PI));
    assert!(f_bay < f_main && f_bay > 343.0 / (2.0 * 6.6) - 0.5, "{f_main} {f_bay}");
}

/// A room with `bay` whose main room is `main` (the bounding box grows by the bay's depth).
fn with_bay_on(main: RoomDims, bay: Bay) -> RoomDims {
    let [dw, dl] = bay_xy(bay.wall, 0.0, bay.depth);
    RoomDims { width: main.width + dw, length: main.length + dl, bay: Some(bay), ..main }
}

/// Checks that the stored bay of `room` describes the outline it builds, that normalizing
/// again changes nothing and that the floor is the main room plus the bay's trapezoid.
fn assert_bay_matches_outline(room: RoomDims) {
    let r = room.normalized();
    assert_eq!(r.normalized(), r, "{room:?}");
    let b = r.bay.unwrap();
    let q = r.bay_outline().unwrap_or_else(|| panic!("no outline: {room:?}"));
    let along = |p: [f64; 2]| bay_xy(b.wall, p[0], p[1])[0];
    let (lo, hi, _, _) = r.bay_wall_line(&b);
    assert!((along(q[3]) - along(q[0]) - b.opening).abs() < 1e-9, "{room:?} {q:?}");
    assert!((along(q[2]) - along(q[1]) - b.front).abs() < 1e-9, "{room:?} {q:?}");
    assert!((0.5 * (along(q[0]) + along(q[3])) - 0.5 * (lo + hi) - b.offset).abs() < 1e-9, "{room:?}");
    let side = (along(q[1]) - along(q[0])).abs();
    assert!((b.depth.atan2(side).to_degrees() - b.side_angle_deg()).abs() < 1e-6, "{room:?}");
    let main = r.main_room().0.floor_area();
    let area = main + 0.5 * (b.opening + b.front) * b.depth;
    assert!((r.floor_area() - area).abs() < 1e-6, "{room:?} {} {area}", r.floor_area());
    assert!(r.volume().is_finite() && r.wall_segments().iter().filter(|s| s.bay).count() == 3, "{room:?}");
}

#[test]
fn bay_beside_a_cutout_that_nearly_fills_its_wall_does_not_panic() {
    // 3 × 3 m main room with a U notch on the bay's wall: neither stretch beside the notch
    // holds the default opening.
    for wall in SlopeWall::ALL {
        let notch = Footprint::UShape { side: wall, notch_width: 1.2, notch_depth: 1.0, notch_offset: 0.5 };
        let room = with_bay_on(RoomDims::new(3.0, 3.0, 2.5).with_footprint(notch), Bay::new(wall)).normalized();
        assert!(room.is_valid(), "{wall:?}");
        assert_bay_matches_outline(room);
        let q = room.bay_outline().unwrap();
        let mid = [0.25 * (q[0][0] + q[1][0] + q[2][0] + q[3][0]), 0.25 * (q[0][1] + q[1][1] + q[2][1] + q[3][1])];
        assert!(room.contains_xy(mid[0], mid[1]), "{wall:?}");
    }
    // L cutout beside a right bay whose opening fills the 4.5 m of wall left beside it.
    let l_room = RoomDims::new(5.0, 6.5, 2.6)
        .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 1.8, cut_length: 2.0 })
        .with_bay(Some(Bay { opening: 4.45, front: 3.0, depth: 0.6, ..Bay::new(SlopeWall::Right) }));
    assert_bay_matches_outline(l_room);
    assert!((l_room.normalized().bay.unwrap().opening - 4.4).abs() < 1e-9);
    // U notch on the front wall, front bay pushed to the left end.
    let u_room = RoomDims::new(5.6, 6.2, 2.5)
        .with_footprint(Footprint::UShape {
            side: SlopeWall::Front,
            notch_width: 1.6,
            notch_depth: 1.0,
            notch_offset: -1.0,
        })
        .with_bay(Some(Bay { offset: -3.0, ..Bay::new(SlopeWall::Front) }));
    assert_bay_matches_outline(u_room);
    // Every wall, cutout and size of opening and offset.
    let mut shapes = vec![Footprint::Rectangle];
    for corner in CutoutCorner::ALL {
        shapes.push(Footprint::LShape { corner, cut_width: 1.8, cut_length: 2.0 });
    }
    for side in SlopeWall::ALL {
        for notch_offset in [-0.7, 0.0, 0.7] {
            shapes.push(Footprint::UShape { side, notch_width: 1.4, notch_depth: 1.2, notch_offset });
        }
    }
    for wall in SlopeWall::ALL {
        for &shape in &shapes {
            for opening in [0.6, 1.5, 2.4, 3.9, 4.45, 20.0] {
                for offset in [-3.0, -1.0, -0.4, 0.0, 0.4, 1.0, 3.0] {
                    let bay = Bay { opening, offset, front: 0.6 * opening, ..Bay::new(wall) };
                    let main = RoomDims::gable(4.6, 5.2, 2.2, 3.4, RidgeAxis::FrontToBack).with_footprint(shape);
                    assert_bay_matches_outline(with_bay_on(main, bay));
                }
            }
        }
    }
}

/// Ceiling height at `(x, y)` integrated along `seg` with the midpoint rule, m².
fn numeric_wall_area(room: &RoomDims, seg: WallSegment) -> f64 {
    let n = 20_000;
    let (dx, dy) = (seg.x1 - seg.x0, seg.y1 - seg.y0);
    let sum: f64 = (0..n)
        .map(|i| {
            let t = (i as f64 + 0.5) / n as f64;
            room.ceiling_height_at(seg.x0 + t * dx, seg.y0 + t * dy)
        })
        .sum();
    sum / n as f64 * seg.len()
}

#[test]
fn bay_keeps_the_main_room_ceiling_and_has_a_flat_one_of_its_own() {
    let main_rooms = [
        RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Back),
        RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Front),
        RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Left),
        RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Right),
        RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::FrontToBack),
        RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::LeftToRight),
        RoomDims::double_gable(4.5, 6.0, 2.4, 3.2, 1.0),
    ];
    for main in main_rooms {
        for wall in SlopeWall::ALL {
            let room = with_bay_on(main, Bay { offset: 0.3, ..Bay::new(wall) });
            let [ox, oy, mx1, my1] = room.main_box();
            assert!((mx1 - ox - 4.5).abs() < 1e-12 && (my1 - oy - 6.0).abs() < 1e-12);
            // Over the main room (its walls, corners and centre included) nothing changes.
            for i in 0..=18 {
                for j in 0..=24 {
                    let (x, y) = (0.25 * i as f64, 0.25 * j as f64);
                    let (h0, h1) = (main.ceiling_height_at(x, y), room.ceiling_height_at(x + ox, y + oy));
                    assert!((h0 - h1).abs() < 1e-12, "{main:?} {wall:?} at ({x}, {y}): {h0} vs {h1}");
                    // (Off the creases, where the slope changes.)
                    let (x, y) = (x.min(4.4) + 0.013, y.min(5.9) + 0.029);
                    let (g0, g1) = (main.ceiling_gradient_at(x, y), room.ceiling_gradient_at(x + ox, y + oy));
                    assert!((g0.0 - g1.0).abs() < 1e-12 && (g0.1 - g1.1).abs() < 1e-12, "{main:?} {wall:?}");
                }
            }
            assert!((room.min_height() - main.min_height()).abs() < 1e-12);
            assert!((room.max_height() - main.max_height()).abs() < 1e-12);
            assert!((room.slope_angle_deg() - main.slope_angle_deg()).abs() < 1e-9, "{main:?} {wall:?}");
            // The bay's ceiling is flat at the lowest height along the opening.
            let q = room.bay_outline().unwrap();
            let lowest = (0..=2000)
                .map(|k| {
                    let t = k as f64 / 2000.0;
                    let (x, y) = (q[0][0] + t * (q[3][0] - q[0][0]), q[0][1] + t * (q[3][1] - q[0][1]));
                    main.ceiling_height_at(x - ox, y - oy)
                })
                .fold(f64::INFINITY, f64::min);
            for (u, v) in [(0.5, 0.1), (0.5, 0.5), (0.3, 0.9), (0.7, 0.95)] {
                // A point `u` of the way along the opening and `v` of the way to the front.
                let a = [q[0][0] + u * (q[3][0] - q[0][0]), q[0][1] + u * (q[3][1] - q[0][1])];
                let f = [q[1][0] + u * (q[2][0] - q[1][0]), q[1][1] + u * (q[2][1] - q[1][1])];
                let (x, y) = (a[0] + v * (f[0] - a[0]), a[1] + v * (f[1] - a[1]));
                assert!(room.contains_xy(x, y));
                assert!((room.ceiling_height_at(x, y) - lowest).abs() < 1e-9, "{main:?} {wall:?}");
                assert_eq!(room.ceiling_gradient_at(x, y), (0.0, 0.0));
            }
            // Volume: the main room's plus the bay's floor times its height (checked on a grid).
            let bay_area = room.floor_area() - main.floor_area();
            assert!((room.volume() - (main.volume() + lowest * bay_area)).abs() < 1e-6, "{main:?} {wall:?}");
            let step = 0.01;
            let (nx, ny) = ((room.width / step).round() as usize, (room.length / step).round() as usize);
            let mut vol = 0.0;
            for i in 0..nx {
                for j in 0..ny {
                    let (x, y) = ((i as f64 + 0.5) * step, (j as f64 + 0.5) * step);
                    if room.contains_xy(x, y) {
                        vol += room.ceiling_height_at(x, y) * step * step;
                    }
                }
            }
            assert!((vol - room.volume()).abs() < 0.05, "{main:?} {wall:?}: {vol} vs {}", room.volume());
            // Wall areas, the bay's panes included, match the ceiling along each wall.
            for seg in room.wall_segments() {
                let (a, n) = (room.wall_segment_area(seg), numeric_wall_area(&room, seg));
                assert!((a - n).abs() < 1e-5 * seg.len().max(1.0), "{main:?} {wall:?} {seg:?}: {a} vs {n}");
            }
            // The ceiling's area is the main room's, the bay's and the face above the opening.
            let header = room.bay_header().map_or(0.0, |(seg, h)| room.wall_segment_area(seg) - h * seg.len());
            let ceiling = main.ceiling_area() + bay_area + header;
            assert!((room.ceiling_area() - ceiling).abs() < 1e-9, "{main:?} {wall:?}");
            // The lowest ceiling over a rectangle across the opening.
            let a = [0.5 * (q[0][0] + q[3][0]), 0.5 * (q[0][1] + q[3][1])];
            let (x0, y0, x1, y1) = (a[0] - 0.3, a[1] - 0.3, a[0] + 0.3, a[1] + 0.3);
            let mut lowest_here = f64::INFINITY;
            for i in 0..=60 {
                for j in 0..=60 {
                    let (x, y) = (x0 + 0.01 * i as f64, y0 + 0.01 * j as f64);
                    if room.contains_xy(x, y) {
                        lowest_here = lowest_here.min(room.ceiling_height_at(x, y));
                    }
                }
            }
            let got = room.min_ceiling_over_rect(x0, y0, x1, y1);
            assert!((got - lowest_here).abs() < 1e-9, "{main:?} {wall:?}: {got} vs {lowest_here}");
        }
    }
}

#[test]
fn a_rectangle_can_lie_across_a_bay_opening() {
    // Whether the whole rectangle is on the floor (sampled on a 5 cm grid).
    let inside = |room: RoomDims, [x0, y0, x1, y1]: [f64; 4]| {
        let (nx, ny) = (((x1 - x0) / 0.05).ceil() as usize, ((y1 - y0) / 0.05).ceil() as usize);
        (0..=nx).all(|i| {
            (0..=ny).all(|j| {
                let (x, y) = (x0 + (x1 - x0) * i as f64 / nx as f64, y0 + (y1 - y0) * j as f64 / ny as f64);
                room.contains_xy(x, y)
            })
        })
    };
    // A 1.2 m deep box bay in the back wall of a 4.5 x 6.0 m room (x 1.05..3.45, y 6.0..7.2).
    let boxed = with_bay_on(
        RoomDims::new(4.5, 6.0, 2.6),
        Bay { opening: 2.4, front: 2.4, depth: 1.2, ..Bay::new(SlopeWall::Back) },
    );
    assert_eq!(boxed.maximal_rects().len(), 2);
    assert_eq!(boxed.bay_bars(), vec![[1.05, 0.0, 3.45, 7.2]]);
    // A 2.0 x 0.9 m sofa reaching 0.4 m into the bay stays where it is.
    assert_eq!(boxed.clamp_rect(1.25, 5.5, 2.0, 0.9), (1.25, 5.5, 2.0, 0.9));
    // One wider than the bay is moved wholly into the main room (the smaller move).
    let (x, y, w, d) = boxed.clamp_rect(1.0, 5.5, 3.0, 0.9);
    assert!((w, d) == (3.0, 0.9) && (x - 1.0).abs() < 1e-9 && (y - 5.1).abs() < 1e-9, "{x} {y} {w} {d}");
    // One wholly in the main room or wholly in the bay stays where it is.
    assert_eq!(boxed.clamp_rect(0.2, 0.3, 4.0, 1.0), (0.2, 0.3, 4.0, 1.0));
    assert_eq!(boxed.clamp_rect(1.2, 6.2, 2.0, 0.9), (1.2, 6.2, 2.0, 0.9));

    // An angled bay: across the opening within the front pane's width (x 1.55..2.95).
    let angled = with_bay_on(RoomDims::new(4.5, 6.0, 2.6), Bay::new(SlopeWall::Back));
    assert_eq!(angled.clamp_rect(1.6, 5.0, 1.3, 1.5), (1.6, 5.0, 1.3, 1.5));
    // Wider than the front pane: moved until all of it is on the floor.
    let (x, y, w, d) = angled.clamp_rect(1.2, 5.6, 2.0, 0.9);
    assert!((w, d) == (2.0, 0.9) && inside(angled, [x, y, x + w, y + d]), "{x} {y}");

    // On every wall, with and without a cutout in the way, each bar is on the floor and
    // reaches from the front pane into the main room.
    for wall in SlopeWall::ALL {
        let [w, l] = bay_xy(wall, 5.0, 6.0);
        let plain = RoomDims::new(w, l, 2.6);
        let l_cut = |corner| Footprint::LShape { corner, cut_width: 0.45 * w, cut_length: 0.4 * l };
        let rooms = [
            plain,
            plain.with_footprint(l_cut(CutoutCorner::FrontLeft)),
            plain.with_footprint(l_cut(CutoutCorner::BackRight)),
            plain.with_footprint(Footprint::UShape {
                side: wall.opposite(),
                notch_width: 1.0,
                notch_depth: 1.5,
                notch_offset: 0.3,
            }),
        ];
        for main in rooms {
            let room = with_bay_on(main, Bay::new(wall));
            let bars = room.bay_bars();
            assert!(!bars.is_empty(), "{wall:?} {main:?}");
            let [mx0, my0, mx1, my1] = room.main_box();
            for bar in bars {
                assert!(inside(room, bar), "{wall:?} {main:?} {bar:?}");
                // It has floor on both sides of the opening's line.
                let (in_main, in_bay) = match wall {
                    SlopeWall::Front => (bar[3] > my0 + 0.1, bar[1] < my0 - 0.1),
                    SlopeWall::Back => (bar[1] < my1 - 0.1, bar[3] > my1 + 0.1),
                    SlopeWall::Left => (bar[2] > mx0 + 0.1, bar[0] < mx0 - 0.1),
                    SlopeWall::Right => (bar[0] < mx1 - 0.1, bar[2] > mx1 + 0.1),
                };
                assert!(in_main && in_bay, "{wall:?} {main:?} {bar:?}");
            }
        }
    }
    // The U notch opposite the bay's front pane: one bar stops at the notch, two run past it.
    let notched = with_bay_on(
        RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::UShape {
            side: SlopeWall::Front,
            notch_width: 0.6,
            notch_depth: 1.5,
            notch_offset: 0.0,
        }),
        Bay::new(SlopeWall::Back),
    );
    let bars = notched.bay_bars();
    assert_eq!(bars.len(), 3, "{bars:?}");
    assert!(bars.iter().any(|b| (b[1] - 1.5).abs() < 1e-9) && bars.iter().filter(|b| b[1].abs() < 1e-9).count() == 2);
}

#[test]
fn bay_ceiling_planes_and_header_bound_the_room() {
    // Gable ridge running front to back over a back bay: the ceiling is higher over the middle
    // of the opening than at its ends, so there is a face above the opening.
    let room = with_bay_on(RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::FrontToBack), Bay::new(SlopeWall::Back));
    let (seg, h) = room.bay_header().unwrap();
    let q = room.bay_outline().unwrap();
    assert!((h - room.ceiling_height_at(q[1][0], q[1][1])).abs() < 1e-12);
    assert_eq!(seg.normal, [0.0, -1.0]);
    assert!(seg.signed_dist(2.25, 3.0) > 0.0);
    // Every point on the ceiling is on one of its planes, and on_ceiling accepts it.
    let planes = room.ceiling_planes();
    assert_eq!(planes.len(), 3);
    for (x, y) in [(1.0, 1.0), (2.25, 3.0), (4.0, 5.9), (2.25, 6.3), (1.6, 6.5)] {
        let p = [x, y, room.ceiling_height_at(x, y)];
        assert!(planes.iter().any(|pl| pl.signed_dist(p).abs() < 1e-9), "({x}, {y})");
        assert!(room.on_ceiling(&planes, p), "({x}, {y})");
        assert!(!room.on_ceiling(&planes, [x, y, p[2] - 0.1]), "({x}, {y})");
    }
    // No face above the opening when the ceiling is level along it.
    let level = with_bay_on(RoomDims::slanted(4.5, 6.0, 2.4, 3.6, SlopeWall::Back), Bay::new(SlopeWall::Back));
    assert!(level.bay_header().is_none());
    // Under a flat ceiling the bay's ceiling is the main room's plane, listed once.
    let flat = with_bay_on(RoomDims::new(4.5, 6.0, 2.5), Bay::new(SlopeWall::Left));
    assert_eq!(flat.ceiling_planes(), RoomDims::new(4.5, 6.0, 2.5).ceiling_planes());
    assert!(flat.on_ceiling(&flat.ceiling_planes(), [0.3, 3.0, 2.5]));
    // Rooms without a bay are unchanged.
    let plain = RoomDims::gable(4.5, 6.0, 2.4, 3.6, RidgeAxis::FrontToBack);
    assert!(plain.bay_header().is_none() && plain.ceiling_planes().len() == 2);
}

#[test]
fn angled_wall_area_under_a_double_gable_matches_integration() {
    // Angled bay panes under a double gable (the bay's flat ceiling) ...
    let room = RoomDims::double_gable(5.0, 5.0, 2.4, 3.2, 1.5).with_bay(Some(Bay {
        offset: -1.0,
        depth: 1.2,
        front: 0.6,
        ..Bay::new(SlopeWall::Back)
    }));
    for seg in room.wall_segments() {
        let (a, n) = (room.wall_segment_area(seg), numeric_wall_area(&room, seg));
        assert!((a - n).abs() < 1e-5, "{seg:?}: {a} vs {n}");
    }
    // ... and segments at an angle across the hip creases of a room without a bay.
    let attic = RoomDims::double_gable(5.0, 4.0, 2.0, 3.0, 1.2);
    for (x0, y0, x1, y1) in [(0.2, 3.8, 4.7, 0.3), (0.1, 0.4, 3.9, 3.7), (1.0, 0.1, 1.9, 3.9), (4.9, 1.0, 0.3, 2.5)] {
        let seg = WallSegment { x0, y0, x1, y1, normal: [0.0, 0.0], side: SlopeWall::Back, is_inner: true, bay: false };
        let (a, n) = (attic.wall_segment_area(seg), numeric_wall_area(&attic, seg));
        assert!((a - n).abs() < 1e-5, "{seg:?}: {a} vs {n}");
    }
}

#[test]
fn u_shape_notch_offset_and_multi_wall_notches() {
    // Movable single U-notch along Back wall.
    let shifted = RoomDims::new(6.0, 5.0, 2.5)
        .with_notch_on(SlopeWall::Back, Some(WallNotch { width: 1.2, depth: 1.0, offset: 0.9 }))
        .normalized();
    assert!(shifted.is_valid());
    let cut = shifted.cutout_rect().unwrap();
    // Center = 3.0 + 0.9 = 3.9 → x in [3.3, 4.5], y in [4.0, 5.0].
    assert!((cut[0] - 3.3).abs() < 1e-9 && (cut[2] - 4.5).abs() < 1e-9, "{cut:?}");
    assert!(!shifted.contains_xy(3.9, 4.5));
    assert!(shifted.contains_xy(2.0, 4.5));
    assert!((shifted.floor_area() - (30.0 - 1.2)).abs() < 1e-6);

    // Multiple wall notches: Front + Back + Left + Right simultaneously.
    let multi = RoomDims::new(6.0, 6.0, 2.5)
        .with_notch_on(SlopeWall::Front, Some(WallNotch { width: 1.2, depth: 0.9, offset: -0.6 }))
        .with_notch_on(SlopeWall::Back, Some(WallNotch { width: 1.2, depth: 0.9, offset: 0.6 }))
        .with_notch_on(SlopeWall::Left, Some(WallNotch { width: 1.2, depth: 0.9, offset: 0.0 }))
        .with_notch_on(SlopeWall::Right, Some(WallNotch { width: 1.2, depth: 0.9, offset: -0.4 }))
        .normalized();
    assert!(multi.is_valid());
    assert_eq!(multi.cutout_rects().len(), 4);
    assert_eq!(multi.all_notches().iter().filter(|n| n.is_some()).count(), 4);
    let expected_area = 36.0 - 4.0 * (1.2 * 0.9);
    assert!((multi.floor_area() - expected_area).abs() < 1e-5, "{} vs {expected_area}", multi.floor_area());
    assert!((multi.volume() - expected_area * 2.5).abs() < 1e-5);
    // Polygon area matches floor_area.
    let poly = multi.floor_polygon();
    assert_eq!(poly.len(), 20, "4 outer corners + 4×4 notch vertices");
    let poly_area: f64 = 0.5
        * (0..poly.len())
            .map(|i| {
                let [x0, y0] = poly[i];
                let [x1, y1] = poly[(i + 1) % poly.len()];
                x0 * y1 - x1 * y0
            })
            .sum::<f64>()
            .abs();
    assert!((poly_area - expected_area).abs() < 1e-5, "{poly_area} vs {expected_area}");
    // 8 inner corners (2 per notch).
    assert_eq!(multi.inner_corners().len(), 8);
    // Serde round-trip preserves all 4 notches and offsets.
    let json = serde_json::to_string(&multi).unwrap();
    let back: RoomDims = serde_json::from_str(&json).unwrap();
    assert_eq!(back, multi);
}

#[test]
fn multi_wall_bays_and_combined_notches() {
    // Two bays on adjacent walls (Back + Right) + two notches on opposite walls (Front + Left).
    let base = RoomDims::new(6.0, 6.0, 2.6);
    let mut r = base;
    r.length += 0.6;
    r = r.with_bay_on(SlopeWall::Back, Some(Bay::new(SlopeWall::Back)));
    r.width += 0.6;
    r = r.with_bay_on(SlopeWall::Right, Some(Bay { offset: -0.5, ..Bay::new(SlopeWall::Right) }));
    r = r
        .with_notch_on(SlopeWall::Front, Some(WallNotch { width: 1.2, depth: 0.8, offset: 0.4 }))
        .with_notch_on(SlopeWall::Left, Some(WallNotch { width: 1.2, depth: 0.8, offset: -0.3 }))
        .normalized();
    assert!(r.is_valid(), "{r:?}");
    assert_eq!(r.bays().len(), 2);
    assert_eq!(r.bay_outlines().len(), 2);
    assert_eq!(r.cutout_rects().len(), 2);
    // Adjacent bays create a corner void quad in bay_wings in addition to the 4 bay wings.
    assert_eq!(r.bay_wings().len(), 5, "2 bays × 2 wings + 1 back-right corner void");
    // Check points inside each bay and inside the corner void.
    let (_, q_back) = r.bay_outlines().into_iter().find(|(b, _)| b.wall == SlopeWall::Back).unwrap();
    let (_, q_right) = r.bay_outlines().into_iter().find(|(b, _)| b.wall == SlopeWall::Right).unwrap();
    let cx_back = 0.25 * q_back.iter().map(|p| p[0]).sum::<f64>();
    let cy_back = 0.25 * q_back.iter().map(|p| p[1]).sum::<f64>();
    let cx_right = 0.25 * q_right.iter().map(|p| p[0]).sum::<f64>();
    let cy_right = 0.25 * q_right.iter().map(|p| p[1]).sum::<f64>();
    assert!(r.contains_xy(cx_back, cy_back));
    assert!(r.contains_xy(cx_right, cy_right));
    assert!(!r.contains_xy(r.width - 0.1, r.length - 0.1), "back-right corner void is outside room");
    assert_eq!(r.bay_for_point(cx_back, cy_back).unwrap().wall, SlopeWall::Back);
    assert_eq!(r.bay_for_point(cx_right, cy_right).unwrap().wall, SlopeWall::Right);
    // Polygon area matches floor_area.
    let poly = r.floor_polygon();
    let poly_area: f64 = 0.5
        * (0..poly.len())
            .map(|i| {
                let [x0, y0] = poly[i];
                let [x1, y1] = poly[(i + 1) % poly.len()];
                x0 * y1 - x1 * y0
            })
            .sum::<f64>()
            .abs();
    assert!((poly_area - r.floor_area()).abs() < 1e-4, "{poly_area} vs {}", r.floor_area());
    // Wall segments include 6 bay glass segments (3 per bay).
    assert_eq!(r.wall_segments().iter().filter(|s| s.bay).count(), 6);
    // Serde round-trip preserves everything.
    let json = serde_json::to_string(&r).unwrap();
    let back: RoomDims = serde_json::from_str(&json).unwrap();
    assert_eq!(back, r);
}

#[test]
fn opposing_bays_notches_ceiling_edits_and_bay_for_point_edge_cases() {
    // Opposing bays with asymmetric depths stay valid, idempotent, and present in floor_polygon.
    let opp_bays = RoomDims::new(2.0, 5.0, 2.5)
        .with_bay_on(SlopeWall::Left, Some(Bay { depth: 1.0, ..Bay::new(SlopeWall::Left) }))
        .with_bay_on(SlopeWall::Right, Some(Bay { depth: 0.15, ..Bay::new(SlopeWall::Right) }))
        .normalized();
    assert!(opp_bays.is_valid(), "{opp_bays:?}");
    assert_eq!(opp_bays, opp_bays.normalized());
    assert_eq!(opp_bays.wall_segments().iter().filter(|s| s.bay).count(), 6);

    // L-shape + notch on same wall does not panic on 1-ULP clamp bounds.
    let l_notch = RoomDims::new(4.34, 9.55, 2.5)
        .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 0.72, cut_length: 0.50 })
        .with_notch_on(SlopeWall::Back, Some(WallNotch { width: 2.74, depth: 1.0, offset: 0.0 }))
        .normalized();
    assert!(l_notch.is_valid());
    assert_eq!(l_notch, l_notch.normalized());

    // min_ceiling_over_rect inside a second bay uses that bay's ceiling height, not the first bay's.
    let two_bays = RoomDims::slanted(5.0, 6.0, 2.0, 3.0, SlopeWall::Back)
        .with_bay_on(SlopeWall::Front, Some(Bay::new(SlopeWall::Front)))
        .with_bay_on(SlopeWall::Back, Some(Bay::new(SlopeWall::Back)))
        .normalized();
    let h_back_bay = two_bays.min_ceiling_over_rect(2.0, 5.5, 3.0, 5.9);
    assert!((h_back_bay - 3.0).abs() < 1e-6, "expected back bay height 3.0, got {h_back_bay}");

    // with_slope_angle_deg and with_double_gable_run preserve extra_bays and extra_notches,
    // and never panic when max_height < low_height.
    let mut attic_multi = RoomDims::double_gable(6.0, 6.0, 2.2, 3.2, 1.2);
    attic_multi.length += 0.6;
    attic_multi = attic_multi.with_bay_on(SlopeWall::Back, Some(Bay::new(SlopeWall::Back)));
    attic_multi.width += 0.6;
    attic_multi = attic_multi
        .with_bay_on(SlopeWall::Right, Some(Bay::new(SlopeWall::Right)))
        .with_notch_on(SlopeWall::Front, Some(WallNotch { width: 1.2, depth: 0.8, offset: 0.2 }))
        .with_notch_on(SlopeWall::Left, Some(WallNotch { width: 1.2, depth: 0.8, offset: -0.2 }))
        .normalized();
    let pitched = attic_multi.with_slope_angle_deg(25.0, 40.0).unwrap();
    assert_eq!(pitched.bays().len(), 2);
    assert_eq!(pitched.cutout_rects().len(), 2);
    let run_edited = pitched.with_double_gable_run(1.0).unwrap();
    assert_eq!(run_edited.bays().len(), 2);
    assert_eq!(run_edited.cutout_rects().len(), 2);
    // Should not panic when max_height < low_height.
    let _ = RoomDims::slanted(4.5, 6.0, 3.0, 3.6, SlopeWall::Back).with_slope_angle_deg(15.0, 2.5);

    // bay_for_point returns None outside all bays and distinguishes adjacent bays near corners.
    assert!(attic_multi.bay_for_point(2.5, 2.5).is_none());
}
