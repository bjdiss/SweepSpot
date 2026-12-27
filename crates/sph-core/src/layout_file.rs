//! Shared `.sphroom` Room Planner layout file format and layout sanitization.
//!
//! Used by both the desktop app (`sph-app`) and the headless MCP server (`sph-mcp`) so room
//! layouts open, edit, validate, and save identically across GUI and automation.

use crate::planner::{Layout, DEFAULT_BASS_SHELF_DB, SET_ASIDE_MAX};
use crate::room::{Ceiling, Footprint, Point3, RoomDims};
use crate::seat_weights;
use crate::sub_config::clamp_crossover_hz;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_tmp_path(path: &Path) -> PathBuf {
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("layout");
    path.with_file_name(format!(".{stem}.{pid}.{seq}.tmp"))
}

/// File extension of exported room layouts.
pub const EXTENSION: &str = "sphroom";
/// Keeps the app's original format tag so files saved before the rename still open.
pub const FORMAT: &str = "speaker-position-helper/room-layout";
pub const VERSION: u32 = 1;

/// An exported room layout file (`.sphroom`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutFile {
    pub format: String,
    pub version: u32,
    pub layout: Layout,
}

impl LayoutFile {
    pub fn new(layout: Layout) -> Self {
        Self { format: FORMAT.to_string(), version: VERSION, layout }
    }

    /// Save atomically to `path`, creating parent directories when needed.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = unique_tmp_path(path);
        if let Err(e) = std::fs::write(&tmp, &json) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }

    /// Read an exported `.sphroom` layout or a `planner.json` file, returning a sanitized [`Layout`].
    pub fn load(path: &Path) -> Result<Layout, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        Self::parse(&raw)
    }

    /// Parse a `.sphroom`, `planner.json` (wrapping `{"layout": ...}`), or bare `Layout` JSON string.
    pub fn parse(raw: &str) -> Result<Layout, String> {
        let trimmed = raw.trim_start_matches('\u{FEFF}');
        let value: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| format!("not a layout file ({e})"))?;
        let layout_value = match value.get("layout") {
            Some(v) => v.clone(),
            None if value.get("room").is_some() => value,
            None => return Err("no room layout in file".to_string()),
        };
        let mut layout: Layout = serde_json::from_value(layout_value).map_err(|e| format!("damaged layout ({e})"))?;
        sanitize_layout(&mut layout);
        Ok(layout)
    }
}

/// Default living room dimensions used as a fallback if a loaded room is non-finite or invalid.
pub fn fallback_room_dims() -> RoomDims {
    RoomDims::new(4.5, 6.0, 2.6)
}

