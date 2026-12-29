//! Speaker, object, seat name, stash, group-edit, and panel-type MCP tool operations.

use crate::state::ServerState;
use crate::tools::helpers::{
    opt_f64, opt_length_m, opt_str, opt_usize, parse_length_m_value, parse_point3, parse_role, parse_sub_tune, req_str,
};
use crate::tools::planner_geometry::{
    parse_coupled_space, parse_facing, parse_mount, parse_object_kind, parse_wall, parse_window_spec, sanitize_and_diff,
};
pub use crate::tools::planner_panel_types::room_panel_types;
use serde_json::{json, Value};
use sph_core::object_group::shared_offset;
use sph_core::planner::{Layout, PlannedSpeaker, RoomObject, SpeakerKind};

fn parse_opt_name(args: &Value) -> Result<Option<&str>, String> {
    match args.get("name") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some("")),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err("'name' must be a string or null".into()),
    }
}

pub(crate) fn parse_opt_panel_type(v: &Value) -> Result<Option<u32>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let id = v.as_u64().ok_or("'panel_type' must be a non-negative integer id or null")?;
    if id == 0 {
        return Ok(None);
    }
    u32::try_from(id).map(Some).map_err(|_| "'panel_type' id out of range".into())
}

fn parse_opt_length(v: &Value) -> Result<Option<f64>, String> {
    if v.is_null() {
        Ok(None)
    } else {
        Ok(Some(parse_length_m_value(v)?.max(0.0)))
    }
}

pub(crate) fn parse_indices(args: &Value, key: &str) -> Result<Vec<usize>, String> {
    let arr = args.get(key).and_then(Value::as_array).ok_or_else(|| format!("'{key}' must be an array of indices"))?;
    arr.iter()
        .map(|v| v.as_u64().map(|n| n as usize).ok_or_else(|| format!("'{key}' entries must be integers")))
        .collect()
}

pub(crate) fn parse_u32_arg(args: &Value, key: &str, ctx: &str) -> Result<u32, String> {
    let n = args.get(key).and_then(Value::as_u64).ok_or_else(|| format!("{ctx} requires integer '{key}'"))?;
    u32::try_from(n).map_err(|_| format!("'{key}' out of range"))
}

fn speaker_payload(state: &ServerState, idx: usize, warnings: Vec<String>) -> Value {
    json!({
        "speaker_index": idx,
        "speaker": state.layout.speakers.get(idx),
        "display_name": state.layout.speaker_display_name(idx),
        "custom_name": state.layout.speaker_custom_name(idx),
        "speaker_count": state.layout.speakers.len(),
        "clamp_warnings": warnings,
    })
}

fn object_payload(state: &ServerState, idx: usize, warnings: Vec<String>) -> Value {
    json!({
        "object_index": idx,
        "object": state.layout.objects.get(idx),
        "display_name": state.layout.object_display_name(idx),
        "custom_name": state.layout.object_custom_name(idx),
        "object_count": state.layout.objects.len(),
        "clamp_warnings": warnings,
    })
}

