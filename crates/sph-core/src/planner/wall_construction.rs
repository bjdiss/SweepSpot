//! Wall construction profiles controlling boundary-to-volume LF absorption share, diaphragmatic
//! stud-wall bass damping (leakage), and low-frequency SBIR wall reflection factor.
//!
//! `WallConstruction::Standard` (the default) reproduces SweepSpot's exact pre-existing model
//! (`BOUNDARY_ABSORPTION_SHARE = 0.70`, zero extra wall damping, rigid `r_wall = 1.0` SBIR).

use crate::room::{ModalModel, BOUNDARY_ABSORPTION_SHARE};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Physical construction of the room's vertical walls affecting bass leakage and damping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallConstruction {
    /// Typical mixed room (matches SweepSpot's default `0.70` boundary absorption share).
    #[default]
    Standard,
    /// Rigid concrete, brick, or masonry walls: minimal bass leakage and strongest SBIR dips.
    Concrete,
    /// Lightweight drywall on wood/metal studs: walls flex as membrane absorbers (~45–125 Hz).
    Drywall,
    /// Very light timber frame, thin partitions, or plasterboard with strong bass leakage.
    OpenTimber,
}

impl WallConstruction {
    pub const ALL: [WallConstruction; 4] = [
        WallConstruction::Standard,
        WallConstruction::Concrete,
        WallConstruction::Drywall,
        WallConstruction::OpenTimber,
    ];

    pub const fn is_standard(&self) -> bool {
        matches!(self, WallConstruction::Standard)
    }

    pub const fn index(self) -> i32 {
        match self {
            WallConstruction::Standard => 0,
            WallConstruction::Concrete => 1,
            WallConstruction::Drywall => 2,
            WallConstruction::OpenTimber => 3,
        }
    }

    pub const fn from_index(idx: i32) -> Self {
        match idx {
            1 => WallConstruction::Concrete,
            2 => WallConstruction::Drywall,
            3 => WallConstruction::OpenTimber,
            _ => WallConstruction::Standard,
        }
    }

    /// Short UI label.
    pub const fn label(self) -> &'static str {
        match self {
            WallConstruction::Standard => "Standard",
            WallConstruction::Concrete => "Concrete",
            WallConstruction::Drywall => "Drywall",
            WallConstruction::OpenTimber => "Timber",
        }
    }

    /// Share of the baseline low-frequency absorption sitting on the room boundaries vs volume.
    pub const fn boundary_share(self) -> f64 {
        match self {
            WallConstruction::Standard => BOUNDARY_ABSORPTION_SHARE,
            WallConstruction::Concrete => 0.45,
            WallConstruction::Drywall => 0.85,
            WallConstruction::OpenTimber => 0.90,
        }
    }

    /// Extra diaphragmatic low-frequency absorption coefficient `α_wall(f)` of flexing walls
    /// (zero for `Standard` and `Concrete`). Broadly peaked around typical stud-wall resonance
    /// (~70 Hz) and tapering gently above 125 Hz.
    pub fn lf_wall_alpha(self, f_hz: f64) -> f64 {
        let peak = match self {
            WallConstruction::Standard | WallConstruction::Concrete => return 0.0,
            WallConstruction::Drywall => 0.14,
            WallConstruction::OpenTimber => 0.24,
        };
        if !f_hz.is_finite() || f_hz <= 0.0 {
            return 0.0;
        }
        // Log-frequency bell centered at 70 Hz (~1.15 octaves wide) matching published drywall curves.
        let oct = (f_hz.clamp(20.0, 320.0) / 70.0).log2();
        let sigma = 1.15;
        let bell = (-0.5 * (oct / sigma).powi(2)).exp();
        // Low walls continue transmitting sub-50 Hz pressure via compliance rather than going rigid.
        let sub_floor = if f_hz < 70.0 { 0.55 } else { 0.0 };
        (peak * bell.max(sub_floor)).clamp(0.0, 0.35)
    }

    /// Pressure reflection factor `r_wall(f)` used in Waterhouse's SBIR image-source sum.
    ///
    /// Returns `1.0` for `Standard`/`Concrete` and softens wall-reflection cancellations for
    /// lightweight flexing walls (`sqrt(1 - α_wall(f))`, floored at `0.78`).
    pub fn sbir_wall_refl(self, f_hz: f64) -> f64 {
        let a = self.lf_wall_alpha(f_hz);
        if a <= 0.0 {
            1.0
        } else {
            (1.0 - a).max(0.0).sqrt().clamp(0.78, 1.0)
        }
    }
}

