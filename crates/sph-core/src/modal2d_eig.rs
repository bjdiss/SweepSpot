//! Dense generalized symmetric eigensolver (`K v = λ M v`) via Cholesky + Householder QL.

/// Callers of `solve_gen_sym_eig` treat eigenvalues below this as the zero mode.
const ZERO_MODE_EPS: f64 = 1e-9;

/// Solve the generalized symmetric eigenvalue problem `K v = λ M v` (`M` symmetric positive
/// definite), returning `(eigenvalues, eigenvectors)`. All `n` eigenvalues are returned, sorted
/// ascending. Eigenvectors are returned only for the leading eigenvalues
/// `<= lam_max.max(ZERO_MODE_EPS)`, so a zero mode always has its eigenvector. Eigenvector `k`
/// lives at `eigvecs[k * n..(k + 1) * n]`, belongs to eigenvalue `k` and satisfies `vᵀ M v = 1`;
/// the number of eigenvectors returned is `eigvecs.len() / n`.
pub(crate) fn solve_gen_sym_eig(k: &[f64], m: &[f64], n: usize, lam_max: f64) -> (Vec<f64>, Vec<f64>) {
    // 1. Cholesky factorisation M = L Lᵀ (lower triangular L, row-major).
    let mut l = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = m[i * n + j];
            for r in 0..j {
                sum -= l[i * n + r] * l[j * n + r];
            }
            if i == j {
                l[i * n + j] = sum.max(1e-15).sqrt();
            } else {
                l[i * n + j] = sum / l[j * n + j];
            }
        }
    }

    // 2. Transform to standard symmetric problem A = L⁻¹ K L⁻ᵀ.
    // First solve L Y = K (Y[i, j] = (L⁻¹ K)[i, j]), a whole row of Y at a time.
    let mut y = k[..n * n].to_vec();
    for i in 0..n {
        let (done, rest) = y.split_at_mut(i * n);
        let y_i = &mut rest[..n];
        for r in 0..i {
            let l_ir = l[i * n + r];
            for (v, &y_r) in y_i.iter_mut().zip(&done[r * n..(r + 1) * n]) {
                *v -= l_ir * y_r;
            }
        }
        let l_ii = l[i * n + i];
        for v in y_i {
            *v /= l_ii;
        }
    }
    // Next solve L Aᵀ = Yᵀ, a whole row of Aᵀ at a time, so `a` holds Aᵀ (a[j * n + i] = A[i, j]).
    // A is symmetric, and the symmetrisation below gives the same result for A and Aᵀ.
    let mut a = vec![0.0; n * n];
    for j in 0..n {
        let (done, rest) = a.split_at_mut(j * n);
        let a_j = &mut rest[..n];
        for (i, v) in a_j.iter_mut().enumerate() {
            *v = y[i * n + j];
        }
        for r in 0..j {
            let l_jr = l[j * n + r];
            for (v, &a_r) in a_j.iter_mut().zip(&done[r * n..(r + 1) * n]) {
                *v -= l_jr * a_r;
            }
        }
        let l_jj = l[j * n + j];
        for v in a_j {
            *v /= l_jj;
        }
    }
    // Symmetrise to cancel floating-point drift.
    for i in 0..n {
        for j in (i + 1)..n {
            let avg = 0.5 * (a[i * n + j] + a[j * n + i]);
            a[i * n + j] = avg;
            a[j * n + i] = avg;
        }
    }

    // 3. Householder tridiagonalisation (EISPACK tred2): A = Z T Zᵀ.
    let mut d = vec![0.0; n];
    let mut e = vec![0.0; n];
    tred2(&mut a, n, &mut d, &mut e);

    // 4. Implicit QL diagonalisation with Wilkinson shift (EISPACK tql2).
    tql2(&mut d, &mut e, &mut a, n);

    // 5. Sort eigenpairs ascending and back-transform v = L⁻ᵀ z for the eigenvalues callers keep.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| d[i].total_cmp(&d[j]));
    let eigvals: Vec<f64> = order.iter().map(|&col| d[col]).collect();
    let vec_cut = lam_max.max(ZERO_MODE_EPS);
    let n_vecs = eigvals.iter().position(|&lam| lam > vec_cut).unwrap_or(n);

    // Lᵀ row by row, so the back substitution reads it contiguously.
    let mut lt = vec![0.0; n * n];
    for r in 0..n {
        for i in 0..=r {
            lt[i * n + r] = l[r * n + i];
        }
    }
    let mut eigvecs = vec![0.0; n_vecs * n];
    // Solve Lᵀ v = z_col for 4 columns at a time; `x[r * 4 + c]` holds entry r of column c, so the
    // 4 independent sums run side by side.
    let mut x = vec![0.0; n * 4];
    for (block, cols) in order[..n_vecs].chunks(4).enumerate() {
        for i in (0..n).rev() {
            let mut sum = [0.0; 4];
            for (s, &col) in sum.iter_mut().zip(cols) {
                *s = a[col * n + i];
            }
            let lt_i = &lt[i * n..(i + 1) * n];
            for r in (i + 1)..n {
                let l_ri = lt_i[r];
                let x_r = &x[r * 4..r * 4 + 4];
                for c in 0..4 {
                    sum[c] -= l_ri * x_r[c];
                }
            }
            for c in 0..4 {
                x[i * 4 + c] = sum[c] / lt_i[i];
            }
        }
        for (c, dst) in eigvecs[block * 4 * n..(block * 4 + cols.len()) * n].chunks_exact_mut(n).enumerate() {
            for (i, v) in dst.iter_mut().enumerate() {
                *v = x[i * 4 + c];
            }
        }
    }
    (eigvals, eigvecs)
}

