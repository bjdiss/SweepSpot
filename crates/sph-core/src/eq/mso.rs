//! Multi-Subwoofer Optimizer (MSO / Harman Sound Field Management engine).
//!
//! Jointly optimizes per-subwoofer **delay, gain, polarity, 1st/2nd-order All-Pass biquads**
//! (`Q <= 1.0`), and **per-subwoofer PEQs** across all listening seats simultaneously, followed
//! by **shared global bus PEQs** to match the Harman target curve (Welti & Devantier 2006, JAES).

use super::{
    evaluate_eq, peq, psycho, ChannelEq, EqConfig, EqFilter, EqInput, EqResult, EqScope, FilterKind, SpatialPoolMode,
};
use crate::fft::rfft;
use crate::response::log_grid;
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

struct MsoCtx<'a> {
    h_mat: Vec<Vec<Vec<Complex64>>>,
    grid: Vec<f64>,
    target_shape: Vec<f64>,
    seat_weights: &'a [f64],
    fs: f64,
}

/// Optimize multi-subwoofer (or sub + mains) integration using per-sub delay, gain, polarity,
/// all-pass phase biquads, per-sub PEQs, and shared global target PEQs.
pub fn optimize_mso(input: &EqInput, cfg: &EqConfig) -> EqResult {
    let sub_indices: Vec<usize> = input.channels.iter().enumerate().filter(|(_, c)| c.is_sub).map(|(i, _)| i).collect();
    if sub_indices.is_empty() {
        let mut res = peq::optimize_auto_peq(input, cfg);
        res.metrics.notes.insert(0, "No subwoofer channels detected — fell back to Toole-safe Auto PEQ.".into());
        return res;
    }

    let f_lo = 22.0_f64;
    let f_hi = input.crossover_hz.map_or(cfg.schroeder_hz, |fc| (fc * 2.2).max(cfg.schroeder_hz)).clamp(120.0, 260.0);
    let ctx = build_mso_ctx(input, cfg, f_lo, f_hi);

    let mut ch_eqs: Vec<ChannelEq> = input
        .channels
        .iter()
        .map(|c| ChannelEq {
            channel: c.channel,
            label: c.label.clone(),
            is_sub: c.is_sub,
            delay_ms: c.base_delay_ms,
            gain_db: c.base_gain_db,
            invert: c.base_invert,
            phase_deg: c.base_phase_deg,
            filters: Vec::new(),
        })
        .collect();

    let mut next_id = 1u32;
    stage_align_delays(&ctx, &sub_indices, &mut ch_eqs);
    let mut best_cost = mso_cost(&ctx, &ch_eqs);
    stage_allpass(&ctx, &sub_indices, &mut ch_eqs, &mut best_cost, &mut next_id);
    if sub_indices.len() >= 2 {
        stage_per_sub_peq(&ctx, &sub_indices, f_hi, &mut ch_eqs, &mut best_cost, &mut next_id);
    }
    stage_fine_polish(&ctx, &sub_indices, &mut ch_eqs, &mut best_cost);

    // Shift all channels forward so every delay is strictly causal (>= 0 ms) for real DSP export.
    let min_delay = ch_eqs.iter().map(|c| c.delay_ms).fold(0.0_f64, f64::min);
    if min_delay < 0.0 {
        for c in &mut ch_eqs {
            c.delay_ms = ((c.delay_ms - min_delay) * 100.0).round() / 100.0;
        }
    }

    let shared = fit_shared_target_eq(input, cfg, &ch_eqs, f_lo, &mut next_id);
    let ap_count: usize = ch_eqs
        .iter()
        .flat_map(|c| c.filters.iter())
        .filter(|f| matches!(f.kind, FilterKind::AllPass1 | FilterKind::AllPass2))
        .count();
    let notes = vec![
        format!(
            "Multi-Sub MSO: optimized {} sub(s) across {} seat(s) with {} all-pass biquad(s) + {} shared global PEQ(s).",
            sub_indices.len(),
            input.seat_labels.len().max(1),
            ap_count,
            shared.len()
        ),
        "Per-subwoofer all-pass and cut filters minimize seat-to-seat variance (MSV) before global target shaping."
            .into(),
    ];

    evaluate_eq(input, cfg, ch_eqs, shared, None, notes)
}

