//! Labs 3–5: Sub Phase & Crossover, Stereo Arrival Race (Haas), and Early Reflections (Comb).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Lab 3: Sub Phase & Crossover (time alignment, polarity & LR24 summation).
pub fn render_sub_phase(st: &LabState, pal: &Pal) -> FrameOut {
    let xover = st.p_xover_hz;
    let delay_ms = st.p_delay_ms;
    let inv = st.p_invert;
    let period_ms = 1000.0 / xover;
    let phase_deg = (delay_ms / period_ms * 360.0 + if inv { 180.0 } else { 0.0 }).rem_euclid(360.0);
    let phase_rad = phase_deg.to_radians();
    // Normalized signed error in -180..180 for badge display
    let err_deg = if phase_deg > 180.0 { phase_deg - 360.0 } else { phase_deg };
    // At an LR24 crossover both drivers sit at -6 dB (0.5), so in-phase sums to 0.0 dB flat (+6 dB vs 1 driver).
    let sum_amp = 0.5 * (1.0 + 1.0 + 2.0 * phase_rad.cos()).max(0.0001).sqrt(); // 0..1
    let gain_db = 20.0 * sum_amp.max(0.02).log10(); // -34 dB..0 dB
    let dist_cm = delay_ms * 0.1 * SPEED_OF_SOUND; // ms * 0.343 m * 100 = cm

    let col = if err_deg.abs() <= 45.0 {
        pal.green
    } else if err_deg.abs() <= 105.0 {
        pal.amber
    } else {
        pal.red
    };
    let pulse = st.phase.sin();
    let sub_pulse = (st.phase - phase_rad).sin();

    // Stage: Main (left) + Sub (right) both radiating wave rings toward Seat at bottom center
    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(512);
    grid.grid(20.0, 20.0, STAGE_W - 20.0, STAGE_H - 20.0, 60.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let (mx, my) = (210.0, 128.0);
    let (sbx, sby) = (550.0, 128.0);
    let (seat_x, seat_y) = (STAGE_W * 0.5, 342.0);
    let lambda_px = 148.0;
    let travel = (st.phase / TAU).rem_euclid(1.0) * lambda_px;
    let sub_travel = ((st.phase - phase_rad) / TAU).rem_euclid(1.0) * lambda_px;
    let clip = (16.0, 16.0, STAGE_W - 16.0, STAGE_H - 16.0);
    let (mut rm, mut rs) = (SvgBuf::with_capacity(1024), SvgBuf::with_capacity(1024));
    for k in 0..4 {
        rm.circle_clipped(mx, my, travel + k as f64 * lambda_px, 64, false, clip);
        rs.circle_clipped(sbx, sby, sub_travel + k as f64 * lambda_px, 64, true, clip);
    }
    stage_layers.push(stroke_layer(rm.finish(), pal.blue, 1.8, 0.50));
    stage_layers.push(stroke_layer(rs.finish(), pal.violet, 1.8, 0.50));

    let mut rays = SvgBuf::new();
    rays.dashed_line(mx, my, seat_x, seat_y, 5.0, 4.0);
    rays.dashed_line(sbx, sby, seat_x, seat_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(rays.finish(), col, 1.3, 0.6));

    let nodes = vec![
        stage_node(0, mx, my, 40.0, 40.0, "Main", pal.blue, pulse, 1.0),
        stage_node(5, sbx, sby, 44.0, 44.0, if inv { "Sub flip" } else { "Sub" }, pal.violet, sub_pulse, 1.0),
        stage_node(2, seat_x, seat_y, 32.0, 32.0, "Seat", col, (sum_amp - 0.5) * pulse, 1.0),
    ];
    let pills = vec![
        stage_pill((mx + sbx) * 0.5, 86.0, format!("Phase diff: {err_deg:+.0}°"), col),
        stage_pill(seat_x, seat_y - 34.0, format!("{gain_db:+.1} dB sum"), col),
        stage_pill(sbx, sby + 42.0, format!("Delay {delay_ms:+.1} ms ({dist_cm:+.0} cm)"), pal.violet),
    ];

    // Sum ribbon: Main + Sub (shifted by phase_rad) = Sum!
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wm, mut ws, mut wsum) =
        (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wm.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.5, st.phase, 96, false);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.5, st.phase - phase_rad, 96, true);
    let sum_pts: Vec<(f64, f64)> = (0..=96)
        .map(|i| {
            let t = i as f64 / 96.0;
            let a = t * TAU * 2.5;
            // Must match `ws.sine_wave(..., st.phase - phase_rad)` => `sin(a - (phase - phase_rad))`.
            let v = (a - st.phase).sin() + (a - st.phase + phase_rad).sin();
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - v * 18.0)
        })
        .collect();
    wsum.polyline(&sum_pts, false);
    sum_layers.push(stroke_layer(wm.finish(), pal.blue, 1.8, 0.52));
    sum_layers.push(stroke_layer(ws.finish(), pal.violet, 1.8, 0.52));
    sum_layers.push(stroke_layer(wsum.finish(), col, 2.7, 1.0));

    // Chart: LR24 crossover magnitude sum across 30..240 Hz
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (240.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 24.0) / 30.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-18.0), fy(-6.0), fy(0.0)], &[fx(50.0), fx(80.0), fx(160.0)], pal);
    let mut pts = Vec::with_capacity(110);
    for i in 0..=100 {
        let f = 30.0 * (240.0_f64 / 30.0).powf(i as f64 / 100.0);
        let r = f / xover;
        let hp_mag = (r.powi(4) / (1.0 + r.powi(4))).clamp(0.0, 1.0); // LR24 power-like envelope
        let lp_mag = (1.0 / (1.0 + r.powi(4))).clamp(0.0, 1.0);
        let phi = TAU * f * (delay_ms * 0.001) + if inv { std::f64::consts::PI } else { 0.0 };
        let sum_m = (hp_mag * hp_mag + lp_mag * lp_mag + 2.0 * hp_mag * lp_mag * phi.cos()).max(0.0001).sqrt();
        pts.push((fx(f), fy(20.0 * sum_m.max(0.04).log10())));
    }
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));
    let mut xo_line = SvgBuf::new();
    xo_line.dashed_line(fx(xover), cy0, fx(xover), cy1, 3.0, 3.0);
    chart_layers.push(stroke_layer(xo_line.finish(), pal.faint, 1.0, 0.7));

    let verdict = if err_deg.abs() <= 35.0 {
        format!("Locked in phase · {gain_db:+.1} dB at {xover:.0} Hz")
    } else if err_deg.abs() >= 135.0 {
        format!("Cancelling at crossover · {gain_db:.1} dB hole")
    } else {
        format!("Partially out of step · {err_deg:+.0}° mismatch")
    };

    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("Hand-off {xover:.0} Hz · 1 wave = {period_ms:.1} ms"),
        stage_top_label: "TIMING ALIGNMENT".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Line up peaks so waves add instead of cancel".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if inv { "Sub flipped 180°".into() } else { "Normal polarity".into() },
        sum_badge_color: pal.violet,
        sum_readout: format!("{gain_db:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Combined bass near hand-off (30–240 Hz)".into(),
        chart_badge: format!("Off by {err_deg:+.0}°"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!(
            "At {xover:.0} Hz, half a wave = {:.1} ms ({:.2} m)",
            period_ms * 0.5,
            period_ms * 0.5 * 0.001 * SPEED_OF_SOUND
        ),
    }
}

