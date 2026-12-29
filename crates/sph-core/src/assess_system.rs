//! Coherent multi-speaker bass system evaluation for [`super::assess`].

use super::{extension_hz, extension_hz_from, mean, AssessOptions, SystemView, TakeInput, BASS_TOP_HZ};
use crate::freq_limits::intersect_sweep_bands;
use crate::groupdelay::{bass_ringing_decays, Ringing};
use crate::insights::bass_grid;
use crate::response::{log_grid, Spectrum};
use crate::score::{bass_low_edge_hz, bass_roughness};
use crate::sub_config::CrossoverFilterMode;
use crate::sum::{align_subs_with_limits, Alignment, MemberCfg, Prepared, SubSetting, Xover};
use std::collections::BTreeMap;

struct ResolvedSystemCfg {
    alignment: Option<Alignment>,
    base: Vec<MemberCfg>,
    cfg: Vec<MemberCfg>,
    has_manual_delta: bool,
    active_subs: Vec<SubSetting>,
}

fn resolve_system_cfg(
    prepared: &[(usize, &TakeInput, Prepared)],
    members: &[usize],
    mains: &[usize],
    subs: &[usize],
    fc: Option<f64>,
    sweep_band: Option<(f64, f64)>,
    opts: &AssessOptions,
) -> ResolvedSystemCfg {
    let base: Vec<MemberCfg> = members
        .iter()
        .map(|ch| {
            let is_sub = subs.contains(ch);
            let xover = match (fc, is_sub, opts.crossover_mode) {
                (Some(f), true, _) => Xover::LowPass(f),
                (Some(f), false, CrossoverFilterMode::Lr24Both) => Xover::HighPass(f),
                (Some(_), false, CrossoverFilterMode::MainsFullRange) | (None, _, _) => Xover::None,
            };
            MemberCfg { xover, ..Default::default() }
        })
        .collect();
    let is_sub: Vec<bool> = members.iter().map(|ch| subs.contains(ch)).collect();
    let align_fc = fc.or(opts.align_crossover_hz).unwrap_or(80.0);
    let alignment = if opts.align_subs && !subs.is_empty() && !mains.is_empty() {
        let pts: Vec<&Prepared> = prepared.iter().map(|(_, _, p)| p).collect();
        let cals: Vec<Option<&crate::calibration::Calibration>> =
            prepared.iter().map(|(_, t, _)| t.calibration).collect();
        align_subs_with_limits(&pts, &cals, &base, &is_sub, align_fc, &opts.target, opts.freq_limits, sweep_band)
    } else {
        None
    };
    let (cfg, has_manual_delta) = if let Some(a) = &alignment {
        (a.cfg.clone(), false)
    } else {
        let mut manual_cfg = base.clone();
        let mut changed = false;
        for (k, ch) in members.iter().enumerate() {
            if is_sub[k] {
                if let Some(tune) = opts.manual_subs.get(ch).map(|t| t.clamped()) {
                    if !tune.is_zero() {
                        manual_cfg[k].delay_ms = tune.delay_ms;
                        manual_cfg[k].invert = tune.invert;
                        manual_cfg[k].phase_deg = tune.phase_deg;
                        manual_cfg[k].gain_db = tune.gain_db;
                        changed = true;
                    }
                }
            }
        }
        (manual_cfg, changed)
    };
    let active_subs: Vec<SubSetting> = members
        .iter()
        .enumerate()
        .filter(|(k, _)| is_sub[*k])
        .map(|(k, &ch)| SubSetting {
            channel: ch,
            delay_ms: cfg[k].delay_ms,
            invert: cfg[k].invert,
            phase_deg: cfg[k].phase_deg,
            gain_db: cfg[k].gain_db,
        })
        .collect();
    ResolvedSystemCfg { alignment, base, cfg, has_manual_delta, active_subs }
}

