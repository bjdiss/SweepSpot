//! Labs 0–2: Ghost Speakers (SBIR & EQ), Standing Waves, and Two Subs vs. One.

use std::f64::consts::{PI, TAU};

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};
use crate::{LearningLayer, LearningNode, LearningPill};

pub const GHOST_WALL_X: f64 = 250.0;
pub const GHOST_WALL_Y: f64 = 148.0;
pub const GHOST_PX_PER_M: f64 = 146.0;
pub const GHOST_MIN_M: f64 = 0.25;
pub const GHOST_MAX_M: f64 = 1.65;

const GHOST_N: usize = 120;
const GHOST_F_MIN: f64 = 40.0;
const GHOST_F_MAX: f64 = 300.0;
const GHOST_EQ_DB: f64 = 6.0;

/// Exact Waterhouse 7-image power ratio (docs/PLANNER.md).
pub fn waterhouse_power(freq: f64, x: f64, y: f64, z: f64) -> f64 {
    let k = TAU * freq / SPEED_OF_SOUND;
    let ds = [
        2.0 * x,
        2.0 * y,
        2.0 * z,
        2.0 * x.hypot(y),
        2.0 * x.hypot(z),
        2.0 * y.hypot(z),
        2.0 * (x * x + y * y + z * z).sqrt(),
    ];
    let mut w = 1.0;
    for d in ds {
        let kd = k * d;
        w += if kd < 1e-5 { 1.0 } else { kd.sin() / kd };
    }
    w.max(0.002)
}

fn waterhouse_db(freq: f64, x: f64, y: f64, z: f64) -> f64 {
    10.0 * waterhouse_power(freq, x, y, z).log10()
}

fn eq_bell_db(freq: f64, center: f64, gain_db: f64, q: f64) -> f64 {
    let r = freq / center;
    let u = (r - 1.0 / r) * q;
    gain_db / (1.0 + u * u)
}

fn linear_trend(xs: &[f64], ys: &[f64]) -> (f64, f64) {
    let n = xs.len() as f64;
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mx;
        num += dx * (y - my);
        den += dx * dx;
    }
    let slope = if den > 1e-9 { num / den } else { 0.0 };
    (slope, my - slope * mx)
}

struct GhostAnalysis {
    freqs: [f64; GHOST_N],
    lx: [f64; GHOST_N],
    db: [f64; GHOST_N],
    eq_db: [f64; GHOST_N],
    slope: f64,
    intercept: f64,
    dip_f: f64,
    dip_abs: f64,
    dip_rel: f64,
    eq_dip_rel: f64,
    probe_f: f64,
    probe_p: f64,
    probe_abs: f64,
    probe_rel: f64,
}

fn analyze_ghost(st: &LabState) -> GhostAnalysis {
    let (x, y, z) = (st.g_x, st.g_y, st.g_z);
    let mut freqs = [0.0; GHOST_N];
    let mut lx = [0.0; GHOST_N];
    let mut db = [0.0; GHOST_N];
    for i in 0..GHOST_N {
        let t = i as f64 / (GHOST_N - 1) as f64;
        freqs[i] = GHOST_F_MIN * (GHOST_F_MAX / GHOST_F_MIN).powf(t);
        lx[i] = freqs[i].ln();
        db[i] = waterhouse_db(freqs[i], x, y, z);
    }
    let (slope, intercept) = linear_trend(&lx, &db);
    let mut dip_idx = 0;
    let mut dip_rel = f64::INFINITY;
    for i in 0..GHOST_N {
        let rel = db[i] - (intercept + slope * lx[i]);
        if rel < dip_rel {
            dip_rel = rel;
            dip_idx = i;
        }
    }
    let dip_f = freqs[dip_idx];
    let dip_abs = db[dip_idx];
    let probe_f = if st.g_auto_track { dip_f } else { st.g_probe_hz };
    let probe_p = waterhouse_power(probe_f, x, y, z);
    let probe_abs = 10.0 * probe_p.log10();
    let probe_rel = probe_abs - (intercept + slope * probe_f.ln());

    let mut eq_db = [0.0; GHOST_N];
    for i in 0..GHOST_N {
        eq_db[i] = db[i] + st.g_eq_blend * eq_bell_db(freqs[i], dip_f, GHOST_EQ_DB, 4.5);
    }
    let (eq_slope, eq_int) = linear_trend(&lx, &eq_db);
    let eq_dip_rel =
        eq_db.iter().enumerate().map(|(i, &v)| v - (eq_int + eq_slope * lx[i])).fold(f64::INFINITY, f64::min);

    GhostAnalysis {
        freqs,
        lx,
        db,
        eq_db,
        slope,
        intercept,
        dip_f,
        dip_abs,
        dip_rel,
        eq_dip_rel,
        probe_f,
        probe_p,
        probe_abs,
        probe_rel,
    }
}

