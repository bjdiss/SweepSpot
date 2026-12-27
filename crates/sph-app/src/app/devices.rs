//! Audio device management, planner geometry sync, countdown, and live input meter ticks.

use super::*;
use crate::view;
use crate::{AppWindow, HintItem};
use slint::SharedString;
use sph_audio::Monitor;
use sph_core::assess::mic_pattern;
use sph_core::chain::device_warnings;
use sph_core::channels::Role;
use sph_core::level::{dbfs_to_spl, spl_offset_from_calibration, LevelVerdict};
use sph_core::room::{Geometry, Point3, RoomDims};
use std::collections::BTreeMap;
use std::time::Instant;

pub(crate) fn geometry_from_planner(st: &State, layout: &sph_core::planner::Layout) -> Geometry {
    let mut speakers = BTreeMap::new();
    let targets = view::place_targets(st);
    let sel_pos = st.selected.and_then(|s| st.positions.get(s));
    let mut used: Vec<bool> = vec![false; layout.speakers.len()];
    for (ch, _) in &targets {
        let role = sel_pos.and_then(|p| p.speaker(*ch).map(|s| s.role)).unwrap_or_else(|| {
            if *ch == st.virtual_sub_channel() && st.stereo_sub_mode() == StereoSubKind::Separated {
                Role::Sub
            } else {
                st.role(*ch)
            }
        });
        if let Some((idx, _)) =
            layout.speakers.iter().enumerate().find(|(k, s)| !used[*k] && !s.disabled && s.role == role)
        {
            used[idx] = true;
            speakers.insert(*ch, layout.room.clamp(layout.speaker_bass_pos(idx), 0.05));
        }
    }
    Geometry { room: layout.room, listener: layout.room.clamp(layout.seat, 0.05), speakers }
}

/// Change the room geometry: the selected position's snapshot (all its takes) and the
/// session's current layout.
pub(super) fn edit_geometry(st: &mut State, f: impl Fn(&mut Geometry)) {
    let base = view::current_geometry(st).unwrap_or_else(|| default_geometry(st));
    let mut g = base;
    f(&mut g);
    if let Some(p) = st.selected.and_then(|s| st.positions.get_mut(s)).filter(|p| !p.hidden) {
        for t in &mut p.takes {
            t.data.geometry = Some(g.clone());
        }
        p.force_reassess();
    }
    st.geometry = Some(g);
    st.room.invalidate();
    reevaluate(st);
    st.touch();
}

/// A starting point for the room editor: a 4.5 × 6 × 2.6 m room, speakers at the front.
pub fn default_geometry(st: &State) -> Geometry {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let listener = Point3::new(2.25, 3.4, 1.1);
    let mut speakers = BTreeMap::new();
    for ch in st.enabled_channels() {
        let p = match st.role(ch) {
            Role::Left => Point3::new(1.2, 1.0, 1.0),
            Role::Right => Point3::new(3.3, 1.0, 1.0),
            Role::Center => Point3::new(2.25, 0.8, 0.8),
            Role::Sub => Point3::new(0.6, 0.5, 0.3),
            Role::SurroundLeft => Point3::new(0.35, 3.6, 1.2),
            Role::SurroundRight => Point3::new(4.15, 3.6, 1.2),
            Role::RearLeft => Point3::new(1.5, 5.6, 1.2),
            Role::RearRight => Point3::new(3.0, 5.6, 1.2),
            Role::Other => Point3::new(2.25, 1.0, 1.0),
        };
        speakers.insert(ch, p);
    }
    if st.stereo_sub_mode() == StereoSubKind::Separated {
        speakers.insert(st.virtual_sub_channel(), Point3::new(0.6, 0.5, 0.3));
    }
    Geometry { room, listener, speakers }
}

// ------------------------------------------------------------------------------------------
// Devices
// ------------------------------------------------------------------------------------------

