//! Plot/hint formatting helpers, bass system & crossover recommendation UI, and signal chain view.

use super::*;
use crate::app::{model, State};
use crate::model::{Eval, Position, Take};
use crate::plot;
use crate::session::TakeKind;
use crate::settings::Settings;
use crate::{AppWindow, CrossoverOption, HintItem, PartItem};
use slint::SharedString;
use sph_core::assess::{bass_members, mic_pattern, ComponentKind};
use sph_core::channels::Role;
use sph_core::crossover::CrossoverRecommendation;
use sph_core::groupdelay::{longest_ringing, ringing_decays, TimeFrequencyMap, RINGING_DROP_DB};
use sph_core::insights::{HintKind, SpeakerReport};
use sph_core::score::{SW_BASS, SW_REFLECTIONS, SW_RINGING, SW_TONAL};
use sph_core::stereo_sub::StereoSubKind;
use std::fmt::Write as _;

pub(super) fn clear_results(ui: &AppWindow) {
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
    ui.set_measure_sub_rows(model(Vec::new()));
    ui.set_receiver_rows(model(Vec::new()));
    ui.set_next_move_title("".into());
    ui.set_next_move_detail("".into());
    ui.set_next_move_kind(0);
    ui.set_next_move_action_label("".into());
    ui.set_next_move_action(0);
    let mg = ui.global::<crate::MeasureUi>();
    mg.set_bass_mode_chips(model(Vec::new()));
    mg.set_current_room_rev_label("".into());
    mg.set_current_has_room_layout(false);
}

