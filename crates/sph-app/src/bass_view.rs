//! Controller for the dedicated "Bass graphs" top-level tab (`ui/bass_analysis.slint`).
//!
//! Owns cached [`PlannerBassContext`] and [`MeasuredBassContext`] instances plus live per-component
//! mute/solo/gain/delay/polarity overrides, pushing SVG plot geometry and summary cards into the
//! Slint [`BassStudio`] global in sub-millisecond time.

use crate::app::{model, Shared, State};
use crate::plot::{
    build_bass_impact, build_bass_overlay, build_bass_phase, channel_color, BassOverlayOptions, ImpactPlotMode,
    PlotData,
};
use crate::view;
use crate::{AppWindow, BassComponentItem, BassStudio};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::assess::TakeInput;
use sph_core::bass_breakdown::{BassBreakdown, BassComponent, ComponentOverride, ImpactVerdict, MeasuredBassContext};
use sph_core::planner::{Layout, PlannerBassContext};
use std::cell::RefCell;
use std::rc::{Rc, Weak as RcWeak};

const PLANNER_XO_HZ: [f64; 4] = [60.0, 80.0, 100.0, 120.0];
const MEASURED_XO_HZ: [f64; 4] = [60.0, 80.0, 100.0, 120.0];

thread_local! {
    static ACTIVE: RefCell<RcWeak<RefCell<BassController>>> = const { RefCell::new(RcWeak::new()) };
}

fn with_active(f: impl FnOnce(Rc<RefCell<BassController>>)) {
    let ctrl = ACTIVE.with(|slot| slot.borrow().upgrade());
    if let Some(ctrl) = ctrl {
        f(ctrl);
    }
}

/// Keeps the Bass Graphs controller alive for the lifetime of the window.
pub struct BassHandle {
    _ctrl: Rc<RefCell<BassController>>,
}

struct BassController {
    shared: Shared,
    /// 0 = Room planner, 1 = Measured.
    source_mode: i32,
    /// Selected active position index in `State::positions` (when in Measured mode).
    measured_pos_id: Option<usize>,
    /// 0 = layout default, 1..=4 = PLANNER_XO_HZ.
    planner_xo_index: i32,
    /// 0 = position default, 1 = Off (in-chain), 2..=5 = MEASURED_XO_HZ.
    measured_xo_index: i32,
    use_aligned: bool,
    /// 0 = 20..250 Hz, 1 = 20..500 Hz (Measured only).
    range_index: i32,
    show_target: bool,
    show_power_sum: bool,
    /// 0 = Component impact, 1 = Phase interference, 2 = Relative phase (in 2-plot mode).
    bottom_mode: i32,
    /// 0 = 2 large stacked plots, 1 = 3-plot dashboard.
    layout_mode: i32,
    overrides_planner: Vec<ComponentOverride>,
    overrides_measured: Vec<ComponentOverride>,
    focused_planner: Option<usize>,
    focused_measured: Option<usize>,
    /// Cached Room Planner modal context keyed by exact Layout equality.
    planner_cache: Option<(Layout, PlannerBassContext)>,
    /// Cached Measured FFT context keyed by `(position_id, take_count, options_version)`.
    measured_cache: Option<((usize, usize, u64), MeasuredBassContext)>,
}

