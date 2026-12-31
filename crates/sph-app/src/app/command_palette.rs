//! Global `Ctrl+K` command and Sound lab quick-jump palette controller.

use std::rc::Rc;

use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::Shared;
use crate::{AppWindow, CommandItem, Learning, MeasureUi, Planner};

struct PaletteEntry {
    id: &'static str,
    dyn_id: Option<String>,
    category: &'static str,
    title: String,
    detail: String,
    shortcut: &'static str,
    accent: Color,
}

impl PaletteEntry {
    fn key(&self) -> String {
        self.dyn_id.clone().unwrap_or_else(|| self.id.to_string())
    }

    fn matches(&self, terms: &[&str]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let hay = format!("{} {} {}", self.category, self.title, self.detail).to_lowercase();
        terms.iter().all(|t| hay.contains(t))
    }

    fn to_ui(&self) -> CommandItem {
        CommandItem {
            id: self.key().into(),
            category: self.category.into(),
            title: self.title.clone().into(),
            detail: self.detail.clone().into(),
            shortcut: self.shortcut.into(),
            accent: self.accent,
        }
    }
}

fn pro_workflow_entries(blue: Color, green: Color, amber: Color, violet: Color) -> Vec<PaletteEntry> {
    vec![
        PaletteEntry {
            id: "action:autoplace",
            dyn_id: None,
            category: "ACTION",
            title: "Run Auto-place speakers".into(),
            detail: "Optimize speaker & sub placement in Room planner".into(),
            shortcut: "",
            accent: blue,
        },
        PaletteEntry {
            id: "action:snapshots",
            dyn_id: None,
            category: "ACTION",
            title: "Layout Snapshots (A/B compare)".into(),
            detail: "Save, name, and compare room layouts side-by-side".into(),
            shortcut: "",
            accent: blue,
        },
        PaletteEntry {
            id: "action:view3d",
            dyn_id: None,
            category: "ACTION",
            title: "Room planner · 3D View".into(),
            detail: "Inspect 3D room bounce rays, ceiling clouds, and speaker heights".into(),
            shortcut: "",
            accent: violet,
        },
        PaletteEntry {
            id: "action:viewside",
            dyn_id: None,
            category: "ACTION",
            title: "Room planner · Side Elevation".into(),
            detail: "Check tweeter ear-level height, floor & ceiling bounce angles".into(),
            shortcut: "",
            accent: violet,
        },
        PaletteEntry {
            id: "action:autoeq",
            dyn_id: None,
            category: "ACTION",
            title: "Run Auto PEQ (Optimize EQ)".into(),
            detail: "Switch to EQ & DSP and solve room-mode filters".into(),
            shortcut: "",
            accent: amber,
        },
        PaletteEntry {
            id: "action:seedlab",
            dyn_id: None,
            category: "ACTION",
            title: "Use my room in Sound Lab".into(),
            detail: "Seed interactive acoustic labs from your live Room planner dimensions".into(),
            shortcut: "",
            accent: green,
        },
    ]
}

fn setup_sheet_entries(ui: &AppWindow, green: Color, blue: Color) -> Vec<PaletteEntry> {
    let tape_on = ui.global::<Planner>().get_tape_measure_mode();
    vec![
        PaletteEntry {
            id: "action:setupsheet",
            dyn_id: None,
            category: "ACTION",
            title: "Room Setup Sheet & printable blueprint".into(),
            detail: "Wall distances, panel mounting, AVR/sub settings & HTML/SVG export".into(),
            shortcut: "Ctrl+P",
            accent: green,
        },
        PaletteEntry {
            id: "action:tapemode",
            dyn_id: None,
            category: "ACTION",
            title: if tape_on { "Exit Tape-measure mode".into() } else { "Tape-measure mode on floor plan".into() },
            detail: "Wall distances for speakers, seat & panels live on the plan".into(),
            shortcut: "T",
            accent: green,
        },
        PaletteEntry {
            id: "action:copychecklist",
            dyn_id: None,
            category: "ACTION",
            title: "Copy room setup checklist".into(),
            detail: "Copy tape-measure distances, treatment schedule, and hardware settings to clipboard".into(),
            shortcut: "",
            accent: blue,
        },
        PaletteEntry {
            id: "action:scoring",
            dyn_id: None,
            category: "PREFERENCE",
            title: "Target curve & scoring settings…".into(),
            detail: "Shared Preference curve (+dB), Room EQ plan, and Rating range across Plan, Measure & Tune".into(),
            shortcut: "",
            accent: green,
        },
    ]
}

