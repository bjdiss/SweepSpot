//! Compact, LLM-friendly curve resampling and summary helpers.
//!
//! Raw impulse responses are ~200 kB per speaker; MCP responses return compact log-spaced curves
//! (~60–120 points) rounded to 2 decimal places so agents get complete spectral fidelity without
//! blowing context budgets.

use crate::safety::round_f64;
use serde::{Deserialize, Serialize};
use sph_core::response::log_grid;

/// Default number of log-spaced points in compact MCP curve responses.
pub const DEFAULT_CURVE_POINTS: usize = 84;

/// A compact frequency response curve `[freq_hz, value]` rounded for JSON efficiency.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompactCurve {
    pub freq_hz: Vec<f64>,
    pub db: Vec<Option<f64>>,
}

/// Resample `(grid_hz, values)` onto `target_points` log-spaced bins spanning the overlapping finite range.
pub fn resample_curve(grid_hz: &[f64], values: &[f64], target_points: usize) -> CompactCurve {
    let n = grid_hz.len().min(values.len());
    if n == 0 {
        return CompactCurve { freq_hz: Vec::new(), db: Vec::new() };
    }
    let count = target_points.clamp(16, 240);
    if n <= count {
        return CompactCurve {
            freq_hz: grid_hz[..n].iter().map(|&f| round_f64(f, 2).unwrap_or(0.0)).collect(),
            db: values[..n].iter().map(|&v| round_f64(v, 2)).collect(),
        };
    }
    let f_min = grid_hz[..n].iter().copied().find(|f| f.is_finite() && *f > 0.0).unwrap_or(20.0);
    let f_max = grid_hz[..n].iter().rev().copied().find(|f| f.is_finite() && *f > f_min).unwrap_or(f_min * 2.0);
    let out_grid = log_grid(f_min, f_max, count);
    let mut freq_hz = Vec::with_capacity(count);
    let mut db = Vec::with_capacity(count);
    for f in out_grid {
        freq_hz.push(round_f64(f, 2).unwrap_or(f));
        db.push(interp_log(&grid_hz[..n], &values[..n], f).and_then(|v| round_f64(v, 2)));
    }
    CompactCurve { freq_hz, db }
}

/// Resample a `(Hz, dB)` slice directly into a [`CompactCurve`].
pub fn resample_pairs(pairs: &[(f64, f64)], target_points: usize) -> CompactCurve {
    let fs: Vec<f64> = pairs.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = pairs.iter().map(|p| p.1).collect();
    resample_curve(&fs, &ys, target_points)
}

/// Resample multiple aligned curves onto one shared log grid.
pub fn resample_multi(grid_hz: &[f64], series: &[&[f64]], target_points: usize) -> (Vec<f64>, Vec<Vec<Option<f64>>>) {
    let n = series.iter().map(|s| s.len()).fold(grid_hz.len(), usize::min);
    if n == 0 {
        return (Vec::new(), vec![Vec::new(); series.len()]);
    }
    let count = target_points.clamp(16, 240);
    let out_grid = if n <= count {
        grid_hz[..n].to_vec()
    } else {
        let f_min = grid_hz[..n].iter().copied().find(|f| f.is_finite() && *f > 0.0).unwrap_or(20.0);
        let f_max = grid_hz[..n].iter().rev().copied().find(|f| f.is_finite() && *f > f_min).unwrap_or(f_min * 2.0);
        log_grid(f_min, f_max, count)
    };
    let freq_hz: Vec<f64> = out_grid.iter().map(|&f| round_f64(f, 2).unwrap_or(f)).collect();
    let curves = series
        .iter()
        .map(|vals| {
            out_grid.iter().map(|&f| interp_log(&grid_hz[..n], &vals[..n], f).and_then(|v| round_f64(v, 2))).collect()
        })
        .collect();
    (freq_hz, curves)
}

fn interp_log(grid: &[f64], vals: &[f64], f: f64) -> Option<f64> {
    let n = grid.len().min(vals.len());
    if n == 0 || !f.is_finite() || f <= 0.0 {
        return None;
    }
    if f <= grid[0] {
        return vals[0].is_finite().then_some(vals[0]);
    }
    if f >= grid[n - 1] {
        return vals[n - 1].is_finite().then_some(vals[n - 1]);
    }
    let idx = grid[..n].partition_point(|&g| g <= f);
    if idx == 0 {
        return vals[0].is_finite().then_some(vals[0]);
    }
    if idx >= n {
        return vals[n - 1].is_finite().then_some(vals[n - 1]);
    }
    let (f0, v0) = (grid[idx - 1], vals[idx - 1]);
    let (f1, v1) = (grid[idx], vals[idx]);
    if !v0.is_finite() || !v1.is_finite() {
        return if v0.is_finite() {
            Some(v0)
        } else if v1.is_finite() {
            Some(v1)
        } else {
            None
        };
    }
    if f0 <= 0.0 || f1 <= f0 {
        return Some(v0);
    }
    let t = (f.ln() - f0.ln()) / (f1.ln() - f0.ln());
    Some(v0 + (v1 - v0) * t)
}
