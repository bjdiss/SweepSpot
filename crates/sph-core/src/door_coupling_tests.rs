//! Tests of the door trial's patch model on made-up rooms with known answers.

use super::*;
use crate::room::RoomDims;
use crate::SPEED_OF_SOUND as C;

fn db(z: Complex64) -> f64 {
    20.0 * z.norm().max(1e-30).log10()
}

/// A 5 × 4 × 2.5 m box and a doorway patch `y0..y1` wide and 2 m high in its left wall.
fn box_with_patch(f_max: f64, rt60: f64, y0: f64, y1: f64, load: PatchLoad) -> (ModalModel, DoorCoupling) {
    let model = ModalModel::new(RoomDims::new(5.0, 4.0, 2.5), f_max, rt60, C);
    let patch = DoorPatch::new(&model, [0.0, y0, 0.0], [0.02, y1, 2.0], load);
    (model, DoorCoupling { patches: vec![patch] })
}

/// Frequency of the highest `|H|` on `n` even steps from `lo` to `hi`.
fn peak_hz(lo: f64, hi: f64, n: usize, h: impl Fn(&[f64]) -> Vec<Complex64>) -> f64 {
    let freqs: Vec<f64> = (0..n).map(|i| lo + (hi - lo) * i as f64 / (n - 1) as f64).collect();
    let mags: Vec<f64> = h(&freqs).iter().map(|z| z.norm()).collect();
    let best = (0..n).max_by(|&a, &b| mags[a].total_cmp(&mags[b])).unwrap();
    assert!(best > 0 && best + 1 < n, "peak at the edge of {lo}..{hi} Hz");
    freqs[best]
}

#[test]
fn piston_load_has_its_known_values_and_limits() {
    // Small x: R1 = x²/8, X1 = 4x/(3π).
    for x in [1e-3, 0.02, 0.1] {
        let (r, xx) = piston_r1_x1(x);
        assert!((r / (x * x / 8.0) - 1.0).abs() < 2e-3, "R1({x}) = {r}");
        assert!((xx / (4.0 * x / (3.0 * PI)) - 1.0).abs() < 2e-3, "X1({x}) = {xx}");
    }
    // x = 2: R1 = 1 − J1(2), X1 = H1(2), with J1(2) = 0.576725 and H1(2) = 0.646764.
    let (r, xx) = piston_r1_x1(2.0);
    assert!((r - (1.0 - 0.576_725)).abs() < 1e-5, "{r}");
    assert!((xx - 0.646_764).abs() < 1e-5, "{xx}");
    // Large x: all resistance, no mass.
    let (r, xx) = piston_r1_x1(400.0);
    assert!((r - 1.0).abs() < 0.01 && xx.abs() < 0.01, "{r} {xx}");
    // No step where the series hands over to the large-x form.
    let (below, above) = (piston_r1_x1(20.0 - 1e-9), piston_r1_x1(20.0 + 1e-9));
    assert!((below.0 - above.0).abs() < 2e-4 && (below.1 - above.1).abs() < 2e-4, "{below:?} {above:?}");
}

#[test]
fn end_length_of_a_square_is_the_known_value() {
    // Mean potential of a unit square on itself: 2.973 / (2π).
    assert!((rect_end_length(1.0, 1.0) - 0.473_20).abs() < 1e-4, "{}", rect_end_length(1.0, 1.0));
    // Scales with size; the same whichever side is named first.
    assert!((rect_end_length(2.0, 2.0) - 2.0 * rect_end_length(1.0, 1.0)).abs() < 1e-12);
    assert!((rect_end_length(1.5, 4.0) - rect_end_length(4.0, 1.5)).abs() < 1e-12);
    // No modes carry nothing; all modes carry everything.
    assert_eq!(retained_end_length(1.5, 4.0, 0.0), 0.0);
    let all = retained_end_length(1.5, 4.0, 400.0);
    assert!((all / rect_end_length(1.5, 4.0) - 1.0).abs() < 0.02, "{all}");
}

