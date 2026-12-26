//! Room Setup Sheet & Tape-Measure Blueprint controller, UI bridge, and file/clipboard exporters.

pub mod export;
pub mod model;
mod placement;
pub mod svg;
mod svg_layers;

#[cfg(test)]
mod tests;

use crate::app::Shared;
use crate::eq_view::{copy_text_to_clipboard, snapshot_data as eq_snapshot_data};
use crate::planner_view::{live_sheet_source, set_tape_measure_mode, show_info_toast, PlannerSheetSource};
use crate::{
    file_dialog, storage, AppWindow, Planner, SetupSheetUi, SheetEqItem, SheetMoveItem, SheetPlacementItem,
    SheetReceiverItem, SheetSubItem, SheetTreatmentItem,
};
use model::{build_setup_sheet, collect_measure_info, HexColor, SetupSheetData};
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use std::path::PathBuf;

fn slint_color(h: HexColor) -> Color {
    let (r, g, b) = h.to_rgb();
    Color::from_rgb_u8(r, g, b)
}

fn gather_live(shared: &Shared) -> (PlannerSheetSource, SetupSheetData) {
    let planner = live_sheet_source();
    let measure = shared.lock().ok().and_then(|st| collect_measure_info(&st));
    let eq = eq_snapshot_data();
    let data = build_setup_sheet(&planner, measure.as_ref(), eq.as_ref());
    (planner, data)
}

fn push_to_ui(ui: &AppWindow, d: &SetupSheetData) {
    let s = ui.global::<SetupSheetUi>();
    s.set_room_dims(d.room_dims_text.clone().into());
    s.set_room_arch(d.room_arch_text.clone().into());
    s.set_units_label(d.units_label.clone().into());
    s.set_score(d.score as f32);
    s.set_verdict(d.verdict.clone().into());
    s.set_triangle_summary(d.triangle_summary.clone().into());
    s.set_acoustics_summary(d.acoustics_summary.clone().into());
    s.set_compare_title(d.compare_name.clone().unwrap_or_default().into());
    s.set_compare_delta(d.compare_delta_text.clone().into());

    let moves: Vec<SheetMoveItem> = d
        .move_steps
        .iter()
        .map(|m| SheetMoveItem {
            name: m.name.clone().into(),
            color: slint_color(m.color),
            instruction: m.instruction.clone().into(),
            total_dist: m.total_dist.clone().into(),
        })
        .collect();
    s.set_moves(ModelRc::new(VecModel::from(moves)));

    let placements: Vec<SheetPlacementItem> = d
        .placements
        .iter()
        .map(|p| SheetPlacementItem {
            tag: p.tag.clone().into(),
            name: p.name.clone().into(),
            kind_label: p.kind_label.clone().into(),
            color: slint_color(p.color),
            wall_side: p.wall_side.clone().into(),
            wall_fb: p.wall_fb.clone().into(),
            height_note: p.height_note.clone().into(),
            aim_note: p.aim_note.clone().into(),
            seat_dist: p.seat_dist.clone().into(),
            extra_note: p.extra_note.clone().into(),
        })
        .collect();
    s.set_placements(ModelRc::new(VecModel::from(placements)));

    let shop: Vec<SharedString> = d.shopping_list.iter().map(|x| x.clone().into()).collect();
    s.set_shopping_list(ModelRc::new(VecModel::from(shop)));

    let treatments: Vec<SheetTreatmentItem> = d
        .treatments
        .iter()
        .map(|t| SheetTreatmentItem {
            tag: t.tag.clone().into(),
            name: t.name.clone().into(),
            size_text: t.size_text.clone().into(),
            material_text: t.material_text.clone().into(),
            location_text: t.location_text.clone().into(),
            mount_text: t.mount_text.clone().into(),
        })
        .collect();
    s.set_treatments(ModelRc::new(VecModel::from(treatments)));

    s.set_hardware_source(d.hardware_source.clone().into());
    s.set_hardware_from_measure(d.hardware_from_measure);
    s.set_crossover_text(d.crossover_text.clone().into());

    let subs: Vec<SheetSubItem> = d
        .sub_rows
        .iter()
        .map(|r| SheetSubItem {
            label: r.label.clone().into(),
            color: slint_color(r.color),
            delay_text: r.delay_text.clone().into(),
            phase_text: r.phase_text.clone().into(),
            gain_text: r.gain_text.clone().into(),
            avr_text: r.avr_text.clone().into(),
        })
        .collect();
    s.set_subs(ModelRc::new(VecModel::from(subs)));

    let receivers: Vec<SheetReceiverItem> = d
        .receiver_rows
        .iter()
        .map(|r| SheetReceiverItem {
            label: r.label.clone().into(),
            distance: r.distance.clone().into(),
            delay: r.delay.clone().into(),
            trim: r.trim.clone().into(),
        })
        .collect();
    s.set_receivers(ModelRc::new(VecModel::from(receivers)));
    s.set_receiver_has_distances(d.receiver_has_distances);

    if let Some(eq) = &d.eq {
        let bypass = if eq.bypassed { " (Bypassed)" } else { "" };
        let ch_note = if eq.channel_settings.is_empty() {
            String::new()
        } else {
            format!(" · {}", eq.channel_settings.join(" | "))
        };
        s.set_eq_header(
            format!(
                "Equalisation · {} ({}) · Preamp {}{bypass}{ch_note}",
                eq.source_name, eq.mode_label, eq.preamp_text
            )
            .into(),
        );
        let bands: Vec<SheetEqItem> = eq
            .bands
            .iter()
            .map(|b| SheetEqItem {
                band: format!("#{}", b.index).into(),
                scope: if b.scope.is_empty() { "All".into() } else { b.scope.clone().into() },
                kind_code: b.kind_code.clone().into(),
                freq_text: b.freq_text.clone().into(),
                gain_text: b.gain_text.clone().into(),
                q_text: b.q_text.clone().into(),
            })
            .collect();
        s.set_eq_bands(ModelRc::new(VecModel::from(bands)));
    } else {
        s.set_eq_header("".into());
        s.set_eq_bands(ModelRc::new(VecModel::from(Vec::<SheetEqItem>::new())));
    }
}

