//! Shared subwoofer integration configuration, per-sub tuning, and hardware readout formatting.
//!
//! Used uniformly across Room planner, Measure, and Bass graphs so delay sign conventions,
//! crossover filter modes, and AVR distance / phase translations stay 100% consistent.

use rustfft::num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Allowed manual / auto subwoofer delay range, ms (positive = delay sub / shorter AVR distance).
pub const SUB_DELAY_MIN_MS: f64 = -15.0;
pub const SUB_DELAY_MAX_MS: f64 = 15.0;
pub const SUB_DELAY_STEP_MS: f64 = 0.25;

/// Allowed manual subwoofer gain trim range, dB.
pub const SUB_GAIN_MIN_DB: f64 = -12.0;
pub const SUB_GAIN_MAX_DB: f64 = 12.0;

/// Allowed continuous subwoofer phase range, degrees.
pub const SUB_PHASE_MIN_DEG: f64 = 0.0;
pub const SUB_PHASE_MAX_DEG: f64 = 360.0;

/// Allowed custom crossover frequency range, Hz.
pub const CROSSOVER_MIN_HZ: f64 = 30.0;
pub const CROSSOVER_MAX_HZ: f64 = 200.0;

/// Standard preset crossover frequencies offered in UI pickers, Hz.
pub const PRESET_CROSSOVERS_HZ: [f64; 9] = [40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 120.0, 150.0];

/// How the virtual crossover filters mains and subwoofers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CrossoverFilterMode {
    /// 4th-order Linkwitz–Riley (24 dB/oct) high-pass on mains and low-pass on subs.
    #[default]
    Lr24Both,
    /// Mains play full-range (no virtual high-pass); subs get a 4th-order LR24 low-pass.
    MainsFullRange,
}

impl CrossoverFilterMode {
    pub const fn index(self) -> i32 {
        match self {
            Self::Lr24Both => 0,
            Self::MainsFullRange => 1,
        }
    }

    pub const fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::MainsFullRange,
            _ => Self::Lr24Both,
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Lr24Both => "Split (LR24)",
            Self::MainsFullRange => "Mains full-range",
        }
    }
}

/// Delay, polarity, and gain setting for a single subwoofer.
///
/// Sign convention matches AV receivers and DSPs:
/// - `delay_ms > 0`: delay the subwoofer later (on an AVR, enter a *shorter* distance).
/// - `delay_ms < 0`: advance the subwoofer earlier (on an AVR, enter a *longer* distance, or delay mains).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubTune {
    pub delay_ms: f64,
    pub invert: bool,
    pub phase_deg: f64,
    pub gain_db: f64,
}

impl Default for SubTune {
    fn default() -> Self {
        Self { delay_ms: 0.0, invert: false, phase_deg: 0.0, gain_db: 0.0 }
    }
}

impl SubTune {
    /// Total phase shift in degrees in `[0, 360)`, combining `phase_deg` and legacy `invert`.
    #[inline]
    pub fn effective_phase_deg(self) -> f64 {
        let base = if self.phase_deg.is_finite() { self.phase_deg } else { 0.0 };
        let total = base + if self.invert { 180.0 } else { 0.0 };
        let wrapped = total.rem_euclid(360.0);
        if wrapped < 0.05 || (360.0 - wrapped) < 0.05 {
            0.0
        } else {
            wrapped.round()
        }
    }

    /// Set continuous phase in degrees `[0, 360]` and clear the legacy `invert` flag.
    pub fn set_phase_deg(&mut self, deg: f64) {
        self.phase_deg = clamp_phase_deg(deg);
        self.invert = false;
    }

