//! Runtime model: takes with their reports, positions with their assessment, and the ranking.
//!
//! Everything here is derived from the stored [`TakeData`] and the current analysis options,
//! so changing an option (EQ plan, crossover, target, calibration, temperature) simply
//! re-derives it — never a silent mix of old and new numbers.

use crate::session::{PositionData, TakeData, TakeKind};
use sph_core::analysis::Measurement;
use sph_core::assess::{
    assess, resmooth_system_view, within_run_scale, AssessOptions, Assessment, SystemView, TakeInput,
};
use sph_core::calibration::Calibration;
use sph_core::channels::Role;
use sph_core::crossover::{recommend_crossover, CrossoverRecommendation, DEFAULT_CANDIDATES_HZ};
use sph_core::groupdelay::{group_delay, time_frequency_map, GroupDelay, TimeFrequencyMap};
use sph_core::insights::{
    build_report, build_report_reference_last, resmooth_report, MeasurementReport, ReportOptions, SpeakerReport,
};
use sph_core::linking::{link, link_with_min_hz, propagate_distances, Link};
use sph_core::ranking::{common_points, from_pair, from_repeats, pooled_sigma, rank, Candidate, NoiseSample, Ranked};
use sph_core::response::log_grid;
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::{CrossoverFilterMode, SubTune};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Everything that shapes reports and assessments.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub report: ReportOptions,
    pub assess: AssessOptions,
}

impl Options {
    fn report_for(&self, data: &TakeData) -> ReportOptions {
        ReportOptions {
            channel_count: data.channel_count,
            roles: data.roles.clone(),
            ref_distance_m: data.ref_distance_m,
            stereo_sub: data.stereo_sub,
            ..self.report.clone()
        }
    }

    pub fn assess_for(&self, data: &TakeData) -> AssessOptions {
        let mut ao = self.assess.clone();
        match data.stereo_sub {
            StereoSubKind::None => {}
            StereoSubKind::Combined => {
                ao.shared_sub = true;
                ao.crossover_hz = None;
                ao.auto_crossover = false;
            }
            StereoSubKind::Separated => {
                ao.crossover_hz = None;
                ao.auto_crossover = false;
                ao.align_crossover_hz = data.stereo_sub_crossover_hz;
            }
        }
        ao
    }

    pub fn assess_for_position(&self, pos: &Position) -> AssessOptions {
        let mut ao = self.assess_for(&pos.main().data);
        if pos.sub_align_manual {
            ao.align_subs = false;
            ao.manual_subs = pos.manual_subs.clone();
        }
        ao
    }

    pub fn speed_of_sound(&self) -> f64 {
        self.report.speed_of_sound
    }
}

pub struct Take {
    pub data: TakeData,
    pub report: MeasurementReport,
    /// Display smoothing (1/N octave) baked into `report.speakers[*].curve_db`.
    pub display_smoothing: f64,
    /// The same run with the reference speaker's last sweep (within-run noise).
    pub alt: Option<(Measurement, MeasurementReport)>,
    /// Comparison with the previous placement (new placements) or the first take at the same
    /// point (repeats).
    pub link: Option<Link>,
    /// Absolute mic → speaker distances, m (typed for this take, or carried through an anchor).
    pub distances: BTreeMap<usize, f64>,
    /// Score of this take alone, and with the reference's last sweep.
    pub single: Option<(f64, Option<f64>)>,
}

impl Take {
    pub fn new(data: TakeData, cal: Option<&Calibration>, opts: &Options) -> Self {
        let ro = opts.report_for(&data);
        let report = build_report(&data.measurement, cal, &ro);
        let mut t = Self {
            report,
            display_smoothing: ro.smoothing,
            data,
            alt: None,
            link: None,
            distances: BTreeMap::new(),
            single: None,
        };
        t.derive(cal, opts, &ro);
        t
    }

    /// Re-derive the reports and single-take scores with new options / calibration.
    pub fn rebuild(&mut self, cal: Option<&Calibration>, opts: &Options) {
        let ro = opts.report_for(&self.data);
        self.report = build_report(&self.data.measurement, cal, &ro);
        self.display_smoothing = ro.smoothing;
        self.derive(cal, opts, &ro);
    }

