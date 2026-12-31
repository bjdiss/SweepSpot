//! Quantitative regression tests verifying all fixes from the scientific & mathematical audit.

use sph_core::acoustics::{self, treatment_absorption_on, SimOptions};
use sph_core::analysis::{Measurement, SpeakerCapture};
use sph_core::assess::{extension_hz_from, AssessOptions, TakeInput};
use sph_core::eq::eval::input_from_measured;
use sph_core::eq::export::{
    export_camilladsp_yaml, export_equalizer_apo, export_pipewire_filter_chain, PipeWireExportOptions,
};
use sph_core::eq::mimo_art::optimize_mimo_art;
use sph_core::eq::mixed_phase::optimize_mixed_phase;
use sph_core::eq::psycho::{compute_headroom, iso3382_bass_metrics};
use sph_core::eq::{ChannelEq, EqChannelInput, EqConfig, EqInput, EqMode, EqResult, MimoFirMatrix, MimoTapEntry};
use sph_core::fft::rfft;
use sph_core::filters::Biquad;
use sph_core::groupdelay::bass_ringing_decays;
use sph_core::insights::{build_report, early_reflections, ReportOptions};
use sph_core::mounting::mounting;
use sph_core::planner::calibration::{build_calibration_from_fit, solve_base_rt60_for_wall};
use sph_core::planner::{heatmap, Layout, LayoutPreset, MapKind, ObjectKind, RoomObject, WallConstruction};
use sph_core::preference::{low_frequency_extension, TargetCurve};
use sph_core::ranking::{rank, Candidate, Verdict};
use sph_core::response::log_grid;
use sph_core::room::{Bay, CutoutCorner, Footprint, ModalModel, Point3, RoomDims, SlopeWall};
use sph_core::sub_config::SubTune;
use sph_core::sum::Xover;
use sph_core::treatment::{apply_modal_damping_typed, effective_lf_rt60};
use sph_core::SPEED_OF_SOUND;
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;

#[test]
fn extension_detection_ignores_isolated_passband_dips_above_rolloff() {
    let grid = log_grid(20.0, 20_000.0, 240);
    // Ideal 4th-order Butterworth HPF at 60 Hz (true -6 dB ≈ 52.3 Hz) plus an isolated -8 dB dip at 240 Hz.
    let curve: Vec<f64> = grid
        .iter()
        .map(|&f| {
            let hp = -10.0 * (1.0 + (60.0 / f).powi(8)).log10();
            let dip = -8.0 * (-0.5 * ((f / 240.0).log2() / 0.04).powi(2)).exp();
            hp + dip
        })
        .collect();
    let ext_pref = low_frequency_extension(&grid, &curve);
    let ext_assess = extension_hz_from(&grid, &curve, 80.0, 250.0);
    assert!(ext_pref < 70.0, "low_frequency_extension poisoned by 240 Hz dip: {ext_pref:.1} Hz");
    assert!(ext_assess < 70.0, "extension_hz_from poisoned by 240 Hz dip: {ext_assess:.1} Hz");
}

#[test]
fn bass_ringing_has_no_circular_wraparound_at_96k_and_192k() {
    for fs in [96_000.0, 192_000.0] {
        let mut ir = vec![0.0; 32_768];
        ir[512] = 1.0;
        let rings = bass_ringing_decays(&ir, 512.0, fs);
        assert!(!rings.is_empty());
        let max_ms = rings.iter().map(|r| r.decay_ms).fold(0.0_f64, f64::max);
        assert!(max_ms < 20.0, "fs={fs}: unexpected wrap-around ringing {max_ms:.1} ms");
    }
}

#[test]
fn early_reflections_does_not_leak_lateral_skirt_into_ultra_early_window() {
    let fs: f64 = 48_000.0;
    let pk = 480usize;
    let mut ir = vec![0.0; 4096];
    ir[pk] = 1.0;
    // Single -5 dB lateral reflection at 5.2 ms (zero reflections in 1-5 ms).
    let lat_idx = pk + (0.0052 * fs).round() as usize;
    ir[lat_idx] = sph_core::db_to_lin(-5.0);
    let er = early_reflections(&ir, pk as f64, fs, SPEED_OF_SOUND).expect("early reflections");
    let ultra = er.ultra_early_db.unwrap();
    let lateral = er.lateral_window_db.unwrap();
    assert!(lateral > -8.0 && lateral < -2.0, "unexpected lateral_window_db={lateral:.2}");
    assert!(ultra < -35.0, "lateral skirt leaked into ultra_early_db={ultra:.2}");
}

