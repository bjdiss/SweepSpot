//! Trial: a door as a patch of wall that moves, instead of a patch that only absorbs.
//!
//! The planner's usual door model ([`crate::openings`]) adds damping to the room's rigid-wall
//! modes and leaves their frequencies and shapes alone. This module is the model behind
//! [`crate::planner::Layout::door_trial`]. It keeps the rigid-wall modes and corrects every
//! source-to-seat transfer for the air that moves through each doorway.
//!
//! ## Model
//!
//! Each doorway is one patch of area `S` on its wall. The air in the patch moves as one piece,
//! driven by the mean pressure on the patch against the specific impedance `Z` of what fills
//! the doorway and lies beyond it (`ζ = Z / ρc`). With the rigid-room transfer
//! `H₀(r, s) = Σₘ ψₘ(r) ψₘ(s) Kₘ` of [`ModalModel::transfer`] and the patch means `bₘ` of the
//! mode shapes, Green's theorem gives, for one patch,
//!
//! `H(r, s) = H₀(r, s) − y · H₀(r, patch) · H₀(patch, s) / (1 + y · H₀(patch, patch))`,
//! `y = j k S / (4π ζ)`,
//!
//! and for several patches the same with a small matrix in place of the division. This is
//! exact for the patch model: it moves the resonances, mixes the mode shapes and adds loss
//! together, and needs no new mode solve when a door changes.
//!
//! ## What loads the patch
//!
//! - **Open:** the plug of air in the wall's thickness ([`WALL_THICKNESS_M`]) and beyond it a
//!   large open space, taken as the radiation load of a piston in a large wall (resistance and
//!   mass both rise with frequency). The floor mirrors the doorway, so the piston has twice
//!   its area. No resonances of the space beyond are modelled.
//! - **Closed:** the leaf as a mass per square metre ([`DoorBuild::surface_mass_kg_m2`]) with a
//!   loss factor ([`LEAF_LOSS_FACTOR`]), and the same radiation load behind it. Gaps around the
//!   leaf and the stiffness of its hinges and latch are left out.
//!
//! ## Modes above the limit
//!
//! The room's modes stop at a highest frequency. The modes above it carry part of the air mass
//! that loads the patch on the room side (its near field). That missing part is worked out for
//! a patch in a large flat wall and added to the patch's load as a length of air
//! ([`DoorPatch::residual_length_m`]).

use crate::planner::{DoorBuild, ObjectKind, RoomObject};
use crate::room::{ModalModel, Point3};
use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

/// Density of air at about 20 °C, kg/m³.
pub const AIR_DENSITY: f64 = 1.204;
/// Thickness of the wall a doorway goes through, m (an assumed interior wall).
pub const WALL_THICKNESS_M: f64 = 0.12;
/// Share of a closed leaf's mass reactance that is lost as heat (an assumed value).
pub const LEAF_LOSS_FACTOR: f64 = 0.1;
/// Widest step across a patch for the mean of the mode shapes, m (two sample points per step).
/// A step is also no longer than 0.4 of the shortest wavelength among the modes.
const SAMPLE_STEP_M: f64 = 0.4;

/// What fills a doorway patch and lies beyond it.
#[derive(Clone, Copy, Debug)]
pub enum PatchLoad {
    /// An open doorway onto a large space.
    Open,
    /// A closed leaf of this mass, kg/m², with the large space behind it.
    Leaf { mass_kg_m2: f64 },
    /// A given specific impedance ratio `ζ(f)` and nothing else (for tests with known answers).
    Given(fn(f64) -> Complex64),
}

/// One doorway as a patch on a wall.
#[derive(Clone, Debug)]
pub struct DoorPatch {
    /// Area of the patch, m².
    pub area: f64,
    /// Radius of the round piston that stands for the patch (and its mirror image in the floor)
    /// in the radiation load, m.
    pub piston_radius_m: f64,
    /// Length of air that loads one side of the patch at low frequency, m, for the patch in a
    /// large flat wall.
    pub end_length_m: f64,
    /// The part of [`Self::end_length_m`] on the room side that the room's modes do not carry
    /// because they stop at a highest frequency, m.
    pub residual_length_m: f64,
    /// Mean of each mode shape over the patch.
    pub shape_means: Vec<f64>,
    pub load: PatchLoad,
}

