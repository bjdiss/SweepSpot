//! Measurement-derived room calibration bridging Measure's [`RoomFit`] into the Room Planner.
//!
//! Stores the fitted low-frequency total RT60, a solved background `base_rt60_s` that avoids
//! double-counting acoustic treatment already drawn in the planner, and smooth ½-octave response
//! shapes per speaker role (mains vs subwoofers) that replace the default 45 Hz / 22 Hz high-pass
//! roll-offs when enabled.

use super::bass_eval::{bookshelf_hp, safe_room, safe_rt60, safe_xover, sub_hp};
use super::{Layout, RoomObject, MODAL_MAX_HZ};
use crate::channels::Role;
use crate::panel_type::PanelType;
use crate::room::{ModalModel, RoomDims, RoomFit};
use crate::sub_config::CrossoverFilterMode;
use crate::sum::Xover;
use crate::{db_to_lin, SPEED_OF_SOUND};
use rustfft::num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f64::consts::PI;

const CORR_MIN_DB: f64 = -18.0;
const CORR_MAX_DB: f64 = 12.0;

/// Calibration transferred from a Measure-tab [`RoomFit`] to a Planner [`Layout`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomCalibration {
    /// Name of the measurement position used for calibration (e.g. `"Position 2"`).
    pub source_position: String,
    /// Unix timestamp (seconds) when the calibration was captured (`0` if unspecified).
    pub captured_unix: u64,
    /// Room dimensions the measurement was fitted against, used to detect geometry drift.
    pub matched_room: RoomDims,
    /// Fitted low-frequency total RT60 from Measure's room fit, s.
    pub measured_rt60_s: f64,
    /// Background/undrawn base RT60 solved so `ModalModel(room, base_rt60_s)` plus the treatment
    /// drawn at calibration time has effective LF RT60 equal to `measured_rt60_s`.
    pub base_rt60_s: f64,
    /// True when `base_rt60_s` hit the `[0.05, 5.0]` s bounds while compensating for drawn objects.
    pub rt60_clamped: bool,
    /// RMS fit residual of `RoomFit`, dB (`< 2.5` good, `< 4.5` rough, `>= 4.5` weak).
    pub residual_db: f64,
    /// Frequency band of the room fit, Hz.
    pub band_hz: (f64, f64),
    /// Smooth (½-octave) zero-centered correction for main speakers, `(Hz, dB)`.
    pub mains_corr_db: Vec<(f64, f64)>,
    /// Smooth (½-octave) zero-centered correction for subwoofers, `(Hz, dB)`.
    pub subs_corr_db: Vec<(f64, f64)>,
    /// Apply the calibrated RT60 damping to modal solvers and Schroeder frequency.
    pub apply_rt60: bool,
    /// Apply the measured smooth speaker bass curve shapes in place of default 45/22 Hz roll-offs.
    pub apply_curve: bool,
}

impl Default for RoomCalibration {
    fn default() -> Self {
        Self {
            source_position: String::new(),
            captured_unix: 0,
            matched_room: RoomDims::new(4.5, 6.0, 2.6),
            measured_rt60_s: 0.4,
            base_rt60_s: 0.4,
            rt60_clamped: false,
            residual_db: 0.0,
            band_hz: (25.0, 250.0),
            mains_corr_db: Vec::new(),
            subs_corr_db: Vec::new(),
            apply_rt60: true,
            apply_curve: true,
        }
    }
}

impl RoomCalibration {
    /// Fit quality bucket matching Measure's room view (`1` good, `2` rough, `3` weak).
    pub fn quality_kind(&self) -> i32 {
        if self.residual_db < 2.5 {
            1
        } else if self.residual_db < 4.5 {
            2
        } else {
            3
        }
    }

    /// True when either RT60 damping or speaker response curve calibration is currently active.
    pub fn is_active(&self) -> bool {
        self.apply_rt60 || (self.apply_curve && self.has_curves())
    }

    /// True when at least one role-level correction curve is available.
    pub fn has_curves(&self) -> bool {
        !self.mains_corr_db.is_empty() || !self.subs_corr_db.is_empty()
    }

    /// True when `room` still matches the geometry that was measured (within 2 cm and same shape/ceiling).
    pub fn matches_room(&self, room: RoomDims) -> bool {
        rooms_match(self.matched_room, room)
    }

