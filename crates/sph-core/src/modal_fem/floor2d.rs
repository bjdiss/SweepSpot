//! Conformal biquadratic ($Q_2$) 2D floor-plan Helmholtz FEM solver.

use super::band_lanczos::{lanczos_shift_invert, BandSym};
use super::tri_mesh::TriMeshP2;
use super::{bays_key, footprint_key, notches_key, MAX_FEM_NODES};
use crate::modal2d::SolveCache;
use crate::room::{Footprint, RoomDims};
use std::f64::consts::PI;
use std::sync::Arc;

/// Exact 1D $Q_2$ reference mass matrix on `[-1, 1]` divided by 2 (multiply by element length `h`).
pub(super) const M1D_Q2: [[f64; 3]; 3] = [
    [4.0 / 30.0, 2.0 / 30.0, -1.0 / 30.0],
    [2.0 / 30.0, 16.0 / 30.0, 2.0 / 30.0],
    [-1.0 / 30.0, 2.0 / 30.0, 4.0 / 30.0],
];

/// Exact 1D $Q_2$ reference stiffness matrix (divide by element length `h`).
const K1D_Q2: [[f64; 3]; 3] =
    [[7.0 / 3.0, -8.0 / 3.0, 1.0 / 3.0], [-8.0 / 3.0, 16.0 / 3.0, -8.0 / 3.0], [1.0 / 3.0, -8.0 / 3.0, 7.0 / 3.0]];

/// 1D $Q_2$ shape functions at `ξ ∈ [-1, 1]`.
#[inline]
pub(super) fn q2_shapes(xi: f64) -> [f64; 3] {
    [0.5 * xi * (xi - 1.0), 1.0 - xi * xi, 0.5 * xi * (xi + 1.0)]
}

/// Derivatives `dN/dξ` of 1D $Q_2$ shape functions at `ξ ∈ [-1, 1]`.
#[inline]
pub(super) fn q2_derivs(xi: f64) -> [f64; 3] {
    [xi - 0.5, -2.0 * xi, xi + 0.5]
}

// ------------------------------------------------------------------------------------------
// Part 1: Conformal Q2 2D FEM eigensolver for L-shaped and U-shaped floor plans
// ------------------------------------------------------------------------------------------

/// One 2D rigid-wall floor eigenmode `φ_m(x, y)` normalized so `(1/A) ∬ φ² dA = 1`.
#[derive(Clone, Debug)]
pub(crate) struct FloorMode2D {
    /// Squared 2D wavenumber `k²_{2D}` (1/m²).
    pub(crate) k2: f64,
    /// Nodal values on the active $Q_2$ FEM mesh (`len == n_nodes`), scaled so `(1/A) ∬ φ² dA = 1`.
    pub(crate) values: Vec<f64>,
    /// Boundary-to-area ratio `γ = (∮_{∂Ω} φ² ds) / (∬_Ω φ² dA)` (1/m).
    pub(crate) gamma: f64,
    /// Share of horizontal gradient energy along `x` (`∬ φ_x² / ∬ |∇φ|²`, in `0..=1`).
    pub(crate) x_energy_frac: f64,
    /// Maximum `|φ_m(x, y)|` over the mesh nodes (for normalizing `at_seat` to `0..=1`).
    pub(crate) max_abs: f64,
}

/// Active $Q_2$ rectangular cell on the conformal floor mesh.
#[derive(Clone, Copy, Debug)]
pub(super) struct FemCell {
    pub(super) ix: usize,
    pub(super) iy: usize,
    pub(super) x0: f64,
    pub(super) x1: f64,
    pub(super) y0: f64,
    pub(super) y1: f64,
    /// Global node indices for `(a, b)` at `a * 3 + b` (`a ∈ 0..3` along x, `b ∈ 0..3` along y).
    pub(super) nodes: [usize; 9],
}

