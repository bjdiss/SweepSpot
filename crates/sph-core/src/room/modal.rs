//! Low-frequency modal acoustic model of a room and log-frequency smoothing helpers.

use super::{Ceiling, Footprint, Point3, RoomDims};
use crate::modal2d::CrossSection2D;
use crate::modal_fem::{FloorModes2D, Modal3D};
use crate::response::log_grid;
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mode {
    /// For flat rooms: `[nx, ny, nz]`.
    /// For sloped rooms along `y`: `[nx, m2d, 0]`.
    /// For sloped rooms along `x`: `[m2d, ny, 0]`.
    pub(crate) n: [u32; 3],
    pub(crate) omega: f64,
    pub(crate) lambda: f64,
    /// Damping constant δₙ, 1/s (the mode's amplitude decays as e^(−δₙ t)).
    pub(crate) delta: f64,
    /// Relative damping factor vs an oblique/diffuse mode (cached so RT60 sweeps can rescale `delta`
    /// without re-solving the geometry).
    pub(crate) damp_factor: f64,
}

#[derive(Clone, Debug)]
pub(crate) enum ModalBasis {
    /// Rectangular box: separable cosines along x, y and z.
    Box,
    /// Rectangular sloped/gable room: 1D cosine along the flat axis, 2D eigenmodes along `(slope_axis, z)`.
    Sloped {
        /// `0` if ceiling varies with `x`, `1` if ceiling varies with `y`.
        slope_axis: usize,
        cs: Arc<CrossSection2D>,
    },
    /// Non-rectangular (L/U) room with a flat ceiling: 2D FEM floor modes × 1D vertical cosines.
    Floor2D { floor: Arc<FloorModes2D> },
    /// General non-separable 3D room (DoubleGable attic, or L/U with slanted/gable/attic ceiling).
    Full3D { modal3d: Arc<Modal3D> },
}

/// Share of a room's low-frequency absorption that sits on its boundaries (walls, floor and
/// ceiling flexing, windows, bass traps) rather than in what stands in the volume (upholstery).
/// Below ~150 Hz panel and membrane absorption of the construction dominates in homes; the rest
/// damps every mode alike. A modelling assumption, not a measured constant.
pub const BOUNDARY_ABSORPTION_SHARE: f64 = 0.7;

/// Damping of mode `n` relative to an oblique mode (which decays like the diffuse field, at the
/// room's RT60): 1 for oblique modes, ≈ 0.8–0.95 for tangential and ≈ 0.7–0.85 for axial ones in a living room.
///
/// For absorption spread evenly over the boundaries, first-order perturbation of the rigid-wall
/// modes gives δₙ = (c/2) Σᵢ εᵢ (βᵢ₀ + βᵢ₁) / Lᵢ with εᵢ = 2 if nᵢ > 0 and 1 if nᵢ = 0 (Morse &
/// Ingard, *Theoretical Acoustics*, §9.5): an axial mode only grazes four of the six surfaces.
/// Relative to an oblique mode that is κ = Σ εᵢ/Lᵢ / (2 Σ 1/Lᵢ); the share of the absorption not on
/// the boundaries ([`BOUNDARY_ABSORPTION_SHARE`]) damps every mode alike.
pub fn mode_damping_factor(room: RoomDims, n: [u32; 3]) -> f64 {
    let l = [room.width, room.length, room.mean_height()];
    let inv: f64 = l.iter().map(|li| 1.0 / li.max(1e-3)).sum();
    let eps: f64 = (0..3).map(|i| if n[i] > 0 { 2.0 } else { 1.0 } / l[i].max(1e-3)).sum();
    let kappa = eps / (2.0 * inv);
    1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa)
}

/// Modal model of a room (rectangular box, mono-pitch slanted ceiling, or symmetric gable ceiling).
#[derive(Clone, Debug)]
pub struct ModalModel {
    pub room: RoomDims,
    pub c: f64,
    /// Reverberation time of the diffuse field (and of the oblique modes), s.
    pub rt60_s: f64,
    pub(crate) basis: ModalBasis,
    pub(crate) modes: Vec<Mode>,
}

