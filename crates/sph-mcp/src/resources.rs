//! MCP resources exposed by `sweepspot-mcp` (`sweepspot://*`).

use crate::safety::round_f64;
use crate::state::ServerState;
use serde_json::{json, Value};
use sph_audio::{list_devices, suggest_microphone};

pub fn list_resources() -> Value {
    json!({
        "resources": [
            {
                "uri": "sweepspot://status",
                "name": "Server Status",
                "description": "Active session, calibration, room layout, EQ solver state, and safety flags.",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://devices",
                "name": "Audio Devices",
                "description": "Available input/output audio devices, suggested measurement mic, and built-in demo devices.",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://session/current",
                "name": "Current Measurement Session",
                "description": "Summary of all measured positions, takes, roles, and provenance in the active .sphs session.",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://room/current",
                "name": "Current 3D Room Layout",
                "description": "Full JSON representation of the active Room Planner layout (.sphroom).",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://eq/current",
                "name": "Current Solved EQ",
                "description": "Active solved EQ configuration, metrics, per-channel DSP chains, and shared filters.",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://hardware",
                "name": "Hardware Profile",
                "description": "Active universal user hardware specification (speakers, subwoofers, DSP platform, PEQ/FIR limits, audio routing).",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://desktop",
                "name": "Desktop App Data Folder",
                "description": "Auto-detected SweepSpot GUI data folder status (planner.json, settings.json, autosave.sphs, hardware-profile.json).",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://schemas/room",
                "name": "Room Planner JSON Schemas",
                "description": "Exact JSON schemas for Footprint, Ceiling, PanelType, RoomObject, WindowSpec, Bay, WallNotch, and PlannedSpeaker.",
                "mimeType": "application/json"
            },
            {
                "uri": "sweepspot://room/preview.svg",
                "name": "Current Room Floor-Plan SVG",
                "description": "Self-contained SVG top-down floor plan of the active Room Planner layout.",
                "mimeType": "image/svg+xml"
            }
        ]
    })
}

pub fn read_resource(state: &ServerState, uri: &str) -> Result<Value, String> {
    let payload: Value = match uri {
        "sweepspot://status" => json!({
            "version": env!("CARGO_PKG_VERSION"),
            "demo_only": state.config.demo_only,
            "data_dir": state.config.data_dir,
            "session_path": state.session_path,
            "position_count": state.session.positions.len(),
            "take_count": state.session.take_count(),
            "calibration": state.active_calibration().map(|c| json!({
                "source_name": c.source_name,
                "serial": c.serial,
                "sens_factor_db": c.sens_factor_db,
                "analog_gain_db": c.analog_gain_db,
                "points": c.points.len(),
                "summary": c.summary(),
                "path": state.calibration_path,
            })),
            "room": {
                "path": state.layout_path,
                "width_m": state.layout.room.width,
                "length_m": state.layout.room.length,
                "height_m": state.layout.room.height,
                "speakers": state.layout.speakers.len(),
                "objects": state.layout.objects.len(),
                "calibrated_from_measurement": state.layout.calibration.as_ref().is_some_and(|c| c.is_active()),
            },
            "hardware": state.hardware.as_ref().map(|h| json!({
                "name": h.name,
                "dsp_target": h.dsp_target,
                "peq_band_limit": h.peq_band_limit,
                "supports_fir": h.supports_fir,
                "supports_mimo": h.supports_mimo,
                "speakers": h.speakers.len(),
                "path": state.hardware_path,
            })),
            "desktop_data_dir": crate::tools::desktop_sync::resolve_desktop_data_dir(state, None),
            "eq_loaded": state.last_eq_result.is_some(),
            "audition_active": state.audition.is_some(),
        }),
        "sweepspot://devices" => {
            let inputs = list_devices(true);
            let outputs = list_devices(false);
            let suggested = suggest_microphone(&inputs).and_then(|i| inputs.get(i)).map(|d| d.id.clone());
            json!({
                "suggested_microphone_id": suggested,
                "inputs": inputs.iter().map(|d| json!({
                    "id": d.id, "name": d.name, "channels": d.channels,
                    "sample_rate": d.sample_rate, "is_default": d.is_default, "is_demo": d.is_demo()
                })).collect::<Vec<_>>(),
                "outputs": outputs.iter().map(|d| json!({
                    "id": d.id, "name": d.name, "channels": d.channels,
                    "sample_rate": d.sample_rate, "is_default": d.is_default, "is_demo": d.is_demo()
                })).collect::<Vec<_>>(),
            })
        }
        "sweepspot://session/current" => json!({
            "session_path": state.session_path,
            "next_position": state.session.next_position,
            "calibration": state.active_calibration().map(|c| c.summary()),
            "has_geometry": state.session.geometry.is_some(),
            "positions": state.session.positions.iter().enumerate().map(|(i, p)| json!({
                "index": i,
                "name": p.name,
                "note": p.note,
                "hidden": p.hidden,
                "sub_align_manual": p.sub_align_manual,
                "take_count": p.takes.len(),
                "points": p.takes.iter().map(|t| t.point).collect::<Vec<_>>(),
                "channels": p.takes.first().map(|t| t.measurement.speakers.iter().map(|s| s.channel).collect::<Vec<_>>()).unwrap_or_default(),
            })).collect::<Vec<_>>(),
        }),
        "sweepspot://room/current" => json!({
            "path": state.layout_path,
            "layout": state.layout,
        }),
        "sweepspot://eq/current" => match &state.last_eq_result {
            Some(res) => json!({
                "source_name": state.last_eq_input.as_ref().map(|i| &i.source_name),
                "mode": res.config.mode.label(),
                "config": res.config,
                "metrics": {
                    "roughness_before_db": round_f64(res.metrics.roughness_before_db, 2),
                    "roughness_after_db": round_f64(res.metrics.roughness_after_db, 2),
                    "msv_before_db": res.metrics.msv_before_db.and_then(|v| round_f64(v, 2)),
                    "msv_after_db": res.metrics.msv_after_db.and_then(|v| round_f64(v, 2)),
                    "preamp_db": round_f64(res.metrics.preamp_db, 2),
                    "active_filter_count": res.metrics.active_filter_count,
                    "fir_taps": res.metrics.fir_taps,
                    "schroeder_hz": round_f64(res.metrics.schroeder_hz, 1),
                    "notes": res.metrics.notes,
                },
                "shared_filters": res.shared_filters,
                "channels": res.channels,
                "has_mimo_fir": res.mimo_fir.is_some(),
            }),
            None => json!({ "loaded": false, "message": "No EQ solved yet. Call solve_eq first." }),
        },
        "sweepspot://hardware" => json!({
            "loaded": state.hardware.is_some(),
            "path": state.hardware_path,
            "profile": state.hardware,
        }),
        "sweepspot://desktop" => crate::tools::desktop_sync::inspect_desktop_state(state, None),
        "sweepspot://schemas/room" => crate::tools::planner_schemas_doc::room_schemas_document(),
        "sweepspot://room/preview.svg" => {
            let svg = crate::tools::planner_preview::render_room_svg_string(&state.layout, &Default::default());
            return Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "image/svg+xml",
                    "text": svg
                }]
            }));
        }
        _ => return Err(format!("unknown resource URI: {uri}")),
    };

    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": "application/json",
            "text": text
        }]
    }))
}
