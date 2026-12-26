//! General closed simple 2D polygon room footprints: storage, serde, validation, containment,
//! visibility, ear-clipping triangulation, and frame rotation.

use super::shape::signed_area2;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Maximum number of vertices in a custom polygonal room footprint (keeps `RoomDims: Copy`).
pub const MAX_POLY_VERTS: usize = 24;
/// Shortest allowed wall segment length in a custom polygon room, m.
pub const MIN_POLY_EDGE_M: f64 = 0.08;
/// Minimum floor area of a valid custom polygon room, m².
pub const MIN_POLY_AREA_M2: f64 = 1.5;

/// A closed simple 2D floor polygon stored inline in clockwise screen order (`+x` right, `+y` down),
/// so every directed edge `v[i] → v[i+1]` has inward normal `(-(y1 - y0), x1 - x0) / len`.
#[derive(Clone, Copy, Debug)]
pub struct RoomPolygon {
    pub verts: [[f64; 2]; MAX_POLY_VERTS],
    pub len: u8,
}

impl PartialEq for RoomPolygon {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Serialize for RoomPolygon {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut st = serializer.serialize_struct("RoomPolygon", 1)?;
        st.serialize_field("verts", self.as_slice())?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for RoomPolygon {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum PolyRepr {
            Map { verts: Vec<[f64; 2]> },
            Seq(Vec<[f64; 2]>),
        }
        let pts = match PolyRepr::deserialize(deserializer)? {
            PolyRepr::Map { verts } | PolyRepr::Seq(verts) => verts,
        };
        Self::from_slice(&pts)
            .ok_or_else(|| serde::de::Error::custom(format!("polygon needs 3..={MAX_POLY_VERTS} finite vertices")))
    }
}

impl RoomPolygon {
    /// Construct from a slice of `[x, y]` vertices (`3..=MAX_POLY_VERTS`, all finite).
    pub fn from_slice(pts: &[[f64; 2]]) -> Option<Self> {
        if pts.len() < 3 || pts.len() > MAX_POLY_VERTS {
            return None;
        }
        if !pts.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
            return None;
        }
        let mut verts = [[0.0; 2]; MAX_POLY_VERTS];
        verts[..pts.len()].copy_from_slice(pts);
        Some(Self { verts, len: pts.len() as u8 })
    }

    #[inline]
    pub fn as_slice(&self) -> &[[f64; 2]] {
        &self.verts[..(self.len as usize).min(MAX_POLY_VERTS)]
    }

