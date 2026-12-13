//! Controller for the dedicated "Bass graphs" top-level tab (`ui/bass_analysis.slint`).
//!
//! Live two-way synced with Room Planner (in Planner mode) and Measure (in Measured mode) for
//! crossover frequency, filter mode, Auto-align, and per-subwoofer delay/polarity/gain.
//! Mute/Solo (and main-speaker preview tweaks) remain view-only in Bass Graphs.

#[path = "bass_view_format.rs"]
mod fmt;

use crate::app::{model, Shared, State};
use crate::plot::{
    build_bass_impact, build_bass_overlay, build_bass_phase, channel_color, BassOverlayOptions, ImpactPlotMode,
};
use crate::view;
use crate::{AppWindow, BassComponentItem, BassStudio};
use fmt::{
    build_component_item, build_overlay_caption, format_base_info, push_impact_plot, push_overlay_plot, push_phase_plot,
};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::assess::TakeInput;
use sph_core::bass_breakdown::{BassBreakdown, ComponentOverride, MeasuredBassContext};
use sph_core::planner::{Layout, PlannerBassContext};
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::{clamp_crossover_hz, parse_crossover_hz, CrossoverFilterMode, SubHardwareReadout, SubTune};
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

struct XoverUiState {
    show_in_chain: bool,
    in_chain: bool,
    auto_enabled: bool,
    freq_hz: i32,
    effective_hz: i32,
    filter_mode: i32,
    disabled: bool,
}

struct EvalOutput {
    bd: BassBreakdown,
    has_subs: bool,
    can_align: bool,
    is_aligned: bool,
    xover: XoverUiState,
    f_max_hz: f64,
    speed_of_sound: f64,
    sub_base_distances: Vec<(usize, f64)>,
}

struct BassController {
    shared: Shared,
    /// 0 = Room planner, 1 = Measured.
    source_mode: i32,
    measured_pos_id: Option<usize>,
    /// 0 = 20..250 Hz, 1 = 20..500 Hz (Measured only).
    range_index: i32,
    show_target: bool,
    show_power_sum: bool,
    bottom_mode: i32,
    layout_mode: i32,
    /// Per-component mute/solo (all) and preview tweaks (mains only; subs edit live source).
    overrides_planner: Vec<ComponentOverride>,
    overrides_measured: Vec<ComponentOverride>,
    focused_planner: Option<usize>,
    focused_measured: Option<usize>,
    /// Last rendered `(id, is_sub)` list for the active mode (used to route focused sub edits).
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

