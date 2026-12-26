//! Interactive wall-editor operations on [`RoomPolygon`] and [`RoomDims`]:
//! corner cuts (45° chamfers), wall splitting, vertex dragging with 45°/90° angle snapping,
//! parallel wall sliding, exact length/angle edits, and starter polygon presets.

use super::polygon::{intersect_lines, MAX_POLY_VERTS, MIN_POLY_EDGE_M};
use super::{CutoutCorner, Footprint, RoomDims, RoomPolygon};

/// Result of smart vertex snapping while dragging a corner in the Wall Editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexSnap {
    pub x: f64,
    pub y: f64,
    /// Optional alignment guide line `(x1, y1, x2, y2)` in metres (e.g. horizontal/vertical/45° lock).
    pub guide: Option<[f64; 4]>,
    /// Snapped angle in degrees (`0`, `45`, `90`, `135`), if angle-snapped.
    pub snapped_deg: Option<f64>,
}

impl RoomPolygon {
    /// Interior angle at vertex `idx`, degrees (`0..360`; `90` for square corner, `135` for 45° cut, `270` for reflex).
    pub fn vertex_angle_deg(&self, idx: usize) -> f64 {
        let pts = self.as_slice();
        let n = pts.len();
        if idx >= n || n < 3 {
            return 90.0;
        }
        let prev = pts[(idx + n - 1) % n];
        let cur = pts[idx];
        let next = pts[(idx + 1) % n];
        let u = [prev[0] - cur[0], prev[1] - cur[1]];
        let v = [next[0] - cur[0], next[1] - cur[1]];
        // In CW screen coords, the interior lies from `v` clockwise to `u` (atan2(-cross, dot)).
        let dot = u[0] * v[0] + u[1] * v[1];
        let cross = u[0] * v[1] - u[1] * v[0];
        let ang = (-cross).atan2(dot).to_degrees();
        let norm = if ang <= 0.0 { ang + 360.0 } else { ang };
        norm.clamp(0.0, 360.0)
    }

    /// Wall segment length at `edge_idx`, m.
    pub fn edge_len(&self, edge_idx: usize) -> f64 {
        let pts = self.as_slice();
        let n = pts.len();
        if edge_idx >= n || n < 2 {
            return 0.0;
        }
        let a = pts[edge_idx];
        let b = pts[(edge_idx + 1) % n];
        (b[0] - a[0]).hypot(b[1] - a[1])
    }

    /// Wall orientation angle in degrees (`0°` horizontal, `45°` diagonal, `90°` vertical, `135°` other diagonal).
    pub fn edge_angle_deg(&self, edge_idx: usize) -> f64 {
        let pts = self.as_slice();
        let n = pts.len();
        if edge_idx >= n || n < 2 {
            return 0.0;
        }
        let a = pts[edge_idx];
        let b = pts[(edge_idx + 1) % n];
        let deg = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees().rem_euclid(180.0);
        if (deg - 180.0).abs() < 1e-6 {
            0.0
        } else {
            deg
        }
    }

    /// Chamfer corner vertex `vert_idx` by `leg_m` along both adjacent edges (exact 45° cut on a 90° corner).
    pub fn cut_corner(&self, vert_idx: usize, leg_m: f64) -> Option<Self> {
        let pts = self.as_slice();
        let n = pts.len();
        if vert_idx >= n || n + 1 > MAX_POLY_VERTS || !leg_m.is_finite() || leg_m < MIN_POLY_EDGE_M {
            return None;
        }
        let prev = pts[(vert_idx + n - 1) % n];
        let cur = pts[vert_idx];
        let next = pts[(vert_idx + 1) % n];
        let lp = (prev[0] - cur[0]).hypot(prev[1] - cur[1]);
        let ln = (next[0] - cur[0]).hypot(next[1] - cur[1]);
        let d = leg_m.min(0.45 * lp).min(0.45 * ln);
        if d < MIN_POLY_EDGE_M {
            return None;
        }
        let p_in = [cur[0] + (prev[0] - cur[0]) * (d / lp), cur[1] + (prev[1] - cur[1]) * (d / lp)];
        let p_out = [cur[0] + (next[0] - cur[0]) * (d / ln), cur[1] + (next[1] - cur[1]) * (d / ln)];
        let mut next_pts = Vec::with_capacity(n + 1);
        for (i, &p) in pts.iter().enumerate() {
            if i == vert_idx {
                next_pts.push(p_in);
                next_pts.push(p_out);
            } else {
                next_pts.push(p);
            }
        }
        let out = Self::from_slice(&next_pts)?;
        out.is_simple().then_some(out)
    }

