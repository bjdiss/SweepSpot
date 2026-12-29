//! Turns reports into plot geometry (SVG path commands in a 1000 × 1000 view box) and images.

mod bass_impact;
mod bass_overlay;
mod delta;
mod eq_plots;
mod measure;
mod probe;
mod room;
#[cfg(test)]
mod tests;

pub use bass_impact::{build_bass_impact, build_bass_phase, ImpactPlotMode};
pub use bass_overlay::{build_bass_overlay, BassOverlayOptions};
pub use delta::{build_response_delta, build_system_delta};
pub use eq_plots::{build_eq_decay_plot, build_eq_gd_plot, build_eq_main_plot, build_eq_seats_plot, EqMainPlotOpts};
pub use measure::{
    add_rating_limit_markers, build_response, build_system, build_time_frequency, target_offset, TF_RANGE_DB,
};
pub use probe::{sample_delta, sample_log_grid, sample_log_pairs, sample_log_phase, setup as setup_probe};
pub use room::{room_image, RoomMarker};

use crate::{AxisTick, Curve, LegendItem};
use probe::{data_line, data_line_with_delta, fill_band, line, ROLE_PRIMARY, ROLE_REFERENCE, ROLE_SECONDARY};
use slint::{Color, Image};
use std::fmt::Write;

const SYSTEM_COLOR: Color = Color::from_rgb_u8(99, 102, 241);
const POWER_SUM_COLOR: Color = Color::from_argb_u8(200, 160, 160, 160);
const SPREAD_BAND: Color = Color::from_argb_u8(56, 99, 102, 241);
const CROSSOVER_COLOR: Color = Color::from_argb_u8(190, 20, 184, 166);
const DELTA_QUIET_BAND: Color = Color::from_argb_u8(28, 130, 130, 130);
const DELTA_ZERO_LINE: Color = Color::from_argb_u8(170, 130, 130, 130);

const PALETTE: [(u8, u8, u8); 8] = [
    (59, 130, 246), // blue
    (239, 68, 68),  // red
    (16, 185, 129), // green
    (217, 119, 6),  // amber (deepened for light/dark legibility)
    (139, 92, 246), // violet
    (236, 72, 153), // pink
    (20, 184, 166), // teal
    (132, 204, 22), // lime
];

pub fn channel_color(channel: usize) -> Color {
    let (r, g, b) = PALETTE[channel % PALETTE.len()];
    Color::from_rgb_u8(r, g, b)
}

const TARGET_LINE: Color = Color::from_argb_u8(242, 94, 106, 124);
const TARGET_BAND: Color = Color::from_argb_u8(46, 130, 130, 130);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Full,
    Bass,
}

impl View {
    pub fn from_index(i: i32) -> Self {
        if i == 1 {
            View::Bass
        } else {
            View::Full
        }
    }

    pub fn range(self) -> (f64, f64) {
        match self {
            View::Full => (20.0, 20_000.0),
            View::Bass => (20.0, 500.0),
        }
    }

    fn ticks(self) -> &'static [(f64, &'static str)] {
        match self {
            View::Full => &[
                (20.0, "20"),
                (50.0, "50"),
                (100.0, "100"),
                (200.0, "200"),
                (500.0, "500"),
                (1_000.0, "1k"),
                (2_000.0, "2k"),
                (5_000.0, "5k"),
                (10_000.0, "10k"),
                (20_000.0, "20k"),
            ],
            View::Bass => &[
                (20.0, "20"),
                (30.0, "30"),
                (40.0, "40"),
                (50.0, "50"),
                (60.0, "60"),
                (80.0, "80"),
                (100.0, "100"),
                (150.0, "150"),
                (200.0, "200"),
                (300.0, "300"),
                (400.0, "400"),
                (500.0, "500"),
            ],
        }
    }
}

/// How the preferred target is drawn on the response plot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetMode {
    Off,
    Curve,
    Range,
}

impl TargetMode {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => TargetMode::Curve,
            2 => TargetMode::Range,
            _ => TargetMode::Off,
        }
    }
}

pub struct PlotData {
    pub curves: Vec<Curve>,
    pub grid: String,
    pub x_ticks: Vec<AxisTick>,
    pub y_ticks: Vec<AxisTick>,
    pub legend: Vec<LegendItem>,
    pub log_f_min: f32,
    pub log_f_max: f32,
    pub y_top: f32,
    pub y_bottom: f32,
    pub y_unit: &'static str,
    pub heatmap: Option<Image>,
}

/// Log-frequency × linear-value axes in the 1000 × 1000 view box.
struct Axes {
    f0: f64,
    f1: f64,
    top: f64,
    bottom: f64,
}

impl Axes {
    fn x(&self, f: f64) -> f64 {
        if !f.is_finite()
            || f <= 0.0
            || !self.f0.is_finite()
            || self.f0 <= 0.0
            || !self.f1.is_finite()
            || self.f1 <= 0.0
        {
            return 0.0;
        }
        let span = self.f1.log10() - self.f0.log10();
        if !span.is_finite() || span.abs() <= 1e-12 {
            return 500.0;
        }
        ((f.log10() - self.f0.log10()) / span * 1000.0).clamp(-2000.0, 3000.0)
    }

