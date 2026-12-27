//! Contextual deep-link navigation between app tabs and specific Sound lab lessons.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, Model};

use super::catalog::LAB_COUNT;
use super::{controls_meta, LearningCtrl};
use crate::{AppWindow, Learning, MeasureUi, SetupSheetUi};

/// Clamp an incoming lab index from Slint into `0..LAB_COUNT`.
pub(super) fn clamp_lab_id(id: i32) -> usize {
    (id.max(0) as usize).min(LAB_COUNT.saturating_sub(1))
}

/// True when `mode` is a workspace Sound lab can navigate back to (`0..=3` or MCP `5`).
fn is_returnable_mode(mode: i32) -> bool {
    (0..=3).contains(&mode) || mode == 5
}

/// Human-readable back button label for a tab index (`0..=3`, `5`), or `""` if none.
pub(super) fn mode_back_label(mode: i32) -> &'static str {
    match mode {
        0 => "Back to Room planner",
        1 => "Back to Measure",
        2 => "Back to Tune (Bass & Subs)",
        3 => "Back to Tune (EQ & DSP)",
        5 => "Back to MCP",
        _ => "",
    }
}

/// Compute the pixel y-offset of `target_id` inside `Learning.filtered-labs` and request scroll.
pub(super) fn request_scroll(ui: &AppWindow, lab: usize) {
    let lg = ui.global::<Learning>();
    let items: Vec<_> = lg.get_filtered_labs().iter().collect();
    if let Some(y) = controls_meta::row_y_in_filtered(&items, lab as i32) {
        lg.set_scroll_row_y(y);
        lg.set_scroll_request(lg.get_scroll_request().wrapping_add(1));
    }
}

/// Dismiss top-level overlays that sit outside `app-mode` before revealing Sound lab.
fn dismiss_overlays(ui: &AppWindow) {
    ui.set_show_command_palette(false);
    ui.set_show_shortcuts_flag(false);
    ui.set_show_about_flag(false);
    ui.global::<SetupSheetUi>().set_open(false);
    ui.global::<MeasureUi>().set_target_scoring_open(false);
}

/// Pick the next visible lab id when stepping by `delta` (`-1` or `+1`) through `visible_ids`.
pub(super) fn step_visible_lab(visible_ids: &[i32], current: i32, delta: i32) -> Option<i32> {
    if visible_ids.is_empty() {
        return None;
    }
    match visible_ids.iter().position(|&id| id == current) {
        Some(pos) => {
            let next = (pos as isize + delta as isize).clamp(0, visible_ids.len() as isize - 1) as usize;
            Some(visible_ids[next])
        }
        None => Some(if delta < 0 { *visible_ids.last()? } else { visible_ids[0] }),
    }
}

pub(super) fn wire(ui: &AppWindow, ctrl: &Rc<RefCell<LearningCtrl>>) {
    let g = ui.global::<Learning>();

    let c = ctrl.clone();
    g.on_open_lab(move |id| {
        let (ui_opt, need_switch) = {
            let mut m = c.borrow_mut();
            let Some(ui) = m.ui.upgrade() else { return };
            let prev_mode = ui.get_app_mode();
            let next = clamp_lab_id(id);
            m.st.g_dragging = false;
            m.lab = next;

            if is_returnable_mode(prev_mode) {
                m.return_mode = Some(prev_mode);
            }
            let back_label = m.return_mode.map(mode_back_label).unwrap_or("Back to Room planner");
            let lg = ui.global::<Learning>();
            if !lg.get_filter_query().is_empty() {
                lg.set_filter_query("".into());
                controls_meta::push_filtered_lab_list(&ui, "", &m.pal());
            }
            lg.set_return_label(back_label.into());
            request_scroll(&ui, m.lab);

            if prev_mode == 4 {
                controls_meta::push_static_meta(&ui, m.lab, m.playing, &m.pal());
                m.push_controls(&ui);
                m.push_handles_fresh(&ui);
                m.render_frame(&ui);
                (Some(ui), false)
            } else {
                (Some(ui), true)
            }
        };
        // Dismiss overlays & switch mode after dropping `RefCell` borrow to avoid re-entrancy panic.
        if let Some(ui) = ui_opt {
            dismiss_overlays(&ui);
            if need_switch {
                ui.set_app_mode(4);
                ui.invoke_app_mode_changed(4);
            }
        }
    });

    let c = ctrl.clone();
    g.on_step_lab(move |delta| {
        let target = {
            let m = c.borrow();
            let Some(ui) = m.ui.upgrade() else { return };
            let lg = ui.global::<Learning>();
            let visible: Vec<i32> = lg.get_filtered_labs().iter().map(|it| it.id).collect();
            step_visible_lab(&visible, lg.get_selected_lab(), delta).map(|id| (ui, id))
        };
        if let Some((ui, id)) = target {
            let lg = ui.global::<Learning>();
            lg.invoke_select_lab(id);
            request_scroll(&ui, clamp_lab_id(id));
        }
    });

    let c = ctrl.clone();
    g.on_filter_query_changed(move |query| {
        let m = c.borrow();
        if let Some(ui) = m.ui.upgrade() {
            controls_meta::push_filtered_lab_list(&ui, &query, &m.pal());
        }
    });

    let c = ctrl.clone();
    g.on_go_back(move || {
        let (ui_opt, target) = {
            let mut m = c.borrow_mut();
            let target = m.return_mode.take().unwrap_or(0);
            let ui_opt = m.ui.upgrade();
            if let Some(ref ui) = ui_opt {
                ui.global::<Learning>().set_return_label("".into());
            }
            (ui_opt, target)
        };
        // Invoke mode switch after dropping `RefCell` borrow to avoid re-entrancy panic.
        if let Some(ui) = ui_opt {
            ui.set_app_mode(target);
            ui.invoke_app_mode_changed(target);
        }
    });
}

