//! Coherent sums: what the listener hears when several speakers play the same signal.
//!
//! Below ~150 Hz almost all music is mono, so the bass at the seat is the *complex* sum of
//! the left and right speakers' transfer functions (plus any subwoofer, through the
//! crossover). Interference between them matters as much as each speaker's own response:
//! a mirrored pair in a symmetric room cancels the odd-order width modes completely, while
//! a sub placed a quarter wavelength from the mains can cancel the crossover region. Scoring
//! speakers one at a time misses both, so placement is scored on these sums.
//!
//! All captures of one run share a drift-corrected time axis ([`SpeakerCapture::start_s`]),
//! so they can be added exactly. [`Prepared`] FFTs them once on a common grid; sums with any
//! gain / delay / polarity / crossover are then a cheap per-bin weighted add, which makes the
//! subwoofer alignment search ([`align_subs`]) fast even across several mic positions.

use crate::analysis::{Measurement, SpeakerCapture};
use crate::calibration::Calibration;
use crate::fft::{irfft, rfft};
use crate::preference::TargetCurve;
use crate::response::log_grid;
use rustfft::num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, SQRT_2};

/// Virtual crossover applied to a sum member: 4th-order Linkwitz–Riley.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Xover {
    #[default]
    None,
    LowPass(f64),
    HighPass(f64),
}

impl Xover {
    /// Complex response at `f` (LR4 = squared 2nd-order Butterworth; LP + HP is all-pass).
    pub fn response(self, f: f64) -> Complex64 {
        let bw2 = |s: Complex64| Complex64::new(1.0, 0.0) / (s * s + s * SQRT_2 + 1.0);
        match self {
            Xover::None => Complex64::new(1.0, 0.0),
            Xover::LowPass(fc) => {
                if !fc.is_finite() || fc <= 0.0 || !f.is_finite() {
                    return Complex64::new(1.0, 0.0);
                }
                let h = bw2(Complex64::new(0.0, f / fc));
                h * h
            }
            Xover::HighPass(fc) => {
                if !fc.is_finite() || fc <= 0.0 || !f.is_finite() {
                    return Complex64::new(1.0, 0.0);
                }
                let s = Complex64::new(0.0, f / fc);
                let h = bw2(s) * s * s;
                h * h
            }
        }
    }
}

/// How one speaker enters a sum.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct MemberCfg {
    pub gain_db: f64,
    /// Extra delay, ms (positive = later).
    pub delay_ms: f64,
    /// Polarity inverted.
    pub invert: bool,
    /// Extra continuous phase shift, degrees (0..360; combined with `invert`).
    #[serde(default)]
    pub phase_deg: f64,
    pub xover: Xover,
}

impl MemberCfg {
    pub fn factor(&self, f: f64) -> Complex64 {
        let gain = if self.gain_db.is_finite() { crate::db_to_lin(self.gain_db) } else { 1.0 };
        let g = gain * if self.invert { -1.0 } else { 1.0 };
        if !f.is_finite() || f <= 0.0 {
            return self.xover.response(f.max(0.0)) * Complex64::new(g, 0.0);
        }
        let delay_ms = if self.delay_ms.is_finite() { self.delay_ms } else { 0.0 };
        let extra_phase = if self.phase_deg.is_finite() { self.phase_deg.to_radians() } else { 0.0 };
        let phase = -2.0 * PI * f * delay_ms * 1e-3 - extra_phase;
        self.xover.response(f) * Complex64::from_polar(g, phase)
    }
}

/// FFTs of several captures of one run, aligned on a common time axis.
#[derive(Clone, Debug)]
pub struct Prepared {
    pub fs: f64,
    /// FFT length.
    pub n: usize,
    /// Time of sample 0 of a sum's impulse response on the run's time axis, s.
    pub t0_s: f64,
    pub channels: Vec<usize>,
    spectra: Vec<Vec<Complex64>>,
}

/// Room for extra member delays before a sum wraps around the FFT buffer, s.
const DELAY_MARGIN_S: f64 = 0.05;

