//! The output "program": what is played, when, and on which channel.
//!
//! One measurement is a single continuous playback/record session:
//!
//! ```text
//! | pre-roll | REF sweep | spk 2 sweep | spk 3 sweep | ... | REF sweep | tail |
//! ```
//!
//! The reference speaker is swept first and last. Its two arrivals give the clock-drift
//! between the playback DAC and the USB mic (which run on independent clocks) and anchor all
//! other arrival times. All delays are therefore *relative to the reference speaker* —
//! the same idea as REW's acoustic timing reference, without needing a loopback cable.
//! (As in REW, the reference must not be a subwoofer: timing needs high frequencies.)
//!
//! Because every speaker's impulse response lands on the same drift-corrected time axis, the
//! responses can later be *summed coherently* (see [`crate::sum`]): that is what the listener
//! hears when several speakers play the same bass.
//!
//! A *chain check* plan ([`MeasurementPlan::chain_check`]) adds probe sweeps of the reference
//! speaker at lower levels. A linear, time-invariant playback chain gives the same response
//! shape at every level; loudness compensation (Windows "Loudness Equalization", AV receiver
//! "Dynamic EQ"), compressors and limiters do not, and they would silently corrupt a placement
//! comparison whenever the volume changes between measurements.

use crate::db_to_lin;
use crate::sweep::{Sweep, SweepSpec};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PlanError {
    #[error("select at least one speaker to measure")]
    NoSpeakers,
    #[error("speaker channel {0} is listed twice")]
    DuplicateChannel(usize),
}

/// Timing / level settings for a measurement run.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanSettings {
    pub sweep: SweepSpec,
    /// Sweep peak level in dBFS.
    pub level_dbfs: f64,
    /// Silence before the first sweep (lets devices settle).
    pub pre_roll_s: f64,
    /// Silence between consecutive sweeps.
    pub gap_s: f64,
    /// Silence after the last sweep (room decay).
    pub tail_s: f64,
}

impl Default for PlanSettings {
    fn default() -> Self {
        Self { sweep: SweepSpec::default(), level_dbfs: -15.0, pre_roll_s: 0.5, gap_s: 0.6, tail_s: 1.0 }
    }
}

/// A contiguous span of the program signal routed to one output channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub start: usize,
    pub end: usize,
    pub channel: usize,
}

/// A mono signal plus routing: at any sample, at most one channel plays.
/// This keeps multi-channel programs small and the audio callback trivial.
#[derive(Clone, Debug, Default)]
pub struct Program {
    pub fs: u32,
    pub signal: Vec<f32>,
    /// Sorted, non-overlapping.
    pub routes: Vec<Route>,
}

impl Program {
    pub fn len(&self) -> usize {
        self.signal.len()
    }

    pub fn is_empty(&self) -> bool {
        self.signal.is_empty()
    }

    pub fn duration_s(&self) -> f64 {
        self.signal.len() as f64 / self.fs as f64
    }

    /// Highest channel index used (0-based).
    pub fn max_channel(&self) -> Option<usize> {
        self.routes.iter().map(|r| r.channel).max()
    }

    /// Sample to play at program position `pos`: `Some((channel, value))` or `None` for silence.
    /// `cursor` is a route index hint that only moves forward; start it at 0.
    #[inline]
    pub fn sample_at(&self, pos: usize, cursor: &mut usize) -> Option<(usize, f32)> {
        while *cursor < self.routes.len() && self.routes[*cursor].end <= pos {
            *cursor += 1;
        }
        let r = self.routes.get(*cursor)?;
        (r.start <= pos && pos < r.end).then(|| (r.channel, self.signal[pos]))
    }

