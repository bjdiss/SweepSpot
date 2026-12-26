//! Oriented bounding box (OBB) geometry, clamping, and angled-wall snapping for rotated [`RoomObject`]s
//! (such as 45° interior partition walls and wall panels/traps mounted on 45° cut corners).

use super::{ObjectKind, RoomObject};
use crate::room::{RoomDims, SlopeWall, WallSegment};

/// Normalize an angle in degrees into `(-180.0, 180.0]`, snapping tiny values to exact `0.0`.
#[inline]
pub fn normalize_angle_deg(deg: f64) -> f64 {
    if !deg.is_finite() {
        return 0.0;
    }
    let mut a = ((deg + 180.0).rem_euclid(360.0)) - 180.0;
    if a <= -180.0 {
        a += 360.0;
    }
    if a.abs() < 1e-4 {
        0.0
    } else if (a.abs() - 180.0).abs() < 1e-4 {
        180.0
    } else {
        a
    }
}

impl RoomObject {
    /// True if this object has a non-zero rotation angle (`angle_deg != 0`).
    #[inline]
    pub fn is_rotated(&self) -> bool {
        self.angle_deg.is_finite() && self.angle_deg.abs() > 1e-4
    }

    /// Rotation angle in radians (`0.0` when axis-aligned).
    #[inline]
    pub fn yaw_rad(&self) -> f64 {
        if self.is_rotated() {
            self.angle_deg.to_radians()
        } else {
            0.0
        }
    }

    /// The four floor-plan corners of this object in world coordinates, respecting `angle_deg`.
    pub fn obb_corners(&self) -> [[f64; 2]; 4] {
        let (cx, cy) = self.centre();
        let (hw, hd) = (0.5 * self.w, 0.5 * self.d);
        if !self.is_rotated() {
            return [[cx - hw, cy - hd], [cx + hw, cy - hd], [cx + hw, cy + hd], [cx - hw, cy + hd]];
        }
        let (s, c) = self.yaw_rad().sin_cos();
        let rot = |lx: f64, ly: f64| [cx + lx * c - ly * s, cy + lx * s + ly * c];
        [rot(-hw, -hd), rot(hw, -hd), rot(hw, hd), rot(-hw, hd)]
    }

    /// Axis-aligned bounding box `[min_x, min_y, max_x, max_y]` enclosing the (possibly rotated) object.
    pub fn obb_aabb(&self) -> [f64; 4] {
        let cs = self.obb_corners();
        let mut x0 = f64::INFINITY;
        let mut y0 = f64::INFINITY;
        let mut x1 = f64::NEG_INFINITY;
        let mut y1 = f64::NEG_INFINITY;
        for [x, y] in cs {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        [x0, y0, x1, y1]
    }

    /// True if this (possibly rotated) object's 2D footprint touches or overlaps the axis-aligned
    /// rectangle `[x0, y0] × [x1, y1]` (e.g. a marquee selection box).
    pub fn intersects_rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
        let (lo_x, hi_x) = (x0.min(x1), x0.max(x1));
        let (lo_y, hi_y) = (y0.min(y1), y0.max(y1));
        if !self.is_rotated() {
            return self.x + self.w >= lo_x && self.x <= hi_x && self.y + self.d >= lo_y && self.y <= hi_y;
        }
        let ca = self.obb_corners();
        let cb = [[lo_x, lo_y], [hi_x, lo_y], [hi_x, hi_y], [lo_x, hi_y]];
        let (sa, csa) = self.yaw_rad().sin_cos();
        let axes = [[1.0, 0.0], [0.0, 1.0], [csa, sa], [-sa, csa]];
        for [ax, ay] in axes {
            let proj = |pts: &[[f64; 2]; 4]| {
                let mut mn = f64::INFINITY;
                let mut mx = f64::NEG_INFINITY;
                for &[x, y] in pts {
                    let p = x * ax + y * ay;
                    mn = mn.min(p);
                    mx = mx.max(p);
                }
                (mn, mx)
            };
            let (a0, a1) = proj(&ca);
            let (b0, b1) = proj(&cb);
            if a1 < b0 - 1e-9 || b1 < a0 - 1e-9 {
                return false;
            }
        }
        true
    }