/// Solved 2D floor eigenmodes on a conformal rectilinear $Q_2$ mesh.
#[derive(Clone, Debug)]
pub(crate) struct FloorModes2D {
    pub(super) x_grid: Vec<f64>,
    pub(super) y_grid: Vec<f64>,
    pub(super) nx_cells: usize,
    pub(super) ny_cells: usize,
    /// Map `(iy * nx_cells + ix)` -> index into `cells`, or `usize::MAX` for cutout cells.
    pub(super) cell_map: Vec<usize>,
    pub(super) cells: Vec<FemCell>,
    /// Unstructured conformal $P_2$ triangular mesh when solved on a [`Footprint::Polygon`].
    pub(super) tri_mesh: Option<TriMeshP2>,
    pub(crate) modes: Vec<FloorMode2D>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FloorCacheKey {
    w: u64,
    l: u64,
    fp_tag: u8,
    fp_dir: u8,
    p0: u64,
    p1: u64,
    p2: u64,
    notches: [[u64; 3]; 4],
    bays: [[u64; 5]; 4],
    f_max: u64,
    c: u64,
}

impl FloorCacheKey {
    fn new(r: RoomDims, f_max: f64, c: f64) -> Self {
        let (fp_tag, fp_dir, p0, p1, p2) = footprint_key(r.footprint);
        Self {
            w: r.width.to_bits(),
            l: r.length.to_bits(),
            fp_tag,
            fp_dir,
            p0,
            p1,
            p2,
            notches: notches_key(&r),
            bays: bays_key(&r),
            f_max: f_max.to_bits(),
            c: c.to_bits(),
        }
    }
}

static FLOOR_CACHE: SolveCache<FloorCacheKey, FloorModes2D> = SolveCache::new(16);

/// Build a 1D graded coordinate grid covering `0..=span` that includes every `critical` interior
/// point exactly, with target element size `h_target` and mild refinement adjacent to critical
/// interior points (re-entrant corners).
fn build_1d_grid(span: f64, critical: &[f64], h_target: f64) -> Vec<f64> {
    let mut pts = vec![0.0, span];
    for &c in critical {
        if c > 1e-4 && c < span - 1e-4 {
            pts.push(c);
        }
    }
    pts.sort_by(f64::total_cmp);
    pts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let mut out = vec![0.0];
    for seg in pts.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let len = b - a;
        let n = ((len / h_target).ceil() as usize).max(2);
        let refine_a = a > 1e-4;
        let refine_b = b < span - 1e-4;
        if (refine_a || refine_b) && n >= 3 {
            // Mild sinusoidal/power grading near interior corner endpoints for sharper r^(2/3) accuracy.
            let mut weights = Vec::with_capacity(n);
            for k in 0..n {
                let mut w = 1.0;
                if refine_a && k == 0 {
                    w *= 0.72;
                }
                if refine_b && k + 1 == n {
                    w *= 0.72;
                }
                weights.push(w);
            }
            let sum: f64 = weights.iter().sum();
            let mut acc = 0.0;
            for (k, w) in weights.into_iter().enumerate() {
                acc += w / sum;
                if k + 1 == n {
                    out.push(b);
                } else {
                    out.push(a + len * acc);
                }
            }
        } else {
            for k in 1..=n {
                out.push(if k == n { b } else { a + len * (k as f64 / n as f64) });
            }
        }
    }
    out
}