fn build_entries(ui: &AppWindow) -> Vec<PaletteEntry> {
    let blue = Color::from_rgb_u8(59, 130, 246);
    let green = Color::from_rgb_u8(34, 197, 94);
    let amber = Color::from_rgb_u8(245, 158, 11);
    let violet = Color::from_rgb_u8(139, 92, 246);
    let slate = Color::from_rgb_u8(100, 116, 139);
    let imperial = ui.get_imperial();

    let mut out = vec![
        PaletteEntry {
            id: "nav:0",
            dyn_id: None,
            category: "NAVIGATE",
            title: "Room planner".into(),
            detail: "Floor plan layout and predicted acoustics".into(),
            shortcut: "Ctrl+1",
            accent: blue,
        },
        PaletteEntry {
            id: "nav:1",
            dyn_id: None,
            category: "NAVIGATE",
            title: "Measure".into(),
            detail: "Record microphone sweeps and compare positions".into(),
            shortcut: "Ctrl+2",
            accent: green,
        },
        PaletteEntry {
            id: "nav:2",
            dyn_id: None,
            category: "NAVIGATE",
            title: "Tune · Bass & Subs".into(),
            detail: "Component overlay, interference, phase & live subwoofer alignment".into(),
            shortcut: "Ctrl+3",
            accent: amber,
        },
        PaletteEntry {
            id: "nav:3",
            dyn_id: None,
            category: "NAVIGATE",
            title: "Tune · EQ & DSP".into(),
            detail: "Auto EQ room correction, multi-sub tuning & DSP export".into(),
            shortcut: "Ctrl+4",
            accent: violet,
        },
        PaletteEntry {
            id: "nav:4",
            dyn_id: None,
            category: "NAVIGATE",
            title: "Learn · Sound lab".into(),
            detail: "40 interactive acoustic visualisations".into(),
            shortcut: "Ctrl+5",
            accent: blue,
        },
        PaletteEntry {
            id: "nav:5",
            dyn_id: None,
            category: "NAVIGATE",
            title: "MCP · AI Server Setup".into(),
            detail: "Connect Claude, Cursor, Codex, or any MCP client (hardware-agnostic)".into(),
            shortcut: "Ctrl+6",
            accent: violet,
        },
        PaletteEntry {
            id: "action:quickstart",
            dyn_id: None,
            category: "ACTION",
            title: "Quick room setup wizard".into(),
            detail: "Set room dimensions, speaker layout and starter furnishings in one step".into(),
            shortcut: "",
            accent: blue,
        },
        PaletteEntry {
            id: "action:audiosetup",
            dyn_id: None,
            category: "ACTION",
            title: "Show Audio & scoring setup".into(),
            detail: "Toggle left Setup drawer (mic, calibration, speakers & crossover)".into(),
            shortcut: "[",
            accent: green,
        },
        PaletteEntry {
            id: "action:measure",
            dyn_id: None,
            category: "ACTION",
            title: "Start measurement".into(),
            detail: "Switch to Measure and begin a sweep when ready".into(),
            shortcut: "Space",
            accent: green,
        },
        PaletteEntry {
            id: "action:units",
            dyn_id: None,
            category: "PREFERENCE",
            title: if imperial {
                "Switch units to Metric (cm, °C)".into()
            } else {
                "Switch units to Imperial (ft · in, °F)".into()
            },
            detail: "Update all distances, room dimensions and temperature".into(),
            shortcut: "",
            accent: amber,
        },
        PaletteEntry {
            id: "action:theme:0",
            dyn_id: None,
            category: "APPEARANCE",
            title: "Theme: Follow system".into(),
            detail: "Match the operating system appearance".into(),
            shortcut: "",
            accent: slate,
        },
        PaletteEntry {
            id: "action:theme:1",
            dyn_id: None,
            category: "APPEARANCE",
            title: "Theme: Light".into(),
            detail: "Bright room / daytime palette".into(),
            shortcut: "",
            accent: amber,
        },
        PaletteEntry {
            id: "action:theme:2",
            dyn_id: None,
            category: "APPEARANCE",
            title: "Theme: Dark".into(),
            detail: "Dim room / night palette".into(),
            shortcut: "",
            accent: violet,
        },
        PaletteEntry {
            id: "action:shortcuts",
            dyn_id: None,
            category: "HELP",
            title: "Keyboard shortcuts & gestures".into(),
            detail: "Show the full hotkey reference overlay".into(),
            shortcut: "?",
            accent: slate,
        },
        PaletteEntry {
            id: "action:about",
            dyn_id: None,
            category: "HELP",
            title: "About SweepSpot".into(),
            detail: "Version info, data folder and links".into(),
            shortcut: "",
            accent: slate,
        },
        PaletteEntry {
            id: "action:debug",
            dyn_id: None,
            category: "HELP",
            title: "Export debug snapshot (JSON)".into(),
            detail: "Save an anonymized diagnostic file".into(),
            shortcut: "Ctrl+Shift+D",
            accent: slate,
        },
        PaletteEntry {
            id: "action:folder",
            dyn_id: None,
            category: "HELP",
            title: "Open data folder".into(),
            detail: "Reveal settings and saved sessions on disk".into(),
            shortcut: "",
            accent: slate,
        },
    ];

    out.extend(setup_sheet_entries(ui, green, blue));
    out.extend(pro_workflow_entries(blue, green, amber, violet));
    append_soundlab_entries(ui, &mut out);
    prioritize_for_mode(&mut out, ui.get_app_mode());
    out
}

