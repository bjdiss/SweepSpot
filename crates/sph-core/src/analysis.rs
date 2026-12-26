//! Turn a recording of a [`MeasurementPlan`] into per-speaker impulse responses and delays.
//!
//! Steps:
//! 1. Convert the mic's nominal sample rate to the program rate (if they differ).
//! 2. Deconvolve the *whole* recording with the sweep: every sweep event becomes an impulse
//!    response at "event start + system latency + acoustic delay".
//! 3. Find the unknown system latency by sliding the known event schedule over a 1 ms
//!    envelope of that signal (robust to noise and to which speaker is loudest).
//! 4. Refine the two reference-sweep arrivals to sub-sample precision. Their spacing versus
//!    the scheduled spacing is the clock ratio ρ between the USB mic and the DAC.
//! 5. Resample the original recording once by (rate ratio × ρ), deconvolve again, refine all
//!    arrivals. Now recording time == program time + constant, so every speaker's delay
//!    relative to the reference speaker is `(arrival − scheduled start) − reference offset`.
//!
//! Every [`SpeakerCapture`] also records where its impulse response starts on that common,
//! drift-corrected time axis ([`SpeakerCapture::start_s`]). That is what makes coherent sums
//! possible: L + R as heard together, or mains + subwoofer through a crossover.
//!
//! Arrivals use the *first* strong envelope maximum ([`refine_first_arrival`]), not the
//! strongest one, so a reflection louder than the direct sound cannot shift a distance.

use crate::deconv::{band_weight, deconvolve, deconvolve_circular};
use crate::fft::{irfft, rfft};
use crate::lin_to_db;
use crate::plan::{EventKind, MeasurementPlan};
use crate::resample::resample;
use crate::response::{log_grid, window_ir, Spectrum};
use crate::timing::{abs_argmax, refine_first_arrival, refine_peak, PeakEstimate};
use crate::window::{fade_in, fade_out, tukey};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct AnalysisSettings {
    /// IR window: time kept before the direct sound. Generous, because a subwoofer's sound
    /// builds up slowly and its "arrival" is late relative to its onset.
    pub ir_pre_s: f64,
    /// IR window: time kept after the direct sound (sets low-frequency resolution).
    pub ir_post_s: f64,
    /// How much earlier than the reference a speaker's sound may arrive.
    pub search_before_s: f64,
    /// How much later than the reference a speaker's sound may arrive.
    pub search_after_s: f64,
    /// Reject runs whose mic/DAC clock mismatch exceeds this.
    pub max_drift_ppm: f64,
    /// Minimum IR peak-to-noise ratio (dB) to accept a speaker as detected.
    pub min_detect_snr_db: f64,
}

impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            ir_pre_s: 0.030,
            // 750 ms post-window puts the 30% fade-out at 525 ms, keeping the entire 400 ms
            // bass ringing window + 30 Hz Gaussian wavelet tail inside the un-faded flat region.
            ir_post_s: 0.750,
            search_before_s: 0.045,
            search_after_s: 0.060,
            max_drift_ppm: 1000.0,
            min_detect_snr_db: 15.0,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum AnalysisError {
    #[error("the recording is too short: the microphone stopped early or never started")]
    RecordingTooShort,
    #[error("the microphone recorded silence: check the microphone selection and that it isn't muted")]
    Silence,
    #[error("no sweep was detected from output channel {}: check the speaker selection, wiring and volume", .channel + 1)]
    SpeakerNotDetected { channel: usize },
    #[error("the microphone and playback clocks differ by {0:.0} ppm, which is implausible; measure again")]
    ClockMismatch(f64),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpeakerCapture {
    pub channel: usize,
    /// Windowed impulse response around the direct sound (program sample rate).
    #[serde(with = "crate::codec::samples")]
    pub ir: Vec<f64>,
    /// Fractional index of the direct-sound arrival inside `ir`.
    pub peak_in_ir: f64,
    /// Arrival time relative to the reference speaker, seconds (positive = later = farther).
    pub delay_s: f64,
    /// Time of `ir[0]` on the run's common time axis (0 = the reference speaker's arrival),
    /// seconds. Two captures of the same run add up coherently when aligned on this axis.
    pub start_s: f64,
    /// Peak (envelope) amplitude of the IR.
    pub peak_amplitude: f64,
    /// IR peak-to-noise ratio, dB.
    pub snr_db: f64,
}

/// An extra sweep of the reference speaker at a different level (chain check).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProbeCapture {
    pub gain_db: f64,
    pub capture: SpeakerCapture,
}

