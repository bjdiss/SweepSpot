//! Multi-selection (Shift+click range, Ctrl+click toggle, Shift+↑/↓, Ctrl+A) and batch
//! Stash / Delete operations for Measure mode's Positions list.

use super::ui_extras::{show_undo_toast, DeletedPositionUndo, UndoTarget};
use super::{
    can_mutate_positions, cleanup_aborted_capture, push_speakers, reevaluate, relink, scroll_to_selected, set_status,
    Kind, Shared, INFO,
};
use crate::view;
use crate::{AppWindow, MeasureUi};
use slint::{ComponentHandle, Weak};
use std::collections::BTreeSet;

/// Compute the inclusive contiguous range of active visible position IDs between `anchor` and
/// `target`. Hidden (stashed) positions between them are automatically skipped.
pub(crate) fn range_between(active: &[usize], anchor: usize, target: usize) -> BTreeSet<usize> {
    let Some(a) = active.iter().position(|&id| id == anchor) else {
        return active.contains(&target).then_some(target).into_iter().collect();
    };
    let Some(b) = active.iter().position(|&id| id == target) else {
        return [anchor].into_iter().collect();
    };
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    active[lo..=hi].iter().copied().collect()
}

/// Count in-bounds, non-hidden indices currently in `st.multi_selected`.
pub(crate) fn visible_multi_select_count(st: &super::State) -> usize {
    st.multi_selected.iter().filter(|&&i| i < st.positions.len() && !st.positions[i].hidden).count()
}

/// Remap an index into `State::positions` after deleting the strictly sorted indices in
/// `sorted_deleted`. Returns `None` if `idx` itself was deleted.
pub(crate) fn remap_index_after_deletes(idx: usize, sorted_deleted: &[usize]) -> Option<usize> {
    if sorted_deleted.binary_search(&idx).is_ok() {
        return None;
    }
    let below = sorted_deleted.partition_point(|&d| d < idx);
    Some(idx - below)
}

pub(super) fn connect(ui: &AppWindow, shared: &Shared) {
    connect_selection(ui, shared);
    connect_batch_actions(ui, shared);
}