/// Lab 4: Stereo Arrival Race (Haas / precedence effect & phantom center).
pub fn render_stereo(st: &LabState, pal: &Pal) -> FrameOut {
    let (lx, ly) = (210.0, 108.0);
    let (rx, ry) = (550.0, 108.0);
    let px_per_m = 170.0;
    let seat_x = st.st_seat_x.clamp(120.0, STAGE_W - 120.0);
    let seat_y = st.st_seat_y.clamp(210.0, STAGE_H - 54.0);

    let d_l = (seat_x - lx).hypot(seat_y - ly) / px_per_m;
    let d_r = (seat_x - rx).hypot(seat_y - ry) / px_per_m;
    let diff_m = d_r - d_l; // > 0 means Left is closer & arrives first!
    let diff_cm = diff_m * 100.0;
    let dt_ms = diff_m / SPEED_OF_SOUND * 1000.0;
    // Precedence pull: 1 ms pulls the phantom center fully to the winning speaker (docs/PLANNER.md).
    let pull = (dt_ms / 1.0).clamp(-1.0, 1.0);
    let center_x = (lx + rx) * 0.5 - pull * (rx - lx) * 0.48;
    let col = if diff_cm.abs() <= 2.0 {
        pal.green
    } else if diff_cm.abs() <= 9.0 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(512);
    grid.grid(20.0, 20.0, STAGE_W - 20.0, STAGE_H - 20.0, 0.5 * px_per_m);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Soundstage line between L and R
    let mut stage_bar = SvgBuf::new();
    stage_bar.dashed_line(lx, ly, rx, ry, 5.0, 4.0);
    stage_layers.push(stroke_layer(stage_bar.finish(), pal.grid_strong, 1.6, 1.0));

    // Expanding synchronized pulse rings racing toward seat (+ arrival flash dot on hit!)
    let cycle = (st.phase / (TAU * 1.4)).rem_euclid(1.0);
    let ring_r = cycle * 470.0;
    let clip = (20.0, 20.0, STAGE_W - 20.0, STAGE_H - 20.0);
    let (mut rl, mut rr) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    for off in [0.0, 155.0] {
        let r = (ring_r + off) % 470.0;
        if r > 12.0 {
            rl.circle_clipped(lx, ly, r, 72, false, clip);
            rr.circle_clipped(rx, ry, r, 72, false, clip);
        }
    }
    stage_layers.push(stroke_layer(rl.finish(), pal.blue, 2.0, 0.52));
    stage_layers.push(stroke_layer(rr.finish(), pal.red, 2.0, 0.52));
    let hit_l = [0.0, 155.0].iter().any(|off| (((ring_r + off) % 470.0) - d_l * px_per_m).abs() < 16.0) as u8;
    let hit_r = [0.0, 155.0].iter().any(|off| (((ring_r + off) % 470.0) - d_r * px_per_m).abs() < 16.0) as u8;
    if hit_l != 0 || hit_r != 0 {
        let mut flash = SvgBuf::new();
        flash.circle(seat_x, seat_y, 24.0, 24);
        stage_layers.push(stroke_layer(
            flash.finish(),
            if hit_l != 0 && hit_r != 0 {
                pal.green
            } else if hit_l != 0 {
                pal.blue
            } else {
                pal.red
            },
            3.0,
            0.92,
        ));
    }

    // Lines to seat
    let (mut ray_l, mut ray_r) = (SvgBuf::new(), SvgBuf::new());
    ray_l.dashed_line(lx, ly, seat_x, seat_y, 5.0, 4.0);
    ray_r.dashed_line(rx, ry, seat_x, seat_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(ray_l.finish(), pal.blue, 1.3, 0.7));
    stage_layers.push(stroke_layer(ray_r.finish(), pal.red, 1.3, 0.7));

    let nodes = vec![
        stage_node(0, lx, ly, 36.0, 36.0, "L", pal.blue, st.phase.sin() * 0.5, 1.0),
        stage_node(0, rx, ry, 36.0, 36.0, "R", pal.red, st.phase.sin() * 0.5, 1.0),
        stage_node(3, center_x, ly, 16.0, 16.0, "Heard here", col, 0.0, 1.0),
        stage_node(2, seat_x, seat_y, 30.0, 30.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill((lx + seat_x) * 0.5 - 24.0, (ly + seat_y) * 0.5, format!("{d_l:.2} m"), pal.blue),
        stage_pill((rx + seat_x) * 0.5 + 24.0, (ry + seat_y) * 0.5, format!("{d_r:.2} m"), pal.red),
        stage_pill(seat_x, seat_y - 34.0, format!("Δ {:.0} cm ({:+.2} ms)", diff_cm.abs(), dt_ms), col),
    ];

    // Sum ribbon: L & R impulse/wave arrival offset
    let shift_rad = (dt_ms / 1.0).clamp(-1.5, 1.5) * 1.4;
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wl, mut wr, mut wc) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wl.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 24.0, 2.0, st.phase, 90, false);
    wr.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 24.0, 2.0, st.phase - shift_rad, 90, true);
    let mid_pts: Vec<(f64, f64)> = (0..=90)
        .map(|i| {
            let t = i as f64 / 90.0;
            let a = t * TAU * 2.0;
            let v = 0.5 * ((a - st.phase).sin() + (a - st.phase + shift_rad).sin());
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - v * 28.0)
        })
        .collect();
    wc.polyline(&mid_pts, false);
    sum_layers.push(stroke_layer(wl.finish(), pal.blue, 1.5, 0.72));
    sum_layers.push(stroke_layer(wr.finish(), pal.red, 1.5, 0.72));
    sum_layers.push(stroke_layer(wc.finish(), col, 2.4, 1.0));

    // Chart: Phantom center position bar (L ← Center → R)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let mid_y = (cy0 + cy1) * 0.5;
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[mid_y], &[(cx0 + cx1) * 0.5], pal);
    let mut track = SvgBuf::new();
    track.line(cx0 + 18.0, mid_y, cx1 - 18.0, mid_y);
    chart_layers.push(stroke_layer(track.finish(), pal.grid_strong, 4.0, 1.0));
    let mut ideal = SvgBuf::new();
    ideal.line((cx0 + cx1) * 0.5, mid_y - 16.0, (cx0 + cx1) * 0.5, mid_y + 16.0);
    chart_layers.push(stroke_layer(ideal.finish(), pal.green, 1.6, 0.8));
    let dot_x = (cx0 + cx1) * 0.5 - pull * ((cx1 - cx0) * 0.5 - 24.0);
    let mut p_dot = SvgBuf::new();
    p_dot.circle(dot_x, mid_y, 8.5, 24);
    chart_layers.push(fill_layer(p_dot.finish(), col, 1.0));

    let side = if diff_cm.abs() <= 1.0 {
        "Dead center".to_string()
    } else if diff_cm > 0.0 {
        format!("Pulled {:.0}% toward L", pull.abs() * 100.0)
    } else {
        format!("Pulled {:.0}% toward R", pull.abs() * 100.0)
    };

    FrameOut {
        verdict_text: format!("{side} · {:.0} cm off", diff_cm.abs()),
        verdict_color: col,
        stage_badge: format!("Δ {dt_ms:+.2} ms"),
        stage_top_label: "SOUNDSTAGE".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Closer speaker arrives first & pulls voice".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: "Equal distance = dead center".into(),
        sum_badge_color: col,
        sum_readout: format!("{:.2} ms", dt_ms.abs()),
        sum_readout_color: col,
        chart_title: "Where you hear the singer".into(),
        chart_badge: side,
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!("L {d_l:.2} m · R {d_r:.2} m · difference {:.1} cm", diff_cm.abs()),
    }
}

