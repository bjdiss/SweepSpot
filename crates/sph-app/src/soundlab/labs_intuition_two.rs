//! Labs 32–33: 1% Gap Kills Soundproofing (area-weighted TL) and Two Speakers Playing Mono
//! (why dual centers & tiny head shifts carve harsh comb holes).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Area-weighted transmission loss (dB) of a barrier rated `wall_tl_db` with fractional open gap `gap_frac`.
pub(super) fn effective_tl_db(wall_tl_db: f64, gap_frac: f64) -> f64 {
    let f = gap_frac.clamp(0.0, 0.25);
    let tau_wall = 10.0_f64.powf(-wall_tl_db.max(0.0) / 10.0);
    let tau_eff = (1.0 - f) * tau_wall + f;
    (-10.0 * tau_eff.max(1e-6).log10()).max(0.0)
}

/// Lab 32: Small Gaps Leak Giant Noise (Soundproofing vs. Absorption).
pub fn render_gap_leak(st: &LabState, pal: &Pal) -> FrameOut {
    let is_foam = st.gl_material == 0;
    let wall_tl = if is_foam {
        3.0
    } else if st.gl_material == 1 {
        30.0
    } else {
        45.0
    };
    let gap_pct = st.gl_gap_pct.clamp(0.0, 5.0);
    let gap_frac = gap_pct * 0.01;
    let eff_tl = effective_tl_db(wall_tl, gap_frac);
    let lost_db = (wall_tl - eff_tl).max(0.0);
    let leak_amp = 10.0_f64.powf(-eff_tl / 20.0);
    let col = if eff_tl >= 32.0 {
        pal.green
    } else if eff_tl >= 18.0 {
        pal.amber
    } else {
        pal.red
    };

    let wall_x = 380.0;
    let mid_y = STAGE_H * 0.50;
    let gap_px = (gap_pct / 5.0) * 56.0;

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(24.0, 24.0, STAGE_W - 24.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Heavy barrier / foam panel with visible slit gap at bottom/middle
    let mut wall = SvgBuf::new();
    let top_h = (mid_y - gap_px * 0.5) - 24.0;
    let bot_y = mid_y + gap_px * 0.5;
    wall.rect(wall_x - 12.0, 24.0, 24.0, top_h);
    wall.rect(wall_x - 12.0, bot_y, 24.0, STAGE_H - 24.0 - bot_y);
    stage_layers.push(fill_layer(
        wall.finish(),
        if is_foam { pal.amber } else { pal.wall },
        if is_foam { 0.55 } else { 0.96 },
    ));

    // Loud incoming waves on left side
    let travel = (st.phase / TAU).rem_euclid(1.0) * 90.0;
    let (mut wi, mut wo) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    for k in 0..4 {
        let r = travel + k as f64 * 90.0;
        wi.circle_clipped(120.0, mid_y, r, 64, false, (24.0, 24.0, wall_x - 12.0, STAGE_H - 24.0));
        wo.circle_clipped(wall_x + 12.0, mid_y, r, 64, false, (wall_x + 12.0, 24.0, STAGE_W - 24.0, STAGE_H - 24.0));
    }
    stage_layers.push(stroke_layer(wi.finish(), pal.blue, 2.2, 0.72));
    stage_layers.push(stroke_layer(
        wo.finish(),
        col,
        (1.4 + leak_amp * 2.2) as f32,
        (0.22 + leak_amp * 0.78).min(0.95) as f32,
    ));

    let nodes = vec![
        stage_node(0, 120.0, mid_y, 36.0, 36.0, "Noise", pal.blue, st.phase.sin() * 0.4, 1.0),
        stage_node(2, STAGE_W - 110.0, mid_y, 28.0, 28.0, "Next room", col, 0.0, 1.0),
    ];
    let mat_name = match st.gl_material {
        0 => "Foam (absorbs echo only)",
        1 => "Hollow door (30 dB)",
        _ => "Solid door (45 dB)",
    };
    let pills = vec![
        stage_pill(wall_x, 48.0, mat_name.to_string(), if is_foam { pal.amber } else { pal.muted }),
        stage_pill(wall_x, mid_y + gap_px * 0.5 + 34.0, format!("Gap {gap_pct:.1}% open"), col),
        stage_pill(STAGE_W - 110.0, mid_y - 42.0, format!("Blocked {eff_tl:.1} dB"), col),
    ];

    // Sum ribbon: loud source vs sound passing through
    let mut sum_layers = sum_axis_layers(pal);
    let (mut ws, mut wl) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 34.0, 2.8, st.phase, 84, true);
    wl.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, (34.0 * leak_amp).clamp(2.5, 34.0), 2.8, st.phase, 84, false);
    sum_layers.push(stroke_layer(ws.finish(), pal.blue, 1.6, 0.72));
    sum_layers.push(stroke_layer(wl.finish(), col, 2.7, 1.0));

    // Chart: effective dB blocked vs open gap (0..5%)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |g: f64| cx0 + (g / 5.0) * (cx1 - cx0);
    let fy = |d: f64| cy1 - (d / 50.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(15.0), fy(30.0), fy(45.0)], &[fx(1.0), fx(2.5), fx(4.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let g = (i as f64 / 100.0) * 5.0;
            (fx(g), fy(effective_tl_db(wall_tl, g * 0.01)))
        })
        .collect();
    let mut cp = SvgBuf::new();
    cp.polyline(&pts, false);
    let mut dot = SvgBuf::new();
    dot.circle(fx(gap_pct), fy(eff_tl), 4.6, 16);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.3, 1.0));
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    let verdict = if is_foam {
        format!("Acoustic foam blocks only ~{eff_tl:.0} dB — great for echo, poor for noise!")
    } else if gap_pct < 0.05 {
        format!("Airtight seal preserves full {eff_tl:.0} dB isolation!")
    } else {
        format!("{gap_pct:.1}% crack throws away {lost_db:.0} dB ({wall_tl:.0} → {eff_tl:.0} dB)")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("Blocks {eff_tl:.1} dB"),
        stage_top_label: "AIRTIGHT VS. ABSORPTION".into(),
        stage_left_label: "NOISY".into(),
        stage_corner_note: "Even 1% open air collapses a 45 dB door to 20 dB".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Lost {lost_db:.0} dB to gap"),
        sum_badge_color: col,
        sum_readout: format!("−{eff_tl:.0} dB"),
        sum_readout_color: col,
        chart_title: "Noise blocked vs. open gap (0–5%)".into(),
        chart_badge: format!("{gap_pct:.1}% gap"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Block noise with heavy airtight seals; use soft foam/panels only to stop room echo".into(),
    }
}

