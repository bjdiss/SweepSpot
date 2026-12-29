//! Unit & integration tests for the interactive Wall Editor UI bridge, SVG paths,
//! 45° object rotation actions, 3D spatial mesh generation, and Setup Sheet SVG export.

use super::item_edits::apply_rotate_for_item;
use super::shape::{apply_shape_edit, shape_ui_state_for};
use super::tests::test_controller_pub;
use super::wall_editor_actions::apply_object_angle;
use super::wall_editor_paths::{
    build_wall_models, editable_polygon, polygon_shape_hint, room_floor_path, room_front_accent_path, room_grid_paths,
};
use super::{room_summary, PlannerSheetSource};
use crate::setup_sheet::model::build_setup_sheet;
use crate::setup_sheet::svg::render_blueprint_svg;
use sph_core::planner::{analyze, Layout, LayoutPreset, ObjectKind, RoomObject};
use sph_core::room::{Footprint, RoomDims, RoomPolygon, SlopeWall};

fn chamfer_room() -> RoomDims {
    let poly = RoomPolygon::chamfer_rect(5.0, 6.0, [1.0, 1.0, 0.0, 0.0]).unwrap();
    RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::Polygon(poly)).normalized()
}

#[test]
fn polygon_svg_paths_and_grid_clipping_generate_valid_commands() {
    let room = chamfer_room();
    let floor = room_floor_path(room);
    assert!(floor.starts_with("M ") && floor.ends_with(" Z"), "floor path: {floor}");
    let front = room_front_accent_path(room);
    assert!(front.starts_with("M "), "front accent path should mark top wall: {front}");

    let (minor_m, major_m) = room_grid_paths(room, false);
    assert!(minor_m.contains("M ") && minor_m.contains("L "));
    assert!(major_m.contains("M ") && major_m.contains("L "));

    let (minor_ft, major_ft) = room_grid_paths(room, true);
    assert!(minor_ft.contains("M ") && major_ft.contains("M "));
}

#[test]
fn wall_models_flag_45_degree_edges_and_outward_normals() {
    let room = chamfer_room();
    let poly = editable_polygon(room).expect("editable polygon");
    let (verts, edges) = build_wall_models(room, Some(0), Some(1));
    assert_eq!(verts.len(), poly.len());
    assert_eq!(edges.len(), poly.len());
    assert!(verts[0].selected);
    assert!(edges[1].selected);

    let angled_count = edges.iter().filter(|e| e.angled).count();
    assert_eq!(angled_count, 2, "two 45° cut corners should produce exactly 2 angled wall edges");

    // Outward normal at each edge midpoint should point outside the room polygon, and len_m matches edge_len.
    for (i, e) in edges.iter().enumerate() {
        assert!((e.len_m as f64 - poly.edge_len(i)).abs() < 1e-4);
        let probe_x = e.mx as f64 + e.nx as f64 * 0.10;
        let probe_y = e.my as f64 + e.ny as f64 * 0.10;
        assert!(
            !room.contains_xy(probe_x, probe_y),
            "outward normal ({:.2}, {:.2}) at midpoint ({:.2}, {:.2}) pointed inside room",
            e.nx,
            e.ny,
            e.mx,
            e.my
        );
    }

    // Outward corner bisector points strictly outside the polygon for both convex and reflex corners.
    let l_room = RoomDims::new(5.0, 6.0, 2.6)
        .with_footprint(Footprint::LShape {
            corner: sph_core::room::CutoutCorner::FrontLeft,
            cut_width: 1.8,
            cut_length: 2.2,
        })
        .to_polygon();
    let (l_verts, _) = build_wall_models(l_room, None, None);
    for v in &l_verts {
        let mag = (v.bx as f64).hypot(v.by as f64);
        assert!((mag - 1.0).abs() < 1e-4, "bisector must be unit length, got {mag}");
        let px = v.x as f64 + v.bx as f64 * 0.12;
        let py = v.y as f64 + v.by as f64 * 0.12;
        assert!(
            !l_room.contains_xy(px, py),
            "corner bisector ({:.2}, {:.2}) at ({:.2}, {:.2}) pointed inside polygon",
            v.bx,
            v.by,
            v.x,
            v.y
        );
    }

    let hint = polygon_shape_hint(room);
    assert!(hint.contains("6 walls") && hint.contains("2 angled"), "hint: {hint}");
}

