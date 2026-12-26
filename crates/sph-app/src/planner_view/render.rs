//! Heatmap image rendering for the Room planner: separable bicubic resampling with crisp
//! anti-aliased NaN edges, perceptually uniform Oklab quality maps with smoothstep contour lines,
//! complex-field interpolated standing-wave maps (accurate nodal nulls), and fast 30 fps animation.

pub use super::render_resample::percentile_range;
use super::render_resample::{
    build_coverage_mask, fill_gaps_with, lut_rgb, percentile_in_place, quality_lut, resample_bicubic_f32, BicubicTaps,
};
#[cfg(test)]
use super::render_resample::{catmull_rom, eval_oklab_ramp};
#[cfg(test)]
pub use super::render_resample::{fill_gaps, percentile_sorted};
use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};
use sph_core::planner::{Heatmap, MapKind};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

/// Quality colour ramp stops: red → amber → green.
pub const QUALITY_LO: (u8, u8, u8) = (239, 68, 68); // #ef4444
pub const QUALITY_MID: (u8, u8, u8) = (245, 158, 11); // #f59e0b
pub const QUALITY_HI: (u8, u8, u8) = (34, 197, 94); // #22c55e

/// Colorblind-safe perceptual quality ramp stops (Viridis-inspired: deep indigo → teal → warm gold).
pub const CVD_LO: (u8, u8, u8) = (88, 44, 131); // #582c83
pub const CVD_MID: (u8, u8, u8) = (20, 158, 148); // #149e94
pub const CVD_HI: (u8, u8, u8) = (234, 194, 24); // #eac218

/// Whether quality heatmaps render using the CVD-safe perceptual palette.
pub static CVD_PALETTE: AtomicBool = AtomicBool::new(false);

/// RGB colour triplet `(r, g, b)`.
pub type Rgb = (u8, u8, u8);

/// Active `(lo, mid, hi)` stops for quality heatmaps and their legend bar.
pub fn active_quality_stops() -> (Rgb, Rgb, Rgb) {
    if CVD_PALETTE.load(Ordering::Relaxed) {
        (CVD_LO, CVD_MID, CVD_HI)
    } else {
        (QUALITY_LO, QUALITY_MID, QUALITY_HI)
    }
}

/// Frequency diverging colour stops: blue (quiet) → transparent (0 dB) → red (loud).
pub const FREQ_LO: (u8, u8, u8) = (59, 130, 246); // #3b82f6
pub const FREQ_HI: (u8, u8, u8) = (239, 68, 68); // #ef4444

/// Period of one visual standing-wave cycle, seconds.
pub const WAVE_CYCLE_S: f64 = 1.2;

/// Maximum pixel dimension for quality maps (sharp on HiDPI displays so contours stay razor-crisp).
const QUALITY_MAX_SIDE: usize = 1200;
/// Pixels per heatmap cell for quality maps (before the `QUALITY_MAX_SIDE` cap).
const QUALITY_PX_PER_CELL: f64 = 16.0;
/// Maximum pixel dimension for standing-wave maps (nearly 3× sharper pixels while keeping frames < 2 ms).
const FREQ_MAX_SIDE: usize = 720;
/// Pixels per heatmap cell for standing-wave maps (before the `FREQ_MAX_SIDE` cap).
const FREQ_PX_PER_CELL: f64 = 10.0;
/// `20 / ln(10)` for fast natural-log dB conversion.
const LN_TO_DB: f32 = 8.685_89;

/// Colour ramp endpoints and percentile bounds produced alongside a rendered map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampInfo {
    /// 5th percentile of quality values (0..1) for Seat/Speaker, or -12.0 for Frequency.
    pub lo: f64,
    /// 95th percentile of quality values (0..1) for Seat/Speaker, or +12.0 for Frequency.
    pub hi: f64,
    pub has_data: bool,
}

/// Precomputed complex pressure field for animating a standing wave at 30 fps without
/// per-pixel trigonometry or re-sampling.
#[derive(Clone, Debug)]
pub struct WaveField {
    pub width: usize,
    pub height: usize,
    pub re: Vec<f32>,
    pub im: Vec<f32>,
    pub cov: Vec<f32>,
}

