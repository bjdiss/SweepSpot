//! Take insertion, live level-check noise playback, and audio signal-chain loopback check.

use super::*;
use crate::model::{link_take, Options, Position, Take};
use crate::view;
use crate::AppWindow;
use slint::ComponentHandle;
use sph_audio::media;
use sph_audio::{AudioError, RunOptions};
use sph_core::analysis::{analyze, AnalysisSettings};
use sph_core::calibration::Calibration;
use sph_core::chain::evaluate as evaluate_chain;
use sph_core::level::{noise_program, noise_program_channels};
use sph_core::plan::MeasurementPlan;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(super) fn parse_ref_distance(text: &str) -> Option<f64> {
    sph_core::units::parse_field_range(text, -1.0, 0.1, 30.0)
}

/// Put a fresh take where it belongs, link it, re-rank and tell the user what happened.
pub(super) fn add_take(
    ui: &AppWindow,
    st: &mut State,
    kind: Kind,
    mut take: Take,
    cal: Option<&Calibration>,
    opts: &Options,
) {
    let idx = match kind {
        Kind::NewPosition => {
            let prev = st
                .positions
                .iter()
                .rev()
                .filter(|p| !p.hidden)
                .find_map(|p| p.takes.iter().find(|t| t.data.point == take.data.point));
            link_take(&mut take, prev, cal, opts);
            let pos_num = st.next_position;
            let name = format!("Position {pos_num}");
            st.next_position += 1;
            let mut pos = Position::new(name, take);
            super::experiments::attach_experiment_on_new_position(ui, st, &mut pos, pos_num);
            let note = std::mem::take(&mut st.pending_note);
            pos.note = note.trim().to_string();
            ui.set_pending_note("".into());
            st.positions.push(pos);
            st.moved.clear();
            if let Some((moved_ch, _)) = st.stereo_tune_channels() {
                // Keep the sticky single-speaker tune selection in `moved` for demo / provenance.
                st.moved.insert(moved_ch);
            }
            let idx = st.positions.len() - 1;
            // After Position 1 completes, auto-collapse Setup into Compact summary so the user
            // has maximum room for iterating (can re-open anytime with one click).
            if st.positions.len() == 1 && !st.settings.setup_collapsed {
                st.settings.setup_collapsed = true;
                st.settings.save();
                ui.set_setup_collapsed(true);
            }
            let points = st.mic_points();
            st.sequence = (points.len() > 1).then_some(Sequence { position: idx, points, next: 1 });
            idx
        }
        Kind::Repeat { position, .. } => {
            let p = &mut st.positions[position];
            let first = p.takes.iter().find(|t| t.data.point == take.data.point);
            link_take(&mut take, first, cal, opts);
            p.takes.push(take);
            position
        }
        Kind::Point { position, .. } => {
            st.positions[position].takes.push(take);
            if let Some(seq) = &mut st.sequence {
                seq.next += 1;
                if seq.next >= seq.points.len() {
                    st.sequence = None;
                }
            }
            position
        }
    };
    if st.sequence.is_none() {
        resume_media(st);
        reset_demo_mic(st);
    }
    let before_best = st.ranking.ranked.as_ref().map(|r| r.leader);
    reevaluate(st);
    st.deleted_undo = None;
    super::ui_extras::dismiss_measure_toast(ui);
    st.clear_multi_select();
    st.selected = Some(idx);
    st.selection_anchor = Some(idx);
    st.room.invalidate();
    st.touch();
    view::push_all(ui, st);
    push_speakers(ui, st);
    crate::eq_view::refresh_with_state(ui, st);
    super::scroll_to_selected(ui, st);
    ui.invoke_focus_measure_shortcuts();
    set_status(ui, OK, view::measurement_summary(st, idx, kind_label(kind), before_best));
}

pub(super) fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::NewPosition => "new",
        Kind::Repeat { .. } => "repeat",
        Kind::Point { .. } => "point",
    }
}