#[test]
fn ranking_exact_tie_with_zero_sigma_is_tied_half_half() {
    let cands =
        [Candidate { score: 80.0, repeats: 1.0, points: 1 }, Candidate { score: 80.0, repeats: 1.0, points: 1 }];
    let r = rank(&cands, 0.0, 42).unwrap();
    assert_eq!(r.verdict, vec![Verdict::Tied, Verdict::Tied]);
    assert!((r.p_best[0] - 0.5).abs() < 1e-6 && (r.p_best[1] - 0.5).abs() < 1e-6, "{:?}", r.p_best);
}

#[test]
fn subtune_dc_is_real_and_filtfilt_has_no_dc_boundary_error() {
    let t = SubTune { delay_ms: 5.0, invert: false, phase_deg: 90.0, gain_db: 0.0 };
    let dc = t.factor(0.0);
    assert!(dc.im.abs() < 1e-12 && (dc.re - 1.0).abs() < 1e-12, "SubTune DC={dc}");

    let mut x = vec![1.0; 256];
    Biquad::lowpass(48_000.0, 250.0, std::f64::consts::FRAC_1_SQRT_2).process_zero_phase(&mut x);
    let max_err = x.iter().map(|v| (v - 1.0).abs()).fold(0.0_f64, f64::max);
    assert!(max_err < 1e-6, "filtfilt DC boundary error: {max_err}");
}

#[test]
fn input_from_measured_preserves_fractional_half_sample_alignment() {
    let fs = 48_000.0;
    let mut ir = vec![0.0; 4096];
    sph_core::resample::fractional_impulse(&mut ir, 512.0, 1.0, 0.9);
    let m = Measurement {
        fs,
        input_rate: fs,
        reference_channel: 0,
        speakers: vec![
            SpeakerCapture {
                channel: 0,
                ir: ir.clone(),
                peak_in_ir: 512.0,
                delay_s: 0.0,
                start_s: 0.0,
                peak_amplitude: 1.0,
                snr_db: 80.0,
            },
            SpeakerCapture {
                channel: 1,
                ir,
                peak_in_ir: 512.0,
                delay_s: 0.0,
                start_s: 0.5 / fs,
                peak_amplitude: 1.0,
                snr_db: 80.0,
            },
        ],
        reference_last: None,
        probes: vec![],
        thd: vec![],
        clock_drift_ppm: 0.0,
        latency_s: 0.0,
        repeatability_db: None,
        input_peak_dbfs: -12.0,
        sweep_band_hz: None,
    };
    let rep = build_report(&m, None, &ReportOptions::default());
    let inp = input_from_measured(
        "test",
        &[TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 }],
        &AssessOptions::default(),
        Some(200.0),
    )
    .unwrap();
    let s0 = rfft(&inp.channels[0].seat_irs[0], 4096);
    let s1 = rfft(&inp.channels[1].seat_irs[0], 4096);
    let k = (12_000.0 / (fs / 4096.0)).round() as usize;
    let f = k as f64 * (fs / 4096.0);
    let expected_phase = -2.0 * PI * f * (0.5 / fs);
    let actual_phase = (s1[k] / s0[k]).arg();
    let err_deg = (actual_phase - expected_phase).sin().atan2((actual_phase - expected_phase).cos()).to_degrees().abs();
    assert!(err_deg < 2.0, "fractional shift phase error at 12 kHz: {err_deg:.2}°");
}

