//! Extended analysis tools: `analyze_bass_breakdown` (measured & planner) and
//! `fit_room_from_measurement` (modal model calibration + next-move bass map).

use crate::compact::{resample_curve, DEFAULT_CURVE_POINTS};
use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{
    assess_options_for_position, build_position_reports, make_take_inputs, opt_bool, opt_f64, opt_str, opt_usize,
    parse_crossover_mode, parse_eq_plan,
};
use crate::tools::live_reload::ensure_desktop_layout_handover;
use serde_json::{json, Value};
use sph_core::assess::assess;
use sph_core::bass_breakdown::{BassBreakdown, ComponentOverride, MeasuredBassContext};
use sph_core::insights::bass_grid;
use sph_core::planner::calibration::build_calibration_from_fit_with_wall;
use sph_core::planner::PlannerBassContext;
use sph_core::room::{
    bass_map, describe_move, fit_in_band, speed_of_sound, Geometry, MapRequest, Point3, PredictMember, RoomFit,
};
use sph_core::session_file::Provenance;
use sph_core::sub_config::clamp_crossover_hz;
use sph_core::sum::{MemberCfg, Xover};
use std::collections::BTreeMap;

pub fn analyze_bass_breakdown(state: &ServerState, args: &Value) -> Result<Value, String> {
    let source = opt_str(args, "source").unwrap_or("measured").to_ascii_lowercase();
    let use_aligned = opt_bool(args, "use_aligned", true);
    let curve_pts = opt_usize(args, "curve_points").unwrap_or(64).min(DEFAULT_CURVE_POINTS);
    let xo_override: Option<Option<f64>> = match args.get("crossover_hz") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => v.as_f64().filter(|f| f.is_finite()).map(|f| Some(clamp_crossover_hz(f))),
    };
    let xo_mode_opt = opt_str(args, "crossover_mode").map(|s| parse_crossover_mode(Some(s))).transpose()?;

    let breakdown = match source.as_str() {
        "planner" => {
            let mut layout = state.layout.clone();
            if let Some(m) = xo_mode_opt {
                layout.crossover_mode = m;
            }
            if !use_aligned {
                layout.auto_align_subs = false;
            }
            let ctx =
                PlannerBassContext::new(&layout).ok_or("active room layout has no active bass speakers/subwoofers")?;
            let overrides = parse_component_overrides(args.get("overrides"), ctx.component_count());
            let fc_ov = xo_override.flatten();
            ctx.evaluate(&overrides, fc_ov)
        }
        "measured" => {
            let pos_idx = state.resolve_position_index(args.get("position"))?;
            let pos = state.position(pos_idx)?;
            let cal = state.active_calibration();
            let reports = build_position_reports(pos, cal, args)?;
            let takes = make_take_inputs(pos, &reports, cal);
            let opts = assess_options_for_position(state, pos, args)?;
            let ctx = MeasuredBassContext::new(&pos.name, &takes, &opts, None)
                .ok_or("could not build measured bass breakdown (no bass members)")?;
            let overrides = parse_component_overrides(args.get("overrides"), ctx.component_count());
            let mode = xo_mode_opt.unwrap_or(opts.crossover_mode);
            ctx.evaluate_with_config(&overrides, use_aligned, xo_override, mode, &opts.manual_subs)
        }
        other => return Err(format!("unknown source '{other}' (expected measured or planner)")),
    };

    Ok(serialize_bass_breakdown(&breakdown, curve_pts))
}

fn parse_component_overrides(val: Option<&Value>, count: usize) -> Vec<ComponentOverride> {
    let mut out = vec![ComponentOverride::default(); count];
    let Some(arr) = val.and_then(Value::as_array) else {
        return out;
    };
    for (i, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else { continue };
        let idx = obj.get("index").and_then(Value::as_u64).map(|v| v as usize).unwrap_or(i);
        if idx >= count {
            continue;
        }
        out[idx] = ComponentOverride {
            enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            gain_db: obj
                .get("gain_db")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .clamp(-24.0, 12.0),
            delay_ms: obj
                .get("delay_ms")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .clamp(-25.0, 25.0),
            invert: obj.get("invert").and_then(Value::as_bool).unwrap_or(false),
        };
    }
    out
}

