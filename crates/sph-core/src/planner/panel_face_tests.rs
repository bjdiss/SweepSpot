//! First reflections off the exposed face of a panel: the front face of a wall panel and the
//! underside of a ceiling panel, where the 3D simulation has them ([`crate::acoustics`]).

use super::*;
use crate::acoustics::{simulate, EarlyReflection, SimOptions, Surface};
use crate::ceiling_panel::CeilingToggle;
use std::sync::atomic::AtomicBool;

fn room() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// A bare stereo room.
pub(super) fn stereo() -> Layout {
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    lay.rt60_s = Liveliness::Bare.rt60_s();
    lay.objects.clear();
    lay.panels.clear();
    lay
}

/// The same room with the speakers along the left wall and the seat facing them, so that the
/// walls beside the listener are the front and back walls.
fn stereo_facing_left() -> Layout {
    let mut lay = stereo();
    let (l, r) = find_lr(&lay.speakers).unwrap();
    lay.speakers[l].pos = Point3::new(1.0, 4.2, 1.0);
    lay.speakers[r].pos = Point3::new(1.0, 1.8, 1.0);
    lay.seat = Point3::new(3.6, 3.0, 1.2);
    lay
}

/// A 10 cm wall panel, 60 cm wide, flush on the wall of `r` with its middle at the bounce.
pub(super) fn panel_at(r: &Reflection) -> RoomObject {
    let (thick, span) = (0.10, 0.60);
    let (x, y, w, d) = match r.wall {
        Wall::Left => (r.x, r.y - 0.5 * span, thick, span),
        Wall::Right => (r.x - thick, r.y - 0.5 * span, thick, span),
        Wall::Front => (r.x - 0.5 * span, r.y, span, thick),
        Wall::Back => (r.x - 0.5 * span, r.y - thick, span, thick),
    };
    RoomObject::sized(ObjectKind::Panel10, x, y, w, d)
}

/// What the 3D simulation lists as the first reflections of speaker `idx`.
pub(super) fn simulated(lay: &Layout, idx: usize) -> Vec<EarlyReflection> {
    let a = simulate(lay, &SimOptions { rays: 64, seed: 1 }, &AtomicBool::new(false)).unwrap();
    a.speakers.iter().find(|s| s.speaker == idx).unwrap().reflections.clone()
}

/// The simulated reflection off object `k` nearest the point `p`.
pub(super) fn off_object(list: &[EarlyReflection], k: usize, p: Point3) -> EarlyReflection {
    list.iter()
        .filter(|e| matches!(e.surface, Surface::Object { index, .. } if index == k))
        .min_by(|a, b| a.point.dist(&p).total_cmp(&b.point.dist(&p)))
        .cloned()
        .expect("a simulated reflection off the panel")
}