    /// Exact signed distance from `(px, py)` to the rotated object footprint, m
    /// (positive outside, negative inside).
    pub(super) fn obb_gap(&self, px: f64, py: f64) -> f64 {
        let (cx, cy) = self.centre();
        let (rx, ry) = (px - cx, py - cy);
        let (s, c) = self.yaw_rad().sin_cos();
        // Rotate into object-local coordinates (`-yaw`).
        let lx = rx * c + ry * s;
        let ly = -rx * s + ry * c;
        let dx = lx.abs() - 0.5 * self.w;
        let dy = ly.abs() - 0.5 * self.d;
        if dx > 0.0 || dy > 0.0 {
            dx.max(0.0).hypot(dy.max(0.0))
        } else {
            dx.max(dy)
        }
    }

    /// Lowest ceiling height anywhere over this object's (possibly rotated) 2D footprint, m.
    /// All supported ceiling profiles are concave piecewise-linear, so the minimum over any
    /// convex rectangle/OBB is attained at one of its 4 corners (plus bay split when present).
    pub fn min_ceiling_in(&self, room: RoomDims) -> f64 {
        if !self.is_rotated() {
            return room.min_ceiling_over_rect(self.x, self.y, self.x + self.w, self.y + self.d);
        }
        let mut h = f64::INFINITY;
        for [cx, cy] in self.obb_corners() {
            h = h.min(room.ceiling_height_at(cx, cy));
        }
        if h.is_finite() {
            h
        } else {
            room.min_height()
        }
    }

