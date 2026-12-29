//! Hybrid 2D-FEM × vertical-Legendre 3D modal solver and shared Modal3D evaluation.

use super::floor2d::{q2_derivs, q2_shapes, FloorModes2D};
use super::modal3d_gable::VerticalMatrices;
use super::{bays_key, footprint_key, notches_key, weyl_safe_fmax, MAX_HYBRID_BASIS};
use crate::modal2d::{gauss_legendre, legendre_values, solve_gen_sym_eig, SolveCache};
use crate::room::{Ceiling, RoomDims};
use std::f64::consts::PI;
use std::sync::Arc;

/// One 3D eigenmode `ψ_m(x, y, z)` normalized so `(1/V) ∭ ψ² dV = 1`.
#[derive(Clone, Debug)]
pub(crate) struct Mode3D {
    /// Squared 3D wavenumber `k²` (1/m²).
    pub(crate) k2: f64,
    /// Symmetry sector index for quarter-room DoubleGable (`0=(E,E), 1=(E,O), 2=(O,E), 3=(O,O)`),
    /// or `0` for hybrid 2D-FEM × vertical-Legendre.
    pub(super) sector: u8,
    /// Expansion coefficients in the sector/hybrid basis, scaled so `(1/V) ∭ ψ² dV = 1`.
    pub(super) coeffs: Vec<f64>,
    /// Boundary-to-volume ratio `γ = (∬_{∂Ω} ψ² dS) / (∭_Ω ψ² dV)` (1/m).
    pub(crate) gamma: f64,
    /// Vertical-wall-only portion of `gamma` (excluding floor and ceiling).
    pub(crate) gamma_walls: f64,
    /// Energy fractions `(fx, fy, fz)` along `x`, `y`, `z` (for human-readable mode labels).
    pub(crate) energy_frac: [f64; 3],
    /// Approximate peak `|ψ_m(x, y, z)|` over the room (for normalizing `at_seat`).
    pub(crate) max_abs: f64,
}

#[derive(Clone, Debug)]
pub(super) enum Basis3D {
    /// Quarter-room symmetric Legendre basis on `[0, W/2] × [0, L/2] × [-1, 1]` for DoubleGable.
    QuarterPoly {
        /// Index triples `(p, q, r)` for each of the 4 sectors `(odd_x, odd_y)`.
        sector_triples: [Vec<(usize, usize, usize)>; 4],
        p_max: usize,
        q_max: usize,
        r_max: usize,
    },
    /// Hybrid 2D floor FEM modes × vertical Legendre polynomials `P_r(η)` for L/U + sloped ceiling.
    HybridFem {
        floor: Arc<FloorModes2D>,
        /// Pairs `(floor_mode_idx, r)` in the coupled 3D basis.
        pairs: Vec<(usize, usize)>,
        r_max: usize,
    },
}

/// Solved 3D non-separable room eigenmodes up to `f_max`.
#[derive(Clone, Debug)]
pub(crate) struct Modal3D {
    pub(super) room: RoomDims,
    pub(super) basis: Basis3D,
    pub(crate) modes: Vec<Mode3D>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Modal3DCacheKey {
    w: u64,
    l: u64,
    h: u64,
    c_tag: u8,
    c_dir: u8,
    c_p0: u64,
    c_p1: u64,
    fp_tag: u8,
    fp_dir: u8,
    fp_p0: u64,
    fp_p1: u64,
    fp_p2: u64,
    notches: [[u64; 3]; 4],
    bays: [[u64; 5]; 4],
    f_max: u64,
    c: u64,
}

impl Modal3DCacheKey {
    fn new(r: RoomDims, f_max: f64, c: f64) -> Self {
        let (c_tag, c_dir, c_p0, c_p1) = ceiling_key(r.ceiling);
        let (fp_tag, fp_dir, fp_p0, fp_p1, fp_p2) = footprint_key(r.footprint);
        Self {
            w: r.width.to_bits(),
            l: r.length.to_bits(),
            h: r.height.to_bits(),
            c_tag,
            c_dir,
            c_p0,
            c_p1,
            fp_tag,
            fp_dir,
            fp_p0,
            fp_p1,
            fp_p2,
            notches: notches_key(&r),
            bays: bays_key(&r),
            f_max: f_max.to_bits(),
            c: c.to_bits(),
        }
    }
}

static MODAL3D_CACHE: SolveCache<Modal3DCacheKey, Modal3D> = SolveCache::new(12);

fn ceiling_key(c: Ceiling) -> (u8, u8, u64, u64) {
    match c {
        Ceiling::Flat => (0, 0, 0, 0),
        Ceiling::Slanted { high_wall, high_height } => (1, high_wall.index() as u8, high_height.to_bits(), 0),
        Ceiling::Gable { ridge, peak_height } => (2, ridge.index() as u8, peak_height.to_bits(), 0),
        Ceiling::DoubleGable { flat_height, slope_run } => (3, 0, flat_height.to_bits(), slope_run.to_bits()),
    }
}

impl Modal3D {
    /// Solve (or fetch from cache) all 3D rigid-wall eigenmodes up to `f_max`.
    pub(crate) fn solve_cached(room: RoomDims, f_max: f64, c: f64) -> Arc<Self> {
        let r = room.normalized();
        MODAL3D_CACHE.get_or_solve(Modal3DCacheKey::new(r, f_max, c), || {
            if r.is_rectangular() && matches!(r.ceiling, Ceiling::DoubleGable { .. }) {
                Self::solve_double_gable_rect(r, f_max, c)
            } else {
                Self::solve_hybrid_fem(r, f_max, c)
            }
        })
    }

