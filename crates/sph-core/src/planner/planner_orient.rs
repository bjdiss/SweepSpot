//! Speaker orientation (main speaker toe-in/toe-out, wall-aligned subwoofers) and full-cabinet
//! footprint clamping against room walls, L/U cutouts, bays, sloped ceilings, and blocking objects.

use super::{left_of, ray_to_wall_in, unit, Dir, Layout, PlannedSpeaker, RoomObject, Wall, OBJECT_SPEAKER_GAP_M};
use crate::channels::Role;
use crate::room::{Point3, RoomDims, WallSegment};
use rustfft::num_complex::Complex64;

pub const MAIN_WIDTH_M: f64 = 0.22;
pub const TOE_MIN_DEG: f64 = -30.0;
pub const TOE_MAX_DEG: f64 = 60.0;
/// Stand-mount / bookshelf vertical tilt limits (wedges, tilted stands, brackets), degrees.
pub const BOOKSHELF_TILT_MIN_DEG: f64 = -20.0;
pub const BOOKSHELF_TILT_MAX_DEG: f64 = 20.0;
/// Floor-standing tower vertical tilt limits (angled plinth / floor-spike rake; half of bookshelf), degrees.
pub const TOWER_TILT_MIN_DEG: f64 = -10.0;
pub const TOWER_TILT_MAX_DEG: f64 = 10.0;

impl Wall {
    /// Unit 2D vector pointing toward this wall (`Back` = down `+y`, `Right` = `+x`, etc.).
    pub const fn dir(self) -> Dir {
        match self {
            Wall::Back => (0.0, 1.0),
            Wall::Right => (1.0, 0.0),
            Wall::Front => (0.0, -1.0),
            Wall::Left => (-1.0, 0.0),
        }
    }

    /// Next cardinal wall 90° clockwise in top-down plan coordinates (`+x` right, `+y` down).
    pub const fn cw(self) -> Self {
        match self {
            Wall::Back => Wall::Left,
            Wall::Left => Wall::Front,
            Wall::Front => Wall::Right,
            Wall::Right => Wall::Back,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Wall::Left => "left wall",
            Wall::Right => "right wall",
            Wall::Front => "front wall",
            Wall::Back => "back wall",
        }
    }
}

impl PlannedSpeaker {
    /// Cabinet width across the front baffle, m (subwoofers are square: `width == depth`).
    pub fn width(&self) -> f64 {
        if self.role.is_sub() {
            self.depth()
        } else {
            MAIN_WIDTH_M
        }
    }

    /// The four floor-plan corners of this speaker's cabinet given its unit 2D facing vector `dir`:
    /// `[front-left, front-right, rear-left, rear-right]`.
    pub fn cabinet_corners(&self, dir: Dir) -> [(f64, f64); 4] {
        let side = (-dir.1, dir.0);
        let (px, py) = (self.pos.x, self.pos.y);
        if self.role.is_sub() {
            let h = 0.5 * self.depth();
            let (fx, fy) = (dir.0 * h, dir.1 * h);
            let (sx, sy) = (side.0 * h, side.1 * h);
            [
                (px + fx - sx, py + fy - sy),
                (px + fx + sx, py + fy + sy),
                (px - fx - sx, py - fy - sy),
                (px - fx + sx, py - fy + sy),
            ]
        } else {
            let d = self.depth();
            let hw = 0.5 * self.width();
            let (bx, by) = (px - dir.0 * d, py - dir.1 * d);
            let (sx, sy) = (side.0 * hw, side.1 * hw);
            [(px - sx, py - sy), (px + sx, py + sy), (bx - sx, by - sy), (bx + sx, by + sy)]
        }
    }

    /// Height of the cabinet top above `pos.z`, m (half cube height for subs, above tweeter for mains).
    pub fn top_clearance(&self) -> f64 {
        if self.role.is_sub() {
            0.5 * self.depth()
        } else {
            super::MAIN_ABOVE_TWEETER_M
        }
    }

    /// Clamped explicit toe angle in degrees, if manual toe is set (mains only).
    pub fn clamped_toe_deg(&self) -> Option<f64> {
        if self.role.is_sub() {
            return None;
        }
        self.toe_deg.filter(|v| v.is_finite()).map(|v| v.clamp(TOE_MIN_DEG, TOE_MAX_DEG))
    }

    /// Physical vertical tilt range `(min_deg, max_deg)` for this speaker type.
    /// Bookshelf / stand-mount speakers tilt up to `±20°`; floor-standing towers get half (`±10°`).
    pub fn tilt_range(&self) -> (f64, f64) {
        if self.is_tower() {
            (TOWER_TILT_MIN_DEG, TOWER_TILT_MAX_DEG)
        } else {
            (BOOKSHELF_TILT_MIN_DEG, BOOKSHELF_TILT_MAX_DEG)
        }
    }

