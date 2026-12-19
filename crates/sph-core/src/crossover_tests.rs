use super::*;
use crate::analysis::{Measurement, SpeakerCapture, ThdPoint};
use crate::channels::Role;
use crate::fft::irfft;
use crate::insights::{build_report, ReportOptions};
use crate::sum::Xover;
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

fn synth_capture(channel: usize, fs: f64, delay_s: f64, mut tf: impl FnMut(f64) -> Complex64) -> SpeakerCapture {
    let n = 16_384;
    let peak_idx = (0.03 * fs).round() as usize;
    let df = fs / n as f64;
    let mut spec = vec![Complex64::new(0.0, 0.0); n / 2 + 1];
    for (k, v) in spec.iter_mut().enumerate() {
        let f = k as f64 * df;
        let shift = Complex64::from_polar(1.0, -2.0 * PI * f * (peak_idx as f64 / fs));
        *v = tf(f) * shift;
    }
    let mut ir = irfft(spec, n);
    let keep = ((0.03 + 0.50) * fs) as usize;
    ir.truncate(keep.min(ir.len()));
    let peak_amp = ir.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    SpeakerCapture {
        channel,
        ir,
        peak_in_ir: peak_idx as f64,
        delay_s,
        start_s: delay_s - peak_idx as f64 / fs,
        peak_amplitude: peak_amp,
        snr_db: 75.0,
    }
}

fn make_measurement(fs: f64, speakers: Vec<SpeakerCapture>, thd: Vec<ThdPoint>) -> Measurement {
    Measurement {
        fs,
        input_rate: fs,
        reference_channel: 0,
        speakers,
        reference_last: None,
        probes: Vec::new(),
        thd,
        clock_drift_ppm: 0.0,
        latency_s: 0.1,
        repeatability_db: Some(0.05),
        input_peak_dbfs: -12.0,
        sweep_band_hz: None,
    }
}

fn report_opts_21() -> ReportOptions {
    ReportOptions { channel_count: 3, roles: vec![Role::Left, Role::Right, Role::Sub], ..Default::default() }
}

fn hp2(f: f64, fc: f64) -> Complex64 {
    let s = Complex64::new(0.0, f / fc);
    (s * s) / (s * s + s * std::f64::consts::SQRT_2 + 1.0)
}

fn lp2(f: f64, fc: f64) -> Complex64 {
    let s = Complex64::new(0.0, f / fc);
    Complex64::new(1.0, 0.0) / (s * s + s * std::f64::consts::SQRT_2 + 1.0)
}

fn notch(f: f64, f0: f64, q: f64, depth_db: f64) -> Complex64 {
    if f <= 0.0 {
        return Complex64::new(1.0, 0.0);
    }
    let g = crate::db_to_lin(depth_db);
    let s = Complex64::new(0.0, f / f0);
    (s * s + s * (g / q) + 1.0) / (s * s + s / q + 1.0)
}

#[test]
fn returns_none_for_in_the_chain_or_without_sub() {
    let fs = 48_000.0;
    let l = synth_capture(0, fs, 0.0, |f| hp2(f, 45.0));
    let r = synth_capture(1, fs, 0.0, |f| hp2(f, 45.0));
    let sub = synth_capture(2, fs, 0.002, |f| lp2(f, 220.0) * hp2(f, 22.0));
    let m = make_measurement(fs, vec![l, r, sub], Vec::new());
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };

    let opts_chain = AssessOptions { crossover_hz: None, ..Default::default() };
    assert!(recommend_crossover(&[take], &opts_chain, &DEFAULT_CANDIDATES_HZ).is_none());

    let m2 = make_measurement(fs, vec![m.speakers[0].clone(), m.speakers[1].clone()], Vec::new());
    let rep2 = build_report(
        &m2,
        None,
        &ReportOptions { channel_count: 2, roles: vec![Role::Left, Role::Right], ..Default::default() },
    );
    let t2 = TakeInput { measurement: &m2, report: &rep2, calibration: None, point: 0 };
    assert!(recommend_crossover(&[t2], &AssessOptions::default(), &DEFAULT_CANDIDATES_HZ).is_none());
}

