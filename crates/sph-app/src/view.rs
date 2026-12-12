//! Everything the UI shows, derived from the state: positions, results, the bass system,
//! receiver settings, the signal-chain check and the room view.

use crate::app::{default_geometry, hide_tip, model, set_status, Shared, State, ERROR, OK, SMOOTHING};
use crate::model::{Eval, Position, Take};
use crate::plot::{self, channel_color, RoomMarker, TargetMode, View};
use crate::session::TakeKind;
use crate::settings::Settings;
use crate::{
    AppWindow, BestPick, ChipItem, CompareDeltaChip, CrossoverOption, HintItem, LegendItem, PartItem, PositionItem,
    RoomPlaceChip, SettingRow, SpeakerCard, StashedItem,
};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::assess::{bass_members, mic_pattern, ComponentKind, SystemView};
use sph_core::channels::Role;
use sph_core::crossover::CrossoverRecommendation;
use sph_core::groupdelay::{longest_ringing, ringing_decays, Ringing, TimeFrequencyMap, BASS_TF, RINGING_DROP_DB};
use sph_core::insights::{bass_grid, HintKind, SpeakerReport};
use sph_core::ranking::Verdict;
use sph_core::room::{bass_map, fit, BassMap, Ceiling, Geometry, MapRequest, Point3, PredictMember};
use sph_core::score::{EqPlan, RINGING_BAD_MS, RINGING_GOOD_MS, SW_BASS, SW_REFLECTIONS, SW_RINGING, SW_TONAL};
use sph_core::stereo_sub::{phase_deg_at_hz, StereoSubKind};
use sph_core::sum::{MemberCfg, Xover};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Change in ringing (ms) worth pointing out between positions.
const RINGING_CHANGE_MS: f64 = 15.0;

/// Time–frequency map settings for `view`: start and end (ms) and bandwidth q.
fn tf_params(view: View) -> (f64, f64, f64) {
    match view {
        View::Full => (-5.0, 120.0, 5.0),
        View::Bass => BASS_TF,
    }
}

/// "47 Hz · 228 ms" (with ">" when it had not faded by the end of the analysis).
fn ringing_text(r: &Ringing) -> String {
    format!("{:.0} Hz · {}{:.0} ms", r.freq_hz, if r.open { "> " } else { "" }, r.decay_ms)
}

fn pct(p: f64) -> String {
    if p >= 0.995 {
        ">99%".to_string()
    } else if p < 0.01 {
        "<1%".to_string()
    } else {
        format!("{:.0}%", p * 100.0)
    }
}

// ------------------------------------------------------------------------------------------
// Ranking helpers
// ------------------------------------------------------------------------------------------

/// Indices in `st.positions` of all non-hidden (active) positions.
pub fn active_indices(st: &State) -> Vec<usize> {
    st.positions.iter().enumerate().filter(|(_, p)| !p.hidden).map(|(i, _)| i).collect()
}

/// Visible row index in the active Positions list for `pos_id`, if active.
pub fn visible_index(st: &State, pos_id: usize) -> Option<usize> {
    active_indices(st).iter().position(|&i| i == pos_id)
}

/// Number of active (non-hidden) positions.
pub fn active_count(st: &State) -> usize {
    st.positions.iter().filter(|p| !p.hidden).count()
}

/// Every output channel measured in any active position, with its label, in channel order.
pub fn all_channels(st: &State) -> Vec<(usize, String)> {
    let mut map: BTreeMap<usize, String> = BTreeMap::new();
    for p in st.positions.iter().filter(|p| !p.hidden) {
        for s in &p.report().speakers {
            map.entry(s.channel).or_insert_with(|| s.label.clone());
        }
    }
    map.into_iter().collect()
}

/// Score of a position under a ranking focus (whole position or one speaker's channel).
fn focus_score(p: &Position, focus: Option<usize>) -> Option<f64> {
    match focus {
        None => p.score(),
        Some(ch) => p.speaker_score(ch),
    }
}

/// Best active position for one speaker by its own score (earliest wins ties).
fn best_by_speaker(st: &State, channel: usize) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, p) in st.positions.iter().enumerate().filter(|(_, p)| !p.hidden) {
        if let Some(s) = p.speaker_score(channel) {
            if best.is_none_or(|(_, b)| s > b + 1e-9) {
                best = Some((i, s));
            }
        }
    }
    best.map(|(i, _)| i)
}

fn count_with(st: &State, channel: usize) -> usize {
    st.positions.iter().filter(|p| !p.hidden && p.speaker(channel).is_some()).count()
}

/// The best active position in the current focus, if there is anything to compare.
pub fn best_index(st: &State) -> Option<usize> {
    match st.focus {
        None if active_count(st) >= 2 => st.ranking.ranked.as_ref().map(|r| r.leader),
        None => None,
        Some(ch) => (count_with(st, ch) >= 2).then(|| best_by_speaker(st, ch)).flatten(),
    }
}

/// The overall active leader (whole positions), if there are at least two.
pub fn leader(st: &State) -> Option<usize> {
    (active_count(st) >= 2).then(|| st.ranking.ranked.as_ref().map(|r| r.leader)).flatten()
}

fn best_for(st: &State, channel: usize) -> Option<usize> {
    (count_with(st, channel) >= 2).then(|| best_by_speaker(st, channel)).flatten()
}

pub fn prev_active(st: &State, i: usize) -> Option<usize> {
    (0..i).rev().find(|&j| !st.positions[j].hidden)
}

fn prev_with(st: &State, i: usize, channel: usize) -> Option<usize> {
    (0..i).rev().find(|&j| !st.positions[j].hidden && st.positions[j].speaker(channel).is_some())
}

/// Active positions eligible as a comparison baseline (every active position other than `selected`).
pub fn compare_dropdown_targets(st: &State) -> Vec<usize> {
    st.positions.iter().enumerate().filter(|(i, p)| !p.hidden && st.selected != Some(*i)).map(|(i, _)| i).collect()
}

/// Effective comparison baseline position `B` for the currently selected position `A`.
pub fn effective_compare(st: &State) -> Option<usize> {
    let sel = st.selected.filter(|&s| s < st.positions.len() && !st.positions[s].hidden)?;
    if let Some(c) = st.compare.filter(|&c| c < st.positions.len() && !st.positions[c].hidden && c != sel) {
        return Some(c);
    }
    if st.settings.compare_best {
        if let Some(b) = leader(st).filter(|&b| b != sel) {
            return Some(b);
        }
    }
    None
}

/// Two scores differ by more than their noise (90 % one-sided).
fn significant(a: f64, sa: f64, b: f64, sb: f64) -> bool {
    (a - b).abs() > sph_core::ranking::Z_CLEAR * (sa * sa + sb * sb).sqrt()
}

fn sigma_of(p: &Position) -> f64 {
    p.eval.as_ref().map_or(0.0, |e| e.sigma)
}

// ------------------------------------------------------------------------------------------
// Positions list
// ------------------------------------------------------------------------------------------

pub fn push_all(ui: &AppWindow, st: &State) {
    push_positions(ui, st);
    push_results(ui, st);
    push_chain(ui, st);
    push_room(ui, st);
    push_session_label(ui, st);
}

pub fn push_session_label(ui: &AppWindow, st: &State) {
    let takes: usize = st.positions.iter().map(|p| p.takes.len()).sum();
    let label = match (&st.session_path, takes) {
        (_, 0) => String::new(),
        (Some(p), _) => format!(
            "{} · {takes} take{} · saved automatically",
            p.file_name().map_or_else(String::new, |n| n.to_string_lossy().to_string()),
            if takes == 1 { "" } else { "s" }
        ),
        (None, _) => {
            format!("{takes} take{} · kept automatically, also after closing", if takes == 1 { "" } else { "s" })
        }
    };
    ui.set_session_label(label.into());
}

/// Compact chip label: "Left", "Right", or "Ch 3" for multichannel names.
pub(crate) fn short_label(s: &SpeakerReport) -> String {
    match s.role {
        Role::Other => match s.label.split_once(" · ") {
            Some((ch, _)) => ch.to_string(),
            None => s.label.clone(),
        },
        r => r.short().to_string(),
    }
}

pub fn push_positions(ui: &AppWindow, st: &State) {
    hide_tip(ui);
    let active_n = active_count(st);
    let best = best_index(st);
    let eff_cmp = effective_compare(st);
    let tied: Vec<usize> = match (st.focus, &st.ranking.ranked) {
        (None, Some(r)) if active_n >= 2 && r.tied.len() > 1 => r.tied.clone(),
        _ => Vec::new(),
    };
    let items: Vec<PositionItem> = st
        .positions
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.hidden)
        .map(|(i, p)| {
            let chips: Vec<ChipItem> = p
                .report()
                .speakers
                .iter()
                .map(|s| {
                    let now = p.speaker_score(s.channel).unwrap_or(s.score.total);
                    let prev = prev_with(st, i, s.channel);
                    let delta = prev.and_then(|j| st.positions[j].speaker_score(s.channel)).map(|v| now - v);
                    let is_best = best_for(st, s.channel) == Some(i);
                    let mut tip = format!("{}: {:.0}/100 (this speaker on its own)", s.label, now);
                    if let (Some(d), Some(j)) = (delta, prev) {
                        let what = if d >= 0.5 {
                            "better"
                        } else if d <= -0.5 {
                            "worse"
                        } else {
                            "unchanged"
                        };
                        let _ = write!(tip, ", {what} by {:.0} since {}", d.abs(), st.positions[j].name);
                    }
                    if let Some(d) = p.main().link.as_ref().and_then(|l| l.displacement_m.get(&s.channel)) {
                        if d.abs() >= 0.02 {
                            let _ = write!(
                                tip,
                                "\nMoved {:.0} cm {} the seat",
                                d.abs() * 100.0,
                                if *d < 0.0 { "closer to" } else { "farther from" }
                            );
                        }
                    }
                    if is_best {
                        let _ = write!(tip, ". Best placement found so far for {}.", s.label);
                    }
                    if let Some(n) = p.speaker_notes.get(&s.channel).filter(|n| !n.trim().is_empty()) {
                        let _ = write!(tip, "\nNote: {}", n.trim());
                    }
                    ChipItem {
                        label: short_label(s).into(),
                        color: channel_color(s.channel),
                        score: now as f32,
                        has_delta: delta.is_some(),
                        delta: delta.unwrap_or(0.0) as f32,
                        best: is_best,
                        tip: tip.into(),
                    }
                })
                .collect();
            let score = focus_score(p, st.focus);
            let delta = match st.focus {
                None => prev_active(st, i).and_then(|j| p.score().zip(st.positions[j].score()).map(|(a, b)| a - b)),
                Some(ch) => score
                    .and_then(|s| prev_with(st, i, ch).and_then(|j| st.positions[j].speaker_score(ch)).map(|v| s - v)),
            };
            let mut meta = Vec::new();
            let mut warn = false;
            if st.focus.is_none() {
                if let Some(e) = &p.eval {
                    meta.push(format!("±{:.1}", e.sigma));
                    if active_n >= 2 {
                        meta.push(format!("{} best", pct(e.p_best)));
                    }
                }
            }
            let n = p.takes.len();
            let points = p.points().len();
            if n > 1 {
                meta.push(if points > 1 { format!("{n} takes · {points} mic points") } else { format!("{n} takes") });
            }
            if p.main().link.as_ref().is_some_and(|l| l.mic_moved_suspected) {
                meta.push("mic moved?".to_string());
                warn = true;
            }
            let (card_note, note_auto) = p.card_note();
            PositionItem {
                id: i as i32,
                title: p.name.clone().into(),
                note: card_note.into(),
                note_auto,
                score: score.unwrap_or(0.0) as f32,
                has_score: score.is_some(),
                has_delta: delta.is_some(),
                delta: delta.unwrap_or(0.0) as f32,
                best: best == Some(i),
                tied: tied.contains(&i) && best != Some(i),
                is_compared: eff_cmp == Some(i),
                meta: meta.join(" · ").into(),
                meta_warn: warn,
                chips: model(chips),
            }
        })
        .collect();
    let stashed: Vec<StashedItem> = st
        .positions
        .iter()
        .enumerate()
        .filter(|(_, p)| p.hidden)
        .map(|(i, p)| {
            let sc = focus_score(p, st.focus);
            StashedItem {
                id: i as i32,
                title: p.name.clone().into(),
                note: p.card_note().0.into(),
                score: sc.unwrap_or(0.0) as f32,
                has_score: sc.is_some(),
            }
        })
        .collect();
    let chip_max = st.positions.iter().filter(|p| !p.hidden).map(|p| p.report().speakers.len()).max().unwrap_or(0);
    ui.set_chip_max(chip_max as i32);
    ui.set_positions(model(items));
    ui.set_stashed_positions(model(stashed));
    ui.set_selected_position(st.selected.and_then(|s| visible_index(st, s)).map_or(-1, |v| v as i32));
    ui.set_best_index(best.and_then(|b| visible_index(st, b)).map_or(-1, |v| v as i32));
    let mut focus: Vec<SharedString> = vec!["All speakers".into()];
    focus.extend(all_channels(st).into_iter().map(|(_, l)| SharedString::from(l)));
    ui.set_focus_options(model(focus));
}

