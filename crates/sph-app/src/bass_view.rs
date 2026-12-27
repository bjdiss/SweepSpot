//! Controller for the dedicated "Bass graphs" top-level tab (`ui/bass_analysis.slint`).
//!
//! Live two-way synced with Room Planner (in Planner mode) and Measure (in Measured mode) for
//! crossover frequency, filter mode, Auto-align, delay toggle, and per-subwoofer delay/phase/gain.
//! Mute/Solo (and main-speaker preview tweaks) remain view-only in Bass Graphs.

#[path = "bass_view_eval.rs"]
mod eval;
#[path = "bass_view_format.rs"]
mod fmt;

use crate::app::{model, Shared, State};
use crate::plot::{build_bass_impact, build_bass_overlay, build_bass_phase, BassOverlayOptions, ImpactPlotMode};
use crate::view;
use crate::{AppWindow, BassStudio};
use fmt::{build_overlay_caption, push_impact_plot, push_overlay_plot, push_phase_plot, push_summary_and_focused};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::bass_breakdown::{ComponentOverride, MeasuredBassContext};
use sph_core::planner::{Layout, PlannerBassContext};
use sph_core::sub_config::{parse_crossover_hz, parse_phase_deg, CrossoverFilterMode, SubTune};
use std::cell::RefCell;
use std::rc::{Rc, Weak as RcWeak};

thread_local! {
    static ACTIVE: RefCell<RcWeak<RefCell<BassController>>> = const { RefCell::new(RcWeak::new()) };
}

fn with_active(f: impl FnOnce(Rc<RefCell<BassController>>)) {
    if let Some(ctrl) = ACTIVE.with(|slot| slot.borrow().upgrade()) {
        f(ctrl);
    }
}

pub struct BassHandle {
    _ctrl: Rc<RefCell<BassController>>,
}

struct BassController {
    shared: Shared,
    /// 0 = Room planner, 1 = Measured.
    source_mode: i32,
    measured_pos_id: Option<usize>,
    measured_pos_fp: Option<u64>,
    /// 0 = 20..250 Hz, 1 = 20..500 Hz (Measured only).
    range_index: i32,
    show_target: bool,
    show_power_sum: bool,
    bottom_mode: i32,
    layout_mode: i32,
    overrides_planner: Vec<ComponentOverride>,
    overrides_measured: Vec<ComponentOverride>,
    focused_planner: Option<usize>,
    focused_measured: Option<usize>,
    last_components: Vec<(usize, bool)>,
    planner_cache: Option<(Layout, PlannerBassContext)>,
    measured_cache: Option<((usize, usize, u64), MeasuredBassContext)>,
}

impl BassController {
    fn new(shared: Shared) -> Self {
        Self {
            shared,
            source_mode: 0,
            measured_pos_id: None,
            measured_pos_fp: None,
            range_index: 0,
            show_target: true,
            show_power_sum: true,
            bottom_mode: 0,
            layout_mode: 0,
            overrides_planner: Vec::new(),
            overrides_measured: Vec::new(),
            focused_planner: None,
            focused_measured: None,
            last_components: Vec::new(),
            planner_cache: None,
            measured_cache: None,
        }
    }

    fn set_measured_pos(&mut self, st: &State, pos_id: Option<usize>) {
        let fp = pos_id.and_then(|id| st.positions.get(id)).map(crate::eq_view::position_fingerprint);
        if fp != self.measured_pos_fp {
            self.overrides_measured.clear();
            self.focused_measured = None;
            self.measured_cache = None;
        }
        self.measured_pos_id = pos_id;
        self.measured_pos_fp = fp;
    }

    fn overrides_mut(&mut self) -> &mut Vec<ComponentOverride> {
        if self.source_mode == 1 {
            &mut self.overrides_measured
        } else {
            &mut self.overrides_planner
        }
    }

    fn focused_mut(&mut self) -> &mut Option<usize> {
        if self.source_mode == 1 {
            &mut self.focused_measured
        } else {
            &mut self.focused_planner
        }
    }

