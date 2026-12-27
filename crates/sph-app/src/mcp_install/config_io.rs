//! Atomic, backup-safe JSON & TOML config file inspection, upsert, and removal for MCP clients.

use super::toml_config;
use super::{ClientInstallState, ClientKind, InstallOptions, ServerCommand};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

const BACKUP_SUFFIX: &str = "sweepspot.bak";

pub fn install_client_at(
    kind: ClientKind,
    path: &Path,
    cmd: &ServerCommand,
    opts: &InstallOptions,
) -> Result<(), String> {
    let prog = cmd.program_string();
    let args = cmd.args_for(opts);
    let existing = read_optional(path)?;

    let updated = if kind == ClientKind::Codex {
        toml_config::upsert_mcp_server(&existing, &prog, &args)?
    } else {
        upsert_json_mcp_entry(&existing, kind, &prog, &args)?
    };

    atomic_write_with_backup(path, &updated)?;

    // Post-write read-back verification ensures the written file parses cleanly and matches.
    match inspect_config_file(kind, path, true, &prog, &args) {
        ClientInstallState::InstalledUpToDate => Ok(()),
        ClientInstallState::ConfigError(e) => Err(format!("Post-write verification failed: {e}")),
        other => Err(format!("Post-write verification returned unexpected state: {other:?}")),
    }
}

pub fn uninstall_client_at(kind: ClientKind, path: &Path) -> Result<bool, String> {
    if !path.is_file() {
        return Ok(false);
    }
    let existing = read_optional(path)?;
    if existing.trim_start_matches('\u{FEFF}').trim().is_empty() {
        return Ok(false);
    }
    let (updated, removed) = if kind == ClientKind::Codex {
        toml_config::remove_mcp_server(&existing)?
    } else {
        remove_json_mcp_entry(&existing, kind)?
    };
    if removed {
        atomic_write_with_backup(path, &updated)?;
    }
    Ok(removed)
}

pub(super) fn inspect_config_file(
    kind: ClientKind,
    path: &Path,
    detected: bool,
    expected_prog: &str,
    expected_args: &[String],
) -> ClientInstallState {
    if !path.is_file() {
        return if detected { ClientInstallState::DetectedNotInstalled } else { ClientInstallState::NotDetected };
    }
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => return ClientInstallState::ConfigError(format!("unreadable file: {e}")),
    };
    let raw_clean = raw.trim_start_matches('\u{FEFF}');
    if raw_clean.trim().is_empty() {
        return if detected { ClientInstallState::DetectedNotInstalled } else { ClientInstallState::NotDetected };
    }

    if kind == ClientKind::Codex {
        return match toml_config::inspect_mcp_server(raw_clean) {
            Ok(Some(entry)) if entry.matches(expected_prog, expected_args) => ClientInstallState::InstalledUpToDate,
            Ok(Some(_)) => ClientInstallState::InstalledNeedsUpdate,
            Ok(None) => {
                if detected {
                    ClientInstallState::DetectedNotInstalled
                } else {
                    ClientInstallState::NotDetected
                }
            }
            Err(e) => ClientInstallState::ConfigError(format!("invalid TOML: {e}")),
        };
    }

    let val: Value = match serde_json::from_str(raw_clean) {
        Ok(v) => v,
        Err(e) => return ClientInstallState::ConfigError(format!("invalid JSON: {e}")),
    };
    let Some(root_obj) = val.as_object() else {
        return ClientInstallState::ConfigError("top-level JSON value must be an object".into());
    };
    let key = kind.json_root_key();
    let Some(servers_val) = root_obj.get(key) else {
        return if detected { ClientInstallState::DetectedNotInstalled } else { ClientInstallState::NotDetected };
    };
    let Some(servers_obj) = servers_val.as_object() else {
        return ClientInstallState::ConfigError(format!("'{key}' must be a JSON object"));
    };
    let Some(entry) = servers_obj.get("sweepspot") else {
        return if detected { ClientInstallState::DetectedNotInstalled } else { ClientInstallState::NotDetected };
    };
    let prog_ok = entry.get("command").and_then(Value::as_str) == Some(expected_prog);
    let args_ok = entry.get("args").and_then(Value::as_array).is_some_and(|arr| {
        arr.len() == expected_args.len()
            && arr.iter().zip(expected_args).all(|(v, exp)| v.as_str() == Some(exp.as_str()))
    });
    let type_ok = !kind.include_stdio_type() || entry.get("type").and_then(Value::as_str) == Some("stdio");

    if prog_ok && args_ok && type_ok {
        ClientInstallState::InstalledUpToDate
    } else {
        ClientInstallState::InstalledNeedsUpdate
    }
}

