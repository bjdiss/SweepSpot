//! Per-speaker IEEE 32-bit float WAV impulse response exporter (`export_session_wav`).

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_str, opt_usize};
use serde_json::{json, Value};
use sph_core::channels::{default_role, Role};
use sph_core::eq::export::write_wav_f32;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const NORM_TARGET_DBFS: f64 = -1.0;
const MIN_NORM_PEAK: f64 = 1e-12;
const MAX_STEM_LEN: usize = 64;
static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Export one 32-bit IEEE float WAV file per speaker impulse response from a session take.
pub fn export_session_wav(state: &ServerState, args: &Value) -> Result<Value, String> {
    let pos_idx = state.resolve_position_index(args.get("position"))?;
    let pos = state.position(pos_idx)?;
    if pos.takes.is_empty() {
        return Err(format!("position '{}' has no measured takes", pos.name));
    }
    let take_index = opt_usize(args, "take_index").unwrap_or(pos.takes.len() - 1);
    let take = pos
        .takes
        .get(take_index)
        .ok_or_else(|| format!("take_index {take_index} out of range (0..{})", pos.takes.len()))?;
    let meas = &take.measurement;
    if !meas.fs.is_finite() || meas.fs <= 0.0 {
        return Err(format!("take {take_index} has invalid sample rate {}", meas.fs));
    }
    let sample_rate = meas.fs.round().clamp(1.0, u32::MAX as f64) as u32;

    let selected = resolve_channels(meas, args)?;
    let normalize = opt_bool(args, "normalize", false);
    let output_dir = state.resolve_output_dir(opt_str(args, "output_dir"));
    std::fs::create_dir_all(&output_dir)
        .map_err(|e| format!("failed to create output_dir '{}': {e}", output_dir.display()))?;
    let stem = sanitize_stem(opt_str(args, "stem").unwrap_or(&pos.name));
    let target_peak = 10f64.powf(NORM_TARGET_DBFS / 20.0);

    let mut files = Vec::with_capacity(selected.len());
    for ch in selected {
        let cap = meas.capture(ch).ok_or_else(|| format!("channel {ch} missing from take {take_index}"))?;
        let role = take.roles.get(ch).copied().unwrap_or_else(|| default_role(ch, take.channel_count));
        let role_slug = role_filename_slug(role);
        let peak = cap.ir.iter().copied().filter(|v| v.is_finite()).map(f64::abs).fold(0.0_f64, f64::max);
        let (gain, applied_gain_db) = if normalize && peak > MIN_NORM_PEAK {
            let g = target_peak / peak;
            (g, 20.0 * g.log10())
        } else {
            (1.0, 0.0)
        };
        let samples_buf: Vec<f64> = cap.ir.iter().map(|&v| if v.is_finite() { v * gain } else { 0.0 }).collect();

        let filename = format!("{stem}_ch{ch}_{role_slug}.wav");
        let path = output_dir.join(&filename);
        write_wav_atomic(&path, &samples_buf, sample_rate)
            .map_err(|e| format!("failed to write WAV '{}': {e}", path.display()))?;
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let peak_before_dbfs = (peak > 0.0).then(|| 20.0 * peak.log10()).and_then(|v| round_f64(v, 2));
        let duration_ms = round_f64(cap.ir.len() as f64 / meas.fs * 1000.0, 2);

        files.push(json!({
            "channel": ch,
            "role": role_slug,
            "label": role.name(),
            "path": path.to_string_lossy(),
            "samples": cap.ir.len(),
            "duration_ms": duration_ms,
            "peak_before_dbfs": peak_before_dbfs,
            "applied_gain_db": round_f64(applied_gain_db, 2),
            "bytes": bytes,
        }));
    }

    Ok(json!({
        "position_index": pos_idx,
        "position_name": pos.name,
        "take_index": take_index,
        "sample_rate_hz": sample_rate,
        "output_dir": output_dir.to_string_lossy(),
        "normalized": normalize,
        "file_count": files.len(),
        "files": files,
    }))
}

fn resolve_channels(meas: &sph_core::analysis::Measurement, args: &Value) -> Result<Vec<usize>, String> {
    match args.get("channels") {
        None | Some(Value::Null) => {
            if meas.speakers.is_empty() {
                return Err("take contains no speaker impulse responses".into());
            }
            Ok(meas.speakers.iter().map(|s| s.channel).collect())
        }
        Some(Value::Array(arr)) => {
            if arr.is_empty() {
                return Err("'channels' array cannot be empty".into());
            }
            let available: Vec<usize> = meas.speakers.iter().map(|s| s.channel).collect();
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let ch = item
                    .as_u64()
                    .map(|v| v as usize)
                    .ok_or_else(|| format!("invalid channel entry {item}; expected non-negative integer"))?;
                if meas.capture(ch).is_none() {
                    return Err(format!("channel {ch} is not present in take (available channels: {available:?})"));
                }
                if !out.contains(&ch) {
                    out.push(ch);
                }
            }
            Ok(out)
        }
        Some(_) => Err("'channels' must be an array of 0-based integer channel indices".into()),
    }
}