    fn focused_target(&self) -> Option<(usize, usize, bool)> {
        let idx = if self.source_mode == 1 { self.focused_measured } else { self.focused_planner }?;
        let &(id, is_sub) = self.last_components.get(idx)?;
        Some((idx, id, is_sub))
    }

    fn render(&mut self, ui: &AppWindow) {
        let shared = self.shared.clone();
        let st = shared.lock().unwrap();
        self.render_with_state(ui, &st);
    }

    fn render_with_state(&mut self, ui: &AppWindow, st: &State) {
        let studio = ui.global::<BassStudio>();
        let dark = match st.settings.theme_mode {
            1 => false,
            2 => true,
            _ => ui.get_is_dark(),
        };

        let active_pos_ids = view::active_indices(st);
        let reanalysing_empty = st.reanalysing && active_pos_ids.is_empty();
        if reanalysing_empty && self.source_mode == 1 {
            // `options_changed` temporarily swaps out `st.positions` onto the worker thread; keep
            // the current measured view and selection intact until reanalysis completes.
            return;
        }
        if !reanalysing_empty {
            let active_pos_names: Vec<SharedString> =
                active_pos_ids.iter().map(|&id| SharedString::from(st.positions[id].name.clone())).collect();
            let has_measured = !active_pos_ids.is_empty();
            studio.set_has_measured(has_measured);
            studio.set_measured_positions(model(active_pos_names));

            if has_measured {
                let remapped = crate::eq_view::remap_pos_id_by_fp(
                    st,
                    &active_pos_ids,
                    self.measured_pos_id,
                    self.measured_pos_fp,
                );
                let next_id = remapped.or_else(|| {
                    st.selected
                        .filter(|id| active_pos_ids.contains(id))
                        .or_else(|| active_pos_ids.first().copied())
                });
                self.set_measured_pos(st, next_id);
                let drop_idx =
                    self.measured_pos_id.and_then(|id| active_pos_ids.iter().position(|&x| x == id)).unwrap_or(0);
                studio.set_measured_position_index(drop_idx as i32);
            } else {
                self.set_measured_pos(st, None);
                studio.set_measured_position_index(0);
            }
        }

        studio.set_source_mode(self.source_mode);
        studio.set_show_target(self.show_target);
        studio.set_show_power_sum(self.show_power_sum);
        studio.set_bottom_mode(self.bottom_mode);
        studio.set_layout_mode(self.layout_mode);
        studio.set_range_index(self.range_index);

        let evaluated = if self.source_mode == 1 {
            self.measured_pos_id.and_then(|pid| {
                eval::eval_measured(
                    st,
                    pid,
                    self.range_index,
                    &mut self.measured_cache,
                    &mut self.overrides_measured,
                    &mut self.focused_measured,
                )
            })
        } else {
            eval::eval_planner(&mut self.planner_cache, &mut self.overrides_planner, &mut self.focused_planner)
        };
        let Some(ev) = evaluated else {
            self.last_components.clear();
            self.push_empty(&studio);
            return;
        };

        let bd = &ev.bd;
        self.last_components = bd.components.iter().map(|c| (c.id, c.is_sub)).collect();

        studio.set_has_data(true);
        studio.set_has_subs(ev.has_subs);
        studio.set_can_align(ev.can_align);
        studio.set_use_aligned(ev.is_aligned);
        studio.set_show_sub_delay_toggle(ev.show_sub_delay_toggle);
        studio.set_sub_use_delay(ev.sub_use_delay);
        studio.set_xover_show_in_chain(ev.xover.show_in_chain);
        studio.set_xover_in_chain(ev.xover.in_chain);
        studio.set_xover_auto(ev.xover.auto_enabled);
        studio.set_xover_freq_hz(ev.xover.freq_hz);
        studio.set_xover_effective_hz(ev.xover.effective_hz);
        studio.set_xover_filter_mode(ev.xover.filter_mode);
        studio.set_xover_disabled(ev.xover.disabled);
        studio.set_can_zoom_500(self.source_mode == 1);
        studio.set_source_label(bd.source_label.clone().into());
        studio.set_note(bd.note.clone().unwrap_or_default().into());
        studio.set_has_overrides(bd.has_overrides);
        studio.set_active_count(bd.active_count as i32);

        let focused = if self.source_mode == 1 { self.focused_measured } else { self.focused_planner }
            .filter(|&i| i < bd.components.len());
        push_summary_and_focused(&studio, &ev, self.source_mode, focused);

        let mut overlay = build_bass_overlay(
            bd,
            &BassOverlayOptions {
                focused,
                show_target: self.show_target,
                show_power_sum: self.show_power_sum,
                show_baseline: true,
                dark,
                f_max_hz: ev.f_max_hz,
            },
        );
        crate::plot::add_rating_limit_markers(&mut overlay, (20.0, ev.f_max_hz), st.settings.rating_limits());
        push_overlay_plot(&studio, overlay, &build_overlay_caption(bd, focused));

        let impact_mode = if self.layout_mode == 1 {
            if self.bottom_mode == 1 {
                ImpactPlotMode::Interference
            } else {
                ImpactPlotMode::ComponentImpact
            }
        } else {
            ImpactPlotMode::from_index(self.bottom_mode)
        };
        let (impact, impact_caption) = build_bass_impact(bd, impact_mode, focused, ev.f_max_hz);
        push_impact_plot(&studio, impact, &impact_caption);

        let phase = build_bass_phase(bd, focused, ev.f_max_hz);
        let phase_caption = if let Some(fi) = focused {
            format!(
                "Relative phase of {} vs rest of system at the seat (±60° reinforces · >120° cancels)",
                bd.components[fi].label
            )
        } else {
            "Relative phase of each component vs the rest at the seat (±60° reinforces · >120° cancels)".to_string()
        };
        push_phase_plot(&studio, phase, &phase_caption);
    }

