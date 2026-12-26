//! Comprehensive tests for placing doors, windows, wall openings, panels, soffits (vertical &
//! ceiling–wall), TVs, walls, and furniture on custom angled walls (45° cut corners, arbitrary
//! custom angles, and all-angled splayed polygons).

use sph_core::acoustics::{self, Scene, SimOptions, Surface};
use sph_core::mounting::{footprint_for_panel_at, is_wall_mounted, mounting};
use sph_core::object_group::resized;
use sph_core::openings::{
    angled_door_fold_beyond, angled_door_hinge_high, angled_door_local_hinge, angled_opening_mount,
    angled_standing_mount, any_open_door, door_leaf_obb, doorway_obb, in_open_doorway_on, is_mounted_opening,
    is_standing_door, opening_absorption, opening_obb, wall_opening_obb, window_obb,
};
use sph_core::planner::{
    analyze, auto_place, wall_panel_object, wall_reflection_panel_coord, Drapes, Layout, LayoutPreset, ObjectKind,
    OptimizeWhat, RoomObject, WindowSpec,
};
use sph_core::room::{Bay, Ceiling, Footprint, ModalModel, RoomDims, RoomPolygon, SlopeWall};
use sph_core::treatment::{apply_modal_damping_typed, effective_lf_rt60, wall_panel_treating};
use sph_core::SPEED_OF_SOUND;
use std::sync::atomic::AtomicBool;

fn chamfer_room(w: f64, l: f64, h: f64, cuts: [f64; 4]) -> RoomDims {
    let poly = RoomPolygon::chamfer_rect(w, l, cuts).unwrap();
    RoomDims::new(w, l, h).with_footprint(Footprint::Polygon(poly)).normalized()
}

fn all_angled_room() -> RoomDims {
    // 6-wall custom polygon with zero axis-aligned walls (every edge is at a custom angle).
    let poly =
        RoomPolygon::from_slice(&[[0.35, 0.25], [3.95, 0.00], [4.40, 5.20], [1.10, 6.00], [0.00, 5.10], [0.55, 2.80]])
            .unwrap();
    assert!(poly.is_simple());
    RoomDims::new(4.40, 6.00, 2.6).with_footprint(Footprint::Polygon(poly)).normalized()
}

#[test]
fn doors_on_angled_walls_support_single_double_open_closed_hinge_flip_and_physics() {
    let room = chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0]);
    // Front-left 45° chamfer spans from (0, 1.8) to (1.8, 0), length ~2.546 m.
    let raw_door = RoomObject::sized(ObjectKind::Door, 0.70, 0.70, 0.90, 0.90);
    let mut door = raw_door.snap_to_angled_wall(room, 1.0).expect("door must snap to 45° wall");

    assert!(door.is_rotated(), "angled door must be rotated");
    assert!(is_standing_door(room, &door));
    assert!(is_mounted_opening(room, &door));
    let m = angled_opening_mount(room, &door).expect("angled door mount");
    assert!((m.width - 0.90).abs() < 1e-3);
    assert!((m.depth - 0.90).abs() < 1e-3);
    assert!(doorway_obb(room, &door).is_some());
    assert!(door_leaf_obb(room, &door).is_none(), "closed door has no standing leaf");
    assert!(!any_open_door(room, &[door]));

    // Closed angled door matches straight-wall door absorption.
    let straight_door = RoomObject::sized(ObjectKind::Door, 4.10, 2.50, 0.90, 0.90);
    let abs_ang = opening_absorption(room, &door).expect("angled door absorption");
    let abs_str = opening_absorption(room, &straight_door).expect("straight door absorption");
    for b in 0..6 {
        assert!((abs_ang[b] - abs_str[b]).abs() < 1e-4, "band {b}: {} vs {}", abs_ang[b], abs_str[b]);
    }

    // Open single door: produces standing rotated leaf OBB, hinge flips cleanly, lets reflections escape.
    door.open = true;
    assert!(any_open_door(room, &[door]));
    let (leaf_lo0, leaf_hi0, leaf_yaw0) = door_leaf_obb(room, &door).expect("open single door leaf");
    assert!((leaf_yaw0 - m.yaw_rad).abs() < 1e-6);
    let h0 = angled_door_hinge_high(&m, &door);
    let local0 = angled_door_local_hinge(room, &m, &door);

    door.hinge_flip = true;
    assert_eq!(angled_door_hinge_high(&m, &door), !h0);
    let local1 = angled_door_local_hinge(room, &m, &door);
    assert_ne!(local0, local1, "flipping hinge must switch local hinge corner");
    let (leaf_lo1, leaf_hi1, _) = door_leaf_obb(room, &door).expect("flipped open door leaf");
    let c0 = [0.5 * (leaf_lo0[0] + leaf_hi0[0]), 0.5 * (leaf_lo0[1] + leaf_hi0[1])];
    let c1 = [0.5 * (leaf_lo1[0] + leaf_hi1[0]), 0.5 * (leaf_lo1[1] + leaf_hi1[1])];
    assert!((c0[0] - c1[0]).hypot(c0[1] - c1[1]) > 0.75, "flipped leaf should move to opposite end of doorway");

    // Point on the angled doorway counts as `in_open_doorway_on`.
    let [mx, my] = m.point_at(0.5 * (m.s0 + m.s1), 0.0);
    assert!(in_open_doorway_on(room, &[door], m.seg, mx, my, 1.0));
    assert!(!in_open_doorway_on(room, &[door], m.seg, mx, my, 2.3), "above doorway lintel is still wall");

    // Open angled door damps modal bass RT60 and matches straight open door in Scene absorption.
    let mut modal_bare = ModalModel::new(room, 160.0, 0.55, SPEED_OF_SOUND);
    let rt_bare = effective_lf_rt60(&modal_bare);
    apply_modal_damping_typed(&mut modal_bare, &[door], &[]);
    let rt_open = effective_lf_rt60(&modal_bare);
    assert!(rt_open < rt_bare - 0.01, "open angled door should damp LF RT60 ({rt_open:.3} vs {rt_bare:.3})");

    // Double open door: no standing leaf, bounded fold lengths beyond doorway.
    door.double_door = true;
    assert!(door_leaf_obb(room, &door).is_none(), "double door leaves fold flat against the wall");
    let (fl, fh) = angled_door_fold_beyond(room, &m, &door);
    assert!(fl > 0.1 && fh > 0.1 && (fl + fh + m.width - m.seg.len()).abs() < 1e-3);

    // Disabled angled door: still stands on the wall for drawing, but is ignored acoustically.
    door.disabled = true;
    assert!(is_standing_door(room, &door));
    assert!(angled_standing_mount(room, &door).is_some());
    assert!(!is_mounted_opening(room, &door));
    assert!(opening_obb(room, &door).is_none());
    assert!(!any_open_door(room, &[door]));
}