fn sanitize_stem(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_sep = false;
        } else if ch == '-' && !prev_sep && !out.is_empty() {
            out.push('-');
            prev_sep = true;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
        if out.len() >= MAX_STEM_LEN {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '_' || c == '-');
    if trimmed.is_empty() {
        "sweepspot_ir".into()
    } else {
        trimmed.to_string()
    }
}

fn role_filename_slug(role: Role) -> String {
    let raw = match role {
        Role::Left => "left",
        Role::Right => "right",
        Role::Center => "center",
        Role::Sub => "sub",
        Role::SurroundLeft => "surround_left",
        Role::SurroundRight => "surround_right",
        Role::RearLeft => "rear_left",
        Role::RearRight => "rear_right",
        Role::Other => "other",
    };
    raw.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect()
}

fn write_wav_atomic(path: &Path, samples: &[f64], sample_rate: u32) -> std::io::Result<()> {
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("ir.wav");
    let tmp = path.with_file_name(format!(".{stem}.{}.{seq}.tmp", std::process::id()));
    let slice = [samples];
    if let Err(e) = write_wav_f32(&tmp, &slice, sample_rate) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use crate::tools::measure::run_measurement;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mcp-wav-test").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn parse_f32_wav(bytes: &[u8]) -> (u32, Vec<f32>) {
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let fs = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
        let data_idx = bytes.windows(4).position(|w| w == b"data").expect("missing data chunk");
        let data_len = u32::from_le_bytes(bytes[data_idx + 4..data_idx + 8].try_into().unwrap()) as usize;
        let samples = bytes[data_idx + 8..data_idx + 8 + data_len]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        (fs, samples)
    }

    fn demo_state_with_sweep(dir: &Path) -> ServerState {
        let mut state =
            ServerState::new(ServerConfig { demo_only: true, data_dir: Some(dir.to_path_buf()), ..Default::default() })
                .unwrap();
        run_measurement(
            &mut state,
            &json!({
                "output_id": "demo:simulated-5.1",
                "input_id": "demo:simulated",
                "channels": [0, 1, 3],
                "roles": { "0": "left", "1": "right", "3": "sub" },
                "mode": "fast_tail",
                "position_name": "WAV Test / Spot!",
                "sweep_duration_s": 0.5,
                "level_dbfs": -18.0
            }),
        )
        .unwrap();
        state
    }

    #[test]
    fn exports_calibrated_and_normalized_wav_files() {
        let dir = temp_dir("export");
        let state = demo_state_with_sweep(&dir);

        let raw_dir = dir.join("raw");
        let raw = export_session_wav(&state, &json!({ "output_dir": raw_dir.to_string_lossy() })).unwrap();
        assert_eq!(raw["normalized"], false);
        assert_eq!(raw["file_count"], 3);
        let fs = raw["sample_rate_hz"].as_u64().unwrap() as u32;
        let files = raw["files"].as_array().unwrap();
        assert!(files[0]["path"].as_str().unwrap().contains("WAV_Test_Spot_ch0_left.wav"));
        for f in files {
            assert_eq!(f["applied_gain_db"], 0.0);
            let ch = f["channel"].as_u64().unwrap() as usize;
            let bytes = std::fs::read(f["path"].as_str().unwrap()).unwrap();
            let (wav_fs, samples) = parse_f32_wav(&bytes);
            assert_eq!(wav_fs, fs);
            assert_eq!(samples.len(), f["samples"].as_u64().unwrap() as usize);
            let src = &state.session.positions[0].takes[0].measurement.capture(ch).unwrap().ir;
            assert_eq!(samples.len(), src.len());
            for (a, b) in samples.iter().zip(src.iter()) {
                assert!((*a as f64 - *b).abs() < 1e-6);
            }
        }

        let norm_dir = dir.join("norm");
        let norm = export_session_wav(
            &state,
            &json!({ "output_dir": norm_dir.to_string_lossy(), "normalize": true, "stem": "room/ir" }),
        )
        .unwrap();
        assert_eq!(norm["normalized"], true);
        let target_peak = 10f64.powf(-1.0 / 20.0);
        for f in norm["files"].as_array().unwrap() {
            assert!(f["path"].as_str().unwrap().contains("room_ir_ch"));
            let bytes = std::fs::read(f["path"].as_str().unwrap()).unwrap();
            let (_, samples) = parse_f32_wav(&bytes);
            let peak = samples.iter().map(|s| s.abs() as f64).fold(0.0_f64, f64::max);
            assert!((peak - target_peak).abs() < 1e-4, "expected -1 dBFS peak {target_peak}, got {peak}");
            assert!(f["applied_gain_db"].as_f64().unwrap().abs() > 0.0);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filters_dedupes_and_rejects_invalid_channels() {
        let dir = temp_dir("filter");
        let state = demo_state_with_sweep(&dir);

        let filtered = export_session_wav(&state, &json!({ "channels": [3, 0, 3] })).unwrap();
        assert_eq!(filtered["file_count"], 2);
        let chs: Vec<u64> =
            filtered["files"].as_array().unwrap().iter().map(|f| f["channel"].as_u64().unwrap()).collect();
        assert_eq!(chs, vec![3, 0]);

        assert!(export_session_wav(&state, &json!({ "channels": [] })).is_err());
        assert!(export_session_wav(&state, &json!({ "channels": [2] })).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