    /// Clamp fields loaded from disk or external input to safe finite ranges.
    pub fn sanitized(mut self) -> Self {
        if !self.matched_room.is_valid() {
            self.matched_room = RoomDims::new(4.5, 6.0, 2.6);
        }
        self.measured_rt60_s = safe_rt60(self.measured_rt60_s);
        self.base_rt60_s = safe_rt60(self.base_rt60_s);
        self.residual_db = if self.residual_db.is_finite() { self.residual_db.clamp(0.0, 60.0) } else { 0.0 };
        let lo = if self.band_hz.0.is_finite() { self.band_hz.0.clamp(15.0, 240.0) } else { 25.0 };
        let hi = if self.band_hz.1.is_finite() { self.band_hz.1.clamp(lo + 5.0, 260.0) } else { 250.0 };
        self.band_hz = (lo, hi);
        self.mains_corr_db = clean_curve(self.mains_corr_db);
        self.subs_corr_db = clean_curve(self.subs_corr_db);
        self
    }

    /// Effective correction curve for main speakers when enabled and non-empty.
    pub fn active_mains_corr(&self) -> Option<&[(f64, f64)]> {
        (self.apply_curve && !self.mains_corr_db.is_empty()).then_some(&self.mains_corr_db)
    }

    /// Effective correction curve for subwoofers when enabled and non-empty.
    pub fn active_subs_corr(&self) -> Option<&[(f64, f64)]> {
        (self.apply_curve && !self.subs_corr_db.is_empty()).then_some(&self.subs_corr_db)
    }
}

/// True when two rooms share the same 2D floor footprint within 2 cm (ignoring window drapes/sill).
pub fn footprints_match(a: RoomDims, b: RoomDims) -> bool {
    let (a, b) = (a.normalized(), b.normalized());
    (a.width - b.width).abs() <= 0.02
        && (a.length - b.length).abs() <= 0.02
        && footprint_close(a.footprint, b.footprint)
        && a.extra_notches.iter().zip(&b.extra_notches).all(|(&x, &y)| notch_close(x, y))
        && bay_geom_close(a.bay, b.bay)
        && a.extra_bays.iter().zip(&b.extra_bays).all(|(&x, &y)| bay_geom_close(x, y))
}

/// True when two rooms share the same 3D geometry within 2 cm (ignoring window drapes/sill).
pub fn rooms_match(a: RoomDims, b: RoomDims) -> bool {
    let (a, b) = (a.normalized(), b.normalized());
    footprints_match(a, b) && (a.height - b.height).abs() <= 0.02 && ceiling_close(a.ceiling, b.ceiling)
}

fn footprint_close(a: crate::room::Footprint, b: crate::room::Footprint) -> bool {
    use crate::room::Footprint;
    match (a, b) {
        (Footprint::Rectangle, Footprint::Rectangle) => true,
        (
            Footprint::LShape { corner: ca, cut_width: wa, cut_length: la },
            Footprint::LShape { corner: cb, cut_width: wb, cut_length: lb },
        ) => ca == cb && (wa - wb).abs() <= 0.02 && (la - lb).abs() <= 0.02,
        (
            Footprint::UShape { side: sa, notch_width: wa, notch_depth: da, notch_offset: oa },
            Footprint::UShape { side: sb, notch_width: wb, notch_depth: db, notch_offset: ob },
        ) => sa == sb && (wa - wb).abs() <= 0.02 && (da - db).abs() <= 0.02 && (oa - ob).abs() <= 0.02,
        (Footprint::Polygon(pa), Footprint::Polygon(pb)) => {
            pa.len() == pb.len()
                && pa
                    .as_slice()
                    .iter()
                    .zip(pb.as_slice())
                    .all(|(u, v)| (u[0] - v[0]).abs() <= 0.02 && (u[1] - v[1]).abs() <= 0.02)
        }
        _ => false,
    }
}

fn notch_close(a: Option<crate::room::WallNotch>, b: Option<crate::room::WallNotch>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            (x.width - y.width).abs() <= 0.02
                && (x.depth - y.depth).abs() <= 0.02
                && (x.offset - y.offset).abs() <= 0.02
        }
        _ => false,
    }
}

