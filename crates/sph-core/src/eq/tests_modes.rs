//! Scientific accuracy, acoustic edge-case, and export spec compliance tests for
//! Auto PEQ, Multi-Sub MSO, MIMO Active Room Treatment, Mixed-Phase FIR, and DSP Exporters.

use super::*;
use crate::calibration::Calibration;
use crate::fft::rfft;
use crate::filters::Biquad;
use crate::planner::{Layout, LayoutPreset};
use crate::room::RoomDims;
use crate::sum::Xover;

fn impulse(len: usize, pk: usize) -> Vec<f64> {
    let mut ir = vec![0.0; len];
    ir[pk] = 1.0;
    ir
}

fn synthetic_single_channel_input(fs: f64, seat_irs: Vec<Vec<f64>>, seat_peaks: Vec<f64>) -> EqInput {
    let n_seats = seat_irs.len();
    EqInput {
        fs,
        source_name: "Synthetic".into(),
        is_measured: true,
        room_schroeder_hz: Some(220.0),
        crossover_hz: None,
        seat_labels: (0..n_seats).map(|i| format!("Seat {}", i + 1)).collect(),
        seat_weights: vec![1.0 / n_seats.max(1) as f64; n_seats],
        calibration: None,
        channels: vec![EqChannelInput {
            channel: 0,
            label: "Main".into(),
            is_sub: false,
            xover: Xover::None,
            f_low_hz: 25.0,
            f_high_hz: 18_000.0,
            base_delay_ms: 0.0,
            base_gain_db: 0.0,
            base_invert: false,
            base_phase_deg: 0.0,
            seat_irs,
            seat_peaks,
        }],
    }
}

#[test]
fn auto_peq_cut_only_never_boosts_and_bass_only_respects_schroeder() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::Stereo);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let cfg = EqConfig {
        mode: EqMode::AutoPeq,
        scope: EqScope::BassOnly,
        aggression: EqAggression::CutOnly,
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);
    for flt in &res.shared_filters {
        if flt.kind.uses_gain() {
            assert!(flt.gain_db <= 0.0, "CutOnly placed positive boost: {flt:?}");
        }
        if flt.kind == FilterKind::Peaking {
            assert!(
                flt.freq_hz <= res.config.schroeder_hz + 1.0,
                "BassOnly placed PEQ above Schroeder ({:.0} Hz): {flt:?}",
                res.config.schroeder_hz
            );
        }
    }
}

#[test]
fn auto_peq_capz_guard_blocks_seat_dependent_null_boost_and_still_cuts_peaks() {
    let fs = 48_000.0;
    let pk = 2_000usize;

    // 3 seats: all share a +8 dB modal peak at 55 Hz; ONLY seat 0 has a -14 dB null at 85 Hz.
    let mut seat0 = impulse(24_000, pk);
    Biquad::peaking(fs, 55.0, 5.0, 8.0).process(&mut seat0);
    Biquad::peaking(fs, 85.0, 6.0, -14.0).process(&mut seat0);

    let mut seat1 = impulse(24_000, pk);
    Biquad::peaking(fs, 55.0, 5.0, 8.0).process(&mut seat1);

    let mut seat2 = impulse(24_000, pk);
    Biquad::peaking(fs, 55.0, 5.0, 8.0).process(&mut seat2);

    let mut input = synthetic_single_channel_input(fs, vec![seat0, seat1, seat2], vec![pk as f64; 3]);
    input.seat_weights = vec![0.7, 0.15, 0.15];

    let cfg = EqConfig {
        mode: EqMode::AutoPeq,
        scope: EqScope::BassOnly,
        aggression: EqAggression::Full,
        spatial_mode: SpatialPoolMode::CapzSpatialGuard,
        target: crate::preference::TargetCurve {
            bass_shelf_db: 0.0,
            tilt_db_per_oct: 0.0,
            ..crate::preference::TargetCurve::harman(0.0)
        },
        subsonic_hpf_hz: 0.0,
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);

    let has_55_cut = res
        .shared_filters
        .iter()
        .any(|f| f.kind == FilterKind::Peaking && (f.freq_hz - 55.0).abs() < 8.0 && f.gain_db <= -3.0);
    assert!(has_55_cut, "Auto PEQ should cut the 55 Hz peak: {:?}", res.shared_filters);

    let bad_85_boost = res
        .shared_filters
        .iter()
        .any(|f| f.kind == FilterKind::Peaking && (f.freq_hz - 85.0).abs() < 12.0 && f.gain_db > 1.5);
    assert!(!bad_85_boost, "CAPZ guard should block boosting seat-dependent 85 Hz null: {:?}", res.shared_filters);
}

