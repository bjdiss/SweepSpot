//! Quarter-room spectral Rayleigh–Ritz solver for rectangular rooms with DoubleGable ceilings.

use super::modal3d_hybrid::{Basis3D, Modal3D, Mode3D};
use super::{weyl_safe_fmax, MAX_3D_SECTOR_BASIS};
use crate::modal2d::{gauss_legendre, legendre_val_deriv, legendre_values, solve_gen_sym_eig};
use crate::room::{Ceiling, RoomDims};
use std::f64::consts::PI;

/// Precomputed 1D vertical Legendre integral matrices on `η ∈ [-1, 1]`.
pub(super) struct VerticalMatrices {
    pub(super) r_count: usize,
    /// `∫ P_r P_s dη`
    pub(super) a_eta: Vec<f64>,
    /// `∫ P_r (1+η) P_s' dη` (note: non-symmetric!)
    pub(super) c_eta: Vec<f64>,
    /// `∫ (1+η)² P_r' P_s' dη`
    pub(super) e_slope: Vec<f64>,
    /// `∫ P_r' P_s' dη`
    pub(super) e_vert: Vec<f64>,
    /// `P_r(-1)` (floor) and `P_r(+1)` (ceiling)
    pub(super) p_m1: Vec<f64>,
    pub(super) p_p1: Vec<f64>,
}

impl VerticalMatrices {
    pub(super) fn new(r_count: usize) -> Self {
        let g = (r_count + 6).max(16);
        let (pts, wts) = gauss_legendre(g);
        let mut a_eta = vec![0.0; r_count * r_count];
        let mut c_eta = vec![0.0; r_count * r_count];
        let mut e_slope = vec![0.0; r_count * r_count];
        let mut e_vert = vec![0.0; r_count * r_count];
        let mut p_buf = vec![0.0; r_count];
        let mut dp_buf = vec![0.0; r_count];
        for (&eta, &w) in pts.iter().zip(&wts) {
            legendre_val_deriv(eta, &mut p_buf, &mut dp_buf);
            let op = 1.0 + eta;
            let op2 = op * op;
            for r in 0..r_count {
                for s in 0..r_count {
                    let idx = r * r_count + s;
                    a_eta[idx] += w * p_buf[r] * p_buf[s];
                    c_eta[idx] += w * p_buf[r] * dp_buf[s] * op;
                    e_slope[idx] += w * dp_buf[r] * dp_buf[s] * op2;
                    e_vert[idx] += w * dp_buf[r] * dp_buf[s];
                }
            }
        }
        let mut p_m1 = vec![0.0; r_count];
        let mut p_p1 = vec![0.0; r_count];
        legendre_values(-1.0, &mut p_m1);
        legendre_values(1.0, &mut p_p1);
        Self { r_count, a_eta, c_eta, e_slope, e_vert, p_m1, p_p1 }
    }
}

/// 2D Gauss quadrature point `(x, y, weight)` on the quarter-room `[0, hx] × [0, hy]` split along
/// every smooth facet of `Ceiling::DoubleGable` (hip diagonal `x = y` and flat crease `x = run`, `y = run`).
struct QuadPt2D {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    hx: f64,
    hy: f64,
}

