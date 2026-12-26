//! Doors, windows, and wall openings mounted flush on custom angled (non-axis-aligned) walls.
//!
//! Works alongside [`crate::openings`] so openings on 45° cut corners, splayed walls, and arbitrary
//! polygon edges behave identically to straight-wall openings across 2D, 3D, ray tracing, early
//! reflections, modal damping, and Auto-place.

use crate::acoustics::{Material, WALLS};
use crate::openings::{door_top, opening_top, window_z, ALONG_WALL_TOL_M, LEAF_THICKNESS_M, PATCH_DEPTH_M};
use crate::planner::{ObjectKind, RoomObject, Wall};
use crate::room::{Point3, RoomDims, SlopeWall, WallSegment};
use crate::treatment::WALL_FLUSH_M;

/// Geometric contact of a door, window, or wall opening against a solid angled wall segment.
#[derive(Clone, Copy, Debug)]
pub struct OpeningMount {
    /// The solid wall segment the opening sits in (`!seg.is_axis() && !seg.bay`).
    pub seg: WallSegment,
    /// Unit tangent along `seg` from `(seg.x0, seg.y0)` toward `(seg.x1, seg.y1)`.
    pub tangent: [f64; 2],
    /// Inward unit normal of `seg` (pointing into the room, `seg.normal`).
    pub normal: [f64; 2],
    /// Distance along `seg` from `(seg.x0, seg.y0)` to the low and high ends of the opening, m.
    pub s0: f64,
    pub s1: f64,
    /// Perpendicular depth of the object into the room from the wall, m.
    pub depth: f64,
    /// Centre of the thin wall patch (`PATCH_DEPTH_M` thick, flush on the room side of `seg`).
    pub patch_center: [f64; 2],
    /// Width of the opening along the wall (`s1 - s0`), m.
    pub width: f64,
    /// Yaw angle (radians) of `tangent`: local `+x = tangent`, local `+y = normal`.
    pub yaw_rad: f64,
    /// Remaining solid wall length along `seg` before `s0` and after `s1`: `(s0, seg.len() - s1)`, m.
    pub beyond: (f64, f64),
    /// Which local edge of the object's OBB sits flush on `seg` (`Front` = `-y`, `Back` = `+y`,
    /// `Left` = `-x`, `Right` = `+x`).
    pub local_wall: Wall,
}

impl OpeningMount {
    /// Thin 3D oriented box `(lo, hi, yaw_rad)` of this opening's patch on its wall, spanning `[z0, z1]`.
    pub fn patch_obb(&self, z0: f64, z1: f64) -> ([f64; 3], [f64; 3], f64) {
        let [cx, cy] = self.patch_center;
        let hw = 0.5 * self.width;
        let hd = 0.5 * PATCH_DEPTH_M;
        ([cx - hw, cy - hd, z0], [cx + hw, cy + hd, z1], self.yaw_rad)
    }

    /// World-space 2D point at distance `along` from `(seg.x0, seg.y0)` and `inward` along `normal`.
    #[inline]
    pub fn point_at(&self, along: f64, inward: f64) -> [f64; 2] {
        [
            self.seg.x0 + self.tangent[0] * along + self.normal[0] * inward,
            self.seg.y0 + self.tangent[1] * along + self.normal[1] * inward,
        ]
    }
}

/// True when two [`WallSegment`] values represent the same physical wall segment of a room.
#[inline]
pub fn same_wall_segment(a: WallSegment, b: WallSegment) -> bool {
    let dot = a.normal[0] * b.normal[0] + a.normal[1] * b.normal[1];
    dot > 0.999 && (a.x0 - b.x0).hypot(a.y0 - b.y0) < 1e-4 && (a.x1 - b.x1).hypot(a.y1 - b.y1) < 1e-4
}

fn wall_from_slope(side: SlopeWall) -> Wall {
    match side {
        SlopeWall::Left => Wall::Left,
        SlopeWall::Right => Wall::Right,
        SlopeWall::Front => Wall::Front,
        SlopeWall::Back => Wall::Back,
    }
}

