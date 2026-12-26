//! Regression tests for the Medium-severity DSP, geometry, calibration, units, and exporter audit fixes.

use sph_core::analysis::{Measurement, SpeakerCapture, ThdPoint};
use sph_core::channels::Role;
use sph_core::eq::export::{export_camilladsp_yaml, export_equalizer_apo, export_minidsp_biquads, export_rew_peq};
use sph_core::eq::{
    input_from_planner_layout, optimize_eq, ChannelEq, EqConfig, EqFilter, FilterKind, MimoFirMatrix, MimoTapEntry,
};
use sph_core::groupdelay::group_delay;
use sph_core::insights::{build_report, ReportOptions};
use sph_core::level::{assess_level, LevelVerdict};
use sph_core::planner::calibration::interp_log_db;
use sph_core::planner::Layout;
use sph_core::preference::{score_speaker, TargetCurve};
use sph_core::response::{window_ir, Spectrum};
use sph_core::room::RoomDims;
use sph_core::sum::{MemberCfg, Prepared};
use sph_core::units;

#[test]
fn preference_score_and_target_guard_oob_peak_and_nan() {
    let mut ir = vec![0.0; 1024];
    ir[100] = 1.0;
    let spec = Spectrum::from_ir(&ir, 48_000.0, 2048);

    // Out-of-bounds peak_in_ir, NaN peak, and invalid fs must never panic by underflow.
    let s1 = score_speaker(&ir, 50_000.0, 48_000.0, &spec, None, &TargetCurve::default());
    assert!(s1.score.is_finite());
    assert_eq!(s1.nbd_on_db, None);

    let s2 = score_speaker(&ir, f64::NAN, 48_000.0, &spec, None, &TargetCurve::default());
    assert!(s2.score.is_finite());
    assert_eq!(s2.nbd_on_db, None);

    let s3 = score_speaker(&ir, 100.0, -48_000.0, &spec, None, &TargetCurve::default());
    assert!(s3.score.is_finite());
    assert_eq!(s3.nbd_on_db, None);

    let bad_target = TargetCurve { shelf_hz: f64::NAN, tilt_db_per_oct: f64::NAN, ..TargetCurve::default() };
    assert!(bad_target.db_at(100.0).is_finite());
    assert!(bad_target.db_at(0.0).is_finite());
}

#[test]
fn level_verdict_never_reports_good_on_nan_or_non_finite_samples() {
    assert_ne!(LevelVerdict::from_levels(f64::NAN, -10.0), LevelVerdict::Good);
    assert_ne!(LevelVerdict::from_levels(-20.0, f64::NAN), LevelVerdict::Good);
    assert_eq!(LevelVerdict::from_levels(-20.0, f64::INFINITY), LevelVerdict::Clipping);

    let mut rec = vec![0.02f32; 9600];
    rec[500] = f32::NAN;
    let rd = assess_level(&rec, 48_000.0);
    assert!(!rd.verdict.is_ok(), "NaN sample must not produce OK verdict: {rd:?}");
    assert!(rd.rms_dbfs.is_finite() && rd.peak_dbfs.is_finite());
}

#[test]
fn window_ir_keeps_peak_for_zero_post_and_guards_overflow() {
    let mut ir = vec![0.0; 200];
    ir[50] = 1.0;

    let (seg, pk) = window_ir(&ir, 50.0, 48_000.0, 0.0, 0.0);
    assert!(!seg.is_empty(), "post_s=0 must still include the peak sample");
    assert_eq!(pk, 0.0);
    assert!((seg[0] - 1.0).abs() < 1e-12);

    let (seg_big, _) = window_ir(&ir, 50.0, 48_000.0, 0.0, 1e12);
    assert_eq!(seg_big.len(), 150);

    let (seg_nan, _) = window_ir(&ir, f64::NAN, 48_000.0, 0.01, 0.05);
    assert!(seg_nan.is_empty());
}

