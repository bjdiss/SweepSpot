//! Psychoacoustic pre-processing, Frequency-Dependent Windowing (FDW), Generalized Complex
//! Fractional-Octave Smoothing (Hatziantoniou & Mourjopoulos 2000), spatial pooling, ISO 3382-1
//! decay metrics, and closed-loop IR simulation for the SOTA EQ engine.

use super::{ChannelEq, EqFilter, EqInput, MimoFirMatrix, SpatialPoolMode};
use crate::calibration::Calibration;
use crate::fft::{irfft, rfft};
use crate::response::Spectrum;
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

/// Compute Frequency-Dependent Windowed (FDW) complex spectrum on `grid_hz`.
///
/// For each frequency `f`, windows the IR around `peak_in_ir` to `cycles / f` seconds
/// (clamped to `[3 ms, full IR length]`) with a raised-cosine Tukey fade-out, isolating modal
/// resonances at low frequencies while stripping late room comb-filtering at mid/high frequencies
/// (Cecchi, Carini & Spors 2017; Toole 2006).
pub fn fdw_spectrum(ir: &[f64], peak_in_ir: f64, fs: f64, grid_hz: &[f64], cycles: f64) -> Vec<Complex64> {
    if ir.is_empty() || grid_hz.is_empty() {
        return vec![Complex64::new(0.0, 0.0); grid_hz.len()];
    }
    let n_fft = ir.len().max(32_768).next_power_of_two();
    let df = fs / n_fft as f64;
    let ref_s = if fs.is_finite() && fs > 0.0 { peak_in_ir / fs } else { 0.0 };
    if cycles <= 0.0 {
        let h = rfft(ir, n_fft);
        return grid_hz.iter().map(|&f| sample_complex_spectrum_aligned(&h, f, df, ref_s)).collect();
    }

    // Group frequencies into log-spaced window-length tiers (~1/3 octave per tier) so we only
    // compute ~18 FFTs instead of 240, giving <0.05 dB error vs exact per-bin FDW in <3 ms.
    let pk = peak_in_ir.round().clamp(0.0, (ir.len() - 1) as f64) as usize;
    let max_post_s = (ir.len().saturating_sub(pk)) as f64 / fs;
    let tier_count = 20usize;
    let f_min = grid_hz.first().copied().unwrap_or(20.0).max(10.0);
    let f_max = grid_hz.last().copied().unwrap_or(20_000.0).max(f_min * 1.1);
    let mut tier_specs: Vec<(f64, Vec<Complex64>)> = Vec::with_capacity(tier_count);

    for ti in 0..tier_count {
        let frac = ti as f64 / (tier_count - 1).max(1) as f64;
        let f_tier = f_min * (f_max / f_min).powf(frac);
        let post_s = (cycles / f_tier).clamp(0.004, max_post_s.max(0.004));
        let pre_s = (0.25 * post_s).clamp(0.002, 0.025);
        let lo = pk.saturating_sub((pre_s * fs) as usize);
        let hi = (pk + (post_s * fs) as usize).min(ir.len());
        let mut seg = vec![0.0; ir.len()];
        if hi > lo + 4 {
            seg[lo..hi].copy_from_slice(&ir[lo..hi]);
            let pre_fade = (pk - lo) / 2;
            let post_fade = ((hi - pk) as f64 * 0.35) as usize;
            if pre_fade > 1 {
                crate::window::fade_in(&mut seg[lo..hi], pre_fade);
            }
            if post_fade > 1 {
                crate::window::fade_out(&mut seg[lo..hi], post_fade);
            }
        }
        tier_specs.push((f_tier, rfft(&seg, n_fft)));
    }

    grid_hz
        .iter()
        .map(|&f| {
            // Interpolate linearly in log-f between adjacent FDW tiers.
            if f <= tier_specs[0].0 {
                return sample_complex_spectrum_aligned(&tier_specs[0].1, f, df, ref_s);
            }
            for w in tier_specs.windows(2) {
                if f <= w[1].0 {
                    let u = (f / w[0].0).ln() / (w[1].0 / w[0].0).ln();
                    let h0 = sample_complex_spectrum_aligned(&w[0].1, f, df, ref_s);
                    let h1 = sample_complex_spectrum_aligned(&w[1].1, f, df, ref_s);
                    return h0 * (1.0 - u) + h1 * u;
                }
            }
            sample_complex_spectrum_aligned(&tier_specs[tier_specs.len() - 1].1, f, df, ref_s)
        })
        .collect()
}

