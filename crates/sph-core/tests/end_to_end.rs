//! End-to-end: physical room simulation → recording → analysis → reports → assessment.
//!
//! The simulator ([`sph_core::sim`]) builds responses from geometry (modal sum, image sources,
//! diffuse tail) independently of the analysis code, so these tests check the measurement
//! chain against physical ground truth: known distances, drift, latency, and the true acoustic
//! sum of several speakers.

use sph_core::analysis::{analyze, AnalysisError, AnalysisSettings, Measurement};
use sph_core::assess::{assess, AssessOptions, TakeInput};
use sph_core::channels::Role;
use sph_core::insights::{bass_grid, build_report, MeasurementReport, ReportOptions};
use sph_core::linking::link;
use sph_core::plan::{MeasurementPlan, PlanSettings};
use sph_core::response::Spectrum;
use sph_core::room::Point3;
use sph_core::score::{bass_roughness, EqPlan};
use sph_core::sim::{simulate_recording, speaker_ir, SimRoom};

fn run(room: &SimRoom, speakers: &[usize]) -> Result<Measurement, AnalysisError> {
    let plan = MeasurementPlan::new(48_000, speakers, &PlanSettings::default()).unwrap();
    let rec = simulate_recording(&plan.program(), room);
    analyze(&rec, room.input_rate, &plan, &AnalysisSettings::default())
}

/// Put speaker `ch` exactly `d` metres from the mic, along its current direction.
fn place(room: &mut SimRoom, ch: usize, d: f64) {
    let m = room.mic;
    let p = room.speakers[ch].pos;
    let l = p.dist(&m);
    room.speakers[ch].pos =
        Point3::new(m.x + (p.x - m.x) * d / l, m.y + (p.y - m.y) * d / l, m.z + (p.z - m.z) * d / l);
}

fn report(m: &Measurement, roles: &[Role]) -> MeasurementReport {
    let opts = ReportOptions { roles: roles.to_vec(), channel_count: roles.len(), ..Default::default() };
    build_report(m, None, &opts)
}

#[test]
fn recovers_relative_delay_and_clock_drift() {
    let mut room = SimRoom::typical(2, 42);
    place(&mut room, 0, 2.50);
    place(&mut room, 1, 2.58);
    room.drift_ppm = 63.0;
    room.latency_s = 0.137;
    let c = room.speed_of_sound;
    let m = run(&room, &[0, 1]).unwrap();

    let expected = (2.58 - 2.50) / c;
    let got = m.speakers[1].delay_s - m.speakers[0].delay_s;
    assert!((got - expected).abs() < 10e-6, "delay {got:e} vs {expected:e}");
    assert!(m.speakers[0].delay_s.abs() < 2e-6, "reference delay {}", m.speakers[0].delay_s);
    assert!((m.clock_drift_ppm - 63.0).abs() < 2.0, "drift {}", m.clock_drift_ppm);
    // latency includes the acoustic path to the reference speaker
    let lat_expected = 0.137 + 2.50 / c;
    assert!((m.latency_s - lat_expected).abs() < 0.002, "latency {}", m.latency_s);
    assert!(m.speakers.iter().all(|s| s.snr_db > 40.0));
    assert!(m.repeatability_db.unwrap() < 0.5, "repeatability {:?}", m.repeatability_db);
    assert!(!m.thd.is_empty());
}

#[test]
fn handles_44k1_microphone_and_reference_other_than_left() {
    let mut room = SimRoom::with_roles(&[Role::Left, Role::Right, Role::Center], 7);
    room.input_rate = 44_100.0;
    room.drift_ppm = -41.0;
    let dist = [2.40, 2.31, 2.77];
    for (ch, d) in dist.iter().enumerate() {
        place(&mut room, ch, *d);
    }
    // Reference = channel 1.
    let m = run(&room, &[1, 0, 2]).unwrap();
    assert_eq!(m.reference_channel, 1);
    for s in &m.speakers {
        let expect = (dist[s.channel] - 2.31) / room.speed_of_sound;
        assert!((s.delay_s - expect).abs() < 15e-6, "ch {} {} vs {}", s.channel, s.delay_s, expect);
    }
    assert!((m.clock_drift_ppm + 41.0).abs() < 3.0, "drift {}", m.clock_drift_ppm);
}