#[allow(clippy::too_many_arguments)]
fn build_system_notes(
    takes: &[TakeInput],
    members: &[usize],
    mains: &[usize],
    subs: &[usize],
    dgrid: &[f64],
    curve_db: &[f64],
    power_sum_db: &[f64],
    band: (f64, f64),
    roughness_db: f64,
    alignment: Option<&Alignment>,
    opts: &AssessOptions,
) -> Vec<String> {
    let mut notes = Vec::new();
    if members.len() >= 2 {
        let gain: Vec<(f64, f64)> = dgrid
            .iter()
            .zip(curve_db.iter().zip(power_sum_db))
            .filter(|(f, _)| **f >= band.0 && **f <= band.1.min(200.0))
            .map(|(f, (a, b))| (*f, a - b))
            .collect();
        if let Some(&(f, g)) = gain.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
            if g <= -6.0 {
                notes.push(format!(
                    "At {f:.0} Hz the speakers cancel each other: together they are {:.0} dB below what they \
                     give separately. That is a dip no EQ can fill — moving one of them changes it.",
                    -g
                ));
            }
        }
        if mains.len() == 2 && subs.is_empty() && opts.shared_sub {
            notes.push(
                "Stereo-fed subwoofer (combined): this coherent sum is what you hear on mono bass. \
                 Move the subwoofer or adjust its phase/gain knobs and compare positions, or switch \
                 Setup → Shared sub (2.1) to \u{201c}Separate (2 passes)\u{201d} to isolate and align it."
                    .to_string(),
            );
        } else if mains.len() == 2 && subs.is_empty() {
            let lr_alone: Vec<f64> =
                mains.iter().filter_map(|ch| takes[0].report.speaker(*ch).map(|s| s.bass_rough_db)).collect();
            if let Some(alone) = mean(lr_alone.iter().copied()) {
                if roughness_db + 1.0 < alone {
                    notes.push(format!(
                        "Playing together, left and right smooth each other's bass: ±{roughness_db:.1} dB \
                         together vs ±{alone:.1} dB each alone (interference cancels some room modes)."
                    ));
                } else if roughness_db > alone + 1.0 {
                    notes.push(format!(
                        "Playing together, left and right make the bass rougher: ±{roughness_db:.1} dB together \
                         vs ±{alone:.1} dB each alone. Their distances to the room boundaries differ in a way that \
                         makes them fight; mirror-symmetric placement usually helps."
                    ));
                }
            }
        }
    }
    if let Some(a) = alignment {
        for s in &a.subs {
            let label =
                takes[0].report.speaker(s.channel).map_or_else(|| format!("Ch {}", s.channel + 1), |r| r.label.clone());
            notes.push(format!(
                "{label}: delay {:+.2} ms{}, level {:+.1} dB. Crossover region ±{:.1} → ±{:.1} dB, summation {:+.1} → {:+.1} dB.",
                s.delay_ms,
                if s.invert { ", polarity inverted" } else { "" },
                s.gain_db,
                a.rms_before_db,
                a.rms_after_db,
                a.efficiency_before_db,
                a.efficiency_after_db
            ));
        }
    }
    notes
}

fn takes_sweep_band(takes: &[TakeInput]) -> Option<(f64, f64)> {
    takes.iter().fold(None, |acc, t| intersect_sweep_bands(acc, t.measurement.sweep_band_hz))
}

fn compute_level_vs_target(
    takes: &[TakeInput],
    mains: &[usize],
    bgrid: &[f64],
    area_bass: &[f64],
    band: (f64, f64),
    sweep_band: Option<(f64, f64)>,
    opts: &AssessOptions,
) -> Option<f64> {
    if mains.is_empty() {
        return None;
    }
    let (lvl_lo, lvl_hi) = opts.freq_limits.resolve_bass_level_band(band, sweep_band)?;
    // Group midrange levels by measurement point so repeat takes at one point do not outweigh
    // other points (matching how `area_bass` averages across points).
    let mut by_point: std::collections::BTreeMap<usize, Vec<f64>> = std::collections::BTreeMap::new();
    for t in takes {
        let p: f64 =
            mains.iter().filter_map(|ch| t.report.speaker(*ch)).map(|s| 10f64.powf(s.level_abs_db / 10.0)).sum();
        if p > 0.0 && p.is_finite() {
            by_point.entry(t.point).or_default().push(10.0 * p.log10());
        }
    }
    let point_mids: Vec<f64> = by_point.values().filter_map(|v| mean(v.iter().copied())).collect();
    let mid = mean(point_mids.iter().copied())?;
    let (mid_lo, mid_hi) = match sweep_band {
        Some((sw_lo, sw_hi)) => {
            let lo = 300.0_f64.max(sw_lo);
            let hi = 3_000.0_f64.min(sw_hi);
            if hi > lo * 1.05 {
                (lo, hi)
            } else {
                (sw_lo.max(20.0), sw_hi.max(sw_lo.max(20.0) * 1.1))
            }
        }
        None => (300.0, 3_000.0),
    };
    let mid_grid = log_grid(mid_lo, mid_hi, 24);
    let t_mid = mean(mid_grid.iter().map(|f| opts.target.db_at(*f)))?;
    let dev: Vec<f64> = bgrid
        .iter()
        .zip(area_bass)
        .filter(|(f, _)| **f >= lvl_lo && **f <= lvl_hi)
        .map(|(f, y)| y - opts.target.db_at(*f))
        .collect();
    (!dev.is_empty()).then(|| crate::sum::median(dev) - (mid - t_mid))
}