/// All solid angled wall contacts of `o`'s OBB edges: `(side_contact, end_contact)` where `side`
/// is local `Left`/`Right` (`±x`) and `end` is local `Front`/`Back` (`±y`).
fn angled_edge_mounts(room: RoomDims, o: &RoomObject) -> (Option<OpeningMount>, Option<OpeningMount>) {
    if !o.kind.is_opening() || !o.is_rotated() {
        return (None, None);
    }
    let c = o.clamped(room);
    let (cx, cy) = c.centre();
    let (s, cs) = c.yaw_rad().sin_cos();
    let u = [cs, s];
    let v = [-s, cs];
    let edges = [
        (Wall::Front, [cx - 0.5 * c.d * v[0], cy - 0.5 * c.d * v[1]], [-v[0], -v[1]], c.w, c.d, false),
        (Wall::Back, [cx + 0.5 * c.d * v[0], cy + 0.5 * c.d * v[1]], [v[0], v[1]], c.w, c.d, false),
        (Wall::Left, [cx - 0.5 * c.w * u[0], cy - 0.5 * c.w * u[1]], [-u[0], -u[1]], c.d, c.w, true),
        (Wall::Right, [cx + 0.5 * c.w * u[0], cy + 0.5 * c.w * u[1]], [u[0], u[1]], c.d, c.w, true),
    ];
    let walls: Vec<WallSegment> = room.wall_segments().into_iter().filter(|sg| !sg.bay).collect();
    if walls.is_empty() {
        return (None, None);
    }
    let mut best_side: Option<(f64, OpeningMount)> = None;
    let mut best_end: Option<(f64, OpeningMount)> = None;
    for (local_wall, mid, out, along, depth, is_side) in edges {
        for &seg in &walls {
            let into_wall = -(out[0] * seg.normal[0] + out[1] * seg.normal[1]);
            if into_wall < 0.985 {
                continue;
            }
            let dist = seg.signed_dist(mid[0], mid[1]).abs();
            if dist > WALL_FLUSH_M {
                continue;
            }
            let seg_len = seg.len();
            if seg_len < 1e-6 {
                continue;
            }
            let tangent = [(seg.x1 - seg.x0) / seg_len, (seg.y1 - seg.y0) / seg_len];
            let s_mid = (mid[0] - seg.x0) * tangent[0] + (mid[1] - seg.y0) * tangent[1];
            let s0 = s_mid - 0.5 * along;
            let s1 = s_mid + 0.5 * along;
            if s0 < -ALONG_WALL_TOL_M || s1 > seg_len + ALONG_WALL_TOL_M {
                continue;
            }
            let s0_c = s0.clamp(0.0, seg_len);
            let s1_c = s1.clamp(0.0, seg_len);
            let width = (s1_c - s0_c).max(0.0);
            if width < 0.05 {
                continue;
            }
            let s_c = 0.5 * (s0_c + s1_c);
            let patch_center = [
                seg.x0 + tangent[0] * s_c + seg.normal[0] * (0.5 * PATCH_DEPTH_M),
                seg.y0 + tangent[1] * s_c + seg.normal[1] * (0.5 * PATCH_DEPTH_M),
            ];
            let mount = OpeningMount {
                seg,
                tangent,
                normal: seg.normal,
                s0: s0_c,
                s1: s1_c,
                depth,
                patch_center,
                width,
                yaw_rad: tangent[1].atan2(tangent[0]),
                beyond: (s0_c.max(0.0), (seg_len - s1_c).max(0.0)),
                local_wall,
            };
            let slot = if is_side { &mut best_side } else { &mut best_end };
            if slot.is_none_or(|(bd, _)| dist < bd) {
                *slot = Some((dist, mount));
            }
        }
    }
    (best_side.map(|(_, m)| m), best_end.map(|(_, m)| m))
}

/// The solid angled wall mount of a door, window, or wall opening, regardless of `o.disabled`.
pub fn angled_standing_mount(room: RoomDims, o: &RoomObject) -> Option<OpeningMount> {
    let (side, end) = angled_edge_mounts(room, o);
    if o.kind == ObjectKind::Door {
        if o.side_wall {
            side.or(end)
        } else {
            end.or(side)
        }
    } else if o.d > o.w {
        side.or(end)
    } else {
        end.or(side)
    }
}

/// The solid angled wall mount of an active (non-disabled) door, window, or wall opening.
pub fn angled_opening_mount(room: RoomDims, o: &RoomObject) -> Option<OpeningMount> {
    if o.disabled {
        return None;
    }
    angled_standing_mount(room, o)
}

