//! Polygon point/rectangle clamping, largest inscribed rectangle, and exact ceiling volume/area
//! integration over polygonal footprints (Flat, Slanted, Gable, and 4-way Attic ceilings).

use super::polygon::{intersect_lines, point_in_tri_cw};
use super::{RoomDims, RoomPlane, RoomPolygon};

impl RoomPolygon {
    /// True if the axis-aligned rectangle `[x, x + w] × [y, y + d]` lies entirely inside the polygon.
    pub fn contains_rect(&self, x: f64, y: f64, w: f64, d: f64) -> bool {
        let (x1, y1) = (x + w, y + d);
        let corners = [[x, y], [x1, y], [x1, y1], [x, y1]];
        if !corners.iter().all(|&c| self.contains_xy(c[0], c[1])) {
            return false;
        }
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            if self.segment_blocked_2d(a[0], a[1], b[0], b[1]) {
                return false;
            }
        }
        !self.as_slice().iter().any(|&[px, py]| px > x + 1e-6 && px < x1 - 1e-6 && py > y + 1e-6 && py < y1 - 1e-6)
    }

    /// True if the oriented convex quad with ordered corners lies entirely inside the polygon.
    pub fn contains_quad(&self, corners: &[[f64; 2]; 4]) -> bool {
        if !corners.iter().all(|&c| self.contains_xy(c[0], c[1])) {
            return false;
        }
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            if self.segment_blocked_2d(a[0], a[1], b[0], b[1]) {
                return false;
            }
        }
        // Reject non-convex rooms whose reflex vertex pokes strictly inside the quad.
        !self.as_slice().iter().any(|&v| point_strictly_in_quad(v, corners))
    }

    /// Deep interior anchor point guaranteed to lie inside the polygon.
    pub fn interior_anchor(&self) -> [f64; 2] {
        let c = self.centroid();
        if self.contains_xy(c[0], c[1]) {
            return c;
        }
        let pts = self.as_slice();
        let mut best = pts.first().copied().unwrap_or([0.0, 0.0]);
        let mut best_d = -1.0_f64;
        for [ia, ib, ic] in self.triangulate() {
            let p = [(pts[ia][0] + pts[ib][0] + pts[ic][0]) / 3.0, (pts[ia][1] + pts[ib][1] + pts[ic][1]) / 3.0];
            let d = self.boundary_dist(p[0], p[1]);
            if d > best_d {
                best_d = d;
                best = p;
            }
        }
        best
    }

    /// Clamp a 2D point `(x, y)` inside the polygon at least `margin` from every wall.
    pub fn clamp_point(&self, x: f64, y: f64, margin: f64) -> (f64, f64) {
        let fallback = self.interior_anchor();
        let (px, py) = if x.is_finite() && y.is_finite() { (x, y) } else { (fallback[0], fallback[1]) };
        let margin = margin.max(0.0);
        if self.contains_xy(px, py) && self.boundary_dist(px, py) >= margin - 1e-9 {
            return (px, py);
        }
        let pts = self.as_slice();
        let n = pts.len();
        let mut best_ok: Option<(f64, [f64; 2])> = None;
        let mut best_deep: Option<(f64, f64, [f64; 2])> = None;
        let mut consider = |c: [f64; 2]| {
            if !c[0].is_finite() || !c[1].is_finite() || !self.contains_xy(c[0], c[1]) {
                return;
            }
            let dist_wall = self.boundary_dist(c[0], c[1]);
            let d2 = (c[0] - px).powi(2) + (c[1] - py).powi(2);
            if dist_wall >= margin - 1e-6 {
                if best_ok.is_none_or(|(bd2, _)| d2 < bd2) {
                    best_ok = Some((d2, c));
                }
            } else if best_deep
                .is_none_or(|(bw, bd2, _)| dist_wall > bw + 1e-6 || ((dist_wall - bw).abs() <= 1e-6 && d2 < bd2))
            {
                best_deep = Some((dist_wall, d2, c));
            }
        };

        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len < 1e-9 {
                continue;
            }
            let (nx, ny) = (-dy / len, dx / len);
            let t = (((px - a[0]) * dx + (py - a[1]) * dy) / (len * len)).clamp(0.0, 1.0);
            consider([a[0] + t * dx + nx * (margin + 1e-5), a[1] + t * dy + ny * (margin + 1e-5)]);
            let c = pts[(i + 2) % n];
            let (dx2, dy2) = (c[0] - b[0], c[1] - b[1]);
            let len2 = dx2.hypot(dy2);
            if len2 >= 1e-9 {
                let (nx2, ny2) = (-dy2 / len2, dx2 / len2);
                let p1 = [a[0] + nx * (margin + 1e-5), a[1] + ny * (margin + 1e-5)];
                let p2 = [b[0] + nx2 * (margin + 1e-5), b[1] + ny2 * (margin + 1e-5)];
                if let Some(hit) = intersect_lines(p1, [dx, dy], p2, [dx2, dy2]) {
                    consider(hit);
                }
            }
        }

        consider(fallback);
        for [ia, ib, ic] in self.triangulate() {
            let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
            let tc = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
            consider(tc);
            let q = closest_point_on_tri([px, py], a, b, c);
            for s in [0.05, 0.15, 0.35, 0.65] {
                consider([q[0] + s * (tc[0] - q[0]), q[1] + s * (tc[1] - q[1])]);
            }
        }

        if let Some((_, mut cur)) = best_ok {
            let mut step = (margin * 0.5).max(0.05);
            for _ in 0..10 {
                let mut moved = false;
                for [ox, oy] in [
                    [1.0, 0.0],
                    [-1.0, 0.0],
                    [0.0, 1.0],
                    [0.0, -1.0],
                    [0.707, 0.707],
                    [-0.707, 0.707],
                    [0.707, -0.707],
                    [-0.707, -0.707],
                ] {
                    let cand = [cur[0] + ox * step, cur[1] + oy * step];
                    let d2 = (cand[0] - px).powi(2) + (cand[1] - py).powi(2);
                    if d2 < (cur[0] - px).powi(2) + (cur[1] - py).powi(2)
                        && self.contains_xy(cand[0], cand[1])
                        && self.boundary_dist(cand[0], cand[1]) >= margin - 1e-6
                    {
                        cur = cand;
                        moved = true;
                    }
                }
                if !moved {
                    step *= 0.5;
                }
            }
            return (cur[0], cur[1]);
        }
        best_deep.map_or((fallback[0], fallback[1]), |(_, _, p)| (p[0], p[1]))
    }

    /// Largest axis-aligned rectangle `[x0, y0, x1, y1]` completely inscribed in the polygon.
    pub fn main_rect(&self) -> [f64; 4] {
        let (bx0, by0, bx1, by1) = self.bounding_box();
        let (bw, bl) = ((bx1 - bx0).max(1e-3), (by1 - by0).max(1e-3));
        let mut xs = Vec::with_capacity(self.len() + 20);
        let mut ys = Vec::with_capacity(self.len() + 20);
        for &[x, y] in self.as_slice() {
            xs.push(x);
            ys.push(y);
        }
        let steps = 16usize;
        for k in 0..=steps {
            let f = k as f64 / steps as f64;
            xs.push(bx0 + f * bw);
            ys.push(by0 + f * bl);
        }
        xs.sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        let nx = xs.len().saturating_sub(1);
        let ny = ys.len().saturating_sub(1);
        if nx == 0 || ny == 0 {
            return [bx0, by0, bx1, by1];
        }
        let mut ok = vec![false; nx * ny];
        for j in 0..ny {
            for i in 0..nx {
                ok[j * nx + i] = self.contains_rect(xs[i], ys[j], xs[i + 1] - xs[i], ys[j + 1] - ys[j]);
            }
        }
        let mut heights = vec![0usize; nx];
        let mut best_area = -1.0_f64;
        let mut best = [bx0, by0, bx1, by1];
        for j in 0..ny {
            for i in 0..nx {
                heights[i] = if ok[j * nx + i] { heights[i] + 1 } else { 0 };
            }
            for i0 in 0..nx {
                if heights[i0] == 0 {
                    continue;
                }
                let mut min_h = heights[i0];
                for i1 in i0..nx {
                    min_h = min_h.min(heights[i1]);
                    if min_h == 0 {
                        break;
                    }
                    let (x0, x1) = (xs[i0], xs[i1 + 1]);
                    let (y0, y1) = (ys[j + 1 - min_h], ys[j + 1]);
                    let area = (x1 - x0) * (y1 - y0);
                    if area > best_area {
                        best_area = area;
                        best = [x0, y0, x1, y1];
                    }
                }
            }
        }
        best
    }

    /// Clamp an axis-aligned rectangle `(x, y, w, d)` inside the polygon with minimal movement.
    pub fn clamp_rect(&self, x: f64, y: f64, w: f64, d: f64) -> (f64, f64, f64, f64) {
        let w = if w.is_finite() { w.max(0.02) } else { 0.5 };
        let d = if d.is_finite() { d.max(0.02) } else { 0.5 };
        let fallback = self.interior_anchor();
        let x = if x.is_finite() { x } else { fallback[0] - 0.5 * w };
        let y = if y.is_finite() { y } else { fallback[1] - 0.5 * d };
        if self.contains_rect(x, y, w, d) {
            return (x, y, w, d);
        }
        let (target_cx, target_cy) = (x + 0.5 * w, y + 0.5 * d);
        let mut best: Option<(f64, f64, f64, f64, f64, f64)> = None;
        let mut try_rect = |rx: f64, ry: f64, rw: f64, rd: f64| {
            if !self.contains_rect(rx, ry, rw, rd) {
                return;
            }
            let shrink = (w - rw).max(0.0) + (d - rd).max(0.0);
            let d2 = (rx - x).powi(2) + (ry - y).powi(2);
            if best.is_none_or(|(bs, bd2, ..)| shrink < bs - 1e-6 || ((shrink - bs).abs() <= 1e-6 && d2 < bd2)) {
                best = Some((shrink, d2, rx, ry, rw, rd));
            }
        };

        let [mx0, my0, mx1, my1] = self.main_rect();
        {
            let cw = w.min((mx1 - mx0).max(0.05));
            let cd = d.min((my1 - my0).max(0.05));
            try_rect(x.clamp(mx0, (mx1 - cw).max(mx0)), y.clamp(my0, (my1 - cd).max(my0)), cw, cd);
        }
        let pts = self.as_slice();
        let n = pts.len();
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len < 1e-9 {
                continue;
            }
            let (nx, ny) = (-dy / len, dx / len);
            let support = 0.5 * (w * nx.abs() + d * ny.abs()) + 1e-5;
            let t = (((target_cx - a[0]) * dx + (target_cy - a[1]) * dy) / (len * len)).clamp(0.0, 1.0);
            let cx = a[0] + t * dx + nx * support;
            let cy = a[1] + t * dy + ny * support;
            try_rect(cx - 0.5 * w, cy - 0.5 * d, w, d);
        }
        let (anchor_cx, anchor_cy) = (0.5 * (mx0 + mx1), 0.5 * (my0 + my1));
        if self.contains_rect(anchor_cx - 0.5 * w, anchor_cy - 0.5 * d, w, d) {
            let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
            for _ in 0..16 {
                let mid = 0.5 * (lo + hi);
                let rx = x + mid * (anchor_cx - 0.5 * w - x);
                let ry = y + mid * (anchor_cy - 0.5 * d - y);
                if self.contains_rect(rx, ry, w, d) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            try_rect(x + hi * (anchor_cx - 0.5 * w - x), y + hi * (anchor_cy - 0.5 * d - y), w, d);
        }
        if let Some((shrink, _, mut rx, mut ry, rw, rd)) = best {
            if shrink < 1e-6 {
                let mut step = 0.08_f64;
                for _ in 0..8 {
                    let mut improved = false;
                    for [ox, oy] in [
                        [1.0, 0.0],
                        [-1.0, 0.0],
                        [0.0, 1.0],
                        [0.0, -1.0],
                        [0.707, 0.707],
                        [-0.707, 0.707],
                        [0.707, -0.707],
                        [-0.707, -0.707],
                    ] {
                        let nx = rx + ox * step;
                        let ny = ry + oy * step;
                        if (nx - x).powi(2) + (ny - y).powi(2) < (rx - x).powi(2) + (ry - y).powi(2)
                            && self.contains_rect(nx, ny, rw, rd)
                        {
                            rx = nx;
                            ry = ny;
                            improved = true;
                        }
                    }
                    if !improved {
                        step *= 0.5;
                    }
                }
            }
            return (rx, ry, rw, rd);
        }
        (mx0, my0, w.min((mx1 - mx0).max(0.05)), d.min((my1 - my0).max(0.05)))
    }
}