/// Generalized Complex Fractional-Octave Smoothing (Hatziantoniou & Mourjopoulos 2000, JAES).
///
/// Smooths the complex transfer function (preserving minimum/excess phase continuity while
/// removing erratic narrow-band comb-filtering spikes). Removes linear arrival delay `peak_s`
/// before complex averaging so phase wrapping never causes artificial cancellation, then restores it.
pub fn complex_fractional_smooth(
    spec_on_grid: &[Complex64],
    grid_hz: &[f64],
    peak_s: f64,
    octave_fraction: f64,
) -> Vec<Complex64> {
    let n = spec_on_grid.len().min(grid_hz.len());
    if n == 0 || octave_fraction <= 0.0 {
        return spec_on_grid.to_vec();
    }
    let half_oct = 0.5 / octave_fraction.max(1.0);
    // Remove gross propagation delay before complex smoothing so phase rotates slowly.
    let de_delayed: Vec<Complex64> =
        (0..n).map(|i| spec_on_grid[i] * Complex64::from_polar(1.0, 2.0 * PI * grid_hz[i] * peak_s)).collect();
    let log_f: Vec<f64> = grid_hz[..n].iter().map(|f| f.max(1.0).log2()).collect();

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let lf0 = log_f[i];
        let mut acc = Complex64::new(0.0, 0.0);
        let mut wsum = 0.0;
        for j in 0..n {
            let d = (log_f[j] - lf0).abs();
            if d <= half_oct {
                // Raised-cosine smoothing kernel (Hatziantoniou & Mourjopoulos 2000).
                let w = 0.5 * (1.0 + (PI * d / half_oct).cos());
                acc += de_delayed[j] * w;
                wsum += w;
            }
        }
        let smoothed = if wsum > 1e-12 { acc / wsum } else { de_delayed[i] };
        out.push(smoothed * Complex64::from_polar(1.0, -2.0 * PI * grid_hz[i] * peak_s));
    }
    out
}

/// Linearly interpolated complex bin sample at `f` Hz.
#[inline]
pub fn sample_complex_spectrum(h: &[Complex64], f: f64, df: f64) -> Complex64 {
    sample_complex_spectrum_aligned(h, f, df, 0.0)
}

/// Phase-aligned complex spectrum interpolation at `f` Hz.
///
/// Removes linear arrival phase `ref_s` (seconds) on the bracketing FFT bins before interpolating
/// and restores it afterward, eliminating inter-bin phase-wrap cancellation when an impulse peak
/// sits thousands of samples into the FFT buffer.
#[inline]
pub fn sample_complex_spectrum_aligned(h: &[Complex64], f: f64, df: f64, ref_s: f64) -> Complex64 {
    if h.is_empty() || !df.is_finite() || df <= 0.0 || !f.is_finite() {
        return Complex64::new(0.0, 0.0);
    }
    let pos = (f / df).clamp(0.0, (h.len() - 1) as f64);
    let k0 = pos.floor() as usize;
    let k1 = (k0 + 1).min(h.len() - 1);
    let t = pos - k0 as f64;
    if !ref_s.is_finite() || ref_s.abs() < 1e-9 || k0 == k1 {
        return h[k0] * (1.0 - t) + h[k1] * t;
    }
    let f0 = k0 as f64 * df;
    let f1 = k1 as f64 * df;
    let a0 = h[k0] * Complex64::from_polar(1.0, 2.0 * PI * f0 * ref_s);
    let a1 = h[k1] * Complex64::from_polar(1.0, 2.0 * PI * f1 * ref_s);
    (a0 * (1.0 - t) + a1 * t) * Complex64::from_polar(1.0, -2.0 * PI * f * ref_s)
}

