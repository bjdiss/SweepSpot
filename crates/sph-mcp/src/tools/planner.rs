//! 3D Room Planner layout CRUD, presets, speakers, furniture, treatment, undo/redo, and `.sphroom` I/O.

use crate::state::ServerState;
use crate::tools::helpers::{
    opt_bool, opt_f64, opt_length_m, opt_str, opt_usize, parse_crossover_mode, parse_eq_plan, parse_point3,
    parse_rating_limits, req_str,
};
use crate::tools::live_reload::{
    attach_live_reload, ensure_desktop_layout_handover, maybe_live_reload_file, sync_modified_layout_to_desktop,
};
use crate::tools::{planner_geometry, planner_items, planner_moves, planner_polygon};
use serde_json::{json, Value};
use sph_core::floor_covering::FloorCovering;
use sph_core::layout_file::{sanitize_layout, LayoutFile};
use sph_core::live_reload::LiveFileKind;
use sph_core::planner::{Layout, LayoutPreset, Liveliness, SeatStyle, WallConstruction, ROOM_PRESETS};
use sph_core::room::RoomDims;
use std::path::PathBuf;

pub fn room_layout_manage(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").unwrap_or("get").to_ascii_lowercase();
    if !matches!(action.as_str(), "load" | "set" | "preset" | "undo" | "redo") {
        ensure_desktop_layout_handover(state, args);
    }
    match action.as_str() {
        "get" => Ok(layout_response(state)),
        "load" => {
            let path = PathBuf::from(req_str(args, "path")?);
            let layout = LayoutFile::load(&path)
                .map_err(|e| format!("failed to load room layout '{}': {e}", path.display()))?;
            if layout != state.layout {
                state.push_layout_undo();
            }
            state.layout = layout;
            state.layout_path = Some(path.clone());
            state.layout_modified_since_desktop_sync = false;
            let live = maybe_live_reload_file(state, args, &path, LiveFileKind::Layout, true)?;
            Ok(attach_live_reload(layout_response(state), live))
        }
        "save" => {
            let path = match opt_str(args, "path") {
                Some(p) => PathBuf::from(p),
                None => state
                    .layout_path
                    .clone()
                    .ok_or("no layout path bound yet; pass 'path' (e.g. room.sphroom)")?,
            };
            sanitize_layout(&mut state.layout);
            LayoutFile::new(state.layout.clone())
                .save(&path)
                .map_err(|e| format!("failed to save room layout '{}': {e}", path.display()))?;
            state.layout_path = Some(path.clone());
            let live = maybe_live_reload_file(state, args, &path, LiveFileKind::Layout, true)?;
            Ok(attach_live_reload(json!({ "saved": true, "path": path }), live))
        }
        "undo" => {
            let undone = state.undo_layout();
            let live = if undone { sync_modified_layout_to_desktop(state, args)? } else { None };
            let mut out = layout_response(state);
            out["undone"] = json!(undone);
            Ok(attach_live_reload(out, live))
        }
        "redo" => {
            let redone = state.redo_layout();
            let live = if redone { sync_modified_layout_to_desktop(state, args)? } else { None };
            let mut out = layout_response(state);
            out["redone"] = json!(redone);
            Ok(attach_live_reload(out, live))
        }
        "set" => mutate_and_sync(state, args, |state| {
            let lv = args.get("layout").ok_or("set requires 'layout' object")?;
            let mut layout: Layout = serde_json::from_value(lv.clone()).map_err(|e| format!("invalid layout: {e}"))?;
            let warnings = planner_geometry::sanitize_and_diff(&mut layout);
            state.layout = layout;
            Ok(with_clamp_warnings(layout_response(state), warnings))
        }),
        "preset" => mutate_and_sync(state, args, |state| apply_preset(state, args)),
        "update_room" => mutate_and_sync(state, args, |state| update_room_fields(state, args)),
        "move_speaker" => mutate_and_sync(state, args, |state| planner_moves::move_speaker(state, args)),
        "move_seat" => mutate_and_sync(state, args, |state| planner_moves::move_seat(state, args)),
        "upsert_speaker" => mutate_and_sync(state, args, |state| planner_items::upsert_speaker_full(state, args)),
        "remove_speaker" => mutate_and_sync(state, args, |state| {
            let idx = opt_usize(args, "index").ok_or("remove_speaker requires integer 'index'")?;
            if idx >= state.layout.speakers.len() {
                return Err(format!("speaker index {idx} out of range (0..{})", state.layout.speakers.len()));
            }
            state.layout.speakers.remove(idx);
            let warnings = planner_geometry::sanitize_and_diff(&mut state.layout);
            Ok(with_clamp_warnings(layout_response(state), warnings))
        }),
        "upsert_object" => mutate_and_sync(state, args, |state| planner_items::upsert_object_full(state, args)),
        "remove_object" => mutate_and_sync(state, args, |state| {
            let idx = opt_usize(args, "index").ok_or("remove_object requires integer 'index'")?;
            if idx >= state.layout.objects.len() {
                return Err(format!("object index {idx} out of range (0..{})", state.layout.objects.len()));
            }
            state.layout.objects.remove(idx);
            let warnings = planner_geometry::sanitize_and_diff(&mut state.layout);
            Ok(with_clamp_warnings(layout_response(state), warnings))
        }),
        "duplicate_object" => mutate_and_sync(state, args, |state| planner_items::duplicate_object(state, args)),
        "set_seat_name" => mutate_and_sync(state, args, |state| planner_items::set_seat_name(state, args)),
        "restore_stashed_speaker" => {
            mutate_and_sync(state, args, |state| planner_items::restore_stashed_speaker(state, args))
        }
        "edit_polygon" => {
            let op = opt_str(args, "op").unwrap_or("inspect").trim().to_ascii_lowercase();
            if op == "inspect" {
                ensure_desktop_layout_handover(state, args);
                planner_polygon::edit_polygon(state, args)
            } else {
                mutate_and_sync(state, args, |s| planner_polygon::edit_polygon(s, args))
            }
        }
        "switch_speaker_preset" => mutate_and_sync(state, args, |s| planner_polygon::switch_speaker_preset(s, args)),
        "arrange" => mutate_and_sync(state, args, |state| {
            let anchor = planner_geometry::parse_anchor(req_str(args, "anchor")?)?;
            state.layout = state.layout.arrange(anchor);
            let warnings = planner_geometry::sanitize_and_diff(&mut state.layout);
            Ok(with_clamp_warnings(layout_response(state), warnings))
        }),
        other => Err(format!(
            "unknown room_layout_manage action '{other}' (expected get, load, save, set, preset, update_room, move_speaker, move_seat, upsert_speaker, remove_speaker, upsert_object, remove_object, duplicate_object, set_seat_name, restore_stashed_speaker, edit_polygon, switch_speaker_preset, arrange, undo, redo)"
        )),
    }
}

