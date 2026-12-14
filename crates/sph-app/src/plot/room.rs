//! Top-down predicted-bass room image renderer for Measure mode's Room tab.

use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};
use sph_core::room::{BassMap, Ceiling, Point3, RidgeAxis, RoomDims, SlopeWall};

/// A speaker drawn on the room view.
pub struct RoomMarker {
    pub pos: Point3,
    pub color: Color,
    /// Highlight ring (the speaker the map is about).
    pub ring: bool,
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
    let floor = if dark { (38u8, 41u8, 48u8) } else { (241u8, 243u8, 246u8) };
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
    let ink = if dark { (230, 232, 236) } else { (30, 34, 42) };
    // Suggested move: a dotted trail and a ring at the target.
    if let Some(s) = map.and_then(|m| m.suggestion) {
        let (ax, ay) = to_px(&map.map_or(s.to, |m| m.current));
        let (bx, by) = to_px(&s.to);
        let n = (((bx - ax).powi(2) + (by - ay).powi(2)).sqrt() / 6.0).ceil().max(1.0) as usize;
        for k in 0..=n {
            let t = k as f64 / n as f64;
            disc(ax + (bx - ax) * t, ay + (by - ay) * t, 1.6, ink, 0.8, false);
        }
        disc(bx, by, 9.0, ink, 0.95, true);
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
    // Architectural ceiling slope / gable overlay when enabled.
    if show_ceiling && !room.is_flat() {
        let r = room.normalized();
        let lo = r.min_height();
        let hi = r.max_height();
        let dh = (hi - lo).max(1e-6);
        let shade_col = if dark { (0, 0, 0) } else { (30, 41, 59) };
        let amber = (245, 158, 11);
        let accent = if dark { (106, 168, 255) } else { (37, 99, 235) };
        let contour_col = if dark { (226, 232, 240) } else { (30, 41, 59) };
        let shade_max = if map.is_some() { 0.14 } else { 0.22 };

        // Full-room elevation shading + < 2.0 m headroom tint.
        for y in 0..h {
            let fy = y as f64 / h.max(1) as f64;
            for x in 0..w {
                let fx = x as f64 / w.max(1) as f64;
                // Normalized height 0 (low) .. 1 (high).
                let t = match r.ceiling {
                    Ceiling::Flat => 1.0,
                    Ceiling::Slanted { high_wall, .. } => match high_wall {
                        SlopeWall::Back => fy,
                        SlopeWall::Front => 1.0 - fy,
                        SlopeWall::Right => fx,
                        SlopeWall::Left => 1.0 - fx,
                    },
                    Ceiling::Gable { ridge, .. } => {
                        let u = match ridge {
                            RidgeAxis::FrontToBack => fx,
                            RidgeAxis::LeftToRight => fy,
                        };
                        1.0 - (2.0 * u - 1.0).abs()
                    }
                    Ceiling::DoubleGable { .. } => {
                        ((r.ceiling_height_at(fx * r.width, fy * r.length) - lo) / dh).clamp(0.0, 1.0)
                    }
                };
                blend(&mut px[y * w + x], shade_col, (1.0 - t) * shade_max);
                let h_here = lo + dh * t;
                if h_here < 2.0 {
                    blend(&mut px[y * w + x], amber, if map.is_some() { 0.08 } else { 0.13 });
                }
            }
        }

        // Iso-height dashed contour lines.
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
                for x in 0..w {
                    if (x / 5) % 2 == 0 {
                        blend(&mut px[yy * w + x], col, alpha);
                    }
                }
            }
        };
        let draw_v_line = |px: &mut [Rgba8Pixel], xx: usize, col: (u8, u8, u8), alpha: f64| {
            if xx < w {
                for y in 0..h {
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
                    SlopeWall::Back => draw_h_line(px, (t * h as f64).round() as usize, col, alpha),
                    SlopeWall::Front => draw_h_line(px, ((1.0 - t) * h as f64).round() as usize, col, alpha),
                    SlopeWall::Right => draw_v_line(px, (t * w as f64).round() as usize, col, alpha),
                    SlopeWall::Left => draw_v_line(px, ((1.0 - t) * w as f64).round() as usize, col, alpha),
                },
                Ceiling::Gable { ridge, .. } => match ridge {
                    RidgeAxis::FrontToBack => {
                        draw_v_line(px, (0.5 * t * w as f64).round() as usize, col, alpha);
                        draw_v_line(px, ((1.0 - 0.5 * t) * w as f64).round() as usize, col, alpha);
                    }
                    RidgeAxis::LeftToRight => {
                        draw_h_line(px, (0.5 * t * h as f64).round() as usize, col, alpha);
                        draw_h_line(px, ((1.0 - 0.5 * t) * h as f64).round() as usize, col, alpha);
                    }
                },
                Ceiling::DoubleGable { slope_run, .. } => {
                    let d = t * slope_run.min(0.5 * r.width.min(r.length));
                    let x0 = ((d / r.width) * w as f64).round() as usize;
                    let x1 = (((r.width - d) / r.width) * w as f64).round() as usize;
                    let y0 = ((d / r.length) * h as f64).round() as usize;
                    let y1 = (((r.length - d) / r.length) * h as f64).round() as usize;
                    let (x0, x1) = (x0.min(w - 1), x1.min(w - 1));
                    let (y0, y1) = (y0.min(h - 1), y1.min(h - 1));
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

        // Color-coded edge bars (amber = low/eave wall, blue = high wall / gable ridge).
        match r.ceiling {
            Ceiling::Flat => {}
            Ceiling::Slanted { high_wall, .. } => {
                let bar_h = |px: &mut [Rgba8Pixel], y0: usize, col: (u8, u8, u8)| {
                    for dy in 0..3 {
                        let y = (y0 + dy).min(h - 1);
                        for x in 0..w {
                            blend(&mut px[y * w + x], col, 0.85);
                        }
                    }
                };
                let bar_v = |px: &mut [Rgba8Pixel], x0: usize, col: (u8, u8, u8)| {
                    for dx in 0..3 {
                        let x = (x0 + dx).min(w - 1);
                        for y in 0..h {
                            blend(&mut px[y * w + x], col, 0.85);
                        }
                    }
                };
                match high_wall {
                    SlopeWall::Back => {
                        bar_h(px, 3, amber);
                        bar_h(px, h.saturating_sub(6), accent);
                    }
                    SlopeWall::Front => {
                        bar_h(px, 3, accent);
                        bar_h(px, h.saturating_sub(6), amber);
                    }
                    SlopeWall::Right => {
                        bar_v(px, 2, amber);
                        bar_v(px, w.saturating_sub(5), accent);
                    }
                    SlopeWall::Left => {
                        bar_v(px, 2, accent);
                        bar_v(px, w.saturating_sub(5), amber);
                    }
                }
            }
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => {
                    let cx = w / 2;
                    for y in 0..h {
                        if (y / 7) % 2 == 0 {
                            blend(&mut px[y * w + cx], accent, 0.85);
                            if cx + 1 < w {
                                blend(&mut px[y * w + cx + 1], accent, 0.85);
                            }
                        }
                        for dx in 0..3 {
                            blend(&mut px[y * w + (2 + dx).min(w - 1)], amber, 0.78);
                            blend(&mut px[y * w + w.saturating_sub(5 - dx)], amber, 0.78);
                        }
                    }
                }
                RidgeAxis::LeftToRight => {
                    let cy = h / 2;
                    for x in 0..w {
                        if (x / 7) % 2 == 0 {
                            blend(&mut px[cy * w + x], accent, 0.85);
                            if cy + 1 < h {
                                blend(&mut px[(cy + 1) * w + x], accent, 0.85);
                            }
                        }
                        for dy in 0..3 {
                            blend(&mut px[(3 + dy).min(h - 1) * w + x], amber, 0.78);
                            blend(&mut px[h.saturating_sub(6 - dy) * w + x], amber, 0.78);
                        }
                    }
                }
            },
            Ceiling::DoubleGable { slope_run, .. } => {
                // Amber eave frame on all four outer walls.
                for x in 0..w {
                    for dy in 0..3 {
                        blend(&mut px[(3 + dy).min(h - 1) * w + x], amber, 0.75);
                        blend(&mut px[h.saturating_sub(6 - dy) * w + x], amber, 0.75);
                    }
                }
                for y in 0..h {
                    for dx in 0..3 {
                        blend(&mut px[y * w + (2 + dx).min(w - 1)], amber, 0.75);
                        blend(&mut px[y * w + w.saturating_sub(5 - dx)], amber, 0.75);
                    }
                }
                // Dashed central flat roof deck + 4 diagonal hip ridges.
                let run = slope_run.min(0.5 * r.width.min(r.length));
                let x0 = ((run / r.width) * w as f64).round() as usize;
                let x1 = (((r.width - run) / r.width) * w as f64).round() as usize;
                let y0 = ((run / r.length) * h as f64).round() as usize;
                let y1 = (((r.length - run) / r.length) * h as f64).round() as usize;
                let (x0, x1) = (x0.min(w - 1), x1.min(w - 1));
                let (y0, y1) = (y0.min(h - 1), y1.min(h - 1));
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
                draw_diag(px, 0, 0, x0, y0);
                draw_diag(px, w - 1, 0, x1, y0);
                draw_diag(px, 0, h - 1, x0, y1);
                draw_diag(px, w - 1, h - 1, x1, y1);
            }
        }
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
    let void_bg = if dark { (22u8, 25u8, 30u8) } else { (248u8, 250u8, 252u8) };
    // A bay window: the box beside it is outside the room.
    if room.bay.is_some() {
        for y in 0..h {
            for x in 0..w {
                let (mx, my) = ((x as f64 + 0.5) / w as f64 * room.width, (y as f64 + 0.5) / h as f64 * room.length);
                if !room.contains_xy(mx, my) {
                    px[y * w + x] = Rgba8Pixel { r: void_bg.0, g: void_bg.1, b: void_bg.2, a: 255 };
                }
            }
        }
    }
    // Non-rectangular (L-shape / U-shape) cutout void + architectural inner walls.
    if let Some([cx0, cy0, cx1, cy1]) = room.cutout_rect() {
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
    Image::from_rgba8(buf)
}
