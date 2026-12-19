use super::*;
use glam::vec3;

fn projection(room: RoomDims, side: bool) -> Projection {
    Projection::new(room, vec2(850., 460.), Camera { zoom: 1.55, pan: vec2(50., -31.), ..Default::default() }, side)
}

#[test]
fn screen_drag_round_trips_in_floor_and_side_views() {
    let room = RoomDims::new(4.5, 6., 2.6);
    let at = vec3(2., 3., 1.);
    let movement = vec2(42., -30.);
    for side in [true, false] {
        let p = projection(room, side);
        let delta = p.delta(movement, false);
        let actual = p.screen(at + delta) - p.screen(at);
        assert!(actual.truncate().distance(movement) < 0.001);
        assert_eq!(if side { delta.x } else { delta.z }, 0.);
        if !side {
            let up = p.delta(movement, true);
            assert_eq!(up.truncate(), Vec2::ZERO);
            assert!((p.screen(at + up).y - p.screen(at).y - movement.y).abs() < 0.001);
        }
    }
}

#[test]
fn picking_uses_frontmost_surface_and_ignores_path_overlay() {
    let room = RoomDims::new(4.5, 6., 2.6);
    let p = projection(room, true);
    let mut m = Mesh::new(room, p);
    for (x, id) in [(0.8, 2), (2., 1)] {
        m.item = Some(id);
        m.block_mat(mesh::Block::aligned(vec3(x, 2., 0.), vec3(x + 0.4, 3., 1.)), Vec3::ONE, mesh::MAT_FLAT);
    }
    let at = vec3(0.7, 2.4, 0.3);
    m.item = None;
    m.dot(at, 8., Vec3::X);
    assert_eq!(m.pick(p.screen(at).truncate()), Some(2));
    assert_eq!(m.pick(p.screen(at + Vec3::Z).truncate()), None);
}

#[test]
fn irregular_rooms_keep_cutouts_out_of_the_floor_mesh() {
    for footprint in [
        Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2., cut_length: 1. },
        Footprint::UShape { side: SlopeWall::Back, notch_width: 2., notch_depth: 1., notch_offset: 0.3 },
    ] {
        let room = RoomDims { footprint, ..RoomDims::double_gable(5., 6., 2.2, 3.8, 1.3) };
        let mut m = Mesh::new(room, projection(room, false));
        interior::shell(&mut m, &[], false, None);
        assert!(m.vertices.iter().flatten().all(|v| v.is_finite()));
        let mut area = 0.;
        for tri in m.vertices.as_chunks::<3>().0.iter().filter(|tri| tri[0][8] == 1.) {
            let [a, b, c] = [0, 1, 2].map(|i| vec2(tri[i][0], tri[i][1]));
            let mid = (a + b + c) / 3.;
            assert!(room.contains_xy(mid.x as f64, mid.y as f64));
            area += (b - a).perp_dot(c - a).abs() * 0.5;
        }
        assert!((area - 28.).abs() < 0.001);
    }
}

#[test]
fn reflection_layers_match_the_selected_speaker_and_inspector() {
    let layout = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
    let a =
        acoustics::simulate(&layout, &SimOptions { rays: 64, ..Default::default() }, &AtomicBool::new(false)).unwrap();
    for kind in [1, 2, 3] {
        let r = reflection(&layout, &a, Some(2), kind, -1).unwrap();
        assert_eq!(r.speaker, 1);
        assert_eq!(layer(&layout, r.surface), kind);
    }
    for (row, r) in ranked(&a).into_iter().take(5).enumerate() {
        assert_eq!(reflection(&layout, &a, None, layer(&layout, r.surface), row as i32), Some(r));
    }
}

