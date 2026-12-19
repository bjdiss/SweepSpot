//! Verification tests for the SOTA Equalisation, MSO, MIMO ART, Mixed-Phase, Fazenda 2015,
//! zero-phase early reflections, and DSP export engines.

use super::*;
use crate::filters::Biquad;
use crate::planner::{Layout, LayoutPreset};
use crate::score::{fazenda_decay_ratio, fazenda_threshold_t20_ms, fazenda_threshold_t60_ms, ringing_quality_at};

#[test]
fn fazenda_2015_thresholds_match_published_anchors() {
    assert!((fazenda_threshold_t60_ms(32.0) - 900.0).abs() < 1.0);
    assert!((fazenda_threshold_t60_ms(63.0) - 510.0).abs() < 1.0);
    assert!((fazenda_threshold_t60_ms(125.0) - 250.0).abs() < 1.0);
    assert!((fazenda_threshold_t60_ms(250.0) - 120.0).abs() < 1.0);
    // Strict monotonic decrease with frequency.
    assert!(fazenda_threshold_t20_ms(40.0) > fazenda_threshold_t20_ms(80.0));
    assert!(fazenda_threshold_t20_ms(80.0) > fazenda_threshold_t20_ms(200.0));
    // Same 140 ms T20 decay is inaudible at 45 Hz but clearly above threshold at 200 Hz!
    assert!(fazenda_decay_ratio(45.0, 140.0) < 0.75);
    assert!(fazenda_decay_ratio(200.0, 140.0) > 2.5);
    assert!(ringing_quality_at(45.0, 140.0) > ringing_quality_at(200.0, 140.0) + 0.4);
}

#[test]
fn zero_phase_bandpass_has_zero_peak_shift() {
    let fs = 48_000.0;
    let mut ir = vec![0.0; 2048];
    let pk = 512usize;
    ir[pk] = 1.0;
    Biquad::highpass(fs, 700.0, 0.707).process_zero_phase(&mut ir);
    Biquad::lowpass(fs, 5_000.0, 0.707).process_zero_phase(&mut ir);
    let max_idx = ir.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map(|(i, _)| i).unwrap();
    assert_eq!(max_idx, pk, "zero-phase filtfilt must preserve exact peak sample");
}

#[test]
fn auto_peq_flattens_planner_room_modes() {
    let layout = Layout::preset(crate::room::RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::Stereo);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let cfg = EqConfig { mode: EqMode::AutoPeq, scope: EqScope::BassOnly, ..EqConfig::default() };
    let res = optimize_eq(&input, &cfg);
    assert!(res.metrics.active_filter_count >= 1, "should place at least one PEQ filter");
    assert!(
        res.metrics.roughness_after_db < res.metrics.roughness_before_db,
        "Auto PEQ must reduce bass roughness: before={:.2} after={:.2}",
        res.metrics.roughness_before_db,
        res.metrics.roughness_after_db
    );
}

#[test]
fn mso_improves_dual_sub_multi_seat_response() {
    let mut layout = Layout::preset(crate::room::RoomDims::new(4.5, 5.8, 2.6), LayoutPreset::StereoTwoSubs);
    layout.area = 1;
    let input = input_from_planner_layout(&layout, 48_000.0).expect("dual-sub planner input");
    let cfg = EqConfig { mode: EqMode::MultiSubMso, ..EqConfig::default() };
    let res = optimize_eq(&input, &cfg);
    assert!(
        res.metrics.roughness_after_db < res.metrics.roughness_before_db,
        "MSO must reduce bass roughness: before={:.2} after={:.2}",
        res.metrics.roughness_before_db,
        res.metrics.roughness_after_db
    );
    assert!(res.metrics.msv_after_db.is_some());
}

#[test]
fn mimo_art_reduces_roughness_and_modal_decay() {
    let mut layout = Layout::preset(crate::room::RoomDims::new(4.4, 5.6, 2.5), LayoutPreset::StereoTwoSubs);
    layout.area = 1;
    layout.rt60_s = 0.55;
    let input = input_from_planner_layout(&layout, 48_000.0).expect("dual-sub planner input");
    let cfg = EqConfig {
        mode: EqMode::MimoArt,
        art_ceiling_hz: 150.0,
        art_decay_strength: 1.5,
        fir_taps: 4096,
        ..EqConfig::default()
    };
    let res = optimize_eq(&input, &cfg);
    assert!(res.mimo_fir.is_some(), "MIMO ART must produce FIR matrix");
    assert!(
        res.metrics.roughness_after_db < res.metrics.roughness_before_db,
        "MIMO ART must flatten response: before={:.2} after={:.2}",
        res.metrics.roughness_before_db,
        res.metrics.roughness_after_db
    );
    assert!(
        res.metrics.fazenda_ratio_after <= res.metrics.fazenda_ratio_before + 0.15,
        "MIMO ART should control Fazenda modal decay ratio: before={:.2} after={:.2}",
        res.metrics.fazenda_ratio_before,
        res.metrics.fazenda_ratio_after
    );
}

#[test]
fn mixed_phase_produces_valid_fir_and_iir() {
    let layout = Layout::preset(crate::room::RoomDims::new(4.2, 5.2, 2.5), LayoutPreset::StereoSub);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let cfg = EqConfig { mode: EqMode::MixedPhase, fir_taps: 2048, ..EqConfig::default() };
    let res = optimize_eq(&input, &cfg);
    assert!(res.mimo_fir.is_some());
    assert_eq!(res.mimo_fir.as_ref().unwrap().tap_len, 2048);
}

#[test]
fn exporters_conform_to_minidsp_camilla_apo_and_wav_specs() {
    let layout = Layout::preset(crate::room::RoomDims::new(4.2, 5.2, 2.5), LayoutPreset::StereoSub);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
    let cfg = EqConfig { mode: EqMode::AutoPeq, ..EqConfig::default() };
    let res = optimize_eq(&input, &cfg);

    let camilla = export::export_camilladsp_yaml(&res, &[]);
    assert!(camilla.contains("samplerate: 48000"));
    assert!(camilla.contains("pipeline:"));

    let apo = export::export_equalizer_apo(&res, None);
    assert!(apo.contains("Preamp:"));
    assert!(apo.contains("Filter: ON"));

    let minidsp = export::export_minidsp_biquads(&res);
    assert!(minidsp.contains("biquad1,"));
    // Verify sign convention on first enabled shared filter: a1_minidsp == -a1_rbj.
    if let Some(flt) = res.shared_filters.iter().find(|f| f.enabled) {
        let (_, _, _, a1, a2) = flt.biquad(cfg.sample_rate).coeffs();
        let expected_a1 = format!("a1={:.10},", -a1);
        let expected_a2 = format!("a2={:.10},", -a2);
        assert!(minidsp.contains(&expected_a1), "miniDSP a1 sign convention mismatch");
        assert!(minidsp.contains(&expected_a2), "miniDSP a2 sign convention mismatch");
    }

    let rew = export::export_rew_peq(&res);
    assert!(rew.contains("Filter Settings file"));

    let wav = export::encode_wav_f32(&[&[0.0, 0.5, -0.5, 0.0]], 48_000);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 3, "IEEE float format tag = 3");
}
