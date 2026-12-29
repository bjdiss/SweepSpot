//! Incremental live-reload handlers for Measure mode:
//! - Live settings patching (audio I/O, channels, roles, shared sub, crossover, bass shelf)
//! - Fast single-take delta append (skips full `.sphs` re-parse and preserves cached assessments)

use super::{
    cleanup_aborted_capture, install_session_selecting, model, options_changed, output_changed, pair_devices_for_input,
    pair_devices_for_output, previous_for, push_calibration, push_setup_warnings, push_speakers, relink,
    reset_level_check, reset_meter, restart_monitor, scroll_to_selected, set_status, SessionInstallKind,
    SessionSelectTarget, Shared, ERROR, INFO, OK,
};
use crate::model::{evaluate, link_take, Position, Take};
use crate::session;
use crate::settings::Settings;
use crate::view;
use crate::AppWindow;
use slint::{ComponentHandle, SharedString};
use sph_core::live_reload::{DesktopSettingsPatch, SessionTakeDelta};
use std::path::Path;

pub(crate) type SessionDeltaDone = Box<dyn FnOnce(Result<(usize, usize, &'static str), String>) + Send + 'static>;

pub(crate) struct SettingsReloadOutcome {
    pub applied: Vec<String>,
    pub needs_rescore: bool,
}

pub(crate) fn apply_crossover_patch(settings: &mut Settings, hz: Option<i32>, auto: Option<bool>) -> bool {
    let mut changed = false;
    if let Some(hz) = hz {
        if hz <= 0 {
            settings.set_crossover_hz(None);
        } else {
            settings.set_crossover_hz(Some(hz.clamp(30, 200) as f64));
        }
        changed = true;
    }
    if let Some(auto) = auto {
        settings.set_crossover_auto(auto);
        changed = true;
    }
    changed
}

pub(crate) fn resolve_live_position_selector(positions: &[Position], active: &[usize], selector: &str) -> Option<usize> {
    let trimmed = selector.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "latest" | "last" | "newest" => active.last().copied(),
        "best" | "leader" => None,
        _ => {
            if let Ok(i) = trimmed.parse::<usize>() {
                (i < positions.len() && !positions[i].hidden).then_some(i)
            } else {
                positions
                    .iter()
                    .position(|p| !p.hidden && p.name == trimmed)
                    .or_else(|| positions.iter().position(|p| !p.hidden && p.name.to_ascii_lowercase() == lower))
            }
        }
    }
}

/// Apply a partial desktop settings update live in the running Measure workspace and persist to
/// `settings.json`. Pass `run_rescore = false` when a session/delta worker will evaluate right
/// after this call.
pub(crate) fn live_reload_settings(
    ui: &AppWindow,
    shared: &Shared,
    patch: DesktopSettingsPatch,
    run_rescore: bool,
) -> Result<SettingsReloadOutcome, String> {
    if patch.is_empty() {
        return Ok(SettingsReloadOutcome { applied: Vec::new(), needs_rescore: false });
    }

    let (applied, shelf_changed, needs_rescore, has_positions) = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.reanalysing {
            return Err("SweepSpot is busy with another measurement or re-analysis.".into());
        }

        let mut applied = Vec::new();
        let mut output_state_changed = false;
        let mut xover_changed = false;
        let mut shelf_changed: Option<i32> = None;
        let mut needs_rescore = false;

        let req_in = patch.input_id.clone();
        let req_out = patch.output_id.clone();
        let devices_changed = if req_in.is_some() || req_out.is_some() {
            sync_device_selection(ui, &mut st, req_in.as_deref(), req_out.as_deref())?
        } else {
            false
        };
        if req_in.is_some() {
            applied.push("input_id".to_string());
        }
        if req_out.is_some() {
            applied.push("output_id".to_string());
        }

        let active_out_id = st.settings.output_id.clone().unwrap_or_else(|| st.output_id());

        if let Some(map) = patch.enabled_channels {
            for (k, v) in map {
                if k == active_out_id {
                    output_state_changed = true;
                }
                st.settings.enabled_channels.insert(k, v);
            }
            applied.push("enabled_channels".to_string());
        }

        if let Some(map) = patch.roles {
            for (k, v) in map {
                if k == active_out_id {
                    output_state_changed = true;
                }
                st.settings.roles.insert(k, v);
            }
            applied.push("roles".to_string());
        }

        if let Some(map) = patch.stereo_sub {
            for (k, v) in map {
                if k == active_out_id {
                    output_state_changed = true;
                }
                st.settings.stereo_sub.insert(k, v);
            }
            applied.push("stereo_sub".to_string());
        }

        if apply_crossover_patch(&mut st.settings, patch.crossover_hz, patch.crossover_auto) {
            xover_changed = true;
            needs_rescore = true;
            if patch.crossover_hz.is_some() {
                applied.push("crossover_hz".to_string());
            }
            if patch.crossover_auto.is_some() {
                applied.push("crossover_auto".to_string());
            }
        }

        if let Some(mode) = patch.crossover_mode {
            st.settings.crossover_mode = mode;
            xover_changed = true;
            needs_rescore = true;
            applied.push("crossover_mode".to_string());
        }

        if let Some(db) = patch.bass_shelf_db {
            let shelf = db.clamp(0, 10);
            if st.settings.bass_shelf_db != shelf {
                st.settings.bass_shelf_db = shelf;
                shelf_changed = Some(shelf);
                needs_rescore = true;
            }
            applied.push("bass_shelf_db".to_string());
        }

        if !devices_changed && output_state_changed {
            output_changed(ui, &mut st);
            push_setup_warnings(ui, &st);
        }

        if xover_changed {
            crate::measure_sub::sync_setup_props(ui, &st);
        }
        if let Some(shelf) = shelf_changed {
            ui.set_bass_shelf_index(shelf);
        }

        st.settings.save();
        (applied, shelf_changed, needs_rescore, !st.positions.is_empty())
    };

    if let Some(shelf) = shelf_changed {
        crate::planner_view::set_bass_shelf_db(ui, shelf);
        crate::eq_view::set_bass_shelf_db(ui, shelf);
    }
    if run_rescore && needs_rescore && has_positions {
        options_changed(ui, shared);
    }
    Ok(SettingsReloadOutcome { applied, needs_rescore })
}

