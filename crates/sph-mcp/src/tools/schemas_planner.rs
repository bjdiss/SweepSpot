//! MCP JSON Schema definitions for 3D Room Planner and Linux PipeWire live control tools.

use crate::tools::schemas::tool_def;
use serde_json::{json, Value};

pub fn planner_and_pipewire_schemas() -> Vec<Value> {
    let mut out = vec![room_layout_schema()];
    out.extend(planner_sim_schemas());
    out.push(pipewire_schema());
    out.extend(crate::tools::schemas_extra::extra_tool_schemas());
    out
}

fn room_layout_schema() -> Value {
    let mut props = serde_json::Map::new();
    let base = json!({
        "action": {
            "type": "string",
            "enum": [
                "get", "load", "save", "set", "preset", "update_room",
                "move_speaker", "move_seat", "upsert_speaker", "remove_speaker",
                "upsert_object", "remove_object", "duplicate_object",
                "set_seat_name", "restore_stashed_speaker", "edit_polygon",
                "switch_speaker_preset", "arrange", "undo", "redo"
            ]
        },
        "path": { "type": "string", "description": "Path to .sphroom or planner.json file for load/save." },
        "sync_desktop": { "type": "boolean", "description": "Automatically pull the live room from a running SweepSpot app before editing if MCP is still on its default room (default true)." },
        "live_reload": { "type": "boolean", "description": "Live-reload the room layout in the running SweepSpot desktop app without restarting (auto-enabled once linked to the live desktop app; pass true/false to override)." },
        "switch_tab": { "type": "boolean", "description": "When live-reloading, switch the desktop app to Room Planner." },
        "data_dir": { "type": "string", "description": "Optional explicit SweepSpot desktop data folder for live_reload." },
        "wait_ms": { "type": "integer", "minimum": 0, "maximum": 15000, "description": "Max ms to wait for desktop live-reload ack." },
        "layout": { "type": "object", "description": "Full Layout JSON for action='set'." },
        "preset": { "type": "string", "enum": ["stereo", "stereo_sub", "stereo_two_subs", "surround_5_1"] },
        "room_preset": { "type": "string", "enum": ["Bedroom", "Studio", "Living room", "Home theater"] },
        "width": { "description": "Room width: meters number OR string with units (e.g. '420cm', '4.2 meters', '14 ft')." },
        "length": { "description": "Room length: meters number OR string with units (e.g. '550cm', '5.5 meters')." },
        "height": { "description": "Room ceiling height: meters number OR string with units (e.g. '236cm', '2.3 meters', '7 ft 9 in')." },
        "width_m": { "description": "Room width in meters (also accepts unit string)." },
        "length_m": { "description": "Room length in meters (also accepts unit string)." },
        "height_m": { "description": "Room ceiling height in meters (also accepts unit string)." },
        "width_cm": { "type": "number", "description": "Room width in centimeters." },
        "length_cm": { "type": "number", "description": "Room length in centimeters." },
        "height_cm": { "type": "number", "description": "Room ceiling height in centimeters." },
        "speaker": { "type": "string", "description": "Speaker selector for move_speaker (e.g. 'left', 'right', 'sub', 'sub1', 'sub2')." },
        "from_front_wall": { "description": "Absolute distance from front wall (meters or unit string like '60cm')." },
        "from_back_wall": { "description": "Absolute distance from back wall (meters or unit string)." },
        "from_left_wall": { "description": "Absolute distance from left wall (meters or unit string)." },
        "from_right_wall": { "description": "Absolute distance from right wall (meters or unit string)." },
        "away_from_front_wall": { "description": "Relative move farther from front wall (meters or string like '20cm')." },
        "toward_front_wall": { "description": "Relative move closer to front wall (meters or string like '20cm')." },
        "away_from_back_wall": { "description": "Relative move farther from back wall (meters or string like '20cm')." },
        "toward_back_wall": { "description": "Relative move closer to back wall (meters or string like '20cm')." },
        "away_from_side_wall": { "description": "Relative horizontal move inward from nearest side wall toward room centerline (meters or string like '20cm')." },
        "toward_side_wall": { "description": "Relative horizontal move closer to nearest side wall (meters or string)." },
        "away_from_nearest_wall": { "description": "Relative move inward from whichever wall is closest (meters or string like '20cm')." },
        "toward_room_center": { "description": "Relative 2D move toward the middle of the room (meters or string like '20cm')." },
        "toward_seat": { "description": "Relative move closer to listening seat/mic (meters or string)." },
        "away_from_seat": { "description": "Relative move farther from listening seat/mic (meters or string)." },
        "dx": { "description": "Signed horizontal room shift (+right/-left, meters or unit string)." },
        "dy": { "description": "Signed depth room shift (+back/-front, meters or unit string)." },
        "dz": { "description": "Signed vertical shift (+up/-down, meters or unit string)." },
        "mirror_partner": { "type": "boolean", "description": "For move_speaker, mirror the L/R partner symmetrically (default false)." }
    });
    let details = json!({
        "ceiling": { "type": "object" },
        "footprint": { "type": "object" },
        "seat": { "type": "object", "description": "{x, y, z?} in meters." },
        "seat_pinned": { "type": "boolean" },
        "seat_style": { "type": "string", "enum": ["seat", "head"] },
        "area": { "type": "integer", "minimum": 0, "maximum": 2, "description": "0=1 seat, 1=3-seat sofa, 2=5 seats." },
        "seat_weights": { "type": "array", "items": { "type": "number" } },
        "crossover_hz": { "type": "number" },
        "auto_crossover": { "type": "boolean" },
        "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
        "auto_align_subs": { "type": "boolean" },
        "sub_use_delay": { "type": "boolean" },
        "eq": { "type": "string", "enum": ["none", "cut_only", "full"] },
        "bass_shelf_db": { "type": "number" },
        "rt60_s": { "type": "number" },
        "liveliness": { "type": "string", "enum": ["bare", "furnished", "treated"] },
        "wall_construction": { "type": "string", "enum": ["standard", "concrete", "drywall", "open_timber"] },
        "floor_covering": { "type": "string", "enum": ["hard", "thin_carpet", "carpet", "carpet_on_underlay"] },
        "rating_min_hz": { "type": "number" },
        "rating_max_hz": { "type": "number" },
        "clear_calibration": { "type": "boolean" },
        "index": { "type": "integer", "minimum": 0, "description": "Speaker or object index for update/remove." },
        "role": { "type": "string", "description": "Speaker role (left, right, center, sub, surround_left, ...)." },
        "pos": { "type": "object", "description": "{x, y, z?} in meters." },
        "x": { "description": "X coordinate from left wall (meters or unit string)." },
        "y": { "description": "Y coordinate from front wall (meters or unit string)." },
        "z": { "description": "Height from floor (meters or unit string)." },
        "w": { "type": "number" },
        "d": { "type": "number" },
        "h": { "type": "number" },
        "kind": { "type": "string", "description": "Speaker kind (stand_mount/tower) OR object kind (bed, desk, cabinet, door, rug, sofa, soffit, panel5, panel10, panel15, window, tv_console, tv, opening, dining_table, chair, bookshelf, wall)." },
        "cabinet_m": { "type": "number" },
        "cabinet_w_m": { "type": "number" },
        "cabinet_h_m": { "type": "number" },
        "woofer_z": { "type": "number" },
        "toe_deg": { "type": ["number", "null"] },
        "tilt_deg": { "type": ["number", "null"] },
        "sub_facing": { "type": "string", "enum": ["left", "right", "front", "back"] },
        "sub_tune": { "type": "object" },
        "pinned": { "type": "boolean" },
        "disabled": { "type": "boolean" },
        "open": { "type": "boolean" },
        "bottom": { "type": "number" },
        "air_gap": { "type": "number" },
        "angle_deg": { "type": "number" },
        "mount": { "type": "string", "enum": ["wall", "ceiling", "ceiling_corner"] },
        "object": { "type": "object", "description": "Full RoomObject JSON." },
        "anchor": { "type": "string", "enum": ["front_wall", "front_right", "right_wall", "back_right", "back_wall", "back_left", "left_wall", "front_left"] }
    });
    if let Value::Object(m) = base {
        props.extend(m);
    }
    if let Value::Object(m) = details {
        props.extend(m);
    }
    props.extend(crate::tools::schemas_extra::extra_room_layout_properties());
    tool_def(
        "room_layout_manage",
        "Load/save .sphroom or planner.json layouts, inspect/replace full Layout JSON, load presets, edit room dimensions (accepts meters or unit strings like '236cm', '2.3 meters', '7 ft 9 in'), move speakers/seat by absolute wall distance or relative direction ('away_from_front_wall', 'away_from_side_wall', 'away_from_nearest_wall', 'toward_room_center', 'toward_seat') with geometric distance/delay expectations for acoustic confirmation, upsert/remove speakers and furniture/treatment objects, or re-arrange facing a wall/corner. Auto-hands over the live room from a running SweepSpot window and live-reloads edits straight back to the GUI.",
        json!({
            "type": "object",
            "properties": props,
            "required": ["action"]
        }),
        false,
        false,
        false,
    )
}