pub(super) fn apply_plot(ui: &AppWindow, plot: plot::PlotData, caption: String) {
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

pub(super) fn apply_delta_plot(ui: &AppWindow, plot: plot::PlotData, caption: String) {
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

pub(super) fn short_component_label(k: ComponentKind) -> &'static str {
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
pub(super) fn single_moved_front_main(pos: &Position) -> Option<String> {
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

pub(super) fn component_tip(kind: ComponentKind) -> String {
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
            "How long modal bass keeps sounding after a note stops (20–{:.0} Hz, time to fade \
             {RINGING_DROP_DB:.0} dB), judged against Fazenda et al.'s (2015) frequency-dependent \
             perceptual modal-decay threshold with a realistic healthy-room reverberation floor. \
             Long ringing is a room mode excited strongly by this placement, heard as boom or one \
             note that hangs on.",
            sph_core::score::RINGING_TOP_HZ
        ),
        ComponentKind::BassLevel => "Whether the bass of the whole system sits where your preference curve \
            puts it (bass shelf) relative to the midrange. Placement near walls and corners adds \
            bass; this tells you whether that is welcome. A subwoofer's level can be set on the \
            amplifier, so with a sub this only counts what its trim cannot fix."
            .to_string(),
        ComponentKind::Reflections => "Sound bouncing off the desk, floor, side walls, rear wall or ceiling \
            that arrives 1–15 ms after the direct sound (0.7–5 kHz). Ultra-early comb-filtering \
            reflections (1–5 ms, −15 dB = 100 to −3 dB = 0) carry the main weight, with 5–15 ms \
            lateral reflections (−12 to −1 dB) and total 1–15 ms early energy (−6 to +6 dB) blended in."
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

pub(super) fn part(label: &str, value: Option<f64>, detail: String, tip: &str, weight: f64) -> PartItem {
    PartItem {
        label: label.into(),
        value: value.unwrap_or(0.0) as f32,
        available: value.is_some(),
        detail: detail.into(),
        tip: tip.into(),
        weight: (weight * 100.0) as f32,
    }
}

pub(super) fn speaker_parts(s: &SpeakerReport, ringing_vs: Option<String>) -> Vec<PartItem> {
    let sc = &s.score;
    let refl_detail = s.early.map_or_else(
        || "not rated".to_string(),
        |e| {
            format!(
                "strongest {:.0} dB @ {:.1} ms ({})",
                e.strongest_db,
                e.strongest_delay_ms,
                sph_core::units::len(e.strongest_extra_m)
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
    let bass_detail = match s.bass_band {
        Some((lo, hi)) => format!("±{:.1} dB, {:.0}–{:.0} Hz", s.bass_rough_db, lo, hi),
        None => "outside rating band".to_string(),
    };
    vec![
        part("Bass on its own", sc.bass, bass_detail, &component_tip(ComponentKind::BassSmoothness), SW_BASS),
        part("Bass decay", sc.ringing, ringing_detail, &component_tip(ComponentKind::BassDecay), SW_RINGING),
        part("Reflections", sc.reflections, refl_detail, &component_tip(ComponentKind::Reflections), SW_REFLECTIONS),
        part("Tonal balance", sc.tonal, tonal_detail, &component_tip(ComponentKind::Tonal), SW_TONAL),
    ]
}

pub(super) fn hint_kind(k: HintKind) -> i32 {
    match k {
        HintKind::Dip => 0,
        HintKind::Peak => 1,
        HintKind::Reflection => 2,
        HintKind::BassLevel => 3,
        HintKind::Noise => 4,
        HintKind::Info => 5,
    }
}

pub(super) fn hint(kind: i32, text: impl Into<SharedString>) -> HintItem {
    HintItem { kind, text: text.into() }
}

/// Absolute distance of `channel` for a take: typed / carried, else relative to the reference.
pub(super) fn distance_fact(t: &Take, s: &SpeakerReport, c: f64) -> String {
    let rel_m = s.delay_ms / 1000.0 * c;
    let rel_str = format!("{}{}", if rel_m >= 0.0 { "+" } else { "-" }, sph_core::units::short(rel_m.abs()));
    match (t.distances.get(&s.channel), s.is_reference) {
        (Some(d), true) => format!("{} from mic (REF)", sph_core::units::len(*d)),
        (Some(d), false) => format!("{} from mic ({rel_str} vs REF)", sph_core::units::len(*d)),
        (None, true) => "Timing reference".to_string(),
        (None, false) => format!("{rel_str} vs REF ({:+.2} ms)", s.delay_ms),
    }
}

pub(super) fn push_system(ui: &AppWindow, st: &State, pos: &Position, eval: Option<&Eval>) {
    let Some(sv) = eval.and_then(|e| e.assessment.system.as_ref()) else {
        ui.set_has_system(false);
        ui.set_xover_has_rec(false);
        ui.set_xover_in_chain(false);
        ui.set_xover_options(model(Vec::new()));
        ui.set_measure_sub_rows(model(Vec::new()));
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

    crate::measure_sub::push_results_card(ui, st, pos, eval);
}

pub(super) fn push_crossover_rec(ui: &AppWindow, pos: &Position, rec: &CrossoverRecommendation, c: f64) {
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
                    let _ = write!(
                        tip,
                        "\n{sub_name}: {:+.2} ms ({} {dir}){pol}, {:+.1} dB",
                        s.delay_ms,
                        sph_core::units::len(m),
                        s.gain_db
                    );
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
pub(super) fn ringing_notes(map: &TimeFrequencyMap, label: &str, q: f64) -> Vec<SharedString> {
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

/// Unclipped bass-ringing summary for the Ringing tab. On the full-range view (120 ms window),
/// use the full 400 ms `BASS_TF` analysis below 300 Hz so mid-band edge clamping does not hide
/// real modal bass ringing.
pub(super) fn ringing_notes_for_view(
    map: &TimeFrequencyMap,
    cap: Option<&sph_core::analysis::SpeakerCapture>,
    fs: f64,
    label: &str,
    view: View,
) -> Vec<SharedString> {
    if view == View::Full {
        if let Some(c) = cap {
            let mut decays: Vec<sph_core::groupdelay::Ringing> =
                sph_core::groupdelay::bass_ringing_decays(&c.ir, c.peak_in_ir, fs)
                    .into_iter()
                    .filter(|d| d.decay_ms > 0.0)
                    .collect();
            decays.sort_by(|a, b| {
                sph_core::score::fazenda_decay_ratio(b.freq_hz, b.decay_ms)
                    .total_cmp(&sph_core::score::fazenda_decay_ratio(a.freq_hz, a.decay_ms))
            });
            let mut picked: Vec<sph_core::groupdelay::Ringing> = Vec::new();
            for d in decays {
                if picked.len() == 3 {
                    break;
                }
                if picked.iter().all(|p| (d.freq_hz / p.freq_hz).log2().abs() > 1.0 / 3.0) {
                    picked.push(d);
                }
            }
            if !picked.is_empty() {
                let list: Vec<String> = picked
                    .iter()
                    .map(|r| {
                        let ratio = sph_core::score::fazenda_decay_ratio(r.freq_hz, r.decay_ms);
                        format!(
                            "{:.0} Hz ({}{:.0} ms, {ratio:.1}× aud.)",
                            r.freq_hz,
                            if r.open { "> " } else { "" },
                            r.decay_ms
                        )
                    })
                    .collect();
                return vec![format!(
                    "{label}: worst bass ringing (T20, 400 ms · plot shows 120 ms): {}.",
                    list.join(", ")
                )
                .into()];
            }
        }
        return ringing_notes(map, label, crate::view::tf_params(view).2);
    }
    ringing_notes(map, label, sph_core::groupdelay::BASS_TF.2)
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
                            s.push_str(" Highest so far (tied within noise).");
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