impl ModalModel {
    /// All modes up to `f_max`, damped for a diffuse-field reverberation time `rt60_s`.
    pub fn new(room: RoomDims, f_max: f64, rt60_s: f64, c: f64) -> Self {
        let room = room.normalized();
        let delta0 = 6.91 / rt60_s.max(0.05);
        // Diffuse-field boundary-to-volume reference ratio 2S/V (Morse & Ingard §9.5).
        let diffuse_r = (2.0 * room.surface() / room.volume().max(1e-6)).max(1e-6);

        // 1. Rectangular + Slanted or Single Gable: separable 1D cosine × 2D Legendre.
        if let Some((slope_axis, span, h0, h1, is_gable)) = room.sloped_section() {
            let cs = CrossSection2D::solve_cached(span, h0, h1, is_gable, f_max, c);
            let par_len = if slope_axis == 0 { room.length } else { room.width }.max(1e-3);
            let n_par_max = (2.0 * f_max * par_len / c).floor() as u32;
            let k_max = 2.0 * PI * f_max / c;
            let k_max_sq = k_max * k_max;

            let mut modes = Vec::new();
            for n_par in 0..=n_par_max {
                let k_par = n_par as f64 * PI / par_len;
                let k_par_sq = k_par * k_par;
                let lam_par = if n_par == 0 { 1.0 } else { 0.5 };
                let eps_par = if n_par == 0 { 1.0 } else { 2.0 };
                let r_par = 2.0 * eps_par / par_len;
                for (m2d, m) in cs.modes.iter().enumerate() {
                    let k2 = k_par_sq + m.k2;
                    if k2 > k_max_sq * (1.0 + 1e-6) {
                        continue;
                    }
                    let omega = c * k2.sqrt();
                    let kappa = ((r_par + m.gamma) / diffuse_r).clamp(0.4, 1.5);
                    let damp_factor = 1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa);
                    let delta = delta0 * damp_factor;
                    let n = if slope_axis == 0 { [m2d as u32, n_par, 0] } else { [n_par, m2d as u32, 0] };
                    modes.push(Mode { n, omega, lambda: lam_par, delta, damp_factor });
                }
            }
            return Self { room, c, rt60_s, basis: ModalBasis::Sloped { slope_axis, cs }, modes };
        }

