//! Integration tests for custom polygon rooms (`Footprint::Polygon`), interactive Wall Editor
//! geometry operations, conformal 2D/3D triangular FEM modal solving, and rotatable 45° objects
//! with OBB acoustics physics.

use sph_core::acoustics::{self, SimOptions};
use sph_core::planner::{
    analyze, footprints_match, normalize_angle_deg, rooms_match, Layout, LayoutPreset, ObjectKind, RoomObject,
    WindowSpec,
};
use sph_core::room::{Bay, Ceiling, CutoutCorner, Footprint, RidgeAxis, RoomDims, RoomPolygon, SlopeWall};
use std::sync::atomic::AtomicBool;

fn rect_poly(w: f64, l: f64) -> RoomPolygon {
    RoomPolygon::from_slice(&[[0.0, 0.0], [w, 0.0], [w, l], [0.0, l]]).unwrap()
}

fn chamfered_room(w: f64, l: f64, h: f64, corners: [f64; 4]) -> RoomDims {
    let poly = RoomPolygon::chamfer_rect(w, l, corners).expect("valid chamfered rect");
    RoomDims::new(w, l, h).with_footprint(Footprint::Polygon(poly)).normalized()
}

#[test]
fn polygon_serde_roundtrip_and_normalization() {
    let poly = RoomPolygon::chamfer_rect(5.0, 6.0, [0.9, 0.9, 0.0, 0.0]).unwrap();
    let room = RoomDims::new(5.0, 6.0, 2.7).with_footprint(Footprint::Polygon(poly)).normalized();
    let json = serde_json::to_string(&room).unwrap();
    let back: RoomDims = serde_json::from_str(&json).unwrap();
    assert_eq!(room, back);
    assert!(back.is_polygon());
    assert_eq!(back.custom_polygon().unwrap().len(), 6);

    // Shifting a polygon with non-zero origin normalizes min_x/min_y to 0 and returns exact shift.
    let shifted = RoomPolygon::from_slice(&[[1.2, 0.5], [5.2, 0.5], [5.2, 4.5], [1.2, 4.5]]).unwrap();
    let (norm, dx, dy, w, l) = shifted.normalized_with_shift().unwrap();
    assert!((dx - (-1.2)).abs() < 1e-9);
    assert!((dy - (-0.5)).abs() < 1e-9);
    assert!((w - 4.0).abs() < 1e-9 && (l - 4.0).abs() < 1e-9);
    let (x0, y0, x1, y1) = norm.bounding_box();
    assert!(x0.abs() < 1e-9 && y0.abs() < 1e-9);
    assert!((x1 - 4.0).abs() < 1e-9 && (y1 - 4.0).abs() < 1e-9);
}

#[test]
fn polygon_validation_rejects_self_intersection_and_tiny_geometry() {
    // Bowtie self-intersecting quad must fail `is_simple`.
    let bowtie = RoomPolygon::from_slice(&[[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]]).unwrap();
    assert!(!bowtie.is_simple());

    // Too small area (< 1 m²) must fail.
    let tiny = RoomPolygon::from_slice(&[[0.0, 0.0], [0.5, 0.0], [0.5, 0.5], [0.0, 0.5]]).unwrap();
    assert!(!tiny.is_simple());

    // Valid octagonal room with 4× 45° cut corners passes.
    let oct = RoomPolygon::chamfer_rect(5.0, 6.0, [0.8, 0.8, 0.8, 0.8]).unwrap();
    assert!(oct.is_simple());
    assert_eq!(oct.len(), 8);
    let expected_area = 5.0 * 6.0 - 4.0 * (0.5 * 0.8 * 0.8);
    assert!((oct.area() - expected_area).abs() < 1e-9);
}