/// A panel on every wall bounce of `bare`, each with the air gap `gap`: every reflection is then
/// off the front face of its panel, where and when the simulation has it.
fn check_wall_faces(bare: &Layout, gap: Option<f64>) {
    let before = analyze(bare).reflections;
    assert_eq!(before.len(), 4, "{before:?}");
    assert!(before.iter().all(|r| !r.treated && r.panel.is_none() && (r.x, r.y) == (r.wall_x, r.wall_y)));
    let mut lay = bare.clone();
    lay.objects = before.iter().map(|r| RoomObject { air_gap: gap, ..panel_at(r) }).collect();
    let after = analyze(&lay).reflections;
    assert_eq!(after.len(), before.len());
    let from_wall = 0.10 + gap.unwrap_or(0.0);
    for (r, was) in after.iter().zip(&before) {
        assert_eq!((r.speaker, r.wall), (was.speaker, was.wall));
        let k = r.panel.expect("off the face of a panel");
        assert!(r.treated && crate::mounting::backing_wall(lay.room, &lay.objects[k]) == Some(r.wall), "{r:?}");
        // On the face, in front of the same stretch of wall.
        let across = (r.x - r.wall_x).hypot(r.y - r.wall_y);
        assert!((across - from_wall).abs() < 1e-9, "{r:?}");
        match r.wall {
            Wall::Left | Wall::Right => assert_eq!((r.wall_x, r.wall_y), (was.x, r.y)),
            Wall::Front | Wall::Back => assert_eq!((r.wall_x, r.wall_y), (r.x, was.y)),
        }
        // A shorter path than by the wall, and the two legs are mirror images in the face.
        let (s, e, p) = (lay.speakers[r.speaker].pos, lay.seat, Point3::new(r.x, r.y, r.z));
        assert!(r.extra_m < was.extra_m && r.delay_ms < was.delay_ms, "{r:?} {was:?}");
        assert!((s.dist(&p) + p.dist(&e) - s.dist(&e) - r.extra_m).abs() < 1e-9, "{r:?}");
        assert!((r.delay_ms - r.extra_m / SPEED_OF_SOUND * 1000.0).abs() < 1e-12);
        // The simulation: the same point within 1 mm and the same delay within 0.01 ms, and no
        // reflection off the wall behind the panel.
        let sim = simulated(&lay, r.speaker);
        let e = off_object(&sim, k, p);
        assert!(e.point.dist(&p) < 1e-3, "{r:?} {e:?}");
        assert!((e.delay_ms - r.delay_ms).abs() < 0.01, "{r:?} {e:?}");
        assert!(!sim.iter().any(|e| e.surface == Surface::Wall(r.wall)), "{sim:?}");
    }
}

#[test]
fn a_wall_panel_reflects_off_its_front_face_as_in_the_simulation() {
    for bare in [stereo(), stereo_facing_left()] {
        check_wall_faces(&bare, None);
        check_wall_faces(&bare, Some(0.10));
    }
    // The walls beside the listener in the second room are the front and back walls.
    let walls: Vec<Wall> = analyze(&stereo_facing_left()).reflections.iter().map(|r| r.wall).collect();
    assert!(walls.iter().all(|w| matches!(w, Wall::Front | Wall::Back)), "{walls:?}");
}

#[test]
fn a_covered_wall_bounce_with_no_bounce_on_the_face_stays_on_the_wall() {
    let bare = stereo();
    let before = analyze(&bare).reflections;
    let was = before[0];
    assert!(matches!(was.wall, Wall::Left | Wall::Right));
    // Where the bounce on the face of a panel there is, along the wall.
    let mut lay = bare.clone();
    lay.objects = vec![panel_at(&was)];
    let on_face = analyze(&lay).reflections[0];
    assert!(on_face.panel == Some(0) && (on_face.y - was.y).abs() > 0.01, "{on_face:?}");
    // A panel that covers the wall's point by 5 mm and ends short of the face's.
    let towards = (on_face.y - was.y).signum();
    let mut short = panel_at(&was);
    short.y = if towards > 0.0 { was.y + 0.005 - short.d } else { was.y - 0.005 };
    lay.objects = vec![short];
    let after = analyze(&lay).reflections;
    assert_eq!(after.len(), before.len());
    let r = after[0];
    assert!(r.treated && r.panel.is_none() && r.level_db < was.level_db, "{r:?}");
    assert_eq!(
        (r.x, r.y, r.z, r.wall_x, r.wall_y, r.extra_m, r.delay_ms),
        (was.x, was.y, was.z, was.x, was.y, was.extra_m, was.delay_ms)
    );
    assert_eq!(after[1..], before[1..]);

    // A panel of the older kind, drawn on the wall with no depth: on the wall as before.
    let mut lay = bare.clone();
    let at = if matches!(was.wall, Wall::Left | Wall::Right) { was.y } else { was.x };
    lay.panels.push(Panel { wall: was.wall, at, width: PANEL_WIDTH_M, coord: None });
    let r = analyze(&lay).reflections[0];
    assert!(r.treated && r.panel.is_none());
    assert_eq!((r.x, r.y, r.z, r.extra_m, r.delay_ms), (was.x, was.y, was.z, was.extra_m, was.delay_ms));

    // A soffit against the wall is not a panel mounted on it: on the wall as before.
    let mut lay = bare.clone();
    let mut soffit = RoomObject::new(ObjectKind::Soffit, 0.0, was.y);
    soffit.x = if was.wall == Wall::Left { 0.0 } else { room().width - soffit.w };
    lay.objects = vec![soffit];
    let listed = analyze(&lay).reflections;
    let r =
        listed.iter().find(|r| r.speaker == was.speaker && r.wall == was.wall).expect("the reflection is still listed");
    assert!(r.treated && r.panel.is_none() && (r.x, r.y) == (was.x, was.y), "{r:?}");
}