/// Apply wall-construction boundary share and diaphragmatic wall-flexing bass damping to `model`.
///
/// Uses Morse & Ingard vertical-wall coupling so pure vertical modes (grazing all four vertical
/// walls in flat box and L/U rooms) receive `0.5`, single-axis horizontal modes weight the walls
/// they strike head-on vs graze, and oblique/horizontal-tangential modes receive `1.0`.
pub fn apply_wall_model(model: &mut ModalModel, construction: WallConstruction) {
    if construction.is_standard() {
        return;
    }
    model.apply_boundary_share(construction.boundary_share());
    if !matches!(construction, WallConstruction::Drywall | WallConstruction::OpenTimber) {
        return;
    }
    let room = model.room;
    let wall_area = room.wall_area_total();
    let vol = room.volume().max(1.0);
    // Diffuse wall-boundary damping increment: δ_add = c · S_wall · α(f) / (8 · V) · coupling.
    // Scaled gently (half of open-window sabin equivalent since RT60 already includes nominal loss).
    let coeff = model.c / (16.0 * vol);
    for mi in 0..model.modes.len() {
        let coupling = model.vertical_wall_coupling(mi);
        let m = &mut model.modes[mi];
        if m.omega <= 1e-6 {
            continue;
        }
        let f = m.omega / (2.0 * PI);
        let alpha = construction.lf_wall_alpha(f);
        if alpha <= 0.0 {
            continue;
        }
        let add = coeff * wall_area * alpha * coupling;
        let max_delta = (6.91_f64 / 0.10).min(0.45 * m.omega);
        m.delta = (m.delta + add).min(max_delta.max(m.delta));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::RoomDims;
    use crate::SPEED_OF_SOUND;

    #[test]
    fn standard_is_exact_noop_and_lightweight_walls_damp_lf_more() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let base = ModalModel::new(room, 200.0, 0.45, SPEED_OF_SOUND);
        let mut std_m = base.clone();
        apply_wall_model(&mut std_m, WallConstruction::Standard);
        for (a, b) in base.modes.iter().zip(&std_m.modes) {
            assert!((a.delta - b.delta).abs() < 1e-12);
        }

        let mut drywall = base.clone();
        apply_wall_model(&mut drywall, WallConstruction::Drywall);
        let mut timber = base.clone();
        apply_wall_model(&mut timber, WallConstruction::OpenTimber);
        let mut concrete = base.clone();
        apply_wall_model(&mut concrete, WallConstruction::Concrete);

        // Pick a horizontal axial mode (~38 Hz or ~28 Hz).
        let idx = base.modes.iter().position(|m| m.n == [1, 0, 0]).unwrap();
        assert!(drywall.modes[idx].delta > base.modes[idx].delta);
        assert!(timber.modes[idx].delta > drywall.modes[idx].delta);
        // Concrete has lower boundary share -> axial mode gets higher damp_factor than Standard.
        assert!(concrete.modes[idx].damp_factor > base.modes[idx].damp_factor);
        assert!(WallConstruction::Drywall.sbir_wall_refl(70.0) < 1.0);
        assert!((WallConstruction::Concrete.sbir_wall_refl(70.0) - 1.0).abs() < 1e-12);

        // Pure vertical mode grazes all four vertical walls (0.5 coupling vs 1.0 for oblique).
        let vz = base.modes.iter().position(|m| m.n == [0, 0, 1]).unwrap();
        let ob = base.modes.iter().position(|m| m.n == [1, 1, 1]).unwrap();
        assert!((base.vertical_wall_coupling(vz) - 0.5).abs() < 1e-12);
        assert!((base.vertical_wall_coupling(ob) - 1.0).abs() < 1e-12);
        assert!(base.vertical_wall_coupling(idx) > 0.5 && base.vertical_wall_coupling(idx) < 1.0);
    }

    #[test]
    fn serde_round_trips_and_defaults_standard() {
        assert_eq!(WallConstruction::from_index(2), WallConstruction::Drywall);
        assert_eq!(WallConstruction::from_index(99), WallConstruction::Standard);
        let json = serde_json::to_string(&WallConstruction::OpenTimber).unwrap();
        let back: WallConstruction = serde_json::from_str(&json).unwrap();
        assert_eq!(back, WallConstruction::OpenTimber);
    }
}