// ------------------------------------------------------------------------------------------
// Results
// ------------------------------------------------------------------------------------------

fn clear_results(ui: &AppWindow) {
    ui.set_curves(model(Vec::new()));
    ui.set_delta_curves(model(Vec::new()));
    ui.set_delta_legend(model(Vec::new()));
    ui.set_delta_plot_caption("".into());
    ui.set_compare_active(false);
    ui.set_compare_options(model(Vec::new()));
    ui.set_compare_channels(model(Vec::new()));
    ui.set_compare_deltas(model(Vec::new()));
    ui.set_parts(model(Vec::new()));
    ui.set_speaker_cards(model(Vec::new()));
    ui.set_best_picks(model(Vec::new()));
    ui.set_general_hints(model(Vec::new()));
    ui.set_change_hints(model(Vec::new()));
    ui.set_quality_line("".into());
    ui.set_timing_notes(model(Vec::new()));
    ui.set_legend(model(Vec::new()));
    ui.set_result_title("".into());
    ui.set_current_note("".into());
    ui.set_show_heatmap(false);
    ui.set_has_system(false);
    ui.set_xover_has_rec(false);
    ui.set_xover_in_chain(false);
    ui.set_xover_rec_label("".into());
    ui.set_xover_rec_index(4);
    ui.set_xover_is_active(false);
    ui.set_xover_current_is_good(false);
    ui.set_xover_capability("".into());
    ui.set_xover_summary("".into());
    ui.set_xover_warning("".into());
    ui.set_xover_options(model(Vec::new()));
    ui.set_alignment_title("Subwoofer settings for this placement".into());
    ui.set_alignment_lines(model(Vec::new()));
    ui.set_receiver_rows(model(Vec::new()));
    ui.set_next_move_title("".into());
    ui.set_next_move_detail("".into());
    ui.set_next_move_kind(0);
    ui.set_next_move_action_label("".into());
    ui.set_next_move_action(0);
}

fn apply_plot(ui: &AppWindow, plot: plot::PlotData, caption: String) {
    ui.set_curves(model(plot.curves));
    ui.set_grid_commands(plot.grid.into());
    ui.set_x_ticks(model(plot.x_ticks));
    ui.set_y_ticks(model(plot.y_ticks));
    ui.set_legend(model(plot.legend));
    ui.set_log_f_min(plot.log_f_min);
    ui.set_log_f_max(plot.log_f_max);
    ui.set_y_top(plot.y_top);
    ui.set_y_bottom(plot.y_bottom);
    ui.set_y_unit(plot.y_unit.into());
    match plot.heatmap {
        Some(img) => {
            ui.set_heatmap(img);
            ui.set_show_heatmap(true);
        }
        None => ui.set_show_heatmap(false),
    }
    ui.set_plot_caption(caption.into());
}

fn apply_delta_plot(ui: &AppWindow, plot: plot::PlotData, caption: String) {
    ui.set_delta_curves(model(plot.curves));
    ui.set_delta_grid_commands(plot.grid.into());
    ui.set_delta_x_ticks(model(plot.x_ticks));
    ui.set_delta_y_ticks(model(plot.y_ticks));
    ui.set_delta_legend(model(plot.legend));
    ui.set_delta_log_f_min(plot.log_f_min);
    ui.set_delta_log_f_max(plot.log_f_max);
    ui.set_delta_y_top(plot.y_top);
    ui.set_delta_y_bottom(plot.y_bottom);
    ui.set_delta_y_unit(plot.y_unit.into());
    ui.set_delta_plot_caption(caption.into());
}

fn short_component_label(k: ComponentKind) -> &'static str {
    match k {
        ComponentKind::BassSmoothness => "Bass",
        ComponentKind::BassDecay => "Decay",
        ComponentKind::BassLevel => "Level",
        ComponentKind::Reflections => "Refl",
        ComponentKind::Tonal => "Tonal",
        ComponentKind::Image => "Image",
    }
}

/// If the take explicitly moved only one speaker of the front L/R mirror pair, return that
/// speaker's label so we can explain why L/R Image naturally shifted.
fn single_moved_front_main(pos: &Position) -> Option<String> {
    let moved = pos.main().data.moved.as_ref()?;
    let r = pos.report();
    let left = r.speakers.iter().find(|s| s.role == Role::Left)?;
    let right = r.speakers.iter().find(|s| s.role == Role::Right)?;
    match (moved.contains(&left.channel), moved.contains(&right.channel)) {
        (true, false) => Some(left.label.clone()),
        (false, true) => Some(right.label.clone()),
        _ => None,
    }
}

fn component_tip(kind: ComponentKind) -> String {
    match kind {
        ComponentKind::BassSmoothness => format!(
            "How even the bass is as you actually hear it: all speakers that play bass together \
             (mains + subwoofers, summed with their real timing and your crossover), over the bass \
             band, averaged over the mic points you measured and penalised when it differs from \
             seat to seat. Narrow peaks count less if you plan room EQ (it can cut them); dips \
             always count (EQ cannot fill a cancellation). ±{:.1} dB scores 100, ±{:.0} dB scores 0.",
            sph_core::score::ROUGH_GOOD_DB,
            sph_core::score::ROUGH_BAD_DB
        ),
        ComponentKind::BassDecay => format!(
            "How long the bass keeps sounding after a note stops, at the frequency that rings \
             longest (time to fade {RINGING_DROP_DB:.0} dB). Long ringing is a room mode excited \
             strongly by this placement, heard as boom or one note that hangs on. Only \
             frequencies your speakers actually play count (from just above their low-end limit). \
             {RINGING_GOOD_MS:.0} ms or shorter scores 100, {RINGING_BAD_MS:.0} ms scores 0."
        ),
        ComponentKind::BassLevel => "Whether the bass of the whole system sits where your preference curve \
            puts it (bass shelf) relative to the midrange. Placement near walls and corners adds \
            bass; this tells you whether that is welcome. A subwoofer's level can be set on the \
            amplifier, so with a sub this only counts what its trim cannot fix."
            .to_string(),
        ComponentKind::Reflections => "Sound bouncing off the desk, floor, side walls or ceiling that arrives \
            1–15 ms after the direct sound (0.7–5 kHz). Strong early reflections cause comb \
            filtering and blur the stereo image. Scored from the strongest one (−18 dB or weaker \
            = 100, −4 dB = 0) and the total early energy, averaged over the main speakers."
            .to_string(),
        ComponentKind::Tonal => "How well the response above the bass follows your preference curve \
            without narrow peaks and dips (300 Hz–12 kHz), and its overall tilt. Narrow \
            irregularities come mostly from reflections and the speakers themselves; the broad \
            balance from toe-in and the distance to the walls."
            .to_string(),
        ComponentKind::Image => "A stable, centred stereo image: both main speakers equally far away (to a \
            few cm), equally loud, sounding alike, and — if the room is drawn in the Room tab — \
            spread at a comfortable angle (about 50–70° between them, seen from the seat)."
            .to_string(),
    }
}

fn part(label: &str, value: Option<f64>, detail: String, tip: &str, weight: f64) -> PartItem {
    PartItem {
        label: label.into(),
        value: value.unwrap_or(0.0) as f32,
        available: value.is_some(),
        detail: detail.into(),
        tip: tip.into(),
        weight: (weight * 100.0) as f32,
    }
}

fn speaker_parts(s: &SpeakerReport, ringing_vs: Option<String>) -> Vec<PartItem> {
    let sc = &s.score;
    let refl_detail = s.early.map_or_else(
        || "not rated".to_string(),
        |e| {
            format!(
                "strongest {:.0} dB @ {:.1} ms ({:.2} m)",
                e.strongest_db, e.strongest_delay_ms, e.strongest_extra_m
            )
        },
    );
    let ringing_detail = match (s.ringing, ringing_vs) {
        (Some(r), Some(vs)) => format!("{} ({vs})", ringing_text(&r)),
        (Some(r), None) => ringing_text(&r),
        _ => "not rated".to_string(),
    };
    let tonal_detail = s.tonal.map_or_else(
        || if s.is_sub { "subwoofer: not rated".to_string() } else { "not rated".to_string() },
        |t| {
            format!(
                "{:.1} dB from curve · peaks/dips {:.1} dB · tilt {:+.1} dB/oct",
                t.target_rms_db, t.nbd_db, t.tilt_vs_target_db_oct
            )
        },
    );
    let band = if s.is_sub { "20–120 Hz" } else { "35–250 Hz" };
    vec![
        part(
            "Bass on its own",
            Some(sc.bass),
            format!("±{:.1} dB, {band}", s.bass_rough_db),
            &component_tip(ComponentKind::BassSmoothness),
            SW_BASS,
        ),
        part("Bass decay", sc.ringing, ringing_detail, &component_tip(ComponentKind::BassDecay), SW_RINGING),
        part("Reflections", sc.reflections, refl_detail, &component_tip(ComponentKind::Reflections), SW_REFLECTIONS),
        part("Tonal balance", sc.tonal, tonal_detail, &component_tip(ComponentKind::Tonal), SW_TONAL),
    ]
}

