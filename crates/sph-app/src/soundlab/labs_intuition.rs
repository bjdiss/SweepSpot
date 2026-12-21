//! Labs 30–31: Decibel & Power Trap (why +3 dB != 2× louder) and Critical Distance
//! (why turning the volume down never fixes an echoey room).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

pub const CD_SPK_X: f64 = 104.0;
pub const CD_MIN_M: f64 = 0.5;
pub const CD_MAX_M: f64 = 4.6;
pub const CD_X1: f64 = STAGE_W - 64.0;

pub(super) fn cd_dist_to_x(d_m: f64) -> f64 {
    let t = (d_m.clamp(CD_MIN_M, CD_MAX_M) - CD_MIN_M) / (CD_MAX_M - CD_MIN_M);
    CD_SPK_X + 46.0 + t * (CD_X1 - CD_SPK_X - 46.0)
}

pub(super) fn cd_x_to_dist(px: f64) -> f64 {
    let t = ((px - (CD_SPK_X + 46.0)) / (CD_X1 - CD_SPK_X - 46.0)).clamp(0.0, 1.0);
    CD_MIN_M + t * (CD_MAX_M - CD_MIN_M)
}

/// Exact power dB gain relative to 10 W baseline plus psychoacoustic loudness multiplier (+10 dB ≈ 2×).
pub(super) fn db_and_loudness(watts: f64, spk_mode: i32) -> (f64, f64) {
    let bonus = match spk_mode {
        1 => 3.01, // 2 uncorrelated / music speakers (+3 dB)
        2 => 6.02, // 2 identical coherent waves in phase (+6 dB)
        _ => 0.0,
    };
    let delta_db = 10.0 * (watts.max(1.0) / 10.0).log10() + bonus;
    let loudness_x = 2.0_f64.powf(delta_db / 10.0);
    (delta_db, loudness_x)
}

/// Exact critical distance (m) for room volume `V` (m³), `RT60` (s), and directivity `Q`.
pub(super) fn critical_distance_m(vol_m3: f64, rt60_s: f64) -> f64 {
    let q = 2.5_f64;
    0.057 * (q * vol_m3 / rt60_s.max(0.1)).sqrt()
}