#[test]
fn windows_and_wall_openings_on_angled_walls_affect_reflections_damping_and_auto_place() {
    let room = chamfer_room(5.0, 6.0, 2.6, [2.0, 0.0, 0.0, 0.0]);
    let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis() && !s.bay).expect("chamfer wall");

    // 1. Angled window with heavy closed drapes vs bare single glazing.
    let mut win = RoomObject::sized(ObjectKind::Window, 0.80, 0.80, 1.40, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("window must snap to 45° wall");
    assert!(win.is_rotated() && is_mounted_opening(room, &win));
    assert!(window_obb(room, &win).is_some());
    win.window = WindowSpec { double: false, drapes: Drapes::None, drapes_closed: false, sill: 0.70 };
    let abs_bare = opening_absorption(room, &win).expect("bare window absorption");
    win.window.drapes = Drapes::Heavy;
    win.window.drapes_closed = true;
    let abs_draped = opening_absorption(room, &win).expect("draped window absorption");
    assert!(
        abs_draped[3] > abs_bare[3] + 0.5,
        "closed heavy drapes on angled wall should add mid/high absorption ({:.2} vs {:.2})",
        abs_draped[3],
        abs_bare[3]
    );

    // 2. Reflection landing on the angled window picks up heavy-drape absorption vs bare wall.
    let mut lay_bare = Layout::preset(room, LayoutPreset::Stereo);
    lay_bare.speakers[0].pos.x = 1.15;
    lay_bare.speakers[0].pos.y = 1.50;
    lay_bare.seat.x = 2.50;
    lay_bare.seat.y = 3.00;
    let mut lay_win = lay_bare.clone();
    // Place wide draped window spanning nearly the whole chamfer wall so any bounce on it hits the drapes.
    let mut full_win = RoomObject::sized(ObjectKind::Window, 1.0, 1.0, 2.50, 0.10)
        .snap_to_wall_segment(room, chamfer_seg)
        .expect("full chamfer window");
    full_win.window = WindowSpec { double: false, drapes: Drapes::Heavy, drapes_closed: true, sill: 0.20 };
    full_win.h = 2.40;
    lay_win.objects.push(full_win);

    let a_bare = analyze(&lay_bare);
    let a_win = analyze(&lay_win);
    let chamfer_refl_bare = a_bare
        .reflections
        .iter()
        .chain(&a_bare.end_reflections)
        .find(|r| chamfer_seg.contains_xy(r.wall_x, r.wall_y, 0.04));
    let chamfer_refl_win = a_win
        .reflections
        .iter()
        .chain(&a_win.end_reflections)
        .find(|r| chamfer_seg.contains_xy(r.wall_x, r.wall_y, 0.04));
    if let (Some(rb), Some(rw)) = (chamfer_refl_bare, chamfer_refl_win) {
        assert!(
            rw.level_db < rb.level_db - 2.0,
            "heavy closed drapes on angled wall should attenuate reflection ({:.1} dB vs {:.1} dB)",
            rw.level_db,
            rb.level_db
        );
    }

    // 3. Doorless wall opening on the same angled wall removes the reflection completely.
    let mut lay_open = lay_bare.clone();
    let mut opening = RoomObject::sized(ObjectKind::Opening, 1.0, 1.0, 2.50, 0.10)
        .snap_to_wall_segment(room, chamfer_seg)
        .expect("chamfer opening");
    opening.h = 2.40;
    assert!(wall_opening_obb(room, &opening).is_some());
    assert!(any_open_door(room, &[opening]));
    lay_open.objects.push(opening);
    let a_open = analyze(&lay_open);
    let chamfer_refl_open = a_open
        .reflections
        .iter()
        .chain(&a_open.end_reflections)
        .find(|r| chamfer_seg.contains_xy(r.wall_x, r.wall_y, 0.04));
    assert!(chamfer_refl_open.is_none(), "reflection hitting angled wall opening should escape (no bounce)");

    // 4. Auto-place must NOT place an acoustic panel over a window or opening on an angled wall.
    let mut lay_ap = lay_win.clone();
    lay_ap.objects.push(RoomObject::sized(ObjectKind::Panel10, 2.5, 3.0, 0.60, 0.10));
    let placed =
        auto_place(&lay_ap, OptimizeWhat { seat: false, mains: false, subs: false }, true, &AtomicBool::new(false))
            .expect("auto_place");
    let panel = placed.layout.objects.iter().find(|o| o.is_wall_panel()).expect("panel");
    let win_m = angled_opening_mount(room, &full_win).expect("window mount");
    let on_chamfer_over_win = chamfer_seg.dist_xy(panel.centre().0, panel.centre().1) < 0.15 && {
        let s = (panel.centre().0 - chamfer_seg.x0) * win_m.tangent[0]
            + (panel.centre().1 - chamfer_seg.y0) * win_m.tangent[1];
        s > win_m.s0 && s < win_m.s1
    };
    assert!(!on_chamfer_over_win, "Auto-place must not hang a panel over an angled-wall window");

    // 5. Scene::new includes angled window/opening in 3D ray tracing and Eyring absorption.
    let sim = acoustics::simulate(&lay_win, &SimOptions { rays: 128, ..Default::default() }, &AtomicBool::new(false))
        .expect("3D sim with angled window");
    assert!(sim.rt_mid().is_finite() && sim.rt_mid() > 0.05);
    let (parts, _) = Scene::new(&lay_open).absorption();
    assert!(
        parts.iter().any(|(name, _)| name == "Open doorway"),
        "angled wall opening must contribute Open doorway absorption in Scene: {parts:?}"
    );
}