fn planner_sim_schemas() -> Vec<Value> {
    vec![
        tool_def(
            "analyze_room_layout",
            "Simulate the active 3D room layout: modal bass response & target curve, 0-100 placement scores, standing-wave room modes, SBIR boundaries, first-order wall/floor/ceiling reflections, subwoofer alignments, actionable tips with score payoffs, and optional 3D stochastic ray-traced acoustics (RT60/EDT/C50/C80/D-R across 125-4000 Hz).",
            json!({
                "type": "object",
                "properties": {
                    "include_3d_acoustics": { "type": "boolean", "description": "Run 3D ray-traced reverb/clarity/reflection simulation (default false)." },
                    "rays": { "type": "integer", "minimum": 256, "maximum": 20000, "description": "Ray count per speaker for 3D acoustics (default 4000)." },
                    "curve_points": { "type": "integer", "minimum": 16, "maximum": 240 },
                    "layout_override": { "type": "object", "description": "Optional one-shot Layout JSON to analyze without mutating server state." }
                }
            }),
            true, false, true,
        ),
        tool_def(
            "auto_place_layout",
            "Run SweepSpot's 3D room placement optimizer to move speakers, subwoofers, seat, and/or acoustic wall panels while respecting pinned items, furniture obstacles, distance locks, and usable-room rules. Returns exact move instructions and before/after score deltas.",
            json!({
                "type": "object",
                "properties": {
                    "move_speakers": { "type": "boolean", "description": "Allow moving main speakers (default true)." },
                    "move_subs": { "type": "boolean", "description": "Allow moving subwoofers (default true)." },
                    "move_seat": { "type": "boolean", "description": "Allow moving listening seat (default true)." },
                    "place_panels": { "type": "boolean", "description": "Allow moving unpinned wall absorber panels to treat reflections (default true)." },
                    "respect_pins": { "type": "boolean", "description": "Respect pinned flags on seat/speakers/panels (default true)." },
                    "keep_lr_distance": { "type": "boolean" },
                    "keep_head_distance": { "type": "boolean" },
                    "use_spacing_rules": { "type": "boolean", "description": "Apply ergonomic spacing rules (default true)." },
                    "usable_room_rules": { "type": "boolean", "description": "Apply usable-room walkway/furniture rules (default true)." },
                    "spacing_rules": { "type": "object" },
                    "apply": { "type": "boolean", "description": "Apply optimized layout to active server state (default true)." }
                }
            }),
            false, false, false,
        ),
        tool_def(
            "evaluate_candidate_positions",
            "Batch-evaluate specific real-world candidate (x, y, z?) coordinates for an existing speaker, a new speaker/subwoofer, or the listening seat on the active room layout, ranking them by predicted score, bass roughness, sub alignment, and obstacle clearance.",
            json!({
                "type": "object",
                "properties": {
                    "target": { "type": "string", "enum": ["speaker", "new_speaker", "seat"], "description": "What to place at each candidate (default speaker)." },
                    "speaker_index": { "type": "integer", "minimum": 0, "description": "Required when target='speaker'." },
                    "mirror_pair": { "type": "boolean", "description": "Also mirror L/R partner symmetrically about seat (default false)." },
                    "add_role": { "type": "string", "description": "Role for target='new_speaker' (default sub)." },
                    "candidates": {
                        "type": "array",
                        "description": "List of candidate coordinates [{x, y, z?, label?}].",
                        "items": {
                            "type": "object",
                            "properties": {
                                "x": { "type": "number" },
                                "y": { "type": "number" },
                                "z": { "type": "number" },
                                "label": { "type": "string" }
                            },
                            "required": ["x", "y"]
                        }
                    },
                    "apply_best": { "type": "boolean", "description": "Apply highest-scoring candidate to active room layout (default false)." }
                },
                "required": ["candidates"]
            }),
            false, false, true,
        ),
        tool_def(
            "compute_room_heatmap",
            "Compute a 2D spatial heatmap over the room floor (view='top') or vertical cross-section (view='side') for seat quality, speaker/sub placement quality, standing-wave pressure at freq_hz, or 3D clarity C50, and return the best valid spot and top distinct high-scoring spots.",
            json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["seat", "speaker", "frequency", "clarity"], "description": "Heatmap type (default seat)." },
                    "view": { "type": "string", "enum": ["top", "side"], "description": "Slice orientation: horizontal floor plan ('top', default) or vertical cross-section ('side')." },
                    "axis": { "type": "string", "enum": ["x", "y"], "description": "Fixed axis for view='side': 'x' cuts along room length at x=slice_pos_m (default), 'y' cuts across room width at y=slice_pos_m." },
                    "slice_pos_m": { "type": ["number", "string"], "description": "Cut coordinate along axis for view='side' (meters or unit string; alias: 'slice_pos')." },
                    "speaker_index": { "type": "integer", "minimum": 0, "description": "Required for kind='speaker'." },
                    "mirror": { "type": "boolean", "description": "Move mirror partner symmetrically for kind='speaker'." },
                    "freq_hz": { "type": "number", "description": "Standing-wave frequency in Hz for kind='frequency' (default 45)." },
                    "slice_z_m": { "type": "number", "description": "Optional horizontal cutting plane height in meters." },
                    "cells_per_m": { "type": "number", "description": "Grid resolution in cells/meter (1-8, default 3)." },
                    "top_spots": { "type": "integer", "minimum": 1, "maximum": 20, "description": "Number of distinct top spots to return (default 5)." },
                    "include_grid": { "type": "boolean", "description": "Include full row-major grid values array (default false)." },
                    "include_png": { "type": "boolean", "description": "Attach a rendered turbo-colormap PNG image block with colorbar and best-spot crosshair (default false)." },
                    "width_px": { "type": "integer", "minimum": 320, "maximum": 2000, "description": "Optional PNG width in pixels (default 640)." },
                    "theme": { "type": "string", "enum": ["light", "dark"], "description": "Color theme for optional PNG output (default 'light')." }
                }
            }),
            true, false, true,
        ),
        tool_def(
            "apply_planner_tip",
            "Preview or apply a one-click actionable fix from analyze_room_layout's tips list (e.g. add reflection panel, pull seat off wall, add second sub), returning exact before/after score delta.",
            json!({
                "type": "object",
                "properties": {
                    "tip_index": { "type": "integer", "minimum": 0, "description": "Tip index from analyze_room_layout." },
                    "apply": { "type": "boolean", "description": "Apply fix to active room layout (default true; false for dry-run preview)." }
                },
                "required": ["tip_index"]
            }),
            false, false, false,
        ),
    ]
}