/// Everything rendered on a worker thread (all `Send`), ready to turn into a Slint `Image` on
/// the UI thread with zero heavy work left.
#[derive(Clone)]
pub struct RenderedHeatmap {
    pub buffer: SharedPixelBuffer<Rgba8Pixel>,
    pub ramp: RampInfo,
    pub wave: Option<WaveField>,
}

pub fn color_rgb((r, g, b): (u8, u8, u8)) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// Transparent 1 × 1 image used when the heatmap is off or empty.
pub fn empty_buffer() -> SharedPixelBuffer<Rgba8Pixel> {
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(1, 1);
    buf.make_mut_slice()[0] = Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
    buf
}

pub fn empty_image() -> Image {
    Image::from_rgba8(empty_buffer())
}

/// Output image dimensions: ~7 px per cell, clamped so neither side exceeds `max_side`.
#[cfg(test)]
pub fn image_size(nx: usize, ny: usize, max_side: usize) -> (usize, usize) {
    image_size_at(nx, ny, max_side, 7.0)
}

fn image_size_at(nx: usize, ny: usize, max_side: usize, px_per_cell: f64) -> (usize, usize) {
    let nx = nx.max(1);
    let ny = ny.max(1);
    let max_side = max_side.max(1);
    let scale = px_per_cell.min(max_side as f64 / nx.max(ny) as f64).max(1.0);
    let w = ((nx as f64 * scale).round() as usize).clamp(1, max_side);
    let h = ((ny as f64 * scale).round() as usize).clamp(1, max_side);
    (w, h)
}

/// Smooth red → amber → green colour ramp for quality `t` in `0..=1` (piecewise Oklab).
#[cfg(test)]
pub fn quality_color(t: f64) -> (u8, u8, u8) {
    eval_oklab_ramp(t, QUALITY_LO, QUALITY_MID, QUALITY_HI)
}

#[inline]
fn diverging_pixel_f32(s: f32, base_a_255: f32, coverage: f32) -> Rgba8Pixel {
    if !s.is_finite() || coverage <= 1e-4 {
        return Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
    }
    let s = s.clamp(-1.0, 1.0);
    let mag = s.abs();
    // Slight curve boosts moderate ±3..±6 dB variations while keeping 0 completely transparent.
    let shaped = (mag * (1.25 - 0.25 * mag)).min(1.0);
    let a = (shaped * base_a_255 * coverage + 0.5) as u8;
    if a == 0 {
        Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 }
    } else if s >= 0.0 {
        Rgba8Pixel { r: FREQ_HI.0, g: FREQ_HI.1, b: FREQ_HI.2, a }
    } else {
        Rgba8Pixel { r: FREQ_LO.0, g: FREQ_LO.1, b: FREQ_LO.2, a }
    }
}

/// Diverging blue (negative) → transparent (0) → red (positive) colour + alpha for `s` in `-1..=1`.
#[cfg(test)]
pub fn diverging_pixel(s: f64, base_alpha: f64, coverage: f64) -> Rgba8Pixel {
    if !s.is_finite() || coverage <= 1e-6 {
        return Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
    }
    diverging_pixel_f32(s as f32, (base_alpha * 255.0) as f32, coverage.clamp(0.0, 1.0) as f32)
}

