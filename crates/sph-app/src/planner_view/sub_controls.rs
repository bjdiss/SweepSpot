//! Room planner subwoofer integration panel state, callbacks, and Bass Graphs two-way sync.

use super::{commit_edit, speaker_color, speaker_name, with_active, Controller};
use crate::{AppWindow, Planner, PlannerSubItem};
use slint::{ComponentHandle, ModelRc, VecModel};
use sph_core::planner::{Analysis, Layout, PlannedSubAlignment};
use sph_core::sub_config::{clamp_crossover_hz, parse_crossover_hz, CrossoverFilterMode, SubHardwareReadout, SubTune};
use std::cell::RefCell;
use std::rc::Rc;

/// Subwoofer integration UI state pushed into the `Planner` global.
pub(super) struct SubPanelPatch {
    pub has_subs: bool,
    pub auto_align: bool,
    pub auto_crossover: bool,
    pub crossover_hz: i32,
    pub effective_crossover_hz: i32,
    pub filter_mode: i32,
    pub summary: String,
    pub items: Vec<PlannerSubItem>,
    pub selected_is_sub: bool,
    pub selected_delay_ms: f32,
    pub selected_gain_db: f32,
    pub selected_invert: bool,
    pub selected_hw: String,
}

pub(super) fn align_for_speaker(layout: &Layout, analysis: &Analysis, sp_idx: usize) -> PlannedSubAlignment {
    let eff_fc = clamp_crossover_hz(analysis.effective_crossover_hz);
    analysis.sub_alignments.iter().find(|a| a.speaker_index == sp_idx).copied().unwrap_or_else(|| {
        let t = layout.speakers[sp_idx].sub_tune.clamped();
        let d = layout.speakers[sp_idx].bass_pos().dist(&layout.seat);
        let hw = SubHardwareReadout::compute(t.delay_ms, eff_fc, sph_core::SPEED_OF_SOUND, Some(d));
        PlannedSubAlignment {
            speaker_index: sp_idx,
            delay_ms: t.delay_ms,
            invert: t.invert,
            gain_db: t.gain_db,
            distance_m: d,
            avr_distance_m: hw.avr_distance_m.unwrap_or(d),
            phase_deg: hw.phase_deg,
        }
    })
}

pub(super) fn sub_card_fields(layout: &Layout, analysis: &Analysis, item_idx: usize) -> (bool, f32, f32, bool, String) {
    let eff_fc = clamp_crossover_hz(analysis.effective_crossover_hz);
    let sel_sp_idx = item_idx.checked_sub(1).filter(|&i| i < layout.speakers.len());
    match sel_sp_idx {
        Some(idx) if layout.speakers[idx].role.is_sub() => {
            let al = align_for_speaker(layout, analysis, idx);
            let hw = SubHardwareReadout::compute(al.delay_ms, eff_fc, sph_core::SPEED_OF_SOUND, Some(al.distance_m));
            (true, al.delay_ms as f32, al.gain_db as f32, al.invert, hw.format_compact())
        }
        _ => (false, 0.0, 0.0, false, String::new()),
    }
}

