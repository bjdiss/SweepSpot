//! Speaker selection panel updates, calibration readout, and background re-evaluation.

use super::*;
use crate::model::{evaluate, link_take, Options, Position, Take};
use crate::plot::channel_color;
use crate::session::TakeKind;
use crate::view;
use crate::{AppWindow, SpeakerItem};
use slint::ComponentHandle;
use sph_core::assess::MicPoint;
use sph_core::calibration::Calibration;
use sph_core::channels::Role;
use sph_core::plan::MeasurementPlan;

pub fn push_speakers(ui: &AppWindow, st: &State) {
    let reference = st.effective_reference();
    let simple_stereo = st.is_simple_stereo();
    let active_n = view::active_count(st);
    let items: Vec<SpeakerItem> = (0..st.output_channels)
        .map(|ch| SpeakerItem {
            // The role is in the picker next to it.
            name: format!("Ch {}", ch + 1).into(),
            checked: st.enabled.get(ch).copied().unwrap_or(false),
            is_ref: reference == Some(ch),
            color: channel_color(ch),
            role_index: st.role(ch).index() as i32,
        })
        .collect();
    ui.set_speakers(model(items));
    ui.set_simple_stereo(simple_stereo);
    ui.set_has_sub(st.has_sub());
    ui.set_has_discrete_sub(st.has_discrete_sub());
    ui.set_can_stereo_sub(st.can_stereo_sub());
    ui.set_stereo_sub_index(st.stereo_sub_mode().index());
    let noise_lbl =
        if simple_stereo { "L ↔ R".to_string() } else { reference.map(|c| st.label(c)).unwrap_or_default() };
    ui.set_noise_speaker(noise_lbl.into());

    // Compact summary shown when Setup is collapsed.
    let raw_mic = st.inputs.get(st.input).map(|d| d.name.as_str()).unwrap_or("No mic");
    let mic_name = if raw_mic == "Demo microphone (simulated room)" { "Demo mic (sim)" } else { raw_mic };
    let cal_tag = if st.calibration.is_some() { " · cal" } else { " · no cal" };
    let spk_tag = if simple_stereo {
        "Stereo L & R".to_string()
    } else {
        let n = st.enabled_channels().len();
        format!("{n} speaker{}", if n == 1 { "" } else { "s" })
    };
    let vol_tag = if st.level_ok { " · Vol OK" } else { "" };
    let fl = freq_limits::summary_badge(&st.settings);
    let fl_tag = if fl.is_empty() { String::new() } else { format!(" · {fl}") };
    ui.set_setup_summary(format!("{mic_name}{cal_tag} · {spk_tag}{vol_tag}{fl_tag}").into());

    // Simple stereo uses the sticky `Both | Left | Right` selector instead of per-take moved chips.
    let stereo_tune_avail = simple_stereo && active_n > 0 && st.sequence.is_none() && st.pending_mains.is_none();
    ui.set_stereo_tune_available(stereo_tune_avail);
    ui.set_stereo_tune_index(st.stereo_tune.index());
    let tune_banner = if stereo_tune_avail {
        match st.stereo_tune_channels() {
            Some((moved_ch, anchor_ch)) => format!(
                "Tuning {} · fast chirp-anchored sweep (~6 s, anchored on {}) · ranking on {}",
                st.role(moved_ch).name(),
                st.role(anchor_ch).name(),
                st.role(moved_ch).name()
            ),
            None => String::new(),
        }
    } else {
        String::new()
    };
    ui.set_stereo_tune_banner(tune_banner.into());

    // Moved chips for the next position (multichannel / 2.1 only; simple stereo uses `Both | L | R`).
    let moved_chs = if simple_stereo { Vec::new() } else { st.moved_chip_channels() };
    let vsub = st.virtual_sub_channel();
    let moved_all = !moved_chs.is_empty() && moved_chs.iter().all(|c| st.moved.contains(c));
    let moved: Vec<SpeakerItem> = moved_chs
        .into_iter()
        .map(|ch| {
            let is_vsub = ch == vsub && st.stereo_sub_mode().is_active();
            SpeakerItem {
                name: (if is_vsub { Role::Sub.short() } else { st.role(ch).short() }).into(),
                checked: st.moved.contains(&ch),
                is_ref: !is_vsub && reference == Some(ch),
                color: channel_color(ch),
                role_index: ch as i32,
            }
        })
        .collect();
    ui.set_moved_all_checked(moved_all);
    ui.set_moved_chips(model(moved));

    push_measure_prompts(ui, st, active_n, stereo_tune_avail);
}

