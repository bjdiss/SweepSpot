//! Labs 6–7: Bass vs. Objects (diffraction shadow) and Cut vs. Boost EQ (ringing & power).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Lab 6: Wavelength vs. Objects — why sofas cast shadows in treble while bass wraps around.
pub fn render_diffraction(st: &LabState, pal: &Pal) -> FrameOut {
    let freq = st.d_freq_hz.clamp(40.0, 4000.0);
    let lambda_m = SPEED_OF_SOUND / freq;
    let is_wall = st.d_obstacle == 1;
    let obs_w_m: f64 = if is_wall { 0.35 } else { 1.15 };
    let obs_h_m: f64 = if is_wall { 2.00 } else { 0.90 };
    let ratio = obs_w_m.max(obs_h_m) / lambda_m; // big -> sharp shadow, small -> wraps around!

    // Stage represents a 6.4 m × 3.7 m slice
    let room_w_m = 6.4;
    let room_h_m = room_w_m * (STAGE_H / STAGE_W);
    let obs_nx = st.d_obs_nx.clamp(0.28, 0.72);
    let half_w = (obs_w_m / room_w_m) * 0.5;
    let half_h = (obs_h_m / room_h_m) * 0.5;
    let (ny_lo, ny_hi) = if is_wall { (half_h + 0.02, 1.0 - half_h - 0.02) } else { (0.24, 0.76) };
    let obs_ny = st.d_obs_ny.clamp(ny_lo, ny_hi);

    // Visual wavelength clamped softly so 40 Hz and 4 kHz both stay legible on screen
    let vis_lambda_nx = (lambda_m / room_w_m).clamp(0.032, 0.52);
    let k_vis = TAU / vis_lambda_nx;
    // Rayleigh/Kirchhoff-like diffraction: low ka bends around cleanly, high ka casts a sharp shadow.
    let shadow_strength = ((ratio * ratio) / (ratio * ratio + 0.45)).clamp(0.0, 1.0);
    let col = if shadow_strength > 0.65 {
        pal.red
    } else if shadow_strength > 0.25 {
        pal.amber
    } else {
        pal.green
    };

    let phase = st.phase;
    let field = new_field_image(180, 104, |nx, ny| {
        let mut amp = 1.0;
        let in_box = (nx - obs_nx).abs() <= half_w && (ny - obs_ny).abs() <= half_h;
        if in_box {
            return blend_rgb(pal.mirror_bg, pal.wall, 0.32);
        }
        if nx > obs_nx + half_w * 0.4 {
            let dx = (nx - (obs_nx + half_w * 0.4)).max(0.01);
            let dy = (ny - obs_ny).abs();
            // Penumbra widens as wavelength grows relative to obstacle!
            let edge = 1.0 / (1.0 + ((dy - half_h * 0.92).max(0.0) / (0.04 + 0.14 * (1.0 - shadow_strength))).powi(2));
            let in_wake = if dy < half_h * 0.92 { 1.0 } else { edge };
            let heal = (1.0 - dx / (0.28 + shadow_strength * 0.85)).clamp(0.0, 1.0);
            amp = 1.0 - shadow_strength * 0.86 * in_wake * heal;
        }
        let w = (k_vis * (nx - 0.05) - phase).cos() * amp;
        let c = if w >= 0.0 { pal.blue } else { pal.violet };
        blend_rgb(pal.bg, c, w.abs() * 0.44 * (0.45 + 0.55 * amp))
    });

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(20.0, 20.0, STAGE_W - 20.0, STAGE_H - 20.0, 64.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    // Scale bar illustrating 1 wavelength λ vs obstacle size
    let obs_px_w = (obs_w_m / room_w_m) * STAGE_W;
    let obs_px_h = (obs_h_m / room_h_m) * STAGE_H;
    let lam_bar_px = (lambda_m / room_w_m * STAGE_W).clamp(10.0, STAGE_W * 0.45);
    let mut lb = SvgBuf::new();
    lb.line(48.0, 42.0, 48.0 + lam_bar_px, 42.0);
    lb.line(48.0, 36.0, 48.0, 48.0);
    lb.line(48.0 + lam_bar_px, 36.0, 48.0 + lam_bar_px, 48.0);
    stage_layers.push(stroke_layer(lb.finish(), col, 2.6, 0.92));
    let nodes = vec![
        stage_node(0, 48.0, STAGE_H * 0.5, 36.0, 36.0, "Spk", pal.blue, phase.sin() * 0.45, 1.0),
        stage_node(
            4,
            obs_nx * STAGE_W,
            obs_ny * STAGE_H,
            obs_px_w.max(24.0),
            obs_px_h.max(40.0),
            if is_wall { "Wall" } else { "Sofa" },
            pal.wall,
            0.0,
            1.0,
        ),
        stage_node(2, STAGE_W - 64.0, obs_ny * STAGE_H, 26.0, 26.0, "Seat", col, 0.0, 1.0),
    ];
    let shadow_pct = (shadow_strength * 85.0).round();
    let pills = vec![
        stage_pill(obs_nx * STAGE_W, (obs_ny - half_h) * STAGE_H - 18.0, format!("Wave {lambda_m:.2} m"), col),
        stage_pill(
            STAGE_W - 110.0,
            obs_ny * STAGE_H - 30.0,
            if shadow_pct > 45.0 { "Shadow!" } else { "Wraps around" },
            col,
        ),
    ];

    // Sum ribbon: wave before vs wave behind the obstacle
    let pass_amp = 1.0 - shadow_strength * 0.78;
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wb, mut wa) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0, (freq / 220.0).clamp(1.2, 5.5), phase, 110, true);
    wa.sine_wave(
        14.0,
        MINI_W - 14.0,
        MINI_H * 0.52,
        26.0 * pass_amp,
        (freq / 220.0).clamp(1.2, 5.5),
        phase,
        110,
        false,
    );
    sum_layers.push(stroke_layer(wb.finish(), pal.blue, 1.5, 0.65));
    sum_layers.push(stroke_layer(wa.finish(), col, 2.7, 1.0));

    // Chart: energy passing behind obstacle from 40 Hz to 4 kHz
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 40.0).ln() / (4000.0_f64 / 40.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 18.0) / 20.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(-6.0), fy(0.0)], &[fx(100.0), fx(500.0), fx(2000.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 40.0 * (4000.0_f64 / 40.0).powf(i as f64 / 100.0);
            let r = obs_w_m.max(obs_h_m) / (SPEED_OF_SOUND / f);
            let sh = (r * r) / (r * r + 0.45);
            let d = 20.0 * (1.0 - sh * 0.85).max(0.1).log10();
            (fx(f), fy(d))
        })
        .collect();
    let mut cp = SvgBuf::with_capacity(1024);
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));
    let pass_db = 20.0 * (1.0 - shadow_strength * 0.85).max(0.1).log10();
    let mut dot = SvgBuf::new();
    dot.circle(fx(freq), fy(pass_db), 4.5, 16);
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    let verdict = if lambda_m > 1.8 {
        format!("Bass bends straight around · λ = {lambda_m:.2} m")
    } else if lambda_m > 0.45 {
        format!("Partial shadow · λ = {lambda_m:.2} m")
    } else {
        format!("Sharp treble shadow · λ = {lambda_m:.2} m")
    };

    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("{freq:.0} Hz · wave {lambda_m:.2} m"),
        stage_top_label: "WAVES VS. FURNITURE".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Short ripples stop · long waves bend around".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Passes {:.0}%", pass_amp * 100.0),
        sum_badge_color: col,
        sum_readout: format!("{pass_db:.1} dB"),
        sum_readout_color: col,
        chart_title: "Sound behind obstacle (40 Hz–4 kHz)".into(),
        chart_badge: format!("shadow {shadow_pct:.0}%"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!("Object {:.2} m vs. wave length {lambda_m:.2} m", obs_w_m.max(obs_h_m)),
    }
}