fn serialize_bass_breakdown(b: &BassBreakdown, curve_pts: usize) -> Value {
    json!({
        "source": b.source_label,
        "band_hz": [round_f64(b.band.0, 1), round_f64(b.band.1, 1)],
        "crossover_hz": b.crossover_hz.and_then(|v| round_f64(v, 1)),
        "active_count": b.active_count,
        "has_overrides": b.has_overrides,
        "roughness_db": round_f64(b.roughness_db, 2),
        "baseline_roughness_db": round_f64(b.baseline_roughness_db, 2),
        "mean_interference_db": round_f64(b.mean_interference_db, 2),
        "worst_cancellation": b.worst_cancellation.map(|(f, d)| json!({
            "freq_hz": round_f64(f, 1), "cancellation_db": round_f64(d, 2)
        })),
        "note": b.note,
        "coherent_sum_curve": resample_curve(&b.grid, &b.coherent_sum_db, curve_pts),
        "power_sum_curve": resample_curve(&b.grid, &b.power_sum_db, curve_pts),
        "interference_curve": resample_curve(&b.grid, &b.interference_db, curve_pts),
        "components": b.components.iter().map(|c| json!({
            "id": c.id,
            "label": c.label,
            "short_label": c.short_label,
            "is_sub": c.is_sub,
            "enabled": c.enabled,
            "verdict": format!("{:?}", c.verdict),
            "roughness_delta_db": c.roughness_delta_db.and_then(|v| round_f64(v, 2)),
            "base_delay_ms": round_f64(c.base_delay_ms, 2),
            "base_gain_db": round_f64(c.base_gain_db, 2),
            "base_invert": c.base_invert,
            "worst_cancel": c.worst_cancel.map(|(f, d)| json!({ "freq_hz": round_f64(f, 1), "delta_db": round_f64(d, 2) })),
            "best_boost": c.best_boost.map(|(f, d)| json!({ "freq_hz": round_f64(f, 1), "delta_db": round_f64(d, 2) })),
            "curve": resample_curve(&b.grid, &c.curve_db, curve_pts),
        })).collect::<Vec<_>>(),
    })
}

pub fn fit_room_from_measurement(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let include_sim = opt_bool(args, "include_sim_vs_measured", true);
    if args.get("geometry").is_none() || include_sim {
        ensure_desktop_layout_handover(state, args);
    }

    let (fit, roles_map, pos_name, take_c, fit_band, report0, assessment) = {
        let pos = state.position(pos_idx)?;
        let cal = state.active_calibration();
        let reports = build_position_reports(pos, cal, args)?;
        let rep = &reports[0];
        let take = &pos.takes[0];

        let geom: Geometry = if let Some(gv) = args.get("geometry") {
            serde_json::from_value(gv.clone()).map_err(|e| format!("invalid geometry: {e}"))?
        } else if let Some(g) = take.geometry.as_ref().or(state.session.geometry.as_ref()) {
            g.clone()
        } else {
            geometry_from_active_layout(state)
        };

        let mut measured: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
        let mut roles_map: BTreeMap<usize, sph_core::channels::Role> = BTreeMap::new();
        for sp in &rep.speakers {
            if !sp.bass_db.is_empty() {
                measured.insert(sp.channel, sp.bass_db.clone());
                roles_map.insert(sp.channel, sp.role);
            }
        }
        let c = opt_f64(args, "temperature_c")
            .or(take.provenance.temperature_c)
            .map(speed_of_sound)
            .unwrap_or(sph_core::SPEED_OF_SOUND);
        let lo = opt_f64(args, "band_min_hz").unwrap_or(25.0).clamp(20.0, 120.0);
        let hi = opt_f64(args, "band_max_hz").unwrap_or(250.0).clamp(lo + 20.0, 300.0);
        let grid = bass_grid();
        let fit = fit_in_band(&geom, &grid, &measured, c, (lo, hi))
            .ok_or("modal room fit failed (ensure room geometry includes the measured speaker channels)")?;

        let assessment = if include_sim && state.layout.speakers.iter().any(|s| !s.disabled) {
            let aopts = assess_options_for_position(state, pos, args)?;
            Some(assess(&make_take_inputs(pos, &reports, cal), &aopts))
        } else {
            None
        };
        let report0 = reports.into_iter().next();
        (fit, roles_map, pos.name.clone(), c, (lo, hi), report0, assessment)
    };

    let apply_to_planner = opt_bool(args, "apply_to_planner", false);
    let mut calibration_summary = Value::Null;
    let mut live_layout = None;
    if apply_to_planner {
        let wall = state.layout.wall_construction;
        let cal_obj = build_calibration_from_fit_with_wall(
            &fit,
            &roles_map,
            wall,
            &state.layout.objects,
            &state.layout.panel_types,
            pos_name.clone(),
            fit_band,
            Provenance::now(),
        );
        calibration_summary = json!({
            "applied": true,
            "quality_kind": cal_obj.quality_kind(),
            "matches_planner_room": cal_obj.matches_room(state.layout.room),
            "measured_rt60_s": round_f64(cal_obj.measured_rt60_s, 3),
            "base_rt60_s": round_f64(cal_obj.base_rt60_s, 3),
            "has_curves": cal_obj.has_curves(),
        });
        state.push_layout_undo();
        state.layout.calibration = Some(cal_obj);
        live_layout = crate::tools::live_reload::sync_modified_layout_to_desktop(state, args)?;
    }

    let sim_vs_measured = match (&report0, &assessment) {
        (Some(rep), Some(assess_val)) => {
            crate::tools::sim_compare::build_sim_vs_measured(&state.layout, rep, assess_val, Some(fit.model.rt60_s))
        }
        _ => Value::Null,
    };

    let map_json = build_next_move_map(&fit, &roles_map, args)?;

    Ok(crate::tools::live_reload::attach_live_reload(
        json!({
            "position_index": pos_idx,
            "position_name": pos_name,
            "speed_of_sound_mps": round_f64(take_c, 2),
            "room": {
                "width_m": fit.geometry.room.width,
                "length_m": fit.geometry.room.length,
                "height_m": fit.geometry.room.height,
            },
            "fitted_rt60_s": round_f64(fit.model.rt60_s, 3),
            "residual_db": round_f64(fit.residual_db, 2),
            "channels_fitted": fit.corrections.keys().copied().collect::<Vec<_>>(),
            "planner_calibration": calibration_summary,
            "next_move_map": map_json,
            "sim_vs_measured": sim_vs_measured,
        }),
        live_layout,
    ))
}