#[test]
fn a_panel_that_is_switched_off_or_stands_free_changes_no_reflection() {
    let bare = stereo();
    let a = analyze(&bare);
    let mut lay = bare.clone();
    lay.objects = a.reflections.iter().map(|r| RoomObject { disabled: true, ..panel_at(r) }).collect();
    for c in &a.ceiling_reflections {
        let p = RoomObject::ceiling_panel(ObjectKind::Panel10, c.x, c.y, true);
        lay.objects.push(RoomObject { disabled: true, ..p });
    }
    let b = analyze(&lay);
    assert_eq!(b.reflections, a.reflections);
    assert_eq!(b.ceiling_reflections, a.ceiling_reflections);
    assert_eq!(b.floor_reflections, a.floor_reflections);
    assert_eq!(b.scores, a.scores);
    assert_eq!(b.tips, a.tips);
    // Every bounce of the bare room is on a wall or on the ceiling.
    assert!(a.reflections.iter().all(|r| r.panel.is_none() && (r.x, r.y) == (r.wall_x, r.wall_y)));
    assert!(a.ceiling_reflections.iter().all(|c| c.panel.is_none() && c.z == 2.6));

    // A panel standing in the room, clear of every path, has no wall behind it.
    let mut lay = bare.clone();
    lay.objects = vec![RoomObject::sized(ObjectKind::Panel10, 2.2, 5.2, 0.10, 0.60)];
    assert_eq!(analyze(&lay).reflections, a.reflections);
}

/// A 10 cm ceiling panel over every ceiling bounce of `bare`, each with the air gap `gap`.
pub(super) fn with_ceiling_panels(bare: &Layout, gap: Option<f64>) -> Layout {
    let mut lay = bare.clone();
    lay.objects = analyze(bare)
        .ceiling_reflections
        .iter()
        .map(|c| RoomObject { air_gap: gap, ..RoomObject::ceiling_panel(ObjectKind::Panel10, c.x, c.y, true) })
        .collect();
    lay
}

#[test]
fn a_ceiling_panel_reflects_off_its_underside_as_in_the_simulation() {
    let bare = stereo();
    let before = analyze(&bare).ceiling_reflections;
    assert_eq!(before.len(), 2);
    for gap in [None, Some(0.10)] {
        let lay = with_ceiling_panels(&bare, gap);
        let after = analyze(&lay).ceiling_reflections;
        assert_eq!(after.len(), 2);
        let underside = 2.6 - 0.10 - gap.unwrap_or(0.0);
        for (c, was) in after.iter().zip(&before) {
            assert_eq!(c.speaker, was.speaker);
            let k = c.panel.expect("off the underside of a panel");
            let o = lay.objects[k];
            assert!(c.treated && o.is_ceiling_panel());
            // On the underside, within the panel's outline.
            assert!((c.z - underside).abs() < 1e-9, "{c:?}");
            assert!(c.x >= o.x && c.x <= o.x + o.w && c.y >= o.y && c.y <= o.y + o.d, "{c:?}");
            let (s, e, p) = (lay.speakers[c.speaker].pos, lay.seat, Point3::new(c.x, c.y, c.z));
            assert!(c.extra_m < was.extra_m && c.delay_ms < was.delay_ms, "{c:?} {was:?}");
            assert!((s.dist(&p) + p.dist(&e) - s.dist(&e) - c.extra_m).abs() < 1e-9, "{c:?}");
            assert!((c.delay_ms - c.extra_m / SPEED_OF_SOUND * 1000.0).abs() < 1e-12);
            // The simulation: the same point within 1 mm and the same delay within 0.01 ms, and
            // no reflection off the ceiling above the panel.
            let sim = simulated(&lay, c.speaker);
            let e = off_object(&sim, k, p);
            assert!(e.point.dist(&p) < 1e-3, "{c:?} {e:?}");
            assert!((e.delay_ms - c.delay_ms).abs() < 0.01, "{c:?} {e:?}");
            assert!(!sim.iter().any(|e| e.surface == Surface::Ceiling), "{sim:?}");
        }
    }
}