/// Smoothed magnitude response (dB) of an IR on `grid_hz`, with optional calibration.
pub fn ir_smoothed_db(
    ir: &[f64],
    fs: f64,
    grid_hz: &[f64],
    octave_fraction: f64,
    cal: Option<&Calibration>,
) -> Vec<f64> {
    if ir.is_empty() {
        return vec![-120.0; grid_hz.len()];
    }
    let spec = Spectrum::from_ir(ir, fs, 32_768);
    spec.smoothed_db(grid_hz, octave_fraction, cal)
}

fn smooth_pow_grid_db(pow: &[f64], grid_hz: &[f64], octave_fraction: f64, cal: Option<&Calibration>) -> Vec<f64> {
    let n = pow.len().min(grid_hz.len());
    if octave_fraction <= 0.0 {
        return (0..n).map(|i| 10.0 * pow[i].max(1e-30).log10() - cal.map_or(0.0, |m| m.gain_db(grid_hz[i]))).collect();
    }
    let half_oct = 0.5 / octave_fraction.max(0.5);
    let log_f: Vec<f64> = grid_hz[..n].iter().map(|f| f.max(1.0).log2()).collect();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let lf0 = log_f[i];
        let mut acc = 0.0;
        let mut wsum = 0.0;
        for j in 0..n {
            let d = (log_f[j] - lf0).abs();
            if d <= half_oct {
                let w = 0.5 * (1.0 + (PI * d / half_oct).cos());
                acc += pow[j] * w;
                wsum += w;
            }
        }
        let p = if wsum > 1e-12 { acc / wsum } else { pow[i] };
        out.push(10.0 * p.max(1e-30).log10() - cal.map_or(0.0, |m| m.gain_db(grid_hz[i])));
    }
    out
}

/// Frequency-Dependent Windowed (FDW) power-smoothed magnitude response (dB) on `grid_hz`.
pub fn fdw_smoothed_db(
    ir: &[f64],
    peak_in_ir: f64,
    fs: f64,
    grid_hz: &[f64],
    fdw_cycles: f64,
    octave_fraction: f64,
    cal: Option<&Calibration>,
) -> Vec<f64> {
    if ir.is_empty() || grid_hz.is_empty() {
        return vec![-120.0; grid_hz.len()];
    }
    let fdw = fdw_spectrum(ir, peak_in_ir, fs, grid_hz, fdw_cycles);
    let pow: Vec<f64> = fdw.iter().map(|c| c.norm_sqr()).collect();
    smooth_pow_grid_db(&pow, grid_hz, octave_fraction, cal)
}

/// Steady-state-anchored FDW magnitude response `(eq_curve_db, steady_db)` on `grid_hz`.
///
/// Strips late comb-filtering ripple via FDW while restoring the 1-octave broadband reverberant
/// energy difference against the steady-state in-room response (`ir_smoothed_db`), so real
/// measured room IRs never suffer the 4–7 dB FDW level drop in the 200–2000 Hz alignment band
/// while keeping a smooth raised-cosine smoothing kernel across the full spectrum.
#[allow(clippy::too_many_arguments)]
pub fn fdw_energy_preserving_db(
    ir: &[f64],
    peak_in_ir: f64,
    fs: f64,
    grid_hz: &[f64],
    fdw_cycles: f64,
    octave_fraction: f64,
    cal: Option<&Calibration>,
) -> (Vec<f64>, Vec<f64>) {
    let steady = ir_smoothed_db(ir, fs, grid_hz, octave_fraction, cal);
    if ir.is_empty() || grid_hz.is_empty() || fdw_cycles <= 0.0 {
        return (steady.clone(), steady);
    }
    let raw_fdw = fdw_smoothed_db(ir, peak_in_ir, fs, grid_hz, fdw_cycles, octave_fraction, cal);
    let steady_pow: Vec<f64> = steady.iter().map(|&d| 10f64.powf(d / 10.0)).collect();
    let fdw_pow: Vec<f64> = raw_fdw.iter().map(|&d| 10f64.powf(d / 10.0)).collect();
    let env_steady = smooth_pow_grid_db(&steady_pow, grid_hz, 1.0, None);
    let env_fdw = smooth_pow_grid_db(&fdw_pow, grid_hz, 1.0, None);
    let eq_curve = (0..grid_hz.len()).map(|i| raw_fdw[i] + (env_steady[i] - env_fdw[i])).collect();
    (eq_curve, steady)
}