/// Whether a rotated door is wedged into a 90° angled corner where both local side and local end
/// edges sit flush on angled walls.
pub fn angled_door_in_corner(room: RoomDims, o: &RoomObject) -> bool {
    if o.kind != ObjectKind::Door || !o.is_rotated() {
        return false;
    }
    let (side, end) = angled_edge_mounts(room, o);
    side.is_some() && end.is_some()
}

/// Whether an angled single door is hinged at the `s1` (high) end of its wall segment rather than `s0`.
pub fn angled_door_hinge_high(m: &OpeningMount, o: &RoomObject) -> bool {
    let default_high = m.beyond.1 + 1e-6 < m.beyond.0;
    if o.hinge_flip && !o.double_door {
        !default_high
    } else {
        default_high
    }
}

/// Local `(hinge_right, hinge_bottom)` corner in `o`'s rotated object frame for an angled door.
pub fn angled_door_local_hinge(room: RoomDims, m: &OpeningMount, o: &RoomObject) -> (bool, bool) {
    let c = o.clamped(room);
    let (cx, cy) = c.centre();
    let (s, cs) = c.yaw_rad().sin_cos();
    let sh = if angled_door_hinge_high(m, o) { m.s1 } else { m.s0 };
    let [hx, hy] = m.point_at(sh, 0.0);
    let (dx, dy) = (hx - cx, hy - cy);
    let lx = dx * cs + dy * s;
    let ly = -dx * s + dy * cs;
    match m.local_wall {
        Wall::Left => (false, ly > 0.0),
        Wall::Right => (true, ly > 0.0),
        Wall::Front => (lx > 0.0, false),
        Wall::Back => (lx > 0.0, true),
    }
}

/// Remaining solid wall lengths `(fold_low, fold_high)` in `o`'s local along-wall direction for an
/// angled double door's folded leaves.
pub fn angled_door_fold_beyond(room: RoomDims, m: &OpeningMount, o: &RoomObject) -> (f64, f64) {
    let (s, cs) = o.clamped(room).yaw_rad().sin_cos();
    let local_along = match m.local_wall {
        Wall::Left | Wall::Right => [-s, cs],
        Wall::Front | Wall::Back => [cs, s],
    };
    let dot = local_along[0] * m.tangent[0] + local_along[1] * m.tangent[1];
    if dot >= 0.0 {
        m.beyond
    } else {
        (m.beyond.1, m.beyond.0)
    }
}

/// Whether `o` is a door standing against any wall (straight or angled), even if disabled.
pub fn is_standing_door(room: RoomDims, o: &RoomObject) -> bool {
    o.kind == ObjectKind::Door
        && (crate::openings::standing_wall(room, o).is_some() || angled_standing_mount(room, o).is_some())
}

/// Whether `o` is an active door, window, or wall opening mounted flush on any wall (straight or angled).
pub fn is_mounted_opening(room: RoomDims, o: &RoomObject) -> bool {
    if o.disabled || !o.kind.is_opening() {
        return false;
    }
    let on_axis = match o.kind {
        ObjectKind::Door => crate::openings::door_wall(room, o).is_some(),
        ObjectKind::Opening => crate::openings::wall_opening_wall(room, o).is_some(),
        ObjectKind::Window => crate::openings::window_wall(room, o).is_some(),
        _ => false,
    };
    on_axis || angled_opening_mount(room, o).is_some()
}

/// 3D oriented box `(lo, hi, yaw_rad)` of a door's doorway patch on either a straight or angled wall.
pub fn doorway_obb(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3], f64)> {
    if o.kind != ObjectKind::Door || o.disabled {
        return None;
    }
    if let Some((lo, hi)) = crate::openings::doorway_box(room, o) {
        return Some((lo, hi, 0.0));
    }
    let m = angled_opening_mount(room, o)?;
    let c = o.clamped(room);
    Some(m.patch_obb(0.0, door_top(room, &c)))
}

/// 3D oriented box `(lo, hi, yaw_rad)` of a doorless wall opening on either a straight or angled wall.
pub fn wall_opening_obb(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3], f64)> {
    if o.kind != ObjectKind::Opening || o.disabled {
        return None;
    }
    if let Some((lo, hi)) = crate::openings::wall_opening_box(room, o) {
        return Some((lo, hi, 0.0));
    }
    let m = angled_opening_mount(room, o)?;
    let c = o.clamped(room);
    Some(m.patch_obb(0.0, opening_top(room, &c)))
}

