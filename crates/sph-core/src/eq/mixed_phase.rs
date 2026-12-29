//! Mixed-Phase Room Equalisation: Minimum-Phase IIR magnitude correction combined with a
//! regularized Excess-Phase linearizing FIR filter (real-cepstrum decomposition + FDW complex
//! smoothing + strict pre-ringing guard).
//!
//! References: Cecchi, Carini & Spors (2017, *Applied Sciences*); Hatziantoniou & Mourjopoulos
//! (2000, *JAES*); Kirkeby et al. (1998, *IEEE TSAP*).

use super::{evaluate_eq, peq, psycho, EqConfig, EqInput, EqResult, MimoFirMatrix, MimoTapEntry};
use crate::fft::{irfft, rfft};
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

/// Optimize Mixed-Phase correction:
/// 1. Run Toole-safe Minimum-Phase Auto PEQ for magnitude correction.
/// 2. Extract the post-IIR **excess phase** (total phase minus real-cepstrum minimum phase)
///    from the windowed direct-arrival system IR.
/// 3. Synthesize a unity-magnitude causal all-pass FIR (`embeds_channel_dsp = false`) that
///    cancels smooth excess-phase rotation (crossovers, driver phase lag) by integrating the
///    band-weighted excess-phase derivative without branch-cut discontinuities or pre-ringing.
pub fn optimize_mixed_phase(input: &EqInput, cfg: &EqConfig) -> EqResult {
    let base_res = peq::optimize_auto_peq(input, cfg);
    let (post_iir_irs, post_peaks, _) =
        psycho::simulate_system_irs(input, &base_res.channels, &base_res.shared_filters, None);
    let Some((ir, &pk)) = post_iir_irs.first().zip(post_peaks.first()) else {
        return base_res;
    };
    if ir.len() < 16 || !input.fs.is_finite() || input.fs <= 1000.0 {
        return base_res;
    }

    let tap_len = cfg.fir_taps.clamp(1024, 16_384).next_power_of_two();
    let causal_delay_samples = tap_len / 2;
    let causal_delay_s = causal_delay_samples as f64 / input.fs;

    let n_fft = ir.len().max(tap_len * 2).max(32_768).next_power_of_two();
    let bins = n_fft / 2 + 1;
    let df = input.fs / n_fft as f64;

    // Step 1: Window IR gently around direct arrival (focusing on direct + crossover excess phase,
    // not late stochastic reverberation which is non-invertible).
    let mut win_ir = vec![0.0; ir.len()];
    let pk_i = pk.round().clamp(0.0, (ir.len() - 1) as f64) as usize;
    let lo = pk_i.saturating_sub((0.015 * input.fs) as usize);
    let hi = (pk_i + (0.080 * input.fs) as usize).min(ir.len());
    win_ir[lo..hi].copy_from_slice(&ir[lo..hi]);
    let pre_fade = (pk_i - lo) / 2;
    if pre_fade > 1 {
        crate::window::fade_in(&mut win_ir[lo..hi], pre_fade);
    }
    crate::window::fade_out(&mut win_ir[lo..hi], (((hi - pk_i) as f64 * 0.45) as usize).max(16));

    // Step 2: Real-cepstrum minimum-phase decomposition of `win_ir`.
    let h_tot = rfft(&win_ir, n_fft);
    let power: Vec<f64> = h_tot.iter().map(|c| c.norm_sqr()).collect();
    let max_p = power.iter().copied().fold(0.0, f64::max).max(1e-30);
    let floor = max_p * 1e-8;
    let log_mag: Vec<Complex64> = power.iter().map(|&p| Complex64::new(0.5 * p.max(floor).ln(), 0.0)).collect();
    let cep = irfft(log_mag, n_fft);
    let mut min_cep = vec![0.0; n_fft];
    min_cep[0] = cep[0];
    for i in 1..n_fft / 2 {
        min_cep[i] = 2.0 * cep[i];
    }
    min_cep[n_fft / 2] = cep[n_fft / 2];
    let log_h_min = rfft(&min_cep, n_fft);

    // Step 3: Compute excess phase unit phasor `E(f) = (H_tot / H_min)` normalized & arrival-centered,
    // then apply fractional-octave complex smoothing so only smooth crossover/driver phase is inverted.
    let mut raw_excess = vec![Complex64::new(1.0, 0.0); bins];
    let peak_s = pk / input.fs;
    for k in 0..bins {
        let f = k as f64 * df;
        let h_min = log_h_min[k].exp();
        let aligned = h_tot[k] * Complex64::from_polar(1.0, 2.0 * PI * f * peak_s);
        let ratio = aligned / (h_min + Complex64::new(1e-18, 0.0));
        let n = ratio.norm();
        raw_excess[k] = if n > 1e-12 { ratio / n } else { Complex64::new(1.0, 0.0) };
    }

    // Smooth excess phase phasor over ~1/3-octave window (prevents inverting chaotic room reflections).
    let mut smooth_excess = vec![Complex64::new(1.0, 0.0); bins];
    for (k, slot) in smooth_excess.iter_mut().enumerate().take(bins).skip(1) {
        let half = ((k as f64) * 0.12).ceil().max(1.0) as usize;
        let k0 = k.saturating_sub(half).max(1);
        let k1 = (k + half).min(bins - 1);
        let mut acc = Complex64::new(0.0, 0.0);
        for &val in raw_excess.iter().take(k1 + 1).skip(k0) {
            acc += val;
        }
        let n = acc.norm();
        *slot = if n > 1e-9 { acc / n } else { Complex64::new(1.0, 0.0) };
    }

    // Step 4: Integrate the band-weighted inverse excess-phase derivative downward from `2 * f_hi`,
    // then smoothly unwind below `0.5 * f_lo` to the nearest multiple of π so DC is strictly real
    // and continuous (eliminating Hilbert-transform ripple across 20–80 Hz).
    let f_lo = 35.0_f64;
    let f_hi = 2_000.0_f64;
    let k_top = ((f_hi * 2.0 / df).ceil() as usize).min(bins - 1);
    let k_lo = ((0.5 * f_lo / df).round() as usize).clamp(2, k_top.max(2));
    let max_step_rad = 2.0 * PI * df * (causal_delay_s * 0.40);
    let mut corr_phase = vec![0.0_f64; bins];
    for k in (k_lo..k_top).rev() {
        let f_mid = (k as f64 + 0.5) * df;
        let blend = phase_band_weight(f_mid, f_lo, f_hi);
        // Step of inverse excess phase `E^{-1}[k] / E^{-1}[k+1] = conj(E[k]) * E[k+1]`.
        let step_rad = (smooth_excess[k].conj() * smooth_excess[k + 1]).arg();
        let clamped_step = (step_rad * blend).clamp(-max_step_rad, max_step_rad);
        corr_phase[k] = corr_phase[k + 1] + clamped_step;
    }
    let phi_dc = unwind_phase_to_dc(&mut corr_phase, k_lo);

    // Synthesize the shared unity-gain causal excess-phase linearizing FIR taps.
    let mut w_spec = vec![Complex64::new(0.0, 0.0); bins];
    for (k, slot) in w_spec.iter_mut().enumerate().take(bins) {
        let f = k as f64 * df;
        *slot = if k == 0 {
            Complex64::new(phi_dc.cos(), 0.0)
        } else if k == bins - 1 {
            Complex64::new(1.0, 0.0)
        } else {
            Complex64::from_polar(1.0, corr_phase[k] - 2.0 * PI * f * causal_delay_s)
        };
    }
    let mut taps = irfft(w_spec, n_fft);
    taps.truncate(tap_len);
    // Tight pre-ringing guard window before `causal_delay_samples`.
    crate::window::fade_in(&mut taps, (causal_delay_samples / 2).max(32));
    crate::window::fade_out(&mut taps, (tap_len / 4).max(32));

    let win_spec = rfft(&taps, n_fft);
    let pk_lin = win_spec
        .iter()
        .enumerate()
        .filter(|&(k, _)| {
            let f = k as f64 * df;
            f >= 20.0 && f <= 0.45 * input.fs
        })
        .map(|(_, c)| c.norm())
        .fold(0.0_f64, f64::max);
    let peak_gain_db = crate::lin_to_db(pk_lin.max(1e-6));

    let n_ch = input.channels.len().max(1) as f64;
    let entries: Vec<MimoTapEntry> = input
        .channels
        .iter()
        .map(|ch_in| MimoTapEntry {
            from_channel: ch_in.channel,
            to_channel: ch_in.channel,
            from_label: ch_in.label.clone(),
            to_label: ch_in.label.clone(),
            taps: taps.clone(),
            energy_share: 1.0 / n_ch,
            peak_gain_db,
        })
        .collect();

    let fir = MimoFirMatrix {
        fs: input.fs,
        tap_len,
        causal_delay_samples,
        active_band_hz: (f_lo, f_hi),
        embeds_channel_dsp: false,
        entries,
    };

    let mut notes = base_res.metrics.notes;
    notes.insert(
        0,
        format!(
            "Mixed-Phase Synthesis: {} minimum-phase IIR filters + {tap_len}-tap excess-phase linearizing FIR ({:.0}–{:.0} Hz, {:.1} ms latency).",
            base_res.shared_filters.len(),
            f_lo,
            f_hi,
            causal_delay_s * 1000.0
        ),
    );

    evaluate_eq(input, cfg, base_res.channels, base_res.shared_filters, Some(fir), notes)
}