#[test]
fn a_covered_ceiling_bounce_with_no_bounce_on_the_underside_stays_on_the_ceiling() {
    let bare = stereo();
    let was = analyze(&bare).ceiling_reflections[0];
    // The bounce on an underside is nearer the seat than the one on the ceiling. A panel that
    // ends 1 cm short of the ceiling's point still counts as over it, and has no bounce.
    let mut p = RoomObject::ceiling_panel(ObjectKind::Panel10, was.x, was.y, true);
    assert!(bare.seat.y > was.y);
    p.y = was.y - 0.01 - p.d;
    let mut lay = bare.clone();
    lay.objects = vec![p];
    let c = analyze(&lay).ceiling_reflections[0];
    assert!(c.treated && c.panel.is_none());
    assert_eq!(CeilingReflection { covered: false, treated: false, ..c }, was);
    // A click on its marker takes that panel away.
    assert_eq!(lay.toggle_ceiling_panel(&c), CeilingToggle::Removed(0));
    assert!(lay.objects.is_empty());
}

#[test]
fn a_ceiling_panel_in_a_leg_with_no_bounce_on_its_underside_takes_the_reflection() {
    let bare = stereo();
    let was = analyze(&bare).ceiling_reflections[0];
    // A panel hung 30 cm under the ceiling that starts 10 cm past the ceiling's point, towards
    // the seat: the sound going down to the seat passes through it, and the bounce on its
    // underside would be short of its edge.
    let mut p = RoomObject::ceiling_panel(ObjectKind::Panel10, was.x, was.y, true);
    assert!(bare.seat.y > was.y);
    p.y = was.y + 0.10;
    p.air_gap = Some(0.30);
    let mut lay = bare.clone();
    lay.objects = vec![p];
    assert_eq!(lay.ceiling_panel_over(was.x, was.y), None);
    // As on a wall, the panel takes the reflection: the marker stays on the ceiling, treated.
    let c = analyze(&lay).ceiling_reflections[0];
    assert!(c.treated && c.panel.is_none() && c.through == Some(0), "{c:?}");
    assert_eq!(CeilingReflection { covered: false, treated: false, through: None, ..c }, was);
    // The simulation has no ceiling reflection of that speaker at all.
    assert!(!simulated(&lay, c.speaker).iter().any(|e| e.surface == Surface::Ceiling));
    // The other speaker's reflection is as it was: the panel is not in its path.
    let (with, without) = (analyze(&lay), analyze(&bare));
    let others = |a: &[CeilingReflection]| a.iter().filter(|o| o.speaker != c.speaker).copied().collect::<Vec<_>>();
    assert!(!others(&with.ceiling_reflections).is_empty());
    assert_eq!(others(&with.ceiling_reflections), others(&without.ceiling_reflections));
    // A click on its marker takes that panel away and adds none.
    assert_eq!(lay.ceiling_panel_treating(&c), Some(0));
    assert_eq!(lay.toggle_ceiling_panel(&c), CeilingToggle::Removed(0));
    assert!(lay.objects.is_empty());
    // A marker from before the panel was disabled or taken down adds a panel as before.
    let mut off = bare.clone();
    off.objects = vec![RoomObject { disabled: true, ..p }];
    assert_eq!(off.ceiling_panel_treating(&c), None);
    assert_eq!(bare.ceiling_panel_treating(&c), None);
}

