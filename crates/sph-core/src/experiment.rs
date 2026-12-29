//! Experiment tracking, room-revision linking, change diffs, and bass-mode coaching helpers.
//!
//! Kept in `sph-core` so desktop (`sph-app`), headless MCP (`sph-mcp`), and `.sphs` session files
//! share the exact same backward-compatible data structures and pure logic.

use crate::planner::{Layout, ObjectKind};
use crate::units;
use serde::{Deserialize, Serialize};

/// Quick-pick structured change tags offered before and after each measurement.
pub const CANONICAL_CHANGE_TAGS: [&str; 6] =
    ["Speakers", "Seat", "Furniture", "Treatment", "System / AVR", "Software / EQ"];

/// Max length for a user-supplied position title.
pub const MAX_POSITION_NAME_LEN: usize = 64;

/// Link between a measured position and the Room Planner snapshot active when it was captured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomRevisionRef {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub snapshot_name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub modified: bool,
    pub summary: String,
    /// FNV-1a fingerprint keying into `SessionFile::room_revisions`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_hash: Option<String>,
}

/// Optional experiment provenance attached to a measured [`crate::session_file::PositionData`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExperimentMeta {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub change_tags: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system_settings: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub software_settings: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_revision: Option<RoomRevisionRef>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned_baseline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub imported_ref: bool,
}

impl ExperimentMeta {
    /// True when no experiment metadata has been set (omits the JSON key for legacy compactness).
    pub fn is_empty(&self) -> bool {
        self.change_tags.is_empty()
            && self.system_settings.trim().is_empty()
            && self.software_settings.trim().is_empty()
            && self.room_revision.is_none()
            && !self.pinned_baseline
            && !self.imported_ref
    }

    /// Toggle `tag` cleanly (case-insensitive deduplication).
    pub fn toggle_tag(&mut self, tag: &str) {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(pos) = self.change_tags.iter().position(|t| t.eq_ignore_ascii_case(trimmed)) {
            self.change_tags.remove(pos);
        } else {
            self.change_tags.push(trimmed.to_string());
        }
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.change_tags.iter().any(|t| t.eq_ignore_ascii_case(tag.trim()))
    }
}

/// Deterministic 64-bit FNV-1a fingerprint as 16 lowercase hex chars.
pub fn layout_fingerprint(layout_json: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in layout_json.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Sanitize a renamed position title, clamping length and rejecting blanks.
pub fn sanitize_position_name(raw: &str) -> Option<String> {
    let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return None;
    }
    let truncated: String = clean.chars().take(MAX_POSITION_NAME_LEN).collect();
    Some(truncated.trim().to_string())
}

/// Default title for a newly measured position. Preserves `"Position N"` when no named Room
/// Planner snapshot is active so legacy workflows and tests remain unchanged.
pub fn default_position_name(num: u32, rev: Option<&RoomRevisionRef>) -> String {
    let base = format!("Position {num}");
    let Some(r) = rev else { return base };
    let name = r.snapshot_name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("Default room") || name.eq_ignore_ascii_case("Unsaved room") {
        return base;
    }
    let full = format!("{base} · {name}");
    if full.chars().count() <= 42 {
        full
    } else {
        let mut s: String = full.chars().take(41).collect();
        s.push('…');
        s
    }
}

/// Compact display label for a room revision badge (`"Rev 2*"` when modified).
pub fn revision_badge(rev: &RoomRevisionRef) -> String {
    let name = rev.snapshot_name.trim();
    if name.is_empty() {
        return String::new();
    }
    let short: String = if name.chars().count() <= 20 {
        name.to_string()
    } else {
        let mut s: String = name.chars().take(19).collect();
        s.push('…');
        s
    };
    if rev.modified {
        format!("{short}*")
    } else {
        short
    }
}

