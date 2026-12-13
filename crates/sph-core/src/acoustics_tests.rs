use super::*;
use crate::channels::Role;
use crate::planner::LayoutPreset;

fn stereo(live: Liveliness) -> Layout {
    let mut l = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    l.rt60_s = live.rt60_s();
    l
}

#[test]
fn schroeder_frequency_uses_the_reverb_where_the_modes_overlap() {
    let flat = schroeder_frequency(&[0.5; NB], 50.0);
    assert!((flat - 2000.0 * (0.5f64 / 50.0).sqrt()).abs() < 0.01, "{flat}");
    let rt = [0.3, 0.4, 0.8, 0.9, 0.9, 0.8];
    let f = schroeder_frequency(&rt, 50.0);
    let t_mid = mid(&rt);
    assert!(f < 2000.0 * (t_mid / 50.0).sqrt() - 30.0, "{f}");
    let x = (f / BANDS_HZ[0]).log2();
    let i = x.floor() as usize;
    let t = rt[i] + (rt[i + 1] - rt[i]) * (x - i as f64);
    assert!((f - 2000.0 * (t / 50.0).sqrt()).abs() < 0.5, "{f} vs T {t}");
}

fn run(l: &Layout) -> Acoustics {
    simulate(l, &SimOptions { rays: 8000, ..SimOptions::default() }, &AtomicBool::new(false)).expect("not cancelled")
}

#[test]
fn ray_box_and_clip() {
    let (lo, hi) = ([1.0, 1.0, 0.0], [2.0, 2.0, 1.0]);
    let (t0, ax, t1) = ray_box([0.0, 1.5, 0.5], [1.0, 0.0, 0.0], lo, hi).unwrap();
    assert!((t0 - 1.0).abs() < 1e-12 && ax == 0 && (t1 - 2.0).abs() < 1e-12);
    assert!(ray_box([0.0, 1.5, 1.5], [1.0, 0.0, 0.0], lo, hi).is_none());
    let (u0, u1) = clip_2d([0.0, 1.5, 0.0], [4.0, 1.5, 0.0], lo, hi).unwrap();
    assert!((u0 - 0.25).abs() < 1e-12 && (u1 - 0.5).abs() < 1e-12);
    assert!(clip_2d([0.0, 0.0, 0.0], [4.0, 0.5, 0.0], lo, hi).is_none());
}

#[test]
fn barrier_loss_grows_with_frequency_and_detour() {
    assert_eq!(barrier_loss_db(0.0, 1000.0), 0.0);
    let lo = barrier_loss_db(0.1, 125.0);
    let hi = barrier_loss_db(0.1, 4000.0);
    assert!(lo > 4.0 && lo < 10.0, "{lo}");
    assert!(hi > lo + 8.0, "{hi}");
    assert!(barrier_loss_db(0.5, 4000.0) >= hi);
    assert!(barrier_loss_db(10.0, 4000.0) <= MAX_SHADOW_DB);
}

#[test]
fn ray_traced_decay_agrees_with_eyring_and_is_deterministic() {
    let l = stereo(Liveliness::Furnished);
    let a = run(&l);
    assert_eq!(a.speakers.len(), 2);
    for b in 0..NB {
        let ratio = a.rt60[b] / a.eyring[b];
        assert!((0.75..1.3).contains(&ratio), "band {b}: traced {:.3} s, Eyring {:.3} s", a.rt60[b], a.eyring[b]);
    }
    assert_eq!(a, run(&l), "same layout, same result");
    assert!((0..NB).all(|b| a.sabine[b] >= a.eyring[b]));
}

#[test]
fn direct_to_reverberant_matches_diffuse_field_theory() {
    let l = stereo(Liveliness::Furnished);
    let a = run(&l);
    let scene = Scene::new(&l);
    let (parts, s) = scene.absorption();
    for b in [2usize, 3] {
        let total: f64 = parts.iter().map(|(_, a)| a[b]).sum();
        let alpha = (total / s).min(0.9);
        let r_const = total / (1.0 - alpha);
        let q = dir_power(0.0)[b] / dir_mean()[b];
        for sp in &a.speakers {
            let theory = db(q * r_const / (16.0 * PI * sp.distance_m.powi(2)));
            assert!(
                (sp.dr_db[b] - theory).abs() < 3.0,
                "band {b}: traced {:.1} dB, theory {theory:.1} dB",
                sp.dr_db[b]
            );
        }
    }
}

