//! App lifetime handle, window bootstrap, timers, and UI helper utilities.

use super::*;
use crate::view;
use crate::{AppWindow, Tip};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use sph_audio::{media, InputMeter};
use std::cell::RefCell;
use std::rc::{Rc, Weak as RcWeak};
use std::sync::{Arc, Mutex};
use std::time::Duration;

thread_local! {
    static METER_TIMER: RefCell<RcWeak<slint::Timer>> = const { RefCell::new(RcWeak::new()) };
}

pub(super) fn needs_meter_timer(app_mode: i32, noise_playing: bool, has_countdown: bool) -> bool {
    app_mode == 1 || noise_playing || has_countdown
}

/// Start the 30 Hz input-meter/countdown timer only when Measure mode (or an active
/// level-check/countdown) needs it; stop it otherwise so Room Planner idles cleanly.
pub(super) fn sync_meter_timer(ui: &AppWindow, shared: &Shared) {
    let needed = shared
        .try_lock()
        .is_ok_and(|st| needs_meter_timer(ui.get_app_mode(), st.noise_playing, st.countdown.is_some()));
    METER_TIMER.with(|slot| {
        let Some(timer) = slot.borrow().upgrade() else { return };
        if !needed {
            timer.stop();
            return;
        }
        if timer.running() {
            return;
        }
        let weak = ui.as_weak();
        let shared = shared.clone();
        let timer_weak = Rc::downgrade(&timer);
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(33), move || {
            let Some(ui) = weak.upgrade() else { return };
            let launch = if let Ok(mut st) = shared.try_lock() {
                if !needs_meter_timer(ui.get_app_mode(), st.noise_playing, st.countdown.is_some()) {
                    if let Some(t) = timer_weak.upgrade() {
                        t.stop();
                    }
                    return;
                }
                if !ui.window().is_minimized() || st.noise_playing {
                    meter_tick(&ui, &mut st);
                }
                tick_countdown(&ui, &mut st)
            } else {
                None
            };
            if let Some((repeat, repeat_pos, force_full)) = launch {
                launch_measure_target(&ui, &shared, repeat, repeat_pos, force_full);
            }
        });
    });
}

pub struct App {
    _shared: Shared,
    _meter_timer: Rc<slint::Timer>,
    _autosave_timer: slint::Timer,
}

impl App {
    pub fn shared(&self) -> Shared {
        self._shared.clone()
    }

    pub fn rating_limits(&self) -> sph_core::freq_limits::RatingFreqLimits {
        self._shared.lock().unwrap().settings.rating_limits()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let (monitor, paused) = {
            let mut st = self._shared.lock().unwrap_or_else(|e| e.into_inner());
            st.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            // Flush pending autosave (including removing autosave.sphs when the final position
            // was just deleted), but skip while `reanalysing` temporarily took `st.positions`
            // (which `options_changed` already flushed before moving them onto the worker).
            if st.autosave_due.take().is_some() && !st.reanalysing {
                autosave(&st);
            }
            (st.monitor.take(), st.paused.take())
        };
        drop(monitor);
        if let Some(p) = paused {
            let _ = p.resume();
        }
        crate::settings::flush_saves();
    }
}

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub fn set_status(ui: &AppWindow, kind: i32, text: impl Into<SharedString>) {
    ui.set_status_kind(kind);
    ui.set_status_text(text.into());
}

pub fn hide_tip(ui: &AppWindow) {
    ui.global::<Tip>().invoke_dismiss();
}