#[test]
fn the_ceiling_layer_shows_the_reflection_off_a_ceiling_panel() {
    let mut layout = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
    let sim = |l: &Layout| {
        acoustics::simulate(l, &SimOptions { rays: 64, ..Default::default() }, &AtomicBool::new(false)).unwrap()
    };
    let bare = sim(&layout);
    let off_ceiling = reflection(&layout, &bare, Some(1), 1, -1).unwrap().clone();
    assert_eq!(off_ceiling.surface, Surface::Ceiling);

    // A panel under each speaker's ceiling reflection point: the ray now ends on the panel's
    // underside, is weaker, and is still the ceiling layer's ray for that speaker.
    let marks = sph_core::planner::analyze(&layout).ceiling_reflections;
    assert!(!marks.is_empty());
    for r in &marks {
        let panel = layout.ceiling_panel_for(r);
        layout.objects.push(panel);
    }
    let a = sim(&layout);
    for selected in [1, 2] {
        let r = reflection(&layout, &a, Some(selected), 1, -1).unwrap();
        assert_eq!(r.speaker + 1, selected);
        assert!(matches!(r.surface, Surface::Object { index, .. } if layout.objects[index].is_ceiling_panel()));
        assert_eq!(layer(&layout, r.surface), 1);
        assert!(r.level_db[4] < off_ceiling.level_db[4] - 6.0);
        assert!(r.point.z < layout.room.height - 0.05);
    }
    // Nothing of the ceiling panels is left in the furniture layer.
    assert!(a.speakers.iter().flat_map(|s| &s.reflections).all(|r| {
        layer(&layout, r.surface) != 5
            || !matches!(r.surface, Surface::Object { index, .. } if layout.objects[index].is_ceiling_panel())
    }));

    // Switched off, the panels are out of the way and the ray is the one off the ceiling again.
    for o in &mut layout.objects {
        o.disabled = true;
    }
    let off = sim(&layout);
    assert_eq!(reflection(&layout, &off, Some(1), 1, -1).unwrap().surface, Surface::Ceiling);
}

fn item_z_span(layout: &Layout, side: bool, item: usize) -> (f32, f32) {
    let mut m = Mesh::new(layout.room, projection(layout.room, side));
    interior::populate(&mut m, layout, &[]);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (tri, id) in m.vertices.as_chunks::<3>().0.iter().zip(m.item_ids()) {
        if *id == Some(item) && tri[0][8] != 3. && tri[0][8] != 4. {
            for v in tri {
                lo = lo.min(v[2]);
                hi = hi.max(v[2]);
            }
        }
    }
    (lo, hi)
}

#[test]
fn vertical_moves_keep_speaker_and_sofa_sizes_fixed_in_side_view() {
    let room = RoomDims::new(4.5, 6., 2.6);
    let mut layout = Layout::preset(room, LayoutPreset::StereoSub);
    layout.speakers[1].kind = sph_core::planner::SpeakerKind::Tower;

    let (stand_lo0, stand_hi0) = item_z_span(&layout, true, 1);
    let (tower_lo0, tower_hi0) = item_z_span(&layout, true, 2);
    let (sub_lo0, sub_hi0) = item_z_span(&layout, true, 3);
    let (seat_lo0, seat_hi0) = item_z_span(&layout, true, 0);

    layout.speakers[0].pos.z += 0.55;
    layout.speakers[1].pos.z += 0.45;
    layout.speakers[2].pos.z += 0.60;
    layout.seat.z += 0.50;

    let (stand_lo1, stand_hi1) = item_z_span(&layout, true, 1);
    let (tower_lo1, tower_hi1) = item_z_span(&layout, true, 2);
    let (sub_lo1, sub_hi1) = item_z_span(&layout, true, 3);
    let (seat_lo1, seat_hi1) = item_z_span(&layout, true, 0);

    assert!(((stand_hi1 - stand_lo1) - (stand_hi0 - stand_lo0)).abs() < 1e-4);
    assert!((stand_lo1 - stand_lo0 - 0.55).abs() < 1e-4);
    assert!(((tower_hi1 - tower_lo1) - (tower_hi0 - tower_lo0)).abs() < 1e-4);
    assert!((tower_lo1 - tower_lo0 - 0.45).abs() < 1e-4);
    assert!(((sub_hi1 - sub_lo1) - (sub_hi0 - sub_lo0)).abs() < 1e-4);
    assert!((sub_lo1 - sub_lo0 - 0.60).abs() < 1e-4);
    assert!(((seat_hi1 - seat_lo1) - (seat_hi0 - seat_lo0)).abs() < 1e-4);
    assert!((seat_lo1 - seat_lo0).abs() < 1e-4);
}