    fn sync_overrides_len(&mut self, n: usize) {
        let ovs = self.overrides_mut();
        if ovs.len() != n {
            *ovs = vec![ComponentOverride::default(); n];
            *self.focused_mut() = None;
        }
        let foc = self.focused_mut();
        if foc.is_some_and(|i| i >= n) {
            *foc = None;
        }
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
        let active_pos_names: Vec<SharedString> =
            active_pos_ids.iter().map(|&id| SharedString::from(st.positions[id].name.clone())).collect();
        let has_measured = !active_pos_ids.is_empty();
        studio.set_has_measured(has_measured);
        studio.set_measured_positions(model(active_pos_names));

        if has_measured {
            let valid = self.measured_pos_id.is_some_and(|id| active_pos_ids.contains(&id));
            if !valid {
                self.measured_pos_id =
                    st.selected.filter(|id| active_pos_ids.contains(id)).or_else(|| active_pos_ids.first().copied());
            }
            let drop_idx =
                self.measured_pos_id.and_then(|id| active_pos_ids.iter().position(|&x| x == id)).unwrap_or(0);
            studio.set_measured_position_index(drop_idx as i32);
        } else {
            self.measured_pos_id = None;
            studio.set_measured_position_index(0);
        }

        studio.set_source_mode(self.source_mode);
        studio.set_show_target(self.show_target);
        studio.set_show_power_sum(self.show_power_sum);
        studio.set_bottom_mode(self.bottom_mode);
        studio.set_layout_mode(self.layout_mode);
        studio.set_range_index(self.range_index);

        let evaluated = if self.source_mode == 1 { self.eval_measured(st) } else { self.eval_planner() };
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

        if bd.active_count == 0 {
            studio.set_roughness_text("—".into());
            studio.set_has_roughness_delta(false);
            studio.set_roughness_delta_text("".into());
            studio.set_roughness_delta_kind(0);
            studio.set_interference_badge("".into());
            studio.set_interference_badge_kind(0);
        } else {
            studio.set_roughness_text(format!("±{:.1} dB", bd.roughness_db).into());
            let delta = bd.roughness_db - bd.baseline_roughness_db;
            if bd.has_overrides && delta.abs() >= 0.08 {
                studio.set_has_roughness_delta(true);
                studio.set_roughness_delta_text(format!("({:+.1} dB)", delta).into());
                studio.set_roughness_delta_kind(if delta < 0.0 { 1 } else { 2 });
            } else {
                studio.set_has_roughness_delta(false);
                studio.set_roughness_delta_text("".into());
                studio.set_roughness_delta_kind(0);
            }

            if bd.active_count < 2 {
                studio.set_interference_badge("Solo component".into());
                studio.set_interference_badge_kind(0);
            } else if let Some((f, d)) = bd.worst_cancellation {
                studio.set_interference_badge(format!("Cancel {:.1} dB @ {:.0} Hz", d, f).into());
                studio.set_interference_badge_kind(if d <= -4.0 { 2 } else { 0 });
            } else {
                studio.set_interference_badge(format!("In-phase {:+.1} dB", bd.mean_interference_db).into());
                studio.set_interference_badge_kind(1);
            }
        }

        let focused = if self.source_mode == 1 { self.focused_measured } else { self.focused_planner }
            .filter(|&i| i < bd.components.len());

        let items: Vec<BassComponentItem> =
            bd.components.iter().enumerate().map(|(k, c)| build_component_item(k, c, bd, focused == Some(k))).collect();
        studio.set_components(model(items));

        if let Some(fi) = focused {
            let c = &bd.components[fi];
            studio.set_focused_index(fi as i32);
            studio.set_focused_label(c.label.clone().into());
            studio.set_focused_color(channel_color(fi));
            studio.set_focused_enabled(c.enabled);
            studio.set_focused_is_sub(c.is_sub);
            if c.is_sub {
                let base_d = ev.sub_base_distances.iter().find(|(id, _)| *id == c.id).map(|(_, d)| *d);
                let eff_fc = bd.crossover_hz.unwrap_or(ev.xover.effective_hz as f64);
                let hw = SubHardwareReadout::compute(c.base_delay_ms, eff_fc, ev.speed_of_sound, base_d);
                studio.set_focused_gain_db(c.base_gain_db as f32);
                studio.set_focused_delay_ms(c.base_delay_ms as f32);
                studio.set_focused_invert(c.base_invert);
                studio.set_focused_base_info(format_base_info(c).into());
                studio.set_focused_hw_readout(hw.format_compact().into());
            } else {
                studio.set_focused_gain_db(c.overrides.gain_db as f32);
                studio.set_focused_delay_ms(c.overrides.delay_ms as f32);
                studio.set_focused_invert(c.overrides.invert);
                studio.set_focused_base_info(format_base_info(c).into());
                studio.set_focused_hw_readout("".into());
            }
        } else {
            studio.set_focused_index(-1);
            studio.set_focused_label("".into());
            studio.set_focused_is_sub(false);
            studio.set_focused_base_info("".into());
            studio.set_focused_hw_readout("".into());
        }

        let overlay = build_bass_overlay(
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

    fn eval_planner(&mut self) -> Option<EvalOutput> {
        let layout = crate::planner_view::current_layout();
        let need_rebuild = self.planner_cache.as_ref().is_none_or(|(cached, _)| cached != &layout);
        if need_rebuild {
            let ctx = PlannerBassContext::new(&layout)?;
            self.planner_cache = Some((layout.clone(), ctx));
        }
        let (_, ctx) = self.planner_cache.as_ref()?;
        let n = ctx.component_count();
        let has_subs = ctx.has_subs();
        let can_align = has_subs && (ctx.has_mains() || n >= 2);
        let eff_xo = ctx.default_crossover_hz();
        self.sync_overrides_len(n);

        let (_, ctx) = self.planner_cache.as_ref()?;
        let bd = ctx.evaluate(&self.overrides_planner, None);
        let sub_base_distances: Vec<(usize, f64)> = layout
            .speakers
            .iter()
            .enumerate()
            .filter(|(_, sp)| sp.role.is_sub())
            .map(|(idx, sp)| (idx, sp.bass_pos().dist(&layout.seat)))
            .collect();

        Some(EvalOutput {
            bd,
            has_subs,
            can_align,
            is_aligned: layout.auto_align_subs,
            xover: XoverUiState {
                show_in_chain: false,
                in_chain: false,
                auto_enabled: layout.auto_crossover,
                freq_hz: clamp_crossover_hz(layout.crossover_hz) as i32,
                effective_hz: clamp_crossover_hz(eff_xo) as i32,
                filter_mode: layout.crossover_mode.index(),
                disabled: false,
            },
            f_max_hz: 250.0,
            speed_of_sound: sph_core::SPEED_OF_SOUND,
            sub_base_distances,
        })
    }

    fn eval_measured(&mut self, st: &State) -> Option<EvalOutput> {
        let pos_id = self.measured_pos_id?;
        let pos = st.positions.get(pos_id)?;
        let need_rebuild = {
            let key = (pos_id, pos.takes.len(), st.version);
            self.measured_cache.as_ref().is_none_or(|(k, _)| *k != key)
        };
        if need_rebuild {
            let (key, ctx) = build_measured_context(st, pos_id)?;
            self.measured_cache = Some((key, ctx));
        }
        let (_, ctx) = self.measured_cache.as_ref()?;
        let n = ctx.component_count();
        let has_subs = ctx.has_subs();
        let can_align = ctx.has_alignment();
        self.sync_overrides_len(n);

        let is_sep_21 = pos.main().data.stereo_sub == StereoSubKind::Separated;
        let is_aligned = st.settings.align_subs && !pos.sub_align_manual;
        let eval_fc =
            pos.eval.as_ref().and_then(|e| e.assessment.system.as_ref()).and_then(|sv| sv.effective_crossover_hz);
        let cfg_fc = if is_sep_21 { None } else { st.settings.crossover_hz() };
        let eff_fc = if is_sep_21 {
            pos.main().data.stereo_sub_crossover_hz.unwrap_or(80.0)
        } else {
            eval_fc.or(cfg_fc).unwrap_or(80.0)
        };
        let xo_arg = if is_sep_21 { Some(None) } else { Some(eval_fc.or(cfg_fc)) };

        let (_, ctx) = self.measured_cache.as_ref()?;
        let bd = ctx.evaluate_with_config(
            &self.overrides_measured,
            is_aligned && can_align,
            xo_arg,
            st.settings.crossover_mode,
            &pos.manual_subs,
        );
        let main_take = pos.main();
        let sub_base_distances: Vec<(usize, f64)> = main_take.distances.iter().map(|(&ch, &d)| (ch, d)).collect();

        Some(EvalOutput {
            bd,
            has_subs,
            can_align,
            is_aligned,
            xover: XoverUiState {
                show_in_chain: true,
                in_chain: is_sep_21 || (cfg_fc.is_none() && !st.settings.crossover_auto),
                auto_enabled: !is_sep_21 && st.settings.crossover_auto,
                freq_hz: clamp_crossover_hz(cfg_fc.unwrap_or(80.0)) as i32,
                effective_hz: clamp_crossover_hz(eff_fc) as i32,
                filter_mode: st.settings.crossover_mode.index(),
                disabled: st.busy || is_sep_21,
            },
            f_max_hz: if self.range_index == 1 { 500.0 } else { 250.0 },
            speed_of_sound: st.options().speed_of_sound(),
            sub_base_distances,
        })
    }

    fn push_empty(&self, studio: &BassStudio) {
        studio.set_has_data(false);
        studio.set_has_subs(false);
        studio.set_can_align(false);
        studio.set_can_zoom_500(false);
        studio.set_has_overrides(false);
        studio.set_components(model(Vec::new()));
        studio.set_focused_index(-1);
        studio.set_focused_is_sub(false);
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

fn build_measured_context(st: &State, pos_id: usize) -> Option<((usize, usize, u64), MeasuredBassContext)> {
    let pos = st.positions.get(pos_id)?;
    let opts = st.options();
    let ao = opts.assess_for_position(pos);
    let cal = st.calibration.as_ref();
    let inputs: Vec<TakeInput> = pos.takes.iter().map(|t| t.input(cal)).collect();
    let alignment = pos
        .eval
        .as_ref()
        .and_then(|e| e.full_assessment.as_ref().unwrap_or(&e.assessment).system.as_ref())
        .and_then(|sv| sv.alignment.clone());
    let pts = pos.points().len();
    let label = if pts >= 2 {
        format!("Measured · {} ({pts} mic points)", pos.name)
    } else {
        format!("Measured · {}", pos.name)
    };
    let ctx = MeasuredBassContext::new(label, &inputs, &ao, alignment)?;
    Some(((pos_id, pos.takes.len(), st.version), ctx))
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
                    c.planner_cache = None;
                    c.render(&$ui);
                }
            });
        }};
    }

    on_bass!(on_source_changed, |ui, c, mode: i32| {
        c.source_mode = mode.clamp(0, 1);
    });

    on_bass!(on_measured_position_changed, |ui, c, index: i32| {
        let ids = view::active_indices(&c.shared.lock().unwrap());
        if let Some(&id) = ids.get(index.max(0) as usize) {
            c.measured_pos_id = Some(id);
            c.measured_cache = None;
        }
    });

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

    on_sync!(on_set_focused_gain, |ui, ctrl, sh, gain: f32| {
        let g = ((gain as f64).clamp(-12.0, 12.0) * 2.0).round() / 2.0;
        let (mode, pos_id, target) = {
            let c = ctrl.borrow();
            (c.source_mode, c.measured_pos_id, c.focused_target())
        };
        if let Some((idx, id, is_sub)) = target {
            if is_sub {
                if mode == 1 {
                    if let Some(pid) = pos_id {
                        crate::measure_sub::edit_measure_pos_sub(&ui, sh, pid, id, |t| t.gain_db = g);
                    }
                } else {
                    crate::planner_view::set_sub_tune(id, |t| t.gain_db = g);
                }
            } else if let Some(o) = ctrl.borrow_mut().overrides_mut().get_mut(idx) {
                o.gain_db = g;
            }
        }
    });

    on_sync!(on_set_focused_delay, |ui, ctrl, sh, delay: f32| {
        let d = ((delay as f64).clamp(-15.0, 15.0) * 4.0).round() / 4.0;
        let (mode, pos_id, target) = {
            let c = ctrl.borrow();
            (c.source_mode, c.measured_pos_id, c.focused_target())
        };
        if let Some((idx, id, is_sub)) = target {
            if is_sub {
                if mode == 1 {
                    if let Some(pid) = pos_id {
                        crate::measure_sub::edit_measure_pos_sub(&ui, sh, pid, id, |t| t.delay_ms = d);
                    }
                } else {
                    crate::planner_view::set_sub_tune(id, |t| t.delay_ms = d);
                }
            } else if let Some(o) = ctrl.borrow_mut().overrides_mut().get_mut(idx) {
                o.delay_ms = d;
            }
        }
    });

    on_sync!(on_toggle_focused_invert, |ui, ctrl, sh| {
        let (mode, pos_id, target) = {
            let c = ctrl.borrow();
            (c.source_mode, c.measured_pos_id, c.focused_target())
        };
        if let Some((idx, id, is_sub)) = target {
            if is_sub {
                if mode == 1 {
                    if let Some(pid) = pos_id {
                        crate::measure_sub::edit_measure_pos_sub(&ui, sh, pid, id, |t| t.invert = !t.invert);
                    }
                } else {
                    crate::planner_view::set_sub_tune(id, |t| t.invert = !t.invert);
                }
            } else if let Some(o) = ctrl.borrow_mut().overrides_mut().get_mut(idx) {
                o.invert = !o.invert;
            }
        }
    });

    on_sync!(on_reset_focused, |ui, ctrl, sh| {
        let (mode, pos_id, target) = {
            let c = ctrl.borrow();
            (c.source_mode, c.measured_pos_id, c.focused_target())
        };
        if let Some((idx, id, is_sub)) = target {
            if is_sub {
                if mode == 1 {
                    if let Some(pid) = pos_id {
                        crate::measure_sub::edit_measure_pos_sub(&ui, sh, pid, id, |t| *t = SubTune::default());
                    }
                } else {
                    crate::planner_view::set_sub_tune(id, |t| *t = SubTune::default());
                }
            } else if let Some(o) = ctrl.borrow_mut().overrides_mut().get_mut(idx) {
                *o = ComponentOverride::default();
            }
        }
    });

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

    if ui.get_app_mode() == 2 {
        ctrl.borrow_mut().render(ui);
    }

    BassHandle { _ctrl: ctrl }
}

pub fn on_tab_entered(ui: &AppWindow, prev_mode: i32) {
    with_active(|ctrl| {
        let mut c = ctrl.borrow_mut();
        let (has_measured, selected) = {
            let st = c.shared.lock().unwrap();
            let ids = view::active_indices(&st);
            (!ids.is_empty(), st.selected.filter(|id| ids.contains(id)))
        };
        if prev_mode == 1 && has_measured {
            c.source_mode = 1;
            if let Some(sel) = selected {
                c.measured_pos_id = Some(sel);
            }
        } else if prev_mode == 0 {
            c.source_mode = 0;
        }
        c.measured_cache = None;
        c.planner_cache = None;
        c.render(ui);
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
