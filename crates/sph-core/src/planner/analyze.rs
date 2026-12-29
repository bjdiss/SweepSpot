//! Top-level layout analysis combining modal bass, SBIR, stereo image, reflections, and tips.

use super::*;
use std::f64::consts::PI;

/// True if [`analyze`] can run without first solving for the room's modes: the room is a box
/// with a flat ceiling and no bay/notch, or its modes were solved before and are still cached.
/// Otherwise the first [`analyze`] for this room shape and size solves them; [`prepare_analyze`]
/// does that part (and warms the cached [`RoomKernel`]) on a worker thread.
pub fn analyze_ready(layout: &Layout) -> bool {
    ModalModel::is_ready(safe_room(layout.room), MODAL_MAX_HZ, SPEED_OF_SOUND)
}

/// Solve and cache the room modes (and [`RoomKernel`]) [`analyze`] needs for `layout`, so that
/// [`analyze_ready`] returns true for this room shape and size.
pub fn prepare_analyze(layout: &Layout) {
    let grid = BassGrid::for_limits(layout.rating_limits);
    let _ = RoomKernel::for_layout(safe_room(layout.room), layout, &grid);
}

/// Analyse a layout. Called on discrete edits and drag release.
pub fn analyze(layout: &Layout) -> Analysis {
    analyze_inner(layout, SubEvalMode::FullAuto, None)
}

/// Fast live-drag analysis: reuses the cached `RoomKernel`, uses fast subwoofer alignment, and
/// holds the current crossover frequency (`crossover_hint_hz`) instead of re-searching the full
/// auto-crossover grid on every pointer move.
pub fn analyze_drag(layout: &Layout, crossover_hint_hz: Option<f64>) -> Analysis {
    analyze_inner(layout, SubEvalMode::AlignFast, crossover_hint_hz)
}

/// Fast score-only evaluation for previewing tip-action payoffs without rebuilding modes,
/// per-component curves, or tips (reuses the cached `RoomKernel`).
pub(super) fn quick_overall_score(layout: &Layout, crossover_hint_hz: f64) -> f64 {
    if layout.speakers.iter().all(|s| s.disabled) {
        return 0.0;
    }
    let room = safe_room(layout.room);
    let seat = room.clamp(layout.seat, 0.05);
    let grid = BassGrid::for_limits(layout.rating_limits);
    let kernel = RoomKernel::for_layout(room, layout, &grid);
    let (pts_arr, n_pts) = layout_points(room, layout);
    let target_db = grid.target_curve(layout.bass_shelf_db);
    let sub_res = planner_sub::eval_bass_for_layout_with_hint(
        &kernel,
        layout,
        &pts_arr[..n_pts],
        &target_db,
        &grid,
        SubEvalMode::AlignFast,
        Some(crossover_hint_hz),
    );
    let eff_xo = sub_res.effective_crossover_hz;
    let obstacles = direct_obstacles(room, &layout.objects);
    let image_01 = find_lr(&layout.speakers)
        .map(|(li, ri)| image_from_lr(room, seat, layout.speakers[li].pos, layout.speakers[ri].pos, &obstacles).0);
    let los_01 = direct_los_factor(room, seat, &layout.speakers, |i| layout.speakers[i].pos, &obstacles);
    let (_, boundary_01) = eval_boundaries(layout, room, seat, effective_boundary_band(layout, eff_xo));
    let refl_cache = ReflectionCache::new(room, layout);
    let reflections_01 = refl_cache.eval(layout, &obstacles, seat, |i| layout.speakers[i].pos);
    combine_overall(sub_res.bass_01, sub_res.consistency_01, image_01, boundary_01, reflections_01, los_01)
}

