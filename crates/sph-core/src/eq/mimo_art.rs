//! MIMO Active Room Treatment (ART / CABS / WaveForming) feedforward FIR synthesizer.
//!
//! Implements regularized multi-input multi-output (MIMO) low-frequency sound-field control
//! following Brännmark, Bahne & Ahlén (2013, *IEEE TASLP*), Brännmark & Sternad (2015, *ISEAT*),
//! and Celestinos & Nielsen (2008, *JAES*, Controlled Acoustic Bass System / DBA).

use super::{
    evaluate_eq, psycho, ChannelEq, EqConfig, EqInput, EqResult, MimoFirMatrix, MimoTapEntry, SupportContribution,
};
use crate::fft::{irfft, rfft};
use crate::response::log_grid;
use rustfft::num_complex::Complex64;
use std::f64::consts::{PI, SQRT_2};

/// Synthesize a causal MIMO Active Room Treatment FIR matrix across all active channels and seats.
pub fn optimize_mimo_art(input: &EqInput, cfg: &EqConfig) -> EqResult {
    let art_channels: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: 0.0,
            gain_db: 0.0,
            invert: false,
            phase_deg: 0.0,
            filters: Vec::new(),
        })
        .collect();
    let baseline_channels: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: c.base_delay_ms,
            gain_db: c.base_gain_db,
            invert: c.base_invert,
            phase_deg: c.base_phase_deg,
            filters: Vec::new(),
        })
        .collect();

    let n_ch = input.channels.len();
    if n_ch == 0 {
        return evaluate_eq(input, cfg, art_channels, Vec::new(), None, vec!["No channels available.".into()]);
    }

    let min_base_delay_ms = input
        .channels
        .iter()
        .map(|c| if c.base_delay_ms.is_finite() { c.base_delay_ms } else { 0.0 })
        .fold(0.0_f64, f64::min);
    let extra_causal_s = (-min_base_delay_ms).clamp(0.0, 250.0) * 1e-3;
    let extra_causal_samples = (extra_causal_s * input.fs).round() as usize;
    let min_taps_for_delay = (extra_causal_samples.saturating_mul(2) + 1024).clamp(1024, 32_768);
    let tap_len = cfg.fir_taps.max(min_taps_for_delay).clamp(1024, 32_768).next_power_of_two();
    let causal_delay_samples = tap_len / 4;
    let total_causal_samples = (causal_delay_samples + extra_causal_samples).min(tap_len.saturating_sub(64));
    let causal_delay_s = causal_delay_samples as f64 / input.fs;
    let base_len = input.channels.iter().flat_map(|c| c.seat_irs.iter().map(Vec::len)).max().unwrap_or(4096);
    let n_fft = (base_len + tap_len).max(32_768).next_power_of_two();
    let bins = n_fft / 2 + 1;
    let df = input.fs / n_fft as f64;

    let (before_irs, before_peaks, _) = psycho::simulate_system_irs(input, &baseline_channels, &[], None);
    let grid_ref = log_grid(20.0, 18_000.0, 180);
    let before_db: Vec<Vec<f64>> = before_irs
        .iter()
        .map(|ir| psycho::ir_smoothed_db(ir, input.fs, &grid_ref, 6.0, input.calibration.as_ref()))
        .collect();
    let pooled_before = psycho::weighted_power_avg(&before_db, &input.seat_weights);
    let has_mains = input.channels.iter().any(|c| !c.is_sub);
    let (align_lo, align_hi) = if has_mains { (200.0, 2_000.0) } else { (40.0, 100.0) };
    let target_off = cfg.target.alignment_db_in(&grid_ref, &pooled_before, align_lo, align_hi);

    let f_art_lo = input.channels.iter().map(|c| c.f_low_hz).fold(f64::INFINITY, f64::min).clamp(18.0, 50.0);
    let f_art_hi = cfg.art_ceiling_hz.clamp(80.0, 250.0);

    let active_supports = input.channels.iter().filter(|c| !cfg.art_excluded_channels.contains(&c.channel)).count();
    let w_freq = build_mimo_frequency_filters(
        input,
        cfg,
        &before_peaks,
        target_off,
        causal_delay_s,
        f_art_hi,
        active_supports,
        n_fft,
        bins,
        df,
    );
    let entries =
        synthesize_causal_entries(input, &w_freq, n_fft, df, tap_len, causal_delay_samples, (f_art_lo, f_art_hi));

    let mimo_fir = MimoFirMatrix {
        fs: input.fs,
        tap_len,
        causal_delay_samples: total_causal_samples,
        active_band_hz: (f_art_lo, f_art_hi),
        embeds_channel_dsp: true,
        entries,
    };

    let mut notes = vec![format!(
        "MIMO Active Room Treatment: {active_supports} cooperating speaker(s), {tap_len}-tap causal FIR ({:.1} ms latency) over {:.0}–{:.0} Hz.",
        (total_causal_samples as f64 / input.fs) * 1000.0,
        f_art_lo,
        f_art_hi
    )];
    if active_supports == 0 {
        notes.push("All speakers were excluded from ART — passing nominal crossover signal through.".into());
    } else {
        notes.push(
            "Active support waves cancel room-mode reflections in the time domain while preserving mid/high direct sound untouched."
                .into(),
        );
    }

    evaluate_eq(input, cfg, art_channels, Vec::new(), Some(mimo_fir), notes)
}