pub(super) fn reset_level_check(ui: &AppWindow, st: &mut State) {
    st.level_ok = false;
    ui.set_level_ok(false);
    ui.set_level_verdict("".into());
}

pub(super) fn can_mutate_positions(st: &State) -> bool {
    !st.busy && !st.reanalysing && st.countdown.is_none()
}

pub(super) fn cleanup_aborted_capture(st: &mut State, cleared_capture: bool) {
    if cleared_capture && st.sequence.is_none() && st.pending_mains.is_none() {
        if st.is_demo_stereo_sub() {
            sph_audio::demo::set_shared_sub_muted(false);
        }
        resume_media(st);
        reset_demo_mic(st);
    }
}

pub(super) fn pair_devices_for_input(st: &mut State) -> bool {
    let is_demo = st.inputs.get(st.input).is_some_and(|d| d.is_demo());
    let out_demo = st.is_demo();
    if is_demo == out_demo {
        return false;
    }
    if is_demo {
        st.output = st.outputs.iter().position(|d| d.is_demo()).unwrap_or(0);
    } else if let Some(real_out) = st
        .outputs
        .iter()
        .position(|d| d.is_default && !d.is_demo())
        .or_else(|| st.outputs.iter().position(|d| !d.is_demo()))
    {
        st.output = real_out;
    } else {
        st.input = st.inputs.iter().position(|d| d.is_demo()).unwrap_or(st.input);
    }
    true
}

pub(super) fn pair_devices_for_output(st: &mut State) -> bool {
    let is_demo = st.is_demo();
    let in_demo = st.inputs.get(st.input).is_some_and(|d| d.is_demo());
    if is_demo == in_demo {
        return false;
    }
    if is_demo {
        st.input = st.inputs.iter().position(|d| d.is_demo()).unwrap_or(0);
    } else {
        let real: Vec<DeviceInfo> = st.inputs.iter().filter(|d| !d.is_demo()).cloned().collect();
        if let Some(real_in) =
            sph_audio::suggest_microphone(&real).and_then(|i| st.inputs.iter().position(|d| d.id == real[i].id))
        {
            st.input = real_in;
        } else {
            st.output = st.outputs.iter().position(|d| d.is_demo()).unwrap_or(st.output);
        }
    }
    true
}

pub(super) fn apply_input_change(ui: &AppWindow, st: &mut State, idx: usize) {
    let had_pending = st.pending_mains.take().is_some();
    st.mains_baseline = None;
    st.input = idx;
    let paired = pair_devices_for_input(st);
    ui.set_input_index(st.input as i32);
    if paired {
        ui.set_output_index(st.output as i32);
        output_changed(ui, st);
    } else {
        push_speakers(ui, st);
    }
    if had_pending {
        cleanup_aborted_capture(st, true);
    }
    reset_level_check(ui, st);
    save_devices(st);
    reset_meter(st);
    restart_monitor(st);
    push_setup_warnings(ui, st);
}

pub(super) fn apply_output_change(ui: &AppWindow, st: &mut State, idx: usize) {
    let had_pending = st.pending_mains.is_some();
    st.output = idx;
    if pair_devices_for_output(st) {
        ui.set_input_index(st.input as i32);
        reset_meter(st);
        restart_monitor(st);
    }
    ui.set_output_index(st.output as i32);
    output_changed(ui, st);
    if had_pending {
        cleanup_aborted_capture(st, true);
    }
    reset_level_check(ui, st);
    save_devices(st);
    push_setup_warnings(ui, st);
}

pub(super) fn select_demo_devices(ui: &AppWindow, st: &mut State) {
    if let Some(i) = st.inputs.iter().position(|d| d.is_demo()) {
        st.input = i;
    }
    if let Some(o) = st.outputs.iter().position(|d| d.is_demo()) {
        st.output = o;
    }
    ui.set_input_index(st.input as i32);
    ui.set_output_index(st.output as i32);
    output_changed(ui, st);
    save_devices(st);
    reset_meter(st);
    restart_monitor(st);
    push_setup_warnings(ui, st);
    set_status(ui, OK, "Demo room ready — press Space or Measure Position 1 to try a simulated sweep.");
}

