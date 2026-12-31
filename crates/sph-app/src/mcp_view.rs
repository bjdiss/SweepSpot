//! Native `MCP` tab controller (`app-mode == 5`): one-click automatic client installer,
//! live stdio JSON-RPC self-test, universal hardware profile management, and manual snippets.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::mcp_install::{self, ClientInstallState, ClientKind, ClientStatus, InstallOptions, ServerCommand};
use crate::{AppWindow, McpClientItem, McpGuide};

const MCP_DOCS_URL: &str = "https://github.com/edgesff/SweepSpot/blob/main/docs/MCP.md";
const HARDWARE_PROFILE_FILENAME: &str = "hardware-profile.json";

struct McpCtrl {
    ui: slint::Weak<AppWindow>,
    return_mode: Option<i32>,
    server_cmd: ServerCommand,
    demo_only: bool,
    attach_hardware: bool,
    selected_client: i32,
    selected_prompt: i32,
    auto_verified_once: bool,
    verify_gen: u64,
}

thread_local! {
    static CTRL: RefCell<Option<Rc<RefCell<McpCtrl>>>> = const { RefCell::new(None) };
}

pub fn setup(ui: &AppWindow) {
    let hw_path = hardware_profile_path();
    let hw_exists = hw_path.as_ref().is_some_and(|p| p.is_file());
    let ctrl = Rc::new(RefCell::new(McpCtrl {
        ui: ui.as_weak(),
        return_mode: None,
        server_cmd: mcp_install::resolve_server_command(),
        demo_only: false,
        attach_hardware: hw_exists,
        selected_client: 0,
        selected_prompt: 0,
        auto_verified_once: false,
        verify_gen: 0,
    }));
    CTRL.with(|slot| *slot.borrow_mut() = Some(ctrl.clone()));

    let g = ui.global::<McpGuide>();
    g.set_hardware_template(hardware_profile_template().into());
    push_all(ui, &ctrl.borrow());

    wire_installer_callbacks(&g, &ctrl);
    wire_manual_and_prompt_callbacks(&g, &ctrl);
}

