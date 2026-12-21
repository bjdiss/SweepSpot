//! Four additional high-impact acoustic labs:
//!   - Corner Loading (free space 4π -> wall -> edge -> corner +9 dB power / +18 dB pressure)
//!   - Subwoofer Crawl (acoustic reciprocity: swapping Sub and Seat gives the exact same curve!)
//!   - Cone Excursion (why tiny speakers hit Xmax at 40 Hz: 4× excursion per octave lower)
//!   - Early vs. Late Echoes (C50 clarity threshold: fused fullness vs. muddy slapback)

use std::f64::consts::{PI, TAU};

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers, waterhouse_power};
use super::state::LabState;
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::FrameOut;

pub const CL_WALL_X: f64 = 120.0;
pub const CL_WALL_Y: f64 = 64.0;
pub const CL_PX_PER_M: f64 = 240.0;

/// Corner Loading: moving from open space -> 1 wall -> corner piles up boundary bass gain.
pub fn render_corner_loading(st: &LabState, pal: &Pal) -> FrameOut {
    let x_m = st.cl_x_m.clamp(0.18, 2.20);
    let y_m = st.cl_y_m.clamp(0.18, 1.35);
    let near_l = x_m < 0.45;
    let near_f = y_m < 0.45;
    let z_m = if st.cl_on_floor { 0.25 } else { 1.05 };
    let walls = near_l as u8 + near_f as u8 + st.cl_on_floor as u8;
    let (space_lbl, gain_db, col) = match walls {
        0 => ("Open air", 0.0, pal.blue),
        1 => ("1 wall", 3.0, pal.green),
        2 => ("Wall + floor / edge", 6.0, pal.amber),
        _ => ("Corner (3 sides)", 9.0, pal.red),
    };
    let sx = CL_WALL_X + x_m * CL_PX_PER_M;
    let sy = CL_WALL_Y + y_m * CL_PX_PER_M;

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(CL_WALL_X, CL_WALL_Y, STAGE_W - 24.0, STAGE_H - 24.0, 0.5 * CL_PX_PER_M);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut wall_f = SvgBuf::new();
    wall_f.rect(CL_WALL_X - 10.0, CL_WALL_Y - 10.0, STAGE_W - CL_WALL_X - 14.0, 10.0);
    wall_f.rect(CL_WALL_X - 10.0, CL_WALL_Y - 10.0, 10.0, STAGE_H - CL_WALL_Y - 14.0);
    stage_layers.push(fill_layer(wall_f.finish(), pal.wall, 1.0));

    // Smooth translucent waves growing stronger as corner boundaries reinforce each other
    let clip = (CL_WALL_X, CL_WALL_Y, STAGE_W - 24.0, STAGE_H - 24.0);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 112.0;
    let mut wr = SvgBuf::with_capacity(1024);
    for k in 0..4 {
        wr.circle_clipped(sx, sy, travel + k as f64 * 112.0, 72, false, clip);
    }
    stage_layers.push(stroke_layer(wr.finish(), col, 1.9 + walls as f32 * 0.45, 0.52));

    let ghost_count = (1u32 << walls) - 1;
    let nodes = vec![stage_node(5, sx, sy, 38.0, 38.0, "Sub", col, st.phase.sin() * 0.5, 1.0)];
    let pills = vec![
        stage_pill(sx, (sy - 38.0).max(CL_WALL_Y + 24.0), format!("{space_lbl} · +{gain_db:.0} dB"), col),
        stage_pill(
            sx,
            sy + 42.0,
            format!("{ghost_count} acoustic mirror{}", if ghost_count == 1 { "" } else { "s" }),
            pal.muted,
        ),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let mut wb = SvgBuf::with_capacity(512);
    let mut wt = SvgBuf::with_capacity(512);
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 12.0, 2.0, st.phase, 90, false);
    wt.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 12.0 * 10.0_f64.powf(gain_db / 20.0), 2.0, st.phase, 90, false);
    sum_layers.push(stroke_layer(wb.finish(), pal.muted, 1.6, 0.45));
    sum_layers.push(stroke_layer(wt.finish(), col, 2.7, 1.0));

    // Exact Waterhouse low-frequency power boost curve (25–200 Hz)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 25.0).ln() / (200.0_f64 / 25.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 6.0) / 18.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(0.0), fy(3.0), fy(6.0), fy(9.0)], &[fx(40.0), fx(80.0), fx(140.0)], pal);
    let mut free_l = SvgBuf::new();
    free_l.dashed_line(cx0, fy(0.0), cx1, fy(0.0), 4.0, 3.0);
    chart_layers.push(stroke_layer(free_l.finish(), pal.muted, 1.1, 0.65));
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 25.0 * (200.0_f64 / 25.0).powf(i as f64 / 100.0);
            let p = waterhouse_power(f, x_m, y_m, z_m);
            (fx(f), fy(10.0 * p.log10()))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(512);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    FrameOut {
        verdict_text: format!("{space_lbl} · +{gain_db:.0} dB free bass power ({ghost_count} mirrors)"),
        verdict_color: col,
        stage_badge: format!("+{gain_db:.0} dB gain"),
        stage_top_label: "FREE BASS NEAR WALLS".into(),
        stage_left_label: "WALL".into(),
        stage_corner_note: "Corner = +9 dB (louder bass, more boom too)".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{ghost_count} mirror cop{}", if ghost_count == 1 { "y" } else { "ies" }),
        sum_badge_color: col,
        sum_readout: format!("+{gain_db:.0} dB"),
        sum_readout_color: col,
        chart_title: "Extra low-bass loudness (25–200 Hz)".into(),
        chart_badge: space_lbl.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Each nearby wall bounces wasted bass forward: 0 → +3 → +6 → +9 dB".into(),
    }
}

