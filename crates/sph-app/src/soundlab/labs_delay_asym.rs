//! Labs 26–27: Sub Delay vs. Distance (hidden filter lag) and Asymmetric Side Walls.

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

pub const SD_MIN_M: f64 = -1.5;
pub const SD_MAX_M: f64 = 2.0;
pub const SD_X0: f64 = 120.0;
pub const SD_X1: f64 = 660.0;
pub const AS_WALL_L_X: f64 = 110.0;
pub const AS_WALL_R_MIN: f64 = 584.0;
pub const AS_WALL_R_MAX: f64 = 710.0;
pub const AS_SPK_L_MIN: f64 = 155.0;
pub const AS_SPK_L_MAX: f64 = 300.0;

pub(super) fn sd_sub_x(dist_m: f64) -> f64 {
    let t = (dist_m.clamp(SD_MIN_M, SD_MAX_M) - SD_MIN_M) / (SD_MAX_M - SD_MIN_M);
    SD_X0 + 110.0 + t * (SD_X1 - SD_X0 - 220.0)
}

pub(super) fn sd_x_to_dist(px: f64) -> f64 {
    let t = ((px - (SD_X0 + 110.0)) / (SD_X1 - SD_X0 - 220.0)).clamp(0.0, 1.0);
    SD_MIN_M + t * (SD_MAX_M - SD_MIN_M)
}