fn sync_device_selection(
    ui: &AppWindow,
    st: &mut super::State,
    want_in: Option<&str>,
    want_out: Option<&str>,
) -> Result<bool, String> {
    let missing_in = want_in.is_some_and(|id| !st.inputs.iter().any(|d| d.id == id));
    let missing_out = want_out.is_some_and(|id| !st.outputs.iter().any(|d| d.id == id));
    if missing_in || missing_out {
        st.monitor = None;
        st.inputs = sph_audio::list_devices(true);
        st.outputs = sph_audio::list_devices(false);
        ui.set_input_devices(model(st.inputs.iter().map(|d| SharedString::from(d.display_name())).collect()));
        ui.set_output_devices(model(st.outputs.iter().map(|d| SharedString::from(d.display_name())).collect()));
    }

    let in_idx = match want_in {
        Some(id) => Some(
            st.inputs
                .iter()
                .position(|d| d.id == id)
                .ok_or_else(|| format!("unknown input device id '{id}'"))?,
        ),
        None => None,
    };
    let out_idx = match want_out {
        Some(id) => Some(
            st.outputs
                .iter()
                .position(|d| d.id == id)
                .ok_or_else(|| format!("unknown output device id '{id}'"))?,
        ),
        None => None,
    };

    let prev_in = st.input;
    let prev_out = st.output;
    if let Some(idx) = in_idx {
        st.input = idx;
    }
    if let Some(idx) = out_idx {
        st.output = idx;
    }
    if in_idx.is_some() && out_idx.is_none() {
        pair_devices_for_input(st);
    } else if out_idx.is_some() && in_idx.is_none() {
        pair_devices_for_output(st);
    }

    let changed = st.input != prev_in || st.output != prev_out;
    if changed {
        let had_pending = st.pending_mains.take().is_some();
        st.mains_baseline = None;
        st.settings.input_id = st.inputs.get(st.input).map(|d| d.id.clone());
        st.settings.output_id = st.outputs.get(st.output).map(|d| d.id.clone());
        ui.set_input_index(st.input as i32);
        ui.set_output_index(st.output as i32);
        if st.output != prev_out {
            output_changed(ui, st);
        } else {
            push_speakers(ui, st);
        }
        if had_pending {
            cleanup_aborted_capture(st, true);
        }
        reset_level_check(ui, st);
        reset_meter(st);
        restart_monitor(st);
        push_setup_warnings(ui, st);
    }
    Ok(changed)
}