pub(super) fn refresh_devices(ui: &AppWindow, st: &mut State) {
    st.monitor = None;
    st.inputs = sph_audio::list_devices(true);
    st.outputs = sph_audio::list_devices(false);
    let saved_in = st.settings.input_id.clone();
    let saved_out = st.settings.output_id.clone();
    st.input = saved_in
        .and_then(|id| st.inputs.iter().position(|d| d.id == id))
        .or_else(|| sph_audio::suggest_microphone(&st.inputs))
        .unwrap_or(0);
    st.output = saved_out
        .and_then(|id| st.outputs.iter().position(|d| d.id == id))
        .or_else(|| st.outputs.iter().position(|d| d.is_default))
        .unwrap_or(0);
    // Demo devices only make sense together.
    let in_demo = st.inputs.get(st.input).is_some_and(|d| d.is_demo());
    if in_demo && !st.is_demo() {
        st.output = st.outputs.iter().position(|d| d.is_demo()).unwrap_or(st.output);
    }

    ui.set_input_devices(model(st.inputs.iter().map(|d| SharedString::from(d.display_name())).collect()));
    ui.set_output_devices(model(st.outputs.iter().map(|d| SharedString::from(d.display_name())).collect()));
    ui.set_input_index(st.input as i32);
    ui.set_output_index(st.output as i32);
    output_changed(ui, st);
    reset_meter(st);
    restart_monitor(st);
    push_setup_warnings(ui, st);

    let real_inputs = st.inputs.iter().filter(|d| !d.is_demo()).count();
    let mic = st.inputs.get(st.input).map(|d| d.name.clone()).unwrap_or_default();
    if real_inputs == 0 {
        set_status(ui, WARN, "No microphone found. Plug in your USB mic and press Refresh, or try the Demo devices.");
    } else if st.inputs.get(st.input).is_some_and(|d| d.is_demo()) {
        set_status(ui, INFO, "Demo mode: measurements use a simulated room.");
    } else {
        let umik = mic.to_ascii_lowercase().contains("umik");
        set_status(
            ui,
            if umik { OK } else { INFO },
            if umik { format!("Found {mic}. Ready.") } else { format!("Microphone: {mic}. Ready.") },
        );
    }
}

pub(super) fn output_changed(ui: &AppWindow, st: &mut State) {
    let id = st.output_id();
    st.output_channels = match sph_audio::output_format(&id) {
        Ok(f) => f.channels as usize,
        Err(e) => {
            set_status(ui, WARN, format!("Output device problem: {e}"));
            st.outputs.get(st.output).map_or(2, |d| d.channels as usize)
        }
    }
    .clamp(1, 32);
    let saved = st.settings.enabled_channels.get(&id).cloned();
    let n = st.output_channels;
    st.enabled = (0..n)
        .map(|ch| match &saved {
            Some(list) => list.contains(&ch),
            // The 5.1 demo starts with everything on; real devices with the front pair.
            None => sph_audio::is_demo_id(&id) || ch < 2,
        })
        .collect();
    let overrides = st.settings.roles.get(&id).cloned().unwrap_or_default();
    st.roles = sph_core::channels::roles_for(n, &overrides);
    st.reference = st.settings.reference.get(&id).copied().filter(|c| *c < n);
    st.moved.clear();
    st.stereo_tune = StereoTuneMode::Both;
    st.pending_mains = None;
    st.mains_baseline = None;
    push_speakers(ui, st);
}

/// Automatically copy the Room Planner layout into Measure mode if the user has customized a room
/// in Planner and Measure mode does not yet have a room geometry. Returns `true` if imported.
pub(super) fn maybe_sync_planner_geometry(st: &mut State) -> bool {
    if st.geometry.is_some() || st.is_demo() || !crate::planner_view::has_user_layout() {
        return false;
    }
    let layout = crate::planner_view::current_layout();
    st.geometry = Some(geometry_from_planner(st, &layout));
    st.room.invalidate();
    true
}

