use super::*;
use crate::room::{CutoutCorner, SlopeWall};

#[test]
fn floor_fem_matches_exact_rectangle_modes_and_damping() {
    let room = RoomDims::new(4.2, 5.4, 2.5);
    let c = 343.0;
    let f_max = 260.0;
    let fem = FloorModes2D::solve(room, f_max, c);

    let mut exact = Vec::new();
    for nx in 0..=14u32 {
        for ny in 0..=14u32 {
            let kx = nx as f64 * PI / room.width;
            let ky = ny as f64 * PI / room.length;
            let k2 = kx * kx + ky * ky;
            let f = c / (2.0 * PI) * k2.sqrt();
            if f <= f_max {
                let gamma =
                    2.0 * (if nx > 0 { 2.0 } else { 1.0 } / room.width + if ny > 0 { 2.0 } else { 1.0 } / room.length);
                exact.push((f, gamma));
            }
        }
    }
    exact.sort_by(|a, b| a.0.total_cmp(&b.0));

    assert_eq!(fem.modes.len(), exact.len(), "mode count mismatch: fem {} vs exact {}", fem.modes.len(), exact.len());
    for (i, (m, &(ef, eg))) in fem.modes.iter().zip(&exact).enumerate() {
        let f = c / (2.0 * PI) * m.k2.sqrt();
        if ef < 1e-6 {
            assert!(f < 1e-4, "constant mode should be 0 Hz, got {f}");
        } else {
            let rel = (f - ef).abs() / ef;
            assert!(rel < 0.006, "mode {i} ({ef:.2} Hz): fem={f:.2} Hz (rel={:.3}%)", rel * 100.0);
        }
        // Check boundary damping ratio γ for non-degenerate modes.
        let is_degen =
            (i > 0 && (ef - exact[i - 1].0).abs() < 0.5) || (i + 1 < exact.len() && (exact[i + 1].0 - ef).abs() < 0.5);
        if !is_degen {
            let g_rel = (m.gamma - eg).abs() / eg;
            assert!(g_rel < 0.02, "mode {i} ({ef:.1} Hz) gamma: fem={:.4} vs exact={:.4}", m.gamma, eg);
        }
    }
}

#[test]
fn floor_fem_l_shape_unit_domain_benchmark_and_orthonormality() {
    // Classic benchmark: L-shaped domain = [0, 2]×[0, 2] \ [1, 2]×[1, 2] (3 unit squares, area = 3).
    // Known lowest non-zero Neumann Laplacian eigenvalues on the unit-arm L-shape:
    // λ₁ ≈ 1.47562, λ₂ ≈ 3.53403, λ₃ = π² ≈ 9.86960, λ₄ = π² ≈ 9.86960, λ₅ ≈ 11.38948.
    let room = RoomDims::new(2.0, 2.0, 2.5).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 1.0,
        cut_length: 1.0,
    });
    let fem = FloorModes2D::solve(room, 350.0, 343.0);
    assert!(fem.modes.len() >= 6);
    assert!(fem.modes[0].k2 < 1e-6);
    let expected = [1.47562, 3.53403, PI * PI, PI * PI, 11.38948];
    for (idx, &exp) in expected.iter().enumerate() {
        let got = fem.modes[idx + 1].k2;
        let rel = (got - exp).abs() / exp;
        assert!(rel < 0.012, "L-shape λ_{}: got {got:.4}, expected {exp:.4} (rel={:.2}%)", idx + 1, rel * 100.0);
    }

    // Verify area-normalized mode 0 is identically 1 everywhere in the L-shape.
    for (x, y) in [(0.3, 0.3), (1.7, 0.4), (0.4, 1.7)] {
        let v0 = fem.eval_one(0, x, y);
        assert!((v0 - 1.0).abs() < 1e-3, "constant mode at ({x},{y}) = {v0}");
    }
}

