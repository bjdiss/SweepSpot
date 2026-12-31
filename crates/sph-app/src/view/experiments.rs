//! View projections for experiment tracking, filtering/grouping, change diffs, and bass-mode coach.

use crate::app::{model, State};
use crate::model::Position;
use crate::{AppWindow, BassModeChip, HintItem, MeasureUi};
use slint::{ComponentHandle, SharedString};
use sph_core::experiment::{
    diff_experiments, extract_bass_problems, filter_matches, revision_badge, CANONICAL_CHANGE_TAGS,
};
use sph_core::planner::Layout;
use std::collections::BTreeSet;

/// Unique room revision names present in active positions (sorted alphabetically).
pub fn experiment_revision_filter_values(st: &State) -> Vec<String> {
    let mut set = BTreeSet::new();
    for p in st.positions.iter().filter(|p| !p.hidden) {
        if let Some(name) =
            p.experiment.room_revision.as_ref().map(|r| r.snapshot_name.trim()).filter(|s| !s.is_empty())
        {
            set.insert(name.to_string());
        }
    }
    set.into_iter().collect()
}

/// Active position indices matching the current search query, room-revision filter, and tag
/// filter, optionally grouped stably by room revision.
pub fn filtered_sorted_indices(st: &State) -> Vec<usize> {
    let mut out: Vec<usize> = st
        .positions
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            !p.hidden
                && filter_matches(
                    &p.name,
                    &p.note,
                    &p.experiment,
                    &st.pos_filter_query,
                    &st.pos_filter_revision,
                    &st.pos_filter_tag,
                )
        })
        .map(|(i, _)| i)
        .collect();
    if st.pos_group_by_revision {
        out.sort_by(|&a, &b| {
            let ra = st.positions[a]
                .experiment
                .room_revision
                .as_ref()
                .map(|r| r.snapshot_name.trim())
                .filter(|s| !s.is_empty());
            let rb = st.positions[b]
                .experiment
                .room_revision
                .as_ref()
                .map(|r| r.snapshot_name.trim())
                .filter(|s| !s.is_empty());
            match (ra, rb) {
                (Some(x), Some(y)) => x.cmp(y).then_with(|| a.cmp(&b)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.cmp(&b),
            }
        });
    }
    out
}

pub fn push_filter_options(ui: &AppWindow, st: &State) {
    let mg = ui.global::<MeasureUi>();
    let revs = experiment_revision_filter_values(st);
    let mut rev_opts: Vec<SharedString> = vec!["All rooms".into()];
    let mut rev_idx = 0_i32;
    for (k, r) in revs.iter().enumerate() {
        rev_opts.push(r.clone().into());
        if !st.pos_filter_revision.is_empty() && r.eq_ignore_ascii_case(&st.pos_filter_revision) {
            rev_idx = (k + 1) as i32;
        }
    }
    mg.set_filter_revision_options(model(rev_opts));
    mg.set_filter_revision_index(rev_idx);

    let mut tag_opts: Vec<SharedString> = vec!["All tags".into()];
    let mut tag_idx = 0_i32;
    for (k, t) in CANONICAL_CHANGE_TAGS.iter().enumerate() {
        tag_opts.push((*t).into());
        if !st.pos_filter_tag.is_empty() && t.eq_ignore_ascii_case(&st.pos_filter_tag) {
            tag_idx = (k + 1) as i32;
        }
    }
    mg.set_filter_tag_options(model(tag_opts));
    mg.set_filter_tag_index(tag_idx);
    mg.set_group_by_revision(st.pos_group_by_revision);
}

pub fn revision_badge_for(p: &Position) -> String {
    p.experiment.room_revision.as_ref().map(revision_badge).unwrap_or_default()
}

pub fn tags_summary_for(p: &Position) -> String {
    p.experiment.change_tags.join(" · ")
}

/// Push the selected position's room-revision link, tags, and settings to `MeasureUi`.
pub fn push_selected_experiment_context(ui: &AppWindow, st: &State, pos: &Position) {
    let mg = ui.global::<MeasureUi>();
    let (rev_label, has_layout) = match pos.experiment.room_revision.as_ref() {
        Some(r) => {
            let lbl = if r.modified { format!("{} (modified)", r.snapshot_name) } else { r.snapshot_name.clone() };
            let has = r.layout_hash.as_ref().is_some_and(|h| st.room_revisions.contains_key(h));
            (lbl, has)
        }
        None => (String::new(), false),
    };
    mg.set_current_room_rev_label(rev_label.into());
    mg.set_current_has_room_layout(has_layout);
    mg.set_current_system_settings(pos.experiment.system_settings.clone().into());
    mg.set_current_software_settings(pos.experiment.software_settings.clone().into());
    let flags: Vec<bool> = CANONICAL_CHANGE_TAGS.iter().map(|t| pos.experiment.has_tag(t)).collect();
    mg.set_current_change_tags(model(flags));
    mg.set_current_is_baseline(pos.experiment.pinned_baseline);
    mg.set_current_is_imported(pos.experiment.imported_ref);
}