fn set_sheet_status(ui: &AppWindow, kind: i32, msg: impl Into<String>) {
    let s = ui.global::<SetupSheetUi>();
    s.set_status_kind(kind);
    s.set_status_text(msg.into().into());
}

fn build_html_doc(planner: &PlannerSheetSource, data: &SetupSheetData, start_dark: bool) -> String {
    let svg_light =
        svg::render_blueprint_svg(&planner.layout, &planner.analysis, planner.compare_layout.as_ref(), data, false);
    let svg_dark =
        svg::render_blueprint_svg(&planner.layout, &planner.analysis, planner.compare_layout.as_ref(), data, true);
    export::render_html(data, &svg_light, &svg_dark, start_dark)
}

fn open_sheet_overlay(ui: &AppWindow, shared: &Shared) {
    let (_, data) = gather_live(shared);
    push_to_ui(ui, &data);
    set_sheet_status(ui, 0, "");
    ui.set_show_command_palette(false);
    ui.set_show_shortcuts_flag(false);
    ui.set_show_about_flag(false);
    ui.global::<SetupSheetUi>().set_open(true);
}

fn printable_output_path() -> PathBuf {
    storage::file("setup-sheet.html").unwrap_or_else(|| std::env::temp_dir().join("sweepspot-setup-sheet.html"))
}

