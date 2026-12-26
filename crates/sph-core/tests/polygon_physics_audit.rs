//! Quantitative scientific regression tests verifying physical accuracy of custom polygon rooms
//! (`Footprint::Polygon`) and rotated 45° objects across modal FEM, Morse & Ingard damping,
//! air-gap mounting, Eyring/Sabine absorption, 3D ray tracing, early reflections, wall construction
//! coupling, sloped-ceiling clearance, reflex-corner clamping, and panel Auto-place.

use sph_core::acoustics::{self, Scene, SimOptions, Surface};
use sph_core::mounting::{is_wall_mounted, lf_alpha_gap, mounting};
use sph_core::planner::{
    analyze, auto_place, Layout, LayoutPreset, ObjectKind, OptimizeWhat, RoomObject, WallConstruction, WindowSpec,
};
use sph_core::room::{Bay, Ceiling, CutoutCorner, Footprint, ModalModel, RidgeAxis, RoomDims, RoomPolygon, SlopeWall};
use sph_core::treatment::{
    apply_modal_damping_typed, effective_lf_rt60, exposed_and_covered_areas, exposed_and_covered_areas_obb,
    placement_zone, TreatmentZone,
};
use sph_core::SPEED_OF_SOUND;
use std::sync::atomic::AtomicBool;

fn chamfer_room(w: f64, l: f64, h: f64, cuts: [f64; 4]) -> RoomDims {
    let poly = RoomPolygon::chamfer_rect(w, l, cuts).unwrap();
    RoomDims::new(w, l, h).with_footprint(Footprint::Polygon(poly)).normalized()
}

#[test]
fn angled_wall_panel_does_not_double_count_back_face_in_absorption_or_rt60() {
    let room = chamfer_room(5.0, 6.0, 2.6, [1.5, 0.0, 0.0, 0.0]);

    // Panel flush on the 45° front-left cut corner.
    let raw_45 = RoomObject::sized(ObjectKind::Panel10, 0.72, 0.72, 0.60, 0.10);
    let p45 = raw_45.snap_to_angled_wall(room, 0.5).expect("snap to 45° wall");
    assert_eq!(placement_zone(room, &p45), TreatmentZone::Wall, "45° wall panel must be classified as Wall");

    // Identical panel flush on the straight right wall.
    let p_axis = RoomObject::sized(ObjectKind::Panel10, 4.90, 2.50, 0.10, 0.60);
    assert_eq!(placement_zone(room, &p_axis), TreatmentZone::Wall);

    let m45 = mounting(room, &p45);
    let m_ax = mounting(room, &p_axis);
    let (exp45, cov45) = exposed_and_covered_areas_obb(room, m45.flush.0, m45.flush.1, p45.yaw_rad());
    let (exp_ax, cov_ax) = exposed_and_covered_areas(room, m_ax.flush.0, m_ax.flush.1);

    assert!(
        (exp45 - exp_ax).abs() < 1e-4 && (cov45 - cov_ax).abs() < 1e-4,
        "45° wall panel areas ({exp45:.4}, {cov45:.4}) must match straight wall ({exp_ax:.4}, {cov_ax:.4})"
    );

    // Eyring absorption & total surface area in Scene must match between the two placements.
    let mut lay_45 = Layout::preset(room, LayoutPreset::Stereo);
    lay_45.objects = vec![p45];
    let mut lay_ax = Layout::preset(room, LayoutPreset::Stereo);
    lay_ax.objects = vec![p_axis];
    let (parts_45, surf_45) = Scene::new(&lay_45).absorption();
    let (parts_ax, surf_ax) = Scene::new(&lay_ax).absorption();
    assert!((surf_45 - surf_ax).abs() < 1e-4, "surface area mismatch: {surf_45:.4} vs {surf_ax:.4}");
    let p_abs = |parts: &[(String, [f64; 6])]| {
        parts.iter().find(|(n, _)| n.contains("10 cm")).map(|(_, a)| a[2]).unwrap_or(0.0)
    };
    assert!(
        (p_abs(&parts_45) - p_abs(&parts_ax)).abs() < 1e-4,
        "500 Hz panel absorption mismatch: {:.4} vs {:.4}",
        p_abs(&parts_45),
        p_abs(&parts_ax)
    );
}

