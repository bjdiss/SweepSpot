//! Quantitative comparison between Room Planner simulation and Measure results.

use super::schema::{
    fin, fin_opt, BandErrorSnapshot, CurveComparisonSnapshot, PeakResidualSnapshot, ScalarComparisonSnapshot,
    SimVsMeasuredSnapshot, SpeakerDistanceComparisonSnapshot,
};
use crate::model::{Options, Position, Ranking};
use sph_core::assess::ComponentKind;
use sph_core::channels::Role;
use sph_core::insights::{bass_grid, correlation};
use sph_core::planner::{Analysis, Layout};

/// Pick the best measured position index to compare against the Room Planner:
/// explicitly selected active position -> ranking leader -> first active -> first overall.
pub fn pick_compare_position(positions: &[Position], selected: Option<usize>, ranking: &Ranking) -> Option<usize> {
    if let Some(i) = selected.filter(|&i| positions.get(i).is_some_and(|p| !p.hidden)) {
        return Some(i);
    }
    if let Some(i) = ranking.ranked.as_ref().map(|r| r.leader).filter(|&i| positions.get(i).is_some_and(|p| !p.hidden))
    {
        return Some(i);
    }
    positions.iter().position(|p| !p.hidden).or_else(|| (!positions.is_empty()).then_some(0))
}

/// Build a full simulated-vs-measured comparison between the Room Planner (`layout`, `analysis`)
/// and a measured [`Position`].
pub fn build_sim_vs_measured(
    layout: &Layout,
    analysis: &Analysis,
    positions: &[Position],
    selected: Option<usize>,
    ranking: &Ranking,
    opts: &Options,
) -> Option<SimVsMeasuredSnapshot> {
    let pos_idx = pick_compare_position(positions, selected, ranking)?;
    let pos = positions.get(pos_idx)?;
    let shown_assess = pos.eval.as_ref().map(|e| e.full_assessment.as_ref().unwrap_or(&e.assessment));
    let sys = shown_assess.and_then(|a| a.system.as_ref());
    let rep = pos.report();
    let bgrid = bass_grid();

    let (measured_source, meas_grid, meas_curve): (String, &[f64], &[f64]) = if let Some(sv) = sys {
        (format!("system_view ({})", sv.label), &sv.grid, &sv.curve_db)
    } else if let Some(sp) = rep.speakers.iter().find(|s| !s.is_sub).or_else(|| rep.speakers.first()) {
        (format!("speaker ({})", sp.label), &bgrid, &sp.bass_db)
    } else {
        ("none".to_string(), &[], &[])
    };

    let target_pairs: Option<&[(f64, f64)]> =
        if analysis.target_curve.len() == analysis.curve.len() { Some(&analysis.target_curve) } else { None };
    let align_band = analysis.scores.bass_band.unwrap_or((40.0, 160.0));
    let system_bass = if !analysis.curve.is_empty() && !meas_grid.is_empty() {
        compare_curves("System bass", &analysis.curve, target_pairs, meas_grid, meas_curve, align_band)
    } else {
        None
    };

    let per_speaker_bass = build_per_speaker_comparisons(layout, analysis, rep, &bgrid, align_band);
    let scalars = build_scalars(layout, analysis, pos, shown_assess, sys);
    let config_mismatches = detect_config_mismatches(layout, analysis, pos, sys, opts);

    Some(SimVsMeasuredSnapshot {
        measured_position_index: pos_idx,
        measured_position_name: pos.name.clone(),
        measured_source,
        system_bass,
        per_speaker_bass,
        scalars,
        config_mismatches,
    })
}

