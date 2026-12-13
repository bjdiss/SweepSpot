//! Doors as part of the wall: the leaf when closed, an opening into the next room when open.
//!
//! A [`ObjectKind::Door`] is drawn as the floor its swing needs. Its doorway is the edge of that
//! area on the nearest wall it is flush with along its whole width ([`door_wall`]); a door in a
//! corner is in the front or back wall unless [`RoomObject::side_wall`] says the side wall. A door
//! that is not flush with one stretch of wall along its whole width is not a doorway. The doorway
//! is a thin patch on the wall, [`DOOR_HEIGHT_M`] high, handled like a wall-mounted treatment
//! panel:
//!
//! - **3D acoustics:** an obstacle box of [`DOOR`] (closed) or [`OPEN_DOORWAY`] (open), so rays
//!   that reach an open doorway leave the room, and no first reflection comes off it. An open
//!   single door also stands in the room: its leaf, at 90° to the wall at the hinged end of the
//!   doorway ([`door_hinge`]), is a thin panel of [`DOOR`] ([`door_leaf_box`]). The two leaves
//!   of an open double door fold flat against the wall, so they add nothing.
//! - **Bass:** extra modal damping by the same first-order perturbation as treatment
//!   ([`crate::treatment::apply_modal_damping`]), from the doorway's absorption *above* the wall
//!   it replaces. An open door is taken as a perfect absorber (α = 1, the open-window definition
//!   of the sabin) at every frequency. That is an upper bound in the bass: a doorway reflects
//!   part of a long wavelength, and the room next door couples to this one, changing its modes,
//!   which this model does not do. The planner says so in a tip.

use crate::acoustics::{Bands, Material, BANDS_HZ, DOOR, NB, OPEN_DOORWAY, WALLS};
use crate::planner::{ObjectKind, RoomObject, Wall};
use crate::room::{RoomDims, SlopeWall};
use crate::treatment::WALL_FLUSH_M;

/// Height of a doorway, m (a typical interior door is about 2.0–2.1 m).
pub const DOOR_HEIGHT_M: f64 = 2.0;
/// Thickness of the patch that stands for the doorway in the 3D scene, m.
const PATCH_DEPTH_M: f64 = 0.02;

/// How far a doorway's ends may reach past the ends of the wall segment it is on, m.
const ALONG_WALL_TOL_M: f64 = 0.01;

/// For each side `[left, right, front, back]` of the clamped door `c`, the span `(lo, hi)` along
/// the wall of the wall segment that edge lies on: flush with it, and with both ends of the edge
/// on that one segment (to within [`ALONG_WALL_TOL_M`]). `None` where the edge is on no wall, or
/// runs past the end of its wall (past an inner corner of an L or U room, for example).
fn wall_spans(room: RoomDims, c: &RoomObject) -> [Option<(f64, f64)>; 4] {
    let (x1, y1) = (c.x + c.w, c.y + c.d);
    let mut spans = [None; 4];
    for seg in room.wall_segments() {
        let (i, edge, lo, hi) = match seg.side {
            SlopeWall::Left => (0, c.x, c.y, y1),
            SlopeWall::Right => (1, x1, c.y, y1),
            SlopeWall::Front => (2, c.y, c.x, x1),
            SlopeWall::Back => (3, y1, c.x, x1),
        };
        let (s_lo, s_hi) = seg.span();
        let along = lo >= s_lo - ALONG_WALL_TOL_M && hi <= s_hi + ALONG_WALL_TOL_M;
        if (edge - seg.coord()).abs() <= WALL_FLUSH_M && along {
            spans[i] = Some((s_lo, s_hi));
        }
    }
    spans
}

