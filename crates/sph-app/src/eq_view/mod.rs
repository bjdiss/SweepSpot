//! Equalisation (EQ) tab controller: bridges `EqStudio` Slint state with the SOTA DSP engine
//! (`sph_core::eq`) running on a background worker thread, synced with Room Planner & Measure.

mod audition;
mod callbacks;
mod export_ui;
mod ir_synth;
mod live_sync;
mod position_select;
mod push;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, SharedString, Weak};

use sph_core::assess::TakeInput;
use sph_core::eq::{
    evaluate_eq, input_from_measured, input_from_planner_layout, optimize_eq, EqAggression, EqConfig, EqInput, EqMode,
    EqResult, EqScope, SpatialPoolMode,
};
use sph_core::preference::TargetCurve;

use crate::app::{Shared, State};
use crate::view;
use crate::{AppWindow, EqStudio};

pub(crate) use export_ui::{copy_text_to_clipboard, snapshot_data};
pub use live_sync::{apply_live_eq, export_live_eq, set_live_source};
use position_select::{
    build_source_info, push_source_info, resolve_measured_pos_id, MeasureSnapshot, MeasuredSelectMode,
};
pub(crate) use position_select::{position_fingerprint, remap_pos_id_by_fp};

thread_local! {
    static ACTIVE: RefCell<Option<std::rc::Weak<RefCell<EqController>>>> = const { RefCell::new(None) };
}

fn with_active(f: impl FnOnce(Rc<RefCell<EqController>>)) {
    if let Some(rc) = ACTIVE.with(|slot| slot.borrow().as_ref().and_then(|w| w.upgrade())) {
        f(rc);
    }
}

pub struct EqHandle {
    _ctrl: Rc<RefCell<EqController>>,
}

pub(super) struct EqController {
    pub(super) shared: Shared,
    /// 0 = Room planner, 1 = Measured.
    pub(super) source_mode: i32,
    pub(in crate::eq_view) measured_select_mode: MeasuredSelectMode,
    pub(super) measured_pos_id: Option<usize>,
    pub(super) measured_pos_fp: Option<u64>,
    pub(super) cfg: EqConfig,
    /// Last app-wide preference-curve shelf (dB) synced from `State::settings`.
    last_synced_settings_shelf: i32,
    last_planner_layout: Option<sph_core::planner::Layout>,
    pub(super) input: Option<Arc<EqInput>>,
    pub(super) result: Option<EqResult>,
    pub(super) busy: bool,
    pub(super) range_index: i32,
    pub(super) bottom_tab: i32,
    pub(super) show_before: bool,
    pub(super) show_target: bool,
    pub(super) show_filter_curve: bool,
    pub(super) bypass: bool,
    /// Filter IDs checked off by the user as entered into their phone/subwoofer app.
    pub(super) applied_filter_ids: HashSet<u32>,
    /// Currently highlighted filter ID (-1 = none), synced between PEQ cards and plot markers.
    pub(super) highlighted_filter_id: i32,
    /// Snapshot captured before clearing all filters/trims for Undo toast recovery.
    pub(super) undo_reset: Option<EqResetSnapshot>,
    /// Fingerprint of the last measured position data optimized `(pos_fp, state_version, takes)`.
    last_measured_sig: Option<(u64, u64, usize)>,
    pub(super) audition: Option<sph_audio::AuditionPlayer>,
    pub(super) audition_timer: Option<slint::Timer>,
    pub(super) audition_signal: sph_audio::AuditionSignal,
    generation: u64,
}

#[derive(Clone)]
pub(super) struct EqResetSnapshot {
    pub(super) result: EqResult,
    pub(super) applied_filter_ids: HashSet<u32>,
    pub(super) bypass: bool,
    pub(super) highlighted_filter_id: i32,
}

pub(super) fn matching_target_preset(shelf_db: f32, tilt_db_oct: f32) -> i32 {
    let near = |a: f32, b: f32| (a - b).abs() < 0.05;
    if near(shelf_db, 4.0) && near(tilt_db_oct, -0.8) {
        0
    } else if near(shelf_db, 6.0) && near(tilt_db_oct, -0.8) {
        1
    } else if near(shelf_db, 1.0) && near(tilt_db_oct, -0.4) {
        2
    } else if near(shelf_db, 8.0) && near(tilt_db_oct, -1.0) {
        3
    } else {
        -1
    }
}

pub(super) fn recommended_eq_mode(sub_count: usize) -> i32 {
    if sub_count >= 2 {
        1
    } else {
        0
    }
}