#[test]
fn every_wall_mountable_object_snaps_cleanly_to_arbitrary_angled_walls_and_back_to_straight() {
    // Default 0.80 m 45° cut corner has length ~1.131 m: even 1.20 m Window/Opening & 1.45 m TV fit cleanly!
    let chamfer = chamfer_room(5.0, 6.0, 2.6, [0.80, 0.0, 0.0, 0.0]);
    let big_splayed = all_angled_room();

    for kind in ObjectKind::ALL {
        let mut o = RoomObject::new(kind, 2.0, 2.5);
        assert!(o.can_snap_to_wall(), "{kind:?} should be wall-snappable");
        let snapped = o.snap_to_angled_wall(big_splayed, f64::INFINITY).expect("must snap to angled wall");
        assert!(snapped.is_rotated(), "{kind:?} should rotate to align with angled wall");
        for [cx, cy] in snapped.obb_corners() {
            assert!(big_splayed.contains_xy(cx, cy), "{kind:?} corner ({cx:.3}, {cy:.3}) escaped polygon after snap");
        }
        if kind.is_opening() {
            assert!(is_mounted_opening(big_splayed, &snapped), "{kind:?} must count as mounted on angled wall");
        }
        // Bed preserves headboard width (1.6) along wall and length (2.0) into room.
        if kind == ObjectKind::Bed {
            assert!((snapped.w - 1.6).abs() < 0.05 && (snapped.d - 2.0).abs() < 0.05);
            assert_eq!(snapped.facing, 0);
        }
        // Default 1.20 m window & opening also snap cleanly onto a standard 0.80 m chamfer wall (len 1.13 m).
        if matches!(kind, ObjectKind::Window | ObjectKind::Opening | ObjectKind::Door | ObjectKind::Tv) {
            o = RoomObject::new(kind, 0.55, 0.55);
            let on_chamfer = o.snap_to_angled_wall(chamfer, 1.0).expect("must fit standard 0.80 m chamfer");
            assert!(on_chamfer.is_rotated());
            if kind.is_opening() {
                assert!(
                    is_mounted_opening(chamfer, &on_chamfer),
                    "{kind:?} must mount cleanly on a standard 0.80 m 45° cut corner"
                );
            }
        }
    }

    // Horizontal ceiling–wall soffit snaps to angled walls AND new_ceiling_soffit works in all-angled rooms.
    let cs = RoomObject::ceiling_soffit(1.0, 1.0, 1.60, 0.42);
    assert!(cs.can_snap_to_wall() && cs.auto_snaps_to_wall());
    let cs_snapped = cs.snap_to_angled_wall(big_splayed, f64::INFINITY).expect("ceiling soffit snaps to angled wall");
    assert!(cs_snapped.is_rotated() && cs_snapped.is_ceiling_soffit());

    let lay_all = Layout::preset(big_splayed, LayoutPreset::Stereo);
    for kind in [ObjectKind::Door, ObjectKind::Window, ObjectKind::Opening] {
        let added = lay_all.new_object(kind);
        assert!(
            is_mounted_opening(big_splayed, &added),
            "new_object({kind:?}) in an all-angled polygon room must mount flush on an angled wall"
        );
    }
    let added_cs = lay_all.new_ceiling_soffit();
    assert!(added_cs.is_rotated() && added_cs.is_ceiling_soffit());

    // Snap an asymmetric double door straight -> angled -> straight and confirm dimensions survive.
    let dbl = RoomObject { double_door: true, ..RoomObject::sized(ObjectKind::Door, 1.5, 5.2, 1.40, 0.80) };
    let on_ang = dbl.snap_to_angled_wall(chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0]), f64::INFINITY).unwrap();
    assert!((on_ang.w - 1.40).abs() < 1e-3 && (on_ang.d - 0.80).abs() < 1e-3 && on_ang.is_rotated());
    let left_wall = chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0])
        .wall_segments()
        .into_iter()
        .find(|s| s.is_axis() && s.side == SlopeWall::Left)
        .unwrap();
    let back_on_left =
        on_ang.snap_to_wall_segment(chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0]), left_wall).unwrap();
    assert!(!back_on_left.is_rotated() && back_on_left.side_wall);
    assert!((back_on_left.d - 1.40).abs() < 1e-3 && (back_on_left.w - 0.80).abs() < 1e-3);
}

