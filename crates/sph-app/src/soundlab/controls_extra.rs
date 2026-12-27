//! Controls, handles, legends, axis ticks, and mutation handlers for Labs 22–29.

use slint::Color;

use super::catalog::{Pal, STAGE_H, STAGE_W};
use super::labs_delay_asym::{sd_sub_x, sd_x_to_dist, AS_SPK_L_MAX, AS_SPK_L_MIN, AS_WALL_R_MAX, AS_WALL_R_MIN};
use super::labs_height_open::{LS_CAB_M, LS_FLOOR_Y, LS_PX_PER_M, LS_SUB_X};
use super::labs_surfaces::{AG_PX_PER_CM, AG_WALL_X, DK_DESK_Y, DK_PX_PER_M, DK_SPK_X};
use super::state::LabState;
use super::svg::{chart_frame, x_tick, y_tick};
use crate::{LearningHandle as UiHandle, LearningLegend, LearningPreset, LearningSlider, LearningTick, LearningToggle};

pub(super) fn build_controls_extra(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    match lab {
        22 => (
            vec![
                preset("5 cm", (st.ag_thick_cm - 5.0).abs() < 1.0, "Thin absorber panel"),
                preset("10 cm", (st.ag_thick_cm - 10.0).abs() < 1.0, "Medium broadband panel"),
                preset("15 cm", (st.ag_thick_cm - 15.0).abs() < 1.0, "Thick bass-leaning panel"),
            ],
            vec![
                slider(
                    0,
                    "Gap",
                    &format!("{:.0} cm", st.ag_gap_cm),
                    0.0,
                    20.0,
                    1.0,
                    st.ag_gap_cm,
                    false,
                    5.0,
                    "Air space between wall and panel",
                ),
                slider(
                    1,
                    "Note",
                    &fmt_hz(st.ag_freq_hz),
                    80.0_f64.ln(),
                    1000.0_f64.ln(),
                    0.02,
                    st.ag_freq_hz.ln(),
                    false,
                    250.0_f64.ln(),
                    "Frequency to probe against wall velocity",
                ),
            ],
            vec![],
        ),
        23 => (
            vec![
                preset("On desk", st.dk_riser_m < 0.03, "Speaker resting directly on the top"),
                preset("15 cm riser", (st.dk_riser_m - 0.15).abs() < 0.03, "Short desktop stand"),
                preset("40 cm stand", st.dk_riser_m > 0.35, "Raised near ear height"),
            ],
            vec![slider(
                0,
                "Riser",
                &format!("{:.0} cm", st.dk_riser_m * 100.0),
                0.0,
                0.45,
                0.01,
                st.dk_riser_m,
                false,
                0.0,
                "Speaker riser height above the surface",
            )],
            vec![
                toggle(0, "Desk mat", st.dk_mat_on, p.green, "Soften reflection off the desk or console top"),
                toggle(1, "Console", st.dk_depth_idx == 1, p.amber, "Compare 62 cm desk vs. 44 cm TV console"),
            ],
        ),
        24 => {
            let max_lift = (st.ls_ceil_m - LS_CAB_M - 0.08).max(0.2);
            let mid = (st.ls_ceil_m - LS_CAB_M) * 0.5;
            (
                vec![
                    preset("On floor", st.ls_lift_m < 0.03, "Cabinet sitting directly on the floor"),
                    preset("15 cm riser", (st.ls_lift_m - 0.15).abs() < 0.04, "Raised on a short platform or legs"),
                    preset("Mid-wall", (st.ls_lift_m - mid).abs() < 0.08, "Driver centred half-way to the ceiling"),
                ],
                vec![slider(
                    0,
                    "Lift",
                    &format!("{:.0} cm", st.ls_lift_m * 100.0),
                    0.0,
                    max_lift,
                    0.02,
                    st.ls_lift_m.min(max_lift),
                    false,
                    0.0,
                    "Height of cabinet bottom above the floor",
                )],
                vec![toggle(
                    0,
                    "2nd mode",
                    st.ls_mode == 2,
                    p.violet,
                    "Switch between 1st and 2nd floor-to-ceiling mode",
                )],
            )
        }
        25 => (
            vec![
                preset("Door closed", st.op_kind == 0, "Solid closed door"),
                preset("Door open", st.op_kind == 1, "Open doorway into next room"),
                preset("Single glass", st.op_kind == 2, "Thin single-pane window"),
                preset("Double glass", st.op_kind == 3, "Stiffer double-glazed window"),
            ],
            vec![],
            vec![toggle(
                0,
                "Heavy drapes",
                st.op_drapes && st.op_kind >= 2,
                p.amber,
                "Close pleated curtains over window glass",
            )],
        ),
        26 => (
            vec![
                preset("Sub 1 m close", (st.sd_dist_m + 1.0).abs() < 0.08, "Sub is physically closer than mains"),
                preset("Same dist", st.sd_dist_m.abs() < 0.08, "Equal tape-measure distance"),
                preset("Sub 1.5 m far", (st.sd_dist_m - 1.5).abs() < 0.08, "Sub sits farther back than mains"),
            ],
            vec![slider(
                0,
                "Filter lag",
                &format!("{:.1} ms", st.sd_lag_ms),
                0.0,
                15.0,
                0.5,
                st.sd_lag_ms,
                false,
                6.5,
                "Sub low-pass filter & DSP delay",
            )],
            vec![toggle(0, "Match delay", st.sd_matched, p.green, "Compensate both distance AND hidden filter lag")],
        ),
        27 => (
            vec![
                preset(
                    "Symmetric",
                    !st.as_open_right && (st.as_wall_r_x - 650.0).abs() < 12.0 && (st.as_spk_l_x - 200.0).abs() < 10.0,
                    "Equal left & right walls",
                ),
                preset("Open right", st.as_open_right, "Doorway opens along right side"),
                preset("L near wall", !st.as_open_right && st.as_spk_l_x < 170.0, "Left speaker shoved closer to wall"),
            ],
            vec![],
            vec![toggle(0, "Mirror lock", st.as_mirror, p.green, "Keep L and R mirrored symmetrically")],
        ),
        28 => (
            vec![
                preset("Night (62)", (st.hc_spl_db - 62.0).abs() < 2.0, "Quiet late-night listening"),
                preset("Normal (74)", (st.hc_spl_db - 74.0).abs() < 2.0, "Everyday living-room volume"),
                preset("Cinema (85)", (st.hc_spl_db - 85.0).abs() < 2.0, "Reference movie level"),
            ],
            vec![slider(
                0,
                "Volume",
                &format!("{:.0} dB", st.hc_spl_db),
                58.0,
                90.0,
                1.0,
                st.hc_spl_db,
                false,
                65.0,
                "Listening SPL at your seat",
            )],
            vec![toggle(0, "House curve", st.hc_tilt_on, p.green, "Add a gentle +5.6 dB bass tilt toward treble")],
        ),
        _ => (
            vec![
                preset("No HPF", st.xo_slope == 0, "Mains run full-range below crossover"),
                preset("LR12", st.xo_slope == 1, "12 dB/oct Linkwitz-Riley (flip 180° required)"),
                preset("LR24", st.xo_slope == 2, "24 dB/oct Linkwitz-Riley (flat in phase)"),
            ],
            vec![slider(
                0,
                "XO",
                &format!("{:.0} Hz", st.xo_freq_hz),
                50.0,
                120.0,
                5.0,
                st.xo_freq_hz,
                false,
                80.0,
                "Crossover hand-off frequency",
            )],
            vec![toggle(0, "Flip sub 180°", st.xo_invert, p.violet, "Invert subwoofer polarity")],
        ),
    }
}

