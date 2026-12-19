//! Limited-point best-fit Parametric EQ optimizer.
//!
//! When the user restricts PEQ to a fixed maximum number of points (e.g. 4 bands for a hardware
//! DSP or subwoofer app), every slot counts. This solver squeezes maximum accuracy out of `K`
//! filters by combining:
//! 1. **Dual-scale candidate discovery** — pairs narrow pointwise error peaks with 1/2-octave
//!    rolling-average broadband humps so scarce bands fix wide modal clusters first.
//! 2. **Fair strategy competition** — competes all-peaking banks against `LowShelf + Peaking`
//!    (and `HighShelf + bass` in `BassAndTilt`) on the exact same acoustic objective.
//! 3. **Drop-one-and-refit ("re-seat") swaps** — removes each filter in turn to check whether
//!    relocating it elsewhere yields a strictly better global fit.
//! 4. **Multi-scale joint coordinate refinement** — coarse-to-fine optimization over `(freq, gain, Q)`
//!    across all filters simultaneously, including shelves, while strictly honoring Toole/CAPZ guards.

use super::peq::{eval_candidate_cost, fit_preference_bass_shelf, fit_toole_broad_shelf, weighted_band_cost};
use super::{psycho, EqConfig, EqFilter, EqScope, FilterKind};

/// Optimize at most `point_limit` EQ filters for maximum target accuracy under `cfg`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn optimize_limited_peq_bank(
    grid: &[f64],
    meas: &[f64],
    target: &[f64],
    boost_allowance: &[f64],
    seat_curves: &[Vec<f64>],
    band_hz: (f64, f64),
    has_mains: bool,
    point_limit: usize,
    fs: f64,
    cfg: &EqConfig,
    next_id: &mut u32,
) -> Vec<EqFilter> {
    let limit = point_limit.clamp(1, 16);
    let fs = if fs.is_finite() && fs > 1000.0 { fs } else { cfg.sample_rate };
    let sel: Vec<usize> = (0..grid.len()).filter(|&i| grid[i] >= band_hz.0 && grid[i] <= band_hz.1).collect();
    if sel.len() < 4 {
        return Vec::new();
    }

    let ctx = BudgetCtx {
        grid,
        meas,
        target,
        guard: boost_allowance,
        sel: &sel,
        band_hz,
        max_boost: cfg.aggression.max_boost_db(),
        max_cut: cfg.aggression.max_cut_db(),
        max_q: cfg.max_q.clamp(1.0, 14.0),
        fs,
    };

    let sp_guard = psycho::spatial_boost_guard(seat_curves, cfg.spatial_mode);
    let best_bass = solve_best_bass_strategy(&ctx, &[], &sp_guard, has_mains, limit, cfg);

    let mut chosen = if cfg.scope == EqScope::BassAndTilt && has_mains {
        if let Some(hf_shelf) = fit_toole_broad_shelf(grid, meas, target, cfg.schroeder_hz, cfg, 0) {
            let mut with_hf = vec![hf_shelf];
            if limit > 1 {
                let rem = solve_best_bass_strategy(&ctx, &with_hf, &sp_guard, has_mains, limit - 1, cfg);
                with_hf.extend(rem);
            }
            let sel_all: Vec<usize> =
                (0..grid.len()).filter(|&i| grid[i] >= band_hz.0 && grid[i] <= 10_000.0).collect();
            let c_no_hf = bank_total_cost(&sel_all, grid, meas, &best_bass, target, boost_allowance, ctx.max_boost, fs);
            let c_with_hf = bank_total_cost(&sel_all, grid, meas, &with_hf, target, boost_allowance, ctx.max_boost, fs);
            if c_with_hf < c_no_hf {
                with_hf
            } else {
                best_bass
            }
        } else {
            best_bass
        }
    } else {
        best_bass
    };

    finalize_bank(&mut chosen, limit, next_id);
    chosen
}