/// Bilinear sample of a row-major `nx × ny` scalar grid at fractional cell-centre coordinates
/// `(fx, fy)` where `(0.0, 0.0)` is the centre of cell `(0, 0)`.
///
/// NaN / non-finite cells contribute zero weight: returns `Some((value, coverage))` where
/// `coverage` is the total weight of finite neighbours (`0..=1`), or `None` if all four are NaN.
pub fn sample_bilinear(values: &[f64], nx: usize, ny: usize, fx: f64, fy: f64) -> Option<(f64, f64)> {
    if nx == 0 || ny == 0 || values.len() < nx * ny {
        return None;
    }
    let i0 = fx.floor() as isize;
    let j0 = fy.floor() as isize;
    let tx = fx - i0 as f64;
    let ty = fy - j0 as f64;
    let clamp_i = |i: isize| i.clamp(0, nx as isize - 1) as usize;
    let clamp_j = |j: isize| j.clamp(0, ny as isize - 1) as usize;

    let corners = [
        ((1.0 - tx) * (1.0 - ty), values[clamp_j(j0) * nx + clamp_i(i0)]),
        (tx * (1.0 - ty), values[clamp_j(j0) * nx + clamp_i(i0 + 1)]),
        ((1.0 - tx) * ty, values[clamp_j(j0 + 1) * nx + clamp_i(i0)]),
        (tx * ty, values[clamp_j(j0 + 1) * nx + clamp_i(i0 + 1)]),
    ];
    let mut v_sum = 0.0;
    let mut w_sum = 0.0;
    for (w, v) in corners {
        if v.is_finite() {
            v_sum += w * v;
            w_sum += w;
        }
    }
    if w_sum <= 1e-6 {
        None
    } else {
        Some((v_sum / w_sum, w_sum.clamp(0.0, 1.0)))
    }
}

/// Bilinear sample of a heatmap at physical room coordinates `(x, y)` in metres.
pub fn sample_heatmap_at_m(hm: &Heatmap, room_w: f64, room_l: f64, x: f64, y: f64) -> Option<f64> {
    if room_w <= 0.0 || room_l <= 0.0 || hm.nx == 0 || hm.ny == 0 {
        return None;
    }
    let fx = x / room_w * hm.nx as f64 - 0.5;
    let fy = y / room_l * hm.ny as f64 - 0.5;
    sample_bilinear(&hm.values, hm.nx, hm.ny, fx, fy).map(|(v, _)| v)
}

/// Base opacity for the heatmap overlay (slightly richer in dark theme).
pub fn base_alpha(dark: bool) -> f64 {
    if dark {
        0.64
    } else {
        0.58
    }
}

/// Render a `Heatmap` into a `SharedPixelBuffer<Rgba8Pixel>` (plus legend bounds and, for
/// frequency maps, the precomputed `WaveField`). Safe to run on a background thread.
pub fn render_heatmap(hm: &Heatmap, dark: bool) -> RenderedHeatmap {
    let Some(n) = hm.nx.checked_mul(hm.ny) else {
        return RenderedHeatmap {
            buffer: empty_buffer(),
            ramp: RampInfo { lo: 0.0, hi: 1.0, has_data: false },
            wave: None,
        };
    };
    if n == 0 || hm.values.len() < n {
        return RenderedHeatmap {
            buffer: empty_buffer(),
            ramp: RampInfo { lo: 0.0, hi: 1.0, has_data: false },
            wave: None,
        };
    }
    match hm.kind {
        MapKind::Seat | MapKind::Speaker { .. } => render_quality_values(&hm.values, hm.nx, hm.ny, dark),
        MapKind::Frequency { .. } => render_frequency_map(hm, dark),
        // Clarity in dB onto the quality scale (red blurred → green clear); legend maps back with `clarity_db`.
        MapKind::Clarity => {
            let q_vals: Vec<f64> = hm.values[..n].iter().map(|&db| clarity_q(db)).collect();
            render_quality_values(&q_vals, hm.nx, hm.ny, dark)
        }
    }
}

/// Clarity C50 (dB) that maps to quality 0 and 1 on a clarity map.
pub const CLARITY_DB_RANGE: (f64, f64) = (-6.0, 6.0);

/// Clarity C50 (dB) on the 0..1 quality scale (not clamped: the map stretches its own range).
pub fn clarity_q(db: f64) -> f64 {
    (db - CLARITY_DB_RANGE.0) / (CLARITY_DB_RANGE.1 - CLARITY_DB_RANGE.0)
}

/// Inverse of [`clarity_q`].
pub fn clarity_db(q: f64) -> f64 {
    CLARITY_DB_RANGE.0 + q * (CLARITY_DB_RANGE.1 - CLARITY_DB_RANGE.0)
}

