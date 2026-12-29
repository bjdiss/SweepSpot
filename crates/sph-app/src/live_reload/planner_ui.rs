//! Deterministic Room Planner UI inspection handler for live-reload automation.

use super::nav::{bring_window_to_front, mode_name, room_view_name};
use crate::AppWindow;
use serde_json::json;
use slint::{ComponentHandle, LogicalSize};
use sph_core::live_reload::{self, LiveReloadAck, PlannerUiPatch};
use std::path::Path;

pub(super) fn handle_planner_ui(ui: &AppWindow, data_dir: &Path, request_id: &str, patch: PlannerUiPatch) {
    if patch.focus_window {
        bring_window_to_front(ui);
    }

    let switched = patch.tab.map(|t| {
        let mode = t.mode_index();
        if ui.get_app_mode() != mode {
            ui.set_app_mode(mode);
            ui.invoke_app_mode_changed(mode);
        }
        t.as_str().to_string()
    });

    if let Some(tm) = patch.theme_mode {
        let m = tm.clamp(0, 2);
        ui.set_theme_mode(m);
        ui.invoke_apply_theme();
        ui.invoke_theme_changed(m);
    }

    if let Some([w, h]) = patch.window_size {
        if w.is_finite() && h.is_finite() {
            let win = ui.window();
            if win.is_maximized() {
                win.set_maximized(false);
            }
            win.set_size(LogicalSize::new(w.max(320.0), h.max(320.0)));
        }
    }

    apply_view_and_overlay(ui, &patch);
    apply_tools_and_selection(ui, &patch);

    if let Some(ref section) = patch.left_section {
        if let Err(e) = apply_left_section(ui, section) {
            let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
            return;
        }
    }

    if let Some(ref preset) = patch.layer_preset {
        if let Err(e) = apply_layer_preset(ui, preset) {
            let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
            return;
        }
    }

    if let Some(ref popup) = patch.popup {
        if let Err(e) = apply_popup(ui, popup) {
            let _ = live_reload::write_ack(data_dir, &LiveReloadAck::error(request_id, e));
            return;
        }
    }

    ui.window().request_redraw();
    let win_size = ui.window().size();
    let scale = ui.window().scale_factor().max(0.5);
    let planner = ui.global::<crate::Planner>();
    let rv = ui.global::<crate::RoomView>();
    let ack = LiveReloadAck::ok(
        request_id,
        "Applied Room Planner UI inspection patch.",
        vec!["planner_ui".into()],
        switched,
        json!({
            "active_tab": mode_name(ui.get_app_mode()),
            "theme_mode": ui.get_theme_mode(),
            "room_view": room_view_name(rv.get_mode()),
            "side_wall": rv.get_side_wall(),
            "room_layer": rv.get_layer(),
            "inspector_tab": planner.get_inspector_tab(),
            "controls_open": planner.get_controls_open(),
            "inspector_open": planner.get_inspector_open(),
            "selected": planner.get_selected(),
            "wall_edit": planner.get_wall_edit_mode(),
            "tape_measure": planner.get_tape_measure_mode(),
            "window_logical_size": [
                (win_size.width as f32 / scale).round(),
                (win_size.height as f32 / scale).round(),
            ],
        }),
    );
    let _ = live_reload::write_ack(data_dir, &ack);
}

fn apply_view_and_overlay(ui: &AppWindow, patch: &PlannerUiPatch) {
    let rv = ui.global::<crate::RoomView>();
    let p = ui.global::<crate::Planner>();

    if let Some(mode) = patch.room_view {
        let m = mode.mode_index();
        if rv.get_mode() != m {
            rv.set_mode(m);
            rv.invoke_view_changed();
        }
    }
    if let Some(mo) = patch.map_overlay {
        let m = mo.mode_index();
        p.set_map_mode(m);
        p.invoke_map_mode_changed(m);
    }
    if let Some(hz) = patch.map_freq_hz.filter(|v| v.is_finite()) {
        let clamped = hz.clamp(20.0, 200.0) as f32;
        p.set_map_freq(clamped);
        p.invoke_map_freq_changed(clamped);
    }
    if let Some(wall) = patch.side_wall {
        let w = wall.clamp(0, 3);
        rv.set_side_wall(w);
        rv.invoke_side_wall_changed();
    }
    if let Some(layer) = patch.room_layer {
        let l = layer.clamp(0, 4);
        rv.set_path_row(-1);
        rv.set_layer(l);
        if l == rv.get_map_layer() && p.get_map_mode() == 4 {
            p.set_map_mode(0);
            p.invoke_map_mode_changed(0);
        }
        rv.invoke_view_changed();
    }
}

