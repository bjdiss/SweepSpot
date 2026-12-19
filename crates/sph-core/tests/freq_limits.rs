//! Comprehensive integration, edge-case, and regression tests for configurable
//! measurement (sweep) and rating frequency limits.

use sph_core::analysis::{analyze, AnalysisSettings, Measurement, SpeakerCapture};
use sph_core::assess::{assess, AssessOptions, ComponentKind, TakeInput};
use sph_core::bass_breakdown::MeasuredBassContext;
use sph_core::chain::evaluate as evaluate_chain;
use sph_core::channels::Role;
use sph_core::crossover::{recommend_crossover, DEFAULT_CANDIDATES_HZ};
use sph_core::fft::{irfft, rfft};
use sph_core::filters::Biquad;
use sph_core::freq_limits::{RatingFreqLimits, SweepFreqLimits};
use sph_core::insights::{bass_grid, build_report, ReportOptions};
use sph_core::linking::{link, splice_anchored};
use sph_core::plan::{MeasurementPlan, PlanSettings};
use sph_core::room::fit_in_band;
use sph_core::sim::{simulate_recording, SimRoom};
use sph_core::sweep::{Sweep, SweepSpec};
use std::collections::BTreeMap;

const FS: f64 = 48_000.0;

/// Build a clean broadband impulse IR (length `len`, impulse at `peak_idx`).
fn clean_ir(len: usize, peak_idx: usize) -> Vec<f64> {
    let mut ir = vec![0.0; len];
    ir[peak_idx] = 1.0;
    ir
}

/// Apply a zero-phase spectral gain change `gain_db` strictly inside `[f_lo, f_hi]` Hz
/// with smooth cosine tapers inside that window so frequencies outside `[f_lo, f_hi]` are
/// bit-for-bit untouched.
fn apply_strict_band_gain_db(ir: &[f64], fs: f64, f_lo: f64, f_hi: f64, gain_db: f64) -> Vec<f64> {
    let n = ir.len().next_power_of_two();
    let mut spec = rfft(ir, n);
    let df = fs / n as f64;
    let mid = 0.5 * (f_lo + f_hi);
    let half = 0.5 * (f_hi - f_lo);
    for (k, bin) in spec.iter_mut().enumerate() {
        let f = k as f64 * df;
        if f > f_lo && f < f_hi {
            // Smooth Hann window strictly supported on (f_lo, f_hi).
            let u = ((f - mid) / half).clamp(-1.0, 1.0);
            let w = 0.5 * (1.0 + (std::f64::consts::PI * u).cos());
            *bin *= sph_core::db_to_lin(gain_db * w);
        }
    }
    let mut out = irfft(spec, n);
    out.truncate(ir.len());
    out
}

fn make_capture(channel: usize, ir: Vec<f64>, peak_idx: usize) -> SpeakerCapture {
    SpeakerCapture {
        channel,
        ir,
        peak_in_ir: peak_idx as f64,
        delay_s: 0.0,
        start_s: -(peak_idx as f64) / FS,
        peak_amplitude: 1.0,
        snr_db: 70.0,
    }
}

fn make_stereo_measurement(
    ir_l: Vec<f64>,
    ir_r: Vec<f64>,
    peak_idx: usize,
    sweep_band: Option<(f64, f64)>,
) -> Measurement {
    Measurement {
        fs: FS,
        input_rate: FS,
        reference_channel: 0,
        speakers: vec![make_capture(0, ir_l, peak_idx), make_capture(1, ir_r, peak_idx)],
        reference_last: None,
        probes: Vec::new(),
        thd: Vec::new(),
        clock_drift_ppm: 0.0,
        latency_s: 0.05,
        repeatability_db: Some(0.05),
        input_peak_dbfs: -15.0,
        sweep_band_hz: sweep_band,
    }
}

fn eval_stereo(
    m: &Measurement,
    limits: RatingFreqLimits,
) -> (sph_core::insights::MeasurementReport, sph_core::assess::Assessment) {
    let ro = ReportOptions {
        channel_count: 2,
        roles: vec![Role::Left, Role::Right],
        freq_limits: limits,
        ..Default::default()
    };
    let rep = build_report(m, None, &ro);
    let ao = AssessOptions { crossover_hz: None, align_subs: false, freq_limits: limits, ..Default::default() };
    let take = TakeInput { measurement: m, report: &rep, calibration: None, point: 0 };
    let assessment = assess(&[take], &ao);
    (rep, assessment)
}

