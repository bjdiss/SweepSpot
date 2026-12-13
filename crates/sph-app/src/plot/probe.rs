//! Uniform log-frequency sampling and Curve constructors for interactive cursor-snap and delta readouts.

use super::nice_step;
use crate::{AppWindow, AxisTick, Curve, PlotProbe};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

/// Number of uniformly spaced log-frequency samples attached to each interactive curve.
pub const PROBE_SAMPLES: usize = 256;
/// Sentinel value for missing/NaN samples in Slint `[float]` arrays.
pub const PROBE_MISSING: f32 = -10_000.0;

pub(super) const ROLE_DECOR: i32 = 0;
pub(super) const ROLE_PRIMARY: i32 = 1;
pub(super) const ROLE_REFERENCE: i32 = 2;
pub(super) const ROLE_SECONDARY: i32 = 3;

/// Sample `values` (defined on monotonically increasing `grid`) onto `PROBE_SAMPLES` points
/// uniformly spaced in log-frequency across `[f0, f1]`. Out-of-range or non-finite values
/// become [`PROBE_MISSING`].
pub fn sample_log_grid(f0: f64, f1: f64, grid: &[f64], values: &[f64]) -> Vec<f32> {
    let n = grid.len().min(values.len());
    if n == 0 || f0 <= 0.0 || f1 <= f0 {
        return vec![PROBE_MISSING; PROBE_SAMPLES];
    }
    let lf0 = f0.log10();
    let lspan = f1.log10() - lf0;
    let mut out = Vec::with_capacity(PROBE_SAMPLES);
    let mut j = 0usize;
    for i in 0..PROBE_SAMPLES {
        let u = i as f64 / (PROBE_SAMPLES - 1) as f64;
        let f = 10f64.powf(lf0 + u * lspan);
        if f < grid[0] * 0.995 || f > grid[n - 1] * 1.005 {
            out.push(PROBE_MISSING);
            continue;
        }
        while j + 1 < n && grid[j + 1] < f {
            j += 1;
        }
        let v = if f <= grid[0] {
            values[0]
        } else if j + 1 >= n {
            values[n - 1]
        } else {
            let (v0, v1) = (values[j], values[j + 1]);
            if !v0.is_finite() || !v1.is_finite() {
                f64::NAN
            } else {
                let t = ((f - grid[j]) / (grid[j + 1] - grid[j]).max(1e-12)).clamp(0.0, 1.0);
                v0 + (v1 - v0) * t
            }
        };
        out.push(if v.is_finite() { v as f32 } else { PROBE_MISSING });
    }
    out
}

/// Sample wrapped phase degrees (`-180..+180`) onto `PROBE_SAMPLES` log-frequency points,
/// interpolating along the shortest angular arc so ±180° wraps never produce 0° artifacts.
pub fn sample_log_phase(f0: f64, f1: f64, grid: &[f64], degs: &[f64]) -> Vec<f32> {
    let n = grid.len().min(degs.len());
    if n == 0 || f0 <= 0.0 || f1 <= f0 {
        return vec![PROBE_MISSING; PROBE_SAMPLES];
    }
    let lf0 = f0.log10();
    let lspan = f1.log10() - lf0;
    let mut out = Vec::with_capacity(PROBE_SAMPLES);
    let mut j = 0usize;
    for i in 0..PROBE_SAMPLES {
        let u = i as f64 / (PROBE_SAMPLES - 1) as f64;
        let f = 10f64.powf(lf0 + u * lspan);
        if f < grid[0] * 0.995 || f > grid[n - 1] * 1.005 {
            out.push(PROBE_MISSING);
            continue;
        }
        while j + 1 < n && grid[j + 1] < f {
            j += 1;
        }
        let v = if f <= grid[0] {
            degs[0]
        } else if j + 1 >= n {
            degs[n - 1]
        } else {
            let (v0, v1) = (degs[j], degs[j + 1]);
            if !v0.is_finite() || !v1.is_finite() {
                f64::NAN
            } else {
                let t = ((f - grid[j]) / (grid[j + 1] - grid[j]).max(1e-12)).clamp(0.0, 1.0);
                let mut diff = v1 - v0;
                if diff > 180.0 {
                    diff -= 360.0;
                } else if diff < -180.0 {
                    diff += 360.0;
                }
                let mut r = v0 + diff * t;
                if r > 180.0 {
                    r -= 360.0;
                } else if r <= -180.0 {
                    r += 360.0;
                }
                r
            }
        };
        out.push(if v.is_finite() { v as f32 } else { PROBE_MISSING });
    }
    out
}

/// Sample `(freq_hz, value)` pairs onto `PROBE_SAMPLES` log-frequency points across `[f0, f1]`.
pub fn sample_log_pairs(f0: f64, f1: f64, pairs: &[(f64, f64)]) -> Vec<f32> {
    let mut grid = Vec::with_capacity(pairs.len());
    let mut vals = Vec::with_capacity(pairs.len());
    for &(f, v) in pairs {
        if f.is_finite() && f > 0.0 {
            grid.push(f);
            vals.push(v);
        }
    }
    sample_log_grid(f0, f1, &grid, &vals)
}

/// Elementwise `a - b` for two pre-sampled probe arrays, propagating [`PROBE_MISSING`].
pub fn sample_delta(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(&va, &vb)| if va > -9999.0 && vb > -9999.0 { va - vb } else { PROBE_MISSING }).collect()
}

