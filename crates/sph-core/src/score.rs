//! Scoring building blocks: 0..1 quality ramps, the EQ-aware bass roughness metric, and the
//! per-speaker diagnostic score.
//!
//! Two different questions get two different scores:
//!
//! - **Per speaker** ([`SpeakerScore`]): how is *this speaker on its own* doing at the seat?
//!   Diagnostic — it tells you which speaker got better or worse after a move.
//! - **Per position** ([`crate::assess`]): how good is the *system as you will hear it*? Bass is
//!   judged on the coherent sum of the speakers that play it together, over the listening area,
//!   after the EQ you plan to use; mid/treble on reflections, tonal balance and imaging. Only
//!   this one decides which position is best.
//!
//! The ramps are deliberately simple and monotonic so a user can reason about them ("the
//! reflection got 4 dB weaker, the score went up"). They are for comparing positions in the
//! same room, not for rating speakers.

use serde::{Deserialize, Serialize};

/// Bass ringing (20 dB decay, ms) fallback bounds when frequency is unknown.
pub const RINGING_GOOD_MS: f64 = 80.0;
pub const RINGING_BAD_MS: f64 = 350.0;

/// Default upper frequency limit of modal bass ringing evaluation, Hz.
///
/// Matches the Room Planner's 200 Hz modal bass ceiling: below ~200 Hz (the Schroeder transition
/// region of typical domestic rooms) placement governs discrete room modes, whereas above ~200 Hz
/// decay is dominated by statistical diffuse reverberation that speaker placement cannot fix.
pub const RINGING_TOP_HZ: f64 = 200.0;

/// Healthy-room reverberation floor (`T20`, ms; ≈ `0.17 s` RT60) combined in quadrature with
/// Fazenda et al.'s (2015) anechoic modal detection threshold when scoring real rooms.
pub const RINGING_ROOM_FLOOR_T20_MS: f64 = 55.0;

/// Fazenda, Stephenson & Goldberg (JASA 137(3), 2015) perceptual modal-decay threshold (`T60`, ms)
/// as a function of frequency for small rooms:
/// 32 Hz ≈ 900 ms → 63 Hz ≈ 510 ms (knee) → 125 Hz ≈ 250 ms → 250 Hz ≈ 120 ms.
pub fn fazenda_threshold_t60_ms(freq_hz: f64) -> f64 {
    const ANCHORS: [(f64, f64); 4] = [(32.0, 900.0), (63.0, 510.0), (125.0, 250.0), (250.0, 120.0)];
    if !freq_hz.is_finite() || freq_hz <= ANCHORS[0].0 {
        return ANCHORS[0].1;
    }
    for w in ANCHORS.windows(2) {
        let ((f0, t0), (f1, t1)) = (w[0], w[1]);
        if freq_hz <= f1 {
            let u = (freq_hz / f0).ln() / (f1 / f0).ln();
            return (t0.ln() + u * (t1.ln() - t0.ln())).exp();
        }
    }
    ANCHORS[ANCHORS.len() - 1].1
}

/// Perceptual 20 dB modal-decay threshold (`T20 = T60 / 3`, ms) at `freq_hz` per Fazenda et al. (2015).
pub fn fazenda_threshold_t20_ms(freq_hz: f64) -> f64 {
    fazenda_threshold_t60_ms(freq_hz) / 3.0
}

/// Ratio of measured 20 dB decay to Fazenda's (2015) perceptual threshold at `freq_hz`.
/// Values `<= 1.0` are at or below the musical audibility threshold for modal overhang.
pub fn fazenda_decay_ratio(freq_hz: f64, decay_t20_ms: f64) -> f64 {
    if !decay_t20_ms.is_finite() || decay_t20_ms <= 0.0 {
        return 0.0;
    }
    decay_t20_ms / fazenda_threshold_t20_ms(freq_hz)
}

/// Room-grounded 20 dB modal-decay reference (`T20`, ms) at `freq_hz`.
///
/// Combines Fazenda et al.'s (2015) frequency-dependent anechoic modal detection threshold in
/// quadrature with [`RINGING_ROOM_FLOOR_T20_MS`] so low-frequency modes track Fazenda closely
/// (305 ms at 32 Hz, 179 ms at 63 Hz) while upper-bass frequencies near 150–200 Hz are not
/// judged against an unattainable anechoic 0.12 s reverberation time.
pub fn modal_ringing_ref_t20_ms(freq_hz: f64) -> f64 {
    fazenda_threshold_t20_ms(freq_hz).hypot(RINGING_ROOM_FLOOR_T20_MS)
}