/// The air mass the retained modes carry at the patch plus the worked-out remainder is the same
/// whatever the highest mode frequency is.
#[test]
fn residual_length_makes_up_for_the_modes_left_out() {
    let total = |f_max: f64| {
        let (model, cp) = box_with_patch(f_max, 0.4, 1.2, 2.7, PatchLoad::Open);
        let p = &cp.patches[0];
        let vol = model.room.volume();
        let carried: f64 = model
            .modes
            .iter()
            .zip(&p.shape_means)
            .filter(|(m, _)| m.omega > 1e-6)
            .map(|(m, b)| p.area * b * b / (vol * m.lambda * (m.omega / C).powi(2)))
            .sum();
        (carried, p.residual_length_m)
    };
    let (c320, r320) = total(320.0);
    let (c640, r640) = total(640.0);
    assert!(c640 > c320 + 0.03 && r640 < r320 - 0.03, "{c320} {r320} {c640} {r640}");
    assert!(((c320 + r320) / (c640 + r640) - 1.0).abs() < 0.01, "{} {}", c320 + r320, c640 + r640);
}

#[test]
fn a_patch_that_cannot_move_leaves_the_room_as_it_was() {
    let (model, cp) = box_with_patch(320.0, 0.4, 1.2, 2.7, PatchLoad::Given(|_| Complex64::new(1e12, 0.0)));
    let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
    let freqs: Vec<f64> = (0..60).map(|i| 20.0 + 4.0 * i as f64).collect();
    let rigid = model.transfer(&s, &r, &freqs);
    for (a, b) in cp.transfer(&model, &s, &r, &freqs).iter().zip(&rigid) {
        assert!((a - b).norm() < 1e-9 * b.norm(), "{a} {b}");
    }
}

#[test]
fn swapping_source_and_receiver_changes_nothing() {
    let (model, mut cp) = box_with_patch(320.0, 0.4, 1.2, 2.7, PatchLoad::Open);
    cp.patches.push(DoorPatch::new(&model, [3.0, 3.98, 0.0], [3.9, 4.0, 2.0], leaf_load(DoorBuild::HollowCore)));
    let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
    let freqs: Vec<f64> = (0..60).map(|i| 20.0 + 4.0 * i as f64).collect();
    let (ab, ba) = (cp.transfer(&model, &s, &r, &freqs), cp.transfer(&model, &r, &s, &freqs));
    for (a, b) in ab.iter().zip(&ba) {
        assert!((a - b).norm() < 1e-10 * b.norm(), "{a} {b}");
    }
}

#[test]
fn a_second_patch_that_cannot_move_changes_nothing() {
    let (model, one) = box_with_patch(320.0, 0.4, 1.2, 2.7, PatchLoad::Open);
    let mut two = one.clone();
    let fixed = PatchLoad::Given(|_| Complex64::new(1e12, 0.0));
    two.patches.insert(0, DoorPatch::new(&model, [3.0, 3.98, 0.0], [3.9, 4.0, 2.0], fixed));
    let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
    let freqs: Vec<f64> = (0..60).map(|i| 20.0 + 4.0 * i as f64).collect();
    for (a, b) in two.transfer(&model, &s, &r, &freqs).iter().zip(&one.transfer(&model, &s, &r, &freqs)) {
        assert!((a - b).norm() < 1e-8 * b.norm(), "{a} {b}");
    }
}

/// A 5 m tube whose whole end wall is the patch.
fn tube(load: PatchLoad) -> (ModalModel, DoorCoupling) {
    let model = ModalModel::new(RoomDims::new(5.0, 0.3, 0.3), 3000.0, 50.0, C);
    let patch = DoorPatch::new(&model, [0.0, 0.0, 0.0], [0.02, 0.3, 0.3], load);
    (model, DoorCoupling { patches: vec![patch] })
}