#[test]
fn small_speakers_32hz_dip_ignored_above_50hz_limit() {
    let len = 32_768;
    // Center the impulse so zero-phase band-limited edits have zero circular wraparound.
    let peak = 16_384;
    let base_ir = clean_ir(len, peak);
    // Strict -18 dB dip centered at 32 Hz, strictly confined to 24..40 Hz
    // (leaves >= 47 Hz untouched even after 1/6-octave smoothing at 50 Hz).
    let dip32_ir = apply_strict_band_gain_db(&base_ir, FS, 24.0, 40.0, -18.0);
    // In-band -14 dB dip centered at 75 Hz (65..85 Hz).
    let dip75_ir = apply_strict_band_gain_db(&base_ir, FS, 65.0, 85.0, -14.0);

    let m_clean = make_stereo_measurement(base_ir.clone(), base_ir.clone(), peak, Some((10.0, 20_000.0)));
    let m_dip32 = make_stereo_measurement(dip32_ir.clone(), dip32_ir.clone(), peak, Some((10.0, 20_000.0)));
    let m_dip75 = make_stereo_measurement(dip75_ir.clone(), dip75_ir.clone(), peak, Some((10.0, 20_000.0)));

    // 1. Without a 50 Hz floor (e.g. 25 Hz floor), the 32 Hz dip clearly degrades the score.
    let lim_25 = RatingFreqLimits::new(Some(25.0), None);
    let (rep_clean_25, a_clean_25) = eval_stereo(&m_clean, lim_25);
    let (rep_dip32_25, a_dip32_25) = eval_stereo(&m_dip32, lim_25);
    let sv_clean_25 = a_clean_25.system.as_ref().unwrap();
    let sv_dip32_25 = a_dip32_25.system.as_ref().unwrap();
    assert!(
        sv_dip32_25.roughness_db > sv_clean_25.roughness_db + 1.0,
        "32 Hz dip must increase roughness when rated from 25 Hz: clean={} dip32={}",
        sv_clean_25.roughness_db,
        sv_dip32_25.roughness_db
    );
    assert!(
        a_dip32_25.score < a_clean_25.score - 2.0,
        "32 Hz dip must lower position score when rated from 25 Hz: clean={} dip32={}",
        a_clean_25.score,
        a_dip32_25.score
    );
    assert!(rep_dip32_25.speakers[0].bass_rough_db > rep_clean_25.speakers[0].bass_rough_db + 1.0);

    // 2. With a 50 Hz lower rating limit, the 32 Hz dip has ZERO effect on score, roughness, or hints.
    let lim_50 = RatingFreqLimits::new(Some(50.0), None);
    let (rep_clean_50, a_clean_50) = eval_stereo(&m_clean, lim_50);
    let (rep_dip32_50, a_dip32_50) = eval_stereo(&m_dip32, lim_50);
    let sv_clean_50 = a_clean_50.system.as_ref().unwrap();
    let sv_dip32_50 = a_dip32_50.system.as_ref().unwrap();
    assert_eq!(sv_dip32_50.band.0, 50.0);
    assert!(
        (sv_dip32_50.roughness_db - sv_clean_50.roughness_db).abs() < 1e-3,
        "32 Hz dip leaked into >=50 Hz roughness: clean={} dip32={}",
        sv_clean_50.roughness_db,
        sv_dip32_50.roughness_db
    );
    assert!(
        (a_dip32_50.score - a_clean_50.score).abs() < 0.05,
        "32 Hz dip must not affect score with 50 Hz limit: clean={} dip32={}",
        a_clean_50.score,
        a_dip32_50.score
    );
    assert!(
        (rep_dip32_50.speakers[0].bass_rough_db - rep_clean_50.speakers[0].bass_rough_db).abs() < 1e-3,
        "32 Hz dip leaked into per-speaker bass roughness"
    );
    assert!(rep_dip32_50.speakers[0].dip.is_none(), "32 Hz dip must not emit a dip hint above 50 Hz");
    assert_eq!(rep_dip32_50.speakers[0].bass_band, Some((50.0, 300.0)));

    // 3. Meanwhile, an in-band dip at 75 Hz MUST still degrade the score with the 50 Hz limit.
    let (rep_dip75_50, a_dip75_50) = eval_stereo(&m_dip75, lim_50);
    assert!(a_dip75_50.system.as_ref().unwrap().roughness_db > sv_clean_50.roughness_db + 1.0);
    assert!(a_dip75_50.score < a_clean_50.score - 2.0);
    let dip = rep_dip75_50.speakers[0].dip.expect("75 Hz dip should be reported");
    assert!((dip.freq_hz - 75.0).abs() < 8.0, "expected dip near 75 Hz, got {}", dip.freq_hz);
}