fn double_gable_quarter_quad(
    hx: f64,
    hy: f64,
    h0: f64,
    h1: f64,
    run: f64,
    rect_order: usize,
    tri_order: usize,
) -> Vec<QuadPt2D> {
    let r = run.clamp(1e-6, hx.min(hy));
    let s = (h1 - h0) / run.max(1e-6);
    let (tp, tw) = gauss_legendre(tri_order);
    let (gp, gw) = gauss_legendre(rect_order);
    let mut pts = Vec::new();

    // Corner square `[0, r] × [0, r]` split cleanly along diagonal `y = x`:
    // 1. Lower triangle `0 <= x <= r, 0 <= y <= x` (front slope: h = h0 + s*y):
    //    parameterize `x = r * u`, `y = x * v`, Jacobian `r * x = r² * u` for `u, v ∈ [0, 1]`.
    for (&xi, &wx) in tp.iter().zip(&tw) {
        let u = 0.5 * (1.0 + xi);
        let x = r * u;
        let du = 0.5 * wx;
        for (&yi, &wy) in tp.iter().zip(&tw) {
            let v = 0.5 * (1.0 + yi);
            let y = x * v;
            let dv = 0.5 * wy;
            let w = du * dv * r * x;
            // Lower triangle: y <= x -> front slope (h = h0 + s*y)
            pts.push(QuadPt2D { x, y, w, h: (h0 + s * y).max(1e-6), hx: 0.0, hy: s });
            // Upper triangle (symmetric swap x <-> y): left slope (h = h0 + s*x_swapped)
            pts.push(QuadPt2D { x: y, y: x, w, h: (h0 + s * y).max(1e-6), hx: s, hy: 0.0 });
        }
    }

    // Helper: add a smooth rectangle `[ax, bx] × [ay, by]`.
    let mut add_rect = |ax: f64, bx: f64, ay: f64, by: f64, kind: u8| {
        if bx - ax < 1e-9 || by - ay < 1e-9 {
            return;
        }
        let mx = 0.5 * (ax + bx);
        let dx = 0.5 * (bx - ax);
        let my = 0.5 * (ay + by);
        let dy = 0.5 * (by - ay);
        for (&xi, &wx) in gp.iter().zip(&gw) {
            let x = mx + dx * xi;
            for (&yi, &wy) in gp.iter().zip(&gw) {
                let y = my + dy * yi;
                let (h, gx, gy) = match kind {
                    0 => (h1, 0.0, 0.0),       // flat top deck
                    1 => (h0 + s * y, 0.0, s), // front slope (h depends on y)
                    _ => (h0 + s * x, s, 0.0), // left slope (h depends on x)
                };
                pts.push(QuadPt2D { x, y, w: wx * wy * dx * dy, h: h.max(1e-6), hx: gx, hy: gy });
            }
        }
    };

    // 2. Front sloped strip `[r, hx] × [0, r]`.
    add_rect(r, hx, 0.0, r, 1);
    // 3. Left sloped strip `[0, r] × [r, hy]`.
    add_rect(0.0, r, r, hy, 2);
    // 4. Central flat ceiling deck `[r, hx] × [r, hy]`.
    add_rect(r, hx, r, hy, 0);

    pts
}

/// Elliptic-truncated 3D polynomial index triples `(p, q, r)` capped at `max_basis`.
fn elliptic_triples(
    mut p_ord: usize,
    mut q_ord: usize,
    mut r_ord: usize,
    max_basis: usize,
) -> Vec<(usize, usize, usize)> {
    loop {
        let pf = p_ord.saturating_sub(1).max(1) as f64;
        let qf = q_ord.saturating_sub(1).max(1) as f64;
        let rf = r_ord.saturating_sub(1).max(1) as f64;
        let mut out = Vec::new();
        for p in 0..p_ord {
            let rp = p as f64 / pf;
            for q in 0..q_ord {
                let rq = q as f64 / qf;
                if rp * rp + rq * rq > 1.08 {
                    continue;
                }
                for r in 0..r_ord {
                    let rr = r as f64 / rf;
                    if rp * rp + rq * rq + rr * rr <= 1.08 {
                        out.push((p, q, r));
                    }
                }
            }
        }
        if out.len() <= max_basis || (p_ord <= 4 && q_ord <= 4 && r_ord <= 3) {
            return out;
        }
        if p_ord >= q_ord && p_ord >= r_ord && p_ord > 4 {
            p_ord -= 1;
        } else if q_ord >= r_ord && q_ord > 4 {
            q_ord -= 1;
        } else if r_ord > 3 {
            r_ord -= 1;
        } else {
            break;
        }
    }
    Vec::new()
}

struct SectorQuadBasis {
    qpts: Vec<QuadPt2D>,
    p_deg: usize,
    q_deg: usize,
    px_vals: Vec<f64>,
    dpx_vals: Vec<f64>,
    py_vals: Vec<f64>,
    dpy_vals: Vec<f64>,
    p_m1: Vec<f64>,
    q_m1: Vec<f64>,
    wg_pts: Vec<f64>,
    wg_wts: Vec<f64>,
    hx: f64,
    hy: f64,
    wall_h: f64,
}