#[test]
fn polygon_triangulation_contains_and_segment_blocking() {
    let poly = RoomPolygon::chamfer_rect(5.0, 6.0, [1.2, 0.0, 0.0, 1.0]).unwrap();
    let tris = poly.triangulate();
    assert_eq!(tris.len(), poly.len() - 2);
    let pts = poly.as_slice();
    let mut tri_area = 0.0;
    for [a, b, c] in tris {
        let pa = pts[a];
        let pb = pts[b];
        let pc = pts[c];
        tri_area += 0.5 * ((pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0])).abs();
        let cx = (pa[0] + pb[0] + pc[0]) / 3.0;
        let cy = (pa[1] + pb[1] + pc[1]) / 3.0;
        assert!(poly.contains_xy(cx, cy), "triangle centroid ({cx}, {cy}) should be inside polygon");
    }
    assert!((tri_area - poly.area()).abs() < 1e-9);

    // Point outside the front-left 1.2 m chamfer triangle (0.2, 0.2) is outside; (2.5, 3.0) is inside.
    assert!(!poly.contains_xy(0.2, 0.2));
    assert!(poly.contains_xy(2.5, 3.0));

    // A segment passing through the reflex corner cutout of an L-shape polygon is blocked.
    let l_room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::FrontLeft,
        cut_width: 2.0,
        cut_length: 2.5,
    });
    let l_poly_room = l_room.to_polygon();
    let l_poly = l_poly_room.custom_polygon().unwrap();
    assert!((l_poly.area() - l_room.floor_area()).abs() < 1e-6);
    assert!(l_poly.segment_blocked_2d(0.5, 3.0, 2.5, 1.0));
    assert!(!l_poly.segment_blocked_2d(2.5, 1.0, 4.0, 5.0));
}

#[test]
fn wall_editor_operations_cut_split_delete_slide_and_snap() {
    let rect = rect_poly(5.0, 6.0);
    assert_eq!(rect.len(), 4);
    assert!((rect.vertex_angle_deg(0) - 90.0).abs() < 1e-6);

    // 1. Cut front-left corner at 45° with 1.0 m legs.
    let cut = rect.cut_corner(0, 1.0).expect("cut corner");
    assert_eq!(cut.len(), 5);
    assert!((cut.area() - (30.0 - 0.5)).abs() < 1e-9);
    // The new chamfer edge joins (0, 1) -> (1, 0): length sqrt(2), angle 135°.
    let chamfer_idx = (0..cut.len()).find(|&i| (cut.edge_len(i) - 2.0_f64.sqrt()).abs() < 1e-6).unwrap();
    let ang = cut.edge_angle_deg(chamfer_idx);
    assert!((ang - 135.0).abs() < 1e-4 || (ang - 45.0).abs() < 1e-4, "got {ang}°");

    // 2. Slide that 45° chamfer outward by 0.20 m -> keeps adjacent walls horizontal/vertical.
    let slid = cut.move_edge(chamfer_idx, 0.20).expect("parallel slide");
    assert!(slid.area() > cut.area());
    let slid_ang = slid.edge_angle_deg(chamfer_idx);
    assert!((slid_ang - ang).abs() < 1e-3, "sliding chamfer should preserve angle ({slid_ang} vs {ang})");

    // 3. Split edge inserts midpoint vertex with unchanged area; deleting it restores area.
    let split = rect.split_edge(1).expect("split right wall");
    assert_eq!(split.len(), 5);
    assert!((split.area() - rect.area()).abs() < 1e-9);
    let back = split.delete_vertex(2).expect("delete midpoint");
    assert_eq!(back.len(), 4);
    assert!((back.area() - rect.area()).abs() < 1e-9);

    // 4. Exact edge length & exact 45° angle edits.
    let resized = rect.set_edge_length(0, 4.2).expect("set top wall length");
    assert!((resized.edge_len(0) - 4.2).abs() < 1e-6);
    let angled = split.set_edge_angle(1, 45.0).expect("set split wall to 45°");
    let got_deg = angled.edge_angle_deg(1);
    assert!((got_deg - 45.0).abs() < 1e-3 || (got_deg - 135.0).abs() < 1e-3, "got {got_deg}°");

    // 5. Magnetic 45°/90° vertex snap locks near-45° drag onto exact 45° ray from (5, 0).
    let snap = split.snap_vertex(2, 4.05, 1.02, 0.25, true);
    assert!(snap.guide.is_some());
    assert!(snap.snapped_deg.is_some());

    // 6. Splayed preset and frame rotation preserve validity & floor area.
    let splay = RoomPolygon::splayed_rect(5.0, 6.0, 0.6).expect("splayed rect");
    assert!(splay.is_simple());
    assert!((splay.area() - (5.0 - 0.6) * 6.0).abs() < 1e-9);
    for frame_kind in 0..4u8 {
        let rot = splay.rotate_frame(5.0, 6.0, frame_kind);
        assert_eq!(rot.len(), splay.len());
        assert!((rot.area() - splay.area()).abs() < 1e-6);
    }
}

