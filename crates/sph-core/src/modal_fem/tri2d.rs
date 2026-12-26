//! Conformal 2D quadratic ($P_2$) triangular FEM eigensolver and 3D hybrid quadrature helpers
//! for arbitrary polygonal rooms (45° cut corners, splayed walls, custom floor plans).

use super::band_lanczos::{lanczos_shift_invert, BandSym};
use super::floor2d::{q2_shapes, FloorMode2D, M1D_Q2};
use super::tri_mesh::{build_tri_mesh_p2, TriElem, TriMeshP2};
use super::MAX_FEM_NODES;
use crate::modal2d::gauss_legendre;
use crate::room::{RoomDims, RoomPolygon};
use std::f64::consts::PI;

/// Exact 6×6 $P_2$ reference triangle mass matrix multiplied by `180 / area`.
/// Node order: `[v0, v1, v2, m01, m12, m20]`.
const M_P2_180: [[f64; 6]; 6] = [
    [6.0, -1.0, -1.0, 0.0, -4.0, 0.0],
    [-1.0, 6.0, -1.0, 0.0, 0.0, -4.0],
    [-1.0, -1.0, 6.0, -4.0, 0.0, 0.0],
    [0.0, 0.0, -4.0, 32.0, 16.0, 16.0],
    [-4.0, 0.0, 0.0, 16.0, 32.0, 16.0],
    [0.0, -4.0, 0.0, 16.0, 16.0, 32.0],
];

/// Exact 3-point degree-2 triangle Gauss quadrature (exact for quadratic $P_2$ stiffness).
const TRI_G3: [([f64; 3], f64); 3] = [
    ([2.0 / 3.0, 1.0 / 6.0, 1.0 / 6.0], 1.0 / 3.0),
    ([1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0], 1.0 / 3.0),
    ([1.0 / 6.0, 1.0 / 6.0, 2.0 / 3.0], 1.0 / 3.0),
];

/// Exact 7-point degree-5 triangle Gauss quadrature for 3D hybrid ceiling coupling.
fn tri_gauss_7() -> [([f64; 3], f64); 7] {
    let s15 = 15.0_f64.sqrt();
    let a1 = (6.0 - s15) / 21.0;
    let b1 = (9.0 + 2.0 * s15) / 21.0;
    let w1 = (155.0 - s15) / 1200.0;
    let a2 = (6.0 + s15) / 21.0;
    let b2 = (9.0 - 2.0 * s15) / 21.0;
    let w2 = (155.0 + s15) / 1200.0;
    [
        ([1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0], 9.0 / 40.0),
        ([b1, a1, a1], w1),
        ([a1, b1, a1], w1),
        ([a1, a1, b1], w1),
        ([b2, a2, a2], w2),
        ([a2, b2, a2], w2),
        ([a2, a2, b2], w2),
    ]
}

/// Evaluate the 6 quadratic $P_2$ shape functions at barycentric coordinates `(l0, l1, l2)`.
#[inline]
pub(super) fn p2_shapes(l0: f64, l1: f64, l2: f64) -> [f64; 6] {
    [l0 * (2.0 * l0 - 1.0), l1 * (2.0 * l1 - 1.0), l2 * (2.0 * l2 - 1.0), 4.0 * l0 * l1, 4.0 * l1 * l2, 4.0 * l2 * l0]
}

/// Evaluate physical gradients `(∂N_i/∂x, ∂N_i/∂y)` of all 6 $P_2$ shape functions on `el`.
#[inline]
fn p2_grads(el: &TriElem, l0: f64, l1: f64, l2: f64) -> ([f64; 6], [f64; 6]) {
    let dl0 = [4.0 * l0 - 1.0, 0.0, 0.0, 4.0 * l1, 0.0, 4.0 * l2];
    let dl1 = [0.0, 4.0 * l1 - 1.0, 0.0, 4.0 * l0, 4.0 * l2, 0.0];
    let dl2 = [0.0, 0.0, 4.0 * l2 - 1.0, 0.0, 4.0 * l1, 4.0 * l0];
    let g = el.grad_l;
    let mut gx = [0.0; 6];
    let mut gy = [0.0; 6];
    for i in 0..6 {
        gx[i] = dl0[i] * g[0][0] + dl1[i] * g[1][0] + dl2[i] * g[2][0];
        gy[i] = dl0[i] * g[0][1] + dl1[i] * g[1][1] + dl2[i] * g[2][1];
    }
    (gx, gy)
}