impl Prepared {
    /// Prepare `channels` of `m` (in that order). `None` if one is missing.
    pub fn new(m: &Measurement, channels: &[usize]) -> Option<Self> {
        if !m.fs.is_finite() || m.fs <= 0.0 {
            return None;
        }
        let caps: Vec<&SpeakerCapture> = channels.iter().map(|&c| m.capture(c)).collect::<Option<_>>()?;
        if caps.is_empty() || caps.iter().any(|c| !c.start_s.is_finite() || c.start_s.abs() > 1e6) {
            return None;
        }
        let fs = m.fs;
        let margin = DELAY_MARGIN_S;
        let t0 = caps.iter().map(|c| c.start_s).fold(f64::INFINITY, f64::min) - margin;
        let t1 = caps.iter().map(|c| c.start_s + c.ir.len() as f64 / fs).fold(f64::NEG_INFINITY, f64::max) + margin;
        const MAX_FFT_LEN: usize = 1 << 20;
        let span = (t1 - t0).max(0.0);
        let raw_samples = (span * fs).ceil();
        if !raw_samples.is_finite() || raw_samples > (MAX_FFT_LEN - 16) as f64 {
            return None;
        }
        let n = (raw_samples as usize + 16).next_power_of_two().max(4096);
        let spectra = caps
            .iter()
            .map(|c| {
                let mut x = rfft(&c.ir, n);
                let shift = c.start_s - t0; // seconds; fractional via phase
                let df = fs / n as f64;
                for (k, v) in x.iter_mut().enumerate() {
                    *v *= Complex64::from_polar(1.0, -2.0 * PI * k as f64 * df * shift);
                }
                x
            })
            .collect();
        Some(Self { fs, n, t0_s: t0, channels: channels.to_vec(), spectra })
    }

    pub fn df(&self) -> f64 {
        self.fs / self.n as f64
    }

    pub fn bins(&self) -> usize {
        self.n / 2 + 1
    }

    /// Bin range covering [f_lo, f_hi].
    pub fn bin_range(&self, f_lo: f64, f_hi: f64) -> (usize, usize) {
        let df = self.df();
        let max_bin = self.bins().saturating_sub(1);
        let lo = ((f_lo / df).floor() as usize).clamp(1.min(max_bin), max_bin);
        let hi = ((f_hi / df).ceil() as usize).clamp(lo, max_bin);
        (lo, hi)
    }

    /// Full complex spectrum of the sum.
    pub fn combine(&self, cfg: &[MemberCfg]) -> Vec<Complex64> {
        let mut out = vec![Complex64::new(0.0, 0.0); self.bins()];
        self.combine_into(cfg, 0, self.bins() - 1, &mut out, None);
        out
    }

    /// Sum over bins `lo..=hi` into `out[k - lo]`; also the incoherent power sum if asked.
    fn combine_into(
        &self,
        cfg: &[MemberCfg],
        lo: usize,
        hi: usize,
        out: &mut [Complex64],
        mut incoherent: Option<&mut [f64]>,
    ) {
        let df = self.df();
        out.iter_mut().for_each(|v| *v = Complex64::new(0.0, 0.0));
        if let Some(p) = incoherent.as_deref_mut() {
            p.iter_mut().for_each(|v| *v = 0.0);
        }
        for (spec, c) in self.spectra.iter().zip(cfg) {
            for k in lo..=hi {
                let v = spec[k] * c.factor(k as f64 * df);
                out[k - lo] += v;
                if let Some(p) = incoherent.as_deref_mut() {
                    p[k - lo] += v.norm_sqr();
                }
            }
        }
    }

    /// Per-member complex spectra over bins `lo..=hi`, each weighted by its [`MemberCfg`].
    /// Returned vectors have length `hi - lo + 1`, indexed by `k - lo`.
    pub fn component_spectra(&self, cfg: &[MemberCfg], lo: usize, hi: usize) -> Vec<Vec<Complex64>> {
        let df = self.df();
        let len = hi.saturating_sub(lo) + 1;
        self.spectra
            .iter()
            .zip(cfg)
            .map(|(spec, c)| {
                let mut out = Vec::with_capacity(len);
                for (k, &s) in spec.iter().enumerate().take(hi + 1).skip(lo) {
                    out.push(s * c.factor(k as f64 * df));
                }
                out
            })
            .collect()
    }

