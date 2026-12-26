//! Fast O(N) gap filling, quickselect percentiles, separable bicubic resampling, and
//! piecewise Oklab colour-ramp LUTs for Room planner heatmaps.

use super::render::{Rgb, CVD_HI, CVD_LO, CVD_MID, QUALITY_HI, QUALITY_LO, QUALITY_MID};
use std::sync::OnceLock;

const LUT_LEN: usize = 512;

/// Linearly interpolated percentile `p` (0..=1) of an already-sorted non-empty slice.
#[cfg(test)]
pub fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    debug_assert!(!sorted.is_empty());
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = p.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = idx - lo as f64;
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}

/// Linearly interpolated percentile `p` (0..=1) in O(N) expected time using quickselect.
pub(super) fn percentile_in_place(values: &mut [f64], p: f64) -> f64 {
    debug_assert!(!values.is_empty());
    let n = values.len();
    if n == 1 {
        return values[0];
    }
    let idx = p.clamp(0.0, 1.0) * (n - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = (lo + 1).min(n - 1);
    let frac = idx - lo as f64;
    let (_, &mut lo_v, right) = values.select_nth_unstable_by(lo, f64::total_cmp);
    if hi == lo || right.is_empty() {
        return lo_v;
    }
    let hi_v = right.iter().copied().fold(f64::INFINITY, f64::min);
    lo_v + (hi_v - lo_v) * frac
}

/// 5th–95th percentile range of finite values in `values` in O(N) expected time.
pub fn percentile_range(values: &[f64]) -> Option<(f64, f64)> {
    let mut finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return None;
    }
    let p95 = percentile_in_place(&mut finite, 0.95);
    let n = finite.len();
    let p05 = if n >= 4 {
        let hi_idx = (0.95 * (n - 1) as f64).floor() as usize;
        // `finite[..=hi_idx]` is already partitioned to hold all smallest elements up to `hi_idx`;
        // calling with the original `n` indices keeps interpolation exact.
        let idx = 0.05 * (n - 1) as f64;
        let lo = idx.floor() as usize;
        let hi = lo + 1;
        let frac = idx - lo as f64;
        let slice = &mut finite[..=hi_idx];
        let (_, &mut lo_v, right) = slice.select_nth_unstable_by(lo, f64::total_cmp);
        let hi_v =
            if hi <= hi_idx && !right.is_empty() { right.iter().copied().fold(f64::INFINITY, f64::min) } else { lo_v };
        lo_v + (hi_v - lo_v) * frac
    } else {
        percentile_in_place(&mut finite, 0.05)
    };
    Some((p05, p95))
}

/// `values` with every non-finite cell replaced by the distance-weighted average of its finite
/// neighbours, growing inward wave-by-wave in O(N) time without cloning the full grid per ring.
/// `None` if nothing is finite.
#[cfg(test)]
pub fn fill_gaps(values: &[f64], nx: usize, ny: usize) -> Option<Vec<f64>> {
    let n = nx.checked_mul(ny)?;
    if values.len() < n {
        return None;
    }
    let mut out = values[..n].to_vec();
    fill_gaps_with(nx, ny, &mut out, None).then_some(out)
}

