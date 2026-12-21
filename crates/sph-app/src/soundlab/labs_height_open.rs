//! Labs 24–25: Lifting a Sub & Ceiling Modes, and Doors, Glass & Drapes.

use std::f64::consts::{PI, TAU};

use super::catalog::{Pal, MINI_H, MINI_W, SPEED_OF_SOUND, STAGE_H, STAGE_W};
use super::labs_bass::{mini_grid, sum_axis_layers};
use super::svg::{blend_rgb, chart_frame, fill_layer, new_field_image, stage_node, stage_pill, stroke_layer, SvgBuf};
use super::{FrameOut, LabState};

pub const LS_FLOOR_Y: f64 = 382.0;
pub const LS_PX_PER_M: f64 = 132.0;
pub const LS_SUB_X: f64 = 240.0;
pub const LS_CAB_M: f64 = 0.34;

/// Lab 24: Lifting a Sub — visualizes Lift (bottom), Driver centre, Top, and ceiling mode coupling.
pub fn render_lift_sub(st: &LabState, pal: &Pal) -> FrameOut {
    let ceil_m = st.ls_ceil_m.clamp(2.1, 3.0);
    let max_lift = (ceil_m - LS_CAB_M - 0.08).max(0.2);
    let lift_m = st.ls_lift_m.clamp(0.0, max_lift);
    let driver_z = lift_m + 0.5 * LS_CAB_M;
    let top_z = lift_m + LS_CAB_M;
    let mode_n = st.ls_mode.clamp(1, 2) as f64;
    let f_mode = mode_n * SPEED_OF_SOUND / (2.0 * ceil_m);
    let floor_dip_hz = SPEED_OF_SOUND / (4.0 * driver_z.max(0.10));
    let ceil_dip_hz = SPEED_OF_SOUND / (4.0 * (ceil_m - driver_z).max(0.10));
    let drive_amp = (mode_n * PI * driver_z / ceil_m).cos().abs();
    let col = if drive_amp < 0.32 {
        pal.green
    } else if drive_amp < 0.70 {
        pal.amber
    } else {
        pal.red
    };

    let ceil_y = LS_FLOOR_Y - ceil_m * LS_PX_PER_M;
    let osc = st.phase.cos();
    let (ny_top, ny_bot) = (ceil_y / STAGE_H, LS_FLOOR_Y / STAGE_H);
    let field = new_field_image(180, 104, |nx, ny| {
        if nx < 0.08 || nx > 0.92 || ny < ny_top || ny > ny_bot {
            return blend_rgb(pal.mirror_bg, pal.blue, 0.0);
        }
        let z_frac = (ny_bot - ny) / (ny_bot - ny_top);
        let p = (mode_n * PI * z_frac).cos() * osc * (0.35 + 0.65 * drive_amp);
        blend_rgb(pal.bg, if p >= 0.0 { pal.red } else { pal.blue }, p.abs() * 0.44)
    });

    let mut stage_layers = Vec::new();
    let mut room = SvgBuf::new();
    room.rect(62.0, ceil_y - 8.0, STAGE_W - 124.0, 8.0);
    room.rect(62.0, LS_FLOOR_Y, STAGE_W - 124.0, 8.0);
    stage_layers.push(fill_layer(room.finish(), pal.wall, 1.0));
    let mut grid = SvgBuf::new();
    grid.grid(62.0, ceil_y, STAGE_W - 62.0, LS_FLOOR_Y, 0.5 * LS_PX_PER_M);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let bot_y = LS_FLOOR_Y - lift_m * LS_PX_PER_M;
    let drv_y = LS_FLOOR_Y - driver_z * LS_PX_PER_M;
    let top_y = LS_FLOOR_Y - top_z * LS_PX_PER_M;
    let ear_y = LS_FLOOR_Y - 0.95 * LS_PX_PER_M;
    let ear_x = 540.0;
    let cab_px = LS_CAB_M * LS_PX_PER_M;

    let mut guides = SvgBuf::new();
    guides.dashed_line(LS_SUB_X + 34.0, bot_y, LS_SUB_X + 128.0, bot_y, 3.0, 3.0);
    guides.dashed_line(LS_SUB_X + 34.0, drv_y, LS_SUB_X + 128.0, drv_y, 3.0, 3.0);
    guides.dashed_line(LS_SUB_X + 34.0, top_y, LS_SUB_X + 128.0, top_y, 3.0, 3.0);
    guides.line(LS_SUB_X, bot_y, LS_SUB_X, LS_FLOOR_Y);
    stage_layers.push(stroke_layer(guides.finish(), pal.amber, 1.4, 0.85));

    let mut mw = SvgBuf::with_capacity(256);
    let mpts: Vec<(f64, f64)> = (0..=48)
        .map(|i| {
            let u = i as f64 / 48.0;
            let y = LS_FLOOR_Y - u * (LS_FLOOR_Y - ceil_y);
            let amp = (mode_n * PI * u).cos() * 48.0;
            (638.0 + amp * osc * (0.35 + 0.65 * drive_amp), y)
        })
        .collect();
    mw.polyline(&mpts, false);
    stage_layers.push(stroke_layer(mw.finish(), pal.violet, 2.2, 0.9));

    let nodes = vec![
        stage_node(5, LS_SUB_X, drv_y, cab_px, cab_px, "Sub", pal.violet, osc * 0.35, 1.0),
        stage_node(2, ear_x, ear_y, 26.0, 26.0, "Ears", pal.green, 0.0, 1.0),
    ];
    let pills = vec![
        stage_pill(LS_SUB_X + 190.0, top_y - 12.0, format!("Top {:.0} cm", top_z * 100.0), pal.muted),
        stage_pill(LS_SUB_X + 190.0, drv_y, format!("Driver centre {:.0} cm", driver_z * 100.0), pal.violet),
        stage_pill(LS_SUB_X + 190.0, bot_y + 14.0, format!("Lift (bottom) {:.0} cm", lift_m * 100.0), pal.amber),
        stage_pill(638.0, (ceil_y - 22.0).max(16.0), format!("Mode {f_mode:.0} Hz"), col),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut wb, mut ws) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    wb.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0, 2.0, st.phase, 80, true);
    ws.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 26.0 * drive_amp.max(0.08), 2.0, st.phase, 80, false);
    sum_layers.push(stroke_layer(wb.finish(), pal.muted, 1.4, 0.65));
    sum_layers.push(stroke_layer(ws.finish(), col, 2.6, 1.0));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fx = |f: f64| cx0 + (f / 30.0).ln() / (250.0_f64 / 30.0).ln() * (cx1 - cx0);
    let fy = |d: f64| cy1 - ((d + 14.0) / 24.0).clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers =
        mini_grid(cx0, cy0, cx1, cy1, &[fy(-8.0), fy(0.0), fy(6.0)], &[fx(50.0), fx(100.0), fx(200.0)], pal);
    let vert_db = |f: f64, z_s: f64| -> f64 {
        let m1 = 1.0 / (1.0 + ((f - f_mode) / 8.0).powi(2));
        let peak = 7.5 * (mode_n * PI * z_s / ceil_m).cos().abs() * m1;
        let phi_fl = TAU * f * (2.0 * z_s / SPEED_OF_SOUND);
        let phi_cl = TAU * f * (2.0 * (ceil_m - z_s) / SPEED_OF_SOUND);
        let fl = 20.0 * (1.0 + 0.65_f64.powi(2) + 2.0 * 0.65 * phi_fl.cos()).max(0.02).sqrt().log10();
        let cl = 20.0 * (1.0 + 0.45_f64.powi(2) + 2.0 * 0.45 * phi_cl.cos()).max(0.02).sqrt().log10();
        (peak + 0.5 * (fl + cl)).clamp(-13.5, 9.5)
    };
    let (mut bp, mut cp) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    let base_pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 30.0 * (250.0_f64 / 30.0).powf(i as f64 / 100.0);
            (fx(f), fy(vert_db(f, 0.5 * LS_CAB_M)))
        })
        .collect();
    let cur_pts: Vec<(f64, f64)> = (0..=100)
        .map(|i| {
            let f = 30.0 * (250.0_f64 / 30.0).powf(i as f64 / 100.0);
            (fx(f), fy(vert_db(f, driver_z)))
        })
        .collect();
    bp.polyline(&base_pts, true);
    cp.polyline(&cur_pts, false);
    chart_layers.push(stroke_layer(bp.finish(), pal.muted, 1.3, 0.58));
    chart_layers.push(stroke_layer(cp.finish(), col, 2.2, 1.0));

    let verdict = if drive_amp < 0.30 {
        format!("Near quiet middle · {f_mode:.0} Hz ceiling mode tamed!")
    } else if lift_m < 0.03 {
        format!("On floor · driver {:.0} cm, ceiling mode strong", driver_z * 100.0)
    } else {
        format!("Lifted {:.0} cm → driver {:.0} cm, top {:.0} cm", lift_m * 100.0, driver_z * 100.0, top_z * 100.0)
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: format!("Ceiling {ceil_m:.1} m · Mode {f_mode:.0} Hz"),
        stage_top_label: "CEILING & FLOOR (SIDE VIEW)".into(),
        stage_left_label: "FLOOR".into(),
        stage_corner_note: "Driver = Lift + half cabinet height".into(),
        stage_field: Some(field),
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Mode drive {:.0}%", drive_amp * 100.0),
        sum_badge_color: col,
        sum_readout: format!("{floor_dip_hz:.0} Hz fl"),
        sum_readout_color: col,
        chart_title: "Vertical bass & ceiling bounce (30–250 Hz)".into(),
        chart_badge: format!("Ceil dip {ceil_dip_hz:.0} Hz"),
        chart_badge_color: pal.violet,
        chart_layers,
        chart_track_shown: false,
        footer_readout: format!(
            "Bottom {:.0} cm · Driver {:.0} cm · Top {:.0} cm (dashed = on floor)",
            lift_m * 100.0,
            driver_z * 100.0,
            top_z * 100.0
        ),
    }
}