/// Total harmonic distortion (2nd–5th) of the reference speaker at one fundamental frequency.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThdPoint {
    pub freq_hz: f64,
    /// THD, percent.
    pub percent: f64,
    /// The harmonics were below the noise: `percent` is an upper bound.
    pub noise_limited: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Measurement {
    /// Sample rate of the IRs (= program rate).
    pub fs: f64,
    pub input_rate: f64,
    pub reference_channel: usize,
    /// One per measured speaker, in plan order (reference first).
    pub speakers: Vec<SpeakerCapture>,
    /// The reference speaker again, from the last sweep of the run. Comparing it with the
    /// first gives the measurement noise *within* one run (noise, movement, time variance).
    #[serde(default)]
    pub reference_last: Option<SpeakerCapture>,
    /// Chain-check probes (empty for normal measurements).
    #[serde(default)]
    pub probes: Vec<ProbeCapture>,
    /// Harmonic distortion of the reference speaker at the measurement level.
    #[serde(default)]
    pub thd: Vec<ThdPoint>,
    /// Mic clock relative to DAC clock, ppm.
    pub clock_drift_ppm: f64,
    /// Playback→capture latency including the acoustic path to the reference speaker.
    pub latency_s: f64,
    /// RMS dB difference between the two reference sweeps (in-band, 1/6 octave).
    pub repeatability_db: Option<f64>,
    pub input_peak_dbfs: f64,
    /// Actual swept frequency span `(f_start, f_end)` in Hz (`None` for legacy sessions saved
    /// before sweep limits were recorded, which always used 10 Hz–20 kHz).
    #[serde(default)]
    pub sweep_band_hz: Option<(f64, f64)>,
}

impl Measurement {
    pub fn capture(&self, channel: usize) -> Option<&SpeakerCapture> {
        self.speakers.iter().find(|c| c.channel == channel)
    }

    /// A copy with the reference speaker's capture replaced by its last sweep: the "same"
    /// measurement with independent noise on the reference, for estimating score noise.
    pub fn with_reference_last(&self) -> Option<Measurement> {
        let last = self.reference_last.clone()?;
        let mut m = self.clone();
        if let Some(c) = m.speakers.iter_mut().find(|c| c.channel == self.reference_channel) {
            *c = last;
        }
        m.reference_last = None;
        Some(m)
    }
}

/// Zero-phase band-limit `h` around `approx` to `band` using the same raised-cosine edge
/// weighting as [`deconvolve`], then refine either the strongest peak (`first == false`) or the
/// first arrival (`first == true`). Matching the bandwidth of a full-range IR to a timing chirp
/// removes any systematic arrival offset between tweeter-only and full-range impulses.
fn refine_band_matched(
    h: &[f64],
    approx: usize,
    half_width: usize,
    upsample: usize,
    fs: f64,
    band: (f64, f64),
    first: bool,
) -> PeakEstimate {
    let lo = approx.saturating_sub(half_width);
    let hi = (approx + half_width).min(h.len());
    if hi <= lo + 2 {
        return PeakEstimate { position: approx as f64, amplitude: h.get(approx).map_or(0.0, |v| v.abs()) };
    }
    let mut seg = h[lo..hi].to_vec();
    tukey(&mut seg, 0.1);
    let n = (seg.len() * 2).next_power_of_two().max(64);
    let mut spec = rfft(&seg, n);
    let nyquist = fs / 2.0;
    let df = fs / n as f64;
    for (k, bin) in spec.iter_mut().enumerate() {
        let w = band_weight(k as f64 * df, band.0, band.1, nyquist);
        *bin *= w;
    }
    let mut filtered = irfft(spec, n);
    filtered.truncate(seg.len());
    let local = approx - lo;
    let est = if first {
        refine_first_arrival(&filtered, local, local.max(filtered.len() - local), upsample, fs)
    } else {
        refine_peak(&filtered, local, local.max(filtered.len() - local), upsample)
    };
    PeakEstimate { position: lo as f64 + est.position, amplitude: est.amplitude }
}

