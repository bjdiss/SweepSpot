//! UI callback wiring for positions, compare mode, notes, measurements, and room sync.

use super::*;
use crate::view;
use crate::{AppWindow, MeasureUi};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::room::Point3;
use std::sync::atomic::Ordering;

macro_rules! on_m {
    ($ui_ref:expr, $shared_ref:expr, $setter:ident, |$ui:ident, $st:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
        let weak: Weak<AppWindow> = $ui_ref.as_weak();
        let shared = $shared_ref.clone();
        $ui_ref.global::<MeasureUi>().$setter(move |$($arg: $ty),*| {
            let Some($ui) = weak.upgrade() else { return };
            #[allow(unused_mut)]
            let mut guard = shared.lock().unwrap();
            let $st: &mut State = &mut guard;
            $body
        });
    }};
}

macro_rules! on_m_shared {
    ($ui_ref:expr, $shared_ref:expr, $setter:ident, |$ui:ident, $sh:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
        let weak: Weak<AppWindow> = $ui_ref.as_weak();
        let shared = $shared_ref.clone();
        $ui_ref.global::<MeasureUi>().$setter(move |$($arg: $ty),*| {
            let Some($ui) = weak.upgrade() else { return };
            let $sh = &shared;
            $body
        });
    }};
}

pub(super) fn connect_positions(ui: &AppWindow, shared: &Shared) {
    connect_selection_and_compare(ui, shared);
    super::multi_select::connect(ui, shared);
    connect_notes_and_stash(ui, shared);
    connect_delete_position(ui, shared);
    connect_actions_and_room(ui, shared);
}

fn connect_selection_and_compare(ui: &AppWindow, shared: &Shared) {
    on_m!(ui, shared, on_focus_changed, |ui, st, index: i32| {
        if st.reanalysing {
            return;
        }
        st.focus = if index <= 0 { None } else { view::all_channels(st).get(index as usize - 1).map(|(ch, _)| *ch) };
        view::push_positions(&ui, st);
        view::push_results(&ui, st);
        if let Some(b) = view::best_index(st).and_then(|id| view::visible_index(st, id)) {
            ui.invoke_scroll_positions_to(b as i32);
        }
    });

    on_m_shared!(ui, shared, on_select_position, |ui, shared, index: i32| {
        {
            let mut st = shared.lock().unwrap();
            if index < 0 || index as usize >= st.positions.len() || st.positions[index as usize].hidden {
                return;
            }
            let id = index as usize;
            st.clear_multi_select();
            st.selected = Some(id);
            st.selection_anchor = Some(id);
            view::push_positions(&ui, &st);
            view::push_results(&ui, &st);
            push_speakers(&ui, &st);
            if let Some(vis) = view::visible_index(&st, id) {
                ui.invoke_scroll_positions_to(vis as i32);
            }
        }
        view::maybe_compute_room(&ui, shared);
    });

    on_m_shared!(ui, shared, on_step_position, |ui, shared, delta: i32| {
        {
            let mut st = shared.lock().unwrap();
            let active = view::active_indices(&st);
            if active.is_empty() {
                return;
            }
            let next_vis = match st.selected.and_then(|s| active.iter().position(|&id| id == s)) {
                Some(cur) => (cur as i32 + delta).clamp(0, active.len() as i32 - 1) as usize,
                None => 0,
            };
            let next_id = active[next_vis];
            let had_multi = !st.multi_selected.is_empty();
            if st.selected == Some(next_id) && !had_multi {
                return;
            }
            st.clear_multi_select();
            st.selected = Some(next_id);
            st.selection_anchor = Some(next_id);
            view::push_positions(&ui, &st);
            view::push_results(&ui, &st);
            push_speakers(&ui, &st);
            ui.invoke_scroll_positions_to(next_vis as i32);
        }
        view::maybe_compute_room(&ui, shared);
    });

    on_m!(ui, shared, on_toggle_compare, |ui, st, index: i32| {
        if st.reanalysing || index < 0 || index as usize >= st.positions.len() || st.positions[index as usize].hidden {
            return;
        }
        let id = index as usize;
        if st.compare == Some(id) {
            st.compare = None;
            st.settings.compare_best = false;
            st.settings.save();
        } else if st.selected == Some(id) {
            // Clicking VS (or pressing C) on the selected position picks the best or previous
            // other active position so a single click/keypress starts a useful comparison.
            let target = view::leader(st)
                .filter(|&b| b != id)
                .or_else(|| view::prev_active(st, id))
                .or_else(|| view::active_indices(st).into_iter().find(|&i| i != id));
            st.compare = target;
        } else {
            st.compare = Some(id);
        }
        view::push_positions(&ui, st);
        view::push_results(&ui, st);
    });

    on_m!(ui, shared, on_compare_selected, |ui, st, index: i32| {
        if st.reanalysing {
            return;
        }
        let targets = view::compare_dropdown_targets(st);
        match index {
            i if i <= 0 => {
                st.compare = None;
                st.settings.compare_best = false;
            }
            1 => {
                st.compare = None;
                st.settings.compare_best = true;
            }
            k => {
                if let Some(&pos_id) = targets.get((k - 2) as usize) {
                    st.compare = Some(pos_id);
                }
            }
        }
        st.settings.save();
        view::push_positions(&ui, st);
        view::push_results(&ui, st);
    });

    on_m_shared!(ui, shared, on_swap_compare, |ui, shared| {
        {
            let mut st = shared.lock().unwrap();
            if st.reanalysing {
                return;
            }
            let (Some(sel), Some(cmp)) = (st.selected, view::effective_compare(&st)) else { return };
            if sel == cmp {
                return;
            }
            st.clear_multi_select();
            st.selected = Some(cmp);
            st.selection_anchor = Some(cmp);
            st.compare = Some(sel);
            view::push_positions(&ui, &st);
            view::push_results(&ui, &st);
            push_speakers(&ui, &st);
            if let Some(vis) = view::visible_index(&st, cmp) {
                ui.invoke_scroll_positions_to(vis as i32);
            }
        }
        view::maybe_compute_room(&ui, shared);
    });

    on_m!(ui, shared, on_clear_compare, |ui, st| {
        st.compare = None;
        st.settings.compare_best = false;
        st.settings.save();
        if !st.reanalysing {
            view::push_positions(&ui, st);
            view::push_results(&ui, st);
        }
    });
}

