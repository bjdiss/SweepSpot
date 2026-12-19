use super::*;
use crate::session::{parse, Provenance, SessionFile};
use sph_core::analysis::{analyze, AnalysisSettings};
use sph_core::plan::{MeasurementPlan, PlanSettings};
use sph_core::room::Point3;
use sph_core::sim::{simulate_recording, SimRoom};
use sph_core::sub_config::SubTune;

fn opts() -> Options {
    Options { report: ReportOptions::default(), assess: AssessOptions::default() }
}

fn take(room: &SimRoom, roles: &[Role], kind: TakeKind, ref_d: Option<f64>, moved: Option<Vec<usize>>) -> TakeData {
    let chans: Vec<usize> = (0..roles.len()).collect();
    let plan = MeasurementPlan::new(48_000, &chans, &PlanSettings::default()).unwrap();
    let rec = simulate_recording(&plan.program(), room);
    let measurement = analyze(&rec, room.input_rate, &plan, &AnalysisSettings::default()).unwrap();
    TakeData {
        measurement,
        kind,
        point: 0,
        channel_count: roles.len(),
        roles: roles.to_vec(),
        moved,
        ref_distance_m: ref_d,
        geometry: Some(room.geometry()),
        stereo_sub: StereoSubKind::None,
        stereo_sub_crossover_hz: None,
        provenance: Provenance { input_name: "sim".into(), ..Default::default() },
    }
}

fn approach(room: &mut SimRoom, ch: usize, by: f64) {
    let (m, p) = (room.mic, room.speakers[ch].pos);
    let l = p.dist(&m);
    let d = (l - by) / l;
    room.speakers[ch].pos = Point3::new(m.x + (p.x - m.x) * d, m.y + (p.y - m.y) * d, m.z + (p.z - m.z) * d);
}

#[test]
fn session_flow_links_ranks_and_round_trips() {
    let roles = [Role::Left, Role::Right, Role::Sub];
    let o = opts();
    let mut room = SimRoom::with_roles(&roles, 77);
    let d0 = room.speakers[0].pos.dist(&room.mic);

    let mut p1 =
        Position::new("Position 1".into(), Take::new(take(&room, &roles, TakeKind::New, Some(d0), None), None, &o));
    room.seed += 1;
    let mut rep = Take::new(take(&room, &roles, TakeKind::Repeat, Some(d0), None), None, &o);
    link_take(&mut rep, Some(&p1.takes[0]), None, &o);
    let rl = rep.link.as_ref().unwrap();
    assert!(!rl.mic_moved_suspected && rl.changes.iter().all(|c| c.unchanged), "{rl:?}");
    p1.takes.push(rep);

    approach(&mut room, 1, 0.15);
    room.seed += 1;
    let mut t2 = Take::new(take(&room, &roles, TakeKind::New, None, Some(vec![1])), None, &o);
    link_take(&mut t2, Some(&p1.takes[0]), None, &o);
    let l = t2.link.as_ref().unwrap();
    assert!(!l.mic_moved_suspected, "{l:?}");
    assert_eq!(l.anchor, Some(0));
    assert!((l.displacement_m[&1] + 0.15).abs() < 0.005, "{:?}", l.displacement_m);
    for ch in 0..2 {
        let truth = room.speakers[ch].pos.dist(&room.mic);
        assert!((t2.distances[&ch] - truth).abs() < 0.01, "ch {ch}: {} vs {truth}", t2.distances[&ch]);
    }
    let mut positions = vec![p1, Position::new("Position 2".into(), t2)];
    let ranking = evaluate(&mut positions, None, &o, 1);
    let r = ranking.ranked.as_ref().unwrap();
    assert!(ranking.sigma_take > 0.0 && ranking.sigma_take < 10.0, "{}", ranking.sigma_take);
    assert!(ranking.evidence >= 1.0);
    assert!((r.p_best.iter().sum::<f64>() - 1.0).abs() < 1e-9);
    assert!(positions[0].eval.as_ref().unwrap().sigma < positions[1].eval.as_ref().unwrap().sigma);
    let sys = positions[0].eval.as_ref().unwrap().assessment.system.as_ref().unwrap();
    assert!(sys.label.contains("Sub"), "{}", sys.label);
    assert!(sys.alignment.is_some());
    let xrec = positions[0].eval.as_ref().unwrap().crossover.as_ref().unwrap();
    assert_eq!(xrec.candidates.len(), DEFAULT_CANDIDATES_HZ.len());
    assert!(DEFAULT_CANDIDATES_HZ.contains(&xrec.recommended_hz));
    assert!(!xrec.summary.is_empty());

    // Per-position manual sub settings round-trip through SessionFile.
    positions[0].sub_align_manual = true;
    positions[0].manual_subs.insert(2, SubTune { delay_ms: 3.25, invert: true, phase_deg: 0.0, gain_db: -1.5 });
    positions[0].force_reassess();
    evaluate(&mut positions, None, &o, 1);

    let file = SessionFile::new(positions.iter().map(|p| p.to_data()).collect(), 3, None, None);
    let json = serde_json::to_vec(&file).unwrap();
    let back = parse(&json).unwrap();
    let mut reopened: Vec<Position> =
        back.positions.into_iter().filter_map(|d| Position::from_data(d, None, &o)).collect();
    assert!(reopened[0].sub_align_manual);
    assert_eq!(reopened[0].manual_subs[&2].delay_ms, 3.25);
    assert!(!reopened[1].sub_align_manual);
    for p in &mut reopened {
        for k in 1..p.takes.len() {
            let (a, b) = p.takes.split_at_mut(k);
            link_take(&mut b[0], Some(&a[0]), None, &o);
        }
    }
    let (a, b) = reopened.split_at_mut(1);
    link_take(&mut b[0].takes[0], Some(&a[0].takes[0]), None, &o);
    let again = evaluate(&mut reopened, None, &o, 1);
    for (x, y) in positions.iter().zip(&reopened) {
        let (sx, sy) = (x.score().unwrap(), y.score().unwrap());
        assert!((sx - sy).abs() < 1e-6, "{sx} vs {sy}");
    }
    assert!((again.sigma_take - ranking.sigma_take).abs() < 1e-6, "{} vs {}", again.sigma_take, ranking.sigma_take);
}