        // 2. Non-rectangular (L/U) + Flat ceiling: exact 2D FEM × 1D vertical cosines.
        if !room.is_rectangular() && room.is_flat() {
            let floor = FloorModes2D::solve_cached(room, f_max, c);
            let h = room.height.max(1e-3);
            let nz_max = (2.0 * f_max * h / c).floor() as u32;
            let k_max = 2.0 * PI * f_max / c;
            let k_max_sq = k_max * k_max;
            let mut modes = Vec::new();
            for nz in 0..=nz_max {
                let kz = nz as f64 * PI / h;
                let kz_sq = kz * kz;
                let lam_z = if nz == 0 { 1.0 } else { 0.5 };
                let eps_z = if nz == 0 { 1.0 } else { 2.0 };
                let r_z = 2.0 * eps_z / h;
                for (m2d, m) in floor.modes.iter().enumerate() {
                    let k2 = kz_sq + m.k2;
                    if k2 > k_max_sq * (1.0 + 1e-6) {
                        continue;
                    }
                    let omega = c * k2.sqrt();
                    let kappa = ((r_z + m.gamma) / diffuse_r).clamp(0.4, 1.5);
                    let damp_factor = 1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa);
                    let delta = delta0 * damp_factor;
                    modes.push(Mode { n: [m2d as u32, 0, nz], omega, lambda: lam_z, delta, damp_factor });
                }
            }
            return Self { room, c, rt60_s, basis: ModalBasis::Floor2D { floor }, modes };
        }

        // 3. General 3D non-separable room: DoubleGable attic, or L/U with non-flat ceiling.
        if !room.is_flat() || !room.is_rectangular() {
            let modal3d = Modal3D::solve_cached(room, f_max, c);
            let mut modes = Vec::with_capacity(modal3d.modes.len());
            for (mi, m) in modal3d.modes.iter().enumerate() {
                let omega = c * m.k2.sqrt();
                let kappa = (m.gamma / diffuse_r).clamp(0.4, 1.5);
                let damp_factor = 1.0 - BOUNDARY_ABSORPTION_SHARE * (1.0 - kappa);
                let delta = delta0 * damp_factor;
                modes.push(Mode { n: [mi as u32, 0, 0], omega, lambda: 1.0, delta, damp_factor });
            }
            return Self { room, c, rt60_s, basis: ModalBasis::Full3D { modal3d }, modes };
        }

        // 4. Rectangular + Flat ceiling: exact analytical 3D cosines.
        let h = room.mean_height();
        let l = [room.width, room.length, h];
        let nmax: Vec<u32> = l.iter().map(|li| (2.0 * f_max * li / c).floor() as u32).collect();
        let mut modes = Vec::new();
        for nx in 0..=nmax[0] {
            for ny in 0..=nmax[1] {
                for nz in 0..=nmax[2] {
                    let n = [nx, ny, nz];
                    let f = c / 2.0
                        * ((nx as f64 / l[0]).powi(2) + (ny as f64 / l[1]).powi(2) + (nz as f64 / l[2]).powi(2)).sqrt();
                    if f > f_max {
                        continue;
                    }
                    let lambda = n.iter().map(|&k| if k == 0 { 1.0 } else { 0.5 }).product();
                    let damp_factor = mode_damping_factor(room, n);
                    let delta = delta0 * damp_factor;
                    modes.push(Mode { n, omega: 2.0 * PI * f, lambda, delta, damp_factor });
                }
            }
        }
        Self { room, c, rt60_s, basis: ModalBasis::Box, modes }
    }

    /// True if [`Self::new`] with these arguments returns without solving for the modes: the room
    /// is a box with a flat ceiling and no bay (closed-form modes), or its solved modes are cached.
    pub fn is_ready(room: RoomDims, f_max: f64, c: f64) -> bool {
        let room = room.normalized();
        if let Some((_, span, h0, h1, is_gable)) = room.sloped_section() {
            return CrossSection2D::is_cached(span, h0, h1, is_gable, f_max, c);
        }
        if !room.is_rectangular() && room.is_flat() {
            return FloorModes2D::is_cached(room, f_max, c);
        }
        if !room.is_flat() || !room.is_rectangular() {
            return Modal3D::is_cached(room, f_max, c);
        }
        true
    }

    /// True if mode shapes factor as `f_x(x, z) * f_y(y, z) * f_z(z)` (fast separable heatmap path).
    #[inline]
    pub(crate) fn is_separable_xy(&self) -> bool {
        matches!(self.basis, ModalBasis::Box | ModalBasis::Sloped { .. })
    }

    /// Return a clone with a different diffuse-field `rt60_s` without re-solving the modes.
    pub fn with_rt60(&self, rt60_s: f64) -> Self {
        let delta0 = 6.91 / rt60_s.max(0.05);
        let mut out = self.clone();
        out.rt60_s = rt60_s;
        for m in &mut out.modes {
            m.delta = delta0 * m.damp_factor;
        }
        out
    }

    /// Rescale each mode's boundary-to-volume damping factor for a different `boundary_share`
    /// without re-solving room eigenmodes. Must be called once on a fresh model constructed with
    /// [`BOUNDARY_ABSORPTION_SHARE`].
    pub fn apply_boundary_share(&mut self, boundary_share: f64) {
        let share = boundary_share.clamp(0.0, 1.0);
        let delta0 = 6.91 / self.rt60_s.max(0.05);
        for m in &mut self.modes {
            let one_minus_kappa = (1.0 - m.damp_factor) / BOUNDARY_ABSORPTION_SHARE;
            m.damp_factor = (1.0 - share * one_minus_kappa).clamp(0.25, 1.5);
            m.delta = delta0 * m.damp_factor;
        }
    }

    /// True only when mode `idx` is an unambiguously pure vertical axial mode (`[0, 0, nz]`).
    pub(crate) fn is_pure_vertical_mode(&self, idx: usize) -> bool {
        let Some(m) = self.modes.get(idx) else { return false };
        match self.basis {
            ModalBasis::Box => m.n[0] == 0 && m.n[1] == 0 && m.n[2] > 0,
            ModalBasis::Floor2D { .. } => m.n[0] == 0 && m.n[2] > 0,
            _ => false,
        }
    }

    /// Relative Morse & Ingard vertical-wall pressure coupling factor (`0.5..=1.0`) for mode `idx`
    /// compared against a horizontal/oblique mode striking both wall pairs (`eps_x = eps_y = 2`).
    pub(crate) fn vertical_wall_coupling(&self, idx: usize) -> f64 {
        if self.is_pure_vertical_mode(idx) {
            return 0.5;
        }
        let Some(m) = self.modes.get(idx) else { return 1.0 };
        match &self.basis {
            ModalBasis::Box => {
                let eps_x = if m.n[0] > 0 { 2.0 } else { 1.0 };
                let eps_y = if m.n[1] > 0 { 2.0 } else { 1.0 };
                let sx = self.room.length;
                let sy = self.room.width;
                (0.5 * (eps_x * sx + eps_y * sy) / (sx + sy).max(1e-6)).clamp(0.5, 1.0)
            }
            ModalBasis::Floor2D { floor } => {
                let m2d = m.n[0] as usize;
                if let Some(fm) = floor.modes.get(m2d) {
                    let perim: f64 = self.room.wall_segments().into_iter().map(|s| s.len()).sum();
                    let area = self.room.floor_area().max(1e-6);
                    if perim > 1e-6 {
                        return (0.5 * fm.gamma * area / perim).clamp(0.5, 1.0);
                    }
                }
                1.0
            }
            ModalBasis::Sloped { slope_axis, cs } => {
                let m2d = m.n[0] as usize;
                let n_par = m.n[1];
                if let Some(fm) = cs.modes.get(m2d) {
                    let l_par = if *slope_axis == 0 { self.room.length } else { self.room.width }.max(1e-6);
                    let eps_par = if n_par > 0 { 2.0 } else { 1.0 };
                    let vol = self.room.volume().max(1e-6);
                    let s_walls = self.room.wall_area_total().max(1e-6);
                    let gamma_w = 2.0 * eps_par / l_par + fm.gamma_walls;
                    return (0.5 * gamma_w * vol / s_walls).clamp(0.5, 1.0);
                }
                1.0
            }
            ModalBasis::Full3D { modal3d } => {
                let m3d = m.n[0] as usize;
                if let Some(fm) = modal3d.modes.get(m3d) {
                    let vol = self.room.volume().max(1e-6);
                    let s_walls = self.room.wall_area_total().max(1e-6);
                    return (0.5 * fm.gamma_walls * vol / s_walls).clamp(0.5, 1.0);
                }
                1.0
            }
        }
    }

    pub fn mode_count(&self) -> usize {
        self.modes.len()
    }

    /// Number of x-axis basis entries (`n[0]`) for separable heatmap evaluation.
    pub(crate) fn ix_count(&self) -> usize {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 0, cs } => cs.modes.len().max(1),
            ModalBasis::Floor2D { floor } => floor.modes.len().max(1),
            ModalBasis::Full3D { modal3d } => modal3d.modes.len().max(1),
            _ => self.modes.iter().map(|m| m.n[0] as usize).max().unwrap_or(0) + 1,
        }
    }

    /// Number of y-axis basis entries (`n[1]`) for separable heatmap evaluation.
    pub(crate) fn iy_count(&self) -> usize {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 1, cs } => cs.modes.len().max(1),
            ModalBasis::Floor2D { .. } | ModalBasis::Full3D { .. } => 1,
            _ => self.modes.iter().map(|m| m.n[1] as usize).max().unwrap_or(0) + 1,
        }
    }

    /// Number of z-axis basis entries (`n[2]`; `1` for sloped/3D rooms since `z` is in the basis).
    pub(crate) fn iz_count(&self) -> usize {
        match &self.basis {
            ModalBasis::Box | ModalBasis::Floor2D { .. } => {
                self.modes.iter().map(|m| m.n[2] as usize).max().unwrap_or(0) + 1
            }
            ModalBasis::Sloped { .. } | ModalBasis::Full3D { .. } => 1,
        }
    }

    /// Evaluate the x-index basis factors at `(x, z)` into `out[..self.ix_count()]` (separable modes only).
    pub(crate) fn eval_x_into(&self, x: f64, z: f64, out: &mut [f64]) {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 0, cs } => cs.eval_into(x, z, &mut out[..cs.modes.len()]),
            ModalBasis::Box | ModalBasis::Sloped { .. } => {
                let step = PI * x / self.room.width;
                for (k, dst) in out[..self.ix_count()].iter_mut().enumerate() {
                    *dst = (k as f64 * step).cos();
                }
            }
            ModalBasis::Floor2D { .. } | ModalBasis::Full3D { .. } => {}
        }
    }

    /// Evaluate the y-index basis factors at `(y, z)` into `out[..self.iy_count()]` (separable modes only).
    pub(crate) fn eval_y_into(&self, y: f64, z: f64, out: &mut [f64]) {
        match &self.basis {
            ModalBasis::Sloped { slope_axis: 1, cs } => cs.eval_into(y, z, &mut out[..cs.modes.len()]),
            ModalBasis::Box | ModalBasis::Sloped { .. } => {
                let step = PI * y / self.room.length;
                for (k, dst) in out[..self.iy_count()].iter_mut().enumerate() {
                    *dst = (k as f64 * step).cos();
                }
            }
            ModalBasis::Floor2D { .. } | ModalBasis::Full3D { .. } => {}
        }
    }

    /// Evaluate the z-index basis factors at `z` into `out[..self.iz_count()]`.
    pub(crate) fn eval_z_into(&self, z: f64, out: &mut [f64]) {
        match &self.basis {
            ModalBasis::Box | ModalBasis::Floor2D { .. } => {
                let step = PI * z / self.room.height.max(1e-3);
                for (k, dst) in out[..self.iz_count()].iter_mut().enumerate() {
                    *dst = (k as f64 * step).cos();
                }
            }
            ModalBasis::Sloped { .. } | ModalBasis::Full3D { .. } => {
                if !out.is_empty() {
                    out[0] = 1.0;
                }
            }
        }
    }

    /// Evaluate all mode shapes at `p` directly into `out` (`out.len() == self.modes.len()`).
    pub(crate) fn shapes_into(&self, p: &Point3, out: &mut [f64]) {
        debug_assert_eq!(out.len(), self.modes.len());
        match &self.basis {
            ModalBasis::Box | ModalBasis::Sloped { .. } => {
                let mut tx = vec![0.0; self.ix_count()];
                let mut ty = vec![0.0; self.iy_count()];
                let mut tz = vec![0.0; self.iz_count()];
                self.eval_x_into(p.x, p.z, &mut tx);
                self.eval_y_into(p.y, p.z, &mut ty);
                self.eval_z_into(p.z, &mut tz);
                for (dst, m) in out.iter_mut().zip(&self.modes) {
                    *dst = tx[m.n[0] as usize] * ty[m.n[1] as usize] * tz[m.n[2] as usize];
                }
            }
            ModalBasis::Floor2D { floor } => {
                let mut f2d = vec![0.0; floor.modes.len()];
                floor.eval_into(p.x, p.y, &mut f2d);
                let mut tz = vec![0.0; self.iz_count()];
                self.eval_z_into(p.z, &mut tz);
                for (dst, m) in out.iter_mut().zip(&self.modes) {
                    *dst = f2d[m.n[0] as usize] * tz[m.n[2] as usize];
                }
            }
            ModalBasis::Full3D { modal3d } => {
                modal3d.eval_into(p.x, p.y, p.z, out);
            }
        }
    }

    /// For `Floor2D`, evaluate the 2D floor basis `φ_a(x, y)` into `out[..floor_mode_count]`.
    pub(crate) fn eval_floor2d_into(&self, x: f64, y: f64, out: &mut [f64]) -> bool {
        if let ModalBasis::Floor2D { floor } = &self.basis {
            floor.eval_into(x, y, &mut out[..floor.modes.len()]);
            true
        } else {
            false
        }
    }

    /// Number of 2D floor modes (for `Floor2D`), or `0` for other bases.
    pub(crate) fn floor2d_count(&self) -> usize {
        if let ModalBasis::Floor2D { floor } = &self.basis {
            floor.modes.len()
        } else {
            0
        }
    }

    /// Lowest non-zero mode frequencies (Hz) and their index triples, sorted.
    pub fn lowest_modes(&self, n: usize) -> Vec<(f64, [u32; 3])> {
        self.lowest_mode_indices(n).into_iter().map(|i| (self.modes[i].omega / (2.0 * PI), self.modes[i].n)).collect()
    }

    /// Indices into `self.modes` of the `n` lowest non-zero modes, sorted ascending by frequency.
    pub(crate) fn lowest_mode_indices(&self, n: usize) -> Vec<usize> {
        let mut v: Vec<(f64, usize)> =
            self.modes.iter().enumerate().filter(|(_, m)| m.omega > 1e-3).map(|(i, m)| (m.omega, i)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.truncate(n);
        v.into_iter().map(|(_, i)| i).collect()
    }

    /// Time mode `n` takes to decay by 60 dB once excited, s (6.91 / δₙ).
    pub fn mode_t60(&self, n: [u32; 3]) -> f64 {
        if let Some(m) = self.modes.iter().find(|m| m.n == n) {
            return 6.91 / m.delta.max(1e-6);
        }
        6.91 / (6.91 / self.rt60_s.max(0.05) * mode_damping_factor(self.room, n))
    }

    /// Time `self.modes[idx]` takes to decay by 60 dB once excited, s.
    pub(crate) fn mode_t60_at(&self, idx: usize) -> f64 {
        6.91 / self.modes[idx].delta.max(1e-6)
    }

    /// Normalised modal pressure magnitude at `p` in `0..=1` for `self.modes[idx]`.
    pub(crate) fn mode_strength_at(&self, idx: usize, p: &Point3) -> f64 {
        let m = self.modes[idx];
        match &self.basis {
            ModalBasis::Box => {
                let h = self.room.mean_height();
                ((m.n[0] as f64 * PI * p.x / self.room.width).cos()
                    * (m.n[1] as f64 * PI * p.y / self.room.length).cos()
                    * (m.n[2] as f64 * PI * p.z / h).cos())
                .abs()
            }
            ModalBasis::Sloped { slope_axis, cs } => {
                let (m2d, n_par, par_pos, par_len, u) = if *slope_axis == 0 {
                    (m.n[0] as usize, m.n[1], p.y, self.room.length, p.x)
                } else {
                    (m.n[1] as usize, m.n[0], p.x, self.room.width, p.y)
                };
                let vals = cs.eval(u, p.z);
                let phi = vals.get(m2d).copied().unwrap_or(0.0);
                let pk = cs.modes.get(m2d).map_or(1.0, |md| md.max_abs).max(1e-6);
                let par = (n_par as f64 * PI * par_pos / par_len).cos();
                ((phi / pk) * par).abs().clamp(0.0, 1.0)
            }
            ModalBasis::Floor2D { floor } => {
                let m2d = m.n[0] as usize;
                let nz = m.n[2];
                let phi = floor.eval_one(m2d, p.x, p.y);
                let pk = floor.modes.get(m2d).map_or(1.0, |md| md.max_abs).max(1e-6);
                let cz = (nz as f64 * PI * p.z / self.room.height.max(1e-3)).cos();
                ((phi / pk) * cz).abs().clamp(0.0, 1.0)
            }
            ModalBasis::Full3D { modal3d } => {
                let mi = m.n[0] as usize;
                let val = modal3d.eval_one(mi, p.x, p.y, p.z);
                let pk = modal3d.modes.get(mi).map_or(1.0, |md| md.max_abs).max(1e-6);
                (val / pk).abs().clamp(0.0, 1.0)
            }
        }
    }

    /// Human-readable label for `self.modes[idx]`.
    pub(crate) fn mode_label(&self, idx: usize) -> String {
        let m = self.modes[idx];
        let ord = |k: u32| match k {
            1 => "1st".to_string(),
            2 => "2nd".to_string(),
            3 => "3rd".to_string(),
            _ => format!("{k}th"),
        };
        match &self.basis {
            ModalBasis::Box => {
                let n = m.n;
                match (n[0] > 0, n[1] > 0, n[2] > 0) {
                    (true, false, false) => format!("Width {}", ord(n[0])),
                    (false, true, false) => format!("Length {}", ord(n[1])),
                    (false, false, true) => format!("Height {}", ord(n[2])),
                    (true, true, true) => format!("Oblique ({},{},{})", n[0], n[1], n[2]),
                    _ => format!("Tangential ({},{},{})", n[0], n[1], n[2]),
                }
            }
            ModalBasis::Sloped { slope_axis, cs } => {
                let (m2d, n_par, par_name, slope_name, pair_tag) = if *slope_axis == 0 {
                    (m.n[0] as usize, m.n[1], "Length", "Width", "W–H")
                } else {
                    (m.n[1] as usize, m.n[0], "Width", "Length", "L–H")
                };
                if m2d == 0 {
                    return format!("{par_name} {}", ord(n_par));
                }
                let u_frac = cs.modes.get(m2d).map_or(0.5, |md| md.u_energy_frac);
                if n_par == 0 {
                    if u_frac > 0.80 {
                        let k = cs.modes[1..=m2d].iter().filter(|md| md.u_energy_frac > 0.80).count() as u32;
                        format!("{slope_name} {} (sloped)", ord(k.max(1)))
                    } else if u_frac < 0.20 {
                        let k = cs.modes[1..=m2d].iter().filter(|md| md.u_energy_frac < 0.20).count() as u32;
                        format!("Height {} (sloped)", ord(k.max(1)))
                    } else {
                        format!("Sloped ({pair_tag})")
                    }
                } else if u_frac > 0.85 {
                    format!("Tangential ({par_name}/{slope_name})")
                } else {
                    "Oblique (sloped)".to_string()
                }
            }
            ModalBasis::Floor2D { floor } => {
                let m2d = m.n[0] as usize;
                let nz = m.n[2];
                if m2d == 0 {
                    return format!("Height {}", ord(nz));
                }
                let shape_tag = match self.room.footprint {
                    Footprint::LShape { .. } => "L-room",
                    Footprint::UShape { .. } => "U-room",
                    Footprint::Polygon(_) => "Custom",
                    Footprint::Rectangle => "Room",
                };
                let xf = floor.modes.get(m2d).map_or(0.5, |md| md.x_energy_frac);
                if nz == 0 {
                    if xf > 0.80 {
                        format!("Width mode ({shape_tag})")
                    } else if xf < 0.20 {
                        format!("Length mode ({shape_tag})")
                    } else {
                        format!("Coupled {} ({shape_tag})", ord(m2d as u32))
                    }
                } else {
                    format!("3D mode ({shape_tag}, H{})", nz)
                }
            }
            ModalBasis::Full3D { modal3d } => {
                let mi = m.n[0] as usize;
                let [fx, fy, fz] = modal3d.modes.get(mi).map_or([0.33, 0.33, 0.34], |md| md.energy_frac);
                let tag = if matches!(self.room.ceiling, Ceiling::DoubleGable { .. }) { "attic" } else { "3D" };
                if fx > 0.78 {
                    let k = modal3d.modes[1..=mi].iter().filter(|md| md.energy_frac[0] > 0.78).count() as u32;
                    format!("Width {} ({tag})", ord(k.max(1)))
                } else if fy > 0.78 {
                    let k = modal3d.modes[1..=mi].iter().filter(|md| md.energy_frac[1] > 0.78).count() as u32;
                    format!("Length {} ({tag})", ord(k.max(1)))
                } else if fz > 0.75 {
                    let k = modal3d.modes[1..=mi].iter().filter(|md| md.energy_frac[2] > 0.75).count() as u32;
                    format!("Height {} ({tag})", ord(k.max(1)))
                } else if fz < 0.15 {
                    format!("Tangential ({tag})")
                } else {
                    format!("Oblique ({tag})")
                }
            }
        }
    }

    /// Mode shapes at `p` (one value per mode).
    pub fn shapes(&self, p: &Point3) -> Vec<f64> {
        let mut out = vec![0.0; self.modes.len()];
        self.shapes_into(p, &mut out);
        out
    }

    /// Transfer function at `freqs`, normalised so a free-field source would give 1/r.
    pub fn transfer(&self, src: &[f64], rcv: &[f64], freqs: &[f64]) -> Vec<Complex64> {
        let v = self.room.volume();
        let scale = 4.0 * PI * self.c * self.c / v;
        let weights: Vec<f64> =
            self.modes.iter().zip(src.iter().zip(rcv)).map(|(m, (s, r))| s * r / m.lambda).collect();
        freqs
            .iter()
            .map(|&f| {
                let w = 2.0 * PI * f;
                let mut acc = Complex64::new(0.0, 0.0);
                for (m, &g) in self.modes.iter().zip(&weights) {
                    if g == 0.0 {
                        continue;
                    }
                    acc += g / Complex64::new(m.omega * m.omega - w * w, 2.0 * m.delta * w);
                }
                acc * scale
            })
            .collect()
    }
}

