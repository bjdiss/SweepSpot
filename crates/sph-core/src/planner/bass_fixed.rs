//! Modal pressures contributed by non-moving speakers during speaker-placement heatmaps.

use super::bass_eval::{BassGrid, BassRole, RoomKernel};
use super::planner_orient::{speaker_bass_pos_in, sub_driver_wall_gap_in};
use super::{sub_wall_loading_factor, Dir, Layout, FINE_POINTS};
use crate::room::{RoomDims, WallSegment};
use crate::sub_config::SubTune;
use rustfft::num_complex::Complex64;

pub(super) struct FixedPressures {
    pub(super) main_re: [[f64; FINE_POINTS]; 5],
    pub(super) main_im: [[f64; FINE_POINTS]; 5],
    pub(super) sub_re: [[f64; FINE_POINTS]; 5],
    pub(super) sub_im: [[f64; FINE_POINTS]; 5],
}

/// Modal pressures at each listening point contributed by all non-moving speakers in a speaker heatmap.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_fixed_pressures_for_layout(
    layout: &Layout,
    room: RoomDims,
    room_walls: &[WallSegment],
    axis: Dir,
    b_roles: &[BassRole],
    index: usize,
    partner: Option<usize>,
    rcv_shapes: &[Vec<f64>],
    kernel: &RoomKernel,
    grid: &BassGrid,
    g_main: &[Complex64; FINE_POINTS],
    g_sub: &[Complex64; FINE_POINTS],
    tunes: &[SubTune],
) -> FixedPressures {
    let n_modes = kernel.model.modes.len();
    let mut main_re = [[0.0; FINE_POINTS]; 5];
    let mut main_im = [[0.0; FINE_POINTS]; 5];
    let mut sub_re = [[0.0; FINE_POINTS]; 5];
    let mut sub_im = [[0.0; FINE_POINTS]; 5];

    let mut w_fixed_main = vec![0.0; n_modes];
    let mut has_fixed_main = false;
    let mut fixed_subs: Vec<(Vec<f64>, [Complex64; FINE_POINTS])> = Vec::new();
    let mut tx = vec![0.0; kernel.nx_count];
    let mut ty = vec![0.0; kernel.ny_count];
    let mut tz = vec![0.0; kernel.nz_count];
    let mut shp = vec![0.0; n_modes];

    for (idx, s) in layout.speakers.iter().enumerate() {
        if idx == index || Some(idx) == partner {
            continue;
        }
        match b_roles[idx] {
            BassRole::Main => {
                has_fixed_main = true;
                kernel.shapes_into(s.bass_pos(), &mut shp, &mut tx, &mut ty, &mut tz);
                for (d, &v) in w_fixed_main.iter_mut().zip(&shp) {
                    *d += v;
                }
            }
            BassRole::Sub => {
                let pos = speaker_bass_pos_in(room, room_walls, axis, s);
                let gap = sub_driver_wall_gap_in(room, room_walls, axis, s).1;
                let tune = tunes.get(idx).copied().unwrap_or_default();
                let mut sub_shp = vec![0.0; n_modes];
                kernel.shapes_into(pos, &mut sub_shp, &mut tx, &mut ty, &mut tz);
                let filt = std::array::from_fn(|fi| {
                    let f = grid.fine[fi];
                    g_sub[fi] * tune.factor(f) * sub_wall_loading_factor(f, s.depth(), gap)
                });
                fixed_subs.push((sub_shp, filt));
            }
            BassRole::None => {}
        }
    }

    if !(has_fixed_main || !fixed_subs.is_empty()) {
        return FixedPressures { main_re, main_im, sub_re, sub_im };
    }
    for (pi, rcv) in rcv_shapes.iter().enumerate() {
        for fi in 0..FINE_POINTS {
            let kr = &kernel.k_re[fi * n_modes..(fi + 1) * n_modes];
            let ki = &kernel.k_im[fi * n_modes..(fi + 1) * n_modes];
            if has_fixed_main {
                let (mut hm_re, mut hm_im) = (0.0, 0.0);
                for m in 0..n_modes {
                    let c = rcv[m] * w_fixed_main[m];
                    hm_re += c * kr[m];
                    hm_im += c * ki[m];
                }
                let gm = g_main[fi];
                main_re[pi][fi] = hm_re * gm.re - hm_im * gm.im;
                main_im[pi][fi] = hm_re * gm.im + hm_im * gm.re;
            }
            for (sub_shp, filt) in &fixed_subs {
                let (mut hs_re, mut hs_im) = (0.0, 0.0);
                for m in 0..n_modes {
                    let c = rcv[m] * sub_shp[m];
                    hs_re += c * kr[m];
                    hs_im += c * ki[m];
                }
                let gs = filt[fi];
                sub_re[pi][fi] += hs_re * gs.re - hs_im * gs.im;
                sub_im[pi][fi] += hs_re * gs.im + hs_im * gs.re;
            }
        }
    }
    FixedPressures { main_re, main_im, sub_re, sub_im }
}
