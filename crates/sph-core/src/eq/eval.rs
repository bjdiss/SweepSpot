//! Input builders (from Room Planner layouts or Measured takes) and closed-loop EQ evaluation.

use super::{
    mimo_art, psycho, ChannelEq, EqChannelInput, EqConfig, EqFilter, EqInput, EqMetrics, EqResult, EqScope,
    MimoFirMatrix,
};
use crate::assess::{bass_members, AssessOptions, TakeInput};
use crate::fft::{irfft, rfft};
use crate::groupdelay::{bass_ringing_decays, group_delay, GroupDelay};
use crate::planner::Layout;
use crate::response::log_grid;
use crate::room::{ModalModel, Point3};
use crate::score::{bass_target_roughness, fazenda_decay_ratio, EqPlan};
use crate::sub_config::CrossoverFilterMode;
use crate::sum::Xover;
use rustfft::num_complex::Complex64;
use std::collections::BTreeMap;
use std::f64::consts::{PI, SQRT_2};

/// Build an [`EqInput`] from a measured position's takes (aligned on each take's drift-corrected
/// common time axis so coherent summation, MSO, and MIMO ART preserve exact phase).
pub fn input_from_measured(
    name: &str,
    takes: &[TakeInput<'_>],
    opts: &AssessOptions,
    room_schroeder_hz: Option<f64>,
) -> Option<EqInput> {
    let first = takes.first()?;
    let (mains, subs) = bass_members(first.report);
    let members: Vec<usize> = mains.iter().chain(&subs).copied().collect();
    if members.is_empty() {
        return None;
    }
    let fs = first.measurement.fs;
    if !fs.is_finite() || fs <= 1000.0 {
        return None;
    }

    // Group takes by mic point, picking the latest take per point (sorted by point index).
    let mut by_point: BTreeMap<usize, &TakeInput<'_>> = BTreeMap::new();
    for t in takes {
        by_point.insert(t.point, t);
    }
    let seat_takes: Vec<(usize, &TakeInput<'_>)> = by_point.into_iter().collect();
    let n_seats = seat_takes.len();
    let seat_labels: Vec<String> = seat_takes
        .iter()
        .map(|&(pt, _)| match pt {
            0 => "Center".to_string(),
            1 => "Left seat".to_string(),
            2 => "Right seat".to_string(),
            3 => "Front seat".to_string(),
            4 => "Back seat".to_string(),
            k => format!("Seat {}", k + 1),
        })
        .collect();
    let seat_weights = vec![1.0 / n_seats.max(1) as f64; n_seats];

    let fc = if !subs.is_empty() && !mains.is_empty() { opts.crossover_hz } else { None };
    let mut channels = Vec::with_capacity(members.len());

    // Align all channel IRs per seat onto a single common time origin (`t0 = min start_s`).
    let mut seat_t0 = Vec::with_capacity(n_seats);
    let mut seat_len = Vec::with_capacity(n_seats);
    for &(_, t) in &seat_takes {
        let mut t_min = f64::INFINITY;
        let mut t_end = f64::NEG_INFINITY;
        for &ch in &members {
            if let Some(cap) = t.measurement.capture(ch) {
                t_min = t_min.min(cap.start_s);
                t_end = t_end.max(cap.start_s + cap.ir.len() as f64 / fs);
            }
        }
        if !t_min.is_finite() {
            return None;
        }
        let max_len = ((1.5 * fs).round() as usize).clamp(65_536, 131_072);
        let len = (((t_end - t_min) * fs).ceil() as usize).clamp(4096, max_len);
        seat_t0.push(t_min);
        seat_len.push(len);
    }

    for &ch in &members {
        let rep = first.report.speaker(ch);
        let is_sub = rep.is_some_and(|s| s.is_sub);
        let label = rep.map_or_else(|| format!("Ch {}", ch + 1), |s| s.label.clone());
        let xover = match (fc, is_sub) {
            (Some(f), true) => Xover::LowPass(f),
            (Some(f), false) if opts.crossover_mode == CrossoverFilterMode::Lr24Both => Xover::HighPass(f),
            _ => Xover::None,
        };
        let f_low_hz = if is_sub {
            20.0
        } else {
            rep.and_then(|s| s.bass_band.map(|(lo, _)| lo)).unwrap_or(45.0).clamp(25.0, 80.0)
        };
        let f_high_hz = if is_sub { 200.0 } else { 18_000.0 };

        let manual = if opts.align_subs {
            Default::default()
        } else {
            opts.manual_subs.get(&ch).copied().unwrap_or_default().clamped()
        };
        let mut seat_irs = Vec::with_capacity(n_seats);
        let mut seat_peaks = Vec::with_capacity(n_seats);
        for (si, &(_, t)) in seat_takes.iter().enumerate() {
            let mut aligned = vec![0.0; seat_len[si]];
            let mut pk = 0.0;
            if let Some(cap) = t.measurement.capture(ch) {
                if !cap.start_s.is_finite() || !seat_t0[si].is_finite() {
                    seat_irs.push(aligned);
                    seat_peaks.push(pk);
                    continue;
                }
                let shift_samples = (cap.start_s - seat_t0[si]) * fs;
                if !shift_samples.is_finite() || shift_samples.abs() > (aligned.len() + cap.ir.len()) as f64 {
                    seat_irs.push(aligned);
                    seat_peaks.push(pk);
                    continue;
                }
                let int_shift = shift_samples.round();
                let frac_s = (shift_samples - int_shift) / fs;
                let shift = int_shift as isize;
                if frac_s.abs() > 1e-9 && cap.ir.len() >= 2 {
                    let n_fft = (cap.ir.len() + 64).next_power_of_two();
                    let df = fs / n_fft as f64;
                    let mut sp = rfft(&cap.ir, n_fft);
                    for (k, bin) in sp.iter_mut().enumerate() {
                        *bin *= Complex64::from_polar(1.0, -2.0 * PI * k as f64 * df * frac_s);
                    }
                    let shifted = irfft(sp, n_fft);
                    for (i, &v) in shifted.iter().take(cap.ir.len() + 32).enumerate() {
                        if let Some(dst) = (i as isize).checked_add(shift) {
                            if dst >= 0 && (dst as usize) < aligned.len() {
                                aligned[dst as usize] = v;
                            }
                        }
                    }
                } else {
                    for (i, &v) in cap.ir.iter().enumerate() {
                        if let Some(dst) = (i as isize).checked_add(shift) {
                            if dst >= 0 && (dst as usize) < aligned.len() {
                                aligned[dst as usize] = v;
                            }
                        }
                    }
                }
                pk = (cap.peak_in_ir + shift_samples).clamp(0.0, (aligned.len() - 1) as f64);
            }
            seat_irs.push(aligned);
            seat_peaks.push(pk);
        }

        let (base_invert, base_phase_deg) = if is_sub {
            let eff = manual.effective_phase_deg();
            if (eff - 180.0).abs() < 0.5 {
                (true, 0.0)
            } else {
                (false, eff)
            }
        } else {
            (false, 0.0)
        };
        channels.push(EqChannelInput {
            channel: ch,
            label,
            is_sub,
            xover,
            f_low_hz,
            f_high_hz,
            base_delay_ms: if is_sub { manual.delay_ms } else { 0.0 },
            base_gain_db: if is_sub { manual.gain_db } else { 0.0 },
            base_invert,
            base_phase_deg,
            seat_irs,
            seat_peaks,
        });
    }

    Some(EqInput {
        fs,
        source_name: format!("Measured · {name}"),
        is_measured: true,
        room_schroeder_hz,
        crossover_hz: fc,
        seat_labels,
        seat_weights,
        calibration: first.calibration.cloned(),
        channels,
    })
}

/// Build an [`EqInput`] from a Room Planner [`Layout`] using its modal transfer model so users
/// can run Auto PEQ, MSO, MIMO ART, and Mixed-Phase FIR without a microphone.
pub fn input_from_planner_layout(layout: &Layout, fs: f64) -> Option<EqInput> {
    if !fs.is_finite() || fs <= 1000.0 {
        return None;
    }
    let active_speakers: Vec<(usize, &crate::planner::PlannedSpeaker)> =
        layout.speakers.iter().enumerate().filter(|(_, sp)| !sp.disabled).collect();
    if active_speakers.is_empty() {
        return None;
    }

    let (seat_pts, seat_labels) = planner_seats(layout);
    let raw_w = crate::seat_weights::normalize(layout.seat_weights, seat_pts.len());
    let seat_weights = raw_w[..seat_pts.len()].to_vec();

    let eff_rt60 = crate::planner::effective_rt60_s(layout);
    let mut modal = ModalModel::new(layout.room, 340.0, eff_rt60, crate::SPEED_OF_SOUND);
    crate::planner::wall_construction::apply_wall_model(&mut modal, layout.wall_construction);
    crate::treatment::apply_modal_damping_typed(&mut modal, &layout.objects, &layout.panel_types);
    let rt60 = crate::treatment::effective_lf_rt60(&modal);
    let schroeder = (2000.0 * (rt60 / layout.room.volume().max(1.0)).sqrt()).clamp(90.0, 450.0);

    let has_subs = active_speakers.iter().any(|(_, sp)| sp.role.is_sub());
    let has_mains = active_speakers.iter().any(|(_, sp)| !sp.role.is_sub());
    let fc = if has_subs && has_mains { Some(layout.crossover_hz.clamp(30.0, 200.0)) } else { None };

    let ir_len: usize = (0.5 * fs).round().clamp(16_384.0, 96_000.0) as usize;
    let n_fft: usize = (ir_len + 8_192).next_power_of_two().max(32_768);
    let pre_samples: usize = (0.012 * fs) as usize;
    let df = fs / n_fft as f64;
    let bins = n_fft / 2 + 1;
    let freqs: Vec<f64> = (0..bins).map(|k| k as f64 * df).collect();
    let modal_bins = ((320.0 / df).ceil() as usize).min(bins - 1);
    let rcv_shapes: Vec<Vec<f64>> = seat_pts.iter().map(|p| modal.shapes(p)).collect();

    let mut channels = Vec::with_capacity(active_speakers.len());
    for (idx, sp) in active_speakers {
        let is_sub = sp.role.is_sub();
        let src_pt = layout.speaker_bass_pos(idx);
        let src_shape = modal.shapes(&src_pt);
        let xover = match (fc, is_sub) {
            (Some(f), true) => Xover::LowPass(f),
            (Some(f), false) if layout.crossover_mode == CrossoverFilterMode::Lr24Both => Xover::HighPass(f),
            _ => Xover::None,
        };
        let f_low_hz = if is_sub {
            20.0
        } else if sp.is_tower() {
            38.0
        } else {
            52.0
        };
        let f_high_hz = if is_sub { 200.0 } else { 18_000.0 };
        let (seat_irs, seat_peaks) = synthesize_modal_seat_irs(
            &modal,
            &src_pt,
            &src_shape,
            &seat_pts,
            &rcv_shapes,
            is_sub,
            f_low_hz,
            &freqs,
            modal_bins,
            n_fft,
            ir_len,
            pre_samples,
            fs,
        );
        let label = if is_sub { format!("Sub {}", idx + 1) } else { sp.role.name().to_string() };
        let sub_tune = if is_sub && !layout.auto_align_subs { sp.sub_tune } else { Default::default() };
        let eff_phase = sub_tune.effective_phase_deg();
        let (base_invert, base_phase_deg) =
            if (eff_phase - 180.0).abs() < 0.5 { (true, 0.0) } else { (false, eff_phase) };
        channels.push(EqChannelInput {
            channel: idx,
            label,
            is_sub,
            xover,
            f_low_hz,
            f_high_hz,
            base_delay_ms: sub_tune.delay_ms,
            base_gain_db: sub_tune.gain_db,
            base_invert,
            base_phase_deg,
            seat_irs,
            seat_peaks,
        });
    }

    Some(EqInput {
        fs,
        source_name: format!(
            "Room planner ({:.1} × {:.1} × {:.1} m)",
            layout.room.width,
            layout.room.length,
            layout.room.mean_height()
        ),
        is_measured: false,
        room_schroeder_hz: Some(schroeder),
        crossover_hz: fc,
        seat_labels,
        seat_weights,
        calibration: None,
        channels,
    })
}

fn planner_seats(layout: &Layout) -> (Vec<Point3>, Vec<String>) {
    const LABELS: [&str; 5] = ["Center", "Left seat", "Right seat", "Far left", "Far right"];
    let (pts, n) = crate::planner::layout_points(layout.room, layout);
    (pts[..n].to_vec(), LABELS[..n].iter().map(|&s| s.into()).collect())
}

#[allow(clippy::too_many_arguments)]
fn synthesize_modal_seat_irs(
    modal: &ModalModel,
    src_pt: &Point3,
    src_shape: &[f64],
    seat_pts: &[Point3],
    rcv_shapes: &[Vec<f64>],
    is_sub: bool,
    f_low_hz: f64,
    freqs: &[f64],
    modal_bins: usize,
    n_fft: usize,
    ir_len: usize,
    pre_samples: usize,
    fs: f64,
) -> (Vec<Vec<f64>>, Vec<f64>) {
    let modal_freqs = &freqs[..=modal_bins];
    let bins = freqs.len();
    let mut seat_irs = Vec::with_capacity(seat_pts.len());
    let mut seat_peaks = Vec::with_capacity(seat_pts.len());

    for (si, rcv_pt) in seat_pts.iter().enumerate() {
        let dist = src_pt.dist(rcv_pt).max(0.25);
        // `modal.transfer` already contains physical propagation delay `dist / c`; match `direct`
        // to the exact same acoustic arrival instant so the 200–300 Hz blend is phase-coherent.
        let arrival_s = pre_samples as f64 / fs + dist / crate::SPEED_OF_SOUND;
        let modal_tf = modal.transfer(src_shape, &rcv_shapes[si], modal_freqs);
        let mut spec = vec![Complex64::new(0.0, 0.0); bins];
        let free_amp = 1.0 / dist;

        for (k, &f) in freqs.iter().enumerate() {
            if k == 0 {
                continue;
            }
            let s_hp = Complex64::new(0.0, f / f_low_hz);
            let spk_hp = (s_hp * s_hp) / (s_hp * s_hp + s_hp * SQRT_2 + 1.0);
            let spk_lp = if is_sub {
                let s_lp = Complex64::new(0.0, f / 260.0);
                Complex64::new(1.0, 0.0) / (s_lp * s_lp + s_lp * SQRT_2 + 1.0)
            } else {
                Complex64::new(1.0, 0.0)
            };
            let hf_tilt = if f > 250.0 { crate::db_to_lin(-0.65 * (f / 250.0).log2()) } else { 1.0 };
            let direct = Complex64::from_polar(free_amp * hf_tilt, -2.0 * PI * f * arrival_s);
            let room_h = if k <= modal_bins {
                let m_h = modal_tf[k] * Complex64::from_polar(1.0, -2.0 * PI * f * (pre_samples as f64 / fs));
                if f <= 200.0 {
                    m_h
                } else if f >= 300.0 {
                    direct
                } else {
                    let t = 0.5 * (1.0 - (PI * (f - 200.0) / 100.0).cos());
                    m_h * (1.0 - t) + direct * t
                }
            } else {
                direct
            };
            spec[k] = room_h * spk_hp * spk_lp;
        }
        let mut ir = irfft(spec, n_fft);
        ir.truncate(ir_len);
        crate::window::fade_out(&mut ir, (0.04 * fs) as usize);
        seat_peaks.push((arrival_s * fs).clamp(0.0, (ir_len - 1) as f64));
        seat_irs.push(ir);
    }
    (seat_irs, seat_peaks)
}

/// Re-evaluate a filter bank / MIMO matrix against `input` to produce full curves & metrics.
pub fn evaluate_eq(
    input: &EqInput,
    cfg: &EqConfig,
    channels: Vec<ChannelEq>,
    shared_filters: Vec<EqFilter>,
    mimo_fir: Option<MimoFirMatrix>,
    notes: Vec<String>,
) -> EqResult {
    let grid_hz = log_grid(20.0, 20_000.0, 240);
    let decay_grid_hz = log_grid(20.0, 300.0, 120);
    let gd_grid_hz = log_grid(20.0, 1_000.0, 140);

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
            phase_deg: c.base_phase_deg,
            filters: Vec::new(),
        })
        .collect();

    let (before_seat_irs, before_peaks, before_per_ch) = psycho::simulate_system_irs(input, &base_channels, &[], None);
    let (after_seat_irs, after_peaks, after_per_ch) =
        psycho::simulate_system_irs(input, &channels, &shared_filters, mimo_fir.as_ref());

    let cal = input.calibration.as_ref();
    let smooth_oct = cfg.smoothing_oct.clamp(3.0, 24.0);
    let before_seats_db: Vec<Vec<f64>> =
        before_seat_irs.iter().map(|ir| psycho::ir_smoothed_db(ir, input.fs, &grid_hz, smooth_oct, cal)).collect();
    let after_seats_db: Vec<Vec<f64>> =
        after_seat_irs.iter().map(|ir| psycho::ir_smoothed_db(ir, input.fs, &grid_hz, smooth_oct, cal)).collect();

    let before_system_db = psycho::weighted_power_avg(&before_seats_db, &input.seat_weights);
    let after_system_db = psycho::weighted_power_avg(&after_seats_db, &input.seat_weights);

    let has_mains = input.channels.iter().any(|c| !c.is_sub);
    let (align_lo, align_hi) = if has_mains { (200.0, 2_000.0) } else { (40.0, 100.0) };
    let target_off = cfg.target.alignment_db_in(&grid_hz, &before_system_db, align_lo, align_hi);
    let target_aligned_db: Vec<f64> = grid_hz.iter().map(|&f| cfg.target.db_at(f) + target_off).collect();
    let (target_lo_db, target_hi_db): (Vec<f64>, Vec<f64>) = grid_hz
        .iter()
        .map(|&f| {
            let (lo, hi) = cfg.target.range_at(f);
            (lo + target_off, hi + target_off)
        })
        .unzip();
    let filter_transfer_db: Vec<f64> =
        after_system_db.iter().zip(&before_system_db).map(|(a, b)| (a - b).clamp(-24.0, 24.0)).collect();

    let before_decay = before_seat_irs
        .first()
        .zip(before_peaks.first())
        .map_or_else(Vec::new, |(ir, pk)| bass_ringing_decays(ir, *pk, input.fs));
    let after_decay = after_seat_irs
        .first()
        .zip(after_peaks.first())
        .map_or_else(Vec::new, |(ir, pk)| bass_ringing_decays(ir, *pk, input.fs));
    let before_gd = before_seat_irs
        .first()
        .zip(before_peaks.first())
        .map_or_else(GroupDelay::default, |(ir, pk)| group_delay(ir, *pk, input.fs, &gd_grid_hz, 6.0));
    let after_gd = after_seat_irs
        .first()
        .zip(after_peaks.first())
        .map_or_else(GroupDelay::default, |(ir, pk)| group_delay(ir, *pk, input.fs, &gd_grid_hz, 6.0));

    let metrics = compute_metrics(
        input,
        cfg,
        &channels,
        &shared_filters,
        mimo_fir.as_ref(),
        &grid_hz,
        &before_system_db,
        &after_system_db,
        &target_aligned_db,
        &before_seats_db,
        &after_seats_db,
        &before_decay,
        &after_decay,
        &before_seat_irs,
        &before_peaks,
        &after_seat_irs,
        &after_peaks,
        notes,
    );

    let per_channel_before_db = before_per_ch
        .into_iter()
        .map(|(ch, label, ir)| (ch, label, psycho::ir_smoothed_db(&ir, input.fs, &grid_hz, smooth_oct, cal)))
        .collect();
    let per_channel_after_db = after_per_ch
        .into_iter()
        .map(|(ch, label, ir)| (ch, label, psycho::ir_smoothed_db(&ir, input.fs, &grid_hz, smooth_oct, cal)))
        .collect();

    let mut out_cfg = cfg.clone();
    if input.fs.is_finite() && input.fs > 10.0 {
        out_cfg.sample_rate = input.fs;
    }

    EqResult {
        config: out_cfg,
        channels,
        shared_filters,
        mimo_fir,
        grid_hz,
        before_system_db,
        after_system_db,
        target_aligned_db,
        target_lo_db,
        target_hi_db,
        filter_transfer_db,
        before_seats_db,
        after_seats_db,
        decay_grid_hz,
        before_decay,
        after_decay,
        gd_grid_hz,
        before_gd,
        after_gd,
        per_channel_before_db,
        per_channel_after_db,
        metrics,
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_metrics(
    input: &EqInput,
    cfg: &EqConfig,
    channels: &[ChannelEq],
    shared_filters: &[EqFilter],
    mimo_fir: Option<&MimoFirMatrix>,
    grid_hz: &[f64],
    before_system_db: &[f64],
    after_system_db: &[f64],
    target_aligned_db: &[f64],
    before_seats_db: &[Vec<f64>],
    after_seats_db: &[Vec<f64>],
    before_decay: &[crate::groupdelay::Ringing],
    after_decay: &[crate::groupdelay::Ringing],
    before_seat_irs: &[Vec<f64>],
    before_peaks: &[f64],
    after_seat_irs: &[Vec<f64>],
    after_peaks: &[f64],
    notes: Vec<String>,
) -> EqMetrics {
    let f_lo = input.channels.iter().map(|c| c.f_low_hz).fold(f64::INFINITY, f64::min).clamp(22.0, 60.0);
    let f_hi = match cfg.scope {
        EqScope::BassOnly | EqScope::BassAndTilt => super::effective_schroeder_hi(cfg.schroeder_hz),
        EqScope::FullRange => 12_000.0,
    };
    let n_grid = grid_hz.len().min(before_system_db.len()).min(after_system_db.len()).min(target_aligned_db.len());
    let sel: Vec<usize> = (0..n_grid).filter(|&i| grid_hz[i] >= f_lo && grid_hz[i] <= f_hi).collect();
    let sel_before: Vec<f64> = sel.iter().map(|&i| before_system_db[i]).collect();
    let sel_after: Vec<f64> = sel.iter().map(|&i| after_system_db[i]).collect();
    let sel_target: Vec<f64> = sel.iter().map(|&i| target_aligned_db[i]).collect();

    let roughness_before_db = bass_target_roughness(&sel_before, &sel_target, EqPlan::None);
    let roughness_after_db = bass_target_roughness(&sel_after, &sel_target, EqPlan::None);

    let msv_band = (f_lo, cfg.schroeder_hz.max(150.0));
    let msv_before_db = psycho::mean_spatial_std(before_seats_db, grid_hz, msv_band);
    let msv_after_db = psycho::mean_spatial_std(after_seats_db, grid_hz, msv_band);

    let worst_fazenda = |decays: &[crate::groupdelay::Ringing]| {
        decays.iter().copied().filter(|d| d.freq_hz >= f_lo && d.freq_hz <= 280.0 && d.decay_ms > 0.0).max_by(|a, b| {
            fazenda_decay_ratio(a.freq_hz, a.decay_ms).total_cmp(&fazenda_decay_ratio(b.freq_hz, b.decay_ms))
        })
    };
    let worst_ring_before = worst_fazenda(before_decay);
    let worst_ring_after = worst_fazenda(after_decay);
    let fazenda_ratio_before = worst_ring_before.map_or(0.0, |r| fazenda_decay_ratio(r.freq_hz, r.decay_ms));
    let fazenda_ratio_after = worst_ring_after.map_or(0.0, |r| fazenda_decay_ratio(r.freq_hz, r.decay_ms));

    let (iso_t20_before_ms, c50_before_db) = before_seat_irs
        .first()
        .zip(before_peaks.first())
        .map_or((None, None), |(ir, pk)| psycho::iso3382_bass_metrics(ir, *pk, input.fs));
    let (iso_t20_after_ms, c50_after_db) = after_seat_irs
        .first()
        .zip(after_peaks.first())
        .map_or((None, None), |(ir, pk)| psycho::iso3382_bass_metrics(ir, *pk, input.fs));

    let headroom_channels: Vec<ChannelEq> = channels
        .iter()
        .map(|ch| {
            let base_g = input.channels.iter().find(|ic| ic.channel == ch.channel).map_or(0.0, |ic| ic.base_gain_db);
            let mut c = ch.clone();
            c.gain_db = ch.gain_db - base_g;
            c
        })
        .collect();
    let (max_boost_db, max_cut_db, preamp_db) =
        psycho::compute_headroom(&headroom_channels, shared_filters, mimo_fir, input.fs);
    let active_filter_count = shared_filters.iter().filter(|f| f.enabled).count()
        + channels.iter().map(|c| c.filters.iter().filter(|f| f.enabled).count()).sum::<usize>();
    let fir_taps = mimo_fir.map_or(0, |m| m.tap_len);
    let support_contributions =
        mimo_fir.map(|m| mimo_art::summarize_support_contributions(input, cfg, m)).unwrap_or_default();

    EqMetrics {
        roughness_before_db,
        roughness_after_db,
        msv_before_db,
        msv_after_db,
        fazenda_ratio_before,
        fazenda_ratio_after,
        worst_ring_before,
        worst_ring_after,
        iso_t20_before_ms,
        iso_t20_after_ms,
        c50_before_db,
        c50_after_db,
        max_boost_db,
        max_cut_db,
        preamp_db,
        active_filter_count,
        fir_taps,
        schroeder_hz: cfg.schroeder_hz,
        eval_band_hz: (f_lo, f_hi),
        support_contributions,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::FilterKind;
    use crate::planner::LayoutPreset;
    use crate::room::{CutoutCorner, Footprint, RoomDims};

    #[test]
    fn planner_seats_matches_layout_points_and_room_cutout() {
        let mut room = RoomDims::new(5.0, 6.0, 2.6);
        room.footprint = Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2.0, cut_length: 2.0 };
        let mut layout = Layout::preset(room, LayoutPreset::Stereo);
        layout.area = 2;
        layout.seat = Point3::new(3.8, 3.2, 1.0);
        layout.speakers[0].pos = Point3::new(0.5, 2.0, 1.0);
        layout.speakers[1].pos = Point3::new(0.5, 3.5, 1.0);
        let (pts, labels) = planner_seats(&layout);
        let (want, n) = crate::planner::layout_points(layout.room, &layout);
        assert_eq!(pts, want[..n].to_vec());
        assert_eq!(labels, vec!["Center", "Left seat", "Right seat", "Far left", "Far right"]);
        assert!(pts.iter().all(|p| layout.room.signed_wall_distance_xy(p.x, p.y) >= 0.04));
    }

    #[test]
    fn preamp_excludes_preexisting_base_sub_gain() {
        let mut ch_in = EqChannelInput {
            channel: 0,
            label: "Sub".into(),
            is_sub: true,
            xover: Xover::None,
            f_low_hz: 20.0,
            f_high_hz: 200.0,
            base_delay_ms: 0.0,
            base_gain_db: 12.0,
            base_invert: false,
            base_phase_deg: 0.0,
            seat_irs: vec![vec![1.0]],
            seat_peaks: vec![0.0],
        };
        let input = EqInput {
            fs: 48_000.0,
            source_name: "Test".into(),
            is_measured: true,
            room_schroeder_hz: Some(150.0),
            crossover_hz: None,
            seat_labels: vec!["Center".into()],
            seat_weights: vec![1.0],
            calibration: None,
            channels: vec![ch_in.clone()],
        };
        let ch_eq = ChannelEq {
            channel: 0,
            label: "Sub".into(),
            is_sub: true,
            delay_ms: 0.0,
            gain_db: 12.0,
            invert: false,
            phase_deg: 0.0,
            filters: Vec::new(),
        };
        let res = evaluate_eq(&input, &EqConfig::default(), vec![ch_eq], vec![], None, vec![]);
        assert!(
            res.metrics.preamp_db.abs() < 1e-6,
            "base_gain_db should not trigger preamp cut: {}",
            res.metrics.preamp_db
        );

        ch_in.base_gain_db = 0.0;
        let input_boost = EqInput { channels: vec![ch_in], ..input };
        let ch_eq_boost = ChannelEq {
            channel: 0,
            label: "Sub".into(),
            is_sub: true,
            delay_ms: 0.0,
            gain_db: 0.0,
            invert: false,
            phase_deg: 0.0,
            filters: vec![EqFilter {
                id: 1,
                channel: Some(0),
                kind: FilterKind::Peaking,
                freq_hz: 60.0,
                gain_db: 3.0,
                q: 2.0,
                enabled: true,
            }],
        };
        let res_b = evaluate_eq(&input_boost, &EqConfig::default(), vec![ch_eq_boost], vec![], None, vec![]);
        assert!(res_b.metrics.preamp_db < -2.9, "PEQ boost must still trigger preamp cut: {}", res_b.metrics.preamp_db);
    }
}