#[test]
fn a_click_on_a_ceiling_marker_adds_one_panel_and_the_next_removes_it() {
    let mut lay = stereo();
    lay.objects = vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.2)];
    for gap in [None, Some(0.10)] {
        let bare = analyze(&lay).ceiling_reflections[0];
        assert!(!bare.treated && bare.panel.is_none());
        assert_eq!(lay.toggle_ceiling_panel(&bare), CeilingToggle::Added(1));
        lay.objects[1].air_gap = gap;
        // The marker is now on the underside of the new panel.
        let on_panel = analyze(&lay).ceiling_reflections[0];
        assert!(on_panel.treated && on_panel.panel == Some(1) && on_panel.z < bare.z, "{on_panel:?}");
        assert_ne!((on_panel.x, on_panel.y), (bare.x, bare.y));
        assert_eq!(lay.ceiling_panel_treating(&on_panel), Some(1));
        // A click on it removes that panel and adds none.
        assert_eq!(lay.toggle_ceiling_panel(&on_panel), CeilingToggle::Removed(1));
        assert_eq!(lay.objects, vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.2)]);
        assert_eq!(analyze(&lay).ceiling_reflections[0], bare);
    }

    // Two panels over the point, one hung under the other: the sound bounces off the lower
    // one, and that is the one a click removes.
    let bare = analyze(&lay).ceiling_reflections[0];
    let upper = RoomObject::ceiling_panel(ObjectKind::Panel10, bare.x, bare.y, true);
    let lower = RoomObject { air_gap: Some(0.20), ..upper };
    lay.objects = vec![upper, lower];
    let c = analyze(&lay).ceiling_reflections[0];
    assert!(c.panel == Some(1) && (c.z - 2.3).abs() < 1e-9, "{c:?}");
    assert_eq!(lay.ceiling_panel_over(c.x, c.y), Some(0));
    assert_eq!(lay.ceiling_panel_treating(&c), Some(1));
    assert_eq!(lay.toggle_ceiling_panel(&c), CeilingToggle::Removed(1));
    assert_eq!(lay.objects, vec![upper]);
    // A marker from before a change of the objects: the panel over its point.
    let stale = CeilingReflection { panel: Some(7), ..c };
    assert_eq!(lay.ceiling_panel_treating(&stale), Some(0));
    let moved = CeilingReflection { panel: Some(0), x: 0.3, y: 0.3, ..c };
    assert_eq!(lay.ceiling_panel_treating(&moved), None);
}

#[test]
fn a_wall_marker_on_a_panel_face_still_finds_its_panel() {
    use crate::treatment::covers_wall_reflection;
    let bare = stereo();
    let before = analyze(&bare).reflections;
    for gap in [None, Some(0.10), Some(0.30)] {
        let mut lay = bare.clone();
        lay.objects = before.iter().map(|r| RoomObject { air_gap: gap, ..panel_at(r) }).collect();
        for r in analyze(&lay).reflections {
            let k = r.panel.expect("off the face of a panel");
            // The lookup a click on the marker makes, with the point of the wall behind it and
            // with the bounce point itself.
            let coord = if matches!(r.wall, Wall::Left | Wall::Right) { r.wall_x } else { r.wall_y };
            assert_eq!(covers_wall_reflection(lay.room, &lay.objects, r.wall, coord, r.wall_x, r.wall_y, r.z), Some(k));
            assert_eq!(covers_wall_reflection(lay.room, &lay.objects, r.wall, coord, r.x, r.y, r.z), Some(k));
        }
    }
}

