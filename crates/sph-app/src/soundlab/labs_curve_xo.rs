//! Labs 28–29: House Curve & Listening Volume (ISO 226) and Crossover Slope Matching (LR12 vs LR24).

use std::f64::consts::TAU;

use super::catalog::{Pal, MINI_H, MINI_W, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

/// Smooth perceptual sensitivity shift (dB) at `spl_db` relative to 85 phon (ISO 226:2003/2023 inspired:
/// ~−12 dB at 30 Hz, −8 dB at 50 Hz, −4 dB at 100 Hz, −2.5 dB at 10 kHz when dropped to 60 phon).
pub(super) fn iso226_shift_db(freq_hz: f64, spl_db: f64) -> f64 {
    let quiet = ((85.0 - spl_db) / 25.0).clamp(-0.25, 1.15); // 0 at 85 dB, +1.0 at 60 dB
    let f = freq_hz.clamp(25.0, 16_000.0);
    // Bass loses sensitivity steeply below ~450 Hz; extreme highs drop gently.
    let bass_loss = if f < 450.0 { ((450.0 / f).ln() / (450.0_f64 / 30.0).ln()).powf(1.65) * 12.2 } else { 0.0 };
    let air_loss = if f > 4_000.0 { ((f / 4_000.0).ln() / (16_000.0_f64 / 4_000.0).ln()).powf(1.2) * 3.5 } else { 0.0 };
    -(bass_loss + air_loss) * quiet
}

/// Gentle downward-tilted "house curve" EQ target (+5.5 dB bass tapering smoothly to -1 dB highs).
fn house_curve_db(freq_hz: f64, enabled: bool) -> f64 {
    if !enabled {
        return 0.0;
    }
    let lf = (freq_hz / 1000.0).clamp(0.025, 16.0);
    let bass_shelf = 5.6 / (1.0 + (freq_hz / 135.0).powi(2));
    let top_tilt = -0.9 * (lf.max(1.0)).log2() / 4.0;
    bass_shelf + top_tilt
}

/// Lab 28: House Curve & Listening Volume (why flat measurements sound thin at night).
pub fn render_house_curve(st: &LabState, pal: &Pal) -> FrameOut {
    let spl = st.hc_spl_db.clamp(58.0, 90.0);
    let tilt = st.hc_tilt_on;
    let perc_at = |f: f64| iso226_shift_db(f, spl) + house_curve_db(f, tilt);
    let bass_perc = perc_at(50.0);
    let mid_perc = perc_at(1000.0);
    let treb_perc = perc_at(10_000.0);
    let col = if bass_perc.abs() <= 3.5 {
        pal.green
    } else if bass_perc.abs() <= 7.5 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let (sx0, sx1, sy0, sy1) = (64.0, STAGE_W - 64.0, 56.0, 290.0);
    let fx = |f: f64| sx0 + (f / 25.0).ln() / (16_000.0_f64 / 25.0).ln() * (sx1 - sx0);
    let fy = |d: f64| sy1 - ((d + 18.0) / 28.0).clamp(0.0, 1.0) * (sy1 - sy0);
    let mut grid = mini_grid(
        sx0,
        sy0,
        sx1,
        sy1,
        &[fy(-12.0), fy(-6.0), fy(0.0), fy(6.0)],
        &[fx(50.0), fx(200.0), fx(1000.0), fx(4000.0)],
        pal,
    );
    stage_layers.append(&mut grid);

    let mut zero_l = SvgBuf::new();
    zero_l.dashed_line(sx0, fy(0.0), sx1, fy(0.0), 4.0, 4.0);
    stage_layers.push(stroke_layer(zero_l.finish(), pal.grid_strong, 1.4, 1.0));

    let raw_pts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let f = 25.0 * (16_000.0_f64 / 25.0).powf(i as f64 / 110.0);
            (fx(f), fy(iso226_shift_db(f, spl)))
        })
        .collect();
    let cur_pts: Vec<(f64, f64)> = (0..=110)
        .map(|i| {
            let f = 25.0 * (16_000.0_f64 / 25.0).powf(i as f64 / 110.0);
            (fx(f), fy(perc_at(f)))
        })
        .collect();
    let (mut rp, mut cp) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    rp.polyline(&raw_pts, true);
    cp.polyline(&cur_pts, false);
    stage_layers.push(stroke_layer(rp.finish(), pal.muted, 1.5, 0.65));
    stage_layers.push(stroke_layer(cp.finish(), col, 2.8, 1.0));

    // Bottom horizontal band-balance bars (Bass 50 Hz, Mids 1 kHz, Treble 10 kHz)
    let bar_y = 358.0;
    for (i, (label, val, c)) in [
        ("Bass 50 Hz", bass_perc, pal.violet),
        ("Mids 1 kHz", mid_perc, pal.green),
        ("Air 10 kHz", treb_perc, pal.blue),
    ]
    .into_iter()
    .enumerate()
    {
        let bx = 128.0 + i as f64 * 252.0;
        let mut tr = SvgBuf::new();
        tr.line(bx - 76.0, bar_y, bx + 76.0, bar_y);
        stage_layers.push(stroke_layer(tr.finish(), pal.grid_strong, 8.0, 1.0));
        let fill_x = bx + (val / 15.0).clamp(-1.0, 1.0) * 76.0;
        let mut fl = SvgBuf::new();
        fl.line(bx, bar_y, fill_x, bar_y);
        stage_layers.push(stroke_layer(fl.finish(), c, 8.0, 0.92));
        let _ = label;
    }

    let pills = vec![
        stage_pill(fx(55.0), fy(bass_perc).clamp(72.0, 270.0) - 20.0, format!("{bass_perc:+.1} dB heard"), col),
        stage_pill(fx(2200.0), fy(0.0) - 18.0, "Flat target (85 dB ref)", pal.muted),
        stage_pill(128.0, 330.0, format!("Bass {bass_perc:+.1} dB"), pal.violet),
        stage_pill(380.0, 330.0, "Mids 0.0 dB", pal.green),
        stage_pill(632.0, 330.0, format!("Treble {treb_perc:+.1} dB"), pal.blue),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wf, mut wb) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let bass_amp = (28.0 * 10.0_f64.powf(bass_perc / 20.0)).clamp(6.0, 36.0);
    wf.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0, 2.2, st.phase, 84, true);
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, bass_amp, 2.2, st.phase, 84, false);
    sum_layers.push(stroke_layer(wf.finish(), pal.muted, 1.4, 0.65));
    sum_layers.push(stroke_layer(wb.finish(), col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx_c = |f: f64| cx0 + (f / 25.0).ln() / (16_000.0_f64 / 25.0).ln() * (cx1 - cx0);
    let fy_c = |d: f64| cy1 - ((d + 4.0) / 12.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(
        cx0,
        cy0,
        cx1,
        cy1,
        &[fy_c(0.0), fy_c(5.0)],
        &[fx_c(60.0), fx_c(200.0), fx_c(1000.0), fx_c(5000.0)],
        pal,
    );
    let eq_pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 25.0 * (16_000.0_f64 / 25.0).powf(i as f64 / 100.0);
            (fx_c(f), fy_c(house_curve_db(f, tilt)))
        })
        .collect();
    let mut ep = SvgBuf::with_capacity(512);
    ep.polyline(&eq_pts, false);
    chart_layers.push(stroke_layer(ep.finish(), if tilt { pal.green } else { pal.muted }, 2.3, 1.0));

    let verdict = if spl >= 80.0 && !tilt {
        "Reference volume · flat sounds naturally balanced".into()
    } else if tilt && bass_perc.abs() <= 4.0 {
        format!("House curve restores warmth at {spl:.0} dB!")
    } else if bass_perc < -6.0 {
        format!("Quiet at {spl:.0} dB · ears lose {:.0} dB of deep bass!", -bass_perc)
    } else {
        format!("At {spl:.0} dB · bass feels {bass_perc:+.1} dB relative to mids")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("{spl:.0} dB SPL"),
        stage_top_label: "WHAT YOUR EARS HEAR".into(),
        stage_left_label: "25 Hz".into(),
        stage_corner_note: "Dashed gray = flat sweep without house curve".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: if tilt { "House curve ON".into() } else { "Flat EQ".into() },
        sum_badge_color: col,
        sum_readout: format!("{bass_perc:+.1} dB"),
        sum_readout_color: col,
        chart_title: "EQ target shape (25 Hz–16 kHz)".into(),
        chart_badge: if tilt { "+5.6 dB shelf" } else { "0 dB flat" }.into(),
        chart_badge_color: if tilt { pal.green } else { pal.muted },
        chart_layers,
        chart_track_shown: false,
        footer_readout: "Lower volume = less ear bass sensitivity; a gentle tilt fixes thin night sound".into(),
    }
}