#[test]
fn auto_peq_strictly_respects_small_max_filters_budget() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::Stereo);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let cfg = EqConfig {
        mode: EqMode::AutoPeq,
        scope: EqScope::BassAndTilt,
        subsonic_hpf_hz: 20.0,
        max_filters: 1,
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);
    assert!(res.shared_filters.len() <= 1, "exceeded max_filters=1: {:?}", res.shared_filters);
}

#[test]
fn empty_input_does_not_panic_in_any_mode() {
    let empty = EqInput {
        fs: 48_000.0,
        source_name: "Empty".into(),
        is_measured: false,
        room_schroeder_hz: None,
        crossover_hz: None,
        seat_labels: vec![],
        seat_weights: vec![],
        calibration: None,
        channels: vec![],
    };
    for mode in [EqMode::AutoPeq, EqMode::MultiSubMso, EqMode::MimoArt, EqMode::MixedPhase] {
        let cfg = EqConfig { mode, ..EqConfig::default() };
        let res = optimize_eq(&empty, &cfg);
        assert_eq!(res.metrics.active_filter_count, 0);
    }
}

#[test]
fn mso_enforces_strictly_causal_non_negative_delays_and_recovers_inverted_sub() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let delay_samples = (0.004 * fs) as usize;

    let sub1_ir = impulse(16_384, pk);
    let mut sub2_ir = vec![0.0; 16_384];
    sub2_ir[pk + delay_samples] = -1.0;

    let input = EqInput {
        fs,
        source_name: "Analytical Dual Sub".into(),
        is_measured: true,
        room_schroeder_hz: Some(180.0),
        crossover_hz: None,
        seat_labels: vec!["Center".into()],
        seat_weights: vec![1.0],
        calibration: None,
        channels: vec![
            EqChannelInput {
                channel: 0,
                label: "Sub 1".into(),
                is_sub: true,
                xover: Xover::None,
                f_low_hz: 20.0,
                f_high_hz: 200.0,
                base_delay_ms: 0.0,
                base_gain_db: 0.0,
                base_invert: false,
                base_phase_deg: 0.0,
                seat_irs: vec![sub1_ir],
                seat_peaks: vec![pk as f64],
            },
            EqChannelInput {
                channel: 1,
                label: "Sub 2".into(),
                is_sub: true,
                xover: Xover::None,
                f_low_hz: 20.0,
                f_high_hz: 200.0,
                base_delay_ms: 0.0,
                base_gain_db: 0.0,
                base_invert: false,
                base_phase_deg: 0.0,
                seat_irs: vec![sub2_ir],
                seat_peaks: vec![(pk + delay_samples) as f64],
            },
        ],
    };

    let cfg = EqConfig {
        mode: EqMode::MultiSubMso,
        target: crate::preference::TargetCurve::harman(0.0),
        subsonic_hpf_hz: 0.0,
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);

    for ch in &res.channels {
        assert!(ch.delay_ms >= 0.0, "MSO produced acausal negative delay on {}: {} ms", ch.label, ch.delay_ms);
    }
    assert!(
        res.metrics.roughness_after_db < res.metrics.roughness_before_db * 0.5,
        "MSO must fix inverted/delayed dual-sub cancellation: before={:.2} after={:.2}",
        res.metrics.roughness_before_db,
        res.metrics.roughness_after_db
    );
}

#[test]
fn mso_respects_mic_calibration_and_falls_back_cleanly_without_subs() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::Stereo);
    let mut input = input_from_planner_layout(&layout, 48_000.0).expect("planner");
    input.calibration =
        Some(Calibration { points: vec![(20.0, -3.0), (100.0, 0.0), (20_000.0, 2.0)], ..Default::default() });
    let cfg = EqConfig { mode: EqMode::MultiSubMso, ..EqConfig::default() };
    let res = optimize_eq(&input, &cfg);
    assert!(res.metrics.notes.iter().any(|n| n.contains("fell back")), "expected no-sub fallback note");
}