    /// Clamped explicit vertical tilt angle in degrees, if manual tilt is set (mains only).
    pub fn clamped_tilt_deg(&self) -> Option<f64> {
        if self.role.is_sub() {
            return None;
        }
        let (lo, hi) = self.tilt_range();
        self.tilt_deg.filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi))
    }
}

impl Layout {
    /// Unit 2D facing vector of speaker `idx` (respecting toe-in/toe-out for mains and wall
    /// alignment for subwoofers).
    pub fn speaker_dir_xy(&self, idx: usize) -> Dir {
        let Some(sp) = self.speakers.get(idx) else { return (0.0, 1.0) };
        speaker_dir_xy(super::safe_room(self.room), self.seat, self.mirror_axis(), sp)
    }

    /// Unit 3D acoustic aiming vector of speaker `idx` (for directivity & reflections).
    pub fn speaker_axis_3d(&self, idx: usize) -> (f64, f64, f64) {
        let Some(sp) = self.speakers.get(idx) else { return (0.0, 1.0, 0.0) };
        speaker_axis_3d(super::safe_room(self.room), self.seat, self.mirror_axis(), sp)
    }

    /// Effective horizontal toe angle of main speaker `idx`, degrees (`0°` = straight ahead,
    /// positive = toe-in, negative = toe-out).
    pub fn speaker_toe_deg(&self, idx: usize) -> f64 {
        let Some(sp) = self.speakers.get(idx) else { return 0.0 };
        speaker_toe_deg(self.seat, self.mirror_axis(), sp)
    }

    /// Effective vertical tilt angle of main speaker `idx`, degrees (`0°` = level, positive = up,
    /// negative = down). Clamped to the speaker type's physical range (bookshelf vs tower).
    pub fn speaker_tilt_deg(&self, idx: usize) -> f64 {
        let Some(sp) = self.speakers.get(idx) else { return 0.0 };
        speaker_tilt_deg(self.seat, sp)
    }

    /// Effective cardinal wall that subwoofer `idx` faces toward.
    pub fn sub_facing_wall(&self, idx: usize) -> Wall {
        let Some(sp) = self.speakers.get(idx) else { return Wall::Back };
        sub_facing_wall(super::safe_room(self.room), self.mirror_axis(), sp)
    }

    /// Acoustic bass-radiation position of speaker `idx` (for subwoofers, its oriented front
    /// baffle; for main speakers, `bass_pos()`).
    pub fn speaker_bass_pos(&self, idx: usize) -> Point3 {
        let Some(sp) = self.speakers.get(idx) else { return Point3::new(0.0, 0.0, 0.0) };
        speaker_bass_pos(super::safe_room(self.room), self.mirror_axis(), sp)
    }

    /// Wall and air clearance (m) directly in front of subwoofer `idx`'s driver baffle (`None` for mains).
    pub fn sub_driver_wall_gap(&self, idx: usize) -> Option<(Wall, f64)> {
        let sp = self.speakers.get(idx)?;
        if !sp.role.is_sub() {
            return None;
        }
        Some(sub_driver_wall_gap(super::safe_room(self.room), self.mirror_axis(), sp))
    }

    /// Clamp speaker `idx` so its full cabinet footprint stays inside the room walls (`gap = 0`).
    pub fn clamp_speaker(&mut self, idx: usize) {
        let axis = self.mirror_axis();
        let room = self.room.normalized();
        let seat = self.seat;
        if let Some(sp) = self.speakers.get_mut(idx) {
            sp.pos = clamp_speaker_pos(room, seat, axis, sp, 0.0);
        }
    }
}

/// Straight-ahead unit direction and inward-toe unit direction for a main speaker, given the
/// listener's snapped facing axis (`mirror_axis`).
fn main_toe_frame(seat: Point3, axis: Dir, sp: &PlannedSpeaker) -> (Dir, Dir) {
    let lv = left_of(axis);
    let rv = (-lv.0, -lv.1);
    match sp.role {
        Role::Left => ((-axis.0, -axis.1), rv),
        Role::Right => ((-axis.0, -axis.1), lv),
        Role::SurroundLeft => (rv, axis),
        Role::SurroundRight => (lv, axis),
        Role::RearLeft => (axis, rv),
        Role::RearRight => (axis, lv),
        Role::Center | Role::Other | Role::Sub => {
            let side = (sp.pos.x - seat.x) * rv.0 + (sp.pos.y - seat.y) * rv.1;
            ((-axis.0, -axis.1), if side > 0.05 { lv } else { rv })
        }
    }
}