#[test]
fn to_polygon_converts_rect_l_u_and_bay_accurately() {
    let rooms = [
        RoomDims::new(4.5, 6.0, 2.6),
        RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
            corner: CutoutCorner::BackRight,
            cut_width: 1.8,
            cut_length: 2.0,
        }),
        RoomDims::new(5.5, 6.5, 2.6).with_footprint(Footprint::UShape {
            side: SlopeWall::Left,
            notch_width: 2.0,
            notch_depth: 1.2,
            notch_offset: 0.0,
        }),
        RoomDims::new(4.8, 6.0, 2.6).with_bay(Some(Bay {
            wall: SlopeWall::Front,
            offset: 0.0,
            opening: 2.2,
            front: 1.4,
            depth: 0.7,
            head_gap: 0.25,
            glass: WindowSpec::default(),
        })),
    ];
    for r in rooms {
        let converted = r.to_polygon();
        let poly = converted.custom_polygon().expect("polygon footprint");
        assert!(poly.is_simple());
        assert!(
            (poly.area() - r.floor_area()).abs() < 1e-4,
            "area mismatch: poly={:.4} vs room={:.4}",
            poly.area(),
            r.floor_area()
        );
    }
}

#[test]
fn polygon_volume_and_ceiling_area_match_analytical_for_all_ceilings() {
    let ceilings = [
        Ceiling::Flat,
        Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.4 },
        Ceiling::Gable { ridge: RidgeAxis::FrontToBack, peak_height: 3.6 },
        Ceiling::DoubleGable { flat_height: 3.5, slope_run: 1.4 },
    ];
    let rp = rect_poly(4.6, 5.8);
    for ceiling in ceilings {
        let exact = RoomDims::new(4.6, 5.8, 2.4).with_ceiling(ceiling).normalized();
        let poly_room = exact.with_footprint(Footprint::Polygon(rp)).normalized();
        assert!(
            (exact.volume() - poly_room.volume()).abs() < 1e-5,
            "volume mismatch for {ceiling:?}: exact={} poly={}",
            exact.volume(),
            poly_room.volume()
        );
        assert!(
            (exact.ceiling_area() - poly_room.ceiling_area()).abs() < 1e-5,
            "ceiling_area mismatch for {ceiling:?}: exact={} poly={}",
            exact.ceiling_area(),
            poly_room.ceiling_area()
        );
    }

    // Also verify chamfered polygon room under all ceiling types has finite volume in expected range.
    let chamf = chamfered_room(5.0, 6.0, 2.4, [0.9, 0.9, 0.0, 0.0]);
    for ceiling in ceilings {
        let r = chamf.with_ceiling(ceiling).normalized();
        let v = r.volume();
        assert!(v.is_finite());
        assert!(v >= r.floor_area() * r.min_height() - 1e-6);
        assert!(v <= r.floor_area() * r.max_height() + 1e-6);
    }
}

#[test]
fn conformal_tri_fem_matches_analytical_rect_and_rectilinear_l_shape() {
    // 1. Rectangle represented as Footprint::Polygon must match analytical rectangular modes within 0.5%.
    let rect_exact = RoomDims::new(4.2, 5.4, 2.6);
    let rect_poly_room = rect_exact.with_footprint(Footprint::Polygon(rect_poly(4.2, 5.4))).normalized();
    let a_exact = analyze(&Layout::preset(rect_exact, LayoutPreset::Stereo));
    let a_poly = analyze(&Layout::preset(rect_poly_room, LayoutPreset::Stereo));
    assert!(a_poly.modes.len() >= 8, "expected modes, got {}", a_poly.modes.len());
    for i in 0..8 {
        let f_ex = a_exact.modes[i].hz;
        let f_po = a_poly.modes[i].hz;
        let rel = (f_po - f_ex).abs() / f_ex;
        assert!(rel < 0.005, "mode {i} mismatch: exact={f_ex:.3} Hz, tri-FEM={f_po:.3} Hz ({:.2}%)", rel * 100.0);
    }

    // 2. L-shape represented as Footprint::Polygon matches rectilinear Q2 L-shape within 1.5%.
    let l_rect = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::LShape {
        corner: CutoutCorner::FrontLeft,
        cut_width: 2.0,
        cut_length: 2.5,
    });
    let l_poly = l_rect.to_polygon();
    let al_q2 = analyze(&Layout::preset(l_rect, LayoutPreset::Stereo));
    let al_p2 = analyze(&Layout::preset(l_poly, LayoutPreset::Stereo));
    assert!(al_p2.modes.len() >= 5);
    for i in 0..5 {
        let f_q2 = al_q2.modes[i].hz;
        let f_p2 = al_p2.modes[i].hz;
        let rel = (f_p2 - f_q2).abs() / f_q2;
        assert!(rel < 0.015, "L-shape mode {i} mismatch: Q2={f_q2:.3} Hz, tri-P2={f_p2:.3} Hz ({:.2}%)", rel * 100.0);
    }
}

