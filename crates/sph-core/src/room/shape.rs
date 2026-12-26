//! Room floor-plan shapes, wall segments, containment, and 2D visibility blockers.

use super::{bay_xy, BayParts, Footprint, RoomDims, RoomPlane, RoomPlaneKind, RoomPolygon, SlopeWall};

/// A room's floor and ceiling worked out once, for asking about very many points (as ray
/// tracing does): [`Self::contains_xy`], [`Self::ceiling_height_at`] and [`Self::on_ceiling`]
/// give the same answers as the [`RoomDims`] methods of the same names.
#[derive(Clone, Copy, Debug)]
pub struct RoomShape {
    room: RoomDims,
    cutouts: [[f64; 4]; 5],
    n_cutouts: u8,
    bay: Option<BayParts>,
}

impl RoomShape {
    pub fn new(room: RoomDims) -> Self {
        let bay = room.bay_parts();
        let (cutouts, n_cutouts) = match bay {
            Some(p) => (p.cutouts, p.n_cutouts),
            None => pack_cutouts(&room.cutout_rects()),
        };
        Self { room, cutouts, n_cutouts, bay }
    }

    /// [`RoomDims::contains_xy`].
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let eps = 1e-9;
        if x < -eps || x > self.room.width + eps || y < -eps || y > self.room.length + eps {
            return false;
        }
        if let Footprint::Polygon(poly) = &self.room.footprint {
            return poly.contains_xy(x, y);
        }
        if let Some(p) = &self.bay {
            return p.contains_in_box(x, y);
        }
        !self.cutouts[..self.n_cutouts as usize]
            .iter()
            .any(|&[cx0, cy0, cx1, cy1]| x > cx0 + eps && x < cx1 - eps && y > cy0 + eps && y < cy1 - eps)
    }

    /// [`RoomDims::ceiling_height_at`].
    #[inline]
    pub fn ceiling_height_at(&self, x: f64, y: f64) -> f64 {
        match &self.bay {
            Some(p) => p.split.height_at(x, y),
            None => self.room.ceiling_height_at(x, y),
        }
    }

    /// [`RoomDims::on_ceiling`].
    pub fn on_ceiling(&self, planes: &[RoomPlane], p: [f64; 3]) -> bool {
        match &self.bay {
            Some(b) => self.contains_xy(p[0], p[1]) && b.split.on_ceiling(p),
            None => self.contains_xy(p[0], p[1]) && planes.iter().all(|other| other.signed_dist(p) >= -1e-5),
        }
    }
}

pub(super) fn pack_cutouts(list: &[[f64; 4]]) -> ([[f64; 4]; 5], u8) {
    let mut arr = [[0.0; 4]; 5];
    let n = list.len().min(5);
    arr[..n].copy_from_slice(&list[..n]);
    (arr, n as u8)
}

/// [`RoomDims::ray_hit_wall_2d`] against a room's [`RoomDims::wall_segments`] already worked out.
pub fn ray_hit_walls_2d(walls: &[WallSegment], ox: f64, oy: f64, dx: f64, dy: f64) -> Option<(f64, WallSegment)> {
    let mut best_t = f64::INFINITY;
    let mut best_seg = None;
    for &seg in walls {
        let denom = seg.normal[0] * dx + seg.normal[1] * dy;
        if denom >= -1e-12 {
            continue;
        }
        let t = -seg.signed_dist(ox, oy) / denom;
        if t < -1e-9 || t >= best_t {
            continue;
        }
        let hx = ox + t.max(0.0) * dx;
        let hy = oy + t.max(0.0) * dy;
        if seg.covers(hx, hy, 1e-6) {
            best_t = t.max(0.0);
            best_seg = Some(seg);
        }
    }
    best_seg.map(|s| (best_t, s))
}

/// Whether `(x, y)` is inside the convex polygon `poly` (either winding), within `eps`.
pub(super) fn in_convex(poly: &[[f64; 2]], x: f64, y: f64, eps: f64) -> bool {
    let n = poly.len();
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let [x0, y0] = poly[i];
        let [x1, y1] = poly[(i + 1) % n];
        let len = (x1 - x0).hypot(y1 - y0);
        if len < 1e-12 {
            continue;
        }
        let cross = ((x1 - x0) * (y - y0) - (y1 - y0) * (x - x0)) / len;
        if cross > eps {
            pos = true;
        } else if cross < -eps {
            neg = true;
        }
    }
    !(pos && neg)
}