#[test]
fn side_slice_mesh_tracks_sloped_ceiling_and_cutouts() {
    let shaped = RoomDims {
        footprint: Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2., cut_length: 2. },
        ..RoomDims::double_gable(5., 6., 2.0, 3.4, 1.5)
    };
    let mut m = Mesh::new(shaped, projection(shaped, true));
    let x_slice = 3.5; // inside front wing (y <= 4), outside BackRight cutout (y > 4)
    interior::shell(&mut m, &[], false, Some(x_slice));
    let slice_tris: Vec<_> = m.vertices.as_chunks::<3>().0.iter().filter(|tri| tri[0][8] == 6.).collect();
    assert!(!slice_tris.is_empty());
    let (mut max_y, mut max_z) = (0.0_f32, 0.0_f32);
    for tri in slice_tris {
        for v in tri {
            assert!(v.iter().all(|x| x.is_finite()));
            max_y = max_y.max(v[1]);
            max_z = max_z.max(v[2]);
            assert!(v[1] <= 4.001, "slice must stay out of BackRight cutout: y={}", v[1]);
        }
    }
    assert!((max_y - 4.0).abs() < 0.01);
    let expected_peak = shaped.ceiling_height_at(x_slice, 2.0) as f32;
    assert!((max_z - expected_peak).abs() < 0.02, "max_z={max_z} vs expected={expected_peak}");
}

#[test]
fn cutting_planes_clip_to_irregular_room_and_do_not_block_picking() {
    let shaped = RoomDims {
        footprint: Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2., cut_length: 2. },
        ..RoomDims::slanted(5., 6., 1.8, 3.0, SlopeWall::Left)
    };
    let p = projection(shaped, false);
    let mut m = Mesh::new(shaped, p);
    m.item = Some(1);
    m.block_mat(mesh::Block::aligned(vec3(1.5, 2.0, 0.0), vec3(2.1, 2.6, 1.2)), Vec3::ONE, mesh::MAT_FLAT);
    m.item = None;

    let z_slice = 2.1; // above the low left-wall ceiling (1.8 m), so horizontal slice must clip on the left!
    let x_slice = 3.5; // inside front wing (y <= 4), outside BackRight cutout (y > 4)
    interior::cutting_planes(&mut m, false, Some(z_slice), Some(x_slice));

    assert!(!m.slices.is_empty());
    let horiz_tris: Vec<_> = m.slices.as_chunks::<3>().0.iter().filter(|t| t[0][8] == 7.).collect();
    let vert_tris: Vec<_> = m.slices.as_chunks::<3>().0.iter().filter(|t| t[0][8] == 8.).collect();
    let seam_tris: Vec<_> = m.slices.as_chunks::<3>().0.iter().filter(|t| t[0][8] == 9.).collect();
    assert!(!horiz_tris.is_empty(), "expected clipped horizontal cutting plane triangles");
    assert!(!vert_tris.is_empty(), "expected clipped vertical cutting plane triangles");
    assert!(!seam_tris.is_empty(), "expected border and intersection seam strokes");

    for tri in horiz_tris {
        for v in tri {
            assert!(v.iter().all(|x| x.is_finite()));
            assert!((v[2] - z_slice as f32).abs() < 1e-4);
            let ceil = shaped.ceiling_height_at(v[0] as f64, v[1] as f64) as f32;
            assert!(ceil + 0.02 >= v[2], "horizontal slice leaked above sloped ceiling: z={} > ceil={ceil}", v[2]);
        }
    }
    for tri in vert_tris {
        for v in tri {
            assert!(v.iter().all(|x| x.is_finite()));
            assert!((v[0] - x_slice as f32).abs() < 1e-4);
            assert!(v[1] <= 4.001, "vertical slice leaked into BackRight cutout: y={}", v[1]);
        }
    }

    // Cutting planes live in m.slices so picking still hits items underneath.
    let target = p.screen(vec3(1.8, 2.3, 1.0)).truncate();
    assert_eq!(m.pick(target), Some(1));
}