#[test]
fn a_reflection_off_a_panel_on_a_wall_belongs_to_that_wall() {
    use crate::acoustics::surface_wall;
    let bare = stereo();
    let a = analyze(&bare);
    let mut lay = bare.clone();
    lay.objects = a.reflections.iter().map(|r| RoomObject { air_gap: Some(0.10), ..panel_at(r) }).collect();
    let on_walls = lay.objects.len();
    // A ceiling panel, a panel standing free in the room, and a cabinet against a wall.
    let c = a.ceiling_reflections[0];
    lay.objects.push(RoomObject::ceiling_panel(ObjectKind::Panel10, c.x, c.y, true));
    lay.objects.push(RoomObject::sized(ObjectKind::Panel10, 2.2, 5.2, 0.10, 0.60));
    lay.objects.push(RoomObject::new(ObjectKind::Cabinet, 0.3, 5.0));
    for (k, o) in lay.objects.iter().enumerate() {
        // Any face of it.
        for top in [false, true] {
            let wall = surface_wall(&lay, Surface::Object { index: k, top });
            assert_eq!(wall, crate::mounting::backing_wall(lay.room, o));
            assert_eq!(wall.is_some(), k < on_walls, "{o:?}");
        }
    }
    for r in analyze(&lay).reflections {
        let e = off_object(&simulated(&lay, r.speaker), r.panel.unwrap(), Point3::new(r.x, r.y, r.z));
        assert_eq!(surface_wall(&lay, e.surface), Some(r.wall));
    }
    assert_eq!(surface_wall(&lay, Surface::Wall(Wall::Back)), Some(Wall::Back));
    for other in [Surface::Bay, Surface::Floor, Surface::Ceiling, Surface::Object { index: 99, top: false }] {
        assert_eq!(surface_wall(&lay, other), None);
    }
}

#[test]
fn tips_keep_their_meaning_with_the_bounce_on_a_panel() {
    let bare = stereo();
    let a = analyze(&bare);
    let wall_tip = |a: &Analysis| a.tips.iter().any(|t| t.text.contains("A panel at its marker reduces it"));
    assert!(wall_tip(&a), "{:?}", a.tips);
    // Panels on every wall and ceiling bounce: that tip goes, and each reflection off a panel is
    // weaker than the one off the bare wall was.
    let mut lay = with_ceiling_panels(&bare, Some(0.10));
    lay.objects.extend(a.reflections.iter().map(panel_at));
    let b = analyze(&lay);
    assert!(!wall_tip(&b), "{:?}", b.tips);
    assert!(b.reflections.iter().zip(&a.reflections).all(|(r, was)| r.treated && r.level_db < was.level_db - 3.0));
    assert!(b.ceiling_reflections.iter().all(|c| c.treated));
    // A new panel still goes to an untreated bounce on a wall, flush with that wall.
    lay.objects.pop();
    let next = lay.new_object(ObjectKind::Panel10);
    let open = analyze(&lay).reflections.into_iter().find(|r| !r.treated).unwrap();
    assert!(open.panel.is_none());
    assert_eq!(crate::mounting::backing_wall(lay.room, &next), Some(open.wall));
    assert!(next.gap(open.x, open.y) <= 0.0, "{next:?} {open:?}");
}

#[test]
fn a_layout_saved_before_loads_and_saves_unchanged() {
    // A wall panel and a ceiling panel.
    let o = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60);
    let mut lay = stereo();
    let c = analyze(&lay).ceiling_reflections[0];
    lay.objects = vec![o, RoomObject::ceiling_panel(ObjectKind::Panel10, c.x, c.y, true)];
    let lay: Layout = serde_json::from_str(&serde_json::to_string(&lay).unwrap()).unwrap();
    let old = serde_json::to_string(&lay).unwrap();
    let loaded: Layout = serde_json::from_str(&old).unwrap();
    assert_eq!(loaded, lay);
    // Working out the reflections changes nothing that is saved.
    let a = analyze(&loaded);
    assert!(a.ceiling_reflections[0].panel == Some(1));
    assert_eq!(serde_json::to_string(&loaded).unwrap(), old);
    // A layout with no panel saves as it did: nothing new is written.
    let plain = serde_json::to_string(&stereo()).unwrap();
    for key in ["wall_x", "wall_y", "\"panel\""] {
        assert!(!old.contains(key) && !plain.contains(key), "{key}");
    }
}

