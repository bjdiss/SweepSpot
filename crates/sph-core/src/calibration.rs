//! Microphone calibration files (miniDSP UMIK-1 / UMIK-2 and generic two-column files).
//!
//! UMIK files look like:
//!
//! ```text
//! "Sens Factor =-1.378dB, SERNO: 7012345"
//! 10.054  -1.8146
//! 10.179  -1.7353
//! ...
//! ```
//!
//! UMIK-2 adds `AGain`, some files have a phase column, and generic files may use `*` or `#`
//! comment lines. Data lines are `frequency  dB  [phase]`, whitespace / comma / semicolon
//! separated. The correction is applied by *subtracting* the file's dB value at each frequency.
//!
//! Note: miniDSP ships a 0° file (mic pointing at the speaker) and a 90° file (mic pointing at
//! the ceiling). For a listening-position measurement of several speakers, use the 90° file
//! with the mic pointing straight up.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum CalibrationError {
    #[error("could not read calibration file: {0}")]
    Io(#[from] std::io::Error),
    #[error("no frequency/dB data found in calibration file")]
    NoData,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// (frequency Hz, correction dB), sorted by frequency, unique frequencies.
    pub points: Vec<(f64, f64)>,
    /// "Sens Factor" from a UMIK or measurement-mic header (dB), if present.
    pub sens_factor_db: Option<f64>,
    /// "AGain" analog gain from a UMIK-2 header (dB), if present.
    #[serde(default)]
    pub analog_gain_db: Option<f64>,
    /// Serial number from a UMIK header, if present.
    pub serial: Option<String>,
    /// File name (for display).
    pub source_name: String,
}

impl Calibration {
    pub fn load(path: &Path) -> Result<Self, CalibrationError> {
        let bytes = std::fs::read(path)?;
        let text = decode_text(&bytes);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self::parse(&text, &name)
    }

    pub fn parse(text: &str, source_name: &str) -> Result<Self, CalibrationError> {
        let mut cal = Calibration { source_name: source_name.to_string(), ..Default::default() };
        for raw in text.lines() {
            let line = raw.trim().trim_start_matches('\u{feff}').trim();
            if line.is_empty() {
                continue;
            }
            let is_comment =
                line.starts_with('*') || line.starts_with('"') || line.starts_with('#') || line.starts_with("//");
            if !is_comment {
                if let Some((f, db)) = parse_data_line(line) {
                    if f > 0.0 && f.is_finite() && db.is_finite() {
                        cal.points.push((f, db));
                    }
                    continue;
                }
            }
            cal.parse_header(line);
        }
        cal.sanitize();
        if cal.points.is_empty() {
            return Err(CalibrationError::NoData);
        }
        Ok(cal)
    }

    /// Enforce sorted, finite, strictly positive, unique frequency points and finite header values.
    pub fn sanitize(&mut self) {
        self.points.retain(|&(f, db)| f > 0.0 && f.is_finite() && db.is_finite());
        self.points.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.points.dedup_by(|a, b| a.0 == b.0);
        if self.sens_factor_db.is_some_and(|v| !v.is_finite()) {
            self.sens_factor_db = None;
        }
        if self.analog_gain_db.is_some_and(|v| !v.is_finite()) {
            self.analog_gain_db = None;
        }
    }

    fn parse_header(&mut self, line: &str) {
        let lower = line.to_ascii_lowercase();
        if let Some(i) = lower.find("sens factor") {
            let rest = &line[i + "sens factor".len()..];
            let rest = rest.trim_start().trim_start_matches(['=', ':']).trim_start();
            if let Some(v) = leading_number(rest) {
                self.sens_factor_db = Some(v);
            }
        }
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find("again") {
            let i = search_from + rel;
            search_from = i + "again".len();
            let before_ok = i == 0 || matches!(lower.as_bytes()[i - 1], b' ' | b'\t' | b'*' | b',' | b'"' | b'\'');
            let raw_key = &line[i..i + "again".len()];
            let tail = &line[i + "again".len()..];
            let trimmed = tail.trim_start();
            let sep_ok = trimmed.starts_with('=') || trimmed.starts_with(':');
            let rest = trimmed.trim_start_matches(['=', ':']).trim_start();
            let is_gain_field = raw_key == "AGain" || rest.to_ascii_lowercase().contains("db");
            if before_ok && sep_ok && is_gain_field {
                if let Some(v) = leading_number(rest) {
                    self.analog_gain_db = Some(v);
                    break;
                }
            }
        }
        if let Some(i) = lower.find("serno") {
            let rest = line[i + "serno".len()..].trim_start_matches([':', ' ', '=']);
            let serial: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if !serial.is_empty() {
                self.serial = Some(serial);
            }
        }
    }

