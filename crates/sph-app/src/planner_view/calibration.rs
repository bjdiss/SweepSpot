//! Measure-to-Planner room calibration controller state, public apply API, and UI callbacks.

use super::{commit_edit, tip_actions, with_active, Controller};
use crate::{AppWindow, Planner};
use slint::ComponentHandle;
use sph_core::planner::{Layout, RoomCalibration};
use std::cell::RefCell;
use std::rc::Rc;

/// Apply a measurement-derived [`RoomCalibration`] to the active Room Planner layout as one
/// undoable edit. Returns a concise confirmation message for Measure's status bar.
pub fn apply_room_calibration(cal: RoomCalibration) -> Result<String, String> {
    let cal = cal.sanitized();
    let msg = format!(
        "Applied measured calibration (RT60 {:.2} s, fit ±{:.1} dB) to Room Planner.",
        cal.measured_rt60_s, cal.residual_db
    );
    let mut applied = false;
    with_active(|ctrl| {
        let tip = tip_actions::banner_tip(
            if cal.quality_kind() <= 2 { 1 } else { 2 },
            format!(
                "Calibrated from {} (RT60 {:.2} s, fit ±{:.1} dB). Ctrl+Z to undo.",
                if cal.source_position.is_empty() { "measurement" } else { &cal.source_position },
                cal.measured_rt60_s,
                cal.residual_db
            ),
            "Uses the measured low-frequency RT60 (adjusted for drawn treatment to avoid double-counting) and smooth per-role bass response shape.",
        );
        let cal_for_edit = cal.clone();
        commit_edit(&ctrl, Some(tip), move |c| {
            let mut next = cal_for_edit;
            if next.matches_room(c.layout.room) {
                let (base_rt, clamped) = sph_core::planner::solve_base_rt60_for_wall(
                    c.layout.room,
                    c.layout.wall_construction,
                    &c.layout.objects,
                    &c.layout.panel_types,
                    next.measured_rt60_s,
                );
                next.base_rt60_s = base_rt;
                next.rt60_clamped = clamped;
            }
            c.layout.calibration = Some(next);
            true
        });
        applied = true;
    });
    if applied {
        Ok(msg)
    } else {
        Err("Room Planner is not active.".into())
    }
}

pub(super) fn push_calibration_ui(p: &Planner<'_>, layout: &Layout) {
    p.set_wall_construction_index(layout.wall_construction.index());
    match &layout.calibration {
        None => {
            p.set_cal_present(false);
            p.set_cal_active(false);
            p.set_cal_source("".into());
            p.set_cal_rt60_text("".into());
            p.set_cal_residual_text("".into());
            p.set_cal_quality(0);
            p.set_cal_rt60_on(false);
            p.set_cal_curve_on(false);
            p.set_cal_has_curves(false);
            p.set_cal_room_mismatch(false);
            p.set_cal_rt60_clamped(false);
            p.set_cal_band_text("".into());
        }
        Some(cal) => {
            p.set_cal_present(true);
            p.set_cal_active(cal.is_active());
            p.set_cal_source(if cal.source_position.is_empty() {
                "Measurement".into()
            } else {
                cal.source_position.clone().into()
            });
            p.set_cal_rt60_text(format!("{:.2} s", cal.measured_rt60_s).into());
            p.set_cal_residual_text(format!("±{:.1} dB", cal.residual_db).into());
            p.set_cal_quality(cal.quality_kind());
            p.set_cal_rt60_on(cal.apply_rt60);
            p.set_cal_curve_on(cal.apply_curve);
            p.set_cal_has_curves(cal.has_curves());
            p.set_cal_room_mismatch(!cal.matches_room(layout.room));
            p.set_cal_rt60_clamped(cal.rt60_clamped);
            p.set_cal_band_text(format!("{:.0}–{:.0} Hz", cal.band_hz.0, cal.band_hz.1).into());
        }
    }
}

pub(super) fn connect(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    let weak = Rc::downgrade(ctrl);
    p.on_cal_toggle_rt60(move |on| {
        let Some(ctrl) = weak.upgrade() else { return };
        commit_edit(&ctrl, None, move |c| {
            let Some(cal) = c.layout.calibration.as_mut() else { return false };
            if cal.apply_rt60 == on {
                return false;
            }
            cal.apply_rt60 = on;
            true
        });
    });

    let weak = Rc::downgrade(ctrl);
    p.on_cal_toggle_curve(move |on| {
        let Some(ctrl) = weak.upgrade() else { return };
        commit_edit(&ctrl, None, move |c| {
            let Some(cal) = c.layout.calibration.as_mut() else { return false };
            if cal.apply_curve == on {
                return false;
            }
            cal.apply_curve = on;
            true
        });
    });

    let weak = Rc::downgrade(ctrl);
    p.on_cal_clear(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        commit_edit(
            &ctrl,
            Some(tip_actions::banner_tip(0, "Cleared measured room calibration (Ctrl+Z to undo).", "")),
            |c| c.layout.calibration.take().is_some(),
        );
    });

    let weak = Rc::downgrade(ctrl);
    p.on_wall_construction_chosen(move |idx| {
        let Some(ctrl) = weak.upgrade() else { return };
        let wall = sph_core::planner::WallConstruction::from_index(idx);
        commit_edit(&ctrl, None, move |c| {
            if c.layout.wall_construction == wall {
                return false;
            }
            c.layout.wall_construction = wall;
            true
        });
    });

    let weak = Rc::downgrade(ctrl);
    p.on_item_coupled_chosen(move |item_idx, space_idx| {
        let (Some(ctrl), Ok(idx)) = (weak.upgrade(), usize::try_from(item_idx)) else { return };
        let space = sph_core::coupled_space::CoupledSpace::from_index(space_idx);
        commit_edit(&ctrl, None, move |c| {
            let Some(k) = super::object_index(&c.layout, idx) else { return false };
            let o = &mut c.layout.objects[k];
            if !matches!(o.kind, sph_core::planner::ObjectKind::Opening | sph_core::planner::ObjectKind::Door)
                || o.coupled == space
            {
                return false;
            }
            o.coupled = space;
            true
        });
    });
}