fn hint_kind(k: HintKind) -> i32 {
    match k {
        HintKind::Dip => 0,
        HintKind::Peak => 1,
        HintKind::Reflection => 2,
        HintKind::BassLevel => 3,
        HintKind::Noise => 4,
        HintKind::Info => 5,
    }
}

fn hint(kind: i32, text: impl Into<SharedString>) -> HintItem {
    HintItem { kind, text: text.into() }
}

/// Absolute distance of `channel` for a take: typed / carried, else relative to the reference.
fn distance_fact(t: &Take, s: &SpeakerReport, c: f64) -> String {
    let rel_cm = s.delay_ms / 1000.0 * c * 100.0;
    match (t.distances.get(&s.channel), s.is_reference) {
        (Some(d), true) => format!("{d:.2} m from mic (REF)"),
        (Some(d), false) => format!("{d:.2} m from mic ({rel_cm:+.1} cm vs REF)"),
        (None, true) => "Timing reference".to_string(),
        (None, false) => format!("{rel_cm:+.1} cm vs REF ({:+.2} ms)", s.delay_ms),
    }
}

pub fn push_results(ui: &AppWindow, st: &State) {
    hide_tip(ui);
    let Some(sel) = st.selected.filter(|&s| s < st.positions.len() && !st.positions[s].hidden) else {
        clear_results(ui);
        return;
    };
    let active_n = active_count(st);
    let pos = &st.positions[sel];
    let main = pos.main();
    let r = &main.report;
    let opts = st.options();
    let c = opts.speed_of_sound();
    let lead = leader(st);
    let view = View::from_index(ui.get_view_index());
    let smoothing = SMOOTHING[ui.get_smoothing_index().clamp(0, 3) as usize];
    let calibrated = if st.calibration.is_some() { "calibrated" } else { "uncalibrated" };
    let target = opts.report.target;
    let eval = pos.eval.as_ref();
    let system = eval.and_then(|e| e.assessment.system.as_ref());

    ui.set_tf_speakers(model(r.speakers.iter().map(|s| SharedString::from(s.label.as_str())).collect()));
    let tf_index = (ui.get_tf_speaker().max(0) as usize).min(r.speakers.len().saturating_sub(1));
    ui.set_tf_speaker(tf_index as i32);

    // ---- Comparison dropdown & summary strip ----
    let cmp_targets = compare_dropdown_targets(st);
    let mut cmp_opts: Vec<SharedString> = vec!["Compare: Off".into()];
    if !cmp_targets.is_empty() {
        let best_lbl = match lead {
            Some(b) if b != sel => format!("Compare: Best ({})", st.positions[b].name),
            _ => "Compare: Best".to_string(),
        };
        cmp_opts.push(best_lbl.into());
        for &idx in &cmp_targets {
            cmp_opts.push(format!("vs {}", st.positions[idx].name).into());
        }
    }
    let cmp_dropdown_idx = match st.compare {
        Some(c_idx) => cmp_targets.iter().position(|&t| t == c_idx).map_or(0, |k| (k + 2) as i32),
        None if st.settings.compare_best && !cmp_targets.is_empty() => 1,
        None => 0,
    };
    ui.set_compare_options(model(cmp_opts));
    ui.set_compare_index(cmp_dropdown_idx);

    let compare_idx = effective_compare(st);
    ui.set_compare_active(compare_idx.is_some());

    // Channel filter for Response comparison (0 = All ch, 1.. = individual speaker).
    let mut cmp_ch_labels: Vec<SharedString> = vec!["All ch".into()];
    cmp_ch_labels.extend(r.speakers.iter().map(|s| SharedString::from(short_label(s))));
    let cmp_ch_idx = (ui.get_compare_channel().max(0) as usize).min(r.speakers.len());
    ui.set_compare_channels(model(cmp_ch_labels));
    ui.set_compare_channel(cmp_ch_idx as i32);
    let channel_filter = (compare_idx.is_some() && cmp_ch_idx > 0).then(|| r.speakers[cmp_ch_idx - 1].channel);

    if let Some(b_idx) = compare_idx {
        let cmp_pos = &st.positions[b_idx];
        let sa = pos.score().unwrap_or(0.0);
        let sb = cmp_pos.score().unwrap_or(0.0);
        ui.set_compare_a_title(format!("{} ({:.0})", pos.name, sa).into());
        ui.set_compare_b_title(format!("{} ({:.0})", cmp_pos.name, sb).into());
        ui.set_compare_score_delta((sa - sb) as f32);
        let mut dchips = Vec::new();
        if let (Some(ea), Some(eb)) = (pos.eval.as_ref(), cmp_pos.eval.as_ref()) {
            for ca in &ea.assessment.components {
                if let (Some(va), Some(vb)) = (ca.value, eb.assessment.component(ca.kind).and_then(|c| c.value)) {
                    let diff = (va - vb) * 100.0;
                    if diff.abs() >= 0.5 {
                        dchips.push(CompareDeltaChip {
                            label: short_component_label(ca.kind).into(),
                            delta: diff as f32,
                            tip: format!(
                                "{}: {:.0} in {} vs {:.0} in {} ({:+.0} pts)",
                                ca.kind.label(),
                                va * 100.0,
                                pos.name,
                                vb * 100.0,
                                cmp_pos.name,
                                diff
                            )
                            .into(),
                        });
                    }
                }
            }
        }
        ui.set_compare_deltas(model(dchips));
    } else {
        ui.set_compare_a_title("".into());
        ui.set_compare_b_title("".into());
        ui.set_compare_score_delta(0.0);
        ui.set_compare_deltas(model(Vec::new()));
    }

    // ---- Graph ----
    let mut timing_notes: Vec<SharedString> = Vec::new();
    let mode = TargetMode::from_index(ui.get_target_mode());
    match ui.get_graph_tab() {
        1 => match system {
            Some(sv) => {
                let cmp = compare_idx.and_then(|b| {
                    let p = &st.positions[b];
                    p.eval.as_ref()?.assessment.system.as_ref().map(|s| (s, p.name.as_str()))
                });
                let (mains, subs) = bass_members(r);
                let active_fc = if main.data.stereo_sub == StereoSubKind::Separated {
                    main.data.stereo_sub_crossover_hz
                } else {
                    (!mains.is_empty() && !subs.is_empty()).then_some(opts.assess.crossover_hz).flatten()
                };
                let plot = plot::build_system(sv, cmp, Some((target, mode)), active_fc);
                let pts = eval.map_or(1, |e| e.assessment.points.len());
                let area = if pts > 1 { format!(" · average of {pts} mic points") } else { String::new() };
                apply_plot(ui, plot, format!("dB · 1/{smoothing:.0} octave · {calibrated}{area}"));
                if let Some((cmp_sv, cmp_name)) = cmp {
                    let (dplot, dnotes) = plot::build_system_delta(sv, &pos.name, cmp_sv, cmp_name);
                    apply_delta_plot(ui, dplot, format!("Δ dB ({} − {})", pos.name, cmp_name));
                    for n in dnotes {
                        timing_notes.push(n.into());
                    }
                }
                if let Some(a) = &sv.alignment {
                    timing_notes.push(
                        format!(
                            "Orange: the subwoofer as measured. Blue: with the suggested settings (crossover band ±{:.1} → ±{:.1} dB).",
                            a.rms_before_db, a.rms_after_db
                        )
                        .into(),
                    );
                }
            }
            None => {
                ui.set_curves(model(Vec::new()));
                ui.set_delta_curves(model(Vec::new()));
                ui.set_legend(model(Vec::new()));
                ui.set_show_heatmap(false);
                ui.set_plot_caption("".into());
                timing_notes.push("No bass system to show.".into());
            }
        },
        2 => {
            let (f0, f1) = view.range();
            let map = pos.time_frequency(tf_index, ui.get_view_index(), (f0, f1), tf_params(view));
            let gds = ui.get_tf_gd_line().then(|| pos.group_delays(smoothing));
            let gd = gds.as_ref().and_then(|g| g.get(tf_index)).map(|g| (r.grid.as_slice(), g.total_ms.as_slice()));
            let plot = plot::build_time_frequency(&map, ui.get_tf_normalize(), gd, view);
            let label = r.speakers.get(tf_index).map_or("", |s| s.label.as_str());
            apply_plot(
                ui,
                plot,
                format!(
                    "{label}: energy over time (ms) and frequency · wavelet-like, {:.0} dB range",
                    plot::TF_RANGE_DB
                ),
            );
            timing_notes = ringing_notes(&map, label, tf_params(view).2);
        }
        3 => {
            // The room view is an image; the plot stays empty.
            ui.set_show_heatmap(false);
        }
        _ => {
            let compare = compare_idx.map(|b| (st.positions[b].report(), st.positions[b].name.as_str()));
            let plot = plot::build_response(r, compare, view, Some((target, mode)), channel_filter);
            apply_plot(ui, plot, format!("dB (relative) · 1/{smoothing:.0} octave · {calibrated}"));
            if let Some((cmp_rep, cmp_name)) = compare {
                let (dplot, dnotes) = plot::build_response_delta(r, &pos.name, cmp_rep, cmp_name, view, channel_filter);
                apply_delta_plot(ui, dplot, format!("Δ dB ({} − {})", pos.name, cmp_name));
                if !dnotes.is_empty() {
                    timing_notes.push(format!("Δ ({} − {}): {}", pos.name, cmp_name, dnotes.join("  |  ")).into());
                }
            }
        }
    }
    ui.set_timing_notes(model(timing_notes));

    // ---- Hero ----
    let is_best = lead == Some(sel);
    let tied = st.ranking.ranked.as_ref().is_some_and(|r| r.tied.len() > 1 && r.tied.contains(&sel));
    ui.set_result_title(pos.name.clone().into());
    ui.set_current_note(pos.note.clone().into());
    ui.set_is_best(is_best);
    ui.set_is_tied(tied && active_n > 1);
    let score = pos.score().unwrap_or(0.0);
    let sigma = sigma_of(pos);
    ui.set_position_score(score as f32);
    ui.set_position_sigma(sigma as f32);
    if let Some(prev_i) = prev_active(st, sel) {
        let prev = &st.positions[prev_i];
        let ps = prev.score().unwrap_or(0.0);
        ui.set_position_has_delta(true);
        ui.set_position_delta((score - ps) as f32);
        let noise = if significant(score, sigma, ps, sigma_of(prev)) { "" } else { " · within the noise" };
        ui.set_position_delta_ref(format!("vs {} ({ps:.0}){noise}", prev.name).into());
    } else {
        ui.set_position_has_delta(false);
        ui.set_position_delta(0.0);
        ui.set_position_delta_ref(
            if active_n == 1 { "First position: move a speaker and measure again to compare" } else { "" }.into(),
        );
    }
    ui.set_position_vs_best(verdict_text(st, sel).into());
    let single_moved_main = single_moved_front_main(pos);
    let parts: Vec<PartItem> = eval
        .map(|e| {
            e.assessment
                .components
                .iter()
                .map(|cp| {
                    let mut detail = cp.detail.clone();
                    if cp.kind == ComponentKind::Image && cp.value.is_some() {
                        if let Some(who) = &single_moved_main {
                            let _ = write!(detail, " · only {who} moved");
                        }
                    }
                    part(cp.kind.label(), cp.value, detail, &component_tip(cp.kind), cp.kind.weight())
                })
                .collect()
        })
        .unwrap_or_default();
    ui.set_parts(model(parts));

    // ---- Bass system ----
    push_system(ui, st, pos, eval);

    // ---- Receiver settings ----
    let rows: Vec<SettingRow> = r
        .channel_settings
        .iter()
        .map(|cs| {
            let d = main.distances.get(&cs.channel).copied().or(cs.distance_m);
            SettingRow {
                label: cs.label.clone().into(),
                color: channel_color(cs.channel),
                distance: d.map_or_else(|| "—".to_string(), |d| format!("{d:.2} m")).into(),
                delay: format!("{:.2} ms", cs.delay_ms).into(),
                trim: format!("{:+.1} dB", cs.trim_db).into(),
            }
        })
        .collect();
    ui.set_receiver_rows(model(if rows.len() >= 2 { rows } else { Vec::new() }));
    ui.set_receiver_has_distance(main.distances.len() >= 2);

    // ---- What changed ----
    ui.set_change_hints(model(change_hints(st, sel)));

    // ---- Per-speaker cards ----
    let cards: Vec<SpeakerCard> = r
        .speakers
        .iter()
        .map(|s| {
            let now = pos.speaker_score(s.channel).unwrap_or(s.score.total);
            let prev = prev_with(st, sel, s.channel);
            let prev_score = prev.and_then(|j| st.positions[j].speaker_score(s.channel));
            let delta = prev_score.map(|v| now - v);
            let delta_ref = match (prev, prev_score) {
                (Some(j), Some(v)) => format!("vs {} ({v:.0})", st.positions[j].name),
                _ => format!("First measurement of {}", s.label),
            };
            let best = best_for(st, s.channel);
            let best_text = match best {
                Some(b) if b != sel => format!(
                    "Best {}: {} ({:.0}) · view",
                    s.label,
                    st.positions[b].name,
                    st.positions[b].speaker_score(s.channel).unwrap_or(0.0)
                ),
                _ => String::new(),
            };
            let mut facts = vec![distance_fact(main, s, c)];
            if !s.is_reference {
                facts.push(format!("level {:+.1} dB vs REF", s.level_db));
            }
            facts.push(format!("SNR {:.0} dB", s.snr_db));
            if let (Some(link), Some(j)) = (&main.link, prev) {
                if let Some(d) = link.displacement_m.get(&s.channel).filter(|d| d.abs() >= 0.02) {
                    facts.push(format!(
                        "{:.0} cm {} than in {}",
                        d.abs() * 100.0,
                        if *d < 0.0 { "closer" } else { "farther" },
                        st.positions[j].name
                    ));
                }
            }
            let ringing_vs = match (s.ringing, prev.and_then(|j| st.positions[j].speaker(s.channel)?.ringing)) {
                (Some(now), Some(before)) => {
                    let d = now.decay_ms - before.decay_ms;
                    let name = &st.positions[prev.unwrap_or(0)].name;
                    Some(if d.abs() < RINGING_CHANGE_MS {
                        format!("≈ {name}")
                    } else {
                        format!("{d:+.0} ms vs {name}")
                    })
                }
                _ => None,
            };
            SpeakerCard {
                channel: s.channel as i32,
                name: s.label.clone().into(),
                color: channel_color(s.channel),
                score: now as f32,
                has_delta: delta.is_some(),
                delta: delta.unwrap_or(0.0) as f32,
                delta_ref: delta_ref.into(),
                is_best: best == Some(sel),
                best_text: best_text.into(),
                best_index: best.map_or(-1, |b| b as i32),
                parts: model(speaker_parts(s, ringing_vs)),
                facts: facts.join("  ·  ").into(),
                hints: model(s.notes.iter().map(|h| hint(hint_kind(h.kind), h.text.clone())).collect()),
                note: pos.speaker_notes.get(&s.channel).cloned().unwrap_or_default().into(),
            }
        })
        .collect();
    ui.set_speaker_cards(model(cards));

    // ---- Best of each speaker (only when they come from different positions) ----
    let picks: Vec<(usize, String, usize)> =
        all_channels(st).into_iter().filter_map(|(ch, label)| best_for(st, ch).map(|b| (ch, label, b))).collect();
    let differ = picks.len() >= 2 && picks.iter().any(|p| p.2 != picks[0].2);
    if differ {
        let parts: Vec<String> = picks
            .iter()
            .map(|(ch, label, b)| {
                let p = &st.positions[*b];
                let note = p
                    .speaker_notes
                    .get(ch)
                    .filter(|n| !n.trim().is_empty())
                    .cloned()
                    .or_else(|| (!p.note.trim().is_empty()).then(|| p.note.trim().to_string()));
                match note {
                    Some(n) => format!("{label} as in {} (\u{201c}{n}\u{201d})", p.name),
                    None => format!("{label} as in {}", p.name),
                }
            })
            .collect();
        ui.set_combo_text(
            format!(
                "Each speaker's own score peaks in a different position: {}. Bass adds up between \
                 speakers, so a combination is only proven once measured: try it, then measure.",
                parts.join(", ")
            )
            .into(),
        );
        ui.set_best_picks(model(
            picks
                .iter()
                .map(|(ch, label, b)| BestPick {
                    label: label.clone().into(),
                    color: channel_color(*ch),
                    position: st.positions[*b].name.clone().into(),
                    index: *b as i32,
                    score: st.positions[*b].speaker_score(*ch).unwrap_or(0.0) as f32,
                })
                .collect(),
        ));
    } else {
        ui.set_best_picks(model(Vec::new()));
        ui.set_combo_text("".into());
    }

    // ---- Pairs, chain & quality ----
    let mut general: Vec<HintItem> = Vec::new();
    for t in &pos.takes {
        for w in &t.report.warnings {
            if !general.iter().any(|h| h.text.as_str() == w) {
                general.push(hint(4, w.clone()));
            }
        }
    }
    for p in &r.pairs {
        general.extend(p.notes.iter().map(|n| hint(6, n.clone())));
    }
    if let Some(who) = &single_moved_main {
        if st.settings.include_image {
            general.push(hint(
                6,
                format!(
                    "Only {who} was marked moved here, so L/R Image naturally drops until the other speaker is \
                     matched. Judge {who} on its own card/focus tab, or turn off \u{201c}Score stereo image\u{201d} \
                     under How to judge while tuning one speaker at a time."
                ),
            ));
        }
    }
    general.extend(r.chain_notes.iter().map(|n| hint(4, n.clone())));
    let mics: std::collections::BTreeSet<&str> =
        pos.takes.iter().map(|t| t.data.provenance.input_name.as_str()).filter(|n| !n.is_empty()).collect();
    if mics.len() > 1 {
        general.push(hint(
            4,
            format!(
                "The takes of this position were measured with different microphones ({}). Their results are not comparable.",
                mics.into_iter().collect::<Vec<_>>().join(", ")
            ),
        ));
    }
    if let Some(e) = eval.filter(|e| e.extra_points) {
        general.push(hint(
            5,
            format!(
                "Ranked on the mic point{} every position shares; this position's other points are shown \
                 in the System graph but do not count toward the ranking.",
                if e.assessment.points.len() == 1 { "" } else { "s" }
            ),
        ));
    }
    ui.set_general_hints(model(general));
    let mut quality = vec![format!("SNR ≥ {:.0} dB", r.min_snr_db)];
    if let Some(rep) = r.repeatability_db {
        quality.push(format!("repeatability {rep:.1} dB"));
    }
    quality.push(format!("clock drift {:+.0} ppm", r.clock_drift_ppm));
    quality.push(format!("mic peak {:.0} dBFS", r.input_peak_dbfs));
    quality.push(if st.ranking.evidence >= 1.0 {
        format!("noise of one take ±{:.1} points ({:.0} checks)", st.ranking.sigma_take, st.ranking.evidence)
    } else {
        format!("noise of one take ±{:.1} points (assumed until measured)", st.ranking.sigma_take)
    });
    let prov = &main.data.provenance;
    if !prov.input_name.is_empty() {
        quality.push(prov.input_name.clone());
    }
    if let Some(t) = prov.temperature_c {
        quality.push(format!("{t:.0} °C"));
    }
    ui.set_quality_line(quality.join("  ·  ").into());
    push_next_move(ui, st);
    crate::bass_view::refresh_with_state(ui, st);
}