fn connect_notes_and_stash(ui: &AppWindow, shared: &Shared) {
    on_m!(ui, shared, on_pending_note_edited, |ui, st, text: SharedString| {
        st.pending_note = text.to_string();
        let _ = ui;
    });

    on_m!(ui, shared, on_note_edited, |ui, st, text: SharedString| {
        if st.reanalysing {
            return;
        }
        if let Some(p) = st.selected.and_then(|s| st.positions.get_mut(s)) {
            p.note = text.to_string();
            st.touch();
            view::push_positions(&ui, st);
        }
    });

    on_m!(ui, shared, on_speaker_note_edited, |ui, st, channel: i32, text: SharedString| {
        if st.reanalysing {
            return;
        }
        if let Some(p) = st.selected.and_then(|s| st.positions.get_mut(s)) {
            p.speaker_notes.insert(channel.max(0) as usize, text.to_string());
            st.touch();
            view::push_positions(&ui, st);
        }
    });

    on_m_shared!(ui, shared, on_stash_position, |ui, sh, index: i32| {
        let i = index.max(0) as usize;
        let changed = {
            let mut st = sh.lock().unwrap();
            if i < st.positions.len() && can_mutate_positions(&st) && !st.positions[i].hidden {
                let name = st.positions[i].name.clone();
                st.positions[i].hidden = true;
                if st.compare == Some(i) {
                    st.compare = None;
                }
                if st.selected == Some(i) {
                    let active = view::active_indices(&st);
                    st.selected = active.iter().copied().rfind(|&id| id < i).or_else(|| active.first().copied());
                }
                st.clear_multi_select();
                st.selection_anchor = st.selected;
                st.deleted_undo = None;
                super::ui_extras::dismiss_measure_toast(&ui);
                let mut cleared = false;
                if st.sequence.as_ref().is_some_and(|seq| seq.position == i) {
                    st.sequence = None;
                    cleared = true;
                }
                if st.pending_mains.as_ref().is_some_and(|pm| match pm.kind {
                    Kind::Repeat { position, .. } | Kind::Point { position, .. } => position == i,
                    Kind::NewPosition => false,
                }) {
                    st.pending_mains = None;
                    cleared = true;
                }
                cleanup_aborted_capture(&mut st, cleared);
                if view::active_count(&st) == 0 {
                    ui.set_stash_expanded(true);
                }
                st.room.invalidate();
                st.version = st.version.wrapping_add(1);
                let opts = st.options();
                let cal = st.calibration.clone();
                relink(&mut st.positions, cal.as_ref(), &opts);
                reevaluate(&mut st);
                st.touch();
                view::push_all(&ui, &st);
                push_speakers(&ui, &st);
                set_status(&ui, INFO, format!("{name} hidden to stash (click Restore to show it again)."));
                true
            } else {
                false
            }
        };
        if changed {
            view::maybe_compute_room(&ui, sh);
        }
    });

    on_m_shared!(ui, shared, on_unstash_position, |ui, sh, index: i32| {
        let i = index.max(0) as usize;
        let changed = {
            let mut st = sh.lock().unwrap();
            if i < st.positions.len() && can_mutate_positions(&st) && st.positions[i].hidden {
                let name = st.positions[i].name.clone();
                st.positions[i].hidden = false;
                st.clear_multi_select();
                st.selected = Some(i);
                st.selection_anchor = Some(i);
                st.deleted_undo = None;
                super::ui_extras::dismiss_measure_toast(&ui);
                st.room.invalidate();
                st.version = st.version.wrapping_add(1);
                let opts = st.options();
                let cal = st.calibration.clone();
                relink(&mut st.positions, cal.as_ref(), &opts);
                reevaluate(&mut st);
                st.touch();
                view::push_all(&ui, &st);
                push_speakers(&ui, &st);
                if let Some(vis) = view::visible_index(&st, i) {
                    ui.invoke_scroll_positions_to(vis as i32);
                }
                set_status(&ui, OK, format!("{name} restored from stash."));
                true
            } else {
                false
            }
        };
        if changed {
            view::maybe_compute_room(&ui, sh);
        }
    });

    on_m_shared!(ui, shared, on_unstash_all, |ui, sh| {
        let changed = {
            let mut st = sh.lock().unwrap();
            if !can_mutate_positions(&st) {
                return;
            }
            let mut count = 0usize;
            for p in &mut st.positions {
                if p.hidden {
                    p.hidden = false;
                    count += 1;
                }
            }
            if count > 0 {
                if st.selected.is_none() {
                    st.selected = st.positions.len().checked_sub(1);
                }
                st.clear_multi_select();
                st.selection_anchor = st.selected;
                st.deleted_undo = None;
                super::ui_extras::dismiss_measure_toast(&ui);
                st.room.invalidate();
                st.version = st.version.wrapping_add(1);
                let opts = st.options();
                let cal = st.calibration.clone();
                relink(&mut st.positions, cal.as_ref(), &opts);
                reevaluate(&mut st);
                st.touch();
                view::push_all(&ui, &st);
                push_speakers(&ui, &st);
                set_status(
                    &ui,
                    OK,
                    format!("Restored {count} position{} from stash.", if count == 1 { "" } else { "s" }),
                );
                true
            } else {
                false
            }
        };
        if changed {
            view::maybe_compute_room(&ui, sh);
        }
    });
}

