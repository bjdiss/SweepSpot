//! Labs: Back-Wall Sofa Trap (listener boundary) & Room Ratios (stacked axial modes).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

pub const BACK_WALL_X: f64 = 560.0;
pub const BACK_PX_PER_M: f64 = 240.0;
pub const BACK_MIN_M: f64 = 0.08;
pub const BACK_MAX_M: f64 = 1.50;

/// Back-Wall Sofa Trap: rear-wall c/(4d) notch + modal pressure max (docs/PLANNER.md).
pub fn render_back_wall(st: &LabState, pal: &Pal) -> FrameOut {
    let d = st.bw_dist_m.clamp(BACK_MIN_M, BACK_MAX_M);
    let notch_hz = SPEED_OF_SOUND / (4.0 * d);
    let r_wall = 0.72;
    let seat_x = BACK_WALL_X - d * BACK_PX_PER_M;
    let seat_y = STAGE_H * 0.52;
    let spk_x = 104.0;
    let ghost_x = (BACK_WALL_X + d * BACK_PX_PER_M).min(STAGE_W - 22.0);
    let col = if d < 0.45 {
        pal.red
    } else if d < 0.80 {
        pal.amber
    } else {
        pal.green
    };
    let osc = st.phase.sin();
    let wall_nx = BACK_WALL_X / STAGE_W;
    // Every axial mode has a pressure maximum right against the wall.
    let field = new_field_image(190, 110, |nx, _ny| {
        if nx > wall_nx {
            return blend_rgb(pal.mirror_bg, pal.blue, 0.0);
        }
        let dist_m = (wall_nx - nx) * (STAGE_W / BACK_PX_PER_M);
        let boom = (-dist_m / 0.55).exp();
        let ripple = 0.75 + 0.25 * (st.phase * 0.7).cos();
        blend_rgb(pal.bg, pal.red, boom * 0.44 * ripple)
    });

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(512);
    grid.grid(20.0, 20.0, BACK_WALL_X, STAGE_H - 20.0, 0.5 * BACK_PX_PER_M);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Direct wave front + reflected wave from the speaker's mirror image behind the back wall.
    let img_spk_x = 2.0 * BACK_WALL_X - spk_x;
    let f_disp = notch_hz.clamp(95.0, 320.0);
    let lam_px = ((SPEED_OF_SOUND / f_disp) * 58.0).clamp(62.0, 185.0);
    let travel = (st.phase / TAU).rem_euclid(1.0) * lam_px;
    let clip = (20.0, 20.0, BACK_WALL_X, STAGE_H - 20.0);
    let (mut wr, mut wg) = (SvgBuf::with_capacity(1024), SvgBuf::with_capacity(1024));
    let mut rad = travel;
    while rad < 960.0 {
        if rad > 12.0 {
            if rad < 640.0 {
                wr.circle_clipped(spk_x, seat_y, rad, 64, false, clip);
            }
            wg.circle_clipped(img_spk_x, seat_y, rad, 72, true, clip);
        }
        rad += lam_px;
    }
    stage_layers.push(stroke_layer(wr.finish(), pal.blue, 1.7, 0.52));
    stage_layers.push(stroke_layer(wg.finish(), pal.red, 1.7, 0.48));

    // Back wall + hatch on right exterior
    let mut wf = SvgBuf::new();
    wf.rect(BACK_WALL_X, 18.0, 8.0, STAGE_H - 36.0);
    stage_layers.push(fill_layer(wf.finish(), pal.wall, 1.0));
    let mut hatch = SvgBuf::with_capacity(512);
    let mut hy = 26.0;
    while hy < STAGE_H - 24.0 {
        hatch.line(BACK_WALL_X + 8.0, hy, BACK_WALL_X + 16.0, hy + 8.0);
        hy += 12.0;
    }
    stage_layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));

    let mut conn = SvgBuf::new();
    conn.dashed_line(seat_x, seat_y, ghost_x, seat_y, 4.0, 4.0);
    stage_layers.push(stroke_layer(conn.finish(), col, 1.3, 0.75));

    let nodes = vec![
        stage_node(0, spk_x, seat_y, 34.0, 34.0, "L", pal.blue, osc * 0.5, 1.0),
        stage_node(4, seat_x, seat_y + 10.0, 56.0, 118.0, "", pal.wall, 0.0, 0.8),
        stage_node(2, seat_x, seat_y, 26.0, 26.0, "Ears", col, 0.0, 1.0),
        stage_node(1, ghost_x, seat_y, 24.0, 24.0, "Mirror", pal.red, osc * 0.3, 0.85),
    ];
    let pills = vec![
        stage_pill((seat_x + BACK_WALL_X) * 0.5, seat_y - 34.0, format!("{d:.2} m"), col),
        stage_pill(seat_x, seat_y + 82.0, format!("Notch {notch_hz:.0} Hz"), col),
    ];

    // Sum ribbon: direct wave + rear-wall bounce cancelling at c/(4d)
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wd, mut wb, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wd.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0, 2.5, st.phase, 96, false);
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, -22.0 * r_wall, 2.5, st.phase, 96, true);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0 * (1.0 - r_wall), 2.5, st.phase, 96, false);
    sum_layers.push(stroke_layer(wd.finish(), pal.blue, 1.5, 0.72));
    sum_layers.push(stroke_layer(wb.finish(), pal.red, 1.4, 0.75));
    sum_layers.push(stroke_layer(ws.finish(), col, 2.6, 1.0));

    // Chart: ear-to-wall transfer curve 40–1000 Hz
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 40.0).ln() / (1000.0_f64 / 40.0).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 16.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(80.0), fx(200.0), fx(500.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=140)
        .map(|i| {
            let f = 40.0 * (1000.0_f64 / 40.0).powf(i as f64 / 140.0);
            let phi = TAU * f * (2.0 * d / SPEED_OF_SOUND);
            let mag = (1.0 + r_wall * r_wall + 2.0 * r_wall * phi.cos()).max(0.001).sqrt();
            (fx(f), fy(20.0 * mag.log10()))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));
    if (40.0..=1000.0).contains(&notch_hz) {
        let mut nl = SvgBuf::new();
        nl.dashed_line(fx(notch_hz), cy0, fx(notch_hz), cy1, 3.0, 3.0);
        chart_layers.push(stroke_layer(nl.finish(), pal.red, 1.1, 0.7));
    }

    let verdict = if d < 0.45 {
        format!("Too close · boom + vocal notch @ {notch_hz:.0} Hz")
    } else if d < 0.80 {
        "Better · SweepSpot recommends ≥ 0.80 m".to_string()
    } else {
        format!("Clear of wall boom · notch down at {notch_hz:.0} Hz")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("{d:.2} m from wall · dip @ {notch_hz:.0} Hz"),
        stage_top_label: "BACK WALL PRESSURE".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Red glow = bass piles up against the wall".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if d < 0.8 { "Too close (< 0.8 m)".into() } else { "Safe gap (≥ 0.8 m)".into() },
        sum_badge_color: col,
        sum_readout: format!("{notch_hz:.0} Hz"),
        sum_readout_color: col,
        chart_title: "Loudness at your ears (40 Hz–1 kHz)".into(),
        chart_badge: format!("dip @ {notch_hz:.0} Hz"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Moving out to 1.0 m drops the dip to 86 Hz & calms wall boom".to_string(),
    }
}