/// One clear, prioritized physical next step shown right under the Hero score.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NextMove {
    pub title: String,
    pub detail: String,
    /// 0 = info/accent, 1 = good/green, 2 = warn/amber.
    pub kind: i32,
    pub action_label: String,
    /// 0 none, 1 repeat, 2 verify-area, 3 finish-stereo-tune, 4 open-room-tab, 5 rank-finalists, 6 open-planner.
    pub action: i32,
}

/// Compute the highest-value next action for the selected position.
pub fn compute_next_move(st: &State, sel: usize, graph_tab: i32) -> NextMove {
    let pos = &st.positions[sel];
    let main = pos.main();
    let r = &main.report;
    let active_n = active_count(st);
    let c = st.options().speed_of_sound();

    // 1. Mic movement invalidates comparisons — address first.
    if main.link.as_ref().is_some_and(|l| l.mic_moved_suspected) {
        return NextMove {
            title: "Keep the microphone in one spot".to_string(),
            detail: "Unmoved speakers changed since the previous measurement, so scores may not compare fairly. Put the mic back and measure again."
                .to_string(),
            kind: 2,
            action_label: String::new(),
            action: 0,
        };
    }

    // 2. Active single-speaker tune mode in simple stereo.
    if let Some((moved_ch, anchor_ch)) = st.stereo_tune_channels() {
        let moved_name = st.role(moved_ch).name();
        let anchor_name = st.role(anchor_ch).name();
        return NextMove {
            title: format!("Tuning {moved_name} — move it 15–30 cm and press Space"),
            detail: format!(
                "Fast chirp-anchored sweep (~6 s) keeps {anchor_name} fixed and ranks on {moved_name} without penalising L/R symmetry. When you find its sweet spot, finish with a full stereo sweep."
            ),
            kind: 0,
            action_label: "Finish & measure both".to_string(),
            action: 3,
        };
    }

    // 3. Multi-point finalists ready to be compared on all shared mic points.
    let multi_n = st.positions.iter().filter(|p| !p.hidden && p.points().len() > 1).count();
    let single_n = st.positions.iter().filter(|p| !p.hidden && p.points().len() == 1).count();
    if multi_n >= 2 && single_n >= 1 {
        return NextMove {
            title: format!("Compare your {multi_n} multi-point finalists"),
            detail: format!(
                "Stashes {single_n} earlier single-point position{} so your verified finalists rank across all shared listening-area points.",
                if single_n == 1 { "" } else { "s" }
            ),
            kind: 0,
            action_label: format!("Rank {multi_n} finalists"),
            action: 5,
        };
    }

    // 4. Concrete modal room-model suggestion when room geometry is entered and fit is reliable.
    let key_now = (sel, pos.takes.len(), st.room.map_index, st.version);
    if let Some(pred) = st.room.cache.as_ref().filter(|_| st.room.cache_key == Some(key_now)) {
        if let (Some(map), Some(res)) = (&pred.map, pred.fit_residual_db) {
            if res < 4.5 {
                if let Some(s) = map.suggestion {
                    let lbl = map_targets(st)
                        .get(st.room.map_index.max(0) as usize)
                        .map(|(_, _, l)| l.clone())
                        .unwrap_or_else(|| "speakers".to_string());
                    let (action_label, action) =
                        if graph_tab != 3 { ("View Room Map".to_string(), 4) } else { (String::new(), 0) };
                    return NextMove {
                        title: format!("Try moving {lbl}: {}", format_move_units(s.dx_m, s.dy_m)),
                        detail: format!(
                            "Room model predicts bass smoothness ±{:.1} dB → ±{:.1} dB (fit ±{res:.1} dB). Measure to confirm.",
                            map.current_db, s.predicted_db
                        ),
                        kind: 0,
                        action_label,
                        action,
                    };
                }
            }
        }
    }

    // 5. Close tie among finalists (≥ 3 positions): repeat the leader to separate noise.
    if active_n >= 3 {
        if let Some(rk) = &st.ranking.ranked {
            if rk.leader == sel && rk.suggest_repeat && rk.tied.len() > 1 {
                let others: Vec<&str> =
                    rk.tied.iter().filter(|&&i| i != sel).map(|&i| st.positions[i].name.as_str()).collect();
                return NextMove {
                    title: format!("Close race — repeat {} to break the tie", pos.name),
                    detail: format!(
                        "Statistically tied with {} within measurement noise. One repeat shrinks the error bar and proves whether the gain is real.",
                        others.join(", ")
                    ),
                    kind: 0,
                    action_label: format!("Repeat {}", pos.name),
                    action: 1,
                };
            }
        }
    }

    // 6. Simple stereo physical distance nudge when L and R are noticeably asymmetric (≥ 3 cm).
    if st.is_simple_stereo() {
        if let Some(pair) = r.front_pair() {
            if pair.distance_diff_cm.abs() >= 3.0 {
                let d_str = sph_core::units::short(pair.distance_diff_cm.abs() / 100.0);
                let (farther, nearer) = if pair.distance_diff_cm > 0.0 { ("Right", "Left") } else { ("Left", "Right") };
                return NextMove {
                    title: format!("Nudge {farther} {d_str} closer to match {nearer}"),
                    detail: format!(
                        "{farther} arrives {d_str} later than {nearer} at the seat. Matching their distance sharpens center imaging and coherent bass."
                    ),
                    kind: 0,
                    action_label: String::new(),
                    action: 0,
                };
            }
        }
    }

    // 7. Biggest acoustic bottleneck from the measurement itself.
    let worst_dip = r
        .speakers
        .iter()
        .filter(|s| !s.is_sub)
        .filter_map(|s| s.dip.filter(|d| d.level_db <= -6.0 && (55.0..=250.0).contains(&d.freq_hz)))
        .min_by(|a, b| a.level_db.total_cmp(&b.level_db));
    let room_entered = current_geometry(st).is_some();
    if let Some(dip) = worst_dip {
        let d_wall = sph_core::units::short(c / (4.0 * dip.freq_hz));
        let (action_label, action) =
            if !room_entered { ("Plan in Room Planner".to_string(), 6) } else { (String::new(), 0) };
        return NextMove {
            title: format!("Move speakers to smooth the {:.0} dB dip at {:.0} Hz", dip.level_db, dip.freq_hz),
            detail: format!(
                "Quarter-wave boundary bounce (~{d_wall} from a wall or floor). Pull both speakers 20–30 cm closer to or farther from the front wall and measure again."
            ),
            kind: 0,
            action_label,
            action,
        };
    }

    let worst_refl = r
        .speakers
        .iter()
        .filter(|s| !s.is_sub)
        .filter_map(|s| s.early.filter(|e| e.strongest_db >= -8.0))
        .max_by(|a, b| a.strongest_db.total_cmp(&b.strongest_db));
    if let Some(e) = worst_refl {
        let extra = sph_core::units::len(e.strongest_extra_m);
        return NextMove {
            title: format!("Weaken the {:.0} dB early reflection ({:.1} ms)", e.strongest_db, e.strongest_delay_ms),
            detail: format!(
                "A nearby surface ({extra} longer path: side wall, desk, or floor) is smearing clarity. Try slightly more toe-in or pulling away from the side wall."
            ),
            kind: 0,
            action_label: String::new(),
            action: 0,
        };
    }

    let eq_plan = st.options().assess.eq_plan;
    if eq_plan == EqPlan::None {
        let worst_peak = r
            .speakers
            .iter()
            .filter(|s| !s.is_sub)
            .filter_map(|s| s.peak.filter(|p| p.level_db >= 6.0 && p.freq_hz <= 200.0))
            .max_by(|a, b| a.level_db.total_cmp(&b.level_db));
        if let Some(pk) = worst_peak {
            return NextMove {
                title: format!("Step off the +{:.0} dB bass peak at {:.0} Hz", pk.level_db, pk.freq_hz),
                detail: "Room standing-wave resonance. Move the speakers or listening seat 20–30 cm forward or back to reduce boom."
                    .to_string(),
                kind: 0,
                action_label: String::new(),
                action: 0,
            };
        }
    }

    if active_n == 1 {
        let (action_label, action) =
            if !room_entered { ("Draw room for bass map".to_string(), 6) } else { (String::new(), 0) };
        return NextMove {
            title: "Move your speakers 20–30 cm and press Space".to_string(),
            detail: "Try pulling both speakers out from the front wall (or widening/toeing in), then measure Position 2 to compare."
                .to_string(),
            kind: 0,
            action_label,
            action,
        };
    }

    if leader(st) == Some(sel) && pos.points().len() == 1 {
        return NextMove {
            title: format!("{} is leading — verify across 3 mic points", pos.name),
            detail: "Bass varies within a few centimetres. A quick 3-point check confirms this spot stays balanced across your listening seat."
                .to_string(),
            kind: 1,
            action_label: "Verify 3 pts".to_string(),
            action: 2,
        };
    }

    NextMove {
        title: "Looking balanced — fine-tune toe-in or compare placements".to_string(),
        detail:
            "Small 5–10° toe-in changes refine treble balance and side-wall reflections without disturbing your bass."
                .to_string(),
        kind: 1,
        action_label: String::new(),
        action: 0,
    }
}