fn wire_installer_callbacks(g: &McpGuide<'_>, ctrl: &Rc<RefCell<McpCtrl>>) {
    let c = ctrl.clone();
    g.on_install_client(move |id| {
        let Some(kind) = ClientKind::from_id(id.as_str()) else { return };
        let (ui_opt, cmd, opts) = {
            let m = c.borrow();
            (m.ui.upgrade(), m.server_cmd.clone(), current_options(&m))
        };
        let Some(ui) = ui_opt else { return };
        match mcp_install::install_client(kind, &cmd, &opts) {
            Ok(msg) => {
                push_all(&ui, &c.borrow());
                set_feedback(&ui, 1, &msg);
            }
            Err(err) => {
                push_all(&ui, &c.borrow());
                set_feedback(&ui, 3, &err);
            }
        }
    });

    let c = ctrl.clone();
    g.on_uninstall_client(move |id| {
        let Some(kind) = ClientKind::from_id(id.as_str()) else { return };
        let ui_opt = c.borrow().ui.upgrade();
        let Some(ui) = ui_opt else { return };
        match mcp_install::uninstall_client(kind) {
            Ok(msg) => {
                push_all(&ui, &c.borrow());
                set_feedback(&ui, 1, &msg);
            }
            Err(err) => {
                push_all(&ui, &c.borrow());
                set_feedback(&ui, 3, &err);
            }
        }
    });

    let c = ctrl.clone();
    g.on_install_all_detected(move || {
        let (ui_opt, cmd, opts) = {
            let m = c.borrow();
            (m.ui.upgrade(), m.server_cmd.clone(), current_options(&m))
        };
        let Some(ui) = ui_opt else { return };
        let statuses = mcp_install::inspect_all_clients(&cmd, &opts);
        let mut installed_names = Vec::new();
        let mut errors = Vec::new();
        for st in statuses {
            let needs_action =
                matches!(st.state, ClientInstallState::DetectedNotInstalled | ClientInstallState::InstalledNeedsUpdate);
            if !needs_action {
                continue;
            }
            match mcp_install::install_client(st.kind, &cmd, &opts) {
                Ok(_) => installed_names.push(st.kind.name()),
                Err(e) => errors.push(format!("{}: {e}", st.kind.name())),
            }
        }
        push_all(&ui, &c.borrow());
        if !errors.is_empty() {
            set_feedback(&ui, 3, &errors.join(" · "));
        } else if installed_names.is_empty() {
            set_feedback(&ui, 0, "All detected AI clients are already up to date.");
        } else {
            set_feedback(
                &ui,
                1,
                &format!(
                    "Installed SweepSpot MCP into {}. Restart those apps to activate.",
                    installed_names.join(", ")
                ),
            );
        }
    });

    let c = ctrl.clone();
    g.on_test_server(move || {
        let (ui_opt, cmd, opts, gen) = {
            let mut m = c.borrow_mut();
            m.verify_gen = m.verify_gen.wrapping_add(1);
            (m.ui.upgrade(), m.server_cmd.clone(), current_options(&m), m.verify_gen)
        };
        if let Some(ui) = ui_opt {
            start_live_self_test(&ui, cmd, opts, gen, true);
        }
    });

    let c = ctrl.clone();
    g.on_refresh_status(move || {
        let mut m = c.borrow_mut();
        m.server_cmd = mcp_install::resolve_server_command();
        if let Some(ui) = m.ui.upgrade() {
            invalidate_verification(&ui, &mut m);
            push_all(&ui, &m);
            set_feedback(&ui, 0, "Refreshed MCP server command and client statuses.");
        }
    });

    let c = ctrl.clone();
    g.on_demo_only_toggled(move |on| {
        let mut m = c.borrow_mut();
        let changed = m.demo_only != on;
        m.demo_only = on;
        if let Some(ui) = m.ui.upgrade() {
            if changed {
                invalidate_verification(&ui, &mut m);
            }
            push_all(&ui, &m);
            clear_feedback(&ui);
        }
    });

    let c = ctrl.clone();
    g.on_attach_hardware_toggled(move |on| {
        let mut m = c.borrow_mut();
        let next = on && hardware_profile_path().is_some_and(|p| p.is_file());
        let changed = m.attach_hardware != next;
        m.attach_hardware = next;
        if let Some(ui) = m.ui.upgrade() {
            if changed {
                invalidate_verification(&ui, &mut m);
            }
            push_all(&ui, &m);
            clear_feedback(&ui);
        }
    });

    let c = ctrl.clone();
    g.on_create_or_open_hardware_profile(move || {
        let ui_opt = c.borrow().ui.upgrade();
        let Some(ui) = ui_opt else { return };
        let Some(path) = hardware_profile_path() else {
            set_feedback(&ui, 3, "Could not resolve SweepSpot data folder for hardware-profile.json.");
            return;
        };
        let created = if !path.is_file() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&path, format!("{}\n", hardware_profile_template())) {
                set_feedback(&ui, 3, &format!("Failed to write {}: {e}", path.display()));
                return;
            }
            true
        } else {
            false
        };
        {
            let mut m = c.borrow_mut();
            if created {
                if !m.attach_hardware {
                    invalidate_verification(&ui, &mut m);
                }
                m.attach_hardware = true;
            }
            push_all(&ui, &m);
        }
        let open_note = match crate::storage::open_local_file(&path) {
            Ok(()) => format!("Opened {}", path.display()),
            Err(e) => format!("Saved {} ({e})", path.display()),
        };
        if created {
            set_feedback(&ui, 1, &format!("Created & enabled --hardware profile. {open_note}"));
        } else {
            set_feedback(&ui, 0, &open_note);
        }
    });
}