/// Auto-selected cardinal wall a subwoofer faces toward: places its back against the nearest wall
/// so the front faces into the room. In corners (within 15 cm of two perpendicular walls), prefers
/// facing along the room's front-back listening axis (`axis`).
pub(super) fn auto_sub_facing_in(room: RoomDims, walls: &[WallSegment], axis: Dir, pos: Point3) -> Wall {
    let dist_behind = |w: Wall| {
        if room.is_rectangular() {
            match w {
                Wall::Back => pos.y.max(0.0),
                Wall::Front => (room.length - pos.y).max(0.0),
                Wall::Right => pos.x.max(0.0),
                Wall::Left => (room.width - pos.x).max(0.0),
            }
        } else {
            let d = w.dir();
            crate::room::ray_hit_walls_2d(walls, pos.x, pos.y, -d.0, -d.1)
                .or_else(|| walls.iter().map(|s| s.dist_xy(pos.x, pos.y)).reduce(f64::min).map(|t| (t, walls[0])))
                .map_or(f64::INFINITY, |(t, _)| t.max(0.0))
        }
    };
    let candidates = [Wall::Back, Wall::Front, Wall::Right, Wall::Left];
    let dists: [(Wall, f64); 4] = candidates.map(|w| (w, dist_behind(w)));
    let min_d = dists.iter().map(|&(_, d)| d).fold(f64::INFINITY, f64::min);
    dists
        .into_iter()
        .filter(|&(_, d)| d <= min_d + 0.15)
        .max_by(|&(wa, da), &(wb, db)| {
            let score = |w: Wall, d: f64| {
                let wd = w.dir();
                let align = (wd.0 * axis.0 + wd.1 * axis.1).abs();
                let toward_seat = -(wd.0 * axis.0 + wd.1 * axis.1);
                align * 10.0 + toward_seat * 0.5 - d * 2.0
            };
            score(wa, da).total_cmp(&score(wb, db))
        })
        .map_or(Wall::Back, |(w, _)| w)
}

pub fn auto_sub_facing(room: RoomDims, axis: Dir, pos: Point3) -> Wall {
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    auto_sub_facing_in(room, &walls, axis, pos)
}

pub(super) fn sub_facing_wall_in(room: RoomDims, walls: &[WallSegment], axis: Dir, sp: &PlannedSpeaker) -> Wall {
    sp.sub_facing.unwrap_or_else(|| auto_sub_facing_in(room, walls, axis, sp.pos))
}

/// Effective cardinal wall a subwoofer faces toward (respecting manual `sub_facing` or auto).
pub fn sub_facing_wall(room: RoomDims, axis: Dir, sp: &PlannedSpeaker) -> Wall {
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    sub_facing_wall_in(room, &walls, axis, sp)
}

/// Acoustic bass-radiation position of `sp` using precomputed room wall segments.
/// Subwoofers radiate from their oriented front driver baffle; main speakers radiate from `bass_pos()`.
pub(super) fn speaker_bass_pos_in(room: RoomDims, walls: &[WallSegment], axis: Dir, sp: &PlannedSpeaker) -> Point3 {
    if !sp.role.is_sub() {
        return sp.bass_pos();
    }
    let dir = sub_facing_wall_in(room, walls, axis, sp).dir();
    let half = 0.5 * sp.depth();
    let raw = Point3::new(sp.pos.x + dir.0 * half, sp.pos.y + dir.1 * half, sp.bass_z());
    room.clamp(raw, 0.005)
}

/// Acoustic bass-radiation position of `sp` inside `room`.
pub fn speaker_bass_pos(room: RoomDims, axis: Dir, sp: &PlannedSpeaker) -> Point3 {
    if !sp.role.is_sub() {
        return sp.bass_pos();
    }
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    speaker_bass_pos_in(room, &walls, axis, sp)
}

/// Wall and perpendicular air clearance (m) directly in front of a subwoofer's driver baffle.
pub(super) fn sub_driver_wall_gap_in(
    room: RoomDims,
    walls: &[WallSegment],
    axis: Dir,
    sp: &PlannedSpeaker,
) -> (Wall, f64) {
    let facing = sub_facing_wall_in(room, walls, axis, sp);
    let half = 0.5 * sp.depth();
    if room.is_rectangular() {
        let center_dist = match facing {
            Wall::Left => sp.pos.x,
            Wall::Right => room.width - sp.pos.x,
            Wall::Front => sp.pos.y,
            Wall::Back => room.length - sp.pos.y,
        };
        (facing, (center_dist - half).max(0.0))
    } else {
        let (hit_wall, t, _) = ray_to_wall_in(room, walls, sp.pos, facing.dir());
        (hit_wall, (t - half).max(0.0))
    }
}

