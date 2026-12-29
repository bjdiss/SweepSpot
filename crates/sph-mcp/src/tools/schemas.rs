//! MCP JSON Schema definitions for device, session, measurement, analysis, and EQ tools.

use serde_json::{json, Value};

pub fn tool_def(
    name: &str,
    description: &str,
    input_schema: Value,
    read_only: bool,
    destructive: bool,
    idempotent: bool,
) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": idempotent,
            "openWorldHint": false
        }
    })
}

pub fn core_tool_schemas() -> Vec<Value> {
    let mut out = device_schemas();
    out.extend(session_and_measure_schemas());
    out.extend(analysis_schemas());
    out.extend(eq_schemas());
    out
}

fn device_schemas() -> Vec<Value> {
    vec![
        tool_def(
            "list_audio_devices",
            "List input and output audio devices, auto-suggested measurement microphone, device warnings, and built-in simulated demo device IDs (demo:simulated, demo:simulated-2.1-shared, demo:simulated-5.1).",
            json!({ "type": "object", "properties": {} }),
            true, false, true,
        ),
        tool_def(
            "check_mic_level",
            "Measure live microphone ambient level (RMS, A/C/Z-weighted RMS, peak dBFS, clipping, estimated SPL when calibrated) OR play band-limited pink noise when output_id is provided for an active level check.",
            json!({
                "type": "object",
                "properties": {
                    "input_id": { "type": "string", "description": "Input device ID (defaults to suggested mic)." },
                    "output_id": { "type": "string", "description": "Optional output device ID to run an active pink-noise level check." },
                    "channels": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "description": "Output channels for pink noise (default [0])." },
                    "duration_ms": { "type": "integer", "minimum": 150, "maximum": 8000, "description": "Monitor or pink-noise duration in ms." },
                    "weighting": { "type": "string", "enum": ["Z", "A", "C"], "description": "Frequency weighting (default Z)." },
                    "level_dbfs": { "type": "number", "description": "Playback level for pink noise in dBFS (default -18, capped at -6)." },
                    "force_loud": { "type": "boolean", "description": "Allow level_dbfs above -6 dBFS (up to -1 dBFS)." },
                    "pause_media": { "type": "boolean", "description": "Pause other media players during active check (default true)." }
                }
            }),
            true, false, false,
        ),
        tool_def(
            "load_calibration",
            "Load a measurement microphone calibration .txt file (standard USB mic calibration header or generic two-column Hz/dB text), or clear the loaded calibration. Pass live_reload=true to also update the running SweepSpot desktop app without restarting.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path to microphone calibration .txt file." },
                    "text": { "type": "string", "description": "Raw calibration file contents (alternative to path)." },
                    "source_name": { "type": "string", "description": "Display name when passing inline text." },
                    "clear": { "type": "boolean", "description": "Clear currently loaded calibration." },
                    "live_reload": { "type": "boolean", "description": "Also live-reload (or clear) calibration in the running SweepSpot desktop app without restarting (default false)." },
                    "switch_tab": { "type": "boolean", "description": "When live_reload=true, switch the desktop app to Measure (default false)." },
                    "data_dir": { "type": "string", "description": "Optional explicit SweepSpot desktop data folder for live_reload." },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": 30000, "description": "Max ms to wait for desktop live-reload ack." }
                }
            }),
            false, false, true,
        ),
        tool_def(
            "run_signal_chain_check",
            "Diagnose non-linear processing in the playback/mic chain (Dynamic EQ, Windows Loudness Equalization, AGC, compressors, clipping, high THD) via -10/-20 dB probe sweeps, OR evaluate probes from an existing take.",
            json!({
                "type": "object",
                "properties": {
                    "output_id": { "type": "string", "description": "Output device ID (default demo:simulated)." },
                    "input_id": { "type": "string", "description": "Input device ID (default demo:simulated)." },
                    "reference_channel": { "type": "integer", "minimum": 0, "description": "Reference non-sub speaker channel (default 0)." },
                    "level_dbfs": { "type": "number", "description": "Sweep level in dBFS (default -18)." },
                    "force_loud": { "type": "boolean" },
                    "probes_db": { "type": "array", "items": { "type": "number" }, "description": "Relative probe gains in dB (default [-10, -20])." },
                    "sweep_duration_s": { "type": "number" },
                    "pause_media": { "type": "boolean" },
                    "position": { "description": "Evaluate existing take instead of measuring: 0-based position index or name." },
                    "take_index": { "type": "integer", "minimum": 0 }
                }
            }),
            true, false, false,
        ),
        tool_def(
            "audition_eq",
            "Start, update (toggle bypass / switch signal / refresh filters), inspect, or stop real-time live audio auditioning of the currently solved EQ chain.",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["start", "update", "stop", "status"] },
                    "output_id": { "type": "string", "description": "Target output device ID for action='start'." },
                    "level_dbfs": { "type": "number", "description": "Playback level in dBFS (-60 to -12, default -24)." },
                    "bypass": { "type": "boolean", "description": "True to bypass EQ for instant A/B listening." },
                    "signal": { "type": "string", "enum": ["pink_full", "pink_bass"] },
                    "refresh_eq": { "type": "boolean", "description": "Push latest solved EQ chain into running audition." }
                },
                "required": ["action"]
            }),
            false, false, false,
        ),
    ]
}

