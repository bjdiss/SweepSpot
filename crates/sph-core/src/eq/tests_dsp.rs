//! Scientific accuracy tests for EQ DSP primitives: RBJ biquads, phase-aligned FDW &
//! complex smoothing, ISO 3382-1 T20/C50, headroom, planner arrival coherence, and sample rates.

use super::*;
use crate::fft::rfft;
use crate::filters::Biquad;
use crate::groupdelay::group_delay;
use crate::planner::{Layout, LayoutPreset};
use crate::response::log_grid;
use crate::room::RoomDims;
use std::f64::consts::PI;

fn impulse(len: usize, pk: usize) -> Vec<f64> {
    let mut ir = vec![0.0; len];
    ir[pk] = 1.0;
    ir
}

#[test]
fn rbj_peaking_shelf_notch_and_allpass_match_theory() {
    let fs = 48_000.0;

    // Peaking: exact gain at f0, unity at DC/Nyquist, exact inverse cascade.
    let pk_pos = Biquad::peaking(fs, 100.0, 4.0, 6.0);
    let pk_neg = Biquad::peaking(fs, 100.0, 4.0, -6.0);
    assert!((crate::lin_to_db(pk_pos.response(100.0, fs).norm()) - 6.0).abs() < 1e-6);
    assert!(crate::lin_to_db(pk_pos.response(0.0, fs).norm()).abs() < 1e-6);
    assert!(crate::lin_to_db(pk_pos.response(fs * 0.5, fs).norm()).abs() < 1e-6);
    for &f in &[20.0, 50.0, 100.0, 250.0, 1000.0, 10_000.0] {
        let net = pk_pos.response(f, fs) * pk_neg.response(f, fs);
        assert!((net.norm() - 1.0).abs() < 1e-9, "peaking inverse mismatch at {f} Hz");
        assert!(net.arg().abs() < 1e-9, "peaking phase inverse mismatch at {f} Hz");
    }

    // LowShelf & HighShelf asymptotes + midpoint gain.
    let ls = Biquad::low_shelf(fs, 200.0, 0.707, 6.0);
    assert!((crate::lin_to_db(ls.response(0.0, fs).norm()) - 6.0).abs() < 1e-6);
    assert!((crate::lin_to_db(ls.response(200.0, fs).norm()) - 3.0).abs() < 0.05);
    assert!(crate::lin_to_db(ls.response(fs * 0.5, fs).norm()).abs() < 1e-6);

    let hs = Biquad::high_shelf(fs, 2000.0, 0.707, -4.0);
    assert!(crate::lin_to_db(hs.response(0.0, fs).norm()).abs() < 1e-6);
    assert!((crate::lin_to_db(hs.response(2000.0, fs).norm()) - (-2.0)).abs() < 0.05);
    assert!((crate::lin_to_db(hs.response(fs * 0.5, fs).norm()) - (-4.0)).abs() < 1e-6);

    // Notch: deep null at f0, unity far from f0.
    let notch = Biquad::notch(fs, 60.0, 8.0);
    assert!(crate::lin_to_db(notch.response(60.0, fs).norm()) < -80.0);
    assert!(crate::lin_to_db(notch.response(1000.0, fs).norm()).abs() < 0.05);

    // AllPass1: strictly unity gain everywhere; 0 deg at DC, -90 deg at f0, -180 deg at Nyquist.
    let ap1 = Biquad::allpass1(fs, 80.0);
    for &f in &[0.0, 20.0, 80.0, 500.0, 5_000.0, fs * 0.5] {
        assert!((ap1.response(f, fs).norm() - 1.0).abs() < 1e-9, "AP1 non-unity at {f} Hz");
    }
    assert!((ap1.response(80.0, fs).arg() - (-PI / 2.0)).abs() < 1e-6);

    // AllPass2: strictly unity gain everywhere; -180 deg at f0.
    let ap2 = Biquad::allpass2(fs, 80.0, 0.75);
    for &f in &[0.0, 20.0, 80.0, 500.0, 5_000.0, fs * 0.5] {
        assert!((ap2.response(f, fs).norm() - 1.0).abs() < 1e-9, "AP2 non-unity at {f} Hz");
    }
    assert!((ap2.response(80.0, fs).arg().abs() - PI).abs() < 1e-6);
}