/// Householder reduction of a real symmetric `n × n` matrix `z` (overwritten with orthogonal
/// transformation matrix) to tridiagonal form `(d, e)`. `z` is stored column by column (column `c`
/// at `z[c * n..(c + 1) * n]`) so the inner loops walk contiguous memory.
fn tred2(z: &mut [f64], n: usize, d: &mut [f64], e: &mut [f64]) {
    for j in 0..n {
        d[j] = z[j * n + n - 1];
    }
    for i in (1..n).rev() {
        let scale: f64 = d[..i].iter().map(|v| v.abs()).sum();
        let mut h = 0.0;
        if scale == 0.0 {
            e[i] = d[i - 1];
            for j in 0..i {
                d[j] = z[j * n + i - 1];
                z[i * n + j] = 0.0;
                z[j * n + i] = 0.0;
            }
        } else {
            for dk in &mut d[..i] {
                *dk /= scale;
                h += *dk * *dk;
            }
            let f = d[i - 1];
            let g = if f > 0.0 { -h.sqrt() } else { h.sqrt() };
            e[i] = scale * g;
            h -= f * g;
            d[i - 1] = f - g;
            e[..i].fill(0.0);
            for j in 0..i {
                let dj = d[j];
                z[i * n + j] = dj;
                let mut g = e[j] + z[j * n + j] * dj;
                for k in (j + 1)..i {
                    g += z[j * n + k] * d[k];
                    e[k] += z[j * n + k] * dj;
                }
                e[j] = g;
            }
            let mut f = 0.0;
            for j in 0..i {
                e[j] /= h;
                f += e[j] * d[j];
            }
            let hh = f / (h + h);
            for j in 0..i {
                e[j] -= hh * d[j];
            }
            for j in 0..i {
                let f = d[j];
                let g = e[j];
                for k in j..i {
                    z[j * n + k] -= f * e[k] + g * d[k];
                }
                d[j] = z[j * n + i - 1];
                z[j * n + i] = 0.0;
            }
        }
        d[i] = h;
    }
    for i in 0..(n.saturating_sub(1)) {
        z[i * n + n - 1] = z[i * n + i];
        z[i * n + i] = 1.0;
        let h = d[i + 1];
        if h != 0.0 {
            for k in 0..=i {
                d[k] = z[(i + 1) * n + k] / h;
            }
            for j in 0..=i {
                let mut g = 0.0;
                for k in 0..=i {
                    g += z[(i + 1) * n + k] * z[j * n + k];
                }
                for k in 0..=i {
                    z[j * n + k] -= g * d[k];
                }
            }
        }
        for k in 0..=i {
            z[(i + 1) * n + k] = 0.0;
        }
    }
    for j in 0..n {
        d[j] = z[j * n + n - 1];
        z[j * n + n - 1] = 0.0;
    }
    if n > 0 {
        z[(n - 1) * n + (n - 1)] = 1.0;
        e[0] = 0.0;
    }
}