fn ghost_stage(
    st: &LabState,
    a: &GhostAnalysis,
    pal: &Pal,
) -> (Vec<LearningLayer>, Vec<LearningNode>, Vec<LearningPill>, slint::Image) {
    let (x, y, z, eq_blend) = (st.g_x, st.g_y, st.g_z, st.g_eq_blend);
    let sx = GHOST_WALL_X + x * GHOST_PX_PER_M;
    let sy = GHOST_WALL_Y + y * GHOST_PX_PER_M;
    let gy_f = (GHOST_WALL_Y - y * GHOST_PX_PER_M).max(24.0);
    let gx_s = (GHOST_WALL_X - x * GHOST_PX_PER_M).max(24.0);
    let gx_c = GHOST_WALL_X - x * GHOST_PX_PER_M;
    let gy_c = GHOST_WALL_Y - y * GHOST_PX_PER_M;
    let pulse = st.phase.sin();
    let sev = pal.severity(a.probe_rel);

    let strength = ((-a.probe_rel - 4.0) / 8.5).clamp(0.0, 1.0);
    let (wall_nx, wall_ny) = (GHOST_WALL_X / STAGE_W, GHOST_WALL_Y / STAGE_H);
    let (spk_nx, spk_ny) = (sx / STAGE_W, sy / STAGE_H);
    let field = new_field_image(190, 110, |nx, ny| {
        let base = if nx < wall_nx || ny < wall_ny { pal.mirror_bg } else { pal.bg };
        if strength > 0.02 && nx >= wall_nx && ny >= wall_ny {
            let d = ((nx - spk_nx) * (STAGE_W / STAGE_H)).hypot(ny - spk_ny);
            let halo = (1.0 - d / (0.19 + eq_blend * 0.05)).max(0.0);
            blend_rgb(base, sev, halo * halo * 0.34 * strength)
        } else {
            blend_rgb(base, pal.blue, 0.0)
        }
    });

    let mut layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(1024);
    let step = 0.5 * GHOST_PX_PER_M;
    for dir in [-1.0_f64, 1.0] {
        let mut gx = if dir > 0.0 { GHOST_WALL_X } else { GHOST_WALL_X - step };
        while gx > 0.0 && gx < STAGE_W {
            grid.line(gx, 0.0, gx, STAGE_H);
            gx += dir * step;
        }
        let mut gy = if dir > 0.0 { GHOST_WALL_Y } else { GHOST_WALL_Y - step };
        while gy > 0.0 && gy < STAGE_H {
            grid.line(0.0, gy, STAGE_W, gy);
            gy += dir * step;
        }
    }
    layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Clean solid translucent rings for all 3 waves: Real (blue), Front Ghost (red), Side Ghost (amber).
    let lambda_px = ((SPEED_OF_SOUND / a.probe_f) * 62.0).clamp(86.0, 220.0);
    let travel = (st.phase / TAU).rem_euclid(1.0) * lambda_px;
    let room_clip = (GHOST_WALL_X, GHOST_WALL_Y, STAGE_W, STAGE_H);
    let full = (0.0, 0.0, STAGE_W, STAGE_H);
    let raw_gy_f = GHOST_WALL_Y - y * GHOST_PX_PER_M;
    let raw_gx_s = GHOST_WALL_X - x * GHOST_PX_PER_M;
    let (mut rr, mut gf, mut gs) =
        (SvgBuf::with_capacity(2048), SvgBuf::with_capacity(2048), SvgBuf::with_capacity(2048));
    let mut r = travel;
    while r < 620.0 {
        if r > 12.0 && r < lambda_px * 2.8 {
            rr.circle_clipped(sx, sy, r, 72, false, room_clip);
            gf.circle_clipped(sx, raw_gy_f, r, 72, false, full);
            gs.circle_clipped(raw_gx_s, sy, r, 72, false, full);
        }
        r += lambda_px;
    }
    layers.push(stroke_layer(rr.finish(), pal.blue, 1.8 + eq_blend as f32 * 0.8, 0.68));
    layers.push(stroke_layer(gf.finish(), pal.red, 1.7 + eq_blend as f32 * 0.7, 0.48));
    layers.push(stroke_layer(gs.finish(), pal.amber, 1.7 + eq_blend as f32 * 0.7, 0.48));

    let mut bounce_dots = SvgBuf::new();
    bounce_dots.circle(sx, GHOST_WALL_Y, 5.0, 16);
    bounce_dots.circle(GHOST_WALL_X, sy, 5.0, 16);
    layers.push(fill_layer(bounce_dots.finish(), pal.red, 0.92));

    let mut wf = SvgBuf::with_capacity(128);
    wf.rect(GHOST_WALL_X - 8.0, GHOST_WALL_Y - 8.0, STAGE_W - GHOST_WALL_X + 8.0, 8.0);
    wf.rect(GHOST_WALL_X - 8.0, GHOST_WALL_Y - 8.0, 8.0, STAGE_H - GHOST_WALL_Y + 8.0);
    layers.push(fill_layer(wf.finish(), pal.wall, 1.0));
    let mut hatch = SvgBuf::with_capacity(512);
    hatch.hatch_top_wall(GHOST_WALL_X, STAGE_W + 10.0, GHOST_WALL_Y - 8.0, 8.0, 12.0);
    hatch.hatch_left_wall(GHOST_WALL_Y, STAGE_H + 10.0, GHOST_WALL_X - 8.0, 8.0, 12.0);
    layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));

    let close_fs = (x - y).abs() <= 0.14;
    let f_col = if close_fs || (y - z).abs() <= 0.14 { pal.red } else { pal.muted };
    let s_col = if close_fs || (x - z).abs() <= 0.14 { pal.red } else { pal.muted };
    let (mut c1, mut c2) = (SvgBuf::new(), SvgBuf::new());
    c1.dashed_line(sx, sy, sx, gy_f, 4.0, 4.0);
    c2.dashed_line(sx, sy, gx_s, sy, 4.0, 4.0);
    layers.push(stroke_layer(c1.finish(), f_col, 1.2, 0.75));
    layers.push(stroke_layer(c2.finish(), s_col, 1.2, 0.75));

    let mut nodes = vec![
        stage_node(1, sx, gy_f, 28.0, 28.0, "Front mirror", pal.red, pulse, 0.95),
        stage_node(1, gx_s, sy, 28.0, 28.0, "Side mirror", pal.amber, pulse, 0.95),
        stage_node(0, sx, sy, 36.0, 36.0, "Real", pal.blue, pulse, 1.0),
    ];
    if gx_c > 18.0 && gy_c > 18.0 {
        nodes.push(stage_node(1, gx_c, gy_c, 22.0, 22.0, "", pal.faint, pulse * 0.7, 0.55));
    }
    let pills = vec![
        stage_pill(sx, (GHOST_WALL_Y + sy) * 0.5, format!("{y:.2} m"), f_col),
        stage_pill((GHOST_WALL_X + sx) * 0.5, sy, format!("{x:.2} m"), s_col),
    ];
    (layers, nodes, pills, field)
}

