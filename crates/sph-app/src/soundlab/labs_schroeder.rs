//! Labs: Schroeder Split (modal bass vs ray treble) & Why Rugs Miss Bass (band RT60 decay).

use std::f64::consts::{PI, TAU};

use super::catalog::{Pal, MINI_H, MINI_W, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Schroeder Split: exact `f_S = 2000·√(T / V)` transition from room modes to ray acoustics.
pub fn render_schroeder(st: &LabState, pal: &Pal) -> FrameOut {
    let (vol, rt) = match st.sc_room {
        1 => (32.0_f64, 0.25_f64),  // small treated studio -> ~177 Hz
        2 => (180.0_f64, 0.60_f64), // large live room -> ~115 Hz
        _ => (70.0_f64, 0.40_f64),  // typical living room -> ~151 Hz
    };
    let f_s = 2000.0 * (rt / vol).sqrt();
    let freq = st.sc_freq_hz.clamp(40.0, 2000.0);
    // Smooth morph 0 (modal bass) -> 1 (ray-tracing treble) across ~1 octave around f_S
    let t_s = (freq / f_s).ln() / 0.40;
    let ray_mix = 1.0 / (1.0 + (-t_s * 1.4).exp());
    let mode_mix = 1.0 - ray_mix;
    let col = if ray_mix < 0.35 {
        pal.violet
    } else if ray_mix < 0.65 {
        pal.amber
    } else {
        pal.blue
    };

    let (x0, x1, y0, y1) = (96.0, STAGE_W - 96.0, 44.0, STAGE_H - 44.0);
    let (nx0, nx1, ny0, ny1) = (x0 / STAGE_W, x1 / STAGE_W, y0 / STAGE_H, y1 / STAGE_H);
    let osc = st.phase.cos();
    let field = new_field_image(180, 104, |nx, ny| {
        if nx < nx0 || nx > nx1 || ny < ny0 || ny > ny1 {
            return blend_rgb(pal.mirror_bg, pal.blue, 0.0);
        }
        let u = (nx - nx0) / (nx1 - nx0);
        let v = (ny - ny0) / (ny1 - ny0);
        let p = ((2.0 * PI * u).cos() * (PI * v).cos() + 0.55 * (PI * u).cos() * (2.0 * PI * v).cos()) * osc;
        blend_rgb(pal.bg, if p >= 0.0 { pal.red } else { pal.violet }, p.abs() * 0.36 * mode_mix)
    });

    let mut stage_layers = Vec::new();
    let mut box_l = SvgBuf::new();
    box_l.rect(x0, y0, x1 - x0, y1 - y0);
    stage_layers.push(stroke_layer(box_l.finish(), pal.wall, 3.0, 1.0));
    let mut grid = SvgBuf::new();
    grid.grid(x0, y0, x1, y1, 70.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Specular pool-table rays fade in smoothly above f_S
    let (sx, sy) = (x0 + 82.0, y0 + 78.0);
    let rays: [(f64, f64, f64, f64); 4] = [
        (x1, y0 + 180.0, x0 + 280.0, y1),
        (x0 + 240.0, y0, x1 - 40.0, y1),
        (x0, y0 + 220.0, x1 - 110.0, y1),
        (x1 - 120.0, y0, x0 + 120.0, y1),
    ];
    let mut ray_b = SvgBuf::with_capacity(512);
    let mut dots = SvgBuf::new();
    let prog = (st.phase / TAU).rem_euclid(1.0) * 2.0;
    for (ax, ay, bx, by) in rays {
        ray_b.line(sx, sy, ax, ay);
        ray_b.dashed_line(ax, ay, bx, by, 5.0, 4.0);
        if ray_mix > 0.25 {
            if prog < 1.0 {
                dots.circle(sx + (ax - sx) * prog, sy + (ay - sy) * prog, 4.2, 12);
            } else {
                let u = prog - 1.0;
                dots.circle(ax + (bx - ax) * u, ay + (by - ay) * u, 3.8, 12);
            }
        }
    }
    stage_layers.push(stroke_layer(ray_b.finish(), pal.blue, 1.8, (ray_mix * 0.9) as f32));
    if ray_mix > 0.25 {
        stage_layers.push(fill_layer(dots.finish(), pal.blue, (ray_mix * 0.95) as f32));
    }

    let nodes = vec![
        stage_node(0, sx, sy, 34.0, 34.0, "Spk", pal.blue, osc * 0.4, 1.0),
        stage_node(2, x1 - 130.0, y1 - 92.0, 26.0, 26.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(STAGE_W * 0.5, y0 + 22.0, format!("Flip point ≈ {f_s:.0} Hz"), pal.amber),
        stage_pill(
            STAGE_W * 0.5,
            y1 - 24.0,
            if mode_mix > 0.6 {
                "Move speakers & seat"
            } else if ray_mix > 0.6 {
                "Use rugs, panels & toe-in"
            } else {
                "Mixed zone"
            },
            col,
        ),
    ];

    // Sum ribbon: slow smooth room mode wave morphing into crisp high-freq pulse
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wm, mut wr) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wm.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 28.0 * mode_mix.max(0.1), 1.6, st.phase, 90, false);
    wr.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0 * ray_mix.max(0.1), 5.0, st.phase, 110, false);
    sum_layers.push(stroke_layer(wm.finish(), pal.violet, 2.2, (0.2 + 0.8 * mode_mix) as f32));
    sum_layers.push(stroke_layer(wr.finish(), pal.blue, 2.0, (0.2 + 0.8 * ray_mix) as f32));

    // Chart: Mode vs Ray dominance crossover around f_S
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 40.0).ln() / (2000.0_f64 / 40.0).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - v.clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(0.5)], &[fx(100.0), fx(300.0), fx(1000.0)], pal);
    let mut m_pts = Vec::with_capacity(80);
    let mut r_pts = Vec::with_capacity(80);
    for i in 0..=80 {
        let f = 40.0 * (2000.0_f64 / 40.0).powf(i as f64 / 80.0);
        let rm = 1.0 / (1.0 + (-((f / f_s).ln() / 0.40) * 1.4).exp());
        m_pts.push((fx(f), fy(1.0 - rm)));
        r_pts.push((fx(f), fy(rm)));
    }
    let (mut mp, mut rp, mut fs_l, mut cur) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    mp.polyline(&m_pts, false);
    rp.polyline(&r_pts, false);
    fs_l.dashed_line(fx(f_s), cy0, fx(f_s), cy1, 3.0, 3.0);
    cur.line(fx(freq), cy0, fx(freq), cy1);
    chart_layers.push(stroke_layer(mp.finish(), pal.violet, 2.2, 0.95));
    chart_layers.push(stroke_layer(rp.finish(), pal.blue, 2.2, 0.95));
    chart_layers.push(stroke_layer(fs_l.finish(), pal.amber, 1.3, 0.9));
    chart_layers.push(stroke_layer(cur.finish(), col, 1.6, 0.9));

    FrameOut {
        verdict_text: if mode_mix > 0.65 {
            format!("Below {f_s:.0} Hz · room rings like a bell")
        } else if ray_mix > 0.65 {
            format!("Above {f_s:.0} Hz · sound bounces like pool balls")
        } else {
            format!("Near {f_s:.0} Hz · both behaviors blend")
        },
        verdict_color: col,
        stage_badge: format!("{freq:.0} Hz (flip ≈ {f_s:.0} Hz)"),
        stage_top_label: "TWO WORLDS OF A ROOM".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Low = ringing bell · High = bouncing rays".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if ray_mix > 0.5 { "Bouncy rays" } else { "Bell-like bass" }.into(),
        sum_badge_color: col,
        sum_readout: format!("{freq:.0} Hz"),
        sum_readout_color: col,
        chart_title: "Bell-like bass vs. bouncy rays".into(),
        chart_badge: format!("Flip ≈ {f_s:.0} Hz"),
        chart_badge_color: pal.amber,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!("Room {vol:.0} m³ · echo {rt:.2} s → SweepSpot splits models near {f_s:.0} Hz"),
    }
}

