//! Measurement job preparation, two-pass stereo+sub planning, and launch dispatch.

use super::*;
use crate::AppWindow;
use slint::{ComponentHandle, Weak};
use sph_audio::AudioError;
use sph_core::analysis::AnalysisError;
use sph_core::channels::Role;
use sph_core::plan::MeasurementPlan;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub(super) struct Job {
    pub(super) input_id: String,
    pub(super) output_id: String,
    pub(super) input_name: String,
    pub(super) output_name: String,
    pub(super) sample_rate: u32,
    pub(super) channel_count: usize,
    pub(super) speakers: Vec<usize>,
    pub(super) level_dbfs: f64,
    pub(super) temperature_c: Option<f64>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) meter: Arc<InputMeter>,
    /// Pause other players first (and keep them paused).
    pub(super) pause_media: bool,
}

pub(super) fn prepare_job(ui: &AppWindow, st: &mut State) -> Option<Job> {
    if st.busy {
        return None;
    }
    let speakers = st.measure_order();
    if speakers.is_empty() {
        set_status(ui, ERROR, "Tick at least one speaker to measure.");
        return None;
    }
    let (Some(input), Some(output)) = (st.inputs.get(st.input), st.outputs.get(st.output)) else {
        set_status(ui, ERROR, "Choose a microphone and an output device first.");
        return None;
    };
    let format = match sph_audio::output_format(&output.id) {
        Ok(f) => f,
        Err(e) => {
            set_status(ui, ERROR, e.to_string());
            return None;
        }
    };
    if let Some(&ch) = speakers.iter().find(|&&c| c >= format.channels as usize) {
        set_status(ui, ERROR, format!("The output device has no channel {}. Press Refresh.", ch + 1));
        return None;
    }
    let job = Job {
        input_id: input.id.clone(),
        output_id: output.id.clone(),
        input_name: input.name.clone(),
        output_name: output.name.clone(),
        sample_rate: format.sample_rate,
        channel_count: format.channels as usize,
        speakers,
        level_dbfs: st.settings.level_dbfs,
        temperature_c: st.settings.temperature_c(),
        cancel: Arc::new(AtomicBool::new(false)),
        meter: st.meter.clone(),
        pause_media: st.settings.pause_media && st.paused.is_none() && !output.is_demo(),
    };
    // The run's own recording stream feeds the meter from now on.
    st.monitor = None;
    st.busy = true;
    st.cancel = job.cancel.clone();
    ui.set_busy(true);
    ui.set_progress(0.0);
    Some(job)
}

/// Back to idle after a run: clear the busy flags and restart the idle monitor.
pub(super) fn finish_job(ui: &AppWindow, st: &mut State) {
    st.busy = false;
    st.noise_playing = false;
    ui.set_busy(false);
    ui.set_measuring(false);
    ui.set_noise_playing(false);
    restart_monitor(st);
}

/// Resume the players we paused (on a worker: the calls can block briefly).
pub(super) fn resume_media(st: &mut State) {
    if let Some(p) = st.paused.take() {
        std::thread::spawn(move || {
            let _ = p.resume();
        });
    }
}

pub(super) fn reset_demo_mic(st: &State) {
    if st.is_demo() {
        sph_audio::demo::set_mic_offset(0.0, 0.0);
    }
}

/// Throttled progress reporter for the worker thread.
pub(super) fn progress_reporter(weak: Weak<AppWindow>) -> impl FnMut(f32) {
    let mut last = Instant::now() - Duration::from_secs(1);
    move |p: f32| {
        if last.elapsed() >= Duration::from_millis(50) || p >= 1.0 {
            last = Instant::now();
            let _ = weak.upgrade_in_event_loop(move |ui| ui.set_progress(p));
        }
    }
}

pub(super) fn audio_error_text(e: &AudioError) -> (i32, String) {
    match e {
        AudioError::Cancelled => (WARN, "Cancelled.".to_string()),
        other => (ERROR, other.to_string()),
    }
}

pub(super) fn analysis_error_text(e: &AnalysisError, label: impl Fn(usize) -> String) -> String {
    match e {
        AnalysisError::SpeakerNotDetected { channel } => format!(
            "No sweep was heard from {}. Check that it is connected, switched on and loud enough, \
             and that the right output device is selected.",
            label(*channel)
        ),
        other => format!("Measurement failed: {other}."),
    }
}

/// Measure: honours the walk-away countdown (when set and not in `--demo` autorun), then
/// launches the measurement worker.
pub(super) fn start_measure(ui: &AppWindow, shared: &Shared, repeat: bool) {
    start_measure_with(ui, shared, repeat, false);
}

