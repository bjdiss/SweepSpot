//! Subwoofer crossover, per-sub auto-alignment, and auto-crossover optimization for the Room planner.

use super::{
    bass_roles, bookshelf_hp, listener_facing, safe_xover, score_from_powers, smooth_sixth_oct, snap8,
    speaker_bass_pos_in, sub_driver_wall_gap_in, sub_hp, sub_wall_loading_factor, BassGrid, BassRole, Layout,
    PlannedSpeaker, RoomKernel, FINE_POINTS, OUT_POINTS, SPEED_OF_SOUND,
};
use crate::room::{Point3, RoomDims};
use crate::score::EqPlan;
use crate::sub_config::{CrossoverFilterMode, SubHardwareReadout, SubTune};
use crate::sum::Xover;
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

/// Standard crossover candidates tested when `Layout::auto_crossover` is enabled, Hz.
pub const PLANNER_AUTO_CROSSOVERS_HZ: [f64; 7] = [50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 120.0];

/// Acoustic time-of-flight delay `dt` (s) aligning mean sub arrival with mean main arrival at `seat`.
pub(super) fn sub_align_dt_by(seat: Point3, speakers: &[PlannedSpeaker], pos_of: impl Fn(usize) -> Point3) -> f64 {
    let (roles, n_mains, n_subs) = bass_roles(speakers);
    if n_mains == 0 || n_subs == 0 {
        return 0.0;
    }
    let (mut m_sum, mut s_sum) = (0.0, 0.0);
    for (i, &role) in roles.iter().enumerate() {
        match role {
            BassRole::Main => m_sum += pos_of(i).dist(&seat),
            BassRole::Sub => s_sum += pos_of(i).dist(&seat),
            BassRole::None => {}
        }
    }
    (m_sum / n_mains as f64 - s_sum / n_subs as f64) / SPEED_OF_SOUND
}