fn push_measure_prompts(ui: &AppWindow, st: &State, active_n: usize, stereo_tune_avail: bool) {
    let order = st.measure_order();
    let settings = st.settings.plan_settings();
    let use_fast_tail = active_n > 0 && order.len() >= 2 && st.stereo_sub_mode() != StereoSubKind::Separated;
    let secs_full = MeasurementPlan::new(48_000, &order, &settings).map(|p| p.duration_s() + 1.5).unwrap_or(0.0);
    let secs = if use_fast_tail {
        MeasurementPlan::fast_tail(48_000, &order, &settings).map(|p| p.duration_s() + 1.5).unwrap_or(secs_full)
    } else {
        secs_full
    };
    let single_anchored_info = stereo_tune_avail.then(|| st.stereo_tune_channels()).flatten().and_then(|(m, a)| {
        st.single_anchor_baseline(m, a).and_then(|_| {
            MeasurementPlan::single_anchored(48_000, m, a, &settings).ok().map(|p| (m, a, p.duration_s() + 1.5))
        })
    });
    let names: Vec<String> = order.iter().map(|&c| st.role(c).short().to_string()).collect();
    let who = if names.len() <= 4 { names.join(", ") } else { format!("{} speakers", names.len()) };
    let points = st.settings.mic_points();
    let sep_mode = st.stereo_sub_mode() == StereoSubKind::Separated;
    let demo_21 = st.is_demo_stereo_sub();
    let mut stereo_prompt = String::new();
    let (title, detail, prompt) = if let Some(pending) = &st.pending_mains {
        let target_label = match pending.kind {
            Kind::NewPosition => format!("Position {}", st.next_position),
            Kind::Repeat { position, .. } => {
                st.positions.get(position).map_or_else(|| "position".to_string(), |p| p.name.clone())
            }
            Kind::Point { position, point } => {
                let name = st.positions.get(position).map_or("", |p| p.name.as_str());
                format!("{name} · {}", point.label)
            }
        };
        stereo_prompt = if demo_21 {
            "Step 2 of 2: mains captured. (Demo: the simulated subwoofer switches back ON automatically.) Press Measure."
                .to_string()
        } else {
            "Step 2 of 2: mains captured. Turn the subwoofer back ON (normal listening level) without moving the mic or speakers, then press Measure."
                .to_string()
        };
        (format!("Step 2/2: Sub ON · {target_label}"), format!("about {secs_full:.0} s · {who} + sub"), String::new())
    } else {
        match &st.sequence {
            Some(seq) => {
                let p = seq.current().copied().unwrap_or(seq.points[0]);
                let name = st.positions.get(seq.position).map_or("", |p| p.name.as_str());
                let base_prompt = mic_prompt(&p, st.is_demo());
                let seq_sep = st
                    .positions
                    .get(seq.position)
                    .is_some_and(|pos| pos.main().data.stereo_sub == StereoSubKind::Separated);
                if seq_sep {
                    stereo_prompt = if demo_21 {
                        format!("{base_prompt} Step 1 of 2 (Sub OFF): simulated sub mutes automatically.")
                    } else {
                        format!(
                            "{base_prompt} Step 1 of 2: turn the subwoofer's volume all the way down (or power it off — keep mains playing)."
                        )
                    };
                    (
                        format!("Point {}/{} (Step 1/2: Sub OFF) · {name}", seq.next + 1, seq.points.len()),
                        format!("about {secs_full:.0} s · mic {}", p.label),
                        String::new(),
                    )
                } else {
                    (
                        format!("Measure point {} of {} · {name}", seq.next + 1, seq.points.len()),
                        format!("about {secs:.0} s · mic {}", p.label),
                        base_prompt,
                    )
                }
            }
            None if order.is_empty() => (
                format!("Measure Position {}", st.next_position),
                "Tick at least one speaker".to_string(),
                String::new(),
            ),
            None if sep_mode && st.can_reuse_mains_baseline() => {
                stereo_prompt = "Sub-crawl shortcut: only Sub is marked as moved, so the mains-only pass will be reused automatically (keep the subwoofer ON)."
                    .to_string();
                (
                    format!("Measure Position {}", st.next_position),
                    format!("about {secs_full:.0} s · {who} (reusing mains pass)"),
                    String::new(),
                )
            }
            None if sep_mode => {
                stereo_prompt = if demo_21 {
                    "Step 1 of 2 (Sub OFF): measures mains alone, then Step 2 measures with the subwoofer on. (Demo: simulated sub mutes automatically for Step 1.)"
                        .to_string()
                } else {
                    "Step 1 of 2: turn the subwoofer's volume all the way down (or power it off — keep mains playing, don't change crossover settings), then press Measure."
                        .to_string()
                };
                let area = if points > 1 { format!(" · then {} more mic points", points - 1) } else { String::new() };
                (
                    format!("Measure Position {} (Step 1/2: Sub OFF)", st.next_position),
                    format!("about {secs_full:.0} s · {who} mains only{area}"),
                    String::new(),
                )
            }
            None if single_anchored_info.is_some() => {
                let (m, a, s_sec) = single_anchored_info.unwrap();
                (
                    format!("Measure {} · Position {}", st.role(m).name(), st.next_position),
                    format!("about {s_sec:.0} s · {} only (anchored on {})", st.role(m).name(), st.role(a).short()),
                    String::new(),
                )
            }
            None => {
                let area = if points > 1 { format!(" · then {} more mic points", points - 1) } else { String::new() };
                (
                    format!("Measure Position {}", st.next_position),
                    format!("about {secs:.0} s · {who}{area}"),
                    String::new(),
                )
            }
        }
    };
    ui.set_measure_title(title.into());
    ui.set_measure_detail(detail.into());
    ui.set_sequence_active(st.sequence.is_some());
    ui.set_sequence_prompt(prompt.into());
    push_sequence_guide(ui, st);
    ui.set_stereo_sub_pending(st.pending_mains.is_some());
    ui.set_stereo_sub_prompt(stereo_prompt.into());
    let repeat = st.selected.and_then(|s| st.positions.get(s)).filter(|p| !p.hidden);
    let idle_ready = st.sequence.is_none() && st.pending_mains.is_none();
    ui.set_can_repeat(repeat.is_some() && idle_ready);
    ui.set_repeat_label(repeat.map_or(String::new(), |p| format!("Repeat {}", p.name)).into());

    let can_verify = repeat.is_some_and(|p| p.points().len() == 1) && idle_ready;
    ui.set_can_verify_area(can_verify);
    ui.set_verify_area_label(repeat.map_or(String::new(), |p| format!("Verify 3 pts · {}", p.name)).into());

    let multi_n = st.positions.iter().filter(|p| !p.hidden && p.points().len() > 1).count();
    let single_n = st.positions.iter().filter(|p| !p.hidden && p.points().len() == 1).count();
    let can_rank = multi_n >= 2 && single_n >= 1 && idle_ready;
    ui.set_can_rank_finalists(can_rank);
    ui.set_rank_finalists_label(format!("Rank {multi_n} finalists (3-pt)").into());
}

