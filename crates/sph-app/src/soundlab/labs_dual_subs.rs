//! Lab 2: Two Subs vs. One (exact Welti-Devantier cosine modal summation).

use std::f64::consts::PI;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};
use crate::LearningNode;

fn sub_sources(count: i32) -> Vec<(f64, f64)> {
    match count {
        1 => vec![(0.5, 0.04)],
        2 => vec![(0.5, 0.04), (0.5, 0.96)],
        _ => vec![(0.5, 0.04), (0.5, 0.96), (0.04, 0.5), (0.96, 0.5)],
    }
}

/// Exact normalized modal amplitude driven by a set of wall-midpoint subwoofers at `(u, v)`.
/// Combines uniform background/higher-mode energy in quadrature with the driven axial modes
/// so antinodes are loud at BOTH front and back walls and nodes dip at zero-crossings.
fn modal_excitation(sources: &[(f64, f64)], mode_n: f64, u: f64, v: f64) -> f64 {
    let k = sources.len() as f64;
    let mut sum_y = 0.0;
    let mut sum_x = 0.0;
    for &(sx, sy) in sources {
        sum_y += (mode_n * PI * sy).cos();
        sum_x += (PI * sx).cos();
    }
    let drive_y = sum_y / k;
    let drive_x = sum_x / k;
    let mode_y = drive_y * (mode_n * PI * v).cos();
    let mode_x = 0.45 * drive_x * (PI * u).cos();
    // Background energy floor (0.36) in quadrature with resonant standing wave (0..0.93).
    (0.36_f64 * 0.36 + mode_y * mode_y + mode_x * mode_x).sqrt()
}

fn seat_variation_db(sources: &[(f64, f64)], mode_n: f64, u_seat: f64) -> Vec<f64> {
    (0..=40)
        .map(|i| {
            let v = 0.06 + (i as f64 / 40.0) * 0.88;
            let amp = modal_excitation(sources, mode_n, u_seat, v).max(0.08);
            20.0 * (amp / 0.56).log10()
        })
        .collect()
}