    /// Impulse response of the sum and the index of its arrival (first strong peak).
    pub fn impulse_response(&self, cfg: &[MemberCfg]) -> (Vec<f64>, f64) {
        let ir = irfft(self.combine(cfg), self.n);
        let hw = (0.02 * self.fs) as usize;
        let approx =
            ir.iter().enumerate().fold((0, 0.0f64), |a, (i, v)| if v.abs() > a.1 { (i, v.abs()) } else { a }).0;
        let peak = crate::timing::refine_first_arrival(&ir, approx, hw, 4, self.fs).position;
        (ir, peak)
    }
}

/// Power average of a band spectrum (`spec[k - lo]`, bin spacing `df`) at each `grid`
/// frequency over 1/`frac` octave, in dB.
pub fn smooth_band_db(power: &[f64], lo: usize, df: f64, grid: &[f64], frac: f64) -> Vec<f64> {
    if power.is_empty() {
        return vec![-300.0; grid.len()];
    }
    let mut prefix = Vec::with_capacity(power.len() + 1);
    prefix.push(0.0);
    let mut acc = 0.0;
    for p in power {
        acc += p;
        prefix.push(acc);
    }
    let k = 2f64.powf(1.0 / (2.0 * frac));
    let last = power.len().saturating_sub(1);
    grid.iter()
        .map(|&f| {
            let a_raw = ((f / k) / df).ceil() as usize;
            let b_raw = ((f * k) / df).floor() as usize;
            let p = if b_raw > a_raw && b_raw >= lo {
                let a = a_raw.saturating_sub(lo).min(last);
                let b = (b_raw - lo).min(last);
                if b > a {
                    (prefix[b + 1] - prefix[a]) / (b + 1 - a) as f64
                } else {
                    power[a]
                }
            } else {
                // Band narrower than one FFT bin: linearly interpolate at `f` instead of snapping
                // upward to `ceil`, matching `Spectrum::smoothed_db`.
                let x = (f / df - lo as f64).clamp(0.0, last as f64);
                let i = x.floor() as usize;
                if i >= last {
                    power[last]
                } else {
                    let t = x - i as f64;
                    power[i] * (1.0 - t) + power[i + 1] * t
                }
            };
            10.0 * p.max(1e-30).log10()
        })
        .collect()
}

/// RMS deviation (dB) of `y` from its least-squares line in log2 frequency.
pub fn detrended_rms(grid: &[f64], y: &[f64]) -> f64 {
    let n = grid.len().min(y.len());
    if n < 3 {
        return 0.0;
    }
    let xs: Vec<f64> = grid[..n].iter().map(|f| f.log2()).collect();
    let mx = xs.iter().sum::<f64>() / n as f64;
    let my = y[..n].iter().sum::<f64>() / n as f64;
    let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    let sxy: f64 = xs.iter().zip(y).map(|(x, y)| (x - mx) * (y - my)).sum();
    let b = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (xs.iter().zip(y).map(|(x, y)| (y - my - b * (x - mx)).powi(2)).sum::<f64>() / n as f64).sqrt()
}

/// Suggested settings for one subwoofer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubSetting {
    pub channel: usize,
    pub delay_ms: f64,
    pub invert: bool,
    /// Continuous phase offset, degrees (0..360; combined with `invert`).
    #[serde(default)]
    pub phase_deg: f64,
    /// Level change, dB.
    pub gain_db: f64,
}

/// Result of [`align_subs`].
#[derive(Clone, Debug, PartialEq)]
pub struct Alignment {
    /// Member settings (same order as the prepared channels).
    pub cfg: Vec<MemberCfg>,
    pub subs: Vec<SubSetting>,
    /// Smoothness (detrended RMS, dB, 1/12 octave) of the integration band before / after
    /// alignment (both at the final level).
    pub rms_before_db: f64,
    pub rms_after_db: f64,
    /// Coherent vs incoherent sum around the crossover before / after, dB (0 = as if the
    /// sources added in power; positive = adding in phase; negative = cancelling).
    pub efficiency_before_db: f64,
    pub efficiency_after_db: f64,
}

/// Evaluation band of the sub/mains integration: (low, high) Hz.
pub fn integration_band(fc: f64) -> (f64, f64) {
    (25.0, (2.5 * fc).clamp(100.0, 300.0))
}