impl DoorPatch {
    /// The patch `lo`–`hi` (a thin box on a wall, as [`crate::openings::doorway_box`] gives it)
    /// in `model`'s room.
    pub fn new(model: &ModalModel, lo: [f64; 3], hi: [f64; 3], load: PatchLoad) -> Self {
        let room = model.room;
        // The thin horizontal axis is the wall's normal; the patch runs along the other one.
        let along = if (hi[0] - lo[0]) >= (hi[1] - lo[1]) { 0 } else { 1 };
        let width = (hi[along] - lo[along]).max(1e-3);
        let height = (hi[2] - lo[2]).max(1e-3);
        let area = width * height;
        // A doorway that starts at the floor acts with its mirror image in the floor.
        let on_floor = lo[2] < 0.05;
        let (p, q) = if on_floor { (width, 2.0 * height) } else { (width, height) };
        let k_max = model.modes.iter().map(|m| m.omega).fold(0.0, f64::max) / model.c.max(1.0);
        let end_length_m = rect_end_length(p, q);
        let residual_length_m = (end_length_m - retained_end_length(p, q, k_max)).max(0.0);

        // Mean of the mode shapes: two-point Gauss steps across and up the patch.
        let n_modes = model.modes.len();
        let step = if k_max > 0.0 { SAMPLE_STEP_M.min(0.4 * 2.0 * PI / k_max) } else { SAMPLE_STEP_M };
        let gauss = |len: f64| -> Vec<f64> {
            let n = (len / step).ceil().max(1.0) as usize;
            let g = 0.5 / 3f64.sqrt();
            (0..n).flat_map(|i| [(i as f64 + 0.5 - g) / n as f64, (i as f64 + 0.5 + g) / n as f64]).collect()
        };
        let (ts, zs) = (gauss(width), gauss(height));
        let mut shape_means = vec![0.0; n_modes];
        let mut shapes = vec![0.0; n_modes];
        let weight = 1.0 / (ts.len() * zs.len()) as f64;
        let mid = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
        for &t in &ts {
            let mut xy = mid;
            xy[along] = lo[along] + t * width;
            for &z in &zs {
                let p = room.clamp(Point3::new(xy[0], xy[1], lo[2] + z * height), 0.01);
                model.shapes_into(&p, &mut shapes);
                for (acc, &v) in shape_means.iter_mut().zip(&shapes) {
                    *acc += weight * v;
                }
            }
        }
        Self { area, piston_radius_m: (p * q / PI).sqrt(), end_length_m, residual_length_m, shape_means, load }
    }

    /// Specific impedance ratio `ζ = Z / ρc` the room sees at the patch at `f_hz`, for speed of
    /// sound `c`.
    pub fn zeta(&self, f_hz: f64, c: f64) -> Complex64 {
        let k = 2.0 * PI * f_hz / c;
        let a = self.piston_radius_m;
        let (r1, x1) = piston_r1_x1(2.0 * k * a);
        // The round piston's mass, scaled to that of the rectangle at low frequency.
        let x_scale = self.end_length_m / (8.0 * a / (3.0 * PI));
        let beyond = Complex64::new(r1, x1 * x_scale + k * self.residual_length_m);
        match self.load {
            PatchLoad::Open => beyond + Complex64::new(0.0, k * WALL_THICKNESS_M),
            PatchLoad::Leaf { mass_kg_m2 } => {
                let wm = 2.0 * PI * f_hz * mass_kg_m2.max(0.0) / (AIR_DENSITY * c);
                beyond + Complex64::new(LEAF_LOSS_FACTOR * wm, wm)
            }
            PatchLoad::Given(z) => z(f_hz),
        }
    }
}