struct HorizontalMatrices {
    m2: usize,
    a_h: Vec<f64>,
    bx_h: Vec<f64>,
    by_h: Vec<f64>,
    cx_mat: Vec<f64>,
    cy_mat: Vec<f64>,
    d_inv: Vec<f64>,
    d_gx2: Vec<f64>,
    d_gy2: Vec<f64>,
    floor_m: Vec<f64>,
    ceil_m: Vec<f64>,
    wall_m: Vec<f64>,
}

#[allow(clippy::too_many_arguments)]
fn build_sector_quad_basis(
    hx: f64,
    hy: f64,
    wall_h: f64,
    flat_height: f64,
    slope_run: f64,
    p_count: usize,
    q_count: usize,
    max_pq_sum: usize,
) -> SectorQuadBasis {
    let rect_order = (p_count.max(q_count) + 7).clamp(12, 26);
    let tri_order = (max_pq_sum + 5).clamp(12, 28);
    let qpts = double_gable_quarter_quad(hx, hy, wall_h, flat_height, slope_run, rect_order, tri_order);
    let (wg_pts, wg_wts) = gauss_legendre((p_count.max(q_count) + 6).max(14));

    let p_deg = p_count + 1;
    let q_deg = q_count + 1;
    let n_q = qpts.len();
    let mut px_vals = vec![0.0; n_q * p_deg];
    let mut dpx_vals = vec![0.0; n_q * p_deg];
    let mut py_vals = vec![0.0; n_q * q_deg];
    let mut dpy_vals = vec![0.0; n_q * q_deg];
    for (qi, qp) in qpts.iter().enumerate() {
        let u = 2.0 * qp.x / hx - 1.0;
        let v = 2.0 * qp.y / hy - 1.0;
        legendre_val_deriv(u, &mut px_vals[qi * p_deg..(qi + 1) * p_deg], &mut dpx_vals[qi * p_deg..(qi + 1) * p_deg]);
        legendre_val_deriv(v, &mut py_vals[qi * q_deg..(qi + 1) * q_deg], &mut dpy_vals[qi * q_deg..(qi + 1) * q_deg]);
    }

    let mut p_m1 = vec![0.0; p_deg];
    let mut q_m1 = vec![0.0; q_deg];
    legendre_values(-1.0, &mut p_m1);
    legendre_values(-1.0, &mut q_m1);

    SectorQuadBasis {
        qpts,
        p_deg,
        q_deg,
        px_vals,
        dpx_vals,
        py_vals,
        dpy_vals,
        p_m1,
        q_m1,
        wg_pts,
        wg_wts,
        hx,
        hy,
        wall_h,
    }
}

fn symmetrize_upper(mat: &mut [f64], dim: usize) {
    for a in 0..dim {
        for b in (a + 1)..dim {
            mat[b * dim + a] = mat[a * dim + b];
        }
    }
}

