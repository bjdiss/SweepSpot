//! Background measurement execution thread and UI completion handler.

use super::*;
use crate::model::{Options, Take};
use crate::session::{TakeData, TakeKind};
use crate::view;
use crate::AppWindow;
use slint::Weak;
use sph_audio::media;
use sph_audio::RunOptions;
use sph_core::analysis::{analyze, AnalysisSettings, Measurement};
use sph_core::calibration::Calibration;
use sph_core::linking::{splice_anchored, SpliceError};
use sph_core::plan::MeasurementPlan;
use sph_core::stereo_sub::{extract_stereo_sub, SeparateSubError, StereoSubKind};
use std::sync::Arc;

#[allow(clippy::too_many_arguments)]
pub(super) fn run_measure_worker(
    weak: Weak<AppWindow>,
    shared: Shared,
    job: Job,
    plan: MeasurementPlan,
    kind: Kind,
    template: Option<TakeData>,
    run_mode: StereoRunMode,
    cal: Option<Calibration>,
    opts: Options,
) {
    std::thread::spawn(move || {
        let paused = job.pause_media.then(media::pause_others);
        if let Some(p) = paused.as_ref().filter(|p| !p.is_empty()) {
            let names = p.names().join(", ");
            let _ = weak.upgrade_in_event_loop(move |ui| {
                set_status(&ui, INFO, format!("Paused {names} for the measurement. Measuring…"))
            });
        }
        let program = Arc::new(plan.program());
        let mut progress = progress_reporter(weak.clone());
        let options = RunOptions { meter: Some(job.meter.clone()), demo_realtime: false };
        let geometry_demo =
            sph_audio::is_demo_id(&job.output_id).then(|| sph_audio::demo::geometry_for(&job.output_id));
        let run_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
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
                let _ = weak.upgrade_in_event_loop(|ui| set_status(&ui, INFO, "Analyzing…"));
                let mut notes = Vec::new();
                if cap.overflowed {
                    notes.push("Some audio was lost while recording (computer too busy).".to_string());
                }
                if cap.xruns > 0 {
                    notes.push(format!("{} audio dropout(s) occurred; consider measuring again.", cap.xruns));
                }
                let n = job.channel_count;
                analyze(&cap.samples, cap.input_rate, &plan, &AnalysisSettings::default())
                    .map(|m| (m, notes))
                    .map_err(|e| (ERROR, analysis_error_text(&e, |c| sph_core::channels::channel_label(c, n))))
            })
        }));
        let result: Result<(Measurement, Vec<String>), (i32, String)> = match run_result {
            Ok(r) => r,
            Err(_) => Err((ERROR, "Measurement worker encountered an internal error.".to_string())),
        };
        if job.output_id == sph_audio::DEMO_STEREO_SUB_ID {
            sph_audio::demo::set_shared_sub_muted(false);
        }
        let paused_cell = std::sync::Arc::new(std::sync::Mutex::new(paused));
        let paused_ui = paused_cell.clone();
        let posted = weak.upgrade_in_event_loop(move |ui| {
            let p = paused_ui.lock().ok().and_then(|mut g| g.take());
            finish_measure_on_ui(ui, shared, job, kind, template, run_mode, cal, opts, p, geometry_demo, result);
        });
        if posted.is_err() {
            if let Some(p) = paused_cell.lock().ok().and_then(|mut g| g.take()) {
                let _ = p.resume();
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn finish_measure_on_ui(
    ui: AppWindow,
    shared: Shared,
    job: Job,
    kind: Kind,
    template: Option<TakeData>,
    run_mode: StereoRunMode,
    cal: Option<Calibration>,
    opts: Options,
    paused: Option<sph_audio::media::PausedMedia>,
    geometry_demo: Option<sph_core::room::Geometry>,
    result: Result<(Measurement, Vec<String>), (i32, String)>,
) {
    let mut guard = shared.lock().unwrap();
    let st: &mut State = &mut guard;
    finish_job(&ui, st);
    if let Some(p) = paused {
        match &mut st.paused {
            Some(prev) => prev.absorb(p),
            None => st.paused = Some(p),
        }
    }
    match (result, run_mode) {
        (Ok((measurement, notes)), StereoRunMode::SeparatePass1 { left_ch, right_ch, sub_ch }) => {
            let ref_distance_m = match kind {
                Kind::NewPosition => parse_ref_distance(&st.settings.ref_distance),
                _ => template.as_ref().and_then(|t| t.ref_distance_m),
            };
            let moved = match kind {
                Kind::NewPosition if !st.positions.is_empty() && !st.moved.is_empty() => {
                    Some(st.moved.iter().copied().collect())
                }
                _ => None,
            };
            st.pending_mains = Some(PendingMainsPass {
                kind,
                template,
                input_id: job.input_id.clone(),
                output_id: job.output_id.clone(),
                level_dbfs: job.level_dbfs,
                sweep_band_hz: measurement.sweep_band_hz,
                sample_rate: job.sample_rate,
                left_ch,
                right_ch,
                sub_ch,
                mains_measurement: measurement,
                mains_notes: notes,
                ref_distance_m,
                moved,
                geometry_demo,
            });
            push_speakers(&ui, st);
            let msg = if st.is_demo_stereo_sub() {
                "Step 1/2 complete (mains captured). Press Measure for Step 2/2 (subwoofer ON)."
            } else {
                "Step 1/2 complete (mains captured). Now turn the subwoofer back ON without moving the mic or speakers, and press Measure."
            };
            set_status(&ui, OK, msg);
            let again = std::mem::take(&mut st.reanalyse_again);
            drop(guard);
            if again {
                options_changed(&ui, &shared);
            }
        }
        (
            Ok((full_measurement, notes)),
            StereoRunMode::SeparatePass2 {
                mains_measurement,
                mains_notes,
                left_ch,
                right_ch,
                sub_ch,
                reused_baseline,
                ref_distance_m,
                moved,
                geometry_demo: prev_geo_demo,
            },
        ) => {
            let again = handle_separate_pass2(
                &ui,
                st,
                &job,
                kind,
                &template,
                cal.as_ref(),
                &opts,
                geometry_demo,
                full_measurement,
                notes,
                mains_measurement,
                mains_notes,
                left_ch,
                right_ch,
                sub_ch,
                reused_baseline,
                ref_distance_m,
                moved,
                prev_geo_demo,
            );
            drop(guard);
            if again {
                options_changed(&ui, &shared);
            }
            view::maybe_compute_room(&ui, &shared);
        }
        (Ok((short_measurement, notes)), StereoRunMode::SingleAnchored { baseline, moved_ch, anchor_ch }) => {
            let (again, ok) = handle_single_anchored(
                &ui,
                st,
                &job,
                kind,
                &template,
                cal.as_ref(),
                &opts,
                geometry_demo,
                short_measurement,
                notes,
                baseline,
                moved_ch,
                anchor_ch,
            );
            drop(guard);
            if again {
                options_changed(&ui, &shared);
            }
            if ok {
                view::maybe_compute_room(&ui, &shared);
            }
        }
        (Ok((measurement, notes)), StereoRunMode::Normal { stereo_sub }) => {
            let (again, run_next) = handle_normal_measure(
                &ui,
                st,
                &job,
                kind,
                &template,
                cal.as_ref(),
                &opts,
                geometry_demo,
                measurement,
                notes,
                stereo_sub,
            );
            drop(guard);
            if again {
                options_changed(&ui, &shared);
            }
            if run_next {
                schedule_measure(&ui, &shared);
            }
            view::maybe_compute_room(&ui, &shared);
        }
        (Err((kind, msg)), _) => {
            st.autorun = 0;
            if st.sequence.is_none() && st.pending_mains.is_none() {
                resume_media(st);
            }
            set_status(&ui, kind, msg);
            push_speakers(&ui, st);
            let again = std::mem::take(&mut st.reanalyse_again);
            drop(guard);
            if again {
                options_changed(&ui, &shared);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_normal_measure(
    ui: &AppWindow,
    st: &mut State,
    job: &Job,
    kind: Kind,
    template: &Option<TakeData>,
    cal: Option<&Calibration>,
    opts: &Options,
    geometry_demo: Option<sph_core::room::Geometry>,
    measurement: Measurement,
    notes: Vec<String>,
    stereo_sub: StereoSubKind,
) -> (bool, bool) {
    let data = TakeData {
        kind: match kind {
            Kind::NewPosition => TakeKind::New,
            Kind::Repeat { .. } => TakeKind::Repeat,
            Kind::Point { .. } => TakeKind::Point,
        },
        point: match kind {
            Kind::NewPosition => 0,
            Kind::Repeat { point, .. } => point,
            Kind::Point { point, .. } => point.index,
        },
        channel_count: job.channel_count,
        roles: template.as_ref().map_or_else(|| st.roles.clone(), |t| t.roles.clone()),
        moved: match kind {
            Kind::NewPosition if !st.positions.is_empty() && !st.moved.is_empty() => {
                Some(st.moved.iter().copied().collect())
            }
            _ => None,
        },
        ref_distance_m: match kind {
            Kind::NewPosition => parse_ref_distance(&st.settings.ref_distance),
            _ => template.as_ref().and_then(|t| t.ref_distance_m),
        },
        geometry: geometry_demo.or_else(|| match kind {
            Kind::NewPosition => st.geometry.clone(),
            _ => template.as_ref().and_then(|t| t.geometry.clone()),
        }),
        stereo_sub,
        stereo_sub_crossover_hz: None,
        provenance: Provenance {
            unix_time: Provenance::now(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            input_id: job.input_id.clone(),
            input_name: job.input_name.clone(),
            output_id: job.output_id.clone(),
            output_name: job.output_name.clone(),
            level_dbfs: job.level_dbfs,
            calibration: cal.map(|c| (c.fingerprint(), c.summary())),
            temperature_c: job.temperature_c,
        },
        measurement,
    };
    let mut take = Take::new(data, cal, opts);
    take.report.warnings.extend(notes);
    if st.is_demo() {
        st.geometry = take.data.geometry.clone();
    }
    add_take(ui, st, kind, take, cal, opts);
    let again = std::mem::take(&mut st.reanalyse_again);
    let next_auto = st.autorun > 0 && st.sequence.is_none();
    if next_auto {
        st.autorun = st.autorun.saturating_sub(1);
    }
    let continue_auto = (st.autorun > 0) || (st.sequence.is_some() && st.autorun > 0);
    let seq_auto = st.sequence.is_some() && st.is_demo() && st.autorun > 0;
    (again, continue_auto || seq_auto)
}

#[allow(clippy::too_many_arguments)]
fn handle_separate_pass2(
    ui: &AppWindow,
    st: &mut State,
    job: &Job,
    kind: Kind,
    template: &Option<TakeData>,
    cal: Option<&Calibration>,
    opts: &Options,
    geometry_demo: Option<sph_core::room::Geometry>,
    full_measurement: Measurement,
    mut notes: Vec<String>,
    mains_measurement: Box<Measurement>,
    mut mains_notes: Vec<String>,
    left_ch: usize,
    right_ch: usize,
    sub_ch: usize,
    reused_baseline: bool,
    ref_distance_m: Option<f64>,
    moved: Option<Vec<usize>>,
    prev_geo_demo: Option<Box<sph_core::room::Geometry>>,
) -> bool {
    match extract_stereo_sub(&mains_measurement, &full_measurement, left_ch, right_ch, sub_ch) {
        Ok(sep) => {
            st.pending_mains = None;
            let point = match kind {
                Kind::NewPosition => 0,
                Kind::Repeat { point, .. } => point,
                Kind::Point { point, .. } => point.index,
            };
            if point == 0 {
                st.mains_baseline = Some(MainsBaseline {
                    input_id: job.input_id.clone(),
                    output_id: job.output_id.clone(),
                    level_dbfs: job.level_dbfs,
                    sweep_band_hz: mains_measurement.sweep_band_hz,
                    sample_rate: job.sample_rate,
                    left_ch,
                    right_ch,
                    measurement: *mains_measurement,
                });
            }
            let mut roles = template.as_ref().map_or_else(|| st.roles.clone(), |t| t.roles.clone());
            if roles.len() <= sub_ch {
                roles.resize(sub_ch + 1, Role::Other);
            }
            roles[sub_ch] = Role::Sub;
            mains_notes.append(&mut notes);
            mains_notes.extend(sep.warnings);
            let data = TakeData {
                kind: match kind {
                    Kind::NewPosition => TakeKind::New,
                    Kind::Repeat { .. } => TakeKind::Repeat,
                    Kind::Point { .. } => TakeKind::Point,
                },
                point,
                channel_count: roles.len(),
                roles,
                moved,
                ref_distance_m,
                geometry: geometry_demo.or_else(|| prev_geo_demo.map(|g| *g)).or_else(|| match kind {
                    Kind::NewPosition => st.geometry.clone(),
                    _ => template.as_ref().and_then(|t| t.geometry.clone()),
                }),
                stereo_sub: StereoSubKind::Separated,
                stereo_sub_crossover_hz: Some(sep.estimated_crossover_hz),
                provenance: Provenance {
                    unix_time: Provenance::now(),
                    app_version: env!("CARGO_PKG_VERSION").to_string(),
                    input_id: job.input_id.clone(),
                    input_name: job.input_name.clone(),
                    output_id: job.output_id.clone(),
                    output_name: job.output_name.clone(),
                    level_dbfs: job.level_dbfs,
                    calibration: cal.map(|c| (c.fingerprint(), c.summary())),
                    temperature_c: job.temperature_c,
                },
                measurement: sep.measurement,
            };
            let mut take = Take::new(data, cal, opts);
            take.report.warnings.extend(mains_notes);
            if st.is_demo() {
                st.geometry = take.data.geometry.clone();
            }
            add_take(ui, st, kind, take, cal, opts);
        }
        Err(e) => {
            match &e {
                SeparateSubError::MainsChanged { .. } => {
                    if reused_baseline {
                        st.mains_baseline = None;
                        set_status(
                                        ui,
                                        WARN,
                                        format!(
                                            "{e} Cleared the cached mains baseline — turn the subwoofer OFF for a fresh Step 1/2 measurement."
                                        ),
                                    );
                    } else {
                        st.pending_mains = None;
                        set_status(ui, ERROR, format!("{e} Start Step 1/2 again with the subwoofer off."));
                    }
                }
                SeparateSubError::NoSubDetected => {
                    // Keep pending Step 1 (or baseline) so the user can simply switch the sub on and retry.
                    set_status(ui, WARN, e.to_string());
                }
                _ => {
                    st.pending_mains = None;
                    set_status(ui, ERROR, e.to_string());
                }
            }
            if st.sequence.is_none() && st.pending_mains.is_none() {
                resume_media(st);
            }
            push_speakers(ui, st);
        }
    }
    std::mem::take(&mut st.reanalyse_again)
}

#[allow(clippy::too_many_arguments)]
fn handle_single_anchored(
    ui: &AppWindow,
    st: &mut State,
    job: &Job,
    kind: Kind,
    _template: &Option<TakeData>,
    cal: Option<&Calibration>,
    opts: &Options,
    geometry_demo: Option<sph_core::room::Geometry>,
    raw_measurement: Measurement,
    notes: Vec<String>,
    baseline: Box<Measurement>,
    moved_ch: usize,
    anchor_ch: usize,
) -> (bool, bool) {
    match splice_anchored(&baseline, &raw_measurement, moved_ch, anchor_ch) {
        Ok(spliced) => {
            let data = TakeData {
                kind: TakeKind::New,
                point: 0,
                channel_count: job.channel_count,
                roles: st.roles.clone(),
                moved: Some(vec![moved_ch]),
                ref_distance_m: parse_ref_distance(&st.settings.ref_distance),
                geometry: geometry_demo.or_else(|| st.geometry.clone()),
                stereo_sub: StereoSubKind::None,
                stereo_sub_crossover_hz: None,
                provenance: Provenance {
                    unix_time: Provenance::now(),
                    app_version: env!("CARGO_PKG_VERSION").to_string(),
                    input_id: job.input_id.clone(),
                    input_name: job.input_name.clone(),
                    output_id: job.output_id.clone(),
                    output_name: job.output_name.clone(),
                    level_dbfs: job.level_dbfs,
                    calibration: cal.map(|c| (c.fingerprint(), c.summary())),
                    temperature_c: job.temperature_c,
                },
                measurement: spliced.measurement,
            };
            let mut take = Take::new(data, cal, opts);
            take.report.warnings.extend(notes);
            if st.is_demo() {
                st.geometry = take.data.geometry.clone();
            }
            add_take(ui, st, kind, take, cal, opts);
            (std::mem::take(&mut st.reanalyse_again), true)
        }
        Err(e) => {
            let anchor_name = st.role(anchor_ch).name();
            apply_stereo_tune(ui, st, StereoTuneMode::Both);
            resume_media(st);
            let msg = match e {
                                SpliceError::AnchorChanged { rms_db, level_diff_db } => format!(
                                    "Unmoved {anchor_name} changed ({rms_db:.1} dB shape, {level_diff_db:+.1} dB level) \
                                     — the mic, volume, or {anchor_name} probably moved. Switched back to Both speakers; \
                                     check the mic and measure again."
                                ),
                                SpliceError::IncompatibleBaseline => {
                                    "Previous position could not be reused — switched back to Both speakers; measure again."
                                        .to_string()
                                }
                            };
            set_status(ui, WARN, msg);
            (std::mem::take(&mut st.reanalyse_again), false)
        }
    }
}