pub(super) fn matching_peq_band_preset(max_filters: i32) -> i32 {
    match max_filters {
        3 => 0,
        5 => 1,
        7 => 2,
        10 => 3,
        _ => -1,
    }
}

pub(super) fn push_target_to_ui(ui: &AppWindow, target: TargetCurve) {
    let s = ui.global::<EqStudio>();
    let shelf = target.bass_shelf_db as f32;
    let tilt = target.tilt_db_per_oct as f32;
    s.set_bass_shelf_db(shelf);
    s.set_tilt_db_oct(tilt);
    s.set_target_preset_index(matching_target_preset(shelf, tilt));
}

impl EqController {
    fn new(shared: Shared) -> Self {
        let shelf = shared.lock().unwrap().settings.bass_shelf_db.clamp(0, 10);
        let cfg = EqConfig { target: TargetCurve::harman(shelf as f64), ..EqConfig::default() };
        Self {
            shared,
            source_mode: 0,
            measured_select_mode: MeasuredSelectMode::Selected,
            measured_pos_id: None,
            measured_pos_fp: None,
            cfg,
            last_synced_settings_shelf: shelf,
            last_planner_layout: None,
            input: None,
            result: None,
            busy: false,
            range_index: 0,
            bottom_tab: 0,
            show_before: true,
            show_target: true,
            show_filter_curve: true,
            bypass: false,
            applied_filter_ids: HashSet::new(),
            highlighted_filter_id: -1,
            undo_reset: None,
            last_measured_sig: None,
            audition: None,
            audition_timer: None,
            audition_signal: sph_audio::AuditionSignal::PinkBass,
            generation: 0,
        }
    }

    fn sync_preference_from_settings(&mut self, ui: &AppWindow, shelf_db: i32) -> bool {
        let shelf = shelf_db.clamp(0, 10);
        if self.last_synced_settings_shelf == shelf {
            return false;
        }
        self.last_synced_settings_shelf = shelf;
        self.cfg.target = TargetCurve::harman(shelf as f64);
        push_target_to_ui(ui, self.cfg.target);
        true
    }

    fn is_dark(&self, ui: &AppWindow, st: &State) -> bool {
        match st.settings.theme_mode {
            1 => false,
            2 => true,
            _ => ui.get_is_dark(),
        }
    }

    pub(super) fn set_measured_pos(&mut self, st: &State, id: Option<usize>) {
        self.measured_pos_id = id;
        self.measured_pos_fp = id.and_then(|i| st.positions.get(i)).map(position_fingerprint);
    }

    pub(super) fn sync_positions_and_input(&mut self, ui: &AppWindow, st: &State) {
        let studio = ui.global::<EqStudio>();
        let snap = MeasureSnapshot::from_state(st);
        let has_measured = !snap.active.is_empty();
        if st.reanalysing && !has_measured && self.source_mode == 1 {
            return;
        }
        let prev_source = (self.source_mode, self.measured_pos_fp);

        if has_measured {
            let active_ids: Vec<usize> = snap.active.iter().map(|p| p.id).collect();
            let remapped = remap_pos_id_by_fp(st, &active_ids, self.measured_pos_id, self.measured_pos_fp);
            let resolved = resolve_measured_pos_id(&snap, self.measured_select_mode, remapped);
            self.set_measured_pos(st, resolved);
        } else {
            self.measured_pos_id = None;
            self.measured_pos_fp = None;
            if !st.reanalysing {
                self.source_mode = 0;
            }
        }
        studio.set_source_mode(self.source_mode);
        if (self.source_mode, self.measured_pos_fp) != prev_source {
            self.undo_reset = None;
            self.result = None;
        }

        let built = if self.source_mode == 1 && has_measured {
            self.measured_pos_id.and_then(|pos_id| build_measured_input(st, pos_id))
        } else {
            let layout = crate::planner_view::current_layout();
            input_from_planner_layout(&layout, 48_000.0)
        };
        if built.is_none() {
            self.result = None;
        }

        let planner_name = (self.source_mode == 0).then(|| built.as_ref().map(|b| b.source_name.as_str())).flatten();
        let info =
            build_source_info(&snap, self.source_mode, self.measured_select_mode, self.measured_pos_id, planner_name);
        push_source_info(ui, &info);

        let sub_count = built.as_ref().map_or(0, |b| b.channels.iter().filter(|c| c.is_sub).count());
        let has_subs = sub_count > 0;
        studio.set_has_subs(has_subs);
        studio.set_recommended_mode(recommended_eq_mode(sub_count));
        if !has_subs && self.cfg.mode == EqMode::MultiSubMso {
            self.cfg.mode = EqMode::AutoPeq;
            studio.set_mode_index(0);
            push::push_mode_description(&studio, 0);
        }

        if let Some(ref inp) = built {
            if inp.fs.is_finite() && inp.fs > 10.0 {
                self.cfg.sample_rate = inp.fs;
            }
            self.cfg.art_excluded_channels.retain(|ch| inp.channels.iter().any(|c| c.channel == *ch));
        }
        self.input = built.map(Arc::new);
        self.last_measured_sig = (self.source_mode == 1)
            .then(|| {
                let fp = self.measured_pos_fp?;
                self.measured_pos_id.and_then(|id| st.positions.get(id).map(|p| (fp, st.version, p.takes.len())))
            })
            .flatten();
    }

