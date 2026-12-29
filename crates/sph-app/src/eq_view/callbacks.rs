//! UI callback wiring for the Equalisation tab (`EqStudio` global).

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use sph_core::eq::{EqFilter, EqResult, FilterKind};
use sph_core::preference::TargetCurve;

use crate::view;
use crate::{AppWindow, EqStudio};

use super::position_select::MeasuredSelectMode;
use super::{export_ui, matching_peq_band_preset, matching_target_preset, EqController};

pub(super) fn connect_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<EqController>>) {
    connect_source_callbacks(ui, ctrl);
    connect_engine_callbacks(ui, ctrl);
    connect_filter_table_callbacks(ui, ctrl);
    connect_export_callbacks(ui, ctrl);
}

fn connect_source_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<EqController>>) {
    let s = ui.global::<EqStudio>();

    macro_rules! on_eq {
        ($cb:ident, |$ui:ident, $c:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak = ui.as_weak();
            let ctrl = ctrl.clone();
            s.$cb(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                #[allow(unused_mut)]
                let mut $c = ctrl.borrow_mut();
                $body
            });
        }};
    }

    on_eq!(on_source_changed, |ui, c, mode: i32| {
        let next_mode = mode.clamp(0, 1);
        let shared = c.shared.clone();
        let st = shared.lock().unwrap();
        if next_mode == 1 && view::active_indices(&st).is_empty() && !st.reanalysing {
            drop(st);
            let studio = ui.global::<EqStudio>();
            studio.set_source_mode(0);
            studio.set_status_kind(0);
            studio.set_status_text(slint::SharedString::from(
                "Record a measurement in Measure first to use Measured EQ.",
            ));
            return;
        }
        let prev_source = (c.source_mode, c.measured_pos_fp);
        c.source_mode = next_mode;
        c.sync_positions_and_input(&ui, &st);
        let (src, pid) = (c.source_mode, c.measured_pos_id);
        let changed = (c.source_mode, c.measured_pos_fp) != prev_source;
        if changed {
            c.cfg.art_excluded_channels.clear();
        }
        drop(st);
        if ui.get_app_mode() == 3 && (changed || c.result.is_none()) {
            c.spawn_optimize(&ui);
        }
        drop(c);
        crate::bass_view::sync_source(&ui, src, pid);
    });

    on_eq!(on_measured_select_mode_changed, |ui, c, mode_idx: i32| {
        c.measured_select_mode = MeasuredSelectMode::from_index(mode_idx);
        let shared = c.shared.clone();
        let st = shared.lock().unwrap();
        let prev_fp = c.measured_pos_fp;
        c.sync_positions_and_input(&ui, &st);
        let (src, pid) = (c.source_mode, c.measured_pos_id);
        let changed = c.measured_pos_fp != prev_fp;
        if changed {
            c.undo_reset = None;
            c.result = None;
            c.cfg.art_excluded_channels.clear();
        }
        drop(st);
        if ui.get_app_mode() == 3 && (changed || c.result.is_none()) {
            c.spawn_optimize(&ui);
        }
        drop(c);
        crate::bass_view::sync_source(&ui, src, pid);
    });

    on_eq!(on_measured_position_changed, |ui, c, idx: i32| {
        let Ok(idx_u) = usize::try_from(idx) else { return };
        let shared = c.shared.clone();
        let st = shared.lock().unwrap();
        let ids = view::active_indices(&st);
        let Some(&pos_id) = ids.get(idx_u) else { return };
        let prev_fp = c.measured_pos_fp;
        c.set_measured_pos(&st, Some(pos_id));
        c.measured_select_mode = MeasuredSelectMode::Manual;
        c.sync_positions_and_input(&ui, &st);
        let (src, pid) = (c.source_mode, c.measured_pos_id);
        let changed = c.measured_pos_fp != prev_fp;
        if changed {
            c.undo_reset = None;
            c.result = None;
            c.cfg.art_excluded_channels.clear();
        }
        drop(st);
        if ui.get_app_mode() == 3 && (changed || c.result.is_none()) {
            c.spawn_optimize(&ui);
        }
        drop(c);
        crate::bass_view::sync_source(&ui, src, pid);
    });

    on_eq!(on_step_measured_position, |ui, c, delta: i32| {
        let shared = c.shared.clone();
        let st = shared.lock().unwrap();
        let ids = view::active_indices(&st);
        if ids.len() < 2 {
            return;
        }
        let cur_idx = c.measured_pos_id.and_then(|id| ids.iter().position(|&x| x == id)).unwrap_or(0) as i32;
        let next_idx = (cur_idx + delta).rem_euclid(ids.len() as i32) as usize;
        let prev_fp = c.measured_pos_fp;
        c.set_measured_pos(&st, Some(ids[next_idx]));
        c.measured_select_mode = MeasuredSelectMode::Manual;
        c.sync_positions_and_input(&ui, &st);
        let (src, pid) = (c.source_mode, c.measured_pos_id);
        let changed = c.measured_pos_fp != prev_fp;
        if changed {
            c.undo_reset = None;
            c.result = None;
            c.cfg.art_excluded_channels.clear();
        }
        drop(st);
        if ui.get_app_mode() == 3 && (changed || c.result.is_none()) {
            c.spawn_optimize(&ui);
        }
        drop(c);
        crate::bass_view::sync_source(&ui, src, pid);
    });

    {
        let weak = ui.as_weak();
        let ctrl = ctrl.clone();
        s.on_open_source_tab(move || {
            let Some(ui) = weak.upgrade() else { return };
            let target = if ctrl.borrow().source_mode == 1 { 1 } else { 0 };
            ui.set_app_mode(target);
            ui.invoke_app_mode_changed(target);
        });
    }
}

