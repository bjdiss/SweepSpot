//! Privacy anonymizer for [`DebugSnapshot`].
//!
//! Strips all personal or identifying data so exported debug snapshots can be posted publicly
//! (GitHub issues, forums, Discord, Reddit) without leaking:
//! - Filesystem paths (OS username, home directory, folder structure, session/calibration filenames)
//! - Audio device IDs and names (OS GUIDs, Bluetooth/AirPlay personal device names, hostnames,
//!   hardware serials, and history of previously connected devices in `settings`)
//! - Microphone calibration serial numbers, filenames, and per-unit curve fingerprints
//! - User-typed position names, notes, per-speaker notes, pending notes, and unparsed text fields
//! - Exact wall-clock Unix timestamps
//!
//! All acoustic metrics, curves, room geometry, settings, and cross-references (same device across
//! takes, same calibration across takes, same position across Measure / Bass / EQ / Comparison)
//! remain intact via deterministic per-snapshot pseudonyms (`input-1`, `output-1`, `cal-1`,
//! `Position 1`, …). Built-in demo device IDs/names (`demo:*`) are preserved as non-identifying.

use super::schema::{AudioSetupSnapshot, DebugSnapshot};
use crate::session::{Provenance, SessionFile};
use crate::settings::Settings;
use sph_audio::is_demo_id;
use std::collections::{BTreeMap, HashMap};

/// Anonymize `snap` in place so it contains no personal, identifying, or machine-local data.
pub fn anonymize_snapshot(snap: &mut DebugSnapshot) {
    let mut ctx = Anonymizer::default();

    snap.anonymized = true;
    snap.exported_unix = 0;
    snap.data_folder = None;

    // 1. Register active devices first so they receive the cleanest indices (`input-1`, `output-1`).
    ctx.register_audio_setup_devices(&snap.app.audio_setup, &snap.app.settings);

    // 2. Anonymize AppSnapshot (audio setup, settings, UI state).
    ctx.anonymize_audio_setup(&mut snap.app.audio_setup);
    ctx.anonymize_settings(&mut snap.app.settings);

    snap.app.ui_state.pending_note.clear();
    snap.app.ui_state.selected_position_name =
        anonymize_opt_pos_name(snap.app.ui_state.selected_position, snap.app.ui_state.selected_position_name.is_some());
    snap.app.ui_state.compare_position_name =
        anonymize_opt_pos_name(snap.app.ui_state.compare_position, snap.app.ui_state.compare_position_name.is_some());

    // 3. Anonymize MeasureSnapshot (positions, notes, takes, provenance).
    let mut point_counts: HashMap<usize, usize> = HashMap::with_capacity(snap.measure.positions.len());
    for pos in &mut snap.measure.positions {
        pos.name = position_label(pos.index);
        pos.note.clear();
        pos.speaker_notes.clear();
        point_counts.insert(pos.index, pos.points.len());
        for take in &mut pos.takes {
            ctx.anonymize_provenance(&mut take.provenance);
        }
    }

    // 4. Anonymize BassGraphsSnapshot measured source label (which embeds `pos.name`).
    if let Some(bd) = snap.bass_graphs.measured_breakdown.as_mut() {
        bd.source_label = match snap.bass_graphs.measured_pos_id {
            Some(id) => {
                let pts = point_counts.get(&id).copied().unwrap_or(1);
                if pts >= 2 {
                    format!("Measured · {} ({pts} mic points)", position_label(id))
                } else {
                    format!("Measured · {}", position_label(id))
                }
            }
            None => "Measured".to_string(),
        };
    }

    // 5. Anonymize EqStudioSnapshot measured source name (which embeds `pos.name`).
    if let Some(inp) = snap.eq_studio.input_summary.as_mut() {
        if inp.is_measured {
            inp.source_name = match snap.eq_studio.measured_pos_id {
                Some(id) => format!("Measured · {}", position_label(id)),
                None => "Measured".to_string(),
            };
        }
    }

    // 6. Anonymize SimVsMeasuredSnapshot position name.
    if let Some(cmp) = snap.sim_vs_measured.as_mut() {
        cmp.measured_position_name = position_label(cmp.measured_position_index);
    }

    // 7. Anonymize embedded raw_session when `--include-irs` was used.
    if let Some(sf) = snap.raw_session.as_mut() {
        ctx.anonymize_session_file(sf);
    }
}

fn position_label(index: usize) -> String {
    format!("Position {}", index + 1)
}

fn anonymize_opt_pos_name(index: Option<usize>, had_name: bool) -> Option<String> {
    match index {
        Some(i) if had_name => Some(position_label(i)),
        _ if had_name => Some("Position".to_string()),
        _ => None,
    }
}