/// Wall and perpendicular air clearance (m) directly in front of a subwoofer's driver baffle.
pub fn sub_driver_wall_gap(room: RoomDims, axis: Dir, sp: &PlannedSpeaker) -> (Wall, f64) {
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    sub_driver_wall_gap_in(room, &walls, axis, sp)
}

/// Minimum free-air clearance (m) in front of a subwoofer baffle before wall constriction loads it.
pub const fn sub_driver_free_gap_m(depth: f64) -> f64 {
    let g = 0.25 * depth;
    if g > 0.08 {
        g
    } else {
        0.08
    }
}

/// Complex radiation-loading factor for a front-firing subwoofer facing a rigid wall `wall_gap` m
/// in front of its baffle at frequency `f` (Hz), in the `e^{+jωt}` / `s = +jω` convention.
///
/// Above `sub_driver_free_gap_m(depth)` air escapes freely (`1 + 0j`). Closer to the wall, narrow
/// baffle-to-wall slit inertance adds first-order upper-bass roll-off and phase lag, plus
/// near-contact excursion/cavity choking below 4 cm.
#[inline]
pub fn sub_wall_loading_factor(f: f64, depth: f64, wall_gap: f64) -> Complex64 {
    let g_free = sub_driver_free_gap_m(depth);
    if wall_gap >= g_free {
        return Complex64::new(1.0, 0.0);
    }
    let g = wall_gap.max(0.0);
    let u = (1.0 - g / g_free).clamp(0.0, 1.0);
    let lp = Complex64::new(1.0, 0.0) / Complex64::new(1.0, u * u * (f / 60.0));
    let choke = if g < 0.04 {
        let s = (0.04 - g) / 0.04;
        crate::db_to_lin(-12.0 * s * s)
    } else {
        1.0
    };
    lp * choke
}

/// Unit 2D horizontal facing vector for any speaker (`sp`).
pub fn speaker_dir_xy(room: RoomDims, seat: Point3, axis: Dir, sp: &PlannedSpeaker) -> Dir {
    if sp.role.is_sub() {
        return sub_facing_wall(room, axis, sp).dir();
    }
    let (base, inward) = main_toe_frame(seat, axis, sp);
    if let Some(deg) = sp.clamped_toe_deg() {
        let rad = deg.to_radians();
        let (s, c) = rad.sin_cos();
        unit(base.0 * c + inward.0 * s, base.1 * c + inward.1 * s).unwrap_or(base)
    } else {
        unit(seat.x - sp.pos.x, seat.y - sp.pos.y).unwrap_or(base)
    }
}

/// Effective vertical tilt angle of a main speaker in degrees (`0°` = level, positive = tilted up,
/// negative = tilted down). When `tilt_deg` is `None`, auto-aims toward `seat.z` clamped to
/// [`PlannedSpeaker::tilt_range`] (`±20°` for bookshelf/stand-mount, `±10°` for floor-standing tower).
pub fn speaker_tilt_deg(seat: Point3, sp: &PlannedSpeaker) -> f64 {
    if sp.role.is_sub() {
        return 0.0;
    }
    if let Some(deg) = sp.clamped_tilt_deg() {
        return deg;
    }
    let (lo, hi) = sp.tilt_range();
    let dxy = (seat.x - sp.pos.x).hypot(seat.y - sp.pos.y);
    let dz = seat.z - sp.pos.z;
    if dxy <= 1e-9 && dz.abs() <= 1e-9 {
        0.0
    } else {
        dz.atan2(dxy).to_degrees().clamp(lo, hi)
    }
}

/// Unit 3D acoustic aiming vector for any speaker (`sp`), combining horizontal toe with vertical
/// tilt (`speaker_tilt_deg`, which auto-aims at ear height within the speaker's tilt range when
/// `tilt_deg` is `None`).
pub fn speaker_axis_3d(room: RoomDims, seat: Point3, axis: Dir, sp: &PlannedSpeaker) -> (f64, f64, f64) {
    let dir = speaker_dir_xy(room, seat, axis, sp);
    if sp.role.is_sub() {
        return (dir.0, dir.1, 0.0);
    }
    let (s, c) = speaker_tilt_deg(seat, sp).to_radians().sin_cos();
    (dir.0 * c, dir.1 * c, s)
}