fn upsert_json_mcp_entry(existing: &str, kind: ClientKind, prog: &str, args: &[String]) -> Result<String, String> {
    let trimmed = existing.trim_start_matches('\u{FEFF}');
    let mut root = if trimmed.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str::<Value>(trimmed)
            .map_err(|e| format!("Refusing to overwrite invalid JSON in {} config: {e}", kind.name()))?
    };
    let obj =
        root.as_object_mut().ok_or_else(|| format!("Expected top-level JSON object in {} config.", kind.name()))?;

    let key = kind.json_root_key();
    let servers = obj.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    let servers_map = servers
        .as_object_mut()
        .ok_or_else(|| format!("Field '{key}' in {} config is not a JSON object.", kind.name()))?;

    let entry = if kind.include_stdio_type() {
        json!({ "type": "stdio", "command": prog, "args": args })
    } else {
        json!({ "command": prog, "args": args })
    };
    servers_map.insert("sweepspot".into(), entry);

    let mut out = serde_json::to_string_pretty(&root).map_err(|e| format!("JSON serialize failed: {e}"))?;
    out.push('\n');
    Ok(out)
}

fn remove_json_mcp_entry(existing: &str, kind: ClientKind) -> Result<(String, bool), String> {
    let trimmed = existing.trim_start_matches('\u{FEFF}');
    let mut root: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Refusing to modify invalid JSON in {} config: {e}", kind.name()))?;
    let removed = root
        .as_object_mut()
        .and_then(|o| o.get_mut(kind.json_root_key()))
        .and_then(Value::as_object_mut)
        .and_then(|m| m.remove("sweepspot"))
        .is_some();
    let mut out = serde_json::to_string_pretty(&root).map_err(|e| format!("JSON serialize failed: {e}"))?;
    out.push('\n');
    Ok((out, removed))
}

fn is_sweepspot_toml_header(trimmed: &str) -> bool {
    let no_comment = trimmed.split('#').next().unwrap_or("").trim();
    if !(no_comment.starts_with('[') && no_comment.ends_with(']')) {
        return false;
    }
    let inner = no_comment[1..no_comment.len() - 1].trim().replace(['"', '\''], "");
    inner == "mcp_servers.sweepspot" || inner.starts_with("mcp_servers.sweepspot.")
}

fn is_any_toml_header(trimmed: &str) -> bool {
    let no_comment = trimmed.split('#').next().unwrap_or("").trim();
    no_comment.starts_with('[') && no_comment.ends_with(']')
}