    fn push_empty(&self, studio: &BassStudio) {
        studio.set_has_data(false);
        studio.set_has_subs(false);
        studio.set_can_align(false);
        studio.set_show_sub_delay_toggle(false);
        studio.set_can_zoom_500(false);
        studio.set_has_overrides(false);
        studio.set_components(model(Vec::new()));
        studio.set_focused_index(-1);
        studio.set_focused_is_sub(false);
        studio.set_focused_use_continuous_phase(false);
        studio.set_note("".into());
        studio.set_source_label("".into());
        if self.source_mode == 1 {
            studio.set_empty_title("No measured positions yet".into());
            studio.set_empty_hint(
                "Run a sweep on the Measure tab to inspect real per-speaker bass summation, or switch to Room planner to explore your simulated layout.".into(),
            );
        } else {
            studio.set_empty_title("No bass speakers in Room planner".into());
            studio
                .set_empty_hint("Add speakers or subwoofers on the Room planner tab to visualize how they sum.".into());
        }
    }
}

pub fn setup(ui: &AppWindow, shared: Shared) -> BassHandle {
    let ctrl = Rc::new(RefCell::new(BassController::new(shared.clone())));
    ACTIVE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&ctrl));

    let studio = ui.global::<BassStudio>();

    macro_rules! on_bass {
        ($cb:ident, |$ui:ident, $c:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak: Weak<AppWindow> = ui.as_weak();
            let ctrl = ctrl.clone();
            studio.$cb(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                let mut $c = ctrl.borrow_mut();
                $body
                $c.render(&$ui);
            });
        }};
    }

    macro_rules! on_sync {
        ($cb:ident, |$ui:ident, $ctrl:ident, $sh:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak: Weak<AppWindow> = ui.as_weak();
            let ctrl = ctrl.clone();
            let sh = shared.clone();
            studio.$cb(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                let $ctrl = &ctrl;
                let $sh = &sh;
                $body
                if let Ok(mut c) = $ctrl.try_borrow_mut() {
                    c.measured_cache = None;
                    c.render(&$ui);
                }
            });
        }};
    }

    on_bass!(on_source_changed, |ui, c, mode: i32| {
        c.source_mode = mode.clamp(0, 1);
    });

    on_bass!(on_measured_position_changed, |ui, c, index: i32| {
        let shared = c.shared.clone();
        let st = shared.lock().unwrap();
        let ids = view::active_indices(&st);
        if let Some(&id) = ids.get(index.max(0) as usize) {
            c.set_measured_pos(&st, Some(id));
        }
    });

    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let ctrl = ctrl.clone();
        studio.on_open_source_tab(move || {
            let Some(ui) = weak.upgrade() else { return };
            let target = if ctrl.borrow().source_mode == 1 { 1 } else { 0 };
            ui.set_app_mode(target);
            ui.invoke_app_mode_changed(target);
        });
    }

    on_sync!(on_set_xover_in_chain, |ui, ctrl, sh, v: bool| {
        if ctrl.borrow().source_mode == 1 {
            crate::measure_sub::set_measure_xover_in_chain(&ui, sh, v);
        }
    });

    on_sync!(on_set_xover_auto, |ui, ctrl, sh, v: bool| {
        let mode = ctrl.borrow().source_mode;
        if mode == 1 {
            crate::measure_sub::set_measure_xover_auto(&ui, sh, v);
        } else {
            crate::planner_view::set_sub_auto_crossover(v);
        }
    });

    on_sync!(on_set_xover_hz, |ui, ctrl, sh, hz: i32| {
        let mode = ctrl.borrow().source_mode;
        if mode == 1 {
            crate::measure_sub::set_measure_xover_hz(&ui, sh, hz as f64);
        } else {
            crate::planner_view::set_sub_crossover_hz(hz as f64);
        }
    });

    on_sync!(on_set_xover_text, |ui, ctrl, sh, txt: SharedString| {
        if let Some(hz) = parse_crossover_hz(&txt) {
            let mode = ctrl.borrow().source_mode;
            if mode == 1 {
                crate::measure_sub::set_measure_xover_hz(&ui, sh, hz);
            } else {
                crate::planner_view::set_sub_crossover_hz(hz);
            }
        }
    });

    on_sync!(on_set_xover_filter_mode, |ui, ctrl, sh, idx: i32| {
        let m = CrossoverFilterMode::from_index(idx);
        let mode = ctrl.borrow().source_mode;
        if mode == 1 {
            crate::measure_sub::set_measure_xover_filter_mode(&ui, sh, m);
        } else {
            crate::planner_view::set_sub_filter_mode(m);
        }
    });

    on_sync!(on_align_toggled, |ui, ctrl, sh, aligned: bool| {
        let (mode, pos_id) = {
            let c = ctrl.borrow();
            (c.source_mode, c.measured_pos_id)
        };
        if mode == 1 {
            if let Some(pid) = pos_id {
                crate::measure_sub::set_measure_pos_auto_align(&ui, sh, pid, aligned);
            }
        } else {
            crate::planner_view::set_sub_auto_align(aligned);
        }
    });

    on_sync!(on_set_sub_use_delay, |_ui, ctrl, _sh, enabled: bool| {
        if ctrl.borrow().source_mode == 0 {
            crate::planner_view::set_sub_use_delay(enabled);
        }
    });

    on_bass!(on_range_changed, |ui, c, index: i32| {
        c.range_index = index.clamp(0, 1);
    });

    on_bass!(on_display_changed, |ui, c| {
        let s = ui.global::<BassStudio>();
        c.show_target = s.get_show_target();
        c.show_power_sum = s.get_show_power_sum();
    });

    on_bass!(on_bottom_mode_changed, |ui, c, mode: i32| {
        c.bottom_mode = mode.clamp(0, 2);
    });

    on_bass!(on_layout_mode_changed, |ui, c, mode: i32| {
        c.layout_mode = mode.clamp(0, 1);
        if c.layout_mode == 1 && c.bottom_mode == 2 {
            c.bottom_mode = 0;
        }
    });

    on_bass!(on_toggle_component, |ui, c, index: i32| {
        if let Some(o) = c.overrides_mut().get_mut(index.max(0) as usize) {
            o.enabled = !o.enabled;
        }
    });

    on_bass!(on_solo_component, |ui, c, index: i32| {
        let idx = index.max(0) as usize;
        let ovs = c.overrides_mut();
        if idx < ovs.len() {
            let already_solo = ovs[idx].enabled && ovs.iter().filter(|o| o.enabled).count() == 1;
            for (i, o) in ovs.iter_mut().enumerate() {
                o.enabled = already_solo || i == idx;
            }
        }
    });

    on_bass!(on_focus_component, |ui, c, index: i32| {
        let foc = c.focused_mut();
        if index < 0 {
            *foc = None;
        } else {
            let idx = index as usize;
            *foc = if *foc == Some(idx) { None } else { Some(idx) };
        }
    });

    connect_focused_callbacks(ui, &ctrl, &shared);

    on_bass!(on_reset_all, |ui, c| {
        for o in c.overrides_mut().iter_mut() {
            *o = ComponentOverride::default();
        }
    });

    on_bass!(on_enable_all, |ui, c| {
        for o in c.overrides_mut().iter_mut() {
            o.enabled = true;
        }
    });

    BassHandle { _ctrl: ctrl }
}