/// Lab 30: Decibel & Power Trap — watts grow exponentially while perceived loudness creeps.
pub fn render_db_power(st: &LabState, pal: &Pal) -> FrameOut {
    let watts = st.db_watts.clamp(10.0, 1000.0);
    let spk_mode = st.db_spk_mode.clamp(0, 2);
    let (delta_db, loud_x) = db_and_loudness(watts, spk_mode);
    let col = if watts >= 500.0 {
        pal.red
    } else if watts >= 95.0 {
        pal.amber
    } else {
        pal.green
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(32.0, 28.0, STAGE_W - 32.0, STAGE_H - 28.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Three dramatic side-by-side horizontal progress bars (Watts vs dB vs Perceived loudness)
    let (bx0, bx1) = (176.0, STAGE_W - 110.0);
    let bw = bx1 - bx0;
    let draw_bar = |layers: &mut Vec<crate::LearningLayer>, y: f64, frac: f64, c: slint::Color| {
        let mut tr = SvgBuf::new();
        tr.line(bx0, y, bx1, y);
        layers.push(stroke_layer(tr.finish(), pal.grid_strong, 18.0, 1.0));
        let mut fl = SvgBuf::new();
        fl.line(bx0, y, bx0 + frac.clamp(0.015, 1.0) * bw, y);
        layers.push(stroke_layer(fl.finish(), c, 18.0, 0.94));
    };
    draw_bar(&mut stage_layers, 118.0, watts / 1000.0, pal.red);
    draw_bar(&mut stage_layers, 212.0, (delta_db / 26.0).clamp(0.0, 1.0), pal.blue);
    draw_bar(&mut stage_layers, 306.0, (loud_x / 6.1).clamp(0.0, 1.0), col);

    // Reference tick at 100 W (= 2× loudness) on watts bar, 10 dB on dB bar, 2× on loudness bar
    let mut ticks = SvgBuf::new();
    ticks.dashed_line(bx0 + 0.10 * bw, 96.0, bx0 + 0.10 * bw, 140.0, 3.0, 3.0);
    ticks.dashed_line(bx0 + (10.0 / 26.0) * bw, 190.0, bx0 + (10.0 / 26.0) * bw, 234.0, 3.0, 3.0);
    ticks.dashed_line(bx0 + (2.0 / 6.1) * bw, 284.0, bx0 + (2.0 / 6.1) * bw, 328.0, 3.0, 3.0);
    stage_layers.push(stroke_layer(ticks.finish(), pal.faint, 1.3, 0.9));

    let pulse = st.phase.sin() * (0.18 + 0.12 * loud_x.min(4.0));
    let mut nodes = vec![stage_node(0, 74.0, 376.0, 34.0, 34.0, "1", pal.blue, pulse, 1.0)];
    if spk_mode >= 1 {
        nodes.push(stage_node(
            0,
            132.0,
            376.0,
            34.0,
            34.0,
            "2",
            if spk_mode == 2 { pal.violet } else { pal.amber },
            if spk_mode == 2 { pulse } else { (st.phase + 1.9).sin() * 0.25 },
            1.0,
        ));
    }

    let mode_lbl = match spk_mode {
        1 => "2 speakers · music (+3 dB)",
        2 => "2 speakers · in phase (+6 dB)",
        _ => "1 speaker (baseline)",
    };
    let pills = vec![
        stage_pill(104.0, 118.0, "Amp power", pal.red),
        stage_pill(bx1 + 52.0, 118.0, format!("{watts:.0} W"), pal.red),
        stage_pill(104.0, 212.0, "Decibel gain", pal.blue),
        stage_pill(bx1 + 52.0, 212.0, format!("+{delta_db:.1} dB"), pal.blue),
        stage_pill(104.0, 306.0, "How loud", col),
        stage_pill(bx1 + 52.0, 306.0, format!("{loud_x:.2}×"), col),
        stage_pill(STAGE_W * 0.56, 376.0, mode_lbl, if spk_mode == 2 { pal.violet } else { pal.amber }),
    ];

    // Sum ribbon: baseline wave (dashed) vs current loudness wave
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wb, mut wc) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 10.0, 2.5, st.phase, 84, true);
    wc.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, (10.0 * loud_x).clamp(10.0, 42.0), 2.5, st.phase, 84, false);
    sum_layers.push(stroke_layer(wb.finish(), pal.muted, 1.5, 0.7));
    sum_layers.push(stroke_layer(wc.finish(), col, 2.6, 1.0));

    // Chart: linear watts (10..1000 W) vs perceived loudness multiplier (1×..6×)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |w: f64| cx0 + (w - 10.0) / 990.0 * (cx1 - cx0);
    let fy = |l: f64| cy1 - ((l - 0.8) / 5.4).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(1.0), fy(2.0), fy(4.0)], &[fx(100.0), fx(500.0), fx(1000.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let w = 10.0 + (i as f64 / 100.0) * 990.0;
            (fx(w), fy(db_and_loudness(w, spk_mode).1))
        })
        .collect();
    let mut cp = SvgBuf::new();
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.3, 1.0));
    let mut dot = SvgBuf::new();
    dot.circle(fx(watts), fy(loud_x), 4.6, 16);
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    FrameOut {
        verdict_text: format!("{watts:.0} W ({:.0}× baseline) feels only {loud_x:.2}× as loud", watts / 10.0),
        verdict_color: col,
        stage_badge: format!("+{delta_db:.1} dB · {loud_x:.2}× loud"),
        stage_top_label: "WHY WATTS LIE".into(),
        stage_left_label: "10 W = 1×".into(),
        stage_corner_note: "10× watts = +10 dB ≈ 2× perceived loudness".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{:.0}× power", watts / 10.0),
        sum_badge_color: pal.red,
        sum_readout: format!("{loud_x:.2}×"),
        sum_readout_color: col,
        chart_title: "Loudness vs. linear watts (10–1,000 W)".into(),
        chart_badge: format!("+{delta_db:.1} dB"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Doubling amp power adds only +3 dB; doubling perceived loudness takes 10× watts".into(),
    }
}