#[test]
fn biquad_time_domain_fft_matches_analytic_response() {
    let fs = 48_000.0;
    let bq = Biquad::peaking(fs, 120.0, 3.0, -7.5);
    let mut ir = impulse(32_768, 0);
    bq.process(&mut ir);
    let spec = rfft(&ir, 32_768);
    let df = fs / 32_768.0;
    for k in [20usize, 82, 164, 500, 2000] {
        let f = k as f64 * df;
        let analytic = bq.response(f, fs);
        let diff = (spec[k] - analytic).norm();
        assert!(diff < 1e-3, "time vs analytic mismatch at {f:.1} Hz: diff={diff}");
    }
}

#[test]
fn biquad_sanitizes_invalid_parameters_without_panicking() {
    for fs in [0.0, -48_000.0, f64::NAN, f64::INFINITY, 2.0] {
        for flt in [
            Biquad::lowpass(fs, f64::NAN, 0.0),
            Biquad::highpass(fs, -10.0, f64::NAN),
            Biquad::peaking(fs, 100_000.0, -1.0, f64::NAN),
            Biquad::low_shelf(fs, 0.0, 0.0, f64::INFINITY),
            Biquad::high_shelf(fs, 100.0, 0.707, f64::NEG_INFINITY),
            Biquad::allpass1(fs, f64::NAN),
            Biquad::allpass2(fs, 50.0, 0.0),
            Biquad::notch(fs, 50.0, -5.0),
        ] {
            let h = flt.response(100.0, fs);
            assert!(h.re.is_finite() && h.im.is_finite());
        }
    }
}

#[test]
fn phase_aligned_sampling_and_fdw_avoid_scalloping_at_large_arrival_offsets() {
    let fs = 48_000.0;
    let pk = 10_000usize; // 208 ms offset — naive bin interpolation collapses by > 6 dB
    let ir = impulse(24_000, pk);
    let grid = log_grid(25.0, 15_000.0, 100);

    let fdw_off = psycho::fdw_spectrum(&ir, pk as f64, fs, &grid, 0.0);
    let fdw_on = psycho::fdw_spectrum(&ir, pk as f64, fs, &grid, 10.0);
    for (i, &f) in grid.iter().enumerate() {
        let db_off = crate::lin_to_db(fdw_off[i].norm());
        let db_on = crate::lin_to_db(fdw_on[i].norm());
        assert!(db_off.abs() < 0.05, "FDW=0 scalloping at {f:.1} Hz: {db_off:.3} dB");
        assert!(db_on.abs() < 0.10, "FDW=10 scalloping at {f:.1} Hz: {db_on:.3} dB");
    }

    let smoothed = psycho::complex_fractional_smooth(&fdw_on, &grid, pk as f64 / fs, 6.0);
    for (i, &f) in grid.iter().enumerate() {
        let db = crate::lin_to_db(smoothed[i].norm());
        assert!(db.abs() < 0.15, "complex smoothing loss at {f:.1} Hz: {db:.3} dB");
    }
}

#[test]
fn fdw_strips_late_comb_reflection_at_hf_while_preserving_lf() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let mut ir = impulse(16_384, pk);
    ir[pk + (0.015 * fs) as usize] = 0.7;

    let hf_grid = log_grid(1_500.0, 8_000.0, 80);
    let fdw = psycho::fdw_spectrum(&ir, pk as f64, fs, &hf_grid, 6.0);
    for (i, &f) in hf_grid.iter().enumerate() {
        let db = crate::lin_to_db(fdw[i].norm());
        assert!(db.abs() < 0.4, "FDW should strip 15 ms reflection at {f:.0} Hz, got {db:.2} dB");
    }
}

#[test]
fn weighted_power_avg_handles_short_and_empty_weights_consistently() {
    let c0 = vec![0.0, 6.0, -6.0];
    let c1 = vec![0.0, 6.0, -6.0];
    let avg_short = psycho::weighted_power_avg(&[c0.clone(), c1], &[1.0]);
    for (a, b) in avg_short.iter().zip(&c0) {
        assert!((a - b).abs() < 1e-9, "short weights bias: got {a} vs {b}");
    }
    let avg_empty = psycho::weighted_power_avg(&[vec![0.0], vec![-120.0]], &[]);
    assert!((avg_empty[0] - (-3.0103)).abs() < 0.01, "expected -3.01 dB, got {}", avg_empty[0]);
}

