//! Exact room volume, ceiling surface area, and wall area integration.

use super::polygon_clamp::integrate_ceiling_over_polygon;
use super::{signed_area2, Ceiling, Footprint, RidgeAxis, RoomDims, SlopeWall, WallSegment};

impl RoomDims {
    /// Integrate `(volume, ceiling_surface_area)` over an axis-aligned rectangle `[x0, y0, x1, y1]`
    /// to high accuracy, respecting all ceiling crease lines.
    pub(super) fn integrate_ceiling_over_rect(&self, rect: [f64; 4]) -> (f64, f64) {
        let r = self.normalized();
        let [x0, y0, x1, y1] = rect;
        if x1 <= x0 + 1e-12 || y1 <= y0 + 1e-12 {
            return (0.0, 0.0);
        }
        let area = (x1 - x0) * (y1 - y0);
        match r.ceiling {
            Ceiling::Flat => (area * r.height, area),
            Ceiling::Slanted { .. } => {
                let h_mid = r.ceiling_height_at(0.5 * (x0 + x1), 0.5 * (y0 + y1));
                let (hx, hy) = r.ceiling_gradient_at(0.5 * (x0 + x1), 0.5 * (y0 + y1));
                (area * h_mid, area * (1.0 + hx * hx + hy * hy).sqrt())
            }
            Ceiling::Gable { ridge, .. } => {
                // Split along the centre ridge if it crosses this rectangle.
                let mut vol = 0.0;
                let mut surf = 0.0;
                let pieces: Vec<[f64; 4]> = match ridge {
                    RidgeAxis::FrontToBack => {
                        let xm = 0.5 * r.width;
                        if x0 < xm && xm < x1 {
                            vec![[x0, y0, xm, y1], [xm, y0, x1, y1]]
                        } else {
                            vec![rect]
                        }
                    }
                    RidgeAxis::LeftToRight => {
                        let ym = 0.5 * r.length;
                        if y0 < ym && ym < y1 {
                            vec![[x0, y0, x1, ym], [x0, ym, x1, y1]]
                        } else {
                            vec![rect]
                        }
                    }
                };
                for [ax, ay, bx, by] in pieces {
                    let a = (bx - ax) * (by - ay);
                    let mx = 0.5 * (ax + bx);
                    let my = 0.5 * (ay + by);
                    let h_mid = r.ceiling_height_at(mx, my);
                    let (hx, hy) = r.ceiling_gradient_at(mx, my);
                    vol += a * h_mid;
                    surf += a * (1.0 + hx * hx + hy * hy).sqrt();
                }
                (vol, surf)
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                // Exact closed form when rect is the full box; composite split + Gauss for sub-rects.
                if x0.abs() < 1e-9 && y0.abs() < 1e-9 && (x1 - r.width).abs() < 1e-9 && (y1 - r.length).abs() < 1e-9 {
                    let (w, l) = (r.width, r.length);
                    let reff = slope_run.min(0.5 * w.min(l));
                    let dh = flat_height - r.height;
                    let s = if slope_run > 1e-6 { dh / slope_run } else { 0.0 };
                    let h_top = r.height + s * reff;
                    let vol =
                        w * l * r.height + (h_top - r.height) * (w * l - reff * (w + l) + (4.0 / 3.0) * reff * reff);
                    let flat_a = (w - 2.0 * reff).max(0.0) * (l - 2.0 * reff).max(0.0);
                    let sloped_proj = (w * l - flat_a).max(0.0);
                    let surf = flat_a + sloped_proj * (1.0 + s * s).sqrt();
                    return (vol, surf);
                }
                // General sub-rectangle (for L/U cutouts): split along axis-aligned seams
                // (`slope_run`, mid-lines, `dim - slope_run`) so each sub-cell sits inside a
                // single quadrant and on one side of `slope_run`, then integrate exactly in closed
                // form (handling the 45° hip crease `min(u, v)` analytically via its antiderivative).
                let reff = slope_run.min(0.5 * r.width.min(r.length));
                let dh = flat_height - r.height;
                let s = if slope_run > 1e-6 { dh / slope_run } else { 0.0 };
                let sec = (1.0 + s * s).sqrt();
                let mut xs = vec![x0, x1];
                let mut ys = vec![y0, y1];
                for cx in [reff, 0.5 * r.width, r.width - reff] {
                    if cx > x0 + 1e-9 && cx < x1 - 1e-9 {
                        xs.push(cx);
                    }
                }
                for cy in [reff, 0.5 * r.length, r.length - reff] {
                    if cy > y0 + 1e-9 && cy < y1 - 1e-9 {
                        ys.push(cy);
                    }
                }
                xs.sort_by(f64::total_cmp);
                ys.sort_by(f64::total_cmp);
                // Exact antiderivative F(u, v) = ∫₀ᵘ ∫₀ᵛ min(a, b) db da = m²(3M − m)/6.
                let f_min = |u: f64, v: f64| -> f64 {
                    let m = u.min(v);
                    let big = u.max(v);
                    m * m * (3.0 * big - m) / 6.0
                };
                let mut vol = 0.0;
                let mut surf = 0.0;
                for wx in xs.windows(2) {
                    let dx = wx[1] - wx[0];
                    if dx < 1e-12 {
                        continue;
                    }
                    let mid_x = 0.5 * (wx[0] + wx[1]);
                    let (u0, u1) =
                        if mid_x <= 0.5 * r.width { (wx[0], wx[1]) } else { (r.width - wx[1], r.width - wx[0]) };
                    for wy in ys.windows(2) {
                        let dy = wy[1] - wy[0];
                        if dy < 1e-12 {
                            continue;
                        }
                        let mid_y = 0.5 * (wy[0] + wy[1]);
                        let (v0, v1) =
                            if mid_y <= 0.5 * r.length { (wy[0], wy[1]) } else { (r.length - wy[1], r.length - wy[0]) };
                        let cell_a = dx * dy;
                        let in_u = u1 <= reff + 1e-9;
                        let in_v = v1 <= reff + 1e-9;
                        if !in_u && !in_v {
                            // Central flat deck: h = r.height + s * reff.
                            vol += cell_a * (r.height + s * reff);
                            surf += cell_a;
                        } else if in_u && !in_v {
                            // Pure x-slope strip: h = r.height + s * u.
                            vol += cell_a * (r.height + s * 0.5 * (u0 + u1));
                            surf += cell_a * sec;
                        } else if !in_u && in_v {
                            // Pure y-slope strip: h = r.height + s * v.
                            vol += cell_a * (r.height + s * 0.5 * (v0 + v1));
                            surf += cell_a * sec;
                        } else {
                            // Corner hip region: h = r.height + s * min(u, v).
                            let int_min = f_min(u1, v1) - f_min(u0, v1) - f_min(u1, v0) + f_min(u0, v0);
                            vol += cell_a * r.height + s * int_min;
                            surf += cell_a * sec;
                        }
                    }
                }
                (vol, surf)
            }
        }
    }