fn mutate_and_sync(
    state: &mut ServerState,
    args: &Value,
    f: impl FnOnce(&mut ServerState) -> Result<Value, String>,
) -> Result<Value, String> {
    let prev = state.layout.clone();
    let mut out = match f(state) {
        Ok(v) => v,
        Err(e) => {
            state.layout = prev;
            return Err(e);
        }
    };
    let changed = state.layout != prev;
    if changed {
        let after = std::mem::replace(&mut state.layout, prev);
        state.push_layout_undo();
        state.layout = after;
        if let Some(obj) = out.as_object_mut() {
            if obj.contains_key("undo_depth") {
                obj.insert("undo_depth".into(), json!(state.layout_undo.len()));
            }
            if obj.contains_key("redo_depth") {
                obj.insert("redo_depth".into(), json!(state.layout_redo.len()));
            }
        }
    }
    let live = sync_modified_layout_to_desktop(state, args)?;
    Ok(attach_live_reload(out, live))
}

fn with_clamp_warnings(mut val: Value, warnings: Vec<String>) -> Value {
    val["clamp_warnings"] = json!(warnings);
    val
}

fn layout_response(state: &ServerState) -> Value {
    json!({
        "path": state.layout_path,
        "layout": state.layout,
        "undo_depth": state.layout_undo.len(),
        "redo_depth": state.layout_redo.len(),
        "summary": {
            "width_m": state.layout.room.width,
            "length_m": state.layout.room.length,
            "height_m": state.layout.room.height,
            "volume_m3": state.layout.room.volume(),
            "speaker_count": state.layout.speakers.len(),
            "object_count": state.layout.objects.len(),
            "calibrated_from_measurement": state.layout.calibration.as_ref().is_some_and(|c| c.is_active()),
        }
    })
}

