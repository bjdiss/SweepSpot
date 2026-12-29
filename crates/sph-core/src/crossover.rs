//! Recommended subwoofer/mains crossover calculation.
//!
//! Evaluates standard crossover frequencies on raw (full-range) multi-speaker measurements by
//! running the exact same coherent bass assessment ([`crate::assess::assess`]) at each candidate
//! frequency, combined with acoustic guardrails:
//!
//! - **Mains low-end roll-off**: crossing below ~1.25× the mains' −6 dB extension stacks the
//!   speakers' natural roll-off onto the LR4 filter and risks over-excursion.
//! - **Subwoofer upper limit**: crossing near or above where the sub rolls off leaves a hole or
//!   excess upper-bass strain.
//! - **Localization**: above ~90–100 Hz a single off-center subwoofer becomes progressively
//!   localizable, so higher crossovers must earn a real bass improvement to win.
//! - **Mains bass distortion**: when harmonic distortion measurements from the log sweep show
//!   high THD in the bass, crossing above that band relieves the mains.
//! - **Crossover summation**: penalises crossovers where mains and sub still cancel around `fc`
//!   even after delay/polarity optimisation.

#[path = "crossover_text.rs"]
mod text;

use crate::assess::{assess, bass_members, AssessOptions, TakeInput};
use crate::insights::{bass_grid, correlation};
use crate::response::band_mean_db;
use crate::sub_config::CrossoverFilterMode;
use crate::sum::{median, Alignment};
use std::collections::BTreeMap;

/// Standard receiver / DSP crossover candidates, Hz.
pub const DEFAULT_CANDIDATES_HZ: [f64; 7] = [50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 120.0];

const MAINS_FLOOR_FACTOR: f64 = 1.25;
const SUB_CEILING_DIVISOR: f64 = 1.15;

/// Margin (points) within which the user's current crossover is considered practically tied
/// with the recommended one (provided the current crossover has no physical caution).
pub const NEAR_TIE_PTS: f64 = 1.0;

/// Specific physical caution that applies to a candidate crossover frequency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossoverCaution {
    BelowMainsRollOff,
    AboveSubLimit,
    MainsBassDistortion,
    LocalizationRisk,
    PoorSummation,
}

impl CrossoverCaution {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::BelowMainsRollOff => "Low",
            Self::AboveSubLimit => "Sub limit",
            Self::MainsBassDistortion => "THD",
            Self::LocalizationRisk => "High",
            Self::PoorSummation => "Cancel",
        }
    }
}

/// Evaluation of one candidate crossover frequency.
#[derive(Clone, Debug)]
pub struct CrossoverCandidate {
    pub freq_hz: f64,
    pub assess_score: f64,
    pub rank_score: f64,
    pub roughness_db: f64,
    pub consistency_db: Option<f64>,
    pub ringing_ms: Option<f64>,
    pub summation_db: Option<f64>,
    pub alignment: Option<Alignment>,
    pub penalty_pts: f64,
    pub cautions: Vec<CrossoverCaution>,
    pub caution_detail: Option<String>,
}

/// Elevated bass harmonic distortion found on the reference main speaker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BassThdAlert {
    pub freq_hz: f64,
    pub percent: f64,
}

/// Complete crossover recommendation for a measured position.
#[derive(Clone, Debug)]
pub struct CrossoverRecommendation {
    pub recommended_hz: f64,
    pub recommended_index: usize,
    pub current_index: Option<usize>,
    pub current_is_good: bool,
    pub mains_extension_hz: f64,
    pub mains_safe_floor_hz: f64,
    pub sub_upper_hz: f64,
    pub sub_safe_ceiling_hz: f64,
    pub mains_thd_alert: Option<BassThdAlert>,
    pub bass_management_suspected: bool,
    pub sub_count: usize,
    pub candidates: Vec<CrossoverCandidate>,
    pub capability_line: String,
    pub summary: String,
    pub warning: Option<String>,
}

