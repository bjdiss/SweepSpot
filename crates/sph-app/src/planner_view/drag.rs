use super::{
    apply_item_move_with_locks, build_selection_card_with_locks, distance_ops, group_tools, heatmap_depends_on_item,
    item_count, prepare_analysis_patch, prepare_full_patch, prepare_guides_and_markers, request_acoustics,
    request_heatmap, schedule_ghost_clear, schedule_save, selection, sub_controls, Controller, Layout, MapKind,
    Planner, UiPatch, DRAG_ANALYZE_MS, GHOST_CLEAR_MS,
};
use slint::{ComponentHandle, TimerMode};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(super) fn fill_drag_analysis_patch(c: &mut Controller, ui: Option<&crate::AppWindow>, patch: &mut UiPatch) {
    c.last_drag_analyze = Instant::now();
    c.run_analyze_drag();
    let props_visible = ui.is_none_or(|u| {
        let pg = u.global::<Planner>();
        pg.get_properties_pinned_split() || (pg.get_inspector_open() && pg.get_inspector_tab() == 1)
    });
    if props_visible {
        patch.selection_card = Some(build_selection_card_with_locks(
            &c.layout,
            &c.analysis,
            c.selection.primary(),
            c.mirror_lock,
            &c.axis_locks,
        ));
        patch.cards_update = Some(selection::prepare_cards_update(c));
    }
    patch.stereo_geometry = Some(distance_ops::build_stereo_geometry(&c.layout, &c.analysis));
    patch.sub_panel =
        Some(sub_controls::build_sub_panel(&c.layout, &c.analysis, c.selection.primary(), |i| c.selection.contains(i)));
    let (guides, markers) = prepare_guides_and_markers(c);
    patch.guides = Some(guides);
    patch.markers = Some(markers);
    patch.analysis = Some(prepare_analysis_patch(c));
}

pub(super) fn schedule_trailing_analyze(ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    ctrl.borrow().drag_analyze_timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(DRAG_ANALYZE_MS + 10),
        move || {
            let Some(ctrl) = weak.upgrade() else { return };
            let (ui, patch) = {
                let mut c = ctrl.borrow_mut();
                if c.dragging.is_none() {
                    return;
                }
                let ui = c.ui.upgrade();
                let mut patch = UiPatch::empty();
                fill_drag_analysis_patch(&mut c, ui.as_ref(), &mut patch);
                (ui, patch)
            };
            if let Some(ui) = ui {
                patch.apply(&ui);
            }
        },
    );
}

#[derive(Debug, PartialEq)]
enum Refresh {
    None,
    Acoustics,
    Heatmap,
}

fn refresh_after_move(
    before: &Layout,
    after: &Layout,
    item: Option<usize>,
    map: Option<MapKind>,
    coarse: bool,
) -> Refresh {
    if before == after {
        return Refresh::None;
    }
    let Some(kind) = map else { return Refresh::Acoustics };
    // The seat, speakers and objects that went along with the dragged item count too.
    let seat_moved = (before.seat.x, before.seat.y) != (after.seat.x, after.seat.y);
    let extra_moved = before.seat.z != after.seat.z
        || (seat_moved && heatmap_depends_on_item(kind, 0, after))
        || before.speakers.iter().zip(&after.speakers).enumerate().any(|(sp_i, (a, b))| {
            if a.pos.z != b.pos.z {
                return true;
            }
            a.pos != b.pos && heatmap_depends_on_item(kind, 1 + sp_i, after)
        })
        || before
            .objects
            .iter()
            .zip(&after.objects)
            .enumerate()
            .any(|(k, (a, b))| a != b && heatmap_depends_on_item(kind, super::object_item(after, k), after));
    if coarse || extra_moved || item.is_none_or(|i| heatmap_depends_on_item(kind, i, after)) {
        Refresh::Heatmap
    } else {
        Refresh::Acoustics
    }
}

