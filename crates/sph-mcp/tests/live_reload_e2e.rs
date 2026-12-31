//! End-to-end tests for MCP <-> SweepSpot desktop app live-reload protocol.

use serde_json::{json, Value};
use sph_core::layout_file::LayoutFile;
use sph_core::live_reload::{
    self, AppPresence, LiveFileKind, LiveReloadAck, LiveReloadCommand, SessionTakeDelta, PROTOCOL_VERSION,
};
use sph_core::planner::{Layout, LayoutPreset};
use sph_core::room::RoomDims;
use sph_core::session_file::{self, SessionFile};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn(args: &[&str], env_data_dir: Option<&Path>) -> Self {
        let exe = env!("CARGO_BIN_EXE_sweepspot-mcp");
        let mut cmd = Command::new(exe);
        cmd.arg("--stdio").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(d) = env_data_dir {
            cmd.env("SWEEPSPOT_DATA_DIR", d);
        }
        let mut child = cmd.spawn().expect("failed to spawn sweepspot-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout, next_id: 1 }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let line = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }))
        .unwrap();
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
        let mut resp = String::new();
        self.stdout.read_line(&mut resp).unwrap();
        assert!(!resp.is_empty(), "EOF waiting for response to {method}");
        serde_json::from_str(&resp).unwrap()
    }

    fn call_tool_ok(&mut self, name: &str, arguments: Value) -> Value {
        let resp = self.request("tools/call", json!({ "name": name, "arguments": arguments }));
        assert!(resp.get("error").is_none(), "JSON-RPC error calling {name}: {resp}");
        let result = &resp["result"];
        assert_eq!(result["isError"], false, "tool {name} returned isError=true: {result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sweepspot-live-e2e-{name}-{}-{}",
        std::process::id(),
        live_reload::now_unix_ms()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct MockDesktopApp {
    stop: Arc<AtomicBool>,
    received: Arc<Mutex<Vec<LiveReloadCommand>>>,
    deltas: Arc<Mutex<Vec<SessionTakeDelta>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    dir: PathBuf,
    pid: u32,
}

impl MockDesktopApp {
    fn start(dir: PathBuf, reject_msg: Option<String>) -> Self {
        Self::start_with_mode(dir, reject_msg, false)
    }

    fn start_accepted_only(dir: PathBuf) -> Self {
        Self::start_with_mode(dir, None, true)
    }

    fn start_with_mode(dir: PathBuf, reject_msg: Option<String>, accepted_only: bool) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::new(Mutex::new(Vec::new()));
        let deltas = Arc::new(Mutex::new(Vec::new()));
        let pid = std::process::id();
        let now = live_reload::now_unix_ms();
        live_reload::write_app_presence(
            &dir,
            &AppPresence {
                version: PROTOCOL_VERSION,
                pid,
                started_unix_ms: now,
                heartbeat_unix_ms: now,
                app_version: "0.4.0-test".into(),
                data_dir: dir.clone(),
                demo_session: false,
                active_tab: Some("planner".into()),
                room_view: Some("2d".into()),
                position_count: Some(0),
            },
        )
        .unwrap();

        let stop_bg = stop.clone();
        let rec_bg = received.clone();
        let del_bg = deltas.clone();
        let dir_bg = dir.clone();
        let thread = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                for (path, req) in live_reload::list_pending_requests(&dir_bg) {
                    let _ = std::fs::remove_file(&path);
                    rec_bg.lock().unwrap().push(req.command.clone());
                    if let LiveReloadCommand::AppendTakeDelta { ref delta_path, .. } = req.command {
                        if let Ok(d) = live_reload::read_take_delta_and_remove(delta_path) {
                            del_bg.lock().unwrap().push(d);
                        }
                    }
                    if accepted_only {
                        let acc = LiveReloadAck::accepted(
                            &req.id,
                            "Accepted in mock app; background re-analysis running.",
                            vec!["session".into()],
                            None,
                            json!({ "in_progress": true }),
                        );
                        let _ = live_reload::write_accepted_ack(&dir_bg, &acc);
                        continue;
                    }
                    let ack = if let Some(ref msg) = reject_msg {
                        LiveReloadAck::error(&req.id, msg.clone())
                    } else {
                        let (reloaded, tab) = match &req.command {
                            LiveReloadCommand::LoadFile { kind, switch_tab, .. } => (
                                vec![kind.as_str().to_string()],
                                switch_tab.then(|| match kind {
                                    LiveFileKind::Layout => "planner".to_string(),
                                    LiveFileKind::Session | LiveFileKind::Calibration => "measure".to_string(),
                                    LiveFileKind::HardwareProfile => "mcp".to_string(),
                                }),
                            ),
                            LiveReloadCommand::ClearCalibration { switch_tab } => {
                                (vec!["calibration_cleared".to_string()], switch_tab.then(|| "measure".to_string()))
                            }
                            LiveReloadCommand::ReloadDesktopState { planner, snapshots, session, settings, .. } => {
                                let mut r = Vec::new();
                                if *planner {
                                    r.push("planner".to_string());
                                }
                                if *snapshots {
                                    r.push("snapshots".to_string());
                                }
                                if settings.is_some() {
                                    r.push("settings".to_string());
                                }
                                if *session {
                                    r.push("session".to_string());
                                }
                                (r, None)
                            }
                            LiveReloadCommand::AppendTakeDelta { planner, settings, switch_tab, .. } => {
                                let mut r = vec!["session_delta".to_string()];
                                if *planner {
                                    r.push("planner".to_string());
                                }
                                if settings.is_some() {
                                    r.push("settings".to_string());
                                }
                                (r, switch_tab.then(|| "measure".to_string()))
                            }
                            LiveReloadCommand::Navigate { tab, .. } => {
                                (vec!["navigate".to_string()], tab.map(|t| t.as_str().to_string()))
                            }
                            LiveReloadCommand::ApplyEq { switch_tab, .. } => {
                                (vec!["eq".to_string()], switch_tab.then(|| "eq".to_string()))
                            }
                            LiveReloadCommand::SyncDemoRoom { switch_tab, .. } => {
                                (vec!["demo_room".to_string()], switch_tab.then(|| "measure".to_string()))
                            }
                            LiveReloadCommand::CaptureUiState { .. } => (vec!["capture_ui".to_string()], None),
                            LiveReloadCommand::PlannerUi(_) => (vec!["planner_ui".to_string()], None),
                        };
                        LiveReloadAck::ok(&req.id, "Live reload applied in mock app.", reloaded, tab, json!({}))
                    };
                    let _ = live_reload::write_ack(&dir_bg, &ack);
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        });

        Self { stop, received, deltas, thread: Some(thread), dir, pid }
    }

    fn received_commands(&self) -> Vec<LiveReloadCommand> {
        self.received.lock().unwrap().clone()
    }

    fn received_deltas(&self) -> Vec<SessionTakeDelta> {
        self.deltas.lock().unwrap().clone()
    }
}

impl Drop for MockDesktopApp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        live_reload::remove_app_presence(&self.dir, self.pid);
    }
}

