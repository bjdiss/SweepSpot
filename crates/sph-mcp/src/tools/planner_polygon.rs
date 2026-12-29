//! Room polygon editing, speaker preset switching, and ceiling panel grid arrangement MCP tools.

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_length_m, opt_str, opt_usize, req_str};
use crate::tools::{planner_geometry, planner_items};
use serde_json::{json, Value};
use sph_core::ceiling_grid::{arrange_grid, GridOptions};
use sph_core::planner::LayoutPreset;
use sph_core::room::{Footprint, RoomPolygon, MIN_POLY_AREA_M2};
use std::collections::HashSet;

fn parse_speaker_preset(raw: &str) -> Result<LayoutPreset, String> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "stereo" | "2.0" => Ok(LayoutPreset::Stereo),
        "stereo_sub" | "2.1" => Ok(LayoutPreset::StereoSub),
        "stereo_two_subs" | "stereo_dual_sub" | "2.2" => Ok(LayoutPreset::StereoTwoSubs),
        "surround_5_1" | "5.1" | "surround51" => Ok(LayoutPreset::Surround51),
        other => Err(format!("unknown preset '{other}' (expected stereo, stereo_sub, stereo_two_subs, surround_5_1)")),
    }
}

fn polygon_geometry_json(poly: &RoomPolygon) -> (Vec<Value>, Vec<Value>) {
    let pts = poly.as_slice();
    let n = pts.len();
    let vertices = pts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            json!({
                "index": i,
                "x_m": round_f64(p[0], 4),
                "y_m": round_f64(p[1], 4),
                "interior_angle_deg": round_f64(poly.vertex_angle_deg(i), 2),
            })
        })
        .collect();
    let edges = (0..n)
        .map(|i| {
            json!({
                "index": i,
                "from": i,
                "to": (i + 1) % n,
                "length_m": round_f64(poly.edge_len(i), 4),
                "angle_deg": round_f64(poly.edge_angle_deg(i), 2),
            })
        })
        .collect();
    (vertices, edges)
}

fn resolve_room_polygon(state: &ServerState, args: &Value, is_inspect: bool) -> Result<RoomPolygon, String> {
    if let Some(p) = state.layout.room.custom_polygon() {
        return Ok(*p);
    }
    if !is_inspect && !opt_bool(args, "convert_if_needed", true) {
        return Err("room footprint is not a polygon; pass convert_if_needed=true to convert it first".into());
    }
    let raw = RoomPolygon::from_slice(&state.layout.room.floor_polygon())
        .ok_or("failed to convert current room footprint to a polygon (needs 3..=24 finite vertices)")?;
    let (norm, ..) = raw
        .normalized_with_shift()
        .ok_or("failed to normalize converted room polygon (degenerate or zero-area footprint)")?;
    Ok(norm)
}

