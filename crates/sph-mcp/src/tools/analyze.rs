//! Core measurement analysis tools: `get_position_report`, `compare_positions`,
//! `recommend_crossover`, and `align_subwoofers`.

use crate::compact::{resample_curve, resample_multi, DEFAULT_CURVE_POINTS};
use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{
    assess_options_for_position, build_position_reports, make_take_inputs, opt_bool, opt_f64, opt_str, opt_usize,
    report_options_for_take, serialize_sub_setting,
};
use crate::tools::move_verify::{link_positions_pair, BaselineRef};
use crate::tools::sub_guide::{
    build_hardware_setup_guide, planner_align_subwoofers, planner_recommend_crossover, SubConfigEntry,
};
use serde_json::{json, Value};
use sph_core::assess::{assess, bass_members, within_run_scale};
use sph_core::crossover::{recommend_crossover as core_recommend_crossover, DEFAULT_CANDIDATES_HZ};
use sph_core::groupdelay::{bass_ringing_decays, group_delay, longest_ringing};
use sph_core::insights::build_report_reference_last;
use sph_core::ranking::{common_points, from_pair, from_repeats, pooled_sigma, rank, Candidate, NoiseSample};
use sph_core::response::log_grid;
use sph_core::room::speed_of_sound;
use sph_core::sub_config::{clamp_crossover_hz, CrossoverFilterMode, SubTune};
use sph_core::sum::{align_subs_with_limits, MemberCfg, Prepared, Xover};
use std::collections::BTreeMap;

