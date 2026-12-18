use crate::acoustics::{object_absorption_on, simulate, SimOptions, BANDS_HZ};
use crate::floor_covering::FloorCovering;
use crate::mounting::{air_gap_limit, gap_frequency_scale, lf_alpha_gap, material_gap, mounting};
use crate::panel_type::PanelType;
use crate::planner::{
    analyze, Layout, LayoutPreset, Liveliness, ObjectKind, RoomObject, CEILING_PANEL_THICKNESS_RANGE_M,
};
use crate::room::RoomDims;
use crate::treatment::{
    apply_modal_damping, lf_alpha, lf_alpha_for_thickness, material_for, material_for_thickness, material_of,
    treatment_box, OTHER_THICKNESS_NAME,
};
use std::sync::atomic::AtomicBool;

const KINDS: [(ObjectKind, f64); 3] =
    [(ObjectKind::Panel5, 0.05), (ObjectKind::Panel10, 0.10), (ObjectKind::Panel15, 0.15)];

fn room() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// A ceiling panel above the middle of the room, `thickness` thick.
fn panel(thickness: f64) -> RoomObject {
    RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true).with_thickness(Some(thickness))
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn a_layout_saved_before_the_thickness_field_loads_and_saves_unchanged() {
    // A ceiling panel as it was saved before: no key for the thickness.
    let old = r#"{"kind":"Panel10","x":1.95,"y":2.4,"w":0.6,"d":1.2,"h":0.0,"air_gap":0.1,"mount":"Ceiling","disabled":false,"open":false,"side_wall":false,"double_door":false,"hinge_flip":false,"window":{"double":false,"drapes":"None","drapes_closed":false,"sill":0.9}}"#;
    let o: RoomObject = serde_json::from_str(old).unwrap();
    assert_eq!(o.thickness, None);
    assert_eq!(o, RoomObject { air_gap: Some(0.1), ..RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true) });
    assert_eq!(o.panel_thickness_m(), 0.10);
    assert_eq!(serde_json::to_string(&o).unwrap(), old);
    assert_eq!(serde_json::to_string(&o.clamped(room())).unwrap(), old);

    // A whole layout that never sets it: no key anywhere, and making it safe adds none.
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    lay.objects =
        vec![o, RoomObject::new(ObjectKind::Soffit, 0.21, 0.21), RoomObject::new(ObjectKind::Panel5, 0.3, 3.0)];
    let before = serde_json::to_string(&lay).unwrap();
    assert!(!before.contains("thickness"), "{before}");
    lay.clamp_into_room();
    assert!(!serde_json::to_string(&lay).unwrap().contains("thickness"));
    let loaded: Layout = serde_json::from_str(&before).unwrap();
    assert_eq!(loaded.objects, lay.objects);
    assert_eq!(serde_json::to_string(&loaded.objects).unwrap(), serde_json::to_string(&lay.objects).unwrap());

    // Once set it is written, and reads back the same.
    let thin = panel(0.025);
    let json = serde_json::to_string(&thin).unwrap();
    assert!(json.contains("\"thickness\":0.025"), "{json}");
    assert!(json.contains("\"kind\":\"Panel5\""), "{json}");
    assert_eq!(serde_json::from_str::<RoomObject>(&json).unwrap(), thin);
}