/// Twice the signed area of `poly` (positive counter-clockwise with `y` up).
pub(super) fn signed_area2(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let [x0, y0] = poly[i];
            let [x1, y1] = poly[(i + 1) % n];
            x0 * y1 - x1 * y0
        })
        .sum()
}

/// Whether the open segment `(ax, ay) → (bx, by)` passes through the open box `cut`
/// (Liang–Barsky clipping); `false` without one.
fn segment_crosses_open_box(cut: Option<[f64; 4]>, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
    let Some([cx0, cy0, cx1, cy1]) = cut else {
        return false;
    };
    let (dx, dy) = (bx - ax, by - ay);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-dx, ax - cx0), (dx, cx1 - ax), (-dy, ay - cy0), (dy, cy1 - ay)] {
        if p.abs() < 1e-12 {
            if q <= 1e-9 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    t1 - t0 > 1e-5
}

/// The parts of a room's bounding box that are not floor, from [`RoomDims::floor_blockers`]:
/// the same test as [`RoomDims::segment_blocked_2d`] without working them out on every call.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorBlockers {
    /// Custom polygon floor plan, when using [`Footprint::Polygon`].
    polygon: Option<RoomPolygon>,
    /// The main room's box, when any bay is present.
    main: Option<[f64; 4]>,
    /// Void polygons beside all bays (and outer bay corners).
    wings: Vec<[[f64; 2]; 4]>,
    /// All L-corner and wall-notch cutouts.
    cutouts: Vec<[f64; 4]>,
}

impl FloorBlockers {
    /// [`RoomDims::segment_blocked_2d`] for the room these came from.
    pub fn segment_blocked_2d(&self, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
        if let Some(poly) = &self.polygon {
            return poly.segment_blocked_2d(ax, ay, bx, by);
        }
        if let Some([mx0, my0, mx1, my1]) = self.main {
            let in_main = |x: f64, y: f64| x >= mx0 && x <= mx1 && y >= my0 && y <= my1;
            if !(in_main(ax, ay) && in_main(bx, by))
                && self.wings.iter().any(|wing| segment_crosses_convex([ax, ay], [bx, by], wing))
            {
                return true;
            }
        }
        self.cutouts.iter().any(|&cut| segment_crosses_open_box(Some(cut), ax, ay, bx, by))
    }
}

