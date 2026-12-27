//! Measure-mode subwoofer crossover, Auto-align, and per-position manual delay/polarity/gain
//! controller + live two-way sync with Bass Graphs.

use crate::app::{model, options_changed, Shared, State};
use crate::model::{evaluate, Eval, Position};
use crate::plot::channel_color;
use crate::view;
use crate::{AppWindow, MeasureSubRow};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::assess::bass_members;
use sph_core::stereo_sub::{phase_deg_at_hz, StereoSubKind};
use sph_core::sub_config::{clamp_crossover_hz, parse_crossover_hz, CrossoverFilterMode, SubHardwareReadout, SubTune};
use std::collections::BTreeMap;

/// Push the global Setup crossover properties to the Slint `AppWindow`.
pub fn sync_setup_props(ui: &AppWindow, st: &State) {
    let s = &st.settings;
    let in_chain = s.crossover_hz().is_none() && !s.crossover_auto;
    let cfg_hz = s.crossover_hz().unwrap_or(80.0);
    let eff_hz = st
        .selected
        .and_then(|i| st.positions.get(i))
        .and_then(|p| p.eval.as_ref())
        .and_then(|e| e.assessment.system.as_ref())
        .and_then(|sv| sv.effective_crossover_hz)
        .unwrap_or(cfg_hz);
    ui.set_crossover_index(s.crossover_ui_index());
    ui.set_xover_is_in_chain(in_chain);
    ui.set_xover_auto(s.crossover_auto && !in_chain);
    ui.set_xover_freq_hz(clamp_crossover_hz(cfg_hz) as i32);
    ui.set_xover_effective_hz(clamp_crossover_hz(eff_hz) as i32);
    ui.set_xover_filter_mode(s.crossover_mode.index());
    ui.set_align_subs(s.align_subs);
}

/// Populate the interactive Measure Results subwoofer card for `pos`.
pub fn push_results_card(ui: &AppWindow, st: &State, pos: &Position, eval: Option<&Eval>) {
    sync_setup_props(ui, st);
    let Some(sv) = eval.and_then(|e| e.assessment.system.as_ref()) else {
        ui.set_measure_sub_rows(model(Vec::new()));
        ui.set_measure_sub_is_auto(true);
        ui.set_alignment_lines(model(Vec::new()));
        return;
    };

    let (mains, subs) = bass_members(pos.report());
    if subs.is_empty() || mains.is_empty() {
        ui.set_measure_sub_rows(model(Vec::new()));
        ui.set_measure_sub_is_auto(true);
        ui.set_alignment_lines(model(Vec::new()));
        return;
    }

    let c = st.options().speed_of_sound();
    let is_separated_21 = pos.main().data.stereo_sub == StereoSubKind::Separated;
    let hw_fc = pos.main().data.stereo_sub_crossover_hz.unwrap_or(80.0);
    let eff_fc = if is_separated_21 { hw_fc } else { sv.effective_crossover_hz.unwrap_or(80.0) };
    let is_auto = st.settings.align_subs && !pos.sub_align_manual;

    let align_title = if is_separated_21 {
        format!("Subwoofer integration (stereo 2.1, ~{hw_fc:.0} Hz hardware crossover)")
    } else if sv.effective_crossover_hz.is_some() {
        let auto_tag = if st.settings.crossover_auto { "Auto " } else { "" };
        let mode_tag =
            if st.settings.crossover_mode == CrossoverFilterMode::MainsFullRange { ", mains full-range" } else { "" };
        format!("Subwoofer integration ({auto_tag}{eff_fc:.0} Hz crossover{mode_tag})")
    } else {
        "Subwoofer integration (hardware crossover in chain)".to_string()
    };
    ui.set_alignment_title(align_title.into());
    ui.set_measure_sub_is_auto(is_auto);

    let mut summary = Vec::new();
    if let Some(a) = &sv.alignment {
        summary.push(format!(
            "Crossover region ±{:.1} → ±{:.1} dB · summation {:+.1} → {:+.1} dB (0 = independent power sum).",
            a.rms_before_db, a.rms_after_db, a.efficiency_before_db, a.efficiency_after_db
        ));
    } else if !is_auto {
        summary
            .push("Manual subwoofer settings for this placement. Drag any slider or click Re-auto-align.".to_string());
    }
    ui.set_alignment_lines(model(summary.into_iter().map(SharedString::from).collect()));

    let main_take = pos.main();
    let rows: Vec<MeasureSubRow> = sv
        .active_subs
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let label = pos.speaker(s.channel).map_or_else(|| format!("Sub {}", k + 1), |sp| sp.label.clone());
            let base_dist = main_take.distances.get(&s.channel).copied();
            let hw = SubHardwareReadout::compute(s.delay_ms, eff_fc, c, base_dist);
            let extra_note = if is_separated_21 && s.delay_ms.abs() >= 0.25 {
                let m = s.delay_ms.abs() * c / 1000.0;
                let deg = phase_deg_at_hz(s.delay_ms, hw_fc);
                format!(
                    "Stereo 2.1: phase dial ~{:+.0}° at {:.0} Hz, or move sub {} {}",
                    deg,
                    hw_fc,
                    sph_core::units::short(m),
                    if s.delay_ms > 0.0 { "farther" } else { "closer" }
                )
            } else {
                String::new()
            };
            let color_idx = mains.len() + k;
            MeasureSubRow {
                channel: s.channel as i32,
                label: label.into(),
                color: channel_color(color_idx),
                delay_ms: s.delay_ms as f32,
                gain_db: s.gain_db as f32,
                invert: s.invert,
                hardware_readout: hw.format_compact().into(),
                extra_note: extra_note.into(),
            }
        })
        .collect();
    ui.set_measure_sub_rows(model(rows));
}