    /// Whether this rotated object fits entirely inside `room`.
    pub(crate) fn fits_rotated(&self, room: RoomDims) -> bool {
        let corners = self.obb_corners();
        if let Some(poly) = room.custom_polygon() {
            return poly.contains_quad(&corners);
        }
        if !corners.iter().all(|&[x, y]| room.contains_xy(x, y)) {
            return false;
        }
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            if room.segment_blocked_2d(a[0], a[1], b[0], b[1]) {
                return false;
            }
        }
        // Reject reflex inner corners poking strictly inside the rotated quad.
        !room.inner_corners().into_iter().any(|[vx, vy]| self.obb_gap(vx, vy) < -1e-6)
    }

    /// Clamp a rotated object cleanly inside `room` without altering its angle.
    pub(super) fn clamp_rotated_in(&self, room: RoomDims) -> (f64, f64, f64, f64) {
        let w = if self.w.is_finite() { self.w.max(0.02) } else { 0.5 };
        let d = if self.d.is_finite() { self.d.max(0.02) } else { 0.5 };
        let x = if self.x.is_finite() { self.x } else { 0.5 * room.width - 0.5 * w };
        let y = if self.y.is_finite() { self.y } else { 0.5 * room.length - 0.5 * d };
        let base = Self { x, y, w, d, ..*self };
        if base.fits_rotated(room) {
            return (x, y, w, d);
        }
        // Pull centre inward along any violating wall segments first.
        let walls = room.wall_segments();
        let (mut cx, mut cy) = base.centre();
        for _ in 0..6 {
            let cur = Self { x: cx - 0.5 * w, y: cy - 0.5 * d, ..base };
            if cur.fits_rotated(room) {
                return (cur.x, cur.y, w, d);
            }
            let corners = cur.obb_corners();
            let mut push_x = 0.0;
            let mut push_y = 0.0;
            for seg in &walls {
                let min_sd = corners.iter().map(|&[px, py]| seg.signed_dist(px, py)).fold(f64::INFINITY, f64::min);
                if min_sd < 0.0 {
                    // Only push from walls whose segment is near the object.
                    let near = corners.iter().any(|&[px, py]| seg.dist_xy(px, py) < w.max(d) + 0.5);
                    if near {
                        let pen = -min_sd + 1e-4;
                        push_x += seg.normal[0] * pen;
                        push_y += seg.normal[1] * pen;
                    }
                }
            }
            if push_x.hypot(push_y) < 1e-6 {
                break;
            }
            cx += push_x;
            cy += push_y;
        }
        let cur = Self { x: cx - 0.5 * w, y: cy - 0.5 * d, ..base };
        if cur.fits_rotated(room) {
            return (cur.x, cur.y, w, d);
        }
        // Binary search toward the room's main interior centre.
        let [mx0, my0, mx1, my1] = room.main_rect();
        let (ax, ay) = (0.5 * (mx0 + mx1), 0.5 * (my0 + my1));
        let anchored = Self { x: ax - 0.5 * w, y: ay - 0.5 * d, ..base };
        if anchored.fits_rotated(room) {
            let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
            for _ in 0..16 {
                let mid = 0.5 * (lo + hi);
                let tx = x + mid * (anchored.x - x);
                let ty = y + mid * (anchored.y - y);
                if (Self { x: tx, y: ty, ..base }).fits_rotated(room) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return (x + hi * (anchored.x - x), y + hi * (anchored.y - y), w, d);
        }
        // Last resort: shrink proportionally to fit around the interior anchor.
        let max_span = (mx1 - mx0).min(my1 - my0).max(0.10);
        let diag = w.hypot(d).max(1e-3);
        let scale = (max_span / diag).min(1.0);
        let (cw, cd) = ((w * scale).max(0.02), (d * scale).max(0.02));
        (ax - 0.5 * cw, ay - 0.5 * cd, cw, cd)
    }

    /// Whether this object can be aligned flush against a room wall (everything except flat
    /// mid-room ceiling cloud panels, including doors, windows, openings, wall panels, vertical &
    /// ceiling–wall soffit traps, TVs, interior walls, and wall-adjacent furniture).
    #[inline]
    pub const fn can_snap_to_wall(&self) -> bool {
        !self.is_ceiling_panel()
    }

    /// Whether dragging this object near a wall in a custom polygon room should automatically snap
    /// it flush onto that wall (openings, wall-hung panels, soffit traps, and wall-mounted TVs).
    #[inline]
    pub const fn auto_snaps_to_wall(&self) -> bool {
        !self.is_ceiling_panel()
            && matches!(
                self.kind,
                ObjectKind::Door
                    | ObjectKind::Window
                    | ObjectKind::Opening
                    | ObjectKind::Panel5
                    | ObjectKind::Panel10
                    | ObjectKind::Panel15
                    | ObjectKind::Soffit
                    | ObjectKind::Tv
            )
    }

    /// Wall-aligned `(along_wall_width, inward_depth)` dimensions for this object.
    fn wall_aligned_dims(&self, room: RoomDims) -> (f64, f64) {
        match self.kind {
            ObjectKind::Door => {
                if self.is_rotated() {
                    if let Some(m) = crate::openings::angled_standing_mount(room, self) {
                        return (m.width, m.depth);
                    }
                    if self.side_wall {
                        (self.d, self.w)
                    } else {
                        (self.w, self.d)
                    }
                } else if crate::openings::leaf_on_side_wall(room, self) {
                    (self.d, self.w)
                } else {
                    (self.w, self.d)
                }
            }
            ObjectKind::Window
            | ObjectKind::Opening
            | ObjectKind::Panel5
            | ObjectKind::Panel10
            | ObjectKind::Panel15
            | ObjectKind::Tv
            | ObjectKind::Wall
            | ObjectKind::Soffit => (self.w.max(self.d), self.w.min(self.d)),
            _ => {
                if self.facing_steps() & 1 == 1 {
                    (self.d, self.w)
                } else {
                    (self.w, self.d)
                }
            }
        }
    }

    /// Snap this object flush onto a specific solid wall segment `seg` (angled or axis-aligned),
    /// orienting its back onto the wall and its front/swing/screen inward into the room.
    pub fn snap_to_wall_segment(&self, room: RoomDims, seg: WallSegment) -> Option<Self> {
        if !self.can_snap_to_wall() || seg.bay {
            return None;
        }
        let (dx, dy) = (seg.x1 - seg.x0, seg.y1 - seg.y0);
        let len = dx.hypot(dy);
        if len < 0.15 {
            return None;
        }
        let (target_along, depth) = self.wall_aligned_dims(room);
        let min_fit_ratio = if self.kind.is_opening() { 0.65 } else { 0.60 };
        if len < target_along * min_fit_ratio {
            return None;
        }
        let along = target_along.min((len - 0.004).max(0.10));
        let (cx, cy) = self.centre();
        let (tx, ty) = (dx / len, dy / len);
        let half_l = (0.5 * along).min(0.495 * len);
        let proj = ((cx - seg.x0) * tx + (cy - seg.y0) * ty).clamp(half_l, (len - half_l).max(half_l));

        if seg.is_axis() {
            let (s_lo, s_hi) = seg.span();
            let span_len = (s_hi - s_lo).max(0.10);
            let along = target_along.min(span_len);
            let (x, y, w, d, side_wall, facing) = match seg.side {
                SlopeWall::Front => {
                    let x = (cx - 0.5 * along).clamp(s_lo, (s_hi - along).max(s_lo));
                    (x, seg.coord(), along, depth, false, 0)
                }
                SlopeWall::Back => {
                    let x = (cx - 0.5 * along).clamp(s_lo, (s_hi - along).max(s_lo));
                    (x, seg.coord() - depth, along, depth, false, 2)
                }
                SlopeWall::Left => {
                    let y = (cy - 0.5 * along).clamp(s_lo, (s_hi - along).max(s_lo));
                    (seg.coord(), y, depth, along, true, 3)
                }
                SlopeWall::Right => {
                    let y = (cy - 0.5 * along).clamp(s_lo, (s_hi - along).max(s_lo));
                    (seg.coord() - depth, y, depth, along, true, 1)
                }
            };
            return Some(Self { x, y, w, d, angle_deg: 0.0, side_wall, facing, ..*self }.clamped(room));
        }

        let inset = 0.5 * depth + 0.002;
        let ang = normalize_angle_deg(dy.atan2(dx).to_degrees());
        let build = |p: f64| {
            let nx = seg.x0 + tx * p + seg.normal[0] * inset;
            let ny = seg.y0 + ty * p + seg.normal[1] * inset;
            Self {
                x: nx - 0.5 * along,
                y: ny - 0.5 * depth,
                w: along,
                d: depth,
                angle_deg: ang,
                side_wall: false,
                facing: 0,
                ..*self
            }
        };
        let cand = build(proj);
        if cand.fits_rotated(room) {
            return Some(cand.clamped(room));
        }
        // If an acute adjacent corner clips the inner edge, slide along `seg` toward its midpoint
        // so the object stays flush against this wall instead of detaching inward.
        let mid = 0.5 * len;
        if build(mid).fits_rotated(room) {
            let (mut ok, mut bad) = (mid, proj);
            for _ in 0..14 {
                let t = 0.5 * (ok + bad);
                if build(t).fits_rotated(room) {
                    ok = t;
                } else {
                    bad = t;
                }
            }
            return Some(build(ok).clamped(room));
        }
        Some(cand.clamped(room))
    }

    /// Snap any wall-snappable object (doors, windows, openings, panels, soffits, TVs, walls,
    /// furniture) flush onto the nearest solid angled wall segment (`!seg.is_axis() && !seg.bay`)
    /// within `max_dist` m, aligning `angle_deg` to the wall's tangent. Prefers angled walls that
    /// fit the object's full width before falling back to slightly shorter segments. Air gap is
    /// applied separately by [`crate::mounting`].
    pub fn snap_to_angled_wall(&self, room: RoomDims, max_dist: f64) -> Option<Self> {
        if !self.can_snap_to_wall() {
            return None;
        }
        let (cx, cy) = self.centre();
        let (target_along, depth) = self.wall_aligned_dims(room);
        let min_fit_ratio = if self.kind.is_opening() { 0.65 } else { 0.60 };
        let mut best_full: Option<(f64, WallSegment)> = None;
        let mut best_short: Option<(f64, WallSegment)> = None;
        for seg in room.wall_segments().into_iter().filter(|s| !s.is_axis() && !s.bay) {
            let dist = seg.dist_xy(cx, cy);
            if dist > max_dist + 0.5 * depth {
                continue;
            }
            let len = seg.len();
            if len >= target_along + 0.004 && best_full.is_none_or(|(bd, _)| dist < bd) {
                best_full = Some((dist, seg));
            } else if len >= target_along * min_fit_ratio && best_short.is_none_or(|(bd, _)| dist < bd) {
                best_short = Some((dist, seg));
            }
        }
        let (_, seg) = best_full.or(best_short)?;
        self.snap_to_wall_segment(room, seg)
    }

    /// Snap a wall-snappable object flush onto the nearest solid wall segment (angled OR straight)
    /// within `max_dist` m that fits its full width without shrinking it. Useful when dragging
    /// wall-bound items seamlessly between straight and custom angled walls in a polygonal room.
    pub fn snap_to_nearest_wall(&self, room: RoomDims, max_dist: f64) -> Option<Self> {
        if !self.can_snap_to_wall() {
            return None;
        }
        let (cx, cy) = self.centre();
        let (target_along, depth) = self.wall_aligned_dims(room);
        let mut best: Option<(f64, WallSegment)> = None;
        for seg in room.wall_segments().into_iter().filter(|s| !s.bay) {
            let dist = seg.dist_xy(cx, cy);
            if dist <= max_dist + 0.5 * depth
                && seg.len() >= target_along + 0.004
                && best.is_none_or(|(bd, _)| dist < bd)
            {
                best = Some((dist, seg));
            }
        }
        let (_, seg) = best?;
        self.snap_to_wall_segment(room, seg)
    }

    /// Solid angled wall segment (`!seg.is_axis() && !seg.bay`) that this rotated object's back
    /// face sits flush against (within [`crate::treatment::WALL_FLUSH_M`]), for any wall-snappable
    /// kind (openings, panels, soffits, TVs, furniture).
    pub fn flush_angled_wall(&self, room: RoomDims) -> Option<WallSegment> {
        if !self.is_rotated() || !self.can_snap_to_wall() {
            return None;
        }
        flush_angled_wall_any(room, self)
    }
}

