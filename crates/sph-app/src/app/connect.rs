//! UI callback wiring for setup, devices, calibration, level checks, and view options.

use super::*;
use crate::view;
use crate::{AppWindow, MeasureUi};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::calibration::Calibration;
use sph_core::channels::Role;
use sph_core::level::spl_offset_from_reference;
use sph_core::level::Weighting;

macro_rules! on_win_shared {
    ($ui_ref:expr, $shared_ref:expr, $setter:ident, |$ui:ident, $sh:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
        let weak: Weak<AppWindow> = $ui_ref.as_weak();
        let shared = $shared_ref.clone();
        $ui_ref.$setter(move |$($arg: $ty),*| {
            let Some($ui) = weak.upgrade() else { return };
            let $sh = &shared;
            $body
        });
    }};
}

macro_rules! on_measure {
    ($ui_ref:expr, $shared_ref:expr, $setter:ident, |$ui:ident, $st:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
        let weak: Weak<AppWindow> = $ui_ref.as_weak();
        let shared = $shared_ref.clone();
        $ui_ref.global::<MeasureUi>().$setter(move |$($arg: $ty),*| {
            let Some($ui) = weak.upgrade() else { return };
            #[allow(unused_mut)]
            let mut guard = shared.lock().unwrap();
            let $st: &mut State = &mut guard;
            $body
        });
    }};
}

macro_rules! on_measure_shared {
    ($ui_ref:expr, $shared_ref:expr, $setter:ident, |$ui:ident, $sh:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
        let weak: Weak<AppWindow> = $ui_ref.as_weak();
        let shared = $shared_ref.clone();
        $ui_ref.global::<MeasureUi>().$setter(move |$($arg: $ty),*| {
            let Some($ui) = weak.upgrade() else { return };
            let $sh = &shared;
            $body
        });
    }};
}

pub(super) fn connect(ui: &AppWindow, shared: &Shared) {
    connect_window_and_setup(ui, shared);
    connect_devices_and_calibration(ui, shared);
    connect_speakers(ui, shared);
    connect_level_and_view(ui, shared);
    freq_limits::connect(ui, shared);
    connect_positions(ui, shared);
}