#[test]
fn chamfered_and_splayed_rooms_solve_full_planner_and_acoustics_pipeline() {
    let cases = [
        chamfered_room(5.0, 6.0, 2.6, [1.0, 1.0, 0.0, 0.0]),
        chamfered_room(5.0, 6.0, 2.4, [0.8, 0.8, 0.8, 0.8])
            .with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.3 })
            .normalized(),
        chamfered_room(5.0, 6.0, 2.4, [0.9, 0.0, 0.0, 0.9])
            .with_ceiling(Ceiling::Gable { ridge: RidgeAxis::FrontToBack, peak_height: 3.5 })
            .normalized(),
        RoomDims::new(5.0, 6.0, 2.4)
            .with_footprint(Footprint::Polygon(RoomPolygon::splayed_rect(5.0, 6.0, 0.7).unwrap()))
            .with_ceiling(Ceiling::DoubleGable { flat_height: 3.4, slope_run: 1.2 })
            .normalized(),
    ];
    let cancel = AtomicBool::new(false);
    let opts = SimOptions::default();
    for room in cases {
        let layout = Layout::preset(room, LayoutPreset::Stereo);
        let analysis = analyze(&layout);
        assert!(analysis.scores.overall.is_finite());
        assert!(!analysis.modes.is_empty());
        let sim = acoustics::simulate(&layout, &opts, &cancel).expect("acoustics sim");
        assert!(sim.rt_mid().is_finite() && sim.rt_mid() > 0.0);
        assert!(sim.schroeder_hz.is_finite() && sim.schroeder_hz > 20.0);
    }
}

#[test]
fn calibration_matches_identical_polygon_rooms_and_distinguishes_edits() {
    let r1 = chamfered_room(5.0, 6.0, 2.6, [0.9, 0.9, 0.0, 0.0]);
    let r2 = chamfered_room(5.0, 6.0, 2.6, [0.91, 0.9, 0.0, 0.0]);
    let r3 = chamfered_room(5.0, 6.0, 2.6, [1.3, 0.9, 0.0, 0.0]);
    assert!(footprints_match(r1, r2));
    assert!(rooms_match(r1, r2));
    assert!(!footprints_match(r1, r3));
    assert!(!rooms_match(r1, r3));
}