/// Switch simple-stereo tuning mode (`Both | Left | Right`) and keep ranking focus aligned so
/// tuning a single speaker never suffers a misleading stereo-image penalty.
pub(super) fn apply_stereo_tune(ui: &AppWindow, st: &mut State, mode: StereoTuneMode) {
    st.stereo_tune = if st.is_simple_stereo() { mode } else { StereoTuneMode::Both };
    st.moved.clear();
    if let Some((moved_ch, _)) = st.stereo_tune_channels() {
        st.focus = Some(moved_ch);
        st.moved.insert(moved_ch);
    } else {
        st.focus = None;
    }
    let focus_idx = match st.focus {
        None => 0,
        Some(ch) => view::all_channels(st).iter().position(|(c, _)| *c == ch).map_or(0, |k| (k + 1) as i32),
    };
    ui.set_focus_index(focus_idx);
    push_speakers(ui, st);
    view::push_positions(ui, st);
    view::push_results(ui, st);
}

/// Advance the walk-away countdown on each UI tick. Returns `Some((repeat, repeat_pos, force_full))`
/// the moment the countdown expires and the sweep should begin.
pub(super) fn tick_countdown(ui: &AppWindow, st: &mut State) -> Option<(bool, Option<usize>, bool)> {
    let cd = st.countdown?;
    let now = Instant::now();
    if now >= cd.deadline {
        st.countdown = None;
        ui.set_countdown_remaining(0);
        return Some((cd.repeat, cd.repeat_pos, cd.force_full));
    }
    let rem = (cd.deadline - now).as_secs_f64().ceil() as i32;
    if ui.get_countdown_remaining() != rem {
        ui.set_countdown_remaining(rem);
        set_status(ui, INFO, format!("Starting in {rem} s… step back and keep quiet (Space/Esc to cancel)."));
    }
    None
}

/// Start a 3-point listening-area verification sequence on the currently selected 1-point position.
pub(super) fn start_verify_area(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    if st.busy || st.countdown.is_some() || st.sequence.is_some() || st.pending_mains.is_some() {
        return;
    }
    let Some(sel) = st.selected.filter(|&s| s < st.positions.len() && !st.positions[s].hidden) else {
        return;
    };
    if st.positions[sel].points().len() > 1 {
        return;
    }
    let points = mic_pattern(3, st.settings.mic_spacing_m());
    let name = st.positions[sel].name.clone();
    st.sequence = Some(Sequence { position: sel, points, next: 1 });
    push_speakers(ui, &st);
    set_status(
        ui,
        INFO,
        format!(
            "Verifying {name} across 3 mic points: move the mic to the left of the seat and press Measure (Space)."
        ),
    );
}

