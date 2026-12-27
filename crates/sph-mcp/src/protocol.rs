//! Synchronous, panic-safe JSON-RPC 2.0 MCP stdio protocol engine.
//!
//! Zero async runtime required: `sph-core` and `sph-audio` are synchronous / thread-based,
//! so a blocking line-delimited JSON-RPC loop keeps compile times fast and deterministic.

use crate::prompts;
use crate::resources;
use crate::safety::sanitize_value;
use crate::state::{ServerConfig, ServerState};
use crate::tools;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
pub const LATEST_PROTOCOL_VERSION: &str = "2025-03-26";

const ERR_PARSE: i64 = -32700;
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_METHOD_NOT_FOUND: i64 = -32601;
const ERR_INVALID_PARAMS: i64 = -32602;
const ERR_INTERNAL: i64 = -32603;

/// Complete MCP server instance owning [`ServerState`].
pub struct Server {
    pub state: ServerState,
    initialized: bool,
}

impl Server {
    pub fn new(config: ServerConfig) -> Result<Self, String> {
        Ok(Self { state: ServerState::new(config)?, initialized: false })
    }

    /// Run the blocking line-delimited JSON-RPC stdio loop until EOF.
    pub fn run_stdio<R: BufRead, W: Write>(&mut self, reader: R, mut writer: W) -> std::io::Result<()> {
        for line_res in reader.lines() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(reply) = self.handle_line(trimmed) {
                writer.write_all(reply.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
        self.state.stop_audition();
        Ok(())
    }

    /// Process one raw JSON-RPC message string. Returns `None` for notifications.
    pub fn handle_line(&mut self, raw: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                return Some(error_json(Value::Null, ERR_PARSE, &format!("JSON parse error: {e}")));
            }
        };
        self.handle_value(msg).map(|v| serde_json::to_string(&v).unwrap_or_else(|_| "{}".into()))
    }

    /// Process one parsed JSON-RPC object (or batch). Returns `None` for notifications.
    pub fn handle_value(&mut self, msg: Value) -> Option<Value> {
        if let Value::Array(batch) = msg {
            if batch.is_empty() {
                return Some(error_value(Value::Null, ERR_INVALID_REQUEST, "empty JSON-RPC batch"));
            }
            let replies: Vec<Value> = batch.into_iter().filter_map(|item| self.handle_single(item)).collect();
            return (!replies.is_empty()).then_some(Value::Array(replies));
        }
        self.handle_single(msg)
    }