#[test]
fn rotatable_45_degree_objects_obb_clamping_snapping_and_acoustics() {
    assert!((normalize_angle_deg(405.0) - 45.0).abs() < 1e-9);
    assert!((normalize_angle_deg(315.0) - (-45.0)).abs() < 1e-9);
    assert!((normalize_angle_deg(-45.0) - (-45.0)).abs() < 1e-9);

    // Serde omits default 0° angle and round-trips 45°.
    let straight = RoomObject::sized(ObjectKind::Wall, 2.5, 3.0, 1.8, 0.15);
    assert!(!serde_json::to_string(&straight).unwrap().contains("angle_deg"));
    let mut diag = straight;
    diag.angle_deg = 45.0;
    let json = serde_json::to_string(&diag).unwrap();
    assert!(json.contains("angle_deg"));
    let back: RoomObject = serde_json::from_str(&json).unwrap();
    assert!((back.angle_deg - 45.0).abs() < 1e-9);

    // Clamping a rotated object keeps all 4 OBB corners inside a 45° cut-corner room.
    let room = chamfered_room(5.0, 6.0, 2.6, [1.4, 1.4, 0.0, 0.0]);
    let mut wall_near_cut = RoomObject::sized(ObjectKind::Wall, 0.3, 0.3, 1.2, 0.14);
    wall_near_cut.angle_deg = 45.0;
    let clamped = wall_near_cut.clamped(room);
    for [cx, cy] in clamped.obb_corners() {
        assert!(room.contains_xy(cx, cy), "OBB corner ({cx:.3}, {cy:.3}) escaped polygon room");
    }

    // Snapping a wall panel near the front-left 45° cut corner aligns its angle flush with that wall.
    let panel = RoomObject::sized(ObjectKind::Panel10, 0.72, 0.72, 0.60, 0.10);
    let snapped = panel.snap_to_angled_wall(room, 0.35).expect("expected panel to snap onto 45° cut corner");
    let ang_mod = snapped.angle_deg.rem_euclid(180.0);
    assert!(
        (ang_mod - 45.0).abs() < 1.0 || (ang_mod - 135.0).abs() < 1.0,
        "snapped panel should align at 45°/135°, got {ang_mod:.1}°"
    );

    // 3D ray acoustics: a 45° full-height interior wall centred across the direct line from Left speaker to seat occludes it.
    let base_layout = Layout::preset(RoomDims::new(5.0, 6.0, 2.6), LayoutPreset::Stereo);
    let l_pos = base_layout.speakers[0].pos;
    let seat = base_layout.seat;
    let mid_x = 0.5 * (l_pos.x + seat.x);
    let mid_y = 0.5 * (l_pos.y + seat.y);
    let mut blocked_layout = base_layout.clone();
    let mut partition = RoomObject::sized(ObjectKind::Wall, mid_x - 1.0, mid_y - 0.07, 2.0, 0.14);
    partition.angle_deg = 135.0; // perpendicular to the L -> seat diagonal
    blocked_layout.objects.push(partition);

    let cancel = AtomicBool::new(false);
    let opts = SimOptions::default();
    let clear_sim = acoustics::simulate(&base_layout, &opts, &cancel).unwrap();
    let blocked_sim = acoustics::simulate(&blocked_layout, &opts, &cancel).unwrap();
    assert!(clear_sim.speakers[0].blocked_by.is_empty());
    assert!(
        blocked_sim.speakers[0].blocked_by.contains(&0),
        "45° interior wall across direct line should block speaker 0 (blocked_by={:?})",
        blocked_sim.speakers[0].blocked_by
    );
    assert!(
        blocked_sim.speakers[0].shadow_db[4] > 3.0,
        "expected strong 2 kHz diffraction shadow behind 45° wall, got {:.2} dB",
        blocked_sim.speakers[0].shadow_db[4]
    );

    // Offset a thin 45° wall so its AABB overlaps the L->seat segment, but the actual 45° OBB misses it:
    // proves OBB acoustics avoids AABB false blocking!
    let mut near_miss_layout = base_layout.clone();
    let mut near_wall = RoomObject::sized(ObjectKind::Wall, mid_x - 0.45, mid_y - 0.55, 1.4, 0.12);
    near_wall.angle_deg = 45.0;
    near_miss_layout.objects.push(near_wall);
    let near_sim = acoustics::simulate(&near_miss_layout, &opts, &cancel).unwrap();
    assert!(
        near_sim.speakers[0].blocked_by.is_empty(),
        "offset 45° wall whose OBB misses the direct line should not false-block (blocked_by={:?})",
        near_sim.speakers[0].blocked_by
    );
}