fn prioritize_for_mode(entries: &mut Vec<PaletteEntry>, app_mode: i32) {
    let priority: &[&str] = match app_mode {
        0 => &[
            "action:autoplace",
            "action:setupsheet",
            "action:snapshots",
            "action:tapemode",
            "action:view3d",
            "action:viewside",
        ],
        1 => &["action:measure", "action:audiosetup", "action:scoring", "action:setupsheet"],
        2 => &["nav:3", "action:autoeq", "action:setupsheet"],
        3 => &["action:autoeq", "nav:2", "action:seedlab"],
        4 => &["action:seedlab", "nav:0", "nav:3"],
        _ => &["nav:0", "nav:1", "nav:3"],
    };
    let current_nav = format!("nav:{app_mode}");
    for e in entries.iter_mut() {
        if e.id == current_nav {
            e.detail.push_str(" (current)");
        }
    }
    let mut top: Vec<PaletteEntry> = Vec::with_capacity(priority.len());
    let mut rest: Vec<PaletteEntry> = Vec::with_capacity(entries.len());
    let mut current_entry: Option<PaletteEntry> = None;
    for e in entries.drain(..) {
        if e.id == current_nav && !priority.contains(&e.id) {
            current_entry = Some(e);
        } else {
            rest.push(e);
        }
    }
    for pid in priority {
        if let Some(pos) = rest.iter().position(|e| e.id == *pid) {
            top.push(rest.remove(pos));
        }
    }
    if let Some(cur) = current_entry {
        let insert_at = rest.iter().position(|e| !e.id.starts_with("nav:")).unwrap_or(rest.len());
        rest.insert(insert_at, cur);
    }
    top.extend(rest);
    *entries = top;
}

fn format_lab_detail(group: &str, subtitle: &str) -> String {
    if group.is_empty() {
        subtitle.to_string()
    } else {
        format!("{group} · {subtitle}")
    }
}

fn append_soundlab_entries(ui: &AppWindow, out: &mut Vec<PaletteEntry>) {
    let labs = ui.global::<Learning>().get_labs();
    let mut current_group = String::new();
    for lab in labs.iter() {
        if !lab.group.is_empty() {
            current_group = lab.group.to_string();
        }
        out.push(PaletteEntry {
            id: "lab",
            dyn_id: Some(format!("lab:{}", lab.id)),
            category: "SOUND LAB",
            title: lab.title.to_string(),
            detail: format_lab_detail(&current_group, &lab.subtitle),
            shortcut: "",
            accent: lab.accent,
        });
    }
}

fn push_filtered(ui: &AppWindow, query: &str) {
    let q = query.to_lowercase();
    let terms: Vec<&str> = q.split_whitespace().collect();
    let filtered: Vec<CommandItem> =
        build_entries(ui).into_iter().filter(|e| e.matches(&terms)).map(|e| e.to_ui()).collect();
    ui.set_command_items(ModelRc::from(Rc::new(VecModel::from(filtered))));
}