#[test]
fn iso3382_t20_enforces_inr_and_headroom_avoids_fir_scalloping() {
    let fs = 48_000.0;
    let n = 48_000usize;
    let pk = 1000usize;
    let tau = 0.400 / (6.0 * 10f64.ln());
    let mut rng = sph_core::rng::Rng::new(77);
    let mut ir = vec![0.0; n];
    for (i, s) in ir.iter_mut().enumerate().skip(pk) {
        let t = (i - pk) as f64 / fs;
        *s = (-t / tau).exp() * (2.0 * PI * 90.0 * t).sin() + sph_core::db_to_lin(-22.0) * rng.gaussian();
    }
    let (t20, _) = iso3382_bass_metrics(&ir, pk as f64, fs);
    assert!(t20.is_none(), "expected None for T20 at ~22 dB INR, got {t20:?}");

    // 96 kHz MIMO FIR with a +6 dB gain shifted by 20 ms must report ~6 dB boost (no scalloping loss).
    let fs96 = 96_000.0;
    let mut taps = vec![0.0; 4096];
    taps[1024] = sph_core::db_to_lin(6.0);
    let mat = MimoFirMatrix {
        fs: fs96,
        tap_len: 4096,
        causal_delay_samples: 1024 + (0.020 * fs96) as usize,
        active_band_hz: (20.0, 200.0),
        entries: vec![MimoTapEntry {
            from_channel: 0,
            to_channel: 0,
            from_label: "L".into(),
            to_label: "L".into(),
            taps,
            energy_share: 1.0,
            peak_gain_db: 6.0,
        }],
        embeds_channel_dsp: true,
    };
    let (boost, _, preamp) = compute_headroom(&[], &[], Some(&mat), fs96);
    assert!(boost > 5.5, "FIR boost scalloped: {boost:.2} dB");
    assert!(preamp <= -6.0, "insufficient preamp for +6 dB FIR: {preamp:.2} dB");
}

#[test]
fn mixed_phase_and_mimo_art_preserve_dc_excluded_channels_and_delays() {
    let fs = 48_000.0;
    let mut ir = vec![0.0; 4096];
    ir[0] = 1.0; // pk_i = 0 must not be zeroed by fade_in
    let inp = EqInput {
        fs,
        source_name: "test".into(),
        is_measured: true,
        room_schroeder_hz: Some(200.0),
        crossover_hz: None,
        seat_labels: vec!["Seat".into()],
        seat_weights: vec![1.0],
        calibration: None,
        channels: vec![EqChannelInput {
            channel: 0,
            label: "Left".into(),
            is_sub: false,
            xover: Xover::None,
            f_low_hz: 40.0,
            f_high_hz: 18_000.0,
            base_delay_ms: 0.0,
            base_gain_db: 0.0,
            base_invert: false,
            base_phase_deg: 0.0,
            seat_irs: vec![ir],
            seat_peaks: vec![0.0],
        }],
    };
    let cfg = EqConfig { mode: EqMode::MixedPhase, fir_taps: 2048, ..EqConfig::default() };
    let mp = optimize_mixed_phase(&inp, &cfg);
    assert!(mp.mimo_fir.is_some());

    // MIMO ART: excluded channel must keep ~0 dB nominal drive below f_art_hi, and +15 ms delay must survive.
    let mut sub_ir = vec![0.0; 4096];
    sub_ir[512] = 1.0;
    let mut main_ir = vec![0.0; 4096];
    main_ir[512] = 1.0;
    let art_inp = EqInput {
        fs,
        source_name: "test".into(),
        is_measured: true,
        room_schroeder_hz: Some(200.0),
        crossover_hz: None,
        seat_labels: vec!["Seat".into()],
        seat_weights: vec![1.0],
        calibration: None,
        channels: vec![
            EqChannelInput {
                channel: 0,
                label: "Left".into(),
                is_sub: false,
                xover: Xover::None,
                f_low_hz: 40.0,
                f_high_hz: 18_000.0,
                base_delay_ms: 0.0,
                base_gain_db: 0.0,
                base_invert: false,
                base_phase_deg: 0.0,
                seat_irs: vec![main_ir],
                seat_peaks: vec![512.0],
            },
            EqChannelInput {
                channel: 1,
                label: "Sub".into(),
                is_sub: true,
                xover: Xover::None,
                f_low_hz: 20.0,
                f_high_hz: 200.0,
                base_delay_ms: 15.0,
                base_gain_db: 0.0,
                base_invert: false,
                base_phase_deg: 0.0,
                seat_irs: vec![sub_ir],
                seat_peaks: vec![512.0],
            },
        ],
    };
    let art_cfg = EqConfig {
        mode: EqMode::MimoArt,
        fir_taps: 1024,
        art_ceiling_hz: 150.0,
        art_excluded_channels: vec![0],
        ..EqConfig::default()
    };
    let art_res = optimize_mimo_art(&art_inp, &art_cfg);
    let fir = art_res.mimo_fir.unwrap();
    assert!(fir.tap_len >= 2048, "tap_len {} too small for +15 ms delay", fir.tap_len);
    let left_entry = fir.entries.iter().find(|e| e.to_channel == 0).unwrap();
    let l_spec = rfft(&left_entry.taps, 8192);
    let k80 = (80.0 / (fs / 8192.0)).round() as usize;
    let left_80_db = sph_core::lin_to_db(l_spec[k80].norm());
    assert!(left_80_db > -2.0, "excluded Left channel attenuated at 80 Hz: {left_80_db:.1} dB");
}