fn connect_engine_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<EqController>>) {
    let s = ui.global::<EqStudio>();

    macro_rules! on_eq {
        ($cb:ident, |$ui:ident, $c:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak = ui.as_weak();
            let ctrl = ctrl.clone();
            s.$cb(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                #[allow(unused_mut)]
                let mut $c = ctrl.borrow_mut();
                $body
            });
        }};
    }

    on_eq!(on_optimize_clicked, |ui, c| {
        let shared = c.shared.clone();
        let st = shared.lock().unwrap();
        c.sync_positions_and_input(&ui, &st);
        drop(st);
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_toggle_bypass, |ui, c, b: bool| {
        if c.busy || ui.global::<EqStudio>().get_busy() {
            return;
        }
        c.bypass = b;
        ui.global::<EqStudio>().set_bypass(b);
        super::audition::sync_bypass(&c);
        c.redraw(&ui);
    });

    on_eq!(on_reset_filters, |ui, c| {
        c.undo_reset = c.result.clone().map(|result| super::EqResetSnapshot {
            result,
            applied_filter_ids: c.applied_filter_ids.clone(),
            bypass: c.bypass,
            highlighted_filter_id: c.highlighted_filter_id,
        });
        c.bypass = false;
        c.applied_filter_ids.clear();
        c.highlighted_filter_id = -1;
        let studio = ui.global::<EqStudio>();
        studio.set_bypass(false);
        studio.set_highlighted_filter_id(-1);
        c.mutate_filters(&ui, |input, res| {
            res.shared_filters.clear();
            for ch in &mut res.channels {
                ch.filters.clear();
                if let Some(base) = input.channels.iter().find(|b| b.channel == ch.channel) {
                    ch.delay_ms = base.base_delay_ms;
                    ch.gain_db = base.base_gain_db;
                    ch.invert = base.base_invert;
                    ch.phase_deg = base.base_phase_deg;
                }
            }
            res.mimo_fir = None;
        });
        if c.undo_reset.is_some() {
            crate::app::show_undo_toast(&ui, "Cleared all EQ filters & trims.", crate::app::UndoTarget::EqReset);
        }
    });

    on_eq!(on_mode_changed, |ui, c, m: i32| {
        let studio = ui.global::<EqStudio>();
        studio.set_mode_index(m);
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_scope_changed, |ui, c, sc: i32| {
        ui.global::<EqStudio>().set_scope_index(sc);
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_aggression_changed, |ui, c, ag: i32| {
        ui.global::<EqStudio>().set_aggression_index(ag);
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_peq_band_budget_changed, |ui, c, preset_idx: i32| {
        let count = match preset_idx {
            0 => 3,
            1 => 5,
            2 => 7,
            _ => 10,
        };
        let studio = ui.global::<EqStudio>();
        studio.set_max_filters(count);
        studio.set_peq_band_preset_index(matching_peq_band_preset(count));
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_peq_limit_mode_changed, |ui, c, enabled: bool| {
        let studio = ui.global::<EqStudio>();
        studio.set_peq_limit_mode(enabled);
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_peq_point_limit_changed, |ui, c, count: i32| {
        let clamped = count.clamp(1, 16);
        let studio = ui.global::<EqStudio>();
        studio.set_peq_point_limit(clamped);
        studio.set_peq_limit_mode(true);
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_target_preset_changed, |ui, c, idx: i32| {
        let (shelf, tilt) = match idx {
            1 => (6.0, -0.8),
            2 => (1.0, -0.4),
            3 => (8.0, -1.0),
            _ => (4.0, -0.8),
        };
        let st = ui.global::<EqStudio>();
        st.set_bass_shelf_db(shelf);
        st.set_tilt_db_oct(tilt);
        c.cfg.target = TargetCurve {
            bass_shelf_db: shelf as f64,
            tilt_db_per_oct: tilt as f64,
            ..TargetCurve::harman(shelf as f64)
        };
        c.spawn_optimize(&ui);
    });

    on_eq!(on_bass_shelf_changed, |ui, c, v: f32| {
        if !v.is_finite() {
            return;
        }
        c.cfg.target.bass_shelf_db = v as f64;
        let s = ui.global::<EqStudio>();
        s.set_target_preset_index(matching_target_preset(v, s.get_tilt_db_oct()));
        c.spawn_optimize(&ui);
    });

    on_eq!(on_tilt_changed, |ui, c, v: f32| {
        if !v.is_finite() {
            return;
        }
        c.cfg.target.tilt_db_per_oct = v as f64;
        let s = ui.global::<EqStudio>();
        s.set_target_preset_index(matching_target_preset(s.get_bass_shelf_db(), v));
        c.spawn_optimize(&ui);
    });

    on_eq!(on_pro_setting_changed, |ui, c| {
        let studio = ui.global::<EqStudio>();
        studio.set_peq_band_preset_index(matching_peq_band_preset(studio.get_max_filters()));
        c.sync_cfg_from_ui(&ui);
        c.spawn_optimize(&ui);
    });

    on_eq!(on_toggle_art_channel, |ui, c, ch: i32| {
        let Ok(ch_u) = usize::try_from(ch) else { return };
        if let Some(pos) = c.cfg.art_excluded_channels.iter().position(|&x| x == ch_u) {
            c.cfg.art_excluded_channels.remove(pos);
        } else {
            c.cfg.art_excluded_channels.push(ch_u);
        }
        c.spawn_optimize(&ui);
    });

    on_eq!(on_display_changed, |ui, c| {
        c.sync_display_from_ui(&ui);
        c.redraw(&ui);
    });
}

fn find_and_edit_filter(res: &mut EqResult, id: u32, mut f: impl FnMut(&mut EqFilter)) {
    for flt in &mut res.shared_filters {
        if flt.id == id {
            f(flt);
            return;
        }
    }
    for ch in &mut res.channels {
        for flt in &mut ch.filters {
            if flt.id == id {
                f(flt);
                return;
            }
        }
    }
}

fn parse_filter_param(field: i32, raw: &str) -> Option<f64> {
    let mut s = raw.trim().to_ascii_lowercase().replace('−', "-").replace(',', ".");
    let is_khz = field == 0 && (s.ends_with("khz") || s.ends_with('k'));
    if field == 0 {
        for suf in ["khz", "hz", "k"] {
            if let Some(stripped) = s.strip_suffix(suf) {
                s = stripped.trim().to_string();
                break;
            }
        }
    } else if field == 1 {
        if let Some(stripped) = s.strip_suffix("db") {
            s = stripped.trim().to_string();
        }
    } else if field == 2 {
        s = s.trim_start_matches('q').trim().to_string();
    }
    let v: f64 = s.parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(if is_khz { v * 1000.0 } else { v })
}

fn connect_filter_table_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<EqController>>) {
    let s = ui.global::<EqStudio>();

    macro_rules! on_flt {
        ($cb:ident, |$ui:ident, $c:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak = ui.as_weak();
            let ctrl = ctrl.clone();
            s.$cb(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                #[allow(unused_mut)]
                let mut $c = ctrl.borrow_mut();
                $body
            });
        }};
    }

    on_flt!(on_toggle_filter, |ui, c, id: i32| {
        c.mutate_filters(&ui, |_, res| find_and_edit_filter(res, id as u32, |f| f.enabled = !f.enabled));
    });
    on_flt!(on_toggle_filter_applied, |ui, c, id: i32| {
        let uid = id as u32;
        if !c.applied_filter_ids.remove(&uid) {
            c.applied_filter_ids.insert(uid);
        }
        c.redraw(&ui);
    });
    on_flt!(on_clear_applied_filters, |ui, c| {
        c.applied_filter_ids.clear();
        c.redraw(&ui);
    });
    on_flt!(on_highlight_filter, |ui, c, id: i32| {
        c.highlighted_filter_id = if id < 0 || c.highlighted_filter_id == id { -1 } else { id };
        let studio = ui.global::<EqStudio>();
        studio.set_highlighted_filter_id(c.highlighted_filter_id);
        if c.highlighted_filter_id >= 0 {
            studio.set_right_rail_open(true);
        }
    });
    on_flt!(on_cycle_filter_kind, |ui, c, id: i32| {
        c.mutate_filters(&ui, |_, res| {
            find_and_edit_filter(res, id as u32, |f| f.kind = FilterKind::from_index((f.kind.index() + 1) % 8));
        });
    });
    on_flt!(on_nudge_filter_freq, |ui, c, id: i32, mul: f32| {
        if !mul.is_finite() || mul <= 0.0 {
            return;
        }
        c.mutate_filters(&ui, |_, res| {
            find_and_edit_filter(res, id as u32, |f| {
                let next = (f.freq_hz * mul as f64).clamp(15.0, 18_000.0);
                f.freq_hz = if next < 100.0 { (next * 10.0).round() / 10.0 } else { next.round() };
            });
        });
    });
    on_flt!(on_nudge_filter_gain, |ui, c, id: i32, dg: f32| {
        if !dg.is_finite() {
            return;
        }
        c.mutate_filters(&ui, |_, res| {
            find_and_edit_filter(res, id as u32, |f| {
                f.gain_db = ((f.gain_db + dg as f64) * 10.0).round().clamp(-180.0, 120.0) / 10.0
            });
        });
    });
    on_flt!(on_nudge_filter_q, |ui, c, id: i32, mul: f32| {
        if !mul.is_finite() || mul <= 0.0 {
            return;
        }
        c.mutate_filters(&ui, |_, res| {
            find_and_edit_filter(res, id as u32, |f| {
                f.q = ((f.q * mul as f64).clamp(0.3, 18.0) * 100.0).round() / 100.0
            });
        });
    });
    on_flt!(on_set_filter_freq_gain, |ui, c, id: i32, freq_hz: f32, gain_db: f32| {
        if !freq_hz.is_finite() || !gain_db.is_finite() {
            return;
        }
        c.highlighted_filter_id = id;
        ui.global::<EqStudio>().set_highlighted_filter_id(id);
        c.mutate_filters(&ui, |_, res| {
            find_and_edit_filter(res, id as u32, |f| {
                let f_clamped = (freq_hz as f64).clamp(15.0, 18_000.0);
                f.freq_hz = if f_clamped < 100.0 { (f_clamped * 10.0).round() / 10.0 } else { f_clamped.round() };
                if f.kind.uses_gain() {
                    f.gain_db = ((gain_db as f64) * 10.0).round().clamp(-180.0, 120.0) / 10.0;
                }
            });
        });
    });
    on_flt!(on_set_filter_param_text, |ui, c, id: i32, field: i32, raw: SharedString| {
        let Some(val) = parse_filter_param(field, &raw) else { return };
        c.mutate_filters(&ui, |_, res| {
            find_and_edit_filter(res, id as u32, |f| match field {
                0 => {
                    let cl = val.clamp(15.0, 18_000.0);
                    f.freq_hz = if cl < 100.0 { (cl * 10.0).round() / 10.0 } else { cl.round() };
                }
                1 if f.kind.uses_gain() => {
                    f.gain_db = (val * 10.0).round().clamp(-180.0, 120.0) / 10.0;
                }
                2 if f.kind.uses_q() => {
                    f.q = (val.clamp(0.3, 18.0) * 100.0).round() / 100.0;
                }
                _ => {}
            });
        });
    });
    on_flt!(on_delete_filter, |ui, c, id: i32| {
        let uid = id as u32;
        c.applied_filter_ids.remove(&uid);
        if c.highlighted_filter_id == id {
            c.highlighted_filter_id = -1;
            ui.global::<EqStudio>().set_highlighted_filter_id(-1);
        }
        c.mutate_filters(&ui, |_, res| {
            res.shared_filters.retain(|f| f.id != uid);
            for ch in &mut res.channels {
                ch.filters.retain(|f| f.id != uid);
            }
        });
    });
    on_flt!(on_add_filter, |ui, c| {
        c.mutate_filters(&ui, |_, res| {
            let max_id = res
                .shared_filters
                .iter()
                .chain(res.channels.iter().flat_map(|ch| ch.filters.iter()))
                .map(|f| f.id)
                .max()
                .unwrap_or(0);
            res.shared_filters.push(EqFilter {
                id: max_id.saturating_add(1),
                channel: None,
                kind: FilterKind::Peaking,
                freq_hz: 80.0,
                gain_db: -3.0,
                q: 3.0,
                enabled: true,
            });
        });
    });
}

fn connect_export_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<EqController>>) {
    let s = ui.global::<EqStudio>();

    macro_rules! on_exp {
        ($cb:ident, $fn_name:ident) => {{
            let weak = ui.as_weak();
            let ctrl = ctrl.clone();
            s.$cb(move || {
                let Some(ui) = weak.upgrade() else { return };
                let res = {
                    let c = ctrl.borrow();
                    if c.busy || ui.global::<EqStudio>().get_busy() {
                        return;
                    }
                    c.result.clone()
                };
                if let Some(res) = res {
                    export_ui::$fn_name(&ui, res);
                }
            });
        }};
    }
    on_exp!(on_export_camilla, export_camilla);
    on_exp!(on_export_apo, export_apo);
    on_exp!(on_export_minidsp, export_minidsp);
    on_exp!(on_export_rew, export_rew);

    let weak = ui.as_weak();
    let ctrl_wav = ctrl.clone();
    s.on_export_wav(move || {
        let Some(ui) = weak.upgrade() else { return };
        let (inp, res) = {
            let c = ctrl_wav.borrow();
            if c.busy || ui.global::<EqStudio>().get_busy() {
                return;
            }
            (c.input.as_deref().cloned(), c.result.clone())
        };
        if let (Some(inp), Some(res)) = (inp, res) {
            export_ui::export_wav(&ui, inp, res);
        }
    });

    let weak_copy = ui.as_weak();
    let ctrl_copy = ctrl.clone();
    s.on_copy_peq_summary(move || {
        let Some(ui) = weak_copy.upgrade() else { return };
        let (inp, res) = {
            let c = ctrl_copy.borrow();
            if c.busy || ui.global::<EqStudio>().get_busy() {
                return;
            }
            (c.input.as_deref().cloned(), c.result.clone())
        };
        if let (Some(inp), Some(res)) = (inp, res) {
            export_ui::copy_peq_summary(&ui, &inp, &res);
        }
    });
}