/// Every doorway of a room as a patch, for the corrected transfer.
#[derive(Clone, Debug)]
pub struct DoorCoupling {
    pub patches: Vec<DoorPatch>,
}

impl DoorCoupling {
    /// The doorways of the doors in `objects` that are on a wall and not disabled
    /// ([`crate::openings::doorway_box`]), open or closed as each door is; `None` if there is
    /// none. `model` must be the room's model (damped or not: only its mode shapes are read).
    pub fn for_objects(model: &ModalModel, objects: &[RoomObject]) -> Option<Self> {
        let patches: Vec<DoorPatch> = objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Door)
            .filter_map(|o| {
                let (lo, hi) = crate::openings::doorway_box(model.room, o)?;
                Some(DoorPatch::new(model, lo, hi, door_load(o)))
            })
            .collect();
        (!patches.is_empty() && !model.modes.is_empty()).then_some(Self { patches })
    }

    /// Transfer function at `freqs` with the doorways in place, normalised as
    /// [`ModalModel::transfer`] is. `src` and `rcv` are the mode shapes at the source and the
    /// receiver ([`ModalModel::shapes`]).
    pub fn transfer(&self, model: &ModalModel, src: &[f64], rcv: &[f64], freqs: &[f64]) -> Vec<Complex64> {
        let p = self.patches.len();
        let scale = 4.0 * PI * model.c * model.c / model.room.volume();
        let zero = Complex64::new(0.0, 0.0);
        let (mut gr, mut gs, mut g) = (vec![zero; p], vec![zero; p], vec![zero; p * p]);
        freqs
            .iter()
            .map(|&f| {
                let w = 2.0 * PI * f;
                let mut h0 = zero;
                gr.fill(zero);
                gs.fill(zero);
                g.fill(zero);
                for (mi, m) in model.modes.iter().enumerate() {
                    let km = scale / (m.lambda * Complex64::new(m.omega * m.omega - w * w, 2.0 * m.delta * w));
                    h0 += km * (src[mi] * rcv[mi]);
                    for i in 0..p {
                        let bi = self.patches[i].shape_means[mi];
                        gr[i] += km * (rcv[mi] * bi);
                        gs[i] += km * (src[mi] * bi);
                        for j in 0..p {
                            g[i * p + j] += km * (bi * self.patches[j].shape_means[mi]);
                        }
                    }
                }
                let inv = self.weights(f, model.c, &g);
                let mut corr = zero;
                for i in 0..p {
                    for j in 0..p {
                        corr += gr[i] * inv[i * p + j] * gs[j];
                    }
                }
                h0 - corr
            })
            .collect()
    }

    /// The matrix `W = (Y⁻¹ + G)⁻¹` at `f_hz`, row by row, for the patch-to-patch transfers `g`:
    /// the corrected transfer is `H₀(r, s) − Σᵢⱼ H₀(r, i) Wᵢⱼ H₀(j, s)`.
    fn weights(&self, f_hz: f64, c: f64, g: &[Complex64]) -> Vec<Complex64> {
        let p = self.patches.len();
        let k = (2.0 * PI * f_hz / c).max(1e-9);
        let mut a = g.to_vec();
        for (i, patch) in self.patches.iter().enumerate() {
            // 1 / y = 4π ζ / (j k S)
            a[i * p + i] += 4.0 * PI * patch.zeta(f_hz, c) / Complex64::new(0.0, k * patch.area.max(1e-9));
        }
        invert(a, p)
    }
}

/// How the door `o` loads its doorway.
fn door_load(o: &RoomObject) -> PatchLoad {
    if o.open {
        PatchLoad::Open
    } else {
        leaf_load(o.door_build)
    }
}

/// The load of a closed door's leaf of the build `build`.
pub(crate) fn leaf_load(build: DoorBuild) -> PatchLoad {
    PatchLoad::Leaf { mass_kg_m2: build.surface_mass_kg_m2() }
}