#[test]
fn exporters_include_positive_base_gain_in_preamp() {
    let res = EqResult {
        config: EqConfig::default(),
        channels: vec![ChannelEq {
            channel: 0,
            label: "Sub".into(),
            is_sub: true,
            delay_ms: 0.0,
            gain_db: 10.0,
            invert: false,
            phase_deg: 0.0,
            filters: vec![],
        }],
        shared_filters: vec![],
        mimo_fir: None,
        grid_hz: vec![],
        before_system_db: vec![],
        after_system_db: vec![],
        target_aligned_db: vec![],
        target_lo_db: vec![],
        target_hi_db: vec![],
        filter_transfer_db: vec![],
        before_seats_db: vec![],
        after_seats_db: vec![],
        decay_grid_hz: vec![],
        before_decay: vec![],
        after_decay: vec![],
        gd_grid_hz: vec![],
        before_gd: Default::default(),
        after_gd: Default::default(),
        per_channel_before_db: vec![],
        per_channel_after_db: vec![],
        metrics: sph_core::eq::EqMetrics { preamp_db: 0.0, ..Default::default() },
    };
    let camilla = export_camilladsp_yaml(&res, &[]);
    assert!(
        camilla.contains("gain: -10.50") || camilla.contains("gain: -10."),
        "CamillaDSP missing preamp:\n{camilla}"
    );
    let apo = export_equalizer_apo(&res, None);
    assert!(apo.contains("Preamp: -10.50 dB") || apo.contains("Preamp: -10."), "APO missing preamp:\n{apo}");
    let pw = export_pipewire_filter_chain(&res, &PipeWireExportOptions::default());
    assert!(pw.conf.contains("preamp_0"), "PipeWire missing preamp:\n{}", pw.conf);
}

#[test]
fn air_gap_does_not_null_at_quarter_wave_and_concrete_rt60_is_not_clamped() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let flush = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.4, 0.10, 1.2);
    let gap = RoomObject { air_gap: Some(0.30), ..flush };
    let m_bare = ModalModel::new(room, 280.0, 0.7, SPEED_OF_SOUND);
    let mut m_flush = m_bare.clone();
    let mut m_gap = m_bare.clone();
    apply_modal_damping_typed(&mut m_flush, &[flush], &[]);
    apply_modal_damping_typed(&mut m_gap, &[gap], &[]);

    // Evaluate transfer magnitude near 245 Hz (quarter wave of 0.35 m): gap must damp at least as much as flush.
    let src = m_bare.shapes(&Point3::new(0.2, 0.2, 0.2));
    let rcv = m_bare.shapes(&Point3::new(2.2, 3.0, 1.1));
    let freqs = [240.0, 245.0, 250.0];
    let p_flush: f64 = m_flush.transfer(&src, &rcv, &freqs).iter().map(|c| c.norm_sqr()).sum();
    let p_gap: f64 = m_gap.transfer(&src, &rcv, &freqs).iter().map(|c| c.norm_sqr()).sum();
    assert!(
        p_gap <= p_flush * 1.01,
        "air gap damped less than flush near quarter-wave: gap={p_gap} vs flush={p_flush}"
    );
    assert!(effective_lf_rt60(&m_gap) < effective_lf_rt60(&m_bare));

    // Concrete room with target RT60 = 2.5 s must not slam to 5.0 s due to old 2.0 s clamp.
    let (base_rt, clamped) = solve_base_rt60_for_wall(room, WallConstruction::Concrete, &[], &[], 2.5);
    assert!(!clamped && (base_rt - 2.5).abs() < 1e-6, "Concrete 2.5 s returned ({base_rt}, {clamped})");
    assert!((effective_lf_rt60(&m_bare) - 0.7).abs() < 1e-6);
}

