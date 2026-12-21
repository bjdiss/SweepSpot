//! Equalisation (EQ) tab controller: bridges `EqStudio` Slint state with the SOTA DSP engine
//! (`sph_core::eq`) running on a background worker thread, synced with Room Planner & Measure.

mod callbacks;
mod export_ui;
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

pub(crate) use export_ui::snapshot_data;
use position_select::{
    build_source_info, push_source_info, resolve_measured_pos_id, MeasureSnapshot, MeasuredSelectMode,
};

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
    pub(super) cfg: EqConfig,
    /// Last app-wide preference-curve shelf (dB) synced from `State::settings`.
    last_synced_settings_shelf: i32,
    pub(super) input: Option<Arc<EqInput>>,
    pub(super) result: Option<EqResult>,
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

pub(super) fn matching_peq_band_preset(max_filters: i32) -> i32 {
    match max_filters {
        3 => 0,
        5 => 1,
        7 => 2,
        10 => 3,
        _ => -1,
    }
}

fn push_target_to_ui(ui: &AppWindow, target: TargetCurve) {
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
            cfg,
            last_synced_settings_shelf: shelf,
            input: None,
            result: None,
            range_index: 0,
            bottom_tab: 0,
            show_before: true,
            show_target: true,
            show_filter_curve: true,
            bypass: false,
            applied_filter_ids: HashSet::new(),
            highlighted_filter_id: -1,
            undo_reset: None,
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

    pub(super) fn sync_positions_and_input(&mut self, ui: &AppWindow, st: &State) {
        let studio = ui.global::<EqStudio>();
        let snap = MeasureSnapshot::from_state(st);
        let has_measured = !snap.active.is_empty();

        if has_measured {
            self.measured_pos_id = resolve_measured_pos_id(&snap, self.measured_select_mode, self.measured_pos_id);
        } else {
            self.measured_pos_id = None;
            if self.source_mode == 1 {
                self.source_mode = 0;
                studio.set_source_mode(0);
            }
        }

        let built = if self.source_mode == 1 && has_measured {
            self.measured_pos_id.and_then(|pos_id| build_measured_input(st, pos_id))
        } else {
            let layout = crate::planner_view::current_layout();
            input_from_planner_layout(&layout, 48_000.0)
        };

        let planner_name = (self.source_mode == 0).then(|| built.as_ref().map(|b| b.source_name.as_str())).flatten();
        let info =
            build_source_info(&snap, self.source_mode, self.measured_select_mode, self.measured_pos_id, planner_name);
        push_source_info(ui, &info);

        if let Some(ref inp) = built {
            if inp.fs.is_finite() && inp.fs > 10.0 {
                self.cfg.sample_rate = inp.fs;
            }
            self.cfg.art_excluded_channels.retain(|ch| inp.channels.iter().any(|c| c.channel == *ch));
        }
        self.input = built.map(Arc::new);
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
            (Some(inp), Some(res)) => push::push_result(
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
            ),
            _ => push::push_empty(ui),
        }
    }

    pub(super) fn spawn_optimize(&mut self, ui: &AppWindow) {
        let Some(input) = self.input.clone() else {
            self.generation = self.generation.wrapping_add(1);
            self.result = None;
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
        let cfg = self.cfg.clone();
        let studio = ui.global::<EqStudio>();
        studio.set_busy(true);
        studio.set_status_kind(0);
        studio.set_status_text(SharedString::from(format!("Running {}…", cfg.mode.label())));

        let weak: Weak<AppWindow> = ui.as_weak();
        std::thread::spawn(move || {
            let result = optimize_eq(&input, &cfg);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                with_active(|ctrl_rc| {
                    let mut ctrl = ctrl_rc.borrow_mut();
                    if ctrl.generation != gen {
                        return;
                    }
                    ctrl.bypass = false;
                    ctrl.applied_filter_ids.clear();
                    ctrl.highlighted_filter_id = -1;
                    ctrl.cfg.schroeder_hz = result.config.schroeder_hz;
                    ctrl.cfg.sample_rate = result.config.sample_rate;
                    ctrl.result = Some(result);
                    let studio = ui.global::<EqStudio>();
                    studio.set_busy(false);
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
    let ao = opts.assess_for_position(pos);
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
    EqHandle { _ctrl: ctrl }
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

pub fn on_tab_entered(ui: &AppWindow, prev_mode: i32) {
    with_active(|ctrl_rc| {
        let mut ctrl = ctrl_rc.borrow_mut();
        let st_shared = ctrl.shared.clone();
        let st = st_shared.lock().unwrap();
        let has_measured = !view::active_indices(&st).is_empty();
        if prev_mode == 1 && has_measured {
            ctrl.source_mode = 1;
            ui.global::<EqStudio>().set_source_mode(1);
        } else if prev_mode == 0 {
            ctrl.source_mode = 0;
            ui.global::<EqStudio>().set_source_mode(0);
        }
        ctrl.sync_preference_from_settings(ui, st.settings.bass_shelf_db);
        ctrl.sync_positions_and_input(ui, &st);
        drop(st);
        ctrl.sync_cfg_from_ui(ui);
        ctrl.spawn_optimize(ui);
    });
}

pub fn refresh_with_state(ui: &AppWindow, st: &State) {
    if ui.get_app_mode() != 3 {
        return;
    }
    with_active(|ctrl_rc| {
        let mut ctrl = ctrl_rc.borrow_mut();
        let prev_pos = ctrl.measured_pos_id;
        let prev_source = ctrl.source_mode;
        ctrl.sync_positions_and_input(ui, st);
        let pos_changed =
            ctrl.source_mode == 1 && (ctrl.measured_pos_id != prev_pos || prev_source != ctrl.source_mode);
        if pos_changed {
            ctrl.spawn_optimize(ui);
            return;
        }
        if ctrl.input.is_none() {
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
}

/// Restore the EQ filters and channel trims captured right before the last Clear action.
pub(crate) fn undo_last_reset(ui: &AppWindow) -> bool {
    let mut restored = false;
    with_active(|ctrl_rc| {
        let mut ctrl = ctrl_rc.borrow_mut();
        let Some(snap) = ctrl.undo_reset.take() else { return };
        ctrl.result = Some(snap.result);
        ctrl.applied_filter_ids = snap.applied_filter_ids;
        ctrl.bypass = snap.bypass;
        ctrl.highlighted_filter_id = snap.highlighted_filter_id;
        let studio = ui.global::<EqStudio>();
        studio.set_bypass(snap.bypass);
        studio.set_highlighted_filter_id(snap.highlighted_filter_id);
        ctrl.redraw(ui);
        restored = true;
    });
    restored
}

#[cfg(test)]
mod tests {
    use super::{matching_peq_band_preset, matching_target_preset};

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