/// Why Rugs Miss Bass: live impulse decay comparing Bass (80 Hz), Mids (500 Hz), Treble (4 kHz).
pub fn render_absorption(st: &LabState, pal: &Pal) -> FrameOut {
    let (rug, sofa, traps) = (st.ab_rug, st.ab_sofa, st.ab_traps);
    let rt_bass =
        (0.95_f64 - if rug { 0.02 } else { 0.0 } - if sofa { 0.08 } else { 0.0 } - if traps { 0.45 } else { 0.0 })
            .max(0.25);
    let rt_mids =
        (0.88_f64 - if rug { 0.16 } else { 0.0 } - if sofa { 0.26 } else { 0.0 } - if traps { 0.16 } else { 0.0 })
            .max(0.22);
    let rt_high =
        (0.78_f64 - if rug { 0.32 } else { 0.0 } - if sofa { 0.20 } else { 0.0 } - if traps { 0.12 } else { 0.0 })
            .max(0.14);

    // Repeating clap/impulse timer (0..1.4 s)
    let t_sec = (st.phase / (TAU * 0.9)).rem_euclid(1.0) * 1.4;
    let env_bass = (-6.91 * t_sec / rt_bass).exp();
    let env_high = (-6.91 * t_sec / rt_high).exp();
    let bass_col = if rt_bass > 0.65 {
        pal.red
    } else if rt_bass > 0.48 {
        pal.amber
    } else {
        pal.green
    };

    let (x0, x1, y0, y1) = (120.0, STAGE_W - 120.0, 44.0, STAGE_H - 44.0);
    let mut stage_layers = Vec::new();
    let mut room = SvgBuf::new();
    room.rect(x0, y0, x1 - x0, y1 - y0);
    stage_layers.push(stroke_layer(room.finish(), pal.wall, 3.0, 1.0));
    let mut grid = SvgBuf::new();
    grid.grid(x0, y0, x1, y1, 64.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let (cx, cy) = (STAGE_W * 0.5, STAGE_H * 0.5);
    let clip = (x0, y0, x1, y1);
    let mut b_rings = SvgBuf::with_capacity(512);
    let mut h_rings = SvgBuf::with_capacity(512);
    for k in 0..3 {
        let rb = ((t_sec * 260.0) + k as f64 * 80.0) % 280.0;
        let rh = ((t_sec * 420.0) + k as f64 * 55.0) % 240.0;
        b_rings.circle_clipped(cx, cy, rb, 64, false, clip);
        h_rings.circle_clipped(cx, cy, rh, 56, true, clip);
    }
    stage_layers.push(stroke_layer(b_rings.finish(), bass_col, 2.6, (env_bass * 0.65).clamp(0.06, 0.68) as f32));
    stage_layers.push(stroke_layer(h_rings.finish(), pal.blue, 1.7, (env_high * 0.55).clamp(0.04, 0.58) as f32));

    let mut nodes = vec![stage_node(0, cx, cy, 32.0, 32.0, "Pulse", pal.blue, env_bass * 0.6, 1.0)];
    if rug {
        nodes.push(stage_node(4, cx, cy + 72.0, 170.0, 74.0, "Rug", pal.blue, 0.0, 0.85));
    }
    if sofa {
        nodes.push(stage_node(4, cx, y1 - 44.0, 180.0, 48.0, "Sofa", pal.amber, 0.0, 0.9));
    }
    if traps {
        for (tx, ty) in [(x0 + 22.0, y0 + 22.0), (x1 - 22.0, y0 + 22.0), (x0 + 22.0, y1 - 22.0), (x1 - 22.0, y1 - 22.0)]
        {
            nodes.push(stage_node(4, tx, ty, 38.0, 38.0, "Trap", pal.green, 0.0, 1.0));
        }
    }
    let pills = vec![
        stage_pill(cx - 120.0, y0 + 24.0, format!("Bass ring: {rt_bass:.2} s"), bass_col),
        stage_pill(cx + 120.0, y0 + 24.0, format!("Treble ring: {rt_high:.2} s"), pal.blue),
    ];

    // Sum ribbon: treble tail dying fast vs bass tail sloshing on
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wb, mut wh) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let b_pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let t = i as f64 / 100.0;
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - (t * TAU * 4.0).sin() * (-4.0 * t / rt_bass).exp() * 34.0)
        })
        .collect();
    let h_pts: Vec<(f64, f64)> = (0..=120)
        .map(|i| {
            let t = i as f64 / 120.0;
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - (t * TAU * 12.0).sin() * (-4.0 * t / rt_high).exp() * 28.0)
        })
        .collect();
    wb.polyline(&b_pts, false);
    wh.polyline(&h_pts, false);
    sum_layers.push(stroke_layer(wb.finish(), bass_col, 2.2, 0.92));
    sum_layers.push(stroke_layer(wh.finish(), pal.blue, 1.5, 0.85));

    // Chart: 3-bar RT60 comparison (Bass 80 Hz, Mids 500 Hz, Treble 4 kHz)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fy = |rt: f64| cy1 - (rt / 1.1).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(0.35), fy(0.7)], &[], pal);
    let mut target = SvgBuf::new();
    target.dashed_line(cx0, fy(0.35), cx1, fy(0.35), 4.0, 3.0);
    chart_layers.push(stroke_layer(target.finish(), pal.green, 1.3, 0.85));
    let bw = 64.0;
    let span = (cx1 - cx0) / 3.0;
    for (i, (rt, c)) in [(rt_bass, bass_col), (rt_mids, pal.amber), (rt_high, pal.blue)].into_iter().enumerate() {
        let bx = cx0 + span * (i as f64 + 0.5) - bw * 0.5;
        let mut bar = SvgBuf::new();
        bar.rect(bx, fy(rt), bw, cy1 - fy(rt));
        chart_layers.push(fill_layer(bar.finish(), c, 0.85));
    }

    let verdict = if traps {
        format!("Balanced decay · bass {rt_bass:.2} s, treble {rt_high:.2} s")
    } else if rug || sofa {
        format!("Treble calmed ({rt_high:.2} s), bass still booms ({rt_bass:.2} s)")
    } else {
        "Empty room · sound sloshes in every band".into()
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: bass_col,
        stage_badge: format!("Bass {rt_bass:.2} s · Treble {rt_high:.2} s"),
        stage_top_label: "HOW LONG EACH PITCH RINGS".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Goal: rings fade in ≈ 0.35 s".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if traps { "Bass traps ON".into() } else { "Add corner traps".into() },
        sum_badge_color: bass_col,
        sum_readout: format!("{rt_bass:.2} s"),
        sum_readout_color: bass_col,
        chart_title: "Echo time (shorter = cleaner)".into(),
        chart_badge: format!("Gap {:.2} s", rt_bass - rt_high),
        chart_badge_color: bass_col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Thin rugs & foam absorb treble; bass needs thick corner traps".into(),
    }
}