/// Mean of pre-sampled probe values across normalized log-frequency range `[u0, u1]`.
/// Ignores [`PROBE_MISSING`] sentinels; uses circular mean when `is_phase` is true.
pub fn range_mean(arr: &ModelRc<f32>, u0: f32, u1: f32, is_phase: bool) -> f32 {
    let n = arr.row_count();
    if n < 2 {
        return PROBE_MISSING;
    }
    let lo = u0.min(u1).clamp(0.0, 1.0);
    let hi = u0.max(u1).clamp(0.0, 1.0);
    let max_idx = (n - 1) as f32;
    let i0 = (lo * max_idx).floor() as usize;
    let i1 = ((hi * max_idx).ceil() as usize).min(n - 1);
    if is_phase {
        let (mut sx, mut sy, mut count) = (0.0f64, 0.0f64, 0usize);
        for i in i0..=i1 {
            if let Some(v) = arr.row_data(i) {
                if v > -9999.0 {
                    let rad = (v as f64).to_radians();
                    sx += rad.cos();
                    sy += rad.sin();
                    count += 1;
                }
            }
        }
        if count == 0 {
            return PROBE_MISSING;
        }
        let mut deg = sy.atan2(sx).to_degrees();
        if deg <= -180.0 {
            deg += 360.0;
        }
        return deg as f32;
    }
    let (mut sum, mut count) = (0.0f64, 0usize);
    for i in i0..=i1 {
        if let Some(v) = arr.row_data(i) {
            if v > -9999.0 {
                sum += v as f64;
                count += 1;
            }
        }
    }
    if count == 0 {
        PROBE_MISSING
    } else {
        (sum / count as f64) as f32
    }
}

/// Generate cleanly spaced Y-axis ticks for an interactively zoomed or panned level range.
pub fn dynamic_y_ticks(top: f32, bottom: f32, unit: &str) -> ModelRc<AxisTick> {
    let (top, bottom) = (top as f64, bottom as f64);
    let span = top - bottom;
    if !span.is_finite() || span <= 1e-3 {
        return ModelRc::default();
    }
    let step = nice_step(span, 6.0);
    let signed = unit == "Δ dB";
    let mut ticks = Vec::new();
    let mut v = (top / step).floor() * step;
    while v >= bottom - 1e-9 {
        let pos = ((top - v) / span) as f32;
        let clean = if v.abs() < 1e-6 { 0.0 } else { v };
        let label = if step < 1.0 {
            if signed && clean != 0.0 {
                format!("{clean:+.1}")
            } else {
                format!("{clean:.1}")
            }
        } else if signed && clean != 0.0 {
            format!("{clean:+.0}")
        } else {
            format!("{clean:.0}")
        };
        ticks.push(AxisTick { pos, label: label.into() });
        v -= step;
    }
    ModelRc::new(VecModel::from(ticks))
}

/// Wire the global `PlotProbe` callbacks once at startup so every `ResponsePlot` can compute
/// range averages and dynamic Y-axis ticks without per-plot callback boilerplate.
pub fn setup(ui: &AppWindow) {
    let probe = ui.global::<PlotProbe>();
    probe.on_range_mean(|arr, u0, u1, is_phase| range_mean(&arr, u0, u1, is_phase));
    probe.on_y_ticks(|top, bottom, unit| dynamic_y_ticks(top, bottom, unit.as_str()));
}

pub(super) fn to_float_model(v: Vec<f32>) -> ModelRc<f32> {
    ModelRc::new(VecModel::from(v))
}

fn empty_samples() -> ModelRc<f32> {
    ModelRc::default()
}

pub(super) fn fill_band(commands: String, fill: Color) -> Curve {
    Curve {
        commands: commands.into(),
        color: Color::from_argb_u8(0, 0, 0, 0),
        width: 0.0,
        faded: false,
        fill,
        label: SharedString::default(),
        role: ROLE_DECOR,
        samples: empty_samples(),
        delta_samples: empty_samples(),
        delta_ref: SharedString::default(),
    }
}

pub(super) fn line(commands: String, color: Color, width: f32, faded: bool) -> Curve {
    Curve {
        commands: commands.into(),
        color,
        width,
        faded,
        fill: Color::from_argb_u8(0, 0, 0, 0),
        label: SharedString::default(),
        role: ROLE_DECOR,
        samples: empty_samples(),
        delta_samples: empty_samples(),
        delta_ref: SharedString::default(),
    }
}

pub(super) fn data_line(
    commands: String,
    color: Color,
    width: f32,
    faded: bool,
    label: impl Into<SharedString>,
    role: i32,
    samples: Vec<f32>,
) -> Curve {
    Curve {
        commands: commands.into(),
        color,
        width,
        faded,
        fill: Color::from_argb_u8(0, 0, 0, 0),
        label: label.into(),
        role,
        samples: to_float_model(samples),
        delta_samples: empty_samples(),
        delta_ref: SharedString::default(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn data_line_with_delta(
    commands: String,
    color: Color,
    width: f32,
    faded: bool,
    label: impl Into<SharedString>,
    role: i32,
    samples: Vec<f32>,
    delta_samples: Vec<f32>,
    delta_ref: impl Into<SharedString>,
) -> Curve {
    Curve {
        commands: commands.into(),
        color,
        width,
        faded,
        fill: Color::from_argb_u8(0, 0, 0, 0),
        label: label.into(),
        role,
        samples: to_float_model(samples),
        delta_samples: to_float_model(delta_samples),
        delta_ref: delta_ref.into(),
    }
}