pub(super) fn compute_handles_extra(lab: usize, st: &LabState) -> Vec<UiHandle> {
    match lab {
        22 => vec![handle(
            0,
            (AG_WALL_X + (st.ag_gap_cm + st.ag_thick_cm * 0.5) * AG_PX_PER_CM) / STAGE_W,
            0.54,
            0.09,
            "Drag panel off wall",
        )],
        23 => vec![handle(
            0,
            DK_SPK_X / STAGE_W,
            (DK_DESK_Y - (0.16 + st.dk_riser_m) * DK_PX_PER_M) / STAGE_H,
            0.08,
            "Drag speaker height",
        )],
        24 => vec![handle(
            0,
            LS_SUB_X / STAGE_W,
            (LS_FLOOR_Y - (st.ls_lift_m + 0.5 * LS_CAB_M) * LS_PX_PER_M) / STAGE_H,
            0.08,
            "Drag sub up or down",
        )],
        26 => vec![handle(0, sd_sub_x(st.sd_dist_m) / STAGE_W, 146.0 / STAGE_H, 0.08, "Drag sub distance")],
        27 => {
            let mut hs = vec![handle(0, st.as_spk_l_x / STAGE_W, 108.0 / STAGE_H, 0.07, "Drag L speaker")];
            if !st.as_mirror && !st.as_open_right {
                hs.push(handle(1, st.as_wall_r_x / STAGE_W, 0.5, 0.07, "Drag right wall"));
            }
            hs
        }
        _ => vec![],
    }
}

