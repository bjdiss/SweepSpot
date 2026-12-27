//! Per-measurement report: every speaker's own response, metrics and plain-language hints,
//! mirror-pair symmetry, channel settings for an AV receiver, and signal-chain checks.
//!
//! Everything here describes **one run at one mic position**. Combining speakers (coherent
//! sums), several runs and mic positions into the score that decides the best placement is
//! [`crate::assess`]'s job.
//!
//! Hints are heuristic and deliberately conservative: they point at likely causes (boundary
//! interference, room modes, early reflections, left/right asymmetry) so a user knows *which
//! way* to move a speaker, then re-measures to confirm.

#[path = "insights_speaker.rs"]
mod speaker;

use crate::analysis::Measurement;
use crate::calibration::Calibration;
use crate::channels::{default_role, Role};
use crate::freq_limits::{format_freq_hz, RatingFreqLimits};
use crate::groupdelay::Ringing;
use crate::preference::{PreferenceScore, TargetCurve};
use crate::response::{band_mean_db, log_grid, Spectrum};
use crate::score::{symmetry_quality, EarlyReflections, EqPlan, SpeakerScore, TonalFit};
use crate::stereo_sub::{detect_shared_sub, SharedSubDetection, StereoSubKind};
use crate::SPEED_OF_SOUND;
#[cfg(test)]
use speaker::tonal_fit;
pub use speaker::{capture_bass_db, early_reflections, TONAL_TOP_HZ};
use speaker::{log_trend, speaker_report};

/// Grid of the stored bass curves (1/6-octave smoothed), Hz.
pub fn bass_grid() -> Vec<f64> {
    log_grid(20.0, 320.0, 96)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReportOptions {
    /// Display smoothing as an octave fraction N (1/N octave). 0 = none.
    pub smoothing: f64,
    pub grid_points: usize,
    pub f_min: f64,
    pub f_max: f64,
    /// Absolute distance from the mic to the reference speaker in this run, if known.
    pub ref_distance_m: Option<f64>,
    pub speed_of_sound: f64,
    /// Total channels of the output device (for channel labels).
    pub channel_count: usize,
    /// Role per output channel (index = channel). Missing entries use the default layout.
    pub roles: Vec<Role>,
    /// Preferred in-room response used for the target comparison.
    pub target: TargetCurve,
    pub eq_plan: EqPlan,
    /// Stereo 2.1 handling when a subwoofer is fed automatically from L/R.
    pub stereo_sub: StereoSubKind,
    /// Optional frequency limits applied to ratings, bass/tonal metrics, and hints.
    pub freq_limits: RatingFreqLimits,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            smoothing: 12.0,
            grid_points: 400,
            f_min: 20.0,
            f_max: 20_000.0,
            ref_distance_m: None,
            speed_of_sound: SPEED_OF_SOUND,
            channel_count: 2,
            roles: Vec::new(),
            target: TargetCurve::default(),
            eq_plan: EqPlan::None,
            stereo_sub: StereoSubKind::None,
            freq_limits: RatingFreqLimits::default(),
        }
    }
}