#[test]
fn slanted_drywall_vertical_mode_matches_flat_box_and_l_room_simulates() {
    let flat = RoomDims::new(4.5, 6.0, 2.50);
    let tiny_slope = RoomDims::slanted(4.5, 6.0, 2.50, 2.502, SlopeWall::Back);
    let mut mf = ModalModel::new(flat, 100.0, 0.5, SPEED_OF_SOUND);
    let mut ms = ModalModel::new(tiny_slope, 100.0, 0.5, SPEED_OF_SOUND);
    sph_core::planner::wall_construction::apply_wall_model(&mut mf, WallConstruction::Drywall);
    sph_core::planner::wall_construction::apply_wall_model(&mut ms, WallConstruction::Drywall);
    let rt_flat = effective_lf_rt60(&mf);
    let rt_sloped = effective_lf_rt60(&ms);
    let rel = (rt_flat - rt_sloped).abs() / rt_flat;
    assert!(rel < 0.05, "Drywall LF RT60 jumped across flat/sloped boundary: flat={rt_flat:.3} sloped={rt_sloped:.3}");

    // L-room near grazing corner simulates cleanly with valid finite acoustics metrics.
    let l_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 2.0,
        cut_length: 2.5,
    });
    let mut lay = Layout::preset(l_room, LayoutPreset::Stereo);
    lay.speakers[0].pos = Point3::new(2.95, 2.0, 1.0);
    lay.seat = Point3::new(3.05, 5.0, 1.0);
    let sim =
        acoustics::simulate(&lay, &SimOptions { rays: 256, ..Default::default() }, &AtomicBool::new(false)).unwrap();
    assert!(sim.speakers[0].shadow_db[4] < 8.0, "grazing L-corner had excessive loss: {:?}", sim.speakers[0].shadow_db);
}

#[test]
fn acoustics_bay_header_rotated_ceiling_panel_and_heatmap_power_norm() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let lay = Layout::preset(room, LayoutPreset::Stereo);
    let fmap = heatmap(&lay, MapKind::Frequency { hz: 57.0 }, 4.0, &AtomicBool::new(false)).unwrap();
    let mean_pow = fmap.values.iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>() / fmap.values.len() as f64;
    assert!((mean_pow - 1.0).abs() < 1e-6, "heatmap mean linear power={mean_pow}");

    // Rotated ceiling panel absorption uses OBB areas cleanly.
    let mut panel = RoomObject::ceiling_panel(ObjectKind::Panel10, 2.0, 2.0, false);
    panel.angle_deg = 45.0;
    let m = mounting(room, &panel);
    let abs = treatment_absorption_on(room, &panel, &[], sph_core::floor_covering::FloorCovering::Hard, &m);
    assert!(abs.is_some());

    // Bay room simulates cleanly with header occlusion enabled.
    let bay_room = room.with_bay(Some(Bay::new(SlopeWall::Back)));
    let bay_lay = Layout::preset(bay_room, LayoutPreset::Stereo);
    let sim = acoustics::simulate(&bay_lay, &SimOptions { rays: 512, ..Default::default() }, &AtomicBool::new(false))
        .unwrap();
    assert!(sim.speakers.iter().all(|sp| sp.rt60.iter().all(|v| v.is_finite() && *v > 0.05)));

    // Minimum-phase calibrated curve builds cleanly.
    let mut cal_fit_corr = BTreeMap::new();
    let grid = log_grid(20.0, 200.0, 16);
    cal_fit_corr.insert(0, grid.iter().map(|&f| -10.0 * (1.0 + (45.0 / f).powi(4)).log10()).collect());
    let fit = sph_core::room::RoomFit {
        geometry: sph_core::room::Geometry { room, listener: Point3::new(2.25, 3.6, 1.1), speakers: BTreeMap::new() },
        model: ModalModel::new(room, 200.0, 0.4, SPEED_OF_SOUND),
        grid,
        corrections: cal_fit_corr,
        residual_db: 1.0,
    };
    let mut roles = BTreeMap::new();
    roles.insert(0, sph_core::channels::Role::Left);
    let cal = build_calibration_from_fit(&fit, &roles, &[], &[], "test", (20.0, 200.0), 0);
    assert!(cal.apply_curve && !cal.mains_corr_db.is_empty());
    let _ = TargetCurve::default();
}
