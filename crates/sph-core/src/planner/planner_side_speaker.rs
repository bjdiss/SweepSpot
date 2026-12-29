//! Vertical cross-section heatmap for moving a speaker (and optional mirror partner).

use super::in_side_slice;
use crate::planner::heatmap_speaker::add_weighted_loaded;
use crate::planner::*;

struct ClassPrecomp {
    cls_axis: Dir,
    n_pts: usize,
    fixed: FixedPressures,
    b_sp_re: Vec<f64>,
    b_sp_im: Vec<f64>,
    b_mir: Option<(Vec<f64>, Vec<f64>)>,
}

struct SideSpeakerCtx<'a> {
    layout: &'a Layout,
    room: RoomDims,
    room_walls: &'a [WallSegment],
    kernel: &'a RoomKernel,
    grid: &'a BassGrid,
    seat: Point3,
    axis: SideAxis,
    slice: f64,
    index: usize,
    sp: PlannedSpeaker,
    partner: Option<usize>,
    mir_sp: Option<PlannedSpeaker>,
    maxis: Dir,
    mseat: Point3,
    n_modes: usize,
    mf: usize,
    sp_bass: BassRole,
    mir_bass: BassRole,
    same_mir: bool,
    both_groups: bool,
    n_mains: usize,
    has_sub: bool,
    b_band: Option<(f64, f64)>,
    fixed_bq_sum: [f64; 2],
    total_non_sub: usize,
    lr_idx: Option<(usize, usize)>,
    obstacles: &'a [DirectObstacle],
    refl: &'a ReflectionCache,
    target_db: &'a [f64; OUT_POINTS],
}

struct CellScratch {
    w_sp: Vec<f64>,
    w_mir: Vec<f64>,
    pt_pw: [f64; FINE_POINTS],
    area_pw: [f64; FINE_POINTS],
    pt_curves: [[f64; OUT_POINTS]; 5],
}

impl CellScratch {
    fn new(n_modes: usize) -> Self {
        Self {
            w_sp: vec![0.0; n_modes],
            w_mir: vec![0.0; n_modes],
            pt_pw: [0.0; FINE_POINTS],
            area_pw: [0.0; FINE_POINTS],
            pt_curves: [[0.0; OUT_POINTS]; 5],
        }
    }
}

fn build_transfer_matrix(
    kernel: &RoomKernel,
    rcv_shapes: &[Vec<f64>],
    n_modes: usize,
    g_filt: &[Complex64; FINE_POINTS],
) -> (Vec<f64>, Vec<f64>) {
    let mf = n_modes * FINE_POINTS;
    let mut b_re = vec![0.0; rcv_shapes.len() * mf];
    let mut b_im = vec![0.0; rcv_shapes.len() * mf];
    for (pi, rcv) in rcv_shapes.iter().enumerate() {
        let base = pi * mf;
        for (mi, &wr) in rcv.iter().enumerate() {
            if wr == 0.0 {
                continue;
            }
            let off = base + mi * FINE_POINTS;
            let dr = &mut b_re[off..off + FINE_POINTS];
            let di = &mut b_im[off..off + FINE_POINTS];
            for (fi, &g) in g_filt.iter().enumerate() {
                let kr = kernel.k_re[fi * n_modes + mi] * wr;
                let ki = kernel.k_im[fi * n_modes + mi] * wr;
                dr[fi] += kr * g.re - ki * g.im;
                di[fi] += kr * g.im + ki * g.re;
            }
        }
    }
    (b_re, b_im)
}