#[test]
fn a_rug_shortens_the_treble_reverb_not_the_bass() {
    let bare = stereo(Liveliness::Bare);
    let mut rug = bare.clone();
    rug.objects.push(RoomObject { kind: ObjectKind::Rug, x: 0.5, y: 0.5, w: 3.5, d: 4.0, h: 0.0, disabled: false });
    let (a0, a1) = (run(&bare), run(&rug));
    assert!(a1.rt60[B4K] < 0.8 * a0.rt60[B4K], "4 kHz {:.2} → {:.2}", a0.rt60[B4K], a1.rt60[B4K]);
    let bass = (a1.eyring[0] - a0.eyring[0]).abs() / a0.eyring[0];
    assert!(bass < 0.05, "125 Hz changed {:.0} %", bass * 100.0);
    assert!(a1.eyring[B4K] < a0.eyring[B4K]);
}

#[test]
fn floor_bounce_landing_on_a_rug_is_softened_in_the_treble() {
    let bare = stereo(Liveliness::Furnished);
    let mut rug = bare.clone();
    rug.objects.push(RoomObject { kind: ObjectKind::Rug, x: 0.25, y: 0.5, w: 4.0, d: 3.5, h: 0.0, disabled: false });
    let floor = |a: &Acoustics| {
        a.speakers[0].reflections.iter().find(|r| r.surface == Surface::Floor).cloned().expect("floor bounce")
    };
    let (f0, f1) = (floor(&run(&bare)), floor(&run(&rug)));
    assert_eq!(f0.material, "Floor");
    assert_eq!(f1.material, "Rug");
    assert!((f0.delay_ms - f1.delay_ms).abs() < 1e-9);
    assert!(f1.level_db[B2K] < f0.level_db[B2K] - 3.0, "{:.1} vs {:.1}", f1.level_db[B2K], f0.level_db[B2K]);
    assert!((f1.level_db[0] - f0.level_db[0]).abs() < 1.0);
}

#[test]
fn desk_top_reflection_has_the_image_source_delay() {
    let mut l = stereo(Liveliness::Furnished);
    let (s, r) = (l.speakers[0].pos, l.seat);
    let (cx, cy) = (0.5 * (s.x + r.x), 0.5 * (s.y + r.y));
    l.objects.push(RoomObject::new(ObjectKind::Desk, cx, cy));
    let a = run(&l);
    let sp = &a.speakers[0];
    assert!(sp.blocked_by.is_empty(), "the desk top is below the line");
    let top = sp
        .reflections
        .iter()
        .find(|x| x.surface == Surface::Object { index: 0, top: true })
        .expect("desk-top reflection");
    let image = Point3::new(s.x, s.y, 2.0 * 0.75 - s.z);
    let want = (image.dist(&r) - s.dist(&r)) / C * 1000.0;
    assert!((top.delay_ms - want).abs() < 1e-6, "{} vs {want}", top.delay_ms);
    assert!((top.point.z - 0.75).abs() < 1e-9);
    assert!(top.level_db[B2K] > -10.0, "a hard top close to the path is strong: {:.1}", top.level_db[B2K]);
    assert!(a.tips.iter().any(|t| t.text.contains("desk top")), "{:?}", a.tips);
}

#[test]
fn a_tall_cabinet_in_the_way_shadows_the_treble() {
    let mut l = stereo(Liveliness::Furnished);
    let (s, r) = (l.speakers[0].pos, l.seat);
    let (cx, cy) = (0.5 * (s.x + r.x), 0.5 * (s.y + r.y));
    let free = run(&l);
    l.objects.push(RoomObject { h: 1.6, ..RoomObject::new(ObjectKind::Cabinet, cx, cy) });
    let a = run(&l);
    let sp = &a.speakers[0];
    assert_eq!(sp.blocked_by, vec![0]);
    assert!(sp.shadow_db[B4K] > 12.0, "{:?}", sp.shadow_db);
    assert!(sp.shadow_db[0] < sp.shadow_db[B4K] - 5.0, "bass bends round: {:?}", sp.shadow_db);
    assert!(sp.dr_db[B4K] < free.speakers[0].dr_db[B4K] - 8.0);
    assert!(a.speakers[1].blocked_by.is_empty(), "the right speaker sees the seat");
    assert!(a.tips[0].text.contains("cabinet") && a.tips[0].text.contains("Left"), "{:?}", a.tips[0]);
    assert!(sp.clear_below_m[0] > 0.8 && sp.clear_below_m[0] < 1.1, "{:?}", sp.clear_below_m);
    l.objects[0].h = 0.5;
    assert!(run(&l).speakers[0].blocked_by.is_empty());
}