#[test]
fn angled_wall_resizing_air_gap_drag_reflection_toggle_and_sloped_ceilings_work() {
    let room = chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0])
        .with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.4 })
        .normalized();

    // Resizing an angled window keeps it mounted flush on the 45° wall.
    let win = RoomObject::sized(ObjectKind::Window, 0.9, 0.9, 1.20, 0.10).snap_to_angled_wall(room, 1.5).unwrap();
    let wider = resized(room, &win, Some(1.60), None);
    assert!(is_mounted_opening(room, &wider), "resized angled window must remain mounted on angled wall");
    assert!((wider.w - 1.60).abs() < 1e-3);

    // Dragging an air-gapped panel onto/off an angled wall maps drawn position back to flush footprint.
    let mut panel =
        RoomObject::sized(ObjectKind::Panel10, 0.9, 0.9, 0.60, 0.10).snap_to_angled_wall(room, 1.5).unwrap();
    panel.air_gap = Some(0.12);
    let m = mounting(room, &panel);
    assert!(m.is_wall_mounted() && (m.gap - 0.12).abs() < 1e-3);
    let back_corner = footprint_for_panel_at(room, &panel, m.panel.0[0], m.panel.0[1]);
    assert!(
        (back_corner.0 - panel.x).hypot(back_corner.1 - panel.y) < 0.02,
        "footprint_for_panel_at on angled wall should map drawn panel back to wall footprint"
    );

    // Reflection panel placement helper works on solid angled walls, still rejects bay glass.
    let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis() && !s.bay).unwrap();
    let (mx, my) = (0.5 * (chamfer_seg.x0 + chamfer_seg.x1), 0.5 * (chamfer_seg.y0 + chamfer_seg.y1));
    let wall = match chamfer_seg.side {
        SlopeWall::Left => sph_core::planner::Wall::Left,
        SlopeWall::Right => sph_core::planner::Wall::Right,
        SlopeWall::Front => sph_core::planner::Wall::Front,
        SlopeWall::Back => sph_core::planner::Wall::Back,
    };
    let coord = wall_reflection_panel_coord(room, wall, mx, my).expect("solid angled wall accepts panels");
    let placed = wall_panel_object(room, wall, coord, mx, my);
    assert!(placed.is_rotated() && is_wall_mounted(room, &placed));
    assert_eq!(wall_panel_treating(room, &[placed], None, wall, 0.0, mx, my, 1.0), Some(0));

    // Surface wall classification recognizes angled wall panels (for 3D Walls layer).
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.objects = vec![placed];
    assert!(acoustics::surface_wall(&lay, Surface::Object { index: 0, top: false }).is_some());

    // Bay window angled glass still rejects panels.
    let bay_room = RoomDims::new(5.0, 6.0, 2.6).with_bay(Some(Bay::new(SlopeWall::Left))).normalized();
    let bay_angled = bay_room.wall_segments().into_iter().find(|s| s.bay && !s.is_axis()).unwrap();
    let (bx, by) = (0.5 * (bay_angled.x0 + bay_angled.x1), 0.5 * (bay_angled.y0 + bay_angled.y1));
    let bwall = match bay_angled.side {
        SlopeWall::Left => sph_core::planner::Wall::Left,
        SlopeWall::Right => sph_core::planner::Wall::Right,
        SlopeWall::Front => sph_core::planner::Wall::Front,
        SlopeWall::Back => sph_core::planner::Wall::Back,
    };
    assert!(wall_reflection_panel_coord(bay_room, bwall, bx, by).is_none());
}