/// Exact `(volume, ceiling_surface_area)` over `poly` under `room`'s ceiling planes, clipping each
/// floor triangle against every piecewise-linear ceiling facet (Flat, Slanted, Gable, DoubleGable).
pub(super) fn integrate_ceiling_over_polygon(room: &RoomDims, poly: &RoomPolygon) -> (f64, f64) {
    if room.is_flat() {
        let area = poly.area();
        return (area * room.height, area);
    }
    let pts = poly.as_slice();
    let tris = poly.triangulate();
    let planes = room.ceiling_planes();
    if planes.is_empty() || tris.is_empty() {
        let area = poly.area();
        return (area * room.height, area);
    }
    let underside =
        |p: &RoomPlane, q: [f64; 2]| -> f64 { -(p.normal[0] * q[0] + p.normal[1] * q[1] + p.offset) / p.normal[2] };
    let mut vol = 0.0;
    let mut surf = 0.0;
    for [ia, ib, ic] in tris {
        let base = vec![pts[ia], pts[ib], pts[ic]];
        for (i, p) in planes.iter().enumerate() {
            let mut piece = base.clone();
            for (j, other) in planes.iter().enumerate() {
                if i == j {
                    continue;
                }
                if (p.normal[0] - other.normal[0]).abs() < 1e-9
                    && (p.normal[1] - other.normal[1]).abs() < 1e-9
                    && (p.normal[2] - other.normal[2]).abs() < 1e-9
                    && (p.offset - other.offset).abs() < 1e-9
                {
                    if j < i {
                        piece.clear();
                        break;
                    }
                    continue;
                }
                piece = clip_poly_halfspace(&piece, |q| underside(other, q) - underside(p, q));
                if piece.len() < 3 {
                    break;
                }
            }
            if piece.len() < 3 {
                continue;
            }
            let sec = 1.0 / p.normal[2].abs().max(1e-6);
            let p0 = piece[0];
            let h0 = underside(p, p0).max(0.0);
            for k in 1..(piece.len() - 1) {
                let (p1, p2) = (piece[k], piece[k + 1]);
                let a = 0.5 * ((p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0])).abs();
                if a < 1e-12 {
                    continue;
                }
                let h1 = underside(p, p1).max(0.0);
                let h2 = underside(p, p2).max(0.0);
                vol += a * (h0 + h1 + h2) / 3.0;
                surf += a * sec;
            }
        }
    }
    (vol.max(0.0), surf.max(0.0))
}

