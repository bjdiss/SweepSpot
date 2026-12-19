//! Configurable frequency limits for measurements (sweep span) and ratings (scoring bands).
//!
//! Keeping measurement and rating limits separate lets a user either:
//! - restrict the **measurement sweep** itself (e.g. start at 45 Hz to protect small woofers from
//!   sub-bass excursion, or stop below a noisy band), or
//! - measure full-range (so the response graph still shows 20 Hz–20 kHz) while restricting the
//!   **rating band** (e.g. start ratings at 50 Hz so a 32 Hz dip on small speakers does not hurt
//!   the score).
//!
//! When a measurement records its swept band (`Measurement::sweep_band_hz`), effective rating bands
//! are automatically clamped inside the measured span so unmeasured out-of-band noise or
//! deconvolution roll-off is never scored.

use crate::sweep::SweepSpec;
use serde::{Deserialize, Serialize};

/// Absolute lower bound accepted for measurement sweeps, Hz.
pub const SWEEP_MIN_FLOOR_HZ: f64 = 10.0;
/// Absolute upper bound accepted for measurement sweeps, Hz (further clamped to 0.45 × sample rate).
pub const SWEEP_MAX_CEIL_HZ: f64 = 24_000.0;
/// Default measurement sweep start frequency, Hz.
pub const DEFAULT_SWEEP_MIN_HZ: f64 = 10.0;
/// Default measurement sweep end frequency, Hz.
pub const DEFAULT_SWEEP_MAX_HZ: f64 = 20_000.0;
/// Minimum ratio `max_hz / min_hz` required for a valid exponential sweep (1 octave).
pub const SWEEP_MIN_RATIO: f64 = 2.0;

/// Absolute lower bound accepted for rating limits, Hz.
pub const RATING_MIN_FLOOR_HZ: f64 = 20.0;
/// Absolute upper bound accepted for rating limits, Hz.
pub const RATING_MAX_CEIL_HZ: f64 = 20_000.0;
/// Minimum ratio `hi / lo` required for a resolved scoring band to hold enough points (~1/3 octave).
pub const RATING_MIN_RATIO: f64 = 1.25;

/// Configurable start and end frequency of a measurement sine sweep, Hz.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SweepFreqLimits {
    pub min_hz: f64,
    pub max_hz: f64,
}

impl Default for SweepFreqLimits {
    fn default() -> Self {
        Self { min_hz: DEFAULT_SWEEP_MIN_HZ, max_hz: DEFAULT_SWEEP_MAX_HZ }
    }
}

impl SweepFreqLimits {
    pub fn new(min_hz: f64, max_hz: f64) -> Self {
        Self { min_hz, max_hz }.sanitized()
    }

    /// True when set to the default 10 Hz – 20 kHz full-range sweep.
    pub fn is_default(self) -> bool {
        (self.min_hz - DEFAULT_SWEEP_MIN_HZ).abs() < 0.5 && (self.max_hz - DEFAULT_SWEEP_MAX_HZ).abs() < 0.5
    }

    /// Validate user-entered sweep bounds without silently altering them.
    pub fn validate(self) -> Result<Self, String> {
        if !self.min_hz.is_finite() || !self.max_hz.is_finite() {
            return Err("Sweep frequency limits must be finite numbers.".to_string());
        }
        if self.min_hz < SWEEP_MIN_FLOOR_HZ || self.min_hz > SWEEP_MAX_CEIL_HZ / SWEEP_MIN_RATIO {
            return Err(format!(
                "Sweep low limit must be between {:.0} Hz and {}.",
                SWEEP_MIN_FLOOR_HZ,
                format_freq_hz(SWEEP_MAX_CEIL_HZ / SWEEP_MIN_RATIO)
            ));
        }
        if self.max_hz < SWEEP_MIN_FLOOR_HZ * SWEEP_MIN_RATIO || self.max_hz > SWEEP_MAX_CEIL_HZ {
            return Err(format!(
                "Sweep high limit must be between {:.0} Hz and {}.",
                SWEEP_MIN_FLOOR_HZ * SWEEP_MIN_RATIO,
                format_freq_hz(SWEEP_MAX_CEIL_HZ)
            ));
        }
        if self.max_hz < self.min_hz * SWEEP_MIN_RATIO - 1e-6 {
            return Err(format!(
                "Sweep high limit must be at least 1 octave (2×) above the low limit ({}).",
                format_freq_hz(self.min_hz * SWEEP_MIN_RATIO)
            ));
        }
        Ok(self)
    }