/// Severity ratio of measured 20 dB decay relative to [`modal_ringing_ref_t20_ms`] at `freq_hz`.
/// Strictly monotonic with [`ringing_quality_at`], so ranking bins by this value always selects
/// the exact modal resonance that governs the Bass decay score.
pub fn modal_ringing_severity(freq_hz: f64, decay_t20_ms: f64) -> f64 {
    if !decay_t20_ms.is_finite() || decay_t20_ms <= 0.0 {
        return 0.0;
    }
    decay_t20_ms / modal_ringing_ref_t20_ms(freq_hz)
}

/// Bass roughness (dB) that scores 100 and 0.
pub const ROUGH_GOOD_DB: f64 = 1.5;
pub const ROUGH_BAD_DB: f64 = 6.0;

/// Lowest frequency the bass metrics (smoothness and ringing) look at, Hz: a little above the
/// system's −6 dB extension, kept within 25–60 Hz. Below it the speakers barely play, so peaks,
/// dips and "ringing" there are mostly noise and not something a placement can fix.
pub fn bass_low_edge_hz(extension_hz: f64) -> f64 {
    (extension_hz * 1.15).clamp(25.0, 60.0)
}

/// 0..1: shorter bass ringing scores higher (frequency-independent fallback).
pub fn ringing_quality(decay_ms: f64) -> f64 {
    ramp(decay_ms, RINGING_GOOD_MS, RINGING_BAD_MS)
}

/// 0..1: psychoacoustic modal-decay score at `freq_hz` normalized against
/// [`modal_ringing_ref_t20_ms`] (Fazenda et al. 2015 with a realistic healthy-room T20 floor).
/// Below 0.85× the reference scores 1.0; 3.2× above reference scores 0.0.
pub fn ringing_quality_at(freq_hz: f64, decay_ms: f64) -> f64 {
    ramp(modal_ringing_severity(freq_hz, decay_ms), 0.85, 3.2)
}

/// 0..1: smoother bass scores higher.
pub fn roughness_quality(rough_db: f64) -> f64 {
    ramp(rough_db, ROUGH_GOOD_DB, ROUGH_BAD_DB)
}

/// Linear ramp: 1 at `good`, 0 at `bad`, clamped. Works for either direction.
pub fn ramp(x: f64, good: f64, bad: f64) -> f64 {
    if !x.is_finite() || (good - bad).abs() < 1e-12 {
        return 0.0;
    }
    ((x - bad) / (good - bad)).clamp(0.0, 1.0)
}

/// What the user will do after placing the speakers. It changes what a "bad" bass curve is:
/// equalizers remove peaks easily, but cannot fill a cancellation dip (boosting into a null
/// mostly wastes amplifier power and excursion), so with EQ the placement should above all
/// avoid dips.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqPlan {
    /// No EQ: everything counts, narrow dips a little less than peaks (they are less audible).
    #[default]
    None,
    /// EQ that only cuts (the safe kind): peaks are fixable, dips are not.
    CutOnly,
    /// Full room EQ with up to +6 dB of boost: peaks are fixable, dips up to 6 dB deep too.
    Full,
}

impl EqPlan {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => EqPlan::CutOnly,
            2 => EqPlan::Full,
            _ => EqPlan::None,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            EqPlan::None => 0,
            EqPlan::CutOnly => 1,
            EqPlan::Full => 2,
        }
    }

    /// What remains of a deviation `d` (dB from the trend) after this plan's EQ.
    pub fn residual(self, d: f64) -> f64 {
        match self {
            // Narrow dips are less audible than peaks (Bücklein); a −30 dB null at one exact
            // point is mostly an artefact of measuring at a single spot.
            EqPlan::None => {
                if d < 0.0 {
                    0.7 * d.max(-15.0)
                } else {
                    d
                }
            }
            EqPlan::CutOnly => d.clamp(-20.0, 0.0),
            EqPlan::Full => (d + 6.0).clamp(-20.0, 0.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EqPlan::None => "no EQ",
            EqPlan::CutOnly => "EQ cuts only",
            EqPlan::Full => "full room EQ",
        }
    }
}