/// Interpolate `(src_grid, src_vals)` at frequency `f` linearly in log-frequency space.
pub fn interp_log_freq(src_grid: &[f64], src_vals: &[f64], f: f64) -> Option<f64> {
    let n = src_grid.len().min(src_vals.len());
    if n == 0 || !f.is_finite() || f <= 0.0 {
        return None;
    }
    if f < src_grid[0] * 0.999 || f > src_grid[n - 1] * 1.001 {
        return None;
    }
    if f <= src_grid[0] {
        return fin(src_vals[0]);
    }
    if f >= src_grid[n - 1] {
        return fin(src_vals[n - 1]);
    }
    let idx = src_grid[..n].partition_point(|&g| g < f);
    if idx == 0 {
        return fin(src_vals[0]);
    }
    let (f0, f1) = (src_grid[idx - 1], src_grid[idx]);
    let (v0, v1) = (src_vals[idx - 1], src_vals[idx]);
    if !v0.is_finite() || !v1.is_finite() || f0 <= 0.0 || f1 <= f0 {
        return None;
    }
    let u = ((f / f0).ln() / (f1 / f0).ln()).clamp(0.0, 1.0);
    fin(v0 + (v1 - v0) * u)
}

/// Compare a simulated `(f_hz, db)` curve against a measured `(meas_grid, meas_db)` curve.
pub fn compare_curves(
    label: &str,
    sim_pairs: &[(f64, f64)],
    target_pairs: Option<&[(f64, f64)]>,
    meas_grid: &[f64],
    meas_db: &[f64],
    align_band: (f64, f64),
) -> Option<CurveComparisonSnapshot> {
    let mut grid_hz = Vec::new();
    let mut sim_raw = Vec::new();
    let mut meas_raw = Vec::new();
    let mut target_raw = Vec::new();

    for (i, &(f, s)) in sim_pairs.iter().enumerate() {
        if !f.is_finite() || !s.is_finite() {
            continue;
        }
        let Some(m) = interp_log_freq(meas_grid, meas_db, f) else { continue };
        grid_hz.push(f);
        sim_raw.push(s);
        meas_raw.push(m);
        if let Some(tp) = target_pairs.and_then(|t| t.get(i)) {
            target_raw.push(fin(tp.1));
        }
    }
    if grid_hz.len() < 3 {
        return None;
    }

    let offset = compute_level_offset(&grid_hz, &sim_raw, &meas_raw, align_band);
    let meas_aligned: Vec<f64> = meas_raw.iter().map(|&m| m + offset).collect();
    let residuals: Vec<f64> = meas_aligned.iter().zip(&sim_raw).map(|(m, s)| m - s).collect();

    let (rms_error_db, mae_db, _) = residual_stats(&residuals);
    let pearson_r = fin(correlation(&sim_raw, &meas_aligned));

    let mut max_over: Option<PeakResidualSnapshot> = None;
    let mut max_under: Option<PeakResidualSnapshot> = None;
    for i in 0..grid_hz.len() {
        let r = residuals[i];
        let pt = PeakResidualSnapshot {
            freq_hz: grid_hz[i],
            delta_db: r,
            simulated_db: sim_raw[i],
            measured_aligned_db: meas_aligned[i],
        };
        if r < 0.0 && max_over.as_ref().is_none_or(|best| r < best.delta_db) {
            max_over = Some(pt.clone());
        }
        if r > 0.0 && max_under.as_ref().is_none_or(|best| r > best.delta_db) {
            max_under = Some(pt);
        }
    }

    let bands = [("Sub-bass", 20.0, 50.0), ("Mid-bass", 50.0, 100.0), ("Upper-bass", 100.0, 250.0)];
    let band_errors: Vec<BandErrorSnapshot> = bands
        .into_iter()
        .filter_map(|(name, lo, hi)| build_band_error(name, lo, hi, &grid_hz, &sim_raw, &meas_aligned, &residuals))
        .collect();

    let overlap_band_hz = (*grid_hz.first().unwrap(), *grid_hz.last().unwrap());
    Some(CurveComparisonSnapshot {
        label: label.to_string(),
        overlap_band_hz,
        level_offset_db: fin(offset),
        rms_error_db,
        mae_db,
        pearson_r,
        max_overpredict: max_over,
        max_underpredict: max_under,
        band_errors,
        grid_hz,
        simulated_db: sim_raw.into_iter().map(fin).collect(),
        measured_aligned_db: meas_aligned.into_iter().map(fin).collect(),
        residual_db: residuals.into_iter().map(fin).collect(),
        target_db: if target_raw.len() == target_pairs.map_or(0, |t| t.len()) && !target_raw.is_empty() {
            Some(target_raw)
        } else if !target_raw.is_empty() {
            Some(target_raw)
        } else {
            None
        },
    })
}