fn build_mso_ctx<'a>(input: &'a EqInput, cfg: &EqConfig, f_lo: f64, f_hi: f64) -> MsoCtx<'a> {
    let grid = log_grid(f_lo, f_hi, 64);
    let n_seats = input.seat_labels.len().max(1);
    let n_ch = input.channels.len();
    let base_len = input.channels.iter().flat_map(|c| c.seat_irs.iter().map(Vec::len)).max().unwrap_or(4096);
    let n_fft = base_len.max(32_768).next_power_of_two();
    let df = input.fs / n_fft as f64;
    let cal = input.calibration.as_ref();
    let mut h_mat: Vec<Vec<Vec<Complex64>>> = vec![vec![Vec::new(); n_ch]; n_seats];
    for (ci, ch) in input.channels.iter().enumerate() {
        for (s, seat_row) in h_mat.iter_mut().enumerate().take(n_seats) {
            let Some(ir) = ch.seat_irs.get(s) else {
                seat_row[ci] = vec![Complex64::new(0.0, 0.0); grid.len()];
                continue;
            };
            let ref_s = ch.seat_peaks.get(s).copied().unwrap_or(0.0) / input.fs;
            let spec = rfft(ir, n_fft);
            seat_row[ci] = grid
                .iter()
                .map(|&f| {
                    let cal_inv = cal.map_or(1.0, |m| crate::db_to_lin(-m.gain_db(f)));
                    psycho::sample_complex_spectrum_aligned(&spec, f, df, ref_s) * ch.xover.response(f) * cal_inv
                })
                .collect();
        }
    }
    let target_shape = grid.iter().map(|&f| cfg.target.db_at(f)).collect();
    MsoCtx { h_mat, grid, target_shape, seat_weights: &input.seat_weights, fs: input.fs }
}

fn stage_align_delays(ctx: &MsoCtx<'_>, subs: &[usize], ch_eqs: &mut [ChannelEq]) {
    let delay_pen = |eqs: &[ChannelEq]| -> f64 { subs.iter().map(|&i| 0.008 * eqs[i].delay_ms.abs()).sum() };
    let mut best_penalized = mso_cost(ctx, ch_eqs) + delay_pen(ch_eqs);
    for _round in 0..3 {
        let mut improved = false;
        for &si in subs {
            let mut best = ch_eqs[si].clone();
            for &invert in &[false, true] {
                for step in -40..=40 {
                    let delay_ms = step as f64 * 0.375;
                    for &gain_db in &[-6.0, -3.0, 0.0, 2.0, 4.0] {
                        ch_eqs[si].invert = invert;
                        ch_eqs[si].phase_deg = 0.0;
                        ch_eqs[si].delay_ms = delay_ms;
                        ch_eqs[si].gain_db = gain_db;
                        let c = mso_cost(ctx, ch_eqs) + delay_pen(ch_eqs);
                        if c < best_penalized - 1e-5 {
                            best_penalized = c;
                            best = ch_eqs[si].clone();
                            improved = true;
                        }
                    }
                }
            }
            ch_eqs[si] = best;
        }
        if !improved {
            break;
        }
    }
}

fn stage_allpass(ctx: &MsoCtx<'_>, subs: &[usize], ch_eqs: &mut [ChannelEq], best_cost: &mut f64, next_id: &mut u32) {
    let ap_freqs = [32.0, 42.0, 55.0, 70.0, 90.0, 115.0];
    let ap_qs = [0.55, 0.75, 1.0];
    for &si in subs {
        let mut best_ap: Option<EqFilter> = None;
        for &f0 in &ap_freqs {
            for &is_ap2 in &[false, true] {
                let qs: &[f64] = if is_ap2 { &ap_qs } else { &[0.707] };
                for &q in qs {
                    let cand = EqFilter {
                        id: *next_id,
                        channel: Some(ch_eqs[si].channel),
                        kind: if is_ap2 { FilterKind::AllPass2 } else { FilterKind::AllPass1 },
                        freq_hz: f0,
                        gain_db: 0.0,
                        q,
                        enabled: true,
                    };
                    ch_eqs[si].filters.push(cand);
                    let c = mso_cost(ctx, ch_eqs);
                    ch_eqs[si].filters.pop();
                    if c < *best_cost * 0.975 {
                        *best_cost = c;
                        best_ap = Some(cand);
                    }
                }
            }
        }
        if let Some(ap) = best_ap {
            ch_eqs[si].filters.push(ap);
            *next_id += 1;
        }
    }
}