/// Bicubic (Catmull-Rom) sample of a gap-free row-major grid at cell-centre coordinates.
#[cfg(test)]
pub fn sample_bicubic(values: &[f64], nx: usize, ny: usize, fx: f64, fy: f64) -> f64 {
    let i0 = fx.floor();
    let j0 = fy.floor();
    let wx = catmull_rom(fx - i0);
    let wy = catmull_rom(fy - j0);
    let (i0, j0) = (i0 as isize, j0 as isize);
    let mut acc = 0.0;
    for (b, wyb) in wy.iter().enumerate() {
        let j = (j0 - 1 + b as isize).clamp(0, ny as isize - 1) as usize;
        let row = &values[j * nx..(j + 1) * nx];
        let mut r = 0.0;
        for (a, wxa) in wx.iter().enumerate() {
            let i = (i0 - 1 + a as isize).clamp(0, nx as isize - 1) as usize;
            r += wxa * row[i];
        }
        acc += wyb * r;
    }
    acc
}

fn render_quality_values(values: &[f64], nx: usize, ny: usize, dark: bool) -> RenderedHeatmap {
    render_quality_values_with_palette(values, nx, ny, dark, CVD_PALETTE.load(Ordering::Relaxed))
}

pub(super) fn render_quality_values_with_palette(
    values: &[f64],
    nx: usize,
    ny: usize,
    dark: bool,
    cvd: bool,
) -> RenderedHeatmap {
    let empty =
        || RenderedHeatmap { buffer: empty_buffer(), ramp: RampInfo { lo: 0.0, hi: 1.0, has_data: false }, wave: None };
    let n_cells = nx * ny;
    let slice = &values[..n_cells];
    let has_nan = slice.iter().any(|v| !v.is_finite());

    let Some((p05, p95)) = percentile_range(slice) else {
        return empty();
    };
    let (scale_lo, scale_hi) = if (p95 - p05).abs() < 1e-4 {
        let mid = 0.5 * (p05 + p95);
        // Clarity maps are un-clamped and can lie outside 0..=1; keep uniform high/low at green/red.
        if mid > 1.0 {
            (mid - 0.05, mid)
        } else if mid < 0.0 {
            (mid, mid + 0.05)
        } else {
            ((mid - 0.05).max(0.0), (mid + 0.05).min(1.0))
        }
    } else {
        (p05, p95)
    };
    let span = scale_hi - scale_lo;
    let inv_span = if span.is_finite() && span > 1e-6 { (1.0 / span) as f32 } else { 0.0 };
    let lo_f = scale_lo as f32;

    let (w, h) = image_size_at(nx, ny, QUALITY_MAX_SIDE, QUALITY_PX_PER_CELL);
    let taps_x = BicubicTaps::new(nx, w);
    let taps_y = BicubicTaps::new(ny, h);
    let mut horiz = Vec::new();
    let mut grid_t = vec![0.0_f32; w * h];

    let grid_cov = if has_nan {
        let mut filled = slice.to_vec();
        if !fill_gaps_with(nx, ny, &mut filled, None) {
            return empty();
        }
        resample_bicubic_f32(&filled, nx, ny, &taps_x, &taps_y, &mut horiz, &mut grid_t);
        let valid: Vec<f32> = slice.iter().map(|v| if v.is_finite() { 1.0 } else { 0.0 }).collect();
        Some(build_coverage_mask(&valid, nx, ny, w, h))
    } else {
        resample_bicubic_f32(slice, nx, ny, &taps_x, &taps_y, &mut horiz, &mut grid_t);
        None
    };

    if inv_span == 0.0 {
        grid_t.fill(0.5);
    } else {
        for t in &mut grid_t {
            let v = (*t - lo_f) * inv_span;
            *t = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        }
    }

    let lut = quality_lut(cvd);
    let alpha_base = base_alpha(dark) as f32;
    let alpha_u8 = (alpha_base * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    // Pre-packed RGBA LUT gives a single 4-byte copy for the ~90% of pixels outside contour lines.
    let lut_px: [Rgba8Pixel; 512] = std::array::from_fn(|i| {
        let [r, g, b] = lut[i];
        Rgba8Pixel {
            r: (r + 0.5).clamp(0.0, 255.0) as u8,
            g: (g + 0.5).clamp(0.0, 255.0) as u8,
            b: (b + 0.5).clamp(0.0, 255.0) as u8,
            a: alpha_u8,
        }
    });
    let dark_ink = if dark { [16.0_f32, 16.0_f32, 16.0_f32] } else { [24.0_f32, 28.0_f32, 38.0_f32] };
    let light_ink = [236.0_f32, 236.0_f32, 236.0_f32];
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    let px = buf.make_mut_slice();
    let max_x = w - 1;
    let max_y = h - 1;

    for y in 0..h {
        let row = y * w;
        let row_up = if y > 0 { row - w } else { row };
        let row_dn = if y < max_y { row + w } else { row };
        let cov_row = grid_cov.as_deref().map(|c| &c[row..row + w]);
        let dst_row = &mut px[row..row + w];
        let t_row = &grid_t[row..row + w];
        let t_up = &grid_t[row_up..row_up + w];
        let t_dn = &grid_t[row_dn..row_dn + w];
        for x in 0..w {
            let cov = cov_row.map_or(1.0, |c| c[x]);
            if cov <= 1e-4 {
                dst_row[x] = Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
                continue;
            }
            let t = t_row[x];
            let lut_idx = ((t * 511.0 + 0.5) as usize).min(511);

            // Nearest of the 4 evenly spaced levels [0.20, 0.40, 0.60, 0.80] in O(1) without roundf.
            const LEVELS: [f32; 6] = [0.20, 0.20, 0.40, 0.60, 0.80, 0.80];
            let lvl = LEVELS[(t * 5.0 + 0.5) as usize];
            let d = (t - lvl).abs();
            let xl = if x > 0 { x - 1 } else { x };
            let xr = if x < max_x { x + 1 } else { x };
            let gx = (t_row[xr] - t_row[xl]) * 0.5;
            let gy = (t_dn[x] - t_up[x]) * 0.5;
            let g2 = gx * gx + gy * gy;
            // Skip contour shading and sqrt for ~90% of pixels outside the 1.15 px AA band.
            if !(g2 > 1e-10 && d * d < 1.3225 * g2) {
                let base = lut_px[lut_idx];
                dst_row[x] = if cov >= 0.9999 {
                    base
                } else {
                    Rgba8Pixel { r: base.r, g: base.g, b: base.b, a: (alpha_base * cov * 255.0 + 0.5) as u8 }
                };
                continue;
            }

            let [mut r, mut g, mut b] = lut_rgb(lut, t);
            let px_dist = d / g2.sqrt();
            let u = ((1.15 - px_dist) * (1.0 / 0.85)).clamp(0.0, 1.0);
            let line = u * u * (3.0 - 2.0 * u);
            // Smooth pale ink on deep CVD indigo/slate in dark theme only (on light theme, white
            // backing already lifts indigo to a bright lavender where dark charcoal ink reads best).
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let lt = if cvd && dark { ((112.0 - lum) * (1.0 / 32.0)).clamp(0.0, 1.0) } else { 0.0 };
            let ink_r = dark_ink[0] + (light_ink[0] - dark_ink[0]) * lt;
            let ink_g = dark_ink[1] + (light_ink[1] - dark_ink[1]) * lt;
            let ink_b = dark_ink[2] + (light_ink[2] - dark_ink[2]) * lt;
            let mix = line * (0.42 - 0.04 * lt);
            r += (ink_r - r) * mix;
            g += (ink_g - g) * mix;
            b += (ink_b - b) * mix;
            let alpha = (alpha_base + (1.0 - alpha_base) * line * 0.16).min(1.0);

            dst_row[x] = Rgba8Pixel {
                r: (r + 0.5).clamp(0.0, 255.0) as u8,
                g: (g + 0.5).clamp(0.0, 255.0) as u8,
                b: (b + 0.5).clamp(0.0, 255.0) as u8,
                a: (alpha * cov * 255.0 + 0.5).clamp(0.0, 255.0) as u8,
            };
        }
    }

    RenderedHeatmap { buffer: buf, ramp: RampInfo { lo: p05, hi: p95, has_data: true }, wave: None }
}

type ComplexField = (Vec<f32>, Vec<f32>, Vec<f32>, f32);

/// Resample the complex pressure field `(re, im)` once with separable bicubic Catmull-Rom so
/// both static dB standing-wave maps and animated frames share exact curved nodal nulls.
fn build_complex_field(hm: &Heatmap, w: usize, h: usize) -> Option<ComplexField> {
    let n_cells = hm.nx * hm.ny;
    if n_cells == 0 || hm.values.len() < n_cells || w == 0 || h == 0 {
        return None;
    }
    let phases = hm.phase.as_deref();
    let mut cell_re = vec![f64::NAN; n_cells];
    let mut cell_im = vec![f64::NAN; n_cells];
    let mut finite_amps = Vec::with_capacity(n_cells);
    let mut has_nan = false;

    for i in 0..n_cells {
        let db = hm.values[i];
        let ph = phases.and_then(|p| p.get(i).copied()).unwrap_or(0.0);
        if db.is_finite() && ph.is_finite() {
            let lin = 10.0_f64.powf(db.clamp(-40.0, 24.0) / 20.0);
            let (s, c) = ph.sin_cos();
            cell_re[i] = lin * c;
            cell_im[i] = lin * s;
            finite_amps.push(lin);
        } else {
            has_nan = true;
        }
    }
    if finite_amps.is_empty() {
        return None;
    }
    // Normalize animated wave so the 95th-percentile antinode reaches ~1.0.
    let wave_scale = percentile_in_place(&mut finite_amps, 0.95).max(1.0) as f32;

    if has_nan && !fill_gaps_with(hm.nx, hm.ny, &mut cell_re, Some(&mut cell_im)) {
        return None;
    }

    let taps_x = BicubicTaps::new(hm.nx, w);
    let taps_y = BicubicTaps::new(hm.ny, h);
    let mut horiz = Vec::new();
    let n_px = w * h;
    let mut re = vec![0.0_f32; n_px];
    let mut im = vec![0.0_f32; n_px];
    resample_bicubic_f32(&cell_re, hm.nx, hm.ny, &taps_x, &taps_y, &mut horiz, &mut re);
    resample_bicubic_f32(&cell_im, hm.nx, hm.ny, &taps_x, &taps_y, &mut horiz, &mut im);

    let cov = if has_nan {
        let valid: Vec<f32> = cell_re
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let db = hm.values[i];
                let ph = phases.and_then(|p| p.get(i).copied()).unwrap_or(0.0);
                if db.is_finite() && ph.is_finite() {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        build_coverage_mask(&valid, hm.nx, hm.ny, w, h)
    } else {
        vec![1.0_f32; n_px]
    };

    Some((re, im, cov, wave_scale))
}

fn render_frequency_map(hm: &Heatmap, dark: bool) -> RenderedHeatmap {
    let (w, h) = image_size_at(hm.nx, hm.ny, FREQ_MAX_SIDE, FREQ_PX_PER_CELL);
    let alpha_base = if dark { 0.68_f32 } else { 0.62_f32 } * 255.0;
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    let px = buf.make_mut_slice();

    // Complex bicubic interpolation gives physically exact curved nodal nulls with a single pass.
    if let Some((mut re, mut im, cov, wave_scale)) = build_complex_field(hm, w, h) {
        let inv_wave = 1.0 / wave_scale;
        let inv_wave_sq = inv_wave * inv_wave;
        // 10^(-12/10) and 10^(+12/10): outside this band `s` saturates to ±1 without calling `ln()`.
        const MAG2_LO: f32 = 0.063_095_73;
        const MAG2_HI: f32 = 15.848_932;
        const HALF_LN_TO_DB_DIV_12: f32 = 0.5 * LN_TO_DB / 12.0;
        let alpha_u8 = (alpha_base + 0.5) as u8;
        let hi_full = Rgba8Pixel { r: FREQ_HI.0, g: FREQ_HI.1, b: FREQ_HI.2, a: alpha_u8 };
        let lo_full = Rgba8Pixel { r: FREQ_LO.0, g: FREQ_LO.1, b: FREQ_LO.2, a: alpha_u8 };

        for i in 0..w * h {
            let c = cov[i];
            if c <= 1e-4 {
                px[i] = Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
                re[i] = 0.0;
                im[i] = 0.0;
                continue;
            }
            let r = re[i];
            let m = im[i];
            let mag2 = r * r + m * m;
            px[i] = if mag2 >= MAG2_HI && c >= 0.9999 {
                hi_full
            } else if mag2 <= MAG2_LO && c >= 0.9999 {
                lo_full
            } else {
                let s = if mag2 >= MAG2_HI {
                    1.0
                } else if mag2 <= MAG2_LO {
                    -1.0
                } else {
                    HALF_LN_TO_DB_DIV_12 * mag2.ln()
                };
                diverging_pixel_f32(s, alpha_base, c)
            };

            let mut wr = r * inv_wave;
            let mut wi = m * inv_wave;
            let wmag2 = mag2 * inv_wave_sq;
            if wmag2 > 2.25 {
                let s = 1.5 / wmag2.sqrt();
                wr *= s;
                wi *= s;
            }
            re[i] = wr;
            im[i] = wi;
        }
        let wave = Some(WaveField { width: w, height: h, re, im, cov });
        return RenderedHeatmap { buffer: buf, ramp: RampInfo { lo: -12.0, hi: 12.0, has_data: true }, wave };
    }

    RenderedHeatmap { buffer: empty_buffer(), ramp: RampInfo { lo: -12.0, hi: 12.0, has_data: false }, wave: None }
}

/// Precompute the bicubically interpolated complex field `(re, im) = |p| · (cos φ, sin φ)` at
/// pixel resolution so each wave animation frame is a single multiply-add per pixel with zero
/// phase-wrap seam artifacts.
#[cfg(test)]
pub fn build_wave_field(hm: &Heatmap, w: usize, h: usize) -> Option<WaveField> {
    let (mut re, mut im, cov, wave_scale) = build_complex_field(hm, w, h)?;
    let inv_wave = 1.0 / wave_scale;
    for ((r, m), &c) in re.iter_mut().zip(&mut im).zip(&cov) {
        if c <= 1e-4 {
            *r = 0.0;
            *m = 0.0;
            continue;
        }
        let mut wr = *r * inv_wave;
        let mut wi = *m * inv_wave;
        let wmag = (wr * wr + wi * wi).sqrt();
        if wmag > 1.5 {
            let s = 1.5 / wmag;
            wr *= s;
            wi *= s;
        }
        *r = wr;
        *m = wi;
    }
    Some(WaveField { width: w, height: h, re, im, cov })
}

/// Render one standing-wave animation frame at time `t_secs`:
/// `value = Re{P · e^{+j ω_vis t}} = |p| · cos(phase + ω_vis · t) = re · cos(θ) − im · sin(θ)`.
pub fn render_wave_frame(field: &WaveField, t_secs: f64, dark: bool) -> SharedPixelBuffer<Rgba8Pixel> {
    let theta = (t_secs / WAVE_CYCLE_S) * 2.0 * PI;
    let cos_t = theta.cos() as f32;
    let sin_t = theta.sin() as f32;
    let base_a = if dark { 0.68_f32 } else { 0.62_f32 } * 255.0;

    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(field.width as u32, field.height as u32);
    let px = buf.make_mut_slice();

    for (((dst, &r), &i), &c) in px.iter_mut().zip(&field.re).zip(&field.im).zip(&field.cov) {
        if c <= 1e-4 {
            *dst = Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
            continue;
        }
        let v = (r * cos_t - i * sin_t).clamp(-1.0, 1.0);
        let mag = v.abs();
        let shaped = (mag * (1.25 - 0.25 * mag)).min(1.0);
        let a = (shaped * base_a * c + 0.5) as u8;
        if a == 0 {
            *dst = Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 };
        } else if v >= 0.0 {
            *dst = Rgba8Pixel { r: FREQ_HI.0, g: FREQ_HI.1, b: FREQ_HI.2, a };
        } else {
            *dst = Rgba8Pixel { r: FREQ_LO.0, g: FREQ_LO.1, b: FREQ_LO.2, a };
        }
    }
    buf
}