/// Apply one newly measured take incrementally without re-parsing `autosave.sphs` or rebuilding
/// previous positions' FFTs and assessments. Falls back to loading `fallback_session_path` if
/// the desktop session has diverged from MCP's session.
pub(crate) fn live_reload_take_delta(
    ui: &AppWindow,
    shared: &Shared,
    delta: SessionTakeDelta,
    force_rescore_all: bool,
    on_done: SessionDeltaDone,
) {
    let (matches_new, matches_append) = {
        let st = shared.lock().unwrap();
        if st.busy || st.reanalysing {
            on_done(Err("SweepSpot is busy with another measurement or re-analysis.".into()));
            return;
        }
        let m_new = delta.is_new_position
            && st.positions.len() + 1 == delta.expected_total_positions
            && delta.position_index == st.positions.len();
        let m_app = !delta.is_new_position
            && st.positions.len() == delta.expected_total_positions
            && st
                .positions
                .get(delta.position_index)
                .is_some_and(|p| p.name == delta.position_name && p.takes.len() + 1 == delta.expected_position_takes);
        (m_new, m_app)
    };

    if !matches_new && !matches_append {
        if let Some(ref fb) = delta.fallback_session_path {
            if let Ok(file) = session::load(fb) {
                let is_autosave = is_autosave_path(fb);
                let is_demo_autosave = session::autosave_path(true).is_some_and(|a| same_path(fb, &a));
                let bind = (!is_autosave).then(|| fb.clone());
                install_session_selecting(
                    ui,
                    shared,
                    file,
                    bind,
                    SessionInstallKind::LiveReload { is_demo_autosave },
                    SessionSelectTarget::Index(delta.position_index),
                    Some(Box::new(move |res| {
                        on_done(res.map(|(p, t)| (p, t, "full_fallback")));
                    })),
                );
                return;
            }
        }
        on_done(Err("Desktop session has diverged from MCP session; run a full session sync instead.".into()));
        return;
    }

    let (mut positions, opts, version, cal, rebuild_all) = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.reanalysing {
            on_done(Err("SweepSpot is busy with another measurement or re-analysis.".into()));
            return;
        }
        let mut cal_changed = false;
        if let Some(ref c) = delta.calibration {
            if st.calibration.as_ref().map(|x| x.fingerprint()) != Some(c.fingerprint()) {
                st.calibration = Some(c.clone());
                push_calibration(ui, &st);
                cal_changed = true;
            }
        }
        if let Some(ref g) = delta.geometry {
            if st.geometry.is_none() {
                st.geometry = Some(g.clone());
            }
        }
        st.next_position = st.next_position.max(delta.next_position);
        let rebuild_all = force_rescore_all || cal_changed;
        if rebuild_all {
            st.version += 1;
        }
        st.room.invalidate();
        st.busy = true;
        st.reanalysing = true;
        ui.set_busy(true);
        ui.set_reanalysing(true);
        let positions = std::mem::take(&mut st.positions);
        (positions, st.options(), st.version, st.calibration.clone(), rebuild_all)
    };

    let pos_name_status = delta.position_name.clone();
    set_status(ui, INFO, format!("Live-loading {pos_name_status}…"));

    let weak = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        // Borrow `&mut positions` inside `catch_unwind` so a worker panic never drops user positions.
        let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if rebuild_all {
                for p in &mut positions {
                    for t in &mut p.takes {
                        t.rebuild(cal.as_ref(), &opts);
                    }
                    p.invalidate_caches();
                }
            }
            let new_take = Take::new(delta.take, cal.as_ref(), &opts);
            let (target_idx, target_take_idx) = if matches_append && delta.position_index < positions.len() {
                let p = &mut positions[delta.position_index];
                if !delta.note.is_empty() {
                    p.note = delta.note;
                }
                p.takes.push(new_take);
                (delta.position_index, p.takes.len() - 1)
            } else {
                let mut p = Position::new(delta.position_name, new_take);
                p.note = delta.note;
                positions.push(p);
                (positions.len() - 1, 0)
            };

            if rebuild_all {
                relink(&mut positions, cal.as_ref(), &opts);
            } else {
                link_single_take(&mut positions, target_idx, target_take_idx, cal.as_ref(), &opts);
            }
            let ranking = evaluate(&mut positions, cal.as_ref(), &opts, version);
            let total_takes: usize = positions.iter().map(|p| p.takes.len()).sum();
            (ranking, target_idx, total_takes)
        }));

        let _ = weak.upgrade_in_event_loop(move |ui| {
            let again = {
                let mut st = shared.lock().unwrap();
                st.positions = positions;
                st.busy = false;
                st.reanalysing = false;
                ui.set_busy(false);
                ui.set_reanalysing(false);
                match worked {
                    Ok((ranking, target_idx, total_takes)) => {
                        let n = st.positions.len();
                        st.ranking = ranking;
                        st.deleted_undo = None;
                        super::ui_extras::dismiss_measure_toast(&ui);
                        st.clear_multi_select();
                        st.selected = Some(target_idx);
                        st.selection_anchor = Some(target_idx);
                        ui.global::<crate::MeasureUi>().set_results_tab(0);
                        view::push_all(&ui, &st);
                        push_speakers(&ui, &st);
                        crate::eq_view::refresh_with_state(&ui, &st);
                        set_status(&ui, OK, format!("Live-reloaded {pos_name_status} ({n} positions)."));
                        scroll_to_selected(&ui, &st);
                        on_done(Ok((n, total_takes, "delta")));
                    }
                    Err(_) => {
                        view::push_all(&ui, &st);
                        push_speakers(&ui, &st);
                        set_status(&ui, ERROR, "Failed to apply live measurement delta.");
                        on_done(Err("Failed to apply live measurement delta.".into()));
                    }
                }
                std::mem::take(&mut st.reanalyse_again)
            };
            if again {
                options_changed(&ui, &shared);
            } else {
                view::maybe_compute_room(&ui, &shared);
            }
        });
    });
}