#[test]
fn ringing_outside_rating_limits_is_ignored() {
    let len = 32_768;
    let peak = 2_048;

    // Strong high-Q resonance at 32 Hz (rings > 250 ms).
    let mut res32 = clean_ir(len, peak);
    Biquad::peaking(FS, 32.0, 12.0, 12.0).process(&mut res32);
    let m32 = make_stereo_measurement(res32.clone(), res32, peak, Some((10.0, 20_000.0)));

    let (_, a_25) = eval_stereo(&m32, RatingFreqLimits::new(Some(25.0), None));
    let (_, a_50) = eval_stereo(&m32, RatingFreqLimits::new(Some(50.0), None));
    let r_25 = a_25.system.as_ref().unwrap().ringing.unwrap();
    let r_50 = a_50.system.as_ref().unwrap().ringing.unwrap();
    assert!(r_25.freq_hz < 45.0 && r_25.decay_ms > 150.0, "expected long 32 Hz ringing from 25 Hz: {r_25:?}");
    assert!(
        r_50.freq_hz >= 50.0 && r_50.decay_ms < r_25.decay_ms - 80.0,
        "50 Hz limit must ignore 32 Hz ring: {r_50:?}"
    );

    // Strong high-Q resonance at 185 Hz (inside the 20–200 Hz modal band) ignored when upper rating limit is 130 Hz.
    let mut res185 = clean_ir(len, peak);
    Biquad::peaking(FS, 185.0, 25.0, 14.0).process(&mut res185);
    let m185 = make_stereo_measurement(res185.clone(), res185, peak, Some((10.0, 20_000.0)));

    let (_, a_full) = eval_stereo(&m185, RatingFreqLimits::default());
    let (_, a_130) = eval_stereo(&m185, RatingFreqLimits::new(None, Some(130.0)));
    let r_full = a_full.system.as_ref().unwrap().ringing.unwrap();
    let r_130 = a_130.system.as_ref().unwrap().ringing.unwrap();
    assert!(r_full.freq_hz > 165.0 && r_full.decay_ms > 100.0, "expected 185 Hz ringing: {r_full:?}");
    assert!(r_130.freq_hz <= 130.0 + 1e-6 && r_130.decay_ms < r_full.decay_ms - 60.0, "130 Hz cap failed: {r_130:?}");
}

#[test]
fn upper_rating_limit_controls_tonal_balance_band() {
    let len = 32_768;
    let peak = 16_384;
    let clean = clean_ir(len, peak);
    // +14 dB peak around 10 kHz and +14 dB peak around 15.5 kHz (clearly off the falling Harman target).
    let anomaly_10k = apply_strict_band_gain_db(&clean, FS, 8_000.0, 11_500.0, 14.0);
    let anomaly_15k = apply_strict_band_gain_db(&clean, FS, 13_500.0, 17_500.0, 14.0);

    let m_clean = make_stereo_measurement(clean.clone(), clean, peak, Some((10.0, 20_000.0)));
    let m_10k = make_stereo_measurement(anomaly_10k.clone(), anomaly_10k, peak, Some((10.0, 20_000.0)));
    let m_15k = make_stereo_measurement(anomaly_15k.clone(), anomaly_15k, peak, Some((10.0, 20_000.0)));

    // Default Auto (up to 12 kHz) penalizes 10 kHz anomaly but ignores 15 kHz anomaly.
    let (rc_def, _) = eval_stereo(&m_clean, RatingFreqLimits::default());
    let (r10_def, _) = eval_stereo(&m_10k, RatingFreqLimits::default());
    let (r15_def, _) = eval_stereo(&m_15k, RatingFreqLimits::default());
    assert!(r10_def.speakers[0].tonal.unwrap().target_rms_db > rc_def.speakers[0].tonal.unwrap().target_rms_db + 0.5);
    assert!(
        (r15_def.speakers[0].tonal.unwrap().target_rms_db - rc_def.speakers[0].tonal.unwrap().target_rms_db).abs()
            < 0.05
    );

    // Setting max_hz = 6 kHz ignores the 10 kHz anomaly completely.
    let lim_6k = RatingFreqLimits::new(None, Some(6_000.0));
    let (rc_6k, a_c_6k) = eval_stereo(&m_clean, lim_6k);
    let (r10_6k, a_10_6k) = eval_stereo(&m_10k, lim_6k);
    assert!(
        (r10_6k.speakers[0].tonal.unwrap().target_rms_db - rc_6k.speakers[0].tonal.unwrap().target_rms_db).abs() < 0.02
    );
    assert!((a_10_6k.score - a_c_6k.score).abs() < 0.1);
    assert_eq!(r10_6k.speakers[0].tonal_band, Some((300.0, 6_000.0)));

    // Explicitly raising max_hz to 18 kHz makes the 15 kHz anomaly count.
    let lim_18k = RatingFreqLimits::new(None, Some(18_000.0));
    let (rc_18k, _) = eval_stereo(&m_clean, lim_18k);
    let (r15_18k, _) = eval_stereo(&m_15k, lim_18k);
    assert!(r15_18k.speakers[0].tonal.unwrap().target_rms_db > rc_18k.speakers[0].tonal.unwrap().target_rms_db + 0.4);
}