impl CrossoverRecommendation {
    pub fn recommended(&self) -> &CrossoverCandidate {
        &self.candidates[self.recommended_index]
    }

    pub fn current(&self) -> Option<&CrossoverCandidate> {
        self.current_index.and_then(|i| self.candidates.get(i))
    }
}

/// Evaluate `candidates` (Hz) for a measured position and return a ranked crossover recommendation.
pub fn recommend_crossover(
    takes: &[TakeInput],
    opts: &AssessOptions,
    candidates_hz: &[f64],
) -> Option<CrossoverRecommendation> {
    if takes.is_empty() || candidates_hz.is_empty() {
        return None;
    }
    let active_fc = opts.crossover_hz?;

    let (mains, subs) = bass_members(takes[0].report);
    if mains.is_empty() || subs.is_empty() {
        return None;
    }

    let mut sorted_freqs: Vec<f64> =
        candidates_hz.iter().copied().filter(|f| f.is_finite() && *f >= 30.0 && *f <= 200.0).collect();
    sorted_freqs.sort_by(f64::total_cmp);
    sorted_freqs.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    if sorted_freqs.is_empty() {
        return None;
    }

    let bgrid = bass_grid();
    let mains_bass = average_channel_bass(takes, &mains);
    let subs_bass = average_channel_bass(takes, &subs);

    let mains_ext = mains_bass.as_deref().map_or(40.0, |db| low_extension_hz(&bgrid, db));
    let mains_safe_floor_hz = (mains_ext * MAINS_FLOOR_FACTOR).clamp(35.0, 140.0);

    let sub_upper = subs_bass.as_deref().map_or(250.0, |db| high_extension_hz(&bgrid, db));
    let sub_safe_ceiling_hz = (sub_upper / SUB_CEILING_DIVISOR).clamp(60.0, 220.0);

    let thd_points = averaged_bass_thd(takes, &mains);
    let mains_thd_alert =
        thd_points.iter().filter(|t| t.percent >= 5.0).max_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz)).copied();

    let bass_management_suspected = detect_bass_management(takes, &mains, &subs);
    let sub_loc_scale = if subs.len() >= 2 { 0.5 } else { 1.0 };
    let hpf_mains = opts.crossover_mode == CrossoverFilterMode::Lr24Both;

    let mut candidates = Vec::with_capacity(sorted_freqs.len());
    for &fc in &sorted_freqs {
        let mut cand_opts = opts.clone();
        cand_opts.crossover_hz = Some(fc);
        cand_opts.auto_crossover = false;
        let a = assess(takes, &cand_opts);
        let Some(sv) = a.system else {
            continue;
        };

        let mut penalty = 0.0;
        let mut cautions = Vec::new();
        let mut reasons = Vec::new();

        if hpf_mains && fc < mains_safe_floor_hz - 0.5 {
            let oct = (mains_safe_floor_hz / fc).log2().max(0.0);
            penalty += 18.0 * oct.powf(1.2);
            cautions.push(CrossoverCaution::BelowMainsRollOff);
            reasons
                .push(format!("below mains' safe floor (~{mains_safe_floor_hz:.0} Hz; mains reach {mains_ext:.0} Hz)"));
        }

        if fc > sub_safe_ceiling_hz + 0.5 {
            let oct = (fc / sub_safe_ceiling_hz).log2().max(0.0);
            penalty += 16.0 * oct.powf(1.2);
            cautions.push(CrossoverCaution::AboveSubLimit);
            reasons.push(format!("near subwoofer's upper roll-off ({sub_upper:.0} Hz)"));
        }

        if hpf_mains {
            let mut worst_thd_pen = 0.0_f64;
            let mut worst_thd_pt: Option<BassThdAlert> = None;
            for &tp in &thd_points {
                if tp.percent >= 5.0 && fc < tp.freq_hz * 1.25 {
                    let oct = (tp.freq_hz * 1.25 / fc).log2().max(0.0);
                    let severity = ((tp.percent - 4.0) / 8.0).clamp(0.0, 1.5);
                    let p = 5.0 * severity * oct.min(1.0);
                    if p > worst_thd_pen {
                        worst_thd_pen = p;
                        worst_thd_pt = Some(tp);
                    }
                }
            }
            if let Some(tp) = worst_thd_pt {
                if worst_thd_pen > 0.25 {
                    penalty += worst_thd_pen;
                    cautions.push(CrossoverCaution::MainsBassDistortion);
                    reasons.push(format!("mains show {:.0} % THD at {:.0} Hz", tp.percent, tp.freq_hz));
                }
            }
        }

        if fc > 90.0 {
            let norm = ((fc - 90.0) / 30.0).clamp(0.0, 1.5);
            penalty += sub_loc_scale * norm.powf(1.3) * 1.8;
            if fc > 100.0 && subs.len() == 1 {
                cautions.push(CrossoverCaution::LocalizationRisk);
                reasons.push("above 100 Hz a single subwoofer can become localizable".to_string());
            }
        }

        let summation_db = sv.alignment.as_ref().map(|al| al.efficiency_after_db);
        let eff_bonus = match summation_db {
            Some(eff) if eff < 0.0 => {
                penalty += (-eff).min(4.0) * 1.2;
                if eff <= -1.5 {
                    cautions.push(CrossoverCaution::PoorSummation);
                    reasons.push(format!("mains and sub partially cancel around {fc:.0} Hz ({eff:+.1} dB)"));
                }
                0.0
            }
            Some(eff) => eff.min(3.0) * 0.25,
            None => 0.0,
        };

        let flat_tiebreak = (1.5 - sv.roughness_db).max(0.0) * 1.0;
        let rank_score = a.score - penalty + eff_bonus + flat_tiebreak;
        let caution_detail = (!reasons.is_empty()).then(|| reasons.join("; "));

        candidates.push(CrossoverCandidate {
            freq_hz: fc,
            assess_score: a.score,
            rank_score,
            roughness_db: sv.roughness_db,
            consistency_db: sv.consistency_db,
            ringing_ms: sv.ringing.map(|r| r.decay_ms),
            summation_db,
            alignment: sv.alignment,
            penalty_pts: penalty,
            cautions,
            caution_detail,
        });
    }

    if candidates.is_empty() {
        return None;
    }

    let recommended_index = candidates
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            let diff = a.rank_score - b.rank_score;
            if diff.abs() > 1e-6 {
                a.rank_score.total_cmp(&b.rank_score)
            } else {
                (b.freq_hz - 80.0).abs().total_cmp(&(a.freq_hz - 80.0).abs())
            }
        })?
        .0;

    let current_index = candidates.iter().position(|c| (c.freq_hz - active_fc).abs() < 0.5);
    let best = &candidates[recommended_index];
    let current = current_index.and_then(|i| candidates.get(i));

    let current_is_good = match current {
        Some(_) if current_index == Some(recommended_index) => true,
        Some(cur) => {
            let no_hard_caution = !cur.cautions.iter().any(|c| {
                matches!(
                    c,
                    CrossoverCaution::BelowMainsRollOff
                        | CrossoverCaution::AboveSubLimit
                        | CrossoverCaution::MainsBassDistortion
                        | CrossoverCaution::PoorSummation
                )
            });
            no_hard_caution && (best.rank_score - cur.rank_score) < NEAR_TIE_PTS
        }
        None => false,
    };

    let sub_cap = if sub_upper >= 200.0 {
        "sub clean past 200 Hz".to_string()
    } else {
        format!("sub rolls off around {sub_upper:.0} Hz")
    };
    let capability_line =
        format!("Mains reach {mains_ext:.0} Hz (−6 dB, safe floor ~{mains_safe_floor_hz:.0} Hz) · {sub_cap}.");

    let summary = text::build_summary(
        best,
        current,
        current_index == Some(recommended_index),
        current_is_good,
        mains_ext,
        mains_safe_floor_hz,
        sub_upper,
    );
    let warning = text::build_warning(bass_management_suspected, mains_thd_alert, best);

    Some(CrossoverRecommendation {
        recommended_hz: best.freq_hz,
        recommended_index,
        current_index,
        current_is_good,
        mains_extension_hz: mains_ext,
        mains_safe_floor_hz,
        sub_upper_hz: sub_upper,
        sub_safe_ceiling_hz,
        mains_thd_alert,
        bass_management_suspected,
        sub_count: subs.len(),
        candidates,
        capability_line,
        summary,
        warning,
    })
}

