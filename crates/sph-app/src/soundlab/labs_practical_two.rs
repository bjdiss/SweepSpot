//! Labs 37–39: Cabin / Room Gain, Smoothing & Raw Sweeps, and Pink vs. White Noise.

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Room pressurization gain (dB) below `f₁ = c / (2L)` (+12 dB/oct ideal sealed, rolled off if leaky).
pub(super) fn room_gain_db(freq_hz: f64, length_m: f64, sealed: bool) -> f64 {
    let f1 = SPEED_OF_SOUND / (2.0 * length_m.max(1.5));
    let ideal_db = 10.0 * (1.0 + (0.72 * f1 / freq_hz.max(10.0)).powi(4)).log10();
    if sealed {
        ideal_db.min(18.0)
    } else {
        // Typical drywall/doors leak pressure slowly below ~28 Hz.
        let leak = (freq_hz / 28.0).powi(2) / (1.0 + (freq_hz / 28.0).powi(2));
        (ideal_db * leak * 0.55).min(12.0)
    }
}

/// Sealed subwoofer free-field response (2nd-order Butterworth HPF, f₃ = 40 Hz, −12 dB/oct below).
fn sealed_sub_db(freq_hz: f64) -> f64 {
    let r = freq_hz.max(10.0) / 40.0;
    let r2 = r * r;
    20.0 * (r2 / ((1.0 - r2).powi(2) + 2.0 * r2).sqrt()).max(0.01).log10()
}