fn strip_toml_sweepspot_sections(existing: &str) -> (Vec<String>, bool) {
    let mut kept = Vec::new();
    let mut skipping = false;
    let mut found = false;

    for line in existing.lines() {
        let trimmed = line.trim();
        if is_any_toml_header(trimmed) {
            if is_sweepspot_toml_header(trimmed) {
                skipping = true;
                found = true;
                while kept.last().is_some_and(|l: &String| l.trim().is_empty()) {
                    kept.pop();
                }
                continue;
            }
            skipping = false;
            if !kept.is_empty() && !kept.last().is_some_and(|l: &String| l.trim().is_empty()) {
                kept.push(String::new());
            }
        }
        if !skipping {
            kept.push(line.to_string());
        }
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    (kept, found)
}

fn upsert_toml_mcp_section(existing: &str, prog: &str, args: &[String]) -> String {
    let (mut kept, _) = strip_toml_sweepspot_sections(existing);
    if !kept.is_empty() {
        kept.push(String::new());
    }
    let cmd_str = serde_json::to_string(prog).unwrap_or_else(|_| format!("\"{prog}\""));
    let args_str = serde_json::to_string(args).unwrap_or_else(|_| "[]".into());
    kept.push("[mcp_servers.sweepspot]".into());
    kept.push(format!("command = {cmd_str}"));
    kept.push(format!("args = {args_str}"));
    let mut out = kept.join("\n");
    out.push('\n');
    out
}

fn remove_toml_mcp_section(existing: &str) -> (String, bool) {
    let (kept, found) = strip_toml_sweepspot_sections(existing);
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    (out, found)
}

fn inspect_toml_mcp_section(existing: &str) -> Option<(String, Vec<String>)> {
    let mut in_section = false;
    let mut command: Option<String> = None;
    let mut args: Option<Vec<String>> = None;

    for line in existing.lines() {
        let trimmed = line.trim();
        if is_any_toml_header(trimmed) {
            let no_comment = trimmed.split('#').next().unwrap_or("").trim();
            let inner = no_comment[1..no_comment.len() - 1].trim().replace(['"', '\''], "");
            in_section = inner == "mcp_servers.sweepspot";
            continue;
        }
        if !in_section || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else { continue };
        let key = k.trim();
        let val = v.trim();
        if key == "command" {
            if let Ok(s) = serde_json::from_str::<String>(val) {
                command = Some(s);
            }
        } else if key == "args" {
            if let Ok(a) = serde_json::from_str::<Vec<String>>(val) {
                args = Some(a);
            }
        }
    }
    Some((command?, args.unwrap_or_default()))
}

fn read_optional(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Ok(String::new());
    }
    std::fs::read_to_string(path).map_err(|e| format!("Failed to read '{}': {e}", path.display()))
}

fn atomic_write_with_backup(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("Could not create folder '{}': {e}", parent.display()))?;
    }
    if path.is_file() {
        if let Ok(old) = std::fs::read(path) {
            if !old.is_empty() {
                let bak = sibling_with_suffix(path, BACKUP_SUFFIX);
                let _ = std::fs::write(&bak, old);
            }
        }
    }
    let tmp = sibling_with_suffix(path, &format!("sweepspot.tmp.{}", std::process::id()));
    let mut file =
        std::fs::File::create(&tmp).map_err(|e| format!("Could not create temp file '{}': {e}", tmp.display()))?;
    file.write_all(content.as_bytes()).and_then(|_| file.sync_all()).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not write temp file '{}': {e}", tmp.display())
    })?;
    drop(file);

    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not replace '{}': {e}", path.display())
    })
}

fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

pub fn client_config_path(kind: ClientKind) -> Option<PathBuf> {
    let home = home_dir()?;
    match kind {
        ClientKind::ClaudeDesktop => Some(os_app_config_dir(&home).join("Claude").join("claude_desktop_config.json")),
        ClientKind::ClaudeCode => Some(home.join(".claude.json")),
        ClientKind::Cursor => Some(home.join(".cursor").join("mcp.json")),
        ClientKind::Codex => {
            let dir = std::env::var_os("CODEX_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"));
            Some(dir.join("config.toml"))
        }
        ClientKind::VsCode => Some(os_app_config_dir(&home).join("Code").join("User").join("mcp.json")),
        ClientKind::Windsurf => Some(home.join(".codeium").join("windsurf").join("mcp_config.json")),
    }
}