#[test]
fn soft_furniture_and_treatment_shorten_the_reverb() {
    let bare = stereo(Liveliness::Bare);
    let mut furnished = bare.clone();
    let f = furnished.facing();
    furnished.objects.push(RoomObject::new(ObjectKind::Sofa, bare.seat.x - 0.15 * f.0, bare.seat.y - 0.15 * f.1));
    furnished.objects.push(RoomObject::new(ObjectKind::Bed, 1.0, 5.0));
    let (a0, a1) = (run(&bare), run(&furnished));
    assert!(a1.rt_mid() < 0.75 * a0.rt_mid(), "{:.2} → {:.2}", a0.rt_mid(), a1.rt_mid());
    assert!(mid(&a1.c50) > mid(&a0.c50));
    let names: Vec<&str> = a1.absorption.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"Sofa") && names.contains(&"Bed"), "{names:?}");
    assert!(a1.speakers.iter().all(|s| s.blocked_by.is_empty()));
    assert!(a0.tips.iter().any(|t| t.kind == TipKind::Warn && t.text.contains("lively")), "{:?}", a0.tips);
}

#[test]
fn clarity_map_falls_with_distance_shows_shadows_and_matches_the_rays_at_the_seat() {
    let mut l = stereo(Liveliness::Furnished);
    let room = safe_room(l.room);
    let xs: Vec<f64> = (0..18).map(|i| (i as f64 + 0.5) * room.width / 18.0).collect();
    let ys: Vec<f64> = (0..24).map(|j| (j as f64 + 0.5) * room.length / 24.0).collect();
    let (v, at_seat) = clarity_map(&l, &xs, &ys, &AtomicBool::new(false)).unwrap();
    assert_eq!(v.len(), xs.len() * ys.len());
    assert!(v.iter().all(|c| c.is_finite()));
    let row = |j: usize| v[j * xs.len()..(j + 1) * xs.len()].iter().sum::<f64>() / xs.len() as f64;
    assert!(row(2) > row(5) && row(5) > row(22), "r2={:.1}, r5={:.1}, r22={:.1}", row(2), row(5), row(22));
    assert!(row(2) > row(22) + 2.5, "near-front {:.1} dB, back {:.1} dB", row(2), row(22));
    assert!(row(5) > row(22) + 2.0, "front {:.1} dB, back {:.1} dB", row(5), row(22));
    let traced = mid(&run(&l).c50);
    assert!((at_seat - traced).abs() < 3.0, "map {at_seat:.1} dB, rays {traced:.1} dB");
    l.speakers.truncate(1);
    let (v, _) = clarity_map(&l, &xs, &ys, &AtomicBool::new(false)).unwrap();
    let s = l.speakers[0].pos;
    l.objects.push(RoomObject { h: 1.8, ..RoomObject::new(ObjectKind::Cabinet, s.x, s.y + 0.8) });
    let (v2, _) = clarity_map(&l, &xs, &ys, &AtomicBool::new(false)).unwrap();
    let cell = |x: f64, y: f64| {
        let i = xs.iter().position(|&c| (c - x).abs() <= 0.5 * room.width / 18.0 + 1e-9).unwrap();
        let j = ys.iter().position(|&c| (c - y).abs() <= 0.5 * room.length / 24.0 + 1e-9).unwrap();
        j * xs.len() + i
    };
    let behind = cell(s.x, s.y + 2.0);
    assert!(v2[behind] < v[behind] - 0.5, "{:.1} → {:.1}", v[behind], v2[behind]);
    assert!(v2[cell(s.x, s.y + 0.8)].is_nan());
    let far_side = cell(room.width - s.x, s.y + 2.0);
    assert!((v2[far_side] - v[far_side]).abs() < 0.3);
    assert!(clarity_map(&l, &xs, &ys, &AtomicBool::new(true)).is_none());
}