fn apply_preset(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let preset = match opt_str(args, "preset").unwrap_or("stereo_sub").to_ascii_lowercase().replace('-', "_").as_str() {
        "stereo" | "2.0" => LayoutPreset::Stereo,
        "stereo_sub" | "2.1" => LayoutPreset::StereoSub,
        "stereo_two_subs" | "stereo_dual_sub" | "2.2" => LayoutPreset::StereoTwoSubs,
        "surround_5_1" | "5.1" | "surround51" => LayoutPreset::Surround51,
        other => {
            return Err(format!(
                "unknown preset '{other}' (expected stereo, stereo_sub, stereo_two_subs, surround_5_1)"
            ))
        }
    };
    let dims = if let Some(name) = opt_str(args, "room_preset") {
        let low = name.to_ascii_lowercase();
        ROOM_PRESETS.iter().find(|(n, _)| n.to_ascii_lowercase() == low).map(|(_, d)| *d).ok_or_else(|| {
            format!("unknown room_preset '{name}' (expected Bedroom, Studio, Living room, Home theater)")
        })?
    } else {
        RoomDims::new(
            opt_length_m(args, &["width", "width_m"], Some("width_cm"))?.unwrap_or(state.layout.room.width),
            opt_length_m(args, &["length", "length_m"], Some("length_cm"))?.unwrap_or(state.layout.room.length),
            opt_length_m(args, &["height", "height_m"], Some("height_cm"))?.unwrap_or(state.layout.room.height),
        )
    };
    state.layout = Layout::preset(dims, preset);
    let warnings = planner_geometry::sanitize_and_diff(&mut state.layout);
    Ok(with_clamp_warnings(layout_response(state), warnings))
}

