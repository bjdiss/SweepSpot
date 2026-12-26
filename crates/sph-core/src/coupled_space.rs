//! Coupled adjacent-room / stairwell acoustic energy balance for wall openings and open doors.
//!
//! Uses the classic Sabine/Kuttruff coupled-space aperture loss:
//! `α_eff(f) = A₂(f) / (S_open + A₂(f))`, where `A₂(f) = 0.161 · V₂ / T₂(f)` is the absorption
//! area of the adjacent volume `V₂` (m³) with reverberation time `T₂(f)` (s).
//!
//! When `CoupledSpace::FreeSpace` (the default) is selected, `α_eff = 1.0`, preserving the exact
//! existing open-window (`OPEN_DOORWAY`) behavior for backward compatibility.

use crate::planner::{ObjectKind, RoomObject};
use serde::{Deserialize, Serialize};

/// Type of adjacent space connected behind a wall opening or open door.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoupledSpace {
    /// Open-window approximation (`α = 1.0`: sound exiting does not return).
    #[default]
    FreeSpace,
    /// Small hallway or vestibule (~12 m³, moderate absorption).
    SmallHall,
    /// Typical furnished adjacent room (~45 m³, balanced absorption).
    AdjacentRoom,
    /// Open stairwell (~35 m³, hard surfaces, lively late tail).
    Stairwell,
    /// Large open-plan room / kitchen (~100 m³, mostly absorbs outgoing energy).
    OpenPlan,
}

impl CoupledSpace {
    pub const ALL: [CoupledSpace; 5] = [
        CoupledSpace::FreeSpace,
        CoupledSpace::SmallHall,
        CoupledSpace::AdjacentRoom,
        CoupledSpace::Stairwell,
        CoupledSpace::OpenPlan,
    ];

    pub const fn is_free_space(&self) -> bool {
        matches!(self, CoupledSpace::FreeSpace)
    }

    pub const fn index(self) -> i32 {
        match self {
            CoupledSpace::FreeSpace => 0,
            CoupledSpace::SmallHall => 1,
            CoupledSpace::AdjacentRoom => 2,
            CoupledSpace::Stairwell => 3,
            CoupledSpace::OpenPlan => 4,
        }
    }

    pub const fn from_index(idx: i32) -> Self {
        match idx {
            1 => CoupledSpace::SmallHall,
            2 => CoupledSpace::AdjacentRoom,
            3 => CoupledSpace::Stairwell,
            4 => CoupledSpace::OpenPlan,
            _ => CoupledSpace::FreeSpace,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            CoupledSpace::FreeSpace => "Free space",
            CoupledSpace::SmallHall => "Hallway",
            CoupledSpace::AdjacentRoom => "Room",
            CoupledSpace::Stairwell => "Stairwell",
            CoupledSpace::OpenPlan => "Open plan",
        }
    }

    pub const fn long_label(self) -> &'static str {
        match self {
            CoupledSpace::FreeSpace => "free space (no return)",
            CoupledSpace::SmallHall => "small hallway (~12 m³)",
            CoupledSpace::AdjacentRoom => "adjacent room (~45 m³)",
            CoupledSpace::Stairwell => "open stairwell (~35 m³, lively)",
            CoupledSpace::OpenPlan => "open-plan space (~100 m³)",
        }
    }

    /// Representative volume (m³) and mid-band RT60 (s) of the coupled adjacent space.
    pub const fn params(self) -> Option<(f64, f64)> {
        match self {
            CoupledSpace::FreeSpace => None,
            CoupledSpace::SmallHall => Some((12.0, 0.35)),
            CoupledSpace::AdjacentRoom => Some((45.0, 0.50)),
            CoupledSpace::Stairwell => Some((35.0, 0.85)),
            CoupledSpace::OpenPlan => Some((100.0, 0.65)),
        }
    }

    /// Effective coupled RT60 at frequency `f_hz`, gently rising below 125 Hz for hard volumes.
    pub fn rt60_at(self, f_hz: f64) -> Option<f64> {
        let (_, rt_mid) = self.params()?;
        let lf_boost = if f_hz.is_finite() && f_hz < 125.0 {
            let oct_below = (125.0 / f_hz.max(20.0)).log2().clamp(0.0, 2.5);
            match self {
                CoupledSpace::Stairwell => 1.0 + 0.22 * oct_below,
                CoupledSpace::SmallHall => 1.0 + 0.14 * oct_below,
                CoupledSpace::AdjacentRoom => 1.0 + 0.12 * oct_below,
                CoupledSpace::OpenPlan => 1.0 + 0.10 * oct_below,
                CoupledSpace::FreeSpace => 1.0,
            }
        } else {
            1.0
        };
        Some(rt_mid * lf_boost)
    }

    /// Fraction of energy passing through an opening of area `open_area_m2` that is absorbed by
    /// the coupled space rather than returning into the listening room (`0..=1`).
    pub fn transmission_loss_factor(self, open_area_m2: f64, f_hz: f64) -> f64 {
        let Some((vol, _)) = self.params() else { return 1.0 };
        let Some(rt2) = self.rt60_at(f_hz) else { return 1.0 };
        let s_open = open_area_m2.max(0.05);
        let a2 = 0.161 * vol / rt2.max(0.10);
        (a2 / (s_open + a2)).clamp(0.25, 1.0)
    }
}

