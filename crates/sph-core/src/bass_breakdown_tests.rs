use super::*;
use crate::analysis::{Measurement, SpeakerCapture};
use crate::assess::{AssessOptions, TakeInput};
use crate::channels::Role;
use crate::insights::{build_report, ReportOptions};
use crate::resample::fractional_impulse;

fn make_capture(channel: usize, delay_samples: f64, gain: f64) -> SpeakerCapture {
    let mut ir = vec![0.0; 4800];
    fractional_impulse(&mut ir, 480.0 + delay_samples, 1.0, gain);
    SpeakerCapture {
        channel,
        ir,
        peak_in_ir: 480.0 + delay_samples,
        delay_s: delay_samples / 48_000.0,
        start_s: 0.0,
        peak_amplitude: gain.abs(),
        snr_db: 70.0,
    }
}

fn make_take(caps: Vec<SpeakerCapture>, roles: Vec<Role>) -> (Measurement, crate::insights::MeasurementReport) {
    let m = Measurement {
        fs: 48_000.0,
        input_rate: 48_000.0,
        reference_channel: caps[0].channel,
        speakers: caps,
        reference_last: None,
        probes: Vec::new(),
        thd: Vec::new(),
        clock_drift_ppm: 0.0,
        latency_s: 0.0,
        repeatability_db: None,
        input_peak_dbfs: -18.0,
        sweep_band_hz: None,
    };
    let ro = ReportOptions { channel_count: roles.len(), roles, ..Default::default() };
    let rep = build_report(&m, None, &ro);
    (m, rep)
}

#[test]
fn in_phase_two_speakers_add_3db_above_power_sum() {
    let (m, rep) = make_take(vec![make_capture(0, 0.0, 0.5), make_capture(1, 0.0, 0.5)], vec![Role::Left, Role::Right]);
    let ti = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: None, align_subs: false, ..Default::default() };
    let ctx = MeasuredBassContext::new("Test", &[ti], &opts, None).unwrap();
    let bd = ctx.evaluate(&[], false, None);
    assert_eq!(bd.components.len(), 2);
    assert_eq!(bd.active_count, 2);
    for (&f, &interf) in bd.grid.iter().zip(&bd.interference_db) {
        if (30.0..=200.0).contains(&f) {
            assert!((interf - 3.01).abs() < 0.2, "at {f} Hz interference={interf}");
        }
    }
    for (&f, &imp) in bd.grid.iter().zip(&bd.components[0].impact_db) {
        if (30.0..=200.0).contains(&f) {
            assert!((imp - 6.02).abs() < 0.25, "at {f} Hz impact={imp}");
        }
    }
    for (&f, &ph) in bd.grid.iter().zip(&bd.components[0].phase_vs_rest_deg) {
        if (30.0..=200.0).contains(&f) {
            assert!(ph.abs() < 2.0, "at {f} Hz phase={ph}");
        }
    }
}

#[test]
fn inverted_sub_shows_cancellation_and_180_phase() {
    let (m, rep) = make_take(
        vec![
            make_capture(0, 0.0, 0.5),
            make_capture(1, 0.0, 0.5),
            make_capture(2, 0.0, 0.5),
            make_capture(3, 0.0, -0.5),
        ],
        vec![Role::Left, Role::Right, Role::Sub, Role::Sub],
    );
    let ti = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions { crossover_hz: Some(80.0), align_subs: false, ..Default::default() };
    let ctx = MeasuredBassContext::new("2.2 Test", &[ti], &opts, None).unwrap();
    let bd = ctx.evaluate(&[], false, None);
    assert_eq!(bd.components.len(), 4);
    assert_eq!(bd.components[2].label, "Sub 1");
    assert_eq!(bd.components[3].label, "Sub 2");
    let idx40 = bd.grid.iter().position(|&f| f >= 40.0).unwrap();
    assert!(bd.interference_db[idx40] < -15.0, "expected deep cancellation, got {}", bd.interference_db[idx40]);
    assert!(bd.components[3].phase_vs_rest_deg[idx40].abs() > 165.0);

    let ovs = vec![
        ComponentOverride::default(),
        ComponentOverride::default(),
        ComponentOverride::default(),
        ComponentOverride { invert: true, ..Default::default() },
    ];
    let fixed = ctx.evaluate(&ovs, false, None);
    assert!(fixed.has_overrides);
    assert!(fixed.interference_db[idx40] > 2.5, "after invert expected boost, got {}", fixed.interference_db[idx40]);
    assert!(fixed.components[3].phase_vs_rest_deg[idx40].abs() < 5.0);
}