/// Effective horizontal toe angle of a main speaker in degrees (`0°` = straight ahead, positive =
/// toe-in toward centre, negative = toe-out away from centre).
pub fn speaker_toe_deg(seat: Point3, axis: Dir, sp: &PlannedSpeaker) -> f64 {
    if let Some(deg) = sp.clamped_toe_deg() {
        return deg;
    }
    let (base, inward) = main_toe_frame(seat, axis, sp);
    let aim = unit(seat.x - sp.pos.x, seat.y - sp.pos.y).unwrap_or(base);
    let fwd = aim.0 * base.0 + aim.1 * base.1;
    let side = aim.0 * inward.0 + aim.1 * inward.1;
    side.atan2(fwd).to_degrees().clamp(-180.0, 180.0)
}

/// Sample points around a speaker cabinet's perimeter (4 corners + 4 edge midpoints), used to keep
/// the full cabinet footprint inside walls — including around concave L/U inner corners.
pub(super) fn cabinet_perimeter(sp: &PlannedSpeaker, dir: Dir) -> [(f64, f64); 8] {
    let [fl, fr, rl, rr] = sp.cabinet_corners(dir);
    let mid = |a: (f64, f64), b: (f64, f64)| (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
    [fl, fr, rl, rr, mid(fl, fr), mid(rl, rr), mid(fl, rl), mid(fr, rr)]
}

/// Clamp `sp.pos` so its reference point stays at least `0.05.max(wall_gap)` inside the room AND
/// its entire oriented cabinet footprint stays at least `wall_gap` inside every wall (outer,
/// inner L/U, and angled bay walls).
pub fn clamp_speaker_pos(room: RoomDims, seat: Point3, axis: Dir, sp: &PlannedSpeaker, wall_gap: f64) -> Point3 {
    let room = room.normalized();
    let gap = wall_gap.max(0.0);
    let ref_gap = gap.max(0.05);
    let mut p = room.clamp(sp.pos, ref_gap);
    let walls = room.wall_segments();
    let mut probe = *sp;
    for _ in 0..12 {
        probe.pos = p;
        let dir = speaker_dir_xy(room, seat, axis, &probe);
        let pts = cabinet_perimeter(&probe, dir);
        let mut worst_dist = f64::INFINITY;
        let mut worst_pt = (p.x, p.y);
        for (qx, qy) in pts {
            let d = room.signed_wall_distance_xy_in(&walls, qx, qy);
            if d < worst_dist {
                worst_dist = d;
                worst_pt = (qx, qy);
            }
        }
        if worst_dist >= gap - 1e-6 {
            break;
        }
        let target_gap = gap + 1e-5;
        let clamped_q = room.clamp(Point3::new(worst_pt.0, worst_pt.1, p.z), target_gap);
        let dx = clamped_q.x - worst_pt.0;
        let dy = clamped_q.y - worst_pt.1;
        if dx.hypot(dy) < 1e-9 {
            break;
        }
        p.x += dx;
        p.y += dy;
        p = room.clamp(p, ref_gap);
    }
    p
}

/// Whether the cabinet of `sp` fits inside the room (2 cm clear of every wall, including inner L/U
/// walls, and under any sloped/gable/attic roof across the full oriented cabinet footprint).
pub(super) fn cabinet_fits_oriented(room: RoomDims, seat: Point3, axis: Dir, sp: &PlannedSpeaker) -> bool {
    const GAP: f64 = 0.02;
    let walls = room.wall_segments();
    let dir = speaker_dir_xy(room, seat, axis, sp);
    let pts = cabinet_perimeter(sp, dir);
    let walls_ok = pts.iter().all(|&(x, y)| room.signed_wall_distance_xy_in(&walls, x, y) >= GAP - 1e-9);
    if !walls_ok {
        return false;
    }
    if room.is_flat() {
        return true;
    }
    let top_z = sp.pos.z + sp.top_clearance();
    let under_roof = |x: f64, y: f64| room.ceiling_height_at(x, y) >= top_z + GAP - 1e-9;
    under_roof(sp.pos.x, sp.pos.y) && sp.cabinet_corners(dir).iter().all(|&(x, y)| under_roof(x, y))
}

#[cfg(test)]
pub(super) fn cabinet_fits(room: RoomDims, seat: Point3, sp: &PlannedSpeaker) -> bool {
    cabinet_fits_oriented(room, seat, (0.0, -1.0), sp)
}

/// `sp`'s position moved just far enough that its cabinet fits ([`cabinet_fits_oriented`]), if the
/// room allows.
pub(super) fn fit_cabinet_oriented(room: RoomDims, seat: Point3, axis: Dir, sp: &PlannedSpeaker) -> Point3 {
    const GAP: f64 = 0.021;
    let mut probe = *sp;
    probe.pos = clamp_speaker_pos(room, seat, axis, sp, GAP);
    if !room.is_flat() {
        for _ in 0..8 {
            let dir = speaker_dir_xy(room, seat, axis, &probe);
            let mut worst = 0.0;
            let mut wx = probe.pos.x;
            let mut wy = probe.pos.y;
            let top_z = probe.pos.z + probe.top_clearance();
            for (cx, cy) in std::iter::once((probe.pos.x, probe.pos.y)).chain(probe.cabinet_corners(dir)) {
                let def = (top_z + GAP) - room.ceiling_height_at(cx, cy);
                if def > worst {
                    worst = def;
                    wx = cx;
                    wy = cy;
                }
            }
            if worst <= 0.0 {
                break;
            }
            let (gx, gy) = room.ceiling_gradient_at(wx, wy);
            let g2 = gx * gx + gy * gy;
            if g2 <= 1e-9 {
                break;
            }
            let step = (worst / g2) * 1.02;
            probe.pos.x += gx * step;
            probe.pos.y += gy * step;
            probe.pos = clamp_speaker_pos(room, seat, axis, &probe, GAP);
        }
    }
    probe.pos
}

#[cfg(test)]
pub(super) fn fit_cabinet(room: RoomDims, seat: Point3, sp: &PlannedSpeaker) -> Point3 {
    fit_cabinet_oriented(room, seat, (0.0, -1.0), sp)
}

/// Whether `sp`'s cabinet/stand keeps clear of every active blocking object at `sp.support_z()`.
pub(super) fn speaker_clear_of_objects(
    room: RoomDims,
    objects: &[RoomObject],
    seat: Point3,
    axis: Dir,
    sp: &PlannedSpeaker,
) -> bool {
    let p = sp.pos;
    let sup_z = sp.support_z();
    // The floor each blocking object takes up, worked out once for all the points below.
    let blocking: Vec<RoomObject> =
        objects.iter().filter(|o| o.blocks_speaker_at(sup_z)).map(|o| crate::mounting::occupied(room, o)).collect();
    let clear = |x: f64, y: f64, r: f64| blocking.iter().all(|o| o.gap(x, y) >= r - 1e-9);
    if sp.role.is_sub() {
        return clear(p.x, p.y, (0.5 * sp.depth()).max(OBJECT_SPEAKER_GAP_M));
    }
    let d = sp.depth();
    let u = speaker_dir_xy(room, seat, axis, sp);
    [0.0, 0.5, 1.0].iter().all(|&t| clear(p.x - u.0 * d * t, p.y - u.1 * d * t, OBJECT_SPEAKER_GAP_M))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::{analyze, LayoutPreset, SpeakerKind, SUB_SIZE_M, TOWER_DEPTH_M};

    fn living_room() -> RoomDims {
        RoomDims::new(4.5, 6.0, 2.6)
    }

    #[test]
    fn full_cabinet_wall_clamping_keeps_all_corners_inside_room() {
        let room = living_room();
        let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
        let axis = lay.mirror_axis();

        lay.speakers[0].pos = Point3::new(0.05, 0.05, 1.0);
        lay.speakers[0].toe_deg = Some(30.0);
        lay.speakers[1].kind = SpeakerKind::Tower;
        lay.speakers[1].pos = Point3::new(3.5, 0.05, 1.0);
        lay.speakers[1].toe_deg = Some(0.0);
        lay.speakers[2].pos = Point3::new(0.05, 0.05, 0.3);

        lay.clamp_into_room();

        for (i, sp) in lay.speakers.iter().enumerate() {
            let dir = lay.speaker_dir_xy(i);
            for (cx, cy) in sp.cabinet_corners(dir) {
                let d = room.signed_wall_distance_xy(cx, cy);
                assert!(d >= -1e-4, "speaker {i} corner ({cx:.3}, {cy:.3}) escaped wall: d={d:.4}");
            }
        }
        assert!(lay.speakers[1].pos.y >= TOWER_DEPTH_M - 1e-4, "tower y={}", lay.speakers[1].pos.y);
        assert!(lay.speakers[2].pos.x >= 0.5 * SUB_SIZE_M - 1e-4, "sub x={}", lay.speakers[2].pos.x);
        assert!(lay.speakers[2].pos.y >= 0.5 * SUB_SIZE_M - 1e-4, "sub y={}", lay.speakers[2].pos.y);

        let l_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(crate::room::Footprint::LShape {
            corner: crate::room::CutoutCorner::BackRight,
            cut_width: 2.0,
            cut_length: 2.0,
        });
        let mut l_sp = PlannedSpeaker::new(Role::Sub, Point3::new(3.1, 4.1, 0.3));
        l_sp.pos = clamp_speaker_pos(l_room, Point3::new(2.0, 3.0, 1.1), axis, &l_sp, 0.0);
        let dir = speaker_dir_xy(l_room, Point3::new(2.0, 3.0, 1.1), axis, &l_sp);
        for (cx, cy) in l_sp.cabinet_corners(dir) {
            assert!(
                l_room.signed_wall_distance_xy(cx, cy) >= -1e-4,
                "L-room sub corner ({cx:.3}, {cy:.3}) clipped wall"
            );
        }
    }

    #[test]
    fn speaker_toe_and_sub_wall_alignment_and_reflection_directivity() {
        let room = living_room();
        let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
        lay.speakers[0].pos = Point3::new(0.75, 0.9, 1.0);
        lay.speakers[1].pos = Point3::new(room.width - 0.75, 0.9, 1.0);
        lay.seat = Point3::new(room.width * 0.5, 3.6, 1.0);

        let dir_l_auto = lay.speaker_dir_xy(0);
        let to_seat = unit(lay.seat.x - lay.speakers[0].pos.x, lay.seat.y - lay.speakers[0].pos.y).unwrap();
        assert!((dir_l_auto.0 - to_seat.0).abs() < 1e-9 && (dir_l_auto.1 - to_seat.1).abs() < 1e-9);
        assert!(lay.speaker_toe_deg(0) > 20.0 && lay.speaker_toe_deg(0) < 35.0);

        lay.seat.x = 2.6;
        lay.speakers[0].toe_deg = Some(0.0);
        lay.speakers[1].toe_deg = Some(0.0);
        assert!((lay.speaker_dir_xy(0).0).abs() < 1e-9 && (lay.speaker_dir_xy(0).1 - 1.0).abs() < 1e-9);
        assert!((lay.speaker_dir_xy(1).0).abs() < 1e-9 && (lay.speaker_dir_xy(1).1 - 1.0).abs() < 1e-9);

        lay.seat.x = room.width * 0.5;
        lay.speakers[0].toe_deg = Some(15.0);
        lay.speakers[1].toe_deg = Some(15.0);
        let dl = lay.speaker_dir_xy(0);
        let dr = lay.speaker_dir_xy(1);
        assert!((dl.0 + dr.0).abs() < 1e-9 && (dl.1 - dr.1).abs() < 1e-9 && dl.0 > 0.25);

        lay.speakers[0].toe_deg = Some(-15.0);
        lay.speakers[1].toe_deg = Some(-15.0);
        assert!(lay.speaker_dir_xy(0).0 < -0.25 && lay.speaker_dir_xy(1).0 > 0.25);

        let side_refl_db = |toe: Option<f64>| {
            let mut l = lay.clone();
            l.speakers[0].toe_deg = toe;
            l.speakers[1].toe_deg = toe;
            analyze(&l).reflections.iter().find(|r| r.speaker == 0 && r.wall == Wall::Left).unwrap().level_db
        };
        let db_out = side_refl_db(Some(-15.0));
        let db_straight = side_refl_db(Some(0.0));
        let db_in = side_refl_db(Some(30.0));
        assert!(
            db_out > db_straight && db_straight > db_in,
            "expected toe-out ({db_out:.2}) > straight ({db_straight:.2}) > toe-in ({db_in:.2})"
        );

        lay.speakers[2].sub_facing = None;
        lay.speakers[2].pos = Point3::new(0.4, 0.4, 0.3);
        assert_eq!(lay.sub_facing_wall(2), Wall::Back);
        lay.speakers[2].pos = Point3::new(0.4, 3.0, 0.3);
        assert_eq!(lay.sub_facing_wall(2), Wall::Right);
        lay.speakers[2].pos = Point3::new(room.width - 0.4, 3.0, 0.3);
        assert_eq!(lay.sub_facing_wall(2), Wall::Left);
        lay.speakers[2].pos = Point3::new(2.2, room.length - 0.4, 0.3);
        assert_eq!(lay.sub_facing_wall(2), Wall::Front);

        lay.speakers[2].sub_facing = Some(Wall::Back.cw());
        assert_eq!(lay.sub_facing_wall(2), Wall::Left);
        assert_eq!(Wall::Left.cw(), Wall::Front);
        assert_eq!(Wall::Front.cw(), Wall::Right);
        assert_eq!(Wall::Right.cw(), Wall::Back);

        lay.speakers[0].toe_deg = Some(-12.0);
        lay.speakers[2].sub_facing = Some(Wall::Right);
        let json = serde_json::to_string(&lay).unwrap();
        let back: Layout = serde_json::from_str(&json).unwrap();
        assert_eq!(back.speakers[0].toe_deg, Some(-12.0));
        assert_eq!(back.speakers[2].sub_facing, Some(Wall::Right));
        let legacy = json.replace(",\"toe_deg\":-12.0", "").replace(",\"sub_facing\":\"Right\"", "");
        let old: Layout = serde_json::from_str(&legacy).unwrap();
        assert_eq!(old.speakers[0].toe_deg, None);
        assert_eq!(old.speakers[2].sub_facing, None);
    }

    #[test]
    fn speaker_tilt_bookshelf_vs_tower_limits_auto_axis_and_serde() {
        let room = living_room();
        let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
        // Low speaker (0.50 m) aimed toward higher ears (1.35 m) at ~2.0 m distance -> ~23.0° natural pitch.
        lay.speakers[0].pos = Point3::new(1.2, 1.0, 0.50);
        lay.speakers[1].pos = Point3::new(3.3, 1.0, 0.50);
        lay.seat = Point3::new(2.25, 2.7, 1.35);

        // Bookshelf (StandMount) range is ±20°; Tower range is ±10° (half).
        assert_eq!(lay.speakers[0].tilt_range(), (BOOKSHELF_TILT_MIN_DEG, BOOKSHELF_TILT_MAX_DEG));
        lay.speakers[1].kind = SpeakerKind::Tower;
        assert_eq!(lay.speakers[1].tilt_range(), (TOWER_TILT_MIN_DEG, TOWER_TILT_MAX_DEG));
        const { assert!(TOWER_TILT_MAX_DEG <= BOOKSHELF_TILT_MAX_DEG * 0.5) };

        // Auto tilt clamps to each speaker type's physical limit.
        assert!((lay.speaker_tilt_deg(0) - BOOKSHELF_TILT_MAX_DEG).abs() < 1e-9);
        assert!((lay.speaker_tilt_deg(1) - TOWER_TILT_MAX_DEG).abs() < 1e-9);

        // Manual tilt clamps independently per type and updates 3D unit axis accurately.
        lay.speakers[0].tilt_deg = Some(16.0);
        lay.speakers[1].tilt_deg = Some(16.0);
        assert!((lay.speaker_tilt_deg(0) - 16.0).abs() < 1e-9);
        assert!((lay.speaker_tilt_deg(1) - TOWER_TILT_MAX_DEG).abs() < 1e-9);

        lay.speakers[0].tilt_deg = Some(-18.0);
        lay.speakers[1].tilt_deg = Some(-18.0);
        assert!((lay.speaker_tilt_deg(0) - (-18.0)).abs() < 1e-9);
        assert!((lay.speaker_tilt_deg(1) - TOWER_TILT_MIN_DEG).abs() < 1e-9);

        let ax_book = lay.speaker_axis_3d(0);
        let ax_tower = lay.speaker_axis_3d(1);
        assert!(((ax_book.0 * ax_book.0 + ax_book.1 * ax_book.1 + ax_book.2 * ax_book.2) - 1.0).abs() < 1e-12);
        assert!(((ax_tower.0 * ax_tower.0 + ax_tower.1 * ax_tower.1 + ax_tower.2 * ax_tower.2) - 1.0).abs() < 1e-12);
        assert!((ax_book.2 - (-18.0_f64).to_radians().sin()).abs() < 1e-12);
        assert!((ax_tower.2 - TOWER_TILT_MIN_DEG.to_radians().sin()).abs() < 1e-12);

        // Level (0°) produces strictly horizontal axis.
        lay.speakers[0].tilt_deg = Some(0.0);
        assert!(lay.speaker_axis_3d(0).2.abs() < 1e-12);

        // Subwoofers ignore tilt completely.
        lay.speakers[2].tilt_deg = Some(10.0);
        assert_eq!(lay.speakers[2].clamped_tilt_deg(), None);
        assert_eq!(lay.speaker_tilt_deg(2), 0.0);
        assert!(lay.speaker_axis_3d(2).2.abs() < 1e-12);

        // JSON roundtrip & backward compatibility without tilt_deg.
        lay.speakers[0].tilt_deg = Some(11.0);
        let json = serde_json::to_string(&lay).unwrap();
        let back: Layout = serde_json::from_str(&json).unwrap();
        assert_eq!(back.speakers[0].tilt_deg, Some(11.0));
        let legacy = json.replace(",\"tilt_deg\":11.0", "");
        let old: Layout = serde_json::from_str(&legacy).unwrap();
        assert_eq!(old.speakers[0].tilt_deg, None);
    }
}