/// The corrections of a [`DoorCoupling`] on a fixed list of frequencies, ready to apply to
/// sums over a precomputed modal kernel `K[f · n_modes + m]`.
pub(crate) struct DoorKernel {
    patches: usize,
    n_modes: usize,
    n_freqs: usize,
    /// `bk[(i · n_freqs + f) · n_modes + m] = bᵢₘ · K[f, m]`.
    bk_re: Vec<f64>,
    bk_im: Vec<f64>,
    /// `W` at each frequency: `w[(f · patches + i) · patches + j]`.
    w: Vec<Complex64>,
}

impl DoorKernel {
    pub(crate) fn new(coupling: &DoorCoupling, c: f64, freqs: &[f64], k_re: &[f64], k_im: &[f64]) -> Self {
        let p = coupling.patches.len();
        let n_freqs = freqs.len();
        let n_modes = k_re.len() / n_freqs.max(1);
        let mut bk_re = vec![0.0; p * n_freqs * n_modes];
        let mut bk_im = vec![0.0; p * n_freqs * n_modes];
        let mut w = Vec::with_capacity(n_freqs * p * p);
        let mut g = vec![Complex64::new(0.0, 0.0); p * p];
        for (fi, &f) in freqs.iter().enumerate() {
            let kr = &k_re[fi * n_modes..(fi + 1) * n_modes];
            let ki = &k_im[fi * n_modes..(fi + 1) * n_modes];
            for (i, patch) in coupling.patches.iter().enumerate() {
                let base = (i * n_freqs + fi) * n_modes;
                for m in 0..n_modes {
                    bk_re[base + m] = patch.shape_means[m] * kr[m];
                    bk_im[base + m] = patch.shape_means[m] * ki[m];
                }
                for (j, other) in coupling.patches.iter().enumerate() {
                    let (mut re, mut im) = (0.0, 0.0);
                    for m in 0..n_modes {
                        re += bk_re[base + m] * other.shape_means[m];
                        im += bk_im[base + m] * other.shape_means[m];
                    }
                    g[i * p + j] = Complex64::new(re, im);
                }
            }
            w.extend(coupling.weights(f, c, &g));
        }
        Self { patches: p, n_modes, n_freqs, bk_re, bk_im, w }
    }

    /// The transfers between each doorway and a point with the mode shapes `shapes` (or a set of
    /// sources with that sum of mode shapes): `out[f · patches + i] = Σₘ shapes[m] · bᵢₘ · K[f, m]`.
    /// A listening point's and a source's are worked out once each and joined by
    /// [`Self::combine`].
    pub(crate) fn project(&self, shapes: &[f64]) -> Vec<Complex64> {
        let p = self.patches;
        let mut out = Vec::with_capacity(self.n_freqs * p);
        for fi in 0..self.n_freqs {
            for i in 0..p {
                let base = (i * self.n_freqs + fi) * self.n_modes;
                let br = &self.bk_re[base..base + self.n_modes];
                let bi = &self.bk_im[base..base + self.n_modes];
                let (mut re, mut im) = (0.0, 0.0);
                for m in 0..self.n_modes {
                    re += shapes[m] * br[m];
                    im += shapes[m] * bi[m];
                }
                out.push(Complex64::new(re, im));
            }
        }
        out
    }

    /// Subtract the doorways' part from `h[f] = Σₘ r_shp[m] · s_w[m] · K[f, m]`, given
    /// [`Self::project`] of the receiver's mode shapes (`gr`) and of the source weights (`gs`).
    pub(crate) fn combine(&self, gr: &[Complex64], gs: &[Complex64], h: &mut [Complex64]) {
        let p = self.patches;
        for (fi, dst) in h.iter_mut().enumerate().take(self.n_freqs) {
            let w = &self.w[fi * p * p..(fi + 1) * p * p];
            let (gr, gs) = (&gr[fi * p..(fi + 1) * p], &gs[fi * p..(fi + 1) * p]);
            for i in 0..p {
                for j in 0..p {
                    *dst -= gr[i] * w[i * p + j] * gs[j];
                }
            }
        }
    }

