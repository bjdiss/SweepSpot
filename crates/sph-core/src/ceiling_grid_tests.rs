use super::*;
use crate::planner::{LayoutPreset, ObjectKind};
use crate::room::{CutoutCorner, Footprint};

fn room() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// A room 5 m × 6 m with the back-right 2 m × 2 m cut out (`x > 3` and `y > 4`).
fn l_room() -> RoomDims {
    RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 2.0,
        cut_length: 2.0,
    })
}

/// `n` ceiling panels scattered over the front of the room, the odd ones turned.
fn scattered(n: usize) -> Vec<RoomObject> {
    (0..n)
        .map(|i| {
            let (cx, cy) = (0.8 + 0.37 * (i % 7) as f64, 1.0 + 0.41 * (i % 5) as f64);
            RoomObject::ceiling_panel(ObjectKind::Panel10, cx, cy, i % 2 == 0)
        })
        .collect()
}

fn opts(rows: usize, spacing_m: f64, along_length: bool, centre: (f64, f64)) -> GridOptions {
    GridOptions { rows, spacing_m, long_side_along_length: along_length, centre }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Whether the panel lies inside the outline of `room`: making it safe moves nothing.
fn inside(room: RoomDims, p: &RoomObject) -> bool {
    let (x, y, w, d) = room.clamp_rect(p.x, p.y, p.w, p.d);
    near(x, p.x) && near(y, p.y) && near(w, p.w) && near(d, p.d)
}

/// The rectangle around `panels`: `[x0, y0, x1, y1]`.
fn bounds(panels: &[RoomObject]) -> [f64; 4] {
    panels.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
        [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x + p.w), b[3].max(p.y + p.d)]
    })
}

/// The panels are in rows of `columns` with `gap` between neighbours, every full row the same.
fn assert_even(panels: &[RoomObject], columns: usize, gap: f64) {
    for (i, p) in panels.iter().enumerate() {
        if i % columns > 0 {
            let left = &panels[i - 1];
            assert!(near(p.x - (left.x + left.w), gap) && near(p.y, left.y), "{i}: {left:?} {p:?}");
        }
        if i >= columns {
            let above = &panels[i - columns];
            assert!(near(p.y - (above.y + above.d), gap), "{i}: {above:?} {p:?}");
        }
        if i >= columns && panels.len() - (i / columns) * columns >= columns {
            assert!(near(p.x, panels[i - columns].x), "{i}");
        }
    }
    // No two panels overlap.
    for (i, a) in panels.iter().enumerate() {
        for b in &panels[i + 1..] {
            let apart = a.x + a.w <= b.x + 1e-9
                || b.x + b.w <= a.x + 1e-9
                || a.y + a.d <= b.y + 1e-9
                || b.y + b.d <= a.y + 1e-9;
            assert!(apart, "{a:?} {b:?}");
        }
    }
}

#[test]
fn the_shape_follows_from_the_rows() {
    assert_eq!(grid_shape(20, 4), (4, 5));
    assert_eq!(grid_shape(20, 3), (3, 7));
    assert_eq!(grid_shape(20, 1), (1, 20));
    assert_eq!(grid_shape(20, 20), (20, 1));
    // More rows than panels, or none: as many as there are panels, or one.
    assert_eq!(grid_shape(3, 9), (3, 1));
    assert_eq!(grid_shape(3, 0), (1, 3));
    // Rows that would stay empty are left out: five panels in rows of two make three rows.
    assert_eq!(grid_shape(5, 4), (3, 2));
    assert_eq!(grid_shape(0, 4), (0, 0));
}