#[test]
fn flat_gable_and_double_gable_on_custom_polygon_match_flat_ceiling() {
    let base = chamfered_room(5.0, 6.0, 2.6, [0.9, 0.9, 0.0, 0.0]);
    let flat_layout = Layout::preset(base, LayoutPreset::Stereo);
    let flat_analysis = analyze(&flat_layout);
    let flat_vol = base.volume();
    let flat_ceil = base.ceiling_area();
    let flat_mean = base.mean_height();

    let flat_variants = [
        Ceiling::Gable { ridge: RidgeAxis::FrontToBack, peak_height: 2.6 },
        Ceiling::Gable { ridge: RidgeAxis::LeftToRight, peak_height: 2.6 },
        Ceiling::DoubleGable { flat_height: 2.6, slope_run: 1.2 },
    ];
    for ceiling in flat_variants {
        let r = base.with_ceiling(ceiling).normalized();
        assert_eq!(r.ceiling_planes().len(), 1, "flat {ceiling:?} must emit 1 ceiling plane");
        assert!(
            (r.volume() - flat_vol).abs() < 1e-6,
            "volume mismatch for flat {ceiling:?}: got {}, expected {flat_vol}",
            r.volume()
        );
        assert!(
            (r.ceiling_area() - flat_ceil).abs() < 1e-6,
            "ceiling_area mismatch for flat {ceiling:?}: got {}, expected {flat_ceil}",
            r.ceiling_area()
        );
        assert!(
            (r.mean_height() - flat_mean).abs() < 1e-6,
            "mean_height mismatch for flat {ceiling:?}: got {}, expected {flat_mean}",
            r.mean_height()
        );
        let lay = Layout::preset(r, LayoutPreset::Stereo);
        let a = analyze(&lay);
        assert_eq!(
            a.ceiling_reflections.len(),
            flat_analysis.ceiling_reflections.len(),
            "flat {ceiling:?} must not duplicate ceiling reflections"
        );
    }
}

#[test]
fn polygon_rejects_winding_inversion_and_degenerate_deserialized_polygons_never_panic() {
    let rect = rect_poly(4.0, 5.0);
    // Sliding the front wall 10 m inward turns the rectangle inside-out (CCW) and must fail.
    assert!(rect.move_edge(0, -10.0).is_none(), "inverting polygon via move_edge must return None");
    // Dragging a vertex across a triangle to invert winding must also fail.
    let tri = RoomPolygon::from_slice(&[[0.0, 0.0], [4.0, 0.0], [2.0, 4.0]]).unwrap();
    assert!(tri.is_simple());
    assert!(tri.move_vertex(2, 2.0, -4.0).is_none(), "inverting polygon via move_vertex must return None");

    // Directly constructed CCW polygon fails `is_simple` and `RoomDims::is_valid`.
    let ccw = RoomPolygon::from_slice(&[[0.0, 0.0], [0.0, 5.0], [4.0, 5.0], [4.0, 0.0]]).unwrap();
    assert!(!ccw.is_simple(), "CCW polygon must not pass is_simple");
    let raw_ccw_room = RoomDims { footprint: Footprint::Polygon(ccw), ..RoomDims::new(4.0, 5.0, 2.6) };
    assert!(!raw_ccw_room.is_valid(), "unnormalized CCW polygon room must not pass is_valid");

    // `with_polygon_shifted` still normalizes a valid CCW input polygon into CW screen order.
    let (norm_room, _, _) = RoomDims::new(4.0, 5.0, 2.6).with_polygon_shifted(ccw).expect("CCW input normalizes to CW");
    assert!(norm_room.is_valid());
    assert!(norm_room.custom_polygon().unwrap().is_simple());

    // Deserialized degenerate polygons (collinear zero-area and self-intersecting bowtie) must
    // fail `is_valid()` and fall back cleanly without panicking in FEM, planner, or 3D acoustics.
    let collinear = RoomPolygon::from_slice(&[[0.0, 0.0], [2.0, 0.0], [4.0, 0.0]]).unwrap();
    let bowtie = RoomPolygon::from_slice(&[[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]]).unwrap();
    let cancel = AtomicBool::new(false);
    for bad_poly in [collinear, bowtie] {
        let raw_json = serde_json::to_string(&RoomDims {
            footprint: Footprint::Polygon(bad_poly),
            ..RoomDims::new(4.0, 5.0, 2.6)
        })
        .unwrap();
        let bad_room: RoomDims = serde_json::from_str(&raw_json).expect("deserializes corrupt JSON");
        assert!(!bad_room.is_valid(), "corrupt polygon must fail is_valid");

        // Direct ModalModel call must not panic in tri2d::locate_tri.
        let model = sph_core::room::ModalModel::new(bad_room, 200.0, 0.4, 343.0);
        assert!(!model.lowest_modes(5).is_empty());

        let mut lay = Layout::preset(RoomDims::new(4.0, 5.0, 2.6), LayoutPreset::Stereo);
        lay.room = bad_room;
        let a = analyze(&lay);
        assert!(a.scores.overall.is_finite());
        let sim = acoustics::simulate(&lay, &SimOptions::default(), &cancel).expect("acoustics fallback succeeds");
        assert!(sim.rt_mid().is_finite());
    }
}
