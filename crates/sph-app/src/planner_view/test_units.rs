//! The units the tests read and write lengths in. Metric or imperial is one switch for the whole
//! process ([`units::set_imperial`]) and the tests run side by side, so a test whose result
//! depends on it holds the units for as long as it runs: any number of metric tests at once, an
//! imperial test only by itself.

use sph_core::units;
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

static UNITS: RwLock<()> = RwLock::new(());

/// Metric lengths for as long as the returned value is kept. Take it once in a test.
pub(super) fn metric() -> RwLockReadGuard<'static, ()> {
    let held = UNITS.read().unwrap_or_else(PoisonError::into_inner);
    units::set_imperial(false);
    held
}

/// Feet and inches until this is dropped; metric again after that.
#[must_use]
pub(super) struct Imperial {
    _held: RwLockWriteGuard<'static, ()>,
}

impl Drop for Imperial {
    fn drop(&mut self) {
        // Before the lock is given back (the field is dropped after this).
        units::set_imperial(false);
    }
}

/// Feet and inches for as long as the returned value is kept, with no other test that reads
/// lengths running beside it. Take it once in a test.
pub(super) fn imperial() -> Imperial {
    let held = UNITS.write().unwrap_or_else(PoisonError::into_inner);
    units::set_imperial(true);
    Imperial { _held: held }
}