#[test]
fn twenty_panels_in_a_rectangular_room() {
    let room = room();
    let panels = scattered(20);
    // Four rows of five, long side along the length, 5 cm apart, in the middle of the room.
    let grid = arrange_grid(room, &panels, opts(4, 0.05, true, (2.25, 3.0))).unwrap();
    assert_eq!((grid.rows, grid.columns, grid.panels.len()), (4, 5, 20));
    assert_eq!(grid.centre, (2.25, 3.0));
    for (p, old) in grid.panels.iter().zip(&panels) {
        assert_eq!((p.w, p.d), (0.6, 1.2));
        assert!(inside(room, p), "{p:?}");
        // Only its place and size change.
        assert_eq!(RoomObject { x: old.x, y: old.y, w: old.w, d: old.d, ..*p }, *old);
    }
    assert_even(&grid.panels, 5, 0.05);
    // 5 × 0.6 + 4 × 0.05 wide and 4 × 1.2 + 3 × 0.05 long, centred.
    let b = bounds(&grid.panels);
    assert!(near(b[2] - b[0], 3.2) && near(b[3] - b[1], 4.95), "{b:?}");
    assert!(near(0.5 * (b[0] + b[2]), 2.25) && near(0.5 * (b[1] + b[3]), 3.0), "{b:?}");
    // Filled row by row from the front left.
    assert!(near(grid.panels[0].x, b[0]) && near(grid.panels[0].y, b[1]));
    assert!(near(grid.panels[19].x + 0.6, b[2]) && near(grid.panels[19].y + 1.2, b[3]));

    // Turned the other way and edge to edge: three rows of seven do not fit across 4.5 m...
    assert_eq!(arrange_grid(room, &panels, opts(3, 0.0, false, (2.25, 3.0))), Err(GridError::DoesNotFit));
    // ...seven rows of three do.
    let grid = arrange_grid(room, &panels, opts(7, 0.0, false, (2.25, 3.0))).unwrap();
    assert_eq!((grid.rows, grid.columns), (7, 3));
    assert!(grid.panels.iter().all(|p| (p.w, p.d) == (1.2, 0.6) && inside(room, p)));
    assert_even(&grid.panels, 3, 0.0);
}

#[test]
fn a_last_row_that_is_not_full_is_centred() {
    let room = room();
    let panels = scattered(20);
    // Three rows: 7 + 7 + 6. Seven across are 7 × 0.6 + 6 × 0.02 = 4.32 m.
    let grid = arrange_grid(room, &panels, opts(3, 0.02, true, (2.25, 3.0))).unwrap();
    assert_eq!((grid.rows, grid.columns), (3, 7));
    assert_even(&grid.panels, 7, 0.02);
    let (full, last) = (bounds(&grid.panels[..14]), bounds(&grid.panels[14..]));
    assert!(near(full[2] - full[0], 4.32) && near(last[2] - last[0], 6.0 * 0.6 + 5.0 * 0.02));
    assert!(near(0.5 * (full[0] + full[2]), 2.25) && near(0.5 * (last[0] + last[2]), 2.25), "{full:?} {last:?}");
    assert!(near(last[1] - full[3], 0.02));
    // The whole grid, not its full rows alone, is centred along the length.
    let all = bounds(&grid.panels);
    assert!(near(0.5 * (all[1] + all[3]), 3.0));
    assert!(grid.panels.iter().all(|p| inside(room, p)));

    // Five panels in rows of two: 2 + 2 + 1, the one in the middle.
    let grid = arrange_grid(room, &panels[..5], opts(4, 0.05, true, (2.25, 3.0))).unwrap();
    assert_eq!((grid.rows, grid.columns), (3, 2));
    assert!(near(grid.panels[4].x + 0.3, 2.25));
}

#[test]
fn a_grid_that_does_not_fit_at_its_centre_is_moved_the_least() {
    let room = room();
    let panels = scattered(6);
    // Two rows of three: 1.9 m wide, 2.45 m long. Centred near the front-left corner.
    let grid = arrange_grid(room, &panels, opts(2, 0.05, true, (0.5, 0.4))).unwrap();
    assert!(near(grid.centre.0, 0.95) && near(grid.centre.1, 1.225), "{:?}", grid.centre);
    let b = bounds(&grid.panels);
    assert!(near(b[0], 0.0) && near(b[1], 0.0), "{b:?}");
    assert_even(&grid.panels, 3, 0.05);
    // Only as far as needed: off one wall alone, the other coordinate stays.
    let grid = arrange_grid(room, &panels, opts(2, 0.05, true, (4.4, 3.0))).unwrap();
    assert!(near(grid.centre.0, 4.5 - 0.95) && near(grid.centre.1, 3.0), "{:?}", grid.centre);
    // A centre that is not a number: as near the front-left corner as it fits.
    let grid = arrange_grid(room, &panels, opts(2, 0.05, true, (f64::NAN, f64::NAN))).unwrap();
    assert!(grid.panels.iter().all(|p| inside(room, p)));
}