fn bay_geom_close(a: Option<crate::room::Bay>, b: Option<crate::room::Bay>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.wall == y.wall
                && (x.offset - y.offset).abs() <= 0.02
                && (x.opening - y.opening).abs() <= 0.02
                && (x.front - y.front).abs() <= 0.02
                && (x.depth - y.depth).abs() <= 0.02
        }
        _ => false,
    }
}

fn ceiling_close(a: crate::room::Ceiling, b: crate::room::Ceiling) -> bool {
    use crate::room::Ceiling;
    match (a, b) {
        (Ceiling::Flat, Ceiling::Flat) => true,
        (Ceiling::Slanted { high_wall: wa, high_height: ha }, Ceiling::Slanted { high_wall: wb, high_height: hb }) => {
            wa == wb && (ha - hb).abs() <= 0.02
        }
        (Ceiling::Gable { ridge: ra, peak_height: ha }, Ceiling::Gable { ridge: rb, peak_height: hb }) => {
            ra == rb && (ha - hb).abs() <= 0.02
        }
        (
            Ceiling::DoubleGable { flat_height: fa, slope_run: ra },
            Ceiling::DoubleGable { flat_height: fb, slope_run: rb },
        ) => (fa - fb).abs() <= 0.02 && (ra - rb).abs() <= 0.02,
        _ => false,
    }
}

fn clean_curve(mut pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    pts.retain(|&(f, db)| f.is_finite() && db.is_finite() && (15.0..=300.0).contains(&f));
    for (_, db) in &mut pts {
        *db = db.clamp(CORR_MIN_DB, CORR_MAX_DB);
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    pts
}

fn interp_log_db_sorted(curve: &[(f64, f64)], f: f64) -> f64 {
    if curve.is_empty() {
        return 0.0;
    }
    if f <= curve[0].0 {
        return curve[0].1;
    }
    let last = curve.len() - 1;
    if f >= curve[last].0 {
        return curve[last].1;
    }
    let i = curve.partition_point(|&(hz, _)| hz < f).clamp(1, last);
    let (f0, y0) = curve[i - 1];
    let (f1, y1) = curve[i];
    let denom = (f1 / f0).ln();
    if !denom.is_finite() || denom.abs() < 1e-12 {
        return y0;
    }
    let t = ((f / f0).ln() / denom).clamp(0.0, 1.0);
    y0 + t * (y1 - y0)
}

/// Log-frequency linear interpolation of a `(Hz, dB)` curve, clamped at the endpoints.
pub fn interp_log_db(curve: &[(f64, f64)], f: f64) -> f64 {
    if curve.is_empty() || !f.is_finite() || f <= 0.0 {
        return 0.0;
    }
    // Fast path for already-clean, strictly increasing curves.
    let first = curve[0];
    let last = curve[curve.len() - 1];
    let ends_ok = first.0.is_finite()
        && first.0 > 0.0
        && first.1.is_finite()
        && last.0.is_finite()
        && last.0 >= first.0
        && last.1.is_finite();
    if ends_ok {
        if f <= first.0 {
            return first.1;
        }
        if f >= last.0 {
            return last.1;
        }
        let i = curve.partition_point(|&(hz, _)| hz.is_finite() && hz < f).clamp(1, curve.len() - 1);
        let (f0, y0) = curve[i - 1];
        let (f1, y1) = curve[i];
        if f0.is_finite() && f1.is_finite() && f0 > 0.0 && f1 > f0 && y0.is_finite() && y1.is_finite() {
            let denom = (f1 / f0).ln();
            if denom.is_finite() && denom.abs() >= 1e-12 {
                let t = ((f / f0).ln() / denom).clamp(0.0, 1.0);
                return y0 + t * (y1 - y0);
            }
            return y0;
        }
    }
    // Fallback for deserialized curves with non-finite, non-positive, or unsorted points.
    let mut cleaned: Vec<(f64, f64)> =
        curve.iter().copied().filter(|&(hz, db)| hz.is_finite() && hz > 0.0 && db.is_finite()).collect();
    cleaned.sort_by(|a, b| a.0.total_cmp(&b.0));
    cleaned.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-12);
    interp_log_db_sorted(&cleaned, f)
}

