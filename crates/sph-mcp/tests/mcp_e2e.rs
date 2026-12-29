//! Comprehensive headless end-to-end tests for `sweepspot-mcp` over real stdio JSON-RPC 2.0.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn(extra_args: &[&str]) -> Self {
        let exe = env!("CARGO_BIN_EXE_sweepspot-mcp");
        let mut child = Command::new(exe)
            .args(extra_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to spawn sweepspot-mcp binary");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout, next_id: 1 }
    }

    fn send_raw(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn read_response(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("failed to read stdout line");
        assert!(n > 0, "unexpected EOF from sweepspot-mcp");
        serde_json::from_str(&line).expect("invalid JSON from sweepspot-mcp")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        self.send_raw(&req.to_string());
        let resp = self.read_response();
        assert_eq!(resp["jsonrpc"], "2.0");
        assert_eq!(resp["id"], id);
        resp
    }

    fn notify(&mut self, method: &str, params: Value) {
        let msg = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        self.send_raw(&msg.to_string());
    }

    fn call_tool_ok(&mut self, name: &str, args: Value) -> Value {
        let resp = self.request("tools/call", json!({ "name": name, "arguments": args }));
        assert!(resp.get("error").is_none(), "JSON-RPC error calling {name}: {resp}");
        let result = &resp["result"];
        assert_eq!(result["isError"], false, "Tool {name} returned error: {result}");
        let text = result["content"][0]["text"].as_str().expect("missing content text");
        serde_json::from_str(text).expect("tool text was not valid JSON")
    }

    fn call_tool_err(&mut self, name: &str, args: Value) -> String {
        let resp = self.request("tools/call", json!({ "name": name, "arguments": args }));
        assert!(resp.get("error").is_none(), "expected MCP tool error, got JSON-RPC error: {resp}");
        let result = &resp["result"];
        assert_eq!(result["isError"], true, "expected tool {name} to fail, got: {result}");
        result["content"][0]["text"].as_str().unwrap_or("").to_string()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sweepspot-mcp-e2e-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn protocol_handshake_resources_prompts_and_safety_guardrails() {
    let mut cli = McpClient::spawn(&["--stdio", "--demo-only"]);

    // Handshake + notification produces no reply.
    let init = cli.request(
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "e2e-test", "version": "1.0" }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "sweepspot-mcp");
    cli.notify("notifications/initialized", json!({}));

    let ping = cli.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));

    // Verify all 35 tools have unique names and valid object schemas.
    let listed = cli.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 35, "expected 35 SweepSpot MCP tools");
    let mut names = std::collections::BTreeSet::new();
    for t in tools {
        let n = t["name"].as_str().unwrap();
        assert!(names.insert(n.to_string()), "duplicate tool name: {n}");
        assert_eq!(t["inputSchema"]["type"], "object", "invalid schema for {n}");
    }

    // Resources list & read.
    let res_list = cli.request("resources/list", json!({}));
    let resources = res_list["result"]["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 9);
    for res in resources {
        let uri = res["uri"].as_str().unwrap();
        let r = cli.request("resources/read", json!({ "uri": uri }));
        let content = &r["result"]["contents"][0];
        let txt = content["text"].as_str().unwrap();
        if content["mimeType"] == "image/svg+xml" {
            assert!(txt.contains("<svg"), "SVG resource {uri} must contain <svg");
        } else {
            let _: Value = serde_json::from_str(txt).expect("resource JSON must parse");
        }
    }

    // Prompts list & get.
    let pr_list = cli.request("prompts/list", json!({}));
    let prompts = pr_list["result"]["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 10, "expected 10 SweepSpot MCP prompts");
    for p in prompts {
        let name = p["name"].as_str().unwrap();
        let got = cli.request("prompts/get", json!({ "name": name, "arguments": {} }));
        assert!(got["result"]["messages"][0]["content"]["text"].as_str().unwrap().len() > 40);
    }

    // Protocol & safety errors.
    cli.send_raw("{not-valid-json");
    assert_eq!(cli.read_response()["error"]["code"], -32700);
    assert_eq!(cli.request("does/not/exist", json!({}))["error"]["code"], -32601);

    let err_loud = cli.call_tool_err("run_measurement", json!({ "level_dbfs": -3.0 }));
    assert!(err_loud.contains("safety cap"), "{err_loud}");
    let err_hard = cli.call_tool_err("run_measurement", json!({ "level_dbfs": 0.0, "force_loud": true }));
    assert!(err_hard.contains("ceiling"), "{err_hard}");
    let err_live =
        cli.call_tool_err("run_measurement", json!({ "output_id": "pulse:fake_hw", "input_id": "pulse:fake_mic" }));
    assert!(err_live.contains("--demo-only"), "{err_live}");
}

#[test]
fn full_measurement_analysis_eq_and_export_pipeline_on_demo_hardware() {
    let dir = temp_dir("measure-eq");
    let session_path = dir.join("demo.sphs");
    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Devices, calibration, ambient & active pink-noise mic checks, chain check.
    let devs = cli.call_tool_ok("list_audio_devices", json!({}));
    assert_eq!(devs["built_in_demo_ids"]["stereo_shared_sub_2_1"], "demo:simulated-2.1-shared");

    let cal = cli.call_tool_ok(
        "load_calibration",
        json!({
            "source_name": "7000001_90deg.txt",
            "text": "\"Sens Factor =-2.455dB, SERNO: 7000001\"\n10.0 -1.5\n100.0 0.0\n1000.0 0.2\n20000.0 -1.0\n"
        }),
    );
    assert_eq!(cal["serial"], "7000001");
    assert_eq!(cal["is_umik"], true);

    let amb = cli.call_tool_ok("check_mic_level", json!({ "input_id": "demo:simulated", "duration_ms": 200 }));
    assert_eq!(amb["mode"], "ambient_monitor");
    assert_eq!(amb["clipping"], false);

    let pink = cli.call_tool_ok(
        "check_mic_level",
        json!({ "input_id": "demo:simulated", "output_id": "demo:simulated", "duration_ms": 600, "level_dbfs": -18.0 }),
    );
    assert_eq!(pink["mode"], "pink_noise_check");

    let chain = cli.call_tool_ok(
        "run_signal_chain_check",
        json!({ "output_id": "demo:simulated", "input_id": "demo:simulated", "sweep_duration_s": 1.5, "probes_db": [-10.0] }),
    );
    assert_eq!(chain["ok"], true, "demo chain must be linear: {chain}");

    // 2. Measure 2.1 channels on DEMO_SURROUND_ID across 2 positions + repeat + extra mic point.
    cli.call_tool_ok("demo_room_control", json!({ "action": "reset", "seed": 42 }));
    cli.call_tool_ok("session_manage", json!({ "action": "new", "path": session_path }));

    let m1 = cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated-5.1",
            "input_id": "demo:simulated",
            "channels": [0, 1, 3],
            "roles": { "0": "left", "1": "right", "3": "sub" },
            "mode": "fast_tail",
            "position_name": "Corner A",
            "sweep_duration_s": 1.5,
            "level_dbfs": -18.0
        }),
    );
    assert_eq!(m1["position_name"], "Corner A");
    assert_eq!(m1["speakers"].as_array().unwrap().len(), 3);

    cli.call_tool_ok("demo_room_control", json!({ "action": "set_mic_offset", "dx_m": 0.45, "dy_m": 0.0 }));
    cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated-5.1",
            "input_id": "demo:simulated",
            "channels": [0, 1, 3],
            "roles": { "0": "left", "1": "right", "3": "sub" },
            "mode": "fast_tail",
            "position": "Corner A",
            "take_kind": "point",
            "point_index": 1,
            "sweep_duration_s": 1.5
        }),
    );
    cli.call_tool_ok("demo_room_control", json!({ "action": "set_mic_offset", "dx_m": 0.0, "dy_m": 0.0 }));
    cli.call_tool_ok("demo_room_control", json!({ "action": "move_speakers", "channels": [0, 1, 3] }));
    cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated-5.1",
            "input_id": "demo:simulated",
            "channels": [0, 1, 3],
            "roles": { "0": "left", "1": "right", "3": "sub" },
            "mode": "fast_tail",
            "position_name": "Corner B",
            "sweep_duration_s": 1.5
        }),
    );

    // 3. Position report, ranking, crossover advisor, sub alignment, bass breakdown, room fit.
    let rep = cli.call_tool_ok(
        "get_position_report",
        json!({ "position": "Corner A", "include_group_delay": true, "include_ringing_spectrum": true }),
    );
    assert!(rep["overall_score"].as_f64().unwrap() > 0.0);
    assert!(rep["system_bass"]["roughness_db"].as_f64().is_some());

    let cmp = cli.call_tool_ok("compare_positions", json!({}));
    assert_eq!(cmp["ranked"].as_array().unwrap().len(), 2);

    let xo = cli.call_tool_ok("recommend_crossover", json!({ "position": "Corner A", "candidates_hz": [60, 80, 100] }));
    let rec_hz = xo["recommended_hz"].as_f64().unwrap();
    assert!((50.0..=120.0).contains(&rec_hz), "unexpected crossover {rec_hz}");

    let al = cli.call_tool_ok(
        "align_subwoofers",
        json!({ "position": "Corner A", "crossover_hz": rec_hz, "save_to_position": true }),
    );
    assert_eq!(al["saved_to_position"], true);
    assert_eq!(al["subwoofers"].as_array().unwrap().len(), 1);

    let bb = cli.call_tool_ok("analyze_bass_breakdown", json!({ "source": "measured", "position": "Corner A" }));
    assert_eq!(bb["components"].as_array().unwrap().len(), 3);

    let fit = cli.call_tool_ok(
        "fit_room_from_measurement",
        json!({ "position": "Corner A", "apply_to_planner": true, "suggest_move_channel": 3, "crossover_hz": rec_hz }),
    );
    assert!(fit["fitted_rt60_s"].as_f64().unwrap() > 0.05);
    assert_eq!(fit["planner_calibration"]["applied"], true);

    // 4. Solve EQ in AutoPeq, MixedPhase, and MimoArt; modify/evaluate; export ALL formats!
    let peq = cli.call_tool_ok(
        "solve_eq",
        json!({ "source": "measured", "position": "Corner A", "mode": "auto_peq", "crossover_hz": rec_hz }),
    );
    assert!(
        peq["metrics"]["roughness_after_db"].as_f64().unwrap()
            <= peq["metrics"]["roughness_before_db"].as_f64().unwrap() + 0.5
    );

    let edited = cli.call_tool_ok(
        "modify_and_evaluate_eq",
        json!({
            "shared_filters": [{ "kind": "peaking", "freq_hz": 55.0, "gain_db": -3.0, "q": 4.0, "enabled": true }]
        }),
    );
    assert_eq!(edited["shared_filters"].as_array().unwrap().len(), 1);

    let mp = cli.call_tool_ok(
        "solve_eq",
        json!({ "source": "measured", "position": "Corner A", "mode": "mixed_phase", "fir_taps": 2048, "crossover_hz": rec_hz }),
    );
    assert!(mp["mimo_fir_summary"]["tap_len"].as_u64().unwrap() >= 2048);

    let art = cli.call_tool_ok(
        "solve_eq",
        json!({ "source": "measured", "position": "Corner A", "mode": "mimo_art", "fir_taps": 2048, "crossover_hz": rec_hz }),
    );
    assert_eq!(art["mimo_fir_summary"]["embeds_channel_dsp"], true);

    let export_dir = dir.join("exports");
    for fmt in ["pipewire", "camilladsp", "equalizer_apo", "minidsp", "rew", "fir_wav", "peq_summary"] {
        let ex = cli.call_tool_ok(
            "export_eq",
            json!({
                "format": fmt,
                "output_dir": export_dir,
                "stem": "test_rig",
                "pipewire_options": {
                    "node_name": "test_2_1",
                    "dual_mono_sub": true,
                    "crossover_hz": rec_hz
                }
            }),
        );
        let paths = ex["written_paths"].as_array().unwrap();
        assert!(!paths.is_empty(), "format {fmt} wrote no files");
        for p in paths {
            assert!(PathBuf::from(p.as_str().unwrap()).is_file(), "missing file {p} for {fmt}");
        }
    }

    // 5. Two-pass shared stereo 2.1 extraction on DEMO_STEREO_SUB_ID.
    cli.call_tool_ok("demo_room_control", json!({ "action": "set_shared_sub_muted", "muted": true }));
    cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated-2.1-shared",
            "input_id": "demo:simulated",
            "mode": "fast_tail",
            "position_name": "Shared21",
            "sweep_duration_s": 1.5
        }),
    );
    cli.call_tool_ok("demo_room_control", json!({ "action": "set_shared_sub_muted", "muted": false }));
    cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated-2.1-shared",
            "input_id": "demo:simulated",
            "mode": "fast_tail",
            "position": "Shared21",
            "take_kind": "repeat",
            "sweep_duration_s": 1.5
        }),
    );
    let ext = cli.call_tool_ok(
        "extract_shared_sub",
        json!({ "position": "Shared21", "mains_only_take_index": 0, "full_21_take_index": 1, "sub_channel": 2 }),
    );
    assert!(ext["sub_snr_db"].as_f64().unwrap() > 10.0);

    // 6. Session save & reopen round-trip.
    let saved = cli.call_tool_ok("session_manage", json!({ "action": "save", "path": session_path }));
    assert_eq!(saved["saved"], true);
    let reopened = cli.call_tool_ok("session_manage", json!({ "action": "open", "path": session_path }));
    assert_eq!(reopened["total_positions"], 3);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn full_3d_room_planner_simulation_optimization_and_eq_pipeline() {
    let dir = temp_dir("planner");
    let room_path = dir.join("sample_room.sphroom");

    // Generic 4.0 x 5.0 x 2.5 m listening room fixture with towers, sofa, and door.
    let fixture = json!({
        "format": "speaker-position-helper/room-layout",
        "version": 1,
        "layout": {
            "room": { "width": 4.0, "length": 5.0, "height": 2.5 },
            "seat": { "x": 2.0, "y": 3.4, "z": 0.9 },
            "seat_pinned": true,
            "speakers": [
                { "role": "Left", "pos": { "x": 1.0, "y": 1.1, "z": 0.9 }, "kind": "Tower", "woofer_z": 0.5 },
                { "role": "Right", "pos": { "x": 3.0, "y": 1.1, "z": 0.9 }, "kind": "Tower", "woofer_z": 0.5 }
            ],
            "area": 0,
            "crossover_hz": 80.0,
            "eq": "None",
            "rt60_s": 0.4,
            "objects": [
                { "kind": "Sofa", "x": 1.0, "y": 3.2, "w": 2.0, "d": 0.9, "h": 0.85 },
                { "kind": "Door", "x": 0.0, "y": 1.6, "w": 0.9, "d": 0.9, "h": 0.0 }
            ],
            "panels": []
        }
    });
    std::fs::write(&room_path, serde_json::to_string_pretty(&fixture).unwrap()).unwrap();

    let mut cli = McpClient::spawn(&["--demo-only", "--room", room_path.to_str().unwrap()]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // Add a subwoofer and two wall absorber panels.
    let sub = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "upsert_speaker", "role": "sub", "x": 0.45, "y": 0.45, "z": 0.25 }),
    );
    assert_eq!(sub["speaker_count"], 3);
    cli.call_tool_ok("room_layout_manage", json!({ "action": "upsert_object", "kind": "panel10" }));
    cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "update_room", "wall_construction": "concrete", "floor_covering": "hard" }),
    );

    // Analyze modal bass + 3D stochastic acoustics.
    let an = cli.call_tool_ok("analyze_room_layout", json!({ "include_3d_acoustics": true, "rays": 1000 }));
    assert!(an["scores"]["overall"].as_f64().unwrap() > 0.0);
    assert!(an["acoustics_3d"]["rt_mid_s"].as_f64().unwrap() > 0.05);
    let has_length_mode = an["modes"].as_array().unwrap().iter().any(|m| {
        let hz = m["hz"].as_f64().unwrap_or(0.0);
        (32.5..=36.0).contains(&hz)
    });
    assert!(has_length_mode, "4.0x5.0x2.5 room must predict ~34.3 Hz axial length mode");

    // Batch-evaluate candidate subwoofer positions.
    let eval = cli.call_tool_ok(
        "evaluate_candidate_positions",
        json!({
            "target": "speaker",
            "speaker_index": 2,
            "candidates": [
                { "label": "Front-Left Corner", "x": 0.4, "y": 0.4 },
                { "label": "Front-Right Corner", "x": 3.4, "y": 0.4 },
                { "label": "Right Mid-Wall", "x": 3.4, "y": 2.1 },
                { "label": "Back-Right Corner", "x": 3.4, "y": 3.9 }
            ],
            "apply_best": true
        }),
    );
    assert_eq!(eval["ranked_candidates"].as_array().unwrap().len(), 4);

    // Heatmap + planner bass breakdown + auto-place + planner EQ (MSO & AutoPeq).
    let hm = cli.call_tool_ok(
        "compute_room_heatmap",
        json!({ "kind": "speaker", "speaker_index": 2, "cells_per_m": 2.0, "top_spots": 3 }),
    );
    assert!(!hm["top_distinct_spots"].as_array().unwrap().is_empty());

    let bb = cli.call_tool_ok("analyze_bass_breakdown", json!({ "source": "planner" }));
    assert_eq!(bb["components"].as_array().unwrap().len(), 3);

    let ap = cli.call_tool_ok(
        "auto_place_layout",
        json!({ "move_speakers": false, "move_subs": true, "move_seat": false, "place_panels": true, "apply": true }),
    );
    assert_eq!(ap["applied"], true);

    let eq_p = cli.call_tool_ok("solve_eq", json!({ "source": "planner", "mode": "mso" }));
    assert!(eq_p["metrics"]["roughness_after_db"].as_f64().is_some());

    // Save back to .sphroom and verify.
    let out_room = dir.join("optimized.sphroom");
    let sv = cli.call_tool_ok("room_layout_manage", json!({ "action": "save", "path": out_room }));
    assert_eq!(sv["saved"], true);
    assert!(out_room.is_file());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn universal_hardware_profile_drives_defaults_planner_and_capability_warnings() {
    let dir = temp_dir("hardware");
    let hw_path = dir.join("my_rig.json");
    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Starter template is brand-neutral and valid.
    let tpl = cli.call_tool_ok("hardware_profile_manage", json!({ "action": "template" }));
    assert!(tpl["template"]["dsp_target"].is_string());

    // 2. Declare a custom hardware spec (3-band PEQ-only DSP, EqualizerAPO export, demo 5.1 routing).
    let set = cli.call_tool_ok(
        "hardware_profile_manage",
        json!({
            "action": "set",
            "apply_to_planner": true,
            "profile": {
                "name": "Living Room 2.1",
                "dsp_target": "equalizer_apo",
                "sample_rate_hz": 48000,
                "peq_band_limit": 3,
                "supports_fir": false,
                "supports_mimo": false,
                "default_crossover_hz": 85.0,
                "speakers": [
                    { "channel": 0, "role": "left", "kind": "tower", "cabinet_d_m": 0.34, "woofer_z_m": 0.45 },
                    { "channel": 1, "role": "right", "kind": "tower", "cabinet_d_m": 0.34, "woofer_z_m": 0.45 },
                    { "channel": 3, "role": "sub", "cabinet_d_m": 0.40 }
                ],
                "routing": {
                    "output_id": "demo:simulated-5.1",
                    "input_id": "demo:simulated",
                    "channels": [0, 1, 3],
                    "roles": { "0": "left", "1": "right", "3": "sub" }
                }
            }
        }),
    );
    assert_eq!(set["loaded"], true);
    assert!(set["planner_speakers_updated"].as_u64().unwrap() >= 2);

    // 3. run_measurement inherits output_id, input_id, channels, and roles automatically!
    let m = cli.call_tool_ok(
        "run_measurement",
        json!({ "mode": "fast_tail", "sweep_duration_s": 1.2, "position_name": "HW Default" }),
    );
    assert_eq!(m["capture"]["output_id"], "demo:simulated-5.1");
    assert_eq!(m["speakers"].as_array().unwrap().len(), 3);

    // 4. solve_eq enforces peq_band_limit=3 by default, and warns if FIR mode is requested on non-FIR hardware.
    let eq = cli.call_tool_ok("solve_eq", json!({ "source": "measured", "mode": "auto_peq" }));
    assert_eq!(eq["peq_point_limit"], 3);
    assert!(eq["metrics"]["active_filter_count"].as_u64().unwrap() <= 3);
    assert!(eq.get("hardware_warnings").is_none());

    let fir_warn =
        cli.call_tool_ok("solve_eq", json!({ "source": "measured", "mode": "mixed_phase", "fir_taps": 2048 }));
    assert!(!fir_warn["hardware_warnings"].as_array().unwrap().is_empty());

    // 5. export_eq inherits dsp_target='equalizer_apo' when format is omitted!
    let ex = cli.call_tool_ok("export_eq", json!({ "write_files": false }));
    assert_eq!(ex["format"], "equalizer_apo");

    // 6. Save & reload via --hardware CLI flag and read sweepspot://hardware resource.
    let saved = cli.call_tool_ok("hardware_profile_manage", json!({ "action": "save", "path": hw_path }));
    assert_eq!(saved["saved"], true);
    drop(cli);

    let mut cli2 = McpClient::spawn(&["--demo-only", "--hardware", hw_path.to_str().unwrap()]);
    let _ = cli2.request("initialize", json!({ "protocolVersion": "2025-03-26" }));
    let res = cli2.request("resources/read", json!({ "uri": "sweepspot://hardware" }));
    let hw_json: Value = serde_json::from_str(res["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(hw_json["loaded"], true);
    assert_eq!(hw_json["profile"]["name"], "Living Room 2.1");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn desktop_sync_incremental_speaker_walk_and_equalizer_apo_deploy_loop() {
    let dir = temp_dir("nl-workflows");
    let desktop_dir = dir.join("SweepSpot data");
    let eqapo_dir = dir.join("eqapo_config");
    std::fs::create_dir_all(&desktop_dir).unwrap();
    std::fs::create_dir_all(&eqapo_dir).unwrap();

    // Seed a mock SweepSpot desktop data folder with planner.json + settings.json + cal.txt.
    let cal_path = dir.join("mic_cal.txt");
    std::fs::write(&cal_path, "20.0 -0.5\n1000.0 0.0\n20000.0 -0.8\n").unwrap();
    std::fs::write(
        desktop_dir.join("planner.json"),
        serde_json::to_string_pretty(&json!({
            "map_mode": 2,
            "mirror_lock": false,
            "layout": {
                "room": { "width": 4.2, "length": 5.4, "height": 2.5 },
                "seat": { "x": 2.1, "y": 3.5, "z": 0.9 },
                "speakers": [
                    { "role": "Left", "pos": { "x": 0.9, "y": 0.6, "z": 0.9 }, "kind": "StandMount" },
                    { "role": "Right", "pos": { "x": 3.3, "y": 0.6, "z": 0.9 }, "kind": "StandMount" }
                ],
                "crossover_hz": 80.0
            }
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        desktop_dir.join("settings.json"),
        serde_json::to_string_pretty(&json!({
            "input_id": "demo:simulated",
            "output_id": "demo:simulated",
            "calibration_path": cal_path,
            "crossover_hz": 80
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(eqapo_dir.join("config.txt"), "Preamp: -1.0 dB\nInclude: existing_user.txt\n").unwrap();

    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. "I configured the room planner exactly how my room is set up, can we run the tests now?"
    let pulled = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "pull", "data_dir": desktop_dir }));
    assert_eq!(pulled["room"]["width_m"], 4.2);
    assert_eq!(pulled["room"]["length_m"], 5.4);
    assert!(pulled["calibration_loaded"].is_string());

    // 2. "Let's do a series of measurements on the left speaker only while moving incrementally..."
    let step1 = cli.call_tool_ok(
        "run_measurement",
        json!({
            "channels": [0],
            "mode": "fast_tail",
            "sweep_duration_s": 1.2,
            "position_name": "Left: 40cm front, 60cm side",
            "note": "Left main 40cm from front wall, 60cm from left wall",
            "planner_move": { "role": "left", "from_front_wall_m": 0.40, "from_left_wall_m": 0.60 }
        }),
    );
    assert_eq!(step1["speakers"].as_array().unwrap().len(), 1);
    assert_eq!(step1["planner_update"]["y_m"], 0.4);
    assert_eq!(step1["planner_update"]["x_m"], 0.6);

    cli.call_tool_ok("demo_room_control", json!({ "action": "move_speakers", "channels": [0] }));
    let step2 = cli.call_tool_ok(
        "run_measurement",
        json!({
            "channels": [0],
            "mode": "fast_tail",
            "sweep_duration_s": 1.2,
            "position_name": "Left: 55cm front, 75cm side",
            "note": "Left main 55cm from front wall, 75cm from left wall",
            "planner_move": { "role": "left", "from_front_wall_m": 0.55, "from_left_wall_m": 0.75 }
        }),
    );
    assert_eq!(step2["planner_update"]["y_m"], 0.55);

    let cmp = cli.call_tool_ok("compare_positions", json!({}));
    let ranked = cmp["ranked"].as_array().unwrap();
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0]["speakers"].as_array().unwrap().len(), 1);

    // Push updated layout back to desktop planner.json and confirm GUI view fields were preserved.
    // Demo measurements save to autosave-demo.sphs so a real autosave.sphs is never clobbered.
    cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({ "action": "push", "data_dir": desktop_dir, "include_planner": true, "include_session": true }),
    );
    let saved_planner: Value =
        serde_json::from_str(&std::fs::read_to_string(desktop_dir.join("planner.json")).unwrap()).unwrap();
    assert_eq!(saved_planner["map_mode"], 2);
    assert_eq!(saved_planner["mirror_lock"], false);
    assert!(desktop_dir.join("autosave-demo.sphs").is_file());
    assert!(!desktop_dir.join("autosave.sphs").is_file());

    // 3. "Load the EQ into EqualizerAPO and run the measurements again to confirm"
    cli.call_tool_ok("solve_eq", json!({ "source": "measured", "mode": "auto_peq" }));
    let dep = cli
        .call_tool_ok("dsp_deploy", json!({ "action": "apply", "target": "equalizer_apo", "config_dir": eqapo_dir }));
    assert_eq!(dep["applied"], true);
    assert_eq!(dep["ready_to_measure"], true);
    let cfg_txt = std::fs::read_to_string(eqapo_dir.join("config.txt")).unwrap();
    assert!(cfg_txt.contains("Preamp: -1.0 dB"));
    assert!(cfg_txt.contains("Include: existing_user.txt"));
    assert!(cfg_txt.contains("Include: sweepspot_eqapo.txt"));
    assert!(eqapo_dir.join("config.txt.sweepspot.bak").is_file());

    // Bypass toggle & clean remove.
    let byp = cli.call_tool_ok(
        "dsp_deploy",
        json!({ "action": "bypass", "target": "equalizer_apo", "config_dir": eqapo_dir, "bypass": true }),
    );
    assert_eq!(byp["bypassed"], true);
    assert!(std::fs::read_to_string(eqapo_dir.join("config.txt")).unwrap().contains("# Include: sweepspot_eqapo.txt"));

    let rem = cli
        .call_tool_ok("dsp_deploy", json!({ "action": "remove", "target": "equalizer_apo", "config_dir": eqapo_dir }));
    assert_eq!(rem["removed"], true);
    let final_cfg = std::fs::read_to_string(eqapo_dir.join("config.txt")).unwrap();
    assert!(!final_cfg.contains("sweepspot_eqapo.txt"));
    assert!(final_cfg.contains("Include: existing_user.txt"));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn mcp04_compare_positions_uses_original_take_index_after_shared_point_filter() {
    let dir = temp_dir("mcp04-shared-pts");
    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // Position 0 has point 1 first (excluded from shared_pts) and point 0 second (included).
    cli.call_tool_ok(
        "run_measurement",
        json!({ "position_name": "Pos A", "point_index": 1, "channels": [0], "mode": "fast_tail", "sweep_duration_s": 0.8 }),
    );
    cli.call_tool_ok(
        "run_measurement",
        json!({
            "position": 0,
            "take_kind": "point",
            "point_index": 0,
            "channels": [0, 1],
            "mode": "fast_tail",
            "sweep_duration_s": 0.8
        }),
    );
    cli.call_tool_ok(
        "run_measurement",
        json!({ "position_name": "Pos B", "point_index": 0, "channels": [0, 1], "mode": "fast_tail", "sweep_duration_s": 0.8 }),
    );

    let cmp = cli.call_tool_ok("compare_positions", json!({}));
    assert_eq!(cmp["common_points"], json!([0]));
    assert_eq!(cmp["ranked"].as_array().unwrap().len(), 2);
    assert!(cmp["estimated_take_sigma"].as_f64().is_some_and(f64::is_finite));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn e2e_full_room_config_snapshots_preview_and_csv() {
    let dir = temp_dir("full-parity");
    let dir_str = dir.to_str().unwrap();
    let mut cli = McpClient::spawn(&["--stdio", "--demo-only", "--data-dir", dir_str]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Read sweepspot://schemas/room and sweepspot://room/preview.svg.
    let schema_res = cli.request("resources/read", json!({ "uri": "sweepspot://schemas/room" }));
    let schema_txt = schema_res["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(schema_txt.contains("Footprint"));
    assert!(schema_txt.contains("Ceiling"));
    assert!(schema_txt.contains("PanelType"));
    assert!(schema_txt.contains("RoomObject"));
    let _: Value = serde_json::from_str(schema_txt).unwrap();

    let svg_res = cli.request("resources/read", json!({ "uri": "sweepspot://room/preview.svg" }));
    let svg_content = &svg_res["result"]["contents"][0];
    assert_eq!(svg_content["mimeType"], "image/svg+xml");
    assert!(svg_content["text"].as_str().unwrap().contains("<svg"));

    // 2. Configure polygon, l_shape, bay, notches, slanted ceiling, window, coupled opening,
    //    speaker stand/name, upsert_object overlay bugfix, panel types, and group edit.
    let poly_out = cli.call_tool_ok(
        "room_layout_manage",
        json!({
            "action": "update_room",
            "footprint": { "type": "polygon", "verts": [[0.5, 0.5], ["500cm", 0.5], [5.0, 6.0], [0.5, 6.0]] }
        }),
    );
    assert!((poly_out["summary"]["width_m"].as_f64().unwrap() - 4.5).abs() < 1e-3);
    assert!((poly_out["summary"]["length_m"].as_f64().unwrap() - 5.5).abs() < 1e-3);

    cli.call_tool_ok(
        "room_layout_manage",
        json!({
            "action": "update_room",
            "width": "5.0m",
            "length": "6.0m",
            "footprint": { "type": "l_shape", "corner": "back_right", "cut_width": "120cm", "cut_length": "150cm" },
            "ceiling": { "type": "slanted", "high_wall": "back", "high_height": "320cm" },
            "bay": { "wall": "front", "opening": "220cm", "front": "120cm", "depth": "55cm" },
            "notches": { "left": { "width": "140cm", "depth": "45cm" } },
            "seat_name": "Sweet Spot"
        }),
    );

    let win = cli.call_tool_ok(
        "room_layout_manage",
        json!({
            "action": "upsert_object",
            "kind": "window",
            "window": { "double": true, "drapes": "heavy", "drapes_closed": true, "sill": "75cm" }
        }),
    );
    assert_eq!(win["object"]["window"]["double"], true);
    assert_eq!(win["object"]["window"]["drapes"], "Heavy");

    let opening = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "upsert_object", "kind": "opening", "open": false, "coupled": "hallway" }),
    );
    let open_idx = opening["object_index"].as_u64().unwrap() as usize;
    assert_eq!(opening["object"]["open"], false);
    let opening_upd = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "upsert_object", "index": open_idx, "object": { "open": true } }),
    );
    assert_eq!(opening_upd["object"]["open"], true);

    let sp = cli.call_tool_ok(
        "room_layout_manage",
        json!({
            "action": "upsert_speaker",
            "role": "left",
            "name": "Front L",
            "stand_disabled": true,
            "stand_height_m": "35cm"
        }),
    );
    assert_eq!(sp["display_name"], "Front L");
    assert_eq!(sp["speaker"]["stand_disabled"], true);

    let pt = cli.call_tool_ok(
        "room_panel_types",
        json!({
            "action": "add",
            "name": "OC703 10cm",
            "octave_alpha": [0.35, 0.7, 0.95, 1.0, 1.0, 0.95]
        }),
    );
    let pt_id = pt["added_id"].as_u64().unwrap();
    let p0 = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "upsert_object", "kind": "panel10", "mount": "ceiling", "x": 1.0, "y": 1.0 }),
    )["object_index"]
        .as_u64()
        .unwrap();
    let p1 = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "upsert_object", "kind": "panel10", "mount": "ceiling", "x": 2.0, "y": 1.5 }),
    )["object_index"]
        .as_u64()
        .unwrap();
    cli.call_tool_ok("room_panel_types", json!({ "action": "assign", "id": pt_id, "object_indices": [p0, p1] }));
    let grp_mv =
        cli.call_tool_ok("room_group_edit", json!({ "action": "move", "indices": [p0, p1], "dx": "15cm", "dy": 0.0 }));
    assert_eq!(grp_mv["changed"], true);
    let grp_set = cli
        .call_tool_ok("room_group_edit", json!({ "action": "set_properties", "indices": [p0, p1], "air_gap": "5cm" }));
    assert_eq!(grp_set["changed"], true);

    // 3. Verify clamp_warnings on out-of-bounds edit and undo/redo round-trip.
    let before_clamp = cli.call_tool_ok("room_layout_manage", json!({ "action": "get" }));
    let before_x = before_clamp["layout"]["speakers"][0]["pos"]["x"].as_f64().unwrap();
    let clamped = cli.call_tool_ok("room_layout_manage", json!({ "action": "upsert_speaker", "index": 0, "x": 99.0 }));
    let warnings = clamped["clamp_warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("speaker[0] clamped")), "{warnings:?}");
    assert!(clamped["speaker"]["pos"]["x"].as_f64().unwrap() < 10.0);

    let undone = cli.call_tool_ok("room_layout_manage", json!({ "action": "undo" }));
    assert_eq!(undone["undone"], true);
    let undone_x = undone["layout"]["speakers"][0]["pos"]["x"].as_f64().unwrap();
    assert!((undone_x - before_x).abs() < 1e-6);

    let redone = cli.call_tool_ok("room_layout_manage", json!({ "action": "redo" }));
    assert_eq!(redone["redone"], true);
    assert!(redone["layout"]["speakers"][0]["pos"]["x"].as_f64().unwrap() > 1.0);

    // 4. render_room_plan returns SVG + geometry_summary.
    let plan = cli.call_tool_ok("render_room_plan", json!({ "theme": "dark" }));
    assert!(plan["svg"].as_str().unwrap().contains("<svg"));
    assert!(plan["geometry_summary"]["speaker_count"].as_u64().unwrap() >= 3);

    // 5. room_snapshots save -> edit -> compare -> load -> delete.
    let snap =
        cli.call_tool_ok("room_snapshots", json!({ "action": "save", "name": "Baseline L", "data_dir": dir_str }));
    let snap_id = snap["snapshot"]["id"].as_str().unwrap().to_string();
    cli.call_tool_ok("room_layout_manage", json!({ "action": "update_room", "width": "4.2m" }));
    let cmp = cli.call_tool_ok("room_snapshots", json!({ "action": "compare", "id": snap_id, "data_dir": dir_str }));
    assert_eq!(cmp["action"], "compare");
    let loaded = cli.call_tool_ok("room_snapshots", json!({ "action": "load", "id": snap_id, "data_dir": dir_str }));
    assert_eq!(loaded["active_id"], snap_id);
    let after_load = cli.call_tool_ok("room_layout_manage", json!({ "action": "get" }));
    assert!((after_load["summary"]["width_m"].as_f64().unwrap() - 5.0).abs() < 1e-3);
    let del = cli.call_tool_ok("room_snapshots", json!({ "action": "delete", "id": snap_id, "data_dir": dir_str }));
    assert_eq!(del["action"], "delete");

    // 6. export_session_csv for both planner and measured.
    let csv_planner = cli.call_tool_ok("export_session_csv", json!({ "source": "planner" }));
    assert!(csv_planner["row_count"].as_u64().unwrap() > 10);
    assert!(csv_planner["csv"].as_str().unwrap().contains("frequency_hz"));

    cli.call_tool_ok(
        "run_measurement",
        json!({ "position_name": "MLP", "channels": [0, 1], "mode": "fast_tail", "sweep_duration_s": 0.8 }),
    );
    let csv_measured = cli.call_tool_ok("export_session_csv", json!({ "source": "measured" }));
    assert!(csv_measured["row_count"].as_u64().unwrap() > 10);
    assert!(csv_measured["csv"].as_str().unwrap().contains("frequency_hz"));
    assert_eq!(csv_measured["position_name"], "MLP");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn e2e_batch2_polygon_grid_side_heatmap_setup_sheet_wav_and_batch_session() {
    let dir = temp_dir("batch2");
    let wav_dir = dir.join("wavs");
    let mut cli = McpClient::spawn(&["--stdio", "--demo-only", "--data-dir", dir.to_str().unwrap()]);
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Polygon outline editing (inspect -> cut_corner -> split_edge -> move_edge).
    let insp = cli.call_tool_ok("room_layout_manage", json!({ "action": "edit_polygon", "op": "inspect" }));
    assert_eq!(insp["is_polygon"], false);
    assert_eq!(insp["vertex_count"], 4);

    let cut = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "edit_polygon", "op": "cut_corner", "vertex_index": 0, "leg_m": 0.5 }),
    );
    assert_eq!(cut["op"], "cut_corner");
    assert_eq!(cut["vertex_count"], 5);

    let split = cli
        .call_tool_ok("room_layout_manage", json!({ "action": "edit_polygon", "op": "split_edge", "edge_index": 2 }));
    assert_eq!(split["op"], "split_edge");
    assert_eq!(split["vertex_count"], 6);

    let moved = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "edit_polygon", "op": "move_edge", "edge_index": 2, "delta_out": 0.2 }),
    );
    assert_eq!(moved["op"], "move_edge");
    assert_eq!(moved["vertex_count"], 6);

    // 2. Switch speaker preset preserving furniture.
    cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "upsert_object", "kind": "desk", "x": 1.6, "y": 1.2, "name": "Studio Desk" }),
    );
    let obj_before =
        cli.call_tool_ok("room_layout_manage", json!({ "action": "get" }))["summary"]["object_count"].as_u64().unwrap();
    let stereo =
        cli.call_tool_ok("room_layout_manage", json!({ "action": "switch_speaker_preset", "preset": "stereo" }));
    assert_eq!(stereo["speaker_count"], 2);
    let sub_back =
        cli.call_tool_ok("room_layout_manage", json!({ "action": "switch_speaker_preset", "preset": "stereo_sub" }));
    assert_eq!(sub_back["speaker_count"], 3);
    let obj_after =
        cli.call_tool_ok("room_layout_manage", json!({ "action": "get" }))["summary"]["object_count"].as_u64().unwrap();
    assert_eq!(obj_after, obj_before, "switch_speaker_preset must preserve furniture");

    // 3. Add 4 ceiling panels and arrange_grid without passing indices.
    for (x, y) in [(1.0, 1.0), (2.0, 1.0), (1.0, 2.0), (2.0, 2.0)] {
        cli.call_tool_ok(
            "room_layout_manage",
            json!({ "action": "upsert_object", "kind": "panel10", "mount": "ceiling", "x": x, "y": y }),
        );
    }
    let grid = cli.call_tool_ok(
        "room_group_edit",
        json!({ "action": "arrange_grid", "all_ceiling_panels": true, "rows": 2, "spacing": "15cm" }),
    );
    assert_eq!(grid["changed"], true);
    assert_eq!(grid["rows"], 2);
    assert_eq!(grid["columns"], 2);
    assert_eq!(grid["indices"].as_array().unwrap().len(), 4);

    // 4. Vertical side heatmaps along X and Y axes.
    let hm_x = cli
        .call_tool_ok("compute_room_heatmap", json!({ "view": "side", "axis": "x", "kind": "seat", "cells_per_m": 2 }));
    assert_eq!(hm_x["view"], "side");
    assert_eq!(hm_x["axis"], "x");
    assert_eq!(hm_x["horizontal_axis"], "y");
    assert!(hm_x["nx"].as_u64().unwrap() > 0 && hm_x["ny"].as_u64().unwrap() > 0);

    let hm_y = cli
        .call_tool_ok("compute_room_heatmap", json!({ "view": "side", "axis": "y", "kind": "seat", "cells_per_m": 2 }));
    assert_eq!(hm_y["view"], "side");
    assert_eq!(hm_y["axis"], "y");
    assert_eq!(hm_y["horizontal_axis"], "x");
    assert!(hm_y["nx"].as_u64().unwrap() > 0 && hm_y["ny"].as_u64().unwrap() > 0);

    // 5. Generate metric and imperial setup sheets.
    let sheet_m = cli.call_tool_ok("generate_setup_sheet", json!({ "units": "metric", "include_markdown": true }));
    assert_eq!(sheet_m["units"], "metric");
    assert!(sheet_m["markdown"].as_str().unwrap().contains('#'));

    let sheet_imp = cli.call_tool_ok("generate_setup_sheet", json!({ "units": "imperial", "include_markdown": true }));
    assert_eq!(sheet_imp["units"], "imperial");
    assert!(!sheet_imp["markdown"].as_str().unwrap().is_empty());

    // 6. Three demo measurements -> WAV export -> batch_set_hidden -> batch_delete_positions.
    for name in ["P1", "P2", "P3"] {
        cli.call_tool_ok(
            "run_measurement",
            json!({
                "position_name": name,
                "channels": [0, 1],
                "mode": "fast_tail",
                "sweep_duration_s": 0.6
            }),
        );
    }
    let wav_out =
        cli.call_tool_ok("export_session_wav", json!({ "normalize": true, "output_dir": wav_dir.to_str().unwrap() }));
    let wav_files = wav_out["files"].as_array().unwrap();
    assert_eq!(wav_files.len(), 2);
    for f in wav_files {
        let p = PathBuf::from(f["path"].as_str().unwrap());
        let bytes = std::fs::read(&p).expect("exported wav file must exist");
        assert!(bytes.len() > 44, "wav too short: {}", p.display());
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
    }

    let hidden = cli.call_tool_ok(
        "session_manage",
        json!({ "action": "batch_set_hidden", "positions": [0, "P2"], "hidden": true }),
    );
    assert_eq!(hidden["hidden"], true);
    assert_eq!(hidden["count"], 2);

    let deleted =
        cli.call_tool_ok("session_manage", json!({ "action": "batch_delete_positions", "positions": [0, "P2"] }));
    assert_eq!(deleted["remaining_positions"], 1);

    let _ = std::fs::remove_dir_all(dir);
}