    /// Clamp non-finite, out-of-range, inverted, or overly narrow bounds into a valid sweep span.
    pub fn sanitized(self) -> Self {
        let mut min = if self.min_hz.is_finite() {
            self.min_hz.clamp(SWEEP_MIN_FLOOR_HZ, SWEEP_MAX_CEIL_HZ / SWEEP_MIN_RATIO)
        } else {
            DEFAULT_SWEEP_MIN_HZ
        };
        let mut max = if self.max_hz.is_finite() {
            self.max_hz.clamp(SWEEP_MIN_FLOOR_HZ * SWEEP_MIN_RATIO, SWEEP_MAX_CEIL_HZ)
        } else {
            DEFAULT_SWEEP_MAX_HZ
        };
        if max < min * SWEEP_MIN_RATIO {
            max = (min * SWEEP_MIN_RATIO).min(SWEEP_MAX_CEIL_HZ);
            if max < min * SWEEP_MIN_RATIO {
                min = (max / SWEEP_MIN_RATIO).max(SWEEP_MIN_FLOOR_HZ);
            }
        }
        Self { min_hz: min, max_hz: max }
    }

    /// Apply these sanitized limits onto an existing [`SweepSpec`].
    pub fn apply_to(self, mut spec: SweepSpec) -> SweepSpec {
        let s = self.sanitized();
        spec.f_start = s.min_hz;
        spec.f_end = s.max_hz;
        spec
    }

    /// Build a default [`SweepSpec`] using these limits.
    pub fn to_sweep_spec(self) -> SweepSpec {
        self.apply_to(SweepSpec::default())
    }
}

/// Configurable lower and upper frequency limits for scoring, metrics, and diagnostic hints.
///
/// `None` on either edge means **Auto**:
/// - `min_hz: None` uses each metric's automatic low-end edge (for system bass and ringing, just
///   above the −6 dB extension; for per-speaker bass, 35 Hz mains / 20 Hz subs).
/// - `max_hz: None` uses each metric's default upper bound (250 Hz system bass, 300 Hz per-speaker
///   main bass, 150 Hz sub bass, 12 kHz tonal balance).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RatingFreqLimits {
    pub min_hz: Option<f64>,
    pub max_hz: Option<f64>,
}

impl RatingFreqLimits {
    pub fn new(min_hz: Option<f64>, max_hz: Option<f64>) -> Self {
        Self { min_hz, max_hz }.sanitized()
    }

    /// True when both ends are automatic.
    pub fn is_auto(self) -> bool {
        self.min_hz.is_none() && self.max_hz.is_none()
    }

    /// Validate user-entered rating limits without silently altering them.
    pub fn validate(self) -> Result<Self, String> {
        if let Some(lo) = self.min_hz {
            if !lo.is_finite() || !(RATING_MIN_FLOOR_HZ..=RATING_MAX_CEIL_HZ).contains(&lo) {
                return Err(format!(
                    "Rating low limit must be between {:.0} Hz and {}.",
                    RATING_MIN_FLOOR_HZ,
                    format_freq_hz(RATING_MAX_CEIL_HZ)
                ));
            }
        }
        if let Some(hi) = self.max_hz {
            if !hi.is_finite() || !(RATING_MIN_FLOOR_HZ..=RATING_MAX_CEIL_HZ).contains(&hi) {
                return Err(format!(
                    "Rating high limit must be between {:.0} Hz and {}.",
                    RATING_MIN_FLOOR_HZ,
                    format_freq_hz(RATING_MAX_CEIL_HZ)
                ));
            }
        }
        if let (Some(lo), Some(hi)) = (self.min_hz, self.max_hz) {
            if hi < lo * RATING_MIN_RATIO - 1e-6 {
                return Err(format!(
                    "Rating high limit must be at least 25% above the low limit ({}).",
                    format_freq_hz(lo * RATING_MIN_RATIO)
                ));
            }
        }
        Ok(self)
    }