#[test]
fn the_kind_is_the_nearest_and_a_nominal_thickness_is_not_stored() {
    let base = RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true);
    for (t, kind) in [
        (0.02, ObjectKind::Panel5),
        (0.025, ObjectKind::Panel5),
        (0.07, ObjectKind::Panel5),
        (0.08, ObjectKind::Panel10),
        (0.12, ObjectKind::Panel10),
        (0.13, ObjectKind::Panel15),
        (0.30, ObjectKind::Panel15),
    ] {
        let p = base.with_thickness(Some(t));
        assert_eq!((p.kind, p.thickness), (kind, Some(t)), "{t}");
        assert_eq!(p.panel_thickness_m(), t);
        assert_eq!(p.clamped(room()), p, "{t}");
    }
    // 5, 10 and 15 cm, to within 1 mm, are the kind and nothing more.
    for (kind, nominal) in KINDS {
        for t in [nominal, nominal + 0.0009, nominal - 0.0009] {
            let p = base.with_thickness(Some(t));
            assert_eq!(p, RoomObject { kind, ..base }, "{t}");
            assert_eq!(p.panel_thickness_m(), nominal);
            assert!(!serde_json::to_string(&p).unwrap().contains("thickness"));
        }
        // The same when the value was set on the object by hand.
        let raw = RoomObject { thickness: Some(nominal), ..base };
        assert_eq!(raw.clamped(room()), RoomObject { kind, ..base });
    }
    // Out of range: brought to the nearest end. Not a number, or none: the kind's own.
    let (lo, hi) = CEILING_PANEL_THICKNESS_RANGE_M;
    assert_eq!(base.with_thickness(Some(0.001)).thickness, Some(lo));
    assert_eq!(base.with_thickness(Some(2.0)).thickness, Some(hi));
    assert_eq!(RoomObject { thickness: Some(-1.0), ..base }.panel_thickness_m(), lo);
    assert_eq!(RoomObject { thickness: Some(9.0), ..base }.clamped(room()).thickness, Some(hi));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(base.with_thickness(Some(bad)), base);
        let raw = RoomObject { thickness: Some(bad), ..base };
        assert_eq!(raw.panel_thickness_m(), 0.10);
        assert_eq!(raw.clamped(room()), base);
    }
    assert_eq!(panel(0.025).with_thickness(None).thickness, None);
    assert_eq!(panel(0.025).with_thickness(None).panel_thickness_m(), 0.05);
}

#[test]
fn it_is_named_by_its_real_thickness() {
    assert_eq!(panel(0.025).display_name_in(false), "2.5 cm ceiling panel");
    assert_eq!(panel(0.0254).display_name_in(true), "1″ ceiling panel");
    assert_eq!(panel(0.0254).display_name_in(false), "2.5 cm ceiling panel");
    assert_eq!(panel(0.025).short_label_in(false), "2.5 cm");
    assert_eq!(panel(0.0381).short_label_in(true), "1.5″");
    assert_eq!(panel(0.20).display_name_in(false), "20 cm ceiling panel");
    // Without a thickness of its own, as before.
    assert_eq!(panel(0.10).display_name_in(false), "10 cm ceiling panel");
    assert_eq!(panel(0.05).display_name_in(true), "2″ ceiling panel");
}

#[test]
fn the_geometry_follows_the_thickness() {
    let room = room();
    for t in [0.02, 0.025, 0.05, 0.08, 0.10, 0.20, 0.30] {
        let p = panel(t);
        // Flush: the underside is the thickness below the ceiling.
        let (lo, hi) = treatment_box(room, &p);
        assert!(near(lo[2], 2.6 - t) && near(hi[2], 2.6), "{t}: {lo:?} {hi:?}");
        let m = mounting(room, &p);
        assert_eq!((m.flush, m.panel, m.solid), ((lo, hi), (lo, hi), (lo, hi)));
        // With a gap: lowered by it; it blocks from the ceiling down to its underside.
        let m = mounting(room, &RoomObject { air_gap: Some(0.15), ..p });
        assert!(near(m.gap, 0.15), "{t}");
        assert!(near(m.panel.0[2], 2.6 - t - 0.15) && near(m.panel.1[2], 2.6 - 0.15), "{t}: {m:?}");
        assert!(near(m.solid.0[2], 2.6 - t - 0.15) && near(m.solid.1[2], 2.6), "{t}: {m:?}");
        // The edge faces absorb: the area grows with the thickness.
        let (area, ..) = crate::treatment::ceiling_panel_areas(room, lo, hi);
        assert!(near(area, 0.6 * 1.2 + 2.0 * (0.6 + 1.2) * t), "{t}: {area}");
    }
    // The gap limit keeps the underside 1.9 m up: a thinner panel can hang lower from the ceiling.
    let low = RoomDims::new(4.5, 6.0, 2.1);
    let at = |t: f64| RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true).with_thickness(Some(t));
    assert!(near(air_gap_limit(low, &at(0.025)), 0.175));
    assert!(near(air_gap_limit(low, &at(0.05)), 0.15));
    assert!(near(air_gap_limit(low, &at(0.10)), 0.10));
    assert!(near(air_gap_limit(low, &at(0.18)), 0.02));
    assert!(near(air_gap_limit(low, &at(0.30)), 0.0));
    assert!(near(air_gap_limit(room, &at(0.025)), 0.30));
}