    fn y(&self, v: f64) -> f64 {
        let span = self.top - self.bottom;
        if !v.is_finite() || !span.is_finite() || span.abs() <= 1e-12 {
            return 500.0;
        }
        ((self.top - v) / span * 1000.0).clamp(-2000.0, 3000.0)
    }

    /// Open polyline through the points inside the frequency range, breaking across NaN gaps.
    fn path(&self, grid: &[f64], values: &[f64]) -> String {
        let mut s = String::with_capacity(values.len() * 16);
        let mut open = false;
        for (f, v) in grid.iter().zip(values) {
            if *f < self.f0 * 0.97 || *f > self.f1 * 1.03 {
                continue;
            }
            if !v.is_finite() {
                open = false;
                continue;
            }
            let _ = write!(s, "{}{:.1} {:.1} ", if !open { "M " } else { "L " }, self.x(*f), self.y(*v));
            open = true;
        }
        s
    }

    /// Open polyline for wrapped phase angles (degrees, −180..+180), breaking across ±180° wraps
    /// and NaN gaps so no spurious vertical slash is drawn.
    fn phase_path(&self, grid: &[f64], degs: &[f64]) -> String {
        let mut s = String::with_capacity(degs.len() * 16);
        let mut prev: Option<f64> = None;
        for (f, v) in grid.iter().zip(degs) {
            if *f < self.f0 * 0.97 || *f > self.f1 * 1.03 {
                continue;
            }
            if !v.is_finite() {
                prev = None;
                continue;
            }
            let start_new = prev.is_none_or(|p| (v - p).abs() > 150.0);
            let _ = write!(s, "{}{:.1} {:.1} ", if start_new { "M " } else { "L " }, self.x(*f), self.y(*v));
            prev = Some(*v);
        }
        s
    }

    /// Dashed polyline (uniform dash/gap in 1000×1000 viewbox units) for comparison overlays.
    fn dashed_path(&self, grid: &[f64], values: &[f64], dash: f64, gap: f64) -> String {
        let pts: Vec<(f64, f64)> = grid
            .iter()
            .zip(values)
            .filter(|(f, v)| **f >= self.f0 * 0.97 && **f <= self.f1 * 1.03 && v.is_finite())
            .map(|(f, v)| (self.x(*f), self.y(*v)))
            .collect();
        if pts.len() < 2 {
            return String::new();
        }
        let mut s = String::with_capacity(pts.len() * 20);
        let mut drawing = true;
        let mut rem = dash;
        let mut open = false;
        for w in pts.windows(2) {
            let (mut x0, mut y0) = w[0];
            let (x1, y1) = w[1];
            let dx = x1 - x0;
            let dy = y1 - y0;
            let mut seg = (dx * dx + dy * dy).sqrt();
            if seg < 1e-6 {
                continue;
            }
            let (ux, uy) = (dx / seg, dy / seg);
            while seg > 1e-6 {
                let take = seg.min(rem);
                let nx = x0 + ux * take;
                let ny = y0 + uy * take;
                if drawing {
                    if !open {
                        let _ = write!(s, "M {x0:.1} {y0:.1} ");
                        open = true;
                    }
                    let _ = write!(s, "L {nx:.1} {ny:.1} ");
                }
                x0 = nx;
                y0 = ny;
                seg -= take;
                rem -= take;
                if rem <= 1e-6 {
                    drawing = !drawing;
                    rem = if drawing { dash } else { gap };
                    open = false;
                }
            }
        }
        s
    }

    /// Closed positive (> 0) and negative (< 0) polygons between `values` and the 0 dB line.
    fn zero_fills(&self, grid: &[f64], values: &[f64]) -> (String, String) {
        let pts: Vec<(f64, f64)> = grid
            .iter()
            .zip(values)
            .filter(|(f, v)| **f >= self.f0 * 0.97 && **f <= self.f1 * 1.03 && v.is_finite())
            .map(|(f, v)| (self.x(*f), *v))
            .collect();
        if pts.len() < 2 {
            return (String::new(), String::new());
        }
        let y0 = self.y(0.0);
        let build = |sign: f64| -> String {
            let mut s = String::new();
            let mut in_run = false;
            let mut last_x = 0.0;
            for w in pts.windows(2) {
                let (xa, va) = (w[0].0, w[0].1 * sign);
                let (xb, vb) = (w[1].0, w[1].1 * sign);
                if va > 0.0 && vb > 0.0 {
                    if !in_run {
                        let _ = write!(s, "M {xa:.1} {y0:.1} L {xa:.1} {:.1} ", self.y(w[0].1));
                        in_run = true;
                    }
                    let _ = write!(s, "L {xb:.1} {:.1} ", self.y(w[1].1));
                    last_x = xb;
                } else if va > 0.0 && vb <= 0.0 {
                    let t = va / (va - vb).max(1e-9);
                    let xc = xa + (xb - xa) * t;
                    if !in_run {
                        let _ = write!(s, "M {xa:.1} {y0:.1} L {xa:.1} {:.1} ", self.y(w[0].1));
                    }
                    let _ = write!(s, "L {xc:.1} {y0:.1} Z ");
                    in_run = false;
                } else if va <= 0.0 && vb > 0.0 {
                    let t = (-va) / (vb - va).max(1e-9);
                    let xc = xa + (xb - xa) * t;
                    let _ = write!(s, "M {xc:.1} {y0:.1} L {xb:.1} {:.1} ", self.y(w[1].1));
                    in_run = true;
                    last_x = xb;
                }
            }
            if in_run {
                let _ = write!(s, "L {last_x:.1} {y0:.1} Z ");
            }
            s
        };
        (build(1.0), build(-1.0))
    }