pub(super) fn system_view(
    takes: &[TakeInput],
    mains: &[usize],
    subs: &[usize],
    opts: &AssessOptions,
) -> Option<SystemView> {
    let members: Vec<usize> = mains.iter().chain(subs).copied().collect();
    let prepared: Vec<(usize, &TakeInput, Prepared)> = takes
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Prepared::new(t.measurement, &members).map(|p| (i, t, p)))
        .collect();
    if prepared.is_empty() {
        return None;
    }
    let sweep_band = takes_sweep_band(takes);
    let fc = opts.crossover_hz.filter(|_| !subs.is_empty());
    let ResolvedSystemCfg { alignment, base, cfg, has_manual_delta, active_subs } =
        resolve_system_cfg(&prepared, &members, mains, subs, fc, sweep_band, opts);

    let bgrid = bass_grid();
    let report_grid = &takes[0].report.grid;
    let dgrid: Vec<f64> = report_grid.iter().copied().filter(|f| *f <= 500.0).collect();

    struct PerTake {
        point: usize,
        bass: Vec<f64>,
        display: Vec<f64>,
        display_measured: Option<Vec<f64>>,
        power_sum: Vec<f64>,
        ringing: Vec<Ringing>,
    }
    let per: Vec<PerTake> = prepared
        .iter()
        .map(|(_, t, p)| {
            let df = p.df();
            let spec_of =
                |c: &[MemberCfg]| Spectrum::from_power(p.combine(c).iter().map(|v| v.norm_sqr()).collect(), df);
            let s = spec_of(&cfg);
            let display_measured = (alignment.is_some() || has_manual_delta)
                .then(|| spec_of(&base).smoothed_db(&dgrid, opts.display_smoothing, t.calibration));
            let mut inc = vec![0.0; p.bins()];
            for (k, c) in cfg.iter().enumerate() {
                let mut single = vec![MemberCfg { gain_db: -300.0, ..Default::default() }; cfg.len()];
                single[k] = *c;
                for (acc, v) in inc.iter_mut().zip(p.combine(&single)) {
                    *acc += v.norm_sqr();
                }
            }
            let inc = Spectrum::from_power(inc, df);
            let (ir, peak) = p.impulse_response(&cfg);
            PerTake {
                point: t.point,
                bass: s.smoothed_db(&bgrid, 6.0, t.calibration),
                display: s.smoothed_db(&dgrid, opts.display_smoothing, t.calibration),
                display_measured,
                power_sum: inc.smoothed_db(&dgrid, opts.display_smoothing, t.calibration),
                ringing: bass_ringing_decays(&ir, peak, p.fs),
            }
        })
        .collect();

    let power_avg = |curves: &[&Vec<f64>]| -> Vec<f64> {
        let n = curves.len().max(1) as f64;
        (0..curves[0].len())
            .map(|i| 10.0 * (curves.iter().map(|c| 10f64.powf(c[i] / 10.0)).sum::<f64>() / n).max(1e-30).log10())
            .collect()
    };
    let mut by_point: BTreeMap<usize, Vec<&PerTake>> = BTreeMap::new();
    for t in &per {
        by_point.entry(t.point).or_default().push(t);
    }
    let point_bass: Vec<Vec<f64>> =
        by_point.values().map(|v| power_avg(&v.iter().map(|t| &t.bass).collect::<Vec<_>>())).collect();
    let point_display: Vec<Vec<f64>> =
        by_point.values().map(|v| power_avg(&v.iter().map(|t| &t.display).collect::<Vec<_>>())).collect();
    let area_bass = power_avg(&point_bass.iter().collect::<Vec<_>>());
    let curve_db = power_avg(&point_display.iter().collect::<Vec<_>>());
    let point_measured: Option<Vec<Vec<f64>>> = by_point
        .values()
        .map(|v| {
            v.iter().map(|t| t.display_measured.as_ref()).collect::<Option<Vec<_>>>().map(|curves| power_avg(&curves))
        })
        .collect();
    let curve_as_measured_db = point_measured.as_ref().map(|pts| power_avg(&pts.iter().collect::<Vec<_>>()));
    let point_power_sum: Vec<Vec<f64>> =
        by_point.values().map(|v| power_avg(&v.iter().map(|t| &t.power_sum).collect::<Vec<_>>())).collect();
    let power_sum_db = power_avg(&point_power_sum.iter().collect::<Vec<_>>());
    let spread_db = (point_display.len() >= 2).then(|| {
        let lo = (0..dgrid.len()).map(|i| point_display.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min)).collect();
        let hi =
            (0..dgrid.len()).map(|i| point_display.iter().map(|c| c[i]).fold(f64::NEG_INFINITY, f64::max)).collect();
        (lo, hi)
    });

    let extension = if mains.is_empty() {
        extension_hz_from(&bgrid, &area_bass, 40.0, 100.0)
    } else {
        extension_hz(&bgrid, &area_bass)
    };
    let auto_lo = bass_low_edge_hz(extension);
    let band = opts.freq_limits.resolve_bass_band(auto_lo, BASS_TOP_HZ, sweep_band)?;
    let sel: Vec<usize> = (0..bgrid.len()).filter(|&i| bgrid[i] >= band.0 && bgrid[i] <= band.1).collect();
    if sel.len() < 3 {
        return None;
    }
    let g: Vec<f64> = sel.iter().map(|&i| bgrid[i]).collect();
    let y: Vec<f64> = sel.iter().map(|&i| area_bass[i]).collect();
    let roughness_db = bass_roughness(&g, &y, opts.eq_plan);
    let consistency_db = (point_bass.len() >= 2).then(|| {
        mean(sel.iter().map(|&i| {
            let vals: Vec<f64> = point_bass.iter().map(|c| c[i]).collect();
            let m = vals.iter().sum::<f64>() / vals.len() as f64;
            (vals.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (vals.len() - 1) as f64).sqrt()
        }))
        .unwrap_or(0.0)
    });

    let level_vs_target_db = compute_level_vs_target(takes, mains, &bgrid, &area_bass, band, sweep_band, opts);

    let ring_band = opts.freq_limits.resolve_ringing_band(auto_lo, crate::score::RINGING_TOP_HZ, sweep_band);
    let ringing = ring_band.and_then(|(r_lo, r_hi)| {
        // Aggregate ringing per frequency bin (first within each point, then across points)
        // so repeat takes do not bias multi-point scores and `freq_hz` / `open` stay consistent
        // with the reported `decay_ms`.
        let first = per.first().map(|t| t.ringing.as_slice()).unwrap_or(&[]);
        let mut avg_ring = Vec::with_capacity(first.len());
        for (fi, r0) in first.iter().enumerate() {
            let freq_hz = r0.freq_hz;
            let mut pt_sum = 0.0;
            let mut pt_n = 0usize;
            let mut any_open = false;
            for pts in by_point.values() {
                let mut sum = 0.0;
                let mut cnt = 0usize;
                for t in pts {
                    if let Some(r) = t.ringing.get(fi) {
                        sum += r.decay_ms;
                        cnt += 1;
                        any_open |= r.open;
                    }
                }
                if cnt > 0 {
                    pt_sum += sum / cnt as f64;
                    pt_n += 1;
                }
            }
            if pt_n > 0 {
                avg_ring.push(Ringing { freq_hz, decay_ms: pt_sum / pt_n as f64, open: any_open });
            }
        }
        crate::groupdelay::worst_perceptual_ringing_in_band(&avg_ring, r_lo, r_hi)
    });

    let notes = build_system_notes(
        takes,
        &members,
        mains,
        subs,
        &dgrid,
        &curve_db,
        &power_sum_db,
        band,
        roughness_db,
        alignment.as_ref(),
        opts,
    );

    let mut label = members
        .iter()
        .map(|ch| takes[0].report.speaker(*ch).map_or_else(|| format!("Ch {}", ch + 1), |s| s.role.name().to_string()))
        .collect::<Vec<_>>()
        .join(" + ");
    if opts.shared_sub && subs.is_empty() && !mains.is_empty() {
        label.push_str(" + Subwoofer (shared)");
    }
    Some(SystemView {
        label,
        channels: members,
        grid: dgrid,
        curve_db,
        curve_as_measured_db,
        spread_db,
        power_sum_db,
        effective_crossover_hz: fc,
        active_subs,
        alignment,
        band,
        extension_hz: extension,
        roughness_db,
        consistency_db,
        level_vs_target_db,
        ringing,
        notes,
    })
}