struct Evaluator<'a> {
    points: &'a [&'a Prepared],
    calibrations: &'a [Option<&'a Calibration>],
    is_sub: &'a [bool],
    band: (f64, f64),
    xo: (f64, f64),
    grid: Vec<f64>,
}

impl Evaluator<'_> {
    /// (rms dB, efficiency dB), averaged over points.
    fn eval(&self, cfg: &[MemberCfg]) -> (f64, f64) {
        let mut rms = 0.0;
        let mut eff = 0.0;
        let has_mains = self.is_sub.iter().any(|&s| !s);
        for (pi, p) in self.points.iter().enumerate() {
            let cal = self.calibrations.get(pi).copied().flatten();
            let (lo, hi) = p.bin_range(self.band.0 / 1.2, self.band.1 * 1.2);
            let n_bins = hi - lo + 1;
            let mut sum = vec![Complex64::new(0.0, 0.0); n_bins];
            let mut inc = vec![0.0; n_bins];
            // Group main speakers coherently first (`|Σ H_main|² + Σ |H_sub|²`, matching
            // `planner_sub`) so L/R comb filtering is not misattributed to sub-vs-mains phase error.
            if has_mains {
                let mut main_sum = vec![Complex64::new(0.0, 0.0); n_bins];
                let mains_cfg: Vec<MemberCfg> = cfg
                    .iter()
                    .enumerate()
                    .map(|(k, c)| if self.is_sub[k] { MemberCfg { gain_db: -300.0, ..*c } } else { *c })
                    .collect();
                p.combine_into(&mains_cfg, lo, hi, &mut main_sum, None);
                for (i, v) in main_sum.iter().enumerate() {
                    sum[i] += *v;
                    inc[i] += v.norm_sqr();
                }
            }
            for (k, c) in cfg.iter().enumerate() {
                if !self.is_sub[k] {
                    continue;
                }
                let mut sub_only = vec![MemberCfg { gain_db: -300.0, ..Default::default() }; cfg.len()];
                sub_only[k] = *c;
                let mut sub_v = vec![Complex64::new(0.0, 0.0); n_bins];
                p.combine_into(&sub_only, lo, hi, &mut sub_v, None);
                for (i, v) in sub_v.iter().enumerate() {
                    sum[i] += *v;
                    inc[i] += v.norm_sqr();
                }
            }
            let coh: Vec<f64> = sum.iter().map(|v| v.norm_sqr()).collect();
            let mut db = smooth_band_db(&coh, lo, p.df(), &self.grid, 12.0);
            if let Some(c) = cal {
                for (y, &f) in db.iter_mut().zip(&self.grid) {
                    *y -= c.gain_db(f);
                }
            }
            rms += detrended_rms(&self.grid, &db);
            let xo_grid: Vec<f64> = self.grid.iter().copied().filter(|f| *f >= self.xo.0 && *f <= self.xo.1).collect();
            let a = smooth_band_db(&coh, lo, p.df(), &xo_grid, 12.0);
            let b = smooth_band_db(&inc, lo, p.df(), &xo_grid, 12.0);
            eff += a.iter().zip(&b).map(|(x, y)| (x - y).max(-20.0)).sum::<f64>() / xo_grid.len().max(1) as f64;
        }
        let n = self.points.len().max(1) as f64;
        (rms / n, eff / n)
    }

    fn cost(&self, cfg: &[MemberCfg]) -> f64 {
        let (rms, eff) = self.eval(cfg);
        rms - 0.5 * eff
    }
}

/// Level (dB) to add to every sub so the bass sits on `target` relative to the mains.
///
/// Same definition as the assessment's bass level: the coherent sum's 35–120 Hz relative to
/// the target, against the mains' 300 Hz–3 kHz as they add in power (a coherent sum of two
/// speakers averages 3 dB lower there, from comb filtering, without sounding any quieter).
/// Median of `v` (0 for an empty slice). Robust level estimate in a band with modal peaks
/// and cancellation dips.
pub fn median(v: Vec<f64>) -> f64 {
    percentile(v, 0.5)
}