/// Assemble a conformal $Q_2$ mesh for `room` and return `(x_grid, y_grid, cell_map, cells, n_nodes, bandwidth)`.
fn build_conformal_mesh(
    room: RoomDims,
    f_max: f64,
    c: f64,
) -> (Vec<f64>, Vec<f64>, Vec<usize>, Vec<FemCell>, usize, usize) {
    let r = room.normalized();
    let lam_min = c / f_max.max(20.0);
    let mut h_target = (lam_min / 4.2).min(r.width.min(r.length) / 6.0).max(0.10);

    let mut crit_x = Vec::new();
    let mut crit_y = Vec::new();
    for [cx0, cy0, cx1, cy1] in r.cutout_rects() {
        crit_x.push(cx0);
        crit_x.push(cx1);
        crit_y.push(cy0);
        crit_y.push(cy1);
    }
    // Bays: grid lines through all bay corners (angled panes follow cell edges in steps).
    for (_, q) in r.bay_outlines() {
        for [x, y] in q {
            crit_x.push(x);
            crit_y.push(y);
        }
    }

    // Iterate if needed to stay within MAX_FEM_NODES while preserving conformal corners.
    loop {
        let x_grid = build_1d_grid(r.width, &crit_x, h_target);
        let y_grid = build_1d_grid(r.length, &crit_y, h_target);
        let nx = x_grid.len() - 1;
        let ny = y_grid.len() - 1;
        let fx = 2 * nx + 1;
        let fy = 2 * ny + 1;

        let mut active_cell = vec![false; nx * ny];
        let mut active_fine = vec![false; fx * fy];
        for iy in 0..ny {
            let ym = 0.5 * (y_grid[iy] + y_grid[iy + 1]);
            for ix in 0..nx {
                let xm = 0.5 * (x_grid[ix] + x_grid[ix + 1]);
                if r.contains_xy(xm, ym) {
                    active_cell[iy * nx + ix] = true;
                    for a in 0..3 {
                        for b in 0..3 {
                            active_fine[(2 * iy + b) * fx + (2 * ix + a)] = true;
                        }
                    }
                }
            }
        }
        let n_nodes = active_fine.iter().filter(|&&v| v).count();
        if n_nodes <= MAX_FEM_NODES || h_target > 2.0 {
            // Number active nodes along the shorter axis first to minimize matrix bandwidth.
            let mut node_id = vec![usize::MAX; fx * fy];
            let mut next_id = 0usize;
            if fx <= fy {
                for j in 0..fy {
                    for i in 0..fx {
                        if active_fine[j * fx + i] {
                            node_id[j * fx + i] = next_id;
                            next_id += 1;
                        }
                    }
                }
            } else {
                for i in 0..fx {
                    for j in 0..fy {
                        if active_fine[j * fx + i] {
                            node_id[j * fx + i] = next_id;
                            next_id += 1;
                        }
                    }
                }
            }

            let mut cell_map = vec![usize::MAX; nx * ny];
            let mut cells = Vec::new();
            let mut bw = 0usize;
            for iy in 0..ny {
                for ix in 0..nx {
                    if !active_cell[iy * nx + ix] {
                        continue;
                    }
                    let mut nodes = [0usize; 9];
                    let mut min_id = usize::MAX;
                    let mut max_id = 0usize;
                    for a in 0..3 {
                        for b in 0..3 {
                            let id = node_id[(2 * iy + b) * fx + (2 * ix + a)];
                            nodes[a * 3 + b] = id;
                            min_id = min_id.min(id);
                            max_id = max_id.max(id);
                        }
                    }
                    bw = bw.max(max_id - min_id);
                    cell_map[iy * nx + ix] = cells.len();
                    cells.push(FemCell {
                        ix,
                        iy,
                        x0: x_grid[ix],
                        x1: x_grid[ix + 1],
                        y0: y_grid[iy],
                        y1: y_grid[iy + 1],
                        nodes,
                    });
                }
            }
            return (x_grid, y_grid, cell_map, cells, next_id, bw);
        }
        let scale = (n_nodes as f64 / MAX_FEM_NODES as f64).sqrt() * 1.06;
        h_target *= scale.max(1.12);
    }
}

impl FloorModes2D {
    /// Solve (or fetch from cache) all 2D rigid-wall Neumann eigenmodes of `room`'s floor plan
    /// up to `f_max`.
    pub(crate) fn solve_cached(room: RoomDims, f_max: f64, c: f64) -> Arc<Self> {
        let r = room.normalized();
        FLOOR_CACHE.get_or_solve(FloorCacheKey::new(r, f_max, c), || Self::solve(r, f_max, c))
    }

    /// True if [`Self::solve_cached`] with the same arguments would return without solving.
    pub(crate) fn is_cached(room: RoomDims, f_max: f64, c: f64) -> bool {
        FLOOR_CACHE.contains(&FloorCacheKey::new(room.normalized(), f_max, c))
    }