/// Octave-band absorption [63, 125, 250, 500, 1k, 2k, 4k Hz] synced to `sph_core::acoustics`
/// (`DOOR`, `OPEN_DOORWAY`, `GLASS_SINGLE`, `GLASS_DOUBLE`, `DRAPES_HEAVY`, and `layered()`);
/// 63 Hz is extrapolated smoothly below `sph_core`'s 125 Hz lowest band.
fn opening_bands(kind: i32, drapes: bool) -> [f64; 7] {
    let layered = |glass: [f64; 7], fab: [f64; 7]| -> [f64; 7] {
        std::array::from_fn(|i| 1.0 - (1.0 - glass[i]) * (1.0 - fab[i]))
    };
    const HEAVY_DRAPES: [f64; 7] = [0.08, 0.14, 0.35, 0.55, 0.72, 0.70, 0.65];
    const SINGLE_GLASS: [f64; 7] = [0.35, 0.35, 0.25, 0.18, 0.12, 0.07, 0.04];
    const DOUBLE_GLASS: [f64; 7] = [0.15, 0.15, 0.05, 0.03, 0.03, 0.02, 0.02];
    match kind {
        0 => [0.14, 0.14, 0.10, 0.06, 0.08, 0.10, 0.10],
        1 => [0.95, 1.00, 1.00, 1.00, 1.00, 1.00, 1.00],
        2 if drapes => layered(SINGLE_GLASS, HEAVY_DRAPES),
        2 => SINGLE_GLASS,
        3 if drapes => layered(DOUBLE_GLASS, HEAVY_DRAPES),
        _ => DOUBLE_GLASS,
    }
}