/// Sanitize a [`Layout`] loaded from disk or external input so every dimension, coordinate,
/// weight, crossover, and calibration value lies inside safe finite ranges.
pub fn sanitize_layout(layout: &mut Layout) {
    if !layout.room.is_valid() {
        layout.room = fallback_room_dims();
    }
    if !layout.room.is_polygon() {
        layout.room.width = layout.room.width.clamp(1.5, 15.0);
        layout.room.length = layout.room.length.clamp(1.5, 15.0);
    } else if layout.room.width > 15.0 || layout.room.length > 15.0 {
        let scale = (15.0 / layout.room.width).min(15.0 / layout.room.length);
        if let Footprint::Polygon(mut poly) = layout.room.footprint {
            let n = poly.len();
            for p in &mut poly.verts[..n] {
                p[0] *= scale;
                p[1] *= scale;
            }
            if let Some((mut norm, _, _, w, l)) = poly.normalized_with_shift() {
                let target_w = w.clamp(1.5, 15.0);
                let target_l = l.clamp(1.5, 15.0);
                if (target_w - w).abs() > 1e-6 || (target_l - l).abs() > 1e-6 {
                    let sx = target_w / w;
                    let sy = target_l / l;
                    let nn = norm.len();
                    for p in &mut norm.verts[..nn] {
                        p[0] *= sx;
                        p[1] *= sy;
                    }
                }
                layout.room.footprint = Footprint::Polygon(norm);
                layout.room.width = target_w;
                layout.room.length = target_l;
            } else {
                layout.room = fallback_room_dims();
            }
        }
    }
    let orig = layout.room;
    let keep = |r: RoomDims| r.with_shape_from(orig).normalized();
    match layout.room.ceiling {
        Ceiling::Flat => {
            layout.room.height = layout.room.height.clamp(1.5, 40.0);
            layout.room = layout.room.normalized();
        }
        Ceiling::Slanted { high_wall, high_height } => {
            layout.room = keep(RoomDims::slanted(
                layout.room.width,
                layout.room.length,
                layout.room.height.clamp(0.5, 40.0),
                high_height.clamp(1.5, 40.0),
                high_wall,
            ));
        }
        Ceiling::Gable { ridge, peak_height } => {
            layout.room = keep(RoomDims::gable(
                layout.room.width,
                layout.room.length,
                layout.room.height.clamp(0.5, 40.0),
                peak_height.clamp(1.5, 40.0),
                ridge,
            ));
        }
        Ceiling::DoubleGable { flat_height, slope_run } => {
            let max_run = 0.5 * layout.room.width.min(layout.room.length);
            layout.room = keep(RoomDims::double_gable(
                layout.room.width,
                layout.room.length,
                layout.room.height.clamp(0.5, 40.0),
                flat_height.clamp(1.5, 40.0),
                slope_run.clamp(0.05, max_run),
            ));
        }
    }
    if !layout.room.is_valid() {
        layout.room = fallback_room_dims();
    }
    if !layout.seat.x.is_finite() || !layout.seat.y.is_finite() || !layout.seat.z.is_finite() {
        layout.seat = Point3::new(layout.room.width * 0.5, layout.room.length * 0.62, 1.1);
    }
    layout.speakers.retain(|sp| sp.pos.x.is_finite() && sp.pos.y.is_finite() && sp.pos.z.is_finite());
    for sp in &mut layout.speakers {
        sp.sub_tune = sp.sub_tune.clamped();
    }
    layout
        .set_aside
        .retain(|s| s.speaker.pos.x.is_finite() && s.speaker.pos.y.is_finite() && s.speaker.pos.z.is_finite());
    layout.set_aside.truncate(SET_ASIDE_MAX);
    for s in &mut layout.set_aside {
        s.speaker.sub_tune = s.speaker.sub_tune.clamped();
    }
    layout.rt60_s = if layout.rt60_s.is_finite() { layout.rt60_s.clamp(0.05, 5.0) } else { 0.4 };
    layout.crossover_hz = clamp_crossover_hz(layout.crossover_hz);
    layout.area = layout.area.min(2);
    layout.prune_unused_names();
    layout.clamp_into_room();
    for w in &mut layout.seat_weights {
        if !w.is_finite() || *w < 0.0 {
            *w = 0.0;
        }
    }
    if layout.seat_weights.iter().all(|&w| w <= 1e-9) {
        layout.seat_weights = seat_weights::DEFAULT_SEAT_WEIGHTS;
    }
    layout.bass_shelf_db =
        if layout.bass_shelf_db.is_finite() { layout.bass_shelf_db.clamp(0.0, 10.0) } else { DEFAULT_BASS_SHELF_DB };
    layout.rating_limits = layout.rating_limits.sanitized();
    layout.calibration = layout.calibration.take().map(|c| c.sanitized());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::LayoutPreset;

    #[test]
    fn round_trip_and_sanitize() {
        let layout = Layout::preset(RoomDims::new(3.8, 4.3, 2.3), LayoutPreset::StereoSub);
        let dir = std::env::temp_dir().join(format!("sph-core-layout-test-{}", std::process::id()));
        let path = dir.join(format!("room.{EXTENSION}"));
        LayoutFile::new(layout.clone()).save(&path).unwrap();
        let loaded = LayoutFile::load(&path).unwrap();
        assert_eq!(loaded.room.width, 3.8);
        assert_eq!(loaded.room.length, 4.3);
        assert_eq!(loaded.speakers.len(), layout.speakers.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sanitize_large_polygon_preserves_scaled_aspect_ratio() {
        let poly = crate::room::RoomPolygon::from_slice(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]]).unwrap();
        let mut room = RoomDims::new(20.0, 10.0, 3.0);
        room.footprint = Footprint::Polygon(poly);
        let mut layout = Layout::preset(room, LayoutPreset::Stereo);
        sanitize_layout(&mut layout);
        assert!((layout.room.width - 15.0).abs() < 1e-6, "width={}", layout.room.width);
        assert!((layout.room.length - 7.5).abs() < 1e-6, "length={}", layout.room.length);
        if let Footprint::Polygon(norm) = layout.room.footprint {
            let (x0, y0, x1, y1) = norm.bounding_box();
            assert!(((x1 - x0) - 15.0).abs() < 1e-6);
            assert!(((y1 - y0) - 7.5).abs() < 1e-6);
        } else {
            panic!("expected polygon footprint");
        }
    }

    #[test]
    fn unique_tmp_paths_do_not_collide() {
        let target = Path::new("/tmp/room.sphroom");
        let a = unique_tmp_path(target);
        let b = unique_tmp_path(target);
        assert_ne!(a, b);
        assert!(a.to_string_lossy().ends_with(".tmp"));
        assert!(b.to_string_lossy().ends_with(".tmp"));
    }
}