#[test]
fn bass_only_and_mid_treble_only_limits_drop_unrelated_components_without_fake_scores() {
    let len = 32_768;
    let peak = 2_048;
    let ir = clean_ir(len, peak);
    let m = make_stereo_measurement(ir.clone(), ir, peak, Some((10.0, 20_000.0)));

    // Bass-only rating (30–250 Hz): Tonal & Reflections drop out cleanly.
    let (rep_bass, a_bass) = eval_stereo(&m, RatingFreqLimits::new(Some(30.0), Some(250.0)));
    assert!(a_bass.system.is_some());
    assert!(a_bass.component(ComponentKind::BassSmoothness).unwrap().value.is_some());
    assert!(a_bass.component(ComponentKind::Tonal).unwrap().value.is_none());
    assert!(a_bass.component(ComponentKind::Reflections).unwrap().value.is_none());
    assert!(rep_bass.speakers[0].score.bass.is_some());
    assert!(rep_bass.speakers[0].score.tonal.is_none());
    assert!(rep_bass.speakers[0].score.reflections.is_none());
    assert!(a_bass.score.is_finite() && (0.0..=100.0).contains(&a_bass.score));

    // Mid/treble-only rating (400–8000 Hz): Bass drops out completely (no fake 100% bass score!).
    let (rep_mid, a_mid) = eval_stereo(&m, RatingFreqLimits::new(Some(400.0), Some(8_000.0)));
    assert!(a_mid.system.is_none());
    assert!(a_mid.component(ComponentKind::BassSmoothness).unwrap().value.is_none());
    assert!(a_mid.component(ComponentKind::BassDecay).unwrap().value.is_none());
    assert!(a_mid.component(ComponentKind::BassLevel).unwrap().value.is_none());
    assert!(a_mid.component(ComponentKind::Tonal).unwrap().value.is_some());
    assert!(a_mid.component(ComponentKind::Reflections).unwrap().value.is_some());
    assert_eq!(a_mid.component(ComponentKind::BassSmoothness).unwrap().detail, "outside rating band");

    let sp = &rep_mid.speakers[0];
    assert!(sp.bass_band.is_none());
    assert!(sp.score.bass.is_none(), "bass must be None when outside rating band, not a fake 1.0");
    assert!(sp.score.ringing.is_none());
    // Verify SpeakerScore.total equals exact weighted average of reflections + tonal alone.
    let expected_total = sph_core::score::weighted(&[
        (sp.score.reflections, sph_core::score::SW_REFLECTIONS),
        (sp.score.tonal, sph_core::score::SW_TONAL),
    ]);
    assert!((sp.score.total - expected_total).abs() < 1e-9, "{} vs {expected_total}", sp.score.total);
}

#[test]
fn degenerate_and_malformed_limits_never_panic_or_produce_nan() {
    let len = 16_384;
    let peak = 1_024;
    let ir = clean_ir(len, peak);
    let m = make_stereo_measurement(ir.clone(), ir, peak, Some((10.0, 20_000.0)));

    let cases = [
        RatingFreqLimits { min_hz: Some(5_000.0), max_hz: Some(50.0) },
        RatingFreqLimits { min_hz: Some(100.0), max_hz: Some(100.0) },
        RatingFreqLimits { min_hz: Some(-100.0), max_hz: Some(-5.0) },
        RatingFreqLimits { min_hz: Some(f64::NAN), max_hz: Some(f64::INFINITY) },
        RatingFreqLimits { min_hz: Some(f64::NEG_INFINITY), max_hz: Some(f64::NAN) },
        RatingFreqLimits { min_hz: Some(1.0), max_hz: Some(999_999.0) },
        RatingFreqLimits { min_hz: Some(19_500.0), max_hz: Some(20_000.0) },
        RatingFreqLimits { min_hz: Some(20.0), max_hz: Some(22.0) },
    ];
    for lim in cases {
        let (rep, a) = eval_stereo(&m, lim);
        assert!(a.score.is_finite() && (0.0..=100.0).contains(&a.score), "bad score for {lim:?}: {}", a.score);
        for sp in &rep.speakers {
            assert!(sp.score.total.is_finite(), "non-finite speaker score for {lim:?}");
            assert!(sp.bass_rough_db.is_finite(), "non-finite roughness for {lim:?}");
        }
    }

    // Malformed SweepSpec values never panic, never exceed Nyquist, and never produce NaNs.
    let bad_specs = [
        SweepSpec { f_start: f64::NAN, f_end: f64::INFINITY, duration_s: -1.0, fade_in_s: f64::NAN, fade_out_s: -5.0 },
        SweepSpec { f_start: 30_000.0, f_end: 50_000.0, duration_s: 2.0, ..Default::default() },
        SweepSpec { f_start: 5_000.0, f_end: 500.0, duration_s: 1.0, ..Default::default() },
        SweepSpec { f_start: -20.0, f_end: 0.0, duration_s: 0.0, ..Default::default() },
    ];
    for spec in bad_specs {
        let sw = Sweep::synchronized(&spec, 44_100.0);
        assert!(!sw.is_empty());
        assert!(sw.f_start >= 1.0 && sw.f_end > sw.f_start && sw.f_end <= 0.45 * 44_100.0 + 1e-6);
        assert!(sw.samples.iter().all(|v| v.is_finite() && v.abs() <= 1.0 + 1e-9));
    }
}

