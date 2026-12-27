//! Tools for `.sphs` session management and simulated demo room control.

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_f64, opt_str, opt_usize, parse_sub_tune, req_str};
use crate::tools::live_reload::{attach_live_reload, maybe_live_reload_file};
use serde_json::{json, Value};
use sph_audio::{demo, DEMO_ID};
use sph_core::live_reload::LiveFileKind;
use sph_core::room::Geometry;
use sph_core::session_file::{self, SessionFile};
use std::path::PathBuf;

pub fn session_manage(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").unwrap_or("summary").to_ascii_lowercase();
    match action.as_str() {
        "summary" => Ok(summarize_session(state)),
        "new" => {
            state.session = SessionFile::new(Vec::new(), 1, state.active_calibration().cloned(), None);
            state.session_path = opt_str(args, "path").map(PathBuf::from);
            if state.session_path.is_some() {
                state.autosave_session()?;
            }
            Ok(json!({ "created": true, "session": summarize_session(state) }))
        }
        "open" => {
            let path = PathBuf::from(req_str(args, "path")?);
            let loaded = session_file::load(&path)
                .map_err(|e| format!("failed to open session '{}': {e}", path.display()))?;
            if let Some(ref cal) = loaded.calibration {
                if state.calibration.is_none() || opt_bool(args, "use_session_calibration", true) {
                    state.calibration = Some(cal.clone());
                    state.calibration_path = None;
                }
            }
            state.session = loaded;
            state.session_path = Some(path.clone());
            let live = maybe_live_reload_file(state, args, &path, LiveFileKind::Session, true)?;
            Ok(attach_live_reload(summarize_session(state), live))
        }
        "save" => {
            let path = match opt_str(args, "path") {
                Some(p) => PathBuf::from(p),
                None => state
                    .session_path
                    .clone()
                    .ok_or("no session path bound yet; pass 'path' (e.g. session.sphs)")?,
            };
            state.session.saved_unix = session_file::Provenance::now();
            state.session.calibration = state.active_calibration().cloned();
            session_file::save(&path, &state.session)
                .map_err(|e| format!("failed to save session '{}': {e}", path.display()))?;
            state.session_path = Some(path.clone());
            let live = maybe_live_reload_file(state, args, &path, LiveFileKind::Session, true)?;
            Ok(attach_live_reload(
                json!({
                    "saved": true,
                    "path": path,
                    "position_count": state.session.positions.len(),
                    "take_count": state.session.take_count(),
                }),
                live,
            ))
        }
        "rename_position" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let new_name = req_str(args, "name")?.to_string();
            state.position_mut(idx)?.name = new_name.clone();
            state.autosave_session()?;
            Ok(json!({ "position_index": idx, "name": new_name }))
        }
        "set_note" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let note = args.get("note").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(ch) = opt_usize(args, "speaker_channel") {
                state.position_mut(idx)?.speaker_notes.insert(ch, note.clone());
            } else {
                state.position_mut(idx)?.note = note.clone();
            }
            state.autosave_session()?;
            Ok(json!({ "position_index": idx, "note": note }))
        }
        "set_hidden" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let hidden = opt_bool(args, "hidden", true);
            state.position_mut(idx)?.hidden = hidden;
            state.autosave_session()?;
            Ok(json!({ "position_index": idx, "hidden": hidden }))
        }
        "delete_position" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let removed = state.session.positions.remove(idx);
            state.autosave_session()?;
            Ok(json!({ "deleted": removed.name, "remaining_positions": state.session.positions.len() }))
        }
        "delete_take" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let take_idx = opt_usize(args, "take_index").ok_or("delete_take requires 'take_index'")?;
            let pos = state.position_mut(idx)?;
            if take_idx >= pos.takes.len() {
                return Err(format!("take_index {take_idx} out of range (0..{})", pos.takes.len()));
            }
            pos.takes.remove(take_idx);
            let remaining = pos.takes.len();
            state.autosave_session()?;
            Ok(json!({ "position_index": idx, "deleted_take_index": take_idx, "remaining_takes": remaining }))
        }
        "set_manual_subs" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let manual = opt_bool(args, "sub_align_manual", true);
            let mut tunes = state.position(idx)?.manual_subs.clone();
            if opt_bool(args, "clear_existing", false) {
                tunes.clear();
            }
            if let Some(map) = args.get("manual_subs").and_then(Value::as_object) {
                for (k, v) in map {
                    let ch: usize = k.parse().map_err(|_| format!("invalid channel key '{k}'"))?;
                    tunes.insert(ch, parse_sub_tune(v)?);
                }
            }
            let pos = state.position_mut(idx)?;
            pos.sub_align_manual = manual;
            pos.manual_subs = tunes.clone();
            state.autosave_session()?;
            Ok(json!({
                "position_index": idx,
                "sub_align_manual": manual,
                "manual_subs": tunes,
            }))
        }
        "set_geometry" => {
            let geom_val = args.get("geometry").ok_or("set_geometry requires 'geometry' object")?;
            let geom: Geometry = serde_json::from_value(geom_val.clone())
                .map_err(|e| format!("invalid geometry: {e}"))?;
            state.session.geometry = Some(geom.clone());
            if let Some(pos_sel) = args.get("position") {
                let idx = state.resolve_position_index(Some(pos_sel))?;
                for take in &mut state.position_mut(idx)?.takes {
                    take.geometry = Some(geom.clone());
                }
            }
            state.autosave_session()?;
            Ok(json!({ "geometry_set": true, "geometry": geom }))
        }
        other => Err(format!(
            "unknown session action '{other}' (expected summary, new, open, save, rename_position, set_note, set_hidden, delete_position, delete_take, set_manual_subs, set_geometry)"
        )),
    }
}

