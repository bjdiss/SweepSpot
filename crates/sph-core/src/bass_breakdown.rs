//! Per-component bass summation and impact analysis.
//!
//! Answers the core question for multi-speaker bass systems (e.g. two towers + two subwoofers):
//! *how does each speaker contribute to the final summed bass at the listening area, and where
//! do components reinforce in phase versus cancel each other?*
//!
//! Both measured takes ([`MeasuredBassContext`]) and simulated Room Planner layouts
//! ([`crate::planner::PlannerBassContext`]) produce the same [`BassBreakdown`] structure so the
//! UI can inspect, mute/solo, and adjust gain/delay/polarity per component identically in both
//! modes.

#[path = "bass_breakdown_measured.rs"]
mod measured;

pub use measured::MeasuredBassContext;

use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

/// Live user adjustments applied to one component on top of its baseline settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComponentOverride {
    pub enabled: bool,
    pub gain_db: f64,
    pub delay_ms: f64,
    pub invert: bool,
}

impl Default for ComponentOverride {
    fn default() -> Self {
        Self { enabled: true, gain_db: 0.0, delay_ms: 0.0, invert: false }
    }
}

impl ComponentOverride {
    pub fn is_default(&self) -> bool {
        self.enabled && self.gain_db.abs() < 1e-6 && self.delay_ms.abs() < 1e-6 && !self.invert
    }

    #[inline]
    pub fn factor(&self, f: f64) -> Complex64 {
        let g = crate::db_to_lin(self.gain_db) * if self.invert { -1.0 } else { 1.0 };
        let phase = -2.0 * PI * f * self.delay_ms * 1e-3;
        Complex64::from_polar(g, phase)
    }
}

/// High-level verdict on how one component affects the summed bass smoothness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImpactVerdict {
    Helps,
    Neutral,
    Hurts,
    Solo,
    Muted,
}

/// One speaker/subwoofer's contribution and leave-one-out impact in a [`BassBreakdown`].
#[derive(Clone, Debug)]
pub struct BassComponent {
    pub id: usize,
    pub label: String,
    pub short_label: String,
    pub is_sub: bool,
    pub enabled: bool,
    pub overrides: ComponentOverride,
    pub base_delay_ms: f64,
    pub base_gain_db: f64,
    pub base_invert: bool,
    pub curve_db: Vec<f64>,
    pub compare_sum_db: Vec<f64>,
    pub impact_db: Vec<f64>,
    pub phase_vs_rest_deg: Vec<f64>,
    pub roughness_delta_db: Option<f64>,
    pub worst_cancel: Option<(f64, f64)>,
    pub best_boost: Option<(f64, f64)>,
    pub verdict: ImpactVerdict,
}

/// Complete component-by-component bass breakdown ready for plotting and inspection.
#[derive(Clone, Debug)]
pub struct BassBreakdown {
    pub source_label: String,
    pub grid: Vec<f64>,
    pub band: (f64, f64),
    pub crossover_hz: Option<f64>,
    pub active_count: usize,
    pub has_overrides: bool,
    pub coherent_sum_db: Vec<f64>,
    pub power_sum_db: Vec<f64>,
    pub interference_db: Vec<f64>,
    pub baseline_sum_db: Vec<f64>,
    pub spread_db: Option<(Vec<f64>, Vec<f64>)>,
    pub target_db: Option<Vec<f64>>,
    pub roughness_db: f64,
    pub baseline_roughness_db: f64,
    pub mean_interference_db: f64,
    pub worst_cancellation: Option<(f64, f64)>,
    pub components: Vec<BassComponent>,
    pub note: Option<String>,
}

pub const VERDICT_DELTA_DB: f64 = 0.25;
pub const SEVERE_CANCEL_DB: f64 = -4.0;
const PHASE_RELEVANCE_POWER_RATIO: f64 = 1e-3;

pub type ImpactSummary = (Option<(f64, f64)>, Option<(f64, f64)>, ImpactVerdict);