#[test]
fn twenty_panels_in_an_l_shaped_room() {
    let room = l_room();
    let panels = scattered(20);
    // Four rows of five, 3.2 m wide and 4.95 m long: too wide for the 3 m wide left part, too
    // long for the 4 m long front part. Wherever it is centred, a panel is in the cutout.
    assert_eq!(arrange_grid(room, &panels, opts(4, 0.05, true, (2.5, 3.0))), Err(GridError::DoesNotFit));

    // Five rows of four, turned: 4.95 m wide, 3.2 m long. It fits the front part only.
    let grid = arrange_grid(room, &panels, opts(5, 0.05, false, (2.5, 3.0))).unwrap();
    assert_eq!((grid.rows, grid.columns), (5, 4));
    assert!(grid.panels.iter().all(|p| (p.w, p.d) == (1.2, 0.6) && inside(room, p)));
    assert_even(&grid.panels, 4, 0.05);
    let b = bounds(&grid.panels);
    assert!(near(b[2] - b[0], 4.95) && near(b[3] - b[1], 3.2), "{b:?}");
    // Moved forward just far enough to clear the cutout, and not sideways.
    assert!(near(grid.centre.0, 2.5) && near(grid.centre.1, 4.0 - 1.6), "{:?}", grid.centre);

    // Three rows of seven, long side along the length: 4.5 m wide, 3.7 m long, centred by the
    // cutout. The back-right panels would be in it.
    let asked = (2.5, 3.5);
    let grid = arrange_grid(room, &panels, opts(3, 0.05, true, asked)).unwrap();
    assert_eq!((grid.rows, grid.columns), (3, 7));
    assert_even(&grid.panels, 7, 0.05);
    for p in &grid.panels {
        assert!(inside(room, p), "{p:?}");
        let (cx, cy) = p.centre();
        assert!(room.contains_xy(cx, cy) && !(p.x + p.w > 3.0 + 1e-9 && p.y + p.d > 4.0 + 1e-9), "{p:?}");
    }
    // The least move: no other place on a fine raster around the centre asked for is nearer.
    let moved = (grid.centre.0 - asked.0).hypot(grid.centre.1 - asked.1);
    assert!(moved > 0.1, "{moved}");
    let rel: Vec<(f64, f64)> = grid.panels.iter().map(|p| (p.x - grid.centre.0, p.y - grid.centre.1)).collect();
    assert!(near(grid.centre.0, 2.5) && near(grid.centre.1, 4.0 - 1.85), "{:?}", grid.centre);
    for ix in -30..=30 {
        for iy in -30..=30 {
            let (cx, cy) = (asked.0 + 0.05 * ix as f64, asked.1 + 0.05 * iy as f64);
            if (cx - asked.0).hypot(cy - asked.1) >= moved - 1e-6 {
                continue;
            }
            let fits = rel.iter().all(|&(ox, oy)| {
                let p = RoomObject { x: cx + ox, y: cy + oy, ..grid.panels[0] };
                inside(room, &p)
            });
            assert!(!fits, "fits nearer, at ({cx}, {cy})");
        }
    }

    // The panels need not all be in the same part of the room. Ten panels in rows of three are
    // 3 + 3 + 3 + 1, 1.9 m wide and 4.95 m long: the third row ends up in the wide front part,
    // right up to the cutout, and the single last panel beside the cutout.
    let grid = arrange_grid(room, &panels[..10], opts(4, 0.05, true, (2.5, 3.0))).unwrap();
    assert_eq!((grid.rows, grid.columns), (4, 3));
    assert!(grid.panels.iter().all(|p| inside(room, p)));
    assert_even(&grid.panels, 3, 0.05);
    assert!(near(grid.centre.0, 2.5) && near(grid.centre.1, 2.775), "{:?}", grid.centre);
    let (third, last) = (bounds(&grid.panels[6..9]), grid.panels[9]);
    assert!(third[2] > 3.4 && near(third[3], 4.0), "{third:?}");
    assert!(last.y > 4.0 && last.x + last.w < 3.0 && near(last.x + 0.3, 2.5), "{last:?}");
}