/// Update the "What to try next" card properties on the UI.
pub fn push_next_move(ui: &AppWindow, st: &State) {
    let Some(sel) = st.selected.filter(|&s| s < st.positions.len() && !st.positions[s].hidden) else {
        ui.set_next_move_title("".into());
        ui.set_next_move_detail("".into());
        ui.set_next_move_kind(0);
        ui.set_next_move_action_label("".into());
        ui.set_next_move_action(0);
        return;
    };
    let nm = compute_next_move(st, sel, ui.get_graph_tab());
    ui.set_next_move_title(nm.title.into());
    ui.set_next_move_detail(nm.detail.into());
    ui.set_next_move_kind(nm.kind);
    ui.set_next_move_action_label(nm.action_label.into());
    ui.set_next_move_action(nm.action);
}

/// The headline sentence about where this position stands, with its uncertainty.
fn verdict_text(st: &State, sel: usize) -> String {
    let n = active_count(st);
    let Some(r) = st.ranking.ranked.as_ref() else { return String::new() };
    if n < 2 {
        return String::new();
    }
    let pos = &st.positions[sel];
    let lp = &st.positions[r.leader];
    let ls = lp.score().unwrap_or(0.0);
    match pos.eval.as_ref().map(|e| e.verdict) {
        Some(Verdict::ClearBest) => format!(
            "Best of {n}: {:.1} ± {:.1} points ahead of the next, more than the noise ({} likely best).",
            r.lead,
            r.lead_sigma,
            pct(r.p_best[sel])
        ),
        Some(Verdict::Tied) if sel == r.leader => {
            let others: Vec<&str> =
                r.tied.iter().filter(|&&i| i != sel).map(|&i| st.positions[i].name.as_str()).collect();
            let mut s = format!(
                "Tied with {} within the measurement noise ({} likely best).",
                others.join(", "),
                pct(r.p_best[sel])
            );
            if r.suggest_repeat {
                if n <= 2 {
                    s.push_str(" Try a bigger move (20–30 cm), or Repeat once picking a winner.");
                } else {
                    s.push_str(" Repeat it to separate them.");
                }
            }
            s
        }
        Some(Verdict::Tied) => format!(
            "Tied with {} ({ls:.0}) within the measurement noise ({} likely best). Either placement works.",
            lp.name,
            pct(r.p_best[sel])
        ),
        Some(Verdict::Behind) => format!(
            "{} leads with {ls:.0}, {:.0} points ahead, more than the noise.",
            lp.name,
            ls - pos.score().unwrap_or(0.0)
        ),
        _ => String::new(),
    }
}

/// What changed since the placement this one is compared with.
fn change_hints(st: &State, sel: usize) -> Vec<HintItem> {
    let pos = &st.positions[sel];
    let main = pos.main();
    let mut out = Vec::new();
    let Some(link) = &main.link else { return out };
    let label = |ch: usize| {
        main.report
            .speakers
            .iter()
            .find(|s| s.channel == ch)
            .map_or_else(|| format!("Ch {}", ch + 1), |s| s.label.clone())
    };
    let prev_name = (0..sel)
        .rev()
        .find(|&j| !st.positions[j].hidden && st.positions[j].points().contains(&main.data.point))
        .map_or_else(|| "the previous position".to_string(), |j| st.positions[j].name.clone());
    if link.mic_moved_suspected {
        out.push(hint(
            4,
            format!(
                "The speakers you did not move all sound different from {prev_name}: the microphone probably \
                 moved. Keep it in the same spot so positions compare fairly."
            ),
        ));
    }
    for ch in &link.changed_unexpectedly {
        out.push(hint(4, format!("{} changed since {prev_name} although it was not marked as moved.", label(*ch))));
    }
    for ch in &link.unchanged_unexpectedly {
        out.push(hint(5, format!("{} was marked as moved but measures the same as in {prev_name}.", label(*ch))));
    }
    if let Some(a) = link.anchor {
        let moved: Vec<String> = link
            .displacement_m
            .iter()
            .filter(|(ch, d)| **ch != a && d.abs() >= 0.02)
            .map(|(ch, d)| {
                format!("{} {:.0} cm {}", label(*ch), d.abs() * 100.0, if *d < 0.0 { "closer" } else { "farther" })
            })
            .collect();
        if !moved.is_empty() {
            out.push(hint(
                5,
                format!(
                    "Since {prev_name}: {} (distance to the seat, measured against {}, which stayed put).",
                    moved.join(", "),
                    label(a)
                ),
            ));
        } else if main.data.stereo_sub == StereoSubKind::Combined
            && main.data.moved.as_ref().is_some_and(|m| m.iter().any(|&ch| main.report.speaker(ch).is_none()))
        {
            out.push(hint(5, format!("Since {prev_name}: Subwoofer moved (main speakers stayed put).")));
        }
    }
    out
}

