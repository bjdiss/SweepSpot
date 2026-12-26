use super::*;

/// Precomputed 3D complex pressure field for one bass frequency, ready for GPU volumetric
/// ray-marching.
///
/// Voxels are stored in `((k * ny) + j) * nx + i` order where `i` runs along `X` (`0..room.width`),
/// `j` runs along `Y` (`0..room.length`), and `k` runs along `Z` (`0..room.max_height()`).
/// `re` and `im` are normalized by the 95th-percentile magnitude of inside voxels (clamped to
/// `[-1.5, 1.5]`), and `inside` is `1` inside the room shell and `0` outside cutouts or above
/// sloped ceilings.
#[derive(Clone, Debug)]
pub struct WaveVolume {
    pub hz: f64,
    pub nx: usize,
    pub ny: usize,
    pub nz: usize,
    pub re: Vec<f32>,
    pub im: Vec<f32>,
    pub inside: Vec<u8>,
    /// Phase angle (rad) where instantaneous `Re{P * e^{j*theta}}` has maximum room energy,
    /// so paused 3D wave views always freeze near peak lobe contrast.
    pub peak_phase: f32,
}

impl WaveVolume {
    /// Pack the volume into tightly interleaved `RGBA8` texels (`R=re`, `G=im`, `B=inside`, `A=255`)
    /// suitable for a `Rgba8Unorm` 3D GPU texture with linear trilinear filtering.
    /// `re` and `im` in `[-1.5, 1.5]` map linearly to `[0, 255]`.
    pub fn pack_rgba8(&self) -> Vec<u8> {
        let n = self.nx * self.ny * self.nz;
        let mut out = vec![0u8; n * 4];
        for idx in 0..n {
            let inside = self.inside[idx];
            let (r, g) = if inside != 0 {
                let nr = ((self.re[idx] / 1.5) * 0.5 + 0.5).clamp(0.0, 1.0);
                let ni = ((self.im[idx] / 1.5) * 0.5 + 0.5).clamp(0.0, 1.0);
                ((nr * 255.0).round() as u8, (ni * 255.0).round() as u8)
            } else {
                (128, 128)
            };
            let o = idx * 4;
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = if inside != 0 { 255 } else { 0 };
            out[o + 3] = 255;
        }
        out
    }
}

