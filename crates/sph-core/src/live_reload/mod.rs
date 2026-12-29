//! File-based live-reload protocol shared between the SweepSpot desktop app (`sph-app`)
//! and the headless MCP server (`sph-mcp`).
//!
//! Uses atomic JSON files inside `<data_dir>/.live-reload/` so both processes work across
//! Windows, macOS, and Linux (including portable installs) without opening network sockets.

mod planner_ui;
mod types;

pub use planner_ui::PlannerUiPatch;
pub use types::{
    AppPresence, AppTab, DesktopSettingsPatch, EqLiveTransfer, LiveFileKind, LiveReloadAck, LiveReloadAckStatus,
    LiveReloadCommand, LiveReloadRequest, PlannerMapOverlay, PlannerViewMode, SessionTakeDelta,
};

use crate::calibration::Calibration;
use crate::{layout_file, session_file};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PROTOCOL_VERSION: u32 = 1;
pub const LIVE_RELOAD_DIR: &str = ".live-reload";
pub const APP_PRESENCE_FILE: &str = "app.json";
pub const HEARTBEAT_STALE_MS: u64 = 12_000;
pub const DEFAULT_REQUEST_TTL_MS: u64 = 30_000;
pub const DEFAULT_WAIT_MS: u64 = 4_000;
pub const DEFAULT_SESSION_WAIT_MS: u64 = 15_000;
pub const MAX_WAIT_MS: u64 = 30_000;
const ORPHAN_FILE_AGE_MS: u64 = 60_000;

