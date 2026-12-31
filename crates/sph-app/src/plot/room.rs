//! Top-down predicted-bass room image renderer for Measure mode's Room tab.

use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};
use sph_core::room::{BassMap, Ceiling, Point3, RidgeAxis, RoomDims, SlopeWall};

/// A speaker drawn on the room view.
pub struct RoomMarker {
    pub pos: Point3,
    pub color: Color,
    /// Highlight ring (the speaker the map is about).
    pub ring: bool,
    /// Label used to derive a compact map tag (`L`, `R`, `C`, `SUB`, `RL`, `RR`).
    pub label: String,
}

/// Pixels per metre of the room view.
const ROOM_PX_PER_M: f64 = 80.0;

fn blend(dst: &mut Rgba8Pixel, (r, g, b): (u8, u8, u8), a: f64) {
    let mix = |d: u8, s: u8| (d as f64 * (1.0 - a) + s as f64 * a).round() as u8;
    dst.r = mix(dst.r, r);
    dst.g = mix(dst.g, g);
    dst.b = mix(dst.b, b);
}

/// Top view of the room (front wall at the top): the predicted-bass map (green = smoother
/// than now, red = rougher), the seat, the mic points, the speakers and the suggested move.
pub fn room_image(
    room: &RoomDims,
    seat: &Point3,
    mic_points: &[Point3],
    speakers: &[RoomMarker],
    map: Option<&BassMap>,
    dark: bool,
    show_ceiling: bool,
) -> Image {
    let w = (room.width * ROOM_PX_PER_M).round().clamp(80.0, 1600.0) as usize;
    let h = (room.length * ROOM_PX_PER_M).round().clamp(80.0, 1600.0) as usize;
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    let px = buf.make_mut_slice();
    let floor = if dark { (41u8, 41u8, 41u8) } else { (241u8, 243u8, 246u8) };
    for p in px.iter_mut() {
        *p = Rgba8Pixel { r: floor.0, g: floor.1, b: floor.2, a: 255 };
    }
    let to_px = |p: &Point3| (p.x / room.width * w as f64, p.y / room.length * h as f64);
    // Map cells, bilinear between cell centres.
    if let Some(m) = map {
        let cell = |i: isize, j: isize| -> f64 {
            let i = i.clamp(0, m.nx as isize - 1) as usize;
            let j = j.clamp(0, m.ny as isize - 1) as usize;
            m.rough_db[j * m.nx + i]
        };
        for y in 0..h {
            for x in 0..w {
                let fx = (x as f64 + 0.5) / w as f64 * m.nx as f64 - 0.5;
                let fy = (y as f64 + 0.5) / h as f64 * m.ny as f64 - 0.5;
                let (i0, j0) = (fx.floor() as isize, fy.floor() as isize);
                let (tx, ty) = (fx - i0 as f64, fy - j0 as f64);
                let c = [cell(i0, j0), cell(i0 + 1, j0), cell(i0, j0 + 1), cell(i0 + 1, j0 + 1)];
                if c.iter().any(|v| !v.is_finite()) {
                    // Not allowed here: leave the floor, hatched lightly.
                    if (x + y) % 9 == 0 {
                        blend(&mut px[y * w + x], (128, 128, 128), 0.25);
                    }
                    continue;
                }
                let v = (c[0] * (1.0 - tx) + c[1] * tx) * (1.0 - ty) + (c[2] * (1.0 - tx) + c[3] * tx) * ty;
                // Better than now → green, worse → red; ±3 dB of roughness is the full scale.
                let d = ((m.current_db - v) / 3.0).clamp(-1.0, 1.0);
                let (col, a) =
                    if d >= 0.0 { ((16, 185, 129), 0.15 + 0.6 * d) } else { ((239, 68, 68), 0.15 + 0.6 * -d) };
                blend(&mut px[y * w + x], col, a);
            }
        }
    }
    let mut disc = |cx: f64, cy: f64, r: f64, col: (u8, u8, u8), a: f64, ring_only: bool| {
        let (x0, x1) = ((cx - r - 1.0).floor().max(0.0) as usize, ((cx + r + 1.0).ceil() as usize).min(w));
        let (y0, y1) = ((cy - r - 1.0).floor().max(0.0) as usize, ((cy + r + 1.0).ceil() as usize).min(h));
        for y in y0..y1 {
            for x in x0..x1 {
                let d = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
                let cover = (r + 0.5 - d).clamp(0.0, 1.0);
                let cover = if ring_only { cover * (d - (r - 2.2)).clamp(0.0, 1.0) } else { cover };
                if cover > 0.0 {
                    blend(&mut px[y * w + x], col, a * cover);
                }
            }
        }
    };
    let ink = if dark { (232, 232, 232) } else { (30, 34, 42) };
    // Suggested move: a dotted trail and a ring at the target (and its mirror partner if mirrored).
    if let Some(m) = map {
        if let Some(s) = m.suggestion {
            let mut draw_move = |from: Point3, to: Point3| {
                let (ax, ay) = to_px(&from);
                let (bx, by) = to_px(&to);
                let n = (((bx - ax).powi(2) + (by - ay).powi(2)).sqrt() / 6.0).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let t = k as f64 / n as f64;
                    disc(ax + (bx - ax) * t, ay + (by - ay) * t, 1.6, ink, 0.8, false);
                }
                disc(bx, by, 9.0, ink, 0.95, true);
            };
            draw_move(m.current, s.to);
            if m.mirror.is_some() {
                let mx = |x: f64| (2.0 * seat.x - x).clamp(0.0, room.width);
                draw_move(
                    Point3::new(mx(m.current.x), m.current.y, m.current.z),
                    Point3::new(mx(s.to.x), s.to.y, s.to.z),
                );
            }
        }
    }
    for p in mic_points {
        let (x, y) = to_px(p);
        disc(x, y, 2.6, ink, 0.55, false);
    }
    let (sx, sy) = to_px(seat);
    disc(sx, sy, 8.0, ink, 0.95, false);
    disc(sx, sy, 4.5, (255, 255, 255), 1.0, false);
    for s in speakers {
        let (x, y) = to_px(&s.pos);
        let c = (s.color.red(), s.color.green(), s.color.blue());
        disc(x, y, 8.5, (255, 255, 255), 0.9, false);
        disc(x, y, 7.0, c, 1.0, false);
        if s.ring {
            disc(x, y, 12.5, c, 0.9, true);
        }
    }
    let pts: Vec<(f64, f64)> = speakers.iter().map(|s| to_px(&s.pos)).collect();
    for (idx, s) in speakers.iter().enumerate() {
        let (x, y) = pts[idx];
        let tag = short_marker_tag(&s.label);
        draw_marker_label(px, w, h, x, y, &tag, s.ring, &pts, idx);
    }
    // Architectural ceiling slope / gable overlay when enabled.
    if show_ceiling && !room.is_flat() {
        draw_ceiling_overlay(px, w, h, room, map.is_some(), dark);
    }
    // Outer walls.
    for x in 0..w {
        for t in 0..3 {
            blend(&mut px[t * w + x], ink, 0.85);
            blend(&mut px[(h - 1 - t) * w + x], ink, 0.5);
        }
    }
    for y in 0..h {
        for t in 0..2 {
            blend(&mut px[y * w + t], ink, 0.5);
            blend(&mut px[y * w + w - 1 - t], ink, 0.5);
        }
    }
    let void_bg = if dark { (24u8, 24u8, 24u8) } else { (248u8, 250u8, 252u8) };
    // Bay window(s) or custom polygon: blank exterior and draw polygon wall segments cleanly.
    if room.has_any_bay() || room.is_polygon() {
        for y in 0..h {
            for x in 0..w {
                let (mx, my) = ((x as f64 + 0.5) / w as f64 * room.width, (y as f64 + 0.5) / h as f64 * room.length);
                if !room.contains_xy(mx, my) {
                    px[y * w + x] = Rgba8Pixel { r: void_bg.0, g: void_bg.1, b: void_bg.2, a: 255 };
                }
            }
        }
        if room.is_polygon() {
            for seg in room.wall_segments() {
                let (ax, ay) = (seg.x0 / room.width * (w - 1) as f64, seg.y0 / room.length * (h - 1) as f64);
                let (bx, by) = (seg.x1 / room.width * (w - 1) as f64, seg.y1 / room.length * (h - 1) as f64);
                let steps = ((bx - ax).hypot(by - ay) * 2.0).ceil().max(1.0) as usize;
                for s in 0..=steps {
                    let t = s as f64 / steps as f64;
                    let cx = (ax + (bx - ax) * t).round() as isize;
                    let cy = (ay + (by - ay) * t).round() as isize;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let (pxi, pyi) = (cx + dx, cy + dy);
                            if pxi >= 0 && (pxi as usize) < w && pyi >= 0 && (pyi as usize) < h {
                                blend(&mut px[pyi as usize * w + pxi as usize], ink, 0.72);
                            }
                        }
                    }
                }
            }
        }
    }
    draw_cutouts(px, w, h, room, ink, void_bg);
    Image::from_rgba8(buf)
}