#[test]
fn what_cannot_be_arranged_changes_nothing() {
    let mut lay = Layout::preset(l_room(), LayoutPreset::Stereo);
    lay.objects = scattered(20);
    lay.objects.insert(3, RoomObject::new(ObjectKind::Sofa, 2.0, 3.0));
    let panels = lay.ceiling_panel_indices();
    assert_eq!(panels.len(), 20);
    assert!(!panels.contains(&3));
    let before = lay.clone();

    // Does not fit.
    let o = opts(4, 0.05, true, (2.5, 3.0));
    assert_eq!(lay.arrange_ceiling_panels(&panels, o), Err(GridError::DoesNotFit));
    assert_eq!(lay, before);
    // Fewer than two, something that is not a ceiling panel, an index twice or out of range.
    assert_eq!(lay.arrange_ceiling_panels(&panels[..1], o), Err(GridError::TooFewPanels));
    assert_eq!(lay.arrange_ceiling_panels(&[], o), Err(GridError::TooFewPanels));
    assert_eq!(lay.arrange_ceiling_panels(&[0, 3], o), Err(GridError::NotCeilingPanels));
    assert_eq!(lay.arrange_ceiling_panels(&[0, 1, 0], o), Err(GridError::NotCeilingPanels));
    assert_eq!(lay.arrange_ceiling_panels(&[0, 99], o), Err(GridError::NotCeilingPanels));
    assert_eq!(lay, before);
    assert!(!GridError::DoesNotFit.message().is_empty());

    // One that fits is applied to the panels alone, in the order of the indices.
    let o = opts(5, 0.05, false, (2.5, 2.0));
    let centre = lay.arrange_ceiling_panels(&panels, o).unwrap();
    let picked: Vec<RoomObject> = panels.iter().map(|&k| before.objects[k]).collect();
    let grid = arrange_grid(lay.room, &picked, o).unwrap();
    assert_eq!(centre, grid.centre);
    for (&k, p) in panels.iter().zip(&grid.panels) {
        assert_eq!(lay.objects[k], *p);
        assert_eq!(lay.objects[k], p.clamped(lay.room));
    }
    assert_eq!(lay.objects[3], before.objects[3]);
    assert_eq!(lay.objects.len(), before.objects.len());
    // Arranged again the same way: nothing moves.
    let again = lay.clone();
    lay.arrange_ceiling_panels(&panels, GridOptions { centre: lay.objects_centre(&panels).unwrap(), ..o }).unwrap();
    for (a, b) in lay.objects.iter().zip(&again.objects) {
        assert!(near(a.x, b.x) && near(a.y, b.y) && (a.w, a.d) == (b.w, b.d));
    }
}

#[test]
fn the_grid_keeps_each_panels_own_values() {
    let room = room();
    let mut panels = scattered(4);
    panels[0] = RoomObject { w: 0.5, d: 1.0, ..panels[0] };
    panels[1] = RoomObject { air_gap: Some(0.1), disabled: true, ..panels[1] }.with_thickness(Some(0.025));
    panels[2].panel_type = Some(3);
    // The size of the first one for all; thickness, gap, type and the disabled flag stay.
    let grid = arrange_grid(room, &panels, opts(2, 0.0, false, (2.25, 3.0))).unwrap();
    assert!(grid.panels.iter().all(|p| (p.w, p.d) == (1.0, 0.5)));
    assert_eq!(
        (grid.panels[1].thickness, grid.panels[1].air_gap, grid.panels[1].disabled),
        (Some(0.025), Some(0.1), true)
    );
    assert_eq!(grid.panels[1].kind, ObjectKind::Panel5);
    assert_eq!(grid.panels[2].panel_type, Some(3));
    // Negative or not-a-number spacing: edge to edge.
    for bad in [-0.5, f64::NAN] {
        let g = arrange_grid(room, &panels, opts(2, bad, false, (2.25, 3.0))).unwrap();
        assert_eq!(g, grid);
    }
    // A wall panel among them: no grid.
    panels[3] = RoomObject::new(ObjectKind::Panel10, 0.3, 3.0);
    assert_eq!(arrange_grid(room, &panels, opts(2, 0.0, false, (2.25, 3.0))), Err(GridError::NotCeilingPanels));
}

#[test]
fn the_centre_choices() {
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    // Where a new ceiling panel goes: the point the panels can be centred on.
    let spot = lay.ceiling_panel_spot();
    let new = lay.new_ceiling_panel();
    let (cx, cy) = new.centre();
    assert!(near(cx, spot.0) && near(cy, spot.1), "{spot:?} {new:?}");
    // Where they are now: the middle of the rectangle around them.
    lay.objects = vec![
        RoomObject::ceiling_panel(ObjectKind::Panel10, 1.0, 1.0, true),
        RoomObject::new(ObjectKind::Sofa, 2.0, 5.0),
        RoomObject::ceiling_panel(ObjectKind::Panel10, 3.0, 4.0, false),
    ];
    let c = lay.objects_centre(&[0, 2]).unwrap();
    assert!(near(c.0, 0.5 * (0.7 + 3.6)) && near(c.1, 0.5 * (0.4 + 4.3)), "{c:?}");
    assert_eq!(lay.objects_centre(&[]), None);
    assert_eq!(lay.objects_centre(&[7]), None);
}