fn wire_manual_and_prompt_callbacks(g: &McpGuide<'_>, ctrl: &Rc<RefCell<McpCtrl>>) {
    let c = ctrl.clone();
    g.on_toggle_manual(move || {
        let ui = c.borrow().ui.upgrade();
        if let Some(ui) = ui {
            let cur = ui.global::<McpGuide>().get_show_manual();
            ui.global::<McpGuide>().set_show_manual(!cur);
        }
    });

    let c = ctrl.clone();
    g.on_client_changed(move |idx| {
        let mut m = c.borrow_mut();
        m.selected_client = idx.clamp(0, 6);
        if let Some(ui) = m.ui.upgrade() {
            push_manual(&ui, &m);
        }
    });

    let c = ctrl.clone();
    g.on_prompt_changed(move |idx| {
        let mut m = c.borrow_mut();
        m.selected_prompt = idx.clamp(0, 3);
        if let Some(ui) = m.ui.upgrade() {
            push_prompt(&ui, &m);
        }
    });

    let c = ctrl.clone();
    g.on_copy_config(move || {
        let m = c.borrow();
        if let Some(ui) = m.ui.upgrade() {
            let text = ui.global::<McpGuide>().get_config_snippet().to_string();
            copy_with_feedback(&ui, &text, "Copied manual MCP configuration to clipboard.");
        }
    });

    let c = ctrl.clone();
    g.on_copy_command(move || {
        let m = c.borrow();
        if let Some(ui) = m.ui.upgrade() {
            let text = m.server_cmd.display_command(&current_options(&m));
            copy_with_feedback(&ui, &text, "Copied MCP launch command to clipboard.");
        }
    });

    let c = ctrl.clone();
    g.on_copy_prompt(move || {
        let m = c.borrow();
        if let Some(ui) = m.ui.upgrade() {
            let text = ui.global::<McpGuide>().get_prompt_snippet().to_string();
            copy_with_feedback(&ui, &text, "Copied starter prompt to clipboard. Paste it into your AI chat!");
        }
    });

    let c = ctrl.clone();
    g.on_copy_hardware_template(move || {
        let m = c.borrow();
        if let Some(ui) = m.ui.upgrade() {
            copy_with_feedback(
                &ui,
                hardware_profile_template(),
                "Copied universal hardware profile JSON template to clipboard.",
            );
        }
    });

    g.on_open_mcp_docs(open_mcp_docs);

    let c = ctrl.clone();
    g.on_dismiss_feedback(move || {
        let ui = c.borrow().ui.upgrade();
        if let Some(ui) = ui {
            clear_feedback(&ui);
        }
    });

    let c = ctrl.clone();
    g.on_go_back(move || {
        let (ui_opt, target) = {
            let mut m = c.borrow_mut();
            let target = m.return_mode.take().unwrap_or(0);
            (m.ui.upgrade(), target)
        };
        if let Some(ui) = ui_opt {
            ui.set_app_mode(target);
            ui.invoke_app_mode_changed(target);
        }
    });
}

/// Refresh MCP tab indicators (e.g. after `hardware-profile.json` is live-reloaded).
pub fn refresh_live(ui: &AppWindow) {
    CTRL.with(|slot| {
        let Some(ctrl) = slot.borrow().clone() else { return };
        if let Ok(m) = ctrl.try_borrow() {
            push_all(ui, &m);
        };
    });
}

/// Record a live-reload action received from an AI MCP client so the MCP tab shows live activity.
pub fn record_live_activity(ui: &AppWindow, label: &str) {
    let g = ui.global::<McpGuide>();
    let n = g.get_activity_count().saturating_add(1);
    g.set_activity_count(n);
    g.set_last_activity_text(label.into());
}

