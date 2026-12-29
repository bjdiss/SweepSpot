//! Bass Graphs lower plots: leave-one-out component impact, coherent interference, and relative phase.

use super::bass_overlay::{bass_ticks_for, opts_is_focused, push_crossover_marker};
use super::{
    channel_color, data_line, fill_band, legend_tip, line, Axes, PlotData, DELTA_QUIET_BAND, DELTA_ZERO_LINE,
    ROLE_PRIMARY, ROLE_SECONDARY, SYSTEM_COLOR,
};
use slint::Color;
use sph_core::bass_breakdown::{BassBreakdown, ImpactVerdict};

const IMPACT_POS_FILL: Color = Color::from_argb_u8(62, 16, 185, 129);
const IMPACT_NEG_FILL: Color = Color::from_argb_u8(68, 239, 68, 68);
const PHASE_GOOD_BAND: Color = Color::from_argb_u8(26, 16, 185, 129);
const PHASE_CANCEL_BAND: Color = Color::from_argb_u8(34, 239, 68, 68);

/// Which mode the lower Δ dB impact/interference plot displays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImpactPlotMode {
    /// Leave-one-out component impact (`Final sum − Without X`), either for the focused component
    /// (with green/red fills) or all enabled components overlaid.
    ComponentImpact,
    /// System-wide coherent interference (`Coherent sum − Power sum`), shaded green where speakers
    /// add in phase and red where they cancel.
    Interference,
}

impl ImpactPlotMode {
    pub fn from_index(i: i32) -> Self {
        if i == 1 {
            ImpactPlotMode::Interference
        } else {
            ImpactPlotMode::ComponentImpact
        }
    }
}

fn impact_y_bounds(max_abs: f64) -> (f64, f64) {
    if max_abs <= 6.0 {
        (8.0, 2.0)
    } else if max_abs <= 11.0 {
        (12.0, 3.0)
    } else if max_abs <= 16.0 {
        (18.0, 6.0)
    } else if max_abs <= 22.0 {
        (24.0, 6.0)
    } else if max_abs <= 32.0 {
        (36.0, 12.0)
    } else if max_abs <= 46.0 {
        (48.0, 12.0)
    } else if max_abs <= 58.0 {
        (60.0, 15.0)
    } else {
        (72.0, 18.0)
    }
}

fn impact_scale(
    bd: &BassBreakdown,
    mode: ImpactPlotMode,
    focused_comp: Option<&sph_core::bass_breakdown::BassComponent>,
    f0: f64,
    f1: f64,
) -> (f64, f64, bool) {
    let mut raw_max_abs = 4.0_f64;
    let mut scan_abs = |vals: &[f64]| {
        for (&f, &v) in bd.grid.iter().zip(vals) {
            if f >= f0 && f <= f1 && v.is_finite() {
                raw_max_abs = raw_max_abs.max(v.abs().min(68.0));
            }
        }
    };
    match mode {
        ImpactPlotMode::Interference => scan_abs(&bd.interference_db),
        ImpactPlotMode::ComponentImpact => {
            if let Some(c) = focused_comp {
                scan_abs(&c.impact_db);
            } else {
                for c in bd.components.iter().filter(|c| c.enabled) {
                    scan_abs(&c.impact_db);
                }
            }
        }
    }
    let (half, step) = if mode == ImpactPlotMode::ComponentImpact {
        impact_y_bounds(raw_max_abs.min(22.0))
    } else {
        impact_y_bounds(raw_max_abs)
    };
    let clipped = mode == ImpactPlotMode::ComponentImpact && raw_max_abs > half;
    (half, step, clipped)
}