    pub(super) fn sync_display_from_ui(&mut self, ui: &AppWindow) {
        let s = ui.global::<EqStudio>();
        self.range_index = s.get_range_index();
        self.bottom_tab = s.get_bottom_tab();
        self.show_before = s.get_show_before();
        self.show_target = s.get_show_target();
        self.show_filter_curve = s.get_show_filter_curve();
    }

    pub(super) fn sync_cfg_from_ui(&mut self, ui: &AppWindow) {
        let s = ui.global::<EqStudio>();
        self.cfg.mode = EqMode::from_index(s.get_mode_index());
        self.cfg.scope = EqScope::from_index(s.get_scope_index());
        self.cfg.aggression = EqAggression::from_index(s.get_aggression_index());
        self.cfg.target.bass_shelf_db = s.get_bass_shelf_db() as f64;
        self.cfg.target.tilt_db_per_oct = s.get_tilt_db_oct() as f64;
        self.cfg.fdw_cycles = match s.get_fdw_index() {
            0 => 0.0,
            1 => 6.0,
            3 => 15.0,
            _ => 10.0,
        };
        self.cfg.smoothing_oct = match s.get_smoothing_index() {
            0 => 12.0,
            2 => 3.0,
            _ => 6.0,
        };
        self.cfg.spatial_mode = SpatialPoolMode::from_index(s.get_spatial_index());
        self.cfg.subsonic_hpf_hz = match s.get_hpf_index() {
            1 => 15.0,
            2 => 20.0,
            3 => 25.0,
            4 => 30.0,
            _ => 0.0,
        };
        let max_f = s.get_max_filters().clamp(1, 16);
        self.cfg.max_filters = max_f as usize;
        s.set_peq_band_preset_index(matching_peq_band_preset(max_f));
        let limit_pts = s.get_peq_point_limit().clamp(1, 16);
        self.cfg.peq_point_limit = s.get_peq_limit_mode().then_some(limit_pts as usize);
        self.cfg.max_q = (s.get_max_q() as f64).clamp(1.0, 14.0);
        self.cfg.art_ceiling_hz = match s.get_art_ceiling_index() {
            0 => 100.0,
            2 => 200.0,
            _ => 150.0,
        };
        self.cfg.art_decay_strength = match s.get_art_strength_index() {
            0 => 0.4,
            2 => 1.8,
            _ => 1.0,
        };
        self.cfg.art_headroom_db = (s.get_art_headroom_db() as f64).clamp(-6.0, 12.0);
        self.cfg.fir_taps = match s.get_fir_taps_index() {
            0 => 2048,
            2 => 8192,
            _ => 4096,
        };
        self.range_index = s.get_range_index();
        self.bottom_tab = s.get_bottom_tab();
        self.show_before = s.get_show_before();
        self.show_target = s.get_show_target();
        self.show_filter_curve = s.get_show_filter_curve();
        push::push_mode_description(&s, s.get_mode_index());
    }

    pub(super) fn redraw(&self, ui: &AppWindow) {
        let dark = {
            let st = self.shared.lock().unwrap();
            self.is_dark(ui, &st)
        };
        match (&self.input, &self.result) {
            (Some(inp), Some(res)) => {
                audition::sync_chain(self);
                push::push_result(
                    ui,
                    inp,
                    res,
                    push::PushDisplayOpts {
                        range_index: self.range_index,
                        bottom_tab: self.bottom_tab,
                        show_before: self.show_before,
                        show_target: self.show_target,
                        show_filter_curve: self.show_filter_curve,
                        bypass: self.bypass,
                        dark,
                    },
                    &self.applied_filter_ids,
                );
            }
            _ => push::push_empty(ui),
        }
    }