#[test]
fn wgpu_pipelines_and_shaders_compile_for_slices_and_3d_waves() {
    use slint::wgpu_30::wgpu::*;
    let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
    let adapter = pollster_block(instance.request_adapter(&RequestAdapterOptions {
        power_preference: PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: None,
        ..Default::default()
    }))
    .or_else(|_| {
        pollster_block(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::LowPower,
            force_fallback_adapter: true,
            compatible_surface: None,
            ..Default::default()
        }))
    });
    let Ok(adapter) = adapter else {
        return; // No GPU or fallback adapter available in headless CI.
    };
    let Ok((device, queue)) = pollster_block(adapter.request_device(&DeviceDescriptor::default())) else {
        return;
    };

    let room = RoomDims::new(4.5, 6.0, 2.6);
    let layout = Layout::preset(room, LayoutPreset::StereoSub);
    let mut mesh = Mesh::new(room, projection(room, false));
    interior::shell(&mut mesh, &layout.objects, false, None);
    interior::populate(&mut mesh, &layout, &[]);
    interior::cutting_planes(&mut mesh, false, Some(1.0), Some(2.25));

    let vol = sph_core::planner::wave_volume(&layout, 95.0, 3.0, &AtomicBool::new(false)).unwrap();
    let vol_data = wave_vol::VolumeData {
        id: 1,
        dims: (vol.nx as u32, vol.ny as u32, vol.nz as u32),
        rgba8: std::sync::Arc::new(vol.pack_rgba8()),
        peak_phase: vol.peak_phase,
    };

    let mut renderer = gpu::Renderer::new(&device);
    let empty = Image::default();
    let img1 = renderer.draw(
        &device,
        &queue,
        gpu::DrawInput {
            mesh: &mesh,
            horiz_map: &empty,
            vert_map: &empty,
            surface_map_mode: 0.0,
            volume: None,
            dark: false,
            dpi: 1.0,
        },
    );
    assert!(img1.size().width > 0 && img1.size().height > 0);

    mesh.slices.clear();
    let img2 = renderer.draw(
        &device,
        &queue,
        gpu::DrawInput {
            mesh: &mesh,
            horiz_map: &empty,
            vert_map: &empty,
            surface_map_mode: 0.0,
            volume: Some((&vol_data, vol_data.peak_phase)),
            dark: true,
            dpi: 1.0,
        },
    );
    assert!(img2.size().width > 0 && img2.size().height > 0);
}