#[derive(Default)]
struct Anonymizer {
    input_ids: HashMap<String, usize>,
    output_ids: HashMap<String, usize>,
    cal_ids: HashMap<String, usize>,
}

impl Anonymizer {
    fn register_audio_setup_devices(&mut self, setup: &AudioSetupSnapshot, settings: &Settings) {
        if let Some(id) = setup.input_id.as_deref() {
            let _ = self.input_index(id);
        }
        if let Some(id) = setup.output_id.as_deref() {
            let _ = self.output_index(id);
        }
        if let Some(id) = settings.input_id.as_deref() {
            let _ = self.input_index(id);
        }
        if let Some(id) = settings.output_id.as_deref() {
            let _ = self.output_index(id);
        }
    }

    fn input_index(&mut self, raw: &str) -> Option<usize> {
        if raw.is_empty() || is_demo_id(raw) {
            return None;
        }
        if let Some(&idx) = self.input_ids.get(raw) {
            return Some(idx);
        }
        let next = self.input_ids.len() + 1;
        self.input_ids.insert(raw.to_string(), next);
        Some(next)
    }

    fn output_index(&mut self, raw: &str) -> Option<usize> {
        if raw.is_empty() || is_demo_id(raw) {
            return None;
        }
        if let Some(&idx) = self.output_ids.get(raw) {
            return Some(idx);
        }
        let next = self.output_ids.len() + 1;
        self.output_ids.insert(raw.to_string(), next);
        Some(next)
    }

    fn map_input_id(&mut self, raw: &str) -> String {
        if raw.is_empty() || is_demo_id(raw) {
            return raw.to_string();
        }
        let idx = self.input_index(raw).unwrap();
        format!("input-{idx}")
    }

    fn map_output_id(&mut self, raw: &str) -> String {
        if raw.is_empty() || is_demo_id(raw) {
            return raw.to_string();
        }
        let idx = self.output_index(raw).unwrap();
        format!("output-{idx}")
    }

    fn map_device_name(&mut self, raw_id: Option<&str>, raw_name: &str, is_input: bool) -> String {
        if raw_name.is_empty() {
            return String::new();
        }
        if let Some(id) = raw_id {
            if is_demo_id(id) {
                return if raw_name.starts_with("Demo ") {
                    raw_name.to_string()
                } else if is_input {
                    "Demo microphone".to_string()
                } else {
                    "Demo speakers".to_string()
                };
            }
            let idx = if is_input { self.input_index(id) } else { self.output_index(id) };
            if let Some(n) = idx {
                return if is_input { format!("Input device {n}") } else { format!("Output device {n}") };
            }
        }
        if is_input {
            "Input device".to_string()
        } else {
            "Output device".to_string()
        }
    }

    fn cal_index(&mut self, raw_fp: &str) -> usize {
        let key = if raw_fp.is_empty() { "<unknown>" } else { raw_fp };
        if let Some(&idx) = self.cal_ids.get(key) {
            return idx;
        }
        let next = self.cal_ids.len() + 1;
        self.cal_ids.insert(key.to_string(), next);
        next
    }

    fn map_cal_id(&mut self, raw_fp: &str) -> (usize, String) {
        let idx = self.cal_index(raw_fp);
        (idx, format!("cal-{idx}"))
    }

    fn anonymize_audio_setup(&mut self, setup: &mut AudioSetupSnapshot) {
        let raw_in_id = setup.input_id.clone();
        let raw_out_id = setup.output_id.clone();

        setup.input_id = raw_in_id.as_deref().map(|id| self.map_input_id(id));
        setup.input_name =
            setup.input_name.as_deref().map(|name| self.map_device_name(raw_in_id.as_deref(), name, true));

        setup.output_id = raw_out_id.as_deref().map(|id| self.map_output_id(id));
        setup.output_name =
            setup.output_name.as_deref().map(|name| self.map_device_name(raw_out_id.as_deref(), name, false));

        setup.calibration_path = None;
        setup.session_path = None;

        let cal_num = match setup.calibration_fingerprint.as_deref() {
            Some(fp) => {
                let (idx, token) = self.map_cal_id(fp);
                setup.calibration_fingerprint = Some(token);
                Some(idx)
            }
            None => None,
        };
        if let Some(summary) = setup.calibration_summary.as_deref() {
            let idx = cal_num.unwrap_or_else(|| self.cal_index(""));
            setup.calibration_summary = Some(anonymize_cal_summary(summary, idx));
        }
    }

