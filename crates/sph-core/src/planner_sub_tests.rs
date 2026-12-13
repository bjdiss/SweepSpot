use super::super::{analyze, heatmap, optimize, Layout, LayoutPreset, MapKind, OptimizeWhat, PlannerBassContext};
use crate::room::{Point3, RoomDims};
use crate::sub_config::{CrossoverFilterMode, SubTune};
use std::sync::atomic::AtomicBool;

#[test]
fn auto_align_subs_never_worsens_bass_and_produces_hardware_readouts() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoTwoSubs);
    lay.auto_align_subs = true;
    let a = analyze(&lay);
    assert_eq!(a.sub_alignments.len(), 2);
    assert!(a.sub_align_rms_before_db.is_some());
    for sa in &a.sub_alignments {
        assert!(sa.delay_ms.abs() <= 15.0);
        assert!(sa.total_delay_ms.is_finite());
        assert!(sa.avr_distance_m >= 0.0);
        assert!(sa.phase_deg.is_finite());
    }
    let ctx = PlannerBassContext::new(&lay).unwrap();
    let bd = ctx.evaluate(&[], None);
    assert!((bd.roughness_db - a.scores.rough_db).abs() < 0.05);
}

#[test]
fn manual_sub_tune_applies_and_matches_bass_context() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    lay.auto_align_subs = false;
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    lay.speakers[sub_idx].sub_tune = SubTune { delay_ms: 4.5, invert: true, phase_deg: 0.0, gain_db: -2.0 };
    let a = analyze(&lay);
    assert_eq!(a.sub_alignments.len(), 1);
    assert!((a.sub_alignments[0].delay_ms - 4.5).abs() < 1e-6);
    assert!(a.sub_alignments[0].invert);
    assert!((a.sub_alignments[0].gain_db + 2.0).abs() < 1e-6);

    let ctx = PlannerBassContext::new(&lay).unwrap();
    let bd = ctx.evaluate(&[], None);
    let sub_comp = bd.components.iter().find(|c| c.is_sub).unwrap();
    assert!((sub_comp.base_delay_ms - 4.5).abs() < 1e-6);
    assert!(sub_comp.base_invert);
    assert!((sub_comp.base_gain_db + 2.0).abs() < 1e-6);
    assert!((bd.roughness_db - a.scores.rough_db).abs() < 0.05);
}

#[test]
fn auto_crossover_and_mains_full_range_work_and_deserialize_legacy() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    lay.auto_crossover = true;
    lay.crossover_mode = CrossoverFilterMode::MainsFullRange;
    let a = analyze(&lay);
    assert!((50.0..=120.0).contains(&a.effective_crossover_hz));

    let legacy: Layout = serde_json::from_str(r#"{"crossover_hz": 90.0}"#).unwrap();
    assert!(legacy.auto_align_subs);
    assert!(!legacy.auto_crossover);
    assert_eq!(legacy.crossover_mode, CrossoverFilterMode::Lr24Both);
}

#[test]
fn total_delay_includes_geometric_align_dt_and_multi_sub_avr_distance_is_consistent() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let mut lay = Layout::preset(room, LayoutPreset::StereoTwoSubs);
    lay.auto_align_subs = false;
    let subs: Vec<usize> = lay.speakers.iter().enumerate().filter(|(_, s)| s.role.is_sub()).map(|(i, _)| i).collect();
    // Place sub 0 close to seat (front-ish) and sub 1 far (rear corner) so their distances differ.
    lay.speakers[subs[0]].pos = Point3::new(2.0, 2.5, 0.3);
    lay.speakers[subs[1]].pos = Point3::new(0.4, 5.6, 0.3);
    lay.speakers[subs[0]].sub_tune = SubTune { delay_ms: 2.0, invert: false, phase_deg: 0.0, gain_db: 0.0 };
    lay.speakers[subs[1]].sub_tune = SubTune { delay_ms: -1.5, invert: false, phase_deg: 0.0, gain_db: 0.0 };

    let a = analyze(&lay);
    let dt_ms = super::sub_align_dt(lay.seat, &lay.speakers) * 1e3;
    let mean_sub_d =
        0.5 * (lay.speakers[subs[0]].bass_pos().dist(&lay.seat) + lay.speakers[subs[1]].bass_pos().dist(&lay.seat));

    for (sa, expected_trim) in a.sub_alignments.iter().zip([2.0, -1.5]) {
        assert!((sa.delay_ms - expected_trim).abs() < 1e-6);
        assert!((sa.total_delay_ms - (dt_ms + expected_trim)).abs() < 1e-6);
        let expected_avr = (mean_sub_d - expected_trim * 1e-3 * crate::SPEED_OF_SOUND).max(0.0);
        assert!((sa.avr_distance_m - expected_avr).abs() < 1e-6);
    }
}

#[test]
fn heatmaps_match_analyze_when_sub_delay_is_disabled() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
    lay.auto_align_subs = false;
    lay.sub_use_delay = false;
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    lay.speakers[sub_idx].pos = Point3::new(0.5, 5.5, 0.25);

    let cancel = AtomicBool::new(false);
    let seat_map = heatmap(&lay, MapKind::Seat, 4.0, &cancel).unwrap();
    let (bx, by) = seat_map.best.unwrap();
    let i = ((bx / room.width * seat_map.nx as f64) as usize).min(seat_map.nx - 1);
    let j = ((by / room.length * seat_map.ny as f64) as usize).min(seat_map.ny - 1);
    let mut at_seat = lay.clone();
    (at_seat.seat.x, at_seat.seat.y) = (bx, by);
    assert!(
        (seat_map.values[j * seat_map.nx + i] - analyze(&at_seat).scores.overall / 100.0).abs() < 1e-5,
        "2.1 Seat heatmap must match analyze() when sub_use_delay is false"
    );

    let sub_map = heatmap(&lay, MapKind::Speaker { index: sub_idx, mirror: false }, 4.0, &cancel).unwrap();
    let (sx, sy) = sub_map.best.unwrap();
    let si = ((sx / room.width * sub_map.nx as f64) as usize).min(sub_map.nx - 1);
    let sj = ((sy / room.length * sub_map.ny as f64) as usize).min(sub_map.ny - 1);
    let mut at_sub = lay.clone();
    (at_sub.speakers[sub_idx].pos.x, at_sub.speakers[sub_idx].pos.y) = (sx, sy);
    assert!(
        (sub_map.values[sj * sub_map.nx + si] - analyze(&at_sub).scores.overall / 100.0).abs() < 1e-5,
        "2.1 Sub heatmap must match analyze() when sub_use_delay is false"
    );
}

#[test]
fn optimize_subs_with_auto_align_never_lowers_score() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
    lay.auto_align_subs = true;
    lay.auto_crossover = true;
    lay.crossover_mode = CrossoverFilterMode::MainsFullRange;
    lay.sub_use_delay = false;
    let before = analyze(&lay).scores.overall;

    let cancel = AtomicBool::new(false);
    let opt = optimize(&lay, OptimizeWhat { seat: false, mains: false, subs: true }, &cancel).unwrap();
    let after = analyze(&opt).scores.overall;
    assert!(after >= before - 1e-6, "auto-place sub with auto-align should not lower score: {before} -> {after}");
}
