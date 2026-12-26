//! Panels hung under the ceiling ([`crate::planner::Mount::Ceiling`]): placing a new one, and adding or removing
//! one at a ceiling first-reflection point ([`CeilingReflection`]).
//!
//! Where such a panel hangs and what it absorbs is worked out with the wall panels'
//! ([`crate::mounting`], [`crate::treatment`]).

use crate::planner::{is_front_main, CeilingReflection, Layout, ObjectKind, PlannedSpeaker, RoomObject};
use crate::treatment::covers_ceiling_reflection;

/// What [`Layout::toggle_ceiling_panel`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CeilingToggle {
    /// Added a panel, now `Layout::objects[index]`.
    Added(usize),
    /// Removed the panel that was `Layout::objects[index]`.
    Removed(usize),
}

/// The kind of a new ceiling panel: 10 cm.
pub const CEILING_PANEL_KIND: ObjectKind = ObjectKind::Panel10;

impl Layout {
    /// The active ceiling panel over the point `(x, y)`: its index in [`Layout::objects`].
    pub fn ceiling_panel_over(&self, x: f64, y: f64) -> Option<usize> {
        covers_ceiling_reflection(self.room, &self.objects, x, y)
    }

    /// A 10 cm ceiling panel with the centre of its face above `(cx, cy)`, kept inside the room
    /// and, where the room's outline allows, over that point. Its long side runs along whichever
    /// of the room's length and width is nearer the direction `(dx, dy)`.
    fn ceiling_panel_at(&self, cx: f64, cy: f64, (dx, dy): (f64, f64)) -> RoomObject {
        let p = RoomObject::ceiling_panel(CEILING_PANEL_KIND, cx, cy, dy.abs() >= dx.abs());
        let (x, y, w, d) = self.room.clamp_rect_over(p.x, p.y, p.w, p.d, cx, cy);
        RoomObject { x, y, w, d, ..p }.clamped(self.room)
    }

    /// Where a new ceiling panel goes and the direction of its long side: the point halfway
    /// between the middle of the main speakers and the seat, along the line between them; the
    /// middle of the room, along the way the layout faces, when there is no main speaker. The
    /// main speakers are the front ones (left, centre, right); surround and rear speakers count
    /// only when there is no front speaker.
    fn ceiling_panel_target(&self) -> ((f64, f64), (f64, f64)) {
        // The front speakers, whose ceiling reflections a panel there is for; with none of
        // them, every speaker that is not a subwoofer.
        let active = |front: bool| {
            let pick =
                move |sp: &&PlannedSpeaker| !sp.role.is_sub() && !sp.disabled && (!front || is_front_main(sp.role));
            self.speakers.iter().filter(pick).collect::<Vec<_>>()
        };
        let mains = Some(active(true)).filter(|m| !m.is_empty()).unwrap_or_else(|| active(false));
        if mains.is_empty() {
            return ((0.5 * self.room.width, 0.5 * self.room.length), self.facing());
        }
        let n = mains.len() as f64;
        let (sx, sy) = mains.iter().fold((0.0, 0.0), |(x, y), sp| (x + sp.pos.x / n, y + sp.pos.y / n));
        let (dx, dy) = (self.seat.x - sx, self.seat.y - sy);
        let dir = if dx.hypot(dy) > 1e-6 { (dx, dy) } else { self.facing() };
        ((0.5 * (sx + self.seat.x), 0.5 * (sy + self.seat.y)), dir)
    }

    /// The point a new ceiling panel is hung over ([`Layout::new_ceiling_panel`]), m: halfway
    /// between the middle of the main speakers and the seat, or the middle of the room when
    /// there is no main speaker.
    pub fn ceiling_panel_spot(&self) -> (f64, f64) {
        self.ceiling_panel_target().0
    }

    /// A new 10 cm ceiling panel above the point halfway between the middle of the main speakers
    /// and the seat, its long side along the line between them; above the middle of the room when
    /// there is no main speaker.
    pub fn new_ceiling_panel(&self) -> RoomObject {
        let ((x, y), dir) = self.ceiling_panel_target();
        self.ceiling_panel_at(x, y, dir)
    }