/// Seed `pos.manual_subs` from its current effective subwoofer settings and switch it to Manual.
fn seed_position_manual(pos: &mut Position) {
    if pos.sub_align_manual {
        return;
    }
    let mut map = BTreeMap::new();
    if let Some(sv) = pos.eval.as_ref().and_then(|e| e.assessment.system.as_ref()) {
        for s in &sv.active_subs {
            map.insert(
                s.channel,
                SubTune { delay_ms: s.delay_ms, invert: s.invert, phase_deg: s.phase_deg, gain_db: s.gain_db }
                    .clamped(),
            );
        }
    }
    pos.manual_subs = map;
    pos.sub_align_manual = true;
}

/// Fast synchronous re-assessment of one modified position (no full take rebuild needed!).
fn reassess_fast(ui: &AppWindow, shared: &Shared) {
    reassess_pos(ui, shared, true);
}

fn reassess_pos(ui: &AppWindow, shared: &Shared, full: bool) {
    let mut st = shared.lock().unwrap();
    let opts = st.options();
    let cal = st.calibration.clone();
    let version = st.version;
    st.ranking = evaluate(&mut st.positions, cal.as_ref(), &opts, version);
    if full {
        st.room.invalidate();
        st.touch();
    }
    if ui.get_app_mode() == 1 {
        if full {
            view::push_positions(ui, &st);
        }
        view::push_results(ui, &st);
        if full {
            view::push_room(ui, &st);
        }
    } else if full {
        view::push_positions(ui, &st);
        view::push_results(ui, &st);
        view::push_room(ui, &st);
    }
    if full {
        crate::bass_view::refresh_with_state(ui, &st);
    }
    drop(st);
    if full {
        view::maybe_compute_room(ui, shared);
    }
}

pub fn set_measure_xover_in_chain(ui: &AppWindow, shared: &Shared, in_chain: bool) {
    let changed = {
        let mut st = shared.lock().unwrap();
        if st.busy {
            return;
        }
        let prev = (st.settings.crossover_hz(), st.settings.crossover_auto);
        if in_chain {
            st.settings.set_crossover_hz(None);
        } else if st.settings.crossover_hz().is_none() {
            st.settings.set_crossover_hz(Some(80.0));
        }
        st.settings.save();
        sync_setup_props(ui, &st);
        prev != (st.settings.crossover_hz(), st.settings.crossover_auto)
    };
    if changed {
        options_changed(ui, shared);
    }
}