fn link_single_take(
    positions: &mut [Position],
    pos_idx: usize,
    take_idx: usize,
    cal: Option<&sph_core::calibration::Calibration>,
    opts: &crate::model::Options,
) {
    let prev = previous_for(positions, pos_idx, take_idx);
    let (before, rest) = positions.split_at_mut(pos_idx);
    let (takes_before, takes_rest) = rest[0].takes.split_at_mut(take_idx);
    let prev_take: Option<&Take> = match prev {
        Some((pi, pk)) if pi < pos_idx => before.get(pi).and_then(|p| p.takes.get(pk)),
        Some((pi, pk)) if pi == pos_idx && pk < take_idx => takes_before.get(pk),
        _ => None,
    };
    let t = &mut takes_rest[0];
    t.link = None;
    if t.data.ref_distance_m.is_none() {
        t.distances.clear();
    }
    link_take(t, prev_take, cal, opts);
}

/// Select a specific position in Measure mode (`"latest"`, `"best"`, 0-based index, or name)
/// and scroll it into view.
pub(crate) fn live_select_position(ui: &AppWindow, shared: &Shared, selector: &str) -> Result<(usize, String), String> {
    let trimmed = selector.trim();
    if trimmed.is_empty() {
        return Err("empty position selector".into());
    }
    let chosen = {
        let mut st = shared.lock().unwrap();
        if st.positions.is_empty() {
            return Err("no measured positions in the current session".into());
        }
        let active = view::active_indices(&st);
        let lower = trimmed.to_ascii_lowercase();
        let idx = if matches!(lower.as_str(), "best" | "leader") {
            view::best_index(&st).or_else(|| active.last().copied())
        } else {
            resolve_live_position_selector(&st.positions, &active, trimmed)
        }
        .ok_or_else(|| format!("no position matching '{trimmed}' in the current session"))?;

        let name = st.positions[idx].name.clone();
        st.clear_multi_select();
        st.selected = Some(idx);
        st.selection_anchor = Some(idx);
        ui.global::<crate::MeasureUi>().set_results_tab(0);
        view::push_all(ui, &st);
        push_speakers(ui, &st);
        crate::eq_view::refresh_with_state(ui, &st);
        scroll_to_selected(ui, &st);
        (idx, name)
    };
    view::maybe_compute_room(ui, shared);
    Ok(chosen)
}