pub(super) fn apply_preset_extra(lab: usize, st: &mut LabState, idx: usize) {
    match lab {
        22 => st.ag_thick_cm = [5.0, 10.0, 15.0][idx.min(2)],
        23 => st.dk_riser_m = [0.0, 0.15, 0.40][idx.min(2)],
        24 => {
            let mid = (st.ls_ceil_m - LS_CAB_M) * 0.5;
            st.ls_lift_m = [0.0, 0.15, mid][idx.min(2)];
        }
        25 => {
            st.op_kind = idx.min(3) as i32;
            if st.op_kind < 2 {
                st.op_drapes = false;
            }
        }
        26 => st.sd_dist_m = [-1.0, 0.0, 1.5][idx.min(2)],
        27 => match idx {
            0 => {
                st.as_wall_r_x = 650.0;
                st.as_spk_l_x = 200.0;
                st.as_open_right = false;
            }
            1 => {
                st.as_mirror = false;
                st.as_wall_r_x = 650.0;
                st.as_open_right = true;
            }
            _ => {
                st.as_mirror = false;
                st.as_open_right = false;
                st.as_wall_r_x = 650.0;
                st.as_spk_l_x = 158.0;
            }
        },
        28 => st.hc_spl_db = [62.0, 74.0, 85.0][idx.min(2)],
        _ => st.xo_slope = idx.min(2) as i32,
    }
}

pub(super) fn apply_slider_extra(lab: usize, st: &mut LabState, id: i32, val: f64) {
    match lab {
        22 => {
            if id == 0 {
                st.ag_gap_cm = val;
            } else {
                st.ag_freq_hz = val.exp();
            }
        }
        23 => st.dk_riser_m = val,
        24 => st.ls_lift_m = val,
        26 => st.sd_lag_ms = val,
        28 => st.hc_spl_db = val,
        29 => st.xo_freq_hz = val,
        _ => {}
    }
}

pub(super) fn apply_toggle_extra(lab: usize, st: &mut LabState, id: i32) {
    match lab {
        23 => {
            if id == 0 {
                st.dk_mat_on = !st.dk_mat_on;
            } else {
                st.dk_depth_idx = 1 - st.dk_depth_idx;
            }
        }
        24 => st.ls_mode = if st.ls_mode == 1 { 2 } else { 1 },
        25 => {
            if st.op_kind < 2 {
                st.op_kind = 2;
                st.op_drapes = true;
            } else {
                st.op_drapes = !st.op_drapes;
            }
        }
        26 => st.sd_matched = !st.sd_matched,
        27 => {
            st.as_mirror = !st.as_mirror;
            if st.as_mirror {
                st.as_wall_r_x = 650.0;
                st.as_open_right = false;
            }
        }
        28 => st.hc_tilt_on = !st.hc_tilt_on,
        29 => st.xo_invert = !st.xo_invert,
        _ => {}
    }
}