pub fn upsert_speaker_full(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let idx_opt = opt_usize(args, "index");
    let mut sp = if let Some(idx) = idx_opt {
        *state
            .layout
            .speakers
            .get(idx)
            .ok_or_else(|| format!("speaker index {idx} out of range (0..{})", state.layout.speakers.len()))?
    } else {
        let role = parse_role(opt_str(args, "role").unwrap_or("sub"))?;
        PlannedSpeaker::new(role, state.layout.spot_for_new(role))
    };

    if let Some(r) = opt_str(args, "role") {
        sp.role = parse_role(r)?;
    }
    if let Some(pv) = args.get("pos") {
        sp.pos = parse_point3(pv, sp.pos.z)?;
    }
    if let Some(x) = opt_length_m(args, &["x"], None)? {
        sp.pos.x = x;
    }
    if let Some(y) = opt_length_m(args, &["y"], None)? {
        sp.pos.y = y;
    }
    if let Some(z) = opt_length_m(args, &["z"], None)? {
        sp.pos.z = z;
    }
    if let Some(b) = args.get("pinned").and_then(Value::as_bool) {
        sp.pinned = b;
    }
    if let Some(b) = args.get("disabled").and_then(Value::as_bool) {
        sp.disabled = b;
    }
    if let Some(b) = args.get("stand_disabled").and_then(Value::as_bool) {
        sp.stand_disabled = b;
    }
    if let Some(v) = args.get("stand_height_m") {
        sp.stand_height_m = parse_opt_length(v)?;
    }
    if let Some(k) = opt_str(args, "kind") {
        sp.kind = match k.to_ascii_lowercase().replace('-', "_").as_str() {
            "tower" | "floorstanding" => SpeakerKind::Tower,
            "stand_mount" | "standmount" | "bookshelf" => SpeakerKind::StandMount,
            other => return Err(format!("unknown speaker kind '{other}' (expected stand_mount or tower)")),
        };
    }
    if let Some(v) = opt_f64(args, "cabinet_m") {
        sp.cabinet_m = v.max(0.0);
    }
    if let Some(v) = args.get("cabinet_w_m") {
        sp.cabinet_w_m = parse_opt_length(v)?;
    }
    if let Some(v) = args.get("cabinet_h_m") {
        sp.cabinet_h_m = parse_opt_length(v)?;
    }
    if let Some(v) = opt_f64(args, "woofer_z") {
        sp.woofer_z = v.max(0.0);
    }
    if let Some(v) = args.get("toe_deg") {
        sp.toe_deg = v.as_f64().filter(|n| n.is_finite());
    }
    if let Some(v) = args.get("tilt_deg") {
        sp.tilt_deg = v.as_f64().filter(|n| n.is_finite());
    }
    if let Some(sf) = opt_str(args, "sub_facing") {
        sp.sub_facing = Some(parse_wall(sf)?);
    }
    if let Some(st) = args.get("sub_tune") {
        sp.sub_tune = parse_sub_tune(st)?;
    }

    let name_opt = parse_opt_name(args)?;
    let final_idx = match idx_opt {
        Some(idx) => {
            state.layout.speakers[idx] = sp;
            idx
        }
        None => {
            state.layout.speakers.push(sp);
            state.layout.speakers.len() - 1
        }
    };
    if let Some(name) = name_opt {
        state.layout.set_speaker_name(final_idx, name);
    }
    let warnings = sanitize_and_diff(&mut state.layout);
    Ok(speaker_payload(state, final_idx, warnings))
}

fn overlay_object_json(base: RoomObject, patch: &Value) -> Result<RoomObject, String> {
    let patch_map = patch.as_object().ok_or("'object' must be a JSON object")?;
    let mut merged = serde_json::to_value(base).map_err(|e| e.to_string())?.as_object().cloned().ok_or("bad object")?;
    const DEFERRED: &[&str] = &[
        "kind",
        "x",
        "y",
        "w",
        "d",
        "h",
        "bottom",
        "air_gap",
        "thickness",
        "mount",
        "panel_type",
        "facing",
        "mount_z",
        "window",
        "coupled",
        "name",
    ];
    for (k, v) in patch_map {
        if !DEFERRED.contains(&k.as_str()) {
            merged.insert(k.clone(), v.clone());
        }
    }
    let mut obj: RoomObject =
        serde_json::from_value(Value::Object(merged)).map_err(|e| format!("invalid object: {e}"))?;
    apply_object_overrides(&mut obj, patch)?;
    Ok(obj)
}