    fn derive(&mut self, cal: Option<&Calibration>, opts: &Options, ro: &ReportOptions) {
        self.alt = build_report_reference_last(&self.data.measurement, &self.report, cal, ro);
        let ao = opts.assess_for(&self.data);
        let a = assess(&[self.input(cal)], &ao).score;
        let b = self.alt_input(cal).map(|t| assess(&[t], &ao).score);
        self.single = Some((a, b));
        if let Some(d) = self.data.ref_distance_m {
            let c = opts.speed_of_sound();
            self.distances = self.data.measurement.speakers.iter().map(|s| (s.channel, d + s.delay_s * c)).collect();
        }
    }

    pub fn input<'a>(&'a self, cal: Option<&'a Calibration>) -> TakeInput<'a> {
        TakeInput {
            measurement: &self.data.measurement,
            report: &self.report,
            calibration: cal,
            point: self.data.point,
        }
    }

    pub fn alt_input<'a>(&'a self, cal: Option<&'a Calibration>) -> Option<TakeInput<'a>> {
        self.alt.as_ref().map(|(m, r)| TakeInput {
            measurement: m,
            report: r,
            calibration: cal,
            point: self.data.point,
        })
    }

    pub fn subs(&self) -> Vec<usize> {
        self.report.speakers.iter().filter(|s| s.is_sub).map(|s| s.channel).collect()
    }
}

/// The ranking's view of a position.
#[derive(Clone, Debug)]
pub struct Eval {
    /// Assessment on the mic points every position shares (the fair comparison).
    pub assessment: Assessment,
    /// Assessment across *all* mic points of this position, when it has extra points beyond the
    /// common set (lets the UI show true 3-point area results without distorting the fair ranking).
    pub full_assessment: Option<Assessment>,
    /// Recommended crossover evaluation across standard frequencies (when mains + sub exist
    /// and a virtual crossover is active).
    pub crossover: Option<CrossoverRecommendation>,
    pub sigma: f64,
    pub p_best: f64,
    pub verdict: sph_core::ranking::Verdict,
    /// This position also has points that not every position has (not used for ranking).
    pub extra_points: bool,
    /// Display smoothing (1/N octave) baked into `assessment.system` curves.
    pub display_smoothing: f64,
}

pub struct Position {
    pub name: String,
    pub note: String,
    pub speaker_notes: BTreeMap<usize, String>,
    pub hidden: bool,
    pub sub_align_manual: bool,
    pub manual_subs: BTreeMap<usize, SubTune>,
    pub experiment: sph_core::experiment::ExperimentMeta,
    pub takes: Vec<Take>,
    pub eval: Option<Eval>,
    /// (mic points used, options version, take count) the eval was made with.
    eval_key: Option<(Vec<usize>, u64, usize)>,
    report_cache: RefCell<Option<(u64, MeasurementReport)>>,
    system_cache: RefCell<Option<(u64, SystemView)>>,
    gd_cache: RefCell<Option<(u64, Vec<GroupDelay>)>>,
    tf_cache: RefCell<Option<((usize, i32), TimeFrequencyMap)>>,
}

impl Position {
    pub fn new(name: String, first: Take) -> Self {
        Self {
            name,
            note: String::new(),
            speaker_notes: BTreeMap::new(),
            hidden: false,
            sub_align_manual: false,
            manual_subs: BTreeMap::new(),
            experiment: sph_core::experiment::ExperimentMeta::default(),
            takes: vec![first],
            eval: None,
            eval_key: None,
            report_cache: RefCell::new(None),
            system_cache: RefCell::new(None),
            gd_cache: RefCell::new(None),
            tf_cache: RefCell::new(None),
        }
    }

