//! Symmetric banded Cholesky solver and shift-and-invert Lanczos eigensolver.

use crate::modal2d::{solve_gen_sym_eig, tql2};
use std::f64::consts::PI;

/// Compact symmetric lower-banded matrix (`row >= col`, `row - col <= bw`), stored as
/// `data[row * (bw + 1) + (row - col)]`.
pub(super) struct BandSym {
    n: usize,
    bw: usize,
    data: Vec<f64>,
}

impl BandSym {
    pub(super) fn new(n: usize, bw: usize) -> Self {
        Self { n, bw, data: vec![0.0; n * (bw + 1)] }
    }

    #[inline]
    pub(super) fn add(&mut self, i: usize, j: usize, v: f64) {
        let (r, c) = if i >= j { (i, j) } else { (j, i) };
        let d = r - c;
        debug_assert!(d <= self.bw);
        self.data[r * (self.bw + 1) + d] += v;
    }

    #[inline]
    fn get(&self, r: usize, c: usize) -> f64 {
        debug_assert!(r >= c && r - c <= self.bw);
        self.data[r * (self.bw + 1) + (r - c)]
    }

    #[inline]
    fn set(&mut self, r: usize, c: usize, v: f64) {
        debug_assert!(r >= c && r - c <= self.bw);
        self.data[r * (self.bw + 1) + (r - c)] = v;
    }

    /// Matrix-vector product `out = self * x`.
    pub(super) fn matvec(&self, x: &[f64], out: &mut [f64]) {
        out.fill(0.0);
        let stride = self.bw + 1;
        for r in 0..self.n {
            let row = &self.data[r * stride..(r + 1) * stride];
            let xr = x[r];
            let mut sum = row[0] * xr;
            let d_max = r.min(self.bw);
            for (d, &v) in row.iter().enumerate().take(d_max + 1).skip(1) {
                if v != 0.0 {
                    let c = r - d;
                    sum += v * x[c];
                    out[c] += v * xr;
                }
            }
            out[r] += sum;
        }
    }

    /// Quadratic form `xᵀ self x`.
    pub(super) fn quad(&self, x: &[f64]) -> f64 {
        let stride = self.bw + 1;
        let mut s = 0.0;
        for r in 0..self.n {
            let row = &self.data[r * stride..(r + 1) * stride];
            let xr = x[r];
            s += row[0] * xr * xr;
            let d_max = r.min(self.bw);
            let mut off = 0.0;
            for d in 1..=d_max {
                off += row[d] * x[r - d];
            }
            s += 2.0 * xr * off;
        }
        s
    }

    /// In-place lower-banded Cholesky factorization `A = L Lᵀ` (SPD matrix required).
    pub(super) fn cholesky_in_place(&mut self) {
        let stride = self.bw + 1;
        for j in 0..self.n {
            // Diagonal entry L[j, j].
            let mut sum = self.get(j, j);
            let k_start = j.saturating_sub(self.bw);
            for k in k_start..j {
                let ljk = self.get(j, k);
                sum -= ljk * ljk;
            }
            let ljj = sum.max(1e-15).sqrt();
            self.set(j, j, ljj);
            let inv_ljj = 1.0 / ljj;

            // Column j below diagonal: i = j+1 ..= min(n-1, j+bw).
            let i_end = (j + self.bw).min(self.n - 1);
            for i in (j + 1)..=i_end {
                let mut s = self.data[i * stride + (i - j)];
                let k0 = i.saturating_sub(self.bw);
                let row_i = &self.data[i * stride..(i + 1) * stride];
                let row_j = &self.data[j * stride..(j + 1) * stride];
                for k in k0..j {
                    s -= row_i[i - k] * row_j[j - k];
                }
                self.data[i * stride + (i - j)] = s * inv_ljj;
            }
        }
    }

    /// Solve `(L Lᵀ) x = b` where `self` holds lower-banded Cholesky factor `L`.
    pub(super) fn cholesky_solve(&self, b: &[f64], x: &mut [f64]) {
        let stride = self.bw + 1;
        // Forward substitution: L y = b.
        for i in 0..self.n {
            let row = &self.data[i * stride..(i + 1) * stride];
            let mut s = b[i];
            let d_max = i.min(self.bw);
            for d in 1..=d_max {
                s -= row[d] * x[i - d];
            }
            x[i] = s / row[0];
        }
        // Back substitution: Lᵀ x = y.
        for j in (0..self.n).rev() {
            let xj = x[j] / self.data[j * stride];
            x[j] = xj;
            let d_max = j.min(self.bw);
            let row = &self.data[j * stride + 1..j * stride + 1 + d_max];
            for (xv, &l) in x[j - d_max..j].iter_mut().rev().zip(row) {
                *xv -= l * xj;
            }
        }
    }
}