pub fn get_position_report(state: &ServerState, args: &Value) -> Result<Value, String> {
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let pos = state.position(pos_idx)?;
    let cal = state.active_calibration();
    let reports = build_position_reports(pos, cal, args)?;
    let takes = make_take_inputs(pos, &reports, cal);
    let opts = assess_options_for_position(state, pos, args)?;
    let assessment = assess(&takes, &opts);

    let rep = &reports[0];
    let meas = &pos.takes[0].measurement;
    let c = opt_f64(args, "temperature_c")
        .or(pos.takes[0].provenance.temperature_c)
        .map(speed_of_sound)
        .unwrap_or(sph_core::SPEED_OF_SOUND);
    let curve_pts = opt_usize(args, "curve_points").unwrap_or(DEFAULT_CURVE_POINTS);
    let include_gd = opt_bool(args, "include_group_delay", false);
    let include_ringing = opt_bool(args, "include_ringing_spectrum", false);
    let include_thd = opt_bool(args, "include_thd", true);

    let speakers_json: Vec<Value> = rep
        .speakers
        .iter()
        .map(|s| {
            let mut sp = json!({
                "channel": s.channel,
                "label": s.label,
                "role": s.role.name(),
                "is_sub": s.is_sub,
                "is_reference": s.is_reference,
                "delay_ms": round_f64(s.delay_ms, 2),
                "distance_m": s.distance_m.and_then(|v| round_f64(v, 3)),
                "level_db": round_f64(s.level_db, 2),
                "level_abs_db": round_f64(s.level_abs_db, 2),
                "bass_rough_db": round_f64(s.bass_rough_db, 2),
                "bass_band_hz": s.bass_band.map(|(lo, hi)| [round_f64(lo, 1), round_f64(hi, 1)]),
                "dip": s.dip.map(|f| json!({ "freq_hz": round_f64(f.freq_hz, 1), "level_db": round_f64(f.level_db, 2) })),
                "peak": s.peak.map(|f| json!({ "freq_hz": round_f64(f.freq_hz, 1), "level_db": round_f64(f.level_db, 2) })),
                "snr_db": round_f64(s.snr_db, 1),
                "preference": s.preference.as_ref().map(|p| json!({
                    "score": round_f64(p.score, 2),
                    "nbd_on_db": p.nbd_on_db.and_then(|v| round_f64(v, 2)),
                    "nbd_pir_db": round_f64(p.nbd_pir_db, 2),
                    "lfx_hz": round_f64(p.lfx_hz, 1),
                    "sm_pir": round_f64(p.sm_pir, 3),
                })),
                "tonal": s.tonal.as_ref().map(|t| json!({
                    "target_rms_db": round_f64(t.target_rms_db, 2),
                    "nbd_db": round_f64(t.nbd_db, 2),
                    "tilt_vs_target_db_oct": round_f64(t.tilt_vs_target_db_oct, 2),
                    "quality": round_f64(t.quality(), 3),
                })),
                "early_reflections": s.early.as_ref().map(|e| json!({
                    "strongest_db": round_f64(e.strongest_db, 2),
                    "strongest_delay_ms": round_f64(e.strongest_delay_ms, 2),
                    "strongest_extra_m": round_f64(e.strongest_extra_m, 2),
                    "energy_db": round_f64(e.energy_db, 2),
                    "strong_count": e.strong_count,
                    "quality": round_f64(e.quality(), 3),
                })),
                "ringing": s.ringing.map(|r| json!({
                    "freq_hz": round_f64(r.freq_hz, 1),
                    "decay_ms": round_f64(r.decay_ms, 1),
                })),
                "score": {
                    "overall": round_f64(s.score.total, 1),
                    "bass": s.score.bass.and_then(|v| round_f64(v * 100.0, 1)),
                    "ringing": s.score.ringing.and_then(|v| round_f64(v * 100.0, 1)),
                    "reflections": s.score.reflections.and_then(|v| round_f64(v * 100.0, 1)),
                    "tonal": s.score.tonal.and_then(|v| round_f64(v * 100.0, 1)),
                },
                "hints": s.notes.iter().map(|h| json!({ "kind": format!("{:?}", h.kind), "text": h.text })).collect::<Vec<_>>(),
                "curve": resample_curve(&rep.grid, &s.curve_db, curve_pts),
            });
            if let Some(cap) = meas.capture(s.channel) {
                if include_gd {
                    let gd_grid = log_grid(20.0, 1_000.0, 48);
                    let gd = group_delay(&cap.ir, cap.peak_in_ir, meas.fs, &gd_grid, 6.0);
                    let (fg, series) = resample_multi(&gd_grid, &[&gd.total_ms, &gd.excess_ms], 48);
                    sp["group_delay"] = json!({
                        "freq_hz": fg,
                        "total_ms": series[0],
                        "excess_ms": series[1],
                    });
                }
                if include_ringing {
                    let decays = bass_ringing_decays(&cap.ir, cap.peak_in_ir, meas.fs);
                    let top = longest_ringing(&decays, 5);
                    sp["top_ringing"] = json!(top
                        .iter()
                        .map(|r| json!({ "freq_hz": round_f64(r.freq_hz, 1), "decay_ms": round_f64(r.decay_ms, 1) }))
                        .collect::<Vec<_>>());
                }
            }
            sp
        })
        .collect();

    let system_json = assessment.system.as_ref().map(|sv| {
        let fc = sv.effective_crossover_hz.or(opts.crossover_hz).unwrap_or(80.0);
        json!({
            "label": sv.label,
            "channels": sv.channels,
            "effective_crossover_hz": sv.effective_crossover_hz.and_then(|v| round_f64(v, 1)),
            "band_hz": [round_f64(sv.band.0, 1), round_f64(sv.band.1, 1)],
            "extension_hz": round_f64(sv.extension_hz, 1),
            "roughness_db": round_f64(sv.roughness_db, 2),
            "consistency_db": sv.consistency_db.and_then(|v| round_f64(v, 2)),
            "level_vs_target_db": sv.level_vs_target_db.and_then(|v| round_f64(v, 2)),
            "ringing": sv.ringing.map(|r| json!({ "freq_hz": round_f64(r.freq_hz, 1), "decay_ms": round_f64(r.decay_ms, 1) })),
            "active_subs": sv.active_subs.iter().map(|s| {
                let d = rep.speaker(s.channel).and_then(|sp| sp.distance_m);
                serialize_sub_setting(s, fc, c, d)
            }).collect::<Vec<_>>(),
            "alignment": sv.alignment.as_ref().map(|al| json!({
                "rms_before_db": round_f64(al.rms_before_db, 2),
                "rms_after_db": round_f64(al.rms_after_db, 2),
                "efficiency_before_db": round_f64(al.efficiency_before_db, 2),
                "efficiency_after_db": round_f64(al.efficiency_after_db, 2),
            })),
            "notes": sv.notes,
            "curve": resample_curve(&sv.grid, &sv.curve_db, curve_pts.min(96)),
            "power_sum_curve": resample_curve(&sv.grid, &sv.power_sum_db, curve_pts.min(96)),
        })
    });

    let mut out = json!({
        "position_index": pos_idx,
        "position_name": pos.name,
        "note": pos.note,
        "takes_count": assessment.takes,
        "points": assessment.points,
        "overall_score": round_f64(assessment.score, 1),
        "components": assessment.components.iter().map(|comp| json!({
            "kind": format!("{:?}", comp.kind),
            "label": comp.kind.label(),
            "weight": comp.kind.weight(),
            "score": comp.value.and_then(|v| round_f64(v * 100.0, 1)),
            "detail": comp.detail,
        })).collect::<Vec<_>>(),
        "system_bass": system_json,
        "speakers": speakers_json,
        "pairs": rep.pairs.iter().map(|p| json!({
            "name": p.name,
            "distance_diff_cm": round_f64(p.distance_diff_cm, 1),
            "level_diff_db": round_f64(p.level_diff_db, 2),
            "response_diff_db": round_f64(p.response_diff_db, 2),
            "symmetry_score": round_f64(p.symmetry * 100.0, 1),
            "notes": p.notes,
        })).collect::<Vec<_>>(),
        "channel_settings": rep.channel_settings.iter().map(|cs| json!({
            "channel": cs.channel,
            "label": cs.label,
            "distance_m": cs.distance_m.and_then(|v| round_f64(v, 3)),
            "delay_ms": round_f64(cs.delay_ms, 2),
            "trim_db": round_f64(cs.trim_db, 2),
        })).collect::<Vec<_>>(),
        "shared_sub": rep.shared_sub.map(|d| json!({
            "detected": d.detected,
            "common_mode_db": round_f64(d.common_mode_db, 1),
            "upper_diff_db": round_f64(d.upper_diff_db, 1),
            "deep_corr": round_f64(d.deep_corr, 3),
            "estimated_crossover_hz": d.estimated_crossover_hz.and_then(|v| round_f64(v, 1)),
        })),
        "thd": include_thd.then(|| meas.thd.iter().map(|t| json!({
            "freq_hz": round_f64(t.freq_hz, 1),
            "percent": round_f64(t.percent, 2),
            "noise_limited": t.noise_limited,
        })).collect::<Vec<_>>()),
        "chain_notes": rep.chain_notes,
        "warnings": rep.warnings,
        "diagnostics": {
            "clock_drift_ppm": round_f64(rep.clock_drift_ppm, 2),
            "latency_ms": round_f64(rep.latency_ms, 2),
            "repeatability_db": rep.repeatability_db.and_then(|v| round_f64(v, 2)),
            "min_snr_db": round_f64(rep.min_snr_db, 1),
            "input_peak_dbfs": round_f64(rep.input_peak_dbfs, 2),
        }
    });
    if opt_bool(args, "include_png", false) {
        crate::tools::chart_helpers::attach_position_report_png(&mut out, rep, &assessment, &opts.target, args)?;
    }
    Ok(out)
}