    /// A new horizontal soffit bass trap mounted along a ceiling–wall corner, preferring the front
    /// wall, then back, left, and right walls, clear of existing active ceiling soffits.
    pub fn new_ceiling_soffit(&self) -> RoomObject {
        let room = self.room;
        let (len_pref, depth_pref) = crate::planner::CEILING_SOFFIT_SIZE_M;
        let existing: Vec<&RoomObject> = self.objects.iter().filter(|o| !o.disabled && o.is_ceiling_soffit()).collect();
        let order = |s: &crate::room::WallSegment| match s.side {
            crate::room::SlopeWall::Front => 0,
            crate::room::SlopeWall::Back => 1,
            crate::room::SlopeWall::Left => 2,
            crate::room::SlopeWall::Right => 3,
        };
        let mut segs: Vec<crate::room::WallSegment> =
            room.wall_segments().into_iter().filter(|s| s.is_axis() && !s.bay).collect();
        segs.sort_by_key(order);
        let mut candidates = Vec::new();
        for s in segs {
            let (a, b) = s.span();
            let seg_len = b - a;
            if seg_len < 0.25 {
                continue;
            }
            let span = len_pref.min(seg_len);
            let depth = depth_pref.min(room.width.min(room.length) * 0.5).max(0.10);
            for t in [0.5, 0.0, 1.0] {
                let along = a + 0.5 * span + t * (seg_len - span);
                let (cx, cy, w, d) = match s.side {
                    crate::room::SlopeWall::Front => (along, s.coord() + 0.5 * depth, span, depth),
                    crate::room::SlopeWall::Back => (along, s.coord() - 0.5 * depth, span, depth),
                    crate::room::SlopeWall::Left => (s.coord() + 0.5 * depth, along, depth, span),
                    crate::room::SlopeWall::Right => (s.coord() - 0.5 * depth, along, depth, span),
                };
                candidates.push(RoomObject::ceiling_soffit(cx, cy, w, d).clamped(room));
            }
        }
        for s in room.wall_segments().into_iter().filter(|s| !s.is_axis() && !s.bay && s.len() >= 0.35) {
            let span = len_pref.min((s.len() - 0.004).max(0.25));
            let depth = depth_pref.min(room.width.min(room.length) * 0.5).max(0.10);
            for t in [0.5, 0.25, 0.75] {
                let cx = s.x0 + t * (s.x1 - s.x0);
                let cy = s.y0 + t * (s.y1 - s.y0);
                let base = RoomObject::ceiling_soffit(cx, cy, span, depth);
                if let Some(snapped) = base.snap_to_wall_segment(room, s) {
                    candidates.push(snapped);
                }
            }
        }
        let overlaps = |c: &RoomObject| {
            existing.iter().any(|e| {
                crate::planner::obb_overlaps_xy(
                    [c.x, c.y, 0.0],
                    [c.x + c.w, c.y + c.d, 1.0],
                    c.yaw_rad(),
                    [e.x, e.y, 0.0],
                    [e.x + e.w, e.y + e.d, 1.0],
                    e.yaw_rad(),
                )
            })
        };
        candidates.iter().copied().find(|c| !overlaps(c)).or_else(|| candidates.into_iter().next()).unwrap_or_else(
            || {
                let w = len_pref.min(room.width);
                let d = depth_pref.min(room.length);
                RoomObject::ceiling_soffit(0.5 * room.width, 0.5 * d, w, d).clamped(room)
            },
        )
    }

    /// The 10 cm ceiling panel that treats the ceiling reflection `r`: centred on its point, its
    /// long side along the line from the speaker to the seat, kept inside the room. Where it
    /// would then lie over another ceiling panel it is moved clear of it, still over the point,
    /// if there is such a place ([`Layout::ceiling_free_offset`]).
    pub fn ceiling_panel_for(&self, r: &CeilingReflection) -> RoomObject {
        let dir = match self.speakers.get(r.speaker) {
            Some(sp) => (self.seat.x - sp.pos.x, self.seat.y - sp.pos.y),
            None => self.facing(),
        };
        let p = self.ceiling_panel_at(r.x, r.y, dir);
        match self.ceiling_free_offset(&[p], 0.0, Some((r.x, r.y))) {
            Some((dx, dy)) => RoomObject { x: p.x + dx, y: p.y + dy, ..p },
            None => p,
        }
    }

