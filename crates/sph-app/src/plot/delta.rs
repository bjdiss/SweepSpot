//! A vs B delta comparison plots (Selected − Compared) for frequency response and summed bass.

use super::{channel_color, legend_tip, line, Axes, PlotData, View, DELTA_QUIET_BAND, DELTA_ZERO_LINE, SYSTEM_COLOR};
use crate::Curve;
use slint::Color;
use sph_core::assess::SystemView;
use sph_core::insights::MeasurementReport;

const DELTA_POS_FILL: Color = Color::from_argb_u8(64, 59, 130, 246);
const DELTA_NEG_FILL: Color = Color::from_argb_u8(64, 245, 158, 11);

/// Sample `src_vals` (on `src_grid`) onto `dst_grid` via linear interpolation in frequency.
pub(super) fn interp_on_grid(src_grid: &[f64], src_vals: &[f64], dst_grid: &[f64]) -> Vec<f64> {
    if src_grid.len() == dst_grid.len()
        && src_grid.iter().zip(dst_grid).all(|(a, b)| (a - b).abs() <= 1e-6 * a.abs().max(1.0))
    {
        return src_vals.to_vec();
    }
    if src_grid.is_empty() || src_vals.is_empty() {
        return vec![f64::NAN; dst_grid.len()];
    }
    let n = src_grid.len().min(src_vals.len());
    let mut out = Vec::with_capacity(dst_grid.len());
    let mut j = 0usize;
    for &f in dst_grid {
        while j + 1 < n && src_grid[j + 1] < f {
            j += 1;
        }
        if f <= src_grid[0] {
            out.push(src_vals[0]);
        } else if j + 1 >= n {
            out.push(src_vals[n - 1]);
        } else {
            let t = ((f - src_grid[j]) / (src_grid[j + 1] - src_grid[j]).max(1e-12)).clamp(0.0, 1.0);
            out.push(src_vals[j] + (src_vals[j + 1] - src_vals[j]) * t);
        }
    }
    out
}

fn format_freq(f: f64) -> String {
    if f >= 1000.0 {
        format!("{:.1} kHz", f / 1000.0)
    } else {
        format!("{f:.0} Hz")
    }
}

pub(super) fn delta_axes(view: View, series: &[(&[f64], &[f64])]) -> (Axes, f64) {
    let (f0, f1) = view.range();
    let mut max_abs = 0.0_f64;
    for &(grid, vals) in series {
        for (f, v) in grid.iter().zip(vals) {
            if *f >= f0 && *f <= f1 && v.is_finite() {
                max_abs = max_abs.max(v.abs());
            }
        }
    }
    let (half, step) = if max_abs <= 5.0 {
        (6.0, 2.0)
    } else if max_abs <= 9.0 {
        (10.0, 5.0)
    } else if max_abs <= 14.0 {
        (15.0, 5.0)
    } else if max_abs <= 19.0 {
        (20.0, 5.0)
    } else {
        (30.0, 10.0)
    };
    (Axes { f0, f1, top: half, bottom: -half }, step)
}

pub(super) fn delta_summary_line(label: &str, grid: &[f64], delta: &[f64], f0: f64, f1: f64) -> String {
    let mut sq = 0.0;
    let mut n = 0usize;
    let mut max_pos = (0.0_f64, 0.0_f64);
    let mut max_neg = (0.0_f64, 0.0_f64);
    for (&f, &d) in grid.iter().zip(delta) {
        if f < f0 || f > f1 || !d.is_finite() {
            continue;
        }
        sq += d * d;
        n += 1;
        if d > max_pos.1 {
            max_pos = (f, d);
        }
        if d < max_neg.1 {
            max_neg = (f, d);
        }
    }
    if n == 0 {
        return String::new();
    }
    let rms = (sq / n as f64).sqrt();
    if rms < 0.35 && max_pos.1 < 0.8 && max_neg.1 > -0.8 {
        return format!("{label}: nearly identical (RMS {rms:.1} dB)");
    }
    let mut parts = vec![format!("RMS {rms:.1} dB")];
    if max_pos.1 >= 0.8 {
        parts.push(format!("+{:.1} dB @ {}", max_pos.1, format_freq(max_pos.0)));
    }
    if max_neg.1 <= -0.8 {
        parts.push(format!("{:.1} dB @ {}", max_neg.1, format_freq(max_neg.0)));
    }
    format!("{label}: {}", parts.join(" · "))
}