/// Start or stop the level-check noise. While it plays, the meter shows the level at the
/// mic and a verdict; the user turns the amplifier volume until it is in the green zone.
/// In simple stereo, alternates Left ↔ Right every 2.5 s so both speakers and wiring are verified.
pub(super) fn toggle_level_check(ui: &AppWindow, shared: &Shared) {
    let (job, level, channels, status_msg) = {
        let mut st = shared.lock().unwrap();
        if st.noise_playing {
            st.cancel.store(true, Ordering::Relaxed);
            return;
        }
        if st.countdown.is_some() || st.reanalysing {
            return;
        }
        let Some(job) = prepare_job(ui, &mut st) else { return };
        // Level check invites changing amp gain and unmutes the demo sub, invalidating any
        // cached Pass-1 mains baseline.
        st.pending_mains = None;
        st.mains_baseline = None;
        if st.is_demo_stereo_sub() {
            sph_audio::demo::set_shared_sub_muted(false);
        }
        st.noise_playing = true;
        st.meter_ui.noise_peak = 0.0;
        st.meter_ui.clip = false;
        let (channels, msg) = if st.is_simple_stereo() {
            let (l, r) = st.stereo_pair_channels().unwrap_or((job.speakers[0], job.speakers[0]));
            (
                vec![l, r],
                "Playing test noise alternating Left ↔ Right. Confirm both speakers play on the right side and set your amp volume into the green zone."
                    .to_string(),
            )
        } else {
            let label = st.label(job.speakers[0]);
            (
                vec![job.speakers[0]],
                format!(
                    "Playing test noise on {label}. Turn your amplifier's volume until the meter sits in the green zone."
                ),
            )
        };
        (job, st.settings.level_dbfs, channels, msg)
    };
    ui.set_noise_playing(true);
    ui.set_level_verdict("Listening…".into());
    ui.set_level_verdict_kind(INFO);
    set_status(ui, INFO, status_msg);
    let weak = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let paused = job.pause_media.then(media::pause_others);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let program = Arc::new(if channels.len() >= 2 {
                noise_program_channels(job.sample_rate, &channels, level, NOISE_SECONDS, 2.5, 0x1E5E1)
            } else {
                noise_program(job.sample_rate, channels[0], level, NOISE_SECONDS, 0x1E5E1)
            });
            let mut progress = progress_reporter(weak.clone());
            let options = RunOptions { meter: Some(job.meter.clone()), demo_realtime: true };
            sph_audio::play_and_record_with(
                &job.input_id,
                &job.output_id,
                program,
                &mut progress,
                &job.cancel,
                &options,
            )
        }))
        .unwrap_or_else(|_| Err(AudioError::Backend("level check stopped unexpectedly".into())));
        if let Some(p) = paused {
            let _ = p.resume();
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let again = {
                let mut st = shared.lock().unwrap();
                finish_job(&ui, &mut st);
                match result {
                    Ok(_) | Err(AudioError::Cancelled) => {
                        let msg = if st.level_ok {
                            "Level set. Leave the volume where it is for all measurements, then press Measure."
                        } else {
                            "Test noise stopped."
                        };
                        set_status(&ui, if st.level_ok { OK } else { INFO }, msg);
                    }
                    Err(e) => {
                        let (kind, msg) = audio_error_text(&e);
                        ui.set_level_verdict("".into());
                        set_status(&ui, kind, msg);
                    }
                }
                std::mem::take(&mut st.reanalyse_again)
            };
            if again {
                options_changed(&ui, &shared);
            }
        });
    });
}

/// Play the reference speaker at three levels and check the chain is linear.
pub(super) fn start_chain_check(ui: &AppWindow, shared: &Shared) {
    let (job, plan, label, cal) = {
        let mut st = shared.lock().unwrap();
        if st.noise_playing || st.reanalysing || st.countdown.is_some() {
            return;
        }
        let Some(job) = prepare_job(ui, &mut st) else { return };
        let reference = job.speakers[0];
        let settings = st.settings.plan_settings();
        let plan = MeasurementPlan::chain_check(job.sample_rate, reference, &settings, &[-10.0, -20.0]);
        (job, plan, st.label(reference), st.calibration.clone())
    };
    ui.set_measuring(true);
    set_status(
        ui,
        INFO,
        format!(
            "Checking the signal chain on {label}: the same sweep at three levels (about {:.0} s)…",
            plan.duration_s() + 2.0
        ),
    );
    let weak = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let paused = job.pause_media.then(media::pause_others);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let program = Arc::new(plan.program());
            let mut progress = progress_reporter(weak.clone());
            let options = RunOptions { meter: Some(job.meter.clone()), demo_realtime: false };
            sph_audio::play_and_record_with(
                &job.input_id,
                &job.output_id,
                program,
                &mut progress,
                &job.cancel,
                &options,
            )
            .map_err(|e| audio_error_text(&e))
            .and_then(|cap| {
                analyze(&cap.samples, cap.input_rate, &plan, &AnalysisSettings::default())
                    .map_err(|e| (ERROR, format!("Chain check failed: {e}.")))
            })
            .map(|m| evaluate_chain(&m, cal.as_ref()))
        }))
        .unwrap_or_else(|_| Err((ERROR, "Chain check stopped unexpectedly.".into())));
        if let Some(p) = paused {
            let _ = p.resume();
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let again = {
                let mut st = shared.lock().unwrap();
                finish_job(&ui, &mut st);
                match result {
                    Ok(Some(report)) => {
                        let (kind, msg) = if report.ok {
                            (
                                OK,
                                "Signal chain OK: same response at every level, no compression, low distortion."
                                    .to_string(),
                            )
                        } else {
                            (
                                WARN,
                                format!(
                                    "Signal chain: {} problem(s) found, see Set the volume.",
                                    report.problems.len()
                                ),
                            )
                        };
                        st.chain = Some(report);
                        view::push_chain(&ui, &st);
                        set_status(&ui, kind, msg);
                    }
                    Ok(None) => set_status(&ui, ERROR, "Chain check: the reference speaker was not heard."),
                    Err((kind, msg)) => set_status(&ui, kind, msg),
                }
                std::mem::take(&mut st.reanalyse_again)
            };
            if again {
                options_changed(&ui, &shared);
            }
        });
    });
}