fn push_interference_curves(
    bd: &BassBreakdown,
    axes: &Axes,
    curves: &mut Vec<crate::Curve>,
    leg: &mut Vec<crate::LegendItem>,
) -> String {
    if bd.active_count < 2 {
        return "Enable at least two components to measure coherent phase interference.".to_string();
    }
    let (pos, neg) = axes.zero_fills(&bd.grid, &bd.interference_db);
    if !pos.is_empty() {
        curves.push(fill_band(pos, IMPACT_POS_FILL));
    }
    if !neg.is_empty() {
        curves.push(fill_band(neg, IMPACT_NEG_FILL));
    }
    curves.push(data_line(
        axes.path(&bd.grid, &bd.interference_db),
        SYSTEM_COLOR,
        2.3,
        false,
        "Coherent − Power",
        ROLE_PRIMARY,
        axes.sample(&bd.grid, &bd.interference_db),
    ));
    leg.push(legend_tip(
        "+ in-phase boost",
        "Above 0 dB: speakers sum constructively above their power sum",
        IMPACT_POS_FILL.with_alpha(0.8),
        1,
    ));
    leg.push(legend_tip(
        "− cancellation",
        "Below 0 dB: speakers fight out of phase and cancel output",
        IMPACT_NEG_FILL.with_alpha(0.8),
        1,
    ));
    leg.push(legend_tip(
        "Coherent − Power",
        "Actual coherent sum minus incoherent power sum (dB)",
        SYSTEM_COLOR,
        0,
    ));
    match bd.worst_cancellation {
        Some((f, d)) => format!(
            "Phase interference (Coherent − Power): mean {:+.1} dB · worst cancellation {:.1} dB @ {:.0} Hz",
            bd.mean_interference_db, d, f
        ),
        None => format!(
            "Phase interference (Coherent − Power): mean {:+.1} dB · no significant cancellations in band",
            bd.mean_interference_db
        ),
    }
}