pub(super) fn build_sub_panel(
    layout: &Layout,
    analysis: &Analysis,
    selected: Option<usize>,
    is_selected: impl Fn(usize) -> bool,
) -> SubPanelPatch {
    let eff_fc = clamp_crossover_hz(analysis.effective_crossover_hz);
    let sub_indices: Vec<usize> =
        layout.speakers.iter().enumerate().filter(|(_, s)| s.role.is_sub()).map(|(i, _)| i).collect();
    let has_subs = !sub_indices.is_empty();

    let mut items = Vec::with_capacity(sub_indices.len());
    for &sp_idx in &sub_indices {
        let al = align_for_speaker(layout, analysis, sp_idx);
        let item_idx = 1 + sp_idx;
        let pol = if al.invert { " · 180°" } else { "" };
        let gain = if al.gain_db.abs() >= 0.05 { format!(" · {:+.1} dB", al.gain_db) } else { String::new() };
        let summary = format!("{:+.2} ms{pol}{gain}", al.delay_ms);
        items.push(PlannerSubItem {
            item_index: item_idx as i32,
            label: speaker_name(&layout.speakers, sp_idx).replace("Subwoofer", "Sub").into(),
            summary: summary.into(),
            color: speaker_color(&layout.speakers, sp_idx),
            selected: is_selected(item_idx),
        });
    }

    let summary = if !has_subs {
        String::new()
    } else if layout.auto_align_subs {
        if let Some(before) = analysis.sub_align_rms_before_db {
            if before - analysis.scores.rough_db >= 0.15 {
                format!("Auto · ±{before:.1} → ±{:.1} dB", analysis.scores.rough_db)
            } else {
                "Auto-aligned".to_string()
            }
        } else {
            "Auto-aligned".to_string()
        }
    } else {
        "Manual".to_string()
    };

    let (selected_is_sub, selected_delay_ms, selected_gain_db, selected_invert, selected_hw) =
        selected.map_or((false, 0.0, 0.0, false, String::new()), |idx| sub_card_fields(layout, analysis, idx));

    SubPanelPatch {
        has_subs,
        auto_align: layout.auto_align_subs,
        auto_crossover: layout.auto_crossover,
        crossover_hz: clamp_crossover_hz(layout.crossover_hz) as i32,
        effective_crossover_hz: eff_fc as i32,
        filter_mode: layout.crossover_mode.index(),
        summary,
        items,
        selected_is_sub,
        selected_delay_ms,
        selected_gain_db,
        selected_invert,
        selected_hw,
    }
}

pub(super) fn apply_sub_panel(p: &Planner, sp: SubPanelPatch) {
    p.set_has_subs(sp.has_subs);
    p.set_sub_auto_align(sp.auto_align);
    p.set_sub_auto_crossover(sp.auto_crossover);
    p.set_sub_crossover_hz(sp.crossover_hz);
    p.set_sub_effective_crossover_hz(sp.effective_crossover_hz);
    p.set_sub_filter_mode(sp.filter_mode);
    p.set_sub_align_summary(sp.summary.into());
    p.set_sub_items(ModelRc::new(VecModel::from(sp.items)));
    p.set_selected_is_sub(sp.selected_is_sub);
    p.set_selected_sub_delay_ms(sp.selected_delay_ms);
    p.set_selected_sub_gain_db(sp.selected_gain_db);
    p.set_selected_sub_invert(sp.selected_invert);
    p.set_selected_sub_hw(sp.selected_hw.into());
}

/// Seed every subwoofer's manual `sub_tune` from the current auto-aligned solution and switch
/// `auto_align_subs` to `false` so editing a slider never causes a jump.
pub(super) fn seed_manual_from_auto(c: &mut Controller) {
    if !c.layout.auto_align_subs {
        return;
    }
    for al in &c.analysis.sub_alignments {
        if let Some(sp) = c.layout.speakers.get_mut(al.speaker_index) {
            if sp.role.is_sub() {
                sp.sub_tune = al.tune();
            }
        }
    }
    c.layout.auto_align_subs = false;
}

pub(super) fn edit_sub_at_item(ctrl: &Rc<RefCell<Controller>>, item_idx: usize, mutate: impl FnOnce(&mut SubTune)) {
    commit_edit(ctrl, None, |c| {
        let Some(sp_idx) = item_idx.checked_sub(1).filter(|&i| i < c.layout.speakers.len()) else {
            return false;
        };
        if !c.layout.speakers[sp_idx].role.is_sub() {
            return false;
        }
        seed_manual_from_auto(c);
        mutate(&mut c.layout.speakers[sp_idx].sub_tune);
        c.layout.speakers[sp_idx].sub_tune = c.layout.speakers[sp_idx].sub_tune.clamped();
        true
    });
}

fn edit_selected_sub(ctrl: &Rc<RefCell<Controller>>, mutate: impl FnOnce(&mut SubTune)) {
    let sel = ctrl.borrow().selection.primary();
    if let Some(item_idx) = sel {
        edit_sub_at_item(ctrl, item_idx, mutate);
    }
}