/// A tube that ends in ζ = 1 reflects nothing there: between the source and the closed end the
/// level is `4π c |cos(k (L − x))| / (ω A)`.
#[test]
fn a_tube_with_a_matched_end_has_the_exact_plane_wave_level() {
    // The 87 modes along the tube (to 3000 Hz) leave out the air mass of 2L/π² · Σ 1/n² over
    // n > 87, which is 11.6 mm of tube; it is put back at the end, as the residual length of a
    // doorway is.
    let (model, cp) = tube(PatchLoad::Given(|f| Complex64::new(1.0, 2.0 * PI * f / C * 0.011_58)));
    let (xs, xr, area) = (1.5, 3.7, 0.09);
    let (s, r) = (model.shapes(&Point3::new(xs, 0.15, 0.15)), model.shapes(&Point3::new(xr, 0.15, 0.15)));
    let freqs = [35.0, 52.0, 80.0, 113.0, 150.0, 190.0];
    for (h, &f) in cp.transfer(&model, &s, &r, &freqs).iter().zip(&freqs) {
        let (w, k) = (2.0 * PI * f, 2.0 * PI * f / C);
        let exact = 4.0 * PI * C * (k * (5.0 - xr)).cos().abs() / (w * area);
        println!("{f} Hz: {:.2} dB, exact {:.2}", db(*h), 20.0 * exact.log10());
        assert!((db(*h) - 20.0 * exact.log10()).abs() < 0.15, "{f} Hz: {} dB, exact {}", db(*h), 20.0 * exact.log10());
    }
}

/// A tube that ends in the mass of 0.5 m of open tube resonates as a tube 5.5 m long, closed at
/// one end and open at the other: at 46.8, 78.0 and 109.2 Hz. The closed 5 m tube resonates at
/// 34.3, 68.6 and 103.0 Hz, so the patch moves resonances and does not only damp them.
#[test]
fn a_tube_with_a_mass_at_its_end_resonates_as_the_longer_tube() {
    let (model, cp) = tube(PatchLoad::Given(|f| Complex64::new(0.0, (2.0 * PI * f / C * 0.5).tan())));
    let (s, r) = (model.shapes(&Point3::new(4.6, 0.15, 0.15)), model.shapes(&Point3::new(4.9, 0.15, 0.15)));
    for n in [1.0, 2.0, 3.0] {
        let expect = (2.0 * n + 1.0) * C / (4.0 * 5.5);
        let found = peak_hz(expect - 6.0, expect + 6.0, 1201, |f| cp.transfer(&model, &s, &r, f));
        assert!((found / expect - 1.0).abs() < 0.005, "expected {expect} Hz, found {found}");
    }
}

/// An open door gives the room a lowest resonance at `(c / 2π) √(S / (V l))`, with `l` the
/// wall's thickness and the air that moves with the doorway on both sides.
#[test]
fn an_open_door_gives_the_helmholtz_resonance() {
    let (model, cp) = box_with_patch(320.0, 5.0, 1.6, 2.4, PatchLoad::Open);
    let p = &cp.patches[0];
    let expect = C / (2.0 * PI) * (p.area / (model.room.volume() * (WALL_THICKNESS_M + 2.0 * p.end_length_m))).sqrt();
    let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
    let found = peak_hz(3.0, 20.0, 1701, |f| cp.transfer(&model, &s, &r, f));
    assert!((found / expect - 1.0).abs() < 0.10, "expected about {expect} Hz, found {found}");
}

/// A light mass in a doorway raises the first mode along the room by the first-order amount
/// `Δ(ω²) = c² S b² / (l V Λ)`; that mode's frequency goes up, not down.
#[test]
fn a_mass_in_the_doorway_raises_the_first_length_mode_by_the_first_order_amount() {
    fn zeta(f: f64) -> Complex64 {
        Complex64::new(0.0, 2.0 * PI * f / C * 15.0)
    }
    let (model, cp) = box_with_patch(320.0, 5.0, 1.55, 2.45, PatchLoad::Given(zeta));
    let (s, r) = (model.shapes(&Point3::new(0.4, 0.5, 0.3)), model.shapes(&Point3::new(4.7, 3.6, 0.4)));
    let f1 = C / (2.0 * 5.0);
    let rigid = peak_hz(f1 - 1.0, f1 + 1.0, 4001, |f| model.transfer(&s, &r, f));
    let moved = peak_hz(f1 - 1.0, f1 + 1.0, 4001, |f| cp.transfer(&model, &s, &r, f));
    let p = &cp.patches[0];
    let d_w2 = C * C * p.area / (15.0 * model.room.volume() * 0.5);
    let expect = d_w2 / (2.0 * (2.0 * PI * f1)) / (2.0 * PI);
    assert!((rigid - f1).abs() < 0.01, "{rigid}");
    assert!(moved > rigid, "{moved} {rigid}");
    assert!(((moved - rigid) / expect - 1.0).abs() < 0.15, "moved {} Hz, first order {expect}", moved - rigid);
}