pub(super) fn start_measure_with(ui: &AppWindow, shared: &Shared, repeat: bool, force_full: bool) {
    let repeat_pos = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.noise_playing || st.reanalysing || st.countdown.is_some() {
            return;
        }
        let rpos = if repeat {
            let Some(sel) = st.selected.filter(|&s| s < st.positions.len() && !st.positions[s].hidden) else {
                return;
            };
            Some(sel)
        } else {
            None
        };
        let secs = st.settings.countdown_s();
        if secs > 0 && st.autorun == 0 {
            st.countdown = Some(PendingCountdown {
                deadline: Instant::now() + Duration::from_secs(secs as u64),
                repeat,
                repeat_pos: rpos,
                force_full,
            });
            ui.set_countdown_remaining(secs as i32);
            set_status(ui, INFO, format!("Starting in {secs} s… step back and keep quiet (Space/Esc to cancel)."));
            return;
        }
        rpos
    };
    launch_measure_target(ui, shared, repeat, repeat_pos, force_full);
}

/// Launch the measurement immediately: the next mic point of a running sequence, a repeat of the
/// selected position (`repeat`), or a new position (with fast chirp-anchored sweeps when tuning
/// one stereo speaker or fast-tail sweeps on Positions 2+).
pub(super) fn launch_measure_target(
    ui: &AppWindow,
    shared: &Shared,
    repeat: bool,
    repeat_pos: Option<usize>,
    force_full: bool,
) {
    let Some(prep) = prepare_measure(ui, shared, repeat, repeat_pos, force_full) else { return };
    let PreparedMeasure { job, plan, kind, template, run_mode, cal, opts } = prep;
    ui.set_measuring(true);
    let what = match (&run_mode, kind) {
        (StereoRunMode::SingleAnchored { moved_ch, anchor_ch, .. }, _) => {
            let st = shared.lock().unwrap();
            format!("{} (fast sweep, anchored on {})", st.role(*moved_ch).name(), st.role(*anchor_ch).short())
        }
        (StereoRunMode::SeparatePass1 { .. }, _) => "Step 1/2 (mains only, sub off)".to_string(),
        (StereoRunMode::SeparatePass2 { reused_baseline: false, .. }, _) => "Step 2/2 (mains + subwoofer)".to_string(),
        (StereoRunMode::SeparatePass2 { reused_baseline: true, .. }, _) => "subwoofer move (mains + sub)".to_string(),
        (_, Kind::NewPosition) => {
            format!("{} speaker{}", job.speakers.len(), if job.speakers.len() == 1 { "" } else { "s" })
        }
        (_, Kind::Repeat { .. }) => "the same position again".to_string(),
        (_, Kind::Point { point, .. }) => format!("mic point {}", point.label),
    };
    set_status(ui, INFO, format!("Measuring {what}… keep the room quiet (about {:.0} s).", plan.duration_s() + 1.5));
    let weak = ui.as_weak();
    let shared = shared.clone();

    run_measure_worker(weak, shared, job, plan, kind, template, run_mode, cal, opts);
}

struct PreparedMeasure {
    job: Job,
    plan: MeasurementPlan,
    kind: Kind,
    template: Option<crate::session::TakeData>,
    run_mode: StereoRunMode,
    cal: Option<sph_core::calibration::Calibration>,
    opts: crate::model::Options,
}

fn prepare_measure(
    ui: &AppWindow,
    shared: &Shared,
    repeat: bool,
    repeat_pos: Option<usize>,
    force_full: bool,
) -> Option<PreparedMeasure> {
    let mut st = shared.lock().unwrap();
    if st.noise_playing || st.reanalysing {
        return None;
    }
    if st.pending_mains.is_some() {
        return prepare_pending_pass2(ui, &mut st);
    }
    prepare_standard_measure(ui, &mut st, repeat, repeat_pos, force_full)
}