/// Set the Measure A/B comparison target (`"none"`, `"best"`, 0-based index, or position name).
pub(crate) fn live_set_compare(
    ui: &AppWindow,
    shared: &Shared,
    selector: &str,
) -> Result<Option<(usize, String)>, String> {
    let trimmed = selector.trim();
    let lower = trimmed.to_ascii_lowercase();
    let out = {
        let mut st = shared.lock().unwrap();
        if lower.is_empty() || matches!(lower.as_str(), "none" | "off" | "clear") {
            st.compare = None;
            st.settings.compare_best = false;
            st.settings.save();
            view::push_positions(ui, &st);
            view::push_results(ui, &st);
            Ok(None)
        } else if matches!(lower.as_str(), "best" | "leader") {
            st.compare = None;
            st.settings.compare_best = true;
            st.settings.save();
            let resolved = view::best_index(&st).map(|idx| (idx, st.positions[idx].name.clone()));
            view::push_positions(ui, &st);
            view::push_results(ui, &st);
            Ok(resolved)
        } else {
            let active = view::active_indices(&st);
            let idx = resolve_live_position_selector(&st.positions, &active, trimmed)
                .ok_or_else(|| format!("no compare position matching '{trimmed}' in the current session"))?;
            st.compare = Some(idx);
            st.settings.compare_best = false;
            st.settings.save();
            let name = st.positions[idx].name.clone();
            view::push_positions(ui, &st);
            view::push_results(ui, &st);
            Ok(Some((idx, name)))
        }
    };
    view::maybe_compute_room(ui, shared);
    out
}

/// Switch the Measure results graph tab (`0`=response, `1`=system, `2`=time_frequency, `3`=room).
pub(crate) fn live_set_graph_tab(ui: &AppWindow, shared: &Shared, tab_index: i32) {
    let idx = tab_index.clamp(0, 3);
    {
        let mut st = shared.lock().unwrap();
        ui.set_graph_tab(idx);
        st.settings.graph_tab = idx;
        st.settings.save();
        if !st.reanalysing {
            view::push_positions(ui, &st);
            view::push_results(ui, &st);
        }
    }
    view::maybe_compute_room(ui, shared);
}

/// Switch an already-running SweepSpot window into Demo Mode using the requested demo output device.
pub(crate) fn live_select_demo_devices(
    ui: &AppWindow,
    shared: &Shared,
    output_id: Option<&str>,
) -> Result<String, String> {
    let chosen_out = {
        let mut st = shared.lock().unwrap();
        if st.busy || st.reanalysing {
            return Err("SweepSpot is busy with a measurement or re-analysis.".into());
        }
        if st.inputs.is_empty() || st.outputs.is_empty() {
            super::refresh_devices(ui, &mut st);
        }
        let in_idx = st
            .inputs
            .iter()
            .position(|d| d.id == sph_audio::DEMO_ID)
            .or_else(|| st.inputs.iter().position(|d| d.is_demo()))
            .ok_or("no simulated demo input device available")?;
        let wanted_out = output_id.unwrap_or(sph_audio::DEMO_SURROUND_ID);
        let out_idx = st
            .outputs
            .iter()
            .position(|d| d.id == wanted_out)
            .or_else(|| st.outputs.iter().position(|d| d.is_demo()))
            .ok_or("no simulated demo output device available")?;
        st.input = in_idx;
        st.output = out_idx;
        let out_id = st.outputs[out_idx].id.clone();
        st.demo_session = true;
        st.settings.input_id = Some(st.inputs[in_idx].id.clone());
        st.settings.output_id = Some(out_id.clone());
        ui.set_input_index(in_idx as i32);
        ui.set_output_index(out_idx as i32);
        output_changed(ui, &mut st);
        st.geometry = Some(sph_audio::demo::geometry_for(&out_id));
        st.room.invalidate();
        reset_level_check(ui, &mut st);
        reset_meter(&mut st);
        restart_monitor(&mut st);
        push_setup_warnings(ui, &st);
        view::push_room(ui, &st);
        st.settings.save();
        set_status(ui, OK, "Demo room synced — ready to measure simulated speakers.");
        out_id
    };
    view::maybe_compute_room(ui, shared);
    Ok(chosen_out)
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn is_autosave_path(path: &Path) -> bool {
    session::autosave_path(false).is_some_and(|a| same_path(path, &a))
        || session::autosave_path(true).is_some_and(|a| same_path(path, &a))
}
