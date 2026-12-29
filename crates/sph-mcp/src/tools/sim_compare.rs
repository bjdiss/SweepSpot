//! Quantitative comparison between Room Planner simulation and measured responses.

use crate::safety::round_f64;
use serde_json::{json, Value};
use sph_core::assess::Assessment;
use sph_core::insights::{bass_grid, correlation, MeasurementReport};
use sph_core::planner::{analyze, effective_rt60_s, Analysis, Layout};

struct CurveMetrics {
    level_offset_db: f64,
    correlation_r: Option<f64>,
    rms_error_db: f64,
    max_abs_error_db: f64,
    worst_freq_hz: f64,
    band_sub: Option<f64>,
    band_upper: Option<f64>,
    band_low_mid: Option<f64>,
}

/// Compare the active Room Planner simulation for `layout` against a measured report/assessment.
///
/// `level_offset_db` is the mean `(measured - simulated)` difference across the alignment band;
/// residuals are computed as `(measured - level_offset_db) - simulated`.
pub fn build_sim_vs_measured(
    layout: &Layout,
    rep: &MeasurementReport,
    assessment: &Assessment,
    fitted_rt60_s: Option<f64>,
) -> Value {
    let analysis = analyze(layout);
    build_sim_vs_measured_from_analysis(layout, &analysis, rep, assessment, fitted_rt60_s)
}

fn build_sim_vs_measured_from_analysis(
    layout: &Layout,
    analysis: &Analysis,
    rep: &MeasurementReport,
    assessment: &Assessment,
    fitted_rt60_s: Option<f64>,
) -> Value {
    let bgrid = bass_grid();
    let (measured_source, meas_grid, meas_curve, roughness_measured_db) = pick_measured_source(rep, assessment, &bgrid);
    let align_band = analysis.scores.bass_band.unwrap_or((40.0, 160.0));
    let metrics = if !analysis.curve.is_empty() && !meas_grid.is_empty() {
        compute_curve_metrics(&analysis.curve, meas_grid, meas_curve, align_band)
    } else {
        None
    };

    let rt60_planner_s = effective_rt60_s(layout);
    let corr_r = metrics.as_ref().and_then(|m| m.correlation_r);
    let config_mismatches =
        detect_config_mismatches(layout, analysis, rep, assessment, rt60_planner_s, fitted_rt60_s, corr_r);

    json!({
        "measured_source": measured_source,
        "align_band_hz": [round_f64(align_band.0, 1), round_f64(align_band.1, 1)],
        "level_offset_db": metrics.as_ref().and_then(|m| round_f64(m.level_offset_db, 2)),
        "correlation_r": corr_r.and_then(|r| round_f64(r, 3)),
        "rms_error_db": metrics.as_ref().and_then(|m| round_f64(m.rms_error_db, 2)),
        "max_abs_error_db": metrics.as_ref().and_then(|m| round_f64(m.max_abs_error_db, 2)),
        "worst_freq_hz": metrics.as_ref().and_then(|m| round_f64(m.worst_freq_hz, 1)),
        "band_rms_db": {
            "sub_25_60_hz": metrics.as_ref().and_then(|m| m.band_sub.and_then(|v| round_f64(v, 2))),
            "upper_bass_60_120_hz": metrics.as_ref().and_then(|m| m.band_upper.and_then(|v| round_f64(v, 2))),
            "low_mid_120_250_hz": metrics.as_ref().and_then(|m| m.band_low_mid.and_then(|v| round_f64(v, 2))),
        },
        "roughness_sim_db": round_f64(analysis.scores.rough_db, 2),
        "roughness_measured_db": roughness_measured_db.and_then(|v| round_f64(v, 2)),
        "rt60_planner_s": round_f64(rt60_planner_s, 3),
        "rt60_fitted_s": fitted_rt60_s.and_then(|v| round_f64(v, 3)),
        "config_mismatches": config_mismatches,
    })
}