pub fn summarize_session(state: &ServerState) -> Value {
    json!({
        "session_path": state.session_path,
        "format_version": state.session.version,
        "next_position": state.session.next_position,
        "total_positions": state.session.positions.len(),
        "total_takes": state.session.take_count(),
        "calibration": state.active_calibration().map(|c| c.summary()),
        "has_geometry": state.session.geometry.is_some(),
        "positions": state.session.positions.iter().enumerate().map(|(i, p)| json!({
            "index": i,
            "name": p.name,
            "note": p.note,
            "hidden": p.hidden,
            "sub_align_manual": p.sub_align_manual,
            "manual_subs": p.manual_subs,
            "take_count": p.takes.len(),
            "takes": p.takes.iter().enumerate().map(|(ti, t)| json!({
                "take_index": ti,
                "kind": format!("{:?}", t.kind),
                "point": t.point,
                "fs": t.measurement.fs,
                "channels": t.measurement.speakers.iter().map(|s| s.channel).collect::<Vec<_>>(),
                "roles": t.roles.iter().map(|r| r.name()).collect::<Vec<_>>(),
                "stereo_sub": format!("{:?}", t.stereo_sub),
                "stereo_sub_crossover_hz": t.stereo_sub_crossover_hz.and_then(|v| round_f64(v, 1)),
                "clock_drift_ppm": round_f64(t.measurement.clock_drift_ppm, 2),
                "repeatability_db": t.measurement.repeatability_db.and_then(|v| round_f64(v, 2)),
                "input_peak_dbfs": round_f64(t.measurement.input_peak_dbfs, 2),
                "has_geometry": t.geometry.is_some(),
                "output_name": t.provenance.output_name,
                "input_name": t.provenance.input_name,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

pub fn demo_room_control(_state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").unwrap_or("get_geometry").to_ascii_lowercase();
    match action.as_str() {
        "reset" => {
            let seed = args.get("seed").and_then(Value::as_u64).unwrap_or(0xD3E0_0001);
            demo::reset(seed);
            let out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
            Ok(json!({ "reset": true, "seed": seed, "geometry": demo::geometry_for(out_id) }))
        }
        "move_speakers" => {
            let chs: Vec<usize> = args
                .get("channels")
                .and_then(Value::as_array)
                .ok_or("move_speakers requires 'channels' array of 0-based channel indices")?
                .iter()
                .filter_map(|v| v.as_u64().map(|n| n as usize))
                .collect();
            if chs.is_empty() {
                return Err("channels array must not be empty".into());
            }
            demo::move_speakers(&chs);
            let out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
            Ok(json!({ "moved_channels": chs, "geometry": demo::geometry_for(out_id) }))
        }
        "set_mic_offset" => {
            let dx = opt_f64(args, "dx_m").unwrap_or(0.0);
            let dy = opt_f64(args, "dy_m").unwrap_or(0.0);
            demo::set_mic_offset(dx, dy);
            Ok(json!({ "dx_m": dx, "dy_m": dy }))
        }
        "set_shared_sub_muted" => {
            let muted = opt_bool(args, "muted", false);
            demo::set_shared_sub_muted(muted);
            Ok(json!({ "shared_sub_muted": muted }))
        }
        "get_geometry" => {
            let out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
            Ok(json!({ "output_id": out_id, "geometry": demo::geometry_for(out_id) }))
        }
        other => Err(format!(
            "unknown demo_room_control action '{other}' (expected reset, move_speakers, set_mic_offset, set_shared_sub_muted, get_geometry)"
        )),
    }
}