fn stage_per_sub_peq(
    ctx: &MsoCtx<'_>,
    subs: &[usize],
    f_hi: f64,
    ch_eqs: &mut [ChannelEq],
    best_cost: &mut f64,
    next_id: &mut u32,
) {
    let peq_freqs = log_grid(28.0, (f_hi * 0.85).min(160.0), 18);
    let peq_gains = [-9.0, -6.0, -3.5];
    let peq_qs = [1.8, 3.5, 6.0];
    for _slot in 0..2 {
        for &si in subs {
            let mut best_flt: Option<EqFilter> = None;
            for &f0 in &peq_freqs {
                for &g in &peq_gains {
                    for &q in &peq_qs {
                        let cand = EqFilter {
                            id: *next_id,
                            channel: Some(ch_eqs[si].channel),
                            kind: FilterKind::Peaking,
                            freq_hz: (f0 * 10.0).round() / 10.0,
                            gain_db: g,
                            q,
                            enabled: true,
                        };
                        ch_eqs[si].filters.push(cand);
                        let c = mso_cost(ctx, ch_eqs);
                        ch_eqs[si].filters.pop();
                        if c < *best_cost * 0.965 {
                            *best_cost = c;
                            best_flt = Some(cand);
                        }
                    }
                }
            }
            if let Some(f) = best_flt {
                ch_eqs[si].filters.push(f);
                *next_id += 1;
            }
        }
    }
}

fn stage_fine_polish(ctx: &MsoCtx<'_>, subs: &[usize], ch_eqs: &mut [ChannelEq], best_cost: &mut f64) {
    for &si in subs {
        let (base_d, base_g) = (ch_eqs[si].delay_ms, ch_eqs[si].gain_db);
        let (mut best_d, mut best_g) = (base_d, base_g);
        for dd in [-0.6, -0.3, -0.15, 0.0, 0.15, 0.3, 0.6] {
            for dg in [-1.5, -0.5, 0.0, 0.5, 1.5] {
                ch_eqs[si].delay_ms = (base_d + dd).clamp(-15.0, 15.0);
                ch_eqs[si].gain_db = (base_g + dg).clamp(-12.0, 6.0);
                let c = mso_cost(ctx, ch_eqs);
                if c < *best_cost - 1e-6 {
                    *best_cost = c;
                    best_d = ch_eqs[si].delay_ms;
                    best_g = ch_eqs[si].gain_db;
                }
            }
        }
        ch_eqs[si].delay_ms = (best_d * 100.0).round() / 100.0;
        ch_eqs[si].gain_db = (best_g * 10.0).round() / 10.0;
    }
}

