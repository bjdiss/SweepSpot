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

use crate::assess::{bass_members, extension_hz, AssessOptions, TakeInput, BASS_TOP_HZ};
use crate::calibration::Calibration;
use crate::channels::Role;
use crate::insights::bass_grid;
use crate::preference::TargetCurve;
use crate::response::Spectrum;
use crate::score::{bass_low_edge_hz, bass_roughness, EqPlan};
use crate::sum::{align_subs, Alignment, MemberCfg, Prepared, Xover};
use rustfft::num_complex::Complex64;
use std::collections::BTreeMap;
use std::f64::consts::PI;

/// Live user adjustments applied to one component on top of its baseline settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComponentOverride {
    /// Whether this component is included in the active coherent sum.
    pub enabled: bool,
    /// Relative gain trim in dB (−12..+12 typical).
    pub gain_db: f64,
    /// Relative delay shift in ms (positive = delayed/later).
    pub delay_ms: f64,
    /// Flip polarity relative to the baseline setting.
    pub invert: bool,
}

impl Default for ComponentOverride {
    fn default() -> Self {
        Self { enabled: true, gain_db: 0.0, delay_ms: 0.0, invert: false }
    }
}

impl ComponentOverride {
    /// True when the user has not muted or tweaked this component away from its baseline.
    pub fn is_default(&self) -> bool {
        self.enabled && self.gain_db.abs() < 1e-6 && self.delay_ms.abs() < 1e-6 && !self.invert
    }

    /// Complex multiplier applied at frequency `f` (Hz) for gain, polarity and delay.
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
    /// Including this component reduces bass roughness (smoother overall).
    Helps,
    /// Negligible net effect on bass roughness and no major cancellation.
    Neutral,
    /// Including this component increases roughness or causes a significant cancellation dip.
    Hurts,
    /// Only active component (cannot be compared against a rest-of-system sum).
    Solo,
    /// Currently muted by the user.
    Muted,
}

/// One speaker/subwoofer's contribution and leave-one-out impact in a [`BassBreakdown`].
#[derive(Clone, Debug)]
pub struct BassComponent {
    /// Channel index (Measured) or speaker index (Room Planner).
    pub id: usize,
    /// Human-readable label, e.g. `"Left tower"`, `"Sub 1"`, `"Sub 2"`.
    pub label: String,
    /// Compact label for legends/chips, e.g. `"L"`, `"R"`, `"Sub 1"`.
    pub short_label: String,
    pub is_sub: bool,
    pub enabled: bool,
    pub overrides: ComponentOverride,
    /// Effective baseline delay/gain/polarity (e.g. from subwoofer alignment) for display.
    pub base_delay_ms: f64,
    pub base_gain_db: f64,
    pub base_invert: bool,
    /// This component's own post-crossover, post-override response on `grid` (dB).
    pub curve_db: Vec<f64>,
    /// Coherent sum of all *other* enabled components (or of `active ∪ {this}` when muted), dB.
    pub compare_sum_db: Vec<f64>,
    /// Per-frequency impact of this component on the sum, dB:
    /// - when enabled: `coherent_sum_db − without_this_db`
    /// - when muted: `with_this_db − coherent_sum_db` (what enabling it would do)
    ///
    /// Empty / NaN if no other components are enabled.
    pub impact_db: Vec<f64>,
    /// Relative phase (degrees, −180..+180) between this component and the rest of the enabled
    /// system at the primary listening seat. `NaN` where either signal is negligible (>30 dB below
    /// the other) or no other components are enabled.
    pub phase_vs_rest_deg: Vec<f64>,
    /// Change in bass roughness (dB) caused by including this component:
    /// negative = makes bass smoother (helps), positive = makes bass rougher (hurts).
    pub roughness_delta_db: Option<f64>,
    /// Deepest cancellation caused by adding this component inside `band`: `(freq_hz, delta_db < 0)`.
    pub worst_cancel: Option<(f64, f64)>,
    /// Strongest reinforcement from adding this component inside `band`: `(freq_hz, delta_db > 0)`.
    pub best_boost: Option<(f64, f64)>,
    pub verdict: ImpactVerdict,
}

