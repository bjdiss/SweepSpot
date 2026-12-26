//! Linking takes: what changed between two runs, and where things are.
//!
//! Each run measures delays *relative to the reference speaker*. That is exact within a run,
//! but between runs it hides what moved: if the reference speaker itself moved 10 cm, every
//! other speaker appears to have moved 10 cm the other way. The fix is the surveyor's one —
//! **hold one, move one**: a speaker that did not move is a fixed point, and every other
//! speaker's radial displacement (change of distance to the mic) is measured against it.
//!
//! Whether a speaker really stayed put is checked, not assumed: its response at the mic must
//! match the previous run's within the measurement noise. If *every* speaker the user said was
//! untouched has changed, the mic (or the seat) probably moved, and comparing the two runs'
//! scores would be comparing two different seats.

use crate::analysis::Measurement;
use crate::calibration::Calibration;
use crate::response::{log_grid, Spectrum};
use std::collections::BTreeMap;

/// Responses that match within these limits count as "unchanged".
pub const SAME_RMS_DB: f64 = 0.75;
pub const SAME_LEVEL_DB: f64 = 0.5;

/// How one speaker's response at the mic changed between two runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeakerChange {
    pub channel: usize,
    /// RMS difference of the level-matched 1/6-octave responses, 100 Hz–10 kHz, dB.
    pub response_rms_db: f64,
    /// Mean level difference (new − old), dB.
    pub level_diff_db: f64,
    pub unchanged: bool,
}

/// Compare one channel's response in two runs over `f_lo..=f_hi` Hz. `None` if either lacks it.
pub fn compare_channel_band(
    old: &Measurement,
    old_cal: Option<&Calibration>,
    new: &Measurement,
    new_cal: Option<&Calibration>,
    channel: usize,
    f_lo: f64,
    f_hi: f64,
) -> Option<SpeakerChange> {
    let a = old.capture(channel)?;
    let b = new.capture(channel)?;
    let g = log_grid(f_lo, f_hi, 120);
    let ya = Spectrum::from_ir(&a.ir, old.fs, 32_768).smoothed_db(&g, 6.0, old_cal);
    let yb = Spectrum::from_ir(&b.ir, new.fs, 32_768).smoothed_db(&g, 6.0, new_cal);
    let d: Vec<f64> = yb.iter().zip(&ya).map(|(b, a)| b - a).collect();
    let mean = d.iter().sum::<f64>() / d.len() as f64;
    let rms = (d.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / d.len() as f64).sqrt();
    Some(SpeakerChange {
        channel,
        response_rms_db: rms,
        level_diff_db: mean,
        unchanged: rms < SAME_RMS_DB && mean.abs() < SAME_LEVEL_DB,
    })
}

/// Compare one channel's response in two runs (100 Hz–10 kHz). `None` if either run lacks it.
pub fn compare_channel(
    old: &Measurement,
    old_cal: Option<&Calibration>,
    new: &Measurement,
    new_cal: Option<&Calibration>,
    channel: usize,
) -> Option<SpeakerChange> {
    compare_channel_band(old, old_cal, new, new_cal, channel, 100.0, 10_000.0)
}

/// What the comparison of two consecutive runs says.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub changes: Vec<SpeakerChange>,
    /// Channel used as the fixed timing point (unchanged, not a subwoofer).
    pub anchor: Option<usize>,
    /// Change of each speaker's distance to the mic (new − old), m — measured against `anchor`.
    pub displacement_m: BTreeMap<usize, f64>,
    /// Every speaker said to be untouched changed: the mic probably moved.
    pub mic_moved_suspected: bool,
    /// Speakers said to be untouched that changed anyway (only when the mic did not move).
    pub changed_unexpectedly: Vec<usize>,
    /// Speakers said to have moved whose response did not change.
    pub unchanged_unexpectedly: Vec<usize>,
}

/// Link run `new` to the previous run `old`. `declared_moved` are the channels the user said
/// they moved (empty for a plain repeat); `subs` are excluded as timing anchors (their arrival
/// time is only known to a few tenths of a millisecond).
#[allow(clippy::too_many_arguments)]
pub fn link(
    old: &Measurement,
    old_cal: Option<&Calibration>,
    new: &Measurement,
    new_cal: Option<&Calibration>,
    declared_moved: &[usize],
    subs: &[usize],
    speed_of_sound: f64,
) -> Link {
    link_with_min_hz(old, old_cal, new, new_cal, declared_moved, subs, speed_of_sound, 100.0)
}