/// Whether the open segment `a → b` passes through the open interior of the convex polygon
/// `poly` (Cyrus–Beck clipping); touching its edges does not count.
fn segment_crosses_convex(a: [f64; 2], b: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let area2 = signed_area2(poly);
    if area2.abs() < 1e-9 {
        return false;
    }
    let sign = area2.signum();
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let n = poly.len();
    for i in 0..n {
        let [x0, y0] = poly[i];
        let [x1, y1] = poly[(i + 1) % n];
        let len = (x1 - x0).hypot(y1 - y0);
        if len < 1e-12 {
            continue;
        }
        // Inward unit normal.
        let (nx, ny) = (-sign * (y1 - y0) / len, sign * (x1 - x0) / len);
        let q = nx * (a[0] - x0) + ny * (a[1] - y0);
        let p = nx * dx + ny * dy;
        if p.abs() < 1e-12 {
            if q <= 1e-9 {
                return false;
            }
        } else {
            let r = (1e-9 - q) / p;
            if p > 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    t1 - t0 > 1e-5
}

/// One bounded vertical wall segment of the room footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallSegment {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Inward-pointing unit normal in the floor plane: `(±1, 0)` or `(0, ±1)`.
    pub normal: [f64; 2],
    /// Cardinal orientation matching `normal` (`Left` for `+x`, `Right` for `-x`,
    /// `Front` for `+y`, `Back` for `-y`).
    pub side: SlopeWall,
    /// True when this wall bounds an inner cutout/notch rather than the outer bounding box.
    pub is_inner: bool,
    /// One of a [`Bay`]'s three panes.
    pub bay: bool,
}

impl WallSegment {
    /// Length of this wall segment, m.
    #[inline]
    pub fn len(&self) -> f64 {
        (self.x1 - self.x0).hypot(self.y1 - self.y0)
    }

    /// True if the wall runs parallel to `x` or `y` (every wall but a bay's angled panes).
    #[inline]
    pub fn is_axis(&self) -> bool {
        self.normal[0].abs() > 1.0 - 1e-9 || self.normal[1].abs() > 1.0 - 1e-9
    }

    /// Whether the point `(x, y)` on this wall's line lies within the segment's ends, within
    /// `tol`, m.
    #[inline]
    pub fn covers(&self, x: f64, y: f64, tol: f64) -> bool {
        let (dx, dy) = (self.x1 - self.x0, self.y1 - self.y0);
        let len = dx.hypot(dy);
        if len < 1e-12 {
            return (x - self.x0).hypot(y - self.y0) <= tol;
        }
        let t = ((x - self.x0) * dx + (y - self.y0) * dy) / len;
        t >= -tol && t <= len + tol
    }

    /// True if the wall runs parallel to `y` (constant `x = x0`).
    #[inline]
    pub fn is_constant_x(&self) -> bool {
        self.normal[0].abs() > 0.5
    }

    /// Fixed coordinate of this wall (`x0` for a left/right wall, `y0` for a front/back wall), m.
    #[inline]
    pub fn coord(&self) -> f64 {
        if self.is_constant_x() {
            self.x0
        } else {
            self.y0
        }
    }

    /// Sorted coordinate span `(lo, hi)` along the wall's running axis, m.
    #[inline]
    pub fn span(&self) -> (f64, f64) {
        if self.is_constant_x() {
            (self.y0.min(self.y1), self.y0.max(self.y1))
        } else {
            (self.x0.min(self.x1), self.x0.max(self.x1))
        }
    }

    /// Signed distance from `(x, y)` to the infinite line of this wall (`>= 0` on the inward side).
    #[inline]
    pub fn signed_dist(&self, x: f64, y: f64) -> f64 {
        self.normal[0] * (x - self.x0) + self.normal[1] * (y - self.y0)
    }

    /// Minimum Euclidean distance from `(x, y)` to this finite wall segment, m.
    #[inline]
    pub fn dist_xy(&self, x: f64, y: f64) -> f64 {
        let dx = self.x1 - self.x0;
        let dy = self.y1 - self.y0;
        let l2 = dx * dx + dy * dy;
        if l2 < 1e-18 {
            return (x - self.x0).hypot(y - self.y0);
        }
        let t = (((x - self.x0) * dx + (y - self.y0) * dy) / l2).clamp(0.0, 1.0);
        (x - (self.x0 + t * dx)).hypot(y - (self.y0 + t * dy))
    }

    /// Whether `(x, y)` lies on this finite wall segment within `tol`, m.
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64, tol: f64) -> bool {
        self.dist_xy(x, y) <= tol
    }

    /// Mirror `(x, y)` across this wall's infinite line.
    #[inline]
    pub fn reflect_xy(&self, x: f64, y: f64) -> (f64, f64) {
        let d = 2.0 * self.signed_dist(x, y);
        (x - d * self.normal[0], y - d * self.normal[1])
    }

    /// Convert to a 3D inward-facing [`RoomPlane`].
    #[inline]
    pub fn to_plane(&self) -> RoomPlane {
        let offset = -(self.normal[0] * self.x0 + self.normal[1] * self.y0);
        let kind = match self.side {
            SlopeWall::Left => RoomPlaneKind::Left,
            SlopeWall::Right => RoomPlaneKind::Right,
            SlopeWall::Front => RoomPlaneKind::Front,
            SlopeWall::Back => RoomPlaneKind::Back,
        };
        RoomPlane { normal: [self.normal[0], self.normal[1], 0.0], offset, kind }
    }
}

impl RoomDims {
    /// All axis-aligned missing cutout rectangles `[x0, y0, x1, y1]` (L-corner + up to 4 wall
    /// notches) in room coordinates (shifted by the main room's origin when bays exist).
    pub fn cutout_rects(&self) -> Vec<[f64; 4]> {
        if self.is_polygon() {
            return Vec::new();
        }
        if let Some(p) = self.bay_parts() {
            return p.cutout_slice().to_vec();
        }
        let r = self.normalized();
        super::multi::main_cutout_rects(&r)
    }

    /// First missing cutout rectangle `[x0, y0, x1, y1]`, or `None` for a rectangular room.
    pub fn cutout_rect(&self) -> Option<[f64; 4]> {
        self.cutout_rects().into_iter().next()
    }

    /// Projected floor area of the room, m².
    pub fn floor_area(&self) -> f64 {
        if let Footprint::Polygon(poly) = &self.footprint {
            return poly.area();
        }
        if self.has_any_bay() {
            return 0.5 * signed_area2(&self.floor_polygon()).abs();
        }
        let full = self.width * self.length;
        let cut_area: f64 =
            self.cutout_rects().into_iter().map(|[x0, y0, x1, y1]| (x1 - x0).max(0.0) * (y1 - y0).max(0.0)).sum();
        (full - cut_area).max(0.0)
    }