#[test]
fn mimo_art_attenuates_dc_and_infrasonics_and_enforces_headroom() {
    let mut layout = Layout::preset(RoomDims::new(4.4, 5.6, 2.5), LayoutPreset::StereoTwoSubs);
    layout.area = 1;
    let input = input_from_planner_layout(&layout, 48_000.0).expect("dual-sub planner input");
    let cfg = EqConfig {
        mode: EqMode::MimoArt,
        art_ceiling_hz: 150.0,
        art_headroom_db: 0.0,
        subsonic_hpf_hz: 20.0,
        fir_taps: 4096,
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);
    let fir = res.mimo_fir.as_ref().expect("MIMO FIR");
    assert!(fir.embeds_channel_dsp);

    let n_fft = 16_384;
    for entry in &fir.entries {
        let spec = rfft(&entry.taps, n_fft);
        let dc_db = crate::lin_to_db(spec[0].norm());
        assert!(
            dc_db < -15.0,
            "MIMO ART FIR for {} has excessive DC gain ({dc_db:.1} dB) despite 20 Hz subsonic HPF",
            entry.to_label
        );
        assert!(
            entry.peak_gain_db <= 1.2,
            "MIMO ART FIR for {} exceeded 0 dB headroom: {:.2} dB",
            entry.to_label,
            entry.peak_gain_db
        );
    }
}

#[test]
fn mimo_art_all_channels_excluded_falls_back_without_silence() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::StereoSub);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner");
    let all_chs: Vec<usize> = input.channels.iter().map(|c| c.channel).collect();
    let cfg = EqConfig { mode: EqMode::MimoArt, art_excluded_channels: all_chs, ..EqConfig::default() };
    let res = optimize_eq(&input, &cfg);
    let idx_80 =
        res.grid_hz.iter().enumerate().min_by(|a, b| (a.1 - 80.0).abs().total_cmp(&(b.1 - 80.0).abs())).unwrap().0;
    assert!(
        (res.after_system_db[idx_80] - res.before_system_db[idx_80]).abs() < 3.0,
        "all-excluded ART collapsed response at 80 Hz: before={:.1} after={:.1}",
        res.before_system_db[idx_80],
        res.after_system_db[idx_80]
    );
}

#[test]
fn mixed_phase_fir_is_unity_magnitude_even_for_inverted_polarity_and_reduces_excess_gd() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let mut ir = vec![0.0; 24_000];
    ir[pk] = -1.0; // inverted polarity
    Biquad::allpass2(fs, 120.0, 1.0).process(&mut ir);

    let input = synthetic_single_channel_input(fs, vec![ir], vec![pk as f64]);
    let cfg = EqConfig {
        mode: EqMode::MixedPhase,
        fir_taps: 4096,
        subsonic_hpf_hz: 0.0,
        target: crate::preference::TargetCurve::harman(0.0),
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);
    let fir = res.mimo_fir.as_ref().expect("MixedPhase FIR");
    assert!(!fir.embeds_channel_dsp, "MixedPhase FIR must be pure excess-phase linearizer");

    let n_fft = 16_384;
    let df = fs / n_fft as f64;
    let spec = rfft(&fir.entries[0].taps, n_fft);
    for (k, &val) in spec.iter().enumerate().skip(1) {
        let f = k as f64 * df;
        if (40.0..=10_000.0).contains(&f) {
            let db = crate::lin_to_db(val.norm());
            assert!(db.abs() < 0.8, "MixedPhase FIR magnitude deviated at {f:.1} Hz: {db:.2} dB");
        }
    }

    let idx_120 =
        res.gd_grid_hz.iter().enumerate().min_by(|a, b| (a.1 - 120.0).abs().total_cmp(&(b.1 - 120.0).abs())).unwrap().0;
    assert!(
        res.after_gd.excess_ms[idx_120].abs() < res.before_gd.excess_ms[idx_120].abs(),
        "MixedPhase should reduce excess GD at 120 Hz: before={:.2} ms after={:.2} ms",
        res.before_gd.excess_ms[idx_120],
        res.after_gd.excess_ms[idx_120]
    );
}

