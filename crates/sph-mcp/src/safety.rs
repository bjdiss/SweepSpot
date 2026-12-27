//! Acoustic safety guardrails, RAII media pause/resume, and strict JSON numeric sanitization.

use serde_json::{Map, Value};
use sph_audio::is_demo_id;
use sph_audio::media::{self, PausedMedia};

/// Safe default sweep playback level, dBFS.
pub const DEFAULT_SWEEP_LEVEL_DBFS: f64 = -18.0;
/// Soft ceiling enforced unless the caller explicitly passes `force_loud: true`.
pub const SOFT_MAX_SWEEP_LEVEL_DBFS: f64 = -6.0;
/// Absolute ceiling never exceeded under any circumstance.
pub const HARD_MAX_SWEEP_LEVEL_DBFS: f64 = -1.0;
/// Minimum allowed sweep level.
pub const MIN_SWEEP_LEVEL_DBFS: f64 = -60.0;

/// Safe default audition level, dBFS.
pub const DEFAULT_AUDITION_LEVEL_DBFS: f32 = -24.0;
/// Maximum allowed audition level, dBFS.
pub const MAX_AUDITION_LEVEL_DBFS: f32 = -12.0;

/// Validate playback level for sweeps against acoustic safety limits.
pub fn validate_sweep_level(level_dbfs: f64, force_loud: bool) -> Result<f64, String> {
    if !level_dbfs.is_finite() {
        return Err("level_dbfs must be a finite number".into());
    }
    if level_dbfs < MIN_SWEEP_LEVEL_DBFS {
        return Err(format!("level_dbfs ({level_dbfs:.1}) is below minimum ({MIN_SWEEP_LEVEL_DBFS:.0} dBFS)"));
    }
    if level_dbfs > HARD_MAX_SWEEP_LEVEL_DBFS {
        return Err(format!(
            "level_dbfs ({level_dbfs:.1}) exceeds absolute safety ceiling ({HARD_MAX_SWEEP_LEVEL_DBFS:.0} dBFS)"
        ));
    }
    if level_dbfs > SOFT_MAX_SWEEP_LEVEL_DBFS && !force_loud {
        return Err(format!(
            "level_dbfs ({level_dbfs:.1}) exceeds safety cap ({SOFT_MAX_SWEEP_LEVEL_DBFS:.0} dBFS); pass force_loud=true only if you have verified playback gain"
        ));
    }
    Ok(level_dbfs)
}

/// Validate playback level for real-time EQ auditioning.
pub fn validate_audition_level(level_dbfs: f32) -> Result<f32, String> {
    if !level_dbfs.is_finite() {
        return Err("level_dbfs must be a finite number".into());
    }
    if level_dbfs < -60.0 || level_dbfs > MAX_AUDITION_LEVEL_DBFS {
        return Err(format!(
            "audition level_dbfs ({level_dbfs:.1}) must be between -60.0 and {MAX_AUDITION_LEVEL_DBFS:.1} dBFS"
        ));
    }
    Ok(level_dbfs)
}

/// Reject live physical audio devices when the server was launched with `--demo-only`.
pub fn check_live_audio_allowed(
    demo_only: bool,
    input_id: Option<&str>,
    output_id: Option<&str>,
) -> Result<(), String> {
    if !demo_only {
        return Ok(());
    }
    if let Some(id) = input_id {
        if !is_demo_id(id) {
            return Err(format!("server is running in --demo-only mode; live input device '{id}' is blocked"));
        }
    }
    if let Some(id) = output_id {
        if !is_demo_id(id) {
            return Err(format!("server is running in --demo-only mode; live output device '{id}' is blocked"));
        }
    }
    Ok(())
}

/// RAII guard that pauses active media players and guarantees resumption on drop (including panics).
pub struct MediaPauseGuard {
    paused: Option<PausedMedia>,
    paused_names: Vec<String>,
}

impl MediaPauseGuard {
    pub fn engage(should_pause: bool, is_demo: bool) -> Self {
        if !should_pause || is_demo || !media::supported() {
            return Self { paused: None, paused_names: Vec::new() };
        }
        let p = media::pause_others();
        let names = p.names();
        Self { paused: Some(p), paused_names: names }
    }

    pub fn paused_names(&self) -> &[String] {
        &self.paused_names
    }

    pub fn resume_now(mut self) -> Vec<String> {
        self.paused.take().map(PausedMedia::resume).unwrap_or_default()
    }
}

impl Drop for MediaPauseGuard {
    fn drop(&mut self) {
        if let Some(p) = self.paused.take() {
            let _ = p.resume();
        }
    }
}

/// Recursively round floats cleanly and guarantee no NaN/Infinity values exist in JSON output.
pub fn round_f64(v: f64, decimals: i32) -> Option<f64> {
    if !v.is_finite() {
        return None;
    }
    let scale = 10f64.powi(decimals);
    let r = (v * scale).round() / scale;
    Some(if r == 0.0 { 0.0 } else { r })
}

/// Convert a JSON value containing any non-finite numbers into clean RFC 8259 JSON.
pub fn sanitize_value(v: Value) -> Value {
    match v {
        Value::Array(arr) => Value::Array(arr.into_iter().map(sanitize_value).collect()),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, val) in map {
                out.insert(k, sanitize_value(val));
            }
            Value::Object(out)
        }
        other => other,
    }
}
