use super::render::*;
use super::*;
use sph_core::room::RidgeAxis;

#[path = "ceiling_panel_tests.rs"]
mod ceiling_panels;

#[path = "ceiling_tools_tests.rs"]
mod ceiling_tools_tests;

#[path = "floor_covering_tests.rs"]
mod floor_covering;

#[path = "group_tools_tests.rs"]
mod group_tools_tests;

#[path = "panel_face_tests.rs"]
mod panel_faces;

#[test]
fn door_items_and_cards_follow_the_wall_the_door_stands_against() {
    let mut lay = sample_layout();
    // Disabled, on the left wall away from a corner.
    let mut side = RoomObject::new(ObjectKind::Door, 0.45, 2.45);
    side.disabled = true;
    // A 1.6 m double door in the front-left corner.
    let mut corner = RoomObject::new(ObjectKind::Door, 0.45, 0.45);
    corner.w = 1.6;
    corner.double_door = true;
    // In the middle of the room.
    let middle = RoomObject::new(ObjectKind::Door, 2.25, 3.0);
    lay.objects = vec![side, corner, middle];
    let (side_i, corner_i, middle_i) = (object_item(&lay, 0), object_item(&lay, 1), object_item(&lay, 2));
    let items = build_items_with_locks(&lay, &SelectionState::single(side_i), &HashMap::new());
    // Disabled: no doorway, but the leaf is still drawn along the left wall.
    assert!(items[side_i].side_wall && items[side_i].door_wall == -1);
    assert!((items[corner_i].fold_low).abs() < 1e-6 && (items[corner_i].fold_high - 2.9).abs() < 1e-5);
    assert_eq!(items[corner_i].door_wall, 2);
    let a = analyze(&lay);
    let card = |idx| build_selection_card_with_locks(&lay, &a, Some(idx), true, &HashMap::new());
    // Rotate 90 degrees is offered only for the door in a corner.
    assert!(card(corner_i).rotatable && !card(side_i).rotatable && !card(middle_i).rotatable);
    assert!(card(middle_i).detail.contains("Not against a wall"));
    assert!(!card(corner_i).detail.contains("Not against a wall"));
    // A door changes the bass, so the Frequency map is redrawn when one is moved.
    assert!(heatmap_depends_on_item(MapKind::Frequency { hz: 50.0 }, side_i, &lay));
}

#[test]
fn a_closed_door_is_not_drawn_as_a_furniture_reflection() {
    let mut lay = sample_layout();
    let y = analyze(&lay).reflections.iter().find(|r| r.wall == Wall::Left).expect("a left-wall reflection").y;
    lay.objects = vec![RoomObject::new(ObjectKind::Door, 0.45, y)];
    let a = acoustics::simulate(&lay, &SimOptions { rays: 1500, seed: 1 }, &AtomicBool::new(false)).unwrap();
    let off_door =
        |r: &acoustics::EarlyReflection| matches!(r.surface, Surface::Object { index: 0, .. }) && r.level_db[4] > -10.0;
    assert!(a.speakers.iter().flat_map(|s| &s.reflections).any(off_door), "the 3D model has the reflection");
    let (guides, markers) = build_acoustic_guides(&lay, &a);
    assert!(guides.is_empty() && markers.is_empty(), "{} {}", guides.len(), markers.len());
}

#[test]
fn a_windows_top_field_shows_the_top_of_its_glass_under_a_low_ceiling() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    lay.room = RoomDims::new(4.0, 6.0, 2.0);
    let mut win = RoomObject::new(ObjectKind::Window, 2.0, 5.95);
    win.w = 1.2;
    win.d = 0.1;
    lay.objects = vec![win.clamped(lay.room)];
    let o = lay.objects[0];
    assert!((o.height() - 2.1).abs() < 1e-9);
    // The glass stops 2 cm under the 2.0 m ceiling, and the card shows that.
    assert!((shown_height(lay.room, &o) - 1.98).abs() < 1e-9);
    let card = build_selection_card(&lay, &analyze(&lay), Some(object_item(&lay, 0)));
    assert_eq!(card.height, units::field(1.98));
    // Entering what the field shows changes nothing, and the glass cannot reach the ceiling.
    let parse = |t: &str| selection_actions::parse_item_height(lay.room, &o, t);
    assert_eq!(parse(&units::field(1.98)), None);
    assert_eq!(parse("200cm"), None);
    assert!((parse("150cm").unwrap() - 1.5).abs() < 1e-9);
    // Other items show the height they were given.
    let bed = RoomObject::new(ObjectKind::Bed, 1.0, 3.0);
    assert!((shown_height(lay.room, &bed) - bed.height()).abs() < 1e-9);
    // The glass changes the bass, so the Frequency map is redrawn when a window is moved.
    assert!(heatmap_depends_on_item(MapKind::Frequency { hz: 50.0 }, object_item(&lay, 0), &lay));
}

#[test]
fn room_texts_give_the_main_rooms_size_with_a_bay() {
    let _units = test_units::metric();
    let plain = RoomDims::new(4.5, 6.0, 2.5);
    assert!(!room_summary(plain).contains("bay"));
    // A 0.6 m back bay: overall 6.6 m long, but the summary gives the main room and the bay.
    let back = bay::apply_bay_toggle(plain, true, None).unwrap();
    let depth = back.bay.unwrap().depth;
    assert!((back.length - 6.0 - depth).abs() < 1e-9);
    let summary = room_summary(back);
    let main = format!("{} × {} × ", units::len(4.5), units::len(6.0));
    assert!(summary.starts_with(&main), "{summary}");
    assert!(summary.ends_with(&format!(" + {} bay", units::len(depth))), "{summary}");
    // An attic ceiling: the flat centre in the pitch tip is the main room's less the slopes.
    let attic = apply_ceiling_edit(back, 3, 0, "2.8").unwrap();
    let Ceiling::DoubleGable { slope_run, .. } = attic.normalized().ceiling else { panic!() };
    let (_, _, w, l) = main_frame(attic.normalized());
    let deck = format!("flat centre {} × {}", units::len(w - 2.0 * slope_run), units::len(l - 2.0 * slope_run));
    let tip = ceiling_descriptions(attic).pitch_tip;
    assert!(tip.contains(&deck), "{tip} / {deck}");
    assert!(ceiling_run_state(attic).2.ends_with(&deck["flat centre ".len()..]));
}

#[test]
fn wall_guides_from_inside_a_bay_stop_at_its_panes() {
    let plain = RoomDims::new(4.5, 6.0, 2.5);
    // The default back bay: 0.6 m deep, centred, so the room is 6.6 m long.
    let back = bay::apply_bay_toggle(plain, true, None).unwrap();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    // In the bay: sideways each guide ends at a side pane, well short of the main room's walls.
    let [dl, dr, df, _] = wall_reach(back, 2.0, 6.4);
    let pane = |ux, uy| back.ray_hit_wall_2d(2.0, 6.4, ux, uy).unwrap();
    assert!(pane(-1.0, 0.0).1.bay && pane(1.0, 0.0).1.bay);
    assert!(near(dl, pane(-1.0, 0.0).0) && dl < 1.0, "{dl}");
    assert!(near(dr, pane(1.0, 0.0).0) && dr < 2.0, "{dr}");
    // Toward the front, through the opening, to the front wall.
    assert!(near(df, 6.4));
    // In the main room: toward the bay, to the main room's back wall line, not the bay's front.
    let [dl, dr, df, db] = wall_reach(back, 2.25, 3.0);
    assert!(near(dl, 2.25) && near(dr, 2.25) && near(df, 3.0) && near(db, 3.0));
    // A left bay: from inside it, the front guide ends at the front side pane.
    let left = bay::apply_bay_wall(back, SlopeWall::Left).unwrap();
    let x0 = left.main_box()[0];
    assert!(x0 > 0.5);
    let [_, _, df, db] = wall_reach(left, 0.2, 3.0);
    assert!(near(df, left.ray_hit_wall_2d(0.2, 3.0, 0.0, -1.0).unwrap().0) && df < 1.0, "{df}");
    assert!(db < 3.5, "{db}");
    // From the main room, the left guide stops at the opening line.
    assert!(near(wall_reach(left, x0 + 1.0, 3.0)[0], 1.0));
}

#[test]
fn dragging_a_wall_keeps_a_bays_depth_and_sizes_the_main_room() {
    // Without a bay the room simply takes the dragged size.
    let plain = RoomDims::new(4.5, 6.0, 2.5);
    assert_eq!(resized_room(plain, plain, 3.0, 6.0), Some(RoomDims::new(3.0, 6.0, 2.5).normalized()));
    // A 0.6 m bay on the right wall: overall 5.1 m wide.
    let start = bay::apply_bay_wall(bay::apply_bay_toggle(plain, true, None).unwrap(), SlopeWall::Right).unwrap();
    // Dragged in to 3.0 m overall: the main room is 2.4 m, the bay still 0.6 m.
    let narrow = resized_room(start, start, 3.0, 6.0).unwrap();
    assert_eq!(narrow.bay.unwrap().depth, start.bay.unwrap().depth);
    assert!((main_frame(narrow).2 - 2.4).abs() < 1e-9);
    // A size that would leave the main room under 1.5 m is refused, not taken from the bay.
    assert_eq!(resized_room(narrow, start, 1.5, 6.0), None);
    assert_eq!(resized_room(narrow, start, 2.0, 6.0), None);
    // Dragged back out in the same drag, the room is as it began.
    assert_eq!(resized_room(narrow, start, start.width, 6.0), Some(start.normalized()));
    // A back bay keeps its depth when the back wall (or the corner) is dragged.
    let back = bay::apply_bay_toggle(plain, true, None).unwrap();
    let short = resized_room(back, back, 3.0, 4.0).unwrap();
    assert_eq!(short.bay.unwrap().depth, back.bay.unwrap().depth);
    assert_eq!(short.main_box(), [0.0, 0.0, 3.0, 4.0 - back.bay.unwrap().depth]);
    assert_eq!(resized_room(short, back, 3.0, 2.0), None);
}

fn sample_layout() -> Layout {
    Layout {
        room: RoomDims::new(4.5, 6.0, 2.6),
        seat: Point3::new(2.25, 3.7, 1.1),
        seat_pinned: false,
        seat_style: SeatStyle::Seat,
        speakers: vec![
            PlannedSpeaker::new(Role::Left, Point3::new(1.1, 0.9, 1.0)),
            PlannedSpeaker::new(Role::Right, Point3::new(3.4, 0.9, 1.0)),
            PlannedSpeaker::new(Role::Sub, Point3::new(0.6, 0.5, 0.35)),
        ],
        area: 1,
        crossover_hz: 80.0,
        eq: EqPlan::CutOnly,
        bass_shelf_db: 4.0,
        rt60_s: 0.4,
        objects: Vec::new(),
        panels: Vec::new(),
        ..Layout::default()
    }
}

#[test]
fn objects_follow_the_speakers_in_the_item_list_and_stay_in_the_room() {
    let mut layout = sample_layout();
    layout.objects.push(RoomObject::new(ObjectKind::Bed, 1.0, 5.0));
    layout.objects.push(RoomObject::new(ObjectKind::Rug, 2.25, 2.5));
    assert_eq!(item_count(&layout), 6);
    assert_eq!(object_index(&layout, 3), None);
    assert_eq!(object_index(&layout, 4), Some(0));
    assert_eq!(object_index(&layout, 5), Some(1));
    assert_eq!(object_index(&layout, 6), None);
    let items = build_items(&layout, Some(5));
    assert_eq!(items.len(), 6);
    assert_eq!((items[4].kind, items[5].kind), (3, 4));
    assert!(items[5].selected && (items[4].width - 1.6).abs() < 1e-6);

    // Dragged into a corner: its whole rectangle stays inside.
    apply_item_move(&mut layout, 4, -3.0, 99.0, true);
    let bed = layout.objects[0];
    assert!((bed.x, bed.y + bed.d) == (0.0, layout.room.length), "{bed:?}");

    // Its card has edge and size fields and no pin; maps don't depend on where it is except for
    // the best spot.
    let card = build_selection_card(&layout, &analyze(&layout), Some(4));
    assert_eq!(card.title, "Bed");
    assert!(card.removable && !card.pinnable);
    assert_eq!(card.labels[2], "WIDTH");
    assert!(heatmap_depends_on_item(MapKind::Seat, 4, &layout));
    assert!(!heatmap_depends_on_item(MapKind::Frequency { hz: 50.0 }, 4, &layout));
}

#[test]
fn quality_colour_ramp_endpoints_and_midpoint() {
    assert_eq!(quality_color(0.0), QUALITY_LO);
    assert_eq!(quality_color(-1.0), QUALITY_LO);
    assert_eq!(quality_color(0.5), QUALITY_MID);
    assert_eq!(quality_color(1.0), QUALITY_HI);
    assert_eq!(quality_color(2.0), QUALITY_HI);
    let q25 = quality_color(0.25);
    assert!(q25.0 > 235 && q25.1 > 100 && q25.1 < 125);
}

#[test]
fn diverging_colour_zero_is_transparent_and_signs_split() {
    let zero = diverging_pixel(0.0, 0.6, 1.0);
    assert_eq!(zero.a, 0);
    let loud = diverging_pixel(1.0, 0.6, 1.0);
    assert_eq!((loud.r, loud.g, loud.b), FREQ_HI);
    assert!(loud.a > 140);
    let quiet = diverging_pixel(-1.0, 0.6, 1.0);
    assert_eq!((quiet.r, quiet.g, quiet.b), FREQ_LO);
    assert_eq!(quiet.a, loud.a);
    assert_eq!(diverging_pixel(f64::NAN, 0.6, 1.0).a, 0);
}