fn connect_window_and_setup(ui: &AppWindow, shared: &Shared) {
    on_win_shared!(ui, shared, on_theme_changed, |ui, sh, mode: i32| {
        let mode = mode.clamp(0, 2);
        let dark = match mode {
            1 => false,
            2 => true,
            _ => ui.get_is_dark(),
        };
        {
            let mut st = sh.lock().unwrap();
            st.settings.theme_mode = mode;
            st.settings.save();
            st.room.invalidate();
            view::push_room(&ui, &st);
            crate::bass_view::refresh_with_state(&ui, &st);
            crate::eq_view::refresh_with_state(&ui, &st);
        }
        crate::planner_view::refresh_theme(&ui, dark);
        crate::soundlab::refresh_theme(&ui, dark);
        view::maybe_compute_room(&ui, sh);
    });

    on_win_shared!(ui, shared, on_units_changed, |ui, sh, imperial: bool| {
        ui_extras::handle_units_changed(&ui, sh, imperial);
    });

    on_win_shared!(ui, shared, on_app_mode_changed, |ui, shared, mode: i32| {
        let mode = mode.clamp(0, 4);
        let (prev_mode, synced) = {
            let mut st = shared.lock().unwrap();
            let prev = st.settings.app_mode;
            st.settings.app_mode = mode;
            st.settings.save();
            if mode != 1 && st.countdown.take().is_some() {
                ui.set_countdown_remaining(0);
                set_status(&ui, INFO, "Countdown cancelled.");
            }
            let s = if mode == 1 && maybe_sync_planner_geometry(&mut st) {
                view::push_positions(&ui, &st);
                view::push_results(&ui, &st);
                view::push_room(&ui, &st);
                true
            } else {
                false
            };
            (prev, s)
        };
        crate::planner_view::on_app_mode_changed(&ui, mode == 0);
        crate::soundlab::on_app_mode_changed(&ui, mode == 4, Some(prev_mode));
        if mode != 3 {
            crate::eq_view::stop_audition(&ui);
        }
        setup::sync_meter_timer(&ui, shared);
        if mode == 1 {
            ui.invoke_focus_measure_shortcuts();
            if synced {
                view::maybe_compute_room(&ui, shared);
            }
        } else if mode == 2 || mode == 3 {
            crate::eq_view::on_tune_mode_entered(&ui, mode, prev_mode);
        }
    });

    on_measure!(ui, shared, on_setup_collapsed_toggled, |ui, st, collapsed: bool| {
        st.settings.setup_collapsed = collapsed;
        st.settings.save();
        ui.set_setup_collapsed(collapsed);
    });

    on_measure!(ui, shared, on_countdown_changed, |ui, st, index: i32| {
        st.settings.countdown_index = index.clamp(0, 2);
        st.settings.save();
        ui.set_countdown_index(st.settings.countdown_index);
    });

    on_measure!(ui, shared, on_advanced_results_toggled, |ui, st, show: bool| {
        st.settings.show_advanced_results = show;
        st.settings.save();
        ui.set_show_advanced_results(show);
    });

    on_measure!(ui, shared, on_stereo_tune_changed, |ui, st, index: i32| {
        apply_stereo_tune(&ui, st, StereoTuneMode::from_index(index));
    });

    on_measure_shared!(ui, shared, on_finish_stereo_tune, |ui, shared| {
        {
            let mut st = shared.lock().unwrap();
            if st.busy || st.noise_playing || st.reanalysing || st.countdown.is_some() {
                return;
            }
            apply_stereo_tune(&ui, &mut st, StereoTuneMode::Both);
        }
        start_measure_with(&ui, shared, false, true);
    });

    on_measure_shared!(ui, shared, on_verify_area, |ui, shared| {
        start_verify_area(&ui, shared);
    });

    on_measure_shared!(ui, shared, on_rank_finalists, |ui, shared| {
        rank_finalists(&ui, shared);
    });

    on_measure_shared!(ui, shared, on_next_move_action_clicked, |ui, shared, action: i32| {
        match action {
            1 => start_measure(&ui, shared, true),
            2 => start_verify_area(&ui, shared),
            3 => {
                {
                    let mut st = shared.lock().unwrap();
                    if st.busy || st.noise_playing || st.reanalysing || st.countdown.is_some() {
                        return;
                    }
                    apply_stereo_tune(&ui, &mut st, StereoTuneMode::Both);
                }
                start_measure_with(&ui, shared, false, true);
            }
            4 => {
                {
                    let mut st = shared.lock().unwrap();
                    st.settings.graph_tab = 3;
                    st.settings.save();
                    ui.set_graph_tab(3);
                    view::push_results(&ui, &st);
                }
                view::maybe_compute_room(&ui, shared);
            }
            5 => rank_finalists(&ui, shared),
            6 => {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            7 | 8 => {
                let target_mode = if action == 8 { 2 } else { 3 };
                ui.global::<crate::EqStudio>().set_source_mode(1);
                ui.set_app_mode(target_mode);
                ui.invoke_app_mode_changed(target_mode);
            }
            _ => {}
        }
    });

    on_measure!(ui, shared, on_results_split_changed, |ui, st| {
        st.settings.results_split = ui.get_results_split();
        st.settings.save();
    });
}

fn connect_devices_and_calibration(ui: &AppWindow, shared: &Shared) {
    let m = ui.global::<MeasureUi>();
    on_measure!(ui, shared, on_refresh_devices, |ui, st| {
        if st.busy || st.reanalysing || st.countdown.is_some() {
            return;
        }
        refresh_devices(&ui, st);
    });
    on_measure!(ui, shared, on_launch_demo, |ui, st| {
        if st.busy || st.reanalysing || st.countdown.is_some() {
            return;
        }
        select_demo_devices(&ui, st);
    });

    on_measure!(ui, shared, on_input_selected, |ui, st, index: i32| {
        if st.busy || st.reanalysing || st.countdown.is_some() {
            ui.set_input_index(st.input as i32);
            return;
        }
        let Ok(idx) = usize::try_from(index) else { return };
        if idx >= st.inputs.len() {
            return;
        }
        st.input = idx;
        st.pending_mains = None;
        st.mains_baseline = None;
        let is_demo = st.inputs.get(st.input).is_some_and(|d| d.is_demo());
        let out_demo = st.is_demo();
        if is_demo != out_demo {
            // Keep demo devices paired; if no real output exists, keep both on demo.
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
                ui.set_input_index(st.input as i32);
            }
            ui.set_output_index(st.output as i32);
            output_changed(&ui, st);
        }
        save_devices(st);
        reset_meter(st);
        restart_monitor(st);
        push_setup_warnings(&ui, st);
    });

    on_measure!(ui, shared, on_output_selected, |ui, st, index: i32| {
        if st.busy || st.reanalysing || st.countdown.is_some() {
            ui.set_output_index(st.output as i32);
            return;
        }
        let Ok(idx) = usize::try_from(index) else { return };
        if idx >= st.outputs.len() {
            return;
        }
        st.output = idx;
        let is_demo = st.is_demo();
        let in_demo = st.inputs.get(st.input).is_some_and(|d| d.is_demo());
        if is_demo != in_demo {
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
                    ui.set_output_index(st.output as i32);
                }
            }
            ui.set_input_index(st.input as i32);
            reset_meter(st);
            restart_monitor(st);
        }
        output_changed(&ui, st);
        save_devices(st);
        push_setup_warnings(&ui, st);
    });

    {
        let weak = ui.as_weak();
        let shared = shared.clone();
        m.on_load_calibration(move || {
            let Some(ui) = weak.upgrade() else { return };
            let shared = shared.clone();
            crate::file_dialog::pick_file(
                &ui,
                |d| {
                    d.set_title("Choose the microphone calibration file (UMIK: use the 90° file)")
                        .add_filter("Calibration file", &["txt", "cal", "frd", "csv"])
                        .add_filter("All files", &["*"])
                },
                move |ui, path| {
                    let mut st = shared.lock().unwrap();
                    if st.busy || st.reanalysing {
                        set_status(&ui, WARN, "Wait for the current run to finish before loading calibration.");
                        return;
                    }
                    match Calibration::load(&path) {
                        Ok(cal) => {
                            let spl = if cal.sens_factor_db.is_some() { " The meter now shows dB SPL." } else { "" };
                            let n = st.positions.len();
                            let rescored = if n > 0 {
                                format!(" All {n} position{} re-analysed with it.", if n == 1 { "" } else { "s" })
                            } else {
                                String::new()
                            };
                            set_status(&ui, OK, format!("Calibration loaded: {}.{spl}{rescored}", cal.summary()));
                            st.calibration = Some(cal);
                            st.settings.calibration_path = Some(path);
                            st.settings.save();
                            push_calibration(&ui, &st);
                            drop(st);
                            options_changed(&ui, &shared);
                        }
                        Err(e) => set_status(&ui, ERROR, format!("Could not use that file: {e}")),
                    }
                },
            );
        });
    }

    on_measure_shared!(ui, shared, on_clear_calibration, |ui, shared| {
        {
            let mut st = shared.lock().unwrap();
            st.calibration = None;
            st.settings.calibration_path = None;
            st.settings.save();
            push_calibration(&ui, &st);
            if !st.positions.is_empty() {
                set_status(&ui, INFO, "Calibration removed; every position is re-analysed without it.");
            }
        }
        options_changed(&ui, shared);
    });
}