#[test]
fn a_thickness_of_5_10_or_15_cm_absorbs_exactly_as_the_built_in_panel() {
    let room = room();
    for (kind, t) in KINDS {
        let built_in = RoomObject::ceiling_panel(kind, 2.25, 3.0, true);
        // Set through the setter it is the built-in panel.
        assert_eq!(panel(t), built_in);
        // Set by hand on a panel of another kind it gives the same values.
        for other in [ObjectKind::Panel5, ObjectKind::Panel10, ObjectKind::Panel15] {
            let raw = RoomObject { thickness: Some(t), ..RoomObject::ceiling_panel(other, 2.25, 3.0, true) };
            assert_eq!(raw.clamped(room), built_in);
            let mat = material_of(&raw, &[]).unwrap();
            let want = material_for(kind).unwrap();
            for b in 0..BANDS_HZ.len() {
                assert!((mat.alpha[b] - want.alpha[b]).abs() < 1e-12, "{t} {other:?} band {b}");
            }
            for f in [20.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0] {
                assert!((lf_alpha(&raw, f) - lf_alpha(&built_in, f)).abs() < 1e-12, "{t} {other:?} {f}");
            }
        }
        // The continued curves pass through the built-in points.
        for f in [20.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0] {
            assert!((lf_alpha_for_thickness(t, f) - lf_alpha(&built_in, f)).abs() < 1e-12, "{t} {f}");
        }
        let mat = material_for_thickness(t);
        let want = material_for(kind).unwrap();
        assert_eq!((mat.name, mat.scattering), (OTHER_THICKNESS_NAME, want.scattering));
        for b in 0..BANDS_HZ.len() {
            assert!((mat.alpha[b] - want.alpha[b]).abs() < 1e-12, "{t} band {b}");
        }
    }
}