fn compute_level_offset(grid: &[f64], sim: &[f64], meas: &[f64], align_band: (f64, f64)) -> f64 {
    let (lo, hi) = align_band;
    let mut sum = 0.0;
    let mut count = 0usize;
    for i in 0..grid.len() {
        if grid[i] >= lo && grid[i] <= hi {
            sum += sim[i] - meas[i];
            count += 1;
        }
    }
    if count >= 3 {
        return sum / count as f64;
    }
    let total: f64 = sim.iter().zip(meas).map(|(s, m)| s - m).sum();
    total / grid.len().max(1) as f64
}

fn residual_stats(residuals: &[f64]) -> (Option<f64>, Option<f64>, Option<f64>) {
    if residuals.is_empty() {
        return (None, None, None);
    }
    let n = residuals.len() as f64;
    let rms = (residuals.iter().map(|r| r * r).sum::<f64>() / n).sqrt();
    let mae = residuals.iter().map(|r| r.abs()).sum::<f64>() / n;
    let bias = residuals.iter().sum::<f64>() / n;
    (fin(rms), fin(mae), fin(bias))
}

fn build_band_error(
    label: &str,
    lo_hz: f64,
    hi_hz: f64,
    grid: &[f64],
    sim: &[f64],
    meas: &[f64],
    residuals: &[f64],
) -> Option<BandErrorSnapshot> {
    let mut s_sub = Vec::new();
    let mut m_sub = Vec::new();
    let mut r_sub = Vec::new();
    for i in 0..grid.len() {
        if grid[i] >= lo_hz && grid[i] <= hi_hz {
            s_sub.push(sim[i]);
            m_sub.push(meas[i]);
            r_sub.push(residuals[i]);
        }
    }
    if r_sub.is_empty() {
        return None;
    }
    let (rms_error_db, mae_db, mean_bias_db) = residual_stats(&r_sub);
    let pearson_r = if s_sub.len() >= 3 { fin(correlation(&s_sub, &m_sub)) } else { None };
    Some(BandErrorSnapshot {
        label: label.to_string(),
        lo_hz,
        hi_hz,
        sample_count: r_sub.len(),
        rms_error_db,
        mae_db,
        mean_bias_db,
        pearson_r,
    })
}

fn match_speakers_by_role<'a>(
    layout: &'a Layout,
    rep: &'a sph_core::insights::MeasurementReport,
) -> Vec<(usize, &'a sph_core::planner::PlannedSpeaker, &'a sph_core::insights::SpeakerReport)> {
    let mut used = vec![false; rep.speakers.len()];
    let mut matched = Vec::new();
    for (p_idx, sp) in layout.speakers.iter().enumerate() {
        if let Some(m_idx) = rep
            .speakers
            .iter()
            .enumerate()
            .position(|(j, ms)| !used[j] && (ms.role == sp.role || (ms.is_sub && sp.role.is_sub())))
        {
            used[m_idx] = true;
            matched.push((p_idx, sp, &rep.speakers[m_idx]));
        }
    }
    matched
}

