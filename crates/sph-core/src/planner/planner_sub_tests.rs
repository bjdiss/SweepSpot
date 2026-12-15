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
    let dt_ms = super::sub_align_dt(room, lay.seat, &lay.speakers) * 1e3;
    let mean_sub_d =
        0.5 * (lay.speaker_bass_pos(subs[0]).dist(&lay.seat) + lay.speaker_bass_pos(subs[1]).dist(&lay.seat));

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

#[test]
fn sub_rotation_and_wall_proximity_affect_sound_delay_heatmaps_and_tips() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
    lay.auto_align_subs = false;
    lay.sub_use_delay = true;
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    // Depth is 0.40 m (half = 0.20 m): at y = 0.215 m, facing Front leaves only 1.5 cm clearance.
    lay.speakers[sub_idx].cabinet_m = 0.40;
    lay.speakers[sub_idx].pos = Point3::new(0.90, 0.215, 0.25);

    let mut choked = lay.clone();
    choked.speakers[sub_idx].sub_facing = Some(crate::planner::Wall::Front);
    let mut open = lay.clone();
    open.speakers[sub_idx].sub_facing = Some(crate::planner::Wall::Back);

    let (fw_c, gap_c) = choked.sub_driver_wall_gap(sub_idx).unwrap();
    let (fw_o, gap_o) = open.sub_driver_wall_gap(sub_idx).unwrap();
    assert_eq!(fw_c, crate::planner::Wall::Front);
    assert_eq!(fw_o, crate::planner::Wall::Back);
    assert!(gap_c < 0.02, "expected tight clearance, got {gap_c}");
    assert!(gap_o > 5.0, "expected open clearance, got {gap_o}");

    let a_choked = analyze(&choked);
    let a_open = analyze(&open);
    let max_curve_diff = a_choked
        .curve
        .iter()
        .zip(&a_open.curve)
        .filter(|(a, _)| a.0 <= 120.0)
        .map(|(a, b)| (a.1 - b.1).abs())
        .fold(0.0_f64, f64::max);
    assert!(
        max_curve_diff > 2.0,
        "rotating a wall-adjacent sub driver must materially change normalized bass response (diff={max_curve_diff:.2} dB)"
    );
    // Relative to the main speakers, the choked sub component itself drops sharply in level.
    let sub_vs_main = |a: &crate::planner::Analysis| -> f64 {
        let m_db = a.bass_components[0].curve.iter().find(|(f, _)| *f >= 80.0).unwrap().1;
        let s_db = a.bass_components[sub_idx].curve.iter().find(|(f, _)| *f >= 80.0).unwrap().1;
        s_db - m_db
    };
    let sub_drop_db = sub_vs_main(&a_open) - sub_vs_main(&a_choked);
    assert!(sub_drop_db > 4.0, "wall-choked sub must lose >4 dB at 80 Hz vs open facing (drop={sub_drop_db:.2} dB)");
    assert!(
        (a_choked.sub_alignments[0].total_delay_ms - a_open.sub_alignments[0].total_delay_ms).abs() > 0.5,
        "subwoofer driver rotation must shift acoustic time-of-flight delay"
    );
    assert!(
        a_choked.tips.iter().any(|t| t.text.contains("driver faces") && t.detail.to_lowercase().contains("rotate")),
        "wall-choked subwoofer should emit a clearance warning tip: {:?}",
        a_choked.tips
    );
    assert!(
        !a_open.tips.iter().any(|t| t.text.contains("driver faces")),
        "open-facing subwoofer must not emit a clearance warning tip"
    );

    // Seat and Speaker heatmaps must match analyze() to < 1e-5 for BOTH choked and open orientations.
    let cancel = AtomicBool::new(false);
    for (tag, cfg) in [("choked", &choked), ("open", &open)] {
        let sm = heatmap(cfg, MapKind::Seat, 4.0, &cancel).unwrap();
        let (bx, by) = sm.best.unwrap();
        let i = ((bx / room.width * sm.nx as f64) as usize).min(sm.nx - 1);
        let j = ((by / room.length * sm.ny as f64) as usize).min(sm.ny - 1);
        let mut at = cfg.clone();
        (at.seat.x, at.seat.y) = (bx, by);
        assert!(
            (sm.values[j * sm.nx + i] - analyze(&at).scores.overall / 100.0).abs() < 1e-5,
            "{tag} Seat heatmap diverged from analyze()"
        );

        let sub_hm = heatmap(cfg, MapKind::Speaker { index: sub_idx, mirror: false }, 4.0, &cancel).unwrap();
        let (sx, sy) = sub_hm.best.unwrap();
        let si = ((sx / room.width * sub_hm.nx as f64) as usize).min(sub_hm.nx - 1);
        let sj = ((sy / room.length * sub_hm.ny as f64) as usize).min(sub_hm.ny - 1);
        let mut at_s = cfg.clone();
        (at_s.speakers[sub_idx].pos.x, at_s.speakers[sub_idx].pos.y) = (sx, sy);
        assert!(
            (sub_hm.values[sj * sub_hm.nx + si] - analyze(&at_s).scores.overall / 100.0).abs() < 1e-5,
            "{tag} Sub heatmap diverged from analyze()"
        );
    }

    // Standing-wave 2D frequency map must also change when the subwoofer rotates near a wall.
    let f_choked = heatmap(&choked, MapKind::Frequency { hz: 60.0 }, 4.0, &cancel).unwrap();
    let f_open = heatmap(&open, MapKind::Frequency { hz: 60.0 }, 4.0, &cancel).unwrap();
    let wave_diff = f_choked
        .values
        .iter()
        .zip(&f_open.values)
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f64, f64::max);
    assert!(wave_diff > 0.01, "standing-wave map must respond to sub driver rotation (diff={wave_diff})");
}