fn ghost_plots(st: &LabState, a: &GhostAnalysis, pal: &Pal) -> (Vec<LearningLayer>, Vec<LearningLayer>) {
    let eq_blend = st.g_eq_blend;
    let sum_amp = a.probe_p.sqrt();
    let ghost_amp = sum_amp - 1.0;
    let eq_gain = 10.0_f64.powf(eq_blend * GHOST_EQ_DB / 20.0);
    // Keep reference fixed relative to un-EQ'd speaker so toggling EQ visibly doubles BOTH waves.
    let max_ref = 2.15_f64;
    let amp_scale = 38.0 / max_ref;
    let sum_color = pal.severity(a.probe_rel);
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wr, mut we, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wr.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, eq_gain * amp_scale, 2.5, st.phase, 96, false);
    we.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, ghost_amp * eq_gain * amp_scale, 2.5, st.phase, 96, true);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, sum_amp * eq_gain * amp_scale, 2.5, st.phase, 96, false);
    sum_layers.push(stroke_layer(wr.finish(), pal.blue, 1.8, 0.52));
    sum_layers.push(stroke_layer(we.finish(), pal.red, 1.8, 0.50));
    sum_layers.push(stroke_layer(ws.finish(), sum_color, 2.7, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / GHOST_F_MIN).ln() / (GHOST_F_MAX / GHOST_F_MIN).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 16.0) / 27.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(50.0), fx(100.0), fx(200.0)], pal);
    let mut zero = SvgBuf::new();
    zero.line(cx0, fy(0.0), cx1, fy(0.0));
    chart_layers.push(stroke_layer(zero.finish(), pal.grid_strong, 1.1, 1.0));
    let mut trend = SvgBuf::new();
    trend.dashed_line(
        cx0,
        fy(a.intercept + a.slope * a.lx[0]),
        cx1,
        fy(a.intercept + a.slope * a.lx[GHOST_N - 1]),
        4.0,
        3.0,
    );
    chart_layers.push(stroke_layer(trend.finish(), pal.faint, 1.0, 0.55));
    if eq_blend > 0.03 {
        let orig_pts: Vec<(f64, f64)> = (0..GHOST_N).map(|i| (fx(a.freqs[i]), fy(a.db[i]))).collect();
        let mut op = SvgBuf::with_capacity(1024);
        op.polyline(&orig_pts, true);
        chart_layers.push(stroke_layer(op.finish(), pal.muted, 1.3, 0.55 * eq_blend as f32));
    }
    let pts: Vec<(f64, f64)> = (0..GHOST_N).map(|i| (fx(a.freqs[i]), fy(a.eq_db[i]))).collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(
        cp.finish(),
        if eq_blend > 0.25 { pal.amber } else { pal.severity(a.dip_rel) },
        2.1,
        1.0,
    ));
    let px = fx(a.probe_f);
    let py = fy(a.probe_abs + eq_blend * eq_bell_db(a.probe_f, a.dip_f, GHOST_EQ_DB, 4.5));
    let sev = pal.severity(a.probe_rel);
    let (mut cur, mut dot) = (SvgBuf::new(), SvgBuf::new());
    cur.line(px, cy0, px, cy1);
    dot.circle(px, py, 4.2, 20);
    chart_layers.push(stroke_layer(cur.finish(), sev, 1.1, 0.6));
    chart_layers.push(fill_layer(dot.finish(), sev, 1.0));
    (sum_layers, chart_layers)
}