/// Copy the plain-text Room Setup Checklist directly to the clipboard (used by Command Palette).
pub fn copy_checklist_now(ui: &AppWindow, shared: &Shared) {
    let (_, data) = gather_live(shared);
    let text = export::render_text_checklist(&data);
    match copy_text_to_clipboard(&text) {
        Ok(()) => {
            if ui.global::<SetupSheetUi>().get_open() {
                set_sheet_status(ui, 1, "Copied room setup checklist to clipboard.");
            } else {
                show_info_toast("Copied room setup checklist to clipboard.");
            }
        }
        Err(e) => {
            if ui.global::<SetupSheetUi>().get_open() {
                set_sheet_status(ui, 3, format!("Clipboard copy failed: {e}"));
            }
        }
    }
}

/// Wire the Setup Sheet overlay and all export/print/copy callbacks on startup.
pub fn setup(ui: &AppWindow, shared: Shared) {
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ui.on_open_setup_sheet(move || {
            if let Some(ui) = weak.upgrade() {
                open_sheet_overlay(&ui, &sh);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ui.global::<Planner>().on_open_setup_sheet(move || {
            if let Some(ui) = weak.upgrade() {
                open_sheet_overlay(&ui, &sh);
            }
        });
    }

    let ss = ui.global::<SetupSheetUi>();
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ss.on_open_printable(move || {
            let Some(ui) = weak.upgrade() else { return };
            let (planner, data) = gather_live(&sh);
            let html = build_html_doc(&planner, &data, ui.get_is_dark());
            let path = printable_output_path();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(&path, html) {
                Ok(()) => match storage::open_local_html(&path) {
                    Ok(()) => set_sheet_status(
                        &ui,
                        1,
                        "Opened printable Setup Sheet in your browser — press Print / Save PDF.",
                    ),
                    Err(e) => set_sheet_status(&ui, 3, format!("Saved sheet, but could not open browser: {e}")),
                },
                Err(e) => set_sheet_status(&ui, 3, format!("Could not write setup sheet: {e}")),
            }
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ss.on_save_html(move || {
            let Some(ui) = weak.upgrade() else { return };
            let (planner, data) = gather_live(&sh);
            let html = build_html_doc(&planner, &data, ui.get_is_dark());
            file_dialog::save_file(
                &ui,
                |d| {
                    d.set_title("Save printable Setup Sheet (HTML)")
                        .set_file_name("sweepspot-setup-sheet.html")
                        .add_filter("HTML Setup Sheet", &["html"])
                },
                move |ui, path| {
                    let path = file_dialog::ensure_extension(path, "html");
                    match std::fs::write(&path, html) {
                        Ok(()) => {
                            set_sheet_status(&ui, 1, format!("Saved printable Setup Sheet to {}", path.display()))
                        }
                        Err(e) => set_sheet_status(&ui, 3, format!("Could not save HTML: {e}")),
                    }
                },
            );
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ss.on_save_svg(move || {
            let Some(ui) = weak.upgrade() else { return };
            let (planner, data) = gather_live(&sh);
            let svg_doc = svg::render_blueprint_svg(
                &planner.layout,
                &planner.analysis,
                planner.compare_layout.as_ref(),
                &data,
                false,
            );
            file_dialog::save_file(
                &ui,
                |d| {
                    d.set_title("Save floor-plan blueprint (SVG)")
                        .set_file_name("sweepspot-blueprint.svg")
                        .add_filter("Vector Blueprint (SVG)", &["svg"])
                },
                move |ui, path| {
                    let path = file_dialog::ensure_extension(path, "svg");
                    match std::fs::write(&path, svg_doc) {
                        Ok(()) => set_sheet_status(&ui, 1, format!("Saved SVG blueprint to {}", path.display())),
                        Err(e) => set_sheet_status(&ui, 3, format!("Could not save SVG: {e}")),
                    }
                },
            );
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ss.on_copy_checklist(move || {
            if let Some(ui) = weak.upgrade() {
                copy_checklist_now(&ui, &sh);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ss.on_show_tape_mode(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.global::<SetupSheetUi>().set_open(false);
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            ui.global::<crate::RoomView>().set_mode(0);
            ui.global::<crate::RoomView>().invoke_view_changed();
            set_tape_measure_mode(&ui, true);
        });
    }
}