/// Interpolate `(src_grid, src_vals)` at frequency `f` linearly in log-frequency space.
pub fn interp_log_freq(src_grid: &[f64], src_vals: &[f64], f: f64) -> Option<f64> {
    let n = src_grid.len().min(src_vals.len());
    if n == 0 || !f.is_finite() || f <= 0.0 {
        return None;
    }
    let (g_first, g_last) = (src_grid[0], src_grid[n - 1]);
    if !g_first.is_finite() || !g_last.is_finite() || g_first <= 0.0 || g_last < g_first {
        return None;
    }
    if f < g_first * 0.999 || f > g_last * 1.001 {
        return None;
    }
    if f <= g_first {
        return fin(src_vals[0]);
    }
    if f >= g_last {
        return fin(src_vals[n - 1]);
    }
    let idx = src_grid[..n].partition_point(|&g| g < f);
    if idx == 0 {
        return fin(src_vals[0]);
    }
    let (f0, f1) = (src_grid[idx - 1], src_grid[idx]);
    let (v0, v1) = (src_vals[idx - 1], src_vals[idx]);
    if !f0.is_finite() || !f1.is_finite() || !v0.is_finite() || !v1.is_finite() || f0 <= 0.0 || f1 <= f0 {
        return None;
    }
    let u = ((f / f0).ln() / (f1 / f0).ln()).clamp(0.0, 1.0);
    fin(v0 + (v1 - v0) * u)
}

fn fin(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

fn pick_measured_source<'a>(
    rep: &'a MeasurementReport,
    assessment: &'a Assessment,
    bgrid: &'a [f64],
) -> (String, &'a [f64], &'a [f64], Option<f64>) {
    if let Some(sv) = assessment.system.as_ref() {
        return (format!("system_view ({})", sv.label), &sv.grid, &sv.curve_db, fin(sv.roughness_db));
    }
    if let Some(sp) = rep.speakers.iter().find(|s| !s.is_sub).or_else(|| rep.speakers.first()) {
        return (format!("speaker ({})", sp.label), bgrid, &sp.bass_db, fin(sp.bass_rough_db));
    }
    ("none".to_string(), &[], &[], None)
}

fn compute_curve_metrics(
    sim_curve: &[(f64, f64)],
    meas_grid: &[f64],
    meas_db: &[f64],
    align_band: (f64, f64),
) -> Option<CurveMetrics> {
    let mut grid = Vec::new();
    let mut sim_raw = Vec::new();
    let mut meas_raw = Vec::new();

    for &(f, s) in sim_curve {
        if !f.is_finite() || !s.is_finite() {
            continue;
        }
        let Some(m) = interp_log_freq(meas_grid, meas_db, f) else { continue };
        grid.push(f);
        sim_raw.push(s);
        meas_raw.push(m);
    }
    if grid.is_empty() {
        return None;
    }

    let level_offset_db = compute_mean_diff(&grid, &sim_raw, &meas_raw, align_band);
    let meas_aligned: Vec<f64> = meas_raw.iter().map(|&m| m - level_offset_db).collect();
    let residuals: Vec<f64> = meas_aligned.iter().zip(&sim_raw).map(|(m, s)| m - s).collect();

    let rms_error_db = rms(&residuals)?;
    let mut max_abs_error_db = -1.0_f64;
    let mut worst_freq_hz = grid[0];
    for (&f, &r) in grid.iter().zip(&residuals) {
        let a = r.abs();
        if a > max_abs_error_db {
            max_abs_error_db = a;
            worst_freq_hz = f;
        }
    }

    let correlation_r = if grid.len() >= 4 {
        let det_sim = detrend_log(&grid, &sim_raw);
        let det_meas = detrend_log(&grid, &meas_aligned);
        fin(correlation(&det_sim, &det_meas))
    } else {
        None
    };

    Some(CurveMetrics {
        level_offset_db,
        correlation_r,
        rms_error_db,
        max_abs_error_db,
        worst_freq_hz,
        band_sub: band_rms(&grid, &residuals, 25.0, 60.0),
        band_upper: band_rms(&grid, &residuals, 60.0, 120.0),
        band_low_mid: band_rms(&grid, &residuals, 120.0, 250.0),
    })
}

