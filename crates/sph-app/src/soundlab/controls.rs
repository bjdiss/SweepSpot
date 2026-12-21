//! Contextual presets, sliders, toggles, and drag handles for all 40 Sound lab modules.

use slint::Color;

use super::catalog::{Pal, STAGE_H, STAGE_W};
use super::labs_bass::{GHOST_PX_PER_M, GHOST_WALL_X, GHOST_WALL_Y};
use super::labs_extra::{EQT_IDEAL_Y, PORT_PX_PER_M, PORT_WALL_X, VL_EAR_X, VL_FLOOR_Y, VL_PX_PER_M};
use super::labs_more::{CL_PX_PER_M, CL_WALL_X, CL_WALL_Y};
use super::labs_room::{BACK_PX_PER_M, BACK_WALL_X};
use super::labs_vertical::{FB_FLOOR_Y, FB_PX_PER_M, FB_SPK_X};
use super::state::LabState;
use crate::{LearningHandle as UiHandle, LearningPreset, LearningSlider, LearningToggle};

pub(super) fn build_controls(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    if lab >= 34 {
        super::controls_practical::build_controls_practical(lab, st, p)
    } else if lab >= 30 {
        super::controls_intuition::build_controls_intuition(lab, st, p)
    } else if lab >= 22 {
        super::controls_extra::build_controls_extra(lab, st, p)
    } else if lab <= 6 {
        controls_bass(lab, st, p)
    } else if lab <= 11 {
        controls_space(lab, st, p)
    } else {
        controls_second(lab, st, p)
    }
}

