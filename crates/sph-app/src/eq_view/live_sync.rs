//! Live bidirectional EQ transfer and source sync between `sph-mcp` and `EqController`.

use super::{
    matching_peq_band_preset, matching_target_preset, push, push_target_to_ui, with_active, MeasuredSelectMode,
};
use crate::app::resolve_live_position_selector;
use crate::view;
use crate::{AppWindow, EqStudio};
use serde_json::{json, Value};
use slint::ComponentHandle;
use sph_core::eq::{evaluate_eq, EqConfig};
use sph_core::live_reload::{EqLiveTransfer, PROTOCOL_VERSION};

/// Apply an externally solved EQ configuration & filter set directly into the live `EQ & DSP` tab.
pub fn apply_live_eq(ui: &AppWindow, transfer: EqLiveTransfer) -> Result<Value, String> {
    let mut outcome: Result<Value, String> = Err("EQ Studio is not active in this window".into());
    with_active(|ctrl| {
        let mut c = ctrl.borrow_mut();
        // Bump generation so any in-flight local optimizer ignores its stale output.
        c.generation = c.generation.wrapping_add(1);
        c.busy = false;
        ui.global::<EqStudio>().set_busy(false);

        let want_measured = transfer.source.eq_ignore_ascii_case("measured");
        let source_mode = if want_measured { 1 } else { 0 };
        let shared = c.shared.clone();
        {
            let st = shared.lock().unwrap();
            if source_mode == 1 {
                let active = view::active_indices(&st);
                let pos_id = transfer
                    .position_name
                    .as_deref()
                    .and_then(|name| resolve_live_position_selector(&st.positions, &active, name))
                    .or_else(|| st.selected.filter(|id| active.contains(id)))
                    .or_else(|| active.last().copied());
                c.measured_select_mode = MeasuredSelectMode::Manual;
                c.set_measured_pos(&st, pos_id);
            }
            c.source_mode = source_mode;
            c.sync_positions_and_input(ui, &st);
        }

        let Some(inp) = c.input.clone() else {
            outcome = Err("No active Room Planner or measured EQ input available in SweepSpot.".into());
            return;
        };

        let mut cfg = transfer.config;
        if inp.fs.is_finite() && inp.fs > 10.0 {
            cfg.sample_rate = inp.fs;
        }
        push_cfg_to_ui(ui, &cfg);

        let res =
            evaluate_eq(&inp, &cfg, transfer.channels, transfer.shared_filters, transfer.mimo_fir, transfer.notes);
        let summary = json!({
            "source": if c.source_mode == 1 { "measured" } else { "planner" },
            "source_name": inp.source_name,
            "mode": res.config.mode.label(),
            "active_filter_count": res.metrics.active_filter_count,
            "roughness_before_db": (res.metrics.roughness_before_db * 100.0).round() / 100.0,
            "roughness_after_db": (res.metrics.roughness_after_db * 100.0).round() / 100.0,
            "preamp_db": (res.metrics.preamp_db * 100.0).round() / 100.0,
            "has_fir": res.mimo_fir.is_some(),
        });

        c.cfg = cfg;
        c.result = Some(res);
        c.bypass = false;
        c.applied_filter_ids.clear();
        c.highlighted_filter_id = -1;
        c.undo_reset = None;
        c.redraw(ui);
        outcome = Ok(summary);
    });
    outcome
}

/// Export the currently displayed EQ configuration & filters from `EqController`, if any.
pub fn export_live_eq() -> Option<EqLiveTransfer> {
    let mut out = None;
    with_active(|ctrl| {
        let c = ctrl.borrow();
        let Some(res) = c.result.as_ref() else { return };
        out = Some(EqLiveTransfer {
            version: PROTOCOL_VERSION,
            source: if c.source_mode == 1 { "measured".into() } else { "planner".into() },
            position_name: c.input.as_ref().map(|i| i.source_name.clone()),
            config: res.config.clone(),
            channels: res.channels.clone(),
            shared_filters: res.shared_filters.clone(),
            mimo_fir: res.mimo_fir.clone(),
            notes: res.metrics.notes.clone(),
        });
    });
    out
}

