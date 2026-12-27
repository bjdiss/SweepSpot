//! Room dimension parsing, resize, L/U/notch shape edits, and cutout geometry helpers.

use super::*;

/// Parse a typed length (current units, arithmetic expression, explicit unit, or smart cm/in
/// fallback) within `min..=max` m; text still showing `current` gives `current` back exactly.
pub(super) fn parse_len(text: &str, current: f64, min: f64, max: f64) -> Option<f64> {
    units::parse_field_range(text, current, min, max)
}

/// The main room (without a bay) as `(left x, front y, width, length)`, m: what the panel's room
/// size and every distance "from the left / front wall" are measured against. The whole room
/// when there is no bay.
pub(super) fn main_frame(room: RoomDims) -> (f64, f64, f64, f64) {
    let [x0, y0, x1, y1] = room.main_box();
    (x0, y0, x1 - x0, y1 - y0)
}

/// The room while its right or back wall is dragged to an overall size of `w` x `l` m, from `cur`
/// (the room now) and `start` (the room when the drag began). Without a bay, `cur` takes the new
/// size. With a bay, `start` does, so the bay keeps its depth and its opening and only the main
/// room changes; `None` (keep the room as it is) when that leaves the main room under 1.5 m.
pub(super) fn resized_room(cur: RoomDims, start: RoomDims, w: f64, l: f64) -> Option<RoomDims> {
    let (w, l) = (w.clamp(1.5, 15.0), l.clamp(1.5, 15.0));
    if !start.has_any_bay() {
        return Some(RoomDims { width: w, length: l, ..cur }.normalized());
    }
    let (_, _, mw, ml) = main_frame(start);
    if w - (start.width - mw) < 1.5 - 1e-9 || l - (start.length - ml) < 1.5 - 1e-9 {
        return None;
    }
    let r = RoomDims { width: w, length: l, ..start }.normalized();
    let start_bays = start.all_bays();
    let next_bays = r.all_bays();
    let bays_kept = start_bays.into_iter().zip(next_bays).all(|(a, b)| match (a, b) {
        (Some(sa), Some(sb)) => (sb.depth - sa.depth).abs() < 1e-9,
        (None, None) => true,
        _ => false,
    });
    (r.is_valid() && bays_kept).then_some(r)
}

/// Room size typed in the panel: the main room's width and length (any bay depths are added back
/// to the overall size).
pub(super) fn parse_room_dims(w: &str, l: &str, h: &str, current: RoomDims) -> Option<RoomDims> {
    let min_h = if matches!(current.ceiling, Ceiling::Flat) { 1.5 } else { 0.5 };
    let (_, _, mw, ml) = main_frame(current);
    let (extra_w, extra_l) = (current.width - mw, current.length - ml);
    let dims = RoomDims {
        width: parse_len(w, mw, 1.5, 15.0 - extra_w)? + extra_w,
        length: parse_len(l, ml, 1.5, 15.0 - extra_l)? + extra_l,
        height: parse_len(h, current.height, min_h, 40.0)?,
        ..current
    }
    .normalized();
    dims.is_valid().then_some(dims)
}

pub(super) fn shape_ui_state_for(r: RoomDims, active_notch_wall: SlopeWall) -> (i32, i32, f64, f64, f64) {
    match r.footprint {
        Footprint::Rectangle if !r.has_any_notch() => (0, CutoutCorner::BackRight.index() as i32, 0.0, 0.0, 0.0),
        Footprint::LShape { corner, cut_width, cut_length } => (1, corner.index() as i32, cut_width, cut_length, 0.0),
        Footprint::Polygon(_) => (3, 0, 0.0, 0.0, 0.0),
        _ => {
            let n = r.notch_on(active_notch_wall);
            (
                2,
                active_notch_wall.index() as i32,
                n.map_or(0.0, |n| n.width),
                n.map_or(0.0, |n| n.depth),
                n.map_or(0.0, |n| n.offset),
            )
        }
    }
}