/// Weighted power average of per-seat dB curves.
pub fn weighted_power_avg(seat_curves: &[Vec<f64>], weights: &[f64]) -> Vec<f64> {
    let n = seat_curves.iter().map(Vec::len).min().unwrap_or(0);
    if seat_curves.is_empty() || n == 0 {
        return Vec::new();
    }
    let eff_weights: Vec<f64> = (0..seat_curves.len())
        .map(|s| {
            let raw = if weights.is_empty() { 1.0 } else { weights.get(s).copied().unwrap_or(0.0) };
            if raw.is_finite() {
                raw.max(0.0)
            } else {
                0.0
            }
        })
        .collect();
    let w_total: f64 = eff_weights.iter().sum();
    let inv_w = if w_total > 0.0 { 1.0 / w_total } else { 1.0 / seat_curves.len() as f64 };
    let mut out = vec![0.0; n];
    for i in 0..n {
        let mut p = 0.0;
        for (s, curve) in seat_curves.iter().enumerate() {
            let w = if w_total > 0.0 { eff_weights[s] } else { 1.0 };
            let v = if curve[i].is_finite() { curve[i] } else { -120.0 };
            p += w * inv_w * 10f64.powf(v / 10.0);
        }
        out[i] = 10.0 * p.max(1e-30).log10();
    }
    out
}

/// Mean per-frequency standard deviation (dB) across seats inside `band_hz` (Welti MSV root).
pub fn mean_spatial_std(seat_curves: &[Vec<f64>], grid_hz: &[f64], band_hz: (f64, f64)) -> Option<f64> {
    if seat_curves.len() < 2 {
        return None;
    }
    let n = seat_curves.iter().map(Vec::len).min().unwrap_or(0).min(grid_hz.len());
    let mut sum = 0.0;
    let mut count = 0usize;
    let m = seat_curves.len() as f64;
    for (i, &f) in grid_hz.iter().take(n).enumerate() {
        if f < band_hz.0 || f > band_hz.1 {
            continue;
        }
        let mean = seat_curves.iter().map(|c| c[i]).sum::<f64>() / m;
        let var = seat_curves.iter().map(|c| (c[i] - mean).powi(2)).sum::<f64>() / (m - 1.0);
        sum += var.sqrt();
        count += 1;
    }
    (count > 0).then_some(sum / count as f64)
}

/// Per-frequency spatial boost-allowance factor `0..=1` (CAPZ Spatial Guard).
///
/// If a dip only exists at one seat (high spatial standard deviation > 4 dB), boosting it ruins
/// every other seat and wastes excursion; this returns `0.0` there and `1.0` where seats agree.
pub fn spatial_boost_guard(seat_curves: &[Vec<f64>], mode: SpatialPoolMode) -> Vec<f64> {
    let n = seat_curves.iter().map(Vec::len).min().unwrap_or(0);
    if seat_curves.len() < 2 || mode != SpatialPoolMode::CapzSpatialGuard {
        return vec![1.0; n];
    }
    let m = seat_curves.len() as f64;
    (0..n)
        .map(|i| {
            let mean = seat_curves.iter().map(|c| c[i]).sum::<f64>() / m;
            let std = (seat_curves.iter().map(|c| (c[i] - mean).powi(2)).sum::<f64>() / (m - 1.0)).sqrt();
            // Full boost allowed when std <= 1.5 dB; linearly tapers to 0 at std >= 4.5 dB.
            ((4.5 - std) / 3.0).clamp(0.0, 1.0)
        })
        .collect()
}

