//! Tools for `.sphs` session management.

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_str, opt_usize, parse_sub_tune, req_str};
use crate::tools::live_reload::{attach_live_reload, maybe_live_reload_file};
use crate::tools::session_sync::sync_modified_session_to_desktop;
use serde_json::{json, Value};
use sph_core::live_reload::LiveFileKind;
use sph_core::room::Geometry;
use sph_core::session_file::{self, SessionFile};
use std::collections::BTreeSet;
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
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(json!({ "created": true, "session": summarize_session(state) }), live))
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
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(json!({ "position_index": idx, "name": new_name }), live))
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
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(json!({ "position_index": idx, "note": note }), live))
        }
        "set_hidden" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let hidden = opt_bool(args, "hidden", true);
            state.position_mut(idx)?.hidden = hidden;
            state.autosave_session()?;
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(json!({ "position_index": idx, "hidden": hidden }), live))
        }
        "batch_set_hidden" => action_batch_set_hidden(state, args),
        "delete_position" => {
            let idx = state.resolve_position_index(args.get("position"))?;
            let removed = state.session.positions.remove(idx);
            state.autosave_session()?;
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(
                json!({ "deleted": removed.name, "remaining_positions": state.session.positions.len() }),
                live,
            ))
        }
        "batch_delete_positions" => action_batch_delete_positions(state, args),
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
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(
                json!({ "position_index": idx, "deleted_take_index": take_idx, "remaining_takes": remaining }),
                live,
            ))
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
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(
                json!({
                    "position_index": idx,
                    "sub_align_manual": manual,
                    "manual_subs": tunes,
                }),
                live,
            ))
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
            let live = sync_modified_session_to_desktop(state, args, false)?;
            Ok(attach_live_reload(json!({ "geometry_set": true, "geometry": geom }), live))
        }
        other => Err(format!(
            "unknown session action '{other}' (expected summary, new, open, save, rename_position, set_note, set_hidden, batch_set_hidden, delete_position, batch_delete_positions, delete_take, set_manual_subs, set_geometry)"
        )),
    }
}

fn resolve_position_batch(state: &ServerState, args: &Value, action: &str) -> Result<Vec<usize>, String> {
    let arr = args
        .get("positions")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{action} requires 'positions' array of 0-based indices or position names"))?;
    if arr.is_empty() {
        return Err(format!("{action} requires a non-empty 'positions' array"));
    }
    let mut indices = Vec::with_capacity(arr.len());
    for selector in arr {
        indices.push(state.resolve_position_index(Some(selector))?);
    }
    let mut seen = BTreeSet::new();
    indices.retain(|idx| seen.insert(*idx));
    Ok(indices)
}

fn action_batch_set_hidden(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let mut indices = resolve_position_batch(state, args, "batch_set_hidden")?;
    indices.sort_unstable();
    let hidden = opt_bool(args, "hidden", true);
    let mut updated_names = Vec::with_capacity(indices.len());
    for &idx in &indices {
        let pos = state.position_mut(idx)?;
        pos.hidden = hidden;
        updated_names.push(pos.name.clone());
    }
    state.autosave_session()?;
    let live = sync_modified_session_to_desktop(state, args, false)?;
    Ok(attach_live_reload(
        json!({
            "hidden": hidden,
            "updated_indices": indices,
            "updated_names": updated_names,
            "count": indices.len(),
        }),
        live,
    ))
}

fn action_batch_delete_positions(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let mut indices = resolve_position_batch(state, args, "batch_delete_positions")?;
    indices.sort_unstable_by(|a, b| b.cmp(a));
    let mut deleted_names = Vec::with_capacity(indices.len());
    for &idx in &indices {
        deleted_names.push(state.session.positions.remove(idx).name);
    }
    state.autosave_session()?;
    let live = sync_modified_session_to_desktop(state, args, false)?;
    Ok(attach_live_reload(
        json!({
            "deleted_indices": indices,
            "deleted_names": deleted_names,
            "remaining_positions": state.session.positions.len(),
        }),
        live,
    ))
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

pub fn demo_room_control(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    crate::tools::demo_control::demo_room_control(state, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::session_file::PositionData;

    fn state_with_positions(names: &[&str]) -> ServerState {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let positions = names.iter().map(|n| PositionData { name: (*n).into(), ..Default::default() }).collect();
        state.session = SessionFile::new(positions, 1, None, None);
        state
    }

    #[test]
    fn batch_set_hidden_updates_deduped_selectors_and_unhides() {
        let mut state = state_with_positions(&["Alpha", "Beta", "Gamma"]);

        let out = session_manage(
            &mut state,
            &json!({
                "action": "batch_set_hidden",
                "positions": [0, "Beta", "alpha"],
                "hidden": true
            }),
        )
        .unwrap();
        assert_eq!(out["hidden"], true);
        assert_eq!(out["count"], 2);
        assert_eq!(out["updated_indices"], json!([0, 1]));
        assert_eq!(out["updated_names"], json!(["Alpha", "Beta"]));
        assert!(state.session.positions[0].hidden);
        assert!(state.session.positions[1].hidden);
        assert!(!state.session.positions[2].hidden);

        let unhide = session_manage(
            &mut state,
            &json!({
                "action": "batch_set_hidden",
                "positions": ["Alpha"],
                "hidden": false
            }),
        )
        .unwrap();
        assert_eq!(unhide["hidden"], false);
        assert_eq!(unhide["count"], 1);
        assert!(!state.session.positions[0].hidden);
        assert!(state.session.positions[1].hidden);
    }

    #[test]
    fn batch_set_hidden_is_atomic_on_invalid_or_empty_selectors() {
        let mut state = state_with_positions(&["Alpha", "Beta", "Gamma"]);

        assert!(session_manage(
            &mut state,
            &json!({
                "action": "batch_set_hidden",
                "positions": [0, "Missing"],
                "hidden": true
            }),
        )
        .is_err());
        assert!(state.session.positions.iter().all(|p| !p.hidden));

        assert!(session_manage(
            &mut state,
            &json!({
                "action": "batch_set_hidden",
                "positions": [],
                "hidden": true
            }),
        )
        .is_err());
        assert!(state.session.positions.iter().all(|p| !p.hidden));
    }

    #[test]
    fn batch_delete_positions_dedupes_and_sorts_descending() {
        let mut state = state_with_positions(&["P0", "P1", "P2", "P3"]);

        let out = session_manage(
            &mut state,
            &json!({
                "action": "batch_delete_positions",
                "positions": [0, "P2", "p0"]
            }),
        )
        .unwrap();
        assert_eq!(out["deleted_indices"], json!([2, 0]));
        assert_eq!(out["deleted_names"], json!(["P2", "P0"]));
        assert_eq!(out["remaining_positions"], 2);
        let remaining: Vec<&str> = state.session.positions.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(remaining, vec!["P1", "P3"]);
    }

    #[test]
    fn batch_delete_positions_is_atomic_on_invalid_or_empty_selectors() {
        let mut state = state_with_positions(&["P0", "P1", "P2"]);

        assert!(session_manage(
            &mut state,
            &json!({
                "action": "batch_delete_positions",
                "positions": [1, 99]
            }),
        )
        .is_err());
        let names: Vec<&str> = state.session.positions.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["P0", "P1", "P2"]);

        assert!(session_manage(
            &mut state,
            &json!({
                "action": "batch_delete_positions",
                "positions": []
            }),
        )
        .is_err());
        assert_eq!(state.session.positions.len(), 3);
    }
}