#[test]
fn exporters_handle_empty_filters_negative_delays_polarity_multi_sub_and_ap1() {
    let layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::StereoTwoSubs);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner");
    let cfg = EqConfig::default();

    let clean_chs: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: 0.0,
            gain_db: 0.0,
            invert: false,
            phase_deg: 0.0,
            filters: vec![],
        })
        .collect();
    let empty_res = evaluate_eq(&input, &cfg, clean_chs, vec![], None, vec![]);
    let empty_yaml = export::export_camilladsp_yaml(&empty_res, &[]);
    assert!(empty_yaml.contains("filters: {}"), "empty CamillaDSP YAML must emit `filters: {{}}`");
    assert!(empty_yaml.contains("pipeline: []"), "empty CamillaDSP YAML must emit `pipeline: []`");

    let mut mod_res = empty_res;
    let sub1_ch = mod_res.channels[2].channel;
    mod_res.channels[2].delay_ms = -4.0;
    mod_res.channels[2].invert = true;
    mod_res.channels[2].filters.push(EqFilter {
        id: 10,
        channel: Some(sub1_ch),
        kind: FilterKind::AllPass1,
        freq_hz: 60.0,
        gain_db: 0.0,
        q: 0.707,
        enabled: true,
    });
    mod_res.channels[3].delay_ms = 1.0;

    let yaml = export::export_camilladsp_yaml(&mod_res, &[]);
    assert!(yaml.contains("delay: 4.000"), "mains should be shifted +4.000 ms for causality:\n{yaml}");
    assert!(yaml.contains("delay: 5.000"), "sub 2 should be shifted to 5.000 ms:\n{yaml}");
    assert!(yaml.contains("inverted: true"));

    let apo = export::export_equalizer_apo(&mod_res, None);
    assert!(apo.contains("Copy: 3=-1*3"), "APO must export polarity inversion:\n{apo}");
    assert!(!apo.contains("Channel: LFE"), "multi-sub APO must not collide on LFE:\n{apo}");
    assert!(apo.contains("Delay: 4.000 ms"), "APO must shift delays causally:\n{apo}");
    assert!(apo.contains("Delay: 5.000 ms"), "APO must preserve relative delay:\n{apo}");
    assert!(
        apo.contains("Filter: ON IIR Order 2 Coefficients"),
        "APO must emit exact IIR coefficients for 1st-order AllPass1:\n{apo}"
    );

    let wav = export::encode_wav_f32(&[&[0.25, f64::NAN, -0.5], &[1.0, f64::INFINITY, 0.0]], 44_100);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2, "2 channels");
    assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), 44_100, "sample rate");
    let data_offset = 12 + (8 + 18) + (8 + 4) + 8;
    let samples: Vec<f32> = wav[data_offset..].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    assert_eq!(samples, vec![0.25, 1.0, 0.0, 0.0, -0.5, 0.0]);
}

#[test]
fn fdw_smoothed_db_avoids_phase_rotation_cancellation() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let mut ir = impulse(24_000, pk);
    // All-pass filter rotates phase 360 deg around 100 Hz while keeping true magnitude strictly 0 dB.
    Biquad::allpass2(fs, 100.0, 1.2).process(&mut ir);
    let grid = crate::response::log_grid(25.0, 10_000.0, 140);
    let db = psycho::fdw_smoothed_db(&ir, pk as f64, fs, &grid, 10.0, 6.0, None);
    for (&f, &v) in grid.iter().zip(&db) {
        assert!(v.abs() < 0.6, "fdw_smoothed_db collapsed unity all-pass at {f:.1} Hz: {v:.2} dB");
    }
}