/// The same room solved with modes to 320 Hz and to 1000 Hz gives the same open-door response
/// below 200 Hz to within a few tenths of a decibel on average.
#[test]
fn the_open_door_response_does_not_depend_on_where_the_modes_stop() {
    let freqs: Vec<f64> = (0..240).map(|i| 20.0 * 10f64.powf(i as f64 / 239.0)).collect();
    let run = |f_max: f64| {
        let (model, cp) = box_with_patch(f_max, 0.4, 1.2, 2.7, PatchLoad::Open);
        let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
        let open: Vec<f64> = cp.transfer(&model, &s, &r, &freqs).into_iter().map(db).collect();
        let rigid: Vec<f64> = model.transfer(&s, &r, &freqs).into_iter().map(db).collect();
        (open, rigid)
    };
    let ((lo_open, lo_rigid), (hi_open, hi_rigid)) = (run(320.0), run(1000.0));
    let rms =
        |a: &[f64], b: &[f64]| (a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>() / a.len() as f64).sqrt();
    let (err, effect) = (rms(&lo_open, &hi_open), rms(&hi_open, &hi_rigid));
    println!("open door, modes to 320 Hz against 1000 Hz: rms {err:.2} dB; open against rigid: rms {effect:.2} dB");
    assert!(effect > 1.5, "{effect}");
    assert!(err < 0.5, "{err}");
    assert!(rms(&lo_rigid, &hi_rigid) < 0.5);
}

/// A closed leaf lets less through the heavier it is.
#[test]
fn a_heavier_leaf_changes_the_room_less() {
    let freqs: Vec<f64> = (0..120).map(|i| 25.0 * 10f64.powf(i as f64 / 119.0)).collect();
    let change = |build: DoorBuild| {
        let (model, cp) = box_with_patch(320.0, 0.4, 1.2, 2.7, leaf_load(build));
        let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
        let with = cp.transfer(&model, &s, &r, &freqs);
        let rigid = model.transfer(&s, &r, &freqs);
        (with.iter().zip(&rigid).map(|(a, b)| (db(*a) - db(*b)).powi(2)).sum::<f64>() / freqs.len() as f64).sqrt()
    };
    let (hollow, solid, sealed) =
        (change(DoorBuild::HollowCore), change(DoorBuild::Solid), change(DoorBuild::SealedHeavy));
    println!(
        "closed double door against a rigid wall, rms: hollow {hollow:.2}, solid {solid:.2}, sealed {sealed:.2} dB"
    );
    assert!(hollow > solid && solid > sealed && sealed > 0.0, "{hollow} {solid} {sealed}");
    assert!(sealed < 0.5, "{sealed}");
}

