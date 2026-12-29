//! Non-separable 2D-FEM/3D speaker-placement heatmap for L/U/bay and double-gable rooms,
//! plus shared speaker-heatmap setup and cell-scoring helpers.

use super::heatmap_speaker::eval_speaker_area_power;
use super::*;
use crate::room::{Point3, RoomDims, WallSegment};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct SpeakerMapSetup {
    pub(super) index: usize,
    pub(super) kind: MapKind,
    pub(super) sp: PlannedSpeaker,
    pub(super) seat: Point3,
    pub(super) partner: Option<usize>,
    pub(super) mir_sp: Option<PlannedSpeaker>,
    pub(super) maxis: (f64, f64),
    pub(super) mlv: (f64, f64),
    pub(super) mseat: Point3,
    pub(super) mz: f64,
    pub(super) b_roles: Vec<BassRole>,
    pub(super) n_mains: usize,
    pub(super) n_subs: usize,
    pub(super) sp_bass: BassRole,
    pub(super) mir_bass: BassRole,
    pub(super) both_groups: bool,
    pub(super) same_mir: bool,
    pub(super) sp_bass_z: f64,
    pub(super) mir_bass_z: f64,
    pub(super) g_main: [Complex64; FINE_POINTS],
    pub(super) g_sub: [Complex64; FINE_POINTS],
    pub(super) g_sp: [Complex64; FINE_POINTS],
    pub(super) g_mir: [Complex64; FINE_POINTS],
    pub(super) b_band: Option<(f64, f64)>,
    pub(super) fixed_bq_sum: [f64; 2],
    pub(super) total_non_sub: usize,
    pub(super) lr_idx: Option<(usize, usize)>,
    pub(super) obstacles: Vec<DirectObstacle>,
    pub(super) refl: ReflectionCache,
    pub(super) target_db: [f64; OUT_POINTS],
    pub(super) room_walls: Vec<WallSegment>,
    pub(super) tunes: Vec<SubTune>,
}