#[test]
fn bilinear_sampling_handles_finite_nan_and_soft_edges() {
    // 2×2 grid:
    // [ 0.0, 1.0 ]
    // [ NaN, 1.0 ]
    let vals = [0.0, 1.0, f64::NAN, 1.0];
    // Exact centre of cell (0,0) -> 0.0, full coverage.
    let (v, cov) = sample_bilinear(&vals, 2, 2, 0.0, 0.0).unwrap();
    assert!((v - 0.0).abs() < 1e-12);
    assert!((cov - 1.0).abs() < 1e-12);

    // Midpoint of top row -> 0.5, full coverage.
    let (v, cov) = sample_bilinear(&vals, 2, 2, 0.5, 0.0).unwrap();
    assert!((v - 0.5).abs() < 1e-12);
    assert!((cov - 1.0).abs() < 1e-12);

    // Centre of all 4 cells: one NaN has weight 0.25 -> coverage = 0.75,
    // finite weighted average = (0.25*0 + 0.25*1 + 0.25*1) / 0.75 = 2/3.
    let (v, cov) = sample_bilinear(&vals, 2, 2, 0.5, 0.5).unwrap();
    assert!((cov - 0.75).abs() < 1e-12);
    assert!((v - 2.0 / 3.0).abs() < 1e-12);

    // Exact centre of the NaN cell (0,1) -> None (fully transparent).
    assert!(sample_bilinear(&vals, 2, 2, 0.0, 1.0).is_none());

    // Halfway between (0,0) and NaN (0,1) -> value stays 0.0 (no bleed), coverage 0.5.
    let (v, cov) = sample_bilinear(&vals, 2, 2, 0.0, 0.5).unwrap();
    assert!((v - 0.0).abs() < 1e-12);
    assert!((cov - 0.5).abs() < 1e-12);
}

#[test]
fn percentile_stretch_and_quality_render_with_contours() {
    let nx = 20;
    let ny = 20;
    let mut values = vec![0.0; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            values[j * nx + i] = if j < 2 { f64::NAN } else { 0.4 + 0.5 * (i as f64 / (nx - 1) as f64) };
        }
    }
    let hm = Heatmap { kind: MapKind::Seat, nx, ny, values, phase: None, best: Some((4.2, 3.0)), current: Some(0.65) };
    let rendered = render_heatmap(&hm, false);
    assert!(rendered.ramp.has_data);
    assert!(rendered.ramp.lo > 0.4 && rendered.ramp.lo < 0.46);
    assert!(rendered.ramp.hi > 0.84 && rendered.ramp.hi < 0.90);
    let w = rendered.buffer.width() as usize;
    let h = rendered.buffer.height() as usize;
    assert!((120..=700).contains(&w) && (120..=700).contains(&h));
    // Top row lies inside the NaN strip -> transparent.
    assert_eq!(rendered.buffer.as_slice()[w / 2].a, 0);
    // Bottom row lies inside valid area -> semi-transparent colour.
    let bottom = rendered.buffer.as_slice()[(h - 1) * w + w / 2];
    assert!(bottom.a > 100 && bottom.a < 210);
}

#[test]
fn wave_field_oscillates_with_half_cycle_sign_flip() {
    let hm = Heatmap {
        kind: MapKind::Frequency { hz: 50.0 },
        nx: 8,
        ny: 8,
        values: vec![6.0; 64],
        phase: Some(vec![0.0; 64]),
        best: None,
        current: None,
    };
    let rendered = render_heatmap(&hm, false);
    let field = rendered.wave.expect("frequency map produces WaveField");
    let f0 = render_wave_frame(&field, 0.0, false);
    let f_half = render_wave_frame(&field, WAVE_CYCLE_S * 0.5, false);
    let p0 = f0.as_slice()[f0.as_slice().len() / 2];
    let ph = f_half.as_slice()[f_half.as_slice().len() / 2];
    assert_eq!((p0.r, p0.g, p0.b), FREQ_HI);
    assert_eq!((ph.r, ph.g, ph.b), FREQ_LO);
    assert!(p0.a > 100 && ph.a > 100);

    // Outgoing travelling wave P(x) = e^{-j k x} (phase = -π/2 at cell 1): at t = T/4 (θ = π/2),
    // cos(phase + θ) = cos(0) = +1 (crest advances outward in +x, not backward into the source).
    let hm_travel = Heatmap {
        kind: MapKind::Frequency { hz: 50.0 },
        nx: 4,
        ny: 4,
        values: vec![6.0; 16],
        phase: Some(vec![-std::f64::consts::FRAC_PI_2; 16]),
        best: None,
        current: None,
    };
    let field_t = render_heatmap(&hm_travel, false).wave.unwrap();
    let f_qtr = render_wave_frame(&field_t, WAVE_CYCLE_S * 0.25, false);
    let pq = f_qtr.as_slice()[f_qtr.as_slice().len() / 2];
    assert_eq!((pq.r, pq.g, pq.b), FREQ_HI);
    assert!(pq.a > 100);
}

#[test]
fn role_picking_follows_canonical_order() {
    let mut sp = Vec::new();
    let expected = [
        Role::Left,
        Role::Right,
        Role::Center,
        Role::SurroundLeft,
        Role::SurroundRight,
        Role::RearLeft,
        Role::RearRight,
        Role::Other,
        Role::Other,
    ];
    for want in expected {
        let picked = pick_next_main_role(&sp);
        assert_eq!(picked, want);
        sp.push(PlannedSpeaker::new(picked, Point3::default()));
    }
}

#[test]
fn seat_faces_the_pair_and_mirror_follows_its_axis() {
    let room = living_room_dims();

    // Corner layout: dragging Left mirrors Right about the corner's diagonal.
    let mut lay = Layout::preset(room, LayoutPreset::Stereo).arrange(Anchor::FrontLeft);
    apply_item_move(&mut lay, 1, 0.3, 2.4, true);
    let (s, l, r) = (lay.seat, lay.speakers[0].pos, lay.speakers[1].pos);
    assert!((r.x - (s.x + (l.y - s.y))).abs() < 1e-9 && (r.y - (s.y + (l.x - s.x))).abs() < 1e-9);
    let items = build_items(&lay, None);
    assert!((items[0].angle + 135.0).abs() < 1e-3, "seat angle {}", items[0].angle);
    let o = orientation_of(&lay);
    assert_eq!(o.anchor, Anchor::FrontLeft);
    assert!(o.label.contains("front-left corner"));
    // Axis runs wall to wall through the seat.
    let on_edge = |x: f32, y: f32| {
        x.abs() < 1e-4
            || y.abs() < 1e-4
            || (x - room.width as f32).abs() < 1e-4
            || (y - room.length as f32).abs() < 1e-4
    };
    assert!(on_edge(o.axis.0, o.axis.1) && on_edge(o.axis.2, o.axis.3));

    // Front-wall layout: drag the pair behind the seat and the seat turns around.
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    let seat_y = lay.seat.y;
    apply_item_move(&mut lay, 2, 3.2, seat_y + 1.5, true);
    assert!((lay.speakers[0].pos.x - (2.0 * lay.seat.x - 3.2)).abs() < 1e-9);
    assert!((lay.speakers[0].pos.y - (seat_y + 1.5)).abs() < 1e-9);
    assert!(build_items(&lay, None)[0].angle.abs() < 1e-3);
    assert_eq!(orientation_of(&lay).anchor, Anchor::BackWall);
}

#[test]
fn angle_convention_matches_contract() {
    // 0 = toward back wall (+y), 90 = right (+x), -90 = left (-x), 180 = front (-y).
    assert!((facing_angle_deg(0.0, 0.0, 0.0, 1.0) - 0.0).abs() < 1e-4);
    assert!((facing_angle_deg(0.0, 0.0, 1.0, 0.0) - 90.0).abs() < 1e-4);
    assert!((facing_angle_deg(0.0, 0.0, -1.0, 0.0) + 90.0).abs() < 1e-4);
    assert!((facing_angle_deg(0.0, 0.0, 0.0, -1.0).abs() - 180.0).abs() < 1e-4);
    // Left speaker at (1, 1) facing seat at (2, 2) -> +45° (down-right).
    assert!((facing_angle_deg(1.0, 1.0, 2.0, 2.0) - 45.0).abs() < 1e-4);
    // Right speaker at (3, 1) facing seat at (2, 2) -> -45° (down-left).
    assert!((facing_angle_deg(3.0, 1.0, 2.0, 2.0) + 45.0).abs() < 1e-4);
}

#[test]
fn speaker_naming_and_sub_colours() {
    let sp = vec![
        PlannedSpeaker::new(Role::Left, Point3::default()),
        PlannedSpeaker::new(Role::Sub, Point3::default()),
        PlannedSpeaker::new(Role::Sub, Point3::default()),
    ];
    assert_eq!(speaker_name(&sp, 0), "Left speaker");
    assert_eq!(speaker_name(&sp, 1), "Subwoofer 1");
    assert_eq!(speaker_name(&sp, 2), "Subwoofer 2");
    assert_ne!(speaker_color(&sp, 1), speaker_color(&sp, 2));
}

#[test]
fn undo_redo_stack_cap_and_branching() {
    let mut s = UndoStack::new(3);
    assert!(!s.can_undo() && !s.can_redo());
    s.push(1);
    s.push(2);
    s.push(3);
    s.push(4); // evicts 1
    assert_eq!(s.undo(5), Some(4));
    assert_eq!(s.undo(4), Some(3));
    assert_eq!(s.undo(3), Some(2));
    assert_eq!(s.undo(2), None);
    assert!(s.can_redo());
    assert_eq!(s.redo(2), Some(3));
    // New edit clears redo stack.
    s.push(3);
    assert!(!s.can_redo());
}

#[test]
fn parse_dims_keeps_untouched_fields_exact_and_layout_files_round_trip() {
    let cur = RoomDims::new(4.4987, 6.0, 2.6);
    let _units = test_units::metric();
    assert_eq!(parse_room_dims("4.50", " 6.5 m ", "2,6", cur), Some(RoomDims::new(4.4987, 6.5, 2.6)));
    // Ceiling toggle + sloped/gable edits keep room valid and normalize.
    let sloped = apply_ceiling_edit(cur, 1, SlopeWall::Back.index() as i32, "3.4").unwrap();
    assert!(!sloped.is_flat() && room_summary(sloped).contains("sloped"));
    let gable = apply_ceiling_edit(sloped, 2, RidgeAxis::FrontToBack.index() as i32, "3.6").unwrap();
    assert!(matches!(gable.ceiling, Ceiling::Gable { .. }) && room_summary(gable).contains("gable"));
    let flat = apply_ceiling_edit(gable, 0, 0, "").unwrap();
    assert!(flat.is_flat());
    assert_eq!(parse_room_dims("0.5", "6.0", "2.6", cur), None);
    assert_eq!(parse_room_dims("abc", "6.0", "2.6", cur), None);

    // A layout survives export → import, pins and cabinet sizes included.
    let mut l = sample_layout();
    l.seat_pinned = true;
    l.speakers[1].pinned = true;
    l.speakers[2].cabinet_m = 0.5;
    let json = serde_json::to_string(&LayoutFile::new(l.clone())).unwrap();
    assert_eq!(LayoutFile::parse(&json).unwrap(), l);
    // The app's own planner.json imports too; junk does not.
    let saved = serde_json::to_string(&SavedPlanner { layout: l.clone(), ..SavedPlanner::default() }).unwrap();
    assert_eq!(LayoutFile::parse(&saved).unwrap().room, l.room);
    assert!(LayoutFile::parse("{}").is_err());
    assert!(LayoutFile::parse("not json").is_err());
}

#[test]
fn saved_planner_json_round_trip() {
    let orig = SavedPlanner {
        layout: sample_layout(),
        map_mode: 2,
        map_freq: 63.5,
        mirror_lock: false,
        show_reflections: true,
        show_ceiling: true,
        area_index: 2,
        eq_index: 1,
        show_intro: false,
        map_modes_version: 1,
        last_bay: None,
    };
    let json = serde_json::to_string_pretty(&orig).unwrap();
    let back: SavedPlanner = serde_json::from_str(&json).unwrap();
    assert_eq!(back, orig);
}

#[test]
fn near_suggestion_picks_best_within_radius() {
    // 10×10 grid in a 5×5 m room (0.5 m cells).
    let room = RoomDims::new(5.0, 5.0, 2.5);
    let mut values = vec![0.60; 100];
    // Cell (5, 5) centre = (2.75, 2.75) is 0.5 m from (2.25, 2.75), +10 pts better.
    values[5 * 10 + 5] = 0.70;
    // Cell (9, 9) centre = (4.75, 4.75) is far (> 0.8 m), even better, must be ignored.
    values[9 * 10 + 9] = 0.99;
    let hm = Heatmap {
        kind: MapKind::Seat,
        nx: 10,
        ny: 10,
        values,
        phase: None,
        best: Some((4.75, 4.75)),
        current: Some(0.60),
    };
    let (sx, sy, pts) = find_near_suggestion(&hm, room, 2.25, 2.75, |_, _| true).unwrap();
    // A better cell the item can't go to is not suggested.
    assert!(find_near_suggestion(&hm, room, 2.25, 2.75, |x, _| x < 2.5).is_none());
    assert!((sx - 2.75).abs() < 1e-9);
    assert!((sy - 2.75).abs() < 1e-9);
    assert_eq!(pts, 10);
}