/// The loads the planner uses, at frequencies low enough for their leading terms. A doorway
/// that stands on the floor radiates with its mirror image in the floor, as a piston of twice
/// its area: resistance `k² S / π`. The same doorway away from the floor has half of that.
/// The reactance is that of the air in the wall and the air that moves with the doorway.
#[test]
fn the_open_load_has_its_known_low_frequency_resistance_and_mass() {
    let model = ModalModel::new(RoomDims::new(5.0, 4.0, 2.5), 320.0, 0.4, C);
    let on_floor = DoorPatch::new(&model, [0.0, 1.2, 0.0], [0.02, 2.1, 2.0], PatchLoad::Open);
    let raised = DoorPatch::new(&model, [0.0, 1.2, 0.5], [0.02, 2.1, 2.0], PatchLoad::Open);
    assert!((on_floor.area - 1.8).abs() < 1e-12 && (raised.area - 1.35).abs() < 1e-12);
    assert!((on_floor.end_length_m - rect_end_length(0.9, 4.0)).abs() < 1e-12);
    assert!((raised.end_length_m - rect_end_length(0.9, 1.5)).abs() < 1e-12);
    for f in [2.0, 5.0, 10.0] {
        let k = 2.0 * PI * f / C;
        for (p, mirror) in [(&on_floor, 1.0), (&raised, 2.0)] {
            let z = p.zeta(f, C);
            let r = k * k * p.area / (mirror * PI);
            let x = k * (WALL_THICKNESS_M + p.end_length_m + p.residual_length_m);
            assert!((z.re / r - 1.0).abs() < 0.02, "{f} Hz: resistance {} against {r}", z.re);
            assert!((z.im / x - 1.0).abs() < 0.02, "{f} Hz: reactance {} against {x}", z.im);
        }
    }
    // At a frequency where the doorway is several wavelengths across, the space beyond is close
    // to ζ = 1; the air in the wall and the remainder for the modes left out stay as a mass.
    let z = on_floor.zeta(4000.0, C);
    let plug = 2.0 * PI * 4000.0 / C * (WALL_THICKNESS_M + on_floor.residual_length_m);
    assert!((z.re - 1.0).abs() < 0.05 && (z.im - plug).abs() < 0.1, "{z}");
}

/// A closed leaf adds its mass reactance `ω m / ρc` and the lost share of it to what lies
/// behind the leaf, and has no plug of air in the wall.
#[test]
fn the_leaf_load_adds_its_mass_and_its_loss_to_the_load_behind_it() {
    let model = ModalModel::new(RoomDims::new(5.0, 4.0, 2.5), 320.0, 0.4, C);
    let (lo, hi) = ([0.0, 1.2, 0.0], [0.02, 2.1, 2.0]);
    let open = DoorPatch::new(&model, lo, hi, PatchLoad::Open);
    for build in DoorBuild::ALL {
        let leaf = DoorPatch::new(&model, lo, hi, leaf_load(build));
        for f in [20.0, 63.0, 125.0, 250.0] {
            let k = 2.0 * PI * f / C;
            let wm = 2.0 * PI * f * build.surface_mass_kg_m2() / (AIR_DENSITY * C);
            let d = leaf.zeta(f, C) - open.zeta(f, C);
            assert!((d.re - LEAF_LOSS_FACTOR * wm).abs() < 1e-9 * wm, "{build:?} {f} Hz: {d}");
            assert!((d.im - (wm - k * WALL_THICKNESS_M)).abs() < 1e-9 * wm, "{build:?} {f} Hz: {d}");
        }
    }
    // 15 kg/m² at 100 Hz: ω m / ρc = 2π · 100 · 15 / (1.204 · 343) = 22.8.
    let wm = 2.0 * PI * 100.0 * DoorBuild::Solid.surface_mass_kg_m2() / (AIR_DENSITY * 343.0);
    assert!((wm - 22.82).abs() < 0.01, "{wm}");
}

/// Neither load can give energy back: its resistance is above zero at every frequency.
#[test]
fn the_open_and_leaf_loads_only_take_energy() {
    let model = ModalModel::new(RoomDims::new(5.0, 4.0, 2.5), 320.0, 0.4, C);
    for (lo, hi) in [([0.0, 1.2, 0.0], [0.02, 2.1, 2.0]), ([0.0, 0.0, 0.0], [0.02, 4.0, 2.5])] {
        for load in [PatchLoad::Open, leaf_load(DoorBuild::HollowCore), leaf_load(DoorBuild::SealedHeavy)] {
            let p = DoorPatch::new(&model, lo, hi, load);
            assert!(p.residual_length_m >= 0.0 && p.residual_length_m < p.end_length_m);
            for i in 0..400 {
                let f = 1.0 + i as f64;
                let z = p.zeta(f, C);
                assert!(z.re > 0.0 && z.im > 0.0 && z.re.is_finite() && z.im.is_finite(), "{load:?} {f} Hz: {z}");
            }
        }
    }
}