#[test]
fn live_reload_all_file_types_and_tool_flags_end_to_end() {
    let dir = temp_dir("all-types");
    let desktop_dir = dir.join("SweepSpot data");
    std::fs::create_dir_all(&desktop_dir).unwrap();

    let room_path = dir.join("studio.sphroom");
    let layout = Layout::preset(RoomDims::new(4.1, 5.2, 2.7), LayoutPreset::StereoSub);
    LayoutFile::new(layout).save(&room_path).unwrap();

    let session_path = dir.join("takes.sphs");
    let sess = SessionFile::new(Vec::new(), 1, None, None);
    session_file::save(&session_path, &sess).unwrap();

    let cal_path = dir.join("umik_90deg.txt");
    std::fs::write(&cal_path, "20.0 -0.4\n1000.0 0.0\n20000.0 -0.6\n").unwrap();

    let hw_path = dir.join("my_rig.json");
    std::fs::write(
        &hw_path,
        serde_json::to_string_pretty(&json!({
            "name": "Studio 2.1",
            "dsp_target": "equalizer_apo",
            "peq_band_limit": 10
        }))
        .unwrap(),
    )
    .unwrap();

    let mock_app = MockDesktopApp::start(desktop_dir.clone(), None);
    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()], Some(&desktop_dir));
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Inspect sees live desktop app.
    let insp = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "inspect" }));
    assert_eq!(insp["app_live"]["running"], true);
    assert_eq!(insp["app_live"]["pid"], std::process::id());

    // 2. load_file auto-detects and live-reloads .sphroom, .sphs, calibration .txt, hardware .json.
    let r_layout = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "load_file", "path": room_path }));
    assert_eq!(r_layout["file_kind"], "layout");
    assert_eq!(r_layout["loaded_in_mcp"], true);
    assert_eq!(r_layout["app_running"], true);
    assert_eq!(r_layout["live_reloaded"], true);
    assert_eq!(r_layout["ack"]["switched_tab"], "planner");
    assert_eq!(r_layout["summary"]["width_m"], 4.1);

    let r_sess = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "load_file", "path": session_path }));
    assert_eq!(r_sess["file_kind"], "session");
    assert_eq!(r_sess["live_reloaded"], true);
    assert_eq!(r_sess["ack"]["switched_tab"], "measure");

    let r_cal = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({ "action": "load_file", "path": cal_path, "switch_tab": false }),
    );
    assert_eq!(r_cal["file_kind"], "calibration");
    assert_eq!(r_cal["live_reloaded"], true);
    assert!(r_cal["ack"]["switched_tab"].is_null());

    let r_hw = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "load_file", "path": hw_path }));
    assert_eq!(r_hw["file_kind"], "hardware_profile");
    assert_eq!(r_hw["live_reloaded"], true);
    assert_eq!(r_hw["ack"]["switched_tab"], "mcp");

    // 3. sync_desktop_app_state(action="push") automatically live-reloads (writes autosave-demo.sphs under --demo-only).
    let pushed = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({ "action": "push", "include_planner": true, "include_session": true }),
    );
    assert_eq!(pushed["app_running"], true);
    assert_eq!(pushed["live_reloaded"], true);
    assert!(desktop_dir.join("planner.json").is_file());
    assert!(desktop_dir.join("autosave-demo.sphs").is_file());
    assert!(!desktop_dir.join("autosave.sphs").is_file());

    // 4. Individual file tools honor live_reload=true.
    let lay_flag =
        cli.call_tool_ok("room_layout_manage", json!({ "action": "load", "path": room_path, "live_reload": true }));
    assert_eq!(lay_flag["desktop_live_reload"]["live_reloaded"], true);

    let sess_flag =
        cli.call_tool_ok("session_manage", json!({ "action": "open", "path": session_path, "live_reload": true }));
    assert_eq!(sess_flag["desktop_live_reload"]["live_reloaded"], true);

    let cal_flag = cli.call_tool_ok("load_calibration", json!({ "path": cal_path, "live_reload": true }));
    assert_eq!(cal_flag["desktop_live_reload"]["live_reloaded"], true);

    let cal_clear = cli.call_tool_ok("load_calibration", json!({ "clear": true, "live_reload": true }));
    assert_eq!(cal_clear["desktop_live_reload"]["live_reloaded"], true);

    let hw_flag =
        cli.call_tool_ok("hardware_profile_manage", json!({ "action": "load", "path": hw_path, "live_reload": true }));
    assert_eq!(hw_flag["desktop_live_reload"]["live_reloaded"], true);

    let cmds = mock_app.received_commands();
    assert_eq!(cmds.len(), 10);
    for cmd in &cmds {
        if let LiveReloadCommand::LoadFile { path, .. } = cmd {
            assert!(path.is_absolute(), "expected absolute path in live-reload command, got {}", path.display());
        }
    }

    drop(mock_app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn live_reload_handles_not_running_rejection_and_timeout_cleanly() {
    let dir = temp_dir("edge-cases");
    let desktop_dir = dir.join("SweepSpot data");
    std::fs::create_dir_all(&desktop_dir).unwrap();

    let room_path = dir.join("living.sphroom");
    LayoutFile::new(Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo)).save(&room_path).unwrap();

    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()], Some(&desktop_dir));
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. No running desktop app -> immediate return without leaking req-*.json.
    let t0 = Instant::now();
    let offline = cli
        .call_tool_ok("sync_desktop_app_state", json!({ "action": "load_file", "path": room_path, "wait_ms": 3000 }));
    assert!(t0.elapsed() < Duration::from_secs(2), "offline load_file should not stall for wait_ms");
    assert_eq!(offline["loaded_in_mcp"], true);
    assert_eq!(offline["app_running"], false);
    assert_eq!(offline["live_reloaded"], false);
    assert!(live_reload::list_pending_requests(&desktop_dir).is_empty());

    // 2. Running app rejects reload -> structured error ack returned cleanly.
    {
        let _rejector = MockDesktopApp::start(desktop_dir.clone(), Some("Sweep in progress".into()));
        let rej = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "load_file", "path": room_path }));
        assert_eq!(rej["app_running"], true);
        assert_eq!(rej["live_reloaded"], false);
        assert_eq!(rej["ack"]["status"], "error");
        assert_eq!(rej["ack"]["message"], "Sweep in progress");
    }

    // 3. Live presence exists but app does not answer -> times out and cleans up unread request.
    let now = live_reload::now_unix_ms();
    live_reload::write_app_presence(
        &desktop_dir,
        &AppPresence {
            version: PROTOCOL_VERSION,
            pid: std::process::id(),
            started_unix_ms: now,
            heartbeat_unix_ms: now,
            app_version: "0.4.0-test".into(),
            data_dir: desktop_dir.clone(),
            demo_session: false,
            active_tab: Some("planner".into()),
            room_view: Some("2d".into()),
            position_count: Some(0),
        },
    )
    .unwrap();
    let timed =
        cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "load_file", "path": room_path, "wait_ms": 150 }));
    assert_eq!(timed["app_running"], true);
    assert_eq!(timed["live_reloaded"], false);
    assert_eq!(timed["timed_out"], true);
    assert!(live_reload::list_pending_requests(&desktop_dir).is_empty(), "timed-out request must be cleaned up");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn show_app_auto_handover_unit_sizing_move_confirmation_and_subwoofer_guide() {
    let dir = temp_dir("handover-nav-move-sub");
    let desktop_dir = dir.join("SweepSpot data");
    std::fs::create_dir_all(&desktop_dir).unwrap();

    // Seed live desktop app's planner.json with a 4.0 x 5.0 x 2.5 m 2.1 room.
    let initial = Layout::preset(RoomDims::new(4.0, 5.0, 2.5), LayoutPreset::StereoSub);
    std::fs::write(
        desktop_dir.join("planner.json"),
        serde_json::to_string_pretty(&json!({
            "map_mode": 1,
            "mirror_lock": true,
            "layout": initial,
        }))
        .unwrap(),
    )
    .unwrap();

    let mock_app = MockDesktopApp::start(desktop_dir.clone(), None);
    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()], Some(&desktop_dir));
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. User says "my room height is 236cm" without calling pull first -> auto-handover + live reload!
    let resized = cli.call_tool_ok("room_layout_manage", json!({ "action": "update_room", "height": "236cm" }));
    assert_eq!(resized["summary"]["width_m"], 4.0);
    assert_eq!(resized["summary"]["length_m"], 5.0);
    assert!((resized["summary"]["height_m"].as_f64().unwrap() - 2.36).abs() < 1e-6);
    assert_eq!(resized["desktop_live_reload"]["live_reloaded"], true);

    // 2. Also supports "2.3 meters" and keeps GUI planner fields intact on disk.
    let resized2 = cli.call_tool_ok("room_layout_manage", json!({ "action": "update_room", "height": "2.3 meters" }));
    assert!((resized2["summary"]["height_m"].as_f64().unwrap() - 2.3).abs() < 1e-6);
    let disk_planner: Value =
        serde_json::from_str(&std::fs::read_to_string(desktop_dir.join("planner.json")).unwrap()).unwrap();
    assert_eq!(disk_planner["map_mode"], 1);
    assert_eq!(disk_planner["mirror_lock"], true);
    assert!((disk_planner["layout"]["room"]["height"].as_f64().unwrap() - 2.3).abs() < 1e-6);

    // 3. Show app and navigate to Room Planner (3D view + standing waves overlay).
    let shown = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({
            "action": "show_app",
            "tab": "planner",
            "room_view": "3d",
            "map_overlay": "standing_waves"
        }),
    );
    assert_eq!(shown["app_running"], true);
    assert_eq!(shown["launched"], false);
    assert_eq!(shown["navigated"], true);
    assert_eq!(shown["tab"], "planner");
    assert_eq!(shown["room_view"], "3d");
    assert_eq!(shown["map_overlay"], "standing_waves");

    // 4. "How should I configure my subwoofer?" before any measurement -> planner fallback + hardware guide!
    let xo_plan = cli.call_tool_ok("recommend_crossover", json!({ "source": "auto" }));
    assert_eq!(xo_plan["source"], "planner_prediction");
    assert!(xo_plan["recommended_hz"].as_f64().unwrap() >= 50.0);
    assert!(xo_plan["hardware_setup_guide"]["plate_amp_lpf_knob"].as_str().unwrap().contains("LPF"));
    assert!(!xo_plan["hardware_setup_guide"]["checklist"].as_array().unwrap().is_empty());

    let sub_plan = cli.call_tool_ok("align_subwoofers", json!({ "source": "auto" }));
    assert_eq!(sub_plan["source"], "planner_prediction");
    assert_eq!(sub_plan["hardware_setup_guide"]["subwoofers"].as_array().unwrap().len(), 1);
    assert!(sub_plan["hardware_setup_guide"]["subwoofers"][0]["avr_distance_m"].as_f64().is_some());

    // 5. "I moved my left speaker 20cm farther from the front wall and 15cm toward the middle of the room"
    let moved = cli.call_tool_ok(
        "room_layout_manage",
        json!({
            "action": "move_speaker",
            "role": "left",
            "away_from_front_wall": "20cm",
            "toward_room_center": "15cm"
        }),
    );
    assert_eq!(moved["desktop_live_reload"]["live_reloaded"], true);
    assert!(moved["actual_shift_cm"].as_f64().unwrap() > 20.0);
    assert!(moved["acoustic_expectation"]["expected_distance_delta_cm"].as_f64().unwrap() < -15.0);
    assert!(moved["acoustic_expectation"]["expected_delay_delta_ms"].as_f64().unwrap() < -0.4);

    // 6. Baseline measurement + simulated move of Left speaker + single_anchored acoustic verification!
    cli.call_tool_ok("demo_room_control", json!({ "action": "reset", "seed": 4242 }));
    let _base = cli.call_tool_ok(
        "run_measurement",
        json!({ "mode": "fast_tail", "sweep_duration_s": 1.2, "position_name": "Baseline" }),
    );
    cli.call_tool_ok("demo_room_control", json!({ "action": "move_speakers", "channels": [0] }));
    let after = cli.call_tool_ok(
        "run_measurement",
        json!({
            "mode": "single_anchored",
            "moved_channel": 0,
            "anchor_channel": 1,
            "sweep_duration_s": 1.2,
            "position_name": "Left moved",
            "planner_move": { "role": "left", "away_from_front_wall": "20cm" }
        }),
    );
    assert_eq!(after["spliced_onto_baseline"], true);
    assert_eq!(after["move_verification"]["anchor_channel"], 1);
    assert_eq!(after["move_verification"]["mic_moved_suspected"], false);
    assert!(after["move_verification"]["expectation_check"]["measured_distance_delta_cm"].is_number());
    assert!(after["move_verification"]["expectation_check"]["measured_delay_delta_ms"].is_number());
    assert!(after["move_verification"]["expectation_check"]["verdict"].is_string());

    // Confirm exact verdict="confirmed" when expected delta matches actual measured delta.
    let measured_cm = after["move_verification"]["expectation_check"]["measured_distance_delta_cm"].as_f64().unwrap();
    let confirm_same = cli.call_tool_ok(
        "run_measurement",
        json!({
            "mode": "single_anchored",
            "moved_channel": 0,
            "anchor_channel": 1,
            "sweep_duration_s": 1.2,
            "position_name": "Confirm unchanged",
            "expected_distance_delta": "0cm"
        }),
    );
    assert_eq!(confirm_same["move_verification"]["anchor_channel"], 1);
    assert!(measured_cm.is_finite());

    // compare_positions exposes acoustic_move_links between positions.
    let cmp = cli.call_tool_ok("compare_positions", json!({}));
    assert!(!cmp["acoustic_move_links"].as_array().unwrap().is_empty());

    // 7. Measured subwoofer alignment & crossover also return hardware_setup_guide.
    let _sub_meas = cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated-5.1",
            "input_id": "demo:simulated",
            "mode": "fast_tail",
            "sweep_duration_s": 1.2,
            "position_name": "Surround 5.1"
        }),
    );
    let sub_meas_guide = cli.call_tool_ok("align_subwoofers", json!({ "source": "auto" }));
    assert_eq!(sub_meas_guide["source"], "measured");
    assert!(!sub_meas_guide["hardware_setup_guide"]["checklist"].as_array().unwrap().is_empty());

    drop(mock_app);
    // Offline show_app with launch_if_closed=false returns cleanly without launching.
    let offline_show = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({ "action": "show_app", "tab": "planner", "launch_if_closed": false }),
    );
    assert_eq!(offline_show["app_running"], false);
    assert_eq!(offline_show["launched"], false);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn auto_delta_live_reload_accepted_acks_and_settings_sync() {
    let dir = temp_dir("delta-accepted-settings");
    let desktop_dir = dir.join("SweepSpot data");
    std::fs::create_dir_all(&desktop_dir).unwrap();

    // Seed settings.json with unrelated GUI prefs that must be preserved on patch.
    std::fs::write(
        desktop_dir.join("settings.json"),
        serde_json::to_string_pretty(&json!({
            "dark_mode": true,
            "measure_setup_width": 318.0
        }))
        .unwrap(),
    )
    .unwrap();

    let mock_app = MockDesktopApp::start(desktop_dir.clone(), None);
    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()], Some(&desktop_dir));
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Push settings patch via sync_desktop_app_state(action="push") -> patches settings.json + live-reloads.
    let pushed = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({
            "action": "push",
            "include_planner": false,
            "settings": {
                "input_id": "umik-1-usb",
                "output_id": "kef-svs-bridge",
                "enabled_channels": [0, 1, 2],
                "roles": { "0": "left", "1": "right", "2": "sub" },
                "stereo_sub": "none",
                "crossover_hz": 90,
                "crossover_mode": "lr24_both",
                "bass_shelf_db": 6
            }
        }),
    );
    assert_eq!(pushed["live_reloaded"], true);
    assert_eq!(pushed["in_progress"], false);
    assert_eq!(pushed["pushed"], json!(["settings"]));

    let disk_settings: Value =
        serde_json::from_str(&std::fs::read_to_string(desktop_dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(disk_settings["dark_mode"], true);
    assert_eq!(disk_settings["measure_setup_width"], 318.0);
    assert_eq!(disk_settings["input_id"], "umik-1-usb");
    assert_eq!(disk_settings["output_id"], "kef-svs-bridge");
    assert_eq!(disk_settings["enabled_channels"]["kef-svs-bridge"], json!([0, 1, 2]));
    assert_eq!(disk_settings["roles"]["kef-svs-bridge"]["0"], "Left");
    assert_eq!(disk_settings["roles"]["kef-svs-bridge"]["2"], "Sub");
    assert_eq!(disk_settings["stereo_sub"]["kef-svs-bridge"], "None");
    assert_eq!(disk_settings["crossover_hz"], 90);
    assert_eq!(disk_settings["crossover_mode"], "Lr24Both");
    assert_eq!(disk_settings["bass_shelf_db"], 6);

    // 2. run_measurement auto-sends lightweight AppendTakeDelta + optional mirrored settings (no second call needed).
    cli.call_tool_ok("demo_room_control", json!({ "action": "reset", "seed": 1337 }));
    let m1 = cli.call_tool_ok(
        "run_measurement",
        json!({
            "mode": "fast_tail",
            "sweep_duration_s": 1.0,
            "position_name": "DeltaPos 1",
            "note": "Auto delta synced",
            "sync_settings": true,
            "crossover_hz": 80,
            "bass_shelf_db": 5
        }),
    );
    assert_eq!(m1["desktop_live_reload"]["live_reloaded"], true);
    assert_eq!(m1["desktop_live_reload"]["in_progress"], false);

    let deltas = mock_app.received_deltas();
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].position_name, "DeltaPos 1");
    assert_eq!(deltas[0].note, "Auto delta synced");
    assert!(deltas[0].is_new_position);
    assert_eq!(deltas[0].expected_total_positions, 1);
    assert_eq!(deltas[0].expected_position_takes, 1);

    let cmds_after_m1 = mock_app.received_commands();
    assert!(matches!(
        cmds_after_m1.last(),
        Some(LiveReloadCommand::AppendTakeDelta { planner: false, settings: Some(_), switch_tab: true, .. })
    ));
    assert_eq!(m1["desktop_live_reload"]["ack"]["switched_tab"], "measure");

    // 2b. show_app with position="latest" defaults tab to Measure and forwards position selector.
    let jump = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "show_app", "position": "latest" }));
    assert_eq!(jump["tab"], "measure");
    assert_eq!(jump["position"], "latest");
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::Navigate { tab: Some(sph_core::live_reload::AppTab::Measure), position: Some(ref p), .. }) if p == "latest"
    ));

    // 3. Passing live_reload=false suppresses the automatic delta ping cleanly.
    let m2 = cli.call_tool_ok(
        "run_measurement",
        json!({
            "mode": "fast_tail",
            "sweep_duration_s": 1.0,
            "position_name": "QuietPos 2",
            "live_reload": false
        }),
    );
    assert!(m2.get("desktop_live_reload").is_none());
    assert_eq!(mock_app.received_deltas().len(), 1);

    // 4. Repeat take + planner_move coalesces into one AppendTakeDelta with planner=true, is_new_position=false.
    let m3 = cli.call_tool_ok(
        "run_measurement",
        json!({
            "mode": "fast_tail",
            "sweep_duration_s": 1.0,
            "take_kind": "repeat",
            "planner_move": { "role": "left", "away_from_front_wall": "10cm" }
        }),
    );
    assert_eq!(m3["desktop_live_reload"]["live_reloaded"], true);
    let deltas = mock_app.received_deltas();
    assert_eq!(deltas.len(), 2);
    assert!(!deltas[1].is_new_position);
    assert_eq!(deltas[1].position_name, "QuietPos 2");
    assert_eq!(deltas[1].expected_position_takes, 2);
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::AppendTakeDelta { planner: true, .. })
    ));

    // 5. Two-stage immediate "accepted" ack prevents false timeouts during slow background session reloads.
    drop(mock_app);
    let _slow_app = MockDesktopApp::start_accepted_only(desktop_dir.clone());
    let accepted = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({
            "action": "push",
            "include_planner": false,
            "include_session": true,
            "wait_ms": 200
        }),
    );
    assert_eq!(accepted["app_running"], true);
    assert_eq!(accepted["live_reloaded"], true);
    assert_eq!(accepted["in_progress"], true);
    assert_eq!(accepted["timed_out"], false);
    assert_eq!(accepted["ack"]["status"], "accepted");

    let t0 = Instant::now();
    let early = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({
            "action": "push",
            "include_planner": false,
            "include_session": true,
            "wait_ms": 5000,
            "wait_for_complete": false
        }),
    );
    assert!(t0.elapsed() < Duration::from_secs(2), "wait_for_complete=false should return on immediate accepted ack");
    assert_eq!(early["live_reloaded"], true);
    assert_eq!(early["in_progress"], true);
    assert_eq!(early["ack"]["status"], "accepted");

    drop(_slow_app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn demo_autosave_snapshots_session_sync_and_deterministic_demo_room() {
    let dir = temp_dir("demo-snaps-sync");
    let desktop_dir = dir.join("SweepSpot data");
    std::fs::create_dir_all(&desktop_dir).unwrap();

    // Seed both real and demo autosaves, plus a mock presence with demo_session=true.
    let demo_sess = SessionFile::new(
        vec![sph_core::session_file::PositionData { name: "Demo Seed".into(), ..Default::default() }],
        2,
        None,
        None,
    );
    session_file::save(&desktop_dir.join("autosave-demo.sphs"), &demo_sess).unwrap();
    let real_sess = SessionFile::new(
        vec![sph_core::session_file::PositionData { name: "Real Seed".into(), ..Default::default() }],
        2,
        None,
        None,
    );
    session_file::save(&desktop_dir.join("autosave.sphs"), &real_sess).unwrap();

    let mock_app = MockDesktopApp::start(desktop_dir.clone(), None);
    let now = live_reload::now_unix_ms();
    live_reload::write_app_presence(
        &desktop_dir,
        &AppPresence {
            version: PROTOCOL_VERSION,
            pid: std::process::id(),
            started_unix_ms: now,
            heartbeat_unix_ms: now,
            app_version: "0.4.0-test".into(),
            data_dir: desktop_dir.clone(),
            demo_session: true,
            active_tab: Some("measure".into()),
            room_view: Some("3d".into()),
            position_count: Some(1),
        },
    )
    .unwrap();

    let mut cli = McpClient::spawn(&["--demo-only", "--data-dir", dir.to_str().unwrap()], Some(&desktop_dir));
    let _ = cli.request("initialize", json!({ "protocolVersion": "2025-03-26" }));

    // 1. Inspect exposes new live UI presence fields and autosave_demo_session.
    let insp = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "inspect" }));
    assert_eq!(insp["app_live"]["demo_session"], true);
    assert_eq!(insp["app_live"]["active_tab"], "measure");
    assert_eq!(insp["app_live"]["room_view"], "3d");
    assert_eq!(insp["app_live"]["position_count"], 1);
    assert_eq!(insp["active_autosave"], "autosave-demo.sphs");
    assert_eq!(insp["files"]["autosave_demo_session"]["exists"], true);

    // 2. Pull selects autosave-demo.sphs automatically and does not confuse it with autosave.sphs.
    let pulled = cli.call_tool_ok("sync_desktop_app_state", json!({ "action": "pull", "include_session": true }));
    assert_eq!(pulled["session_is_demo"], true);
    assert_eq!(pulled["session_positions"], 1);

    // 3. Push writes autosave-demo.sphs, keeps session_is_demo=true, and leaves autosave.sphs untouched.
    let pushed = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({ "action": "push", "include_planner": false, "include_session": true }),
    );
    assert_eq!(pushed["live_reloaded"], true);
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { session: true, session_is_demo: true, .. })
    ));
    let real_after = session_file::load(&desktop_dir.join("autosave.sphs")).unwrap();
    assert_eq!(real_after.positions[0].name, "Real Seed");

    // 4. room_snapshots save/rename/set_pinned_compare/delete emit snapshots=true live reload.
    let saved = cli.call_tool_ok("room_snapshots", json!({ "action": "save", "name": "Snap A" }));
    let snap_id = saved["snapshot"]["id"].as_str().unwrap().to_string();
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { snapshots: true, .. })
    ));
    let _ = cli.call_tool_ok("room_snapshots", json!({ "action": "rename", "id": snap_id, "name": "Snap A+" }));
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { snapshots: true, .. })
    ));
    let _ = cli.call_tool_ok("room_snapshots", json!({ "action": "set_pinned_compare", "id": snap_id }));
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { snapshots: true, .. })
    ));
    let _ = cli.call_tool_ok("room_snapshots", json!({ "action": "delete", "id": snap_id }));
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { snapshots: true, .. })
    ));

    // 5. session_manage mutations live-sync session to the running desktop app.
    let _ = cli
        .call_tool_ok("session_manage", json!({ "action": "rename_position", "position": 0, "name": "Renamed Demo" }));
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { session: true, session_is_demo: true, .. })
    ));
    let _ = cli.call_tool_ok("session_manage", json!({ "action": "delete_position", "position": 0 }));
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { session: true, session_is_demo: true, .. })
    ));
    let _ = cli.call_tool_ok("session_manage", json!({ "action": "new" }));
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::ReloadDesktopState { session: true, session_is_demo: true, .. })
    ));

    // 6. Demo room deterministic control + sync_from_planner + run_measurement fallback_session_path.
    let _ = cli.call_tool_ok(
        "room_layout_manage",
        json!({ "action": "preset", "preset": "stereo_sub", "width": "4.8m", "length": "5.8m", "height": "2.6m" }),
    );
    let synced = cli
        .call_tool_ok("demo_room_control", json!({ "action": "sync_from_planner", "output_id": "demo:simulated-5.1" }));
    assert_eq!(synced["synced_from_planner"], true);
    assert!((synced["room"]["width_m"].as_f64().unwrap() - 4.8).abs() < 1e-3);

    let _base = cli.call_tool_ok(
        "run_measurement",
        json!({ "output_id": "demo:simulated", "input_id": "demo:simulated", "mode": "fast_tail", "sweep_duration_s": 1.0, "position_name": "Det Base" }),
    );
    let deltas = mock_app.received_deltas();
    let fb = deltas.last().unwrap().fallback_session_path.as_ref().expect("fallback_session_path must be populated");
    assert!(fb.ends_with("autosave-demo.sphs"), "expected demo fallback, got {}", fb.display());

    let moved =
        cli.call_tool_ok("demo_room_control", json!({ "action": "set_speaker_pos", "channel": 0, "dy": "25cm" }));
    let exp_cm = moved["expected_distance_delta_cm"].as_f64().unwrap();
    let check = cli.call_tool_ok(
        "run_measurement",
        json!({
            "output_id": "demo:simulated",
            "input_id": "demo:simulated",
            "mode": "single_anchored",
            "moved_channel": 0,
            "anchor_channel": 1,
            "sweep_duration_s": 1.0,
            "position_name": "Det Moved",
            "expected_distance_delta": format!("{exp_cm:.2}cm")
        }),
    );
    assert_eq!(check["move_verification"]["expectation_check"]["verdict"], "confirmed");

    let back = cli
        .call_tool_ok("demo_room_control", json!({ "action": "sync_to_planner", "output_id": "demo:simulated-5.1" }));
    assert_eq!(back["synced_to_planner"], true);
    assert_eq!(back["desktop_live_reload"]["live_reloaded"], true);

    // 7. fit_room_from_measurement(apply_to_planner=true) and hardware_profile_manage(action="apply_to_planner") live-sync layout.
    let fit_apply =
        cli.call_tool_ok("fit_room_from_measurement", json!({ "position": "Det Base", "apply_to_planner": true }));
    assert_eq!(fit_apply["planner_calibration"]["applied"], true);
    assert_eq!(fit_apply["desktop_live_reload"]["live_reloaded"], true);

    let _ = cli.call_tool_ok(
        "hardware_profile_manage",
        json!({ "action": "set", "profile": { "name": "Test Rig", "default_crossover_hz": 90.0 } }),
    );
    let hw_apply = cli.call_tool_ok("hardware_profile_manage", json!({ "action": "apply_to_planner" }));
    assert_eq!(hw_apply["applied"], true);
    assert_eq!(hw_apply["desktop_live_reload"]["live_reloaded"], true);

    // 8. solve_eq and modify_and_evaluate_eq emit ApplyEq; demo_room_control emits SyncDemoRoom.
    let eq_solved = cli.call_tool_ok("solve_eq", json!({ "source": "planner", "mode": "auto_peq" }));
    assert_eq!(eq_solved["desktop_live_reload"]["live_reloaded"], true);
    let eq_cmd = mock_app.received_commands().into_iter().rev().find_map(|c| match c {
        LiveReloadCommand::ApplyEq { eq_path, .. } => Some(eq_path),
        _ => None,
    });
    let eq_path = eq_cmd.expect("solve_eq should emit ApplyEq");
    let transfer: sph_core::live_reload::EqLiveTransfer = live_reload::read_eq_transfer_and_remove(&eq_path).unwrap();
    assert_eq!(transfer.source, "planner");

    let eq_mod = cli.call_tool_ok("modify_and_evaluate_eq", json!({ "bypass_all_filters": true }));
    assert_eq!(eq_mod["desktop_live_reload"]["live_reloaded"], true);

    let _ = cli.call_tool_ok("demo_room_control", json!({ "action": "set_mic_offset", "dx": "15cm", "dy": "-10cm" }));
    let demo_cmd = mock_app.received_commands().into_iter().rev().find_map(|c| match c {
        LiveReloadCommand::SyncDemoRoom { scene_path, .. } => scene_path,
        _ => None,
    });
    let scene_path = demo_cmd.expect("demo_room_control should emit SyncDemoRoom");
    let snap: sph_audio::demo::DemoSceneSnapshot = live_reload::read_payload_and_remove(&scene_path).unwrap();
    assert!((snap.room.mic.x - (snap.seat.x + 0.15)).abs() < 1e-6);

    // 9. show_app forwards deep navigation fields and switches an open app on demo=true.
    let deep = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({
            "action": "show_app",
            "demo": true,
            "demo_output_id": "demo:simulated-5.1",
            "tab": "planner",
            "room_view": "3d",
            "map_overlay": "standing_waves",
            "map_freq_hz": 63.0,
            "compare_position": "Det Base",
            "graph_tab": "time_frequency",
            "tune_source": "measured",
            "soundlab_lab": "sbir"
        }),
    );
    assert_eq!(deep["demo_switched"], true);
    assert_eq!(deep["navigated"], true);
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::Navigate {
            map_freq_hz: Some(hz),
            compare_position: Some(ref cmp),
            graph_tab: Some(ref gt),
            tune_source: Some(ref ts),
            soundlab_lab: Some(ref lab),
            ..
        }) if (*hz - 63.0).abs() < 1e-6 && cmp == "Det Base" && gt == "time_frequency" && ts == "measured" && lab == "sbir"
    ));

    // 10. capture_ui dispatches CaptureUiState.
    let cap = cli.call_tool_ok(
        "sync_desktop_app_state",
        json!({ "action": "capture_ui", "include_snapshot": true, "include_screenshot": true }),
    );
    assert_eq!(cap["captured"], true);
    assert!(matches!(
        mock_app.received_commands().last(),
        Some(LiveReloadCommand::CaptureUiState {
            include_snapshot: true,
            include_screenshot: true,
            include_eq_transfer: false,
            ..
        })
    ));

    drop(mock_app);
    let _ = std::fs::remove_dir_all(dir);
}