    /// True if this calibration file appears to belong to a miniDSP UMIK-1 or UMIK-2
    /// (which uses REW's +30 dB `Sens Factor` convention rather than literal dBFS at 94 dB SPL).
    pub fn is_umik(&self) -> bool {
        if self.analog_gain_db.is_some() || self.source_name.to_ascii_lowercase().contains("umik") {
            return true;
        }
        if let Some(s) = &self.serial {
            // miniDSP UMIK-1 serials are 7-digit 7xxxxxx; UMIK-2 serials are 7-digit 8xxxxxx.
            if s.len() == 7 && (s.starts_with('7') || s.starts_with('8')) && s.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
        false
    }

    /// Correction in dB at `f` (log-frequency linear interpolation, held flat beyond the ends).
    pub fn gain_db(&self, f: f64) -> f64 {
        if !f.is_finite() {
            return 0.0;
        }
        let p = &self.points;
        match p.len() {
            0 => 0.0,
            1 => {
                if p[0].1.is_finite() {
                    p[0].1
                } else {
                    0.0
                }
            }
            _ => {
                if f <= p[0].0 {
                    return if p[0].1.is_finite() { p[0].1 } else { 0.0 };
                }
                if f >= p[p.len() - 1].0 {
                    let g = p[p.len() - 1].1;
                    return if g.is_finite() { g } else { 0.0 };
                }
                let i = p.partition_point(|&(pf, _)| pf <= f); // first index with pf > f
                if i == 0 {
                    return if p[0].1.is_finite() { p[0].1 } else { 0.0 };
                }
                if i >= p.len() {
                    let g = p[p.len() - 1].1;
                    return if g.is_finite() { g } else { 0.0 };
                }
                let (f0, g0) = p[i - 1];
                let (f1, g1) = p[i];
                if !(f0 > 0.0 && f1 > f0 && g0.is_finite() && g1.is_finite()) {
                    return if g0.is_finite() { g0 } else { 0.0 };
                }
                let t = (f.ln() - f0.ln()) / (f1.ln() - f0.ln());
                g0 + (g1 - g0) * t
            }
        }
    }

    /// Stable fingerprint of the correction data (to tell calibrations apart in sessions).
    pub fn fingerprint(&self) -> String {
        let mut bytes = Vec::with_capacity(self.points.len() * 16);
        for (f, db) in &self.points {
            bytes.extend_from_slice(&f.to_le_bytes());
            bytes.extend_from_slice(&db.to_le_bytes());
        }
        crate::codec::fnv1a_hex(&bytes)
    }

    /// Short human-readable summary for the UI.
    pub fn summary(&self) -> String {
        let mut s = self.source_name.clone();
        if let Some(serial) = &self.serial {
            s = format!("{s} (serial {serial})");
        }
        if let (Some(first), Some(last)) = (self.points.first(), self.points.last()) {
            s = format!("{s} · {} pts, {:.0} Hz–{:.0} kHz", self.points.len(), first.0, last.0 / 1000.0);
        }
        s
    }
}

fn decode_text(bytes: &[u8]) -> Cow<'_, str> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect();
        return Cow::Owned(String::from_utf16_lossy(&units));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect();
        return Cow::Owned(String::from_utf16_lossy(&units));
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(body)
}