pub fn set_measure_xover_auto(ui: &AppWindow, shared: &Shared, auto: bool) {
    let changed = {
        let mut st = shared.lock().unwrap();
        if st.busy {
            return;
        }
        let prev = (st.settings.crossover_hz(), st.settings.crossover_auto);
        if !auto && st.settings.crossover_auto {
            // Seed manual frequency from the selected position's auto-chosen crossover.
            if let Some(eff) = st
                .selected
                .and_then(|i| st.positions.get(i))
                .and_then(|p| p.eval.as_ref())
                .and_then(|e| e.assessment.system.as_ref())
                .and_then(|sv| sv.effective_crossover_hz)
            {
                st.settings.set_crossover_hz(Some(eff));
            } else {
                st.settings.set_crossover_auto(false);
            }
        } else {
            st.settings.set_crossover_auto(auto);
        }
        st.settings.save();
        sync_setup_props(ui, &st);
        prev != (st.settings.crossover_hz(), st.settings.crossover_auto)
    };
    if changed {
        options_changed(ui, shared);
    }
}

pub fn set_measure_xover_hz(ui: &AppWindow, shared: &Shared, hz: f64) {
    let changed = {
        let mut st = shared.lock().unwrap();
        if st.busy {
            return;
        }
        let prev = (st.settings.crossover_hz(), st.settings.crossover_auto);
        st.settings.set_crossover_hz(Some(hz));
        st.settings.save();
        sync_setup_props(ui, &st);
        prev != (st.settings.crossover_hz(), st.settings.crossover_auto)
    };
    if changed {
        options_changed(ui, shared);
    }
}

pub fn set_measure_xover_filter_mode(ui: &AppWindow, shared: &Shared, mode: CrossoverFilterMode) {
    let changed = {
        let mut st = shared.lock().unwrap();
        if st.busy {
            return;
        }
        let prev = st.settings.crossover_mode;
        st.settings.crossover_mode = mode;
        st.settings.save();
        sync_setup_props(ui, &st);
        prev != mode
    };
    if changed {
        options_changed(ui, shared);
    }
}

pub fn set_measure_pos_auto_align(ui: &AppWindow, shared: &Shared, pos_id: usize, auto: bool) {
    let changed = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.reanalysing {
            return;
        }
        let Some(pos) = st.positions.get_mut(pos_id) else { return };
        if auto {
            pos.sub_align_manual = false;
            pos.force_reassess();
            if !st.settings.align_subs {
                st.settings.align_subs = true;
                st.settings.save();
            }
            st.version = st.version.wrapping_add(1);
            sync_setup_props(ui, &st);
            true
        } else {
            seed_position_manual(pos);
            pos.force_reassess();
            st.version = st.version.wrapping_add(1);
            true
        }
    };
    if changed {
        reassess_fast(ui, shared);
    }
}

pub fn edit_measure_pos_sub_live(
    ui: &AppWindow,
    shared: &Shared,
    pos_id: usize,
    channel: usize,
    mutate: impl FnOnce(&mut SubTune),
) {
    edit_measure_pos_sub_inner(ui, shared, pos_id, channel, mutate, false);
}

pub fn edit_measure_pos_sub(
    ui: &AppWindow,
    shared: &Shared,
    pos_id: usize,
    channel: usize,
    mutate: impl FnOnce(&mut SubTune),
) {
    edit_measure_pos_sub_inner(ui, shared, pos_id, channel, mutate, true);
}