#[test]
fn asymmetric_seat_weights_mirrored_best_full_range_sbir_and_disabled_sub_edge_cases() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let cancel = AtomicBool::new(false);

    // 1. Asymmetric seat weights on a Front-facing layout: 8-direction speaker heatmap must match analyze().
    let mut asym = Layout::preset(room, LayoutPreset::Stereo);
    asym.area = 1;
    asym.seat_weights = [0.65, 0.25, 0.10, 0.0, 0.0];
    let hm_l = heatmap(&asym, MapKind::Speaker { index: 0, mirror: true }, 4.0, &cancel).unwrap();
    let (bx, by) = hm_l.best.unwrap();
    let i = ((bx / room.width * hm_l.nx as f64) as usize).min(hm_l.nx - 1);
    let j = ((by / room.length * hm_l.ny as f64) as usize).min(hm_l.ny - 1);
    let mut at = asym.clone();
    at.speakers[0].pos.x = bx;
    at.speakers[0].pos.y = by;
    let mir = at.mirror_point(at.speakers[0].pos);
    at.speakers[1].pos.x = mir.x;
    at.speakers[1].pos.y = mir.y;
    assert!(
        (hm_l.values[j * hm_l.nx + i] - analyze(&at).scores.overall / 100.0).abs() < 1e-5,
        "asymmetric seat-weight speaker heatmap diverged from analyze()"
    );

    // 2. Mirrored Left/Right speaker best spot must stay on that speaker's own side when facing Back wall.
    let back = Layout::preset(room, LayoutPreset::Stereo).arrange(crate::planner::Anchor::BackWall);
    let left_idx = back.speakers.iter().position(|s| s.role == crate::channels::Role::Left).unwrap();
    let right_idx = back.speakers.iter().position(|s| s.role == crate::channels::Role::Right).unwrap();
    let hm_left = heatmap(&back, MapKind::Speaker { index: left_idx, mirror: true }, 4.0, &cancel).unwrap();
    let hm_right = heatmap(&back, MapKind::Speaker { index: right_idx, mirror: true }, 4.0, &cancel).unwrap();
    let bl = hm_left.best.unwrap();
    let br = hm_right.best.unwrap();
    // Facing BackWall (+Y), listener's Left is +X (> seat.x) and Right is -X (< seat.x).
    assert!(bl.0 >= back.seat.x - 0.05, "Left best {bl:?} jumped to Right side of seat {}", back.seat.x);
    assert!(br.0 <= back.seat.x + 0.05, "Right best {br:?} jumped to Left side of seat {}", back.seat.x);

    // 3. MainsFullRange mode: speaker heatmap SBIR must match analyze().
    let mut fr = Layout::preset(room, LayoutPreset::StereoSub);
    fr.auto_align_subs = false;
    fr.crossover_mode = CrossoverFilterMode::MainsFullRange;
    let hm_fr = heatmap(&fr, MapKind::Speaker { index: 0, mirror: true }, 4.0, &cancel).unwrap();
    let (fx, fy) = hm_fr.best.unwrap();
    let fi = ((fx / room.width * hm_fr.nx as f64) as usize).min(hm_fr.nx - 1);
    let fj = ((fy / room.length * hm_fr.ny as f64) as usize).min(hm_fr.ny - 1);
    let mut at_fr = fr.clone();
    at_fr.speakers[0].pos.x = fx;
    at_fr.speakers[0].pos.y = fy;
    let mir_fr = at_fr.mirror_point(at_fr.speakers[0].pos);
    at_fr.speakers[1].pos.x = mir_fr.x;
    at_fr.speakers[1].pos.y = mir_fr.y;
    assert!(
        (hm_fr.values[fj * hm_fr.nx + fi] - analyze(&at_fr).scores.overall / 100.0).abs() < 1e-5,
        "MainsFullRange speaker heatmap diverged from analyze()"
    );

    // 4. Layout with only a disabled subwoofer must score 0.0 in analyze() and all heatmaps.
    let mut dis = Layout::preset(room, LayoutPreset::StereoSub);
    dis.speakers.retain(|s| s.role.is_sub());
    dis.speakers[0].disabled = true;
    assert_eq!(analyze(&dis).scores.overall, 0.0);
    let dis_seat = heatmap(&dis, MapKind::Seat, 3.0, &cancel).unwrap();
    assert!(dis_seat.values.iter().filter(|v| v.is_finite()).all(|&v| v == 0.0));
    let dis_sp = heatmap(&dis, MapKind::Speaker { index: 0, mirror: false }, 3.0, &cancel).unwrap();
    assert!(dis_sp.values.iter().filter(|v| v.is_finite()).all(|&v| v == 0.0));

    // 5. Inverted gable ceiling_height_at must match normalized() and bay ULP boundary stays consistent.
    let inv_gable = RoomDims::new(4.5, 5.5, 3.2)
        .with_ceiling(crate::room::Ceiling::Gable { peak_height: 2.2, ridge: crate::room::RidgeAxis::FrontToBack });
    let norm_gable = inv_gable.normalized();
    for x in [0.1, 1.1, 2.25, 3.4, 4.4] {
        assert!(
            (inv_gable.ceiling_height_at(x, 2.5) - norm_gable.ceiling_height_at(x, 2.5)).abs() < 1e-9,
            "inverted gable mismatch at x={x}"
        );
    }
    let box_bay = RoomDims::new(4.5, 5.5, 2.6)
        .with_ceiling(crate::room::Ceiling::Slanted { high_wall: crate::room::SlopeWall::Back, high_height: 3.4 })
        .with_bay(Some(crate::room::Bay {
            wall: crate::room::SlopeWall::Front,
            opening: 2.0,
            front: 2.0,
            depth: 1.0,
            offset: 0.0,
            head_gap: 0.25,
            glass: crate::planner::WindowSpec::default(),
        }));
    let [mx0, my0, mx1, _] = box_bay.main_box();
    let bay_x0 = 0.5 * (mx0 + mx1) - 1.0;
    // Right on the box-bay side wall within floating-point ULP noise.
    assert!(box_bay.contains_xy(bay_x0 - 1e-12, my0 - 0.5));
}