#[test]
fn sum_factor_dc_is_real_and_prepared_rejects_bad_fs() {
    let cfg = MemberCfg { gain_db: 0.0, delay_ms: 5.0, invert: false, phase_deg: 90.0, ..Default::default() };
    let dc = cfg.factor(0.0);
    assert!(dc.im.abs() < 1e-12, "DC response must be strictly real, got {dc}");
    assert!((dc.re - 1.0).abs() < 1e-12);

    let m = Measurement {
        fs: 0.0,
        input_rate: 48_000.0,
        reference_channel: 0,
        speakers: vec![SpeakerCapture {
            channel: 0,
            ir: vec![1.0; 128],
            peak_in_ir: 0.0,
            delay_s: 0.0,
            start_s: 0.0,
            peak_amplitude: 1.0,
            snr_db: 60.0,
        }],
        reference_last: None,
        probes: vec![],
        thd: vec![],
        clock_drift_ppm: 0.0,
        latency_s: 0.0,
        repeatability_db: None,
        input_peak_dbfs: -12.0,
        sweep_band_hz: None,
    };
    assert!(Prepared::new(&m, &[0]).is_none());
}

#[test]
fn eq_optimizer_and_exporters_sanitize_nan_and_skip_embedded_channel_filters() {
    let layout = Layout::default();
    let inp = input_from_planner_layout(&layout, 48_000.0).unwrap();
    let cfg = EqConfig {
        max_q: f64::NAN,
        target: TargetCurve { shelf_hz: f64::NAN, ..TargetCurve::default() },
        ..EqConfig::default()
    };
    let mut res = optimize_eq(&inp, &cfg);
    assert!(res.shared_filters.iter().all(|f| f.freq_hz.is_finite() && f.q.is_finite() && f.gain_db.is_finite()));

    // Inject non-finite metrics/filters and embedded MIMO FIR; exporters must stay finite and
    // CamillaDSP must skip per-channel IIR filters when `embeds_channel_dsp` is true.
    res.metrics.preamp_db = f64::NAN;
    res.shared_filters.push(EqFilter {
        id: 999,
        channel: None,
        kind: FilterKind::Peaking,
        freq_hz: f64::NAN,
        gain_db: -3.0,
        q: 2.0,
        enabled: true,
    });
    res.channels = vec![ChannelEq {
        channel: 0,
        label: "Left".into(),
        is_sub: false,
        delay_ms: 1.5,
        gain_db: f64::NAN,
        invert: false,
        phase_deg: 0.0,
        filters: vec![EqFilter {
            id: 500,
            channel: Some(0),
            kind: FilterKind::Peaking,
            freq_hz: 63.0,
            gain_db: -4.0,
            q: 3.0,
            enabled: true,
        }],
    }];
    res.mimo_fir = Some(MimoFirMatrix {
        fs: 48_000.0,
        tap_len: 64,
        causal_delay_samples: 32,
        active_band_hz: (20.0, 200.0),
        entries: vec![MimoTapEntry {
            from_channel: 0,
            to_channel: 0,
            from_label: "Left".into(),
            to_label: "Left".into(),
            taps: vec![0.0; 64],
            energy_share: 1.0,
            peak_gain_db: 0.0,
        }],
        embeds_channel_dsp: true,
    });

    let camilla = export_camilladsp_yaml(&res, &[(0, 0, "fir.wav".into())]);
    assert!(!camilla.contains("ch0_f1"), "CamillaDSP must not double-apply embedded channel filters:\n{camilla}");
    assert!(!camilla.contains("NaN") && !camilla.contains("inf"));

    let apo = export_equalizer_apo(&res, Some("fir.wav"));
    assert!(!apo.contains("NaN") && !apo.contains("inf"));

    let mini = export_minidsp_biquads(&res);
    assert!(!mini.contains("NaN") && !mini.contains("inf"));

    let rew = export_rew_peq(&res);
    assert!(!rew.contains("NaN") && !rew.contains("inf"));
}