    pub(super) fn spawn_optimize(&mut self, ui: &AppWindow) {
        let Some(input) = self.input.clone() else {
            audition::stop(ui, self);
            self.generation = self.generation.wrapping_add(1);
            self.result = None;
            self.busy = false;
            self.bypass = false;
            self.applied_filter_ids.clear();
            self.highlighted_filter_id = -1;
            let studio = ui.global::<EqStudio>();
            studio.set_busy(false);
            studio.set_bypass(false);
            studio.set_highlighted_filter_id(-1);
            studio.set_status_kind(0);
            studio.set_status_text(SharedString::from("No input available"));
            push::push_empty(ui);
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        let gen = self.generation;
        self.undo_reset = None;
        self.busy = true;
        if self.source_mode == 0 {
            self.last_planner_layout = Some(crate::planner_view::current_layout());
        }
        let cfg = self.cfg.clone();
        let studio = ui.global::<EqStudio>();
        studio.set_busy(true);
        studio.set_status_kind(0);
        studio.set_status_text(SharedString::from(format!("Running {}…", cfg.mode.label())));

        let weak: Weak<AppWindow> = ui.as_weak();
        std::thread::spawn(move || {
            let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| optimize_eq(&input, &cfg)));
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                with_active(|ctrl_rc| {
                    let mut ctrl = ctrl_rc.borrow_mut();
                    if ctrl.generation != gen {
                        return;
                    }
                    let studio = ui.global::<EqStudio>();
                    ctrl.busy = false;
                    studio.set_busy(false);
                    let Ok(result) = worked else {
                        ctrl.result = None;
                        studio.set_status_kind(2);
                        studio.set_status_text(SharedString::from("EQ solver failed unexpectedly."));
                        push::push_empty(&ui);
                        return;
                    };
                    ctrl.bypass = false;
                    ctrl.applied_filter_ids.clear();
                    ctrl.highlighted_filter_id = -1;
                    ctrl.cfg.schroeder_hz = result.config.schroeder_hz;
                    ctrl.cfg.sample_rate = result.config.sample_rate;
                    ctrl.result = Some(result);
                    studio.set_bypass(false);
                    studio.set_highlighted_filter_id(-1);
                    studio.set_status_kind(1);
                    studio.set_status_text(SharedString::from(format!("{} ready", cfg.mode.label())));
                    ctrl.redraw(&ui);
                });
            });
        });
    }

    pub(super) fn mutate_filters(&mut self, ui: &AppWindow, f: impl FnOnce(&EqInput, &mut EqResult)) {
        let (Some(input), Some(mut res)) = (self.input.clone(), self.result.clone()) else { return };
        // Invalidate any in-flight background solve so it cannot overwrite manual edits.
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
        ui.global::<EqStudio>().set_busy(false);
        f(&input, &mut res);
        let notes = res.metrics.notes.clone();
        let eval_cfg = res.config.clone();
        let updated = evaluate_eq(&input, &eval_cfg, res.channels, res.shared_filters, res.mimo_fir, notes);
        self.result = Some(updated);
        self.redraw(ui);
    }
}

fn build_measured_input(st: &State, pos_id: usize) -> Option<EqInput> {
    let pos = st.positions.get(pos_id)?;
    if pos.takes.is_empty() {
        return None;
    }
    let takes: Vec<TakeInput<'_>> = pos.takes.iter().map(|t| t.input(st.calibration.as_ref())).collect();
    let opts = st.options();
    let mut ao = opts.assess_for_position(pos);
    if let Some(sys) = pos.eval.as_ref().and_then(|e| e.assessment.system.as_ref()) {
        if let Some(fc) = sys.effective_crossover_hz {
            ao.crossover_hz = Some(fc);
        }
        if ao.align_subs && !sys.active_subs.is_empty() {
            ao.align_subs = false;
            ao.manual_subs.clear();
            for s in &sys.active_subs {
                ao.manual_subs.insert(
                    s.channel,
                    sph_core::sub_config::SubTune {
                        delay_ms: s.delay_ms,
                        invert: s.invert,
                        phase_deg: s.phase_deg,
                        gain_db: s.gain_db,
                    },
                );
            }
        }
    }
    let schroeder = st.geometry.as_ref().map(|g| {
        let rt = crate::planner_view::current_layout().rt60_s.clamp(0.15, 1.5);
        (2000.0_f64 * (rt / g.room.volume().max(1.0)).sqrt()).clamp(80.0, 450.0)
    });
    input_from_measured(&pos.name, &takes, &ao, schroeder)
}