/// Solve all 2D rigid-wall Neumann eigenmodes of a custom polygon room up to `f_max`.
pub(super) fn solve_polygon_modes(
    room: RoomDims,
    poly: &RoomPolygon,
    f_max: f64,
    c: f64,
) -> (TriMeshP2, Vec<FloorMode2D>) {
    let lam_min = c / f_max.max(20.0);
    let h_target = (lam_min / 3.8).min(room.width.min(room.length) / 5.5).max(0.14);
    let mesh = build_tri_mesh_p2(poly, h_target, MAX_FEM_NODES);
    let perim: f64 = mesh.boundary.iter().map(|e| e.len).sum();
    let k_max = 2.0 * PI * f_max.max(1.0) / c.max(1.0);
    let k_max_sq = k_max * k_max * (1.0 + 1e-4);

    let mut k_band = BandSym::new(mesh.n_nodes, mesh.bandwidth);
    let mut kx_band = BandSym::new(mesh.n_nodes, mesh.bandwidth);
    let mut m_band = BandSym::new(mesh.n_nodes, mesh.bandwidth);

    for el in &mesh.elems {
        let m_scale = el.area / 180.0;
        let mut ke_x = [[0.0; 6]; 6];
        let mut ke_y = [[0.0; 6]; 6];
        for &([l0, l1, l2], wt) in &TRI_G3 {
            let w = wt * el.area;
            let (gx, gy) = p2_grads(el, l0, l1, l2);
            for a in 0..6 {
                for b in 0..=a {
                    ke_x[a][b] += w * gx[a] * gx[b];
                    ke_y[a][b] += w * gy[a] * gy[b];
                }
            }
        }
        for a in 0..6 {
            let ni = el.nodes[a];
            for b in 0..6 {
                let nj = el.nodes[b];
                if ni < nj {
                    continue;
                }
                let (lo_idx, hi_idx) = if a >= b { (a, b) } else { (b, a) };
                let m_val = m_scale * M_P2_180[a][b];
                let kx_val = ke_x[lo_idx][hi_idx];
                let ky_val = ke_y[lo_idx][hi_idx];
                m_band.add(ni, nj, m_val);
                kx_band.add(ni, nj, kx_val);
                k_band.add(ni, nj, kx_val + ky_val);
            }
        }
    }

    let area = mesh.total_area.max(1e-6);
    let raw_modes = lanczos_shift_invert(&k_band, &m_band, k_max_sq, area, perim);
    let sqrt_area = area.sqrt();
    let mut modes = Vec::with_capacity(raw_modes.len());
    for (k2, v) in raw_modes {
        let mut gamma = 0.0;
        for edge in &mesh.boundary {
            let u = [v[edge.nodes[0]], v[edge.nodes[1]], v[edge.nodes[2]]];
            let mut e_int = 0.0;
            for a in 0..3 {
                for b in 0..3 {
                    e_int += u[a] * u[b] * M1D_Q2[a][b];
                }
            }
            gamma += (edge.len * e_int).max(0.0);
        }
        let x_energy_frac = if k2 > 1e-8 { (kx_band.quad(&v) / k2).clamp(0.0, 1.0) } else { 0.5 };
        let sign = v.iter().find(|&&val| val.abs() > 1e-6).map_or(1.0, |&val| if val < 0.0 { -1.0 } else { 1.0 });
        let values: Vec<f64> = v.iter().map(|&val| sign * sqrt_area * val).collect();
        let max_abs = values.iter().map(|x| x.abs()).fold(1e-6_f64, f64::max);
        modes.push(FloorMode2D { k2, values, gamma, x_energy_frac, max_abs });
    }
    (mesh, modes)
}