fn compute_mean_diff(grid: &[f64], sim: &[f64], meas: &[f64], align_band: (f64, f64)) -> f64 {
    let (lo, hi) = align_band;
    let mut sum = 0.0;
    let mut count = 0usize;
    for i in 0..grid.len() {
        if grid[i] >= lo && grid[i] <= hi {
            sum += meas[i] - sim[i];
            count += 1;
        }
    }
    if count >= 3 {
        return sum / count as f64;
    }
    let total: f64 = meas.iter().zip(sim).map(|(m, s)| m - s).sum();
    total / grid.len().max(1) as f64
}

fn detrend_log(freqs: &[f64], y: &[f64]) -> Vec<f64> {
    let n = freqs.len().min(y.len());
    if n < 3 {
        return Vec::new();
    }
    let xs: Vec<f64> = freqs[..n].iter().map(|f| f.log2()).collect();
    let mx = xs.iter().sum::<f64>() / n as f64;
    let my = y[..n].iter().sum::<f64>() / n as f64;
    let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    let sxy: f64 = xs.iter().zip(&y[..n]).map(|(x, &yv)| (x - mx) * (yv - my)).sum();
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    let intercept = my - slope * mx;
    xs.iter().zip(&y[..n]).map(|(x, &yv)| yv - (intercept + slope * x)).collect()
}

fn rms(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mean_sq = values.iter().map(|v| v * v).sum::<f64>() / values.len() as f64;
    fin(mean_sq.sqrt())
}