fn apply_object_overrides(obj: &mut RoomObject, args: &Value) -> Result<(), String> {
    if let Some(k) = opt_str(args, "kind") {
        obj.kind = parse_object_kind(k)?;
    }
    if let Some(v) = opt_length_m(args, &["x"], None)? {
        obj.x = v;
    }
    if let Some(v) = opt_length_m(args, &["y"], None)? {
        obj.y = v;
    }
    if let Some(v) = opt_length_m(args, &["w"], None)? {
        obj.w = v.max(0.02);
    }
    if let Some(v) = opt_length_m(args, &["d"], None)? {
        obj.d = v.max(0.02);
    }
    if let Some(v) = opt_length_m(args, &["h"], None)? {
        obj.h = v.max(0.0);
    }
    if let Some(v) = args.get("bottom") {
        obj.bottom = parse_opt_length(v)?;
    }
    if let Some(v) = args.get("air_gap") {
        obj.air_gap = parse_opt_length(v)?;
    }
    if let Some(m) = opt_str(args, "mount") {
        obj.mount = parse_mount(m)?;
    }
    if let Some(v) = args.get("thickness") {
        let t = if v.is_null() { None } else { Some(parse_length_m_value(v)?) };
        *obj = obj.with_thickness(t);
    }
    if let Some(v) = opt_f64(args, "angle_deg") {
        obj.angle_deg = v;
    }
    if let Some(b) = args.get("pinned").and_then(Value::as_bool) {
        obj.pinned = b;
    }
    if let Some(b) = args.get("disabled").and_then(Value::as_bool) {
        obj.disabled = b;
    }
    if let Some(b) = args.get("open").and_then(Value::as_bool) {
        obj.open = b;
    }
    if let Some(b) = args.get("side_wall").and_then(Value::as_bool) {
        obj.side_wall = b;
    }
    if let Some(b) = args.get("double_door").and_then(Value::as_bool) {
        obj.double_door = b;
    }
    if let Some(b) = args.get("hinge_flip").and_then(Value::as_bool) {
        obj.hinge_flip = b;
    }
    if let Some(v) = args.get("facing") {
        obj.facing = parse_facing(v)?;
    }
    if let Some(v) = args.get("mount_z") {
        obj.mount_z = parse_opt_length(v)?;
    }
    if let Some(v) = args.get("window") {
        obj.window = parse_window_spec(v, obj.window)?;
    }
    if let Some(cs) = opt_str(args, "coupled") {
        obj.coupled = parse_coupled_space(cs)?;
    }
    Ok(())
}

pub fn upsert_object_full(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let idx_opt = opt_usize(args, "index");
    let obj_patch = args.get("object");
    let mut obj = match (idx_opt, obj_patch) {
        (Some(idx), Some(patch)) => {
            let cur = *state
                .layout
                .objects
                .get(idx)
                .ok_or_else(|| format!("object index {idx} out of range (0..{})", state.layout.objects.len()))?;
            overlay_object_json(cur, patch)?
        }
        (Some(idx), None) => *state
            .layout
            .objects
            .get(idx)
            .ok_or_else(|| format!("object index {idx} out of range (0..{})", state.layout.objects.len()))?,
        (None, Some(full)) => match serde_json::from_value::<RoomObject>(full.clone()) {
            Ok(parsed) => parsed,
            Err(err) => {
                let kind_s = opt_str(full, "kind").ok_or_else(|| format!("invalid object: {err}"))?;
                overlay_object_json(state.layout.new_object(parse_object_kind(kind_s)?), full)?
            }
        },
        (None, None) => state.layout.new_object(parse_object_kind(req_str(args, "kind")?)?),
    };
    apply_object_overrides(&mut obj, args)?;

    let pt_override = args
        .get("panel_type")
        .or_else(|| obj_patch.and_then(|p| p.get("panel_type")))
        .map(parse_opt_panel_type)
        .transpose()?;
    if let Some(Some(id)) = pt_override {
        if !obj.kind.is_treatment() {
            return Err(format!("panel_type only applies to treatment objects (got {:?})", obj.kind));
        }
        if state.layout.panel_type(id).is_none() {
            return Err(format!("unknown panel_type id {id}"));
        }
    }
    let name_opt = match parse_opt_name(args)? {
        Some(n) => Some(n),
        None => obj_patch.map(parse_opt_name).transpose()?.flatten(),
    };
    let final_idx = match idx_opt {
        Some(idx) => {
            state.layout.objects[idx] = obj;
            idx
        }
        None => {
            state.layout.objects.push(obj);
            state.layout.objects.len() - 1
        }
    };
    if let Some(pt_opt) = pt_override {
        if (pt_opt.is_some() || state.layout.objects[final_idx].kind.is_treatment())
            && !state.layout.set_object_panel_type(final_idx, pt_opt)
        {
            return Err(format!("failed to assign panel_type {pt_opt:?} to object[{final_idx}]"));
        }
    }
    if let Some(name) = name_opt {
        state.layout.set_object_name(final_idx, name);
    }
    let warnings = sanitize_and_diff(&mut state.layout);
    Ok(object_payload(state, final_idx, warnings))
}