/// Lab 25: Doors, Glass & Drapes (how openings leak bass, flex glass, or absorb treble).
pub fn render_openings(st: &LabState, pal: &Pal) -> FrameOut {
    let kind = st.op_kind.clamp(0, 3);
    let is_window = kind >= 2;
    let drapes = is_window && st.op_drapes;
    let bands = opening_bands(kind, drapes);
    let bass_abs = 0.5 * (bands[0] + bands[1]);
    let treb_abs = (bands[4] + bands[5] + bands[6]) / 3.0;
    let col = match kind {
        1 => pal.green,
        0 => pal.red,
        _ if drapes => pal.blue,
        _ => pal.amber,
    };

    let wall_x = 460.0;
    let open_y0 = 138.0;
    let open_y1 = 302.0;
    let mut stage_layers = Vec::new();
    let mut grid = SvgBuf::new();
    grid.grid(24.0, 24.0, STAGE_W - 24.0, STAGE_H - 24.0, 56.0);
    stage_layers.push(stroke_layer(grid.finish(), pal.grid, 1.0, 1.0));

    let mut walls = SvgBuf::new();
    walls.rect(wall_x, 20.0, 12.0, open_y0 - 20.0);
    walls.rect(wall_x, open_y1, 12.0, STAGE_H - open_y1 - 20.0);
    stage_layers.push(fill_layer(walls.finish(), pal.wall, 1.0));

    let mut op = SvgBuf::new();
    match kind {
        0 => {
            op.rect(wall_x + 2.0, open_y0, 8.0, open_y1 - open_y0);
            stage_layers.push(fill_layer(op.finish(), pal.red, 0.72));
        }
        1 => {
            op.rect(wall_x + 12.0, open_y0, 108.0, 9.0);
            stage_layers.push(fill_layer(op.finish(), pal.wall, 0.75));
        }
        2 => {
            op.line(wall_x + 6.0, open_y0, wall_x + 6.0, open_y1);
            stage_layers.push(stroke_layer(op.finish(), pal.blue, 3.0, 0.9));
        }
        _ => {
            op.line(wall_x + 2.0, open_y0, wall_x + 2.0, open_y1);
            op.line(wall_x + 10.0, open_y0, wall_x + 10.0, open_y1);
            stage_layers.push(stroke_layer(op.finish(), pal.blue, 2.5, 0.9));
        }
    }
    if drapes {
        let mut dr = SvgBuf::new();
        let pts: Vec<(f64, f64)> = (0..=16)
            .map(|i| {
                let y = open_y0 + (i as f64 / 16.0) * (open_y1 - open_y0);
                (wall_x - 16.0 + if i % 2 == 0 { -6.0 } else { 6.0 }, y)
            })
            .collect();
        dr.polyline(&pts, false);
        stage_layers.push(stroke_layer(dr.finish(), pal.amber, 3.2, 0.92));
    }

    let mid_y = (open_y0 + open_y1) * 0.5;
    let (mut bi, mut bo, mut br, mut ti, mut to, mut tr) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    bi.sine_wave(96.0, wall_x - 24.0, mid_y - 36.0, 18.0, 2.2, st.phase, 64, false);
    ti.sine_wave(96.0, wall_x - 24.0, mid_y + 38.0, 13.0, 6.0, st.phase, 84, false);
    // Reflected pressure-wave amplitude scales as √(1 − α).
    let b_ref = (1.0 - bass_abs).max(0.0025).sqrt();
    let t_ref = (1.0 - treb_abs).max(0.0025).sqrt();
    br.sine_wave(140.0, wall_x - 24.0, mid_y - 36.0, 18.0 * b_ref, 2.2, -st.phase, 64, true);
    tr.sine_wave(140.0, wall_x - 24.0, mid_y + 38.0, 13.0 * t_ref, 6.0, -st.phase, 84, true);
    stage_layers.push(stroke_layer(bi.finish(), pal.violet, 2.2, 0.92));
    stage_layers.push(stroke_layer(ti.finish(), pal.blue, 1.8, 0.92));
    stage_layers.push(stroke_layer(br.finish(), pal.red, 1.7, (b_ref * 0.9) as f32));
    stage_layers.push(stroke_layer(tr.finish(), pal.red, 1.4, (t_ref * 0.9) as f32));
    if kind == 1 {
        bo.sine_wave(wall_x + 20.0, STAGE_W - 44.0, mid_y - 36.0, 17.0, 1.8, st.phase, 56, false);
        to.sine_wave(wall_x + 20.0, STAGE_W - 44.0, mid_y + 38.0, 12.0, 4.8, st.phase, 76, false);
        stage_layers.push(stroke_layer(bo.finish(), pal.green, 2.2, 0.88));
        stage_layers.push(stroke_layer(to.finish(), pal.green, 1.8, 0.88));
    }

    let nodes = vec![stage_node(0, 74.0, mid_y, 34.0, 34.0, "Spk", pal.blue, st.phase.sin() * 0.3, 1.0)];
    let name = match kind {
        0 => "Closed door",
        1 => "Open door",
        2 if drapes => "Single glass + drapes",
        2 => "Single-pane glass",
        3 if drapes => "Double glass + drapes",
        _ => "Double-pane glass",
    };
    let pills = vec![
        stage_pill(250.0, 108.0, format!("Bass soaked/lost: {:.0}%", bass_abs * 100.0), pal.violet),
        stage_pill(250.0, 336.0, format!("Treble soaked/lost: {:.0}%", treb_abs * 100.0), pal.blue),
        stage_pill(
            wall_x + 128.0,
            if kind == 1 { mid_y - 98.0 } else { mid_y },
            if kind == 1 { "Sound escapes!" } else { "Next room sealed" },
            col,
        ),
    ];

    let mut sum_layers = sum_axis_layers(pal);
    let (mut w_ref, mut w_abs) = (SvgBuf::with_capacity(512), SvgBuf::with_capacity(512));
    w_ref.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 30.0 * b_ref, 2.0, st.phase, 80, true);
    w_abs.sine_wave(14.0, MINI_W - 14.0, MINI_H * 0.52, 30.0 * treb_abs, 4.5, st.phase, 96, false);
    sum_layers.push(stroke_layer(w_ref.finish(), pal.red, 2.0, 0.85));
    sum_layers.push(stroke_layer(w_abs.finish(), pal.green, 2.2, 0.95));

    let (cx0, cy0, cx1, cy1) = chart_frame();
    let fy = |a: f64| cy1 - a.clamp(0.0, 1.0) * (cy1 - cy0);
    let mut chart_layers = mini_grid(cx0, cy0, cx1, cy1, &[fy(0.25), fy(0.5), fy(0.75)], &[], pal);
    let span = (cx1 - cx0) / 7.0;
    let bw = span * 0.62;
    for (i, &a) in bands.iter().enumerate() {
        let bx = cx0 + span * (i as f64 + 0.5) - bw * 0.5;
        let bc = if i <= 1 {
            pal.violet
        } else if i <= 3 {
            pal.amber
        } else {
            pal.blue
        };
        let mut bar = SvgBuf::new();
        bar.rect(bx, fy(a), bw, cy1 - fy(a));
        chart_layers.push(fill_layer(bar.finish(), bc, 0.86));
    }

    let verdict = match kind {
        1 => "Open door leaks bass & echoes into the next room".into(),
        0 => "Closed door reflects almost everything like a wall".into(),
        _ if drapes => "Drapes calm treble glare; bass mostly bounces back".into(),
        2 => "Thin single glass flexes a bit in bass, glares in treble".into(),
        _ => "Stiffer double glass keeps more bass inside the room".into(),
    };
    FrameOut {
        verdict_text: verdict,
        verdict_color: col,
        stage_badge: name.into(),
        stage_top_label: "DOORS, GLASS & CURTAINS".into(),
        stage_left_label: "ROOM".into(),
        stage_corner_note: "Violet = bass · Blue = treble · Green = escaped".into(),
        stage_field: None,
        stage_layers,
        stage_nodes: nodes,
        stage_pills: pills,
        sum_layers,
        sum_badge: format!("Bass {:.0}% · Treble {:.0}%", bass_abs * 100.0, treb_abs * 100.0),
        sum_badge_color: col,
        sum_readout: if kind == 1 { "Open" } else { "Closed" }.into(),
        sum_readout_color: col,
        chart_title: "Soaked or escaped by pitch (63–4 kHz)".into(),
        chart_badge: name.into(),
        chart_badge_color: col,
        chart_layers,
        chart_track_shown: false,
        footer_readout: if kind == 1 {
            "Open doors cut echo & boom, though SweepSpot can't model the next room"
        } else {
            "Glass flexes slightly in bass; curtains only soften mids & treble"
        }
        .into(),
    }
}