#[test]
fn a_thinner_panel_absorbs_less() {
    let (thin, five) = (panel(0.025), panel(0.05));
    assert_eq!(thin.thickness, Some(0.025));
    // Lower than the 5 cm panel in every band and all along the bass curve.
    let (m_thin, m_five) = (material_of(&thin, &[]).unwrap(), material_of(&five, &[]).unwrap());
    for b in 0..BANDS_HZ.len() {
        assert!(m_thin.alpha[b] < m_five.alpha[b], "band {b}: {} vs {}", m_thin.alpha[b], m_five.alpha[b]);
        assert!(m_thin.alpha[b] > 0.0);
    }
    for f in [20.0, 31.5, 50.0, 80.0, 125.0, 200.0, 315.0, 500.0, 1000.0] {
        assert!(lf_alpha(&thin, f) < lf_alpha(&five, f), "{f}");
        assert!(lf_alpha(&thin, f) > 0.0);
    }
    // Half the thickness: half absorption an octave higher.
    assert!((lf_alpha(&thin, 470.0) - 0.49).abs() < 1e-9);

    // Never falling as the panel gets thicker, from 2 to 30 cm.
    let steps: Vec<f64> = (0..=280).map(|i| 0.02 + 0.001 * i as f64).collect();
    for pair in steps.windows(2) {
        let (a, b) = (panel(pair[0]), panel(pair[1]));
        for f in [20.0, 31.5, 50.0, 80.0, 125.0, 200.0, 315.0, 500.0, 1000.0] {
            assert!(lf_alpha(&a, f) <= lf_alpha(&b, f) + 1e-12, "{} -> {} at {f} Hz", pair[0], pair[1]);
        }
        let (ma, mb) = (material_of(&a, &[]).unwrap(), material_of(&b, &[]).unwrap());
        for band in 0..BANDS_HZ.len() {
            assert!(ma.alpha[band] <= mb.alpha[band] + 1e-12, "{} -> {} band {band}", pair[0], pair[1]);
            assert!((0.0..=1.0).contains(&ma.alpha[band]));
        }
    }
    // Strictly rising in the bass over the whole range.
    for pair in [0.02, 0.025, 0.04, 0.05, 0.075, 0.10, 0.125, 0.15, 0.20, 0.30].windows(2) {
        assert!(lf_alpha(&panel(pair[0]), 80.0) < lf_alpha(&panel(pair[1]), 80.0), "{pair:?}");
    }
    // Thicker than 15 cm: the 15 cm bands, and more bass.
    assert_eq!(material_of(&panel(0.25), &[]).unwrap().alpha, material_for(ObjectKind::Panel15).unwrap().alpha);
    assert!(lf_alpha(&panel(0.25), 50.0) > lf_alpha(&panel(0.15), 50.0));
}

#[test]
fn the_air_gap_rule_uses_the_thickness() {
    let thin = RoomObject { air_gap: Some(0.05), ..panel(0.025) };
    let gap = mounting(room(), &thin).gap;
    assert!(near(gap, 0.05));
    // The same gap shifts a thinner panel's curve further down.
    let s = gap_frequency_scale(0.025, gap);
    assert!(near(s, 0.5));
    for f in [50.0, 100.0, 200.0] {
        assert!(near(lf_alpha_gap(&thin, &[], gap, f), lf_alpha(&thin, f / s)), "{f}");
        assert!(lf_alpha_gap(&thin, &[], gap, f) > lf_alpha(&thin, f));
    }
    let (flush, lowered) = (material_of(&thin, &[]).unwrap(), material_gap(&thin, &[], gap).unwrap());
    assert!(lowered.alpha[0] > flush.alpha[0] && lowered.alpha[1] > flush.alpha[1]);
    assert_eq!(lowered.alpha[2..], flush.alpha[2..]);
}

#[test]
fn a_panel_type_overrides_the_thickness_values() {
    let types = [PanelType::new(7, "Tested panel", [0.2, 0.5, 0.8, 0.9, 0.9, 0.9])];
    let typed = |t: f64| RoomObject { panel_type: Some(7), ..panel(t) };
    // The typed values, whatever the thickness.
    let want = material_of(&typed(0.10), &types).unwrap();
    for t in [0.025, 0.05, 0.20] {
        assert_eq!(material_of(&typed(t), &types).unwrap().alpha, want.alpha, "{t}");
        for f in [50.0, 100.0, 200.0] {
            assert_eq!(
                crate::treatment::lf_alpha_typed(&typed(t), &types, f),
                crate::treatment::lf_alpha_typed(&typed(0.10), &types, f)
            );
        }
        // The thickness still sets the geometry and the gap rule.
        let (lo, _) = treatment_box(room(), &typed(t));
        assert!(near(lo[2], 2.6 - t));
    }
    let gap = |t: f64| lf_alpha_gap(&typed(t), &types, 0.05, 60.0);
    assert!(gap(0.025) > gap(0.20));
}