pub(super) fn handle_drag_extra(lab: usize, st: &mut LabState, id: i32, nx: f32, ny: f32) {
    let (px, py) = (nx as f64 * STAGE_W, ny as f64 * STAGE_H);
    match lab {
        22 => st.ag_gap_cm = ((px - AG_WALL_X) / AG_PX_PER_CM - st.ag_thick_cm * 0.5).clamp(0.0, 20.0),
        23 => st.dk_riser_m = ((DK_DESK_Y - py) / DK_PX_PER_M - 0.16).clamp(0.0, 0.45),
        24 => {
            let max_lift = (st.ls_ceil_m - LS_CAB_M - 0.08).max(0.2);
            st.ls_lift_m = ((LS_FLOOR_Y - py) / LS_PX_PER_M - 0.5 * LS_CAB_M).clamp(0.0, max_lift);
        }
        26 => st.sd_dist_m = sd_x_to_dist(px),
        27 => {
            if id == 0 {
                st.as_spk_l_x = px.clamp(AS_SPK_L_MIN, AS_SPK_L_MAX);
            } else {
                st.as_wall_r_x = px.clamp(AS_WALL_R_MIN, AS_WALL_R_MAX);
            }
        }
        _ => {}
    }
}

pub(super) fn meta_extra(lab: usize, p: &Pal) -> (Vec<LearningLegend>, Vec<LearningTick>, Vec<LearningTick>) {
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let log_x = |f: f64, lo: f64, hi: f64| cx0 + (f / lo).ln() / (hi / lo).ln() * (cx1 - cx0);
    let lin_y = |v: f64, lo: f64, span: f64| cy1 - (v - lo) / span * (cy1 - cy0);
    match lab {
        22 => (
            vec![leg("Flush", p.muted), leg("With gap", p.green)],
            vec![
                x_tick(log_x(125.0, 63.0, 2000.0), "125"),
                x_tick(log_x(250.0, 63.0, 2000.0), "250"),
                x_tick(log_x(500.0, 63.0, 2000.0), "500"),
                x_tick(log_x(1000.0, 63.0, 2000.0), "1k"),
            ],
            vec![
                y_tick(lin_y(0.25, 0.0, 1.0), "25%"),
                y_tick(lin_y(0.5, 0.0, 1.0), "50%"),
                y_tick(lin_y(0.75, 0.0, 1.0), "75%"),
            ],
        ),
        23 => (
            vec![leg("Direct", p.blue), leg("Bounce", p.red), leg("Sum", p.green)],
            vec![
                x_tick(log_x(500.0, 200.0, 4000.0), "500"),
                x_tick(log_x(1000.0, 200.0, 4000.0), "1k"),
                x_tick(log_x(2000.0, 200.0, 4000.0), "2k"),
            ],
            vec![
                y_tick(lin_y(-12.0, -16.0, 24.0), "-12"),
                y_tick(lin_y(0.0, -16.0, 24.0), "0"),
                y_tick(lin_y(6.0, -16.0, 24.0), "+6"),
            ],
        ),
        24 => (
            vec![leg("On floor", p.muted), leg("Current lift", p.violet)],
            vec![
                x_tick(log_x(50.0, 30.0, 250.0), "50"),
                x_tick(log_x(100.0, 30.0, 250.0), "100"),
                x_tick(log_x(200.0, 30.0, 250.0), "200"),
            ],
            vec![
                y_tick(lin_y(-8.0, -14.0, 24.0), "-8"),
                y_tick(lin_y(0.0, -14.0, 24.0), "0"),
                y_tick(lin_y(6.0, -14.0, 24.0), "+6"),
            ],
        ),
        25 => {
            let span = (cx1 - cx0) / 7.0;
            let labels = ["63", "125", "250", "500", "1k", "2k", "4k"];
            (
                vec![leg("Reflected", p.red), leg("Soaked / lost", p.green)],
                labels.iter().enumerate().map(|(i, s)| x_tick(cx0 + span * (i as f64 + 0.5), *s)).collect(),
                vec![
                    y_tick(lin_y(0.25, 0.0, 1.0), "25%"),
                    y_tick(lin_y(0.5, 0.0, 1.0), "50%"),
                    y_tick(lin_y(0.75, 0.0, 1.0), "75%"),
                ],
            )
        }
        26 => (
            vec![leg("Main", p.blue), leg("Sub", p.violet), leg("Sum", p.green)],
            vec![
                x_tick(log_x(50.0, 40.0, 160.0), "50"),
                x_tick(log_x(80.0, 40.0, 160.0), "80"),
                x_tick(log_x(120.0, 40.0, 160.0), "120"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 24.0), "-12"),
                y_tick(lin_y(-6.0, -18.0, 24.0), "-6"),
                y_tick(lin_y(0.0, -18.0, 24.0), "0"),
            ],
        ),
        27 => (
            vec![leg("Left", p.blue), leg("Right", p.red)],
            vec![
                x_tick(log_x(120.0, 60.0, 4000.0), "120"),
                x_tick(log_x(500.0, 60.0, 4000.0), "500"),
                x_tick(log_x(2000.0, 60.0, 4000.0), "2k"),
            ],
            vec![
                y_tick(lin_y(-6.0, -10.0, 20.0), "-6"),
                y_tick(lin_y(0.0, -10.0, 20.0), "0"),
                y_tick(lin_y(6.0, -10.0, 20.0), "+6"),
            ],
        ),
        28 => (
            vec![leg("Flat target", p.muted), leg("Heard bass", p.amber)],
            vec![
                x_tick(log_x(60.0, 25.0, 16_000.0), "60"),
                x_tick(log_x(200.0, 25.0, 16_000.0), "200"),
                x_tick(log_x(1000.0, 25.0, 16_000.0), "1k"),
                x_tick(log_x(5000.0, 25.0, 16_000.0), "5k"),
            ],
            vec![y_tick(lin_y(0.0, -4.0, 12.0), "0"), y_tick(lin_y(5.0, -4.0, 12.0), "+5")],
        ),
        _ => (
            vec![leg("Mains HPF", p.blue), leg("Sub LPF", p.violet), leg("Sum", p.green)],
            vec![
                x_tick(log_x(40.0, 30.0, 160.0), "40"),
                x_tick(log_x(80.0, 30.0, 160.0), "80"),
                x_tick(log_x(120.0, 30.0, 160.0), "120"),
            ],
            vec![y_tick(lin_y(1.0, 0.0, 1.8), "Limit")],
        ),
    }
}