fn controls_bass(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    match lab {
        0 => (
            vec![
                preset(
                    "Stacked (1 m)",
                    (st.g_tx - 1.0).abs() < 0.03 && (st.g_ty - 1.0).abs() < 0.03,
                    "Same 1 m gap to front, side, and floor — dips pile up",
                ),
                preset(
                    "Staggered",
                    (st.g_tx - 0.75).abs() < 0.03 && (st.g_ty - 0.45).abs() < 0.03,
                    "Different gaps spread the dips so none go as deep",
                ),
            ],
            vec![slider(
                0,
                "Floor",
                &format!("{:.2} m", st.g_tz),
                0.30,
                1.60,
                0.05,
                st.g_tz,
                false,
                1.0,
                "How high the speaker sits above the floor",
            )],
            vec![toggle(0, "+6 dB EQ", st.g_eq_on, p.amber, "Turn up bass EQ — boosts both speaker AND wall mirrors")],
        ),
        1 => (
            vec![
                preset("1st note", st.m_order == 1, "1 half-wave fits wall to wall"),
                preset("2nd", st.m_order == 2, "2 half-waves fit wall to wall"),
                preset("3rd", st.m_order == 3, "3 half-waves fit wall to wall"),
                preset("4th", st.m_order == 4, "4 half-waves fit wall to wall"),
            ],
            vec![slider(
                0,
                "Length",
                &format!("{:.1} m", st.m_length_m),
                3.0,
                8.0,
                0.1,
                st.m_length_m,
                false,
                4.8,
                "Room length between walls",
            )],
            vec![],
        ),
        2 => (
            vec![
                preset("1 Sub", st.s_count == 1, "Single front subwoofer"),
                preset("2 Subs (F+B)", st.s_count == 2, "Opposite wall midpoints"),
                preset("4 Subs", st.s_count == 3, "All four wall midpoints"),
            ],
            vec![],
            vec![toggle(
                0,
                "Even note (2nd)",
                st.s_mode == 2,
                p.violet,
                "Compare odd notes (cancelled!) vs even notes",
            )],
        ),
        3 => (
            vec![
                preset("Flush (0.15 m)", (st.bw_dist_m - 0.15).abs() < 0.04, "Worst boom + vocal notch"),
                preset("0.47 m", (st.bw_dist_m - 0.47).abs() < 0.04, "Typical warning spot"),
                preset("Clear (1.0 m)", (st.bw_dist_m - 1.00).abs() < 0.04, "Clear of wall pressure boom"),
            ],
            vec![slider(
                0,
                "Gap",
                &format!("{:.2} m", st.bw_dist_m),
                0.08,
                1.50,
                0.02,
                st.bw_dist_m,
                false,
                0.15,
                "Ear distance from back wall",
            )],
            vec![],
        ),
        4 => (
            vec![
                preset(
                    "Cube 4×4×2",
                    (st.rr_w_m - 4.0).abs() < 0.1 && (st.rr_l_m - 4.0).abs() < 0.1,
                    "Exact 1:2:2 shape — booming notes pile right on top of each other",
                ),
                preset("Living", (st.rr_w_m - 4.2).abs() < 0.1 && (st.rr_l_m - 5.4).abs() < 0.1, "Typical living room"),
                preset(
                    "Golden",
                    (st.rr_w_m - 3.8).abs() < 0.1 && (st.rr_l_m - 5.6).abs() < 0.1,
                    "Well-spread proportions",
                ),
            ],
            vec![
                slider(0, "W", &format!("{:.1} m", st.rr_w_m), 2.6, 7.2, 0.1, st.rr_w_m, false, 4.0, "Room width"),
                slider(1, "L", &format!("{:.1} m", st.rr_l_m), 2.6, 7.6, 0.1, st.rr_l_m, false, 4.0, "Room length"),
            ],
            vec![],
        ),
        5 => (
            vec![
                preset("Choked (5 cm)", st.pw_gap_m < 0.08, "Jammed close to front wall"),
                preset("15 cm", (st.pw_gap_m - 0.15).abs() < 0.04, "Port breathes + strong bass gain"),
                preset("60 cm", (st.pw_gap_m - 0.60).abs() < 0.06, "Open, neutral bass"),
            ],
            vec![slider(
                0,
                "Gap",
                &format!("{:.0} cm", st.pw_gap_m * 100.0),
                0.02,
                1.10,
                0.02,
                st.pw_gap_m,
                false,
                0.15,
                "Back of cabinet to wall",
            )],
            vec![toggle(0, "Rear port", st.pw_rear_port, p.violet, "Toggle rear-ported vs front-ported cabinet")],
        ),
        _ => (
            vec![
                preset("Open", st.cl_x_m > 0.9 && st.cl_y_m > 0.7, "Away from both walls"),
                preset("Wall", st.cl_x_m < 0.4 && st.cl_y_m > 0.6, "Near one wall"),
                preset("Corner", st.cl_x_m < 0.4 && st.cl_y_m < 0.4, "Tucked into corner"),
            ],
            vec![],
            vec![toggle(0, "On floor", st.cl_on_floor, p.amber, "Toggle floor boundary coupling")],
        ),
    }
}