/// Create the state, load settings, discover devices and connect every callback.
/// With `demo_runs`, select the simulated devices and run that many measurements right away.
pub fn setup(ui: &AppWindow, demo_runs: Option<u32>) -> App {
    let settings = Settings::load();
    let calibration = settings.calibration_path.as_deref().and_then(|p| Calibration::load(p).ok());
    let meter = Arc::new(InputMeter::new());
    meter.set_weighting(Weighting::from_index(settings.meter_weighting));
    let state = State {
        settings,
        inputs: Vec::new(),
        outputs: Vec::new(),
        input: 0,
        output: 0,
        output_channels: 2,
        enabled: Vec::new(),
        roles: Vec::new(),
        reference: None,
        calibration,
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
        meter,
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
        demo_session: demo_runs.is_some(),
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
    let shared: Shared = Arc::new(Mutex::new(state));

    {
        let mut st = shared.lock().unwrap();
        let s = &st.settings;
        ui.set_level_db(s.level_dbfs as f32);
        ui.set_ref_distance(s.ref_distance.clone().into());
        ui.set_smoothing_index(s.smoothing_index.clamp(0, 3));
        ui.set_view_index(s.view_index.clamp(0, 1));
        let split = s.results_split;
        ui.set_results_split(if split.is_finite() { split.clamp(0.15, 0.85) } else { 0.5 });
        ui.set_compare_mode(s.compare_mode.clamp(0, 2));
        ui.set_theme_mode(s.theme_mode.clamp(0, 2));
        ui.invoke_apply_theme();
        // Before the planner is set up, so it starts in the right units.
        sph_core::units::set_imperial(s.imperial);
        ui.set_imperial(s.imperial);
        ui.global::<crate::Planner>().set_imperial(s.imperial);
        ui.set_app_mode(s.app_mode.clamp(0, 5));
        ui.set_graph_tab(s.graph_tab.clamp(0, 3));
        ui.set_target_mode(s.target_mode.clamp(0, 2));
        let shelf = s.bass_shelf_db.clamp(0, 10);
        ui.set_bass_shelf_index(shelf);
        ui.global::<crate::Planner>().set_bass_shelf_index(shelf);
        ui.set_tf_normalize(s.tf_normalize);
        ui.set_tf_gd_line(s.tf_gd_line);
        ui.set_meter_weighting(s.meter_weighting.clamp(0, 2));
        ui.set_eq_plan_index(s.eq_plan.clamp(0, 2));
        freq_limits::sync_ui(ui, &st);
        crate::measure_sub::sync_setup_props(ui, &st);
        ui.set_include_image(s.include_image);
        ui.set_mic_points_index(s.mic_points_index.clamp(0, 2));
        ui.set_mic_spacing_index(s.mic_spacing_index.clamp(0, 2));
        ui.set_temperature(s.temperature.clone().into());
        ui.set_pause_media(s.pause_media);
        ui.set_media_supported(media::supported());
        ui.set_countdown_index(s.countdown_index.clamp(0, 2));
        ui.set_setup_collapsed(s.setup_collapsed);
        ui.set_show_advanced_results(s.show_advanced_results);
        ui_extras::sync_rail_layout(ui, &st);
        ui.set_role_names(model(Role::ALL.iter().map(|r| SharedString::from(r.name())).collect()));
        refresh_devices(ui, &mut st);
        push_calibration(ui, &st);
        maybe_sync_planner_geometry(&mut st);
        view::push_all(ui, &st);
        if st.settings.app_mode == 1 {
            ui.invoke_focus_measure_shortcuts();
        }
    }
    connect(ui, &shared);
    ui_extras::connect(ui, &shared);
    command_palette::connect(ui, &shared);
    crate::measure_sub::wire_callbacks(ui, &shared);

    let meter_timer = Rc::new(slint::Timer::default());
    METER_TIMER.with(|slot| *slot.borrow_mut() = Rc::downgrade(&meter_timer));
    sync_meter_timer(ui, &shared);
    let autosave_timer = slint::Timer::default();
    {
        let shared = shared.clone();
        let weak = ui.as_weak();
        autosave_timer.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
            let Ok(mut st) = shared.try_lock() else { return };
            if st.autosave_due.is_some_and(|t| Instant::now() >= t) && !st.reanalysing {
                st.autosave_due = None;
                autosave(&st);
                if let Some(ui) = weak.upgrade() {
                    view::push_session_label(&ui, &st);
                }
            }
        });
    }

    if let Some(runs) = demo_runs {
        let mut st = shared.lock().unwrap();
        if let Some(i) = st.inputs.iter().position(|d| d.is_demo()) {
            st.input = i;
        }
        // The 5.1 demo shows everything: subwoofer alignment, roles, receiver settings.
        if let Some(o) = st
            .outputs
            .iter()
            .position(|d| d.id == sph_audio::DEMO_SURROUND_ID)
            .or_else(|| st.outputs.iter().position(|d| d.is_demo()))
        {
            st.output = o;
        }
        ui.set_input_index(st.input as i32);
        ui.set_output_index(st.output as i32);
        output_changed(ui, &mut st);
        restart_monitor(&mut st);
        st.autorun = runs;
        drop(st);
        if ui.get_app_mode() != 1 {
            ui.set_app_mode(1);
            ui.invoke_focus_measure_shortcuts();
            sync_meter_timer(ui, &shared);
        }
        if runs > 0 {
            schedule_measure(ui, &shared);
        }
    } else {
        restore_autosave(ui, &shared);
    }
    App { _shared: shared, _meter_timer: meter_timer, _autosave_timer: autosave_timer }
}

/// Start a measurement shortly, from the event loop.
pub(super) fn schedule_measure(ui: &AppWindow, shared: &Shared) {
    let weak = ui.as_weak();
    let shared = shared.clone();
    slint::Timer::single_shot(Duration::from_millis(400), move || {
        if let Some(ui) = weak.upgrade() {
            start_measure(&ui, &shared, false);
        }
    });
}