/// Four world-space XY corners of an oriented box `(lo, hi, yaw_rad)`.
pub(crate) fn box_obb_corners_xy(lo: [f64; 3], hi: [f64; 3], yaw_rad: f64) -> [[f64; 2]; 4] {
    let cx = 0.5 * (lo[0] + hi[0]);
    let cy = 0.5 * (lo[1] + hi[1]);
    let hw = 0.5 * (hi[0] - lo[0]).max(0.0);
    let hd = 0.5 * (hi[1] - lo[1]).max(0.0);
    if yaw_rad.abs() <= 1e-9 {
        return [[cx - hw, cy - hd], [cx + hw, cy - hd], [cx + hw, cy + hd], [cx - hw, cy + hd]];
    }
    let (s, c) = yaw_rad.sin_cos();
    let rot = |lx: f64, ly: f64| [cx + lx * c - ly * s, cy + lx * s + ly * c];
    [rot(-hw, -hd), rot(hw, -hd), rot(hw, hd), rot(-hw, hd)]
}

/// Exact 2D Separating Axis Theorem (SAT) interior overlap test between two oriented boxes.
pub(crate) fn obb_overlaps_xy(
    a_lo: [f64; 3],
    a_hi: [f64; 3],
    a_yaw: f64,
    b_lo: [f64; 3],
    b_hi: [f64; 3],
    b_yaw: f64,
) -> bool {
    if a_yaw.abs() <= 1e-9 && b_yaw.abs() <= 1e-9 {
        return a_lo[0] < b_hi[0] - 1e-6
            && a_hi[0] > b_lo[0] + 1e-6
            && a_lo[1] < b_hi[1] - 1e-6
            && a_hi[1] > b_lo[1] + 1e-6;
    }
    let ca = box_obb_corners_xy(a_lo, a_hi, a_yaw);
    let cb = box_obb_corners_xy(b_lo, b_hi, b_yaw);
    let (sa, csa) = a_yaw.sin_cos();
    let (sb, csb) = b_yaw.sin_cos();
    let axes = [[csa, sa], [-sa, csa], [csb, sb], [-sb, csb]];
    for [ax, ay] in axes {
        let proj = |pts: &[[f64; 2]; 4]| {
            let mut mn = f64::INFINITY;
            let mut mx = f64::NEG_INFINITY;
            for &[x, y] in pts {
                let p = x * ax + y * ay;
                mn = mn.min(p);
                mx = mx.max(p);
            }
            (mn, mx)
        };
        let (a0, a1) = proj(&ca);
        let (b0, b1) = proj(&cb);
        if a1 <= b0 + 1e-6 || b1 <= a0 + 1e-6 {
            return false;
        }
    }
    true
}