/// Compute a 3D standing-wave volume for a single frequency `hz` across the room.
/// Returns `None` if `cancel` is set before completion.
pub fn wave_volume(layout: &Layout, hz: f64, cells_per_m: f64, cancel: &AtomicBool) -> Option<WaveVolume> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let room = safe_room(layout.room);
    let max_h = room.max_height();
    let res = if cells_per_m.is_finite() && cells_per_m > 0.0 { cells_per_m } else { 6.0 };
    let nx = ((room.width * res).round() as usize).clamp(8, 56);
    let ny = ((room.length * res).round() as usize).clamp(8, 56);
    let nz = ((max_h * res).round() as usize).clamp(8, 36);
    let n_vox = nx * ny * nz;

    let xs: Vec<f64> = (0..nx).map(|i| (i as f64 + 0.5) * room.width / nx as f64).collect();
    let ys: Vec<f64> = (0..ny).map(|j| (j as f64 + 0.5) * room.length / ny as f64).collect();
    let zs: Vec<f64> = (0..nz).map(|k| (k as f64 + 0.5) * max_h / nz as f64).collect();

    let freq = if hz.is_finite() { hz.clamp(10.0, 500.0) } else { 60.0 };
    if layout.speakers.is_empty() {
        let mut inside = vec![0u8; n_vox];
        for (k, &z) in zs.iter().enumerate() {
            for (j, &y) in ys.iter().enumerate() {
                for (i, &x) in xs.iter().enumerate() {
                    if room.contains_xy(x, y) && z > 0.0 && z <= room.ceiling_height_at(x, y) {
                        inside[(k * ny + j) * nx + i] = 1;
                    }
                }
            }
        }
        return Some(WaveVolume {
            hz: freq,
            nx,
            ny,
            nz,
            re: vec![0.0; n_vox],
            im: vec![0.0; n_vox],
            inside,
            peak_phase: 0.0,
        });
    }

    let f_max = MODAL_MAX_HZ.max(freq * 1.35).min(600.0);
    let rt60 = super::calibration::effective_rt60_s(layout);
    let mut model = ModalModel::new(room, f_max, rt60, SPEED_OF_SOUND);
    super::wall_construction::apply_wall_model(&mut model, layout.wall_construction);
    crate::treatment::apply_modal_damping_typed(&mut model, &layout.objects, &layout.panel_types);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let seat = room.clamp(layout.seat, 0.05);
    let n_modes = model.modes.len();
    let weights = standing_wave_mode_weights(layout, room, seat, &model, freq);

    let scale = 4.0 * PI * SPEED_OF_SOUND * SPEED_OF_SOUND / room.volume();
    let w = 2.0 * PI * freq;
    let w2 = w * w;
    let mut c_re = vec![0.0; n_modes];
    let mut c_im = vec![0.0; n_modes];
    for (mi, m) in model.modes.iter().enumerate() {
        let g = weights[mi];
        if g.re == 0.0 && g.im == 0.0 {
            continue;
        }
        let re_den = m.omega * m.omega - w2;
        let im_den = 2.0 * m.delta * w;
        let factor = scale / (m.lambda * (re_den * re_den + im_den * im_den));
        let kr = factor * re_den;
        let ki = -factor * im_den;
        c_re[mi] = kr * g.re - ki * g.im;
        c_im[mi] = kr * g.im + ki * g.re;
    }

    let mut raw_re = vec![0.0_f64; n_vox];
    let mut raw_im = vec![0.0_f64; n_vox];
    let mut inside = vec![0u8; n_vox];

    if room.is_rectangular() && room.is_flat() && model.is_separable_xy() {
        eval_box_volume(&model, &c_re, &c_im, &xs, &ys, &zs, &mut raw_re, &mut raw_im, &mut inside, cancel)?;
    } else {
        eval_general_volume(room, &model, &c_re, &c_im, &xs, &ys, &zs, &mut raw_re, &mut raw_im, &mut inside, cancel)?;
    }

    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let mut mags = Vec::with_capacity(n_vox);
    for idx in 0..n_vox {
        if inside[idx] != 0 {
            let m = raw_re[idx].hypot(raw_im[idx]);
            if m.is_finite() {
                mags.push(m);
            }
        }
    }
    let norm = if mags.is_empty() {
        1.0
    } else {
        let p95_idx = ((mags.len() - 1) as f64 * 0.95).round() as usize;
        (*mags.select_nth_unstable_by(p95_idx, f64::total_cmp).1).max(1e-12)
    };
    let inv_norm = 1.0 / norm;

    let mut re = vec![0.0_f32; n_vox];
    let mut im = vec![0.0_f32; n_vox];
    let (mut s_rr_minus_ii, mut s_ri) = (0.0_f64, 0.0_f64);
    for idx in 0..n_vox {
        if inside[idx] == 0 {
            continue;
        }
        let r = raw_re[idx] * inv_norm;
        let i = raw_im[idx] * inv_norm;
        let mag = r.hypot(i);
        let (cr, ci) = if mag > 1.5 {
            let s = 1.5 / mag;
            (r * s, i * s)
        } else {
            (r, i)
        };
        re[idx] = cr as f32;
        im[idx] = ci as f32;
        s_rr_minus_ii += cr * cr - ci * ci;
        s_ri += cr * ci;
    }
    // Maximizes sum_v (re*cos(t) - im*sin(t))^2 => 0.5 * atan2(-2*sum(re*im), sum(re^2 - im^2)).
    let peak_phase = (0.5 * (-2.0 * s_ri).atan2(s_rr_minus_ii)) as f32;

    Some(WaveVolume { hz: freq, nx, ny, nz, re, im, inside, peak_phase })
}