pub fn compare_positions(state: &ServerState, args: &Value) -> Result<Value, String> {
    let include_hidden = opt_bool(args, "include_hidden", false);
    let indices: Vec<usize> = match args.get("positions").and_then(Value::as_array) {
        Some(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(state.resolve_position_index(Some(item))?);
            }
            out
        }
        None => state
            .session
            .positions
            .iter()
            .enumerate()
            .filter(|(_, p)| (include_hidden || !p.hidden) && !p.takes.is_empty())
            .map(|(i, _)| i)
            .collect(),
    };
    if indices.is_empty() {
        return Err("no measured positions available to compare".into());
    }

    let cal = state.active_calibration();
    let mut point_sets: Vec<Vec<usize>> = Vec::with_capacity(indices.len());
    for &idx in &indices {
        let mut pts: Vec<usize> = state.session.positions[idx].takes.iter().map(|t| t.point).collect();
        pts.sort_unstable();
        pts.dedup();
        point_sets.push(pts);
    }
    let shared_pts = common_points(&point_sets);

    let mut noise_samples: Vec<NoiseSample> = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::with_capacity(indices.len());
    let mut summaries: Vec<Value> = Vec::with_capacity(indices.len());

    for &idx in &indices {
        let pos = &state.session.positions[idx];
        let reports = build_position_reports(pos, cal, args)?;
        let opts = assess_options_for_position(state, pos, args)?;
        let all_takes: Vec<(usize, _)> = make_take_inputs(pos, &reports, cal).into_iter().enumerate().collect();

        let filtered: Vec<_> = if !shared_pts.is_empty() {
            all_takes.iter().copied().filter(|(_, t)| shared_pts.contains(&t.point)).collect()
        } else {
            all_takes.clone()
        };
        let eval_pairs = if filtered.is_empty() { &all_takes } else { &filtered };
        let eval_takes: Vec<_> = eval_pairs.iter().map(|(_, t)| *t).collect();
        let a = assess(&eval_takes, &opts);

        // Estimate single-take score noise from repeat takes and reference_last.
        let mut by_pt: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
        for &(orig_ti, t) in eval_pairs {
            let single = assess(&[t], &opts);
            by_pt.entry(t.point).or_default().push(single.score);
            if let Ok(ropts) = report_options_for_take(&pos.takes[orig_ti], args) {
                if let Some((alt_m, alt_r)) = build_report_reference_last(t.measurement, t.report, cal, &ropts) {
                    let alt_in = sph_core::assess::TakeInput {
                        measurement: &alt_m,
                        report: &alt_r,
                        calibration: cal,
                        point: t.point,
                    };
                    let alt_score = assess(&[alt_in], &opts).score;
                    let scale = within_run_scale(t.report);
                    let mut sample = from_pair(single.score, alt_score);
                    sample.sigma *= scale;
                    noise_samples.push(sample);
                }
            }
        }
        for scores in by_pt.values() {
            if let Some(sample) = from_repeats(scores) {
                noise_samples.push(sample);
            }
        }

        let n_pts = by_pt.len().max(1);
        let avg_repeats = eval_takes.len() as f64 / n_pts as f64;
        candidates.push(Candidate { score: a.score, repeats: avg_repeats, points: n_pts });
        let sp_summary: Vec<Value> = reports
            .first()
            .map(|rep| {
                rep.speakers
                    .iter()
                    .map(|s| {
                        json!({
                            "channel": s.channel,
                            "label": s.label,
                            "role": s.role.name(),
                            "score": round_f64(s.score.total, 1),
                            "bass_rough_db": round_f64(s.bass_rough_db, 2),
                            "dip": s.dip.map(|d| json!({ "freq_hz": round_f64(d.freq_hz, 1), "level_db": round_f64(d.level_db, 2) })),
                            "peak": s.peak.map(|p| json!({ "freq_hz": round_f64(p.freq_hz, 1), "level_db": round_f64(p.level_db, 2) })),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        summaries.push(json!({
            "position_index": idx,
            "name": pos.name,
            "note": pos.note,
            "score": round_f64(a.score, 2),
            "takes_used": eval_takes.len(),
            "points_used": a.points,
            "bass_roughness_db": a.system.as_ref().and_then(|s| round_f64(s.roughness_db, 2)),
            "bass_consistency_db": a.system.as_ref().and_then(|s| s.consistency_db).and_then(|v| round_f64(v, 2)),
            "bass_extension_hz": a.system.as_ref().and_then(|s| round_f64(s.extension_hz, 1)),
            "ringing_ms": a.system.as_ref().and_then(|s| s.ringing).and_then(|r| round_f64(r.decay_ms, 1)),
            "speakers": sp_summary,
        }));
    }

    let sigma_take = pooled_sigma(&noise_samples);
    let ranked = rank(&candidates, sigma_take, 0x5EE9_5907).ok_or("ranking produced no result")?;
    let mut rows: Vec<(f64, Value)> = summaries
        .into_iter()
        .enumerate()
        .map(|(i, mut obj)| {
            obj["sigma"] = json!(round_f64(ranked.sigma[i], 2));
            obj["p_best"] = json!(round_f64(ranked.p_best[i], 3));
            obj["verdict"] = json!(format!("{:?}", ranked.verdict[i]));
            (candidates[i].score, obj)
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));

    let links: Vec<Value> = if indices.len() >= 2 {
        let base_idx = indices[0];
        let base_pos = &state.session.positions[base_idx];
        let c = base_pos
            .takes
            .first()
            .and_then(|t| t.provenance.temperature_c)
            .map(speed_of_sound)
            .unwrap_or(sph_core::SPEED_OF_SOUND);
        indices[1..]
            .iter()
            .filter_map(|&other_idx| {
                let other_pos = &state.session.positions[other_idx];
                let base_ref = BaselineRef {
                    position_index: base_idx,
                    position_name: &base_pos.name,
                    take: base_pos.takes.first()?,
                    calibration: cal,
                };
                let other_ref = BaselineRef {
                    position_index: other_idx,
                    position_name: &other_pos.name,
                    take: other_pos.takes.first()?,
                    calibration: cal,
                };
                Some(link_positions_pair(&base_ref, &other_ref, c))
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok(json!({
        "common_points": shared_pts,
        "estimated_take_sigma": round_f64(sigma_take, 2),
        "leader_position_index": indices[ranked.leader],
        "leader_name": state.session.positions[indices[ranked.leader]].name,
        "lead_points": round_f64(ranked.lead, 2),
        "lead_sigma": round_f64(ranked.lead_sigma, 2),
        "suggest_repeat": ranked.suggest_repeat,
        "tied_positions": ranked.tied.iter().map(|&i| indices[i]).collect::<Vec<_>>(),
        "ranked": rows.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "acoustic_move_links": links,
    }))
}

fn should_use_planner_sub_source(state: &ServerState, args: &Value) -> Result<bool, String> {
    match opt_str(args, "source").unwrap_or("auto").to_ascii_lowercase().as_str() {
        "planner" | "room" => Ok(true),
        "measured" | "session" => Ok(false),
        "auto" => {
            if args.get("position").is_some() {
                return Ok(false);
            }
            let has_measured_sub = state
                .session
                .positions
                .iter()
                .any(|p| !p.hidden && p.takes.iter().any(|t| t.roles.iter().any(|r| r.is_sub())));
            Ok(!has_measured_sub)
        }
        other => Err(format!("unknown source '{other}' (expected auto, measured, planner)")),
    }
}

pub fn recommend_crossover(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    if should_use_planner_sub_source(state, args)? {
        return planner_recommend_crossover(state, args);
    }
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let pos = state.position(pos_idx)?;
    let cal = state.active_calibration();
    let reports = build_position_reports(pos, cal, args)?;
    let takes = make_take_inputs(pos, &reports, cal);
    let mut opts = assess_options_for_position(state, pos, args)?;
    if opts.crossover_hz.is_none() {
        opts.crossover_hz = Some(80.0);
    }

    let candidates_hz: Vec<f64> = args
        .get("candidates_hz")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_f64).filter(|f| f.is_finite()).collect())
        .filter(|v: &Vec<f64>| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_CANDIDATES_HZ.to_vec());

    let rec = core_recommend_crossover(&takes, &opts, &candidates_hz)
        .ok_or("crossover recommendation requires at least one main speaker and one subwoofer")?;
    let c = opt_f64(args, "temperature_c")
        .or(pos.takes[0].provenance.temperature_c)
        .map(speed_of_sound)
        .unwrap_or(sph_core::SPEED_OF_SOUND);

    let winner_entries: Vec<SubConfigEntry> = rec
        .candidates
        .iter()
        .find(|cand| (cand.freq_hz - rec.recommended_hz).abs() < 0.5)
        .and_then(|cand| cand.alignment.as_ref())
        .map(|al| {
            al.subs
                .iter()
                .map(|s| SubConfigEntry {
                    label: reports[0]
                        .speaker(s.channel)
                        .map_or_else(|| format!("Sub ch {}", s.channel), |sp| sp.label.clone()),
                    delay_ms: s.delay_ms,
                    invert: s.invert,
                    phase_deg: s.phase_deg,
                    gain_db: s.gain_db,
                    physical_distance_m: reports[0].speaker(s.channel).and_then(|sp| sp.distance_m),
                })
                .collect()
        })
        .unwrap_or_default();
    let setup_guide = build_hardware_setup_guide(
        rec.recommended_hz,
        opts.crossover_mode,
        &winner_entries,
        state.hardware.as_ref(),
        c,
        "measured",
    );

    Ok(json!({
        "source": "measured",
        "position_index": pos_idx,
        "position_name": pos.name,
        "recommended_hz": round_f64(rec.recommended_hz, 1),
        "current_is_good": rec.current_is_good,
        "mains_extension_hz": round_f64(rec.mains_extension_hz, 1),
        "mains_safe_floor_hz": round_f64(rec.mains_safe_floor_hz, 1),
        "sub_upper_hz": round_f64(rec.sub_upper_hz, 1),
        "sub_safe_ceiling_hz": round_f64(rec.sub_safe_ceiling_hz, 1),
        "sub_count": rec.sub_count,
        "bass_management_suspected": rec.bass_management_suspected,
        "mains_thd_alert": rec.mains_thd_alert.map(|t| json!({
            "freq_hz": round_f64(t.freq_hz, 1), "percent": round_f64(t.percent, 2)
        })),
        "capability_line": rec.capability_line,
        "summary": rec.summary,
        "warning": rec.warning,
        "hardware_setup_guide": setup_guide,
        "candidates": rec.candidates.iter().map(|cand| json!({
            "freq_hz": round_f64(cand.freq_hz, 1),
            "assess_score": round_f64(cand.assess_score, 1),
            "rank_score": round_f64(cand.rank_score, 1),
            "roughness_db": round_f64(cand.roughness_db, 2),
            "consistency_db": cand.consistency_db.and_then(|v| round_f64(v, 2)),
            "ringing_ms": cand.ringing_ms.and_then(|v| round_f64(v, 1)),
            "summation_db": cand.summation_db.and_then(|v| round_f64(v, 2)),
            "penalty_pts": round_f64(cand.penalty_pts, 2),
            "cautions": cand.cautions.iter().map(|x| x.short_label()).collect::<Vec<_>>(),
            "caution_detail": cand.caution_detail,
            "subs": cand.alignment.as_ref().map(|al| al.subs.iter().map(|s| {
                let d = reports[0].speaker(s.channel).and_then(|sp| sp.distance_m);
                serialize_sub_setting(s, cand.freq_hz, c, d)
            }).collect::<Vec<_>>()),
        })).collect::<Vec<_>>(),
    }))
}

pub fn align_subwoofers(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    if should_use_planner_sub_source(state, args)? {
        return planner_align_subwoofers(state, args);
    }
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let (alignment, crossover_hz, crossover_mode, c_mps, sub_distances, sub_labels, pos_name) = {
        let pos = state.position(pos_idx)?;
        let cal = state.active_calibration();
        let reports = build_position_reports(pos, cal, args)?;
        let opts = assess_options_for_position(state, pos, args)?;
        let (mains, subs) = bass_members(&reports[0]);
        if subs.is_empty() {
            return Err("position has no subwoofer channels to align".into());
        }
        let members: Vec<usize> = mains.iter().chain(&subs).copied().collect();
        let is_sub: Vec<bool> = members.iter().map(|c| subs.contains(c)).collect();
        let fc = clamp_crossover_hz(
            opt_f64(args, "crossover_hz").or(opts.crossover_hz).or(opts.align_crossover_hz).unwrap_or(80.0),
        );
        let apply_virtual_xo = opt_bool(args, "apply_virtual_crossover", opts.crossover_hz.is_some());
        let base: Vec<MemberCfg> = is_sub
            .iter()
            .map(|&sub| {
                let xover = if !apply_virtual_xo {
                    Xover::None
                } else if sub {
                    Xover::LowPass(fc)
                } else if opts.crossover_mode == CrossoverFilterMode::Lr24Both {
                    Xover::HighPass(fc)
                } else {
                    Xover::None
                };
                MemberCfg { delay_ms: 0.0, invert: false, phase_deg: 0.0, gain_db: 0.0, xover }
            })
            .collect();

        // Prepare one FFT per distinct mic point (latest take per point).
        let mut by_pt: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, t) in pos.takes.iter().enumerate() {
            by_pt.insert(t.point, i);
        }
        let prepared: Vec<Prepared> =
            by_pt.values().filter_map(|&ti| Prepared::new(&pos.takes[ti].measurement, &members)).collect();
        if prepared.is_empty() {
            return Err("could not prepare coherent speaker FFTs for alignment".into());
        }
        let refs: Vec<&Prepared> = prepared.iter().collect();
        let cals: Vec<Option<&sph_core::calibration::Calibration>> = vec![cal; refs.len()];
        let sweep_band = pos.takes[0].measurement.sweep_band_hz;
        let al = align_subs_with_limits(&refs, &cals, &base, &is_sub, fc, &opts.target, opts.freq_limits, sweep_band)
            .ok_or("subwoofer alignment failed (insufficient valid data in integration band)")?;

        let c_mps = opt_f64(args, "temperature_c")
            .or(pos.takes[0].provenance.temperature_c)
            .map(speed_of_sound)
            .unwrap_or(sph_core::SPEED_OF_SOUND);
        let dists: BTreeMap<usize, Option<f64>> =
            subs.iter().map(|&ch| (ch, reports[0].speaker(ch).and_then(|s| s.distance_m))).collect();
        let labels: BTreeMap<usize, String> = subs
            .iter()
            .map(|&ch| (ch, reports[0].speaker(ch).map_or_else(|| format!("Sub ch {ch}"), |s| s.label.clone())))
            .collect();
        (al, fc, opts.crossover_mode, c_mps, dists, labels, pos.name.clone())
    };

    let saved = opt_bool(args, "save_to_position", false);
    let live = if saved {
        let pos = state.position_mut(pos_idx)?;
        pos.sub_align_manual = true;
        for s in &alignment.subs {
            pos.manual_subs.insert(
                s.channel,
                SubTune { delay_ms: s.delay_ms, invert: s.invert, phase_deg: s.phase_deg, gain_db: s.gain_db }
                    .clamped(),
            );
        }
        state.autosave_session()?;
        crate::tools::session_sync::sync_modified_session_to_desktop(state, args, false)?
    } else {
        None
    };

    let sub_entries: Vec<SubConfigEntry> = alignment
        .subs
        .iter()
        .map(|s| SubConfigEntry {
            label: sub_labels.get(&s.channel).cloned().unwrap_or_else(|| format!("Sub ch {}", s.channel)),
            delay_ms: s.delay_ms,
            invert: s.invert,
            phase_deg: s.phase_deg,
            gain_db: s.gain_db,
            physical_distance_m: sub_distances.get(&s.channel).copied().flatten(),
        })
        .collect();
    let setup_guide = build_hardware_setup_guide(
        crossover_hz,
        crossover_mode,
        &sub_entries,
        state.hardware.as_ref(),
        c_mps,
        "measured",
    );

    Ok(crate::tools::live_reload::attach_live_reload(
        json!({
            "source": "measured",
            "position_index": pos_idx,
            "position_name": pos_name,
            "crossover_hz": crossover_hz,
            "rms_before_db": round_f64(alignment.rms_before_db, 2),
            "rms_after_db": round_f64(alignment.rms_after_db, 2),
            "rms_improvement_db": round_f64(alignment.rms_before_db - alignment.rms_after_db, 2),
            "efficiency_before_db": round_f64(alignment.efficiency_before_db, 2),
            "efficiency_after_db": round_f64(alignment.efficiency_after_db, 2),
            "saved_to_position": saved,
            "hardware_setup_guide": setup_guide,
            "subwoofers": alignment.subs.iter().map(|s| {
                let d = sub_distances.get(&s.channel).copied().flatten();
                serialize_sub_setting(s, crossover_hz, c_mps, d)
            }).collect::<Vec<_>>(),
        }),
        live,
    ))
}