fn apply_focused_edit(
    ui: &AppWindow,
    ctrl: &Rc<RefCell<BassController>>,
    sh: &Shared,
    live: bool,
    mutate_sub: impl FnOnce(&mut SubTune),
    mutate_main: impl FnOnce(&mut ComponentOverride),
) {
    let (mode, pos_id, target) = {
        let c = ctrl.borrow();
        (c.source_mode, c.measured_pos_id, c.focused_target())
    };
    let Some((idx, id, is_sub)) = target else { return };
    if is_sub {
        if mode == 1 {
            if let Some(pid) = pos_id {
                if live {
                    crate::measure_sub::edit_measure_pos_sub_live(ui, sh, pid, id, mutate_sub);
                } else {
                    crate::measure_sub::edit_measure_pos_sub(ui, sh, pid, id, mutate_sub);
                }
            }
        } else if live {
            crate::planner_view::live_set_sub_tune(id, mutate_sub);
        } else {
            crate::planner_view::finish_set_sub_tune(id, mutate_sub);
        }
    } else if let Some(o) = ctrl.borrow_mut().overrides_mut().get_mut(idx) {
        mutate_main(o);
    }
    if let Ok(mut c) = ctrl.try_borrow_mut() {
        if !live {
            c.measured_cache = None;
        }
        c.render(ui);
    }
}