fn average_channel_bass(takes: &[TakeInput], channels: &[usize]) -> Option<Vec<f64>> {
    let mut by_point: BTreeMap<usize, Vec<&Vec<f64>>> = BTreeMap::new();
    for t in takes {
        for &ch in channels {
            if let Some(sp) = t.report.speaker(ch) {
                if !sp.bass_db.is_empty() {
                    by_point.entry(t.point).or_default().push(&sp.bass_db);
                }
            }
        }
    }
    if by_point.is_empty() {
        return None;
    }
    let point_curves: Vec<Vec<f64>> = by_point.values().map(|v| power_avg(v)).collect();
    let refs: Vec<&Vec<f64>> = point_curves.iter().collect();
    Some(power_avg(&refs))
}

fn power_avg(curves: &[&Vec<f64>]) -> Vec<f64> {
    let len = curves[0].len();
    let n = curves.len().max(1) as f64;
    (0..len)
        .map(|i| {
            let p: f64 = curves.iter().map(|c| 10f64.powf(c[i] / 10.0)).sum::<f64>() / n;
            10.0 * p.max(1e-30).log10()
        })
        .collect()
}

fn low_extension_hz(grid: &[f64], db: &[f64]) -> f64 {
    let n = grid.len().min(db.len());
    let (grid, db) = (&grid[..n], &db[..n]);
    let ref_vals: Vec<f64> =
        grid.iter().zip(db).filter(|(f, _)| (120.0..=300.0).contains(*f)).map(|(_, y)| *y).collect();
    let reference = if !ref_vals.is_empty() { median(ref_vals) } else { median(db.to_vec()) };
    let thr = reference - 6.0;
    let oct3 = 2f64.powf(1.0 / 3.0);
    let mut last_below = None;
    let mut last_in_band = None;
    for i in 0..n {
        if grid[i] > 250.0 {
            break;
        }
        let y = db[i];
        if !y.is_finite() {
            continue;
        }
        last_in_band = Some(grid[i]);
        if y < thr {
            last_below = Some(grid[i]);
            continue;
        }
        let hi = (grid[i] * oct3).min(250.0);
        let mut p_sum = 0.0;
        let mut p_cnt = 0usize;
        for j in i..n {
            if grid[j] > hi {
                break;
            }
            if db[j].is_finite() {
                p_sum += 10f64.powf((db[j] - thr) / 10.0);
                p_cnt += 1;
            }
        }
        if p_cnt > 0 && p_sum / p_cnt as f64 >= 1.0 {
            return last_below.unwrap_or_else(|| grid.first().copied().unwrap_or(20.0));
        }
        last_below = Some(grid[i]);
    }
    last_in_band.unwrap_or_else(|| grid.first().copied().unwrap_or(20.0))
}