    pub fn from_data(d: PositionData, cal: Option<&Calibration>, opts: &Options) -> Option<Self> {
        let mut takes = d.takes.into_iter().map(|t| Take::new(t, cal, opts));
        let first = takes.next()?;
        let mut p = Self::new(d.name, first);
        p.note = d.note;
        p.speaker_notes = d.speaker_notes;
        p.hidden = d.hidden;
        p.sub_align_manual = d.sub_align_manual;
        p.manual_subs = d.manual_subs;
        p.experiment = d.experiment;
        p.takes.extend(takes);
        Some(p)
    }

    pub fn to_data(&self) -> PositionData {
        PositionData {
            name: self.name.clone(),
            note: self.note.clone(),
            speaker_notes: self.speaker_notes.clone(),
            hidden: self.hidden,
            sub_align_manual: self.sub_align_manual,
            manual_subs: self.manual_subs.clone(),
            experiment: self.experiment.clone(),
            takes: self.takes.iter().map(|t| t.data.clone()).collect(),
        }
    }

    /// The take shown in detail: the first one at the seat.
    pub fn main_index(&self) -> usize {
        self.takes.iter().position(|t| t.data.point == 0).unwrap_or(0)
    }

    pub fn main(&self) -> &Take {
        &self.takes[self.main_index()]
    }

    pub fn report(&self) -> &MeasurementReport {
        &self.main().report
    }

    pub fn points(&self) -> Vec<usize> {
        let mut p: Vec<usize> = self.takes.iter().map(|t| t.data.point).collect();
        p.sort_unstable();
        p.dedup();
        p
    }

    pub fn speaker(&self, channel: usize) -> Option<&SpeakerReport> {
        self.report().speakers.iter().find(|s| s.channel == channel)
    }

