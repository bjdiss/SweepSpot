//! Bass Graphs overlay plot: coherent sum, leave-one-out, power sum, target, and per-speaker curves.

use super::{
    channel_color, data_line, data_line_with_delta, fill_band, legend_tip, line, sample_delta, Axes, PlotData, View,
    CROSSOVER_COLOR, POWER_SUM_COLOR, ROLE_PRIMARY, ROLE_REFERENCE, ROLE_SECONDARY, SPREAD_BAND, SYSTEM_COLOR,
    TARGET_LINE,
};
use crate::{Curve, LegendItem};
use slint::Color;
use sph_core::bass_breakdown::BassBreakdown;
use std::fmt::Write;

#[inline]
pub(super) fn opts_is_focused(focused: Option<usize>, index: usize) -> bool {
    focused == Some(index)
}

// ------------------------------------------------------------------------------------------
// Bass Graphs tab: component overlay, leave-one-out impact / interference, relative phase
// ------------------------------------------------------------------------------------------

const BASS_TICKS_250: &[(f64, &str)] = &[
    (20.0, "20"),
    (30.0, "30"),
    (40.0, "40"),
    (50.0, "50"),
    (60.0, "60"),
    (80.0, "80"),
    (100.0, "100"),
    (120.0, "120"),
    (150.0, "150"),
    (200.0, "200"),
    (250.0, "250"),
];

pub(super) fn bass_ticks_for(f_max: f64) -> &'static [(f64, &'static str)] {
    if f_max <= 260.0 {
        BASS_TICKS_250
    } else {
        View::Bass.ticks()
    }
}

pub(super) fn push_crossover_marker(
    axes: &Axes,
    curves: &mut Vec<Curve>,
    leg: &mut Vec<LegendItem>,
    fc: Option<f64>,
    with_legend: bool,
) {
    let Some(fc) = fc.filter(|f| *f >= axes.f0 && *f <= axes.f1) else {
        return;
    };
    let x = axes.x(fc);
    let mut cmd = String::new();
    let mut y = 20.0_f64;
    while y < 1000.0 {
        let y2 = (y + 20.0).min(1000.0);
        let _ = write!(cmd, "M {x:.1} {y:.1} L {x:.1} {y2:.1} ");
        y += 38.0;
    }
    curves.push(line(cmd, CROSSOVER_COLOR, 1.4, false));
    if with_legend {
        leg.push(legend_tip(
            format!("XO {fc:.0} Hz"),
            format!("Active 4th-order (LR24) crossover between mains and subwoofers ({fc:.0} Hz)"),
            CROSSOVER_COLOR,
            2,
        ));
    }
}