pub fn is_client_detected(kind: ClientKind, config_path: &Path) -> bool {
    is_client_detected_with(kind, config_path, home_dir().as_deref(), binary_in_path)
}

fn is_client_detected_with(
    kind: ClientKind,
    config_path: &Path,
    home: Option<&Path>,
    has_binary: impl Fn(&[&str]) -> bool,
) -> bool {
    if config_path.is_file() {
        return true;
    }
    if kind == ClientKind::ClaudeCode {
        return home.is_some_and(|h| h.join(".claude").is_dir()) || has_binary(&["claude", "claude.exe"]);
    }
    let parent_is_home = home.is_some() && config_path.parent() == home;
    if !parent_is_home && config_path.parent().is_some_and(Path::is_dir) {
        return true;
    }
    match kind {
        ClientKind::ClaudeDesktop => cfg!(target_os = "macos") && Path::new("/Applications/Claude.app").exists(),
        ClientKind::ClaudeCode => unreachable!(),
        ClientKind::Cursor => {
            has_binary(&["cursor", "cursor.exe"])
                || (cfg!(target_os = "macos") && Path::new("/Applications/Cursor.app").exists())
        }
        ClientKind::Codex => has_binary(&["codex", "codex.exe"]),
        ClientKind::VsCode => {
            has_binary(&["code", "code.cmd", "code.exe"])
                || (cfg!(target_os = "macos") && Path::new("/Applications/Visual Studio Code.app").exists())
        }
        ClientKind::Windsurf => has_binary(&["windsurf", "windsurf.exe"]),
    }
}

fn os_app_config_dir(home: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"))
    }
    #[cfg(target_os = "macos")]
    {
        home.join("Library").join("Application Support")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
    }
}