fn eval_boundaries(
    layout: &Layout,
    room: RoomDims,
    seat: Point3,
    b_band: Option<(f64, f64)>,
) -> (Vec<Boundary>, Option<f64>) {
    let mut boundaries = Vec::new();
    let mut bq_sum = 0.0;
    if let Some((b_lo, b_hi)) = b_band {
        let lr_rear_is_x = speakers_rear_is_x(&layout.speakers, |i| layout.speakers[i].pos);
        for (idx, sp) in layout.speakers.iter().enumerate() {
            if sp.is_active_main() {
                let (wall, distance_m) = nearest_wall(room, sp.pos);
                let (side, end, floor_m, is_ceiling) = loading_surfaces(room, sp.pos, sp.bass_z());
                let rear_is_x = rear_is_x_for_role(sp.role, lr_rear_is_x);
                let src = BoundarySource::from_speaker_facing(sp, layout.wall_construction, rear_is_x)
                    .with_ceiling(is_ceiling);
                let power = boundary_power_in_band_for(side.1, end.1, floor_m, b_lo, b_hi, src);
                bq_sum += boundary_q_with(power.quality, sp.bass_pos(), seat, b_lo, b_hi);
                let floor_hz = floor_bounce_hz(sp.bass_pos(), seat);
                boundaries.push(Boundary {
                    speaker: idx,
                    wall,
                    distance_m,
                    side,
                    end,
                    floor_m,
                    dip_hz: power.dip_hz,
                    dip_db: power.dip_db,
                    ripple_db: power.ripple_db,
                    floor_hz,
                    baffle_step_hz: baffle_step_hz(sp.width()),
                });
            }
        }
    }
    let boundary_01 = (!boundaries.is_empty()).then_some(bq_sum / boundaries.len() as f64);
    (boundaries, boundary_01)
}