/// Shared helper finding the nearest solid wall flush with `o` (preferring its broad face;
/// openings also fall back to the narrow face so narrow `w < d` wall-snapped openings stay mounted).
fn flush_angled_wall_any(room: RoomDims, o: &RoomObject) -> Option<WallSegment> {
    let c = o.clamped(room);
    let (cx, cy) = c.centre();
    let (s, cs) = c.yaw_rad().sin_cos();
    let broad =
        if c.w >= c.d { (0.5 * c.d, 0.5 * c.w, [-s, cs], [cs, s]) } else { (0.5 * c.w, 0.5 * c.d, [cs, s], [-s, cs]) };
    let narrow =
        if c.w >= c.d { (0.5 * c.w, 0.5 * c.d, [cs, s], [-s, cs]) } else { (0.5 * c.d, 0.5 * c.w, [-s, cs], [cs, s]) };
    let check_secondary = o.kind.is_opening();
    let walls: Vec<WallSegment> =
        room.wall_segments().into_iter().filter(|sg| !sg.bay && (o.is_rotated() || !sg.is_axis())).collect();
    for (idx, (half_thick, half_span, thin_axis, span_axis)) in [broad, narrow].into_iter().enumerate() {
        if idx == 1 && !check_secondary {
            break;
        }
        let mut best: Option<(f64, WallSegment)> = None;
        for &seg in &walls {
            let dot = thin_axis[0] * seg.normal[0] + thin_axis[1] * seg.normal[1];
            if dot.abs() < 0.96 {
                continue;
            }
            let sign = if dot >= 0.0 { -1.0 } else { 1.0 };
            let fx = cx + sign * thin_axis[0] * half_thick;
            let fy = cy + sign * thin_axis[1] * half_thick;
            let dist = seg.signed_dist(fx, fy).abs();
            if dist > crate::treatment::WALL_FLUSH_M {
                continue;
            }
            let e0 = [fx - span_axis[0] * half_span, fy - span_axis[1] * half_span];
            let e1 = [fx + span_axis[0] * half_span, fy + span_axis[1] * half_span];
            let covers_mid = seg.covers(fx, fy, 0.02);
            let covers_both = seg.covers(e0[0], e0[1], 0.03) && seg.covers(e1[0], e1[1], 0.03);
            if (covers_both || (covers_mid && seg.dist_xy(fx, fy) <= crate::treatment::WALL_FLUSH_M))
                && best.is_none_or(|(bd, _)| dist < bd)
            {
                best = Some((dist, seg));
            }
        }
        if let Some((_, seg)) = best {
            return Some(seg);
        }
    }
    None
}