#[test]
fn heatmap_dependency_and_effective_map_kind() {
    let l = sample_layout();
    // Seat map: seat drag doesn't invalidate, speaker drag does.
    assert!(!heatmap_depends_on_item(MapKind::Seat, 0, &l));
    assert!(heatmap_depends_on_item(MapKind::Seat, 1, &l));
    // Frequency map: moving seat invalidates when an active sub uses geometric delay / auto-align,
    // and does not invalidate for pure stereo mains (or non-delayed fixed-facing manual sub).
    assert!(heatmap_depends_on_item(MapKind::Frequency { hz: 50.0 }, 0, &l));
    let stereo = Layout::preset(l.room, LayoutPreset::Stereo);
    assert!(!heatmap_depends_on_item(MapKind::Frequency { hz: 50.0 }, 0, &stereo));
    assert!(heatmap_depends_on_item(MapKind::Frequency { hz: 50.0 }, 1, &l));
    // Speaker map for Left (index 0) with mirror=true: dragging Left (1) or Right (2) doesn't
    // invalidate, dragging seat (0) or Sub (3) does.
    let sp_map = MapKind::Speaker { index: 0, mirror: true };
    assert!(heatmap_depends_on_item(sp_map, 0, &l));
    assert!(!heatmap_depends_on_item(sp_map, 1, &l));
    assert!(!heatmap_depends_on_item(sp_map, 2, &l));
    assert!(heatmap_depends_on_item(sp_map, 3, &l));
    // Effective map kind falls back to first non-sub speaker when seat or nothing is selected.
    assert_eq!(effective_map_kind(&l, 1, None, true, 45.0), Some(MapKind::Speaker { index: 0, mirror: true }));
    assert_eq!(effective_map_kind(&l, 1, Some(0), false, 45.0), Some(MapKind::Speaker { index: 0, mirror: false }));
    assert_eq!(effective_map_kind(&l, 1, Some(3), true, 45.0), Some(MapKind::Speaker { index: 2, mirror: true }));
    assert_eq!(effective_map_kind(&l, MAP_OFF, Some(1), true, 45.0), None);
}

#[test]
fn mirror_move_and_seat_move_behaviour() {
    let mut l = sample_layout();
    // Move Left (item 1) with mirror lock on -> Right (item 2) mirrors about seat.x = 2.25.
    apply_item_move(&mut l, 1, 1.25, 1.1, true);
    assert!((l.speakers[0].pos.x - 1.25).abs() < 1e-9);
    assert!((l.speakers[0].pos.y - 1.1).abs() < 1e-9);
    assert!((l.speakers[1].pos.x - 3.25).abs() < 1e-9);
    assert!((l.speakers[1].pos.y - 1.1).abs() < 1e-9);
    // Moving the seat keeps speaker positions unchanged even with mirror lock on.
    let before_l = l.speakers[0].pos;
    let before_r = l.speakers[1].pos;
    apply_item_move(&mut l, 0, 2.6, 3.8, true);
    assert_eq!(l.speakers[0].pos, before_l);
    assert_eq!(l.speakers[1].pos, before_r);
}