    /// Closed band between `lo` and `hi`.
    fn band(&self, grid: &[f64], lo: &[f64], hi: &[f64]) -> String {
        let n = grid.len().min(lo.len()).min(hi.len());
        let pts: Vec<usize> = (0..n)
            .filter(|&i| {
                grid[i] >= self.f0 * 0.97 && grid[i] <= self.f1 * 1.03 && lo[i].is_finite() && hi[i].is_finite()
            })
            .collect();
        if pts.is_empty() {
            return String::new();
        }
        let mut s = String::new();
        for (k, &i) in pts.iter().enumerate() {
            let _ = write!(s, "{}{:.1} {:.1} ", if k == 0 { "M " } else { "L " }, self.x(grid[i]), self.y(hi[i]));
        }
        for &i in pts.iter().rev() {
            let _ = write!(s, "L {:.1} {:.1} ", self.x(grid[i]), self.y(lo[i]));
        }
        s.push('Z');
        s
    }

    /// Frame, vertical lines at the given ticks, horizontal lines every `step`.
    fn grid_with_ticks(
        &self,
        ticks: &[(f64, &str)],
        step: f64,
        fmt: impl Fn(f64) -> String,
    ) -> (String, Vec<AxisTick>, Vec<AxisTick>) {
        let mut grid = String::from("M 0 0 L 1000 0 L 1000 1000 L 0 1000 Z ");
        let mut x_ticks = Vec::new();
        for &(f, label) in ticks {
            if f < self.f0 * 0.99 || f > self.f1 * 1.01 {
                continue;
            }
            let x = self.x(f);
            let _ = write!(grid, "M {x:.1} 0 L {x:.1} 1000 ");
            x_ticks.push(AxisTick { pos: (x / 1000.0) as f32, label: label.into() });
        }
        let mut y_ticks = Vec::new();
        if step.is_finite() && step > 0.0 && self.top.is_finite() && self.bottom.is_finite() && self.top >= self.bottom
        {
            let mut v = (self.top / step).floor() * step;
            let mut guard = 0usize;
            while v >= self.bottom - 1e-9 && guard < 1000 {
                let y = self.y(v);
                let _ = write!(grid, "M 0 {y:.1} L 1000 {y:.1} ");
                let clean_v = if v.abs() < 1e-9 { 0.0 } else { v };
                y_ticks.push(AxisTick { pos: (y / 1000.0) as f32, label: fmt(clean_v).into() });
                v -= step;
                guard += 1;
            }
        }
        (grid, x_ticks, y_ticks)
    }

    fn data_with_ticks(
        self,
        ticks: &[(f64, &str)],
        step: f64,
        unit: &'static str,
        fmt: impl Fn(f64) -> String,
    ) -> PlotData {
        let (grid, x_ticks, y_ticks) = self.grid_with_ticks(ticks, step, fmt);
        PlotData {
            curves: Vec::new(),
            grid,
            x_ticks,
            y_ticks,
            legend: Vec::new(),
            log_f_min: self.f0.log10() as f32,
            log_f_max: self.f1.log10() as f32,
            y_top: self.top as f32,
            y_bottom: self.bottom as f32,
            y_unit: unit,
            heatmap: None,
        }
    }

    fn data(self, view: View, step: f64, unit: &'static str, fmt: impl Fn(f64) -> String) -> PlotData {
        self.data_with_ticks(view.ticks(), step, unit, fmt)
    }

    fn sample(&self, grid: &[f64], values: &[f64]) -> Vec<f32> {
        sample_log_grid(self.f0, self.f1, grid, values)
    }

    fn sample_phase(&self, grid: &[f64], degs: &[f64]) -> Vec<f32> {
        sample_log_phase(self.f0, self.f1, grid, degs)
    }
}

/// A legend entry with a short label and a longer hover text.
fn legend_tip(
    label: impl Into<slint::SharedString>,
    tip: impl Into<slint::SharedString>,
    color: Color,
    kind: i32,
) -> LegendItem {
    LegendItem { label: label.into(), color, kind, tip: tip.into() }
}

/// A "nice" grid step giving about `n` divisions over `span`.
pub(super) fn nice_step(span: f64, n: f64) -> f64 {
    let raw = (span / n).max(1e-6);
    let mag = 10f64.powf(raw.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if raw <= m * mag {
            return m * mag;
        }
    }
    10.0 * mag
}
