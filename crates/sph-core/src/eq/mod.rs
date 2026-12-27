//! State-of-the-art Room Equalisation, Multi-Subwoofer Optimization (MSO), MIMO Active Room
//! Treatment (ART / CABS), Mixed-Phase FIR+IIR Synthesis, and DSP Export engine.
//!
//! ## Scientific foundation
//! - **FDW & Generalized Complex Fractional-Octave Smoothing**: Hatziantoniou & Mourjopoulos
//!   (2000, *JAES*); Cecchi, Carini & Spors (2017, *Applied Sciences*).
//! - **Directivity-Guarded Schroeder Ceiling**: Toole (2006, *JAES*; 2018).
//! - **Perceptual Modal Decay**: Fazenda, Stephenson & Goldberg (2015, *JASA*).
//! - **Multi-Subwoofer Joint Optimization (MSO / SFM)**: Welti & Devantier (2006, *JAES*).
//! - **MIMO Active Room Treatment (ART / CABS)**: Brännmark, Bahne & Ahlén (2013, *IEEE TASLP*);
//!   Celestinos & Nielsen (2008, *JAES*).

pub mod eval;
pub mod export;
mod export_pipewire;
mod export_text;
pub mod mimo_art;
pub mod mixed_phase;
pub mod mso;
pub mod peq;
pub(crate) mod peq_budget;
pub mod psycho;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_budget;
#[cfg(test)]
mod tests_dsp;
#[cfg(test)]
mod tests_modes;

pub use eval::{evaluate_eq, input_from_measured, input_from_planner_layout};

use crate::calibration::Calibration;
use crate::filters::Biquad;
use crate::groupdelay::{GroupDelay, Ringing};
use crate::preference::TargetCurve;
use crate::sum::Xover;
use rustfft::num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// High-level EQ synthesis strategy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqMode {
    /// Toole-safe minimum-phase IIR parametric EQ with FDW + spatial null guard.
    #[default]
    AutoPeq,
    /// Multi-Subwoofer Optimizer: joint per-sub delay, gain, polarity, all-pass + PEQ + shared EQ.
    MultiSubMso,
    /// MIMO Active Room Treatment (Brännmark et al. 2013 / CABS): multi-speaker active modal FIR.
    MimoArt,
    /// Mixed-Phase: minimum-phase IIR magnitude correction + regularized excess-phase linearizing FIR.
    MixedPhase,
}

impl EqMode {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Self::MultiSubMso,
            2 => Self::MimoArt,
            3 => Self::MixedPhase,
            _ => Self::AutoPeq,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::AutoPeq => 0,
            Self::MultiSubMso => 1,
            Self::MimoArt => 2,
            Self::MixedPhase => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AutoPeq => "Auto PEQ",
            Self::MultiSubMso => "Multi-Sub MSO",
            Self::MimoArt => "MIMO ART",
            Self::MixedPhase => "Mixed-Phase",
        }
    }
}

/// Frequency scope of correction relative to the room's Schroeder frequency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqScope {
    /// Modal bass only (`<= schroeder_hz`), preserving loudspeaker direct sound above f_S (Toole).
    #[default]
    BassOnly,
    /// Detailed modal correction below `schroeder_hz` + broad shelf/tilt balance above `schroeder_hz`.
    BassAndTilt,
    /// Full-range psychoacoustically smoothed correction (FDW + complex smoothing).
    FullRange,
}

impl EqScope {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Self::BassAndTilt,
            2 => Self::FullRange,
            _ => Self::BassOnly,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::BassOnly => 0,
            Self::BassAndTilt => 1,
            Self::FullRange => 2,
        }
    }
}

/// Boost/cut safety envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqAggression {
    /// Cut-only (0 dB boost, −12 dB max cut) — safest for amplifier/driver headroom.
    CutOnly,
    /// Balanced (+3 dB max boost on minimum-phase dips only, −12 dB cut).
    #[default]
    Balanced,
    /// Full (+6 dB max boost where spatially consistent, −15 dB cut).
    Full,
}

impl EqAggression {
    pub fn from_index(i: i32) -> Self {
        match i {
            0 => Self::CutOnly,
            2 => Self::Full,
            _ => Self::Balanced,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::CutOnly => 0,
            Self::Balanced => 1,
            Self::Full => 2,
        }
    }

    pub fn max_boost_db(self) -> f64 {
        match self {
            Self::CutOnly => 0.0,
            Self::Balanced => 3.0,
            Self::Full => 6.0,
        }
    }

    pub fn max_cut_db(self) -> f64 {
        match self {
            Self::CutOnly => 12.0,
            Self::Balanced => 12.0,
            Self::Full => 15.0,
        }
    }
}