/// Effective background/undrawn LF RT60 used by the planner's modal solvers.
pub fn effective_rt60_s(layout: &Layout) -> f64 {
    let raw = layout.calibration.as_ref().filter(|c| c.apply_rt60).map_or(layout.rt60_s, |c| c.base_rt60_s);
    safe_rt60(raw)
}

fn interp_rolloff_lin(curve: &[(f64, f64)], f: f64, fallback_hp: fn(f64) -> Complex64, extrap_above_hz: f64) -> f64 {
    let base = db_to_lin(interp_log_db(curve, f));
    if let Some(&(f0, _)) = curve.first() {
        if f.is_finite() && f > 0.0 && f < f0 && f0 > extrap_above_hz {
            let ref_norm = fallback_hp(f0).norm().max(1e-6);
            return base * (fallback_hp(f).norm() / ref_norm);
        }
    }
    base
}

/// Evaluate a calibrated speaker/subwoofer rolloff curve as a causal minimum-phase complex
/// transfer function `|H(f)| · exp(j φ_min(f))`, reconstructed via real-cepstrum Hilbert transform
/// on a cached uniform 0..512 Hz grid (`df = 0.5 Hz`, `N = 2048`).
fn min_phase_rolloff(
    curve: &[(f64, f64)],
    f: f64,
    fallback_hp: fn(f64) -> Complex64,
    extrap_above_hz: f64,
) -> Complex64 {
    use rustfft::num_complex::Complex64 as C;
    use std::cell::RefCell;

    if !f.is_finite() || f <= 0.0 {
        let mag = interp_rolloff_lin(curve, f.max(1e-3), fallback_hp, extrap_above_hz);
        return Complex64::new(mag, 0.0);
    }

    const N: usize = 2048;
    const DF: f64 = 0.5; // Nyquist = 512 Hz (well above 250 Hz bass band)
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ extrap_above_hz.to_bits();
    for &(hz, db) in curve {
        hash = (hash ^ hz.to_bits()).wrapping_mul(0x0100_0000_01b3);
        hash = (hash ^ db.to_bits()).wrapping_mul(0x0100_0000_01b3);
    }

    thread_local! {
        static CACHE: RefCell<Vec<(u64, Vec<f64>)>> = const { RefCell::new(Vec::new()) };
    }

    let mag = interp_rolloff_lin(curve, f, fallback_hp, extrap_above_hz);
    let phi = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some((_, phases)) = cache.iter().find(|(h, _)| *h == hash) {
            return interp_phase(phases, f, DF);
        }
        let bins = N / 2 + 1;
        let mut log_mag = vec![C::new(0.0, 0.0); bins];
        for (k, slot) in log_mag.iter_mut().enumerate() {
            let fk = (k as f64 * DF).clamp(1.0, 250.0);
            let m = interp_rolloff_lin(curve, fk, fallback_hp, extrap_above_hz).max(1e-5);
            *slot = C::new(m.ln(), 0.0);
        }
        let cep = crate::fft::irfft(log_mag, N);
        let mut folded = vec![0.0; N];
        folded[0] = cep[0];
        for i in 1..N / 2 {
            folded[i] = 2.0 * cep[i];
        }
        folded[N / 2] = cep[N / 2];
        let spec = crate::fft::rfft(&folded, N);
        let phases: Vec<f64> = spec.iter().map(|c| c.im).collect();
        let val = interp_phase(&phases, f, DF);
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((hash, phases));
        val
    });
    Complex64::from_polar(mag, phi)
}

#[inline]
fn interp_phase(phases: &[f64], f: f64, df: f64) -> f64 {
    if phases.is_empty() {
        return 0.0;
    }
    let idx = (f / df).clamp(0.0, (phases.len() - 1) as f64);
    let i0 = idx.floor() as usize;
    let i1 = (i0 + 1).min(phases.len() - 1);
    let t = idx - i0 as f64;
    phases[i0] + (phases[i1] - phases[i0]) * t
}