fn connect_selection(ui: &AppWindow, shared: &Shared) {
    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_select_position_ex(move |index, shift, ctrl| {
            let Some(ui) = weak.upgrade() else { return };
            let changed_primary = {
                let mut st = sh.lock().unwrap();
                if index < 0 || index as usize >= st.positions.len() || st.positions[index as usize].hidden {
                    return;
                }
                let id = index as usize;
                let prev_selected = st.selected;
                let active = view::active_indices(&st);
                if shift {
                    let anchor = st
                        .selection_anchor
                        .filter(|a| active.contains(a))
                        .or_else(|| st.selected.filter(|s| active.contains(s)))
                        .unwrap_or(id);
                    let range = range_between(&active, anchor, id);
                    if ctrl {
                        st.multi_selected.extend(range);
                    } else {
                        st.multi_selected = range;
                    }
                    if st.multi_selected.len() <= 1 {
                        st.multi_selected.clear();
                    }
                    st.selection_anchor = Some(anchor);
                    st.selected = Some(id);
                } else if ctrl {
                    if st.multi_selected.is_empty() {
                        if let Some(cur) = st.selected.filter(|s| active.contains(s)) {
                            st.multi_selected.insert(cur);
                        }
                    }
                    if st.multi_selected.contains(&id) {
                        st.multi_selected.remove(&id);
                        if st.selected == Some(id) {
                            st.selected = st.multi_selected.iter().next_back().copied().or(Some(id));
                        }
                    } else {
                        st.multi_selected.insert(id);
                        st.selected = Some(id);
                    }
                    if st.multi_selected.len() <= 1 {
                        if let Some(&only) = st.multi_selected.iter().next() {
                            st.selected = Some(only);
                        }
                        st.multi_selected.clear();
                    }
                    st.selection_anchor = st.selected;
                } else {
                    st.multi_selected.clear();
                    st.selected = Some(id);
                    st.selection_anchor = Some(id);
                }
                view::push_positions(&ui, &st);
                if st.selected != prev_selected {
                    view::push_results(&ui, &st);
                    push_speakers(&ui, &st);
                    crate::eq_view::refresh_with_state(&ui, &st);
                }
                if !shift && !ctrl {
                    scroll_to_selected(&ui, &st);
                }
                st.selected != prev_selected
            };
            if changed_primary {
                view::maybe_compute_room(&ui, &sh);
            }
        });
    }

    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_step_position_extend(move |delta| {
            let Some(ui) = weak.upgrade() else { return };
            let moved = {
                let mut st = sh.lock().unwrap();
                let active = view::active_indices(&st);
                if active.is_empty() {
                    return;
                }
                let next_vis = match st.selected.and_then(|s| active.iter().position(|&id| id == s)) {
                    Some(cur) => (cur as i32 + delta).clamp(0, active.len() as i32 - 1) as usize,
                    None => 0,
                };
                let next_id = active[next_vis];
                let anchor = st
                    .selection_anchor
                    .filter(|a| active.contains(a))
                    .or_else(|| st.selected.filter(|s| active.contains(s)))
                    .unwrap_or(next_id);
                let range = range_between(&active, anchor, next_id);
                st.selection_anchor = Some(anchor);
                st.multi_selected = if range.len() > 1 { range } else { BTreeSet::new() };
                let changed = st.selected != Some(next_id);
                st.selected = Some(next_id);
                view::push_positions(&ui, &st);
                if changed {
                    view::push_results(&ui, &st);
                    push_speakers(&ui, &st);
                    crate::eq_view::refresh_with_state(&ui, &st);
                }
                ui.invoke_scroll_positions_to(next_vis as i32);
                changed
            };
            if moved {
                view::maybe_compute_room(&ui, &sh);
            }
        });
    }

    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_select_all_positions(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            let active = view::active_indices(&st);
            if active.len() <= 1 {
                return;
            }
            st.multi_selected = active.iter().copied().collect();
            st.selection_anchor = st.selected.filter(|s| active.contains(s)).or_else(|| active.first().copied());
            view::push_positions(&ui, &st);
        });
    }

    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_clear_multi_select(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = sh.lock().unwrap();
            if st.multi_selected.is_empty() {
                return;
            }
            st.multi_selected.clear();
            st.selection_anchor = st.selected;
            view::push_positions(&ui, &st);
        });
    }
}