fn decode_base64_test(input: &str) -> Vec<u8> {
    fn val(b: u8) -> u8 {
        match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("invalid base64 char: {b}"),
        }
    }
    let bytes = input.as_bytes();
    assert!(bytes.len().is_multiple_of(4), "base64 length must be multiple of 4");
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let b0 = val(chunk[0]);
        let b1 = val(chunk[1]);
        out.push((b0 << 2) | (b1 >> 4));
        if chunk[2] != b'=' {
            let b2 = val(chunk[2]);
            out.push((b1 << 4) | (b2 >> 2));
            if chunk[3] != b'=' {
                let b3 = val(chunk[3]);
                out.push((b2 << 6) | b3);
            }
        }
    }
    out
}

fn assert_png_image_block(resp: &Value, tool_name: &str) -> Value {
    assert!(resp.get("error").is_none(), "JSON-RPC error calling {tool_name}: {resp}");
    let result = &resp["result"];
    assert_eq!(result["isError"], false, "Tool {tool_name} failed: {result}");
    let content = result["content"].as_array().expect("content must be array");
    assert_eq!(content.len(), 2, "{tool_name}: expected [text, image] blocks, got {}", content.len());
    let text = content[0]["text"].as_str().expect("content[0] must be text");
    assert!(!text.contains("_mcp_images"), "{tool_name}: _mcp_images leaked into content[0].text");
    assert_eq!(content[1]["type"], "image", "{tool_name}: content[1] must be image block");
    assert_eq!(content[1]["mimeType"], "image/png", "{tool_name}: unexpected mimeType");
    let b64 = content[1]["data"].as_str().expect("image block missing data string");
    let png = decode_base64_test(b64);
    assert!(png.len() > 24, "{tool_name}: PNG too short ({})", png.len());
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A], "{tool_name}: invalid PNG magic");
    serde_json::from_str(text).expect("content[0].text must be valid JSON")
}