#[allow(clippy::too_many_arguments)]
fn eval_box_volume(
    model: &ModalModel,
    c_re: &[f64],
    c_im: &[f64],
    xs: &[f64],
    ys: &[f64],
    zs: &[f64],
    out_re: &mut [f64],
    out_im: &mut [f64],
    inside: &mut [u8],
    cancel: &AtomicBool,
) -> Option<()> {
    let nx = xs.len();
    let ny = ys.len();
    let nz = zs.len();
    let ix_n = model.ix_count();
    let iy_n = model.iy_count();
    let iz_n = model.iz_count();

    let mut cos_x = vec![0.0; nx * ix_n];
    for (i, &x) in xs.iter().enumerate() {
        model.eval_x_into(x, 0.0, &mut cos_x[i * ix_n..(i + 1) * ix_n]);
    }
    let mut cos_y = vec![0.0; ny * iy_n];
    for (j, &y) in ys.iter().enumerate() {
        model.eval_y_into(y, 0.0, &mut cos_y[j * iy_n..(j + 1) * iy_n]);
    }
    let mut cos_z = vec![0.0; nz * iz_n];
    for (k, &z) in zs.iter().enumerate() {
        model.eval_z_into(z, &mut cos_z[k * iz_n..(k + 1) * iz_n]);
    }

    // Collect non-zero modes once so each Z-layer collapses cleanly onto (ix, iy).
    let active: Vec<(usize, usize, usize, f64, f64)> = model
        .modes
        .iter()
        .enumerate()
        .filter_map(|(mi, m)| {
            let (r, i) = (c_re[mi], c_im[mi]);
            (r != 0.0 || i != 0.0).then_some((m.n[0] as usize, m.n[1] as usize, m.n[2] as usize, r, i))
        })
        .collect();

    inside.fill(1);
    let n_threads = crate::threads::sim_worker_count(nz);
    let chunk_z = nz.div_ceil(n_threads);
    let layer_len = nx * ny;
    let active_ref = &active;
    let cos_x_ref = &cos_x;
    let cos_y_ref = &cos_y;
    let cos_z_ref = &cos_z;

    std::thread::scope(|scope| {
        for (chunk_idx, (re_chunk, im_chunk)) in
            out_re.chunks_mut(chunk_z * layer_len).zip(out_im.chunks_mut(chunk_z * layer_len)).enumerate()
        {
            let k_start = chunk_idx * chunk_z;
            let k_count = re_chunk.len() / layer_len;
            scope.spawn(move || {
                crate::threads::lower_current_thread_priority();
                let mut b_re = vec![0.0; ix_n * iy_n];
                let mut b_im = vec![0.0; ix_n * iy_n];
                let mut row_re = vec![0.0; ix_n];
                let mut row_im = vec![0.0; ix_n];
                for lk in 0..k_count {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let kz = &cos_z_ref[(k_start + lk) * iz_n..(k_start + lk + 1) * iz_n];
                    b_re.fill(0.0);
                    b_im.fill(0.0);
                    for &(mx, my, mz, r, i) in active_ref {
                        let cz = kz[mz];
                        let off = mx * iy_n + my;
                        b_re[off] += r * cz;
                        b_im[off] += i * cz;
                    }
                    let dst_re = &mut re_chunk[lk * layer_len..(lk + 1) * layer_len];
                    let dst_im = &mut im_chunk[lk * layer_len..(lk + 1) * layer_len];
                    for j in 0..ny {
                        let cy = &cos_y_ref[j * iy_n..(j + 1) * iy_n];
                        for mx in 0..ix_n {
                            let (mut sr, mut si) = (0.0, 0.0);
                            let base = mx * iy_n;
                            for my in 0..iy_n {
                                let w = cy[my];
                                sr += b_re[base + my] * w;
                                si += b_im[base + my] * w;
                            }
                            row_re[mx] = sr;
                            row_im[mx] = si;
                        }
                        let r_row = &mut dst_re[j * nx..(j + 1) * nx];
                        let i_row = &mut dst_im[j * nx..(j + 1) * nx];
                        for i in 0..nx {
                            let cx = &cos_x_ref[i * ix_n..(i + 1) * ix_n];
                            let (mut pr, mut pi) = (0.0, 0.0);
                            for mx in 0..ix_n {
                                pr += row_re[mx] * cx[mx];
                                pi += row_im[mx] * cx[mx];
                            }
                            r_row[i] = pr;
                            i_row[i] = pi;
                        }
                    }
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        None
    } else {
        Some(())
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_general_volume(
    room: RoomDims,
    model: &ModalModel,
    c_re: &[f64],
    c_im: &[f64],
    xs: &[f64],
    ys: &[f64],
    zs: &[f64],
    out_re: &mut [f64],
    out_im: &mut [f64],
    inside: &mut [u8],
    cancel: &AtomicBool,
) -> Option<()> {
    let nx = xs.len();
    let ny = ys.len();
    let nz = zs.len();
    let n_modes = model.modes.len();
    let n_threads = crate::threads::sim_worker_count(nz);
    let chunk_z = nz.div_ceil(n_threads);
    let layer_len = nx * ny;

    std::thread::scope(|scope| {
        for (chunk_idx, ((re_chunk, im_chunk), in_chunk)) in out_re
            .chunks_mut(chunk_z * layer_len)
            .zip(out_im.chunks_mut(chunk_z * layer_len))
            .zip(inside.chunks_mut(chunk_z * layer_len))
            .enumerate()
        {
            let k_start = chunk_idx * chunk_z;
            let k_count = re_chunk.len() / layer_len;
            scope.spawn(move || {
                crate::threads::lower_current_thread_priority();
                let mut buf = vec![0.0; n_modes];
                for lk in 0..k_count {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let z = zs[k_start + lk];
                    let base = lk * layer_len;
                    for (j, &y) in ys.iter().enumerate() {
                        let row_off = base + j * nx;
                        for (i, &x) in xs.iter().enumerate() {
                            if !room.contains_xy(x, y) {
                                continue;
                            }
                            let ceil = room.ceiling_height_at(x, y);
                            if z <= 0.0 || z > ceil {
                                continue;
                            }
                            let zc = z.clamp(0.01, (ceil - 0.01).max(0.01));
                            model.shapes_into(&Point3::new(x, y, zc), &mut buf);
                            let (mut pr, mut pi) = (0.0, 0.0);
                            for m in 0..n_modes {
                                pr += buf[m] * c_re[m];
                                pi += buf[m] * c_im[m];
                            }
                            let idx = row_off + i;
                            re_chunk[idx] = pr;
                            im_chunk[idx] = pi;
                            in_chunk[idx] = 1;
                        }
                    }
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        None
    } else {
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::{CutoutCorner, Footprint};

    #[test]
    fn wave_volume_rectangular_matches_non_empty_and_packs_valid_rgba() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let layout = Layout::preset(room, LayoutPreset::StereoSub);
        let vol = wave_volume(&layout, 95.0, 4.0, &AtomicBool::new(false)).unwrap();
        assert_eq!(vol.re.len(), vol.nx * vol.ny * vol.nz);
        assert_eq!(vol.im.len(), vol.re.len());
        assert!(vol.inside.iter().all(|&v| v == 1));
        assert!(vol.re.iter().chain(&vol.im).all(|v| v.is_finite() && v.abs() <= 1.5001));
        let max_mag = vol.re.iter().zip(&vol.im).map(|(r, i)| r.hypot(*i)).fold(0.0_f32, f32::max);
        assert!(max_mag >= 0.9, "expected normalized antinode near >= 1.0, got {max_mag}");
        assert!(vol.peak_phase.is_finite());
        let packed = vol.pack_rgba8();
        assert_eq!(packed.len(), vol.nx * vol.ny * vol.nz * 4);
        assert!(packed.as_chunks::<4>().0.iter().all(|px| px[2] == 255 && px[3] == 255));
    }

    #[test]
    fn wave_volume_masks_out_l_shape_cutout_and_sloped_ceiling() {
        let room = RoomDims {
            footprint: Footprint::LShape { corner: CutoutCorner::BackRight, cut_width: 2.0, cut_length: 2.0 },
            ..RoomDims::slanted(5.0, 6.0, 2.0, 3.2, SlopeWall::Left)
        };
        let layout = Layout::preset(room, LayoutPreset::Stereo);
        let vol = wave_volume(&layout, 80.0, 3.0, &AtomicBool::new(false)).unwrap();
        let n_in = vol.inside.iter().filter(|&&v| v == 1).count();
        let n_out = vol.inside.iter().filter(|&&v| v == 0).count();
        assert!(n_in > 0 && n_out > 0, "expected both inside and outside voxels, got in={n_in}, out={n_out}");
        for idx in 0..vol.inside.len() {
            if vol.inside[idx] == 0 {
                assert_eq!(vol.re[idx], 0.0);
                assert_eq!(vol.im[idx], 0.0);
            }
        }
    }

    #[test]
    fn wave_volume_respects_cancel_flag() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let layout = Layout::preset(room, LayoutPreset::StereoSub);
        let cancel = AtomicBool::new(true);
        assert!(wave_volume(&layout, 66.0, 6.0, &cancel).is_none());
    }
}