    /// Disjoint decomposition of the main floor plan into axis-aligned rectangles `[x0, y0, x1, y1]`.
    pub fn floor_rects(&self) -> Vec<[f64; 4]> {
        let r = self.normalized();
        if let Footprint::Polygon(poly) = &r.footprint {
            return vec![poly.main_rect()];
        }
        if r.has_any_bay() {
            let (main, [ox, oy]) = r.main_room();
            return main.floor_rects().into_iter().map(|[a, b, c, d]| [a + ox, b + oy, c + ox, d + oy]).collect();
        }
        let cuts = super::multi::main_cutout_rects(&r);
        super::multi::grid_floor_rects(r.width, r.length, &cuts)
    }

    /// Maximal overlapping axis-aligned bars whose union equals the floor plan.
    pub fn maximal_rects(&self) -> Vec<[f64; 4]> {
        let r = self.normalized();
        if let Footprint::Polygon(poly) = &r.footprint {
            return vec![poly.main_rect()];
        }
        if r.has_any_bay() {
            return r.with_bay_core(r.main_room().0.maximal_rects());
        }
        let cuts = super::multi::main_cutout_rects(&r);
        super::multi::grid_maximal_rects(r.width, r.length, &cuts)
    }

    /// Largest single maximal rectangle in the floor plan (useful for default layout placement).
    pub fn main_rect(&self) -> [f64; 4] {
        if let Footprint::Polygon(poly) = &self.footprint {
            return poly.main_rect();
        }
        self.maximal_rects()
            .into_iter()
            .max_by(|a, b| {
                let aa = (a[2] - a[0]) * (a[3] - a[1]);
                let bb = (b[2] - b[0]) * (b[3] - b[1]);
                aa.total_cmp(&bb)
            })
            .unwrap_or([0.0, 0.0, self.width, self.length])
    }

    /// Simple polygon vertices of the floor plan in clockwise screen order (`+x` right, `+y` down),
    /// so every directed edge `(p0 → p1)` has inward normal `(-(y1 - y0), (x1 - x0)) / len`.
    pub fn floor_polygon(&self) -> Vec<[f64; 2]> {
        let r = self.normalized();
        if let Footprint::Polygon(poly) = &r.footprint {
            return poly.as_slice().to_vec();
        }
        if r.has_any_bay() {
            let (main, [ox, oy]) = r.main_room();
            let mut poly: Vec<[f64; 2]> = main.floor_polygon().into_iter().map(|[x, y]| [x + ox, y + oy]).collect();
            for (b, q) in r.bay_outlines() {
                let along = |p: [f64; 2]| bay_xy(b.wall, p[0], p[1])[0];
                let perp = |p: [f64; 2]| bay_xy(b.wall, p[0], p[1])[1];
                let m = perp(q[0]);
                let n = poly.len();
                for i in 0..n {
                    let (u, v) = (poly[i], poly[(i + 1) % n]);
                    if (perp(u) - m).abs() > 1e-6 || (perp(v) - m).abs() > 1e-6 {
                        continue;
                    }
                    let (ua, va) = (along(u), along(v));
                    if ua.min(va) > along(q[0]) + 1e-6 || ua.max(va) < along(q[3]) - 1e-6 {
                        continue;
                    }
                    let pts = if va > ua { q } else { [q[3], q[2], q[1], q[0]] };
                    for (k, pt) in pts.into_iter().enumerate() {
                        poly.insert(i + 1 + k, pt);
                    }
                    break;
                }
            }
            return poly;
        }
        let cuts = super::multi::main_cutout_rects(&r);
        super::multi::grid_floor_polygon(r.width, r.length, &cuts)
    }