#[test]
fn clarity_map_mode_migration_and_rendering() {
    // Files from before the Clarity map: mode 3 was Off.
    let mut old: SavedPlanner = serde_json::from_str(r#"{"map_mode": 3}"#).unwrap();
    old.sanitize();
    assert_eq!(old.map_mode, MAP_OFF);
    let mut new: SavedPlanner = serde_json::from_str(r#"{"map_mode": 3, "map_modes_version": 1}"#).unwrap();
    new.sanitize();
    assert_eq!(new.map_mode, MAP_CLARITY);

    let mut layout = sample_layout();
    assert_eq!(effective_map_kind(&layout, MAP_CLARITY, None, true, 45.0), Some(MapKind::Clarity));
    assert_eq!(effective_map_kind(&layout, MAP_OFF, None, true, 45.0), None);
    assert!(heatmap_depends_on_item(MapKind::Clarity, 0, &layout));
    let hm = heatmap(&layout, MapKind::Clarity, 6.0, &AtomicBool::new(false)).unwrap();
    assert!(hm.best.is_none() && hm.current.is_some_and(f64::is_finite));
    let rendered = render_heatmap(&hm, false);
    assert!(rendered.ramp.has_data);
    assert!(clarity_db(rendered.ramp.lo) < clarity_db(rendered.ramp.hi));
    assert!((clarity_db(clarity_q(2.5)) - 2.5).abs() < 1e-12);
    // Only a subwoofer: nothing to map.
    layout.speakers.retain(|s| s.role.is_sub());
    assert_eq!(effective_map_kind(&layout, MAP_CLARITY, None, true, 45.0), None);
}

#[test]
fn acoustics_card_guides_and_furniture_height() {
    let _units = test_units::metric();
    let mut layout = sample_layout();
    let (s, r) = (layout.speakers[0].pos, layout.seat);
    // A tall cabinet between the first speaker and the seat.
    let mut cab = RoomObject::new(ObjectKind::Cabinet, 0.5 * (s.x + r.x), 0.5 * (s.y + r.y));
    cab.h = 1.8;
    layout.objects.push(cab);
    let a = acoustics::simulate(&layout, &SimOptions { rays: 1500, seed: 1 }, &AtomicBool::new(false)).unwrap();
    let patch = build_acoustics_patch(&layout, &a);
    assert!(!patch.empty);
    assert_eq!(patch.bands.len(), NB);
    assert!(patch.rt_scale >= patch.bands.iter().map(|b| b.rt).fold(0.0, f32::max));
    assert!(patch.echo.starts_with("M "), "{}", &patch.echo[..patch.echo.len().min(40)]);
    assert!(!patch.reflections.is_empty() && patch.reflections.len() <= 5);
    assert!(patch.tips.iter().any(|t| t.kind == 2 && t.text.contains("cabinet")));
    let (guides, markers) = build_acoustic_guides(&layout, &a);
    assert!(guides.iter().any(|g| g.label.contains("blocked by the cabinet")), "a red line for the shadow");
    assert!(markers.iter().all(|m| m.kind == 3));
    assert_eq!(signed_db(-3.6), "−4");
    assert_eq!(signed_db(2.2), "+2");

    // The selection card of furniture carries its height; a rug's doesn't.
    let k = layout.objects.len() - 1;
    let card = build_selection_card(&layout, &analyze(&layout), Some(object_item(&layout, k)));
    assert_eq!(card.height, units::field(1.8));
    assert!(card.detail.contains("open window"));
    layout.objects.push(RoomObject::new(ObjectKind::Rug, 2.25, 2.5));
    let rug = layout.objects.len() - 1;
    assert_eq!(build_selection_card(&layout, &analyze(&layout), Some(object_item(&layout, rug))).height, "");
}

#[test]
fn verdict_scores_and_selection_card() {
    assert_eq!(verdict_text(85.0), "Excellent placement");
    assert_eq!(verdict_text(70.0), "Good placement");
    assert_eq!(verdict_text(55.0), "Could be better");
    assert_eq!(verdict_text(40.0), "Needs work");

    let mut l = sample_layout();
    let a = analyze(&l);
    l.area = 0;
    let rows_single = build_scores(&l, &a);
    assert_eq!(rows_single.len(), 3);
    l.area = 1;
    let rows_multi = build_scores(&l, &a);
    assert_eq!(rows_multi.len(), 4);
    assert_eq!(rows_multi[1].label.as_str(), "Seat-to-seat");

    let _units = test_units::metric();
    let card = build_selection_card(&l, &a, Some(0));
    assert_eq!(card.title, "Listening seat");
    assert!(!card.removable);
    assert!(card.detail.contains("from the front wall"));
    assert!(card.reference.contains("ears"));
    assert_eq!(card.x, units::field(l.seat.x));
    assert!(card.depth.is_empty());

    let card = build_selection_card(&l, &a, Some(1));
    assert_eq!(card.title, "Left speaker");
    assert!(card.removable);
    assert!(card.detail.contains("to your ears"));
    assert!(card.detail.contains("Back of the cabinet"));
    assert!(card.detail.contains("Boundary dip") && card.detail.contains("floor bounce"));
    assert!(card.reference.contains("front panel"));
    assert_eq!(card.depth, units::field(sph_core::planner::MAIN_DEPTH_M));
}

#[test]
fn atomic_save_to_disk_round_trip() {
    let dir = std::env::temp_dir().join(format!("sph-planner-test-{}", std::process::id()));
    let path = dir.join("planner.json");
    let orig = SavedPlanner {
        layout: sample_layout(),
        map_mode: 1,
        map_freq: 52.0,
        mirror_lock: true,
        show_reflections: false,
        show_ceiling: false,
        area_index: 1,
        eq_index: 2,
        show_intro: false,
        map_modes_version: 1,
        last_bay: None,
    };
    orig.save_to(&path).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    let back: SavedPlanner = serde_json::from_str(&raw).unwrap();
    assert_eq!(back, orig);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn end_to_end_engine_analysis_heatmaps_and_wave_speed() {
    let layout = Layout::preset(living_room_dims(), LayoutPreset::StereoSub);
    let a = analyze(&layout);
    assert!(!a.curve.is_empty());
    assert!(!a.modes.is_empty());
    assert!(!curve_path(&a.curve).is_empty());

    let items = build_items(&layout, Some(1));
    assert_eq!(items.len(), 1 + layout.speakers.len());
    assert_eq!(items[0].kind, 0);
    assert_eq!(items[0].angle, 180.0);
    assert!(items[1].selected);
    assert!(items[1].mirrored);

    let cancel = AtomicBool::new(false);
    for kind in [MapKind::Seat, MapKind::Speaker { index: 0, mirror: true }, MapKind::Frequency { hz: 45.0 }] {
        let hm = heatmap(&layout, kind, 10.0, &cancel).expect("heatmap completes");
        let rendered = render_heatmap(&hm, false);
        assert!(rendered.ramp.has_data);
        let (guides, markers, actions) = build_guides_and_markers(&layout, &a, Some(1), true, Some(&hm));
        assert_eq!(markers.len(), actions.len());
        assert!(!guides.is_empty());
        if let Some(wave) = rendered.wave {
            let t0 = Instant::now();
            let _frame = render_wave_frame(&wave, 0.3, false);
            let dt = t0.elapsed();
            assert!(dt < Duration::from_millis(50), "wave frame took {dt:?}");
        }
    }
}

#[test]
fn ceiling_angle_parsing_contours_and_descriptions() {
    let _units = test_units::metric();
    assert_eq!(parse_angle_deg("13.1"), Some(13.1));
    assert_eq!(parse_angle_deg(" 22,5° "), Some(22.5));
    assert_eq!(parse_angle_deg("30 deg"), Some(30.0));
    assert_eq!(parse_angle_deg("-1"), None);
    assert_eq!(parse_angle_deg("80"), None);
    assert_eq!(parse_angle_deg("nope"), None);

    let flat = RoomDims::new(4.5, 6.0, 2.6);
    assert!(build_ceiling_contours(flat).is_empty());
    assert_eq!(ceiling_low_zone_frac(flat), 0.0);

    // Slanted attic: 1.4 m at Front wall → 3.4 m at Back wall (6 m long).
    let sl = RoomDims::slanted(4.5, 6.0, 1.4, 3.4, SlopeWall::Back);
    assert!((ceiling_low_zone_frac(sl) - 0.3).abs() < 1e-4);
    let contours = build_ceiling_contours(sl);
    assert!(!contours.is_empty());
    assert!(contours.iter().any(|c| c.low_headroom && c.label.contains("headroom")));
    let desc = ceiling_descriptions(sl);
    assert!(desc.measure_hint.contains("Front") && desc.measure_hint.contains("Back"));
    assert!(desc.pitch_tip.contains("grade") && desc.pitch_tip.contains(":12"));

    // Symmetric gable produces pairs of mirrored contours on both sides of the ridge.
    let gb = RoomDims::gable(5.0, 6.0, 1.5, 3.5, RidgeAxis::FrontToBack);
    let gcontours = build_ceiling_contours(gb);
    assert!(gcontours.len() >= 2 && gcontours.len().is_multiple_of(2));
    assert!(gcontours.iter().any(|c| c.low_headroom));

    // Selection card shows overhead ceiling height in non-flat rooms.
    let mut l = sample_layout();
    l.room = sl;
    let a = analyze(&l);
    let seat_card = build_selection_card(&l, &a, Some(0));
    assert!(seat_card.detail.contains("Ceiling above ears:"));
    let sp_card = build_selection_card(&l, &a, Some(1));
    assert!(sp_card.detail.contains("Ceiling above:"));
}

#[test]
fn l_u_shapes_and_attic_ui_helpers_and_persistence() {
    let _units = test_units::metric();
    let base = RoomDims::new(5.0, 6.0, 2.6);

    // Switch Rect -> L-Shape -> U-Shape -> Rect while keeping ceiling intact.
    let attic = apply_ceiling_edit(base, 3, 0, "2.8").unwrap();
    assert!(matches!(attic.ceiling, Ceiling::DoubleGable { .. }));
    assert!(room_summary(attic).contains("attic"));
    let acontours = build_ceiling_contours(attic);
    assert!(acontours.len() >= 4 && acontours.len().is_multiple_of(4));
    assert!(ceiling_descriptions(attic).measure_hint.contains("4-way gable"));

    let l_attic = apply_shape_edit(attic, 1, CutoutCorner::BackRight.index() as i32, "", "").unwrap();
    assert!(matches!(l_attic.footprint, Footprint::LShape { .. }));
    assert!(matches!(l_attic.ceiling, Ceiling::DoubleGable { .. }));
    assert!(room_summary(l_attic).starts_with("L-shape"));
    assert!(room_summary(l_attic).contains("attic"));

    let l_resized = apply_cutout_resize(l_attic, 1.8, 2.2, 0.0).unwrap();
    let st = shape_ui_state_for(l_resized, SlopeWall::Back);
    assert_eq!(st.0, 1);
    assert!((st.2 - 1.8).abs() < 1e-9);
    assert!((st.3 - 2.2).abs() < 1e-9);

    let u_attic = apply_shape_edit(l_resized, 2, SlopeWall::Back.index() as i32, "", "").unwrap();
    assert!(matches!(u_attic.footprint, Footprint::UShape { .. }));
    assert!(matches!(u_attic.ceiling, Ceiling::DoubleGable { .. }));
    assert!(room_summary(u_attic).starts_with("U-shape"));

    // Dragging an item into the cutout clamps smoothly inside the U-shape.
    let mut lay = Layout::preset(u_attic, LayoutPreset::Stereo);
    apply_item_move(&mut lay, 0, 2.5, 5.6, true);
    assert!(u_attic.contains_xy(lay.seat.x, lay.seat.y));

    // JSON persistence round-trips both L/U footprint and DoubleGable ceiling.
    let saved = SavedPlanner { layout: lay.clone(), ..SavedPlanner::default() };
    let json = serde_json::to_string_pretty(&saved).unwrap();
    let mut back: SavedPlanner = serde_json::from_str(&json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.room, u_attic);
}

#[test]
fn occluded_speaker_shows_blocked_score_detail_and_red_guide() {
    let _units = test_units::metric();
    let u_room = RoomDims::new(3.8, 3.8, 2.5).with_footprint(Footprint::UShape {
        side: SlopeWall::Front,
        notch_width: 1.4,
        notch_depth: 1.4,
        notch_offset: 0.0,
    });
    let mut lay = Layout::preset(u_room, LayoutPreset::Stereo);
    lay.seat = Point3::new(0.45, 1.9, 1.1);
    lay.speakers[0].pos = Point3::new(3.2, 0.25, 1.0);
    lay.speakers[1].pos = Point3::new(3.2, 3.55, 1.0);

    let a = analyze(&lay);
    let rows = build_scores(&lay, &a);
    let img = rows.iter().find(|r| r.label == "Stereo image").unwrap();
    assert_eq!(img.value, 0.0);
    assert!(img.detail.contains("Left blocked by wall"), "got detail: {}", img.detail);

    let (guides, _, _) = build_guides_and_markers(&lay, &a, None, true, None);
    let red = color_rgb(QUALITY_LO);
    assert!(
        guides.iter().any(|g| g.kind == 1 && g.color == red && g.label.contains("blocked")),
        "blocked L leg must be red with blocked label"
    );
    assert!(
        guides.iter().any(|g| g.kind == 1 && g.color != red && !g.label.contains("blocked")),
        "unblocked R leg should not be marked blocked"
    );
}

#[test]
fn ux_expressions_disabled_furniture_locks_and_target_band() {
    let _units = test_units::metric();
    assert!((parse_len("1.2/2", 1.0, 0.0, 4.5).unwrap() - 0.6).abs() < 1e-12);
    assert!((parse_len("90", 1.0, 0.0, 4.5).unwrap() - 0.9).abs() < 1e-12);
    assert!((parse_len("90cm", 1.0, 0.0, 4.5).unwrap() - 0.9).abs() < 1e-12);
    assert!((parse_len("36in", 1.0, 0.0, 4.5).unwrap() - 36.0 * 0.0254).abs() < 1e-9);
    assert!((parse_angle_deg("45 / 2").unwrap() - 22.5).abs() < 1e-12);

    let mut lay = sample_layout();
    lay.bass_shelf_db = 6.0;
    let mut desk = RoomObject::new(ObjectKind::Desk, 2.25, 2.0);
    desk.disabled = true;
    lay.objects.push(desk);
    let obj_item = object_item(&lay, 0);

    let locks = HashMap::from([(obj_item, (true, false))]);
    let items = build_items_with_locks(&lay, &SelectionState::single(obj_item), &locks);
    assert!(items[obj_item].disabled);
    assert!(items[obj_item].lock_x && !items[obj_item].lock_y);
    assert!(items[obj_item].name.contains("disabled"));

    let a = analyze(&lay);
    let card = build_selection_card_with_locks(&lay, &a, Some(obj_item), true, &locks);
    assert!(card.disableable && card.disabled && card.rotatable);
    assert!(card.lock_x && !card.lock_y);
    assert!(card.can_center_x && card.can_center_y);

    let band = curve_band_path(&a.target_curve, 3.0);
    assert!(band.starts_with("M ") && band.ends_with(" Z"));
    let rows = build_scores(&lay, &a);
    assert!(rows[0].detail.contains("+6 dB"));
}

#[test]
fn head_position_updates_item_name_cards_and_persists() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    lay.seat_style = SeatStyle::Head;
    lay.area = 0;
    lay.objects.push(RoomObject::new(ObjectKind::Desk, lay.seat.x, lay.seat.y));
    let a = analyze(&lay);

    let items = build_items(&lay, Some(0));
    assert_eq!(items[0].name.as_str(), "Head position");

    let seat_card = build_selection_card(&lay, &a, Some(0));
    assert_eq!(seat_card.title, "Head position");
    assert!(seat_card.detail.contains("Single head position"), "got: {}", seat_card.detail);
    assert!(seat_card.reference.contains("desk"), "got: {}", seat_card.reference);

    lay.area = 1;
    let seat_card_3 = build_selection_card(&lay, &a, Some(0));
    assert!(seat_card_3.detail.contains("3 head positions"), "got: {}", seat_card_3.detail);

    let desk_idx = object_item(&lay, 0);
    let desk_card = build_selection_card(&lay, &a, Some(desk_idx));
    assert!(desk_card.detail.contains("Head position can sit over it"), "got: {}", desk_card.detail);

    // Tall desk above ear height reports blocked.
    lay.objects[0].h = 1.25;
    let tall_desk_card = build_selection_card(&lay, &a, Some(desk_idx));
    assert!(tall_desk_card.detail.contains("at or above ear height"), "got: {}", tall_desk_card.detail);

    // Round-trips through LayoutFile and SavedPlanner.
    let file_json = serde_json::to_string(&LayoutFile::new(lay.clone())).unwrap();
    assert_eq!(LayoutFile::parse(&file_json).unwrap().seat_style, SeatStyle::Head);
    let saved = SavedPlanner { layout: lay.clone(), ..SavedPlanner::default() };
    let saved_json = serde_json::to_string(&saved).unwrap();
    let mut back: SavedPlanner = serde_json::from_str(&saved_json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.seat_style, SeatStyle::Head);
}

#[test]
fn sub_card_clearance_sloped_boundary_label_lr_center_and_frequency_seat_dependency() {
    let _units = test_units::metric();
    let room =
        RoomDims::new(4.5, 6.0, 2.6).with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.4 });
    let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
    let sub_idx = lay.speakers.iter().position(|s| s.role.is_sub()).unwrap();
    lay.speakers[sub_idx].cabinet_m = 0.40;
    lay.speakers[sub_idx].pos = Point3::new(0.8, 0.215, 0.25);
    lay.speakers[sub_idx].sub_facing = Some(Wall::Front);
    let a = analyze(&lay);
    let sub_card = build_selection_card(&lay, &a, Some(1 + sub_idx));
    assert!(
        sub_card.detail.contains("Driver baffle") && sub_card.detail.contains("tight"),
        "expected tight driver clearance warning in sub card: {}",
        sub_card.detail
    );

    lay.speakers[sub_idx].sub_facing = Some(Wall::Back);
    let a_open = analyze(&lay);
    let sub_card_open = build_selection_card(&lay, &a_open, Some(1 + sub_idx));
    assert!(
        sub_card_open.detail.contains("Driver baffle") && !sub_card_open.detail.contains("tight"),
        "open-facing sub should not show tight warning: {}",
        sub_card_open.detail
    );

    // Speaker under a sloped low eave: boundary label must stay "floor" (not "ceiling").
    let mut low_eave = Layout::preset(
        RoomDims::new(4.5, 6.0, 1.5).with_ceiling(Ceiling::Slanted { high_wall: SlopeWall::Back, high_height: 3.2 }),
        LayoutPreset::Stereo,
    );
    low_eave.speakers[0].pos = Point3::new(1.0, 0.5, 1.0);
    let a_sloped = analyze(&low_eave);
    let sp_card = build_selection_card(&low_eave, &a_sloped, Some(1));
    assert!(sp_card.detail.contains("floor ") && !sp_card.detail.contains("ceiling "), "{}", sp_card.detail);

    // Left-wall facing stereo pair with mirror lock: Y is the mirror-collapse axis, X is free to center.
    let lr_lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo).arrange(Anchor::LeftWall);
    let a_lr = analyze(&lr_lay);
    let lr_card = build_selection_card_with_locks(&lr_lay, &a_lr, Some(1), true, &HashMap::new());
    assert!(lr_card.can_center_x && !lr_card.can_center_y, "lr facing mirror center flags wrong");

    // Frequency heatmap depends on seat when an active sub uses geometric delay, not for pure stereo mains.
    let freq = MapKind::Frequency { hz: 60.0 };
    assert!(heatmap_depends_on_item(freq, 0, &lay));
    assert!(!heatmap_depends_on_item(freq, 0, &lr_lay));
}

/// `edit` as one edit of the planner ([`setup::apply_edit`], the layout's part of
/// `commit_edit`): an undo step when it changed the layout.
fn edit(c: &mut Controller, edit: impl FnOnce(&mut Controller) -> bool) -> bool {
    let changed = setup::apply_edit(c, edit);
    let n = item_count(&c.layout);
    c.selection.clamp_to_count(n);
    changed
}

/// How long one run of `f` takes, ms: the mean over `runs` runs after one that is not counted.
/// For the timing tests, which are run by hand (`-- --ignored --nocapture`).
fn timing_ms(f: &mut dyn FnMut(), runs: usize) -> f64 {
    f();
    let t = Instant::now();
    for _ in 0..runs {
        f();
    }
    t.elapsed().as_secs_f64() * 1000.0 / runs as f64
}

/// Take back the last edit; panics when there is none.
fn undo(c: &mut Controller) {
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).expect("an undo step");
}

/// A controller with no window, for testing the non-UI state transitions.
fn test_controller(layout: Layout) -> Controller {
    let analysis = analyze(&layout);
    Controller {
        ui: Weak::default(),
        layout,
        analysis,
        selection: SelectionState::default(),
        axis_locks: HashMap::new(),
        map_mode: MAP_OFF,
        map_freq: 50.0,
        wave_playing: false,
        mirror_lock: false,
        show_reflections: false,
        show_ceiling: false,
        show_intro: false,
        last_bay: None,
        last_bays: [None; 4],
        active_notch_wall: SlopeWall::Back,
        active_bay_wall: SlopeWall::Back,
        items_model: Rc::new(VecModel::default()),
        cards_model: Rc::new(VecModel::default()),
        properties_show_all: true,
        panel_type_edit: None,
        marker_actions: Vec::new(),
        bass_view_mode: 0,
        current_curve: String::new(),
        ghost_curve: String::new(),
        banner_tip: None,
        pending_confirm: None,
        dragging: None,
        drag_start_layout: None,
        sub_drag_start_layout: None,
        toe_drag_start_layout: None,
        resize_start_layout: None,
        undo: UndoStack::new(MAX_UNDO),
        heatmap_gen: 0,
        heatmap_running: false,
        heatmap_cancel: Arc::new(AtomicBool::new(false)),
        heatmap_pending: None,
        heatmap_asked: None,
        cached_heatmap: None,
        cached_ramp: None,
        cached_wave: None,
        cached_is_coarse: false,
        last_drag_map_duration: Duration::ZERO,
        acoustics: None,
        acoustics_for: None,
        ac_running: false,
        ac_cancel: Arc::new(AtomicBool::new(false)),
        ac_pending: None,
        optimizing: false,
        opt_gen: 0,
        opt_cancel: Arc::new(AtomicBool::new(false)),
        modes_pending: false,
        modes_running: false,
        move_anim: None,
        move_timer: Timer::default(),
        wave_start: Instant::now(),
        wave_timer: Timer::default(),
        save_timer: Timer::default(),
        save_dirty: false,
        ghost_timer: Timer::default(),
        freq_timer: Timer::default(),
        toast_timer: Timer::default(),
        last_drag_analyze: Instant::now() - Duration::from_secs(1),
        drag_analyze_timer: Timer::default(),
    }
}