/// Complex source filters `(g_main, g_sub)` incorporating optional measured calibration curves.
///
/// When a role has an active measured curve, its smooth ½-octave causal minimum-phase response
/// replaces the default 45 Hz bookshelf HPF (mains) or 22 Hz sub HPF (subs) inside the measured
/// band so roll-off is never double-counted while preserving crossover phase accuracy. If the
/// measured band starts above deep bass (`> 35 Hz` mains / `> 28 Hz` subs), the default roll-off
/// slope continues smoothly below it.
pub(super) fn source_factors_for_cal(
    cal: Option<&RoomCalibration>,
    f: f64,
    n_mains: usize,
    n_subs: usize,
    crossover_hz: f64,
    mode: CrossoverFilterMode,
    align_dt: f64,
) -> (Complex64, Complex64) {
    let fc = safe_xover(crossover_hz);
    let has_sub = n_subs > 0;
    let main_scale = if has_sub && n_mains > 0 { 1.0 / n_mains as f64 } else { 1.0 };
    let sub_scale = if has_sub && n_mains > 0 { 1.0 / n_subs as f64 } else { 1.0 };
    let (main_delay, sub_delay) = if align_dt >= 0.0 {
        (Complex64::new(1.0, 0.0), Complex64::from_polar(1.0, -2.0 * PI * f * align_dt))
    } else {
        (Complex64::from_polar(1.0, -2.0 * PI * f * (-align_dt)), Complex64::new(1.0, 0.0))
    };
    let mains_curve = cal.and_then(RoomCalibration::active_mains_corr);
    let main_rolloff = match mains_curve {
        Some(c) => min_phase_rolloff(c, f, bookshelf_hp, 35.0),
        None => bookshelf_hp(f),
    };
    let g_main = match (has_sub, mode) {
        (true, CrossoverFilterMode::Lr24Both) => {
            Xover::HighPass(fc).response(f) * main_rolloff * main_delay * main_scale
        }
        (true, CrossoverFilterMode::MainsFullRange) => main_rolloff * main_delay * main_scale,
        (false, _) => main_rolloff * main_scale,
    };
    let sub_rolloff = match cal.and_then(RoomCalibration::active_subs_corr) {
        Some(c) => min_phase_rolloff(c, f, sub_hp, 28.0),
        None => sub_hp(f),
    };
    let g_sub = Xover::LowPass(fc).response(f) * sub_rolloff * sub_delay * sub_scale;
    (g_main, g_sub)
}

/// Solve for the background `base_rt60_s` in `[0.05, 5.0]` s so `ModalModel(room, base_rt60_s)`
/// with `objects` / `types` damping matches `target_rt60_s` via [`crate::treatment::effective_lf_rt60`].
///
/// Returns `(base_rt60_s, clamped)`.
pub fn solve_base_rt60_for_wall(
    room: RoomDims,
    wall: super::WallConstruction,
    objects: &[RoomObject],
    types: &[PanelType],
    target_rt60_s: f64,
) -> (f64, bool) {
    let target = safe_rt60(target_rt60_s);
    let room = safe_room(room);
    let has_bay_glass = room.bay.is_some() || room.extra_bays.iter().any(Option::is_some);
    let has_wall_damping = matches!(wall, super::WallConstruction::Drywall | super::WallConstruction::OpenTimber);
    let has_damping = has_wall_damping
        || has_bay_glass
        || objects.iter().any(|o| {
            !o.disabled
                && (o.kind.is_treatment()
                    || matches!(
                        o.kind,
                        super::ObjectKind::Door | super::ObjectKind::Window | super::ObjectKind::Opening
                    ))
        });
    if !has_damping {
        return (target, false);
    }
    let base_model = ModalModel::new(room, MODAL_MAX_HZ, target, SPEED_OF_SOUND);
    let eval = |base_rt: f64| -> f64 {
        let mut m = base_model.with_rt60(base_rt);
        super::wall_construction::apply_wall_model(&mut m, wall);
        crate::treatment::apply_modal_damping_typed(&mut m, objects, types);
        crate::treatment::effective_lf_rt60(&m)
    };
    let (lo_lim, hi_lim) = (0.05_f64, 5.0_f64);
    if eval(lo_lim) > target {
        return (lo_lim, true);
    }
    if eval(hi_lim) < target {
        return (hi_lim, true);
    }
    // Bisect in log-RT60 space; effective_lf_rt60 is monotonically non-decreasing in base_rt.
    let (mut lo, mut hi) = (lo_lim.ln(), hi_lim.ln());
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if eval(mid.exp()) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    ((0.5 * (lo + hi)).exp().clamp(lo_lim, hi_lim), false)
}