pub(super) fn mic_prompt(p: &MicPoint, demo: bool) -> String {
    let how = if p.index == 0 {
        "Put the mic back at the seat".to_string()
    } else {
        let d = p.dx_m.abs().max(p.dy_m.abs());
        let dir = match p.index {
            1 => "to the LEFT of the seat",
            2 => "to the RIGHT of the seat",
            3 => "in FRONT of the seat (toward the speakers)",
            _ => "BEHIND the seat",
        };
        format!("Move the mic {} {dir}, same height, still pointing up", sph_core::units::short(d))
    };
    if demo {
        format!("{how}. (Demo: the simulated mic moves by itself.) Then press Measure.")
    } else {
        format!("{how}. Then press Measure.")
    }
}

fn sequence_guide_headline(point_index: usize, offset: &str) -> String {
    match point_index {
        0 => "Place mic at the seat (center)".to_string(),
        1 => format!("Move mic {offset} LEFT"),
        2 => format!("Move mic {offset} RIGHT"),
        3 => format!("Move mic {offset} FORWARD"),
        _ => format!("Move mic {offset} BACK"),
    }
}

fn push_sequence_guide(ui: &AppWindow, st: &State) {
    let m = ui.global::<crate::MeasureUi>();
    let Some(seq) = &st.sequence else {
        m.set_sequence_total(0);
        m.set_sequence_next_step(0);
        m.set_sequence_active_point(0);
        m.set_sequence_offset_label("".into());
        m.set_sequence_headline("".into());
        return;
    };
    let p = seq.current().copied().unwrap_or(seq.points[0]);
    let offset = sph_core::units::short(p.dx_m.abs().max(p.dy_m.abs()).max(st.settings.mic_spacing_m()));
    let headline = sequence_guide_headline(p.index, &offset);
    m.set_sequence_total(seq.points.len() as i32);
    m.set_sequence_next_step(seq.next as i32);
    m.set_sequence_active_point(p.index as i32);
    m.set_sequence_offset_label(offset.into());
    m.set_sequence_headline(headline.into());
}

pub(super) fn push_calibration(ui: &AppWindow, st: &State) {
    match &st.calibration {
        Some(c) => {
            ui.set_calibration_loaded(true);
            let sens = c.sens_factor_db.map(|s| format!(" · sens {s:+.2} dB")).unwrap_or_default();
            ui.set_calibration_label(format!("{}{sens}", c.summary()).into());
        }
        None => {
            ui.set_calibration_loaded(false);
            ui.set_calibration_label("Still fine for comparing positions.".into());
        }
    }
}

// ------------------------------------------------------------------------------------------
// Re-analysis
// ------------------------------------------------------------------------------------------

