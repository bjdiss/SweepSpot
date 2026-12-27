//! 3D Room Planner layout CRUD, presets, speakers, furniture, treatment, and `.sphroom` I/O.

use crate::state::ServerState;
use crate::tools::helpers::{
    opt_bool, opt_f64, opt_length_m, opt_str, opt_usize, parse_crossover_mode, parse_eq_plan, parse_point3,
    parse_rating_limits, parse_role, parse_sub_tune, req_str,
};
use crate::tools::live_reload::{
    attach_live_reload, ensure_desktop_layout_handover, maybe_live_reload_file, sync_modified_layout_to_desktop,
};
use crate::tools::planner_moves;
use serde_json::{json, Value};
use sph_core::floor_covering::FloorCovering;
use sph_core::layout_file::{sanitize_layout, LayoutFile};
use sph_core::live_reload::LiveFileKind;
use sph_core::planner::{
    Anchor, Layout, LayoutPreset, Liveliness, Mount, ObjectKind, PlannedSpeaker, RoomObject, SeatStyle, SpeakerKind,
    Wall, WallConstruction, ROOM_PRESETS,
};
use sph_core::room::{Ceiling, CutoutCorner, Footprint, RidgeAxis, RoomDims, SlopeWall};
use std::path::PathBuf;

pub fn room_layout_manage(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").unwrap_or("get").to_ascii_lowercase();
    if !matches!(action.as_str(), "load" | "set" | "preset") {
        ensure_desktop_layout_handover(state, args);
    }
    match action.as_str() {
        "get" => Ok(layout_response(state)),
        "load" => {
            let path = PathBuf::from(req_str(args, "path")?);
            let layout = LayoutFile::load(&path)
                .map_err(|e| format!("failed to load room layout '{}': {e}", path.display()))?;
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
        "set" => {
            let lv = args.get("layout").ok_or("set requires 'layout' object")?;
            let mut layout: Layout = serde_json::from_value(lv.clone()).map_err(|e| format!("invalid layout: {e}"))?;
            sanitize_layout(&mut layout);
            state.layout = layout;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(layout_response(state), live))
        }
        "preset" => {
            let out = apply_preset(state, args)?;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(out, live))
        }
        "update_room" => {
            let out = update_room_fields(state, args)?;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(out, live))
        }
        "move_speaker" => {
            let out = planner_moves::move_speaker(state, args)?;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(out, live))
        }
        "move_seat" => {
            let out = planner_moves::move_seat(state, args)?;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(out, live))
        }
        "upsert_speaker" => {
            let out = upsert_speaker(state, args)?;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(out, live))
        }
        "remove_speaker" => {
            let idx = opt_usize(args, "index").ok_or("remove_speaker requires integer 'index'")?;
            if idx >= state.layout.speakers.len() {
                return Err(format!("speaker index {idx} out of range (0..{})", state.layout.speakers.len()));
            }
            state.layout.speakers.remove(idx);
            sanitize_layout(&mut state.layout);
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(layout_response(state), live))
        }
        "upsert_object" => {
            let out = upsert_object(state, args)?;
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(out, live))
        }
        "remove_object" => {
            let idx = opt_usize(args, "index").ok_or("remove_object requires integer 'index'")?;
            if idx >= state.layout.objects.len() {
                return Err(format!("object index {idx} out of range (0..{})", state.layout.objects.len()));
            }
            state.layout.objects.remove(idx);
            sanitize_layout(&mut state.layout);
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(layout_response(state), live))
        }
        "arrange" => {
            let anchor = parse_anchor(req_str(args, "anchor")?)?;
            state.layout = state.layout.arrange(anchor);
            sanitize_layout(&mut state.layout);
            let live = sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(layout_response(state), live))
        }
        other => Err(format!(
            "unknown room_layout_manage action '{other}' (expected get, load, save, set, preset, update_room, move_speaker, move_seat, upsert_speaker, remove_speaker, upsert_object, remove_object, arrange)"
        )),
    }
}