/// Optional next-move bass map for one channel (e.g. moving a sub or mirrored L/R pair).
fn build_next_move_map(
    fit: &RoomFit,
    roles_map: &BTreeMap<usize, sph_core::channels::Role>,
    args: &Value,
) -> Result<Option<Value>, String> {
    let Some(move_ch) = opt_usize(args, "suggest_move_channel") else {
        return Ok(None);
    };
    let mirror_ch = opt_usize(args, "mirror_channel");
    let eq_plan = parse_eq_plan(opt_str(args, "eq_plan"))?;
    let fc = opt_f64(args, "crossover_hz");
    let members: Vec<PredictMember> = fit
        .geometry
        .speakers
        .iter()
        .map(|(&ch, &pos)| {
            let is_sub = roles_map.get(&ch).is_some_and(|r| r.is_sub());
            let xover = match (fc, is_sub) {
                (Some(f), true) => Xover::LowPass(f),
                (Some(f), false) => Xover::HighPass(f),
                _ => Xover::None,
            };
            PredictMember { channel: ch, pos, cfg: MemberCfg { xover, ..MemberCfg::default() } }
        })
        .collect();
    let pts = vec![fit.geometry.listener];
    let step_m = opt_f64(args, "step_m").unwrap_or(0.2).clamp(0.1, 0.5);
    let req = MapRequest {
        members: &members,
        moving: move_ch,
        mirror: mirror_ch,
        points: &pts,
        plan: eq_plan,
        band: (30.0, 200.0),
        resolution: (1.0 / step_m).clamp(2.0, 10.0),
        front_only: opt_bool(args, "front_only", false),
    };
    let bmap = bass_map(fit, &req);
    let suggestion = bmap.suggestion.as_ref().map(|s| {
        json!({
            "x_m": round_f64(s.to.x, 3),
            "y_m": round_f64(s.to.y, 3),
            "z_m": round_f64(s.to.z, 3),
            "predicted_roughness_db": round_f64(s.predicted_db, 2),
            "improvement_db": round_f64(bmap.current_db - s.predicted_db, 2),
            "move_instruction": describe_move(s.dx_m, s.dy_m),
        })
    });
    Ok(Some(json!({
        "channel": move_ch,
        "mirror_channel": mirror_ch,
        "current_roughness_db": round_f64(bmap.current_db, 2),
        "suggestion": suggestion,
    })))
}

fn geometry_from_active_layout(state: &ServerState) -> Geometry {
    let mut speakers = BTreeMap::new();
    for (i, sp) in state.layout.speakers.iter().enumerate() {
        if !sp.disabled {
            speakers.insert(i, Point3::new(sp.pos.x, sp.pos.y, sp.pos.z));
        }
    }
    Geometry { room: state.layout.room, listener: state.layout.seat, speakers }
}