/// Implicit QL diagonalisation of a symmetric tridiagonal matrix `(d, e)`, accumulating
/// eigenvectors in the columns of `z`, stored column by column: eigenvector `k` (eigenvalue `d[k]`)
/// ends up at `z[k * n..(k + 1) * n]`.
pub(crate) fn tql2(d: &mut [f64], e: &mut [f64], z: &mut [f64], n: usize) {
    if n <= 1 {
        return;
    }
    for i in 1..n {
        e[i - 1] = e[i];
    }
    e[n - 1] = 0.0;

    let mut f = 0.0_f64;
    let mut tst1 = 0.0_f64;
    let eps = f64::EPSILON;

    for l in 0..n {
        tst1 = tst1.max(d[l].abs() + e[l].abs());
        let mut m = l;
        while m < n {
            if e[m].abs() <= eps * tst1 {
                break;
            }
            m += 1;
        }
        if m > l {
            let mut iter = 0;
            loop {
                iter += 1;
                if iter > 60 {
                    break;
                }
                let mut g = d[l];
                let mut p = (d[l + 1] - g) / (2.0 * e[l]);
                let mut r = p.hypot(1.0);
                if p < 0.0 {
                    r = -r;
                }
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                let dl1 = d[l + 1];
                let mut h = g - d[l];
                for dk in &mut d[(l + 2)..n] {
                    *dk -= h;
                }
                f += h;

                p = d[m];
                let mut c = 1.0;
                let mut c2 = c;
                let mut c3 = c;
                let el1 = e[l + 1];
                let mut s = 0.0;
                let mut s2 = 0.0;
                for i in (l..m).rev() {
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[i];
                    h = c * p;
                    r = p.hypot(e[i]);
                    e[i + 1] = s * r;
                    s = e[i] / r;
                    c = p / r;
                    p = c * d[i] - s * g;
                    d[i + 1] = h + s * (c * g + s * d[i]);
                    let (zi, zi1) = z[i * n..(i + 2) * n].split_at_mut(n);
                    for (b, a) in zi.iter_mut().zip(zi1.iter_mut()) {
                        let (av, bv) = (*a, *b);
                        *a = s * bv + c * av;
                        *b = c * bv - s * av;
                    }
                }
                p = -s * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
                if e[l].abs() <= eps * tst1 {
                    break;
                }
            }
        }
        d[l] += f;
        e[l] = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gen_sym_eig_returns_sorted_values_and_leading_m_normalised_vectors() {
        fn check(k: &[f64], m: &[f64], n: usize, want: &[f64], lam_max: f64) -> usize {
            let (vals, vecs) = solve_gen_sym_eig(k, m, n, lam_max);
            assert_eq!(vals.len(), n);
            for (i, (&got, &exp)) in vals.iter().zip(want).enumerate() {
                assert!((got - exp).abs() < 1e-10, "eigenvalue {i}: {got} vs {exp}");
            }
            assert_eq!(vecs.len() % n, 0);
            for (i, v) in vecs.chunks_exact(n).enumerate() {
                let mul = |a: &[f64], r: usize| (0..n).map(|c| a[r * n + c] * v[c]).sum::<f64>();
                for r in 0..n {
                    let (kv, mv) = (mul(k, r), mul(m, r));
                    assert!((kv - vals[i] * mv).abs() < 1e-9, "vector {i} row {r}: {kv} vs {}", vals[i] * mv);
                }
                let norm: f64 = (0..n).map(|r| v[r] * mul(m, r)).sum();
                assert!((norm - 1.0).abs() < 1e-10, "vector {i} M-norm {norm}");
            }
            vecs.len() / n
        }

        // Diagonal K with distinct unsorted entries and M = identity.
        let n = 7;
        let diag = [4.0, 0.5, 6.0, 2.0, 7.5, 1.0, 3.0];
        let mut want = diag.to_vec();
        want.sort_by(f64::total_cmp);
        let (mut k, mut m) = (vec![0.0; n * n], vec![0.0; n * n]);
        for i in 0..n {
            k[i * n + i] = diag[i];
            m[i * n + i] = 1.0;
        }
        assert_eq!(check(&k, &m, n, &want, 6.5), 6);
        assert_eq!(check(&k, &m, n, &want, 2.5), 3);
        assert_eq!(check(&k, &m, n, &want, 0.1), 0);
        assert_eq!(check(&k, &m, n, &want, f64::INFINITY), n);

        // Non-diagonal M = L Lᵀ and K = L D Lᵀ.
        let n = 6;
        let diag = [5.0, 0.5, 3.5, 7.0, 1.5, 2.0];
        let mut want = diag.to_vec();
        want.sort_by(f64::total_cmp);
        let mut l = vec![0.0; n * n];
        for i in 0..n {
            for j in 0..i {
                l[i * n + j] = 0.3 * ((i * 3 + j * 5) % 7) as f64 - 0.8;
            }
            l[i * n + i] = 1.0 + 0.25 * i as f64;
        }
        let (mut k, mut m) = (vec![0.0; n * n], vec![0.0; n * n]);
        for i in 0..n {
            for j in 0..n {
                for r in 0..n {
                    m[i * n + j] += l[i * n + r] * l[j * n + r];
                    k[i * n + j] += l[i * n + r] * diag[r] * l[j * n + r];
                }
            }
        }
        assert_eq!(check(&k, &m, n, &want, 6.0), 5);
        assert_eq!(check(&k, &m, n, &want, 1.0), 1);
        assert_eq!(check(&k, &m, n, &want, 0.1), 0);
        assert_eq!(check(&k, &m, n, &want, f64::INFINITY), n);
    }
}