fn controls_space(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    match lab {
        7 => (
            vec![
                preset("Normal", !st.scw_swapped, "Sub in corner, ears on couch"),
                preset("Swap Sub ↔ Ears", st.scw_swapped, "Sub on couch, ears in corner"),
            ],
            vec![],
            vec![],
        ),
        8 => (
            vec![
                preset("Low tower", (st.fb_spk_h_m - 0.45).abs() < 0.05, "Low woofer pushes dip higher"),
                preset("Standmount", (st.fb_spk_h_m - 0.85).abs() < 0.05, "Classic mid-height woofer"),
            ],
            vec![slider(
                0,
                "Height",
                &format!("{:.2} m", st.fb_spk_h_m),
                0.30,
                1.35,
                0.05,
                st.fb_spk_h_m,
                false,
                0.72,
                "Woofer height off floor",
            )],
            vec![toggle(0, "Thick rug", st.fb_rug_on, p.green, "Compare bare hardwood vs thick rug")],
        ),
        9 => (
            vec![
                preset("Living", st.sc_room == 0, "Normal living room (flip ≈ 151 Hz)"),
                preset("Studio", st.sc_room == 1, "Small treated room (flip ≈ 177 Hz)"),
                preset("Large", st.sc_room == 2, "Big echoey room (flip ≈ 115 Hz)"),
            ],
            vec![slider(
                0,
                "Freq",
                &fmt_hz(st.sc_freq_hz),
                40.0_f64.ln(),
                2000.0_f64.ln(),
                0.02,
                st.sc_freq_hz.ln(),
                false,
                150.0_f64.ln(),
                "Slide pitch from deep bass up to high treble",
            )],
            vec![],
        ),
        10 => (
            vec![
                preset("Low sofa", (st.vl_ear_h_m - 0.65).abs() < 0.05, "Slouched below tweeter"),
                preset("Ear level", (st.vl_ear_h_m - 0.95).abs() < 0.05, "Aligned with tweeter axis"),
                preset("Standing", (st.vl_ear_h_m - 1.35).abs() < 0.05, "Standing far above axis"),
            ],
            vec![slider(
                0,
                "Ears",
                &format!("{:.2} m", st.vl_ear_h_m),
                0.45,
                1.45,
                0.02,
                st.vl_ear_h_m,
                false,
                0.95,
                "Listener ear height off floor",
            )],
            vec![],
        ),
        _ => (
            vec![],
            vec![],
            vec![
                toggle(0, "Rug", st.ab_rug, p.blue, "Absorbs treble strongly, bass almost zero"),
                toggle(1, "Sofa", st.ab_sofa, p.amber, "Absorbs mids & treble, tiny bass effect"),
                toggle(2, "Bass traps", st.ab_traps, p.green, "Thick corner traps tame lingering bass"),
            ],
        ),
    }
}