fn build_per_speaker_comparisons(
    layout: &Layout,
    analysis: &Analysis,
    rep: &sph_core::insights::MeasurementReport,
    bgrid: &[f64],
    align_band: (f64, f64),
) -> Vec<CurveComparisonSnapshot> {
    let matched = match_speakers_by_role(layout, rep);
    let mut out = Vec::new();
    for (p_idx, _psp, msp) in matched {
        let Some(comp) = analysis.bass_components.iter().find(|c| c.speaker_index == p_idx) else {
            continue;
        };
        let band = msp.bass_band.unwrap_or(align_band);
        let lbl = format!("{} (planner) vs {} (measured)", comp.label, msp.label);
        if let Some(cmp) = compare_curves(&lbl, &comp.curve, None, bgrid, &msp.bass_db, band) {
            out.push(cmp);
        }
    }
    out
}

fn build_scalars(
    layout: &Layout,
    analysis: &Analysis,
    pos: &Position,
    shown_assess: Option<&sph_core::assess::Assessment>,
    sys: Option<&sph_core::assess::SystemView>,
) -> ScalarComparisonSnapshot {
    let rep = pos.report();
    let measured_score_bass = shown_assess
        .and_then(|a| a.component(ComponentKind::BassSmoothness))
        .and_then(|c| c.value)
        .and_then(|v| fin(v * 100.0));
    let measured_score_image =
        shown_assess.and_then(|a| a.component(ComponentKind::Image)).and_then(|c| c.value).and_then(|v| fin(v * 100.0));
    let measured_score_reflections = shown_assess
        .and_then(|a| a.component(ComponentKind::Reflections))
        .and_then(|c| c.value)
        .and_then(|v| fin(v * 100.0));

    let measured_stereo_angle_deg = pos.main().data.geometry.as_ref().and_then(|g| {
        let ch = |r: Role| rep.speakers.iter().find(|s| s.role == r).map(|s| s.channel);
        g.stereo_angle_deg(ch(Role::Left)?, ch(Role::Right)?)
    });

    let sim_strongest = analysis
        .reflections
        .iter()
        .filter(|r| r.delay_ms <= sph_core::planner::EARLY_REFLECTION_MS)
        .max_by(|a, b| a.level_db.total_cmp(&b.level_db));

    let meas_strongest =
        rep.speakers.iter().filter_map(|s| s.early.as_ref()).max_by(|a, b| a.strongest_db.total_cmp(&b.strongest_db));

    let speaker_distances = match_speakers_by_role(layout, rep)
        .into_iter()
        .map(|(p_idx, psp, msp)| {
            let sim_m = psp.pos.dist(&layout.seat);
            let meas_m = msp.distance_m;
            let planner_label = analysis
                .bass_components
                .iter()
                .find(|c| c.speaker_index == p_idx)
                .map_or_else(|| psp.role.name().to_string(), |c| c.label.clone());
            SpeakerDistanceComparisonSnapshot {
                role: psp.role,
                planner_label,
                measured_label: msp.label.clone(),
                simulated_m: fin(sim_m),
                measured_m: fin_opt(meas_m),
                delta_m: meas_m.and_then(|m| fin(m - sim_m)),
            }
        })
        .collect();

    ScalarComparisonSnapshot {
        simulated_score_overall: fin(analysis.scores.overall),
        measured_score_overall: shown_assess.and_then(|a| fin(a.score)),
        simulated_score_bass: fin(analysis.scores.bass),
        measured_score_bass,
        simulated_score_image: fin_opt(analysis.scores.image),
        measured_score_image,
        simulated_score_reflections: fin_opt(analysis.scores.reflections),
        measured_score_reflections,
        simulated_roughness_db: fin(analysis.scores.rough_db),
        measured_roughness_db: sys.and_then(|s| fin(s.roughness_db)),
        simulated_schroeder_hz: fin(analysis.schroeder_hz),
        simulated_crossover_hz: layout
            .speakers
            .iter()
            .any(|s| s.is_active_sub())
            .then(|| analysis.effective_crossover_hz),
        measured_crossover_hz: sys.and_then(|s| fin_opt(s.effective_crossover_hz)),
        simulated_stereo_angle_deg: fin_opt(analysis.stereo_angle_deg),
        measured_stereo_angle_deg: fin_opt(measured_stereo_angle_deg),
        simulated_strongest_early_delay_ms: sim_strongest.and_then(|r| fin(r.delay_ms)),
        simulated_strongest_early_level_db: sim_strongest.and_then(|r| fin(r.level_db)),
        measured_strongest_early_delay_ms: meas_strongest.and_then(|e| fin(e.strongest_delay_ms)),
        measured_strongest_early_level_db: meas_strongest.and_then(|e| fin(e.strongest_db)),
        speaker_distances,
    }
}

