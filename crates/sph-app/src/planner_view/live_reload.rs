//! Live-reload entry point for replacing the active Room Planner layout from an external file.

use super::*;
use std::path::Path;

pub struct LayoutReloadInfo {
    pub width_m: f64,
    pub length_m: f64,
    pub height_m: f64,
    pub speakers: usize,
    pub objects: usize,
    pub panels: usize,
    pub summary: String,
    pub changed: bool,
}

/// True while the user is actively dragging an item, resize handle, slider, or wall-editor handle.
pub fn is_dragging() -> bool {
    ACTIVE.with(|slot| {
        slot.borrow().upgrade().is_some_and(|ctrl| {
            let c = ctrl.borrow();
            c.dragging.is_some()
                || c.resize_start_layout.is_some()
                || c.sub_drag_start_layout.is_some()
                || c.orient_drag_start_layout.is_some()
                || c.wall_edit.drag_start_layout.is_some()
                || c.wall_edit.drag_start_poly.is_some()
        })
    })
}

/// Load a `.sphroom`, `planner.json`, or bare `Layout` JSON file directly into the live Room Planner.
///
/// Pushes the previous layout onto the Undo stack so Ctrl+Z restores it. When `persist` is false
/// (reloading `planner.json` itself after an external push), any pending debounced save is cancelled
/// so an older edit cannot overwrite the pushed file.
pub fn reload_layout_from_path(ui: &AppWindow, path: &Path, persist: bool) -> Result<LayoutReloadInfo, String> {
    let imported = sph_core::layout_file::LayoutFile::load(path)
        .map_err(|e| format!("could not load room layout '{}': {e}", path.display()))?;
    let file_name = path.file_name().map_or_else(|| "room layout".to_string(), |n| n.to_string_lossy().into_owned());
    let summary = room_summary(imported.room);
    let info_base = (
        imported.room.width,
        imported.room.length,
        imported.room.height,
        imported.speakers.len(),
        imported.objects.len(),
        imported.panels.len(),
    );

    let Some(ctrl) = ACTIVE.with(|slot| slot.borrow().upgrade()) else {
        return Err("Room Planner is not active in this window".into());
    };

    finish_move(&ctrl);
    let tip = tip_actions::banner_tip(1, format!("Live-reloaded {file_name}: {summary}. (Ctrl+Z to undo)"), "");
    let toast_text = tip.text.to_string();

    let (patch, changed) = {
        let mut c = ctrl.borrow_mut();
        let opt_stopped = c.cancel_optimize();
        let had_confirm = c.pending_confirm.take().is_some();
        if had_confirm {
            let p = ui.global::<Planner>();
            p.set_confirm_title(SharedString::default());
            p.set_confirm_alt_label(SharedString::default());
            p.set_confirm_alt_danger(false);
        }
        c.sub_drag_start_layout = None;
        c.orient_drag_start_layout = None;
        c.resize_start_layout = None;
        c.wall_edit.active = false;
        c.wall_edit.clear_drag();
        c.wall_edit.selected_vert = None;
        c.wall_edit.selected_edge = None;
        c.snapshot_index.active_id = None;

        let changed = apply_edit(&mut c, move |c| {
            c.selection.clear();
            c.axis_locks.clear();
            c.last_bay = None;
            c.last_bays = [None; 4];
            c.set_layout_preserving_prefs(imported);
            c.sync_active_walls();
            true
        });

        if changed {
            c.run_analyze();
            c.ghost_curve.clear();
        }
        if !persist {
            c.save_dirty = false;
            c.save_timer.stop();
        }
        c.banner_tip = Some(tip);
        let n = item_count(&c.layout);
        c.selection.clamp_to_count(n);
        let mut patch = prepare_full_patch(&mut c, true);
        if changed {
            patch.sync_options = Some((
                c.layout.area as i32,
                c.layout.seat_style.index(),
                c.layout.eq.index(),
                liveliness_index(c.layout.rt60_s),
                c.layout.bass_shelf_db.round().clamp(0.0, 10.0) as i32,
            ));
        }
        if opt_stopped {
            patch.optimizing = Some(false);
        }
        (patch, changed)
    };

    patch.apply(ui);
    if let Some(store) = snapshots_store::SnapshotStore::default_store() {
        let _ = store.save_index(&ctrl.borrow().snapshot_index);
    }
    snapshots::push_list_and_compare(&ctrl, ui);
    if changed {
        if ctrl.borrow().map_is_current() {
            request_acoustics(&ctrl);
        } else {
            request_heatmap(&ctrl, false, true);
        }
        if persist {
            schedule_save(&ctrl);
        }
    }
    if ui.global::<crate::RoomView>().get_mode() != 0 {
        ui.window().request_redraw();
    }
    item_ops::show_toast(&ctrl, 1, toast_text);

    Ok(LayoutReloadInfo {
        width_m: info_base.0,
        length_m: info_base.1,
        height_m: info_base.2,
        speakers: info_base.3,
        objects: info_base.4,
        panels: info_base.5,
        summary,
        changed,
    })
}