fn draw_ceiling_overlay(px: &mut [Rgba8Pixel], w: usize, h: usize, room: &RoomDims, has_map: bool, dark: bool) {
    let r = room.normalized();
    let [mx0, my0, mx1, my1] = r.main_box();
    let mw = (mx1 - mx0).max(1e-6);
    let ml = (my1 - my0).max(1e-6);
    let px_x = |xm: f64| ((xm / r.width) * w as f64).round().clamp(0.0, (w - 1) as f64) as usize;
    let px_y = |ym: f64| ((ym / r.length) * h as f64).round().clamp(0.0, (h - 1) as f64) as usize;
    let main_px = [px_x(mx0), px_y(my0), px_x(mx1), px_y(my1)];
    let [bx0, by0, bx1, by1] = main_px;

    let lo = r.min_height();
    let hi = r.max_height();
    let dh = (hi - lo).max(1e-6);
    let shade_col = if dark { (0, 0, 0) } else { (30, 41, 59) };
    let amber = (245, 158, 11);
    let accent = if dark { (106, 168, 255) } else { (37, 99, 235) };
    let contour_col = if dark { (232, 232, 232) } else { (30, 41, 59) };
    let shade_max = if has_map { 0.14 } else { 0.22 };

    // Full-room elevation shading + < 2.0 m headroom tint using true bay-aware ceiling height.
    for y in 0..h {
        let ym = (y as f64 + 0.5) / h.max(1) as f64 * r.length;
        for x in 0..w {
            let xm = (x as f64 + 0.5) / w.max(1) as f64 * r.width;
            let h_here = r.ceiling_height_at(xm, ym);
            let t = ((h_here - lo) / dh).clamp(0.0, 1.0);
            blend(&mut px[y * w + x], shade_col, (1.0 - t) * shade_max);
            if h_here < 2.0 {
                blend(&mut px[y * w + x], amber, if has_map { 0.08 } else { 0.13 });
            }
        }
    }

    // Iso-height dashed contour lines over the main-room ceiling extent.
    let step = if dh <= 0.9 {
        0.25
    } else if dh <= 2.8 {
        0.5
    } else {
        1.0
    };
    let first_k = (lo / step).floor() as i64 + 1;
    let last_k = (hi / step).ceil() as i64 - 1;
    let draw_h_line = |px: &mut [Rgba8Pixel], yy: usize, col: (u8, u8, u8), alpha: f64| {
        if yy < h {
            for x in bx0..=bx1 {
                if (x / 5) % 2 == 0 {
                    blend(&mut px[yy * w + x], col, alpha);
                }
            }
        }
    };
    let draw_v_line = |px: &mut [Rgba8Pixel], xx: usize, col: (u8, u8, u8), alpha: f64| {
        if xx < w {
            for y in by0..=by1 {
                if (y / 5) % 2 == 0 {
                    blend(&mut px[y * w + xx], col, alpha);
                }
            }
        }
    };
    for k in first_k..=last_k {
        let hc = k as f64 * step;
        let t = (hc - lo) / dh;
        if !(0.08..=0.92).contains(&t) {
            continue;
        }
        let is_hr = (hc - 2.0).abs() < 0.04;
        let col = if is_hr { amber } else { contour_col };
        let alpha = if is_hr { 0.80 } else { 0.36 };
        match r.ceiling {
            Ceiling::Flat => {}
            Ceiling::Slanted { high_wall, .. } => match high_wall {
                SlopeWall::Back => draw_h_line(px, px_y(my0 + t * ml), col, alpha),
                SlopeWall::Front => draw_h_line(px, px_y(my0 + (1.0 - t) * ml), col, alpha),
                SlopeWall::Right => draw_v_line(px, px_x(mx0 + t * mw), col, alpha),
                SlopeWall::Left => draw_v_line(px, px_x(mx0 + (1.0 - t) * mw), col, alpha),
            },
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => {
                    draw_v_line(px, px_x(mx0 + 0.5 * t * mw), col, alpha);
                    draw_v_line(px, px_x(mx1 - 0.5 * t * mw), col, alpha);
                }
                RidgeAxis::LeftToRight => {
                    draw_h_line(px, px_y(my0 + 0.5 * t * ml), col, alpha);
                    draw_h_line(px, px_y(my1 - 0.5 * t * ml), col, alpha);
                }
            },
            Ceiling::DoubleGable { slope_run, .. } => {
                let d = t * slope_run.min(0.5 * mw.min(ml));
                let (x0, x1) = (px_x(mx0 + d), px_x(mx1 - d));
                let (y0, y1) = (px_y(my0 + d), px_y(my1 - d));
                for x in x0..=x1 {
                    if (x / 5) % 2 == 0 {
                        blend(&mut px[y0 * w + x], col, alpha);
                        blend(&mut px[y1 * w + x], col, alpha);
                    }
                }
                for y in y0..=y1 {
                    if (y / 5) % 2 == 0 {
                        blend(&mut px[y * w + x0], col, alpha);
                        blend(&mut px[y * w + x1], col, alpha);
                    }
                }
            }
        }
    }

    draw_ceiling_bars(px, w, h, &r, [mx0, my0, mx1, my1], main_px, amber, accent);
}