/// Multi-seat spatial aggregation strategy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SpatialPoolMode {
    /// Optimize for primary/center listening position only.
    CenterSeat,
    /// Weighted power average across all measured/planned seats.
    MultiSeatPower,
    /// CAPZ-style spatial guard: suppresses boost wherever seat-to-seat variance is high.
    #[default]
    CapzSpatialGuard,
}

impl SpatialPoolMode {
    pub fn from_index(i: i32) -> Self {
        match i {
            0 => Self::CenterSeat,
            1 => Self::MultiSeatPower,
            _ => Self::CapzSpatialGuard,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::CenterSeat => 0,
            Self::MultiSeatPower => 1,
            Self::CapzSpatialGuard => 2,
        }
    }
}

/// Biquad filter topology.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterKind {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    AllPass1,
    AllPass2,
    Notch,
}

impl FilterKind {
    pub fn short_code(self) -> &'static str {
        match self {
            Self::Peaking => "PK",
            Self::LowShelf => "LS",
            Self::HighShelf => "HS",
            Self::LowPass => "LP",
            Self::HighPass => "HP",
            Self::AllPass1 => "AP1",
            Self::AllPass2 => "AP2",
            Self::Notch => "NO",
        }
    }

    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Self::LowShelf,
            2 => Self::HighShelf,
            3 => Self::LowPass,
            4 => Self::HighPass,
            5 => Self::AllPass1,
            6 => Self::AllPass2,
            7 => Self::Notch,
            _ => Self::Peaking,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Peaking => 0,
            Self::LowShelf => 1,
            Self::HighShelf => 2,
            Self::LowPass => 3,
            Self::HighPass => 4,
            Self::AllPass1 => 5,
            Self::AllPass2 => 6,
            Self::Notch => 7,
        }
    }

    pub fn uses_gain(self) -> bool {
        matches!(self, Self::Peaking | Self::LowShelf | Self::HighShelf)
    }

    pub fn uses_q(self) -> bool {
        !matches!(self, Self::AllPass1)
    }
}

/// One parametric biquad filter (shared or per-channel).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqFilter {
    pub id: u32,
    /// `None` = shared/global filter applied to the bus; `Some(ch)` = per-channel filter.
    pub channel: Option<usize>,
    pub kind: FilterKind,
    pub freq_hz: f64,
    pub gain_db: f64,
    pub q: f64,
    pub enabled: bool,
}

impl EqFilter {
    pub fn biquad(&self, fs: f64) -> Biquad {
        if !self.enabled {
            return Biquad::identity();
        }
        match self.kind {
            FilterKind::Peaking => Biquad::peaking(fs, self.freq_hz, self.q, self.gain_db),
            FilterKind::LowShelf => Biquad::low_shelf(fs, self.freq_hz, self.q, self.gain_db),
            FilterKind::HighShelf => Biquad::high_shelf(fs, self.freq_hz, self.q, self.gain_db),
            FilterKind::LowPass => Biquad::lowpass(fs, self.freq_hz, self.q),
            FilterKind::HighPass => Biquad::highpass(fs, self.freq_hz, self.q),
            FilterKind::AllPass1 => Biquad::allpass1(fs, self.freq_hz),
            FilterKind::AllPass2 => Biquad::allpass2(fs, self.freq_hz, self.q),
            FilterKind::Notch => Biquad::notch(fs, self.freq_hz, self.q),
        }
    }

    pub fn response(&self, f: f64, fs: f64) -> Complex64 {
        if !self.enabled {
            return Complex64::new(1.0, 0.0);
        }
        self.biquad(fs).response(f, fs)
    }
}

/// Per-channel DSP chain (trim, delay, polarity/phase, and biquad bank).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelEq {
    pub channel: usize,
    pub label: String,
    pub is_sub: bool,
    pub delay_ms: f64,
    pub gain_db: f64,
    pub invert: bool,
    #[serde(default)]
    pub phase_deg: f64,
    pub filters: Vec<EqFilter>,
}

impl ChannelEq {
    /// Effective continuous phase offset in `[0, 360)` degrees, combining `phase_deg` and `invert`.
    #[inline]
    pub fn effective_phase_deg(&self) -> f64 {
        let base = if self.phase_deg.is_finite() { self.phase_deg } else { 0.0 };
        let w = (base + if self.invert { 180.0 } else { 0.0 }).rem_euclid(360.0);
        if w < 0.05 || (360.0 - w) < 0.05 {
            0.0
        } else {
            w
        }
    }

    /// True if this channel's effective phase is inverted (`~180°`).
    #[inline]
    pub fn is_effectively_inverted(&self) -> bool {
        (self.effective_phase_deg() - 180.0).abs() < 0.5
    }