/// Visual options for [`build_bass_overlay`].
#[derive(Clone, Copy, Debug)]
pub struct BassOverlayOptions {
    /// Optional focused component index (highlights that component and shows the "without X" curve).
    pub focused: Option<usize>,
    pub show_target: bool,
    pub show_power_sum: bool,
    pub show_baseline: bool,
    pub dark: bool,
    /// Upper plot frequency (250 Hz for Room Planner, 250 or 500 Hz for Measured).
    pub f_max_hz: f64,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn push_overlay_reference_layers(
    bd: &BassBreakdown,
    opts: &BassOverlayOptions,
    axes: &Axes,
    f0: f64,
    f1: f64,
    curves: &mut Vec<Curve>,
    leg: &mut Vec<LegendItem>,
) -> (Option<Vec<f32>>, Option<Vec<f32>>, Option<Vec<f32>>) {
    // Evaluation band marker along the top edge (neutral slate so it never blends with Seat range).
    let (ba, bb) = (axes.x(bd.band.0.max(f0)), axes.x(bd.band.1.min(f1)));
    let band_col = Color::from_argb_u8(if opts.dark { 75 } else { 65 }, 148, 163, 184);
    curves.push(fill_band(format!("M {ba:.1} 0 L {bb:.1} 0 L {bb:.1} 6 L {ba:.1} 6 Z"), band_col));

    let mut target_samples: Option<Vec<f32>> = None;
    if opts.show_target {
        if let Some(target) = &bd.target_db {
            let ts = axes.sample(&bd.grid, target);
            curves.push(data_line(
                axes.dashed_path(&bd.grid, target, 10.0, 8.0),
                TARGET_LINE,
                1.5,
                false,
                "Target (T)",
                ROLE_REFERENCE,
                ts.clone(),
            ));
            target_samples = Some(ts);
            leg.push(legend_tip("Target (T)", "Preference curve aligned to baseline bass level", TARGET_LINE, 2));
        }
    }

    if let Some((lo, hi)) = &bd.spread_db {
        curves.push(fill_band(axes.band(&bd.grid, lo, hi), SPREAD_BAND));
        leg.push(legend_tip("Seat range", "Min–max spread across listening points", SPREAD_BAND.with_alpha(0.65), 1));
    }

    push_crossover_marker(axes, curves, leg, bd.crossover_hz, true);

    let mut power_samples: Option<Vec<f32>> = None;
    if opts.show_power_sum && bd.active_count >= 2 {
        let ps = axes.sample(&bd.grid, &bd.power_sum_db);
        let p_role = if target_samples.is_none() && !(opts.show_baseline && bd.has_overrides) {
            ROLE_REFERENCE
        } else {
            ROLE_SECONDARY
        };
        curves.push(data_line(
            axes.dashed_path(&bd.grid, &bd.power_sum_db, 7.0, 6.0),
            POWER_SUM_COLOR,
            1.3,
            false,
            "Ideal sum",
            p_role,
            ps.clone(),
        ));
        power_samples = Some(ps);
        leg.push(legend_tip(
            "Ideal sum",
            "Power sum of enabled speakers — what you would get if they had zero phase interaction",
            POWER_SUM_COLOR,
            2,
        ));
    }

    let mut baseline_samples: Option<Vec<f32>> = None;
    if opts.show_baseline && bd.has_overrides {
        let bs = axes.sample(&bd.grid, &bd.baseline_sum_db);
        let b_role = if target_samples.is_none() { ROLE_REFERENCE } else { ROLE_SECONDARY };
        curves.push(data_line(
            axes.dashed_path(&bd.grid, &bd.baseline_sum_db, 14.0, 9.0),
            SYSTEM_COLOR.with_alpha(0.75),
            1.7,
            false,
            "Original sum",
            b_role,
            bs.clone(),
        ));
        baseline_samples = Some(bs);
        leg.push(legend_tip(
            "Original sum",
            "Baseline coherent sum before muting or gain/delay/polarity adjustments",
            SYSTEM_COLOR.with_alpha(0.8),
            2,
        ));
    }

    (target_samples, power_samples, baseline_samples)
}

/// Large overlay plot of every bass component alongside the final coherent sum, power sum,
/// optional preference target, and dashed "without focused component" / baseline reference curves.
pub fn build_bass_overlay(bd: &BassBreakdown, opts: &BassOverlayOptions) -> PlotData {
    let f0 = 20.0;
    let f1 = opts.f_max_hz.max(200.0);
    let ticks = bass_ticks_for(f1);

    // Anchor Y-axis peak on baseline + active coherent sum + components so muting does not jump.
    let mut max = f64::NEG_INFINITY;
    let mut scan = |vals: &[f64]| {
        for (&f, &v) in bd.grid.iter().zip(vals) {
            if f >= f0 && f <= f1 && v.is_finite() {
                max = max.max(v);
            }
        }
    };
    scan(&bd.baseline_sum_db);
    scan(&bd.coherent_sum_db);
    for c in &bd.components {
        if c.enabled {
            scan(&c.curve_db);
        }
    }
    if !max.is_finite() {
        max = 10.0;
    }
    let step = 5.0;
    let top = ((max + 4.0) / step).ceil() * step;
    let axes = Axes { f0, f1, top, bottom: top - 40.0 };

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    let (target_samples, power_samples, baseline_samples) =
        push_overlay_reference_layers(bd, opts, &axes, f0, f1, &mut curves, &mut leg);

    // If a component is focused and enabled with >= 2 active, show the sum without it for instant A/B.
    if let Some(fi) = opts.focused.filter(|&i| i < bd.components.len()) {
        let comp = &bd.components[fi];
        if comp.enabled && bd.active_count >= 2 {
            let cmp_color = Color::from_argb_u8(190, 156, 163, 175);
            curves.push(data_line(
                axes.dashed_path(&bd.grid, &comp.compare_sum_db, 10.0, 7.0),
                cmp_color,
                1.7,
                false,
                format!("Without {}", comp.short_label),
                ROLE_SECONDARY,
                axes.sample(&bd.grid, &comp.compare_sum_db),
            ));
            leg.push(legend_tip(
                format!("Without {}", comp.short_label),
                format!("Coherent sum of all other enabled speakers without {}", comp.label),
                cmp_color,
                2,
            ));
        }
    }

    // Individual component curves.
    for (k, comp) in bd.components.iter().enumerate() {
        let color = channel_color(k);
        let is_focused = opts.focused == Some(k);
        if !comp.enabled {
            if is_focused {
                curves.push(data_line(
                    axes.dashed_path(&bd.grid, &comp.curve_db, 8.0, 8.0),
                    color.with_alpha(0.6),
                    1.6,
                    false,
                    format!("{} (muted)", comp.short_label),
                    ROLE_SECONDARY,
                    axes.sample(&bd.grid, &comp.curve_db),
                ));
                leg.push(legend_tip(
                    format!("{} (muted)", comp.short_label),
                    format!("{} is muted (drawn dashed for reference)", comp.label),
                    color.with_alpha(0.6),
                    2,
                ));
            }
            continue;
        }
        let (width, faded) = match opts.focused {
            Some(fi) if fi == k => (2.4, false),
            Some(_) => (1.3, true),
            None => (1.7, false),
        };
        let cs = axes.sample(&bd.grid, &comp.curve_db);
        let role = if is_focused { ROLE_PRIMARY } else { ROLE_SECONDARY };
        if is_focused {
            if let Some(ref ts) = target_samples {
                let ds = sample_delta(&cs, ts);
                curves.push(data_line_with_delta(
                    axes.path(&bd.grid, &comp.curve_db),
                    color,
                    width,
                    faded,
                    comp.short_label.clone(),
                    role,
                    cs,
                    ds,
                    "T",
                ));
            } else {
                curves.push(data_line(
                    axes.path(&bd.grid, &comp.curve_db),
                    color,
                    width,
                    faded,
                    comp.short_label.clone(),
                    role,
                    cs,
                ));
            }
        } else {
            curves.push(data_line(
                axes.path(&bd.grid, &comp.curve_db),
                color,
                width,
                faded,
                comp.short_label.clone(),
                role,
                cs,
            ));
        }
        leg.push(legend_tip(comp.short_label.clone(), comp.label.clone(), color, 0));
    }

    // Final coherent sum drawn boldest on top.
    if bd.active_count > 0 {
        let sum_color = if opts.dark { Color::from_rgb_u8(248, 250, 252) } else { Color::from_rgb_u8(15, 23, 42) };
        let sum_s = axes.sample(&bd.grid, &bd.coherent_sum_db);
        let path = axes.path(&bd.grid, &bd.coherent_sum_db);
        if let Some(ref ts) = target_samples {
            let ds = sample_delta(&sum_s, ts);
            curves.push(data_line_with_delta(path, sum_color, 2.8, false, "Final sum", ROLE_PRIMARY, sum_s, ds, "T"));
        } else if let Some(ref bs) = baseline_samples {
            let ds = sample_delta(&sum_s, bs);
            curves.push(data_line_with_delta(
                path,
                sum_color,
                2.8,
                false,
                "Final sum",
                ROLE_PRIMARY,
                sum_s,
                ds,
                "original",
            ));
        } else if let Some(ref ps) = power_samples {
            let ds = sample_delta(&sum_s, ps);
            curves.push(data_line_with_delta(
                path,
                sum_color,
                2.8,
                false,
                "Final sum",
                ROLE_PRIMARY,
                sum_s,
                ds,
                "power sum",
            ));
        } else {
            curves.push(data_line(path, sum_color, 2.8, false, "Final sum", ROLE_PRIMARY, sum_s));
        }
        leg.push(legend_tip(
            "Final sum",
            "Actual coherent bass response heard at the listening area (all enabled components summed in phase)",
            sum_color,
            0,
        ));
    }

    let mut data = axes.data_with_ticks(ticks, step, "dB", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}