fn analyze_inner(layout: &Layout, eval_mode: SubEvalMode, crossover_hint_hz: Option<f64>) -> Analysis {
    let room = safe_room(layout.room);
    let seat = room.clamp(layout.seat, 0.05);
    let grid = BassGrid::for_limits(layout.rating_limits);
    let kernel = RoomKernel::for_layout(room, layout, &grid);

    let (pts_arr, n_pts) = layout_points(room, layout);
    let pts = &pts_arr[..n_pts];
    let target_db = grid.target_curve(layout.bass_shelf_db);

    let sub_res = planner_sub::eval_bass_for_layout_with_hint(
        &kernel,
        layout,
        pts,
        &target_db,
        &grid,
        eval_mode,
        crossover_hint_hz,
    );
    let (bass_01, rough_db, consistency_01, area_db) =
        (sub_res.bass_01, sub_res.rough_db, sub_res.consistency_01, sub_res.area_db);
    let eff_xo = sub_res.effective_crossover_hz;

    // Normalise curve so its mean over 40–160 Hz is 0 dB.
    let has_active = layout.speakers.iter().any(|s| !s.disabled);
    let nr = grid.norm_range.clone();
    let norm_mean = if !has_active || nr.is_empty() {
        0.0
    } else {
        area_db[nr.clone()].iter().sum::<f64>() / (nr.end - nr.start) as f64
    };
    let curve: Vec<(f64, f64)> =
        grid.out.iter().zip(&area_db).map(|(&f, &db)| (f, if !has_active { 0.0 } else { db - norm_mean })).collect();
    let seat_spread = has_active.then_some(sub_res.seat_spread_raw).flatten().map(|(lo, hi)| {
        let lo_v = grid.out.iter().zip(&lo).map(|(&f, &db)| (f, db - norm_mean)).collect();
        let hi_v = grid.out.iter().zip(&hi).map(|(&f, &db)| (f, db - norm_mean)).collect();
        (lo_v, hi_v)
    });
    let bass_components = planner_bass::compute_planner_components(
        &kernel,
        layout,
        pts,
        eff_xo,
        &sub_res.alignments,
        &target_db,
        norm_mean,
        &grid,
    );
    let target_curve: Vec<(f64, f64)> = grid.out.iter().zip(&target_db).map(|(&f, &db)| (f, db)).collect();

    let obstacles = direct_obstacles(room, &layout.objects);
    let lr_eval = find_lr(&layout.speakers)
        .map(|(li, ri)| image_from_lr(room, seat, layout.speakers[li].pos, layout.speakers[ri].pos, &obstacles));
    let image_01 = lr_eval.map(|(q, _, _)| q);
    let stereo_angle_deg = lr_eval.map(|(_, a, _)| a);
    let distance_diff_m = lr_eval.map(|(_, _, d)| d);
    let los_01 = direct_los_factor(room, seat, &layout.speakers, |i| layout.speakers[i].pos, &obstacles);

    let occluded: Vec<OccludedSpeaker> = layout
        .speakers
        .iter()
        .enumerate()
        .filter(|(_, sp)| sp.is_active_main())
        .filter_map(|(idx, sp)| {
            let (_, occ) = eval_direct_path(room, sp.pos, seat, &obstacles);
            occ.map(|(by_object, loss_db)| OccludedSpeaker { speaker: idx, by_object, loss_db })
        })
        .collect();

    let reflections = compute_reflections(
        room,
        seat,
        &layout.speakers,
        &layout.panels,
        &layout.objects,
        &layout.panel_types,
        &obstacles,
        false,
    );
    let end_reflections = compute_reflections(
        room,
        seat,
        &layout.speakers,
        &layout.panels,
        &layout.objects,
        &layout.panel_types,
        &obstacles,
        true,
    );
    let floor_reflections =
        compute_floor_reflections(room, seat, &layout.speakers, &layout.objects, layout.floor_covering);
    let ceiling_reflections =
        compute_ceiling_reflections(room, seat, &layout.speakers, &layout.objects, &layout.panel_types, &obstacles);

    let b_band = effective_boundary_band(layout, eff_xo);
    let (boundaries, boundary_01) = eval_boundaries(layout, room, seat, b_band);
    let refl_cache = ReflectionCache::new(room, layout);
    let reflections_01 = refl_cache.eval(layout, &obstacles, seat, |i| layout.speakers[i].pos);
    let has_sub = layout.speakers.iter().any(PlannedSpeaker::is_active_sub);
    let bass_band = bass_01.and_then(|_| grid.bass_band(has_sub));

    let has_active = layout.speakers.iter().any(|s| !s.disabled);
    let scores = if !has_active {
        Scores::default()
    } else {
        Scores {
            overall: combine_overall(bass_01, consistency_01, image_01, boundary_01, reflections_01, los_01),
            bass: bass_01.map_or(0.0, |b| b * 100.0),
            bass_band,
            consistency: consistency_01.map(|c| c * 100.0),
            image: image_01.map(|i| i * 100.0),
            boundary: boundary_01.map_or(if b_band.is_some() { 100.0 } else { 0.0 }, |b| b * 100.0),
            boundary_available: boundary_01.is_some(),
            reflections: reflections_01.map(|r| r * 100.0),
            rough_db,
        }
    };

    let modes: Vec<RoomMode> = kernel
        .model
        .lowest_mode_indices(8)
        .into_iter()
        .map(|mi| {
            let m = kernel.model.modes[mi];
            let hz = m.omega / (2.0 * PI);
            RoomMode {
                hz,
                n: m.n,
                label: kernel.model.mode_label(mi),
                at_seat: kernel.model.mode_strength_at(mi, &seat),
                t60_s: kernel.model.mode_t60_at(mi),
            }
        })
        .collect();

    let mut tips = build_tips(
        layout,
        room,
        eff_xo,
        &scores,
        &curve,
        &target_curve,
        stereo_angle_deg,
        distance_diff_m,
        &boundaries,
        &reflections,
        &floor_reflections,
        &ceiling_reflections,
        &occluded,
    );
    if eval_mode == SubEvalMode::FullAuto {
        tip_actions::attach_payoff_deltas(layout, scores.overall, eff_xo, &mut tips);
    }

    let eff_rt60 = crate::treatment::effective_lf_rt60(&kernel.model);
    let schroeder_hz = 2000.0 * (eff_rt60 / room.volume()).sqrt();
    Analysis {
        scores,
        curve,
        bass_components,
        seat_spread,
        target_curve,
        stereo_angle_deg,
        distance_diff_m,
        reflections,
        end_reflections,
        floor_reflections,
        ceiling_reflections,
        occluded,
        boundaries,
        modes,
        schroeder_hz,
        effective_crossover_hz: eff_xo,
        sub_alignments: sub_res.alignments,
        sub_align_rms_before_db: sub_res.rms_before_db,
        sub_align_eff_before_db: sub_res.efficiency_before_db,
        sub_align_eff_after_db: sub_res.efficiency_after_db,
        tips,
    }
}

// ---------------------------------------------------------------------------
// Public API: heatmap