/// The wall a door stands against, whether or not it is disabled: a side wall or the front or
/// back wall whose one segment its swing area is flush with along the area's whole edge, the one
/// for the door's half of the room first (left in the left half, front in the front half), then
/// the other (an inner wall of an L or U room can face either way from either half). In a corner,
/// where it is flush with a side wall and the front or back wall, [`RoomObject::side_wall`] picks.
pub fn standing_wall(room: RoomDims, o: &RoomObject) -> Option<Wall> {
    if o.kind != ObjectKind::Door {
        return None;
    }
    let c = o.clamped(room);
    let (cx, cy) = c.centre();
    let spans = wall_spans(room, &c);
    // Of a pair of facing walls, the first the door is flush with.
    let pick =
        |first: (usize, Wall), then: (usize, Wall)| spans[first.0].map(|_| first.1).or(spans[then.0].map(|_| then.1));
    let (left, right, front, back) = ((0, Wall::Left), (1, Wall::Right), (2, Wall::Front), (3, Wall::Back));
    let side = if cx > 0.5 * room.width { pick(right, left) } else { pick(left, right) };
    let end = if cy > 0.5 * room.length { pick(back, front) } else { pick(front, back) };
    if o.side_wall {
        side.or(end)
    } else {
        end.or(side)
    }
}

/// The wall a door's doorway is in: the wall it stands against ([`standing_wall`]), or `None`
/// for a disabled door or one that is not against a wall.
pub fn door_wall(room: RoomDims, o: &RoomObject) -> Option<Wall> {
    if o.disabled {
        return None;
    }
    standing_wall(room, o)
}

/// Whether a door is in a corner: flush with a side wall and with the front or back wall, so
/// [`RoomObject::side_wall`] picks which of the two its doorway is in.
pub fn door_in_corner(room: RoomDims, o: &RoomObject) -> bool {
    if o.kind != ObjectKind::Door {
        return false;
    }
    let spans = wall_spans(room, &o.clamped(room));
    (spans[0].is_some() || spans[1].is_some()) && (spans[2].is_some() || spans[3].is_some())
}

/// A door in a corner, moved to the other wall of the corner: [`RoomObject::side_wall`] switched,
/// and its width and depth swapped with the corner kept where it is, so the doorway keeps its
/// width. `None` for a door that is not in a corner. If the swapped door would not stand in the
/// same corner (it would run past the end of the other wall), its size and place are kept and
/// only `side_wall` is switched.
pub fn turned_in_corner(room: RoomDims, o: &RoomObject) -> Option<RoomObject> {
    if !door_in_corner(room, o) {
        return None;
    }
    let c = o.clamped(room);
    let spans = wall_spans(room, &c);
    let (right, back) = (spans[0].is_none(), spans[2].is_none());
    let switched = RoomObject { side_wall: !c.side_wall, ..c };
    let swapped = RoomObject {
        x: if right { c.x + c.w - c.d } else { c.x },
        y: if back { c.y + c.d - c.w } else { c.y },
        w: c.d,
        d: c.w,
        ..switched
    }
    .clamped(room);
    let same_corner = door_in_corner(room, &swapped) && standing_wall(room, &swapped) == standing_wall(room, &switched);
    Some(if same_corner { swapped } else { switched })
}

/// For a door against a wall ([`standing_wall`]), how much of that wall runs on past each end of
/// its doorway, m: `(low, high)`, at the left and right ends on the front or back wall, at the
/// front and back ends on a side wall. The plan folds an open double door's leaves into this.
pub fn wall_beyond_doorway(room: RoomDims, o: &RoomObject) -> Option<(f64, f64)> {
    let wall = standing_wall(room, o)?;
    let c = o.clamped(room);
    let i = wall as usize;
    let (s_lo, s_hi) = wall_spans(room, &c)[i]?;
    let (lo, hi) = if i <= 1 { (c.y, c.y + c.d) } else { (c.x, c.x + c.w) };
    Some(((lo - s_lo).max(0.0), (s_hi - hi).max(0.0)))
}

/// Whether the plan draws a door's leaf along a side wall: on the wall it stands against when it
/// has one (also when disabled), otherwise as [`RoomObject::side_wall`] says.
pub fn leaf_on_side_wall(room: RoomDims, o: &RoomObject) -> bool {
    match standing_wall(room, o) {
        Some(w) => matches!(w, Wall::Left | Wall::Right),
        None => o.side_wall,
    }
}