fn assemble_horizontal_matrices(
    basis: &SectorQuadBasis,
    pq_list: &[(usize, usize)],
    odd_x: bool,
    odd_y: bool,
) -> HorizontalMatrices {
    let m2 = pq_list.len();
    let p_deg = basis.p_deg;
    let q_deg = basis.q_deg;
    let inv_dx = 2.0 / basis.hx;
    let inv_dy = 2.0 / basis.hy;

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

    for (qi, qp) in basis.qpts.iter().enumerate() {
        let px = &basis.px_vals[qi * p_deg..(qi + 1) * p_deg];
        let dpx = &basis.dpx_vals[qi * p_deg..(qi + 1) * p_deg];
        let py = &basis.py_vals[qi * q_deg..(qi + 1) * q_deg];
        let dpy = &basis.dpy_vals[qi * q_deg..(qi + 1) * q_deg];
        for (k, &(p, q)) in pq_list.iter().enumerate() {
            let (ux, dux) = if odd_x { (px[p + 1] - 1.0, dpx[p + 1] * inv_dx) } else { (px[p], dpx[p] * inv_dx) };
            let (vy, dvy) = if odd_y { (py[q + 1] - 1.0, dpy[q + 1] * inv_dy) } else { (py[q], dpy[q] * inv_dy) };
            phi[k] = ux * vy;
            phi_x[k] = dux * vy;
            phi_y[k] = ux * dvy;
        }
        let w = qp.w;
        let wh = w * qp.h;
        let w_invh = w / qp.h;
        let w_gx2 = w_invh * qp.hx * qp.hx;
        let w_gy2 = w_invh * qp.hy * qp.hy;
        let w_ceil = w * (1.0 + qp.hx * qp.hx + qp.hy * qp.hy).sqrt();
        for a in 0..m2 {
            let pa = phi[a];
            let pxa = phi_x[a];
            let pya = phi_y[a];
            let row = a * m2;
            for b in 0..m2 {
                let pb = phi[b];
                cx_mat[row + b] += w * qp.hx * pxa * pb;
                cy_mat[row + b] += w * qp.hy * pya * pb;
            }
            for b in a..m2 {
                let pb = phi[b];
                let pxb = phi_x[b];
                let pyb = phi_y[b];
                let pab = pa * pb;
                a_h[row + b] += wh * pab;
                bx_h[row + b] += wh * pxa * pxb;
                by_h[row + b] += wh * pya * pyb;
                d_inv[row + b] += w_invh * pab;
                d_gx2[row + b] += w_gx2 * pab;
                d_gy2[row + b] += w_gy2 * pab;
                floor_m[row + b] += w * pab;
                ceil_m[row + b] += w_ceil * pab;
            }
        }
    }
    for mat in [&mut a_h, &mut bx_h, &mut by_h, &mut d_inv, &mut d_gx2, &mut d_gy2, &mut floor_m, &mut ceil_m] {
        symmetrize_upper(mat, m2);
    }

    let wall_m = assemble_outer_wall_matrix(basis, pq_list, odd_x, odd_y, &mut phi);
    HorizontalMatrices { m2, a_h, bx_h, by_h, cx_mat, cy_mat, d_inv, d_gx2, d_gy2, floor_m, ceil_m, wall_m }
}

/// Outer wall boundary matrix on x = 0 (left) and y = 0 (front): `∫_{wall} (h/2) φ_a φ_b ds`.
fn assemble_outer_wall_matrix(
    basis: &SectorQuadBasis,
    pq_list: &[(usize, usize)],
    odd_x: bool,
    odd_y: bool,
    phi: &mut [f64],
) -> Vec<f64> {
    let m2 = pq_list.len();
    let mut wall_m = vec![0.0; m2 * m2];
    let mut p_tmp = vec![0.0; basis.p_deg];
    let mut q_tmp = vec![0.0; basis.q_deg];

    for (&vi, &wv) in basis.wg_pts.iter().zip(&basis.wg_wts) {
        legendre_values(vi, &mut q_tmp);
        let ds = 0.5 * basis.hy * wv * 0.5 * basis.wall_h;
        for (k, &(p, q)) in pq_list.iter().enumerate() {
            let ux = if odd_x { basis.p_m1[p + 1] - 1.0 } else { basis.p_m1[p] };
            let vy = if odd_y { q_tmp[q + 1] - 1.0 } else { q_tmp[q] };
            phi[k] = ux * vy;
        }
        for a in 0..m2 {
            for b in a..m2 {
                wall_m[a * m2 + b] += ds * phi[a] * phi[b];
            }
        }
    }
    for (&ui, &wu) in basis.wg_pts.iter().zip(&basis.wg_wts) {
        legendre_values(ui, &mut p_tmp);
        let ds = 0.5 * basis.hx * wu * 0.5 * basis.wall_h;
        for (k, &(p, q)) in pq_list.iter().enumerate() {
            let ux = if odd_x { p_tmp[p + 1] - 1.0 } else { p_tmp[p] };
            let vy = if odd_y { basis.q_m1[q + 1] - 1.0 } else { basis.q_m1[q] };
            phi[k] = ux * vy;
        }
        for a in 0..m2 {
            for b in a..m2 {
                wall_m[a * m2 + b] += ds * phi[a] * phi[b];
            }
        }
    }
    symmetrize_upper(&mut wall_m, m2);
    wall_m
}