    fn handle_single(&mut self, msg: Value) -> Option<Value> {
        let obj = match msg.as_object() {
            Some(o) => o,
            None => return Some(error_value(Value::Null, ERR_INVALID_REQUEST, "request must be a JSON object")),
        };
        let id = obj.get("id").cloned();
        let req_id = id.clone().unwrap_or(Value::Null);

        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error_value(req_id, ERR_INVALID_REQUEST, "jsonrpc field must be \"2.0\""));
        }
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return Some(error_value(req_id, ERR_INVALID_REQUEST, "missing method"));
        };
        let is_notification = id.is_none();
        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications never receive JSON-RPC responses.
        if is_notification {
            match method {
                "notifications/initialized" | "initialized" => {
                    self.initialized = true;
                }
                "notifications/cancelled" => {}
                _ => {}
            }
            return None;
        }

        let result = self.dispatch_request(method, params);
        Some(match result {
            Ok(val) => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": sanitize_value(val),
            }),
            Err((code, message)) => error_value(req_id, code, &message),
        })
    }

    fn dispatch_request(&mut self, method: &str, params: Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => {
                let requested =
                    params.get("protocolVersion").and_then(Value::as_str).unwrap_or(LATEST_PROTOCOL_VERSION);
                let version = if PROTOCOL_VERSIONS.contains(&requested) { requested } else { LATEST_PROTOCOL_VERSION };
                self.initialized = true;
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false },
                        "prompts": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "sweepspot-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "SweepSpot headless, hardware-agnostic acoustic measurement, 3D room planner, crossover/subwoofer alignment, Room EQ / MSO / Mixed-Phase FIR / MIMO ART, and live DSP deployment server. Natural-language workflow rules: (1) To show/launch the SweepSpot desktop app and navigate to the Room Planner (or Measure/Bass/EQ/SoundLab/MCP, 2D/3D/Side view, or heatmap overlay), call sync_desktop_app_state(action='show_app', tab='planner'). (2) Room layout handover is seamless: room_layout_manage automatically pulls the live room from a running SweepSpot window on first use and live-reloads edits straight back to the GUI; pass natural units directly (e.g. action='update_room', height='236cm' or '2.3 meters'; action='move_speaker', role='left', away_from_front_wall='20cm' or toward_room_center='20cm'). (3) Whenever the user says they configured the Room Planner or Measure Setup in SweepSpot, call sync_desktop_app_state(action='pull') to import planner.json, settings.json (mic/output/calibration/roles), and autosave.sphs. To push or live-reload Measure settings (input_id, output_id, enabled_channels, roles, stereo_sub, crossover_hz, crossover_mode, bass_shelf_db), pass settings={...} or include_settings=true to sync_desktop_app_state(action='push'). To live-reload any file (.sphroom, planner.json, .sphs, mic calibration, hardware-profile.json) into the running app without restarting, call sync_desktop_app_state(action='load_file', path='...'). (4) run_measurement automatically sends a lightweight incremental take delta (and optional mirrored settings) to a running SweepSpot desktop app, switches it to Measure, and selects & scrolls straight to the newly captured position without needing a second sync_desktop_app_state call (pass switch_tab=false to stay on the current tab, or live_reload=false to opt out). You can also jump to any position via sync_desktop_app_state(action='show_app', tab='measure', position='latest'|'best'|<index or name>). (5) When the user asks 'how should I configure my subwoofer?', call recommend_crossover and align_subwoofers (source='auto' works on both real measurements and the 3D Room Planner) to return exact AVR/DSP crossover, distance/delay, gain trim, and subwoofer plate-amp LPF/phase knob settings. (6) When the user says they physically moved a speaker (e.g. 'I moved my left speaker 20cm farther from the wall / towards the middle of the room'), call room_layout_manage(action='move_speaker', ...) to record the geometric expectation & update the planner live, then run run_measurement(mode='single_anchored', moved_channel=..., anchor_channel=...) (or a full sweep) — move_verification automatically confirms the physical move via measured radial distance to mic and arrival delay relative to the unmoved anchor speaker. Keep sweep levels safe (default -18 dBFS)."
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(tools::list_tools()),
            "tools/call" => self.handle_tool_call(params),
            "resources/list" => Ok(resources::list_resources()),
            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(Value::as_str)
                    .ok_or_else(|| (ERR_INVALID_PARAMS, "missing required parameter: uri".to_string()))?;
                resources::read_resource(&self.state, uri).map_err(|e| (ERR_INVALID_PARAMS, e))
            }
            "prompts/list" => Ok(prompts::list_prompts()),
            "prompts/get" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| (ERR_INVALID_PARAMS, "missing required parameter: name".to_string()))?;
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                prompts::get_prompt(name, &args).map_err(|e| (ERR_INVALID_PARAMS, e))
            }
            "logging/setLevel" => Ok(json!({})),
            _ => Err((ERR_METHOD_NOT_FOUND, format!("method not found: {method}"))),
        }
    }

    fn handle_tool_call(&mut self, params: Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| (ERR_INVALID_PARAMS, "tools/call requires 'name' string".to_string()))?;
        let args = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v) => v.clone(),
        };
        if !args.is_object() {
            return Err((ERR_INVALID_PARAMS, "tools/call 'arguments' must be a JSON object".to_string()));
        }

        let outcome = catch_unwind(AssertUnwindSafe(|| tools::call_tool_classified(&mut self.state, name, &args)));
        match outcome {
            Ok(Ok(val)) => {
                let text = serde_json::to_string_pretty(&sanitize_value(val))
                    .map_err(|e| (ERR_INTERNAL, format!("failed to serialize tool response: {e}")))?;
                Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }))
            }
            Ok(Err(tools::ToolCallError::UnknownTool(err_msg))) => Err((ERR_INVALID_PARAMS, err_msg)),
            Ok(Err(tools::ToolCallError::Execution(err_msg))) => Ok(json!({
                "content": [{ "type": "text", "text": json!({ "error": err_msg }).to_string() }],
                "isError": true
            })),
            Err(panic_payload) => {
                let msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                    (*s).to_string()
                } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "internal panic during tool execution".to_string()
                };
                Ok(json!({
                    "content": [{ "type": "text", "text": json!({ "error": format!("tool '{name}' panicked: {msg}") }).to_string() }],
                    "isError": true
                }))
            }
        }
    }
}

fn error_value(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn error_json(id: Value, code: i64, message: &str) -> String {
    serde_json::to_string(&error_value(id, code, message)).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp12_jsonrpc_compliance_invalid_req_null_args_and_unknown_tool() {
        let mut srv = Server::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();

        let empty_reply = srv.handle_value(json!({})).expect("invalid object must reply");
        assert_eq!(empty_reply["error"]["code"], ERR_INVALID_REQUEST);
        assert!(empty_reply["id"].is_null());

        let bad_reply = srv.handle_value(json!({ "foo": 1 })).expect("missing jsonrpc/method must reply");
        assert_eq!(bad_reply["error"]["code"], ERR_INVALID_REQUEST);
        assert!(bad_reply["id"].is_null());

        assert!(srv.handle_value(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());

        let null_args = srv
            .handle_value(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "list_audio_devices", "arguments": null }
            }))
            .unwrap();
        assert_eq!(null_args["result"]["isError"], false);

        let unknown = srv
            .handle_value(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "no_such_tool", "arguments": {} }
            }))
            .unwrap();
        assert_eq!(unknown["error"]["code"], ERR_INVALID_PARAMS);
        assert_eq!(unknown["id"], 2);
    }
}