    pub(crate) fn solve(room: RoomDims, f_max: f64, c: f64) -> Self {
        let mut r = room.normalized();
        let has_angled_bay = r.all_bays().iter().flatten().any(|b| b.front < b.opening - 1e-4);
        let poly_opt = match r.footprint {
            Footprint::Polygon(poly) => Some(poly),
            _ if has_angled_bay => crate::room::RoomPolygon::from_slice(&r.floor_polygon()),
            _ => None,
        };
        if let Some(poly) = poly_opt {
            if poly.is_simple() && !poly.triangulate().is_empty() {
                let (tri_mesh, modes) = super::tri2d::solve_polygon_modes(r, &poly, f_max, c);
                if !tri_mesh.elems.is_empty() {
                    return Self {
                        x_grid: Vec::new(),
                        y_grid: Vec::new(),
                        nx_cells: 0,
                        ny_cells: 0,
                        cell_map: Vec::new(),
                        cells: Vec::new(),
                        tri_mesh: Some(tri_mesh),
                        modes,
                    };
                }
            }
            if matches!(r.footprint, Footprint::Polygon(_)) {
                r = r.with_footprint(Footprint::Rectangle).normalized();
            }
        }
        let perim: f64 = r.wall_segments().iter().map(|s| s.len()).sum();
        let k_max = 2.0 * PI * f_max.max(1.0) / c.max(1.0);
        let k_max_sq = k_max * k_max * (1.0 + 1e-4);

        let (x_grid, y_grid, cell_map, cells, n_nodes, bw) = build_conformal_mesh(r, f_max, c);
        let nx_cells = x_grid.len() - 1;
        let ny_cells = y_grid.len() - 1;

        let mut k_band = BandSym::new(n_nodes, bw);
        let mut kx_band = BandSym::new(n_nodes, bw);
        let mut m_band = BandSym::new(n_nodes, bw);

        // Assemble exact Q2 element matrices.
        for cell in &cells {
            let hx = cell.x1 - cell.x0;
            let hy = cell.y1 - cell.y0;
            for a1 in 0..3 {
                for b1 in 0..3 {
                    let i = cell.nodes[a1 * 3 + b1];
                    for a2 in 0..3 {
                        for b2 in 0..3 {
                            let j = cell.nodes[a2 * 3 + b2];
                            if i < j {
                                continue;
                            }
                            let mx = M1D_Q2[a1][a2] * hx;
                            let my = M1D_Q2[b1][b2] * hy;
                            let kx = K1D_Q2[a1][a2] / hx;
                            let ky = K1D_Q2[b1][b2] / hy;
                            let m_val = mx * my;
                            let kx_val = kx * my;
                            let ky_val = mx * ky;
                            m_band.add(i, j, m_val);
                            kx_band.add(i, j, kx_val);
                            k_band.add(i, j, kx_val + ky_val);
                        }
                    }
                }
            }
        }

        // Collect all exterior boundary edges of active cells: (node0, node1, node2, length).
        let mut boundary_edges: Vec<([usize; 3], f64)> = Vec::new();
        for cell in &cells {
            let hx = cell.x1 - cell.x0;
            let hy = cell.y1 - cell.y0;
            // Left edge (a = 0)
            if cell.ix == 0 || cell_map[cell.iy * nx_cells + (cell.ix - 1)] == usize::MAX {
                boundary_edges.push(([cell.nodes[0], cell.nodes[1], cell.nodes[2]], hy));
            }
            // Right edge (a = 2)
            if cell.ix + 1 == nx_cells || cell_map[cell.iy * nx_cells + (cell.ix + 1)] == usize::MAX {
                boundary_edges.push(([cell.nodes[6], cell.nodes[7], cell.nodes[8]], hy));
            }
            // Top / front edge (b = 0)
            if cell.iy == 0 || cell_map[(cell.iy - 1) * nx_cells + cell.ix] == usize::MAX {
                boundary_edges.push(([cell.nodes[0], cell.nodes[3], cell.nodes[6]], hx));
            }
            // Bottom / back edge (b = 2)
            if cell.iy + 1 == ny_cells || cell_map[(cell.iy + 1) * nx_cells + cell.ix] == usize::MAX {
                boundary_edges.push(([cell.nodes[2], cell.nodes[5], cell.nodes[8]], hx));
            }
        }

        // Normalize modes by the actual assembled mesh area so `1/A_mesh ∫ φ² dA == 1` even when
        // staircase cells approximate an angled bay polygon.
        let mesh_area = cells.iter().map(|c| (c.x1 - c.x0) * (c.y1 - c.y0)).sum::<f64>().max(1e-6);
        let raw_modes = lanczos_shift_invert(&k_band, &m_band, k_max_sq, mesh_area, perim);
        let sqrt_area = mesh_area.sqrt();

        let mut modes = Vec::with_capacity(raw_modes.len());
        for (k2, v) in raw_modes {
            // Exact boundary integral γ = ∮_{∂Ω} v² ds (since vᵀ M v = 1).
            let mut gamma = 0.0;
            for &(edge, len) in &boundary_edges {
                let u = [v[edge[0]], v[edge[1]], v[edge[2]]];
                let mut e_int = 0.0;
                for a in 0..3 {
                    for b in 0..3 {
                        e_int += u[a] * u[b] * M1D_Q2[a][b];
                    }
                }
                gamma += (len * e_int).max(0.0);
            }

            let x_energy_frac = if k2 > 1e-8 { (kx_band.quad(&v) / k2).clamp(0.0, 1.0) } else { 0.5 };

            // Deterministic sign.
            let sign = v.iter().find(|&&c| c.abs() > 1e-6).map_or(1.0, |&c| if c < 0.0 { -1.0 } else { 1.0 });
            let values: Vec<f64> = v.iter().map(|&c| sign * sqrt_area * c).collect();
            let max_abs = values.iter().map(|x| x.abs()).fold(1e-6_f64, f64::max);

            modes.push(FloorMode2D { k2, values, gamma, x_energy_frac, max_abs });
        }

        Self { x_grid, y_grid, nx_cells, ny_cells, cell_map, cells, tri_mesh: None, modes }
    }