fn assemble_3d_sector_system(
    triples: &[(usize, usize, usize)],
    pq_index: &[usize],
    horiz: &HorizontalMatrices,
    vert: &VerticalMatrices,
) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let n = triples.len();
    let m2 = horiz.m2;
    let rc = vert.r_count;
    let mut m_mat = vec![0.0; n * n];
    let mut k_mat = vec![0.0; n * n];
    let mut kx_mat = vec![0.0; n * n];
    let mut ky_mat = vec![0.0; n * n];

    for i in 0..n {
        let hi = pq_index[i];
        let ri = triples[i].2;
        for j in i..n {
            let hj = pq_index[j];
            let rj = triples[j].2;
            let h_ij = hi * m2 + hj;
            let h_ji = hj * m2 + hi;
            let e_ij = ri * rc + rj;
            let e_ji = rj * rc + ri;

            let ae = vert.a_eta[e_ij];
            let ce_ij = vert.c_eta[e_ij];
            let ce_ji = vert.c_eta[e_ji];
            let es = vert.e_slope[e_ij];
            let ev = vert.e_vert[e_ij];

            let m_val = 0.5 * horiz.a_h[h_ij] * ae;
            let kx_val = 0.5 * horiz.bx_h[h_ij] * ae - 0.5 * (horiz.cx_mat[h_ij] * ce_ij + horiz.cx_mat[h_ji] * ce_ji)
                + 0.5 * horiz.d_gx2[h_ij] * es;
            let ky_val = 0.5 * horiz.by_h[h_ij] * ae - 0.5 * (horiz.cy_mat[h_ij] * ce_ij + horiz.cy_mat[h_ji] * ce_ji)
                + 0.5 * horiz.d_gy2[h_ij] * es;
            let kz_val = 2.0 * horiz.d_inv[h_ij] * ev;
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

fn quad_form(vec: &[f64], mat: &[f64], dim: usize) -> f64 {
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
}

#[allow(clippy::too_many_arguments)]
fn extract_sector_modes(
    sector: u8,
    triples: &[(usize, usize, usize)],
    pq_index: &[usize],
    horiz: &HorizontalMatrices,
    vert: &VerticalMatrices,
    kx_mat: &[f64],
    ky_mat: &[f64],
    eigvals: &[f64],
    eigvecs: &[f64],
    k_max_sq: f64,
    vol_scale: f64,
    out: &mut Vec<Mode3D>,
) {
    let n = triples.len();
    let m2 = horiz.m2;
    let rc = vert.r_count;
    let mut floor_c = vec![0.0; m2];
    let mut ceil_c = vec![0.0; m2];
    let mut wall_c = vec![0.0; m2 * rc];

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
            let hi = pq_index[i];
            let ri = triples[i].2;
            floor_c[hi] += vi * vert.p_m1[ri];
            ceil_c[hi] += vi * vert.p_p1[ri];
            wall_c[ri * m2 + hi] += vi;
        }
        let int_floor = quad_form(&floor_c, &horiz.floor_m, m2);
        let int_ceil = quad_form(&ceil_c, &horiz.ceil_m, m2);
        // Wall integral: Σ_r (2/(2r+1)) * wall_c[r]ᵀ wall_m wall_c[r] (since P_r are orthogonal).
        let mut int_walls = 0.0;
        for r_i in 0..rc {
            let w_eta = 2.0 / (2 * r_i + 1) as f64;
            int_walls += w_eta * quad_form(&wall_c[r_i * m2..(r_i + 1) * m2], &horiz.wall_m, m2);
        }
        let gamma = int_floor + int_ceil + int_walls;
        let gamma_walls = int_walls;

        let energy_frac = if k2 > 1e-8 {
            let fx = (quad_form(v, kx_mat, n) / k2).clamp(0.0, 1.0);
            let fy = (quad_form(v, ky_mat, n) / k2).clamp(0.0, 1.0);
            let fz = (1.0 - fx - fy).clamp(0.0, 1.0);
            [fx, fy, fz]
        } else {
            [0.0, 0.0, 0.0]
        };

        let sign = v.iter().find(|&&c| c.abs() > 1e-6).map_or(1.0, |&c| if c < 0.0 { -1.0 } else { 1.0 });
        let coeffs: Vec<f64> = v.iter().map(|&c| sign * vol_scale * c).collect();
        out.push(Mode3D { k2, sector, coeffs, gamma, gamma_walls, energy_frac, max_abs: 1.0 });
    }
}