/// Linearly interpolated percentile `p` (`0.0..=1.0`) of finite values in `v` (0 if empty).
fn percentile(mut v: Vec<f64>, p: f64) -> f64 {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let idx = p.clamp(0.0, 1.0) * (v.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    let t = idx - lo as f64;
    v[lo] * (1.0 - t) + v[hi] * t
}

fn sub_trim(
    points: &[&Prepared],
    calibrations: &[Option<&Calibration>],
    cfg: &[MemberCfg],
    fc: f64,
    target: &TargetCurve,
    band: (f64, f64),
    sweep_band: Option<(f64, f64)>,
) -> f64 {
    let hi_end = if let Some((_, s_hi)) = crate::freq_limits::sanitize_sweep_band(sweep_band) {
        if s_hi < 300.0 * 1.15 {
            return 0.0;
        }
        s_hi.min(3_000.0)
    } else {
        3_000.0
    };
    let hi_band = (300.0, hi_end);
    // Only where the subwoofer's level is what decides the level: below the crossover. Above
    // it the mains dominate, and asking the sub to make up for their cancellations there
    // would only make the deep bass boom.
    let lo_start = 25.0_f64.max(band.0);
    let lo_end = (0.9 * fc).max(50.0).min(band.1);
    if lo_end < lo_start * 1.15 {
        return 0.0;
    }
    let lo_band = (lo_start, lo_end);
    let mut total = 0.0;
    for (pi, p) in points.iter().enumerate() {
        let cal = calibrations.get(pi).copied().flatten();
        let (lo, hi) = p.bin_range(20.0, hi_band.1 * 1.2);
        let mut sum = vec![Complex64::new(0.0, 0.0); hi - lo + 1];
        let mut inc = vec![0.0; hi - lo + 1];
        p.combine_into(cfg, lo, hi, &mut sum, Some(&mut inc));
        let power: Vec<f64> = sum.iter().map(|v| v.norm_sqr()).collect();
        let devs = |pw: &[f64], a: f64, b: f64, frac: f64| -> Vec<f64> {
            let g = log_grid(a, b, 24);
            let db = smooth_band_db(pw, lo, p.df(), &g, frac);
            g.iter().zip(&db).map(|(f, y)| y - cal.map_or(0.0, |c| c.gain_db(*f)) - target.db_at(*f)).collect()
        };
        let mids = devs(&inc, hi_band.0, hi_band.1, 3.0);
        let mids_mean = mids.iter().sum::<f64>() / mids.len() as f64;
        let lo_devs = devs(&power, lo_band.0, lo_band.1, 6.0);
        // Median, not mean: a cancellation dip must not pull the level up (no gain fills it).
        // Also guard positive boost so a wide room null never overdrives modal peaks above target.
        let raw = mids_mean - median(lo_devs.clone());
        let upper = percentile(lo_devs, 0.85);
        let safe = if raw > 0.0 { raw.min((mids_mean + 6.0 - upper).max(0.0)) } else { raw };
        total += safe;
    }
    (total / points.len().max(1) as f64).clamp(-12.0, 12.0)
}

/// Find delay, polarity and (for several subs) relative level per subwoofer that integrate
/// best with the mains, jointly over all `points` (mic positions) — the idea behind
/// multi-sub optimizers: one setting that works across the listening area, not at one spot.
/// Then trim the subs' common level so the bass sits on `target`.
///
/// `base` must have each member's crossover set; `is_sub` marks the subwoofers.
pub fn align_subs(
    points: &[&Prepared],
    base: &[MemberCfg],
    is_sub: &[bool],
    fc: f64,
    target: &TargetCurve,
) -> Option<Alignment> {
    align_subs_calibrated(points, &[], base, is_sub, fc, target)
}

/// Like [`align_subs`], applying each point's optional microphone [`Calibration`] so the
/// integration roughness and bass-vs-midrange trim match calibrated response curves.
pub fn align_subs_calibrated(
    points: &[&Prepared],
    calibrations: &[Option<&Calibration>],
    base: &[MemberCfg],
    is_sub: &[bool],
    fc: f64,
    target: &TargetCurve,
) -> Option<Alignment> {
    align_subs_with_limits(
        points,
        calibrations,
        base,
        is_sub,
        fc,
        target,
        crate::freq_limits::RatingFreqLimits::default(),
        None,
    )
}

/// Like [`align_subs_calibrated`], restricting the integration and level-trim bands to
/// `freq_limits` (and optional `sweep_band`).
#[allow(clippy::too_many_arguments)]
pub fn align_subs_with_limits(
    points: &[&Prepared],
    calibrations: &[Option<&Calibration>],
    base: &[MemberCfg],
    is_sub: &[bool],
    fc: f64,
    target: &TargetCurve,
    freq_limits: crate::freq_limits::RatingFreqLimits,
    sweep_band: Option<(f64, f64)>,
) -> Option<Alignment> {
    let subs: Vec<usize> = is_sub.iter().enumerate().filter(|(_, s)| **s).map(|(i, _)| i).collect();
    if subs.is_empty() || subs.len() == is_sub.len() || points.is_empty() {
        return None;
    }
    let band = freq_limits.resolve_sub_integration_band(fc, sweep_band)?;
    let xo = ((fc / 1.6).max(band.0), (fc * 1.6).min(band.1));
    let xo = if xo.1 >= xo.0 * 1.15 { xo } else { band };
    let ev = Evaluator { points, calibrations, is_sub, band, xo, grid: log_grid(band.0, band.1, 48) };

    let mut cfg = base.to_vec();
    let trim0 = sub_trim(points, calibrations, &cfg, fc, target, band, sweep_band);
    for &s in &subs {
        cfg[s].gain_db += trim0;
    }
    let delays: Vec<f64> = (-60..=60).map(|i| i as f64 * 0.25).collect();
    let gains: Vec<f64> = if subs.len() > 1 { (-6..=3).map(|g| g as f64).collect() } else { vec![0.0] };
    let delay_penalty =
        |c: &[MemberCfg]| -> f64 { subs.iter().map(|&k| 0.02 * (c[k].delay_ms - base[k].delay_ms).abs()).sum() };
    let mut best_cost = ev.cost(&cfg) + delay_penalty(&cfg);
    for _round in 0..3 {
        let mut improved = false;
        for &s in &subs {
            let current = cfg[s];
            let mut best = current;
            for &invert in &[false, true] {
                for &d in &delays {
                    for &g in &gains {
                        let mut trial = cfg.clone();
                        let delta_g =
                            (trim0 + g).clamp(crate::sub_config::SUB_GAIN_MIN_DB, crate::sub_config::SUB_GAIN_MAX_DB);
                        trial[s] = MemberCfg {
                            delay_ms: base[s].delay_ms + d,
                            invert,
                            gain_db: base[s].gain_db + delta_g,
                            ..current
                        };
                        // Several delays work about equally well (one period apart, or half a
                        // period with the polarity flipped): prefer the smallest change.
                        let c = ev.cost(&trial) + delay_penalty(&trial);
                        if c < best_cost - 1e-6 {
                            best_cost = c;
                            best = trial[s];
                        }
                    }
                }
            }
            if best != current {
                cfg[s] = best;
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }
    // Re-trim after alignment (summation changes the level), keeping relative sub levels
    // and respecting the cumulative ±12 dB gain limit.
    let trim1 = sub_trim(points, calibrations, &cfg, fc, target, band, sweep_band);
    for &s in &subs {
        let delta = (cfg[s].gain_db + trim1 - base[s].gain_db)
            .clamp(crate::sub_config::SUB_GAIN_MIN_DB, crate::sub_config::SUB_GAIN_MAX_DB);
        cfg[s].gain_db = base[s].gain_db + delta;
    }
    let (rms_after, eff_after) = ev.eval(&cfg);
    // "Before" = as measured (timing and polarity) but at the final level, so the comparison
    // shows what alignment itself did.
    let mut before = base.to_vec();
    for &s in &subs {
        before[s].gain_db = cfg[s].gain_db;
    }
    let (rms_before, eff_before) = ev.eval(&before);
    let settings = subs
        .iter()
        .map(|&s| SubSetting {
            channel: points[0].channels[s],
            delay_ms: cfg[s].delay_ms - base[s].delay_ms,
            invert: cfg[s].invert != base[s].invert,
            phase_deg: (cfg[s].phase_deg - base[s].phase_deg).rem_euclid(360.0),
            gain_db: cfg[s].gain_db - base[s].gain_db,
        })
        .collect();
    Some(Alignment {
        cfg,
        subs: settings,
        rms_before_db: rms_before,
        rms_after_db: rms_after,
        efficiency_before_db: eff_before,
        efficiency_after_db: eff_after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resample::fractional_impulse;

    fn capture(channel: usize, ir: Vec<f64>, peak: f64, start_s: f64) -> SpeakerCapture {
        SpeakerCapture { channel, ir, peak_in_ir: peak, delay_s: 0.0, start_s, peak_amplitude: 1.0, snr_db: 60.0 }
    }

    fn measurement(caps: Vec<SpeakerCapture>) -> Measurement {
        Measurement {
            fs: 48_000.0,
            input_rate: 48_000.0,
            reference_channel: caps[0].channel,
            speakers: caps,
            reference_last: None,
            probes: Vec::new(),
            thd: Vec::new(),
            clock_drift_ppm: 0.0,
            latency_s: 0.0,
            repeatability_db: None,
            input_peak_dbfs: -20.0,
            sweep_band_hz: None,
        }
    }

    #[test]
    fn lr4_sums_flat() {
        for f in [20.0, 50.0, 80.0, 120.0, 500.0] {
            let s = Xover::LowPass(80.0).response(f) + Xover::HighPass(80.0).response(f);
            assert!((s.norm() - 1.0).abs() < 1e-9, "{f}: {}", s.norm());
        }
        assert!((Xover::LowPass(80.0).response(80.0).norm() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn captures_add_on_the_common_axis() {
        // The same impulse captured in two windows that start at different times: once aligned
        // they must add to exactly twice the amplitude (+6 dB); with 1 ms of extra delay on one,
        // they cancel at 500 Hz.
        let fs = 48_000.0;
        let mut a = vec![0.0; 4800];
        fractional_impulse(&mut a, 480.0, 1.0, 0.9);
        let mut b = vec![0.0; 4800];
        fractional_impulse(&mut b, 960.0, 1.0, 0.9);
        // Both arrive at t = 0: a's window starts 10 ms early, b's 20 ms early.
        let m = measurement(vec![capture(0, a, 480.0, -0.010), capture(1, b, 960.0, -0.020)]);
        let p = Prepared::new(&m, &[0, 1]).unwrap();
        let spec = p.combine(&[MemberCfg::default(), MemberCfg::default()]);
        let k = (1000.0 / p.df()).round() as usize;
        assert!((spec[k].norm() - 2.0).abs() < 0.02, "{}", spec[k].norm());
        let delayed = [MemberCfg::default(), MemberCfg { delay_ms: 1.0, ..Default::default() }];
        let spec = p.combine(&delayed);
        let k = (500.0 / p.df()).round() as usize;
        assert!(spec[k].norm() < 0.05, "{}", spec[k].norm());
        let (ir, peak) = p.impulse_response(&[MemberCfg::default(); 2]);
        let t = p.t0_s + peak / fs;
        assert!(t.abs() < 2e-5, "sum arrives at {t}");
        assert!(ir.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn alignment_fixes_a_late_inverted_sub() {
        let fs = 48_000.0;
        // Main: impulse at t=0. Sub: impulse 6 ms late and inverted. LR4 at 80 Hz.
        let mut main = vec![0.0; 24_000];
        fractional_impulse(&mut main, 1440.0, 1.0, 0.9);
        let mut sub = vec![0.0; 24_000];
        fractional_impulse(&mut sub, 1440.0 + 0.006 * fs, -1.0, 0.9);
        let m = measurement(vec![capture(0, main, 1440.0, -0.030), capture(3, sub, 1440.0 + 288.0, -0.030)]);
        let p = Prepared::new(&m, &[0, 3]).unwrap();
        let base = [
            MemberCfg { xover: Xover::HighPass(80.0), ..Default::default() },
            MemberCfg { xover: Xover::LowPass(80.0), ..Default::default() },
        ];
        let target = TargetCurve::harman(0.0);
        let a = align_subs(&[&p], &base, &[false, true], 80.0, &target).unwrap();
        let s = a.subs[0];
        assert!(s.invert, "{s:?}");
        assert!((s.delay_ms + 6.0).abs() <= 0.5, "{s:?}");
        assert!(a.rms_after_db < a.rms_before_db, "{a:?}");
        assert!(a.efficiency_after_db > a.efficiency_before_db, "{a:?}");
    }

    #[test]
    fn align_subs_calibrated_respects_mic_calibration_and_member_phase_deg() {
        let mut main = vec![0.0; 24_000];
        fractional_impulse(&mut main, 1440.0, 1.0, 0.9);
        let mut sub = vec![0.0; 24_000];
        fractional_impulse(&mut sub, 1440.0, 1.0, 0.9);
        let m = measurement(vec![capture(0, main, 1440.0, -0.030), capture(3, sub, 1440.0, -0.030)]);
        let p = Prepared::new(&m, &[0, 3]).unwrap();
        let base = [
            MemberCfg { xover: Xover::HighPass(80.0), ..Default::default() },
            MemberCfg { xover: Xover::LowPass(80.0), ..Default::default() },
        ];
        let target = TargetCurve::harman(0.0);
        // Mic reads +6 dB hot in the bass: subtracting cal lowers measured bass by 6 dB, so
        // calibrated sub trim must boost the sub by ~+6 dB relative to uncalibrated alignment.
        let cal = Calibration::parse("20 6.0\n120 6.0\n250 0.0\n20000 0.0\n", "test.txt").unwrap();
        let uncal = align_subs(&[&p], &base, &[false, true], 80.0, &target).unwrap();
        let caled = align_subs_calibrated(&[&p], &[Some(&cal)], &base, &[false, true], 80.0, &target).unwrap();
        let delta = caled.subs[0].gain_db - uncal.subs[0].gain_db;
        assert!((delta - 6.0).abs() < 0.75, "expected +6 dB cal trim shift, got {delta:.2} dB");

        // Continuous phase on MemberCfg must match SubTune::factor exactly.
        let mc = MemberCfg { delay_ms: 2.5, gain_db: -3.0, invert: false, phase_deg: 115.0, xover: Xover::None };
        let st = crate::sub_config::SubTune { delay_ms: 2.5, gain_db: -3.0, invert: false, phase_deg: 115.0 };
        assert!((mc.factor(80.0) - st.factor(80.0)).norm() < 1e-12);
    }

    #[test]
    fn sub_trim_does_not_overdrive_peaks_for_deep_null() {
        // Construct a sub with a strong modal peak at ~58 Hz (~0 dB re target) and a wide
        // cancellation null across 32–52 Hz (via a delayed inverted reflection), so the
        // bass median sits far below the target while the 85th-percentile peak is already on target.
        let fs = 48_000.0;
        let mut main = vec![0.0; 24_000];
        fractional_impulse(&mut main, 1440.0, 1.0, 0.9);
        let mut sub = vec![0.0; 24_000];
        // Two impulses ~12 ms apart with inverted polarity cancel strongly around 42 Hz and
        // reinforce strongly around 83 Hz (and let's also add a narrow modal ring at 58 Hz).
        fractional_impulse(&mut sub, 1440.0, 1.0, 0.9);
        fractional_impulse(&mut sub, 1440.0 + 0.012 * fs, -0.95, 0.9);
        let n_sub = sub.len();
        for (i, sample) in sub.iter_mut().enumerate().take(n_sub).skip(1440) {
            let t = (i - 1440) as f64 / fs;
            *sample += 0.025 * (2.0 * PI * 58.0 * t).sin() * (-t / 0.12).exp();
        }
        let m = measurement(vec![capture(0, main, 1440.0, -0.030), capture(3, sub, 1440.0, -0.030)]);
        let p = Prepared::new(&m, &[0, 3]).unwrap();
        let base = [
            MemberCfg { xover: Xover::HighPass(80.0), ..Default::default() },
            MemberCfg { xover: Xover::LowPass(80.0), ..Default::default() },
        ];
        let target = TargetCurve::harman(4.0);
        let a = align_subs(&[&p], &base, &[false, true], 80.0, &target).unwrap();
        assert!(a.subs[0].gain_db < 9.0, "expected peak-guarded sub trim < +9 dB, got {:.2} dB", a.subs[0].gain_db);
    }
}