    /// Locate the active cell containing `(x, y)` (falling back to the nearest active cell if
    /// `(x, y)` is slightly outside due to rounding), returning `(&FemCell, xi, eta)`.
    #[inline]
    fn locate(&self, x: f64, y: f64) -> (&FemCell, f64, f64) {
        let find_idx = |grid: &[f64], v: f64| -> usize {
            let n = grid.len() - 1;
            let p = grid.partition_point(|&g| g <= v);
            p.saturating_sub(1).min(n - 1)
        };
        let ix = find_idx(&self.x_grid, x);
        let iy = find_idx(&self.y_grid, y);
        let ci = self.cell_map[iy * self.nx_cells + ix];
        let cell = if ci != usize::MAX {
            &self.cells[ci]
        } else {
            // Fallback: pick nearest active cell.
            self.cells
                .iter()
                .min_by(|a, b| {
                    let da = (x.clamp(a.x0, a.x1) - x).powi(2) + (y.clamp(a.y0, a.y1) - y).powi(2);
                    let db = (x.clamp(b.x0, b.x1) - x).powi(2) + (y.clamp(b.y0, b.y1) - y).powi(2);
                    da.total_cmp(&db)
                })
                .expect("non-empty FEM mesh")
        };
        let xi = (2.0 * (x - cell.x0) / (cell.x1 - cell.x0) - 1.0).clamp(-1.0, 1.0);
        let eta = (2.0 * (y - cell.y0) / (cell.y1 - cell.y0) - 1.0).clamp(-1.0, 1.0);
        (cell, xi, eta)
    }

    /// Evaluate every 2D floor mode `φ_m(x, y)` into `out` (`out.len() == self.modes.len()`).
    pub(crate) fn eval_into(&self, x: f64, y: f64, out: &mut [f64]) {
        debug_assert_eq!(out.len(), self.modes.len());
        if let Some(mesh) = &self.tri_mesh {
            super::tri2d::eval_tri_into(mesh, &self.modes, x, y, out);
            return;
        }
        let (cell, xi, eta) = self.locate(x, y);
        let sx = q2_shapes(xi);
        let sy = q2_shapes(eta);
        let mut w = [0.0; 9];
        for a in 0..3 {
            for b in 0..3 {
                w[a * 3 + b] = sx[a] * sy[b];
            }
        }
        let nodes = cell.nodes;
        for (dst, m) in out.iter_mut().zip(&self.modes) {
            let vals = &m.values;
            *dst = w[0] * vals[nodes[0]]
                + w[1] * vals[nodes[1]]
                + w[2] * vals[nodes[2]]
                + w[3] * vals[nodes[3]]
                + w[4] * vals[nodes[4]]
                + w[5] * vals[nodes[5]]
                + w[6] * vals[nodes[6]]
                + w[7] * vals[nodes[7]]
                + w[8] * vals[nodes[8]];
        }
    }

    /// Evaluate a single mode `m_idx` at `(x, y)`.
    #[inline]
    pub(crate) fn eval_one(&self, m_idx: usize, x: f64, y: f64) -> f64 {
        let Some(m) = self.modes.get(m_idx) else { return 0.0 };
        if let Some(mesh) = &self.tri_mesh {
            return super::tri2d::eval_tri_one(mesh, m, x, y);
        }
        let (cell, xi, eta) = self.locate(x, y);
        let sx = q2_shapes(xi);
        let sy = q2_shapes(eta);
        let mut acc = 0.0;
        for (a, &sxa) in sx.iter().enumerate() {
            for (b, &syb) in sy.iter().enumerate() {
                acc += sxa * syb * m.values[cell.nodes[a * 3 + b]];
            }
        }
        acc
    }
}

// ------------------------------------------------------------------------------------------
// Part 2: Full 3D non-separable eigensolver (DoubleGable attic & L/U + sloped ceilings)
// ------------------------------------------------------------------------------------------
