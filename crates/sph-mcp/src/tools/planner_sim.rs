//! 3D Room Planner simulation, auto-placement, candidate evaluation, heatmaps, and tip actions.

use crate::compact::{resample_pairs, DEFAULT_CURVE_POINTS};
use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_f64, opt_length_m, opt_str, opt_usize, parse_role};
use crate::tools::live_reload::{attach_live_reload, ensure_desktop_layout_handover, sync_modified_layout_to_desktop};
use serde_json::{json, Value};
use sph_core::acoustics::{self, SimOptions, BAND_LABELS};
use sph_core::layout_file::sanitize_layout;
use sph_core::planner::{
    analyze, auto_place_keeping, blocked_by_objects, heatmap_at_z, preview_layout_for_action, side_heatmap_on_axis,
    side_slice_pos, spacing, KeepDistances, Layout, MapKind, OptimizeWhat, PlannedSpeaker, RoomRules, SideAxis,
    SpacingRules,
};
use sph_core::room::{describe_move, Point3};

pub fn analyze_room_layout(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    if args.get("layout_override").is_none() {
        ensure_desktop_layout_handover(state, args);
    }
    let layout = if let Some(ov) = args.get("layout_override") {
        let mut l: Layout = serde_json::from_value(ov.clone()).map_err(|e| format!("invalid layout_override: {e}"))?;
        sanitize_layout(&mut l);
        l
    } else {
        state.layout.clone()
    };

    let an = analyze(&layout);
    let curve_pts = opt_usize(args, "curve_points").unwrap_or(DEFAULT_CURVE_POINTS);
    let include_3d = opt_bool(args, "include_3d_acoustics", false);

    let acoustics_json = if include_3d {
        let rays = opt_usize(args, "rays").unwrap_or(4000).clamp(256, 20_000);
        state.report_progress(10.0, Some(100.0), "Simulating 3D acoustics...");
        let sim = acoustics::simulate(&layout, &SimOptions { rays, seed: 0x5EED_AC05 }, &state.cancel_flag);
        if sim.is_none() && state.is_cancelled() {
            return Err("cancelled".into());
        }
        state.report_progress(100.0, Some(100.0), "Analysis complete");
        sim.map(|a| {
            let (rt_lo, rt_hi) = acoustics::rt_target(a.volume_m3);
            json!({
                "volume_m3": round_f64(a.volume_m3, 2),
                "surface_m2": round_f64(a.surface_m2, 2),
                "schroeder_hz": round_f64(a.schroeder_hz, 1),
                "rt_mid_s": round_f64(a.rt_mid(), 3),
                "rt_target_s": [round_f64(rt_lo, 2), round_f64(rt_hi, 2)],
                "bands_hz": BAND_LABELS,
                "rt60_s": a.rt60.map(|v| round_f64(v, 3)),
                "edt_s": a.edt.map(|v| round_f64(v, 3)),
                "c50_db": a.c50.map(|v| round_f64(v, 2)),
                "c80_db": a.c80.map(|v| round_f64(v, 2)),
                "dr_db": a.dr_db.map(|v| round_f64(v, 2)),
                "eyring_s": a.eyring.map(|v| round_f64(v, 3)),
                "sabine_s": a.sabine.map(|v| round_f64(v, 3)),
                "speakers": a.speakers.iter().map(|s| json!({
                    "speaker_index": s.speaker,
                    "distance_m": round_f64(s.distance_m, 3),
                    "wall_blocked": s.wall_blocked,
                    "blocked_by_objects": s.blocked_by,
                    "early_reflections": s.reflections.iter().take(12).map(|r| json!({
                        "surface": acoustics::describe_surface(&layout, r),
                        "material": r.material,
                        "delay_ms": round_f64(r.delay_ms, 2),
                        "level_1khz_db": round_f64(r.level_db[3], 2),
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "tips": a.tips.iter().map(|t| json!({
                    "kind": format!("{:?}", t.kind), "text": t.text, "detail": t.detail
                })).collect::<Vec<_>>(),
            })
        })
    } else {
        None
    };

    let sp = spacing(&layout);
    Ok(json!({
        "room": {
            "width_m": layout.room.width,
            "length_m": layout.room.length,
            "height_m": layout.room.height,
            "volume_m3": round_f64(layout.room.volume(), 2),
            "schroeder_hz": round_f64(an.schroeder_hz, 1),
            "effective_crossover_hz": round_f64(an.effective_crossover_hz, 1),
            "blocked_by_objects": blocked_by_objects(&layout),
        },
        "scores": {
            "overall": round_f64(an.scores.overall, 1),
            "bass": round_f64(an.scores.bass, 1),
            "bass_rough_db": round_f64(an.scores.rough_db, 2),
            "bass_band_hz": an.scores.bass_band.map(|(lo, hi)| [round_f64(lo, 1), round_f64(hi, 1)]),
            "consistency": an.scores.consistency.and_then(|v| round_f64(v, 1)),
            "image": an.scores.image.and_then(|v| round_f64(v, 1)),
            "boundary": an.scores.boundary_available.then(|| round_f64(an.scores.boundary, 1)).flatten(),
            "reflections": an.scores.reflections.and_then(|v| round_f64(v, 1)),
        },
        "geometry_checks": {
            "stereo_angle_deg": an.stereo_angle_deg.and_then(|v| round_f64(v, 1)),
            "distance_diff_m": an.distance_diff_m.and_then(|v| round_f64(v, 3)),
            "lr_spacing_m": sp.map(|x| round_f64(x.apart, 3)),
            "mean_to_seat_m": sp.map(|x| round_f64(x.to_seat, 3)),
            "side_wall_gaps_m": sp.map(|x| [round_f64(x.sides.0, 3), round_f64(x.sides.1, 3)]),
            "occluded_speakers": an.occluded.iter().map(|o| json!({
                "speaker_index": o.speaker, "by_object": o.by_object, "loss_db": round_f64(o.loss_db, 1)
            })).collect::<Vec<_>>(),
        },
        "sub_alignments": an.sub_alignments.iter().map(|s| json!({
            "speaker_index": s.speaker_index,
            "delay_ms": round_f64(s.delay_ms, 2),
            "total_delay_ms": round_f64(s.total_delay_ms, 2),
            "invert": s.invert,
            "tune_phase_deg": round_f64(s.tune_phase_deg, 1),
            "gain_db": round_f64(s.gain_db, 2),
            "distance_m": round_f64(s.distance_m, 3),
            "avr_distance_m": round_f64(s.avr_distance_m, 3),
            "phase_at_xo_deg": round_f64(s.phase_deg, 1),
        })).collect::<Vec<_>>(),
        "sub_alignment_summary": {
            "rms_before_db": an.sub_align_rms_before_db.and_then(|v| round_f64(v, 2)),
            "eff_before_db": an.sub_align_eff_before_db.and_then(|v| round_f64(v, 2)),
            "eff_after_db": an.sub_align_eff_after_db.and_then(|v| round_f64(v, 2)),
        },
        "modes": an.modes.iter().map(|m| json!({
            "hz": round_f64(m.hz, 1),
            "indices": m.n,
            "label": m.label,
            "at_seat": round_f64(m.at_seat, 2),
            "t60_s": round_f64(m.t60_s, 3),
        })).collect::<Vec<_>>(),
        "reflections": an.reflections.iter().map(|r| json!({
            "speaker_index": r.speaker,
            "wall": format!("{:?}", r.wall),
            "bounce_m": [round_f64(r.x, 3), round_f64(r.y, 3), round_f64(r.z, 3)],
            "delay_ms": round_f64(r.delay_ms, 2),
            "level_db": round_f64(r.level_db, 2),
            "covered": r.covered,
            "treated": r.treated,
        })).collect::<Vec<_>>(),
        "tips": an.tips.iter().enumerate().map(|(i, t)| json!({
            "tip_index": i,
            "kind": format!("{:?}", t.kind),
            "text": t.text,
            "detail": t.detail,
            "has_action": t.action.is_some(),
            "action_label": t.action.as_ref().map(|a| a.button_label()),
            "expected_delta_pts": t.expected_delta_pts.and_then(|v| round_f64(v, 1)),
        })).collect::<Vec<_>>(),
        "bass_curve": resample_pairs(&an.curve, curve_pts),
        "target_curve": resample_pairs(&an.target_curve, curve_pts),
        "bass_components": an.bass_components.iter().map(|c| json!({
            "speaker_index": c.speaker_index,
            "label": c.label,
            "is_sub": c.is_sub,
            "rough_db": c.rough_db.and_then(|v| round_f64(v, 2)),
        })).collect::<Vec<_>>(),
        "acoustics_3d": acoustics_json,
    }))
}

pub fn auto_place_layout(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let before = state.layout.clone();
    let before_an = analyze(&before);

    let what = OptimizeWhat {
        seat: opt_bool(args, "move_seat", true),
        mains: opt_bool(args, "move_speakers", true),
        subs: opt_bool(args, "move_subs", true),
    };
    let place_panels = opt_bool(args, "place_panels", true);
    let keep = KeepDistances {
        lr: opt_bool(args, "keep_lr_distance", false),
        head: opt_bool(args, "keep_head_distance", false),
    };

    let use_rules = opt_bool(args, "use_spacing_rules", true);
    let rules = if use_rules {
        let mut r = SpacingRules::default();
        if let Some(rv) = args.get("spacing_rules") {
            r = serde_json::from_value(rv.clone()).map_err(|e| format!("invalid spacing_rules: {e}"))?;
        }
        if !opt_bool(args, "usable_room_rules", true) {
            r.room = None;
        } else if r.room.is_none() {
            r.room = Some(RoomRules::default());
        }
        Some(r)
    } else {
        None
    };

    let mut work = before.clone();
    if !opt_bool(args, "respect_pins", true) {
        work.seat_pinned = false;
        for sp in &mut work.speakers {
            sp.pinned = false;
        }
        for o in &mut work.objects {
            o.pinned = false;
        }
    }

    state.report_progress(10.0, Some(100.0), "Optimizing placement...");
    let placed = auto_place_keeping(&work, what, place_panels, keep, rules, &state.cancel_flag)
        .ok_or("auto_place was cancelled or failed")?;
    state.report_progress(100.0, Some(100.0), "Placement complete");
    let after_an = analyze(&placed.layout);

    let mut moves = Vec::new();
    let sdx = placed.layout.seat.x - before.seat.x;
    let sdy = placed.layout.seat.y - before.seat.y;
    if sdx.hypot(sdy) >= 0.01 {
        moves.push(json!({
            "item": "Listening Seat",
            "from_m": [round_f64(before.seat.x, 3), round_f64(before.seat.y, 3), round_f64(before.seat.z, 3)],
            "to_m": [round_f64(placed.layout.seat.x, 3), round_f64(placed.layout.seat.y, 3), round_f64(placed.layout.seat.z, 3)],
            "distance_m": round_f64(sdx.hypot(sdy), 3),
            "instruction": describe_move(sdx, sdy),
        }));
    }
    for (i, (old_sp, new_sp)) in before.speakers.iter().zip(&placed.layout.speakers).enumerate() {
        let dx = new_sp.pos.x - old_sp.pos.x;
        let dy = new_sp.pos.y - old_sp.pos.y;
        if dx.hypot(dy) >= 0.01 {
            moves.push(json!({
                "item": format!("{} (index {})", new_sp.role.name(), i),
                "speaker_index": i,
                "role": new_sp.role.name(),
                "from_m": [round_f64(old_sp.pos.x, 3), round_f64(old_sp.pos.y, 3), round_f64(old_sp.pos.z, 3)],
                "to_m": [round_f64(new_sp.pos.x, 3), round_f64(new_sp.pos.y, 3), round_f64(new_sp.pos.z, 3)],
                "distance_m": round_f64(dx.hypot(dy), 3),
                "instruction": describe_move(dx, dy),
            }));
        }
    }

    let apply = opt_bool(args, "apply", true);
    let live = if apply {
        if placed.layout != state.layout {
            state.push_layout_undo();
        }
        state.layout = placed.layout.clone();
        sync_modified_layout_to_desktop(state, args)?
    } else {
        None
    };

    Ok(attach_live_reload(
        json!({
            "applied": apply,
            "before_score": round_f64(before_an.scores.overall, 1),
            "after_score": round_f64(after_an.scores.overall, 1),
            "score_delta": round_f64(after_an.scores.overall - before_an.scores.overall, 1),
            "bass_rough_before_db": round_f64(before_an.scores.rough_db, 2),
            "bass_rough_after_db": round_f64(after_an.scores.rough_db, 2),
            "panels_moved": placed.panels_moved,
            "reflections_drop_db": round_f64(placed.reflections_drop_db, 2),
            "spacing_result": format!("{:?}", placed.spacing),
            "way_cleared": placed.way_cleared,
            "moves": moves,
            "after_speakers": placed.layout.speakers.iter().enumerate().map(|(i, s)| json!({
                "index": i,
                "role": s.role.name(),
                "x_m": round_f64(s.pos.x, 3),
                "y_m": round_f64(s.pos.y, 3),
                "z_m": round_f64(s.pos.z, 3),
            })).collect::<Vec<_>>(),
            "after_seat": {
                "x_m": round_f64(placed.layout.seat.x, 3),
                "y_m": round_f64(placed.layout.seat.y, 3),
                "z_m": round_f64(placed.layout.seat.z, 3),
            }
        }),
        live,
    ))
}

pub fn evaluate_candidate_positions(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let target = opt_str(args, "target").unwrap_or("speaker").to_ascii_lowercase();
    let candidates = args
        .get("candidates")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or("evaluate_candidate_positions requires non-empty 'candidates' array")?;

    let base_an = analyze(&state.layout);
    let mirror = opt_bool(args, "mirror_pair", false);
    let add_role = opt_str(args, "add_role").map(parse_role).transpose()?;
    let speaker_index = opt_usize(args, "speaker_index");

    let mut ranked: Vec<(f64, Layout, Value)> = Vec::with_capacity(candidates.len());
    for (ci, item) in candidates.iter().enumerate() {
        let obj = item.as_object().ok_or("candidate entries must be objects with x, y (optional z, label)")?;
        let x = obj.get("x").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or("candidate missing finite x")?;
        let y = obj.get("y").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or("candidate missing finite y")?;
        let z_opt = obj.get("z").and_then(Value::as_f64).filter(|v| v.is_finite());
        let label = obj
            .get("label")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Spot {}", ci + 1));

        let mut cand = state.layout.clone();
        match target.as_str() {
            "seat" => {
                cand.seat = Point3::new(x, y, z_opt.unwrap_or(cand.seat.z));
            }
            "new_speaker" => {
                let role = add_role.unwrap_or(sph_core::channels::Role::Sub);
                let def_z = if role.is_sub() { 0.25 } else { 0.9 };
                cand.speakers.push(PlannedSpeaker::new(role, Point3::new(x, y, z_opt.unwrap_or(def_z))));
            }
            "speaker" => {
                let idx = speaker_index.ok_or("target='speaker' requires 'speaker_index'")?;
                if idx >= cand.speakers.len() {
                    return Err(format!("speaker_index {idx} out of range (0..{})", cand.speakers.len()));
                }
                let old_z = cand.speakers[idx].pos.z;
                let p = Point3::new(x, y, z_opt.unwrap_or(old_z));
                cand.speakers[idx].pos = p;
                if mirror {
                    if let Some(m_idx) = cand.mirror_of(idx) {
                        cand.speakers[m_idx].pos = cand.mirror_point(p);
                    }
                }
            }
            other => return Err(format!("unknown target '{other}' (expected speaker, new_speaker, seat)")),
        }
        sanitize_layout(&mut cand);
        let an = analyze(&cand);
        let blocked = blocked_by_objects(&cand);
        let entry = json!({
            "candidate_index": ci,
            "label": label,
            "x_m": round_f64(x, 3),
            "y_m": round_f64(y, 3),
            "z_m": z_opt.and_then(|v| round_f64(v, 3)),
            "overall_score": round_f64(an.scores.overall, 1),
            "delta_vs_current": round_f64(an.scores.overall - base_an.scores.overall, 1),
            "bass_score": round_f64(an.scores.bass, 1),
            "bass_rough_db": round_f64(an.scores.rough_db, 2),
            "boundary_score": an.scores.boundary_available.then(|| round_f64(an.scores.boundary, 1)).flatten(),
            "reflections_score": an.scores.reflections.and_then(|v| round_f64(v, 1)),
            "effective_crossover_hz": round_f64(an.effective_crossover_hz, 1),
            "blocked_by_objects": blocked,
            "sub_alignments": an.sub_alignments.iter().map(|s| json!({
                "speaker_index": s.speaker_index,
                "delay_ms": round_f64(s.delay_ms, 2),
                "invert": s.invert,
                "gain_db": round_f64(s.gain_db, 2),
            })).collect::<Vec<_>>(),
        });
        ranked.push((an.scores.overall, cand, entry));
    }

    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let apply_best = opt_bool(args, "apply_best", false);
    let mut live = None;
    if apply_best {
        if let Some((_, best_layout, _)) = ranked.first() {
            if *best_layout != state.layout {
                state.push_layout_undo();
            }
            state.layout = best_layout.clone();
            live = sync_modified_layout_to_desktop(state, args)?;
        }
    }

    Ok(attach_live_reload(
        json!({
            "baseline_score": round_f64(base_an.scores.overall, 1),
            "baseline_bass_rough_db": round_f64(base_an.scores.rough_db, 2),
            "applied_best": apply_best,
            "ranked_candidates": ranked.into_iter().map(|(_, _, v)| v).collect::<Vec<_>>(),
        }),
        live,
    ))
}

pub fn compute_room_heatmap(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let kind = match opt_str(args, "kind").unwrap_or("seat").to_ascii_lowercase().as_str() {
        "seat" => MapKind::Seat,
        "speaker" => {
            let idx = opt_usize(args, "speaker_index").ok_or("kind='speaker' requires 'speaker_index'")?;
            if idx >= state.layout.speakers.len() {
                return Err(format!("speaker_index {idx} out of range"));
            }
            MapKind::Speaker { index: idx, mirror: opt_bool(args, "mirror", false) }
        }
        "frequency" | "mode" | "wave" => {
            let hz = opt_f64(args, "freq_hz").unwrap_or(45.0).clamp(15.0, 300.0);
            MapKind::Frequency { hz }
        }
        "clarity" | "c50" => MapKind::Clarity,
        other => return Err(format!("unknown heatmap kind '{other}' (expected seat, speaker, frequency, clarity)")),
    };
    let cells_per_m = opt_f64(args, "cells_per_m").unwrap_or(3.0).clamp(1.0, 8.0);
    let include_grid = opt_bool(args, "include_grid", false);
    let top_n = opt_usize(args, "top_spots").unwrap_or(5).clamp(1, 20);
    match opt_str(args, "view").unwrap_or("top").to_ascii_lowercase().as_str() {
        "top" => {}
        "side" => return compute_side_heatmap(state, kind, cells_per_m, include_grid, top_n, args),
        other => return Err(format!("unknown heatmap view '{other}' (expected top, side)")),
    }
    let slice_z = opt_f64(args, "slice_z_m");
    state.report_progress(10.0, Some(100.0), "Computing heatmap...");
    let hm = heatmap_at_z(&state.layout, kind, slice_z, cells_per_m, &state.cancel_flag).ok_or_else(|| {
        if state.is_cancelled() { "cancelled" } else { "heatmap computation returned no data" }.to_string()
    })?;

    let w = state.layout.room.width;
    let l = state.layout.room.length;
    let mask = sph_core::planner::MapMask::new(&state.layout, kind);
    let mut ranked_cells: Vec<(f64, f64, f64)> = Vec::with_capacity(hm.values.len());
    for j in 0..hm.ny {
        let y = (j as f64 + 0.5) * l / hm.ny.max(1) as f64;
        for i in 0..hm.nx {
            let v = hm.values[j * hm.nx + i];
            if v.is_finite() {
                let x = (i as f64 + 0.5) * w / hm.nx.max(1) as f64;
                if mask.as_ref().is_some_and(|m| m.margin(x, y) < 0.0) {
                    continue;
                }
                ranked_cells.push((v, x, y));
            }
        }
    }
    ranked_cells.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut distinct_top: Vec<Value> = Vec::new();
    let mut picked_xy: Vec<(f64, f64)> = Vec::new();
    for (v, x, y) in ranked_cells {
        if picked_xy.iter().all(|&(px, py)| (px - x).hypot(py - y) >= 0.45) {
            picked_xy.push((x, y));
            distinct_top.push(json!({ "x_m": round_f64(x, 3), "y_m": round_f64(y, 3), "value": round_f64(v, 3) }));
            if distinct_top.len() >= top_n {
                break;
            }
        }
    }

    let mut out = json!({
        "kind": format!("{:?}", hm.kind),
        "nx": hm.nx,
        "ny": hm.ny,
        "room_width_m": w,
        "room_length_m": l,
        "best_valid_spot_m": hm.best.map(|(x, y)| json!({ "x_m": round_f64(x, 3), "y_m": round_f64(y, 3) })),
        "current_value": hm.current.and_then(|v| round_f64(v, 3)),
        "top_distinct_spots": distinct_top,
        "grid_values": include_grid.then(|| hm.values.iter().map(|&v| round_f64(v, 2)).collect::<Vec<_>>()),
    });
    if opt_bool(args, "include_png", false) {
        let best_norm = hm.best.map(|(bx, by)| (bx / w.max(0.01), by / l.max(0.01)));
        let title = format!("Room Heatmap ({:?})", hm.kind);
        crate::tools::chart_helpers::attach_heatmap_png(
            &mut out,
            &title,
            "Width x (m)",
            "Length y (m)",
            hm.nx,
            hm.ny,
            &hm.values,
            best_norm,
            kind,
            args,
        )?;
    }
    state.report_progress(100.0, Some(100.0), "Heatmap complete");
    Ok(out)
}

fn compute_side_heatmap(
    state: &ServerState,
    kind: MapKind,
    cells_per_m: f64,
    include_grid: bool,
    top_n: usize,
    args: &Value,
) -> Result<Value, String> {
    let layout = &state.layout;
    let (axis, axis_name, horiz_name) = match opt_str(args, "axis").unwrap_or("x").to_ascii_lowercase().as_str() {
        "x" => (SideAxis::X, "x", "y"),
        "y" => (SideAxis::Y, "y", "x"),
        other => return Err(format!("unknown side heatmap axis '{other}' (expected x, y)")),
    };
    let (span, fixed_max) = match axis {
        SideAxis::X => (layout.room.length, layout.room.width),
        SideAxis::Y => (layout.room.width, layout.room.length),
    };
    let raw_slice = opt_length_m(args, &["slice_pos", "slice_pos_m"], Some("slice_pos_cm"))?
        .unwrap_or_else(|| side_slice_pos(layout, kind, axis));
    let slice_pos = raw_slice.clamp(0.02, (fixed_max - 0.02).max(0.02));
    let max_h = layout.room.max_height();
    state.report_progress(10.0, Some(100.0), "Computing side heatmap...");
    let hm = side_heatmap_on_axis(layout, kind, axis, slice_pos, cells_per_m, &state.cancel_flag).ok_or_else(|| {
        if state.is_cancelled() { "cancelled" } else { "side heatmap computation returned no data" }.to_string()
    })?;

    let mut ranked: Vec<(f64, f64, f64)> = Vec::with_capacity(hm.values.len());
    for j in 0..hm.ny {
        let z = max_h - (j as f64 + 0.5) * max_h / hm.ny.max(1) as f64;
        for i in 0..hm.nx {
            let v = hm.values[j * hm.nx + i];
            if v.is_finite() {
                let u = (i as f64 + 0.5) * span / hm.nx.max(1) as f64;
                ranked.push((v, u, z));
            }
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut top_spots: Vec<Value> = Vec::new();
    let mut picked: Vec<(f64, f64)> = Vec::new();
    for (v, u, z) in ranked {
        if picked.iter().all(|&(pu, pz)| (pu - u).hypot(pz - z) >= 0.35) {
            picked.push((u, z));
            let (x, y) = match axis {
                SideAxis::X => (slice_pos, u),
                SideAxis::Y => (u, slice_pos),
            };
            top_spots.push(json!({
                "x_m": round_f64(x, 3),
                "y_m": round_f64(y, 3),
                "z_m": round_f64(z, 3),
                "value": round_f64(v, 3),
            }));
            if top_spots.len() >= top_n {
                break;
            }
        }
    }

    let mut out = json!({
        "view": "side",
        "kind": format!("{:?}", hm.kind),
        "axis": axis_name,
        "slice_pos_m": round_f64(slice_pos, 3),
        "horizontal_axis": horiz_name,
        "horizontal_span_m": round_f64(span, 3),
        "max_height_m": round_f64(max_h, 3),
        "nx": hm.nx,
        "ny": hm.ny,
        "best_valid_spot_m": hm.best.map(|(u, z)| {
            let (x, y) = match axis {
                SideAxis::X => (slice_pos, u),
                SideAxis::Y => (u, slice_pos),
            };
            json!({ "x_m": round_f64(x, 3), "y_m": round_f64(y, 3), "z_m": round_f64(z, 3) })
        }),
        "current_value": hm.current.and_then(|v| round_f64(v, 3)),
        "top_distinct_spots": top_spots,
        "grid_values": include_grid.then(|| hm.values.iter().map(|&v| round_f64(v, 2)).collect::<Vec<_>>()),
    });
    if opt_bool(args, "include_png", false) {
        let best_norm = hm.best.map(|(u, z)| (u / span.max(0.01), (max_h - z) / max_h.max(0.01)));
        let title = format!("Side Heatmap ({:?}, {axis_name}={slice_pos:.2}m)", hm.kind);
        let x_lbl = format!("{horiz_name} (m)");
        crate::tools::chart_helpers::attach_heatmap_png(
            &mut out,
            &title,
            &x_lbl,
            "Height z (m)",
            hm.nx,
            hm.ny,
            &hm.values,
            best_norm,
            kind,
            args,
        )?;
    }
    state.report_progress(100.0, Some(100.0), "Side heatmap complete");
    Ok(out)
}

pub fn apply_planner_tip(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let tip_index = opt_usize(args, "tip_index").unwrap_or(0);
    let apply = opt_bool(args, "apply", true);
    let base_an = analyze(&state.layout);
    let tip = base_an
        .tips
        .get(tip_index)
        .ok_or_else(|| format!("tip_index {tip_index} out of range (0..{})", base_an.tips.len()))?;
    let action =
        tip.action.as_ref().ok_or_else(|| format!("tip {tip_index} ('{}') has no actionable fix", tip.text))?;
    let next = preview_layout_for_action(&state.layout, action)
        .ok_or_else(|| format!("tip action '{}' does not mutate layout", action.button_label()))?;
    let after_an = analyze(&next);
    let live = if apply {
        if next != state.layout {
            state.push_layout_undo();
        }
        state.layout = next;
        sync_modified_layout_to_desktop(state, args)?
    } else {
        None
    };
    Ok(attach_live_reload(
        json!({
            "tip_index": tip_index,
            "tip_text": tip.text,
            "action_label": action.button_label(),
            "applied": apply,
            "before_score": round_f64(base_an.scores.overall, 1),
            "after_score": round_f64(after_an.scores.overall, 1),
            "score_delta": round_f64(after_an.scores.overall - base_an.scores.overall, 1),
            "bass_rough_before_db": round_f64(base_an.scores.rough_db, 2),
            "bass_rough_after_db": round_f64(after_an.scores.rough_db, 2),
        }),
        live,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::planner::{MapMask, ObjectKind};

    #[test]
    fn mcp11_compute_room_heatmap_top_spots_respect_map_mask() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let mut bed = state.layout.new_object(ObjectKind::Bed);
        bed.x = state.layout.room.width * 0.5;
        bed.y = state.layout.room.length * 0.55;
        state.layout.objects.push(bed);

        let out =
            compute_room_heatmap(&mut state, &json!({ "kind": "seat", "cells_per_m": 2.0, "top_spots": 5 })).unwrap();
        let mask = MapMask::new(&state.layout, MapKind::Seat).unwrap();
        let spots = out["top_distinct_spots"].as_array().unwrap();
        assert!(!spots.is_empty());
        for spot in spots {
            let x = spot["x_m"].as_f64().unwrap();
            let y = spot["y_m"].as_f64().unwrap();
            assert!(mask.margin(x, y) >= -0.002, "spot ({x}, {y}) violated MapMask margin={}", mask.margin(x, y));
        }
    }

    #[test]
    fn auto_place_layout_apply_pushes_undo() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let before = state.layout.clone();
        assert_eq!(state.layout_undo.len(), 0);
        auto_place_layout(&mut state, &json!({ "apply": true, "sync_desktop": false })).unwrap();
        if state.layout != before {
            assert_eq!(state.layout_undo.len(), 1);
            assert_eq!(state.layout_undo[0], before);
        } else {
            assert_eq!(state.layout_undo.len(), 0);
        }
    }

    #[test]
    fn compute_room_heatmap_side_view_axes_and_validation() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        let sx = compute_room_heatmap(
            &mut state,
            &json!({ "view": "side", "axis": "x", "kind": "seat", "cells_per_m": 2.0, "top_spots": 3 }),
        )
        .unwrap();
        assert_eq!(sx["view"], "side");
        assert_eq!(sx["axis"], "x");
        assert_eq!(sx["horizontal_axis"], "y");
        let slice_x = sx["slice_pos_m"].as_f64().unwrap();
        let spots_x = sx["top_distinct_spots"].as_array().unwrap();
        assert!(!spots_x.is_empty());
        for spot in spots_x {
            assert!((spot["x_m"].as_f64().unwrap() - slice_x).abs() < 1e-3);
            assert!(spot["z_m"].as_f64().unwrap() > 0.0);
        }

        let sy = compute_room_heatmap(
            &mut state,
            &json!({ "view": "side", "axis": "y", "kind": "frequency", "freq_hz": 66.0, "slice_pos": "200cm", "cells_per_m": 2.0 }),
        )
        .unwrap();
        assert_eq!(sy["view"], "side");
        assert_eq!(sy["axis"], "y");
        assert_eq!(sy["horizontal_axis"], "x");
        assert!((sy["slice_pos_m"].as_f64().unwrap() - 2.0).abs() < 1e-3);
        let spots_y = sy["top_distinct_spots"].as_array().unwrap();
        assert!(!spots_y.is_empty());
        for spot in spots_y {
            assert!((spot["y_m"].as_f64().unwrap() - 2.0).abs() < 1e-3);
            assert!(spot["z_m"].as_f64().unwrap() > 0.0);
        }

        assert!(compute_room_heatmap(&mut state, &json!({ "view": "diagonal" })).is_err());
        assert!(compute_room_heatmap(&mut state, &json!({ "view": "side", "axis": "z" })).is_err());
    }
}