#[allow(clippy::too_many_arguments)]
fn draw_ceiling_bars(
    px: &mut [Rgba8Pixel],
    w: usize,
    h: usize,
    r: &RoomDims,
    main_m: [f64; 4],
    main_px: [usize; 4],
    amber: (u8, u8, u8),
    accent: (u8, u8, u8),
) {
    let [mx0, my0, mx1, my1] = main_m;
    let [bx0, by0, bx1, by1] = main_px;
    let mw = (mx1 - mx0).max(1e-6);
    let ml = (my1 - my0).max(1e-6);
    let px_x = |xm: f64| ((xm / r.width) * w as f64).round().clamp(0.0, (w - 1) as f64) as usize;
    let px_y = |ym: f64| ((ym / r.length) * h as f64).round().clamp(0.0, (h - 1) as f64) as usize;

    let bar_h = |px: &mut [Rgba8Pixel], y0: usize, col: (u8, u8, u8), alpha: f64| {
        for dy in 0..3 {
            let y = (y0 + dy).min(h - 1);
            for x in bx0..=bx1 {
                blend(&mut px[y * w + x], col, alpha);
            }
        }
    };
    let bar_v = |px: &mut [Rgba8Pixel], x0: usize, col: (u8, u8, u8), alpha: f64| {
        for dx in 0..3 {
            let x = (x0 + dx).min(w - 1);
            for y in by0..=by1 {
                blend(&mut px[y * w + x], col, alpha);
            }
        }
    };
    let top_y = (by0 + 3).min(h - 1);
    let bot_y = by1.saturating_sub(5);
    let left_x = (bx0 + 2).min(w - 1);
    let right_x = bx1.saturating_sub(4);
    match r.ceiling {
        Ceiling::Flat => {}
        Ceiling::Slanted { high_wall, .. } => match high_wall {
            SlopeWall::Back => {
                bar_h(px, top_y, amber, 0.85);
                bar_h(px, bot_y, accent, 0.85);
            }
            SlopeWall::Front => {
                bar_h(px, top_y, accent, 0.85);
                bar_h(px, bot_y, amber, 0.85);
            }
            SlopeWall::Right => {
                bar_v(px, left_x, amber, 0.85);
                bar_v(px, right_x, accent, 0.85);
            }
            SlopeWall::Left => {
                bar_v(px, left_x, accent, 0.85);
                bar_v(px, right_x, amber, 0.85);
            }
        },
        Ceiling::Gable { ridge, .. } => match ridge {
            RidgeAxis::FrontToBack => {
                let cx = px_x(0.5 * (mx0 + mx1));
                for y in by0..=by1 {
                    if (y / 7) % 2 == 0 {
                        blend(&mut px[y * w + cx], accent, 0.85);
                        if cx + 1 < w {
                            blend(&mut px[y * w + cx + 1], accent, 0.85);
                        }
                    }
                }
                bar_v(px, left_x, amber, 0.78);
                bar_v(px, right_x, amber, 0.78);
            }
            RidgeAxis::LeftToRight => {
                let cy = px_y(0.5 * (my0 + my1));
                for x in bx0..=bx1 {
                    if (x / 7) % 2 == 0 {
                        blend(&mut px[cy * w + x], accent, 0.85);
                        if cy + 1 < h {
                            blend(&mut px[(cy + 1) * w + x], accent, 0.85);
                        }
                    }
                }
                bar_h(px, top_y, amber, 0.78);
                bar_h(px, bot_y, amber, 0.78);
            }
        },
        Ceiling::DoubleGable { slope_run, .. } => {
            bar_h(px, top_y, amber, 0.75);
            bar_h(px, bot_y, amber, 0.75);
            bar_v(px, left_x, amber, 0.75);
            bar_v(px, right_x, amber, 0.75);
            let run = slope_run.min(0.5 * mw.min(ml));
            let (x0, x1) = (px_x(mx0 + run), px_x(mx1 - run));
            let (y0, y1) = (px_y(my0 + run), px_y(my1 - run));
            for x in x0..=x1 {
                if (x / 6) % 2 == 0 {
                    blend(&mut px[y0 * w + x], accent, 0.85);
                    blend(&mut px[y1 * w + x], accent, 0.85);
                }
            }
            for y in y0..=y1 {
                if (y / 6) % 2 == 0 {
                    blend(&mut px[y * w + x0], accent, 0.85);
                    blend(&mut px[y * w + x1], accent, 0.85);
                }
            }
            let draw_diag = |px: &mut [Rgba8Pixel], ax: usize, ay: usize, bx: usize, by: usize| {
                let steps = ax.abs_diff(bx).max(ay.abs_diff(by)).max(1);
                for s in 0..=steps {
                    let t = s as f64 / steps as f64;
                    let xx = (ax as f64 + (bx as f64 - ax as f64) * t).round() as usize;
                    let yy = (ay as f64 + (by as f64 - ay as f64) * t).round() as usize;
                    if xx < w && yy < h {
                        blend(&mut px[yy * w + xx], accent, 0.65);
                    }
                }
            };
            draw_diag(px, bx0, by0, x0, y0);
            draw_diag(px, bx1, by0, x1, y0);
            draw_diag(px, bx0, by1, x0, y1);
            draw_diag(px, bx1, by1, x1, y1);
        }
    }
}

