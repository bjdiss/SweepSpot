//! Deterministic and planner-synced control for SweepSpot's simulated demo room.

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_length_m, opt_str, opt_usize};
use crate::tools::live_reload::{attach_live_reload, ensure_desktop_layout_handover, sync_modified_layout_to_desktop};
use serde_json::{json, Value};
use sph_audio::{demo, DEMO_ID, DEMO_STEREO_SUB_ID, DEMO_SURROUND_ID};
use sph_core::planner::{Layout, LayoutPreset};
use sph_core::room::Point3;

pub fn demo_room_control(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").unwrap_or("get_geometry").to_ascii_lowercase();
    match action.as_str() {
        "reset" => {
            let seed = args.get("seed").and_then(Value::as_u64).unwrap_or(0xD3E0_0001);
            demo::reset(seed);
            let out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
            let live = crate::tools::eq_sync::sync_demo_room_to_desktop(state, args, false, None, false)?;
            Ok(attach_live_reload(json!({ "reset": true, "seed": seed, "geometry": demo::geometry_for(out_id) }), live))
        }
        "move_speakers" => {
            let out = action_move_speakers(args)?;
            let live = crate::tools::eq_sync::sync_demo_room_to_desktop(state, args, false, None, false)?;
            Ok(attach_live_reload(out, live))
        }
        "set_speaker_pos" => {
            let out = action_set_speaker_pos(args)?;
            let live = crate::tools::eq_sync::sync_demo_room_to_desktop(state, args, false, None, false)?;
            Ok(attach_live_reload(out, live))
        }
        "set_mic_offset" => {
            let dx = opt_length_m(args, &["dx_m", "dx"], Some("dx_cm"))?.unwrap_or(0.0);
            let dy = opt_length_m(args, &["dy_m", "dy"], Some("dy_cm"))?.unwrap_or(0.0);
            demo::set_mic_offset(dx, dy);
            let live = crate::tools::eq_sync::sync_demo_room_to_desktop(state, args, false, None, false)?;
            Ok(attach_live_reload(
                json!({ "dx_m": round_f64(dx, 4), "dy_m": round_f64(dy, 4), "geometry": demo::geometry_for(opt_str(args, "output_id").unwrap_or(DEMO_ID)) }),
                live,
            ))
        }
        "set_shared_sub_muted" => {
            let muted = opt_bool(args, "muted", false);
            demo::set_shared_sub_muted(muted);
            let live = crate::tools::eq_sync::sync_demo_room_to_desktop(state, args, false, None, false)?;
            Ok(attach_live_reload(json!({ "shared_sub_muted": muted }), live))
        }
        "get_geometry" => {
            let out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
            Ok(json!({ "output_id": out_id, "geometry": demo::geometry_for(out_id) }))
        }
        "sync_from_planner" => {
            let out = action_sync_from_planner(state, args)?;
            let live = crate::tools::eq_sync::sync_demo_room_to_desktop(state, args, false, None, false)?;
            Ok(attach_live_reload(out, live))
        }
        "sync_to_planner" => action_sync_to_planner(state, args),
        other => Err(format!(
            "unknown demo_room_control action '{other}' (expected reset, move_speakers, set_speaker_pos, set_mic_offset, set_shared_sub_muted, get_geometry, sync_from_planner, sync_to_planner)"
        )),
    }
}

fn action_move_speakers(args: &Value) -> Result<Value, String> {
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
    let dx = opt_length_m(args, &["dx_m", "dx"], Some("dx_cm"))?;
    let dy = opt_length_m(args, &["dy_m", "dy"], Some("dy_cm"))?;
    let dz = opt_length_m(args, &["dz_m", "dz"], Some("dz_cm"))?;
    let deterministic = dx.is_some() || dy.is_some() || dz.is_some();
    if deterministic {
        let (dx, dy, dz) = (dx.unwrap_or(0.0), dy.unwrap_or(0.0), dz.unwrap_or(0.0));
        for &ch in &chs {
            demo::move_speaker_by(ch, dx, dy, dz)?;
        }
    } else {
        demo::move_speakers(&chs);
    }
    let out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
    Ok(json!({
        "moved_channels": chs,
        "deterministic": deterministic,
        "geometry": demo::geometry_for(out_id),
    }))
}

