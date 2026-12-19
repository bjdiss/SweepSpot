//! Psychoacoustic Toole-Safe Auto Parametric EQ (IIR) optimizer.
//!
//! Uses Frequency-Dependent Windowing (FDW), Hatziantoniou–Mourjopoulos (2000) complex
//! fractional-octave smoothing, CAPZ spatial null guarding, Toole (2006) Schroeder-ceiling
//! protection, and joint iterative coordinate refinement over `(freq, gain, Q)`.

use super::{
    evaluate_eq, psycho, ChannelEq, EqConfig, EqFilter, EqInput, EqResult, EqScope, FilterKind, SpatialPoolMode,
};
use crate::groupdelay::group_delay;
use crate::response::log_grid;

/// Optimize a minimum-phase parametric biquad bank for `input` under `cfg`.
pub fn optimize_auto_peq(input: &EqInput, cfg: &EqConfig) -> EqResult {
    let base_channels: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: c.base_delay_ms,
            gain_db: c.base_gain_db,
            invert: c.base_invert,
            filters: Vec::new(),
        })
        .collect();

    let (seat_irs, seat_peaks, _) = psycho::simulate_system_irs(input, &base_channels, &[], None);
    if seat_irs.is_empty() {
        return evaluate_eq(
            input,
            cfg,
            base_channels,
            Vec::new(),
            None,
            vec!["No active channels to equalise.".into()],
        );
    }

    let grid = log_grid(20.0, 18_000.0, 220);
    let cal = input.calibration.as_ref();

    // Compute steady-state-anchored FDW magnitude per seat so modal bass matches steady-state
    // room energy while above-Schroeder comb filtering is stripped without dropping target level.
    let (seat_curves, steady_seat_curves): (Vec<Vec<f64>>, Vec<Vec<f64>>) = seat_irs
        .iter()
        .zip(&seat_peaks)
        .map(|(ir, &pk)| {
            psycho::fdw_energy_preserving_db(ir, pk, input.fs, &grid, cfg.fdw_cycles, cfg.smoothing_oct.max(3.0), cal)
        })
        .unzip();

    let pooled = match cfg.spatial_mode {
        SpatialPoolMode::CenterSeat => seat_curves[0].clone(),
        SpatialPoolMode::MultiSeatPower | SpatialPoolMode::CapzSpatialGuard => {
            psycho::weighted_power_avg(&seat_curves, &input.seat_weights)
        }
    };
    let steady_pooled = match cfg.spatial_mode {
        SpatialPoolMode::CenterSeat => steady_seat_curves[0].clone(),
        SpatialPoolMode::MultiSeatPower | SpatialPoolMode::CapzSpatialGuard => {
            psycho::weighted_power_avg(&steady_seat_curves, &input.seat_weights)
        }
    };

    // Excess group-delay null guard: non-minimum-phase cancellations exhibit sharp negative or
    // anomalous excess group delay; never waste amplifier power boosting them.
    let boost_allowance = compute_boost_allowance(&seat_irs[0], seat_peaks[0], input.fs, &grid, &seat_curves, cfg);

    let has_mains = input.channels.iter().any(|c| !c.is_sub);
    let (align_lo, align_hi) = if has_mains { (200.0, 2_000.0) } else { (40.0, 100.0) };
    let target_off = cfg.target.alignment_db_in(&grid, &steady_pooled, align_lo, align_hi);
    let target_db: Vec<f64> = grid.iter().map(|&f| cfg.target.db_at(f) + target_off).collect();

    let f_lo = input.channels.iter().map(|c| c.f_low_hz).fold(f64::INFINITY, f64::min).clamp(22.0, 60.0);
    let f_hi_detailed = match cfg.scope {
        EqScope::BassOnly | EqScope::BassAndTilt => super::effective_schroeder_hi(cfg.schroeder_hz),
        EqScope::FullRange => 12_000.0,
    };

    let mut next_id = 1u32;
    let mut filters = Vec::new();
    let mut notes = Vec::new();

    if let Some(limit) = cfg.effective_peq_limit() {
        filters = super::peq_budget::optimize_limited_peq_bank(
            &grid,
            &pooled,
            &target_db,
            &boost_allowance,
            &seat_curves,
            (f_lo, f_hi_detailed),
            has_mains,
            limit,
            input.fs,
            cfg,
            &mut next_id,
        );
        notes.push(format!(
            "Limited-point PEQ ({}/{} points, {}): jointly optimized for best target fit, f_S = {:.0} Hz.",
            filters.len(),
            limit,
            scope_label(cfg.scope),
            cfg.schroeder_hz
        ));
        if cfg.subsonic_hpf_hz >= 12.0 {
            notes.push(format!(
                "Subsonic HPF omitted in limit mode so all {limit} point(s) go toward acoustic correction."
            ));
        }
    } else {
        let max_total = cfg.max_filters.min(16);

        // Optional subsonic excursion-protection HPF.
        if cfg.subsonic_hpf_hz >= 12.0 && filters.len() < max_total {
            filters.push(EqFilter {
                id: next_id,
                channel: None,
                kind: FilterKind::HighPass,
                freq_hz: cfg.subsonic_hpf_hz.clamp(12.0, 40.0),
                gain_db: 0.0,
                q: 0.707,
                enabled: true,
            });
            next_id += 1;
        }

        // In `BassAndTilt` mode, fit a single gentle high-shelf above Schroeder (Toole-safe broad
        // tonal balance without chasing comb filtering).
        if cfg.scope == EqScope::BassAndTilt && has_mains && filters.len() < max_total {
            if let Some(shelf) = fit_toole_broad_shelf(&grid, &pooled, &target_db, cfg.schroeder_hz, cfg, next_id) {
                filters.push(shelf);
                next_id += 1;
            }
        }

        // Fit a single smooth low-shelf to align broad bass energy with the user's preference curve
        // (Harman / custom bass shelf) before narrow modal peaking filters clean up room modes.
        if has_mains && max_total.saturating_sub(filters.len()) >= 2 {
            let sp_guard = psycho::spatial_boost_guard(&seat_curves, cfg.spatial_mode);
            if let Some(shelf) = fit_preference_bass_shelf(
                &grid,
                &pooled,
                &target_db,
                &filters,
                &sp_guard,
                (f_lo, f_hi_detailed),
                input.fs,
                cfg,
                next_id,
            ) {
                filters.push(shelf);
                next_id += 1;
            }
        }

        let max_peq = max_total.saturating_sub(filters.len());
        let peq_filters = fit_peq_bank(
            &grid,
            &pooled,
            &target_db,
            &boost_allowance,
            &filters,
            (f_lo, f_hi_detailed),
            max_peq,
            input.fs,
            cfg,
            &mut next_id,
        );
        filters.extend(peq_filters);

        notes.push(format!(
            "Toole-safe Auto PEQ: {} filters ({}), FDW {} cyc, 1/{:.0} oct smoothing, f_S = {:.0} Hz.",
            filters.len(),
            scope_label(cfg.scope),
            if cfg.fdw_cycles > 0.0 { format!("{:.0}", cfg.fdw_cycles) } else { "off".into() },
            cfg.smoothing_oct,
            cfg.schroeder_hz
        ));
    }
    if cfg.spatial_mode == SpatialPoolMode::CapzSpatialGuard && seat_curves.len() >= 2 {
        notes.push("CAPZ spatial guard active: boost suppressed on seat-dependent cancellation nulls.".into());
    }

    evaluate_eq(input, cfg, base_channels, filters, None, notes)
}