fn parse_num_eu_or_dot(tok: &str) -> Option<f64> {
    let tok = tok.trim();
    if tok.is_empty() {
        return None;
    }
    if let Some(comma) = tok.find(',') {
        // Only treat `,` as a European decimal separator when there is no `.`,
        // only one `,`, and it is flanked by ASCII digits (so CSV `"10,"` is rejected).
        if tok.contains('.') || tok[comma + 1..].contains(',') {
            return None;
        }
        let bytes = tok.as_bytes();
        let prev_digit = comma > 0 && bytes[comma - 1].is_ascii_digit();
        let next_digit = comma + 1 < bytes.len() && bytes[comma + 1].is_ascii_digit();
        if !prev_digit || !next_digit {
            return None;
        }
        let mut owned = tok.to_owned();
        // Safety: comma is a single ASCII byte at `comma`.
        unsafe {
            owned.as_bytes_mut()[comma] = b'.';
        }
        owned.parse::<f64>().ok()
    } else {
        tok.parse::<f64>().ok()
    }
}

fn parse_data_line(line: &str) -> Option<(f64, f64)> {
    // 1. Semicolon-separated rows (common in European CSV / REW / ARTA exports).
    if line.contains(';') {
        let mut it = line.split(';').map(str::trim).filter(|t| !t.is_empty());
        let f = parse_num_eu_or_dot(it.next()?)?;
        let db = parse_num_eu_or_dot(it.next()?)?;
        return Some((f, db));
    }
    // 2. Whitespace-separated rows (dot-decimal or European comma-decimal, e.g. `10,054\t-1,8146`).
    let mut ws = line.split_whitespace();
    if let (Some(a), Some(b)) = (ws.next(), ws.next()) {
        if let (Some(f), Some(db)) = (parse_num_eu_or_dot(a), parse_num_eu_or_dot(b)) {
            return Some((f, db));
        }
    }
    // 3. Comma-separated rows (standard dot-decimal CSV, e.g. `10.054,-1.8146` or `10, -2`).
    let mut csv = line.split(',').map(str::trim);
    let a = csv.next()?;
    let b = csv.next()?;
    let has_third = csv.next().is_some();
    // Guard against a lone European decimal number like `"10,054"` with no second column:
    // if there is no whitespace around `,`, no 3rd column, and `b` has a leading zero with >=2 digits
    // (like `054`), it is almost certainly a single decimal number rather than CSV `(10, 54)`.
    if !has_third && !line.contains(char::is_whitespace) && b.len() >= 2 && b.starts_with('0') && !b.contains('.') {
        return None;
    }
    let f = a.parse::<f64>().ok()?;
    let db = b.parse::<f64>().ok()?;
    Some((f, db))
}