pub fn solve_base_rt60(room: RoomDims, objects: &[RoomObject], types: &[PanelType], target_rt60_s: f64) -> (f64, bool) {
    solve_base_rt60_for_wall(room, super::WallConstruction::Standard, objects, types, target_rt60_s)
}

fn average_and_center(grid: &[f64], curves: &[&Vec<f64>], norm_band: (f64, f64)) -> Vec<(f64, f64)> {
    if curves.is_empty() || grid.is_empty() {
        return Vec::new();
    }
    let mut avg: Vec<(f64, f64)> = grid
        .iter()
        .enumerate()
        .filter_map(|(i, &f)| {
            let mut sum = 0.0;
            let mut n = 0usize;
            for c in curves {
                if let Some(&v) = c.get(i).filter(|v| v.is_finite()) {
                    sum += v;
                    n += 1;
                }
            }
            (n > 0).then_some((f, sum / n as f64))
        })
        .collect();
    if avg.is_empty() {
        return Vec::new();
    }
    let in_band: Vec<f64> =
        avg.iter().filter(|&&(f, _)| f >= norm_band.0 && f <= norm_band.1).map(|&(_, db)| db).collect();
    let offset = if !in_band.is_empty() {
        in_band.iter().sum::<f64>() / in_band.len() as f64
    } else {
        avg.iter().map(|&(_, db)| db).sum::<f64>() / avg.len() as f64
    };
    for (_, db) in &mut avg {
        *db = (*db - offset).clamp(CORR_MIN_DB, CORR_MAX_DB);
    }
    avg
}

/// Build a [`RoomCalibration`] from a completed Measure-tab [`RoomFit`].
///
/// `roles` maps output channel index to speaker [`Role`] so main speakers and subwoofers are
/// averaged and normalized separately. `objects` and `types` are the planner's currently drawn
/// treatment/openings so `base_rt60_s` does not double-count their damping.
#[allow(clippy::too_many_arguments)]
pub fn build_calibration_from_fit_with_wall(
    fit: &RoomFit,
    roles: &BTreeMap<usize, Role>,
    wall: super::WallConstruction,
    objects: &[RoomObject],
    types: &[PanelType],
    source_position: impl Into<String>,
    band_hz: (f64, f64),
    captured_unix: u64,
) -> RoomCalibration {
    let mut main_curves: Vec<&Vec<f64>> = Vec::new();
    let mut sub_curves: Vec<&Vec<f64>> = Vec::new();
    for (ch, corr) in &fit.corrections {
        match roles.get(ch) {
            Some(r) if r.is_sub() => sub_curves.push(corr),
            Some(Role::Left | Role::Right | Role::Center | Role::Other) => main_curves.push(corr),
            _ => {}
        }
    }
    let band_lo = fit.grid.first().copied().unwrap_or(band_hz.0);
    let band_hi = fit.grid.last().copied().unwrap_or(band_hz.1);
    let mains_corr_db = average_and_center(&fit.grid, &main_curves, (60.0_f64.max(band_lo), 200.0_f64.min(band_hi)));
    let subs_corr_db = average_and_center(&fit.grid, &sub_curves, (30.0_f64.max(band_lo), 80.0_f64.min(band_hi)));
    let measured_rt60_s = safe_rt60(fit.model.rt60_s);
    let (base_rt60_s, rt60_clamped) =
        solve_base_rt60_for_wall(fit.geometry.room, wall, objects, types, measured_rt60_s);
    RoomCalibration {
        source_position: source_position.into(),
        captured_unix,
        matched_room: fit.geometry.room.normalized(),
        measured_rt60_s,
        base_rt60_s,
        rt60_clamped,
        residual_db: if fit.residual_db.is_finite() { fit.residual_db.clamp(0.0, 60.0) } else { 0.0 },
        band_hz: (band_lo, band_hi),
        mains_corr_db,
        subs_corr_db,
        apply_rt60: true,
        apply_curve: true,
    }
    .sanitized()
}