pub fn setup(ui: &AppWindow, shared: Shared) -> EqHandle {
    let ctrl = Rc::new(RefCell::new(EqController::new(shared)));
    ACTIVE.with(|slot| *slot.borrow_mut() = Some(Rc::downgrade(&ctrl)));
    {
        let c = ctrl.borrow();
        push_target_to_ui(ui, c.cfg.target);
        let studio = ui.global::<EqStudio>();
        studio.set_bottom_tab(c.bottom_tab);
        studio.set_peq_band_preset_index(matching_peq_band_preset(c.cfg.max_filters as i32));
        studio.set_peq_limit_mode(c.cfg.peq_point_limit.is_some());
        if let Some(lim) = c.cfg.peq_point_limit {
            studio.set_peq_point_limit(lim.clamp(1, 16) as i32);
        }
        push::push_mode_description(&studio, 0);
    }
    callbacks::connect_callbacks(ui, &ctrl);
    audition::connect_audition_callbacks(ui, &ctrl);
    EqHandle { _ctrl: ctrl }
}

/// Stop live EQ audition playback (called when switching away from EQ & DSP).
pub fn stop_audition(ui: &AppWindow) {
    with_active(|ctrl_rc| {
        if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
            audition::stop(ui, &mut ctrl);
        }
    });
}

/// Sync the Equalisation target curve's bass shelf when the user changes the preference curve
/// in Room Planner or Measure.
pub fn set_bass_shelf_db(ui: &AppWindow, shelf_db: i32) {
    with_active(|ctrl_rc| {
        let mut ctrl = ctrl_rc.borrow_mut();
        if ctrl.sync_preference_from_settings(ui, shelf_db) && ui.get_app_mode() == 3 {
            ctrl.spawn_optimize(ui);
        }
    });
}

/// Enter either Tune sub-view (`2` = Bass & Subs, `3` = EQ & DSP), keeping the shared
/// `TuneHeaderBar` source and measured position synchronized across both views.
pub fn on_tune_mode_entered(ui: &AppWindow, mode: i32, prev_mode: i32) {
    let mut synced: Option<(i32, Option<usize>)> = None;
    with_active(|ctrl_rc| {
        let mut ctrl = ctrl_rc.borrow_mut();
        let st_shared = ctrl.shared.clone();
        let st = st_shared.lock().unwrap();
        let prev_source = (ctrl.source_mode, ctrl.measured_pos_fp);
        let prev_sig = ctrl.last_measured_sig;
        let has_measured = !view::active_indices(&st).is_empty();
        if prev_mode == 1 && has_measured {
            ctrl.source_mode = 1;
            ui.global::<EqStudio>().set_source_mode(1);
        } else if prev_mode == 0 {
            ctrl.source_mode = 0;
            ui.global::<EqStudio>().set_source_mode(0);
        }
        let shelf_changed = ctrl.sync_preference_from_settings(ui, st.settings.bass_shelf_db);
        ctrl.sync_positions_and_input(ui, &st);
        synced = Some((ctrl.source_mode, ctrl.measured_pos_id));
        let source_changed = (ctrl.source_mode, ctrl.measured_pos_fp) != prev_source;
        let measured_changed = ctrl.source_mode == 1 && ctrl.last_measured_sig != prev_sig;
        drop(st);
        if mode == 3 {
            ctrl.sync_cfg_from_ui(ui);
            let planner_changed = ctrl.source_mode == 0
                && ctrl.last_planner_layout.as_ref().is_none_or(|p| *p != crate::planner_view::current_layout());
            if ctrl.result.is_none() || source_changed || measured_changed || planner_changed || shelf_changed {
                ctrl.spawn_optimize(ui);
            } else {
                ctrl.redraw(ui);
            }
        }
    });
    if let Some((src, pid)) = synced {
        crate::bass_view::sync_source(ui, src, pid);
    }
}