pub(super) fn apply_shape_edit(
    current: RoomDims,
    kind: i32,
    orient: i32,
    cut_w_text: &str,
    cut_l_text: &str,
) -> Option<RoomDims> {
    let side = SlopeWall::from_index(orient.clamp(0, 3) as usize);
    let (cur_kind, _, cur_cw, cur_cl, cur_off) = shape_ui_state_for(current, side);
    let mut base = current;
    let (_, _, mut mw, mut ml) = main_frame(current);
    let (bay_w, bay_l) = (current.width - mw, current.length - ml);
    let next = match kind {
        0 => {
            base.extra_notches = [None; 4];
            base.with_footprint(Footprint::Rectangle)
        }
        1 => {
            let corner = CutoutCorner::from_index(orient.clamp(0, 3) as usize);
            let max_cw = (mw - MIN_WING_M).max(MIN_CUTOUT_M);
            let max_cl = (ml - MIN_WING_M).max(MIN_CUTOUT_M);
            let (cw, cl) = if cur_kind != 1 {
                ((mw * 0.42).clamp(MIN_CUTOUT_M, max_cw), (ml * 0.42).clamp(MIN_CUTOUT_M, max_cl))
            } else {
                (
                    parse_len(cut_w_text, cur_cw, MIN_CUTOUT_M, max_cw)?,
                    parse_len(cut_l_text, cur_cl, MIN_CUTOUT_M, max_cl)?,
                )
            };
            base.extra_notches = [None; 4];
            base.with_footprint(Footprint::LShape { corner, cut_width: cw, cut_length: cl })
        }
        2 => {
            let fb = matches!(side, SlopeWall::Front | SlopeWall::Back);
            let min_along = 2.0 * MIN_WING_M + MIN_CUTOUT_M;
            if cur_kind != 2 {
                base.extra_notches = [None; 4];
                if fb && mw < min_along {
                    mw = (min_along + 0.4).min(15.0 - bay_w);
                    base.width = mw + bay_w;
                } else if !fb && ml < min_along {
                    ml = (min_along + 0.4).min(15.0 - bay_l);
                    base.length = ml + bay_l;
                }
            }
            let (along, perp) = if fb { (mw, ml) } else { (ml, mw) };
            if along < min_along - 1e-6 {
                return None;
            }
            let max_nw = (along - 2.0 * MIN_WING_M).max(MIN_CUTOUT_M);
            let max_nd = (perp - MIN_WING_M).max(MIN_CUTOUT_M);
            if cur_kind != 2 {
                let nw = (along * 0.36).clamp(MIN_CUTOUT_M, max_nw);
                let nd = (perp * 0.36).clamp(MIN_CUTOUT_M, max_nd);
                base.with_footprint(Footprint::UShape { side, notch_width: nw, notch_depth: nd, notch_offset: 0.0 })
            } else {
                let has_on_side = base.notch_on(side).is_some();
                let (nw, nd, off) = if has_on_side {
                    (
                        parse_len(cut_w_text, cur_cw, MIN_CUTOUT_M, max_nw)?,
                        parse_len(cut_l_text, cur_cl, MIN_CUTOUT_M, max_nd)?,
                        cur_off,
                    )
                } else {
                    ((along * 0.36).clamp(MIN_CUTOUT_M, max_nw), (perp * 0.36).clamp(MIN_CUTOUT_M, max_nd), 0.0)
                };
                base.with_notch_on(side, Some(WallNotch { width: nw, depth: nd, offset: off }))
            }
        }
        3 => base.to_polygon(),
        _ => return None,
    }
    .normalized();
    next.is_valid().then_some(next)
}