fn session_and_measure_schemas() -> Vec<Value> {
    vec![
        tool_def(
            "session_manage",
            "Create, open, save (atomic .sphs compatible with SweepSpot GUI), summarize, rename, annotate, stash/hide, delete positions/takes, set manual sub tunes, or set room geometry on the active measurement session. Pass live_reload=true on open/save to also load the session directly into the running SweepSpot desktop app without restarting.",
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["summary", "new", "open", "save", "rename_position", "set_note", "set_hidden", "batch_set_hidden", "delete_position", "batch_delete_positions", "delete_take", "set_manual_subs", "set_geometry"]
                    },
                    "path": { "type": "string", "description": "File path to .sphs session for open/save/new." },
                    "position": { "description": "0-based position index or position name (defaults to latest)." },
                    "positions": { "type": "array", "description": "Array of 0-based position indices or names for batch_set_hidden / batch_delete_positions." },
                    "name": { "type": "string", "description": "New position name for rename_position." },
                    "note": { "type": "string", "description": "Position or speaker note text." },
                    "speaker_channel": { "type": "integer", "minimum": 0 },
                    "hidden": { "type": "boolean" },
                    "take_index": { "type": "integer", "minimum": 0 },
                    "sub_align_manual": { "type": "boolean" },
                    "clear_existing": { "type": "boolean" },
                    "manual_subs": { "type": "object", "description": "Map of channel index string -> {delay_ms, invert, phase_deg, gain_db}." },
                    "geometry": { "type": "object", "description": "Room Geometry JSON {room, listener, speakers}." },
                    "use_session_calibration": { "type": "boolean" },
                    "live_reload": { "type": "boolean", "description": "For action='open' or 'save', live-reload this session in the running SweepSpot desktop app without restarting (default false)." },
                    "switch_tab": { "type": "boolean", "description": "When live_reload=true, switch the desktop app to Measure (default true)." },
                    "data_dir": { "type": "string", "description": "Optional explicit SweepSpot desktop data folder for live_reload." },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": 30000, "description": "Max ms to wait for desktop live-reload ack (default 15000 for sessions)." },
                    "wait_for_complete": { "type": "boolean", "description": "Wait for background session re-analysis to finish (default true; false returns on immediate 'accepted' ack)." }
                },
                "required": ["action"]
            }),
            false, false, false,
        ),
        tool_def(
            "demo_room_control",
            "Control SweepSpot's built-in physically simulated demo room (reset seed, random or deterministic speaker moves, explicit speaker coordinates, mic offset, mute shared sub for 2-pass 2.1 extraction, read true geometry, and sync bidirectionally with the 3D Room Planner).",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["reset", "move_speakers", "set_speaker_pos", "set_mic_offset", "set_shared_sub_muted", "get_geometry", "sync_from_planner", "sync_to_planner"] },
                    "seed": { "type": "integer" },
                    "channel": { "type": "integer", "minimum": 0, "description": "0-based channel index for set_speaker_pos." },
                    "channels": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                    "x": { "description": "Absolute X coordinate from left wall (meters or unit string like '120cm')." },
                    "y": { "description": "Absolute Y coordinate from front wall (meters or unit string)." },
                    "z": { "description": "Absolute height from floor (meters or unit string)." },
                    "dx": { "description": "Relative X shift (+right/-left, meters or unit string)." },
                    "dy": { "description": "Relative Y shift (+back/-front, meters or unit string)." },
                    "dz": { "description": "Relative Z shift (+up/-down, meters or unit string)." },
                    "dx_m": { "type": "number", "description": "Mic/speaker offset right (+) / left (-), meters." },
                    "dy_m": { "type": "number", "description": "Mic/speaker offset behind (+) / front (-), meters." },
                    "dz_m": { "type": "number", "description": "Speaker offset up (+) / down (-), meters." },
                    "muted": { "type": "boolean" },
                    "output_id": { "type": "string" },
                    "sync_desktop": { "type": "boolean", "description": "For sync_from_planner, auto-pull live room from desktop app first (default true)." },
                    "live_reload": { "type": "boolean", "description": "For sync_to_planner, push layout live to running desktop app." },
                    "data_dir": { "type": "string", "description": "Optional explicit SweepSpot desktop data folder." }
                },
                "required": ["action"]
            }),
            false, false, false,
        ),
        tool_def(
            "run_measurement",
            "Play a synchronized multi-speaker logarithmic sine sweep program (full, fast_tail, or single_anchored) while recording the mic, auto-correct USB clock drift, deconvolve impulse responses, append to the active .sphs session, automatically verify physical speaker moves via relative arrival delay & mic distance against an unmoved anchor speaker, automatically send a lightweight incremental take delta (and optional settings mirror) to a running SweepSpot desktop app, and return compact metrics & curves.",
            json!({
                "type": "object",
                "properties": {
                    "output_id": { "type": "string", "description": "Output device ID (default demo:simulated)." },
                    "input_id": { "type": "string", "description": "Input device ID (default demo:simulated)." },
                    "channels": { "type": "array", "items": { "type": "integer", "minimum": 0 }, "description": "0-based output channels to sweep (default all channels)." },
                    "roles": { "description": "Array of role strings or object {channel: role} (left, right, center, sub, surround_left, surround_right, rear_left, rear_right, other)." },
                    "mode": { "type": "string", "enum": ["full", "fast_tail", "single_anchored"], "description": "Sweep timing plan (default full; use single_anchored to quickly sweep one moved speaker against an unmoved anchor and confirm exact distance/delay change)." },
                    "moved_channel": { "type": "integer", "minimum": 0, "description": "Channel for single_anchored mode." },
                    "anchor_channel": { "type": "integer", "minimum": 0, "description": "Unmoved anchor channel for single_anchored mode." },
                    "splice_onto_baseline": { "type": "boolean", "description": "For single_anchored mode, splice the moved speaker onto the previous full baseline take when the anchor matches (default true)." },
                    "expected_distance_delta": { "description": "Optional expected radial distance change to mic (meters or string like '-18cm') to confirm acoustically; auto-computed when using planner_move or room_layout_manage(action='move_speaker')." },
                    "position": { "description": "Existing position index/name to append take to." },
                    "position_name": { "type": "string", "description": "Name for a new position (default 'Position N', e.g. 'Left: 45cm front, 60cm side')." },
                    "note": { "type": "string", "description": "Optional note saved on the measured position (e.g. exact front/side wall distances or DSP state)." },
                    "planner_move": {
                        "type": "object",
                        "description": "Optionally update a speaker's physical coordinates in the active 3D Room Planner during this sweep ({speaker_index?, role?, x?, y?, z?, from_front_wall?, from_left_wall?, from_right_wall?, from_back_wall?, away_from_front_wall?, away_from_side_wall?, away_from_nearest_wall?, toward_room_center?, toward_seat?, dx?, dy?}; accepts meters or strings like '20cm'). Automatically checks measured distance/delay against this move and live-reloads the desktop planner when linked."
                    },
                    "take_kind": { "type": "string", "enum": ["new", "repeat", "point"], "description": "Take purpose (default new)." },
                    "point_index": { "type": "integer", "minimum": 0, "description": "Listening-area mic point index (0=center seat)." },
                    "level_dbfs": { "type": "number", "description": "Sweep peak level in dBFS (default -18, soft cap -6)." },
                    "force_loud": { "type": "boolean" },
                    "sweep_min_hz": { "type": "number" },
                    "sweep_max_hz": { "type": "number" },
                    "sweep_duration_s": { "type": "number" },
                    "pre_roll_s": { "type": "number" },
                    "gap_s": { "type": "number" },
                    "tail_s": { "type": "number" },
                    "pause_media": { "type": "boolean", "description": "Pause active media players during capture and auto-resume (default true)." },
                    "stereo_sub_mode": { "type": "string", "enum": ["none", "combined", "separated"] },
                    "ref_distance_m": { "type": "number" },
                    "temperature_c": { "type": "number" },
                    "moved_channels": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                    "curve_points": { "type": "integer", "minimum": 16, "maximum": 240 },
                    "live_reload": { "type": "boolean", "description": "Send a lightweight incremental take delta to the running SweepSpot desktop app automatically when finished (default auto when GUI is running; set false to disable)." },
                    "sync_settings": { "type": "boolean", "description": "When live-reloading into the desktop app, also mirror measured input_id, output_id, channels, roles, stereo_sub_mode, and any crossover/bass_shelf_db into desktop settings (default true for real devices or matching demo sessions)." },
                    "crossover_hz": { "type": ["number", "null"], "description": "Optional virtual LR24 crossover Hz (null/0 = in-chain) to mirror to desktop settings when sync_settings is enabled." },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"], "description": "Optional crossover filter mode to mirror to desktop settings." },
                    "bass_shelf_db": { "type": "number", "description": "Optional Harman bass shelf (0-10 dB) to mirror to desktop settings." },
                    "switch_tab": { "type": "boolean", "description": "Switch the running desktop app to Measure and jump to the newly measured position (default true; pass false to stay on the current tab)." },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": 30000, "description": "Max ms to wait for desktop live-reload ack (default 4000)." },
                    "wait_for_complete": { "type": "boolean", "description": "Wait for desktop evaluation to finish vs returning on immediate 'accepted' ack (default true)." },
                    "data_dir": { "type": "string", "description": "Optional explicit SweepSpot desktop data folder for live_reload." },
                    "preflight_check": { "type": "boolean", "description": "Run a quick 300 ms passive microphone check before capture to catch dead/silent/clipping inputs (default false)." }
                }
            }),
            false, false, false,
        ),
        tool_def(
            "extract_shared_sub",
            "Extract a virtual subwoofer impulse response coherently from two stereo 2.1 passes (Pass 1 mains-only with sub off, Pass 2 full 2.1 with sub on) and store the separated multi-channel take in the session.",
            json!({
                "type": "object",
                "properties": {
                    "position": { "description": "Position index or name containing both takes (default latest)." },
                    "mains_only_take_index": { "type": "integer", "minimum": 0, "description": "Take index with sub muted/off (default 0)." },
                    "full_21_take_index": { "type": "integer", "minimum": 0, "description": "Take index with sub active (default 1)." },
                    "left_channel": { "type": "integer", "minimum": 0 },
                    "right_channel": { "type": "integer", "minimum": 0 },
                    "sub_channel": { "type": "integer", "minimum": 0, "description": "Virtual channel index for extracted sub (default 2)." },
                    "replace_position_takes": { "type": "boolean" },
                    "new_position_name": { "type": "string" }
                }
            }),
            false, false, false,
        ),
    ]
}