fn draw_cutouts(px: &mut [Rgba8Pixel], w: usize, h: usize, room: &RoomDims, ink: (u8, u8, u8), void_bg: (u8, u8, u8)) {
    // Non-rectangular (L-shape / U-shape / multi-notch) cutout voids + architectural inner walls.
    for [cx0, cy0, cx1, cy1] in room.cutout_rects() {
        let px0 = ((cx0 / room.width) * w as f64).round().clamp(0.0, w as f64) as usize;
        let py0 = ((cy0 / room.length) * h as f64).round().clamp(0.0, h as f64) as usize;
        let px1 = ((cx1 / room.width) * w as f64).round().clamp(0.0, w as f64) as usize;
        let py1 = ((cy1 / room.length) * h as f64).round().clamp(0.0, h as f64) as usize;
        for y in py0..py1.min(h) {
            for x in px0..px1.min(w) {
                px[y * w + x] = Rgba8Pixel { r: void_bg.0, g: void_bg.1, b: void_bg.2, a: 255 };
            }
        }
        // Subtle dashed outer bounding hint along open edges of the cutout.
        if py0 == 0 {
            for (x, pixel) in px.iter_mut().enumerate().take(px1.min(w)).skip(px0) {
                if (x / 5) % 2 == 0 {
                    blend(pixel, ink, 0.22);
                }
            }
        }
        if py1 >= h {
            for x in px0..px1.min(w) {
                if (x / 5) % 2 == 0 {
                    blend(&mut px[(h - 1) * w + x], ink, 0.22);
                }
            }
        }
        if px0 == 0 {
            for y in py0..py1.min(h) {
                if (y / 5) % 2 == 0 {
                    blend(&mut px[y * w], ink, 0.22);
                }
            }
        }
        if px1 >= w {
            for y in py0..py1.min(h) {
                if (y / 5) % 2 == 0 {
                    blend(&mut px[y * w + w - 1], ink, 0.22);
                }
            }
        }
        // Solid inner walls along edges interior to the bounding box.
        if px0 > 0 {
            for y in py0..py1.min(h) {
                for t in 0..3 {
                    let x = px0.saturating_sub(t);
                    blend(&mut px[y * w + x], ink, 0.78);
                }
            }
        }
        if px1 < w {
            for y in py0..py1.min(h) {
                for t in 0..3 {
                    let x = (px1 + t).min(w - 1);
                    blend(&mut px[y * w + x], ink, 0.78);
                }
            }
        }
        if py0 > 0 {
            for x in px0..px1.min(w) {
                for t in 0..3 {
                    let y = py0.saturating_sub(t);
                    blend(&mut px[y * w + x], ink, 0.78);
                }
            }
        }
        if py1 < h {
            for x in px0..px1.min(w) {
                for t in 0..3 {
                    let y = (py1 + t).min(h - 1);
                    blend(&mut px[y * w + x], ink, 0.78);
                }
            }
        }
    }
}

