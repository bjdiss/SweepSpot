//! Extra high-impact labs: Port & Wall Gap, Head Height / Vertical Lobing, and 60° Sweet-Spot Triangle.

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::state::LabState;
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::FrameOut;

pub const PORT_WALL_X: f64 = 160.0;
pub const PORT_PX_PER_M: f64 = 380.0;

/// Bass-Reflex Port & Wall Gap: shows airflow choking (<10 cm) vs boundary bass gain (30–300 Hz).
pub fn render_port_wall(st: &LabState, pal: &Pal) -> FrameOut {
    let gap_m = st.pw_gap_m.clamp(0.02, 1.10);
    let gap_cm = gap_m * 100.0;
    let rear_ported = st.pw_rear_port;
    let choked = rear_ported && gap_cm < 10.0;
    // Boundary low-end boost from front wall (smoothly rises up to +5.5 dB when close)
    let boost_db = 5.5 * (-gap_m / 0.55).exp();
    let sbir_hz = SPEED_OF_SOUND / (4.0 * (gap_m + 0.24));
    let col = if choked {
        pal.red
    } else if gap_cm < 20.0 {
        pal.amber
    } else {
        pal.green
    };

    let cab_w = 88.0;
    let cab_h = 112.0;
    let spk_x = PORT_WALL_X + gap_m * PORT_PX_PER_M + cab_w * 0.5;
    let spk_y = STAGE_H * 0.52;
    let back_x = spk_x - cab_w * 0.5;

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(PORT_WALL_X, 24.0, STAGE_W - 24.0, STAGE_H - 24.0, 0.25 * PORT_PX_PER_M);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut wall = SvgBuf::new();
    wall.rect(PORT_WALL_X - 10.0, 20.0, 10.0, STAGE_H - 40.0);
    stage_layers.push(fill_layer(wall.finish(), pal.wall, 1.0));
    let mut hatch = SvgBuf::with_capacity(512);
    hatch.hatch_left_wall(28.0, STAGE_H - 28.0, PORT_WALL_X - 10.0, 8.0, 12.0);
    stage_layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));

    // Port breathing waves (choked coral turbulence if rear port < 10 cm from wall!)
    let pulse = st.phase.sin();
    let (port_x, port_dir) = if rear_ported { (back_x, -1.0) } else { (spk_x + cab_w * 0.5, 1.0) };
    let mut port_waves = SvgBuf::new();
    for k in 0..3 {
        let r = 10.0 + ((st.phase / TAU + k as f64 / 3.0).rem_euclid(1.0)) * if choked { 22.0 } else { 52.0 };
        let px = (port_x + port_dir * r).max(PORT_WALL_X + 3.0);
        port_waves.circle(px, spk_y, if choked { 4.0 } else { 6.0 }, 12);
    }
    stage_layers.push(stroke_layer(port_waves.finish(), if choked { pal.red } else { pal.violet }, 2.0, 0.85));

    // Bass radiation rings expanding rightward into room
    let mut bass_r = SvgBuf::with_capacity(512);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 120.0;
    for k in 0..4 {
        bass_r.circle_clipped(
            spk_x,
            spk_y,
            travel + k as f64 * 120.0,
            64,
            false,
            (PORT_WALL_X, 24.0, STAGE_W - 24.0, STAGE_H - 24.0),
        );
    }
    stage_layers.push(stroke_layer(bass_r.finish(), pal.blue, 1.5, 0.45));

    let mut conn = SvgBuf::new();
    conn.dashed_line(PORT_WALL_X, spk_y + 78.0, back_x, spk_y + 78.0, 4.0, 3.0);
    conn.dashed_line(
        PORT_WALL_X + 0.10 * PORT_PX_PER_M,
        74.0,
        PORT_WALL_X + 0.10 * PORT_PX_PER_M,
        STAGE_H - 74.0,
        4.0,
        4.0,
    );
    stage_layers.push(stroke_layer(conn.finish(), col, 1.4, 0.85));

    let nodes = vec![stage_node(
        4,
        spk_x,
        spk_y,
        cab_w,
        cab_h,
        if rear_ported { "Rear port" } else { "Front port" },
        pal.blue,
        pulse * 0.1,
        1.0,
    )];
    let pills = vec![
        stage_pill((PORT_WALL_X + back_x) * 0.5, spk_y + 98.0, format!("{gap_cm:.0} cm gap"), col),
        stage_pill(
            spk_x,
            spk_y - 78.0,
            if choked { "Port choked!".into() } else { format!("Wall gain +{boost_db:.1} dB") },
            col,
        ),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wb, mut wt) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.2, st.phase, 90, true);
    let out_a = (18.0 * 10.0_f64.powf(boost_db / 20.0) * if choked { 0.72 } else { 1.0 }).clamp(8.0, 38.0);
    wt.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, out_a, 2.2, st.phase, 90, false);
    sum_layers.push(stroke_layer(wb.finish(), pal.muted, 1.4, 0.65));
    sum_layers.push(stroke_layer(wt.finish(), col, 2.6, 1.0));

    // Chart: 30–300 Hz boundary bass boost + port tuning drop if choked
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (300.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 10.0) / 18.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-6.0), fy(0.0), fy(6.0)], &[fx(50.0), fx(100.0), fx(200.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let f = 30.0 * (300.0_f64 / 30.0).powf(i as f64 / 110.0);
            let shelf = boost_db / (1.0 + (f / 140.0).powi(2));
            let sbir = -4.5 / (1.0 + ((f / sbir_hz - sbir_hz / f) * 4.0).powi(2));
            let choke_dip = if choked { -6.0 / (1.0 + ((f / 52.0 - 52.0 / f) * 3.0).powi(2)) } else { 0.0 };
            (fx(f), fy(shelf + sbir + choke_dip))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    FrameOut {
        verdict_text: if choked {
            format!("Rear port choked at {gap_cm:.0} cm · pull out to ≥ 12 cm")
        } else {
            format!("Port breathes freely · +{boost_db:.1} dB boundary boost")
        },
        verdict_color: col,
        stage_badge: if rear_ported { "Rear-ported" } else { "Front-ported" }.into(),
        stage_top_label: "AIRFLOW & WALL GAP".into(),
        stage_left_label: "WALL".into(),
        stage_corner_note: "Dashed line = 10 cm breathing mark".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if choked { "Airflow blocked" } else { "Clean bass output" }.into(),
        sum_badge_color: col,
        sum_readout: format!("+{boost_db:.1} dB"),
        sum_readout_color: col,
        chart_title: "Wall boost & port output (30–300 Hz)".into(),
        chart_badge: format!("Wall dip @ {sbir_hz:.0} Hz"),
        chart_badge_color: pal.amber,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Past 12 cm, front vs. rear port barely matters; wall distance sets bass".into(),
    }
}

pub const VL_EAR_X: f64 = 560.0;
pub const VL_FLOOR_Y: f64 = 368.0;
pub const VL_PX_PER_M: f64 = 200.0;

/// Side-view Head Height & Vertical Lobing: 2-way tweeter + woofer crossover interference.
pub fn render_vertical_axis(st: &LabState, pal: &Pal) -> FrameOut {
    let ear_h = st.vl_ear_h_m.clamp(0.45, 1.45);
    let tw_h = 0.95_f64;
    let wf_h = 0.77_f64; // 18 cm driver spacing, 2.2 kHz crossover
    let xo_hz = 2200.0_f64;
    let dist_m = 2.0_f64;
    let d_tw = dist_m.hypot(ear_h - tw_h);
    let d_wf = dist_m.hypot(ear_h - wf_h);
    // On tweeter axis (ear_h == tw_h) crossover phase is aligned; moving vertically introduces Δ path.
    let delta_m = (d_wf - d_tw) - (dist_m.hypot(tw_h - wf_h) - dist_m.hypot(0.0));
    let phi_xo = TAU * xo_hz * (delta_m.abs() / SPEED_OF_SOUND);
    let sum_m = (1.0 + 1.0 + 2.0 * phi_xo.cos()).max(0.001).sqrt() * 0.5;
    let db_xo = 20.0 * sum_m.max(0.06).log10();
    let off_cm = (ear_h - tw_h) * 100.0;
    let col = if db_xo > -1.5 {
        pal.green
    } else if db_xo > -5.0 {
        pal.amber
    } else {
        pal.red
    };

    let spk_x = 175.0;
    let tw_y = VL_FLOOR_Y - tw_h * VL_PX_PER_M;
    let wf_y = VL_FLOOR_Y - wf_h * VL_PX_PER_M;
    let ear_y = VL_FLOOR_Y - ear_h * VL_PX_PER_M;

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(24.0, 24.0, STAGE_W - 24.0, VL_FLOOR_Y, 50.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut floor = SvgBuf::new();
    floor.rect(24.0, VL_FLOOR_Y, STAGE_W - 48.0, 8.0);
    stage_layers.push(fill_layer(floor.finish(), pal.wall, 1.0));

    // Wave rings radiating from tweeter & woofer
    let clip = (24.0, 24.0, STAGE_W - 24.0, VL_FLOOR_Y);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 90.0;
    let (mut wt, mut ww) = (SvgBuf::with_capacity(1024), SvgBuf::with_capacity(1024));
    for k in 0..5 {
        let r = travel + k as f64 * 90.0;
        if r > 8.0 {
            wt.circle_clipped(spk_x, tw_y, r, 64, false, clip);
            ww.circle_clipped(spk_x, wf_y, r, 64, true, clip);
        }
    }
    stage_layers.push(stroke_layer(wt.finish(), pal.blue, 1.3, 0.48));
    stage_layers.push(stroke_layer(ww.finish(), pal.violet, 1.3, 0.48));

    let mut axis = SvgBuf::new();
    axis.dashed_line(spk_x, tw_y, VL_EAR_X, tw_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(axis.finish(), pal.green, 1.3, 0.58));
    let mut rays = SvgBuf::new();
    rays.line(spk_x, tw_y, VL_EAR_X, ear_y);
    rays.dashed_line(spk_x, wf_y, VL_EAR_X, ear_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(rays.finish(), col, 1.6, 0.85));

    let nodes = vec![
        stage_node(4, spk_x - 22.0, (tw_y + wf_y) * 0.5, 58.0, 92.0, "", pal.wall, 0.0, 0.9),
        stage_node(0, spk_x, tw_y, 20.0, 20.0, "Tw", pal.blue, st.phase.sin() * 0.3, 1.0),
        stage_node(0, spk_x, wf_y, 28.0, 28.0, "Wf", pal.violet, st.phase.sin() * 0.3, 1.0),
        stage_node(2, VL_EAR_X, ear_y, 28.0, 28.0, "Ears", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(VL_EAR_X + 62.0, ear_y, format!("{ear_h:.2} m"), col),
        stage_pill((spk_x + VL_EAR_X) * 0.5, tw_y - 26.0, "Tweeter ear-level axis", pal.green),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut s1, mut s2, mut ss) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    s1.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 3.0, st.phase, 96, false);
    s2.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 3.0, st.phase - phi_xo, 96, true);
    let s_pts: Vec<(f64, f64)> = (0..=96)
        .map(|i| {
            let t = i as f64 / 96.0;
            let a = t * TAU * 3.0;
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - ((a - st.phase).sin() + (a - st.phase + phi_xo).sin()) * 16.0)
        })
        .collect();
    ss.polyline(&s_pts, false);
    sum_layers.push(stroke_layer(s1.finish(), pal.blue, 1.4, 0.65));
    sum_layers.push(stroke_layer(s2.finish(), pal.violet, 1.4, 0.65));
    sum_layers.push(stroke_layer(ss.finish(), col, 2.5, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 800.0).ln() / (6000.0_f64 / 800.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 18.0) / 22.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(-6.0), fy(0.0)], &[fx(1200.0), fx(2200.0), fx(4000.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let f = 800.0 * (6000.0_f64 / 800.0).powf(i as f64 / 110.0);
            let r = f / xo_hz;
            let hp = r.powi(4) / (1.0 + r.powi(4));
            let lp = 1.0 / (1.0 + r.powi(4));
            let phi = TAU * f * (delta_m.abs() / SPEED_OF_SOUND);
            let m = (hp * hp + lp * lp + 2.0 * hp * lp * phi.cos()).max(0.001).sqrt();
            (fx(f), fy(20.0 * m.max(0.06).log10()))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    FrameOut {
        verdict_text: if off_cm.abs() <= 6.0 {
            "On tweeter axis · flat through crossover".into()
        } else {
            format!("{:+.0} cm from tweeter · {db_xo:.1} dB dip @ 2.2 kHz", off_cm)
        },
        verdict_color: col,
        stage_badge: format!("Hand-off 2.2 kHz · {db_xo:+.1} dB"),
        stage_top_label: "EAR HEIGHT (SIDE VIEW)".into(),
        stage_left_label: "FLOOR".into(),
        stage_corner_note: "Tw = Tweeter (highs) · Wf = Woofer (lows)".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{off_cm:+.0} cm from tweeter"),
        sum_badge_color: col,
        sum_readout: format!("{db_xo:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Loudness near hand-off (800 Hz–6 kHz)".into(),
        chart_badge: format!("Gap {:.1} cm", delta_m.abs() * 100.0),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Sitting 25–30 cm too high or low dips voices around 2–3 kHz".into(),
    }
}

pub const EQT_LX: f64 = 290.0;
pub const EQT_RX: f64 = 470.0;
pub const EQT_SPK_Y: f64 = 58.0;
pub const EQT_SEAT_Y_MIN: f64 = 127.0; // ~105°
pub const EQT_SEAT_Y_MAX: f64 = 394.0; // ~30°
pub const EQT_IDEAL_Y: f64 = EQT_SPK_Y + (EQT_RX - EQT_LX) * 0.866_025_4; // exact 60° equilateral apex

/// 60° Sweet-Spot Triangle (ITU-R BS.775 / BS.1116 equilateral layout).
pub fn render_equilateral(st: &LabState, pal: &Pal) -> FrameOut {
    let (lx, ly) = (EQT_LX, EQT_SPK_Y);
    let (rx, ry) = (EQT_RX, EQT_SPK_Y);
    let seat_y = st.eqt_seat_y.clamp(EQT_SEAT_Y_MIN, EQT_SEAT_Y_MAX);
    let mid_x = (lx + rx) * 0.5;
    let span_deg = 2.0 * ((rx - mid_x) / (seat_y - ly)).atan().to_degrees();
    let eq_y = EQT_IDEAL_Y;
    let err = (span_deg - 60.0).abs();
    let col = if err <= 6.0 {
        pal.green
    } else if err <= 16.0 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(28.0, 24.0, STAGE_W - 28.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Ideal 60° ghost equilateral triangle
    let mut ideal = SvgBuf::new();
    ideal.dashed_line(lx, ly, mid_x, eq_y, 5.0, 4.0);
    ideal.dashed_line(rx, ry, mid_x, eq_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(ideal.finish(), pal.green, 1.4, 0.55));

    // Active triangle
    let mut tri = SvgBuf::new();
    tri.line(lx, ly, rx, ry);
    tri.line(lx, ly, mid_x, seat_y);
    tri.line(rx, ry, mid_x, seat_y);
    stage_layers.push(stroke_layer(tri.finish(), col, 2.4, 0.92));

    let nodes = vec![
        stage_node(0, lx, ly, 34.0, 34.0, "L", pal.blue, st.phase.sin() * 0.3, 1.0),
        stage_node(0, rx, ry, 34.0, 34.0, "R", pal.red, st.phase.sin() * 0.3, 1.0),
        stage_node(2, mid_x, seat_y, 30.0, 30.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(mid_x, (seat_y - 40.0).max(24.0), format!("{span_deg:.0}° span"), col),
        stage_pill(mid_x + 76.0, eq_y, "Ideal 60°", pal.green),
    ];

    // Sum ribbon: soundstage fill density across L -> Center -> R (hole appears when > 75°!)
    let mut sum_layers = sum_axis_layers(pal);
    let hole = ((span_deg - 66.0) / 38.0).clamp(0.0, 0.85);
    let narrow = ((56.0 - span_deg) / 36.0).clamp(0.0, 0.72);
    let stage_pts: Vec<(f64, f64)> = (0..=80)
        .map(|i| {
            let u = i as f64 / 80.0;
            let c_dist = (u - 0.5).abs() * 2.0; // 0 center, 1 edges
            let edge_drop = if c_dist > (1.0 - narrow * 0.65) { 0.45 } else { 0.0 };
            let center_dip = hole * (-c_dist * c_dist * 4.5).exp();
            let h = (0.85 - center_dip - edge_drop).clamp(0.12, 1.0);
            (14.0 + u * (MINI_W - 28.0), MINI_H * 0.84 - h * (MINI_H * 0.68))
        })
        .collect();
    let mut sp = SvgBuf::with_capacity(512);
    sp.polyline(&stage_pts, false);
    sum_layers.push(stroke_layer(sp.finish(), col, 2.8, 1.0));

    // Chart: image quality score across 25°..105°
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |deg: f64| cx0 + (deg - 25.0) / 80.0 * (cx1 - cx0);
    let fy = |sc: f64| cy1 - (sc / 100.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(50.0), fy(100.0)], &[fx(45.0), fx(60.0), fx(85.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=80)
        .map(|i| {
            let a = 25.0 + i as f64;
            let sc = 100.0 * (-(a - 60.0).powi(2) / 620.0).exp();
            (fx(a), fy(sc))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(512);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), pal.green, 2.1, 1.0));
    let mut dot = SvgBuf::new();
    let sc_now = 100.0 * (-(span_deg - 60.0).powi(2) / 620.0).exp();
    dot.circle(fx(span_deg.clamp(25.0, 105.0)), fy(sc_now), 4.6, 16);
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    let verdict = if err <= 6.0 {
        format!("Sweet spot · {span_deg:.0}° equilateral triangle")
    } else if span_deg < 60.0 {
        format!("Too narrow ({span_deg:.0}°) · cramped soundstage")
    } else {
        format!("Too wide ({span_deg:.0}°) · hollow gap in center")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("Angle {span_deg:.0}°"),
        stage_top_label: "EQUAL-SIDED TRIANGLE".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Best spot: all 3 sides equal (60°)".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if hole > 0.3 {
            "Center hole opening"
        } else if narrow > 0.25 {
            "Narrow stage"
        } else {
            "Solid image"
        }
        .into(),
        sum_badge_color: col,
        sum_readout: format!("{sc_now:.0} / 100"),
        sum_readout_color: col,
        chart_title: "Stereo width score (25°–105°)".into(),
        chart_badge: format!("{span_deg:.0}°"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Distance between L & R should roughly match distance to your seat".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span_at(y: f64) -> f64 {
        let clamped = y.clamp(EQT_SEAT_Y_MIN, EQT_SEAT_Y_MAX);
        2.0 * (((EQT_RX - EQT_LX) * 0.5) / (clamped - EQT_SPK_Y)).atan().to_degrees()
    }

    #[test]
    fn equilateral_stage_reaches_narrow_ideal_and_wide_angles() {
        assert!((span_at(EQT_SEAT_Y_MAX) - 30.0).abs() < 0.5);
        assert!((span_at(305.3) - 40.0).abs() < 0.5);
        assert!((span_at(EQT_IDEAL_Y) - 60.0).abs() < 0.1);
        assert!((span_at(148.0) - 90.0).abs() < 0.1);
        assert!((span_at(EQT_SEAT_Y_MIN) - 105.0).abs() < 0.5);
    }
}