#[test]
fn reports_missing_speaker() {
    // Simulated room only has two speakers; channel 2 is silent.
    let room = SimRoom::typical(2, 3);
    let err = run(&room, &[0, 1, 2]).unwrap_err();
    assert_eq!(err, AnalysisError::SpeakerNotDetected { channel: 2 });
}

#[test]
fn silence_is_reported() {
    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let rec = vec![0.0f32; plan.total_len + 48_000];
    let err = analyze(&rec, 48_000.0, &plan, &AnalysisSettings::default()).unwrap_err();
    assert_eq!(err, AnalysisError::Silence);
}

#[test]
fn report_has_curves_metrics_pairs_and_settings() {
    let mut room = SimRoom::typical(2, 11);
    place(&mut room, 0, 2.50);
    place(&mut room, 1, 2.62);
    let m = run(&room, &[0, 1]).unwrap();
    let opts = ReportOptions { ref_distance_m: Some(2.50), speed_of_sound: room.speed_of_sound, ..Default::default() };
    let r = build_report(&m, None, &opts);
    assert_eq!(r.speakers.len(), 2);
    assert_eq!(r.speakers[0].curve_db.len(), r.grid.len());
    assert_eq!(r.speakers[0].bass_db.len(), bass_grid().len());
    let d1 = r.speakers[1].distance_m.unwrap();
    assert!((d1 - 2.62).abs() < 0.005, "distance {d1}");
    let pair = r.front_pair().expect("stereo pair");
    assert!((pair.distance_diff_cm - 12.0).abs() < 0.5, "pair diff {}", pair.distance_diff_cm);
    assert!(pair.notes[0].contains("farther"));
    // The nearer speaker gets the delay that makes both arrive together.
    let s0 = &r.channel_settings[0];
    assert!((s0.delay_ms - 0.12 / room.speed_of_sound * 1000.0).abs() < 0.02, "{s0:?}");
    for s in &r.speakers {
        assert!(s.curve_db.iter().all(|v| v.is_finite()));
        assert!(s.tonal.is_some() && s.early.is_some());
        eprintln!(
            "{}: bass ±{:.1} dB, level {:+.1} dB, score {:.0}",
            s.label, s.bass_rough_db, s.level_db, s.score.total
        );
    }
}

/// The coherent sum computed from measured captures must equal the true acoustic sum of the
/// simulated room (the analysis knows nothing of the geometry). Checked over several layouts.
#[test]
fn measured_sums_match_the_physical_truth() {
    let fs = 48_000.0;
    let g = bass_grid();
    for seed in [5u64, 17, 29] {
        let room = SimRoom::typical(2, seed);
        let m = run(&room, &[0, 1]).unwrap();
        let r = report(&m, &[Role::Left, Role::Right]);
        let opts = AssessOptions { crossover_hz: None, ..Default::default() };
        let a = assess(&[TakeInput { measurement: &m, report: &r, calibration: None, point: 0 }], &opts);
        let sys = a.system.expect("system view");
        // Truth: the simulator's own IRs added sample by sample.
        let irs: Vec<Vec<f64>> = room.speakers.iter().map(|s| speaker_ir(s, &room, fs)).collect();
        let sum: Vec<f64> = irs[0].iter().zip(&irs[1]).map(|(a, b)| a + b).collect();
        let truth = Spectrum::from_ir(&sum, fs, 32_768).smoothed_db(&g, 6.0, None);
        let sel: Vec<usize> = (0..g.len()).filter(|&i| g[i] >= sys.band.0 && g[i] <= sys.band.1).collect();
        let (tg, ty): (Vec<f64>, Vec<f64>) = sel.iter().map(|&i| (g[i], truth[i])).unzip();
        let true_rough = bass_roughness(&tg, &ty, EqPlan::None);
        eprintln!("seed {seed}: measured ±{:.2} dB, truth ±{:.2} dB", sys.roughness_db, true_rough);
        assert!((sys.roughness_db - true_rough).abs() < 0.35, "seed {seed}");
    }
}