/// Lab 33: Two Speakers Playing Mono (comb-filter cancellation from tiny head shifts).
pub fn render_mono_comb(st: &LabState, pal: &Pal) -> FrameOut {
    let mode = st.mc_mode.clamp(0, 2); // 0 single center, 1 dual close (0.5 m), 2 stereo pair (1.8 m)
    let head_cm = st.mc_head_cm.clamp(-30.0, 30.0);
    let head_m = head_cm * 0.01;
    let dist_m = 2.0_f64;
    let sep_m = match mode {
        1 => 0.50,
        2 => 1.80,
        _ => 0.0,
    };
    let d_l = (head_m + sep_m * 0.5).hypot(dist_m);
    let d_r = (head_m - sep_m * 0.5).hypot(dist_m);
    let delta_m = (d_l - d_r).abs();
    let first_notch_hz = if delta_m > 0.004 { SPEED_OF_SOUND / (2.0 * delta_m) } else { 20_000.0 };
    let col = if mode == 0 || delta_m < 0.015 {
        pal.green
    } else if first_notch_hz > 2500.0 {
        pal.amber
    } else {
        pal.red
    };

    let mid_x = STAGE_W * 0.5;
    let spk_y = 104.0;
    let seat_y = 336.0;
    let sep_px = match mode {
        1 => 76.0,
        2 => 260.0,
        _ => 0.0,
    };
    let head_x = mid_x + head_cm * 5.2;

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(24.0, 24.0, STAGE_W - 24.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let clip = (24.0, 24.0, STAGE_W - 24.0, STAGE_H - 24.0);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 116.0;
    let mut nodes = Vec::new();
    if mode == 0 {
        let mut w = SvgBuf::new();
        for k in 0..4 {
            w.circle_clipped(mid_x, spk_y, travel + k as f64 * 116.0, 64, false, clip);
        }
        stage_layers.push(stroke_layer(w.finish(), pal.green, 1.9, 0.55));
        let mut ray = SvgBuf::new();
        ray.line(mid_x, spk_y, head_x, seat_y);
        stage_layers.push(stroke_layer(ray.finish(), pal.green, 1.8, 0.85));
        nodes.push(stage_node(0, mid_x, spk_y, 36.0, 36.0, "C", pal.green, st.phase.sin() * 0.35, 1.0));
    } else {
        let (lx, rx) = (mid_x - sep_px * 0.5, mid_x + sep_px * 0.5);
        let (mut wl, mut wr) = (SvgBuf::new(), SvgBuf::new());
        for k in 0..4 {
            wl.circle_clipped(lx, spk_y, travel + k as f64 * 116.0, 64, false, clip);
            wr.circle_clipped(rx, spk_y, travel + k as f64 * 116.0, 64, true, clip);
        }
        stage_layers.push(stroke_layer(wl.finish(), pal.blue, 1.8, 0.55));
        stage_layers.push(stroke_layer(wr.finish(), pal.red, 1.8, 0.55));
        let mut rays = SvgBuf::new();
        rays.dashed_line(lx, spk_y, head_x, seat_y, 5.0, 4.0);
        rays.dashed_line(rx, spk_y, head_x, seat_y, 5.0, 4.0);
        stage_layers.push(stroke_layer(rays.finish(), col, 1.5, 0.75));
        nodes.push(stage_node(0, lx, spk_y, 34.0, 34.0, "L", pal.blue, st.phase.sin() * 0.35, 1.0));
        nodes.push(stage_node(0, rx, spk_y, 34.0, 34.0, "R", pal.red, st.phase.sin() * 0.35, 1.0));
    }
    nodes.push(stage_node(2, head_x, seat_y, 30.0, 30.0, "Head", col, 0.0, 1.0));

    let pills = vec![
        stage_pill(head_x, seat_y - 40.0, format!("Head {head_cm:+.0} cm · Δ {:.1} cm", delta_m * 100.0), col),
        stage_pill(
            mid_x,
            48.0,
            if mode == 0 || delta_m < 0.004 {
                "No cancellation — smooth voice!".into()
            } else {
                format!("First hollow dip @ {first_notch_hz:.0} Hz")
            },
            col,
        ),
    ];

    // Sum ribbon at 2 kHz (classic vocal presence zone!)
    let phi_2k = TAU * 2000.0 * delta_m / SPEED_OF_SOUND;
    let mut sum_layers = sum_axis_layers(pal);
    let (mut w1, mut w2, mut ws) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    w1.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 3.0, st.phase, 90, false);
    if mode != 0 {
        w2.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0, 3.0, st.phase - phi_2k, 90, true);
        let pts: Vec<(f64, f64)> = (0..=90)
            .map(|i| {
                let t = i as f64 / 90.0;
                let a = t * TAU * 3.0;
                (
                    14.0 + t * (MINI_W - 28.0),
                    MINI_H * 0.52 - 0.5 * ((a - st.phase).sin() + (a - st.phase + phi_2k).sin()) * 32.0,
                )
            })
            .collect();
        ws.polyline(&pts, false);
        sum_layers.push(stroke_layer(w1.finish(), pal.blue, 1.5, 0.65));
        sum_layers.push(stroke_layer(w2.finish(), pal.red, 1.5, 0.72));
        sum_layers.push(stroke_layer(ws.finish(), col, 2.6, 1.0));
    } else {
        sum_layers.push(stroke_layer(w1.finish(), pal.green, 2.6, 1.0));
    }

    // Chart: 300 Hz–6 kHz comb response (dashed flat single center vs dual comb!)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 300.0).ln() / (6000.0_f64 / 300.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 18.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(4.0)], &[fx(600.0), fx(1500.0), fx(4000.0)], pal);
    let mut flat = SvgBuf::new();
    flat.dashed_line(cx0, fy(0.0), cx1, fy(0.0), 4.0, 3.0);
    chart_layers.push(stroke_layer(flat.finish(), pal.muted, 1.3, 0.72));
    if mode != 0 {
        let pts: Vec<(f64, f64)> = (0..=150)
            .map(|i| {
                let f = 300.0 * (6000.0_f64 / 300.0).powf(i as f64 / 150.0);
                let phi = TAU * f * delta_m / SPEED_OF_SOUND;
                let m = 0.5 * (1.0 + 1.0 + 2.0 * phi.cos()).max(0.001).sqrt();
                (fx(f), fy(20.0 * m.max(0.04).log10()))
            })
            .collect();
        let mut cp = SvgBuf::new();
        cp.polyline(&pts, false);
        chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));
    }

    let verdict = if mode == 0 {
        "Single speaker · zero interference at any head position!".into()
    } else if delta_m < 0.015 {
        "Dead center · both waves arrive together cleanly".into()
    } else {
        format!("Just {head_cm:+.0} cm shift carves dips starting @ {first_notch_hz:.0} Hz")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: match mode {
            0 => "1 center speaker",
            1 => "2 close speakers (0.5 m)",
            _ => "Stereo pair (1.8 m)",
        }
        .into(),
        stage_top_label: "MONO COMB INTERFERENCE".into(),
        stage_left_label: "2 m away".into(),
        stage_corner_note: "Shift head slightly — two copies cancel voices!".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if mode == 0 { "1 clean wave".into() } else { format!("2 kHz Δ {:.1} cm", delta_m * 100.0) },
        sum_badge_color: col,
        sum_readout: if first_notch_hz >= 10_000.0 { "Flat".into() } else { format!("{first_notch_hz:.0} Hz") },
        sum_readout_color: col,
        chart_title: "Voice-band response (300 Hz–6 kHz)".into(),
        chart_badge: if mode == 0 { "No comb" } else { "Comb dips" }.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Why one real center speaker beats two side-by-side speakers playing dialogue".into(),
    }
}