fn preset(label: &str, active: bool, tip: &str) -> LearningPreset {
    LearningPreset { label: label.into(), active, tip: tip.into() }
}
#[allow(clippy::too_many_arguments)]
fn slider(
    id: i32,
    label: &str,
    vt: &str,
    min_val: f64,
    max_val: f64,
    step: f64,
    val: f64,
    bipolar: bool,
    reset: f64,
    tip: &str,
) -> LearningSlider {
    LearningSlider {
        id,
        label: label.into(),
        value_text: vt.into(),
        min_val: min_val as f32,
        max_val: max_val as f32,
        step: step as f32,
        value: val as f32,
        bipolar,
        reset_val: reset as f32,
        tip: tip.into(),
    }
}
fn toggle(id: i32, label: &str, active: bool, tint: Color, tip: &str) -> LearningToggle {
    LearningToggle { id, label: label.into(), active, tint, tip: tip.into() }
}
fn handle(id: i32, nx: f64, ny: f64, radius: f64, tip: &str) -> UiHandle {
    UiHandle { id, nx: nx as f32, ny: ny as f32, radius: radius as f32, tip: tip.into() }
}
fn leg(label: &str, tint: Color) -> LearningLegend {
    LearningLegend { label: label.into(), tint }
}
fn fmt_hz(f: f64) -> String {
    if f >= 1000.0 {
        format!("{:.1} kHz", f / 1000.0)
    } else {
        format!("{f:.0} Hz")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soundlab::{labs_curve_xo, labs_delay_asym, labs_height_open, labs_surfaces};

    #[test]
    fn air_gap_increases_low_mid_absorption() {
        let flush_125 = labs_surfaces::panel_absorption(125.0, 5.0, 0.0);
        let gap_125 = labs_surfaces::panel_absorption(125.0, 5.0, 10.0);
        assert!(gap_125 > flush_125, "expected 10 cm gap ({gap_125}) > flush ({flush_125}) at 125 Hz");
        let thick_125 = labs_surfaces::panel_absorption(125.0, 15.0, 0.0);
        assert!(thick_125 > flush_125, "expected 15 cm ({thick_125}) > 5 cm ({flush_125}) at 125 Hz");
    }

    #[test]
    fn iso226_drops_deep_bass_when_quiet() {
        let ref_85 = labs_curve_xo::iso226_shift_db(40.0, 85.0);
        let night_62 = labs_curve_xo::iso226_shift_db(40.0, 62.0);
        assert!(ref_85.abs() < 0.01);
        assert!(night_62 < -8.0, "expected strong bass loss at 62 dB, got {night_62}");
    }

    #[test]
    fn xo_lr12_needs_invert_and_lr24_sums_flat_in_phase() {
        let (hp12, lp12) = labs_curve_xo::xo_responses(1, 1.0, false);
        assert!((hp12.0 + lp12.0).hypot(hp12.1 + lp12.1) < 1e-6);
        let (hp12i, lp12i) = labs_curve_xo::xo_responses(1, 1.0, true);
        assert!(((hp12i.0 + lp12i.0).hypot(hp12i.1 + lp12i.1) - 1.0).abs() < 1e-6);
        let (hp24, lp24) = labs_curve_xo::xo_responses(2, 1.0, false);
        assert!(((hp24.0 + lp24.0).hypot(hp24.1 + lp24.1) - 1.0).abs() < 1e-6);
        let (hp24i, lp24i) = labs_curve_xo::xo_responses(2, 1.0, true);
        assert!((hp24i.0 + lp24i.0).hypot(hp24i.1 + lp24i.1) < 1e-6);
    }

    #[test]
    fn all_new_labs_render_with_in_bounds_handles() {
        let st = LabState::default();
        let pal = Pal::new(true);
        let frames = [
            labs_surfaces::render_panel_air_gap(&st, &pal),
            labs_surfaces::render_desk_bounce(&st, &pal),
            labs_height_open::render_lift_sub(&st, &pal),
            labs_height_open::render_openings(&st, &pal),
            labs_delay_asym::render_sub_delay(&st, &pal),
            labs_delay_asym::render_asymmetric(&st, &pal),
            labs_curve_xo::render_house_curve(&st, &pal),
            labs_curve_xo::render_xo_slopes(&st, &pal),
        ];
        for (i, f) in frames.iter().enumerate() {
            let lab = 22 + i;
            assert!(!f.verdict_text.is_empty(), "lab {lab} missing verdict");
            assert!(!f.stage_layers.is_empty(), "lab {lab} missing stage layers");
            assert!(!f.chart_layers.is_empty(), "lab {lab} missing chart layers");
            let (presets, sliders, toggles) = build_controls_extra(lab, &st, &pal);
            assert!(!presets.is_empty() || !sliders.is_empty() || !toggles.is_empty(), "lab {lab} missing controls");
            for h in compute_handles_extra(lab, &st) {
                assert!((0.0..=1.0).contains(&h.nx) && (0.0..=1.0).contains(&h.ny), "lab {lab} handle out of bounds");
            }
            let (leg, xt, yt) = meta_extra(lab, &pal);
            assert!(!leg.is_empty() && !xt.is_empty() && !yt.is_empty(), "lab {lab} missing meta");
        }
    }
}