fn connect_focused_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<BassController>>, shared: &Shared) {
    let studio = ui.global::<BassStudio>();
    macro_rules! on_foc {
        ($cb:ident, |$ui:ident, $c:ident, $s:ident $(, $a:ident : $t:ty)*| $body:expr) => {{
            let (weak, ctrl, sh) = (ui.as_weak(), ctrl.clone(), shared.clone());
            studio.$cb(move |$($a: $t),*| {
                if let Some($ui) = weak.upgrade() { let ($c, $s) = (&ctrl, &sh); $body; }
            });
        }};
    }
    let qg = |v: f32| ((v as f64).clamp(-12.0, 12.0) * 2.0).round() / 2.0;
    let qd = |v: f32| ((v as f64).clamp(-15.0, 15.0) * 4.0).round() / 4.0;
    on_foc!(on_set_focused_gain_live, |ui, c, s, v: f32| {
        let g = qg(v);
        apply_focused_edit(&ui, c, s, true, |t| t.gain_db = g, |o| o.gain_db = g)
    });
    on_foc!(on_set_focused_gain, |ui, c, s, v: f32| {
        let g = qg(v);
        apply_focused_edit(&ui, c, s, false, |t| t.gain_db = g, |o| o.gain_db = g)
    });
    on_foc!(on_set_focused_delay_live, |ui, c, s, v: f32| {
        let d = qd(v);
        apply_focused_edit(&ui, c, s, true, |t| t.delay_ms = d, |o| o.delay_ms = d)
    });
    on_foc!(on_set_focused_delay, |ui, c, s, v: f32| {
        let d = qd(v);
        apply_focused_edit(&ui, c, s, false, |t| t.delay_ms = d, |o| o.delay_ms = d)
    });
    on_foc!(on_set_focused_phase_live, |ui, c, s, deg: f32| if c.borrow().source_mode == 0 {
        apply_focused_edit(&ui, c, s, true, |t| t.set_phase_deg(deg as f64), |_| {})
    });
    on_foc!(on_set_focused_phase, |ui, c, s, deg: f32| if c.borrow().source_mode == 0 {
        apply_focused_edit(&ui, c, s, false, |t| t.set_phase_deg(deg as f64), |_| {})
    });
    on_foc!(on_set_focused_phase_text, |ui, c, s, txt: SharedString| if c.borrow().source_mode == 0 {
        if let Some(d) = parse_phase_deg(&txt) {
            apply_focused_edit(&ui, c, s, false, |t| t.set_phase_deg(d), |_| {});
        }
    });
    on_foc!(on_toggle_focused_invert, |ui, c, s| {
        let p = c.borrow().source_mode == 0;
        apply_focused_edit(
            &ui,
            c,
            s,
            false,
            |t| {
                if p {
                    t.set_phase_deg(if t.effective_phase_deg() > 90.0 { 0.0 } else { 180.0 });
                } else {
                    t.invert = !t.invert;
                }
            },
            |o| o.invert = !o.invert,
        );
    });
    on_foc!(on_reset_focused, |ui, c, s| apply_focused_edit(
        &ui,
        c,
        s,
        false,
        |t| *t = SubTune::default(),
        |o| *o = ComponentOverride::default()
    ));
}

