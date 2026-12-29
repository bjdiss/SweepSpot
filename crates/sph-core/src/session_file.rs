//! SweepSpot measurement sessions (`.sphs`) on disk.
//!
//! Shared between the desktop UI (`sph-app`) and the headless MCP server (`sph-mcp`) so both
//! read and write the exact same atomic JSON format with base64 little-endian f32 impulse
//! responses. Reports are rebuilt from impulse responses + calibration rather than stored.

use crate::analysis::Measurement;
use crate::calibration::Calibration;
use crate::channels::Role;
use crate::room::Geometry;
use crate::stereo_sub::StereoSubKind;
use crate::sub_config::SubTune;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_tmp_path(path: &Path) -> PathBuf {
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("session");
    path.with_file_name(format!(".{stem}.{pid}.{seq}.tmp"))
}

const MAX_SANITY_START_S: f64 = 60.0;

// Kept as the app's original format tag so earlier session files remain readable.
pub const FORMAT: &str = "speaker-position-helper-session";
pub const VERSION: u32 = 1;
pub const EXTENSION: &str = "sphs";

/// Why a take was measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TakeKind {
    /// The first take of a new placement.
    New,
    /// The same placement and mic point again (averages noise, measures repeatability).
    Repeat,
    /// The same placement at another mic point of the listening area.
    Point,
}

/// Where a take came from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provenance {
    pub unix_time: u64,
    pub app_version: String,
    pub input_id: String,
    pub input_name: String,
    pub output_id: String,
    pub output_name: String,
    pub level_dbfs: f64,
    /// Fingerprint and summary of the mic calibration active when it was measured.
    pub calibration: Option<(String, String)>,
    pub temperature_c: Option<f64>,
}