pub fn duplicate_object(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let idx = opt_usize(args, "index").ok_or("duplicate_object requires integer 'index'")?;
    let src = *state
        .layout
        .objects
        .get(idx)
        .ok_or_else(|| format!("object index {idx} out of range (0..{})", state.layout.objects.len()))?;
    let (dx_opt, dy_opt) =
        (opt_length_m(args, &["dx", "dx_m"], Some("dx_cm"))?, opt_length_m(args, &["dy", "dy_m"], Some("dy_cm"))?);
    let (dx, dy) =
        if dx_opt.is_none() && dy_opt.is_none() { (0.3, 0.3) } else { (dx_opt.unwrap_or(0.0), dy_opt.unwrap_or(0.0)) };
    let mut copy = Layout::unnamed_copy(src);
    copy.x += dx;
    copy.y += dy;
    let name_opt = parse_opt_name(args)?;
    state.layout.objects.push(copy);
    let new_idx = state.layout.objects.len() - 1;
    if let Some(name) = name_opt {
        state.layout.set_object_name(new_idx, name);
    }
    let warnings = sanitize_and_diff(&mut state.layout);
    let mut out = object_payload(state, new_idx, warnings);
    out["source_index"] = json!(idx);
    Ok(out)
}

pub fn set_seat_name(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let changed = state.layout.set_seat_name(parse_opt_name(args)?.unwrap_or(""));
    Ok(
        json!({ "seat_name": state.layout.seat_custom_name(), "display_name": state.layout.seat_display_name(), "changed": changed }),
    )
}

pub fn restore_stashed_speaker(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let idx_opt = opt_usize(args, "stash_index").or_else(|| opt_usize(args, "index"));
    if idx_opt.is_none() || opt_str(args, "action_mode") == Some("list") {
        let items: Vec<Value> = state
            .layout
            .set_aside
            .iter()
            .enumerate()
            .map(|(i, s)| json!({ "stash_index": i, "restore_index": s.index, "speaker": s.speaker }))
            .collect();
        return Ok(json!({ "stashed_count": items.len(), "set_aside": items }));
    }
    let si = idx_opt.unwrap();
    if si >= state.layout.set_aside.len() {
        return Err(format!("stash_index {si} out of range (0..{})", state.layout.set_aside.len()));
    }
    let entry = state.layout.set_aside.remove(si);
    let insert_at = entry.index.min(state.layout.speakers.len());
    state.layout.speakers.insert(insert_at, entry.speaker);
    let warnings = sanitize_and_diff(&mut state.layout);
    let mut out = speaker_payload(state, insert_at, warnings);
    out["remaining_stashed"] = json!(state.layout.set_aside.len());
    Ok(out)
}