#[test]
fn subwoofer_is_aligned_and_integrated() {
    let roles = [Role::Left, Role::Right, Role::Sub];
    let mut room = SimRoom::with_roles(&roles, 23);
    // Put the sub far away so it arrives late, and flip its polarity: a classic bad setup.
    room.speakers[2].pos = Point3::new(4.2, 5.6, 0.3);
    room.speakers[2].gain_db = 3.0;
    let m = run(&room, &[0, 1, 2]).unwrap();
    let r = report(&m, &roles);
    assert!(r.speakers[2].is_sub && r.speakers[2].tonal.is_none());
    let a = assess(
        &[TakeInput { measurement: &m, report: &r, calibration: None, point: 0 }],
        &AssessOptions { crossover_hz: Some(80.0), ..Default::default() },
    );
    let sys = a.system.unwrap();
    assert_eq!(sys.channels, vec![0, 1, 2]);
    let al = sys.alignment.as_ref().expect("alignment");
    eprintln!("{:?} notes {:?}", al.subs, sys.notes);
    let cost = |rms: f64, eff: f64| rms - 0.5 * eff;
    assert!(cost(al.rms_after_db, al.efficiency_after_db) <= cost(al.rms_before_db, al.efficiency_before_db) + 0.05);
    assert!(al.efficiency_after_db > al.efficiency_before_db, "inverted, late sub must improve");
    assert!(sys.level_vs_target_db.is_some_and(|d| d.abs() < 3.0), "{:?}", sys.level_vs_target_db);
}

#[test]
fn holding_one_speaker_measures_the_move_of_the_other() {
    let mut room = SimRoom::typical(2, 31);
    let m0 = run(&room, &[0, 1]).unwrap();
    // Move the *reference* speaker (channel 0) 12 cm toward the mic.
    let d = room.speakers[0].pos.dist(&room.mic);
    place(&mut room, 0, d - 0.12);
    room.seed += 1;
    let m1 = run(&room, &[0, 1]).unwrap();
    let l = link(&m0, None, &m1, None, &[0], &[], room.speed_of_sound);
    assert!(!l.mic_moved_suspected, "{l:?}");
    assert_eq!(l.anchor, Some(1));
    assert!((l.displacement_m[&0] + 0.12).abs() < 0.004, "{:?}", l.displacement_m);
    // Now move the mic instead: everything changes.
    room.mic.x += 0.35;
    room.seed += 1;
    let m2 = run(&room, &[0, 1]).unwrap();
    let l = link(&m1, None, &m2, None, &[0], &[], room.speed_of_sound);
    assert!(l.mic_moved_suspected, "{:?}", l.changes);
}

#[test]
fn listening_area_points_are_combined() {
    let room0 = SimRoom::typical(2, 41);
    let roles = [Role::Left, Role::Right];
    let mut runs = Vec::new();
    for (i, (dx, dy)) in [(0.0, 0.0), (-0.4, 0.0), (0.4, 0.0)].iter().enumerate() {
        let mut room = room0.clone();
        room.mic.x += dx;
        room.mic.y += dy;
        room.seed += i as u64;
        let m = run(&room, &[0, 1]).unwrap();
        let r = report(&m, &roles);
        runs.push((m, r));
    }
    let takes: Vec<TakeInput> = runs
        .iter()
        .enumerate()
        .map(|(i, (m, r))| TakeInput { measurement: m, report: r, calibration: None, point: i })
        .collect();
    let a = assess(&takes, &AssessOptions::default());
    let sys = a.system.unwrap();
    assert_eq!(a.points, vec![0, 1, 2]);
    assert!(sys.spread_db.is_some());
    let c = sys.consistency_db.unwrap();
    assert!(c > 0.3 && c < 8.0, "{c}");
    assert!(a.score > 0.0 && a.score <= 100.0);
}