#[test]
fn edge_cases_rotation_180_intersects_rect_snap_no_shrink_and_tv_above_console() {
    use sph_core::planner::normalize_angle_deg;

    // 1. normalize_angle_deg preserves 180° instead of collapsing to 0° (keeps directional items right-way-round).
    assert_eq!(normalize_angle_deg(180.0), 180.0);
    assert_eq!(normalize_angle_deg(-180.0), 180.0);
    assert_eq!(normalize_angle_deg(0.0), 0.0);
    assert_eq!(normalize_angle_deg(360.0), 0.0);
    assert!((normalize_angle_deg(90.0 + 90.0) - 180.0).abs() < 1e-9);
    assert!((normalize_angle_deg(180.0 + 90.0) - (-90.0)).abs() < 1e-9);

    // 2. Exact SAT OBB-vs-AABB intersection rejects empty corners of the rotated bounding box.
    let mut diag = RoomObject::sized(ObjectKind::Wall, 1.5, 2.5, 2.0, 0.14);
    diag.angle_deg = 45.0;
    let [_ax0, ay0, ax1, _ay1] = diag.obb_aabb();
    let (cx, cy) = diag.centre();
    assert!(diag.intersects_rect(cx - 0.05, cy - 0.05, cx + 0.05, cy + 0.05), "center must hit");
    // Top-right corner of the 45°-rotated bar's AABB is empty space (bar runs top-left -> bottom-right).
    assert!(
        !diag.intersects_rect(ax1 - 0.15, ay0, ax1, ay0 + 0.15),
        "empty AABB corner must NOT register as intersecting rotated OBB"
    );

    // 3. Drag auto-snap (`snap_to_nearest_wall`) must NOT shrink a wide opening past a short chamfer wall.
    let short_chamfer = chamfer_room(5.0, 6.0, 2.6, [0.55, 0.0, 0.0, 0.0]); // chamfer len ~0.778 m
    let wide_win = RoomObject::sized(ObjectKind::Window, 0.30, 0.30, 1.60, 0.10);
    if let Some(snapped) = wide_win.snap_to_nearest_wall(short_chamfer, 0.30) {
        assert!(
            snapped.w.max(snapped.d) >= 1.59,
            "drag auto-snap must never shrink a 1.60 m window onto a 0.78 m chamfer (got {:.2} x {:.2})",
            snapped.w,
            snapped.d
        );
    }

    // 4. Explicit `snap_to_angled_wall` prefers an angled wall that fits full width over a shorter closer one.
    let mixed_chamfer = chamfer_room(5.0, 6.0, 2.6, [0.55, 1.80, 0.0, 0.0]);
    let win_mid = RoomObject::sized(ObjectKind::Window, 1.6, 1.0, 1.20, 0.10);
    let snapped = win_mid.snap_to_angled_wall(mixed_chamfer, f64::INFINITY).unwrap();
    assert!((snapped.w - 1.20).abs() < 1e-3, "should prefer full-width 1.80 m chamfer over 0.55 m chamfer");

    // 5. `tv_above_console` preserves the rotated console's angle and aligns along its back edge.
    let room = chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0]);
    let console = RoomObject::sized(ObjectKind::TvConsole, 0.85, 0.85, 1.60, 0.45)
        .snap_to_angled_wall(room, 1.5)
        .expect("console on chamfer");
    let tv = RoomObject::tv_above_console(&console);
    assert!((tv.angle_deg - console.angle_deg).abs() < 1e-6, "TV must inherit console rotation");
    // TV should sit on the console's wall-side back edge, so its centre is closer to the chamfer wall than the console's.
    let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis()).unwrap();
    assert!(
        chamfer_seg.signed_dist(tv.centre().0, tv.centre().1)
            < chamfer_seg.signed_dist(console.centre().0, console.centre().1),
        "TV above rotated console must sit along its back edge toward the angled wall"
    );
}