#[test]
fn run_analyze_leaves_solving_a_new_room_shape_to_a_worker_thread() {
    // A box room with a flat ceiling is analysed at once.
    let mut c = test_controller(sample_layout());
    c.layout.seat.x += 0.2;
    c.run_analyze();
    assert!(!c.modes_pending && !c.modes_running);
    assert_eq!(c.analysis, analyze(&c.layout));

    // L-shaped rooms of sizes no other test uses, so their modes are not cached yet.
    let l_room = |cut_width: f64| {
        RoomDims::new(4.5, 6.0, 2.6).with_footprint(Footprint::LShape {
            corner: CutoutCorner::BackLeft,
            cut_width,
            cut_length: 1.93,
        })
    };
    let before = c.analysis.clone();
    c.layout.room = l_room(1.41);
    c.run_analyze();
    assert!(c.modes_pending && c.modes_running);
    assert_eq!(c.analysis, before, "the last analysis stays until the modes are solved");

    // The worker caches the modes. With no event loop it cannot call back, so wait for the cache.
    let start = Instant::now();
    while !analyze_ready(&c.layout) {
        assert!(start.elapsed() < Duration::from_secs(120), "the worker did not solve the modes");
        std::thread::sleep(Duration::from_millis(10));
    }
    c.run_analyze();
    assert!(!c.modes_pending);
    assert_eq!(c.analysis, analyze(&c.layout));

    // An edit that copies values out of the analysis brings it up to date first.
    c.layout.room = l_room(1.53);
    c.run_analyze();
    assert!(c.modes_pending);
    c.ensure_analysis();
    assert!(!c.modes_pending);
    assert_eq!(c.analysis, analyze(&c.layout));
}

#[test]
fn a_moved_wall_panel_keeps_the_height_and_the_air_gap_that_were_set() {
    let _units = test_units::metric();
    // The ceiling slopes down from 2.6 m at the left wall to 1.5 m at the right wall.
    let room = RoomDims::slanted(4.5, 6.0, 1.5, 2.6, sph_core::room::SlopeWall::Left);
    let mut lay = sample_layout();
    lay.room = room;
    lay.clamp_into_room();
    // A 60 cm tall panel on the back wall near the high side, hung at 1.70 m, 10 cm off the wall.
    let set = RoomObject {
        h: 0.60,
        bottom: Some(1.70),
        air_gap: Some(0.10),
        ..RoomObject::sized(ObjectKind::Panel10, 0.2, 5.9, 0.60, 0.10)
    };
    lay.objects = vec![set];
    lay.clamp_into_room();
    let mut c = test_controller(lay);
    let panel = object_item(&c.layout, 0);
    let z = |c: &Controller| item_edits::panel_z(c.layout.room, &c.layout.objects[0]);
    let gap = |c: &Controller| sph_core::mounting::mounting(c.layout.room, &c.layout.objects[0]).gap;
    assert_eq!(c.layout.objects[0], set);
    assert!((z(&c).0 - 1.70).abs() < 1e-9 && (gap(&c) - 0.10).abs() < 1e-9);

    // Dragged along the wall under the low side: it hangs lower there, under the ceiling.
    let (cx, cy) = set.centre();
    for x in [1.5, 2.5, 3.8] {
        apply_item_move(&mut c.layout, panel, x, cy, false);
    }
    let low = z(&c);
    assert!(low.0 < 1.05 && low.1 < room.ceiling_height_at(3.5, 5.9), "{low:?}");
    assert_eq!((c.layout.objects[0].bottom, c.layout.objects[0].air_gap), (Some(1.70), Some(0.10)));
    assert!((gap(&c) - 0.10).abs() < 1e-9);
    // Its card shows where it hangs now.
    let cards = |c: &Controller| {
        build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
    };
    assert_eq!(cards(&c)[panel].panel_bottom_text.as_str(), units::field(low.0));
    // Dragged back, it hangs where it was set, with its gap.
    for x in [2.5, 1.5, cx] {
        apply_item_move(&mut c.layout, panel, x, cy, false);
    }
    assert_eq!(c.layout.objects[0], set);
    assert!((z(&c).0 - 1.70).abs() < 1e-9 && (gap(&c) - 0.10).abs() < 1e-9);

    // Pulled off the wall and put back: the same.
    apply_item_move(&mut c.layout, panel, cx, 3.0, false);
    assert!(sph_core::mounting::backing_wall(room, &c.layout.objects[0]).is_none() && gap(&c) == 0.0);
    apply_item_move(&mut c.layout, panel, cx, cy, false);
    assert_eq!(c.layout.objects[0], set);
    assert!((gap(&c) - 0.10).abs() < 1e-9);

    // A lower room and the old height again: the same.
    c.layout.room = RoomDims::slanted(4.5, 6.0, 1.2, 2.0, sph_core::room::SlopeWall::Left);
    c.layout.clamp_into_room();
    assert!(z(&c).0 < 1.3);
    c.layout.room = room;
    c.layout.clamp_into_room();
    assert_eq!(c.layout.objects[0], set);

    // A new width under the low side is an edit of the panel: it then hangs where it is shown.
    apply_item_move(&mut c.layout, panel, 3.8, cy, false);
    let o = c.layout.objects[0];
    let (mx, my, ..) = main_frame(room);
    let (x, y) = (units::field(o.x - mx), units::field(o.y - my));
    assert!(selection_actions::apply_position_for_item(&mut c, panel, &x, &y, "0.8", &units::field(o.d)));
    let stored = c.layout.objects[0].bottom.unwrap();
    assert!((stored - z(&c).0).abs() < 1e-9 && stored < 1.05, "{stored}");
}

#[test]
fn a_wall_panel_can_be_hung_at_any_height() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    // A 10 cm panel 1.20 m tall on the left wall, hung at the usual height: 0.50 to 1.70 m.
    lay.objects =
        vec![RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60), RoomObject::new(ObjectKind::Bed, 3.0, 4.5)];
    let mut c = test_controller(lay);
    let (panel, bed) = (object_item(&c.layout, 0), object_item(&c.layout, 1));
    let z = |c: &Controller| item_edits::panel_z(c.layout.room, &c.layout.objects[0]);
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    let cards = |c: &Controller| {
        build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
    };
    let shown = cards(&c);
    assert_eq!(shown[panel].panel_bottom_text.as_str(), "0.50");
    assert_eq!(shown[panel].panel_top_text.as_str(), format!("Top at {}", units::len(1.70)));
    assert!(shown[bed].panel_bottom_text.is_empty() && shown[bed].panel_top_text.is_empty());

    // Typing what the field shows, or something that is not a length, changes nothing.
    assert!(!selection_actions::apply_panel_bottom_for_item(&mut c, panel, "0.50"));
    assert!(!selection_actions::apply_panel_bottom_for_item(&mut c, panel, "high"));
    assert_eq!(c.layout.objects[0].bottom, None);
    // Only a wall panel has a bottom edge to set.
    assert!(!selection_actions::apply_panel_bottom_for_item(&mut c, bed, "0.30"));
    assert!(!selection_actions::apply_panel_centre_on_ear(&mut c, bed));
    assert_eq!(c.layout.objects[1].bottom, None);

    // A length with a unit, or a sum.
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "90cm"));
    assert!(near(z(&c), (0.90, 2.10)), "{:?}", z(&c));
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "0.2+0.1"));
    assert!(near(z(&c), (0.30, 1.50)), "{:?}", z(&c));
    let shown = cards(&c);
    assert_eq!(shown[panel].panel_bottom_text.as_str(), "0.30");
    assert_eq!(shown[panel].panel_top_text.as_str(), format!("Top at {}", units::len(1.50)));
    // Too high: its top stops 2 cm under the 2.6 m ceiling. Below the floor: on the floor.
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "2.4"));
    assert!(near(z(&c), (1.38, 2.58)), "{:?}", z(&c));
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "-0.5"));
    assert!(near(z(&c), (0.0, 1.20)), "{:?}", z(&c));
    // A length beyond the ceiling itself is still brought back under it, however it is written.
    for (high, low) in [("3", "-3"), ("5m", "-5m"), ("280", "-2.7"), ("12ft", "-12ft")] {
        assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, high), "{high}");
        assert!(near(z(&c), (1.38, 2.58)), "{high}: {:?}", z(&c));
        assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, low), "{low}");
        assert!(near(z(&c), (0.0, 1.20)), "{low}: {:?}", z(&c));
    }
    // Inches, written out.
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "20in"));
    assert!(near(z(&c), (0.508, 1.708)), "{:?}", z(&c));

    // A new panel height keeps the bottom edge where it was set...
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "1.2"));
    assert!(selection_actions::apply_height_for_item(&mut c, panel, "0.6"));
    assert!(near(z(&c), (1.20, 1.80)), "{:?}", z(&c));
    // ...unless the taller panel would then reach the ceiling.
    assert!(selection_actions::apply_height_for_item(&mut c, panel, "1.5"));
    assert!((c.layout.objects[0].bottom.unwrap() - 1.08).abs() < 1e-9);
    assert!(near(z(&c), (1.08, 2.58)), "{:?}", z(&c));
    // A panel hung at the usual height stays centred there.
    c.layout.objects[0].bottom = None;
    assert!(selection_actions::apply_height_for_item(&mut c, panel, "0.6"));
    assert_eq!(c.layout.objects[0].bottom, None);
    assert!(near(z(&c), (0.80, 1.40)), "{:?}", z(&c));

    // Centre on ear height: the middle of the panel at the seat's ear height.
    c.layout.seat.z = 1.25;
    assert!(selection_actions::apply_panel_centre_on_ear(&mut c, panel));
    assert!(near(z(&c), (0.95, 1.55)), "{:?}", z(&c));
    assert!(!selection_actions::apply_panel_centre_on_ear(&mut c, panel), "already there");
    // A seat too high or too low to centre on: the panel stops under the ceiling or on the floor.
    c.layout.seat.z = 2.4;
    assert!(selection_actions::apply_panel_centre_on_ear(&mut c, panel));
    assert!(near(z(&c), (1.98, 2.58)), "{:?}", z(&c));
    c.layout.seat.z = 0.2;
    assert!(selection_actions::apply_panel_centre_on_ear(&mut c, panel));
    assert!(near(z(&c), (0.0, 0.60)), "{:?}", z(&c));
    // A panel hung at the usual height that is already centred on the seat stays as it is.
    c.layout.objects[0].bottom = None;
    c.layout.seat.z = 1.10;
    assert!(!selection_actions::apply_panel_centre_on_ear(&mut c, panel));
    assert_eq!(c.layout.objects[0].bottom, None);
    // A panel too tall to centre there stands on the floor.
    c.layout.seat.z = 1.25;
    assert!(selection_actions::apply_height_for_item(&mut c, panel, "2.55"));
    assert!(selection_actions::apply_panel_bottom_for_item(&mut c, panel, "0.03"));
    assert!(selection_actions::apply_panel_centre_on_ear(&mut c, panel));
    assert!(near(z(&c), (0.0, 2.55)), "{:?}", z(&c));
    // A panel is at most as tall as the space under the ceiling, so the three numbers on its
    // card always add up: a height that would reach the ceiling is not taken.
    assert!(!selection_actions::apply_height_for_item(&mut c, panel, "2.6"));
    assert!(selection_actions::apply_height_for_item(&mut c, panel, "2.58"));
    let shown = cards(&c);
    assert_eq!(shown[panel].height_text.as_str(), "2.58");
    assert_eq!(shown[panel].panel_bottom_text.as_str(), "0.00");
    assert_eq!(shown[panel].panel_top_text.as_str(), format!("Top at {}", units::len(2.58)));
    // A panel saved taller than that shows the height it has under the ceiling.
    c.layout.objects[0].h = 2.6;
    assert_eq!(cards(&c)[panel].height_text.as_str(), "2.58");
    // Every edit leaves the layout as clamping it would.
    let mut clamped = c.layout.clone();
    clamped.clamp_into_room();
    assert_eq!(clamped.objects, c.layout.objects);
}

/// The room of [`sample_layout`] with a 10 cm panel on the left wall (object 0), a soffit
/// (object 1) and a desk (object 2).
fn treated_layout() -> Layout {
    let mut lay = sample_layout();
    let panel = RoomObject::sized(ObjectKind::Panel10, 0.0, 2.5, 0.10, 1.20);
    let soffit = lay.new_object(ObjectKind::Soffit);
    lay.objects = vec![panel, soffit, RoomObject::new(ObjectKind::Desk, 2.25, 1.6)];
    lay.clamp_into_room();
    lay
}

#[test]
fn files_saved_without_panel_types_load_and_save_unchanged() {
    // What a version without panel types wrote: no panel-type text anywhere in it.
    let saved = SavedPlanner { layout: treated_layout(), ..SavedPlanner::default() };
    let old_json = serde_json::to_string_pretty(&saved).unwrap();
    assert!(!old_json.contains("panel_type"), "{old_json}");
    let mut back: SavedPlanner = serde_json::from_str(&old_json).unwrap();
    back.sanitize();
    assert!(back.layout.panel_types.is_empty());
    assert!(back.layout.objects.iter().all(|o| o.panel_type.is_none()));
    // Once read, it is written back and read again without a change.
    let json = serde_json::to_string_pretty(&back).unwrap();
    assert!(!json.contains("panel_type"));
    let mut again: SavedPlanner = serde_json::from_str(&json).unwrap();
    again.sanitize();
    assert_eq!(again, back);
    assert_eq!(serde_json::to_string_pretty(&again).unwrap(), json);
    // The same for an exported room file.
    let file = serde_json::to_string_pretty(&LayoutFile::new(back.layout.clone())).unwrap();
    assert!(!file.contains("panel_type"));
    assert_eq!(LayoutFile::parse(&file).unwrap(), back.layout);
}