/// Frequency response delta plot (`selected − compare`) per matching channel, centered at 0 dB.
pub fn build_response_delta(
    selected: &MeasurementReport,
    selected_name: &str,
    compare: &MeasurementReport,
    compare_name: &str,
    view: View,
    channel_filter: Option<usize>,
) -> (PlotData, Vec<String>) {
    let (f0, f1) = view.range();
    let keep = |ch: usize| channel_filter.is_none_or(|f| f == ch);
    let mut pairs: Vec<(usize, String, String, Vec<f64>)> = Vec::new();
    for s in selected.speakers.iter().filter(|s| keep(s.channel)) {
        if let Some(c) = compare.speakers.iter().find(|c| c.channel == s.channel) {
            let cmp_vals = interp_on_grid(&compare.grid, &c.curve_db, &selected.grid);
            let delta: Vec<f64> = s.curve_db.iter().zip(&cmp_vals).map(|(a, b)| a - b).collect();
            pairs.push((s.channel, crate::view::short_label(s), s.label.clone(), delta));
        }
    }
    let refs: Vec<(&[f64], &[f64])> =
        pairs.iter().map(|(_, _, _, d)| (selected.grid.as_slice(), d.as_slice())).collect();
    let (axes, step) = delta_axes(view, &refs);
    let mut curves = Vec::new();
    let mut leg = Vec::new();

    // Subtle ±1.5 dB reference band and 0 dB centerline.
    let y_hi = axes.y(1.5);
    let y_lo = axes.y(-1.5);
    curves.push(Curve {
        commands: format!("M 0 {y_hi:.1} L 1000 {y_hi:.1} L 1000 {y_lo:.1} L 0 {y_lo:.1} Z").into(),
        color: Color::from_argb_u8(0, 0, 0, 0),
        width: 0.0,
        faded: false,
        fill: DELTA_QUIET_BAND,
    });
    let y0 = axes.y(0.0);
    curves.push(line(format!("M 0 {y0:.1} L 1000 {y0:.1}"), DELTA_ZERO_LINE, 1.4, false));

    let single = pairs.len() == 1;
    let mut summaries = Vec::new();
    for (ch, short, full, delta) in &pairs {
        if single {
            let (pos, neg) = axes.zero_fills(&selected.grid, delta);
            if !pos.is_empty() {
                curves.push(Curve {
                    commands: pos.into(),
                    color: Color::from_argb_u8(0, 0, 0, 0),
                    width: 0.0,
                    faded: false,
                    fill: DELTA_POS_FILL,
                });
            }
            if !neg.is_empty() {
                curves.push(Curve {
                    commands: neg.into(),
                    color: Color::from_argb_u8(0, 0, 0, 0),
                    width: 0.0,
                    faded: false,
                    fill: DELTA_NEG_FILL,
                });
            }
            leg.push(legend_tip(
                format!("+ {selected_name} louder"),
                format!("Above 0 dB: {selected_name} has more output than {compare_name}"),
                DELTA_POS_FILL.with_alpha(0.75),
                1,
            ));
            leg.push(legend_tip(
                format!("− {selected_name} quieter"),
                format!("Below 0 dB: {selected_name} has less output than {compare_name}"),
                DELTA_NEG_FILL.with_alpha(0.75),
                1,
            ));
        }
        curves.push(line(axes.path(&selected.grid, delta), channel_color(*ch), 2.1, false));
        leg.push(legend_tip(
            format!("Δ {short}"),
            format!("{full}: {selected_name} minus {compare_name} (dB)"),
            channel_color(*ch),
            0,
        ));
        let s = delta_summary_line(short, &selected.grid, delta, f0, f1);
        if !s.is_empty() {
            summaries.push(s);
        }
    }
    if pairs.is_empty() {
        summaries.push("No shared speaker channels between these two positions.".to_string());
    }

    let mut data = axes.data(view, step, "Δ dB", |v| if v.abs() < 1e-6 { "0".to_string() } else { format!("{v:+.0}") });
    data.curves = curves;
    data.legend = leg;
    (data, summaries)
}