    /// A speaker's diagnostic score, averaged over the takes at the seat.
    pub fn speaker_score(&self, channel: usize) -> Option<f64> {
        let v: Vec<f64> = self
            .takes
            .iter()
            .filter(|t| t.data.point == 0)
            .filter_map(|t| t.report.speakers.iter().find(|s| s.channel == channel).map(|s| s.score.total))
            .collect();
        (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
    }

    pub fn score(&self) -> Option<f64> {
        self.eval.as_ref().map(|e| e.assessment.score)
    }

    /// The position note, or the speaker notes if there is no position note.
    pub fn display_note(&self) -> String {
        if !self.note.trim().is_empty() {
            return self.note.trim().to_string();
        }
        self.speaker_notes
            .iter()
            .filter(|(_, n)| !n.trim().is_empty())
            .map(|(ch, n)| {
                let label = self.speaker(*ch).map_or_else(|| format!("Ch {}", ch + 1), |s| s.label.clone());
                format!("{label}: {}", n.trim())
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Plain-language fallback subtitle derived automatically from acoustic linking when the user
    /// has not typed a manual note (e.g. `"Right 18 cm closer"`, `"Both speakers moved"`,
    /// `"Initial placement"`).
    pub fn auto_note(&self) -> String {
        let main = self.main();
        let Some(link) = &main.link else {
            return "Initial placement".to_string();
        };
        if link.mic_moved_suspected {
            return "Mic moved?".to_string();
        }
        let short_name = |ch: usize| {
            self.speaker(ch).map_or_else(
                || format!("Ch {}", ch + 1),
                |s| match s.role {
                    Role::Other => s.label.clone(),
                    r => r.name().to_string(),
                },
            )
        };
        if let Some(a) = link.anchor {
            let moved: Vec<String> = link
                .displacement_m
                .iter()
                .filter(|(&ch, &d)| ch != a && d.abs() >= 0.02)
                .map(|(&ch, &d)| {
                    format!(
                        "{} {} {}",
                        short_name(ch),
                        sph_core::units::short(d.abs()),
                        if d < 0.0 { "closer" } else { "farther" }
                    )
                })
                .collect();
            if !moved.is_empty() {
                return moved.join(", ");
            }
        }
        let changed: Vec<usize> = link.changes.iter().filter(|c| !c.unchanged).map(|c| c.channel).collect();
        if changed.is_empty() {
            if let Some(m) = &main.data.moved {
                if !m.is_empty() && main.data.stereo_sub == StereoSubKind::Combined {
                    return "Subwoofer moved".to_string();
                }
            }
            return "Same placement".to_string();
        }
        if changed.len() == 1 {
            return format!("{} adjusted", short_name(changed[0]));
        }
        if changed.len() == 2 && self.report().speakers.len() == 2 {
            return "Both speakers moved".to_string();
        }
        format!("{} speakers moved", changed.len())
    }

    /// Note shown on a position card: `(text, is_auto)`. Manual notes take precedence; otherwise
    /// returns the automatic acoustic summary.
    pub fn card_note(&self) -> (String, bool) {
        let manual = self.display_note();
        if !manual.is_empty() {
            (manual, false)
        } else {
            (self.auto_note(), true)
        }
    }

    /// Assess again at the next evaluation (e.g. its geometry changed).
    pub fn force_reassess(&mut self) {
        self.eval_key = None;
    }

    pub fn invalidate_caches(&self) {
        *self.report_cache.borrow_mut() = None;
        *self.system_cache.borrow_mut() = None;
        *self.gd_cache.borrow_mut() = None;
        *self.tf_cache.borrow_mut() = None;
    }

    /// Main take's report with speaker curves smoothed at `smoothing` (1/N octave), computed lazily
    /// and cached on demand so changing graph octave smoothing never rebuilds the session.
    pub fn report_at_smoothing<'a>(&'a self, smoothing: f64, cal: Option<&Calibration>) -> Cow<'a, MeasurementReport> {
        let t = self.main();
        if (t.display_smoothing - smoothing).abs() < 1e-6 {
            return Cow::Borrowed(&t.report);
        }
        let key = smoothing.to_bits();
        if let Some((k, rep)) = &*self.report_cache.borrow() {
            if *k == key {
                return Cow::Owned(rep.clone());
            }
        }
        let rep = resmooth_report(&t.data.measurement, &t.report, cal, smoothing);
        *self.report_cache.borrow_mut() = Some((key, rep.clone()));
        Cow::Owned(rep)
    }

    /// Evaluated bass [`SystemView`] with display curves smoothed at `smoothing` (1/N octave),
    /// computed lazily and cached on demand without re-running alignment or scoring.
    pub fn system_view_at_smoothing<'a>(
        &'a self,
        smoothing: f64,
        cal: Option<&Calibration>,
        crossover_mode: CrossoverFilterMode,
    ) -> Option<Cow<'a, SystemView>> {
        let ev = self.eval.as_ref()?;
        let sv = ev.assessment.system.as_ref()?;
        if (ev.display_smoothing - smoothing).abs() < 1e-6 {
            return Some(Cow::Borrowed(sv));
        }
        let key = smoothing.to_bits();
        if let Some((k, cached)) = &*self.system_cache.borrow() {
            if *k == key {
                return Some(Cow::Owned(cached.clone()));
            }
        }
        let use_points = &ev.assessment.points;
        let takes: Vec<TakeInput> =
            self.takes.iter().filter(|t| use_points.contains(&t.data.point)).map(|t| t.input(cal)).collect();
        let resmoothed = resmooth_system_view(&takes, sv, crossover_mode, smoothing);
        *self.system_cache.borrow_mut() = Some((key, resmoothed.clone()));
        Some(Cow::Owned(resmoothed))
    }

    /// Group delay of every speaker of the main take on its report grid at `smoothing`.
    pub fn group_delays(&self, smoothing: f64) -> Vec<GroupDelay> {
        let key = smoothing.to_bits();
        if let Some((k, v)) = &*self.gd_cache.borrow() {
            if *k == key {
                return v.clone();
            }
        }
        let t = self.main();
        let m = &t.data.measurement;
        let v: Vec<GroupDelay> = m
            .speakers
            .iter()
            .map(|cap| group_delay(&cap.ir, cap.peak_in_ir, m.fs, &t.report.grid, smoothing))
            .collect();
        *self.gd_cache.borrow_mut() = Some((key, v.clone()));
        v
    }