/// Solid wall segment that rotated wall panel `o` sits flush against (broad face parallel to the
/// wall within ~16°, touching within [`WALL_FLUSH_M`]). Non-rotated straight-wall panels use
/// [`crate::mounting::backing`] instead.
pub(crate) fn angled_wall_backing(room: RoomDims, o: &RoomObject) -> Option<WallSegment> {
    if !o.is_wall_panel() || !o.is_rotated() {
        return None;
    }
    flush_angled_wall_any(room, o)
}

/// Specular reflection off the room-facing front face of a wall panel mounted on solid angled
/// wall segment `seg` (matching [`crate::acoustics::obb_face_bounce`]): returns
/// `(bounce_point, wall_point_behind, total_path_m)`.
pub(super) fn angled_wall_panel_bounce(
    room: RoomDims,
    seg: WallSegment,
    k: usize,
    s: crate::room::Point3,
    seat: crate::room::Point3,
    obstacles: &[super::reflections::DirectObstacle],
) -> Option<(crate::room::Point3, (f64, f64), f64)> {
    let ob = obstacles.iter().find(|ob| ob.object == k)?;
    let (w, d) = (ob.hi[0] - ob.lo[0], ob.hi[1] - ob.lo[1]);
    let (sn, cs) = ob.yaw_rad.sin_cos();
    let (ax, axis_dir) = if w >= d { (1usize, [-sn, cs]) } else { (0usize, [cs, sn]) };
    let high = axis_dir[0] * seg.normal[0] + axis_dir[1] * seg.normal[1] >= 0.0;
    let r = [seat.x, seat.y, seat.z];
    let (image, p) = crate::acoustics::obb_face_bounce([s.x, s.y, s.z], r, ob.lo, ob.hi, ob.yaw_rad, ax, high)?;
    let point = crate::room::Point3::new(p[0], p[1], p[2]);
    if super::reflections::bounce_blocked(room, s, point, seat, obstacles, k) {
        return None;
    }
    let sd = seg.signed_dist(p[0], p[1]);
    let behind = (p[0] - sd * seg.normal[0], p[1] - sd * seg.normal[1]);
    Some((point, behind, crate::room::Point3::new(image[0], image[1], image[2]).dist(&seat)))
}