/// Synchronize the Bass & Subs view's source & measured position with the shared Tune header.
pub fn sync_source(ui: &AppWindow, source_mode: i32, measured_pos_id: Option<usize>) {
    with_active(|ctrl| {
        if let Ok(mut c) = ctrl.try_borrow_mut() {
            c.source_mode = source_mode.clamp(0, 1);
            let shared = c.shared.clone();
            let st = shared.lock().unwrap();
            c.set_measured_pos(&st, measured_pos_id);
            drop(st);
            c.measured_cache = None;
            c.planner_cache = None;
            if ui.get_app_mode() == 2 {
                c.render(ui);
            }
        }
    });
}

/// Same as [`sync_source`], reusing an already-locked [`State`] to avoid mutex re-entrancy.
pub fn sync_source_with_state(ui: &AppWindow, st: &State, source_mode: i32, measured_pos_id: Option<usize>) {
    with_active(|ctrl| {
        if let Ok(mut c) = ctrl.try_borrow_mut() {
            c.source_mode = source_mode.clamp(0, 1);
            c.set_measured_pos(st, measured_pos_id);
            c.measured_cache = None;
            c.planner_cache = None;
            if ui.get_app_mode() == 2 {
                c.render_with_state(ui, st);
            }
        }
    });
}

pub fn refresh_with_state(ui: &AppWindow, st: &State) {
    if ui.get_app_mode() != 2 {
        return;
    }
    with_active(|ctrl| {
        if let Ok(mut c) = ctrl.try_borrow_mut() {
            c.measured_cache = None;
            c.planner_cache = None;
            c.render_with_state(ui, st);
        }
    });
}

pub(crate) fn snapshot_data(st: &State) -> Option<crate::debug_snapshot::BassLiveData> {
    ACTIVE.with(|slot| {
        let ctrl = slot.borrow().upgrade()?;
        let mut c = ctrl.try_borrow_mut().ok()?;
        Some(eval::build_live_snapshot(&mut c, st))
    })
}
