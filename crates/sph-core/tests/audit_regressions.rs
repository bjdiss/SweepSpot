//! Regression tests for core physics, DSP, and psychoacoustic audit fixes.

use sph_core::analysis::{analyze, AnalysisSettings};
use sph_core::assess::{assess, AssessOptions, ComponentKind, TakeInput};
use sph_core::channels::Role;
use sph_core::insights::{build_report, ReportOptions};
use sph_core::plan::{MeasurementPlan, PlanSettings};
use sph_core::room::Point3;
use sph_core::sim::{simulate_recording, SimRoom};

#[test]
fn multipoint_offcenter_takes_do_not_destroy_center_seat_image_score() {
    let roles = vec![Role::Left, Role::Right];
    let mut room = SimRoom::with_roles(&roles, 11);
    // Symmetric center seat: equal distances to L and R.
    room.mic = Point3::new(room.dims.width * 0.5, 3.2, 1.0);
    room.speakers[0].pos = Point3::new(room.dims.width * 0.5 - 1.1, 1.1, 1.0);
    room.speakers[1].pos = Point3::new(room.dims.width * 0.5 + 1.1, 1.1, 1.0);

    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let rec_center = simulate_recording(&plan.program(), &room);
    let m_center = analyze(&rec_center, room.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    let rep_opts = ReportOptions { roles: roles.clone(), channel_count: 2, ..Default::default() };
    let r_center = build_report(&m_center, None, &rep_opts);

    // Off-center seat 1 (+0.5 m right) and seat 2 (-0.5 m left) -> huge L/R distance asymmetry.
    let mut room_r = room.clone();
    room_r.mic.x += 0.5;
    let rec_r = simulate_recording(&plan.program(), &room_r);
    let m_r = analyze(&rec_r, room_r.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    let r_r = build_report(&m_r, None, &rep_opts);

    let mut room_l = room.clone();
    room_l.mic.x -= 0.5;
    let rec_l = simulate_recording(&plan.program(), &room_l);
    let m_l = analyze(&rec_l, room_l.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    let r_l = build_report(&m_l, None, &rep_opts);

    let opts = AssessOptions::default();
    let single = assess(&[TakeInput { measurement: &m_center, report: &r_center, calibration: None, point: 0 }], &opts);
    let multi = assess(
        &[
            TakeInput { measurement: &m_center, report: &r_center, calibration: None, point: 0 },
            TakeInput { measurement: &m_r, report: &r_r, calibration: None, point: 1 },
            TakeInput { measurement: &m_l, report: &r_l, calibration: None, point: 2 },
        ],
        &opts,
    );

    let img_single = single.components.iter().find(|c| c.kind == ComponentKind::Image).unwrap().value.unwrap();
    let img_multi = multi.components.iter().find(|c| c.kind == ComponentKind::Image).unwrap().value.unwrap();
    assert!(
        (img_single - img_multi).abs() < 1e-9,
        "off-center mic points must not degrade center-seat Image score: single={img_single:.3} multi={img_multi:.3}"
    );
    assert!(img_multi > 0.90, "symmetric center seat should retain high Image score, got {img_multi:.3}");
}

#[test]
fn thd_with_strong_seventh_harmonic_is_not_noise_limited() {
    let fs = 48_000.0;
    let plan = MeasurementPlan::new(48_000, &[0], &PlanSettings::default()).unwrap();
    let prog = plan.program();
    // Apply memoryless odd-order nonlinearity normalized to the sweep's peak amplitude so
    // strong 3rd (~2%) and 7th (~1%) harmonics are present cleanly.
    let peak = prog.signal.iter().fold(0.0f64, |m, &v| m.max((v as f64).abs())).max(1e-6);
    let mut rec = vec![0.0f32; prog.signal.len() + 2400];
    let delay = 1200usize;
    for (i, &s) in prog.signal.iter().enumerate() {
        let x = s as f64 / peak;
        let y = x + 0.08 * x.powi(3) + 0.12 * x.powi(7);
        rec[i + delay] = (y * peak * 0.5) as f32;
    }
    let m = analyze(&rec, fs, &plan, &AnalysisSettings::default()).unwrap();
    let mid_pts: Vec<_> = m.thd.iter().filter(|p| (100.0..=2_000.0).contains(&p.freq_hz)).collect();
    assert!(!mid_pts.is_empty());
    for p in &mid_pts {
        assert!(
            !p.noise_limited,
            "strong odd-order distortion at {:.0} Hz should not be flagged noise_limited (pct={:.3}%)",
            p.freq_hz, p.percent
        );
        assert!(p.percent > 0.5 && p.percent < 10.0, "unexpected THD at {:.0} Hz: {:.3}%", p.freq_hz, p.percent);
    }
}

#[test]
fn rate_mismatch_with_zero_drift_and_nonzero_drift_both_succeed() {
    let mut room = SimRoom::typical(2, 19);
    room.input_rate = 44_100.0;
    room.drift_ppm = 0.0;
    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let rec0 = simulate_recording(&plan.program(), &room);
    let m0 = analyze(&rec0, room.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    assert!(m0.clock_drift_ppm.abs() < 2.0, "zero drift mismatch: {}", m0.clock_drift_ppm);

    room.drift_ppm = 75.0;
    let rec1 = simulate_recording(&plan.program(), &room);
    let m1 = analyze(&rec1, room.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    assert!((m1.clock_drift_ppm - 75.0).abs() < 3.0, "75 ppm drift mismatch: {}", m1.clock_drift_ppm);
}

#[test]
fn bass_ringing_preserves_long_decay_beating_modes_and_ignores_silent_bands() {
    use sph_core::groupdelay::{bass_ringing_decays, ringing_decays, TimeFrequencyMap};
    use sph_core::response::window_ir;
    use std::f64::consts::PI;

    let fs = 48_000.0;
    let s = AnalysisSettings::default();
    let n = (1.5 * fs) as usize;
    let peak = (0.10 * fs) as usize;
    // 1. Single 60 Hz mode with true 20 dB decay = 320 ms (exp(-t / tau), 20 dB = ln(10) * tau).
    let tau = 0.320 / 10f64.ln();
    let mut ir = vec![0.0; n];
    ir[peak] = 1.0;
    for (k, slot) in ir[peak..n].iter_mut().enumerate() {
        let t = k as f64 / fs;
        *slot += 0.25 * (-t / tau).exp() * (2.0 * PI * 60.0 * t).sin();
    }
    let (win, wp) = window_ir(&ir, peak as f64, fs, s.ir_pre_s, s.ir_post_s);
    let decays = bass_ringing_decays(&win, wp, fs);
    let at60 = decays.iter().min_by(|a, b| (a.freq_hz - 60.0).abs().total_cmp(&(b.freq_hz - 60.0).abs())).unwrap();
    assert!(
        at60.decay_ms > 260.0 && at60.decay_ms < 380.0,
        "default ir_post_s should preserve 320 ms decay at 60 Hz, got {:.1} ms (open={})",
        at60.decay_ms,
        at60.open
    );

    // 2. Two beating modes (58 Hz + 62 Hz, beat null at 125 ms) with 300 ms decay: backward scan
    //    must not stop at the 125 ms beat null.
    let tau_beat = 0.300 / 10f64.ln();
    let mut ir_beat = vec![0.0; n];
    ir_beat[peak] = 1.0;
    for (k, slot) in ir_beat[peak..n].iter_mut().enumerate() {
        let t = k as f64 / fs;
        let env = (-t / tau_beat).exp();
        *slot += 0.2 * env * ((2.0 * PI * 58.0 * t).sin() + (2.0 * PI * 62.0 * t).sin());
    }
    let (win_b, wp_b) = window_ir(&ir_beat, peak as f64, fs, s.ir_pre_s, s.ir_post_s);
    let decays_b = bass_ringing_decays(&win_b, wp_b, fs);
    let at60_b = decays_b.iter().min_by(|a, b| (a.freq_hz - 60.0).abs().total_cmp(&(b.freq_hz - 60.0).abs())).unwrap();
    assert!(at60_b.decay_ms > 220.0, "beating modes must not truncate at 125 ms null, got {:.1} ms", at60_b.decay_ms);

    // 3. Silent band (-200 dB floor) must report 0 ms, open = false (not 400 ms open = true).
    let map =
        TimeFrequencyMap { freqs: vec![50.0], times_ms: vec![0.0, 100.0, 200.0, 400.0], values_db: vec![-200.0; 4] };
    let silent = ringing_decays(&map, 8.0);
    assert_eq!(silent[0].decay_ms, 0.0);
    assert!(!silent[0].open);
}

#[test]
fn empty_spectrum_and_sub_bin_smooth_band_db_behave_safely() {
    use sph_core::response::Spectrum;
    use sph_core::sum::smooth_band_db;

    let empty = Spectrum::from_power(Vec::new(), 1.0);
    let vals = empty.smoothed_db(&[50.0, 1000.0], 6.0, None);
    assert_eq!(vals.len(), 2);
    assert!(vals.iter().all(|v| v.is_finite()));

    // Sub-bin 1/12-octave query at 20.5 Hz (df = 2.0 Hz -> bin 10.25) should interpolate between
    // bin 10 (1.0) and bin 11 (9.0) -> 3.0 (+4.77 dB), not snap upward to bin 11 (+9.54 dB).
    let mut pw = vec![1.0; 30];
    pw[11] = 9.0;
    let out = smooth_band_db(&pw, 0, 2.0, &[20.5], 12.0);
    let expected = 10.0 * 3.0_f64.log10();
    assert!((out[0] - expected).abs() < 0.05, "got {:.2} dB vs expected {:.2} dB", out[0], expected);
}

#[test]
fn parabolic_offset_rejects_concave_up_and_calibration_distinguishes_umik_vs_generic() {
    use sph_core::calibration::Calibration;
    use sph_core::level::spl_offset_from_calibration;
    use sph_core::timing::parabolic_offset;

    // Concave-up triplet (minimum at center) must return 0.0, not step toward a trough.
    assert_eq!(parabolic_offset(5.0, 1.0, 4.0), 0.0);
    assert!(parabolic_offset(1.0, 5.0, 2.0) > 0.0);

    // UMIK-1 & UMIK-2 apply +30 dB REW correction; generic mic uses literal 94 - sens_factor.
    let umik = Calibration::parse("\"Sens Factor =-2.0dB, SERNO: 7012345\"\n1000 0.0\n", "7012345.txt").unwrap();
    assert!(umik.is_umik());
    assert!((spl_offset_from_calibration(&umik).unwrap() - 126.0).abs() < 1e-9);

    let generic = Calibration::parse("\"Sens Factor =-35.0dB\"\n1000 0.0\n", "dayton_umm6.txt").unwrap();
    assert!(!generic.is_umik());
    assert!((spl_offset_from_calibration(&generic).unwrap() - 129.0).abs() < 1e-9);
}

#[test]
fn shared_sub_detection_tolerates_half_db_lr_summing_mismatch_and_extraction_handles_level_drift() {
    use sph_core::stereo_sub::{detect_shared_sub, extract_stereo_sub};

    let mut room = SimRoom::stereo_shared_sub(33);
    // Simulate a realistic 0.45 dB L/R analog summing trim mismatch in the subwoofer plate amp.
    room.speakers[0].gain_db = 0.0;
    room.speakers[1].gain_db = 0.45;
    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let rec = simulate_recording(&plan.program(), &room);
    let m = analyze(&rec, room.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    let det = detect_shared_sub(&m, 0, 1).unwrap();
    assert!(det.detected, "0.45 dB L/R mismatch should still detect shared sub: {det:?}");

    // Two-pass extraction with +0.5 dB Pass-2 level drift should normalize HF gain before subtracting.
    let mut p1 = SimRoom::stereo_shared_sub(34);
    p1.shared_sub.as_mut().unwrap().muted = true;
    let rec1 = simulate_recording(&plan.program(), &p1);
    let m1 = analyze(&rec1, p1.input_rate, &plan, &AnalysisSettings::default()).unwrap();

    let mut p2 = SimRoom::stereo_shared_sub(34);
    p2.gain_db += 0.5;
    p2.seed += 1;
    let rec2 = simulate_recording(&plan.program(), &p2);
    let m2 = analyze(&rec2, p2.input_rate, &plan, &AnalysisSettings::default()).unwrap();

    let res = extract_stereo_sub(&m1, &m2, 0, 1, 2).expect("extraction with 0.5 dB drift succeeds");
    assert!(res.sub_snr_db > 20.0, "sub SNR too low after gain-normalized subtraction: {}", res.sub_snr_db);
}

#[test]
fn samples_f32_codec_rejects_truncated_byte_lengths() {
    #[derive(serde::Deserialize)]
    struct Wrap {
        #[serde(with = "sph_core::codec::samples_f32")]
        _v: Vec<f32>,
    }
    // 3 bytes ("AAAA") -> 3 % 4 != 0 must fail cleanly.
    let bad = r#"{"_v":"AAAA"}"#;
    assert!(serde_json::from_str::<Wrap>(bad).is_err());
}

#[test]
fn heatmap_at_current_cell_matches_analyze_with_auto_align_and_auto_crossover() {
    use sph_core::planner::{heatmap, Layout, LayoutPreset, MapKind};
    use sph_core::room::RoomDims;
    use std::sync::atomic::AtomicBool;

    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    lay.auto_align_subs = true;
    lay.auto_crossover = true;
    // Place sub asymmetrically so auto-align picks a non-trivial delay/polarity/gain.
    if let Some(sub) = lay.speakers.iter_mut().find(|s| s.role.is_sub()) {
        sub.pos = Point3::new(0.4, 5.2, 0.25);
    }
    let cancel = AtomicBool::new(false);
    let hm = heatmap(&lay, MapKind::Seat, 0.25, &cancel).expect("seat heatmap");
    // Find the cell closest to the current seat (cell i has center (i + 0.5) * width / nx).
    let ix = ((lay.seat.x / lay.room.width * hm.nx as f64).floor() as isize).clamp(0, hm.nx as isize - 1) as usize;
    let iy = ((lay.seat.y / lay.room.length * hm.ny as f64).floor() as isize).clamp(0, hm.ny as isize - 1) as usize;
    let cell_val = hm.values[iy * hm.nx + ix];
    assert!(cell_val.is_finite(), "current seat cell must be finite");
    let cur = hm.current.expect("hm.current");
    assert!(
        (cell_val - cur).abs() < 4.0,
        "seat heatmap at current cell ({cell_val:.1}) diverged from hm.current ({cur:.1}) with auto_align_subs",
    );
}

#[test]
fn double_gable_with_bay_validates_main_box_slope_run_and_has_unique_ceiling_kinds() {
    use sph_core::planner::WindowSpec;
    use sph_core::room::{Bay, RoomDims, SlopeWall};

    let bay = Bay {
        wall: SlopeWall::Left,
        offset: 0.0,
        opening: 2.0,
        front: 1.4,
        depth: 1.0,
        head_gap: 0.05,
        glass: WindowSpec::default(),
    };
    let room = RoomDims::double_gable(5.0, 6.0, 1.4, 2.8, 2.45).with_bay(Some(bay));
    // Main box width is 5.0 - 1.0 = 4.0 m -> max slope_run is 2.0 m, so 2.45 m is invalid!
    assert!(!room.is_valid(), "slope_run=2.45 exceeds half of main box width 4.0");

    // Valid apex DoubleGable with bay (slope_run = 2.0 == 0.5 * 4.0 -> 4 main slope planes + bay plane).
    let apex = RoomDims::double_gable(5.0, 6.0, 1.4, 2.8, 2.0).with_bay(Some(bay));
    assert!(apex.is_valid());
    let planes = apex.ceiling_planes();
    for (i, a) in planes.iter().enumerate() {
        for b in &planes[i + 1..] {
            assert_ne!(a.kind, b.kind, "duplicate RoomPlaneKind in ceiling_planes: {planes:?}");
        }
    }
}

#[test]
fn seat_only_optimizer_recenters_seat_between_asymmetric_fixed_mains() {
    use sph_core::planner::{optimize, Layout, LayoutPreset, OptimizeWhat};
    use sph_core::room::RoomDims;
    use std::sync::atomic::AtomicBool;

    let mut lay = Layout::preset(RoomDims::new(5.0, 6.0, 2.6), LayoutPreset::Stereo);
    // Shift fixed L/R speakers right by +0.7 m (midpoint at x = 3.2 m), seat starts at room center x = 2.5 m.
    lay.seat = Point3::new(2.5, 3.2, 1.0);
    lay.speakers[0].pos = Point3::new(2.2, 1.0, 1.0);
    lay.speakers[1].pos = Point3::new(4.2, 1.0, 1.0);
    let cancel = AtomicBool::new(false);
    let opt = optimize(&lay, OptimizeWhat { seat: true, mains: false, subs: false }, &cancel).unwrap();
    assert!(
        opt.seat.x > 2.8,
        "seat-only optimizer must unlock seat.x when fixed mains are off-center, got x={:.2}",
        opt.seat.x
    );
}

#[test]
fn bass_decay_ignores_above_modal_diffuse_reverb_and_tracks_real_modes() {
    use sph_core::analysis::{Measurement, SpeakerCapture};
    use std::f64::consts::PI;

    let fs = 48_000.0;
    let len = 32_768usize;
    let peak = 2_048usize;

    let synth_ir = |mode_t20_s: f64| -> Vec<f64> {
        let mut ir = vec![0.0; len];
        ir[peak] = 1.0;
        let tau_mode = mode_t20_s / 10f64.ln();
        // Normal diffuse upper-bass reverb at 290 Hz (T20 = 150 ms => RT60 = 0.45 s):
        // previously hijacked BassDecay and pinned every position to 0.0.
        let tau_diff = 0.150 / 10f64.ln();
        for (k, slot) in ir[peak..len].iter_mut().enumerate() {
            let t = k as f64 / fs;
            *slot += 0.22 * (-t / tau_mode).exp() * (2.0 * PI * 75.0 * t).sin();
            *slot += 0.18 * (-t / tau_diff).exp() * (2.0 * PI * 290.0 * t).sin();
        }
        ir
    };

    let run = |mode_t20_s: f64| {
        let ir = synth_ir(mode_t20_s);
        let mk_cap = |ch| SpeakerCapture {
            channel: ch,
            ir: ir.clone(),
            peak_in_ir: peak as f64,
            delay_s: 0.0,
            start_s: -(peak as f64) / fs,
            peak_amplitude: 1.0,
            snr_db: 70.0,
        };
        let m = Measurement {
            fs,
            input_rate: fs,
            reference_channel: 0,
            speakers: vec![mk_cap(0), mk_cap(1)],
            reference_last: None,
            probes: Vec::new(),
            thd: Vec::new(),
            clock_drift_ppm: 0.0,
            latency_s: 0.05,
            repeatability_db: Some(0.05),
            input_peak_dbfs: -15.0,
            sweep_band_hz: Some((10.0, 20_000.0)),
        };
        let ro = ReportOptions { roles: vec![Role::Left, Role::Right], channel_count: 2, ..Default::default() };
        let rep = build_report(&m, None, &ro);
        let a = assess(
            &[TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 }],
            &AssessOptions::default(),
        );
        let decay_q = a.components.iter().find(|c| c.kind == ComponentKind::BassDecay).unwrap().value.unwrap();
        let ring = a.system.as_ref().unwrap().ringing.unwrap();
        (decay_q, ring)
    };

    let (q_boomy, r_boomy) = run(0.280);
    let (q_clean, r_clean) = run(0.160);
    assert!(
        r_boomy.freq_hz <= 200.0 + 1e-6 && (r_boomy.freq_hz - 75.0).abs() < 20.0 && r_boomy.decay_ms > 230.0,
        "must catch the 75 Hz mode instead of 290 Hz diffuse reverb: {r_boomy:?}"
    );
    assert!(r_clean.freq_hz <= 200.0 + 1e-6, "clean placement must stay inside modal band <= 200 Hz: {r_clean:?}");
    assert!(q_clean > 0.70, "well-damped modal bass should score > 0.70, got {q_clean:.3}");
    assert!(
        q_clean > q_boomy + 0.15,
        "shorter 75 Hz modal decay must score clearly higher: clean={q_clean:.3} boomy={q_boomy:.3}"
    );
}

#[test]
fn planner_scores_early_reflections_and_avoids_false_100_on_cramped_walls() {
    use sph_core::freq_limits::RatingFreqLimits;
    use sph_core::planner::{
        analyze as plan_analyze, heatmap, Layout, LayoutPreset, MapKind, Panel, SpeakerKind, Wall, PANEL_WIDTH_M,
    };
    use sph_core::room::RoomDims;
    use sph_core::score::EqPlan;
    use std::sync::atomic::AtomicBool;

    // Reproduce the cramped layout: 3.8 × 4.3 × 2.62 m, speakers 30 cm from side walls,
    // seat 40 cm from rear wall, Full EQ.
    let room = RoomDims::new(3.8, 4.3, 2.62);
    let mut cramped = Layout::preset(room, LayoutPreset::StereoSub);
    cramped.area = 0;
    cramped.eq = EqPlan::Full;
    cramped.seat = Point3::new(1.90, 0.40, 0.90);
    cramped.speakers[0].pos = Point3::new(3.50, 2.94, 1.0);
    cramped.speakers[0].kind = SpeakerKind::Tower;
    cramped.speakers[1].pos = Point3::new(0.30, 2.94, 1.0);
    cramped.speakers[1].kind = SpeakerKind::Tower;
    cramped.speakers[2].pos = Point3::new(3.57, 3.91, 0.30);

    let a_cramped = plan_analyze(&cramped);
    let refl_cramped = a_cramped.scores.reflections.expect("early reflections scored");
    assert!(refl_cramped < 35.0, "30 cm side / 40 cm rear must score poorly on reflections, got {refl_cramped:.1}");
    assert!(
        a_cramped.scores.overall < 95.0,
        "cramped untreated layout must not report a deceptive 100 overall: {:.1}",
        a_cramped.scores.overall
    );

    // Moving speakers away from side walls and pulling seat off rear wall improves reflection score.
    let mut airy = cramped.clone();
    airy.seat = Point3::new(1.90, 1.25, 0.90);
    airy.speakers[0].pos = Point3::new(2.90, 3.20, 1.0);
    airy.speakers[1].pos = Point3::new(0.90, 3.20, 1.0);
    let a_airy = plan_analyze(&airy);
    assert!(
        a_airy.scores.reflections.unwrap() > refl_cramped + 10.0,
        "moving off walls must improve reflection score: cramped={refl_cramped:.1} airy={:.1}",
        a_airy.scores.reflections.unwrap()
    );

    // Adding acoustic panels at side-wall and rear-wall reflection points improves reflection score.
    let mut paneled = cramped.clone();
    for r in &a_cramped.reflections {
        let at = if matches!(r.wall, Wall::Left | Wall::Right) { r.y } else { r.x };
        paneled.panels.push(Panel { wall: r.wall, at, width: PANEL_WIDTH_M, coord: None });
    }
    paneled.panels.push(Panel { wall: Wall::Front, at: 1.90, width: 1.6, coord: None });
    let a_paneled = plan_analyze(&paneled);
    assert!(
        a_paneled.scores.reflections.unwrap() > refl_cramped + 15.0,
        "panels must improve reflection score: before={refl_cramped:.1} after={:.1}",
        a_paneled.scores.reflections.unwrap()
    );

    // Bass-only rating limits omit early reflections cleanly.
    let mut bass_only = cramped.clone();
    bass_only.rating_limits = RatingFreqLimits::new(Some(30.0), Some(200.0));
    assert_eq!(plan_analyze(&bass_only).scores.reflections, None);

    // Seat & speaker heatmaps agree with analyze() with reflections included.
    let mut fixed = cramped.clone();
    fixed.auto_align_subs = false;
    fixed.auto_crossover = false;
    let cancel = AtomicBool::new(false);
    let hm_seat = heatmap(&fixed, MapKind::Seat, 3.0, &cancel).unwrap();
    let (bx, by) = hm_seat.best.unwrap();
    let mut at = fixed.clone();
    (at.seat.x, at.seat.y) = (bx, by);
    let ix = ((bx / room.width * hm_seat.nx as f64) as usize).min(hm_seat.nx - 1);
    let iy = ((by / room.length * hm_seat.ny as f64) as usize).min(hm_seat.ny - 1);
    let cell = hm_seat.values[iy * hm_seat.nx + ix];
    let direct = plan_analyze(&at).scores.overall / 100.0;
    assert!((cell - direct).abs() < 1e-6, "seat heatmap {cell} != analyze {direct}");
}