/// Lab 0: Ghost Speakers (Waterhouse 7-image wall cancellation & why EQ can't fix a null).
pub fn render_ghost(st: &LabState, pal: &Pal) -> FrameOut {
    let a = analyze_ghost(st);
    let (stage_layers, stage_nodes, stage_pills, field) = ghost_stage(st, &a, pal);
    let (sum_layers, chart_layers) = ghost_plots(st, &a, pal);
    let all_close = (st.g_x - st.g_y).abs() <= 0.14 && (st.g_y - st.g_z).abs() <= 0.14;
    let verdict = if st.g_eq_on && a.dip_rel <= -6.0 {
        format!("EQ lifts dip {:.1} → {:.1} dB · mirror ratio unchanged, 4× watts", a.dip_rel, a.eq_dip_rel)
    } else if all_close {
        format!("All 3 wall dips stacked · {:.1} dB @ {:.0} Hz", a.dip_abs, a.dip_f)
    } else if a.dip_rel <= -7.5 {
        format!("Deep dip · {:.1} dB @ {:.0} Hz", a.dip_abs, a.dip_f)
    } else {
        format!("Dips spread out · {:.1} dB @ {:.0} Hz", a.dip_abs, a.dip_f)
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: pal.severity(a.dip_rel),
        stage_badge: format!("{:.0} Hz", a.probe_f),
        stage_top_label: "FRONT WALL (MIRROR)".into(),
        stage_left_label: "SIDE WALL".into(),
        stage_corner_note: "Behind walls = 3 in-plane mirrors (4 more involve the floor)".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes,
        stage_pills,
        sum_layers,
        sum_badge: if st.g_eq_on { "+6 dB EQ · 4× power".into() } else { String::new() },
        sum_badge_color: pal.amber,
        sum_readout: format!("{:+.1} dB", a.probe_abs),
        sum_readout_color: pal.severity(a.probe_rel),
        chart_title: "Loudness across bass (40–300 Hz)".into(),
        chart_badge: format!("{:.1} dB @ {:.0} Hz", a.dip_abs, a.dip_f),
        chart_badge_color: pal.severity(a.dip_rel),
        chart_layers,
        chart_track_shown: !st.g_auto_track,
        footer_readout: format!("Front {:.2} m · Side {:.2} m · Floor {:.2} m", st.g_y, st.g_x, st.g_z),
    }
}