fn scope_label(scope: EqScope) -> &'static str {
    match scope {
        EqScope::BassOnly => "modal bass only",
        EqScope::BassAndTilt => "modal bass + broad HF shelf",
        EqScope::FullRange => "full range (FDW-guarded)",
    }
}

pub(crate) fn compute_boost_allowance(
    center_ir: &[f64],
    center_peak: f64,
    fs: f64,
    grid: &[f64],
    seat_curves: &[Vec<f64>],
    cfg: &EqConfig,
) -> Vec<f64> {
    let gd = group_delay(center_ir, center_peak, fs, grid, 6.0);
    let spatial_guard = psycho::spatial_boost_guard(seat_curves, cfg.spatial_mode);
    (0..grid.len())
        .map(|i| {
            let f = grid[i];
            let period_ms = 1000.0 / f.max(15.0);
            let raw_ex = gd.excess_ms.get(i).copied().unwrap_or(0.0);
            let ex_ratio = if raw_ex.is_finite() { raw_ex.abs() / period_ms } else { 0.0 };
            let min_phase_guard = ((1.2 - ex_ratio) / 0.7).clamp(0.0, 1.0);
            spatial_guard[i] * min_phase_guard
        })
        .collect()
}

pub(crate) fn fit_toole_broad_shelf(
    grid: &[f64],
    meas: &[f64],
    target: &[f64],
    schroeder_hz: f64,
    cfg: &EqConfig,
    id: u32,
) -> Option<EqFilter> {
    let f_start = (schroeder_hz * 1.5).clamp(400.0, 2_000.0);
    let errs: Vec<f64> = grid
        .iter()
        .zip(meas.iter().zip(target))
        .filter(|(&f, (m, t))| f >= f_start && f <= 10_000.0 && m.is_finite() && t.is_finite())
        .map(|(_, (m, t))| t - m)
        .collect();
    if errs.len() < 6 {
        return None;
    }
    let avg_err = errs.iter().sum::<f64>() / errs.len() as f64;
    if !avg_err.is_finite() || avg_err.abs() < 0.7 {
        return None;
    }
    let gain = avg_err.clamp(-cfg.aggression.max_cut_db().min(6.0), cfg.aggression.max_boost_db().min(4.0));
    if !gain.is_finite() || gain.abs() < 0.5 {
        return None;
    }
    Some(EqFilter {
        id,
        channel: None,
        kind: FilterKind::HighShelf,
        freq_hz: (f_start * 1.25).clamp(500.0, 3_000.0),
        gain_db: (gain * 10.0).round() / 10.0,
        q: 0.7,
        enabled: true,
    })
}