fn run_command(ui: &AppWindow, shared: &Shared, id: &str) {
    ui.set_show_command_palette(false);
    ui.set_command_query("".into());
    if let Some(mode_str) = id.strip_prefix("nav:") {
        if let Ok(mode) = mode_str.parse::<i32>() {
            ui.set_app_mode(mode);
            ui.invoke_app_mode_changed(mode);
        }
        return;
    }
    if let Some(lab_str) = id.strip_prefix("lab:") {
        if let Ok(lab_id) = lab_str.parse::<i32>() {
            ui.global::<Learning>().invoke_open_lab(lab_id);
        }
        return;
    }
    if let Some(theme_str) = id.strip_prefix("action:theme:") {
        if let Ok(mode) = theme_str.parse::<i32>() {
            ui.set_theme_mode(mode);
            ui.invoke_apply_theme();
            ui.invoke_theme_changed(mode);
        }
        return;
    }
    match id {
        "action:units" => {
            let next = !ui.get_imperial();
            ui.set_imperial(next);
            ui.invoke_units_changed(next);
        }
        "action:setupsheet" => ui.invoke_open_setup_sheet(),
        "action:tapemode" => {
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            let next = !ui.global::<Planner>().get_tape_measure_mode();
            if next && ui.global::<crate::RoomView>().get_mode() != 0 {
                ui.global::<crate::RoomView>().set_mode(0);
                ui.global::<crate::RoomView>().invoke_view_changed();
            }
            crate::planner_view::set_tape_measure_mode(ui, next);
        }
        "action:copychecklist" => crate::setup_sheet::copy_checklist_now(ui, shared),
        "action:autoplace" => {
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            ui.global::<Planner>().invoke_auto_place();
        }
        "action:snapshots" => {
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            ui.global::<Planner>().invoke_open_snapshots();
        }
        "action:view3d" => {
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            let rv = ui.global::<crate::RoomView>();
            rv.set_mode(1);
            rv.invoke_view_changed();
        }
        "action:viewside" => {
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            let rv = ui.global::<crate::RoomView>();
            rv.set_mode(2);
            rv.invoke_view_changed();
        }
        "action:autoeq" => {
            if ui.get_app_mode() != 3 {
                ui.set_app_mode(3);
                ui.invoke_app_mode_changed(3);
            }
            ui.global::<crate::EqStudio>().invoke_optimize_clicked();
        }
        "action:seedlab" => {
            if ui.get_app_mode() != 4 {
                ui.set_app_mode(4);
                ui.invoke_app_mode_changed(4);
            }
            ui.global::<Learning>().invoke_seed_from_room();
        }
        "action:scoring" => ui.global::<MeasureUi>().set_target_scoring_open(true),
        "action:quickstart" => {
            if ui.get_app_mode() != 0 {
                ui.set_app_mode(0);
                ui.invoke_app_mode_changed(0);
            }
            ui.global::<Planner>().invoke_open_quick_start();
        }
        "action:audiosetup" => {
            if ui.get_app_mode() != 1 {
                ui.set_app_mode(1);
                ui.invoke_app_mode_changed(1);
            }
            let m = ui.global::<MeasureUi>();
            m.set_setup_rail_open(true);
            m.set_setup_collapsed(false);
            m.invoke_setup_collapsed_toggled(false);
            m.invoke_rail_layout_changed();
        }
        "action:measure" => {
            if ui.get_app_mode() != 1 {
                ui.set_app_mode(1);
                ui.invoke_app_mode_changed(1);
            }
            let m = ui.global::<MeasureUi>();
            if !m.get_busy() && !m.get_noise_playing() {
                m.invoke_measure();
            }
        }
        "action:shortcuts" => ui.set_show_shortcuts_flag(true),
        "action:about" => ui.set_show_about_flag(true),
        "action:debug" => ui.invoke_export_debug_snapshot(),
        "action:folder" => ui.invoke_open_data_folder(),
        _ => {}
    }
}

/// Wire the `Ctrl+K` command palette callbacks.
pub(super) fn connect(ui: &AppWindow, shared: &Shared) {
    {
        let weak = ui.as_weak();
        ui.on_open_command_palette(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_command_query("".into());
            push_filtered(&ui, "");
            ui.set_show_command_palette(true);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_command_query_changed(move |q: SharedString| {
            if let Some(ui) = weak.upgrade() {
                push_filtered(&ui, &q);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ui.on_run_command(move |id: SharedString| {
            if let Some(ui) = weak.upgrade() {
                run_command(&ui, &sh, &id);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::format_lab_detail;

    #[test]
    fn lab_detail_uses_carried_group_without_leading_separator() {
        assert_eq!(format_lab_detail("Boundaries", "Wall bounce"), "Boundaries · Wall bounce");
        assert_eq!(format_lab_detail("", "Wall bounce"), "Wall bounce");
    }
}
