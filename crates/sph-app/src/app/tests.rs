use super::*;
use crate::model::Take;
use crate::session::TakeKind;
use sph_audio::MeterReading;
use sph_core::analysis::{analyze, AnalysisSettings};
use sph_core::plan::{MeasurementPlan, PlanSettings};
use sph_core::room::{Point3, RoomDims};

fn reading(db: f64, peak_db: f64, frames: usize) -> MeterReading {
    let ms = 10f64.powf(db / 10.0);
    let peak = 10f64.powf(peak_db / 20.0) as f32;
    MeterReading { frames, mean_square: ms, weighted_mean_square: ms, peak, clipped: 0, sample_rate: 48_000.0 }
}

#[test]
fn meter_grace_prevents_breathing_on_empty_ticks() {
    let mut m = MeterUi::default();
    let steady = reading(-40.0, -37.0, 2048);
    let empty = MeterReading::default();

    m.update(steady, 0.033, false);
    assert!((m.level_db - (-40.0)).abs() < 1e-6);
    assert!((m.hold_db - (-37.0)).abs() < 1e-3);

    // Three empty 33 ms ticks (0.099 s < 0.12 s grace): no decay at all.
    for _ in 0..3 {
        m.update(empty, 0.033, false);
        assert!((m.level_db - (-40.0)).abs() < 1e-6);
        assert!((m.hold_db - (-37.0)).abs() < 1e-3);
        assert!(m.no_data_for < METER_INACTIVE_S);
    }

    // Next callback arrives: still steady, no_data_for resets.
    m.update(steady, 0.033, false);
    assert!((m.level_db - (-40.0)).abs() < 1e-6);
    assert_eq!(m.no_data_for, 0.0);
}

#[test]
fn meter_decays_after_grace_and_clamps_to_floor() {
    let mut m = MeterUi::default();
    m.update(reading(-30.0, -24.0, 1024), 0.033, false);

    // Advance 0.15 s of empty ticks (0.03 s past the 0.12 s grace threshold).
    for _ in 0..5 {
        m.update(MeterReading::default(), 0.03, false);
    }
    assert!((m.no_data_for - 0.15).abs() < 1e-9);
    assert!((m.level_db - (-30.0 - 24.0 * 0.03)).abs() < 1e-6);
    assert!((m.hold_db - (-24.0 - 20.0 * 0.03)).abs() < 1e-3);
    assert!(m.no_data_for < METER_INACTIVE_S);

    // Prolonged silence clamps cleanly at METER_FLOOR_DB and crosses inactive threshold.
    for _ in 0..300 {
        m.update(MeterReading::default(), 0.033, false);
    }
    assert_eq!(m.level_db, METER_FLOOR_DB);
    assert_eq!(m.hold_db, METER_FLOOR_DB);
    assert!(m.no_data_for >= METER_INACTIVE_S);
}

#[test]
fn meter_preserves_time_constants_with_interleaved_empty_ticks() {
    let mut continuous = MeterUi::default();
    let mut interleaved = MeterUi::default();

    // Start at -20 dB, then step down to -60 dB and compare 1 s later.
    let loud = reading(-20.0, -14.0, 1024);
    let quiet = reading(-60.0, -54.0, 1024);
    continuous.update(loud, 0.033, false);
    interleaved.update(loud, 0.033, false);

    for i in 0..30 {
        continuous.update(quiet, 0.033, false);
        if i % 2 == 0 {
            interleaved.update(MeterReading::default(), 0.033, false);
        } else {
            interleaved.update(quiet, 0.033, false);
        }
    }
    assert!((continuous.level_db - interleaved.level_db).abs() < 0.2);
    assert!((continuous.hold_age - interleaved.hold_age).abs() < 1e-9);
    assert!((ms_to_db(continuous.readout_ms) - ms_to_db(interleaved.readout_ms)).abs() < 0.5);
    assert!((ms_to_db(continuous.spl_ms) - ms_to_db(interleaved.spl_ms)).abs() < 0.5);
}

#[test]
fn meter_clip_and_noise_peak_preserved() {
    let mut m = MeterUi::default();
    let mut r = reading(-10.0, -0.05, 1024);
    r.clipped = 3;
    m.update(r, 0.033, true);
    assert!(m.clip);
    assert!(m.noise_peak > 0.99);
}