/// Called by `app/connect.rs` when switching into or out of the MCP tab (`mode == 5`).
pub fn on_app_mode_changed(ui: &AppWindow, active: bool, prev_mode: Option<i32>) {
    let maybe_test = CTRL.with(|slot| {
        let ctrl = slot.borrow().clone()?;
        let mut m = ctrl.borrow_mut();
        if active {
            if let Some(prev) = prev_mode.filter(|p| (0..=4).contains(p)) {
                m.return_mode = Some(prev);
            }
            ui.global::<McpGuide>().set_return_label(mode_back_label(m.return_mode.unwrap_or(0)).into());
            let next_cmd = mcp_install::resolve_server_command();
            if next_cmd != m.server_cmd {
                m.server_cmd = next_cmd;
                invalidate_verification(ui, &mut m);
            }
            push_all(ui, &m);
            if !m.auto_verified_once {
                m.auto_verified_once = true;
                m.verify_gen = m.verify_gen.wrapping_add(1);
                return Some((m.server_cmd.clone(), current_options(&m), m.verify_gen));
            }
        } else {
            clear_feedback(ui);
        }
        None
    });

    if let Some((cmd, opts, gen)) = maybe_test {
        start_live_self_test(ui, cmd, opts, gen, false);
    }
}

fn invalidate_verification(ui: &AppWindow, m: &mut McpCtrl) {
    m.verify_gen = m.verify_gen.wrapping_add(1);
    let g = ui.global::<McpGuide>();
    g.set_verify_state(0);
    g.set_verify_text("Click Test Server to run a live JSON-RPC handshake.".into());
}

fn start_live_self_test(ui: &AppWindow, cmd: ServerCommand, opts: InstallOptions, gen: u64, announce: bool) {
    let g = ui.global::<McpGuide>();
    g.set_verify_state(1);
    g.set_verify_text("Running live JSON-RPC stdio handshake…".into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let res = mcp_install::verify_server_live(&cmd, &opts);
        let _ = slint::invoke_from_event_loop(move || {
            let is_current = CTRL.with(|slot| slot.borrow().as_ref().is_some_and(|c| c.borrow().verify_gen == gen));
            if !is_current {
                return;
            }
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<McpGuide>();
            g.set_verify_state(if res.ok { 2 } else { 3 });
            g.set_verify_text(res.message.clone().into());
            if announce && ui.get_app_mode() == 5 {
                set_feedback(&ui, if res.ok { 1 } else { 3 }, &res.message);
            }
        });
    });
}

fn current_options(m: &McpCtrl) -> InstallOptions {
    let hw = if m.attach_hardware { hardware_profile_path().filter(|p| p.is_file()) } else { None };
    InstallOptions { demo_only: m.demo_only, hardware_profile_path: hw }
}

fn push_all(ui: &AppWindow, m: &McpCtrl) {
    let opts = current_options(m);
    let g = ui.global::<McpGuide>();
    g.set_server_mode_label(
        if m.server_cmd.is_standalone { "sweepspot-mcp" } else { "Built-in server (sweepspot --mcp)" }.into(),
    );
    g.set_server_command_display(m.server_cmd.display_command(&opts).into());
    g.set_in_temp_dir(m.server_cmd.in_temp_dir);
    g.set_demo_only(m.demo_only);

    let hw_path = hardware_profile_path();
    let hw_exists = hw_path.as_ref().is_some_and(|p| p.is_file());
    g.set_hardware_profile_exists(hw_exists);
    g.set_hardware_profile_path(hw_path.map(|p| p.display().to_string()).unwrap_or_default().into());
    g.set_attach_hardware_profile(m.attach_hardware && hw_exists);

    let statuses = mcp_install::inspect_all_clients(&m.server_cmd, &opts);
    let mut installable_detected = 0i32;
    let mut installed_count = 0i32;
    let rows: Vec<McpClientItem> = statuses
        .iter()
        .map(|st| {
            if matches!(st.state, ClientInstallState::DetectedNotInstalled | ClientInstallState::InstalledNeedsUpdate) {
                installable_detected += 1;
            }
            if matches!(st.state, ClientInstallState::InstalledUpToDate | ClientInstallState::InstalledNeedsUpdate) {
                installed_count += 1;
            }
            client_status_to_ui(st)
        })
        .collect();
    g.set_installable_detected_count(installable_detected);
    g.set_installed_count(installed_count);
    g.set_clients(ModelRc::from(Rc::new(VecModel::from(rows))));

    push_manual(ui, m);
    push_prompt(ui, m);
}

