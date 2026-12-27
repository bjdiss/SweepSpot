//! Controls, handles, legends, axis ticks, mutations, and physics tests for Labs 34–39.

use slint::Color;

use super::catalog::{Pal, STAGE_W};
use super::state::LabState;
use super::svg::{chart_frame, x_tick, y_tick};
use crate::{LearningHandle as UiHandle, LearningLegend, LearningPreset, LearningSlider, LearningTick, LearningToggle};

pub(super) fn build_controls_practical(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    match lab {
        34 => (
            vec![
                preset("Mini (14 cm)", (st.bs_width_cm - 14.0).abs() < 2.0, "Narrow satellite (~820 Hz step)"),
                preset("Bookshelf (22 cm)", (st.bs_width_cm - 22.0).abs() < 2.0, "Typical monitor (~520 Hz step)"),
                preset("Wide (38 cm)", (st.bs_width_cm - 38.0).abs() < 2.0, "Wide baffle (~300 Hz step)"),
            ],
            vec![slider(
                0,
                "Width",
                &format!("{:.0} cm", st.bs_width_cm),
                12.0,
                45.0,
                1.0,
                st.bs_width_cm,
                false,
                22.0,
                "Front baffle width of speaker cabinet",
            )],
            vec![
                toggle(0, "Internal EQ", st.bs_internal_eq, p.green, "Typical built-in +6 dB baffle-step compensation"),
                toggle(1, "On wall", st.bs_on_wall, p.amber, "Place speaker flush against front wall (2π)"),
            ],
        ),
        35 => (
            vec![
                preset("Bare wall", st.df_mode == 0, "Flat specular mirror echo"),
                preset("Absorber", st.df_mode == 1, "Removes energy — tight & dry"),
                preset("QRD diffuser", st.df_mode == 2, "Prime-7 well array scatters evenly"),
            ],
            if st.df_mode == 2 {
                vec![slider(
                    0,
                    "Depth",
                    &format!("{:.0} cm", st.df_depth_cm),
                    5.0,
                    20.0,
                    1.0,
                    st.df_depth_cm,
                    false,
                    12.0,
                    "Deepest well sets the lowest pitch scattered",
                )]
            } else {
                vec![]
            },
            vec![],
        ),
        36 => (
            vec![
                preset("20 W", (st.sn_watts - 20.0).abs() < 5.0, "Small amp"),
                preset("80 W", (st.sn_watts - 80.0).abs() < 5.0, "Typical integrated amp"),
                preset("300 W", (st.sn_watts - 300.0).abs() < 10.0, "High-power amp"),
            ],
            vec![
                slider(
                    0,
                    "Sens",
                    &format!("{:.0} dB", st.sn_sens_db),
                    82.0,
                    96.0,
                    1.0,
                    st.sn_sens_db,
                    false,
                    86.0,
                    "Speaker sensitivity (2.83 V / 1 m)",
                ),
                slider(
                    1,
                    "Dist",
                    &format!("{:.1} m", st.sn_dist_m),
                    1.0,
                    5.0,
                    0.1,
                    st.sn_dist_m,
                    false,
                    2.8,
                    "Listening distance from speaker",
                ),
            ],
            vec![toggle(0, "+20 dB cinema", st.sn_cinema_peaks, p.amber, "Toggle +12 dB pop vs. +20 dB cinema peaks")],
        ),
        37 => (
            vec![
                preset("Car (2.4 m)", (st.cg_length_m - 2.4).abs() < 0.2, "Strong cabin gain below ~71 Hz"),
                preset("Office (3.4 m)", (st.cg_length_m - 3.4).abs() < 0.2, "Small desk room below ~50 Hz"),
                preset("Living (5.2 m)", (st.cg_length_m - 5.2).abs() < 0.2, "Larger room below ~33 Hz"),
            ],
            vec![slider(
                0,
                "Length",
                &format!("{:.1} m", st.cg_length_m),
                2.2,
                7.0,
                0.1,
                st.cg_length_m,
                false,
                5.2,
                "Longest room dimension setting f₁ = c / (2L)",
            )],
            vec![toggle(0, "Sealed room", st.cg_sealed, p.violet, "Compare rigid sealed chamber vs. leaky drywall")],
        ),
        38 => (
            vec![
                preset("Raw", st.sm_mode == 0, "Unsmoothed sweep grass"),
                preset("1/12 oct", st.sm_mode == 1, "Narrow modal detail"),
                preset("1/3 oct", st.sm_mode == 2, "Perceived tonal balance"),
                preset("Psycho", st.sm_mode == 3, "Finer bass, smoother treble"),
            ],
            vec![],
            vec![toggle(
                0,
                "Over-EQ raw dips",
                st.sm_chase_eq,
                p.red,
                "Compare 1 broad cut vs. chasing every narrow wiggle",
            )],
        ),
        _ => (
            vec![
                preset("White", st.ns_kind == 0, "Flat per Hz (+3 dB/oct in RTA)"),
                preset("Pink", st.ns_kind == 1, "Flat per octave (matches ears)"),
                preset("Brown", st.ns_kind == 2, "Warm −3 dB/oct waterfall tilt"),
            ],
            vec![],
            vec![toggle(
                0,
                "Octave RTA view",
                st.ns_log_view,
                p.green,
                "Switch between per-octave RTA and per-Hz linear FFT",
            )],
        ),
    }
}