fn pipewire_schema() -> Value {
    tool_def(
        "pipewire_control",
            "Linux PipeWire live DSP control: list sinks/sources/filter-chains (pw-dump), inspect filter-chain node parameters, update parameters live via pw-cli set-param (validated safe ranges), toggle live EQ A/B bypass (preserving crossover/delay), check/fix hardware gain staging (100% on DACs/bridges), and safely deploy .conf files with automatic backup.",
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list_sinks_and_sources", "inspect_filter_node", "set_params", "toggle_eq_bypass", "check_gain_staging", "fix_gain_staging", "deploy_config"]
                    },
                    "node_name": { "type": "string", "description": "PipeWire filter-chain node.name for inspect/set_params/toggle_eq_bypass." },
                    "params": { "type": "object", "description": "Map of 'filterNode:Param' -> float value for set_params." },
                    "bypass": { "type": "boolean", "description": "True to bypass EQ gains live, false to restore saved gains (for toggle_eq_bypass)." },
                    "master_node": { "type": "string", "description": "Master virtual sink node.name for gain staging." },
                    "internal_nodes": { "type": "array", "items": { "type": "string" }, "description": "Internal bridge & physical DAC node.names that must sit at 100%." },
                    "master_volume_pct": { "type": "number", "description": "Target master sink volume % for fix_gain_staging (default 70)." },
                    "conf_path": { "type": "string", "description": "Exported .conf file path to install for deploy_config." },
                    "target_dir": { "type": "string", "description": "Destination dir (default ~/.config/pipewire/pipewire.conf.d)." },
                    "filename": { "type": "string", "description": "Optional target filename." },
                    "restart_pipewire": { "type": "boolean", "description": "Restart PipeWire/WirePlumber after deploy_config (default false)." }
                },
                "required": ["action"]
            }),
        false, false, false,
    )
}