/// Analyze a recording of `plan`. `recording` is mono at `input_rate`.
pub fn analyze(
    recording: &[f32],
    input_rate: f64,
    plan: &MeasurementPlan,
    s: &AnalysisSettings,
) -> Result<Measurement, AnalysisError> {
    let fs = plan.fs as f64;
    let n_ev = plan.events.len();
    let raw: Vec<f64> = recording.iter().map(|&v| v as f64).collect();
    let input_peak = raw.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if input_peak < 1e-7 {
        return Err(AnalysisError::Silence);
    }
    let nominal = input_rate / fs;
    let last = plan.events[n_ev - 1];
    if (raw.len() as f64 / nominal) < (last.start + plan.event_len(&last)) as f64 {
        return Err(AnalysisError::RecordingTooShort);
    }
    let band = (plan.sweep.f_start, plan.sweep.f_end);
    let chirp_band = plan.chirp.as_ref().map(|c| (c.f_start, c.f_end));

    // Pass 1: nominal rate only.
    let (h1_full, h1_len, hc1) = {
        let rec1 = resample(&raw, nominal);
        let hs = deconvolve_circular(&rec1, &plan.sweep.samples, fs, band);
        let hc = plan.chirp.as_ref().map(|c| deconvolve(&rec1, &c.samples, fs, (c.f_start, c.f_end)));
        (hs, rec1.len(), hc)
    };
    let h1 = &h1_full[..h1_len];
    let coarse = locate_events(h1, hc1.as_deref(), plan, fs, s)?;

    let hw = (0.02 * fs) as usize;
    let first_chirp = plan.events[0].kind.is_chirp();
    let last_chirp = last.kind.is_chirp();
    let shared_band = shared_timing_band(band, chirp_band);
    let (a0, a1) = match (first_chirp, last_chirp, hc1.as_deref(), shared_band) {
        (true, true, Some(hc), _) => {
            (refine_peak(hc, coarse[0], hw, 8).position, refine_peak(hc, coarse[n_ev - 1], hw, 8).position)
        }
        (false, true, Some(hc), Some(sb)) => (
            refine_band_matched(h1, coarse[0], hw, 8, fs, sb, false).position,
            refine_band_matched(hc, coarse[n_ev - 1], hw, 8, fs, sb, false).position,
        ),
        _ => (refine_peak(h1, coarse[0], hw, 8).position, refine_peak(h1, coarse[n_ev - 1], hw, 8).position),
    };
    let s0 = plan.events[0].start as f64;
    let s1 = last.start as f64;
    // In an exponential sweep stretched by clock ratio ρ, frequency f arrives at ρ·t(f) instead of
    // t(f) = L·ln(f/f1), shifting its deconvolved peak by (ρ−1)·t(f). When the first and last
    // events are identical sweeps (or identical chirps), those shifts cancel in (a1 − a0). When
    // event 0 is a full sweep and the last event is a shorter chirp (`fast_tail`), their shifts
    // differ by (ρ−1)·(t_chirp − t_sweep), so the effective lever arm in samples is
    // `(s1 − s0) + (t_chirp − t_sweep)·fs`.
    let eff_span = match (first_chirp, last_chirp, &plan.chirp, shared_band) {
        (false, true, Some(chirp), Some((f_lo, f_hi))) => {
            // Stretching an exponential sweep by ρ both delays time t(f) = L·ln(f/f1) by (ρ−1)·t(f)
            // and scales instantaneous frequency by 1/ρ, adding another +L·ln(ρ) ≈ (ρ−1)·L to its
            // deconvolved arrival. So the net shift at f_mid is (ρ−1)·L·(ln(f_mid/f1) + 1).
            let f_mid = 0.5 * (f_lo + f_hi);
            let t_sweep = plan.sweep.rate * ((f_mid / plan.sweep.f_start).ln() + 1.0);
            let t_chirp = chirp.rate * ((f_mid / chirp.f_start).ln() + 1.0);
            let span = (s1 - s0) + (t_chirp - t_sweep) * fs;
            if span >= 0.25 * fs {
                span
            } else {
                s1 - s0
            }
        }
        _ => s1 - s0,
    };
    let rho = 1.0 + ((a1 - a0) - (s1 - s0)) / eff_span;
    let drift_ppm = (rho - 1.0) * 1e6;
    if !drift_ppm.is_finite() || drift_ppm.abs() > s.max_drift_ppm {
        return Err(AnalysisError::ClockMismatch(drift_ppm));
    }

    // Pass 2: drift-corrected. Pass 1 already resampled by `nominal`, so it can be reused
    // whenever `rho ≈ 1.0` (zero measured drift) regardless of `nominal`.
    let total_ratio = nominal * rho;
    let (h2_full, h2_len, hc2) = if (rho - 1.0).abs() < 1e-10 {
        (h1_full, h1_len, hc1)
    } else {
        drop(h1_full);
        drop(hc1);
        let rec2 = resample(&raw, total_ratio);
        let hs = deconvolve_circular(&rec2, &plan.sweep.samples, fs, band);
        let hc = plan.chirp.as_ref().map(|c| deconvolve(&rec2, &c.samples, fs, (c.f_start, c.f_end)));
        (hs, rec2.len(), hc)
    };
    let h2 = &h2_full[..h2_len];
    let single_anchored = plan.is_single_anchored();
    let arrivals: Vec<PeakEstimate> = coarse
        .iter()
        .enumerate()
        .map(|(ei, &c)| {
            let approx = ((c as f64) / rho).round() as usize;
            if plan.events[ei].kind.is_chirp() {
                let hc = hc2.as_deref().unwrap_or(h2);
                if single_anchored {
                    let sb = shared_band.unwrap_or(band);
                    let timed = refine_band_matched(hc, approx, hw, 8, fs, sb, true);
                    let full_amp = refine_first_arrival(hc, approx, hw, 8, fs).amplitude;
                    PeakEstimate { position: timed.position, amplitude: full_amp }
                } else {
                    refine_first_arrival(hc, approx, hw, 8, fs)
                }
            } else if single_anchored {
                // Match both anchor chirp and moved sweep to the same inner band so there is zero
                // bandwidth-induced timing offset between them; fall back to full-band arrival for
                // band-limited speakers (e.g. subwoofers) with negligible energy in the HF band.
                let sb = shared_band.unwrap_or(band);
                let timed = refine_band_matched(h2, approx, hw, 8, fs, sb, true);
                let full = refine_first_arrival(h2, approx, hw, 8, fs);
                let pos = if timed.amplitude >= 0.05 * full.amplitude { timed.position } else { full.position };
                PeakEstimate { position: pos, amplitude: full.amplitude }
            } else {
                refine_first_arrival(h2, approx, hw, 8, fs)
            }
        })
        .collect();
    let off0 = arrivals[0].position - s0;
    let off1 = arrivals[n_ev - 1].position - s1;
    let offset = if !first_chirp && last_chirp {
        // `fast_tail`: every speaker capture is full-band in `h2`, so anchor `delay = 0` directly
        // on the full-band `ReferenceFirst` arrival (drift was already removed in Pass 2).
        off0
    } else {
        0.5 * (off0 + off1)
    };
    let noise_sweep = robust_noise(h2);
    let noise_chirp = hc2.as_deref().map(robust_noise).unwrap_or(noise_sweep);

    let capture = |ei: usize| -> SpeakerCapture {
        let arr = arrivals[ei];
        let ev = plan.events[ei];
        let is_chirp = ev.kind.is_chirp();
        let src = if is_chirp { hc2.as_deref().unwrap_or(h2) } else { h2 };
        let noise = if is_chirp { noise_chirp } else { noise_sweep };
        let post_s = if is_chirp { s.ir_post_s.min(0.25) } else { s.ir_post_s };
        let delay_s = (arr.position - ev.start as f64 - offset) / fs;
        let (ir, peak_in_ir) = window_ir(src, arr.position, fs, s.ir_pre_s, post_s);
        let gain = crate::db_to_lin(-ev.gain_db);
        let ir: Vec<f64> = ir.iter().map(|v| v * gain).collect();
        SpeakerCapture {
            channel: ev.channel,
            ir,
            peak_in_ir,
            delay_s,
            start_s: delay_s - peak_in_ir / fs,
            peak_amplitude: arr.amplitude * gain,
            snr_db: lin_to_db(arr.amplitude / noise.max(1e-300)),
        }
    };

    let mut speakers = Vec::with_capacity(plan.speakers.len());
    for &ch in &plan.speakers {
        let ei = plan.events.iter().position(|e| e.channel == ch).expect("every speaker has an event");
        let cap = capture(ei);
        if cap.snr_db < s.min_detect_snr_db {
            return Err(AnalysisError::SpeakerNotDetected { channel: ch });
        }
        speakers.push(cap);
    }
    let last_cap = capture(n_ev - 1);
    let (reference_last, repeatability_db) =
        compute_repeatability(&speakers[0], last_cap, fs, band, chirp_band, last_chirp);
    let probes: Vec<ProbeCapture> = plan
        .events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == EventKind::Probe)
        .map(|(ei, e)| ProbeCapture { gain_db: e.gain_db, capture: capture(ei) })
        .collect();

    let thd_ev = plan.events.iter().position(|e| !e.kind.is_chirp()).unwrap_or(0);
    let thd = harmonic_distortion(&h2_full, h2_len, arrivals[thd_ev].position, plan, fs);

    debug_assert!(matches!(plan.events[0].kind, EventKind::ReferenceFirst | EventKind::ChirpFirst));
    Ok(Measurement {
        fs,
        input_rate,
        reference_channel: plan.reference_channel(),
        speakers,
        reference_last,
        probes,
        thd,
        clock_drift_ppm: drift_ppm,
        latency_s: offset / fs,
        repeatability_db,
        input_peak_dbfs: lin_to_db(input_peak),
        sweep_band_hz: Some(band),
    })
}