struct BudgetCtx<'a> {
    grid: &'a [f64],
    meas: &'a [f64],
    target: &'a [f64],
    guard: &'a [f64],
    sel: &'a [usize],
    band_hz: (f64, f64),
    max_boost: f64,
    max_cut: f64,
    max_q: f64,
    fs: f64,
}

fn solve_best_bass_strategy(
    ctx: &BudgetCtx<'_>,
    fixed: &[EqFilter],
    sp_guard: &[f64],
    has_mains: bool,
    limit: usize,
    cfg: &EqConfig,
) -> Vec<EqFilter> {
    if limit == 0 {
        return Vec::new();
    }
    let all_pk = solve_subbank(ctx, fixed, Vec::new(), limit);
    let cost_pk = bank_total_cost_with_fixed(ctx, fixed, &all_pk);

    if has_mains {
        if let Some(shelf) =
            fit_preference_bass_shelf(ctx.grid, ctx.meas, ctx.target, fixed, sp_guard, ctx.band_hz, ctx.fs, cfg, 0)
        {
            let with_shelf = solve_subbank(ctx, fixed, vec![shelf], limit);
            let cost_shelf = bank_total_cost_with_fixed(ctx, fixed, &with_shelf);
            if cost_shelf < cost_pk {
                return with_shelf;
            }
        }
    }
    all_pk
}

fn solve_subbank(ctx: &BudgetCtx<'_>, fixed: &[EqFilter], mut bank: Vec<EqFilter>, limit: usize) -> Vec<EqFilter> {
    let base = apply_filters(ctx.grid, ctx.meas, fixed, ctx.fs);
    let mut cur_db = apply_filters(ctx.grid, &base, &bank, ctx.fs);

    while bank.len() < limit {
        let base_cost = weighted_band_cost(ctx.sel, &cur_db, ctx.target, ctx.guard, ctx.max_boost);
        let Some((chosen, best_cost)) = find_best_peaking_candidate(ctx, &cur_db) else {
            break;
        };
        if best_cost >= base_cost * 0.995 {
            break;
        }
        add_filter_db(ctx.grid, &mut cur_db, &chosen, ctx.fs);
        bank.push(chosen);
    }

    if !bank.is_empty() {
        refine_multiscale(ctx, &base, &mut bank);
        if bank.len() >= 2 {
            reseat_filters(ctx, &base, &mut bank);
            refine_multiscale(ctx, &base, &mut bank);
        }
    }
    bank
}

/// Discover narrow (pointwise) and broad (~1/2-oct rolling mean) error extrema.
fn discover_candidates(ctx: &BudgetCtx<'_>, cur_db: &[f64]) -> Vec<(usize, f64)> {
    let mut narrow: Vec<(usize, f64, f64)> = ctx
        .sel
        .iter()
        .filter_map(|&i| {
            let err = ctx.target[i] - cur_db[i];
            let avail = (ctx.max_boost * ctx.guard[i] - (cur_db[i] - ctx.meas[i]).max(0.0)).max(0.0);
            let signed = if err < 0.0 { -err.abs().min(ctx.max_cut) } else { (err * ctx.guard[i]).min(avail) };
            (signed.abs() > 0.55).then_some((i, signed.abs(), signed))
        })
        .collect();
    narrow.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut out: Vec<(usize, f64)> = Vec::with_capacity(7);
    for (idx, _, signed) in narrow {
        if out.iter().all(|&(c, _)| (ctx.grid[idx] / ctx.grid[c]).log2().abs() >= 1.0 / 6.0) {
            out.push((idx, signed));
            if out.len() >= 4 {
                break;
            }
        }
    }

    // 1/2-octave rolling signed error finds broad humps/dips that single-point ranking overlooks.
    let mut broad: Vec<(usize, f64, f64)> = Vec::with_capacity(ctx.sel.len());
    for &i in ctx.sel {
        let f0 = ctx.grid[i];
        let mut sum = 0.0;
        let mut cnt = 0usize;
        for &j in ctx.sel {
            if (ctx.grid[j] / f0).log2().abs() <= 0.25 {
                let err = ctx.target[j] - cur_db[j];
                let avail = (ctx.max_boost * ctx.guard[j] - (cur_db[j] - ctx.meas[j]).max(0.0)).max(0.0);
                let signed = if err < 0.0 { -err.abs().min(ctx.max_cut) } else { (err * ctx.guard[j]).min(avail) };
                sum += signed;
                cnt += 1;
            }
        }
        if cnt >= 3 {
            let mean = sum / cnt as f64;
            if mean.abs() > 0.55 {
                broad.push((i, mean.abs(), mean));
            }
        }
    }
    broad.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut broad_added = 0usize;
    for (idx, _, mean) in broad {
        if out.iter().all(|&(c, _)| (ctx.grid[idx] / ctx.grid[c]).log2().abs() >= 1.0 / 12.0) {
            out.push((idx, mean));
            broad_added += 1;
            if broad_added >= 3 {
                break;
            }
        }
    }
    out
}