#[test]
fn geometry_from_planner_maps_roles_room_and_seat() {
    use sph_core::planner::{Layout, PlannedSpeaker};
    use sph_core::room::{CutoutCorner, Footprint, SlopeWall};

    let mut st = State {
        settings: Settings::default(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        input: 0,
        output: 0,
        output_channels: 3,
        enabled: vec![true, true, true],
        roles: vec![Role::Left, Role::Right, Role::Sub],
        reference: Some(0),
        calibration: None,
        positions: Vec::new(),
        ranking: Ranking::default(),
        selected: None,
        multi_selected: BTreeSet::new(),
        selection_anchor: None,
        compare: None,
        pending_note: String::new(),
        next_position: 1,
        busy: false,
        reanalysing: false,
        reanalyse_again: false,
        version: 1,
        cancel: Arc::new(AtomicBool::new(false)),
        autorun: 0,
        focus: None,
        meter: Arc::new(InputMeter::new()),
        monitor: None,
        meter_ui: MeterUi::default(),
        noise_playing: false,
        level_ok: false,
        moved: BTreeSet::new(),
        stereo_tune: StereoTuneMode::Both,
        countdown: None,
        sequence: None,
        pending_mains: None,
        mains_baseline: None,
        paused: None,
        geometry: None,
        chain: None,
        room: RoomUi::default(),
        autosave_due: None,
        session_path: None,
        demo_session: false,
        deleted_undo: None,
        room_revisions: BTreeMap::new(),
        pending_change_tags: Vec::new(),
        pending_system_settings: String::new(),
        pending_software_settings: String::new(),
        pos_filter_query: String::new(),
        pos_filter_revision: String::new(),
        pos_filter_tag: String::new(),
        pos_group_by_revision: false,
    };
    let room = RoomDims::slanted(5.2, 6.4, 2.3, 3.1, SlopeWall::Back).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 1.5,
        cut_length: 2.0,
    });
    let layout = Layout {
        room,
        seat: Point3::new(2.4, 3.8, 1.05),
        speakers: vec![
            PlannedSpeaker::new(Role::Left, Point3::new(1.1, 0.9, 1.0)),
            PlannedSpeaker::new(Role::Right, Point3::new(3.7, 0.9, 1.0)),
            PlannedSpeaker::new(Role::Sub, Point3::new(0.6, 0.5, 0.35)),
        ],
        ..Layout::default()
    };
    let g = geometry_from_planner(&st, &layout);
    assert_eq!(g.room, room);
    assert!((g.listener.x - 2.4).abs() < 1e-6);
    assert!((g.speakers[&0].x - 1.1).abs() < 1e-6);
    assert!((g.speakers[&1].x - 3.7).abs() < 1e-6);
    assert!((g.speakers[&2].x - 0.6).abs() < 1e-6);
    // Verify moved_chip_channels works as expected.
    st.enabled = vec![true, true, false];
    assert!(st.moved_chip_channels().is_empty()); // no active positions yet
}