#[test]
fn the_thickness_is_ignored_on_every_other_object() {
    let room = room();
    for kind in ObjectKind::ALL {
        let plain = RoomObject::new(kind, 2.0, 3.0);
        let set = RoomObject { thickness: Some(0.025), ..plain };
        assert_eq!(set.thickness_override(), None, "{kind:?}");
        assert_eq!(set.panel_thickness_m(), plain.panel_thickness_m(), "{kind:?}");
        assert_eq!(set.display_name_in(false), plain.display_name_in(false), "{kind:?}");
        assert_eq!(set.with_thickness(Some(0.025)), plain, "{kind:?}");
        // Making it safe removes it, and nothing else changes.
        assert_eq!(set.clamped(room), plain.clamped(room), "{kind:?}");
        if kind.is_treatment() {
            assert_eq!(treatment_box(room, &set), treatment_box(room, &plain), "{kind:?}");
            assert_eq!(material_of(&set, &[]), material_of(&plain, &[]), "{kind:?}");
            assert_eq!(
                object_absorption_on(room, &set, &[], FloorCovering::Hard),
                object_absorption_on(room, &plain, &[], FloorCovering::Hard)
            );
            for f in [40.0, 80.0, 160.0] {
                assert_eq!(lf_alpha(&set, f), lf_alpha(&plain, f), "{kind:?}");
            }
        }
    }
    // A wall panel on a wall, with the value set: every result as without it.
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.rt60_s = Liveliness::Bare.rt60_s();
    let wall = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60);
    lay.objects = vec![wall, RoomObject::new(ObjectKind::Soffit, 0.21, 0.21)];
    let mut set = lay.clone();
    for o in &mut set.objects {
        o.thickness = Some(0.03);
    }
    let (a, b) = (analyze(&lay), analyze(&set));
    assert_eq!(a.curve, b.curve);
    assert_eq!(
        a.modes.iter().map(|m| m.t60_s).collect::<Vec<_>>(),
        b.modes.iter().map(|m| m.t60_s).collect::<Vec<_>>()
    );
}

#[test]
fn the_results_follow_the_thickness() {
    // Six panels over the middle of the room, 2.5 cm, 5 cm and 10 cm thick.
    let with = |t: Option<f64>| {
        let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
        lay.rt60_s = Liveliness::Bare.rt60_s();
        if let Some(t) = t {
            for i in 0..6 {
                let (cx, cy) = (1.2 + 0.7 * (i % 3) as f64, 2.2 + 1.4 * (i / 3) as f64);
                lay.objects.push(RoomObject::ceiling_panel(ObjectKind::Panel10, cx, cy, true).with_thickness(Some(t)));
            }
        }
        lay
    };
    // Reverberation at 125 Hz and 500 Hz: shorter the thicker the panels are.
    let rt = |t: Option<f64>| {
        simulate(&with(t), &SimOptions { rays: 1500, ..SimOptions::default() }, &AtomicBool::new(false)).unwrap().eyring
    };
    let (bare, thin, five, ten) = (rt(None), rt(Some(0.025)), rt(Some(0.05)), rt(Some(0.10)));
    for b in [0, 2] {
        assert!(thin[b] > five[b] && five[b] > ten[b], "band {b}: {:.3} {:.3} {:.3}", thin[b], five[b], ten[b]);
    }
    // In the mids the thin panels shorten it too. (At 125 Hz a 2.5 cm panel absorbs less than
    // the ceiling it covers.)
    assert!(bare[2] > thin[2], "{:.3} {:.3}", bare[2], thin[2]);
    // The 5 cm thickness is the built-in 5 cm panel.
    assert!(with(Some(0.05)).objects.iter().all(|o| (o.kind, o.thickness) == (ObjectKind::Panel5, None)));

    // Mode damping: a thicker panel shortens the decay of the modes more.
    let decay = |t: Option<f64>| {
        let lay = with(t);
        let mut model = crate::room::ModalModel::new(lay.room, 200.0, lay.rt60_s, crate::SPEED_OF_SOUND);
        apply_modal_damping(&mut model, &lay.objects);
        model.modes.iter().filter(|m| m.omega > 1e-6).map(|m| m.delta).sum::<f64>()
    };
    let (bare, thin, five, ten) = (decay(None), decay(Some(0.025)), decay(Some(0.05)), decay(Some(0.10)));
    assert!(bare < thin && thin < five && five < ten, "{bare:.3} {thin:.3} {five:.3} {ten:.3}");
}