fn controls_second(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    match lab {
        12 => (
            vec![
                preset("40 Hz", st.ex_freq_hz < 46.0, "Deep bass — massive cone travel"),
                preset("80 Hz XO", (st.ex_freq_hz - 80.0).abs() < 5.0, "Typical crossover point"),
                preset("160 Hz", st.ex_freq_hz > 140.0, "Easy upper bass"),
            ],
            vec![slider(
                0,
                "Freq",
                &fmt_hz(st.ex_freq_hz),
                30.0_f64.ln(),
                200.0_f64.ln(),
                0.02,
                st.ex_freq_hz.ln(),
                false,
                55.0_f64.ln(),
                "Lower notes ask the cone to move 4× farther per octave",
            )],
            vec![],
        ),
        13 => (
            vec![
                preset("60 Hz", (st.p_xover_hz - 60.0).abs() < 1.0, "Low crossover"),
                preset("80 Hz", (st.p_xover_hz - 80.0).abs() < 1.0, "Standard crossover"),
                preset("100 Hz", (st.p_xover_hz - 100.0).abs() < 1.0, "Higher crossover"),
            ],
            vec![slider(
                0,
                "Sub delay",
                &format!("{:+.1} ms", st.p_delay_ms),
                -12.0,
                15.0,
                0.2,
                st.p_delay_ms,
                true,
                0.0,
                "Delay the sub so its waves arrive in step with the mains",
            )],
            vec![toggle(0, "Flip 180°", st.p_invert, p.violet, "Flip the sub wave upside-down (peaks become valleys)")],
        ),
        14 => (
            vec![
                preset("Centered", (st.st_seat_x - STAGE_W * 0.5).abs() < 3.0, "Exact midpoint between L and R"),
                preset(
                    "15 cm diff",
                    (st.st_seat_x - (STAGE_W * 0.5 + 22.0)).abs() < 4.0,
                    "15 cm path delta pulls image",
                ),
                preset(
                    "30 cm diff",
                    (st.st_seat_x - (STAGE_W * 0.5 + 44.0)).abs() < 4.0,
                    "30 cm path delta — strong pull",
                ),
            ],
            vec![],
            vec![],
        ),
        15 => (
            vec![
                preset("Narrow (40°)", st.eqt_seat_y > 280.0, "Cramped mono-ish stage"),
                preset("Sweet 60°", (st.eqt_seat_y - EQT_IDEAL_Y).abs() < 12.0, "Exact equilateral triangle"),
                preset("Wide (90°)", st.eqt_seat_y < 168.0, "Hollow gap in center"),
            ],
            vec![],
            vec![],
        ),
        16 => (
            vec![
                preset("Straight (0°)", st.ti_deg < 3.0, "Faced straight forward"),
                preset("At ears (30°)", (st.ti_deg - 30.0).abs() < 3.0, "Aimed at listener"),
                preset("Crossed (45°)", (st.ti_deg - 45.0).abs() < 3.0, "Crossed in front of seat"),
            ],
            vec![slider(
                0,
                "Toe-in",
                &format!("{:.0}°", st.ti_deg),
                0.0,
                50.0,
                1.0,
                st.ti_deg,
                false,
                30.0,
                "Rotate speakers inward",
            )],
            vec![],
        ),
        17 => (
            vec![
                preset("Close wall", st.r_spk_x < 210.0, "Strong fast comb teeth"),
                preset("Pulled in", st.r_spk_x >= 280.0, "More delay between direct and bounce"),
            ],
            vec![],
            vec![toggle(0, "Absorption panel", st.r_panel_on, p.green, "Place −10 dB panel at reflection point")],
        ),
        18 => (
            vec![
                preset("Fused (8 ms)", st.clr_delay_ms < 12.0, "Adds fullness & clarity"),
                preset("Spacious (26 ms)", (st.clr_delay_ms - 26.0).abs() < 4.0, "Sense of room size"),
                preset("Muddy (70 ms)", (st.clr_delay_ms - 70.0).abs() < 8.0, "Past the 50 ms fusion cutoff"),
                preset("Slapback (110 ms)", st.clr_delay_ms > 98.0, "Distinct separate echo"),
            ],
            vec![slider(
                0,
                "Delay",
                &format!("{:.0} ms", st.clr_delay_ms),
                4.0,
                120.0,
                1.0,
                st.clr_delay_ms,
                false,
                14.0,
                "Echo arrival delay",
            )],
            vec![],
        ),
        19 => (
            vec![
                preset("Sofa", st.d_obstacle == 0, "1.15 × 0.90 m obstacle"),
                preset("Thin wall", st.d_obstacle == 1, "2.0 m wide barrier"),
            ],
            vec![slider(
                0,
                "Freq",
                &fmt_hz(st.d_freq_hz),
                40.0_f64.ln(),
                4000.0_f64.ln(),
                0.02,
                st.d_freq_hz.ln(),
                false,
                120.0_f64.ln(),
                "Sweep from 40 Hz bass to 4 kHz treble",
            )],
            vec![],
        ),
        20 => (
            vec![
                preset("No EQ", st.ce_mode == 0, "Raw 3-seat sofa response"),
                preset("EQ middle only", st.ce_mode == 1, "Flattens middle seat — watch side seats!"),
                preset("Average couch", st.ce_mode == 2, "SweepSpot-style shared cut-only EQ"),
            ],
            vec![],
            vec![],
        ),
        _ => (
            vec![
                preset("Peak (+8 dB)", st.eq_is_peak, "A loud note where the room rings too long"),
                preset("Dip (−12 dB)", !st.eq_is_peak, "A quiet spot where two waves cancel out"),
            ],
            vec![slider(
                0,
                "EQ",
                &format!("{:+.1} dB", st.eq_gain_db),
                -12.0,
                12.0,
                0.5,
                st.eq_gain_db,
                true,
                0.0,
                "Apply peaking EQ cut or boost",
            )],
            vec![toggle(
                0,
                "Auto-cut peak",
                st.eq_is_peak && (st.eq_gain_db + 8.0).abs() < 0.5,
                p.green,
                "Cut resonance to 0 dB cleanly",
            )],
        ),
    }
}

