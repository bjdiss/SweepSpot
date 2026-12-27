//! Labs 34–36: Baffle Step, Absorption vs. Diffusion (prime-7 QRD), and Sensitivity & Headroom.

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Smooth baffle-step transition (dB): −6.02 dB (4π) at low Hz to 0 dB (2π) above `f_b = 115 / w_m`.
pub(super) fn baffle_step_db(freq_hz: f64, width_m: f64) -> f64 {
    let f_b = 115.0 / width_m.max(0.08);
    let r = freq_hz.max(10.0) / f_b;
    20.0 * ((0.25 + r * r) / (1.0 + r * r)).sqrt().log10()
}

/// Net response combining baffle step, optional internal compensation, and optional wall proximity.
pub(super) fn baffle_net_db(freq_hz: f64, width_m: f64, internal_eq: bool, on_wall: bool) -> f64 {
    let raw = baffle_step_db(freq_hz, width_m);
    let comp = if internal_eq { -raw } else { 0.0 };
    let wall = if on_wall { 6.02 / (1.0 + (freq_hz / 180.0).powi(2)) } else { 0.0 };
    raw + comp + wall
}

/// Lower QRD design frequency (Hz) for prime N = 7 (`s_k = k² mod 7`, max = 4) with depth `d_max_cm`.
pub(super) fn qrd7_low_hz(depth_cm: f64) -> f64 {
    let d_max_m = (depth_cm * 0.01).max(0.03);
    // d_max = (4 / 7) * (λ₀ / 2) => f₀ = c * 4 / (14 * d_max).
    SPEED_OF_SOUND * 4.0 / (14.0 * d_max_m)
}

/// Maximum free-field SPL (dB) at `dist_m` from one speaker of `sens_db` (2.83 V / 1 m) and `watts`.
pub(super) fn max_spl_db(sens_db: f64, watts: f64, dist_m: f64) -> f64 {
    sens_db + 10.0 * watts.max(0.1).log10() - 20.0 * dist_m.max(0.5).log10()
}

