//! Cross-platform, atomic, backup-safe MCP client auto-installer and live stdio self-test.
//!
//! Resolves the best runnable SweepSpot MCP server command (preferring a standalone
//! `sweepspot-mcp` binary if installed, otherwise seamlessly falling back to the running
//! `sweepspot --mcp` built-in headless mode), detects installed AI clients across Linux,
//! macOS, and Windows, verifies the server with a real JSON-RPC handshake, and performs
//! atomic install/update/uninstall operations without touching other client settings.

mod config_io;
mod toml_ast;
mod toml_config;
mod toml_parse;
mod toml_scalar;

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub use config_io::{client_config_path, home_dir, install_client_at, is_client_detected, uninstall_client_at};

/// Executable and prefix arguments that launch the SweepSpot MCP stdio server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCommand {
    pub program: PathBuf,
    pub prefix_args: Vec<String>,
    pub is_standalone: bool,
    pub in_temp_dir: bool,
}

/// Optional flags baked into installed client configs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallOptions {
    pub demo_only: bool,
    pub hardware_profile_path: Option<PathBuf>,
}

impl ServerCommand {
    pub fn program_string(&self) -> String {
        self.program.to_string_lossy().into_owned()
    }

    pub fn args_for(&self, opts: &InstallOptions) -> Vec<String> {
        let mut args = self.prefix_args.clone();
        args.push("--stdio".into());
        if opts.demo_only {
            args.push("--demo-only".into());
        }
        if let Some(ref hw) = opts.hardware_profile_path {
            args.push("--hardware".into());
            args.push(hw.to_string_lossy().into_owned());
        }
        args
    }

    pub fn display_command(&self, opts: &InstallOptions) -> String {
        let prog = shell_quote(&self.program_string());
        let rest: Vec<String> = self.args_for(opts).iter().map(|a| shell_quote(a)).collect();
        format!("{prog} {}", rest.join(" "))
    }
}

/// Supported MCP desktop / CLI clients for one-click automatic installation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientKind {
    ClaudeDesktop,
    ClaudeCode,
    Cursor,
    Codex,
    VsCode,
    Windsurf,
}

impl ClientKind {
    pub const ALL: [Self; 6] =
        [Self::ClaudeDesktop, Self::ClaudeCode, Self::Cursor, Self::Codex, Self::VsCode, Self::Windsurf];

    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "claude_desktop",
            Self::ClaudeCode => "claude_code",
            Self::Cursor => "cursor",
            Self::Codex => "codex",
            Self::VsCode => "vscode",
            Self::Windsurf => "windsurf",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "Claude Desktop",
            Self::ClaudeCode => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Codex => "OpenAI Codex CLI",
            Self::VsCode => "VS Code (MCP)",
            Self::Windsurf => "Windsurf",
        }
    }

    pub fn restart_hint(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "Restart Claude Desktop to activate SweepSpot.",
            Self::ClaudeCode => "Start a new Claude Code session to activate SweepSpot.",
            Self::Cursor => "Reload Cursor (or Settings → MCP → Refresh) to activate SweepSpot.",
            Self::Codex => "Start a new Codex session to activate SweepSpot.",
            Self::VsCode => "Reload VS Code (or click Start in mcp.json) to activate SweepSpot.",
            Self::Windsurf => "Refresh MCP servers in Windsurf to activate SweepSpot.",
        }
    }

    pub(crate) fn json_root_key(self) -> &'static str {
        match self {
            Self::VsCode => "servers",
            _ => "mcpServers",
        }
    }

    pub(crate) fn include_stdio_type(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::VsCode)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientInstallState {
    InstalledUpToDate,
    InstalledNeedsUpdate,
    DetectedNotInstalled,
    NotDetected,
    ConfigError(String),
}

#[derive(Clone, Debug)]
pub struct ClientStatus {
    pub kind: ClientKind,
    pub config_path: PathBuf,
    pub state: ClientInstallState,
}

#[derive(Clone, Debug)]
pub struct VerifyResult {
    pub ok: bool,
    pub message: String,
}

/// Resolve the cleanest executable to run SweepSpot's MCP server.
///
/// Prefers a standalone `sweepspot-mcp` binary when present (next to `sweepspot`, in
/// `~/.local/bin`, `~/.cargo/bin`, or `PATH`), and falls back seamlessly to the running
/// `sweepspot` app binary itself (`sweepspot --mcp`), which embeds the full MCP engine.
pub fn resolve_server_command() -> ServerCommand {
    let exe_name = if cfg!(windows) { "sweepspot-mcp.exe" } else { "sweepspot-mcp" };
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            candidates.push(dir.join(exe_name));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("release").join(exe_name));
                candidates.push(parent.join("debug").join(exe_name));
            }
        }
    }
    if let Some(home) = home_dir() {
        candidates.push(home.join(".local").join("bin").join(exe_name));
        candidates.push(home.join(".cargo").join("bin").join(exe_name));
    }
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            candidates.push(dir.join(exe_name));
        }
    }

    for cand in candidates {
        if cand.is_file() {
            let clean = clean_path(&cand);
            let in_temp = is_in_temp_dir(&clean);
            return ServerCommand {
                program: clean,
                prefix_args: Vec::new(),
                is_standalone: true,
                in_temp_dir: in_temp,
            };
        }
    }

    let self_exe = std::env::current_exe().map(|p| clean_path(&p)).unwrap_or_else(|_| PathBuf::from("sweepspot"));
    let in_temp = is_in_temp_dir(&self_exe);
    ServerCommand { program: self_exe, prefix_args: vec!["--mcp".into()], is_standalone: false, in_temp_dir: in_temp }
}

