//! What covers the whole floor of the room ([`Layout::floor_covering`]): the bare hard floor, or
//! a wall-to-wall carpet.
//!
//! A carpet changes the floor's absorption above the bass: reverberation, clarity, the
//! absorption list and the floor's first reflection follow. The bass model does not use it. A
//! [`crate::planner::ObjectKind::Rug`] still lies on top of the covering.

use crate::acoustics::{Bands, Material, FLOOR, NB, RUG};
use crate::planner::Layout;
use serde::{Deserialize, Serialize};

/// What covers the floor, wall to wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FloorCovering {
    /// Wood, laminate or tiles.
    #[default]
    Hard,
    /// Thin carpet, glued down.
    ThinCarpet,
    /// Carpet, no underlay.
    Carpet,
    /// Pile carpet on underlay.
    CarpetOnUnderlay,
}

/// Absorption of each carpet per octave band, in the order of [`FloorCovering::ALL`] after
/// `Hard`: typical published random-incidence values for these constructions.
const CARPET_ALPHA: [Bands; 3] = [
    // Thin carpet, glued down.
    [0.02, 0.04, 0.08, 0.20, 0.35, 0.40],
    // Carpet, no underlay.
    [0.09, 0.08, 0.21, 0.26, 0.27, 0.37],
    // Pile carpet on underlay.
    [0.08, 0.08, 0.30, 0.60, 0.75, 0.80],
];

/// The larger of `a` and `b` in each band.
const fn at_least(a: Bands, b: Bands) -> Bands {
    let mut out = a;
    let mut i = 0;
    while i < NB {
        if b[i] > out[i] {
            out[i] = b[i];
        }
        i += 1;
    }
    out
}

/// A carpet on the hard floor: in no band does it absorb less than the bare floor under it. It
/// scatters as a rug does.
const fn carpet(name: &'static str, alpha: Bands) -> Material {
    Material { name, alpha: at_least(FLOOR.alpha, alpha), scattering: RUG.scattering }
}

/// Thin carpet, glued down.
pub const THIN_CARPET: Material = carpet("Thin carpet", CARPET_ALPHA[0]);
/// Carpet, no underlay.
pub const CARPET: Material = carpet("Carpet", CARPET_ALPHA[1]);
/// Pile carpet on underlay.
pub const CARPET_ON_UNDERLAY: Material = carpet("Carpet on underlay", CARPET_ALPHA[2]);

impl FloorCovering {
    pub const ALL: [FloorCovering; 4] =
        [FloorCovering::Hard, FloorCovering::ThinCarpet, FloorCovering::Carpet, FloorCovering::CarpetOnUnderlay];

    pub fn index(self) -> i32 {
        match self {
            FloorCovering::Hard => 0,
            FloorCovering::ThinCarpet => 1,
            FloorCovering::Carpet => 2,
            FloorCovering::CarpetOnUnderlay => 3,
        }
    }

    /// The bare hard floor (the default, not written to a saved layout).
    pub fn is_hard(&self) -> bool {
        *self == FloorCovering::Hard
    }

    /// Its name in a chooser.
    pub const fn name(self) -> &'static str {
        match self {
            FloorCovering::Hard => "Hard floor",
            FloorCovering::ThinCarpet => "Thin carpet",
            FloorCovering::Carpet => "Carpet",
            FloorCovering::CarpetOnUnderlay => "Carpet on underlay",
        }
    }

    /// What it is, in a few words.
    pub const fn description(self) -> &'static str {
        match self {
            FloorCovering::Hard => "Wood, laminate or tiles",
            FloorCovering::ThinCarpet => "Thin carpet, glued down",
            FloorCovering::Carpet => "Carpet, no underlay",
            FloorCovering::CarpetOnUnderlay => "Pile carpet on underlay",
        }
    }

    /// The material of the floor with this covering. Its name is that of its row in the
    /// absorption list: "Floor" for the hard floor, else the covering's name.
    pub const fn material(self) -> &'static Material {
        match self {
            FloorCovering::Hard => &FLOOR,
            FloorCovering::ThinCarpet => &THIN_CARPET,
            FloorCovering::Carpet => &CARPET,
            FloorCovering::CarpetOnUnderlay => &CARPET_ON_UNDERLAY,
        }
    }

    /// The material of a rug lying on this covering: in no band does it absorb less than the
    /// covering under it. On the hard floor it is [`RUG`].
    pub const fn rug_material(self) -> Material {
        Material { alpha: at_least(RUG.alpha, self.material().alpha), ..RUG }
    }

    /// Whether the covering treats a floor first reflection the way a rug under it does: over
    /// the mids and treble (500 Hz to 4 kHz) it absorbs on average at least as much as a rug
    /// ([`RUG`]). Decided from the values the simulation uses for the reflection, so the two
    /// agree. Of the coverings here only carpet on underlay does: thin carpet and carpet with
    /// no underlay absorb about half as much as a rug there.
    pub const fn treats_floor_reflection(self) -> bool {
        mid_treble_mean(self.material().alpha) >= mid_treble_mean(RUG.alpha)
    }
}

/// Mean absorption over the bands from 500 Hz up (the mids and treble).
const fn mid_treble_mean(alpha: Bands) -> f64 {
    let (mut sum, mut i) = (0.0, MID_TREBLE_FROM);
    while i < NB {
        sum += alpha[i];
        i += 1;
    }
    sum / (NB - MID_TREBLE_FROM) as f64
}

/// The first band of the mids and treble: 500 Hz.
const MID_TREBLE_FROM: usize = 2;

impl Layout {
    /// Change what covers the floor. Returns whether that changed anything.
    pub fn set_floor_covering(&mut self, covering: FloorCovering) -> bool {
        let changed = self.floor_covering != covering;
        self.floor_covering = covering;
        changed
    }
}

#[cfg(test)]
#[path = "floor_covering_tests.rs"]
mod tests;