fn apply_polygon_op(poly: &RoomPolygon, op: &str, args: &Value) -> Result<RoomPolygon, String> {
    let n = poly.len();
    match op {
        "move_vertex" => {
            let idx = opt_usize(args, "vertex_index").ok_or("move_vertex requires integer 'vertex_index'")?;
            if idx >= n {
                return Err(format!("vertex_index {idx} out of range (0..{n})"));
            }
            let x = opt_length_m(args, &["x", "x_m"], Some("x_cm"))?.ok_or("move_vertex requires 'x'")?;
            let y = opt_length_m(args, &["y", "y_m"], Some("y_cm"))?.ok_or("move_vertex requires 'y'")?;
            let (nx, ny) = if opt_bool(args, "snap", false) {
                let grid_step =
                    opt_length_m(args, &["grid_step_m", "grid_step"], Some("grid_step_cm"))?.unwrap_or(0.05);
                let angle_snap = opt_bool(args, "angle_snap", true);
                let snapped = poly.snap_vertex(idx, x, y, grid_step, angle_snap);
                (snapped.x, snapped.y)
            } else {
                (x, y)
            };
            poly.move_vertex(idx, nx, ny).ok_or_else(|| {
                format!(
                    "move_vertex({idx}, {nx:.3}, {ny:.3}) rejected (self-intersecting, edge too short, collinear, or area too small)"
                )
            })
        }
        "cut_corner" => {
            let idx = opt_usize(args, "vertex_index").ok_or("cut_corner requires integer 'vertex_index'")?;
            if idx >= n {
                return Err(format!("vertex_index {idx} out of range (0..{n})"));
            }
            let leg_m = opt_length_m(args, &["leg", "leg_m"], Some("leg_cm"))?.unwrap_or(0.5);
            poly.cut_corner(idx, leg_m).ok_or_else(|| {
                format!(
                    "cut_corner({idx}, {leg_m:.3}m) rejected (leg too short, max vertex count reached, or invalid geometry)"
                )
            })
        }
        "split_edge" => {
            let edge_idx = opt_usize(args, "edge_index").ok_or("split_edge requires integer 'edge_index'")?;
            if edge_idx >= n {
                return Err(format!("edge_index {edge_idx} out of range (0..{n})"));
            }
            poly.split_edge(edge_idx)
                .ok_or_else(|| format!("split_edge({edge_idx}) rejected (edge too short or max vertex count reached)"))
        }
        "delete_vertex" => {
            let idx = opt_usize(args, "vertex_index").ok_or("delete_vertex requires integer 'vertex_index'")?;
            if idx >= n {
                return Err(format!("vertex_index {idx} out of range (0..{n})"));
            }
            poly.delete_vertex(idx).ok_or_else(|| {
                format!("delete_vertex({idx}) rejected (minimum 3 vertices required or result is not simple)")
            })
        }
        "move_edge" => {
            let edge_idx = opt_usize(args, "edge_index").ok_or("move_edge requires integer 'edge_index'")?;
            if edge_idx >= n {
                return Err(format!("edge_index {edge_idx} out of range (0..{n})"));
            }
            let delta_out = opt_length_m(args, &["delta_out", "delta_out_m"], Some("delta_out_cm"))?
                .ok_or("move_edge requires 'delta_out'")?;
            poly.move_edge(edge_idx, delta_out)
                .ok_or_else(|| format!("move_edge({edge_idx}, {delta_out:.3}m) rejected (result is not simple)"))
        }
        other => Err(format!("unknown polygon op '{other}'")),
    }
}

pub fn edit_polygon(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let raw_op = opt_str(args, "op").unwrap_or("inspect").trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let canonical_op = match raw_op.as_str() {
        "inspect" => "inspect",
        "move_vertex" => "move_vertex",
        "cut_corner" | "bevel_corner" => "cut_corner",
        "split_edge" | "insert_vertex" => "split_edge",
        "delete_vertex" => "delete_vertex",
        "move_edge" | "slide_edge" => "move_edge",
        other => {
            return Err(format!(
                "unknown polygon op '{other}' (expected inspect, move_vertex, cut_corner, split_edge, delete_vertex, move_edge)"
            ));
        }
    };

    let is_inspect = canonical_op == "inspect";
    let poly = resolve_room_polygon(state, args, is_inspect)?;
    if is_inspect {
        let (x0, y0, x1, y1) = poly.bounding_box();
        let (vertices, edges) = polygon_geometry_json(&poly);
        return Ok(json!({
            "is_polygon": state.layout.room.custom_polygon().is_some(),
            "vertex_count": poly.len(),
            "area_m2": round_f64(poly.area(), 4),
            "bounding_box_m": [round_f64(x0, 4), round_f64(y0, 4), round_f64(x1, 4), round_f64(y1, 4)],
            "vertices": vertices,
            "edges": edges,
        }));
    }

    let next = apply_polygon_op(&poly, canonical_op, args)?;
    let (norm, _dx, _dy, nw, nl) =
        next.normalized_with_shift().ok_or("resulting polygon is degenerate and could not be normalized")?;
    let area = norm.area();
    if area < MIN_POLY_AREA_M2 - 1e-6 {
        return Err(format!("resulting polygon area {area:.2} m² is below minimum {MIN_POLY_AREA_M2:.2} m²"));
    }
    if !norm.is_simple() {
        return Err("resulting polygon is invalid (edges too short, collinear, or self-intersecting)".into());
    }

    state.layout.room.footprint = Footprint::Polygon(norm);
    state.layout.room.width = nw;
    state.layout.room.length = nl;
    state.layout.room.extra_notches = [None; 4];
    state.layout.room.bay = None;
    state.layout.room.extra_bays = [None; 4];
    let clamp_warnings = planner_geometry::sanitize_and_diff(&mut state.layout);

    let (vertices, edges) = polygon_geometry_json(&norm);
    Ok(json!({
        "op": canonical_op,
        "vertex_count": norm.len(),
        "area_m2": round_f64(norm.area(), 4),
        "width_m": round_f64(state.layout.room.width, 4),
        "length_m": round_f64(state.layout.room.length, 4),
        "vertices": vertices,
        "edges": edges,
        "clamp_warnings": clamp_warnings,
    }))
}