fn fit_shared_target_eq(
    input: &EqInput,
    cfg: &EqConfig,
    ch_eqs: &[ChannelEq],
    f_lo: f64,
    next_id: &mut u32,
) -> Vec<EqFilter> {
    let (post_irs, post_peaks, _) = psycho::simulate_system_irs(input, ch_eqs, &[], None);
    if post_irs.is_empty() {
        return Vec::new();
    }
    let full_grid = log_grid(20.0, 18_000.0, 200);
    let cal = input.calibration.as_ref();
    let (seat_curves, steady_seat_curves): (Vec<Vec<f64>>, Vec<Vec<f64>>) = post_irs
        .iter()
        .zip(&post_peaks)
        .map(|(ir, &pk)| {
            psycho::fdw_energy_preserving_db(
                ir,
                pk,
                input.fs,
                &full_grid,
                cfg.fdw_cycles,
                cfg.smoothing_oct.max(3.0),
                cal,
            )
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
    let guard = peq::compute_boost_allowance(&post_irs[0], post_peaks[0], input.fs, &full_grid, &seat_curves, cfg);

    let has_mains = input.channels.iter().any(|c| !c.is_sub);
    let (align_lo, align_hi) = if has_mains { (200.0, 2_000.0) } else { (40.0, 100.0) };
    let off = cfg.target.alignment_db_in(&full_grid, &steady_pooled, align_lo, align_hi);
    let target_full: Vec<f64> = full_grid.iter().map(|&f| cfg.target.db_at(f) + off).collect();

    let f_hi_shared = match cfg.scope {
        EqScope::BassOnly | EqScope::BassAndTilt => super::effective_schroeder_hi(cfg.schroeder_hz),
        EqScope::FullRange => 12_000.0,
    };
    if let Some(limit) = cfg.effective_peq_limit() {
        return super::peq_budget::optimize_limited_peq_bank(
            &full_grid,
            &pooled,
            &target_full,
            &guard,
            &seat_curves,
            (f_lo, f_hi_shared),
            has_mains,
            limit,
            input.fs,
            cfg,
            next_id,
        );
    }

    let max_total = cfg.max_filters.min(12);
    let mut shared = Vec::new();
    if cfg.subsonic_hpf_hz >= 12.0 && shared.len() < max_total {
        shared.push(EqFilter {
            id: *next_id,
            channel: None,
            kind: FilterKind::HighPass,
            freq_hz: cfg.subsonic_hpf_hz.clamp(12.0, 40.0),
            gain_db: 0.0,
            q: 0.707,
            enabled: true,
        });
        *next_id += 1;
    }
    if cfg.scope == EqScope::BassAndTilt && has_mains && shared.len() < max_total {
        if let Some(shelf) =
            peq::fit_toole_broad_shelf(&full_grid, &pooled, &target_full, cfg.schroeder_hz, cfg, *next_id)
        {
            shared.push(shelf);
            *next_id += 1;
        }
    }
    if has_mains && max_total.saturating_sub(shared.len()) >= 2 {
        let sp_guard = psycho::spatial_boost_guard(&seat_curves, cfg.spatial_mode);
        if let Some(shelf) = peq::fit_preference_bass_shelf(
            &full_grid,
            &pooled,
            &target_full,
            &shared,
            &sp_guard,
            (f_lo, f_hi_shared),
            input.fs,
            cfg,
            *next_id,
        ) {
            shared.push(shelf);
            *next_id += 1;
        }
    }
    let shared_budget = max_total.saturating_sub(shared.len());
    let shared_peqs = peq::fit_peq_bank(
        &full_grid,
        &pooled,
        &target_full,
        &guard,
        &shared,
        (f_lo, f_hi_shared),
        shared_budget,
        input.fs,
        cfg,
        next_id,
    );
    shared.extend(shared_peqs);
    shared
}

fn mso_cost(ctx: &MsoCtx<'_>, ch_eqs: &[ChannelEq]) -> f64 {
    let n_seats = ctx.h_mat.len();
    let nf = ctx.grid.len();
    let n_ch = ch_eqs.len();
    if n_seats == 0 || nf == 0 {
        return 0.0;
    }

    let ch_resp: Vec<Vec<Complex64>> = (0..n_ch)
        .map(|ci| {
            let eq = &ch_eqs[ci];
            ctx.grid
                .iter()
                .map(|&f| {
                    let mut h = Complex64::from_polar(
                        crate::db_to_lin(eq.gain_db) * if eq.invert { -1.0 } else { 1.0 },
                        -2.0 * PI * f * (eq.delay_ms * 1e-3),
                    );
                    for flt in &eq.filters {
                        h *= flt.response(f, ctx.fs);
                    }
                    h
                })
                .collect()
        })
        .collect();

    let mut seat_db = vec![vec![0.0; nf]; n_seats];
    let mut coh_loss = 0.0;
    for s in 0..n_seats {
        for fi in 0..nf {
            let mut csum = Complex64::new(0.0, 0.0);
            let mut psum = 0.0;
            for ci in 0..n_ch {
                let v = ctx.h_mat[s][ci][fi] * ch_resp[ci][fi];
                csum += v;
                psum += v.norm_sqr();
            }
            let cpow = csum.norm_sqr().max(1e-30);
            seat_db[s][fi] = 10.0 * cpow.log10();
            if psum > 1e-24 {
                let eff_db = 10.0 * (cpow / psum).log10();
                if eff_db < -1.5 {
                    coh_loss += -eff_db - 1.5;
                }
            }
        }
    }

    let avg = psycho::weighted_power_avg(&seat_db, ctx.seat_weights);
    let offset = avg.iter().zip(&ctx.target_shape).map(|(a, t)| a - t).sum::<f64>() / nf as f64;
    let mut err_sq = 0.0;
    let mut msv_sq = 0.0;
    for fi in 0..nf {
        let d = avg[fi] - (ctx.target_shape[fi] + offset);
        let w = if d < 0.0 { 1.5 } else { 0.8 };
        err_sq += w * d * d;
        if n_seats >= 2 {
            let m = seat_db.iter().map(|c| c[fi]).sum::<f64>() / n_seats as f64;
            let v = seat_db.iter().map(|c| (c[fi] - m).powi(2)).sum::<f64>() / (n_seats - 1) as f64;
            msv_sq += v;
        }
    }
    (err_sq / nf as f64).sqrt() + 0.85 * (msv_sq / nf as f64).sqrt() + 0.25 * (coh_loss / (n_seats * nf) as f64)
}