fn connect_speakers(ui: &AppWindow, shared: &Shared) {
    on_measure!(ui, shared, on_speaker_toggled, |ui, st, index: i32, checked: bool| {
        if let Some(e) = st.enabled.get_mut(index.max(0) as usize) {
            *e = checked;
        }
        let id = st.output_id();
        let list = st.enabled_channels();
        st.settings.enabled_channels.insert(id, list);
        st.settings.save();
        st.pending_mains = None;
        push_speakers(&ui, st);
    });

    on_measure_shared!(ui, shared, on_stereo_sub_changed, |ui, shared, index: i32| {
        let reanalyse = {
            let mut st = shared.lock().unwrap();
            if st.busy || st.reanalysing {
                push_speakers(&ui, &st);
                return;
            }
            let kind = StereoSubKind::from_index(index);
            let id = st.output_id();
            st.settings.stereo_sub.insert(id.clone(), kind);
            st.settings.save();
            if kind != StereoSubKind::Separated {
                st.pending_mains = None;
                st.mains_baseline = None;
            }
            // Switching between None and Combined updates non-separated takes from this output
            // immediately so hints, system labels and linking re-derive without re-measuring.
            let mut changed = false;
            if matches!(kind, StereoSubKind::None | StereoSubKind::Combined) {
                for p in &mut st.positions {
                    for t in &mut p.takes {
                        if t.data.provenance.output_id == id
                            && t.data.stereo_sub != StereoSubKind::Separated
                            && t.data.stereo_sub != kind
                        {
                            t.data.stereo_sub = kind;
                            changed = true;
                        }
                    }
                }
            }
            push_speakers(&ui, &st);
            if changed {
                st.version += 1;
                st.touch();
            }
            changed
        };
        if reanalyse {
            options_changed(&ui, shared);
        }
    });

    on_measure!(ui, shared, on_cancel_stereo_sub_pass, |ui, st| {
        if st.pending_mains.take().is_some() {
            if st.is_demo_stereo_sub() {
                sph_audio::demo::set_shared_sub_muted(false);
            }
            resume_media(st);
            push_speakers(&ui, st);
            set_status(&ui, INFO, "Two-pass subwoofer measurement cancelled.");
        }
    });

    on_measure_shared!(ui, shared, on_role_changed, |ui, shared, channel: i32, role: i32| {
        let ch = channel.max(0) as usize;
        let role = Role::from_index(role);
        let mut guard = shared.lock().unwrap();
        let st: &mut State = &mut guard;
        if st.busy || st.reanalysing {
            push_speakers(&ui, st);
            return;
        }
        if ch < st.roles.len() {
            st.roles[ch] = role;
            let id = st.output_id();
            let defaults: Vec<Role> = (0..st.output_channels).map(|c| default_role(c, st.output_channels)).collect();
            let overrides: BTreeMap<usize, Role> =
                st.roles.iter().enumerate().filter(|(c, r)| **r != defaults[*c]).map(|(c, r)| (c, *r)).collect();
            st.settings.roles.insert(id.clone(), overrides);
            st.settings.save();
            st.pending_mains = None;
            st.mains_baseline = None;
            // Earlier takes through this output had the wrong role too: fix them.
            let mut changed = false;
            for p in &mut st.positions {
                for t in &mut p.takes {
                    if t.data.provenance.output_id == id && ch < t.data.roles.len() && t.data.roles[ch] != role {
                        t.data.roles[ch] = role;
                        changed = true;
                    }
                }
            }
            push_speakers(&ui, st);
            if changed {
                st.version += 1;
                st.touch();
                set_status(&ui, INFO, format!("Ch {} is now {}. Positions re-analysed.", ch + 1, role.name()));
                drop(guard);
                options_changed(&ui, shared);
            }
        }
    });

    on_measure!(ui, shared, on_set_reference, |ui, st, channel: i32| {
        let ch = channel.max(0) as usize;
        if st.role(ch).is_sub() {
            set_status(
                &ui,
                WARN,
                "A subwoofer cannot be the timing reference: its arrival time is only known roughly.",
            );
            return;
        }
        st.reference = Some(ch);
        if let Some(e) = st.enabled.get_mut(ch) {
            *e = true;
        }
        let id = st.output_id();
        st.settings.reference.insert(id.clone(), ch);
        let list = st.enabled_channels();
        st.settings.enabled_channels.insert(id, list);
        st.settings.save();
        push_speakers(&ui, st);
    });

    on_measure!(ui, shared, on_ref_distance_edited, |ui, st, text: SharedString| {
        st.settings.ref_distance = text.to_string();
        st.settings.save();
        let _ = ui;
    });

    on_measure!(ui, shared, on_ref_distance_accepted, |ui, st, text: SharedString| {
        if let Some(m) = parse_ref_distance(&text) {
            let formatted = sph_core::units::field(m);
            st.settings.ref_distance = formatted.clone();
            st.settings.save();
            ui.set_ref_distance(formatted.into());
        } else if text.trim().is_empty() {
            st.settings.ref_distance.clear();
            st.settings.save();
        }
    });
}

