//! Controls, handles, legends, axis ticks, mutations, and physics tests for Labs 30–33.

use slint::Color;

use super::catalog::{Pal, STAGE_H, STAGE_W};
use super::labs_intuition::{cd_dist_to_x, cd_x_to_dist};
use super::state::LabState;
use super::svg::{chart_frame, x_tick, y_tick};
use crate::{LearningHandle as UiHandle, LearningLegend, LearningPreset, LearningSlider, LearningTick, LearningToggle};

pub(super) fn build_controls_intuition(
    lab: usize,
    st: &LabState,
    p: &Pal,
) -> (Vec<LearningPreset>, Vec<LearningSlider>, Vec<LearningToggle>) {
    match lab {
        30 => (
            vec![
                preset("1 speaker", st.db_spk_mode == 0, "Baseline single speaker"),
                preset("2 spk music (+3 dB)", st.db_spk_mode == 1, "Uncorrelated music adds +3 dB"),
                preset("2 spk in phase (+6 dB)", st.db_spk_mode == 2, "Identical wave in phase adds +6 dB"),
            ],
            vec![slider(
                0,
                "Power",
                &format!("{:.0} W", st.db_watts),
                10.0,
                1000.0,
                10.0,
                st.db_watts,
                false,
                10.0,
                "Amplifier watts (10 W = 1× baseline; 100 W = 2× perceived loudness)",
            )],
            vec![],
        ),
        31 => (
            vec![
                preset("Bare (0.9 s)", (st.cd_rt60_s - 0.90).abs() < 0.08, "Echoey bare room (equal point ≈ 0.80 m)"),
                preset("Normal (0.45 s)", (st.cd_rt60_s - 0.45).abs() < 0.08, "Furnished living room (≈ 1.13 m)"),
                preset("Treated (0.25 s)", (st.cd_rt60_s - 0.25).abs() < 0.08, "Damped studio room (≈ 1.51 m)"),
            ],
            vec![slider(
                0,
                "Seat",
                &format!("{:.2} m", st.cd_dist_m),
                0.5,
                4.6,
                0.05,
                st.cd_dist_m,
                false,
                2.4,
                "Distance from speaker to listening seat",
            )],
            vec![toggle(
                0,
                "Volume −10 dB",
                st.cd_quiet,
                p.amber,
                "Turn playback down — both direct and echo drop together!",
            )],
        ),
        32 => (
            vec![
                preset("Foam (3 dB)", st.gl_material == 0, "Acoustic foam stops echo, not noise"),
                preset("Hollow door", st.gl_material == 1, "Lightweight 30 dB door"),
                preset("Solid door", st.gl_material == 2, "Heavy airtight 45 dB door"),
            ],
            vec![slider(
                0,
                "Gap",
                &format!("{:.1}%", st.gl_gap_pct),
                0.0,
                5.0,
                0.1,
                st.gl_gap_pct,
                false,
                1.0,
                "Percentage of the doorway left open as an air crack",
            )],
            vec![],
        ),
        _ => (
            vec![
                preset("1 center", st.mc_mode == 0, "Single speaker playing dialogue — no comb dips"),
                preset("2 close (0.5 m)", st.mc_mode == 1, "Dual side-by-side speakers playing mono"),
                preset("Stereo (1.8 m)", st.mc_mode == 2, "Normal L/R pair playing centered voice"),
            ],
            vec![slider(
                0,
                "Head",
                &format!("{:+.0} cm", st.mc_head_cm),
                -30.0,
                30.0,
                1.0,
                st.mc_head_cm,
                true,
                0.0,
                "Shift listener's head left or right off center",
            )],
            vec![],
        ),
    }
}

pub(super) fn compute_handles_intuition(lab: usize, st: &LabState) -> Vec<UiHandle> {
    match lab {
        31 => vec![handle(0, cd_dist_to_x(st.cd_dist_m) / STAGE_W, 0.50, 0.08, "Drag seat closer or farther")],
        33 => vec![handle(
            0,
            (STAGE_W * 0.5 + st.mc_head_cm * 5.2) / STAGE_W,
            336.0 / STAGE_H,
            0.08,
            "Drag head sideways",
        )],
        _ => vec![],
    }
}

pub(super) fn apply_preset_intuition(lab: usize, st: &mut LabState, idx: usize) {
    match lab {
        30 => st.db_spk_mode = idx.min(2) as i32,
        31 => st.cd_rt60_s = [0.90, 0.45, 0.25][idx.min(2)],
        32 => st.gl_material = idx.min(2) as i32,
        _ => st.mc_mode = idx.min(2) as i32,
    }
}

pub(super) fn apply_slider_intuition(lab: usize, st: &mut LabState, val: f64) {
    match lab {
        30 => st.db_watts = val,
        31 => st.cd_dist_m = val,
        32 => st.gl_gap_pct = val,
        _ => st.mc_head_cm = val,
    }
}

pub(super) fn apply_toggle_intuition(lab: usize, st: &mut LabState) {
    if lab == 31 {
        st.cd_quiet = !st.cd_quiet;
    }
}