/// Stash active single-point positions so multi-point finalists rank against each other on all of
/// their shared listening-area points.
pub(super) fn rank_finalists(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    if !can_mutate_positions(&st) {
        if st.countdown.is_some() {
            set_status(ui, WARN, "Cancel the countdown first (Space/Esc).");
        }
        return;
    }
    let multi: Vec<usize> =
        view::active_indices(&st).into_iter().filter(|&i| st.positions[i].points().len() > 1).collect();
    if multi.len() < 2 {
        return;
    }
    let mut stashed = 0usize;
    let mut clear_compare = false;
    let cmp = st.compare;
    for (i, p) in st.positions.iter_mut().enumerate() {
        if !p.hidden && !multi.contains(&i) {
            p.hidden = true;
            stashed += 1;
            if cmp == Some(i) {
                clear_compare = true;
            }
        }
    }
    if clear_compare {
        st.compare = None;
    }
    if stashed == 0 {
        return;
    }
    if st.selected.is_none_or(|s| st.positions.get(s).is_none_or(|p| p.hidden)) {
        st.selected = multi.last().copied();
    }
    st.clear_multi_select();
    st.selection_anchor = st.selected;
    st.deleted_undo = None;
    super::ui_extras::dismiss_measure_toast(ui);
    let mut cleared_capture = false;
    if st.sequence.as_ref().is_some_and(|seq| st.positions.get(seq.position).is_none_or(|p| p.hidden)) {
        st.sequence = None;
        cleared_capture = true;
    }
    if st.pending_mains.as_ref().is_some_and(|pm| match pm.kind {
        Kind::Repeat { position, .. } | Kind::Point { position, .. } => {
            st.positions.get(position).is_none_or(|p| p.hidden)
        }
        Kind::NewPosition => false,
    }) {
        st.pending_mains = None;
        cleared_capture = true;
    }
    cleanup_aborted_capture(&mut st, cleared_capture);
    st.room.invalidate();
    let opts = st.options();
    let cal = st.calibration.clone();
    relink(&mut st.positions, cal.as_ref(), &opts);
    reevaluate(&mut st);
    st.touch();
    view::push_all(ui, &st);
    push_speakers(ui, &st);
    set_status(
        ui,
        OK,
        format!(
            "Stashed {stashed} single-point position{} so your {} verified finalists rank across the full listening area.",
            if stashed == 1 { "" } else { "s" },
            multi.len()
        ),
    );
    drop(st);
    view::maybe_compute_room(ui, shared);
}

pub(super) fn save_devices(st: &mut State) {
    st.settings.input_id = st.inputs.get(st.input).map(|d| d.id.clone());
    st.settings.output_id = st.outputs.get(st.output).map(|d| d.id.clone());
    st.settings.save();
}

pub(super) fn push_setup_warnings(ui: &AppWindow, st: &State) {
    let o = st.outputs.get(st.output).map(|d| d.name.clone()).unwrap_or_default();
    let i = st.inputs.get(st.input).map(|d| d.name.clone()).unwrap_or_default();
    let mut list: Vec<HintItem> = if st.is_demo() {
        Vec::new()
    } else {
        device_warnings(&o, &i).into_iter().map(|t| HintItem { kind: 4, text: t.into() }).collect()
    };
    if let Some(w) = freq_limits::setup_warning(st) {
        list.push(HintItem { kind: 4, text: w.into() });
    }
    ui.set_setup_warnings(model(list));
}

// ------------------------------------------------------------------------------------------
// Live input meter
// ------------------------------------------------------------------------------------------

/// (Re)start the idle input monitor on the selected microphone. Never while busy: then the
/// measurement's own recording stream feeds the meter.
pub(super) fn restart_monitor(st: &mut State) {
    st.monitor = None;
    if st.busy {
        return;
    }
    if let Some(dev) = st.inputs.get(st.input) {
        st.monitor = Some(Monitor::start(&dev.id, st.meter.clone()));
    }
}

pub(super) fn reset_meter(st: &mut State) {
    let _ = st.meter.take();
    st.meter.set_error(None);
    st.meter_ui = MeterUi::default();
}

/// Where the SPL readout's offset comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SplSource {
    Demo,
    /// The user's own calibration against a reference meter.
    User,
    /// The calibration file's "Sens Factor".
    File,
}

/// SPL offset (dB SPL = RMS dBFS + offset) for the selected microphone, if known.
pub(super) fn spl_offset(st: &State) -> Option<(f64, SplSource)> {
    let input = st.inputs.get(st.input)?;
    if input.is_demo() {
        return Some((DEMO_SPL_OFFSET_DB, SplSource::Demo));
    }
    if let Some(&k) = st.settings.spl_offsets.get(&input.id) {
        return Some((k, SplSource::User));
    }
    st.calibration.as_ref().and_then(spl_offset_from_calibration).map(|k| (k, SplSource::File))
}

pub(super) fn ms_to_db(ms: f64) -> f64 {
    10.0 * ms.max(1e-14).log10()
}

