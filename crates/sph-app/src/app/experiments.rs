//! Experiment tracking callbacks, room-revision auto-linking, baseline pinning, filtering,
//! inline renaming, and cross-session `.sphs` reference import for Measure mode.

use super::*;
use crate::model::{evaluate, Position};
use crate::view;
use crate::{AppWindow, MeasureUi};
use slint::{ComponentHandle, Weak};
use sph_core::experiment::{default_position_name, sanitize_position_name, CANONICAL_CHANGE_TAGS};
use sph_core::session_file;
use std::sync::Arc;

/// Attach active Room Planner revision, sticky system/software settings, and selected change tags
/// to a newly measured position. Clears one-shot `pending_change_tags` while keeping sticky
/// system/software settings for the next run.
pub(super) fn attach_experiment_on_new_position(ui: &AppWindow, st: &mut State, pos: &mut Position, pos_num: u32) {
    let captured = crate::planner_view::capture_active_revision();
    if let Some(cap) = captured {
        if let Some(hash) = cap.rev.layout_hash.as_ref() {
            st.room_revisions.entry(hash.clone()).or_insert(cap.layout_json);
        }
        pos.name = default_position_name(pos_num, Some(&cap.rev));
        pos.experiment.room_revision = Some(cap.rev);
    }
    pos.experiment.change_tags = std::mem::take(&mut st.pending_change_tags);
    pos.experiment.system_settings = st.pending_system_settings.trim().to_string();
    pos.experiment.software_settings = st.pending_software_settings.trim().to_string();
    push_measure_room_banner(ui, st);
}

/// Sync the pre-measurement Room Revision & Context strip from the live Room Planner and `State`.
pub(super) fn push_measure_room_banner(ui: &AppWindow, st: &State) {
    let mg = ui.global::<MeasureUi>();
    if let Some(cap) = crate::planner_view::capture_active_revision() {
        let name = cap.rev.snapshot_name.trim();
        let label = if name.is_empty() { "Unsaved room".to_string() } else { name.to_string() };
        mg.set_pending_room_label(label.into());
        mg.set_pending_room_modified(cap.rev.modified);
    } else {
        mg.set_pending_room_label("".into());
        mg.set_pending_room_modified(false);
    }
    let flags: Vec<bool> = CANONICAL_CHANGE_TAGS
        .iter()
        .map(|t| st.pending_change_tags.iter().any(|x| x.eq_ignore_ascii_case(t)))
        .collect();
    mg.set_pending_change_tags(model(flags));
    mg.set_pending_system_settings(st.pending_system_settings.clone().into());
    mg.set_pending_software_settings(st.pending_software_settings.clone().into());
}

fn toggle_vec_tag(list: &mut Vec<String>, tag: &str) {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(idx) = list.iter().position(|t| t.eq_ignore_ascii_case(trimmed)) {
        list.remove(idx);
    } else {
        list.push(trimmed.to_string());
    }
}

pub(super) fn connect(ui: &AppWindow, shared: &Shared) {
    let mg = ui.global::<MeasureUi>();

    // ---- Rename position ----
    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        mg.on_rename_position(move |id, raw_name| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            if st.reanalysing {
                return;
            }
            let Some(clean) = sanitize_position_name(&raw_name) else { return };
            let target_idx = if id < 0 { st.selected } else { usize::try_from(id).ok() };
            if let Some(pos) = target_idx.and_then(|idx| st.positions.get_mut(idx)) {
                pos.name = clean;
                st.touch();
                view::push_positions(&ui, &st);
                view::push_results(&ui, &st);
            }
        });
    }

    // ---- Pin / unpin baseline ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_toggle_pin_baseline(move |id| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            if st.reanalysing {
                return;
            }
            let Ok(idx) = usize::try_from(id) else { return };
            if idx >= st.positions.len() {
                return;
            }
            let now_pinned = !st.positions[idx].experiment.pinned_baseline;
            for (i, p) in st.positions.iter_mut().enumerate() {
                p.experiment.pinned_baseline = now_pinned && i == idx;
            }
            if now_pinned && st.selected != Some(idx) {
                st.compare = Some(idx);
            }
            st.touch();
            view::push_positions(&ui, &st);
            view::push_results(&ui, &st);
        });
    }

    // ---- Pre-measurement tags & sticky system/software settings ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_pending_tag_toggled(move |tag| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            toggle_vec_tag(&mut st.pending_change_tags, &tag);
            push_measure_room_banner(&ui, &st);
        });
    }
    {
        let sh = shared.clone();
        mg.on_pending_system_edited(move |text| {
            sh.lock().unwrap().pending_system_settings = text.to_string();
        });
    }
    {
        let sh = shared.clone();
        mg.on_pending_software_edited(move |text| {
            sh.lock().unwrap().pending_software_settings = text.to_string();
        });
    }

    // ---- Quick-save live Room Planner snapshot without leaving Measure ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_quick_save_room_revision(move |raw_name| {
            let Some(ui) = weak.upgrade() else { return };
            match crate::planner_view::quick_save_snapshot_from_measure(&ui, &raw_name) {
                Ok(saved_name) => {
                    let st = sh.lock().unwrap();
                    push_measure_room_banner(&ui, &st);
                    set_status(&ui, OK, format!("Saved room revision \"{saved_name}\"."));
                }
                Err(e) => set_status(&ui, WARN, e),
            }
        });
    }

    connect_position_context_and_filters(&mg, ui, shared);
    connect_import_and_jump(&mg, ui, shared);
}