fn connect_level_and_view(ui: &AppWindow, shared: &Shared) {
    on_measure!(ui, shared, on_level_changed, |ui, st, value: f32| {
        st.settings.level_dbfs = value.round() as f64;
        st.settings.save();
        push_speakers(&ui, st);
    });

    on_measure!(ui, shared, on_reset_clip, |ui, st| {
        st.meter_ui.clip = false;
        st.meter_ui.hold_db = -120.0;
        ui.set_meter_clip(false);
    });

    on_measure!(ui, shared, on_weighting_changed, |ui, st, index: i32| {
        st.settings.meter_weighting = index.clamp(0, 2);
        st.settings.save();
        st.meter.set_weighting(Weighting::from_index(index));
        // Restart the slow average so the readout doesn't blend two weightings.
        st.meter_ui.spl_ms = 0.0;
        let _ = ui;
    });

    on_measure!(ui, shared, on_calibrate_spl, |ui, st, text: SharedString| {
        let Some(input) = st.inputs.get(st.input).cloned() else { return };
        if input.is_demo() {
            set_status(&ui, WARN, "The demo microphone can't be calibrated.");
            return;
        }
        let Some(reference) = sph_core::units::eval_number(&text) else {
            set_status(&ui, ERROR, "Type the reference meter's reading in dB, e.g. 42.5.");
            return;
        };
        if !(10.0..=140.0).contains(&reference) {
            set_status(&ui, ERROR, "That reading is outside 10–140 dB SPL. Check the number.");
            return;
        }
        let m = &st.meter_ui;
        if m.spl_ms <= 0.0 || m.no_data_for >= METER_INACTIVE_S {
            set_status(&ui, ERROR, "The microphone isn't delivering a signal, so there is nothing to calibrate.");
            return;
        }
        let k = spl_offset_from_reference(ms_to_db(m.spl_ms), reference);
        st.settings.spl_offsets.insert(input.id, k);
        st.settings.save();
        let w = Weighting::from_index(st.settings.meter_weighting).suffix();
        set_status(
            &ui,
            OK,
            format!("SPL calibrated: the meter now reads {reference:.1} dB({w}) here. Saved for this microphone."),
        );
    });

    on_measure!(ui, shared, on_reset_spl_calibration, |ui, st| {
        let Some(id) = st.inputs.get(st.input).map(|d| d.id.clone()) else { return };
        if st.settings.spl_offsets.remove(&id).is_some() {
            st.settings.save();
            let msg = if st.calibration.as_ref().is_some_and(|c| c.sens_factor_db.is_some()) {
                "SPL calibration removed. The meter uses the calibration file's sensitivity again."
            } else {
                "SPL calibration removed."
            };
            set_status(&ui, INFO, msg);
        }
    });

    on_measure_shared!(ui, shared, on_view_changed, |ui, shared| {
        let (rescore, shelf_changed) = {
            let mut st = shared.lock().unwrap();
            let shelf_now = ui.get_bass_shelf_index().clamp(0, 10);
            let shelf_changed = st.settings.bass_shelf_db != shelf_now;
            let rescore = st.settings.smoothing_index != ui.get_smoothing_index() || shelf_changed;
            st.settings.smoothing_index = ui.get_smoothing_index();
            st.settings.view_index = ui.get_view_index();
            st.settings.compare_mode = ui.get_compare_mode().clamp(0, 2);
            st.settings.graph_tab = ui.get_graph_tab();
            st.settings.target_mode = ui.get_target_mode();
            st.settings.bass_shelf_db = shelf_now;
            st.settings.tf_normalize = ui.get_tf_normalize();
            st.settings.tf_gd_line = ui.get_tf_gd_line();
            st.settings.save();
            if !rescore {
                view::push_positions(&ui, &st);
                view::push_results(&ui, &st);
                drop(st);
                view::maybe_compute_room(&ui, shared);
            }
            (rescore, shelf_changed.then_some(shelf_now))
        };
        if let Some(shelf) = shelf_changed {
            crate::planner_view::set_bass_shelf_db(&ui, shelf);
            crate::eq_view::set_bass_shelf_db(&ui, shelf);
        }
        if rescore {
            options_changed(&ui, shared);
        }
    });

    on_measure_shared!(ui, shared, on_analysis_changed, |ui, shared| {
        {
            let mut st = shared.lock().unwrap();
            let s = &mut st.settings;
            s.eq_plan = ui.get_eq_plan_index().clamp(0, 2);
            s.align_subs = ui.get_align_subs();
            s.include_image = ui.get_include_image();
            s.mic_points_index = ui.get_mic_points_index().clamp(0, 2);
            s.mic_spacing_index = ui.get_mic_spacing_index().clamp(0, 2);
            s.pause_media = ui.get_pause_media();
            st.settings.save();
            push_speakers(&ui, &st);
        }
        options_changed(&ui, shared);
    });

    on_measure_shared!(ui, shared, on_select_crossover, |ui, shared, index: i32| {
        if let Some(hz) = crate::settings::CROSSOVERS.get(index as usize).copied().flatten() {
            crate::measure_sub::set_measure_xover_hz(&ui, shared, hz);
        } else if index == 0 {
            crate::measure_sub::set_measure_xover_in_chain(&ui, shared, true);
        }
    });

    on_measure_shared!(ui, shared, on_temperature_edited, |ui, shared, text: SharedString| {
        let changed = {
            let mut st = shared.lock().unwrap();
            let before = st.settings.temperature_c();
            st.settings.temperature = text.to_string();
            st.settings.save();
            before != st.settings.temperature_c()
        };
        if changed {
            options_changed(&ui, shared);
        }
    });

    on_measure_shared!(ui, shared, on_temperature_accepted, |ui, shared, text: SharedString| {
        if ui_extras::handle_temperature_accepted(&ui, shared, text) {
            options_changed(&ui, shared);
        }
    });
}