/// Subwoofer Crawl (Reciprocity): swapping Sub and Seat gives the exact same transfer curve!
pub fn render_sub_crawl(st: &LabState, pal: &Pal) -> FrameOut {
    let (x0, x1, y0, y1) = (110.0, STAGE_W - 110.0, 48.0, STAGE_H - 48.0);
    let (au, av) = (st.scw_a_u.clamp(0.08, 0.92), st.scw_a_v.clamp(0.08, 0.92));
    let (bu, bv) = (st.scw_b_u.clamp(0.08, 0.92), st.scw_b_v.clamp(0.08, 0.92));
    let (sub_u, sub_v, seat_u, seat_v) = if st.scw_swapped { (bu, bv, au, av) } else { (au, av, bu, bv) };
    let (sx, sy) = (x0 + sub_u * (x1 - x0), y0 + sub_v * (y1 - y0));
    let (ex, ey) = (x0 + seat_u * (x1 - x0), y0 + seat_v * (y1 - y0));

    // Exact separable rigid-wall room Green's function (symmetrical in r and r₀!).
    let room_db = |f: f64, u0: f64, v0: f64, u1: f64, v1: f64| -> f64 {
        let (lx, ly, w) = (4.3, 5.4, TAU * f);
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for nx in 0..=5 {
            for ny in 0..=5 {
                let fn_ = 0.5 * SPEED_OF_SOUND * ((nx as f64 / lx).powi(2) + (ny as f64 / ly).powi(2)).sqrt();
                if fn_ > 260.0 || (nx == 0 && ny == 0) {
                    continue;
                }
                let eps = if nx > 0 { 2.0 } else { 1.0 } * if ny > 0 { 2.0 } else { 1.0 };
                let psi = eps
                    * (nx as f64 * PI * u0).cos()
                    * (ny as f64 * PI * v0).cos()
                    * (nx as f64 * PI * u1).cos()
                    * (ny as f64 * PI * v1).cos();
                let wn = TAU * fn_;
                let d = 14.0;
                let denom = (wn * wn - w * w).powi(2) + (2.0 * d * w).powi(2);
                re += psi * (wn * wn - w * w) / denom;
                im -= psi * (2.0 * d * w) / denom;
            }
        }
        20.0 * (re.hypot(im) * 7.0e3).max(0.08).log10()
    };

    let mut stage_layers = Vec::new();
    let mut room = SvgBuf::new();
    room.rect(x0, y0, x1 - x0, y1 - y0);
    stage_layers.push(stroke_layer(room.finish(), pal.wall, 3.0, 1.0));
    let mut grid = SvgBuf::new();
    grid.grid(x0, y0, x1, y1, (x1 - x0) / 6.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let clip = (x0, y0, x1, y1);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 120.0;
    let mut wr = SvgBuf::with_capacity(512);
    for k in 0..4 {
        wr.circle_clipped(sx, sy, travel + k as f64 * 120.0, 64, false, clip);
    }
    stage_layers.push(stroke_layer(wr.finish(), pal.violet, 1.7, 0.46));

    let mut link = SvgBuf::new();
    link.dashed_line(sx, sy, ex, ey, 5.0, 4.0);
    stage_layers.push(stroke_layer(link.finish(), pal.green, 1.6, 0.72));

    let nodes = vec![
        stage_node(5, sx, sy, 36.0, 36.0, "Sub", pal.violet, st.phase.sin() * 0.4, 1.0),
        stage_node(2, ex, ey, 30.0, 30.0, "Ears", pal.green, 0.0, 1.0),
    ];
    let pills = vec![stage_pill((sx + ex) * 0.5, (sy + ey) * 0.5 - 16.0, "Same path = same bass!", pal.green)];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut w1, mut w2) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    w1.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 24.0, 2.5, st.phase, 90, false);
    w2.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 24.0, 2.5, st.phase, 90, false);
    sum_layers.push(stroke_layer(w1.finish(), pal.violet, 3.0, 0.52));
    sum_layers.push(stroke_layer(w2.finish(), pal.green, 1.8, 0.95));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (180.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 18.0) / 30.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(50.0), fx(80.0), fx(130.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let f = 30.0 * (180.0_f64 / 30.0).powf(i as f64 / 110.0);
            (fx(f), fy(room_db(f, sub_u, sub_v, seat_u, seat_v)))
        })
        .collect();
    let mut c1 = SvgBuf::with_capacity(512);
    c1.polyline(&pts, false);
    chart_layers.push(stroke_layer(c1.finish(), pal.violet, 4.0, 0.48));
    let mut c2 = SvgBuf::with_capacity(512);
    c2.polyline(&pts, false);
    chart_layers.push(stroke_layer(c2.finish(), pal.green, 1.9, 1.0));

    FrameOut {
        verdict_text: if st.scw_swapped {
            "Swapped Sub ↔ Ears — exact same curve!".into()
        } else {
            "Click Swap Sub ↔ Ears to see them match".into()
        },
        verdict_color: pal.green,
        stage_badge: if st.scw_swapped { "Swapped (crawl mode)" } else { "Normal layout" }.into(),
        stage_top_label: "SAME BOTH WAYS (SUB CRAWL)".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Both curves sit right on top of each other".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: "Difference: 0 dB".into(),
        sum_badge_color: pal.green,
        sum_readout: "Identical!".into(),
        sum_readout_color: pal.green,
        chart_title: "Normal vs swapped bass (30–180 Hz)".into(),
        chart_badge: "Exact match".into(),
        chart_badge_color: pal.green,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Put the sub on your couch & crawl the walls: the spot that sounds best is where it goes"
            .into(),
    }
}