/// Lab 1: Standing Waves (1D/2D axial room modes between rigid opposite walls).
pub fn render_modes(st: &LabState, pal: &Pal) -> FrameOut {
    let n = st.m_order.clamp(1, 4) as f64;
    let len = st.m_length_m;
    let freq = n * SPEED_OF_SOUND / (2.0 * len);
    let seat_u = st.m_seat_u.clamp(0.06, 0.94);
    let pressure = (n * PI * seat_u).cos().abs();
    let db = 20.0 * pressure.max(0.04).log10();
    let osc = st.phase.cos();

    let (x0, x1, y0, y1) = (64.0, STAGE_W - 64.0, 74.0, STAGE_H - 74.0);
    let (nx0, nx1, ny0, ny1) = (x0 / STAGE_W, x1 / STAGE_W, y0 / STAGE_H, y1 / STAGE_H);
    let field = new_field_image(190, 110, |nx, ny| {
        if nx < nx0 || nx > nx1 || ny < ny0 || ny > ny1 {
            return blend_rgb(pal.mirror_bg, pal.blue, 0.0);
        }
        let u = (nx - nx0) / (nx1 - nx0);
        let p = (n * PI * u).cos() * osc;
        blend_rgb(pal.bg, if p >= 0.0 { pal.red } else { pal.blue }, p.abs() * 0.48)
    });

    let mut stage_layers = Vec::new();
    let mut walls = SvgBuf::new();
    walls.rect(x0 - 8.0, y0 - 8.0, 8.0, y1 - y0 + 16.0);
    walls.rect(x1, y0 - 8.0, 8.0, y1 - y0 + 16.0);
    stage_layers.push(fill_layer(walls.finish(), pal.wall, 1.0));
    let mut frame = SvgBuf::new();
    frame.line(x0, y0, x1, y0);
    frame.line(x0, y1, x1, y1);
    stage_layers.push(stroke_layer(frame.finish(), pal.grid_strong, 1.2, 1.0));

    let mid_y = (y0 + y1) * 0.5;
    let max_a = (y1 - y0) * 0.36;
    let (mut fwd_w, mut ref_w, mut env_hi, mut env_lo, mut live_wave) = (
        SvgBuf::with_capacity(512),
        SvgBuf::with_capacity(512),
        SvgBuf::with_capacity(512),
        SvgBuf::with_capacity(512),
        SvgBuf::with_capacity(512),
    );
    let pts_fwd: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let u = i as f64 / 100.0;
            (x0 + u * (x1 - x0), mid_y - (n * PI * u - st.phase).cos() * max_a * 0.48)
        })
        .collect();
    let pts_ref: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let u = i as f64 / 100.0;
            (x0 + u * (x1 - x0), mid_y - (n * PI * u + st.phase).cos() * max_a * 0.48)
        })
        .collect();
    let pts_hi: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let u = i as f64 / 100.0;
            (x0 + u * (x1 - x0), mid_y - (n * PI * u).cos().abs() * max_a)
        })
        .collect();
    let pts_lo: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let u = i as f64 / 100.0;
            (x0 + u * (x1 - x0), mid_y + (n * PI * u).cos().abs() * max_a)
        })
        .collect();
    let pts_live: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let u = i as f64 / 100.0;
            (x0 + u * (x1 - x0), mid_y - (n * PI * u).cos() * osc * max_a)
        })
        .collect();
    fwd_w.polyline(&pts_fwd, false);
    ref_w.polyline(&pts_ref, false);
    env_hi.polyline(&pts_hi, false);
    env_lo.polyline(&pts_lo, false);
    live_wave.polyline(&pts_live, false);
    stage_layers.push(stroke_layer(fwd_w.finish(), pal.blue, 1.5, 0.45));
    stage_layers.push(stroke_layer(ref_w.finish(), pal.red, 1.5, 0.45));
    stage_layers.push(stroke_layer(env_hi.finish(), pal.muted, 1.1, 0.30));
    stage_layers.push(stroke_layer(env_lo.finish(), pal.muted, 1.1, 0.30));
    stage_layers.push(stroke_layer(live_wave.finish(), pal.violet, 2.9, 0.96));

    let mut node_dots = SvgBuf::new();
    let mut pills = Vec::new();
    for k in 0..(n as usize) {
        let nx = x0 + (k as f64 + 0.5) / n * (x1 - x0);
        node_dots.circle(nx, mid_y, 5.5, 16);
        pills.push(stage_pill(nx, mid_y + 22.0, "Silent", pal.red));
    }
    stage_layers.push(fill_layer(node_dots.finish(), pal.red, 0.9));

    let seat_x = x0 + seat_u * (x1 - x0);
    let seat_col = if pressure < 0.28 {
        pal.red
    } else if pressure < 0.65 {
        pal.amber
    } else {
        pal.green
    };
    let nodes = vec![
        stage_node(5, x0 + 22.0, mid_y, 30.0, 30.0, "Sub", pal.violet, osc, 1.0),
        stage_node(2, seat_x, mid_y, 26.0, 26.0, "You", seat_col, 0.0, 1.0),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wr, mut wg, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let delta = n * TAU * seat_u;
    wr.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.5, st.phase, 90, false);
    wg.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 2.5, st.phase + delta, 90, true);
    let sum_pts: Vec<(f64, f64)> = (0..=90)
        .map(|i| {
            let t = i as f64 / 90.0;
            let a = t * TAU * 2.5;
            let y = (a - st.phase).sin() + (a - st.phase - delta).sin();
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - y * 18.0)
        })
        .collect();
    ws.polyline(&sum_pts, false);
    sum_layers.push(stroke_layer(wr.finish(), pal.blue, 1.4, 0.62));
    sum_layers.push(stroke_layer(wg.finish(), pal.red, 1.4, 0.65));
    sum_layers.push(stroke_layer(ws.finish(), seat_col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |u: f64| cx0 + u * (cx1 - cx0);
    let fy = |v: f64| cy1 - ((v + 24.0) / 26.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-18.0), fy(-6.0), fy(0.0)], &[fx(0.25), fx(0.5), fx(0.75)], pal);
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let u = i as f64 / 100.0;
            (fx(u), fy(20.0 * (n * PI * u).cos().abs().max(0.05).log10()))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), pal.violet, 2.1, 1.0));
    let mut marker = SvgBuf::new();
    marker.circle(fx(seat_u), fy(db), 4.5, 16);
    chart_layers.push(fill_layer(marker.finish(), seat_col, 1.0));

    let verdict = if pressure < 0.28 {
        format!("In a dead spot · {db:.1} dB at {freq:.0} Hz")
    } else if pressure > 0.85 {
        format!("At a loud peak · {db:+.1} dB at {freq:.0} Hz")
    } else {
        format!("Balanced spot · {db:+.1} dB at {freq:.0} Hz")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: seat_col,
        stage_badge: format!("Note #{n:.0} · {freq:.0} Hz"),
        stage_top_label: format!("ROOM LENGTH {len:.1} m"),
        stage_left_label: "WALL".into(),
        stage_corner_note: "Red/blue = pressure · Dots = silent spots".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{:.0}% along room", seat_u * 100.0),
        sum_badge_color: pal.violet,
        sum_readout: format!("{db:+.1} dB"),
        sum_readout_color: seat_col,
        chart_title: "Loudness at each spot in the room".into(),
        chart_badge: format!("{freq:.0} Hz · {n:.0} half-wave{}", if n > 1.5 { "s" } else { "" }),
        chart_badge_color: pal.violet,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!(
            "One full wave = {:.2} m · {n:.0} half-wave{} fit wall-to-wall",
            SPEED_OF_SOUND / freq,
            if n > 1.5 { "s" } else { "" }
        ),
    }
}

pub fn sum_axis_layers(pal: &Pal) -> Vec<LearningLayer> {
    let mut b = SvgBuf::new();
    b.line(10.0, MINI_H * 0.52, MINI_W - 10.0, MINI_H * 0.52);
    vec![stroke_layer(b.finish(), pal.grid_strong, 1.0, 1.0)]
}

pub fn mini_grid(x0: f64, y0: f64, x1: f64, y1: f64, ys: &[f64], xs: &[f64], pal: &Pal) -> Vec<LearningLayer> {
    let mut g = SvgBuf::with_capacity(256);
    for &y in ys {
        g.line(x0, y, x1, y);
    }
    for &x in xs {
        g.line(x, y0, x, y1);
    }
    vec![stroke_layer(g.finish(), pal.grid, 1.0, 1.0)]
}