    pub fn clamped(self) -> Self {
        let delay = if self.delay_ms.is_finite() {
            (self.delay_ms.clamp(SUB_DELAY_MIN_MS, SUB_DELAY_MAX_MS) / SUB_DELAY_STEP_MS).round() * SUB_DELAY_STEP_MS
        } else {
            0.0
        };
        let gain = if self.gain_db.is_finite() {
            (self.gain_db.clamp(SUB_GAIN_MIN_DB, SUB_GAIN_MAX_DB) * 10.0).round() / 10.0
        } else {
            0.0
        };
        let phase = if self.phase_deg.is_finite() {
            let p = self.phase_deg.clamp(SUB_PHASE_MIN_DEG, SUB_PHASE_MAX_DEG).round();
            if p >= 360.0 {
                0.0
            } else {
                p
            }
        } else {
            0.0
        };
        Self {
            delay_ms: if delay.abs() < 1e-6 { 0.0 } else { delay },
            invert: self.invert,
            phase_deg: if phase.abs() < 1e-6 { 0.0 } else { phase },
            gain_db: if gain.abs() < 1e-6 { 0.0 } else { gain },
        }
    }

    pub fn is_zero(self) -> bool {
        self.delay_ms.abs() < 1e-6 && self.effective_phase_deg().abs() < 0.5 && self.gain_db.abs() < 1e-6
    }

    /// Complex transfer factor at frequency `f` (Hz).
    #[inline]
    pub fn factor(self, f: f64) -> Complex64 {
        let g = crate::db_to_lin(self.gain_db);
        if !f.is_finite() || f <= 0.0 {
            return Complex64::new(if self.invert { -g } else { g }, 0.0);
        }
        let phase = -2.0 * PI * f * self.delay_ms * 1e-3 - self.effective_phase_deg().to_radians();
        Complex64::from_polar(g, phase)
    }
}

/// Clamp and normalize a continuous subwoofer phase angle in degrees (`0..=360`, wrapping 360 -> 0).
pub fn clamp_phase_deg(deg: f64) -> f64 {
    if !deg.is_finite() {
        return 0.0;
    }
    let rounded = deg.rem_euclid(360.0).round();
    if rounded >= 360.0 || rounded.abs() < 0.5 {
        0.0
    } else {
        rounded
    }
}

/// Parse a user-typed phase string (e.g. `"90"`, `"135°"`, `"-45 deg"`).
pub fn parse_phase_deg(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.trim_end_matches(['°', ' ']);
    let lower = cleaned.to_lowercase();
    let num = lower.strip_suffix("deg").unwrap_or(&lower).trim();
    let v = crate::units::eval_number(num)?;
    v.is_finite().then(|| clamp_phase_deg(v))
}

/// Clamp and sanitize a custom crossover frequency in Hz.
pub fn clamp_crossover_hz(hz: f64) -> f64 {
    if hz.is_finite() {
        hz.clamp(CROSSOVER_MIN_HZ, CROSSOVER_MAX_HZ).round()
    } else {
        80.0
    }
}

/// Parse a user-typed crossover string (e.g. `"80"`, `"75 Hz"`, `"85hz"`).
pub fn parse_crossover_hz(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    let num = lower.strip_suffix("hz").unwrap_or(&lower).trim();
    let v = crate::units::eval_number(num)?;
    if v.is_finite() && (CROSSOVER_MIN_HZ..=CROSSOVER_MAX_HZ).contains(&v) {
        Some(v.round())
    } else {
        None
    }
}

/// Hardware translation of a subwoofer delay setting for AVRs, DSPs, and plate-amp phase dials.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubHardwareReadout {
    /// Delay in ms (positive = delay sub).
    pub delay_ms: f64,
    /// AVR distance change in metres (`-delay_ms * c / 1000`; negative = shorter distance).
    pub avr_delta_m: f64,
    /// Absolute AVR distance to enter when physical distance is known, m.
    pub avr_distance_m: Option<f64>,
    /// Equivalent phase shift at the active crossover frequency, degrees (positive delay = lag).
    pub phase_deg: f64,
    /// Active crossover frequency used for the phase calculation, Hz.
    pub crossover_hz: f64,
}

