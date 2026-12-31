//! Everything the UI shows, derived from the state: positions, results, the bass system,
//! receiver settings, the signal-chain check and the room view.

mod experiments;
mod next_move;
mod results;
mod room_panel;
mod system;

pub use experiments::experiment_revision_filter_values;
#[cfg(test)]
pub use next_move::compute_next_move;
pub use next_move::push_next_move;
pub use results::push_results;
pub use room_panel::{
    current_geometry, export_csv, map_targets, maybe_compute_room, place_targets, push_room, RoomPrediction,
};
pub use system::{measurement_summary, push_chain};

use next_move::{change_hints, verdict_text};
use system::{
    apply_delta_plot, apply_plot, clear_results, component_tip, distance_fact, hint, hint_kind, part, push_system,
    ringing_notes_for_view, short_component_label, single_moved_front_main, speaker_parts,
};

use crate::app::{hide_tip, model, State};
use crate::model::Position;
use crate::plot::{channel_color, View};
use crate::{AppWindow, ChipItem, PositionItem, StashedItem};
use slint::{ComponentHandle, SharedString};
use sph_core::channels::Role;
use sph_core::groupdelay::{Ringing, BASS_TF};
use sph_core::insights::SpeakerReport;
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub(super) const RINGING_CHANGE_MS: f64 = 15.0;

/// Time–frequency map settings for `view`: start and end (ms) and bandwidth q.
pub(super) fn tf_params(view: View) -> (f64, f64, f64) {
    match view {
        View::Full => (-5.0, 120.0, 5.0),
        View::Bass => BASS_TF,
    }
}

/// "47 Hz · 228 ms" (with ">" when it had not faded by the end of the analysis).
pub(super) fn ringing_text(r: &Ringing) -> String {
    format!("{:.0} Hz · {}{:.0} ms", r.freq_hz, if r.open { "> " } else { "" }, r.decay_ms)
}

pub(super) fn pct(p: f64) -> String {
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

/// Visible row index in the filtered/grouped Positions list for `pos_id`, if currently shown.
pub fn visible_index(st: &State, pos_id: usize) -> Option<usize> {
    experiments::filtered_sorted_indices(st).iter().position(|&i| i == pos_id)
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
pub(super) fn focus_score(p: &Position, focus: Option<usize>) -> Option<f64> {
    match focus {
        None => p.score(),
        Some(ch) => p.speaker_score(ch),
    }
}

/// Best active position for one speaker by its own score (earliest wins ties).
pub(super) fn best_by_speaker(st: &State, channel: usize) -> Option<usize> {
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

pub(super) fn count_with(st: &State, channel: usize) -> usize {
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

pub(super) fn best_for(st: &State, channel: usize) -> Option<usize> {
    (count_with(st, channel) >= 2).then(|| best_by_speaker(st, channel)).flatten()
}

pub fn prev_active(st: &State, i: usize) -> Option<usize> {
    (0..i).rev().find(|&j| !st.positions[j].hidden)
}

pub(super) fn prev_with(st: &State, i: usize, channel: usize) -> Option<usize> {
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
pub(super) fn significant(a: f64, sa: f64, b: f64, sb: f64) -> bool {
    (a - b).abs() > sph_core::ranking::Z_CLEAR * (sa * sa + sb * sb).sqrt()
}

pub(super) fn sigma_of(p: &Position) -> f64 {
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
            "{} · {takes} take{} · saved",
            p.file_name().map_or_else(String::new, |n| n.to_string_lossy().to_string()),
            if takes == 1 { "" } else { "s" }
        ),
        (None, _) => format!("{takes} take{} · auto-saved", if takes == 1 { "" } else { "s" }),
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
    let visible_multi_count = crate::app::visible_multi_select_count(st);
    let ordered = experiments::filtered_sorted_indices(st);
    let items: Vec<PositionItem> = ordered
        .iter()
        .enumerate()
        .map(|(vis_pos, &i)| {
            let p = &st.positions[i];
            let prev_rev = (vis_pos > 0 && st.pos_group_by_revision)
                .then(|| experiments::revision_badge_for(&st.positions[ordered[vis_pos - 1]]));
            let cur_rev = experiments::revision_badge_for(p);
            let group_header = if st.pos_group_by_revision && prev_rev.as_deref() != Some(cur_rev.as_str()) {
                if cur_rev.is_empty() {
                    "No room link".to_string()
                } else {
                    cur_rev.clone()
                }
            } else {
                String::new()
            };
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
                                "\nMoved {} {} the seat",
                                sph_core::units::short(d.abs()),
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
                multi_selected: visible_multi_count > 1 && st.multi_selected.contains(&i),
                meta: meta.join(" · ").into(),
                meta_warn: warn,
                chips: model(chips),
                revision_badge: cur_rev.into(),
                tags_badge: experiments::tags_summary_for(p).into(),
                is_baseline: p.experiment.pinned_baseline,
                is_imported: p.experiment.imported_ref,
                group_header: group_header.into(),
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
    let vis_sel = st.selected.and_then(|s| ordered.iter().position(|&id| id == s)).map_or(-1, |v| v as i32);
    let vis_best = best.and_then(|b| ordered.iter().position(|&id| id == b)).map_or(-1, |v| v as i32);
    ui.set_selected_position(vis_sel);
    ui.global::<crate::MeasureUi>().set_multi_selected_count(if visible_multi_count > 1 {
        visible_multi_count as i32
    } else {
        0
    });
    ui.set_best_index(vis_best);
    experiments::push_filter_options(ui, st);
    let mut focus: Vec<SharedString> = vec!["All speakers".into()];
    focus.extend(all_channels(st).into_iter().map(|(_, l)| SharedString::from(l)));
    ui.set_focus_options(model(focus));
}

// ------------------------------------------------------------------------------------------
// Results
// ------------------------------------------------------------------------------------------