/// 3D oriented box `(lo, hi, yaw_rad)` of a window's glass on either a straight or angled wall.
pub fn window_obb(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3], f64)> {
    if o.kind != ObjectKind::Window || o.disabled {
        return None;
    }
    if let Some((lo, hi)) = crate::openings::window_box(room, o) {
        return Some((lo, hi, 0.0));
    }
    let m = angled_opening_mount(room, o)?;
    let (z0, z1) = window_z(room, o);
    Some(m.patch_obb(z0, z1))
}

/// Unified 3D oriented box `(lo, hi, yaw_rad)` for any active door, window, or wall opening on
/// either a straight or custom angled wall.
pub fn opening_obb(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3], f64)> {
    match o.kind {
        ObjectKind::Door => doorway_obb(room, o),
        ObjectKind::Opening => wall_opening_obb(room, o),
        ObjectKind::Window => window_obb(room, o),
        _ => None,
    }
}

/// 3D oriented box `(lo, hi, yaw_rad)` of an open single door's standing wooden leaf, on either a
/// straight or angled wall.
pub fn door_leaf_obb(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3], f64)> {
    if o.kind != ObjectKind::Door || o.disabled || !o.open || o.double_door {
        return None;
    }
    if let Some((lo, hi)) = crate::openings::door_leaf_box(room, o) {
        return Some((lo, hi, 0.0));
    }
    let m = angled_opening_mount(room, o)?;
    let c = o.clamped(room);
    let top = door_top(room, &c);
    let hinge_high = angled_door_hinge_high(&m, o);
    let s_leaf = if hinge_high { m.s1 - 0.5 * LEAF_THICKNESS_M } else { m.s0 + 0.5 * LEAF_THICKNESS_M };
    let [lx, ly] = m.point_at(s_leaf, 0.5 * m.depth);
    let ht = 0.5 * LEAF_THICKNESS_M;
    let hd = 0.5 * m.depth;
    Some(([lx - ht, ly - hd, 0.0], [lx + ht, ly + hd, top], m.yaw_rad))
}

/// The glass of an active window in a wall (straight or custom angled), with its drapes, for
/// first-reflection surface material lookup.
#[derive(Clone, Copy, Debug)]
pub struct WindowGlass {
    wall: Wall,
    seg: Option<WallSegment>,
    lo: [f64; 3],
    hi: [f64; 3],
    yaw_rad: f64,
    mat: &'static Material,
}

/// The glass of every active window in a wall (straight or custom angled) of `room`.
pub fn window_glass(room: RoomDims, objects: &[RoomObject]) -> Vec<WindowGlass> {
    objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Window && !o.disabled)
        .filter_map(|o| {
            let (lo, hi, yaw_rad) = window_obb(room, o)?;
            let mat = crate::openings::window_material(&o.window);
            if let Some(wall) = crate::openings::window_wall(room, o) {
                Some(WindowGlass { wall, seg: None, lo, hi, yaw_rad, mat })
            } else {
                let m = angled_opening_mount(room, o)?;
                Some(WindowGlass { wall: wall_from_slope(m.seg.side), seg: Some(m.seg), lo, hi, yaw_rad, mat })
            }
        })
        .collect()
}

/// What a reflection at `p` on wall segment `seg` bounces off where no panel takes it: a window's
/// glass/drapes (straight or angled), else bay glass, else the bare wall.
pub fn wall_material_at(room: RoomDims, glass: &[WindowGlass], seg: &WallSegment, p: Point3) -> &'static Material {
    let q = [p.x, p.y, p.z];
    if seg.is_axis() {
        let wall = wall_from_slope(seg.side);
        let across = if seg.is_constant_x() { 0 } else { 1 };
        let near = WALL_FLUSH_M + 0.025;
        let on = |g: &&WindowGlass| {
            (g.seg.is_none()
                && g.wall == wall
                && (0..3).all(|i| {
                    let slack = if i == across { near } else { 1e-3 };
                    q[i] >= g.lo[i] - slack && q[i] <= g.hi[i] + slack
                }))
                || (g.seg.is_some_and(|s| same_wall_segment(s, *seg))
                    && angled_window_patch_hit(g.lo, g.hi, g.yaw_rad, q))
        };
        if let Some(g) = glass.iter().find(on) {
            return g.mat;
        }
    } else if !seg.bay {
        if let Some(g) = glass.iter().find(|g| {
            g.seg.is_some_and(|s| same_wall_segment(s, *seg)) && angled_window_patch_hit(g.lo, g.hi, g.yaw_rad, q)
        }) {
            return g.mat;
        }
    }
    crate::openings::bay_glass_at(room, *seg, q).unwrap_or(&WALLS)
}