/// Shared inner passband inside both the measurement sweep and the timing chirp so mixed
/// sweep/chirp arrival comparisons see identical spectral weighting.
fn shared_timing_band(sweep_band: (f64, f64), chirp_band: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (c_lo, c_hi) = chirp_band?;
    let lo = (c_lo * 2.0).max(600.0).max(sweep_band.0 * 1.25);
    let hi = (c_hi * 0.8).min(10_000.0).min(sweep_band.1 * 0.85);
    if hi >= lo * 1.25 {
        return Some((lo, hi));
    }
    let lo = c_lo.max(sweep_band.0);
    let hi = c_hi.min(sweep_band.1);
    (hi >= lo * 1.2).then_some((lo, hi))
}

/// Compare the first and last reference captures strictly within their overlapping swept band.
fn compute_repeatability(
    first: &SpeakerCapture,
    last: SpeakerCapture,
    fs: f64,
    sweep_band: (f64, f64),
    chirp_band: Option<(f64, f64)>,
    last_chirp: bool,
) -> (Option<SpeakerCapture>, Option<f64>) {
    if last_chirp {
        let (c_lo, c_hi) = chirp_band.unwrap_or((300.0, 12_000.0));
        let lo = 500.0_f64.max(sweep_band.0 * 1.15).max(c_lo * 1.15);
        let hi = 8_000.0_f64.min(sweep_band.1 * 0.9).min(c_hi * 0.9);
        if hi < lo * 1.15 {
            return (None, None);
        }
        let grid = log_grid(lo, hi, 48);
        let a = Spectrum::from_ir(&first.ir, fs, 32_768).smoothed_db(&grid, 6.0, None);
        let b = Spectrum::from_ir(&last.ir, fs, 32_768).smoothed_db(&grid, 6.0, None);
        let mean_diff = a.iter().zip(&b).map(|(x, y)| x - y).sum::<f64>() / grid.len() as f64;
        let ms = a.iter().zip(&b).map(|(x, y)| (x - y - mean_diff).powi(2)).sum::<f64>() / grid.len() as f64;
        (None, Some(ms.sqrt()))
    } else {
        let mut lo = 100.0_f64.max(sweep_band.0 * 1.15);
        let mut hi = 10_000.0_f64.min(sweep_band.1 * 0.9);
        if hi < lo * 1.15 {
            lo = sweep_band.0;
            hi = sweep_band.1;
        }
        if hi <= lo {
            return (Some(last), None);
        }
        let grid = log_grid(lo, hi, 60);
        let a = Spectrum::from_ir(&first.ir, fs, 32_768).smoothed_db(&grid, 6.0, None);
        let b = Spectrum::from_ir(&last.ir, fs, 32_768).smoothed_db(&grid, 6.0, None);
        let ms = a.iter().zip(&b).map(|(x, y)| (x - y).powi(2)).sum::<f64>() / grid.len() as f64;
        (Some(last), Some(ms.sqrt()))
    }
}