#[allow(clippy::too_many_arguments)]
fn precompute_class(
    ctx: &SideSpeakerCtx<'_>,
    cls: u8,
    b_roles: &[BassRole],
    g_main: &[Complex64; FINE_POINTS],
    g_sub: &[Complex64; FINE_POINTS],
    g_sp: &[Complex64; FINE_POINTS],
    g_mir: &[Complex64; FINE_POINTS],
    tunes: &[SubTune],
) -> ClassPrecomp {
    let n_modes = ctx.n_modes;
    let cls_axis = DIRS8[cls as usize];
    let (pts_arr, n_pts) = listening_points(ctx.room, ctx.seat, ctx.layout.area, cls_axis);
    let pts = &pts_arr[..n_pts];

    let mut rcv_shapes = vec![vec![0.0; n_modes]; n_pts];
    for (pi, &pt) in pts.iter().enumerate() {
        ctx.kernel.model.shapes_into(&pt, &mut rcv_shapes[pi]);
    }

    let fixed = compute_fixed_pressures_for_layout(
        ctx.layout,
        ctx.room,
        ctx.room_walls,
        cls_axis,
        b_roles,
        ctx.index,
        ctx.partner,
        &rcv_shapes,
        ctx.kernel,
        ctx.grid,
        g_main,
        g_sub,
        tunes,
    );

    let (b_sp_re, b_sp_im) = build_transfer_matrix(ctx.kernel, &rcv_shapes, n_modes, g_sp);
    let b_mir =
        (ctx.mir_sp.is_some() && !ctx.same_mir).then(|| build_transfer_matrix(ctx.kernel, &rcv_shapes, n_modes, g_mir));
    ClassPrecomp { cls_axis, n_pts, fixed, b_sp_re, b_sp_im, b_mir }
}