/// Lab 5: Early Reflections & Comb Filtering (side-wall bounce vs absorption panel).
pub fn render_reflections(st: &LabState, pal: &Pal) -> FrameOut {
    let wall_x = 128.0;
    let px_per_m = 135.0;
    let spk_x = st.r_spk_x.clamp(wall_x + 42.0, 480.0);
    let spk_y = 112.0;
    let seat_x = st.r_seat_x.clamp(wall_x + 80.0, STAGE_W - 100.0);
    let seat_y = 332.0;
    let panel = st.r_panel_on;
    let refl_gain: f64 = if panel { 0.316 } else { 0.78 }; // -10 dB panel vs -2 dB bare wall

    // Exact specular reflection point via mirror ghost behind side wall
    let gx = 2.0 * wall_x - spk_x;
    let t_hit = (wall_x - gx) / (seat_x - gx);
    let hit_y = spk_y + t_hit * (seat_y - spk_y);
    let d_dir = (seat_x - spk_x).hypot(seat_y - spk_y) / px_per_m;
    let d_ref = (seat_x - gx).hypot(seat_y - spk_y) / px_per_m;
    let extra_m = (d_ref - d_dir).max(0.05);
    let delay_ms = extra_m / SPEED_OF_SOUND * 1000.0;
    let notch_spacing_hz = 1000.0 / delay_ms;
    let col = if panel {
        pal.green
    } else if delay_ms < 5.0 {
        pal.red
    } else {
        pal.amber
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(512);
    grid.grid(wall_x, 20.0, STAGE_W - 20.0, STAGE_H - 20.0, 65.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut wall = SvgBuf::new();
    wall.rect(wall_x - 8.0, 18.0, 8.0, STAGE_H - 36.0);
    stage_layers.push(fill_layer(wall.finish(), pal.wall, 1.0));
    let mut hatch = SvgBuf::new();
    hatch.hatch_left_wall(26.0, STAGE_H - 26.0, wall_x - 8.0, 8.0, 12.0);
    stage_layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));

    // Direct ray (solid blue) + reflected ray (dashed red/green)
    let mut dir_ray = SvgBuf::new();
    dir_ray.line(spk_x, spk_y, seat_x, seat_y);
    stage_layers.push(stroke_layer(dir_ray.finish(), pal.blue, 2.2, 0.9));
    let mut ref_ray = SvgBuf::new();
    ref_ray.dashed_line(spk_x, spk_y, wall_x, hit_y, 5.0, 4.0);
    ref_ray.dashed_line(wall_x, hit_y, seat_x, seat_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(
        ref_ray.finish(),
        if panel { pal.green } else { pal.red },
        1.8,
        if panel { 0.65 } else { 0.9 },
    ));
    let mut ghost_ray = SvgBuf::new();
    ghost_ray.dashed_line(gx.max(18.0), spk_y, wall_x, hit_y, 3.0, 4.0);
    stage_layers.push(stroke_layer(ghost_ray.finish(), pal.faint, 1.0, 0.55));

    // Travelling pulse dots along both rays showing echo arriving later
    let prog = (st.phase / (TAU * 1.4)).rem_euclid(1.0);
    let d_prog = prog * d_ref;
    if d_prog <= d_dir {
        let f = d_prog / d_dir;
        let mut p1 = SvgBuf::new();
        p1.circle(spk_x + (seat_x - spk_x) * f, spk_y + (seat_y - spk_y) * f, 5.0, 14);
        stage_layers.push(fill_layer(p1.finish(), pal.blue, 1.0));
    }
    if d_prog <= d_ref {
        let f = d_prog / d_ref;
        let rx_p = gx + (seat_x - gx) * f;
        let px = if rx_p < wall_x { 2.0 * wall_x - rx_p } else { rx_p };
        let py = spk_y + (seat_y - spk_y) * f;
        let mut p2 = SvgBuf::new();
        p2.circle(px, py, 4.5, 14);
        stage_layers.push(fill_layer(p2.finish(), if panel { pal.green } else { pal.red }, 0.9));
    }

    let mut nodes = vec![
        stage_node(0, spk_x, spk_y, 36.0, 36.0, "L", pal.blue, st.phase.sin() * 0.4, 1.0),
        stage_node(2, seat_x, seat_y, 30.0, 30.0, "Seat", col, 0.0, 1.0),
    ];
    if gx >= 22.0 {
        nodes.push(stage_node(1, gx, spk_y, 26.0, 26.0, "Mirror", pal.red, 0.0, 0.72));
    }
    if panel {
        nodes.push(stage_node(4, wall_x + 7.0, hit_y, 14.0, 86.0, "", pal.green, 0.0, 1.0));
    }

    let pills = vec![
        stage_pill((spk_x + seat_x) * 0.5 + 32.0, (spk_y + seat_y) * 0.5, format!("Direct {d_dir:.2} m"), pal.blue),
        stage_pill(wall_x + 56.0, hit_y, format!("+{delay_ms:.1} ms"), col),
    ];

    // Sum ribbon: clean bottom baseline + direct vs delayed impulse arrival spikes (no mid-line crossing spikes)
    let mut sum_layers = Vec::new();
    let base_y = MINI_H * 0.80;
    let mut imp_dir = SvgBuf::new();
    imp_dir.line(60.0, base_y, 60.0, MINI_H * 0.14);
    let mut imp_ref = SvgBuf::new();
    let dx_imp = 60.0 + (delay_ms / 15.0).clamp(0.06, 0.90) * (MINI_W - 86.0);
    imp_ref.line(dx_imp, base_y, dx_imp, base_y - (MINI_H * 0.66 * refl_gain));
    let mut gap = SvgBuf::new();
    gap.dashed_line(60.0, MINI_H * 0.24, dx_imp, MINI_H * 0.24, 3.0, 3.0);
    let mut base_l = SvgBuf::new();
    base_l.line(20.0, base_y, MINI_W - 14.0, base_y);
    sum_layers.push(stroke_layer(base_l.finish(), pal.grid_strong, 1.2, 1.0));
    sum_layers.push(stroke_layer(gap.finish(), col, 1.2, 0.68));
    sum_layers.push(stroke_layer(imp_dir.finish(), pal.blue, 3.4, 1.0));
    sum_layers.push(stroke_layer(imp_ref.finish(), if panel { pal.green } else { pal.red }, 3.4, 1.0));

    // Chart: 500–5000 Hz comb-filter magnitude curve
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f - 500.0) / 4500.0 * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 16.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(1500.0), fx(3000.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=160)
        .map(|i| {
            let f = 500.0 + (i as f64 / 160.0) * 4500.0;
            let phi = TAU * f * delay_ms * 0.001;
            let m = (1.0 + refl_gain * refl_gain + 2.0 * refl_gain * phi.cos()).max(0.0001).sqrt();
            (fx(f), fy(20.0 * m.log10()))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(2048);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 1.9, 1.0));

    let ripple_db = 20.0 * ((1.0 + refl_gain) / (1.0 - refl_gain).max(0.05)).log10();
    FrameOut {
        verdict_text: if panel {
            format!("Panel softens echo · {ripple_db:.1} dB wiggle")
        } else {
            format!("Jagged dips every {notch_spacing_hz:.0} Hz · {ripple_db:.1} dB swing")
        },
        verdict_color: col,
        stage_badge: if panel { "Panel −10 dB".into() } else { "Bare wall".into() },
        stage_top_label: "SIDE-WALL BOUNCE".into(),
        stage_left_label: "SIDE WALL".into(),
        stage_corner_note: "Bounce acts like light off a mirror".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Swing {ripple_db:.1} dB"),
        sum_badge_color: col,
        sum_readout: format!("+{delay_ms:.1} ms"),
        sum_readout_color: col,
        chart_title: "Jagged wall-bounce notches (500–5 kHz)".into(),
        chart_badge: format!("Every {notch_spacing_hz:.0} Hz"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!("Extra path {extra_m:.2} m → echo arrives {delay_ms:.1} ms after direct sound"),
    }
}