    /// Clamp non-finite, out-of-range, inverted, or overly narrow limits into a safe pair.
    pub fn sanitized(self) -> Self {
        let mut lo = self.min_hz.filter(|v| v.is_finite()).map(|v| v.clamp(RATING_MIN_FLOOR_HZ, RATING_MAX_CEIL_HZ));
        let mut hi = self.max_hz.filter(|v| v.is_finite()).map(|v| v.clamp(RATING_MIN_FLOOR_HZ, RATING_MAX_CEIL_HZ));
        if let (Some(l), Some(h)) = (lo, hi) {
            if h < l * RATING_MIN_RATIO {
                let raised = (l * RATING_MIN_RATIO).min(RATING_MAX_CEIL_HZ);
                if raised >= l * RATING_MIN_RATIO - 1e-9 {
                    hi = Some(raised);
                } else {
                    hi = Some(RATING_MAX_CEIL_HZ);
                    lo = Some((RATING_MAX_CEIL_HZ / RATING_MIN_RATIO).max(RATING_MIN_FLOOR_HZ));
                }
            }
        }
        Self { min_hz: lo, max_hz: hi }
    }

    /// Resolve a bass scoring band `[lo, hi]` given an automatic low edge `auto_lo`, default upper
    /// edge `default_hi` (e.g. 250 Hz system, 300 Hz main, 150 Hz sub), and optional measured
    /// `sweep_band`. Returns `None` if the band is outside the configured or measured range.
    pub fn resolve_bass_band(
        self,
        auto_lo: f64,
        default_hi: f64,
        sweep_band: Option<(f64, f64)>,
    ) -> Option<(f64, f64)> {
        let s = self.sanitized();
        let auto_lo = if auto_lo.is_finite() { auto_lo } else { RATING_MIN_FLOOR_HZ };
        let mut lo = s.min_hz.unwrap_or(auto_lo).max(RATING_MIN_FLOOR_HZ);
        let mut hi = s.max_hz.map_or(default_hi, |m| default_hi.min(m));
        if let Some((s_lo, s_hi)) = sanitize_sweep_band(sweep_band) {
            lo = lo.max(s_lo);
            hi = hi.min(s_hi);
        }
        (hi >= lo * RATING_MIN_RATIO).then_some((lo, hi))
    }

    /// Resolve the bass ringing evaluation band `[lo, hi]` (default upper edge `200.0 Hz`,
    /// [`crate::score::RINGING_TOP_HZ`]).
    pub fn resolve_ringing_band(
        self,
        auto_lo: f64,
        default_hi: f64,
        sweep_band: Option<(f64, f64)>,
    ) -> Option<(f64, f64)> {
        self.resolve_bass_band(auto_lo, default_hi, sweep_band)
    }

    /// Resolve the bass-level comparison band `[lo, hi]` inside `bass_band`.
    ///
    /// Returns `None` if the midrange reference (`300–3000 Hz`) was not swept or if `bass_band`
    /// has too little overlap below 120 Hz.
    pub fn resolve_bass_level_band(self, bass_band: (f64, f64), sweep_band: Option<(f64, f64)>) -> Option<(f64, f64)> {
        if let Some((_, s_hi)) = sanitize_sweep_band(sweep_band) {
            if s_hi < 300.0 * 1.15 {
                return None;
            }
        }
        let s = self.sanitized();
        let lo = if s.min_hz.is_some() { bass_band.0 } else { bass_band.0.max(35.0) };
        let hi = bass_band.1.min(120.0);
        (hi >= lo * 1.15).then_some((lo, hi))
    }