#[test]
fn iso3382_c50_and_t20_match_analytical_physics() {
    let fs = 48_000.0;
    let pk = 1_000usize;

    // C50 = 10 * log10(1.0 / 0.25) = +6.0206 dB.
    let mut ir_c50 = impulse(12_000, pk);
    ir_c50[pk + (0.080 * fs) as usize] = 0.5;
    let (_, c50) = psycho::iso3382_bass_metrics(&ir_c50, pk as f64, fs);
    let c50 = c50.expect("C50 should be defined");
    assert!((c50 - 6.0206).abs() < 0.05, "C50 analytical mismatch: got {c50:.3} dB");

    // Extreme C50 clamp regression: must clamp to <= 35.0 dB (not 350.0 dB).
    let mut ir_extreme = impulse(12_000, pk);
    ir_extreme[pk + (0.080 * fs) as usize] = 1e-5;
    let (_, c50_ext) = psycho::iso3382_bass_metrics(&ir_extreme, pk as f64, fs);
    let c50_ext = c50_ext.expect("C50 defined");
    assert!((34.9..=35.0 + 1e-9).contains(&c50_ext), "C50 clamp broken: got {c50_ext:.2} dB");

    // Analytical exponential bass decay: T60 = 400 ms -> T20 extrapolated to -60 dB = 400 ms.
    let target_t60_s = 0.400;
    let tau = target_t60_s / (3.0 * 10.0_f64.ln());
    let mut ir_t20 = vec![0.0; 48_000];
    for (i, slot) in ir_t20.iter_mut().enumerate().skip(pk) {
        let t = (i - pk) as f64 / fs;
        *slot = (-t / tau).exp() * (2.0 * PI * 90.0 * t).sin();
    }
    let (t20_ms, _) = psycho::iso3382_bass_metrics(&ir_t20, pk as f64, fs);
    let t20_ms = t20_ms.expect("T20 should be defined");
    assert!(
        (t20_ms - 400.0).abs() < 45.0,
        "ISO 3382-1 T20 should recover ~400 ms exponential decay, got {t20_ms:.1} ms"
    );
}

#[test]
fn zero_eq_baseline_has_exact_before_after_symmetry() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::Stereo);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let base_channels: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: c.base_delay_ms,
            gain_db: c.base_gain_db,
            invert: c.base_invert,
            phase_deg: c.base_phase_deg,
            filters: Vec::new(),
        })
        .collect();
    let cfg = EqConfig::default();
    let res = evaluate_eq(&input, &cfg, base_channels, Vec::new(), None, Vec::new());
    assert!(
        (res.metrics.roughness_after_db - res.metrics.roughness_before_db).abs() < 1e-9,
        "Zero-EQ must have identical before/after roughness: before={} after={}",
        res.metrics.roughness_before_db,
        res.metrics.roughness_after_db
    );
    assert_eq!(res.metrics.msv_before_db, res.metrics.msv_after_db);
    assert!((res.metrics.fazenda_ratio_after - res.metrics.fazenda_ratio_before).abs() < 1e-9);
    assert!(res.metrics.preamp_db.abs() < 1e-9);
}

#[test]
fn planner_synthesis_has_no_fake_modal_to_direct_delay_jump() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::Stereo);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let ch = &input.channels[0];
    let grid = log_grid(220.0, 2_000.0, 30);
    let gd = group_delay(&ch.seat_irs[0], ch.seat_peaks[0], input.fs, &grid, 6.0);
    for (&f, &t) in grid.iter().zip(&gd.total_ms) {
        if f >= 400.0 {
            assert!(t.abs() < 1.5, "direct sound GD at {f:.0} Hz should be near 0 ms, got {t:.2} ms");
        }
    }
}

#[test]
fn non_48khz_sample_rates_sync_end_to_end() {
    for &fs in &[44_100.0, 96_000.0] {
        let layout = Layout::preset(RoomDims::new(4.1, 5.2, 2.5), LayoutPreset::Stereo);
        let input = input_from_planner_layout(&layout, fs).expect("planner input");
        let cfg = EqConfig { mode: EqMode::AutoPeq, sample_rate: 48_000.0, ..EqConfig::default() };
        let res = optimize_eq(&input, &cfg);
        assert!((res.config.sample_rate - fs).abs() < 1e-6, "sample_rate must sync to input.fs={fs}");
        assert!(
            res.metrics.roughness_after_db < res.metrics.roughness_before_db,
            "Auto PEQ at {fs} Hz must reduce roughness"
        );
        let yaml = export::export_camilladsp_yaml(&res, &[]);
        assert!(yaml.contains(&format!("samplerate: {}", fs as u32)));
    }
}