    #[inline]
    pub fn len(&self) -> usize {
        (self.len as usize).min(MAX_POLY_VERTS)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Axis-aligned bounding box `(min_x, min_y, max_x, max_y)`.
    pub fn bounding_box(&self) -> (f64, f64, f64, f64) {
        let pts = self.as_slice();
        if pts.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &[x, y] in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        (x0, y0, x1, y1)
    }

    /// Unsigned floor area, m².
    pub fn area(&self) -> f64 {
        0.5 * signed_area2(self.as_slice()).abs()
    }

    /// Area-weighted centroid (or mean vertex if degenerate).
    pub fn centroid(&self) -> [f64; 2] {
        let pts = self.as_slice();
        let n = pts.len();
        if n == 0 {
            return [0.0, 0.0];
        }
        let a2 = signed_area2(pts);
        if a2.abs() < 1e-12 {
            let sx: f64 = pts.iter().map(|p| p[0]).sum();
            let sy: f64 = pts.iter().map(|p| p[1]).sum();
            return [sx / n as f64, sy / n as f64];
        }
        let (mut cx, mut cy) = (0.0, 0.0);
        for i in 0..n {
            let [x0, y0] = pts[i];
            let [x1, y1] = pts[(i + 1) % n];
            let cross = x0 * y1 - x1 * y0;
            cx += (x0 + x1) * cross;
            cy += (y0 + y1) * cross;
        }
        [cx / (3.0 * a2), cy / (3.0 * a2)]
    }

    /// Normalize winding (CW in screen coords: `signed_area2 > 0`), strip consecutive duplicates,
    /// and shift origin so `min_x = 0, min_y = 0`.
    /// Returns `(normalized_poly, shift_dx, shift_dy, width, length)`.
    pub fn normalized_with_shift(&self) -> Option<(Self, f64, f64, f64, f64)> {
        let mut pts: Vec<[f64; 2]> = Vec::with_capacity(self.len());
        for &p in self.as_slice() {
            if !p[0].is_finite() || !p[1].is_finite() {
                return None;
            }
            if pts.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-4) {
                pts.push(p);
            }
        }
        while pts.len() > 1 {
            let first = pts[0];
            let last = *pts.last().unwrap();
            if (first[0] - last[0]).hypot(first[1] - last[1]) <= 1e-4 {
                pts.pop();
            } else {
                break;
            }
        }
        if pts.len() < 3 || pts.len() > MAX_POLY_VERTS {
            return None;
        }
        let a2 = signed_area2(&pts);
        if a2.abs() < 1e-6 {
            return None;
        }
        if a2 < 0.0 {
            pts.reverse();
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &[x, y] in &pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let (dx, dy) = (-x0, -y0);
        for p in &mut pts {
            p[0] = (p[0] + dx).max(0.0);
            p[1] = (p[1] + dy).max(0.0);
        }
        let poly = Self::from_slice(&pts)?;
        Some((poly, dx, dy, (x1 - x0).max(1e-3), (y1 - y0).max(1e-3)))
    }

    /// True if the polygon has at least 3 finite vertices, positive area, edges `>= MIN_POLY_EDGE_M`,
    /// and no self-intersections between non-adjacent edges.
    pub fn is_simple(&self) -> bool {
        let pts = self.as_slice();
        let n = pts.len();
        if n < 3 || !pts.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
            return false;
        }
        // Enforce clockwise screen winding (`signed_area2 > 0`) as well as minimum area so
        // vertex/edge drags that turn the polygon inside-out are rejected.
        if 0.5 * signed_area2(pts) < MIN_POLY_AREA_M2 - 1e-6 {
            return false;
        }
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            if (b[0] - a[0]).hypot(b[1] - a[1]) < MIN_POLY_EDGE_M - 1e-6 {
                return false;
            }
        }
        for i in 0..n {
            let a0 = pts[i];
            let a1 = pts[(i + 1) % n];
            for j in (i + 1)..n {
                if j == i + 1 || (i == 0 && j == n - 1) {
                    continue;
                }
                if segments_touch_or_cross(a0, a1, pts[j], pts[(j + 1) % n]) {
                    return false;
                }
            }
        }
        for i in 0..n {
            let prev = pts[(i + n - 1) % n];
            let cur = pts[i];
            let next = pts[(i + 1) % n];
            let u = [prev[0] - cur[0], prev[1] - cur[1]];
            let v = [next[0] - cur[0], next[1] - cur[1]];
            let lu = u[0].hypot(u[1]);
            let lv = v[0].hypot(v[1]);
            if lu < 1e-9 || lv < 1e-9 || (u[0] * v[0] + u[1] * v[1]) / (lu * lv) > 0.999 {
                return false;
            }
        }
        true
    }

    /// Minimum Euclidean distance from `(x, y)` to the polygon boundary, m.
    #[inline]
    pub fn boundary_dist(&self, x: f64, y: f64) -> f64 {
        let pts = self.as_slice();
        let n = pts.len();
        let mut best = f64::INFINITY;
        for i in 0..n {
            best = best.min(point_segment_dist(x, y, pts[i], pts[(i + 1) % n]));
        }
        best
    }

    /// Exact point-in-polygon containment (true inside or on boundary within `1e-9` m).
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64) -> bool {
        let pts = self.as_slice();
        let n = pts.len();
        if n < 3 || !x.is_finite() || !y.is_finite() {
            return false;
        }
        let mut inside = false;
        for i in 0..n {
            let [x0, y0] = pts[i];
            let [x1, y1] = pts[(i + 1) % n];
            if point_segment_dist(x, y, [x0, y0], [x1, y1]) <= 1e-9 {
                return true;
            }
            if (y0 > y) != (y1 > y) {
                let x_hit = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                if x < x_hit {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// True if the open 2D segment `(ax, ay) → (bx, by)` passes outside the polygon.
    pub fn segment_blocked_2d(&self, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
        let pts = self.as_slice();
        let n = pts.len();
        if n < 3 {
            return false;
        }
        let (dx, dy) = (bx - ax, by - ay);
        let seg_len = dx.hypot(dy);
        if seg_len < 1e-9 {
            return !self.contains_xy(ax, ay);
        }
        let mut ts = [0.0_f64; MAX_POLY_VERTS * 2 + 2];
        let mut nt = 2usize;
        ts[0] = 0.0;
        ts[1] = 1.0;
        for i in 0..n {
            let [x0, y0] = pts[i];
            let [x1, y1] = pts[(i + 1) % n];
            let (ex, ey) = (x1 - x0, y1 - y0);
            let denom = dx * ey - dy * ex;
            if denom.abs() > 1e-12 {
                let t = ((x0 - ax) * ey - (y0 - ay) * ex) / denom;
                let u = ((x0 - ax) * dy - (y0 - ay) * dx) / denom;
                if t > 1e-7 && t < 1.0 - 1e-7 && (-1e-7..=1.0 + 1e-7).contains(&u) && nt < ts.len() {
                    ts[nt] = t;
                    nt += 1;
                }
            } else {
                for [px, py] in [[x0, y0], [x1, y1]] {
                    let t = ((px - ax) * dx + (py - ay) * dy) / (seg_len * seg_len);
                    if t > 1e-7 && t < 1.0 - 1e-7 && nt < ts.len() {
                        ts[nt] = t;
                        nt += 1;
                    }
                }
            }
        }
        ts[..nt].sort_by(f64::total_cmp);
        for k in 0..(nt - 1) {
            let (t0, t1) = (ts[k], ts[k + 1]);
            if t1 - t0 <= 1e-5 {
                continue;
            }
            let tm = 0.5 * (t0 + t1);
            if !self.contains_xy(ax + tm * dx, ay + tm * dy) {
                return true;
            }
        }
        false
    }

    /// Ear-clipping triangulation of this simple CW polygon, returning vertex index triples.
    pub fn triangulate(&self) -> Vec<[usize; 3]> {
        let pts = self.as_slice();
        let n = pts.len();
        if n < 3 || signed_area2(pts) <= 1e-12 {
            return Vec::new();
        }
        let mut idx: Vec<usize> = (0..n).collect();
        let mut tris = Vec::with_capacity(n - 2);
        let mut guard = n * n + 4;
        while idx.len() > 3 && guard > 0 {
            guard -= 1;
            let m = idx.len();
            let mut clipped = false;
            for k in 0..m {
                let ia = idx[(k + m - 1) % m];
                let ib = idx[k];
                let ic = idx[(k + 1) % m];
                let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
                let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
                if cross <= 1e-11 {
                    continue;
                }
                let has_inside =
                    idx.iter().any(|&id| id != ia && id != ib && id != ic && point_in_tri_cw(pts[id], a, b, c));
                if !has_inside {
                    tris.push([ia, ib, ic]);
                    idx.remove(k);
                    clipped = true;
                    break;
                }
            }
            if !clipped {
                let flat_k = (0..m)
                    .min_by(|&k1, &k2| {
                        let area = |k: usize| {
                            let a = pts[idx[(k + m - 1) % m]];
                            let b = pts[idx[k]];
                            let c = pts[idx[(k + 1) % m]];
                            ((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])).abs()
                        };
                        area(k1).total_cmp(&area(k2))
                    })
                    .unwrap_or(0);
                let ia = idx[(flat_k + m - 1) % m];
                let ib = idx[flat_k];
                let ic = idx[(flat_k + 1) % m];
                let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
                if ((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])).abs() > 1e-12 {
                    tris.push([ia, ib, ic]);
                }
                idx.remove(flat_k);
            }
        }
        if idx.len() == 3 {
            tris.push([idx[0], idx[1], idx[2]]);
        }
        tris
    }

    /// Rotate polygon coordinates in 90° frame steps (`0` Front, `1` Back, `2` Left, `3` Right)
    /// matching `crate::planner::frame::Frame::point_to`.
    pub fn rotate_frame(&self, w: f64, l: f64, frame_kind: u8) -> Self {
        let mut out = *self;
        for p in &mut out.verts[..self.len()] {
            let (x, y) = (p[0], p[1]);
            *p = match frame_kind {
                1 => [w - x, l - y],
                2 => [l - y, x],
                3 => [y, w - x],
                _ => [x, y],
            };
        }
        out
    }

    /// Stable FNV-1a 64-bit hash of the vertex coordinates for FEM solver caching.
    pub fn cache_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        h ^= self.len as u64;
        h = h.wrapping_mul(0x100000001b3);
        for &[x, y] in self.as_slice() {
            for bits in [x.to_bits(), y.to_bits()] {
                h ^= bits;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        h
    }
}

/// Minimum distance from `(px, py)` to segment `a → b`.
#[inline]
pub(crate) fn point_segment_dist(px: f64, py: f64, a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    if l2 < 1e-18 {
        return (px - a[0]).hypot(py - a[1]);
    }
    let t = (((px - a[0]) * dx + (py - a[1]) * dy) / l2).clamp(0.0, 1.0);
    (px - (a[0] + t * dx)).hypot(py - (a[1] + t * dy))
}

/// True if two closed segments `a0→a1` and `b0→b1` intersect or touch within `1e-7` m.
pub(crate) fn segments_touch_or_cross(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> bool {
    let eps = 1e-7;
    if a0[0].max(a1[0]) + eps < b0[0].min(b1[0])
        || b0[0].max(b1[0]) + eps < a0[0].min(a1[0])
        || a0[1].max(a1[1]) + eps < b0[1].min(b1[1])
        || b0[1].max(b1[1]) + eps < a0[1].min(a1[1])
    {
        return false;
    }
    let orient = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (o1, o2, o3, o4) = (orient(a0, a1, b0), orient(a0, a1, b1), orient(b0, b1, a0), orient(b0, b1, a1));
    if ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps)) && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps)) {
        return true;
    }
    point_segment_dist(b0[0], b0[1], a0, a1) <= eps
        || point_segment_dist(b1[0], b1[1], a0, a1) <= eps
        || point_segment_dist(a0[0], a0[1], b0, b1) <= eps
        || point_segment_dist(a1[0], a1[1], b0, b1) <= eps
}

/// Intersection of infinite lines `p1 + t·d1` and `p2 + u·d2`, or `None` when nearly parallel.
pub(crate) fn intersect_lines(p1: [f64; 2], d1: [f64; 2], p2: [f64; 2], d2: [f64; 2]) -> Option<[f64; 2]> {
    let denom = d1[0] * d2[1] - d1[1] * d2[0];
    let scale = d1[0].hypot(d1[1]) * d2[0].hypot(d2[1]);
    if scale < 1e-12 || denom.abs() <= 0.08 * scale {
        return None;
    }
    let t = ((p2[0] - p1[0]) * d2[1] - (p2[1] - p1[1]) * d2[0]) / denom;
    Some([p1[0] + t * d1[0], p1[1] + t * d1[1]])
}

pub(super) fn point_in_tri_cw(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let c1 = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let c2 = (c[0] - b[0]) * (p[1] - b[1]) - (c[1] - b[1]) * (p[0] - b[0]);
    let c3 = (a[0] - c[0]) * (p[1] - c[1]) - (a[1] - c[1]) * (p[0] - c[0]);
    c1 >= -1e-10 && c2 >= -1e-10 && c3 >= -1e-10
}
