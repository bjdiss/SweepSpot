//! Per-speaker frequency response, early-reflection, tonal-balance, and hint analysis.

use super::{bass_grid, Feature, Hint, HintKind, ReportOptions, SpeakerReport};
use crate::analysis::{Measurement, SpeakerCapture};
use crate::calibration::Calibration;
use crate::channels::{role_label, Role};
use crate::freq_limits::{format_freq_hz, sanitize_sweep_band};
use crate::groupdelay::bass_perceptual_ringing_in_band;
use crate::lin_to_db;
use crate::preference::{narrow_band_deviation, score_speaker, TargetCurve};
use crate::response::{band_mean_db, log_grid, Spectrum};
use crate::score::{bass_low_edge_hz, bass_roughness, EarlyReflections, SpeakerScore, TonalFit};
use crate::stereo_sub::StereoSubKind;
use crate::timing::analytic_envelope;

/// Linear fit y = a + b·log2(f); returns (a, b).
pub(super) fn log_trend(freqs: &[f64], y: &[f64]) -> (f64, f64) {
    let n = freqs.len() as f64;
    let xs: Vec<f64> = freqs.iter().map(|f| f.log2()).collect();
    let mx = xs.iter().sum::<f64>() / n;
    let my = y.iter().sum::<f64>() / n;
    let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    let sxy: f64 = xs.iter().zip(y).map(|(x, y)| (x - mx) * (y - my)).sum();
    let b = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (my - b * mx, b)
}

/// Strongest reflection and early energy 1–15 ms after the direct sound.
///
/// Measured on the 700 Hz–5 kHz band of the IR: that is where comb filtering from early
/// reflections colours the sound and blurs the image most, and band-limiting puts the
/// (broadband) direct sound and the (duller) reflections on an equal footing.
pub fn early_reflections(ir: &[f64], peak: f64, fs: f64, c: f64) -> Option<EarlyReflections> {
    if !(fs.is_finite() && (1_000.0..=1_000_000.0).contains(&fs) && peak.is_finite() && c.is_finite() && c > 0.0) {
        return None;
    }
    let p = peak.round().max(0.0).min(ir.len() as f64) as usize;
    let start = p.saturating_sub((0.003 * fs) as usize);
    let end = p.saturating_add((0.018 * fs) as usize).min(ir.len());
    if end <= start + 32 {
        return None;
    }
    let mut seg = ir[start..end].to_vec();
    // Zero-phase forward-backward bandpass eliminates causal group-delay smear into 1–2 ms.
    crate::filters::Biquad::highpass(fs, 700.0, 0.707).process_zero_phase(&mut seg);
    crate::filters::Biquad::lowpass(fs, 5_000.0, 0.707).process_zero_phase(&mut seg);
    let env = analytic_envelope(&seg, 1);
    let ms = |t: f64| (t * 0.001 * fs) as usize;
    let guess = p - start;
    let lo = guess.saturating_sub(ms(0.5));
    let hi = (guess + ms(0.5)).min(env.len());
    let pk = (lo..hi).max_by(|&a, &b| env[a].total_cmp(&env[b]))?;
    let direct_lo = pk.saturating_sub(ms(0.5));
    let direct_hi = (pk + ms(1.0)).min(env.len());
    let direct_peak = env[pk];
    let direct_energy: f64 = env[direct_lo..direct_hi].iter().map(|v| v * v).sum();
    if direct_peak <= 0.0 || direct_energy <= 0.0 {
        return None;
    }
    let first = direct_hi;
    let split_5ms = (pk + ms(5.0)).min(env.len());
    let last = (pk + ms(15.0)).min(env.len());
    if last <= first + 2 {
        return None;
    }
    let early_energy: f64 = env[first..last].iter().map(|v| v * v).sum();
    let half = ms(0.25).max(1);
    let mut strongest: Option<(usize, f64)> = None;
    let mut ultra_peak = 0.0_f64;
    let mut lateral_peak = 0.0_f64;
    let mut maxima: Vec<(usize, f64)> = Vec::new();
    for i in first.max(half)..last.min(env.len().saturating_sub(half)) {
        let v = env[i];
        if env[i - half..=i + half].iter().all(|&w| w <= v) {
            if i < split_5ms {
                ultra_peak = ultra_peak.max(v);
            } else {
                lateral_peak = lateral_peak.max(v);
            }
            maxima.push((i, v));
            if strongest.is_none_or(|(_, b)| v > b) {
                strongest = Some((i, v));
            }
        }
    }
    let (si, sv) = strongest.unwrap_or((first, env[first]));
    let threshold = direct_peak * crate::db_to_lin(-10.0);
    let strong_count = maxima.iter().filter(|(_, v)| *v >= threshold).count();
    let delay_s = (si as f64 - pk as f64) / fs;
    Some(EarlyReflections {
        strongest_db: lin_to_db(sv / direct_peak),
        strongest_delay_ms: delay_s * 1000.0,
        strongest_extra_m: delay_s * c,
        energy_db: 10.0 * (early_energy / direct_energy).max(1e-12).log10(),
        strong_count,
        ultra_early_db: Some(lin_to_db((ultra_peak / direct_peak).max(1e-6))),
        lateral_window_db: Some(lin_to_db((lateral_peak / direct_peak).max(1e-6))),
    })
}