#[test]
fn shape_edit_switches_to_custom_polygon_and_updates_summary() {
    let rect = RoomDims::new(4.8, 6.0, 2.6);
    let custom = apply_shape_edit(rect, 3, 0, "", "").expect("custom polygon");
    assert!(custom.is_polygon());
    let (kind, _, _, _, _) = shape_ui_state_for(custom, SlopeWall::Back);
    assert_eq!(kind, 3);
    assert!(room_summary(custom).starts_with("Custom (4-wall)"), "summary: {}", room_summary(custom));
}

#[test]
fn interior_wall_rotates_by_90_degrees_and_to_a_custom_angle() {
    let room = chamfer_room();
    let mut layout = Layout::preset(room, LayoutPreset::Stereo);
    layout.objects.push(RoomObject::sized(ObjectKind::Wall, 1.8, 3.0, 1.6, 0.15));
    let item_idx = 1 + layout.speakers.len();
    let mut ctrl = test_controller_pub(layout);

    // Rotate turns a wall by 90° from any angle, about its centre and with its size.
    let (centre, long) = (ctrl.layout.objects[0].centre(), 1.6);
    for (from, expected) in [(0.0, 90.0), (90.0, 0.0), (45.0, 135.0), (135.0, 45.0), (30.0, 120.0)] {
        apply_object_angle(&mut ctrl, item_idx, from);
        assert!(apply_rotate_for_item(&mut ctrl, item_idx));
        let (x, y) = ctrl.layout.objects[0].centre();
        assert!((x - centre.0).hypot(y - centre.1) < 1e-6);
        assert!((ctrl.layout.objects[0].w.max(ctrl.layout.objects[0].d) - long).abs() < 1e-6);
        let o = ctrl.layout.objects[0];
        let eff_deg = if o.is_rotated() {
            o.angle_deg
        } else if o.d > o.w {
            90.0
        } else {
            0.0
        };
        assert!((eff_deg - expected).abs() < 1e-6, "expected {expected}°, got {eff_deg}° (obj={o:?})");
    }

    // Arbitrary angle entry works and keeps all corners inside the polygon room.
    assert!(apply_object_angle(&mut ctrl, item_idx, 30.0));
    assert!((ctrl.layout.objects[0].angle_deg - 30.0).abs() < 1e-6);
    for [x, y] in ctrl.layout.objects[0].obb_corners() {
        assert!(room.contains_xy(x, y));
    }
}

