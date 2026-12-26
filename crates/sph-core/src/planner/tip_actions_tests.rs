//! Unit tests for interactive tip spotlights, 1-click actions, and payoff score estimation.

use super::*;
use crate::acoustics::{simulate, SimOptions};
use crate::channels::Role;
use crate::room::{Bay, Point3, RoomDims, SlopeWall};
use crate::score::EqPlan;
use std::sync::atomic::AtomicBool;

#[test]
fn seat_near_back_wall_gets_move_out_action_and_preview_arrow() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    lay.seat.y = 5.65; // 35 cm from back wall
    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("behind it")).expect("back-wall tip");
    let spot = tip.spotlight.as_ref().expect("spotlight");
    assert!(spot.seat);
    assert!(spot.point.is_some());
    assert!(spot.segments.iter().any(|s| s.arrow));

    let act = tip.action.as_ref().expect("MoveSeat action");
    assert!(matches!(act, TipAction::MoveSeat { .. }), "got {act:?}");
    let next = preview_layout_for_action(&lay, act).expect("preview layout");
    assert!(6.0 - next.seat.y >= 1.0, "expected >= 1.0 m from back wall, got {}", 6.0 - next.seat.y);
    let after = analyze(&next);
    assert!(!after.tips.iter().any(|t| t.text.contains("behind it")));
}

#[test]
fn swapped_left_right_gets_swap_action_that_fixes_channels() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let lx = lay.speakers[0].pos.x;
    let rx = lay.speakers[1].pos.x;
    lay.speakers[0].pos.x = rx;
    lay.speakers[1].pos.x = lx;

    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("Left is on your right")).expect("swap tip");
    assert_eq!(tip.action, Some(TipAction::SwapLeftRight));
    let spot = tip.spotlight.as_ref().expect("spotlight");
    assert_eq!(spot.speakers.len(), 2);

    let next = preview_layout_for_action(&lay, &TipAction::SwapLeftRight).expect("swapped layout");
    let after = analyze(&next);
    assert!(!after.tips.iter().any(|t| t.text.contains("Left is on your right")));
}

#[test]
fn off_center_seat_gets_centre_seat_action_and_equalizes_distances() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    lay.seat.x += 0.45;
    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("L and R distances differ")).expect("distance diff tip");
    let act = tip.action.as_ref().expect("MoveSeat action");
    assert!(matches!(act, TipAction::MoveSeat { label, .. } if label == "Centre seat"), "got {act:?}");

    let next = preview_layout_for_action(&lay, act).expect("centred layout");
    let after = analyze(&next);
    assert!(after.distance_diff_m.unwrap_or(1.0) < 0.01, "expected equal distances, got {:?}", after.distance_diff_m);
}

#[test]
fn asymmetric_side_wall_gaps_get_match_gaps_action() {
    let mut lay = Layout::preset(RoomDims::new(5.0, 6.0, 2.6), LayoutPreset::Stereo);
    lay.speakers[0].pos.x = 0.6;
    lay.speakers[1].pos.x = 2.8; // 0.6 m vs 2.2 m side-wall gaps
    lay.seat.x = 1.7;
    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("Side-wall gaps differ")).expect("side-wall tip");
    let act = tip.action.as_ref().expect("MoveSpeakers action");
    assert!(matches!(act, TipAction::MoveSpeakers { label, .. } if label == "Match gaps"), "got {act:?}");

    let next = preview_layout_for_action(&lay, act).expect("matched layout");
    let l_gap = next.speakers[0].pos.x;
    let r_gap = 5.0 - next.speakers[1].pos.x;
    assert!((l_gap - r_gap).abs() < 0.02, "expected matched gaps, got {l_gap} vs {r_gap}");
}

#[test]
fn narrow_stereo_angle_gets_aim_for_60_action() {
    let mut lay = Layout::preset(RoomDims::new(5.0, 6.0, 2.6), LayoutPreset::Stereo);
    lay.speakers[0].pos.x = 2.0;
    lay.speakers[1].pos.x = 3.0;
    lay.seat.y = 4.2;
    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("Stereo angle")).expect("angle tip");
    let act = tip.action.as_ref().expect("Aim for 60 action");
    let next = preview_layout_for_action(&lay, act).expect("aimed layout");
    let after = analyze(&next);
    let angle = after.stereo_angle_deg.expect("angle");
    assert!((angle - 60.0).abs() < 3.0, "expected ~60 deg, got {angle}");
}

#[test]
fn choked_subwoofer_gets_turn_away_action_that_clears_warning() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
    let sub_i = lay.speakers.iter().position(|s| s.role == Role::Sub).expect("sub");
    lay.speakers[sub_i].pos.y = 0.5 * lay.speakers[sub_i].depth() + 0.01;
    lay.speakers[sub_i].sub_facing = Some(Wall::Front);
    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("Subwoofer driver faces")).expect("sub clearance tip");
    let act = tip.action.as_ref().expect("FixSubClearance action");
    assert!(matches!(act, TipAction::FixSubClearance { facing: Some(_), .. }), "got {act:?}");

    let next = preview_layout_for_action(&lay, act).expect("rotated sub");
    let after = analyze(&next);
    assert!(!after.tips.iter().any(|t| t.text.contains("Subwoofer driver faces")));
}