/// Case-insensitive filter across position title, note, room revision, settings, and change tags.
pub fn filter_matches(
    name: &str,
    note: &str,
    meta: &ExperimentMeta,
    query: &str,
    rev_filter: &str,
    tag_filter: &str,
) -> bool {
    if !rev_filter.is_empty() {
        let cur_rev = meta.room_revision.as_ref().map(|r| r.snapshot_name.as_str()).unwrap_or("");
        if !cur_rev.eq_ignore_ascii_case(rev_filter) {
            return false;
        }
    }
    if !tag_filter.is_empty() && !meta.has_tag(tag_filter) {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let rev_name = meta.room_revision.as_ref().map(|r| r.snapshot_name.as_str()).unwrap_or("");
    name.to_ascii_lowercase().contains(&q)
        || note.to_ascii_lowercase().contains(&q)
        || rev_name.to_ascii_lowercase().contains(&q)
        || meta.system_settings.to_ascii_lowercase().contains(&q)
        || meta.software_settings.to_ascii_lowercase().contains(&q)
        || meta.change_tags.iter().any(|t| t.to_ascii_lowercase().contains(&q))
}

/// Build human-readable diff lines comparing `cur` against `prev` (revision, furniture/speakers/
/// seat changes from frozen layouts, system/software settings, and change tags).
pub fn diff_experiments(
    cur: &ExperimentMeta,
    prev: &ExperimentMeta,
    cur_layout: Option<&Layout>,
    prev_layout: Option<&Layout>,
) -> Vec<String> {
    let mut lines = Vec::new();
    let cur_rev = cur.room_revision.as_ref().map(|r| r.snapshot_name.trim()).unwrap_or("");
    let prev_rev = prev.room_revision.as_ref().map(|r| r.snapshot_name.trim()).unwrap_or("");
    if !cur_rev.is_empty() && !prev_rev.is_empty() && cur_rev != prev_rev {
        lines.push(format!("Room: \"{prev_rev}\" → \"{cur_rev}\""));
    } else if !cur_rev.is_empty() && prev_rev.is_empty() {
        lines.push(format!("Room: \"{cur_rev}\""));
    } else if cur.room_revision.as_ref().is_some_and(|r| r.modified)
        && prev.room_revision.as_ref().is_some_and(|r| !r.modified)
    {
        lines.push(format!("Room: \"{cur_rev}\" (modified since saved)"));
    }

    if let (Some(cl), Some(pl)) = (cur_layout, prev_layout) {
        lines.extend(diff_layouts_concise(cl, pl));
    }

    let cur_sys = cur.system_settings.trim();
    let prev_sys = prev.system_settings.trim();
    if cur_sys != prev_sys && !(cur_sys.is_empty() && prev_sys.is_empty()) {
        let from = if prev_sys.is_empty() { "unset" } else { prev_sys };
        let to = if cur_sys.is_empty() { "unset" } else { cur_sys };
        lines.push(format!("System: {from} → {to}"));
    }

    let cur_sw = cur.software_settings.trim();
    let prev_sw = prev.software_settings.trim();
    if cur_sw != prev_sw && !(cur_sw.is_empty() && prev_sw.is_empty()) {
        let from = if prev_sw.is_empty() { "unset" } else { prev_sw };
        let to = if cur_sw.is_empty() { "unset" } else { cur_sw };
        lines.push(format!("Software: {from} → {to}"));
    }

    if !cur.change_tags.is_empty() {
        lines.push(format!("Tagged: {}", cur.change_tags.join(", ")));
    }
    lines
}

fn object_label(kind: ObjectKind) -> &'static str {
    kind.name()
}

fn diff_layouts_concise(cur: &Layout, prev: &Layout) -> Vec<String> {
    const MOVE_TOL_M: f64 = 0.04;
    let mut out = Vec::new();
    let seat_d = (cur.seat.x - prev.seat.x).hypot(cur.seat.y - prev.seat.y);
    if seat_d >= MOVE_TOL_M {
        out.push(format!("Seat moved {}", units::short(seat_d)));
    }

    let mut used = vec![false; prev.objects.len()];
    for o in cur.objects.iter().filter(|o| !o.disabled) {
        let mut best: Option<(usize, f64)> = None;
        for (j, po) in prev.objects.iter().enumerate() {
            if used[j] || po.disabled || po.kind != o.kind {
                continue;
            }
            let d = (o.x - po.x).hypot(o.y - po.y);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((j, d));
            }
        }
        match best {
            Some((j, d)) => {
                used[j] = true;
                let rot_changed =
                    (o.angle_deg - prev.objects[j].angle_deg).abs() >= 5.0 || o.facing != prev.objects[j].facing;
                if d >= MOVE_TOL_M {
                    out.push(format!("{} moved {}", object_label(o.kind), units::short(d)));
                } else if rot_changed {
                    out.push(format!("{} rotated", object_label(o.kind)));
                }
            }
            None => out.push(format!("Added {}", object_label(o.kind))),
        }
        if out.len() >= 4 {
            return out;
        }
    }
    for (j, po) in prev.objects.iter().enumerate() {
        if !used[j] && !po.disabled {
            out.push(format!("Removed {}", object_label(po.kind)));
            if out.len() >= 4 {
                break;
            }
        }
    }
    out
}

/// Actionable low-frequency peak or cancellation null extracted from a measured bass curve.
#[derive(Clone, Debug, PartialEq)]
pub struct BassProblem {
    pub freq_hz: f64,
    pub delta_db: f64,
    /// `true` for a deep cancellation null (placement only); `false` for a modal peak (EQ-friendly).
    pub is_null: bool,
    pub label: String,
    pub advice: String,
}

