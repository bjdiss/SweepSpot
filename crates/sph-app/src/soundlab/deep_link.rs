//! Contextual deep-link navigation between app tabs and specific Sound lab lessons.

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;

use super::catalog::LAB_COUNT;
use super::{controls_meta, LearningCtrl};
use crate::{AppWindow, Learning};

/// Clamp an incoming lab index from Slint into `0..LAB_COUNT`.
pub(super) fn clamp_lab_id(id: i32) -> usize {
    (id.max(0) as usize).min(LAB_COUNT.saturating_sub(1))
}

/// Human-readable back button label for a tab index (`0..=3`), or `""` if none.
pub(super) fn mode_back_label(mode: i32) -> &'static str {
    match mode {
        0 => "Back to Room planner",
        1 => "Back to Measure",
        2 => "Back to Bass graphs",
        3 => "Back to Equalisation",
        _ => "",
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
            m.lab = next;

            if (0..=3).contains(&prev_mode) {
                m.return_mode = Some(prev_mode);
            }
            let back_label = m.return_mode.map(mode_back_label).unwrap_or("");
            let lg = ui.global::<Learning>();
            lg.set_return_label(back_label.into());
            lg.set_scroll_request(lg.get_scroll_request().wrapping_add(1));

            if prev_mode == 4 {
                controls_meta::push_static_meta(&ui, m.lab, m.playing, &m.pal());
                m.push_controls(&ui);
                m.push_handles_fresh(&ui);
                m.render_frame(&ui);
                (None, false)
            } else {
                (Some(ui), true)
            }
        };
        // Invoke mode switch after dropping `RefCell` borrow to avoid re-entrancy panic.
        if need_switch {
            if let Some(ui) = ui_opt {
                ui.set_app_mode(4);
                ui.invoke_app_mode_changed(4);
            }
        }
    });

    let c = ctrl.clone();
    g.on_go_back(move || {
        let (ui_opt, target) = {
            let mut m = c.borrow_mut();
            let target = m.return_mode.take();
            let ui_opt = m.ui.upgrade();
            if let Some(ref ui) = ui_opt {
                ui.global::<Learning>().set_return_label("".into());
            }
            (ui_opt, target)
        };
        // Invoke mode switch after dropping `RefCell` borrow to avoid re-entrancy panic.
        if let (Some(ui), Some(mode)) = (ui_opt, target) {
            ui.set_app_mode(mode);
            ui.invoke_app_mode_changed(mode);
        }
    });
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
        assert_eq!(mode_back_label(2), "Back to Bass graphs");
        assert_eq!(mode_back_label(3), "Back to Equalisation");
        assert_eq!(mode_back_label(4), "");
        assert_eq!(mode_back_label(-1), "");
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
}