#[allow(clippy::too_many_arguments)]
fn build_mimo_frequency_filters(
    input: &EqInput,
    cfg: &EqConfig,
    before_peaks: &[f64],
    target_off: f64,
    causal_delay_s: f64,
    f_art_hi: f64,
    active_supports: usize,
    n_fft: usize,
    bins: usize,
    df: f64,
) -> Vec<Vec<Complex64>> {
    let n_ch = input.channels.len();
    let n_seats = input.seat_labels.len().max(1);
    let mut h_support: Vec<Vec<Vec<Complex64>>> = vec![vec![Vec::new(); n_ch]; n_seats];
    for (ci, ch) in input.channels.iter().enumerate() {
        for (s, seat_row) in h_support.iter_mut().enumerate().take(n_seats) {
            seat_row[ci] =
                ch.seat_irs.get(s).map_or_else(|| vec![Complex64::new(0.0, 0.0); bins], |ir| rfft(ir, n_fft));
        }
    }

    let f_blend_lo = f_art_hi * 0.85;
    let f_blend_hi = f_art_hi * 1.20;
    let strength = cfg.art_decay_strength.clamp(0.25, 3.0);
    let base_lambda = 5.5e-3 * strength.powf(-1.6);
    let max_support_lin = crate::db_to_lin(cfg.art_headroom_db.clamp(-6.0, 12.0));
    let mains_hp_fc = input.channels.iter().find_map(|c| match c.xover {
        crate::sum::Xover::HighPass(fc) => Some(fc),
        _ => None,
    });
    let mut w_freq: Vec<Vec<Complex64>> = vec![vec![Complex64::new(0.0, 0.0); bins]; n_ch];

    let min_base_delay_ms = input
        .channels
        .iter()
        .map(|c| if c.base_delay_ms.is_finite() { c.base_delay_ms } else { 0.0 })
        .fold(0.0_f64, f64::min);
    let extra_causal_s = (-min_base_delay_ms).clamp(0.0, 250.0) * 1e-3;
    let base_tunes: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: c.base_delay_ms + extra_causal_s * 1e3,
            gain_db: c.base_gain_db,
            invert: c.base_invert,
            phase_deg: c.base_phase_deg,
            filters: Vec::new(),
        })
        .collect();
    for k in 0..bins {
        let f = k as f64 * df;
        let delay_phase = Complex64::from_polar(1.0, -2.0 * PI * f * causal_delay_s);
        // Causal 2nd-order Butterworth subsonic HPF so DC and infrasonic energy roll off cleanly.
        let hpf_c = if cfg.subsonic_hpf_hz >= 12.0 {
            if f <= 0.0 {
                Complex64::new(0.0, 0.0)
            } else {
                let s = Complex64::new(0.0, f / cfg.subsonic_hpf_hz.clamp(12.0, 40.0));
                (s * s) / (s * s + s * SQRT_2 + 1.0)
            }
        } else {
            Complex64::new(1.0, 0.0)
        };
        let nominal: Vec<Complex64> = input
            .channels
            .iter()
            .zip(&base_tunes)
            .map(|(c, bt)| c.xover.response(f) * bt.response(f, input.fs) * hpf_c * delay_phase)
            .collect();
        if active_supports == 0 || f > f_blend_hi {
            for ci in 0..n_ch {
                w_freq[ci][k] = nominal[ci];
            }
            continue;
        }
        if f < 6.0 {
            // Smooth infrasonic taper to zero at DC (never jump back up to unattenuated nominal = 1).
            let dc_taper = if cfg.subsonic_hpf_hz >= 12.0 { (f / 6.0).powi(2) } else { 1.0 };
            for ci in 0..n_ch {
                w_freq[ci][k] = nominal[ci] * dc_taper;
            }
            continue;
        }
        let blend = if f <= f_blend_lo {
            1.0
        } else {
            let u = (f - f_blend_lo) / (f_blend_hi - f_blend_lo).max(1.0);
            0.5 * (1.0 + (PI * u).cos())
        };

        // Match target phase to LR4 crossover all-pass + causal HPF so the blend zone is phase-coherent.
        let xover_ap = mains_hp_fc.map_or(Complex64::new(1.0, 0.0), |fc| {
            crate::sum::Xover::LowPass(fc).response(f) + crate::sum::Xover::HighPass(fc).response(f)
        });
        let cal_lin = input.calibration.as_ref().map_or(1.0, |c| crate::db_to_lin(c.gain_db(f)));
        let target_amp = crate::db_to_lin(cfg.target.db_at(f) + target_off) * cal_lin;
        let d_vec: Vec<Complex64> = (0..n_seats)
            .map(|s| {
                let arr_s = before_peaks.get(s).copied().unwrap_or(0.0) / input.fs;
                Complex64::from_polar(target_amp, -2.0 * PI * f * (arr_s + causal_delay_s)) * xover_ap * hpf_c
            })
            .collect();

        let mut h_scale = 0.0_f64;
        for (s, seat_row) in h_support.iter().enumerate().take(n_seats) {
            let raw_w = input.seat_weights.get(s).copied().unwrap_or(1.0 / n_seats as f64);
            let w_s = if raw_w.is_finite() { raw_w.max(0.0) } else { 0.0 };
            for ch_spec in seat_row.iter().take(n_ch) {
                h_scale += w_s * ch_spec[k].norm_sqr();
            }
        }
        let h_scale = (h_scale / n_ch.max(1) as f64).max(1e-18);

        let mut lambdas: Vec<f64> = input
            .channels
            .iter()
            .map(|ch| {
                let excluded = cfg.art_excluded_channels.contains(&ch.channel);
                let lf_guard = if f < ch.f_low_hz {
                    let oct = (ch.f_low_hz / f.max(5.0)).log2();
                    (1.0 + 40.0 * oct * oct).min(1e4)
                } else {
                    1.0
                };
                let role_w = if excluded {
                    1e5
                } else if ch.is_sub {
                    0.75 * lf_guard
                } else {
                    1.35 * lf_guard
                };
                base_lambda * h_scale * role_w
            })
            .collect();

        let mut w_art = solve_mimo_bin(&h_support, k, &d_vec, &input.seat_weights, &lambdas);
        for _iter in 0..5 {
            let mut clamped = false;
            for ci in 0..n_ch {
                let mag = w_art[ci].norm();
                if mag > max_support_lin {
                    let ratio = (mag / max_support_lin).min(1e12);
                    lambdas[ci] = (lambdas[ci] * ratio * ratio * 1.6).min(1e30);
                    clamped = true;
                }
            }
            if !clamped {
                break;
            }
            w_art = solve_mimo_bin(&h_support, k, &d_vec, &input.seat_weights, &lambdas);
        }
        // Final phase-preserving hard excursion ceiling so `art_headroom_db` is never exceeded.
        for ci in 0..n_ch {
            if !w_art[ci].re.is_finite() || !w_art[ci].im.is_finite() {
                w_art[ci] = Complex64::new(0.0, 0.0);
            }
            let mag = w_art[ci].norm();
            if mag > max_support_lin && mag > 1e-18 {
                w_art[ci] *= max_support_lin / mag;
            }
            w_freq[ci][k] = w_art[ci] * blend + nominal[ci] * (1.0 - blend);
        }
    }
    w_freq
}