#[test]
fn a_reflection_off_a_bays_angled_pane_stays_on_the_pane() {
    use crate::room::{Bay, SlopeWall};
    let bay = Bay { front: 0.8, offset: -2.0, ..Bay::new(SlopeWall::Left) };
    let room = RoomDims::new(5.1, 6.0, 2.5).with_bay(Some(bay)).normalized();
    let walls = room.wall_segments();
    let on_pane = |r: &Reflection| walls.iter().any(|s| !s.is_axis() && s.contains_xy(r.wall_x, r.wall_y, 0.01));
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.objects.clear();
    lay.panels.clear();
    lay.speakers[0].pos.x = 1.5;
    lay.speakers[0].pos.y = 1.5;
    let before = analyze(&lay).reflections;
    let at = before.iter().position(|r| r.speaker == 0 && r.wall == Wall::Left).unwrap();
    assert!(on_pane(&before[at]) && !before[at].treated, "{:?}", before[at]);
    // A panel on the flat part of the left wall, 30 cm off it, that a leg of that path passes
    // through and whose front face has a bounce of the same speaker.
    let panel = RoomObject { air_gap: Some(0.30), ..RoomObject::sized(ObjectKind::Panel10, 0.6, 1.35, 0.10, 1.2) };
    assert_eq!(crate::mounting::backing_wall_coord(room, &panel), Some((Wall::Left, 0.6)));
    lay.objects = vec![panel];
    let after = analyze(&lay).reflections;
    assert_eq!(after.len(), before.len());
    // The pane is not the wall the panel is mounted on: the marker stays on the pane, treated.
    let r = after[at];
    assert!(r.treated && r.panel.is_none(), "{r:?}");
    assert_eq!(
        (r.x, r.y, r.z, r.extra_m, r.delay_ms),
        (before[at].x, before[at].y, before[at].z, before[at].extra_m, before[at].delay_ms)
    );
    // No bounce is put on that panel's face here: both reflections it takes stay where they were.
    assert!(after.iter().all(|r| r.panel.is_none()), "{after:?}");
    // A bounce on a face is in front of the stretch of wall its panel is mounted on: a panel over
    // the other speaker's bounce on the flat part of the left wall takes it on its face.
    let flat = before.iter().find(|r| r.speaker == 1 && r.wall == Wall::Left).unwrap();
    assert!(!on_pane(flat) && flat.wall_x == 0.6, "{flat:?}");
    lay.objects = vec![RoomObject::sized(ObjectKind::Panel10, 0.6, flat.y - 0.6, 0.10, 1.2)];
    let faced: Vec<Reflection> = analyze(&lay).reflections.into_iter().filter(|r| r.panel.is_some()).collect();
    assert_eq!(faced.len(), 1, "{faced:?}");
    let r = faced[0];
    assert!(r.speaker == 1 && r.panel == Some(0) && (r.x - 0.7).abs() < 1e-9, "{r:?}");
    assert!(!on_pane(&r) && r.wall == Wall::Left && r.wall_x == 0.6, "{r:?}");
}

#[test]
fn a_click_on_a_wall_marker_removes_the_panel_the_reflection_is_off() {
    use crate::treatment::{covers_wall_reflection, wall_panel_treating};
    let bare = stereo();
    let was = analyze(&bare).reflections[0];
    // Two panels over the same stretch of wall, the second one 20 cm off it: the sound bounces
    // off the second, and that is the one that treats the reflection.
    let flush = panel_at(&was);
    let spaced = RoomObject { air_gap: Some(0.20), ..flush };
    let mut lay = bare.clone();
    lay.objects = vec![flush, spaced];
    let r = analyze(&lay).reflections[0];
    assert!(r.panel == Some(1) && r.treated, "{r:?}");
    let coord = r.wall_x;
    let treating = |objects: &[RoomObject], panel: Option<usize>, y: f64| {
        wall_panel_treating(lay.room, objects, panel, r.wall, coord, r.wall_x, y, r.z)
    };
    assert_eq!(covers_wall_reflection(lay.room, &lay.objects, r.wall, coord, r.wall_x, r.wall_y, r.z), Some(0));
    assert_eq!(treating(&lay.objects, r.panel, r.wall_y), Some(1));
    // The simulation has it off the same panel, at the same point.
    let p = Point3::new(r.x, r.y, r.z);
    let sim = simulated(&lay, r.speaker);
    assert!(off_object(&sim, 1, p).point.dist(&p) < 1e-3, "{r:?}");
    assert!(!sim
        .iter()
        .any(|e| matches!(e.surface, Surface::Object { index: 0, top: false }) && e.point.dist(&p) < 0.5));
    // With the wall's coordinate not known, the panel is still found.
    assert_eq!(wall_panel_treating(lay.room, &lay.objects, r.panel, r.wall, 99.0, r.wall_x, r.wall_y, r.z), Some(1));
    // A marker from before a change of the objects: the piece covering the wall's point.
    assert_eq!(treating(&lay.objects, Some(7), r.wall_y), Some(0));
    assert_eq!(treating(&lay.objects, None, r.wall_y), Some(0));
    assert_eq!(treating(&lay.objects, Some(1), r.wall_y + 2.0), None);
    let off = [flush, RoomObject { disabled: true, ..spaced }];
    assert_eq!(treating(&off, Some(1), r.wall_y), Some(0));
    let other_wall = if r.wall == Wall::Left { Wall::Right } else { Wall::Left };
    assert_eq!(wall_panel_treating(lay.room, &lay.objects, Some(1), other_wall, 99.0, r.wall_x, r.wall_y, r.z), None);
}