fn client_status_to_ui(st: &ClientStatus) -> McpClientItem {
    let (badge_text, badge_kind, detail, installed, needs_update, has_error, action_label) = match &st.state {
        ClientInstallState::InstalledUpToDate => ("INSTALLED", 1, String::new(), true, false, false, "Installed"),
        ClientInstallState::InstalledNeedsUpdate => (
            "UPDATE READY",
            2,
            "Points to a different path or flags — click Update to sync.".into(),
            true,
            true,
            false,
            "Update",
        ),
        ClientInstallState::DetectedNotInstalled => ("DETECTED", 3, String::new(), false, false, false, "Install"),
        ClientInstallState::NotDetected => ("NOT FOUND", 0, String::new(), false, false, false, "Install"),
        ClientInstallState::ConfigError(err) => ("CONFIG ERROR", 4, err.clone(), false, false, true, "Blocked"),
    };
    McpClientItem {
        id: st.kind.id().into(),
        name: st.kind.name().into(),
        config_path: st.config_path.display().to_string().into(),
        badge_text: badge_text.into(),
        badge_kind,
        detail: detail.into(),
        installed,
        needs_update,
        has_error,
        action_label: action_label.into(),
    }
}

fn push_manual(ui: &AppWindow, m: &McpCtrl) {
    let g = ui.global::<McpGuide>();
    g.set_selected_client(m.selected_client);
    let opts = current_options(m);
    let (where_text, snippet) = build_manual_config(m.selected_client, &m.server_cmd, &opts);
    g.set_client_where(where_text.into());
    g.set_config_snippet(snippet.into());
}

fn push_prompt(ui: &AppWindow, m: &McpCtrl) {
    let g = ui.global::<McpGuide>();
    g.set_selected_prompt(m.selected_prompt);
    let (title, body) = starter_prompt(m.selected_prompt);
    g.set_prompt_title(title.into());
    g.set_prompt_snippet(body.into());
}

fn copy_with_feedback(ui: &AppWindow, text: &str, ok_msg: &str) {
    match crate::eq_view::copy_text_to_clipboard(text) {
        Ok(()) => set_feedback(ui, 1, ok_msg),
        Err(e) => set_feedback(ui, 2, &format!("Clipboard unavailable ({e}) — select and copy manually.")),
    }
}

fn set_feedback(ui: &AppWindow, kind: i32, msg: &str) {
    let g = ui.global::<McpGuide>();
    g.set_feedback_kind(kind);
    g.set_feedback_text(msg.into());
}

fn clear_feedback(ui: &AppWindow) {
    ui.global::<McpGuide>().set_feedback_text("".into());
}

fn hardware_profile_path() -> Option<PathBuf> {
    crate::storage::file(HARDWARE_PROFILE_FILENAME)
}

fn mode_back_label(mode: i32) -> &'static str {
    match mode {
        0 => "Back to Room planner",
        1 => "Back to Measure",
        2 => "Back to Tune (Bass & Subs)",
        3 => "Back to Tune (EQ & DSP)",
        4 => "Back to Sound lab",
        _ => "Back",
    }
}

fn open_mcp_docs() {
    if let Ok(cur) = std::env::current_exe() {
        for anc in cur.ancestors().skip(1).take(5) {
            let local = anc.join("docs").join("MCP.md");
            if local.is_file() && crate::storage::open_local_file(&local).is_ok() {
                return;
            }
        }
    }
    if Path::new("docs/MCP.md").is_file() && crate::storage::open_local_file(Path::new("docs/MCP.md")).is_ok() {
        return;
    }
    crate::storage::open_url(MCP_DOCS_URL);
}