fn push_system(ui: &AppWindow, st: &State, pos: &Position, eval: Option<&Eval>) {
    let Some(sv) = eval.and_then(|e| e.assessment.system.as_ref()) else {
        ui.set_has_system(false);
        ui.set_xover_has_rec(false);
        ui.set_xover_in_chain(false);
        ui.set_xover_options(model(Vec::new()));
        return;
    };
    ui.set_has_system(true);
    ui.set_system_title(sv.label.clone().into());
    let mut lines = vec![format!(
        "Smoothness ±{:.1} dB ({:.0}–{:.0} Hz) · reaches {:.0} Hz (−6 dB)",
        sv.roughness_db, sv.band.0, sv.band.1, sv.extension_hz
    )];
    if let Some(cdb) = sv.consistency_db {
        lines.push(format!("Seat-to-seat difference ±{cdb:.1} dB across the listening area"));
    } else if let Some(full) = eval.and_then(|e| e.full_assessment.as_ref()) {
        let pts = full.points.len();
        let spread = full
            .system
            .as_ref()
            .and_then(|s| s.consistency_db)
            .map(|c| format!(" · seat-to-seat ±{c:.1} dB"))
            .unwrap_or_default();
        lines.push(format!(
            "Full {pts}-point area: score {:.0}{spread} (ranked on seat point so all positions compare fairly)",
            full.score
        ));
    }
    if let Some(l) = sv.level_vs_target_db {
        lines.push(format!("Bass level {l:+.1} dB vs your curve"));
    }
    if let Some(r) = &sv.ringing {
        lines.push(format!("Longest ringing {}", ringing_text(r)));
    }
    ui.set_system_lines(model(lines.into_iter().map(SharedString::from).collect()));
    ui.set_system_hints(model(sv.notes.iter().map(|n| hint(5, n.clone())).collect()));

    let c = st.options().speed_of_sound();
    let (mains, subs) = bass_members(pos.report());
    let has_mains_and_sub = !mains.is_empty() && !subs.is_empty();
    let is_separated_21 = pos.main().data.stereo_sub == StereoSubKind::Separated;
    let hw_fc = pos.main().data.stereo_sub_crossover_hz.unwrap_or(80.0);
    let active_fc = if is_separated_21 { None } else { st.settings.crossover_hz() };

    // Recommended crossover card (when both mains and subwoofer are present).
    if !has_mains_and_sub {
        ui.set_xover_has_rec(false);
        ui.set_xover_in_chain(false);
        ui.set_xover_options(model(Vec::new()));
    } else if is_separated_21 {
        ui.set_xover_has_rec(false);
        ui.set_xover_in_chain(true);
        ui.set_xover_in_chain_text(
            format!(
                "Hardware crossover (~{hw_fc:.0} Hz) is built into your stereo 2.1 chain — adjust the \
                 subwoofer's own crossover knob and compare positions to test different frequencies."
            )
            .into(),
        );
        ui.set_xover_options(model(Vec::new()));
    } else if active_fc.is_none() {
        ui.set_xover_has_rec(false);
        ui.set_xover_in_chain(true);
        ui.set_xover_in_chain_text(
            "Crossover recommendation is paused while “In the chain” is selected. Measure full-range and \
             pick a crossover frequency under Setup → Crossover to compare 50–120 Hz."
                .into(),
        );
        ui.set_xover_options(model(Vec::new()));
    } else if let Some(rec) = eval.and_then(|e| e.crossover.as_ref()) {
        push_crossover_rec(ui, pos, rec, c);
    } else {
        ui.set_xover_has_rec(false);
        ui.set_xover_in_chain(false);
        ui.set_xover_options(model(Vec::new()));
    }

    // Subwoofer settings: receiver distance for discrete subs, phase/move/gain for stereo 2.1.
    let label = |ch: usize| pos.speaker(ch).map_or_else(|| format!("Ch {}", ch + 1), |s| s.label.clone());
    let align_title = if is_separated_21 {
        format!("Subwoofer settings for this placement (stereo 2.1, ~{hw_fc:.0} Hz hardware crossover)")
    } else {
        match active_fc {
            Some(fc) if has_mains_and_sub => format!("Subwoofer settings for this placement (at {fc:.0} Hz crossover)"),
            _ => "Subwoofer settings for this placement".to_string(),
        }
    };
    ui.set_alignment_title(align_title.into());
    let mut align = Vec::new();
    if let Some(a) = &sv.alignment {
        for s in &a.subs {
            let mut parts = Vec::new();
            if s.delay_ms.abs() >= 0.25 {
                let m = s.delay_ms.abs() * c / 1000.0;
                if is_separated_21 {
                    let deg = phase_deg_at_hz(s.delay_ms, hw_fc);
                    parts.push(format!(
                        "timing {:+.2} ms (phase dial ~{:+.0}° at {:.0} Hz, or move sub {:.2} m {})",
                        s.delay_ms,
                        deg,
                        hw_fc,
                        m,
                        if s.delay_ms > 0.0 { "farther" } else { "closer" }
                    ));
                } else {
                    parts.push(format!(
                        "delay {:+.2} ms (on a receiver: set its distance {:.2} m {})",
                        s.delay_ms,
                        m,
                        if s.delay_ms > 0.0 { "shorter" } else { "longer" }
                    ));
                }
            }
            if s.invert {
                parts.push(if is_separated_21 {
                    "flip phase switch (180°)".to_string()
                } else {
                    "polarity inverted (180°)".to_string()
                });
            }
            if s.gain_db.abs() >= 0.5 {
                parts.push(if is_separated_21 {
                    format!("sub volume {:+.1} dB", s.gain_db)
                } else {
                    format!("level {:+.1} dB", s.gain_db)
                });
            }
            if parts.is_empty() {
                align.push(format!("{}: already right as it is.", label(s.channel)));
            } else {
                align.push(format!("{}: {}.", label(s.channel), parts.join(", ")));
            }
        }
        align.push(format!(
            "Crossover region ±{:.1} → ±{:.1} dB · summation {:+.1} → {:+.1} dB (0 = adding like independent sources).",
            a.rms_before_db, a.rms_after_db, a.efficiency_before_db, a.efficiency_after_db
        ));
    }
    ui.set_alignment_lines(model(align.into_iter().map(SharedString::from).collect()));
}

fn push_crossover_rec(ui: &AppWindow, pos: &Position, rec: &CrossoverRecommendation, c: f64) {
    ui.set_xover_has_rec(true);
    ui.set_xover_in_chain(false);
    ui.set_xover_rec_label(format!("{:.0} Hz", rec.recommended_hz).into());
    ui.set_xover_rec_index(Settings::index_for_crossover_hz(rec.recommended_hz).unwrap_or(4));
    ui.set_xover_is_active(rec.current_index == Some(rec.recommended_index));
    ui.set_xover_current_is_good(rec.current_is_good);
    ui.set_xover_capability(rec.capability_line.clone().into());
    ui.set_xover_summary(rec.summary.clone().into());
    ui.set_xover_warning(rec.warning.clone().unwrap_or_default().into());

    let opts: Vec<CrossoverOption> = rec
        .candidates
        .iter()
        .enumerate()
        .map(|(idx, cand)| {
            let is_rec = idx == rec.recommended_index;
            let is_active = rec.current_index == Some(idx);
            let has_caution = !cand.cautions.is_empty();
            let (tag, tag_kind) = if is_rec {
                ("Best".to_string(), 1)
            } else if let Some(first) = cand.cautions.first() {
                (first.short_label().to_string(), 3)
            } else if is_active {
                ("Active".to_string(), 2)
            } else {
                (String::new(), 0)
            };

            let mut tip = format!("{:.0} Hz (LR24)", cand.freq_hz);
            if is_rec && is_active {
                tip.push_str(" · Recommended & active");
            } else if is_rec {
                tip.push_str(" · Recommended");
            } else if is_active {
                tip.push_str(" · Currently active");
            }
            let _ = write!(
                tip,
                "\nPlacement score: {:.0} · Bass smoothness: ±{:.1} dB",
                cand.assess_score, cand.roughness_db
            );
            if let Some(cdb) = cand.consistency_db {
                let _ = write!(tip, " · Seat spread: ±{cdb:.1} dB");
            }
            if let Some(r_ms) = cand.ringing_ms {
                let _ = write!(tip, "\nBass decay: {r_ms:.0} ms");
            }
            if let Some(al) = &cand.alignment {
                for s in &al.subs {
                    let sub_name =
                        pos.speaker(s.channel).map_or_else(|| format!("Ch {}", s.channel + 1), |sp| sp.label.clone());
                    let m = s.delay_ms.abs() * c / 1000.0;
                    let dir = if s.delay_ms > 0.0 { "shorter" } else { "longer" };
                    let pol = if s.invert { ", inverted" } else { "" };
                    let _ =
                        write!(tip, "\n{sub_name}: {:+.2} ms ({m:.2} m {dir}){pol}, {:+.1} dB", s.delay_ms, s.gain_db);
                }
                let _ = write!(tip, "\nCrossover summation: {:+.1} dB", al.efficiency_after_db);
            }
            if let Some(detail) = &cand.caution_detail {
                let _ = write!(tip, "\nCaution: {detail}.");
            }
            if is_active {
                tip.push_str("\nCurrently applied.");
            } else {
                let _ = write!(tip, "\nClick to switch to {:.0} Hz.", cand.freq_hz);
            }

            CrossoverOption {
                freq_label: format!("{:.0} Hz", cand.freq_hz).into(),
                rough_label: format!("±{:.1} dB", cand.roughness_db).into(),
                score: cand.assess_score as f32,
                tag: tag.into(),
                tag_kind,
                is_active,
                is_recommended: is_rec,
                has_caution,
                settings_index: Settings::index_for_crossover_hz(cand.freq_hz).unwrap_or(4),
                tip: tip.into(),
            }
        })
        .collect();
    ui.set_xover_options(model(opts));
}

/// The frequencies that ring longest in a time–frequency map made with bandwidth `q`.
fn ringing_notes(map: &TimeFrequencyMap, label: &str, q: f64) -> Vec<SharedString> {
    let picked = longest_ringing(&ringing_decays(map, q), 3);
    if picked.is_empty() {
        return Vec::new();
    }
    let list: Vec<String> = picked
        .iter()
        .map(|r| format!("{:.0} Hz ({}{:.0} ms)", r.freq_hz, if r.open { "> " } else { "" }, r.decay_ms))
        .collect();
    vec![format!("{label}: longest ringing (time to fade {RINGING_DROP_DB:.0} dB): {}.", list.join(", ")).into()]
}