#[test]
fn blueprint_svg_and_setup_sheet_render_polygon_room_with_45_degree_wall() {
    let room = chamfer_room();
    let mut layout = Layout::preset(room, LayoutPreset::Stereo);
    let mut wall = RoomObject::sized(ObjectKind::Wall, 1.8, 2.2, 1.4, 0.14);
    wall.angle_deg = 45.0;
    layout.objects.push(wall);
    let panel = RoomObject::sized(ObjectKind::Panel10, 0.65, 0.65, 0.6, 0.10);
    let panel = panel.snap_to_angled_wall(room, 0.40).unwrap_or(panel);
    layout.objects.push(panel);

    let analysis = analyze(&layout);
    let src = PlannerSheetSource {
        layout: layout.clone(),
        analysis: analysis.clone(),
        acoustics: None,
        compare_name: None,
        compare_layout: None,
        compare_ref_overall: None,
    };
    let sheet = build_setup_sheet(&src, None, None);
    assert!(sheet.room_arch_text.contains("Custom walls"), "arch: {}", sheet.room_arch_text);

    let svg = render_blueprint_svg(&layout, &analysis, None, &sheet, false);
    assert!(svg.contains(r#"<clipPath id="poly-floor-light">"#), "Light SVG should clip floor/grid to polygon");
    assert!(svg.contains("<polygon points="), "SVG should draw polygon walls");
    assert!(svg.contains("rotate(45.0"), "SVG should render rotated 45° interior wall");
    let svg_dark = render_blueprint_svg(&layout, &analysis, None, &sheet, true);
    assert!(svg_dark.contains(r#"<clipPath id="poly-floor-dark">"#), "Dark SVG should use unique clipPath ID");
}

#[test]
fn doors_windows_openings_tvs_and_furniture_work_on_angled_walls_in_2d_3d_and_cards() {
    use super::distance_locks::{apply_item_move_with_locks, DistanceLocks};
    use super::items::{build_items, object_item};
    use super::selection::{build_selected_cards, SelectionState};
    use super::spatial::{interior, items as spatial_items, mesh};
    use glam::vec2;
    use sph_core::openings::{angled_opening_mount, is_mounted_opening};
    use sph_core::planner::{Drapes, WindowSpec};
    use std::collections::HashMap;

    let poly = RoomPolygon::chamfer_rect(5.4, 6.2, [1.8, 1.8, 0.0, 0.0]).unwrap();
    let room = RoomDims::new(5.4, 6.2, 2.6).with_footprint(Footprint::Polygon(poly)).normalized();
    let mut layout = Layout::preset(room, LayoutPreset::Stereo);

    // 1. Place open door, draped window, wall opening, TV, ceiling–wall soffit, and bookshelf on angled walls.
    let mut door = RoomObject::sized(ObjectKind::Door, 0.85, 0.85, 0.90, 0.90)
        .snap_to_angled_wall(room, 1.5)
        .expect("door snap FL");
    door.open = true;
    let mut win = RoomObject::sized(ObjectKind::Window, 4.55, 0.85, 1.20, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("window snap FR");
    win.window = WindowSpec { double: true, drapes: Drapes::Heavy, drapes_closed: true, sill: 0.85 };
    let opening = RoomObject::sized(ObjectKind::Opening, 0.45, 1.35, 0.80, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("opening snap FL");
    let tv =
        RoomObject::sized(ObjectKind::Tv, 4.45, 0.95, 1.30, 0.08).snap_to_angled_wall(room, 1.5).expect("tv snap FR");
    let csoffit =
        RoomObject::ceiling_soffit(0.9, 0.9, 1.40, 0.42).snap_to_angled_wall(room, 1.5).expect("ceiling soffit snap");
    let shelf = RoomObject::sized(ObjectKind::Bookshelf, 4.5, 0.9, 0.90, 0.32)
        .snap_to_angled_wall(room, 1.5)
        .expect("bookshelf snap");

    layout.objects = vec![door, win, opening, tv, csoffit, shelf];
    assert!(is_mounted_opening(room, &layout.objects[0]));
    assert!(is_mounted_opening(room, &layout.objects[1]));
    assert!(is_mounted_opening(room, &layout.objects[2]));

    // 2. 2D PlannerItem fields expose `door_wall >= 0` and non-zero `rot_deg` for angled openings.
    let items = build_items(&layout, None);
    for obj_k in 0..3 {
        let it = &items[object_item(&layout, obj_k)];
        assert!(it.rot_deg.abs() > 1.0, "opening {obj_k} should have non-zero rot_deg");
        assert!(it.door_wall >= 0, "opening {obj_k} should have door_wall >= 0 for wall cutout");
    }

    // 3. Properties cards enable angle editing + wall snap for ALL of them and show active wall text.
    let analysis = analyze(&layout);
    for obj_k in 0..layout.objects.len() {
        let idx = object_item(&layout, obj_k);
        let cards =
            build_selected_cards(&layout, &analysis, &SelectionState::single(idx), false, false, &HashMap::new());
        let card = &cards[0];
        assert!(card.has_angle, "obj {obj_k} should expose angle controls in polygon room");
        assert!(card.can_snap_wall, "obj {obj_k} should expose Align flush to nearest angled wall");
        assert!(
            !card.detail.contains("Not against a wall"),
            "mounted angled opening {obj_k} should not warn 'Not against a wall': {}",
            card.detail
        );
    }

    // 4. Interactive drag snaps a straight window onto the 45° wall and back onto the straight back wall.
    let mut drag_layout = Layout::preset(room, LayoutPreset::Stereo);
    drag_layout.objects.push(RoomObject::sized(ObjectKind::Window, 2.0, 6.1, 1.20, 0.10));
    let win_idx = object_item(&drag_layout, 0);
    apply_item_move_with_locks(&mut drag_layout, win_idx, 0.90, 0.90, false, DistanceLocks::default());
    assert!(drag_layout.objects[0].is_rotated() && is_mounted_opening(room, &drag_layout.objects[0]));
    apply_item_move_with_locks(&mut drag_layout, win_idx, 2.70, 6.12, false, DistanceLocks::default());
    assert!(
        !drag_layout.objects[0].is_rotated() && is_mounted_opening(room, &drag_layout.objects[0]),
        "dragging angled window onto straight back wall should snap cleanly back to 0°"
    );

    // 5. 3D spatial mesh cuts real doorways on angled walls and builds finite geometry for all items.
    let proj = mesh::Projection::new(room, vec2(800.0, 500.0), mesh::Camera::default(), false);
    let mut m_bare = mesh::Mesh::new(room, proj);
    interior::shell(&mut m_bare, &[], false, None);
    let mut m_with = mesh::Mesh::new(room, proj);
    interior::shell(&mut m_with, &layout.objects, false, None);
    assert!(
        m_with.vertices.len() > m_bare.vertices.len(),
        "open angled door & wall opening should cut through-wall jambs in 3D shell"
    );
    spatial_items::populate(&mut m_with, &layout, &[object_item(&layout, 0), object_item(&layout, 1)]);
    assert!(m_with.vertices.iter().flatten().all(|v| v.is_finite()));
    assert!(angled_opening_mount(room, &layout.objects[0]).is_some());

    // 6. Angle edit action works on openings too (previously blocked by `if o.kind.is_opening()`).
    let mut ctrl = test_controller_pub(layout.clone());
    let door_idx = object_item(&ctrl.layout, 0);
    assert!(apply_object_angle(&mut ctrl, door_idx, 30.0));
    assert!((ctrl.layout.objects[0].angle_deg - 30.0).abs() < 1e-6);

    // 7. Clicking a reflection dot on a custom angled wall places and removes an angled 10 cm panel.
    let mut refl_layout = Layout::preset(room, LayoutPreset::Stereo);
    refl_layout.speakers[0].pos.x = 1.15;
    refl_layout.speakers[0].pos.y = 1.50;
    let refl_a = analyze(&refl_layout);
    let (_, markers, actions) = super::guides::build_guides_and_markers(&refl_layout, &refl_a, None, true, None);
    let chamfer_segs: Vec<_> = room.wall_segments().into_iter().filter(|s| !s.is_axis() && !s.bay).collect();
    if let Some((m, super::guides::MarkerAction::TogglePanel { wall, coord, panel, through, x, y, z, .. })) = markers
        .iter()
        .zip(&actions)
        .find(|(m, _)| chamfer_segs.iter().any(|s| s.contains_xy(f64::from(m.x), f64::from(m.y), 0.04)))
    {
        assert_eq!(m.kind, 0, "solid angled wall reflection dot must be clickable (kind 0)");
        super::item_ops::toggle_reflection_panel_in_layout(
            &mut refl_layout,
            *wall,
            *coord,
            (*panel, *through),
            *x,
            *y,
            *z,
        );
        assert_eq!(refl_layout.objects.len(), 1);
        assert!(
            refl_layout.objects[0].is_rotated() && sph_core::mounting::is_wall_mounted(room, &refl_layout.objects[0])
        );
        super::item_ops::toggle_reflection_panel_in_layout(&mut refl_layout, *wall, *coord, (None, None), *x, *y, *z);
        assert!(refl_layout.objects.is_empty(), "second click should remove angled wall panel");
    }
}

#[test]
fn edge_cases_marquee_resize_thickness_duplicate_rotate_guides_and_setup_sheet() {
    use super::distance_locks::{apply_item_move_with_locks, DistanceLocks};
    use super::group_actions::rotate_selected;
    use super::guides::build_guides_and_markers;
    use super::item_edits::apply_position_for_item;
    use super::item_ops::{apply_panel_thickness, duplicate_objects_in_layout};
    use super::items::{drag_place_for_drawn, object_item};
    use super::selection::SelectionState;
    use super::selection_actions::select_in_box;
    use super::tape_guides::append_tape_measure_guides;
    use sph_core::mounting::{angled_backing_segment, is_wall_mounted, mounting};
    use sph_core::units;

    let poly = RoomPolygon::chamfer_rect(5.4, 6.2, [2.0, 0.0, 0.0, 0.0]).unwrap();
    let room = RoomDims::new(5.4, 6.2, 2.6).with_footprint(Footprint::Polygon(poly)).normalized();
    let chamfer_seg = room.wall_segments().into_iter().find(|s| !s.is_axis()).unwrap();

    // 1. Marquee `select_in_box` uses exact rotated OBB (hits center, rejects empty AABB corner).
    let mut lay_m = Layout::preset(room, LayoutPreset::Stereo);
    let mut diag = RoomObject::sized(ObjectKind::Wall, 2.0, 3.0, 1.80, 0.14);
    diag.angle_deg = 45.0;
    lay_m.objects.push(diag);
    let diag_idx = object_item(&lay_m, 0);
    let [_ax0, ay0, ax1, _ay1] = diag.obb_aabb();
    let (dcx, dcy) = diag.centre();
    let mut ctrl_m = test_controller_pub(lay_m);
    select_in_box(&mut ctrl_m, ax1 - 0.12, ay0, ax1, ay0 + 0.12);
    assert!(!ctrl_m.selection.contains(diag_idx), "empty AABB corner must NOT marquee-select rotated object");
    select_in_box(&mut ctrl_m, dcx - 0.05, dcy - 0.05, dcx + 0.05, dcy + 0.05);
    assert!(ctrl_m.selection.contains(diag_idx), "center box must marquee-select rotated object");

    // 2. Single-item resize (`apply_position_for_item`), panel thickness switch (5/10/15 cm), and
    //    duplication all keep angled-wall panels flush on the chamfer wall.
    let mut lay_p = Layout::preset(room, LayoutPreset::Stereo);
    let mut panel = RoomObject::sized(ObjectKind::Panel10, 0.85, 0.85, 0.60, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("angled panel");
    panel.air_gap = Some(0.10);
    lay_p.objects.push(panel);
    let panel_idx = object_item(&lay_p, 0);
    let mut ctrl_p = test_controller_pub(lay_p);

    // Resize width via single card fields (leaving x, y unchanged).
    let (mx, my, ..) = super::main_frame(room);
    let x_str = units::field(ctrl_p.layout.objects[0].x - mx);
    let y_str = units::field(ctrl_p.layout.objects[0].y - my);
    let w_str = units::field(0.90);
    let d_str = units::field(0.10);
    assert!(apply_position_for_item(&mut ctrl_p, panel_idx, &x_str, &y_str, &w_str, &d_str));
    assert!(is_wall_mounted(room, &ctrl_p.layout.objects[0]), "resized angled panel must stay wall-mounted");
    assert!((ctrl_p.layout.objects[0].w - 0.90).abs() < 1e-3);

    // Switch thickness preset 10 -> 15 -> 5 cm: must stay flush on angled wall.
    assert!(apply_panel_thickness(&mut ctrl_p, panel_idx, 2)); // 15 cm
    assert!(is_wall_mounted(room, &ctrl_p.layout.objects[0]));
    assert!((ctrl_p.layout.objects[0].d - 0.15).abs() < 1e-3);
    assert!(apply_panel_thickness(&mut ctrl_p, panel_idx, 0)); // 5 cm
    assert!(is_wall_mounted(room, &ctrl_p.layout.objects[0]));
    assert!((ctrl_p.layout.objects[0].d - 0.05).abs() < 1e-3);

    // Duplicate single angled wall panel: copy stays mounted on the same angled wall.
    let src_p = ctrl_p.layout.objects[0];
    let added = duplicate_objects_in_layout(&mut ctrl_p.layout, &[src_p]);
    assert_eq!(added.len(), 1);
    let dup = ctrl_p.layout.objects[added[0]];
    assert!(is_wall_mounted(room, &dup), "duplicated angled panel must stay mounted on angled wall");
    assert!((dup.angle_deg - src_p.angle_deg).abs() < 1e-6);

    // 3. `apply_rotate_for_item` and `rotate_selected` rotate already-rotated items by +90° cleanly.
    let mut lay_r = Layout::preset(room, LayoutPreset::Stereo);
    let mut sofa = RoomObject::sized(ObjectKind::Sofa, 2.2, 3.2, 2.0, 0.90);
    sofa.angle_deg = 30.0;
    let mut shelf = RoomObject::sized(ObjectKind::Bookshelf, 3.5, 2.2, 1.0, 0.35);
    shelf.angle_deg = -45.0;
    lay_r.objects = vec![sofa, shelf];
    let s0 = object_item(&lay_r, 0);
    let s1 = object_item(&lay_r, 1);
    let mut ctrl_r = test_controller_pub(lay_r);
    assert!(apply_rotate_for_item(&mut ctrl_r, s0));
    assert!((ctrl_r.layout.objects[0].angle_deg - 120.0).abs() < 1e-6);
    assert!((ctrl_r.layout.objects[0].w - 2.0).abs() < 1e-6 && (ctrl_r.layout.objects[0].d - 0.90).abs() < 1e-6);

    ctrl_r.selection = SelectionState::single(s0);
    ctrl_r.selection.toggle_item(s1);
    assert!(rotate_selected(&mut ctrl_r));
    assert!((ctrl_r.layout.objects[0].angle_deg - (-150.0)).abs() < 1e-6);
    assert!((ctrl_r.layout.objects[1].angle_deg - 45.0).abs() < 1e-6);

    // 4. Guides anchor inside the polygon room for rotated objects; Tape-Measure Mode and Setup
    //    Sheet emit angled-wall placement text and dimension lines (not "Freestanding").
    let mut lay_g = Layout::preset(room, LayoutPreset::Stereo);
    let mut p_ang = RoomObject::sized(ObjectKind::Panel10, 0.95, 0.95, 0.60, 0.10)
        .snap_to_angled_wall(room, 1.5)
        .expect("panel on chamfer");
    p_ang.air_gap = Some(0.10);
    lay_g.objects.push(p_ang);
    let p_idx = object_item(&lay_g, 0);
    let a_g = analyze(&lay_g);
    let (guides, _, _) = build_guides_and_markers(&lay_g, &a_g, Some(p_idx), false, None);
    let (pcx, pcy) = p_ang.centre();
    assert!(
        guides.iter().any(|g| (f64::from(g.x1) - pcx).hypot(f64::from(g.y1) - pcy) < 0.02
            || (f64::from(g.x2) - pcx).hypot(f64::from(g.y2) - pcy) < 0.02),
        "selected rotated object guides must anchor at its true centre inside the room"
    );

    let mut tape_guides = Vec::new();
    append_tape_measure_guides(&lay_g, None, &mut tape_guides);
    assert!(
        tape_guides.iter().any(|g| {
            let p1_on = chamfer_seg.dist_xy(f64::from(g.x1), f64::from(g.y1)) < 0.02;
            let p2_on = chamfer_seg.dist_xy(f64::from(g.x2), f64::from(g.y2)) < 0.02;
            p1_on && p2_on
        }),
        "Tape-Measure Mode must emit an along-wall dimension guide for angled-wall panels"
    );

    let src = PlannerSheetSource {
        layout: lay_g.clone(),
        analysis: a_g.clone(),
        acoustics: None,
        compare_name: None,
        compare_layout: None,
        compare_ref_overall: None,
    };
    let sheet = build_setup_sheet(&src, None, None);
    assert_eq!(sheet.treatments.len(), 1);
    assert!(
        sheet.treatments[0].location_text.contains("Angled wall"),
        "Setup Sheet treatment placement must report Angled wall, got: {}",
        sheet.treatments[0].location_text
    );
    let svg = render_blueprint_svg(&lay_g, &a_g, None, &sheet, false);
    assert!(svg.contains("rotate(-45.00"), "Setup Sheet SVG should render rotated angled-wall panel");

    // 5. Dragging an air-gapped panel off an angled wall slides smoothly past gap and detaches cleanly.
    let mut lay_d = lay_g.clone();
    let m0 = mounting(room, &lay_d.objects[0]);
    let drawn_c = (0.5 * (m0.panel.0[0] + m0.panel.1[0]), 0.5 * (m0.panel.0[1] + m0.panel.1[1]));
    let [nx, ny] = angled_backing_segment(room, &lay_d.objects[0]).unwrap().normal;
    // Gently pull 2.5 cm past drawn position: stays mounted at exact offset without snapping back to 0.
    let gentle_drawn = (drawn_c.0 + nx * 0.025, drawn_c.1 + ny * 0.025);
    let gentle_fp = drag_place_for_drawn(&lay_d, p_idx, gentle_drawn.0, gentle_drawn.1);
    apply_item_move_with_locks(&mut lay_d, p_idx, gentle_fp.0, gentle_fp.1, false, DistanceLocks::default());
    assert!(is_wall_mounted(room, &lay_d.objects[0]), "gentle pull within WALL_FLUSH_M keeps panel wall-mounted");
    let m_gentle = mounting(room, &lay_d.objects[0]);
    let drawn_after_gentle =
        (0.5 * (m_gentle.panel.0[0] + m_gentle.panel.1[0]), 0.5 * (m_gentle.panel.0[1] + m_gentle.panel.1[1]));
    assert!(
        (drawn_after_gentle.0 - gentle_drawn.0).hypot(drawn_after_gentle.1 - gentle_drawn.1) < 0.01,
        "gentle pull should track smoothly instead of jumping back to wall"
    );
    // Pull 8 cm past drawn position (> WALL_FLUSH_M = 5 cm): detaches cleanly to freestanding.
    let far_drawn = (drawn_c.0 + nx * 0.08, drawn_c.1 + ny * 0.08);
    let far_fp = drag_place_for_drawn(&lay_d, p_idx, far_drawn.0, far_drawn.1);
    apply_item_move_with_locks(&mut lay_d, p_idx, far_fp.0, far_fp.1, false, DistanceLocks::default());
    assert!(!is_wall_mounted(room, &lay_d.objects[0]), "pulling past gap + WALL_FLUSH_M must detach cleanly");
}

#[test]
fn quick_corner_cut_poly_preserves_origin_shift_on_splayed_room() {
    let splayed = RoomPolygon::splayed_rect(5.0, 6.0, 0.6).unwrap();
    let room = RoomDims::new(5.0, 6.0, 2.6).with_footprint(Footprint::Polygon(splayed)).normalized();
    let cut = super::wall_editor_actions::quick_corner_cut_poly(room, sph_core::room::CutoutCorner::FrontLeft, 0.9)
        .expect("cut corner polygon");
    let (next_room, dx, dy) = room.with_polygon_shifted(cut).expect("shifted room");
    assert!(next_room.is_polygon());
    assert!(next_room.floor_polygon().len() > splayed.len());
    assert!(dx.is_finite() && dy.is_finite());
}
