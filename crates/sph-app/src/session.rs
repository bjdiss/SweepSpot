//! App-level autosave helpers for SweepSpot sessions (`.sphs`).
//!
//! The core session file types, parser, and atomic writer live in [`sph_core::session_file`]
//! so both `sph-app` and `sph-mcp` share the exact same `.sphs` format.

#[cfg(test)]
pub use sph_core::session_file::parse;
pub use sph_core::session_file::{load, save, PositionData, Provenance, SessionFile, TakeData, TakeKind, EXTENSION};
use std::path::PathBuf;

/// Where the autosave lives. `--demo` runs keep theirs apart, so trying the demo never
/// touches a real session.
pub fn autosave_path(demo: bool) -> Option<PathBuf> {
    let name = if demo { "autosave-demo" } else { "autosave" };
    crate::storage::file(&format!("{name}.{EXTENSION}"))
}

/// Move the autosave aside (when the user starts a new session) so it can still be recovered.
pub fn archive_autosave(demo: bool) {
    if let Some(p) = autosave_path(demo) {
        if p.exists() {
            let _ = std::fs::rename(&p, p.with_extension(format!("previous.{EXTENSION}")));
        }
    }
}