/// Fine grid the model is evaluated on before smoothing (1/48 octave).
pub(super) fn fine_grid() -> Vec<f64> {
    let n = (48.0 * (330.0f64 / 18.0).log2()).ceil() as usize + 1;
    log_grid(18.0, 330.0, n)
}

/// Smooth a power curve on the log-spaced `fine` grid to 1/`frac` octave on `grid`, dB.
pub(super) fn smooth_log(fine: &[f64], power: &[f64], grid: &[f64], frac: f64) -> Vec<f64> {
    let k = 2f64.powf(1.0 / (2.0 * frac));
    grid.iter()
        .map(|&f| {
            let (mut s, mut n) = (0.0, 0usize);
            for (ff, p) in fine.iter().zip(power) {
                if *ff >= f / k && *ff <= f * k {
                    s += p;
                    n += 1;
                }
            }
            10.0 * (s / n.max(1) as f64).max(1e-30).log10()
        })
        .collect()
}

/// Local linear regression in log frequency over a window `octaves` wide (for the smooth source
/// corrections). Unlike a moving average it follows slopes without bias, also at the band edges
/// — a speaker's 24 dB/octave roll-off must not leak into the room's fine structure.
pub(super) fn smooth_db(grid: &[f64], y: &[f64], octaves: f64) -> Vec<f64> {
    grid.iter()
        .map(|&f| {
            let pts: Vec<(f64, f64)> = grid
                .iter()
                .zip(y)
                .map(|(g, v)| ((g / f).log2(), *v))
                .filter(|(x, _)| x.abs() <= octaves / 2.0)
                .collect();
            let n = pts.len().max(1) as f64;
            let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
            let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
            let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
            let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
            let b = if sxx > 1e-12 { sxy / sxx } else { 0.0 };
            my - b * mx
        })
        .collect()
}