#[test]
fn small_bookshelves_push_crossover_above_rolloff() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 82.0) * hp2(f, 82.0);
    let sub_tf = |f: f64| hp2(f, 22.0) * lp2(f, 220.0);
    let m = make_measurement(
        fs,
        vec![
            synth_capture(0, fs, 0.0, main_tf),
            synth_capture(1, fs, 0.0, main_tf),
            synth_capture(2, fs, 0.001, sub_tf),
        ],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(80.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    assert!(rec.mains_extension_hz >= 70.0, "expected high roll-off, got {}", rec.mains_extension_hz);
    assert!(
        rec.recommended_hz >= 100.0,
        "expected crossover >= 100 Hz for small mains, got {} (candidates: {:?})",
        rec.recommended_hz,
        rec.candidates.iter().map(|c| (c.freq_hz, c.rank_score, &c.cautions)).collect::<Vec<_>>()
    );
    for low_f in [50.0, 60.0, 70.0] {
        let c = rec.candidates.iter().find(|c| (c.freq_hz - low_f).abs() < 0.5).unwrap();
        assert!(c.cautions.contains(&CrossoverCaution::BelowMainsRollOff), "{low_f} Hz should be flagged");
    }
}

#[test]
fn avoids_deep_main_speaker_sbir_dip_by_crossing_higher() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 38.0) * notch(f, 86.0, 1.8, -16.0) * notch(f, 52.0, 3.0, 6.0);
    let sub_tf = |f: f64| hp2(f, 22.0) * lp2(f, 220.0);
    let m = make_measurement(
        fs,
        vec![synth_capture(0, fs, 0.0, main_tf), synth_capture(1, fs, 0.0, main_tf), synth_capture(2, fs, 0.0, sub_tf)],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(60.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    let c60 = rec.candidates.iter().find(|c| (c.freq_hz - 60.0).abs() < 0.5).unwrap();
    let best = rec.recommended();
    assert!(
        rec.recommended_hz >= 90.0,
        "crossing higher should hand the 86 Hz dip to the sub, got {} Hz (60 Hz rough {:.2}, best rough {:.2})",
        rec.recommended_hz,
        c60.roughness_db,
        best.roughness_db
    );
    assert!(best.roughness_db < c60.roughness_db - 0.5, "expected smoother bass at recommended crossover");
}

#[test]
fn respects_subwoofer_upper_rolloff_limit() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 35.0);
    let sub_tf = |f: f64| hp2(f, 20.0) * lp2(f, 85.0) * lp2(f, 85.0);
    let m = make_measurement(
        fs,
        vec![
            synth_capture(0, fs, 0.0, main_tf),
            synth_capture(1, fs, 0.0, main_tf),
            synth_capture(2, fs, 0.001, sub_tf),
        ],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(120.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    assert!(rec.sub_upper_hz <= 105.0, "expected sub upper rolloff <= 105 Hz, got {}", rec.sub_upper_hz);
    assert!(rec.recommended_hz <= 80.0, "should not cross above sub's roll-off, got {} Hz", rec.recommended_hz);
    let c120 = rec.candidates.iter().find(|c| (c.freq_hz - 120.0).abs() < 0.5).unwrap();
    assert!(c120.cautions.contains(&CrossoverCaution::AboveSubLimit));
}

#[test]
fn high_mains_bass_thd_nudges_crossover_upward() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 35.0);
    let sub_tf = |f: f64| hp2(f, 20.0) * lp2(f, 220.0);
    let thd = vec![
        ThdPoint { freq_hz: 50.0, percent: 14.0, noise_limited: false },
        ThdPoint { freq_hz: 63.0, percent: 11.0, noise_limited: false },
        ThdPoint { freq_hz: 80.0, percent: 1.2, noise_limited: false },
    ];
    let m = make_measurement(
        fs,
        vec![synth_capture(0, fs, 0.0, main_tf), synth_capture(1, fs, 0.0, main_tf), synth_capture(2, fs, 0.0, sub_tf)],
        thd,
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(50.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    assert!(rec.mains_thd_alert.is_some());
    assert!(
        rec.recommended_hz >= 80.0,
        "expected crossover >= 80 Hz to relieve 63 Hz THD, got {} Hz",
        rec.recommended_hz
    );
    let c50 = rec.candidates.iter().find(|c| (c.freq_hz - 50.0).abs() < 0.5).unwrap();
    assert!(c50.cautions.contains(&CrossoverCaution::MainsBassDistortion));
}

#[test]
fn candidate_scores_match_direct_assess_exactly() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 45.0) * Xover::None.response(f);
    let sub_tf = |f: f64| hp2(f, 22.0) * lp2(f, 200.0);
    let m = make_measurement(
        fs,
        vec![
            synth_capture(0, fs, 0.0, main_tf),
            synth_capture(1, fs, 0.0002, main_tf),
            synth_capture(2, fs, 0.0015, sub_tf),
        ],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(80.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    for c in &rec.candidates {
        let direct = assess(&[take], &AssessOptions { crossover_hz: Some(c.freq_hz), ..opts.clone() });
        assert!(
            (c.assess_score - direct.score).abs() < 1e-9,
            "candidate {} Hz score {} != direct assess {}",
            c.freq_hz,
            c.assess_score,
            direct.score
        );
    }
}

#[test]
fn detects_avr_bass_management_and_warns() {
    let fs = 48_000.0;
    let shared_sub_room = |f: f64| hp2(f, 22.0) * notch(f, 44.0, 4.0, 9.0) * notch(f, 58.0, 4.5, -10.0);
    let main_tf = |f: f64| shared_sub_room(f);
    let sub_tf = |f: f64| shared_sub_room(f) * lp2(f, 180.0);
    let m = make_measurement(
        fs,
        vec![
            synth_capture(0, fs, 0.0, main_tf),
            synth_capture(1, fs, 0.0, main_tf),
            synth_capture(2, fs, 0.0005, sub_tf),
        ],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(80.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    assert!(rec.bass_management_suspected, "expected AVR bass management detection");
    assert!(rec.warning.as_deref().is_some_and(|w| w.contains("Large")));
}

#[test]
fn smooth_full_range_prefers_non_localized_crossover_near_80hz() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 35.0);
    let sub_tf = |f: f64| hp2(f, 20.0) * lp2(f, 220.0);
    let m = make_measurement(
        fs,
        vec![synth_capture(0, fs, 0.0, main_tf), synth_capture(1, fs, 0.0, main_tf), synth_capture(2, fs, 0.0, sub_tf)],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(80.0), ..Default::default() };

    let rec = recommend_crossover(&[take], &opts, &DEFAULT_CANDIDATES_HZ).expect("recommendation");
    assert!(
        rec.recommended_hz <= 90.0,
        "smooth full-range system should not push crossover into localization zone, got {} Hz",
        rec.recommended_hz
    );
}

#[test]
fn auto_crossover_and_mains_full_range_work_in_assess() {
    let fs = 48_000.0;
    let main_tf = |f: f64| hp2(f, 40.0);
    let sub_tf = |f: f64| hp2(f, 20.0) * lp2(f, 220.0);
    let m = make_measurement(
        fs,
        vec![
            synth_capture(0, fs, 0.0, main_tf),
            synth_capture(1, fs, 0.0, main_tf),
            synth_capture(2, fs, 0.003, sub_tf),
        ],
        Vec::new(),
    );
    let rep = build_report(&m, None, &report_opts_21());
    let take = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions {
        crossover_hz: Some(80.0),
        crossover_mode: CrossoverFilterMode::MainsFullRange,
        auto_crossover: true,
        align_subs: true,
        ..Default::default()
    };
    let a = assess(&[take], &opts);
    let sv = a.system.expect("system view");
    assert!(sv.effective_crossover_hz.is_some());
    assert_eq!(sv.active_subs.len(), 1);
}