#[test]
fn angled_wall_panel_supports_physical_air_gap_and_excludes_bay_glass() {
    let room = chamfer_room(5.0, 6.0, 2.6, [1.5, 0.0, 0.0, 0.0]);
    let mut panel = RoomObject::sized(ObjectKind::Panel10, 0.72, 0.72, 0.60, 0.10)
        .snap_to_angled_wall(room, 0.5)
        .expect("snap to 45° wall");
    assert!(is_wall_mounted(room, &panel));

    let flush_alpha_80 = lf_alpha_gap(&panel, &[], mounting(room, &panel).gap, 80.0);
    panel.air_gap = Some(0.10);
    let m = mounting(room, &panel);
    assert!(m.is_wall_mounted());
    assert!((m.gap - 0.10).abs() < 1e-3, "expected 10 cm air gap on 45° wall, got {:.4} m", m.gap);

    // Panel box shifts strictly inward along the 45° wall normal (+1/√2, +1/√2) by 10 cm.
    let dx = m.panel.0[0] - m.flush.0[0];
    let dy = m.panel.0[1] - m.flush.0[1];
    assert!((dx.hypot(dy) - 0.10).abs() < 1e-3);
    assert!(dx > 0.05 && dy > 0.05, "shift ({dx:.3}, {dy:.3}) should move inward from FL chamfer");

    // Low-frequency bass absorption at 80 Hz strictly increases with the 10 cm air gap.
    let gapped_alpha_80 = lf_alpha_gap(&panel, &[], m.gap, 80.0);
    assert!(
        gapped_alpha_80 > flush_alpha_80 + 0.05,
        "air gap should extend bass absorption at 80 Hz ({gapped_alpha_80:.3} vs {flush_alpha_80:.3})"
    );

    // Bay window angled glass panes must NOT be treated as solid snap walls.
    let bay_room = RoomDims::new(4.8, 6.0, 2.6)
        .with_bay(Some(Bay {
            wall: SlopeWall::Front,
            offset: 0.0,
            opening: 2.4,
            front: 1.2,
            depth: 0.8,
            head_gap: 0.25,
            glass: WindowSpec::default(),
        }))
        .normalized();
    let near_bay = RoomObject::sized(ObjectKind::Panel10, 1.5, 0.4, 0.6, 0.10);
    assert!(near_bay.snap_to_angled_wall(bay_room, 1.0).is_none(), "must not snap panels onto bay window glass");
}

#[test]
fn polygon_wall_construction_and_rotated_modal_damping_match_physics() {
    // Rectangle represented as Polygon under Drywall must match exact Rectangle under Drywall
    // (proving exact wall_area_total + FEM gamma vertical_wall_coupling).
    let rect = RoomDims::new(4.2, 5.4, 2.6);
    let poly_rect = rect
        .with_footprint(Footprint::Polygon(
            RoomPolygon::from_slice(&[[0.0, 0.0], [4.2, 0.0], [4.2, 5.4], [0.0, 5.4]]).unwrap(),
        ))
        .normalized();

    let m_rect = ModalModel::new(rect, 150.0, 0.50, SPEED_OF_SOUND);
    let m_poly = ModalModel::new(poly_rect, 150.0, 0.50, SPEED_OF_SOUND);
    sph_core::planner::WallConstruction::Drywall.sbir_wall_refl(70.0);
    let mut lay_rect = Layout::preset(rect, LayoutPreset::Stereo);
    lay_rect.wall_construction = WallConstruction::Drywall;
    let mut lay_poly = Layout::preset(poly_rect, LayoutPreset::Stereo);
    lay_poly.wall_construction = WallConstruction::Drywall;
    let a_rect = analyze(&lay_rect);
    let a_poly = analyze(&lay_poly);
    for i in 0..6 {
        let rel_t60 = (a_poly.modes[i].t60_s - a_rect.modes[i].t60_s).abs() / a_rect.modes[i].t60_s.max(1e-6);
        assert!(
            rel_t60 < 0.025,
            "Drywall mode {i} T60 mismatch: rect={:.3}s vs poly={:.3}s ({:.1}%)",
            a_rect.modes[i].t60_s,
            a_poly.modes[i].t60_s,
            rel_t60 * 100.0
        );
    }

    // Rotated thick panel on a 45° wall actively damps modal RT60 (quadrature points rotated onto wall).
    let chamf = chamfer_room(5.0, 6.0, 2.6, [1.6, 1.6, 0.0, 0.0]);
    let mut m_bare = ModalModel::new(chamf, 160.0, 0.55, SPEED_OF_SOUND);
    let base_rt = effective_lf_rt60(&m_bare);
    let p_fl =
        RoomObject::sized(ObjectKind::Panel15, 0.8, 0.8, 1.4, 0.15).snap_to_angled_wall(chamf, 0.8).expect("snap FL");
    let p_fr =
        RoomObject::sized(ObjectKind::Panel15, 4.2, 0.8, 1.4, 0.15).snap_to_angled_wall(chamf, 0.8).expect("snap FR");
    apply_modal_damping_typed(&mut m_bare, &[p_fl, p_fr], &[]);
    let damped_rt = effective_lf_rt60(&m_bare);
    assert!(damped_rt < base_rt - 0.01, "45° wall panels should damp LF modal RT60 ({damped_rt:.3} vs {base_rt:.3})");

    // Ensure m_rect/m_poly unused silence not needed
    assert!(effective_lf_rt60(&m_rect) > 0.0 && effective_lf_rt60(&m_poly) > 0.0);
}