pub fn refresh_with_state(ui: &AppWindow, st: &State) {
    let mode = ui.get_app_mode();
    if mode != 2 && mode != 3 {
        return;
    }
    let mut bass_sync: Option<(i32, Option<usize>)> = None;
    with_active(|ctrl_rc| {
        let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() else { return };
        if st.reanalysing && view::active_indices(st).is_empty() && ctrl.source_mode == 1 {
            return;
        }
        let prev_sig = ctrl.last_measured_sig;
        let prev_source = (ctrl.source_mode, ctrl.measured_pos_fp);
        ctrl.sync_positions_and_input(ui, st);
        if mode == 2 {
            bass_sync = Some((ctrl.source_mode, ctrl.measured_pos_id));
            return;
        }
        let data_changed = (ctrl.source_mode, ctrl.measured_pos_fp) != prev_source
            || (ctrl.source_mode == 1 && ctrl.last_measured_sig != prev_sig);
        if data_changed || ctrl.input.is_none() || ctrl.result.is_none() {
            ctrl.spawn_optimize(ui);
            return;
        }
        let dark = ctrl.is_dark(ui, st);
        if let (Some(inp), Some(res)) = (&ctrl.input, &ctrl.result) {
            push::push_result(
                ui,
                inp,
                res,
                push::PushDisplayOpts {
                    range_index: ctrl.range_index,
                    bottom_tab: ctrl.bottom_tab,
                    show_before: ctrl.show_before,
                    show_target: ctrl.show_target,
                    show_filter_curve: ctrl.show_filter_curve,
                    bypass: ctrl.bypass,
                    dark,
                },
                &ctrl.applied_filter_ids,
            );
        }
    });
    if let Some((src, pid)) = bass_sync {
        crate::bass_view::sync_source_with_state(ui, st, src, pid);
    }
}

/// Refresh Tune views when the Room Planner layout is live-reloaded from disk/MCP.
pub fn refresh_planner_source(ui: &AppWindow, st: &State) {
    with_active(|ctrl_rc| {
        if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
            if ctrl.source_mode == 0 {
                ctrl.input = None;
                ctrl.result = None;
            }
        }
    });
    refresh_with_state(ui, st);
    crate::bass_view::refresh_with_state(ui, st);
}

/// Restore the EQ filters and channel trims captured right before the last Clear action.
pub(crate) fn undo_last_reset(ui: &AppWindow) -> bool {
    let mut restored = false;
    with_active(|ctrl_rc| {
        let mut ctrl = ctrl_rc.borrow_mut();
        let Some(snap) = ctrl.undo_reset.take() else { return };
        let matches_input = ctrl.input.as_ref().is_some_and(|inp| {
            inp.channels.len() == snap.result.channels.len()
                && inp.channels.iter().zip(&snap.result.channels).all(|(a, b)| a.channel == b.channel)
        });
        if !matches_input {
            return;
        }
        ctrl.generation = ctrl.generation.wrapping_add(1);
        ctrl.busy = false;
        ctrl.result = Some(snap.result);
        ctrl.applied_filter_ids = snap.applied_filter_ids;
        ctrl.bypass = snap.bypass;
        ctrl.highlighted_filter_id = snap.highlighted_filter_id;
        let studio = ui.global::<EqStudio>();
        studio.set_busy(false);
        studio.set_bypass(snap.bypass);
        studio.set_highlighted_filter_id(snap.highlighted_filter_id);
        ctrl.redraw(ui);
        restored = true;
    });
    restored
}

#[cfg(test)]
mod tests {
    use super::{matching_peq_band_preset, matching_target_preset, recommended_eq_mode};

    #[test]
    fn recommended_eq_mode_picks_mso_for_multi_sub_and_auto_peq_otherwise() {
        assert_eq!(recommended_eq_mode(0), 0);
        assert_eq!(recommended_eq_mode(1), 0);
        assert_eq!(recommended_eq_mode(2), 1);
        assert_eq!(recommended_eq_mode(4), 1);
    }

    #[test]
    fn target_preset_matching_recognizes_presets_and_custom_curves() {
        assert_eq!(matching_target_preset(4.0, -0.8), 0);
        assert_eq!(matching_target_preset(6.0, -0.8), 1);
        assert_eq!(matching_target_preset(1.0, -0.4), 2);
        assert_eq!(matching_target_preset(8.0, -1.0), 3);
        assert_eq!(matching_target_preset(0.0, -0.8), -1);
        assert_eq!(matching_target_preset(8.0, -0.8), -1);
        assert_eq!(matching_target_preset(5.5, -0.8), -1);
    }

    #[test]
    fn peq_band_preset_matching_maps_common_hardware_budgets() {
        assert_eq!(matching_peq_band_preset(3), 0);
        assert_eq!(matching_peq_band_preset(5), 1);
        assert_eq!(matching_peq_band_preset(7), 2);
        assert_eq!(matching_peq_band_preset(10), 3);
        assert_eq!(matching_peq_band_preset(12), -1);
    }
}
