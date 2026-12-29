//! Selected-position results view: curves, spectrum/delta/decay plots, speaker cards, and hints.

use super::*;
use crate::app::{hide_tip, model, State, SMOOTHING};
use crate::plot::{self, TargetMode, View};
use crate::{AppWindow, BestPick, CompareDeltaChip, HintItem, PartItem, SettingRow, SpeakerCard};
use slint::SharedString;
use sph_core::assess::{bass_members, ComponentKind};
use sph_core::stereo_sub::StereoSubKind;

pub fn push_results(ui: &AppWindow, st: &State) {
    hide_tip(ui);
    let Some(sel) = st.selected.filter(|&s| s < st.positions.len() && !st.positions[s].hidden) else {
        clear_results(ui);
        crate::bass_view::refresh_with_state(ui, st);
        crate::eq_view::refresh_with_state(ui, st);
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

    ui.set_tf_speakers(model(r.speakers.iter().map(|s| SharedString::from(s.label.as_str())).collect()));
    let tf_index = (ui.get_tf_speaker().max(0) as usize).min(r.speakers.len().saturating_sub(1));
    ui.set_tf_speaker(tf_index as i32);

    let (compare_idx, channel_filter) = push_compare_strip(ui, st, sel, pos, r, lead);
    push_result_graph(
        ui,
        st,
        pos,
        main,
        r,
        &opts,
        view,
        smoothing,
        calibrated,
        target,
        eval,
        tf_index,
        compare_idx,
        channel_filter,
    );
    push_result_hero_and_system(ui, st, sel, pos, main, r, active_n, lead, eval);
    push_result_speakers_and_quality(ui, st, sel, pos, main, r, eval, c);
    experiments::push_selected_experiment_context(ui, st, pos);
    experiments::push_bass_mode_coach(ui, st, sel, compare_idx);
}

fn push_compare_strip(
    ui: &AppWindow,
    st: &State,
    sel: usize,
    pos: &Position,
    r: &sph_core::insights::MeasurementReport,
    lead: Option<usize>,
) -> (Option<usize>, Option<usize>) {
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
            let p = &st.positions[idx];
            if p.experiment.pinned_baseline {
                cmp_opts.push(format!("vs {} [BASE]", p.name).into());
            } else {
                cmp_opts.push(format!("vs {}", p.name).into());
            }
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
    (compare_idx, channel_filter)
}

#[allow(clippy::too_many_arguments)]
fn push_result_graph(
    ui: &AppWindow,
    st: &State,
    pos: &Position,
    main: &crate::model::Take,
    r: &sph_core::insights::MeasurementReport,
    opts: &crate::model::Options,
    view: View,
    smoothing: f64,
    calibrated: &str,
    target: sph_core::preference::TargetCurve,
    eval: Option<&crate::model::Eval>,
    tf_index: usize,
    compare_idx: Option<usize>,
    channel_filter: Option<usize>,
) {
    // ---- Graph ----
    // Clear stale delta curves before rendering the active tab; tabs with an active
    // comparison repopulate them via `apply_delta_plot`.
    ui.set_delta_curves(model(Vec::new()));
    let mut timing_notes: Vec<SharedString> = Vec::new();
    let mode = TargetMode::from_index(ui.get_target_mode());
    match ui.get_graph_tab() {
        1 => match pos.system_view_at_smoothing(smoothing, st.calibration.as_ref(), opts.assess.crossover_mode) {
            Some(sv) => {
                let sv = sv.as_ref();
                let cmp_owned = compare_idx.and_then(|b| {
                    let p = &st.positions[b];
                    p.system_view_at_smoothing(smoothing, st.calibration.as_ref(), opts.assess.crossover_mode)
                        .map(|s| (s, p.name.as_str()))
                });
                let cmp = cmp_owned.as_ref().map(|(s, name)| (s.as_ref(), *name));
                let (mains, subs) = bass_members(r);
                let active_fc = if main.data.stereo_sub == StereoSubKind::Separated {
                    main.data.stereo_sub_crossover_hz
                } else {
                    (!mains.is_empty() && !subs.is_empty())
                        .then(|| sv.effective_crossover_hz.or(opts.assess.crossover_hz))
                        .flatten()
                };
                let mut plot = plot::build_system(sv, cmp, Some((target, mode)), active_fc);
                plot::add_rating_limit_markers(&mut plot, View::Bass.range(), opts.assess.freq_limits);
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
                    let (b_str, a_str) = (format!("{:.1}", a.rms_before_db), format!("{:.1}", a.rms_after_db));
                    let xo_str = if b_str == a_str {
                        format!("crossover ±{a_str} dB")
                    } else {
                        format!("crossover ±{b_str} → ±{a_str} dB")
                    };
                    let (eb, ea) = (format!("{:+.1}", a.efficiency_before_db), format!("{:+.1}", a.efficiency_after_db));
                    let sum_str = if eb == ea {
                        format!("summation {ea} dB")
                    } else {
                        format!("summation {eb} → {ea} dB")
                    };
                    timing_notes
                        .push(format!("Orange: sub as measured. Blue: aligned ({xo_str}, {sum_str}).").into());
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
                    "{label}: energy over time (ms) and frequency · {:.0} dB decay range",
                    plot::TF_RANGE_DB
                ),
            );
            timing_notes = ringing_notes_for_view(
                &map,
                main.data.measurement.speakers.get(tf_index),
                main.data.measurement.fs,
                label,
                view,
            );
        }
        3 => {
            // The room view is an image; the plot stays empty.
            ui.set_show_heatmap(false);
        }
        _ => {
            let rep = pos.report_at_smoothing(smoothing, st.calibration.as_ref());
            let cmp_owned = compare_idx.map(|b| {
                let p = &st.positions[b];
                (p.report_at_smoothing(smoothing, st.calibration.as_ref()), p.name.as_str())
            });
            let compare = cmp_owned.as_ref().map(|(cr, name)| (cr.as_ref(), *name));
            let mut plot = plot::build_response(rep.as_ref(), compare, view, Some((target, mode)), channel_filter);
            plot::add_rating_limit_markers(&mut plot, view.range(), opts.assess.freq_limits);
            apply_plot(ui, plot, format!("dB (relative) · 1/{smoothing:.0} octave · {calibrated}"));
            if let Some((cmp_rep, cmp_name)) = compare {
                let (dplot, dnotes) =
                    plot::build_response_delta(rep.as_ref(), &pos.name, cmp_rep, cmp_name, view, channel_filter);
                apply_delta_plot(ui, dplot, format!("Δ dB ({} − {})", pos.name, cmp_name));
                if !dnotes.is_empty() {
                    timing_notes.push(format!("Δ ({} − {}): {}", pos.name, cmp_name, dnotes.join("  |  ")).into());
                }
            }
        }
    }
    ui.set_timing_notes(model(timing_notes));
}