/// Where a door is hinged, as `(right, back)`: the corner of its swing area at the hinge, at the
/// right (`x` high) or left side, and the back (`y` high) or front side. One side is the wall the
/// doorway is in; along that wall the hinge is at the end nearer a corner of the room, or the
/// other end when [`RoomObject::hinge_flip`] is set (single doors only: a double door is hinged
/// at both ends).
pub fn door_hinge(room: RoomDims, o: &RoomObject) -> (bool, bool) {
    let (cx, cy) = o.clamped(room).centre();
    let (mut right, mut back) = (cx > 0.5 * room.width, cy > 0.5 * room.length);
    // Across the doorway the hinge is on its wall, which for an inner wall of an L or U room can
    // be on the far side from the nearer outer wall. A disabled door is drawn the same way.
    match standing_wall(room, o) {
        Some(Wall::Left) => right = false,
        Some(Wall::Right) => right = true,
        Some(Wall::Front) => back = false,
        Some(Wall::Back) => back = true,
        None => {}
    }
    if o.hinge_flip && !o.double_door {
        if leaf_on_side_wall(room, o) {
            back = !back;
        } else {
            right = !right;
        }
    }
    (right, back)
}

/// Thickness of a door leaf, m.
pub const LEAF_THICKNESS_M: f64 = 0.04;

/// Top of a doorway over the clamped door `c`: [`DOOR_HEIGHT_M`], or just under a lower ceiling.
fn door_top(room: RoomDims, c: &RoomObject) -> f64 {
    DOOR_HEIGHT_M.min(room.min_ceiling_over_rect(c.x, c.y, c.x + c.w, c.y + c.d) - 0.02).max(0.1)
}

/// 3D box `(lo, hi)` of the leaf of an open single door on a wall: at 90° to the wall, at the
/// hinged end of the doorway, reaching across the door's swing area. `None` for a closed door,
/// a double door (its leaves fold flat against the wall), or a door not on a wall.
pub fn door_leaf_box(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3])> {
    if !o.open || o.double_door {
        return None;
    }
    let wall = door_wall(room, o)?;
    let c = o.clamped(room);
    let (right, back) = door_hinge(room, o);
    let top = door_top(room, &c);
    let (x1, y1, t) = (c.x + c.w, c.y + c.d, LEAF_THICKNESS_M);
    let (lo, hi) = match wall {
        Wall::Front | Wall::Back => {
            let x0 = if right { x1 - t } else { c.x };
            ([x0, c.y], [x0 + t, y1])
        }
        Wall::Left | Wall::Right => {
            let y0 = if back { y1 - t } else { c.y };
            ([c.x, y0], [x1, y0 + t])
        }
    };
    Some(([lo[0], lo[1], 0.0], [hi[0], hi[1], top]))
}

/// 3D box `(lo, hi)` of a door's doorway patch on its wall, or `None` if it is not on a wall.
pub fn doorway_box(room: RoomDims, o: &RoomObject) -> Option<([f64; 3], [f64; 3])> {
    let wall = door_wall(room, o)?;
    let c = o.clamped(room);
    let top = door_top(room, &c);
    let (x1, y1) = (c.x + c.w, c.y + c.d);
    let (lo, hi) = match wall {
        Wall::Left => ([c.x, c.y], [c.x + PATCH_DEPTH_M, y1]),
        Wall::Right => ([x1 - PATCH_DEPTH_M, c.y], [x1, y1]),
        Wall::Front => ([c.x, c.y], [x1, c.y + PATCH_DEPTH_M]),
        Wall::Back => ([c.x, y1 - PATCH_DEPTH_M], [x1, y1]),
    };
    Some(([lo[0], lo[1], 0.0], [hi[0], hi[1], top]))
}