fn find_best_peaking_candidate(ctx: &BudgetCtx<'_>, cur_db: &[f64]) -> Option<(EqFilter, f64)> {
    let candidates = discover_candidates(ctx, cur_db);
    if candidates.is_empty() {
        return None;
    }

    let q_grid = [0.65, 1.0, 1.5, 2.3, 3.5, 5.2, 7.5, 10.5];
    let scales = [0.55, 0.75, 0.95, 1.1, 1.25];
    let mut best_cost = weighted_band_cost(ctx.sel, cur_db, ctx.target, ctx.guard, ctx.max_boost);
    let mut best_flt: Option<EqFilter> = None;

    for &(pi, signed_err) in &candidates {
        let f0 = ctx.grid[pi];
        let avail_boost = (ctx.max_boost * ctx.guard[pi] - (cur_db[pi] - ctx.meas[pi]).max(0.0)).max(0.0);
        let g_init =
            if signed_err < 0.0 { signed_err.clamp(-ctx.max_cut, -0.45) } else { signed_err.clamp(0.0, avail_boost) };
        if g_init.abs() < 0.4 {
            continue;
        }
        for &q in &q_grid {
            if q > ctx.max_q {
                continue;
            }
            for &scale in &scales {
                let g = (g_init * scale).clamp(-ctx.max_cut, avail_boost);
                if g.abs() < 0.35 {
                    continue;
                }
                let cand = EqFilter {
                    id: 0,
                    channel: None,
                    kind: FilterKind::Peaking,
                    freq_hz: f0,
                    gain_db: g,
                    q,
                    enabled: true,
                };
                let c = eval_candidate_cost(
                    ctx.sel,
                    ctx.grid,
                    ctx.meas,
                    cur_db,
                    ctx.target,
                    ctx.guard,
                    ctx.max_boost,
                    &cand,
                    ctx.fs,
                );
                if c < best_cost {
                    best_cost = c;
                    best_flt = Some(cand);
                }
            }
        }
    }
    best_flt.map(|f| (f, best_cost))
}

/// Drop-one-and-refit ("re-seat") pass: tries relocating each peaking filter to a globally better spot.
fn reseat_filters(ctx: &BudgetCtx<'_>, base: &[f64], bank: &mut [EqFilter]) {
    for _round in 0..2 {
        let mut swapped = false;
        for idx in 0..bank.len() {
            if bank[idx].kind != FilterKind::Peaking {
                continue;
            }
            let without = curve_without(ctx, base, bank, idx);
            let cur_cost = eval_candidate_cost(
                ctx.sel,
                ctx.grid,
                ctx.meas,
                &without,
                ctx.target,
                ctx.guard,
                ctx.max_boost,
                &bank[idx],
                ctx.fs,
            );
            if let Some((cand, cand_cost)) = find_best_peaking_candidate(ctx, &without) {
                if cand_cost < cur_cost * 0.992 {
                    bank[idx] = cand;
                    swapped = true;
                }
            }
        }
        if !swapped {
            break;
        }
    }
}