fn synthesize_causal_entries(
    input: &EqInput,
    w_freq: &[Vec<Complex64>],
    n_fft: usize,
    df: f64,
    tap_len: usize,
    causal_delay_samples: usize,
    art_band: (f64, f64),
) -> Vec<MimoTapEntry> {
    let n_ch = input.channels.len();
    let mut entries = Vec::with_capacity(n_ch);
    let mut total_energy = 0.0_f64;
    let mut ch_energies = vec![0.0_f64; n_ch];

    for (ci, ch) in input.channels.iter().enumerate() {
        let mut raw_taps = irfft(w_freq[ci].clone(), n_fft);
        raw_taps.truncate(tap_len);
        crate::window::fade_in(&mut raw_taps, (causal_delay_samples / 3).max(16));
        crate::window::fade_out(&mut raw_taps, (tap_len / 5).max(32));

        // Measure energy & peak gain from the actual windowed FIR spectrum.
        let win_spec = rfft(&raw_taps, n_fft);
        let mut e_band = 0.0;
        let mut pk_lin = 0.0_f64;
        for (k, &val) in win_spec.iter().enumerate() {
            let f = k as f64 * df;
            if f >= art_band.0 && f <= art_band.1 {
                let n2 = val.norm_sqr();
                e_band += n2;
                pk_lin = pk_lin.max(n2.sqrt());
            }
        }
        ch_energies[ci] = e_band;
        total_energy += e_band;

        entries.push(MimoTapEntry {
            from_channel: ch.channel,
            to_channel: ch.channel,
            from_label: "Bass Bus".to_string(),
            to_label: ch.label.clone(),
            taps: raw_taps,
            energy_share: 0.0,
            peak_gain_db: crate::lin_to_db(pk_lin.max(1e-6)),
        });
    }
    for (ci, e) in entries.iter_mut().enumerate() {
        e.energy_share = if total_energy > 1e-18 { ch_energies[ci] / total_energy } else { 0.0 };
    }
    entries
}