fn band_rms(grid: &[f64], residuals: &[f64], lo_hz: f64, hi_hz: f64) -> Option<f64> {
    let mut sum_sq = 0.0;
    let mut count = 0usize;
    for (&f, &r) in grid.iter().zip(residuals) {
        if f >= lo_hz && f <= hi_hz && r.is_finite() {
            sum_sq += r * r;
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        fin((sum_sq / count as f64).sqrt())
    }
}

fn detect_config_mismatches(
    layout: &Layout,
    analysis: &Analysis,
    rep: &MeasurementReport,
    assessment: &Assessment,
    rt60_planner_s: f64,
    fitted_rt60_s: Option<f64>,
    correlation_r: Option<f64>,
) -> Vec<String> {
    let mut out = Vec::new();
    let planner_subs = layout.speakers.iter().filter(|s| s.is_active_sub()).count();
    let planner_mains = layout.speakers.iter().filter(|s| s.is_active_main()).count();
    let measured_subs = rep.speakers.iter().filter(|s| s.is_sub).count();
    let measured_mains = rep.speakers.iter().filter(|s| !s.is_sub).count();

    if planner_mains != measured_mains || planner_subs != measured_subs {
        out.push(format!(
            "Speaker count mismatch: planner has {planner_mains} active main(s) + {planner_subs} active sub(s), measurement has {measured_mains} main(s) + {measured_subs} sub(s)."
        ));
    }

    if planner_subs > 0 && measured_subs > 0 {
        if let Some(m_fc) = assessment.system.as_ref().and_then(|s| s.effective_crossover_hz).and_then(fin) {
            let p_fc = analysis.effective_crossover_hz;
            if p_fc.is_finite() && (p_fc - m_fc).abs() > 10.0 {
                out.push(format!(
                    "Crossover mismatch: planner {p_fc:.0} Hz vs measured {m_fc:.0} Hz (diff {:.0} Hz > 10 Hz).",
                    (p_fc - m_fc).abs()
                ));
            }
        }
    }

    if let Some(fit_t) = fitted_rt60_s.and_then(fin) {
        let delta = fit_t - rt60_planner_s;
        if delta.abs() > 0.15 {
            out.push(format!(
                "Large RT60 discrepancy: fitted {fit_t:.2} s vs planner {rt60_planner_s:.2} s (delta {delta:+.2} s). Check wall leakage, open doorways, or furnishing/treatment assumptions."
            ));
        }
    }

    if let Some(r) = correlation_r.and_then(fin) {
        if r < 0.5 {
            out.push(format!(
                "Low curve correlation (r = {r:.2} < 0.50). Check room dimensions, speaker/seat placement, and boundary conditions (wall construction, openings, or nearby furniture)."
            ));
        }
    }

    if layout.calibration.is_none() {
        out.push(
            "Planner is not yet calibrated from measurement (informational: run fit_room_from_measurement with apply_to_planner=true to sync RT60 and bass response shape)."
                .to_string(),
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::assess::SystemView;
    use sph_core::channels::Role;
    use sph_core::insights::SpeakerReport;
    use sph_core::planner::{PlannedSpeaker, RoomCalibration, Scores};
    use sph_core::room::Point3;
    use sph_core::score::SpeakerScore;

    fn make_speaker(channel: usize, role: Role, label: &str, bass_db: Vec<f64>, rough_db: f64) -> SpeakerReport {
        SpeakerReport {
            channel,
            label: label.to_string(),
            role,
            is_sub: role.is_sub(),
            is_reference: channel == 0,
            curve_db: Vec::new(),
            bass_db,
            level_abs_db: 75.0,
            delay_ms: 0.0,
            distance_m: Some(2.5),
            level_db: 0.0,
            bass_rough_db: rough_db,
            bass_band: Some((40.0, 200.0)),
            dip: None,
            peak: None,
            snr_db: 60.0,
            preference: None,
            tonal: None,
            tonal_band: None,
            early: None,
            ringing: None,
            score: SpeakerScore { total: 80.0, bass: Some(0.8), ringing: None, reflections: None, tonal: None },
            notes: Vec::new(),
        }
    }

    fn make_report(speakers: Vec<SpeakerReport>) -> MeasurementReport {
        MeasurementReport {
            grid: Vec::new(),
            speakers,
            pairs: Vec::new(),
            channel_settings: Vec::new(),
            chain_notes: Vec::new(),
            shared_sub: None,
            clock_drift_ppm: 0.0,
            latency_ms: 0.0,
            repeatability_db: None,
            min_snr_db: 60.0,
            input_peak_dbfs: -18.0,
            warnings: Vec::new(),
        }
    }

    fn make_assessment(system: Option<SystemView>) -> Assessment {
        Assessment { score: 80.0, components: Vec::new(), system, points: vec![0], takes: 1 }
    }

    fn make_system_view(label: &str, grid: Vec<f64>, curve_db: Vec<f64>, rough_db: f64, xo: Option<f64>) -> SystemView {
        SystemView {
            label: label.to_string(),
            channels: vec![0, 1],
            grid,
            curve_db,
            curve_as_measured_db: None,
            spread_db: None,
            power_sum_db: Vec::new(),
            effective_crossover_hz: xo,
            active_subs: Vec::new(),
            alignment: None,
            band: (40.0, 200.0),
            extension_hz: 35.0,
            roughness_db: rough_db,
            consistency_db: None,
            level_vs_target_db: None,
            ringing: None,
            notes: Vec::new(),
        }
    }

    #[test]
    fn interp_log_freq_handles_midpoint_bounds_and_non_finite() {
        let grid = [20.0, 80.0, 320.0];
        let vals = [0.0, 10.0, 20.0];
        assert!((interp_log_freq(&grid, &vals, 20.0).unwrap() - 0.0).abs() < 1e-9);
        assert!((interp_log_freq(&grid, &vals, 40.0).unwrap() - 5.0).abs() < 1e-9);
        assert!((interp_log_freq(&grid, &vals, 160.0).unwrap() - 15.0).abs() < 1e-9);
        assert!((interp_log_freq(&grid, &vals, 320.0).unwrap() - 20.0).abs() < 1e-9);
        assert!(interp_log_freq(&grid, &vals, 10.0).is_none());
        assert!(interp_log_freq(&grid, &vals, 400.0).is_none());
        assert!(interp_log_freq(&grid, &vals, f64::NAN).is_none());
        assert!(interp_log_freq(&grid, &vals, -5.0).is_none());
        assert!(interp_log_freq(&[], &[], 50.0).is_none());
        assert!(interp_log_freq(&[40.0, 80.0], &[f64::NAN, 1.0], 60.0).is_none());
        assert!(interp_log_freq(&[80.0, 40.0], &[0.0, 1.0], 60.0).is_none());
    }

    #[test]
    fn curve_metrics_compute_alignment_band_rms_worst_freq_and_correlation() {
        let freqs: [f64; 7] = [30.0, 45.0, 60.0, 80.0, 100.0, 150.0, 200.0];
        let sim: Vec<f64> = vec![-2.0, 3.0, -1.0, 2.0, -2.5, 1.5, -1.0];
        // Offset by +10 dB everywhere, plus a +4 dB error at 80 Hz.
        let meas: Vec<f64> =
            sim.iter().zip(&freqs).map(|(&s, &f)| s + 10.0 + if (f - 80.0).abs() < 0.1 { 4.0 } else { 0.0 }).collect();
        let sim_pairs: Vec<(f64, f64)> = freqs.iter().copied().zip(sim).collect();
        let m = compute_curve_metrics(&sim_pairs, &freqs, &meas, (40.0, 160.0)).unwrap();

        // 5 points in [40, 160]: four have +10, one (80 Hz) has +14 => mean = 10.8.
        assert!((m.level_offset_db - 10.8).abs() < 1e-9);
        assert!((m.worst_freq_hz - 80.0).abs() < 1e-9);
        assert!((m.max_abs_error_db - 3.2).abs() < 1e-9);
        // Sub [25, 60] has constant residual -0.8 -> RMS 0.8.
        assert!((m.band_sub.unwrap() - 0.8).abs() < 1e-9);
        // Upper [60, 120] has 60 (-0.8), 80 (+3.2), 100 (-0.8).
        let expected_upper = ((0.64 + 10.24 + 0.64) / 3.0_f64).sqrt();
        assert!((m.band_upper.unwrap() - expected_upper).abs() < 1e-9);
        // Low-mid [120, 250] has 150 (-0.8), 200 (-0.8) -> RMS 0.8.
        assert!((m.band_low_mid.unwrap() - 0.8).abs() < 1e-9);
        assert!(m.correlation_r.unwrap() > 0.7);
    }

    #[test]
    fn config_mismatches_flag_sub_count_crossover_rt60_low_corr_and_uncalibrated() {
        let mut layout = Layout {
            rt60_s: 0.4,
            calibration: None,
            speakers: vec![
                PlannedSpeaker::new(Role::Left, Point3::new(1.0, 1.0, 1.0)),
                PlannedSpeaker::new(Role::Right, Point3::new(3.5, 1.0, 1.0)),
                PlannedSpeaker::new(Role::Sub, Point3::new(1.2, 0.5, 0.3)),
            ],
            ..Layout::default()
        };

        let grid = vec![30.0, 50.0, 80.0, 120.0, 180.0];
        let sim_curve: Vec<(f64, f64)> = grid.iter().zip([2.0, -3.0, 4.0, -2.0, 1.0]).map(|(&f, y)| (f, y)).collect();
        let meas_curve = vec![-2.0, 3.0, -4.0, 2.0, -1.0]; // inverted => r = -1.0 < 0.5

        let analysis = Analysis {
            scores: Scores { bass_band: Some((40.0, 160.0)), rough_db: 3.1, ..Scores::default() },
            curve: sim_curve,
            effective_crossover_hz: 80.0,
            ..Analysis::default()
        };

        let rep = make_report(vec![
            make_speaker(0, Role::Left, "Left", vec![], 2.5),
            make_speaker(1, Role::Right, "Right", vec![], 2.7),
            make_speaker(2, Role::Sub, "Sub 1", vec![], 3.0),
            make_speaker(3, Role::Sub, "Sub 2", vec![], 2.8),
        ]);
        let assessment = make_assessment(Some(make_system_view("L+R+2Sub", grid, meas_curve, 2.9, Some(100.0))));

        let out = build_sim_vs_measured_from_analysis(&layout, &analysis, &rep, &assessment, Some(0.65));
        let mismatches: Vec<&str> =
            out["config_mismatches"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();

        assert_eq!(out["measured_source"], "system_view (L+R+2Sub)");
        assert!(out["correlation_r"].as_f64().unwrap() < 0.0);
        assert!(mismatches.iter().any(|m| m.contains("Speaker count mismatch")));
        assert!(mismatches.iter().any(|m| m.contains("Crossover mismatch")));
        assert!(mismatches.iter().any(|m| m.contains("Large RT60 discrepancy")));
        assert!(mismatches.iter().any(|m| m.contains("Low curve correlation")));
        assert!(mismatches.iter().any(|m| m.contains("not yet calibrated")));

        // When calibrated and matching, no informational uncalibrated note appears.
        layout.calibration = Some(RoomCalibration { apply_rt60: false, ..RoomCalibration::default() });
        let ok_analysis = Analysis {
            scores: Scores { bass_band: Some((40.0, 160.0)), rough_db: 2.9, ..Scores::default() },
            curve: vec![(30.0, 1.0), (50.0, 2.0), (80.0, -1.0), (120.0, 3.0), (180.0, 0.0)],
            effective_crossover_hz: 80.0,
            ..Analysis::default()
        };
        let ok_rep = make_report(vec![
            make_speaker(0, Role::Left, "Left", vec![], 2.5),
            make_speaker(1, Role::Right, "Right", vec![], 2.7),
            make_speaker(2, Role::Sub, "Sub 1", vec![], 2.9),
        ]);
        let ok_assess = make_assessment(Some(make_system_view(
            "L+R+Sub",
            vec![30.0, 50.0, 80.0, 120.0, 180.0],
            vec![1.0, 2.0, -1.0, 3.0, 0.0],
            2.9,
            Some(85.0),
        )));
        let clean = build_sim_vs_measured_from_analysis(&layout, &ok_analysis, &ok_rep, &ok_assess, Some(0.45));
        assert!(clean["config_mismatches"].as_array().unwrap().is_empty());
    }

    #[test]
    fn empty_and_degenerate_curves_return_null_metrics_safely() {
        let layout = Layout::default();
        let analysis = Analysis::default();
        let rep = make_report(Vec::new());
        let assessment = make_assessment(None);
        let out = build_sim_vs_measured_from_analysis(&layout, &analysis, &rep, &assessment, Some(f64::NAN));
        assert_eq!(out["measured_source"], "none");
        assert!(out["level_offset_db"].is_null());
        assert!(out["correlation_r"].is_null());
        assert!(out["rms_error_db"].is_null());
        assert!(out["max_abs_error_db"].is_null());
        assert!(out["worst_freq_hz"].is_null());
        assert!(out["rt60_fitted_s"].is_null());
        assert!(out["roughness_measured_db"].is_null());

        // Fewer than 4 overlapping points -> correlation_r is None, RMS still computed.
        let short_sim = vec![(40.0, 0.0), (80.0, 2.0), (120.0, -2.0)];
        let short_meas = vec![1.0, 3.0, -1.0];
        let m = compute_curve_metrics(&short_sim, &[40.0, 80.0, 120.0], &short_meas, (40.0, 160.0)).unwrap();
        assert!(m.correlation_r.is_none());
        assert!((m.rms_error_db - 0.0).abs() < 1e-9);
    }

    #[test]
    fn fallback_uses_first_non_sub_or_first_sub_speaker() {
        let bgrid = bass_grid();
        let sub_only = make_report(vec![make_speaker(0, Role::Sub, "Sub", vec![0.0; bgrid.len()], 3.2)]);
        let assessment = make_assessment(None);
        let (src, grid, curve, rough) = pick_measured_source(&sub_only, &assessment, &bgrid);
        assert_eq!(src, "speaker (Sub)");
        assert_eq!(grid.len(), bgrid.len());
        assert_eq!(curve.len(), bgrid.len());
        assert_eq!(rough, Some(3.2));

        let mixed = make_report(vec![
            make_speaker(0, Role::Sub, "Sub", vec![1.0; bgrid.len()], 3.2),
            make_speaker(1, Role::Left, "Left", vec![2.0; bgrid.len()], 1.8),
        ]);
        let (src2, _, curve2, rough2) = pick_measured_source(&mixed, &assessment, &bgrid);
        assert_eq!(src2, "speaker (Left)");
        assert_eq!(curve2[0], 2.0);
        assert_eq!(rough2, Some(1.8));
    }
}