/// Locate containing triangle and barycentric weights `(l0, l1, l2)` for `(x, y)`.
#[inline]
pub(super) fn locate_tri(mesh: &TriMeshP2, x: f64, y: f64) -> (&TriElem, [f64; 3]) {
    let bary = |el: &TriElem| -> [f64; 3] {
        let [p0, p1, p2] = el.pts;
        let l1 = ((p2[1] - p0[1]) * (x - p0[0]) + (p0[0] - p2[0]) * (y - p0[1])) / el.det;
        let l2 = ((p0[1] - p1[1]) * (x - p0[0]) + (p1[0] - p0[0]) * (y - p0[1])) / el.det;
        let l0 = 1.0 - l1 - l2;
        [l0, l1, l2]
    };
    for el in &mesh.elems {
        if x < el.bbox[0] - 1e-6 || x > el.bbox[2] + 1e-6 || y < el.bbox[1] - 1e-6 || y > el.bbox[3] + 1e-6 {
            continue;
        }
        let l = bary(el);
        if l[0] >= -1e-6 && l[1] >= -1e-6 && l[2] >= -1e-6 {
            let s = (l[0].max(0.0) + l[1].max(0.0) + l[2].max(0.0)).max(1e-12);
            return (el, [l[0].max(0.0) / s, l[1].max(0.0) / s, l[2].max(0.0) / s]);
        }
    }
    // Nearest-triangle fallback for points slightly outside due to floating-point rounding.
    let best = mesh
        .elems
        .iter()
        .min_by(|a, b| {
            let dist2 = |el: &TriElem| {
                let cx = (el.pts[0][0] + el.pts[1][0] + el.pts[2][0]) / 3.0;
                let cy = (el.pts[0][1] + el.pts[1][1] + el.pts[2][1]) / 3.0;
                (x - cx).powi(2) + (y - cy).powi(2)
            };
            dist2(a).total_cmp(&dist2(b))
        })
        .expect("non-empty triangular FEM mesh");
    let l = bary(best);
    let c = [l[0].clamp(0.0, 1.0), l[1].clamp(0.0, 1.0), l[2].clamp(0.0, 1.0)];
    let s = (c[0] + c[1] + c[2]).max(1e-12);
    (best, [c[0] / s, c[1] / s, c[2] / s])
}

/// Evaluate all 2D floor modes at `(x, y)` on a triangular $P_2$ mesh.
pub(super) fn eval_tri_into(mesh: &TriMeshP2, modes: &[FloorMode2D], x: f64, y: f64, out: &mut [f64]) {
    if mesh.elems.is_empty() {
        out.fill(0.0);
        return;
    }
    let (el, [l0, l1, l2]) = locate_tri(mesh, x, y);
    let w = p2_shapes(l0, l1, l2);
    let nodes = el.nodes;
    for (dst, m) in out.iter_mut().zip(modes) {
        let vals = &m.values;
        *dst = w[0] * vals[nodes[0]]
            + w[1] * vals[nodes[1]]
            + w[2] * vals[nodes[2]]
            + w[3] * vals[nodes[3]]
            + w[4] * vals[nodes[4]]
            + w[5] * vals[nodes[5]];
    }
}

/// Evaluate one 2D floor mode at `(x, y)` on a triangular $P_2$ mesh.
pub(super) fn eval_tri_one(mesh: &TriMeshP2, mode: &FloorMode2D, x: f64, y: f64) -> f64 {
    if mesh.elems.is_empty() {
        return 0.0;
    }
    let (el, [l0, l1, l2]) = locate_tri(mesh, x, y);
    let w = p2_shapes(l0, l1, l2);
    let vals = &mode.values;
    w[0] * vals[el.nodes[0]]
        + w[1] * vals[el.nodes[1]]
        + w[2] * vals[el.nodes[2]]
        + w[3] * vals[el.nodes[3]]
        + w[4] * vals[el.nodes[4]]
        + w[5] * vals[el.nodes[5]]
}