pub fn switch_speaker_preset(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let preset_str = req_str(args, "preset")?;
    let preset = parse_speaker_preset(preset_str)?;
    state.layout = state.layout.with_speaker_preset(preset);
    let clamp_warnings = planner_geometry::sanitize_and_diff(&mut state.layout);
    let speakers: Vec<Value> = state
        .layout
        .speakers
        .iter()
        .enumerate()
        .map(|(i, sp)| {
            json!({
                "index": i,
                "role": format!("{:?}", sp.role),
                "display_name": state.layout.speaker_display_name(i),
                "x_m": round_f64(sp.pos.x, 3),
                "y_m": round_f64(sp.pos.y, 3),
                "z_m": round_f64(sp.pos.z, 3),
                "disabled": sp.disabled,
            })
        })
        .collect();
    Ok(json!({
        "preset": preset_str,
        "speaker_count": state.layout.speakers.len(),
        "speakers": speakers,
        "set_aside_count": state.layout.set_aside.len(),
        "clamp_warnings": clamp_warnings,
    }))
}

fn select_ceiling_panel_indices(state: &ServerState, args: &Value) -> Result<Vec<usize>, String> {
    let all_flag = args.get("all_ceiling_panels").and_then(Value::as_bool);
    let indices = if all_flag == Some(true) {
        state.layout.ceiling_panel_indices()
    } else if args.get("indices").is_some_and(|v| !v.is_null()) {
        planner_items::parse_indices(args, "indices")?
    } else if all_flag == Some(false) {
        return Err("provide 'indices' or set all_ceiling_panels=true".into());
    } else {
        state.layout.ceiling_panel_indices()
    };
    if indices.len() < 2 {
        return Err(format!("ceiling grid requires at least 2 ceiling panels (got {})", indices.len()));
    }
    let mut seen = HashSet::with_capacity(indices.len());
    for &idx in &indices {
        if !seen.insert(idx) {
            return Err(format!("duplicate panel index {idx}"));
        }
        let obj = state
            .layout
            .objects
            .get(idx)
            .ok_or_else(|| format!("object index {idx} out of range (0..{})", state.layout.objects.len()))?;
        if !obj.is_ceiling_panel() {
            return Err(format!("object[{idx}] ({:?}, {:?}) is not a ceiling panel", obj.kind, obj.mount));
        }
    }
    Ok(indices)
}