#[test]
fn rotated_rug_matches_in_3d_ray_tracing_and_rotated_sofa_does_not_false_block_seat() {
    let room = RoomDims::new(5.0, 6.0, 2.6);
    let mut layout = Layout::preset(room, LayoutPreset::Stereo);
    // Floor bounce point for Left speaker -> seat:
    let s = layout.speakers[0].pos;
    let r = layout.seat;
    let t = s.z / (s.z + r.z);
    let (bx, by) = (s.x + t * (r.x - s.x), s.y + t * (r.y - s.y));

    // Place a long narrow 45° rug offset along its 45° diagonal so (bx, by) is inside the
    // rotated OBB (0.5 m along the 45° axis from rug centre) but OUTSIDE its unrotated local rect!
    let d_off = 0.55;
    let (cx, cy) = (bx - d_off * std::f64::consts::FRAC_1_SQRT_2, by - d_off * std::f64::consts::FRAC_1_SQRT_2);
    let mut rug = RoomObject::sized(ObjectKind::Rug, cx - 0.90, cy - 0.25, 1.80, 0.50);
    rug.angle_deg = 45.0;
    // Sanity: (bx, by) is inside rotated OBB (`gap < 0`), yet outside unrotated `[rug.x..x+w, rug.y..y+d]`.
    assert!(rug.gap(bx, by) < -0.05);
    assert!(by > rug.y + rug.d + 0.05, "test point must lie outside unrotated rug rect");
    layout.objects.push(rug);

    let sim = acoustics::simulate(&layout, &SimOptions::default(), &AtomicBool::new(false)).unwrap();
    let floor_refl =
        sim.speakers[0].reflections.iter().find(|rf| rf.surface == Surface::Floor).expect("floor reflection");
    assert_eq!(floor_refl.material, "Rug", "3D acoustics must see rotated 45° rug at floor bounce point");

    // Place a 45° rotated sofa directly under the listening seat: direct path must stay clear!
    let mut sofa = RoomObject::sized(ObjectKind::Sofa, r.x - 1.0, r.y - 0.45, 2.0, 0.9);
    sofa.angle_deg = 45.0;
    sofa.h = 1.15; // taller than ear height unless properly lowered by obb_contains!
    layout.objects.push(sofa);
    let analysis = analyze(&layout);
    assert!(
        analysis.occluded.is_empty(),
        "45° sofa under listening seat must be lowered beneath ears, got {:?}",
        analysis.occluded
    );
}

#[test]
fn sloped_ceiling_clamps_rotated_wall_and_reflex_corner_blocks_quad_straddle() {
    // Under a sloped ceiling rising from Front (1.8 m) to Back (3.4 m), a 45° interior wall near
    // the front has one rotated corner closer to y=0 than its unrotated rect: wall_height must
    // stay under the ceiling at ALL 4 rotated corners!
    let sloped = RoomDims::slanted(5.0, 6.0, 1.8, 3.4, SlopeWall::Back).normalized();
    let mut diag_wall = RoomObject::sized(ObjectKind::Wall, 1.5, 1.0, 2.0, 0.14);
    diag_wall.angle_deg = 45.0;
    let wh = diag_wall.wall_height(sloped);
    for [cx, cy] in diag_wall.obb_corners() {
        let ceil = sloped.ceiling_height_at(cx, cy);
        assert!(
            wh <= ceil + 1e-6,
            "45° wall height {wh:.3} poked through sloped ceiling {ceil:.3} at ({cx:.2}, {cy:.2})"
        );
    }

    // Reflex inner corner at (2.0, 2.5) of an L-shape polygon must not lie strictly inside a quad.
    let l_room = RoomDims::new(5.0, 6.0, 2.6)
        .with_footprint(Footprint::LShape { corner: CutoutCorner::FrontLeft, cut_width: 2.0, cut_length: 2.5 })
        .to_polygon();
    let poly = l_room.custom_polygon().unwrap();
    // Large quad spanning across the reflex corner (2.0, 2.5).
    assert!(!poly.contains_quad(&[[1.5, 2.0], [3.5, 2.0], [3.5, 4.0], [1.5, 4.0]]));
    let mut rotated_sofa = RoomObject::sized(ObjectKind::Sofa, 1.2, 1.9, 1.8, 1.0);
    rotated_sofa.angle_deg = 35.0;
    let clamped = rotated_sofa.clamped(l_room);
    assert!(poly.contains_quad(&clamped.obb_corners()), "clamped rotated sofa must stay strictly inside L-polygon");
}

