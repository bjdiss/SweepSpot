//! Frequency response, time–frequency spectrogram, and coherent bass system plots.

use super::{
    channel_color, data_line, data_line_with_delta, fill_band, legend_tip, line, nice_step, sample_delta, Axes,
    PlotData, TargetMode, View, CROSSOVER_COLOR, POWER_SUM_COLOR, ROLE_PRIMARY, ROLE_REFERENCE, ROLE_SECONDARY,
    SPREAD_BAND, SYSTEM_COLOR, TARGET_BAND, TARGET_LINE,
};
use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};
use sph_core::assess::SystemView;
use sph_core::groupdelay::TimeFrequencyMap;
use sph_core::insights::MeasurementReport;
use sph_core::preference::TargetCurve;
use std::fmt::Write;

/// Target level offset that best aligns the target with the main speakers of `report`.
pub fn target_offset(report: &MeasurementReport, target: &TargetCurve) -> f64 {
    let offs: Vec<f64> =
        report.speakers.iter().filter(|s| !s.is_sub).map(|s| target.alignment_db(&report.grid, &s.curve_db)).collect();
    if offs.is_empty() {
        0.0
    } else {
        offs.iter().sum::<f64>() / offs.len() as f64
    }
}

/// Frequency response of `report`, optionally with `compare` (another position) dashed behind
/// it, an optional `channel_filter` to focus on one channel, and the preferred target underneath.
pub fn build_response(
    report: &MeasurementReport,
    compare: Option<(&MeasurementReport, &str)>,
    view: View,
    target: Option<(TargetCurve, TargetMode)>,
    channel_filter: Option<usize>,
) -> PlotData {
    let (f0, f1) = view.range();
    let keep = |ch: usize| channel_filter.is_none_or(|f| f == ch);
    let mut max = f64::NEG_INFINITY;
    for s in report.speakers.iter().filter(|s| keep(s.channel)) {
        for (f, v) in report.grid.iter().zip(&s.curve_db) {
            if *f >= f0 && *f <= f1 && v.is_finite() {
                max = max.max(*v);
            }
        }
    }
    if let Some((cmp, _)) = compare {
        for s in cmp.speakers.iter().filter(|s| keep(s.channel)) {
            for (f, v) in cmp.grid.iter().zip(&s.curve_db) {
                if *f >= f0 && *f <= f1 && v.is_finite() {
                    max = max.max(*v);
                }
            }
        }
    }
    if !max.is_finite() {
        max = 0.0;
    }
    let (span, step) = match view {
        View::Full => (50.0, 10.0),
        View::Bass => (40.0, 5.0),
    };
    let top = ((max + 3.0) / step).ceil() * step;
    let axes = Axes { f0, f1, top, bottom: top - span };

    let mut curves = Vec::new();
    let mut leg = Vec::new();
    let mut target_samples: Option<Vec<f32>> = None;
    if let Some((t, mode)) = target.filter(|(_, m)| *m != TargetMode::Off) {
        let off = target_offset(report, &t);
        let grid = &report.grid;
        if mode == TargetMode::Range {
            let (lo, hi): (Vec<f64>, Vec<f64>) =
                grid.iter().map(|&f| t.range_at(f)).map(|(l, h)| (l + off, h + off)).unzip();
            curves.push(fill_band(axes.band(grid, &lo, &hi), TARGET_BAND));
            leg.push(legend_tip(
                "preferred range",
                "Preferred in-room tonal balance window around the Harman target curve",
                TARGET_BAND.with_alpha(0.5),
                1,
            ));
        }
        let tc: Vec<f64> = grid.iter().map(|&f| t.db_at(f) + off).collect();
        let ts = axes.sample(grid, &tc);
        curves.push(data_line(
            axes.path(grid, &tc),
            TARGET_LINE,
            if mode == TargetMode::Range { 1.2 } else { 2.5 },
            false,
            "Target (T)",
            ROLE_REFERENCE,
            ts.clone(),
        ));
        target_samples = Some(ts);
        leg.push(legend_tip(
            "Target (T)",
            format!("Preference curve: bass shelf +{:.0} dB", t.bass_shelf_db),
            TARGET_LINE,
            0,
        ));
    }
    let mut cmp_samples: Vec<(usize, Vec<f32>)> = Vec::new();
    if let Some((cmp, name)) = compare {
        let cmp_role = if target_samples.is_none() { ROLE_REFERENCE } else { ROLE_SECONDARY };
        for s in cmp.speakers.iter().filter(|s| keep(s.channel)) {
            let cs = axes.sample(&cmp.grid, &s.curve_db);
            curves.push(data_line(
                axes.dashed_path(&cmp.grid, &s.curve_db, 12.0, 9.0),
                channel_color(s.channel).with_alpha(0.62),
                1.7,
                false,
                format!("{} ({name})", crate::view::short_label(s)),
                cmp_role,
                cs.clone(),
            ));
            cmp_samples.push((s.channel, cs));
        }
        leg.push(legend_tip(
            format!("{name} (dashed)"),
            format!("{name}, drawn dashed for comparison"),
            Color::from_rgb_u8(150, 150, 150),
            2,
        ));
    }
    for s in report.speakers.iter().filter(|s| keep(s.channel)) {
        let short = crate::view::short_label(s);
        let ms = axes.sample(&report.grid, &s.curve_db);
        let path = axes.path(&report.grid, &s.curve_db);
        if let Some(ref ts) = target_samples {
            let ds = sample_delta(&ms, ts);
            curves.push(data_line_with_delta(
                path,
                channel_color(s.channel),
                2.1,
                false,
                short.clone(),
                ROLE_PRIMARY,
                ms,
                ds,
                "T",
            ));
        } else if let Some((_, cs)) = cmp_samples.iter().find(|(ch, _)| *ch == s.channel) {
            let cmp_name = compare.map(|(_, n)| n).unwrap_or("ref");
            let ds = sample_delta(&ms, cs);
            curves.push(data_line_with_delta(
                path,
                channel_color(s.channel),
                2.1,
                false,
                short.clone(),
                ROLE_PRIMARY,
                ms,
                ds,
                cmp_name,
            ));
        } else {
            curves.push(data_line(path, channel_color(s.channel), 2.1, false, short.clone(), ROLE_PRIMARY, ms));
        }
        leg.push(legend_tip(short, s.label.clone(), channel_color(s.channel), 0));
    }

    let mut data = axes.data(view, step, "dB", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}

/// Perceptual colormap (dark purple → orange → pale yellow), t in 0..1.
pub(super) fn colormap(t: f64) -> (u8, u8, u8) {
    const STOPS: [(f64, [f64; 3]); 6] = [
        (0.0, [8.0, 6.0, 28.0]),
        (0.2, [60.0, 15.0, 110.0]),
        (0.45, [150.0, 40.0, 120.0]),
        (0.65, [222.0, 75.0, 85.0]),
        (0.85, [250.0, 160.0, 70.0]),
        (1.0, [252.0, 250.0, 190.0]),
    ];
    if !t.is_finite() {
        return (8, 6, 28);
    }
    let t = t.clamp(0.0, 1.0);
    for w in STOPS.windows(2) {
        let ((t0, c0), (t1, c1)) = (w[0], w[1]);
        if t <= t1 {
            let u = (t - t0) / (t1 - t0);
            let c = |k: usize| (c0[k] + (c1[k] - c0[k]) * u).round() as u8;
            return (c(0), c(1), c(2));
        }
    }
    (252, 250, 190)
}

/// Dynamic range shown by the time–frequency map, dB.
pub const TF_RANGE_DB: f64 = 40.0;

/// Time–frequency map as a heatmap (x = log frequency, y = time upward), with an optional
/// group delay line (`gd` = grid and ms) over it.
pub fn build_time_frequency(
    map: &TimeFrequencyMap,
    normalize: bool,
    gd: Option<(&[f64], &[f64])>,
    view: View,
) -> PlotData {
    let (f0, f1) = view.range();
    let nf = map.freqs.len();
    let nt = map.times_ms.len();
    let t_start = *map.times_ms.first().unwrap_or(&0.0);
    let raw_end = *map.times_ms.last().unwrap_or(&1.0);
    let t_end = if raw_end.is_finite() && t_start.is_finite() && raw_end > t_start { raw_end } else { t_start + 1.0 };
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(nf.max(1) as u32, nt.max(1) as u32);
    {
        let px = buf.make_mut_slice();
        let col_max: Vec<f64> =
            (0..nf).map(|fi| (0..nt).map(|ti| map.at(ti, fi)).fold(f64::NEG_INFINITY, f64::max)).collect();
        let global_max = col_max.iter().copied().filter(|v| v.is_finite()).fold(f64::NEG_INFINITY, f64::max);
        let floor = if global_max.is_finite() { global_max - 30.0 } else { -300.0 };
        for ti in 0..nt {
            let row = nt - 1 - ti; // time increases upward
            for fi in 0..nf {
                let norm_ref = if normalize { col_max[fi].max(floor) } else { 0.0 };
                let v = map.at(ti, fi) - norm_ref;
                let (r, g, b) = colormap(1.0 + v / TF_RANGE_DB);
                px[row * nf + fi] = Rgba8Pixel { r, g, b, a: 255 };
            }
        }
    }
    let span = t_end - t_start;
    let step = nice_step(span, 6.0);
    let axes = Axes { f0, f1, top: t_end, bottom: t_start };
    let mut curves = Vec::new();
    let mut leg = Vec::new();
    let zero = axes.y(0.0);
    curves.push(line(format!("M 0 {zero:.1} L 1000 {zero:.1}"), Color::from_argb_u8(140, 255, 255, 255), 1.0, false));
    if let Some((grid, ms)) = gd {
        curves.push(data_line(
            axes.path(grid, ms),
            Color::from_argb_u8(235, 255, 255, 255),
            1.8,
            false,
            "Arrival",
            ROLE_PRIMARY,
            axes.sample(grid, ms),
        ));
        leg.push(legend_tip(
            "group delay",
            "Group delay: when each frequency first arrives at the microphone",
            Color::from_rgb_u8(255, 255, 255),
            0,
        ));
    }
    let (hr, hg, hb) = colormap(1.0);
    leg.push(legend_tip(
        if normalize { "bright = loudest" } else { "loudest (0 dB)" },
        "Loudest energy level (0 dB reference of the spectrogram)",
        Color::from_rgb_u8(hr, hg, hb),
        1,
    ));
    let (lr, lg, lb) = colormap(0.35);
    leg.push(legend_tip(
        format!("−{:.0} dB (faded)", TF_RANGE_DB * 0.65),
        "Lower end of the plotted decay color scale",
        Color::from_rgb_u8(lr, lg, lb),
        1,
    ));
    let mut data = axes.data(view, step, "ms", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data.heatmap = Some(Image::from_rgba8(buf));
    data
}

/// The bass system as heard: the coherent sum (area average) with the seat-to-seat spread,
/// the power sum of the members (no interference) for reference, the response before the
/// subwoofer alignment, optionally another position's sum, the target, and an optional
/// vertical marker at the active crossover frequency.
pub fn build_system(
    sv: &SystemView,
    compare: Option<(&SystemView, &str)>,
    target: Option<(TargetCurve, TargetMode)>,
    crossover_hz: Option<f64>,
) -> PlotData {
    let view = View::Bass;
    let (f0, f1) = view.range();
    let mut max = sv
        .grid
        .iter()
        .zip(&sv.curve_db)
        .filter(|(f, v)| **f >= f0 && v.is_finite())
        .map(|(_, v)| *v)
        .fold(f64::NEG_INFINITY, f64::max);
    if let Some((cmp, _)) = compare {
        max = cmp
            .grid
            .iter()
            .zip(&cmp.curve_db)
            .filter(|(f, v)| **f >= f0 && v.is_finite())
            .map(|(_, v)| *v)
            .fold(max, f64::max);
    }
    let max = if max.is_finite() { max } else { 0.0 };
    let step = 5.0;
    let top = ((max + 4.0) / step).ceil() * step;
    let axes = Axes { f0, f1, top, bottom: top - 40.0 };
    let mut curves = Vec::new();
    let mut leg = Vec::new();
    let mut target_samples: Option<Vec<f32>> = None;
    if let Some((t, mode)) = target.filter(|(_, m)| *m != TargetMode::Off) {
        // Anchor the target on the sum's level above the crossover region (150–400 Hz).
        let pts: Vec<f64> = sv
            .grid
            .iter()
            .zip(&sv.curve_db)
            .filter(|(f, v)| **f >= 150.0 && **f <= 400.0 && v.is_finite())
            .map(|(f, v)| v - t.db_at(*f))
            .collect();
        let off = if pts.is_empty() { 0.0 } else { pts.iter().sum::<f64>() / pts.len() as f64 };
        if mode == TargetMode::Range {
            let (lo, hi): (Vec<f64>, Vec<f64>) =
                sv.grid.iter().map(|&f| t.range_at(f)).map(|(l, h)| (l + off, h + off)).unzip();
            curves.push(fill_band(axes.band(&sv.grid, &lo, &hi), TARGET_BAND));
        }
        let tc: Vec<f64> = sv.grid.iter().map(|&f| t.db_at(f) + off).collect();
        let ts = axes.sample(&sv.grid, &tc);
        curves.push(data_line(
            axes.path(&sv.grid, &tc),
            TARGET_LINE,
            1.6,
            false,
            "Target (T)",
            ROLE_REFERENCE,
            ts.clone(),
        ));
        target_samples = Some(ts);
        leg.push(legend_tip(
            "Target (T)",
            format!("Preference curve: bass shelf +{:.0} dB", t.bass_shelf_db),
            TARGET_LINE,
            0,
        ));
    }
    if let Some((lo, hi)) = &sv.spread_db {
        curves.push(fill_band(axes.band(&sv.grid, lo, hi), SPREAD_BAND));
        leg.push(legend_tip(
            "seat-to-seat range",
            "Min–max bass spread across all measured listening points",
            SPREAD_BAND.with_alpha(0.6),
            1,
        ));
    }
    let mut cmp_samples: Option<(Vec<f32>, &str)> = None;
    if let Some((cmp, name)) = compare {
        let cs = axes.sample(&cmp.grid, &cmp.curve_db);
        let cmp_role = if target_samples.is_none() { ROLE_REFERENCE } else { ROLE_SECONDARY };
        curves.push(data_line(
            axes.dashed_path(&cmp.grid, &cmp.curve_db, 12.0, 9.0),
            SYSTEM_COLOR.with_alpha(0.65),
            1.8,
            false,
            name,
            cmp_role,
            cs.clone(),
        ));
        cmp_samples = Some((cs, name));
        leg.push(legend_tip(
            format!("{name} (dashed)"),
            format!("{name}, drawn dashed for comparison"),
            SYSTEM_COLOR.with_alpha(0.75),
            2,
        ));
    }
    let power_samples = axes.sample(&sv.grid, &sv.power_sum_db);
    let power_role = if target_samples.is_none() && cmp_samples.is_none() { ROLE_REFERENCE } else { ROLE_SECONDARY };
    curves.push(data_line(
        axes.path(&sv.grid, &sv.power_sum_db),
        POWER_SUM_COLOR,
        1.2,
        false,
        "No interference",
        power_role,
        power_samples.clone(),
    ));
    leg.push(legend_tip(
        "if they did not interfere",
        "Incoherent power sum: bass level if speakers never boosted or cancelled each other in phase",
        POWER_SUM_COLOR,
        0,
    ));
    if let Some(before) = &sv.curve_as_measured_db {
        curves.push(data_line(
            axes.path(&sv.grid, before),
            Color::from_rgb_u8(245, 158, 11),
            1.4,
            true,
            "Sub as measured",
            ROLE_SECONDARY,
            axes.sample(&sv.grid, before),
        ));
        leg.push(legend_tip(
            "sub as measured",
            "Summed bass using the subwoofer's unadjusted measured timing and level",
            Color::from_rgb_u8(245, 158, 11),
            0,
        ));
    }
    if let Some(fc) = crossover_hz.filter(|f| *f >= f0 && *f <= f1) {
        let x = axes.x(fc);
        // Dashed vertical marker from below the top bass-band strip to the bottom of the plot.
        let mut cmd = String::new();
        let mut y = 24.0_f64;
        while y < 1000.0 {
            let y2 = (y + 22.0).min(1000.0);
            let _ = write!(cmd, "M {x:.1} {y:.1} L {x:.1} {y2:.1} ");
            y += 42.0;
        }
        curves.push(line(cmd, CROSSOVER_COLOR, 1.5, false));
        leg.push(legend_tip(
            format!("crossover {fc:.0} Hz"),
            format!("Active 4th-order (LR24) crossover between mains and subwoofer ({fc:.0} Hz)"),
            CROSSOVER_COLOR,
            0,
        ));
    }
    let sum_samples = axes.sample(&sv.grid, &sv.curve_db);
    let (delta_ref_samples, delta_ref_label): (&[f32], &str) = if let Some(ref ts) = target_samples {
        (ts, "T")
    } else if let Some((ref cs, name)) = cmp_samples {
        (cs, name)
    } else {
        (&power_samples, "power sum")
    };
    let sum_delta = sample_delta(&sum_samples, delta_ref_samples);
    curves.push(data_line_with_delta(
        axes.path(&sv.grid, &sv.curve_db),
        SYSTEM_COLOR,
        2.6,
        false,
        sv.label.clone(),
        ROLE_PRIMARY,
        sum_samples,
        sum_delta,
        delta_ref_label,
    ));
    let short_lbl = sv.label.replace("Left", "L").replace("Right", "R").replace("Subwoofer", "Sub");
    leg.push(legend_tip(
        short_lbl,
        format!("{} — coherent summed bass as heard at the listening position", sv.label),
        SYSTEM_COLOR,
        0,
    ));
    // The band the bass score uses.
    let (a, b) = (axes.x(sv.band.0.max(f0)), axes.x(sv.band.1.min(f1)));
    curves.push(fill_band(format!("M {a:.1} 0 L {b:.1} 0 L {b:.1} 14 L {a:.1} 14 Z"), SYSTEM_COLOR.with_alpha(0.35)));
    let mut data = axes.data(view, step, "dB", |v| format!("{v:.0}"));
    data.curves = curves;
    data.legend = leg;
    data
}

/// Overlay subtle vertical dashed lines at custom rating frequency limits inside `(f0, f1)`.
pub fn add_rating_limit_markers(
    plot: &mut PlotData,
    range: (f64, f64),
    limits: sph_core::freq_limits::RatingFreqLimits,
) {
    let lim = limits.sanitized();
    if lim.is_auto() {
        return;
    }
    let (f0, f1) = range;
    let axes = Axes { f0, f1, top: 0.0, bottom: -1.0 };
    let color = Color::from_argb_u8(170, 245, 158, 11);
    let mut added = false;
    for f in [lim.min_hz, lim.max_hz].into_iter().flatten() {
        if f > f0 * 1.01 && f < f1 * 0.99 {
            let x = axes.x(f);
            let mut cmd = String::new();
            let mut y = 18.0_f64;
            while y < 1000.0 {
                let y2 = (y + 18.0).min(1000.0);
                let _ = write!(cmd, "M {x:.1} {y:.1} L {x:.1} {y2:.1} ");
                y += 34.0;
            }
            plot.curves.push(line(cmd, color, 1.3, false));
            added = true;
        }
    }
    if added {
        if let Some(lbl) = lim.summary() {
            plot.legend.push(legend_tip(
                format!("rating {lbl}"),
                format!("Configured rating frequency limits ({lbl}); frequencies outside are excluded from scores"),
                color,
                2,
            ));
        }
    }
}