fn action_set_speaker_pos(args: &Value) -> Result<Value, String> {
    let ch = opt_usize(args, "channel").ok_or("set_speaker_pos requires 0-based integer 'channel'")?;
    let out_id = opt_str(args, "output_id").unwrap_or(DEMO_SURROUND_ID);
    let before_geom = demo::geometry_for(out_id);
    let old_pos =
        *before_geom.speakers.get(&ch).ok_or_else(|| format!("demo channel {ch} out of range for '{out_id}'"))?;
    let mic = before_geom.listener;

    let abs_x = opt_length_m(args, &["x_m", "x"], Some("x_cm"))?;
    let abs_y = opt_length_m(args, &["y_m", "y"], Some("y_cm"))?;
    let abs_z = opt_length_m(args, &["z_m", "z"], Some("z_cm"))?;
    let dx = opt_length_m(args, &["dx_m", "dx"], Some("dx_cm"))?;
    let dy = opt_length_m(args, &["dy_m", "dy"], Some("dy_cm"))?;
    let dz = opt_length_m(args, &["dz_m", "dz"], Some("dz_cm"))?;

    let has_abs = abs_x.is_some() || abs_y.is_some() || abs_z.is_some();
    let has_rel = dx.is_some() || dy.is_some() || dz.is_some();
    if !has_abs && !has_rel {
        return Err("set_speaker_pos requires coordinates (x/y/z or x_m/y_m/z_m) or relative delta (dx/dy/dz)".into());
    }

    let new_pos = if has_abs {
        let target = Point3::new(abs_x.unwrap_or(old_pos.x), abs_y.unwrap_or(old_pos.y), abs_z.unwrap_or(old_pos.z));
        demo::set_speaker_pos(ch, target)?
    } else {
        demo::move_speaker_by(ch, dx.unwrap_or(0.0), dy.unwrap_or(0.0), dz.unwrap_or(0.0))?
    };

    let d_before = old_pos.dist(&mic);
    let d_after = new_pos.dist(&mic);
    let ret_out_id = opt_str(args, "output_id").unwrap_or(DEMO_ID);
    Ok(json!({
        "channel": ch,
        "old_pos": old_pos,
        "new_pos": new_pos,
        "distance_to_mic_before_m": round_f64(d_before, 4),
        "distance_to_mic_after_m": round_f64(d_after, 4),
        "expected_distance_delta_cm": round_f64((d_after - d_before) * 100.0, 2),
        "geometry": demo::geometry_for(ret_out_id),
    }))
}

fn action_sync_from_planner(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let _ = demo::set_room_from_layout(&state.layout);
    let active_count = state.layout.speakers.iter().filter(|s| !s.disabled).count();
    let default_out = match active_count {
        0..=2 => DEMO_ID,
        3 => DEMO_STEREO_SUB_ID,
        _ => DEMO_SURROUND_ID,
    };
    let out_id = opt_str(args, "output_id").unwrap_or(default_out);
    Ok(json!({
        "synced_from_planner": true,
        "output_id": out_id,
        "room": {
            "width_m": round_f64(state.layout.room.width, 3),
            "length_m": round_f64(state.layout.room.length, 3),
            "height_m": round_f64(state.layout.room.height, 3),
        },
        "planner_active_speakers": active_count,
        "geometry": demo::geometry_for(out_id),
    }))
}

fn action_sync_to_planner(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let out_id = opt_str(args, "output_id").unwrap_or(DEMO_SURROUND_ID);
    let geom = demo::geometry_for(out_id);
    let preset = match geom.speakers.len() {
        0..=2 => LayoutPreset::Stereo,
        3 => LayoutPreset::StereoSub,
        _ => LayoutPreset::Surround51,
    };
    let mut next = Layout::preset(geom.room, preset);
    next.seat = next.room.clamp(geom.listener, 0.1);
    for (i, sp) in next.speakers.iter_mut().enumerate() {
        if let Some(&pos) = geom.speakers.get(&i) {
            sp.pos = next.room.clamp(pos, 0.15);
        }
    }
    if next != state.layout {
        state.push_layout_undo();
    }
    state.layout = next;
    let live = sync_modified_layout_to_desktop(state, args)?;
    Ok(attach_live_reload(
        json!({
            "synced_to_planner": true,
            "output_id": out_id,
            "speaker_count": state.layout.speakers.len(),
            "room": {
                "width_m": round_f64(state.layout.room.width, 3),
                "length_m": round_f64(state.layout.room.length, 3),
                "height_m": round_f64(state.layout.room.height, 3),
            },
            "seat": state.layout.seat,
        }),
        live,
    ))
}