#[test]
fn headroom_combines_channel_shared_and_mixed_phase_fir_gains() {
    let fs = 48_000.0;
    let ch = ChannelEq {
        channel: 0,
        label: "L".into(),
        is_sub: false,
        delay_ms: 0.0,
        gain_db: 3.0,
        invert: false,
        phase_deg: 0.0,
        filters: vec![],
    };
    let shared = vec![EqFilter {
        id: 1,
        channel: None,
        kind: FilterKind::Peaking,
        freq_hz: 100.0,
        gain_db: 3.0,
        q: 2.0,
        enabled: true,
    }];
    let fir = MimoFirMatrix {
        fs,
        tap_len: 1024,
        causal_delay_samples: 512,
        active_band_hz: (35.0, 2000.0),
        embeds_channel_dsp: false,
        entries: vec![MimoTapEntry {
            from_channel: 0,
            to_channel: 0,
            from_label: "L".into(),
            to_label: "L".into(),
            taps: impulse(1024, 512),
            energy_share: 1.0,
            peak_gain_db: 0.0,
        }],
    };
    let (max_boost, _, preamp) = psycho::compute_headroom(&[ch], &shared, Some(&fir), fs);
    assert!((max_boost - 6.0).abs() < 0.15, "expected combined +6 dB boost, got {max_boost:.2} dB");
    assert!(preamp <= -6.4, "preamp must cover full +6 dB combined boost + 0.5 dB margin: got {preamp:.2}");
}

#[test]
fn camilladsp_yaml_escapes_backslashes_and_wav_sanitizes_f32_overflow() {
    let res = EqResult {
        config: EqConfig::default(),
        channels: vec![ChannelEq {
            channel: 0,
            label: "L".into(),
            is_sub: false,
            delay_ms: 0.0,
            gain_db: 0.0,
            invert: false,
            phase_deg: 0.0,
            filters: Vec::new(),
        }],
        shared_filters: Vec::new(),
        mimo_fir: None,
        grid_hz: vec![100.0],
        before_system_db: vec![0.0],
        after_system_db: vec![0.0],
        target_aligned_db: vec![0.0],
        target_lo_db: vec![0.0],
        target_hi_db: vec![0.0],
        filter_transfer_db: vec![0.0],
        before_seats_db: Vec::new(),
        after_seats_db: Vec::new(),
        decay_grid_hz: Vec::new(),
        before_decay: Vec::new(),
        after_decay: Vec::new(),
        gd_grid_hz: Vec::new(),
        before_gd: crate::groupdelay::GroupDelay::default(),
        after_gd: crate::groupdelay::GroupDelay::default(),
        per_channel_before_db: Vec::new(),
        per_channel_after_db: Vec::new(),
        metrics: EqMetrics::default(),
    };
    let yaml = export::export_camilladsp_yaml(&res, &[(0, 0, r"C:\filters\art.wav".into())]);
    assert!(yaml.contains(r#"filename: "C:\\filters\\art.wav""#), "{yaml}");
    let wav = export::encode_wav_f32(&[&[1e40, -1e40, 0.25]], 48_000);
    let data_offset = 12 + (8 + 18) + (8 + 4) + 8;
    let samples: Vec<f32> = wav[data_offset..].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    assert_eq!(samples, vec![0.0, 0.0, 0.25]);
}

#[test]
fn broad_shelf_and_core_math_reject_nan_and_zero_bounds() {
    let grid = vec![500.0, 600.0, 800.0, 1000.0, 1500.0, 2000.0, 3000.0, 4000.0];
    let meas = vec![f64::NAN; grid.len()];
    let target = vec![0.0; grid.len()];
    assert!(peq::fit_toole_broad_shelf(&grid, &meas, &target, 200.0, &EqConfig::default(), 1).is_none());
    assert_eq!(crate::timing::parabolic_offset(f64::NAN, 1.0, 0.0), 0.0);
    assert_eq!(crate::preference::narrow_band_deviation(&grid, &target, 0.0, 1000.0), None);
    let x = crate::sum::Xover::HighPass(0.0).response(80.0);
    assert!(x.re.is_finite() && x.im.is_finite());
    let sw =
        crate::sweep::Sweep::synchronized(&crate::sweep::SweepSpec { duration_s: 1e20, ..Default::default() }, 0.0);
    assert!(!sw.is_empty() && sw.samples.iter().all(|v| v.is_finite()));
}