#[test]
fn custom_sweep_limits_end_to_end_full_fast_tail_and_single_anchored() {
    let roles = [Role::Left, Role::Right];
    let mut room = SimRoom::with_roles(&roles, 19);
    room.drift_ppm = 45.0;
    room.input_rate = 44_100.0;
    let truth_dt = (room.speakers[1].pos.dist(&room.mic) - room.speakers[0].pos.dist(&room.mic)) / room.speed_of_sound;

    // 1. Small-speaker sweep 50 Hz – 16 kHz: full, fast_tail, and single_anchored + splice.
    let sw_50_16k = PlanSettings { sweep: SweepFreqLimits::new(50.0, 16_000.0).to_sweep_spec(), ..Default::default() };
    let p_full = MeasurementPlan::new(48_000, &[0, 1], &sw_50_16k).unwrap();
    let m_full =
        analyze(&simulate_recording(&p_full.program(), &room), room.input_rate, &p_full, &AnalysisSettings::default())
            .unwrap();
    let band = m_full.sweep_band_hz.expect("sweep_band_hz should be recorded");
    assert!((band.0 - 50.0).abs() < 1e-6 && (band.1 - 16_000.0).abs() < 1e-6);
    assert!((m_full.capture(1).unwrap().delay_s - truth_dt).abs() < 30e-6);
    assert!(m_full.repeatability_db.unwrap() < 0.5, "repeatability {:?}", m_full.repeatability_db);

    let p_fast = MeasurementPlan::fast_tail(48_000, &[0, 1], &sw_50_16k).unwrap();
    let m_fast =
        analyze(&simulate_recording(&p_fast.program(), &room), room.input_rate, &p_fast, &AnalysisSettings::default())
            .unwrap();
    assert!((m_fast.capture(1).unwrap().delay_s - truth_dt).abs() < 30e-6);
    assert!(m_fast.repeatability_db.unwrap() < 0.5, "fast_tail repeatability {:?}", m_fast.repeatability_db);

    let p_single = MeasurementPlan::single_anchored(48_000, 1, 0, &sw_50_16k).unwrap();
    let m_single = analyze(
        &simulate_recording(&p_single.program(), &room),
        room.input_rate,
        &p_single,
        &AnalysisSettings::default(),
    )
    .unwrap();
    let spliced = splice_anchored(&m_full, &m_single, 1, 0).expect("splice must succeed on 50–16k sweep");
    assert_eq!(spliced.measurement.sweep_band_hz, Some((50.0, 16_000.0)));

    // 2. Narrow midband sweep 150 Hz – 4 kHz with fast_tail (tests shared_timing_band & repeatability).
    let sw_mid = PlanSettings { sweep: SweepFreqLimits::new(150.0, 4_000.0).to_sweep_spec(), ..Default::default() };
    let p_mid = MeasurementPlan::fast_tail(48_000, &[0, 1], &sw_mid).unwrap();
    let m_mid =
        analyze(&simulate_recording(&p_mid.program(), &room), room.input_rate, &p_mid, &AnalysisSettings::default())
            .unwrap();
    assert!((m_mid.capture(1).unwrap().delay_s - truth_dt).abs() < 100e-6);
    assert!(m_mid.repeatability_db.unwrap() < 0.5, "narrow fast_tail repeatability {:?}", m_mid.repeatability_db);

    // 3. Sub-only sweep 20 Hz – 500 Hz: fast_tail falls back from HF chirp to matched sweep cleanly.
    let sw_sub = PlanSettings { sweep: SweepFreqLimits::new(20.0, 500.0).to_sweep_spec(), ..Default::default() };
    let p_sub = MeasurementPlan::fast_tail(48_000, &[0, 1], &sw_sub).unwrap();
    assert!(p_sub.chirp.is_none(), "fast_tail must fall back to matched sweep when sweep ends below 1.5 kHz");
    let m_sub =
        analyze(&simulate_recording(&p_sub.program(), &room), room.input_rate, &p_sub, &AnalysisSettings::default())
            .unwrap();
    assert!(m_sub.repeatability_db.unwrap() < 0.5, "sub-only repeatability {:?}", m_sub.repeatability_db);
}