fn analysis_schemas() -> Vec<Value> {
    vec![
        tool_def(
            "get_position_report",
            "Generate a complete acoustic assessment for a measured position: 0-100 score, 6 component scores, per-speaker curves/metrics/Harman preference/tonal/reflections/ringing/hints, mirror-pair symmetry, AVR trims/delays, coherent system bass, THD, and optional group delay / ringing spectra.",
            json!({
                "type": "object",
                "properties": {
                    "position": { "description": "0-based position index or name (default latest)." },
                    "crossover_hz": { "type": ["number", "null"], "description": "Virtual LR4 crossover Hz (null = hardware crossover / none)." },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "auto_crossover": { "type": "boolean" },
                    "align_subs": { "type": "boolean" },
                    "eq_plan": { "type": "string", "enum": ["none", "cut_only", "full"] },
                    "bass_shelf_db": { "type": "number" },
                    "tilt_db_per_oct": { "type": "number" },
                    "rating_min_hz": { "type": "number" },
                    "rating_max_hz": { "type": "number" },
                    "smoothing_oct": { "type": "number", "description": "1/N octave smoothing (default 6)." },
                    "curve_points": { "type": "integer", "minimum": 16, "maximum": 240 },
                    "include_group_delay": { "type": "boolean" },
                    "include_ringing_spectrum": { "type": "boolean" },
                    "include_thd": { "type": "boolean" },
                    "temperature_c": { "type": "number" },
                    "include_png": { "type": "boolean", "description": "Attach a rendered frequency-response PNG chart image block (default false)." },
                    "width_px": { "type": "integer", "minimum": 320, "maximum": 2000, "description": "Optional PNG width in pixels (default 760)." },
                    "theme": { "type": "string", "enum": ["light", "dark"], "description": "Color theme for optional PNG output (default 'light')." }
                }
            }),
            true, false, true,
        ),
        tool_def(
            "compare_positions",
            "Statistically rank multiple measured positions using SweepSpot's uncertainty-aware ranking (pooled single-take sigma, Monte-Carlo P(best), ClearBest/Tied/Behind verdicts, common listening points, repeat suggestions).",
            json!({
                "type": "object",
                "properties": {
                    "positions": { "type": "array", "description": "Optional subset of position indices or names (default all non-hidden)." },
                    "include_hidden": { "type": "boolean" },
                    "crossover_hz": { "type": ["number", "null"] },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "align_subs": { "type": "boolean" },
                    "eq_plan": { "type": "string", "enum": ["none", "cut_only", "full"] },
                    "bass_shelf_db": { "type": "number" },
                    "rating_min_hz": { "type": "number" },
                    "rating_max_hz": { "type": "number" }
                }
            }),
            true, false, true,
        ),
        tool_def(
            "recommend_crossover",
            "Evaluate subwoofer/mains crossover candidates (50-120 Hz or custom) and return an actionable AVR/DSP + subwoofer plate-amp setup guide (LPF knob, phase/polarity, AVR distance/delay, gain trim). Works on both real measurements AND the 3D Room Planner layout (source='auto' automatically uses the Room Planner if no measured subwoofer exists yet).",
            json!({
                "type": "object",
                "properties": {
                    "source": { "type": "string", "enum": ["auto", "measured", "planner"], "description": "Data source: 'auto' (measured if sub present else 3D Room Planner), 'measured', or 'planner'." },
                    "position": { "description": "Position index or name when using measured data (default latest)." },
                    "candidates_hz": { "type": "array", "items": { "type": "number" }, "description": "Candidate crossover frequencies in Hz." },
                    "crossover_hz": { "type": "number", "description": "Current crossover frequency to compare against recommendation." },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "eq_plan": { "type": "string", "enum": ["none", "cut_only", "full"] },
                    "bass_shelf_db": { "type": "number" },
                    "rating_min_hz": { "type": "number" },
                    "rating_max_hz": { "type": "number" },
                    "apply_to_planner": { "type": "boolean", "description": "When using planner source, apply the winning crossover to the active room layout and live-reload if linked." }
                }
            }),
            false, false, true,
        ),
        tool_def(
            "align_subwoofers",
            "Optimize per-subwoofer delay, polarity/phase, and gain trim for maximum crossover summation and minimum bass roughness, returning exact AVR distance, DSP delay, and subwoofer plate-amp knob settings. Works on both real measurements AND the 3D Room Planner layout (source='auto' falls back to the Room Planner when no measured subwoofer exists yet).",
            json!({
                "type": "object",
                "properties": {
                    "source": { "type": "string", "enum": ["auto", "measured", "planner"], "description": "Data source: 'auto' (measured if sub present else 3D Room Planner), 'measured', or 'planner'." },
                    "position": { "description": "Position index or name when using measured data (default latest)." },
                    "crossover_hz": { "type": "number", "description": "Crossover frequency in Hz (default 80)." },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "apply_virtual_crossover": { "type": "boolean", "description": "Apply virtual LR4 crossover before aligning (default true when crossover_hz active)." },
                    "bass_shelf_db": { "type": "number" },
                    "rating_min_hz": { "type": "number" },
                    "rating_max_hz": { "type": "number" },
                    "save_to_position": { "type": "boolean", "description": "Save optimal sub tunes into the measured position's manual_subs." },
                    "apply_to_planner": { "type": "boolean", "description": "When using planner source, apply alignment/crossover settings to the active room layout and live-reload if linked." }
                }
            }),
            false, false, true,
        ),
        tool_def(
            "analyze_bass_breakdown",
            "Analyze per-speaker/subwoofer coherent bass contribution, power sum vs coherent sum interference, worst cancellations, and leave-one-out impact (Helps/Hurts/Neutral) for either a measured position or the active 3D room planner layout.",
            json!({
                "type": "object",
                "properties": {
                    "source": { "type": "string", "enum": ["measured", "planner"], "description": "Source data (default measured)." },
                    "position": { "description": "Measured position index or name (when source='measured')." },
                    "use_aligned": { "type": "boolean", "description": "Use aligned sub settings (default true)." },
                    "crossover_hz": { "type": ["number", "null"] },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "overrides": {
                        "type": "array",
                        "description": "Per-component what-if overrides [{index, enabled, gain_db, delay_ms, invert}].",
                        "items": {
                            "type": "object",
                            "properties": {
                                "index": { "type": "integer", "minimum": 0 },
                                "enabled": { "type": "boolean" },
                                "gain_db": { "type": "number" },
                                "delay_ms": { "type": "number" },
                                "invert": { "type": "boolean" }
                            }
                        }
                    },
                    "curve_points": { "type": "integer", "minimum": 16, "maximum": 120 }
                }
            }),
            true, false, true,
        ),
        tool_def(
            "fit_room_from_measurement",
            "Fit the modal acoustic room model to real measured bass curves (returning fitted RT60, correlation r, RMS error), optionally apply the measured RoomCalibration to the active 3D Room Planner layout, and optionally compute a next-move bass map for a speaker/sub.",
            json!({
                "type": "object",
                "properties": {
                    "position": { "description": "Measured position index or name (default latest)." },
                    "geometry": { "type": "object", "description": "Optional room Geometry override (defaults to take/session geometry or active planner layout)." },
                    "band_min_hz": { "type": "number" },
                    "band_max_hz": { "type": "number" },
                    "apply_to_planner": { "type": "boolean", "description": "Apply fitted RoomCalibration directly to the active Room Planner layout." },
                    "suggest_move_channel": { "type": "integer", "minimum": 0, "description": "Compute next-move bass map for this speaker/sub channel." },
                    "mirror_channel": { "type": "integer", "minimum": 0, "description": "Optional mirror partner channel moved symmetrically." },
                    "crossover_hz": { "type": "number" },
                    "eq_plan": { "type": "string", "enum": ["none", "cut_only", "full"] },
                    "step_m": { "type": "number" },
                    "include_sim_vs_measured": { "type": "boolean", "description": "Include quantitative simulation-vs-measured comparison metrics and config mismatch diagnostics (default true)." }
                }
            }),
            false, false, true,
        ),
    ]
}

