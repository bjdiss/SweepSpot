//! Planner & Measured bass breakdown evaluators for `bass_view.rs`.

use crate::app::State;
use sph_core::assess::TakeInput;
use sph_core::bass_breakdown::{BassBreakdown, ComponentOverride, MeasuredBassContext};
use sph_core::planner::{Layout, PlannerBassContext};
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::clamp_crossover_hz;

pub(super) struct XoverUiState {
    pub show_in_chain: bool,
    pub in_chain: bool,
    pub auto_enabled: bool,
    pub freq_hz: i32,
    pub effective_hz: i32,
    pub filter_mode: i32,
    pub disabled: bool,
}

pub(super) struct EvalOutput {
    pub bd: BassBreakdown,
    pub has_subs: bool,
    pub can_align: bool,
    pub is_aligned: bool,
    pub show_sub_delay_toggle: bool,
    pub sub_use_delay: bool,
    pub component_phases_deg: Vec<f64>,
    pub xover: XoverUiState,
    pub f_max_hz: f64,
    pub speed_of_sound: f64,
    pub sub_base_distances: Vec<(usize, f64)>,
}

pub(super) fn eval_planner(
    planner_cache: &mut Option<(Layout, PlannerBassContext)>,
    overrides: &mut Vec<ComponentOverride>,
    focused: &mut Option<usize>,
) -> Option<EvalOutput> {
    let layout = crate::planner_view::current_layout();
    let mut hit = false;
    if let Some((cached, ctx)) = planner_cache.as_mut() {
        if *cached == layout {
            hit = true;
        } else if ctx.try_update_manual_tuning(cached, &layout) {
            *cached = layout.clone();
            hit = true;
        }
    }
    if !hit {
        let ctx = PlannerBassContext::new(&layout)?;
        *planner_cache = Some((layout.clone(), ctx));
    }
    let (_, ctx) = planner_cache.as_ref()?;
    let n = ctx.component_count();
    let has_subs = ctx.has_subs();
    let can_align = has_subs && (ctx.has_mains() || n >= 2);
    let eff_xo = ctx.default_crossover_hz();
    sync_overrides(overrides, focused, n);

    let (_, ctx) = planner_cache.as_ref()?;
    let bd = ctx.evaluate(overrides, None);
    let component_phases_deg: Vec<f64> = (0..n).map(|i| ctx.base_phase_deg(i)).collect();
    let sub_base_distances: Vec<(usize, f64)> = layout
        .speakers
        .iter()
        .enumerate()
        .filter(|(_, sp)| sp.is_active_sub())
        .map(|(idx, sp)| (idx, sp.bass_pos().dist(&layout.seat)))
        .collect();

    Some(EvalOutput {
        bd,
        has_subs,
        can_align,
        is_aligned: layout.auto_align_subs,
        show_sub_delay_toggle: has_subs,
        sub_use_delay: layout.sub_use_delay,
        component_phases_deg,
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

pub(super) fn eval_measured(
    st: &State,
    pos_id: usize,
    range_index: i32,
    measured_cache: &mut Option<((usize, usize, u64), MeasuredBassContext)>,
    overrides: &mut Vec<ComponentOverride>,
    focused: &mut Option<usize>,
) -> Option<EvalOutput> {
    let pos = st.positions.get(pos_id)?;
    let need_rebuild = {
        let key = (pos_id, pos.takes.len(), st.version);
        measured_cache.as_ref().is_none_or(|(k, _)| *k != key)
    };
    if need_rebuild {
        let (key, ctx) = build_measured_context(st, pos_id)?;
        *measured_cache = Some((key, ctx));
    }
    let (_, ctx) = measured_cache.as_ref()?;
    let n = ctx.component_count();
    let has_subs = ctx.has_subs();
    let can_align = ctx.has_alignment();
    sync_overrides(overrides, focused, n);

    let is_sep_21 = pos.main().data.stereo_sub == StereoSubKind::Separated;
    let is_aligned = st.settings.align_subs && !pos.sub_align_manual;
    let eval_fc = pos
        .eval
        .as_ref()
        .and_then(|e| e.full_assessment.as_ref().unwrap_or(&e.assessment).system.as_ref())
        .and_then(|sv| sv.effective_crossover_hz);
    let cfg_fc = if is_sep_21 { None } else { st.settings.crossover_hz() };
    let eff_fc = if is_sep_21 {
        pos.main().data.stereo_sub_crossover_hz.unwrap_or(80.0)
    } else {
        eval_fc.or(cfg_fc).unwrap_or(80.0)
    };
    let xo_arg = if is_sep_21 { Some(None) } else { Some(eval_fc.or(cfg_fc)) };

    let (_, ctx) = measured_cache.as_ref()?;
    let bd = ctx.evaluate_with_config(
        overrides,
        is_aligned && can_align,
        xo_arg,
        st.settings.crossover_mode,
        &pos.manual_subs,
    );
    let component_phases_deg = bd
        .components
        .iter()
        .map(|c| {
            if !is_aligned && c.is_sub {
                pos.manual_subs
                    .get(&c.id)
                    .map_or(if c.base_invert { 180.0 } else { 0.0 }, |t| t.clamped().effective_phase_deg())
            } else if c.base_invert {
                180.0
            } else {
                0.0
            }
        })
        .collect();
    let main_take = pos.main();
    let sub_base_distances: Vec<(usize, f64)> = main_take.distances.iter().map(|(&ch, &d)| (ch, d)).collect();

    Some(EvalOutput {
        bd,
        has_subs,
        can_align,
        is_aligned,
        show_sub_delay_toggle: false,
        sub_use_delay: true,
        component_phases_deg,
        xover: XoverUiState {
            show_in_chain: true,
            in_chain: is_sep_21 || (cfg_fc.is_none() && !st.settings.crossover_auto),
            auto_enabled: !is_sep_21 && st.settings.crossover_auto,
            freq_hz: clamp_crossover_hz(cfg_fc.unwrap_or(80.0)) as i32,
            effective_hz: clamp_crossover_hz(eff_fc) as i32,
            filter_mode: st.settings.crossover_mode.index(),
            disabled: st.busy || is_sep_21,
        },
        f_max_hz: if range_index == 1 { 500.0 } else { 250.0 },
        speed_of_sound: st.options().speed_of_sound(),
        sub_base_distances,
    })
}

fn sync_overrides(overrides: &mut Vec<ComponentOverride>, focused: &mut Option<usize>, n: usize) {
    if overrides.len() != n {
        *overrides = vec![ComponentOverride::default(); n];
        *focused = None;
    }
    if focused.is_some_and(|i| i >= n) {
        *focused = None;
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

pub(super) fn build_live_snapshot(c: &mut super::BassController, st: &State) -> crate::debug_snapshot::BassLiveData {
    let mut ov_p = c.overrides_planner.clone();
    let mut foc_p = c.focused_planner;
    let planner_breakdown = eval_planner(&mut c.planner_cache, &mut ov_p, &mut foc_p).map(|ev| ev.bd);

    let active_ids = crate::view::active_indices(st);
    let pos_id = c
        .measured_pos_id
        .filter(|id| active_ids.contains(id))
        .or_else(|| st.selected.filter(|id| active_ids.contains(id)))
        .or_else(|| active_ids.first().copied());
    let mut ov_m = c.overrides_measured.clone();
    let mut foc_m = c.focused_measured;
    let measured_breakdown = pos_id.and_then(|id| {
        eval_measured(st, id, c.range_index, &mut c.measured_cache, &mut ov_m, &mut foc_m).map(|ev| ev.bd)
    });

    crate::debug_snapshot::BassLiveData {
        source_mode: c.source_mode,
        measured_pos_id: pos_id,
        range_index: c.range_index,
        show_target: c.show_target,
        show_power_sum: c.show_power_sum,
        bottom_mode: c.bottom_mode,
        layout_mode: c.layout_mode,
        focused_planner: c.focused_planner,
        focused_measured: c.focused_measured,
        overrides_planner: c.overrides_planner.clone(),
        overrides_measured: c.overrides_measured.clone(),
        planner_breakdown,
        measured_breakdown,
    }
}