#[test]
fn muting_all_components_is_safe() {
    let (m, rep) = make_take(vec![make_capture(0, 0.0, 0.5), make_capture(1, 0.0, 0.5)], vec![Role::Left, Role::Right]);
    let ti = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
    let opts = AssessOptions::default();
    let ctx = MeasuredBassContext::new("Mute test", &[ti], &opts, None).unwrap();
    let ovs = vec![
        ComponentOverride { enabled: false, ..Default::default() },
        ComponentOverride { enabled: false, ..Default::default() },
    ];
    let bd = ctx.evaluate(&ovs, false, None);
    assert_eq!(bd.active_count, 0);
    assert!(bd.coherent_sum_db.iter().all(|v| v.is_nan()));
    assert_eq!(bd.components[0].verdict, ImpactVerdict::Muted);
}

#[test]
fn point_balanced_power_sum_manual_phase_and_unsmoothed_phase_diff() {
    use crate::assess::{assess, AssessOptions};
    use crate::bass_breakdown::smoothed_phase_diff_deg;
    use crate::sub_config::SubTune;
    use rustfft::num_complex::Complex64;
    use std::collections::BTreeMap;

    // Point 0 has 3 identical loud takes; Point 1 has 1 quiet take.
    // Both coherent sum and power sum must weight Point 0 and Point 1 equally (50/50),
    // so interference_db = coherent - power never exceeds +3.01 dB for 2 sources.
    let (m_loud, r_loud) =
        make_take(vec![make_capture(0, 0.0, 1.0), make_capture(1, 0.0, 1.0)], vec![Role::Left, Role::Right]);
    let (m_quiet, r_quiet) =
        make_take(vec![make_capture(0, 0.0, 0.2), make_capture(1, 0.0, 0.2)], vec![Role::Left, Role::Right]);
    let takes = vec![
        TakeInput { measurement: &m_loud, report: &r_loud, calibration: None, point: 0 },
        TakeInput { measurement: &m_loud, report: &r_loud, calibration: None, point: 0 },
        TakeInput { measurement: &m_loud, report: &r_loud, calibration: None, point: 0 },
        TakeInput { measurement: &m_quiet, report: &r_quiet, calibration: None, point: 1 },
    ];
    let opts = AssessOptions::default();
    let a = assess(&takes, &opts);
    let sv = a.system.as_ref().unwrap();
    for (&c, &p) in sv.curve_db.iter().zip(&sv.power_sum_db) {
        assert!((c - p) <= 3.05, "Cauchy-Schwarz violated in assess(): coherent={c:.2} power={p:.2}");
    }
    let ctx = MeasuredBassContext::new("Point-balanced", &takes, &opts, None).unwrap();
    let bd = ctx.evaluate(&[], false, None);
    for &idb in &bd.interference_db {
        assert!(idb <= 3.05, "Cauchy-Schwarz violated in MeasuredBassContext: interf={idb:.2} dB");
    }

    // Manual SubTune phase_deg=180 must behave identically to invert=true in assess() and MeasuredBassContext.
    let (m_sub, r_sub) = make_take(
        vec![make_capture(0, 0.0, 0.5), make_capture(1, 0.0, 0.5), make_capture(2, 0.0, 0.5)],
        vec![Role::Left, Role::Right, Role::Sub],
    );
    let ti = [TakeInput { measurement: &m_sub, report: &r_sub, calibration: None, point: 0 }];
    let mut o_inv = AssessOptions { crossover_hz: Some(80.0), align_subs: false, ..Default::default() };
    o_inv.manual_subs = BTreeMap::from([(2, SubTune { invert: true, ..Default::default() })]);
    let mut o_deg = AssessOptions { crossover_hz: Some(80.0), align_subs: false, ..Default::default() };
    o_deg.manual_subs = BTreeMap::from([(2, SubTune { phase_deg: 180.0, ..Default::default() })]);
    let a_inv = assess(&ti, &o_inv);
    let a_deg = assess(&ti, &o_deg);
    let max_d = a_inv
        .system
        .unwrap()
        .curve_db
        .iter()
        .zip(&a_deg.system.unwrap().curve_db)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f64, f64::max);
    assert!(max_d < 1e-6, "phase_deg=180 should match invert=true in assess(), max_d={max_d}");

    // smoothed_phase_diff_deg with frac=0.0 (unsmoothed) must evaluate nearest bin instead of collapsing.
    let a_bins: Vec<Complex64> = (0..64).map(|k| Complex64::from_polar(1.0, k as f64 * 0.1)).collect();
    let b_bins = vec![Complex64::new(1.0, 0.0); 64];
    let ph = smoothed_phase_diff_deg(&a_bins, &b_bins, 0, 10.0, &[100.0, 200.0, 300.0], 0.0);
    assert!((ph[1] - ph[0]).abs() > 20.0, "unsmoothed phase collapsed: {ph:?}");
}