#[test]
fn subwoofers_are_left_out_and_cancel_stops_it() {
    let mut l = stereo(Liveliness::Furnished);
    l.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(2.0, 0.4, 0.3)));
    let a = run(&l);
    assert_eq!(a.speakers.iter().map(|s| s.speaker).collect::<Vec<_>>(), vec![0, 1]);
    assert_eq!(a.echogram.len(), ECHO_MS);
    assert!(a.echogram[0] > -0.5 && a.echogram[0] < 3.0, "direct sound at 0 dB: {}", a.echogram[0]);
    assert!(simulate(&l, &SimOptions::default(), &AtomicBool::new(true)).is_none());
    l.speakers.clear();
    let a = run(&l);
    assert!(a.speakers.is_empty() && a.tips.is_empty() && a.rt60 == a.eyring);
}

#[test]
fn slanted_and_gable_ceilings_trace_cleanly_and_shift_ceiling_reflection() {
    use crate::room::{RidgeAxis, SlopeWall};
    let flat = stereo(Liveliness::Furnished);
    let mut sloped = flat.clone();
    sloped.room = RoomDims::slanted(4.5, 6.0, 1.8, 3.4, SlopeWall::Back);
    let a_flat = run(&flat);
    let a_sloped = run(&sloped);
    assert!((a_flat.volume_m3 - a_sloped.volume_m3).abs() < 1e-9);
    assert!(a_sloped.surface_m2 > a_flat.surface_m2 + 0.1);
    for b in 0..NB {
        let ratio = a_sloped.rt60[b] / a_sloped.eyring[b];
        assert!(
            (0.75..1.35).contains(&ratio),
            "sloped band {b}: traced {:.3} Eyring {:.3}",
            a_sloped.rt60[b],
            a_sloped.eyring[b]
        );
    }
    let c_flat = a_flat.speakers[0].reflections.iter().find(|r| r.surface == Surface::Ceiling).unwrap();
    let c_sloped = a_sloped.speakers[0].reflections.iter().find(|r| r.surface == Surface::Ceiling).unwrap();
    let expected_z = sloped.room.ceiling_height_at(c_sloped.point.x, c_sloped.point.y);
    assert!((c_sloped.point.z - expected_z).abs() < 1e-6, "z={} vs {expected_z}", c_sloped.point.z);
    assert!(
        c_sloped.delay_ms < c_flat.delay_ms,
        "sloped {:.2} ms vs flat {:.2} ms",
        c_sloped.delay_ms,
        c_flat.delay_ms
    );

    let mut gable = flat.clone();
    gable.room = RoomDims::gable(4.5, 6.0, 0.9, 3.5, RidgeAxis::FrontToBack);
    gable.clamp_into_room();
    let a_gable = run(&gable);
    for b in 0..NB {
        let ratio = a_gable.rt60[b] / a_gable.eyring[b];
        assert!(
            (0.7..1.4).contains(&ratio),
            "gable band {b}: traced {:.3} Eyring {:.3}",
            a_gable.rt60[b],
            a_gable.eyring[b]
        );
    }
    let xs: Vec<f64> = (0..18).map(|i| (i as f64 + 0.5) * gable.room.width / 18.0).collect();
    let ys: Vec<f64> = (0..12).map(|j| (j as f64 + 0.5) * gable.room.length / 12.0).collect();
    let (v, _) = clarity_map(&gable, &xs, &ys, &AtomicBool::new(false)).unwrap();
    assert!(v[0].is_nan());
    assert!(v[9].is_finite());
}

