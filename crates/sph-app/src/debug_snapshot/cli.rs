//! Headless CLI mode for generating a SweepSpot debug snapshot directly from disk files
//! (`settings.json`, `planner.json` / `.sphroom`, and `.sphs` session) without opening a GUI window.
//!
//! Usage:
//! `sweepspot --debug-snapshot [options]`

use super::build_offline_snapshot;
use super::write_json;
use super::OfflineSnapshotConfig;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliArgs {
    pub out_path: Option<PathBuf>,
    pub stdout: bool,
    pub data_dir: Option<PathBuf>,
    pub settings_path: Option<PathBuf>,
    pub planner_path: Option<PathBuf>,
    pub session_path: Option<PathBuf>,
    pub position: Option<String>,
    pub run_acoustics: bool,
    pub run_eq: bool,
    pub include_raw_irs: bool,
    pub anonymize: bool,
    pub pretty: bool,
    pub show_help: bool,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            out_path: None,
            stdout: false,
            data_dir: None,
            settings_path: None,
            planner_path: None,
            session_path: None,
            position: None,
            run_acoustics: true,
            run_eq: false,
            include_raw_irs: false,
            anonymize: true,
            pretty: true,
            show_help: false,
        }
    }
}

pub fn help_text() -> &'static str {
    "SweepSpot Debug Snapshot CLI\n\
\n\
Usage:\n\
  sweepspot --debug-snapshot [OPTIONS]\n\
\n\
Snapshots are anonymized by default (paths, device IDs/names, calibration serials,\n\
user notes/names, and timestamps are stripped) so they are safe to share online.\n\
\n\
Options:\n\
  -o, --out <PATH>         Output JSON path (use '-' for stdout; default: sweepspot-debug-snapshot.json)\n\
      --data-dir <DIR>     Override SweepSpot data directory (settings.json, planner.json, autosave.sphs)\n\
      --settings <PATH>    Explicit path to settings.json\n\
      --planner <PATH>     Explicit path to planner.json or .sphroom layout file\n\
      --session <PATH>     Explicit path to a .sphs session file\n\
      --position <ID|NAME> Measured position 0-based index or name to focus for Bass/EQ/comparison\n\
      --no-acoustics       Skip 3D room acoustics ray simulation (faster)\n\
      --run-eq             Run default Auto PEQ optimization and include full EqResult\n\
      --include-irs        Embed full raw session impulse responses in raw_session\n\
      --no-anonymize       Keep raw local paths, device IDs/names, notes, and timestamps (local use only)\n\
      --compact            Write compact (non-pretty) JSON\n\
  -h, --help               Show this help text\n"
}