impl SubHardwareReadout {
    pub fn compute(delay_ms: f64, crossover_hz: f64, speed_of_sound: f64, base_distance_m: Option<f64>) -> Self {
        let c =
            if speed_of_sound.is_finite() && speed_of_sound > 200.0 { speed_of_sound } else { crate::SPEED_OF_SOUND };
        let fc = clamp_crossover_hz(crossover_hz);
        let avr_delta_m = -delay_ms * 1e-3 * c;
        let avr_distance_m = base_distance_m.filter(|d| d.is_finite() && *d >= 0.0).map(|d| (d + avr_delta_m).max(0.0));
        let phase_deg = delay_ms * 1e-3 * fc * 360.0;
        Self { delay_ms, avr_delta_m, avr_distance_m, phase_deg, crossover_hz: fc }
    }

    /// Concise single-line readout for sliders/cards, respecting metric/imperial unit mode.
    pub fn format_compact(&self) -> String {
        let avr_part = if let Some(abs_d) = self.avr_distance_m {
            if self.avr_delta_m.abs() < 0.005 {
                format!("AVR {}", crate::units::len(abs_d))
            } else {
                let sign = if self.avr_delta_m >= 0.0 { "+" } else { "−" };
                format!("AVR {} ({sign}{})", crate::units::len(abs_d), crate::units::short(self.avr_delta_m.abs()))
            }
        } else if self.avr_delta_m.abs() < 0.005 {
            "AVR distance unchanged".to_string()
        } else {
            let dir = if self.avr_delta_m < 0.0 { "shorter" } else { "longer" };
            format!("AVR {} {dir}", crate::units::short(self.avr_delta_m.abs()))
        };
        let phase_str =
            if self.phase_deg.abs() < 0.5 { "0°".to_string() } else { format!("{:+.0}°", self.phase_deg) };
        format!("{avr_part} · {phase_str} @ {:.0} Hz", self.crossover_hz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_tune_clamping_and_factor() {
        let t = SubTune { delay_ms: 20.0, invert: true, phase_deg: 0.0, gain_db: -20.0 }.clamped();
        assert_eq!(t.delay_ms, SUB_DELAY_MAX_MS);
        assert_eq!(t.gain_db, SUB_GAIN_MIN_DB);
        assert!(t.invert);
        assert_eq!(t.effective_phase_deg(), 180.0);

        let inv = SubTune { delay_ms: 0.0, invert: true, phase_deg: 0.0, gain_db: 0.0 };
        let z = inv.factor(80.0);
        assert!((z.re + 1.0).abs() < 1e-12 && z.im.abs() < 1e-12);

        let ph90 = SubTune { delay_ms: 0.0, invert: false, phase_deg: 90.0, gain_db: 0.0 };
        let z90 = ph90.factor(80.0);
        assert!(z90.re.abs() < 1e-12 && (z90.im + 1.0).abs() < 1e-12);
        assert_eq!(parse_phase_deg("135°"), Some(135.0));
        assert_eq!(parse_phase_deg("-45 deg"), Some(315.0));
    }

    #[test]
    fn parse_crossover_handles_suffix_and_bounds() {
        assert_eq!(parse_crossover_hz("80"), Some(80.0));
        assert_eq!(parse_crossover_hz("75 Hz"), Some(75.0));
        assert_eq!(parse_crossover_hz("115hz"), Some(115.0));
        assert_eq!(parse_crossover_hz("10"), None);
        assert_eq!(parse_crossover_hz("300"), None);
    }

    #[test]
    fn hardware_readout_sign_convention() {
        // +2.0 ms sub delay => enter a shorter distance on an AVR (~0.69 m shorter), +57.6° at 80 Hz.
        let r = SubHardwareReadout::compute(2.0, 80.0, crate::SPEED_OF_SOUND, Some(3.0));
        assert!(r.avr_delta_m < -0.65 && r.avr_delta_m > -0.72);
        assert!((r.avr_distance_m.unwrap() - (3.0 + r.avr_delta_m)).abs() < 1e-9);
        assert!((r.phase_deg - 57.6).abs() < 1e-6);
    }
}