    /// Resolve the tonal-balance evaluation band `[lo, hi]` (default `300 Hz – 12 kHz`).
    ///
    /// An explicit `max_hz` above 12 kHz extends the tonal band up to `max_hz` (capped by
    /// `grid_max` and `sweep_band`). Returns `None` when the rating or sweep range lies below the
    /// tonal region (e.g. a bass-only 20–250 Hz rating).
    pub fn resolve_tonal_band(
        self,
        default_lo: f64,
        default_hi: f64,
        grid_max: f64,
        sweep_band: Option<(f64, f64)>,
    ) -> Option<(f64, f64)> {
        let s = self.sanitized();
        let mut lo = s.min_hz.map_or(default_lo, |m| default_lo.max(m));
        let mut hi = s.max_hz.unwrap_or(default_hi).min(grid_max);
        if let Some((s_lo, s_hi)) = sanitize_sweep_band(sweep_band) {
            lo = lo.max(s_lo);
            hi = hi.min(s_hi);
        }
        (hi >= lo * RATING_MIN_RATIO).then_some((lo, hi))
    }

    /// Whether the effective rating and sweep span meaningfully covers the early-reflection
    /// band (`700 Hz – 5 kHz`).
    pub fn includes_reflections(self, sweep_band: Option<(f64, f64)>) -> bool {
        let (lo, hi) = self.effective_span(sweep_band);
        let overlap_lo = lo.max(700.0);
        let overlap_hi = hi.min(5_000.0);
        overlap_hi >= overlap_lo * RATING_MIN_RATIO
    }

    /// Resolve the mirror-pair response comparison band (default `200 Hz – 5 kHz`).
    pub fn resolve_pair_band(self, sweep_band: Option<(f64, f64)>) -> (f64, f64) {
        let (lo, hi) = self.effective_span(sweep_band);
        let i_lo = lo.max(200.0);
        let i_hi = hi.min(5_000.0);
        if i_hi >= i_lo * RATING_MIN_RATIO {
            (i_lo, i_hi)
        } else if hi >= lo * RATING_MIN_RATIO {
            (lo, hi)
        } else {
            (200.0, 5_000.0)
        }
    }

    /// Resolve the subwoofer/mains alignment integration band around crossover `fc`.
    pub fn resolve_sub_integration_band(self, fc: f64, sweep_band: Option<(f64, f64)>) -> Option<(f64, f64)> {
        let base_hi = (2.5 * fc).clamp(100.0, 300.0);
        self.resolve_bass_band(25.0, base_hi, sweep_band)
    }

    /// Effective full rating span `[lo, hi]` after clamping to an optional measured `sweep_band`.
    pub fn effective_span(self, sweep_band: Option<(f64, f64)>) -> (f64, f64) {
        let s = self.sanitized();
        let mut lo = s.min_hz.unwrap_or(RATING_MIN_FLOOR_HZ);
        let mut hi = s.max_hz.unwrap_or(RATING_MAX_CEIL_HZ);
        if let Some((s_lo, s_hi)) = sanitize_sweep_band(sweep_band) {
            lo = lo.max(s_lo);
            hi = hi.min(s_hi);
        }
        (lo, hi)
    }

    /// Compact human-readable label (e.g. `"50 Hz+"`, `"≤ 8 kHz"`, `"50 Hz – 10 kHz"`), or `None`
    /// when both ends are Auto.
    pub fn summary(self) -> Option<String> {
        let s = self.sanitized();
        match (s.min_hz, s.max_hz) {
            (None, None) => None,
            (Some(lo), None) => Some(format!("{}+", format_freq_hz(lo))),
            (None, Some(hi)) => Some(format!("≤ {}", format_freq_hz(hi))),
            (Some(lo), Some(hi)) => Some(format!("{}–{}", format_freq_hz(lo), format_freq_hz(hi))),
        }
    }
}