#[test]
fn auto_peq_tracks_preference_curve_bass_shelf_and_respects_boost_cap() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let input = synthetic_single_channel_input(fs, vec![impulse(24_000, pk)], vec![pk as f64]);

    let run = |shelf: f64, tilt: f64, aggression: EqAggression| {
        let cfg = EqConfig {
            mode: EqMode::AutoPeq,
            scope: EqScope::BassOnly,
            aggression,
            subsonic_hpf_hz: 0.0,
            target: crate::preference::TargetCurve {
                bass_shelf_db: shelf,
                tilt_db_per_oct: tilt,
                ..crate::preference::TargetCurve::harman(shelf)
            },
            ..EqConfig::default()
        };
        optimize_eq(&input, &cfg)
    };

    let mean_in = |res: &EqResult, lo: f64, hi: f64| -> f64 {
        let vals: Vec<f64> = res
            .grid_hz
            .iter()
            .zip(&res.after_system_db)
            .filter(|(&f, _)| f >= lo && f <= hi)
            .map(|(_, &v)| v)
            .collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    };

    let r_flat = run(0.0, 0.0, EqAggression::Full);
    let r_studio = run(1.0, -0.4, EqAggression::Full);
    let r_h4 = run(4.0, -0.8, EqAggression::Full);
    let r_h8 = run(8.0, -1.0, EqAggression::Full);

    assert_eq!(r_flat.shared_filters.len(), 0, "flat response on flat target needs no filters");
    assert!(
        r_h4.shared_filters.iter().any(|f| f.kind == FilterKind::LowShelf && f.gain_db > 1.0),
        "Harman +4 should shape broad bass shelf with a LowShelf: {:?}",
        r_h4.shared_filters
    );
    let bass_flat = mean_in(&r_flat, 30.0, 100.0);
    let bass_studio = mean_in(&r_studio, 30.0, 100.0);
    let bass_h4 = mean_in(&r_h4, 30.0, 100.0);
    let bass_h8 = mean_in(&r_h8, 30.0, 100.0);
    assert!(
        bass_studio > bass_flat + 1.0 && bass_h4 > bass_studio + 2.0 && bass_h8 > bass_h4 + 0.3,
        "post-EQ bass must rise with preference shelf: flat={bass_flat:.2}, studio={bass_studio:.2}, +4={bass_h4:.2}, +8={bass_h8:.2}"
    );
    assert!(r_h4.metrics.roughness_after_db < r_h4.metrics.roughness_before_db * 0.5);

    // Balanced (+3 dB) must cap cumulative boost rather than stacking multiple +3 dB filters.
    let r_bal = run(8.0, -1.0, EqAggression::Balanced);
    assert!(
        r_bal.metrics.max_boost_db <= 3.6,
        "Balanced mode exceeded cumulative +3 dB boost envelope: {:.2} dB ({:?})",
        r_bal.metrics.max_boost_db,
        r_bal.shared_filters
    );
}

#[test]
fn auto_peq_and_mso_follow_preference_curve_on_sub_plus_mains_room() {
    let mut layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::StereoSub);
    layout.area = 1;
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner StereoSub");

    let mean_bass = |res: &EqResult| -> f64 {
        let vals: Vec<f64> = res
            .grid_hz
            .iter()
            .zip(&res.after_system_db)
            .filter(|(&f, _)| (30.0..=110.0).contains(&f))
            .map(|(_, &v)| v)
            .collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    };
    let mean_err = |res: &EqResult| -> f64 {
        let vals: Vec<f64> = res
            .grid_hz
            .iter()
            .zip(res.after_system_db.iter().zip(&res.target_aligned_db))
            .filter(|(&f, _)| (30.0..=120.0).contains(&f))
            .map(|(_, (&a, &t))| a - t)
            .collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    };

    for mode in [EqMode::AutoPeq, EqMode::MultiSubMso] {
        let r0 = optimize_eq(
            &input,
            &EqConfig { mode, target: crate::preference::TargetCurve::harman(0.0), ..EqConfig::default() },
        );
        let r4 = optimize_eq(
            &input,
            &EqConfig { mode, target: crate::preference::TargetCurve::harman(4.0), ..EqConfig::default() },
        );
        let r8 = optimize_eq(
            &input,
            &EqConfig { mode, target: crate::preference::TargetCurve::harman(8.0), ..EqConfig::default() },
        );

        for (lbl, r) in [("+0", &r0), ("+4", &r4), ("+8", &r8)] {
            assert!(
                r.metrics.roughness_after_db < r.metrics.roughness_before_db - 1.0,
                "{mode:?} {lbl} failed to flatten bass to target: {:.2} -> {:.2}",
                r.metrics.roughness_before_db,
                r.metrics.roughness_after_db
            );
        }
        let (b0, b4, b8) = (mean_bass(&r0), mean_bass(&r4), mean_bass(&r8));
        assert!(
            b4 > b0 + 1.5 && b8 > b4 + 1.0,
            "{mode:?} post-EQ bass did not track preference curve: +0={b0:.2}, +4={b4:.2}, +8={b8:.2}"
        );
        assert!(
            mean_err(&r0).abs() < 3.0,
            "{mode:?} +0 dB over-cut bass below preference curve: mean(after-target) = {:+.2} dB",
            mean_err(&r0)
        );
    }
}