fn clip_poly_halfspace(poly: &[[f64; 2]], f: impl Fn([f64; 2]) -> f64) -> Vec<[f64; 2]> {
    let n = poly.len();
    let mut out = Vec::with_capacity(n + 1);
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let (da, db) = (f(a), f(b));
        if da >= -1e-10 {
            out.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let denom = da - db;
            if denom.abs() > 1e-12 {
                let t = (da / denom).clamp(0.0, 1.0);
                out.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
            }
        }
    }
    out
}

fn point_strictly_in_quad(p: [f64; 2], q: &[[f64; 2]; 4]) -> bool {
    let mut pos = false;
    let mut neg = false;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if cross.abs() <= 1e-7 {
            return false;
        }
        if cross > 0.0 {
            pos = true;
        } else {
            neg = true;
        }
        if pos && neg {
            return false;
        }
    }
    true
}

fn closest_point_on_tri(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> [f64; 2] {
    if point_in_tri_cw(p, a, b, c) {
        return p;
    }
    let proj = |u: [f64; 2], v: [f64; 2]| {
        let (dx, dy) = (v[0] - u[0], v[1] - u[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 1e-18 { (((p[0] - u[0]) * dx + (p[1] - u[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        [u[0] + t * dx, u[1] + t * dy]
    };
    [proj(a, b), proj(b, c), proj(c, a)]
        .into_iter()
        .min_by(|q1, q2| {
            let d1 = (q1[0] - p[0]).powi(2) + (q1[1] - p[1]).powi(2);
            let d2 = (q2[0] - p[0]).powi(2) + (q2[1] - p[1]).powi(2);
            d1.total_cmp(&d2)
        })
        .unwrap_or(a)
}