/// Add or remove a wall notch on one specific wall independently (up to 1 per wall).
pub(super) fn apply_notch_wall_toggle(current: RoomDims, wall: SlopeWall, on: bool) -> Option<RoomDims> {
    if !on {
        current.notch_on(wall)?;
        let next = current.with_notch_on(wall, None).normalized();
        return next.is_valid().then_some(next);
    }
    if current.notch_on(wall).is_some() {
        return None;
    }
    let mut base = current;
    if matches!(base.footprint, Footprint::LShape { .. }) {
        base.footprint = Footprint::Rectangle;
    }
    let (_, _, mut mw, mut ml) = main_frame(base);
    let (bay_w, bay_l) = (base.width - mw, base.length - ml);
    let fb = matches!(wall, SlopeWall::Front | SlopeWall::Back);
    let min_along = 2.0 * MIN_WING_M + MIN_CUTOUT_M;
    if fb && mw < min_along {
        mw = (min_along + 0.4).min(15.0 - bay_w);
        base.width = mw + bay_w;
    } else if !fb && ml < min_along {
        ml = (min_along + 0.4).min(15.0 - bay_l);
        base.length = ml + bay_l;
    }
    let (along, perp) = if fb { (mw, ml) } else { (ml, mw) };
    if along < min_along - 1e-6 {
        return None;
    }
    let max_nw = (along - 2.0 * MIN_WING_M).max(MIN_CUTOUT_M);
    let max_nd = (perp - MIN_WING_M).max(MIN_CUTOUT_M);
    let nw = (along * 0.32).clamp(MIN_CUTOUT_M, max_nw);
    let nd = (perp * 0.25).clamp(MIN_CUTOUT_M, max_nd);
    let next = base.with_notch_on(wall, Some(WallNotch { width: nw, depth: nd, offset: 0.0 })).normalized();
    next.is_valid().then_some(next)
}

/// Set the signed along-wall offset of the notch on `wall`.
pub(super) fn apply_notch_offset_edit(current: RoomDims, wall: SlopeWall, text: &str) -> Option<RoomDims> {
    let n = current.notch_on(wall)?;
    let (_, _, mw, ml) = main_frame(current);
    let along = match wall {
        SlopeWall::Front | SlopeWall::Back => mw,
        SlopeWall::Left | SlopeWall::Right => ml,
    };
    let max_off = (0.5 * (along - n.width) - MIN_WING_M).max(0.0);
    let offset = parse_len(text, n.offset, -max_off - 1e-6, max_off + 1e-6)?;
    let next = current.with_notch_on(wall, Some(WallNotch { offset, ..n })).normalized();
    next.is_valid().then_some(next)
}

/// Make `parsed` the room (one undo step, everything moved inside it), or put the panel back
/// as it was when it is `None` or unchanged. When the main room moves inside its bounding box (a
/// bay added to, moved to, resized on or taken off the front or left wall), everything in it moves
/// with it, so it keeps its place relative to the main room's walls.
pub(super) fn commit_room(ctrl: &Rc<RefCell<Controller>>, parsed: Option<RoomDims>) {
    commit_room_with_shift(ctrl, parsed.map(|d| (d, 0.0)));
}

/// Compute the origin shift `(dx, dy)` to apply to room contents when replacing `prev` with `next`.
/// Polygon rooms preserve existing bounding-box coordinates (e.g., bay windows stay at `[0, depth]`),
/// so skip the `main_box()` delta when `next` is a polygon.
pub(super) fn room_origin_shift(prev: RoomDims, next: RoomDims, shift_dx: f64) -> (f64, f64) {
    let ([ox, oy, ..], [nx, ny, ..]) = (prev.main_box(), next.main_box());
    let (bx, by) = if next.is_polygon() { (0.0, 0.0) } else { (nx - ox, ny - oy) };
    (bx + shift_dx, by)
}