fn eval_side_speaker_cell(
    ctx: &SideSpeakerCtx<'_>,
    pre: &ClassPrecomp,
    seat_w: &[f64; 5],
    u: f64,
    z: f64,
    sc: &mut CellScratch,
) -> f64 {
    if ctx.n_mains == 0 && !ctx.has_sub {
        return 0.0;
    }
    let (x, y) = ctx.axis.xy(ctx.slice, u);
    let p_new = Point3::new(x, y, z);
    let probe = ctx.sp.at_pos(p_new);
    let sp_bz = probe.bass_z();
    let p_mir = ctx.mir_sp.map(|_| reflect(ctx.mseat, ctx.maxis, p_new));
    let mir_bz = ctx.mir_sp.zip(p_mir).map(|(m, pm)| m.at_pos(pm).bass_z());

    let (p_sp_bass, sp_load) = if ctx.sp.role.is_sub() {
        let pos = speaker_bass_pos_in(ctx.room, ctx.room_walls, pre.cls_axis, &probe);
        let gap = sub_driver_wall_gap_in(ctx.room, ctx.room_walls, pre.cls_axis, &probe).1;
        let load = (gap < sub_driver_free_gap_m(probe.depth()))
            .then(|| std::array::from_fn(|fi| sub_wall_loading_factor(ctx.grid.fine[fi], probe.depth(), gap)));
        (pos, load)
    } else {
        (Point3::new(x, y, sp_bz), None)
    };

    let p_mir_bass = p_mir.zip(mir_bz).map(|(pm, bz)| {
        if let Some(m) = ctx.mir_sp.filter(|m| m.role.is_sub()) {
            speaker_bass_pos_in(ctx.room, ctx.room_walls, pre.cls_axis, &m.at_pos(pm))
        } else {
            Point3::new(pm.x, pm.y, bz)
        }
    });

    let align_dt = if ctx.both_groups && ctx.layout.sub_use_delay {
        sub_align_dt_by(ctx.seat, &ctx.layout.speakers, |idx| {
            if idx == ctx.index {
                p_sp_bass
            } else if Some(idx) == ctx.partner {
                p_mir_bass.unwrap()
            } else {
                speaker_bass_pos_in(ctx.room, ctx.room_walls, pre.cls_axis, &ctx.layout.speakers[idx])
            }
        })
    } else {
        0.0
    };

    let clamped_sp_bz =
        p_sp_bass.z.clamp(0.02, (ctx.room.ceiling_height_at(p_sp_bass.x, p_sp_bass.y) - 0.02).max(0.02));
    ctx.kernel.model.shapes_into(&Point3::new(p_sp_bass.x, p_sp_bass.y, clamped_sp_bz), &mut sc.w_sp);
    if let Some(pmb) = p_mir_bass {
        let pmc = ctx.room.clamp(pmb, 0.02);
        ctx.kernel.model.shapes_into(&pmc, &mut sc.w_mir);
        if ctx.same_mir {
            for (a, &b) in sc.w_sp.iter_mut().zip(&sc.w_mir) {
                *a += b;
            }
        }
    }

    let (b_mir_re, b_mir_im): (&[f64], &[f64]) =
        pre.b_mir.as_ref().map_or((&pre.b_sp_re, &pre.b_sp_im), |(r, i)| (r.as_slice(), i.as_slice()));
    let mf = ctx.mf;

    sc.area_pw.fill(0.0);
    for pi in 0..pre.n_pts {
        if ctx.both_groups {
            let mut m_re = pre.fixed.main_re[pi];
            let mut m_im = pre.fixed.main_im[pi];
            let mut s_re = pre.fixed.sub_re[pi];
            let mut s_im = pre.fixed.sub_im[pi];
            if ctx.sp_bass != BassRole::None {
                let (dr, di) =
                    if ctx.sp_bass == BassRole::Sub { (&mut s_re, &mut s_im) } else { (&mut m_re, &mut m_im) };
                add_weighted_loaded(
                    &pre.b_sp_re[pi * mf..(pi + 1) * mf],
                    &pre.b_sp_im[pi * mf..(pi + 1) * mf],
                    &sc.w_sp,
                    sp_load.as_ref(),
                    dr,
                    di,
                );
            }
            if p_mir.is_some() && !ctx.same_mir && ctx.mir_bass != BassRole::None {
                let (dr, di) =
                    if ctx.mir_bass == BassRole::Sub { (&mut s_re, &mut s_im) } else { (&mut m_re, &mut m_im) };
                add_weighted(&b_mir_re[pi * mf..(pi + 1) * mf], &b_mir_im[pi * mf..(pi + 1) * mf], &sc.w_mir, dr, di);
            }
            combine_aligned_power(&m_re, &m_im, &s_re, &s_im, &ctx.grid.fine, align_dt, &mut sc.pt_pw);
        } else {
            let mut p_re = if ctx.n_mains > 0 { pre.fixed.main_re[pi] } else { pre.fixed.sub_re[pi] };
            let mut p_im = if ctx.n_mains > 0 { pre.fixed.main_im[pi] } else { pre.fixed.sub_im[pi] };
            if ctx.sp_bass != BassRole::None {
                add_weighted_loaded(
                    &pre.b_sp_re[pi * mf..(pi + 1) * mf],
                    &pre.b_sp_im[pi * mf..(pi + 1) * mf],
                    &sc.w_sp,
                    sp_load.as_ref(),
                    &mut p_re,
                    &mut p_im,
                );
            }
            if p_mir.is_some() && !ctx.same_mir && ctx.mir_bass != BassRole::None {
                add_weighted(
                    &b_mir_re[pi * mf..(pi + 1) * mf],
                    &b_mir_im[pi * mf..(pi + 1) * mf],
                    &sc.w_mir,
                    &mut p_re,
                    &mut p_im,
                );
            }
            for f in 0..FINE_POINTS {
                sc.pt_pw[f] = p_re[f] * p_re[f] + p_im[f] * p_im[f];
            }
        }
        let w_pt = seat_w[pi];
        for f in 0..FINE_POINTS {
            sc.area_pw[f] += sc.pt_pw[f] * w_pt;
        }
        if pre.n_pts > 1 {
            sc.pt_curves[pi] = smooth_sixth_oct(&sc.pt_pw);
        }
    }

    let (bass_01, _, consistency_01, _) = score_from_powers(
        &sc.area_pw,
        &sc.pt_curves[..pre.n_pts],
        &seat_w[..pre.n_pts],
        ctx.layout.eq,
        ctx.target_db,
        ctx.has_sub,
        ctx.grid,
    );
    let pos_of = |idx: usize| -> Point3 {
        if idx == ctx.index {
            p_new
        } else if Some(idx) == ctx.partner {
            p_mir.unwrap()
        } else {
            ctx.layout.speakers[idx].pos
        }
    };
    let image_01 =
        ctx.lr_idx.map(|(li, ri)| image_from_lr(ctx.room, ctx.seat, pos_of(li), pos_of(ri), ctx.obstacles).0);
    let los_01 = direct_los_factor(ctx.room, ctx.seat, &ctx.layout.speakers, pos_of, ctx.obstacles);
    let boundary_01 = if let (Some((b_lo, b_hi)), true) = (ctx.b_band, ctx.total_non_sub > 0) {
        let rear_is_x = speakers_rear_is_x(&ctx.layout.speakers, pos_of);
        let mut bsum = ctx.fixed_bq_sum[usize::from(rear_is_x)];
        if ctx.sp.is_active_main() {
            bsum += speaker_boundary_q_for(
                ctx.room,
                p_new,
                sp_bz,
                ctx.seat,
                b_lo,
                b_hi,
                BoundarySource::from_speaker_facing(
                    &ctx.sp,
                    ctx.layout.wall_construction,
                    rear_is_x_for_role(ctx.sp.role, rear_is_x),
                ),
            );
        }
        if let (Some(m), Some(pm), Some(mbz)) = (ctx.mir_sp, p_mir, mir_bz) {
            if m.is_active_main() {
                bsum += speaker_boundary_q_for(
                    ctx.room,
                    pm,
                    mbz,
                    ctx.seat,
                    b_lo,
                    b_hi,
                    BoundarySource::from_speaker_facing(
                        &m,
                        ctx.layout.wall_construction,
                        rear_is_x_for_role(m.role, rear_is_x),
                    ),
                );
            }
        }
        Some(bsum / ctx.total_non_sub as f64)
    } else {
        None
    };
    let fits = p_mir.map_or(1.0, |pm| {
        let out = (-ctx.room.signed_wall_distance_xy(pm.x, pm.y)).max(0.0);
        ramp(out, 0.0, 0.5)
    });
    let reflections_01 = ctx.refl.eval(ctx.layout, ctx.obstacles, ctx.seat, pos_of);
    combine_overall(bass_01, consistency_01, image_01, boundary_01, reflections_01, los_01) / 100.0 * fits
}

