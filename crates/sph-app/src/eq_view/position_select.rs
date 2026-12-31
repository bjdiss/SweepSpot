//! Measured-position selection modes and Active Source Banner metadata for the Equalisation tab.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::State;
use crate::model::Position;
use crate::view;
use crate::{AppWindow, EqStudio};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Stable content fingerprint derived from a position's first take so locked selections survive
/// deletion, insertion, reordering, renaming, and repeat/point takes without raw index drift.
pub(crate) fn position_fingerprint(pos: &Position) -> u64 {
    let mut h = DefaultHasher::new();
    if let Some(t0) = pos.takes.first() {
        let m = &t0.data.measurement;
        t0.data.provenance.unix_time.hash(&mut h);
        m.fs.to_bits().hash(&mut h);
        m.latency_s.to_bits().hash(&mut h);
        m.input_peak_dbfs.to_bits().hash(&mut h);
        m.clock_drift_ppm.to_bits().hash(&mut h);
        m.reference_channel.hash(&mut h);
        m.speakers.len().hash(&mut h);
        if let Some(sp) = m.speakers.first() {
            sp.channel.hash(&mut h);
            sp.delay_s.to_bits().hash(&mut h);
            sp.peak_amplitude.to_bits().hash(&mut h);
            sp.ir.len().hash(&mut h);
            let step = (sp.ir.len() / 8).max(1);
            for i in (0..sp.ir.len()).step_by(step).take(8) {
                sp.ir[i].to_bits().hash(&mut h);
            }
        }
    }
    h.finish()
}

/// Remap a stored `(index, fingerprint)` pair after positions are added, removed, or reordered.
/// Returns `None` if the locked position itself is no longer active.
pub(crate) fn remap_pos_id_by_fp(
    st: &State,
    active_ids: &[usize],
    stored_id: Option<usize>,
    stored_fp: Option<u64>,
) -> Option<usize> {
    if let Some(fp) = stored_fp {
        if let Some(id) = stored_id.filter(|id| active_ids.contains(id)) {
            if st.positions.get(id).is_some_and(|p| position_fingerprint(p) == fp) {
                return Some(id);
            }
        }
        return active_ids
            .iter()
            .copied()
            .find(|&id| st.positions.get(id).is_some_and(|p| position_fingerprint(p) == fp));
    }
    stored_id.filter(|id| active_ids.contains(id))
}

/// Strategy used in Measured EQ mode to choose which measured position to equalise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum MeasuredSelectMode {
    /// Mirror whichever position is currently selected in the Measure tab (falls back to Latest).
    #[default]
    Selected,
    /// Automatically track the ranked #1 best position in Measure (falls back to Selected → Latest).
    Best,
    /// Automatically track the most recently recorded active position.
    Latest,
    /// Stay locked to the position manually picked by the user in the EQ tab.
    Manual,
}

impl MeasuredSelectMode {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::Best,
            2 => Self::Latest,
            3 => Self::Manual,
            _ => Self::Selected,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Selected => 0,
            Self::Best => 1,
            Self::Latest => 2,
            Self::Manual => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Selected => "Selected",
            Self::Best => "Best",
            Self::Latest => "Latest",
            Self::Manual => "Manual",
        }
    }
}

/// Lightweight projection of active measured positions for pure resolution and banner formatting.
#[derive(Clone, Debug)]
pub(super) struct PosEntry {
    pub id: usize,
    pub name: String,
    pub score: Option<f64>,
    pub takes: usize,
}

/// Lightweight snapshot of Measure tab state needed by the Equalizer position selector.
#[derive(Clone, Debug)]
pub(super) struct MeasureSnapshot {
    pub active: Vec<PosEntry>,
    pub selected: Option<usize>,
    pub best: Option<usize>,
}

impl MeasureSnapshot {
    pub fn from_state(st: &State) -> Self {
        let active_ids = view::active_indices(st);
        let active = active_ids
            .iter()
            .map(|&id| {
                let p = &st.positions[id];
                let score = p.eval.as_ref().and_then(|ev| {
                    let s = ev.full_assessment.as_ref().unwrap_or(&ev.assessment).score;
                    s.is_finite().then_some(s)
                });
                PosEntry { id, name: p.name.clone(), score, takes: p.takes.len() }
            })
            .collect();
        let selected = st.selected.filter(|id| active_ids.contains(id));
        let best = view::best_index(st).filter(|id| active_ids.contains(id));
        Self { active, selected, best }
    }
}