#[allow(clippy::too_many_arguments)]
fn push_result_hero_and_system(
    ui: &AppWindow,
    st: &State,
    sel: usize,
    pos: &Position,
    main: &crate::model::Take,
    r: &sph_core::insights::MeasurementReport,
    active_n: usize,
    lead: Option<usize>,
    eval: Option<&crate::model::Eval>,
) {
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
                            let short_who = who.split(" · ").next().unwrap_or(who.as_str());
                            let _ = write!(detail, " · only {short_who} moved");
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
            let trim_v = if cs.trim_db.abs() < 0.05 { 0.0 } else { cs.trim_db };
            SettingRow {
                label: cs.label.clone().into(),
                color: channel_color(cs.channel),
                distance: d.map_or_else(|| "—".to_string(), sph_core::units::len).into(),
                delay: format!("{:.2} ms", cs.delay_ms).into(),
                trim: format!("{trim_v:+.1} dB").into(),
            }
        })
        .collect();
    ui.set_receiver_rows(model(if rows.len() >= 2 { rows } else { Vec::new() }));
    ui.set_receiver_has_distance(main.distances.len() >= 2);

    // ---- What changed ----
    let ref_idx = effective_compare(st).or_else(|| prev_active(st, sel));
    let mut hints = experiments::experiment_change_hints(st, sel, ref_idx);
    hints.extend(change_hints(st, sel));
    ui.set_change_hints(model(hints));
}

#[allow(clippy::too_many_arguments)]
fn push_result_speakers_and_quality(
    ui: &AppWindow,
    st: &State,
    sel: usize,
    pos: &Position,
    main: &crate::model::Take,
    r: &sph_core::insights::MeasurementReport,
    eval: Option<&crate::model::Eval>,
    c: f64,
) {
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
                        "{} {} than in {}",
                        sph_core::units::short(d.abs()),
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
    let single_moved_main = single_moved_front_main(pos);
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
    crate::eq_view::refresh_with_state(ui, st);
}