/// Fit a single smooth low-shelf filter to align broad bass energy with the user's preference
/// curve (Harman / custom bass shelf) before individual narrow peaking filters treat room modes.
///
/// Uses the median error across the capable bass band so a single narrow cancellation null cannot
/// trigger an unwarranted boost, while strictly respecting `cfg.aggression` (`0 dB` boost in
/// `CutOnly` mode) and multi-seat spatial consistency.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fit_preference_bass_shelf(
    grid: &[f64],
    meas: &[f64],
    target: &[f64],
    fixed_filters: &[EqFilter],
    spatial_guard: &[f64],
    band_hz: (f64, f64),
    fs: f64,
    cfg: &EqConfig,
    id: u32,
) -> Option<EqFilter> {
    let fs = if fs.is_finite() && fs > 1000.0 { fs } else { cfg.sample_rate };
    let mut cur_db = meas.to_vec();
    for flt in fixed_filters {
        for (i, &f) in grid.iter().enumerate() {
            cur_db[i] += crate::lin_to_db(flt.response(f, fs).norm());
        }
    }

    let shelf_lo = band_hz.0.max(28.0);
    let shelf_hi = (cfg.target.shelf_hz * 1.15).min(band_hz.1);
    let mut errs: Vec<f64> = Vec::new();
    let mut sp_vals: Vec<f64> = Vec::new();
    for (i, &f) in grid.iter().enumerate() {
        if f >= shelf_lo && f <= shelf_hi && cur_db[i].is_finite() && target[i].is_finite() {
            errs.push(target[i] - cur_db[i]);
            sp_vals.push(spatial_guard.get(i).copied().unwrap_or(1.0));
        }
    }
    if errs.len() < 4 {
        return None;
    }
    errs.sort_by(|a, b| a.total_cmp(b));
    let med_err = errs[errs.len() / 2];
    if med_err.abs() < 0.75 {
        return None;
    }

    sp_vals.sort_by(|a, b| a.total_cmp(b));
    let med_sp = sp_vals[sp_vals.len() / 2];
    let max_boost = cfg.aggression.max_boost_db() * med_sp.clamp(0.0, 1.0);
    let max_cut = cfg.aggression.max_cut_db().min(10.0);
    if med_err > 0.0 && max_boost < 0.6 {
        return None;
    }
    if med_err < 0.0 && max_cut < 0.6 {
        return None;
    }

    let sel: Vec<usize> = (0..grid.len()).filter(|&i| grid[i] >= band_hz.0 && grid[i] <= band_hz.1).collect();
    if sel.len() < 4 {
        return None;
    }
    let shelf_cost = |curve: &[f64]| -> f64 {
        let mut s = 0.0;
        for &i in &sel {
            // Cap extreme positive modal peaks in the broad-shelf objective because subsequent
            // narrow peaking filters will cut them down to the target curve.
            let d = (curve[i] - target[i]).clamp(-16.0, 4.0);
            let w = if d > 0.0 { 1.0 } else { 0.9 };
            s += w * d * d;
        }
        s / sel.len() as f64
    };
    let base_cost = shelf_cost(&cur_db);
    let mut best_cost = base_cost;
    let mut best: Option<EqFilter> = None;

    let f_min = (band_hz.0 * 1.35).max(55.0);
    let f_max = (band_hz.1 * 0.85).clamp(f_min, 180.0);
    let f_center = cfg.target.shelf_hz.clamp(f_min, f_max);
    let freqs = [(f_center * 0.85).clamp(f_min, f_max), f_center, (f_center * 1.15).clamp(f_min, f_max)];
    let g_cap = if med_err > 0.0 { med_err.min(max_boost) } else { med_err.max(-max_cut) };
    let mut trial = vec![0.0; grid.len()];

    for &f0 in &freqs {
        for &scale in &[0.5, 0.7, 0.85, 1.0, 1.15] {
            let g = (g_cap * scale).clamp(-max_cut, max_boost);
            if g.abs() < 0.6 {
                continue;
            }
            let cand = EqFilter {
                id,
                channel: None,
                kind: FilterKind::LowShelf,
                freq_hz: (f0 * 10.0).round() / 10.0,
                gain_db: (g * 10.0).round() / 10.0,
                q: 0.71,
                enabled: true,
            };
            let bq = cand.biquad(fs);
            for &i in &sel {
                trial[i] = cur_db[i] + crate::lin_to_db(bq.response(grid[i], fs).norm());
            }
            let c = shelf_cost(&trial);
            if c < best_cost {
                best_cost = c;
                best = Some(cand);
            }
        }
    }
    (best_cost < base_cost * 0.94).then_some(best).flatten()
}