fn eq_schemas() -> Vec<Value> {
    vec![
        tool_def(
            "solve_eq",
            "Synthesize Room EQ filters from a measured position or active 3D room layout using Auto PEQ (FDW + spatial guard), Multi-Sub MSO, Mixed-Phase FIR+IIR, or MIMO Active Room Treatment (ART / CABS). Stores the result for evaluation, audition, and DSP export.",
            json!({
                "type": "object",
                "properties": {
                    "source": { "type": "string", "enum": ["measured", "planner"], "description": "Input source (default measured)." },
                    "position": { "description": "Measured position index or name (when source='measured')." },
                    "mode": { "type": "string", "enum": ["auto_peq", "mso", "mimo_art", "mixed_phase"], "description": "EQ algorithm (default auto_peq)." },
                    "scope": { "type": "string", "enum": ["bass_only", "bass_and_tilt", "full_range"], "description": "Correction range relative to Schroeder f_S (default bass_only)." },
                    "aggression": { "type": "string", "enum": ["cut_only", "balanced", "full"], "description": "Boost/cut envelope (default balanced)." },
                    "spatial_mode": { "type": "string", "enum": ["center_seat", "multi_seat_power", "capz_spatial_guard"] },
                    "crossover_hz": { "type": ["number", "null"] },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "bass_shelf_db": { "type": "number", "description": "Harman target bass shelf in dB (default 4.0)." },
                    "tilt_db_per_oct": { "type": "number" },
                    "schroeder_hz": { "type": "number", "description": "Manual upper modal EQ frequency ceiling Hz (disables auto_schroeder)." },
                    "max_eq_hz": { "type": "number", "description": "Alias for schroeder_hz." },
                    "auto_schroeder": { "type": "boolean" },
                    "fdw_cycles": { "type": "number" },
                    "smoothing_oct": { "type": "number" },
                    "subsonic_hpf_hz": { "type": "number" },
                    "max_filters": { "type": "integer", "minimum": 1, "maximum": 24 },
                    "peq_point_limit": { "type": "integer", "minimum": 1, "maximum": 16, "description": "Strict limited PEQ point budget for hardware with fixed band counts (e.g. 3 for a subwoofer plate amp, 5-10 for an AVR or hardware DSP)." },
                    "max_q": { "type": "number" },
                    "art_ceiling_hz": { "type": "number", "description": "Upper frequency for MIMO ART active cancellation (80-250 Hz)." },
                    "art_decay_strength": { "type": "number" },
                    "art_headroom_db": { "type": "number" },
                    "fir_taps": { "type": "integer", "minimum": 1024, "maximum": 32768 },
                    "art_excluded_channels": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                    "sample_rate": { "type": "number" },
                    "curve_points": { "type": "integer", "minimum": 16, "maximum": 240 },
                    "include_png": { "type": "boolean", "description": "Attach a rendered Before/After/Target EQ response PNG chart image block (default false)." },
                    "width_px": { "type": "integer", "minimum": 320, "maximum": 2000, "description": "Optional PNG width in pixels (default 760)." },
                    "theme": { "type": "string", "enum": ["light", "dark"], "description": "Color theme for optional PNG output (default 'light')." }
                }
            }),
            false, false, true,
        ),
        tool_def(
            "modify_and_evaluate_eq",
            "Manually edit shared filters, per-channel filters/delay/gain/polarity/phase, or bypass filters on the active solved EQ and immediately re-evaluate exact before/after magnitude, ringing, group delay, and headroom.",
            json!({
                "type": "object",
                "properties": {
                    "shared_filters": { "type": "array", "description": "Replacement shared filter list [{kind, freq_hz, gain_db, q, enabled}]." },
                    "channel_updates": {
                        "type": "array",
                        "description": "Per-channel updates [{channel, delay_ms?, gain_db?, invert?, phase_deg?, filters?}].",
                        "items": { "type": "object" }
                    },
                    "bypass_all_filters": { "type": "boolean" },
                    "clear_mimo_fir": { "type": "boolean" },
                    "bass_shelf_db": { "type": "number" },
                    "scope": { "type": "string", "enum": ["bass_only", "bass_and_tilt", "full_range"] },
                    "smoothing_oct": { "type": "number" },
                    "curve_points": { "type": "integer", "minimum": 16, "maximum": 240 }
                }
            }),
            false, false, true,
        ),
        tool_def(
            "export_eq",
            "Export the currently solved EQ/FIR/MIMO ART result to PipeWire filter-chain (.conf + convolver WAVs + optional combine-stream), CamillaDSP YAML, EqualizerAPO, miniDSP biquads, REW Generic PEQ, 32-bit float FIR WAV, or ASCII PEQ summary.",
            json!({
                "type": "object",
                "properties": {
                    "format": {
                        "type": "string",
                        "enum": ["pipewire", "camilladsp", "equalizer_apo", "minidsp", "rew", "fir_wav", "peq_summary"],
                        "description": "Target DSP format (default pipewire)."
                    },
                    "output_dir": { "type": "string", "description": "Directory to write config & WAV files." },
                    "stem": { "type": "string", "description": "Filename stem (default 'sweepspot')." },
                    "filename": { "type": "string", "description": "Optional explicit PipeWire .conf filename." },
                    "write_files": { "type": "boolean", "description": "Write files to disk (defaults true if output_dir is given)." },
                    "include_content": { "type": "boolean", "description": "Include generated config text in JSON response (default true)." },
                    "crossover_hz": { "type": "number", "description": "Override LR24 crossover Hz for PipeWire IIR/Mixed-Phase export." },
                    "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                    "pipewire_options": {
                        "type": "object",
                        "description": "PipeWireExportOptions JSON (node_name, node_description, priority_session, target_object, combine_node_name, combine_sinks, dual_mono_sub, fir_dir, convolver_blocksize, input_channels, input_positions, output_positions)."
                    }
                }
            }),
            false, false, true,
        ),
    ]
}
