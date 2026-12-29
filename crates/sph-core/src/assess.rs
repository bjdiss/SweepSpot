//! Position assessment: the score that decides which placement is best.
//!
//! A *position* is one arrangement of the speakers. It may have several *takes*: repeats at the
//! same mic point (to average out noise) and takes at other mic points around the seat (to judge
//! the listening area, not one spot in space). The assessment scores **the system as it will be
//! heard**:
//!
//! | component        | weight | measured on                                                          |
//! |------------------|-------:|----------------------------------------------------------------------|
//! | Bass smoothness  | 30 %   | coherent sum of the speakers that play the bass, area average, after the planned EQ; plus seat-to-seat consistency |
//! | Bass decay       | 15 %   | ringing of the summed response (room modes), same band as smoothness |
//! | Bass level       | 10 %   | summed bass vs your target's shelf, relative to the mains' midrange   |
//! | Reflections      | 15 %   | strongest reflection and early energy, each main speaker               |
//! | Tonal balance    | 15 %   | 300 Hz–12 kHz vs your target (toe-in, distance) and narrow-band peaks |
//! | Image            | 15 %   | symmetry of every mirror pair; stereo angle if known                 |
//!
//! Bass appears once, on the sum: the per-speaker bass of [`crate::insights`] is diagnostic only.
//! Parts that do not apply (no pair, no subwoofer) drop out and the rest are re-weighted.

#[path = "assess_system.rs"]
mod system;

pub use system::resmooth_system_view;

use crate::analysis::Measurement;
use crate::calibration::Calibration;
use crate::channels::Role;
use crate::freq_limits::{format_freq_hz, RatingFreqLimits};
use crate::groupdelay::Ringing;
use crate::insights::MeasurementReport;
use crate::preference::TargetCurve;
use crate::score::{angle_quality, ramp, roughness_quality, EqPlan};
use crate::sub_config::{CrossoverFilterMode, SubTune};
use crate::sum::{Alignment, SubSetting};
use std::collections::BTreeMap;

/// Component weights (sum to 1).
pub const W_BASS: f64 = 0.30;
pub const W_DECAY: f64 = 0.15;
pub const W_LEVEL: f64 = 0.10;
pub const W_REFLECTIONS: f64 = 0.15;
pub const W_TONAL: f64 = 0.15;
pub const W_IMAGE: f64 = 0.15;

/// Upper edge of the band where the coherent sum decides the bass, Hz.
pub const BASS_TOP_HZ: f64 = 250.0;

/// One mic point of a listening-area pattern, relative to the main seat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MicPoint {
    pub index: usize,
    /// To the right (seen from the seat, facing the speakers), m.
    pub dx_m: f64,
    /// Toward the back of the room (away from the speakers), m.
    pub dy_m: f64,
    pub label: &'static str,
}