fn detect_config_mismatches(
    layout: &Layout,
    analysis: &Analysis,
    pos: &Position,
    sys: Option<&sph_core::assess::SystemView>,
    opts: &Options,
) -> Vec<String> {
    let mut out = Vec::new();
    if layout.eq != opts.assess.eq_plan {
        out.push(format!("EQ plan differs: planner uses {:?}, measure uses {:?}", layout.eq, opts.assess.eq_plan));
    }
    if (layout.bass_shelf_db - opts.assess.target.bass_shelf_db).abs() > 0.25 {
        out.push(format!(
            "Target bass shelf differs: planner {:.1} dB vs measure {:.1} dB",
            layout.bass_shelf_db, opts.assess.target.bass_shelf_db
        ));
    }
    if layout.rating_limits.sanitized() != opts.assess.freq_limits.sanitized() {
        out.push(format!(
            "Rating frequency limits differ: planner ({:?}, {:?}) Hz vs measure ({:?}, {:?}) Hz",
            layout.rating_limits.min_hz,
            layout.rating_limits.max_hz,
            opts.assess.freq_limits.min_hz,
            opts.assess.freq_limits.max_hz
        ));
    }
    let planner_subs = layout.speakers.iter().filter(|s| s.is_active_sub()).count();
    let measured_subs = pos.report().speakers.iter().filter(|s| s.is_sub).count();
    let planner_mains = layout.speakers.iter().filter(|s| !s.role.is_sub()).count();
    let measured_mains = pos.report().speakers.iter().filter(|s| !s.is_sub).count();
    if planner_mains != measured_mains || planner_subs != measured_subs {
        out.push(format!(
            "Speaker layout differs: planner has {planner_mains} mains + {planner_subs} active subs, measured position has {measured_mains} mains + {measured_subs} subs"
        ));
    }
    if planner_subs > 0 && measured_subs > 0 {
        if layout.crossover_mode != opts.assess.crossover_mode {
            out.push(format!(
                "Crossover filter mode differs: planner {:?} vs measure {:?}",
                layout.crossover_mode, opts.assess.crossover_mode
            ));
        }
        let meas_xo = sys.and_then(|s| s.effective_crossover_hz);
        if let Some(m_fc) = meas_xo {
            if (analysis.effective_crossover_hz - m_fc).abs() > 1.0 {
                out.push(format!(
                    "Effective crossover differs: planner {:.0} Hz vs measure {:.0} Hz",
                    analysis.effective_crossover_hz, m_fc
                ));
            }
        } else {
            out.push(format!(
                "Crossover differs: planner applies {:.0} Hz virtual crossover while measure uses in-chain crossover",
                analysis.effective_crossover_hz
            ));
        }
        let meas_auto_align = opts.assess.align_subs && !pos.sub_align_manual;
        if layout.auto_align_subs != meas_auto_align {
            out.push(format!(
                "Subwoofer auto-align differs: planner={} vs measure={}",
                layout.auto_align_subs, meas_auto_align
            ));
        }
    }
    let planner_pts = match layout.area {
        0 => 1,
        1 => 3,
        _ => 5,
    };
    let measured_pts = pos.points().len();
    if planner_pts != measured_pts {
        out.push(format!(
            "Listening area point count differs: planner averages {planner_pts} seat(s), measured position has {measured_pts} mic point(s)"
        ));
    }
    out
}