pub(super) fn handle_drag_intuition(lab: usize, st: &mut LabState, nx: f32) {
    let px = nx as f64 * STAGE_W;
    match lab {
        31 => st.cd_dist_m = cd_x_to_dist(px),
        33 => st.mc_head_cm = ((px - STAGE_W * 0.5) / 5.2).clamp(-30.0, 30.0),
        _ => {}
    }
}

pub(super) fn meta_intuition(lab: usize, p: &Pal) -> (Vec<LearningLegend>, Vec<LearningTick>, Vec<LearningTick>) {
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let log_x = |f: f64, lo: f64, hi: f64| cx0 + (f / lo).ln() / (hi / lo).ln() * (cx1 - cx0);
    let lin_y = |v: f64, lo: f64, span: f64| cy1 - (v - lo) / span * (cy1 - cy0);
    match lab {
        30 => (
            vec![leg("10 W baseline", p.muted), leg("Current loudness", p.green)],
            vec![
                x_tick(cx0 + (90.0 / 990.0) * (cx1 - cx0), "100W"),
                x_tick(cx0 + (490.0 / 990.0) * (cx1 - cx0), "500W"),
                x_tick(cx1 - 12.0, "1kW"),
            ],
            vec![
                y_tick(lin_y(1.0, 0.8, 5.4), "1×"),
                y_tick(lin_y(2.0, 0.8, 5.4), "2×"),
                y_tick(lin_y(4.0, 0.8, 5.4), "4×"),
            ],
        ),
        31 => (
            vec![leg("Direct speaker", p.blue), leg("Room echo", p.red)],
            vec![
                x_tick(log_x(1.0, 0.5, 4.6), "1m"),
                x_tick(log_x(2.0, 0.5, 4.6), "2m"),
                x_tick(log_x(4.0, 0.5, 4.6), "4m"),
            ],
            vec![y_tick(lin_y(-12.0, -24.0, 34.0), "-12"), y_tick(lin_y(0.0, -24.0, 34.0), "0")],
        ),
        32 => (
            vec![leg("Noise outside", p.blue), leg("Leaks through", p.red)],
            vec![
                x_tick(cx0 + (1.0 / 5.0) * (cx1 - cx0), "1%"),
                x_tick(cx0 + (2.5 / 5.0) * (cx1 - cx0), "2.5%"),
                x_tick(cx0 + (4.0 / 5.0) * (cx1 - cx0), "4%"),
            ],
            vec![
                y_tick(lin_y(15.0, 0.0, 50.0), "15"),
                y_tick(lin_y(30.0, 0.0, 50.0), "30"),
                y_tick(lin_y(45.0, 0.0, 50.0), "45"),
            ],
        ),
        _ => (
            vec![leg("Left", p.blue), leg("Right", p.red), leg("Sum", p.green)],
            vec![
                x_tick(log_x(600.0, 300.0, 6000.0), "600"),
                x_tick(log_x(1500.0, 300.0, 6000.0), "1.5k"),
                x_tick(log_x(4000.0, 300.0, 6000.0), "4k"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 24.0), "-12"),
                y_tick(lin_y(0.0, -18.0, 24.0), "0"),
                y_tick(lin_y(4.0, -18.0, 24.0), "+4"),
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
    use crate::soundlab::{labs_intuition, labs_intuition_two};

    #[test]
    fn db_math_critical_distance_and_gap_leak_match_physics() {
        let (db_100, loud_100) = labs_intuition::db_and_loudness(100.0, 0);
        assert!((db_100 - 10.0).abs() < 0.01);
        assert!((loud_100 - 2.0).abs() < 0.01);
        let (db_corr, _) = labs_intuition::db_and_loudness(10.0, 2);
        assert!((db_corr - 6.02).abs() < 0.02);

        let dc_bare = labs_intuition::critical_distance_m(70.0, 0.90);
        let dc_treat = labs_intuition::critical_distance_m(70.0, 0.25);
        assert!(dc_treat > dc_bare * 1.8);

        let sealed = labs_intuition_two::effective_tl_db(45.0, 0.0);
        let one_pct = labs_intuition_two::effective_tl_db(45.0, 0.01);
        assert!((sealed - 45.0).abs() < 0.05);
        assert!((one_pct - 20.0).abs() < 0.2, "expected ~20 dB at 1% gap, got {one_pct}");
    }

    #[test]
    fn intuition_labs_render_cleanly_with_valid_handles() {
        let st = LabState::default();
        let pal = Pal::new(true);
        let frames = [
            labs_intuition::render_db_power(&st, &pal),
            labs_intuition::render_critical_dist(&st, &pal),
            labs_intuition_two::render_gap_leak(&st, &pal),
            labs_intuition_two::render_mono_comb(&st, &pal),
        ];
        for (i, f) in frames.iter().enumerate() {
            let lab = 30 + i;
            assert!(!f.verdict_text.is_empty());
            assert!(!f.stage_layers.is_empty());
            assert!(!f.chart_layers.is_empty());
            for h in compute_handles_intuition(lab, &st) {
                assert!((0.0..=1.0).contains(&h.nx) && (0.0..=1.0).contains(&h.ny));
            }
            let (leg, xt, yt) = meta_intuition(lab, &pal);
            assert!(!leg.is_empty() && !xt.is_empty() && !yt.is_empty());
        }
    }
}