pub fn render_dual_subs(st: &LabState, pal: &Pal) -> FrameOut {
    let count = st.s_count.clamp(1, 3);
    let mode_n = st.s_mode.clamp(1, 3) as f64;
    let is_odd = (mode_n as usize) % 2 == 1;
    let sources = sub_sources(count);
    let single_src = sub_sources(1);
    let room_l = 5.4;
    let base_freq = mode_n * SPEED_OF_SOUND / (2.0 * room_l);
    let (seat_u, seat_v) = (st.s_seat_u, st.s_seat_v);
    let (x0, x1, y0, y1) = (110.0, STAGE_W - 110.0, 44.0, STAGE_H - 44.0);
    let (nx0, nx1, ny0, ny1) = (x0 / STAGE_W, x1 / STAGE_W, y0 / STAGE_H, y1 / STAGE_H);
    let osc = st.phase.cos();

    // True modal cancellation field: standing wave peaks at BOTH walls and drops straight to 0 when cancelled!
    let k_s = sources.len() as f64;
    let drive_y: f64 = sources.iter().map(|&(_, sy)| (mode_n * PI * sy).cos()).sum::<f64>() / k_s;
    let field = new_field_image(190, 110, |nx, ny| {
        if nx < nx0 || nx > nx1 || ny < ny0 || ny > ny1 {
            return blend_rgb(pal.mirror_bg, pal.blue, 0.0);
        }
        let v = (ny - ny0) / (ny1 - ny0);
        if drive_y.abs() < 0.05 {
            blend_rgb(pal.bg, pal.green, 0.22)
        } else {
            let signed = drive_y * (mode_n * PI * v).cos() * osc;
            blend_rgb(pal.bg, if signed >= 0.0 { pal.red } else { pal.blue }, (signed.abs() * 0.52).clamp(0.0, 0.54))
        }
    });

    let mut stage_layers = Vec::new();
    let mut room_box = SvgBuf::new();
    room_box.rect(x0, y0, x1 - x0, y1 - y0);
    stage_layers.push(stroke_layer(room_box.finish(), pal.wall, 3.0, 1.0));
    let mut grid = SvgBuf::new();
    grid.grid(x0, y0, x1, y1, (x1 - x0) / 6.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let mut nodes: Vec<LearningNode> = sources
        .iter()
        .enumerate()
        .map(|(i, &(sx, sy))| {
            let lbl = match count {
                1 => "Sub",
                2 => {
                    if i == 0 {
                        "S1"
                    } else {
                        "S2"
                    }
                }
                _ => ["F", "B", "L", "R"][i],
            };
            stage_node(5, x0 + sx * (x1 - x0), y0 + sy * (y1 - y0), 34.0, 34.0, lbl, pal.violet, osc, 1.0)
        })
        .collect();
    let (seat_px, seat_py) = (x0 + seat_u * (x1 - x0), y0 + seat_v * (y1 - y0));
    nodes.push(stage_node(2, seat_px, seat_py, 26.0, 26.0, "Seat", pal.green, 0.0, 1.0));

    let dbs = seat_variation_db(&sources, mode_n, seat_u);
    let single_dbs = seat_variation_db(&single_src, mode_n, seat_u);
    let spread =
        dbs.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - dbs.iter().cloned().fold(f64::INFINITY, f64::min);
    let sum_col = if spread < 3.0 {
        pal.green
    } else if spread < 10.0 {
        pal.amber
    } else {
        pal.red
    };

    // Sum ribbon: exact modal excitation at seat (S1 contribution, opposing sub contribution, combined level)
    let seat_exc = (modal_excitation(&sources, mode_n, seat_u, seat_v) / 0.56).clamp(0.25, 2.0);
    let mut sum_layers = sum_axis_layers(pal);
    let (mut w1, mut w2, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    w1.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 20.0, 2.0, st.phase, 90, false);
    if count >= 2 {
        let p_opp = if drive_y.abs() < 0.05 { PI } else { 0.0 };
        w2.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 20.0, 2.0, st.phase + p_opp, 90, true);
        sum_layers.push(stroke_layer(w2.finish(), pal.red, 1.4, 0.72));
    }
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, (18.0 * seat_exc).clamp(6.0, 38.0), 2.0, st.phase, 90, false);
    sum_layers.push(stroke_layer(w1.finish(), pal.violet, 1.5, 0.72));
    sum_layers.push(stroke_layer(ws.finish(), sum_col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |t: f64| cx0 + t * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 18.0) / 26.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(0.25), fx(0.5), fx(0.75)], pal);
    if count >= 2 {
        let ref_pts: Vec<(f64, f64)> = single_dbs
            .iter()
            .enumerate()
            .map(|(i, &d)| (fx(i as f64 / (single_dbs.len() - 1) as f64), fy(d)))
            .collect();
        let mut rp = SvgBuf::with_capacity(512);
        rp.polyline(&ref_pts, true);
        chart_layers.push(stroke_layer(rp.finish(), pal.muted, 1.3, 0.6));
    }
    let pts: Vec<(f64, f64)> =
        dbs.iter().enumerate().map(|(i, &d)| (fx(i as f64 / (dbs.len() - 1) as f64), fy(d))).collect();
    let mut cp = SvgBuf::with_capacity(512);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), sum_col, 2.3, 1.0));
    let u_seat = ((seat_v - 0.06) / 0.88).clamp(0.0, 1.0);
    let s_idx = (u_seat * (dbs.len() - 1) as f64).round() as usize;
    let mut dot = SvgBuf::new();
    dot.circle(fx(u_seat), fy(dbs[s_idx]), 4.5, 16);
    chart_layers.push(fill_layer(dot.finish(), sum_col, 1.0));

    let label = match count {
        1 => "1 Sub (front)",
        2 => "2 Subs (front + back)",
        _ => "4 Subs (all wall mids)",
    };
    let verdict = if drive_y.abs() < 0.05 {
        format!("Boomy wave cancelled everywhere · {spread:.1} dB spread")
    } else if count == 2 && !is_odd {
        "2nd note still sloshes · 2 subs cancel odd notes only".into()
    } else {
        format!("Uneven bass across seats · {spread:.1} dB spread")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: sum_col,
        stage_badge: format!("{label} · {base_freq:.0} Hz"),
        stage_top_label: "FRONT WALL".into(),
        stage_left_label: "SIDE".into(),
        stage_corner_note: if drive_y.abs() < 0.05 {
            "Green room = even bass at every seat"
        } else {
            "Dashed gray = 1 sub for comparison"
        }
        .into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: vec![stage_pill(seat_px, seat_py - 28.0, format!("{:+.1} dB", dbs[s_idx]), sum_col)],
        sum_layers,
        sum_badge: format!("Mode drive {:.0}%", drive_y.abs() * 100.0),
        sum_badge_color: sum_col,
        sum_readout: format!("±{:.1} dB", spread * 0.5),
        sum_readout_color: sum_col,
        chart_title: "Seat-to-seat bass (front → back)".into(),
        chart_badge: format!("{spread:.1} dB spread"),
        chart_badge_color: sum_col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Opposite wall midpoints cancel odd length modes mathematically".into(),
    }
}