/// Resolved source & position metadata pushed to the EQ workspace banner and left rail.
#[derive(Clone, Debug)]
pub(super) struct ResolvedSourceInfo {
    pub is_measured: bool,
    pub dropdown_index: i32,
    pub position_names: Vec<String>,
    pub measured_count: i32,
    pub has_best_rank: bool,
    pub select_mode: MeasuredSelectMode,
    pub title: String,
    pub badge: String,
    pub meta: String,
    pub short_label: String,
}

/// Resolve the active measured position index according to the chosen follow mode.
pub(super) fn resolve_measured_pos_id(
    snap: &MeasureSnapshot,
    mode: MeasuredSelectMode,
    manual_id: Option<usize>,
) -> Option<usize> {
    if snap.active.is_empty() {
        return None;
    }
    let contains = |id: usize| snap.active.iter().any(|p| p.id == id);
    let selected = snap.selected.filter(|&id| contains(id));
    let best = snap.best.filter(|&id| contains(id));
    let latest = snap.active.last().map(|p| p.id);

    match mode {
        MeasuredSelectMode::Selected => selected.or(latest),
        MeasuredSelectMode::Best => best.or(selected).or(latest),
        MeasuredSelectMode::Latest => latest,
        MeasuredSelectMode::Manual => manual_id.filter(|&id| contains(id)).or(selected).or(latest),
    }
}