    /// Subtract the doorways' part from `h[f] = Σₘ r_shp[m] · s_w[m] · K[f, m]`, for mode shapes
    /// `r_shp` at the receiver and source weights `s_w` (the mode shapes at one source, or a sum
    /// of them over several). Both sets of sums are worked out here for this one pair: the
    /// reference that [`Self::project`] and [`Self::combine`] are tested against.
    #[cfg(test)]
    pub(crate) fn correct(&self, r_shp: &[f64], s_w: &[f64], h: &mut [Complex64]) {
        let p = self.patches;
        let zero = Complex64::new(0.0, 0.0);
        let (mut gr, mut gs) = (vec![zero; p], vec![zero; p]);
        for (fi, dst) in h.iter_mut().enumerate().take(self.n_freqs) {
            for i in 0..p {
                let base = (i * self.n_freqs + fi) * self.n_modes;
                let br = &self.bk_re[base..base + self.n_modes];
                let bi = &self.bk_im[base..base + self.n_modes];
                let (mut rr, mut ri, mut sr, mut si) = (0.0, 0.0, 0.0, 0.0);
                for m in 0..self.n_modes {
                    rr += r_shp[m] * br[m];
                    ri += r_shp[m] * bi[m];
                    sr += s_w[m] * br[m];
                    si += s_w[m] * bi[m];
                }
                gr[i] = Complex64::new(rr, ri);
                gs[i] = Complex64::new(sr, si);
            }
            let w = &self.w[fi * p * p..(fi + 1) * p * p];
            for i in 0..p {
                for j in 0..p {
                    *dst -= gr[i] * w[i * p + j] * gs[j];
                }
            }
        }
    }
}

/// Inverse of the `n` × `n` complex matrix `a` (row by row), by elimination with row pivoting.
/// A matrix with no usable pivot gives all zeros (no correction).
fn invert(mut a: Vec<Complex64>, n: usize) -> Vec<Complex64> {
    let (zero, one) = (Complex64::new(0.0, 0.0), Complex64::new(1.0, 0.0));
    if n == 1 {
        return vec![if a[0].norm_sqr() > 0.0 { one / a[0] } else { zero }];
    }
    let mut inv = vec![zero; n * n];
    for i in 0..n {
        inv[i * n + i] = one;
    }
    for col in 0..n {
        let pivot = (col..n).max_by(|&r, &s| a[r * n + col].norm_sqr().total_cmp(&a[s * n + col].norm_sqr()));
        let Some(pivot) = pivot.filter(|&r| a[r * n + col].norm_sqr() > 0.0) else {
            return vec![zero; n * n];
        };
        if pivot != col {
            for j in 0..n {
                a.swap(col * n + j, pivot * n + j);
                inv.swap(col * n + j, pivot * n + j);
            }
        }
        let d = one / a[col * n + col];
        for j in 0..n {
            a[col * n + j] *= d;
            inv[col * n + j] *= d;
        }
        for r in (0..n).filter(|&r| r != col) {
            let f = a[r * n + col];
            if f == zero {
                continue;
            }
            for j in 0..n {
                let (ac, ic) = (a[col * n + j], inv[col * n + j]);
                a[r * n + j] -= f * ac;
                inv[r * n + j] -= f * ic;
            }
        }
    }
    inv
}

/// Length of air that loads one side of a `p` × `q` rectangular patch in a large flat wall at
/// low frequency, m: the mean over the patch of the potential `1 / (2π R)` of the whole patch.
pub fn rect_end_length(p: f64, q: f64) -> f64 {
    let (a, b) = (p.max(1e-6), q.max(1e-6));
    let integral = 2.0
        * (a * a * b * (b / a).asinh()
            + a * b * b * (a / b).asinh()
            + (a.powi(3) + b.powi(3) - (a * a + b * b).powf(1.5)) / 3.0);
    integral / (2.0 * PI * a * b)
}