/// Fundamentals at which distortion is reported, Hz.
pub const THD_FREQS: [f64; 12] = [31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 160.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0];

/// THD of the reference speaker from the harmonic impulse responses the exponential sweep
/// separates in time (Farina): the k-th harmonic lands `L ln k` before the linear response.
/// Uses the full circular deconvolution buffer `h_full` (recording length `rec_len`) so negative
/// lags before sample 0 remain accessible from the alias-free zero-padded tail.
fn harmonic_distortion(h_full: &[f64], rec_len: usize, arrival: f64, plan: &MeasurementPlan, fs: f64) -> Vec<ThdPoint> {
    const MAX_K: u32 = 5;
    let rate = plan.sweep.rate;
    let pre = (0.002 * fs) as usize;
    // Short enough that harmonic k's window ends before harmonic k-1 begins.
    let len = ((rate * (5.0f64 / 4.0).ln() * 0.8).min(0.06) * fs) as usize;
    let win = pre + len;
    let n = h_full.len();
    let guard = (0.05 * fs) as isize;
    let cut = |center: f64| -> Option<Spectrum> {
        let start = center.round() as isize - pre as isize;
        let mut seg = if start >= 0 {
            let s = start as usize;
            if s + win > rec_len || s + win > n {
                return None;
            }
            h_full[s..s + win].to_vec()
        } else {
            // Negative lag wraps into the zero-padded tail `[rec_len + guard, n)`.
            let wrapped_start = start + n as isize;
            let rec_end = rec_len as isize;
            if n <= rec_len || wrapped_start < rec_end + guard || start + win as isize > rec_end {
                return None;
            }
            (0..win).map(|j| h_full[(start + j as isize).rem_euclid(n as isize) as usize]).collect()
        };
        fade_in(&mut seg, pre / 2);
        let fade = len / 2;
        fade_out(&mut seg, fade);
        Some(Spectrum::from_ir(&seg, fs, 8_192))
    };
    let Some(fund) = cut(arrival) else { return Vec::new() };
    let harmonics: Vec<Option<Spectrum>> = (2..=MAX_K).map(|k| cut(arrival - rate * (k as f64).ln() * fs)).collect();
    // Noise reference: placed well before harmonics 2..=10 (avoiding integer orders like k=7
    // where strong odd-order speaker distortion lands) while remaining within full sweep overlap.
    let noise = cut(arrival - rate * 12.5_f64.ln() * fs).or_else(|| cut(arrival - rate * 8.5_f64.ln() * fs));
    let band = |s: &Spectrum, f: f64| -> f64 {
        let g = [f];
        10f64.powf(s.smoothed_db(&g, 3.0, None)[0] / 10.0)
    };
    THD_FREQS
        .iter()
        .filter(|&&f| f >= plan.sweep.f_start * 1.5 && 2.0 * f < plan.sweep.f_end)
        .map(|&f| {
            let p1 = band(&fund, f);
            let mut ph = 0.0;
            let mut pn = 0.0;
            let mut any_measured = false;
            for (i, hk) in harmonics.iter().enumerate() {
                let k = (i + 2) as f64;
                if k * f >= plan.sweep.f_end {
                    continue;
                }
                if let Some(s) = hk {
                    any_measured = true;
                    ph += band(s, k * f);
                    if let Some(n) = &noise {
                        pn += band(n, k * f);
                    }
                }
            }
            let clean = (ph - pn).max(0.0);
            let noise_limited = !any_measured || clean < pn;
            let p = if noise_limited { pn.max(ph) } else { clean };
            ThdPoint { freq_hz: f, percent: 100.0 * (p / p1.max(1e-300)).sqrt(), noise_limited }
        })
        .collect()
}