/// Compute 1-based rank of `pos_id` among active evaluated positions (by assessment score descending).
fn rank_of_position(snap: &MeasureSnapshot, pos_id: usize) -> Option<usize> {
    if snap.active.len() < 2 {
        return None;
    }
    if snap.best == Some(pos_id) {
        return Some(1);
    }
    let mut scored: Vec<(usize, f64)> = snap.active.iter().filter_map(|p| p.score.map(|s| (p.id, s))).collect();
    if scored.len() < 2 {
        return None;
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.iter().position(|&(id, _)| id == pos_id).map(|i| i + 1)
}

/// Build display metadata for the Active Source Banner and left rail summary.
pub(super) fn build_source_info(
    snap: &MeasureSnapshot,
    source_mode: i32,
    select_mode: MeasuredSelectMode,
    resolved_pos_id: Option<usize>,
    planner_source_name: Option<&str>,
) -> ResolvedSourceInfo {
    let position_names: Vec<String> = snap.active.iter().map(|p| p.name.clone()).collect();
    let measured_count = snap.active.len() as i32;
    let has_best_rank = snap.best.is_some();
    let dropdown_index = resolved_pos_id.and_then(|id| snap.active.iter().position(|p| p.id == id)).unwrap_or(0) as i32;

    if source_mode == 1 && !snap.active.is_empty() {
        let pos_id = resolved_pos_id.or_else(|| snap.active.last().map(|p| p.id));
        let pos = pos_id.and_then(|id| snap.active.iter().find(|p| p.id == id));
        let name = pos.map_or_else(|| "Measured position".to_string(), |p| p.name.clone());
        let rank = pos_id.and_then(|id| rank_of_position(snap, id));
        let score = pos.and_then(|p| p.score);
        let takes = pos.map_or(0, |p| p.takes);

        let badge = match rank {
            Some(1) => "MEASURED · #1 BEST".to_string(),
            Some(r) => format!("MEASURED · #{r} of {measured_count}"),
            None => "MEASURED".to_string(),
        };

        let mut parts: Vec<String> = Vec::new();
        if let Some(s) = score {
            parts.push(format!("Score {s:.0}"));
        }
        if takes > 0 {
            parts.push(format!("{takes} {}", if takes == 1 { "take" } else { "takes" }));
        }
        let follow_note = match select_mode {
            MeasuredSelectMode::Best if !has_best_rank => "Best (needs 2+ positions)".to_string(),
            other => format!("Follow: {}", other.label()),
        };
        parts.push(follow_note);

        let short_label = format!("Measured · {name}");
        return ResolvedSourceInfo {
            is_measured: true,
            dropdown_index,
            position_names,
            measured_count,
            has_best_rank,
            select_mode,
            title: name,
            badge,
            meta: parts.join(" · "),
            short_label,
        };
    }

    let raw_planner = planner_source_name.unwrap_or("Room planner").trim();
    let title = raw_planner
        .strip_prefix("Room planner · ")
        .or_else(|| raw_planner.strip_prefix("Room planner: "))
        .unwrap_or(raw_planner)
        .to_string();
    let meta = if measured_count > 0 {
        format!(
            "Live room simulation · {measured_count} measured {} ready",
            if measured_count == 1 { "position" } else { "positions" }
        )
    } else {
        "Live room modal simulation (no microphone needed)".to_string()
    };

    ResolvedSourceInfo {
        is_measured: false,
        dropdown_index,
        position_names,
        measured_count,
        has_best_rank,
        select_mode,
        title,
        badge: "SIMULATED · ROOM PLANNER".to_string(),
        meta,
        short_label: raw_planner.to_string(),
    }
}

/// Push the resolved source & position state into the `EqStudio` Slint global.
pub(super) fn push_source_info(ui: &AppWindow, info: &ResolvedSourceInfo) {
    let studio = ui.global::<EqStudio>();
    let names: Vec<SharedString> = info.position_names.iter().map(|s| SharedString::from(s.as_str())).collect();
    studio.set_has_measured(info.measured_count > 0);
    studio.set_measured_positions(ModelRc::new(VecModel::from(names)));
    studio.set_measured_position_index(info.dropdown_index);
    studio.set_measured_count(info.measured_count);
    studio.set_has_best_rank(info.has_best_rank);
    studio.set_measured_select_mode(info.select_mode.index());
    studio.set_source_is_measured(info.is_measured);
    studio.set_source_title(SharedString::from(info.title.as_str()));
    studio.set_source_badge(SharedString::from(info.badge.as_str()));
    studio.set_source_meta(SharedString::from(info.meta.as_str()));
    studio.set_source_label(SharedString::from(info.short_label.as_str()));
}

#[cfg(test)]
mod tests {
    use super::{build_source_info, resolve_measured_pos_id, MeasureSnapshot, MeasuredSelectMode, PosEntry};

    fn three_pos_snap() -> MeasureSnapshot {
        MeasureSnapshot {
            active: vec![
                PosEntry { id: 0, name: "Pos 1".into(), score: Some(72.0), takes: 1 },
                PosEntry { id: 1, name: "Pos 2".into(), score: Some(89.0), takes: 2 },
                PosEntry { id: 2, name: "Pos 3".into(), score: Some(81.0), takes: 1 },
            ],
            selected: Some(0),
            best: Some(1),
        }
    }

    #[test]
    fn resolves_selected_best_latest_and_manual_modes() {
        let snap = three_pos_snap();
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Selected, Some(2)), Some(0));
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Best, Some(0)), Some(1));
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Latest, Some(0)), Some(2));
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Manual, Some(2)), Some(2));
        // Manual falls back to selected when manual_id is missing or hidden
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Manual, Some(99)), Some(0));
    }

    #[test]
    fn selected_mode_falls_back_to_latest_when_none_selected() {
        let mut snap = three_pos_snap();
        snap.selected = None;
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Selected, None), Some(2));
    }

    #[test]
    fn best_mode_falls_back_gracefully_with_single_position() {
        let snap = MeasureSnapshot {
            active: vec![PosEntry { id: 4, name: "Only Spot".into(), score: Some(78.0), takes: 1 }],
            selected: Some(4),
            best: None,
        };
        assert_eq!(resolve_measured_pos_id(&snap, MeasuredSelectMode::Best, None), Some(4));
        let info = build_source_info(&snap, 1, MeasuredSelectMode::Best, Some(4), None);
        assert!(info.is_measured);
        assert!(!info.has_best_rank);
        assert_eq!(info.title, "Only Spot");
        assert!(info.meta.contains("needs 2+ positions"));
    }

    #[test]
    fn source_banner_formats_measured_leader_and_simulated_planner() {
        let snap = three_pos_snap();
        let meas = build_source_info(&snap, 1, MeasuredSelectMode::Best, Some(1), None);
        assert!(meas.is_measured);
        assert_eq!(meas.badge, "MEASURED · #1 BEST");
        assert_eq!(meas.title, "Pos 2");
        assert!(meas.meta.contains("Score 89"));
        assert!(meas.meta.contains("2 takes"));
        assert!(meas.meta.contains("Follow: Best"));

        let rank2 = build_source_info(&snap, 1, MeasuredSelectMode::Latest, Some(2), None);
        assert_eq!(rank2.badge, "MEASURED · #2 of 3");

        let sim =
            build_source_info(&snap, 0, MeasuredSelectMode::Selected, Some(0), Some("Room planner · 5.0×4.0×2.6 m"));
        assert!(!sim.is_measured);
        assert_eq!(sim.badge, "SIMULATED · ROOM PLANNER");
        assert_eq!(sim.title, "5.0×4.0×2.6 m");
        assert!(sim.meta.contains("3 measured positions ready"));
    }
}