fn connect_delete_position(ui: &AppWindow, shared: &Shared) {
    on_m_shared!(ui, shared, on_delete_position, |ui, sh, index: i32| {
        let i = index.max(0) as usize;
        let changed = {
            let mut st = sh.lock().unwrap();
            if i < st.positions.len() && can_mutate_positions(&st) {
                let prev_selected = st.selected;
                let prev_compare = st.compare;
                let removed = st.positions.remove(i);
                let name = removed.name.clone();
                st.deleted_undo = Some(super::ui_extras::DeletedPositionUndo {
                    entries: vec![(i, removed)],
                    prev_selected,
                    prev_compare,
                });
                st.clear_multi_select();
                st.compare = match st.compare {
                    Some(c) if c == i => None,
                    Some(c) if c > i => Some(c - 1),
                    other => other,
                };
                st.selected = match st.selected {
                    Some(s) if s == i => {
                        let active = view::active_indices(&st);
                        active.iter().copied().rfind(|&id| id < i).or_else(|| active.first().copied())
                    }
                    Some(s) if s > i => Some(s - 1),
                    other => other.filter(|&s| s < st.positions.len() && !st.positions[s].hidden),
                };
                st.selection_anchor = st.selected;
                let mut cleared = false;
                if let Some(seq) = &mut st.sequence {
                    if seq.position == i {
                        st.sequence = None;
                        cleared = true;
                    } else if seq.position > i {
                        seq.position -= 1;
                    }
                }
                if let Some(pm) = &mut st.pending_mains {
                    match &mut pm.kind {
                        Kind::Repeat { position, .. } | Kind::Point { position, .. } => {
                            if *position == i {
                                st.pending_mains = None;
                                cleared = true;
                            } else if *position > i {
                                *position -= 1;
                            }
                        }
                        Kind::NewPosition => {}
                    }
                }
                cleanup_aborted_capture(&mut st, cleared);
                st.room.invalidate();
                st.version = st.version.wrapping_add(1);
                let opts = st.options();
                let cal = st.calibration.clone();
                relink(&mut st.positions, cal.as_ref(), &opts);
                reevaluate(&mut st);
                st.touch();
                view::push_all(&ui, &st);
                push_speakers(&ui, &st);
                set_status(&ui, INFO, format!("{name} deleted."));
                super::ui_extras::show_undo_toast(
                    &ui,
                    format!("Deleted {name}."),
                    super::ui_extras::UndoTarget::MeasureDelete,
                );
                true
            } else {
                false
            }
        };
        if changed {
            view::maybe_compute_room(&ui, sh);
        }
    });
}