/// Lab 31: Critical Distance — why turning the volume down never fixes room echo.
pub fn render_critical_dist(st: &LabState, pal: &Pal) -> FrameOut {
    let dist_m = st.cd_dist_m.clamp(CD_MIN_M, CD_MAX_M);
    let rt60 = st.cd_rt60_s.clamp(0.20, 1.10);
    let vol_cut = if st.cd_quiet { -10.0 } else { 0.0 };
    let d_c = critical_distance_m(70.0, rt60);
    let dir_db = vol_cut - 20.0 * dist_m.log10();
    let rev_db = vol_cut - 20.0 * d_c.log10();
    let dr_db = dir_db - rev_db; // INVARIANT under volume changes!
    let col = if dr_db > 3.0 {
        pal.green
    } else if dr_db > -2.5 {
        pal.amber
    } else {
        pal.red
    };

    let seat_x = cd_dist_to_x(dist_m);
    let dc_x = cd_dist_to_x(d_c);
    let mid_y = STAGE_H * 0.50;

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(42.0, 42.0, STAGE_W - 42.0, STAGE_H - 42.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Diffuse room-echo background wash (uniform across the entire room!)
    let mut rev_box = SvgBuf::new();
    rev_box.rect(42.0, 42.0, STAGE_W - 84.0, STAGE_H - 84.0);
    let rev_alpha = ((rt60 / 1.1) * 0.24 * if st.cd_quiet { 0.65 } else { 1.0 }).clamp(0.05, 0.28) as f32;
    stage_layers.push(fill_layer(rev_box.finish(), pal.red, rev_alpha));

    // Direct expanding waves fading with distance
    let clip = (42.0, 42.0, STAGE_W - 42.0, STAGE_H - 42.0);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 110.0;
    for k in 0..5 {
        let r = travel + k as f64 * 110.0;
        let alpha = ((1.0 - r / 580.0) * 0.72 * if st.cd_quiet { 0.6 } else { 1.0 }).clamp(0.06, 0.72) as f32;
        let mut wr = SvgBuf::new();
        wr.circle_clipped(CD_SPK_X, mid_y, r, 64, false, clip);
        stage_layers.push(stroke_layer(wr.finish(), pal.blue, 2.0, alpha));
    }

    // Critical distance divider line
    let mut dcl = SvgBuf::new();
    dcl.dashed_line(dc_x, 46.0, dc_x, STAGE_H - 46.0, 5.0, 4.0);
    stage_layers.push(stroke_layer(dcl.finish(), pal.amber, 2.0, 0.92));

    let nodes = vec![
        stage_node(0, CD_SPK_X, mid_y, 38.0, 38.0, "Spk", pal.blue, st.phase.sin() * 0.35, 1.0),
        stage_node(2, seat_x, mid_y, 30.0, 30.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(dc_x, 62.0, format!("Equal point: {d_c:.2} m"), pal.amber),
        stage_pill(seat_x, mid_y - 38.0, format!("{dist_m:.2} m · Direct {dr_db:+.1} dB vs echo"), col),
        stage_pill(
            STAGE_W * 0.5,
            STAGE_H - 60.0,
            if st.cd_quiet {
                "Volume −10 dB: BOTH drop equally (same echo ratio!)"
            } else {
                "Red echo fills the room evenly · Blue direct fades with distance"
            },
            if st.cd_quiet { pal.amber } else { pal.muted },
        ),
    ];

    // Sum ribbon: Direct vs Echo level at current seat
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wd, mut wr) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let scale = if st.cd_quiet { 0.48 } else { 1.0 };
    let a_dir = (24.0 * 10.0_f64.powf((dir_db - vol_cut) / 20.0) * scale).clamp(4.0, 38.0);
    let a_rev = (24.0 * 10.0_f64.powf((rev_db - vol_cut) / 20.0) * scale).clamp(4.0, 38.0);
    wd.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, a_dir, 2.5, st.phase, 84, false);
    wr.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, a_rev, 3.8, st.phase * 1.4, 84, true);
    sum_layers.push(stroke_layer(wr.finish(), pal.red, 1.8, 0.85));
    sum_layers.push(stroke_layer(wd.finish(), pal.blue, 2.4, 0.96));

    // Chart: Direct (-6 dB/doubling) vs flat Room Echo across 0.5..4.6 m
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |d: f64| cx0 + (d / CD_MIN_M).ln() / (CD_MAX_M / CD_MIN_M).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 24.0) / 34.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0)], &[fx(1.0), fx(2.0), fx(4.0)], pal);
    let d_pts: Vec<(f64, f64)> = (0..=60)
        .map(|i| {
            let d = CD_MIN_M * (CD_MAX_M / CD_MIN_M).powf(i as f64 / 60.0);
            (fx(d), fy(vol_cut - 20.0 * d.log10()))
        })
        .collect();
    let mut dp = SvgBuf::new();
    dp.polyline(&d_pts, false);
    let mut rp = SvgBuf::new();
    rp.dashed_line(cx0, fy(rev_db), cx1, fy(rev_db), 4.0, 3.0);
    let mut dot = SvgBuf::new();
    dot.circle(fx(dist_m), fy(dir_db), 4.5, 16);
    chart_layers.push(stroke_layer(rp.finish(), pal.red, 2.0, 0.92));
    chart_layers.push(stroke_layer(dp.finish(), pal.blue, 2.2, 0.96));
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    let verdict = if dr_db > 3.0 {
        format!("Inside clear zone · direct beats echo by {dr_db:+.1} dB")
    } else if dr_db < -2.5 {
        format!("Echo dominates! Room wash is {:.1} dB louder than speaker", -dr_db)
    } else {
        format!("Right at balance point ({d_c:.2} m) · direct ≈ echo")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("RT60 {rt60:.2} s · d_c = {d_c:.2} m"),
        stage_top_label: "DIRECT VS. ROOM ECHO".into(),
        stage_left_label: "SPEAKER".into(),
        stage_corner_note: "Turning down volume never reduces echo ratio".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if st.cd_quiet { "Volume −10 dB" } else { "Full volume" }.into(),
        sum_badge_color: col,
        sum_readout: format!("{dr_db:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Direct vs. echo loudness (0.5–4.6 m)".into(),
        chart_badge: format!("D/R {dr_db:+.1} dB"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Sit closer or add absorption to beat echo — lowering volume changes nothing".into(),
    }
}