#[test]
fn narrow_sweep_clamps_rating_bands_and_chain_check_and_linking() {
    let roles = [Role::Left, Role::Right];
    let mut room = SimRoom::with_roles(&roles, 42);
    room.drift_ppm = 10.0;

    // Sweep starting at 60 Hz, ending at 12 kHz.
    let settings = PlanSettings { sweep: SweepFreqLimits::new(60.0, 12_000.0).to_sweep_spec(), ..Default::default() };
    let plan = MeasurementPlan::new(48_000, &[0, 1], &settings).unwrap();
    let m1 = analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
        .unwrap();
    room.seed += 1;
    let m2 = analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
        .unwrap();

    // Auto ratings automatically clamp low edge >= 60 Hz (sweep_band_hz.0).
    let (rep_auto, a_auto) = eval_stereo(&m1, RatingFreqLimits::default());
    assert!(a_auto.system.as_ref().unwrap().band.0 >= 60.0);
    assert!(rep_auto.speakers[0].bass_band.unwrap().0 >= 60.0);

    // Requesting a wider rating limit (30–18k) on a 60–12k recording clamps to 60–12k so
    // unmeasured deconvolution roll-off never corrupts scores.
    let (rep_wide, a_wide) = eval_stereo(&m1, RatingFreqLimits::new(Some(30.0), Some(18_000.0)));
    assert_eq!(a_wide.system.as_ref().unwrap().band.0, 60.0);
    assert_eq!(rep_wide.speakers[0].bass_band, Some((60.0, 300.0)));
    assert_eq!(rep_wide.speakers[0].tonal_band, Some((300.0, 12_000.0)));

    // Linking two identical narrow-band runs (150 Hz – 5 kHz) must NOT false-trigger mic moved.
    let narrow = PlanSettings { sweep: SweepFreqLimits::new(150.0, 5_000.0).to_sweep_spec(), ..Default::default() };
    let pn = MeasurementPlan::new(48_000, &[0, 1], &narrow).unwrap();
    let mn1 =
        analyze(&simulate_recording(&pn.program(), &room), room.input_rate, &pn, &AnalysisSettings::default()).unwrap();
    room.seed += 1;
    let mn2 =
        analyze(&simulate_recording(&pn.program(), &room), room.input_rate, &pn, &AnalysisSettings::default()).unwrap();
    let lnk = link(&mn1, None, &mn2, None, &[], &[], room.speed_of_sound);
    assert!(!lnk.mic_moved_suspected, "narrow sweep triggered false mic move: {lnk:?}");
    assert!(lnk.changes.iter().all(|c| c.unchanged), "narrow sweep linking changes: {lnk:?}");

    // Chain check on a linear room with a custom 60 Hz – 10 kHz sweep must pass cleanly.
    let cc_plan = MeasurementPlan::chain_check(48_000, 0, &settings, &[-10.0, -20.0]);
    let cc_m = analyze(
        &simulate_recording(&cc_plan.program(), &room),
        room.input_rate,
        &cc_plan,
        &AnalysisSettings::default(),
    )
    .unwrap();
    let cc_rep = evaluate_chain(&cc_m, None).unwrap();
    assert!(cc_rep.ok, "linear chain check failed on custom sweep: {:?}", cc_rep.problems);
    let _ = m2;
}

#[test]
fn sub_alignment_breakdown_crossover_and_room_fit_respect_freq_limits() {
    let roles = [Role::Left, Role::Right, Role::Sub];
    let room = SimRoom::with_roles(&roles, 77);
    let plan = MeasurementPlan::new(48_000, &[0, 1, 2], &PlanSettings::default()).unwrap();
    let m = analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
        .unwrap();

    let lim = RatingFreqLimits::new(Some(50.0), None);
    let ro = ReportOptions { channel_count: 3, roles: roles.to_vec(), freq_limits: lim, ..Default::default() };
    let rep = build_report(&m, None, &ro);
    let ao = AssessOptions { crossover_hz: Some(80.0), align_subs: true, freq_limits: lim, ..Default::default() };
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let a = assess(&[take], &ao);
    let sv = a.system.as_ref().unwrap();
    assert_eq!(sv.band.0, 50.0);
    assert!(sv.alignment.is_some());

    // MeasuredBassContext matches SystemView's band and roughness.
    let ctx = MeasuredBassContext::new("Pos 1", &[take], &ao, sv.alignment.clone()).unwrap();
    let bd = ctx.evaluate(&[], true, None);
    assert_eq!(bd.band, sv.band);
    assert!(
        (bd.roughness_db - sv.roughness_db).abs() < 0.05,
        "breakdown={} vs sv={}",
        bd.roughness_db,
        sv.roughness_db
    );

    // Crossover recommendation succeeds with 50 Hz limit and returns None cleanly when bass is excluded.
    let xrec = recommend_crossover(&[take], &ao, &DEFAULT_CANDIDATES_HZ);
    assert!(xrec.is_some());
    let ao_high = AssessOptions { freq_limits: RatingFreqLimits::new(Some(400.0), None), ..ao.clone() };
    assert!(recommend_crossover(&[take], &ao_high, &DEFAULT_CANDIDATES_HZ).is_none());

    // Room fit respects custom bass band (50–250 Hz).
    let measured: BTreeMap<usize, Vec<f64>> = rep.speakers.iter().map(|s| (s.channel, s.bass_db.clone())).collect();
    let rf = fit_in_band(&room.geometry(), &bass_grid(), &measured, room.speed_of_sound, sv.band).unwrap();
    assert!(rf.grid[0] >= 50.0 - 1e-6, "room fit grid started below 50 Hz: {}", rf.grid[0]);
}