/// Like [`link`], but compares non-subwoofer channels starting at `min_main_hz` (e.g. `250.0` Hz
/// in combined stereo 2.1 mode so moving a shared subwoofer never disturbs the mains' anchor
/// check). Subwoofer channels are compared in their own passband (`25–120 Hz`).
#[allow(clippy::too_many_arguments)]
pub fn link_with_min_hz(
    old: &Measurement,
    old_cal: Option<&Calibration>,
    new: &Measurement,
    new_cal: Option<&Calibration>,
    declared_moved: &[usize],
    subs: &[usize],
    speed_of_sound: f64,
    min_main_hz: f64,
) -> Link {
    let channels: Vec<usize> = new.speakers.iter().map(|s| s.channel).filter(|c| old.capture(*c).is_some()).collect();
    let shared_sweep = crate::freq_limits::intersect_sweep_bands(old.sweep_band_hz, new.sweep_band_hz);
    let changes: Vec<SpeakerChange> = channels
        .iter()
        .filter_map(|&c| {
            let (base_lo, base_hi) =
                if subs.contains(&c) { (25.0, 120.0) } else { (min_main_hz.clamp(50.0, 1_000.0), 10_000.0) };
            let (lo, hi) = clamp_compare_band(base_lo, base_hi, shared_sweep);
            compare_channel_band(old, old_cal, new, new_cal, c, lo, hi)
        })
        .collect();
    let still: Vec<&SpeakerChange> = changes.iter().filter(|c| !declared_moved.contains(&c.channel)).collect();
    let mic_moved_suspected = !still.is_empty() && still.iter().all(|c| !c.unchanged);
    let changed_unexpectedly = if mic_moved_suspected {
        Vec::new()
    } else {
        still.iter().filter(|c| !c.unchanged).map(|c| c.channel).collect()
    };
    let unchanged_unexpectedly =
        changes.iter().filter(|c| declared_moved.contains(&c.channel) && c.unchanged).map(|c| c.channel).collect();

    // Anchor: an unchanged non-sub speaker, the best-matching one (prefer the reference on ties).
    let anchor = changes
        .iter()
        .filter(|c| c.unchanged && !subs.contains(&c.channel))
        .min_by(|a, b| {
            let pa = a.response_rms_db - if a.channel == new.reference_channel { 0.05 } else { 0.0 };
            let pb = b.response_rms_db - if b.channel == new.reference_channel { 0.05 } else { 0.0 };
            pa.total_cmp(&pb)
        })
        .map(|c| c.channel);
    let mut displacement_m = BTreeMap::new();
    if let Some(a) = anchor {
        let (oa, na) = (old.capture(a).map(|c| c.delay_s), new.capture(a).map(|c| c.delay_s));
        if let (Some(oa), Some(na)) = (oa, na) {
            for &ch in &channels {
                if let (Some(o), Some(n)) = (old.capture(ch), new.capture(ch)) {
                    let d = ((n.delay_s - na) - (o.delay_s - oa)) * speed_of_sound;
                    displacement_m.insert(ch, d);
                }
            }
        }
    }
    Link { changes, anchor, displacement_m, mic_moved_suspected, changed_unexpectedly, unchanged_unexpectedly }
}

/// Carry absolute distances (mic → speaker, m) from the previous run to the new one through the
/// anchor: the anchor kept its distance, and every other speaker sits at the anchor's distance
/// plus its arrival difference. Returns the new run's absolute distances.
pub fn propagate_distances(
    old_abs: &BTreeMap<usize, f64>,
    link: &Link,
    new: &Measurement,
    speed_of_sound: f64,
) -> Option<BTreeMap<usize, f64>> {
    let a = link.anchor?;
    let da = *old_abs.get(&a)?;
    let na = new.capture(a)?.delay_s;
    Some(new.speakers.iter().map(|s| (s.channel, da + (s.delay_s - na) * speed_of_sound)).collect())
}

/// Maximum 1/6-octave spectral shape mismatch (500 Hz – 8 kHz, dB RMS) allowed for an unmoved
/// anchor chirp when splicing a fast single-speaker measurement onto a cached full measurement.
pub const ANCHOR_CHIRP_MAX_RMS_DB: f64 = 1.25;
/// Maximum mean level shift (500 Hz – 8 kHz, dB) allowed for an unmoved anchor chirp.
pub const ANCHOR_CHIRP_MAX_LEVEL_DB: f64 = 0.75;