#[test]
fn auto_peq_on_measured_reverberant_room_matches_preference_curve_without_fdw_offset() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let len = 32_768usize;
    let mut ir = impulse(len, pk);

    // Add realistic room reflections + diffuse reverberant tail (RT60 ~ 0.45 s) so steady-state
    // energy in 200-2000 Hz exceeds the 10-cycle FDW direct window by ~5-6 dB (just like a real
    // measured living room). Deterministic LCG keeps the test 100% reproducible.
    let tau_s = 0.45 / (3.0 * 10.0_f64.ln());
    let mut rng = 0x1234_5678_9abc_def0_u64;
    let tail_start = pk + (0.012 * fs) as usize;
    for (n, slot) in ir.iter_mut().enumerate().skip(tail_start) {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let u = ((rng >> 33) as f64 / (u32::MAX as f64)) * 2.0 - 1.0;
        let t = (n - pk) as f64 / fs;
        *slot += 0.14 * (-t / tau_s).exp() * u;
    }
    // Add realistic bass room modes (+7.5 dB @ 38 Hz, +6.5 dB @ 90 Hz) on top of a Harman-like bass.
    Biquad::low_shelf(fs, 105.0, 0.707, 4.0).process(&mut ir);
    Biquad::peaking(fs, 38.0, 5.0, 7.5).process(&mut ir);
    Biquad::peaking(fs, 90.0, 5.0, 6.5).process(&mut ir);

    // Confirm raw uncompensated 10-cycle FDW would indeed drop 200-2000 Hz by > 3 dB vs steady-state.
    let check_grid = crate::response::log_grid(200.0, 2_000.0, 40);
    let raw_fdw = psycho::fdw_smoothed_db(&ir, pk as f64, fs, &check_grid, 10.0, 6.0, None);
    let steady = psycho::ir_smoothed_db(&ir, fs, &check_grid, 6.0, None);
    let fdw_drop_db = steady.iter().zip(&raw_fdw).map(|(s, f)| s - f).sum::<f64>() / check_grid.len() as f64;
    assert!(fdw_drop_db > 3.0, "fixture should exhibit strong reverberant FDW drop, got {fdw_drop_db:.2} dB");

    let mut input = synthetic_single_channel_input(fs, vec![ir], vec![pk as f64]);
    input.room_schroeder_hz = Some(150.0);

    let run = |shelf: f64| {
        optimize_eq(
            &input,
            &EqConfig {
                mode: EqMode::AutoPeq,
                scope: EqScope::BassOnly,
                aggression: EqAggression::Balanced,
                fdw_cycles: 10.0,
                subsonic_hpf_hz: 20.0,
                target: crate::preference::TargetCurve::harman(shelf),
                ..EqConfig::default()
            },
        )
    };

    let mean_err = |res: &EqResult, lo: f64, hi: f64| -> f64 {
        let vals: Vec<f64> = res
            .grid_hz
            .iter()
            .zip(res.after_system_db.iter().zip(&res.target_aligned_db))
            .filter(|(&f, _)| f >= lo && f <= hi)
            .map(|(_, (&a, &t))| a - t)
            .collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    };
    let at_err = |res: &EqResult, f0: f64| -> f64 {
        let i = res.grid_hz.iter().enumerate().min_by(|a, b| (a.1 - f0).abs().total_cmp(&(b.1 - f0).abs())).unwrap().0;
        res.after_system_db[i] - res.target_aligned_db[i]
    };

    let r4 = run(4.0);
    let err_band = mean_err(&r4, 30.0, 145.0);
    let err_38 = at_err(&r4, 38.0);
    let err_90 = at_err(&r4, 90.0);
    assert!(
        err_band.abs() < 1.5,
        "measured reverberant Auto PEQ shifted bass away from preference curve: mean(after-target)={err_band:+.2} dB"
    );
    assert!(
        err_38.abs() < 1.8 && err_90.abs() < 1.8,
        "modal peaks should land on preference curve, not 5 dB below: err@38={err_38:+.2}, err@90={err_90:+.2}"
    );
    assert!(r4.metrics.roughness_after_db < r4.metrics.roughness_before_db * 0.5);

    // Changing preference curve shelf from +0 to +4 to +8 must track monotonically on measured IRs too.
    let r0 = run(0.0);
    let r8 = run(8.0);
    let mean_bass = |res: &EqResult| -> f64 {
        let vals: Vec<f64> = res
            .grid_hz
            .iter()
            .zip(&res.after_system_db)
            .filter(|(&f, _)| (30.0..=120.0).contains(&f))
            .map(|(_, &v)| v)
            .collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    };
    let (b0, b4, b8) = (mean_bass(&r0), mean_bass(&r4), mean_bass(&r8));
    assert!(
        b4 > b0 + 2.0 && b8 > b4 + 1.0,
        "measured Auto PEQ bass must track preference curve: +0={b0:.2}, +4={b4:.2}, +8={b8:.2}"
    );
}