fn apply_group_properties(state: &mut ServerState, indices: &[usize], args: &Value) -> Result<bool, String> {
    let g = state.layout.object_group(indices).ok_or("set_properties requires >= 2 distinct in-range indices")?;
    let mut changed = false;
    if let Some(gap) = opt_length_m(args, &["air_gap", "air_gap_m"], Some("air_gap_cm"))? {
        if !g.fields.air_gap {
            return Err("selected group does not support shared 'air_gap'".into());
        }
        changed |= state.layout.set_group_air_gap(indices, gap);
    }
    if let Some(pv) = args.get("panel_type") {
        let id = parse_opt_panel_type(pv)?;
        if !g.fields.panel_type {
            return Err("selected group does not support shared 'panel_type'".into());
        }
        if id.is_some_and(|pid| state.layout.panel_type(pid).is_none()) {
            return Err(format!("unknown panel_type id {}", id.unwrap()));
        }
        changed |= state.layout.set_group_panel_type(indices, id);
    }
    if let Some(t) = opt_length_m(args, &["thickness", "thickness_m"], Some("thickness_cm"))? {
        if !g.fields.thickness {
            return Err("selected group does not support shared 'thickness'".into());
        }
        changed |= state.layout.set_group_thickness(indices, t, false);
    }
    let (w, d) = (opt_length_m(args, &["w", "w_m"], Some("w_cm"))?, opt_length_m(args, &["d", "d_m"], Some("d_cm"))?);
    if w.is_some() || d.is_some() {
        if !g.fields.size {
            return Err("selected group does not support shared 'w'/'d' size".into());
        }
        changed |= state.layout.set_group_size(indices, w, d);
    }
    if let Some(h) = opt_length_m(args, &["h", "h_m"], Some("h_cm"))? {
        if !g.fields.height {
            return Err("selected group does not support shared 'h' height".into());
        }
        changed |= state.layout.set_group_height(indices, h);
    }
    for (flag, apply_fn) in [("disabled", true), ("pinned", false)] {
        if let Some(b) = args.get(flag).and_then(Value::as_bool) {
            for &i in indices {
                let slot =
                    if apply_fn { &mut state.layout.objects[i].disabled } else { &mut state.layout.objects[i].pinned };
                if *slot != b {
                    *slot = b;
                    changed = true;
                }
            }
        }
    }
    Ok(changed)
}

