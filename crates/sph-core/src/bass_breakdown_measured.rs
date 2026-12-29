//! Measured-mode context (precomputed FFTs per take for <1 ms live tweaking).

use super::{
    disambiguate_labels, smoothed_phase_diff_deg, summarize_impact, summarize_interference, BassBreakdown,
    BassComponent, ComponentOverride,
};
use crate::assess::{bass_members, extension_hz, AssessOptions, TakeInput, BASS_TOP_HZ};
use crate::calibration::Calibration;
use crate::channels::Role;
use crate::freq_limits::intersect_sweep_bands;
use crate::insights::bass_grid;
use crate::preference::TargetCurve;
use crate::response::Spectrum;
use crate::score::{bass_low_edge_hz, bass_roughness, EqPlan};
use crate::sub_config::{CrossoverFilterMode, SubTune};
use crate::sum::{align_subs_with_limits, Alignment, MemberCfg, Prepared, Xover};
use rustfft::num_complex::Complex64;
use std::collections::BTreeMap;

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
    sweep_band: Option<(f64, f64)>,
    default_alignment: Option<Alignment>,
    shared_sub_note: Option<String>,
}

impl MeasuredBassContext {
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

        let sweep_band = takes.iter().fold(None, |acc, t| intersect_sweep_bands(acc, t.measurement.sweep_band_hz));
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
            sweep_band,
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
        self.has_subs && self.has_mains
    }

    pub fn default_crossover_hz(&self) -> Option<f64> {
        self.opts.crossover_hz.filter(|_| self.has_subs)
    }

    pub fn evaluate(
        &self,
        overrides: &[ComponentOverride],
        use_aligned: bool,
        crossover_override: Option<Option<f64>>,
    ) -> BassBreakdown {
        self.evaluate_with_config(
            overrides,
            use_aligned,
            crossover_override,
            self.opts.crossover_mode,
            &self.opts.manual_subs,
        )
    }

    fn resolve_base_cfg(
        &self,
        fc: Option<f64>,
        use_aligned: bool,
        crossover_override: Option<Option<f64>>,
        crossover_mode: CrossoverFilterMode,
        manual_subs: &BTreeMap<usize, SubTune>,
    ) -> Vec<MemberCfg> {
        let n_comp = self.channels.len();
        let base_xover: Vec<MemberCfg> = (0..n_comp)
            .map(|k| {
                let xover = match (fc, self.is_sub[k], crossover_mode) {
                    (Some(f), true, _) => Xover::LowPass(f),
                    (Some(f), false, CrossoverFilterMode::Lr24Both) => Xover::HighPass(f),
                    (Some(_), false, CrossoverFilterMode::MainsFullRange) | (None, _, _) => Xover::None,
                };
                MemberCfg { xover, ..Default::default() }
            })
            .collect();

        if use_aligned && self.has_subs && self.has_mains {
            let matches_default = (crossover_override.is_none()
                || fc == self.opts.crossover_hz.filter(|_| self.has_subs))
                && crossover_mode == self.opts.crossover_mode;
            if matches_default {
                if let Some(a) = &self.default_alignment {
                    return a.cfg.clone();
                }
            }
            let align_fc = fc.or(self.opts.align_crossover_hz).unwrap_or(80.0);
            let pts: Vec<&Prepared> = self.takes.iter().map(|t| &t.prepared).collect();
            let cals: Vec<Option<&Calibration>> = self.takes.iter().map(|t| t.calibration.as_ref()).collect();
            return align_subs_with_limits(
                &pts,
                &cals,
                &base_xover,
                &self.is_sub,
                align_fc,
                &self.opts.target,
                self.opts.freq_limits,
                self.sweep_band,
            )
            .map_or(base_xover, |a| a.cfg);
        }

        let mut cfg = base_xover;
        for (k, &ch) in self.channels.iter().enumerate() {
            if self.is_sub[k] {
                if let Some(t) = manual_subs.get(&ch).map(|v| v.clamped()) {
                    cfg[k].delay_ms = t.delay_ms;
                    cfg[k].invert = t.invert;
                    cfg[k].phase_deg = t.phase_deg;
                    cfg[k].gain_db = t.gain_db;
                }
            }
        }
        cfg
    }

    #[allow(clippy::too_many_arguments)]
    fn build_components(
        &self,
        base_cfg: &[MemberCfg],
        ovs: &[ComponentOverride],
        active_count: usize,
        band: (f64, f64),
        coherent_sum_db: &[f64],
        roughness_db: f64,
        comp_d_by_pt: &[BTreeMap<usize, Vec<Vec<f64>>>],
        cmp_sum_d_by_pt: &[BTreeMap<usize, Vec<Vec<f64>>>],
        cmp_sum_b_by_pt: &[BTreeMap<usize, Vec<Vec<f64>>>],
        phase_vs_rest: &[Vec<f64>],
    ) -> Vec<BassComponent> {
        let n_comp = self.channels.len();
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
                    cmp_d.iter().zip(coherent_sum_db).map(|(a, b)| a - b).collect()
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
        components
    }

    pub fn evaluate_with_config(
        &self,
        overrides: &[ComponentOverride],
        use_aligned: bool,
        crossover_override: Option<Option<f64>>,
        crossover_mode: CrossoverFilterMode,
        manual_subs: &BTreeMap<usize, SubTune>,
    ) -> BassBreakdown {
        let n_comp = self.channels.len();
        let fc = crossover_override.unwrap_or(self.opts.crossover_hz).filter(|_| self.has_subs);
        let base_cfg = self.resolve_base_cfg(fc, use_aligned, crossover_override, crossover_mode, manual_subs);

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
                phase_deg: b.phase_deg,
                xover: b.xover,
            })
            .collect();

        let mut acc = TakeAccum::new(n_comp, self.dgrid.len());
        let seat_take_idx = self.takes.iter().position(|t| t.point == 0).unwrap_or(0);
        for (ti, t) in self.takes.iter().enumerate() {
            self.accumulate_take(
                t,
                ti == seat_take_idx,
                &base_cfg,
                &eff_cfg,
                &ovs,
                active_count,
                has_overrides,
                &mut acc,
            );
        }

        let (baseline_sum_db, _) = avg_by_pt(&acc.base_d);
        let (baseline_bass, _) = avg_by_pt(&acc.base_b);
        let extension = if self.has_mains {
            extension_hz(&self.bgrid, &baseline_bass)
        } else {
            crate::assess::extension_hz_from(&self.bgrid, &baseline_bass, 40.0, 100.0)
        };
        let auto_lo = bass_low_edge_hz(extension);
        let band = self
            .opts
            .freq_limits
            .resolve_bass_band(auto_lo, BASS_TOP_HZ, self.sweep_band)
            .unwrap_or((auto_lo, BASS_TOP_HZ));
        let baseline_roughness_db = roughness_in_band(&self.bgrid, &baseline_bass, band, self.opts.eq_plan);

        let (coherent_sum_db, spread_db, power_sum_db, interference_db, roughness_db) = if active_count > 0 {
            let (area_d, pts_d) = avg_by_pt(&acc.act_d);
            let (area_b, _) = avg_by_pt(&acc.act_b);
            let (pwr_d, _) = avg_by_pt(&acc.pwr_d);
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

        let target_db = Some(align_target_on_band(&self.dgrid, &baseline_sum_db, &self.opts.target, 150.0, 400.0));
        let components = self.build_components(
            &base_cfg,
            &ovs,
            active_count,
            band,
            &coherent_sum_db,
            roughness_db,
            &acc.comp_d,
            &acc.cmp_sum_d,
            &acc.cmp_sum_b,
            &acc.phase_vs_rest,
        );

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

    #[allow(clippy::too_many_arguments)]
    fn accumulate_take(
        &self,
        t: &PreparedTake,
        is_seat: bool,
        base_cfg: &[MemberCfg],
        eff_cfg: &[MemberCfg],
        ovs: &[ComponentOverride],
        active_count: usize,
        has_overrides: bool,
        acc: &mut TakeAccum,
    ) {
        let p = &t.prepared;
        let df = p.df();
        let (lo, hi) = p.bin_range(14.0, 620.0);
        let nbins = hi - lo + 1;
        let cal = t.calibration.as_ref();
        let base_specs = p.component_spectra(base_cfg, lo, hi);
        let eff_specs = if has_overrides { p.component_spectra(eff_cfg, lo, hi) } else { base_specs.clone() };

        let mut base_sum = vec![Complex64::new(0.0, 0.0); nbins];
        for s in &base_specs {
            for b in 0..nbins {
                base_sum[b] += s[b];
            }
        }
        let base_pow: Vec<f64> = base_sum.iter().map(|v| v.norm_sqr()).collect();
        acc.base_d.entry(t.point).or_default().push(smooth_power_on(
            &base_pow,
            lo,
            df,
            &self.dgrid,
            self.opts.display_smoothing,
            cal,
        ));
        acc.base_b.entry(t.point).or_default().push(smooth_power_on(&base_pow, lo, df, &self.bgrid, 6.0, cal));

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
            acc.act_d.entry(t.point).or_default().push(smooth_power_on(
                &act_pow,
                lo,
                df,
                &self.dgrid,
                self.opts.display_smoothing,
                cal,
            ));
            acc.act_b.entry(t.point).or_default().push(smooth_power_on(&act_pow, lo, df, &self.bgrid, 6.0, cal));
            acc.pwr_d.entry(t.point).or_default().push(smooth_power_on(
                &inc_pow,
                lo,
                df,
                &self.dgrid,
                self.opts.display_smoothing,
                cal,
            ));
        }

        for k in 0..self.channels.len() {
            let c_pow: Vec<f64> = eff_specs[k].iter().map(|v| v.norm_sqr()).collect();
            acc.comp_d[k].entry(t.point).or_default().push(smooth_power_on(
                &c_pow,
                lo,
                df,
                &self.dgrid,
                self.opts.display_smoothing,
                cal,
            ));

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
                acc.cmp_sum_d[k].entry(t.point).or_default().push(smooth_power_on(
                    &cmp_pow,
                    lo,
                    df,
                    &self.dgrid,
                    self.opts.display_smoothing,
                    cal,
                ));
                acc.cmp_sum_b[k].entry(t.point).or_default().push(smooth_power_on(
                    &cmp_pow,
                    lo,
                    df,
                    &self.bgrid,
                    6.0,
                    cal,
                ));
                if is_seat {
                    let rest_spec: &[Complex64] = if ovs[k].enabled { &cmp_spec } else { &act_sum };
                    acc.phase_vs_rest[k] = smoothed_phase_diff_deg(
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
}

struct TakeAccum {
    base_d: BTreeMap<usize, Vec<Vec<f64>>>,
    base_b: BTreeMap<usize, Vec<Vec<f64>>>,
    act_d: BTreeMap<usize, Vec<Vec<f64>>>,
    act_b: BTreeMap<usize, Vec<Vec<f64>>>,
    pwr_d: BTreeMap<usize, Vec<Vec<f64>>>,
    comp_d: Vec<BTreeMap<usize, Vec<Vec<f64>>>>,
    cmp_sum_d: Vec<BTreeMap<usize, Vec<Vec<f64>>>>,
    cmp_sum_b: Vec<BTreeMap<usize, Vec<Vec<f64>>>>,
    phase_vs_rest: Vec<Vec<f64>>,
}

impl TakeAccum {
    fn new(n_comp: usize, dgrid_len: usize) -> Self {
        Self {
            base_d: BTreeMap::new(),
            base_b: BTreeMap::new(),
            act_d: BTreeMap::new(),
            act_b: BTreeMap::new(),
            pwr_d: BTreeMap::new(),
            comp_d: vec![BTreeMap::new(); n_comp],
            cmp_sum_d: vec![BTreeMap::new(); n_comp],
            cmp_sum_b: vec![BTreeMap::new(); n_comp],
            phase_vs_rest: vec![vec![f64::NAN; dgrid_len]; n_comp],
        }
    }
}

fn smooth_power_on(power: &[f64], lo: usize, df: f64, grid: &[f64], frac: f64, cal: Option<&Calibration>) -> Vec<f64> {
    let mut full = vec![0.0; lo + power.len()];
    full[lo..].copy_from_slice(power);
    Spectrum::from_power(full, df).smoothed_db(grid, frac, cal)
}

fn avg_by_pt(map: &BTreeMap<usize, Vec<Vec<f64>>>) -> (Vec<f64>, Vec<Vec<f64>>) {
    let pts: Vec<Vec<f64>> = map.values().map(|v| power_avg_slices(v)).collect();
    let area = power_avg_slices(&pts);
    (area, pts)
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