fn json_escape(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

pub(crate) fn build_manual_config(
    client_idx: i32,
    cmd: &ServerCommand,
    opts: &InstallOptions,
) -> (&'static str, String) {
    let prog = cmd.program_string();
    let args = cmd.args_for(opts);
    let escaped_prog = json_escape(&prog);
    let escaped_args = serde_json::to_string(&args).unwrap_or_else(|_| "[]".into());
    let quoted_cmd = cmd.display_command(opts);

    match client_idx {
        0 => (
            "Paste into claude_desktop_config.json (or use the one-click Install button above):",
            format!(
                "{{\n  \"mcpServers\": {{\n    \"sweepspot\": {{\n      \"command\": {escaped_prog},\n      \"args\": {escaped_args}\n    }}\n  }}\n}}"
            ),
        ),
        1 => (
            "Run once in your terminal to register SweepSpot with Claude Code:",
            format!("claude mcp add --transport stdio sweepspot -- {quoted_cmd}"),
        ),
        2 => (
            "Paste into ~/.cursor/mcp.json or .cursor/mcp.json:",
            format!(
                "{{\n  \"mcpServers\": {{\n    \"sweepspot\": {{\n      \"command\": {escaped_prog},\n      \"args\": {escaped_args}\n    }}\n  }}\n}}"
            ),
        ),
        3 => (
            "Add to ~/.codex/config.toml:",
            format!("[mcp_servers.sweepspot]\ncommand = {escaped_prog}\nargs = {escaped_args}"),
        ),
        4 => (
            "Paste into VS Code User/mcp.json or .vscode/mcp.json:",
            format!(
                "{{\n  \"servers\": {{\n    \"sweepspot\": {{\n      \"type\": \"stdio\",\n      \"command\": {escaped_prog},\n      \"args\": {escaped_args}\n    }}\n  }}\n}}"
            ),
        ),
        5 => (
            "Standard MCP JSON (works with T3 Code, Windsurf, Cline, Zed, and custom MCP hosts):",
            format!(
                "{{\n  \"name\": \"sweepspot\",\n  \"command\": {escaped_prog},\n  \"args\": {escaped_args}\n}}"
            ),
        ),
        _ => (
            "Optional startup flags supported by both `sweepspot --mcp` and `sweepspot-mcp`:",
            format!(
                "{quoted_cmd} \\\n  --demo-only            # Block real audio hardware (simulated rooms only)\n  --hardware rig.json    # Pre-load your universal hardware spec\n  --room room.sphroom    # Pre-load a 3D room layout\n  --session take.sphs    # Pre-load a measurement session\n  --cal mic_cal.txt      # Pre-load a microphone calibration file\n  --data-dir ./exports   # Default folder for sessions & DSP exports"
            ),
        ),
    }
}

pub(crate) fn starter_prompt(idx: i32) -> (&'static str, &'static str) {
    match idx {
        0 => (
            "Sync from your SweepSpot Room Planner & run full calibration",
            "I configured the Room Planner and Measure Setup in SweepSpot exactly how my room is set up.\n\
             Pull my live SweepSpot layout, devices, and mic calibration with sync_desktop_app_state, check my mic level, run a safe -18 dBFS sweep, analyze crossover & sub alignment, and show me the best Room EQ option for my hardware.",
        ),
        1 => (
            "Guided incremental single-speaker placement walk",
            "Let's do a series of measurements on my left speaker only while I move it incrementally (10 cm steps) from the front wall and side wall.\n\
             Pull my room layout first, wait for me to say 'ready' before each sweep, log my front/side wall distances on every take, and compare bass roughness and SBIR dips after every move until we find the sweet spot.",
        ),
        2 => (
            "Deploy solved EQ into EqualizerAPO / PipeWire & re-measure to confirm",
            "Solve the best Room EQ for my latest measurement (respecting my hardware profile limits), load it directly into EqualizerAPO (or PipeWire) with dsp_deploy, then wait for me to confirm and run a verification sweep to prove the measured before-vs-after improvement.",
        ),
        _ => (
            "Practice safely in simulated Demo Mode (no mic needed)",
            "Open SweepSpot in demo mode via sync_desktop_app_state(action='show_app', demo=true), sync the simulated room with the Room Planner using demo_room_control(action='sync_from_planner'), and walk me through a full measurement (demo:simulated-5.1 or demo:simulated-2.1-shared + demo:simulated), deterministic speaker move confirmation, crossover recommendation, subwoofer alignment, and Room EQ comparison — without touching my real audio hardware.",
        ),
    }
}

pub(crate) fn hardware_profile_template() -> &'static str {
    r#"{
  "name": "My Stereo + Sub System",
  "dsp_target": "equalizer_apo",
  "sample_rate_hz": 48000,
  "peq_band_limit": 10,
  "supports_fir": false,
  "supports_mimo": false,
  "supports_delay": true,
  "max_delay_ms": 20.0,
  "supports_polarity_invert": true,
  "crossover_in_hardware": true,
  "default_crossover_hz": 80.0,
  "speakers": [
    { "channel": 0, "role": "left",  "label": "Left Main",   "kind": "stand_mount", "f3_low_hz": 55 },
    { "channel": 1, "role": "right", "label": "Right Main",  "kind": "stand_mount", "f3_low_hz": 55 },
    { "channel": 2, "role": "sub",   "label": "Subwoofer 1", "f3_low_hz": 24 }
  ],
  "routing": {
    "input_id": null,
    "output_id": null,
    "calibration_path": null
  }
}"#
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cmd() -> ServerCommand {
        ServerCommand {
            program: PathBuf::from(r"C:\Program Files\SweepSpot\sweepspot.exe"),
            prefix_args: vec!["--mcp".into()],
            is_standalone: false,
            in_temp_dir: false,
        }
    }

    #[test]
    fn manual_json_configs_are_valid_json_with_windows_paths_and_embedded_mcp_flag() {
        let cmd = sample_cmd();
        for idx in [0, 2, 4, 5] {
            for demo in [false, true] {
                let opts = InstallOptions { demo_only: demo, hardware_profile_path: None };
                let (where_txt, snippet) = build_manual_config(idx, &cmd, &opts);
                assert!(!where_txt.is_empty());
                let parsed: serde_json::Value = serde_json::from_str(&snippet)
                    .unwrap_or_else(|e| panic!("client {idx} invalid JSON: {e}\n{snippet}"));
                let dumped = parsed.to_string();
                assert!(dumped.contains("sweepspot.exe"));
                assert!(dumped.contains("--mcp"));
                assert_eq!(dumped.contains("--demo-only"), demo);
            }
        }
    }

    #[test]
    fn cli_and_toml_manual_configs_handle_spaces_and_flags() {
        let cmd = ServerCommand {
            program: PathBuf::from("/opt/My Apps/sweepspot"),
            prefix_args: vec!["--mcp".into()],
            is_standalone: false,
            in_temp_dir: false,
        };
        let opts = InstallOptions { demo_only: true, hardware_profile_path: None };
        let (_, claude_code) = build_manual_config(1, &cmd, &opts);
        assert!(claude_code.contains("\"/opt/My Apps/sweepspot\" --mcp --stdio --demo-only"));

        let (_, codex) = build_manual_config(3, &cmd, &opts);
        assert!(codex.contains("[mcp_servers.sweepspot]"));
        assert!(codex.contains("--demo-only"));
    }

    #[test]
    fn hardware_template_is_valid_json_and_generic() {
        let val: serde_json::Value = serde_json::from_str(hardware_profile_template()).expect("valid template JSON");
        assert_eq!(val["name"], "My Stereo + Sub System");
        let speakers = val["speakers"].as_array().unwrap();
        assert_eq!(speakers.len(), 3);
        assert_eq!(speakers[0]["label"], "Left Main");
        assert_eq!(speakers[1]["label"], "Right Main");
        assert_eq!(speakers[2]["label"], "Subwoofer 1");
        assert!(val["routing"]["input_id"].is_null());
        assert!(val["routing"]["output_id"].is_null());
    }
}