    /// Area of the ceiling over the rectangle `(x0, y0)`–`(x1, y1)` of the plan (sloped surface
    /// area), m². The rectangle is taken to lie inside the room; a bay's ceiling is flat.
    pub fn ceiling_area_over_rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        let plan = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
        if let Some(s) = self.bay_split() {
            let [ox, oy] = s.origin;
            let (ax, ay) = ((x0 - ox).max(0.0), (y0 - oy).max(0.0));
            let (bx, by) = ((x1 - ox).min(s.main.width), (y1 - oy).min(s.main.length));
            let in_main = (bx - ax).max(0.0) * (by - ay).max(0.0);
            return plan - in_main + s.main.integrate_ceiling_over_rect([ax, ay, bx, by]).1;
        }
        self.integrate_ceiling_over_rect([x0, y0, x1, y1]).1
    }

    /// Area of the ceiling (sloped surface area, not projected floor area), m². With bay(s) it
    /// includes each bay's flat ceiling and vertical header face above its opening.
    pub fn ceiling_area(&self) -> f64 {
        if let Footprint::Polygon(poly) = &self.footprint {
            let r = self.normalized();
            if let Footprint::Polygon(np) = &r.footprint {
                return integrate_ceiling_over_polygon(&r, np).1;
            }
            return integrate_ceiling_over_polygon(self, poly).1;
        }
        if let Some(p) = self.bay_parts() {
            let s = p.split;
            let mut area = s.main.ceiling_area();
            for w in SlopeWall::ALL {
                if let (Some(q), Some(b)) = (p.outlines[w.index()], s.bays[w.index()]) {
                    area += 0.5 * signed_area2(&q).abs() + Self::one_bay_header_area(&s.main, s.origin, &b);
                }
            }
            return area;
        }
        let r = self.normalized();
        let (_, full_surf) = r.integrate_ceiling_over_rect([0.0, 0.0, r.width, r.length]);
        let cut_surf: f64 = r.cutout_rects().into_iter().map(|c| r.integrate_ceiling_over_rect(c).1).sum();
        (full_surf - cut_surf).max(0.0)
    }

    /// Exact area of one vertical wall segment under the room's ceiling, m².
    pub fn wall_segment_area(&self, seg: WallSegment) -> f64 {
        if let Some(s) = self.bay_split() {
            if seg.bay {
                let (mx, my) = (0.5 * (seg.x0 + seg.x1), 0.5 * (seg.y0 + seg.y1));
                let h = s.bay_at(mx, my).map_or_else(|| s.height_at(mx, my), |b| b.height);
                return seg.len() * h;
            }
            let [ox, oy] = s.origin;
            let main_seg = WallSegment { x0: seg.x0 - ox, y0: seg.y0 - oy, x1: seg.x1 - ox, y1: seg.y1 - oy, ..seg };
            return s.main.wall_segment_area(main_seg);
        }
        let r = self.normalized();
        let len = seg.len();
        if len < 1e-9 {
            return 0.0;
        }
        // Collect parameter breakpoints t ∈ [0, 1] where ceiling creases intersect this segment.
        let mut ts = vec![0.0_f64, 1.0_f64];
        let mut push_t = |t: f64| {
            if t > 1e-6 && t < 1.0 - 1e-6 {
                ts.push(t);
            }
        };
        let (dx, dy) = (seg.x1 - seg.x0, seg.y1 - seg.y0);
        match r.ceiling {
            Ceiling::Flat | Ceiling::Slanted { .. } => {}
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack if dx.abs() > 1e-9 => push_t((0.5 * r.width - seg.x0) / dx),
                RidgeAxis::LeftToRight if dy.abs() > 1e-9 => push_t((0.5 * r.length - seg.y0) / dy),
                _ => {}
            },
            Ceiling::DoubleGable { slope_run, .. } if dx.abs() > 1e-9 && dy.abs() > 1e-9 => {
                // A segment at an angle to the walls: where it crosses each crease line.
                let (w, l) = (r.width, r.length);
                for cx in [slope_run, 0.5 * w, w - slope_run] {
                    push_t((cx - seg.x0) / dx);
                }
                for cy in [slope_run, 0.5 * l, l - slope_run] {
                    push_t((cy - seg.y0) / dy);
                }
                // The hip creases x = y, w - x = y, x = l - y and w - x = l - y.
                if (dx - dy).abs() > 1e-12 {
                    push_t((seg.y0 - seg.x0) / (dx - dy));
                    push_t((w - l - seg.x0 + seg.y0) / (dx - dy));
                }
                if (dx + dy).abs() > 1e-12 {
                    push_t((w - seg.x0 - seg.y0) / (dx + dy));
                    push_t((l - seg.x0 - seg.y0) / (dx + dy));
                }
            }
            Ceiling::DoubleGable { slope_run, .. } => {
                if dx.abs() > 1e-9 {
                    for cx in [
                        slope_run,
                        0.5 * r.width,
                        r.width - slope_run,
                        seg.y0,
                        r.length - seg.y0,
                        r.width - seg.y0,
                        r.width - (r.length - seg.y0),
                    ] {
                        push_t((cx - seg.x0) / dx);
                    }
                }
                if dy.abs() > 1e-9 {
                    for cy in [
                        slope_run,
                        0.5 * r.length,
                        r.length - slope_run,
                        seg.x0,
                        r.width - seg.x0,
                        r.length - seg.x0,
                        r.length - (r.width - seg.x0),
                    ] {
                        push_t((cy - seg.y0) / dy);
                    }
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        let mut area = 0.0;
        for w in ts.windows(2) {
            let dt = w[1] - w[0];
            if dt < 1e-9 {
                continue;
            }
            let h0 = r.ceiling_height_at(seg.x0 + w[0] * dx, seg.y0 + w[0] * dy);
            let h1 = r.ceiling_height_at(seg.x0 + w[1] * dx, seg.y0 + w[1] * dy);
            area += 0.5 * (h0 + h1) * dt * len;
        }
        area
    }

    /// Total area of all vertical walls, m².
    pub fn wall_area_total(&self) -> f64 {
        self.wall_segments().into_iter().map(|s| self.wall_segment_area(s)).sum()
    }

    pub fn volume(&self) -> f64 {
        if let Footprint::Polygon(poly) = &self.footprint {
            let r = self.normalized();
            if let Footprint::Polygon(np) = &r.footprint {
                return integrate_ceiling_over_polygon(&r, np).0;
            }
            return integrate_ceiling_over_polygon(self, poly).0;
        }
        if let Some(p) = self.bay_parts() {
            let s = p.split;
            let mut vol = s.main.volume();
            for w in SlopeWall::ALL {
                if let (Some(q), Some(b)) = (p.outlines[w.index()], s.bays[w.index()]) {
                    vol += b.height * 0.5 * signed_area2(&q).abs();
                }
            }
            return vol;
        }
        let r = self.normalized();
        let (full_vol, _) = r.integrate_ceiling_over_rect([0.0, 0.0, r.width, r.length]);
        let cut_vol: f64 = r.cutout_rects().into_iter().map(|c| r.integrate_ceiling_over_rect(c).0).sum();
        (full_vol - cut_vol).max(0.0)
    }

    pub fn surface(&self) -> f64 {
        self.floor_area() + self.ceiling_area() + self.wall_area_total()
    }
}