fn median_f64(mut vals: Vec<f64>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let m = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[m]
    } else {
        0.5 * (vals[m - 1] + vals[m])
    }
}

/// Robust initial line `(mx, my, slope)` via Theil-Sen median slope + median intercept.
fn robust_line(xs: &[f64], ys: &[f64]) -> (f64, f64, f64) {
    let n = xs.len();
    let step = (n / 64).max(1);
    let idx: Vec<usize> = (0..n).step_by(step).collect();
    let mut slopes = Vec::with_capacity(idx.len() * idx.len() / 2);
    for (a, &i) in idx.iter().enumerate() {
        for &j in &idx[a + 1..] {
            let dx = xs[j] - xs[i];
            if dx.abs() > 1e-12 {
                slopes.push((ys[j] - ys[i]) / dx);
            }
        }
    }
    let b = median_f64(slopes);
    let mx = xs.iter().sum::<f64>() / n as f64;
    let my = median_f64(xs.iter().zip(ys).map(|(&x, &y)| y - b * (x - mx)).collect());
    (mx, my, b)
}

/// Bass roughness, dB: RMS of the deviations from the straight-line trend (log frequency) of
/// `curve` over `grid`, after the residual EQ of `plan`. The trend is removed so a speaker's
/// natural roll-off and the room's broad tilt do not count; only peaks and dips do.
pub fn bass_roughness(grid: &[f64], curve: &[f64], plan: EqPlan) -> f64 {
    let n = grid.len().min(curve.len());
    if n < 3 {
        return 0.0;
    }
    let xs: Vec<f64> = grid[..n].iter().map(|f| f.log2()).collect();
    let ys = &curve[..n];
    let fit = |mask: &[bool]| -> (f64, f64, f64) {
        let pts = || xs.iter().zip(ys).zip(mask).filter(|(_, m)| **m).map(|(p, _)| p);
        let k = pts().count().max(1) as f64;
        let mx = pts().map(|(x, _)| x).sum::<f64>() / k;
        let my = pts().map(|(_, y)| y).sum::<f64>() / k;
        let sxx: f64 = pts().map(|(x, _)| (x - mx).powi(2)).sum();
        let sxy: f64 = pts().map(|(x, y)| (x - mx) * (y - my)).sum();
        (mx, my, if sxx > 0.0 { sxy / sxx } else { 0.0 })
    };
    let mut mask = vec![true; n];
    let (mut mx, mut my, mut b) = if plan == EqPlan::None { fit(&mask) } else { robust_line(&xs, ys) };
    if plan != EqPlan::None {
        // An EQ sets its level by the body of the response, excluding both narrow modal peaks
        // (>= +2 dB) and deep cancellation dips (<= -3 dB) while requiring at least half of
        // the band to stay in the body so a wide dip can never collapse the baseline downward.
        let min_keep = n.div_ceil(2);
        for _ in 0..4 {
            let next: Vec<bool> = xs
                .iter()
                .zip(ys)
                .map(|(x, y)| {
                    let r = y - my - b * (x - mx);
                    r > -3.0 && r < 2.0
                })
                .collect();
            if next.iter().filter(|m| **m).count() < min_keep || next == mask {
                break;
            }
            mask = next;
            (mx, my, b) = fit(&mask);
        }
    }
    let r = xs.iter().zip(ys).map(|(x, y)| y - my - b * (x - mx));
    (r.map(|d| plan.residual(d).powi(2)).sum::<f64>() / n as f64).sqrt()
}