/// Upper edge of the tonal-balance score, Hz. Above ~12 kHz a measurement says more about the
/// microphone (calibration, aim) than about the placement, and placement barely changes it.
pub const TONAL_TOP_HZ: f64 = 12_000.0;

/// Tonal balance above the bass (default 300 Hz–12 kHz). `third` is the 1/3-octave and
/// `sixth` the 1/6-octave response on `grid`.
#[cfg(test)]
pub(super) fn tonal_fit(grid: &[f64], third: &[f64], sixth: &[f64], target: &TargetCurve) -> TonalFit {
    tonal_fit_in_band(grid, third, sixth, target, 300.0, TONAL_TOP_HZ).unwrap_or(TonalFit {
        target_rms_db: 0.0,
        nbd_db: 0.0,
        tilt_vs_target_db_oct: 0.0,
    })
}

/// Tonal balance over `[f_lo, f_hi]`, Hz. Returns `None` if fewer than 3 finite points lie in band.
pub(super) fn tonal_fit_in_band(
    grid: &[f64],
    third: &[f64],
    sixth: &[f64],
    target: &TargetCurve,
    f_lo: f64,
    f_hi: f64,
) -> Option<TonalFit> {
    let align_lo = f_lo.max(300.0);
    let align_hi = f_hi.min(3_000.0);
    let off = if align_hi >= align_lo * 1.15 {
        target.alignment_db_in(grid, third, align_lo, align_hi)
    } else {
        target.alignment_db_in(grid, third, f_lo, f_hi)
    };
    let mut dev = Vec::new();
    let mut pts = Vec::new();
    let tilt_hi = f_hi.min(10_000.0);
    for (&f, &y) in grid.iter().zip(third) {
        if (f_lo..=f_hi).contains(&f) && y.is_finite() {
            let d = y - (target.db_at(f) + off);
            dev.push(d);
            if f <= tilt_hi {
                pts.push((f, d));
            }
        }
    }
    if dev.len() < 3 {
        return None;
    }
    let target_rms_db = (dev.iter().map(|d| d * d).sum::<f64>() / dev.len() as f64).sqrt();
    let (fs, ds): (Vec<f64>, Vec<f64>) = pts.into_iter().unzip();
    let tilt = if fs.len() > 2 { log_trend(&fs, &ds).1 } else { 0.0 };
    let nbd_db = narrow_band_deviation(grid, sixth, f_lo, f_hi).unwrap_or(0.0);
    Some(TonalFit { target_rms_db, nbd_db, tilt_vs_target_db_oct: tilt })
}

/// 1/6-octave bass curve of a capture on [`bass_grid`].
pub fn capture_bass_db(cap: &SpeakerCapture, fs: f64, cal: Option<&Calibration>) -> Vec<f64> {
    Spectrum::from_ir(&cap.ir, fs, 32_768).smoothed_db(&bass_grid(), 6.0, cal)
}