/// O(N) multi-source BFS gap filler operating on `a` and optionally a co-located grid `b`
/// (e.g. real and imaginary complex pressure) sharing the same validity mask.
pub(super) fn fill_gaps_with(nx: usize, ny: usize, a: &mut [f64], mut b: Option<&mut [f64]>) -> bool {
    const DIRS: [(isize, isize, f64); 8] =
        [(-1, 0, 1.0), (1, 0, 1.0), (0, -1, 1.0), (0, 1, 1.0), (-1, -1, 0.7), (-1, 1, 0.7), (1, -1, 0.7), (1, 1, 0.7)];
    let Some(n) = nx.checked_mul(ny) else {
        return false;
    };
    if n == 0 || a.len() < n || b.as_ref().is_some_and(|bv| bv.len() < n) {
        return false;
    }
    let is_valid = |idx: usize, a: &[f64], b: &Option<&mut [f64]>| -> bool {
        a[idx].is_finite() && b.as_ref().is_none_or(|bv| bv[idx].is_finite())
    };
    let mut known = vec![false; n];
    let mut missing = 0usize;
    for (idx, slot) in known.iter_mut().enumerate().take(n) {
        if is_valid(idx, a, &b) {
            *slot = true;
        } else {
            missing += 1;
        }
    }
    if missing == n {
        return false;
    }
    if missing == 0 {
        return true;
    }

    let (nx_i, ny_i) = (nx as isize, ny as isize);
    let mut queued = known.clone();
    let mut frontier = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            let idx = j * nx + i;
            if known[idx] {
                continue;
            }
            let touches = DIRS.iter().any(|&(dj, di, _)| {
                let (jj, ii) = (j as isize + dj, i as isize + di);
                jj >= 0 && ii >= 0 && jj < ny_i && ii < nx_i && known[jj as usize * nx + ii as usize]
            });
            if touches {
                queued[idx] = true;
                frontier.push(idx);
            }
        }
    }

    let mut next_frontier = Vec::new();
    let mut updates: Vec<(usize, f64, f64)> = Vec::new();
    while !frontier.is_empty() {
        updates.clear();
        next_frontier.clear();
        for &idx in &frontier {
            let (j, i) = ((idx / nx) as isize, (idx % nx) as isize);
            let (mut sa, mut sb, mut sw) = (0.0, 0.0, 0.0);
            for &(dj, di, w) in &DIRS {
                let (jj, ii) = (j + dj, i + di);
                if jj < 0 || ii < 0 || jj >= ny_i || ii >= nx_i {
                    continue;
                }
                let ni = jj as usize * nx + ii as usize;
                if known[ni] {
                    sa += w * a[ni];
                    if let Some(ref bv) = b {
                        sb += w * bv[ni];
                    }
                    sw += w;
                } else if !queued[ni] {
                    queued[ni] = true;
                    next_frontier.push(ni);
                }
            }
            if sw > 0.0 {
                updates.push((idx, sa / sw, sb / sw));
            }
        }
        for &(idx, va, vb) in &updates {
            a[idx] = va;
            if let Some(ref mut bv) = b {
                bv[idx] = vb;
            }
            known[idx] = true;
        }
        std::mem::swap(&mut frontier, &mut next_frontier);
    }
    true
}

/// Catmull-Rom weights for fractional offset `t` (0..1) between the 2nd and 3rd of 4 samples.
#[inline]
pub(super) fn catmull_rom(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [0.5 * (-t3 + 2.0 * t2 - t), 0.5 * (3.0 * t3 - 5.0 * t2 + 2.0), 0.5 * (-3.0 * t3 + 4.0 * t2 + t), 0.5 * (t3 - t2)]
}

/// Precomputed 1D Catmull-Rom tap indices and weights for separable bicubic resampling.
pub(super) struct BicubicTaps {
    idx: Vec<[usize; 4]>,
    w: Vec<[f32; 4]>,
}

impl BicubicTaps {
    pub(super) fn new(in_len: usize, out_len: usize) -> Self {
        let mut idx = Vec::with_capacity(out_len);
        let mut w = Vec::with_capacity(out_len);
        let inv_out = 1.0 / out_len.max(1) as f64;
        let in_f = in_len as f64;
        let max_i = in_len.saturating_sub(1) as isize;
        for o in 0..out_len {
            let f = (o as f64 + 0.5) * inv_out * in_f - 0.5;
            let i0 = f.floor();
            let ws = catmull_rom(f - i0);
            let i0 = i0 as isize;
            idx.push([
                (i0 - 1).clamp(0, max_i) as usize,
                i0.clamp(0, max_i) as usize,
                (i0 + 1).clamp(0, max_i) as usize,
                (i0 + 2).clamp(0, max_i) as usize,
            ]);
            w.push([ws[0] as f32, ws[1] as f32, ws[2] as f32, ws[3] as f32]);
        }
        Self { idx, w }
    }
}