#[test]
fn l_shape_u_shape_and_double_gable_ray_tracing_occlusion_and_diffraction() {
    use crate::room::{CutoutCorner, Footprint, SlopeWall};

    let l_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 2.2,
        cut_length: 2.8,
    });
    let mut lay = Layout::preset(l_room, LayoutPreset::Stereo);
    lay.rt60_s = Liveliness::Furnished.rt60_s();
    let a_l = run(&lay);
    for b in 0..NB {
        let ratio = a_l.rt60[b] / a_l.eyring[b];
        assert!(
            (0.65..1.45).contains(&ratio),
            "L-shape band {b}: traced {:.3} Eyring {:.3}",
            a_l.rt60[b],
            a_l.eyring[b]
        );
    }
    let xs: Vec<f64> = (0..10).map(|i| (i as f64 + 0.5) * l_room.width / 10.0).collect();
    let ys: Vec<f64> = (0..12).map(|j| (j as f64 + 0.5) * l_room.length / 12.0).collect();
    let (cv, _) = clarity_map(&lay, &xs, &ys, &AtomicBool::new(false)).unwrap();
    assert!(cv[11 * 10 + 9].is_nan(), "L cutout cell must be NaN");
    assert!(cv[3 * 10 + 2].is_finite(), "L interior cell must be finite");

    let mut around = lay.clone();
    around.seat = Point3::new(2.2, 5.5, 1.1);
    around.speakers[0].pos = Point3::new(4.6, 2.8, 1.0);
    around.speakers[1].pos = Point3::new(1.2, 1.2, 1.0);
    let a_around = run(&around);
    assert!(
        a_around.speakers[0].shadow_db[B2K] > 6.0,
        "around-corner speaker should have Maekawa diffraction loss, got {:.2} dB",
        a_around.speakers[0].shadow_db[B2K]
    );
    assert!(
        a_around.speakers[1].shadow_db[B2K] < 0.1,
        "line-of-sight speaker should have ~0 shadow loss, got {:.2} dB",
        a_around.speakers[1].shadow_db[B2K]
    );

    let u_room = RoomDims::new(6.0, 5.0, 2.6).with_footprint(Footprint::UShape {
        side: SlopeWall::Back,
        notch_width: 2.0,
        notch_depth: 2.0,
        notch_offset: 0.0,
    });
    let mut u_lay = Layout::preset(u_room, LayoutPreset::Stereo);
    u_lay.rt60_s = Liveliness::Furnished.rt60_s();
    let a_u = run(&u_lay);
    assert!(a_u.rt60.iter().all(|v| v.is_finite() && *v > 0.1));
    let uxs: Vec<f64> = (0..12).map(|i| (i as f64 + 0.5) * u_room.width / 12.0).collect();
    let uys: Vec<f64> = (0..10).map(|j| (j as f64 + 0.5) * u_room.length / 10.0).collect();
    let (ucv, _) = clarity_map(&u_lay, &uxs, &uys, &AtomicBool::new(false)).unwrap();
    assert!(ucv[9 * 12 + 6].is_nan(), "U notch cell must be NaN");
    assert!(ucv[9 * 12 + 2].is_finite(), "U wing cell must be finite");

    let attic = RoomDims::double_gable(5.0, 6.0, 1.2, 3.0, 1.3);
    let mut a_lay = Layout::preset(attic, LayoutPreset::Stereo);
    a_lay.rt60_s = Liveliness::Furnished.rt60_s();
    a_lay.clamp_into_room();
    let res_a = run(&a_lay);
    for b in 0..NB {
        let ratio = res_a.rt60[b] / res_a.eyring[b];
        assert!(
            (0.70..1.40).contains(&ratio),
            "DoubleGable band {b}: traced {:.3} Eyring {:.3}",
            res_a.rt60[b],
            res_a.eyring[b]
        );
    }
    let c_refl = res_a.speakers[0].reflections.iter().find(|r| r.surface == Surface::Ceiling).unwrap();
    let hz = attic.ceiling_height_at(c_refl.point.x, c_refl.point.y);
    assert!((c_refl.point.z - hz).abs() < 1e-6, "attic ceiling hit z={} vs {hz}", c_refl.point.z);
}