fn binary_in_path(names: &[&str]) -> bool {
    if let Some(home) = home_dir() {
        for n in names {
            if home.join(".local").join("bin").join(n).is_file() {
                return true;
            }
        }
    }
    let Some(path_env) = std::env::var_os("PATH") else { return false };
    for dir in std::env::split_paths(&path_env) {
        for n in names {
            if dir.join(n).is_file() {
                return true;
            }
        }
    }
    false
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sweepspot-mcp-install-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_cmd() -> ServerCommand {
        ServerCommand {
            program: PathBuf::from(r"C:\Program Files\SweepSpot\sweepspot.exe"),
            prefix_args: vec!["--mcp".into()],
            is_standalone: false,
            in_temp_dir: false,
        }
    }

    #[test]
    fn json_install_preserves_other_servers_creates_backup_and_uninstalls_cleanly() {
        let dir = scratch("json");
        let cfg = dir.join("claude_desktop_config.json");
        std::fs::write(
            &cfg,
            r#"{
  "globalShortcut": "Ctrl+Space",
  "mcpServers": {
    "other": { "command": "/bin/other", "args": ["--flag"] }
  }
}"#,
        )
        .unwrap();

        let cmd = fake_cmd();
        let opts = InstallOptions { demo_only: false, hardware_profile_path: None };
        install_client_at(ClientKind::ClaudeDesktop, &cfg, &cmd, &opts).unwrap();

        let bak = sibling_with_suffix(&cfg, BACKUP_SUFFIX);
        assert!(bak.is_file());
        assert!(!std::fs::read_to_string(&bak).unwrap().contains("sweepspot"));

        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(parsed["globalShortcut"], "Ctrl+Space");
        assert_eq!(parsed["mcpServers"]["other"]["command"], "/bin/other");
        assert_eq!(parsed["mcpServers"]["sweepspot"]["command"], r"C:\Program Files\SweepSpot\sweepspot.exe");
        assert_eq!(parsed["mcpServers"]["sweepspot"]["args"], json!(["--mcp", "--stdio"]));

        let demo_opts = InstallOptions { demo_only: true, hardware_profile_path: None };
        let st = inspect_config_file(
            ClientKind::ClaudeDesktop,
            &cfg,
            true,
            &cmd.program_string(),
            &cmd.args_for(&demo_opts),
        );
        assert_eq!(st, ClientInstallState::InstalledNeedsUpdate);

        assert!(uninstall_client_at(ClientKind::ClaudeDesktop, &cfg).unwrap());
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(after["mcpServers"].get("sweepspot").is_none());
        assert_eq!(after["mcpServers"]["other"]["command"], "/bin/other");
        assert_eq!(after["globalShortcut"], "Ctrl+Space");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn vscode_and_claude_code_use_exact_client_schemas() {
        let dir = scratch("schemas");
        let vsc = dir.join("mcp.json");
        let cc = dir.join("claude.json");
        std::fs::write(&cc, r#"{"theme": "dark", "projects": {"/a": {}}}"#).unwrap();

        let cmd = fake_cmd();
        let opts = InstallOptions::default();

        install_client_at(ClientKind::VsCode, &vsc, &cmd, &opts).unwrap();
        let vsc_json: Value = serde_json::from_str(&std::fs::read_to_string(&vsc).unwrap()).unwrap();
        assert_eq!(vsc_json["servers"]["sweepspot"]["type"], "stdio");
        assert_eq!(vsc_json["servers"]["sweepspot"]["args"], json!(["--mcp", "--stdio"]));

        install_client_at(ClientKind::ClaudeCode, &cc, &cmd, &opts).unwrap();
        let cc_json: Value = serde_json::from_str(&std::fs::read_to_string(&cc).unwrap()).unwrap();
        assert_eq!(cc_json["theme"], "dark");
        assert!(cc_json["projects"].is_object());
        assert_eq!(cc_json["mcpServers"]["sweepspot"]["type"], "stdio");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_json_is_never_clobbered() {
        let dir = scratch("badjson");
        let cfg = dir.join("claude_desktop_config.json");
        let broken = "{ not valid json !!!";
        std::fs::write(&cfg, broken).unwrap();

        let err = install_client_at(ClientKind::ClaudeDesktop, &cfg, &fake_cmd(), &InstallOptions::default())
            .expect_err("must refuse to overwrite invalid JSON");
        assert!(err.contains("invalid JSON"));
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), broken);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_toml_install_update_and_uninstall_preserve_comments_and_other_tables() {
        let dir = scratch("codex");
        let cfg = dir.join("config.toml");
        std::fs::write(
            &cfg,
            "# User Codex settings\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"/usr/bin/other\"\nargs = [\"--serve\"]\n",
        )
        .unwrap();

        let cmd = fake_cmd();
        let opts = InstallOptions { demo_only: true, hardware_profile_path: Some(PathBuf::from(r"C:\Audio\rig.json")) };
        install_client_at(ClientKind::Codex, &cfg, &cmd, &opts).unwrap();

        let body = std::fs::read_to_string(&cfg).unwrap();
        assert!(body.contains("# User Codex settings"));
        assert!(body.contains("[mcp_servers.other]"));
        assert!(body.contains("[mcp_servers.sweepspot]"));
        assert!(body.contains("--demo-only"));
        assert!(body.contains("rig.json"));

        let opts2 = InstallOptions::default();
        install_client_at(ClientKind::Codex, &cfg, &cmd, &opts2).unwrap();
        let body2 = std::fs::read_to_string(&cfg).unwrap();
        assert_eq!(body2.matches("[mcp_servers.sweepspot]").count(), 1);
        assert!(!body2.contains("--demo-only"));

        assert!(uninstall_client_at(ClientKind::Codex, &cfg).unwrap());
        let body3 = std::fs::read_to_string(&cfg).unwrap();
        assert!(!body3.contains("sweepspot"));
        assert!(body3.contains("[mcp_servers.other]"));
        assert!(body3.contains("# User Codex settings"));

        let _ = std::fs::remove_dir_all(dir);
    }
}