pub fn room_group_edit(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = req_str(args, "action")?.to_ascii_lowercase();
    if action == "arrange_grid" {
        return crate::tools::planner_polygon::arrange_ceiling_grid(state, args);
    }
    let indices = parse_indices(args, "indices")?;
    match action.as_str() {
        "inspect" => {
            let g = state.layout.object_group(&indices).ok_or("inspect requires >= 2 distinct in-range indices")?;
            let f = g.fields;
            Ok(json!({
                "title": g.title(), "count": g.count, "all_disabled": g.all_disabled,
                "fields": { "air_gap": f.air_gap, "panel_type": f.panel_type, "thickness": f.thickness,
                    "thickness_choice": f.thickness_choice, "size": f.size, "size_is_length": f.size_is_length,
                    "height": f.height, "grid": f.grid },
            }))
        }
        "move" => {
            if indices.is_empty() {
                return Err("move requires at least one object index".into());
            }
            let objs: Vec<RoomObject> = indices
                .iter()
                .map(|&i| state.layout.objects.get(i).copied().ok_or_else(|| format!("object index {i} out of range")))
                .collect::<Result<_, _>>()?;
            let dx = opt_length_m(args, &["dx", "dx_m"], Some("dx_cm"))?.unwrap_or(0.0);
            let dy = opt_length_m(args, &["dy", "dy_m"], Some("dy_cm"))?.unwrap_or(0.0);
            let (adx, ady) = shared_offset(state.layout.room, objs.iter(), dx, dy);
            let changed = adx.abs() > 1e-9 || ady.abs() > 1e-9;
            if changed {
                for &i in &indices {
                    state.layout.objects[i].x += adx;
                    state.layout.objects[i].y += ady;
                }
            }
            let warnings = sanitize_and_diff(&mut state.layout);
            Ok(json!({ "changed": changed, "applied_dx_m": adx, "applied_dy_m": ady, "clamp_warnings": warnings }))
        }
        "set_properties" => {
            let changed = apply_group_properties(state, &indices, args)?;
            Ok(
                json!({ "changed": changed, "indices": indices, "clamp_warnings": sanitize_and_diff(&mut state.layout) }),
            )
        }
        "delete" => {
            let mut sorted = indices;
            sorted.sort_unstable();
            sorted.dedup();
            for &i in &sorted {
                if i >= state.layout.objects.len() {
                    return Err(format!("object index {i} out of range"));
                }
            }
            for &i in sorted.iter().rev() {
                state.layout.objects.remove(i);
            }
            let warnings = sanitize_and_diff(&mut state.layout);
            Ok(
                json!({ "changed": !sorted.is_empty(), "deleted_indices": sorted, "object_count": state.layout.objects.len(), "clamp_warnings": warnings }),
            )
        }
        other => Err(format!(
            "unknown room_group_edit action '{other}' (expected inspect, move, set_properties, delete, arrange_grid)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::coupled_space::CoupledSpace;
    use sph_core::planner::{Drapes, Mount, ObjectKind, SetAsideSpeaker};

    fn demo() -> ServerState {
        ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap()
    }

    #[test]
    fn speaker_name_and_stand_fields() {
        let mut s = demo();
        let out = upsert_speaker_full(
            &mut s,
            &json!({ "role": "left", "name": "Main L", "stand_disabled": true, "stand_height_m": "30cm" }),
        )
        .unwrap();
        let idx = out["speaker_index"].as_u64().unwrap() as usize;
        assert_eq!(out["display_name"], "Main L");
        assert!(s.layout.speakers[idx].stand_disabled);
        assert!((s.layout.speakers[idx].stand_height_m.unwrap() - 0.3).abs() < 1e-6);
        let cleared =
            upsert_speaker_full(&mut s, &json!({ "index": idx, "name": null, "stand_height_m": null })).unwrap();
        assert!(cleared["custom_name"].is_null());
        assert!(s.layout.speakers[idx].stand_height_m.is_none());
    }

    #[test]
    fn object_overlay_bugfix_and_all_fields() {
        let mut s = demo();
        let idx = upsert_object_full(
            &mut s,
            &json!({ "kind": "door", "name": "Entry", "open": false, "facing": "right", "coupled": "hallway", "double_door": true }),
        ).unwrap()["object_index"].as_u64().unwrap() as usize;
        assert_eq!(s.layout.objects[idx].facing, 3);
        assert_eq!(s.layout.objects[idx].coupled, CoupledSpace::SmallHall);
        let upd = upsert_object_full(&mut s, &json!({ "index": idx, "object": { "open": true } })).unwrap();
        assert_eq!(upd["display_name"], "Entry");
        assert!(s.layout.objects[idx].open && s.layout.objects[idx].double_door);
        assert_eq!(s.layout.objects[idx].coupled, CoupledSpace::SmallHall);
        let widx = upsert_object_full(
            &mut s,
            &json!({ "kind": "window", "window": { "double": true, "drapes": "heavy", "drapes_closed": true, "sill": "50cm" } }),
        ).unwrap()["object_index"].as_u64().unwrap() as usize;
        assert!(s.layout.objects[widx].window.double && s.layout.objects[widx].window.drapes == Drapes::Heavy);
    }

    #[test]
    fn duplicate_seat_name_and_stash() {
        let mut s = demo();
        let idx = upsert_object_full(&mut s, &json!({ "kind": "desk", "x": 1.0, "y": 1.0, "name": "Desk A" })).unwrap()
            ["object_index"]
            .as_u64()
            .unwrap() as usize;
        let dup = duplicate_object(&mut s, &json!({ "index": idx, "name": "Desk B" })).unwrap();
        assert_eq!(dup["display_name"], "Desk B");
        assert_eq!(s.layout.object_custom_name(idx), Some("Desk A"));
        assert!(
            (s.layout.objects[dup["object_index"].as_u64().unwrap() as usize].x - s.layout.objects[idx].x - 0.3).abs()
                < 1e-3
        );
        assert_eq!(set_seat_name(&mut s, &json!({ "name": "MLP" })).unwrap()["display_name"], "MLP");
        let sub = s.layout.speakers.pop().unwrap();
        s.layout.set_aside.push(SetAsideSpeaker { index: 1, speaker: sub });
        assert_eq!(restore_stashed_speaker(&mut s, &json!({})).unwrap()["stashed_count"], 1);
        let r = restore_stashed_speaker(&mut s, &json!({ "stash_index": 0 })).unwrap();
        assert_eq!(r["speaker_index"], 1);
        assert_eq!(r["remaining_stashed"], 0);
    }

    #[test]
    fn group_edit_and_panel_types_end_to_end() {
        let mut s = demo();
        let pt_id = room_panel_types(
            &mut s,
            &json!({ "action": "add", "name": "Rockwool", "octave_alpha": [0.4, 0.7, 0.9, 1.0, 1.0, 0.95] }),
        )
        .unwrap()["added_id"]
            .as_u64()
            .unwrap() as u32;
        let p0 = upsert_object_full(
            &mut s,
            &json!({ "kind": "panel10", "mount": "ceiling", "thickness": "12cm", "x": 1.0, "y": 1.0 }),
        )
        .unwrap()["object_index"]
            .as_u64()
            .unwrap() as usize;
        let p1 = upsert_object_full(
            &mut s,
            &json!({ "kind": "panel10", "mount": "ceiling", "thickness": "12cm", "x": 2.0, "y": 2.0 }),
        )
        .unwrap()["object_index"]
            .as_u64()
            .unwrap() as usize;
        assert!(s.layout.objects[p0].mount == Mount::Ceiling && s.layout.objects[p0].kind == ObjectKind::Panel10);
        let info = room_group_edit(&mut s, &json!({ "indices": [p0, p1], "action": "inspect" })).unwrap();
        assert!(info["fields"]["thickness"].as_bool().unwrap() && info["fields"]["panel_type"].as_bool().unwrap());
        assert!(room_group_edit(&mut s, &json!({ "indices": [p0, p1], "action": "set_properties", "panel_type": pt_id, "air_gap": "5cm", "pinned": true })).unwrap()["changed"].as_bool().unwrap());
        assert_eq!(s.layout.objects[p0].panel_type, Some(pt_id));
        assert!(room_group_edit(&mut s, &json!({ "indices": [p0, p1], "action": "move", "dx": "20cm", "dy": 0.0 }))
            .unwrap()["changed"]
            .as_bool()
            .unwrap());
        assert_eq!(
            room_panel_types(&mut s, &json!({ "action": "update", "id": pt_id, "points": [[80.0, 0.25]] })).unwrap()
                ["updated_id"],
            pt_id
        );
        assert_eq!(
            room_panel_types(&mut s, &json!({ "action": "delete", "id": pt_id })).unwrap()["affected_objects"],
            2
        );
        assert_eq!(
            room_panel_types(&mut s, &json!({ "action": "upsert_legacy_panel", "wall": "left", "at": "2m" })).unwrap()
                ["panel_count"],
            1
        );
        assert_eq!(
            room_panel_types(&mut s, &json!({ "action": "remove_legacy_panel", "index": 0 })).unwrap()["panel_count"],
            0
        );
        assert_eq!(
            room_group_edit(&mut s, &json!({ "indices": [p0, p1], "action": "delete" })).unwrap()["object_count"],
            0
        );
    }
}