impl SpeakerMapSetup {
    pub(super) fn new(
        layout: &Layout,
        room: RoomDims,
        index: usize,
        mirror: bool,
        kernel: &RoomKernel,
        grid: &BassGrid,
    ) -> Self {
        let kind = MapKind::Speaker { index, mirror };
        let sp = layout.speakers[index];
        let seat = room.clamp(layout.seat, 0.05);
        let partner = if mirror { layout.mirror_of(index) } else { None };
        let mir_sp = partner.map(|p| layout.speakers[p]);
        let maxis = layout.mirror_axis();
        let mlv = left_of(maxis);
        let mseat = layout.seat;
        let mz = mir_sp.map_or(sp.pos.z, |m| m.pos.z);

        let (b_roles, n_mains, n_subs) = bass_roles(&layout.speakers);
        let sp_bass = b_roles[index];
        let mir_bass = partner.map_or(BassRole::None, |p| b_roles[p]);
        let both_groups = n_mains > 0 && n_subs > 0;
        // Subwoofers can carry distinct SubTunes, acoustic driver offsets, and per-wall loading,
        // so evaluate mirrored partner subwoofers separately rather than sharing `b_sp`.
        let same_mir = mir_sp.is_some_and(|m| {
            !sp.role.is_sub() && !m.role.is_sub() && (m.bass_z() - sp.bass_z()).abs() < 1e-9 && mir_bass == sp_bass
        });
        let sp_bass_z = sp.bass_z();
        let mir_bass_z = mir_sp.map_or(sp_bass_z, |m| m.bass_z());

        let (eff_xo, tunes) = resolved_sub_state_with_kernel(room, layout, kernel, grid);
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
        let sp_filter = |role: BassRole, idx: usize| -> [Complex64; FINE_POINTS] {
            match role {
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
        let room_walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };

        Self {
            index,
            kind,
            sp,
            seat,
            partner,
            mir_sp,
            maxis,
            mlv,
            mseat,
            mz,
            b_roles,
            n_mains,
            n_subs,
            sp_bass,
            mir_bass,
            both_groups,
            same_mir,
            sp_bass_z,
            mir_bass_z,
            g_main,
            g_sub,
            g_sp,
            g_mir,
            b_band,
            fixed_bq_sum,
            total_non_sub,
            lr_idx: find_lr(&layout.speakers),
            obstacles: direct_obstacles(room, &layout.objects),
            refl: ReflectionCache::new(room, layout),
            target_db: grid.target_curve(layout.bass_shelf_db),
            room_walls,
            tunes,
        }
    }

    #[inline]
    pub(super) fn partner_at(&self, x: f64, y: f64) -> Point3 {
        reflect(self.mseat, self.maxis, Point3::new(x, y, self.mz))
    }

    /// Acoustic bass-radiation position and optional wall-choking filter for the moved speaker at `p_new`.
    #[inline]
    pub(super) fn moved_bass_state(
        &self,
        room: RoomDims,
        axis: Dir,
        p_new: Point3,
        fine: &[f64; FINE_POINTS],
    ) -> (Point3, Option<[Complex64; FINE_POINTS]>) {
        if !self.sp.role.is_sub() {
            return (Point3::new(p_new.x, p_new.y, self.sp_bass_z), None);
        }
        let probe = PlannedSpeaker { pos: p_new, ..self.sp };
        let pos = speaker_bass_pos_in(room, &self.room_walls, axis, &probe);
        let gap = sub_driver_wall_gap_in(room, &self.room_walls, axis, &probe).1;
        let load = (gap < sub_driver_free_gap_m(probe.depth()))
            .then(|| std::array::from_fn(|fi| sub_wall_loading_factor(fine[fi], probe.depth(), gap)));
        (pos, load)
    }

    pub(super) fn classify_cells(
        &self,
        layout: &Layout,
        room: RoomDims,
        xs: &[f64],
        ys: &[f64],
        check_inside: bool,
    ) -> Vec<u8> {
        let nx = xs.len();
        let mut class = vec![u8::MAX; nx * ys.len()];
        for (j, &y) in ys.iter().enumerate() {
            for (i, &x) in xs.iter().enumerate() {
                if check_inside && !room.contains_xy(x, y) {
                    continue;
                }
                let p_new = Point3::new(x, y, self.sp.pos.z);
                let p_mir = self.partner_at(x, y);
                let face = listener_facing_by(self.seat, &layout.speakers, |k| {
                    if k == self.index {
                        p_new
                    } else if Some(k) == self.partner {
                        p_mir
                    } else {
                        layout.speakers[k].pos
                    }
                });
                class[j * nx + i] = snap8_index(face) as u8;
            }
        }
        class
    }

    #[inline]
    pub(super) fn align_dt(
        &self,
        layout: &Layout,
        room: RoomDims,
        axis: Dir,
        p_new_bass: Point3,
        p_mir: Option<Point3>,
    ) -> f64 {
        if !(self.both_groups && layout.sub_use_delay) {
            return 0.0;
        }
        let p_mir_bass = p_mir.map(|pm| {
            if let Some(m) = self.mir_sp.filter(|m| m.role.is_sub()) {
                speaker_bass_pos_in(room, &self.room_walls, axis, &PlannedSpeaker { pos: pm, ..m })
            } else {
                Point3::new(pm.x, pm.y, self.mir_bass_z)
            }
        });
        sub_align_dt_by(self.seat, &layout.speakers, |idx| {
            if idx == self.index {
                p_new_bass
            } else if Some(idx) == self.partner {
                p_mir_bass.unwrap()
            } else {
                speaker_bass_pos_in(room, &self.room_walls, axis, &layout.speakers[idx])
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn score_cell(
        &self,
        layout: &Layout,
        room: RoomDims,
        grid: &BassGrid,
        p_new: Point3,
        p_mir: Option<Point3>,
        area_pw: &[f64; FINE_POINTS],
        pt_curves: &[[f64; OUT_POINTS]],
        seat_w: &[f64],
        fits: f64,
    ) -> f64 {
        if self.n_mains == 0 && self.n_subs == 0 {
            return 0.0;
        }
        let (bass_01, _, consistency_01, _) =
            score_from_powers(area_pw, pt_curves, seat_w, layout.eq, &self.target_db, self.n_subs > 0, grid);
        let pos_of = |idx: usize| -> Point3 {
            if idx == self.index {
                p_new
            } else if Some(idx) == self.partner {
                p_mir.unwrap()
            } else {
                layout.speakers[idx].pos
            }
        };
        let image_01 =
            self.lr_idx.map(|(li, ri)| image_from_lr(room, self.seat, pos_of(li), pos_of(ri), &self.obstacles).0);
        let los_01 = direct_los_factor(room, self.seat, &layout.speakers, pos_of, &self.obstacles);
        let boundary_01 = if let (Some((b_lo, b_hi)), true) = (self.b_band, self.total_non_sub > 0) {
            let rear_is_x = speakers_rear_is_x(&layout.speakers, pos_of);
            let mut bsum = self.fixed_bq_sum[usize::from(rear_is_x)];
            if self.sp.is_active_main() {
                bsum += speaker_boundary_q_for(
                    room,
                    p_new,
                    self.sp_bass_z,
                    self.seat,
                    b_lo,
                    b_hi,
                    BoundarySource::from_speaker_facing(
                        &self.sp,
                        layout.wall_construction,
                        rear_is_x_for_role(self.sp.role, rear_is_x),
                    ),
                );
            }
            if let (Some(m), Some(pm)) = (self.mir_sp, p_mir) {
                if m.is_active_main() {
                    bsum += speaker_boundary_q_for(
                        room,
                        pm,
                        m.bass_z(),
                        self.seat,
                        b_lo,
                        b_hi,
                        BoundarySource::from_speaker_facing(
                            &m,
                            layout.wall_construction,
                            rear_is_x_for_role(m.role, rear_is_x),
                        ),
                    );
                }
            }
            Some(bsum / self.total_non_sub as f64)
        } else {
            None
        };
        let reflections_01 = self.refl.eval(layout, &self.obstacles, self.seat, pos_of);
        combine_overall(bass_01, consistency_01, image_01, boundary_01, reflections_01, los_01) / 100.0 * fits
    }

    pub(super) fn finalize(
        &self,
        layout: &Layout,
        kernel: &RoomKernel,
        grid: &BassGrid,
        xs: &[f64],
        ys: &[f64],
        values: Vec<f64>,
    ) -> Heatmap {
        let prefer =
            self.partner.map(|_| if is_right_side(self.sp.role) { (-self.mlv.0, -self.mlv.1) } else { self.mlv });
        let mask = MapMask::new(layout, self.kind);
        let best = find_best_cell(&values, xs, ys, prefer, |x, y| mask.as_ref().is_none_or(|m| m.margin(x, y) >= 0.0));
        let current = Some(eval_overall_with_kernel_full(layout, kernel, grid) / 100.0);
        Heatmap { kind: self.kind, nx: xs.len(), ny: ys.len(), values, phase: None, best, current }
    }
}

fn build_general_source_b(
    kernel: &RoomKernel,
    rcv_shapes: &[Vec<f64>],
    z: f64,
    g_filt: &[Complex64; FINE_POINTS],
    use_f2d: bool,
    n_basis: usize,
) -> (Vec<f64>, Vec<f64>) {
    let n_modes = kernel.model.modes.len();
    let bf = n_basis * FINE_POINTS;
    let mut tz_loc = vec![0.0; kernel.nz_count];
    kernel.model.eval_z_into(z, &mut tz_loc);
    let mut b_re = vec![0.0; rcv_shapes.len() * bf];
    let mut b_im = vec![0.0; rcv_shapes.len() * bf];
    for (pi, rcv) in rcv_shapes.iter().enumerate() {
        let base = pi * bf;
        for (mi, m) in kernel.model.modes.iter().enumerate() {
            let cz = if use_f2d { tz_loc[m.n[2] as usize] } else { 1.0 };
            let wr = rcv[mi] * cz;
            if wr == 0.0 {
                continue;
            }
            let bi = if use_f2d { m.n[0] as usize } else { mi };
            let off = base + bi * FINE_POINTS;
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

#[allow(clippy::too_many_arguments)]
fn eval_general_class(
    cls: u8,
    layout: &Layout,
    room: RoomDims,
    setup: &SpeakerMapSetup,
    kernel: &RoomKernel,
    grid: &BassGrid,
    room_walls: &[crate::room::WallSegment],
    class: &[u8],
    xs: &[f64],
    ys: &[f64],
    values: &mut [f64],
    cancel: &AtomicBool,
) {
    let nx = xs.len();
    let ny = ys.len();
    let n_modes = kernel.model.modes.len();
    let f2d_count = kernel.model.floor2d_count();
    let use_f2d = f2d_count > 0;
    let n_basis = if use_f2d { f2d_count } else { n_modes };
    let bf = n_basis * FINE_POINTS;

    let cls_axis = DIRS8[cls as usize];
    let (pts_arr, n_pts) = listening_points(room, setup.seat, layout.area, cls_axis);
    let mut rcv_shapes = vec![vec![0.0; n_modes]; n_pts];
    for (pi, &pt) in pts_arr[..n_pts].iter().enumerate() {
        kernel.model.shapes_into(&pt, &mut rcv_shapes[pi]);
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
    let (b_sp_re, b_sp_im) =
        build_general_source_b(kernel, &rcv_shapes, setup.sp_bass_z, &setup.g_sp, use_f2d, n_basis);
    let b_mir = (setup.mir_sp.is_some() && !setup.same_mir)
        .then(|| build_general_source_b(kernel, &rcv_shapes, setup.mir_bass_z, &setup.g_mir, use_f2d, n_basis));
    let (b_mir_re, b_mir_im): (&[f64], &[f64]) =
        b_mir.as_ref().map_or((&b_sp_re, &b_sp_im), |(r, i)| (r.as_slice(), i.as_slice()));
    let include_mir = setup.mir_sp.is_some() && !setup.same_mir && setup.mir_bass != BassRole::None;

    let n_threads = crate::threads::sim_worker_count(ny);
    let chunk_rows = ny.div_ceil(n_threads);
    let fixed_ref = &fixed;
    let b_sp_re_ref = &b_sp_re;
    let b_sp_im_ref = &b_sp_im;
    let model_ref = &kernel.model;

    std::thread::scope(|scope| {
        for (chunk_idx, chunk) in values.chunks_mut(chunk_rows * nx).enumerate() {
            let j_start = chunk_idx * chunk_rows;
            let rows_in_chunk = chunk.len() / nx;
            scope.spawn(move || {
                crate::threads::lower_current_thread_priority();
                let mut w_sp = vec![0.0; n_basis];
                let mut w_mir = vec![0.0; n_basis];
                let mut pt_pw = [0.0; FINE_POINTS];
                let mut area_pw = [0.0; FINE_POINTS];
                let mut pt_curves = [[0.0; OUT_POINTS]; 5];
                let seat_w = crate::seat_weights::normalize(layout.seat_weights, n_pts);

                for local_j in 0..rows_in_chunk {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let j = j_start + local_j;
                    let y = ys[j];
                    let row = &mut chunk[local_j * nx..(local_j + 1) * nx];
                    let row_class = &class[j * nx..(j + 1) * nx];
                    if !row_class.contains(&cls) {
                        continue;
                    }
                    for (i, &x) in xs.iter().enumerate() {
                        if row_class[i] != cls {
                            continue;
                        }
                        let p_new = Point3::new(x, y, setup.sp.pos.z);
                        let p_mir = setup.mir_sp.map(|_| setup.partner_at(x, y));
                        let (p_sp_bass, sp_load) = setup.moved_bass_state(room, cls_axis, p_new, &grid.fine);
                        let align_dt = setup.align_dt(layout, room, cls_axis, p_sp_bass, p_mir);

                        let p_mir_bass = p_mir.map(|pm| {
                            if let Some(m) = setup.mir_sp.filter(|m| m.role.is_sub()) {
                                speaker_bass_pos_in(room, room_walls, cls_axis, &PlannedSpeaker { pos: pm, ..m })
                            } else {
                                Point3::new(pm.x, pm.y, setup.mir_bass_z)
                            }
                        });
                        if use_f2d {
                            model_ref.eval_floor2d_into(p_sp_bass.x, p_sp_bass.y, &mut w_sp);
                            if let Some(pmb) = p_mir_bass {
                                let pmc = room.clamp(pmb, 0.02);
                                model_ref.eval_floor2d_into(pmc.x, pmc.y, &mut w_mir);
                            }
                        } else {
                            let bz =
                                p_sp_bass.z.min((room.ceiling_height_at(p_sp_bass.x, p_sp_bass.y) - 0.02).max(0.02));
                            model_ref.shapes_into(&Point3::new(p_sp_bass.x, p_sp_bass.y, bz), &mut w_sp);
                            if let Some(pmb) = p_mir_bass {
                                let pmc = room.clamp(pmb, 0.02);
                                model_ref.shapes_into(&pmc, &mut w_mir);
                            }
                        }
                        if setup.same_mir && p_mir.is_some() {
                            for (a, &b) in w_sp.iter_mut().zip(&w_mir) {
                                *a += b;
                            }
                        }

                        eval_speaker_area_power(
                            setup,
                            n_pts,
                            include_mir,
                            fixed_ref,
                            b_sp_re_ref,
                            b_sp_im_ref,
                            bf,
                            &w_sp,
                            sp_load.as_ref(),
                            b_mir_re,
                            b_mir_im,
                            bf,
                            &w_mir,
                            &grid.fine,
                            align_dt,
                            &seat_w,
                            &mut pt_pw,
                            &mut area_pw,
                            &mut pt_curves,
                        );
                        let fits = p_mir.map_or(1.0, |pm| {
                            let out = (-room.signed_wall_distance_xy_in(room_walls, pm.x, pm.y)).max(0.0);
                            ramp(out, 0.0, 0.5)
                        });
                        row[i] = setup.score_cell(
                            layout,
                            room,
                            grid,
                            p_new,
                            p_mir,
                            &area_pw,
                            &pt_curves[..n_pts],
                            &seat_w[..n_pts],
                            fits,
                        );
                    }
                }
            });
        }
    });
}

/// Parallel Speaker heatmap for non-separable 2D-FEM / 3D modal rooms (L/U footprints and DoubleGable).
#[allow(clippy::too_many_arguments)]
pub(super) fn heatmap_speaker_general(
    layout: &Layout,
    room: RoomDims,
    index: usize,
    mirror: bool,
    kernel: &RoomKernel,
    grid: &BassGrid,
    xs: &[f64],
    ys: &[f64],
    cancel: &AtomicBool,
) -> Option<Heatmap> {
    let setup = SpeakerMapSetup::new(layout, room, index, mirror, kernel, grid);
    let class = setup.classify_cells(layout, room, xs, ys, true);
    let room_walls = room.wall_segments();
    let mut values = vec![f64::NAN; xs.len() * ys.len()];

    for cls in 0..8u8 {
        if !class.contains(&cls) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        eval_general_class(cls, layout, room, &setup, kernel, grid, &room_walls, &class, xs, ys, &mut values, cancel);
    }

    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(setup.finalize(layout, kernel, grid, xs, ys, values))
}
