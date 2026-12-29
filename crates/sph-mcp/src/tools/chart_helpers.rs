//! Compact PNG chart builders attaching base64 MCP image blocks to tool payloads.

use crate::image_blocks::{attach_png_block, render_fr_chart_png, render_heatmap_png, FrSeries, HeatmapPngSpec};
use crate::tools::helpers::{opt_str, opt_usize};
use serde_json::{json, Value};
use sph_core::assess::Assessment;
use sph_core::eq::EqResult;
use sph_core::insights::MeasurementReport;
use sph_core::planner::MapKind;
use sph_core::preference::TargetCurve;

const SPEAKER_PALETTE: [[u8; 3]; 6] = [
    [37, 99, 235],  // blue
    [220, 38, 38],  // red
    [22, 163, 74],  // green
    [147, 51, 234], // purple
    [234, 88, 12],  // orange
    [8, 145, 178],  // cyan
];

fn chart_width(args: &Value, default_px: usize) -> u32 {
    opt_usize(args, "width_px").unwrap_or(default_px).clamp(320, 2000) as u32
}

fn chart_dark(args: &Value) -> bool {
    opt_str(args, "theme").is_some_and(|t| t.eq_ignore_ascii_case("dark"))
}

fn record_png(out: &mut Value, png: &[u8]) {
    attach_png_block(out, png);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("png_bytes".into(), json!(png.len()));
    }
}

/// Render a 2D room heatmap (top-down or side cross-section) and attach it as a PNG block.
#[allow(clippy::too_many_arguments)]
pub fn attach_heatmap_png(
    out: &mut Value,
    title: &str,
    x_label: &str,
    y_label: &str,
    nx: usize,
    ny: usize,
    values: &[f64],
    best_norm_xy: Option<(f64, f64)>,
    kind: MapKind,
    args: &Value,
) -> Result<(), String> {
    let unit_label = match kind {
        MapKind::Frequency { .. } | MapKind::Clarity => "dB",
        MapKind::Seat | MapKind::Speaker { .. } => "score",
    };
    let png = render_heatmap_png(&HeatmapPngSpec {
        title,
        x_label,
        y_label,
        nx,
        ny,
        values,
        best_norm_xy,
        width_px: chart_width(args, 640),
        dark: chart_dark(args),
        unit_label,
    })?;
    record_png(out, &png);
    Ok(())
}

type OwnedSeries = (String, [u8; 3], Vec<(f64, f64)>);

fn system_trace_color(dark: bool) -> [u8; 3] {
    if dark {
        [241, 245, 249]
    } else {
        [15, 23, 42]
    }
}

/// Render measured speaker curves, optional coherent system sum, and target curve to PNG.
pub fn attach_position_report_png(
    out: &mut Value,
    rep: &MeasurementReport,
    assessment: &Assessment,
    target: &TargetCurve,
    args: &Value,
) -> Result<(), String> {
    let dark = chart_dark(args);
    let mut owned: Vec<OwnedSeries> = Vec::new();
    for (i, sp) in rep.speakers.iter().enumerate() {
        let pts: Vec<(f64, f64)> = rep.grid.iter().copied().zip(sp.curve_db.iter().copied()).collect();
        if !pts.is_empty() {
            owned.push((sp.label.clone(), SPEAKER_PALETTE[i % SPEAKER_PALETTE.len()], pts));
        }
    }
    if let Some(ref sv) = assessment.system {
        let pts: Vec<(f64, f64)> = sv.grid.iter().copied().zip(sv.curve_db.iter().copied()).collect();
        if !pts.is_empty() {
            owned.push((format!("System ({})", sv.label), system_trace_color(dark), pts));
        }
    }
    let f_lo = rep.grid.first().copied().filter(|f| f.is_finite() && *f > 0.0).unwrap_or(20.0).clamp(15.0, 200.0);
    let f_hi =
        rep.grid.last().copied().filter(|f| f.is_finite() && *f > f_lo).unwrap_or(20_000.0).clamp(200.0, 20_000.0);
    let target_pts: Vec<(f64, f64)> = rep.grid.iter().copied().map(|f| (f, target.db_at(f))).collect();
    if !target_pts.is_empty() {
        owned.push(("Target".into(), [100, 116, 139], target_pts));
    }

    let series: Vec<FrSeries<'_>> =
        owned.iter().map(|(label, rgb, pts)| FrSeries { label, rgb: *rgb, points: pts }).collect();
    let title = format!("Position Report (Score {:.1})", assessment.score);
    let png = render_fr_chart_png(&title, &series, f_lo, f_hi, chart_width(args, 760), dark)?;
    record_png(out, &png);
    Ok(())
}