/// Re-smooth only the display curves of an existing [`SystemView`] (`curve_db`,
/// `curve_as_measured_db`, `power_sum_db`, `spread_db`) at `display_smoothing` (1/N octave),
/// skipping subwoofer alignment optimization, ringing analysis, and scoring.
pub fn resmooth_system_view(
    takes: &[TakeInput],
    sv: &SystemView,
    crossover_mode: CrossoverFilterMode,
    display_smoothing: f64,
) -> SystemView {
    let prepared: Vec<(&TakeInput, Prepared)> =
        takes.iter().filter_map(|t| Prepared::new(t.measurement, &sv.channels).map(|p| (t, p))).collect();
    if prepared.is_empty() || sv.grid.is_empty() {
        return sv.clone();
    }

    let fc = sv.effective_crossover_hz.filter(|_| !sv.active_subs.is_empty());
    let mut base = Vec::with_capacity(sv.channels.len());
    let mut cfg = Vec::with_capacity(sv.channels.len());
    for &ch in &sv.channels {
        let sub = sv.active_subs.iter().find(|s| s.channel == ch);
        let xover = match (fc, sub.is_some(), crossover_mode) {
            (Some(f), true, _) => Xover::LowPass(f),
            (Some(f), false, CrossoverFilterMode::Lr24Both) => Xover::HighPass(f),
            (Some(_), false, CrossoverFilterMode::MainsFullRange) | (None, _, _) => Xover::None,
        };
        let b = MemberCfg { xover, ..Default::default() };
        let c = match sub {
            Some(s) => {
                MemberCfg { xover, delay_ms: s.delay_ms, invert: s.invert, phase_deg: s.phase_deg, gain_db: s.gain_db }
            }
            None => b,
        };
        base.push(b);
        cfg.push(c);
    }

    let want_measured = sv.curve_as_measured_db.is_some();
    let dgrid = &sv.grid;
    struct Curves {
        point: usize,
        display: Vec<f64>,
        measured: Option<Vec<f64>>,
        power_sum: Vec<f64>,
    }
    let per: Vec<Curves> = prepared
        .iter()
        .map(|(t, p)| {
            let df = p.df();
            let spec_of =
                |c: &[MemberCfg]| Spectrum::from_power(p.combine(c).iter().map(|v| v.norm_sqr()).collect(), df);
            let display = spec_of(&cfg).smoothed_db(dgrid, display_smoothing, t.calibration);
            let measured = want_measured.then(|| spec_of(&base).smoothed_db(dgrid, display_smoothing, t.calibration));
            let mut inc = vec![0.0; p.bins()];
            for (k, c) in cfg.iter().enumerate() {
                let mut single = vec![MemberCfg { gain_db: -300.0, ..Default::default() }; cfg.len()];
                single[k] = *c;
                for (acc, v) in inc.iter_mut().zip(p.combine(&single)) {
                    *acc += v.norm_sqr();
                }
            }
            let power_sum = Spectrum::from_power(inc, df).smoothed_db(dgrid, display_smoothing, t.calibration);
            Curves { point: t.point, display, measured, power_sum }
        })
        .collect();

    let power_avg = |curves: &[&Vec<f64>]| -> Vec<f64> {
        let n = curves.len().max(1) as f64;
        (0..curves[0].len())
            .map(|i| 10.0 * (curves.iter().map(|c| 10f64.powf(c[i] / 10.0)).sum::<f64>() / n).max(1e-30).log10())
            .collect()
    };
    let mut by_point: BTreeMap<usize, Vec<&Curves>> = BTreeMap::new();
    for t in &per {
        by_point.entry(t.point).or_default().push(t);
    }
    let point_display: Vec<Vec<f64>> =
        by_point.values().map(|v| power_avg(&v.iter().map(|t| &t.display).collect::<Vec<_>>())).collect();
    let curve_db = power_avg(&point_display.iter().collect::<Vec<_>>());
    let point_measured: Option<Vec<Vec<f64>>> = by_point
        .values()
        .map(|v| v.iter().map(|t| t.measured.as_ref()).collect::<Option<Vec<_>>>().map(|c| power_avg(&c)))
        .collect();
    let curve_as_measured_db = point_measured.as_ref().map(|pts| power_avg(&pts.iter().collect::<Vec<_>>()));
    let point_power_sum: Vec<Vec<f64>> =
        by_point.values().map(|v| power_avg(&v.iter().map(|t| &t.power_sum).collect::<Vec<_>>())).collect();
    let power_sum_db = power_avg(&point_power_sum.iter().collect::<Vec<_>>());
    let spread_db = (point_display.len() >= 2).then(|| {
        let lo = (0..dgrid.len()).map(|i| point_display.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min)).collect();
        let hi =
            (0..dgrid.len()).map(|i| point_display.iter().map(|c| c[i]).fold(f64::NEG_INFINITY, f64::max)).collect();
        (lo, hi)
    });

    let mut out = sv.clone();
    out.curve_db = curve_db;
    out.curve_as_measured_db = curve_as_measured_db;
    out.power_sum_db = power_sum_db;
    out.spread_db = spread_db;
    out
}