/// Lab 34: Baffle Step — why small speakers sound thin away from a wall (4π vs 2π radiation).
pub fn render_baffle_step(st: &LabState, pal: &Pal) -> FrameOut {
    let w_cm = st.bs_width_cm.clamp(12.0, 45.0);
    let w_m = w_cm * 0.01;
    let f_b = 115.0 / w_m;
    let on_wall = st.bs_on_wall;
    let comp = st.bs_internal_eq;
    let bass_db = baffle_net_db(80.0, w_m, comp, on_wall);
    let col = if bass_db.abs() <= 2.2 {
        pal.green
    } else if bass_db > 3.5 {
        pal.red
    } else {
        pal.amber
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(28.0, 24.0, STAGE_W - 28.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let wall_x = 180.0;
    let spk_x = if on_wall { wall_x + 36.0 } else { 370.0 };
    let spk_y = STAGE_H * 0.50;
    let cab_h = (w_cm / 45.0 * 140.0).clamp(48.0, 140.0);

    if on_wall {
        let mut wall = SvgBuf::new();
        wall.rect(wall_x - 10.0, 24.0, 10.0, STAGE_H - 48.0);
        stage_layers.push(fill_layer(wall.finish(), pal.wall, 1.0));
        let mut hatch = SvgBuf::new();
        hatch.hatch_left_wall(32.0, STAGE_H - 32.0, wall_x - 10.0, 8.0, 12.0);
        stage_layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));
    }

    let clip = (if on_wall { wall_x } else { 28.0 }, 24.0, STAGE_W - 28.0, STAGE_H - 24.0);
    let travel = (st.phase / TAU).rem_euclid(1.0) * 96.0;
    let (mut w_bass, mut w_mid) = (SvgBuf::new(), SvgBuf::new());
    for k in 0..4 {
        let r = travel + k as f64 * 96.0;
        if r > 14.0 {
            w_bass.circle_clipped(spk_x, spk_y, r, 64, false, clip);
            // Mid/high waves above f_b radiate forward (right hemisphere: x >= spk_x).
            w_mid.circle_clipped(spk_x, spk_y, r * 0.72, 64, false, (spk_x, 24.0, STAGE_W - 28.0, STAGE_H - 24.0));
        }
    }
    stage_layers.push(stroke_layer(w_bass.finish(), pal.violet, 2.0, 0.45));
    stage_layers.push(stroke_layer(w_mid.finish(), pal.blue, 1.9, 0.72));

    let nodes = vec![
        stage_node(4, spk_x, spk_y, 44.0, cab_h, &format!("{w_cm:.0} cm"), pal.blue, 0.0, 0.95),
        stage_node(2, STAGE_W - 96.0, spk_y, 26.0, 26.0, "Ears", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(spk_x, spk_y - cab_h * 0.5 - 24.0, format!("Transition f_b ≈ {f_b:.0} Hz"), pal.amber),
        stage_pill(STAGE_W - 128.0, spk_y - 36.0, format!("80 Hz bass: {bass_db:+.1} dB"), col),
        stage_pill(
            if on_wall { wall_x + 78.0 } else { spk_x - 94.0 },
            spk_y + cab_h * 0.5 + 34.0,
            if on_wall { "Wall reflects bass forward!" } else { "Bass wraps behind box (4π)" },
            if on_wall { pal.amber } else { pal.violet },
        ),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let bass_amp = (22.0 * 10.0_f64.powf(bass_db / 20.0)).clamp(6.0, 40.0);
    let (mut wm, mut wb) = (SvgBuf::new(), SvgBuf::new());
    wm.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0, 4.5, st.phase, 96, true);
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, bass_amp, 1.6, st.phase, 96, false);
    sum_layers.push(stroke_layer(wm.finish(), pal.blue, 1.5, 0.65));
    sum_layers.push(stroke_layer(wb.finish(), col, 2.7, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 40.0).ln() / (4000.0_f64 / 40.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 9.0) / 18.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-6.0), fy(0.0), fy(6.0)], &[fx(100.0), fx(500.0), fx(2000.0)], pal);
    let curve = |eq_on: bool, wall_on: bool| -> Vec<(f64, f64)> {
        (0..=100)
            .map(|i| {
                let f = 40.0 * (4000.0_f64 / 40.0).powf(i as f64 / 100.0);
                (fx(f), fy(baffle_net_db(f, w_m, eq_on, wall_on)))
            })
            .collect()
    };
    let (mut rp, mut cp, mut fl) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    rp.polyline(&curve(false, false), true);
    cp.polyline(&curve(comp, on_wall), false);
    fl.dashed_line(fx(f_b.clamp(40.0, 4000.0)), cy0, fx(f_b.clamp(40.0, 4000.0)), cy1, 3.0, 3.0);
    chart_layers.push(stroke_layer(rp.finish(), pal.muted, 1.3, 0.65));
    chart_layers.push(stroke_layer(fl.finish(), pal.amber, 1.2, 0.75));
    chart_layers.push(stroke_layer(cp.finish(), col, 2.3, 1.0));

    let verdict = if comp && on_wall {
        format!("Muddy! +{bass_db:.1} dB bass bump (double boost)")
    } else if !comp && !on_wall {
        format!("Thin! {bass_db:.1} dB bass droop in open space")
    } else {
        format!("Balanced! {bass_db:+.1} dB bass relative to mids")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("Baffle {w_cm:.0} cm · f_b {f_b:.0} Hz"),
        stage_top_label: "4π WRAP VS. 2π FORWARD".into(),
        stage_left_label: if on_wall { "WALL" } else { "OPEN" }.into(),
        stage_corner_note: "Violet = wraps around · Blue = blocked by face".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if comp { "Internal EQ ON" } else { "No baffle EQ" }.into(),
        sum_badge_color: col,
        sum_readout: format!("{bass_db:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Low-end tilt across 40 Hz–4 kHz".into(),
        chart_badge: format!("f_b {f_b:.0} Hz"),
        chart_badge_color: pal.amber,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Narrow cabinets drop −6 dB below 115 ÷ width (m); wall placement restores it".into(),
    }
}