    /// Insert a new corner vertex at the midpoint of wall `edge_idx`.
    pub fn split_edge(&self, edge_idx: usize) -> Option<Self> {
        let pts = self.as_slice();
        let n = pts.len();
        if edge_idx >= n || n + 1 > MAX_POLY_VERTS {
            return None;
        }
        let a = pts[edge_idx];
        let b = pts[(edge_idx + 1) % n];
        if (b[0] - a[0]).hypot(b[1] - a[1]) < 2.0 * MIN_POLY_EDGE_M {
            return None;
        }
        let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
        let mut next_pts = Vec::with_capacity(n + 1);
        for (i, &p) in pts.iter().enumerate() {
            next_pts.push(p);
            if i == edge_idx {
                next_pts.push(mid);
            }
        }
        let out = Self::from_slice(&next_pts)?;
        out.is_simple().then_some(out)
    }

    /// Delete corner vertex `vert_idx` (when at least 4 vertices remain and the room stays simple).
    pub fn delete_vertex(&self, vert_idx: usize) -> Option<Self> {
        let pts = self.as_slice();
        let n = pts.len();
        if n <= 3 || vert_idx >= n {
            return None;
        }
        let mut next_pts = Vec::with_capacity(n - 1);
        for (i, &p) in pts.iter().enumerate() {
            if i != vert_idx {
                next_pts.push(p);
            }
        }
        let out = Self::from_slice(&next_pts)?;
        out.is_simple().then_some(out)
    }

    /// Move corner vertex `vert_idx` to `(nx, ny)`, validating non-self-intersection.
    pub fn move_vertex(&self, vert_idx: usize, nx: f64, ny: f64) -> Option<Self> {
        let n = self.len();
        if vert_idx >= n || !nx.is_finite() || !ny.is_finite() {
            return None;
        }
        let mut out = *self;
        out.verts[vert_idx] = [nx, ny];
        out.is_simple().then_some(out)
    }