/// Apply coupled-space return-energy scaling to an opening's low-frequency absorption above wall α.
///
/// Reconstructs the opening's total absorption coefficient `open_alpha = base_alpha + wall_alpha`
/// (with `wall_alpha` taken from [`crate::acoustics::WALLS`]), scales it by the Sabine coupled-room
/// energy-loss factor `α_eff = A₂ / (S_open + A₂)`, and subtracts `wall_alpha` again so excess
/// absorption is never overstated for large openings or small adjacent rooms.
pub fn effective_lf_alpha(o: &RoomObject, open_area_m2: f64, base_alpha: f64, f_hz: f64) -> f64 {
    let is_open_aperture = o.kind == ObjectKind::Opening || (o.kind == ObjectKind::Door && o.open);
    if !is_open_aperture || o.coupled.is_free_space() {
        return base_alpha;
    }
    let wall_alpha = crate::openings::band_alpha(&crate::acoustics::WALLS.alpha, f_hz);
    let open_alpha = (base_alpha + wall_alpha).clamp(0.0, 1.0);
    (open_alpha * o.coupled.transmission_loss_factor(open_area_m2, f_hz) - wall_alpha).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_matches_unmodified_open_window() {
        let free = CoupledSpace::FreeSpace;
        assert!((free.transmission_loss_factor(2.0, 60.0) - 1.0).abs() < 1e-12);
        assert!((free.transmission_loss_factor(8.0, 1000.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn smaller_and_wider_openings_return_more_energy() {
        let hall = CoupledSpace::SmallHall;
        let open_plan = CoupledSpace::OpenPlan;
        let small_door = hall.transmission_loss_factor(1.8, 125.0);
        let wide_arch = hall.transmission_loss_factor(5.0, 125.0);
        assert!(wide_arch < small_door, "wider opening into small hall returns more energy");
        assert!(
            open_plan.transmission_loss_factor(3.0, 125.0) > hall.transmission_loss_factor(3.0, 125.0),
            "larger open-plan space absorbs more outgoing sound than a small hallway"
        );
    }

    #[test]
    fn hard_stairwell_returns_more_low_bass_than_mids() {
        let st = CoupledSpace::Stairwell;
        let lf = st.transmission_loss_factor(2.2, 40.0);
        let mid = st.transmission_loss_factor(2.2, 500.0);
        assert!(lf < mid, "lively stairwell returns more LF energy ({lf:.3}) than mids ({mid:.3})");
    }

    #[test]
    fn closed_door_ignores_coupled_setting() {
        let mut d = RoomObject::new(ObjectKind::Door, 0.5, 0.05);
        d.coupled = CoupledSpace::SmallHall;
        d.open = false;
        assert!((effective_lf_alpha(&d, 1.8, 0.5, 80.0) - 0.5).abs() < 1e-12);
        d.open = true;
        assert!(effective_lf_alpha(&d, 1.8, 0.5, 80.0) < 0.5);
    }

    #[test]
    fn excess_absorption_subtracts_wall_alpha_after_coupled_balance() {
        let mut op = RoomObject::new(ObjectKind::Opening, 0.5, 0.05);
        op.coupled = CoupledSpace::SmallHall;
        let wall_a = crate::openings::band_alpha(&crate::acoustics::WALLS.alpha, 40.0);
        let base_a = 1.0 - wall_a;
        let area = 12.0;
        let tlf = CoupledSpace::SmallHall.transmission_loss_factor(area, 40.0);
        let expected = (tlf - wall_a).max(0.0);
        let got = effective_lf_alpha(&op, area, base_a, 40.0);
        assert!((got - expected).abs() < 1e-12, "got {got:.4}, expected {expected:.4}");
        assert!(got < base_a * tlf, "must not multiply excess alpha directly by coupled loss factor");
    }
}