/// Diff two positions' experiment metadata and frozen Room Planner layouts.
pub fn experiment_change_hints(st: &State, sel: usize, ref_idx: Option<usize>) -> Vec<HintItem> {
    let Some(ref_i) = ref_idx.filter(|&i| i != sel && i < st.positions.len()) else {
        return Vec::new();
    };
    let cur = &st.positions[sel];
    let prev = &st.positions[ref_i];
    let parse_layout = |p: &Position| -> Option<Layout> {
        let hash = p.experiment.room_revision.as_ref()?.layout_hash.as_ref()?;
        let json = st.room_revisions.get(hash)?;
        serde_json::from_str(json).ok()
    };
    let cur_lay = parse_layout(cur);
    let prev_lay = parse_layout(prev);
    diff_experiments(&cur.experiment, &prev.experiment, cur_lay.as_ref(), prev_lay.as_ref())
        .into_iter()
        .map(|text| HintItem { kind: 0, text: text.into() })
        .collect()
}

/// Populate clickable Bass Mode Coach chips (EQ-friendly peaks vs Placement-only nulls) beneath
/// the Measure Response / System plot.
pub fn push_bass_mode_coach(ui: &AppWindow, st: &State, sel: usize, cmp_idx: Option<usize>) {
    let mg = ui.global::<MeasureUi>();
    let Some(pos) = st.positions.get(sel) else {
        mg.set_bass_mode_chips(model(Vec::new()));
        return;
    };
    let opts = st.options();
    let target = opts.report.target;
    let Some((freqs, mag)) = position_bass_curve(pos) else {
        mg.set_bass_mode_chips(model(Vec::new()));
        return;
    };
    let target_db: Vec<f64> = freqs.iter().map(|&f| target.db_at(f)).collect();
    // Normalize curve to median over 40..=160 Hz so relative peaks/nulls are accurate regardless of SPL.
    let norm = median_in_band(&freqs, &mag, 40.0, 160.0) - median_in_band(&freqs, &target_db, 40.0, 160.0);
    let norm_mag: Vec<f64> = mag.iter().map(|v| v - norm).collect();

    let probs = extract_bass_problems(&freqs, &norm_mag, &target_db);
    let cmp_curve = cmp_idx.filter(|&i| i != sel).and_then(|i| st.positions.get(i)).and_then(position_bass_curve).map(
        |(cf, cm)| {
            let ct: Vec<f64> = cf.iter().map(|&f| target.db_at(f)).collect();
            let cn = median_in_band(&cf, &cm, 40.0, 160.0) - median_in_band(&cf, &ct, 40.0, 160.0);
            let cnm: Vec<f64> = cm.iter().map(|v| v - cn).collect();
            (cf, cnm)
        },
    );

    let chips: Vec<BassModeChip> = probs
        .into_iter()
        .map(|p| {
            let delta_text = if let Some((cf, cm)) = &cmp_curve {
                let before = interp_at(cf, cm, p.freq_hz);
                let after = interp_at(&freqs, &norm_mag, p.freq_hz);
                if before.is_finite() && after.is_finite() {
                    let improvement = before.abs() - after.abs();
                    if improvement.abs() >= 0.8 {
                        format!("{:+.0} dB", after - before)
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            BassModeChip {
                freq_hz: p.freq_hz as f32,
                label: p.label.into(),
                kind: if p.is_null { 1 } else { 0 },
                delta_text: delta_text.into(),
                tip: p.advice.into(),
            }
        })
        .collect();
    mg.set_bass_mode_chips(model(chips));
}

fn position_bass_curve(pos: &Position) -> Option<(Vec<f64>, Vec<f64>)> {
    let r = pos.report();
    // Average across non-sub front mains (or all speakers if subs only).
    let refs: Vec<_> = r.speakers.iter().filter(|s| !s.is_sub).collect();
    let use_sp = if refs.is_empty() { r.speakers.iter().collect() } else { refs };
    let first = use_sp.first()?;
    let n = r.grid.len().min(first.curve_db.len());
    if n < 5 {
        return None;
    }
    let mut freqs = Vec::new();
    let mut mag = Vec::new();
    for (i, &f) in r.grid[..n].iter().enumerate() {
        if !(20.0..=260.0).contains(&f) {
            continue;
        }
        let mut sum = 0.0;
        let mut cnt = 0;
        for sp in &use_sp {
            if let Some(&v) = sp.curve_db.get(i) {
                if v.is_finite() {
                    sum += v;
                    cnt += 1;
                }
            }
        }
        if cnt > 0 {
            freqs.push(f);
            mag.push(sum / cnt as f64);
        }
    }
    (freqs.len() >= 5).then_some((freqs, mag))
}

fn median_in_band(freqs: &[f64], vals: &[f64], lo: f64, hi: f64) -> f64 {
    let mut v: Vec<f64> =
        freqs.iter().zip(vals).filter(|(&f, &x)| (lo..=hi).contains(&f) && x.is_finite()).map(|(_, &x)| x).collect();
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn interp_at(freqs: &[f64], vals: &[f64], f: f64) -> f64 {
    for w in freqs.windows(2).zip(vals.windows(2)) {
        let (fs, vs) = w;
        if fs[0] <= f && f <= fs[1] && fs[1] > fs[0] {
            let t = (f - fs[0]) / (fs[1] - fs[0]);
            return vs[0] + t * (vs[1] - vs[0]);
        }
    }
    f64::NAN
}