static NEXT_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn now_unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Resolve `path` to an absolute path, stripping Windows `\\?\` verbatim prefixes so paths stay
/// clean in settings, UI labels, and JSON responses.
pub fn canonical_clean_path(path: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let s = abs.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    abs
}

pub fn channel_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(LIVE_RELOAD_DIR)
}

pub fn presence_path(data_dir: &Path) -> PathBuf {
    channel_dir(data_dir).join(APP_PRESENCE_FILE)
}

pub fn request_path(data_dir: &Path, request_id: &str) -> PathBuf {
    channel_dir(data_dir).join(format!("req-{request_id}.json"))
}

pub fn ack_path(data_dir: &Path, request_id: &str) -> PathBuf {
    channel_dir(data_dir).join(format!("ack-{request_id}.json"))
}

pub fn accepted_path(data_dir: &Path, request_id: &str) -> PathBuf {
    channel_dir(data_dir).join(format!("accepted-{request_id}.json"))
}

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let body = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("live");
    let tmp = path.with_file_name(format!(".{stem}.{pid}.{seq}.tmp"));
    std::fs::write(&tmp, body)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

pub fn write_app_presence(data_dir: &Path, presence: &AppPresence) -> std::io::Result<()> {
    atomic_write_json(&presence_path(data_dir), presence)
}

pub fn read_app_presence(data_dir: &Path) -> Option<AppPresence> {
    let raw = std::fs::read_to_string(presence_path(data_dir)).ok()?;
    serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()
}

pub fn is_presence_live(presence: &AppPresence, now_ms: u64) -> bool {
    presence.version == PROTOCOL_VERSION && now_ms.saturating_sub(presence.heartbeat_unix_ms) <= HEARTBEAT_STALE_MS
}

pub fn read_live_app(data_dir: &Path) -> Option<AppPresence> {
    let p = read_app_presence(data_dir)?;
    is_presence_live(&p, now_unix_ms()).then_some(p)
}

/// Remove `app.json` only when it still belongs to `expected_pid`.
pub fn remove_app_presence(data_dir: &Path, expected_pid: u32) {
    if read_app_presence(data_dir).is_some_and(|p| p.pid == expected_pid) {
        let _ = std::fs::remove_file(presence_path(data_dir));
    }
}

pub fn enqueue_request(data_dir: &Path, command: LiveReloadCommand, ttl_ms: u64) -> Result<LiveReloadRequest, String> {
    let created_unix_ms = now_unix_ms();
    let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    // Zero-padded timestamp ensures lexicographical filename sorting matches FIFO order.
    let id = format!("{created_unix_ms:016}-{pid}-{seq:04}");
    let req = LiveReloadRequest {
        version: PROTOCOL_VERSION,
        id: id.clone(),
        created_unix_ms,
        ttl_ms: ttl_ms.max(1_000),
        command,
    };
    let path = request_path(data_dir, &id);
    atomic_write_json(&path, &req)
        .map_err(|e| format!("failed to write live-reload request '{}': {e}", path.display()))?;
    Ok(req)
}

pub fn write_payload_file<T: Serialize>(data_dir: &Path, prefix: &str, value: &T) -> Result<PathBuf, String> {
    let ts = now_unix_ms();
    let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let path = channel_dir(data_dir).join(format!("{prefix}-{ts:016}-{pid}-{seq:04}.json"));
    atomic_write_json(&path, value)
        .map_err(|e| format!("failed to write live-reload payload '{}': {e}", path.display()))?;
    Ok(path)
}

pub fn read_payload_and_remove<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("could not read payload '{}': {e}", path.display()))?;
    let _ = std::fs::remove_file(path);
    serde_json::from_str(raw.trim_start_matches('\u{FEFF}'))
        .map_err(|e| format!("could not parse payload '{}': {e}", path.display()))
}

pub fn write_take_delta(data_dir: &Path, delta: &SessionTakeDelta) -> Result<PathBuf, String> {
    write_payload_file(data_dir, "delta", delta)
}

pub fn read_take_delta_and_remove(path: &Path) -> Result<SessionTakeDelta, String> {
    read_payload_and_remove(path)
}

pub fn write_eq_transfer(data_dir: &Path, transfer: &EqLiveTransfer) -> Result<PathBuf, String> {
    write_payload_file(data_dir, "eq", transfer)
}

pub fn read_eq_transfer_and_remove(path: &Path) -> Result<EqLiveTransfer, String> {
    read_payload_and_remove(path)
}

pub fn write_accepted_ack(data_dir: &Path, ack: &LiveReloadAck) -> std::io::Result<()> {
    atomic_write_json(&accepted_path(data_dir, &ack.request_id), ack)
}

pub fn read_accepted_ack_and_remove(data_dir: &Path, request_id: &str) -> Option<LiveReloadAck> {
    let p = accepted_path(data_dir, request_id);
    let raw = std::fs::read_to_string(&p).ok()?;
    let ack: LiveReloadAck = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    let _ = std::fs::remove_file(&p);
    Some(ack)
}

pub fn write_ack(data_dir: &Path, ack: &LiveReloadAck) -> std::io::Result<()> {
    let res = atomic_write_json(&ack_path(data_dir, &ack.request_id), ack);
    let _ = std::fs::remove_file(accepted_path(data_dir, &ack.request_id));
    res
}

pub fn read_ack_and_remove(data_dir: &Path, request_id: &str) -> Option<LiveReloadAck> {
    let p = ack_path(data_dir, request_id);
    let raw = std::fs::read_to_string(&p).ok()?;
    let ack: LiveReloadAck = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    let _ = std::fs::remove_file(&p);
    let _ = std::fs::remove_file(accepted_path(data_dir, request_id));
    Some(ack)
}

pub fn wait_for_ack(
    data_dir: &Path,
    request_id: &str,
    timeout: Duration,
    cleanup_request_on_timeout: bool,
) -> Option<LiveReloadAck> {
    wait_for_ack_with_options(data_dir, request_id, timeout, cleanup_request_on_timeout, true)
}

/// Wait for an acknowledgement for `request_id`.
///
/// When `wait_for_complete` is `false`, returns as soon as either an `Accepted` ack or a final
/// `Ok`/`Error` ack arrives. When `wait_for_complete` is `true`, waits up to `timeout` for the
/// final ack and falls back to returning any `Accepted` ack written by the desktop app so long
/// background re-analyses report in-progress acceptance instead of a false timeout.
pub fn wait_for_ack_with_options(
    data_dir: &Path,
    request_id: &str,
    timeout: Duration,
    cleanup_request_on_timeout: bool,
    wait_for_complete: bool,
) -> Option<LiveReloadAck> {
    if let Some(ack) = read_ack_and_remove(data_dir, request_id) {
        return Some(ack);
    }
    if !wait_for_complete {
        if let Some(ack) = read_accepted_ack_and_remove(data_dir, request_id) {
            return Some(ack);
        }
    }
    if timeout.is_zero() {
        return None;
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
        if let Some(ack) = read_ack_and_remove(data_dir, request_id) {
            return Some(ack);
        }
        if !wait_for_complete {
            if let Some(ack) = read_accepted_ack_and_remove(data_dir, request_id) {
                return Some(ack);
            }
        }
    }
    if let Some(ack) = read_ack_and_remove(data_dir, request_id) {
        return Some(ack);
    }
    if let Some(accepted) = read_accepted_ack_and_remove(data_dir, request_id) {
        return Some(accepted);
    }
    if cleanup_request_on_timeout {
        let _ = std::fs::remove_file(request_path(data_dir, request_id));
    }
    None
}

/// Return pending `req-*.json` files in strict FIFO order.
pub fn list_pending_requests(data_dir: &Path) -> Vec<(PathBuf, LiveReloadRequest)> {
    let dir = channel_dir(data_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("req-") && n.ends_with(".json"))
        })
        .collect();
    files.sort();
    let mut out = Vec::with_capacity(files.len());
    for path in files {
        match std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<LiveReloadRequest>(raw.trim_start_matches('\u{FEFF}')).ok())
        {
            Some(req) if req.version == PROTOCOL_VERSION => out.push((path, req)),
            _ => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    out
}

/// Sweep orphaned ack, accepted, delta, and abandoned temp files from `.live-reload/`.
pub fn cleanup_stale_files(data_dir: &Path, now_ms: u64) {
    let dir = channel_dir(data_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if name == APP_PRESENCE_FILE {
            continue;
        }
        if (name.starts_with("ack-") || name.starts_with("accepted-")) && name.ends_with(".json") {
            let stale = std::fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<LiveReloadAck>(raw.trim_start_matches('\u{FEFF}')).ok())
                .is_none_or(|a| now_ms.saturating_sub(a.completed_unix_ms) > ORPHAN_FILE_AGE_MS);
            if stale {
                let _ = std::fs::remove_file(&path);
            }
        } else if name.ends_with(".tmp")
            || (name.ends_with(".json")
                && (name.starts_with("delta-")
                    || name.starts_with("eq-")
                    || name.starts_with("demo-scene-")
                    || name.starts_with("ui-snapshot-")
                    || name.starts_with("eq-export-")))
            || (name.starts_with("ui-shot-") && name.ends_with(".png"))
        {
            let old = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .is_some_and(|d| now_ms.saturating_sub(d.as_millis() as u64) > ORPHAN_FILE_AGE_MS);
            if old {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// Infer the SweepSpot file kind from extension and (for `.json`/unknown files) content inspection.
pub fn detect_file_kind(path: &Path) -> Result<LiveFileKind, String> {
    if !path.is_file() {
        return Err(format!("file does not exist: '{}'", path.display()));
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "sphs" => return Ok(LiveFileKind::Session),
        "sphroom" => return Ok(LiveFileKind::Layout),
        "txt" | "cal" | "frd" | "csv" => return Ok(LiveFileKind::Calibration),
        _ => {}
    }

    let bytes = std::fs::read(path).map_err(|e| format!("could not read '{}': {e}", path.display()))?;
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    if let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(trimmed) {
        if let Some(fmt) = obj.get("format").and_then(Value::as_str) {
            if fmt == session_file::FORMAT {
                return Ok(LiveFileKind::Session);
            }
            if fmt == layout_file::FORMAT {
                return Ok(LiveFileKind::Layout);
            }
        }
        if obj.get("layout").is_some_and(Value::is_object) {
            return Ok(LiveFileKind::Layout);
        }
        if obj.get("room").is_some_and(Value::is_object) && (obj.contains_key("seat") || obj.contains_key("speakers")) {
            return Ok(LiveFileKind::Layout);
        }
        if obj.get("positions").is_some_and(Value::is_array) && obj.contains_key("next_position") {
            return Ok(LiveFileKind::Session);
        }
        const HW_KEYS: &[&str] = &[
            "dsp_target",
            "peq_band_limit",
            "supports_fir",
            "supports_mimo",
            "crossover_in_hardware",
            "default_crossover_hz",
            "routing",
        ];
        let name_lower = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        if HW_KEYS.iter().any(|k| obj.contains_key(*k)) || name_lower.contains("hardware") {
            return Ok(LiveFileKind::HardwareProfile);
        }
    }

    if Calibration::load(path).is_ok() {
        return Ok(LiveFileKind::Calibration);
    }

    Err(format!(
        "could not determine SweepSpot file type for '{}' (supported: .sphroom, planner.json, .sphs, mic calibration .txt/.cal/.frd/.csv, hardware-profile.json)",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::Role;
    use crate::stereo_sub::StereoSubKind;
    use crate::sub_config::CrossoverFilterMode;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("sweepspot-live-reload-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn presence_liveness_and_pid_guarded_removal() {
        let dir = temp_dir("presence");
        let now = now_unix_ms();
        let p = AppPresence {
            version: PROTOCOL_VERSION,
            pid: 4242,
            started_unix_ms: now,
            heartbeat_unix_ms: now,
            app_version: "0.4.0".into(),
            data_dir: dir.clone(),
            demo_session: false,
            active_tab: Some("planner".into()),
            room_view: Some("2d".into()),
            position_count: Some(0),
        };
        write_app_presence(&dir, &p).unwrap();
        let loaded = read_live_app(&dir).expect("fresh presence should be live");
        assert_eq!(loaded.pid, 4242);

        remove_app_presence(&dir, 9999);
        assert!(read_app_presence(&dir).is_some());

        remove_app_presence(&dir, 4242);
        assert!(read_app_presence(&dir).is_none());

        let stale = AppPresence { heartbeat_unix_ms: now.saturating_sub(HEARTBEAT_STALE_MS + 1000), ..p };
        assert!(!is_presence_live(&stale, now));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enqueue_fifo_order_ack_roundtrip_and_timeout_cleanup() {
        let dir = temp_dir("queue");
        let r1 = enqueue_request(
            &dir,
            LiveReloadCommand::LoadFile {
                path: PathBuf::from("/tmp/a.sphroom"),
                kind: LiveFileKind::Layout,
                switch_tab: true,
            },
            DEFAULT_REQUEST_TTL_MS,
        )
        .unwrap();
        let r2 =
            enqueue_request(&dir, LiveReloadCommand::ClearCalibration { switch_tab: false }, DEFAULT_REQUEST_TTL_MS)
                .unwrap();

        let pending = list_pending_requests(&dir);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].1.id, r1.id);
        assert_eq!(pending[1].1.id, r2.id);

        std::fs::remove_file(&pending[0].0).unwrap();
        let ack =
            LiveReloadAck::ok(&r1.id, "Loaded a.sphroom", vec!["layout".into()], Some("planner".into()), json!({}));
        write_ack(&dir, &ack).unwrap();

        let got = wait_for_ack(&dir, &r1.id, Duration::from_millis(200), true).expect("ack should arrive");
        assert_eq!(got.status, LiveReloadAckStatus::Ok);
        assert_eq!(got.switched_tab.as_deref(), Some("planner"));
        assert!(!ack_path(&dir, &r1.id).exists(), "ack should be removed after read");

        assert!(wait_for_ack(&dir, &r2.id, Duration::from_millis(60), true).is_none());
        assert!(!request_path(&dir, &r2.id).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_stage_accepted_ack_avoids_false_timeout_and_supports_early_return() {
        let dir = temp_dir("accepted");

        // 1. wait_for_complete=true falls back to Accepted if background work exceeds timeout.
        let r1 = enqueue_request(
            &dir,
            LiveReloadCommand::ReloadDesktopState {
                planner: false,
                snapshots: false,
                session: true,
                session_is_demo: false,
                calibration_path: None,
                clear_calibration: false,
                hardware_profile: false,
                settings: None,
                switch_tab: false,
            },
            DEFAULT_REQUEST_TTL_MS,
        )
        .unwrap();
        let acc1 = LiveReloadAck::accepted(
            &r1.id,
            "Accepted session; re-analysing in background.",
            vec!["session".into()],
            None,
            json!({ "in_progress": true }),
        );
        write_accepted_ack(&dir, &acc1).unwrap();
        let got1 =
            wait_for_ack(&dir, &r1.id, Duration::from_millis(60), true).expect("accepted ack should be returned");
        assert_eq!(got1.status, LiveReloadAckStatus::Accepted);
        assert!(!accepted_path(&dir, &r1.id).exists());

        // 2. wait_for_complete=false returns Accepted immediately without waiting for timeout.
        let r2 =
            enqueue_request(&dir, LiveReloadCommand::ClearCalibration { switch_tab: false }, DEFAULT_REQUEST_TTL_MS)
                .unwrap();
        let acc2 = LiveReloadAck::accepted(&r2.id, "Accepted", vec![], None, json!({}));
        write_accepted_ack(&dir, &acc2).unwrap();
        let started = Instant::now();
        let got2 = wait_for_ack_with_options(&dir, &r2.id, Duration::from_secs(5), true, false)
            .expect("accepted ack should return immediately");
        assert_eq!(got2.status, LiveReloadAckStatus::Accepted);
        assert!(started.elapsed() < Duration::from_millis(500));

        // 3. Final write_ack cleans up any leftover accepted file and wins over accepted.
        let r3 =
            enqueue_request(&dir, LiveReloadCommand::ClearCalibration { switch_tab: false }, DEFAULT_REQUEST_TTL_MS)
                .unwrap();
        write_accepted_ack(&dir, &LiveReloadAck::accepted(&r3.id, "Accepted", vec![], None, json!({}))).unwrap();
        write_ack(&dir, &LiveReloadAck::ok(&r3.id, "Done", vec!["session".into()], None, json!({}))).unwrap();
        assert!(!accepted_path(&dir, &r3.id).exists());
        let got3 = wait_for_ack(&dir, &r3.id, Duration::from_millis(100), true).expect("final ack");
        assert_eq!(got3.status, LiveReloadAckStatus::Ok);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_settings_patch_roundtrip_and_merge() {
        let mut base = DesktopSettingsPatch {
            input_id: Some("mic-a".into()),
            output_id: Some("out-a".into()),
            crossover_hz: Some(80),
            bass_shelf_db: Some(4),
            ..Default::default()
        };
        assert!(!base.is_empty());
        assert!(DesktopSettingsPatch::default().is_empty());

        let mut role_map = BTreeMap::new();
        role_map.insert(0, Role::Left);
        role_map.insert(1, Role::Right);
        role_map.insert(2, Role::Sub);
        let override_patch = DesktopSettingsPatch {
            enabled_channels: Some(BTreeMap::from([("out-a".into(), vec![0, 1, 2])])),
            roles: Some(BTreeMap::from([("out-a".into(), role_map)])),
            stereo_sub: Some(BTreeMap::from([("out-a".into(), StereoSubKind::None)])),
            crossover_hz: Some(90),
            crossover_mode: Some(CrossoverFilterMode::MainsFullRange),
            ..Default::default()
        };
        base.merge_from(override_patch);
        assert_eq!(base.crossover_hz, Some(90));
        assert_eq!(base.input_id.as_deref(), Some("mic-a"));

        let cmd = LiveReloadCommand::ReloadDesktopState {
            planner: false,
            snapshots: false,
            session: false,
            session_is_demo: false,
            calibration_path: None,
            clear_calibration: false,
            hardware_profile: false,
            settings: Some(base.clone()),
            switch_tab: false,
        };
        let encoded = serde_json::to_string(&cmd).unwrap();
        let decoded: LiveReloadCommand = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, cmd);
    }

    #[test]
    fn detects_all_supported_sweepspot_file_kinds() {
        let dir = temp_dir("detect");

        let sphroom = dir.join("room.sphroom");
        std::fs::write(&sphroom, "{}").unwrap();
        assert_eq!(detect_file_kind(&sphroom).unwrap(), LiveFileKind::Layout);

        let planner = dir.join("planner.json");
        std::fs::write(&planner, r#"{"layout": {"room": {"width": 4.0}}}"#).unwrap();
        assert_eq!(detect_file_kind(&planner).unwrap(), LiveFileKind::Layout);

        let bare_layout = dir.join("custom.json");
        std::fs::write(&bare_layout, r#"{"room": {"width": 4.0}, "seat": {"x": 2.0, "y": 3.0}}"#).unwrap();
        assert_eq!(detect_file_kind(&bare_layout).unwrap(), LiveFileKind::Layout);

        let sphs = dir.join("takes.sphs");
        std::fs::write(&sphs, "{}").unwrap();
        assert_eq!(detect_file_kind(&sphs).unwrap(), LiveFileKind::Session);

        let session_json = dir.join("backup.json");
        std::fs::write(&session_json, format!(r#"{{"format":"{}","version":1,"positions":[]}}"#, session_file::FORMAT))
            .unwrap();
        assert_eq!(detect_file_kind(&session_json).unwrap(), LiveFileKind::Session);

        let cal = dir.join("umik90.txt");
        std::fs::write(&cal, "20.0 -0.5\n1000.0 0.0\n20000.0 -0.8\n").unwrap();
        assert_eq!(detect_file_kind(&cal).unwrap(), LiveFileKind::Calibration);

        let hw = dir.join("rig.json");
        std::fs::write(&hw, r#"{"name":"Desk 2.1","dsp_target":"pipewire","peq_band_limit":10}"#).unwrap();
        assert_eq!(detect_file_kind(&hw).unwrap(), LiveFileKind::HardwareProfile);

        let unknown = dir.join("notes.json");
        std::fs::write(&unknown, r#"{"hello":"world"}"#).unwrap();
        assert!(detect_file_kind(&unknown).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn navigate_enums_parse_and_roundtrip() {
        assert_eq!(AppTab::parse_str("room planner").unwrap(), AppTab::Planner);
        assert_eq!(AppTab::parse_str("measure").unwrap(), AppTab::Measure);
        assert_eq!(AppTab::parse_str("bass_subs").unwrap(), AppTab::Bass);
        assert_eq!(AppTab::parse_str("eq").unwrap(), AppTab::Eq);
        assert_eq!(PlannerViewMode::parse_str("3d").unwrap(), PlannerViewMode::View3d);
        assert_eq!(PlannerMapOverlay::parse_str("standing_waves").unwrap(), PlannerMapOverlay::StandingWaves);

        let cmd = LiveReloadCommand::Navigate {
            tab: Some(AppTab::Planner),
            focus_window: true,
            room_view: Some(PlannerViewMode::View3d),
            map_overlay: Some(PlannerMapOverlay::StandingWaves),
            map_freq_hz: Some(63.0),
            position: Some("latest".into()),
            compare_position: Some("best".into()),
            graph_tab: Some("system".into()),
            tune_source: Some("measured".into()),
            soundlab_lab: Some("sbir".into()),
        };
        let encoded = serde_json::to_string(&cmd).unwrap();
        let decoded: LiveReloadCommand = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, cmd);

        // Old Navigate JSON without the new optional fields still deserializes cleanly.
        let old_nav: LiveReloadCommand =
            serde_json::from_str(r#"{"type":"navigate","tab":"planner","focus_window":true}"#).unwrap();
        assert_eq!(
            old_nav,
            LiveReloadCommand::Navigate {
                tab: Some(AppTab::Planner),
                focus_window: true,
                room_view: None,
                map_overlay: None,
                map_freq_hz: None,
                position: None,
                compare_position: None,
                graph_tab: None,
                tune_source: None,
                soundlab_lab: None,
            }
        );

        let extra_cmds = [
            LiveReloadCommand::ApplyEq { eq_path: PathBuf::from("/tmp/eq.json"), switch_tab: true },
            LiveReloadCommand::SyncDemoRoom {
                scene_path: Some(PathBuf::from("/tmp/demo.json")),
                select_demo_devices: true,
                demo_output_id: Some("demo:simulated-5.1".into()),
                switch_tab: false,
            },
            LiveReloadCommand::CaptureUiState {
                include_snapshot: true,
                include_screenshot: true,
                include_eq_transfer: false,
                output_path: None,
            },
        ];
        for c in extra_cmds {
            let enc = serde_json::to_string(&c).unwrap();
            let dec: LiveReloadCommand = serde_json::from_str(&enc).unwrap();
            assert_eq!(dec, c);
        }
    }

    #[test]
    fn old_json_without_new_presence_and_reload_fields_deserializes_cleanly() {
        let old_presence = r#"{
            "version": 1,
            "pid": 123,
            "started_unix_ms": 1000,
            "heartbeat_unix_ms": 2000,
            "app_version": "0.4.0",
            "data_dir": "/tmp/sweepspot"
        }"#;
        let parsed_p: AppPresence = serde_json::from_str(old_presence).unwrap();
        assert!(!parsed_p.demo_session);
        assert_eq!(parsed_p.active_tab, None);
        assert_eq!(parsed_p.room_view, None);
        assert_eq!(parsed_p.position_count, None);

        let old_cmd = r#"{
            "type": "reload_desktop_state",
            "planner": true,
            "session": true
        }"#;
        let parsed_cmd: LiveReloadCommand = serde_json::from_str(old_cmd).unwrap();
        assert_eq!(
            parsed_cmd,
            LiveReloadCommand::ReloadDesktopState {
                planner: true,
                snapshots: false,
                session: true,
                session_is_demo: false,
                calibration_path: None,
                clear_calibration: false,
                hardware_profile: false,
                settings: None,
                switch_tab: false,
            }
        );
    }
}