/// Render Before EQ vs After EQ vs Target curves to PNG.
pub fn attach_eq_result_png(out: &mut Value, source_name: &str, res: &EqResult, args: &Value) -> Result<(), String> {
    let before: Vec<(f64, f64)> = res.grid_hz.iter().copied().zip(res.before_system_db.iter().copied()).collect();
    let after: Vec<(f64, f64)> = res.grid_hz.iter().copied().zip(res.after_system_db.iter().copied()).collect();
    let target: Vec<(f64, f64)> = res.grid_hz.iter().copied().zip(res.target_aligned_db.iter().copied()).collect();
    let series = [
        FrSeries { label: "Before EQ", rgb: [220, 38, 38], points: &before },
        FrSeries { label: "After EQ", rgb: [22, 163, 74], points: &after },
        FrSeries { label: "Target", rgb: [100, 116, 139], points: &target },
    ];
    let f_lo = res.grid_hz.first().copied().filter(|f| f.is_finite() && *f > 0.0).unwrap_or(20.0).clamp(15.0, 200.0);
    let f_hi =
        res.grid_hz.last().copied().filter(|f| f.is_finite() && *f > f_lo).unwrap_or(500.0).clamp(200.0, 20_000.0);
    let title = format!("EQ Result: {}", source_name.chars().take(28).collect::<String>());
    let png = render_fr_chart_png(&title, &series, f_lo, f_hi, chart_width(args, 760), chart_dark(args))?;
    record_png(out, &png);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_blocks::MCP_IMAGES_KEY;
    use sph_core::assess::SystemView;

    #[test]
    fn attach_position_report_png_supports_light_and_dark_themes() {
        assert_eq!(system_trace_color(false), [15, 23, 42]);
        assert_eq!(system_trace_color(true), [241, 245, 249]);

        let grid = vec![20.0, 60.0, 120.0, 500.0, 2000.0, 10000.0];
        let curve = vec![-2.0, 1.5, -1.0, 0.0, 0.5, -1.5];
        let rep = MeasurementReport {
            grid: grid.clone(),
            speakers: Vec::new(),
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
        };
        let assessment = Assessment {
            score: 84.5,
            components: Vec::new(),
            system: Some(SystemView {
                label: "L+R".into(),
                channels: vec![0, 1],
                grid,
                curve_db: curve,
                curve_as_measured_db: None,
                spread_db: None,
                power_sum_db: Vec::new(),
                effective_crossover_hz: None,
                active_subs: Vec::new(),
                alignment: None,
                band: (40.0, 200.0),
                extension_hz: 32.0,
                roughness_db: 2.1,
                consistency_db: None,
                level_vs_target_db: None,
                ringing: None,
                notes: Vec::new(),
            }),
            points: vec![0],
            takes: 1,
        };
        let target = TargetCurve::harman(4.0);

        let mut light = json!({});
        attach_position_report_png(&mut light, &rep, &assessment, &target, &json!({ "theme": "light" })).unwrap();
        assert!(light[MCP_IMAGES_KEY].as_array().is_some_and(|a| a.len() == 1));
        assert!(light["png_bytes"].as_u64().unwrap_or(0) > 24);

        let mut dark = json!({});
        attach_position_report_png(&mut dark, &rep, &assessment, &target, &json!({ "theme": "dark" })).unwrap();
        assert!(dark[MCP_IMAGES_KEY].as_array().is_some_and(|a| a.len() == 1));
        assert!(dark["png_bytes"].as_u64().unwrap_or(0) > 24);
        assert_ne!(light[MCP_IMAGES_KEY][0], dark[MCP_IMAGES_KEY][0]);
    }
}