/// 0 dB-centered impact or interference plot for the Bass Graphs tab, plus a concise summary caption.
pub fn build_bass_impact(
    bd: &BassBreakdown,
    mode: ImpactPlotMode,
    focused: Option<usize>,
    f_max_hz: f64,
) -> (PlotData, String) {
    let f0 = 20.0;
    let f1 = f_max_hz.max(200.0);
    let ticks = bass_ticks_for(f1);

    let focused_comp = focused.and_then(|i| bd.components.get(i));
    let (half, step, clipped) = impact_scale(bd, mode, focused_comp, f0, f1);
    let axes = Axes { f0, f1, top: half, bottom: -half };

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    // Evaluation band strip at top (neutral slate matching Overlay), subtle ±1.5 dB band, 0 dB line, crossover marker.
    let (ba, bb) = (axes.x(bd.band.0.max(f0)), axes.x(bd.band.1.min(f1)));
    let band_col = Color::from_argb_u8(70, 148, 163, 184);
    curves.push(fill_band(format!("M {ba:.1} 0 L {bb:.1} 0 L {bb:.1} 6 L {ba:.1} 6 Z"), band_col));
    let y_hi = axes.y(1.5);
    let y_lo = axes.y(-1.5);
    curves
        .push(fill_band(format!("M 0 {y_hi:.1} L 1000 {y_hi:.1} L 1000 {y_lo:.1} L 0 {y_lo:.1} Z"), DELTA_QUIET_BAND));
    let y0 = axes.y(0.0);
    curves.push(line(format!("M 0 {y0:.1} L 1000 {y0:.1}"), DELTA_ZERO_LINE, 1.4, false));
    push_crossover_marker(&axes, &mut curves, &mut leg, bd.crossover_hz, false);

    let caption = match mode {
        ImpactPlotMode::Interference => push_interference_curves(bd, &axes, &mut curves, &mut leg),
        ImpactPlotMode::ComponentImpact => {
            if let Some(fi) = focused.filter(|&i| i < bd.components.len()) {
                let c = &bd.components[fi];
                let color = channel_color(fi);
                let has_data = c.impact_db.iter().any(|v| v.is_finite());
                if !has_data {
                    format!("{}: enable another component to compare its impact against the rest.", c.label)
                } else {
                    let (pos, neg) = axes.zero_fills(&bd.grid, &c.impact_db);
                    if !pos.is_empty() {
                        curves.push(fill_band(pos, IMPACT_POS_FILL));
                    }
                    if !neg.is_empty() {
                        curves.push(fill_band(neg, IMPACT_NEG_FILL));
                    }
                    let path = if c.enabled {
                        axes.path(&bd.grid, &c.impact_db)
                    } else {
                        axes.dashed_path(&bd.grid, &c.impact_db, 10.0, 7.0)
                    };
                    curves.push(data_line(
                        path,
                        color,
                        2.3,
                        false,
                        format!("Δ {}", c.short_label),
                        ROLE_PRIMARY,
                        axes.sample(&bd.grid, &c.impact_db),
                    ));
                    leg.push(legend_tip(
                        format!("+ {} adds output", c.short_label),
                        format!("Above 0 dB: {} boosts the summed bass here", c.label),
                        IMPACT_POS_FILL.with_alpha(0.8),
                        1,
                    ));
                    leg.push(legend_tip(
                        format!("− {} cancels output", c.short_label),
                        format!("Below 0 dB: {} cancels the other speakers here", c.label),
                        IMPACT_NEG_FILL.with_alpha(0.8),
                        1,
                    ));
                    leg.push(legend_tip(
                        format!("Δ {}", c.short_label),
                        format!(
                            "{}: {}",
                            c.label,
                            if c.enabled {
                                "Final sum minus sum without this component (dB)"
                            } else {
                                "Preview: sum with this component minus current sum (dB)"
                            }
                        ),
                        color,
                        if c.enabled { 0 } else { 2 },
                    ));
                    let prefix = if c.enabled {
                        format!("Impact of {} (with vs without)", c.label)
                    } else {
                        format!("Preview if {} were enabled", c.label)
                    };
                    let mut parts = Vec::new();
                    if let Some(rd) = c.roughness_delta_db {
                        if rd <= -0.15 {
                            parts.push(format!("smooths bass by {:.1} dB", -rd));
                        } else if rd >= 0.15 {
                            parts.push(format!("roughens bass by +{:.1} dB", rd));
                        } else {
                            parts.push("neutral smoothness".to_string());
                        }
                    }
                    if let Some((f, d)) = c.worst_cancel {
                        parts.push(format!("cancels {:.1} dB @ {:.0} Hz", d, f));
                    }
                    if let Some((f, d)) = c.best_boost {
                        parts.push(format!("boosts +{:.1} dB @ {:.0} Hz", d, f));
                    }
                    if clipped {
                        parts.push("±24 dB scale (Y − zooms out)".to_string());
                    }
                    if parts.is_empty() {
                        prefix
                    } else {
                        format!("{prefix}: {}", parts.join(" · "))
                    }
                }
            } else if bd.active_count < 2 {
                "Enable at least two components to see each speaker's leave-one-out impact.".to_string()
            } else {
                let mut hurting = Vec::new();
                for (k, c) in bd.components.iter().enumerate() {
                    if !c.enabled {
                        continue;
                    }
                    let color = channel_color(k);
                    curves.push(data_line(
                        axes.path(&bd.grid, &c.impact_db),
                        color,
                        2.0,
                        false,
                        format!("Δ {}", c.short_label),
                        ROLE_PRIMARY,
                        axes.sample(&bd.grid, &c.impact_db),
                    ));
                    leg.push(legend_tip(
                        format!("Δ {}", c.short_label),
                        format!("{} impact (Final sum minus sum without {})", c.label, c.label),
                        color,
                        0,
                    ));
                    if c.verdict == ImpactVerdict::Hurts {
                        hurting.push(c.short_label.clone());
                    }
                }
                if hurting.is_empty() {
                    if clipped {
                        "Speaker impact (±24 dB scale) · click a card to focus".to_string()
                    } else {
                        "Speaker impact (with vs without) · click a speaker card on the left to highlight (+/-) · Solo isolates it".to_string()
                    }
                } else if clipped {
                    format!(
                        "Speaker impact (±24 dB) · watch {} — click to isolate",
                        hurting.join(", ")
                    )
                } else {
                    format!(
                        "Speaker impact · watch {} — click to isolate",
                        hurting.join(", ")
                    )
                }
            }
        }
    };

    let mut data =
        axes.data_with_ticks(
            ticks,
            step,
            "Δ dB",
            |v| if v.abs() < 1e-6 { "0".to_string() } else { format!("{v:+.0}") },
        );
    data.curves = curves;
    data.legend = leg;
    (data, caption)
}