impl Provenance {
    pub fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TakeData {
    pub measurement: Measurement,
    pub kind: TakeKind,
    /// Mic point (0 = the seat; see `crate::assess::mic_pattern`).
    pub point: usize,
    pub channel_count: usize,
    /// Role of every output channel at the time (index = channel).
    pub roles: Vec<Role>,
    /// Channels the user said they moved since the previous placement (`None` = not said).
    #[serde(default)]
    pub moved: Option<Vec<usize>>,
    /// Distance mic → reference speaker typed by the user for this take, m.
    #[serde(default)]
    pub ref_distance_m: Option<f64>,
    /// Room geometry at the time (the demo knows it exactly; otherwise as entered).
    #[serde(default)]
    pub geometry: Option<Geometry>,
    /// Stereo 2.1 mode used when capturing this take (none, combined 1-pass, or separated 2-pass).
    #[serde(default)]
    pub stereo_sub: StereoSubKind,
    /// Estimated hardware crossover frequency (Hz) for a stereo 2.1 take, if known.
    #[serde(default)]
    pub stereo_sub_crossover_hz: Option<f64>,
    #[serde(default)]
    pub provenance: Provenance,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PositionData {
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub speaker_notes: BTreeMap<usize, String>,
    /// Stashed (hidden from the active list and ranking, recoverable).
    #[serde(default)]
    pub hidden: bool,
    /// When `true`, this position uses its own manual subwoofer settings instead of Auto-align.
    #[serde(default)]
    pub sub_align_manual: bool,
    /// Per-subwoofer manual delay, polarity, and gain trim keyed by channel index.
    #[serde(default)]
    pub manual_subs: BTreeMap<usize, SubTune>,
    /// Optional room-revision link, change tags, and system/software settings.
    #[serde(default, skip_serializing_if = "crate::experiment::ExperimentMeta::is_empty")]
    pub experiment: crate::experiment::ExperimentMeta,
    pub takes: Vec<TakeData>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionFile {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub saved_unix: u64,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub next_position: u32,
    /// The calibration every report of this session is built with.
    #[serde(default)]
    pub calibration: Option<Calibration>,
    /// The room as entered (speaker positions of the latest placement).
    #[serde(default)]
    pub geometry: Option<Geometry>,
    /// Deduplicated frozen Room Planner `Layout` JSON blobs keyed by `layout_hash`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub room_revisions: BTreeMap<String, String>,
    pub positions: Vec<PositionData>,
}

impl SessionFile {
    pub fn new(
        positions: Vec<PositionData>,
        next_position: u32,
        calibration: Option<Calibration>,
        geometry: Option<Geometry>,
    ) -> Self {
        Self {
            format: FORMAT.to_string(),
            version: VERSION,
            saved_unix: Provenance::now(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            next_position,
            calibration,
            geometry,
            room_revisions: BTreeMap::new(),
            positions,
        }
    }

    pub fn take_count(&self) -> usize {
        self.positions.iter().map(|p| p.takes.len()).sum()
    }
}

#[derive(Debug)]
pub enum SessionError {
    Io(String),
    Format(String),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "{e}"),
            SessionError::Format(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SessionError {}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Write `session` to `path` atomically, keeping the previous file as `<path>.bak`.
pub fn save(path: &Path, session: &SessionFile) -> Result<(), SessionError> {
    let json = serde_json::to_vec(session).map_err(|e| SessionError::Format(e.to_string()))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| SessionError::Io(e.to_string()))?;
    }
    let tmp = unique_tmp_path(path);
    if let Err(e) = std::fs::write(&tmp, &json) {
        let _ = std::fs::remove_file(&tmp);
        return Err(SessionError::Io(format!("could not write {}: {e}", tmp.display())));
    }
    if path.exists() {
        let _ = std::fs::copy(path, append_suffix(path, ".bak"));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(SessionError::Io(format!("could not replace {}: {e}", path.display())));
    }
    Ok(())
}

/// Read a session file (checks the format tag and version).
pub fn load(path: &Path) -> Result<SessionFile, SessionError> {
    let bytes = std::fs::read(path).map_err(|e| SessionError::Io(format!("could not read {}: {e}", path.display())))?;
    parse(&bytes)
}

pub fn parse(bytes: &[u8]) -> Result<SessionFile, SessionError> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    #[derive(Deserialize)]
    struct Header {
        format: Option<String>,
        version: Option<u32>,
    }
    let h: Header =
        serde_json::from_slice(bytes).map_err(|e| SessionError::Format(format!("not a session file ({e})")))?;
    if h.format.as_deref() != Some(FORMAT) {
        return Err(SessionError::Format("not a SweepSpot session".to_string()));
    }
    match h.version {
        Some(v) if v <= VERSION => {}
        Some(v) => {
            return Err(SessionError::Format(format!(
                "this session was saved by a newer version of the app (format {v}); update the app to open it"
            )))
        }
        None => return Err(SessionError::Format("session without a version".to_string())),
    }
    let mut file: SessionFile =
        serde_json::from_slice(bytes).map_err(|e| SessionError::Format(format!("damaged session file ({e})")))?;
    if let Some(cal) = file.calibration.as_mut() {
        cal.sanitize();
        if cal.points.is_empty() {
            file.calibration = None;
        }
    }
    for pos in &mut file.positions {
        for tune in pos.manual_subs.values_mut() {
            *tune = tune.clamped();
        }
        for take in &mut pos.takes {
            let fs = take.measurement.fs;
            if !fs.is_finite() || !(1_000.0..=768_000.0).contains(&fs) {
                return Err(SessionError::Format(format!("invalid sample rate in session take ({fs})")));
            }
            for cap in take.measurement.speakers.iter_mut().chain(take.measurement.reference_last.iter_mut()) {
                if !cap.start_s.is_finite() || cap.start_s.abs() > MAX_SANITY_START_S {
                    cap.start_s = 0.0;
                }
                if !cap.peak_in_ir.is_finite() || cap.peak_in_ir < 0.0 {
                    cap.peak_in_ir = 0.0;
                } else if !cap.ir.is_empty() {
                    cap.peak_in_ir = cap.peak_in_ir.min((cap.ir.len() - 1) as f64);
                }
            }
        }
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::SpeakerCapture;

    fn sample_take() -> TakeData {
        let cap = SpeakerCapture {
            channel: 0,
            ir: vec![0.0, 1.0, -0.5, 0.25],
            peak_in_ir: 1.0,
            delay_s: 0.0,
            start_s: -0.03,
            peak_amplitude: 1.0,
            snr_db: 60.0,
        };
        TakeData {
            measurement: Measurement {
                fs: 48_000.0,
                input_rate: 48_000.0,
                reference_channel: 0,
                speakers: vec![cap],
                reference_last: None,
                probes: Vec::new(),
                thd: Vec::new(),
                clock_drift_ppm: 12.0,
                latency_s: 0.1,
                repeatability_db: Some(0.1),
                input_peak_dbfs: -20.0,
                sweep_band_hz: None,
            },
            kind: TakeKind::New,
            point: 0,
            channel_count: 2,
            roles: vec![Role::Left, Role::Right],
            moved: Some(vec![0]),
            ref_distance_m: Some(2.5),
            geometry: None,
            stereo_sub: StereoSubKind::None,
            stereo_sub_crossover_hz: None,
            provenance: Provenance { input_name: "UMIK-1".into(), ..Default::default() },
        }
    }

    #[test]
    fn round_trip_and_atomic_save() {
        let s = SessionFile::new(
            vec![PositionData { name: "Position 1".into(), takes: vec![sample_take()], ..Default::default() }],
            2,
            None,
            None,
        );
        let dir = std::env::temp_dir().join(format!("sph-core-session-test-{}", std::process::id()));
        let path = dir.join(format!("a.{EXTENSION}"));
        save(&path, &s).unwrap();
        save(&path, &s).unwrap();
        assert!(path.with_extension(format!("{EXTENSION}.bak")).exists());
        let back = load(&path).unwrap();
        assert_eq!(back.positions[0].takes[0].measurement.speakers[0].ir, vec![0.0, 1.0, -0.5, 0.25]);
        assert_eq!(back.positions[0].takes[0].roles, vec![Role::Left, Role::Right]);
        assert_eq!(back.next_position, 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_foreign_and_future_files() {
        assert!(parse(b"{\"hello\":1}").is_err());
        let future = format!("{{\"format\":\"{FORMAT}\",\"version\":99,\"positions\":[]}}");
        assert!(parse(future.as_bytes()).unwrap_err().to_string().contains("newer"));
        let ok = format!("{{\"format\":\"{FORMAT}\",\"version\":1,\"positions\":[]}}");
        assert!(parse(ok.as_bytes()).is_ok());
    }

    #[test]
    fn append_suffix_preserves_multidot_filenames_and_no_extension() {
        assert_eq!(append_suffix(Path::new("room.v2.sweepspot"), ".tmp"), PathBuf::from("room.v2.sweepspot.tmp"));
        assert_eq!(append_suffix(Path::new("room.v2.sweepspot"), ".bak"), PathBuf::from("room.v2.sweepspot.bak"));
        assert_eq!(append_suffix(Path::new("session"), ".tmp"), PathBuf::from("session.tmp"));
    }

    #[test]
    fn unique_tmp_paths_do_not_collide_and_parse_sanitizes_captures() {
        let a = unique_tmp_path(Path::new("/tmp/a.sphs"));
        let b = unique_tmp_path(Path::new("/tmp/a.sphs"));
        assert_ne!(a, b);
        let mut take = sample_take();
        take.measurement.speakers[0].start_s = 1e18;
        take.measurement.speakers[0].peak_in_ir = 9999.0;
        let mut pos = PositionData { name: "P1".into(), takes: vec![take], ..Default::default() };
        pos.manual_subs.insert(0, SubTune { delay_ms: 999.0, gain_db: 99.0, invert: false, phase_deg: 540.0 });
        let json = serde_json::to_vec(&SessionFile::new(vec![pos], 2, None, None)).unwrap();
        let parsed = parse(&json).unwrap();
        let cap = &parsed.positions[0].takes[0].measurement.speakers[0];
        assert_eq!(cap.start_s, 0.0);
        assert_eq!(cap.peak_in_ir, 3.0);
        let tune = parsed.positions[0].manual_subs[&0];
        assert!(tune.delay_ms <= 50.0 && tune.gain_db <= 24.0);
        let m = &parsed.positions[0].takes[0].measurement;
        let mut bad_m = m.clone();
        bad_m.speakers[0].start_s = 1e18;
        assert!(crate::sum::Prepared::new(&bad_m, &[0]).is_none());
    }
}
