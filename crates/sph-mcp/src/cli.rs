//! Shared CLI entry point for both standalone `sweepspot-mcp` and embedded `sweepspot --mcp`.

use crate::{Server, ServerConfig};
use std::io::{self, BufReader};
use std::path::PathBuf;
use std::process::ExitCode;

fn print_help(program: &str) {
    eprintln!(
        "{program} {} — Headless SweepSpot MCP Server\n\n\
         USAGE:\n\
           {program} [OPTIONS]\n\n\
         OPTIONS:\n\
           --stdio               Run JSON-RPC 2.0 MCP server over stdin/stdout (default)\n\
           --demo-only           Disallow physical audio hardware (built-in demo devices only)\n\
           --data-dir <DIR>      Default directory for sessions and exported DSP configs\n\
           --session <PATH>      Pre-load a SweepSpot .sphs measurement session on startup\n\
           --room <PATH>         Pre-load a .sphroom or planner.json room layout on startup\n\
           --cal <PATH>          Pre-load a microphone calibration .txt file\n\
           --hardware <PATH>     Pre-load a universal hardware profile .json file on startup\n\
           -V, --version         Print version and exit\n\
           -h, --help            Print this help message and exit",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_args<I, S>(program: &str, args: I) -> Result<Option<ServerConfig>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cfg = ServerConfig::default();
    let mut iter = args.into_iter();
    while let Some(raw) = iter.next() {
        match raw.as_ref() {
            "--stdio" => {}
            "--demo-only" => cfg.demo_only = true,
            "--data-dir" => {
                let v = iter.next().ok_or("--data-dir requires a path")?;
                cfg.data_dir = Some(PathBuf::from(v.as_ref()));
            }
            "--session" => {
                let v = iter.next().ok_or("--session requires a path")?;
                cfg.initial_session = Some(PathBuf::from(v.as_ref()));
            }
            "--room" => {
                let v = iter.next().ok_or("--room requires a path")?;
                cfg.initial_room = Some(PathBuf::from(v.as_ref()));
            }
            "--cal" => {
                let v = iter.next().ok_or("--cal requires a path")?;
                cfg.initial_cal = Some(PathBuf::from(v.as_ref()));
            }
            "--hardware" => {
                let v = iter.next().ok_or("--hardware requires a path")?;
                cfg.initial_hardware = Some(PathBuf::from(v.as_ref()));
            }
            "-V" | "--version" => {
                println!("sweepspot-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-h" | "--help" => {
                print_help(program);
                return Ok(None);
            }
            other => return Err(format!("unknown argument: {other} (try --help)")),
        }
    }
    Ok(Some(cfg))
}

/// Run the SweepSpot MCP stdio server from CLI arguments (excluding the program name / `--mcp` prefix).
pub fn run_cli<I, S>(program: &str, args: I) -> ExitCode
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let cfg = match parse_args(program, args) {
        Ok(Some(c)) => c,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sweepspot-mcp error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut server = match Server::new(cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("sweepspot-mcp startup failed: {e}");
            return ExitCode::FAILURE;
        }
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(e) = server.run_stdio(BufReader::new(stdin.lock()), stdout.lock()) {
        eprintln!("sweepspot-mcp stdio error: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