fn prepare_pending_pass2(ui: &AppWindow, st: &mut State) -> Option<PreparedMeasure> {
    let pending = st.pending_mains.as_ref()?;
    let in_id = st.inputs.get(st.input).map(|d| d.id.as_str()).unwrap_or("");
    let sweep = st.settings.plan_settings().sweep;
    let compatible = pending.output_id == st.output_id()
        && pending.input_id == in_id
        && (pending.level_dbfs - st.settings.level_dbfs).abs() <= 0.05
        && pending
            .sweep_band_hz
            .is_none_or(|(lo, hi)| (lo - sweep.f_start).abs() <= 0.5 && (hi - sweep.f_end).abs() <= 0.5);
    if !compatible {
        st.pending_mains = None;
        push_speakers(ui, st);
        set_status(ui, WARN, "Audio devices, level, or sweep range changed since Step 1; start Step 1/2 again.");
        return None;
    }
    let pending_rate = pending.sample_rate;
    let kind = pending.kind;
    let template = pending.template.clone();
    let left_ch = pending.left_ch;
    let right_ch = pending.right_ch;
    let sub_ch = pending.sub_ch;
    let mains_measurement = pending.mains_measurement.clone();
    let mains_notes = pending.mains_notes.clone();
    let ref_distance_m = pending.ref_distance_m;
    let moved = pending.moved.clone();
    let geometry_demo = pending.geometry_demo.clone();
    let mut job = prepare_job(ui, st)?;
    if job.sample_rate != pending_rate {
        st.pending_mains = None;
        finish_job(ui, st);
        push_speakers(ui, st);
        set_status(ui, WARN, "Sample rate changed since Step 1; start Step 1/2 again.");
        return None;
    }
    job.speakers = mains_measurement.speakers.iter().map(|s| s.channel).collect();
    if st.is_demo_stereo_sub() {
        sph_audio::demo::set_shared_sub_muted(false);
    }
    let settings = st.settings.plan_settings();
    match MeasurementPlan::new(job.sample_rate, &job.speakers, &settings) {
        Ok(plan) => Some(PreparedMeasure {
            job,
            plan,
            kind,
            template,
            run_mode: StereoRunMode::SeparatePass2 {
                mains_measurement: Box::new(mains_measurement),
                mains_notes,
                left_ch,
                right_ch,
                sub_ch,
                reused_baseline: false,
                ref_distance_m,
                moved,
                geometry_demo: geometry_demo.map(Box::new),
            },
            cal: st.calibration.clone(),
            opts: st.options(),
        }),
        Err(e) => {
            finish_job(ui, st);
            set_status(ui, ERROR, e.to_string());
            None
        }
    }
}