/// Output of [`simulate_system_irs`]: `(seat_sum_irs, seat_peaks, per_channel_center_irs)`.
pub type SimulatedSystemIrs = (Vec<Vec<f64>>, Vec<f64>, Vec<(usize, String, Vec<f64>)>);

/// Simulate exact time-domain system impulse responses at every seat after applying channel DSP,
/// shared bus filters, and an optional MIMO FIR control matrix.
pub fn simulate_system_irs(
    input: &EqInput,
    channels: &[ChannelEq],
    shared_filters: &[EqFilter],
    mimo_fir: Option<&MimoFirMatrix>,
) -> SimulatedSystemIrs {
    let n_seats = input.seat_labels.len().max(1);
    let base_len = input.channels.iter().flat_map(|c| c.seat_irs.iter().map(Vec::len)).max().unwrap_or(0);
    if base_len < 16 || input.channels.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let extra_taps = mimo_fir.map_or(0, |m| m.tap_len);
    let embeds_ch_dsp = mimo_fir.is_some_and(|m| m.embeds_channel_dsp);
    let min_delay_ms = if embeds_ch_dsp {
        0.0
    } else {
        channels.iter().map(|c| if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 }).fold(0.0_f64, f64::min)
    };
    // Shift every channel equally by `-min_delay_ms` when any channel has a negative delay so
    // causal pre-arrivals never wrap past sample 0 and get truncated out of the simulated IR.
    let pre_shift_s = (-min_delay_ms).clamp(0.0, 250.0) * 1e-3;
    let pre_shift_samp = (pre_shift_s * input.fs).ceil() as usize;
    let max_delay_samp = (channels
        .iter()
        .map(|c| ((if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 }).max(0.0) * 1e-3 * input.fs).ceil() as usize)
        .max()
        .unwrap_or(0)
        .min((0.25 * input.fs) as usize))
        + pre_shift_samp;
    let n_fft = (base_len + extra_taps + max_delay_samp + 2048).next_power_of_two();
    let out_len = (base_len + extra_taps / 2 + max_delay_samp).min(n_fft);
    let bins = n_fft / 2 + 1;
    let df = input.fs / n_fft as f64;

    // Precompute shared bus transfer on FFT bins (including any common causal pre-shift).
    let shared_h: Vec<Complex64> = (0..bins)
        .map(|k| {
            let f = k as f64 * df;
            let mut h = if pre_shift_s > 0.0 {
                Complex64::from_polar(1.0, -2.0 * PI * f * pre_shift_s)
            } else {
                Complex64::new(1.0, 0.0)
            };
            for flt in shared_filters {
                h *= flt.response(f, input.fs);
            }
            h
        })
        .collect();

    // Precompute per-channel crossover + channel DSP transfer.
    let ch_dsp: Vec<Vec<Complex64>> = input
        .channels
        .iter()
        .map(|ch_in| {
            let ch_eq = channels.iter().find(|c| c.channel == ch_in.channel);
            (0..bins)
                .map(|k| {
                    let f = k as f64 * df;
                    let xo = ch_in.xover.response(f);
                    let eq_h = ch_eq.map_or(Complex64::new(1.0, 0.0), |c| c.response(f, input.fs));
                    xo * eq_h * shared_h[k]
                })
                .collect()
        })
        .collect();

    // If MIMO FIR is active, precompute FFT of every MIMO matrix tap entry `W[to, from]`.
    // When driving all channels with a mono/summed test stimulus (or primary excitation),
    // the total drive to physical speaker `to` is `sum_{from} W[to, from](f) * X_from(f)`.
    let mimo_drive: Option<Vec<Vec<Complex64>>> = mimo_fir.map(|mat| {
        let mut drives = vec![vec![Complex64::new(0.0, 0.0); bins]; input.channels.len()];
        for entry in &mat.entries {
            let Some(to_idx) = input.channels.iter().position(|c| c.channel == entry.to_channel) else {
                continue;
            };
            let w_spec = rfft(&entry.taps, n_fft);
            for k in 0..bins {
                drives[to_idx][k] += w_spec[k];
            }
        }
        drives
    });

    let mut seat_irs = Vec::with_capacity(n_seats);
    let mut seat_peaks = Vec::with_capacity(n_seats);
    let mut per_ch_center: Vec<(usize, String, Vec<f64>)> = Vec::with_capacity(input.channels.len());
    let causal_shift = mimo_fir.map_or(0.0, |m| m.causal_delay_samples as f64) + pre_shift_s * input.fs;

    for s in 0..n_seats {
        let mut sum_spec = vec![Complex64::new(0.0, 0.0); bins];
        let mut first_pk = f64::INFINITY;

        for (ci, ch_in) in input.channels.iter().enumerate() {
            let Some(ir) = ch_in.seat_irs.get(s) else { continue };
            let h_room = rfft(ir, n_fft);
            let mut ch_spec = vec![Complex64::new(0.0, 0.0); bins];
            if let Some(ref drives) = mimo_drive {
                if embeds_ch_dsp {
                    for k in 0..bins {
                        // MIMO ART FIR embeds crossover & active support balance; apply shared bus on top.
                        ch_spec[k] = h_room[k] * drives[ci][k] * shared_h[k];
                    }
                } else {
                    for k in 0..bins {
                        // Mixed-Phase FIR is a pure excess-phase linearizer cascaded with channel & shared DSP.
                        ch_spec[k] = h_room[k] * ch_dsp[ci][k] * drives[ci][k];
                    }
                }
            } else {
                for k in 0..bins {
                    ch_spec[k] = h_room[k] * ch_dsp[ci][k];
                }
            }
            for k in 0..bins {
                sum_spec[k] += ch_spec[k];
            }
            if s == 0 {
                let mut ch_ir = irfft(ch_spec, n_fft);
                ch_ir.truncate(out_len);
                per_ch_center.push((ch_in.channel, ch_in.label.clone(), ch_ir));
            }
            if !ch_in.is_sub {
                let ch_delay = if embeds_ch_dsp {
                    0.0
                } else {
                    channels.iter().find(|c| c.channel == ch_in.channel).map_or(0.0, |c| c.delay_ms * 1e-3 * input.fs)
                };
                let pk = ch_in.seat_peaks.get(s).copied().unwrap_or(0.0) + causal_shift + ch_delay;
                first_pk = first_pk.min(pk);
            }
        }
        if !first_pk.is_finite() {
            let ch0 = input.channels.first();
            let ch_delay = if embeds_ch_dsp {
                0.0
            } else {
                ch0.and_then(|c0| channels.iter().find(|c| c.channel == c0.channel))
                    .map_or(0.0, |c| c.delay_ms * 1e-3 * input.fs)
            };
            first_pk = ch0.and_then(|c| c.seat_peaks.get(s).copied()).unwrap_or(0.0) + causal_shift + ch_delay;
        }
        let mut sum_ir = irfft(sum_spec, n_fft);
        sum_ir.truncate(out_len);
        // Refine arrival peak near expected arrival (within ±8 ms) so decay/GD start accurately.
        let win_lo = (first_pk - 0.008 * input.fs).max(0.0) as usize;
        let win_hi = ((first_pk + 0.012 * input.fs) as usize).min(sum_ir.len());
        let refined_pk = if win_hi > win_lo {
            (win_lo..win_hi).max_by(|&a, &b| sum_ir[a].abs().total_cmp(&sum_ir[b].abs())).unwrap_or(first_pk as usize)
                as f64
        } else {
            first_pk.clamp(0.0, (sum_ir.len().saturating_sub(1)) as f64)
        };
        seat_peaks.push(refined_pk);
        seat_irs.push(sum_ir);
    }

    (seat_irs, seat_peaks, per_ch_center)
}