/// Inspect all supported AI clients without modifying any files on disk.
pub fn inspect_all_clients(cmd: &ServerCommand, opts: &InstallOptions) -> Vec<ClientStatus> {
    let expected_prog = cmd.program_string();
    let expected_args = cmd.args_for(opts);
    ClientKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let path = client_config_path(kind)?;
            let detected = is_client_detected(kind, &path);
            let state = config_io::inspect_config_file(kind, &path, detected, &expected_prog, &expected_args);
            Some(ClientStatus { kind, config_path: path, state })
        })
        .collect()
}

/// Atomically install or update SweepSpot MCP in one client's config file (saving a `.sweepspot.bak` backup).
pub fn install_client(kind: ClientKind, cmd: &ServerCommand, opts: &InstallOptions) -> Result<String, String> {
    let path =
        client_config_path(kind).ok_or_else(|| format!("Could not determine config path for {}.", kind.name()))?;
    install_client_at(kind, &path, cmd, opts)?;
    Ok(format!("Installed into {}. {}", kind.name(), kind.restart_hint()))
}

/// Atomically remove only the `sweepspot` entry from one client's config file.
pub fn uninstall_client(kind: ClientKind) -> Result<String, String> {
    let path =
        client_config_path(kind).ok_or_else(|| format!("Could not determine config path for {}.", kind.name()))?;
    let removed = uninstall_client_at(kind, &path)?;
    if removed {
        Ok(format!("Removed SweepSpot from {}. {}", kind.name(), kind.restart_hint()))
    } else {
        Ok(format!("SweepSpot was not configured in {}.", kind.name()))
    }
}

/// Run a real JSON-RPC 2.0 stdio handshake against `cmd` (always adding `--demo-only` so live
/// audio hardware is never touched during health checks).
pub fn verify_server_live(cmd: &ServerCommand, opts: &InstallOptions) -> VerifyResult {
    let start = Instant::now();
    let mut test_opts = opts.clone();
    test_opts.demo_only = true;
    let args = cmd.args_for(&test_opts);

    let mut command = Command::new(&cmd.program);
    command.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return verify_err(format!("Failed to launch {}: {e}", cmd.program.display())),
    };

    if let Some(mut stdin) = child.stdin.take() {
        let payload = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"sweepspot-app","version":""#,
            env!("CARGO_PKG_VERSION"),
            r#""}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"resources/list","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"prompts/list","params":{}}"#,
            "\n",
        );
        if let Err(e) = stdin.write_all(payload.as_bytes()).and_then(|_| stdin.flush()) {
            let _ = child.kill();
            let _ = child.wait();
            return verify_err(format!("Failed writing MCP handshake: {e}"));
        }
    }

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = mpsc::channel::<(Vec<String>, String)>();
    std::thread::spawn(move || {
        let lines: Vec<String> =
            stdout.map(|out| BufReader::new(out).lines().map_while(Result::ok).take(16).collect()).unwrap_or_default();
        let err_txt = stderr.map(|e| std::io::read_to_string(e).unwrap_or_default()).unwrap_or_default();
        let _ = tx.send((lines, err_txt));
    });

    let (lines, err_txt) = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(pair) => {
            let _ = child.wait();
            pair
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return verify_err("MCP server timed out during handshake (5 s).".into());
        }
    };

    parse_verify_responses(start, &lines, &err_txt)
}

fn parse_verify_responses(start: Instant, lines: &[String], stderr: &str) -> VerifyResult {
    let mut version = String::new();
    let mut tool_count = 0usize;
    let mut resource_count = 0usize;
    let mut prompt_count = 0usize;
    let mut saw_init = false;

    for line in lines {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("id").and_then(Value::as_u64) {
            Some(1) => {
                if v["result"]["serverInfo"]["name"].as_str() == Some("sweepspot-mcp") {
                    saw_init = true;
                    version = v["result"]["serverInfo"]["version"].as_str().unwrap_or("unknown").to_string();
                }
            }
            Some(2) => tool_count = v["result"]["tools"].as_array().map_or(0, Vec::len),
            Some(3) => resource_count = v["result"]["resources"].as_array().map_or(0, Vec::len),
            Some(4) => prompt_count = v["result"]["prompts"].as_array().map_or(0, Vec::len),
            _ => {}
        }
    }

    let elapsed_ms = start.elapsed().as_millis() as u64;
    if saw_init && tool_count > 0 {
        VerifyResult {
            ok: true,
            message: format!(
                "Verified live · v{version} · {tool_count} tools · {resource_count} resources · {prompt_count} prompts ({elapsed_ms} ms)"
            ),
        }
    } else {
        let detail = stderr.trim();
        let msg = if detail.is_empty() {
            "Server did not return a valid MCP initialize + tools/list response.".into()
        } else {
            format!("Server failed self-test: {detail}")
        };
        verify_err(msg)
    }
}

fn verify_err(message: String) -> VerifyResult {
    VerifyResult { ok: false, message }
}

fn clean_path(path: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let s = abs.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    abs
}

fn is_in_temp_dir(path: &Path) -> bool {
    std::env::temp_dir().canonicalize().ok().zip(path.canonicalize().ok()).is_some_and(|(t, p)| p.starts_with(t))
}

pub fn shell_quote(s: &str) -> String {
    if s.contains(' ') {
        format!("\"{s}\"")
    } else {
        s.to_string()
    }
}