pub(super) fn sub_align_dt(room: RoomDims, seat: Point3, speakers: &[PlannedSpeaker]) -> f64 {
    let axis = snap8(listener_facing(seat, speakers));
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    sub_align_dt_by(seat, speakers, |i| speaker_bass_pos_in(room, &walls, axis, &speakers[i]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SubEvalMode {
    Fixed,
    AlignFast,
    FullAuto,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlannedSubAlignment {
    pub speaker_index: usize,
    pub delay_ms: f64,
    pub total_delay_ms: f64,
    pub invert: bool,
    pub tune_phase_deg: f64,
    pub gain_db: f64,
    pub distance_m: f64,
    pub avr_distance_m: f64,
    pub phase_deg: f64,
}

impl PlannedSubAlignment {
    pub fn tune(self) -> SubTune {
        SubTune { delay_ms: self.delay_ms, invert: false, phase_deg: self.tune_phase_deg, gain_db: self.gain_db }
            .clamped()
    }
}

/// Complete bass evaluation result for a Room planner layout.
pub(super) struct PlannerSubResult {
    pub bass_01: f64,
    pub rough_db: f64,
    pub consistency_01: Option<f64>,
    pub area_db: [f64; OUT_POINTS],
    pub seat_spread_raw: Option<([f64; OUT_POINTS], [f64; OUT_POINTS])>,
    pub effective_crossover_hz: f64,
    pub alignments: Vec<PlannedSubAlignment>,
    pub rms_before_db: Option<f64>,
    pub efficiency_before_db: Option<f64>,
    pub efficiency_after_db: Option<f64>,
}

/// Complex source filters `(g_main, g_sub)` at frequency `f` (Hz) for a crossover mode and
/// geometric time-of-flight alignment `align_dt` (seconds).
pub(super) fn source_factors_for_mode(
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
    let g_main = match (has_sub, mode) {
        (true, CrossoverFilterMode::Lr24Both) => Xover::HighPass(fc).response(f) * main_delay * main_scale,
        (true, CrossoverFilterMode::MainsFullRange) => bookshelf_hp(f) * main_delay * main_scale,
        (false, _) => bookshelf_hp(f) * main_scale,
    };
    let g_sub = Xover::LowPass(fc).response(f) * sub_hp(f) * sub_delay * sub_scale;
    (g_main, g_sub)
}

struct PrecomputedModal {
    n_mains: usize,
    sub_indices: Vec<usize>,
    align_dt: f64,
    h_main: Vec<[Complex64; FINE_POINTS]>,
    h_subs: Vec<Vec<[Complex64; FINE_POINTS]>>,
}

impl PrecomputedModal {
    fn compute(
        kernel: &RoomKernel,
        speakers: &[PlannedSpeaker],
        pts: &[Point3],
        use_delay: bool,
        grid: &BassGrid,
    ) -> Self {
        let room = kernel.model.room;
        let (b_roles, n_mains, n_subs) = bass_roles(speakers);
        let sub_indices: Vec<usize> =
            b_roles.iter().enumerate().filter(|(_, r)| matches!(r, BassRole::Sub)).map(|(i, _)| i).collect();
        let align_dt = if !use_delay || pts.is_empty() { 0.0 } else { sub_align_dt(room, pts[0], speakers) };
        let axis = if pts.is_empty() { (0.0, -1.0) } else { snap8(listener_facing(pts[0], speakers)) };
        let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
        let n_modes = kernel.model.modes.len();
        let mut tx = vec![0.0; kernel.nx_count];
        let mut ty = vec![0.0; kernel.ny_count];
        let mut tz = vec![0.0; kernel.nz_count];
        let mut shp = vec![0.0; n_modes];

        let mut w_main = vec![0.0; n_modes];
        let mut w_subs: Vec<Vec<f64>> = Vec::with_capacity(n_subs);
        let mut sub_loads: Vec<[Complex64; FINE_POINTS]> = Vec::with_capacity(n_subs);
        for (sp, &br) in speakers.iter().zip(&b_roles) {
            match br {
                BassRole::Main => {
                    kernel.shapes_into(sp.bass_pos(), &mut shp, &mut tx, &mut ty, &mut tz);
                    for (d, &s) in w_main.iter_mut().zip(&shp) {
                        *d += s;
                    }
                }
                BassRole::Sub => {
                    let mut s_vec = vec![0.0; n_modes];
                    let pos = speaker_bass_pos_in(room, &walls, axis, sp);
                    let gap = sub_driver_wall_gap_in(room, &walls, axis, sp).1;
                    kernel.shapes_into(pos, &mut s_vec, &mut tx, &mut ty, &mut tz);
                    w_subs.push(s_vec);
                    sub_loads.push(std::array::from_fn(|fi| sub_wall_loading_factor(grid.fine[fi], sp.depth(), gap)));
                }
                BassRole::None => {}
            }
        }

        let mut h_main = if n_mains > 0 { Vec::with_capacity(pts.len()) } else { Vec::new() };
        let mut h_subs: Vec<Vec<[Complex64; FINE_POINTS]>> =
            (0..n_subs).map(|_| Vec::with_capacity(pts.len())).collect();
        let mut r_shp = vec![0.0; n_modes];
        // Door trial: each source's side of the doors' part, once (empty with the trial off).
        let d_main = if n_mains > 0 { kernel.door_sums(&w_main) } else { Vec::new() };
        let d_subs: Vec<Vec<Complex64>> = w_subs.iter().map(|ws| kernel.door_sums(ws)).collect();

        for &pt in pts {
            kernel.shapes_into(pt, &mut r_shp, &mut tx, &mut ty, &mut tz);
            let d_pt = kernel.door_sums(&r_shp);
            if n_mains > 0 {
                h_main.push(sum_modes(kernel, &r_shp, &w_main, n_modes, &d_pt, &d_main));
            }
            for (si, ws) in w_subs.iter().enumerate() {
                let mut arr = sum_modes(kernel, &r_shp, ws, n_modes, &d_pt, &d_subs[si]);
                for (dst, &load) in arr.iter_mut().zip(&sub_loads[si]) {
                    *dst *= load;
                }
                h_subs[si].push(arr);
            }
        }

        Self { n_mains, sub_indices, align_dt, h_main, h_subs }
    }
}

/// `h[f] = Σₘ r_shp[m] · w[m] · K[f, m]`, less the doors' part for [`RoomKernel::door_sums`] of
/// the receiver (`r_door`) and of the source weights (`s_door`).
fn sum_modes(
    kernel: &RoomKernel,
    r_shp: &[f64],
    w: &[f64],
    n_modes: usize,
    r_door: &[Complex64],
    s_door: &[Complex64],
) -> [Complex64; FINE_POINTS] {
    let mut arr = [Complex64::new(0.0, 0.0); FINE_POINTS];
    for (fi, dst) in arr.iter_mut().enumerate() {
        let kr = &kernel.k_re[fi * n_modes..(fi + 1) * n_modes];
        let ki = &kernel.k_im[fi * n_modes..(fi + 1) * n_modes];
        let (mut re, mut im) = (0.0, 0.0);
        for m in 0..n_modes {
            let c = r_shp[m] * w[m];
            re += c * kr[m];
            im += c * ki[m];
        }
        *dst = Complex64::new(re, im);
    }
    kernel.subtract_doors(r_door, s_door, &mut arr);
    arr
}

struct EvalMetrics {
    bass_01: f64,
    rough_db: f64,
    consistency_01: Option<f64>,
    area_db: [f64; OUT_POINTS],
    seat_spread_raw: Option<([f64; OUT_POINTS], [f64; OUT_POINTS])>,
    eff_db: f64,
    cost: f64,
}

#[allow(clippy::too_many_arguments)]
fn eval_tunes(
    pre: &PrecomputedModal,
    fc: f64,
    mode: CrossoverFilterMode,
    tunes: &[SubTune],
    seat_w: &[f64],
    eq: EqPlan,
    target_db: &[f64; OUT_POINTS],
    grid: &BassGrid,
) -> EvalMetrics {
    let n_subs = pre.sub_indices.len();
    let n_pts = if pre.n_mains > 0 { pre.h_main.len() } else { pre.h_subs.first().map_or(0, Vec::len) };
    if n_pts == 0 {
        return EvalMetrics {
            bass_01: 0.0,
            rough_db: 0.0,
            consistency_01: None,
            area_db: [0.0; OUT_POINTS],
            seat_spread_raw: None,
            eff_db: 0.0,
            cost: 0.0,
        };
    }

    let mut g_main = [Complex64::new(0.0, 0.0); FINE_POINTS];
    let mut g_sub_base = [Complex64::new(0.0, 0.0); FINE_POINTS];
    for (fi, &f) in grid.fine.iter().enumerate() {
        let (gm, gs) = source_factors_for_mode(f, pre.n_mains, n_subs, fc, mode, pre.align_dt);
        g_main[fi] = gm;
        g_sub_base[fi] = gs;
    }

    let mut g_subs: Vec<[Complex64; FINE_POINTS]> = Vec::with_capacity(n_subs);
    for s in 0..n_subs {
        let t = tunes.get(s).copied().unwrap_or_default().clamped();
        let mut arr = [Complex64::new(0.0, 0.0); FINE_POINTS];
        for (fi, &f) in grid.fine.iter().enumerate() {
            arr[fi] = g_sub_base[fi] * t.factor(f);
        }
        g_subs.push(arr);
    }

    let mut area_power = [0.0; FINE_POINTS];
    let mut point_curves = [[0.0; OUT_POINTS]; 5];
    let (xo_lo, xo_hi) = (fc / 1.6, fc * 1.6);
    let (mut eff_sum, mut eff_w) = (0.0, 0.0);

    for pi in 0..n_pts {
        let w = seat_w.get(pi).copied().unwrap_or(1.0 / n_pts as f64);
        let mut pt_power = [0.0; FINE_POINTS];
        for fi in 0..FINE_POINTS {
            let mut sum = Complex64::new(0.0, 0.0);
            let mut inc = 0.0;
            if pre.n_mains > 0 {
                let vm = pre.h_main[pi][fi] * g_main[fi];
                sum += vm;
                inc += vm.norm_sqr();
            }
            for (h_sub, g_sub) in pre.h_subs.iter().zip(&g_subs) {
                let vs = h_sub[pi][fi] * g_sub[fi];
                sum += vs;
                inc += vs.norm_sqr();
            }
            let pw = sum.norm_sqr();
            pt_power[fi] = pw;
            area_power[fi] += pw * w;

            let f = grid.fine[fi];
            if f >= xo_lo && f <= xo_hi && inc > 1e-30 && w > 0.0 {
                eff_sum += w * (10.0 * (pw.max(1e-30) / inc).log10()).max(-20.0);
                eff_w += w;
            }
        }
        if n_pts > 1 {
            if let Some(slot) = point_curves.get_mut(pi) {
                *slot = smooth_sixth_oct(&pt_power);
            }
        }
    }

    let n_c = n_pts.min(5);
    let (bass_01, rough_db, consistency_01, area_db) =
        score_from_powers(&area_power, &point_curves[..n_c], &seat_w[..n_c], eq, target_db, n_subs > 0, grid);
    let active_seats: Vec<usize> = (0..n_c).filter(|&i| seat_w.get(i).copied().unwrap_or(0.0) > 1e-6).collect();
    let seat_spread_raw = (active_seats.len() >= 2).then(|| {
        let mut lo = [f64::INFINITY; OUT_POINTS];
        let mut hi = [f64::NEG_INFINITY; OUT_POINTS];
        for &pi in &active_seats {
            for i in 0..OUT_POINTS {
                lo[i] = lo[i].min(point_curves[pi][i]);
                hi[i] = hi[i].max(point_curves[pi][i]);
            }
        }
        (lo, hi)
    });
    let eff_db = if eff_w > 1e-12 { eff_sum / eff_w } else { 0.0 };
    let cons_pen = consistency_01.map_or(0.0, |c| (1.0 - c) * 2.5);
    let delay_pen: f64 = tunes.iter().map(|t| 0.015 * t.delay_ms.abs()).sum();
    let gain_pen: f64 = tunes.iter().map(|t| 0.02 * t.gain_db.abs()).sum();
    let cost = rough_db + cons_pen - 0.35 * eff_db + delay_pen + gain_pen;

    EvalMetrics { bass_01, rough_db, consistency_01, area_db, seat_spread_raw, eff_db, cost }
}

#[allow(clippy::too_many_arguments)]
fn optimize_sub_tunes(
    pre: &PrecomputedModal,
    fc: f64,
    mode: CrossoverFilterMode,
    use_delay: bool,
    fast: bool,
    seat_w: &[f64],
    eq: EqPlan,
    target_db: &[f64; OUT_POINTS],
    grid: &BassGrid,
) -> (Vec<SubTune>, EvalMetrics, EvalMetrics) {
    let n_subs = pre.sub_indices.len();
    let mut tunes = vec![SubTune::default(); n_subs];
    let before = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
    if n_subs == 0 || (pre.n_mains == 0 && n_subs < 2) {
        let after = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
        return (tunes, before, after);
    }

    let mut best_m = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
    let rel_gains: &[f64] = match (n_subs > 1, fast) {
        (true, true) => &[-3.0, 0.0, 3.0],
        (true, false) => &[-6.0, -3.0, 0.0, 3.0],
        (false, _) => &[0.0],
    };
    let rounds = if n_subs > 1 && !fast { 2 } else { 1 };

    for _ in 0..rounds {
        let mut improved = false;
        for s in 0..n_subs {
            let start_tune = tunes[s];
            let mut best_t = start_tune;

            if use_delay {
                let d_step = if fast { 2 } else { 1 };
                for &phase_deg in &[0.0, 180.0] {
                    for di in (-15..=15).step_by(d_step) {
                        let delay_ms = di as f64;
                        for &gain_db in rel_gains {
                            tunes[s] = SubTune { delay_ms, invert: false, phase_deg, gain_db };
                            let m = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
                            if m.cost < best_m.cost - 1e-6 {
                                best_m = m;
                                best_t = tunes[s];
                            }
                        }
                    }
                }
                if !fast {
                    let center = best_t.delay_ms;
                    for step in -5..=5 {
                        let delay_ms = (center + step as f64 * 0.25).clamp(-15.0, 15.0);
                        tunes[s] = SubTune { delay_ms, ..best_t };
                        let m = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
                        if m.cost < best_m.cost - 1e-6 {
                            best_m = m;
                            best_t = tunes[s];
                        }
                    }
                }
            } else {
                let (n_ph, ph_step) = if fast { (12, 30) } else { (24, 15) };
                for pi in 0..n_ph {
                    let phase_deg = (pi * ph_step) as f64;
                    for &gain_db in rel_gains {
                        tunes[s] = SubTune { delay_ms: 0.0, invert: false, phase_deg, gain_db };
                        let m = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
                        if m.cost < best_m.cost - 1e-6 {
                            best_m = m;
                            best_t = tunes[s];
                        }
                    }
                }
                if !fast {
                    let center_ph = best_t.phase_deg;
                    for step in -4..=4 {
                        let phase_deg = (center_ph + step as f64 * 3.0).rem_euclid(360.0);
                        tunes[s] = SubTune { delay_ms: 0.0, invert: false, phase_deg, ..best_t };
                        let m = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
                        if m.cost < best_m.cost - 1e-6 {
                            best_m = m;
                            best_t = tunes[s];
                        }
                    }
                }
            }

            tunes[s] = best_t.clamped();
            if tunes[s] != start_tune {
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }

    if pre.n_mains > 0 {
        let base_tunes = tunes.clone();
        let mut best_trim = 0.0;
        let (t_lo, t_hi, t_step) = if fast { (-4, 4, 1.5) } else { (-12, 12, 0.5) };
        for ti in t_lo..=t_hi {
            let trim = ti as f64 * t_step;
            for (dst, src) in tunes.iter_mut().zip(&base_tunes) {
                *dst = SubTune { gain_db: src.gain_db + trim, ..*src }.clamped();
            }
            let m = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
            if m.cost < best_m.cost - 1e-6 {
                best_m = m;
                best_trim = trim;
            }
        }
        for (dst, src) in tunes.iter_mut().zip(&base_tunes) {
            *dst = SubTune { gain_db: src.gain_db + best_trim, ..*src }.clamped();
        }
    }

    let after = eval_tunes(pre, fc, mode, &tunes, seat_w, eq, target_db, grid);
    (tunes, before, after)
}

pub(super) fn eval_bass_for_layout(
    kernel: &RoomKernel,
    layout: &Layout,
    pts: &[Point3],
    target_db: &[f64; OUT_POINTS],
    grid: &BassGrid,
    eval_mode: SubEvalMode,
) -> PlannerSubResult {
    eval_bass_for_layout_with_hint(kernel, layout, pts, target_db, grid, eval_mode, None)
}

pub(super) fn eval_bass_for_layout_with_hint(
    kernel: &RoomKernel,
    layout: &Layout,
    pts: &[Point3],
    target_db: &[f64; OUT_POINTS],
    grid: &BassGrid,
    eval_mode: SubEvalMode,
    crossover_hint_hz: Option<f64>,
) -> PlannerSubResult {
    let fixed_fc = if eval_mode == SubEvalMode::AlignFast && layout.auto_crossover {
        crossover_hint_hz.map_or_else(|| safe_xover(layout.crossover_hz), safe_xover)
    } else {
        safe_xover(layout.crossover_hz)
    };
    if layout.speakers.is_empty() || pts.is_empty() {
        return PlannerSubResult {
            bass_01: 0.0,
            rough_db: 0.0,
            consistency_01: None,
            area_db: [0.0; OUT_POINTS],
            seat_spread_raw: None,
            effective_crossover_hz: fixed_fc,
            alignments: Vec::new(),
            rms_before_db: None,
            efficiency_before_db: None,
            efficiency_after_db: None,
        };
    }

    let seat_w_arr = crate::seat_weights::normalize(layout.seat_weights, pts.len());
    let seat_w = &seat_w_arr[..pts.len().min(5)];
    let use_delay = layout.sub_use_delay;
    let pre = PrecomputedModal::compute(kernel, &layout.speakers, pts, use_delay, grid);
    let n_subs = pre.sub_indices.len();
    let mode = layout.crossover_mode;
    let room = kernel.model.room;
    let axis = snap8(listener_facing(pts[0], &layout.speakers));
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };

    let build_alignments = |tunes: &[SubTune], fc: f64| -> Vec<PlannedSubAlignment> {
        let seat = pts[0];
        let mean_sub_dist = if pre.sub_indices.is_empty() {
            0.0
        } else {
            pre.sub_indices
                .iter()
                .map(|&idx| speaker_bass_pos_in(room, &walls, axis, &layout.speakers[idx]).dist(&seat))
                .sum::<f64>()
                / pre.sub_indices.len() as f64
        };
        pre.sub_indices
            .iter()
            .enumerate()
            .map(|(k, &sp_idx)| {
                let mut t = tunes.get(k).copied().unwrap_or_default().clamped();
                if !use_delay {
                    t.delay_ms = 0.0;
                }
                let tune_phase_deg = t.effective_phase_deg();
                let dist_m = speaker_bass_pos_in(room, &walls, axis, &layout.speakers[sp_idx]).dist(&seat);
                let total_delay_ms = if use_delay { pre.align_dt * 1e3 + t.delay_ms } else { 0.0 };
                let hw_avr = SubHardwareReadout::compute(t.delay_ms, fc, SPEED_OF_SOUND, Some(mean_sub_dist));
                let hw_tot = SubHardwareReadout::compute(total_delay_ms, fc, SPEED_OF_SOUND, None);
                PlannedSubAlignment {
                    speaker_index: sp_idx,
                    delay_ms: t.delay_ms,
                    total_delay_ms,
                    invert: (tune_phase_deg - 180.0).abs() < 0.5,
                    tune_phase_deg,
                    gain_db: t.gain_db,
                    distance_m: dist_m,
                    avr_distance_m: hw_avr.avr_distance_m.unwrap_or(mean_sub_dist),
                    phase_deg: hw_tot.phase_deg,
                }
            })
            .collect()
    };

    if n_subs == 0 {
        let m = eval_tunes(&pre, fixed_fc, mode, &[], seat_w, layout.eq, target_db, grid);
        return PlannerSubResult {
            bass_01: m.bass_01,
            rough_db: m.rough_db,
            consistency_01: m.consistency_01,
            area_db: m.area_db,
            seat_spread_raw: m.seat_spread_raw,
            effective_crossover_hz: fixed_fc,
            alignments: Vec::new(),
            rms_before_db: None,
            efficiency_before_db: None,
            efficiency_after_db: None,
        };
    }

    let manual_tunes: Vec<SubTune> = pre
        .sub_indices
        .iter()
        .map(|&idx| {
            let mut t = layout.speakers[idx].sub_tune.clamped();
            if !use_delay {
                t.delay_ms = 0.0;
            }
            t
        })
        .collect();

    if eval_mode == SubEvalMode::Fixed {
        let tunes = if layout.auto_align_subs { vec![SubTune::default(); n_subs] } else { manual_tunes };
        let m = eval_tunes(&pre, fixed_fc, mode, &tunes, seat_w, layout.eq, target_db, grid);
        return PlannerSubResult {
            bass_01: m.bass_01,
            rough_db: m.rough_db,
            consistency_01: m.consistency_01,
            area_db: m.area_db,
            seat_spread_raw: m.seat_spread_raw,
            effective_crossover_hz: fixed_fc,
            alignments: build_alignments(&tunes, fixed_fc),
            rms_before_db: None,
            efficiency_before_db: None,
            efficiency_after_db: Some(m.eff_db),
        };
    }

    let fast = eval_mode == SubEvalMode::AlignFast;
    let eval_at_fc = |fc: f64| -> (Vec<SubTune>, Option<EvalMetrics>, EvalMetrics) {
        if layout.auto_align_subs {
            let (tunes, before, after) =
                optimize_sub_tunes(&pre, fc, mode, use_delay, fast, seat_w, layout.eq, target_db, grid);
            (tunes, Some(before), after)
        } else {
            let after = eval_tunes(&pre, fc, mode, &manual_tunes, seat_w, layout.eq, target_db, grid);
            (manual_tunes.clone(), None, after)
        }
    };

    let (best_fc, best_tunes, best_before, best_after) = if !fast && layout.auto_crossover && pre.n_mains > 0 {
        struct ChosenCrossover {
            total: f64,
            fc: f64,
            tunes: Vec<SubTune>,
            before: Option<EvalMetrics>,
            after: EvalMetrics,
        }
        let loc_scale = if n_subs >= 2 { 0.5 } else { 1.0 };
        let mut chosen: Option<ChosenCrossover> = None;
        for &fc in &PLANNER_AUTO_CROSSOVERS_HZ {
            let (tunes, before, after) = eval_at_fc(fc);
            let mut pen = 0.0;
            if mode == CrossoverFilterMode::Lr24Both && fc < 56.0 {
                pen += 0.35;
            }
            if fc > 90.0 {
                pen += loc_scale * ((fc - 90.0) / 30.0).powf(1.3) * 0.45;
            }
            pen += ((fc - 80.0).abs() / 100.0) * 0.05;
            let total = after.cost + pen;
            if chosen.as_ref().is_none_or(|c| total < c.total - 1e-6) {
                chosen = Some(ChosenCrossover { total, fc, tunes, before, after });
            }
        }
        let c = chosen.unwrap();
        (c.fc, c.tunes, c.before, c.after)
    } else {
        let (tunes, before, after) = eval_at_fc(fixed_fc);
        (fixed_fc, tunes, before, after)
    };

    PlannerSubResult {
        bass_01: best_after.bass_01,
        rough_db: best_after.rough_db,
        consistency_01: best_after.consistency_01,
        area_db: best_after.area_db,
        seat_spread_raw: best_after.seat_spread_raw,
        effective_crossover_hz: best_fc,
        alignments: build_alignments(&best_tunes, best_fc),
        rms_before_db: best_before.as_ref().map(|b| b.rough_db),
        efficiency_before_db: best_before.as_ref().map(|b| b.eff_db),
        efficiency_after_db: Some(best_after.eff_db),
    }
}

#[cfg(test)]
#[path = "planner_sub_tests.rs"]
mod tests;