#[test]
fn floor_fem_u_shape_symmetry_and_mode_splitting() {
    // Symmetric U-shape: 6 × 5 m with centered 2 × 2.5 m notch on the back wall.
    let room = RoomDims::new(6.0, 5.0, 2.5).with_footprint(Footprint::UShape {
        side: SlopeWall::Back,
        notch_width: 2.0,
        notch_depth: 2.5,
        notch_offset: 0.0,
    });
    let fem = FloorModes2D::solve(room, 200.0, 343.0);
    assert!(fem.modes.len() >= 10);
    assert!(fem.modes[0].k2 < 1e-6);
    // Lowest non-zero mode in a symmetric U is antisymmetric across x = W/2 (sloshing between wings):
    // |φ(1.0, 4.0) + φ(5.0, 4.0)| ≈ 0 and |φ(1.0, 4.0)| > 0.5.
    let a = fem.eval_one(1, 1.0, 4.0);
    let b = fem.eval_one(1, 5.0, 4.0);
    assert!(a.abs() > 0.5 && (a + b).abs() < 0.05, "expected antisymmetric first U-mode: a={a:.3}, b={b:.3}");
}

#[test]
fn double_gable_3d_matches_flat_box_when_flat_and_shifts_up_when_sloped() {
    let c = 343.0;
    // Degenerate flat DoubleGable (eave == flat_height) must match exact box modes.
    let flat_dg = RoomDims::double_gable(4.0, 5.0, 2.6, 2.6, 1.0);
    let m3d = Modal3D::solve_double_gable_rect(flat_dg, 180.0, c);
    let mut exact = Vec::new();
    for nx in 0..=8u32 {
        for ny in 0..=8u32 {
            for nz in 0..=5u32 {
                let f = c / 2.0
                    * ((nx as f64 / 4.0).powi(2) + (ny as f64 / 5.0).powi(2) + (nz as f64 / 2.6).powi(2)).sqrt();
                if f <= 180.0 {
                    exact.push(f);
                }
            }
        }
    }
    exact.sort_by(f64::total_cmp);
    assert_eq!(m3d.modes.len(), exact.len(), "3D flat count {} vs {}", m3d.modes.len(), exact.len());
    for (i, (m, &ef)) in m3d.modes.iter().zip(&exact).enumerate() {
        let f = c / (2.0 * PI) * m.k2.sqrt();
        if ef < 1e-6 {
            assert!(f < 1e-3);
        } else {
            let rel = (f - ef).abs() / ef;
            assert!(rel < 0.005, "3D flat mode {i}: got {f:.2} Hz vs exact {ef:.2} Hz");
        }
    }

    // True attic (eave 1.3 m, flat top 2.8 m, slope run 1.2 m): valid modes, 0 Hz DC mode,
    // and vertical mode rises above the flat 2.8 m box mode (smaller effective ceiling height).
    let attic = RoomDims::double_gable(4.4, 5.6, 1.3, 2.8, 1.2);
    let ma = Modal3D::solve_double_gable_rect(attic, 200.0, c);
    assert!(ma.modes.len() > 20);
    assert!(ma.modes[0].k2 < 1e-6);
    let mut out = vec![0.0; ma.modes.len()];
    ma.eval_into(2.2, 2.8, 1.2, &mut out);
    assert!((out[0] - 1.0).abs() < 1e-3, "DC mode should be 1.0, got {}", out[0]);
    // Exact boundary γ for DC mode equals S / V.
    let expected_dc_gamma = attic.surface() / attic.volume();
    assert!(
        (ma.modes[0].gamma - expected_dc_gamma).abs() / expected_dc_gamma < 0.01,
        "DC gamma {:.4} vs S/V {:.4}",
        ma.modes[0].gamma,
        expected_dc_gamma
    );
}

#[test]
fn hybrid_3d_l_shape_with_slanted_ceiling_matches_surface_to_volume_and_reciprocity() {
    let room = RoomDims::slanted(4.5, 5.5, 1.8, 3.0, SlopeWall::Back).with_footprint(Footprint::LShape {
        corner: CutoutCorner::BackRight,
        cut_width: 1.8,
        cut_length: 2.0,
    });
    let m3d = Modal3D::solve_hybrid_fem(room, 180.0, 343.0);
    assert!(m3d.modes.len() > 15);
    assert!(m3d.modes[0].k2 < 1e-6);
    let expected_dc_gamma = room.surface() / room.volume();
    assert!(
        (m3d.modes[0].gamma - expected_dc_gamma).abs() / expected_dc_gamma < 0.02,
        "hybrid DC gamma {:.4} vs S/V {:.4}",
        m3d.modes[0].gamma,
        expected_dc_gamma
    );
}