    /// Snap a dragged corner `(raw_x, raw_y)` to 5 cm / 1 in grid, horizontal/vertical alignment
    /// with other vertices, and 45°/90° wall angles from adjacent corners.
    pub fn snap_vertex(&self, vert_idx: usize, raw_x: f64, raw_y: f64, grid_step: f64, angle_snap: bool) -> VertexSnap {
        let pts = self.as_slice();
        let n = pts.len();
        let step = grid_step.max(0.01);
        let round_grid = |v: f64| (v / step).round() * step;
        let mut x = round_grid(raw_x);
        let mut y = round_grid(raw_y);
        if vert_idx >= n || n < 3 {
            return VertexSnap { x, y, guide: None, snapped_deg: None };
        }
        let prev = pts[(vert_idx + n - 1) % n];
        let next = pts[(vert_idx + 1) % n];
        let align_tol = (2.5 * step).max(0.11);
        let mut guide = None;
        let mut snapped_deg = None;

        if angle_snap {
            // 1. Try dual 45°/90° ray intersections from BOTH `prev` and `next` (perfect 45° corners!).
            let dirs: [[f64; 2]; 4] = [
                [1.0, 0.0],
                [std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2],
                [0.0, 1.0],
                [-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2],
            ];
            let degs = [0.0, 45.0, 90.0, 135.0];
            let mut best_dual: Option<(f64, [f64; 2], f64, [f64; 4])> = None;
            for (i1, &d1) in dirs.iter().enumerate() {
                for &d2 in &dirs {
                    if let Some(hit) = intersect_lines(prev, d1, next, d2) {
                        let dist = (hit[0] - raw_x).hypot(hit[1] - raw_y);
                        if dist <= align_tol * 1.15 && best_dual.is_none_or(|(bd, ..)| dist < bd) {
                            best_dual = Some((dist, hit, degs[i1], [prev[0], prev[1], hit[0], hit[1]]));
                        }
                    }
                }
            }
            if let Some((_, hit, deg, g)) = best_dual {
                return VertexSnap { x: hit[0], y: hit[1], guide: Some(g), snapped_deg: Some(deg) };
            }

            // 2. Single-ray 45°/90° projection from `prev` or `next`.
            let mut best_ray: Option<(f64, [f64; 2], f64, [f64; 4])> = None;
            for anchor in [prev, next] {
                let (vx, vy) = (raw_x - anchor[0], raw_y - anchor[1]);
                let r = vx.hypot(vy);
                if r < 0.08 {
                    continue;
                }
                for (di, &d) in dirs.iter().enumerate() {
                    let proj = vx * d[0] + vy * d[1];
                    let cand = [anchor[0] + proj * d[0], anchor[1] + proj * d[1]];
                    let perp = (cand[0] - raw_x).hypot(cand[1] - raw_y);
                    if perp <= align_tol && best_ray.is_none_or(|(bd, ..)| perp < bd) {
                        // Snap length along ray to grid step while keeping exact angle.
                        let proj_q = (proj / step).round() * step;
                        let q = [anchor[0] + proj_q * d[0], anchor[1] + proj_q * d[1]];
                        best_ray = Some((perp, q, degs[di], [anchor[0], anchor[1], q[0], q[1]]));
                    }
                }
            }
            if let Some((_, q, deg, g)) = best_ray {
                x = q[0];
                y = q[1];
                guide = Some(g);
                snapped_deg = Some(deg);
            }
        }

        // 3. Soft X/Y alignment to any other corner if not already ray-snapped.
        if snapped_deg.is_none() {
            let mut best_dx = align_tol;
            let mut best_dy = align_tol;
            for (i, &p) in pts.iter().enumerate() {
                if i == vert_idx {
                    continue;
                }
                if (p[0] - raw_x).abs() < best_dx {
                    best_dx = (p[0] - raw_x).abs();
                    x = p[0];
                    guide = Some([p[0], p[1], x, y]);
                }
                if (p[1] - raw_y).abs() < best_dy {
                    best_dy = (p[1] - raw_y).abs();
                    y = p[1];
                    guide = Some([p[0], p[1], x, y]);
                }
            }
        }
        VertexSnap { x, y, guide, snapped_deg }
    }

    /// Slide wall segment `edge_idx` parallel along its **outward** normal by `delta_out` m
    /// (positive pushes the wall outward, negative pushes inward). Intersects smoothly with
    /// adjacent walls so 45° chamfers slide cleanly along their adjacent straight walls.
    pub fn move_edge(&self, edge_idx: usize, delta_out: f64) -> Option<Self> {
        let pts = self.as_slice();
        let n = pts.len();
        if edge_idx >= n || n < 3 || !delta_out.is_finite() {
            return None;
        }
        let i0 = edge_idx;
        let i1 = (edge_idx + 1) % n;
        let ip = (edge_idx + n - 1) % n;
        let inx = (edge_idx + 2) % n;
        let a = pts[i0];
        let b = pts[i1];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if len < 1e-9 {
            return None;
        }
        // Inward normal is `(-dy/len, dx/len)`; outward normal is `(dy/len, -dx/len)`.
        let (ox, oy) = (dy / len, -dx / len);
        let a_shift = [a[0] + ox * delta_out, a[1] + oy * delta_out];
        let b_shift = [b[0] + ox * delta_out, b[1] + oy * delta_out];

        let prev_dir = [a[0] - pts[ip][0], a[1] - pts[ip][1]];
        let next_dir = [pts[inx][0] - b[0], pts[inx][1] - b[1]];
        let new_a = intersect_lines(a_shift, [dx, dy], pts[ip], prev_dir).unwrap_or(a_shift);
        let new_b = intersect_lines(b_shift, [dx, dy], b, next_dir).unwrap_or(b_shift);

        let mut out = *self;
        out.verts[i0] = new_a;
        out.verts[i1] = new_b;
        out.is_simple().then_some(out)
    }