/// Switch both Tune views (`EQ & DSP` and `Bass & Subs`) between Room Planner (0) and Measured (1).
pub fn set_live_source(
    ui: &AppWindow,
    source_mode: i32,
    position_selector: Option<&str>,
) -> Result<(i32, Option<usize>), String> {
    let mode = if source_mode == 1 { 1 } else { 0 };
    let mut out: Result<(i32, Option<usize>), String> = Err("EQ Studio is not active in this window".into());
    with_active(|ctrl| {
        let mut c = ctrl.borrow_mut();
        let shared = c.shared.clone();
        let (final_mode, pos_id) = {
            let st = shared.lock().unwrap();
            let active = view::active_indices(&st);
            let resolved_pos = if mode == 1 {
                match position_selector {
                    Some(sel) if !sel.trim().is_empty() => {
                        let lower = sel.trim().to_ascii_lowercase();
                        if matches!(lower.as_str(), "best" | "leader") {
                            view::best_index(&st).or_else(|| active.last().copied())
                        } else {
                            resolve_live_position_selector(&st.positions, &active, sel)
                        }
                    }
                    _ => st.selected.filter(|id| active.contains(id)).or_else(|| active.last().copied()),
                }
            } else {
                None
            };
            if mode == 1 {
                c.measured_select_mode = MeasuredSelectMode::Manual;
                c.set_measured_pos(&st, resolved_pos);
            }
            c.source_mode = mode;
            c.sync_positions_and_input(ui, &st);
            crate::bass_view::sync_source_with_state(ui, &st, c.source_mode, c.measured_pos_id);
            (c.source_mode, c.measured_pos_id)
        };
        c.redraw(ui);
        out = Ok((final_mode, pos_id));
    });
    out
}

fn push_cfg_to_ui(ui: &AppWindow, cfg: &EqConfig) {
    let s = ui.global::<EqStudio>();
    let mode_idx = cfg.mode.index();
    s.set_mode_index(mode_idx);
    s.set_scope_index(cfg.scope.index());
    s.set_aggression_index(cfg.aggression.index());
    push_target_to_ui(ui, cfg.target);
    let shelf = cfg.target.bass_shelf_db as f32;
    let tilt = cfg.target.tilt_db_per_oct as f32;
    s.set_target_preset_index(matching_target_preset(shelf, tilt));
    s.set_fdw_index(if cfg.fdw_cycles <= 0.1 {
        0
    } else if cfg.fdw_cycles <= 8.0 {
        1
    } else if cfg.fdw_cycles >= 12.5 {
        3
    } else {
        2
    });
    s.set_smoothing_index(if cfg.smoothing_oct >= 9.0 {
        0
    } else if cfg.smoothing_oct <= 4.5 {
        2
    } else {
        1
    });
    s.set_spatial_index(cfg.spatial_mode.index());
    s.set_hpf_index(if cfg.subsonic_hpf_hz <= 1.0 {
        0
    } else if cfg.subsonic_hpf_hz <= 17.5 {
        1
    } else if cfg.subsonic_hpf_hz <= 22.5 {
        2
    } else if cfg.subsonic_hpf_hz <= 27.5 {
        3
    } else {
        4
    });
    let max_f = (cfg.max_filters as i32).clamp(1, 16);
    s.set_max_filters(max_f);
    s.set_peq_band_preset_index(matching_peq_band_preset(max_f));
    match cfg.peq_point_limit {
        Some(lim) => {
            s.set_peq_limit_mode(true);
            s.set_peq_point_limit((lim as i32).clamp(1, 16));
        }
        None => s.set_peq_limit_mode(false),
    }
    s.set_max_q((cfg.max_q as f32).clamp(1.0, 14.0));
    s.set_art_ceiling_index(if cfg.art_ceiling_hz <= 125.0 {
        0
    } else if cfg.art_ceiling_hz >= 175.0 {
        2
    } else {
        1
    });
    s.set_art_strength_index(if cfg.art_decay_strength <= 0.7 {
        0
    } else if cfg.art_decay_strength >= 1.4 {
        2
    } else {
        1
    });
    s.set_art_headroom_db((cfg.art_headroom_db as f32).clamp(-6.0, 12.0));
    s.set_fir_taps_index(if cfg.fir_taps <= 2048 {
        0
    } else if cfg.fir_taps >= 8192 {
        2
    } else {
        1
    });
    push::push_mode_description(&s, mode_idx);
}