fn high_extension_hz(grid: &[f64], db: &[f64]) -> f64 {
    let n = grid.len().min(db.len());
    let (grid, db) = (&grid[..n], &db[..n]);
    let ref_vals: Vec<f64> = grid.iter().zip(db).filter(|(f, _)| (40.0..=80.0).contains(*f)).map(|(_, y)| *y).collect();
    if ref_vals.is_empty() {
        return 250.0;
    }
    let reference = median(ref_vals);
    let thr = reference - 6.0;
    let end = grid.iter().rposition(|&f| f <= 250.0).map_or(n, |i| i + 1);
    if end == 0 {
        return 250.0;
    }
    let oct3 = 2f64.powf(1.0 / 3.0);
    let mut last_below = None;
    let mut first_in_band = None;
    for i in (0..end).rev() {
        if grid[i] < 70.0 {
            break;
        }
        let y = db[i];
        if !y.is_finite() {
            continue;
        }
        first_in_band = Some(grid[i]);
        if y < thr {
            last_below = Some(grid[i]);
            continue;
        }
        let lo = (grid[i] / oct3).max(40.0);
        let mut p_sum = 0.0;
        let mut p_cnt = 0usize;
        for j in (0..=i).rev() {
            if grid[j] < lo {
                break;
            }
            if db[j].is_finite() {
                p_sum += 10f64.powf((db[j] - thr) / 10.0);
                p_cnt += 1;
            }
        }
        if p_cnt > 0 && p_sum / p_cnt as f64 >= 1.0 {
            return last_below.unwrap_or(250.0);
        }
        last_below = Some(grid[i]);
    }
    first_in_band.unwrap_or(250.0)
}