/// Cone Excursion: driver stroke scales as 1/f² — 4× more travel every octave down!
pub fn render_excursion(st: &LabState, pal: &Pal) -> FrameOut {
    let freq = st.ex_freq_hz.clamp(30.0, 200.0);
    // Relative required excursion vs 160 Hz reference: (160/f)²
    let rel_stroke = (160.0 / freq).powi(2);
    let specs: [(&str, f64, f64, f64); 3] = [
        ("4\" mini", 1.0, 2.2, 48.0),    // tiny xmax -> clips early!
        ("6.5\" book", 0.42, 4.8, 72.0), // medium xmax
        ("12\" sub", 0.11, 14.0, 108.0), // huge displacement headroom
    ];
    let col_for = |ratio: f64| {
        if ratio > 1.0 {
            pal.red
        } else if ratio > 0.65 {
            pal.amber
        } else {
            pal.green
        }
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(32.0, 28.0, STAGE_W - 32.0, STAGE_H - 28.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let osc = st.phase.sin();
    let mut pills = Vec::new();
    let mut worst_ratio = 0.0_f64;
    for (i, &(label, area_factor, xmax_mm, diam_px)) in specs.iter().enumerate() {
        let cx = STAGE_W * (0.20 + i as f64 * 0.30);
        let cy = STAGE_H * 0.50;
        let req_mm = (0.38 * rel_stroke * area_factor).min(24.0);
        let ratio = req_mm / xmax_mm;
        worst_ratio = worst_ratio.max(ratio);
        let c = col_for(ratio);

        // Xmax danger ring + live breathing cone
        let xmax_px = diam_px * 0.5 + 16.0;
        let live_px = (req_mm / xmax_mm).clamp(0.06, 1.25) * 16.0;
        let mut ring = SvgBuf::new();
        ring.circle(cx, cy, xmax_px, 48);
        stage_layers.push(stroke_layer(ring.finish(), if ratio > 1.0 { pal.red } else { pal.grid_strong }, 1.6, 0.72));
        let mut cone = SvgBuf::new();
        cone.circle(cx, cy, (diam_px * 0.5 + osc * live_px * 0.55).max(8.0), 48);
        stage_layers.push(fill_layer(cone.finish(), c, 0.28));
        let mut rim = SvgBuf::new();
        rim.circle(cx, cy, diam_px * 0.5, 48);
        stage_layers.push(stroke_layer(rim.finish(), c, 2.4, 0.92));

        pills.push(stage_pill(cx, cy - diam_px * 0.5 - 32.0, label, c));
        pills.push(stage_pill(
            cx,
            cy + diam_px * 0.5 + 32.0,
            if ratio > 1.0 {
                format!("Past safe limit! ({:.0}%)", ratio * 100.0)
            } else {
                format!("{req_mm:.1} / {xmax_mm:.1} mm")
            },
            c,
        ));
    }

    let worst_col = col_for(worst_ratio);
    let mut sum_layers = sum_axis_layers(pal);
    let (mut w_sm, mut w_sb) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    w_sm.sine_wave(
        14.0,
        MINI_W - 14.0,
        MINI_H * 0.52,
        (4.0 * rel_stroke).clamp(4.0, 42.0),
        (freq / 70.0).clamp(1.2, 4.0),
        st.phase,
        90,
        false,
    );
    w_sb.sine_wave(
        14.0,
        MINI_W - 14.0,
        MINI_H * 0.52,
        (0.5 * rel_stroke).clamp(3.0, 22.0),
        (freq / 70.0).clamp(1.2, 4.0),
        st.phase,
        90,
        false,
    );
    sum_layers.push(stroke_layer(w_sm.finish(), col_for((0.38 * rel_stroke) / 2.2), 2.5, 0.95));
    sum_layers.push(stroke_layer(w_sb.finish(), pal.green, 1.8, 0.55));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (200.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy = |r: f64| cy1 - (r / 2.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(1.0)], &[fx(50.0), fx(80.0), fx(120.0)], pal);
    let mut lim = SvgBuf::new();
    lim.dashed_line(cx0, fy(1.0), cx1, fy(1.0), 4.0, 3.0);
    chart_layers.push(stroke_layer(lim.finish(), pal.red, 1.3, 0.85));
    for (area, xmax, c) in [(1.0, 2.2, pal.red), (0.42, 4.8, pal.amber), (0.11, 14.0, pal.green)] {
        let pts: Vec<(f64, f64)> = (0..=80)
            .map(|i| {
                let f = 30.0 * (200.0_f64 / 30.0).powf(i as f64 / 80.0);
                (fx(f), fy(0.38 * (160.0 / f).powi(2) * area / xmax))
            })
            .collect();
        let mut p = SvgBuf::with_capacity(512);
        p.polyline(&pts, false);
        chart_layers.push(stroke_layer(p.finish(), c, 2.1, 0.96));
    }
    let mut cur = SvgBuf::new();
    cur.line(fx(freq), cy0, fx(freq), cy1);
    chart_layers.push(stroke_layer(cur.finish(), worst_col, 1.4, 0.72));

    FrameOut {
        verdict_text: format!("{freq:.0} Hz needs {rel_stroke:.1}× the cone travel of 160 Hz"),
        verdict_color: worst_col,
        stage_badge: format!("{freq:.0} Hz · {rel_stroke:.1}× push"),
        stage_top_label: "HOW FAR THE CONE MOVES".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Every octave lower = 4× more travel".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{rel_stroke:.1}× vs 160 Hz"),
        sum_badge_color: worst_col,
        sum_readout: if worst_ratio > 1.0 { "Straining!".into() } else { "Clean".into() },
        sum_readout_color: worst_col,
        chart_title: "Cone travel vs safe limit (30–200 Hz)".into(),
        chart_badge: "80 Hz hand-off saves small cones".into(),
        chart_badge_color: pal.green,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Crossing over at 80 Hz lets a sub handle the huge cone travel cleanly".into(),
    }
}

/// Exact ISO 3382-1 C50 (dB) for a unit direct impulse + one echo + small diffuse late tail (0.55),
/// smoothly straddling the 50 ms boundary over a short ~3 ms speech-packet width.
fn clarity_c50_db(delay_ms: f64, echo_amp: f64) -> f64 {
    let echo_e = echo_amp * echo_amp;
    let early_frac = 1.0 / (1.0 + ((delay_ms - 50.0) / 1.8).exp());
    let late_floor = 0.55_f64;
    let e_early = 1.0 + echo_e * early_frac;
    let e_late = echo_e * (1.0 - early_frac) + late_floor;
    10.0 * (e_early / e_late.max(1e-6)).log10()
}

/// First vs. Late Echoes (C50 clarity threshold at 50 ms).
pub fn render_clarity(st: &LabState, pal: &Pal) -> FrameOut {
    let delay_ms = st.clr_delay_ms.clamp(4.0, 120.0);
    let echo_amp = 0.72_f64;
    let fused = delay_ms < 30.0;
    let is_early = delay_ms <= 50.0;
    let c50_db = clarity_c50_db(delay_ms, echo_amp);
    let col = if fused {
        pal.green
    } else if is_early {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let (x0, x1, y_base) = (56.0, STAGE_W - 56.0, 326.0);
    let tx = |ms: f64| x0 + (ms / 130.0).clamp(0.0, 1.0) * (x1 - x0);
    let mut grid = SvgBuf::new();
    grid.grid(x0, 56.0, x1, y_base, 54.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Shaded C50 early window (0..50 ms) vs late wash (>50 ms)
    let mut early_box = SvgBuf::new();
    early_box.rect(tx(0.0), 56.0, tx(50.0) - tx(0.0), y_base - 56.0);
    stage_layers.push(fill_layer(early_box.finish(), pal.green, 0.08));
    let mut late_box = SvgBuf::new();
    late_box.rect(tx(50.0), 56.0, tx(130.0) - tx(50.0), y_base - 56.0);
    stage_layers.push(fill_layer(late_box.finish(), pal.red, 0.07));
    let mut c50_line = SvgBuf::new();
    c50_line.dashed_line(tx(50.0), 48.0, tx(50.0), y_base + 12.0, 5.0, 4.0);
    stage_layers.push(stroke_layer(c50_line.finish(), pal.amber, 1.8, 0.9));

    let mut base = SvgBuf::new();
    base.line(x0, y_base, x1, y_base);
    stage_layers.push(stroke_layer(base.finish(), pal.grid_strong, 1.6, 1.0));

    let mut dir_s = SvgBuf::new();
    dir_s.line(tx(0.0), y_base, tx(0.0), 92.0);
    stage_layers.push(stroke_layer(dir_s.finish(), pal.blue, 5.0, 0.96));
    let mut echo_s = SvgBuf::new();
    echo_s.line(tx(delay_ms), y_base, tx(delay_ms), y_base - (y_base - 92.0) * echo_amp);
    stage_layers.push(stroke_layer(echo_s.finish(), col, 5.0, 0.96));

    // Travelling playback cursor along time axis
    let t_play = (st.phase / (TAU * 1.6)).rem_euclid(1.0) * 130.0;
    let mut pcur = SvgBuf::new();
    pcur.line(tx(t_play), 60.0, tx(t_play), y_base);
    stage_layers.push(stroke_layer(pcur.finish(), pal.muted, 1.2, 0.45));

    let pills = vec![
        stage_pill(tx(0.0) + 46.0, 74.0, "Direct 0 ms", pal.blue),
        stage_pill(tx(delay_ms), y_base - 196.0, format!("Echo +{delay_ms:.0} ms"), col),
        stage_pill(tx(50.0), y_base + 30.0, "50 ms cutoff", pal.amber),
    ];

    let mut sum_layers = Vec::new();
    let base_y = MINI_H * 0.80;
    let mut b_line = SvgBuf::new();
    b_line.line(14.0, base_y, MINI_W - 14.0, base_y);
    sum_layers.push(stroke_layer(b_line.finish(), pal.grid_strong, 1.2, 1.0));
    let env = |ms: f64| -> f64 {
        let g1 = (-((ms - 22.0) / 10.0).powi(2)).exp();
        let g2 = echo_amp * (-((ms - (22.0 + delay_ms * 0.65)) / 10.0).powi(2)).exp();
        (g1 + g2).min(1.15)
    };
    let epts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let ms = i as f64 / 110.0 * 125.0;
            (14.0 + i as f64 / 110.0 * (MINI_W - 28.0), base_y - env(ms) * (MINI_H * 0.60))
        })
        .collect();
    let mut ep = SvgBuf::with_capacity(512);
    ep.polyline(&epts, false);
    sum_layers.push(stroke_layer(ep.finish(), col, 2.5, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |ms: f64| cx0 + ms / 120.0 * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 12.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(0.0)], &[fx(30.0), fx(50.0), fx(90.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=96)
        .map(|i| {
            let ms = 4.0 + i as f64 / 96.0 * 116.0;
            (fx(ms), fy(clarity_c50_db(ms, echo_amp)))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(512);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), pal.green, 2.2, 1.0));
    let mut dot = SvgBuf::new();
    dot.circle(fx(delay_ms), fy(c50_db), 4.6, 16);
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    let verdict = if fused {
        format!("+{delay_ms:.0} ms fuses with direct · louder & clearer!")
    } else if is_early {
        format!("+{delay_ms:.0} ms feels spacious · approaching mud")
    } else {
        format!("+{delay_ms:.0} ms heard as late echo · smears speech")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("Clarity ≈ {c50_db:+.1} dB"),
        stage_top_label: "ECHO TIMING (50 ms LIMIT)".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Green = blends in · Red = smears words".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: if fused {
            "Single fused sound"
        } else if is_early {
            "Spacious tail"
        } else {
            "Distinct echo!"
        }
        .into(),
        sum_badge_color: col,
        sum_readout: format!("+{delay_ms:.0} ms"),
        sum_readout_color: col,
        chart_title: "Speech clarity vs echo delay".into(),
        chart_badge: if is_early { "Inside 50 ms" } else { "Past 50 ms" }.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Reflections before ~50 ms boost clarity; late ones muddy speech & detail".into(),
    }
}
