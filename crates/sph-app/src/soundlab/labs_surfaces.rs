//! Labs 22–23: Panel Air Gap (quarter-wave velocity & Delany-Bazley) and Desk / Console Bounce.

use std::f64::consts::{PI, TAU};

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{chart_frame, fill_layer, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

pub const AG_WALL_X: f64 = 120.0;
pub const AG_PX_PER_CM: f64 = 10.0;
pub const DK_DESK_Y: f64 = 294.0;
pub const DK_SPK_X: f64 = 190.0;
pub const DK_EAR_X: f64 = 564.0;
pub const DK_PX_PER_M: f64 = 340.0;

#[derive(Clone, Copy)]
struct C(f64, f64);

impl C {
    fn add(self, o: C) -> C {
        C(self.0 + o.0, self.1 + o.1)
    }
    fn sub(self, o: C) -> C {
        C(self.0 - o.0, self.1 - o.1)
    }
    fn mul(self, o: C) -> C {
        C(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    fn div(self, o: C) -> C {
        let d = (o.0 * o.0 + o.1 * o.1).max(1e-18);
        C((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
    }
    fn abs2(self) -> f64 {
        self.0 * self.0 + self.1 * self.1
    }
    fn cot(self) -> C {
        let x = self.0;
        let y = self.1.clamp(-12.0, 12.0);
        let sin = C(x.sin() * y.cosh(), x.cos() * y.sinh());
        let cos = C(x.cos() * y.cosh(), -x.sin() * y.sinh());
        cos.div(sin)
    }
}

/// Normal-incidence porous absorption (Delany-Bazley mineral wool, σ = 12 kPa·s/m²)
/// backed by a rigid wall with an optional air cavity behind the panel.
pub(super) fn panel_absorption(freq_hz: f64, thick_cm: f64, gap_cm: f64) -> f64 {
    let f = freq_hz.max(20.0);
    let sigma = 12_000.0;
    let x = (1.21 * f / sigma).max(0.002);
    let zc = C(1.0 + 0.0571 * x.powf(-0.754), -0.087 * x.powf(-0.732));
    let k0 = TAU * f / SPEED_OF_SOUND;
    let kp = C(k0 * (1.0 + 0.0978 * x.powf(-0.700)), -k0 * (0.189 * x.powf(-0.595)));
    let t = (thick_cm * 0.01).max(0.01);
    let g = (gap_cm * 0.01).max(0.0);
    let kt = C(kp.0 * t, kp.1 * t);
    let z_s = if g < 0.001 {
        zc.mul(C(0.0, -1.0)).mul(kt.cot())
    } else {
        let kd = (k0 * g).clamp(1e-4, 200.0);
        let z_cav = C(0.0, -kd.cos() / kd.sin());
        let cot_kt = kt.cot();
        let num = z_cav.mul(C(0.0, -1.0)).mul(cot_kt).add(zc);
        let den = z_cav.add(zc.mul(C(0.0, -1.0)).mul(cot_kt));
        zc.mul(num.div(den))
    };
    let r = z_s.sub(C(1.0, 0.0)).div(z_s.add(C(1.0, 0.0)));
    (1.0 - r.abs2()).clamp(0.02, 0.99)
}

/// Lab 22: Panel Air Gap (quarter-wave air velocity next to a rigid wall).
pub fn render_panel_air_gap(st: &LabState, pal: &Pal) -> FrameOut {
    let gap_cm = st.ag_gap_cm.clamp(0.0, 20.0);
    let thick_cm = st.ag_thick_cm.clamp(5.0, 15.0);
    let freq = st.ag_freq_hz.clamp(80.0, 1000.0);
    let qtr_cm = SPEED_OF_SOUND / (4.0 * freq) * 100.0;
    let alpha_now = panel_absorption(freq, thick_cm, gap_cm);
    let alpha_flush = panel_absorption(freq, thick_cm, 0.0);
    let gain_pct = (alpha_now - alpha_flush) * 100.0;
    let col = if alpha_now >= 0.72 {
        pal.green
    } else if alpha_now >= 0.42 {
        pal.amber
    } else {
        pal.red
    };

    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::with_capacity(512);
    grid.grid(AG_WALL_X, 24.0, STAGE_W - 24.0, STAGE_H - 24.0, 50.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));
    let mut wall = SvgBuf::new();
    wall.rect(AG_WALL_X - 10.0, 20.0, 10.0, STAGE_H - 40.0);
    stage_layers.push(fill_layer(wall.finish(), pal.wall, 1.0));
    let mut hatch = SvgBuf::with_capacity(512);
    hatch.hatch_left_wall(28.0, STAGE_H - 28.0, AG_WALL_X - 10.0, 8.0, 12.0);
    stage_layers.push(stroke_layer(hatch.finish(), pal.hatch, 1.0, 1.0));

    let mid_y = STAGE_H * 0.54;
    let env_h = 112.0;
    let osc = st.phase.sin();
    let (mut env_hi, mut env_lo, mut live) =
        (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let x_max = STAGE_W - 24.0;
    let n_pts = 110;
    let (mut p_hi, mut p_lo, mut p_live) =
        (Vec::with_capacity(n_pts + 1), Vec::with_capacity(n_pts + 1), Vec::with_capacity(n_pts + 1));
    for i in 0..=n_pts {
        let px = AG_WALL_X + (i as f64 / n_pts as f64) * (x_max - AG_WALL_X);
        let d_cm = (px - AG_WALL_X) / AG_PX_PER_CM;
        let v = (PI * 0.5 * d_cm / qtr_cm).sin();
        p_hi.push((px, mid_y - v.abs() * env_h));
        p_lo.push((px, mid_y + v.abs() * env_h));
        p_live.push((px, mid_y - v * osc * env_h));
    }
    env_hi.polyline(&p_hi, true);
    env_lo.polyline(&p_lo, true);
    live.polyline(&p_live, false);
    stage_layers.push(stroke_layer(env_hi.finish(), pal.blue, 1.4, 0.48));
    stage_layers.push(stroke_layer(env_lo.finish(), pal.blue, 1.4, 0.48));
    stage_layers.push(stroke_layer(live.finish(), pal.blue, 2.8, 0.92));

    let qtr_px = AG_WALL_X + qtr_cm * AG_PX_PER_CM;
    if qtr_px < x_max - 10.0 {
        let mut qm = SvgBuf::new();
        qm.dashed_line(qtr_px, 52.0, qtr_px, STAGE_H - 46.0, 4.0, 4.0);
        stage_layers.push(stroke_layer(qm.finish(), pal.amber, 1.5, 0.85));
    }

    let p_x0 = AG_WALL_X + gap_cm * AG_PX_PER_CM;
    let p_w = thick_cm * AG_PX_PER_CM;
    if gap_cm > 0.4 {
        let mut gap_box = SvgBuf::new();
        gap_box.rect(AG_WALL_X, mid_y - 104.0, gap_cm * AG_PX_PER_CM, 208.0);
        stage_layers.push(fill_layer(gap_box.finish(), pal.amber, 0.08));
    }
    let nodes = vec![stage_node(4, p_x0 + p_w * 0.5, mid_y, p_w, 208.0, &format!("{thick_cm:.0} cm"), col, 0.0, 0.95)];

    let mut pills = vec![
        stage_pill(p_x0 + p_w * 0.5, mid_y - 124.0, format!("Absorbs {:.0}% @ {freq:.0} Hz", alpha_now * 100.0), col),
        stage_pill(
            AG_WALL_X + (gap_cm * AG_PX_PER_CM * 0.5).max(46.0),
            mid_y + 124.0,
            format!("Gap {gap_cm:.0} cm"),
            pal.amber,
        ),
    ];
    if qtr_px < x_max - 20.0 {
        pills.push(stage_pill(qtr_px, 46.0, format!("Fastest air ({qtr_cm:.0} cm)"), pal.blue));
    }

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wf, mut wg) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wf.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 34.0 * (1.0 - alpha_flush * 0.85), 2.8, st.phase, 96, true);
    wg.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 34.0 * (1.0 - alpha_now * 0.85), 2.8, st.phase, 96, false);
    sum_layers.push(stroke_layer(wf.finish(), pal.muted, 1.5, 0.72));
    sum_layers.push(stroke_layer(wg.finish(), col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 63.0).ln() / (2000.0_f64 / 63.0).ln() * (cx1 - cx0);
    let fy = |a: f64| cy1 - a.clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(
        cx0,
        cy0,
        cx1,
        cy1,
        &[fy(0.25), fy(0.5), fy(0.75)],
        &[fx(125.0), fx(250.0), fx(500.0), fx(1000.0)],
        pal,
    );
    let flush_pts: Vec<(f64, f64)> = (0..=90)
        .map(|i| {
            let f = 63.0 * (2000.0_f64 / 63.0).powf(i as f64 / 90.0);
            (fx(f), fy(panel_absorption(f, thick_cm, 0.0)))
        })
        .collect();
    let gap_pts: Vec<(f64, f64)> = (0..=90)
        .map(|i| {
            let f = 63.0 * (2000.0_f64 / 63.0).powf(i as f64 / 90.0);
            (fx(f), fy(panel_absorption(f, thick_cm, gap_cm)))
        })
        .collect();
    let (mut fp, mut gp, mut cur) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::new());
    fp.polyline(&flush_pts, true);
    gp.polyline(&gap_pts, false);
    cur.dashed_line(fx(freq), cy0, fx(freq), cy1, 3.0, 3.0);
    chart_layers.push(stroke_layer(fp.finish(), pal.muted, 1.5, 0.72));
    chart_layers.push(stroke_layer(gp.finish(), col, 2.3, 1.0));
    chart_layers.push(stroke_layer(cur.finish(), pal.blue, 1.2, 0.75));

    let verdict = if gap_cm < 1.0 {
        format!("Flush {thick_cm:.0} cm panel · {:.0}% absorbed @ {freq:.0} Hz", alpha_now * 100.0)
    } else if gain_pct > 2.0 {
        format!("{gap_cm:.0} cm gap adds +{gain_pct:.0}% absorption @ {freq:.0} Hz")
    } else {
        format!("{thick_cm:.0} cm + {gap_cm:.0} cm gap · {:.0}% absorbed @ {freq:.0} Hz", alpha_now * 100.0)
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("{thick_cm:.0} cm panel · {gap_cm:.0} cm gap"),
        stage_top_label: "AIR MOTION VS. HARD WALL".into(),
        stage_left_label: "WALL".into(),
        stage_corner_note: "Air stops at wall & moves fastest at λ/4".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Leftover @ {freq:.0} Hz"),
        sum_badge_color: col,
        sum_readout: format!("{:.0}% soaked", alpha_now * 100.0),
        sum_readout_color: col,
        chart_title: "Panel absorption: flush vs. gap (63–2 kHz)".into(),
        chart_badge: format!("{gain_pct:+.0} pts"),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!("At {freq:.0} Hz, peak air motion sits {qtr_cm:.0} cm off the wall"),
    }
}

/// Lab 23: Desk & TV Console Bounce (fast horizontal top reflection into the voice band).
pub fn render_desk_bounce(st: &LabState, pal: &Pal) -> FrameOut {
    let riser_m = st.dk_riser_m.clamp(0.0, 0.45);
    let mat_on = st.dk_mat_on;
    let is_console = st.dk_depth_idx == 1;
    let desk_depth_m = if is_console { 0.44 } else { 0.62 };
    let dist_m = (DK_EAR_X - DK_SPK_X) / DK_PX_PER_M; // 1.10 m
    let spk_h = 0.16 + riser_m;
    let ear_h = 0.52;
    let d_dir = dist_m.hypot(ear_h - spk_h);
    let d_ref = dist_m.hypot(ear_h + spk_h);
    let delta_m = (d_ref - d_dir).max(0.04);
    let notch_hz = SPEED_OF_SOUND / (2.0 * delta_m);

    let desk_x0 = DK_SPK_X - 38.0;
    let desk_x1 = DK_SPK_X + desk_depth_m * DK_PX_PER_M;
    let t_hit = spk_h / (spk_h + ear_h);
    let bounce_x = DK_SPK_X + t_hit * (DK_EAR_X - DK_SPK_X);
    let hits_top = bounce_x <= desk_x1 + 2.0;
    let refl_gain: f64 = if !hits_top {
        0.16
    } else if mat_on {
        0.34
    } else {
        0.84
    };
    let dip_db = 20.0 * (1.0 - refl_gain).max(0.05).log10();
    let col = if !hits_top || mat_on {
        pal.green
    } else if riser_m >= 0.22 {
        pal.amber
    } else {
        pal.red
    };

    let spk_y = DK_DESK_Y - spk_h * DK_PX_PER_M;
    let ear_y = DK_DESK_Y - ear_h * DK_PX_PER_M;
    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(28.0, 28.0, STAGE_W - 28.0, STAGE_H - 36.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let mut desk = SvgBuf::new();
    desk.rect(desk_x0, DK_DESK_Y, desk_x1 - desk_x0, 14.0);
    desk.rect(desk_x0 + 12.0, DK_DESK_Y + 14.0, 10.0, STAGE_H - DK_DESK_Y - 46.0);
    desk.rect(desk_x1 - 22.0, DK_DESK_Y + 14.0, 10.0, STAGE_H - DK_DESK_Y - 46.0);
    stage_layers.push(fill_layer(desk.finish(), pal.wall, 0.92));

    let mut floor = SvgBuf::new();
    floor.line(28.0, STAGE_H - 32.0, STAGE_W - 28.0, STAGE_H - 32.0);
    stage_layers.push(stroke_layer(floor.finish(), pal.grid_strong, 1.4, 1.0));

    let mut r_dir = SvgBuf::new();
    r_dir.line(DK_SPK_X, spk_y, DK_EAR_X, ear_y);
    stage_layers.push(stroke_layer(r_dir.finish(), pal.blue, 2.3, 0.92));
    let mut r_b = SvgBuf::new();
    r_b.dashed_line(DK_SPK_X, spk_y, bounce_x, DK_DESK_Y, 5.0, 4.0);
    r_b.dashed_line(bounce_x, DK_DESK_Y, DK_EAR_X, ear_y, 5.0, 4.0);
    stage_layers.push(stroke_layer(r_b.finish(), col, 1.8, if hits_top { 0.88 } else { 0.30 }));
    if hits_top {
        let mut dot = SvgBuf::new();
        dot.circle(bounce_x, DK_DESK_Y, 5.0, 16);
        stage_layers.push(fill_layer(dot.finish(), col, 0.95));
    }

    let mut nodes = vec![
        stage_node(0, DK_SPK_X, spk_y, 34.0, 34.0, "Spk", pal.blue, st.phase.sin() * 0.3, 1.0),
        stage_node(2, DK_EAR_X, ear_y, 28.0, 28.0, "Ears", col, 0.0, 1.0),
    ];
    if riser_m > 0.02 {
        nodes.push(stage_node(
            4,
            DK_SPK_X,
            DK_DESK_Y - riser_m * DK_PX_PER_M * 0.5,
            22.0,
            riser_m * DK_PX_PER_M,
            "",
            pal.amber,
            0.0,
            0.85,
        ));
    }
    if mat_on {
        nodes.push(stage_node(
            4,
            (desk_x0 + desk_x1) * 0.5 + 16.0,
            DK_DESK_Y - 5.0,
            (desk_x1 - desk_x0) * 0.62,
            10.0,
            "Mat",
            pal.green,
            0.0,
            0.96,
        ));
    }
    let pills = vec![
        stage_pill(DK_SPK_X - 58.0, spk_y, format!("Riser {:.0} cm", riser_m * 100.0), pal.amber),
        stage_pill(
            bounce_x.clamp(220.0, STAGE_W - 110.0),
            DK_DESK_Y + 34.0,
            if hits_top { format!("Bounce dip @ {notch_hz:.0} Hz") } else { "Missed the top!".into() },
            col,
        ),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wd, mut wb, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wd.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0, 2.5, st.phase, 96, false);
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, -22.0 * refl_gain, 2.5, st.phase, 96, true);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 22.0 * (1.0 - refl_gain), 2.5, st.phase, 96, false);
    sum_layers.push(stroke_layer(wd.finish(), pal.blue, 1.5, 0.7));
    sum_layers.push(stroke_layer(wb.finish(), pal.red, 1.4, 0.68));
    sum_layers.push(stroke_layer(ws.finish(), col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 200.0).ln() / (4000.0_f64 / 200.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 16.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-12.0), fy(0.0), fy(6.0)], &[fx(500.0), fx(1000.0), fx(2000.0)], pal);
    let base_delta = dist_m.hypot(ear_h + 0.16) - dist_m.hypot(ear_h - 0.16);
    let comb_pts = |del: f64, g: f64| -> Vec<(f64, f64)> {
        (0..=140)
            .map(|i| {
                let f = 200.0 * (4000.0_f64 / 200.0).powf(i as f64 / 140.0);
                let phi = TAU * f * del / SPEED_OF_SOUND;
                let m = (1.0 + g * g + 2.0 * g * phi.cos()).max(0.001).sqrt();
                (fx(f), fy(20.0 * m.log10()))
            })
            .collect()
    };
    let (mut bp, mut cp) = (SvgBuf::with_capacity(1024), SvgBuf::with_capacity(1024));
    bp.polyline(&comb_pts(base_delta, 0.84), true);
    cp.polyline(&comb_pts(delta_m, refl_gain), false);
    chart_layers.push(stroke_layer(bp.finish(), pal.muted, 1.3, 0.58));
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    let verdict = if !hits_top {
        "Raised clear of surface · bounce misses the top!".into()
    } else if mat_on {
        format!("Desk mat softens bounce · {dip_db:.1} dB dip")
    } else {
        format!("Harsh {dip_db:.1} dB voice-range dip @ {notch_hz:.0} Hz")
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: if is_console { "TV console (44 cm)" } else { "Desk (62 cm)" }.into(),
        stage_top_label: "DESK / CONSOLE BOUNCE".into(),
        stage_left_label: "SURFACE".into(),
        stage_corner_note: "Lift speaker or add felt mat to calm voices".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: if hits_top { "Bounce hits ears" } else { "Cleared edge" }.into(),
        sum_badge_color: col,
        sum_readout: format!("{dip_db:.1} dB"),
        sum_readout_color: col,
        chart_title: "Voice-band comb (200 Hz–4 kHz)".into(),
        chart_badge: if hits_top { format!("dip @ {notch_hz:.0} Hz") } else { "Missed edge".into() },
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!("Extra bounce path {:.0} cm · dashed gray = bare surface", delta_m * 100.0),
    }
}
