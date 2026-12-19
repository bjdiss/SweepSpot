//! The units the tests read and write lengths in. Metric or imperial is one switch for the whole
//! process ([`units::set_imperial`]) and the tests run side by side, so a test whose result
//! depends on it holds the units for as long as it runs: any number of metric tests at once.

use sph_core::units;
use std::sync::{PoisonError, RwLock, RwLockReadGuard};

static UNITS: RwLock<()> = RwLock::new(());

/// Metric lengths for as long as the returned value is kept. Take it once in a test.
pub(super) fn metric() -> RwLockReadGuard<'static, ()> {
    let held = UNITS.read().unwrap_or_else(PoisonError::into_inner);
    units::set_imperial(false);
    held
}