    /// Set wall segment `edge_idx` to an exact length `new_len` m by moving its end vertex `edge_idx + 1`
    /// along the wall's current direction.
    pub fn set_edge_length(&self, edge_idx: usize, new_len: f64) -> Option<Self> {
        let pts = self.as_slice();
        let n = pts.len();
        if edge_idx >= n || !new_len.is_finite() || new_len < MIN_POLY_EDGE_M || new_len > 15.0 {
            return None;
        }
        let a = pts[edge_idx];
        let b = pts[(edge_idx + 1) % n];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if len < 1e-9 {
            return None;
        }
        let target = [a[0] + dx * (new_len / len), a[1] + dy * (new_len / len)];
        self.move_vertex((edge_idx + 1) % n, target[0], target[1])
    }

    /// Rotate wall segment `edge_idx` around its start vertex `edge_idx` to `target_deg`
    /// (`0°` right, `45°` down-right, `90°` down, `135°` down-left; preserves sense along nearest direction).
    pub fn set_edge_angle(&self, edge_idx: usize, target_deg: f64) -> Option<Self> {
        let pts = self.as_slice();
        let n = pts.len();
        if edge_idx >= n || !target_deg.is_finite() {
            return None;
        }
        let a = pts[edge_idx];
        let b = pts[(edge_idx + 1) % n];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if len < MIN_POLY_EDGE_M {
            return None;
        }
        // Pick the closer of `target_deg` and `target_deg + 180°` so walls never flip backwards.
        let cur_rad = dy.atan2(dx);
        let r0 = target_deg.to_radians();
        let r1 = r0 + std::f64::consts::PI;
        let diff = |r: f64| {
            ((r - cur_rad + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI).abs()
        };
        let chosen = if diff(r0) <= diff(r1) { r0 } else { r1 };
        let target = [a[0] + len * chosen.cos(), a[1] + len * chosen.sin()];
        self.move_vertex((edge_idx + 1) % n, target[0], target[1])
    }

    /// Build a rectangular room `w × l` with optional 45° cut corners `[FL, FR, BL, BR]` (leg lengths, m).
    pub fn chamfer_rect(w: f64, l: f64, cuts: [f64; 4]) -> Option<Self> {
        let max_leg = 0.45 * w.min(l);
        let c = cuts.map(|v| if v.is_finite() && v >= MIN_POLY_EDGE_M { v.min(max_leg) } else { 0.0 });
        let mut pts = Vec::with_capacity(8);
        // Front-left corner `(0, 0)`
        if c[0] > 0.0 {
            pts.push([0.0, c[0]]);
            pts.push([c[0], 0.0]);
        } else {
            pts.push([0.0, 0.0]);
        }
        // Front-right corner `(w, 0)`
        if c[1] > 0.0 {
            pts.push([w - c[1], 0.0]);
            pts.push([w, c[1]]);
        } else {
            pts.push([w, 0.0]);
        }
        // Back-right corner `(w, l)`
        if c[3] > 0.0 {
            pts.push([w, l - c[3]]);
            pts.push([w - c[3], l]);
        } else {
            pts.push([w, l]);
        }
        // Back-left corner `(0, l)`
        if c[2] > 0.0 {
            pts.push([c[2], l]);
            pts.push([0.0, l - c[2]]);
        } else {
            pts.push([0.0, l]);
        }
        let poly = Self::from_slice(&pts)?;
        poly.is_simple().then_some(poly)
    }

    /// Build a splayed (trapezoidal) room with non-parallel side walls narrower at the front by `splay_m` per side.
    pub fn splayed_rect(w: f64, l: f64, splay_m: f64) -> Option<Self> {
        let s = splay_m.clamp(0.15, (0.30 * w).max(0.15));
        let pts = [[s, 0.0], [w - s, 0.0], [w, l], [0.0, l]];
        let poly = Self::from_slice(&pts)?;
        poly.is_simple().then_some(poly)
    }
}

impl RoomDims {
    /// Convert this room's current floor plan (Rect, L, U, multi-notch, bay, or Polygon) into an
    /// editable [`Footprint::Polygon`] room, keeping ceiling and dimensions intact.
    pub fn to_polygon(&self) -> Self {
        if matches!(self.footprint, Footprint::Polygon(_)) {
            return self.normalized();
        }
        let mut pts = self.floor_polygon();
        let mut poly = match RoomPolygon::from_slice(&pts) {
            Some(p) => p,
            None => return *self,
        };
        // Corner-offset bays allow 0.05 m end stubs (`BAY_END_GAP_M`), which are shorter than
        // `MIN_POLY_EDGE_M` (0.08 m). Gently nudge bay offsets/openings inward so the converted
        // polygon is always valid and editable in the Wall Editor.
        if !poly.is_simple() && !self.bays().is_empty() {
            let mut adj = *self;
            let mut bays = adj.all_bays();
            let min_stub = MIN_POLY_EDGE_M + 0.005;
            for b in bays.iter_mut().flatten() {
                let [along, _] = super::bay_xy(b.wall, adj.width, adj.length);
                let max_open = (along - 2.0 * min_stub).max(super::MIN_BAY_OPENING_M);
                b.opening = b.opening.min(max_open);
                b.front = b.front.min(b.opening);
                let max_off = (0.5 * (along - b.opening) - min_stub).max(0.0);
                b.offset = b.offset.clamp(-max_off, max_off);
            }
            adj = adj.with_bays(bays).normalized();
            pts = adj.floor_polygon();
            if let Some(fixed) = RoomPolygon::from_slice(&pts) {
                poly = fixed;
            }
        }
        let mut r = *self;
        r.footprint = Footprint::Polygon(poly);
        r.extra_notches = [None; 4];
        r.bay = None;
        r.extra_bays = [None; 4];
        r.normalized()
    }