/// Shared PEQ bank fitter used by Auto PEQ, MSO (shared bus), and Mixed-Phase.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fit_peq_bank(
    grid: &[f64],
    meas: &[f64],
    target: &[f64],
    boost_allowance: &[f64],
    fixed_filters: &[EqFilter],
    band_hz: (f64, f64),
    max_filters: usize,
    fs: f64,
    cfg: &EqConfig,
    next_id: &mut u32,
) -> Vec<EqFilter> {
    if max_filters == 0 {
        return Vec::new();
    }
    let fs = if fs.is_finite() && fs > 1000.0 { fs } else { cfg.sample_rate };
    let max_boost = cfg.aggression.max_boost_db();
    let max_cut = cfg.aggression.max_cut_db();
    let max_q = cfg.max_q.clamp(1.0, 14.0);

    let sel: Vec<usize> = (0..grid.len()).filter(|&i| grid[i] >= band_hz.0 && grid[i] <= band_hz.1).collect();
    if sel.len() < 4 {
        return Vec::new();
    }

    // Start residual from fixed filters (e.g. HPF / broad shelves).
    let mut cur_db: Vec<f64> = meas.to_vec();
    for flt in fixed_filters {
        for (i, &f) in grid.iter().enumerate() {
            cur_db[i] += crate::lin_to_db(flt.response(f, fs).norm());
        }
    }

    let mut bank: Vec<EqFilter> = Vec::with_capacity(max_filters);
    let q_grid = [0.9, 1.5, 2.5, 4.0, 6.0, 8.5, 11.0];

    for _ in 0..max_filters {
        // Rank up to 4 separated candidate frequencies (peaks and boostable dips) so one
        // uncorrectable dip never halts the fitter while room peaks remain.
        let mut ranked: Vec<(usize, f64)> = sel
            .iter()
            .filter_map(|&i| {
                let err = target[i] - cur_db[i];
                let avail_boost = (max_boost * boost_allowance[i] - (cur_db[i] - meas[i]).max(0.0)).max(0.0);
                let eff = if err < 0.0 { err.abs().min(max_cut) } else { (err * boost_allowance[i]).min(avail_boost) };
                (eff > 0.75).then_some((i, eff))
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut candidates: Vec<usize> = Vec::with_capacity(4);
        for (idx, _) in ranked {
            if candidates.iter().all(|&c| (grid[idx] / grid[c]).log2().abs() >= 1.0 / 6.0) {
                candidates.push(idx);
                if candidates.len() >= 4 {
                    break;
                }
            }
        }
        if candidates.is_empty() {
            break;
        }

        let base_cost = weighted_band_cost(&sel, &cur_db, target, boost_allowance, max_boost);
        let mut best_cost = base_cost;
        let mut best_flt: Option<EqFilter> = None;

        for &pi in &candidates {
            let f0 = grid[pi];
            let raw_err = target[pi] - cur_db[pi];
            let avail_boost = (max_boost * boost_allowance[pi] - (cur_db[pi] - meas[pi]).max(0.0)).max(0.0);
            let g_init = if raw_err < 0.0 {
                raw_err.clamp(-max_cut, -0.5)
            } else {
                (raw_err * boost_allowance[pi]).clamp(0.0, avail_boost)
            };
            if g_init.abs() < 0.45 {
                continue;
            }
            for &q in &q_grid {
                if q > max_q {
                    continue;
                }
                for &scale in &[0.65, 0.85, 1.0, 1.15] {
                    let g = (g_init * scale).clamp(-max_cut, avail_boost);
                    if g.abs() < 0.4 {
                        continue;
                    }
                    let cand = EqFilter {
                        id: *next_id,
                        channel: None,
                        kind: FilterKind::Peaking,
                        freq_hz: f0,
                        gain_db: g,
                        q,
                        enabled: true,
                    };
                    let cost =
                        eval_candidate_cost(&sel, grid, meas, &cur_db, target, boost_allowance, max_boost, &cand, fs);
                    if cost < best_cost {
                        best_cost = cost;
                        best_flt = Some(cand);
                    }
                }
            }
        }
        let Some(chosen) = best_flt else { break };
        if best_cost >= base_cost * 0.99 {
            break;
        }
        for (i, &f) in grid.iter().enumerate() {
            cur_db[i] += crate::lin_to_db(chosen.response(f, fs).norm());
        }
        *next_id += 1;
        bank.push(chosen);
    }

    // Joint coordinate refinement of all placed PEQ filters (freq, gain, Q) for 3 passes.
    if !bank.is_empty() {
        refine_peq_bank(
            grid,
            meas,
            fixed_filters,
            &sel,
            target,
            boost_allowance,
            &mut bank,
            band_hz,
            max_boost,
            max_cut,
            max_q,
            fs,
        );
    }

    // Round cleanly for human readability & sort ascending by frequency.
    for f in &mut bank {
        f.freq_hz = if f.freq_hz < 100.0 { (f.freq_hz * 10.0).round() / 10.0 } else { f.freq_hz.round() };
        f.gain_db = (f.gain_db * 10.0).round() / 10.0;
        f.q = (f.q * 100.0).round() / 100.0;
    }
    bank.retain(|f| f.gain_db.abs() >= 0.3);
    bank.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    bank
}

#[inline]
fn dip_weight(guard_i: f64, max_boost: f64) -> f64 {
    if max_boost <= 0.0 {
        0.15
    } else {
        0.75 * guard_i
    }
}

pub(crate) fn weighted_band_cost(sel: &[usize], cur: &[f64], target: &[f64], guard: &[f64], max_boost: f64) -> f64 {
    let mut s = 0.0;
    for &i in sel {
        let d = cur[i] - target[i]; // positive = peak
        let w = if d > 0.0 { 1.25 } else { dip_weight(guard[i], max_boost) };
        s += w * d * d;
    }
    s / sel.len().max(1) as f64
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn eval_candidate_cost(
    sel: &[usize],
    grid: &[f64],
    meas: &[f64],
    cur: &[f64],
    target: &[f64],
    guard: &[f64],
    max_boost: f64,
    cand: &EqFilter,
    fs: f64,
) -> f64 {
    let bq = cand.biquad(fs);
    let mut s = 0.0;
    let mut guard_pen = 0.0;
    for &i in sel {
        let flt_db = crate::lin_to_db(bq.response(grid[i], fs).norm());
        let val = cur[i] + flt_db;
        let d = val - target[i];
        let w = if d > 0.0 { 1.25 } else { dip_weight(guard[i], max_boost) };
        s += w * d * d;
        // Penalize cuts that drag neighboring frequencies further below the preference target
        // without rewarding boosts that leak into guarded cancellation nulls.
        if flt_db < 0.0 && d < 0.0 {
            let before_below = (target[i] - cur[i]).max(0.0);
            let after_below = -d;
            let extra_w = (0.55 - w).max(0.0);
            s += extra_w * (after_below * after_below - before_below * before_below).max(0.0);
        }
        // Prevent wide-Q neighbor boosts from spilling positive gain into guarded cancellation nulls
        // or stacking cumulative boost above the aggression safety envelope.
        if flt_db > 0.25 && guard[i] < 0.25 {
            let leak = flt_db * (1.0 - guard[i] * 4.0);
            guard_pen += 1.5 * leak * leak;
        }
        if flt_db > 0.1 {
            let over = (val - meas[i] - max_boost).max(0.0);
            if over > 0.25 {
                return f64::INFINITY;
            }
            if over > 0.0 {
                guard_pen += 8.0 * over * over;
            }
        }
    }
    // Slight preference against ultra-high Q (> 7) unless clearly needed.
    let q_pen = if cand.q > 7.0 { 0.02 * (cand.q - 7.0).powi(2) } else { 0.0 };
    (s + guard_pen) / sel.len().max(1) as f64 + q_pen
}

#[allow(clippy::too_many_arguments)]
fn refine_peq_bank(
    grid: &[f64],
    meas: &[f64],
    fixed: &[EqFilter],
    sel: &[usize],
    target: &[f64],
    guard: &[f64],
    bank: &mut [EqFilter],
    band_hz: (f64, f64),
    max_boost: f64,
    max_cut: f64,
    max_q: f64,
    fs: f64,
) {
    let mut base = meas.to_vec();
    for flt in fixed {
        for (i, &f) in grid.iter().enumerate() {
            base[i] += crate::lin_to_db(flt.response(f, fs).norm());
        }
    }
    for _pass in 0..3 {
        for idx in 0..bank.len() {
            let mut without = base.clone();
            for (j, flt) in bank.iter().enumerate() {
                if j == idx {
                    continue;
                }
                let bq = flt.biquad(fs);
                for &i in sel {
                    without[i] += crate::lin_to_db(bq.response(grid[i], fs).norm());
                }
            }
            let mut cur = bank[idx];
            let mut best_c = eval_candidate_cost(sel, grid, meas, &without, target, guard, max_boost, &cur, fs);
            // Frequency refinement (re-clamping any boost to the new frequency's remaining headroom)
            for &mul in &[0.92, 0.96, 1.04, 1.08] {
                let mut cand = cur;
                cand.freq_hz = (cur.freq_hz * mul).clamp(band_hz.0, band_hz.1);
                let cand_nearest = sel
                    .iter()
                    .copied()
                    .min_by(|&a, &b| (grid[a] - cand.freq_hz).abs().total_cmp(&(grid[b] - cand.freq_hz).abs()))
                    .unwrap_or(sel[0]);
                let avail =
                    (max_boost * guard[cand_nearest] - (without[cand_nearest] - meas[cand_nearest]).max(0.0)).max(0.0);
                cand.gain_db = cand.gain_db.clamp(-max_cut, avail);
                let c = eval_candidate_cost(sel, grid, meas, &without, target, guard, max_boost, &cand, fs);
                if c < best_c {
                    best_c = c;
                    cur = cand;
                }
            }
            // Gain refinement
            let nearest = sel
                .iter()
                .copied()
                .min_by(|&a, &b| (grid[a] - cur.freq_hz).abs().total_cmp(&(grid[b] - cur.freq_hz).abs()))
                .unwrap_or(sel[0]);
            let local_boost = (max_boost * guard[nearest] - (without[nearest] - meas[nearest]).max(0.0)).max(0.0);
            for &dg in &[-1.5, -0.5, 0.5, 1.5] {
                let mut cand = cur;
                cand.gain_db = (cur.gain_db + dg).clamp(-max_cut, local_boost);
                let c = eval_candidate_cost(sel, grid, meas, &without, target, guard, max_boost, &cand, fs);
                if c < best_c {
                    best_c = c;
                    cur = cand;
                }
            }
            // Q refinement
            for &qmul in &[0.75, 0.88, 1.15, 1.35] {
                let mut cand = cur;
                cand.q = (cur.q * qmul).clamp(0.5, max_q);
                let c = eval_candidate_cost(sel, grid, meas, &without, target, guard, max_boost, &cand, fs);
                if c < best_c {
                    best_c = c;
                    cur = cand;
                }
            }
            bank[idx] = cur;
        }
    }
}