/// Deviation of `curve` from the user's preferred target shape `target_db` over the bass band,
/// dB RMS, after removing only a constant level offset (preserving the target's bass shelf and
/// slope) and applying `plan`'s EQ residual.
///
/// Unlike [`bass_roughness`], this does not fit an arbitrary free slope: a flat or bass-shy curve
/// is penalized when the user's preference curve asks for a rising bass shelf, while a smooth
/// curve that follows the preference shelf scores close to 0 dB deviation.
pub fn bass_target_roughness(curve: &[f64], target_db: &[f64], plan: EqPlan) -> f64 {
    let n = curve.len().min(target_db.len());
    if n < 3 {
        return 0.0;
    }
    let ys = &curve[..n];
    let ts = &target_db[..n];
    let ds: Vec<f64> = ys.iter().zip(ts).map(|(y, t)| y - t).collect();

    let mut my = if plan == EqPlan::None { ds.iter().sum::<f64>() / n as f64 } else { median_f64(ds.clone()) };
    if plan != EqPlan::None {
        // Fit the level offset to the body of the curve without modal peaks or deep dips,
        // requiring at least half of the band so a wide dip cannot drag the reference down.
        let min_keep = n.div_ceil(2);
        for _ in 0..4 {
            let mut sum = 0.0;
            let mut count = 0usize;
            for &d in &ds {
                let r = d - my;
                if r > -3.0 && r < 2.0 {
                    sum += d;
                    count += 1;
                }
            }
            if count < min_keep {
                break;
            }
            let next_my = sum / count as f64;
            if (next_my - my).abs() < 1e-9 {
                break;
            }
            my = next_my;
        }
    }
    let sq: f64 = ds.iter().map(|&d| plan.residual(d - my).powi(2)).sum();
    (sq / n as f64).sqrt()
}

/// Early-reflection measurements of one speaker (zero-phase band-limited envelope of the IR).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EarlyReflections {
    /// Level of the strongest reflection 1–15 ms after the direct sound, dB re direct.
    pub strongest_db: f64,
    /// Its delay after the direct sound, ms.
    pub strongest_delay_ms: f64,
    /// Its extra path length, m.
    pub strongest_extra_m: f64,
    /// Energy arriving 1–15 ms after the direct sound relative to the direct sound, dB.
    pub energy_db: f64,
    /// Number of distinct reflections stronger than −10 dB in that window.
    pub strong_count: usize,
    /// Strongest reflection in the destructive comb-filtering window (1–5 ms: desk, floor, front wall).
    #[serde(default)]
    pub ultra_early_db: Option<f64>,
    /// Strongest reflection in the spaciousness / lateral window (5–15 ms: side wall, ceiling).
    #[serde(default)]
    pub lateral_window_db: Option<f64>,
}

impl EarlyReflections {
    /// 0..1: psychoacoustic early-reflection score (Toole 2006 / Olive & Toole 1989 / Bech 1998).
    ///
    /// Destructive ultra-early reflections (1–5 ms: desk, floor, front-wall comb filtering) carry
    /// the main weight, while 5–15 ms reflections (typically lateral spaciousness energy in domestic
    /// rooms) are judged more gently unless `studio` (ITU-R BS.1116) mode is requested.
    pub fn quality(&self) -> f64 {
        self.quality_for_profile(false)
    }

    pub fn quality_for_profile(&self, studio: bool) -> f64 {
        if studio {
            return 0.6 * ramp(self.strongest_db, -18.0, -4.0) + 0.4 * ramp(self.energy_db, -8.0, 4.0);
        }
        match (self.ultra_early_db, self.lateral_window_db) {
            (Some(ultra), Some(lat)) => {
                0.55 * ramp(ultra, -15.0, -3.0) + 0.20 * ramp(lat, -12.0, -1.0) + 0.25 * ramp(self.energy_db, -6.0, 6.0)
            }
            _ => 0.6 * ramp(self.strongest_db, -15.0, -3.0) + 0.4 * ramp(self.energy_db, -6.0, 6.0),
        }
    }
}

/// Tonal balance above the bass (300 Hz – 12 kHz), where placement acts through toe-in
/// (off-axis treble), distance (direct-to-reverberant ratio, which tilts the in-room curve)
/// and reflections (comb filtering).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TonalFit {
    /// RMS deviation from the aligned target, 1/3 octave, 300 Hz–12 kHz, dB.
    pub target_rms_db: f64,
    /// Narrow-band deviation (peaks and dips within ½-octave bands), 1/6 octave, 300 Hz–12 kHz, dB.
    pub nbd_db: f64,
    /// Broad slope of the response vs the target's slope, dB/octave (+ = brighter than target).
    pub tilt_vs_target_db_oct: f64,
}

impl TonalFit {
    pub fn quality(&self) -> f64 {
        0.5 * ramp(self.target_rms_db, 1.0, 4.5) + 0.5 * ramp(self.nbd_db, 0.8, 3.0)
    }
}

/// Weights of the per-speaker diagnostic score.
pub const SW_BASS: f64 = 0.30;
pub const SW_RINGING: f64 = 0.20;
pub const SW_REFLECTIONS: f64 = 0.25;
pub const SW_TONAL: f64 = 0.25;