fn connect_batch_actions(ui: &AppWindow, shared: &Shared) {
    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_stash_selected_positions(move || {
            let Some(ui) = weak.upgrade() else { return };
            let changed = {
                let mut st = sh.lock().unwrap();
                if !can_mutate_positions(&st) {
                    return;
                }
                let targets: Vec<usize> = st
                    .multi_selected
                    .iter()
                    .copied()
                    .filter(|&i| i < st.positions.len() && !st.positions[i].hidden)
                    .collect();
                if targets.is_empty() {
                    return;
                }
                let first_target = targets[0];
                let mut cleared = false;
                for &i in &targets {
                    st.positions[i].hidden = true;
                    if st.compare == Some(i) {
                        st.compare = None;
                    }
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
                }
                cleanup_aborted_capture(&mut st, cleared);
                st.deleted_undo = None;
                super::ui_extras::dismiss_measure_toast(&ui);
                if st.selected.is_some_and(|s| targets.contains(&s)) {
                    let active = view::active_indices(&st);
                    st.selected =
                        active.iter().copied().rfind(|&id| id < first_target).or_else(|| active.first().copied());
                }
                st.clear_multi_select();
                st.selection_anchor = st.selected;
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
                crate::eq_view::refresh_with_state(&ui, &st);
                let n = targets.len();
                set_status(
                    &ui,
                    INFO,
                    format!(
                        "Stashed {n} position{} (click Restore to show {} again).",
                        if n == 1 { "" } else { "s" },
                        if n == 1 { "it" } else { "them" }
                    ),
                );
                true
            };
            if changed {
                view::maybe_compute_room(&ui, &sh);
            }
        });
    }

    {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_delete_selected_positions(move || {
            let Some(ui) = weak.upgrade() else { return };
            let changed = {
                let mut st = sh.lock().unwrap();
                if !can_mutate_positions(&st) {
                    return;
                }
                let targets: Vec<usize> = st
                    .multi_selected
                    .iter()
                    .copied()
                    .filter(|&i| i < st.positions.len() && !st.positions[i].hidden)
                    .collect();
                if targets.is_empty() {
                    return;
                }
                let prev_selected = st.selected;
                let prev_compare = st.compare;
                let first_target = targets[0];
                let mut removed_desc = Vec::with_capacity(targets.len());
                for &i in targets.iter().rev() {
                    removed_desc.push((i, st.positions.remove(i)));
                }
                removed_desc.reverse();
                let count = removed_desc.len();
                let single_name = (count == 1).then(|| removed_desc[0].1.name.clone());
                st.deleted_undo = Some(DeletedPositionUndo { entries: removed_desc, prev_selected, prev_compare });

                st.compare = st.compare.and_then(|c| remap_index_after_deletes(c, &targets));
                st.selected = st
                    .selected
                    .and_then(|s| remap_index_after_deletes(s, &targets))
                    .filter(|&s| s < st.positions.len() && !st.positions[s].hidden)
                    .or_else(|| {
                        let active = view::active_indices(&st);
                        active.iter().copied().rfind(|&id| id < first_target).or_else(|| active.first().copied())
                    });
                let mut cleared = false;
                if let Some(seq) = &mut st.sequence {
                    match remap_index_after_deletes(seq.position, &targets) {
                        Some(p) => seq.position = p,
                        None => {
                            st.sequence = None;
                            cleared = true;
                        }
                    }
                }
                if let Some(pm) = &mut st.pending_mains {
                    let drop_pm = match &mut pm.kind {
                        Kind::Repeat { position, .. } | Kind::Point { position, .. } => {
                            match remap_index_after_deletes(*position, &targets) {
                                Some(p) => {
                                    *position = p;
                                    false
                                }
                                None => true,
                            }
                        }
                        Kind::NewPosition => false,
                    };
                    if drop_pm {
                        st.pending_mains = None;
                        cleared = true;
                    }
                }
                cleanup_aborted_capture(&mut st, cleared);
                st.clear_multi_select();
                st.selection_anchor = st.selected;
                if view::active_count(&st) == 0 && !st.positions.is_empty() {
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
                crate::eq_view::refresh_with_state(&ui, &st);
                let msg = match single_name {
                    Some(name) => format!("Deleted {name}."),
                    None => format!("Deleted {count} positions."),
                };
                set_status(&ui, INFO, &msg);
                show_undo_toast(&ui, msg, UndoTarget::MeasureDelete);
                true
            };
            if changed {
                view::maybe_compute_room(&ui, &sh);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_between_handles_forward_reverse_and_skips_stashed() {
        // Position 2 is hidden/stashed, so active visible IDs are [0, 1, 3, 4, 5].
        let active = vec![0, 1, 3, 4, 5];
        assert_eq!(range_between(&active, 1, 4), BTreeSet::from([1, 3, 4]));
        assert_eq!(range_between(&active, 4, 1), BTreeSet::from([1, 3, 4]));
        assert_eq!(range_between(&active, 3, 3), BTreeSet::from([3]));
        // Hidden index 2 must never leak into the visible range.
        assert!(!range_between(&active, 0, 5).contains(&2));
    }

    #[test]
    fn remap_index_after_deletes_shifts_and_drops_deleted() {
        let deleted = vec![1, 3, 4];
        assert_eq!(remap_index_after_deletes(0, &deleted), Some(0));
        assert_eq!(remap_index_after_deletes(1, &deleted), None);
        assert_eq!(remap_index_after_deletes(2, &deleted), Some(1));
        assert_eq!(remap_index_after_deletes(3, &deleted), None);
        assert_eq!(remap_index_after_deletes(4, &deleted), None);
        assert_eq!(remap_index_after_deletes(5, &deleted), Some(2));
        assert_eq!(remap_index_after_deletes(7, &deleted), Some(4));
    }
}