/// Whether `(x, y, z)` on `wall` lies in the doorway of an open door in `objects`: there is no
/// wall there to reflect from.
pub fn in_open_doorway(room: RoomDims, objects: &[RoomObject], wall: Wall, x: f64, y: f64, z: f64) -> bool {
    // The doorway patch starts at the door's edge, which may be up to `WALL_FLUSH_M` off the wall.
    const EPS: f64 = WALL_FLUSH_M + 0.005;
    objects.iter().filter(|o| o.open && door_wall(room, o) == Some(wall)).filter_map(|o| doorway_box(room, o)).any(
        |(lo, hi)| [x, y, z].iter().zip(lo.iter().zip(hi.iter())).all(|(&p, (&a, &b))| p >= a - EPS && p <= b + EPS),
    )
}

/// The material of a door's doorway: the leaf, or an opening.
pub fn door_material(o: &RoomObject) -> &'static Material {
    if o.open {
        &OPEN_DOORWAY
    } else {
        &DOOR
    }
}

/// Absorption coefficient of `alpha` (octave bands) at `f_hz`, linear in log-frequency between
/// band centres and held flat outside 125 Hz – 4 kHz.
pub fn band_alpha(alpha: &Bands, f_hz: f64) -> f64 {
    if !f_hz.is_finite() || f_hz <= BANDS_HZ[0] {
        return alpha[0];
    }
    for i in 0..NB - 1 {
        if f_hz <= BANDS_HZ[i + 1] {
            let w = (f_hz / BANDS_HZ[i]).log2();
            return alpha[i] * (1.0 - w) + alpha[i + 1] * w;
        }
    }
    alpha[NB - 1]
}

/// Low-frequency absorption a doorway adds to the room at `f_hz`: its own minus that of the
/// wall it replaces (the wall's share is already in the room's damping).
pub fn doorway_lf_alpha(o: &RoomObject, f_hz: f64) -> f64 {
    if o.kind != ObjectKind::Door {
        return 0.0;
    }
    (band_alpha(&door_material(o).alpha, f_hz) - band_alpha(&WALLS.alpha, f_hz)).max(0.0)
}