/// Lab 26: Sub Delay vs. Distance (why tape measures miss low-pass filter & DSP lag).
pub fn render_sub_delay(st: &LabState, pal: &Pal) -> FrameOut {
    let dist_m = st.sd_dist_m.clamp(SD_MIN_M, SD_MAX_M);
    let lag_ms = st.sd_lag_ms.clamp(0.0, 15.0);
    let matched = st.sd_matched;
    let xo_hz = 80.0;
    let travel_ms = dist_m / (SPEED_OF_SOUND * 0.001); // sub arrival minus main arrival from tape
    let raw_diff_ms = travel_ms + lag_ms;
    // Tape-only mode compensates ONLY travel_ms, leaving lag_ms behind!
    let err_ms = if matched { 0.0 } else { lag_ms };
    let phi_xo = TAU * xo_hz * (err_ms * 0.001);
    // At an LR24 crossover both drivers sit at -6 dB (0.5), so matched alignment sums to 0.0 dB flat.
    let sum_amp = 0.5 * (1.0 + 1.0 + 2.0 * phi_xo.cos()).max(0.001).sqrt();
    let sum_db = 20.0 * sum_amp.max(0.04).log10();
    let col = if err_ms.abs() <= 1.2 {
        pal.green
    } else if err_ms.abs() <= 3.5 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(32.0, 28.0, STAGE_W - 32.0, STAGE_H - 28.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Top half: physical distance comparison (Main fixed at center, Sub draggable closer/farther)
    let main_x = sd_sub_x(0.0);
    let sub_x = sd_sub_x(dist_m);
    let mut track_d = SvgBuf::new();
    track_d.dashed_line(SD_X0 + 80.0, 108.0, SD_X1 - 80.0, 108.0, 4.0, 4.0);
    stage_layers.push(stroke_layer(track_d.finish(), pal.grid_strong, 1.4, 1.0));
    let nodes = vec![
        stage_node(0, main_x, 76.0, 32.0, 32.0, "Main", pal.blue, st.phase.sin() * 0.25, 1.0),
        stage_node(5, sub_x, 146.0, 36.0, 36.0, "Sub", pal.violet, (st.phase - phi_xo).sin() * 0.25, 1.0),
    ];

    // Bottom half: stacked arrival-time race bars (0..22 ms)
    let (bx0, bx1) = (130.0, STAGE_W - 60.0);
    let max_ms = 22.0;
    let tx = |ms: f64| bx0 + (ms / max_ms).clamp(0.0, 1.0) * (bx1 - bx0);
    let (y_m, y_s) = (276.0, 344.0);
    let base_travel = 6.0;
    let main_wait = if matched { raw_diff_ms.max(0.0) } else { travel_ms.max(0.0) };
    let sub_wait = if matched { (-raw_diff_ms).max(0.0) } else { (-travel_ms).max(0.0) };
    let main_total = base_travel + main_wait;
    let sub_total = (base_travel + travel_ms).max(1.0) + lag_ms + sub_wait;

    let mut axes = SvgBuf::new();
    axes.line(bx0, y_m - 26.0, bx0, y_s + 28.0);
    for t in [5.0, 10.0, 15.0, 20.0] {
        axes.dashed_line(tx(t), y_m - 22.0, tx(t), y_s + 22.0, 3.0, 3.0);
    }
    stage_layers.push(stroke_layer(axes.finish(), pal.grid_strong, 1.1, 0.9));

    let bar_h = 24.0;
    let mut b_m = SvgBuf::new();
    b_m.rect(bx0, y_m - bar_h * 0.5, tx(base_travel) - bx0, bar_h);
    stage_layers.push(fill_layer(b_m.finish(), pal.blue, 0.85));
    if main_wait > 0.05 {
        let mut bm_w = SvgBuf::new();
        bm_w.rect(tx(base_travel), y_m - bar_h * 0.5, tx(main_total) - tx(base_travel), bar_h);
        stage_layers.push(fill_layer(bm_w.finish(), pal.green, 0.72));
    }
    let sub_tr_end = (base_travel + travel_ms).max(1.0);
    let mut b_s = SvgBuf::new();
    b_s.rect(bx0, y_s - bar_h * 0.5, tx(sub_tr_end) - bx0, bar_h);
    stage_layers.push(fill_layer(b_s.finish(), pal.violet, 0.82));
    if lag_ms > 0.05 {
        let mut b_lag = SvgBuf::new();
        b_lag.rect(tx(sub_tr_end), y_s - bar_h * 0.5, tx(sub_tr_end + lag_ms) - tx(sub_tr_end), bar_h);
        stage_layers.push(fill_layer(b_lag.finish(), pal.red, 0.85));
    }
    if sub_wait > 0.05 {
        let mut bs_w = SvgBuf::new();
        bs_w.rect(tx(sub_tr_end + lag_ms), y_s - bar_h * 0.5, tx(sub_total) - tx(sub_tr_end + lag_ms), bar_h);
        stage_layers.push(fill_layer(bs_w.finish(), pal.green, 0.72));
    }
    let mut mark = SvgBuf::new();
    mark.dashed_line(tx(main_total), y_m - 26.0, tx(main_total), y_s + 26.0, 4.0, 3.0);
    stage_layers.push(stroke_layer(mark.finish(), col, 1.8, 0.9));

    let pills = vec![
        stage_pill(
            sub_x,
            190.0,
            if dist_m.abs() < 0.05 {
                "Same distance".into()
            } else if dist_m < 0.0 {
                format!("{:.1} m closer ({travel_ms:.1} ms)", -dist_m)
            } else {
                format!("{dist_m:.1} m farther (+{travel_ms:.1} ms)")
            },
            pal.violet,
        ),
        stage_pill(
            (tx(sub_tr_end) + tx(sub_tr_end + lag_ms)) * 0.5,
            y_s + 30.0,
            format!("Filter + DSP lag: {lag_ms:.1} ms"),
            pal.red,
        ),
        stage_pill(
            bx0 + 60.0,
            y_m - 30.0,
            if matched { "Aligned at ears!".into() } else { format!("Sub arrives {err_ms:+.1} ms late") },
            col,
        ),
        stage_pill(78.0, y_m, "Main", pal.blue),
        stage_pill(78.0, y_s, "Sub", pal.violet),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wm, mut ws, mut wsum) =
        (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wm.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.5, st.phase, 90, false);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.5, st.phase - phi_xo, 90, true);
    let pts: Vec<(f64, f64)> = (0..=90)
        .map(|i| {
            let t = i as f64 / 90.0;
            let a = t * TAU * 2.5;
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - ((a - st.phase).sin() + (a - st.phase + phi_xo).sin()) * 17.0)
        })
        .collect();
    wsum.polyline(&pts, false);
    sum_layers.push(stroke_layer(wm.finish(), pal.blue, 1.5, 0.65));
    sum_layers.push(stroke_layer(ws.finish(), pal.violet, 1.5, 0.65));
    sum_layers.push(stroke_layer(wsum.finish(), col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 40.0).ln() / (160.0_f64 / 40.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 18.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(-6.0), fy(0.0)], &[fx(50.0), fx(80.0), fx(120.0)], pal);
    let xo_curve = |lag_err: f64| -> Vec<(f64, f64)> {
        (0..=90)
            .map(|i| {
                let f = 40.0 * (160.0_f64 / 40.0).powf(i as f64 / 90.0);
                let r = f / xo_hz;
                let hp = r.powi(4) / (1.0 + r.powi(4));
                let lp = 1.0 / (1.0 + r.powi(4));
                let phi = TAU * f * lag_err * 0.001;
                let m = (hp * hp + lp * lp + 2.0 * hp * lp * phi.cos()).max(0.001).sqrt();
                (fx(f), fy(20.0 * m.max(0.05).log10()))
            })
            .collect()
    };
    let (mut tp, mut cp) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    tp.polyline(&xo_curve(lag_ms), true);
    cp.polyline(&xo_curve(err_ms), false);
    chart_layers.push(stroke_layer(tp.finish(), pal.muted, 1.3, 0.62));
    chart_layers.push(stroke_layer(cp.finish(), col, 2.3, 1.0));

    let verdict = if matched {
        format!("Full delay matched · {sum_db:+.1} dB at 80 Hz!")
    } else {
        format!("Tape measure alone misses {lag_ms:.1} ms lag · {sum_db:.1} dB")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: if matched { "Acoustic delay" } else { "Tape only" }.into(),
        stage_top_label: "DISTANCE + FILTER DELAY".into(),
        stage_left_label: "0 ms".into(),
        stage_corner_note: "Red bar = hidden sub filter & DSP delay".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if matched { "In step at 80 Hz".into() } else { format!("{err_ms:.1} ms late") },
        sum_badge_color: col,
        sum_readout: format!("{sum_db:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Crossover sum: tape vs. true delay".into(),
        chart_badge: format!("Off by {err_ms:.1} ms"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!(
            "Total offset = {travel_ms:+.1} ms distance + {lag_ms:.1} ms filter = {raw_diff_ms:+.1} ms"
        ),
    }
}

/// Lab 27: Asymmetric Side Walls (phantom-center pull, uneven bass & early-reflection imbalance).
pub fn render_asymmetric(st: &LabState, pal: &Pal) -> FrameOut {
    let mirror = st.as_mirror;
    let open_r = if mirror { false } else { st.as_open_right };
    let wall_l = AS_WALL_L_X;
    let wall_r = if mirror { STAGE_W - wall_l } else { st.as_wall_r_x.clamp(AS_WALL_R_MIN, AS_WALL_R_MAX) };
    let spk_l_x = st.as_spk_l_x.clamp(AS_SPK_L_MIN, AS_SPK_L_MAX);
    let spk_r_x = if mirror { STAGE_W - spk_l_x } else { STAGE_W - 200.0 };
    let (spk_y, seat_x, seat_y) = (108.0, STAGE_W * 0.5, 344.0);
    let px_per_m = 135.0;

    let d_wl = (spk_l_x - wall_l) / px_per_m;
    let d_wr = if open_r { 3.5 } else { (wall_r - spk_r_x) / px_per_m };
    let bass_l_db = 4.8 * (-d_wl / 0.7).exp();
    let bass_r_db = if open_r { 0.3 } else { 4.8 * (-d_wr / 0.7).exp() };
    let bass_diff_db = (bass_l_db - bass_r_db).abs();

    let refl_l = 0.78_f64;
    let refl_r = if open_r { 0.14 } else { 0.78 };
    let g_lx = 2.0 * wall_l - spk_l_x;
    let hit_ly = spk_y + ((wall_l - g_lx) / (seat_x - g_lx)) * (seat_y - spk_y);
    let extra_l = ((seat_x - g_lx).hypot(seat_y - spk_y) - (seat_x - spk_l_x).hypot(seat_y - spk_y)) / px_per_m;

    let g_rx = 2.0 * wall_r - spk_r_x;
    let hit_ry = spk_y + ((g_rx - wall_r) / (g_rx - seat_x)) * (seat_y - spk_y);
    let extra_r = ((g_rx - seat_x).hypot(seat_y - spk_y) - (spk_r_x - seat_x).hypot(seat_y - spk_y)) / px_per_m;
    let asym_score = (d_wl - d_wr).abs() + bass_diff_db * 0.18;
    let col = if asym_score < 0.18 {
        pal.green
    } else if asym_score < 0.75 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(wall_l, 24.0, wall_r, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut wl = SvgBuf::new();
    wl.rect(wall_l - 8.0, 20.0, 8.0, STAGE_H - 40.0);
    if open_r {
        wl.rect(wall_r, 20.0, 8.0, 110.0);
        wl.rect(wall_r, 310.0, 8.0, STAGE_H - 330.0);
    } else {
        wl.rect(wall_r, 20.0, 8.0, STAGE_H - 40.0);
    }
    stage_layers.push(fill_layer(wl.finish(), pal.wall, 1.0));

    let (mut dir_r, mut ref_l, mut ref_r) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    dir_r.line(spk_l_x, spk_y, seat_x, seat_y);
    dir_r.line(spk_r_x, spk_y, seat_x, seat_y);
    ref_l.dashed_line(spk_l_x, spk_y, wall_l, hit_ly, 4.0, 4.0);
    ref_l.dashed_line(wall_l, hit_ly, seat_x, seat_y, 4.0, 4.0);
    stage_layers.push(stroke_layer(dir_r.finish(), pal.grid_strong, 1.4, 0.8));
    stage_layers.push(stroke_layer(ref_l.finish(), pal.blue, 1.9, 0.85));
    if !open_r {
        ref_r.dashed_line(spk_r_x, spk_y, wall_r, hit_ry, 4.0, 4.0);
        ref_r.dashed_line(wall_r, hit_ry, seat_x, seat_y, 4.0, 4.0);
        stage_layers.push(stroke_layer(ref_r.finish(), pal.red, 1.7, 0.85));
    }

    let pull = ((bass_l_db - bass_r_db) / 8.0).clamp(-0.6, 0.6);
    let nodes = vec![
        stage_node(0, spk_l_x, spk_y, 34.0, 34.0, "L", pal.blue, st.phase.sin() * 0.25, 1.0),
        stage_node(0, spk_r_x, spk_y, 34.0, 34.0, "R", pal.red, st.phase.sin() * 0.25, 1.0),
        stage_node(3, seat_x - pull * 130.0, spk_y, 16.0, 16.0, "Image", col, 0.0, 1.0),
        stage_node(2, seat_x, seat_y, 28.0, 28.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(wall_l + 68.0, hit_ly, format!("L wall {d_wl:.2} m"), pal.blue),
        stage_pill(
            wall_r - 78.0,
            if open_r { 220.0 } else { hit_ry },
            if open_r { "Open side!".into() } else { format!("R wall {d_wr:.2} m") },
            pal.red,
        ),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wl_w, mut wr_w) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wl_w.sine_wave(
        14.0,
        MINI_W - 14.0,
        MINI_H * 0.52,
        18.0 * 10.0_f64.powf(bass_l_db / 20.0),
        2.5,
        st.phase,
        90,
        false,
    );
    wr_w.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0 * 10.0_f64.powf(bass_r_db / 20.0), 2.5, st.phase, 90, true);
    sum_layers.push(stroke_layer(wl_w.finish(), pal.blue, 2.2, 0.9));
    sum_layers.push(stroke_layer(wr_w.finish(), pal.red, 2.2, 0.9));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 60.0).ln() / (4000.0_f64 / 60.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 10.0) / 20.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-6.0), fy(0.0), fy(6.0)], &[fx(120.0), fx(500.0), fx(2000.0)], pal);
    let side_curve = |bass_db: f64, g: f64, del_m: f64| -> Vec<(f64, f64)> {
        (0..=110)
            .map(|i| {
                let f = 60.0 * (4000.0_f64 / 60.0).powf(i as f64 / 110.0);
                let shelf = bass_db / (1.0 + (f / 200.0).powi(2));
                let comb_mix = ((f - 300.0) / 600.0).clamp(0.0, 1.0);
                let phi = TAU * f * del_m / SPEED_OF_SOUND;
                let comb = 20.0 * (1.0 + g * g + 2.0 * g * phi.cos()).max(0.02).sqrt().log10() * 0.45 * comb_mix;
                (fx(f), fy(shelf + comb))
            })
            .collect()
    };
    let (mut pl, mut pr) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    pl.polyline(&side_curve(bass_l_db, refl_l, extra_l), false);
    pr.polyline(&side_curve(bass_r_db, refl_r, extra_r), false);
    chart_layers.push(stroke_layer(pl.finish(), pal.blue, 2.1, 0.94));
    chart_layers.push(stroke_layer(pr.finish(), pal.red, 2.0, 0.90));

    let verdict = if asym_score < 0.18 {
        "Matched walls · L & R bass and image stay balanced".into()
    } else if open_r {
        format!("Open right side · L has +{bass_diff_db:.1} dB more bass!")
    } else {
        format!("Uneven walls · L & R differ by {bass_diff_db:.1} dB in bass")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: if mirror {
            "Mirror lock ON"
        } else if open_r {
            "Open doorway"
        } else {
            "Asymmetric"
        }
        .into(),
        stage_top_label: "LEFT VS. RIGHT WALLS".into(),
        stage_left_label: "L WALL".into(),
        stage_corner_note: "Matching walls keep voices centered & L/R alike".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Bass gap {bass_diff_db:.1} dB"),
        sum_badge_color: col,
        sum_readout: if asym_score < 0.18 { "Balanced".into() } else { "Tilted".into() },
        sum_readout_color: col,
        chart_title: "Left vs. Right response (60–4 kHz)".into(),
        chart_badge: format!("Δ {bass_diff_db:.1} dB bass"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!(
            "L wall {d_wl:.2} m · R side {}",
            if open_r { "open".into() } else { format!("{d_wr:.2} m") }
        ),
    }
}