/// Relative phase plot (−180°..+180°) showing each component's phase against the rest of the
/// enabled system, with shaded reinforcement (−60°..+60°) and cancellation (|Δφ| > 120°) bands.
pub fn build_bass_phase(bd: &BassBreakdown, focused: Option<usize>, f_max_hz: f64) -> PlotData {
    let f0 = 20.0;
    let f1 = f_max_hz.max(200.0);
    let ticks = bass_ticks_for(f1);
    let axes = Axes { f0, f1, top: 180.0, bottom: -180.0 };

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    // Shaded cancellation danger zones (+120..+180 and -180..-120) and in-phase zone (-60..+60).
    let band_rect = |hi: f64, lo: f64, fill: Color| {
        fill_band(
            format!("M 0 {:.1} L 1000 {:.1} L 1000 {:.1} L 0 {:.1} Z", axes.y(hi), axes.y(hi), axes.y(lo), axes.y(lo)),
            fill,
        )
    };
    curves.push(band_rect(180.0, 120.0, PHASE_CANCEL_BAND));
    curves.push(band_rect(-120.0, -180.0, PHASE_CANCEL_BAND));
    curves.push(band_rect(60.0, -60.0, PHASE_GOOD_BAND));

    let y0 = axes.y(0.0);
    curves.push(line(format!("M 0 {y0:.1} L 1000 {y0:.1}"), DELTA_ZERO_LINE, 1.3, false));
    push_crossover_marker(&axes, &mut curves, &mut leg, bd.crossover_hz, false);

    leg.push(legend_tip(
        "In phase (±60°)",
        "Within ±60°: components reinforce constructively",
        PHASE_GOOD_BAND.with_alpha(0.75),
        1,
    ));
    leg.push(legend_tip(
        "Cancel zone (>120°)",
        "Beyond ±120°: components fight and cancel output",
        PHASE_CANCEL_BAND.with_alpha(0.75),
        1,
    ));

    for (k, c) in bd.components.iter().enumerate() {
        let is_focused = opts_is_focused(focused, k);
        if !c.enabled && !is_focused {
            continue;
        }
        let path = axes.phase_path(&bd.grid, &c.phase_vs_rest_deg);
        if path.is_empty() {
            continue;
        }
        let color = channel_color(k);
        let (width, faded, role) = match focused {
            Some(fi) if fi == k => (2.4, false, ROLE_PRIMARY),
            Some(_) => (1.2, true, ROLE_SECONDARY),
            None => (1.9, false, ROLE_PRIMARY),
        };
        curves.push(data_line(
            path,
            color,
            width,
            faded,
            format!("φ {}", c.short_label),
            role,
            axes.sample_phase(&bd.grid, &c.phase_vs_rest_deg),
        ));
        if focused.is_none() || is_focused {
            leg.push(legend_tip(
                format!("φ {}", c.short_label),
                format!("Phase of {} relative to the sum of all other enabled speakers (at the main seat)", c.label),
                color,
                0,
            ));
        }
    }

    let mut data =
        axes.data_with_ticks(ticks, 60.0, "°", |v| if v.abs() < 1e-6 { "0°".to_string() } else { format!("{v:+.0}°") });
    data.curves = curves;
    data.legend = leg;
    data
}