fn leading_number(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    let mut seen_dot = false;
    let mut seen_comma = false;
    let mut end = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b.is_ascii_digit() || ((b == b'-' || b == b'+') && i == 0) {
            end = i + 1;
        } else if b == b'.' && !seen_dot && !seen_comma {
            seen_dot = true;
            end = i + 1;
        } else if b == b','
            && !seen_dot
            && !seen_comma
            && i > 0
            && bytes[i - 1].is_ascii_digit()
            && i + 1 < bytes.len()
            && bytes[i + 1].is_ascii_digit()
        {
            seen_comma = true;
            end = i + 1;
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let slice = &s[..end];
    if seen_comma {
        slice.replace(',', ".").parse().ok()
    } else {
        slice.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UMIK: &str =
        "\"Sens Factor =-1.378dB, SERNO: 7012345\"\n10.054\t-1.8146\n20.0\t-0.5\n1000\t0.0\n20000\t1.5\n";

    #[test]
    fn parses_umik_header_and_data() {
        let c = Calibration::parse(UMIK, "7012345_90deg.txt").unwrap();
        assert_eq!(c.sens_factor_db, Some(-1.378));
        assert_eq!(c.serial.as_deref(), Some("7012345"));
        assert_eq!(c.points.len(), 4);
        assert!((c.gain_db(1000.0) - 0.0).abs() < 1e-12);
        assert!((c.gain_db(5.0) + 1.8146).abs() < 1e-12);
        assert!((c.gain_db(40_000.0) - 1.5).abs() < 1e-12);
        let mid = c.gain_db((1000.0f64 * 20000.0).sqrt());
        assert!((mid - 0.75).abs() < 1e-9, "{mid}");
    }

    #[test]
    fn parses_umik2_and_comments() {
        let text = "* comment\n\"Sens Factor =.5dB, AGain =18dB, SERNO: 8000123\"\n10,1.0,0.0\n100;2.0\n";
        let c = Calibration::parse(text, "x").unwrap();
        assert_eq!(c.sens_factor_db, Some(0.5));
        assert_eq!(c.analog_gain_db, Some(18.0));
        assert_eq!(c.serial.as_deref(), Some("8000123"));
        assert!(c.is_umik());
        assert_eq!(c.points, vec![(10.0, 1.0), (100.0, 2.0)]);
    }

    #[test]
    fn rejects_empty() {
        assert!(Calibration::parse("hello\n", "x").is_err());
    }

    #[test]
    fn word_again_in_comment_is_not_treated_as_umik_analog_gain() {
        let text = "* measured again 2025\n* try again: 2\n10.0 -0.5\n1000.0 0.0\n";
        let c = Calibration::parse(text, "umm6.txt").unwrap();
        assert_eq!(c.analog_gain_db, None);
        assert!(!c.is_umik());
    }

    #[test]
    fn parses_european_comma_decimals_and_utf16_bom() {
        let eu_tab =
            "\"Sens Factor :-1,378dB, SERNO: 7012345\"\n10,054\t-1,8146\n100,5\t0,25\n1000,0 -0,5\n20000,0;1,5\n";
        let c = Calibration::parse(eu_tab, "eu.txt").unwrap();
        assert!((c.sens_factor_db.unwrap() + 1.378).abs() < 1e-12);
        assert_eq!(c.points.len(), 4);
        assert!((c.points[0].0 - 10.054).abs() < 1e-9);
        assert!((c.points[0].1 + 1.8146).abs() < 1e-9);
        assert!((c.points[1].0 - 100.5).abs() < 1e-9);
        assert!((c.points[1].1 - 0.25).abs() < 1e-9);
        assert!((c.points[3].0 - 20000.0).abs() < 1e-9);
        assert!((c.points[3].1 - 1.5).abs() < 1e-9);

        // CSV with spaces & dot decimals must still work.
        let csv = "10.054, -1.8146\n100, -2\n1000.0,0.0\n";
        let c_csv = Calibration::parse(csv, "csv.txt").unwrap();
        assert_eq!(c_csv.points, vec![(10.054, -1.8146), (100.0, -2.0), (1000.0, 0.0)]);

        // UTF-16 LE and UTF-16 BE BOM decoding.
        let mut utf16_le = vec![0xFFu8, 0xFE];
        for u in eu_tab.encode_utf16() {
            utf16_le.extend_from_slice(&u.to_le_bytes());
        }
        let decoded_le = decode_text(&utf16_le);
        let c_le = Calibration::parse(&decoded_le, "le.txt").unwrap();
        assert_eq!(c_le.points, c.points);

        let mut utf16_be = vec![0xFEu8, 0xFF];
        for u in eu_tab.encode_utf16() {
            utf16_be.extend_from_slice(&u.to_be_bytes());
        }
        let decoded_be = decode_text(&utf16_be);
        let c_be = Calibration::parse(&decoded_be, "be.txt").unwrap();
        assert_eq!(c_be.points, c.points);

        // NaN and unsorted corrupted deserialized points never panic or return NaN.
        let mut bad = Calibration {
            points: vec![(1000.0, 1.0), (100.0, -1.0), (-5.0, 2.0), (f64::NAN, 0.0)],
            sens_factor_db: Some(f64::NAN),
            analog_gain_db: Some(f64::INFINITY),
            serial: None,
            source_name: "bad".into(),
        };
        assert!(bad.gain_db(f64::NAN).is_finite());
        assert!(bad.gain_db(500.0).is_finite());
        bad.sanitize();
        assert_eq!(bad.points, vec![(100.0, -1.0), (1000.0, 1.0)]);
        assert_eq!(bad.sens_factor_db, None);
        assert_eq!(bad.analog_gain_db, None);
    }
}
