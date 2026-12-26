//! In-memory A/B reference analysis, delta formatting, bass overlay, and floor-plan ghosts.

use super::bass_panel::curve_path;
use super::SavedPlanner;
use crate::{Planner, PlannerCompareGhost};
use slint::{ModelRc, VecModel};
use sph_core::channels::Role;
use sph_core::freq_limits::RatingFreqLimits;
use sph_core::planner::{analyze, footprints_match, Analysis, Layout};

pub(crate) struct ActiveCompare {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) saved: SavedPlanner,
    pub(super) analysis: Analysis,
}

pub(super) struct CompareDiff {
    pub(super) name: String,
    pub(super) overall_delta: f32,
    pub(super) overall_delta_text: String,
    pub(super) ref_overall: f32,
    pub(super) bass_delta_text: String,
    pub(super) bass_delta_sign: i32,
    pub(super) consistency_delta_text: String,
    pub(super) consistency_delta_sign: i32,
    pub(super) image_delta_text: String,
    pub(super) image_delta_sign: i32,
    pub(super) boundary_delta_text: String,
    pub(super) boundary_delta_sign: i32,
    pub(super) reflections_delta_text: String,
    pub(super) reflections_delta_sign: i32,
    pub(super) rough_delta_text: String,
    pub(super) curve_commands: String,
    pub(super) curve_samples: Vec<f32>,
    pub(super) room_differs: bool,
    pub(super) ghosts: Vec<PlannerCompareGhost>,
}

pub(super) fn build_compare(
    id: String,
    name: String,
    saved: SavedPlanner,
    bass_shelf_db: f64,
    rating_limits: RatingFreqLimits,
) -> ActiveCompare {
    let mut ref_layout = saved.layout.clone();
    ref_layout.bass_shelf_db = bass_shelf_db;
    ref_layout.rating_limits = rating_limits.sanitized();
    let analysis = analyze(&ref_layout);
    ActiveCompare { id, name, saved, analysis }
}

fn fmt_score_delta(cur: Option<f64>, reference: Option<f64>) -> (String, i32) {
    let (Some(c), Some(r)) = (cur, reference) else { return (String::new(), 0) };
    let d = (c - r).round() as i32;
    if d == 0 {
        ("±0".into(), 0)
    } else if d > 0 {
        (format!("+{d}"), 1)
    } else {
        (format!("−{}", -d), -1)
    }
}

fn fmt_rough_delta(cur_db: f64, ref_db: f64) -> String {
    let d = cur_db - ref_db;
    if !d.is_finite() || d.abs() < 0.05 {
        "±0.0 dB".into()
    } else if d < 0.0 {
        format!("−{:.1} dB", -d)
    } else {
        format!("+{d:.1} dB")
    }
}

fn active_role_key(layout: &Layout, idx: usize) -> Option<(Role, usize)> {
    let sp = layout.speakers.get(idx)?;
    if sp.disabled {
        return None;
    }
    let occ = layout.speakers[..idx].iter().filter(|s| !s.disabled && s.role == sp.role).count();
    Some((sp.role, occ))
}

/// Build dashed reference ghosts on the floor plan for seat/speakers that moved more than 2 cm.
fn build_ghosts(ref_layout: &Layout, cur_layout: &Layout) -> Vec<PlannerCompareGhost> {
    if !footprints_match(ref_layout.room, cur_layout.room) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let dx_seat = cur_layout.seat.x - ref_layout.seat.x;
    let dy_seat = cur_layout.seat.y - ref_layout.seat.y;
    if dx_seat.hypot(dy_seat) > 0.02 {
        out.push(PlannerCompareGhost {
            x: ref_layout.seat.x as f32,
            y: ref_layout.seat.y as f32,
            cur_x: cur_layout.seat.x as f32,
            cur_y: cur_layout.seat.y as f32,
            kind: 0,
            label: "A Seat".into(),
            has_connector: true,
        });
    }
    for (ri, rsp) in ref_layout.speakers.iter().enumerate() {
        let Some(key) = active_role_key(ref_layout, ri) else { continue };
        let cur_match = cur_layout
            .speakers
            .iter()
            .enumerate()
            .find(|(ci, _)| active_role_key(cur_layout, *ci) == Some(key))
            .map(|(_, s)| s);
        let short = format!("A {}", rsp.role.short());
        match cur_match {
            Some(csp) => {
                let d = (csp.pos.x - rsp.pos.x).hypot(csp.pos.y - rsp.pos.y);
                if d > 0.02 {
                    out.push(PlannerCompareGhost {
                        x: rsp.pos.x as f32,
                        y: rsp.pos.y as f32,
                        cur_x: csp.pos.x as f32,
                        cur_y: csp.pos.y as f32,
                        kind: if rsp.role.is_sub() { 2 } else { 1 },
                        label: short.into(),
                        has_connector: true,
                    });
                }
            }
            None => {
                out.push(PlannerCompareGhost {
                    x: rsp.pos.x as f32,
                    y: rsp.pos.y as f32,
                    cur_x: rsp.pos.x as f32,
                    cur_y: rsp.pos.y as f32,
                    kind: if rsp.role.is_sub() { 2 } else { 1 },
                    label: short.into(),
                    has_connector: false,
                });
            }
        }
    }
    out
}