/// Complete component-by-component bass breakdown ready for plotting and inspection.
#[derive(Clone, Debug)]
pub struct BassBreakdown {
    pub source_label: String,
    pub grid: Vec<f64>,
    /// Evaluation band (Hz) used for smoothness & cancellation metrics.
    pub band: (f64, f64),
    /// Active crossover frequency (Hz), if a virtual LR4 crossover is applied.
    pub crossover_hz: Option<f64>,
    /// Number of currently enabled components.
    pub active_count: usize,
    /// True when any component is muted or adjusted away from baseline.
    pub has_overrides: bool,
    /// Coherent sum of all enabled components (area power-averaged), dB. `NaN` if none enabled.
    pub coherent_sum_db: Vec<f64>,
    /// Incoherent power sum of all enabled components (zero-interference reference), dB.
    pub power_sum_db: Vec<f64>,
    /// `coherent_sum_db − power_sum_db` (dB): positive = in-phase boost, negative = cancellation.
    pub interference_db: Vec<f64>,
    /// Baseline coherent sum (all enabled, zero overrides) for A/B reference when tweaked.
    pub baseline_sum_db: Vec<f64>,
    /// Min/max across listening/mic points for the active coherent sum (only with ≥ 2 points).
    pub spread_db: Option<(Vec<f64>, Vec<f64>)>,
    /// Preference target curve aligned to the baseline sum, if available.
    pub target_db: Option<Vec<f64>>,
    /// Smoothness (roughness, dB) of the active coherent sum in `band`.
    pub roughness_db: f64,
    /// Smoothness (roughness, dB) of the unedited baseline sum in `band`.
    pub baseline_roughness_db: f64,
    /// Mean `coherent − power` in `band` (dB).
    pub mean_interference_db: f64,
    /// Worst destructive cancellation (`coherent − power` minimum ≤ −2 dB) in `band`.
    pub worst_cancellation: Option<(f64, f64)>,
    pub components: Vec<BassComponent>,
    /// Informational warning (e.g. single-pass shared 2.1 subwoofer).
    pub note: Option<String>,
}

/// Threshold (dB) below which a component's roughness improvement counts as clearly helping.
pub const VERDICT_DELTA_DB: f64 = 0.25;
/// Cancellation depth (dB) severe enough to flag a component as hurting even if overall RMS is flat.
pub const SEVERE_CANCEL_DB: f64 = -4.0;
/// Maximum amplitude ratio (30 dB => 1000× power) between a component and the rest of the system
/// for which relative phase is reported (outside this, phase is irrelevant to summation).
const PHASE_RELEVANCE_POWER_RATIO: f64 = 1e-3;

/// `(worst_cancel, best_boost, verdict)` summary returned by [`summarize_impact`].
pub type ImpactSummary = (Option<(f64, f64)>, Option<(f64, f64)>, ImpactVerdict);

/// Classify a component's impact into a verdict, and locate its worst cancellation / best boost
/// within `band`.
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

/// Summarize system-wide interference (`coherent − power`) inside `band`.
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