/// Separable Catmull-Rom resample of a gap-free `nx × ny` `f64` grid into a `w × h` `f32` buffer.
/// Roughly 4× fewer taps and far better cache locality than 2D 4×4 sampling per output pixel.
pub(super) fn resample_bicubic_f32(
    src: &[f64],
    nx: usize,
    ny: usize,
    taps_x: &BicubicTaps,
    taps_y: &BicubicTaps,
    horiz: &mut Vec<f32>,
    out: &mut [f32],
) {
    let w = taps_x.idx.len();
    let h = taps_y.idx.len();
    debug_assert_eq!(out.len(), w * h);
    horiz.resize(ny * w, 0.0);

    for j in 0..ny {
        let srow = &src[j * nx..(j + 1) * nx];
        let hrow = &mut horiz[j * w..(j + 1) * w];
        for ((dst, ix), wx) in hrow.iter_mut().zip(&taps_x.idx).zip(&taps_x.w) {
            *dst = wx[0] * srow[ix[0]] as f32
                + wx[1] * srow[ix[1]] as f32
                + wx[2] * srow[ix[2]] as f32
                + wx[3] * srow[ix[3]] as f32;
        }
    }

    for y in 0..h {
        let iy = taps_y.idx[y];
        let wy = taps_y.w[y];
        let r0 = &horiz[iy[0] * w..(iy[0] + 1) * w];
        let r1 = &horiz[iy[1] * w..(iy[1] + 1) * w];
        let r2 = &horiz[iy[2] * w..(iy[2] + 1) * w];
        let r3 = &horiz[iy[3] * w..(iy[3] + 1) * w];
        let dst = &mut out[y * w..(y + 1) * w];
        let (w0, w1, w2, w3) = (wy[0], wy[1], wy[2], wy[3]);
        for x in 0..w {
            dst[x] = w0 * r0[x] + w1 * r1[x] + w2 * r2[x] + w3 * r3[x];
        }
    }
}