/// One line for the status bar after a measurement.
pub fn measurement_summary(st: &State, idx: usize, kind: &str, before_best: Option<usize>) -> String {
    let p = &st.positions[idx];
    let score = p.score().unwrap_or(0.0);
    let sigma = sigma_of(p);
    let mut s = match kind {
        "repeat" => {
            let last = p.takes.last().and_then(|t| t.single).map(|(a, _)| a);
            let first = p.takes.iter().find(|t| t.data.point == p.takes.last().map_or(0, |l| l.data.point));
            let diff = match (last, first.and_then(|t| t.single).map(|(a, _)| a)) {
                (Some(a), Some(b)) => format!(" This take differed from the first by {:.1} points.", (a - b).abs()),
                _ => String::new(),
            };
            format!("{} measured again: now {score:.1} ± {sigma:.1} ({} takes).{diff}", p.name, p.takes.len())
        }
        "point" => {
            let t = p.takes.last();
            let label = t
                .map(|t| t.data.point)
                .and_then(|pt| mic_pattern(5, st.settings.mic_spacing_m()).get(pt).map(|m| m.label))
                .unwrap_or("");
            format!("Mic point {label} added to {}: {score:.0} ± {sigma:.1} over {} points.", p.name, p.points().len())
        }
        _ => {
            let mut s = format!("{}: {score:.0} ± {sigma:.1}.", p.name);
            if active_count(st) >= 2 {
                if let Some(r) = &st.ranking.ranked {
                    if r.leader == idx {
                        if r.tied.len() > 1 {
                            s.push_str(" Highest so far, but tied within the noise.");
                        } else if before_best.is_some_and(|b| b != idx) {
                            s.push_str(" New best.");
                        } else {
                            s.push_str(" Best so far.");
                        }
                    } else {
                        let l = &st.positions[r.leader];
                        let _ = write!(s, " {} is still best ({:.0}).", l.name, l.score().unwrap_or(0.0));
                    }
                }
            }
            s
        }
    };
    if p.main().link.as_ref().is_some_and(|l| l.mic_moved_suspected) && kind == "new" {
        s.push_str(" Careful: the speakers you did not move sound different — did the mic move?");
    }
    if let Some(seq) = &st.sequence {
        if let Some(pt) = seq.current() {
            let _ = write!(s, " Next: mic point {} of {} ({}).", seq.next + 1, seq.points.len(), pt.label);
        }
    } else if p.takes.last().is_some_and(|t| t.data.kind == TakeKind::Point) {
        s.push_str(" Listening area complete; put the mic back at the seat.");
    }
    s
}

// ------------------------------------------------------------------------------------------
// Signal chain check
// ------------------------------------------------------------------------------------------

pub fn push_chain(ui: &AppWindow, st: &State) {
    let Some(c) = &st.chain else {
        ui.set_chain_hints(model(Vec::new()));
        return;
    };
    let mut list: Vec<HintItem> = c.problems.iter().map(|p| hint(4, p.clone())).collect();
    let mut facts = Vec::new();
    for p in &c.probes {
        facts.push(format!(
            "{:+.0} dB step: level {:+.1} dB, bass {:+.1}, treble {:+.1}",
            p.gain_db, p.level_error_db, p.bass_tilt_db, p.treble_tilt_db
        ));
    }
    if let Some(t) = &c.thd_bass {
        facts.push(format!("THD {}{:.1}% at {:.0} Hz", if t.noise_limited { "<" } else { "" }, t.percent, t.freq_hz));
    }
    if let Some(t) = &c.thd_mid {
        facts.push(format!("{}{:.2}% at {:.0} Hz", if t.noise_limited { "<" } else { "" }, t.percent, t.freq_hz));
    }
    if c.ok {
        list.insert(
            0,
            hint(5, "Signal chain is linear: no loudness compensation, compression or AGC, low distortion."),
        );
    }
    list.push(hint(5, facts.join(" · ")));
    ui.set_chain_hints(model(list));
}

// ------------------------------------------------------------------------------------------
// Room view
// ------------------------------------------------------------------------------------------

/// The geometry the room view shows: the selected position's, else the session's latest.
pub fn current_geometry(st: &State) -> Option<Geometry> {
    st.selected
        .and_then(|s| st.positions.get(s))
        .and_then(|p| p.main().data.geometry.clone())
        .or_else(|| st.geometry.clone())
}

/// The geometry to draw: current, completed with defaults for speakers it lacks.
fn display_geometry(st: &State) -> Geometry {
    let def = default_geometry(st);
    let mut g = current_geometry(st).unwrap_or_else(|| def.clone());
    for ch in channels_to_place(st) {
        g.speakers.entry(ch).or_insert_with(|| def.speakers.get(&ch).copied().unwrap_or(Point3::new(1.0, 1.0, 1.0)));
    }
    g
}

fn channels_to_place(st: &State) -> Vec<usize> {
    match st.selected.and_then(|s| st.positions.get(s)) {
        Some(p) => p.report().speakers.iter().map(|s| s.channel).collect(),
        None => {
            let mut list = st.enabled_channels();
            if st.stereo_sub_mode() == StereoSubKind::Separated {
                let vsub = st.virtual_sub_channel();
                if !list.contains(&vsub) {
                    list.push(vsub);
                }
            }
            list
        }
    }
}

/// What a click on the room places: the seat, then every speaker.
pub fn place_targets(st: &State) -> Vec<(usize, String)> {
    let sel_pos = st.selected.and_then(|s| st.positions.get(s));
    channels_to_place(st)
        .into_iter()
        .map(|ch| {
            let label = sel_pos.and_then(|p| p.speaker(ch).map(|s| s.label.clone())).unwrap_or_else(|| {
                if ch == st.virtual_sub_channel() && st.stereo_sub_mode() == StereoSubKind::Separated {
                    "Subwoofer (2.1)".to_string()
                } else {
                    st.label(ch)
                }
            });
            (ch, label)
        })
        .collect()
}

/// What the map can move: (index of the member, mirror member, label).
pub fn map_targets(st: &State) -> Vec<(usize, Option<usize>, String)> {
    let Some(sv) = selected_system(st) else { return Vec::new() };
    let Some(p) = st.selected.and_then(|s| st.positions.get(s)) else { return Vec::new() };
    let role = |ch: usize| p.speaker(ch).map_or(Role::Other, |s| s.role);
    let name = |ch: usize| p.speaker(ch).map_or_else(|| format!("Ch {}", ch + 1), |s| s.label.clone());
    let mut out = Vec::new();
    let l = sv.channels.iter().position(|c| role(*c) == Role::Left);
    let r = sv.channels.iter().position(|c| role(*c) == Role::Right);
    if let (Some(l), Some(r)) = (l, r) {
        out.push((l, Some(r), "Left + Right, mirrored".to_string()));
    }
    for (i, ch) in sv.channels.iter().enumerate() {
        out.push((i, None, name(*ch)));
    }
    out
}

fn selected_system(st: &State) -> Option<&SystemView> {
    st.selected.and_then(|s| st.positions.get(s))?.eval.as_ref()?.assessment.system.as_ref()
}

/// A computed bass map, with what it was computed from.
#[derive(Clone)]
pub struct RoomPrediction {
    pub map: Option<BassMap>,
    pub fit_residual_db: Option<f64>,
    pub move_title: String,
    pub move_detail: String,
    pub text: String,
}

/// Format a suggested horizontal move in the user's current units (cm or inches).
fn format_move_units(dx_m: f64, dy_m: f64) -> String {
    let mut parts = Vec::new();
    if dy_m.abs() >= 0.03 {
        let dir = if dy_m > 0.0 { "away from the front wall" } else { "toward the front wall" };
        parts.push(format!("{} {dir}", sph_core::units::short(dy_m.abs())));
    }
    if dx_m.abs() >= 0.03 {
        let dir = if dx_m > 0.0 { "right" } else { "left" };
        parts.push(format!("{} {dir}", sph_core::units::short(dx_m.abs())));
    }
    if parts.is_empty() {
        "Keep it where it is".to_string()
    } else {
        parts.join(", ")
    }
}

/// Inputs for the room worker.
struct RoomJob {
    geometry: Geometry,
    measured: BTreeMap<usize, Vec<f64>>,
    members: Vec<PredictMember>,
    moving: usize,
    mirror: Option<usize>,
    points: Vec<Point3>,
    plan: EqPlan,
    band: (f64, f64),
    front_only: bool,
    c: f64,
    label: String,
}

fn room_job(st: &State) -> Result<RoomJob, String> {
    let p = st.selected.and_then(|s| st.positions.get(s)).ok_or("Select a position.")?;
    if p.main().data.stereo_sub == StereoSubKind::Combined {
        return Err("In Combined stereo 2.1 mode, the subwoofer's bass is mixed into Left and Right, so the \
             room model cannot tell which bass came from the sub. Switch Setup → Shared sub (2.1) to \
             \u{201c}Separate (2 passes)\u{201d} to map subwoofer positions."
            .to_string());
    }
    let geometry = current_geometry(st).ok_or(
        "Click \u{201c}Copy from Room Planner\u{201d} above to link your room dimensions and speaker layout to this measurement.",
    )?;
    let sv = selected_system(st).ok_or("This position has no bass system to predict.")?;
    if let Some(ch) = sv.channels.iter().find(|c| !geometry.speakers.contains_key(c)) {
        let name = p.speaker(*ch).map_or_else(|| st.label(*ch), |s| s.label.clone());
        return Err(format!("Place {name} on the map (or add it in the Room Planner and sync)."));
    }
    let targets = map_targets(st);
    let (moving, mirror, label) = targets
        .get(st.room.map_index.max(0) as usize)
        .cloned()
        .or_else(|| targets.first().cloned())
        .ok_or("Nothing to move.")?;
    let main = p.main();
    let measured: BTreeMap<usize, Vec<f64>> = main
        .report
        .speakers
        .iter()
        .filter(|s| sv.channels.contains(&s.channel))
        .map(|s| (s.channel, s.bass_db.clone()))
        .collect();
    let opts = st.options();
    let assess_opts = opts.assess_for(&main.data);
    let subs: Vec<usize> = sv.channels.iter().copied().filter(|c| p.speaker(*c).is_some_and(|s| s.is_sub)).collect();
    let fc = assess_opts.crossover_hz.filter(|_| !subs.is_empty());
    let cfgs: Vec<MemberCfg> = match &sv.alignment {
        Some(a) => a.cfg.clone(),
        None => sv
            .channels
            .iter()
            .map(|ch| MemberCfg {
                xover: match (fc, subs.contains(ch)) {
                    (Some(f), true) => Xover::LowPass(f),
                    (Some(f), false) => Xover::HighPass(f),
                    (None, _) => Xover::None,
                },
                ..Default::default()
            })
            .collect(),
    };
    let members: Vec<PredictMember> = sv
        .channels
        .iter()
        .zip(cfgs)
        .map(|(ch, cfg)| PredictMember { channel: *ch, pos: geometry.speakers[ch], cfg })
        .collect();
    let pattern = mic_pattern(5, st.settings.mic_spacing_m());
    let pts = p.eval.as_ref().map_or_else(|| vec![0], |e| e.assessment.points.clone());
    let points: Vec<Point3> =
        pts.iter().filter_map(|i| pattern.get(*i)).map(|m| geometry.offset(m.dx_m, m.dy_m)).collect();
    let front_only = !subs.contains(&sv.channels[moving]);
    Ok(RoomJob {
        geometry,
        measured,
        members,
        moving,
        mirror,
        points,
        plan: opts.assess.eq_plan,
        band: sv.band,
        front_only,
        c: opts.speed_of_sound(),
        label,
    })
}