/// Lab 35: Absorption vs. Diffusion — bare slapback, dead absorber, and prime-7 QRD scatter.
pub fn render_diffusion(st: &LabState, pal: &Pal) -> FrameOut {
    let mode = st.df_mode.clamp(0, 2); // 0 bare, 1 absorber, 2 QRD diffuser
    let depth_cm = st.df_depth_cm.clamp(5.0, 20.0);
    let f_low = qrd7_low_hz(depth_cm);
    let f_hi = SPEED_OF_SOUND / (2.0 * 0.05); // 5 cm well width => ~3.4 kHz
    let col = match mode {
        0 => pal.red,
        1 => pal.green,
        _ => pal.violet,
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(28.0, 24.0, STAGE_W - 28.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let wall_x = STAGE_W - 140.0;
    let mid_y = STAGE_H * 0.50;
    let mut wall = SvgBuf::new();
    wall.rect(wall_x, 28.0, 14.0, STAGE_H - 56.0);
    stage_layers.push(fill_layer(wall.finish(), pal.wall, 1.0));

    // Draw treatment face at the reflection zone.
    let seq = [0, 1, 4, 2, 2, 4, 1];
    let well_h = 34.0;
    let top_y = mid_y - 3.5 * well_h;
    let max_px = (depth_cm / 20.0) * 68.0;
    if mode == 1 {
        let mut ab = SvgBuf::new();
        ab.rect(wall_x - 36.0, top_y, 36.0, 7.0 * well_h);
        stage_layers.push(fill_layer(ab.finish(), pal.green, 0.45));
    } else if mode == 2 {
        let mut wells = SvgBuf::new();
        for (i, &s) in seq.iter().enumerate() {
            let d = (s as f64 / 4.0) * max_px;
            let wy = top_y + i as f64 * well_h;
            wells.rect(wall_x - (max_px - d), wy + 1.0, max_px - d, well_h - 2.0);
        }
        stage_layers.push(fill_layer(wells.finish(), pal.violet, 0.55));
    }

    // Incident ray + resulting bounce pattern (specular spike vs damped vs QRD hemisphere scatter).
    let src_x = 120.0;
    let src_y = mid_y - 60.0;
    let hit_x = match mode {
        1 => wall_x - 36.0,
        2 => wall_x - max_px,
        _ => wall_x,
    };
    let mut inc = SvgBuf::new();
    inc.line(src_x, src_y, hit_x, mid_y);
    stage_layers.push(stroke_layer(inc.finish(), pal.blue, 2.4, 0.92));
    let mut ref_b = SvgBuf::new();
    let prog = (st.phase / (TAU * 1.3)).rem_euclid(1.0);
    let mut dots = SvgBuf::new();
    match mode {
        0 => {
            let (tx, ty) = (src_x + 40.0, mid_y + 72.0);
            ref_b.line(hit_x, mid_y, tx, ty);
            dots.circle(hit_x + (tx - hit_x) * prog, mid_y + (ty - mid_y) * prog, 5.5, 16);
        }
        1 => {
            let (tx, ty) = (hit_x - 95.0, mid_y + 24.0);
            ref_b.dashed_line(hit_x, mid_y, tx, ty, 4.0, 4.0);
            dots.circle(hit_x + (tx - hit_x) * prog, mid_y + (ty - mid_y) * prog, 3.2, 12);
        }
        _ => {
            for a_deg in [-58.0_f64, -36.0, -16.0, 4.0, 24.0, 44.0, 62.0] {
                let a = a_deg.to_radians();
                let len = 250.0;
                let (tx, ty) = (hit_x - a.cos() * len, mid_y + a.sin() * len);
                ref_b.dashed_line(hit_x, mid_y, tx, ty, 5.0, 4.0);
                dots.circle(hit_x + (tx - hit_x) * prog, mid_y + (ty - mid_y) * prog, 3.6, 12);
            }
        }
    }
    stage_layers.push(stroke_layer(ref_b.finish(), col, if mode == 0 { 3.0 } else { 1.7 }, 0.88));
    stage_layers.push(fill_layer(dots.finish(), col, 0.92));

    let nodes = vec![stage_node(0, src_x, src_y, 34.0, 34.0, "Spk", pal.blue, st.phase.sin() * 0.3, 1.0)];
    let pills = vec![
        stage_pill(
            wall_x - 108.0,
            top_y - 22.0,
            match mode {
                0 => "Bare wall (mirror bounce)".into(),
                1 => "Porous absorber (quiet)".into(),
                _ => format!("QRD N=7 ({depth_cm:.0} cm deep)"),
            },
            col,
        ),
        stage_pill(
            260.0,
            STAGE_H - 46.0,
            if mode == 2 {
                format!("Scatters {f_low:.0} Hz – {:.1} kHz", f_hi / 1000.0)
            } else if mode == 1 {
                "Removes energy (deadens room)".into()
            } else {
                "Fires one loud echo straight back".into()
            },
            col,
        ),
    ];

    // Sum ribbon: Energy-time reflection comparison.
    let mut sum_layers = Vec::new();
    let by = MINI_H * 0.82;
    let mut axis = SvgBuf::new();
    axis.line(14.0, by, MINI_W - 14.0, by);
    sum_layers.push(stroke_layer(axis.finish(), pal.grid_strong, 1.2, 1.0));
    let mut bars = SvgBuf::new();
    bars.line(48.0, by, 48.0, 18.0);
    sum_layers.push(stroke_layer(bars.finish(), pal.blue, 3.6, 1.0));
    let mut eb = SvgBuf::new();
    match mode {
        0 => eb.line(210.0, by, 210.0, 26.0),
        1 => eb.line(210.0, by, 210.0, by - 14.0),
        _ => {
            for (k, h) in [0.34, 0.28, 0.32, 0.24, 0.29, 0.22, 0.18].into_iter().enumerate() {
                let x = 185.0 + k as f64 * 26.0;
                eb.line(x, by, x, by - 78.0 * h);
            }
        }
    }
    sum_layers.push(stroke_layer(eb.finish(), col, 3.2, 0.95));

    // Chart: diffusion effectiveness across 200 Hz..8 kHz.
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 200.0).ln() / (8000.0_f64 / 200.0).ln() * (cx1 - cx0);
    let fy = |v: f64| cy1 - v.clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(0.5)], &[fx(500.0), fx(1500.0), fx(4000.0)], pal);
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 200.0 * (8000.0_f64 / 200.0).powf(i as f64 / 100.0);
            let sc = match mode {
                0 => 0.06,
                1 => 0.12 + 0.08 * (f / 1000.0).min(1.0),
                _ => {
                    let lo = 1.0 / (1.0 + (f_low / f).powi(4));
                    let hi = 1.0 / (1.0 + (f / (f_hi * 1.15)).powi(4));
                    (0.08 + 0.80 * lo * hi).clamp(0.05, 0.95)
                }
            };
            (fx(f), fy(sc))
        })
        .collect();
    let mut cp = SvgBuf::new();
    cp.polyline(&pts, false);
    chart_layers.push(stroke_layer(cp.finish(), col, 2.3, 1.0));
    if mode == 2 {
        let mut marks = SvgBuf::new();
        if (200.0..=8000.0).contains(&f_low) {
            marks.dashed_line(fx(f_low), cy0, fx(f_low), cy1, 3.0, 3.0);
        }
        marks.dashed_line(fx(f_hi), cy0, fx(f_hi), cy1, 3.0, 3.0);
        chart_layers.push(stroke_layer(marks.finish(), pal.amber, 1.2, 0.8));
    }

    FrameOut {
        verdict_text: match mode {
            0 => "Bare wall shoots a sharp echo straight back".into(),
            1 => "Absorber removes echo energy — quiet & tight".into(),
            _ => format!("Diffuser keeps energy alive & scatters {f_low:.0}–{:.0} Hz", f_hi),
        },
        verdict_color: col,
        stage_badge: match mode {
            0 => "Bare wall",
            1 => "Absorber",
            _ => "QRD diffuser",
        }
        .into(),
        stage_top_label: "ABSORB VS. SCATTER".into(),
        stage_left_label: "ROOM".into(),
        stage_corner_note: "Sequence: [0, 1, 4, 2, 2, 4, 1] prime-7 QRD".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: match mode {
            0 => "1 harsh spike",
            1 => "Echo swallowed",
            _ => "Smeared soft cluster",
        }
        .into(),
        sum_badge_color: col,
        sum_readout: match mode {
            0 => "Full bounce".into(),
            1 => "Damped".into(),
            _ => format!("{f_low:.0} Hz+"),
        },
        sum_readout_color: col,
        chart_title: "Scattering vs. frequency (200 Hz–8 kHz)".into(),
        chart_badge: if mode == 2 { "QRD band" } else { "Low scatter" }.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Absorb first side reflections; diffuse far rear walls to keep rooms spacious".into(),
    }
}