    /// Time–frequency map of speaker `index` (main take) over `range` Hz.
    pub fn time_frequency(
        &self,
        index: usize,
        key: i32,
        range: (f64, f64),
        params: (f64, f64, f64),
    ) -> TimeFrequencyMap {
        if let Some((k, map)) = &*self.tf_cache.borrow() {
            if *k == (index, key) {
                return map.clone();
            }
        }
        let m = &self.main().data.measurement;
        let Some(cap) = m.speakers.get(index) else { return TimeFrequencyMap::default() };
        let freqs = log_grid(range.0, range.1, 220);
        let map = time_frequency_map(&cap.ir, cap.peak_in_ir, m.fs, &freqs, params.0, params.1, 200, params.2);
        *self.tf_cache.borrow_mut() = Some(((index, key), map.clone()));
        map
    }
}

/// Link a new take to what it should be compared with, and carry distances through the anchor.
pub fn link_take(new: &mut Take, prev: Option<&Take>, cal: Option<&Calibration>, opts: &Options) {
    let Some(prev) = prev else { return };
    if prev.data.point != new.data.point {
        return;
    }
    let declared: Vec<usize> = match (&new.data.moved, new.data.kind) {
        (_, TakeKind::Repeat) => Vec::new(),
        (Some(m), _) => m.clone(),
        // Not said: expect nothing, detect everything.
        (None, _) => new.data.measurement.speakers.iter().map(|s| s.channel).collect(),
    };
    let c = opts.speed_of_sound();
    let combined_sub =
        new.data.stereo_sub == StereoSubKind::Combined || prev.data.stereo_sub == StereoSubKind::Combined;
    let l = if combined_sub {
        link_with_min_hz(&prev.data.measurement, cal, &new.data.measurement, cal, &declared, &new.subs(), c, 250.0)
    } else {
        link(&prev.data.measurement, cal, &new.data.measurement, cal, &declared, &new.subs(), c)
    };
    if new.data.ref_distance_m.is_none() && !prev.distances.is_empty() {
        if let Some(d) = propagate_distances(&prev.distances, &l, &new.data.measurement, c) {
            new.distances = d;
        }
    }
    new.link = Some(l);
}

/// Mirror-pair geometry for the image score.
fn stereo_angle(take: &Take) -> Option<f64> {
    let g = take.data.geometry.as_ref()?;
    let ch = |r: Role| take.report.speakers.iter().find(|s| s.role == r).map(|s| s.channel);
    g.stereo_angle_deg(ch(Role::Left)?, ch(Role::Right)?)
}

/// Session-wide ranking state.
#[derive(Clone, Debug, Default)]
pub struct Ranking {
    /// σ of one take's score (pooled evidence + prior), points.
    pub sigma_take: f64,
    /// Noise observations behind it (degrees of freedom).
    pub evidence: f64,
    /// Ranked active positions, with indices mapped back to `positions` index space.
    pub ranked: Option<Ranked>,
}