fn run_room_job(job: RoomJob) -> RoomPrediction {
    let Some(f) = fit(&job.geometry, &bass_grid(), &job.measured, job.c) else {
        return RoomPrediction {
            map: None,
            fit_residual_db: None,
            move_title: String::new(),
            move_detail: String::new(),
            text: "The room model could not be fitted (check the room size in Room Planner).".to_string(),
        };
    };
    let req = MapRequest {
        members: &job.members,
        moving: job.moving,
        mirror: job.mirror,
        points: &job.points,
        plan: job.plan,
        band: job.band,
        resolution: 5.0,
        front_only: job.front_only,
    };
    let map = bass_map(&f, &req);
    let (move_title, move_detail) = match &map.suggestion {
        Some(s) => (
            format!("Try moving {}: {}", job.label, format_move_units(s.dx_m, s.dy_m)),
            format!(
                "Predicted bass smoothness: ±{:.1} dB → ±{:.1} dB. Measure to confirm.",
                map.current_db, s.predicted_db
            ),
        ),
        None => (
            format!("{} is near a local optimum", job.label),
            format!("Predicted now ±{:.1} dB; nothing within 60 cm is clearly smoother.", map.current_db),
        ),
    };
    let text = if f.residual_db < 2.5 {
        "Modal model matches this measurement closely — suggestions are high confidence.".to_string()
    } else if f.residual_db < 4.5 {
        "Modal model matches roughly — treat the green zones as a directional guide.".to_string()
    } else {
        "Weak model fit (furniture, open doorways or wall flex) — treat this map as a rough hint only.".to_string()
    };
    RoomPrediction { map: Some(map), fit_residual_db: Some(f.residual_db), move_title, move_detail, text }
}

/// Compute the room map on a worker if the Room tab is open OR a room layout is entered (so the
/// "What to try next" card receives the modal room suggestion even while viewing other tabs).
pub fn maybe_compute_room(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    if st.reanalysing || (ui.get_graph_tab() != 3 && current_geometry(&st).is_none()) {
        return;
    }
    push_room(ui, &st);
    let Some(sel) = st.selected.filter(|s| *s < st.positions.len()) else { return };
    let key = (sel, st.positions[sel].takes.len(), st.room.map_index, st.version);
    if st.room.cache_key == Some(key) || st.room.computing {
        return;
    }
    let job = match room_job(&st) {
        Ok(j) => j,
        Err(msg) => {
            st.room.cache = Some(RoomPrediction {
                map: None,
                fit_residual_db: None,
                move_title: String::new(),
                move_detail: String::new(),
                text: msg,
            });
            st.room.cache_key = Some(key);
            push_room(ui, &st);
            push_next_move(ui, &st);
            return;
        }
    };
    st.room.computing = true;
    ui.set_room_busy(true);
    drop(st);
    let weak: Weak<AppWindow> = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let pred = run_room_job(job);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            {
                let mut st = shared.lock().unwrap();
                st.room.computing = false;
                ui.set_room_busy(false);
                // Store only if nothing changed meanwhile (otherwise recompute below).
                let now = st
                    .selected
                    .filter(|s| *s < st.positions.len())
                    .map(|s| (s, st.positions[s].takes.len(), st.room.map_index, st.version));
                if now == Some(key) && st.room.cache_key.is_none_or(|k| k != key) {
                    st.room.cache = Some(pred);
                    st.room.cache_key = Some(key);
                    push_room(&ui, &st);
                    push_next_move(&ui, &st);
                    return;
                }
                if now == Some(key) {
                    return;
                }
            }
            maybe_compute_room(&ui, &shared);
        });
    });
}

/// Draw the room (and the cached map if it belongs to the current selection).
pub fn push_room(ui: &AppWindow, st: &State) {
    let g = display_geometry(st);
    let targets = place_targets(st);
    let entered = current_geometry(st).is_some();

    let mut place_chips: Vec<RoomPlaceChip> =
        vec![RoomPlaceChip { label: "Seat".into(), color: slint::Color::from_rgb_u8(150, 150, 160), index: 0 }];
    for (k, (ch, label)) in targets.iter().enumerate() {
        let short = label.split_once(" · ").map_or(label.as_str(), |(a, _)| a);
        place_chips.push(RoomPlaceChip { label: short.into(), color: channel_color(*ch), index: (k + 1) as i32 });
    }
    ui.set_place_chips(model(place_chips));
    ui.set_place_index(st.room.place_index.clamp(-1, targets.len() as i32));
    ui.set_map_options(model(map_targets(st).into_iter().map(|(_, _, l)| SharedString::from(l)).collect()));
    ui.set_map_index(st.room.map_index);
    ui.set_room_summary(crate::planner_view::room_summary(g.room).into());
    ui.set_room_entered(entered);
    ui.set_room_aspect((g.room.width / g.room.length) as f32);

    let has_slope = !g.room.is_flat();
    ui.set_room_has_ceiling_slope(has_slope);
    let ceiling_badge = match g.room.ceiling {
        Ceiling::Flat => String::new(),
        Ceiling::Slanted { .. } => format!("Slope {:.1}°", g.room.slope_angle_deg()),
        Ceiling::Gable { .. } => format!("Gable {:.1}°", g.room.slope_angle_deg()),
        Ceiling::DoubleGable { .. } => format!("Attic {:.1}°", g.room.slope_angle_deg()),
    };
    ui.set_room_ceiling_badge(ceiling_badge.into());

    let sel = st.selected.filter(|s| *s < st.positions.len());
    let key_now = sel.map(|s| (s, st.positions[s].takes.len(), st.room.map_index, st.version));
    let pred = st.room.cache.as_ref().filter(|_| st.room.cache_key.is_some() && st.room.cache_key == key_now);
    let map = pred.and_then(|p| p.map.as_ref());
    let pattern = mic_pattern(5, st.settings.mic_spacing_m());
    let pts: Vec<usize> = sel
        .and_then(|s| st.positions[s].eval.as_ref())
        .map_or_else(|| (0..st.settings.mic_points()).collect(), |e| e.assessment.points.clone());
    let mic_points: Vec<Point3> =
        pts.iter().filter_map(|i| pattern.get(*i)).map(|m| g.offset(m.dx_m, m.dy_m)).collect();
    let markers: Vec<RoomMarker> = targets
        .iter()
        .filter_map(|(ch, _)| {
            g.speakers.get(ch).map(|p| RoomMarker {
                pos: *p,
                color: channel_color(*ch),
                ring: map.is_some_and(|m| m.channel == *ch || m.mirror == Some(*ch)),
            })
        })
        .collect();
    let img = plot::room_image(
        &g.room,
        &g.listener,
        &mic_points,
        &markers,
        map,
        ui.get_is_dark(),
        ui.get_room_show_ceiling(),
    );
    ui.set_room_image(img);
    let mut legend: Vec<LegendItem> = targets
        .iter()
        .map(|(ch, l)| LegendItem {
            label: l.clone().into(),
            color: channel_color(*ch),
            kind: 0,
            tip: Default::default(),
        })
        .collect();
    if entered {
        if let Some(a) = g.stereo_angle_deg(
            targets.iter().find(|(ch, _)| st.role(*ch) == Role::Left).map_or(usize::MAX, |t| t.0),
            targets.iter().find(|(ch, _)| st.role(*ch) == Role::Right).map_or(usize::MAX, |t| t.0),
        ) {
            legend.push(LegendItem {
                label: format!("Stereo angle: {a:.0}° (ideal ~60°)").into(),
                color: slint::Color::from_rgb_u8(128, 128, 128),
                kind: 0,
                tip: Default::default(),
            });
        }
    }
    ui.set_room_legend(model(legend));
    let (fit_label, fit_kind) = match pred.and_then(|p| p.fit_residual_db) {
        Some(res) if res < 2.5 => (format!("Good fit ±{res:.1} dB"), 1),
        Some(res) if res < 4.5 => (format!("Rough fit ±{res:.1} dB"), 2),
        Some(res) => (format!("Weak fit ±{res:.1} dB"), 3),
        None => (String::new(), 0),
    };
    ui.set_room_fit_label(fit_label.into());
    ui.set_room_fit_kind(fit_kind);
    if st.room.computing {
        ui.set_room_move_title("".into());
        ui.set_room_move_detail("".into());
        ui.set_room_text("Fitting modal room model to this measurement…".into());
    } else if let Some(p) = pred {
        // Re-format suggestion dynamically in case imperial/metric changed since caching.
        let (title, detail) = match p.map.as_ref().and_then(|m| m.suggestion.map(|s| (m, s))) {
            Some((m, s)) => {
                let lbl = map_targets(st)
                    .get(st.room.map_index.max(0) as usize)
                    .map(|(_, _, l)| l.clone())
                    .unwrap_or_else(|| "speaker".to_string());
                (
                    format!("Try moving {lbl}: {}", format_move_units(s.dx_m, s.dy_m)),
                    format!(
                        "Predicted bass smoothness: ±{:.1} dB → ±{:.1} dB. Measure to confirm.",
                        m.current_db, s.predicted_db
                    ),
                )
            }
            None => (p.move_title.clone(), p.move_detail.clone()),
        };
        ui.set_room_move_title(title.into());
        ui.set_room_move_detail(detail.into());
        ui.set_room_text(p.text.clone().into());
    } else {
        ui.set_room_move_title("".into());
        ui.set_room_move_detail("".into());
        ui.set_room_text("".into());
    }
}

// ------------------------------------------------------------------------------------------
// Export
// ------------------------------------------------------------------------------------------

pub fn export_csv(ui: &AppWindow, shared: &Shared) {
    let (name, csv) = {
        let st = shared.lock().unwrap();
        let Some(pos) = st.selected.and_then(|s| st.positions.get(s)) else { return };
        let r = pos.report();
        let target = st.options().report.target;
        let off = plot::target_offset(r, &target);
        let system = pos.eval.as_ref().and_then(|e| e.assessment.system.as_ref());
        let mut csv = String::from("frequency_hz");
        for s in &r.speakers {
            let _ = write!(csv, ",{} (dB)", s.label.replace(',', " "));
        }
        if let Some(sv) = system {
            let _ = write!(csv, ",{} sum (dB)", sv.label.replace(',', " "));
        }
        let _ = write!(csv, ",target bass +{} dB (dB)", st.settings.bass_shelf_db);
        csv.push('\n');
        for (i, f) in r.grid.iter().enumerate() {
            let _ = write!(csv, "{f:.2}");
            for s in &r.speakers {
                let _ = write!(csv, ",{:.2}", s.curve_db[i]);
            }
            if let Some(sv) = system {
                match sv.grid.iter().position(|g| (g - f).abs() < 1e-6) {
                    Some(k) => {
                        let _ = write!(csv, ",{:.2}", sv.curve_db[k]);
                    }
                    None => csv.push(','),
                }
            }
            let _ = write!(csv, ",{:.2}", target.db_at(*f) + off);
            csv.push('\n');
        }
        (pos.name.clone(), csv)
    };
    let file_name = format!("{}.csv", name.to_lowercase().replace(' ', "-"));
    let Some(path) = rfd::FileDialog::new().set_file_name(&file_name).add_filter("CSV", &["csv"]).save_file() else {
        return;
    };
    match std::fs::write(&path, csv) {
        Ok(()) => set_status(ui, OK, format!("Exported {}.", path.display())),
        Err(e) => set_status(ui, ERROR, format!("Export failed: {e}")),
    }
}