/// Lab 36: Speaker Sensitivity & Dynamic Headroom (why 84 vs 93 dB beats huge amps).
pub fn render_sensitivity(st: &LabState, pal: &Pal) -> FrameOut {
    let sens = st.sn_sens_db.clamp(82.0, 96.0);
    let watts = st.sn_watts.clamp(20.0, 300.0);
    let dist = st.sn_dist_m.clamp(1.0, 5.0);
    let avg_spl = 78.0;
    let crest_db = if st.sn_cinema_peaks { 20.0 } else { 12.0 };
    let peak_need = avg_spl + crest_db;
    let amp_max = max_spl_db(sens, watts, dist);
    let headroom = amp_max - peak_need;
    let req_w = 10.0_f64.powf((peak_need - sens + 20.0 * dist.log10()) / 10.0);
    let col = if headroom >= 3.0 {
        pal.green
    } else if headroom >= 0.0 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(28.0, 24.0, STAGE_W - 28.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let spk_x = 104.0;
    let seat_x = 160.0 + ((dist - 1.0) / 4.0) * 290.0;
    let spk_y = 148.0;
    let mut dist_l = SvgBuf::new();
    dist_l.dashed_line(spk_x, spk_y, seat_x, spk_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(dist_l.finish(), pal.blue, 1.7, 0.8));

    // Three right-hand vertical SPL meters: Avg, Peak need, Amp ceiling.
    let (my0, my1) = (64.0, 354.0);
    let my = |spl: f64| my1 - ((spl - 65.0) / 45.0).clamp(0.0, 1.0) * (my1 - my0);
    let meter_xs = [528.0, 608.0, 688.0];
    let vals = [(avg_spl, pal.blue), (peak_need, pal.amber), (amp_max, col)];
    for (&mx, &(v, c)) in meter_xs.iter().zip(vals.iter()) {
        let mut tr = SvgBuf::new();
        tr.rect(mx - 20.0, my0, 40.0, my1 - my0);
        stage_layers.push(fill_layer(tr.finish(), pal.grid_strong, 0.7));
        let mut fl = SvgBuf::new();
        let top = my(v);
        fl.rect(mx - 20.0, top, 40.0, my1 - top);
        stage_layers.push(fill_layer(fl.finish(), c, 0.88));
    }
    let mut ceil_l = SvgBuf::new();
    ceil_l.dashed_line(496.0, my(peak_need), 720.0, my(peak_need), 4.0, 3.0);
    stage_layers.push(stroke_layer(ceil_l.finish(), pal.red, 1.4, 0.82));

    let nodes = vec![
        stage_node(0, spk_x, spk_y, 38.0, 38.0, &format!("{sens:.0} dB"), pal.blue, st.phase.sin() * 0.35, 1.0),
        stage_node(2, seat_x, spk_y, 30.0, 30.0, "Seat", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill((spk_x + seat_x) * 0.5, spk_y - 30.0, format!("{dist:.1} m away"), pal.blue),
        stage_pill(275.0, 290.0, format!("Peaks need {req_w:.0} W (you have {watts:.0} W)"), col),
        stage_pill(meter_xs[0], my1 + 22.0, format!("Avg {:.0}", avg_spl), pal.blue),
        stage_pill(meter_xs[1], my1 + 22.0, format!("Peak {:.0}", peak_need), pal.amber),
        stage_pill(meter_xs[2], my1 + 22.0, format!("Max {:.1}", amp_max), col),
    ];

    // Sum ribbon: clean peak wave vs hard-clipped flat-top wave when headroom < 0.
    let mut sum_layers = sum_axis_layers(pal);
    let mut wp = SvgBuf::new();
    let clip_lim = if headroom < 0.0 { 10.0_f64.powf(headroom / 20.0) } else { 1.0 };
    let pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let t = i as f64 / 100.0;
            let raw = (t * TAU * 3.0 - st.phase).sin();
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - raw.clamp(-clip_lim, clip_lim) * 32.0)
        })
        .collect();
    wp.polyline(&pts, false);
    sum_layers.push(stroke_layer(wp.finish(), col, 2.7, 1.0));

    // Chart: Max SPL vs sensitivity (82..96 dB) with horizontal peak-demand line.
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |s: f64| cx0 + (s - 82.0) / 14.0 * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d - 75.0) / 35.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(85.0), fy(95.0), fy(105.0)], &[fx(86.0), fx(90.0), fx(94.0)], pal);
    let pts_c: Vec<(f64, f64)> = (0..=28)
        .map(|i| {
            let s = 82.0 + i as f64 * 0.5;
            (fx(s), fy(max_spl_db(s, watts, dist)))
        })
        .collect();
    let (mut cp, mut nd, mut dot) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    cp.polyline(&pts_c, false);
    nd.dashed_line(cx0, fy(peak_need), cx1, fy(peak_need), 4.0, 3.0);
    dot.circle(fx(sens), fy(amp_max), 4.8, 16);
    chart_layers.push(stroke_layer(nd.finish(), pal.amber, 1.4, 0.85));
    chart_layers.push(stroke_layer(cp.finish(), pal.blue, 2.2, 1.0));
    chart_layers.push(fill_layer(dot.finish(), col, 1.0));

    let verdict = if headroom < 0.0 {
        format!("Clips by {:.1} dB on peaks! Needs {req_w:.0} W (or +6 dB sens)", -headroom)
    } else {
        format!("Clean +{headroom:.1} dB headroom ({amp_max:.1} dB max @ {dist:.1} m)")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("{watts:.0} W · {sens:.0} dB/2.83V"),
        stage_top_label: "SENSITIVITY & PEAKS".into(),
        stage_left_label: "1 SPK".into(),
        stage_corner_note: "+6 dB speaker sensitivity = 4× bigger amp!".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if headroom < 0.0 { "Amp clipping!" } else { "Clean peaks" }.into(),
        sum_badge_color: col,
        sum_readout: format!("{headroom:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Max SPL vs. sensitivity (82–96 dB)".into(),
        chart_badge: format!("Need {peak_need:.0} dB"),
        chart_badge_color: pal.amber,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Single speaker: Sens + 10·log₁₀(W) − 20·log₁₀(m); peaks dwarf average loudness".into(),
    }
}