#[test]
fn bay_window_and_openings_build_clean_3d_and_side_meshes() {
    use sph_core::planner::{Drapes, ObjectKind, RoomObject, WindowSpec};
    use sph_core::room::{Bay, SlopeWall};

    let bay = Bay {
        glass: WindowSpec { double: true, drapes: Drapes::Heavy, drapes_closed: false, sill: 0.4 },
        ..Bay::new(SlopeWall::Back)
    };
    let room = RoomDims::slanted(4.5, 6.6, 2.4, 3.2, SlopeWall::Back).with_bay(Some(bay)).normalized();
    let mut layout = Layout::preset(room, LayoutPreset::Stereo);
    let mut door = RoomObject::new(ObjectKind::Door, 0.45, 3.0);
    door.open = true;
    door.side_wall = true;
    let mut win = layout.new_object(ObjectKind::Window);
    win.window = WindowSpec { double: true, drapes: Drapes::Light, drapes_closed: true, sill: 0.8 };
    layout.objects.push(door);
    layout.objects.push(win);
    layout.clamp_into_room();

    for side in [false, true] {
        let mut mesh = Mesh::new(room, projection(room, side));
        interior::shell(&mut mesh, &layout.objects, false, side.then_some(layout.seat.x));
        interior::populate(&mut mesh, &layout, &[layout.speakers.len() + 1]);
        if !side {
            interior::cutting_planes(&mut mesh, false, Some(1.0), Some(layout.seat.x));
        }
        assert!(!mesh.vertices.is_empty());
        if !side {
            assert!(!mesh.slices.is_empty());
        }
    }
    // An open door must cut a real opening in the facing wall (no MAT_WALL vertices inside z < 2m at the doorway).
    let mut open_only = Mesh::new(room, projection(room, false));
    interior::shell(&mut open_only, &layout.objects, false, None);
    let wall_hits_in_doorway = open_only.vertices.as_chunks::<3>().0.iter().any(|tri| {
        tri[0][8] == mesh::MAT_WALL
            && tri.iter().all(|v| v[0].abs() < 0.05 && v[1] > 2.65 && v[1] < 3.35 && v[2] < 1.95)
    });
    assert!(!wall_hits_in_doorway, "open door should leave an actual opening in the 3D wall");
    // Closed drapes on a window must emit two distinct pleated drape panels (MAT_DRAPE).
    let mut pop_only = Mesh::new(room, projection(room, false));
    interior::populate(&mut pop_only, &layout, &[]);
    let drape_tris = pop_only.vertices.as_chunks::<3>().0.iter().filter(|tri| tri[0][8] == mesh::MAT_DRAPE).count();
    assert!(drape_tris >= 4, "expected twin pleated drapes (left + right panels), got {drape_tris} triangles");
    assert_eq!(layer(&layout, Surface::Bay), 3);
}

#[test]
fn multi_notch_and_multi_bay_build_clean_3d_and_side_meshes() {
    use sph_core::planner::{Drapes, WindowSpec};
    use sph_core::room::{Bay, SlopeWall, WallNotch};

    let back_bay = Bay {
        glass: WindowSpec { double: true, drapes: Drapes::Heavy, drapes_closed: true, sill: 0.4 },
        ..Bay::new(SlopeWall::Back)
    };
    let right_bay = Bay {
        offset: -0.4,
        glass: WindowSpec { double: false, drapes: Drapes::Light, drapes_closed: false, sill: 0.5 },
        ..Bay::new(SlopeWall::Right)
    };
    let mut room = RoomDims::new(6.0, 6.0, 2.6);
    room.length += back_bay.depth;
    room = room.with_bay_on(SlopeWall::Back, Some(back_bay));
    room.width += right_bay.depth;
    room = room
        .with_bay_on(SlopeWall::Right, Some(right_bay))
        .with_notch_on(SlopeWall::Front, Some(WallNotch { width: 1.2, depth: 0.8, offset: 0.5 }))
        .with_notch_on(SlopeWall::Left, Some(WallNotch { width: 1.2, depth: 0.8, offset: -0.4 }))
        .normalized();
    assert!(room.is_valid());
    let layout = Layout::preset(room, LayoutPreset::Stereo);
    for side in [false, true] {
        let mut mesh = Mesh::new(room, projection(room, side));
        interior::shell(&mut mesh, &layout.objects, false, side.then_some(layout.seat.x));
        interior::populate(&mut mesh, &layout, &[]);
        assert!(!mesh.vertices.is_empty());
        assert!(mesh.vertices.iter().all(|v| v.iter().all(|c| c.is_finite())));
    }
}