fn connect_position_context_and_filters(mg: &MeasureUi<'_>, ui: &AppWindow, shared: &Shared) {
    // ---- Edit tags & settings on the selected position ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_position_tag_toggled(move |tag| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            if st.reanalysing {
                return;
            }
            if let Some(pos) = st.selected.and_then(|s| st.positions.get_mut(s)) {
                pos.experiment.toggle_tag(&tag);
                st.touch();
                view::push_positions(&ui, &st);
                view::push_results(&ui, &st);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_position_system_edited(move |text| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            if st.reanalysing {
                return;
            }
            if let Some(pos) = st.selected.and_then(|s| st.positions.get_mut(s)) {
                pos.experiment.system_settings = text.trim().to_string();
                st.touch();
                view::push_positions(&ui, &st);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_position_software_edited(move |text| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            if st.reanalysing {
                return;
            }
            if let Some(pos) = st.selected.and_then(|s| st.positions.get_mut(s)) {
                pos.experiment.software_settings = text.trim().to_string();
                st.touch();
                view::push_positions(&ui, &st);
            }
        });
    }

    // ---- Search / filter / group positions ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_filter_query_edited(move |q| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            st.pos_filter_query = q.to_string();
            view::push_positions(&ui, &st);
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_filter_revision_changed(move |idx| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            let opts = view::experiment_revision_filter_values(&st);
            st.pos_filter_revision =
                if idx <= 0 { String::new() } else { opts.get((idx - 1) as usize).cloned().unwrap_or_default() };
            view::push_positions(&ui, &st);
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_filter_tag_changed(move |idx| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            st.pos_filter_tag = if idx <= 0 {
                String::new()
            } else {
                CANONICAL_CHANGE_TAGS.get((idx - 1) as usize).map(|s| (*s).to_string()).unwrap_or_default()
            };
            view::push_positions(&ui, &st);
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_group_by_revision_toggled(move |enabled| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            st.pos_group_by_revision = enabled;
            view::push_positions(&ui, &st);
        });
    }
}