#[test]
fn disabled_ceiling_panels_are_listed_and_left_out_of_every_result() {
    let mut lay = Layout::preset(room(), LayoutPreset::Stereo);
    // No ceiling panel: none is listed.
    lay.objects = vec![RoomObject::new(ObjectKind::Sofa, 2.0, 5.0), RoomObject::new(ObjectKind::Panel10, 0.3, 3.0)];
    assert!(lay.ceiling_panel_indices().is_empty());

    lay.objects.extend(scattered(20));
    lay.objects.insert(5, RoomObject::new(ObjectKind::Rug, 2.0, 2.0));
    let panels = lay.ceiling_panel_indices();
    assert_eq!(panels.len(), 20);
    assert!(panels.iter().all(|&k| lay.objects[k].is_ceiling_panel()));

    // All disabled: they are still listed.
    for &k in &panels {
        lay.objects[k].disabled = true;
    }
    assert_eq!(lay.ceiling_panel_indices(), panels);

    // Disabled, they are left out of every result: the layout computes as one without them.
    let mut without = lay.clone();
    without.objects.retain(|o| !o.is_ceiling_panel());
    let (a, b) = (crate::planner::analyze(&lay), crate::planner::analyze(&without));
    assert_eq!(a.curve, b.curve);
    assert_eq!(a.ceiling_reflections.iter().filter(|r| r.treated).count(), 0);
}

/// A made-up furnished 5.1 room with `n` ceiling panels in rows of five over the listening area.
fn timing_layout(n: usize) -> Layout {
    let mut lay = Layout::preset(RoomDims::new(5.2, 7.4, 2.7), LayoutPreset::Surround51);
    lay.objects = vec![
        RoomObject::new(ObjectKind::Sofa, 2.6, 5.0),
        RoomObject::new(ObjectKind::Rug, 2.6, 3.4),
        RoomObject::new(ObjectKind::Cabinet, 2.6, 0.3),
        RoomObject::new(ObjectKind::Panel10, 0.05, 3.0),
    ];
    for i in 0..n {
        let (cx, cy) = (1.0 + 0.8 * (i % 5) as f64, 0.5 + 0.7 * (i / 5) as f64);
        let p = RoomObject::ceiling_panel(ObjectKind::Panel10, cx, cy, false);
        lay.objects.push(RoomObject { air_gap: Some(0.05), ..p.with_thickness(Some(0.025)) }.clamped(lay.room));
    }
    lay
}

/// Prints how long the planner's calculations take with 0, 20 and 40 ceiling panels.
/// `cargo test -p sph-core --release ceiling_panel_timings -- --ignored --nocapture`
#[test]
#[ignore]
fn ceiling_panel_timings() {
    use crate::acoustics::{simulate, Scene, SimOptions};
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;
    let cancel = AtomicBool::new(false);
    let ms = |f: &mut dyn FnMut(), runs: usize| {
        f();
        let t = Instant::now();
        for _ in 0..runs {
            f();
        }
        t.elapsed().as_secs_f64() * 1000.0 / runs as f64
    };
    println!("=== Ceiling panel timings (ms) ===");
    println!("panels  analyze  simulate  scene+absorption  grid");
    for n in [0, 20, 40] {
        let lay = timing_layout(n);
        assert_eq!(lay.ceiling_panel_indices().len(), n);
        let analyze_ms = ms(&mut || drop(crate::planner::analyze(&lay)), 10);
        let sim_ms = ms(&mut || drop(simulate(&lay, &SimOptions::default(), &cancel).unwrap()), 3);
        let scene_ms = ms(
            &mut || {
                let scene = Scene::new(&lay);
                drop((scene.eyring(), scene.sabine(), scene.absorption()));
            },
            20,
        );
        let panels = lay.ceiling_panel_indices();
        let o = opts(4, 0.05, true, (2.6, 3.7));
        let grid_ms = ms(
            &mut || {
                let _ = lay.clone().arrange_ceiling_panels(&panels, o);
            },
            20,
        );
        println!("{n:>6}  {analyze_ms:>7.2}  {sim_ms:>8.1}  {scene_ms:>16.3}  {grid_ms:>4.3}");
    }
}

#[test]
fn huge_finite_spacing_returns_does_not_fit_instead_of_nan() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let panels = vec![
        RoomObject::ceiling_panel(ObjectKind::Panel10, 1.0, 2.0, true),
        RoomObject::ceiling_panel(ObjectKind::Panel10, 2.0, 2.0, true),
    ];
    for spacing in [10.0, 1e100, 1e308] {
        let err = arrange_grid(room, &panels, opts(1, spacing, true, (2.25, 3.0))).unwrap_err();
        assert_eq!(err, GridError::DoesNotFit, "spacing {spacing:e}");
    }
}