fn edit_measure_pos_sub_inner(
    ui: &AppWindow,
    shared: &Shared,
    pos_id: usize,
    channel: usize,
    mutate: impl FnOnce(&mut SubTune),
    full: bool,
) {
    let changed = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.reanalysing {
            return;
        }
        let Some(pos) = st.positions.get_mut(pos_id) else { return };
        seed_position_manual(pos);
        let entry = pos.manual_subs.entry(channel).or_default();
        let before = *entry;
        mutate(entry);
        *entry = entry.clamped();
        let diff = *entry != before
            || pos.eval.as_ref().and_then(|e| e.assessment.system.as_ref()).is_some_and(|sv| sv.alignment.is_some());
        if diff || full {
            pos.force_reassess();
        }
        diff || full
    };
    if changed {
        reassess_pos(ui, shared, full);
    }
}

pub fn wire_callbacks(ui: &AppWindow, shared: &Shared) {
    macro_rules! on_sh {
        ($setter:ident, |$ui:ident, $sh:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak: Weak<AppWindow> = ui.as_weak();
            let sh = shared.clone();
            ui.global::<crate::MeasureUi>().$setter(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                let $sh = &sh;
                $body
            });
        }};
    }

    on_sh!(on_set_xover_in_chain, |ui, sh, v: bool| {
        set_measure_xover_in_chain(&ui, sh, v);
    });
    on_sh!(on_set_xover_auto, |ui, sh, v: bool| {
        set_measure_xover_auto(&ui, sh, v);
    });
    on_sh!(on_set_xover_hz, |ui, sh, hz: i32| {
        set_measure_xover_hz(&ui, sh, hz as f64);
    });
    on_sh!(on_set_xover_text, |ui, sh, txt: SharedString| {
        if let Some(hz) = parse_crossover_hz(&txt) {
            set_measure_xover_hz(&ui, sh, hz);
        } else {
            let st = sh.lock().unwrap();
            sync_setup_props(&ui, &st);
        }
    });
    on_sh!(on_set_xover_filter_mode, |ui, sh, idx: i32| {
        set_measure_xover_filter_mode(&ui, sh, CrossoverFilterMode::from_index(idx));
    });
    on_sh!(on_set_measure_sub_delay_live, |ui, sh, ch: i32, v: f32| {
        let Ok(ch) = usize::try_from(ch) else { return };
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        edit_measure_pos_sub_live(&ui, sh, pos_id, ch, |t| t.delay_ms = v as f64);
    });
    on_sh!(on_set_measure_sub_delay, |ui, sh, ch: i32, v: f32| {
        let Ok(ch) = usize::try_from(ch) else { return };
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        edit_measure_pos_sub(&ui, sh, pos_id, ch, |t| t.delay_ms = v as f64);
    });
    on_sh!(on_set_measure_sub_gain_live, |ui, sh, ch: i32, v: f32| {
        let Ok(ch) = usize::try_from(ch) else { return };
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        edit_measure_pos_sub_live(&ui, sh, pos_id, ch, |t| t.gain_db = v as f64);
    });
    on_sh!(on_set_measure_sub_gain, |ui, sh, ch: i32, v: f32| {
        let Ok(ch) = usize::try_from(ch) else { return };
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        edit_measure_pos_sub(&ui, sh, pos_id, ch, |t| t.gain_db = v as f64);
    });
    on_sh!(on_set_measure_sub_invert, |ui, sh, ch: i32, inv: bool| {
        let Ok(ch) = usize::try_from(ch) else { return };
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        edit_measure_pos_sub(&ui, sh, pos_id, ch, |t| t.invert = inv);
    });
    on_sh!(on_set_measure_sub_auto, |ui, sh| {
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        set_measure_pos_auto_align(&ui, sh, pos_id, true);
    });
    on_sh!(on_reset_measure_sub, |ui, sh, ch: i32| {
        let Ok(ch) = usize::try_from(ch) else { return };
        let Some(pos_id) = sh.lock().unwrap().selected else { return };
        edit_measure_pos_sub(&ui, sh, pos_id, ch, |t| *t = SubTune::default());
    });
}