/// Mic points for a listening area of `count` points (1, 3 or 5) `spacing` apart.
pub fn mic_pattern(count: usize, spacing_m: f64) -> Vec<MicPoint> {
    let s = spacing_m;
    let all = [
        MicPoint { index: 0, dx_m: 0.0, dy_m: 0.0, label: "the seat (centre)" },
        MicPoint { index: 1, dx_m: -s, dy_m: 0.0, label: "left of the seat" },
        MicPoint { index: 2, dx_m: s, dy_m: 0.0, label: "right of the seat" },
        MicPoint { index: 3, dx_m: 0.0, dy_m: -s, label: "in front of the seat" },
        MicPoint { index: 4, dx_m: 0.0, dy_m: s, label: "behind the seat" },
    ];
    let n = match count {
        0 | 1 => 1,
        2 | 3 => 3,
        _ => 5,
    };
    all[..n].to_vec()
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssessOptions {
    pub target: TargetCurve,
    pub eq_plan: EqPlan,
    /// Virtual crossover between mains and subwoofers (LR4), Hz. `None` = the measurement path
    /// already contains the crossover (an AV receiver, a sub's own low-pass, a DSP).
    pub crossover_hz: Option<f64>,
    /// Filter topology for virtual crossover (LR24 HP+LP vs mains full-range + sub LPF only).
    pub crossover_mode: CrossoverFilterMode,
    /// Automatically choose the best crossover frequency per position (ignored when `crossover_hz` is `None`).
    pub auto_crossover: bool,
    /// Crossover frequency used for subwoofer alignment when `crossover_hz` is `None` (e.g.
    /// estimated hardware crossover in two-pass stereo 2.1). Defaults to 80 Hz when `None`.
    pub align_crossover_hz: Option<f64>,
    /// True when measuring a stereo 2.1 system in single-pass combined mode (L and R both feed
    /// a shared mono subwoofer without a separate sub channel).
    pub shared_sub: bool,
    /// Optimise subwoofer delay / polarity / level before scoring.
    pub align_subs: bool,
    /// Manual per-subwoofer delay, polarity, and gain used when `align_subs` is `false` (keyed by channel).
    pub manual_subs: BTreeMap<usize, SubTune>,
    /// Stereo angle of the front pair, degrees, if the geometry is known.
    pub stereo_angle_deg: Option<f64>,
    /// Include stereo image (L/R symmetry and stereo angle) in the placement score.
    pub include_image: bool,
    /// Smoothing of the displayed system curve (1/N octave).
    pub display_smoothing: f64,
    /// Optional frequency limits applied to bass scoring, ringing, level, and subwoofer alignment.
    pub freq_limits: RatingFreqLimits,
}

impl Default for AssessOptions {
    fn default() -> Self {
        Self {
            target: TargetCurve::default(),
            eq_plan: EqPlan::None,
            crossover_hz: Some(80.0),
            crossover_mode: CrossoverFilterMode::Lr24Both,
            auto_crossover: false,
            align_crossover_hz: None,
            shared_sub: false,
            align_subs: true,
            manual_subs: BTreeMap::new(),
            stereo_angle_deg: None,
            include_image: true,
            display_smoothing: 12.0,
            freq_limits: RatingFreqLimits::default(),
        }
    }
}

/// One take of a position.
#[derive(Clone, Copy)]
pub struct TakeInput<'a> {
    pub measurement: &'a Measurement,
    pub report: &'a MeasurementReport,
    pub calibration: Option<&'a Calibration>,
    /// Mic point index (see [`mic_pattern`]).
    pub point: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ComponentKind {
    BassSmoothness,
    BassDecay,
    BassLevel,
    Reflections,
    Tonal,
    Image,
}

impl ComponentKind {
    pub fn label(self) -> &'static str {
        match self {
            ComponentKind::BassSmoothness => "Bass smoothness",
            ComponentKind::BassDecay => "Bass decay",
            ComponentKind::BassLevel => "Bass level",
            ComponentKind::Reflections => "Early reflections",
            ComponentKind::Tonal => "Tonal balance",
            ComponentKind::Image => "Image",
        }
    }

    pub fn weight(self) -> f64 {
        match self {
            ComponentKind::BassSmoothness => W_BASS,
            ComponentKind::BassDecay => W_DECAY,
            ComponentKind::BassLevel => W_LEVEL,
            ComponentKind::Reflections => W_REFLECTIONS,
            ComponentKind::Tonal => W_TONAL,
            ComponentKind::Image => W_IMAGE,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub kind: ComponentKind,
    /// 0..1, `None` if it does not apply.
    pub value: Option<f64>,
    pub detail: String,
}

/// The bass system as heard: coherent sum of the speakers that play the bass together.
#[derive(Clone, Debug)]
pub struct SystemView {
    /// e.g. "Left + Right + Subwoofer".
    pub label: String,
    pub channels: Vec<usize>,
    /// Display grid (≤ 500 Hz) and the area-average curve on it (display smoothing), dB.
    pub grid: Vec<f64>,
    pub curve_db: Vec<f64>,
    /// Same with the subwoofer settings as measured (only if alignment changed them).
    pub curve_as_measured_db: Option<Vec<f64>>,
    /// Lowest / highest level across the mic points (only with ≥ 2 points), dB.
    pub spread_db: Option<(Vec<f64>, Vec<f64>)>,
    /// Power sum of the members (no interference), dB — shows where they help or cancel.
    pub power_sum_db: Vec<f64>,
    /// Active virtual crossover frequency (including the one chosen by `auto_crossover`), Hz.
    pub effective_crossover_hz: Option<f64>,
    /// Effective per-subwoofer settings (whether from auto-alignment or manual tuning).
    pub active_subs: Vec<SubSetting>,
    pub alignment: Option<Alignment>,
    /// Band the bass metrics use, Hz.
    pub band: (f64, f64),
    /// Low-frequency extension (−6 dB) of the sum, Hz.
    pub extension_hz: f64,
    pub roughness_db: f64,
    /// Mean standard deviation across mic points in the band, dB (≥ 2 points).
    pub consistency_db: Option<f64>,
    pub level_vs_target_db: Option<f64>,
    pub ringing: Option<Ringing>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Assessment {
    /// 0–100.
    pub score: f64,
    pub components: Vec<Component>,
    pub system: Option<SystemView>,
    /// Mic points that contributed.
    pub points: Vec<usize>,
    pub takes: usize,
}

impl Assessment {
    pub fn component(&self, kind: ComponentKind) -> Option<&Component> {
        self.components.iter().find(|c| c.kind == kind)
    }
}

fn mean(v: impl IntoIterator<Item = f64>) -> Option<f64> {
    let (s, n) = v.into_iter().fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    (n > 0).then_some(s / n as f64)
}

/// −6 dB extension of a bass curve: scanning down from 250 Hz, the first frequency that is 6 dB
/// below the 80–250 Hz mean and below which the response stays down on average.
pub fn extension_hz(grid: &[f64], db: &[f64]) -> f64 {
    extension_hz_from(grid, db, 80.0, 250.0)
}

/// [`extension_hz`] with the reference band `ref_lo..=ref_hi` (scanning down from `ref_hi`), e.g.
/// 40–100 Hz for a subwoofer that is already rolled off above its crossover.
pub fn extension_hz_from(grid: &[f64], db: &[f64], ref_lo: f64, ref_hi: f64) -> f64 {
    let n = grid.len().min(db.len());
    if n == 0 {
        return grid.first().copied().unwrap_or(20.0);
    }
    let reference =
        mean(grid[..n].iter().zip(&db[..n]).filter(|(f, _)| (ref_lo..=ref_hi).contains(*f)).map(|(_, y)| *y));
    let Some(reference) = reference else { return grid[0] };
    let thr = reference - 6.0;
    let oct3 = 2f64.powf(1.0 / 3.0);
    let mut last_below = None;
    let mut last_in_band = None;
    for i in 0..n {
        if grid[i] > ref_hi {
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
        let hi = (grid[i] * oct3).min(ref_hi);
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
            return last_below.unwrap_or(grid[0]);
        }
        last_below = Some(grid[i]);
    }
    last_in_band.unwrap_or(grid[0])
}

/// Which channels play the bass together in this report: the front pair (or the one main
/// speaker there is) plus every subwoofer. Returns (mains, subs).
pub fn bass_members(report: &MeasurementReport) -> (Vec<usize>, Vec<usize>) {
    let has = |r: Role| report.speakers.iter().find(|s| s.role == r).map(|s| s.channel);
    let mains: Vec<usize> = match (has(Role::Left), has(Role::Right)) {
        (Some(l), Some(r)) => vec![l, r],
        _ => report
            .speakers
            .iter()
            .find(|s| !s.is_sub && matches!(s.role, Role::Center | Role::Other | Role::Left | Role::Right))
            .or_else(|| report.speakers.iter().find(|s| !s.is_sub))
            .map(|s| vec![s.channel])
            .unwrap_or_default(),
    };
    let subs = report.speakers.iter().filter(|s| s.is_sub).map(|s| s.channel).collect();
    (mains, subs)
}

/// Assess a position from its takes.
pub fn assess(takes: &[TakeInput], opts: &AssessOptions) -> Assessment {
    let mut points: Vec<usize> = takes.iter().map(|t| t.point).collect();
    points.sort_unstable();
    points.dedup();
    let system = takes.first().and_then(|t0| {
        let (mains, subs) = bass_members(t0.report);
        let members: Vec<usize> = mains.iter().chain(&subs).copied().collect();
        if members.is_empty() {
            return None;
        }
        let mut eff_opts = opts.clone();
        if eff_opts.auto_crossover && eff_opts.crossover_hz.is_some() && !mains.is_empty() && !subs.is_empty() {
            let mut search_opts = eff_opts.clone();
            search_opts.auto_crossover = false;
            if let Some(rec) =
                crate::crossover::recommend_crossover(takes, &search_opts, &crate::crossover::DEFAULT_CANDIDATES_HZ)
            {
                eff_opts.crossover_hz = Some(rec.recommended_hz);
            }
        }
        system::system_view(takes, &mains, &subs, &eff_opts)
    });

    // Main-speaker metrics, grouped per measurement point so repeat takes at one point do not
    // outweigh other points. Stereo symmetry is evaluated at the center listening seat (`point == 0`)
    // because off-center multi-point mic positions have intentional L/R path-length asymmetry.
    let mains = || takes.iter().flat_map(|t| t.report.speakers.iter().filter(|s| !s.is_sub));
    let mut by_point: BTreeMap<usize, Vec<&TakeInput>> = BTreeMap::new();
    for t in takes {
        by_point.entry(t.point).or_default().push(t);
    }
    let point_mean = |f: fn(&crate::insights::SpeakerReport) -> Option<f64>| {
        mean(by_point.values().filter_map(|pts| {
            mean(pts.iter().flat_map(|t| t.report.speakers.iter().filter(|s| !s.is_sub)).filter_map(f))
        }))
    };
    let refl = point_mean(|s| s.early.map(|e| e.quality()));
    let strongest = mains().filter_map(|s| s.early.map(|e| e.strongest_db)).fold(f64::NEG_INFINITY, f64::max);
    let tonal = point_mean(|s| s.tonal.map(|t| t.quality()));
    let tonal_rms = point_mean(|s| s.tonal.map(|t| t.target_rms_db));
    let tilt = point_mean(|s| s.tonal.map(|t| t.tilt_vs_target_db_oct));
    let center_takes: &[&TakeInput] = by_point.get(&0).map(Vec::as_slice).unwrap_or(&[]);
    let sym = if center_takes.is_empty() {
        mean(takes.iter().flat_map(|t| t.report.pairs.iter().map(|p| p.symmetry)))
    } else {
        mean(center_takes.iter().flat_map(|t| t.report.pairs.iter().map(|p| p.symmetry)))
    };
    let image = if opts.include_image {
        match (sym, opts.stereo_angle_deg) {
            (Some(s), Some(a)) => Some(0.75 * s + 0.25 * angle_quality(a)),
            (Some(s), None) => Some(s),
            (None, _) => None,
        }
    } else {
        None
    };
    let pair_detail = {
        let fp = center_takes
            .first()
            .and_then(|t| t.report.front_pair())
            .or_else(|| takes.first().and_then(|t| t.report.front_pair()));
        let mut d = match fp {
            Some(p) => {
                if p.distance_diff_cm.abs() >= 1.0 {
                    format!(
                        "L/R offset {:.0} cm · level ±{:.1} dB · match ±{:.1} dB",
                        p.distance_diff_cm.abs(),
                        p.level_diff_db.abs(),
                        p.response_diff_db
                    )
                } else {
                    format!(
                        "Distance matched · level ±{:.1} dB · match ±{:.1} dB",
                        p.level_diff_db.abs(),
                        p.response_diff_db
                    )
                }
            }
            None => "needs a mirror pair (left + right)".to_string(),
        };
        if let Some(a) = opts.stereo_angle_deg {
            d.push_str(&format!(" · {a:.0}° stereo"));
        }
        if !opts.include_image && fp.is_some() {
            d = format!("excluded from score · {d}");
        }
        d
    };

    let mut components = Vec::new();
    match &system {
        Some(sv) => {
            let mut q = roughness_quality(sv.roughness_db);
            let mut detail = format!(
                "±{:.1} dB, {:.0}–{:.0} Hz, {} ({})",
                sv.roughness_db,
                sv.band.0,
                sv.band.1,
                sv.label,
                opts.eq_plan.label()
            );
            if let Some(c) = sv.consistency_db {
                q = 0.7 * q + 0.3 * ramp(c, 1.5, 6.0);
                detail.push_str(&format!(" · seats differ ±{c:.1} dB"));
            }
            components.push(Component { kind: ComponentKind::BassSmoothness, value: Some(q), detail });
            components.push(Component {
                kind: ComponentKind::BassDecay,
                value: sv.ringing.map(|r| crate::score::ringing_quality_at(r.freq_hz, r.decay_ms)),
                detail: sv.ringing.map_or_else(
                    || "not available".to_string(),
                    |r| {
                        let ratio = crate::score::fazenda_decay_ratio(r.freq_hz, r.decay_ms);
                        format!(
                            "{:.0} Hz rings {}{:.0} ms ({:.1}× audible limit)",
                            r.freq_hz,
                            if r.open { "> " } else { "" },
                            r.decay_ms,
                            ratio
                        )
                    },
                ),
            });
            components.push(Component {
                kind: ComponentKind::BassLevel,
                value: sv.level_vs_target_db.map(|d| ramp(d.abs(), 1.0, 6.0)),
                detail: sv.level_vs_target_db.map_or_else(
                    || "outside rating band".to_string(),
                    |d| format!("{d:+.1} dB vs your shelf (+{:.0} dB)", opts.target.bass_shelf_db),
                ),
            });
        }
        None => {
            let has_members = takes.first().is_some_and(|t0| {
                let (m, s) = bass_members(t0.report);
                !m.is_empty() || !s.is_empty()
            });
            let msg = if has_members && !opts.freq_limits.is_auto() { "outside rating band" } else { "not available" };
            for kind in [ComponentKind::BassSmoothness, ComponentKind::BassDecay, ComponentKind::BassLevel] {
                components.push(Component { kind, value: None, detail: msg.to_string() });
            }
        }
    }
    let has_mains = mains().next().is_some();
    let tonal_band = mains().find_map(|s| s.tonal_band);
    components.push(Component {
        kind: ComponentKind::Reflections,
        value: refl,
        detail: if strongest.is_finite() {
            format!("strongest bounce {strongest:.0} dB vs direct")
        } else if has_mains && !opts.freq_limits.is_auto() {
            "outside rating band".to_string()
        } else {
            "needs a main speaker".to_string()
        },
    });
    components.push(Component {
        kind: ComponentKind::Tonal,
        value: tonal,
        detail: match (tonal_rms, tilt) {
            (Some(r), Some(t)) => {
                let range_str = match tonal_band {
                    Some((lo, hi)) if (lo - 300.0).abs() > 0.5 || (hi - 12_000.0).abs() > 0.5 => {
                        format!("{}–{}", format_freq_hz(lo), format_freq_hz(hi))
                    }
                    _ => "above 300 Hz".to_string(),
                };
                format!("{r:.1} dB from target {range_str} · tilt {t:+.1} dB/oct")
            }
            _ if has_mains && !opts.freq_limits.is_auto() => "outside rating band".to_string(),
            _ => "needs a main speaker".to_string(),
        },
    });
    components.push(Component { kind: ComponentKind::Image, value: image, detail: pair_detail });

    let (sum, wsum) = components
        .iter()
        .filter_map(|c| c.value.map(|v| (v * c.kind.weight(), c.kind.weight())))
        .fold((0.0, 0.0), |(s, w), (a, b)| (s + a, w + b));
    let score = if wsum > 0.0 { sum / wsum * 100.0 } else { 0.0 };
    Assessment { score, components, system, points, takes: takes.len() }
}

/// Variance-inflation factor (as a standard-deviation multiplier `√K_eff`) when extrapolating
/// single-channel reference re-sweep noise to a full-system assessment score.
///
/// Replacing only the reference speaker's sweep exercises 1 of `K` independent channels (and none
/// of the subwoofer channels below crossover), so the unscaled difference underestimates full-take
/// score variance by ~`K + S` (where `S` is the number of subwoofers).
pub fn within_run_scale(report: &MeasurementReport) -> f64 {
    let n_total = report.speakers.len().max(1);
    let n_subs = report.speakers.iter().filter(|s| s.is_sub).count();
    ((n_total + n_subs) as f64).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_hz_from_handles_shorter_db_and_empty_inputs() {
        let grid = [20.0, 40.0, 80.0, 120.0, 200.0];
        let hz = extension_hz_from(&grid, &[-10.0, -2.0, 0.0], 40.0, 120.0);
        assert_eq!(hz, 20.0);
        assert_eq!(extension_hz_from(&[], &[0.0], 40.0, 120.0), 20.0);
    }
}
