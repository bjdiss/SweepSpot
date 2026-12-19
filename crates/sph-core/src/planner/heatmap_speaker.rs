//! Fast separable speaker-placement heatmap (single, mirrored L/R pair, and subwoofers).

use super::heatmap_speaker_general::SpeakerMapSetup;
use super::*;
use crate::room::{Point3, RoomDims};
use std::sync::atomic::{AtomicBool, Ordering};

/// How the mirrored partner's position depends on the map cell, for a separable evaluation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MirrorGeom {
    /// Axis along y: partner x from the column, y = the row's y.
    Columns,
    /// Axis along x: partner x = the column's x, y from the row.
    Rows,
    /// Diagonal axis: partner x from the row, partner y from the column.
    Diagonal,
}

/// Collapse `B[nx][ny][f]` over `nx` with weights `cos_x` into `D[ny][f]`.
#[inline]
pub(super) fn collapse_x(
    b_re: &[f64],
    b_im: &[f64],
    nx_count: usize,
    ny_count: usize,
    cos_x: &[f64],
    d_re: &mut [f64],
    d_im: &mut [f64],
) {
    d_re.fill(0.0);
    d_im.fill(0.0);
    for (kx, &cx) in cos_x[..nx_count].iter().enumerate() {
        for ky in 0..ny_count {
            let src_off = (kx * ny_count + ky) * FINE_POINTS;
            let src_re = &b_re[src_off..src_off + FINE_POINTS];
            let src_im = &b_im[src_off..src_off + FINE_POINTS];
            let dst_re = &mut d_re[ky * FINE_POINTS..(ky + 1) * FINE_POINTS];
            let dst_im = &mut d_im[ky * FINE_POINTS..(ky + 1) * FINE_POINTS];
            for f in 0..FINE_POINTS {
                dst_re[f] += cx * src_re[f];
                dst_im[f] += cx * src_im[f];
            }
        }
    }
}

/// `p += Σ_k w[k] · C[k][f]`.
#[inline]
pub(super) fn add_weighted(
    c_re: &[f64],
    c_im: &[f64],
    w: &[f64],
    p_re: &mut [f64; FINE_POINTS],
    p_im: &mut [f64; FINE_POINTS],
) {
    for (k, &wk) in w.iter().enumerate() {
        let sr = &c_re[k * FINE_POINTS..(k + 1) * FINE_POINTS];
        let si = &c_im[k * FINE_POINTS..(k + 1) * FINE_POINTS];
        for f in 0..FINE_POINTS {
            p_re[f] += wk * sr[f];
            p_im[f] += wk * si[f];
        }
    }
}

