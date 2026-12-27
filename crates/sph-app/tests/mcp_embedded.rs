//! End-to-end verification that the main `sweepspot` desktop binary runs headlessly as an MCP
//! server via `sweepspot --mcp --stdio --demo-only` without launching Slint or requiring a display.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn sweepspot_app_binary_runs_headless_mcp_stdio_handshake() {
    let exe = env!("CARGO_BIN_EXE_sweepspot");
    let mut child = Command::new(exe)
        .args(["--mcp", "--stdio", "--demo-only"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn sweepspot --mcp");

    {
        let mut stdin = child.stdin.take().unwrap();
        let reqs = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"embedded-test","version":"1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"hardware_profile_manage","arguments":{"action":"template"}}}"#,
            "\n",
        );
        stdin.write_all(reqs.as_bytes()).unwrap();
        stdin.flush().unwrap();
    }

    let reader = BufReader::new(child.stdout.take().unwrap());
    let lines: Vec<String> = reader.lines().map_while(Result::ok).collect();
    let status = child.wait().unwrap();
    assert!(status.success(), "sweepspot --mcp exited with {status}");
    assert_eq!(lines.len(), 3, "expected 3 JSON-RPC responses, got {lines:?}");

    let init: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "sweepspot-mcp");

    let tools: Value = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 28);

    let tpl: Value = serde_json::from_str(&lines[2]).unwrap();
    assert_eq!(tpl["result"]["isError"], false);
}