#[test]
fn panel_types_and_their_use_are_saved_with_the_layout() {
    let mut lay = treated_layout();
    let id = lay.add_panel_type("Hard board");
    assert!(lay.set_panel_type_point(id, 3, Some(0.57)) && lay.set_panel_type_point(id, 13, Some(1.09)));
    assert!(lay.set_object_panel_type(0, Some(id)));
    // planner.json and the exported room file both carry the types and which piece has one.
    let saved = SavedPlanner { layout: lay.clone(), ..SavedPlanner::default() };
    let mut back: SavedPlanner = serde_json::from_str(&serde_json::to_string_pretty(&saved).unwrap()).unwrap();
    back.sanitize();
    assert_eq!(back.layout.panel_types, lay.panel_types);
    assert_eq!(back.layout.objects[0].panel_type, Some(id));
    let file = serde_json::to_string_pretty(&LayoutFile::new(lay.clone())).unwrap();
    let loaded = LayoutFile::parse(&file).unwrap();
    assert_eq!(loaded.panel_types, lay.panel_types);
    assert_eq!(loaded.objects[0].panel_type, Some(id));
    // A file whose piece names a type that is not in it loads with the built-in values.
    let mut dangling = lay.clone();
    dangling.panel_types.clear();
    let file = serde_json::to_string(&LayoutFile::new(dangling)).unwrap();
    assert_eq!(LayoutFile::parse(&file).unwrap().objects[0].panel_type, None);
}

#[test]
fn a_treatment_card_offers_the_panel_types_and_shows_the_one_in_use() {
    let _units = test_units::metric();
    let mut c = test_controller(treated_layout());
    let (panel, soffit, desk) = (object_item(&c.layout, 0), object_item(&c.layout, 1), object_item(&c.layout, 2));
    let cards =
        |c: &Controller| build_selected_cards(&c.layout, &c.analysis, &c.selection, true, true, &HashMap::new());
    let detail = |c: &Controller| build_selection_card(&c.layout, &c.analysis, Some(panel)).detail;
    let shown = cards(&c);
    assert!(shown[panel].is_treatment && shown[soffit].is_treatment && !shown[desk].is_treatment);
    assert_eq!(shown[panel].panel_type_index, 0);
    let built_in = detail(&c);
    assert!(built_in.contains("Broadband wall absorber"), "{built_in}");

    // Two types; the second goes on the panel, and only on the panel.
    assert!(panel_types::add_panel_type(&mut c) && panel_types::add_panel_type(&mut c));
    let ids: Vec<u32> = c.layout.panel_types.iter().map(|t| t.id).collect();
    assert_eq!(c.panel_type_edit, Some(ids[1]));
    assert!(c.layout.rename_panel_type(ids[1], "Hard board"));
    let patch = panel_types::build_panel_types(&c.layout, c.panel_type_edit);
    let choices: Vec<&str> = patch.choices.iter().map(|s| s.as_str()).collect();
    assert_eq!(choices, ["Built-in", "Panel type", "Hard board"]);
    assert!(panel_types::apply_panel_type_for_item(&mut c, panel, 2));
    assert!(!panel_types::apply_panel_type_for_item(&mut c, desk, 2), "furniture has no panel type");
    assert!(!panel_types::apply_panel_type_for_item(&mut c, panel, 3), "no such entry");
    assert!(!panel_types::apply_panel_type_for_item(&mut c, 0, 1), "the seat has no panel type");
    assert_eq!(c.layout.objects[0].panel_type, Some(ids[1]));
    let shown = cards(&c);
    assert_eq!((shown[panel].panel_type_index, shown[soffit].panel_type_index), (2, 0));
    // The plan keeps the piece's own name; the card's text names the type.
    assert_eq!(shown[panel].title.as_str(), "10 cm panel");
    assert!(detail(&c).contains("Panel type: Hard board"), "{}", detail(&c));

    // Values typed for the type: 125 Hz octave = (0.57 + 0.64 + 0.84) / 3, shown as typed.
    for (i, text) in [(3, "0.57"), (4, "0,64"), (5, " 0.84 "), (10, "0.5"), (13, "1.09")] {
        assert!(panel_types::enter_panel_type_point(&mut c, ids[1], i, text), "{text}");
    }
    assert!(detail(&c).contains("0.68 @ 125 Hz · 1.09 @ 1 kHz"), "{}", detail(&c));
    let patch = panel_types::build_panel_types(&c.layout, c.panel_type_edit);
    assert_eq!((patch.edit_index, patch.edit_id, patch.edit_name.as_str()), (1, ids[1] as i32, "Hard board"));
    assert_eq!(patch.points.len(), 21);
    let point = |i: usize| (patch.points[i].label.as_str(), patch.points[i].value.as_str(), patch.points[i].required);
    assert_eq!(point(0), ("50 Hz", "", false));
    assert_eq!(point(4), ("125 Hz", "0.64", true));
    assert_eq!(point(10), ("500 Hz", "0.50", true));
    assert_eq!(point(13), ("1 kHz", "1.09", true));
    assert_eq!(point(14), ("1.25 kHz", "", false));
    assert!(patch.summary.contains("125 Hz 0.68") && patch.summary.contains("1 kHz 0.99"), "{}", patch.summary);
    assert_eq!(patch.rows[1].note.as_str(), "Used by 1 piece");
    assert_eq!(patch.rows[0].note.as_str(), "Not used");
    // The absorption line of the card follows the type (0.5 at 500 Hz, not the built-in 0.99).
    assert_ne!(detail(&c).lines().last(), built_in.lines().last());

    // Refused, with nothing changed: not a number, out of range, a required field left blank.
    let before = c.layout.clone();
    for (i, text) in [(4, "abc"), (4, "1.6"), (4, "-0.1"), (4, ""), (21, "0.5")] {
        assert!(!panel_types::enter_panel_type_point(&mut c, ids[1], i, text), "{i} {text:?}");
    }
    assert!(!panel_types::enter_panel_type_point(&mut c, 99, 4, "0.5"), "no such type");
    assert!(!c.layout.rename_panel_type(ids[1], "Panel type") && !c.layout.rename_panel_type(ids[1], " "));
    assert_eq!(c.layout, before);
    // A field that is not required can be cleared again.
    assert!(panel_types::enter_panel_type_point(&mut c, ids[1], 3, ""));
    assert_eq!(c.layout.panel_type(ids[1]).unwrap().alpha[3], None);

    // Typing a size or choosing a thickness leaves the type on the piece and its values alone.
    let typed = c.layout.panel_types.clone();
    assert!(item_ops::apply_panel_thickness(&mut c, panel, 2));
    assert!(selection_actions::apply_position_for_item(&mut c, panel, "0", "2.5", "0.05", "0.9"));
    assert_eq!(c.layout.objects[0].kind, ObjectKind::Panel5);
    assert_eq!((c.layout.objects[0].panel_type, &c.layout.panel_types), (Some(ids[1]), &typed));

    // A copy shows in the editor; deleting the type in use puts the panel back on Built-in, and
    // one undo step brings back the type and its use.
    assert!(panel_types::duplicate_panel_type(&mut c, ids[1]));
    assert_eq!(c.layout.panel_types[2].name, "Hard board copy");
    assert_eq!(c.panel_type_edit, Some(c.layout.panel_types[2].id));
    let prev = c.layout.clone();
    assert!(panel_types::delete_panel_type(&mut c, ids[1]));
    assert!(!panel_types::delete_panel_type(&mut c, ids[1]));
    assert_eq!(c.layout.objects[0].panel_type, None);
    assert_eq!(cards(&c)[panel].panel_type_index, 0);
    assert_eq!(c.panel_type_edit, Some(c.layout.panel_types[1].id), "the editor moves to the next type");
    c.push_undo_step(prev.clone());
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert_eq!(c.layout, prev);
    assert_eq!(c.layout.objects[0].panel_type, Some(ids[1]));
    // The editor shows a type that exists, or none when there is none.
    assert_eq!(panel_types::shown_panel_type(&c.layout, Some(99)), Some(ids[0]));
    assert_eq!(panel_types::build_panel_types(&sample_layout(), Some(1)).edit_index, -1);
}

#[test]
fn deleting_a_panel_type_moves_the_editor_to_one_that_is_left() {
    let mut c = test_controller(treated_layout());
    for _ in 0..3 {
        assert!(panel_types::add_panel_type(&mut c));
    }
    let ids: Vec<u32> = c.layout.panel_types.iter().map(|t| t.id).collect();
    let editor = |c: &Controller| {
        let patch = panel_types::build_panel_types(&c.layout, c.panel_type_edit);
        (patch.edit_index, patch.edit_id, patch.rows.len(), patch.points.len())
    };
    assert_eq!((c.panel_type_edit, editor(&c)), (Some(ids[2]), (2, ids[2] as i32, 3, 21)));

    // The last row: the editor shows the one before it, which is now the last.
    assert!(panel_types::delete_panel_type(&mut c, ids[2]));
    assert_eq!((c.panel_type_edit, editor(&c)), (Some(ids[1]), (1, ids[1] as i32, 2, 21)));
    // A value or a name typed for the deleted type arrives after it has gone: nothing changes.
    let before = c.layout.clone();
    assert!(!panel_types::enter_panel_type_point(&mut c, ids[2], 4, "0.5"));
    assert!(!c.layout.rename_panel_type(ids[2], "Late"));
    assert!(!panel_types::duplicate_panel_type(&mut c, ids[2]));
    assert_eq!((&c.layout, c.panel_type_edit), (&before, Some(ids[1])));

    // The first row, shown or not: the editor shows the one that took its place.
    c.panel_type_edit = Some(ids[0]);
    assert!(panel_types::delete_panel_type(&mut c, ids[0]));
    assert_eq!((c.panel_type_edit, editor(&c)), (Some(ids[1]), (0, ids[1] as i32, 1, 21)));

    // The only type: the editor shows none, and the chooser has the built-in values alone.
    assert!(panel_types::delete_panel_type(&mut c, ids[1]));
    assert_eq!((c.panel_type_edit, editor(&c)), (None, (-1, 0, 0, 0)));
    let patch = panel_types::build_panel_types(&c.layout, c.panel_type_edit);
    assert_eq!(patch.choices.len(), 1);
    assert!(!panel_types::delete_panel_type(&mut c, ids[1]));
}