/// One speaker's diagnostic score and its parts (each 0..1, `None` if not applicable).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeakerScore {
    /// 0–100.
    pub total: f64,
    pub bass: Option<f64>,
    pub ringing: Option<f64>,
    pub reflections: Option<f64>,
    pub tonal: Option<f64>,
}

impl SpeakerScore {
    pub fn new(
        is_sub: bool,
        bass_rough_db: f64,
        ringing_ms: Option<f64>,
        reflections: Option<&EarlyReflections>,
        tonal: Option<&TonalFit>,
    ) -> Self {
        Self::from_parts(is_sub, Some(bass_rough_db), ringing_ms, reflections, tonal)
    }

    pub fn from_parts(
        is_sub: bool,
        bass_rough_db: Option<f64>,
        ringing_ms: Option<f64>,
        reflections: Option<&EarlyReflections>,
        tonal: Option<&TonalFit>,
    ) -> Self {
        let bass = bass_rough_db.map(roughness_quality);
        let ringing = ringing_ms.map(ringing_quality);
        if is_sub {
            let total = weighted(&[(bass, 0.6), (ringing, 0.4)]);
            return Self { total, bass, ringing, reflections: None, tonal: None };
        }
        let reflections = reflections.map(|r| r.quality());
        let tonal = tonal.map(|t| t.quality());
        let total =
            weighted(&[(bass, SW_BASS), (ringing, SW_RINGING), (reflections, SW_REFLECTIONS), (tonal, SW_TONAL)]);
        Self { total, bass, ringing, reflections, tonal }
    }

    /// Like [`Self::from_parts`], scoring modal ringing against Fazenda et al. (2015, JASA)
    /// frequency-dependent perceptual thresholds using `(freq_hz, decay_t20_ms)`.
    pub fn from_parts_at(
        is_sub: bool,
        bass_rough_db: Option<f64>,
        ringing: Option<(f64, f64)>,
        reflections: Option<&EarlyReflections>,
        tonal: Option<&TonalFit>,
    ) -> Self {
        let bass = bass_rough_db.map(roughness_quality);
        let ringing = ringing.map(|(f, ms)| ringing_quality_at(f, ms));
        if is_sub {
            let total = weighted(&[(bass, 0.6), (ringing, 0.4)]);
            return Self { total, bass, ringing, reflections: None, tonal: None };
        }
        let reflections = reflections.map(|r| r.quality());
        let tonal = tonal.map(|t| t.quality());
        let total =
            weighted(&[(bass, SW_BASS), (ringing, SW_RINGING), (reflections, SW_REFLECTIONS), (tonal, SW_TONAL)]);
        Self { total, bass, ringing, reflections, tonal }
    }
}

/// Weighted mean (0–100) of the parts that are present, re-normalized over their weights.
pub fn weighted(parts: &[(Option<f64>, f64)]) -> f64 {
    let (sum, wsum) =
        parts.iter().filter_map(|(v, w)| v.map(|v| (v * w, *w))).fold((0.0, 0.0), |(s, ws), (v, w)| (s + v, ws + w));
    if wsum > 0.0 {
        sum / wsum * 100.0
    } else {
        0.0
    }
}

/// Left/right symmetry of a mirror pair, 0..1.
pub fn symmetry_quality(distance_diff_cm: f64, level_diff_db: f64, response_diff_db: f64) -> f64 {
    (ramp(distance_diff_cm.abs(), 1.0, 15.0) + ramp(level_diff_db.abs(), 0.3, 3.0) + ramp(response_diff_db, 1.0, 5.0))
        / 3.0
}