struct SpeakerBassMetrics {
    band: Option<(f64, f64)>,
    rough_db: f64,
    scored_rough: Option<f64>,
    dip: Option<Feature>,
    peak: Option<Feature>,
}

fn analyze_speaker_bass(
    spec: &Spectrum,
    bgrid: &[f64],
    bass_db: &[f64],
    cal: Option<&Calibration>,
    opts: &ReportOptions,
    is_sub: bool,
    sweep_band: Option<(f64, f64)>,
) -> SpeakerBassMetrics {
    let (default_lo, default_hi) = if is_sub { (20.0, 150.0) } else { (35.0, 300.0) };
    let Some((lo, hi)) = opts.freq_limits.resolve_bass_band(default_lo, default_hi, sweep_band) else {
        return SpeakerBassMetrics { band: None, rough_db: 0.0, scored_rough: None, dip: None, peak: None };
    };
    let band: Vec<(f64, f64)> =
        bgrid.iter().copied().zip(bass_db.iter().copied()).filter(|(f, _)| *f >= lo && *f <= hi).collect();
    if band.len() < 3 {
        return SpeakerBassMetrics { band: None, rough_db: 0.0, scored_rough: None, dip: None, peak: None };
    }
    let (bg, bdb): (Vec<f64>, Vec<f64>) = band.into_iter().unzip();
    let rough_db = bass_roughness(&bg, &bdb, opts.eq_plan);
    let (a, b) = log_trend(&bg, &bdb);

    let detail_grid = log_grid(lo, hi, 160);
    let detail: Vec<f64> = spec
        .smoothed_db(&detail_grid, 12.0, cal)
        .iter()
        .zip(&detail_grid)
        .map(|(y, f)| y - (a + b * f.log2()))
        .collect();
    let dip_lo = if opts.freq_limits.min_hz.is_some() { lo } else { lo.max(40.0) };
    let dip = detail_grid
        .iter()
        .zip(&detail)
        .filter(|(f, _)| **f >= dip_lo)
        .min_by(|x, y| x.1.total_cmp(y.1))
        .filter(|(_, d)| **d <= -6.0)
        .map(|(f, d)| Feature { freq_hz: *f, level_db: *d });
    let peak = detail_grid
        .iter()
        .zip(&detail)
        .filter(|(f, _)| **f >= lo && **f <= hi.min(200.0))
        .max_by(|x, y| x.1.total_cmp(y.1))
        .filter(|(_, d)| **d >= 5.0)
        .map(|(f, d)| Feature { freq_hz: *f, level_db: *d });
    SpeakerBassMetrics { band: Some((lo, hi)), rough_db, scored_rough: Some(rough_db), dip, peak }
}