#[test]
fn edge_cases_angled_panel_mounting_group_drag_reflections_and_sloped_ceiling() {
    use sph_core::mounting::{angled_backing_segment, backing_wall};
    use sph_core::object_group::{shared_offset_held, GroupFields};
    use sph_core::planner::Wall;
    use sph_core::treatment::covers_wall_reflection;

    let room = chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0])
        .with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.6 })
        .normalized();

    // 1. Rotated panel on chamfer near the front/left corner must NOT falsely match an axis backing wall.
    let mut panel = RoomObject::sized(ObjectKind::Panel10, 0.35, 1.45, 0.60, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("panel on chamfer");
    panel.air_gap = Some(0.10);
    assert!(backing_wall(room, &panel).is_none(), "rotated panel must not match axis backing_wall");
    assert!(angled_backing_segment(room, &panel).is_some(), "rotated panel must report angled_backing_segment");
    let m = mounting(room, &panel);
    assert!(m.is_wall_mounted() && (m.gap - 0.10).abs() < 1e-3);
    // Air-gap shift must move along the 45° inward normal (both dx > 0 and dy > 0), not a single axis.
    let dx = m.panel.0[0] - m.flush.0[0];
    let dy = m.panel.0[1] - m.flush.0[1];
    assert!(dx > 0.05 && dy > 0.05, "angled panel air gap must shift along 45° normal, got ({dx:.3}, {dy:.3})");

    // 2. Rotated angled-wall panel must NOT falsely cover a straight Left/Front wall reflection point.
    let (pcx, pcy) = panel.centre();
    assert!(covers_wall_reflection(room, &[panel], Wall::Left, 0.0, 0.0, pcy, 1.0).is_none());
    assert!(covers_wall_reflection(room, &[panel], Wall::Front, 0.0, pcx, 0.0, 1.0).is_none());

    // 3. GroupFields keeps `air_gap` enabled when two angled-wall panels are selected.
    let mut panel2 = RoomObject::sized(ObjectKind::Panel10, 1.15, 0.65, 0.60, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("panel2 on chamfer");
    panel2.air_gap = Some(0.10);
    let fields = GroupFields::of(room, &[panel, panel2]);
    assert!(fields.air_gap, "GroupFields must enable air_gap for panels mounted on angled walls");

    // 4. `shared_offset_held` moves rotated objects cleanly in BOTH rectangular and polygon rooms,
    //    even when unrotated `o.x < 0` near the left wall, and stops accurately at walls.
    let rect = RoomDims::new(4.5, 5.5, 2.6);
    let mut rot_near_left = RoomObject::sized(ObjectKind::Bookshelf, -0.45, 2.0, 1.20, 0.30);
    rot_near_left.angle_deg = 85.0;
    rot_near_left = rot_near_left.clamped(rect);
    assert!(rot_near_left.x < 0.0, "rotated narrow shelf near left wall has negative unrotated x");
    let (ox, oy) = shared_offset_held(rect, [(&rot_near_left, (false, false))], 0.50, 0.0);
    assert!((ox - 0.50).abs() < 1e-3 && oy.abs() < 1e-6, "must not freeze when moving rotated object away from wall");
    let (ox_wall, _) = shared_offset_held(rect, [(&rot_near_left, (false, false))], -1.0, 0.0);
    assert!(ox_wall.abs() < 0.02, "rotated object against left wall must stop instead of escaping rectangular room");

    // 5. Sloped ceiling: `clamped` and `Layout::object_top_z` use exact rotated `min_ceiling_in`, not unrotated rect.
    let low_slope = chamfer_room(5.0, 6.0, 1.8, [1.8, 0.0, 0.0, 0.0])
        .with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 2.8 })
        .normalized();
    let mut tall_rot = RoomObject::sized(ObjectKind::Bookshelf, 1.2, 2.5, 1.80, 0.30);
    tall_rot.angle_deg = 45.0;
    tall_rot.h = 2.6;
    let clamped = tall_rot.clamped(low_slope);
    let exact_ceil = clamped.min_ceiling_in(low_slope);
    assert!((clamped.h - exact_ceil).abs() < 1e-3, "clamped height should match exact rotated min_ceiling_in");
    let mut lay = Layout::preset(low_slope, LayoutPreset::Stereo);
    lay.objects.push(clamped);
    let unrotated_ceil =
        low_slope.min_ceiling_over_rect(clamped.x, clamped.y, clamped.x + clamped.w, clamped.y + clamped.d);
    assert!(
        exact_ceil < unrotated_ceil - 0.05,
        "rotated object under slanted ceiling must clamp to its lowest rotated corner ({exact_ceil:.3}), not unrotated rect ({unrotated_ceil:.3})"
    );
    assert!((lay.object_top_z(&clamped) - (exact_ceil - 0.05)).abs() < 1e-3);

    // 6. Thick air-gapped angled wall panel moves the reflection bounce point off the wall onto its front face.
    let mut lay_ref = Layout::preset(room, LayoutPreset::Stereo);
    lay_ref.speakers[0].pos.x = 1.15;
    lay_ref.speakers[0].pos.y = 1.50;
    lay_ref.seat.x = 2.50;
    lay_ref.seat.y = 3.00;
    let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis() && !s.bay).unwrap();
    let a_bare = analyze(&lay_ref);
    if let Some(r_bare) = a_bare
        .reflections
        .iter()
        .chain(&a_bare.end_reflections)
        .find(|r| chamfer_seg.contains_xy(r.wall_x, r.wall_y, 0.04))
    {
        let mut thick = RoomObject::sized(ObjectKind::Panel15, r_bare.wall_x, r_bare.wall_y, 1.20, 0.15)
            .snap_to_wall_segment(room, chamfer_seg)
            .expect("thick panel on chamfer");
        thick.air_gap = Some(0.15);
        lay_ref.objects.push(thick);
        let a_pan = analyze(&lay_ref);
        let r_pan = a_pan
            .reflections
            .iter()
            .chain(&a_pan.end_reflections)
            .find(|r| r.panel == Some(0))
            .expect("reflection should register as treated by angled panel 0");
        let off_wall = chamfer_seg.signed_dist(r_pan.x, r_pan.y);
        assert!(
            off_wall > 0.20,
            "reflection bounce off thick air-gapped angled panel should move off wall onto front face (got {off_wall:.3} m)"
        );
    }

    // 7. Resizing a rotated TV/soffit/bookshelf keeps it flush on its angled wall.
    for (kind, w, d, nw) in [
        (ObjectKind::Tv, 1.20, 0.08, 1.50),
        (ObjectKind::Bookshelf, 0.90, 0.30, 1.25),
        (ObjectKind::Soffit, 1.00, 0.35, 1.40),
    ] {
        let obj = RoomObject::sized(kind, 0.9, 0.9, w, d).snap_to_angled_wall(room, 1.5).unwrap();
        let wider = resized(room, &obj, Some(nw), None);
        assert!((wider.angle_deg - obj.angle_deg).abs() < 1e-6);
        let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis()).unwrap();
        let back_dist = chamfer_seg.signed_dist(wider.centre().0, wider.centre().1) - 0.5 * wider.d;
        assert!(back_dist.abs() < 0.02, "resized angled {kind:?} should stay flush on wall (back_dist={back_dist:.3})");
    }
}