/// The two ends of the range of doorway sizes. A doorway with no width is taken as 1 mm wide
/// (a slot with no loss of its own) and changes the transfer by under a tenth of its typical
/// size, where an ordinary doorway changes it by about its whole size. A doorway as large as its
/// whole wall is outside what the worked-out remainder was derived for (a patch in a large flat
/// wall); this fixes only that the result stays finite and that the opening does not make the
/// room's strongest resonance stronger.
#[test]
fn a_doorway_of_no_width_and_one_as_large_as_its_wall_stay_in_bounds() {
    let model = ModalModel::new(RoomDims::new(5.0, 4.0, 2.5), 320.0, 0.4, C);
    let (s, r) = (model.shapes(&Point3::new(0.6, 3.1, 0.9)), model.shapes(&Point3::new(3.4, 1.7, 1.2)));
    let freqs: Vec<f64> = (0..240).map(|i| 20.0 * 10f64.powf(i as f64 / 239.0)).collect();
    let rigid = model.transfer(&s, &r, &freqs);
    let typical = (rigid.iter().map(|z| z.norm_sqr()).sum::<f64>() / rigid.len() as f64).sqrt();
    let run = |lo: [f64; 3], hi: [f64; 3], load: PatchLoad| {
        let cp = DoorCoupling { patches: vec![DoorPatch::new(&model, lo, hi, load)] };
        cp.transfer(&model, &s, &r, &freqs)
    };
    let peak = |v: &[Complex64]| v.iter().map(|z| z.norm()).fold(0.0, f64::max);

    for load in [PatchLoad::Open, leaf_load(DoorBuild::HollowCore)] {
        // No width and no depth into the room: the patch is taken as 1 mm wide along the wall.
        let slit = run([0.0, 2.0, 0.0], [0.0, 2.0, 2.0], load);
        let worst = slit.iter().zip(&rigid).map(|(a, b)| (a - b).norm()).fold(0.0, f64::max) / typical;
        println!("{load:?}, doorway of no width: largest change {worst:.5} of the typical transfer");
        assert!(slit.iter().all(|z| z.re.is_finite() && z.im.is_finite()) && worst < 0.1, "{load:?}: {worst}");

        let wall = run([0.0, 0.0, 0.0], [0.02, 4.0, 2.5], load);
        println!(
            "{load:?}, doorway as large as its wall: peak {:.2} dB, rigid {:.2} dB",
            db(peak(&wall).into()),
            db(peak(&rigid).into())
        );
        assert!(wall.iter().all(|z| z.re.is_finite() && z.im.is_finite()), "{load:?}");
        assert!(peak(&wall) < 1.05 * peak(&rigid), "{load:?}: {} {}", peak(&wall), peak(&rigid));
    }
}

/// The modal kernel `K[f · n_modes + m]` of `model` on `freqs`, as the planner lays it out.
fn modal_kernel(model: &ModalModel, freqs: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let scale = 4.0 * PI * model.c * model.c / model.room.volume();
    let (mut k_re, mut k_im) = (Vec::new(), Vec::new());
    for &f in freqs {
        let w = 2.0 * PI * f;
        for m in &model.modes {
            let k = scale / (m.lambda * Complex64::new(m.omega * m.omega - w * w, 2.0 * m.delta * w));
            k_re.push(k.re);
            k_im.push(k.im);
        }
    }
    (k_re, k_im)
}

/// `h[f] = Σₘ r[m] · s[m] · K[f, m]`: the room without its doors.
fn plain_sum(r: &[f64], s: &[f64], k_re: &[f64], k_im: &[f64], n_freqs: usize) -> Vec<Complex64> {
    let n = r.len();
    (0..n_freqs)
        .map(|fi| (0..n).map(|m| Complex64::new(k_re[fi * n + m], k_im[fi * n + m]) * (r[m] * s[m])).sum())
        .collect()
}