fn level_band_for_sweep(default: (f64, f64), sweep_band: Option<(f64, f64)>) -> (f64, f64) {
    let Some((s_lo, s_hi)) = sanitize_sweep_band(sweep_band) else {
        return default;
    };
    let lo = default.0.max(s_lo);
    let hi = default.1.min(s_hi);
    if hi >= lo * 1.15 {
        (lo, hi)
    } else {
        (s_lo, s_hi)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_speaker_notes(
    dip: Option<Feature>,
    peak: Option<Feature>,
    early: Option<EarlyReflections>,
    tonal: Option<TonalFit>,
    tonal_band: Option<(f64, f64)>,
    snr_db: f64,
    is_sub: bool,
    shared_sub_fc: Option<f64>,
    stereo_sub: StereoSubKind,
    c: f64,
) -> Vec<Hint> {
    let mut notes = Vec::new();
    if let Some(d) = dip {
        let from_shared_sub = !is_sub && shared_sub_fc.is_some_and(|fc| d.freq_hz <= fc * 1.25);
        notes.push(Hint::new(
            HintKind::Dip,
            if let Some(fc) = shared_sub_fc.filter(|_| from_shared_sub) {
                format!(
                    "Dip of {:.0} dB at {:.0} Hz (in the shared subwoofer's range, below ~{fc:.0} Hz). \
                     Moving the subwoofer or adjusting its phase — rather than moving this speaker — \
                     changes this dip; a room-mode null moves with the seat instead.",
                    d.level_db, d.freq_hz
                )
            } else {
                format!(
                    "Dip of {:.0} dB at {:.0} Hz. Typical of a boundary about {} from the speaker \
                     (wall behind or beside it, or the floor), or of a room-mode null at the seat. \
                     Moving the speaker 15–30 cm toward or away from that boundary moves a boundary dip; \
                     a mode null moves with the seat instead.",
                    d.level_db,
                    d.freq_hz,
                    crate::units::len(c / (4.0 * d.freq_hz))
                )
            },
        ));
    }
    if let Some(p) = peak {
        let from_shared_sub = !is_sub && shared_sub_fc.is_some_and(|fc| p.freq_hz <= fc * 1.25);
        notes.push(Hint::new(
            HintKind::Peak,
            if from_shared_sub {
                format!(
                    "Peak of +{:.0} dB at {:.0} Hz: a room mode driven mainly by the shared subwoofer. \
                     Moving the subwoofer or the seat changes how strongly it is excited.",
                    p.level_db, p.freq_hz
                )
            } else {
                format!(
                    "Peak of +{:.0} dB at {:.0} Hz: a room mode. Moving the speaker or the seat changes \
                     how strongly it is excited.",
                    p.level_db, p.freq_hz
                )
            },
        ));
    }
    if let Some(e) = early.filter(|e| e.strongest_db >= -10.0) {
        let msg = if e.strongest_delay_ms < 5.0 {
            format!(
                "Strong ultra-early comb-filtering reflection ({:.0} dB) at {:.1} ms ({} extra path — \
                 typically a desk, floor, or front wall). Moving the speaker forward of a desk edge, \
                 adding a rug, or adjusting height/toe-in reduces timbral coloration.",
                e.strongest_db,
                e.strongest_delay_ms,
                crate::units::len(e.strongest_extra_m)
            )
        } else {
            format!(
                "Strong early reflection ({:.0} dB) at {:.1} ms ({} extra path — likely a side wall \
                 or ceiling). Symmetric lateral reflections often add spaciousness in living rooms; \
                 treat at the mirror point if you prefer a tighter studio image.",
                e.strongest_db,
                e.strongest_delay_ms,
                crate::units::len(e.strongest_extra_m)
            )
        };
        notes.push(Hint::new(HintKind::Reflection, msg));
    }
    if let Some(t) = tonal {
        let above = tonal_band.map_or_else(|| "300 Hz".to_string(), |(lo, _)| format_freq_hz(lo));
        if t.tilt_vs_target_db_oct >= 0.6 {
            notes.push(Hint::new(
                HintKind::Info,
                format!(
                    "Brighter than your target ({:+.1} dB/octave above {above}). Less toe-in, or more \
                     distance to the seat, softens the treble.",
                    t.tilt_vs_target_db_oct
                ),
            ));
        } else if t.tilt_vs_target_db_oct <= -0.6 {
            notes.push(Hint::new(
                HintKind::Info,
                format!(
                    "Duller than your target ({:+.1} dB/octave above {above}). More toe-in (aim the \
                     tweeter closer to your ears) brings the treble up.",
                    t.tilt_vs_target_db_oct
                ),
            ));
        }
    }
    if snr_db < 35.0 {
        notes.push(Hint::new(
            HintKind::Noise,
            format!("Low signal-to-noise ratio ({:.0} dB). Raise the volume or reduce background noise.", snr_db),
        ));
    }
    if is_sub {
        notes.push(Hint::new(
            HintKind::Info,
            if stereo_sub == StereoSubKind::Separated {
                "Subwoofer (extracted from two-pass stereo 2.1): its phase, polarity and level are \
                 optimised against the mains in the System section."
                    .to_string()
            } else {
                "Subwoofer: its arrival time is approximate (low frequencies only); its delay is set from \
                 the summed response with the mains instead."
                    .to_string()
            },
        ));
    }
    notes
}

/// Report for one speaker. `ref_level` is the reference speaker's absolute level (None while
/// building the reference itself).
pub(super) fn speaker_report(
    m: &Measurement,
    cap: &SpeakerCapture,
    cal: Option<&Calibration>,
    opts: &ReportOptions,
    grid: &[f64],
    shared_sub_fc: Option<f64>,
) -> SpeakerReport {
    let c = opts.speed_of_sound;
    let role = opts.role(cap.channel);
    let label = if opts.stereo_sub == StereoSubKind::Separated {
        match role {
            Role::Left => "Left".to_string(),
            Role::Right => "Right".to_string(),
            Role::Sub => "Subwoofer (2.1)".to_string(),
            _ => role_label(cap.channel, opts.channel_count.max(cap.channel + 1), role),
        }
    } else {
        role_label(cap.channel, opts.channel_count.max(cap.channel + 1), role)
    };
    let is_sub = role.is_sub();
    let is_reference = cap.channel == m.reference_channel;
    let spec = Spectrum::from_ir(&cap.ir, m.fs, 32_768);
    let curve_db = spec.smoothed_db(grid, opts.smoothing, cal);
    let third = spec.smoothed_db(grid, 3.0, cal);
    let sixth = spec.smoothed_db(grid, 6.0, cal);
    let (lvl_lo, lvl_hi) = level_band_for_sweep(if is_sub { (40.0, 100.0) } else { (300.0, 3_000.0) }, m.sweep_band_hz);
    let level_abs_db = band_mean_db(grid, &third, lvl_lo, lvl_hi).unwrap_or(0.0);
    let bgrid = bass_grid();
    let bass_db = spec.smoothed_db(&bgrid, 6.0, cal);

    let bass = analyze_speaker_bass(&spec, &bgrid, &bass_db, cal, opts, is_sub, m.sweep_band_hz);
    let preference = (!is_sub).then(|| score_speaker(&cap.ir, cap.peak_in_ir, m.fs, &spec, cal, &opts.target));
    let tonal_band = (!is_sub)
        .then(|| opts.freq_limits.resolve_tonal_band(300.0, TONAL_TOP_HZ, opts.f_max, m.sweep_band_hz))
        .flatten();
    let tonal = tonal_band.and_then(|(lo, hi)| tonal_fit_in_band(grid, &third, &sixth, &opts.target, lo, hi));
    let tonal_band = tonal.map(|_| tonal_band.unwrap());
    let early = (!is_sub && opts.freq_limits.includes_reflections(m.sweep_band_hz))
        .then(|| early_reflections(&cap.ir, cap.peak_in_ir, m.fs, c))
        .flatten();

    // Ringing only where this speaker plays and within the configured rating/sweep limits.
    let extension = if is_sub {
        crate::assess::extension_hz_from(&bgrid, &bass_db, 40.0, 100.0)
    } else {
        crate::assess::extension_hz(&bgrid, &bass_db)
    };
    let ring_band = opts.freq_limits.resolve_ringing_band(
        bass_low_edge_hz(extension),
        crate::score::RINGING_TOP_HZ,
        m.sweep_band_hz,
    );
    let ringing =
        ring_band.and_then(|(r_lo, r_hi)| bass_perceptual_ringing_in_band(&cap.ir, cap.peak_in_ir, m.fs, r_lo, r_hi));
    let score = SpeakerScore::from_parts_at(
        is_sub,
        bass.scored_rough,
        ringing.map(|r| (r.freq_hz, r.decay_ms)),
        early.as_ref(),
        tonal.as_ref(),
    );
    let notes = build_speaker_notes(
        bass.dip,
        bass.peak,
        early,
        tonal,
        tonal_band,
        cap.snr_db,
        is_sub,
        shared_sub_fc,
        opts.stereo_sub,
        c,
    );

    SpeakerReport {
        channel: cap.channel,
        label,
        role,
        is_sub,
        is_reference,
        curve_db,
        bass_db,
        level_abs_db,
        delay_ms: cap.delay_s * 1000.0,
        distance_m: opts.ref_distance_m.map(|d| d + cap.delay_s * c),
        level_db: level_abs_db,
        bass_rough_db: bass.rough_db,
        bass_band: bass.band,
        dip: bass.dip,
        peak: bass.peak,
        snr_db: cap.snr_db,
        preference,
        tonal,
        tonal_band,
        early,
        ringing,
        score,
        notes,
    }
}