pub(super) fn compute_handles(lab: usize, st: &LabState) -> Vec<UiHandle> {
    if lab >= 34 {
        return super::controls_practical::compute_handles_practical(lab, st);
    }
    if lab >= 30 {
        return super::controls_intuition::compute_handles_intuition(lab, st);
    }
    if lab >= 22 {
        return super::controls_extra::compute_handles_extra(lab, st);
    }
    match lab {
        0 => vec![handle(
            0,
            (GHOST_WALL_X + st.g_x * GHOST_PX_PER_M) / STAGE_W,
            (GHOST_WALL_Y + st.g_y * GHOST_PX_PER_M) / STAGE_H,
            0.06,
            "Drag speaker",
        )],
        1 => vec![handle(0, (64.0 + st.m_seat_u * (STAGE_W - 128.0)) / STAGE_W, 0.5, 0.06, "Drag seat")],
        2 => vec![handle(
            0,
            (110.0 + st.s_seat_u * (STAGE_W - 220.0)) / STAGE_W,
            (44.0 + st.s_seat_v * (STAGE_H - 88.0)) / STAGE_H,
            0.06,
            "Drag seat",
        )],
        3 => vec![handle(0, (BACK_WALL_X - st.bw_dist_m * BACK_PX_PER_M) / STAGE_W, 0.52, 0.08, "Drag sofa")],
        5 => vec![handle(0, (PORT_WALL_X + st.pw_gap_m * PORT_PX_PER_M + 44.0) / STAGE_W, 0.52, 0.11, "Drag speaker")],
        6 => vec![handle(
            0,
            (CL_WALL_X + st.cl_x_m * CL_PX_PER_M) / STAGE_W,
            (CL_WALL_Y + st.cl_y_m * CL_PX_PER_M) / STAGE_H,
            0.07,
            "Drag sub",
        )],
        7 => {
            let (su, sv, eu, ev) = if st.scw_swapped {
                (st.scw_b_u, st.scw_b_v, st.scw_a_u, st.scw_a_v)
            } else {
                (st.scw_a_u, st.scw_a_v, st.scw_b_u, st.scw_b_v)
            };
            vec![
                handle(
                    0,
                    (110.0 + su * (STAGE_W - 220.0)) / STAGE_W,
                    (48.0 + sv * (STAGE_H - 96.0)) / STAGE_H,
                    0.06,
                    "Drag Sub",
                ),
                handle(
                    1,
                    (110.0 + eu * (STAGE_W - 220.0)) / STAGE_W,
                    (48.0 + ev * (STAGE_H - 96.0)) / STAGE_H,
                    0.06,
                    "Drag Ears",
                ),
            ]
        }
        8 => vec![handle(
            0,
            FB_SPK_X / STAGE_W,
            (FB_FLOOR_Y - st.fb_spk_h_m * FB_PX_PER_M) / STAGE_H,
            0.07,
            "Drag woofer height",
        )],
        10 => vec![handle(
            0,
            VL_EAR_X / STAGE_W,
            (VL_FLOOR_Y - st.vl_ear_h_m * VL_PX_PER_M) / STAGE_H,
            0.07,
            "Drag ear height",
        )],
        14 => vec![handle(0, st.st_seat_x / STAGE_W, st.st_seat_y / STAGE_H, 0.06, "Drag seat")],
        15 => vec![handle(0, 0.5, st.eqt_seat_y / STAGE_H, 0.07, "Drag seat forward or back")],
        17 => vec![
            handle(0, st.r_spk_x / STAGE_W, 112.0 / STAGE_H, 0.06, "Drag speaker"),
            handle(1, st.r_seat_x / STAGE_W, 332.0 / STAGE_H, 0.06, "Drag seat"),
        ],
        19 => vec![handle(0, st.d_obs_nx, st.d_obs_ny, 0.09, "Drag obstacle")],
        _ => vec![],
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
fn fmt_hz(f: f64) -> String {
    if f >= 1000.0 {
        format!("{:.1} kHz", f / 1000.0)
    } else {
        format!("{f:.0} Hz")
    }
}