/// The planner's path (a [`DoorKernel`] on a fixed list of frequencies) against
/// [`DoorCoupling::transfer`], for one, two and three doorways, and its two steps (each end's
/// sums once, then one join per pair) against the same sums worked out for every pair.
#[test]
fn the_door_kernel_gives_the_transfer_and_its_two_steps_change_nothing() {
    let (model, one) = box_with_patch(320.0, 0.4, 1.2, 2.7, PatchLoad::Open);
    let mut two = one.clone();
    two.patches.push(DoorPatch::new(&model, [3.0, 3.98, 0.0], [3.9, 4.0, 2.0], leaf_load(DoorBuild::HollowCore)));
    let mut three = two.clone();
    three.patches.push(DoorPatch::new(&model, [4.98, 0.4, 0.0], [5.0, 2.0, 2.0], leaf_load(DoorBuild::SealedHeavy)));
    let freqs: Vec<f64> = (0..47).map(|i| 18.0 + 5.3 * i as f64).collect();
    let (k_re, k_im) = modal_kernel(&model, &freqs);
    let points = [
        Point3::new(0.6, 3.1, 0.9),
        Point3::new(3.4, 1.7, 1.2),
        Point3::new(2.5, 2.0, 1.25),
        Point3::new(4.7, 0.3, 0.4),
        Point3::new(1.1, 0.8, 2.1),
    ];
    let shapes: Vec<Vec<f64>> = points.iter().map(|p| model.shapes(p)).collect();
    // Sources: three single ones and the sum of two (as the main speakers are summed).
    let mut sources: Vec<Vec<f64>> = shapes[..3].to_vec();
    sources.push(shapes[3].iter().zip(&shapes[4]).map(|(a, b)| a + b).collect());

    for cp in [&one, &two, &three] {
        let p = cp.patches.len();
        let kernel = DoorKernel::new(cp, model.c, &freqs, &k_re, &k_im);
        let r_sums: Vec<Vec<Complex64>> = shapes.iter().map(|r| kernel.project(r)).collect();
        let s_sums: Vec<Vec<Complex64>> = sources.iter().map(|s| kernel.project(s)).collect();
        assert!(r_sums.iter().chain(&s_sums).all(|g| g.len() == freqs.len() * p));
        for (ri, r) in shapes.iter().enumerate() {
            for (si, s) in sources.iter().enumerate() {
                let plain = plain_sum(r, s, &k_re, &k_im, freqs.len());
                let (mut pair, mut steps) = (plain.clone(), plain.clone());
                kernel.correct(r, s, &mut pair);
                kernel.combine(&r_sums[ri], &s_sums[si], &mut steps);
                // The doors change the transfer, and the two ways give the same numbers.
                assert!(pair.iter().zip(&plain).any(|(a, b)| (a - b).norm() > 1e-3 * b.norm()));
                for (fi, (a, b)) in steps.iter().zip(&pair).enumerate() {
                    assert!((a - b).norm() <= 1e-12 * b.norm(), "{p} doorways, {} Hz: {a} {b}", freqs[fi]);
                }
                // The known answer. A sum of sources is the sum of their transfers.
                let exact: Vec<Complex64> = if si < 3 {
                    cp.transfer(&model, s, r, &freqs)
                } else {
                    let (a, b) =
                        (cp.transfer(&model, &shapes[3], r, &freqs), cp.transfer(&model, &shapes[4], r, &freqs));
                    a.iter().zip(&b).map(|(x, y)| x + y).collect()
                };
                for (fi, (a, b)) in steps.iter().zip(&exact).enumerate() {
                    assert!((a - b).norm() < 1e-9 * b.norm(), "{p} doorways, {} Hz: {a} {b}", freqs[fi]);
                }
            }
        }
        // Source and receiver swapped: the same transfer.
        let (mut ab, mut ba) = (
            plain_sum(&shapes[0], &shapes[1], &k_re, &k_im, freqs.len()),
            plain_sum(&shapes[1], &shapes[0], &k_re, &k_im, freqs.len()),
        );
        kernel.combine(&r_sums[0], &s_sums[1], &mut ab);
        kernel.combine(&r_sums[1], &s_sums[0], &mut ba);
        assert!(ab.iter().zip(&ba).all(|(a, b)| (a - b).norm() < 1e-10 * b.norm()));
    }
}