/// Whether point `p` on wall segment `seg` hits an angled window patch `(lo, hi, yaw_rad)`.
pub fn angled_window_patch_hit(lo: [f64; 3], hi: [f64; 3], yaw_rad: f64, p: [f64; 3]) -> bool {
    let near_z = 1e-3;
    if p[2] < lo[2] - near_z || p[2] > hi[2] + near_z {
        return false;
    }
    let (cx, cy) = (0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]));
    let (dx, dy) = (p[0] - cx, p[1] - cy);
    let (s, c) = yaw_rad.sin_cos();
    let lx = dx * c + dy * s;
    let ly = -dx * s + dy * c;
    let hw = 0.5 * (hi[0] - lo[0]);
    let hd = 0.5 * (hi[1] - lo[1]);
    let across_slack = WALL_FLUSH_M + 0.025;
    lx.abs() <= hw + 1e-3 && ly.abs() <= hd + across_slack
}

/// Find a clear wall-aligned placement for a new `Door`, `Window`, or `Opening` on a solid angled
/// wall segment (`!s.is_axis() && !s.bay`), avoiding existing openings when possible.
pub fn angled_opening_fallback(
    room: RoomDims,
    kind: ObjectKind,
    (w, d): (f64, f64),
    existing: &[RoomObject],
) -> Option<RoomObject> {
    let segs: Vec<WallSegment> = room.wall_segments().into_iter().filter(|s| !s.is_axis() && !s.bay).collect();
    if segs.is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    for seg in &segs {
        let len = seg.len();
        if len < 0.25 {
            continue;
        }
        for t in [0.5, 0.25, 0.75] {
            let px = seg.x0 + t * (seg.x1 - seg.x0);
            let py = seg.y0 + t * (seg.y1 - seg.y0);
            let base = RoomObject::sized(kind, px - 0.5 * w, py - 0.5 * d, w, d);
            if let Some(snapped) = base.snap_to_wall_segment(room, *seg) {
                if angled_standing_mount(room, &snapped).is_some() {
                    candidates.push(snapped);
                }
            }
        }
    }
    let clear = |cand: &RoomObject| {
        let Some(cm) = angled_standing_mount(room, cand) else { return false };
        !existing.iter().filter(|e| !e.disabled && e.kind.is_opening()).any(|e| {
            angled_standing_mount(room, e)
                .is_some_and(|em| same_wall_segment(cm.seg, em.seg) && cm.s0 < em.s1 - 1e-3 && cm.s1 > em.s0 + 1e-3)
        })
    };
    candidates.iter().copied().find(clear).or_else(|| candidates.into_iter().next())
}

/// Whether `(x, y, z)` on wall segment `seg` lies inside an open doorway or active wall opening
/// (works for both straight axis-aligned walls and custom angled polygon walls).
pub fn in_open_doorway_on(room: RoomDims, objects: &[RoomObject], seg: WallSegment, x: f64, y: f64, z: f64) -> bool {
    if seg.is_axis() && crate::openings::in_open_doorway(room, objects, wall_from_slope(seg.side), x, y, z) {
        return true;
    }
    if seg.bay {
        return false;
    }
    const EPS: f64 = WALL_FLUSH_M + 0.005;
    objects.iter().any(|o| {
        if o.disabled {
            return false;
        }
        let is_open_aperture = (o.kind == ObjectKind::Door && o.open) || o.kind == ObjectKind::Opening;
        if !is_open_aperture {
            return false;
        }
        let Some(m) = angled_opening_mount(room, o) else { return false };
        if !same_wall_segment(m.seg, seg) {
            return false;
        }
        let c = o.clamped(room);
        let top = if o.kind == ObjectKind::Opening { opening_top(room, &c) } else { door_top(room, &c) };
        let along = (x - seg.x0) * m.tangent[0] + (y - seg.y0) * m.tangent[1];
        z >= -EPS && z <= top + EPS && seg.signed_dist(x, y).abs() <= EPS && along >= m.s0 - EPS && along <= m.s1 + EPS
    })
}