/// Crisp anti-aliased edge ramp around `cov = 0.5`: eliminates the wide blurry fog next to
/// furniture, cutouts, and sloped ceilings while staying smooth over ~2–3 pixels.
#[inline]
pub(super) fn smoothstep_edge(cov: f32) -> f32 {
    let t = ((cov - 0.40) * 5.0).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Separable bilinear coverage mask (`0.0` outside / NaN, `1.0` inside) with crisp edge AA.
/// Only invoked when the input grid actually contains non-finite cells.
pub(super) fn build_coverage_mask(valid: &[f32], nx: usize, ny: usize, w: usize, h: usize) -> Vec<f32> {
    let max_i = nx.saturating_sub(1) as isize;
    let max_j = ny.saturating_sub(1) as isize;
    let inv_w = 1.0 / w.max(1) as f64;
    let inv_h = 1.0 / h.max(1) as f64;
    let (nx_f, ny_f) = (nx as f64, ny as f64);

    let mut xi = Vec::with_capacity(w);
    let mut xw = Vec::with_capacity(w);
    for x in 0..w {
        let fx = (x as f64 + 0.5) * inv_w * nx_f - 0.5;
        let i0 = fx.floor();
        let tx = (fx - i0) as f32;
        let i0 = i0 as isize;
        xi.push((i0.clamp(0, max_i) as usize, (i0 + 1).clamp(0, max_i) as usize));
        xw.push((1.0 - tx, tx));
    }

    let mut horiz = vec![0.0_f32; ny * w];
    for j in 0..ny {
        let srow = &valid[j * nx..(j + 1) * nx];
        let hrow = &mut horiz[j * w..(j + 1) * w];
        for ((dst, &(i0, i1)), &(w0, w1)) in hrow.iter_mut().zip(&xi).zip(&xw) {
            *dst = w0 * srow[i0] + w1 * srow[i1];
        }
    }

    let mut out = vec![0.0_f32; w * h];
    for y in 0..h {
        let fy = (y as f64 + 0.5) * inv_h * ny_f - 0.5;
        let j0 = fy.floor();
        let ty = (fy - j0) as f32;
        let j0 = j0 as isize;
        let r0 = &horiz[j0.clamp(0, max_j) as usize * w..][..w];
        let r1 = &horiz[(j0 + 1).clamp(0, max_j) as usize * w..][..w];
        let (wy0, wy1) = (1.0 - ty, ty);
        let dst = &mut out[y * w..(y + 1) * w];
        for x in 0..w {
            dst[x] = smoothstep_edge(wy0 * r0[x] + wy1 * r1[x]);
        }
    }
    out
}

#[inline]
fn srgb_to_lin(c: u8) -> f64 {
    let v = c as f64 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn lin_to_srgb(v: f64) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn rgb_to_oklab((r, g, b): Rgb) -> [f64; 3] {
    let (r, g, b) = (srgb_to_lin(r), srgb_to_lin(g), srgb_to_lin(b));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

fn oklab_to_rgb([big_l, a, b]: [f64; 3]) -> Rgb {
    let l = big_l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m = big_l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s = big_l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l3, m3, s3) = (l * l * l, m * m * m, s * s * s);
    let r = 4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3;
    let g = -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3;
    let b = -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3;
    (lin_to_srgb(r), lin_to_srgb(g), lin_to_srgb(b))
}

/// Piecewise Oklab interpolation between `(lo → mid)` and `(mid → hi)` so endpoints and the
/// exact midpoint match the UI legend stops while mid-transitions stay vibrant and uniform.
pub(super) fn eval_oklab_ramp(t: f64, lo: Rgb, mid: Rgb, hi: Rgb) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 {
        return lo;
    }
    if t == 0.5 {
        return mid;
    }
    if t == 1.0 {
        return hi;
    }
    let (a, b, u) = if t < 0.5 { (lo, mid, t * 2.0) } else { (mid, hi, (t - 0.5) * 2.0) };
    let la = rgb_to_oklab(a);
    let lb = rgb_to_oklab(b);
    oklab_to_rgb([la[0] + (lb[0] - la[0]) * u, la[1] + (lb[1] - la[1]) * u, la[2] + (lb[2] - la[2]) * u])
}

fn build_lut(lo: Rgb, mid: Rgb, hi: Rgb) -> [[f32; 3]; LUT_LEN] {
    let mut lut = [[0.0_f32; 3]; LUT_LEN];
    for (i, slot) in lut.iter_mut().enumerate() {
        let (r, g, b) = eval_oklab_ramp(i as f64 / (LUT_LEN - 1) as f64, lo, mid, hi);
        *slot = [r as f32, g as f32, b as f32];
    }
    lut
}

pub(super) fn quality_lut(cvd: bool) -> &'static [[f32; 3]; LUT_LEN] {
    static CLASSIC: OnceLock<[[f32; 3]; LUT_LEN]> = OnceLock::new();
    static CVD: OnceLock<[[f32; 3]; LUT_LEN]> = OnceLock::new();
    if cvd {
        CVD.get_or_init(|| build_lut(CVD_LO, CVD_MID, CVD_HI))
    } else {
        CLASSIC.get_or_init(|| build_lut(QUALITY_LO, QUALITY_MID, QUALITY_HI))
    }
}

#[inline]
pub(super) fn lut_rgb(lut: &[[f32; 3]; LUT_LEN], t: f32) -> [f32; 3] {
    let idx = (t.clamp(0.0, 1.0) * (LUT_LEN - 1) as f32 + 0.5) as usize;
    lut[idx.min(LUT_LEN - 1)]
}