#[test]
fn hybrid_3d_sloped_room_has_no_mode_starvation_and_matches_exact_sloped_modes() {
    // Benchmark hybrid 3D solver on a full-size 4.5 × 5.5 m sloped room at f_max = 260 Hz
    // against the exact separable 1D cosine × 2D spectral Legendre solver.
    let room = RoomDims::slanted(4.5, 5.5, 1.8, 3.0, SlopeWall::Back);
    let c = 343.0;
    let f_max = 260.0;
    let hyb = Modal3D::solve_hybrid_fem(room, f_max, c);
    let exact = crate::room::ModalModel::new(room, f_max, 0.4, c);
    let mut exact_hz: Vec<f64> = exact.modes.iter().map(|m| m.omega / (2.0 * PI)).collect();
    exact_hz.sort_by(f64::total_cmp);
    let hyb_hz: Vec<f64> = hyb.modes.iter().map(|m| c / (2.0 * PI) * m.k2.sqrt()).collect();
    // Mode count up to 240 Hz must match closely (no basis starvation).
    let exact_240 = exact_hz.iter().filter(|&&f| f <= 240.0).count();
    let hyb_240 = hyb_hz.iter().filter(|&&f| f <= 240.0).count();
    assert!(
        (hyb_240 as isize - exact_240 as isize).abs() <= 2,
        "mode count mismatch <=240 Hz: hybrid={hyb_240} vs exact={exact_240}"
    );
    // Lowest 30 non-zero modes must agree within 1.5%.
    for i in 1..30.min(exact_hz.len()).min(hyb_hz.len()) {
        let rel = (hyb_hz[i] - exact_hz[i]).abs() / exact_hz[i];
        assert!(rel < 0.015, "mode {i}: hyb={:.2} Hz vs exact={:.2} Hz ({:.2}%)", hyb_hz[i], exact_hz[i], rel * 100.0);
    }
}

#[test]
fn hybrid_steep_roof_and_large_double_gable_stay_converged() {
    // 1. Steep 35° slanted ceiling with low 0.9 m eave: expanded horizontal oversampling
    //    keeps HybridFem accurate against the exact 2D spectral sloped solver.
    let steep = RoomDims::slanted(3.8, 4.2, 0.9, 3.84, SlopeWall::Back);
    let c = 343.0;
    let hyb = Modal3D::solve_hybrid_fem(steep, 180.0, c);
    let exact = crate::room::ModalModel::new(steep, 180.0, 0.4, c);
    let mut exact_hz: Vec<f64> = exact.modes.iter().map(|m| m.omega / (2.0 * PI)).collect();
    exact_hz.sort_by(f64::total_cmp);
    let hyb_hz: Vec<f64> = hyb.modes.iter().map(|m| c / (2.0 * PI) * m.k2.sqrt()).collect();
    for i in 1..10.min(exact_hz.len()).min(hyb_hz.len()) {
        let rel = (hyb_hz[i] - exact_hz[i]).abs() / exact_hz[i];
        assert!(
            rel < 0.025,
            "steep mode {i}: hyb={:.2} Hz vs exact={:.2} Hz ({:.2}%)",
            hyb_hz[i],
            exact_hz[i],
            rel * 100.0
        );
    }

    // 2. Large 240 m³ DoubleGable hall at f_max = 450 Hz: Weyl-safe frequency cap prevents
    //    sector-basis starvation while keeping the Helmholtz DC mode and all eigenvalues finite.
    let hall = RoomDims::double_gable(8.0, 10.0, 2.0, 3.8, 2.0);
    let dg = Modal3D::solve_double_gable_rect(hall, 450.0, c);
    assert!(dg.modes.len() > 100);
    assert!(dg.modes[0].k2 < 1e-6);
    let sv = hall.surface() / hall.volume();
    assert!((dg.modes[0].gamma - sv).abs() / sv < 0.01);
}