/// Coarse-to-fine joint coordinate descent across all filters in `bank` (peaking and shelves).
fn refine_multiscale(ctx: &BudgetCtx<'_>, base: &[f64], bank: &mut [EqFilter]) {
    const SCHEDULES: [([f64; 4], [f64; 4], [f64; 4]); 4] = [
        ([0.88, 0.94, 1.06, 1.12], [-2.0, -0.8, 0.8, 2.0], [0.70, 0.85, 1.18, 1.40]),
        ([0.94, 0.97, 1.03, 1.06], [-1.0, -0.4, 0.4, 1.0], [0.82, 0.91, 1.10, 1.22]),
        ([0.975, 0.99, 1.01, 1.025], [-0.5, -0.2, 0.2, 0.5], [0.90, 0.95, 1.05, 1.12]),
        ([0.985, 0.994, 1.006, 1.015], [-0.25, -0.1, 0.1, 0.25], [0.94, 0.97, 1.03, 1.06]),
    ];

    for (f_muls, g_steps, q_muls) in SCHEDULES {
        for idx in 0..bank.len() {
            let without = curve_without(ctx, base, bank, idx);
            let mut cur = bank[idx];
            let (f_lo, f_hi, q_lo, q_hi, cut_cap) = filter_bounds(ctx, cur.kind);
            let mut best_c = eval_candidate_cost(
                ctx.sel,
                ctx.grid,
                ctx.meas,
                &without,
                ctx.target,
                ctx.guard,
                ctx.max_boost,
                &cur,
                ctx.fs,
            );

            for &mul in &f_muls {
                let mut cand = cur;
                cand.freq_hz = (cur.freq_hz * mul).clamp(f_lo, f_hi);
                let avail = local_boost_headroom(ctx, &without, cand.freq_hz);
                cand.gain_db = cand.gain_db.clamp(-cut_cap, avail);
                let c = eval_candidate_cost(
                    ctx.sel,
                    ctx.grid,
                    ctx.meas,
                    &without,
                    ctx.target,
                    ctx.guard,
                    ctx.max_boost,
                    &cand,
                    ctx.fs,
                );
                if c < best_c {
                    best_c = c;
                    cur = cand;
                }
            }

            let avail = local_boost_headroom(ctx, &without, cur.freq_hz);
            for &dg in &g_steps {
                let mut cand = cur;
                cand.gain_db = (cur.gain_db + dg).clamp(-cut_cap, avail);
                let c = eval_candidate_cost(
                    ctx.sel,
                    ctx.grid,
                    ctx.meas,
                    &without,
                    ctx.target,
                    ctx.guard,
                    ctx.max_boost,
                    &cand,
                    ctx.fs,
                );
                if c < best_c {
                    best_c = c;
                    cur = cand;
                }
            }

            for &qmul in &q_muls {
                let mut cand = cur;
                cand.q = (cur.q * qmul).clamp(q_lo, q_hi);
                let c = eval_candidate_cost(
                    ctx.sel,
                    ctx.grid,
                    ctx.meas,
                    &without,
                    ctx.target,
                    ctx.guard,
                    ctx.max_boost,
                    &cand,
                    ctx.fs,
                );
                if c < best_c {
                    best_c = c;
                    cur = cand;
                }
            }
            bank[idx] = cur;
        }
    }
}

fn filter_bounds(ctx: &BudgetCtx<'_>, kind: FilterKind) -> (f64, f64, f64, f64, f64) {
    match kind {
        FilterKind::LowShelf => {
            let f_lo = (ctx.band_hz.0 * 1.25).max(45.0);
            let f_hi = (ctx.band_hz.1 * 0.85).clamp(f_lo, 180.0);
            (f_lo, f_hi, 0.5, 1.1, ctx.max_cut.min(10.0))
        }
        _ => (ctx.band_hz.0, ctx.band_hz.1, 0.5, ctx.max_q, ctx.max_cut),
    }
}