impl Modal3D {
    /// Exact 4-sector quarter-room spectral Rayleigh–Ritz solver for `Rectangle + DoubleGable`.
    pub(super) fn solve_double_gable_rect(room: RoomDims, f_max: f64, c: f64) -> Self {
        let r = room.normalized();
        let Ceiling::DoubleGable { flat_height, slope_run } = r.ceiling else {
            return Self::solve_hybrid_fem(r, f_max, c);
        };
        let hx = 0.5 * r.width;
        let hy = 0.5 * r.length;
        let h_max = r.max_height();
        let full_vol = r.volume().max(1e-6);
        let f_eff = f_max.max(1.0).min(weyl_safe_fmax(full_vol, c.max(1.0), MAX_3D_SECTOR_BASIS, 4.0, 1.45));
        let k_max = 2.0 * PI * f_eff / c.max(1.0);
        let k_max_sq = k_max * k_max * (1.0 + 1e-4);

        let p_ord = ((1.60 * (2.0 * f_eff * hx / c) + 4.0).ceil() as usize).clamp(5, 18);
        let q_ord = ((1.60 * (2.0 * f_eff * hy / c) + 4.0).ceil() as usize).clamp(5, 18);
        let r_ord = ((1.60 * (2.0 * f_eff * h_max / c) + 4.0).ceil() as usize).clamp(4, 14);
        let triples = elliptic_triples(p_ord, q_ord, r_ord, MAX_3D_SECTOR_BASIS);

        let p_count = triples.iter().map(|&(p, _, _)| p).max().unwrap_or(0) + 1;
        let q_count = triples.iter().map(|&(_, q, _)| q).max().unwrap_or(0) + 1;
        let r_count = triples.iter().map(|&(_, _, rr)| rr).max().unwrap_or(0) + 1;

        let max_pq_sum = triples.iter().map(|&(p, q, _)| p + q).max().unwrap_or(0);
        let vert = VerticalMatrices::new(r_count);
        let basis = build_sector_quad_basis(hx, hy, r.height, flat_height, slope_run, p_count, q_count, max_pq_sum);

        let mut pq_list: Vec<(usize, usize)> = Vec::new();
        let mut pq_index = vec![0usize; triples.len()];
        for (idx, &(p, q, _)) in triples.iter().enumerate() {
            if let Some(pos) = pq_list.iter().position(|&pair| pair == (p, q)) {
                pq_index[idx] = pos;
            } else {
                pq_index[idx] = pq_list.len();
                pq_list.push((p, q));
            }
        }

        let sector_triples = [triples.clone(), triples.clone(), triples.clone(), triples.clone()];
        let vol_scale = (0.25 * full_vol).sqrt();

        let solve_sector = |sector: u8| -> Vec<Mode3D> {
            let mut sector_modes = Vec::new();
            if triples.is_empty() {
                return sector_modes;
            }
            let odd_x = (sector & 2) != 0;
            let odd_y = (sector & 1) != 0;
            let horiz = assemble_horizontal_matrices(&basis, &pq_list, odd_x, odd_y);
            let (m_mat, k_mat, kx_mat, ky_mat) = assemble_3d_sector_system(&triples, &pq_index, &horiz, &vert);
            let (eigvals, eigvecs) = solve_gen_sym_eig(&k_mat, &m_mat, triples.len(), k_max_sq);
            extract_sector_modes(
                sector,
                &triples,
                &pq_index,
                &horiz,
                &vert,
                &kx_mat,
                &ky_mat,
                &eigvals,
                &eigvecs,
                k_max_sq,
                vol_scale,
                &mut sector_modes,
            );
            sector_modes
        };
        // The 4 symmetry sectors are independent problems: solve them on separate threads and
        // collect the modes in sector order.
        let mut all_modes: Vec<Mode3D> = std::thread::scope(|scope| {
            let solve_sector = &solve_sector;
            let handles: Vec<_> = (0..4u8)
                .map(|sector| {
                    scope.spawn(move || {
                        crate::threads::lower_current_thread_priority();
                        solve_sector(sector)
                    })
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().expect("sector solve panicked")).collect()
        });

        all_modes.sort_by(|a, b| a.k2.total_cmp(&b.k2));
        let mut out = Self {
            room: r,
            basis: Basis3D::QuarterPoly { sector_triples, p_max: p_count, q_max: q_count, r_max: r_count },
            modes: all_modes,
        };
        out.estimate_peaks();
        out
    }
}
