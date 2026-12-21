//! A first reflection that a panel takes follows that panel's own material in the plan: its
//! level is the one the 3D simulation gives ([`crate::acoustics`]), and it counts as treated
//! only if the panel absorbs enough in the mids and treble.

use super::panel_face_tests::{off_object, panel_at, simulated, stereo, with_ceiling_panels};
use super::*;
use crate::acoustics::{treats_reflection, Bands, Surface, PANELS, RUG, WALLS};
use crate::ceiling_panel::CeilingToggle;
use crate::panel_type::{report_type, PanelType};

/// A panel type that absorbs about half as much as a rug from 500 Hz up.
fn weak_type(id: u32) -> PanelType {
    PanelType::new(id, "Thin felt", [0.02, 0.05, 0.10, 0.20, 0.30, 0.35])
}

/// `bare` with a 10 cm wall panel of the panel type `id` on every wall bounce.
fn with_wall_panels(bare: &Layout, id: Option<u32>) -> Layout {
    let mut lay = bare.clone();
    lay.objects = analyze(bare).reflections.iter().map(|r| RoomObject { panel_type: id, ..panel_at(r) }).collect();
    lay
}

/// The level the simulation gives the reflection `r` off its panel, as the plan states it: the
/// loudest of the 1, 2 and 4 kHz octaves.
fn simulated_level(lay: &Layout, r: &Reflection) -> f64 {
    let e = off_object(&simulated(lay, r.speaker), r.panel.unwrap(), Point3::new(r.x, r.y, r.z));
    e.level_db[3..].iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

#[test]
fn one_rule_says_what_treats_a_reflection() {
    // A rug is the measure; the built-in pieces pass it, a bare wall does not.
    assert!(treats_reflection(RUG.alpha) && treats_reflection(PANELS.alpha) && !treats_reflection(WALLS.alpha));
    for kind in [ObjectKind::Soffit, ObjectKind::Panel5, ObjectKind::Panel10, ObjectKind::Panel15] {
        assert!(treats_reflection(crate::treatment::material_for(kind).unwrap().alpha), "{kind:?}");
    }
    // The mean over 500 Hz to 4 kHz decides, not the bass and not one band.
    let at = |mids: f64| -> Bands { [1.0, 1.0, mids, mids, mids, mids] };
    assert!(treats_reflection(at(0.5)) && !treats_reflection(at(0.49)));
    assert!(treats_reflection([0.0, 0.0, 0.0, 0.0, 1.0, 1.0]) && !treats_reflection([1.0, 1.0, 0.0, 0.0, 0.9, 1.0]));
    assert!(treats_reflection(report_type(1).octave_alpha().unwrap()));
    assert!(!treats_reflection(weak_type(1).octave_alpha().unwrap()));
}

#[test]
fn a_wall_panel_that_absorbs_little_leaves_its_reflection_untreated() {
    let bare = stereo();
    let before = analyze(&bare).reflections;
    let mut lay = with_wall_panels(&bare, Some(1));
    lay.panel_types = vec![weak_type(1)];
    let a = analyze(&lay);
    assert_eq!(a.reflections.len(), 4);
    for (r, was) in a.reflections.iter().zip(&before) {
        // Off the face of the panel, covered and not treated, at the level of the simulation.
        assert!(r.panel.is_some() && r.covered && !r.treated, "{r:?}");
        let sim = simulated_level(&lay, r);
        assert!((r.level_db - sim).abs() < 1e-6, "{r:?} {sim}");
        // Weaker than off the bare wall by what the type absorbs, no more.
        assert!(r.level_db < was.level_db && r.level_db > was.level_db - 3.0, "{r:?} {was:?}");
    }
    // The air gap changes the bass only: the same marker and level.
    let mut spaced = lay.clone();
    spaced.objects.iter_mut().for_each(|o| o.air_gap = Some(0.10));
    for r in &analyze(&spaced).reflections {
        assert!(r.covered && !r.treated, "{r:?}");
        assert!((r.level_db - simulated_level(&spaced, r)).abs() < 1e-6, "{r:?}");
    }
    // No tip asks for a panel where one is, and a new panel does not go over one of them.
    assert!(!a.tips.iter().any(|t| t.text.contains("A panel at its marker reduces it")), "{:?}", a.tips);
    let next = lay.new_object(ObjectKind::Panel10);
    for o in &lay.objects {
        let apart = next.x + next.w <= o.x + 1e-9
            || o.x + o.w <= next.x + 1e-9
            || next.y + next.d <= o.y + 1e-9
            || o.y + o.d <= next.y + 1e-9;
        assert!(apart, "{next:?} {o:?}");
    }
    // With one of them taken away the tip is back and the new panel goes there.
    let gone = lay.objects.pop().unwrap();
    let open = analyze(&lay);
    assert!(open.tips.iter().any(|t| t.text.contains("A panel at its marker reduces it")), "{:?}", open.tips);
    let next = lay.new_object(ObjectKind::Panel10);
    assert!((next.x - gone.x).abs() < 1e-9 && (next.y - gone.y).abs() < 1e-9, "{next:?} {gone:?}");
}

#[test]
fn a_wall_panel_of_a_type_that_absorbs_well_treats_its_reflection() {
    let bare = stereo();
    let before = analyze(&bare).reflections;
    let mut lay = with_wall_panels(&bare, Some(2));
    lay.panel_types = vec![weak_type(1), report_type(2)];
    let after = analyze(&lay).reflections;
    for (r, was) in after.iter().zip(&before) {
        assert!(r.panel.is_some() && r.covered && r.treated, "{r:?}");
        assert!((r.level_db - simulated_level(&lay, r)).abs() < 1e-6, "{r:?}");
        assert!(r.level_db < was.level_db - 10.0, "{r:?} {was:?}");
    }
    // One panel changed to the weak type: only its reflection changes.
    lay.objects[0].panel_type = Some(1);
    let mixed = analyze(&lay).reflections;
    let k = mixed.iter().position(|r| r.panel == Some(0)).unwrap();
    assert!(!mixed[k].treated && mixed[k].level_db > after[k].level_db + 10.0);
    assert!(mixed.iter().zip(&after).enumerate().all(|(i, (m, r))| i == k || m == r));
}

#[test]
fn the_built_in_panels_treat_a_reflection_at_the_level_they_always_had() {
    let bare = stereo();
    for kind in [ObjectKind::Panel5, ObjectKind::Panel10, ObjectKind::Panel15] {
        let Some(thick) = kind.nominal_thickness_m() else { panic!("{kind:?}") };
        for gap in [None, Some(0.10)] {
            let mut lay = with_wall_panels(&bare, None);
            for o in &mut lay.objects {
                let on_right = o.x > 1.0;
                *o = RoomObject { kind, air_gap: gap, w: thick, x: if on_right { 4.5 - thick } else { 0.0 }, ..*o };
            }
            let built_in = analyze(&lay).reflections;
            assert_eq!(built_in.len(), 4);
            // The fixed panel material, whatever the thickness: the level worked out from it.
            for r in &built_in {
                assert!(r.panel.is_some() && r.covered && r.treated, "{kind:?} {r:?}");
                let (sp, seat) = (&lay.speakers[r.speaker], lay.seat);
                let path = sp.pos.dist(&seat) + r.extra_m;
                let axis = lay.speaker_axis_3d(r.speaker);
                let level = reflection_level_db(sp.pos, axis, seat, Point3::new(r.x, r.y, r.z), path, &PANELS);
                assert!(close(r.level_db, level), "{kind:?} {r:?} {level}");
            }
            // A panel type with that material's values gives the same reflections, and so does
            // a panel that names a type the layout does not have.
            let mut typed = lay.clone();
            typed.panel_types = vec![PanelType::new(1, "As built in", PANELS.alpha)];
            typed.objects.iter_mut().for_each(|o| o.panel_type = Some(1));
            assert_eq!(analyze(&typed).reflections, built_in, "{kind:?}");
            typed.panel_types.clear();
            assert_eq!(analyze(&typed).reflections, built_in, "{kind:?}");
        }
    }
}

#[test]
fn a_panel_drawn_on_the_wall_still_treats_its_reflection() {
    let mut lay = stereo();
    let was = analyze(&lay).reflections[0];
    let at = if matches!(was.wall, Wall::Left | Wall::Right) { was.y } else { was.x };
    lay.panels.push(Panel { wall: was.wall, at, width: PANEL_WIDTH_M, coord: None });
    let r = analyze(&lay).reflections[0];
    assert!(r.covered && r.treated && r.panel.is_none() && r.through.is_none(), "{r:?}");
    let (sp, seat) = (&lay.speakers[r.speaker], lay.seat);
    let path = sp.pos.dist(&seat) + r.extra_m;
    let level =
        reflection_level_db(sp.pos, lay.speaker_axis_3d(r.speaker), seat, Point3::new(r.x, r.y, r.z), path, &PANELS);
    assert!(close(r.level_db, level), "{r:?} {level}");
}

#[test]
fn a_ceiling_panel_that_absorbs_little_leaves_its_reflection_untreated() {
    let mut bare = stereo();
    bare.speakers[0].pos = Point3::new(1.25, 1.0, 1.0);
    bare.speakers[1].pos = Point3::new(3.25, 1.0, 1.0);
    bare.seat = Point3::new(2.25, 4.0, 1.2);
    let before = analyze(&bare).ceiling_reflections;
    assert!(before.iter().all(|c| !c.covered && !c.treated));
    let ceiling_tip = |a: &Analysis| a.tips.iter().any(|t| t.text.contains("A ceiling panel at its marker reduces it"));
    let a = analyze(&bare);
    assert!(ceiling_tip(&a), "{:?}", a.tips);
    for gap in [None, Some(0.10)] {
        // The built-in panel treats it, as before.
        let mut lay = with_ceiling_panels(&bare, gap);
        let built_in = analyze(&lay);
        assert!(built_in.ceiling_reflections.iter().all(|c| c.panel.is_some() && c.covered && c.treated));
        assert!(!ceiling_tip(&built_in));
        // A type that absorbs well: the same reflections.
        lay.panel_types = vec![weak_type(1), report_type(2)];
        lay.objects.iter_mut().for_each(|o| o.panel_type = Some(2));
        assert_eq!(analyze(&lay).ceiling_reflections, built_in.ceiling_reflections);
        // The weak type: the same points on the undersides, covered and not treated, and no tip
        // asks for a second panel there.
        lay.objects.iter_mut().for_each(|o| o.panel_type = Some(1));
        let weak = analyze(&lay);
        for (c, was) in weak.ceiling_reflections.iter().zip(&built_in.ceiling_reflections) {
            assert!(c.covered && !c.treated, "{c:?}");
            assert_eq!(CeilingReflection { treated: true, ..*c }, *was);
            // The simulation has its reflection off that panel well above a treated one.
            let sim = simulated(&lay, c.speaker);
            let e = off_object(&sim, c.panel.unwrap(), Point3::new(c.x, c.y, c.z));
            assert!(matches!(e.surface, Surface::Object { .. }) && e.level_db[4] > -10.0, "{e:?}");
        }
        assert!(!ceiling_tip(&weak), "{:?}", weak.tips);
        // A click on the marker takes that panel away; it does not add a second one.
        let c = weak.ceiling_reflections[0];
        let mut clicked = lay.clone();
        assert_eq!(clicked.toggle_ceiling_panel(&c), CeilingToggle::Removed(c.panel.unwrap()));
        assert_eq!(clicked.objects.len(), lay.objects.len() - 1);
    }
}

#[test]
fn a_ceiling_panel_of_its_own_thickness_is_judged_by_that_thickness() {
    // Every thickness a ceiling panel can have (2 to 30 cm) absorbs more than a rug does from
    // 500 Hz up, so the marker of a ceiling reflection is the same for all of them. What the
    // thickness changes is the material the panel is judged by.
    let bare = stereo();
    let from_500_hz = |alpha: Bands| alpha[2..].to_vec();
    for gap in [None, Some(0.10)] {
        let built_in = with_ceiling_panels(&bare, gap);
        assert_eq!(taker_material(built_in.room, &built_in.objects[0], &[]), PANELS);
        for thickness in [0.02, 0.03, 0.08, 0.20, 0.30] {
            let mut lay = built_in.clone();
            lay.objects = lay.objects.iter().map(|o| o.with_thickness(Some(thickness))).collect();
            let o = &lay.objects[0];
            assert!(o.thickness_override().is_some(), "{thickness}");
            // The material of that thickness, with the air gap the panel has.
            let mat = taker_material(lay.room, o, &[]);
            let in_effect = crate::mounting::mounting(lay.room, o).gap;
            assert_eq!(Some(mat), crate::mounting::material_gap(o, &[], in_effect), "{thickness}");
            let flush = crate::treatment::material_of(o, &[]).unwrap();
            assert_eq!(from_500_hz(mat.alpha), from_500_hz(flush.alpha), "{thickness}");
            assert_ne!(from_500_hz(mat.alpha), from_500_hz(PANELS.alpha), "{thickness}");
            assert!(treats_reflection(mat.alpha), "{thickness} {mat:?}");
            for c in &analyze(&lay).ceiling_reflections {
                assert!(c.covered && c.treated, "{thickness} {c:?}");
            }
        }
    }
    // The thinnest panel absorbs less from 500 Hz up than the thickest.
    let thick = |t: f64| built_in_ceiling_panel(&bare).with_thickness(Some(t));
    let mean = |o: RoomObject| from_500_hz(taker_material(bare.room, &o, &[]).alpha).iter().sum::<f64>() / 4.0;
    assert!(mean(thick(0.02)) < mean(thick(0.30)) - 0.05, "{} {}", mean(thick(0.02)), mean(thick(0.30)));
}

/// One of the 10 cm ceiling panels over the ceiling bounces of `bare`.
fn built_in_ceiling_panel(bare: &Layout) -> RoomObject {
    with_ceiling_panels(bare, None).objects[0]
}

#[test]
fn the_piece_over_a_wall_bounce_is_judged_before_a_panel_in_a_leg_of_the_path() {
    let bare = stereo();
    let was = analyze(&bare).reflections[0];
    assert!(matches!(was.wall, Wall::Left | Wall::Right));
    // A soffit over the wall's point, on the side away from the speaker, and beside it, 3 cm
    // from the point on the speaker's side, a wall panel: the sound from the speaker passes
    // through the panel, and the wall's point is under the soffit.
    let towards = (bare.speakers[was.speaker].pos.y - was.y).signum();
    let mut soffit = RoomObject::new(ObjectKind::Soffit, 0.0, 0.0);
    soffit.x = if was.wall == Wall::Left { 0.0 } else { bare.room.width - soffit.w };
    soffit.y = if towards > 0.0 { was.y + 0.01 - soffit.d } else { was.y - 0.01 };
    let mut panel = panel_at(&was);
    panel.y = if towards > 0.0 { was.y + 0.03 } else { was.y - 0.03 - panel.d };
    let mut lay = bare.clone();
    lay.objects = vec![soffit, panel];
    lay.panel_types = vec![weak_type(1), report_type(2)];
    let the_reflection = |lay: &Layout| {
        let all = analyze(lay).reflections;
        *all.iter().find(|r| r.speaker == was.speaker && r.wall == was.wall).expect("the reflection is still listed")
    };
    let level_with = |lay: &Layout, r: &Reflection, mat: &crate::acoustics::Material| {
        let (sp, seat) = (&lay.speakers[r.speaker], lay.seat);
        let path = sp.pos.dist(&seat) + r.extra_m;
        reflection_level_db(sp.pos, lay.speaker_axis_3d(r.speaker), seat, Point3::new(r.x, r.y, r.z), path, mat)
    };
    // The piece a click on the marker removes is the soffit.
    let clicked = |lay: &Layout, r: &Reflection| {
        crate::treatment::covers_wall_reflection(lay.room, &lay.objects, r.wall, r.wall_x, r.wall_x, r.wall_y, r.z)
    };

    // A built-in soffit and a panel that absorbs little: treated, at the soffit's level.
    lay.objects[1].panel_type = Some(1);
    let r = the_reflection(&lay);
    assert!(r.panel.is_none() && r.through == Some(1) && clicked(&lay, &r) == Some(0), "{r:?}");
    assert!(r.covered && r.treated, "{r:?}");
    assert!(close(r.level_db, level_with(&lay, &r, &PANELS)), "{r:?}");

    // A soffit that absorbs little and a panel that absorbs well: covered, not treated, at the
    // level of the soffit's panel type.
    lay.objects[0].panel_type = Some(1);
    lay.objects[1].panel_type = Some(2);
    let r = the_reflection(&lay);
    assert!(r.panel.is_none() && r.through == Some(1) && clicked(&lay, &r) == Some(0), "{r:?}");
    assert!(r.covered && !r.treated, "{r:?}");
    let weak = taker_material(lay.room, &lay.objects[0], &lay.panel_types);
    assert_eq!(weak.alpha, weak_type(1).octave_alpha().unwrap());
    assert!(close(r.level_db, level_with(&lay, &r, &weak)), "{r:?}");
}

/// `bare` with a 1.2 m wide window on each side wall where the nearer speaker's first reflection
/// lands, with `drapes` (`closed` or open).
fn with_windows(bare: &Layout, drapes: Drapes, closed: bool) -> Layout {
    let mut lay = bare.clone();
    for wall in [Wall::Left, Wall::Right] {
        let r = analyze(bare)
            .reflections
            .into_iter()
            .filter(|r| r.wall == wall)
            .min_by(|a, b| a.delay_ms.total_cmp(&b.delay_ms))
            .unwrap();
        let x = if wall == Wall::Left { 0.0 } else { lay.room.width - 0.1 };
        let mut o = RoomObject::sized(ObjectKind::Window, x, r.y - 0.6, 0.1, 1.2);
        o.window.drapes = drapes;
        o.window.drapes_closed = closed;
        lay.objects.push(o);
    }
    lay
}

/// The plan's reflection off the side wall `wall` that the window there takes.
fn off_window(lay: &Layout, wall: Wall) -> Reflection {
    analyze(lay)
        .reflections
        .into_iter()
        .filter(|r| r.wall == wall)
        .min_by(|a, b| a.delay_ms.total_cmp(&b.delay_ms))
        .unwrap()
}

#[test]
fn a_reflection_off_a_window_follows_its_glass_and_drapes_as_in_the_simulation() {
    let bare = stereo();
    let states = [(Drapes::None, false), (Drapes::Light, true), (Drapes::Heavy, true)];
    let wall_level = off_window(&bare, Wall::Right).level_db;
    let mut last = f64::INFINITY;
    for (drapes, closed) in states {
        let lay = with_windows(&bare, drapes, closed);
        let k = lay.objects.len() - 1;
        let r = off_window(&lay, Wall::Right);
        assert!(!r.covered && !r.treated, "{r:?}");
        let e = off_object(&simulated(&lay, r.speaker), k, Point3::new(r.x, r.y, r.z));
        let sim = e.level_db[3..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
        // The simulation bounces off the glass 2 cm in front of the wall: a little shorter path.
        assert!((r.level_db - sim).abs() < 0.3, "{drapes:?}: plan {} simulation {sim}", r.level_db);
        assert!(r.level_db < last, "{drapes:?}: {} after {last}", r.level_db);
        last = r.level_db;
    }
    assert!(last < wall_level - 4.0, "heavy drapes {last} against the bare wall {wall_level}");
}

#[test]
fn closed_drapes_raise_the_early_reflections_score() {
    let bare = stereo();
    let score = |lay: &Layout| analyze(lay).scores.reflections.unwrap();
    let light = score(&with_windows(&bare, Drapes::Light, true));
    let heavy = score(&with_windows(&bare, Drapes::Heavy, true));
    let open = score(&with_windows(&bare, Drapes::Heavy, false));
    assert!(heavy > light && light > score(&bare), "{} {light} {heavy}", score(&bare));
    assert!(heavy > open, "{open} {heavy}");
}

#[test]
fn a_window_away_from_the_bounce_or_disabled_changes_nothing() {
    let bare = stereo();
    let mut lay = with_windows(&bare, Drapes::Heavy, true);
    for o in &mut lay.objects {
        o.disabled = true;
    }
    assert_eq!(analyze(&lay).reflections, analyze(&bare).reflections);
    assert_eq!(analyze(&lay).scores.reflections, analyze(&bare).scores.reflections);
    let mut high = with_windows(&bare, Drapes::Heavy, true);
    for o in &mut high.objects {
        o.window.sill = 1.6; // the glass starts above the bounce
    }
    assert_eq!(analyze(&high).reflections, analyze(&bare).reflections);
}

#[test]
fn a_reflection_off_bay_glass_follows_its_drapes() {
    let mut bare = stereo();
    bare.room = bare.room.with_bay(Some(crate::room::Bay::new(crate::room::SlopeWall::Right)));
    let levels = |lay: &Layout| analyze(lay).reflections.iter().map(|r| r.level_db).collect::<Vec<_>>();
    let mut heavy = bare.clone();
    let mut bay = heavy.room.bay.unwrap();
    bay.glass.drapes = Drapes::Heavy;
    bay.glass.drapes_closed = true;
    heavy.room = heavy.room.with_bay(Some(bay));
    let (a, b) = (levels(&bare), levels(&heavy));
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(&b).any(|(x, y)| y < &(x - 3.0)), "{a:?}\n{b:?}");
}

#[test]
fn a_window_on_a_bay_pane_counts_before_the_bay_glass_behind_it() {
    use super::reflections::{wall_material_at, window_glass};
    let room = RoomDims::new(4.5, 6.0, 2.6).with_bay(Some(crate::room::Bay::new(crate::room::SlopeWall::Back)));
    let seg = room.wall_segments().into_iter().find(|s| s.bay && s.is_axis()).unwrap();
    let ((lo, hi), y) = (seg.span(), seg.coord());
    let mut w = RoomObject::sized(ObjectKind::Window, 0.5 * (lo + hi) - 0.3, y - 0.1, 0.6, 0.1);
    w.window.drapes = Drapes::Heavy;
    w.window.drapes_closed = true;
    let w = w.clamped(room);
    assert!(crate::openings::window_wall(room, &w).is_some(), "{w:?}");
    let p = Point3::new(0.5 * (lo + hi), y, 1.3);
    let heavy = crate::openings::window_material(&w.window);
    assert_eq!(wall_material_at(room, &window_glass(room, &[w]), &seg, p).alpha, heavy.alpha);
    let bay_glass = crate::openings::bay_glass_at(room, seg, [p.x, p.y, p.z]).unwrap();
    assert_eq!(wall_material_at(room, &[], &seg, p).alpha, bay_glass.alpha);
}
