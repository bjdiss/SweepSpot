//! Bay window controls for the Room planner: adding, moving and sizing a bay, its glass, and
//! the shapes the plan draws for it.

use super::{commit_room, parse_len, Controller};
use crate::{AppWindow, BayLine, BayPoly, BayRect, Planner};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use sph_core::planner::Drapes;
use sph_core::room::{
    bay_xy, Bay, RoomDims, SlopeWall, BAY_END_GAP_M, BAY_OPENING_MARGIN_M, MAX_BAY_DEPTH_M, MAX_BAY_HEAD_GAP_M,
    MAX_BAY_SILL_M, MIN_BAY_DEPTH_M, MIN_BAY_FRONT_M, MIN_BAY_OPENING_M,
};
use sph_core::units;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Largest room side the planner allows, m.
const MAX_SIDE_M: f64 = 15.0;

/// `r` made `delta` m longer across `wall` (a bay's depth is part of the overall size).
fn grow_across(mut r: RoomDims, wall: SlopeWall, delta: f64) -> RoomDims {
    match wall {
        SlopeWall::Front | SlopeWall::Back => r.length = (r.length + delta).clamp(1.5, MAX_SIDE_M),
        SlopeWall::Left | SlopeWall::Right => r.width = (r.width + delta).clamp(1.5, MAX_SIDE_M),
    }
    r
}

/// `b` with its depth limited so that the room, whose main room is `main` across `b`'s wall,
/// stays within [`MAX_SIDE_M`]; `None` when not even the shallowest bay fits.
fn fit_depth(b: Bay, main: f64) -> Option<Bay> {
    let max = MAX_SIDE_M - main;
    (max >= MIN_BAY_DEPTH_M).then_some(Bay { depth: b.depth.min(max), ..b })
}

/// The main room's size across `wall`, m.
fn main_across(r: RoomDims, wall: SlopeWall) -> f64 {
    let [x0, y0, x1, y1] = r.main_box();
    match wall {
        SlopeWall::Front | SlopeWall::Back => y1 - y0,
        SlopeWall::Left | SlopeWall::Right => x1 - x0,
    }
}

fn valid(r: RoomDims) -> Option<RoomDims> {
    let r = r.normalized();
    r.is_valid().then_some(r)
}

/// Add a bay (the room grows by its depth so the main room keeps its size) or take it away (the
/// room shrinks back). A bay comes back as `last`, the one last taken away (trimmed to fit if the
/// room has changed since), or else as a new one in the back wall. The bay is made shallower if
/// the room would pass [`MAX_SIDE_M`], and none is added if no bay fits.
pub(super) fn apply_bay_toggle(cur: RoomDims, on: bool, last: Option<Bay>) -> Option<RoomDims> {
    match (on, cur.bay) {
        (true, None) => last.into_iter().chain([Bay::new(SlopeWall::Back)]).find_map(|b| {
            let b = fit_depth(b, main_across(cur, b.wall))?;
            valid(grow_across(cur, b.wall, b.depth).with_bay(Some(b)))
        }),
        (false, Some(b)) => valid(grow_across(cur, b.wall, -b.depth).with_bay(None)),
        _ => None,
    }
}

/// The tip of the switch that adds a bay to `room`: it names the wall the bay will come on (as
/// [`apply_bay_toggle`] adds it: the wall of the bay last taken away, `last`, if that bay still
/// fits, else the back wall), or says that no bay fits.
pub(super) fn bay_add_tip(room: RoomDims, last: Option<Bay>) -> String {
    match apply_bay_toggle(room, true, last).and_then(|r| r.bay) {
        Some(b) => {
            format!("Add a bay window in the {} wall (the room grows by its depth)", b.wall.name().to_lowercase())
        }
        None => "No bay window fits: the room is at its largest size".to_string(),
    }
}

/// Move the bay to `wall`, centred, keeping the main room's size (the bay is made shallower if
/// the room would pass [`MAX_SIDE_M`] across the new wall).
pub(super) fn apply_bay_wall(cur: RoomDims, wall: SlopeWall) -> Option<RoomDims> {
    let b = cur.bay?;
    if b.wall == wall {
        return None;
    }
    let moved = fit_depth(Bay { wall, offset: 0.0, ..b }, main_across(cur, wall))?;
    let r = grow_across(grow_across(cur, b.wall, -b.depth), wall, moved.depth);
    valid(r.with_bay(Some(moved)))
}