/// 0..1: how close the stereo angle is to the ±30° of ITU-R BS.775 / the equilateral triangle.
pub fn angle_quality(angle_deg: f64) -> f64 {
    ramp((angle_deg - 60.0).abs(), 5.0, 25.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramps() {
        assert_eq!(ramp(1.0, 1.0, 5.0), 1.0);
        assert_eq!(ramp(5.0, 1.0, 5.0), 0.0);
        assert!((ramp(3.0, 1.0, 5.0) - 0.5).abs() < 1e-12);
        assert!((ramp(-11.0, -18.0, -4.0) - 0.5).abs() < 1e-12);
        assert_eq!(ramp(f64::NAN, 0.0, 1.0), 0.0);
    }

    fn grid() -> Vec<f64> {
        crate::response::log_grid(35.0, 250.0, 60)
    }

    #[test]
    fn roughness_depends_on_the_eq_plan() {
        let g = grid();
        let bump = |f: f64, c: f64, h: f64| h * (-((f / c).log2() * 6.0).powi(2)).exp();
        let peaky: Vec<f64> = g.iter().map(|&f| bump(f, 60.0, 8.0)).collect();
        let dippy: Vec<f64> = g.iter().map(|&f| bump(f, 60.0, -8.0)).collect();
        let flat: Vec<f64> = g.iter().map(|_| 0.0).collect();
        assert!(bass_roughness(&g, &flat, EqPlan::None) < 1e-9);
        // Without EQ a peak is worse than an equal dip; with EQ the peak is fixable.
        assert!(bass_roughness(&g, &peaky, EqPlan::None) > bass_roughness(&g, &dippy, EqPlan::None));
        assert!(bass_roughness(&g, &peaky, EqPlan::CutOnly) < 0.5);
        assert!(bass_roughness(&g, &dippy, EqPlan::CutOnly) > 1.0);
        assert!(bass_roughness(&g, &dippy, EqPlan::Full) < bass_roughness(&g, &dippy, EqPlan::CutOnly));
        // A straight slope is not rough.
        let slope: Vec<f64> = g.iter().map(|f| 3.0 * f.log2()).collect();
        assert!(bass_roughness(&g, &slope, EqPlan::None) < 1e-9);
    }

    #[test]
    fn speaker_score_parts() {
        let refl = EarlyReflections {
            strongest_db: -14.0,
            strongest_delay_ms: 2.0,
            strongest_extra_m: 0.7,
            energy_db: -4.0,
            strong_count: 0,
            ultra_early_db: Some(-14.0),
            lateral_window_db: Some(-20.0),
        };
        let tonal = TonalFit { target_rms_db: 1.5, nbd_db: 1.2, tilt_vs_target_db_oct: 0.0 };
        let a = SpeakerScore::new(false, 4.0, Some(200.0), Some(&refl), Some(&tonal));
        let b = SpeakerScore::new(false, 2.0, Some(200.0), Some(&refl), Some(&tonal));
        assert!(b.total > a.total);
        let sub = SpeakerScore::new(true, 1.5, Some(400.0), None, None);
        assert!((sub.total - 60.0).abs() < 1e-9, "{}", sub.total);
        assert!(symmetry_quality(0.0, 0.0, 0.5) > 0.99);
        assert!(symmetry_quality(20.0, 4.0, 6.0) < 0.01);
        assert_eq!(angle_quality(60.0), 1.0);
        assert_eq!(angle_quality(90.0), 0.0);
    }

    #[test]
    fn target_roughness_rewards_matching_preference_curve_over_flat() {
        let g = crate::response::log_grid(30.0, 200.0, 60);
        let harman6 = crate::preference::TargetCurve::harman(6.0);
        let target: Vec<f64> = g.iter().map(|&f| harman6.db_at(f)).collect();
        let flat: Vec<f64> = vec![0.0; g.len()];
        // Matching the target (even shifted by an arbitrary SPL offset) gives ~0 dB roughness.
        let exact: Vec<f64> = target.iter().map(|&t| t + 75.0).collect();
        assert!(bass_target_roughness(&exact, &target, EqPlan::None) < 1e-9);
        // Flat bass deviates noticeably from a +6 dB Harman preference curve.
        let flat_err = bass_target_roughness(&flat, &target, EqPlan::None);
        assert!(flat_err > 1.5, "flat vs +6 dB curve should deviate clearly, got {flat_err}");
        // A higher bass shelf makes a flat curve deviate even more.
        let harman10 = crate::preference::TargetCurve::harman(10.0);
        let target10: Vec<f64> = g.iter().map(|&f| harman10.db_at(f)).collect();
        assert!(bass_target_roughness(&flat, &target10, EqPlan::None) > flat_err);
        // With CutOnly EQ, a peak above the target is mostly fixable while a dip below it hurts.
        let bump = |f: f64, c: f64, h: f64| h * (-((f / c).log2() * 6.0).powi(2)).exp();
        let peaky: Vec<f64> = g.iter().zip(&target).map(|(&f, &t)| t + bump(f, 60.0, 8.0)).collect();
        let dippy: Vec<f64> = g.iter().zip(&target).map(|(&f, &t)| t + bump(f, 60.0, -8.0)).collect();
        assert!(bass_target_roughness(&peaky, &target, EqPlan::CutOnly) < 0.5);
        assert!(bass_target_roughness(&dippy, &target, EqPlan::CutOnly) > 1.0);
    }

    #[test]
    fn wide_deep_dip_does_not_collapse_eq_baseline() {
        let g = grid();
        let n = g.len();
        // 40% of the band is a -10 dB null, 60% is flat at 0 dB.
        let cut = (n * 4) / 10;
        let curve: Vec<f64> = (0..n).map(|i| if i < cut { -10.0 } else { 0.0 }).collect();
        let target = vec![0.0; n];
        let r_cut = bass_roughness(&g, &curve, EqPlan::CutOnly);
        let r_full = bass_roughness(&g, &curve, EqPlan::Full);
        assert!(r_cut > 4.0, "wide -10 dB dip under CutOnly must stay rough, got {r_cut:.2}");
        assert!(r_full > 1.5 && r_full < r_cut, "Full={r_full:.2} vs CutOnly={r_cut:.2}");

        let t_cut = bass_target_roughness(&curve, &target, EqPlan::CutOnly);
        let t_full = bass_target_roughness(&curve, &target, EqPlan::Full);
        assert!(t_cut > 4.0, "target CutOnly must stay rough on wide dip, got {t_cut:.2}");
        assert!(t_full > 1.5 && t_full < t_cut, "target Full={t_full:.2} vs CutOnly={t_cut:.2}");
    }

    #[test]
    fn modal_ringing_quality_respects_healthy_room_floor_and_penalizes_modes() {
        // Normal furnished-room decay (T20 = 120-140 ms, RT60 ≈ 0.36-0.42 s) near 160-200 Hz
        // must not pin to 0%, while genuinely severe modal ringing scores low.
        let good_180 = ringing_quality_at(180.0, 120.0);
        let bad_180 = ringing_quality_at(180.0, 260.0);
        assert!(good_180 > 0.55 && good_180 < 0.90, "normal 180 Hz room decay got {good_180:.3}");
        assert!(bad_180 < 0.10, "severe 180 Hz ringing got {bad_180:.3}");

        // A 75 Hz mode ringing 260 ms must score clearly worse than one ringing 180 ms.
        let clean_75 = ringing_quality_at(75.0, 180.0);
        let boomy_75 = ringing_quality_at(75.0, 260.0);
        assert!(clean_75 > boomy_75 + 0.15, "clean={clean_75:.3} boomy={boomy_75:.3}");

        // Severity and quality move strictly in opposite directions.
        assert!(modal_ringing_severity(75.0, 260.0) > modal_ringing_severity(75.0, 180.0));
        assert!(modal_ringing_ref_t20_ms(40.0) > modal_ringing_ref_t20_ms(125.0));
        assert!(modal_ringing_ref_t20_ms(125.0) > modal_ringing_ref_t20_ms(200.0));
    }

    #[test]
    fn early_reflections_domestic_profile_separates_cramped_good_and_studio() {
        let mk = |ultra: f64, lat: f64, energy: f64| EarlyReflections {
            strongest_db: ultra.max(lat),
            strongest_delay_ms: 1.5,
            strongest_extra_m: 0.5,
            energy_db: energy,
            strong_count: 4,
            ultra_early_db: Some(ultra),
            lateral_window_db: Some(lat),
        };
        let cramped = mk(-5.3, -5.0, 4.0);
        let living = mk(-9.0, -7.0, 1.0);
        let bs1116 = mk(-11.0, -11.0, -2.5);
        let studio = mk(-14.5, -13.0, -4.5);

        assert!(cramped.quality() > 0.15 && cramped.quality() < 0.30, "cramped={:.3}", cramped.quality());
        assert!(living.quality() > cramped.quality() + 0.20, "living={:.3}", living.quality());
        assert!(bs1116.quality() > 0.65 && bs1116.quality() < 0.85, "bs1116={:.3}", bs1116.quality());
        assert!(studio.quality() > 0.90, "studio={:.3}", studio.quality());
        assert!(bs1116.quality_for_profile(true) < bs1116.quality_for_profile(false));
    }
}