impl ReportOptions {
    pub fn role(&self, channel: usize) -> Role {
        self.roles.get(channel).copied().unwrap_or_else(|| default_role(channel, self.channel_count.max(channel + 1)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feature {
    pub freq_hz: f64,
    /// Deviation from the local trend, dB (negative for dips).
    pub level_db: f64,
}

/// What a placement hint is about (lets the UI show an icon / colour per kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    Dip,
    Peak,
    Reflection,
    BassLevel,
    Noise,
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub kind: HintKind,
    pub text: String,
}

impl Hint {
    fn new(kind: HintKind, text: String) -> Self {
        Self { kind, text }
    }
}

#[derive(Clone, Debug)]
pub struct SpeakerReport {
    pub channel: usize,
    pub label: String,
    pub role: Role,
    pub is_sub: bool,
    pub is_reference: bool,
    /// Response on the report grid with display smoothing, dB.
    pub curve_db: Vec<f64>,
    /// 1/6-octave response on [`bass_grid`], dB (calibrated).
    pub bass_db: Vec<f64>,
    /// 1/3-octave level 300 Hz–3 kHz (subs: 40–100 Hz), dB (calibrated when a mic calibration is supplied).
    pub level_abs_db: f64,
    /// Arrival relative to the reference speaker, ms.
    pub delay_ms: f64,
    /// Absolute distance if the reference distance is known.
    pub distance_m: Option<f64>,
    /// Level relative to the reference speaker (300 Hz–3 kHz; subs 40–100 Hz), dB.
    pub level_db: f64,
    /// This speaker's own bass roughness (alone, after the planned EQ), dB.
    pub bass_rough_db: f64,
    /// Bass frequency band (Hz) used for `bass_rough_db` (`None` if outside rating limits).
    pub bass_band: Option<(f64, f64)>,
    pub dip: Option<Feature>,
    pub peak: Option<Feature>,
    pub snr_db: f64,
    /// Olive/Harman preference estimate (main speakers; information only, not scored).
    pub preference: Option<PreferenceScore>,
    /// Tonal balance above the bass (main speakers).
    pub tonal: Option<TonalFit>,
    /// Tonal-balance frequency band (Hz) used for `tonal` (`None` if not rated).
    pub tonal_band: Option<(f64, f64)>,
    /// Early-reflection metrics (main speakers only).
    pub early: Option<EarlyReflections>,
    /// Longest ringing below 300 Hz, above the speaker's own low edge
    /// ([`crate::score::bass_low_edge_hz`]; see [`crate::groupdelay::bass_ringing`]).
    pub ringing: Option<Ringing>,
    /// Diagnostic score of this speaker alone (see [`crate::score`]).
    pub score: SpeakerScore,
    pub notes: Vec<Hint>,
}

#[derive(Clone, Debug)]
pub struct PairReport {
    /// Indices into `MeasurementReport::speakers` (left member first).
    pub left: usize,
    pub right: usize,
    pub name: String,
    /// Right minus left distance, cm.
    pub distance_diff_cm: f64,
    /// Right minus left level, dB.
    pub level_diff_db: f64,
    /// RMS difference of the (level-matched) 1/6-octave responses 200 Hz–5 kHz, dB.
    pub response_diff_db: f64,
    /// Symmetry quality 0..1 (see [`crate::score::symmetry_quality`]).
    pub symmetry: f64,
    pub notes: Vec<String>,
}

/// What to dial into an AV receiver / DSP so every channel arrives together and equally loud.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelSetting {
    pub channel: usize,
    pub label: String,
    /// Absolute distance (needs the reference distance).
    pub distance_m: Option<f64>,
    /// Delay to add so this channel arrives with the farthest one, ms.
    pub delay_ms: f64,
    /// Level change so this channel matches the reference, dB.
    pub trim_db: f64,
}

#[derive(Clone, Debug)]
pub struct MeasurementReport {
    pub grid: Vec<f64>,
    pub speakers: Vec<SpeakerReport>,
    pub pairs: Vec<PairReport>,
    pub channel_settings: Vec<ChannelSetting>,
    /// Signal-chain observations (bass management, distortion, …).
    pub chain_notes: Vec<String>,
    /// Shared stereo-fed subwoofer detection (when measuring stereo L/R without a discrete sub).
    pub shared_sub: Option<SharedSubDetection>,
    pub clock_drift_ppm: f64,
    pub latency_ms: f64,
    pub repeatability_db: Option<f64>,
    pub min_snr_db: f64,
    pub input_peak_dbfs: f64,
    pub warnings: Vec<String>,
}

impl MeasurementReport {
    pub fn speaker(&self, channel: usize) -> Option<&SpeakerReport> {
        self.speakers.iter().find(|s| s.channel == channel)
    }

    /// The (first) front pair, if both were measured.
    pub fn front_pair(&self) -> Option<&PairReport> {
        self.pairs.iter().find(|p| self.speakers[p.left].role == Role::Left)
    }
}

fn detect_shared_sub_for_report(m: &Measurement, opts: &ReportOptions) -> Option<SharedSubDetection> {
    let has_sub = m.speakers.iter().any(|c| opts.role(c.channel).is_sub());
    if has_sub {
        return None;
    }
    let l = m.speakers.iter().find(|c| opts.role(c.channel) == Role::Left)?.channel;
    let r = m.speakers.iter().find(|c| opts.role(c.channel) == Role::Right)?.channel;
    detect_shared_sub(m, l, r)
}

/// Build the report for one measurement.
pub fn build_report(m: &Measurement, cal: Option<&Calibration>, opts: &ReportOptions) -> MeasurementReport {
    let grid = log_grid(opts.f_min, opts.f_max, opts.grid_points);
    let shared_sub = detect_shared_sub_for_report(m, opts);
    let shared_sub_fc = (opts.stereo_sub == StereoSubKind::Combined)
        .then(|| shared_sub.and_then(|d| d.estimated_crossover_hz).unwrap_or(90.0));
    let mut speakers: Vec<SpeakerReport> =
        m.speakers.iter().map(|cap| speaker_report(m, cap, cal, opts, &grid, shared_sub_fc)).collect();
    let ref_level = speakers.iter().find(|s| s.is_reference).map_or(0.0, |s| s.level_abs_db);
    for s in &mut speakers {
        s.level_db = s.level_abs_db - ref_level;
    }
    finish_report(m, cal, opts, grid, speakers, shared_sub)
}

/// The same report with the reference speaker taken from the run's *last* sweep: used to see
/// how much the result moves from measurement noise alone. Reuses `base` for every other speaker.
pub fn build_report_reference_last(
    m: &Measurement,
    base: &MeasurementReport,
    cal: Option<&Calibration>,
    opts: &ReportOptions,
) -> Option<(Measurement, MeasurementReport)> {
    let alt = m.with_reference_last()?;
    let cap = alt.capture(alt.reference_channel)?;
    let shared_sub_fc = (opts.stereo_sub == StereoSubKind::Combined)
        .then(|| base.shared_sub.and_then(|d| d.estimated_crossover_hz).unwrap_or(90.0));
    let mut sr = speaker_report(&alt, cap, cal, opts, &base.grid, shared_sub_fc);
    let ref_level = sr.level_abs_db;
    sr.level_db = 0.0;
    let mut speakers = base.speakers.clone();
    if let Some(s) = speakers.iter_mut().find(|s| s.channel == alt.reference_channel) {
        *s = sr;
    }
    for s in &mut speakers {
        s.level_db = s.level_abs_db - ref_level;
    }
    let report = finish_report(&alt, cal, opts, base.grid.clone(), speakers, base.shared_sub);
    Some((alt, report))
}

/// Re-smooth only the display `curve_db` of every speaker in `report` at `smoothing` (1/N octave),
/// preserving all scores, reflections, ringing, delays, levels, and hints unchanged.
pub fn resmooth_report(
    m: &Measurement,
    report: &MeasurementReport,
    cal: Option<&Calibration>,
    smoothing: f64,
) -> MeasurementReport {
    let mut out = report.clone();
    for sp in &mut out.speakers {
        if let Some(cap) = m.capture(sp.channel) {
            let spec = Spectrum::from_ir(&cap.ir, m.fs, 32_768);
            sp.curve_db = spec.smoothed_db(&out.grid, smoothing, cal);
        }
    }
    out
}

fn finish_report(
    m: &Measurement,
    cal: Option<&Calibration>,
    opts: &ReportOptions,
    grid: Vec<f64>,
    speakers: Vec<SpeakerReport>,
    shared_sub: Option<SharedSubDetection>,
) -> MeasurementReport {
    let c = opts.speed_of_sound;
    // Mirror pairs.
    let mut pairs = Vec::new();
    for (li, l) in speakers.iter().enumerate() {
        if !l.role.is_left_side() {
            continue;
        }
        let Some(partner) = l.role.mirror() else { continue };
        if let Some(ri) = speakers.iter().position(|s| s.role == partner) {
            if let (Some(cl), Some(cr)) = (m.capture(l.channel), m.capture(speakers[ri].channel)) {
                let sixth_l = Spectrum::from_ir(&cl.ir, m.fs, 32_768).smoothed_db(&grid, 6.0, cal);
                let sixth_r = Spectrum::from_ir(&cr.ir, m.fs, 32_768).smoothed_db(&grid, 6.0, cal);
                let pair_band = opts.freq_limits.resolve_pair_band(m.sweep_band_hz);
                pairs.push(pair_report(&speakers, &sixth_l, &sixth_r, &grid, li, ri, c, pair_band));
            }
        }
    }

    // Channel settings: align every arrival to the farthest main speaker (or farthest sub in a
    // subs-only run), and trims to the reference.
    let max_main_delay = speakers.iter().filter(|s| !s.is_sub).map(|s| s.delay_ms).fold(f64::NEG_INFINITY, f64::max);
    let max_delay = if max_main_delay.is_finite() {
        max_main_delay
    } else {
        speakers.iter().map(|s| s.delay_ms).fold(f64::NEG_INFINITY, f64::max)
    };
    let channel_settings = speakers
        .iter()
        .map(|s| ChannelSetting {
            channel: s.channel,
            label: s.label.clone(),
            distance_m: s.distance_m,
            delay_ms: if max_delay.is_finite() { (max_delay - s.delay_ms).max(0.0) } else { 0.0 },
            trim_db: -s.level_db,
        })
        .collect();

    let mut chain_notes = Vec::new();
    // Bass management: a main speaker whose deep bass has the *same* modal fingerprint as a
    // subwoofer's is being played by that subwoofer (an AV receiver redirecting the bass of
    // speakers set to "small"). Two different sources at different places never match closely.
    let deep = |s: &SpeakerReport| -> Vec<f64> {
        let g = bass_grid();
        let pts: Vec<(f64, f64)> =
            g.iter().copied().zip(s.bass_db.iter().copied()).filter(|(f, _)| (25.0..=70.0).contains(f)).collect();
        let (fs, ys): (Vec<f64>, Vec<f64>) = pts.into_iter().unzip();
        let (a, b) = log_trend(&fs, &ys);
        fs.iter().zip(&ys).map(|(f, y)| y - (a + b * f.log2())).collect()
    };
    for sub in speakers.iter().filter(|s| s.is_sub) {
        let ds = deep(sub);
        for main in speakers.iter().filter(|s| !s.is_sub) {
            let dm = deep(main);
            let corr = correlation(&ds, &dm);
            let main_deep = band_mean_db(&bass_grid(), &main.bass_db, 28.0, 45.0).unwrap_or(-200.0);
            let rel = main_deep - main.level_abs_db;
            if corr > 0.93 && rel > -8.0 {
                chain_notes.push(format!(
                    "{}'s deep bass looks exactly like {}'s (same room-mode pattern, r = {:.2}): an AV \
                     receiver or DSP is probably sending {}'s bass to the subwoofer (speakers set to \
                     \u{201c}small\u{201d}). That is fine for listening, but to judge {}'s own placement set it \
                     to \u{201c}large\u{201d} while measuring, or measure through an output without bass management.",
                    main.label, sub.label, corr, main.label, main.label
                ));
            }
        }
    }
    if opts.stereo_sub == StereoSubKind::None {
        if let Some(det) = shared_sub.filter(|d| d.detected) {
            let fc = det.estimated_crossover_hz.unwrap_or(80.0);
            chain_notes.push(format!(
                "Left and Right have nearly identical deep bass below ~{fc:.0} Hz (common-mode match, \
                 r = {:.2}): a subwoofer is likely being fed automatically from your stereo output. \
                 Choose \u{201c}Shared sub (2.1)\u{201d} under Setup → Speakers so SweepSpot accounts for it \
                 (or use \u{201c}Separate (2 passes)\u{201d} to isolate and align the subwoofer).",
                det.deep_corr
            ));
        }
    }
    // Distortion at the measurement level.
    let bass_thd =
        m.thd.iter().filter(|p| p.freq_hz <= 100.0 && !p.noise_limited).fold(None::<(f64, f64)>, |acc, p| {
            if acc.is_none_or(|(_, v)| p.percent > v) {
                Some((p.freq_hz, p.percent))
            } else {
                acc
            }
        });
    if let Some((f, pct)) = bass_thd {
        if pct >= 10.0 {
            chain_notes.push(format!(
                "High distortion: {pct:.0} % at {f:.0} Hz on the reference speaker. The speaker is near its \
                 limits; lower the volume a little so bass measurements stay clean."
            ));
        }
    }

    let min_snr_db = if speakers.is_empty() {
        0.0
    } else {
        speakers.iter().map(|s| s.snr_db).fold(f64::INFINITY, f64::min)
    };
    let mut warnings = Vec::new();
    if m.input_peak_dbfs > -1.0 {
        warnings.push("The microphone signal clipped. Lower the volume and measure again.".to_string());
    }
    if let Some(r) = m.repeatability_db {
        if r > 1.0 {
            warnings.push(format!(
                "The two reference sweeps differ by {r:.1} dB: noise or movement during the run. \
                 Consider measuring again."
            ));
        }
    }
    if m.clock_drift_ppm.abs() > 300.0 {
        warnings
            .push(format!("Unusually large clock difference between mic and playback ({:.0} ppm).", m.clock_drift_ppm));
    }

    MeasurementReport {
        grid,
        speakers,
        pairs,
        channel_settings,
        chain_notes,
        shared_sub,
        clock_drift_ppm: m.clock_drift_ppm,
        latency_ms: m.latency_s * 1000.0,
        repeatability_db: m.repeatability_db,
        min_snr_db,
        input_peak_dbfs: m.input_peak_dbfs,
        warnings,
    }
}

/// Pearson correlation of two equally long series (0 if degenerate).
pub fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 3 {
        return 0.0;
    }
    let ma = a[..n].iter().sum::<f64>() / n as f64;
    let mb = b[..n].iter().sum::<f64>() / n as f64;
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (x, y) = (a[i] - ma, b[i] - mb);
        sab += x * y;
        saa += x * x;
        sbb += y * y;
    }
    if saa <= 0.0 || sbb <= 0.0 {
        0.0
    } else {
        sab / (saa * sbb).sqrt()
    }
}