#[test]
fn stereo_21_separated_and_combined_round_trip_in_model() {
    use sph_core::stereo_sub::extract_stereo_sub;

    let o = opts();
    let mut room = SimRoom::stereo_shared_sub(88);
    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();

    let mut pass1_room = room.clone();
    pass1_room.shared_sub.as_mut().unwrap().muted = true;
    pass1_room.seed += 1;
    let m_mains = analyze(
        &simulate_recording(&plan.program(), &pass1_room),
        pass1_room.input_rate,
        &plan,
        &AnalysisSettings::default(),
    )
    .unwrap();
    let m_full1 =
        analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
            .unwrap();
    let sep1 = extract_stereo_sub(&m_mains, &m_full1, 0, 1, 2).expect("sep1");

    room.shared_sub.as_mut().unwrap().speaker.pos = Point3::new(3.8, 5.1, 0.3);
    room.seed += 2;
    let m_full2 =
        analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
            .unwrap();
    let sep2 = extract_stereo_sub(&m_mains, &m_full2, 0, 1, 2).expect("sep2");

    let make_sep = |sep: sph_core::stereo_sub::SeparateSubResult, moved: Option<Vec<usize>>| TakeData {
        measurement: sep.measurement,
        kind: TakeKind::New,
        point: 0,
        channel_count: 3,
        roles: vec![Role::Left, Role::Right, Role::Sub],
        moved,
        ref_distance_m: Some(2.5),
        geometry: Some(room.geometry()),
        stereo_sub: StereoSubKind::Separated,
        stereo_sub_crossover_hz: Some(sep.estimated_crossover_hz),
        provenance: Provenance { input_name: "sim".into(), ..Default::default() },
    };

    let p1 = Position::new("Position 1".into(), Take::new(make_sep(sep1, None), None, &o));
    let mut t2 = Take::new(make_sep(sep2, Some(vec![2])), None, &o);
    link_take(&mut t2, Some(&p1.takes[0]), None, &o);
    assert!(!t2.link.as_ref().unwrap().mic_moved_suspected);
    assert!(t2.link.as_ref().unwrap().anchor.is_some());

    let mut positions = vec![p1, Position::new("Position 2".into(), t2)];
    evaluate(&mut positions, None, &o, 1);
    let e0 = positions[0].eval.as_ref().unwrap();
    assert!(e0.crossover.is_none(), "separated stereo 2.1 must not run virtual crossover rec");
    let sv = e0.assessment.system.as_ref().unwrap();
    assert_eq!(sv.channels, vec![0, 1, 2]);
    assert!(sv.alignment.is_some());

    let file = SessionFile::new(positions.iter().map(|p| p.to_data()).collect(), 3, None, None);
    let back = parse(&serde_json::to_vec(&file).unwrap()).unwrap();
    let mut reopened: Vec<Position> =
        back.positions.into_iter().filter_map(|d| Position::from_data(d, None, &o)).collect();
    evaluate(&mut reopened, None, &o, 1);
    assert_eq!(reopened[0].main().data.stereo_sub, StereoSubKind::Separated);
    assert!((reopened[0].score().unwrap() - positions[0].score().unwrap()).abs() < 1e-6);
}