#[allow(clippy::too_many_arguments)]
pub(super) fn side_heatmap_speaker(
    layout: &Layout,
    room: RoomDims,
    axis: SideAxis,
    slice: f64,
    index: usize,
    mirror: bool,
    us: &[f64],
    zs: &[f64],
    cancel: &AtomicBool,
) -> Option<Heatmap> {
    let nx = us.len();
    let ny = zs.len();
    let kind = MapKind::Speaker { index, mirror };
    let Some(&sp) = layout.speakers.get(index) else {
        return Some(Heatmap { kind, nx, ny, values: vec![f64::NAN; nx * ny], phase: None, best: None, current: None });
    };

    let grid = BassGrid::for_limits(layout.rating_limits);
    let kernel = RoomKernel::for_layout(room, layout, &grid);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let seat = room.clamp(layout.seat, 0.05);
    let partner = if mirror { layout.mirror_of(index) } else { None };
    let mir_sp = partner.map(|p| layout.speakers[p]);
    let maxis = layout.mirror_axis();
    let mseat = layout.seat;
    let n_modes = kernel.model.modes.len();
    let (b_roles, n_mains, n_subs) = bass_roles(&layout.speakers);
    let sp_bass = b_roles[index];
    let mir_bass = partner.map_or(BassRole::None, |p| b_roles[p]);

    let (eff_xo, tunes) = resolved_sub_state_with_kernel(room, layout, &kernel, &grid);
    let mut g_main = [Complex64::new(0.0, 0.0); FINE_POINTS];
    let mut g_sub = [Complex64::new(0.0, 0.0); FINE_POINTS];
    let g_zero = [Complex64::new(0.0, 0.0); FINE_POINTS];
    for (fi, &f) in grid.fine.iter().enumerate() {
        let (gm, gs) = super::calibration::source_factors_for_cal(
            layout.calibration.as_ref(),
            f,
            n_mains,
            n_subs,
            eff_xo,
            layout.crossover_mode,
            0.0,
        );
        g_main[fi] = gm;
        g_sub[fi] = gs;
    }
    let sp_filter = |r: BassRole, idx: usize| -> [Complex64; FINE_POINTS] {
        match r {
            BassRole::Main => g_main,
            BassRole::Sub => {
                let tune = tunes[idx];
                std::array::from_fn(|fi| g_sub[fi] * tune.factor(grid.fine[fi]))
            }
            BassRole::None => g_zero,
        }
    };
    let g_sp = sp_filter(sp_bass, index);
    let g_mir = partner.map_or(g_zero, |p| sp_filter(mir_bass, p));

    let mut col_class = vec![u8::MAX; nx];
    for (i, &u) in us.iter().enumerate() {
        let (x, y) = axis.xy(slice, u);
        if !room.contains_xy(x, y) {
            continue;
        }
        let p_new = Point3::new(x, y, sp.pos.z);
        let p_mir = reflect(mseat, maxis, p_new);
        let face = listener_facing_by(seat, &layout.speakers, |k| {
            if k == index {
                p_new
            } else if Some(k) == partner {
                p_mir
            } else {
                layout.speakers[k].pos
            }
        });
        col_class[i] = snap8_index(face) as u8;
    }

    let b_band = effective_boundary_band(layout, eff_xo);
    let mut fixed_bq_sum = [0.0; 2];
    let mut total_non_sub = 0usize;
    if let Some((b_lo, b_hi)) = b_band {
        for (idx, s) in layout.speakers.iter().enumerate() {
            if s.is_active_main() {
                total_non_sub += 1;
                if idx != index && Some(idx) != partner {
                    for rear_is_x in [false, true] {
                        fixed_bq_sum[usize::from(rear_is_x)] += speaker_boundary_q_for(
                            room,
                            s.pos,
                            s.bass_z(),
                            seat,
                            b_lo,
                            b_hi,
                            BoundarySource::from_speaker_facing(
                                s,
                                layout.wall_construction,
                                rear_is_x_for_role(s.role, rear_is_x),
                            ),
                        );
                    }
                }
            }
        }
    }
    let obstacles = direct_obstacles(room, &layout.objects);
    let refl = ReflectionCache::new(room, layout);
    let target_db = grid.target_curve(layout.bass_shelf_db);
    let room_walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    let ctx = SideSpeakerCtx {
        layout,
        room,
        room_walls: &room_walls,
        kernel: &kernel,
        grid: &grid,
        seat,
        axis,
        slice,
        index,
        sp,
        partner,
        mir_sp,
        maxis,
        mseat,
        n_modes,
        mf: n_modes * FINE_POINTS,
        sp_bass,
        mir_bass,
        same_mir: mir_sp.is_some_and(|m| !sp.role.is_sub() && !m.role.is_sub()) && mir_bass == sp_bass,
        both_groups: n_mains > 0 && n_subs > 0,
        n_mains,
        has_sub: n_subs > 0,
        b_band,
        fixed_bq_sum,
        total_non_sub,
        lr_idx: find_lr(&layout.speakers),
        obstacles: &obstacles,
        refl: &refl,
        target_db: &target_db,
    };

    let n_threads = crate::threads::sim_worker_count(ny);
    let chunk_rows = ny.div_ceil(n_threads);
    let mut values = vec![f64::NAN; nx * ny];

    for cls in 0..8u8 {
        if !col_class.contains(&cls) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let pre = precompute_class(&ctx, cls, &b_roles, &g_main, &g_sub, &g_sp, &g_mir, &tunes);
        let seat_w = crate::seat_weights::normalize(layout.seat_weights, pre.n_pts);
        let col_class_ref = &col_class;
        let ctx_ref = &ctx;
        let pre_ref = &pre;

        std::thread::scope(|scope| {
            for (chunk_idx, chunk) in values.chunks_mut(chunk_rows * nx).enumerate() {
                let j_start = chunk_idx * chunk_rows;
                let rows_in_chunk = chunk.len() / nx;
                scope.spawn(move || {
                    crate::threads::lower_current_thread_priority();
                    let mut sc = CellScratch::new(ctx_ref.n_modes);
                    for local_j in 0..rows_in_chunk {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let z = zs[j_start + local_j];
                        let row = &mut chunk[local_j * nx..(local_j + 1) * nx];
                        for (i, &u) in us.iter().enumerate() {
                            let (x, y) = axis.xy(slice, u);
                            if col_class_ref[i] != cls || !in_side_slice(room, x, y, z) {
                                continue;
                            }
                            row[i] = eval_side_speaker_cell(ctx_ref, pre_ref, &seat_w, u, z, &mut sc);
                        }
                    }
                });
            }
        });
    }

    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let current = Some(eval_overall_with_kernel_full(layout, &kernel, &grid) / 100.0);
    Some(Heatmap { kind, nx, ny, values, phase: None, best: None, current })
}