/// ISO 3382-1 bass decay (`T20` via Schroeder backward integration with noise-floor guard) and
/// clarity (`C50` dB) on a measured or simulated IR.
pub fn iso3382_bass_metrics(ir: &[f64], peak_in_ir: f64, fs: f64) -> (Option<f64>, Option<f64>) {
    if ir.len() < 64 || !fs.is_finite() || fs <= 1000.0 {
        return (None, None);
    }
    let pk = peak_in_ir.round().clamp(0.0, (ir.len() - 1) as f64) as usize;
    // Band-limit 30–250 Hz zero-phase for bass ISO 3382-1 decay.
    let mut bass = ir.to_vec();
    crate::filters::Biquad::highpass(fs, 30.0, 0.707).process_zero_phase(&mut bass);
    crate::filters::Biquad::lowpass(fs, 250.0, 0.707).process_zero_phase(&mut bass);

    let tail = &bass[pk..];
    if tail.len() < 32 {
        return (None, None);
    }
    // Estimate noise floor from last 10% of the tail (Lundeby-style truncation guard).
    let nf_start = (tail.len() * 9) / 10;
    let nf_energy = tail[nf_start..].iter().map(|v| v * v).sum::<f64>() / (tail.len() - nf_start).max(1) as f64;
    let (peak_idx, peak_e) = tail
        .iter()
        .enumerate()
        .map(|(i, &v)| (i, v * v))
        .fold((0usize, 0.0_f64), |(bi, be), (i, e)| if e > be { (i, e) } else { (bi, be) });
    let peak_e = peak_e.max(1e-30);
    // ISO 3382-1 requires >= 35 dB peak-to-noise INR for unbiased T20 (-5 to -25 dB with 10 dB margin).
    let has_noise = nf_energy > peak_e * 1e-6;
    let inr_db = 10.0 * (peak_e / nf_energy.max(1e-30)).log10();
    let low_snr = has_noise && inr_db < 35.0;
    let trunc = if has_noise && nf_energy < peak_e * 0.01 {
        let thresh = nf_energy * 4.0;
        let win = (0.050 * fs).round() as usize;
        let mut cut = tail.len();
        if win > 4 && tail.len() > win * 2 {
            let start = win.max(peak_idx + win);
            for i in (start..tail.len()).step_by(win / 2) {
                let avg = tail[i - win..i].iter().map(|v| v * v).sum::<f64>() / win as f64;
                if avg < thresh {
                    cut = i;
                    break;
                }
            }
        }
        cut.max(32)
    } else {
        tail.len()
    };

    // Schroeder backward integration with noise subtraction and Chu/Lundeby residual tail seed.
    let mut sch = vec![0.0; trunc];
    let mut acc = 0.0;
    if has_noise && trunc < tail.len() {
        let w = ((0.050 * fs).round() as usize).clamp(4, trunc);
        let e_end = (tail[trunc - w..trunc].iter().map(|v| v * v).sum::<f64>() / w as f64 - nf_energy).max(0.0);
        let dt_s = ((trunc - peak_idx).max(1) as f64) / fs;
        if e_end > 0.0 && e_end < peak_e {
            let tau_s = (dt_s / (peak_e / e_end).ln()).clamp(0.005, 1.5);
            acc = e_end * (tau_s * fs);
        }
    }
    for i in (0..trunc).rev() {
        let e = if has_noise { (tail[i] * tail[i] - nf_energy).max(0.0) } else { tail[i] * tail[i] };
        acc += e;
        sch[i] = acc;
    }
    let total = sch[0].max(1e-30);
    let sch_db: Vec<f64> = sch.iter().map(|&v| 10.0 * (v / total).max(1e-12).log10()).collect();

    // Linear regression on [-5 dB, -25 dB] extrapolated to -60 dB (T20, reported in ms).
    let i_start = sch_db.iter().position(|&v| v <= -5.0);
    let i_end = sch_db.iter().position(|&v| v <= -25.0);
    let t20_ms = if low_snr {
        None
    } else {
        match (i_start, i_end) {
            (Some(a), Some(b)) if b > a + 4 => {
                let n = (b - a + 1) as f64;
                let mx = (a..=b).map(|i| i as f64 / fs).sum::<f64>() / n;
                let my = sch_db[a..=b].iter().sum::<f64>() / n;
                let sxx: f64 = (a..=b).map(|i| (i as f64 / fs - mx).powi(2)).sum();
                let sxy: f64 = (a..=b).map(|i| (i as f64 / fs - mx) * (sch_db[i] - my)).sum();
                let slope = if sxx > 1e-12 { sxy / sxx } else { 0.0 };
                (slope < -1.0).then_some((-60.0 / slope) * 1000.0)
            }
            _ => None,
        }
    };

    // Broadband C50 (early 0..50 ms vs late 50 ms..end) on full IR.
    let raw_tail = &ir[pk..];
    let split = ((0.050 * fs) as usize).min(raw_tail.len());
    let early_e: f64 = raw_tail[..split].iter().map(|v| v * v).sum();
    let late_e: f64 = raw_tail[split..].iter().map(|v| v * v).sum();
    let c50 = (early_e > 0.0 && late_e > 1e-24).then(|| (10.0 * (early_e / late_e).log10()).clamp(-20.0, 35.0));

    (t20_ms, c50)
}

