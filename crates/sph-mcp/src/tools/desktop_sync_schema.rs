//! MCP JSON Schema for `sync_desktop_app_state`.

use crate::tools::schemas::tool_def;
use serde_json::{json, Value};

pub fn tool_schema() -> Value {
    tool_def(
        "sync_desktop_app_state",
        "Inspect, pull from, push to, show/launch & deep-navigate, capture live UI state/screenshot, or live-reload any SweepSpot file (.sphroom, planner.json, .sphs, mic calibration .txt/.cal/.frd/.csv, hardware-profile.json) in the running SweepSpot desktop app without restarting. Use action='show_app' to open/focus SweepSpot (or switch an open window into Demo Mode with demo=true) and navigate Room Planner, Measure, Tune, or Sound Lab; action='capture_ui' to read live UI state plus optional DebugSnapshot JSON and PNG window screenshot; action='load_file' to live-reload a file; action='pull'/'push' to sync room, settings, session, and live EQ.",
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["inspect", "pull", "push", "load_file", "show_app", "capture_ui"],
                    "description": "'inspect' checks files & live app status; 'pull' imports GUI state into MCP; 'push' writes MCP state & live-reloads GUI; 'load_file' loads any supported file path directly into the running GUI (and MCP); 'show_app' launches or focuses the SweepSpot desktop app, navigates to 'tab' (default 'planner'), and syncs the room layout; 'capture_ui' reads live UI state and optionally writes a DebugSnapshot JSON and/or attaches a live PNG window screenshot."
                },
                "tab": {
                    "type": "string",
                    "enum": ["planner", "measure", "bass", "eq", "soundlab", "mcp"],
                    "description": "Workspace tab to navigate to for action='show_app' (default 'planner', 'soundlab' when 'soundlab_lab' is given, or 'measure' when 'position'/'compare_position'/'graph_tab' is given)."
                },
                "position": {
                    "description": "Optional Measure position to select and scroll to for action='show_app' ('latest', 'best', 0-based index, or position name)."
                },
                "compare_position": {
                    "description": "Optional Measure A/B compare target ('none', 'best', 0-based index, or position name) for action='show_app'."
                },
                "graph_tab": {
                    "type": "string",
                    "enum": ["response", "system", "time_frequency", "room"],
                    "description": "Optional Measure results graph tab for action='show_app'."
                },
                "tune_source": {
                    "type": "string",
                    "enum": ["planner", "measured"],
                    "description": "Optional Tune (Bass & Subs / EQ & DSP) source mode for action='show_app'."
                },
                "soundlab_lab": {
                    "description": "Optional Sound Lab lesson index (0..39), alias (e.g. 'sbir', 'dual_sub', 'phase'), or title query for action='show_app'."
                },
                "room_view": {
                    "type": "string",
                    "enum": ["2d", "3d", "side"],
                    "description": "Optional Room Planner view mode for action='show_app' (2D plan, 3D spatial, or Side elevation)."
                },
                "map_overlay": {
                    "type": "string",
                    "enum": ["best_seat", "speaker_spot", "standing_waves", "clarity", "off"],
                    "description": "Optional Room Planner heatmap overlay for action='show_app'."
                },
                "map_freq_hz": {
                    "type": "number",
                    "minimum": 20,
                    "maximum": 200,
                    "description": "Optional standing-wave overlay frequency (Hz) for action='show_app'."
                },
                "focus_window": {
                    "type": "boolean",
                    "description": "Unminimize and bring the SweepSpot window to front for action='show_app' (default true)."
                },
                "launch_if_closed": {
                    "type": "boolean",
                    "description": "Launch the SweepSpot GUI automatically if it is not already running for action='show_app' (default true)."
                },
                "demo": {
                    "type": "boolean",
                    "description": "Start in (or switch an already-running window into) simulated Demo Mode without touching real audio hardware."
                },
                "demo_runs": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 10,
                    "description": "When launching the GUI via action='show_app', pass --demo=N to auto-run N simulated measurements (overrides 'demo')."
                },
                "demo_output_id": {
                    "type": "string",
                    "description": "Optional simulated demo output device ID when switching an open app to demo mode via action='show_app' with demo=true."
                },
                "push_layout": {
                    "type": "boolean",
                    "description": "For action='show_app', force pushing MCP's active room layout to the running desktop app."
                },
                "demo_session": {
                    "type": "boolean",
                    "description": "Select autosave-demo.sphs (true) vs autosave.sphs (false) for pull/push (auto-detected from live app demo state when omitted)."
                },
                "sync_layout": {
                    "type": "boolean",
                    "description": "For action='show_app', automatically hand over/sync the room layout between MCP and GUI (default true)."
                },
                "path": {
                    "type": "string",
                    "description": "File path to load into SweepSpot for action='load_file' (.sphroom, planner.json, .sphs, calibration .txt/.cal/.frd/.csv, or hardware-profile.json)."
                },
                "file_kind": {
                    "type": "string",
                    "enum": ["auto", "layout", "session", "calibration", "hardware"],
                    "description": "Optional explicit file type for action='load_file' (default 'auto')."
                },
                "switch_tab": {
                    "type": "boolean",
                    "description": "Switch the running desktop app to the matching workspace tab (default true for load_file and push with include_session=true, false otherwise)."
                },
                "sync_mcp": {
                    "type": "boolean",
                    "description": "For action='load_file', also load the file into MCP's active in-memory state (default true)."
                },
                "live_reload": {
                    "type": "boolean",
                    "description": "For action='push', signal the running SweepSpot GUI to live-reload immediately without restarting (default true)."
                },
                "wait_ms": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 30000,
                    "description": "Max milliseconds to wait for live-reload confirmation from the running SweepSpot app (default 4000; 15000 for session reloads; 6000 when launching)."
                },
                "wait_for_complete": {
                    "type": "boolean",
                    "description": "Wait for background session re-analysis to finish (default true; if false, returns immediately on the desktop app's 'accepted' acknowledgement)."
                },
                "data_dir": {
                    "type": "string",
                    "description": "Optional explicit SweepSpot data folder (auto-detected if omitted)."
                },
                "include_planner": { "type": "boolean", "description": "Sync planner.json 3D room layout (default true)." },
                "include_settings": { "type": "boolean", "description": "Pull or push audio I/O devices, channels, roles, shared sub, crossover, and bass shelf via settings.json (default true on pull; on push defaults true when 'settings' is passed, else false)." },
                "settings": {
                    "type": "object",
                    "description": "Optional desktop Measure settings patch for action='push' (persisted to settings.json and applied live without restarting): {input_id?, output_id?, enabled_channels?, roles?, stereo_sub?, crossover_hz?, crossover_auto?, crossover_mode?, bass_shelf_db?}."
                },
                "include_session": { "type": "boolean", "description": "Sync autosave.sphs session (default true on pull if MCP session is empty, false on push unless requested)." },
                "include_calibration": { "type": "boolean", "description": "On push, also live-reload the active MCP microphone calibration file path into the GUI (default false)." },
                "include_hardware": { "type": "boolean", "description": "Pull hardware-profile.json if present (default true on pull; false on push unless requested)." },
                "include_eq": { "type": "boolean", "description": "For pull/push, transfer the live EQ & DSP configuration and filters between MCP and the desktop EQ tab (default false)." },
                "include_snapshot": { "type": "boolean", "description": "For action='capture_ui', write an anonymized DebugSnapshot JSON file and return its path (default false)." },
                "include_screenshot": { "type": "boolean", "description": "For action='capture_ui', capture the live desktop window and attach an inline PNG image block (default false)." },
                "output_path": { "type": "string", "description": "Optional destination path (.json snapshot or .png screenshot) for action='capture_ui'." }
            },
            "required": ["action"]
        }),
        false,
        false,
        true,
    )
}