pub(super) fn add_weighted_loaded(
    c_re: &[f64],
    c_im: &[f64],
    w: &[f64],
    load: Option<&[Complex64; FINE_POINTS]>,
    p_re: &mut [f64; FINE_POINTS],
    p_im: &mut [f64; FINE_POINTS],
) {
    let Some(ld) = load else {
        add_weighted(c_re, c_im, w, p_re, p_im);
        return;
    };
    let mut sr = [0.0; FINE_POINTS];
    let mut si = [0.0; FINE_POINTS];
    add_weighted(c_re, c_im, w, &mut sr, &mut si);
    for f in 0..FINE_POINTS {
        let l = ld[f];
        p_re[f] += sr[f] * l.re - si[f] * l.im;
        p_im[f] += sr[f] * l.im + si[f] * l.re;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn eval_speaker_area_power(
    setup: &SpeakerMapSetup,
    n_pts: usize,
    include_mir: bool,
    fixed: &FixedPressures,
    sp_re: &[f64],
    sp_im: &[f64],
    sp_stride: usize,
    w_sp: &[f64],
    sp_load: Option<&[Complex64; FINE_POINTS]>,
    mir_re: &[f64],
    mir_im: &[f64],
    mir_stride: usize,
    w_mir: &[f64],
    fine_freqs: &[f64; FINE_POINTS],
    align_dt: f64,
    seat_w: &[f64; 5],
    pt_pw: &mut [f64; FINE_POINTS],
    area_pw: &mut [f64; FINE_POINTS],
    pt_curves: &mut [[f64; OUT_POINTS]; 5],
) {
    area_pw.fill(0.0);
    for pi in 0..n_pts {
        if setup.both_groups {
            let mut m_re = fixed.main_re[pi];
            let mut m_im = fixed.main_im[pi];
            let mut s_re = fixed.sub_re[pi];
            let mut s_im = fixed.sub_im[pi];
            if setup.sp_bass != BassRole::None {
                let (dst_re, dst_im) =
                    if setup.sp_bass == BassRole::Sub { (&mut s_re, &mut s_im) } else { (&mut m_re, &mut m_im) };
                add_weighted_loaded(
                    &sp_re[pi * sp_stride..(pi + 1) * sp_stride],
                    &sp_im[pi * sp_stride..(pi + 1) * sp_stride],
                    w_sp,
                    sp_load,
                    dst_re,
                    dst_im,
                );
            }
            if include_mir {
                let (md_re, md_im) =
                    if setup.mir_bass == BassRole::Sub { (&mut s_re, &mut s_im) } else { (&mut m_re, &mut m_im) };
                add_weighted(
                    &mir_re[pi * mir_stride..(pi + 1) * mir_stride],
                    &mir_im[pi * mir_stride..(pi + 1) * mir_stride],
                    w_mir,
                    md_re,
                    md_im,
                );
            }
            combine_aligned_power(&m_re, &m_im, &s_re, &s_im, fine_freqs, align_dt, pt_pw);
        } else {
            let mut p_re = if setup.n_mains > 0 { fixed.main_re[pi] } else { fixed.sub_re[pi] };
            let mut p_im = if setup.n_mains > 0 { fixed.main_im[pi] } else { fixed.sub_im[pi] };
            if setup.sp_bass != BassRole::None {
                add_weighted_loaded(
                    &sp_re[pi * sp_stride..(pi + 1) * sp_stride],
                    &sp_im[pi * sp_stride..(pi + 1) * sp_stride],
                    w_sp,
                    sp_load,
                    &mut p_re,
                    &mut p_im,
                );
            }
            if include_mir {
                add_weighted(
                    &mir_re[pi * mir_stride..(pi + 1) * mir_stride],
                    &mir_im[pi * mir_stride..(pi + 1) * mir_stride],
                    w_mir,
                    &mut p_re,
                    &mut p_im,
                );
            }
            for f in 0..FINE_POINTS {
                pt_pw[f] = p_re[f] * p_re[f] + p_im[f] * p_im[f];
            }
        }
        let w_pt = seat_w[pi];
        for f in 0..FINE_POINTS {
            area_pw[f] += pt_pw[f] * w_pt;
        }
        if n_pts > 1 {
            pt_curves[pi] = smooth_sixth_oct(pt_pw);
        }
    }
}

struct SeparableColTables {
    geom: MirrorGeom,
    mir_col_count: usize,
    shared_rows: bool,
    cos_x_slots: [Vec<f64>; 3],
    cos_mcol: Vec<f64>,
    cos_sum: Vec<f64>,
}

fn build_separable_col_tables(
    setup: &SpeakerMapSetup,
    room: RoomDims,
    kernel: &RoomKernel,
    xs: &[f64],
) -> SeparableColTables {
    let nx = xs.len();
    let nx_count = kernel.nx_count;
    let ny_count = kernel.ny_count;
    let geom = if setup.maxis.0 == 0.0 {
        MirrorGeom::Columns
    } else if setup.maxis.1 == 0.0 {
        MirrorGeom::Rows
    } else {
        MirrorGeom::Diagonal
    };

    let mut cos_x0 = vec![0.0; nx * nx_count];
    let mut cos_x_neg = Vec::new();
    let mut cos_x_pos = Vec::new();
    if setup.sp.role.is_sub() {
        let half = 0.5 * setup.sp.depth();
        let hi_x = (room.width - 0.005).max(0.005);
        cos_x_neg.resize(nx * nx_count, 0.0);
        cos_x_pos.resize(nx * nx_count, 0.0);
        for (i, &x) in xs.iter().enumerate() {
            let sl = i * nx_count..(i + 1) * nx_count;
            kernel.model.eval_x_into(x.clamp(0.005, hi_x), setup.sp_bass_z, &mut cos_x0[sl.clone()]);
            kernel.model.eval_x_into((x - half).clamp(0.005, hi_x), setup.sp_bass_z, &mut cos_x_neg[sl.clone()]);
            kernel.model.eval_x_into((x + half).clamp(0.005, hi_x), setup.sp_bass_z, &mut cos_x_pos[sl]);
        }
    } else {
        for (i, &x) in xs.iter().enumerate() {
            kernel.model.eval_x_into(x, setup.sp_bass_z, &mut cos_x0[i * nx_count..(i + 1) * nx_count]);
        }
    }
    let mir_col_count = if geom == MirrorGeom::Diagonal { ny_count } else { nx_count };
    let mut cos_mcol = vec![0.0; if setup.partner.is_some() { nx * mir_col_count } else { 0 }];
    if setup.partner.is_some() {
        let y0 = setup.mseat.y;
        for (i, &x) in xs.iter().enumerate() {
            let pm = setup.partner_at(x, y0);
            let dst = &mut cos_mcol[i * mir_col_count..(i + 1) * mir_col_count];
            match geom {
                MirrorGeom::Columns => kernel.model.eval_x_into(pm.x, setup.mir_bass_z, dst),
                MirrorGeom::Rows if setup.same_mir => dst.copy_from_slice(&cos_x0[i * nx_count..(i + 1) * nx_count]),
                MirrorGeom::Rows => kernel.model.eval_x_into(x, setup.mir_bass_z, dst),
                MirrorGeom::Diagonal => kernel.model.eval_y_into(pm.y, setup.mir_bass_z, dst),
            }
        }
    }

    let shared_rows = setup.partner.is_some() && setup.same_mir && geom == MirrorGeom::Columns;
    let mut cos_sum = vec![0.0; if shared_rows { nx * nx_count } else { 0 }];
    for (k, v) in cos_sum.iter_mut().enumerate() {
        *v = cos_x0[k] + cos_mcol[k];
    }

    SeparableColTables {
        geom,
        mir_col_count,
        shared_rows,
        cos_x_slots: [cos_x0, cos_x_neg, cos_x_pos],
        cos_mcol,
        cos_sum,
    }
}

fn build_separable_source_b(
    kernel: &RoomKernel,
    rcv_shapes: &[Vec<f64>],
    z: f64,
    g_filt: &[Complex64; FINE_POINTS],
) -> (Vec<f64>, Vec<f64>) {
    let n_modes = kernel.model.modes.len();
    let xy_f = kernel.nx_count * kernel.ny_count * FINE_POINTS;
    let mut tz_loc = vec![0.0; kernel.nz_count];
    kernel.model.eval_z_into(z, &mut tz_loc);
    let mut b_re = vec![0.0; rcv_shapes.len() * xy_f];
    let mut b_im = vec![0.0; rcv_shapes.len() * xy_f];
    for (pi, rcv) in rcv_shapes.iter().enumerate() {
        let base = pi * xy_f;
        for (mi, m) in kernel.model.modes.iter().enumerate() {
            let wr = rcv[mi] * tz_loc[m.n[2] as usize];
            if wr == 0.0 {
                continue;
            }
            let off = base + (m.n[0] as usize * kernel.ny_count + m.n[1] as usize) * FINE_POINTS;
            let dr = &mut b_re[off..off + FINE_POINTS];
            let di = &mut b_im[off..off + FINE_POINTS];
            for fi in 0..FINE_POINTS {
                let kr = kernel.k_re[fi * n_modes + mi] * wr;
                let ki = kernel.k_im[fi * n_modes + mi] * wr;
                let g = g_filt[fi];
                dr[fi] += kr * g.re - ki * g.im;
                di[fi] += kr * g.im + ki * g.re;
            }
        }
    }
    (b_re, b_im)
}

struct SeparableChunkCtx<'a> {
    cls: u8,
    layout: &'a Layout,
    room: RoomDims,
    setup: &'a SpeakerMapSetup,
    cols: &'a SeparableColTables,
    kernel: &'a RoomKernel,
    grid: &'a BassGrid,
    class: &'a [u8],
    xs: &'a [f64],
    ys: &'a [f64],
    n_pts: usize,
    include_mir: bool,
    fixed: &'a FixedPressures,
    b_sp_re: &'a [f64],
    b_sp_im: &'a [f64],
    b_mir_re: &'a [f64],
    b_mir_im: &'a [f64],
}

fn eval_separable_chunk(ctx: &SeparableChunkCtx<'_>, j_start: usize, chunk: &mut [f64], cancel: &AtomicBool) {
    crate::threads::lower_current_thread_priority();
    let nx = ctx.xs.len();
    let rows_in_chunk = chunk.len() / nx;
    let nx_count = ctx.kernel.nx_count;
    let ny_count = ctx.kernel.ny_count;
    let xy_f = nx_count * ny_count * FINE_POINTS;
    let nx_f = nx_count * FINE_POINTS;
    let mir_f = ctx.cols.mir_col_count * FINE_POINTS;
    let setup = ctx.setup;
    let cols = ctx.cols;
    let n_pts = ctx.n_pts;

    let cls_axis = DIRS8[ctx.cls as usize];
    let is_sub = setup.sp.role.is_sub();
    let sp_slot_len = n_pts * nx_f;
    let n_y_slots = if is_sub { 3 } else { 1 };
    let half_d = 0.5 * setup.sp.depth();
    let hi_y = (ctx.room.length - 0.005).max(0.005);

    let mut cos_y = vec![0.0; ny_count];
    let mut cos_row = vec![0.0; nx_count.max(ny_count)];
    let mut c_sp_re = vec![0.0; n_y_slots * sp_slot_len];
    let mut c_sp_im = vec![0.0; n_y_slots * sp_slot_len];
    let mut c_mir_re = vec![0.0; if setup.partner.is_some() { n_pts * mir_f } else { 0 }];
    let mut c_mir_im = vec![0.0; if setup.partner.is_some() { n_pts * mir_f } else { 0 }];

    let mut pt_pw = [0.0; FINE_POINTS];
    let mut area_pw = [0.0; FINE_POINTS];
    let mut pt_curves = [[0.0; OUT_POINTS]; 5];
    let seat_w = crate::seat_weights::normalize(ctx.layout.seat_weights, n_pts);

    for local_j in 0..rows_in_chunk {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let j = j_start + local_j;
        let y = ctx.ys[j];
        let row = &mut chunk[local_j * nx..(local_j + 1) * nx];
        let row_class = &ctx.class[j * nx..(j + 1) * nx];
        if !row_class.contains(&ctx.cls) {
            continue;
        }

        let y_vals = if is_sub {
            [y.clamp(0.005, hi_y), (y - half_d).clamp(0.005, hi_y), (y + half_d).clamp(0.005, hi_y)]
        } else {
            [y, y, y]
        };
        for (slot, &yv) in y_vals[..n_y_slots].iter().enumerate() {
            ctx.kernel.model.eval_y_into(yv, setup.sp_bass_z, &mut cos_y);
            let slot_off = slot * sp_slot_len;
            for pi in 0..n_pts {
                collapse_y(
                    &ctx.b_sp_re[pi * xy_f..(pi + 1) * xy_f],
                    &ctx.b_sp_im[pi * xy_f..(pi + 1) * xy_f],
                    nx_count,
                    ny_count,
                    &cos_y,
                    &mut c_sp_re[slot_off + pi * nx_f..slot_off + (pi + 1) * nx_f],
                    &mut c_sp_im[slot_off + pi * nx_f..slot_off + (pi + 1) * nx_f],
                );
            }
        }
        if setup.partner.is_some() && !cols.shared_rows {
            let pm = setup.partner_at(setup.mseat.x, y);
            match cols.geom {
                MirrorGeom::Columns => ctx.kernel.model.eval_y_into(y, setup.mir_bass_z, &mut cos_row),
                MirrorGeom::Rows => ctx.kernel.model.eval_y_into(pm.y, setup.mir_bass_z, &mut cos_row),
                MirrorGeom::Diagonal => ctx.kernel.model.eval_x_into(pm.x, setup.mir_bass_z, &mut cos_row),
            }
            for pi in 0..n_pts {
                let src_re = &ctx.b_mir_re[pi * xy_f..(pi + 1) * xy_f];
                let src_im = &ctx.b_mir_im[pi * xy_f..(pi + 1) * xy_f];
                let dst_re = &mut c_mir_re[pi * mir_f..(pi + 1) * mir_f];
                let dst_im = &mut c_mir_im[pi * mir_f..(pi + 1) * mir_f];
                if cols.geom == MirrorGeom::Diagonal {
                    collapse_x(src_re, src_im, nx_count, ny_count, &cos_row, dst_re, dst_im);
                } else {
                    collapse_y(src_re, src_im, nx_count, ny_count, &cos_row, dst_re, dst_im);
                }
            }
        }

        for (i, &x) in ctx.xs.iter().enumerate() {
            if row_class[i] != ctx.cls {
                continue;
            }
            let p_new = Point3::new(x, y, setup.sp.pos.z);
            let p_mir = setup.mir_sp.map(|_| setup.partner_at(x, y));
            let (x_slot, y_slot, p_sp_bass, sp_load) = if is_sub {
                let probe = PlannedSpeaker { pos: p_new, ..setup.sp };
                let facing = sub_facing_wall_in(ctx.room, &setup.room_walls, cls_axis, &probe);
                let (xs_i, ys_i) = match facing {
                    Wall::Left => (1usize, 0usize),
                    Wall::Right => (2, 0),
                    Wall::Front => (0, 1),
                    Wall::Back => (0, 2),
                };
                let (pos, load) = setup.moved_bass_state(ctx.room, cls_axis, p_new, &ctx.grid.fine);
                (xs_i, ys_i, pos, load)
            } else {
                (0, 0, Point3::new(x, y, setup.sp_bass_z), None)
            };
            let align_dt = setup.align_dt(ctx.layout, ctx.room, cls_axis, p_sp_bass, p_mir);
            let w_sp = if cols.shared_rows {
                &cols.cos_sum[i * nx_count..(i + 1) * nx_count]
            } else {
                &cols.cos_x_slots[x_slot][i * nx_count..(i + 1) * nx_count]
            };
            let sp_slice = y_slot * sp_slot_len..(y_slot + 1) * sp_slot_len;
            let w_mir = if setup.partner.is_some() {
                &cols.cos_mcol[i * cols.mir_col_count..(i + 1) * cols.mir_col_count]
            } else {
                &[]
            };
            eval_speaker_area_power(
                setup,
                n_pts,
                ctx.include_mir,
                ctx.fixed,
                &c_sp_re[sp_slice.clone()],
                &c_sp_im[sp_slice],
                nx_f,
                w_sp,
                sp_load.as_ref(),
                &c_mir_re,
                &c_mir_im,
                mir_f,
                w_mir,
                &ctx.grid.fine,
                align_dt,
                &seat_w,
                &mut pt_pw,
                &mut area_pw,
                &mut pt_curves,
            );
            let fits = p_mir.map_or(1.0, |pm| {
                let out = (-pm.x).max(pm.x - ctx.room.width).max(-pm.y).max(pm.y - ctx.room.length);
                ramp(out, 0.0, 0.5)
            });
            row[i] = setup.score_cell(
                ctx.layout,
                ctx.room,
                ctx.grid,
                p_new,
                p_mir,
                &area_pw,
                &pt_curves[..n_pts],
                &seat_w[..n_pts],
                fits,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_separable_class(
    cls: u8,
    layout: &Layout,
    room: RoomDims,
    setup: &SpeakerMapSetup,
    cols: &SeparableColTables,
    kernel: &RoomKernel,
    grid: &BassGrid,
    class: &[u8],
    xs: &[f64],
    ys: &[f64],
    values: &mut [f64],
    cancel: &AtomicBool,
) {
    let nx = xs.len();
    let ny = ys.len();
    let n_modes = kernel.model.modes.len();
    let cls_axis = DIRS8[cls as usize];
    let (pts_arr, n_pts) = listening_points(room, setup.seat, layout.area, cls_axis);
    let mut tx = vec![0.0; kernel.nx_count];
    let mut ty = vec![0.0; kernel.ny_count];
    let mut tz = vec![0.0; kernel.nz_count];

    let mut rcv_shapes = vec![vec![0.0; n_modes]; n_pts];
    for (pi, &pt) in pts_arr[..n_pts].iter().enumerate() {
        kernel.shapes_into(pt, &mut rcv_shapes[pi], &mut tx, &mut ty, &mut tz);
    }

    let fixed = compute_fixed_pressures_for_layout(
        layout,
        room,
        &setup.room_walls,
        cls_axis,
        &setup.b_roles,
        setup.index,
        setup.partner,
        &rcv_shapes,
        kernel,
        grid,
        &setup.g_main,
        &setup.g_sub,
        &setup.tunes,
    );
    let (b_sp_re, b_sp_im) = build_separable_source_b(kernel, &rcv_shapes, setup.sp_bass_z, &setup.g_sp);
    let b_mir = (setup.mir_sp.is_some() && !setup.same_mir)
        .then(|| build_separable_source_b(kernel, &rcv_shapes, setup.mir_bass_z, &setup.g_mir));
    let (b_mir_re, b_mir_im): (&[f64], &[f64]) =
        b_mir.as_ref().map_or((&b_sp_re, &b_sp_im), |(r, i)| (r.as_slice(), i.as_slice()));

    let ctx = SeparableChunkCtx {
        cls,
        layout,
        room,
        setup,
        cols,
        kernel,
        grid,
        class,
        xs,
        ys,
        n_pts,
        include_mir: setup.partner.is_some() && !cols.shared_rows && setup.mir_bass != BassRole::None,
        fixed: &fixed,
        b_sp_re: &b_sp_re,
        b_sp_im: &b_sp_im,
        b_mir_re,
        b_mir_im,
    };
    let n_threads = crate::threads::sim_worker_count(ny);
    let chunk_rows = ny.div_ceil(n_threads);
    let ctx_ref = &ctx;

    std::thread::scope(|scope| {
        for (chunk_idx, chunk) in values.chunks_mut(chunk_rows * nx).enumerate() {
            let j_start = chunk_idx * chunk_rows;
            scope.spawn(move || eval_separable_chunk(ctx_ref, j_start, chunk, cancel));
        }
    });
}

pub(super) fn heatmap_speaker(
    layout: &Layout,
    room: RoomDims,
    index: usize,
    mirror: bool,
    xs: &[f64],
    ys: &[f64],
    cancel: &AtomicBool,
) -> Option<Heatmap> {
    let nx = xs.len();
    let ny = ys.len();
    let kind = MapKind::Speaker { index, mirror };
    if layout.speakers.get(index).is_none() {
        return Some(Heatmap { kind, nx, ny, values: vec![f64::NAN; nx * ny], phase: None, best: None, current: None });
    }

    let grid = BassGrid::for_limits(layout.rating_limits);
    let kernel = RoomKernel::for_layout(room, layout, &grid);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if !kernel.model.is_separable_xy() {
        return heatmap_speaker_general(layout, room, index, mirror, &kernel, &grid, xs, ys, cancel);
    }

    let setup = SpeakerMapSetup::new(layout, room, index, mirror, &kernel, &grid);
    let class = setup.classify_cells(layout, room, xs, ys, false);
    let cols = build_separable_col_tables(&setup, room, &kernel, xs);
    let mut values = vec![f64::NAN; nx * ny];

    for cls in 0..8u8 {
        if !class.contains(&cls) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        eval_separable_class(cls, layout, room, &setup, &cols, &kernel, &grid, &class, xs, ys, &mut values, cancel);
    }

    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(setup.finalize(layout, &kernel, &grid, xs, ys, values))
}