/// Visit every quadrature point `(x, y, weight, phi, phi_x, phi_y)` across `mesh` for 3D hybrid FEM.
pub(super) fn integrate_tri_floor(
    mesh: &TriMeshP2,
    modes: &[FloorMode2D],
    m2: usize,
    mut f: impl FnMut(f64, f64, f64, &[f64], &[f64], &[f64]),
) {
    let g7 = tri_gauss_7();
    let mut phi = vec![0.0; m2];
    let mut phi_x = vec![0.0; m2];
    let mut phi_y = vec![0.0; m2];
    for el in &mesh.elems {
        let [p0, p1, p2] = el.pts;
        let nodes = el.nodes;
        for &([l0, l1, l2], wt) in &g7 {
            let x = l0 * p0[0] + l1 * p1[0] + l2 * p2[0];
            let y = l0 * p0[1] + l1 * p1[1] + l2 * p2[1];
            let w = wt * el.area;
            let sw = p2_shapes(l0, l1, l2);
            let (swx, swy) = p2_grads(el, l0, l1, l2);
            for m in 0..m2 {
                let vals = &modes[m].values;
                let (mut v0, mut vx, mut vy) = (0.0, 0.0, 0.0);
                for k in 0..6 {
                    let vk = vals[nodes[k]];
                    v0 += sw[k] * vk;
                    vx += swx[k] * vk;
                    vy += swy[k] * vk;
                }
                phi[m] = v0;
                phi_x[m] = vx;
                phi_y[m] = vy;
            }
            f(x, y, w, &phi, &phi_x, &phi_y);
        }
    }
}

/// Assemble coupled 2D floor matrices for 3D hybrid FEM on a triangular $P_2$ mesh.
pub(super) fn assemble_floor_2d_matrices_tri(
    r: &RoomDims,
    mesh: &TriMeshP2,
    modes: &[FloorMode2D],
    m2: usize,
) -> super::modal3d_hybrid::Floor2DMatrices {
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

    integrate_tri_floor(mesh, modes, m2, |x, y, w, phi, phi_x, phi_y| {
        let h = r.ceiling_height_at(x, y).max(1e-6);
        let (gx, gy) = r.ceiling_gradient_at(x, y);
        let wh = w * h;
        let w_invh = w / h;
        let w_gx2 = w_invh * gx * gx;
        let w_gy2 = w_invh * gy * gy;
        let w_ceil = w * (1.0 + gx * gx + gy * gy).sqrt();
        for a in 0..m2 {
            let (pa, pxa, pya) = (phi[a], phi_x[a], phi_y[a]);
            let row = a * m2;
            for b in 0..m2 {
                let pb = phi[b];
                cx_mat[row + b] += w * gx * pxa * pb;
                cy_mat[row + b] += w * gy * pya * pb;
            }
            for b in a..m2 {
                let pab = pa * phi[b];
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
    });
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
    super::modal3d_hybrid::Floor2DMatrices { a_h, bx_h, by_h, cx_mat, cy_mat, d_inv, d_gx2, d_gy2, floor_m, ceil_m }
}

/// Assemble the vertical-wall boundary matrix for 3D hybrid FEM on a triangular $P_2$ mesh.
pub(super) fn assemble_wall_boundary_matrix_tri(
    r: &RoomDims,
    mesh: &TriMeshP2,
    modes: &[FloorMode2D],
    m2: usize,
) -> Vec<f64> {
    let mut wall_m = vec![0.0; m2 * m2];
    let mut phi = vec![0.0; m2];
    let (egp, egw) = gauss_legendre(4);
    for edge in &mesh.boundary {
        for (&t, &wt) in egp.iter().zip(&egw) {
            let s = q2_shapes(t);
            let u = 0.5 * (1.0 + t);
            let x = edge.p0[0] + u * (edge.p1[0] - edge.p0[0]);
            let y = edge.p0[1] + u * (edge.p1[1] - edge.p0[1]);
            let ds = 0.5 * edge.len * wt * 0.5 * r.ceiling_height_at(x, y);
            for (dst, mode) in phi.iter_mut().zip(&modes[..m2]) {
                let vals = &mode.values;
                *dst = s[0] * vals[edge.nodes[0]] + s[1] * vals[edge.nodes[1]] + s[2] * vals[edge.nodes[2]];
            }
            for a in 0..m2 {
                for b in a..m2 {
                    wall_m[a * m2 + b] += ds * phi[a] * phi[b];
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