#[test]
fn edge_cases_rotated_ceiling_panel_and_auto_place_obstacles() {
    use sph_core::ceiling_grid::GridOptions;
    use sph_core::treatment::{ceiling_panel_areas_obb, covers_ceiling_reflection};

    let room = chamfer_room(5.0, 6.0, 2.6, [1.8, 0.0, 0.0, 0.0]);

    // 1. Rotated ceiling panel: coverage, ceiling reflection bounce, free offset, OBB area, and grid reset respect angle.
    let mut cp = RoomObject::ceiling_panel(ObjectKind::Panel10, 2.2, 2.6, false);
    cp.w = 1.80;
    cp.d = 0.60;
    cp.angle_deg = 45.0;
    cp = cp.clamped(room);
    let (cx, cy) = cp.centre();
    let [_ax0, ay0, ax1, _ay1] = cp.obb_aabb();
    assert_eq!(
        covers_ceiling_reflection(room, &[cp], cx, cy),
        Some(0),
        "center of rotated ceiling panel must cover bounce"
    );
    assert_eq!(
        covers_ceiling_reflection(room, &[cp], ax1 - 0.05, ay0 + 0.05),
        None,
        "empty corner of rotated ceiling panel AABB must NOT cover ceiling bounce"
    );

    let mut lay_cp = Layout::preset(room, LayoutPreset::Stereo);
    lay_cp.objects.push(cp);
    assert_eq!(lay_cp.ceiling_panel_over(cx, cy), Some(0));
    assert_eq!(lay_cp.ceiling_panel_over(ax1 - 0.05, ay0 + 0.05), None);

    let off = lay_cp.ceiling_free_offset(&[cp], 0.05, None).expect("free offset for rotated ceiling panel");
    let shifted = RoomObject { x: cp.x + off.0, y: cp.y + off.1, ..cp };
    assert!(
        shifted.obb_corners().iter().all(|&[px, py]| cp.gap(px, py) > 0.0)
            && cp.obb_corners().iter().all(|&[px, py]| shifted.gap(px, py) > 0.0),
        "ceiling_free_offset must clear rotated OBB"
    );

    // Rotated ceiling panel flush against chamfer wall reports wall-covered edge area via OBB helper.
    let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis()).unwrap();
    let (mx, my) = (0.5 * (chamfer_seg.x0 + chamfer_seg.x1), 0.5 * (chamfer_seg.y0 + chamfer_seg.y1));
    let mut cp_flush = RoomObject::ceiling_panel(
        ObjectKind::Panel10,
        mx + chamfer_seg.normal[0] * 0.302,
        my + chamfer_seg.normal[1] * 0.302,
        false,
    );
    cp_flush.angle_deg = (chamfer_seg.y1 - chamfer_seg.y0).atan2(chamfer_seg.x1 - chamfer_seg.x0).to_degrees();
    cp_flush = cp_flush.clamped(room);
    let m_cp = mounting(room, &cp_flush);
    let (exposed, ceil_cov, wall_cov) = ceiling_panel_areas_obb(room, m_cp.flush.0, m_cp.flush.1, cp_flush.yaw_rad());
    assert!(exposed > 0.5 && ceil_cov > 0.5 && wall_cov > 0.01, "flush angled ceiling panel covers chamfer wall edge");

    // `arrange_ceiling_panels` resets rotated ceiling panels to 0° so the grid aligns cleanly.
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    let mut cp2 = RoomObject::ceiling_panel(ObjectKind::Panel10, 2.8, 3.2, false);
    cp2.angle_deg = 30.0;
    lay.objects = vec![cp, cp2];
    lay.arrange_ceiling_panels(
        &[0, 1],
        GridOptions { rows: 1, spacing_m: 0.10, long_side_along_length: false, centre: (2.5, 3.0) },
    )
    .expect("arrange_ceiling_panels");
    assert!(lay.objects.iter().all(|o| !o.is_rotated()), "arrange_ceiling_panels must reset angle_deg to 0°");

    // 2. Rotated bookshelf near the Right straight wall blocks Auto-place from hanging a wall panel through it.
    let mut lay_obs = Layout::preset(RoomDims::new(4.8, 5.8, 2.6), LayoutPreset::Stereo);
    let mut rot_shelf = RoomObject::sized(ObjectKind::Bookshelf, 3.6, 2.0, 1.80, 0.35);
    rot_shelf.angle_deg = 45.0;
    rot_shelf = rot_shelf.clamped(lay_obs.room);
    lay_obs.objects.push(rot_shelf);
    lay_obs.objects.push(RoomObject::sized(ObjectKind::Panel10, 2.0, 2.0, 0.60, 0.10));
    let placed =
        auto_place(&lay_obs, OptimizeWhat { seat: false, mains: false, subs: false }, true, &AtomicBool::new(false))
            .expect("auto_place");
    let placed_panel = placed.layout.objects[1];
    assert!(
        placed_panel.obb_corners().iter().all(|&[px, py]| rot_shelf.gap(px, py) > 1e-4),
        "Auto-place must not place a wall panel overlapping a rotated obstacle"
    );
}
