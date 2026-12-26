//! High-accuracy finite-element and 3D spectral-FEM Helmholtz eigensolvers for non-rectangular
//! (L-shaped and U-shaped) rooms and four-sided gable (attic) ceilings.
//!
//! Three complementary solvers share the same physical normalization `(1/V) ∭ ψ² dV = 1` and
//! Morse & Ingard (§9.5) boundary-to-volume damping ratios `γ = (∬_{∂Ω} ψ² dS) / (∭_Ω ψ² dV)`:
//!
//! 1. [`FloorModes2D`]: Conformal biquadratic ($Q_2$) 2D finite-element solver on any rectilinear
//!    L- or U-shaped floor plan (with gentle grading near 270° re-entrant corners), solved via
//!    banded-Cholesky Shift-and-Invert Lanczos with full $M$-reorthogonalization. For flat
//!    ceilings, 3D modes separate exactly as `φ_m(x, y) · cos(n_z π z / H)`.
//! 2. [`Modal3D`] (quarter-room spectral Rayleigh–Ritz): For rectangular rooms with
//!    [`crate::room::Ceiling::DoubleGable`], exploits exact 4-fold `(Even/Odd)_x × (Even/Odd)_y`
//!    reflection symmetry on `[0, W/2] × [0, L/2] × [0, h(x, y)]` with piecewise-smooth exact
//!    sub-region quadrature across the hip diagonals and flat roof crease.
//! 3. [`Modal3D`] (hybrid 2D-FEM × mapped vertical Legendre): For L- or U-shaped rooms combined
//!    with *any* non-flat ceiling (`Slanted`, `Gable`, or `DoubleGable`), couples the exact 2D
//!    floor-plan FEM modes with vertical Legendre polynomials on `η = 2z/h(x, y) - 1`.

mod band_lanczos;
mod floor2d;
mod modal3d_gable;
mod modal3d_hybrid;
mod tri2d;
mod tri_mesh;

pub(crate) use floor2d::FloorModes2D;
pub(crate) use modal3d_hybrid::Modal3D;

use crate::room::{Footprint, RoomDims};
use std::f64::consts::PI;

/// Maximum active $Q_2$ nodes for 2D floor FEM (keeps solve time well under ~80 ms).
const MAX_FEM_NODES: usize = 1600;
/// Maximum basis functions per symmetry sector in the 3D quarter-room DoubleGable solver.
const MAX_3D_SECTOR_BASIS: usize = 420;
/// Maximum basis functions in the 3D hybrid 2D-FEM × vertical-Legendre solver.
const MAX_HYBRID_BASIS: usize = 720;

/// Weyl-law upper frequency limit `f` (Hz) for which `max_modes` basis functions still leave
/// adequate spectral headroom (`headroom` × physical mode count) inside `volume_m3`.
/// Prevents Rayleigh-Ritz basis saturation and eigenvalue inflation in very large rooms.
fn weyl_safe_fmax(volume_m3: f64, c: f64, max_basis: usize, sectors: f64, headroom: f64) -> f64 {
    let v = volume_m3.max(1.0);
    let target_modes = (max_basis as f64 * sectors / headroom).max(8.0);
    // 3D Weyl leading term: N(f) ≈ (4π/3) V (f/c)³ (plus ~20% margin for surface/edge terms).
    let f = c * (3.0 * target_modes / (4.0 * PI * v * 1.20)).cbrt();
    f.max(60.0)
}

/// All bays' shapes for a cache key (zeros where absent).
fn bays_key(r: &RoomDims) -> [[u64; 5]; 4] {
    r.all_bays().map(|b| {
        b.map_or([0; 5], |b| {
            [b.wall.index() as u64 + 1, b.offset.to_bits(), b.opening.to_bits(), b.front.to_bits(), b.depth.to_bits()]
        })
    })
}

/// All per-wall notches' shapes for a cache key (zeros where absent).
fn notches_key(r: &RoomDims) -> [[u64; 3]; 4] {
    r.all_notches().map(|n| n.map_or([0; 3], |n| [n.width.to_bits(), n.depth.to_bits(), n.offset.to_bits()]))
}

fn footprint_key(fp: Footprint) -> (u8, u8, u64, u64, u64) {
    match fp {
        Footprint::Rectangle => (0, 0, 0, 0, 0),
        Footprint::LShape { corner, cut_width, cut_length } => {
            (1, corner.index() as u8, cut_width.to_bits(), cut_length.to_bits(), 0)
        }
        Footprint::UShape { side, notch_width, notch_depth, notch_offset } => {
            (2, side.index() as u8, notch_width.to_bits(), notch_depth.to_bits(), notch_offset.to_bits())
        }
        Footprint::Polygon(poly) => (3, poly.len, poly.cache_hash(), poly.area().to_bits(), poly.verts[0][0].to_bits()),
    }
}

#[cfg(test)]
mod tests;
