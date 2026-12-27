//! `sweepspot-mcp` standalone binary entry point (JSON-RPC 2.0 over stdio).

use std::process::ExitCode;

fn main() -> ExitCode {
    sph_mcp::run_cli("sweepspot-mcp", std::env::args().skip(1))
}
