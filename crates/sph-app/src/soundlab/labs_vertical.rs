//! Labs: Floor Bounce (side-view vertical mirror) & Toe-In / Beaming (directivity cones).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

pub const FB_FLOOR_Y: f64 = 286.0;
pub const FB_SPK_X: f64 = 165.0;
pub const FB_PX_PER_M: f64 = 126.0;
pub const FB_EAR_H_M: f64 = 0.95;

/// Side-view Floor Bounce: woofer + ghost woofer mirrored under the floor (`c / 2Δ`).
pub fn render_floor_bounce(st: &LabState, pal: &Pal) -> FrameOut {
    let spk_h = st.fb_spk_h_m.clamp(0.30, 1.35);
    let dist_m = st.fb_dist_m.clamp(1.6, 3.8);
    let rug = st.fb_rug_on;

    let d_dir = dist_m.hypot(FB_EAR_H_M - spk_h);
    let d_ref = dist_m.hypot(FB_EAR_H_M + spk_h);
    let delta_m = (d_ref - d_dir).max(0.05);
    let notch_hz = SPEED_OF_SOUND / (2.0 * delta_m);
    let refl_at = |f: f64| -> f64 {
        if !rug {
            0.85
        } else {
            // Honest acoustics: thick rug+pad absorbs upper mids/treble (r→0.50, α→0.75), barely bass.
            let t = ((f - 250.0) / 1750.0).clamp(0.0, 1.0);
            0.85 - 0.35 * t
        }
    };
    let notch_r = refl_at(notch_hz);
    let notch_db = 20.0 * (1.0 - notch_r).max(0.05).log10();
    let col = if notch_r < 0.60 {
        pal.green
    } else if notch_hz < 250.0 || notch_hz > 800.0 {
        pal.amber
    } else {
        pal.red
    };

    let spk_y = FB_FLOOR_Y - spk_h * FB_PX_PER_M;
    let ghost_y = (FB_FLOOR_Y + spk_h * FB_PX_PER_M).min(STAGE_H - 24.0);
    let ear_x = (FB_SPK_X + dist_m * 115.0).clamp(380.0, STAGE_W - 90.0);
    let ear_y = FB_FLOOR_Y - FB_EAR_H_M * FB_PX_PER_M;
    let t_bounce = spk_h / (spk_h + FB_EAR_H_M);
    let bounce_x = FB_SPK_X + t_bounce * (ear_x - FB_SPK_X);

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(512);
    grid.grid(24.0, 20.0, STAGE_W - 24.0, FB_FLOOR_Y, 0.5 * FB_PX_PER_M);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Mirror floor slab
    let mut floor = SvgBuf::new();
    floor.rect(24.0, FB_FLOOR_Y, STAGE_W - 48.0, 8.0);
    stage_layers.push(fill_layer(floor.finish(), pal.wall, 1.0));
    let mut hatch = SvgBuf::with_capacity(512);
    let mut hx = 32.0;
    while hx < STAGE_W - 32.0 {
        hatch.line(hx, FB_FLOOR_Y + 8.0, hx - 8.0, FB_FLOOR_Y + 16.0);
        hx += 14.0;
    }
    stage_layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));

    // Direct ray + floor bounce ray + dashed under-floor ghost ray
    let mut r_dir = SvgBuf::new();
    r_dir.line(FB_SPK_X, spk_y, ear_x, ear_y);
    stage_layers.push(stroke_layer(r_dir.finish(), pal.blue, 2.3, 0.92));
    let mut r_b = SvgBuf::new();
    r_b.dashed_line(FB_SPK_X, spk_y, bounce_x, FB_FLOOR_Y, 5.0, 4.0);
    r_b.dashed_line(bounce_x, FB_FLOOR_Y, ear_x, ear_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(r_b.finish(), col, 1.8, if rug { 0.55 } else { 0.92 }));
    let mut r_g = SvgBuf::new();
    r_g.dashed_line(FB_SPK_X, ghost_y, bounce_x, FB_FLOOR_Y, 3.0, 4.0);
    stage_layers.push(stroke_layer(r_g.finish(), pal.faint, 1.0, 0.55));

    // Traveling pulse dots showing delayed floor bounce
    let prog = (st.phase / (TAU * 1.4)).rem_euclid(1.0);
    let d_p = prog * d_ref;
    if d_p <= d_dir {
        let u = d_p / d_dir;
        let mut p1 = SvgBuf::new();
        p1.circle(FB_SPK_X + (ear_x - FB_SPK_X) * u, spk_y + (ear_y - spk_y) * u, 5.0, 14);
        stage_layers.push(fill_layer(p1.finish(), pal.blue, 1.0));
    }
    if d_p <= d_ref {
        let u = d_p / d_ref;
        let ry = ghost_y + (ear_y - ghost_y) * u;
        let y_vis = if ry > FB_FLOOR_Y { 2.0 * FB_FLOOR_Y - ry } else { ry };
        let x_vis = FB_SPK_X + (ear_x - FB_SPK_X) * u;
        let mut p2 = SvgBuf::new();
        p2.circle(x_vis, y_vis, 4.5, 14);
        stage_layers.push(fill_layer(p2.finish(), col, 0.9));
    }

    let mut nodes = vec![
        stage_node(0, FB_SPK_X, spk_y, 34.0, 34.0, "Woofer", pal.blue, st.phase.sin() * 0.4, 1.0),
        stage_node(1, FB_SPK_X, ghost_y, 28.0, 28.0, "Mirror copy", pal.red, st.phase.sin() * 0.3, 0.85),
        stage_node(2, ear_x, ear_y, 28.0, 28.0, "Ears", col, 0.0, 1.0),
    ];
    if rug {
        nodes.push(stage_node(4, bounce_x, FB_FLOOR_Y - 5.0, 148.0, 10.0, "Rug", pal.green, 0.0, 1.0));
    }
    let pills = vec![
        stage_pill(FB_SPK_X - 54.0, (spk_y + FB_FLOOR_Y) * 0.5, format!("{spk_h:.2} m"), pal.blue),
        stage_pill(bounce_x, FB_FLOOR_Y + 26.0, format!("Extra {delta_m:.2} m → dip @ {notch_hz:.0} Hz"), col),
    ];

    // Sum ribbon at the notch frequency
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wd, mut wb, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wd.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0, 2.5, st.phase, 96, false);
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, -22.0 * notch_r, 2.5, st.phase, 96, true);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0 * (1.0 - notch_r), 2.5, st.phase, 96, false);
    sum_layers.push(stroke_layer(wd.finish(), pal.blue, 1.5, 0.72));
    sum_layers.push(stroke_layer(wb.finish(), pal.red, 1.4, 0.72));
    sum_layers.push(stroke_layer(ws.finish(), col, 2.6, 1.0));

    // Chart: 100 Hz – 2 kHz floor bounce response
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 100.0).ln() / (2000.0_f64 / 100.0).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 18.0) / 26.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(250.0), fx(500.0), fx(1000.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=140)
        .map(|i| {
            let f = 100.0 * (2000.0_f64 / 100.0).powf(i as f64 / 140.0);
            let r = refl_at(f);
            let phi = TAU * f * (delta_m / SPEED_OF_SOUND);
            let m = (1.0 + r * r + 2.0 * r * phi.cos()).max(0.001).sqrt();
            (fx(f), fy(20.0 * m.log10()))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    FrameOut {
        verdict_text: if rug && notch_hz > 400.0 {
            format!("Rug softens {notch_hz:.0} Hz bounce · {notch_db:.1} dB dip")
        } else {
            format!("First dip @ {notch_hz:.0} Hz ({notch_db:.1} dB)")
        },
        verdict_color: col,
        stage_badge: format!("Side view · dip @ {notch_hz:.0} Hz"),
        stage_top_label: "FLOOR BOUNCE (SIDE VIEW)".into(),
        stage_left_label: "FLOOR".into(),
        stage_corner_note: "Lower woofer pushes dip higher in pitch".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if rug { "Thick rug".into() } else { "Hardwood".into() },
        sum_badge_color: col,
        sum_readout: format!("{notch_db:.1} dB"),
        sum_readout_color: col,
        chart_title: "Floor bounce dip (100 Hz–2 kHz)".into(),
        chart_badge: format!("Extra {delta_m:.2} m"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Rugs help upper-mids/treble; woofer height moves the bass dip".into(),
    }
}

/// Top-down Toe-In & Beaming: omnidirectional bass vs directional treble flashlight cone.
pub fn render_toe_in(st: &LabState, pal: &Pal) -> FrameOut {
    let toe_deg = st.ti_deg.clamp(0.0, 50.0);
    let (lx, ly) = (210.0, 90.0);
    let (rx, ry) = (550.0, 90.0);
    let (seat_x, seat_y) = (STAGE_W * 0.5, 384.4);
    let side_wall_l = 96.0;
    let side_wall_r = STAGE_W - 96.0;

    // Bearing from Left speaker straight to Seat is exactly 30.0° inward from vertical down (+y).
    let to_seat_deg = ((seat_x - lx) / (seat_y - ly)).atan().to_degrees();
    let off_axis_seat = (toe_deg - to_seat_deg).abs();
    let directivity_db = |ang_deg: f64, k: f64| -> f64 {
        let a = ang_deg.to_radians().abs();
        let g = (a * 0.72).cos().max(0.0).powf(k).max(0.22);
        20.0 * g.log10()
    };
    let seat_treble_db = directivity_db(off_axis_seat, 2.8);
    // Exact specular side-wall bounce geometry via mirror of Left speaker across side_wall_l.
    let g_lx = 2.0 * side_wall_l - lx;
    let hit_y = ly + ((side_wall_l - g_lx) / (seat_x - g_lx)) * (seat_y - ly);
    let wall_out_deg = ((lx - side_wall_l) / (hit_y - ly)).atan().to_degrees();
    let wall_ang = wall_out_deg + toe_deg;
    let wall_treble_db = directivity_db(wall_ang, 2.8);
    let col = if off_axis_seat <= 10.0 {
        pal.green
    } else if off_axis_seat <= 22.0 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(side_wall_l, 24.0, side_wall_r, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut walls = SvgBuf::new();
    walls.rect(side_wall_l - 8.0, 20.0, 8.0, STAGE_H - 40.0);
    walls.rect(side_wall_r, 20.0, 8.0, STAGE_H - 40.0);
    stage_layers.push(fill_layer(walls.finish(), pal.wall, 1.0));

    // Omnidirectional bass rings (unchanged by toe-in!)
    let lam_px = 148.0;
    let travel = (st.phase / TAU).rem_euclid(1.0) * lam_px;
    let clip = (side_wall_l, 20.0, side_wall_r, STAGE_H - 20.0);
    let mut bass = SvgBuf::with_capacity(1024);
    for k in 0..3 {
        bass.circle_clipped(lx, ly, travel + k as f64 * lam_px, 60, true, clip);
        bass.circle_clipped(rx, ry, travel + k as f64 * lam_px, 60, true, clip);
    }
    stage_layers.push(stroke_layer(bass.finish(), pal.violet, 1.2, 0.36));

    // Treble beaming cones (narrow ±24° flashlight rotating inward with toe_deg)
    let cone_wedge = |ox: f64, oy: f64, center_rad: f64, spread_rad: f64, len: f64| -> String {
        let mut b = SvgBuf::new();
        b.move_to(ox, oy);
        for i in 0..=16 {
            let a = center_rad - spread_rad + (i as f64 / 16.0) * spread_rad * 2.0;
            b.line_to(ox + a.sin() * len, oy + a.cos() * len);
        }
        b.line_to(ox, oy);
        b.finish()
    };
    let tr_l = cone_wedge(lx, ly, toe_deg.to_radians(), 0.34, 340.0);
    let tr_r = cone_wedge(rx, ry, -toe_deg.to_radians(), 0.34, 340.0);
    stage_layers.push(fill_layer(tr_l, pal.blue, 0.16));
    stage_layers.push(fill_layer(tr_r, pal.red, 0.16));

    let mut axes = SvgBuf::new();
    axes.dashed_line(
        lx,
        ly,
        lx + toe_deg.to_radians().sin() * 340.0,
        ly + toe_deg.to_radians().cos() * 340.0,
        5.0,
        4.0,
    );
    axes.dashed_line(
        rx,
        ry,
        rx - toe_deg.to_radians().sin() * 340.0,
        ry + toe_deg.to_radians().cos() * 340.0,
        5.0,
        4.0,
    );
    stage_layers.push(stroke_layer(axes.finish(), col, 1.4, 0.72));

    // Side-wall splash reflection ray that fades as you toe speakers inward
    let splash_alpha = (10.0_f64.powf(wall_treble_db / 20.0)).clamp(0.12, 0.95) as f32;
    let mut splash = SvgBuf::new();
    splash.dashed_line(lx, ly, side_wall_l, hit_y, 5.0, 4.0);
    splash.dashed_line(side_wall_l, hit_y, seat_x, seat_y, 5.0, 4.0);
    splash.dashed_line(rx, ry, side_wall_r, hit_y, 5.0, 4.0);
    splash.dashed_line(side_wall_r, hit_y, seat_x, seat_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(splash.finish(), pal.amber, 1.6, splash_alpha * 0.78));

    let nodes = vec![
        stage_node(0, lx, ly, 34.0, 34.0, "L", pal.blue, st.phase.sin() * 0.3, 1.0),
        stage_node(0, rx, ry, 34.0, 34.0, "R", pal.red, st.phase.sin() * 0.3, 1.0),
        stage_node(2, seat_x, seat_y, 28.0, 28.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(seat_x, seat_y - 34.0, format!("{off_axis_seat:.0}° off-axis · {seat_treble_db:+.1} dB"), col),
        stage_pill(side_wall_l + 68.0, 174.0, format!("Wall {wall_treble_db:.1} dB"), pal.amber),
    ];

    // Sum ribbon: bass stays full height while treble shrinks off-axis
    let tr_amp = 10.0_f64.powf(seat_treble_db / 20.0);
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wb, mut wt) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0, 1.5, st.phase, 90, true);
    wt.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0 * tr_amp, 5.0, st.phase, 110, false);
    sum_layers.push(stroke_layer(wb.finish(), pal.violet, 1.5, 0.65));
    sum_layers.push(stroke_layer(wt.finish(), col, 2.4, 1.0));

    // Chart: off-axis roll-off (0°–90°) for Bass, Mids, Treble
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |a: f64| cx0 + a / 90.0 * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 16.0) / 18.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(-6.0), fy(0.0)], &[fx(30.0), fx(60.0)], pal);
    for (k, c) in [(0.15, pal.violet), (1.1, pal.amber), (2.8, pal.blue)] {
        let pts: Vec<(f64, f64)> = (0..=90).map(|i| (fx(i as f64), fy(directivity_db(i as f64, k)))).collect();
        let mut p = SvgBuf::with_capacity(512);
        p.polyline(&pts, false);
        chart_layers.push(stroke_layer(p.finish(), c, 1.9, 0.95));
    }
    let mut dot = SvgBuf::new();
    dot.circle(fx(off_axis_seat.min(90.0)), fy(seat_treble_db), 4.6, 16);
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    FrameOut {
        verdict_text: if off_axis_seat <= 10.0 {
            format!("Aimed at ears · wall reflection {wall_treble_db:.1} dB down")
        } else {
            format!("{off_axis_seat:.0}° off-axis · treble {seat_treble_db:.1} dB down")
        },
        verdict_color: col,
        stage_badge: format!("Aimed inward {toe_deg:.0}°"),
        stage_top_label: "AIMING THE SPEAKERS".into(),
        stage_left_label: "WALL".into(),
        stage_corner_note: "Bass goes everywhere · Treble = flashlight".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Treble {seat_treble_db:+.1} dB"),
        sum_badge_color: col,
        sum_readout: format!("Wall {wall_treble_db:.1}"),
        sum_readout_color: pal.amber,
        chart_title: "Treble drop as you sit to the side".into(),
        chart_badge: format!("{off_axis_seat:.0}° off aim"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Angling speakers toward you aims treble at your ears & away from walls".into(),
    }
}