#[test]
fn simple_stereo_tune_channels_and_next_move_guidance() {
    use sph_core::sim::{simulate_recording, SimRoom};

    let mut st = State {
        settings: Settings::default(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        input: 0,
        output: 0,
        output_channels: 2,
        enabled: vec![true, true],
        roles: vec![Role::Left, Role::Right],
        reference: Some(0),
        calibration: None,
        positions: Vec::new(),
        ranking: Ranking::default(),
        selected: None,
        multi_selected: BTreeSet::new(),
        selection_anchor: None,
        compare: None,
        pending_note: String::new(),
        next_position: 1,
        busy: false,
        reanalysing: false,
        reanalyse_again: false,
        version: 1,
        cancel: Arc::new(AtomicBool::new(false)),
        autorun: 0,
        focus: None,
        meter: Arc::new(InputMeter::new()),
        monitor: None,
        meter_ui: MeterUi::default(),
        noise_playing: false,
        level_ok: false,
        moved: BTreeSet::new(),
        stereo_tune: StereoTuneMode::Both,
        countdown: None,
        sequence: None,
        pending_mains: None,
        mains_baseline: None,
        paused: None,
        geometry: None,
        chain: None,
        room: RoomUi::default(),
        autosave_due: None,
        session_path: None,
        demo_session: false,
        deleted_undo: None,
        room_revisions: BTreeMap::new(),
        pending_change_tags: Vec::new(),
        pending_system_settings: String::new(),
        pending_software_settings: String::new(),
        pos_filter_query: String::new(),
        pos_filter_revision: String::new(),
        pos_filter_tag: String::new(),
        pos_group_by_revision: false,
    };
    assert!(st.is_simple_stereo());
    assert_eq!(st.stereo_tune_channels(), None);
    st.stereo_tune = StereoTuneMode::Left;
    assert_eq!(st.stereo_tune_channels(), Some((0, 1)));
    st.stereo_tune = StereoTuneMode::Right;
    assert_eq!(st.stereo_tune_channels(), Some((1, 0)));

    // Simulate a stereo pair where Right is 12 cm farther than Left.
    let mut room = SimRoom::typical(2, 121);
    let d0 = room.speakers[0].pos.dist(&room.mic);
    let p1 = room.speakers[1].pos;
    let l1 = p1.dist(&room.mic);
    let scale = (d0 + 0.12) / l1;
    room.speakers[1].pos = Point3::new(
        room.mic.x + (p1.x - room.mic.x) * scale,
        room.mic.y + (p1.y - room.mic.y) * scale,
        room.mic.z + (p1.z - room.mic.z) * scale,
    );
    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let meas =
        analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
            .unwrap();
    let opts = st.options();
    let take = Take::new(
        TakeData {
            measurement: meas,
            kind: TakeKind::New,
            point: 0,
            channel_count: 2,
            roles: vec![Role::Left, Role::Right],
            moved: None,
            ref_distance_m: None,
            geometry: None,
            stereo_sub: StereoSubKind::None,
            stereo_sub_crossover_hz: None,
            provenance: Provenance::default(),
        },
        None,
        &opts,
    );
    st.positions.push(Position::new("Position 1".into(), take));
    reevaluate(&mut st);

    // In single-speaker tune mode, Next Move prioritizes the tune-mode action.
    let nm_tune = view::compute_next_move(&st, 0, 0);
    assert_eq!(nm_tune.action, 3);
    assert!(nm_tune.title.contains("Right"), "{}", nm_tune.title);

    // Back in Both mode, Next Move gives a plain physical distance nudge for the 12 cm asymmetry.
    st.stereo_tune = StereoTuneMode::Both;
    let nm_both = view::compute_next_move(&st, 0, 0);
    assert!(nm_both.title.contains("Nudge Right") && nm_both.title.contains("closer"), "{}", nm_both.title);
}

#[test]
fn geometry_from_planner_skips_disabled_subwoofer() {
    use sph_core::planner::{Layout, LayoutPreset};
    use sph_core::room::RoomDims;

    let room = RoomDims::new(4.5, 6.0, 2.6);
    let mut layout = Layout::preset(room, LayoutPreset::StereoTwoSubs);
    let subs: Vec<usize> =
        layout.speakers.iter().enumerate().filter(|(_, s)| s.role.is_sub()).map(|(i, _)| i).collect();
    layout.speakers[subs[0]].pos = Point3::new(0.5, 0.5, 0.25);
    layout.speakers[subs[0]].disabled = true;
    layout.speakers[subs[1]].pos = Point3::new(3.8, 5.2, 0.25);
    layout.speakers[subs[1]].disabled = false;

    let st = State {
        settings: Settings::default(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        input: 0,
        output: 0,
        output_channels: 3,
        enabled: vec![true, true, true],
        roles: vec![Role::Left, Role::Right, Role::Sub],
        reference: Some(0),
        calibration: None,
        positions: Vec::new(),
        ranking: Ranking::default(),
        selected: None,
        multi_selected: BTreeSet::new(),
        selection_anchor: None,
        compare: None,
        pending_note: String::new(),
        next_position: 1,
        busy: false,
        reanalysing: false,
        reanalyse_again: false,
        version: 1,
        cancel: Arc::new(AtomicBool::new(false)),
        autorun: 0,
        focus: None,
        meter: Arc::new(InputMeter::new()),
        monitor: None,
        meter_ui: MeterUi::default(),
        noise_playing: false,
        level_ok: false,
        moved: BTreeSet::new(),
        stereo_tune: StereoTuneMode::Both,
        countdown: None,
        sequence: None,
        pending_mains: None,
        mains_baseline: None,
        paused: None,
        geometry: None,
        chain: None,
        room: RoomUi::default(),
        autosave_due: None,
        session_path: None,
        demo_session: false,
        deleted_undo: None,
        room_revisions: BTreeMap::new(),
        pending_change_tags: Vec::new(),
        pending_system_settings: String::new(),
        pending_software_settings: String::new(),
        pos_filter_query: String::new(),
        pos_filter_revision: String::new(),
        pos_filter_tag: String::new(),
        pos_group_by_revision: false,
    };
    let geom = super::devices::geometry_from_planner(&st, &layout);
    let sub_pos = geom.speakers[&2];
    assert!(
        (sub_pos.x - 3.8).abs() < 0.35 && (sub_pos.y - 5.2).abs() < 0.35,
        "geometry_from_planner must pick active Sub 2, not disabled Sub 1: {sub_pos:?}"
    );
}

#[test]
fn ref_distance_parses_cm_and_explicit_meters_and_formats_whole_cm() {
    let _units = crate::planner_view::test_units::metric();
    let m = checks::parse_ref_distance("2.3m").unwrap();
    assert!((m - 2.3).abs() < 1e-12);
    assert_eq!(sph_core::units::field(m), "230");
    assert_eq!(sph_core::units::len(m), "230 cm");

    let bare = checks::parse_ref_distance("245").unwrap();
    assert!((bare - 2.45).abs() < 1e-12);
    assert_eq!(sph_core::units::field(bare), "245");

    // Decimal cm input formats as whole cm without .0.
    let dec = checks::parse_ref_distance("234.0").unwrap();
    assert_eq!(sph_core::units::field(dec), "234");

    // Out-of-range values (< 10 cm or > 3000 cm) are rejected rather than guessed.
    assert_eq!(checks::parse_ref_distance("5"), None);
    assert_eq!(checks::parse_ref_distance("2.3"), None);
    assert_eq!(checks::parse_ref_distance("3500"), None);
    assert_eq!(checks::parse_ref_distance("35m"), None);
}

#[test]
fn freq_limits_edit_validation_badge_and_mismatch_warning() {
    let mut s = Settings::default();
    assert_eq!(freq_limits::summary_badge(&s), "");

    // Set rating min to 50 Hz (small speakers).
    assert!(freq_limits::apply_rating_edit(&mut s, true, "50 Hz").unwrap());
    assert_eq!(s.rating_min_hz, Some(50.0));
    assert_eq!(s.rating_max_hz, None);
    assert_eq!(freq_limits::summary_badge(&s), "Rate 50 Hz+");

    // Invalid inputs return Err without mutating settings.
    assert!(freq_limits::apply_rating_edit(&mut s, false, "40").is_err());
    assert!(freq_limits::apply_rating_edit(&mut s, true, "abc").is_err());
    assert!(freq_limits::apply_rating_edit(&mut s, true, "5").is_err());
    assert_eq!(s.rating_min_hz, Some(50.0));
    assert_eq!(s.rating_max_hz, None);

    // Valid upper rating limit with `k` suffix.
    assert!(freq_limits::apply_rating_edit(&mut s, false, "10k").unwrap());
    assert_eq!(s.rating_max_hz, Some(10_000.0));
    assert_eq!(freq_limits::summary_badge(&s), "Rate 50 Hz–10 kHz");

    // Empty or "auto" clears back to Auto.
    assert!(freq_limits::apply_rating_edit(&mut s, false, "auto").unwrap());
    assert_eq!(s.rating_max_hz, None);

    // Sweep edits enforce >= 1 octave span and valid range.
    assert!(freq_limits::apply_sweep_edit(&mut s, true, "80").unwrap());
    assert_eq!(s.sweep_min_hz, 80.0);
    assert!(freq_limits::apply_sweep_edit(&mut s, false, "100").is_err());
    assert_eq!(s.sweep_max_hz, 20_000.0);

    // Mismatch warning triggers when rating min (50 Hz) < sweep min (80 Hz).
    let st = State {
        settings: s.clone(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        input: 0,
        output: 0,
        output_channels: 2,
        enabled: vec![true, true],
        roles: vec![Role::Left, Role::Right],
        reference: Some(0),
        calibration: None,
        positions: Vec::new(),
        ranking: Ranking::default(),
        selected: None,
        multi_selected: BTreeSet::new(),
        selection_anchor: None,
        compare: None,
        pending_note: String::new(),
        next_position: 1,
        busy: false,
        reanalysing: false,
        reanalyse_again: false,
        version: 1,
        cancel: Arc::new(AtomicBool::new(false)),
        autorun: 0,
        focus: None,
        meter: Arc::new(InputMeter::new()),
        monitor: None,
        meter_ui: MeterUi::default(),
        noise_playing: false,
        level_ok: false,
        moved: BTreeSet::new(),
        stereo_tune: StereoTuneMode::Both,
        countdown: None,
        sequence: None,
        pending_mains: None,
        mains_baseline: None,
        paused: None,
        geometry: None,
        chain: None,
        room: RoomUi::default(),
        autosave_due: None,
        session_path: None,
        demo_session: false,
        deleted_undo: None,
        room_revisions: BTreeMap::new(),
        pending_change_tags: Vec::new(),
        pending_system_settings: String::new(),
        pending_software_settings: String::new(),
        pos_filter_query: String::new(),
        pos_filter_revision: String::new(),
        pos_filter_tag: String::new(),
        pos_group_by_revision: false,
    };
    let warn = freq_limits::setup_warning(&st).expect("expected sweep/rating mismatch warning");
    assert!(warn.contains("50 Hz") && warn.contains("80 Hz"), "{warn}");

    // State::options() propagates RatingFreqLimits to both ReportOptions and AssessOptions.
    let opts = st.options();
    assert_eq!(opts.report.freq_limits.min_hz, Some(50.0));
    assert_eq!(opts.assess.freq_limits.min_hz, Some(50.0));

    // Resetting only rating limits clears Rating range while preserving custom Sweep range.
    assert!(freq_limits::reset_rating_only(&mut s));
    assert!(!freq_limits::reset_rating_only(&mut s));
    assert!(s.rating_limits().is_auto());
    assert_eq!(s.sweep_min_hz, 80.0);

    // Restore rating min so reset_all verifies resetting both together.
    assert!(freq_limits::apply_rating_edit(&mut s, true, "50 Hz").unwrap());

    // Reset restores defaults cleanly.
    let (sw_ch, rt_ch) = freq_limits::reset_all(&mut s);
    assert!(sw_ch && rt_ch);
    assert!(s.sweep_limits().is_default());
    assert!(s.rating_limits().is_auto());
    assert_eq!(freq_limits::summary_badge(&s), "");
}

#[test]
fn meter_timer_idles_outside_measure_mode() {
    // Room Planner (0), Bass Analysis (2), EQ (3): idle when no noise/countdown is running.
    for mode in [0, 2, 3] {
        assert!(!setup::needs_meter_timer(mode, false, false));
        assert!(setup::needs_meter_timer(mode, true, false));
        assert!(setup::needs_meter_timer(mode, false, true));
    }
    // Measure mode (1): always active.
    assert!(setup::needs_meter_timer(1, false, false));
}

fn empty_test_state() -> State {
    State {
        settings: Settings::default(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        input: 0,
        output: 0,
        output_channels: 2,
        enabled: vec![true, true],
        roles: vec![Role::Left, Role::Right],
        reference: Some(0),
        calibration: None,
        positions: Vec::new(),
        ranking: Ranking::default(),
        selected: None,
        multi_selected: BTreeSet::new(),
        selection_anchor: None,
        compare: None,
        pending_note: String::new(),
        next_position: 1,
        busy: false,
        reanalysing: false,
        reanalyse_again: false,
        version: 1,
        cancel: Arc::new(AtomicBool::new(false)),
        autorun: 0,
        focus: None,
        meter: Arc::new(InputMeter::new()),
        monitor: None,
        meter_ui: MeterUi::default(),
        noise_playing: false,
        level_ok: false,
        moved: BTreeSet::new(),
        stereo_tune: StereoTuneMode::Both,
        countdown: None,
        sequence: None,
        pending_mains: None,
        mains_baseline: None,
        paused: None,
        geometry: None,
        chain: None,
        room: RoomUi::default(),
        autosave_due: None,
        session_path: None,
        demo_session: false,
        deleted_undo: None,
        room_revisions: BTreeMap::new(),
        pending_change_tags: Vec::new(),
        pending_system_settings: String::new(),
        pending_software_settings: String::new(),
        pos_filter_query: String::new(),
        pos_filter_revision: String::new(),
        pos_filter_tag: String::new(),
        pos_group_by_revision: false,
    }
}

fn sim_test_position(st: &State, name: &str, seed: u64, hidden: bool) -> Position {
    use sph_core::sim::{simulate_recording, SimRoom};
    let room = SimRoom::typical(2, seed);
    let plan = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
    let meas =
        analyze(&simulate_recording(&plan.program(), &room), room.input_rate, &plan, &AnalysisSettings::default())
            .unwrap();
    let take = Take::new(
        TakeData {
            measurement: meas,
            kind: TakeKind::New,
            point: 0,
            channel_count: 2,
            roles: vec![Role::Left, Role::Right],
            moved: None,
            ref_distance_m: None,
            geometry: None,
            stereo_sub: StereoSubKind::None,
            stereo_sub_crossover_hz: None,
            provenance: Provenance::default(),
        },
        None,
        &st.options(),
    );
    let mut pos = Position::new(name.into(), take);
    pos.hidden = hidden;
    pos
}

#[test]
fn live_001_desktop_reload_rescore_flags_avoid_self_block() {
    use crate::live_reload::desktop_reload_rescore_flags;

    assert_eq!(desktop_reload_rescore_flags(false, false), (true, false));
    assert_eq!(desktop_reload_rescore_flags(true, false), (false, true));
    assert_eq!(desktop_reload_rescore_flags(false, true), (false, false));
    assert_eq!(desktop_reload_rescore_flags(true, true), (false, false));
}

#[test]
fn measure_01_visible_multi_select_count_filters_hidden_and_oob() {
    let mut st = empty_test_state();
    st.positions.push(sim_test_position(&st, "Position 1", 10, false));
    st.positions.push(sim_test_position(&st, "Position 2", 11, true));
    st.positions.push(sim_test_position(&st, "Position 3", 12, false));
    st.multi_selected = BTreeSet::from([0, 1, 2, 99]);

    assert_eq!(visible_multi_select_count(&st), 2);
    st.positions[2].hidden = true;
    assert_eq!(visible_multi_select_count(&st), 1);
    st.clear_multi_select();
    assert_eq!(visible_multi_select_count(&st), 0);
}

#[test]
fn measure_02_can_mutate_positions_blocked_during_countdown_busy_or_reanalysing() {
    let mut st = empty_test_state();
    assert!(can_mutate_positions(&st));

    st.countdown = Some(PendingCountdown {
        deadline: Instant::now() + Duration::from_secs(3),
        repeat: true,
        repeat_pos: Some(0),
        force_full: false,
    });
    assert!(!can_mutate_positions(&st));

    st.countdown = None;
    st.busy = true;
    assert!(!can_mutate_positions(&st));

    st.busy = false;
    st.reanalysing = true;
    assert!(!can_mutate_positions(&st));
}

#[test]
fn measure_05_select_loaded_and_live_selector_skip_hidden_positions() {
    let mut st = empty_test_state();
    st.positions.push(sim_test_position(&st, "Position 1", 20, true));
    st.positions.push(sim_test_position(&st, "Position 2", 21, true));

    assert_eq!(session_io::select_loaded_position(&st.positions, SessionSelectTarget::Latest), None);
    assert_eq!(session_io::select_loaded_position(&st.positions, SessionSelectTarget::Index(0)), None);
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[], "latest"), None);
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[], "0"), None);
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[], "Position 1"), None);

    st.positions[0].hidden = false;
    assert_eq!(session_io::select_loaded_position(&st.positions, SessionSelectTarget::Latest), Some(0));
    assert_eq!(session_io::select_loaded_position(&st.positions, SessionSelectTarget::Index(1)), Some(0));
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[0], "latest"), Some(0));
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[0], "1"), None);
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[0], "Position 2"), None);
    assert_eq!(live_sync::resolve_live_position_selector(&st.positions, &[0], "Position 1"), Some(0));
}

#[test]
fn live_004_apply_crossover_patch_updates_legacy_index_and_clears_auto() {
    let mut s = Settings::default();
    s.crossover_auto = true;
    s.crossover_hz = Some(80);
    s.crossover_index = 2;

    assert!(live_sync::apply_crossover_patch(&mut s, Some(100), None));
    assert_eq!(s.crossover_hz, Some(100));
    assert_eq!(s.crossover_index, 3);
    assert!(!s.crossover_auto);

    assert!(live_sync::apply_crossover_patch(&mut s, Some(120), Some(true)));
    assert_eq!(s.crossover_hz, Some(120));
    assert_eq!(s.crossover_index, 4);
    assert!(s.crossover_auto);

    assert!(live_sync::apply_crossover_patch(&mut s, Some(0), None));
    assert_eq!(s.crossover_hz, Some(0));
    assert_eq!(s.crossover_index, 0);
    assert!(!s.crossover_auto);

    assert!(live_sync::apply_crossover_patch(&mut s, None, Some(true)));
    assert!(s.crossover_auto);
    assert_eq!(s.crossover_hz, Some(80));
    assert_eq!(s.crossover_index, 2);
}