#[test]
fn auto_place_mounts_and_preserves_panels_on_all_angled_custom_polygon_walls() {
    // Build a 6-wall splayed/angled polygon (zero axis-aligned walls, like the user's screenshot!).
    let poly =
        RoomPolygon::from_slice(&[[0.30, 0.20], [3.80, 0.00], [4.05, 5.15], [0.80, 5.95], [0.00, 5.20], [0.65, 3.10]])
            .unwrap();
    assert!(poly.is_simple());
    let room = RoomDims::new(4.05, 5.95, 2.6).with_footprint(Footprint::Polygon(poly)).normalized();

    let mut layout = Layout::preset(room, LayoutPreset::Stereo);
    // Add two freestanding wall panels in the middle of the room.
    layout.objects.push(RoomObject::sized(ObjectKind::Panel10, 1.7, 2.2, 0.60, 0.10));
    layout.objects.push(RoomObject::sized(ObjectKind::Panel10, 2.3, 2.2, 0.60, 0.10));

    let cancel = AtomicBool::new(false);
    let what = OptimizeWhat { seat: false, mains: false, subs: false };
    let placed = auto_place(&layout, what, true, &cancel).expect("auto_place");
    assert!(placed.panels_moved > 0, "Auto-place should mount panels onto angled polygon walls");
    let mounted_count = placed.layout.objects.iter().filter(|o| is_wall_mounted(room, o)).count();
    assert!(mounted_count >= 1, "at least one panel should be mounted flush on an angled wall");
    assert!(
        placed.layout.objects.iter().any(|o| o.is_rotated()),
        "panel mounted on angled polygon wall should be rotated to align with that wall"
    );

    // Running Auto-place again must keep the angled-wall panels mounted (not yank them off).
    let second = auto_place(&placed.layout, what, true, &cancel).expect("second auto_place");
    let mounted_after = second.layout.objects.iter().filter(|o| is_wall_mounted(room, o)).count();
    assert_eq!(mounted_after, mounted_count, "Auto-place should preserve panels mounted on angled walls");
}

#[test]
fn complex_nonconvex_and_narrow_polygons_are_stable_across_all_ceilings() {
    let user_like =
        RoomPolygon::from_slice(&[[0.30, 0.20], [3.80, 0.00], [4.05, 5.15], [0.80, 5.95], [0.00, 5.20], [0.65, 3.10]])
            .unwrap();
    let narrow_hex = RoomPolygon::chamfer_rect(2.0, 8.5, [0.55, 0.55, 0.55, 0.55]).unwrap();
    let ceilings = [
        Ceiling::Flat,
        Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.3 },
        Ceiling::Gable { ridge: RidgeAxis::FrontToBack, peak_height: 3.4 },
        Ceiling::DoubleGable { flat_height: 3.3, slope_run: 0.7 },
    ];
    let cancel = AtomicBool::new(false);
    let opts = SimOptions { rays: 256, ..SimOptions::default() };

    for poly in [user_like, narrow_hex] {
        let (_, _, _, w, l) = poly.normalized_with_shift().unwrap();
        for ceiling in ceilings {
            let room =
                RoomDims::new(w, l, 2.3).with_footprint(Footprint::Polygon(poly)).with_ceiling(ceiling).normalized();
            assert!(room.is_valid());
            let mut layout = Layout::preset(room, LayoutPreset::Stereo);
            layout.clamp_into_room();
            let a = analyze(&layout);
            assert!(a.scores.overall.is_finite() && !a.modes.is_empty());
            let sim = acoustics::simulate(&layout, &opts, &cancel).unwrap();
            assert!(sim.rt_mid().is_finite() && sim.rt_mid() > 0.05 && sim.rt_mid() < 5.0);
            // Verify interior seat point is strictly inside the polygon and under the ceiling.
            assert!(room.contains_xy(layout.seat.x, layout.seat.y));
            assert!(layout.seat.z < room.ceiling_height_at(layout.seat.x, layout.seat.y));
        }
    }
}
