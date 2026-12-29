//! Guided next-move coaching card, position verdict summary, and change-delta hints.

use super::room_panel::format_move_units;
use super::*;
use crate::app::State;
use crate::{AppWindow, HintItem};
use sph_core::ranking::Verdict;
use sph_core::score::EqPlan;
use sph_core::stereo_sub::StereoSubKind;
use sph_core::units;

#[derive(Clone, Debug, Default)]
pub struct NextMove {
    pub title: String,
    pub detail: String,
    /// 0 = info/accent, 1 = good/green, 2 = warn/amber.
    pub kind: i32,
    pub action_label: String,
    /// 0 none, 1 repeat, 2 verify-area, 3 finish-stereo-tune, 4 open-room-tab, 5 rank-finalists, 6 open-planner.
    pub action: i32,
}

fn room_suggestion_move(st: &State, sel: usize, takes_len: usize, graph_tab: i32) -> Option<NextMove> {
    let key_now = (sel, takes_len, st.room.map_index, st.version, st.room.gen);
    let pred = st.room.cache.as_ref().filter(|_| st.room.cache_key == Some(key_now))?;
    let (Some(map), Some(res)) = (&pred.map, pred.fit_residual_db) else { return None };
    if res >= 4.5 {
        return None;
    }
    let s = map.suggestion?;
    let targets = map_targets(st);
    let idx = if targets.is_empty() { 0 } else { st.room.map_index.clamp(0, targets.len() as i32 - 1) as usize };
    let lbl = targets.get(idx).map(|(_, _, l)| l.clone()).unwrap_or_else(|| "speakers".to_string());
    let (action_label, action) = if graph_tab != 3 { ("View Room Map".to_string(), 4) } else { (String::new(), 0) };
    Some(NextMove {
        title: format!("Try moving {lbl}: {}", format_move_units(s.dx_m, s.dy_m, lbl.contains("mirrored"))),
        detail: format!(
            "Room model predicts bass smoothness ±{:.1} dB → ±{:.1} dB (fit ±{res:.1} dB). Measure to confirm.",
            map.current_db, s.predicted_db
        ),
        kind: 0,
        action_label,
        action,
    })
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
            title: format!(
                "Tuning {moved_name} — move it {}–{} and press Space",
                units::short(0.15),
                units::short(0.30)
            ),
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
    if let Some(nm) = room_suggestion_move(st, sel, pos.takes.len(), graph_tab) {
        return nm;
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
        let move_lo = sph_core::units::short(0.20);
        let move_hi = sph_core::units::short(0.30);
        return NextMove {
            title: format!("Move speakers to smooth the {:.0} dB dip at {:.0} Hz", dip.level_db, dip.freq_hz),
            detail: format!(
                "Quarter-wave boundary bounce (~{d_wall} from a wall or floor). Pull both speakers {move_lo}–{move_hi} closer to or farther from the front wall and measure again."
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
                detail: format!(
                    "Room standing-wave resonance. Move the speakers or listening seat {}–{} forward or back to reduce boom.",
                    units::short(0.20),
                    units::short(0.30)
                ),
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
            title: format!("Move your speakers {}–{} and press Space", units::short(0.20), units::short(0.30)),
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
        title: "Looking balanced — polish residual peaks in Equalisation or fine-tune toe-in".to_string(),
        detail:
            "Small 5–10° toe-in changes refine treble balance, or jump to Equalisation to compute room-safe PEQ / MSO filters from this measurement."
                .to_string(),
        kind: 1,
        action_label: "Polish in Equalisation".to_string(),
        action: 7,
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
pub(super) fn verdict_text(st: &State, sel: usize) -> String {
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
                    s.push_str(&format!(
                        " Try a bigger move ({}–{}), or Repeat once picking a winner.",
                        units::short(0.20),
                        units::short(0.30)
                    ));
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
pub(super) fn change_hints(st: &State, sel: usize) -> Vec<HintItem> {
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
                format!(
                    "{} {} {}",
                    label(*ch),
                    sph_core::units::short(d.abs()),
                    if *d < 0.0 { "closer" } else { "farther" }
                )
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