/// Summarize per-channel support participation in a MIMO FIR matrix for Pro UI telemetry.
pub fn summarize_support_contributions(
    input: &EqInput,
    cfg: &EqConfig,
    mat: &MimoFirMatrix,
) -> Vec<SupportContribution> {
    input
        .channels
        .iter()
        .map(|c| {
            let active = !cfg.art_excluded_channels.contains(&c.channel);
            let entry = mat.entries.iter().find(|e| e.to_channel == c.channel);
            SupportContribution {
                channel: c.channel,
                label: c.label.clone(),
                is_sub: c.is_sub,
                active,
                band_lo_hz: c.f_low_hz,
                band_hi_hz: mat.active_band_hz.1,
                peak_gain_db: entry.map_or(-60.0, |e| e.peak_gain_db),
                energy_pct: entry.map_or(0.0, |e| e.energy_share * 100.0),
            }
        })
        .collect()
}

fn solve_mimo_bin(
    h_support: &[Vec<Vec<Complex64>>],
    k: usize,
    d: &[Complex64],
    seat_weights: &[f64],
    lambdas: &[f64],
) -> Vec<Complex64> {
    let n_seats = h_support.len();
    let n_ch = lambdas.len();
    let mut a = vec![vec![Complex64::new(0.0, 0.0); n_ch]; n_ch];
    let mut b = vec![Complex64::new(0.0, 0.0); n_ch];

    for s in 0..n_seats {
        let w = seat_weights.get(s).copied().unwrap_or(1.0 / n_seats.max(1) as f64).max(0.0);
        for i in 0..n_ch {
            let hi_conj = h_support[s][i][k].conj() * w;
            b[i] += hi_conj * d[s];
            for j in 0..n_ch {
                a[i][j] += hi_conj * h_support[s][j][k];
            }
        }
    }
    for i in 0..n_ch {
        a[i][i] += Complex64::new(lambdas[i].max(1e-18), 0.0);
    }
    solve_complex_linear(a, b)
}

fn solve_complex_linear(mut a: Vec<Vec<Complex64>>, mut b: Vec<Complex64>) -> Vec<Complex64> {
    let n = b.len();
    for col in 0..n {
        let mut piv = col;
        let mut best = a[col][col].norm();
        for (row, a_row) in a.iter().enumerate().take(n).skip(col + 1) {
            let v = a_row[col].norm();
            if v > best {
                best = v;
                piv = row;
            }
        }
        if best < 1e-24 {
            continue;
        }
        if piv != col {
            a.swap(col, piv);
            b.swap(col, piv);
        }
        let b_col = b[col];
        let (top, bot) = a.split_at_mut(col + 1);
        let pivot_row = &top[col];
        let diag = pivot_row[col];
        for (a_row, b_row) in bot.iter_mut().zip(&mut b[(col + 1)..]) {
            let factor = a_row[col] / diag;
            a_row[col] = Complex64::new(0.0, 0.0);
            for (cell, &piv_val) in a_row.iter_mut().zip(pivot_row).skip(col + 1) {
                *cell -= factor * piv_val;
            }
            *b_row -= factor * b_col;
        }
    }
    let mut x = vec![Complex64::new(0.0, 0.0); n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i][j] * x[j];
        }
        let diag = a[i][i];
        x[i] = if diag.norm() > 1e-24 { sum / diag } else { Complex64::new(0.0, 0.0) };
    }
    x
}