    /// All bounded vertical wall segments.
    pub fn wall_segments(&self) -> Vec<WallSegment> {
        let poly = self.floor_polygon();
        let (w, l) = (self.width, self.length);
        let main = self.has_any_bay().then(|| self.main_box());
        let n = poly.len();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let [x0, y0] = poly[i];
            let [x1, y1] = poly[(i + 1) % n];
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len = dx.hypot(dy);
            if len < 1e-9 {
                continue;
            }
            let (nx, ny) = (-dy / len, dx / len);
            let (side, is_inner) = if nx.abs() >= ny.abs() && nx > 0.0 {
                (SlopeWall::Left, x0.max(x1) > 1e-6)
            } else if nx.abs() >= ny.abs() {
                (SlopeWall::Right, (w - x0.min(x1)).abs() > 1e-6)
            } else if ny > 0.0 {
                (SlopeWall::Front, y0.max(y1) > 1e-6)
            } else {
                (SlopeWall::Back, (l - y0.min(y1)).abs() > 1e-6)
            };
            let bay = main.is_some_and(|[a, b, c, d]| {
                let (mx, my) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
                mx < a - 1e-6 || mx > c + 1e-6 || my < b - 1e-6 || my > d + 1e-6
            });
            out.push(WallSegment { x0, y0, x1, y1, normal: [nx, ny], side, is_inner, bay });
        }
        out
    }

    /// Whether `(x, y)` lies inside or on the boundary of the floor footprint.
    #[inline]
    pub fn contains_xy(&self, x: f64, y: f64) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let eps = 1e-9;
        if x < -eps || x > self.width + eps || y < -eps || y > self.length + eps {
            return false;
        }
        if let Footprint::Polygon(poly) = &self.footprint {
            return poly.contains_xy(x, y);
        }
        if let Some(p) = self.bay_parts() {
            return p.contains_in_box(x, y);
        }
        for [cx0, cy0, cx1, cy1] in self.cutout_rects() {
            if x > cx0 + eps && x < cx1 - eps && y > cy0 + eps && y < cy1 - eps {
                return false;
            }
        }
        true
    }

    /// Exact signed distance from `(x, y)` to the nearest wall in the floor plane, m
    /// (positive inside the room, negative outside or inside a cutout).
    pub fn signed_wall_distance_xy(&self, x: f64, y: f64) -> f64 {
        self.signed_wall_distance_xy_in(&self.wall_segments(), x, y)
    }

    /// [`Self::signed_wall_distance_xy`] given this room's [`Self::wall_segments`], for testing
    /// many points without working them out each time.
    pub fn signed_wall_distance_xy_in(&self, walls: &[WallSegment], x: f64, y: f64) -> f64 {
        let mut min_d = f64::INFINITY;
        for seg in walls {
            min_d = min_d.min(seg.dist_xy(x, y));
        }
        if self.contains_xy(x, y) {
            min_d
        } else {
            -min_d
        }
    }

    /// First vertical wall segment hit by the 2D ray `(ox, oy) + t · (dx, dy)` (`t > 1e-9`),
    /// returning `(t, segment)`.
    pub fn ray_hit_wall_2d(&self, ox: f64, oy: f64, dx: f64, dy: f64) -> Option<(f64, WallSegment)> {
        ray_hit_walls_2d(&self.wall_segments(), ox, oy, dx, dy)
    }

    /// True if the open 2D segment `(ax, ay) → (bx, by)` crosses outside the floor footprint.
    pub fn segment_blocked_2d(&self, ax: f64, ay: f64, bx: f64, by: f64) -> bool {
        if let Footprint::Polygon(poly) = &self.footprint {
            return poly.segment_blocked_2d(ax, ay, bx, by);
        }
        if let Some(p) = self.bay_parts() {
            let [mx0, my0, mx1, my1] = p.norm.main_box_raw();
            let in_main = |x: f64, y: f64| x >= mx0 && x <= mx1 && y >= my0 && y <= my1;
            if !(in_main(ax, ay) && in_main(bx, by))
                && self.bay_wings().iter().any(|wing| segment_crosses_convex([ax, ay], [bx, by], wing))
            {
                return true;
            }
        }
        self.cutout_rects().into_iter().any(|cut| segment_crosses_open_box(Some(cut), ax, ay, bx, by))
    }

    /// What [`Self::segment_blocked_2d`] tests segments against, worked out once for testing many.
    pub fn floor_blockers(&self) -> FloorBlockers {
        if let Footprint::Polygon(poly) = self.footprint {
            return FloorBlockers { polygon: Some(poly), main: None, wings: Vec::new(), cutouts: Vec::new() };
        }
        let main = self.has_any_bay().then(|| self.main_box());
        let wings = if self.has_any_bay() { self.bay_wings() } else { Vec::new() };
        FloorBlockers { polygon: None, main, wings, cutouts: self.cutout_rects() }
    }

    /// Re-entrant (reflex) inner corner vertices of the footprint.
    pub fn inner_corners(&self) -> Vec<[f64; 2]> {
        if self.is_rectangular() {
            return Vec::new();
        }
        let poly = self.floor_polygon();
        let n = poly.len();
        (0..n)
            .filter(|&i| {
                let [px, py] = poly[(i + n - 1) % n];
                let [x, y] = poly[i];
                let [nx, ny] = poly[(i + 1) % n];
                (x - px) * (ny - y) - (y - py) * (nx - x) < -1e-9
            })
            .map(|i| poly[i])
            .collect()
    }
}