#[test]
fn u_shape_notch_detour_stays_inside_room_and_reports_wall_blocked() {
    use crate::room::{Footprint, SlopeWall};

    let u_room = RoomDims::new(3.8, 3.8, 2.5).with_footprint(Footprint::UShape {
        side: SlopeWall::Front,
        notch_width: 1.4,
        notch_depth: 1.4,
        notch_offset: 0.0,
    });
    let mut lay = Layout::preset(u_room, LayoutPreset::Stereo);
    lay.seat = Point3::new(0.45, 1.9, 1.1);
    lay.speakers[0].pos = Point3::new(3.2, 0.25, 1.0);
    lay.speakers[1].pos = Point3::new(3.2, 3.55, 1.0);

    let delta = wall_detour_m(u_room, p3(lay.speakers[0].pos), p3(lay.seat)).expect("wall blocked");
    assert!(delta > 0.25, "expected valid corner detour > 0.25 m, got {delta:.3} m");
    assert!(wall_detour_m(u_room, p3(lay.speakers[1].pos), p3(lay.seat)).is_none());

    let a = run(&lay);
    assert!(a.speakers[0].wall_blocked);
    assert!(!a.speakers[1].wall_blocked);
    assert!(a.speakers[0].shadow_db[B4K] > 15.0, "got {:.1} dB", a.speakers[0].shadow_db[B4K]);
    assert!(a.tips.iter().any(|t| t.kind == TipKind::Warn && t.text.contains("wall blocks")));
}

#[test]
fn continuous_furnishings_smooth_maekawa_rug_overlap_and_clarity_barron_lee() {
    for l in Liveliness::ALL {
        let got = furnishings_per_m3_for_rt60(l.rt60_s());
        let want = furnishings_per_m3(l);
        for b in 0..NB {
            assert!((got[b] - want[b]).abs() < 1e-12);
        }
    }
    let mid_f = furnishings_per_m3_for_rt60(0.55);
    assert!(
        mid_f[3] > furnishings_per_m3(Liveliness::Bare)[3] && mid_f[3] < furnishings_per_m3(Liveliness::Furnished)[3]
    );

    assert!(barrier_loss_db(1e-4, 125.0) < 0.5, "grazing loss too high: {}", barrier_loss_db(1e-4, 125.0));

    let mut lay = stereo(Liveliness::Bare);
    lay.objects.push(RoomObject { kind: ObjectKind::Rug, x: 1.0, y: 2.0, w: 2.5, d: 2.0, h: 0.0, disabled: false });
    lay.objects.push(RoomObject { kind: ObjectKind::Sofa, x: 1.2, y: 2.5, w: 2.0, d: 0.9, h: 0.85, disabled: false });
    let scene = Scene::new(&lay);
    let (parts, surface) = scene.absorption();
    let rug_a = parts.iter().find(|(n, _)| n == RUG.name).unwrap().1[3];
    assert!((rug_a / RUG.alpha[3] - 3.2).abs() < 1e-6, "exposed rug area = {}", rug_a / RUG.alpha[3]);
    let expected_surf = lay.room.surface() - 1.8 + (1.8 + 2.0 * 0.85 * (2.0 + 0.9));
    assert!((surface - expected_surf).abs() < 1e-6, "surface {surface} vs {expected_surf}");

    let mut big = Layout::preset(RoomDims::new(8.0, 10.0, 4.0), LayoutPreset::Stereo);
    big.rt60_s = Liveliness::Treated.rt60_s();
    let traced = mid(&run(&big).c50);
    let (_, map_seat) = clarity_map(&big, &[4.0], &[6.2], &AtomicBool::new(false)).unwrap();
    assert!((map_seat - traced).abs() < 2.5, "large treated room: map {map_seat:.2} dB vs rays {traced:.2} dB");

    let tall = Layout::preset(RoomDims::new(10.0, 12.0, 14.0), LayoutPreset::Stereo);
    let at = run(&tall);
    assert!((at.volume_m3 - tall.room.volume()).abs() < 1e-6, "tall room clamped: {}", at.volume_m3);

    let mut shad = stereo(Liveliness::Bare);
    let sp = shad.speakers[0].pos;
    let seat = shad.seat;
    let mx = 0.5 * (sp.x + seat.x);
    let my = 0.5 * (sp.y + seat.y);
    shad.objects.push(RoomObject {
        kind: ObjectKind::Cabinet,
        x: mx - 0.35,
        y: my - 0.15,
        w: 0.7,
        d: 0.3,
        h: 2.2,
        disabled: false,
    });
    let a_shad = run(&shad);
    for tip in &a_shad.tips {
        assert!(!tip.text.contains(" -") || !tip.text.contains("dB below"), "sign flip in tip: {}", tip.text);
    }
}