pub(super) fn compute_handles_practical(lab: usize, st: &LabState) -> Vec<UiHandle> {
    if lab == 36 {
        let sx = 160.0 + ((st.sn_dist_m.clamp(1.0, 5.0) - 1.0) / 4.0) * 290.0;
        vec![handle(0, sx / STAGE_W, 148.0 / 440.0, 0.08, "Drag listening distance")]
    } else {
        vec![]
    }
}

pub(super) fn apply_preset_practical(lab: usize, st: &mut LabState, idx: usize) {
    match lab {
        34 => st.bs_width_cm = [14.0, 22.0, 38.0][idx.min(2)],
        35 => st.df_mode = idx.min(2) as i32,
        36 => st.sn_watts = [20.0, 80.0, 300.0][idx.min(2)],
        37 => st.cg_length_m = [2.4, 3.4, 5.2][idx.min(2)],
        38 => st.sm_mode = idx.min(3) as i32,
        _ => st.ns_kind = idx.min(2) as i32,
    }
}

pub(super) fn apply_slider_practical(lab: usize, st: &mut LabState, id: i32, val: f64) {
    match lab {
        34 => st.bs_width_cm = val,
        35 => st.df_depth_cm = val,
        36 => {
            if id == 0 {
                st.sn_sens_db = val;
            } else {
                st.sn_dist_m = val;
            }
        }
        37 => st.cg_length_m = val,
        _ => {}
    }
}

pub(super) fn apply_toggle_practical(lab: usize, st: &mut LabState, id: i32) {
    match lab {
        34 => {
            if id == 0 {
                st.bs_internal_eq = !st.bs_internal_eq;
            } else {
                st.bs_on_wall = !st.bs_on_wall;
            }
        }
        36 => st.sn_cinema_peaks = !st.sn_cinema_peaks,
        37 => st.cg_sealed = !st.cg_sealed,
        38 => st.sm_chase_eq = !st.sm_chase_eq,
        39 => st.ns_log_view = !st.ns_log_view,
        _ => {}
    }
}

pub(super) fn handle_drag_practical(lab: usize, st: &mut LabState, nx: f32) {
    if lab == 36 {
        let px = nx as f64 * STAGE_W;
        let t = ((px - 160.0) / 290.0).clamp(0.0, 1.0);
        st.sn_dist_m = 1.0 + t * 4.0;
    }
}