/// Identify up to 4 prominent bass peaks (`>= +4.5 dB`, EQ-friendly) and dips (`<= -5.5 dB`,
/// placement-only) in `25..=220 Hz`, separated by at least 1/4 octave.
pub fn extract_bass_problems(freqs_hz: &[f64], mag_db: &[f64], target_db: &[f64]) -> Vec<BassProblem> {
    let n = freqs_hz.len().min(mag_db.len()).min(target_db.len());
    if n < 5 {
        return Vec::new();
    }
    let mut cands: Vec<(f64, f64, bool)> = Vec::new();
    for i in 1..(n - 1) {
        let f = freqs_hz[i];
        if !(25.0..=220.0).contains(&f) {
            continue;
        }
        let d = mag_db[i] - target_db[i];
        let dl = mag_db[i - 1] - target_db[i - 1];
        let dr = mag_db[i + 1] - target_db[i + 1];
        if !d.is_finite() || !dl.is_finite() || !dr.is_finite() {
            continue;
        }
        if d <= -5.5 && d <= dl && d <= dr {
            cands.push((f, d, true));
        } else if d >= 4.5 && d >= dl && d >= dr {
            cands.push((f, d, false));
        }
    }
    // Prioritise deep cancellation nulls slightly because placement is the only real cure.
    cands.sort_by(|a, b| {
        let sa = a.1.abs() + if a.2 { 1.5 } else { 0.0 };
        let sb = b.1.abs() + if b.2 { 1.5 } else { 0.0 };
        sb.total_cmp(&sa)
    });
    let mut picked: Vec<BassProblem> = Vec::new();
    for (f, d, is_null) in cands {
        if picked.iter().any(|p| (f / p.freq_hz).log2().abs() < 0.25) {
            continue;
        }
        let (label, advice) = if is_null {
            (
                format!("{f:.0} Hz {d:+.0} dB · Move"),
                format!(
                    "Cancellation null at {f:.0} Hz ({d:+.1} dB vs target). EQ cannot fill a null cleanly — click to inspect the standing wave and shift your seat or speaker."
                ),
            )
        } else {
            (
                format!("{f:.0} Hz {d:+.0} dB · EQ"),
                format!(
                    "Modal peak at {f:.0} Hz ({d:+.1} dB vs target). EQ can trim this peak easily — click to see which room mode excites it."
                ),
            )
        };
        picked.push(BassProblem { freq_hz: f, delta_db: d, is_null, label, advice });
        if picked.len() >= 4 {
            break;
        }
    }
    picked.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_deterministic_hex() {
        let a = layout_fingerprint("{\"a\":1}");
        let b = layout_fingerprint("{\"a\":1}");
        let c = layout_fingerprint("{\"a\":2}");
        assert_eq!(a.len(), 16);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn default_name_preserves_legacy_when_unnamed() {
        assert_eq!(default_position_name(1, None), "Position 1");
        let def = RoomRevisionRef { snapshot_name: "Default room".into(), ..Default::default() };
        assert_eq!(default_position_name(2, Some(&def)), "Position 2");
        let named = RoomRevisionRef { snapshot_name: "Sofa rotated".into(), ..Default::default() };
        assert_eq!(default_position_name(3, Some(&named)), "Position 3 · Sofa rotated");
    }

    #[test]
    fn filter_and_tag_toggle_work() {
        let mut meta = ExperimentMeta::default();
        meta.toggle_tag("Furniture");
        meta.toggle_tag("furniture");
        assert!(meta.change_tags.is_empty());
        meta.toggle_tag("Furniture");
        meta.system_settings = "Audyssey Flat".into();
        meta.room_revision = Some(RoomRevisionRef { snapshot_name: "Rev 2".into(), ..Default::default() });
        assert!(filter_matches("Pos 4", "moved sofa", &meta, "audyssey", "Rev 2", "Furniture"));
        assert!(!filter_matches("Pos 4", "moved sofa", &meta, "audyssey", "Rev 1", "Furniture"));
        assert!(!filter_matches("Pos 4", "moved sofa", &meta, "direct", "", ""));
    }

    #[test]
    fn diff_experiments_reports_revision_and_settings() {
        let prev = ExperimentMeta {
            system_settings: "Direct".into(),
            software_settings: "Flat".into(),
            room_revision: Some(RoomRevisionRef { snapshot_name: "Rev 1".into(), ..Default::default() }),
            ..Default::default()
        };
        let mut cur = ExperimentMeta {
            system_settings: "Pure Direct".into(),
            software_settings: "PEQ v2".into(),
            room_revision: Some(RoomRevisionRef { snapshot_name: "Rev 2".into(), ..Default::default() }),
            ..Default::default()
        };
        cur.toggle_tag("System / AVR");
        let lines = diff_experiments(&cur, &prev, None, None);
        assert!(lines.iter().any(|l| l.contains("Rev 1") && l.contains("Rev 2")));
        assert!(lines.iter().any(|l| l.contains("Direct → Pure Direct")));
        assert!(lines.iter().any(|l| l.contains("Flat → PEQ v2")));
        assert!(lines.iter().any(|l| l.contains("System / AVR")));
    }

    #[test]
    fn extract_bass_problems_classifies_peaks_and_nulls() {
        let freqs: Vec<f64> = (0..100).map(|i| 25.0 * (220.0 / 25.0_f64).powf(i as f64 / 99.0)).collect();
        let target = vec![0.0; freqs.len()];
        let mut mag = vec![0.0; freqs.len()];
        // Inject a peak near index 25 and a deep null near index 55.
        mag[25] = 8.0;
        mag[55] = -12.0;
        let probs = extract_bass_problems(&freqs, &mag, &target);
        assert_eq!(probs.len(), 2);
        assert!(!probs[0].is_null);
        assert!(probs[0].label.contains("EQ"));
        assert!(probs[1].is_null);
        assert!(probs[1].label.contains("Move"));
    }
}