fn update_room_fields(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let l = &mut state.layout;
    if let Some(w) = opt_length_m(args, &["width", "width_m"], Some("width_cm"))? {
        l.room.width = w;
    }
    if let Some(len) = opt_length_m(args, &["length", "length_m"], Some("length_cm"))? {
        l.room.length = len;
    }
    if let Some(h) = opt_length_m(args, &["height", "height_m"], Some("height_cm"))? {
        l.room.height = h;
    }
    if let Some(ceil) = args.get("ceiling") {
        l.room = l.room.with_ceiling(planner_geometry::parse_ceiling(ceil)?);
    }
    if let Some(fp) = args.get("footprint") {
        let (parsed_fp, norm_bbox) = planner_geometry::parse_footprint(fp)?;
        l.room = l.room.with_footprint(parsed_fp);
        if let Some((nw, nl)) = norm_bbox {
            l.room.width = nw;
            l.room.length = nl;
        }
    }
    planner_geometry::apply_notches(&mut l.room, args)?;
    planner_geometry::apply_bays(&mut l.room, args)?;
    if let Some(seat_v) = args.get("seat") {
        l.seat = parse_point3(seat_v, l.seat.z)?;
    }
    if let Some(sn) = args.get("seat_name") {
        match sn {
            Value::Null => {
                l.set_seat_name("");
            }
            Value::String(s) => {
                l.set_seat_name(s);
            }
            _ => return Err("'seat_name' must be a string or null".into()),
        }
    }
    if let Some(pinned) = args.get("seat_pinned").and_then(Value::as_bool) {
        l.seat_pinned = pinned;
    }
    if let Some(st) = opt_str(args, "seat_style") {
        l.seat_style = match st.to_ascii_lowercase().as_str() {
            "head" => SeatStyle::Head,
            "seat" | "sofa" | "chair" => SeatStyle::Seat,
            other => return Err(format!("unknown seat_style '{other}' (expected seat or head)")),
        };
    }
    if let Some(area) = opt_usize(args, "area") {
        l.area = area.min(2) as u8;
    }
    if let Some(arr) = args.get("seat_weights").and_then(Value::as_array) {
        for (i, v) in arr.iter().take(5).enumerate() {
            if let Some(w) = v.as_f64().filter(|x| x.is_finite() && *x >= 0.0) {
                l.seat_weights[i] = w;
            }
        }
    }
    if let Some(fc) = opt_f64(args, "crossover_hz") {
        l.crossover_hz = fc;
    }
    if let Some(b) = args.get("auto_crossover").and_then(Value::as_bool) {
        l.auto_crossover = b;
    }
    if let Some(cm) = opt_str(args, "crossover_mode") {
        l.crossover_mode = parse_crossover_mode(Some(cm))?;
    }
    if let Some(b) = args.get("auto_align_subs").and_then(Value::as_bool) {
        l.auto_align_subs = b;
    }
    if let Some(b) = args.get("sub_use_delay").and_then(Value::as_bool) {
        l.sub_use_delay = b;
    }
    if let Some(eq_s) = opt_str(args, "eq") {
        l.eq = parse_eq_plan(Some(eq_s))?;
    }
    if let Some(shelf) = opt_f64(args, "bass_shelf_db") {
        l.bass_shelf_db = shelf;
    }
    if let Some(rt) = opt_f64(args, "rt60_s") {
        l.rt60_s = rt;
    } else if let Some(liv) = opt_str(args, "liveliness") {
        l.rt60_s = match liv.to_ascii_lowercase().as_str() {
            "bare" => Liveliness::Bare.rt60_s(),
            "furnished" => Liveliness::Furnished.rt60_s(),
            "treated" => Liveliness::Treated.rt60_s(),
            other => return Err(format!("unknown liveliness '{other}' (expected bare, furnished, treated)")),
        };
    }
    if let Some(wc) = opt_str(args, "wall_construction") {
        l.wall_construction = match wc.to_ascii_lowercase().replace('-', "_").as_str() {
            "standard" => WallConstruction::Standard,
            "concrete" | "brick" | "masonry" => WallConstruction::Concrete,
            "drywall" | "stud" => WallConstruction::Drywall,
            "open_timber" | "timber" | "light" => WallConstruction::OpenTimber,
            other => {
                return Err(format!(
                    "unknown wall_construction '{other}' (expected standard, concrete, drywall, open_timber)"
                ))
            }
        };
    }
    if let Some(fc) = opt_str(args, "floor_covering") {
        l.floor_covering = match fc.to_ascii_lowercase().replace('-', "_").as_str() {
            "hard" | "wood" | "tile" => FloorCovering::Hard,
            "thin_carpet" => FloorCovering::ThinCarpet,
            "carpet" => FloorCovering::Carpet,
            "carpet_on_underlay" | "plush_carpet" => FloorCovering::CarpetOnUnderlay,
            other => {
                return Err(format!(
                    "unknown floor_covering '{other}' (expected hard, thin_carpet, carpet, carpet_on_underlay)"
                ))
            }
        };
    }
    if args.get("rating_min_hz").is_some() || args.get("rating_max_hz").is_some() {
        l.rating_limits = parse_rating_limits(args)?;
    }
    if opt_bool(args, "clear_calibration", false) {
        l.calibration = None;
    }
    let warnings = planner_geometry::sanitize_and_diff(l);
    Ok(with_clamp_warnings(layout_response(state), warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;

    #[test]
    fn mcp05_upsert_speaker_and_object_parse_unit_strings_and_reject_invalid() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let sp_out = planner_items::upsert_speaker_full(
            &mut state,
            &json!({ "role": "sub", "x": "120cm", "y": "0.6m", "z": "30 cm" }),
        )
        .unwrap();
        let sp_idx = sp_out["speaker_index"].as_u64().unwrap() as usize;
        let sp = &state.layout.speakers[sp_idx];
        assert!((sp.pos.x - 1.2).abs() < 1e-3);
        assert!((sp.pos.y - 0.6).abs() < 1e-3);
        assert!((sp.pos.z - 0.3).abs() < 1e-3);

        let obj_out =
            planner_items::upsert_object_full(&mut state, &json!({ "kind": "desk", "x": "150cm", "y": "2.1 m" }))
                .unwrap();
        let obj_idx = obj_out["object_index"].as_u64().unwrap() as usize;
        let obj = &state.layout.objects[obj_idx];
        assert!((obj.x - 1.5).abs() < 1e-3);
        assert!((obj.y - 2.1).abs() < 1e-3);

        assert!(planner_items::upsert_speaker_full(&mut state, &json!({ "role": "sub", "x": "invalid" })).is_err());
        assert!(planner_items::upsert_object_full(&mut state, &json!({ "kind": "desk", "y": "bad-unit" })).is_err());
    }

    #[test]
    fn mutate_and_sync_rolls_back_on_error_and_updates_undo_redo_depth() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let before = state.layout.clone();
        let err = mutate_and_sync(&mut state, &json!({ "sync_desktop": false }), |s| {
            s.layout.room.width = 9.9;
            Err("boom".into())
        });
        assert!(err.is_err());
        assert_eq!(state.layout, before);
        assert_eq!(state.layout_undo.len(), 0);

        let res = mutate_and_sync(&mut state, &json!({ "sync_desktop": false }), |s| {
            s.layout.room.width = 5.5;
            Ok(layout_response(s))
        })
        .unwrap();
        assert_eq!(res["undo_depth"], 1);
        assert_eq!(res["redo_depth"], 0);
        assert!(state.undo_layout());
        assert_eq!(state.layout_redo.len(), 1);
        let res2 = mutate_and_sync(&mut state, &json!({ "sync_desktop": false }), |s| {
            s.layout.room.width = 6.0;
            Ok(layout_response(s))
        })
        .unwrap();
        assert_eq!(res2["undo_depth"], 1);
        assert_eq!(res2["redo_depth"], 0);
    }
}