/// Shift-and-invert Lanczos in the $M$-inner product for `K v = λ M v` (`M` SPD, `K` symmetric PSD).
/// Returns all converged eigenpairs `(λ, v)` with `λ <= k_max_sq` and `vᵀ M v = 1`, sorted ascending.
pub(super) fn lanczos_shift_invert(
    k_band: &BandSym,
    m_band: &BandSym,
    k_max_sq: f64,
    area: f64,
    perim: f64,
) -> Vec<(f64, Vec<f64>)> {
    let n = k_band.n;
    if n == 0 {
        return Vec::new();
    }
    // Small mesh fallback: dense solver is exact and under 10 ms.
    if n <= 240 {
        let mut k_dense = vec![0.0; n * n];
        let mut m_dense = vec![0.0; n * n];
        for r in 0..n {
            let d_max = r.min(k_band.bw);
            for d in 0..=d_max {
                let c = r - d;
                let kv = k_band.get(r, c);
                let mv = m_band.get(r, c);
                k_dense[r * n + c] = kv;
                k_dense[c * n + r] = kv;
                m_dense[r * n + c] = mv;
                m_dense[c * n + r] = mv;
            }
        }
        let (vals, vecs) = solve_gen_sym_eig(&k_dense, &m_dense, n, k_max_sq);
        let mut out = Vec::new();
        for (i, &lam) in vals.iter().enumerate() {
            let k2 = if lam < 1e-10 { 0.0 } else { lam };
            if k2 > k_max_sq {
                break;
            }
            out.push((k2, vecs[i * n..(i + 1) * n].to_vec()));
        }
        return out;
    }

    // Weyl estimate of 2D mode count up to k_max, plus generous margin.
    let k_max = k_max_sq.sqrt();
    let n_est = ((area * k_max_sq / (4.0 * PI) + perim * k_max / (4.0 * PI)).ceil() as usize) + 14;
    let max_cap = (n_est * 3).max(640);
    let m_steps = ((n_est as f64 * 2.5).ceil() as usize + 30).clamp(90, n.min(max_cap));

    // Negative shift τ = 0.35 * k_max² keeps (K + τ M) strictly SPD and compresses the entire
    // spectrum [0, k_max²] into well-separated largest eigenvalues of (K + τ M)⁻¹ M.
    let tau = (0.35 * k_max_sq).max(1.0);
    let mut a_chol = BandSym::new(n, k_band.bw);
    for idx in 0..a_chol.data.len() {
        a_chol.data[idx] = k_band.data[idx] + tau * m_band.data[idx];
    }
    a_chol.cholesky_in_place();

    // Lanczos basis vectors Q (m_steps × n) and M-products Z = M Q (m_steps × n).
    let mut q_vecs: Vec<Vec<f64>> = Vec::with_capacity(m_steps);
    let mut z_vecs: Vec<Vec<f64>> = Vec::with_capacity(m_steps);
    let mut alpha = Vec::with_capacity(m_steps);
    let mut beta = Vec::with_capacity(m_steps); // beta[0] unused (EISPACK tql2 convention)
    beta.push(0.0);

    // Deterministic mixed starting vector with strong overlap across all symmetry sectors.
    let mut q0 = vec![0.0; n];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for (i, v) in q0.iter_mut().enumerate() {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let r = ((state >> 33) as f64) / (u32::MAX as f64) - 0.5;
        *v = 0.35 + r + 0.15 * ((i as f64 * 0.37).sin());
    }
    let mut z0 = vec![0.0; n];
    m_band.matvec(&q0, &mut z0);
    let nrm0: f64 = q0.iter().zip(&z0).map(|(a, b)| a * b).sum::<f64>().max(1e-30).sqrt();
    for i in 0..n {
        q0[i] /= nrm0;
        z0[i] /= nrm0;
    }
    q_vecs.push(q0);
    z_vecs.push(z0);

    let mut w = vec![0.0; n];
    let mut mw = vec![0.0; n];
    let mut beta_last = 0.0;

    for j in 0..m_steps {
        a_chol.cholesky_solve(&z_vecs[j], &mut w);

        let aj: f64 = z_vecs[j].iter().zip(&w).map(|(a, b)| a * b).sum();
        alpha.push(aj);

        // w -= aj * q_j + beta_j * q_{j-1}
        let qj = &q_vecs[j];
        for i in 0..n {
            w[i] -= aj * qj[i];
        }
        if j > 0 {
            let bj = beta[j];
            let qprev = &q_vecs[j - 1];
            for i in 0..n {
                w[i] -= bj * qprev[i];
            }
        }

        // Two-pass full M-reorthogonalization (eliminates loss of orthogonality & ghost modes).
        for _ in 0..2 {
            for k in 0..=j {
                let h = dot(&z_vecs[k], &w);
                for (wi, &qi) in w.iter_mut().zip(&q_vecs[k]) {
                    *wi -= h * qi;
                }
            }
        }

        m_band.matvec(&w, &mut mw);
        let mut bj = w.iter().zip(&mw).map(|(a, b)| a * b).sum::<f64>().max(0.0).sqrt();

        if j + 1 == m_steps {
            beta_last = bj;
            break;
        }

        if bj < 1e-12 {
            // Invariant subspace hit: restart with a fresh M-orthogonalized deterministic vector.
            for v in &mut w {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *v = ((state >> 33) as f64) / (u32::MAX as f64) - 0.5;
            }
            for _ in 0..2 {
                for k in 0..=j {
                    let h = dot(&z_vecs[k], &w);
                    for (wi, &qi) in w.iter_mut().zip(&q_vecs[k]) {
                        *wi -= h * qi;
                    }
                }
            }
            m_band.matvec(&w, &mut mw);
            bj = w.iter().zip(&mw).map(|(a, b)| a * b).sum::<f64>().max(0.0).sqrt();
            if bj < 1e-12 {
                break;
            }
            beta.push(0.0); // decoupled block
        } else {
            beta.push(bj);
        }

        let inv_b = 1.0 / bj;
        let q_next: Vec<f64> = w.iter().map(|&v| v * inv_b).collect();
        let z_next: Vec<f64> = mw.iter().map(|&v| v * inv_b).collect();
        q_vecs.push(q_next);
        z_vecs.push(z_next);
    }

    let m = alpha.len();
    let mut d = alpha;
    let mut e = beta;
    e.resize(m, 0.0);
    let mut z = vec![0.0; m * m];
    for i in 0..m {
        z[i * m + i] = 1.0;
    }
    tql2(&mut d, &mut e, &mut z, m);

    // Collect converged eigenpairs sorted ascending by physical eigenvalue λ = 1/μ - τ.
    // The Lanczos Ritz residual bound is `beta_last * |z_{m-1, col}|`; filter out unconverged
    // ghost Ritz values when Lanczos stopped short of full dimension `n`.
    let mut pairs: Vec<(f64, usize)> = d
        .iter()
        .enumerate()
        .filter_map(|(col, &mu)| {
            if mu <= 1e-12 {
                return None;
            }
            let lam = 1.0 / mu - tau;
            if m < n && beta_last > 0.0 {
                let phys_res = beta_last * z[col * m + (m - 1)].abs() / (mu * mu * lam.max(tau));
                if phys_res > 1e-3 {
                    return None;
                }
            }
            let k2 = if lam < 1e-8 { 0.0 } else { lam };
            (k2 <= k_max_sq).then_some((k2, col))
        })
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut out = Vec::with_capacity(pairs.len());
    for (k2, col) in pairs {
        let mut v = vec![0.0; n];
        for r in 0..m {
            let yr = z[col * m + r];
            if yr.abs() < 1e-16 {
                continue;
            }
            for (vi, &qi) in v.iter_mut().zip(&q_vecs[r]) {
                *vi += yr * qi;
            }
        }
        // Re-normalize in exact M-norm (handles any minor drift).
        let mn = m_band.quad(&v).max(1e-30).sqrt();
        for x in &mut v {
            *x /= mn;
        }
        out.push((k2, v));
    }
    out
}

/// Dot product with 8 independent partial sums, so the additions do not wait on each other.
fn dot(a: &[f64], b: &[f64]) -> f64 {
    debug_assert_eq!(a.len(), b.len());
    let (a8, a_tail) = a.as_chunks::<8>();
    let (b8, b_tail) = b.as_chunks::<8>();
    let mut s = [0.0; 8];
    for (x, y) in a8.iter().zip(b8) {
        for k in 0..8 {
            s[k] += x[k] * y[k];
        }
    }
    let tail: f64 = a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum();
    ((s[0] + s[1]) + (s[2] + s[3])) + ((s[4] + s[5]) + (s[6] + s[7])) + tail
}