/// Lab 7: Cutting a Resonance Peak vs Boosting a Cancellation Dip (ring-down & amp power).
pub fn render_eq_lesson(st: &LabState, pal: &Pal) -> FrameOut {
    let is_peak = st.eq_is_peak;
    let eq_db = st.eq_gain_db.clamp(-12.0, 12.0);
    let power_x = 10.0_f64.powf(eq_db / 10.0);
    let f0 = 80.0;

    // Peak mode: minimum-phase room resonance (+8 dB, long ringing 380 ms -> shortened by cutting!)
    // Dip mode: boundary/modal cancellation (-12 dB; boosting wastes huge amp power!)
    let net_db = if is_peak { 8.0 + eq_db } else { -12.0 + eq_db * 0.45 };
    let ring_ms =
        if is_peak { (380.0 * (1.0 + eq_db / 20.0)).clamp(110.0, 620.0) } else { 160.0 + eq_db.max(0.0) * 14.0 };
    let col = if is_peak {
        if net_db.abs() <= 2.5 {
            pal.green
        } else if eq_db > 1.0 {
            pal.red
        } else {
            pal.amber
        }
    } else if eq_db >= 4.0 {
        pal.red
    } else if eq_db > 0.5 {
        pal.amber
    } else {
        pal.green
    };

    // Stage: Large crisp animated Impulse Ring-Down comparison (Before vs After EQ!)
    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(36.0, 36.0, STAGE_W - 36.0, STAGE_H - 36.0, 64.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mid_y = STAGE_H * 0.54;
    let (x0, x1) = (56.0, STAGE_W - 56.0);
    let mut axis = SvgBuf::new();
    axis.line(x0, mid_y, x1, mid_y);
    stage_layers.push(stroke_layer(axis.finish(), pal.grid_strong, 1.2, 1.0));

    let decay_wave = |tau_ms: f64, amp: f64, dashed: bool| -> String {
        let mut b = SvgBuf::with_capacity(1024);
        let pts: Vec<(f64, f64)> = (0..=180)
            .map(|i| {
                let t = i as f64 / 180.0;
                let t_ms = t * 500.0;
                let env = (-t_ms / tau_ms * 2.3).exp();
                let y = mid_y - (t * TAU * 14.0 - st.phase * 0.4).sin() * env * amp;
                (x0 + t * (x1 - x0), y)
            })
            .collect();
        b.polyline(&pts, dashed);
        b.finish()
    };

    let base_tau = if is_peak { 380.0 } else { 150.0 };
    let base_amp = if is_peak { 130.0 } else { 42.0 };
    let after_amp = if is_peak {
        (130.0 * 10.0_f64.powf(eq_db / 20.0)).clamp(20.0, 165.0)
    } else {
        (42.0 * 10.0_f64.powf(eq_db * 0.45 / 20.0)).clamp(16.0, 96.0)
    };
    stage_layers.push(stroke_layer(decay_wave(base_tau, base_amp, false), pal.muted, 1.8, 0.42));
    stage_layers.push(stroke_layer(decay_wave(ring_ms, after_amp, false), col, 2.8, 0.96));

    // Power danger meter bar across top of stage
    let bar_x0 = 80.0;
    let bar_w = STAGE_W - 160.0;
    let bar_y = 66.0;
    let mut track = SvgBuf::new();
    track.line(bar_x0, bar_y, bar_x0 + bar_w, bar_y);
    stage_layers.push(stroke_layer(track.finish(), pal.grid_strong, 10.0, 1.0));
    let p_frac = ((power_x.log10() + 1.2) / 2.4).clamp(0.05, 1.0);
    let mut fill_b = SvgBuf::new();
    fill_b.line(bar_x0, bar_y, bar_x0 + bar_w * p_frac, bar_y);
    stage_layers.push(stroke_layer(fill_b.finish(), col, 10.0, 0.95));

    let pills = vec![
        stage_pill(STAGE_W * 0.5, 42.0, format!("Amplifier power: {power_x:.2}× ({eq_db:+.1} dB)"), col),
        stage_pill(x0 + 96.0, STAGE_H - 58.0, format!("After EQ ring: {ring_ms:.0} ms"), col),
    ];

    // Sum ribbon: speaker output amplitude vs heard result
    let mut sum_layers = sum_axis_layers(pal);
    let (mut ws_in, mut ws_out) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let in_amp = (18.0 * 10.0_f64.powf(eq_db / 20.0)).clamp(5.0, 42.0);
    let out_amp = if is_peak {
        (18.0 * 10.0_f64.powf(net_db / 20.0)).clamp(4.0, 40.0)
    } else {
        (10.0 * 10.0_f64.powf(eq_db * 0.45 / 20.0)).clamp(4.0, 26.0)
    };
    ws_in.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, in_amp, 2.5, st.phase, 90, true);
    ws_out.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, out_amp, 2.5, st.phase, 90, false);
    sum_layers.push(stroke_layer(ws_in.finish(), pal.blue, 1.5, 0.68));
    sum_layers.push(stroke_layer(ws_out.finish(), col, 2.7, 1.0));

    // Chart: 30..200 Hz peak/dip before & after EQ
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (200.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 16.0) / 30.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(8.0)], &[fx(50.0), fx(80.0), fx(140.0)], pal);
    let bell = |f: f64, gain: f64, q: f64| gain / (1.0 + ((f / f0 - f0 / f) * q).powi(2));
    let raw_pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 30.0 * (200.0_f64 / 30.0).powf(i as f64 / 100.0);
            let d = if is_peak { bell(f, 8.0, 4.0) } else { bell(f, -12.0, 5.5) };
            (fx(f), fy(d))
        })
        .collect();
    let after_pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 30.0 * (200.0_f64 / 30.0).powf(i as f64 / 100.0);
            let d = if is_peak {
                bell(f, 8.0, 4.0) + bell(f, eq_db, 4.0)
            } else {
                bell(f, -12.0, 5.5) + bell(f, eq_db * 0.85, 3.0) - bell(f, eq_db * 0.4, 7.0)
            };
            (fx(f), fy(d))
        })
        .collect();
    let mut zero_l = SvgBuf::new();
    zero_l.line(cx0, fy(0.0), cx1, fy(0.0));
    chart_layers.push(stroke_layer(zero_l.finish(), pal.grid_strong, 1.0, 1.0));
    let mut rp = SvgBuf::with_capacity(512);
    rp.polyline(&raw_pts, true);
    let mut ap = SvgBuf::with_capacity(512);
    ap.polyline(&after_pts, false);
    chart_layers.push(stroke_layer(rp.finish(), pal.muted, 1.4, 0.7));
    chart_layers.push(stroke_layer(ap.finish(), col, 2.3, 1.0));

    let verdict = if is_peak && eq_db <= -6.0 {
        format!("Clean fix! {power_x:.2}× power & faster decay")
    } else if !is_peak && eq_db >= 4.0 {
        format!("Warning: {power_x:.1}× power wasted on a dip!")
    } else if is_peak {
        format!("Peak at {f0:.0} Hz · try cutting −8 dB")
    } else {
        format!("Null dip at {f0:.0} Hz · move speaker instead of boosting")
    };

    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: if is_peak { "Loud bump (+8 dB)".into() } else { "Dead dip (−12 dB)".into() },
        stage_top_label: "HOW LONG THE NOTE RINGS (500 ms)".into(),
        stage_left_label: String::new(),
        stage_corner_note: "Faint = before EQ · Bright = after EQ".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("{power_x:.2}× amp power"),
        sum_badge_color: col,
        sum_readout: format!("{net_db:+.1} dB"),
        sum_readout_color: col,
        chart_title: if is_peak { "Loud bump before vs after" } else { "Dead dip before vs after" }.into(),
        chart_badge: format!("EQ {eq_db:+.1} dB"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Rule of thumb: EQ cuts peaks cleanly; move speakers to fix deep dips".into(),
    }
}