#[test]
fn stashed_positions_are_excluded_from_ranking_and_round_trip() {
    let roles = [Role::Left, Role::Right];
    let o = opts();
    let mut room = SimRoom::with_roles(&roles, 91);
    let mut p1 =
        Position::new("Position 1".into(), Take::new(take(&room, &roles, TakeKind::New, None, None), None, &o));
    approach(&mut room, 1, 0.25);
    room.seed += 1;
    let p2 = Position::new("Position 2".into(), Take::new(take(&room, &roles, TakeKind::New, None, None), None, &o));
    approach(&mut room, 0, 0.25);
    room.seed += 1;
    let p3 = Position::new("Position 3".into(), Take::new(take(&room, &roles, TakeKind::New, None, None), None, &o));

    p1.hidden = true;
    let mut positions = vec![p1, p2, p3];
    let r = evaluate(&mut positions, None, &o, 1);
    let ranked = r.ranked.as_ref().unwrap();
    assert_ne!(ranked.leader, 0);
    assert!(!ranked.tied.contains(&0));
    assert_eq!(ranked.p_best[0], 0.0);
    assert!((ranked.p_best[1] + ranked.p_best[2] - 1.0).abs() < 1e-9);
    assert!(positions[0].score().is_some());

    let file = SessionFile::new(positions.iter().map(|p| p.to_data()).collect(), 4, None, None);
    let back = parse(&serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(back.positions[0].hidden);
    assert!(!back.positions[1].hidden);
    assert!(!back.positions[2].hidden);

    positions[0].hidden = false;
    let r2 = evaluate(&mut positions, None, &o, 2);
    let ranked2 = r2.ranked.as_ref().unwrap();
    assert!((ranked2.p_best.iter().sum::<f64>() - 1.0).abs() < 1e-9);
}

#[test]
fn include_image_toggle_removes_image_consistently() {
    let roles = [Role::Left, Role::Right];
    let mut o_with = opts();
    o_with.assess.include_image = true;
    let mut o_without = opts();
    o_without.assess.include_image = false;

    let mut room = SimRoom::with_roles(&roles, 42);
    approach(&mut room, 1, 0.20);
    let t = take(&room, &roles, TakeKind::New, None, Some(vec![1]));
    let mut p_with = vec![Position::new("P1".into(), Take::new(t.clone(), None, &o_with))];
    let mut p_without = vec![Position::new("P1".into(), Take::new(t, None, &o_without))];
    evaluate(&mut p_with, None, &o_with, 1);
    evaluate(&mut p_without, None, &o_without, 1);

    let img_with =
        p_with[0].eval.as_ref().unwrap().assessment.component(sph_core::assess::ComponentKind::Image).unwrap();
    let img_without =
        p_without[0].eval.as_ref().unwrap().assessment.component(sph_core::assess::ComponentKind::Image).unwrap();
    assert!(img_with.value.is_some());
    assert!(img_without.value.is_none());
    assert!(img_without.detail.contains("excluded"));
}

#[test]
fn auto_note_summarizes_initial_and_linked_moves_without_overwriting_manual_notes() {
    let roles = [Role::Left, Role::Right];
    let o = opts();
    let mut room = SimRoom::with_roles(&roles, 105);

    let p1 = Position::new("Position 1".into(), Take::new(take(&room, &roles, TakeKind::New, None, None), None, &o));
    assert_eq!(p1.card_note(), ("Initial placement".to_string(), true));

    approach(&mut room, 1, 0.16);
    room.seed += 1;
    let mut t2 = Take::new(take(&room, &roles, TakeKind::New, None, Some(vec![1])), None, &o);
    link_take(&mut t2, Some(&p1.takes[0]), None, &o);
    let mut p2 = Position::new("Position 2".into(), t2);
    let (auto_txt, is_auto) = p2.card_note();
    assert!(is_auto);
    assert!(auto_txt.contains("Right") && auto_txt.contains("closer"), "{auto_txt}");

    p2.note = "Custom note".into();
    assert_eq!(p2.card_note(), ("Custom note".to_string(), false));
}

#[test]
fn multi_point_position_keeps_full_area_assessment_when_ranked_on_seat() {
    let roles = [Role::Left, Role::Right];
    let o = opts();
    let mut room = SimRoom::with_roles(&roles, 109);

    let p1 = Position::new("Position 1".into(), Take::new(take(&room, &roles, TakeKind::New, None, None), None, &o));
    room.seed += 1;
    let mut p2 =
        Position::new("Position 2".into(), Take::new(take(&room, &roles, TakeKind::New, None, None), None, &o));
    room.mic.x -= 0.30;
    room.seed += 1;
    let mut pt1 = take(&room, &roles, TakeKind::Point, None, None);
    pt1.point = 1;
    p2.takes.push(Take::new(pt1, None, &o));

    let mut positions = vec![p1, p2];
    evaluate(&mut positions, None, &o, 1);
    let e1 = positions[0].eval.as_ref().unwrap();
    let e2 = positions[1].eval.as_ref().unwrap();
    assert!(!e1.extra_points && e1.full_assessment.is_none());
    assert!(e2.extra_points);
    let full = e2.full_assessment.as_ref().expect("full multi-point assessment preserved");
    assert_eq!(full.points, vec![0, 1]);
}

#[test]
fn changing_rating_freq_limits_re_evaluates_positions_and_opens_legacy_sessions() {
    use sph_core::freq_limits::RatingFreqLimits;

    let roles = [Role::Left, Role::Right];
    let room = SimRoom::with_roles(&roles, 131);
    let mut td = take(&room, &roles, TakeKind::New, None, None);
    // Simulate a legacy session file saved without `sweep_band_hz`.
    td.measurement.sweep_band_hz = None;
    let file = SessionFile::new(
        vec![PositionData { name: "Position 1".into(), takes: vec![td], ..Default::default() }],
        2,
        None,
        None,
    );
    let raw = serde_json::to_string(&file).unwrap().replace(r#","sweep_band_hz":null"#, "");
    let parsed = parse(raw.as_bytes()).expect("legacy session without sweep_band_hz must parse");
    assert_eq!(parsed.positions[0].takes[0].measurement.sweep_band_hz, None);

    let o_auto = opts();
    let mut positions: Vec<Position> =
        parsed.positions.into_iter().filter_map(|d| Position::from_data(d, None, &o_auto)).collect();
    evaluate(&mut positions, None, &o_auto, 1);
    let band_auto = positions[0].eval.as_ref().unwrap().assessment.system.as_ref().unwrap().band;
    assert!(band_auto.0 < 50.0, "expected auto band < 50 Hz, got {band_auto:?}");

    // Switching rating limits to 50 Hz+ updates both per-speaker reports and position assessment.
    let lim = RatingFreqLimits::new(Some(50.0), None);
    let o_50 = Options {
        report: ReportOptions { freq_limits: lim, ..o_auto.report.clone() },
        assess: AssessOptions { freq_limits: lim, ..o_auto.assess.clone() },
    };
    for p in &mut positions {
        for t in &mut p.takes {
            t.rebuild(None, &o_50);
        }
        p.invalidate_caches();
    }
    evaluate(&mut positions, None, &o_50, 2);
    let band_50 = positions[0].eval.as_ref().unwrap().assessment.system.as_ref().unwrap().band;
    assert_eq!(band_50.0, 50.0);
    assert_eq!(positions[0].report().speakers[0].bass_band, Some((50.0, 300.0)));
}