#[test]
fn wgsl_shaders_pass_strict_naga_uniformity_validation() {
    use slint::wgpu_30::wgpu::naga::front::wgsl;
    use slint::wgpu_30::wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

    for (name, src) in [("room.wgsl", include_str!("room.wgsl")), ("volume.wgsl", include_str!("volume.wgsl"))] {
        let module = wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name} parse error:\n{}", e.emit_to_string(src)));
        let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
        validator.validate(&module).unwrap_or_else(|e| panic!("{name} validation error:\n{}", e.emit_to_string(src)));
    }
}

#[test]
fn bay_header_follows_gable_peak_and_bay_walls_stay_flat() {
    use sph_core::room::{Bay, RidgeAxis, SlopeWall};

    // Front bay faces the default 3D camera (n = +Y, n·toward > 0).
    let mut room = RoomDims::gable(5.0, 6.0, 2.2, 3.4, RidgeAxis::FrontToBack);
    room.length += 0.6;
    room = room.with_bay_on(SlopeWall::Front, Some(Bay::new(SlopeWall::Front))).normalized();
    let mut mesh = Mesh::new(room, projection(room, false));
    interior::shell(&mut mesh, &[], false, None);
    let bay_h = room.bay_headers()[0].1 as f32;
    // Header at y = 0.6 must emit triangles rising to the gable peak (3.4 m), well above bay_h.
    let has_header_above_bay = mesh.vertices.as_chunks::<3>().0.iter().any(|tri| {
        tri[0][8] == mesh::MAT_WALL
            && tri.iter().all(|v| (v[1] - 0.6).abs() < 0.05)
            && tri.iter().any(|v| v[2] > bay_h + 0.25)
    });
    assert!(has_header_above_bay, "gable bay header should rise above bay_h={bay_h}");
    // Bay side/front walls (y < 0.55) must never spike above bay_h.
    let bay_wall_max_z = mesh
        .vertices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|tri| tri[0][8] == mesh::MAT_WALL && tri.iter().any(|v| v[1] < 0.55))
        .flat_map(|tri| tri.iter().map(|v| v[2]))
        .fold(0.0_f32, f32::max);
    assert!(bay_wall_max_z <= bay_h + 0.02, "bay wall spiked to {bay_wall_max_z} > {bay_h}");
}