pub(super) fn meta_practical(lab: usize, p: &Pal) -> (Vec<LearningLegend>, Vec<LearningTick>, Vec<LearningTick>) {
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let log_x = |f: f64, lo: f64, hi: f64| cx0 + (f / lo).ln() / (hi / lo).ln() * (cx1 - cx0);
    let lin_y = |v: f64, lo: f64, span: f64| cy1 - (v - lo) / span * (cy1 - cy0);
    match lab {
        34 => (
            vec![leg("Mids (2 kHz)", p.blue), leg("Bass (80 Hz)", p.green)],
            vec![
                x_tick(log_x(100.0, 40.0, 4000.0), "100"),
                x_tick(log_x(500.0, 40.0, 4000.0), "500"),
                x_tick(log_x(2000.0, 40.0, 4000.0), "2k"),
            ],
            vec![
                y_tick(lin_y(-6.0, -9.0, 18.0), "-6"),
                y_tick(lin_y(0.0, -9.0, 18.0), "0"),
                y_tick(lin_y(6.0, -9.0, 18.0), "+6"),
            ],
        ),
        35 => (
            vec![leg("Direct", p.blue), leg("Reflected", p.violet)],
            vec![
                x_tick(log_x(500.0, 200.0, 8000.0), "500"),
                x_tick(log_x(1500.0, 200.0, 8000.0), "1.5k"),
                x_tick(log_x(4000.0, 200.0, 8000.0), "4k"),
            ],
            vec![y_tick(lin_y(0.5, 0.0, 1.0), "50%")],
        ),
        36 => (
            vec![leg("Output wave", p.green)],
            vec![
                x_tick(cx0 + (4.0 / 14.0) * (cx1 - cx0), "86"),
                x_tick(cx0 + (8.0 / 14.0) * (cx1 - cx0), "90"),
                x_tick(cx0 + (12.0 / 14.0) * (cx1 - cx0), "94"),
            ],
            vec![
                y_tick(lin_y(85.0, 75.0, 35.0), "85"),
                y_tick(lin_y(95.0, 75.0, 35.0), "95"),
                y_tick(lin_y(105.0, 75.0, 35.0), "105"),
            ],
        ),
        37 => (
            vec![leg("Open air sub", p.muted), leg("In room", p.green)],
            vec![
                x_tick(log_x(25.0, 15.0, 120.0), "25"),
                x_tick(log_x(40.0, 15.0, 120.0), "40"),
                x_tick(log_x(80.0, 15.0, 120.0), "80"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 36.0), "-12"),
                y_tick(lin_y(0.0, -18.0, 36.0), "0"),
                y_tick(lin_y(12.0, -18.0, 36.0), "+12"),
            ],
        ),
        38 => {
            let step = (cx1 - cx0) / 4.0;
            (
                vec![leg("EQ filter curve", p.green)],
                ["Raw", "1/12", "1/3", "Psy"]
                    .iter()
                    .enumerate()
                    .map(|(i, s)| x_tick(cx0 + step * (i as f64 + 0.5), *s))
                    .collect(),
                vec![y_tick(lin_y(8.0, 0.0, 24.0), "8"), y_tick(lin_y(16.0, 0.0, 24.0), "16")],
            )
        }
        _ => (
            vec![leg("Noise spectrum", p.green)],
            vec![x_tick(cx0, "63"), x_tick((cx0 + cx1) * 0.5, "700"), x_tick(cx1 - 8.0, "8k")],
            vec![
                y_tick(lin_y(-12.0, -22.0, 44.0), "-12"),
                y_tick(lin_y(0.0, -22.0, 44.0), "0"),
                y_tick(lin_y(12.0, -22.0, 44.0), "+12"),
            ],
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
    lo: f64,
    hi: f64,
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
        min_val: lo as f32,
        max_val: hi as f32,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soundlab::{labs_practical, labs_practical_two, labs_surfaces};

    #[test]
    fn practical_physics_and_delany_bazley_hold() {
        // Baffle step: ~-6 dB at DC, 0 dB at HF, flat when compensated in open space.
        assert!((labs_practical::baffle_step_db(10.0, 0.22) + 6.02).abs() < 0.1);
        assert!(labs_practical::baffle_step_db(20_000.0, 0.22).abs() < 0.1);
        assert!(labs_practical::baffle_net_db(80.0, 0.22, true, false).abs() < 0.01);
        assert!(labs_practical::baffle_net_db(80.0, 0.22, true, true) > 4.5);

        // Prime-7 QRD at 12 cm => ~817 Hz.
        assert!((labs_practical::qrd7_low_hz(12.0) - 816.7).abs() < 2.0);

        // Sensitivity: +6.02 dB = same SPL with 4x fewer watts (tolerance covers rounded +6 dB).
        let s1 = labs_practical::max_spl_db(86.0, 80.0, 2.0);
        let s2 = labs_practical::max_spl_db(92.0, 20.0, 2.0);
        assert!((s1 - s2).abs() < 0.025);

        // Room gain higher in car than living room; pink flat in RTA, white flat in FFT.
        assert!(labs_practical_two::room_gain_db(25.0, 2.4, true) > labs_practical_two::room_gain_db(25.0, 5.2, true));
        assert!(labs_practical_two::noise_slope_db_oct(1, true).abs() < 0.01);
        assert!(labs_practical_two::noise_slope_db_oct(0, false).abs() < 0.01);
        assert!((labs_practical_two::noise_slope_db_oct(0, true) - 3.01).abs() < 0.01);
        assert!((labs_practical_two::noise_slope_db_oct(1, false) + 3.01).abs() < 0.01);

        // Delany-Bazley stays bounded and physical across all chart frequencies/gaps.
        for thick in [5.0, 10.0, 15.0] {
            for gap in [0.0, 5.0, 10.0, 20.0] {
                for f in [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0] {
                    let a = labs_surfaces::panel_absorption(f, thick, gap);
                    assert!(a.is_finite() && (0.02..=0.99).contains(&a), "bad alpha {a} at {f}Hz {thick}/{gap}");
                }
            }
        }
    }

    #[test]
    fn practical_labs_render_cleanly_with_valid_handles() {
        let st = LabState::default();
        let pal = Pal::new(true);
        let frames = [
            labs_practical::render_baffle_step(&st, &pal),
            labs_practical::render_diffusion(&st, &pal),
            labs_practical::render_sensitivity(&st, &pal),
            labs_practical_two::render_room_gain(&st, &pal),
            labs_practical_two::render_smoothing(&st, &pal),
            labs_practical_two::render_noise(&st, &pal),
        ];
        for (i, f) in frames.iter().enumerate() {
            let lab = 34 + i;
            assert!(!f.verdict_text.is_empty());
            assert!(!f.stage_layers.is_empty());
            assert!(!f.chart_layers.is_empty());
            let (pr, sl, tg) = build_controls_practical(lab, &st, &pal);
            assert!(!pr.is_empty() || !sl.is_empty() || !tg.is_empty());
            for h in compute_handles_practical(lab, &st) {
                assert!((0.0..=1.0).contains(&h.nx) && (0.0..=1.0).contains(&h.ny));
            }
            let (leg, xt, yt) = meta_practical(lab, &pal);
            assert!(!leg.is_empty() && !xt.is_empty() && !yt.is_empty());
        }
    }

    #[test]
    fn audited_labs_fixed_physics_invariants_hold() {
        use crate::soundlab::{labs_dual_subs, labs_extra, labs_height_open, labs_room, labs_timing};
        let pal = Pal::new(true);

        // Lab 10: dead on tweeter axis (0.95 m) must have 0.0 cm path error and 0.0 dB dip.
        let mut st = LabState { vl_ear_h_m: 0.95, ..LabState::default() };
        let f10 = labs_extra::render_vertical_axis(&st, &pal);
        assert!(f10.chart_badge.contains("0.0 cm"), "expected 0.0 cm on axis, got {}", f10.chart_badge);
        assert!(f10.sum_readout.contains("+0.0 dB"), "expected +0.0 dB on axis, got {}", f10.sum_readout);

        // Lab 4: 4x4x2 m room has true peak cluster multiplicity x3 (not stacks.min(3)).
        st.rr_w_m = 4.0;
        st.rr_l_m = 4.0;
        st.rr_h_m = 2.0;
        let f4 = labs_room::render_room_ratios(&st, &pal);
        assert!(f4.verdict_text.contains("×3 @ 86 Hz"), "got {}", f4.verdict_text);

        // Lab 2: 1 sub mode 1 must be equally loud near back wall (v=0.92) as front wall (v=0.08).
        st.s_count = 1;
        st.s_mode = 1;
        st.s_seat_u = 0.50;
        st.s_seat_v = 0.08;
        let f2_front = labs_dual_subs::render_dual_subs(&st, &pal);
        st.s_seat_v = 0.92;
        let f2_back = labs_dual_subs::render_dual_subs(&st, &pal);
        assert_eq!(f2_front.stage_pills[0].text, f2_back.stage_pills[0].text);

        // Lab 13: locked in phase at LR24 crossover reads 0.0 dB (matching the chart).
        st.p_delay_ms = 0.0;
        st.p_invert = false;
        let f13 = labs_timing::render_sub_phase(&st, &pal);
        assert_eq!(f13.sum_readout, "+0.0 dB");

        // Lab 25: single glass matches sph-core GLASS_SINGLE (avg 125/250/63 Hz).
        st.op_kind = 2;
        st.op_drapes = false;
        let f25 = labs_height_open::render_openings(&st, &pal);
        assert!(f25.sum_badge.contains("Bass 35%"), "got {}", f25.sum_badge);
    }
}