/// Smooth complex cross-spectrum `h_a * conj(h_b)` over 1/`frac` octave on `grid`, returning
/// relative phase in degrees (`-180..=180`), or `NaN` where either component is >30 dB below
/// the other.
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
    let half = 2f64.powf(1.0 / (2.0 * frac));
    let last = n - 1;
    grid.iter()
        .map(|&f| {
            let i0 = (((f / half) / df).ceil() as usize).saturating_sub(lo_bin).min(last);
            let i1 = (((f * half) / df).floor() as usize).saturating_sub(lo_bin).min(last).max(i0);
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

/// Disambiguate component labels when multiple channels share the same role (e.g. two subwoofers
/// become `"Sub 1"` and `"Sub 2"`).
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

// ------------------------------------------------------------------------------------------
// Measured-mode context (precomputed FFTs per take for <1 ms live tweaking)
// ------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PreparedTake {
    point: usize,
    prepared: Prepared,
    calibration: Option<Calibration>,
}

/// Precomputed per-take FFTs for a measured position so muting, soloing, or nudging gain/delay/
/// polarity/crossover re-evaluates in under a millisecond.
#[derive(Clone, Debug)]
pub struct MeasuredBassContext {
    source_label: String,
    channels: Vec<usize>,
    labels: Vec<(String, String)>,
    is_sub: Vec<bool>,
    has_mains: bool,
    has_subs: bool,
    takes: Vec<PreparedTake>,
    dgrid: Vec<f64>,
    bgrid: Vec<f64>,
    opts: AssessOptions,
    /// Precomputed sub alignment for the default crossover (reused unless crossover changes).
    default_alignment: Option<Alignment>,
    /// Cached alignment for the last custom crossover override.
    shared_sub_note: Option<String>,
}

impl MeasuredBassContext {
    /// Build a breakdown context for one measured position.
    /// Returns `None` if no bass-playing channels are present or FFT preparation fails.
    pub fn new(
        source_label: impl Into<String>,
        takes: &[TakeInput],
        opts: &AssessOptions,
        precomputed_alignment: Option<Alignment>,
    ) -> Option<Self> {
        let first = takes.first()?;
        let (mains, subs) = bass_members(first.report);
        let members: Vec<usize> = mains.iter().chain(&subs).copied().collect();
        if members.is_empty() {
            return None;
        }
        let prepared: Vec<PreparedTake> = takes
            .iter()
            .filter_map(|t| {
                Prepared::new(t.measurement, &members).map(|p| PreparedTake {
                    point: t.point,
                    prepared: p,
                    calibration: t.calibration.cloned(),
                })
            })
            .collect();
        if prepared.is_empty() {
            return None;
        }
        let raw_labels: Vec<(String, String, bool)> = members
            .iter()
            .map(|&ch| {
                if let Some(s) = first.report.speaker(ch) {
                    let short = match s.role {
                        Role::Other => {
                            s.label.split_once(" · ").map_or_else(|| s.label.clone(), |(a, _)| a.to_string())
                        }
                        r => r.short().to_string(),
                    };
                    let long = match s.role {
                        Role::Other => s.label.clone(),
                        r => r.name().to_string(),
                    };
                    (long, short, s.is_sub)
                } else {
                    (format!("Ch {}", ch + 1), format!("Ch {}", ch + 1), subs.contains(&ch))
                }
            })
            .collect();
        let labels = disambiguate_labels(&raw_labels);
        let is_sub: Vec<bool> = members.iter().map(|ch| subs.contains(ch)).collect();
        let dgrid: Vec<f64> = first.report.grid.iter().copied().filter(|f| *f <= 500.0).collect();
        let bgrid = bass_grid();

        let shared_sub_note = (opts.shared_sub && subs.is_empty()).then(|| {
            "Combined stereo-sub (1-pass) recording: the shared subwoofer is baked into Left and Right. \
             Switch Setup → Shared sub (2.1) to \u{201c}Separate (2 passes)\u{201d} to isolate the subwoofer as its own component."
                .to_string()
        });

        Some(Self {
            source_label: source_label.into(),
            channels: members,
            labels,
            is_sub,
            has_mains: !mains.is_empty(),
            has_subs: !subs.is_empty(),
            takes: prepared,
            dgrid,
            bgrid,
            opts: opts.clone(),
            default_alignment: precomputed_alignment,
            shared_sub_note,
        })
    }

    pub fn component_count(&self) -> usize {
        self.channels.len()
    }

    pub fn has_subs(&self) -> bool {
        self.has_subs
    }

    pub fn has_alignment(&self) -> bool {
        self.has_subs && self.has_mains && self.opts.align_subs
    }

    pub fn default_crossover_hz(&self) -> Option<f64> {
        self.opts.crossover_hz.filter(|_| self.has_subs)
    }

    /// Evaluate the breakdown with optional per-component overrides, alignment toggle, and
    /// crossover override (`None` = use position's default crossover, `Some(fc)` = override with `fc`).
    pub fn evaluate(
        &self,
        overrides: &[ComponentOverride],
        use_aligned: bool,
        crossover_override: Option<Option<f64>>,
    ) -> BassBreakdown {
        let n_comp = self.channels.len();
        let fc = crossover_override.unwrap_or(self.opts.crossover_hz).filter(|_| self.has_subs);
        let base_xover: Vec<MemberCfg> = (0..n_comp)
            .map(|k| {
                let xover = match (fc, self.is_sub[k]) {
                    (Some(f), true) => Xover::LowPass(f),
                    (Some(f), false) => Xover::HighPass(f),
                    (None, _) => Xover::None,
                };
                MemberCfg { xover, ..Default::default() }
            })
            .collect();

        // Baseline member settings (either aligned or as-measured).
        let base_cfg: Vec<MemberCfg> = if use_aligned && self.has_subs && self.has_mains {
            let matches_default_fc =
                crossover_override.is_none() || fc == self.opts.crossover_hz.filter(|_| self.has_subs);
            if matches_default_fc {
                if let Some(a) = &self.default_alignment {
                    a.cfg.clone()
                } else {
                    let align_fc = fc.or(self.opts.align_crossover_hz).unwrap_or(80.0);
                    let pts: Vec<&Prepared> = self.takes.iter().map(|t| &t.prepared).collect();
                    align_subs(&pts, &base_xover, &self.is_sub, align_fc, &self.opts.target)
                        .map_or_else(|| base_xover.clone(), |a| a.cfg)
                }
            } else {
                let align_fc = fc.or(self.opts.align_crossover_hz).unwrap_or(80.0);
                let pts: Vec<&Prepared> = self.takes.iter().map(|t| &t.prepared).collect();
                align_subs(&pts, &base_xover, &self.is_sub, align_fc, &self.opts.target)
                    .map_or_else(|| base_xover.clone(), |a| a.cfg)
            }
        } else {
            base_xover
        };

        let ovs: Vec<ComponentOverride> = (0..n_comp).map(|k| overrides.get(k).copied().unwrap_or_default()).collect();
        let active_count = ovs.iter().filter(|o| o.enabled).count();
        let has_overrides = ovs.iter().any(|o| !o.is_default());

        let eff_cfg: Vec<MemberCfg> = base_cfg
            .iter()
            .zip(&ovs)
            .map(|(b, o)| MemberCfg {
                gain_db: b.gain_db + o.gain_db,
                delay_ms: b.delay_ms + o.delay_ms,
                invert: b.invert ^ o.invert,
                xover: b.xover,
            })
            .collect();

        // Extract complex spectra over 15..600 Hz per take (fast: ~1000 bins).
        let f_lo_bin = 14.0;
        let f_hi_bin = 620.0;

        let smooth_power_on =
            |power: &[f64], lo: usize, df: f64, grid: &[f64], frac: f64, cal: Option<&Calibration>| -> Vec<f64> {
                let mut full = vec![0.0; lo + power.len()];
                full[lo..].copy_from_slice(power);
                Spectrum::from_power(full, df).smoothed_db(grid, frac, cal)
            };

        let mut base_d_by_pt: BTreeMap<usize, Vec<Vec<f64>>> = BTreeMap::new();
        let mut base_b_by_pt: BTreeMap<usize, Vec<Vec<f64>>> = BTreeMap::new();
        let mut act_d_by_pt: BTreeMap<usize, Vec<Vec<f64>>> = BTreeMap::new();
        let mut act_b_by_pt: BTreeMap<usize, Vec<Vec<f64>>> = BTreeMap::new();
        let mut pwr_d_all: Vec<Vec<f64>> = Vec::with_capacity(self.takes.len());
        let mut comp_d_by_pt: Vec<BTreeMap<usize, Vec<Vec<f64>>>> = vec![BTreeMap::new(); n_comp];
        let mut cmp_sum_d_by_pt: Vec<BTreeMap<usize, Vec<Vec<f64>>>> = vec![BTreeMap::new(); n_comp];
        let mut cmp_sum_b_by_pt: Vec<BTreeMap<usize, Vec<Vec<f64>>>> = vec![BTreeMap::new(); n_comp];

        // Primary seat (first point==0 take, or take 0) for relative phase.
        let seat_take_idx = self.takes.iter().position(|t| t.point == 0).unwrap_or(0);
        let mut phase_vs_rest: Vec<Vec<f64>> = vec![vec![f64::NAN; self.dgrid.len()]; n_comp];

        for (ti, t) in self.takes.iter().enumerate() {
            let p = &t.prepared;
            let df = p.df();
            let (lo, hi) = p.bin_range(f_lo_bin, f_hi_bin);
            let nbins = hi - lo + 1;
            let cal = t.calibration.as_ref();

            let base_specs = p.component_spectra(&base_cfg, lo, hi);
            let eff_specs = if has_overrides { p.component_spectra(&eff_cfg, lo, hi) } else { base_specs.clone() };

            // Baseline coherent sum (all components enabled, zero overrides).
            let mut base_sum = vec![Complex64::new(0.0, 0.0); nbins];
            for s in &base_specs {
                for b in 0..nbins {
                    base_sum[b] += s[b];
                }
            }
            let base_pow: Vec<f64> = base_sum.iter().map(|v| v.norm_sqr()).collect();
            base_d_by_pt.entry(t.point).or_default().push(smooth_power_on(
                &base_pow,
                lo,
                df,
                &self.dgrid,
                self.opts.display_smoothing,
                cal,
            ));
            base_b_by_pt.entry(t.point).or_default().push(smooth_power_on(&base_pow, lo, df, &self.bgrid, 6.0, cal));

            // Active coherent sum & incoherent power sum.
            let mut act_sum = vec![Complex64::new(0.0, 0.0); nbins];
            let mut inc_pow = vec![0.0; nbins];
            for (k, s) in eff_specs.iter().enumerate() {
                if ovs[k].enabled {
                    for b in 0..nbins {
                        act_sum[b] += s[b];
                        inc_pow[b] += s[b].norm_sqr();
                    }
                }
            }
            if active_count > 0 {
                let act_pow: Vec<f64> = act_sum.iter().map(|v| v.norm_sqr()).collect();
                act_d_by_pt.entry(t.point).or_default().push(smooth_power_on(
                    &act_pow,
                    lo,
                    df,
                    &self.dgrid,
                    self.opts.display_smoothing,
                    cal,
                ));
                act_b_by_pt.entry(t.point).or_default().push(smooth_power_on(&act_pow, lo, df, &self.bgrid, 6.0, cal));
                pwr_d_all.push(smooth_power_on(&inc_pow, lo, df, &self.dgrid, self.opts.display_smoothing, cal));
            }

            // Per-component curves, leave-one-out sums, and seat relative phase.
            for k in 0..n_comp {
                let c_pow: Vec<f64> = eff_specs[k].iter().map(|v| v.norm_sqr()).collect();
                comp_d_by_pt[k].entry(t.point).or_default().push(smooth_power_on(
                    &c_pow,
                    lo,
                    df,
                    &self.dgrid,
                    self.opts.display_smoothing,
                    cal,
                ));

                // Comparison sum:
                // - if enabled and active_count >= 2: sum without k (= act_sum - eff_specs[k])
                // - if muted and active_count >= 1: sum with k (= act_sum + eff_specs[k])
                let has_cmp = (ovs[k].enabled && active_count >= 2) || (!ovs[k].enabled && active_count >= 1);
                if has_cmp {
                    let mut cmp_spec = vec![Complex64::new(0.0, 0.0); nbins];
                    if ovs[k].enabled {
                        for b in 0..nbins {
                            cmp_spec[b] = act_sum[b] - eff_specs[k][b];
                        }
                    } else {
                        for b in 0..nbins {
                            cmp_spec[b] = act_sum[b] + eff_specs[k][b];
                        }
                    }
                    let cmp_pow: Vec<f64> = cmp_spec.iter().map(|v| v.norm_sqr()).collect();
                    cmp_sum_d_by_pt[k].entry(t.point).or_default().push(smooth_power_on(
                        &cmp_pow,
                        lo,
                        df,
                        &self.dgrid,
                        self.opts.display_smoothing,
                        cal,
                    ));
                    cmp_sum_b_by_pt[k].entry(t.point).or_default().push(smooth_power_on(
                        &cmp_pow,
                        lo,
                        df,
                        &self.bgrid,
                        6.0,
                        cal,
                    ));

                    if ti == seat_take_idx {
                        let rest_spec: &[Complex64] = if ovs[k].enabled { &cmp_spec } else { &act_sum };
                        phase_vs_rest[k] = smoothed_phase_diff_deg(
                            &eff_specs[k],
                            rest_spec,
                            lo,
                            df,
                            &self.dgrid,
                            self.opts.display_smoothing.min(12.0),
                        );
                    }
                }
            }
        }

        let avg_by_pt = |map: &BTreeMap<usize, Vec<Vec<f64>>>| -> (Vec<f64>, Vec<Vec<f64>>) {
            let pts: Vec<Vec<f64>> = map.values().map(|v| power_avg_slices(v)).collect();
            let area = power_avg_slices(&pts);
            (area, pts)
        };

        let (baseline_sum_db, _) = avg_by_pt(&base_d_by_pt);
        let (baseline_bass, _) = avg_by_pt(&base_b_by_pt);
        let extension = extension_hz(&self.bgrid, &baseline_bass);
        let band = (bass_low_edge_hz(extension), BASS_TOP_HZ);
        let baseline_roughness_db = roughness_in_band(&self.bgrid, &baseline_bass, band, self.opts.eq_plan);

        let (coherent_sum_db, spread_db, power_sum_db, interference_db, roughness_db) = if active_count > 0 {
            let (area_d, pts_d) = avg_by_pt(&act_d_by_pt);
            let (area_b, _) = avg_by_pt(&act_b_by_pt);
            let pwr_d = power_avg_slices(&pwr_d_all);
            let interf: Vec<f64> = area_d.iter().zip(&pwr_d).map(|(c, p)| c - p).collect();
            let spread = (pts_d.len() >= 2).then(|| {
                let lo =
                    (0..self.dgrid.len()).map(|i| pts_d.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min)).collect();
                let hi = (0..self.dgrid.len())
                    .map(|i| pts_d.iter().map(|c| c[i]).fold(f64::NEG_INFINITY, f64::max))
                    .collect();
                (lo, hi)
            });
            let rough = roughness_in_band(&self.bgrid, &area_b, band, self.opts.eq_plan);
            (area_d, spread, pwr_d, interf, rough)
        } else {
            let nans = vec![f64::NAN; self.dgrid.len()];
            (nans.clone(), None, nans.clone(), nans, 0.0)
        };

        let (mean_interference_db, worst_cancellation) =
            summarize_interference(&self.dgrid, &interference_db, (band.0, band.1.min(200.0)));

        // Target curve aligned to baseline sum in 150..400 Hz (same rule as plot::build_system).
        let target_db = Some(align_target_on_band(&self.dgrid, &baseline_sum_db, &self.opts.target, 150.0, 400.0));

        let mut components = Vec::with_capacity(n_comp);
        for k in 0..n_comp {
            let (curve_db, _) = avg_by_pt(&comp_d_by_pt[k]);
            let has_cmp = !cmp_sum_d_by_pt[k].is_empty();
            let (compare_sum_db, impact_db, roughness_delta_db) = if has_cmp {
                let (cmp_d, _) = avg_by_pt(&cmp_sum_d_by_pt[k]);
                let (cmp_b, _) = avg_by_pt(&cmp_sum_b_by_pt[k]);
                let cmp_rough = roughness_in_band(&self.bgrid, &cmp_b, band, self.opts.eq_plan);
                let impact: Vec<f64> = if ovs[k].enabled {
                    coherent_sum_db.iter().zip(&cmp_d).map(|(a, b)| a - b).collect()
                } else {
                    cmp_d.iter().zip(&coherent_sum_db).map(|(a, b)| a - b).collect()
                };
                let r_delta = if ovs[k].enabled { roughness_db - cmp_rough } else { cmp_rough - roughness_db };
                (cmp_d, impact, Some(r_delta))
            } else {
                let nans = vec![f64::NAN; self.dgrid.len()];
                (nans.clone(), nans, None)
            };

            let (worst_cancel, best_boost, verdict) =
                summarize_impact(&self.dgrid, &impact_db, band, ovs[k].enabled, active_count, roughness_delta_db);

            components.push(BassComponent {
                id: self.channels[k],
                label: self.labels[k].0.clone(),
                short_label: self.labels[k].1.clone(),
                is_sub: self.is_sub[k],
                enabled: ovs[k].enabled,
                overrides: ovs[k],
                base_delay_ms: base_cfg[k].delay_ms,
                base_gain_db: base_cfg[k].gain_db,
                base_invert: base_cfg[k].invert,
                curve_db,
                compare_sum_db,
                impact_db,
                phase_vs_rest_deg: phase_vs_rest[k].clone(),
                roughness_delta_db,
                worst_cancel,
                best_boost,
                verdict,
            });
        }

        BassBreakdown {
            source_label: self.source_label.clone(),
            grid: self.dgrid.clone(),
            band,
            crossover_hz: fc,
            active_count,
            has_overrides,
            coherent_sum_db,
            power_sum_db,
            interference_db,
            baseline_sum_db,
            spread_db,
            target_db,
            roughness_db,
            baseline_roughness_db,
            mean_interference_db,
            worst_cancellation,
            components,
            note: self.shared_sub_note.clone(),
        }
    }
}