#[test]
fn e2e_batch3_png_blocks_progress_sim_compare_and_measure_diag() {
    let mut cli = McpClient::spawn(&["--demo-only"]);
    let init = cli.request(
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "e2e-batch3", "version": "1.0" }
        }),
    );
    assert!(init["result"]["instructions"].as_str().unwrap().contains("include_png"));
    cli.notify("notifications/initialized", json!({}));

    // 1. render_room_plan(format="png") omits svg by default and returns [text, image] PNG.
    let rp_resp = cli.request(
        "tools/call",
        json!({ "name": "render_room_plan", "arguments": { "format": "png", "sync_desktop": false } }),
    );
    let rp = assert_png_image_block(&rp_resp, "render_room_plan(png)");
    assert!(rp.get("svg").is_none(), "format='png' must omit svg unless include_svg=true");
    assert!(rp["png_bytes"].as_u64().unwrap() > 100);

    let rp_both = cli.request(
        "tools/call",
        json!({ "name": "render_room_plan", "arguments": { "format": "png", "include_svg": true, "sync_desktop": false } }),
    );
    let rp_both_json = assert_png_image_block(&rp_both, "render_room_plan(png+svg)");
    assert!(rp_both_json["svg"].as_str().unwrap().contains("<svg"));

    // 2. compute_room_heatmap top and side views with include_png=true.
    let hm_top = cli.request(
        "tools/call",
        json!({ "name": "compute_room_heatmap", "arguments": { "view": "top", "kind": "seat", "cells_per_m": 2, "include_png": true } }),
    );
    assert_png_image_block(&hm_top, "compute_room_heatmap(top)");

    let hm_side = cli.request(
        "tools/call",
        json!({ "name": "compute_room_heatmap", "arguments": { "view": "side", "axis": "x", "kind": "seat", "cells_per_m": 2, "include_png": true } }),
    );
    assert_png_image_block(&hm_side, "compute_room_heatmap(side)");

    // 3. Demo run_measurement(preflight_check=true) with _meta.progressToken emits notifications/progress.
    let req_id = cli.next_id;
    cli.next_id += 1;
    let meas_req = json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/call",
        "params": {
            "name": "run_measurement",
            "arguments": {
                "position_name": "Batch3Pos",
                "channels": [0, 1],
                "mode": "fast_tail",
                "sweep_duration_s": 0.6,
                "preflight_check": true,
                "live_reload": false
            },
            "_meta": { "progressToken": "sweep-1" }
        }
    });
    cli.send_raw(&meas_req.to_string());
    let mut progress_msgs = Vec::new();
    let meas_resp = loop {
        let msg = cli.read_response();
        if msg.get("method").and_then(Value::as_str) == Some("notifications/progress") {
            assert_eq!(msg["params"]["progressToken"], "sweep-1");
            progress_msgs.push(msg);
        } else {
            break msg;
        }
    };
    assert_eq!(meas_resp["id"], req_id);
    assert!(!progress_msgs.is_empty(), "expected notifications/progress frames during run_measurement");
    let meas_json: Value = serde_json::from_str(meas_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(meas_json["preflight"]["checked"], true);

    // 4. get_position_report(include_png=true) and solve_eq(include_png=true).
    let report_resp = cli.request(
        "tools/call",
        json!({ "name": "get_position_report", "arguments": { "position": "Batch3Pos", "include_png": true } }),
    );
    assert_png_image_block(&report_resp, "get_position_report");

    let eq_resp = cli.request(
        "tools/call",
        json!({ "name": "solve_eq", "arguments": { "source": "measured", "position": "Batch3Pos", "include_png": true } }),
    );
    assert_png_image_block(&eq_resp, "solve_eq");

    // 5. fit_room_from_measurement returns sim_vs_measured comparison metrics.
    let fit = cli.call_tool_ok(
        "fit_room_from_measurement",
        json!({ "position": "Batch3Pos", "include_sim_vs_measured": true, "sync_desktop": false }),
    );
    let svm = &fit["sim_vs_measured"];
    assert!(svm.is_object(), "expected sim_vs_measured object: {fit}");
    assert!(svm.get("correlation_r").is_some(), "missing correlation_r: {svm}");
    assert!(svm.get("rms_error_db").is_some(), "missing rms_error_db: {svm}");
    assert!(svm["band_rms_db"].is_object(), "missing band_rms_db: {svm}");
    assert!(svm["config_mismatches"].is_array(), "missing config_mismatches: {svm}");
}