/// A bay size typed in the panel: 0 opening, 1 front pane, 2 depth (the room grows or shrinks
/// with it), 3 offset along the wall, 4 sill, 5 gap from the top of the glass to the ceiling.
/// The opening and offset take only what fits on the stretch of wall the bay sits on (beside
/// any L or U cutout on that wall), at least [`BAY_END_GAP_M`] from each end.
pub(super) fn apply_bay_field(cur: RoomDims, field: i32, text: &str) -> Option<RoomDims> {
    let cur = cur.normalized();
    let mut b = cur.bay?;
    let [along, across] = bay_xy(b.wall, cur.width, cur.length);
    let ((p0, p1), _) = cur.bay_stretch()?;
    let mut r = cur;
    match field {
        0 => {
            let max = (p1 - p0 - 2.0 * BAY_END_GAP_M).min((along - BAY_OPENING_MARGIN_M).max(MIN_BAY_OPENING_M));
            b.opening = parse_len(text, b.opening, MIN_BAY_OPENING_M.min(max), max)?;
        }
        1 => b.front = parse_len(text, b.front, MIN_BAY_FRONT_M, b.opening)?,
        2 => {
            let max = (MAX_SIDE_M - (across - b.depth)).clamp(MIN_BAY_DEPTH_M, MAX_BAY_DEPTH_M);
            let depth = parse_len(text, b.depth, MIN_BAY_DEPTH_M, max)?;
            r = grow_across(r, b.wall, depth - b.depth);
            b.depth = depth;
        }
        3 => {
            // Anywhere along the wall where the whole opening fits on one stretch of it (beside
            // a cutout, on either side): refused where it would be moved or trimmed to fit.
            let half = 0.5 * along - BAY_END_GAP_M - 0.5 * b.opening;
            let offset = parse_len(text, b.offset, -half.max(0.0) - 1e-6, half.max(0.0) + 1e-6)?;
            let kept = cur.with_bay(Some(Bay { offset, ..b })).normalized().bay?;
            if (kept.offset - offset).abs() > 1e-6 || (kept.opening - b.opening).abs() > 1e-9 {
                return None;
            }
            b.offset = kept.offset;
        }
        4 => b.glass.sill = parse_len(text, b.glass.sill, 0.0, MAX_BAY_SILL_M)?,
        5 => b.head_gap = parse_len(text, b.head_gap, 0.0, MAX_BAY_HEAD_GAP_M)?,
        _ => return None,
    }
    valid(r.with_bay(Some(b)))
}

/// Push the bay's state and what the plan draws for it.
pub(super) fn push_bay(p: &Planner, r: RoomDims) {
    let [mx0, my0, mx1, my1] = r.main_box();
    p.set_main_x0(mx0 as f32);
    p.set_main_y0(my0 as f32);
    p.set_main_x1(mx1 as f32);
    p.set_main_y1(my1 as f32);
    let r = r.normalized();
    let [right, back, corner] = resize_handles(r);
    p.set_handle_right_x(right[0] as f32);
    p.set_handle_right_y(right[1] as f32);
    p.set_handle_back_x(back[0] as f32);
    p.set_handle_back_y(back[1] as f32);
    p.set_handle_corner_x(corner[0] as f32);
    p.set_handle_corner_y(corner[1] as f32);
    let (wings, covers, lines) = bay_shapes(r);
    p.set_bay_wings(ModelRc::new(VecModel::from(wings)));
    p.set_bay_covers(ModelRc::new(VecModel::from(covers)));
    p.set_bay_lines(ModelRc::new(VecModel::from(lines)));
    p.set_has_bay(r.bay.is_some());
    let Some(b) = r.bay else {
        p.set_bay_info(SharedString::default());
        return;
    };
    p.set_bay_wall(b.wall.index() as i32);
    p.set_bay_opening_text(units::field(b.opening).into());
    p.set_bay_front_text(units::field(b.front).into());
    p.set_bay_depth_text(units::field(b.depth).into());
    p.set_bay_offset_text(units::field(b.offset).into());
    p.set_bay_sill_text(units::field(b.glass.sill).into());
    p.set_bay_gap_text(units::field(b.head_gap).into());
    p.set_bay_double(b.glass.double);
    p.set_bay_drapes(b.glass.drapes as i32);
    p.set_bay_drapes_closed(b.glass.drapes_closed);
    let main_area = (mx1 - mx0) * (my1 - my0);
    let bay_area =
        (r.floor_area() - main_area + r.cutout_rect().map_or(0.0, |[a, b, c, d]| (c - a) * (d - b))).max(0.0);
    let area =
        if units::imperial() { format!("{:.0} sq ft", bay_area * 10.76391) } else { format!("{bay_area:.2} m²") };
    let glass = bay_glass(r)
        .map_or("no glass (the gap leaves none)".to_string(), |(z0, z1)| format!("glass {} high", units::len(z1 - z0)));
    p.set_bay_info(
        format!(
            "Side panes at {:.0}° to the wall · {area} of floor · {glass}. Width and length above are the main room's.",
            b.side_angle_deg()
        )
        .into(),
    );
}

/// Where the plan's wall resize handles go, m, as `[right wall, back wall, back-right corner]`:
/// the middle of the main room's right and back walls and its back-right corner. Where a bay's
/// opening takes the middle of the right or back wall, that handle goes on the middle of the
/// bay's front pane instead.
fn resize_handles(r: RoomDims) -> [[f64; 2]; 3] {
    let [mx0, my0, mx1, my1] = r.main_box();
    let mut right = [mx1, 0.5 * (my0 + my1)];
    let mut back = [0.5 * (mx0 + mx1), my1];
    if let (Some(b), Some(q)) = (r.bay, r.bay_outline()) {
        // The opening runs from q[0] to q[3] and the front pane from q[1] to q[2].
        let inside = |v: f64, a: f64, b: f64| v > a.min(b) && v < a.max(b);
        match b.wall {
            SlopeWall::Right if inside(right[1], q[0][1], q[3][1]) => right = [q[1][0], 0.5 * (q[1][1] + q[2][1])],
            SlopeWall::Back if inside(back[0], q[0][0], q[3][0]) => back = [0.5 * (q[1][0] + q[2][0]), q[1][1]],
            _ => {}
        }
    }
    [right, back, [mx1, my1]]
}