#[test]
fn spatial_3d_sub_is_wall_aligned_and_mains_follow_toe() {
    let room = RoomDims::new(4.5, 6.0, 2.6);
    let mut layout = Layout::preset(room, LayoutPreset::StereoSub);
    layout.speakers[2].pos = Point3::new(0.6, 0.5, 0.3); // front-left corner → axis-aligned

    let mut mesh = Mesh::new(room, projection(room, false));
    interior::populate(&mut mesh, &layout, &[]);

    // Subwoofer cabinet vertices (item == 3, MAT_CABINET == 1) must have exact width/depth span
    // equal to SUB_SIZE_M (0.40 m), NOT sqrt(2) * 0.40 m from diagonal rotation toward the seat.
    let (mut min_x, mut max_x, mut min_y, mut max_y) =
        (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for (tri, id) in mesh.vertices.as_chunks::<3>().0.iter().zip(mesh.item_ids()) {
        if *id == Some(3) && tri[0][8] == mesh::MAT_CABINET {
            for v in tri {
                min_x = min_x.min(v[0]);
                max_x = max_x.max(v[0]);
                min_y = min_y.min(v[1]);
                max_y = max_y.max(v[1]);
            }
        }
    }
    let expected = sph_core::planner::SUB_SIZE_M as f32;
    assert!(((max_x - min_x) - expected).abs() < 1e-3, "sub x span={}", max_x - min_x);
    assert!(((max_y - min_y) - expected).abs() < 1e-3, "sub y span={}", max_y - min_y);

    // Main speaker at 0° straight vs 30° toe-in changes its 3D cabinet X-extent.
    let main_x_span = |toe: f64| {
        let mut l = layout.clone();
        l.speakers[0].toe_deg = Some(toe);
        let mut m = Mesh::new(room, projection(room, false));
        interior::populate(&mut m, &l, &[]);
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for (tri, id) in m.vertices.as_chunks::<3>().0.iter().zip(m.item_ids()) {
            if *id == Some(1) && tri[0][8] == mesh::MAT_CABINET {
                for v in tri {
                    lo = lo.min(v[0]);
                    hi = hi.max(v[0]);
                }
            }
        }
        hi - lo
    };
    let span_0 = main_x_span(0.0);
    let span_30 = main_x_span(30.0);
    assert!((span_0 - sph_core::planner::MAIN_WIDTH_M as f32).abs() < 1e-3, "span_0={span_0}");
    assert!(span_30 > span_0 + 0.08, "30° toe should widen X footprint: span_0={span_0}, span_30={span_30}");
}

fn pollster_block<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
    fn clone(_: *const ()) -> RawWaker {
        RawWaker::new(std::ptr::null(), &VTABLE)
    }
    fn noop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

#[test]
fn a_ceiling_panel_is_drawn_where_it_hangs() {
    let mut layout = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
    layout.objects = vec![RoomObject::ceiling_panel(ObjectKind::Panel10, 2.25, 3.0, true)];
    let item = object_item(&layout, 0);
    // Flush: from 10 cm under the ceiling up to it, in the 3D view and the Side view.
    for side in [false, true] {
        let (lo, hi) = item_z_span(&layout, side, item);
        assert!((lo - 2.5).abs() < 1e-4 && (hi - 2.6).abs() < 1e-4, "{lo} {hi}");
    }
    // Lowered by its air gap.
    layout.objects[0].air_gap = Some(0.2);
    for side in [false, true] {
        let (lo, hi) = item_z_span(&layout, side, item);
        assert!((lo - 2.3).abs() < 1e-4 && (hi - 2.4).abs() < 1e-4, "{lo} {hi}");
    }
    // Under a slanted ceiling it lies flat under the lowest point over it.
    layout.room = RoomDims::slanted(4.5, 6., 2.2, 3.0, sph_core::room::SlopeWall::Back);
    layout.objects[0].air_gap = None;
    let top = layout.room.min_ceiling_over_rect(1.95, 2.4, 2.55, 3.6) as f32;
    let (lo, hi) = item_z_span(&layout, true, item);
    assert!((hi - top).abs() < 1e-4 && (lo - (top - 0.10)).abs() < 1e-4, "{lo} {hi} {top}");
}

#[test]
fn a_panel_with_an_air_gap_is_drawn_off_its_wall() {
    let mut layout = Layout::preset(RoomDims::new(4.5, 6., 2.6), LayoutPreset::Stereo);
    layout.objects = vec![RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60)];
    let item = object_item(&layout, 0);
    // Lowest and highest x of the panel's own faces, in the 3D view and the Side view.
    let x_span = |layout: &Layout, side: bool| {
        let mut m = Mesh::new(layout.room, projection(layout.room, side));
        interior::populate(&mut m, layout, &[]);
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for (tri, id) in m.vertices.as_chunks::<3>().0.iter().zip(m.item_ids()) {
            if *id == Some(item) && tri[0][8] == mesh::MAT_ACOUSTIC {
                for v in tri {
                    lo = lo.min(v[0]);
                    hi = hi.max(v[0]);
                }
            }
        }
        (lo, hi)
    };
    for side in [false, true] {
        let (lo, hi) = x_span(&layout, side);
        assert!(lo.abs() < 1e-4 && (hi - 0.10).abs() < 1e-4, "{lo} {hi}");
    }
    layout.objects[0].air_gap = Some(0.15);
    for side in [false, true] {
        let (lo, hi) = x_span(&layout, side);
        assert!((lo - 0.15).abs() < 1e-4 && (hi - 0.25).abs() < 1e-4, "{lo} {hi}");
    }
    // The same height above the floor as without the gap.
    let z = item_z_span(&layout, true, item);
    layout.objects[0].air_gap = None;
    assert_eq!(z, item_z_span(&layout, true, item));
}