pub(super) fn compute_diff(
    cmp: &ActiveCompare,
    cur_layout: &Layout,
    cur_analysis: &Analysis,
    bass_view_mode: i32,
) -> CompareDiff {
    let ref_sc = &cmp.analysis.scores;
    let cur_sc = &cur_analysis.scores;
    let ref_overall = ref_sc.overall as f32;
    let overall_delta = (cur_sc.overall - ref_sc.overall) as f32;
    let (overall_delta_text, _) = fmt_score_delta(
        (!cur_layout.speakers.is_empty()).then_some(cur_sc.overall),
        (!cmp.saved.layout.speakers.is_empty()).then_some(ref_sc.overall),
    );
    let (bass_delta_text, bass_delta_sign) =
        fmt_score_delta(cur_sc.bass_band.map(|_| cur_sc.bass), ref_sc.bass_band.map(|_| ref_sc.bass));
    let (consistency_delta_text, consistency_delta_sign) = fmt_score_delta(cur_sc.consistency, ref_sc.consistency);
    let (image_delta_text, image_delta_sign) = fmt_score_delta(cur_sc.image, ref_sc.image);
    let (boundary_delta_text, boundary_delta_sign) = fmt_score_delta(
        cur_sc.boundary_available.then_some(cur_sc.boundary),
        ref_sc.boundary_available.then_some(ref_sc.boundary),
    );
    let (reflections_delta_text, reflections_delta_sign) = fmt_score_delta(cur_sc.reflections, ref_sc.reflections);
    let rough_delta_text = if cur_sc.bass_band.is_some() && ref_sc.bass_band.is_some() {
        fmt_rough_delta(cur_sc.rough_db, ref_sc.rough_db)
    } else {
        String::new()
    };

    // Match solo component curve by active `(Role, occurrence)` key; never fall back to Sum.
    let ref_curve: &[(f64, f64)] = if bass_view_mode >= 2 {
        cur_analysis
            .bass_components
            .get((bass_view_mode - 2) as usize)
            .and_then(|comp| active_role_key(cur_layout, comp.speaker_index))
            .and_then(|key| {
                cmp.analysis
                    .bass_components
                    .iter()
                    .find(|rc| active_role_key(&cmp.saved.layout, rc.speaker_index) == Some(key))
                    .map(|rc| rc.curve.as_slice())
            })
            .unwrap_or(&[])
    } else {
        &cmp.analysis.curve
    };
    let room_differs = !footprints_match(cmp.saved.layout.room, cur_layout.room);
    let ghosts = build_ghosts(&cmp.saved.layout, cur_layout);
    CompareDiff {
        name: cmp.name.clone(),
        overall_delta,
        overall_delta_text,
        ref_overall,
        bass_delta_text,
        bass_delta_sign,
        consistency_delta_text,
        consistency_delta_sign,
        image_delta_text,
        image_delta_sign,
        boundary_delta_text,
        boundary_delta_sign,
        reflections_delta_text,
        reflections_delta_sign,
        rough_delta_text,
        curve_commands: curve_path(ref_curve),
        curve_samples: if ref_curve.is_empty() {
            Vec::new()
        } else {
            crate::plot::sample_log_pairs(20.0, 250.0, ref_curve)
        },
        room_differs,
        ghosts,
    }
}

pub(super) fn push_compare_ui(p: &Planner<'_>, d: CompareDiff) {
    p.set_compare_active(true);
    p.set_compare_name(d.name.into());
    p.set_compare_ref_overall(d.ref_overall);
    p.set_compare_overall_delta(d.overall_delta);
    p.set_compare_overall_delta_text(d.overall_delta_text.into());
    p.set_compare_bass_delta(d.bass_delta_text.into());
    p.set_compare_bass_sign(d.bass_delta_sign);
    p.set_compare_consistency_delta(d.consistency_delta_text.into());
    p.set_compare_consistency_sign(d.consistency_delta_sign);
    p.set_compare_image_delta(d.image_delta_text.into());
    p.set_compare_image_sign(d.image_delta_sign);
    p.set_compare_boundary_delta(d.boundary_delta_text.into());
    p.set_compare_boundary_sign(d.boundary_delta_sign);
    p.set_compare_reflections_delta(d.reflections_delta_text.into());
    p.set_compare_reflections_sign(d.reflections_delta_sign);
    p.set_compare_rough_delta(d.rough_delta_text.into());
    p.set_compare_curve_commands(d.curve_commands.into());
    super::sync_model(p.get_compare_curve_samples(), |m| p.set_compare_curve_samples(m), d.curve_samples);
    p.set_compare_room_differs(d.room_differs);
    p.set_compare_ghosts(ModelRc::new(VecModel::from(d.ghosts)));
}