/// Realistic multi-mode raw room response (50 Hz–2 kHz) for demonstrating fractional-octave smoothing.
fn raw_sweep_db(freq_hz: f64) -> f64 {
    let bell = |f0: f64, g: f64, q: f64| g / (1.0 + ((freq_hz / f0 - f0 / freq_hz) * q).powi(2));
    let comb = if freq_hz > 260.0 {
        3.2 * ((freq_hz / 170.0) * TAU).sin() * ((freq_hz - 260.0) / 300.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    bell(72.0, 7.0, 3.6) + bell(118.0, -13.5, 16.0) + bell(165.0, 4.5, 8.0) + bell(215.0, -10.5, 15.0) + comb
}

/// Power-averaged fractional-octave smoothing over log-spaced `vals`.
pub(super) fn smooth_power_db(freqs: &[f64], vals: &[f64], oct_width: f64) -> Vec<f64> {
    if oct_width <= 0.001 {
        return vals.to_vec();
    }
    let half_log = 0.5 * oct_width * 2.0_f64.ln();
    let lin: Vec<f64> = vals.iter().map(|&d| 10.0_f64.powf(d / 10.0)).collect();
    freqs
        .iter()
        .map(|&f| {
            let lf = f.ln();
            let mut sum = 0.0;
            let mut cnt = 0usize;
            for (j, &fj) in freqs.iter().enumerate() {
                if (fj.ln() - lf).abs() <= half_log {
                    sum += lin[j];
                    cnt += 1;
                }
            }
            10.0 * (sum / cnt.max(1) as f64).max(1e-6).log10()
        })
        .collect()
}

/// Exact spectral slope (dB/oct) for noise kind (0 white, 1 pink, 2 brown) in RTA (octave) or FFT (Hz) view.
pub(super) fn noise_slope_db_oct(kind: i32, log_rta: bool) -> f64 {
    let per_hz = match kind {
        0 => 0.0,
        1 => -3.01,
        _ => -6.02,
    };
    if log_rta {
        per_hz + 3.01
    } else {
        per_hz
    }
}

/// Lab 37: Cabin / Room Gain — why small rooms & cars turn sealed subs into 20 Hz monsters.
pub fn render_room_gain(st: &LabState, pal: &Pal) -> FrameOut {
    let len = st.cg_length_m.clamp(2.2, 7.0);
    let sealed = st.cg_sealed;
    let f1 = SPEED_OF_SOUND / (2.0 * len);
    let gain_25 = room_gain_db(25.0, len, sealed);
    let total_25 = sealed_sub_db(25.0) + gain_25;
    let col = if total_25 > -3.0 {
        pal.green
    } else if total_25 > -7.5 {
        pal.amber
    } else {
        pal.red
    };

    let (x0, x1) = (68.0, 68.0 + (len / 7.0) * (STAGE_W - 136.0));
    let (y0, y1) = (96.0, STAGE_H - 92.0);
    let osc = st.phase.cos();
    let (nx0, nx1, ny0, ny1) = (x0 / STAGE_W, x1 / STAGE_W, y0 / STAGE_H, y1 / STAGE_H);
    // Below f₁, pressure rises uniformly everywhere in phase (piston pressurization!).
    let strength = (gain_25 / 14.0).clamp(0.18, 1.0);
    let field = new_field_image(180, 104, |nx, ny| {
        if nx < nx0 || nx > nx1 || ny < ny0 || ny > ny1 {
            return blend_rgb(pal.mirror_bg, pal.blue, 0.0);
        }
        let u = (nx - nx0) / (nx1 - nx0);
        let p = osc * (0.78 + 0.22 * (1.0 - u));
        blend_rgb(pal.bg, if p >= 0.0 { pal.red } else { pal.blue }, p.abs() * 0.44 * strength)
    });

    let mut stage_layers = Vec::new();
    let mut box_w = SvgBuf::new();
    box_w.rect(x0, y0, x1 - x0, y1 - y0);
    stage_layers.push(stroke_layer(box_w.finish(), if sealed { pal.wall } else { pal.amber }, 3.2, 1.0));
    let mut grid = SvgBuf::new();
    grid.grid(x0, y0, x1, y1, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let mid_y = (y0 + y1) * 0.5;
    let nodes = vec![
        stage_node(5, x0 + 28.0, mid_y, 34.0, 34.0, "Sub", pal.violet, osc * 0.5, 1.0),
        stage_node(2, x1 - 44.0, mid_y, 26.0, 26.0, "Ears", col, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill((x0 + x1) * 0.5, y0 - 22.0, format!("Length {len:.1} m · f₁ = {f1:.0} Hz"), pal.violet),
        stage_pill((x0 + x1) * 0.5, y1 + 26.0, format!("25 Hz room gain: +{gain_25:.1} dB"), col),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut w_sub, mut w_in) = (SvgBuf::new(), SvgBuf::new());
    w_sub.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 12.0, 1.6, st.phase, 84, true);
    let a_in = (12.0 * 10.0_f64.powf(gain_25 / 20.0)).clamp(10.0, 38.0);
    w_in.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, a_in, 1.6, st.phase, 84, false);
    sum_layers.push(stroke_layer(w_sub.finish(), pal.muted, 1.5, 0.65));
    sum_layers.push(stroke_layer(w_in.finish(), col, 2.7, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 15.0).ln() / (120.0_f64 / 15.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 18.0) / 36.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(12.0)], &[fx(25.0), fx(40.0), fx(80.0)], pal);
    let (mut p_sub, mut p_rg, mut p_tot) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..=90 {
        let f = 15.0 * (120.0_f64 / 15.0).powf(i as f64 / 90.0);
        let s = sealed_sub_db(f);
        let g = room_gain_db(f, len, sealed);
        p_sub.push((fx(f), fy(s)));
        p_rg.push((fx(f), fy(g)));
        p_tot.push((fx(f), fy(s + g)));
    }
    let (mut bs, mut br, mut bt, mut f1_l) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    bs.polyline(&p_sub, true);
    br.polyline(&p_rg, false);
    bt.polyline(&p_tot, false);
    f1_l.dashed_line(fx(f1.clamp(15.0, 120.0)), cy0, fx(f1.clamp(15.0, 120.0)), cy1, 3.0, 3.0);
    chart_layers.push(stroke_layer(bs.finish(), pal.muted, 1.3, 0.72));
    chart_layers.push(stroke_layer(br.finish(), pal.violet, 1.9, 0.85));
    chart_layers.push(stroke_layer(f1_l.finish(), pal.amber, 1.2, 0.8));
    chart_layers.push(stroke_layer(bt.finish(), col, 2.4, 1.0));

    FrameOut {
        verdict_text: format!("Below {f1:.0} Hz whole room pressurizes · +{gain_25:.1} dB @ 25 Hz"),
        verdict_color: col,
        stage_badge: if sealed { "Sealed / stiff" } else { "Leaky drywall" }.into(),
        stage_top_label: "UNIFORM ROOM PRESSURIZATION".into(),
        stage_left_label: "SUB".into(),
        stage_corner_note: "Whole room pulses in unison below f₁ = c / (2L)".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("25 Hz gain +{gain_25:.1} dB"),
        sum_badge_color: col,
        sum_readout: format!("{total_25:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Sub + room gain (15–120 Hz)".into(),
        chart_badge: format!("f₁ {f1:.0} Hz"),
        chart_badge_color: pal.amber,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Smaller & tighter rooms act like pressure chambers (+12 dB/oct ideal below f₁)".into(),
    }
}

/// Lab 38: Smoothing & Raw Sweeps — why raw seismographs fool you into over-EQing.
pub fn render_smoothing(st: &LabState, pal: &Pal) -> FrameOut {
    const N: usize = 200;
    let mode = st.sm_mode.clamp(0, 3); // 0 raw, 1 1/12 oct, 2 1/3 oct, 3 psychoacoustic
    let freqs: Vec<f64> = (0..N).map(|i| 45.0 * (2000.0_f64 / 45.0).powf(i as f64 / (N - 1) as f64)).collect();
    let raw: Vec<f64> = freqs.iter().map(|&f| raw_sweep_db(f)).collect();
    let psy_smooth = || -> Vec<f64> {
        // Psychoacoustic-inspired: finer in bass (1/6 oct), wider above 300 Hz (1/2 oct).
        let bass = smooth_power_db(&freqs, &raw, 1.0 / 6.0);
        let wide = smooth_power_db(&freqs, &raw, 0.5);
        freqs
            .iter()
            .enumerate()
            .map(|(i, &f)| {
                let t = ((f / 120.0).ln() / (500.0_f64 / 120.0).ln()).clamp(0.0, 1.0);
                bass[i] * (1.0 - t) + wide[i] * t
            })
            .collect()
    };
    let sm = match mode {
        0 => raw.clone(),
        1 => smooth_power_db(&freqs, &raw, 1.0 / 12.0),
        2 => smooth_power_db(&freqs, &raw, 1.0 / 3.0),
        _ => psy_smooth(),
    };
    let eq_curve: Vec<f64> = (0..N)
        .map(|i| {
            if st.sm_chase_eq {
                (-raw[i]).clamp(-9.0, 9.0)
            } else {
                // Sensible single broad cut targeting the real 72 Hz modal hump.
                let r = freqs[i] / 72.0;
                -6.5 / (1.0 + ((r - 1.0 / r) * 3.5).powi(2))
            }
        })
        .collect();
    let span_db =
        sm.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - sm.iter().cloned().fold(f64::INFINITY, f64::min);
    let col = if st.sm_chase_eq {
        pal.red
    } else if mode >= 2 {
        pal.green
    } else {
        pal.amber
    };

    let mut stage_layers = Vec::new();
    let (sx0, sx1, sy0, sy1) = (58.0, STAGE_W - 44.0, 48.0, STAGE_H - 54.0);
    let fx = |f: f64| sx0 + (f / 45.0).ln() / (2000.0_f64 / 45.0).ln() * (sx1 - sx0);
    let fy = |d: f64| sy1 - ((d + 16.0) / 28.0).clamp(0.0, 1.0) * (sy1 - sy0);
    let mut g = mini_grid(sx0, sy0, sx1, sy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(72.0), fx(200.0), fx(1000.0)], pal);
    stage_layers.append(&mut g);
    let raw_pts: Vec<(f64, f64)> = (0..N).map(|i| (fx(freqs[i]), fy(raw[i]))).collect();
    let sm_pts: Vec<(f64, f64)> = (0..N).map(|i| (fx(freqs[i]), fy(sm[i]))).collect();
    let (mut rp, mut sp) = (SvgBuf::with_capacity(1024), SvgBuf::with_capacity(1024));
    rp.polyline(&raw_pts, false);
    sp.polyline(&sm_pts, false);
    stage_layers.push(stroke_layer(rp.finish(), pal.muted, 1.2, 0.42));
    stage_layers.push(stroke_layer(sp.finish(), col, 2.7, 1.0));

    let label = ["Raw (0 oct)", "1/12 octave", "1/3 octave", "Psychoacoustic"][mode as usize];
    let pills = vec![
        stage_pill(fx(72.0), fy(7.0) - 18.0, "Real broad hump (cut gently)", pal.green),
        stage_pill(fx(118.0), fy(-13.5) + 18.0, "Narrow dip (leave alone!)", pal.red),
        stage_pill(STAGE_W - 126.0, sy0 + 18.0, format!("Swing {span_db:.1} dB"), col),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let eq_pts: Vec<(f64, f64)> = (0..N)
        .map(|i| (14.0 + i as f64 / (N - 1) as f64 * (MINI_W - 28.0), MINI_H * 0.52 - eq_curve[i] * 3.6))
        .collect();
    let mut ep = SvgBuf::new();
    ep.polyline(&eq_pts, false);
    sum_layers.push(stroke_layer(ep.finish(), if st.sm_chase_eq { pal.red } else { pal.green }, 2.4, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fy_c = |v: f64| cy1 - (v / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy_c(8.0), fy_c(16.0)], &[], pal);
    let swing_of = |s: &[f64]| {
        s.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - s.iter().cloned().fold(f64::INFINITY, f64::min)
    };
    let spans = [
        swing_of(&raw),
        swing_of(&smooth_power_db(&freqs, &raw, 1.0 / 12.0)),
        swing_of(&smooth_power_db(&freqs, &raw, 1.0 / 3.0)),
        swing_of(&psy_smooth()),
    ];
    let step = (cx1 - cx0) / 4.0;
    for (i, &v) in spans.iter().enumerate() {
        let mut bar = SvgBuf::new();
        bar.rect(cx0 + step * (i as f64 + 0.18), fy_c(v), step * 0.64, cy1 - fy_c(v));
        chart_layers.push(fill_layer(bar.finish(), if i == mode as usize { col } else { pal.muted }, 0.85));
    }

    FrameOut {
        verdict_text: if st.sm_chase_eq {
            "Chasing raw wiggles adds giant ringing filters!".into()
        } else {
            format!("{label}: visual swing drops to {span_db:.1} dB")
        },
        verdict_color: col,
        stage_badge: label.into(),
        stage_top_label: "RAW VS. SMOOTHED SWEEP".into(),
        stage_left_label: "dB".into(),
        stage_corner_note: "Faint gray = raw sweep · Bright = smoothed".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: if st.sm_chase_eq { "Over-EQing raw dips!" } else { "1 broad cut @ 72 Hz" }.into(),
        sum_badge_color: if st.sm_chase_eq { pal.red } else { pal.green },
        sum_readout: format!("{span_db:.1} dB"),
        sum_readout_color: col,
        chart_title: "Peak-to-dip swing by smoothing".into(),
        chart_badge: label.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Your ears blur narrow high-Q dips; EQ broad tonal trends, never raw grass".into(),
    }
}

/// Lab 39: Pink vs. White Noise — why engineers measure rooms with pink noise, not white.
pub fn render_noise(st: &LabState, pal: &Pal) -> FrameOut {
    let kind = st.ns_kind.clamp(0, 2); // 0 white, 1 pink, 2 brown
    let log_rta = st.ns_log_view;
    let slope = noise_slope_db_oct(kind, log_rta);
    let col = if slope.abs() < 0.2 {
        pal.green
    } else if slope > 0.0 {
        pal.red
    } else {
        pal.violet
    };
    let name = ["White noise", "Pink noise", "Brown noise"][kind as usize];

    let mut stage_layers = Vec::new();
    let (bx0, bx1, by0, by1) = (64.0, STAGE_W - 64.0, 58.0, STAGE_H - 64.0);
    let fy = |d: f64| by1 - ((d + 22.0) / 44.0).clamp(0.0, 1.0) * (by1 - by0);
    let mut g = mini_grid(bx0, by0, bx1, by1, &[fy(-12.0), fy(0.0), fy(12.0)], &[], pal);
    stage_layers.append(&mut g);
    let mut z = SvgBuf::new();
    z.dashed_line(bx0, fy(0.0), bx1, fy(0.0), 4.0, 3.0);
    stage_layers.push(stroke_layer(z.finish(), pal.grid_strong, 1.2, 1.0));

    let bands = 8usize;
    let step = (bx1 - bx0) / bands as f64;
    let labels = ["63", "125", "250", "500", "1k", "2k", "4k", "8k"];
    let mut pills = Vec::new();
    for (i, label) in labels.iter().enumerate().take(bands) {
        let oct = i as f64 - 3.5; // centered around ~707 Hz
        let jitter = 0.65 * (st.phase * (1.7 + i as f64 * 0.43) + i as f64 * 2.1).sin();
        let db = slope * oct + jitter;
        let x = bx0 + step * (i as f64 + 0.16);
        let y_top = fy(db);
        let mut bar = SvgBuf::new();
        bar.rect(x, y_top, step * 0.68, by1 - y_top);
        stage_layers.push(fill_layer(bar.finish(), col, 0.85));
        pills.push(stage_pill(x + step * 0.34, by1 + 20.0, *label, pal.muted));
    }
    pills.push(stage_pill(STAGE_W * 0.5, 36.0, format!("{name} · {slope:+.1} dB/oct in this view"), col));

    let mut sum_layers = sum_axis_layers(pal);
    let mut wn = SvgBuf::new();
    let pts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let t = i as f64 / 110.0;
            let s = match kind {
                0 => (t * 48.0 - st.phase * 4.0).sin() * 0.6 + (t * 91.0 + st.phase * 5.0).sin() * 0.4,
                1 => {
                    (t * 16.0 - st.phase * 2.0).sin() * 0.55
                        + (t * 37.0 - st.phase * 3.0).sin() * 0.35
                        + (t * 68.0).sin() * 0.15
                }
                _ => (t * 7.0 - st.phase).sin() * 0.72 + (t * 14.0 - st.phase * 1.4).sin() * 0.28,
            };
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - s * 30.0)
        })
        .collect();
    wn.polyline(&pts, false);
    sum_layers.push(stroke_layer(wn.finish(), col, 2.2, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fy_c = |d: f64| cy1 - ((d + 22.0) / 44.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy_c(-12.0), fy_c(0.0), fy_c(12.0)], &[], pal);
    for (k, c) in [(0, pal.red), (1, pal.green), (2, pal.violet)] {
        let sl = noise_slope_db_oct(k, log_rta);
        let mut l = SvgBuf::new();
        l.line(cx0, fy_c(sl * -3.5), cx1, fy_c(sl * 3.5));
        chart_layers.push(stroke_layer(
            l.finish(),
            c,
            if k == kind { 2.8 } else { 1.3 },
            if k == kind { 1.0 } else { 0.45 },
        ));
    }

    FrameOut {
        verdict_text: if slope.abs() < 0.2 {
            format!("{name} reads flat here ({slope:+.1} dB/oct)!")
        } else {
            format!("{name} tilts {slope:+.1} dB/oct in {} view", if log_rta { "octave RTA" } else { "per-Hz FFT" })
        },
        verdict_color: col,
        stage_badge: if log_rta { "Octave RTA" } else { "Per-Hz FFT" }.into(),
        stage_top_label: if log_rta { "ENERGY PER OCTAVE (LIKE EARS)" } else { "ENERGY PER Hz (LINEAR)" }.into(),
        stage_left_label: "dB".into(),
        stage_corner_note: "Doubling frequency packs 2× as many Hz per octave".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: name.into(),
        sum_badge_color: col,
        sum_readout: format!("{slope:+.1} dB/oct"),
        sum_readout_color: col,
        chart_title: "White vs. Pink vs. Brown slopes".into(),
        chart_badge: if log_rta { "RTA" } else { "FFT" }.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Pink noise (−3 dB/oct per Hz) puts equal energy in every octave — matching human hearing"
            .into(),
    }
}