/// Bottom and top of the bay's glass above the floor, m, measured in the bay (under its flat
/// ceiling) at the middle of its outline; `None` without a bay or when the gap leaves no glass.
fn bay_glass(r: RoomDims) -> Option<(f64, f64)> {
    let q = r.bay_outline()?;
    let (cx, cy) = (0.25 * q.iter().map(|p| p[0]).sum::<f64>(), 0.25 * q.iter().map(|p| p[1]).sum::<f64>());
    sph_core::openings::bay_glass_z(r, cx, cy)
}

/// What the plan draws for the bay of the normalized room `r`.
fn bay_shapes(r: RoomDims) -> (Vec<BayPoly>, Vec<BayRect>, Vec<BayLine>) {
    let (Some(b), Some(q)) = (r.bay, r.bay_outline()) else { return Default::default() };
    let f = |v: f64| v as f32;
    let wings = r
        .bay_wings()
        .into_iter()
        .map(|w| BayPoly {
            ax: f(w[0][0]),
            ay: f(w[0][1]),
            bx: f(w[1][0]),
            by: f(w[1][1]),
            cx: f(w[2][0]),
            cy: f(w[2][1]),
            dx: f(w[3][0]),
            dy: f(w[3][1]),
        })
        .collect();
    // Outer wall along the bay's side: the two side walls across its strip and the whole outer
    // wall there, each padded outward.
    let fb = matches!(b.wall, SlopeWall::Front | SlopeWall::Back);
    let perp_of = |p: [f64; 2], fb: bool| if fb { p[1] } else { p[0] };
    let along_of = |p: [f64; 2]| if fb { p[0] } else { p[1] };
    let (m, e) = (perp_of(q[0], fb), perp_of(q[1], fb));
    let end = if fb { r.width } else { r.length };
    let out = |pad: &mut [bool; 4]| match b.wall {
        SlopeWall::Left => pad[0] = true,
        SlopeWall::Right => pad[1] = true,
        SlopeWall::Front => pad[2] = true,
        SlopeWall::Back => pad[3] = true,
    };
    // Pads `[l, r, t, b]` at the start and end of the wall's run.
    let (start_pad, end_pad) = if fb { (0, 1) } else { (2, 3) };
    let rect = |a0: f64, a1: f64, p0: f64, p1: f64, pads: &[usize]| {
        let mut pad = [false; 4];
        for &i in pads {
            pad[i] = true;
        }
        out(&mut pad);
        let (x0, x1, y0, y1) = if fb { (a0, a1, p0.min(p1), p0.max(p1)) } else { (p0.min(p1), p0.max(p1), a0, a1) };
        BayRect {
            x0: f(x0),
            y0: f(y0),
            x1: f(x1),
            y1: f(y1),
            pad_l: pad[0],
            pad_r: pad[1],
            pad_t: pad[2],
            pad_b: pad[3],
        }
    };
    // The whole outer wall along the bay's side goes: beside the bay there is no room, and the
    // front pane is drawn as glass like the side panes.
    let covers = vec![
        rect(0.0, 0.0, m, e, &[start_pad]),
        rect(end, end, m, e, &[end_pad]),
        rect(0.0, end, e, e, &[start_pad, end_pad]),
    ];
    // Walls: what is left of the main room's wall on the bay's line; glass: the three panes.
    let lines = r
        .wall_segments()
        .into_iter()
        .filter(|s| {
            s.bay
                || (s.is_axis()
                    && (perp_of([s.x0, s.y0], fb) - m).abs() < 1e-6
                    && (perp_of([s.x1, s.y1], fb) - m).abs() < 1e-6)
        })
        .map(|s| {
            // How far a wall end's faces run past it, in wall thicknesses (inner, outer): into the
            // corner where it meets another wall; along the glass pane's slant at the bay's opening
            // (the pane leaves the opening's corner `q[0]` toward `q[1]`, or `q[3]` toward `q[2]`).
            let end = |x: f64, y: f64| -> (f32, f32) {
                for (corner, next) in [(q[0], q[1]), (q[3], q[2])] {
                    if (corner[0] - x).hypot(corner[1] - y) < 1e-6 {
                        let run = (along_of(next) - along_of(corner)).abs();
                        let rise = (perp_of(next, fb) - perp_of(corner, fb)).abs().max(1e-6);
                        return (0.0, (run / rise) as f32);
                    }
                }
                (1.0, 1.0)
            };
            let (lo, hi) =
                if (s.x0, s.y0) <= (s.x1, s.y1) { ((s.x0, s.y0), (s.x1, s.y1)) } else { ((s.x1, s.y1), (s.x0, s.y0)) };
            let ((lo_in, lo_out), (hi_in, hi_out)) =
                if s.bay { ((0.0, 0.0), (0.0, 0.0)) } else { (end(lo.0, lo.1), end(hi.0, hi.1)) };
            BayLine { x0: f(s.x0), y0: f(s.y0), x1: f(s.x1), y1: f(s.y1), glass: s.bay, lo_in, lo_out, hi_in, hi_out }
        })
        .collect();
    (wings, covers, lines)
}

/// Apply `f` to the room as one undo step (nothing if the planner has gone).
fn edit(ctrl: &Weak<RefCell<Controller>>, f: impl FnOnce(RoomDims) -> Option<RoomDims>) {
    let Some(ctrl) = ctrl.upgrade() else { return };
    let cur = ctrl.borrow().layout.room;
    commit_room(&ctrl, f(cur));
}