#[test]
fn chain_check_flags_loudness_compensation() {
    use sph_core::chain::evaluate;
    use sph_core::filters::Biquad;
    let room = SimRoom::typical(2, 9);
    let plan = MeasurementPlan::chain_check(48_000, 0, &PlanSettings::default(), &[-10.0, -20.0]);
    let rec = simulate_recording(&plan.program(), &room);
    let m = analyze(&rec, room.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    assert_eq!(m.probes.len(), 2);
    let ok = evaluate(&m, None).unwrap();
    eprintln!("{:?}", ok.probes);
    assert!(ok.ok, "{:?}", ok.problems);
    // Fake a Dynamic-EQ: +5 dB bass shelf on the quieter probes.
    let mut bad = m.clone();
    for p in &mut bad.probes {
        let f = Biquad::peaking(m.fs, 50.0, 0.7, 5.0);
        f.process(&mut p.capture.ir);
    }
    let r = evaluate(&bad, None).unwrap();
    assert!(!r.ok);
    assert!(r.problems[0].contains("loudness"), "{:?}", r.problems);
}

#[test]
fn stereo_shared_sub_combined_and_two_pass_end_to_end() {
    use sph_core::linking::link_with_min_hz;
    use sph_core::stereo_sub::{extract_stereo_sub, StereoSubKind};

    let mut room = SimRoom::stereo_shared_sub(61);
    room.shared_sub.as_mut().unwrap().crossover_hz = 100.0;
    let m_full = run(&room, &[0, 1]).unwrap();

    // 1. Plain stereo mode auto-detects the shared subwoofer and emits a chain note.
    let rep_plain = build_report(
        &m_full,
        None,
        &ReportOptions {
            roles: vec![Role::Left, Role::Right],
            channel_count: 2,
            stereo_sub: StereoSubKind::None,
            ..Default::default()
        },
    );
    assert!(rep_plain.shared_sub.is_some_and(|d| d.detected), "{:?}", rep_plain.shared_sub);
    assert!(
        rep_plain.chain_notes.iter().any(|n| n.contains("Shared sub (2.1)")),
        "expected shared sub chain note: {:?}",
        rep_plain.chain_notes
    );

    // 2. Combined mode suppresses the reminder, labels the system sum clearly, and links cleanly
    //    when only the subwoofer moves (even with a 100 Hz crossover).
    let rep_comb = build_report(
        &m_full,
        None,
        &ReportOptions {
            roles: vec![Role::Left, Role::Right],
            channel_count: 2,
            stereo_sub: StereoSubKind::Combined,
            ..Default::default()
        },
    );
    assert!(!rep_comb.chain_notes.iter().any(|n| n.contains("Shared sub (2.1)")));
    let a_comb = assess(
        &[TakeInput { measurement: &m_full, report: &rep_comb, calibration: None, point: 0 }],
        &AssessOptions { shared_sub: true, crossover_hz: None, ..Default::default() },
    );
    let sv_comb = a_comb.system.as_ref().expect("system view");
    assert!(sv_comb.label.contains("Subwoofer (shared)"), "{}", sv_comb.label);

    let mut moved_sub_room = room.clone();
    moved_sub_room.shared_sub.as_mut().unwrap().speaker.pos = Point3::new(3.9, 5.2, 0.3);
    moved_sub_room.seed += 7;
    let m_moved = run(&moved_sub_room, &[0, 1]).unwrap();
    let lnk = link_with_min_hz(&m_full, None, &m_moved, None, &[2], &[], room.speed_of_sound, 250.0);
    assert!(!lnk.mic_moved_suspected, "moving sub should not trigger mic_moved: {lnk:?}");
    assert!(lnk.anchor.is_some(), "unchanged mains must anchor: {lnk:?}");

    // 3. Two-pass separated mode extracts the sub cleanly and unlocks alignment & sub curve.
    let mut pass1 = room.clone();
    pass1.shared_sub.as_mut().unwrap().muted = true;
    pass1.seed += 11;
    let m_mains = run(&pass1, &[0, 1]).unwrap();
    let sep = extract_stereo_sub(&m_mains, &m_full, 0, 1, 2).expect("extract sub");
    let rep_sep = build_report(
        &sep.measurement,
        None,
        &ReportOptions {
            roles: vec![Role::Left, Role::Right, Role::Sub],
            channel_count: 3,
            stereo_sub: StereoSubKind::Separated,
            ..Default::default()
        },
    );
    assert_eq!(rep_sep.speakers.len(), 3);
    assert_eq!(rep_sep.speakers[2].label, "Subwoofer (2.1)");
    assert!(rep_sep.speakers[2].is_sub);
    let a_sep = assess(
        &[TakeInput { measurement: &sep.measurement, report: &rep_sep, calibration: None, point: 0 }],
        &AssessOptions {
            crossover_hz: None,
            align_crossover_hz: Some(sep.estimated_crossover_hz),
            ..Default::default()
        },
    );
    let sv_sep = a_sep.system.as_ref().expect("separated system view");
    assert_eq!(sv_sep.channels, vec![0, 1, 2]);
    assert!(sv_sep.alignment.is_some());
}

#[test]
fn fast_tail_recovers_delay_drift_and_coherent_sum() {
    let mut room = SimRoom::typical(2, 53);
    place(&mut room, 0, 2.48);
    place(&mut room, 1, 2.57);
    room.input_rate = 44_100.0;
    room.drift_ppm = 58.0;
    room.latency_s = 0.142;

    let plan_full = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let plan_fast = MeasurementPlan::fast_tail(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let m_full = analyze(
        &simulate_recording(&plan_full.program(), &room),
        room.input_rate,
        &plan_full,
        &AnalysisSettings::default(),
    )
    .unwrap();
    let m_fast = analyze(
        &simulate_recording(&plan_fast.program(), &room),
        room.input_rate,
        &plan_fast,
        &AnalysisSettings::default(),
    )
    .unwrap();

    let expected = (2.57 - 2.48) / room.speed_of_sound;
    let got = m_fast.speakers[1].delay_s - m_fast.speakers[0].delay_s;
    assert!((got - expected).abs() < 15e-6, "fast delay {got:e} vs {expected:e}");
    assert!(m_fast.speakers[0].delay_s.abs() < 2e-6);
    assert!((m_fast.clock_drift_ppm - 58.0).abs() < 2.5, "fast drift {}", m_fast.clock_drift_ppm);
    assert!(m_fast.reference_last.is_none());
    assert!(m_fast.repeatability_db.is_some_and(|r| r < 0.8), "{:?}", m_fast.repeatability_db);

    let roles = [Role::Left, Role::Right];
    let opts = AssessOptions { crossover_hz: None, ..Default::default() };
    let a_full = assess(
        &[TakeInput { measurement: &m_full, report: &report(&m_full, &roles), calibration: None, point: 0 }],
        &opts,
    );
    let a_fast = assess(
        &[TakeInput { measurement: &m_fast, report: &report(&m_fast, &roles), calibration: None, point: 0 }],
        &opts,
    );
    assert!((a_full.score - a_fast.score).abs() < 0.8, "full {} vs fast {}", a_full.score, a_fast.score);
}

#[test]
fn single_anchored_splices_non_ref_and_ref_moves_and_catches_mic_move() {
    use sph_core::linking::{splice_anchored, SpliceError};

    let fs = 48_000.0;
    let mut room = SimRoom::typical(2, 61);
    place(&mut room, 0, 2.50);
    place(&mut room, 1, 2.50);
    room.drift_ppm = -47.0;
    room.input_rate = 44_100.0;
    let c = room.speed_of_sound;

    // Position 1: full baseline.
    let m1 = run(&room, &[0, 1]).unwrap();

    // Position 2: move non-REF speaker (Right, ch 1) 14 cm closer. Anchor automatically on Left (ch 0).
    place(&mut room, 1, 2.36);
    room.seed += 1;
    let plan2 = MeasurementPlan::single_anchored(48_000, 1, 0, &PlanSettings::default()).unwrap();
    let raw2 =
        analyze(&simulate_recording(&plan2.program(), &room), room.input_rate, &plan2, &AnalysisSettings::default())
            .unwrap();
    let sp2 = splice_anchored(&m1, &raw2, 1, 0).expect("splice Right move");
    let m2 = sp2.measurement;
    let expected2 = (2.36 - 2.50) / c;
    let got2 = m2.capture(1).unwrap().delay_s - m2.capture(0).unwrap().delay_s;
    assert!((got2 - expected2).abs() < 20e-6, "pos2 delay {got2:e} vs {expected2:e}");
    let l2 = link(&m1, None, &m2, None, &[1], &[], c);
    assert_eq!(l2.anchor, Some(0));
    assert!((l2.displacement_m[&1] + 0.14).abs() < 0.006, "{:?}", l2.displacement_m);

    // Check coherent L+R bass sum of spliced measurement matches simulator's true L+R sum.
    let r2 = report(&m2, &[Role::Left, Role::Right]);
    let a2 = assess(
        &[TakeInput { measurement: &m2, report: &r2, calibration: None, point: 0 }],
        &AssessOptions { crossover_hz: None, ..Default::default() },
    );
    let sys2 = a2.system.expect("system");
    let irs: Vec<Vec<f64>> = room.speakers.iter().map(|s| speaker_ir(s, &room, fs)).collect();
    let sum: Vec<f64> = irs[0].iter().zip(&irs[1]).map(|(a, b)| a + b).collect();
    let g = bass_grid();
    let truth = Spectrum::from_ir(&sum, fs, 32_768).smoothed_db(&g, 6.0, None);
    let sel: Vec<usize> = (0..g.len()).filter(|&i| g[i] >= sys2.band.0 && g[i] <= sys2.band.1).collect();
    let (tg, ty): (Vec<f64>, Vec<f64>) = sel.iter().map(|&i| (g[i], truth[i])).unzip();
    let true_rough = bass_roughness(&tg, &ty, EqPlan::None);
    assert!(
        (sys2.roughness_db - true_rough).abs() < 0.4,
        "spliced sum ±{:.2} vs truth ±{:.2}",
        sys2.roughness_db,
        true_rough
    );

    // Position 3: move the REF speaker itself (Left, ch 0) 18 cm farther! Anchor dynamically on Right (ch 1).
    place(&mut room, 0, 2.68);
    room.seed += 1;
    let plan3 = MeasurementPlan::single_anchored(48_000, 0, 1, &PlanSettings::default()).unwrap();
    let raw3 =
        analyze(&simulate_recording(&plan3.program(), &room), room.input_rate, &plan3, &AnalysisSettings::default())
            .unwrap();
    let sp3 = splice_anchored(&m2, &raw3, 0, 1).expect("splice Left (REF) move");
    let m3 = sp3.measurement;
    assert_eq!(m3.reference_channel, 0);
    assert!(m3.capture(0).unwrap().delay_s.abs() < 1e-12);
    let expected3 = (2.36 - 2.68) / c;
    let got3 = m3.capture(1).unwrap().delay_s - m3.capture(0).unwrap().delay_s;
    assert!((got3 - expected3).abs() < 20e-6, "pos3 delay {got3:e} vs {expected3:e}");
    let l3 = link(&m2, None, &m3, None, &[0], &[], c);
    assert_eq!(l3.anchor, Some(1));
    assert!((l3.displacement_m[&0] - 0.18).abs() < 0.006, "{:?}", l3.displacement_m);

    // Position 4: mic bumped 30 cm — anchor verification must catch it and reject the splice.
    room.mic.x += 0.30;
    room.seed += 1;
    let plan4 = MeasurementPlan::single_anchored(48_000, 1, 0, &PlanSettings::default()).unwrap();
    let raw4 =
        analyze(&simulate_recording(&plan4.program(), &room), room.input_rate, &plan4, &AnalysisSettings::default())
            .unwrap();
    let err = splice_anchored(&m3, &raw4, 1, 0).unwrap_err();
    assert!(matches!(err, SpliceError::AnchorChanged { .. }), "{err:?}");
}

#[test]
fn default_plan_thd_captures_noise_gating_and_higher_harmonics_and_anchored_sub_timing() {
    use sph_core::filters::Biquad;

    let fs = 48_000.0;
    // 1. Default 0.5 s pre-roll plan: clean linear recording must report noise_limited THD
    //    (proving the k=7 noise window is no longer clipped off the front of the buffer).
    let plan = MeasurementPlan::new(48_000, &[0], &PlanSettings::default()).unwrap();
    let prog = plan.program();
    let mut rec_linear: Vec<f32> = prog.signal.clone();
    // Add tiny thermal noise (-90 dBFS).
    let mut seed: u64 = 0x1234_5678;
    for s in &mut rec_linear {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let u = ((seed >> 33) as f64 / (1u64 << 31) as f64) - 0.5;
        *s += (u * 3e-5) as f32;
    }
    let m_clean = analyze(&rec_linear, fs, &plan, &AnalysisSettings::default()).unwrap();
    assert!(!m_clean.thd.is_empty());
    assert!(
        m_clean.thd.iter().any(|t| t.noise_limited),
        "clean linear sweep on default plan must have noise-floor reference active: {:?}",
        m_clean.thd
    );

    // 2. Pure 5th-harmonic Chebyshev nonlinearity sin(5θ) = 16 sin^5(θ) - 20 sin^3(θ) + 5 sin(θ)
    //    at 2% amplitude on the default 0.5 s pre-roll plan (zero 2nd/3rd/4th harmonics!):
    //    k=5 lands at arrival - 0.644 s (negative lag) and must be recovered accurately.
    let amp = sph_core::db_to_lin(PlanSettings::default().level_dbfs);
    let rec_h5: Vec<f32> = prog
        .signal
        .iter()
        .map(|&x| {
            let v = x as f64;
            let u = v / amp;
            let h5 = 16.0 * u.powi(5) - 20.0 * u.powi(3) + 5.0 * u;
            (v + 0.02 * amp * h5) as f32
        })
        .collect();
    let m_h5 = analyze(&rec_h5, fs, &plan, &AnalysisSettings::default()).unwrap();
    let p_1k = m_h5.thd.iter().find(|t| (t.freq_hz - 1000.0).abs() < 1.0).unwrap();
    assert!(
        !p_1k.noise_limited && (p_1k.percent - 2.0).abs() < 0.35,
        "expected ~2.0% pure 5th-harmonic THD at 1 kHz, got {p_1k:?}"
    );

    // 3. single_anchored with a low-passed subwoofer (80 Hz LR4) must not lock onto HF noise.
    let sub_plan = MeasurementPlan::single_anchored(48_000, 1, 0, &PlanSettings::default()).unwrap();
    let sub_prog = sub_plan.program();
    let ch0 = sub_prog.channel_signal(0);
    let mut ch1 = sub_prog.channel_signal(1);
    Biquad::lowpass(fs, 80.0, std::f64::consts::FRAC_1_SQRT_2).process(&mut ch1);
    Biquad::lowpass(fs, 80.0, std::f64::consts::FRAC_1_SQRT_2).process(&mut ch1);
    let shift = 240usize; // 5.0 ms sub delay relative to anchor
    let mut rec_sub = vec![0.0f32; ch0.len() + shift];
    for (i, &v) in ch0.iter().enumerate() {
        rec_sub[i] += v as f32;
    }
    for (i, &v) in ch1.iter().enumerate() {
        rec_sub[i + shift] += v as f32;
    }
    let m_sub = analyze(&rec_sub, fs, &sub_plan, &AnalysisSettings::default()).unwrap();
    let sub_delay_ms = (m_sub.capture(1).unwrap().delay_s - m_sub.capture(0).unwrap().delay_s) * 1e3;
    // LR4 80 Hz adds ~4.5 ms group delay at bass frequencies, so total delay should be near ~9-12 ms (not random ±20 ms noise!).
    assert!(
        (4.0..=16.0).contains(&sub_delay_ms),
        "single_anchored subwoofer timing should track bass arrival, got {sub_delay_ms:.2} ms"
    );
}