/// Parse command-line arguments (excluding argv[0]). Returns `Ok(None)` if `--debug-snapshot` /
/// `--export-debug` was not requested, `Ok(Some(args))` if requested, or `Err(msg)` on bad flags.
pub fn parse_args<I, S>(iter: I) -> Result<Option<CliArgs>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let raw: Vec<String> = iter.into_iter().map(|s| s.as_ref().to_string()).collect();
    if !raw.iter().any(|a| a == "--debug-snapshot" || a == "--export-debug") {
        return Ok(None);
    }
    let mut cfg = CliArgs::default();
    let mut i = 0usize;
    while i < raw.len() {
        let a = raw[i].as_str();
        let next_val = |flag: &str, idx: &mut usize| -> Result<String, String> {
            *idx += 1;
            let v = raw.get(*idx).cloned().ok_or_else(|| format!("missing value after {flag}"))?;
            if v.is_empty() || (v != "-" && v.starts_with('-')) {
                return Err(format!("missing value after {flag}"));
            }
            Ok(v)
        };
        match a {
            "--debug-snapshot" | "--export-debug" => {}
            "-h" | "--help" => cfg.show_help = true,
            "--no-acoustics" => cfg.run_acoustics = false,
            "--run-acoustics" => cfg.run_acoustics = true,
            "--run-eq" => cfg.run_eq = true,
            "--include-irs" => cfg.include_raw_irs = true,
            "--no-anonymize" => cfg.anonymize = false,
            "--anonymize" => cfg.anonymize = true,
            "--compact" => cfg.pretty = false,
            "-o" | "--out" => {
                let v = next_val(a, &mut i)?;
                if v == "-" {
                    cfg.stdout = true;
                    cfg.out_path = None;
                } else {
                    cfg.stdout = false;
                    cfg.out_path = Some(PathBuf::from(v));
                }
            }
            "--data-dir" => cfg.data_dir = Some(PathBuf::from(next_val(a, &mut i)?)),
            "--settings" => cfg.settings_path = Some(PathBuf::from(next_val(a, &mut i)?)),
            "--planner" => cfg.planner_path = Some(PathBuf::from(next_val(a, &mut i)?)),
            "--session" => cfg.session_path = Some(PathBuf::from(next_val(a, &mut i)?)),
            "--position" => cfg.position = Some(next_val(a, &mut i)?),
            _ if a.starts_with("--out=") => {
                let v = &a["--out=".len()..];
                if v.is_empty() {
                    return Err("missing value after --out=".into());
                }
                if v == "-" {
                    cfg.stdout = true;
                    cfg.out_path = None;
                } else {
                    cfg.stdout = false;
                    cfg.out_path = Some(PathBuf::from(v));
                }
            }
            _ if a.starts_with("--data-dir=") => cfg.data_dir = Some(PathBuf::from(&a["--data-dir=".len()..])),
            _ if a.starts_with("--settings=") => cfg.settings_path = Some(PathBuf::from(&a["--settings=".len()..])),
            _ if a.starts_with("--planner=") => cfg.planner_path = Some(PathBuf::from(&a["--planner=".len()..])),
            _ if a.starts_with("--session=") => cfg.session_path = Some(PathBuf::from(&a["--session=".len()..])),
            _ if a.starts_with("--position=") => cfg.position = Some(a["--position=".len()..].to_string()),
            other => return Err(format!("unknown option '{other}' (use --debug-snapshot --help)")),
        }
        i += 1;
    }
    Ok(Some(cfg))
}

/// Entry point checked at the start of `main()`. Returns `Some(exit_code)` when CLI mode ran.
pub fn maybe_run_cli() -> Option<i32> {
    let args_lossy: Vec<String> = std::env::args_os().skip(1).map(|s| s.to_string_lossy().into_owned()).collect();
    let parsed = match parse_args(&args_lossy) {
        Ok(Some(args)) => args,
        Ok(None) => return None,
        Err(e) => {
            eprintln!("error: {e}");
            return Some(2);
        }
    };
    if parsed.show_help {
        print!("{}", help_text());
        return Some(0);
    }
    match run_cli(&parsed) {
        Ok(()) => Some(0),
        Err(e) => {
            eprintln!("error: {e}");
            Some(1)
        }
    }
}

pub fn run_cli(args: &CliArgs) -> Result<(), String> {
    let offline = OfflineSnapshotConfig {
        data_dir: args.data_dir.clone(),
        settings_path: args.settings_path.clone(),
        planner_path: args.planner_path.clone(),
        session_path: args.session_path.clone(),
        position_selector: args.position.clone(),
        run_acoustics: args.run_acoustics,
        run_eq: args.run_eq,
        include_raw_irs: args.include_raw_irs,
        anonymize: args.anonymize,
    };
    let snapshot = build_offline_snapshot(&offline)?;
    if args.stdout {
        let json = if args.pretty {
            serde_json::to_string_pretty(&snapshot).map_err(|e| format!("failed to serialize snapshot: {e}"))?
        } else {
            serde_json::to_string(&snapshot).map_err(|e| format!("failed to serialize snapshot: {e}"))?
        };
        println!("{json}");
    } else {
        let out_path = args.out_path.clone().unwrap_or_else(|| PathBuf::from("sweepspot-debug-snapshot.json"));
        let bytes = write_json(&out_path, &snapshot, args.pretty)?;
        eprintln!(
            "Wrote SweepSpot debug snapshot ({:.1} KB, {} measured position(s)) to {}",
            bytes as f64 / 1024.0,
            snapshot.measure.position_count,
            out_path.display()
        );
    }
    Ok(())
}