/// Complex `(re, im)` response of a Linkwitz-Riley HP/LP pair at ratio `r = f / f_xo`.
pub(super) fn xo_responses(slope: i32, r: f64, invert_sub: bool) -> ((f64, f64), (f64, f64)) {
    let pol = if invert_sub { -1.0 } else { 1.0 };
    match slope {
        // No HPF on mains + LR24 low-pass on sub
        0 => {
            let b_re = 1.0 - r * r;
            let b_im = 2.0_f64.sqrt() * r;
            let d_re = b_re * b_re - b_im * b_im;
            let d_im = 2.0 * b_re * b_im;
            let den = (d_re * d_re + d_im * d_im).max(1e-18);
            ((1.0, 0.0), (pol * d_re / den, -pol * d_im / den))
        }
        // Exact LR12: LP = 1/(1+jr)^2, HP = -r^2/(1+jr)^2 (needs polarity flip to sum flat!)
        1 => {
            let d_re = 1.0 - r * r;
            let d_im = 2.0 * r;
            let den = (d_re * d_re + d_im * d_im).max(1e-18);
            let hp = (-r * r * d_re / den, r * r * d_im / den);
            let lp = (pol * d_re / den, -pol * d_im / den);
            (hp, lp)
        }
        // Exact LR24: LP = 1/B2(jr)^2, HP = r^4/B2(jr)^2 (sums flat with normal polarity!)
        _ => {
            let b_re = 1.0 - r * r;
            let b_im = 2.0_f64.sqrt() * r;
            let d_re = b_re * b_re - b_im * b_im;
            let d_im = 2.0 * b_re * b_im;
            let den = (d_re * d_re + d_im * d_im).max(1e-18);
            let r4 = r * r * r * r;
            let hp = (r4 * d_re / den, -r4 * d_im / den);
            let lp = (pol * d_re / den, -pol * d_im / den);
            (hp, lp)
        }
    }
}