/// Record the workspace the user came from when entering Sound lab via TitleBar or Ctrl+5.
pub(super) fn on_enter_soundlab(m: &mut LearningCtrl, ui: &AppWindow, prev_mode: Option<i32>) {
    if m.return_mode.is_none() {
        if let Some(prev) = prev_mode.filter(|&p| is_returnable_mode(p)) {
            m.return_mode = Some(prev);
        }
    }
    let back_label = m.return_mode.map(mode_back_label).unwrap_or("Back to Room planner");
    ui.global::<Learning>().set_return_label(back_label.into());
}

/// Clear the deep-link return banner whenever the user leaves Sound lab.
pub(super) fn on_leave_soundlab(m: &mut LearningCtrl, ui: &AppWindow) {
    if m.return_mode.take().is_some() {
        ui.global::<Learning>().set_return_label("".into());
    }
}

#[cfg(test)]
mod tests {
    use super::super::catalog::{LABS, LAB_COUNT};
    use super::*;

    #[test]
    fn lab_ids_are_contiguous_zero_based() {
        assert_eq!(LABS.len(), LAB_COUNT);
        for (idx, meta) in LABS.iter().enumerate() {
            assert_eq!(meta.id, idx as i32, "LABS[{idx}] ({}) has non-contiguous id {}", meta.title, meta.id);
        }
    }

    #[test]
    fn clamp_and_back_label_cover_bounds() {
        assert_eq!(clamp_lab_id(-5), 0);
        assert_eq!(clamp_lab_id(0), 0);
        assert_eq!(clamp_lab_id(17), 17);
        assert_eq!(clamp_lab_id(999), LAB_COUNT - 1);

        assert_eq!(mode_back_label(0), "Back to Room planner");
        assert_eq!(mode_back_label(1), "Back to Measure");
        assert_eq!(mode_back_label(2), "Back to Tune (Bass & Subs)");
        assert_eq!(mode_back_label(3), "Back to Tune (EQ & DSP)");
        assert_eq!(mode_back_label(4), "");
        assert_eq!(mode_back_label(5), "Back to MCP");
        assert_eq!(mode_back_label(-1), "");
    }

    #[test]
    fn step_visible_lab_stays_within_filtered_matches() {
        assert_eq!(step_visible_lab(&[], 0, 1), None);
        assert_eq!(step_visible_lab(&[2, 7, 19], 2, -1), Some(2));
        assert_eq!(step_visible_lab(&[2, 7, 19], 2, 1), Some(7));
        assert_eq!(step_visible_lab(&[2, 7, 19], 19, 1), Some(19));
        assert_eq!(step_visible_lab(&[2, 7, 19], 19, -1), Some(7));
        // Current lab filtered out: Down picks first match, Up picks last match.
        assert_eq!(step_visible_lab(&[2, 7, 19], 0, 1), Some(2));
        assert_eq!(step_visible_lab(&[2, 7, 19], 0, -1), Some(19));
    }