/// Change the bay's glass or drapes as one undo step.
fn edit_glass(ctrl: &Weak<RefCell<Controller>>, f: impl FnOnce(&mut Bay)) {
    edit(ctrl, |r| {
        let mut b = r.bay?;
        f(&mut b);
        valid(r.with_bay(Some(b)))
    });
}

/// Wire the bay's callbacks.
pub(super) fn connect_bay_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    let w = || Rc::downgrade(ctrl);
    p.on_bay_toggled({
        let w = w();
        move |on| {
            let Some(ctrl) = w.upgrade() else { return };
            let (cur, last) = {
                let mut c = ctrl.borrow_mut();
                let last = c.last_bay;
                // Remember the bay being taken away, to bring it back the same.
                if !on && c.layout.room.bay.is_some() {
                    c.last_bay = c.layout.room.bay;
                }
                (c.layout.room, last)
            };
            // (The room's patch also sets the switch's tip for the new room.)
            commit_room(&ctrl, apply_bay_toggle(cur, on, last));
        }
    });
    p.on_bay_wall_chosen({
        let w = w();
        move |i| edit(&w, |r| apply_bay_wall(r, SlopeWall::from_index(i.clamp(0, 3) as usize)))
    });
    p.on_bay_field_entered({
        let w = w();
        move |field, text| edit(&w, |r| apply_bay_field(r, field, text.as_str()))
    });
    p.on_bay_double_toggled({
        let w = w();
        move || edit_glass(&w, |b| b.glass.double = !b.glass.double)
    });
    p.on_bay_drapes_chosen({
        let w = w();
        move |i| edit_glass(&w, |b| b.glass.drapes = Drapes::from_index(i))
    });
    p.on_bay_drapes_closed_toggled({
        let w = w();
        move || edit_glass(&w, |b| b.glass.drapes_closed = !b.glass.drapes_closed)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bay_edits_keep_the_main_room_and_follow_the_wall() {
        let room = RoomDims::new(4.5, 6.0, 2.5);
        let on = apply_bay_toggle(room, true, None).unwrap();
        assert!((on.length - 6.6).abs() < 1e-9 && on.main_box() == [0.0, 0.0, 4.5, 6.0]);
        let left = apply_bay_wall(on, SlopeWall::Left).unwrap();
        assert!((left.width - 5.1).abs() < 1e-9 && (left.length - 6.0).abs() < 1e-9);
        assert_eq!(left.main_box(), [0.6, 0.0, 5.1, 6.0]);
        let deeper = apply_bay_field(left, 2, "0.9").unwrap();
        assert!((deeper.width - 5.4).abs() < 1e-9 && (deeper.bay.unwrap().depth - 0.9).abs() < 1e-9);
        let narrow = apply_bay_field(deeper, 0, "1.0").unwrap();
        let b = narrow.bay.unwrap();
        assert!((b.opening - 1.0).abs() < 1e-9 && b.front <= b.opening + 1e-9);
        let shifted = apply_bay_field(narrow, 3, "-0.3").unwrap();
        assert!((shifted.bay.unwrap().offset + 0.3).abs() < 1e-9);
        let off = apply_bay_toggle(narrow, false, None).unwrap();
        assert!(off.bay.is_none() && (off.width - 4.5).abs() < 1e-9 && off.is_rectangular());
        // Turned back on, the bay taken away returns as it was, trimmed to fit if too wide.
        assert_eq!(apply_bay_toggle(off, true, narrow.bay).unwrap(), narrow);
        let wide = apply_bay_toggle(off, true, Some(Bay { opening: 9.0, ..narrow.bay.unwrap() })).unwrap();
        assert!(wide.bay.unwrap().wall == SlopeWall::Left && wide.bay.unwrap().opening < 6.0);
        // The plan's shapes: two wings, three wall covers, the wall stubs and three panes.
        let (wings, covers, lines) = bay_shapes(on.normalized());
        assert_eq!((wings.len(), covers.len()), (2, 3));
        assert_eq!(lines.iter().filter(|l| l.glass).count(), 3);
        assert_eq!(lines.iter().filter(|l| !l.glass).count(), 2);
        // Each stretch of wall beside the bay runs on into the corner at its outer end, and at the
        // opening its outer face follows the glass: the default bay's side panes run 0.5 m along
        // the wall over 0.6 m out.
        for l in lines.iter().filter(|l| !l.glass) {
            let (corner, opening) = if l.lo_in == 1.0 {
                ((l.lo_in, l.lo_out), (l.hi_in, l.hi_out))
            } else {
                ((l.hi_in, l.hi_out), (l.lo_in, l.lo_out))
            };
            assert_eq!(corner, (1.0, 1.0), "{l:?}");
            assert!(opening.0 == 0.0 && (opening.1 - 0.5 / 0.6).abs() < 1e-5, "{l:?}");
        }
    }

    #[test]
    fn resize_handles_sit_on_the_main_rooms_walls_or_the_bays_front_pane() {
        let near = |a: [[f64; 2]; 3], b: [[f64; 2]; 3]| {
            a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9)
        };
        let room = RoomDims::new(4.5, 6.0, 2.5);
        assert!(near(resize_handles(room), [[4.5, 3.0], [2.25, 6.0], [4.5, 6.0]]));
        // The default back bay (opening x 1.05 to 3.45, front pane 1.55 to 2.95, 0.6 m deep)
        // takes the middle of the back wall: that handle goes on the front pane. The corner
        // handle stays at the main room's corner, not in the blank area beside the bay.
        let on = apply_bay_toggle(room, true, None).unwrap().normalized();
        assert!(near(resize_handles(on), [[4.5, 3.0], [2.25, 6.6], [4.5, 6.0]]));
        // Moved 1 m right (front pane 2.55 to 3.95): the handle follows the front pane.
        let moved = apply_bay_field(on, 3, "1.0").unwrap().normalized();
        assert!(near(resize_handles(moved), [[4.5, 3.0], [3.25, 6.6], [4.5, 6.0]]));
        // A 1 m opening at x 3.25 to 4.25 leaves the middle of the back wall as wall.
        let narrow = apply_bay_field(apply_bay_field(on, 0, "1.0").unwrap(), 3, "1.5").unwrap().normalized();
        assert!(near(resize_handles(narrow), [[4.5, 3.0], [2.25, 6.0], [4.5, 6.0]]));
        // A right bay takes the middle of the right wall; a left bay moves the main room right.
        let right = apply_bay_wall(on, SlopeWall::Right).unwrap().normalized();
        assert!(near(resize_handles(right), [[5.1, 3.0], [2.25, 6.0], [4.5, 6.0]]));
        let left = apply_bay_wall(on, SlopeWall::Left).unwrap().normalized();
        assert!(near(resize_handles(left), [[5.1, 3.0], [2.85, 6.0], [5.1, 6.0]]));
    }

    #[test]
    fn the_add_tip_names_the_wall_the_bay_comes_back_on() {
        let room = RoomDims::new(4.5, 6.0, 2.5);
        assert_eq!(bay_add_tip(room, None), "Add a bay window in the back wall (the room grows by its depth)");
        let left = Bay::new(SlopeWall::Left);
        assert!(bay_add_tip(room, Some(left)).contains("in the left wall"));
        // A remembered left bay that no longer fits across a 15 m wide room comes back on the
        // back wall, and the tip says so; with no room for any bay, it says that.
        let wide = RoomDims::new(15.0, 6.0, 2.5);
        assert!(bay_add_tip(wide, Some(left)).contains("in the back wall"));
        assert!(bay_add_tip(RoomDims::new(15.0, 15.0, 2.5), Some(left)).starts_with("No bay window fits"));
        // That is the wall turning the bay on uses.
        let on = apply_bay_toggle(RoomDims::new(4.5, 6.0, 2.5), true, Some(left)).unwrap();
        assert_eq!(on.bay.unwrap().wall, SlopeWall::Left);
    }

    #[test]
    fn bay_near_the_size_limit_is_made_shallower_and_the_main_room_kept() {
        // No room for any bay past a 15 m main room: nothing is added.
        assert_eq!(apply_bay_toggle(RoomDims::new(4.5, 15.0, 2.5), true, None), None);
        // 14.7 m leaves 0.3 m for the default 0.6 m bay; turning it off gives the 14.7 m back.
        let main = RoomDims::new(4.5, 14.7, 2.5);
        let on = apply_bay_toggle(main, true, None).unwrap();
        assert!((on.bay.unwrap().depth - 0.3).abs() < 1e-9 && (on.length - 15.0).abs() < 1e-9);
        assert!((on.main_box()[3] - 14.7).abs() < 1e-9);
        let off = apply_bay_toggle(on, false, None).unwrap();
        assert!((off.length - 14.7).abs() < 1e-9 && (off.width - 4.5).abs() < 1e-9);
        // A remembered 3 m bay on a 13 m main room comes back 2 m deep.
        let last = Bay { depth: 3.0, ..Bay::new(SlopeWall::Back) };
        let on = apply_bay_toggle(RoomDims::new(4.5, 13.0, 2.5), true, Some(last)).unwrap();
        assert!((on.bay.unwrap().depth - 2.0).abs() < 1e-9 && (on.main_box()[3] - 13.0).abs() < 1e-9);
        let off = apply_bay_toggle(on, false, None).unwrap();
        assert!((off.length - 13.0).abs() < 1e-9);
        // Moved to a wall across a 14.8 m main width, the bay is cut to 0.2 m.
        let wide = apply_bay_toggle(RoomDims::new(14.8, 6.0, 2.5), true, None).unwrap();
        let side = apply_bay_wall(wide, SlopeWall::Right).unwrap();
        assert!((side.bay.unwrap().depth - 0.2).abs() < 1e-9 && (side.width - 15.0).abs() < 1e-9);
        assert_eq!(side.main_box(), [0.0, 0.0, 14.8, 6.0]);
        assert!((side.length - 6.0).abs() < 1e-9);
        // Across a 15 m main width there is no room: the bay stays where it was.
        let full = apply_bay_toggle(RoomDims::new(15.0, 6.0, 2.5), true, None).unwrap();
        assert_eq!(apply_bay_wall(full, SlopeWall::Left), None);
    }

    #[test]
    fn bay_glass_is_measured_under_the_bays_ceiling() {
        use sph_core::room::Ceiling;
        // Sloped ceiling, low (2.2 m) at the back, 3.4 m at the front; default back bay.
        let room = RoomDims::new(4.5, 6.0, 2.2)
            .with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Front, high_height: 3.4 });
        let on = apply_bay_toggle(room, true, None).unwrap().normalized();
        let b = on.bay.unwrap();
        let [x0, _, x1, y1] = on.main_box();
        // The bay's flat ceiling is the main room's height at its opening, 2.2 m at the back wall.
        let bay_ceiling = on.ceiling_height_at(0.5 * (x0 + x1), y1 + 0.5 * b.depth);
        assert!((bay_ceiling - 2.2).abs() < 1e-6, "{bay_ceiling}");
        let (z0, z1) = bay_glass(on).unwrap();
        assert!(z0.abs() < 1e-9 && (z1 - (bay_ceiling - b.head_gap)).abs() < 1e-9, "{z1}");
        // Not the glass the main room's centre would give (its ceiling there is 2.8 m).
        assert!(z1 < on.ceiling_height_at(0.5 * (x0 + x1), 0.5 * y1) - b.head_gap - 0.5);
    }

    #[test]
    fn panel_values_describe_the_bay_that_is_built_beside_a_cutout() {
        use sph_core::room::{CutoutCorner, Footprint};
        // L room with a 2.5 m wide cutout at the front left; the default bay on the front wall
        // fits on the 2.0 m stretch of wall beside the cutout.
        let room = RoomDims {
            footprint: Footprint::LShape { corner: CutoutCorner::FrontLeft, cut_width: 2.5, cut_length: 2.0 },
            ..RoomDims::new(4.5, 6.0, 2.5)
        };
        let on = apply_bay_wall(apply_bay_toggle(room, true, None).unwrap(), SlopeWall::Front).unwrap();
        // The panel shows the normalized room's bay (push_bay normalizes before reading it).
        let r = on.normalized();
        let b = r.bay.unwrap();
        let q = r.bay_outline().unwrap();
        assert!((b.opening - (q[3][0] - q[0][0])).abs() < 1e-9, "{b:?} {q:?}");
        assert!((b.front - (q[2][0] - q[1][0])).abs() < 1e-9, "{b:?} {q:?}");
        assert!(q[0][0] >= 2.5 - 1e-9 && b.opening < 2.0);
        let [x0, _, x1, _] = r.main_box();
        assert!((b.offset - (0.5 * (q[0][0] + q[3][0]) - 0.5 * (x0 + x1))).abs() < 1e-9, "{b:?}");
        let angle = (q[1][1] - q[0][1]).abs().atan2(q[1][0] - q[0][0]).to_degrees();
        assert!((b.side_angle_deg() - angle).abs() < 1e-6, "{angle}");
    }

    #[test]
    fn opening_and_offset_fields_take_only_what_fits_beside_a_cutout() {
        use sph_core::room::{CutoutCorner, Footprint};
        // 4.5 m front wall with a 2.5 m cutout at its left end: the front bay sits on the 2.0 m
        // of wall from x = 2.5 to 4.5, so its opening is at most 1.9 m.
        let room = RoomDims {
            footprint: Footprint::LShape { corner: CutoutCorner::FrontLeft, cut_width: 2.5, cut_length: 2.0 },
            ..RoomDims::new(4.5, 6.0, 2.5)
        };
        let on = apply_bay_wall(apply_bay_toggle(room, true, None).unwrap(), SlopeWall::Front).unwrap();
        assert_eq!(on.bay_stretch().map(|(s, _)| s), Some((2.5, 4.5)));
        for text in ["2.0", "3.0", "4.0"] {
            assert_eq!(apply_bay_field(on, 0, text), None, "{text}");
        }
        let widest = apply_bay_field(on, 0, "1.9").unwrap().bay.unwrap();
        assert!((widest.opening - 1.9).abs() < 1e-9);
        // A 1.0 m opening: its centre can be from 0.8 m to 1.7 m right of the wall's middle.
        let narrow = apply_bay_field(on, 0, "1.0").unwrap();
        for text in ["0.0", "-1.0", "0.75", "1.75", "2.0"] {
            assert_eq!(apply_bay_field(narrow, 3, text), None, "{text}");
        }
        for (text, want) in [("0.8", 0.8), ("1.2", 1.2), ("1.7", 1.7)] {
            let b = apply_bay_field(narrow, 3, text).unwrap().bay.unwrap();
            assert!((b.offset - want).abs() < 1e-9 && (b.opening - 1.0).abs() < 1e-9, "{text}: {b:?}");
        }
        // Beside a centred 1.6 m notch in a 5.2 m front wall the bay can go on either stretch
        // (1.8 m each), but not across the notch.
        let u = RoomDims {
            footprint: Footprint::UShape {
                side: SlopeWall::Front,
                notch_width: 1.6,
                notch_depth: 1.5,
                notch_offset: 0.0,
            },
            ..RoomDims::new(5.2, 6.0, 2.5)
        };
        let u = apply_bay_field(
            apply_bay_wall(apply_bay_toggle(u, true, None).unwrap(), SlopeWall::Front).unwrap(),
            0,
            "1.0",
        )
        .unwrap();
        for (text, want) in [("-1.6", -1.6), ("1.6", 1.6), ("-2.05", -2.05), ("2.05", 2.05)] {
            let b = apply_bay_field(u, 3, text).unwrap().bay.unwrap();
            assert!((b.offset - want).abs() < 1e-6 && (b.opening - 1.0).abs() < 1e-9, "{text}: {b:?}");
        }
        for text in ["0.0", "0.5", "-0.9", "2.2"] {
            assert_eq!(apply_bay_field(u, 3, text), None, "{text}");
        }
        // On a plain wall the limits are the whole wall, as before: the default 2.4 m opening's
        // centre can be up to 1.0 m either side of the middle.
        let plain = apply_bay_toggle(RoomDims::new(4.5, 6.0, 2.5), true, None).unwrap();
        assert!(apply_bay_field(plain, 0, "4.3").is_some() && apply_bay_field(plain, 0, "4.4").is_none());
        assert!(apply_bay_field(plain, 3, "-1.0").is_some() && apply_bay_field(plain, 3, "1.1").is_none());
    }

    #[test]
    fn with_a_front_bay_distances_are_from_the_main_rooms_walls() {
        use super::super::{analyze, build_selection_card_with_locks, main_frame, object_item, parse_room_dims};
        use sph_core::planner::{Layout, LayoutPreset, ObjectKind, RoomObject};
        use std::collections::HashMap;
        let main = RoomDims::new(4.5, 6.0, 2.5);
        let mut lay = Layout::preset(main, LayoutPreset::Stereo);
        lay.objects.push(RoomObject::new(ObjectKind::Cabinet, 2.25, 1.0));
        let before = lay.clone();
        // A 1 m deep front bay; everything moves back with the main room.
        let bayed = apply_bay_wall(
            apply_bay_field(apply_bay_toggle(main, true, None).unwrap(), 2, "1.0").unwrap(),
            SlopeWall::Front,
        )
        .unwrap();
        assert_eq!(main_frame(bayed), (0.0, 1.0, 4.5, 6.0));
        lay.shift_contents(main, 0.0, 1.0);
        lay.room = bayed;
        lay.clamp_into_room();
        let a = analyze(&lay);
        let card = |idx: usize| build_selection_card_with_locks(&lay, &a, Some(idx), false, &HashMap::new());
        // The seat, a speaker and the cabinet read as they did before the bay (to the field's
        // rounding: 1 cm).
        let near = |text: String, want: f64| (text.parse::<f64>().unwrap() - want).abs() <= 0.0051;
        assert!(near(card(0).y, before.seat.y) && near(card(0).x, before.seat.x));
        assert!(near(card(1).y, before.speakers[0].pos.y) && near(card(1).x, before.speakers[0].pos.x));
        let k = object_item(&lay, 0);
        assert!(near(card(k).y, before.objects[0].y) && near(card(k).x, before.objects[0].x));
        // The room size fields are the main room's; typed values keep the bay.
        let same = parse_room_dims(&units::field(4.5), &units::field(6.0), &units::field(2.5), bayed).unwrap();
        assert_eq!(same, bayed.normalized());
        let longer = parse_room_dims(&units::field(4.5), &units::field(6.5), &units::field(2.5), bayed).unwrap();
        assert!((longer.length - 7.5).abs() < 1e-9 && main_frame(longer).3 == 6.5);
    }

    #[test]
    fn wall_guides_stop_at_the_main_wall_across_a_bay_opening() {
        use super::super::{analyze, build_guides_and_markers, object_item};
        use sph_core::planner::{Layout, LayoutPreset, ObjectKind, RoomObject};
        // A 1 m front bay; a panel 2 m behind the main front wall, right in front of the opening.
        let room = apply_bay_wall(
            apply_bay_field(apply_bay_toggle(RoomDims::new(4.5, 6.0, 2.5), true, None).unwrap(), 2, "1.0").unwrap(),
            SlopeWall::Front,
        )
        .unwrap();
        let mut lay = Layout::preset(room, LayoutPreset::Stereo);
        lay.objects.push(RoomObject::new(ObjectKind::Panel10, 2.25, 1.0 + 2.0 + 0.3));
        let o = lay.objects[0];
        let a = analyze(&lay);
        let (guides, ..) = build_guides_and_markers(&lay, &a, Some(object_item(&lay, 0)), false, None);
        // The front-wall guide: straight up from the panel's front-left corner.
        let front = guides
            .iter()
            .find(|g| g.kind == 0 && (g.x1 - g.x2).abs() < 1e-6 && (g.y2 - o.y as f32).abs() < 1e-6)
            .expect("a front-wall guide");
        assert!((front.y1 - 1.0).abs() < 1e-5, "{}", front.y1);
        assert_eq!(front.label.as_str(), units::len(o.y - 1.0));
    }

    #[test]
    fn a_reflection_off_an_angled_pane_takes_no_panel() {
        use super::super::{analyze, build_guides_and_markers, toggle_panel, MarkerAction};
        use sph_core::planner::{Layout, LayoutPreset};
        // A bay near the front end of the left wall of a 4.5 x 6.0 m room: the left speaker's
        // left-wall reflection is on its angled pane.
        let bay = Bay { front: 0.8, offset: -2.0, ..Bay::new(SlopeWall::Left) };
        let room = RoomDims::new(5.1, 6.0, 2.5).with_bay(Some(bay)).normalized();
        let lay = Layout::preset(room, LayoutPreset::Stereo);
        let walls = room.wall_segments();
        let on_angled =
            |x: f32, y: f32| walls.iter().any(|s| !s.is_axis() && s.contains_xy(f64::from(x), f64::from(y), 0.03));
        let a = analyze(&lay);
        let (_, markers, actions) = build_guides_and_markers(&lay, &a, None, true, None);
        assert_eq!(markers.len(), actions.len());
        let mut angled = 0;
        let mut clickable = 0;
        for (m, action) in markers.iter().zip(&actions) {
            if on_angled(m.x, m.y) {
                // Shown, named as the bay, and clicking it does nothing.
                assert!(m.kind == 4 && matches!(action, MarkerAction::None), "{}", m.label);
                assert!(m.label.ends_with("reflection off the bay window"), "{}", m.label);
                angled += 1;
            } else if let MarkerAction::TogglePanel { wall, coord, x, y } = *action {
                assert!(m.kind == 0 && m.label.ends_with(" wall"), "{}", m.label);
                // One click puts a panel over the point, the next takes it away again.
                let mut l = lay.clone();
                toggle_panel(&mut l, wall, coord, x, y);
                l.clamp_into_room();
                assert_eq!(l.panels.len(), 1);
                assert!(l.panels[0].covers_on_coord(wall, coord, l.room, x, y), "{}", m.label);
                toggle_panel(&mut l, wall, coord, x, y);
                assert!(l.panels.is_empty(), "{}", m.label);
                clickable += 1;
            }
        }
        assert!(angled >= 1 && clickable >= 2, "{angled} {clickable}");
    }

    #[test]
    fn bay_panes_and_the_wall_beside_them_are_named_for_what_they_are() {
        use super::super::{analyze, build_selection_card_with_locks, is_inner_wall};
        use sph_core::planner::{Layout, LayoutPreset};
        use sph_core::room::{CutoutCorner, Footprint};
        use std::collections::HashMap;
        units::set_imperial(false);
        let main = RoomDims::new(4.5, 6.0, 2.5);
        let detail = |lay: &Layout| {
            build_selection_card_with_locks(lay, &analyze(lay), Some(1), false, &HashMap::new()).detail.to_string()
        };
        let mut lay = Layout::preset(main, LayoutPreset::Stereo);
        let plain = detail(&lay);
        assert!(plain.contains("Back of the cabinet ≈ 0.57 m from the front wall"), "{plain}");
        assert!(plain.contains("(front wall 0.80 m, left wall 1.12 m, floor"), "{plain}");
        // The default bay in the front wall, the speakers 0.8 m from the main front wall beside
        // its opening: the cabinet's back is nearest that wall, and the woofer's first surface
        // towards the front is the bay's angled pane.
        let bayed = apply_bay_wall(apply_bay_toggle(main, true, None).unwrap(), SlopeWall::Front).unwrap();
        lay.shift_contents(main, 0.0, 0.6);
        lay.room = bayed;
        lay.clamp_into_room();
        let with_bay = detail(&lay);
        assert!(with_bay.contains("Back of the cabinet ≈ 0.57 m from the front wall"), "{with_bay}");
        assert!(with_bay.contains("(bay window 0.89 m, left wall 1.12 m, floor"), "{with_bay}");
        assert!(!with_bay.contains("inner wall"), "{with_bay}");

        // Only an L or U room's cutout walls count as inner walls.
        assert!(bayed.wall_segments().iter().all(|s| !is_inner_wall(bayed, s)));
        let l_room = RoomDims::new(4.5, 6.6, 2.5)
            .with_footprint(Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 1.5, cut_length: 2.0 })
            .with_bay(Some(Bay::new(SlopeWall::Front)))
            .normalized();
        assert_eq!(l_room.wall_segments().iter().filter(|s| is_inner_wall(l_room, s)).count(), 2);
    }

    #[test]
    fn shape_edits_take_their_limits_from_the_main_room() {
        use super::super::{apply_shape_edit, main_frame};
        use sph_core::room::{CutoutCorner, Footprint};
        units::set_imperial(false);
        let back = SlopeWall::Back.index() as i32;
        // A 1.8 m wide room is widened to 2.4 m for a U notch in its back wall.
        let narrow = RoomDims::new(1.8, 6.0, 2.5);
        let notched = apply_shape_edit(narrow, 2, back, "", "").unwrap();
        assert!((notched.width - 2.4).abs() < 1e-9);
        // With a bay in the left wall the main room is widened the same, and the bay kept.
        let bayed = apply_bay_wall(apply_bay_toggle(narrow, true, None).unwrap(), SlopeWall::Left).unwrap();
        assert!((bayed.width - 2.4).abs() < 1e-9 && (main_frame(bayed).2 - 1.8).abs() < 1e-9);
        let notched = apply_shape_edit(bayed, 2, back, "", "").unwrap();
        assert!((main_frame(notched).2 - 2.4).abs() < 1e-9 && (notched.width - 3.0).abs() < 1e-9, "{notched:?}");
        assert!(matches!(notched.footprint, Footprint::UShape { notch_width, .. } if (notch_width - 0.8).abs() < 1e-9));
        assert_eq!(notched.bay.unwrap().wall, SlopeWall::Left);

        // An L cutout is at most the main room's width less 0.8 m (3.7 m here), with or without a
        // bay in the right wall.
        let corner = CutoutCorner::FrontLeft.index() as i32;
        let l_room = apply_shape_edit(RoomDims::new(4.5, 6.0, 2.5), 1, corner, "", "").unwrap();
        let l_bay = apply_bay_wall(apply_bay_toggle(l_room, true, None).unwrap(), SlopeWall::Right).unwrap();
        assert!((l_bay.width - 5.1).abs() < 1e-9);
        for room in [l_room, l_bay] {
            let Footprint::LShape { cut_length, .. } = room.footprint else { panic!("{room:?}") };
            let cl = units::field(cut_length);
            assert_eq!(apply_shape_edit(room, 1, corner, "4.0", &cl), None, "{room:?}");
            let cut = apply_shape_edit(room, 1, corner, "3.7", &cl).unwrap();
            assert!(matches!(cut.footprint, Footprint::LShape { cut_width, .. } if (cut_width - 3.7).abs() < 1e-9));
        }
    }
}