/// Robust noise RMS estimate of a mostly-noise signal (median absolute value / 0.6745).
fn robust_noise(h: &[f64]) -> f64 {
    if h.is_empty() {
        return 0.0;
    }
    let mut a: Vec<f64> = h.iter().map(|v| v.abs()).collect();
    let mid = a.len() / 2;
    let (_, m, _) = a.select_nth_unstable_by(mid, |x, y| x.total_cmp(y));
    *m / 0.6745
}

/// Coarse (sample-accurate) location of every sweep/chirp event in the deconvolved signal(s).
fn locate_events(
    h: &[f64],
    h_chirp: Option<&[f64]>,
    plan: &MeasurementPlan,
    fs: f64,
    s: &AnalysisSettings,
) -> Result<Vec<usize>, AnalysisError> {
    let block = ((fs / 1000.0).round() as usize).max(1);
    let nb = h.len() / block;
    if nb < 10 {
        return Err(AnalysisError::RecordingTooShort);
    }
    let before = (s.search_before_s * 1000.0).round() as isize;
    let after = (s.search_after_s * 1000.0).round() as isize;
    let build_env = |sig: &[f64]| -> (Vec<f64>, f64) {
        let m: Vec<f64> =
            (0..nb).map(|b| sig[b * block..(b + 1) * block].iter().fold(0.0f64, |a, v| a.max(v.abs()))).collect();
        let mm: Vec<f64> = (0..nb as isize)
            .map(|b| {
                let lo = (b - before).max(0) as usize;
                let hi = ((b + after).max(0) as usize).min(nb - 1);
                m[lo..=hi].iter().copied().fold(0.0, f64::max)
            })
            .collect();
        let mut sorted = m;
        let mid = sorted.len() / 2;
        let noise_block = *sorted.select_nth_unstable_by(mid, |x, y| x.total_cmp(y)).1;
        (mm, noise_block)
    };
    let (mm_sweep, noise_sweep) = build_env(h);
    let chirp_env = h_chirp.map(build_env);
    let ev: Vec<isize> = plan.events.iter().map(|e| (e.start / block) as isize).collect();
    let d_min = -ev[0];
    let d_max = nb as isize - 1 - ev[ev.len() - 1];
    if d_max < d_min {
        return Err(AnalysisError::RecordingTooShort);
    }
    // Latency (in blocks) that best explains the schedule; take the middle of a plateau.
    let mut best = -1.0f64;
    let (mut best_lo, mut best_hi) = (d_min, d_min);
    for d in d_min..=d_max {
        let score: f64 = ev
            .iter()
            .enumerate()
            .map(|(k, &b)| {
                let i = b + d;
                if i >= 0 && (i as usize) < nb {
                    if plan.events[k].kind.is_chirp() {
                        if let Some((mm_c, n_c)) = &chirp_env {
                            mm_c[i as usize] / n_c.max(1e-300)
                        } else {
                            mm_sweep[i as usize] / noise_sweep.max(1e-300)
                        }
                    } else if chirp_env.is_some() {
                        mm_sweep[i as usize] / noise_sweep.max(1e-300)
                    } else {
                        mm_sweep[i as usize]
                    }
                } else {
                    0.0
                }
            })
            .sum();
        let tol = best.abs() * 1e-12;
        if score > best + tol {
            best = score;
            best_lo = d;
            best_hi = d;
        } else if (score - best).abs() <= tol && best_hi == d - 1 {
            best_hi = d;
        }
    }
    let d = (best_lo + best_hi) / 2;

    let snr_factor = 10f64.powf(s.min_detect_snr_db / 20.0) * 0.5;
    let threshold_sweep = noise_sweep * snr_factor;
    let threshold_chirp = chirp_env.as_ref().map_or(threshold_sweep, |(_, n_c)| n_c * snr_factor);

    let mut out = Vec::with_capacity(ev.len());
    for (k, &b) in ev.iter().enumerate() {
        let is_chirp = plan.events[k].kind.is_chirp();
        let sig = if is_chirp { h_chirp.unwrap_or(h) } else { h };
        let base_thr = if is_chirp { threshold_chirp } else { threshold_sweep };
        let base_noise = if is_chirp { chirp_env.as_ref().map_or(noise_sweep, |(_, n_c)| *n_c) } else { noise_sweep };
        let lo = ((b + d - before).max(0) as usize) * block;
        let hi = (((b + d + after + 1).max(0) as usize) * block).min(sig.len());
        let idx = abs_argmax(sig, lo, hi).ok_or(AnalysisError::RecordingTooShort)?;
        let gain_lin = if plan.events[k].gain_db.is_finite() { crate::db_to_lin(plan.events[k].gain_db) } else { 1.0 };
        let event_threshold = (base_thr * gain_lin).max(base_thr.min(base_noise * 2.5));
        if sig[idx].abs() < event_threshold {
            return Err(AnalysisError::SpeakerNotDetected { channel: plan.events[k].channel });
        }
        out.push(idx);
    }
    Ok(out)
}