/// Result of verifying a fast chirp-anchored single-speaker measurement against a previous full
/// measurement and splicing the newly moved speaker onto the cached unmoved speaker(s).
#[derive(Clone, Debug)]
pub struct SplicedMeasurement {
    /// Complete full-range measurement on a common, phase-accurate time axis (coherent sums,
    /// distances, and linking all work identically to a full run).
    pub measurement: Measurement,
    pub anchor_channel: usize,
    pub moved_channel: usize,
    pub anchor_rms_db: f64,
    pub anchor_level_diff_db: f64,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum SpliceError {
    #[error("previous measurement is missing the anchor or moved speaker, or sample rates differ")]
    IncompatibleBaseline,
    #[error("anchor speaker changed ({rms_db:.1} dB shape, {level_diff_db:+.1} dB level): microphone, volume, or the unmoved speaker probably changed")]
    AnchorChanged { rms_db: f64, level_diff_db: f64 },
}

/// Verify an anchored single-speaker run (`anchored`, produced by [`crate::plan::MeasurementPlan::single_anchored`])
/// against the cached full measurement `prev`, then splice `moved_channel`'s fresh full-range
/// capture onto `prev`'s unmoved speaker(s) with exact relative timing.
pub fn splice_anchored(
    prev: &Measurement,
    anchored: &Measurement,
    moved_channel: usize,
    anchor_channel: usize,
) -> Result<SplicedMeasurement, SpliceError> {
    if (prev.fs - anchored.fs).abs() > 1.0 {
        return Err(SpliceError::IncompatibleBaseline);
    }
    let prev_anchor = prev.capture(anchor_channel).ok_or(SpliceError::IncompatibleBaseline)?;
    if prev.capture(moved_channel).is_none() {
        return Err(SpliceError::IncompatibleBaseline);
    }
    let new_anchor = anchored.capture(anchor_channel).ok_or(SpliceError::IncompatibleBaseline)?;
    let new_moved = anchored.capture(moved_channel).ok_or(SpliceError::IncompatibleBaseline)?;

    // Verify that neither the microphone, amplifier volume, nor the unmoved anchor speaker changed.
    let common_band = crate::freq_limits::intersect_sweep_bands(prev.sweep_band_hz, anchored.sweep_band_hz);
    let (chk_lo, chk_hi) = clamp_compare_band(500.0, 8_000.0, common_band);
    let check = compare_channel_band(prev, None, anchored, None, anchor_channel, chk_lo, chk_hi)
        .ok_or(SpliceError::IncompatibleBaseline)?;
    if check.response_rms_db > ANCHOR_CHIRP_MAX_RMS_DB || check.level_diff_db.abs() > ANCHOR_CHIRP_MAX_LEVEL_DB {
        return Err(SpliceError::AnchorChanged { rms_db: check.response_rms_db, level_diff_db: check.level_diff_db });
    }

    // Place the fresh moved capture on the exact common time axis relative to the anchor.
    let dt_moved_vs_anchor = new_moved.delay_s - new_anchor.delay_s;
    let mut out = prev.clone();
    let anchor_old_delay = prev_anchor.delay_s;
    let mut spliced_moved = new_moved.clone();
    spliced_moved.delay_s = anchor_old_delay + dt_moved_vs_anchor;
    spliced_moved.start_s = spliced_moved.delay_s - spliced_moved.peak_in_ir / out.fs;
    if let Some(slot) = out.speakers.iter_mut().find(|s| s.channel == moved_channel) {
        *slot = spliced_moved;
    } else {
        return Err(SpliceError::IncompatibleBaseline);
    }

    // Re-normalize delays so `out.reference_channel` stays at `delay_s == 0.0` (whether the user
    // moved the reference speaker or the non-reference speaker).
    let ref_shift = out.capture(out.reference_channel).ok_or(SpliceError::IncompatibleBaseline)?.delay_s;
    for s in &mut out.speakers {
        s.delay_s -= ref_shift;
        s.start_s -= ref_shift;
    }
    out.input_rate = anchored.input_rate;
    out.reference_last = None;
    out.probes.clear();
    if moved_channel == out.reference_channel {
        out.thd = anchored.thd.clone();
    }
    out.clock_drift_ppm = anchored.clock_drift_ppm;
    out.latency_s = anchored.latency_s;
    out.repeatability_db = anchored.repeatability_db;
    out.input_peak_dbfs = anchored.input_peak_dbfs;
    out.sweep_band_hz = crate::freq_limits::intersect_sweep_bands(prev.sweep_band_hz, anchored.sweep_band_hz);

    Ok(SplicedMeasurement {
        measurement: out,
        anchor_channel,
        moved_channel,
        anchor_rms_db: check.response_rms_db,
        anchor_level_diff_db: check.level_diff_db,
    })
}

fn clamp_compare_band(lo: f64, hi: f64, sweep: Option<(f64, f64)>) -> (f64, f64) {
    let Some((s_lo, s_hi)) = crate::freq_limits::sanitize_sweep_band(sweep) else {
        return (lo, hi);
    };
    let c_lo = lo.max(s_lo * 1.15);
    let c_hi = hi.min(s_hi * 0.9);
    if c_hi >= c_lo * 1.25 {
        (c_lo, c_hi)
    } else if s_hi > s_lo {
        (s_lo, s_hi)
    } else {
        (lo, hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::SpeakerCapture;
    use crate::resample::fractional_impulse;

    const FS: f64 = 48_000.0;
    const C: f64 = 343.0;

    /// IR with a direct sound at 1440 and one reflection `refl` samples later.
    fn cap(channel: usize, refl: f64, gain: f64, delay_s: f64) -> SpeakerCapture {
        let mut ir = vec![0.0; 9600];
        fractional_impulse(&mut ir, 1440.0, gain, 0.9);
        fractional_impulse(&mut ir, 1440.0 + refl, 0.5 * gain, 0.9);
        SpeakerCapture {
            channel,
            ir,
            peak_in_ir: 1440.0,
            delay_s,
            start_s: delay_s - 0.03,
            peak_amplitude: gain,
            snr_db: 60.0,
        }
    }

    fn meas(caps: Vec<SpeakerCapture>) -> Measurement {
        Measurement {
            fs: FS,
            input_rate: FS,
            reference_channel: 0,
            speakers: caps,
            reference_last: None,
            probes: Vec::new(),
            thd: Vec::new(),
            clock_drift_ppm: 0.0,
            latency_s: 0.0,
            repeatability_db: None,
            input_peak_dbfs: -20.0,
            sweep_band_hz: None,
        }
    }

    #[test]
    fn reference_moved_is_seen_through_the_anchor() {
        // Run 1: L (ref) and R equidistant. Run 2: the user moved L 10 cm closer to the mic.
        // Relative to L, R now arrives 10 cm "later" — naively R moved. Holding R as the
        // anchor (its response did not change) attributes the move to L.
        let old = meas(vec![cap(0, 100.0, 1.0, 0.0), cap(1, 140.0, 1.0, 0.0)]);
        let dt = 0.10 / C;
        let new = meas(vec![cap(0, 130.0, 1.05, 0.0), cap(1, 140.0, 1.0, dt)]);
        let l = link(&old, None, &new, None, &[0], &[], C);
        assert!(!l.mic_moved_suspected);
        assert_eq!(l.anchor, Some(1));
        assert!((l.displacement_m[&0] + 0.10).abs() < 1e-9, "{:?}", l.displacement_m);
        assert!(l.displacement_m[&1].abs() < 1e-12);
        let abs = propagate_distances(&BTreeMap::from([(0, 2.5), (1, 2.5)]), &l, &new, C).unwrap();
        assert!((abs[&1] - 2.5).abs() < 1e-12 && (abs[&0] - 2.4).abs() < 1e-9, "{abs:?}");
    }

    #[test]
    fn everything_changed_means_the_mic_moved() {
        let old = meas(vec![cap(0, 100.0, 1.0, 0.0), cap(1, 140.0, 1.0, 0.0)]);
        let new = meas(vec![cap(0, 120.0, 1.0, 0.0), cap(1, 90.0, 1.0, 0.0)]);
        let l = link(&old, None, &new, None, &[0], &[], C);
        assert!(l.mic_moved_suspected);
        assert_eq!(l.anchor, None);
        // A plain repeat with nothing changed: all unchanged, the reference is the anchor.
        let l = link(&old, None, &old.clone(), None, &[], &[], C);
        assert!(!l.mic_moved_suspected && l.anchor == Some(0));
        assert!(l.changes.iter().all(|c| c.unchanged));
        // Declared moved but identical.
        let l = link(&old, None, &old.clone(), None, &[1], &[], C);
        assert_eq!(l.unchanged_unexpectedly, vec![1]);
    }

    #[test]
    fn splice_anchored_preserves_reference_thd_when_non_ref_moved() {
        use crate::analysis::ThdPoint;
        let mut prev = meas(vec![cap(0, 100.0, 1.0, 0.0), cap(1, 140.0, 1.0, 0.0)]);
        prev.thd = vec![ThdPoint { freq_hz: 100.0, percent: 0.4, noise_limited: false }];

        let mut anchored_r = meas(vec![cap(0, 100.0, 1.0, 0.0), cap(1, 180.0, 1.0, 0.001)]);
        anchored_r.thd = vec![ThdPoint { freq_hz: 100.0, percent: 5.5, noise_limited: false }];
        let sp_r = splice_anchored(&prev, &anchored_r, 1, 0).unwrap();
        assert_eq!(sp_r.measurement.thd, prev.thd, "moving non-ref speaker must not overwrite reference THD");

        let mut anchored_l = meas(vec![cap(1, 140.0, 1.0, 0.0), cap(0, 120.0, 1.0, 0.001)]);
        anchored_l.reference_channel = 1;
        anchored_l.thd = vec![ThdPoint { freq_hz: 100.0, percent: 1.2, noise_limited: false }];
        let sp_l = splice_anchored(&prev, &anchored_l, 0, 1).unwrap();
        assert_eq!(sp_l.measurement.thd, anchored_l.thd, "moving ref speaker should refresh reference THD");
    }
}