fn power_avg_slices(curves: &[Vec<f64>]) -> Vec<f64> {
    if curves.is_empty() {
        return Vec::new();
    }
    let n = curves.len() as f64;
    let m = curves[0].len();
    (0..m)
        .map(|i| 10.0 * (curves.iter().map(|c| 10f64.powf(c[i] / 10.0)).sum::<f64>() / n).max(1e-30).log10())
        .collect()
}

fn roughness_in_band(grid: &[f64], db: &[f64], band: (f64, f64), eq: EqPlan) -> f64 {
    let mut g = Vec::new();
    let mut y = Vec::new();
    for (&f, &v) in grid.iter().zip(db) {
        if f >= band.0 && f <= band.1 && v.is_finite() {
            g.push(f);
            y.push(v);
        }
    }
    bass_roughness(&g, &y, eq)
}

fn align_target_on_band(grid: &[f64], ref_db: &[f64], target: &TargetCurve, lo: f64, hi: f64) -> Vec<f64> {
    let mut sum = 0.0;
    let mut n = 0usize;
    for (&f, &v) in grid.iter().zip(ref_db) {
        if f >= lo && f <= hi && v.is_finite() {
            sum += v - target.db_at(f);
            n += 1;
        }
    }
    let off = if n > 0 { sum / n as f64 } else { 0.0 };
    grid.iter().map(|&f| target.db_at(f) + off).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{Measurement, SpeakerCapture};
    use crate::insights::{build_report, ReportOptions};
    use crate::resample::fractional_impulse;

    fn make_capture(channel: usize, delay_samples: f64, gain: f64) -> SpeakerCapture {
        let mut ir = vec![0.0; 4800];
        fractional_impulse(&mut ir, 480.0 + delay_samples, 1.0, gain);
        SpeakerCapture {
            channel,
            ir,
            peak_in_ir: 480.0 + delay_samples,
            delay_s: delay_samples / 48_000.0,
            start_s: 0.0,
            peak_amplitude: gain.abs(),
            snr_db: 70.0,
        }
    }

    fn make_take(caps: Vec<SpeakerCapture>, roles: Vec<Role>) -> (Measurement, crate::insights::MeasurementReport) {
        let m = Measurement {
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
            input_peak_dbfs: -18.0,
        };
        let ro = ReportOptions { channel_count: roles.len(), roles, ..Default::default() };
        let rep = build_report(&m, None, &ro);
        (m, rep)
    }

    #[test]
    fn in_phase_two_speakers_add_3db_above_power_sum() {
        let (m, rep) =
            make_take(vec![make_capture(0, 0.0, 0.5), make_capture(1, 0.0, 0.5)], vec![Role::Left, Role::Right]);
        let ti = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
        let opts = AssessOptions { crossover_hz: None, align_subs: false, ..Default::default() };
        let ctx = MeasuredBassContext::new("Test", &[ti], &opts, None).unwrap();
        let bd = ctx.evaluate(&[], false, None);
        assert_eq!(bd.components.len(), 2);
        assert_eq!(bd.active_count, 2);
        // Identical coherent signals add +6 dB over one speaker, and +3.01 dB over power sum.
        for (&f, &interf) in bd.grid.iter().zip(&bd.interference_db) {
            if (30.0..=200.0).contains(&f) {
                assert!((interf - 3.01).abs() < 0.2, "at {f} Hz interference={interf}");
            }
        }
        // Impact of each speaker vs the other alone is +6.02 dB.
        for (&f, &imp) in bd.grid.iter().zip(&bd.components[0].impact_db) {
            if (30.0..=200.0).contains(&f) {
                assert!((imp - 6.02).abs() < 0.25, "at {f} Hz impact={imp}");
            }
        }
        // Relative phase is ~0 degrees.
        for (&f, &ph) in bd.grid.iter().zip(&bd.components[0].phase_vs_rest_deg) {
            if (30.0..=200.0).contains(&f) {
                assert!(ph.abs() < 2.0, "at {f} Hz phase={ph}");
            }
        }
    }

    #[test]
    fn inverted_sub_shows_cancellation_and_180_phase() {
        let (m, rep) = make_take(
            vec![
                make_capture(0, 0.0, 0.5),
                make_capture(1, 0.0, 0.5),
                make_capture(2, 0.0, 0.5),
                make_capture(3, 0.0, -0.5),
            ],
            vec![Role::Left, Role::Right, Role::Sub, Role::Sub],
        );
        let ti = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
        let opts = AssessOptions { crossover_hz: Some(80.0), align_subs: false, ..Default::default() };
        let ctx = MeasuredBassContext::new("2.2 Test", &[ti], &opts, None).unwrap();
        let bd = ctx.evaluate(&[], false, None);
        assert_eq!(bd.components.len(), 4);
        assert_eq!(bd.components[2].label, "Sub 1");
        assert_eq!(bd.components[3].label, "Sub 2");
        // Below crossover (e.g. 40 Hz), Sub 1 and Sub 2 are equal and opposite -> deep cancellation.
        let idx40 = bd.grid.iter().position(|&f| f >= 40.0).unwrap();
        assert!(bd.interference_db[idx40] < -15.0, "expected deep cancellation, got {}", bd.interference_db[idx40]);
        assert!(bd.components[3].phase_vs_rest_deg[idx40].abs() > 165.0);

        // Flipping Sub 2 polarity in overrides restores constructive summation!
        let ovs = vec![
            ComponentOverride::default(),
            ComponentOverride::default(),
            ComponentOverride::default(),
            ComponentOverride { invert: true, ..Default::default() },
        ];
        let fixed = ctx.evaluate(&ovs, false, None);
        assert!(fixed.has_overrides);
        assert!(
            fixed.interference_db[idx40] > 2.5,
            "after invert expected boost, got {}",
            fixed.interference_db[idx40]
        );
        assert!(fixed.components[3].phase_vs_rest_deg[idx40].abs() < 5.0);
    }

    #[test]
    fn muting_all_components_is_safe() {
        let (m, rep) =
            make_take(vec![make_capture(0, 0.0, 0.5), make_capture(1, 0.0, 0.5)], vec![Role::Left, Role::Right]);
        let ti = TakeInput { measurement: &m, report: &rep, calibration: None, point: 0 };
        let opts = AssessOptions::default();
        let ctx = MeasuredBassContext::new("Mute test", &[ti], &opts, None).unwrap();
        let ovs = vec![
            ComponentOverride { enabled: false, ..Default::default() },
            ComponentOverride { enabled: false, ..Default::default() },
        ];
        let bd = ctx.evaluate(&ovs, false, None);
        assert_eq!(bd.active_count, 0);
        assert!(bd.coherent_sum_db.iter().all(|v| v.is_nan()));
        assert_eq!(bd.components[0].verdict, ImpactVerdict::Muted);
    }
}