fn short_marker_tag(label: &str) -> String {
    let base = label.split(" · ").next().unwrap_or(label).trim();
    let low = base.to_ascii_lowercase();
    if low.starts_with("sub") {
        "SUB".to_string()
    } else if low.starts_with("rear l") {
        "RL".to_string()
    } else if low.starts_with("rear r") {
        "RR".to_string()
    } else if low.starts_with("surround l") {
        "SL".to_string()
    } else if low.starts_with("surround r") {
        "SR".to_string()
    } else if low == "left" {
        "L".to_string()
    } else if low == "right" {
        "R".to_string()
    } else if low == "center" || low == "centre" {
        "C".to_string()
    } else {
        base.chars().filter(|c| c.is_ascii_alphanumeric()).take(3).collect::<String>().to_ascii_uppercase()
    }
}

fn glyph_3x5(ch: char) -> [u8; 5] {
    match ch {
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b111, 0b100, 0b100, 0b100, 0b111],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b111, 0b100, 0b111, 0b001, 0b111],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        _ => [0b000, 0b010, 0b000, 0b010, 0b000],
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_marker_label(
    px: &mut [Rgba8Pixel],
    w: usize,
    h: usize,
    cx: f64,
    cy: f64,
    tag: &str,
    ring: bool,
    others: &[(f64, f64)],
    self_idx: usize,
) {
    if tag.is_empty() {
        return;
    }
    let scale = 2usize;
    let chars: Vec<char> = tag.chars().collect();
    let gw = chars.len() * (3 * scale) + chars.len().saturating_sub(1) * 2;
    let gh = 5 * scale;
    let (pad_x, pad_y, margin) = (4usize, 3usize, 8isize);
    let (pw, ph) = (gw + pad_x * 2, gh + pad_y * 2);
    let gap = if ring { 14.0 } else { 11.0 };
    let (pw_f, ph_f, w_i, h_i) = (pw as f64, ph as f64, w as isize, h as isize);
    let near_bot = cy > h as f64 * 0.80;
    let cands: [(isize, isize, i32); 4] = [
        ((cx - pw_f * 0.5).round() as isize, (cy + gap).round() as isize, if near_bot { 12 } else { 0 }),
        ((cx - pw_f * 0.5).round() as isize, (cy - gap - ph_f).round() as isize, if near_bot { 0 } else { 2 }),
        ((cx + gap).round() as isize, (cy - ph_f * 0.5).round() as isize, 4),
        ((cx - gap - pw_f).round() as isize, (cy - ph_f * 0.5).round() as isize, 5),
    ];
    let (best_x, best_y) = cands
        .iter()
        .min_by_key(|&&(rx, ry, bias)| {
            let out = rx < margin || ry < margin || rx + pw as isize > w_i - margin || ry + ph as isize > h_i - margin;
            let mut pen = bias + if out { 100 } else { 0 };
            for (j, &(ox, oy)) in others.iter().enumerate() {
                if j == self_idx {
                    continue;
                }
                let dx = ((rx as f64) - ox).max(ox - (rx + pw as isize) as f64).max(0.0);
                let dy = ((ry as f64) - oy).max(oy - (ry + ph as isize) as f64).max(0.0);
                if dx * dx + dy * dy < 14.0 * 14.0 {
                    pen += 50;
                }
            }
            pen
        })
        .map(|&(rx, ry, _)| (rx, ry))
        .unwrap_or((cands[0].0, cands[0].1));
    let x0 = best_x.clamp(margin, (w_i - pw as isize - margin).max(margin)) as usize;
    let y0 = best_y.clamp(margin, (h_i - ph as isize - margin).max(margin)) as usize;
    for y in y0..(y0 + ph).min(h) {
        for x in x0..(x0 + pw).min(w) {
            let corner = (x == x0 || x + 1 == x0 + pw) && (y == y0 || y + 1 == y0 + ph);
            if !corner {
                blend(&mut px[y * w + x], (15, 19, 28), 0.86);
            }
        }
    }
    for (ci, &ch) in chars.iter().enumerate() {
        let rows = glyph_3x5(ch);
        let gx = x0 + pad_x + ci * (3 * scale + 2);
        let gy = y0 + pad_y;
        for (ry, &bits) in rows.iter().enumerate() {
            for col in 0..3 {
                if (bits >> (2 - col)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let (pxi, pyi) = (gx + col * scale + sx, gy + ry * scale + sy);
                            if pxi < w && pyi < h {
                                px[pyi * w + pxi] = Rgba8Pixel { r: 245, g: 248, b: 252, a: 255 };
                            }
                        }
                    }
                }
            }
        }
    }
}