/// Smoothly unwind `corr_phase[0..k_lo]` to the nearest integer multiple of π (`phi_dc`)
/// so the resulting real-valued FIR has a continuous real spectrum across DC.
fn unwind_phase_to_dc(corr_phase: &mut [f64], k_lo: usize) -> f64 {
    let k_lo = k_lo.min(corr_phase.len().saturating_sub(1));
    let phi_lo = corr_phase[k_lo];
    let phi_dc = (phi_lo / PI).round() * PI;
    if k_lo > 0 {
        for (k, p) in corr_phase.iter_mut().enumerate().take(k_lo) {
            let t = 0.5 * (1.0 - (PI * k as f64 / k_lo as f64).cos());
            *p = phi_dc + (phi_lo - phi_dc) * t;
        }
    }
    phi_dc
}

fn phase_band_weight(f: f64, lo: f64, hi: f64) -> f64 {
    if f <= lo * 0.5 || f >= hi * 2.0 {
        return 0.0;
    }
    if f < lo {
        let u = (f / (lo * 0.5)).log2().clamp(0.0, 1.0);
        0.5 * (1.0 - (PI * u).cos())
    } else if f > hi {
        let u = (f / hi).log2().clamp(0.0, 1.0);
        0.5 * (1.0 + (PI * u).cos())
    } else {
        1.0
    }
}