pub fn summarize_impact(
    grid: &[f64],
    impact_db: &[f64],
    band: (f64, f64),
    enabled: bool,
    active_count: usize,
    roughness_delta_db: Option<f64>,
) -> ImpactSummary {
    let mut worst_cancel: Option<(f64, f64)> = None;
    let mut best_boost: Option<(f64, f64)> = None;
    for (&f, &d) in grid.iter().zip(impact_db) {
        if f < band.0 || f > band.1 || !d.is_finite() {
            continue;
        }
        if d <= -1.5 && worst_cancel.is_none_or(|(_, w)| d < w) {
            worst_cancel = Some((f, d));
        }
        if d >= 1.5 && best_boost.is_none_or(|(_, b)| d > b) {
            best_boost = Some((f, d));
        }
    }
    let verdict = if !enabled {
        ImpactVerdict::Muted
    } else if active_count <= 1 {
        ImpactVerdict::Solo
    } else {
        match roughness_delta_db {
            Some(delta) if delta <= -VERDICT_DELTA_DB => ImpactVerdict::Helps,
            Some(delta) if delta >= VERDICT_DELTA_DB => ImpactVerdict::Hurts,
            _ if worst_cancel.is_some_and(|(_, d)| d <= SEVERE_CANCEL_DB) => ImpactVerdict::Hurts,
            _ => ImpactVerdict::Neutral,
        }
    };
    (worst_cancel, best_boost, verdict)
}

pub fn summarize_interference(grid: &[f64], interference_db: &[f64], band: (f64, f64)) -> (f64, Option<(f64, f64)>) {
    let mut sum = 0.0;
    let mut n = 0usize;
    let mut worst: Option<(f64, f64)> = None;
    for (&f, &d) in grid.iter().zip(interference_db) {
        if f < band.0 || f > band.1 || !d.is_finite() {
            continue;
        }
        sum += d;
        n += 1;
        if d <= -2.0 && worst.is_none_or(|(_, w)| d < w) {
            worst = Some((f, d));
        }
    }
    let mean = if n > 0 { sum / n as f64 } else { 0.0 };
    (mean, worst)
}

pub fn smoothed_phase_diff_deg(
    a: &[Complex64],
    b: &[Complex64],
    lo_bin: usize,
    df: f64,
    grid: &[f64],
    frac: f64,
) -> Vec<f64> {
    let n = a.len().min(b.len());
    if n == 0 {
        return vec![f64::NAN; grid.len()];
    }
    let mut pre_re = Vec::with_capacity(n + 1);
    let mut pre_im = Vec::with_capacity(n + 1);
    let mut pre_pa = Vec::with_capacity(n + 1);
    let mut pre_pb = Vec::with_capacity(n + 1);
    pre_re.push(0.0);
    pre_im.push(0.0);
    pre_pa.push(0.0);
    pre_pb.push(0.0);
    let (mut sr, mut si, mut spa, mut spb) = (0.0, 0.0, 0.0, 0.0);
    for k in 0..n {
        let x = a[k] * b[k].conj();
        sr += x.re;
        si += x.im;
        spa += a[k].norm_sqr();
        spb += b[k].norm_sqr();
        pre_re.push(sr);
        pre_im.push(si);
        pre_pa.push(spa);
        pre_pb.push(spb);
    }
    let half = if frac.is_finite() && frac > 0.0 { Some(2f64.powf(1.0 / (2.0 * frac))) } else { None };
    let last = n - 1;
    grid.iter()
        .map(|&f| {
            let (i0, i1) = match half {
                Some(h) => {
                    let a = (((f / h) / df).ceil() as usize).saturating_sub(lo_bin).min(last);
                    let b = (((f * h) / df).floor() as usize).saturating_sub(lo_bin).min(last).max(a);
                    (a, b)
                }
                None => {
                    let idx = ((f / df).round().max(0.0) as usize).saturating_sub(lo_bin).min(last);
                    (idx, idx)
                }
            };
            let pa = pre_pa[i1 + 1] - pre_pa[i0];
            let pb = pre_pb[i1 + 1] - pre_pb[i0];
            let max_p = pa.max(pb);
            if max_p <= 1e-28 || pa < max_p * PHASE_RELEVANCE_POWER_RATIO || pb < max_p * PHASE_RELEVANCE_POWER_RATIO {
                return f64::NAN;
            }
            let re = pre_re[i1 + 1] - pre_re[i0];
            let im = pre_im[i1 + 1] - pre_im[i0];
            if re * re + im * im <= 1e-36 {
                f64::NAN
            } else {
                im.atan2(re).to_degrees()
            }
        })
        .collect()
}

pub fn disambiguate_labels(raw: &[(String, String, bool)]) -> Vec<(String, String)> {
    let sub_count = raw.iter().filter(|(_, _, is_sub)| *is_sub).count();
    let mut sub_idx = 0usize;
    let mut out = Vec::with_capacity(raw.len());
    for (label, short, is_sub) in raw {
        if *is_sub && sub_count > 1 {
            sub_idx += 1;
            out.push((format!("Sub {sub_idx}"), format!("Sub {sub_idx}")));
        } else {
            out.push((label.clone(), short.clone()));
        }
    }
    out
}

#[cfg(test)]
#[path = "bass_breakdown_tests.rs"]
mod tests;