pub fn build_calibration_from_fit(
    fit: &RoomFit,
    roles: &BTreeMap<usize, Role>,
    objects: &[RoomObject],
    types: &[PanelType],
    source_position: impl Into<String>,
    band_hz: (f64, f64),
    captured_unix: u64,
) -> RoomCalibration {
    build_calibration_from_fit_with_wall(
        fit,
        roles,
        super::WallConstruction::Standard,
        objects,
        types,
        source_position,
        band_hz,
        captured_unix,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::{LayoutPreset, ObjectKind};

    #[test]
    fn solve_base_rt60_avoids_double_counting_bass_traps() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let (no_obj_rt, clamped) = solve_base_rt60(room, &[], &[], 0.35);
        assert!(!clamped);
        assert!((no_obj_rt - 0.35).abs() < 1e-6);

        let traps = vec![
            RoomObject::sized(ObjectKind::Soffit, 0.25, 0.25, 0.5, 0.5),
            RoomObject::sized(ObjectKind::Soffit, 4.25, 0.25, 0.5, 0.5),
            RoomObject::sized(ObjectKind::Soffit, 0.25, 5.75, 0.5, 0.5),
            RoomObject::sized(ObjectKind::Soffit, 4.25, 5.75, 0.5, 0.5),
        ];
        let (base_rt, clamped) = solve_base_rt60(room, &traps, &[], 0.35);
        assert!(!clamped, "expected feasible base RT60 with four corner traps");
        assert!(base_rt > 0.35, "background RT60 ({base_rt:.3}) must exceed total measured 0.35 s");

        let mut model = ModalModel::new(room, MODAL_MAX_HZ, base_rt, SPEED_OF_SOUND);
        crate::treatment::apply_modal_damping_typed(&mut model, &traps, &[]);
        let eff = crate::treatment::effective_lf_rt60(&model);
        assert!((eff - 0.35).abs() < 0.005, "effective RT60 {eff:.4} should match target 0.35");
    }

    #[test]
    fn source_factors_replace_default_rolloff_without_double_hpf() {
        let flat_cal = RoomCalibration {
            mains_corr_db: vec![(20.0, 0.0), (250.0, 0.0)],
            subs_corr_db: vec![(20.0, 0.0), (250.0, 0.0)],
            apply_curve: true,
            ..RoomCalibration::default()
        };
        let (gm_flat, gs_flat) =
            source_factors_for_cal(Some(&flat_cal), 25.0, 2, 0, 80.0, CrossoverFilterMode::Lr24Both, 0.0);
        let (gm_def, _) = source_factors_for_cal(None, 25.0, 2, 0, 80.0, CrossoverFilterMode::Lr24Both, 0.0);
        assert!((gm_flat.norm() - 1.0).abs() < 1e-6, "measured flat curve should not apply 45 Hz HPF");
        assert!(gm_def.norm() < 0.4, "uncalibrated mains should apply 45 Hz HPF");
        assert!(gs_flat.norm().is_finite());

        // With a subwoofer and Lr24Both, the crossover HPF still applies on top of the measured curve.
        let (gm_xo, gs_xo) =
            source_factors_for_cal(Some(&flat_cal), 20.0, 2, 1, 80.0, CrossoverFilterMode::Lr24Both, 0.0);
        let expected_sub = Xover::LowPass(80.0).response(20.0).norm();
        assert!(gm_xo.norm() < 0.05);
        assert!(
            (gs_xo.norm() - expected_sub).abs() < 1e-6,
            "measured flat sub ({:.6}) should match LPF without 22 Hz HPF ({expected_sub:.6})",
            gs_xo.norm()
        );
    }

    #[test]
    fn calibration_round_trips_and_defaults_none_on_old_layouts() {
        let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        let old_json = serde_json::to_string(&lay).unwrap();
        assert!(!old_json.contains("calibration"), "None calibration should be omitted from JSON");
        let parsed_old: Layout = serde_json::from_str(&old_json).unwrap();
        assert!(parsed_old.calibration.is_none());

        let cal = RoomCalibration {
            source_position: "Pos 2".into(),
            measured_rt60_s: 0.36,
            base_rt60_s: 0.44,
            residual_db: 1.8,
            mains_corr_db: vec![(30.0, -50.0), (100.0, 0.0), (200.0, 25.0)],
            ..RoomCalibration::default()
        }
        .sanitized();
        assert_eq!(cal.mains_corr_db[0].1, CORR_MIN_DB);
        assert_eq!(cal.mains_corr_db[2].1, CORR_MAX_DB);
        assert_eq!(cal.quality_kind(), 1);
        assert!(cal.matches_room(lay.room));
        assert!(!cal.matches_room(RoomDims::new(5.0, 6.0, 2.6)));
        lay.calibration = Some(cal);
        let back: Layout = serde_json::from_str(&serde_json::to_string(&lay).unwrap()).unwrap();
        assert_eq!(back.calibration, lay.calibration);
    }

    #[test]
    fn build_calibration_normalizes_mains_and_subs_separately() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let geom = crate::room::Geometry {
            room,
            listener: crate::room::Point3::new(2.25, 3.6, 1.1),
            speakers: BTreeMap::new(),
        };
        let grid = vec![30.0, 50.0, 80.0, 120.0, 180.0];
        let mut corrections = BTreeMap::new();
        corrections.insert(0, vec![-12.0, -8.0, -6.0, -6.0, -6.0]);
        corrections.insert(1, vec![-10.0, -8.0, -6.0, -6.0, -6.0]);
        corrections.insert(2, vec![10.0, 10.0, 10.0, 6.0, 4.0]);
        let fit = RoomFit {
            geometry: geom,
            model: ModalModel::new(room, 200.0, 0.42, SPEED_OF_SOUND),
            grid,
            corrections,
            residual_db: 2.1,
        };
        let mut roles = BTreeMap::new();
        roles.insert(0, Role::Left);
        roles.insert(1, Role::Right);
        roles.insert(2, Role::Sub);
        let cal = build_calibration_from_fit(&fit, &roles, &[], &[], "Position 1", (25.0, 250.0), 1234);
        assert!((cal.measured_rt60_s - 0.42).abs() < 1e-6);
        assert_eq!(cal.mains_corr_db.len(), 5);
        assert_eq!(cal.subs_corr_db.len(), 5);
        // Mains centered over [60, 200] -> mean of [-6, -6, -6] removed -> 0 dB at 80..180 Hz.
        assert!(cal.mains_corr_db[2].1.abs() < 1e-6);
        // Subs centered over [30, 80] -> mean of [10, 10, 10] removed -> 0 dB at 30..80 Hz.
        assert!(cal.subs_corr_db[0].1.abs() < 1e-6);
        assert!((cal.subs_corr_db[4].1 - (-6.0)).abs() < 1e-6);
    }

    #[test]
    fn band_limited_calibration_extrapolates_lf_rolloff_and_ignores_bay_drapes() {
        let high_band_cal = RoomCalibration {
            mains_corr_db: vec![(55.0, 0.0), (200.0, 0.0)],
            apply_curve: true,
            ..RoomCalibration::default()
        };
        let (gm_at_25, _) =
            source_factors_for_cal(Some(&high_band_cal), 25.0, 2, 0, 80.0, CrossoverFilterMode::Lr24Both, 0.0);
        let (gm_at_55, _) =
            source_factors_for_cal(Some(&high_band_cal), 55.0, 2, 0, 80.0, CrossoverFilterMode::Lr24Both, 0.0);
        assert!((gm_at_55.norm() - 1.0).abs() < 1e-6);
        assert!(gm_at_25.norm() < 0.4, "must continue rolloff below 55 Hz measured floor, got {:.3}", gm_at_25.norm());

        let bay_a = crate::room::Bay::new(crate::room::SlopeWall::Back);
        let mut bay_b = bay_a;
        bay_b.glass.drapes = crate::planner::Drapes::Heavy;
        bay_b.glass.drapes_closed = true;
        let ra = RoomDims::new(4.5, 6.6, 2.6).with_bay(Some(bay_a));
        let rb = RoomDims::new(4.5, 6.6, 2.6).with_bay(Some(bay_b));
        assert!(rooms_match(ra, rb), "drapes change must not flag geometry mismatch");

        let (base_bay, clamped) = solve_base_rt60(ra, &[], &[], 0.35);
        assert!(!clamped);
        assert!(base_bay > 0.35, "bay glass damping must be compensated (base {base_bay:.4})");
    }
}