#[test]
fn wall_and_ceiling_reflection_tips_place_panels_and_skip_bay_glass() {
    let lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let a = analyze(&lay);
    if let Some(tip) = a.tips.iter().find(|t| t.text.contains("A panel at its marker reduces it")) {
        let act = tip.action.as_ref().expect("PlaceWallPanel action");
        assert!(matches!(act, TipAction::PlaceWallPanel { .. }), "got {act:?}");
        let spot = tip.spotlight.as_ref().expect("spotlight");
        assert!(spot.point.is_some());
        assert_eq!(spot.segments.len(), 2);
        let next = preview_layout_for_action(&lay, act).expect("panel added");
        assert_eq!(next.objects.len(), lay.objects.len() + 1);
    }

    // Bay window occupying the entire right wall: reflection off bay glass must NOT offer PlaceWallPanel.
    let mut room = RoomDims::new(4.5, 6.0, 2.6);
    room.bay = Some(Bay { opening: 4.5, front: 3.5, depth: 0.7, ..Bay::new(SlopeWall::Right) });
    let bay_lay = Layout::preset(room, LayoutPreset::Stereo);
    let bay_a = analyze(&bay_lay);
    for r in &bay_a.reflections {
        if r.wall == Wall::Right && r.wall_x > 4.55 {
            assert!(
                wall_reflection_panel_coord(bay_lay.room, r.wall, r.wall_x, r.wall_y).is_none(),
                "bay pane must not allow wall panel placement"
            );
        }
    }
}

#[test]
fn rug_off_floor_reflection_gets_move_rug_action() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let mut rug = lay.new_object(ObjectKind::Rug);
    rug.x = 0.05;
    rug.y = 4.2;
    lay.objects.push(rug);
    let a = analyze(&lay);
    let tip = a.tips.iter().find(|t| t.text.contains("floor reflection is off the rug")).expect("rug tip");
    let act = tip.action.as_ref().expect("MoveRug action");
    assert!(matches!(act, TipAction::MoveRug { .. }), "got {act:?}");
    let next = preview_layout_for_action(&lay, act).expect("moved rug");
    let after = analyze(&next);
    assert!(
        after.tips.iter().any(|t| t.text.contains("rug covers the front speakers"))
            || !after.tips.iter().any(|t| t.text.contains("floor reflection is off the rug"))
    );
}

#[test]
fn bass_peak_links_to_eq_and_spotlights_frequency_and_drag_skips_payoff() {
    let mut lay = Layout::preset(RoomDims::new(4.0, 4.0, 2.6), LayoutPreset::Stereo);
    lay.eq = EqPlan::None;
    lay.rt60_s = Liveliness::Bare.rt60_s();
    lay.seat = Point3::new(2.0, 3.6, 1.0); // near back wall in square room -> strong peaks & dips
    let full = analyze(&lay);
    assert!(
        full.tips.iter().any(|t| t.spotlight.as_ref().and_then(|s| s.freq_hz).is_some()),
        "expected at least one frequency-spotlighted tip"
    );
    // Payoff estimation must never run on analyze_drag (keeps drags fast).
    let drag = analyze_drag(&lay, Some(full.effective_crossover_hz));
    assert!(drag.tips.iter().all(|t| t.expected_delta_pts.is_none()));
}

#[test]
fn object_occlusion_and_3d_acoustics_tips_carry_actions_and_spotlights() {
    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    let mut cab = lay.new_object(ObjectKind::Cabinet);
    // Place tall cabinet right between Left speaker and seat.
    cab.x = 0.5 * (lay.speakers[0].pos.x + lay.seat.x) - 0.5 * cab.w;
    cab.y = 0.5 * (lay.speakers[0].pos.y + lay.seat.y) - 0.5 * cab.d;
    cab.h = 1.9;
    lay.objects.push(cab);

    let a = analyze(&lay);
    let occ_tip = a.tips.iter().find(|t| t.text.contains("blocks")).expect("occlusion tip");
    assert!(matches!(occ_tip.action, Some(TipAction::SelectObject { open_props: true, .. })));
    assert!(occ_tip.spotlight.as_ref().is_some_and(|s| !s.objects.is_empty() && !s.segments.is_empty()));

    let cancel = AtomicBool::new(false);
    let ac = simulate(&lay, &SimOptions { rays: 1500, ..SimOptions::default() }, &cancel).expect("acoustics");
    let ac_occ = ac.tips.iter().find(|t| t.text.contains("blocks")).expect("3D occlusion tip");
    assert!(matches!(ac_occ.action, Some(TipAction::SelectObject { open_props: true, .. })));
    assert!(ac_occ.spotlight.as_ref().is_some_and(|s| !s.objects.is_empty()));
}