    /// True if [`Self::solve_cached`] with the same arguments would return without solving.
    pub(crate) fn is_cached(room: RoomDims, f_max: f64, c: f64) -> bool {
        MODAL3D_CACHE.contains(&Modal3DCacheKey::new(room.normalized(), f_max, c))
    }

    /// Hybrid 3D solver for L/U-shaped rooms with any non-flat ceiling: couples cached 2D floor
    /// FEM modes `φ_a(x, y)` with mapped vertical Legendre polynomials `P_r(η)`.
    ///
    /// With a bay, the ceiling height `h(x, y)` it samples ([`RoomDims::ceiling_height_at`]) is the
    /// main room's sloped ceiling over the main room and the bay's flat one past the opening. Where
    /// the bay's ceiling is lower than the main room's along the opening, `h` steps down there: the
    /// mapping `z = η h(x, y)` steps with it, the step's slope is not in the gradient terms and the
    /// vertical face above the opening is not a wall of its own. The volume, floor and ceiling
    /// terms follow `h` on each side (sampled at the quadrature points of each floor cell).
    pub(super) fn solve_hybrid_fem(room: RoomDims, f_max: f64, c: f64) -> Self {
        let r = room.normalized();
        let full_vol = r.volume().max(1e-6);
        let max_grad = r.slope_angle_deg().to_radians().tan();
        // Steep roofs require extra horizontal modes to relax mapped vertical-wall boundary
        // derivative locking (∂ψ̃/∂n_xy ∝ (∂h/∂n_xy) ∂ψ̃/∂η) and extra vertical order.
        let steep_extra = (max_grad - 0.30).clamp(0.0, 1.5);
        let headroom = 1.45 + 0.45 * steep_extra;
        let f_eff = f_max.max(1.0).min(weyl_safe_fmax(full_vol, c.max(1.0), MAX_HYBRID_BASIS, 1.0, headroom));
        let k_max = 2.0 * PI * f_eff / c.max(1.0);
        let k_max_sq = k_max * k_max * (1.0 + 1e-4);

        let floor_oversample = 1.12 + 0.35 * steep_extra;
        let floor = FloorModes2D::solve_cached(r, f_eff * floor_oversample, c);
        let h_max = r.max_height();
        let r_ord = ((1.60 * (2.0 * f_eff * h_max / c) + 4.0 + 1.5 * steep_extra).ceil() as usize).clamp(4, 14);

        // Select coupled `(floor_mode, r)` pairs via dimensionless elliptic frequency truncation
        // so horizontal 2D floor modes and vertical Legendre polynomials P_r(η) are kept on equal
        // resolution footing (with expanded horizontal cutoff on steep pitches to resolve the
        // wall-normal gradient coupling of `r >= 1` modes).
        let rf = (r_ord.saturating_sub(1)).max(1) as f64;
        let k_max_2 = k_max * k_max;
        let cutoff = 1.28 + 0.85 * steep_extra;
        let mut ranked: Vec<(f64, usize, usize)> = Vec::new();
        for (mi, fm) in floor.modes.iter().enumerate() {
            let rh2 = fm.k2 / k_max_2.max(1e-12);
            if rh2 > cutoff {
                continue;
            }
            for rv in 0..r_ord {
                let rz = rv as f64 / rf;
                let e = rh2 + rz * rz;
                if e <= cutoff {
                    ranked.push((e, mi, rv));
                }
            }
        }
        if ranked.len() > MAX_HYBRID_BASIS {
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            ranked.truncate(MAX_HYBRID_BASIS);
        }
        let pairs: Vec<(usize, usize)> = ranked.into_iter().map(|(_, mi, rv)| (mi, rv)).collect();
        if floor.modes.is_empty() || pairs.is_empty() {
            return Self { room: r, basis: Basis3D::HybridFem { floor, pairs, r_max: 0 }, modes: Vec::new() };
        }

        let m2 = pairs.iter().map(|&(mi, _)| mi).max().unwrap_or(0) + 1;
        let rc = pairs.iter().map(|&(_, rv)| rv).max().unwrap_or(0) + 1;
        let vert = VerticalMatrices::new(rc);
        let mats = assemble_floor_2d_matrices(&r, &floor, m2);
        let wall_m = assemble_wall_boundary_matrix(&r, &floor, m2);
        let (m_mat, k_mat, kx_mat, ky_mat) = assemble_coupled_3d_system(&pairs, m2, rc, &mats, &vert);
        let n = pairs.len();
        let (eigvals, eigvecs) = solve_gen_sym_eig(&k_mat, &m_mat, n, k_max_sq);
        // Scale eigenvectors by the mesh-integrated volume (`mats.a_h[0] = ∬ h φ₀² dA` for constant φ₀ = 1)
        // so `(1/V_mesh) ∭ ψ² dV = 1` holds even when the floor mesh approximates angled bays.
        let mesh_vol = mats.a_h.first().copied().filter(|&v| v > 1e-6).unwrap_or(full_vol);
        let modes = extract_hybrid_modes(
            &eigvals,
            &eigvecs,
            &pairs,
            m2,
            rc,
            k_max_sq,
            mesh_vol.sqrt(),
            &vert,
            &mats,
            &wall_m,
            &kx_mat,
            &ky_mat,
        );

        let mut out = Self { room: r, basis: Basis3D::HybridFem { floor, pairs, r_max: rc }, modes };
        out.estimate_peaks();
        out
    }