#[test]
fn a_wall_panel_can_stand_off_its_wall_by_an_air_gap() {
    let _units = test_units::metric();
    let mut lay = sample_layout();
    // A 10 cm panel on the left wall, and a bed.
    lay.objects =
        vec![RoomObject::sized(ObjectKind::Panel10, 0.0, 2.0, 0.10, 0.60), RoomObject::new(ObjectKind::Bed, 3.0, 4.5)];
    let mut c = test_controller(lay);
    let room = c.layout.room;
    let (panel, bed) = (object_item(&c.layout, 0), object_item(&c.layout, 1));
    let cards = |c: &Controller| {
        build_selected_cards(&c.layout, &c.analysis, &SelectionState::default(), true, false, &HashMap::new())
    };
    let gap = |c: &Controller| c.layout.objects[0].air_gap;
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-9);
    let shown = cards(&c);
    assert_eq!(shown[panel].air_gap_text.as_str(), "0 cm");
    assert!(shown[panel].air_gap_enabled);
    assert_eq!(shown[panel].air_gap_note.as_str(), "Flush on the wall");
    assert!(shown[bed].air_gap_text.is_empty() && !shown[bed].air_gap_enabled && shown[bed].air_gap_note.is_empty());
    let flush_detail = shown[panel].detail.to_string();
    assert!(flush_detail.contains("Flush against wall") && !flush_detail.contains("Air gap"), "{flush_detail}");

    // Typing what the field shows, or something that is not a length, changes nothing.
    assert!(!selection_actions::apply_air_gap_for_item(&mut c, panel, "0 cm"));
    assert!(!selection_actions::apply_air_gap_for_item(&mut c, panel, "0.00"));
    assert!(!selection_actions::apply_air_gap_for_item(&mut c, panel, "wide"));
    // Only a wall panel has an air gap to set.
    assert!(!selection_actions::apply_air_gap_for_item(&mut c, bed, "0.10"));
    assert_eq!((gap(&c), c.layout.objects[1].air_gap), (None, None));

    // A length with a unit, a sum, metres, and a bare number of centimetres.
    let before = c.layout.clone();
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "10cm"));
    assert!(near(gap(&c), 0.10), "{:?}", gap(&c));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "10+5"));
    assert!(near(gap(&c), 0.15), "{:?}", gap(&c));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "0.2 m"));
    assert!(near(gap(&c), 0.20), "{:?}", gap(&c));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "5"));
    assert!(near(gap(&c), 0.05), "{:?}", gap(&c));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "4in"));
    assert!(near(gap(&c), 0.1016), "{:?}", gap(&c));
    // Too large: the largest there is. Negative or zero: none, which is not stored as 0.
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "2 m"));
    assert!(near(gap(&c), sph_core::planner::AIR_GAP_MAX_M), "{:?}", gap(&c));
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "-0.5"));
    assert_eq!(gap(&c), None);
    assert_eq!(c.layout, before);
    // Just above the largest, with or without a unit, is the largest too.
    for over in ["31", "35 cm", "0.5 m"] {
        assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, over), "{over}");
        assert!(near(gap(&c), sph_core::planner::AIR_GAP_MAX_M), "{over}: {:?}", gap(&c));
        assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "0"));
    }
    assert_eq!(c.layout, before);
    // A number alone is centimetres, or inches in imperial, however small it is.
    let read = |text: &str, imperial: bool| units::parse_small_in(text, 0.0, imperial).unwrap();
    for (text, imperial, m) in [
        ("0.3", false, 0.003),
        ("0.5", false, 0.005),
        ("1", false, 0.01),
        ("5", false, 0.05),
        ("30", false, 0.30),
        ("31", false, 0.31),
        ("25 mm", false, 0.025),
        ("0.125", true, 0.003175),
        ("1/8 in", true, 0.003175),
        ("0.5", true, 0.0127),
        ("1", true, 0.0254),
        ("6", true, 0.1524),
        ("10 cm", true, 0.10),
    ] {
        assert!((read(text, imperial) - m).abs() < 1e-9, "{text} {imperial}: {}", read(text, imperial));
    }
    assert!(units::parse_small_in("wide", 0.0, true).is_none());

    // The footprint stays on the wall; the card and the plan show the panel 10 cm off it.
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "10"));
    assert!(near(gap(&c), 0.10), "{:?}", gap(&c));
    assert_eq!((c.layout.objects[0].x, c.layout.objects[0].w), (0.0, 0.10));
    let shown = cards(&c);
    assert_eq!(shown[panel].air_gap_text.as_str(), "10 cm");
    assert_eq!(shown[panel].air_gap_note.as_str(), format!("Front face {} from the wall", units::short(0.20)));
    let item = build_items(&c.layout, None)[panel].clone();
    assert!((item.x - 0.05).abs() < 1e-6 && (item.gap_x - 0.10).abs() < 1e-6 && item.gap_y == 0.0);
    assert!(build_items(&c.layout, None)[bed].gap_x == 0.0);
    // Its text names the gap, and its 125 Hz figure is the one the gap gives it.
    let detail = shown[panel].detail.to_string();
    let mounted = |o: &RoomObject, types: &[sph_core::panel_type::PanelType]| {
        sph_core::mounting::material_gap(o, types, sph_core::mounting::mounting(room, o).gap).unwrap().alpha[0]
    };
    let with_gap = mounted(&c.layout.objects[0], &[]);
    let flush = sph_core::acoustics::object_material(ObjectKind::Panel10).unwrap().alpha[0];
    assert!(with_gap > flush + 0.05, "{with_gap} {flush}");
    assert!(detail.contains(&format!("Air gap of {} behind it", units::short(0.10))), "{detail}");
    assert!(detail.contains("about 33% lower in frequency"), "{detail}");
    assert!(detail.contains("On the wall") && !detail.contains("Flush against wall"), "{detail}");
    assert!(detail.contains(&format!("{with_gap:.2} @ 125 Hz")), "{detail}");
    assert!(flush_detail.contains(&format!("{flush:.2} @ 125 Hz")), "{flush_detail}");
    // A panel with a panel type: the same, on top of the type's values.
    let id = c.layout.add_panel_type("Hard board");
    for point in 0..sph_core::panel_type::PANEL_TYPE_HZ.len() {
        assert!(c.layout.set_panel_type_point(id, point, Some(0.30 + 0.03 * point as f64)));
    }
    assert!(c.layout.set_object_panel_type(0, Some(id)));
    let typed_gap = mounted(&c.layout.objects[0], &c.layout.panel_types);
    let typed_flush = c.layout.panel_types[0].octave_alpha_typed().unwrap();
    assert!(typed_gap > typed_flush[0] + 0.01, "{typed_gap} {typed_flush:?}");
    let detail = cards(&c)[panel].detail.to_string();
    assert!(detail.contains("Panel type: Hard board") && detail.contains("Air gap of"), "{detail}");
    // With a gap the thickness is more than a place: the note says so, and only then.
    assert!(detail.contains("only place it, and the thickness sets what the air gap does)"), "{detail}");
    assert!(detail.contains(&format!("{typed_gap:.2} @ 125 Hz · {:.2} @ 1 kHz", typed_flush[3])), "{detail}");
    assert!(c.layout.set_object_panel_type(0, None));

    // A gap that is not a whole centimetre is written in the notes as its field writes it.
    let ten = c.layout.clone();
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "2.5"));
    let shown = cards(&c);
    assert_eq!(shown[panel].air_gap_text.as_str(), "2.5 cm");
    assert_eq!(shown[panel].air_gap_note.as_str(), "Front face 12.5 cm from the wall");
    assert!(shown[panel].detail.contains("Air gap of 2.5 cm behind it"), "{}", shown[panel].detail);
    assert!(c.layout.set_object_panel_type(0, Some(id)));
    assert!(cards(&c)[panel].detail.contains("Air gap of 2.5 cm behind it"));
    c.layout = ten;
    assert!(!cards(&c)[panel].detail.contains("the thickness sets"));

    // One undo step takes the gap away again.
    let prev = c.layout.clone();
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "0"));
    c.push_undo_step(prev.clone());
    let current = c.layout.clone();
    c.layout = c.undo.undo(current).unwrap();
    assert!(near(gap(&c), 0.10));

    // Turned end-on to the wall it stands free: the gap stays set but has no effect, and the
    // field cannot be edited.
    assert!(selection_actions::apply_rotate_for_item(&mut c, panel));
    assert!(near(gap(&c), 0.10));
    assert!(sph_core::mounting::backing_wall(room, &c.layout.objects[0]).is_none());
    let shown = cards(&c);
    assert!(!shown[panel].air_gap_enabled);
    assert_eq!(shown[panel].air_gap_text.as_str(), "10 cm");
    assert_eq!(shown[panel].air_gap_note.as_str(), "Not on a wall");
    assert!(!shown[panel].detail.contains("Air gap"), "{}", shown[panel].detail);
    assert!(!selection_actions::apply_air_gap_for_item(&mut c, panel, "0.20"));
    let item = build_items(&c.layout, None)[panel].clone();
    assert!(item.gap_x == 0.0 && item.gap_y == 0.0);
    // Turned back and against the wall, the gap is in effect again.
    assert!(selection_actions::apply_rotate_for_item(&mut c, panel));
    c.layout.objects[0].x = 0.0;
    assert!(cards(&c)[panel].air_gap_enabled);
    assert!((build_items(&c.layout, None)[panel].gap_x - 0.10).abs() < 1e-6);

    // On the back wall the panel is drawn towards the front; in a room with no space for the
    // whole gap, as far as there is.
    c.layout.objects[0] =
        RoomObject { air_gap: Some(0.25), ..RoomObject::sized(ObjectKind::Panel5, 1.0, 5.95, 1.20, 0.05) };
    let item = build_items(&c.layout, None)[panel].clone();
    assert!(item.gap_x == 0.0 && (item.gap_y + 0.25).abs() < 1e-6, "{}", item.gap_y);
    let limit = sph_core::mounting::air_gap_limit(room, &c.layout.objects[0]);
    assert!((limit - sph_core::planner::AIR_GAP_MAX_M).abs() < 1e-9);
    assert!(selection_actions::apply_air_gap_for_item(&mut c, panel, "40cm"));
    assert!(near(gap(&c), limit));
}

/// One step of a drag of item `idx` on the plan, as the canvas does it: the pointer asks for the
/// item to be drawn with its centre at `(x, y)`, the whole of it inside the room; returns where
/// it is then drawn.
fn drag_drawn_to(lay: &mut Layout, idx: usize, x: f32, y: f32) -> (f32, f32) {
    let it = build_items(lay, None)[idx].clone();
    let (room_w, room_l) = (lay.room.width as f32, lay.room.length as f32);
    let x = x.clamp(it.width / 2.0, (room_w - it.width / 2.0).max(it.width / 2.0));
    let y = y.clamp(it.depth / 2.0, (room_l - it.depth / 2.0).max(it.depth / 2.0));
    let (px, py) = drag_place_for_drawn(lay, idx, x as f64, y as f64);
    apply_item_move(lay, idx, px as f32 as f64, py as f32 as f64, false);
    let it = build_items(lay, None)[idx].clone();
    (it.x + it.gap_x, it.y + it.gap_y)
}

#[test]
fn a_panel_with_an_air_gap_stays_under_the_pointer_while_it_is_dragged() {
    const IN: f32 = 0.0254;
    let run = |gap: f32, step: f32| {
        let mut lay = sample_layout();
        let room = lay.room;
        let (w, l) = (room.width as f32, room.length as f32);
        let (t, len) = (0.10_f32, 0.60_f32);
        for wall in [Wall::Left, Wall::Right, Wall::Front, Wall::Back] {
            // The centre of a panel standing `off` in front of the wall.
            let centre = |off: f32, along: f32| match wall {
                Wall::Left => (off + t / 2.0, along),
                Wall::Right => (w - off - t / 2.0, along),
                Wall::Front => (along, off + t / 2.0),
                Wall::Back => (along, l - off - t / 2.0),
            };
            let side = matches!(wall, Wall::Left | Wall::Right);
            let (cx, cy) = centre(0.0, 2.0);
            let (pw, pd) = if side { (t, len) } else { (len, t) };
            let panel = RoomObject::sized(
                ObjectKind::Panel10,
                (cx - pw / 2.0) as f64,
                (cy - pd / 2.0) as f64,
                pw as f64,
                pd as f64,
            );
            lay.objects = vec![RoomObject { air_gap: Some(gap as f64), ..panel }];
            let idx = object_item(&lay, 0);
            let backing = |lay: &Layout| sph_core::mounting::backing_wall(room, &lay.objects[0]);
            let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 2e-6 && (a.1 - b.1).abs() < 2e-6;
            let dist = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs().max((a.1 - b.1).abs());
            assert_eq!(backing(&lay), Some(wall));

            // Pressed where it is drawn, the gap off the wall, and slid along the wall: it is
            // drawn under the pointer, and stays mounted with its footprint on the wall.
            for along in [2.0, 2.4, 1.1, 3.0] {
                let at = drag_drawn_to(&mut lay, idx, centre(gap, along).0, centre(gap, along).1);
                assert!(close(at, centre(gap, along)), "{wall:?} {along}: {at:?}");
                assert_eq!(backing(&lay), Some(wall));
                let foot = lay.objects[0].centre();
                assert!(close((foot.0 as f32, foot.1 as f32), centre(0.0, along)), "{wall:?} {along}: {foot:?}");
            }
            // Pulled 5 cm further into the room it follows the pointer and stands free there.
            let at = drag_drawn_to(&mut lay, idx, centre(gap + 0.05, 3.0).0, centre(gap + 0.05, 3.0).1);
            assert!(close(at, centre(gap + 0.05, 3.0)), "{wall:?}: {at:?}");
            assert_eq!(backing(&lay), None);
            let foot = lay.objects[0].centre();
            assert!(close((foot.0 as f32, foot.1 as f32), at), "{wall:?}: {foot:?}");

            // Out into the room and back against the wall in small steps: it is drawn under the
            // pointer all the way to where it is the gap off the wall, stays there while the
            // pointer goes on to the wall, and never moves further than the pointer does.
            let steps = (0.5 / step) as usize;
            let offs = (0..=steps).map(|i| i as f32 * step);
            let mut last = drag_drawn_to(&mut lay, idx, centre(0.0, 3.0).0, centre(0.0, 3.0).1);
            assert!(close(last, centre(gap, 3.0)), "{wall:?}: {last:?}");
            for off in offs.clone().chain(offs.rev()) {
                let at = drag_drawn_to(&mut lay, idx, centre(off, 3.0).0, centre(off, 3.0).1);
                assert!(close(at, centre(off.max(gap), 3.0)), "{wall:?} {off}: {at:?}");
                assert!(dist(at, last) <= step + 2e-6, "{wall:?} {off}: from {last:?} to {at:?}");
                last = at;
            }
            assert_eq!(backing(&lay), Some(wall));
            let foot = lay.objects[0].centre();
            assert!(close((foot.0 as f32, foot.1 as f32), centre(0.0, 3.0)), "{wall:?}: {foot:?}");
        }
        // The seat, a speaker, and a panel without a gap go where the pointer asks.
        lay.objects[0].air_gap = None;
        for idx in [0, 1, object_item(&lay, 0)] {
            assert_eq!(drag_place_for_drawn(&lay, idx, 1.3, 0.07), (1.3, 0.07));
        }
        assert_eq!(drag_place_for_drawn(&lay, item_count(&lay), 1.3, 0.07), (1.3, 0.07));
    };
    {
        let _units = test_units::metric();
        run(0.10, 0.002);
    }
    // A gap of 3 inches, the pointer moving an eighth of an inch at a time.
    let _units = test_units::imperial();
    run(3.0 * IN, IN / 8.0);
}