fn connect_import_and_jump(mg: &MeasureUi<'_>, ui: &AppWindow, shared: &Shared) {
    // ---- Open / diff frozen room layout in Room Planner ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_load_position_room(move |id| {
            let Some(ui) = weak.upgrade() else { return };
            let target = {
                let st = sh.lock().unwrap();
                let idx = usize::try_from(id).ok().or(st.selected);
                idx.and_then(|i| st.positions.get(i)).and_then(|p| {
                    let hash = p.experiment.room_revision.as_ref()?.layout_hash.as_ref()?;
                    let json = st.room_revisions.get(hash)?.clone();
                    Some((json, p.name.clone()))
                })
            };
            match target {
                Some((json, label)) => {
                    if let Err(e) = crate::planner_view::load_revision_in_planner(&ui, &json, &label) {
                        set_status(&ui, ERROR, e);
                    }
                }
                None => set_status(&ui, INFO, "No frozen Room Planner layout is linked to this position."),
            }
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_compare_position_room(move |id| {
            let Some(ui) = weak.upgrade() else { return };
            let target = {
                let st = sh.lock().unwrap();
                let idx = usize::try_from(id).ok().or(st.selected);
                idx.and_then(|i| st.positions.get(i)).and_then(|p| {
                    let hash = p.experiment.room_revision.as_ref()?.layout_hash.as_ref()?;
                    let json = st.room_revisions.get(hash)?.clone();
                    Some((json, p.name.clone()))
                })
            };
            match target {
                Some((json, label)) => {
                    if let Err(e) = crate::planner_view::compare_revision_in_planner(&ui, &json, &label) {
                        set_status(&ui, ERROR, e);
                    }
                }
                None => set_status(&ui, INFO, "No frozen Room Planner layout is linked to this position."),
            }
        });
    }

    // ---- Jump from a bass peak/null pill to Planner Standing Waves ----
    {
        let weak = ui.as_weak();
        mg.on_inspect_mode_in_planner(move |freq_hz| {
            let Some(ui) = weak.upgrade() else { return };
            crate::planner_view::jump_to_standing_wave(&ui, freq_hz as f64);
        });
    }

    // ---- Import a single reference position from another `.sphs` session ----
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        mg.on_import_reference_session(move || {
            let Some(ui) = weak.upgrade() else { return };
            let sh_dlg = sh.clone();
            crate::file_dialog::pick_file(
                &ui,
                |d| {
                    d.set_title("Import reference position from session")
                        .add_filter("SweepSpot session", &[session_file::EXTENSION])
                        .add_filter("All files", &["*"])
                },
                move |ui, path| {
                    let file = match session_file::load(&path) {
                        Ok(f) => f,
                        Err(e) => {
                            set_status(&ui, ERROR, format!("Could not read reference session: {e}"));
                            return;
                        }
                    };
                    let file_name =
                        path.file_name().map_or_else(|| "file".to_string(), |n| n.to_string_lossy().to_string());
                    let (cal, opts, ver) = {
                        let st = sh_dlg.lock().unwrap();
                        if st.busy || st.reanalysing {
                            set_status(&ui, WARN, "Wait for the current operation to finish first.");
                            return;
                        }
                        (st.calibration.clone(), st.options(), st.version)
                    };
                    let active_data: Vec<session_file::PositionData> =
                        file.positions.into_iter().filter(|p| !p.hidden && !p.takes.is_empty()).collect();
                    if active_data.is_empty() {
                        set_status(&ui, WARN, format!("{file_name} has no active measured positions."));
                        return;
                    }
                    let room_revs = file.room_revisions;
                    let weak_cb = ui.as_weak();
                    let sh_cb = sh_dlg.clone();
                    std::thread::spawn(move || {
                        let mut loaded: Vec<Position> = active_data
                            .into_iter()
                            .filter_map(|d| Position::from_data(d, cal.as_ref(), &opts))
                            .collect();
                        let _ = evaluate(&mut loaded, cal.as_ref(), &opts, ver);
                        let best = loaded
                            .iter()
                            .enumerate()
                            .max_by(|(_, a), (_, b)| a.score().unwrap_or(-1.0).total_cmp(&b.score().unwrap_or(-1.0)))
                            .map(|(i, _)| i);
                        let picked = best.map(|i| loaded.swap_remove(i));
                        let _ = weak_cb.upgrade_in_event_loop(move |ui| {
                            let Some(mut pos) = picked else { return };
                            let mut st = sh_cb.lock().unwrap();
                            pos.experiment.imported_ref = true;
                            if let Some(hash) =
                                pos.experiment.room_revision.as_ref().and_then(|r| r.layout_hash.as_ref())
                            {
                                if let Some(json) = room_revs.get(hash) {
                                    st.room_revisions.entry(hash.clone()).or_insert_with(|| json.clone());
                                }
                            }
                            let orig = pos.name.clone();
                            pos.name = format!("Ref: {orig}");
                            let idx = st.positions.len();
                            st.positions.push(pos);
                            reevaluate(&mut st);
                            st.compare = Some(idx);
                            st.touch();
                            view::push_all(&ui, &st);
                            set_status(
                                &ui,
                                OK,
                                format!("Imported reference \"{orig}\" from {file_name} and pinned as VS baseline."),
                            );
                        });
                    });
                },
            );
        });
    }
    let _ = Arc::new(());
}