/// Re-assess (cheap: cached per position) and rank.
pub fn reevaluate(st: &mut State) {
    let opts = st.options();
    let cal = st.calibration.clone();
    let v = st.version;
    st.ranking = evaluate(&mut st.positions, cal.as_ref(), &opts, v);
}

/// Options or calibration changed: rebuild every take's report on a worker, then re-rank.
pub(crate) fn options_changed(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    st.version += 1;
    st.room.invalidate();
    if st.reanalysing || st.busy {
        // A session load, reanalysis, or measurement is running: re-analyse when it finishes.
        st.reanalyse_again = true;
        return;
    }
    if st.positions.is_empty() {
        drop(st);
        let st = shared.lock().unwrap();
        push_speakers(ui, &st);
        view::push_all(ui, &st);
        return;
    }
    if st.countdown.take().is_some() {
        ui.set_countdown_remaining(0);
    }
    // Flush any pending autosave BEFORE moving `st.positions` onto the worker so closing the
    // window mid-reanalysis cannot lose unsaved measurements or edits.
    if st.autosave_due.take().is_some() {
        super::autosave(&st);
    }
    st.reanalysing = true;
    st.busy = true;
    ui.set_busy(true);
    ui.set_reanalysing(true);
    let mut positions = std::mem::take(&mut st.positions);
    let opts = st.options();
    let cal = st.calibration.clone();
    let version = st.version;
    drop(st);
    let weak = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for p in &mut positions {
                for t in &mut p.takes {
                    t.rebuild(cal.as_ref(), &opts);
                }
                p.invalidate_caches();
            }
            // Links and carried distances depend on the speed of sound and the calibration.
            relink(&mut positions, cal.as_ref(), &opts);
            evaluate(&mut positions, cal.as_ref(), &opts, version)
        }));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let again = {
                let mut st = shared.lock().unwrap();
                st.positions = positions;
                if let Ok(ranking) = worked {
                    st.ranking = ranking;
                }
                st.reanalysing = false;
                st.busy = false;
                ui.set_busy(false);
                ui.set_reanalysing(false);
                if st.version != version {
                    st.reanalyse_again = true;
                }
                if view::active_count(&st) == 0 && !st.positions.is_empty() {
                    ui.set_stash_expanded(true);
                }
                view::push_all(&ui, &st);
                push_speakers(&ui, &st);
                std::mem::take(&mut st.reanalyse_again)
            };
            if again {
                options_changed(&ui, &shared);
            } else {
                view::maybe_compute_room(&ui, &shared);
            }
        });
    });
}

/// Recompute every take's link (and carried distances) in session order.
pub(super) fn relink(positions: &mut [Position], cal: Option<&Calibration>, opts: &Options) {
    for i in 0..positions.len() {
        for k in 0..positions[i].takes.len() {
            let prev = previous_for(positions, i, k);
            let (before, rest) = positions.split_at_mut(i);
            let (pos_takes_before, pos_takes_rest) = rest[0].takes.split_at_mut(k);
            let prev_take: Option<&Take> = match prev {
                Some((pi, pk)) if pi < i => before.get(pi).and_then(|p| p.takes.get(pk)),
                Some((pi, pk)) if pi == i && pk < k => pos_takes_before.get(pk),
                _ => None,
            };
            let t = &mut pos_takes_rest[0];
            t.link = None;
            if t.data.ref_distance_m.is_none() {
                t.distances.clear();
            }
            link_take(t, prev_take, cal, opts);
        }
    }
}

/// What take `k` of position `i` is compared with: for a new placement, the previous active
/// position's take at the same mic point; for a repeat, the first take at the same point.
pub(super) fn previous_for(positions: &[Position], i: usize, k: usize) -> Option<(usize, usize)> {
    let t = &positions[i].takes[k];
    match t.data.kind {
        TakeKind::Repeat => positions[i].takes[..k].iter().position(|x| x.data.point == t.data.point).map(|j| (i, j)),
        TakeKind::New => (0..i)
            .rev()
            .filter(|&pi| positions[i].hidden || !positions[pi].hidden)
            .find_map(|pi| positions[pi].takes.iter().position(|x| x.data.point == t.data.point).map(|j| (pi, j))),
        TakeKind::Point => None,
    }
}

#[cfg(test)]
mod tests {
    use super::sequence_guide_headline;

    #[test]
    fn sequence_guide_headline_covers_all_mic_pattern_directions() {
        assert_eq!(sequence_guide_headline(0, "30 cm"), "Place mic at the seat (center)");
        assert_eq!(sequence_guide_headline(1, "30 cm"), "Move mic 30 cm LEFT");
        assert_eq!(sequence_guide_headline(2, "30 cm"), "Move mic 30 cm RIGHT");
        assert_eq!(sequence_guide_headline(3, "12 in"), "Move mic 12 in FORWARD");
        assert_eq!(sequence_guide_headline(4, "12 in"), "Move mic 12 in BACK");
    }
}