pub(super) fn clear_compare_ui(p: &Planner<'_>) {
    p.set_compare_active(false);
    p.set_compare_name("".into());
    p.set_compare_ref_overall(0.0);
    p.set_compare_overall_delta(0.0);
    p.set_compare_overall_delta_text("".into());
    p.set_compare_bass_delta("".into());
    p.set_compare_bass_sign(0);
    p.set_compare_consistency_delta("".into());
    p.set_compare_consistency_sign(0);
    p.set_compare_image_delta("".into());
    p.set_compare_image_sign(0);
    p.set_compare_boundary_delta("".into());
    p.set_compare_boundary_sign(0);
    p.set_compare_reflections_delta("".into());
    p.set_compare_reflections_sign(0);
    p.set_compare_rough_delta("".into());
    p.set_compare_curve_commands("".into());
    super::sync_model(p.get_compare_curve_samples(), |m| p.set_compare_curve_samples(m), Vec::new());
    p.set_compare_room_differs(false);
    p.set_compare_ghosts(ModelRc::new(VecModel::from(Vec::<PlannerCompareGhost>::new())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::planner::LayoutPreset;
    use sph_core::room::RoomDims;

    #[test]
    fn compare_diff_tracks_score_deltas_ghosts_and_room_mismatch() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let ref_layout = Layout::preset(room, LayoutPreset::StereoSub);
        let saved = SavedPlanner { layout: ref_layout.clone(), ..SavedPlanner::default() };
        let cmp = build_compare("s-1".into(), "Baseline".into(), saved, 4.0, RatingFreqLimits::default());

        // Identical layout yields zero deltas and no ghosts.
        let same_analysis = analyze(&ref_layout);
        let d_same = compute_diff(&cmp, &ref_layout, &same_analysis, 0);
        assert_eq!(d_same.overall_delta_text, "±0");
        assert!(!d_same.room_differs);
        assert!(d_same.ghosts.is_empty());
        assert!(!d_same.curve_commands.is_empty());
        assert_eq!(d_same.curve_samples.len(), 256);

        // Moving seat > 2 cm produces one seat ghost with connector.
        let mut moved = ref_layout.clone();
        moved.seat.y += 0.35;
        let moved_analysis = analyze(&moved);
        let d_moved = compute_diff(&cmp, &moved, &moved_analysis, 0);
        assert_eq!(d_moved.ghosts.len(), 1);
        assert_eq!(d_moved.ghosts[0].kind, 0);
        assert!(d_moved.ghosts[0].has_connector);

        // Different room dimensions set room_differs and suppress floating ghosts.
        let mut resized = moved.clone();
        resized.room = RoomDims::new(5.5, 6.0, 2.6);
        let resized_analysis = analyze(&resized);
        let d_resized = compute_diff(&cmp, &resized, &resized_analysis, 0);
        assert!(d_resized.room_differs);
        assert!(d_resized.ghosts.is_empty());
    }

    #[test]
    fn compare_solo_matches_by_role_and_tracks_delta_signs() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let ref_layout = Layout::preset(room, LayoutPreset::Stereo);
        let saved = SavedPlanner { layout: ref_layout.clone(), ..SavedPlanner::default() };
        let cmp = build_compare("s-1".into(), "Stereo".into(), saved, 4.0, RatingFreqLimits::default());

        // Add a sub to the live plan and solo it (index 2 in L, R, Sub): snapshot A lacks a sub,
        // so it must NOT fall back to overlaying snapshot A's combined Sum curve.
        let cur_layout = Layout::preset(room, LayoutPreset::StereoSub);
        let cur_analysis = analyze(&cur_layout);
        let sub_slot = cur_analysis
            .bass_components
            .iter()
            .position(|c| cur_layout.speakers[c.speaker_index].role.is_sub())
            .expect("sub component");
        let d_solo = compute_diff(&cmp, &cur_layout, &cur_analysis, (sub_slot + 2) as i32);
        assert!(d_solo.curve_commands.is_empty(), "missing solo component must not overlay Sum");
        assert!(d_solo.curve_samples.is_empty());

        // Delta sign must agree with rounded integer text (`±0` -> 0, `+` -> 1, `−` -> -1).
        assert_eq!(fmt_score_delta(Some(70.49), Some(70.0)), ("±0".into(), 0));
        assert_eq!(fmt_score_delta(Some(72.0), Some(70.0)), ("+2".into(), 1));
        assert_eq!(fmt_score_delta(Some(68.0), Some(70.0)), ("−2".into(), -1));

        // Changing bay drapes alone must not mark room_differs.
        let bay_a = sph_core::room::Bay::new(sph_core::room::SlopeWall::Back);
        let mut bay_b = bay_a;
        bay_b.glass.drapes = sph_core::planner::Drapes::Heavy;
        let ra = RoomDims::new(4.5, 6.6, 2.6).with_bay(Some(bay_a));
        let rb = RoomDims::new(4.5, 6.6, 2.6).with_bay(Some(bay_b));
        assert!(footprints_match(ra, rb));
    }
}