#[test]
fn planner_rating_limits_affect_bass_and_overall_scores() {
    use sph_core::planner::{analyze as plan_analyze, analyze_drag, Layout, LayoutPreset};
    use sph_core::room::RoomDims;
    use sph_core::score::bass_target_roughness;

    // Stereo + sub: Auto defaults to 30–200 Hz.
    let mut lay_sub = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    let a_auto = plan_analyze(&lay_sub);
    assert_eq!(a_auto.scores.bass_band, Some((30.0, 200.0)));
    assert!(a_auto.scores.boundary_available);

    // Stereo without sub: Auto defaults to 50–200 Hz.
    let mut lay_stereo = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let a_st_auto = plan_analyze(&lay_stereo);
    assert_eq!(a_st_auto.scores.bass_band, Some((50.0, 200.0)));
    assert!(a_st_auto.scores.boundary_available);

    // Lowering rating min below bookshelf floor (25 Hz) expands stereo-only scoring down to 25 Hz.
    lay_stereo.rating_limits = RatingFreqLimits::new(Some(25.0), None);
    let a_st_25 = plan_analyze(&lay_stereo);
    assert_eq!(a_st_25.scores.bass_band, Some((25.0, 200.0)));
    assert!((a_st_25.scores.rough_db - a_st_auto.scores.rough_db).abs() > 1e-3);

    // Custom band (65–140 Hz): bass roughness must match bass_target_roughness over the exact in-band slice.
    lay_sub.rating_limits = RatingFreqLimits::new(Some(65.0), Some(140.0));
    let a_band = plan_analyze(&lay_sub);
    assert_eq!(a_band.scores.bass_band, Some((65.0, 140.0)));
    let curve_slice: Vec<f64> =
        a_band.curve.iter().filter(|&&(f, _)| (65.0..=140.0).contains(&f)).map(|&(_, y)| y).collect();
    let target_slice: Vec<f64> =
        a_band.target_curve.iter().filter(|&&(f, _)| (65.0..=140.0).contains(&f)).map(|&(_, y)| y).collect();
    let expected_rough = bass_target_roughness(&curve_slice, &target_slice, lay_sub.eq);
    assert!(
        (a_band.scores.rough_db - expected_rough).abs() < 1e-6,
        "planner rough_db={} != expected in-band rough={}",
        a_band.scores.rough_db,
        expected_rough
    );
    assert!(
        (a_band.scores.overall - a_auto.scores.overall).abs() > 1e-3
            || (a_band.scores.bass - a_auto.scores.bass).abs() > 1e-3,
        "custom rating range should change planner bass/overall scores"
    );

    // Live drag analysis also respects rating_limits.
    let a_drag = analyze_drag(&lay_sub, Some(a_band.effective_crossover_hz));
    assert_eq!(a_drag.scores.bass_band, Some((65.0, 140.0)));

    // Setting a high treble cap (e.g. 10 kHz for Measure mode) must NOT alter planner bass scoring vs Auto.
    lay_sub.rating_limits = RatingFreqLimits::new(None, Some(10_000.0));
    let a_10k = plan_analyze(&lay_sub);
    assert_eq!(a_10k.scores.bass_band, a_auto.scores.bass_band);
    assert!((a_10k.scores.rough_db - a_auto.scores.rough_db).abs() < 1e-9);
    assert!((a_10k.scores.overall - a_auto.scores.overall).abs() < 1e-9);
}

#[test]
fn planner_rating_limits_excluding_bass_omits_bass_cleanly() {
    use sph_core::planner::{analyze as plan_analyze, Layout, LayoutPreset, PlannedSpeaker};
    use sph_core::room::{Point3, RoomDims};

    // 300 Hz+ excludes both bass (<= 200 Hz) and boundary (<= 300 Hz, needs >= 1.25x span).
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    lay.rating_limits = RatingFreqLimits::new(Some(300.0), None);
    let a = plan_analyze(&lay);
    assert_eq!(a.scores.bass_band, None);
    assert_eq!(a.scores.consistency, None);
    assert!(!a.scores.boundary_available);
    assert_eq!(a.sub_align_rms_before_db, None, "sub alignment must skip when bass is outside rating range");
    assert!(a.bass_components.iter().all(|c| c.rough_db.is_none()), "unscored components must report None rough_db");
    assert!(
        a.scores.overall.is_finite() && a.scores.overall > 0.0,
        "overall should still reflect stereo image: {:?}",
        a.scores
    );
    assert!(
        !a.tips.iter().any(|t| t.text.contains("below target") || t.text.contains("tracks your")),
        "bass tips must be suppressed when bass is outside rating range: {:?}",
        a.tips
    );

    // 100–200 Hz with 80 Hz crossover excludes sub passband (30–80 Hz) while scoring mains (100–200 Hz).
    lay.crossover_hz = 80.0;
    lay.rating_limits = RatingFreqLimits::new(Some(100.0), Some(200.0));
    let a_hi = plan_analyze(&lay);
    assert!(a_hi.bass_components.iter().filter(|c| c.is_sub).all(|c| c.rough_db.is_none()));
    assert!(a_hi.bass_components.iter().filter(|c| !c.is_sub).all(|c| c.rough_db.is_some()));

    // 25–70 Hz with 80 Hz crossover excludes mains passband (80–200 Hz) while scoring sub (25–70 Hz).
    lay.rating_limits = RatingFreqLimits::new(Some(25.0), Some(70.0));
    let a_lo = plan_analyze(&lay);
    assert!(a_lo.bass_components.iter().filter(|c| c.is_sub).all(|c| c.rough_db.is_some()));
    assert!(a_lo.bass_components.iter().filter(|c| !c.is_sub).all(|c| c.rough_db.is_none()));

    // 220–300 Hz excludes bass (<= 200 Hz) while keeping boundary (220–300 Hz has 1.36x >= 1.25x ratio).
    lay.rating_limits = RatingFreqLimits::new(Some(220.0), Some(300.0));
    let a_mid = plan_analyze(&lay);
    assert_eq!(a_mid.scores.bass_band, None);
    assert!(a_mid.scores.boundary_available);
    assert!(a_mid.scores.overall.is_finite() && a_mid.scores.overall > 0.0);

    // Sub-only layout with 300 Hz+ has no scored components: overall must be finite 0.0 (no NaN/panic).
    let mut sub_only = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    sub_only.speakers = vec![PlannedSpeaker::new(Role::Sub, Point3::new(1.0, 0.5, 0.3))];
    sub_only.rating_limits = RatingFreqLimits::new(Some(300.0), None);
    let a_sub = plan_analyze(&sub_only);
    assert_eq!(a_sub.scores.bass_band, None);
    assert!(!a_sub.scores.boundary_available);
    assert_eq!(a_sub.scores.overall, 0.0);
}