fn apply_tools_and_selection(ui: &AppWindow, patch: &PlannerUiPatch) {
    let p = ui.global::<crate::Planner>();
    if let Some(open) = patch.controls_open {
        p.set_controls_open(open);
    }
    if let Some(open) = patch.inspector_open {
        p.set_inspector_open(open);
    }
    if let Some(tab) = patch.inspector_tab {
        p.set_inspector_tab(tab.clamp(0, 2));
    }
    if let Some(idx) = patch.select_item {
        p.invoke_background_clicked();
        if idx >= 0 {
            p.invoke_item_pressed(idx);
        }
    }
    if let Some(we) = patch.wall_edit {
        if p.get_wall_edit_mode() != we {
            p.invoke_wall_edit_toggled(we);
        }
    }
    if let Some(tm) = patch.tape_measure {
        p.set_tape_measure_mode(tm);
        p.invoke_tape_measure_toggled(tm);
    }
}

fn apply_left_section(ui: &AppWindow, raw: &str) -> Result<(), String> {
    let p = ui.global::<crate::Planner>();
    let key = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    match key.as_str() {
        "default" => {
            p.set_room_collapsed(false);
            p.set_room_shape_open(false);
            p.set_room_surfaces_open(false);
            p.set_layout_collapsed(true);
            p.set_add_collapsed(false);
            p.set_add_category(0);
            p.set_listening_collapsed(true);
            p.set_sub_collapsed(true);
        }
        "room" | "dims" => {
            collapse_all_left(&p);
            p.set_room_collapsed(false);
        }
        "shape" | "room_shape" | "ceiling" => {
            collapse_all_left(&p);
            p.set_room_collapsed(false);
            p.set_room_shape_open(true);
        }
        "surfaces" | "room_surfaces" => {
            collapse_all_left(&p);
            p.set_room_collapsed(false);
            p.set_room_surfaces_open(true);
        }
        "layout" | "layout_aim" => {
            collapse_all_left(&p);
            p.set_layout_collapsed(false);
        }
        "add" | "add_furniture" | "furniture" => {
            collapse_all_left(&p);
            p.set_add_collapsed(false);
            p.set_add_category(0);
        }
        "add_walls" | "walls" => {
            collapse_all_left(&p);
            p.set_add_collapsed(false);
            p.set_add_category(1);
        }
        "add_treatment" | "treatment" => {
            collapse_all_left(&p);
            p.set_add_collapsed(false);
            p.set_add_category(2);
        }
        "seats" | "listening" | "target" => {
            collapse_all_left(&p);
            p.set_listening_collapsed(false);
        }
        "sub" | "subwoofer" => {
            collapse_all_left(&p);
            p.set_sub_collapsed(false);
        }
        other => {
            return Err(format!(
                "unknown left_section '{other}' (expected default, room, shape, surfaces, layout, add_furniture, add_walls, add_treatment, seats, sub)"
            ));
        }
    }
    Ok(())
}

fn collapse_all_left(p: &crate::Planner<'_>) {
    p.set_room_collapsed(true);
    p.set_room_shape_open(false);
    p.set_room_surfaces_open(false);
    p.set_layout_collapsed(true);
    p.set_add_collapsed(true);
    p.set_listening_collapsed(true);
    p.set_sub_collapsed(true);
}

fn apply_layer_preset(ui: &AppWindow, raw: &str) -> Result<(), String> {
    let p = ui.global::<crate::Planner>();
    match raw.trim().to_ascii_lowercase().as_str() {
        "clean" => {
            p.set_show_reflections(false);
            p.set_show_end_reflections(false);
            p.set_show_ceiling(false);
            p.set_mirror_lock(true);
            p.invoke_options_changed();
            Ok(())
        }
        "standard" => {
            p.set_show_reflections(true);
            p.set_show_end_reflections(false);
            p.set_show_ceiling(false);
            p.set_mirror_lock(true);
            p.invoke_options_changed();
            Ok(())
        }
        "full" => {
            p.set_show_reflections(true);
            p.set_show_end_reflections(true);
            p.set_show_ceiling(true);
            p.set_mirror_lock(true);
            p.invoke_options_changed();
            Ok(())
        }
        other => Err(format!("unknown layer_preset '{other}' (expected clean, standard, full)")),
    }
}