fn averaged_bass_thd(takes: &[TakeInput], mains: &[usize]) -> Vec<BassThdAlert> {
    let mut accum: BTreeMap<u32, (f64, usize)> = BTreeMap::new();
    for t in takes {
        // `Measurement.thd` is captured on `reference_channel` only; never attribute
        // subwoofer distortion to the main speakers when a sub was used as the reference.
        if !mains.contains(&t.measurement.reference_channel) {
            continue;
        }
        for p in &t.measurement.thd {
            if p.freq_hz <= 100.5 && !p.noise_limited && p.percent.is_finite() {
                let key = (p.freq_hz * 10.0).round() as u32;
                let e = accum.entry(key).or_insert((0.0, 0));
                e.0 += p.percent;
                e.1 += 1;
            }
        }
    }
    accum.into_iter().map(|(k, (sum, n))| BassThdAlert { freq_hz: k as f64 / 10.0, percent: sum / n as f64 }).collect()
}

fn detect_bass_management(takes: &[TakeInput], mains: &[usize], subs: &[usize]) -> bool {
    let g = bass_grid();
    let detrended_deep = |bass_db: &[f64]| -> Vec<f64> {
        let pts: Vec<(f64, f64)> =
            g.iter().copied().zip(bass_db.iter().copied()).filter(|(f, _)| (25.0..=70.0).contains(f)).collect();
        if pts.len() < 3 {
            return Vec::new();
        }
        let xs: Vec<f64> = pts.iter().map(|(f, _)| f.log2()).collect();
        let ys: Vec<f64> = pts.iter().map(|(_, y)| *y).collect();
        let n = xs.len() as f64;
        let mx = xs.iter().sum::<f64>() / n;
        let my = ys.iter().sum::<f64>() / n;
        let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
        let sxy: f64 = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum();
        let b = if sxx > 0.0 { sxy / sxx } else { 0.0 };
        let a = my - b * mx;
        xs.iter().zip(&ys).map(|(x, y)| y - (a + b * x)).collect()
    };

    for t in takes {
        for &sch in subs {
            let Some(sub) = t.report.speaker(sch) else { continue };
            let ds = detrended_deep(&sub.bass_db);
            for &mch in mains {
                let Some(main) = t.report.speaker(mch) else { continue };
                let dm = detrended_deep(&main.bass_db);
                let corr = correlation(&ds, &dm);
                let main_deep = band_mean_db(&g, &main.bass_db, 28.0, 45.0).unwrap_or(-200.0);
                let rel = main_deep - main.level_abs_db;
                if corr > 0.93 && rel > -8.0 {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
#[path = "crossover_tests.rs"]
mod tests;