fn layout_response(state: &ServerState) -> Value {
    json!({
        "path": state.layout_path,
        "layout": state.layout,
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
    sanitize_layout(&mut state.layout);
    Ok(layout_response(state))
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
        l.room = l.room.with_ceiling(parse_ceiling(ceil)?);
    }
    if let Some(fp) = args.get("footprint") {
        l.room = l.room.with_footprint(parse_footprint(fp)?);
    }
    if let Some(seat_v) = args.get("seat") {
        l.seat = parse_point3(seat_v, l.seat.z)?;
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
    sanitize_layout(l);
    Ok(layout_response(state))
}

fn upsert_speaker(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let idx_opt = opt_usize(args, "index");
    let mut sp = if let Some(idx) = idx_opt {
        *state
            .layout
            .speakers
            .get(idx)
            .ok_or_else(|| format!("speaker index {idx} out of range (0..{})", state.layout.speakers.len()))?
    } else {
        let role = parse_role(opt_str(args, "role").unwrap_or("sub"))?;
        let pos = state.layout.spot_for_new(role);
        PlannedSpeaker::new(role, pos)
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
    if let Some(v) = opt_f64(args, "cabinet_w_m") {
        sp.cabinet_w_m = Some(v);
    }
    if let Some(v) = opt_f64(args, "cabinet_h_m") {
        sp.cabinet_h_m = Some(v);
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

    let final_idx = if let Some(idx) = idx_opt {
        state.layout.speakers[idx] = sp;
        idx
    } else {
        state.layout.speakers.push(sp);
        state.layout.speakers.len() - 1
    };
    sanitize_layout(&mut state.layout);
    Ok(json!({
        "speaker_index": final_idx,
        "speaker": state.layout.speakers.get(final_idx),
        "speaker_count": state.layout.speakers.len(),
    }))
}

fn upsert_object(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let idx_opt = opt_usize(args, "index");
    let mut obj = if let Some(idx) = idx_opt {
        *state
            .layout
            .objects
            .get(idx)
            .ok_or_else(|| format!("object index {idx} out of range (0..{})", state.layout.objects.len()))?
    } else if let Some(full) = args.get("object") {
        serde_json::from_value::<RoomObject>(full.clone()).map_err(|e| format!("invalid object: {e}"))?
    } else {
        let kind = parse_object_kind(req_str(args, "kind")?)?;
        state.layout.new_object(kind)
    };

    if let Some(k) = opt_str(args, "kind") {
        obj.kind = parse_object_kind(k)?;
    }
    if let Some(v) = opt_length_m(args, &["x"], None)? {
        obj.x = v;
    }
    if let Some(v) = opt_length_m(args, &["y"], None)? {
        obj.y = v;
    }
    if let Some(v) = opt_f64(args, "w") {
        obj.w = v.max(0.02);
    }
    if let Some(v) = opt_f64(args, "d") {
        obj.d = v.max(0.02);
    }
    if let Some(v) = opt_f64(args, "h") {
        obj.h = v.max(0.0);
    }
    if let Some(v) = opt_f64(args, "bottom") {
        obj.bottom = Some(v.max(0.0));
    }
    if let Some(v) = opt_f64(args, "air_gap") {
        obj.air_gap = Some(v.max(0.0));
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
    if let Some(m) = opt_str(args, "mount") {
        obj.mount = match m.to_ascii_lowercase().replace('-', "_").as_str() {
            "wall" => Mount::Wall,
            "ceiling" => Mount::Ceiling,
            "ceiling_corner" => Mount::CeilingCorner,
            other => return Err(format!("unknown mount '{other}' (expected wall, ceiling, ceiling_corner)")),
        };
    }

    let final_idx = if let Some(idx) = idx_opt {
        state.layout.objects[idx] = obj;
        idx
    } else {
        state.layout.objects.push(obj);
        state.layout.objects.len() - 1
    };
    sanitize_layout(&mut state.layout);
    Ok(json!({
        "object_index": final_idx,
        "object": state.layout.objects.get(final_idx),
        "object_count": state.layout.objects.len(),
    }))
}

fn parse_wall(s: &str) -> Result<Wall, String> {
    match s.to_ascii_lowercase().as_str() {
        "left" => Ok(Wall::Left),
        "right" => Ok(Wall::Right),
        "front" => Ok(Wall::Front),
        "back" => Ok(Wall::Back),
        other => Err(format!("unknown wall '{other}' (expected left, right, front, back)")),
    }
}

fn parse_anchor(s: &str) -> Result<Anchor, String> {
    match s.to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "front" | "front_wall" => Ok(Anchor::FrontWall),
        "front_right" => Ok(Anchor::FrontRight),
        "right" | "right_wall" => Ok(Anchor::RightWall),
        "back_right" => Ok(Anchor::BackRight),
        "back" | "back_wall" => Ok(Anchor::BackWall),
        "back_left" => Ok(Anchor::BackLeft),
        "left" | "left_wall" => Ok(Anchor::LeftWall),
        "front_left" => Ok(Anchor::FrontLeft),
        other => Err(format!("unknown anchor '{other}'")),
    }
}

fn parse_ceiling(v: &Value) -> Result<Ceiling, String> {
    if let Ok(c) = serde_json::from_value::<Ceiling>(v.clone()) {
        return Ok(c);
    }
    let obj = v.as_object().ok_or("ceiling must be an object")?;
    match opt_str(v, "type").unwrap_or("flat").to_ascii_lowercase().replace('-', "_").as_str() {
        "flat" => Ok(Ceiling::Flat),
        "slanted" => {
            let hw = match opt_str(v, "high_wall").unwrap_or("back").to_ascii_lowercase().as_str() {
                "front" => SlopeWall::Front,
                "left" => SlopeWall::Left,
                "right" => SlopeWall::Right,
                _ => SlopeWall::Back,
            };
            let hh = obj.get("high_height").and_then(Value::as_f64).ok_or("slanted ceiling requires high_height")?;
            Ok(Ceiling::Slanted { high_wall: hw, high_height: hh })
        }
        "gable" => {
            let ridge = match opt_str(v, "ridge").unwrap_or("front_to_back").to_ascii_lowercase().as_str() {
                "width" | "x" | "left_to_right" => RidgeAxis::LeftToRight,
                _ => RidgeAxis::FrontToBack,
            };
            let ph = obj.get("peak_height").and_then(Value::as_f64).ok_or("gable ceiling requires peak_height")?;
            Ok(Ceiling::Gable { ridge, peak_height: ph })
        }
        "double_gable" => {
            let fh = obj.get("flat_height").and_then(Value::as_f64).ok_or("double_gable requires flat_height")?;
            let sr = obj.get("slope_run").and_then(Value::as_f64).ok_or("double_gable requires slope_run")?;
            Ok(Ceiling::DoubleGable { flat_height: fh, slope_run: sr })
        }
        other => Err(format!("unknown ceiling type '{other}'")),
    }
}

fn parse_footprint(v: &Value) -> Result<Footprint, String> {
    if let Ok(fp) = serde_json::from_value::<Footprint>(v.clone()) {
        return Ok(fp);
    }
    match opt_str(v, "type").unwrap_or("rectangular").to_ascii_lowercase().replace('-', "_").as_str() {
        "rectangular" | "rectangle" | "rect" => Ok(Footprint::Rectangle),
        "l_shape" => {
            let corner = match opt_str(v, "corner").unwrap_or("back_right").to_ascii_lowercase().as_str() {
                "front_left" => CutoutCorner::FrontLeft,
                "front_right" => CutoutCorner::FrontRight,
                "back_left" => CutoutCorner::BackLeft,
                _ => CutoutCorner::BackRight,
            };
            let cw = opt_f64(v, "cut_width").or_else(|| opt_f64(v, "cut_w")).ok_or("l_shape requires cut_width")?;
            let cl = opt_f64(v, "cut_length").or_else(|| opt_f64(v, "cut_l")).ok_or("l_shape requires cut_length")?;
            Ok(Footprint::LShape { corner, cut_width: cw, cut_length: cl })
        }
        other => Err(format!("unsupported footprint shorthand '{other}'; pass full Footprint serde JSON")),
    }
}

fn parse_object_kind(s: &str) -> Result<ObjectKind, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "bed" => Ok(ObjectKind::Bed),
        "desk" => Ok(ObjectKind::Desk),
        "cabinet" => Ok(ObjectKind::Cabinet),
        "door" => Ok(ObjectKind::Door),
        "rug" => Ok(ObjectKind::Rug),
        "sofa" | "couch" => Ok(ObjectKind::Sofa),
        "soffit" | "bass_trap" => Ok(ObjectKind::Soffit),
        "panel5" | "panel_5" | "5cm" => Ok(ObjectKind::Panel5),
        "panel10" | "panel_10" | "10cm" => Ok(ObjectKind::Panel10),
        "panel15" | "panel_15" | "15cm" => Ok(ObjectKind::Panel15),
        "window" => Ok(ObjectKind::Window),
        "tv_console" | "tvconsole" => Ok(ObjectKind::TvConsole),
        "tv" => Ok(ObjectKind::Tv),
        "opening" | "wall_opening" => Ok(ObjectKind::Opening),
        "dining_table" | "table" => Ok(ObjectKind::DiningTable),
        "chair" => Ok(ObjectKind::Chair),
        "bookshelf" | "bookcase" => Ok(ObjectKind::Bookshelf),
        "wall" | "partition" => Ok(ObjectKind::Wall),
        other => Err(format!("unknown object kind '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;

    #[test]
    fn mcp05_upsert_speaker_and_object_parse_unit_strings_and_reject_invalid() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let sp_out = upsert_speaker(
            &mut state,
            &json!({ "role": "sub", "x": "120cm", "y": "0.6m", "z": "30 cm" }),
        )
        .unwrap();
        let sp_idx = sp_out["speaker_index"].as_u64().unwrap() as usize;
        let sp = &state.layout.speakers[sp_idx];
        assert!((sp.pos.x - 1.2).abs() < 1e-3);
        assert!((sp.pos.y - 0.6).abs() < 1e-3);
        assert!((sp.pos.z - 0.3).abs() < 1e-3);

        let obj_out = upsert_object(&mut state, &json!({ "kind": "desk", "x": "150cm", "y": "2.1 m" })).unwrap();
        let obj_idx = obj_out["object_index"].as_u64().unwrap() as usize;
        let obj = &state.layout.objects[obj_idx];
        assert!((obj.x - 1.5).abs() < 1e-3);
        assert!((obj.y - 2.1).abs() < 1e-3);

        assert!(upsert_speaker(&mut state, &json!({ "role": "sub", "x": "invalid" })).is_err());
        assert!(upsert_object(&mut state, &json!({ "kind": "desk", "y": "bad-unit" })).is_err());
    }
}