pub(super) fn finish(ctrl: &Rc<RefCell<Controller>>, index: i32, x: f32, y: f32) {
    let (ui, patch, refresh, changed) = {
        let mut c = ctrl.borrow_mut();
        c.drag_analyze_timer.stop();
        let dragged = c.dragging.take();
        let item = usize::try_from(index).ok().filter(|&i| i < item_count(&c.layout)).or(dragged);
        if let Some(idx) = item.filter(|_| x.is_finite() && y.is_finite()) {
            if c.selection.items().len() > 1 && c.selection.contains(idx) {
                group_tools::move_dragged(&mut c, idx, x as f64, y as f64);
            } else {
                let mirror = c.mirror_lock;
                let locks = c.distance_locks();
                apply_item_move_with_locks(&mut c.layout, idx, x as f64, y as f64, mirror, locks);
            }
        }
        let mut refresh = Refresh::None;
        let mut changed = false;
        if let Some(before) = c.drag_start_layout.take() {
            refresh = refresh_after_move(&before, &c.layout, item, c.current_map_kind(), c.cached_is_coarse);
            if refresh != Refresh::None {
                changed = true;
                c.push_undo_step(before);
                c.run_analyze();
            } else if dragged.is_some() {
                c.run_analyze();
                if c.current_map_kind().is_some()
                    && (c.cached_is_coarse || c.heatmap_running || c.heatmap_pending.is_some() || !c.map_is_current())
                {
                    refresh = Refresh::Heatmap;
                }
            }
        }
        let patch = prepare_full_patch(&mut c, false);
        (c.ui.upgrade(), patch, refresh, changed)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    if changed {
        schedule_save(ctrl);
    }
    match refresh {
        Refresh::None => {}
        Refresh::Acoustics => request_acoustics(ctrl),
        Refresh::Heatmap => request_heatmap(ctrl, false, true),
    }
    schedule_ghost_clear(ctrl, GHOST_CLEAR_MS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::{planner::LayoutPreset, room::RoomDims};

    #[test]
    fn seat_drag_reuses_only_a_full_resolution_map_at_the_same_height() {
        let before = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
        let refresh = |next: &Layout, coarse| refresh_after_move(&before, next, Some(0), Some(MapKind::Seat), coarse);
        let mut next = before.clone();
        assert_eq!(refresh(&next, false), Refresh::None);
        next.seat.y += 0.1;
        assert_eq!(refresh(&next, false), Refresh::Acoustics);
        assert_eq!(refresh(&next, true), Refresh::Heatmap);
        next.seat.z += 0.1;
        assert_eq!(refresh(&next, false), Refresh::Heatmap);
        assert_eq!(refresh_after_move(&before, &next, Some(0), None, false), Refresh::Acoustics);
    }

    #[test]
    fn a_seat_that_went_along_with_a_dragged_speaker_invalidates_that_speakers_map() {
        let before = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
        let map = Some(MapKind::Speaker { index: 0, mirror: true });
        let mut next = before.clone();
        next.speakers[0].pos.x += 0.1;
        assert_eq!(refresh_after_move(&before, &next, Some(1), map, false), Refresh::Acoustics);
        next.seat.x += 0.1;
        assert_eq!(refresh_after_move(&before, &next, Some(1), map, false), Refresh::Heatmap);
    }

    #[test]
    fn mirrored_speaker_height_invalidates_the_speaker_map() {
        let before = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
        let map = Some(MapKind::Speaker { index: 0, mirror: true });
        let mut next = before.clone();
        next.speakers[1].pos.y += 0.1;
        assert_eq!(refresh_after_move(&before, &next, Some(2), map, false), Refresh::Acoustics);
        next.speakers[1].pos.z += 0.1;
        assert_eq!(refresh_after_move(&before, &next, Some(2), map, false), Refresh::Heatmap);
    }

    #[test]
    fn group_locked_drag_invalidates_seat_and_speaker_heatmaps() {
        let before = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
        // Dragging seat with head lock moves speakers too -> Seat heatmap must refresh!
        let mut seat_group = before.clone();
        seat_group.seat.x += 0.3;
        seat_group.speakers[0].pos.x += 0.3;
        seat_group.speakers[1].pos.x += 0.3;
        assert_eq!(refresh_after_move(&before, &seat_group, Some(0), Some(MapKind::Seat), false), Refresh::Heatmap);

        // Dragging Left speaker with both locks moves Seat too -> Speaker heatmap must refresh!
        let map = Some(MapKind::Speaker { index: 0, mirror: true });
        assert_eq!(refresh_after_move(&before, &seat_group, Some(1), map, false), Refresh::Heatmap);
    }
}