#[test]
fn planner_rating_limits_apply_to_heatmaps_optimizer_breakdown_and_serde() {
    use sph_core::planner::{
        analyze as plan_analyze, heatmap, optimize, side_heatmap, Layout, LayoutPreset, MapKind, OptimizeWhat,
        PlannerBassContext,
    };
    use sph_core::room::RoomDims;
    use std::sync::atomic::AtomicBool;

    let cancel = AtomicBool::new(false);
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    let hm_auto = heatmap(&lay, MapKind::Seat, 2.0, &cancel).unwrap();

    lay.rating_limits = RatingFreqLimits::new(Some(70.0), Some(150.0));
    let a_lim = plan_analyze(&lay);
    let hm_lim = heatmap(&lay, MapKind::Seat, 2.0, &cancel).unwrap();
    assert!(hm_lim.values.iter().all(|v| v.is_finite() || v.is_nan()));
    assert!(
        (hm_lim.current.unwrap() - a_lim.scores.overall / 100.0).abs() < 1e-3,
        "heatmap current={} != analyze overall={}",
        hm_lim.current.unwrap(),
        a_lim.scores.overall / 100.0
    );
    let diff = hm_auto
        .values
        .iter()
        .zip(&hm_lim.values)
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f64, f64::max);
    assert!(diff > 1e-3, "Seat heatmap must reflect custom rating_limits (max diff={diff})");

    // Speaker heatmap and side heatmap must also succeed cleanly.
    let hm_sp = heatmap(&lay, MapKind::Speaker { index: 0, mirror: true }, 2.0, &cancel).unwrap();
    assert!(hm_sp.values.iter().any(|v| v.is_finite()));
    let hm_side = side_heatmap(&lay, MapKind::Seat, 2.0, &cancel).unwrap();
    assert!(hm_side.values.iter().any(|v| v.is_finite()));

    // PlannerBassContext breakdown matches analyze roughness over the configured rating band.
    let ctx = PlannerBassContext::new(&lay).unwrap();
    let bd = ctx.evaluate(&[], None);
    assert!(bd.band.0 >= 70.0 - 1e-6 && bd.band.1 <= 150.0 + 1e-6, "unexpected breakdown band: {:?}", bd.band);
    assert!(
        (bd.roughness_db - a_lim.scores.rough_db).abs() < 1e-3,
        "PlannerBassContext rough={} vs analyze rough={}",
        bd.roughness_db,
        a_lim.scores.rough_db
    );

    // Optimizer preserves rating_limits and succeeds.
    let opt = optimize(&lay, OptimizeWhat { seat: true, mains: false, subs: false }, &cancel).unwrap();
    assert_eq!(opt.rating_limits, lay.rating_limits);

    // Bass-excluding rating range (300 Hz+) also runs heatmaps & PlannerBassContext without panic/NaN.
    lay.rating_limits = RatingFreqLimits::new(Some(300.0), None);
    let hm_ex = heatmap(&lay, MapKind::Seat, 2.0, &cancel).unwrap();
    assert!(hm_ex.values.iter().any(|v| v.is_finite()));
    let ctx_ex = PlannerBassContext::new(&lay).unwrap();
    let bd_ex = ctx_ex.evaluate(&[], None);
    assert!(bd_ex.roughness_db.is_finite());

    // Serde round-trip and legacy JSON backward compatibility.
    lay.rating_limits = RatingFreqLimits::new(Some(55.0), Some(180.0));
    let json = serde_json::to_string(&lay).unwrap();
    let back: Layout = serde_json::from_str(&json).unwrap();
    assert_eq!(back.rating_limits, lay.rating_limits);

    let legacy_json = r#"{"room":{"width":4.5,"length":6.0,"height":2.6}}"#;
    let legacy: Layout = serde_json::from_str(legacy_json).unwrap();
    assert!(legacy.rating_limits.is_auto());
}
