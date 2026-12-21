//! Lab: One Seat vs. Whole Couch — why EQ for one spot can break neighbouring seats.

use super::catalog::{Pal, MINI_H, MINI_W, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Realistic 3-seat sofa modal curves (L = −55 cm, Center = 0, R = +55 cm — matches PLANNER.md).
fn seat_db(seat: usize, freq: f64) -> f64 {
    let bell = |f0: f64, g: f64, q: f64| g / (1.0 + ((freq / f0 - f0 / freq) * q).powi(2));
    match seat {
        // Left seat: slightly shifted peak at 78 Hz & shallow dip at 105 Hz
        0 => bell(54.0, 5.5, 4.2) + bell(78.0, 6.2, 4.6) + bell(105.0, -5.0, 5.0) + bell(145.0, 4.2, 4.5),
        // Center seat: huge dip at 80 Hz + sharp peak at 66 Hz & 122 Hz (trap for naive 1-spot EQ!)
        1 => bell(54.0, 6.5, 4.2) + bell(66.0, 5.0, 5.5) + bell(80.0, -8.5, 5.5) + bell(122.0, 7.0, 4.8),
        // Right seat: big peak right at 82 Hz where center dipped!
        _ => bell(54.0, 5.2, 4.2) + bell(82.0, 7.5, 4.6) + bell(118.0, -4.5, 4.8) + bell(148.0, 4.8, 4.5),
    }
}

pub fn render_couch_eq(st: &LabState, pal: &Pal) -> FrameOut {
    const N: usize = 120;
    let mode = st.ce_mode.clamp(0, 2); // 0 = No EQ, 1 = Middle seat only, 2 = Average couch
    let freqs: Vec<f64> = (0..N).map(|i| 35.0 * (200.0_f64 / 35.0).powf(i as f64 / (N - 1) as f64)).collect();

    // Compute raw curves and EQ correction filter curve
    let raw: [Vec<f64>; 3] = [
        freqs.iter().map(|&f| seat_db(0, f)).collect(),
        freqs.iter().map(|&f| seat_db(1, f)).collect(),
        freqs.iter().map(|&f| seat_db(2, f)).collect(),
    ];
    let eq: Vec<f64> = (0..N)
        .map(|i| match mode {
            1 => -raw[1][i].clamp(-9.0, 9.0), // naive: force center flat, boosting 80 Hz by +8.5 dB!
            2 => {
                // Smart SweepSpot-style average cut-only across all 3 seats
                let avg = (raw[0][i] + raw[1][i] + raw[2][i]) / 3.0;
                (-avg).clamp(-6.5, 0.0)
            }
            _ => 0.0,
        })
        .collect();

    let after: [Vec<f64>; 3] = [
        (0..N).map(|i| raw[0][i] + eq[i]).collect(),
        (0..N).map(|i| raw[1][i] + eq[i]).collect(),
        (0..N).map(|i| raw[2][i] + eq[i]).collect(),
    ];
    let rms = |xs: &[f64]| (xs.iter().map(|v| v * v).sum::<f64>() / xs.len() as f64).sqrt();
    let (rms_l, rms_c, rms_r) = (rms(&after[0]), rms(&after[1]), rms(&after[2]));
    let worst = rms_l.max(rms_c).max(rms_r);
    let avg_rms = (rms_l + rms_c + rms_r) / 3.0;
    let max_boost = eq.iter().cloned().fold(0.0_f64, f64::max);
    let col = if mode == 2 {
        pal.green
    } else if mode == 1 {
        pal.red
    } else {
        pal.amber
    };

    // Stage: Top-down sofa showing all 3 seats with live roughness badges
    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(36.0, 28.0, STAGE_W - 36.0, STAGE_H - 28.0, 64.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let sofa_y = 250.0;
    let seat_xs = [STAGE_W * 0.5 - 165.0, STAGE_W * 0.5, STAGE_W * 0.5 + 165.0];
    let (spk_l, spk_r) = (STAGE_W * 0.5 - 190.0, STAGE_W * 0.5 + 190.0);
    let mut rays = SvgBuf::new();
    for &sx in &seat_xs {
        rays.dashed_line(spk_l, 86.0, sx, sofa_y, 5.0, 4.0);
        rays.dashed_line(spk_r, 86.0, sx, sofa_y, 5.0, 4.0);
    }
    stage_layers.push(stroke_layer(rays.finish(), pal.grid_strong, 1.2, 0.7));

    // Tiny sparkline above each seat on the stage so users literally see who got fixed vs wrecked!
    for (s_idx, &sx) in seat_xs.iter().enumerate() {
        let s_col = match rms(&after[s_idx]) {
            r if r < 3.6 => pal.green,
            r if r < 5.6 => pal.amber,
            _ => pal.red,
        };
        let mut sp = SvgBuf::with_capacity(256);
        let pts: Vec<(f64, f64)> = (0..N)
            .step_by(2)
            .map(|i| {
                (sx - 62.0 + (i as f64 / (N - 1) as f64) * 124.0, 184.0 - after[s_idx][i].clamp(-14.0, 14.0) * 2.2)
            })
            .collect();
        let mut z = SvgBuf::new();
        z.line(sx - 62.0, 184.0, sx + 62.0, 184.0);
        stage_layers.push(stroke_layer(z.finish(), pal.grid_strong, 1.0, 0.9));
        sp.polyline(&pts, false);
        stage_layers.push(stroke_layer(sp.finish(), s_col, 2.2, 1.0));
    }

    let c_for = |r: f64| {
        if r < 3.6 {
            pal.green
        } else if r < 5.6 {
            pal.amber
        } else {
            pal.red
        }
    };
    let nodes = vec![
        stage_node(0, spk_l, 86.0, 32.0, 32.0, "L", pal.blue, st.phase.sin() * 0.25, 1.0),
        stage_node(0, spk_r, 86.0, 32.0, 32.0, "R", pal.red, st.phase.sin() * 0.25, 1.0),
        stage_node(4, STAGE_W * 0.5, sofa_y + 12.0, 480.0, 88.0, "", pal.wall, 0.0, 0.8),
        stage_node(2, seat_xs[0], sofa_y + 8.0, 26.0, 26.0, "Left", c_for(rms_l), 0.0, 1.0),
        stage_node(2, seat_xs[1], sofa_y + 8.0, 28.0, 28.0, "Center", c_for(rms_c), 0.0, 1.0),
        stage_node(2, seat_xs[2], sofa_y + 8.0, 26.0, 26.0, "Right", c_for(rms_r), 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(seat_xs[0], sofa_y + 82.0, format!("±{rms_l:.1} dB"), c_for(rms_l)),
        stage_pill(seat_xs[1], sofa_y + 82.0, format!("±{rms_c:.1} dB"), c_for(rms_c)),
        stage_pill(seat_xs[2], sofa_y + 82.0, format!("±{rms_r:.1} dB"), c_for(rms_r)),
    ];

    // Sum ribbon: the EQ filter curve applied across all seats
    let mut sum_layers = sum_axis_layers(pal);
    let mut ef = SvgBuf::with_capacity(512);
    let e_pts: Vec<(f64, f64)> =
        (0..N).map(|i| (14.0 + i as f64 / (N - 1) as f64 * (MINI_W - 28.0), MINI_H * 0.52 - eq[i] * 3.8)).collect();
    ef.polyline(&e_pts, false);
    sum_layers.push(stroke_layer(ef.finish(), col, 2.4, 1.0));

    // Chart: all 3 seats overlaid (Left blue, Center green, Right red)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 35.0).ln() / (200.0_f64 / 35.0).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 14.0) / 30.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-8.0), fy(0.0), fy(8.0)], &[fx(55.0), fx(80.0), fx(130.0)], pal);
    if mode != 0 {
        let raw_r: Vec<(f64, f64)> = (0..N).map(|i| (fx(freqs[i]), fy(raw[2][i]))).collect();
        let mut rr = SvgBuf::with_capacity(512);
        rr.polyline(&raw_r, true);
        chart_layers.push(stroke_layer(rr.finish(), pal.muted, 1.2, 0.52));
        if mode == 1 {
            let mut warn_x = SvgBuf::new();
            warn_x.dashed_line(fx(80.0), cy0, fx(80.0), cy1, 3.0, 3.0);
            chart_layers.push(stroke_layer(warn_x.finish(), pal.red, 1.2, 0.72));
        }
    }
    for (s_idx, c) in [(0, pal.blue), (2, pal.red), (1, pal.green)] {
        let pts: Vec<(f64, f64)> = (0..N).map(|i| (fx(freqs[i]), fy(after[s_idx][i]))).collect();
        let mut p = SvgBuf::with_capacity(512);
        p.polyline(&pts, false);
        chart_layers.push(stroke_layer(p.finish(), c, if s_idx == 1 { 2.3 } else { 1.7 }, 0.94));
    }
    let mut z = SvgBuf::new();
    z.line(cx0, fy(0.0), cx1, fy(0.0));
    chart_layers.push(stroke_layer(z.finish(), pal.grid_strong, 1.0, 1.0));

    let verdict = match mode {
        1 => format!("Middle seat flat, Right seat explodes to ±{rms_r:.1} dB!"),
        2 => format!("All 3 seats calmer · avg ±{avg_rms:.1} dB"),
        _ => format!("Raw room · spread ±{avg_rms:.1} dB across sofa"),
    };
    let _ = fill_layer;
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: match mode {
            1 => "EQ middle seat only",
            2 => "Average 3-seat EQ",
            _ => "No EQ",
        }
        .into(),
        stage_top_label: "3 SEATS ON ONE SOFA".into(),
        stage_left_label: String::new(),
        stage_corner_note: "One EQ filter hits every seat at once".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: match mode {
            1 => format!("Dangerous +{max_boost:.1} dB boost"),
            2 => "Cut-only shared bumps".into(),
            _ => "No EQ (off)".into(),
        },
        sum_badge_color: col,
        sum_readout: format!("Worst ±{worst:.1} dB"),
        sum_readout_color: col,
        chart_title: "All 3 seats overlaid (35–200 Hz)".into(),
        chart_badge: format!("avg ±{avg_rms:.1} dB"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Measuring several spots keeps EQ from wrecking your neighbor's seat".into(),
    }
}