/// Summed bass delta plot (`selected − compare`), centered at 0 dB with shaded +/- fills.
pub fn build_system_delta(
    selected: &SystemView,
    selected_name: &str,
    compare: &SystemView,
    compare_name: &str,
) -> (PlotData, Vec<String>) {
    let view = View::Bass;
    let (f0, f1) = view.range();
    let cmp_vals = interp_on_grid(&compare.grid, &compare.curve_db, &selected.grid);
    let delta: Vec<f64> = selected.curve_db.iter().zip(&cmp_vals).map(|(a, b)| a - b).collect();
    let (axes, step) = delta_axes(view, &[(&selected.grid, &delta)]);

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    let y_hi = axes.y(1.5);
    let y_lo = axes.y(-1.5);
    curves.push(Curve {
        commands: format!("M 0 {y_hi:.1} L 1000 {y_hi:.1} L 1000 {y_lo:.1} L 0 {y_lo:.1} Z").into(),
        color: Color::from_argb_u8(0, 0, 0, 0),
        width: 0.0,
        faded: false,
        fill: DELTA_QUIET_BAND,
    });
    let y0 = axes.y(0.0);
    curves.push(line(format!("M 0 {y0:.1} L 1000 {y0:.1}"), DELTA_ZERO_LINE, 1.4, false));

    let (pos, neg) = axes.zero_fills(&selected.grid, &delta);
    if !pos.is_empty() {
        curves.push(Curve {
            commands: pos.into(),
            color: Color::from_argb_u8(0, 0, 0, 0),
            width: 0.0,
            faded: false,
            fill: DELTA_POS_FILL,
        });
    }
    if !neg.is_empty() {
        curves.push(Curve {
            commands: neg.into(),
            color: Color::from_argb_u8(0, 0, 0, 0),
            width: 0.0,
            faded: false,
            fill: DELTA_NEG_FILL,
        });
    }
    curves.push(line(axes.path(&selected.grid, &delta), SYSTEM_COLOR, 2.4, false));
    // Mark the bass score band along the top edge.
    let (a, b) = (axes.x(selected.band.0.max(f0)), axes.x(selected.band.1.min(f1)));
    curves.push(Curve {
        commands: format!("M {a:.1} 0 L {b:.1} 0 L {b:.1} 12 L {a:.1} 12 Z").into(),
        color: Color::from_argb_u8(0, 0, 0, 0),
        width: 0.0,
        faded: false,
        fill: SYSTEM_COLOR.with_alpha(0.35),
    });

    leg.push(legend_tip(
        format!("+ {selected_name} louder"),
        format!("Above 0 dB: {selected_name} has more bass energy than {compare_name}"),
        DELTA_POS_FILL.with_alpha(0.75),
        1,
    ));
    leg.push(legend_tip(
        format!("− {selected_name} quieter"),
        format!("Below 0 dB: {selected_name} has less bass energy than {compare_name}"),
        DELTA_NEG_FILL.with_alpha(0.75),
        1,
    ));
    leg.push(legend_tip(
        "Δ System",
        format!("{selected_name} minus {compare_name} (summed bass, dB)"),
        SYSTEM_COLOR,
        0,
    ));

    let mut summaries = Vec::new();
    let line_txt = delta_summary_line("Bass sum", &selected.grid, &delta, f0, f1);
    if !line_txt.is_empty() {
        summaries.push(format!(
            "{line_txt} · smoothness ±{:.1} dB vs ±{:.1} dB",
            selected.roughness_db, compare.roughness_db
        ));
    }

    let mut data = axes.data(view, step, "Δ dB", |v| if v.abs() < 1e-6 { "0".to_string() } else { format!("{v:+.0}") });
    data.curves = curves;
    data.legend = leg;
    (data, summaries)
}