/// Whether any active, wall-mounted door in `objects` stands open.
pub fn any_open_door(room: RoomDims, objects: &[RoomObject]) -> bool {
    objects.iter().any(|o| o.open && door_wall(room, o).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door_at(room: RoomDims, x: f64, y: f64, open: bool) -> RoomObject {
        let mut o = RoomObject::new(ObjectKind::Door, x, y);
        o.open = open;
        o.clamped(room)
    }

    #[test]
    fn doorway_is_on_the_wall_the_plan_draws_it_on() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let back = door_at(room, 0.45, 6.0 - 0.45, false);
        assert_eq!(door_wall(room, &back), Some(Wall::Back));
        let (lo, hi) = doorway_box(room, &back).unwrap();
        assert!((hi[1] - 6.0).abs() < 1e-9 && hi[1] - lo[1] < 0.05);
        assert!((hi[2] - DOOR_HEIGHT_M).abs() < 1e-9);
        let front = door_at(room, 2.0, 0.45, false);
        assert_eq!(door_wall(room, &front), Some(Wall::Front));
        // In the middle of the room it is not a doorway.
        let middle = door_at(room, 2.0, 3.0, true);
        assert_eq!(door_wall(room, &middle), None);
        assert!(!any_open_door(room, &[middle]));
    }

    #[test]
    fn side_wall_doors_and_corners() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        // Halfway along the left and right walls.
        let left = door_at(room, 0.45, 3.0, false);
        assert_eq!(door_wall(room, &left), Some(Wall::Left));
        assert!(leaf_on_side_wall(room, &left));
        let (lo, hi) = doorway_box(room, &left).unwrap();
        assert!(lo[0].abs() < 1e-9 && hi[0] - lo[0] < 0.05 && hi[1] - lo[1] > 0.8);
        let right = door_at(room, 4.5 - 0.45, 3.0, false);
        assert_eq!(door_wall(room, &right), Some(Wall::Right));
        assert!((doorway_box(room, &right).unwrap().1[0] - 4.5).abs() < 1e-9);
        // In a corner: the front or back wall unless told the side wall.
        let mut corner = door_at(room, 4.5 - 0.45, 0.45, false);
        assert_eq!(door_wall(room, &corner), Some(Wall::Front));
        corner.side_wall = true;
        assert_eq!(door_wall(room, &corner), Some(Wall::Right));
        // Told the side wall but only flush with the back wall: the back wall.
        let mut back = door_at(room, 2.0, 6.0 - 0.45, false);
        back.side_wall = true;
        assert_eq!(door_wall(room, &back), Some(Wall::Back));
        assert!(!leaf_on_side_wall(room, &back));
        // On no wall, the drawing follows the setting.
        let mut middle = door_at(room, 2.0, 3.0, false);
        assert!(!leaf_on_side_wall(room, &middle));
        middle.side_wall = true;
        assert!(leaf_on_side_wall(room, &middle));
    }

    #[test]
    fn open_side_door_removes_the_first_reflection_there() {
        use crate::planner::{analyze, Layout, LayoutPreset};
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        let shut = analyze(&lay);
        let r = *shut.reflections.iter().find(|r| r.wall == Wall::Left).expect("a left-wall reflection");
        // A double door: open, it has no leaf standing in the room to block the path instead.
        let mut door = door_at(room, 0.45, r.y, false);
        door.side_wall = true;
        door.double_door = true;
        lay.objects = vec![door];
        let count = |lay: &Layout| analyze(lay).reflections.iter().filter(|r| r.wall == Wall::Left).count();
        let n_closed = count(&lay);
        lay.objects[0].open = true;
        assert!(in_open_doorway(room, &lay.objects, Wall::Left, 0.0, r.y, 1.0));
        assert!(!in_open_doorway(room, &lay.objects, Wall::Right, 4.5, r.y, 1.0));
        assert!(count(&lay) < n_closed, "{n_closed}");
        // The same anywhere in the distance from the wall that still counts as against it.
        for off in [0.02, 0.034] {
            lay.objects[0].x = off;
            assert_eq!(door_wall(room, &lay.objects[0]), Some(Wall::Left));
            assert!(in_open_doorway(room, &lay.objects, Wall::Left, 0.0, r.y, 1.0), "{off}");
            assert!(count(&lay) < n_closed, "{off}");
        }
    }

    #[test]
    fn the_3d_model_has_no_first_reflection_off_an_open_doorway() {
        use crate::acoustics::{simulate, SimOptions, Surface};
        use crate::planner::{analyze, Layout, LayoutPreset};
        use std::sync::atomic::AtomicBool;

        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        let r = *analyze(&lay).reflections.iter().find(|r| r.wall == Wall::Left).expect("a left-wall reflection");
        let mut door = door_at(room, 0.45, r.y, false);
        door.double_door = true;
        lay.objects = vec![door];
        let off_the_door = |lay: &Layout| {
            let a = simulate(lay, &SimOptions { rays: 1500, seed: 1 }, &AtomicBool::new(false)).unwrap();
            let found: Vec<&str> = a
                .speakers
                .iter()
                .flat_map(|s| &s.reflections)
                .filter(|r| matches!(r.surface, Surface::Object { index: 0, .. }))
                .map(|r| r.material)
                .collect();
            found
        };
        // Closed, the leaf in the doorway reflects; open, nothing does.
        assert!(off_the_door(&lay).contains(&DOOR.name));
        lay.objects[0].open = true;
        assert!(off_the_door(&lay).is_empty(), "{:?}", off_the_door(&lay));
    }

    #[test]
    fn open_door_absorbs_more_than_closed() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let closed = door_at(room, 0.45, 5.55, false);
        let open = door_at(room, 0.45, 5.55, true);
        for f in [40.0, 125.0, 1000.0] {
            assert!(doorway_lf_alpha(&open, f) > doorway_lf_alpha(&closed, f));
        }
        assert!((doorway_lf_alpha(&open, 60.0) - (1.0 - WALLS.alpha[0])).abs() < 1e-9);
        assert!(any_open_door(room, &[open]));
    }

    #[test]
    fn open_door_shortens_bass_decay_and_reverberation() {
        use crate::acoustics::{simulate, SimOptions};
        use crate::planner::{Layout, LayoutPreset};
        use crate::room::ModalModel;
        use std::sync::atomic::AtomicBool;

        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        let bass_rt = |objects: &[RoomObject]| {
            let mut m = ModalModel::new(room, 320.0, 0.4, 343.2);
            crate::treatment::apply_modal_damping(&mut m, objects);
            crate::treatment::effective_lf_rt60(&m)
        };
        let closed = [door_at(room, 0.45, 5.55, false)];
        let open = [door_at(room, 0.45, 5.55, true)];
        let (rt_bare, rt_closed, rt_open) = (bass_rt(&[]), bass_rt(&closed), bass_rt(&open));
        assert!(rt_closed <= rt_bare + 1e-9 && rt_open < rt_closed, "{rt_bare} {rt_closed} {rt_open}");

        let opts = SimOptions { rays: 1500, seed: 1 };
        let cancel = AtomicBool::new(false);
        lay.objects = closed.to_vec();
        let shut = simulate(&lay, &opts, &cancel).unwrap();
        lay.objects = open.to_vec();
        let ajar = simulate(&lay, &opts, &cancel).unwrap();
        // 1 kHz band: the open doorway absorbs what reaches it.
        assert!(ajar.rt60[3] < shut.rt60[3], "{:?} vs {:?}", ajar.rt60, shut.rt60);
    }

    #[test]
    fn doors_on_the_inner_walls_of_an_l_room() {
        use crate::room::{CutoutCorner, Footprint};
        // The cutout reaches past the middle both ways, so each inner wall is in the half of the
        // room the opposite outer wall is in.
        let room = RoomDims::new(6.0, 8.0, 2.6).with_footprint(Footprint::LShape {
            corner: CutoutCorner::FrontLeft,
            cut_width: 3.5,
            cut_length: 5.0,
        });
        // On the inner wall facing the back (y = 5): a doorway in a front wall, hinged on it.
        let mut d = door_at(room, 1.2, 5.45, true);
        assert_eq!(door_wall(room, &d), Some(Wall::Front));
        assert_eq!(door_hinge(room, &d), (false, false));
        let (lo, hi) = doorway_box(room, &d).unwrap();
        assert!((lo[1] - 5.0).abs() < 1e-9 && hi[1] - lo[1] < 0.05);
        let (lo, hi) = door_leaf_box(room, &d).unwrap();
        assert!((lo[0] - 0.75).abs() < 1e-9 && (lo[1] - 5.0).abs() < 1e-9 && (hi[1] - 5.9).abs() < 1e-9);
        assert!(any_open_door(room, &[d]));
        d.hinge_flip = true;
        assert_eq!(door_hinge(room, &d), (true, false));
        // On the inner wall facing right (x = 3.5): a doorway in a left wall, hinged on it.
        let side = door_at(room, 3.95, 2.0, false);
        assert_eq!(door_wall(room, &side), Some(Wall::Left));
        assert_eq!(door_hinge(room, &side), (false, false));
        assert!((doorway_box(room, &side).unwrap().0[0] - 3.5).abs() < 1e-9);
    }

    #[test]
    fn a_doorway_must_lie_on_one_stretch_of_wall() {
        use crate::room::{CutoutCorner, Footprint};
        // The inner front wall (y = 5) runs from x = 0 to 3.5.
        let room = RoomDims::new(6.0, 8.0, 2.6).with_footprint(Footprint::LShape {
            corner: CutoutCorner::FrontLeft,
            cut_width: 3.5,
            cut_length: 5.0,
        });
        // Past the inner corner (x 3.0 to 3.9): part of the doorway would open onto the floor.
        let past = door_at(room, 3.45, 5.45, true);
        assert_eq!(door_wall(room, &past), None);
        assert_eq!(standing_wall(room, &past), None);
        assert!(doorway_box(room, &past).is_none() && door_leaf_box(room, &past).is_none());
        assert!(!any_open_door(room, &[past]));
        assert!(wall_beyond_doorway(room, &past).is_none());
        // Up to the corner (x 2.6 to 3.5), or 5 mm past it: in the wall. 2 cm past: not.
        let up_to = door_at(room, 3.05, 5.45, false);
        assert_eq!(door_wall(room, &up_to), Some(Wall::Front));
        let (low, high) = wall_beyond_doorway(room, &up_to).unwrap();
        assert!((low - 2.6).abs() < 1e-9 && high.abs() < 1e-9);
        assert_eq!(door_wall(room, &door_at(room, 3.055, 5.45, false)), Some(Wall::Front));
        assert_eq!(door_wall(room, &door_at(room, 3.07, 5.45, false)), None);
        // In the corner of the inner front wall and the left wall (3 m long there), a 3.4 m
        // doorway does not fit the left wall: moved to it, the door keeps its size and place.
        let long = RoomObject::sized(ObjectKind::Door, 0.0, 5.0, 3.4, 0.9);
        assert_eq!(door_wall(room, &long), Some(Wall::Front));
        let turned = turned_in_corner(room, &long).unwrap();
        assert_eq!(turned, RoomObject { side_wall: true, ..long });
        assert_eq!(door_wall(room, &turned), Some(Wall::Left));
        // On the inner side wall (x = 3.5, y 0 to 5), past its end at y = 5: not in the wall.
        assert_eq!(door_wall(room, &door_at(room, 3.95, 4.5, false)), Some(Wall::Left));
        assert_eq!(door_wall(room, &door_at(room, 3.95, 4.9, false)), None);
    }

    #[test]
    fn corners_rotation_and_disabled_doors() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        assert!(door_in_corner(room, &door_at(room, 0.45, 0.45, false)));
        assert!(door_in_corner(room, &door_at(room, 4.05, 5.55, false)));
        assert!(!door_in_corner(room, &door_at(room, 2.25, 0.45, false)));
        assert!(!door_in_corner(room, &door_at(room, 0.45, 3.0, false)));
        assert!(!door_in_corner(room, &door_at(room, 2.25, 3.0, false)));
        // The wall beyond each end of a corner door's doorway: none at the corner.
        let corner = door_at(room, 0.45, 0.45, false);
        let (low, high) = wall_beyond_doorway(room, &corner).unwrap();
        assert!(low.abs() < 1e-9 && (high - 3.6).abs() < 1e-9);
        let mut side = corner;
        side.side_wall = true;
        let (low, high) = wall_beyond_doorway(room, &side).unwrap();
        assert!(low.abs() < 1e-9 && (high - 5.1).abs() < 1e-9);
        // Moved to the other wall of the corner, a door that is not square keeps its doorway
        // width and its corner.
        let mut wide = RoomObject::sized(ObjectKind::Door, 0.0, 0.0, 1.6, 0.9);
        wide.double_door = true;
        let (lo, hi) = doorway_box(room, &wide).unwrap();
        assert_eq!(door_wall(room, &wide), Some(Wall::Front));
        assert!(lo[0].abs() < 1e-9 && (hi[0] - 1.6).abs() < 1e-9);
        let turned = turned_in_corner(room, &wide).unwrap();
        assert_eq!(door_wall(room, &turned), Some(Wall::Left));
        assert_eq!((turned.x, turned.y, turned.w, turned.d), (0.0, 0.0, 0.9, 1.6));
        let (lo, hi) = doorway_box(room, &turned).unwrap();
        assert!(lo[1].abs() < 1e-9 && (hi[1] - 1.6).abs() < 1e-9);
        assert_eq!(turned_in_corner(room, &turned), Some(wide));
        let far = RoomObject::sized(ObjectKind::Door, 4.5 - 1.6, 6.0 - 0.9, 1.6, 0.9);
        assert_eq!(door_wall(room, &far), Some(Wall::Back));
        let turned = turned_in_corner(room, &far).unwrap();
        assert_eq!(door_wall(room, &turned), Some(Wall::Right));
        assert!((turned.x - 3.6).abs() < 1e-9 && (turned.y - 4.4).abs() < 1e-9);
        assert_eq!((turned.w, turned.d), (0.9, 1.6));
        // A square door only changes wall; away from a corner there is nothing to move.
        assert_eq!(turned_in_corner(room, &corner), Some(side));
        assert_eq!(turned_in_corner(room, &door_at(room, 2.25, 0.45, false)), None);
        assert_eq!(turned_in_corner(room, &door_at(room, 2.25, 3.0, false)), None);
        // Disabled: no doorway, but it still stands against its wall, hinged as before.
        let mut left = door_at(room, 0.45, 4.0, false);
        let hinge = door_hinge(room, &left);
        left.disabled = true;
        assert_eq!(door_wall(room, &left), None);
        assert!(doorway_box(room, &left).is_none());
        assert_eq!(standing_wall(room, &left), Some(Wall::Left));
        assert!(leaf_on_side_wall(room, &left));
        assert_eq!(door_hinge(room, &left), hinge);
    }

    #[test]
    fn hinge_side_and_the_open_leaf() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        // Front wall, left half: hinged at its left end (the end nearer the corner).
        let mut d = door_at(room, 1.0, 0.45, true);
        assert_eq!(door_hinge(room, &d), (false, false));
        let (lo, hi) = door_leaf_box(room, &d).unwrap();
        assert!((lo[0] - 0.55).abs() < 1e-9 && (hi[0] - lo[0] - LEAF_THICKNESS_M).abs() < 1e-9);
        assert!(lo[1].abs() < 1e-9 && (hi[1] - 0.9).abs() < 1e-9 && (hi[2] - DOOR_HEIGHT_M).abs() < 1e-9);
        // Flipped: hinged at the right end, the leaf with it.
        d.hinge_flip = true;
        assert_eq!(door_hinge(room, &d), (true, false));
        assert!((door_leaf_box(room, &d).unwrap().1[0] - 1.45).abs() < 1e-9);
        // Left wall, back half: the leaf lies across the room at the hinge's end of the doorway.
        let mut side = door_at(room, 0.45, 4.0, true);
        assert_eq!(door_hinge(room, &side), (false, true));
        let (lo, hi) = door_leaf_box(room, &side).unwrap();
        assert!((hi[1] - 4.45).abs() < 1e-9 && lo[0].abs() < 1e-9 && (hi[0] - 0.9).abs() < 1e-9);
        side.hinge_flip = true;
        assert_eq!(door_hinge(room, &side), (false, false));
        // No leaf when closed, for a double door, or off the walls.
        assert!(door_leaf_box(room, &door_at(room, 1.0, 0.45, false)).is_none());
        let mut double = door_at(room, 1.0, 0.45, true);
        double.double_door = true;
        assert!(door_leaf_box(room, &double).is_none());
        assert!(doorway_box(room, &double).is_some() && door_material(&double).alpha[0] == 1.0);
        assert!(door_leaf_box(room, &door_at(room, 2.0, 3.0, true)).is_none());
        // The 3D model and the planner's blocked-path check see the leaf, and only the leaf.
        assert_eq!(crate::acoustics::obstacle_box(room, &d), door_leaf_box(room, &d));
        assert!(crate::acoustics::obstacle_box(room, &double).is_none());
    }

    #[test]
    fn band_alpha_interpolates_and_holds() {
        let a = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        assert_eq!(band_alpha(&a, 50.0), 0.1);
        assert_eq!(band_alpha(&a, 8000.0), 0.6);
        assert!((band_alpha(&a, 250.0) - 0.2).abs() < 1e-12);
        let mid = band_alpha(&a, (125.0f64 * 250.0).sqrt());
        assert!((mid - 0.15).abs() < 1e-9);
    }
}
