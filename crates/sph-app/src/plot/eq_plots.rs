//! Plots for the Equalisation (EQ) workspace:
//! 1. Primary Before vs. After Response + Target Corridor + Filter Transfer + Schroeder f_S
//! 2. Fazenda (2015) Modal Decay (`T20` ms vs. frequency-dependent perceptual audibility curve)
//! 3. Group Delay (Before vs. After Total & Excess Group Delay + Blauert & Laws guide)
//! 4. Multi-Seat Spread (After EQ per-seat curves overlaid on Before seat-spread envelope)

use super::{
    channel_color, data_line, data_line_with_delta, fill_band, legend_tip, line, Axes, PlotData, View, CROSSOVER_COLOR,
    ROLE_PRIMARY, ROLE_REFERENCE, ROLE_SECONDARY, SPREAD_BAND, TARGET_BAND, TARGET_LINE,
};
use crate::{Curve, LegendItem};
use slint::Color;
use sph_core::eq::EqResult;
use sph_core::groupdelay::audibility_threshold_ms;
use sph_core::score::fazenda_threshold_t20_ms;
use std::fmt::Write;

const TICKS_250: &[(f64, &str)] = &[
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

const TICKS_300: &[(f64, &str)] = &[
    (20.0, "20"),
    (30.0, "30"),
    (40.0, "40"),
    (50.0, "50"),
    (63.0, "63"),
    (80.0, "80"),
    (100.0, "100"),
    (125.0, "125"),
    (160.0, "160"),
    (200.0, "200"),
    (250.0, "250"),
    (300.0, "300"),
];

const TICKS_1K: &[(f64, &str)] = &[
    (20.0, "20"),
    (30.0, "30"),
    (50.0, "50"),
    (80.0, "80"),
    (100.0, "100"),
    (150.0, "150"),
    (200.0, "200"),
    (300.0, "300"),
    (500.0, "500"),
    (1000.0, "1k"),
];

#[derive(Clone, Copy, Debug)]
pub struct EqMainPlotOpts {
    pub f_max_hz: f64,
    pub show_before: bool,
    pub show_target: bool,
    pub show_filter_curve: bool,
    pub bypass: bool,
    pub dark: bool,
}

/// Primary Before/After Equalisation response plot with interactive cursor snap.
pub fn build_eq_main_plot(res: &EqResult, opts: EqMainPlotOpts) -> PlotData {
    let f0 = 20.0;
    let f1 = opts.f_max_hz.clamp(250.0, 20_000.0);
    let ticks = if f1 <= 260.0 {
        TICKS_250
    } else if f1 <= 600.0 {
        View::Bass.ticks()
    } else {
        View::Full.ticks()
    };

    let mut max_v = f64::NEG_INFINITY;
    for (&f, (&b, &a)) in res.grid_hz.iter().zip(res.before_system_db.iter().zip(&res.after_system_db)) {
        if f >= f0 && f <= f1 {
            if b.is_finite() {
                max_v = max_v.max(b);
            }
            if a.is_finite() {
                max_v = max_v.max(a);
            }
        }
    }
    if !max_v.is_finite() {
        max_v = 10.0;
    }
    let top = ((max_v + 5.0) / 5.0).ceil() * 5.0;
    let axes = Axes { f0, f1, top, bottom: top - 40.0 };

    let mut curves: Vec<Curve> = Vec::new();
    let mut leg: Vec<LegendItem> = Vec::new();

    // Target tolerance corridor & line
    if opts.show_target {
        curves.push(fill_band(axes.band(&res.grid_hz, &res.target_lo_db, &res.target_hi_db), TARGET_BAND));
        let targ_s = axes.sample(&res.grid_hz, &res.target_aligned_db);
        curves.push(data_line(
            axes.dashed_path(&res.grid_hz, &res.target_aligned_db, 10.0, 7.0),
            TARGET_LINE,
            1.4,
            false,
            "Target",
            ROLE_REFERENCE,
            targ_s,
        ));
        leg.push(legend_tip(
            "Target",
            "Preferred in-room Harman/custom target curve and tolerance corridor",
            TARGET_LINE,
            2,
        ));
    }

    // Schroeder frequency vertical marker
    let fs_hz = res.metrics.schroeder_hz;
    if fs_hz >= f0 && fs_hz <= f1 {
        let x = axes.x(fs_hz);
        let mut cmd = String::new();
        let mut y = 18.0_f64;
        while y < 1000.0 {
            let y2 = (y + 18.0).min(1000.0);
            let _ = write!(cmd, "M {x:.1} {y:.1} L {x:.1} {y2:.1} ");
            y += 34.0;
        }
        curves.push(line(cmd, CROSSOVER_COLOR, 1.4, false));
        leg.push(legend_tip(
            format!("Bass focus {fs_hz:.0} Hz"),
            format!(
                "Room Schroeder transition frequency ({fs_hz:.0} Hz): below f_S room modes dominate; above f_S direct sound dominates (Toole 2006)"
            ),
            CROSSOVER_COLOR,
            2,
        ));
    }

    // Optional net EQ correction transfer curve (anchored around the plot mid-line: target_aligned + transfer)
    if opts.show_filter_curve && !opts.bypass {
        let eq_col =
            if opts.dark { Color::from_argb_u8(210, 192, 132, 252) } else { Color::from_argb_u8(215, 124, 58, 237) };
        let mid_ref = top - 20.0;
        let shifted: Vec<f64> = res.filter_transfer_db.iter().map(|&d| mid_ref + d).collect();
        let samp = axes.sample(&res.grid_hz, &shifted);
        let delta_s = axes.sample(&res.grid_hz, &res.filter_transfer_db);
        curves.push(data_line_with_delta(
            axes.path(&res.grid_hz, &shifted),
            eq_col,
            1.5,
            false,
            "EQ Δ (re 0)",
            ROLE_SECONDARY,
            samp,
            delta_s,
            "",
        ));
        leg.push(legend_tip(
            "EQ curve",
            "Net EQ filter transfer function (centered at plot midpoint; hover shows exact Δ dB)",
            eq_col,
            0,
        ));
    }

    // Before curve
    let before_col =
        if opts.dark { Color::from_argb_u8(190, 156, 163, 175) } else { Color::from_argb_u8(205, 100, 116, 139) };
    let before_s = axes.sample(&res.grid_hz, &res.before_system_db);
    if opts.show_before || opts.bypass {
        let width = if opts.bypass { 2.6 } else { 1.7 };
        let path = if opts.bypass {
            axes.path(&res.grid_hz, &res.before_system_db)
        } else {
            axes.dashed_path(&res.grid_hz, &res.before_system_db, 12.0, 7.0)
        };
        curves.push(data_line(path, before_col, width, !opts.bypass, "Before EQ", ROLE_REFERENCE, before_s.clone()));
        leg.push(legend_tip(
            "Before EQ",
            "Uncorrected coherent room response across the listening area",
            before_col,
            if opts.bypass { 0 } else { 2 },
        ));
    }

    // After EQ curve (primary)
    if !opts.bypass {
        let after_col = if opts.dark { Color::from_rgb_u8(74, 222, 128) } else { Color::from_rgb_u8(22, 163, 74) };
        let after_s = axes.sample(&res.grid_hz, &res.after_system_db);
        let delta_s: Vec<f32> = after_s
            .iter()
            .zip(&before_s)
            .map(|(&a, &b)| if a > -9000.0 && b > -9000.0 { a - b } else { -10_000.0 })
            .collect();
        curves.push(data_line_with_delta(
            axes.path(&res.grid_hz, &res.after_system_db),
            after_col,
            2.7,
            false,
            "After EQ",
            ROLE_PRIMARY,
            after_s,
            delta_s,
            "Before",
        ));
        leg.push(legend_tip(
            "After EQ",
            "Predicted room response after applying active filters / MIMO FIR",
            after_col,
            0,
        ));
    }

    let mut data = axes.data_with_ticks(ticks, 5.0, "dB", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}

/// Modal Decay (`T20` ms) plot vs. Fazenda et al. (2015, JASA) frequency-dependent audibility curve.
pub fn build_eq_decay_plot(res: &EqResult, bypass: bool, dark: bool) -> PlotData {
    let f0 = 20.0;
    let f1 = 300.0;
    let freqs: Vec<f64> = res.before_decay.iter().map(|r| r.freq_hz).collect();
    let before_ms: Vec<f64> =
        res.before_decay.iter().map(|r| if r.decay_ms > 0.5 { r.decay_ms } else { f64::NAN }).collect();
    let after_ms: Vec<f64> =
        res.after_decay.iter().map(|r| if r.decay_ms > 0.5 { r.decay_ms } else { f64::NAN }).collect();
    let fazenda_ms: Vec<f64> = freqs.iter().map(|&f| fazenda_threshold_t20_ms(f)).collect();

    let peak_ms = before_ms
        .iter()
        .chain(&after_ms)
        .chain(&fazenda_ms)
        .copied()
        .filter(|v| v.is_finite())
        .fold(200.0_f64, f64::max)
        .clamp(200.0, 450.0);
    let top = (peak_ms / 50.0).ceil() * 50.0;
    let axes = Axes { f0, f1, top, bottom: 0.0 };

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    // Fazenda 2015 audibility threshold curve + safe shaded zone below it
    let faz_col = if dark { Color::from_rgb_u8(251, 191, 36) } else { Color::from_rgb_u8(217, 119, 6) };
    let zeros = vec![0.0; freqs.len()];
    curves.push(fill_band(
        axes.band(&freqs, &zeros, &fazenda_ms),
        Color::from_argb_u8(if dark { 52 } else { 36 }, 74, 222, 128),
    ));
    let faz_s = axes.sample(&freqs, &fazenda_ms);
    curves.push(data_line(
        axes.dashed_path(&freqs, &fazenda_ms, 10.0, 6.0),
        faz_col,
        1.8,
        false,
        "Fazenda thresh",
        ROLE_REFERENCE,
        faz_s,
    ));
    leg.push(legend_tip(
        "Audible limit",
        "Perceptual modal-decay threshold T20 (Fazenda, Stephenson & Goldberg, JASA 2015). Curves inside the green zone are below musical audibility.",
        faz_col,
        2,
    ));

    let bef_col = if dark { Color::from_rgb_u8(251, 113, 133) } else { Color::from_rgb_u8(220, 38, 38) };
    let bef_s = axes.sample(&freqs, &before_ms);
    leg.push(legend_tip(
        "Before T20",
        "Uncorrected 20 dB modal ringing decay time (ms)",
        bef_col,
        if bypass { 0 } else { 2 },
    ));

    // Draw solid After T20 first so dashed coral Before T20 stays visible where curves overlap (>75 Hz).
    if !bypass && !after_ms.is_empty() {
        let aft_col = if dark { Color::from_rgb_u8(74, 222, 128) } else { Color::from_rgb_u8(22, 163, 74) };
        let aft_s = axes.sample(&freqs, &after_ms);
        let delta_s: Vec<f32> = aft_s
            .iter()
            .zip(&bef_s)
            .map(|(&a, &b)| if a > -9000.0 && b > -9000.0 { a - b } else { -10_000.0 })
            .collect();
        curves.push(data_line_with_delta(
            axes.path(&freqs, &after_ms),
            aft_col,
            2.5,
            false,
            "After T20",
            ROLE_PRIMARY,
            aft_s,
            delta_s,
            "Before",
        ));
        leg.push(legend_tip("After T20", "Post-EQ / MIMO ART modal ringing decay time (ms)", aft_col, 0));
    }

    curves.push(data_line(
        if bypass { axes.path(&freqs, &before_ms) } else { axes.dashed_path(&freqs, &before_ms, 8.0, 5.0) },
        bef_col,
        if bypass { 2.4 } else { 1.9 },
        false,
        "Before T20",
        ROLE_SECONDARY,
        bef_s,
    ));

    let mut data = axes.data_with_ticks(TICKS_300, 50.0, "ms", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}

/// Group Delay (Before vs After Total & Excess Group Delay + Blauert & Laws guide).
pub fn build_eq_gd_plot(res: &EqResult, bypass: bool, dark: bool) -> PlotData {
    let f0 = 20.0;
    let f1 = 1000.0;
    let g = &res.gd_grid_hz;
    let axes = Axes { f0, f1, top: 60.0, bottom: -20.0 };

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    // Blauert & Laws audibility guide
    let thresh: Vec<f64> = g.iter().map(|&f| audibility_threshold_ms(f).min(60.0)).collect();
    let guide_col = Color::from_argb_u8(165, 245, 158, 11);
    curves.push(data_line(
        axes.dashed_path(g, &thresh, 8.0, 6.0),
        guide_col,
        1.3,
        false,
        "Audibility guide",
        ROLE_REFERENCE,
        axes.sample(g, &thresh),
    ));
    leg.push(legend_tip(
        "Audibility",
        "Approximate group-delay audibility threshold (Blauert & Laws 1978)",
        guide_col,
        2,
    ));

    let bef_col = if dark { Color::from_argb_u8(180, 166, 166, 166) } else { Color::from_argb_u8(190, 100, 116, 139) };
    curves.push(data_line(
        axes.dashed_path(g, &res.before_gd.total_ms, 10.0, 6.0),
        bef_col,
        1.6,
        true,
        "Before GD",
        ROLE_SECONDARY,
        axes.sample(g, &res.before_gd.total_ms),
    ));
    leg.push(legend_tip("Before GD", "Uncorrected total group delay (ms)", bef_col, 2));

    if !bypass {
        let tot_col = if dark { Color::from_rgb_u8(96, 165, 250) } else { Color::from_rgb_u8(37, 99, 235) };
        let ex_col = if dark { Color::from_rgb_u8(192, 132, 252) } else { Color::from_rgb_u8(124, 58, 237) };
        curves.push(data_line(
            axes.path(g, &res.after_gd.total_ms),
            tot_col,
            2.3,
            false,
            "After Total GD",
            ROLE_PRIMARY,
            axes.sample(g, &res.after_gd.total_ms),
        ));
        curves.push(data_line(
            axes.path(g, &res.after_gd.excess_ms),
            ex_col,
            1.7,
            false,
            "After Excess GD",
            ROLE_SECONDARY,
            axes.sample(g, &res.after_gd.excess_ms),
        ));
        leg.push(legend_tip("After Total", "Post-EQ total group delay (ms)", tot_col, 0));
        leg.push(legend_tip("After Excess", "Post-EQ excess group delay (non-minimum-phase portion)", ex_col, 0));
    }

    let mut data = axes.data_with_ticks(TICKS_1K, 10.0, "ms", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}

/// Multi-Seat Spread plot showing individual seat responses After EQ vs. Before spread band.
pub fn build_eq_seats_plot(res: &EqResult, seat_labels: &[String], bypass: bool, _dark: bool) -> PlotData {
    let f0 = 20.0;
    let f1 = 250.0;
    let g = &res.grid_hz;
    let active_seats = if bypass { &res.before_seats_db } else { &res.after_seats_db };

    let mut max_v = f64::NEG_INFINITY;
    for seat in active_seats.iter().chain(&res.before_seats_db) {
        for (&f, &v) in g.iter().zip(seat) {
            if f >= f0 && f <= f1 && v.is_finite() {
                max_v = max_v.max(v);
            }
        }
    }
    if !max_v.is_finite() {
        max_v = 10.0;
    }
    let top = ((max_v + 4.0) / 5.0).ceil() * 5.0;
    let axes = Axes { f0, f1, top, bottom: top - 35.0 };

    let mut curves = Vec::new();
    let mut leg = Vec::new();

    // Shade the uncorrected Before seat-to-seat envelope so shrinkage is obvious!
    if res.before_seats_db.len() >= 2 && !bypass {
        let n = res.before_seats_db.iter().fold(g.len(), |acc, s| acc.min(s.len()));
        let mut lo = Vec::with_capacity(n);
        let mut hi = Vec::with_capacity(n);
        for i in 0..n {
            let (mut l, mut h) = (f64::INFINITY, f64::NEG_INFINITY);
            for s in &res.before_seats_db {
                let v = s[i];
                if v.is_finite() {
                    l = l.min(v);
                    h = h.max(v);
                }
            }
            lo.push(l);
            hi.push(h);
        }
        curves.push(fill_band(axes.band(&g[..n], &lo, &hi), SPREAD_BAND));
        leg.push(legend_tip("Before spread", "Min–max spread across all seats before EQ/MSO/ART", SPREAD_BAND, 1));
    }

    for (si, seat) in active_seats.iter().enumerate() {
        let col = channel_color(si);
        let lbl = seat_labels.get(si).cloned().unwrap_or_else(|| format!("Seat {}", si + 1));
        let role = if si == 0 { ROLE_PRIMARY } else { ROLE_SECONDARY };
        curves.push(data_line(
            axes.path(g, seat),
            col,
            if si == 0 { 2.3 } else { 1.7 },
            false,
            lbl.clone(),
            role,
            axes.sample(g, seat),
        ));
        leg.push(legend_tip(lbl, "Individual seat response across the listening area", col, 0));
    }

    let mut data = axes.data_with_ticks(TICKS_250, 5.0, "dB", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::eq::{input_from_planner_layout, optimize_eq, EqConfig, EqInput, EqMode};
    use sph_core::planner::{Layout, LayoutPreset};
    use sph_core::room::RoomDims;

    #[test]
    fn eq_plots_handle_active_bypass_and_empty_results() {
        let mut layout = Layout::preset(RoomDims::new(4.2, 5.4, 2.5), LayoutPreset::StereoSub);
        layout.area = 1;
        let input = input_from_planner_layout(&layout, 48_000.0).expect("planner input");
        let res = optimize_eq(&input, &EqConfig { mode: EqMode::AutoPeq, ..EqConfig::default() });

        let opts_active = EqMainPlotOpts {
            f_max_hz: 250.0,
            show_before: true,
            show_target: true,
            show_filter_curve: true,
            bypass: false,
            dark: true,
        };
        let p_active = build_eq_main_plot(&res, opts_active);
        assert!(p_active.curves.len() >= 4);

        let p_bypass = build_eq_main_plot(&res, EqMainPlotOpts { bypass: true, dark: false, ..opts_active });
        assert!(p_bypass.curves.len() < p_active.curves.len(), "bypass hides After EQ & EQ transfer curves");

        let p_decay = build_eq_decay_plot(&res, false, true);
        assert!(p_decay.curves.len() >= 4);

        let p_gd = build_eq_gd_plot(&res, false, true);
        assert!(p_gd.curves.len() >= 4);

        let p_seats = build_eq_seats_plot(&res, &input.seat_labels, false, true);
        assert!(p_seats.curves.len() >= 4, "3 seats + before spread band");

        // Empty input must not panic in any plot builder.
        let empty = EqInput {
            fs: 48_000.0,
            source_name: "Empty".into(),
            is_measured: false,
            room_schroeder_hz: None,
            crossover_hz: None,
            seat_labels: vec![],
            seat_weights: vec![],
            calibration: None,
            channels: vec![],
        };
        let empty_res = optimize_eq(&empty, &EqConfig::default());
        let _ = build_eq_main_plot(&empty_res, opts_active);
        let _ = build_eq_decay_plot(&empty_res, false, false);
        let _ = build_eq_gd_plot(&empty_res, false, false);
        let _ = build_eq_seats_plot(&empty_res, &[], false, false);
    }
}