#[test]
fn interp_log_db_handles_unsorted_zero_and_nan_points() {
    let dirty = [(0.0, 5.0), (f64::NAN, 2.0), (200.0, -2.0), (50.0, 4.0)];
    let v = interp_log_db(&dirty, 100.0);
    assert!(v.is_finite(), "expected finite interpolation, got {v}");
    assert!((v - 1.0).abs() < 1e-6, "log midpoint of 50 Hz (+4) and 200 Hz (-2) is +1.0, got {v}");
    assert_eq!(interp_log_db(&[(0.0, 1.0), (-5.0, 2.0)], 100.0), 0.0);
}

#[test]
fn double_gable_zero_slope_run_is_not_flat() {
    let r = RoomDims::double_gable(4.5, 6.0, 1.4, 2.8, 0.0);
    assert!(!r.is_flat(), "slope_run=0 requests default attic slope and must not report flat");
    assert!(RoomDims::double_gable(4.5, 6.0, 2.6, 2.6, 0.0).is_flat());
}

#[test]
fn units_parses_compound_imperial_mixed_fractions_and_nan_current() {
    let m = units::parse_small("1' 6 1/2\"", 0.0).expect("1' 6 1/2\" in parse_small");
    assert!((m - 18.5 * 0.0254).abs() < 1e-9, "got {m}");

    let m2 = units::parse_field_range("1' 6 1/2\"", 0.0, 0.0, 10.0).expect("1' 6 1/2\" in parse_field_range");
    assert!((m2 - 18.5 * 0.0254).abs() < 1e-9, "got {m2}");

    assert_eq!(units::parse_field_range("5 / 2m", 2.0, 0.0, 10.0), None);
    assert_eq!(units::parse_small("1 1 1/2 in", 0.0), None);
    assert_eq!(units::parse_field_range("0", f64::NAN, 0.0, 10.0), Some(0.0));
}

#[test]
fn subs_only_report_computes_relative_channel_delays_and_group_delay_guards_fs() {
    let mut ir0 = vec![0.0; 4096];
    let mut ir1 = vec![0.0; 4096];
    ir0[200] = 1.0;
    ir1[200] = 1.0;
    let m = Measurement {
        fs: 48_000.0,
        input_rate: 48_000.0,
        reference_channel: 0,
        speakers: vec![
            SpeakerCapture {
                channel: 0,
                ir: ir0,
                peak_in_ir: 200.0,
                delay_s: 0.0,
                start_s: -200.0 / 48_000.0,
                peak_amplitude: 1.0,
                snr_db: 60.0,
            },
            SpeakerCapture {
                channel: 1,
                ir: ir1,
                peak_in_ir: 200.0,
                delay_s: 0.005, // 5 ms farther
                start_s: 0.005 - 200.0 / 48_000.0,
                peak_amplitude: 1.0,
                snr_db: 60.0,
            },
        ],
        reference_last: None,
        probes: vec![],
        thd: vec![ThdPoint { freq_hz: 50.0, percent: 12.0, noise_limited: false }],
        clock_drift_ppm: 0.0,
        latency_s: 0.0,
        repeatability_db: None,
        input_peak_dbfs: -12.0,
        sweep_band_hz: None,
    };
    let mut opts = ReportOptions::default();
    opts.roles.insert(0, Role::Sub);
    opts.roles.insert(1, Role::Sub);
    let rep = build_report(&m, None, &opts);
    assert_eq!(rep.channel_settings.len(), 2);
    assert!(
        (rep.channel_settings[0].delay_ms - 5.0).abs() < 0.05,
        "closer sub should get +5 ms delay in subs-only run: {:?}",
        rep.channel_settings
    );
    assert!(rep.channel_settings[1].delay_ms.abs() < 0.05);

    let gd = group_delay(&[0.0; 128], 10.0, 0.0, &[100.0, 200.0], 6.0);
    assert!(gd.total_ms.is_empty());
}

#[test]
fn prune_unused_names_sanitizes_imported_control_characters() {
    let mut layout = Layout::default();
    layout.speakers[0].name_id = 1;
    layout.names.insert(1, "Left\x00\nMain\x1F\tSpeaker".to_string());
    layout.prune_unused_names();
    assert_eq!(layout.names.get(&1).map(String::as_str), Some("Left Main Speaker"));
}