/// Like [`commit_room`], plus an extra horizontal shift (`shift_dx`, m) so additive Wing edits
/// keep room contents anchored to the main listening rectangle when a left-side wing changes.
pub(super) fn commit_room_with_shift(ctrl: &Rc<RefCell<Controller>>, parsed: Option<(RoomDims, f64)>) {
    let (ui, patch, changed) = {
        let mut c = ctrl.borrow_mut();
        match parsed {
            Some((dims, shift_dx)) if dims != c.layout.room => {
                let opt_stopped = c.cancel_optimize();
                c.stop_move_animation();
                c.banner_tip = None;
                c.ghost_curve.clear();
                let prev = c.layout.clone();
                let (dx, dy) = room_origin_shift(prev.room, dims, shift_dx);
                if dx.abs() > 1e-9 || dy.abs() > 1e-9 {
                    c.layout.shift_contents(prev.room, dx, dy);
                }
                c.layout.room = dims;
                c.layout.clamp_into_room();
                c.push_undo_step(prev);
                c.run_analyze();
                let mut patch = prepare_full_patch(&mut c, true);
                if opt_stopped {
                    patch.optimizing = Some(false);
                }
                (c.ui.upgrade(), patch, true)
            }
            _ => {
                let mut patch = UiPatch::empty();
                patch.room = Some((c.layout.room, c.active_notch_wall, c.active_bay_wall, c.l_ext_mode));
                (c.ui.upgrade(), patch, false)
            }
        }
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    if changed {
        request_heatmap(ctrl, false, true);
        schedule_save(ctrl);
    }
}

pub(super) fn apply_cutout_resize_on(
    current: RoomDims,
    active_wall: SlopeWall,
    cw: f64,
    cl: f64,
    offset: f64,
) -> Option<RoomDims> {
    if !cw.is_finite() || !cl.is_finite() || !offset.is_finite() {
        return None;
    }
    let next = match current.footprint {
        Footprint::Rectangle if !current.has_any_notch() => return None,
        Footprint::LShape { corner, .. } => {
            current.with_footprint(Footprint::LShape { corner, cut_width: cw, cut_length: cl })
        }
        _ => {
            current.notch_on(active_wall)?;
            current.with_notch_on(active_wall, Some(WallNotch { width: cw, depth: cl, offset }))
        }
    }
    .normalized();
    next.is_valid().then_some(next)
}

#[allow(dead_code)]
pub(super) fn apply_cutout_resize(current: RoomDims, cw: f64, cl: f64, offset: f64) -> Option<RoomDims> {
    let wall = match current.footprint {
        Footprint::UShape { side, .. } => side,
        _ => SlopeWall::Back,
    };
    apply_cutout_resize_on(current, wall, cw, cl, offset)
}

pub(super) fn active_cutout_rect_for(r: RoomDims, active_notch_wall: SlopeWall) -> Option<[f64; 4]> {
    let r = r.normalized();
    let [mx0, my0, mx1, my1] = r.main_box();
    let (mw, ml) = (mx1 - mx0, my1 - my0);
    match r.footprint {
        Footprint::LShape { .. } => r.cutout_rect(),
        _ => {
            let n = r.notch_on(active_notch_wall)?;
            let [x0, y0, x1, y1] = match active_notch_wall {
                SlopeWall::Front => {
                    let cx = 0.5 * mw + n.offset;
                    [cx - 0.5 * n.width, 0.0, cx + 0.5 * n.width, n.depth]
                }
                SlopeWall::Back => {
                    let cx = 0.5 * mw + n.offset;
                    [cx - 0.5 * n.width, ml - n.depth, cx + 0.5 * n.width, ml]
                }
                SlopeWall::Left => {
                    let cy = 0.5 * ml + n.offset;
                    [0.0, cy - 0.5 * n.width, n.depth, cy + 0.5 * n.width]
                }
                SlopeWall::Right => {
                    let cy = 0.5 * ml + n.offset;
                    [mw - n.depth, cy - 0.5 * n.width, mw, cy + 0.5 * n.width]
                }
            };
            Some([x0 + mx0, y0 + my0, x1 + mx0, y1 + my0])
        }
    }
}

pub(super) fn shape_area_and_hint(r: RoomDims, l_ext_mode: bool) -> (String, String) {
    let area = r.floor_area();
    let area_label = if units::imperial() { format!("{:.0} sq ft", area * 10.76391) } else { format!("{area:.1} m²") };
    (area_label, shape_hint_for(r, l_ext_mode))
}