/// Sanitize a recorded `(f_start, f_end)` sweep band, rejecting degenerate or non-finite pairs.
pub fn sanitize_sweep_band(band: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (lo, hi) = band?;
    (lo.is_finite() && hi.is_finite() && lo > 0.0 && hi > lo).then_some((lo, hi))
}

/// Conservative intersection of two recorded sweep bands (so multi-take assessments never score
/// outside any contributing take's swept span).
pub fn intersect_sweep_bands(a: Option<(f64, f64)>, b: Option<(f64, f64)>) -> Option<(f64, f64)> {
    match (sanitize_sweep_band(a), sanitize_sweep_band(b)) {
        (None, x) | (x, None) => x,
        (Some((a0, a1)), Some((b0, b1))) => {
            let lo = a0.max(b0);
            let hi = a1.min(b1);
            if hi > lo {
                Some((lo, hi))
            } else {
                // Disjoint takes: keep the narrower intersection boundary so nothing crashes.
                Some((lo, lo * 1.01))
            }
        }
    }
}

/// Parse a user-typed frequency string into Hz.
///
/// Accepts plain numbers (`"50"`), Hz suffixes (`"50 Hz"`, `"50hz"`), kHz suffixes (`"12k"`,
/// `"12 kHz"`, `"12.5k"`), and arithmetic expressions (`"20 * 1000"`). Returns `None` for empty
/// strings, `"auto"`, non-finite, or non-positive values.
pub fn parse_freq_hz(text: &str) -> Option<f64> {
    let raw = text.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("auto") {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let (expr, mult) = if let Some(rest) = lower.strip_suffix("khz") {
        (rest.trim(), 1_000.0)
    } else if let Some(rest) = lower.strip_suffix("hz") {
        (rest.trim(), 1.0)
    } else if let Some(rest) = lower.strip_suffix('k') {
        (rest.trim(), 1_000.0)
    } else {
        (lower.as_str(), 1.0)
    };
    let v = crate::units::eval_number(expr)? * mult;
    (v.is_finite() && v > 0.0).then_some(v)
}

/// Format a frequency concisely for UI badges and fields (`"50 Hz"`, `"12 kHz"`, `"12.5 kHz"`).
pub fn format_freq_hz(hz: f64) -> String {
    if !hz.is_finite() || hz <= 0.0 {
        return "—".to_string();
    }
    if hz >= 1_000.0 {
        let khz = hz / 1_000.0;
        if (khz - khz.round()).abs() < 0.05 {
            format!("{:.0} kHz", khz.round())
        } else {
            format!("{khz:.1} kHz")
        }
    } else if (hz - hz.round()).abs() < 0.05 {
        format!("{:.0} Hz", hz.round())
    } else {
        format!("{hz:.1} Hz")
    }
}

/// Format a frequency concisely for editable text inputs without units (`"50"`, `"20k"`, `"12.5k"`).
pub fn format_freq_input(hz: f64) -> String {
    if !hz.is_finite() || hz <= 0.0 {
        return String::new();
    }
    if hz >= 1_000.0 {
        let khz = hz / 1_000.0;
        if (khz - khz.round()).abs() < 0.05 {
            format!("{:.0}k", khz.round())
        } else {
            format!("{khz:.1}k")
        }
    } else if (hz - hz.round()).abs() < 0.05 {
        format!("{:.0}", hz.round())
    } else {
        format!("{hz:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_frequencies() {
        assert_eq!(parse_freq_hz(""), None);
        assert_eq!(parse_freq_hz("  auto  "), None);
        assert_eq!(parse_freq_hz("50"), Some(50.0));
        assert_eq!(parse_freq_hz("50 Hz"), Some(50.0));
        assert_eq!(parse_freq_hz("50hz"), Some(50.0));
        assert_eq!(parse_freq_hz("12k"), Some(12_000.0));
        assert_eq!(parse_freq_hz("12.5 kHz"), Some(12_500.0));
        assert_eq!(parse_freq_hz("20 * 1000"), Some(20_000.0));
        assert_eq!(parse_freq_hz("-50"), None);
        assert_eq!(parse_freq_hz("0"), None);
        assert_eq!(parse_freq_hz("abc"), None);
        assert_eq!(format_freq_hz(50.0), "50 Hz");
        assert_eq!(format_freq_hz(12_000.0), "12 kHz");
        assert_eq!(format_freq_hz(12_500.0), "12.5 kHz");
        assert_eq!(format_freq_input(50.0), "50");
        assert_eq!(format_freq_input(20_000.0), "20k");
        assert_eq!(format_freq_input(12_500.0), "12.5k");
    }

    #[test]
    fn sweep_limits_sanitize_and_validate_edge_cases() {
        let def = SweepFreqLimits::default();
        assert!(def.is_default());
        assert!(def.validate().is_ok());

        // Non-finite, negative, inverted, and ultra-narrow values sanitize safely.
        let s = SweepFreqLimits { min_hz: f64::NAN, max_hz: f64::INFINITY }.sanitized();
        assert!(s.validate().is_ok());
        assert_eq!(s, SweepFreqLimits::default());

        let inv = SweepFreqLimits { min_hz: 1_000.0, max_hz: 500.0 };
        assert!(inv.validate().is_err());
        let fixed = inv.sanitized();
        assert!(fixed.validate().is_ok());
        assert!(fixed.max_hz >= fixed.min_hz * SWEEP_MIN_RATIO);

        let top = SweepFreqLimits { min_hz: 20_000.0, max_hz: 24_000.0 }.sanitized();
        assert!(top.validate().is_ok());
        assert!(top.max_hz <= SWEEP_MAX_CEIL_HZ);
        assert!(top.max_hz >= top.min_hz * SWEEP_MIN_RATIO);
    }

    #[test]
    fn rating_limits_resolve_bands_and_clamp_to_sweep() {
        let auto = RatingFreqLimits::default();
        assert!(auto.is_auto());
        assert_eq!(auto.resolve_bass_band(42.0, 250.0, Some((10.0, 20_000.0))), Some((42.0, 250.0)));
        // Sweep starting at 60 Hz automatically raises Auto bass low edge to 60 Hz.
        assert_eq!(auto.resolve_bass_band(42.0, 250.0, Some((60.0, 20_000.0))), Some((60.0, 250.0)));

        // Small speaker rated from 50 Hz upward ignores sub-50 Hz.
        let small = RatingFreqLimits::new(Some(50.0), None);
        assert_eq!(small.resolve_bass_band(30.0, 250.0, Some((10.0, 20_000.0))), Some((50.0, 250.0)));
        assert_eq!(small.resolve_tonal_band(300.0, 12_000.0, 20_000.0, None), Some((300.0, 12_000.0)));
        assert!(small.includes_reflections(None));

        // Bass-only rating drops tonal and reflections cleanly.
        let bass_only = RatingFreqLimits::new(Some(25.0), Some(250.0));
        assert_eq!(bass_only.resolve_bass_band(35.0, 250.0, None), Some((25.0, 250.0)));
        assert_eq!(bass_only.resolve_tonal_band(300.0, 12_000.0, 20_000.0, None), None);
        assert!(!bass_only.includes_reflections(None));

        // Mid/treble-only rating drops bass cleanly.
        let mid_only = RatingFreqLimits::new(Some(400.0), Some(8_000.0));
        assert_eq!(mid_only.resolve_bass_band(35.0, 250.0, None), None);
        assert_eq!(mid_only.resolve_tonal_band(300.0, 12_000.0, 20_000.0, None), Some((400.0, 8_000.0)));
        assert!(mid_only.includes_reflections(None));

        // Inverted rating limits fail validate() and sanitize safely.
        let bad = RatingFreqLimits { min_hz: Some(5_000.0), max_hz: Some(200.0) };
        assert!(bad.validate().is_err());
        let fixed = bad.sanitized();
        assert!(fixed.validate().is_ok());
        assert!(fixed.max_hz.unwrap() >= fixed.min_hz.unwrap() * RATING_MIN_RATIO);
    }
}