#[allow(clippy::too_many_arguments)]
fn pair_report(
    speakers: &[SpeakerReport],
    sixth_l: &[f64],
    sixth_r: &[f64],
    grid: &[f64],
    l: usize,
    r: usize,
    c: f64,
    band: (f64, f64),
) -> PairReport {
    let (ls, rs) = (&speakers[l], &speakers[r]);
    let distance_diff_cm = (rs.delay_ms - ls.delay_ms) / 1000.0 * c * 100.0;
    let level_diff_db = rs.level_db - ls.level_db;
    let diffs: Vec<f64> = grid
        .iter()
        .zip(sixth_r.iter().zip(sixth_l))
        .filter(|(f, _)| **f >= band.0 && **f <= band.1)
        .map(|(_, (a, b))| a - b)
        .collect();
    let (response_diff_db, has_response_diff) = if diffs.is_empty() {
        (0.0, false)
    } else {
        let mean = diffs.iter().sum::<f64>() / diffs.len() as f64;
        ((diffs.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / diffs.len() as f64).sqrt(), true)
    };

    let mut notes = Vec::new();
    if distance_diff_cm.abs() >= 2.0 {
        let (far, near) = if distance_diff_cm > 0.0 { (&rs.label, &ls.label) } else { (&ls.label, &rs.label) };
        notes.push(format!(
            "{far} is {:.1} cm farther from the mic than {near}. Move it about that much closer \
             for a centred image.",
            distance_diff_cm.abs()
        ));
    } else {
        notes.push(format!(
            "{} and {} are equidistant (within {:.1} cm).",
            ls.label,
            rs.label,
            distance_diff_cm.abs().max(0.1)
        ));
    }
    if level_diff_db.abs() >= 1.0 {
        let louder = if level_diff_db > 0.0 { &rs.label } else { &ls.label };
        notes.push(format!(
            "{louder} is {:.1} dB louder (300 Hz–3 kHz). Check toe-in and placement symmetry, \
             or balance the levels.",
            level_diff_db.abs()
        ));
    }
    if has_response_diff && response_diff_db >= 2.0 {
        notes.push(format!(
            "{} and {} differ by {response_diff_db:.1} dB RMS ({}–{}): the surroundings of the \
             two speakers are not symmetric.",
            ls.label,
            rs.label,
            format_freq_hz(band.0),
            format_freq_hz(band.1),
        ));
    }
    let symmetry = if has_response_diff {
        symmetry_quality(distance_diff_cm, level_diff_db, response_diff_db)
    } else {
        0.5 * (crate::score::ramp(distance_diff_cm.abs(), 1.0, 15.0)
            + crate::score::ramp(level_diff_db.abs(), 0.3, 3.0))
    };
    let name = ls.role.pair_name().unwrap_or("Pair").to_string();
    PairReport { left: l, right: r, name, distance_diff_cm, level_diff_db, response_diff_db, symmetry, notes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tonal_balance_ignores_the_top_octave() {
        let target = TargetCurve::default();
        let grid = log_grid(20.0, 20_000.0, 480);
        let on_target: Vec<f64> = grid.iter().map(|&f| target.db_at(f)).collect();
        // Treble 10 dB off above 13 kHz (mic roll-off, aim) must not change the score.
        let top_off: Vec<f64> =
            grid.iter().zip(&on_target).map(|(&f, &y)| if f > 13_000.0 { y - 10.0 } else { y }).collect();
        let a = tonal_fit(&grid, &on_target, &on_target, &target);
        let b = tonal_fit(&grid, &top_off, &top_off, &target);
        assert!(b.target_rms_db < 0.05, "{b:?}");
        assert!((a.quality() - b.quality()).abs() < 1e-9);
    }

    #[test]
    fn build_report_reference_last_recomputes_relative_levels() {
        use crate::analysis::{Measurement, SpeakerCapture};
        let fs = 48_000.0;
        let cap = |ch: usize, amp: f64| {
            let mut ir = vec![0.0; 4096];
            ir[512] = amp;
            SpeakerCapture {
                channel: ch,
                ir,
                peak_in_ir: 512.0,
                delay_s: 0.0,
                start_s: 0.0,
                peak_amplitude: amp,
                snr_db: 70.0,
            }
        };
        let m = Measurement {
            fs,
            input_rate: fs,
            reference_channel: 0,
            speakers: vec![cap(0, 1.0), cap(1, 1.0)],
            reference_last: Some(cap(0, crate::db_to_lin(3.0))),
            probes: Vec::new(),
            thd: Vec::new(),
            clock_drift_ppm: 0.0,
            latency_s: 0.0,
            repeatability_db: Some(0.1),
            input_peak_dbfs: -15.0,
            sweep_band_hz: None,
        };
        let opts = ReportOptions::default();
        let base = build_report(&m, None, &opts);
        let (_, alt) = build_report_reference_last(&m, &base, None, &opts).unwrap();
        let s0 = alt.speaker(0).unwrap();
        let s1 = alt.speaker(1).unwrap();
        assert!(s0.level_db.abs() < 1e-9);
        assert!((s1.level_db - (s1.level_abs_db - s0.level_abs_db)).abs() < 1e-9);
        assert!((s1.level_db + 3.0).abs() < 0.1, "expected -3 dB relative to louder ref_last, got {}", s1.level_db);
    }

    #[test]
    fn resmooth_report_matches_full_build_report() {
        use crate::analysis::{Measurement, SpeakerCapture};
        let fs = 48_000.0;
        let mut ir0 = vec![0.0; 4096];
        ir0[512] = 1.0;
        ir0[640] = -0.35;
        let mut ir1 = vec![0.0; 4096];
        ir1[520] = 0.9;
        ir1[700] = 0.25;
        let m = Measurement {
            fs,
            input_rate: fs,
            reference_channel: 0,
            speakers: vec![
                SpeakerCapture {
                    channel: 0,
                    ir: ir0,
                    peak_in_ir: 512.0,
                    delay_s: 0.0,
                    start_s: 0.0,
                    peak_amplitude: 1.0,
                    snr_db: 70.0,
                },
                SpeakerCapture {
                    channel: 1,
                    ir: ir1,
                    peak_in_ir: 520.0,
                    delay_s: 0.0,
                    start_s: 0.0,
                    peak_amplitude: 0.9,
                    snr_db: 70.0,
                },
            ],
            reference_last: None,
            probes: Vec::new(),
            thd: Vec::new(),
            clock_drift_ppm: 0.0,
            latency_s: 0.0,
            repeatability_db: None,
            input_peak_dbfs: -15.0,
            sweep_band_hz: None,
        };
        let opts12 = ReportOptions { smoothing: 12.0, ..Default::default() };
        let opts3 = ReportOptions { smoothing: 3.0, ..Default::default() };
        let r12 = build_report(&m, None, &opts12);
        let r3_full = build_report(&m, None, &opts3);
        let r3_fast = resmooth_report(&m, &r12, None, 3.0);
        for (a, b) in r3_full.speakers.iter().zip(&r3_fast.speakers) {
            assert_eq!(a.curve_db.len(), b.curve_db.len());
            for (x, y) in a.curve_db.iter().zip(&b.curve_db) {
                assert!((x - y).abs() < 1e-12, "curve mismatch: {x} vs {y}");
            }
            assert!((a.score.total - b.score.total).abs() < 1e-12);
        }
    }
}