/// Lab 29: Crossover Slope Matching (No HPF vs LR12 polarity trap vs LR24 + woofer protection).
pub fn render_xo_slopes(st: &LabState, pal: &Pal) -> FrameOut {
    let slope = st.xo_slope.clamp(0, 2);
    let f_xo = st.xo_freq_hz.clamp(50.0, 120.0);
    let inv = st.xo_invert;
    let (hp_x, lp_x) = xo_responses(slope, 1.0, inv);
    let sum_xo = (hp_x.0 + lp_x.0).hypot(hp_x.1 + lp_x.1);
    let xo_db = 20.0 * sum_xo.max(0.02).log10();
    let (hp_40, _) = xo_responses(slope, 40.0 / f_xo, inv);
    let exc_40 = hp_40.0.hypot(hp_40.1) * (80.0_f64 / 40.0).powi(2); // vs 80 Hz baseline
    let exc_pct = (exc_40 * 32.0).clamp(2.0, 200.0);

    let col = if xo_db.abs() <= 1.2 && slope != 0 {
        pal.green
    } else if xo_db < -6.0 {
        pal.red
    } else {
        pal.amber
    };

    let mut stage_layers = Vec::new();
    let (sx0, sx1, sy0, sy1) = (64.0, STAGE_W - 64.0, 56.0, 300.0);
    let fx = |f: f64| sx0 + (f / 25.0).ln() / (240.0_f64 / 25.0).ln() * (sx1 - sx0);
    let fy = |d: f64| sy1 - ((d + 24.0) / 34.0).clamp(0.0, 1.0) * (sy1 - sy0);
    let mut grid = mini_grid(
        sx0,
        sy0,
        sx1,
        sy1,
        &[fy(-18.0), fy(-12.0), fy(-6.0), fy(0.0), fy(6.0)],
        &[fx(40.0), fx(80.0), fx(160.0)],
        pal,
    );
    stage_layers.append(&mut grid);
    let mut xo_line = SvgBuf::new();
    xo_line.dashed_line(fx(f_xo), sy0, fx(f_xo), sy1, 4.0, 3.0);
    stage_layers.push(stroke_layer(xo_line.finish(), pal.faint, 1.2, 0.8));

    let (mut p_hp, mut p_lp, mut p_sum) = (Vec::with_capacity(110), Vec::with_capacity(110), Vec::with_capacity(110));
    for i in 0..=110 {
        let f = 25.0 * (240.0_f64 / 25.0).powf(i as f64 / 110.0);
        let (hp, lp) = xo_responses(slope, f / f_xo, inv);
        p_hp.push((fx(f), fy(20.0 * hp.0.hypot(hp.1).max(0.04).log10())));
        p_lp.push((fx(f), fy(20.0 * lp.0.hypot(lp.1).max(0.04).log10())));
        p_sum.push((fx(f), fy(20.0 * (hp.0 + lp.0).hypot(hp.1 + lp.1).max(0.04).log10())));
    }
    let (mut b_hp, mut b_lp, mut b_s) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    b_hp.polyline(&p_hp, false);
    b_lp.polyline(&p_lp, true);
    b_s.polyline(&p_sum, false);
    stage_layers.push(stroke_layer(b_hp.finish(), pal.blue, 2.0, 0.85));
    stage_layers.push(stroke_layer(b_lp.finish(), pal.violet, 2.0, 0.85));
    stage_layers.push(stroke_layer(b_s.finish(), col, 3.0, 1.0));

    // Bottom main-speaker 40 Hz stress bar
    let (bx0, bx1, by) = (110.0, STAGE_W - 110.0, 368.0);
    let mut track = SvgBuf::new();
    track.line(bx0, by, bx1, by);
    stage_layers.push(stroke_layer(track.finish(), pal.grid_strong, 10.0, 1.0));
    let ec = if exc_pct > 100.0 {
        pal.red
    } else if exc_pct > 65.0 {
        pal.amber
    } else {
        pal.green
    };
    let mut fill_b = SvgBuf::new();
    fill_b.line(bx0, by, bx0 + (exc_pct / 160.0).clamp(0.03, 1.0) * (bx1 - bx0), by);
    stage_layers.push(stroke_layer(fill_b.finish(), ec, 10.0, 0.94));
    let mut lim = SvgBuf::new();
    lim.dashed_line(
        bx0 + (100.0 / 160.0) * (bx1 - bx0),
        by - 14.0,
        bx0 + (100.0 / 160.0) * (bx1 - bx0),
        by + 14.0,
        3.0,
        2.0,
    );
    stage_layers.push(stroke_layer(lim.finish(), pal.red, 1.4, 0.9));

    let pills = vec![
        stage_pill(fx(f_xo), sy0 - 16.0, format!("Sum @ {f_xo:.0} Hz: {xo_db:+.1} dB"), col),
        stage_pill(
            STAGE_W * 0.5,
            340.0,
            if exc_pct > 100.0 {
                format!("Main cone @ 40 Hz: {exc_pct:.0}% (past limit!)")
            } else {
                format!("Main cone @ 40 Hz: {exc_pct:.0}% of safe limit")
            },
            ec,
        ),
    ];

    let phase_rad = (lp_x.1.atan2(lp_x.0) - hp_x.1.atan2(hp_x.0)).rem_euclid(TAU);
    let mut sum_layers = sum_axis_layers(pal);
    let (mut wm, mut ws, mut wsum) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wm.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0 * hp_x.0.hypot(hp_x.1), 2.5, st.phase, 90, false);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 18.0 * lp_x.0.hypot(lp_x.1), 2.5, st.phase - phase_rad, 90, true);
    let spts: Vec<(f64, f64)> = (0..=90)
        .map(|i| {
            let t = i as f64 / 90.0;
            let a = t * TAU * 2.5;
            let v =
                hp_x.0.hypot(hp_x.1) * (a - st.phase).sin() + lp_x.0.hypot(lp_x.1) * (a - st.phase + phase_rad).sin();
            (14.0 + t * (MINI_W - 28.0), MINI_H * 0.52 - v * 17.0)
        })
        .collect();
    wsum.polyline(&spts, false);
    sum_layers.push(stroke_layer(wm.finish(), pal.blue, 1.5, 0.7));
    sum_layers.push(stroke_layer(ws.finish(), pal.violet, 1.5, 0.7));
    sum_layers.push(stroke_layer(wsum.finish(), col, 2.7, 1.0));

    // Chart: main-speaker cone strain across 30–160 Hz (normalized vs 80 Hz safe limit)
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx_c = |f: f64| cx0 + (f / 30.0).ln() / (160.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy_c = |r: f64| cy1 - (r / 1.8).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy_c(1.0)], &[fx_c(40.0), fx_c(80.0), fx_c(120.0)], pal);
    let mut lim_c = SvgBuf::new();
    lim_c.dashed_line(cx0, fy_c(1.0), cx1, fy_c(1.0), 4.0, 3.0);
    chart_layers.push(stroke_layer(lim_c.finish(), pal.red, 1.3, 0.85));
    let exc_pts: Vec<(f64, f64)> = (0..=80)
        .map(|i| {
            let f = 30.0 * (160.0_f64 / 30.0).powf(i as f64 / 80.0);
            let (hp, _) = xo_responses(slope, f / f_xo, inv);
            let strain = hp.0.hypot(hp.1) * (80.0 / f).powi(2) * 0.32;
            (fx_c(f), fy_c(strain))
        })
        .collect();
    let mut ep = SvgBuf::new();
    ep.polyline(&exc_pts, false);
    chart_layers.push(stroke_layer(ep.finish(), ec, 2.3, 1.0));
    let _ = fill_layer;

    let name = match slope {
        0 => "No high-pass",
        1 => "LR12 (12 dB/oct)",
        _ => "LR24 (24 dB/oct)",
    };
    let verdict = if slope == 1 && !inv {
        "LR12 cancels at crossover — click Flip sub 180°!".into()
    } else if slope == 2 && inv {
        "LR24 sums flat without flipping — turn Flip 180° off!".into()
    } else if slope == 0 {
        if inv {
            format!("Overlap boom ({xo_db:+.1} dB) & mains strain @ 40 Hz")
        } else {
            format!("Dip @ {f_xo:.0} Hz ({xo_db:+.1} dB), boom below & mains strain")
        }
    } else {
        format!("{name} sums flat ({xo_db:+.1} dB) & shields mains")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("{name} @ {f_xo:.0} Hz"),
        stage_top_label: "CROSSOVER SLOPES".into(),
        stage_left_label: "25 Hz".into(),
        stage_corner_note: "LR12 needs 180° flip · LR24 adds flat in phase".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: vec![],
        stage_pills: pills,
        sum_layers,
        sum_badge: if inv { "Sub flipped 180°".into() } else { "Normal polarity".into() },
        sum_badge_color: pal.violet,
        sum_readout: format!("{xo_db:+.1} dB"),
        sum_readout_color: col,
        chart_title: "Main woofer strain (30–160 Hz)".into(),
        chart_badge: format!("{exc_pct:.0}% @ 40 Hz"),
        chart_badge_color: ec,
        chart_layers,
        chart_track_shown: false,
        footer_readout: "LR24 sums cleanly in phase & cuts deep-bass cone travel steepest".into(),
    }
}