pub(super) fn connect_sub_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();

    {
        let ctrl = ctrl.clone();
        p.on_sub_auto_align_toggled(move |enabled| {
            commit_edit(&ctrl, None, |c| {
                if enabled {
                    c.layout.auto_align_subs = true;
                } else {
                    seed_manual_from_auto(c);
                }
                true
            });
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_sub_auto_crossover_toggled(move |enabled| {
            commit_edit(&ctrl, None, |c| {
                if !enabled && c.layout.auto_crossover {
                    // Seed manual crossover from the auto-selected frequency.
                    c.layout.crossover_hz = clamp_crossover_hz(c.analysis.effective_crossover_hz);
                }
                c.layout.auto_crossover = enabled;
                true
            });
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_sub_crossover_hz_changed(move |hz| {
            commit_edit(&ctrl, None, |c| {
                c.layout.auto_crossover = false;
                c.layout.crossover_hz = clamp_crossover_hz(hz as f64);
                true
            });
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_sub_crossover_text_entered(move |txt| {
            let Some(hz) = parse_crossover_hz(&txt) else {
                // Re-sync invalid input back to current value.
                commit_edit(&ctrl, None, |_| false);
                return;
            };
            commit_edit(&ctrl, None, |c| {
                c.layout.auto_crossover = false;
                c.layout.crossover_hz = hz;
                true
            });
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_sub_filter_mode_changed(move |idx| {
            commit_edit(&ctrl, None, |c| {
                c.layout.crossover_mode = CrossoverFilterMode::from_index(idx);
                true
            });
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_selected_sub_delay_changed(move |v| {
            edit_selected_sub(&ctrl, |t| t.delay_ms = v as f64);
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_selected_sub_gain_changed(move |v| {
            edit_selected_sub(&ctrl, |t| t.gain_db = v as f64);
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_selected_sub_invert_toggled(move |inv| {
            edit_selected_sub(&ctrl, |t| t.invert = inv);
        });
    }
    {
        let ctrl = ctrl.clone();
        p.on_selected_sub_reset(move || {
            edit_selected_sub(&ctrl, |t| *t = SubTune::default());
        });
    }
}

// ------------------------------------------------------------------------------------------
// Public two-way sync API called by Bass Graphs (Planner mode)
// ------------------------------------------------------------------------------------------

pub fn set_sub_auto_align(enabled: bool) {
    with_active(|ctrl| {
        commit_edit(&ctrl, None, |c| {
            if enabled {
                c.layout.auto_align_subs = true;
            } else {
                seed_manual_from_auto(c);
            }
            true
        });
    });
}

pub fn set_sub_auto_crossover(enabled: bool) {
    with_active(|ctrl| {
        commit_edit(&ctrl, None, |c| {
            if !enabled && c.layout.auto_crossover {
                c.layout.crossover_hz = clamp_crossover_hz(c.analysis.effective_crossover_hz);
            }
            c.layout.auto_crossover = enabled;
            true
        });
    });
}

pub fn set_sub_crossover_hz(hz: f64) {
    with_active(|ctrl| {
        commit_edit(&ctrl, None, |c| {
            c.layout.auto_crossover = false;
            c.layout.crossover_hz = clamp_crossover_hz(hz);
            true
        });
    });
}

pub fn set_sub_filter_mode(mode: CrossoverFilterMode) {
    with_active(|ctrl| {
        commit_edit(&ctrl, None, |c| {
            c.layout.crossover_mode = mode;
            true
        });
    });
}

pub fn set_sub_tune(speaker_index: usize, mutate: impl FnOnce(&mut SubTune)) {
    with_active(|ctrl| {
        commit_edit(&ctrl, None, |c| {
            if c.layout.speakers.get(speaker_index).is_none_or(|s| !s.role.is_sub()) {
                return false;
            }
            seed_manual_from_auto(c);
            mutate(&mut c.layout.speakers[speaker_index].sub_tune);
            c.layout.speakers[speaker_index].sub_tune = c.layout.speakers[speaker_index].sub_tune.clamped();
            true
        });
    });
}