fn apply_popup(ui: &AppWindow, raw: &str) -> Result<(), String> {
    let p = ui.global::<crate::Planner>();
    p.set_room_menu_open(false);
    p.set_display_menu_open(false);
    p.set_snapshots_open(false);
    p.set_auto_rules_open(false);
    p.set_panel_editor_open(false);
    p.set_grid_popup_open(false);
    p.set_show_intro(false);
    ui.global::<crate::SetupSheetUi>().set_open(false);
    ui.global::<crate::MeasureUi>().set_target_scoring_open(false);
    ui.set_show_command_palette(false);

    match raw.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "" | "none" => Ok(()),
        "room_menu" => {
            p.set_controls_open(true);
            p.set_room_menu_open(true);
            Ok(())
        }
        "layers" | "display_menu" => {
            p.set_display_menu_open(true);
            Ok(())
        }
        "snapshots" => {
            p.invoke_open_snapshots();
            Ok(())
        }
        "auto_rules" => {
            p.invoke_open_auto_rules();
            Ok(())
        }
        "panel_editor" => {
            p.invoke_item_panel_type_edit(-1);
            Ok(())
        }
        "ceiling_grid" => {
            p.set_grid_popup_open(true);
            Ok(())
        }
        "intro" | "quick_start" => {
            p.invoke_open_quick_start();
            Ok(())
        }
        "setup_sheet" => {
            ui.invoke_open_setup_sheet();
            Ok(())
        }
        "command_palette" => {
            ui.invoke_open_command_palette();
            Ok(())
        }
        "measure_overview" => {
            let m = ui.global::<crate::MeasureUi>();
            m.set_results_tab(0);
            m.set_graph_tab(0);
            m.invoke_view_changed();
            Ok(())
        }
        "measure_speakers" => {
            ui.global::<crate::MeasureUi>().set_results_tab(1);
            Ok(())
        }
        "measure_system" => {
            let m = ui.global::<crate::MeasureUi>();
            m.set_results_tab(0);
            m.set_graph_tab(1);
            m.invoke_view_changed();
            Ok(())
        }
        "measure_ringing" => {
            let m = ui.global::<crate::MeasureUi>();
            m.set_results_tab(0);
            m.set_graph_tab(2);
            m.invoke_view_changed();
            Ok(())
        }
        "measure_room" => {
            let m = ui.global::<crate::MeasureUi>();
            m.set_results_tab(0);
            m.set_graph_tab(3);
            m.invoke_view_changed();
            Ok(())
        }
        "bass_impact" => {
            let b = ui.global::<crate::BassStudio>();
            b.set_bottom_mode(0);
            b.invoke_bottom_mode_changed(0);
            Ok(())
        }
        "bass_interference" => {
            let b = ui.global::<crate::BassStudio>();
            b.set_bottom_mode(1);
            b.invoke_bottom_mode_changed(1);
            Ok(())
        }
        "bass_phase" => {
            let b = ui.global::<crate::BassStudio>();
            b.set_bottom_mode(2);
            b.invoke_bottom_mode_changed(2);
            Ok(())
        }
        "bass_3plots" => {
            let b = ui.global::<crate::BassStudio>();
            b.set_layout_mode(1);
            b.invoke_layout_mode_changed(1);
            Ok(())
        }
        "bass_2plots" => {
            let b = ui.global::<crate::BassStudio>();
            b.set_layout_mode(0);
            b.invoke_layout_mode_changed(0);
            Ok(())
        }
        "eq_diagnostics_on" => {
            ui.global::<crate::EqStudio>().set_diagnostics_open(true);
            Ok(())
        }
        "eq_diagnostics_off" => {
            ui.global::<crate::EqStudio>().set_diagnostics_open(false);
            Ok(())
        }
        "target_scoring" => {
            ui.global::<crate::MeasureUi>().set_target_scoring_open(true);
            Ok(())
        }
        other => Err(format!(
            "unknown popup '{other}' (expected none, room_menu, layers, snapshots, auto_rules, panel_editor, ceiling_grid, intro, setup_sheet, command_palette)"
        )),
    }
}