    /// Net complex response of this channel's gain, polarity/phase, delay, and enabled biquads at `f`.
    pub fn response(&self, f: f64, fs: f64) -> Complex64 {
        let eff_phase = self.effective_phase_deg();
        let g = crate::db_to_lin(self.gain_db);
        let delay_rad = -2.0 * PI * f * (self.delay_ms * 1e-3);
        let mut h = if (eff_phase - 180.0).abs() < 0.05 {
            Complex64::from_polar(-g, delay_rad)
        } else if eff_phase < 0.05 {
            Complex64::from_polar(g, delay_rad)
        } else if f <= 0.0 {
            Complex64::new(g * (-eff_phase.to_radians()).cos(), 0.0)
        } else {
            Complex64::from_polar(g, delay_rad - eff_phase.to_radians())
        };
        for flt in &self.filters {
            h *= flt.response(f, fs);
        }
        h
    }
}

/// One cell `W[to_channel, from_channel]` of a MIMO FIR filter matrix.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MimoTapEntry {
    pub from_channel: usize,
    pub to_channel: usize,
    pub from_label: String,
    pub to_label: String,
    pub taps: Vec<f64>,
    /// Fraction of active-band energy contributed by this path (0..1).
    pub energy_share: f64,
    /// Peak magnitude gain of this filter inside the active band, dB.
    pub peak_gain_db: f64,
}

fn default_true() -> bool {
    true
}

/// Full multi-channel MIMO FIR control matrix (for Active Room Treatment or Mixed-Phase FIR).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MimoFirMatrix {
    pub fs: f64,
    pub tap_len: usize,
    pub causal_delay_samples: usize,
    pub active_band_hz: (f64, f64),
    /// When `true` (MIMO ART), the FIR taps already embed each channel's crossover & active
    /// support balance (replacing `xover * ch_eq` while still allowing `shared_filters` on top).
    /// When `false` (Mixed-Phase), the FIR taps are purely a unity-gain excess-phase linearizer
    /// cascaded in series with `xover * ch_eq * shared_filters`.
    #[serde(default = "default_true")]
    pub embeds_channel_dsp: bool,
    pub entries: Vec<MimoTapEntry>,
}

/// Telemetry summary of one support speaker's role in MIMO ART.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SupportContribution {
    pub channel: usize,
    pub label: String,
    pub is_sub: bool,
    pub active: bool,
    pub band_lo_hz: f64,
    pub band_hi_hz: f64,
    pub peak_gain_db: f64,
    pub energy_pct: f64,
}

/// Complete EQ engine configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub mode: EqMode,
    pub scope: EqScope,
    pub aggression: EqAggression,
    pub spatial_mode: SpatialPoolMode,
    pub target: TargetCurve,
    pub schroeder_hz: f64,
    pub auto_schroeder: bool,
    pub fdw_cycles: f64,
    pub smoothing_oct: f64,
    pub subsonic_hpf_hz: f64,
    pub max_filters: usize,
    /// Optional strict PEQ point limit mode (`Some(k)` caps optimization to at most `k` points
    /// using the best-fit joint solver, skipping automatic HPF slot consumption).
    #[serde(default)]
    pub peq_point_limit: Option<usize>,
    pub max_q: f64,
    pub art_ceiling_hz: f64,
    pub art_decay_strength: f64,
    pub art_headroom_db: f64,
    pub fir_taps: usize,
    pub art_excluded_channels: Vec<usize>,
    pub sample_rate: f64,
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            mode: EqMode::AutoPeq,
            scope: EqScope::BassOnly,
            aggression: EqAggression::Balanced,
            spatial_mode: SpatialPoolMode::CapzSpatialGuard,
            target: TargetCurve::harman(4.0),
            schroeder_hz: 220.0,
            auto_schroeder: true,
            fdw_cycles: 10.0,
            smoothing_oct: 6.0,
            subsonic_hpf_hz: 20.0,
            max_filters: 10,
            peq_point_limit: None,
            max_q: 8.0,
            art_ceiling_hz: 150.0,
            art_decay_strength: 1.0,
            art_headroom_db: 3.0,
            fir_taps: 4096,
            art_excluded_channels: Vec::new(),
            sample_rate: 48_000.0,
        }
    }
}

impl EqConfig {
    /// Returns the active limited-point budget (`1..=16`) when point-limit mode is enabled.
    #[inline]
    pub fn effective_peq_limit(&self) -> Option<usize> {
        self.peq_point_limit.map(|n| n.clamp(1, 16))
    }
}