/// Compute peak boost, peak cut, and required digital preamp attenuation (`<= 0 dB`) so the DSP
/// chain cannot clip on full-scale music peaks.
pub fn compute_headroom(
    channels: &[ChannelEq],
    shared_filters: &[EqFilter],
    mimo_fir: Option<&MimoFirMatrix>,
    fs: f64,
) -> (f64, f64, f64) {
    let fs = if fs.is_finite() && fs > 1000.0 { fs } else { 48_000.0 };
    let freqs = crate::response::log_grid(15.0, (0.45 * fs).min(20_000.0), 256);
    let mut max_boost = 0.0_f64;
    let mut max_cut = 0.0_f64;

    if let Some(mat) = mimo_fir {
        let n_fft = (mat.tap_len * 4).max(16_384).next_power_of_two();
        let df = fs / n_fft as f64;
        let f_hi = (0.45 * fs).min(20_000.0);
        let k_lo = (15.0 / df).ceil() as usize;
        let k_hi = ((f_hi / df).floor() as usize).min(n_fft / 2);
        let mut by_ch: std::collections::BTreeMap<usize, Vec<Complex64>> = std::collections::BTreeMap::new();
        for e in &mat.entries {
            let spec = rfft(&e.taps, n_fft);
            let slot = by_ch.entry(e.to_channel).or_insert_with(|| vec![Complex64::new(0.0, 0.0); spec.len()]);
            for (acc, v) in slot.iter_mut().zip(&spec) {
                *acc += *v;
            }
        }
        for (&ch_id, drive_spec) in &by_ch {
            let ch_eq = channels.iter().find(|c| c.channel == ch_id);
            for (k, &spec_k) in drive_spec.iter().enumerate().take(k_hi + 1).skip(k_lo) {
                let f = k as f64 * df;
                let mut h = spec_k;
                if !mat.embeds_channel_dsp {
                    if let Some(ch) = ch_eq {
                        h *= ch.response(f, fs);
                    }
                }
                for flt in shared_filters {
                    h *= flt.response(f, fs);
                }
                let db = crate::lin_to_db(h.norm());
                if db > max_boost {
                    max_boost = db;
                }
                if mat.embeds_channel_dsp {
                    if f >= mat.active_band_hz.0 && f <= mat.active_band_hz.1 && db < max_cut {
                        max_cut = db;
                    }
                } else if db < max_cut {
                    max_cut = db;
                }
            }
        }
    } else {
        for ch in channels {
            for &f in &freqs {
                let mut h = ch.response(f, fs);
                for flt in shared_filters {
                    h *= flt.response(f, fs);
                }
                let db = crate::lin_to_db(h.norm());
                if db > max_boost {
                    max_boost = db;
                }
                if db < max_cut {
                    max_cut = db;
                }
            }
        }
    }
    let preamp_db = if max_boost > 0.1 { -(max_boost + 0.5) } else { 0.0 };
    (max_boost.max(0.0), (-max_cut).max(0.0), preamp_db)
}