/// The part of [`rect_end_length`] that modes with wavenumbers up to `k_max` carry.
///
/// In wavenumbers `κ` along the wall the full length is `(A / 4π²) ∫ |F(κ)|² / κ d²κ`, with
/// `F` the patch's normalised transform (a product of two sinc functions). Of each `κ < k_max`
/// the modes whose wavenumber across the room is below `√(k_max² − κ²)` carry the share
/// `(2/π) atan(√(k_max² − κ²) / κ)`. With `κ = k_max sin φ` that share is `1 − 2φ/π`.
fn retained_end_length(p: f64, q: f64, k_max: f64) -> f64 {
    if k_max <= 0.0 {
        return 0.0;
    }
    let sinc2 = |x: f64| if x.abs() < 1e-6 { 1.0 } else { (x.sin() / x).powi(2) };
    let n = ((4.0 * k_max * p.max(q) / PI).ceil() as usize + 16).clamp(48, 400);
    let step = 0.5 * PI / n as f64;
    let mut sum = 0.0;
    for it in 0..n {
        let (st, ct) = ((it as f64 + 0.5) * step).sin_cos();
        for ip in 0..n {
            let phi = (ip as f64 + 0.5) * step;
            let kappa = k_max * phi.sin();
            sum += phi.cos() * (1.0 - 2.0 * phi / PI) * sinc2(0.5 * kappa * ct * p) * sinc2(0.5 * kappa * st * q);
        }
    }
    p * q / (PI * PI) * k_max * sum * step * step
}

/// Radiation resistance and reactance `(R₁, X₁)` of a round piston in a large wall, as shares of
/// `ρc`, at `x = 2ka`: `R₁ = 1 − 2 J₁(x)/x`, `X₁ = 2 H₁(x)/x` (Bessel and Struve functions of
/// order one). For small `x`: `R₁ ≈ x²/8`, `X₁ ≈ 4x/(3π)`.
pub fn piston_r1_x1(x: f64) -> (f64, f64) {
    let x = x.abs();
    if x < 1e-6 {
        return (x * x / 8.0, 4.0 * x / (3.0 * PI));
    }
    if x > 20.0 {
        // Leading terms for large x.
        let amp = (2.0 / (PI * x)).sqrt();
        let (s, c) = (x - 0.75 * PI).sin_cos();
        let j1 = amp * (c - 3.0 / (8.0 * x) * s);
        let y1 = amp * (s + 3.0 / (8.0 * x) * c);
        let h1 = y1 + 2.0 / PI * (1.0 + 1.0 / (x * x));
        return (1.0 - 2.0 * j1 / x, 2.0 * h1 / x);
    }
    // Power series: J₁(x) = Σ (−1)ᵏ (x/2)^(2k+1) / (k! (k+1)!),
    // H₁(x) = (2/π) Σ (−1)ᵏ x^(2k+2) / ((1·3·…·(2k+1))² (2k+3)).
    let h = 0.5 * x;
    let (mut term, mut j1) = (h, h);
    for k in 1..60 {
        term *= -h * h / (k as f64 * (k as f64 + 1.0));
        j1 += term;
        if term.abs() < 1e-17 * j1.abs().max(1e-3) {
            break;
        }
    }
    let (mut term, mut h1) = (x * x / 3.0, x * x / 3.0);
    for k in 1..60 {
        let odd = 2.0 * k as f64 + 1.0;
        term *= -x * x / (odd * (odd + 2.0));
        h1 += term;
        if term.abs() < 1e-17 * h1.abs().max(1e-3) {
            break;
        }
    }
    (1.0 - 2.0 * j1 / x, 2.0 * (2.0 / PI * h1) / x)
}

#[cfg(test)]
#[path = "door_coupling_tests.rs"]
mod tests;