/// Assess every position on the common mic points, estimate the noise and rank.
///
/// Hidden (stashed) positions are still assessed so their scores can be shown in the stash,
/// but only active (non-hidden) positions determine common mic points, noise evidence and
/// ranking. All indices inside [`Ranking::ranked`] refer to `positions` directly.
///
/// `version` identifies the options and calibration: a position is only re-assessed when its
/// takes, the common mic points or the version changed.
pub fn evaluate(positions: &mut [Position], cal: Option<&Calibration>, opts: &Options, version: u64) -> Ranking {
    let active_indices: Vec<usize> = positions.iter().enumerate().filter(|(_, p)| !p.hidden).map(|(i, _)| i).collect();
    let active_sets: Vec<Vec<usize>> = active_indices.iter().map(|&i| positions[i].points()).collect();
    let common = common_points(&active_sets);
    let mut samples: Vec<NoiseSample> = Vec::new();
    for p in positions.iter_mut() {
        let use_points: Vec<usize> = if p.hidden || common.is_empty() { p.points() } else { common.clone() };
        let key = (use_points.clone(), version, p.takes.len());
        if p.eval.is_none() || p.eval_key.as_ref() != Some(&key) {
            let takes: Vec<TakeInput> =
                p.takes.iter().filter(|t| use_points.contains(&t.data.point)).map(|t| t.input(cal)).collect();
            let mut ao = opts.assess_for_position(p);
            ao.stereo_angle_deg = stereo_angle(p.main());
            let assessment = assess(&takes, &ao);
            let mut rec_ao = ao.clone();
            rec_ao.auto_crossover = false;
            if let Some(eff_fc) = assessment.system.as_ref().and_then(|s| s.effective_crossover_hz) {
                rec_ao.crossover_hz = Some(eff_fc);
            }
            let crossover = recommend_crossover(&takes, &rec_ao, &DEFAULT_CANDIDATES_HZ);
            let extra_points = p.points().iter().any(|pt| !use_points.contains(pt));
            let full_assessment = if extra_points {
                let all_takes: Vec<TakeInput> = p.takes.iter().map(|t| t.input(cal)).collect();
                Some(assess(&all_takes, &ao))
            } else {
                None
            };
            p.eval = Some(Eval {
                assessment,
                full_assessment,
                crossover,
                sigma: 0.0,
                p_best: 0.0,
                verdict: sph_core::ranking::Verdict::Only,
                extra_points,
                display_smoothing: ao.display_smoothing,
            });
            p.eval_key = Some(key);
            *p.system_cache.borrow_mut() = None;
        }
        if !p.hidden {
            // Noise evidence on the Assessment::score scale:
            // 1. Within-run reference re-sweep, inflated by √K_eff to extrapolate 1 re-swept channel
            //    to full-system variance (with reduced weight so true repeats dominate when present).
            for t in &p.takes {
                if let Some((a, Some(b))) = t.single {
                    let scale = within_run_scale(&t.report);
                    let mut s = from_pair(a, b);
                    s.sigma *= scale;
                    s.weight = 1.0 / scale;
                    samples.push(s);
                }
            }
            // 2. True repeated takes at the same mic point.
            let mut per_point: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
            for t in &p.takes {
                if let Some((a, _)) = t.single {
                    per_point.entry(t.data.point).or_default().push(a);
                }
            }
            samples.extend(per_point.values().filter_map(|v| from_repeats(v)));
        }
    }
    let sigma_take = pooled_sigma(&samples);
    let evidence = samples.iter().map(|s| s.weight).sum();
    let cands: Vec<Candidate> = active_indices
        .iter()
        .map(|&i| {
            let e = positions[i].eval.as_ref().expect("assessed above");
            let pts = e.assessment.points.len().max(1);
            Candidate { score: e.assessment.score, repeats: e.assessment.takes as f64 / pts as f64, points: pts }
        })
        .collect();
    let raw_ranked = rank(&cands, sigma_take, 0x5EED_0F5C);
    let ranked = raw_ranked.map(|r| {
        let mut sigma = vec![sigma_take; positions.len()];
        let mut p_best = vec![0.0; positions.len()];
        let mut verdict = vec![sph_core::ranking::Verdict::Behind; positions.len()];
        for (k, &pos_i) in active_indices.iter().enumerate() {
            sigma[pos_i] = r.sigma[k];
            p_best[pos_i] = r.p_best[k];
            verdict[pos_i] = r.verdict[k];
        }
        Ranked {
            leader: active_indices[r.leader],
            sigma,
            p_best,
            verdict,
            tied: r.tied.into_iter().map(|k| active_indices[k]).collect(),
            lead: r.lead,
            lead_sigma: r.lead_sigma,
            suggest_repeat: r.suggest_repeat,
        }
    });
    for (i, p) in positions.iter_mut().enumerate() {
        if let Some(e) = p.eval.as_mut() {
            if let Some(r) = &ranked {
                e.sigma = r.sigma[i];
                e.p_best = r.p_best[i];
                e.verdict = r.verdict[i];
            } else {
                e.sigma = sigma_take;
                e.p_best = 0.0;
                e.verdict = sph_core::ranking::Verdict::Only;
            }
        }
    }
    Ranking { sigma_take, evidence, ranked }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