    /// The smallest move `(dx, dy)`, m, that takes the ceiling panels `panels` together to
    /// where none of them lies over a ceiling panel of the layout and each is inside the room:
    /// `(0, 0)` where they are already clear, `None` when no such place is found. The places
    /// tried are those that put the panels' outer edges `gap` m from an edge of a ceiling panel
    /// of the layout, across the room, along it, or both. With `over`, a single panel must
    /// still lie over that point.
    pub fn ceiling_free_offset(&self, panels: &[RoomObject], gap: f64, over: Option<(f64, f64)>) -> Option<(f64, f64)> {
        let first = panels.first()?;
        let there: Vec<&RoomObject> = self.objects.iter().filter(|o| o.is_ceiling_panel()).collect();
        // The box around the panels: its edges are what is put next to the panels there.
        let [fx0, fy0, fx1, fy1] = first.obb_aabb();
        let (x0, y0, x1, y1) = panels.iter().fold((fx0, fy0, fx1, fy1), |b, p| {
            let [px0, py0, px1, py1] = p.obb_aabb();
            (b.0.min(px0), b.1.min(py0), b.2.max(px1), b.3.max(py1))
        });
        let mut steps_x = vec![0.0];
        let mut steps_y = vec![0.0];
        for e in &there {
            let [ex0, ey0, ex1, ey1] = e.obb_aabb();
            steps_x.extend([ex1 + gap - x0, ex0 - gap - x1]);
            steps_y.extend([ey1 + gap - y0, ey0 - gap - y1]);
        }
        let clear = |dx: f64, dy: f64| {
            panels.iter().all(|p| {
                let moved = RoomObject { x: p.x + dx, y: p.y + dy, ..*p };
                let inside = if moved.is_rotated() {
                    moved.fits_rotated(self.room)
                } else {
                    let (cx, cy, cw, cd) = self.room.clamp_rect(moved.x, moved.y, moved.w, moved.d);
                    (cx - moved.x).abs() < 1e-9
                        && (cy - moved.y).abs() < 1e-9
                        && (cw - moved.w).abs() < 1e-9
                        && (cd - moved.d).abs() < 1e-9
                };
                let covers = over.is_none_or(|(px, py)| moved.gap(px, py) <= 1e-9);
                let apart = |e: &&RoomObject| {
                    !crate::planner::obb_overlaps_xy(
                        [moved.x, moved.y, 0.0],
                        [moved.x + moved.w, moved.y + moved.d, 1.0],
                        moved.yaw_rad(),
                        [e.x, e.y, 0.0],
                        [e.x + e.w, e.y + e.d, 1.0],
                        e.yaw_rad(),
                    )
                };
                inside && covers && there.iter().all(apart)
            })
        };
        let mut best: Option<(f64, f64)> = None;
        for &dx in &steps_x {
            for &dy in &steps_y {
                let nearer = best.is_none_or(|(bx, by)| dx.abs() + dy.abs() < bx.abs() + by.abs() - 1e-9);
                if nearer && clear(dx, dy) {
                    best = Some((dx, dy));
                }
            }
        }
        best
    }

    /// The active ceiling panel that treats the ceiling reflection `r`: the one whose underside
    /// it bounces off ([`CeilingReflection::panel`]) while that panel is still over its point,
    /// otherwise the one over its point, otherwise the one a leg of its path passes through
    /// ([`CeilingReflection::through`]).
    pub fn ceiling_panel_treating(&self, r: &CeilingReflection) -> Option<usize> {
        let over = |o: &RoomObject| {
            let c = o.clamped(self.room);
            !o.disabled && o.is_ceiling_panel() && c.gap(r.x, r.y) <= 0.02
        };
        let hung = |o: &RoomObject| !o.disabled && o.is_ceiling_panel();
        r.panel
            .filter(|&k| self.objects.get(k).is_some_and(over))
            .or_else(|| self.ceiling_panel_over(r.x, r.y))
            .or_else(|| r.through.filter(|&k| self.objects.get(k).is_some_and(hung)))
    }

    /// Treat or untreat the ceiling reflection `r`: remove the ceiling panel that treats it
    /// ([`Layout::ceiling_panel_treating`]), or add one at its point
    /// ([`Layout::ceiling_panel_for`]) if there is none.
    pub fn toggle_ceiling_panel(&mut self, r: &CeilingReflection) -> CeilingToggle {
        if let Some(index) = self.ceiling_panel_treating(r) {
            self.objects.remove(index);
            return CeilingToggle::Removed(index);
        }
        let panel = self.ceiling_panel_for(r);
        self.objects.push(panel);
        CeilingToggle::Added(self.objects.len() - 1)
    }
}

#[cfg(test)]
#[path = "ceiling_panel_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ceiling_thickness_tests.rs"]
mod thickness_tests;