/// Input impulse responses for one speaker channel across all listening seats.
#[derive(Clone, Debug)]
pub struct EqChannelInput {
    pub channel: usize,
    pub label: String,
    pub is_sub: bool,
    pub xover: Xover,
    pub f_low_hz: f64,
    pub f_high_hz: f64,
    pub base_delay_ms: f64,
    pub base_gain_db: f64,
    pub base_invert: bool,
    pub base_phase_deg: f64,
    pub seat_irs: Vec<Vec<f64>>,
    pub seat_peaks: Vec<f64>,
}

/// Complete multi-channel, multi-seat input to the SOTA EQ engine.
#[derive(Clone, Debug)]
pub struct EqInput {
    pub fs: f64,
    pub source_name: String,
    pub is_measured: bool,
    pub room_schroeder_hz: Option<f64>,
    pub crossover_hz: Option<f64>,
    pub seat_labels: Vec<String>,
    pub seat_weights: Vec<f64>,
    pub calibration: Option<Calibration>,
    pub channels: Vec<EqChannelInput>,
}

/// Quantitative Before vs After metrics for UI KPI cards & verification.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EqMetrics {
    pub roughness_before_db: f64,
    pub roughness_after_db: f64,
    pub msv_before_db: Option<f64>,
    pub msv_after_db: Option<f64>,
    pub fazenda_ratio_before: f64,
    pub fazenda_ratio_after: f64,
    pub worst_ring_before: Option<Ringing>,
    pub worst_ring_after: Option<Ringing>,
    pub iso_t20_before_ms: Option<f64>,
    pub iso_t20_after_ms: Option<f64>,
    pub c50_before_db: Option<f64>,
    pub c50_after_db: Option<f64>,
    pub max_boost_db: f64,
    pub max_cut_db: f64,
    pub preamp_db: f64,
    pub active_filter_count: usize,
    pub fir_taps: usize,
    pub schroeder_hz: f64,
    pub eval_band_hz: (f64, f64),
    pub support_contributions: Vec<SupportContribution>,
    pub notes: Vec<String>,
}

/// Complete result of optimizing or evaluating an EQ configuration.
#[derive(Clone, Debug)]
pub struct EqResult {
    pub config: EqConfig,
    pub channels: Vec<ChannelEq>,
    pub shared_filters: Vec<EqFilter>,
    pub mimo_fir: Option<MimoFirMatrix>,
    pub grid_hz: Vec<f64>,
    pub before_system_db: Vec<f64>,
    pub after_system_db: Vec<f64>,
    pub target_aligned_db: Vec<f64>,
    pub target_lo_db: Vec<f64>,
    pub target_hi_db: Vec<f64>,
    pub filter_transfer_db: Vec<f64>,
    pub before_seats_db: Vec<Vec<f64>>,
    pub after_seats_db: Vec<Vec<f64>>,
    pub decay_grid_hz: Vec<f64>,
    pub before_decay: Vec<Ringing>,
    pub after_decay: Vec<Ringing>,
    pub gd_grid_hz: Vec<f64>,
    pub before_gd: GroupDelay,
    pub after_gd: GroupDelay,
    pub per_channel_before_db: Vec<(usize, String, Vec<f64>)>,
    pub per_channel_after_db: Vec<(usize, String, Vec<f64>)>,
    pub metrics: EqMetrics,
}

/// Unified upper modal-correction ceiling derived from `schroeder_hz`.
#[inline]
pub(crate) fn effective_schroeder_hi(schroeder_hz: f64) -> f64 {
    if schroeder_hz.is_finite() {
        schroeder_hz.clamp(90.0, 450.0)
    } else {
        220.0
    }
}

/// Optimize EQ / MSO / MIMO ART / Mixed-Phase according to `cfg`.
pub fn optimize_eq(input: &EqInput, cfg: &EqConfig) -> EqResult {
    let mut cfg = cfg.clone();
    if input.fs.is_finite() && input.fs > 10.0 {
        cfg.sample_rate = input.fs;
    }
    if cfg.auto_schroeder {
        cfg.schroeder_hz = effective_schroeder_hi(input.room_schroeder_hz.unwrap_or(220.0));
    } else {
        cfg.schroeder_hz = effective_schroeder_hi(cfg.schroeder_hz);
    }
    match cfg.mode {
        EqMode::AutoPeq => peq::optimize_auto_peq(input, &cfg),
        EqMode::MultiSubMso => mso::optimize_mso(input, &cfg),
        EqMode::MimoArt => mimo_art::optimize_mimo_art(input, &cfg),
        EqMode::MixedPhase => mixed_phase::optimize_mixed_phase(input, &cfg),
    }
}