#[test]
fn the_top_of_the_bass_curve_is_that_of_the_built_in_panels() {
    // Far above the bass the curve is at its top value: 0.98 up to 5 cm, 0.99 from 10 cm.
    let top = |t: f64| lf_alpha_for_thickness(t, 1.0e6);
    for t in [0.02, 0.025, 0.05] {
        assert!((top(t) - 0.98).abs() < 1e-6, "{t}");
    }
    for t in [0.10, 0.12, 0.15, 0.30] {
        assert!((top(t) - 0.99).abs() < 1e-6, "{t}");
    }
    assert!(top(0.07) > 0.98 && top(0.07) < 0.99);
}

#[test]
fn a_panel_of_another_thickness_has_a_name_of_its_own_in_the_absorption_list() {
    assert_eq!(material_of(&panel(0.025), &[]).unwrap().name, OTHER_THICKNESS_NAME);
    // A built-in panel keeps the name of its kind.
    for (kind, t) in KINDS {
        assert_eq!(material_of(&panel(t), &[]).unwrap().name, material_for(kind).unwrap().name);
    }
}

#[test]
fn in_imperial_the_built_in_panels_are_2_4_and_6_inches() {
    const IN: f64 = 0.0254;
    for (kind, t) in KINDS {
        let built_in = panel(t);
        let inches = (t / IN).round();
        // The field shows what the name shows, and typing that back is the same panel.
        assert_eq!(built_in.thickness_text_in(true), format!("{inches}″"));
        assert_eq!(built_in.display_name_in(true), format!("{inches}″ ceiling panel"));
        let typed = panel(0.2).with_typed_thickness_in(inches * IN, true);
        assert_eq!((typed.kind, typed.thickness), (kind, None), "{inches} in");
        assert_eq!(typed, built_in);
        // In metric the same length is a thickness of its own, as typed.
        let metric = panel(0.2).with_typed_thickness_in(inches * IN, false);
        assert_eq!(metric, panel(inches * IN));
        assert_eq!(built_in.thickness_text_in(false), format!("{} cm", (t * 100.0).round()));
    }
    // Any other thickness is kept as typed and shown to the 1/1000 inch.
    for inches in [1.0, 2.5, 3.0, 4.01, 5.0] {
        let p = panel(0.2).with_typed_thickness_in(inches * IN, true);
        assert!(near(p.panel_thickness_m(), inches * IN), "{inches}");
        assert_eq!(p.thickness_text_in(true), crate::units::small_in(inches * IN, true));
    }
    // Not a ceiling panel: no thickness of its own.
    let wall = RoomObject::new(ObjectKind::Panel10, 1.0, 1.0).with_typed_thickness_in(0.0254, true);
    assert_eq!(wall.thickness, None);
}

#[test]
fn a_thin_ceiling_panel_never_absorbs_less_than_the_ceiling_it_covers() {
    let thin = crate::planner::RoomObject::ceiling_panel(crate::planner::ObjectKind::Panel5, 2.0, 2.0, true)
        .with_thickness(Some(0.025));
    assert!(thin.is_ceiling_panel() && thin.thickness_override().is_some());
    let mat = crate::treatment::material_of(&thin, &[]).unwrap();
    let bare = crate::acoustics::CEILING.alpha;
    assert!(mat.alpha.iter().zip(bare).all(|(a, b)| *a >= b), "{:?}", mat.alpha);
    // At 125 Hz the thin panel's own value is below the ceiling's, so the ceiling's is used.
    assert_eq!(mat.alpha[0], bare[0]);
    // The built-in 2.5 cm values alone are below the ceiling's there: the limit above is what
    // raised it.
    assert!(crate::treatment::material_for_thickness(0.025).alpha[0] < bare[0]);
}