fn prepare_standard_measure(
    ui: &AppWindow,
    st: &mut State,
    repeat: bool,
    repeat_pos: Option<usize>,
    force_full: bool,
) -> Option<PreparedMeasure> {
    let kind = match (&st.sequence, repeat) {
        (Some(seq), _) => match seq.current() {
            Some(p) => Kind::Point { position: seq.position, point: *p },
            None => {
                st.sequence = None;
                Kind::NewPosition
            }
        },
        (None, true) => {
            let s = repeat_pos.or(st.selected).filter(|&s| s < st.positions.len() && !st.positions[s].hidden)?;
            Kind::Repeat { position: s, point: st.positions[s].main().data.point }
        }
        (None, false) => Kind::NewPosition,
    };
    // A repeat or another point re-measures exactly the speakers of that position.
    let template = match kind {
        Kind::Repeat { position, .. } | Kind::Point { position, .. } => {
            Some(st.positions[position].main().data.clone())
        }
        Kind::NewPosition => None,
    };
    let reuse_baseline = matches!(kind, Kind::NewPosition) && st.can_reuse_mains_baseline();
    let stereo_mode = match &template {
        Some(t) => t.stereo_sub,
        None => st.stereo_sub_mode(),
    };
    let stereo_pair = match &template {
        Some(t) if t.stereo_sub == StereoSubKind::Separated => {
            let l = t.roles.iter().position(|r| *r == Role::Left);
            let r = t.roles.iter().position(|r| *r == Role::Right);
            l.zip(r)
        }
        _ => st.stereo_pair_channels(),
    };
    let has_active_positions = st.positions.iter().any(|p| !p.hidden);
    let single_anchor = if matches!(kind, Kind::NewPosition) && !force_full && stereo_mode == StereoSubKind::None {
        st.stereo_tune_channels().and_then(|(moved_ch, anchor_ch)| {
            st.single_anchor_baseline(moved_ch, anchor_ch).cloned().map(|b| (moved_ch, anchor_ch, b))
        })
    } else {
        None
    };
    let mut job = prepare_job(ui, st)?;
    if let Some(t) = &template {
        let order: Vec<usize> = t
            .measurement
            .speakers
            .iter()
            .map(|s| s.channel)
            .filter(|&c| !(t.stereo_sub == StereoSubKind::Separated && t.roles.get(c) == Some(&Role::Sub)))
            .collect();
        if order.is_empty() || order.iter().any(|c| *c >= job.channel_count) {
            finish_job(ui, st);
            set_status(ui, ERROR, "That position used channels this output device does not have.");
            return None;
        }
        job.speakers = order;
    }
    // Check sample-rate compatibility for cached baselines and chirp-anchored splicing.
    let reuse_baseline = reuse_baseline && st.mains_baseline.as_ref().is_some_and(|b| b.sample_rate == job.sample_rate);
    let single_anchor = single_anchor.filter(|(_, _, b)| (b.fs - job.sample_rate as f64).abs() <= 1.0);
    // The demo room follows what the user says.
    if st.is_demo() {
        match kind {
            Kind::NewPosition => {
                let mut moved: Vec<usize> =
                    if let Some((m, _, _)) = &single_anchor { vec![*m] } else { st.moved.iter().copied().collect() };
                if moved.is_empty() && st.autorun > 0 && !st.positions.is_empty() {
                    // `--demo`: move one speaker per run, in turn.
                    let en = st.enabled_channels();
                    moved = vec![en[st.positions.len() % en.len()]];
                    st.moved = moved.iter().copied().collect();
                }
                if !st.positions.is_empty() {
                    sph_audio::demo::move_speakers(&moved);
                }
                sph_audio::demo::set_mic_offset(0.0, 0.0);
            }
            Kind::Repeat { point, .. } => {
                let p = mic_pattern(5, st.settings.mic_spacing_m());
                let p = p.get(point).copied().unwrap_or(p[0]);
                sph_audio::demo::set_mic_offset(p.dx_m, p.dy_m);
            }
            Kind::Point { point, .. } => sph_audio::demo::set_mic_offset(point.dx_m, point.dy_m),
        }
    }
    let settings = st.settings.plan_settings();
    let (run_mode, plan_res) = if let Some((moved_ch, anchor_ch, baseline)) = single_anchor {
        if st.is_demo_stereo_sub() {
            sph_audio::demo::set_shared_sub_muted(false);
        }
        let plan_res = MeasurementPlan::single_anchored(job.sample_rate, moved_ch, anchor_ch, &settings);
        (StereoRunMode::SingleAnchored { baseline: Box::new(baseline), moved_ch, anchor_ch }, plan_res)
    } else if stereo_mode == StereoSubKind::Separated {
        let Some((left_ch, right_ch)) = stereo_pair else {
            finish_job(ui, st);
            set_status(ui, ERROR, "Separate stereo 2.1 requires both Left and Right speakers enabled.");
            return None;
        };
        let sub_ch = job.channel_count;
        let mode = if reuse_baseline {
            let b = st.mains_baseline.as_ref().expect("checked above");
            if st.is_demo_stereo_sub() {
                sph_audio::demo::set_shared_sub_muted(false);
            }
            StereoRunMode::SeparatePass2 {
                mains_measurement: Box::new(b.measurement.clone()),
                mains_notes: Vec::new(),
                left_ch,
                right_ch,
                sub_ch,
                reused_baseline: true,
                ref_distance_m: parse_ref_distance(&st.settings.ref_distance),
                moved: (!st.positions.is_empty() && !st.moved.is_empty()).then(|| st.moved.iter().copied().collect()),
                geometry_demo: None,
            }
        } else {
            if st.is_demo_stereo_sub() {
                sph_audio::demo::set_shared_sub_muted(true);
            }
            StereoRunMode::SeparatePass1 { left_ch, right_ch, sub_ch }
        };
        (mode, MeasurementPlan::new(job.sample_rate, &job.speakers, &settings))
    } else {
        if st.is_demo_stereo_sub() {
            sph_audio::demo::set_shared_sub_muted(false);
        }
        // Position 1 and Repeats run the full double-REF baseline (for within-run noise);
        // subsequent positions use `fast_tail` (~3.3 s faster, identical full-range captures).
        let use_fast_tail =
            has_active_positions && !force_full && !matches!(kind, Kind::Repeat { .. }) && job.speakers.len() >= 2;
        let plan_res = if use_fast_tail {
            MeasurementPlan::fast_tail(job.sample_rate, &job.speakers, &settings)
        } else {
            MeasurementPlan::new(job.sample_rate, &job.speakers, &settings)
        };
        (StereoRunMode::Normal { stereo_sub: stereo_mode }, plan_res)
    };
    match plan_res {
        Ok(plan) => Some(PreparedMeasure {
            job,
            plan,
            kind,
            template,
            run_mode,
            cal: st.calibration.clone(),
            opts: st.options(),
        }),
        Err(e) => {
            if st.is_demo_stereo_sub() {
                sph_audio::demo::set_shared_sub_muted(false);
            }
            finish_job(ui, st);
            set_status(ui, ERROR, e.to_string());
            None
        }
    }
}