    fn anonymize_settings(&mut self, settings: &mut Settings) {
        settings.input_id = settings.input_id.as_deref().map(|id| self.map_input_id(id));
        settings.output_id = settings.output_id.as_deref().map(|id| self.map_output_id(id));
        settings.calibration_path = None;

        // Sanitize free-form numeric text fields so accidental clipboard text can never leak.
        settings.temperature = sanitize_temperature(settings);
        settings.ref_distance = sanitize_ref_distance(&settings.ref_distance);

        // Re-key all per-device maps deterministically.
        settings.spl_offsets = remap_device_map(&settings.spl_offsets, |k| self.map_input_id(k));
        settings.enabled_channels = remap_device_map(&settings.enabled_channels, |k| self.map_output_id(k));
        settings.roles = remap_device_map(&settings.roles, |k| self.map_output_id(k));
        settings.reference = remap_device_map(&settings.reference, |k| self.map_output_id(k));
        settings.stereo_sub = remap_device_map(&settings.stereo_sub, |k| self.map_output_id(k));
    }

    fn anonymize_provenance(&mut self, prov: &mut Provenance) {
        let raw_in_id = prov.input_id.clone();
        let raw_out_id = prov.output_id.clone();

        prov.unix_time = 0;
        prov.input_id = self.map_input_id(&raw_in_id);
        prov.input_name =
            self.map_device_name((!raw_in_id.is_empty()).then_some(raw_in_id.as_str()), &prov.input_name, true);
        prov.output_id = self.map_output_id(&raw_out_id);
        prov.output_name =
            self.map_device_name((!raw_out_id.is_empty()).then_some(raw_out_id.as_str()), &prov.output_name, false);

        if let Some((fp, summary)) = prov.calibration.as_mut() {
            let (idx, token) = self.map_cal_id(fp);
            *fp = token;
            *summary = anonymize_cal_summary(summary, idx);
        }
    }

    fn anonymize_session_file(&mut self, sf: &mut SessionFile) {
        sf.saved_unix = 0;
        sf.next_position = (sf.positions.len() as u32) + 1;

        if let Some(cal) = sf.calibration.as_mut() {
            let fp = cal.fingerprint();
            let (_, token) = self.map_cal_id(&fp);
            cal.serial = None;
            cal.source_name = format!("{token}.txt");
        }

        for (idx, pos) in sf.positions.iter_mut().enumerate() {
            pos.name = position_label(idx);
            pos.note.clear();
            pos.speaker_notes.clear();
            for take in &mut pos.takes {
                self.anonymize_provenance(&mut take.provenance);
            }
        }
    }
}

fn remap_device_map<V: Clone>(
    src: &BTreeMap<String, V>,
    mut map_key: impl FnMut(&str) -> String,
) -> BTreeMap<String, V> {
    let mut out = BTreeMap::new();
    for (k, v) in src {
        out.insert(map_key(k), v.clone());
    }
    out
}

fn sanitize_temperature(settings: &Settings) -> String {
    match settings.temperature_c() {
        Some(c) if c.is_finite() => {
            if (c - c.round()).abs() < 0.05 {
                format!("{:.0}", c.round())
            } else {
                format!("{c:.1}")
            }
        }
        _ => String::new(),
    }
}

fn sanitize_ref_distance(raw: &str) -> String {
    match sph_core::units::parse_field_range(raw, -1.0, 0.1, 30.0) {
        Some(m) if m.is_finite() => format!("{m:.2} m"),
        _ => String::new(),
    }
}

/// Replace filename and serial in a calibration summary while preserving validated acoustic metadata
/// (`"<N> pts, <lo> Hz–<hi> kHz"`) when present.
fn anonymize_cal_summary(summary: &str, cal_index: usize) -> String {
    if let Some(meta) = extract_safe_cal_metadata(summary) {
        format!("Calibration {cal_index} · {meta}")
    } else {
        format!("Calibration {cal_index}")
    }
}

/// Validate that the trailing ` · <pts> pts, <lo> Hz–<hi> kHz` portion of [`Calibration::summary`]
/// contains strictly numeric point-count and frequency-range metadata (no filename or serial text).
fn extract_safe_cal_metadata(summary: &str) -> Option<&str> {
    let (_, tail) = summary.rsplit_once(" · ")?;
    let (pts_str, range_str) = tail.split_once(" pts, ")?;
    if pts_str.is_empty() || !pts_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (lo_str, hi_with_unit) = range_str.split_once(" Hz–").or_else(|| range_str.split_once(" Hz-"))?;
    let hi_str = hi_with_unit.strip_suffix(" kHz").or_else(|| hi_with_unit.strip_suffix(" Hz"))?;
    let lo_ok = !lo_str.is_empty() && lo_str.parse::<f64>().is_ok_and(f64::is_finite);
    let hi_ok = !hi_str.is_empty() && hi_str.parse::<f64>().is_ok_and(f64::is_finite);
    (lo_ok && hi_ok).then_some(tail)
}