#[test]
fn files_saved_without_an_air_gap_load_and_save_unchanged() {
    // What a version without the air gap wrote: no such text anywhere in it.
    let saved = SavedPlanner { layout: treated_layout(), ..SavedPlanner::default() };
    let old_json = serde_json::to_string_pretty(&saved).unwrap();
    assert!(!old_json.contains("air_gap"), "{old_json}");
    let mut back: SavedPlanner = serde_json::from_str(&old_json).unwrap();
    back.sanitize();
    assert!(back.layout.objects.iter().all(|o| o.air_gap.is_none()));
    assert_eq!(back.layout.objects, saved.layout.objects);
    // Once read, it is written back and read again without a change.
    let json = serde_json::to_string_pretty(&back).unwrap();
    assert!(!json.contains("air_gap"));
    let mut again: SavedPlanner = serde_json::from_str(&json).unwrap();
    again.sanitize();
    assert_eq!(again, back);
    assert_eq!(serde_json::to_string_pretty(&again).unwrap(), json);
    let file = serde_json::to_string_pretty(&LayoutFile::new(back.layout.clone())).unwrap();
    assert!(!file.contains("air_gap"));
    assert_eq!(LayoutFile::parse(&file).unwrap(), back.layout);

    // A gap is saved with its panel, in planner.json and in an exported room file.
    let mut lay = treated_layout();
    lay.objects[0].air_gap = Some(0.10);
    let saved = SavedPlanner { layout: lay.clone(), ..SavedPlanner::default() };
    let json = serde_json::to_string_pretty(&saved).unwrap();
    assert!(json.contains("\"air_gap\": 0.1"), "{json}");
    let mut back: SavedPlanner = serde_json::from_str(&json).unwrap();
    back.sanitize();
    assert_eq!(back.layout.objects, lay.objects);
    assert_eq!(back.layout.objects[0].air_gap, Some(0.10));
    assert_eq!(back.layout.objects[1].air_gap, None);
    let json = serde_json::to_string_pretty(&back).unwrap();
    let file = serde_json::to_string_pretty(&LayoutFile::new(lay.clone())).unwrap();
    assert_eq!(LayoutFile::parse(&file).unwrap().objects[0].air_gap, Some(0.10));

    // A gap out of its range in a file is brought into it on loading; none or less is no gap.
    for (written, read) in
        [("0.9", Some(sph_core::planner::AIR_GAP_MAX_M)), ("-0.2", None), ("0.0", None), ("null", None)]
    {
        let edited = json.replace("\"air_gap\": 0.1", &format!("\"air_gap\": {written}"));
        let mut back: SavedPlanner = serde_json::from_str(&edited).unwrap();
        back.sanitize();
        assert_eq!(back.layout.objects[0].air_gap, read, "{written}");
    }
}

#[test]
fn saved_speakers_taken_away_by_a_layout_switch_load_cleaned() {
    let lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Surround51)
        .with_speaker_preset(LayoutPreset::Stereo);
    assert_eq!(lay.set_aside.len(), 4);
    let saved = SavedPlanner { layout: lay, ..SavedPlanner::default() };
    let mut json: serde_json::Value = serde_json::to_value(&saved).unwrap();
    // A hand-edited file: too many remembered speakers, one sub with a wild gain.
    let list = json["layout"]["set_aside"].as_array_mut().unwrap();
    let extra = list[0].clone();
    list.extend(std::iter::repeat_n(extra, sph_core::planner::SET_ASIDE_MAX));
    json["layout"]["set_aside"][1]["speaker"]["sub_tune"]["gain_db"] = serde_json::json!(500.0);
    let mut back: SavedPlanner = serde_json::from_value(json).unwrap_or_else(|e| panic!("{e}"));
    back.sanitize();
    assert_eq!(back.layout.set_aside.len(), sph_core::planner::SET_ASIDE_MAX);
    assert!(back.layout.set_aside.iter().all(|s| s.speaker.sub_tune.gain_db.abs() < 100.0));
    // Switching back after loading still brings the centre, sub and surrounds back.
    let five = back.layout.with_speaker_preset(LayoutPreset::Surround51);
    assert_eq!(five.speakers.len(), 6);
}

#[test]
fn a_layout_switch_keeps_the_same_items_selected() {
    let mut stereo = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    stereo.objects = vec![RoomObject::new(ObjectKind::Sofa, 2.25, 4.5), RoomObject::new(ObjectKind::Rug, 2.25, 3.0)];
    // Stereo: seat 0, L 1, R 2, sofa 3, rug 4. Select the sofa, the rug and R, the sofa last.
    let mut sel = SelectionState::single(2);
    sel.toggle_item(4);
    sel.toggle_item(3);
    sel.toggle_collapsed(4);

    let five = stereo.with_speaker_preset(LayoutPreset::Surround51);
    sel.remap(&item_map_after_speaker_switch(&stereo, &five));
    let sofa = object_item(&five, 0);
    let rug = object_item(&five, 1);
    assert_eq!(five.objects[0].kind, ObjectKind::Sofa);
    assert_eq!(sel.primary(), Some(sofa));
    assert_eq!(five.speakers[sel.items()[0] - 1], stereo.speakers[1]);
    assert_eq!(&sel.items()[1..], &[rug, sofa]);
    assert!(sel.is_collapsed(rug));

    // Back to stereo: the extra speakers go; a selected centre is dropped, the rest follow.
    sel.toggle_item(3);
    assert_eq!(five.speakers[2].role, sph_core::channels::Role::Center);
    let back = five.with_speaker_preset(LayoutPreset::Stereo);
    sel.remap(&item_map_after_speaker_switch(&five, &back));
    assert_eq!(sel.items(), &[2, 4, 3]);
    assert_eq!(sel.primary(), Some(3), "the centre was primary, so the last remaining item is");
    assert!(sel.is_collapsed(4));
}

#[test]
fn deleting_several_items_notes_how_many_and_that_ctrl_z_undoes_it() {
    assert_eq!(selection_actions::multi_delete_note(0), None);
    assert_eq!(selection_actions::multi_delete_note(1), None, "one item needs no note");
    assert_eq!(selection_actions::multi_delete_note(2).as_deref(), Some("Deleted 2 items (Ctrl+Z to undo)."));
    assert_eq!(selection_actions::multi_delete_note(27).as_deref(), Some("Deleted 27 items (Ctrl+Z to undo)."));
}

#[test]
fn reset_asks_first_only_when_it_would_remove_or_reset_something() {
    let fresh = Layout::default();
    assert_eq!(confirm::reset_warning(&fresh, &fresh), None, "a default room resets at once");

    // Other settings alone do not ask.
    let mut tuned = fresh.clone();
    tuned.crossover_hz = 100.0;
    assert_eq!(confirm::reset_warning(&tuned, &fresh), None);

    let mut furnished = fresh.clone();
    for k in 0..27 {
        furnished.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 0.5 + 0.1 * k as f64));
    }
    assert_eq!(
        confirm::reset_warning(&furnished, &fresh).as_deref(),
        Some("This removes 27 objects (Ctrl+Z to undo).")
    );

    let mut one = fresh.clone();
    one.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    one.room = RoomDims::new(5.0, 7.0, 2.6);
    assert_eq!(
        confirm::reset_warning(&one, &fresh).as_deref(),
        Some("This removes 1 object and resets the room (Ctrl+Z to undo).")
    );

    let mut moved = fresh.clone();
    moved.room = RoomDims::new(5.0, 7.0, 2.6);
    moved.speakers[0].pos.x += 0.3;
    moved.seat.y -= 0.4;
    assert_eq!(
        confirm::reset_warning(&moved, &fresh).as_deref(),
        Some("This resets the room, the speakers and the seat (Ctrl+Z to undo).")
    );

    // Wall panels alone ask too, and are named with the objects.
    let mut paneled = fresh.clone();
    for k in 0..8 {
        paneled.panels.push(sph_core::planner::Panel {
            wall: Wall::Left,
            at: 0.5 + 0.6 * k as f64,
            width: 0.6,
            coord: None,
        });
    }
    assert_eq!(
        confirm::reset_warning(&paneled, &fresh).as_deref(),
        Some("This removes 8 wall panels (Ctrl+Z to undo).")
    );
    paneled.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    paneled.seat.y -= 0.4;
    assert_eq!(
        confirm::reset_warning(&paneled, &fresh).as_deref(),
        Some("This removes 1 object and 8 wall panels, and resets the seat (Ctrl+Z to undo).")
    );

    // A changed floor covering alone asks too (Reset puts back the hard floor).
    let mut carpeted = fresh.clone();
    carpeted.set_floor_covering(sph_core::floor_covering::FloorCovering::Carpet);
    assert_eq!(confirm::reset_warning(&carpeted, &fresh).as_deref(), Some("This resets the room (Ctrl+Z to undo)."));
}

#[test]
fn import_asks_first_unless_the_room_is_the_default_one() {
    let fresh = Layout::default();
    let imported = Layout::preset(RoomDims::new(5.0, 7.0, 2.6), LayoutPreset::Stereo);
    assert_eq!(confirm::import_warning(&fresh, &imported, "room.json"), None, "a default room is replaced at once");

    let mut furnished = fresh.clone();
    furnished.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    furnished.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 2.0));
    assert_eq!(
        confirm::import_warning(&furnished, &imported, "room.json").as_deref(),
        Some("Importing room.json replaces the current room, including its 2 objects (Ctrl+Z to undo).")
    );
    assert_eq!(confirm::import_warning(&furnished, &furnished, "room.json"), None, "nothing would change");

    let mut moved = fresh.clone();
    moved.seat.y -= 0.4;
    assert_eq!(
        confirm::import_warning(&moved, &imported, "room.json").as_deref(),
        Some("Importing room.json replaces the current room, its speakers and its seat (Ctrl+Z to undo).")
    );

    let mut paneled = fresh.clone();
    paneled.panels.push(sph_core::planner::Panel { wall: Wall::Back, at: 2.0, width: 0.6, coord: None });
    assert_eq!(
        confirm::import_warning(&paneled, &imported, "room.json").as_deref(),
        Some("Importing room.json replaces the current room, including its 1 wall panel (Ctrl+Z to undo).")
    );
}

/// An empty folder of its own under the system's temporary folder.
fn fresh_temp_folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sph-startup-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn startup_load_backs_up_a_good_room_file_and_opens_the_default_room_without_one() {
    let dir = fresh_temp_folder("good");
    let path = dir.join("planner.json");
    let backup = dir.join("planner.backup.json");

    // No file yet: the default room, no message and no backup.
    let (s, note) = SavedPlanner::load_at_startup_from(&path);
    assert!(s.layout.objects.is_empty() && s.show_intro);
    assert!(note.is_none());
    assert!(!backup.exists());

    let mut layout = sample_layout();
    layout.objects.push(RoomObject::new(ObjectKind::Panel5, 0.1, 1.0));
    let saved = SavedPlanner { layout, map_freq: 52.0, show_intro: false, ..SavedPlanner::default() };
    saved.save_to(&path).unwrap();
    let (s, note) = SavedPlanner::load_at_startup_from(&path);
    assert!(note.is_none());
    assert_eq!(s.layout.objects.len(), 1);
    assert!((s.map_freq - 52.0).abs() < 1e-9 && !s.show_intro);
    assert_eq!(std::fs::read(&backup).unwrap(), std::fs::read(&path).unwrap(), "the backup is a copy of the file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn startup_load_keeps_an_unreadable_room_file_and_the_backup_aside() {
    let dir = fresh_temp_folder("unreadable");
    let path = dir.join("planner.json");
    let backup = dir.join("planner.backup.json");
    let good = SavedPlanner { layout: sample_layout(), ..SavedPlanner::default() };
    good.save_to(&backup).unwrap();
    std::fs::write(&path, "{ \"layout\": [not json").unwrap();

    let (s, note) = SavedPlanner::load_at_startup_from(&path);
    let note = note.expect("a message about the unreadable file");
    assert!(s.layout.objects.is_empty() && s.show_intro, "the default room opens");
    let kept = dir.join("planner.unreadable.json");
    let earlier = dir.join("planner.earlier.json");
    assert_eq!(note.kept.as_deref(), Some(kept.as_path()));
    assert_eq!(note.earlier.as_deref(), Some(earlier.as_path()));
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{ \"layout\": [not json");
    assert_eq!(std::fs::read(&earlier).unwrap(), std::fs::read(&backup).unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"layout\": [not json", "loading leaves the file as it is");
    let text = note.message();
    assert!(text.starts_with("The default room is open instead."));
    assert!(!text.contains("could not be read"), "the title already says that");
    assert!(text.contains(&kept.display().to_string()));
    assert!(text.contains(&earlier.display().to_string()) && text.contains("Import"));

    // A second unreadable start numbers the copies instead of overwriting the first ones.
    std::fs::write(&path, [0xff_u8, 0xfe, 0x00]).unwrap();
    let (_, note) = SavedPlanner::load_at_startup_from(&path);
    let note = note.unwrap();
    assert_eq!(note.kept.as_deref(), Some(dir.join("planner.unreadable-2.json").as_path()));
    assert_eq!(note.earlier.as_deref(), Some(dir.join("planner.earlier-2.json").as_path()));
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{ \"layout\": [not json", "the first copy is unchanged");
    assert_eq!(std::fs::read(dir.join("planner.unreadable-2.json")).unwrap(), [0xff_u8, 0xfe, 0x00]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_unreadable_room_message_says_when_the_file_could_not_be_kept() {
    let note = storage::UnreadableRoom { kept: None, earlier: None };
    let text = note.message();
    assert!(text.contains("could not be copied aside"));
    assert!(!text.contains("Import"));
}