/// Room Ratios: axial mode stacking (cube 1:1:2 vs staggered proportions).
pub fn render_room_ratios(st: &LabState, pal: &Pal) -> FrameOut {
    let (w_m, l_m, h_m) = (st.rr_w_m, st.rr_l_m, st.rr_h_m);
    let mut modes: Vec<(f64, u8)> = Vec::new();
    for n in 1..=4 {
        for &(dim, axis) in &[(l_m, 0u8), (w_m, 1u8), (h_m, 2u8)] {
            let f = n as f64 * SPEED_OF_SOUND / (2.0 * dim);
            if f <= 200.0 {
                modes.push((f, axis));
            }
        }
    }
    modes.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Count stacked pairs within 5.5% and find the densest mode cluster (PLANNER.md whole-number ratio rule).
    let mut stacks = 0usize;
    let mut worst_f = 0.0_f64;
    let mut worst_mult = 1usize;
    for i in 0..modes.len() {
        let mut cluster = 1usize;
        let mut axes_seen = 1u8 << modes[i].1;
        for j in (i + 1)..modes.len() {
            if modes[i].1 != modes[j].1 && (modes[j].0 - modes[i].0) / modes[i].0 <= 0.055 {
                stacks += 1;
                if (axes_seen & (1u8 << modes[j].1)) == 0 {
                    axes_seen |= 1u8 << modes[j].1;
                    cluster += 1;
                }
            }
        }
        if cluster > worst_mult {
            worst_mult = cluster;
            worst_f = modes[i].0;
        }
    }
    let col = if stacks == 0 {
        pal.green
    } else if stacks <= 2 {
        pal.amber
    } else {
        pal.red
    };

    // Upper half: proportional room plan; lower half: piano-key mode comb (25–200 Hz)
    let px_scale = 26.0;
    let (rw, rl) = (w_m * px_scale, l_m * px_scale);
    let (rx, ry) = (STAGE_W * 0.5 - rw * 0.5, 48.0 + (175.0 - rl) * 0.5);
    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(32.0, 24.0, STAGE_W - 32.0, 232.0, 44.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut r_box = SvgBuf::new();
    r_box.rect(rx, ry, rw, rl);
    stage_layers.push(fill_layer(r_box.finish(), pal.blue, 0.10));
    let mut r_wall = SvgBuf::new();
    r_wall.rect(rx, ry, rw, rl);
    stage_layers.push(stroke_layer(r_wall.finish(), col, 3.0, 0.95));

    // Mode-comb bar strip across bottom of stage
    let (mx0, mx1, my0, my1) = (64.0, STAGE_W - 64.0, 276.0, 396.0);
    let fx_s = |f: f64| mx0 + (f / 25.0).ln() / (200.0_f64 / 25.0).ln() * (mx1 - mx0);
    let mut base = SvgBuf::new();
    base.line(mx0, my1, mx1, my1);
    for tick in [30.0, 50.0, 80.0, 120.0, 180.0] {
        base.line(fx_s(tick), my0, fx_s(tick), my1);
    }
    stage_layers.push(stroke_layer(base.finish(), pal.grid_strong, 1.2, 1.0));

    let (mut bl, mut bw, mut bh) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    for &(f, axis) in &modes {
        let x = fx_s(f);
        let stack_bump = modes.iter().filter(|&&(g, a)| a != axis && (g - f).abs() / f <= 0.055).count() as f64;
        let top = my1 - (54.0 + stack_bump * 30.0).min(my1 - my0);
        match axis {
            0 => bl.line(x - 2.0, my1, x - 2.0, top),
            1 => bw.line(x, my1, x, top),
            _ => bh.line(x + 2.0, my1, x + 2.0, top),
        }
    }
    stage_layers.push(stroke_layer(bl.finish(), pal.blue, 4.0, 0.92));
    stage_layers.push(stroke_layer(bw.finish(), pal.red, 4.0, 0.92));
    stage_layers.push(stroke_layer(bh.finish(), pal.violet, 4.0, 0.92));

    let mut pills = vec![
        stage_pill(STAGE_W * 0.5, ry - 14.0, format!("{w_m:.1} × {l_m:.1} × {h_m:.1} m"), col),
        stage_pill(mx0 + 74.0, my0 - 14.0, "Length = blue · Width = red · Height = purple", pal.muted),
    ];
    if stacks > 0 {
        pills.push(stage_pill(
            fx_s(worst_f.clamp(30.0, 185.0)),
            my0 + 16.0,
            format!("×{worst_mult} @ {worst_f:.0} Hz"),
            pal.red,
        ));
    }

    // Sum ribbon: composite modal beat wave (smooth vs lumpy beating!)
    let mut sum_layers = sum_axis_layers(pal);
    let mut sw = SvgBuf::with_capacity(512);
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let t = i as f64 / 100.0;
            let amp = if stacks > 0 {
                0.55 + 0.45 * (t * TAU * 1.5 - st.phase * 0.5).cos()
            } else {
                0.78 + 0.14 * (t * TAU * 3.0 - st.phase * 0.5).cos()
            };
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - (t * TAU * 4.0 - st.phase).sin() * amp * 30.0)
        })
        .collect();
    sw.polyline(&pts, false);
    sum_layers.push(stroke_layer(sw.finish(), col, 2.5, 1.0));

    // Chart: Lorentzian modal density curve (30–200 Hz)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (200.0_f64 / 30.0).ln() * (cx1 - cx0);
    let mut vals = Vec::with_capacity(110);
    for i in 0..=100 {
        let f = 30.0 * (200.0_f64 / 30.0).powf(i as f64 / 100.0);
        let s: f64 = modes.iter().map(|&(fn_, _)| 1.0 / (1.0 + ((f - fn_) / 3.8).powi(2))).sum();
        vals.push((f, 10.0 * (s.max(0.15)).log10()));
    }
    let fy = |v: f64| cy1 - ((v + 8.0) / 14.5).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-4.0), fy(0.0), fy(4.0)], &[fx(50.0), fx(80.0), fx(140.0)], pal);
    let cpts: Vec<(f64, f64)> = vals.iter().map(|&(f, v)| (fx(f), fy(v))).collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&cpts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    let verdict = if stacks == 0 {
        "Room notes spread evenly like piano keys".into()
    } else {
        format!("{stacks} piled-up pairs · worst ×{worst_mult} @ {worst_f:.0} Hz")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("H:W:L = 1 : {:.2} : {:.2}", w_m / h_m, l_m / h_m),
        stage_top_label: "ROOM SHAPE".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Taller bar = notes stacking on the same pitch".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{stacks} pile-up{}", if stacks == 1 { "" } else { "s" }),
        sum_badge_color: col,
        sum_readout: if stacks == 0 { "Smooth".into() } else { "Boomy".into() },
        sum_readout_color: col,
        chart_title: "Bass pile-up (30–200 Hz)".into(),
        chart_badge: format!("{:.0} m³", w_m * l_m * h_m),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Simple shapes (1:1, 1:2) pile bass notes onto big bumps & gaps".into(),
    }
}