pub fn arrange_ceiling_grid(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let indices = select_ceiling_panel_indices(state, args)?;
    let selected: Vec<_> = indices.iter().map(|&idx| state.layout.objects[idx]).collect();
    let (sum_x, sum_y) = selected.iter().fold((0.0, 0.0), |(sx, sy), o| {
        let [x0, y0, x1, y1] = o.obb_aabb();
        (sx + 0.5 * (x0 + x1), sy + 0.5 * (y0 + y1))
    });
    let inv_n = 1.0 / selected.len() as f64;
    let default_cx = sum_x * inv_n;
    let default_cy = sum_y * inv_n;

    let rows = opt_usize(args, "rows").unwrap_or(2);
    let spacing_m = opt_length_m(args, &["spacing", "spacing_m"], Some("spacing_cm"))?.unwrap_or(0.15);
    let long_side_along_length = opt_bool(args, "long_side_along_length", true);
    let cx = opt_length_m(args, &["centre_x", "centre_x_m", "center_x", "center_x_m"], None)?.unwrap_or(default_cx);
    let cy = opt_length_m(args, &["centre_y", "centre_y_m", "center_y", "center_y_m"], None)?.unwrap_or(default_cy);

    let grid = arrange_grid(
        state.layout.room,
        &selected,
        GridOptions { rows, spacing_m, long_side_along_length, centre: (cx, cy) },
    )
    .map_err(|e| e.message().to_string())?;

    for (&idx, updated) in indices.iter().zip(grid.panels) {
        state.layout.objects[idx] = updated;
    }
    let clamp_warnings = planner_geometry::sanitize_and_diff(&mut state.layout);

    Ok(json!({
        "changed": true,
        "rows": grid.rows,
        "columns": grid.columns,
        "centre_m": [round_f64(grid.centre.0, 4), round_f64(grid.centre.1, 4)],
        "indices": indices,
        "clamp_warnings": clamp_warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::planner::{Mount, ObjectKind};

    fn demo_state() -> ServerState {
        ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap()
    }

    fn make_ceiling_panel(state: &ServerState, x: f64, y: f64, w: f64, d: f64) -> sph_core::planner::RoomObject {
        let mut p = state.layout.new_object(ObjectKind::Panel10);
        p.mount = Mount::Ceiling;
        p.x = x;
        p.y = y;
        p.w = w;
        p.d = d;
        p
    }

    #[test]
    fn polygon_inspect_and_all_mutating_ops() {
        let mut state = demo_state();
        let before_fp = state.layout.room.footprint;
        let insp = edit_polygon(&mut state, &json!({ "op": " inspect ", "convert_if_needed": false })).unwrap();
        assert_eq!(insp["is_polygon"], false);
        assert_eq!(insp["vertex_count"], 4);
        assert_eq!(state.layout.room.footprint, before_fp);

        // convert_if_needed=false rejects mutating a non-polygon room
        assert!(edit_polygon(&mut state, &json!({ "op": "split_edge", "edge_index": 0, "convert_if_needed": false }))
            .is_err());

        // cut_corner (via alias bevel_corner) converts rect -> 5-vert polygon
        let cut = edit_polygon(&mut state, &json!({ "op": "bevel_corner", "vertex_index": 0, "leg": "50cm" })).unwrap();
        assert_eq!(cut["op"], "cut_corner");
        assert_eq!(cut["vertex_count"], 5);
        assert!(state.layout.room.custom_polygon().is_some());

        // split_edge (via alias insert_vertex) -> 6 verts
        let split = edit_polygon(&mut state, &json!({ "op": "insert_vertex", "edge_index": 2 })).unwrap();
        assert_eq!(split["op"], "split_edge");
        assert_eq!(split["vertex_count"], 6);

        // move_vertex without snap and with snap
        let v_before = state.layout.room.custom_polygon().unwrap().as_slice()[3];
        let moved = edit_polygon(
            &mut state,
            &json!({ "op": "move_vertex", "vertex_index": 3, "x": v_before[0] - 0.1, "y": v_before[1] }),
        )
        .unwrap();
        assert_eq!(moved["op"], "move_vertex");
        assert_eq!(moved["vertex_count"], 6);

        let snapped = edit_polygon(
            &mut state,
            &json!({
                "op": "move_vertex",
                "vertex_index": 3,
                "x": v_before[0] + 0.02,
                "y": v_before[1] + 0.01,
                "snap": true,
                "grid_step_m": 0.05,
                "angle_snap": true
            }),
        )
        .unwrap();
        assert_eq!(snapped["vertex_count"], 6);

        // move_edge (via alias slide_edge)
        let area_before = state.layout.room.custom_polygon().unwrap().area();
        let slid =
            edit_polygon(&mut state, &json!({ "op": "slide_edge", "edge_index": 1, "delta_out": "20cm" })).unwrap();
        assert_eq!(slid["op"], "move_edge");
        assert!(state.layout.room.custom_polygon().unwrap().area() > area_before);

        // delete_vertex -> 5 verts
        let del = edit_polygon(&mut state, &json!({ "op": "delete_vertex", "vertex_index": 3 })).unwrap();
        assert_eq!(del["vertex_count"], 5);

        // Error cases leave layout intact
        let saved = state.layout.room;
        assert!(edit_polygon(&mut state, &json!({ "op": "bogus" })).is_err());
        assert!(
            edit_polygon(&mut state, &json!({ "op": "move_vertex", "vertex_index": 99, "x": 1.0, "y": 1.0 })).is_err()
        );
        assert!(edit_polygon(&mut state, &json!({ "op": "delete_vertex", "vertex_index": 99 })).is_err());
        assert!(edit_polygon(&mut state, &json!({ "op": "split_edge", "edge_index": 99 })).is_err());
        assert!(edit_polygon(&mut state, &json!({ "op": "move_edge", "edge_index": 99, "delta_out": 0.1 })).is_err());
        // Self-intersection attempt: drag vertex 0 far across opposite edges
        let w = state.layout.room.width;
        let l = state.layout.room.length;
        assert!(edit_polygon(
            &mut state,
            &json!({ "op": "move_vertex", "vertex_index": 0, "x": w * 1.5, "y": l * 1.5 })
        )
        .is_err());
        assert_eq!(state.layout.room, saved);
    }

    #[test]
    fn switch_speaker_preset_preserves_furniture_and_restores_stashed() {
        let mut state = demo_state();
        let sofa = state.layout.new_object(ObjectKind::Sofa);
        state.layout.objects.push(sofa);
        let objects_before = state.layout.objects.clone();

        // Start from 2.1 or switch to 2.1 first to have a known sub
        switch_speaker_preset(&mut state, &json!({ "preset": "2.1" })).unwrap();
        let orig_speakers = state.layout.speakers.clone();
        assert_eq!(orig_speakers.len(), 3);

        // Switch down to stereo: sub is stashed, furniture preserved
        let out_20 = switch_speaker_preset(&mut state, &json!({ "preset": "stereo" })).unwrap();
        assert_eq!(out_20["speaker_count"], 2);
        assert_eq!(out_20["set_aside_count"], 1);
        assert_eq!(state.layout.objects, objects_before);

        // Switch back to 2.1: sub restored identically
        let out_21 = switch_speaker_preset(&mut state, &json!({ "preset": "stereo_sub" })).unwrap();
        assert_eq!(out_21["speaker_count"], 3);
        assert_eq!(out_21["set_aside_count"], 0);
        assert_eq!(state.layout.speakers, orig_speakers);
        assert_eq!(state.layout.objects, objects_before);

        assert!(switch_speaker_preset(&mut state, &json!({ "preset": "7.2.4" })).is_err());
    }

    #[test]
    fn arrange_ceiling_grid_success_and_errors() {
        let mut state = demo_state();
        state.layout.objects.clear();
        let p0 = make_ceiling_panel(&state, 0.2, 0.2, 0.6, 1.2);
        let p1 = make_ceiling_panel(&state, 1.5, 0.2, 0.6, 1.2);
        let p2 = make_ceiling_panel(&state, 0.2, 2.0, 0.6, 1.2);
        let p3 = make_ceiling_panel(&state, 1.5, 2.0, 0.6, 1.2);
        state.layout.objects.extend([p0, p1, p2, p3]);
        let sofa = state.layout.new_object(ObjectKind::Sofa);
        state.layout.objects.push(sofa);

        // Success with omitted indices (collects all ceiling panels, ignoring sofa)
        let res = arrange_ceiling_grid(
            &mut state,
            &json!({ "rows": 2, "spacing": "15cm", "long_side_along_length": true, "centre_x": "2m", "centre_y": "2m" }),
        )
        .unwrap();
        assert_eq!(res["changed"], true);
        assert_eq!(res["rows"], 2);
        assert_eq!(res["columns"], 2);
        assert_eq!(res["indices"], json!([0, 1, 2, 3]));

        // all_ceiling_panels=true overrides empty indices
        let res_all = arrange_ceiling_grid(&mut state, &json!({ "all_ceiling_panels": true, "indices": [] })).unwrap();
        assert_eq!(res_all["indices"], json!([0, 1, 2, 3]));

        // all_ceiling_panels=false with omitted indices returns an error
        let err_false = arrange_ceiling_grid(&mut state, &json!({ "all_ceiling_panels": false })).unwrap_err();
        assert!(err_false.contains("all_ceiling_panels=true"), "unexpected err: {err_false}");

        // Non-ceiling index error
        let err_nc = arrange_ceiling_grid(&mut state, &json!({ "indices": [0, 4] })).unwrap_err();
        assert!(err_nc.contains("not a ceiling panel"), "unexpected err: {err_nc}");

        // Duplicate index error
        let err_dup = arrange_ceiling_grid(&mut state, &json!({ "indices": [0, 0] })).unwrap_err();
        assert!(err_dup.contains("duplicate"), "unexpected err: {err_dup}");

        // Does-not-fit error (huge spacing)
        let err_fit =
            arrange_ceiling_grid(&mut state, &json!({ "indices": [0, 1], "rows": 1, "spacing": "20m" })).unwrap_err();
        assert!(err_fit.contains("does not fit"), "unexpected err: {err_fit}");
    }
}