    /// Replace the room's floor plan with `poly` and return `(updated_room, shift_dx, shift_dy)`
    /// so callers can shift furniture/speakers when the polygon's left/front bounding edge moves.
    pub fn with_polygon_shifted(&self, poly: RoomPolygon) -> Option<(Self, f64, f64)> {
        let (norm_poly, dx, dy, w, l) = poly.normalized_with_shift()?;
        if !norm_poly.is_simple() {
            return None;
        }
        if !(1.5..=15.0).contains(&w) || !(1.5..=15.0).contains(&l) {
            return None;
        }
        let mut r = *self;
        r.width = w;
        r.length = l;
        r.footprint = Footprint::Polygon(norm_poly);
        r.extra_notches = [None; 4];
        r.bay = None;
        r.extra_bays = [None; 4];
        let r = r.normalized();
        r.is_valid().then_some((r, dx, dy))
    }

    /// One-click 45° chamfer on outer corner `corner` (converts to Polygon if needed).
    pub fn with_cut_corner(&self, corner: CutoutCorner, leg_m: f64) -> Option<Self> {
        let base = self.to_polygon();
        let Footprint::Polygon(poly) = base.footprint else { return None };
        let target = match corner {
            CutoutCorner::FrontLeft => [0.0, 0.0],
            CutoutCorner::FrontRight => [base.width, 0.0],
            CutoutCorner::BackLeft => [0.0, base.length],
            CutoutCorner::BackRight => [base.width, base.length],
        };
        let (vi, _) = poly.as_slice().iter().enumerate().min_by(|(_, a), (_, b)| {
            let da = (a[0] - target[0]).powi(2) + (a[1] - target[1]).powi(2);
            let db = (b[0] - target[0]).powi(2) + (b[1] - target[1]).powi(2);
            da.total_cmp(&db)
        })?;
        let cut = poly.cut_corner(vi, leg_m)?;
        base.with_polygon_shifted(cut).map(|(r, _, _)| r)
    }
}