    #[test]
    fn slint_lab_id_constants_match_catalog() {
        let expected: &[(&str, i32, &str)] = &[
            ("lab-ghost-speakers", 0, "Ghost Speakers"),
            ("lab-standing-waves", 1, "Standing Waves"),
            ("lab-room-ratios", 4, "Room Ratios"),
            ("lab-floor-bounce", 8, "Floor Bounce"),
            ("lab-room-flip-point", 9, "Room Flip Point"),
            ("lab-tweeter-ear-level", 10, "Tweeter Ear-Level"),
            ("lab-why-rugs-miss-bass", 11, "Why Rugs Miss Bass"),
            ("lab-sub-timing-phase", 13, "Sub Timing & Phase"),
            ("lab-sweet-spot", 15, "60° Sweet Spot"),
            ("lab-toe-in-beaming", 16, "Toe-In & Beaming"),
            ("lab-early-reflections", 17, "Early Reflections"),
            ("lab-fast-late-echo", 18, "Fast vs. Late Echo"),
            ("lab-bass-vs-objects", 19, "Bass vs. Objects"),
            ("lab-one-seat-vs-couch", 20, "One Seat vs. Couch"),
            ("lab-cut-vs-boost-eq", 21, "Cut vs. Boost EQ"),
            ("lab-panel-air-gap", 22, "Panel Air Gap"),
            ("lab-desk-console-bounce", 23, "Desk & Console Bounce"),
            ("lab-lifting-a-sub", 24, "Lifting a Sub"),
            ("lab-doors-glass-drapes", 25, "Doors, Glass & Drapes"),
            ("lab-sub-delay-distance", 26, "Sub Delay vs. Distance"),
            ("lab-house-curve-volume", 28, "House Curve & Volume"),
            ("lab-crossover-slopes", 29, "Crossover Slopes"),
            ("lab-smoothing-raw-sweeps", 38, "Smoothing & Raw Sweeps"),
        ];

        let api = include_str!("../../ui/soundlab_api.slint");
        for &(prop, id, title) in expected {
            let needle = format!("out property <int> {prop}: {id};");
            assert!(api.contains(&needle), "soundlab_api.slint missing expected constant: {needle}");
            assert_eq!(LABS[id as usize].title, title, "catalog title changed for {prop} ({id})");
        }
    }

    #[test]
    fn lab_topic_mapping_matches_catalog() {
        use sph_core::planner::LabTopic;
        let expected: &[(LabTopic, i32, &str)] = &[
            (LabTopic::GhostSpeakers, 0, "Ghost Speakers"),
            (LabTopic::StandingWaves, 1, "Standing Waves"),
            (LabTopic::TwoSubsVsOne, 2, "Two Subs vs. One"),
            (LabTopic::BackWallSofaTrap, 3, "Back-Wall Sofa Trap"),
            (LabTopic::RoomRatios, 4, "Room Ratios"),
            (LabTopic::PortWallGap, 5, "Port & Wall Gap"),
            (LabTopic::FloorBounce, 8, "Floor Bounce"),
            (LabTopic::WhyRugsMissBass, 11, "Why Rugs Miss Bass"),
            (LabTopic::StereoArrivalRace, 14, "Stereo Arrival Race"),
            (LabTopic::SweetSpot, 15, "60° Sweet Spot"),
            (LabTopic::EarlyReflections, 17, "Early Reflections"),
            (LabTopic::FastLateEcho, 18, "Fast vs. Late Echo"),
            (LabTopic::BassVsObjects, 19, "Bass vs. Objects"),
            (LabTopic::CutVsBoostEq, 21, "Cut vs. Boost EQ"),
            (LabTopic::PanelAirGap, 22, "Panel Air Gap"),
            (LabTopic::DeskConsoleBounce, 23, "Desk & Console Bounce"),
            (LabTopic::DoorsGlassDrapes, 25, "Doors, Glass & Drapes"),
            (LabTopic::AsymmetricWalls, 27, "Asymmetric Walls"),
            (LabTopic::HouseCurveVolume, 28, "House Curve & Volume"),
            (LabTopic::AbsorptionVsDiffusion, 35, "Absorption vs. Diffusion"),
        ];
        for &(topic, id, title) in expected {
            let mapped = crate::planner_view::lab_id_for_topic(topic);
            assert_eq!(mapped, id, "wrong lab id for {topic:?}");
            assert_eq!(LABS[mapped as usize].title, title, "catalog title changed for {topic:?} ({mapped})");
        }
    }

    #[test]
    fn lab_filter_matches_title_group_and_keeps_group_headers() {
        let pal = super::super::catalog::Pal::new(true);
        let all = controls_meta::build_filtered_labs("", &pal);
        assert_eq!(all.len(), LAB_COUNT);

        let sub_hits = controls_meta::build_filtered_labs("sub", &pal);
        assert!(!sub_hits.is_empty());
        assert!(sub_hits.len() < LAB_COUNT);
        assert!(!sub_hits[0].group.is_empty(), "first filtered lab should carry its group header");

        let none = controls_meta::build_filtered_labs("zzzznotalab", &pal);
        assert!(none.is_empty());
    }

    #[test]
    fn row_y_in_filtered_tracks_filtered_and_unfiltered_indices() {
        let pal = super::super::catalog::Pal::new(true);
        let all = controls_meta::build_filtered_labs("", &pal);
        let y0 = controls_meta::row_y_in_filtered(&all, 0).expect("lab 0 present");
        let y10 = controls_meta::row_y_in_filtered(&all, 10).expect("lab 10 present");
        assert!(y10 > y0);

        let sub_hits = controls_meta::build_filtered_labs("sub", &pal);
        let first_id = sub_hits[0].id;
        let last_id = sub_hits.last().unwrap().id;
        assert_eq!(controls_meta::row_y_in_filtered(&sub_hits, first_id), Some(20));
        assert!(controls_meta::row_y_in_filtered(&sub_hits, last_id).unwrap() > 20);
        assert_eq!(controls_meta::row_y_in_filtered(&sub_hits, -1), None);
    }
}