fn local_boost_headroom(ctx: &BudgetCtx<'_>, without: &[f64], freq_hz: f64) -> f64 {
    let nearest = ctx
        .sel
        .iter()
        .copied()
        .min_by(|&a, &b| (ctx.grid[a] - freq_hz).abs().total_cmp(&(ctx.grid[b] - freq_hz).abs()))
        .unwrap_or(ctx.sel[0]);
    (ctx.max_boost * ctx.guard[nearest] - (without[nearest] - ctx.meas[nearest]).max(0.0)).max(0.0)
}

fn curve_without(ctx: &BudgetCtx<'_>, base: &[f64], bank: &[EqFilter], skip_idx: usize) -> Vec<f64> {
    let mut without = base.to_vec();
    for (j, flt) in bank.iter().enumerate() {
        if j == skip_idx {
            continue;
        }
        let bq = flt.biquad(ctx.fs);
        for &i in ctx.sel {
            without[i] += crate::lin_to_db(bq.response(ctx.grid[i], ctx.fs).norm());
        }
    }
    without
}

fn apply_filters(grid: &[f64], base: &[f64], filters: &[EqFilter], fs: f64) -> Vec<f64> {
    let mut out = base.to_vec();
    for flt in filters {
        add_filter_db(grid, &mut out, flt, fs);
    }
    out
}

fn add_filter_db(grid: &[f64], curve: &mut [f64], flt: &EqFilter, fs: f64) {
    let bq = flt.biquad(fs);
    for (i, &f) in grid.iter().enumerate() {
        curve[i] += crate::lin_to_db(bq.response(f, fs).norm());
    }
}

fn bank_total_cost_with_fixed(ctx: &BudgetCtx<'_>, fixed: &[EqFilter], bank: &[EqFilter]) -> f64 {
    let mut combined = Vec::with_capacity(fixed.len() + bank.len());
    combined.extend_from_slice(fixed);
    combined.extend_from_slice(bank);
    bank_total_cost(ctx.sel, ctx.grid, ctx.meas, &combined, ctx.target, ctx.guard, ctx.max_boost, ctx.fs)
}

#[allow(clippy::too_many_arguments)]
fn bank_total_cost(
    sel: &[usize],
    grid: &[f64],
    meas: &[f64],
    bank: &[EqFilter],
    target: &[f64],
    guard: &[f64],
    max_boost: f64,
    fs: f64,
) -> f64 {
    let cur = apply_filters(grid, meas, bank, fs);
    let mut cost = weighted_band_cost(sel, &cur, target, guard, max_boost);
    let mut pen = 0.0;
    for &i in sel {
        let boost = (cur[i] - meas[i]).max(0.0);
        if boost > 0.25 && guard[i] < 0.25 {
            let leak = boost * (1.0 - guard[i] * 4.0);
            pen += 1.5 * leak * leak;
        }
        let over = (boost - max_boost).max(0.0);
        if over > 0.25 {
            return f64::INFINITY;
        }
        if over > 0.0 {
            pen += 8.0 * over * over;
        }
    }
    cost += pen / sel.len().max(1) as f64;
    for flt in bank {
        if flt.q > 7.0 {
            cost += 0.02 * (flt.q - 7.0).powi(2);
        }
    }
    cost
}

fn finalize_bank(bank: &mut Vec<EqFilter>, limit: usize, next_id: &mut u32) {
    for f in bank.iter_mut() {
        f.freq_hz = if f.freq_hz < 100.0 { (f.freq_hz * 10.0).round() / 10.0 } else { f.freq_hz.round() };
        f.gain_db = (f.gain_db * 10.0).round() / 10.0;
        f.q = (f.q * 100.0).round() / 100.0;
    }
    bank.retain(|f| !f.kind.uses_gain() || f.gain_db.abs() >= 0.3);
    bank.truncate(limit);
    bank.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    for f in bank.iter_mut() {
        f.id = *next_id;
        *next_id += 1;
    }
}