fn connect_actions_and_room(ui: &AppWindow, shared: &Shared) {
    on_m!(ui, shared, on_moved_toggled, |ui, st, channel: i32| {
        let ch = channel.max(0) as usize;
        if !st.moved.remove(&ch) {
            st.moved.insert(ch);
        }
        push_speakers(&ui, st);
    });

    on_m!(ui, shared, on_moved_shortcut, |ui, st, digit: i32, shift: bool| {
        if st.is_simple_stereo() && view::active_count(st) > 0 && st.sequence.is_none() {
            let next = match digit {
                0 => StereoTuneMode::Both,
                1 => {
                    if st.stereo_tune == StereoTuneMode::Left {
                        StereoTuneMode::Both
                    } else {
                        StereoTuneMode::Left
                    }
                }
                2 => {
                    if st.stereo_tune == StereoTuneMode::Right {
                        StereoTuneMode::Both
                    } else {
                        StereoTuneMode::Right
                    }
                }
                _ => return,
            };
            apply_stereo_tune(&ui, st, next);
            return;
        }
        let chs = st.moved_chip_channels();
        if chs.is_empty() {
            return;
        }
        if digit == 0 {
            let all_checked = chs.iter().all(|c| st.moved.contains(c));
            st.moved.clear();
            if !all_checked {
                st.moved.extend(chs);
            }
        } else if let Some(&ch) = chs.get((digit - 1) as usize) {
            if shift {
                if !st.moved.remove(&ch) {
                    st.moved.insert(ch);
                }
            } else if st.moved.len() == 1 && st.moved.contains(&ch) {
                st.moved.clear();
            } else {
                st.moved.clear();
                st.moved.insert(ch);
            }
        }
        push_speakers(&ui, st);
    });

    on_m!(ui, shared, on_skip_points, |ui, st| {
        if st.sequence.take().is_some() {
            st.pending_mains = None;
            if st.is_demo_stereo_sub() {
                sph_audio::demo::set_shared_sub_muted(false);
            }
            resume_media(st);
            set_status(&ui, INFO, "Remaining mic points skipped. Put the mic back at the seat for the next position.");
            reset_demo_mic(st);
            push_speakers(&ui, st);
        }
    });

    on_m!(ui, shared, on_cancel, |ui, st| {
        if st.countdown.take().is_some() {
            ui.set_countdown_remaining(0);
            set_status(&ui, WARN, "Cancelled.");
            return;
        }
        st.cancel.store(true, Ordering::Relaxed);
        set_status(&ui, INFO, "Cancelling…");
    });

    on_m_shared!(ui, shared, on_measure, |ui, shared| {
        start_measure(&ui, shared, false);
    });
    on_m_shared!(ui, shared, on_repeat_position, |ui, shared| {
        start_measure(&ui, shared, true);
    });
    on_m_shared!(ui, shared, on_check_level, |ui, shared| {
        toggle_level_check(&ui, shared);
    });
    on_m_shared!(ui, shared, on_check_chain, |ui, shared| {
        start_chain_check(&ui, shared);
    });
    on_m_shared!(ui, shared, on_export_csv, |ui, shared| {
        view::export_csv(&ui, shared);
    });
    on_m_shared!(ui, shared, on_new_session, |ui, shared| {
        new_session(&ui, shared);
    });
    on_m_shared!(ui, shared, on_open_session, |ui, shared| {
        open_session(&ui, shared);
    });
    on_m_shared!(ui, shared, on_save_session, |ui, shared| {
        save_session_as(&ui, shared);
    });

    // ---- Room view (1-click sync from Room Planner + optional marker nudge) ----
    on_m_shared!(ui, shared, on_import_planner_room, |ui, shared| {
        let layout = crate::planner_view::current_layout();
        {
            let mut st = shared.lock().unwrap();
            if st.busy || st.reanalysing {
                return;
            }
            let geom = geometry_from_planner(&st, &layout);
            let summary = crate::planner_view::room_summary(geom.room);
            edit_geometry(&mut st, |g| *g = geom.clone());
            st.room.place_index = -1;
            ui.set_place_index(-1);
            view::push_positions(&ui, &st);
            view::push_results(&ui, &st);
            view::push_room(&ui, &st);
            set_status(&ui, OK, format!("Copied room from Room Planner ({summary})."));
        }
        view::maybe_compute_room(&ui, shared);
    });
    on_m_shared!(ui, shared, on_open_room_planner, |ui, _shared| {
        ui.set_app_mode(0);
        ui.invoke_app_mode_changed(0);
    });
    on_m_shared!(ui, shared, on_apply_room_calibration, |ui, shared| {
        let cal = {
            let st = shared.lock().unwrap();
            let sel = st.selected.filter(|s| *s < st.positions.len());
            let key_now = sel.map(|s| (s, st.positions[s].takes.len(), st.room.map_index, st.version, st.room.gen));
            st.room
                .cache
                .as_ref()
                .filter(|_| st.room.cache_key.is_some() && st.room.cache_key == key_now)
                .and_then(|p| p.calibration.clone())
        };
        let Some(cal) = cal else {
            set_status(&ui, WARN, "Wait for the room model fit to finish before applying calibration.");
            return;
        };
        match crate::planner_view::apply_room_calibration(cal) {
            Ok(msg) => set_status(&ui, OK, msg),
            Err(err) => set_status(&ui, WARN, err),
        }
    });
    on_m_shared!(ui, shared, on_room_show_ceiling_toggled, |ui, shared, show: bool| {
        ui.set_room_show_ceiling(show);
        let st = shared.lock().unwrap();
        view::push_room(&ui, &st);
    });
    on_m_shared!(ui, shared, on_room_clicked, |ui, shared, fx: f32, fy: f32| {
        {
            let mut st = shared.lock().unwrap();
            if st.busy || st.reanalysing {
                return;
            }
            let place = st.room.place_index;
            if place < 0 {
                return;
            }
            let targets = view::place_targets(&st);
            edit_geometry(&mut st, |g| {
                let x = fx as f64 * g.room.width;
                let y = fy as f64 * g.room.length;
                match place {
                    0 => g.listener = g.room.clamp(Point3 { x, y, z: g.listener.z }, 0.05),
                    k => {
                        if let Some(&(ch, _)) = targets.get(k as usize - 1) {
                            let z = g.speakers.get(&ch).map_or(1.0, |q| q.z);
                            g.speakers.insert(ch, g.room.clamp(Point3 { x, y, z }, 0.05));
                        }
                    }
                }
            });
            // Exit placement mode after one click so stray clicks never move markers accidentally.
            st.room.place_index = -1;
            ui.set_place_index(-1);
            view::push_positions(&ui, &st);
            view::push_results(&ui, &st);
            view::push_room(&ui, &st);
        }
        view::maybe_compute_room(&ui, shared);
    });
    on_m!(ui, shared, on_place_changed, |ui, st, index: i32| {
        st.room.place_index = index;
        ui.set_place_index(index);
    });
    on_m_shared!(ui, shared, on_map_changed, |ui, shared, index: i32| {
        {
            let mut st = shared.lock().unwrap();
            st.room.map_index = index.max(0);
            st.room.invalidate();
        }
        view::maybe_compute_room(&ui, shared);
    });
}