    /// Estimate each mode's peak `|ψ_m(x, y, z)|` on a coarse 3D sample grid inside the room.
    pub(super) fn estimate_peaks(&mut self) {
        let mut peaks = vec![1e-6_f64; self.modes.len()];
        let mut vals = vec![0.0; self.modes.len()];
        let (nx, ny, nz) = (10usize, 10usize, 5usize);
        for ix in 0..=nx {
            let x = (ix as f64 / nx as f64) * self.room.width;
            for iy in 0..=ny {
                let y = (iy as f64 / ny as f64) * self.room.length;
                if !self.room.contains_xy(x, y) {
                    continue;
                }
                let h = self.room.ceiling_height_at(x, y);
                for iz in 0..=nz {
                    let z = (iz as f64 / nz as f64) * h;
                    self.eval_into(x, y, z, &mut vals);
                    for (pk, &v) in peaks.iter_mut().zip(&vals) {
                        *pk = pk.max(v.abs());
                    }
                }
            }
        }
        for (m, pk) in self.modes.iter_mut().zip(peaks) {
            m.max_abs = pk;
        }
    }

    /// Evaluate every 3D mode `ψ_m(x, y, z)` into `out` (`out.len() == self.modes.len()`).
    pub(crate) fn eval_into(&self, x: f64, y: f64, z: f64, out: &mut [f64]) {
        debug_assert_eq!(out.len(), self.modes.len());
        let h = self.room.ceiling_height_at(x, y).max(1e-6);
        let eta = (2.0 * z / h - 1.0).clamp(-1.0, 1.0);
        match &self.basis {
            Basis3D::QuarterPoly { sector_triples, p_max, q_max, r_max } => {
                let hx = 0.5 * self.room.width;
                let hy = 0.5 * self.room.length;
                let xc = x.clamp(0.0, self.room.width);
                let yc = y.clamp(0.0, self.room.length);
                let (u, flip_x) = if xc <= hx {
                    (2.0 * xc / hx - 1.0, false)
                } else {
                    (2.0 * (self.room.width - xc) / hx - 1.0, true)
                };
                let (v, flip_y) = if yc <= hy {
                    (2.0 * yc / hy - 1.0, false)
                } else {
                    (2.0 * (self.room.length - yc) / hy - 1.0, true)
                };

                let mut px = vec![0.0; p_max + 1];
                let mut py = vec![0.0; q_max + 1];
                let mut pr = vec![0.0; *r_max];
                legendre_values(u, &mut px);
                legendre_values(v, &mut py);
                legendre_values(eta, &mut pr);

                // Pre-evaluate basis vectors for each of the 4 sectors.
                let mut sec_vals: [Vec<f64>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
                let mut sec_sign = [1.0_f64; 4];
                for s in 0..4usize {
                    let odd_x = (s & 2) != 0;
                    let odd_y = (s & 1) != 0;
                    let mut sgn = 1.0;
                    if odd_x && flip_x {
                        sgn = -sgn;
                    }
                    if odd_y && flip_y {
                        sgn = -sgn;
                    }
                    sec_sign[s] = sgn;
                    sec_vals[s] = sector_triples[s]
                        .iter()
                        .map(|&(p, q, r)| {
                            let ux = if odd_x { px[p + 1] - 1.0 } else { px[p] };
                            let vy = if odd_y { py[q + 1] - 1.0 } else { py[q] };
                            ux * vy * pr[r]
                        })
                        .collect();
                }

                for (dst, m) in out.iter_mut().zip(&self.modes) {
                    let s = m.sector as usize;
                    let bv = &sec_vals[s];
                    let mut sum = 0.0;
                    for (&c, &b) in m.coeffs.iter().zip(bv) {
                        sum += c * b;
                    }
                    *dst = sec_sign[s] * sum;
                }
            }
            Basis3D::HybridFem { floor, pairs, r_max } => {
                let mut f_vals = vec![0.0; floor.modes.len()];
                floor.eval_into(x, y, &mut f_vals);
                let mut pr = vec![0.0; *r_max];
                legendre_values(eta, &mut pr);
                let bv: Vec<f64> = pairs.iter().map(|&(mi, rv)| f_vals[mi] * pr[rv]).collect();
                for (dst, m) in out.iter_mut().zip(&self.modes) {
                    let mut sum = 0.0;
                    for (&c, &b) in m.coeffs.iter().zip(&bv) {
                        sum += c * b;
                    }
                    *dst = sum;
                }
            }
        }
    }

    /// Evaluate a single 3D mode `m_idx` at `(x, y, z)`.
    pub(crate) fn eval_one(&self, m_idx: usize, x: f64, y: f64, z: f64) -> f64 {
        let mut all = vec![0.0; self.modes.len()];
        self.eval_into(x, y, z, &mut all);
        all.get(m_idx).copied().unwrap_or(0.0)
    }
}

pub(super) struct Floor2DMatrices {
    pub(super) a_h: Vec<f64>,
    pub(super) bx_h: Vec<f64>,
    pub(super) by_h: Vec<f64>,
    pub(super) cx_mat: Vec<f64>,
    pub(super) cy_mat: Vec<f64>,
    pub(super) d_inv: Vec<f64>,
    pub(super) d_gx2: Vec<f64>,
    pub(super) d_gy2: Vec<f64>,
    pub(super) floor_m: Vec<f64>,
    pub(super) ceil_m: Vec<f64>,
}

fn assemble_floor_2d_matrices(r: &RoomDims, floor: &FloorModes2D, m2: usize) -> Floor2DMatrices {
    if let Some(mesh) = &floor.tri_mesh {
        return super::tri2d::assemble_floor_2d_matrices_tri(r, mesh, &floor.modes, m2);
    }
    // 5×5 Gauss-Legendre per active Q2 cell improves accuracy across non-aligned roof creases.
    let (gp, gw) = gauss_legendre(5);
    let mut a_h = vec![0.0; m2 * m2];
    let mut bx_h = vec![0.0; m2 * m2];
    let mut by_h = vec![0.0; m2 * m2];
    let mut cx_mat = vec![0.0; m2 * m2];
    let mut cy_mat = vec![0.0; m2 * m2];
    let mut d_inv = vec![0.0; m2 * m2];
    let mut d_gx2 = vec![0.0; m2 * m2];
    let mut d_gy2 = vec![0.0; m2 * m2];
    let mut floor_m = vec![0.0; m2 * m2];
    let mut ceil_m = vec![0.0; m2 * m2];
    let mut phi = vec![0.0; m2];
    let mut phi_x = vec![0.0; m2];
    let mut phi_y = vec![0.0; m2];

    for cell in &floor.cells {
        let hx = cell.x1 - cell.x0;
        let hy = cell.y1 - cell.y0;
        let inv_dx = 2.0 / hx;
        let inv_dy = 2.0 / hy;
        let jac = 0.25 * hx * hy;
        for (&xi, &wx) in gp.iter().zip(&gw) {
            let x = cell.x0 + 0.5 * (1.0 + xi) * hx;
            let sx = q2_shapes(xi);
            let dsx = q2_derivs(xi);
            for (&yi, &wy) in gp.iter().zip(&gw) {
                let y = cell.y0 + 0.5 * (1.0 + yi) * hy;
                let sy = q2_shapes(yi);
                let dsy = q2_derivs(yi);
                let w = jac * wx * wy;
                let h = r.ceiling_height_at(x, y).max(1e-6);
                let (gx, gy) = r.ceiling_gradient_at(x, y);

                let mut sw = [0.0; 9];
                let mut swx = [0.0; 9];
                let mut swy = [0.0; 9];
                for a in 0..3 {
                    for b in 0..3 {
                        let idx = a * 3 + b;
                        sw[idx] = sx[a] * sy[b];
                        swx[idx] = dsx[a] * inv_dx * sy[b];
                        swy[idx] = sx[a] * dsy[b] * inv_dy;
                    }
                }
                let nodes = cell.nodes;
                for m in 0..m2 {
                    let vals = &floor.modes[m].values;
                    let (mut p0, mut px0, mut py0) = (0.0, 0.0, 0.0);
                    for k in 0..9 {
                        let vk = vals[nodes[k]];
                        p0 += sw[k] * vk;
                        px0 += swx[k] * vk;
                        py0 += swy[k] * vk;
                    }
                    phi[m] = p0;
                    phi_x[m] = px0;
                    phi_y[m] = py0;
                }
                let wh = w * h;
                let w_invh = w / h;
                let w_gx2 = w_invh * gx * gx;
                let w_gy2 = w_invh * gy * gy;
                let w_ceil = w * (1.0 + gx * gx + gy * gy).sqrt();
                for a in 0..m2 {
                    let pa = phi[a];
                    let pxa = phi_x[a];
                    let pya = phi_y[a];
                    let row = a * m2;
                    for b in 0..m2 {
                        let pb = phi[b];
                        cx_mat[row + b] += w * gx * pxa * pb;
                        cy_mat[row + b] += w * gy * pya * pb;
                    }
                    for b in a..m2 {
                        let pb = phi[b];
                        let pab = pa * pb;
                        a_h[row + b] += wh * pab;
                        bx_h[row + b] += wh * pxa * phi_x[b];
                        by_h[row + b] += wh * pya * phi_y[b];
                        d_inv[row + b] += w_invh * pab;
                        d_gx2[row + b] += w_gx2 * pab;
                        d_gy2[row + b] += w_gy2 * pab;
                        floor_m[row + b] += w * pab;
                        ceil_m[row + b] += w_ceil * pab;
                    }
                }
            }
        }
    }
    for a in 0..m2 {
        for b in (a + 1)..m2 {
            a_h[b * m2 + a] = a_h[a * m2 + b];
            bx_h[b * m2 + a] = bx_h[a * m2 + b];
            by_h[b * m2 + a] = by_h[a * m2 + b];
            d_inv[b * m2 + a] = d_inv[a * m2 + b];
            d_gx2[b * m2 + a] = d_gx2[a * m2 + b];
            d_gy2[b * m2 + a] = d_gy2[a * m2 + b];
            floor_m[b * m2 + a] = floor_m[a * m2 + b];
            ceil_m[b * m2 + a] = ceil_m[a * m2 + b];
        }
    }
    Floor2DMatrices { a_h, bx_h, by_h, cx_mat, cy_mat, d_inv, d_gx2, d_gy2, floor_m, ceil_m }
}

fn assemble_wall_boundary_matrix(r: &RoomDims, floor: &FloorModes2D, m2: usize) -> Vec<f64> {
    if let Some(mesh) = &floor.tri_mesh {
        return super::tri2d::assemble_wall_boundary_matrix_tri(r, mesh, &floor.modes, m2);
    }
    let mut wall_m = vec![0.0; m2 * m2];
    let mut phi = vec![0.0; m2];
    let (egp, egw) = gauss_legendre(4);
    let nx_c = floor.nx_cells;
    let ny_c = floor.ny_cells;
    for cell in &floor.cells {
        let hx = cell.x1 - cell.x0;
        let hy = cell.y1 - cell.y0;
        let edges = [
            (
                cell.ix == 0 || floor.cell_map[cell.iy * nx_c + (cell.ix - 1)] == usize::MAX,
                [cell.nodes[0], cell.nodes[1], cell.nodes[2]],
                cell.x0,
                cell.y0,
                cell.x0,
                cell.y1,
                hy,
            ),
            (
                cell.ix + 1 == nx_c || floor.cell_map[cell.iy * nx_c + (cell.ix + 1)] == usize::MAX,
                [cell.nodes[6], cell.nodes[7], cell.nodes[8]],
                cell.x1,
                cell.y0,
                cell.x1,
                cell.y1,
                hy,
            ),
            (
                cell.iy == 0 || floor.cell_map[(cell.iy - 1) * nx_c + cell.ix] == usize::MAX,
                [cell.nodes[0], cell.nodes[3], cell.nodes[6]],
                cell.x0,
                cell.y0,
                cell.x1,
                cell.y0,
                hx,
            ),
            (
                cell.iy + 1 == ny_c || floor.cell_map[(cell.iy + 1) * nx_c + cell.ix] == usize::MAX,
                [cell.nodes[2], cell.nodes[5], cell.nodes[8]],
                cell.x0,
                cell.y1,
                cell.x1,
                cell.y1,
                hx,
            ),
        ];
        for (is_ext, enodes, x0, y0, x1, y1, len) in edges {
            if !is_ext {
                continue;
            }
            for (&t, &wt) in egp.iter().zip(&egw) {
                let s = q2_shapes(t);
                let u = 0.5 * (1.0 + t);
                let x = x0 + u * (x1 - x0);
                let y = y0 + u * (y1 - y0);
                let ds = 0.5 * len * wt * 0.5 * r.ceiling_height_at(x, y);
                for (dst, mode) in phi.iter_mut().zip(&floor.modes[..m2]) {
                    let vals = &mode.values;
                    *dst = s[0] * vals[enodes[0]] + s[1] * vals[enodes[1]] + s[2] * vals[enodes[2]];
                }
                for a in 0..m2 {
                    for b in a..m2 {
                        wall_m[a * m2 + b] += ds * phi[a] * phi[b];
                    }
                }
            }
        }
    }
    for a in 0..m2 {
        for b in (a + 1)..m2 {
            wall_m[b * m2 + a] = wall_m[a * m2 + b];
        }
    }
    wall_m
}

fn assemble_coupled_3d_system(
    pairs: &[(usize, usize)],
    m2: usize,
    rc: usize,
    mats: &Floor2DMatrices,
    vert: &VerticalMatrices,
) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = pairs.len();
    let mut m_mat = vec![0.0; n * n];
    let mut k_mat = vec![0.0; n * n];
    let mut kx_mat = vec![0.0; n * n];
    let mut ky_mat = vec![0.0; n * n];
    for i in 0..n {
        let (hi, ri) = pairs[i];
        for j in i..n {
            let (hj, rj) = pairs[j];
            let h_ij = hi * m2 + hj;
            let h_ji = hj * m2 + hi;
            let e_ij = ri * rc + rj;
            let e_ji = rj * rc + ri;

            let ae = vert.a_eta[e_ij];
            let ce_ij = vert.c_eta[e_ij];
            let ce_ji = vert.c_eta[e_ji];
            let es = vert.e_slope[e_ij];
            let ev = vert.e_vert[e_ij];

            let m_val = 0.5 * mats.a_h[h_ij] * ae;
            let kx_val = 0.5 * mats.bx_h[h_ij] * ae - 0.5 * (mats.cx_mat[h_ij] * ce_ij + mats.cx_mat[h_ji] * ce_ji)
                + 0.5 * mats.d_gx2[h_ij] * es;
            let ky_val = 0.5 * mats.by_h[h_ij] * ae - 0.5 * (mats.cy_mat[h_ij] * ce_ij + mats.cy_mat[h_ji] * ce_ji)
                + 0.5 * mats.d_gy2[h_ij] * es;
            let kz_val = 2.0 * mats.d_inv[h_ij] * ev;
            let k_val = kx_val + ky_val + kz_val;

            m_mat[i * n + j] = m_val;
            m_mat[j * n + i] = m_val;
            k_mat[i * n + j] = k_val;
            k_mat[j * n + i] = k_val;
            kx_mat[i * n + j] = kx_val;
            kx_mat[j * n + i] = kx_val;
            ky_mat[i * n + j] = ky_val;
            ky_mat[j * n + i] = ky_val;
        }
    }
    (m_mat, k_mat, kx_mat, ky_mat)
}

#[allow(clippy::too_many_arguments)]
fn extract_hybrid_modes(
    eigvals: &[f64],
    eigvecs: &[f64],
    pairs: &[(usize, usize)],
    m2: usize,
    rc: usize,
    k_max_sq: f64,
    vol_scale: f64,
    vert: &VerticalMatrices,
    mats: &Floor2DMatrices,
    wall_m: &[f64],
    kx_mat: &[f64],
    ky_mat: &[f64],
) -> Vec<Mode3D> {
    let n = pairs.len();
    let quad = |vec: &[f64], mat: &[f64], dim: usize| -> f64 {
        let mut s = 0.0;
        for i in 0..dim {
            let vi = vec[i];
            if vi == 0.0 {
                continue;
            }
            let row = &mat[i * dim..(i + 1) * dim];
            for j in 0..dim {
                s += vi * vec[j] * row[j];
            }
        }
        s.max(0.0)
    };
    let mut floor_c = vec![0.0; m2];
    let mut ceil_c = vec![0.0; m2];
    let mut wall_c = vec![0.0; m2 * rc];
    let mut modes = Vec::new();
    for (idx, &lam) in eigvals.iter().enumerate() {
        let k2 = if lam < 1e-9 { 0.0 } else { lam };
        if k2 > k_max_sq {
            break;
        }
        let v = &eigvecs[idx * n..(idx + 1) * n];
        floor_c.fill(0.0);
        ceil_c.fill(0.0);
        wall_c.fill(0.0);
        for i in 0..n {
            let vi = v[i];
            let (hi, ri) = pairs[i];
            floor_c[hi] += vi * vert.p_m1[ri];
            ceil_c[hi] += vi * vert.p_p1[ri];
            wall_c[ri * m2 + hi] += vi;
        }
        let int_floor = quad(&floor_c, &mats.floor_m, m2);
        let int_ceil = quad(&ceil_c, &mats.ceil_m, m2);
        let mut int_walls = 0.0;
        for r_i in 0..rc {
            let w_eta = 2.0 / (2 * r_i + 1) as f64;
            int_walls += w_eta * quad(&wall_c[r_i * m2..(r_i + 1) * m2], wall_m, m2);
        }
        let gamma = int_floor + int_ceil + int_walls;
        let gamma_walls = int_walls;
        let energy_frac = if k2 > 1e-8 {
            let fx = (quad(v, kx_mat, n) / k2).clamp(0.0, 1.0);
            let fy = (quad(v, ky_mat, n) / k2).clamp(0.0, 1.0);
            let fz = (1.0 - fx - fy).clamp(0.0, 1.0);
            [fx, fy, fz]
        } else {
            [0.0, 0.0, 0.0]
        };
        let sign = v.iter().find(|&&c| c.abs() > 1e-6).map_or(1.0, |&c| if c < 0.0 { -1.0 } else { 1.0 });
        let coeffs: Vec<f64> = v.iter().map(|&c| sign * vol_scale * c).collect();
        modes.push(Mode3D { k2, sector: 0, coeffs, gamma, gamma_walls, energy_frac, max_abs: 1.0 });
    }
    modes
}
