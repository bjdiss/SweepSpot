//! Tests for strict Limited-Point PEQ mode (`EqConfig::peq_point_limit`).

use super::*;
use crate::filters::Biquad;
use crate::planner::{Layout, LayoutPreset};
use crate::preference::TargetCurve;
use crate::room::RoomDims;
use crate::sum::Xover;

fn impulse(len: usize, pk: usize) -> Vec<f64> {
    let mut ir = vec![0.0; len];
    ir[pk] = 1.0;
    ir
}

fn synthetic_input(fs: f64, seat_irs: Vec<Vec<f64>>, seat_peaks: Vec<f64>) -> EqInput {
    let n_seats = seat_irs.len();
    EqInput {
        fs,
        source_name: "Synthetic".into(),
        is_measured: true,
        room_schroeder_hz: Some(240.0),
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
fn limited_peq_strictly_enforces_exact_point_cap_and_skips_hpf_slot_waste() {
    let layout = Layout::preset(RoomDims::new(4.3, 5.7, 2.5), LayoutPreset::Stereo);
    let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");

    for limit in [1usize, 2, 3, 4, 6] {
        let cfg = EqConfig {
            mode: EqMode::AutoPeq,
            scope: EqScope::BassAndTilt,
            subsonic_hpf_hz: 20.0,
            max_filters: 12,
            peq_point_limit: Some(limit),
            ..EqConfig::default()
        };
        let res = optimize_eq(&input, &cfg);
        assert!(
            res.shared_filters.len() <= limit,
            "limit={limit} exceeded with {} filters: {:?}",
            res.shared_filters.len(),
            res.shared_filters
        );
        assert!(
            res.shared_filters.iter().all(|f| f.kind != FilterKind::HighPass),
            "limit mode should not spend scarce point slots on an automatic HPF: {:?}",
            res.shared_filters
        );
        assert!(
            res.metrics.roughness_after_db < res.metrics.roughness_before_db,
            "limit={limit} must improve roughness: before={:.2} after={:.2}",
            res.metrics.roughness_before_db,
            res.metrics.roughness_after_db
        );
    }
}

#[test]
fn limited_peq_four_points_makes_the_best_of_multi_mode_room() {
    let fs = 48_000.0;
    let pk = 2_000usize;
    let mut ir = impulse(24_000, pk);
    // 5 prominent modal peaks: a 4-point limit must use all 4 slots effectively to tame them.
    Biquad::peaking(fs, 38.0, 4.5, 9.0).process(&mut ir);
    Biquad::peaking(fs, 62.0, 5.0, 8.5).process(&mut ir);
    Biquad::peaking(fs, 92.0, 4.0, 7.5).process(&mut ir);
    Biquad::peaking(fs, 138.0, 3.5, 6.5).process(&mut ir);
    Biquad::peaking(fs, 185.0, 3.0, 4.5).process(&mut ir);

    let input = synthetic_input(fs, vec![ir], vec![pk as f64]);
    let flat_target = TargetCurve { bass_shelf_db: 0.0, tilt_db_per_oct: 0.0, ..TargetCurve::harman(0.0) };

    let cfg_limited = EqConfig {
        mode: EqMode::AutoPeq,
        scope: EqScope::BassOnly,
        aggression: EqAggression::Balanced,
        target: flat_target,
        subsonic_hpf_hz: 20.0,
        max_filters: 10,
        peq_point_limit: Some(4),
        ..EqConfig::default()
    };
    let res_limited = optimize_eq(&input, &cfg_limited);
    assert_eq!(res_limited.shared_filters.len(), 4, "should utilize all 4 available points");
    assert!(
        res_limited.metrics.roughness_after_db < res_limited.metrics.roughness_before_db * 0.55,
        "4-point best-fit should substantially flatten 5 modes: before={:.2} after={:.2}",
        res_limited.metrics.roughness_before_db,
        res_limited.metrics.roughness_after_db
    );

    // Compare against legacy max_filters=4 (where HPF consumes 1 slot and greedy stops earlier).
    let cfg_legacy = EqConfig { max_filters: 4, peq_point_limit: None, ..cfg_limited };
    let res_legacy = optimize_eq(&input, &cfg_legacy);
    assert!(
        res_limited.metrics.roughness_after_db <= res_legacy.metrics.roughness_after_db + 0.1,
        "4-point limit mode ({:.2} dB) should beat or match legacy max_filters=4 ({:.2} dB)",
        res_limited.metrics.roughness_after_db,
        res_legacy.metrics.roughness_after_db
    );
}

#[test]
fn limited_peq_respects_cut_only_schroeder_and_capz_safety_guards() {
    let fs = 48_000.0;
    let pk = 2_000usize;

    let mut seat0 = impulse(24_000, pk);
    Biquad::peaking(fs, 52.0, 5.0, 8.5).process(&mut seat0);
    Biquad::peaking(fs, 88.0, 6.0, -14.0).process(&mut seat0);

    let mut seat1 = impulse(24_000, pk);
    Biquad::peaking(fs, 52.0, 5.0, 8.5).process(&mut seat1);

    let mut seat2 = impulse(24_000, pk);
    Biquad::peaking(fs, 52.0, 5.0, 8.5).process(&mut seat2);

    let mut input = synthetic_input(fs, vec![seat0, seat1, seat2], vec![pk as f64; 3]);
    input.seat_weights = vec![0.7, 0.15, 0.15];
    let flat_target = TargetCurve { bass_shelf_db: 0.0, tilt_db_per_oct: 0.0, ..TargetCurve::harman(0.0) };

    // CAPZ guard with Full aggression must still avoid boosting the seat-dependent 88 Hz null.
    let cfg_capz = EqConfig {
        mode: EqMode::AutoPeq,
        scope: EqScope::BassOnly,
        aggression: EqAggression::Full,
        spatial_mode: SpatialPoolMode::CapzSpatialGuard,
        target: flat_target,
        peq_point_limit: Some(4),
        ..EqConfig::default()
    };
    let res_capz = optimize_eq(&input, &cfg_capz);
    assert!(res_capz.shared_filters.len() <= 4);
    let bad_boost = res_capz
        .shared_filters
        .iter()
        .any(|f| f.kind == FilterKind::Peaking && (f.freq_hz - 88.0).abs() < 12.0 && f.gain_db > 1.5);
    assert!(!bad_boost, "CAPZ guard must prevent boosting seat-dependent null: {:?}", res_capz.shared_filters);

    // CutOnly must never produce any positive gain, and BassOnly stays below Schroeder.
    let cfg_cut = EqConfig { aggression: EqAggression::CutOnly, ..cfg_capz };
    let res_cut = optimize_eq(&input, &cfg_cut);
    assert!(res_cut.shared_filters.len() <= 4);
    for flt in &res_cut.shared_filters {
        if flt.kind.uses_gain() {
            assert!(flt.gain_db <= 0.0, "CutOnly placed boost in limit mode: {flt:?}");
        }
        if flt.kind == FilterKind::Peaking {
            assert!(
                flt.freq_hz <= res_cut.config.schroeder_hz + 1.0,
                "BassOnly placed PEQ above Schroeder in limit mode: {flt:?}"
            );
        }
    }
}

#[test]
fn limited_peq_applies_to_mso_shared_bus_and_mixed_phase() {
    let mut layout = Layout::preset(RoomDims::new(4.5, 5.8, 2.6), LayoutPreset::StereoTwoSubs);
    layout.area = 1;
    let input = input_from_planner_layout(&layout, 48_000.0).expect("dual-sub planner input");

    let cfg_mso = EqConfig { mode: EqMode::MultiSubMso, peq_point_limit: Some(4), ..EqConfig::default() };
    let res_mso = optimize_eq(&input, &cfg_mso);
    assert!(res_mso.shared_filters.len() <= 4, "MSO shared filters exceeded limit=4: {:?}", res_mso.shared_filters);

    let cfg_mix =
        EqConfig { mode: EqMode::MixedPhase, fir_taps: 2048, peq_point_limit: Some(4), ..EqConfig::default() };
    let res_mix = optimize_eq(&input, &cfg_mix);
    assert!(res_mix.shared_filters.len() <= 4, "MixedPhase IIR filters exceeded limit=4: {:?}", res_mix.shared_filters);
    assert!(res_mix.mimo_fir.is_some());
}

#[test]
fn eq_config_serde_defaults_peq_point_limit_to_none() {
    let cfg = EqConfig::default();
    let mut val = serde_json::to_value(&cfg).expect("serialize");
    val.as_object_mut().expect("object").remove("peq_point_limit");
    let decoded: EqConfig = serde_json::from_value(val).expect("deserialize legacy config");
    assert_eq!(decoded.peq_point_limit, None);
}