pub(super) fn meter_tick(ui: &AppWindow, st: &mut State) {
    let r = st.meter.take();
    let error = st.meter.error();
    let spl = spl_offset(st);
    let sens = spl.map(|(k, _)| k);
    let noise = st.noise_playing;
    let m = &mut st.meter_ui;
    let now = Instant::now();
    let dt = now.duration_since(m.last).as_secs_f64();
    m.last = now;

    m.update(r, dt, noise);
    let active = m.no_data_for < METER_INACTIVE_S && error.is_none();
    let readout_db = ms_to_db(m.readout_ms);
    let (readout, unit) = match sens {
        Some(s) if active => {
            let w = Weighting::from_index(st.settings.meter_weighting).suffix();
            let demo = if spl.is_some_and(|(_, src)| src == SplSource::Demo) { " (demo)" } else { "" };
            (format!("{:.1}", dbfs_to_spl(ms_to_db(m.spl_ms), s)), format!("dB SPL · {w}{demo}"))
        }
        _ if active => (format!("{readout_db:.1}"), "dBFS RMS".to_string()),
        _ => ("–".to_string(), String::new()),
    };
    let (kind, status) = if let Some(e) = &error {
        (ERROR, format!("Microphone error: {e}"))
    } else if !active && !st.busy {
        (
            WARN,
            "Waiting for the microphone… If this stays, check that it is plugged in and not used by another app."
                .to_string(),
        )
    } else if m.clip {
        (
            ERROR,
            "Clipping! The mic signal reached full scale. Turn the volume down, then click the red dot.".to_string(),
        )
    } else if m.silent_for > 2.0 {
        (WARN, "No signal: the mic delivers pure silence. Is it muted, or is the wrong device selected?".to_string())
    } else if sens.is_none() && active && !noise && !st.busy {
        (INFO, "Mic is live. Load a UMIK calibration file or calibrate SPL to read dB SPL.".to_string())
    } else {
        (INFO, String::new())
    };
    let mic_ok = active && m.silent_for < 2.0;

    // Level-check verdict while the noise plays.
    let verdict = noise.then(|| {
        let peak_db = 20.0 * m.noise_peak.max(1e-9).log10();
        LevelVerdict::from_levels(readout_db, peak_db)
    });

    ui.set_meter_level_db(m.level_db as f32);
    ui.set_meter_hold_db(m.hold_db as f32);
    ui.set_meter_clip(m.clip);
    ui.set_meter_active(active);
    ui.set_meter_readout(readout.into());
    ui.set_meter_unit(unit.into());
    ui.set_meter_has_spl(sens.is_some());
    ui.set_spl_user_calibrated(spl.is_some_and(|(_, src)| src == SplSource::User));
    ui.set_spl_can_calibrate(active && !st.inputs.get(st.input).is_some_and(|d| d.is_demo()));
    ui.set_meter_status(status.into());
    ui.set_meter_status_kind(kind);
    ui.set_mic_ok(mic_ok);
    if let Some(v) = verdict {
        show_verdict(ui, v, readout_db, sens);
        if v.is_ok() {
            st.level_ok = true;
            ui.set_level_ok(true);
        }
    }
}

pub(super) fn show_verdict(ui: &AppWindow, v: LevelVerdict, rms_dbfs: f64, spl_offset: Option<f64>) {
    let kind = match v {
        LevelVerdict::Good => OK,
        LevelVerdict::Low | LevelVerdict::TooLoud => WARN,
        LevelVerdict::TooQuiet | LevelVerdict::Clipping => ERROR,
    };
    let at = match spl_offset {
        Some(k) => format!(" ({:.0} dB SPL at the mic)", dbfs_to_spl(rms_dbfs, k)),
        None => format!(" ({rms_dbfs:.0} dBFS at the mic)"),
    };
    ui.set_level_verdict(format!("{}{at}", v.message()).into());
    ui.set_level_verdict_kind(kind);
}