impl BassController {
    fn new(shared: Shared) -> Self {
        Self {
            shared,
            source_mode: 0,
            measured_pos_id: None,
            planner_xo_index: 0,
            measured_xo_index: 0,
            use_aligned: true,
            range_index: 0,
            show_target: true,
            show_power_sum: true,
            bottom_mode: 0,
            layout_mode: 0,
            overrides_planner: Vec::new(),
            overrides_measured: Vec::new(),
            focused_planner: None,
            focused_measured: None,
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

    fn planner_crossover_override(&self) -> Option<f64> {
        let idx = self.planner_xo_index;
        if idx >= 1 && (idx as usize) <= PLANNER_XO_HZ.len() {
            Some(PLANNER_XO_HZ[idx as usize - 1])
        } else {
            None
        }
    }

    fn measured_crossover_override(&self) -> Option<Option<f64>> {
        match self.measured_xo_index {
            1 => Some(None),
            2..=5 => Some(Some(MEASURED_XO_HZ[(self.measured_xo_index - 2) as usize])),
            _ => None,
        }
    }

    /// Re-evaluate the active source by locking `self.shared`.
    fn render(&mut self, ui: &AppWindow) {
        let shared = self.shared.clone();
        let st = shared.lock().unwrap();
        self.render_with_state(ui, &st);
    }

    /// Re-evaluate the active source using an already-borrowed `&State` (zero mutex re-entrancy).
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
        let selected_pos = st.selected;
        let has_measured = !active_pos_ids.is_empty();
        studio.set_has_measured(has_measured);
        studio.set_measured_positions(model(active_pos_names));

        // Keep measured_pos_id pointing to a valid active position.
        if has_measured {
            let valid = self.measured_pos_id.is_some_and(|id| active_pos_ids.contains(&id));
            if !valid {
                self.measured_pos_id =
                    selected_pos.filter(|id| active_pos_ids.contains(id)).or_else(|| active_pos_ids.first().copied());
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
        studio.set_use_aligned(self.use_aligned);

        let evaluated: Option<(BassBreakdown, bool, bool, Vec<SharedString>, i32, f64)> =
            if self.source_mode == 1 { self.eval_measured(st) } else { self.eval_planner() };

        let Some((bd, has_subs, can_align, xo_options, xo_idx, f_max_hz)) = evaluated else {
            self.push_empty(&studio);
            return;
        };

        studio.set_has_data(true);
        studio.set_has_subs(has_subs);
        studio.set_can_align(can_align);
        studio.set_can_zoom_500(self.source_mode == 1);
        studio.set_crossover_options(model(xo_options));
        studio.set_crossover_index(xo_idx);
        studio.set_source_label(bd.source_label.clone().into());
        studio.set_note(bd.note.clone().unwrap_or_default().into());
        studio.set_has_overrides(bd.has_overrides || xo_idx != 0);
        studio.set_active_count(bd.active_count as i32);

        // Summary metrics.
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

        // Focused component state.
        let focused = if self.source_mode == 1 { self.focused_measured } else { self.focused_planner }
            .filter(|&i| i < bd.components.len());

        // Component cards.
        let items: Vec<BassComponentItem> = bd
            .components
            .iter()
            .enumerate()
            .map(|(k, c)| build_component_item(k, c, &bd, focused == Some(k)))
            .collect();
        studio.set_components(model(items));

        if let Some(fi) = focused {
            let c = &bd.components[fi];
            studio.set_focused_index(fi as i32);
            studio.set_focused_label(c.label.clone().into());
            studio.set_focused_color(channel_color(fi));
            studio.set_focused_enabled(c.enabled);
            studio.set_focused_gain_db(c.overrides.gain_db as f32);
            studio.set_focused_delay_ms(c.overrides.delay_ms as f32);
            studio.set_focused_invert(c.overrides.invert);
            studio.set_focused_base_info(format_base_info(c).into());
        } else {
            studio.set_focused_index(-1);
            studio.set_focused_label("".into());
            studio.set_focused_base_info("".into());
        }

        // Plot 1: Large Component Overlay + Final Coherent Sum.
        let overlay = build_bass_overlay(
            &bd,
            &BassOverlayOptions {
                focused,
                show_target: self.show_target,
                show_power_sum: self.show_power_sum,
                show_baseline: true,
                dark,
                f_max_hz,
            },
        );
        let overlay_caption = build_overlay_caption(&bd, focused);
        push_overlay_plot(&studio, overlay, &overlay_caption);

        // Plot 2: Component Impact or Phase Interference (Δ dB).
        let impact_mode = if self.layout_mode == 1 {
            if self.bottom_mode == 1 {
                ImpactPlotMode::Interference
            } else {
                ImpactPlotMode::ComponentImpact
            }
        } else {
            ImpactPlotMode::from_index(self.bottom_mode)
        };
        let (impact, impact_caption) = build_bass_impact(&bd, impact_mode, focused, f_max_hz);
        push_impact_plot(&studio, impact, &impact_caption);

        // Plot 3: Relative Phase (°).
        let phase = build_bass_phase(&bd, focused, f_max_hz);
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

    fn eval_planner(&mut self) -> Option<(BassBreakdown, bool, bool, Vec<SharedString>, i32, f64)> {
        let layout = crate::planner_view::current_layout();
        let need_rebuild = match &self.planner_cache {
            Some((cached, _)) => cached != &layout,
            None => true,
        };
        if need_rebuild {
            let ctx = PlannerBassContext::new(&layout)?;
            self.planner_cache = Some((layout, ctx));
        }
        let (_, ctx) = self.planner_cache.as_ref()?;
        let n = ctx.component_count();
        let has_subs = ctx.has_subs();
        let def_xo = ctx.default_crossover_hz();
        self.sync_overrides_len(n);

        let xo_override = if has_subs { self.planner_crossover_override() } else { None };
        let (_, ctx) = self.planner_cache.as_ref()?;
        let bd = ctx.evaluate(&self.overrides_planner, xo_override);

        let mut xo_opts = vec![SharedString::from(format!("Layout ({def_xo:.0} Hz)"))];
        for f in PLANNER_XO_HZ {
            xo_opts.push(SharedString::from(format!("{f:.0} Hz")));
        }
        let xo_idx = self.planner_xo_index.clamp(0, PLANNER_XO_HZ.len() as i32);
        Some((bd, has_subs, false, xo_opts, xo_idx, 250.0))
    }

    fn eval_measured(&mut self, st: &State) -> Option<(BassBreakdown, bool, bool, Vec<SharedString>, i32, f64)> {
        let pos_id = self.measured_pos_id?;
        let need_rebuild = {
            let pos = st.positions.get(pos_id)?;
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
        let def_xo = ctx.default_crossover_hz();
        self.sync_overrides_len(n);

        let xo_override = if has_subs { self.measured_crossover_override() } else { None };
        let (_, ctx) = self.measured_cache.as_ref()?;
        let bd = ctx.evaluate(&self.overrides_measured, self.use_aligned && can_align, xo_override);

        let def_label = match def_xo {
            Some(f) => format!("Default ({f:.0} Hz)"),
            None => "Default (Off)".to_string(),
        };
        let mut xo_opts = vec![SharedString::from(def_label), SharedString::from("Off (in-chain)")];
        for f in MEASURED_XO_HZ {
            xo_opts.push(SharedString::from(format!("{f:.0} Hz")));
        }
        let xo_idx = self.measured_xo_index.clamp(0, (MEASURED_XO_HZ.len() + 1) as i32);
        let f_max = if self.range_index == 1 { 500.0 } else { 250.0 };
        Some((bd, has_subs, can_align, xo_opts, xo_idx, f_max))
    }

    fn push_empty(&self, studio: &BassStudio) {
        studio.set_has_data(false);
        studio.set_has_subs(false);
        studio.set_can_align(false);
        studio.set_can_zoom_500(false);
        studio.set_has_overrides(false);
        studio.set_components(model(Vec::new()));
        studio.set_focused_index(-1);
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
    let ao = opts.assess_for(&pos.main().data);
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

fn format_base_info(c: &BassComponent) -> String {
    let mut parts = Vec::new();
    if c.base_delay_ms.abs() >= 0.05 {
        parts.push(format!("base {:+.2} ms", c.base_delay_ms));
    }
    if c.base_gain_db.abs() >= 0.05 {
        parts.push(format!("{:+.1} dB", c.base_gain_db));
    }
    if c.base_invert {
        parts.push("inverted".to_string());
    }
    parts.join(", ")
}

fn format_tweak_summary(ov: &ComponentOverride) -> String {
    let mut parts = Vec::new();
    if ov.gain_db.abs() >= 0.05 {
        parts.push(format!("{:+.1} dB", ov.gain_db));
    }
    if ov.delay_ms.abs() >= 0.01 {
        parts.push(format!("{:+.2} ms", ov.delay_ms));
    }
    if ov.invert {
        parts.push("Ø".to_string());
    }
    parts.join(" · ")
}

fn build_component_item(index: usize, c: &BassComponent, bd: &BassBreakdown, focused: bool) -> BassComponentItem {
    let (verdict_text, verdict_kind) = match c.verdict {
        ImpactVerdict::Helps => {
            let txt = match c.roughness_delta_db {
                Some(d) => format!("Helps ({:+.1} dB)", d),
                None => "Helps".to_string(),
            };
            (txt, 1)
        }
        ImpactVerdict::Hurts => {
            let txt = match (c.roughness_delta_db, c.worst_cancel) {
                (Some(d), _) if d >= 0.25 => format!("Hurts (+{:.1} dB)", d),
                (_, Some((f, _))) => format!("Cancels @ {f:.0} Hz"),
                _ => "Hurts".to_string(),
            };
            (txt, 2)
        }
        ImpactVerdict::Neutral => ("Neutral".to_string(), 0),
        ImpactVerdict::Solo => ("Solo".to_string(), 0),
        ImpactVerdict::Muted => ("Muted".to_string(), 3),
    };

    let detail_text = match c.verdict {
        ImpactVerdict::Solo => "Only active component".to_string(),
        ImpactVerdict::Muted => match c.roughness_delta_db {
            Some(d) if d <= -0.15 => format!("Enabling smooths by {:.1} dB", -d),
            Some(d) if d >= 0.15 => format!("Enabling adds +{:.1} dB roughness", d),
            Some(_) => "Enabling has neutral smoothness".to_string(),
            None => "Muted".to_string(),
        },
        _ => {
            let mut parts = Vec::new();
            if let Some((f, d)) = c.worst_cancel {
                parts.push(format!("{:.1} dB @ {:.0} Hz", d, f));
            }
            if let Some((f, d)) = c.best_boost {
                parts.push(format!("+{:.1} dB @ {:.0} Hz", d, f));
            }
            if parts.is_empty() {
                if let Some(d) = c.roughness_delta_db {
                    format!("{:+.1} dB roughness vs without", d)
                } else {
                    "Active in sum".to_string()
                }
            } else {
                parts.join(" · ")
            }
        }
    };

    let tweak_summary = format_tweak_summary(&c.overrides);
    let has_tweaks = !tweak_summary.is_empty();
    let soloed = c.enabled && bd.active_count == 1 && bd.components.len() > 1;
    let base_info = format_base_info(c);

    let mut tip = format!("{}\n{}", c.label, detail_text);
    if !base_info.is_empty() {
        tip.push_str(&format!("\nBaseline: {base_info}"));
    }
    tip.push_str("\nClick card to focus its impact and tweak gain, delay or polarity.");

    BassComponentItem {
        index: index as i32,
        label: c.label.clone().into(),
        short_label: c.short_label.clone().into(),
        color: channel_color(index),
        is_sub: c.is_sub,
        enabled: c.enabled,
        soloed,
        focused,
        verdict_text: verdict_text.into(),
        verdict_kind,
        detail_text: detail_text.into(),
        has_tweaks,
        tweak_summary: tweak_summary.into(),
        gain_db: c.overrides.gain_db as f32,
        delay_ms: c.overrides.delay_ms as f32,
        invert: c.overrides.invert,
        base_info: base_info.into(),
        tip: tip.into(),
    }
}

fn build_overlay_caption(bd: &BassBreakdown, focused: Option<usize>) -> String {
    if bd.active_count == 0 {
        return "All components muted".to_string();
    }
    if let Some(fi) = focused.filter(|&i| i < bd.components.len()) {
        let c = &bd.components[fi];
        if c.enabled && bd.active_count >= 2 {
            return format!(
                "Component overlay · highlighting {} vs sum without {} ({:.0}–{:.0} Hz band)",
                c.label, c.short_label, bd.band.0, bd.band.1
            );
        }
        return format!("Component overlay · highlighting {} ({:.0}–{:.0} Hz band)", c.label, bd.band.0, bd.band.1);
    }
    format!(
        "Component overlay · {} of {} active summing into Final sum ({:.0}–{:.0} Hz band)",
        bd.active_count,
        bd.components.len(),
        bd.band.0,
        bd.band.1
    )
}

fn push_overlay_plot(studio: &BassStudio, p: PlotData, caption: &str) {
    studio.set_overlay_curves(model(p.curves));
    studio.set_overlay_grid(p.grid.into());
    studio.set_overlay_x_ticks(model(p.x_ticks));
    studio.set_overlay_y_ticks(model(p.y_ticks));
    studio.set_overlay_legend(model(p.legend));
    studio.set_overlay_log_f_min(p.log_f_min);
    studio.set_overlay_log_f_max(p.log_f_max);
    studio.set_overlay_y_top(p.y_top);
    studio.set_overlay_y_bottom(p.y_bottom);
    studio.set_overlay_y_unit(p.y_unit.into());
    studio.set_overlay_caption(caption.into());
}

fn push_impact_plot(studio: &BassStudio, p: PlotData, caption: &str) {
    studio.set_impact_curves(model(p.curves));
    studio.set_impact_grid(p.grid.into());
    studio.set_impact_x_ticks(model(p.x_ticks));
    studio.set_impact_y_ticks(model(p.y_ticks));
    studio.set_impact_legend(model(p.legend));
    studio.set_impact_log_f_min(p.log_f_min);
    studio.set_impact_log_f_max(p.log_f_max);
    studio.set_impact_y_top(p.y_top);
    studio.set_impact_y_bottom(p.y_bottom);
    studio.set_impact_y_unit(p.y_unit.into());
    studio.set_impact_caption(caption.into());
}

fn push_phase_plot(studio: &BassStudio, p: PlotData, caption: &str) {
    studio.set_phase_curves(model(p.curves));
    studio.set_phase_grid(p.grid.into());
    studio.set_phase_x_ticks(model(p.x_ticks));
    studio.set_phase_y_ticks(model(p.y_ticks));
    studio.set_phase_legend(model(p.legend));
    studio.set_phase_log_f_min(p.log_f_min);
    studio.set_phase_log_f_max(p.log_f_max);
    studio.set_phase_y_top(p.y_top);
    studio.set_phase_y_bottom(p.y_bottom);
    studio.set_phase_y_unit(p.y_unit.into());
    studio.set_phase_caption(caption.into());
}

// ------------------------------------------------------------------------------------------
// Public entry points (called from main.rs, app.rs, view.rs)
// ------------------------------------------------------------------------------------------

/// Wire all [`BassStudio`] callbacks and perform an initial render if tab 2 is active.
pub fn setup(ui: &AppWindow, shared: Shared) -> BassHandle {
    let ctrl = Rc::new(RefCell::new(BassController::new(shared)));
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

    on_bass!(on_source_changed, |ui, c, mode: i32| {
        c.source_mode = mode.clamp(0, 1);
    });

    on_bass!(on_measured_position_changed, |ui, c, index: i32| {
        let ids = {
            let st = c.shared.lock().unwrap();
            view::active_indices(&st)
        };
        if let Some(&id) = ids.get(index.max(0) as usize) {
            c.measured_pos_id = Some(id);
            c.measured_cache = None;
        }
    });

    on_bass!(on_crossover_changed, |ui, c, index: i32| {
        if c.source_mode == 1 {
            c.measured_xo_index = index.clamp(0, (MEASURED_XO_HZ.len() + 1) as i32);
        } else {
            c.planner_xo_index = index.clamp(0, PLANNER_XO_HZ.len() as i32);
        }
    });

    on_bass!(on_align_toggled, |ui, c, aligned: bool| {
        c.use_aligned = aligned;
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
        let ovs = c.overrides_mut();
        if let Some(o) = ovs.get_mut(index.max(0) as usize) {
            o.enabled = !o.enabled;
        }
    });

    on_bass!(on_solo_component, |ui, c, index: i32| {
        let idx = index.max(0) as usize;
        let ovs = c.overrides_mut();
        if idx < ovs.len() {
            let already_solo = ovs[idx].enabled && ovs.iter().filter(|o| o.enabled).count() == 1;
            if already_solo {
                for o in ovs.iter_mut() {
                    o.enabled = true;
                }
            } else {
                for (i, o) in ovs.iter_mut().enumerate() {
                    o.enabled = i == idx;
                }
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

    on_bass!(on_set_focused_gain, |ui, c, gain: f32| {
        let g = (gain as f64).clamp(-12.0, 12.0);
        if let Some(idx) = *c.focused_mut() {
            if let Some(o) = c.overrides_mut().get_mut(idx) {
                o.gain_db = (g * 2.0).round() / 2.0;
            }
        }
    });

    on_bass!(on_set_focused_delay, |ui, c, delay: f32| {
        let d = (delay as f64).clamp(-15.0, 15.0);
        if let Some(idx) = *c.focused_mut() {
            if let Some(o) = c.overrides_mut().get_mut(idx) {
                o.delay_ms = (d * 4.0).round() / 4.0;
            }
        }
    });

    on_bass!(on_toggle_focused_invert, |ui, c| {
        if let Some(idx) = *c.focused_mut() {
            if let Some(o) = c.overrides_mut().get_mut(idx) {
                o.invert = !o.invert;
            }
        }
    });

    on_bass!(on_reset_focused, |ui, c| {
        if let Some(idx) = *c.focused_mut() {
            if let Some(o) = c.overrides_mut().get_mut(idx) {
                *o = ComponentOverride::default();
            }
        }
    });

    on_bass!(on_reset_all, |ui, c| {
        if c.source_mode == 1 {
            for o in &mut c.overrides_measured {
                *o = ComponentOverride::default();
            }
            c.measured_xo_index = 0;
        } else {
            for o in &mut c.overrides_planner {
                *o = ComponentOverride::default();
            }
            c.planner_xo_index = 0;
        }
    });

    on_bass!(on_enable_all, |ui, c| {
        for o in c.overrides_mut().iter_mut() {
            o.enabled = true;
        }
    });

    // If the user reopened the app directly on the Bass graphs tab, populate it right away.
    if ui.get_app_mode() == 2 {
        ctrl.borrow_mut().render(ui);
    }

    BassHandle { _ctrl: ctrl }
}

/// Called when switching into the Bass graphs tab from `prev_mode` (`0` = Planner, `1` = Measure).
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
        c.render(ui);
    });
}

/// Refresh the Bass graphs view if it is currently visible using an already-held `&State`.
pub fn refresh_with_state(ui: &AppWindow, st: &State) {
    if ui.get_app_mode() != 2 {
        return;
    }
    with_active(|ctrl| {
        let mut c = ctrl.borrow_mut();
        c.measured_cache = None;
        c.planner_cache = None;
        c.render_with_state(ui, st);
    });
}