/// First active rotated wall-panel or vertical soffit treatment mounted on a wall segment covering
/// reflection point `(x, y, z)`, honoring air gaps. Non-rotated axis-aligned panels are handled by
/// [`crate::treatment::covers_wall_reflection`].
pub(crate) fn rotated_wall_treatment(room: RoomDims, objects: &[RoomObject], x: f64, y: f64, z: f64) -> Option<usize> {
    objects.iter().enumerate().find_map(|(k, o)| {
        if o.disabled || !o.is_rotated() || !(o.is_wall_panel() || o.is_vertical_soffit()) {
            return None;
        }
        let seg = angled_wall_backing(room, o)?;
        if !seg.contains_xy(x, y, 0.04) {
            return None;
        }
        let m = crate::mounting::mounting(room, o);
        let (lo_z, hi_z) = m.panel_z();
        if z < lo_z - 0.03 || z > hi_z + 0.03 {
            return None;
        }
        let c = o.clamped(room);
        (c.gap(x, y) <= crate::treatment::WALL_FLUSH_M + 0.04).then_some(k)
    })
}

/// First active wall-panel or vertical soffit treatment covering reflection point `(x, y, z)` on a
/// non-axis-aligned wall segment (e.g. a 45° cut corner or splayed wall), honoring air gaps.
pub(crate) fn angled_wall_treatment(room: RoomDims, objects: &[RoomObject], x: f64, y: f64, z: f64) -> Option<usize> {
    objects.iter().enumerate().find_map(|(k, o)| {
        if o.disabled || !(o.is_wall_panel() || o.is_vertical_soffit()) {
            return None;
        }
        let m = crate::mounting::mounting(room, o);
        let (lo_z, hi_z) = m.panel_z();
        if z < lo_z - 0.03 || z > hi_z + 0.03 {
            return None;
        }
        // Check the flush footprint (for air-gapped panels, `m.flush` sits directly on the wall).
        let c = o.clamped(room);
        (c.gap(x, y) <= crate::treatment::WALL_FLUSH_M + 0.04).then_some(k)
    })
}