    /// The full signal for one channel (zeros where another channel plays).
    pub fn channel_signal(&self, channel: usize) -> Vec<f64> {
        let mut x = vec![0.0; self.signal.len()];
        for r in self.routes.iter().filter(|r| r.channel == channel) {
            for (dst, src) in x[r.start..r.end].iter_mut().zip(&self.signal[r.start..r.end]) {
                *dst = *src as f64;
            }
        }
        x
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    ReferenceFirst,
    Speaker,
    /// An extra sweep of the reference speaker at `gain_db` (chain check).
    Probe,
    ReferenceLast,
    /// Short high-frequency timing chirp on the anchor speaker at the start of a fast run.
    ChirpFirst,
    /// Short high-frequency timing chirp on the anchor/reference speaker at the end of a fast run.
    ChirpLast,
}

impl EventKind {
    /// True when this event plays the short HF timing chirp instead of the full-range sweep.
    pub fn is_chirp(self) -> bool {
        matches!(self, EventKind::ChirpFirst | EventKind::ChirpLast)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepEvent {
    pub channel: usize,
    /// Start sample in the program.
    pub start: usize,
    pub kind: EventKind,
    /// Level of this sweep relative to the plan's level, dB (0 except for probes).
    pub gain_db: f64,
}

#[derive(Clone, Debug)]
pub struct MeasurementPlan {
    pub fs: u32,
    pub sweep: Sweep,
    /// Optional short HF timing chirp used by [`EventKind::ChirpFirst`] / [`EventKind::ChirpLast`].
    pub chirp: Option<Sweep>,
    /// Linear peak amplitude of the sweeps.
    pub amplitude: f64,
    /// Measured channels in order; `speakers[0]` is the timing reference / anchor.
    pub speakers: Vec<usize>,
    pub events: Vec<SweepEvent>,
    pub total_len: usize,
}

impl MeasurementPlan {
    pub fn new(fs: u32, speakers: &[usize], settings: &PlanSettings) -> Result<Self, PlanError> {
        Self::build(fs, speakers, settings, &[], false)
    }

    /// Faster full-speaker plan: replaces the trailing 3 s reference repeat with a ~0.25 s HF
    /// timing chirp on the reference speaker. Keeps full-range captures for every speaker and
    /// sub-sample clock-drift correction while saving ~3.3 s per run.
    ///
    /// If the configured sweep band does not overlap the timing chirp's mid/high band well
    /// (e.g. a narrow sub-only sweep ending below 1.5 kHz), this falls back automatically to a
    /// matched trailing reference sweep so clock-drift estimation stays accurate.
    pub fn fast_tail(fs: u32, speakers: &[usize], settings: &PlanSettings) -> Result<Self, PlanError> {
        let probe = Sweep::synchronized(&settings.sweep, fs as f64);
        let chirp_ok = probe.f_start <= 500.0 && probe.f_end >= 1_500.0;
        if chirp_ok {
            let plan = Self::build(fs, speakers, settings, &[], true)?;
            if let Some(chirp) = &plan.chirp {
                let f_lo = probe.f_start.max(chirp.f_start);
                let f_hi = probe.f_end.min(chirp.f_end);
                let f_mid = 0.5 * (f_lo + f_hi);
                let t_sweep = plan.sweep.rate * ((f_mid / plan.sweep.f_start).ln() + 1.0);
                let t_chirp = chirp.rate * ((f_mid / chirp.f_start).ln() + 1.0);
                let nom_span = (plan.events.last().unwrap().start - plan.events[0].start) as f64;
                let eff_span = nom_span + (t_chirp - t_sweep) * fs as f64;
                if eff_span >= (0.5 * nom_span).max(1.5 * fs as f64) {
                    return Ok(plan);
                }
            }
        }
        Self::build(fs, speakers, settings, &[], false)
    }

    /// Fast single-speaker move plan: plays a ~0.25 s HF timing & verification chirp on the
    /// unmoved `anchor_channel` before and after one full-range sweep on `moved_channel` (~5.3 s
    /// total). The chirps measure clock drift, lock `moved_channel` onto the exact time axis of
    /// the cached `anchor_channel` capture, and verify that neither the mic nor the anchor moved.
    pub fn single_anchored(
        fs: u32,
        moved_channel: usize,
        anchor_channel: usize,
        settings: &PlanSettings,
    ) -> Result<Self, PlanError> {
        if moved_channel == anchor_channel {
            return Err(PlanError::DuplicateChannel(moved_channel));
        }
        let fsf = fs as f64;
        let sweep = Sweep::synchronized(&settings.sweep, fsf);
        let chirp = Sweep::synchronized(&SweepSpec::timing_chirp(), fsf);
        let pre = (settings.pre_roll_s.min(0.35) * fsf) as usize;
        // Leave enough room after the first chirp for its 500 Hz–8 kHz verification window (~300 ms)
        // and after the full sweep for its 500 ms room decay before the closing chirp.
        let gap_after_chirp = (0.35 * fsf) as usize;
        let gap_after_sweep = (settings.gap_s.max(0.6) * fsf) as usize;
        let tail = (0.45 * fsf) as usize;

        let s0 = pre;
        let s1 = s0 + chirp.len() + gap_after_chirp;
        let s2 = s1 + sweep.len() + gap_after_sweep;
        let events = vec![
            SweepEvent { channel: anchor_channel, start: s0, kind: EventKind::ChirpFirst, gain_db: 0.0 },
            SweepEvent { channel: moved_channel, start: s1, kind: EventKind::Speaker, gain_db: 0.0 },
            SweepEvent { channel: anchor_channel, start: s2, kind: EventKind::ChirpLast, gain_db: 0.0 },
        ];
        let total_len = s2 + chirp.len() + tail;
        Ok(Self {
            fs,
            amplitude: db_to_lin(settings.level_dbfs.min(0.0)),
            sweep,
            chirp: Some(chirp),
            speakers: vec![anchor_channel, moved_channel],
            events,
            total_len,
        })
    }

    /// A chain check: the reference speaker at full level, then at each of `probes_db`
    /// (e.g. −10 dB), then at full level again. See the module docs.
    pub fn chain_check(fs: u32, reference: usize, settings: &PlanSettings, probes_db: &[f64]) -> Self {
        Self::build(fs, &[reference], settings, probes_db, false).expect("one speaker is always a valid plan")
    }

    fn build(
        fs: u32,
        speakers: &[usize],
        settings: &PlanSettings,
        probes_db: &[f64],
        chirp_tail: bool,
    ) -> Result<Self, PlanError> {
        if speakers.is_empty() {
            return Err(PlanError::NoSpeakers);
        }
        for (i, ch) in speakers.iter().enumerate() {
            if speakers[..i].contains(ch) {
                return Err(PlanError::DuplicateChannel(*ch));
            }
        }
        let fsf = fs as f64;
        let sweep = Sweep::synchronized(&settings.sweep, fsf);
        let chirp = chirp_tail.then(|| Sweep::synchronized(&SweepSpec::timing_chirp(), fsf));
        let pre = (settings.pre_roll_s * fsf) as usize;
        let gap = (settings.gap_s * fsf) as usize;
        let tail = ((if chirp_tail { 0.45 } else { settings.tail_s }) * fsf) as usize;
        let spacing = sweep.len() + gap;

        let mut events =
            vec![SweepEvent { channel: speakers[0], start: pre, kind: EventKind::ReferenceFirst, gain_db: 0.0 }];
        for &ch in &speakers[1..] {
            events.push(SweepEvent {
                channel: ch,
                start: pre + events.len() * spacing,
                kind: EventKind::Speaker,
                gain_db: 0.0,
            });
        }
        for &g in probes_db {
            events.push(SweepEvent {
                channel: speakers[0],
                start: pre + events.len() * spacing,
                kind: EventKind::Probe,
                gain_db: g.min(0.0),
            });
        }
        let last_start = pre + events.len() * spacing;
        let (last_kind, last_len) = match &chirp {
            Some(c) => (EventKind::ChirpLast, c.len()),
            None => (EventKind::ReferenceLast, sweep.len()),
        };
        events.push(SweepEvent { channel: speakers[0], start: last_start, kind: last_kind, gain_db: 0.0 });
        let total_len = last_start + last_len + tail;
        Ok(Self {
            fs,
            amplitude: db_to_lin(settings.level_dbfs.min(0.0)),
            sweep,
            chirp,
            speakers: speakers.to_vec(),
            events,
            total_len,
        })
    }

    pub fn reference_channel(&self) -> usize {
        self.speakers[0]
    }

    /// True if this plan uses a leading chirp on an unmoved anchor speaker (`single_anchored`).
    pub fn is_single_anchored(&self) -> bool {
        self.events.first().is_some_and(|e| e.kind == EventKind::ChirpFirst)
    }

    /// Length in samples of the stimulus played by event `e`.
    pub fn event_len(&self, e: &SweepEvent) -> usize {
        if e.kind.is_chirp() {
            self.chirp.as_ref().map_or(self.sweep.len(), Sweep::len)
        } else {
            self.sweep.len()
        }
    }

    pub fn duration_s(&self) -> f64 {
        self.total_len as f64 / self.fs as f64
    }

    /// Render the playable program.
    pub fn program(&self) -> Program {
        let mut signal = vec![0.0f32; self.total_len];
        let mut routes = Vec::with_capacity(self.events.len());
        for e in &self.events {
            let stim = if e.kind.is_chirp() {
                &self.chirp.as_ref().expect("chirp event requires chirp sweep").samples
            } else {
                &self.sweep.samples
            };
            let end = e.start + stim.len();
            let a = self.amplitude * db_to_lin(e.gain_db);
            for (dst, src) in signal[e.start..end].iter_mut().zip(stim) {
                *dst = (src * a) as f32;
            }
            routes.push(Route { start: e.start, end, channel: e.channel });
        }
        Program { fs: self.fs, signal, routes }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_layout() {
        let p = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
        assert_eq!(p.events.len(), 3);
        assert_eq!(p.events[0].kind, EventKind::ReferenceFirst);
        assert_eq!(p.events[2].channel, 0);
        assert!(p.events[1].start > p.events[0].start + p.sweep.len());
        let prog = p.program();
        assert_eq!(prog.len(), p.total_len);
        let mut cur = 0;
        assert_eq!(prog.sample_at(0, &mut cur), None);
        let (ch, _) = prog.sample_at(p.events[1].start + 10, &mut cur).unwrap();
        assert_eq!(ch, 1);
        assert_eq!(prog.max_channel(), Some(1));
    }

    #[test]
    fn chain_check_layout() {
        let p = MeasurementPlan::chain_check(48_000, 1, &PlanSettings::default(), &[-10.0]);
        let kinds: Vec<EventKind> = p.events.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [EventKind::ReferenceFirst, EventKind::Probe, EventKind::ReferenceLast]);
        assert!(p.events.iter().all(|e| e.channel == 1));
        let prog = p.program();
        let peak =
            |e: &SweepEvent| prog.signal[e.start..e.start + p.sweep.len()].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let ratio = peak(&p.events[1]) / peak(&p.events[0]);
        assert!((20.0 * (ratio as f64).log10() + 10.0).abs() < 0.05, "{ratio}");
    }

    #[test]
    fn plan_errors() {
        assert_eq!(MeasurementPlan::new(48_000, &[], &PlanSettings::default()).unwrap_err(), PlanError::NoSpeakers);
        assert_eq!(
            MeasurementPlan::new(48_000, &[1, 1], &PlanSettings::default()).unwrap_err(),
            PlanError::DuplicateChannel(1)
        );
        assert_eq!(
            MeasurementPlan::single_anchored(48_000, 0, 0, &PlanSettings::default()).unwrap_err(),
            PlanError::DuplicateChannel(0)
        );
    }

    #[test]
    fn fast_tail_and_single_anchored_are_shorter_and_routed_cleanly() {
        let full = MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap();
        let fast = MeasurementPlan::fast_tail(48_000, &[0, 1], &PlanSettings::default()).unwrap();
        let single = MeasurementPlan::single_anchored(48_000, 1, 0, &PlanSettings::default()).unwrap();

        assert!(
            fast.duration_s() < full.duration_s() - 2.5,
            "fast {} vs full {}",
            fast.duration_s(),
            full.duration_s()
        );
        assert!(single.duration_s() < 6.0, "single {}", single.duration_s());
        assert!(single.is_single_anchored());
        assert!(!fast.is_single_anchored());
        assert_eq!(fast.events.last().unwrap().kind, EventKind::ChirpLast);
        assert_eq!(
            single.events.iter().map(|e| (e.channel, e.kind)).collect::<Vec<_>>(),
            vec![(0, EventKind::ChirpFirst), (1, EventKind::Speaker), (0, EventKind::ChirpLast)]
        );
        let prog = single.program();
        assert_eq!(prog.routes.len(), 3);
        assert_eq!(prog.routes[0].channel, 0);
        assert_eq!(prog.routes[1].channel, 1);
        assert_eq!(prog.routes[2].channel, 0);
    }
}