/// Whether two calculated values agree to nine significant figures. The last few bits of a
/// result differ between systems, whose mathematical functions round differently.
fn close(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1e-9 * got.abs().max(want.abs()).max(1.0)
}

#[test]
fn a_room_with_no_panels_has_the_reflections_and_scores_it_had() {
    // The values from before a bounce could be on a panel's face.
    let a = analyze(&stereo());
    let walls = [
        (0, Wall::Right, 4.5, 2.552, 3.2077163423047312, 9.34649283888325, -7.180460130122061),
        (0, Wall::Left, 0.0, 1.7733333333333334, 1.33315106289955, 3.8844727939963577, -5.314002681840847),
        (1, Wall::Right, 4.5, 1.7733333333333334, 1.33315106289955, 3.8844727939963577, -5.314002681840847),
        (1, Wall::Left, 0.0, 2.552, 3.2077163423047312, 9.34649283888325, -7.180460130122061),
    ];
    assert_eq!(a.reflections.len(), walls.len());
    for (r, (speaker, wall, x, y, extra_m, delay_ms, level_db)) in a.reflections.iter().zip(walls) {
        assert_eq!((r.speaker, r.wall), (speaker, wall));
        let got = [r.x, r.y, r.extra_m, r.delay_ms, r.level_db];
        let want = [x, y, extra_m, delay_ms, level_db];
        assert!(got.iter().zip(want).all(|(g, w)| close(*g, w)), "{got:?} is not {want:?}");
    }
    let ceiling = [
        (0, 1.7056451612903225, 2.3070967741935484, 2.6, 1.2739543963394602, 3.7119883343224362, false),
        (1, 2.7943548387096775, 2.3070967741935484, 2.6, 1.2739543963394602, 3.7119883343224362, false),
    ];
    assert_eq!(a.ceiling_reflections.len(), ceiling.len());
    for (c, (speaker, x, y, z, extra_m, delay_ms, treated)) in a.ceiling_reflections.iter().zip(ceiling) {
        assert_eq!((c.speaker, c.treated), (speaker, treated));
        let got = [c.x, c.y, c.z, c.extra_m, c.delay_ms];
        let want = [x, y, z, extra_m, delay_ms];
        assert!(got.iter().zip(want).all(|(g, w)| close(*g, w)), "{got:?} is not {want:?}");
    }
    let s = a.scores;
    assert!(s.consistency.is_some() && s.image.is_some(), "{s:?}");
    let got = [s.overall, s.bass, s.consistency.unwrap(), s.image.unwrap(), s.boundary, s.rough_db];
    // `boundary` (and thus `overall`) reflects 90° baffle shielding on the floor image (`wz = side_shield`).
    let want = [
        32.440368351569724,
        9.74191281789351,
        91.99685345917271,
        78.56791804319127,
        24.336737153916353,
        6.9154852309263894,
    ];
    assert!(got.iter().zip(want).all(|(g, w)| close(*g, w)), "{got:?} is not {want:?}");
}
