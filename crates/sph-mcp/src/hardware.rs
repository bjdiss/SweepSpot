//! Universal, hardware-agnostic user rig profile (`hardware_profile_manage`).
//!
//! Allows any user (or AI client) to declare their speakers, subwoofers, DSP platform,
//! PEQ/FIR/delay/polarity capabilities, and default audio device routing at runtime so
//! `run_measurement`, `solve_eq`, `export_eq`, and the 3D Room Planner adapt automatically
//! without hardcoding any specific hardware brand or setup.

use crate::state::ServerState;
use crate::tools::helpers::{default_roles_map, opt_bool, opt_str, parse_role};
use crate::tools::live_reload::{attach_live_reload, maybe_live_reload_file};
use crate::tools::schemas::tool_def;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sph_core::calibration::Calibration;
use sph_core::channels::Role;
use sph_core::eq::export::PipeWireExportOptions;
use sph_core::eq::{EqConfig, EqMode};
use sph_core::live_reload::LiveFileKind;
use sph_core::planner::{Layout, SpeakerKind};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Universal description of the user's playback & measurement hardware.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwareProfile {
    pub name: Option<String>,
    pub description: Option<String>,
    /// Preferred DSP target: `pipewire`, `camilladsp`, `equalizer_apo`, `minidsp`,
    /// `rew`, `fir_wav`, `peq_summary`, `avr`, `plate_amp`, or `other`.
    pub dsp_target: Option<String>,
    pub sample_rate_hz: Option<f64>,
    /// Strict maximum PEQ points supported by the user's DSP (e.g. 3 for a sub plate amp, 5-10 for an AVR).
    pub peq_band_limit: Option<usize>,
    pub supports_fir: Option<bool>,
    pub max_fir_taps: Option<usize>,
    pub supports_mimo: Option<bool>,
    pub supports_delay: Option<bool>,
    pub max_delay_ms: Option<f64>,
    pub supports_polarity_invert: Option<bool>,
    pub supports_continuous_phase: Option<bool>,
    /// True if crossover is handled downstream in an AVR, integrated amp, or subwoofer plate amp.
    pub crossover_in_hardware: Option<bool>,
    pub default_crossover_hz: Option<f64>,
    pub speakers: Vec<SpeakerSpec>,
    pub routing: AudioRoutingProfile,
    pub notes: Option<String>,
}

/// Optional physical & acoustic metadata for one speaker or subwoofer in the user's rig.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeakerSpec {
    pub channel: Option<usize>,
    pub role: String,
    pub label: Option<String>,
    /// `stand_mount` / `bookshelf` / `monitor` or `tower` / `floorstander` (ignored for subs).
    pub kind: Option<String>,
    pub f3_low_hz: Option<f64>,
    pub f3_high_hz: Option<f64>,
    pub cabinet_w_m: Option<f64>,
    pub cabinet_d_m: Option<f64>,
    pub cabinet_h_m: Option<f64>,
    pub woofer_z_m: Option<f64>,
    pub notes: Option<String>,
}

/// Optional default OS audio routing & DSP export options for this rig.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioRoutingProfile {
    pub input_id: Option<String>,
    pub output_id: Option<String>,
    pub calibration_path: Option<String>,
    pub channels: Option<Vec<usize>>,
    pub roles: Option<BTreeMap<String, String>>,
    pub pipewire_options: Option<PipeWireExportOptions>,
}

impl HardwareProfile {
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read hardware profile '{}': {e}", path.display()))?;
        serde_json::from_str(&raw).map_err(|e| format!("invalid hardware profile JSON in '{}': {e}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("could not create directory '{}': {e}", parent.display()))?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|e| format!("serialize hardware profile: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body).map_err(|e| format!("write temp hardware profile '{}': {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("rename hardware profile to '{}': {e}", path.display())
        })
    }

    /// Deep-merge a JSON patch object into this profile.
    pub fn merge_patch(&mut self, patch: &Value) -> Result<(), String> {
        let mut base = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        deep_merge(&mut base, patch);
        *self = serde_json::from_value(base).map_err(|e| format!("invalid hardware profile patch: {e}"))?;
        Ok(())
    }

    /// Map `dsp_target` to a concrete `export_eq` format name when set.
    pub fn default_export_format(&self) -> Option<&'static str> {
        let raw = self.dsp_target.as_deref()?.trim().to_ascii_lowercase().replace('-', "_");
        match raw.as_str() {
            "pipewire" => Some("pipewire"),
            "camilladsp" | "camilla" => Some("camilladsp"),
            "equalizer_apo" | "apo" | "eqapo" => Some("equalizer_apo"),
            "minidsp" => Some("minidsp"),
            "rew" | "rew_peq" => Some("rew"),
            "fir_wav" | "wav" | "convolver" => Some("fir_wav"),
            "peq_summary" | "summary" | "avr" | "plate_amp" | "hardware_peq" | "streamer" | "other" => {
                Some("peq_summary")
            }
            _ => None,
        }
    }

    /// Non-blocking capability warnings when an EQ solve exceeds declared hardware limits.
    pub fn eq_capability_warnings(&self, cfg: &EqConfig) -> Vec<String> {
        let mut out = Vec::new();
        if matches!(cfg.mode, EqMode::MixedPhase | EqMode::MimoArt) && self.supports_fir == Some(false) {
            out.push(format!(
                "Hardware profile '{}' marks supports_fir=false, but mode '{}' requires FIR convolution. Consider mode='auto_peq' or 'mso'.",
                self.name.as_deref().unwrap_or("active"),
                cfg.mode.label()
            ));
        }
        if cfg.mode == EqMode::MimoArt && self.supports_mimo == Some(false) {
            out.push("Hardware profile marks supports_mimo=false; MIMO ART cross-channel FIR requires a matrix convolver (e.g. PipeWire convolver or CamillaDSP).".into());
        }
        if let Some(max_taps) = self.max_fir_taps {
            if matches!(cfg.mode, EqMode::MixedPhase | EqMode::MimoArt) && max_taps < 1024 {
                out.push(format!(
                    "Hardware profile max_fir_taps ({max_taps}) is below the minimum 1024 taps required for FIR convolution."
                ));
            } else if matches!(cfg.mode, EqMode::MixedPhase | EqMode::MimoArt) && cfg.fir_taps > max_taps {
                out.push(format!(
                    "Requested fir_taps ({}) exceeds hardware profile max_fir_taps ({max_taps}).",
                    cfg.fir_taps
                ));
            }
        }
        out
    }

    /// Apply declared speaker cabinet dimensions, speaker kind, woofer height, and crossover to the planner layout.
    pub fn apply_to_layout(&self, layout: &mut Layout) -> usize {
        let mut updated = 0usize;
        if let Some(xo) = self.default_crossover_hz.filter(|v| v.is_finite() && (20.0..=250.0).contains(v)) {
            layout.crossover_hz = xo;
        }
        let mut used_indices = Vec::new();
        for spec in &self.speakers {
            let Ok(role) = parse_role(&spec.role) else {
                continue;
            };
            let Some((idx, sp)) =
                layout.speakers.iter_mut().enumerate().find(|(i, s)| s.role == role && !used_indices.contains(i))
            else {
                continue;
            };
            used_indices.push(idx);
            if let Some(ref kind_str) = spec.kind {
                let k = kind_str.to_ascii_lowercase();
                if matches!(k.as_str(), "tower" | "floorstander" | "floorstanding") {
                    sp.kind = SpeakerKind::Tower;
                } else if matches!(k.as_str(), "stand_mount" | "standmount" | "bookshelf" | "monitor") {
                    sp.kind = SpeakerKind::StandMount;
                }
            }
            if let Some(d) = spec.cabinet_d_m.filter(|v| v.is_finite() && *v > 0.04) {
                sp.cabinet_m = d.clamp(0.05, 1.5);
            }
            if let Some(w) = spec.cabinet_w_m.filter(|v| v.is_finite() && *v > 0.04) {
                sp.cabinet_w_m = Some(w.clamp(0.05, 1.5));
            }
            if let Some(h) = spec.cabinet_h_m.filter(|v| v.is_finite() && *v > 0.04) {
                sp.cabinet_h_m = Some(h.clamp(0.05, 2.5));
            }
            if let Some(wz) = spec.woofer_z_m.filter(|v| v.is_finite() && *v > 0.04) {
                sp.woofer_z = wz.clamp(0.05, 2.5);
            }
            updated += 1;
        }
        updated
    }

    /// Clean, brand-neutral starter JSON template users can fill out for any rig.
    pub fn template_json() -> Value {
        json!({
            "name": "My Stereo + Sub System",
            "description": "Replace with your speakers, subwoofer(s), DAC/AVR, and DSP capabilities",
            "dsp_target": "equalizer_apo",
            "sample_rate_hz": 48000,
            "peq_band_limit": 10,
            "supports_fir": false,
            "max_fir_taps": null,
            "supports_mimo": false,
            "supports_delay": true,
            "max_delay_ms": 20.0,
            "supports_polarity_invert": true,
            "supports_continuous_phase": false,
            "crossover_in_hardware": true,
            "default_crossover_hz": 80.0,
            "speakers": [
                {
                    "channel": 0,
                    "role": "left",
                    "label": "Left Main",
                    "kind": "stand_mount",
                    "f3_low_hz": 55.0,
                    "cabinet_w_m": 0.20,
                    "cabinet_d_m": 0.28,
                    "cabinet_h_m": 0.35
                },
                {
                    "channel": 1,
                    "role": "right",
                    "label": "Right Main",
                    "kind": "stand_mount",
                    "f3_low_hz": 55.0,
                    "cabinet_w_m": 0.20,
                    "cabinet_d_m": 0.28,
                    "cabinet_h_m": 0.35
                },
                {
                    "channel": 2,
                    "role": "sub",
                    "label": "Subwoofer 1",
                    "f3_low_hz": 24.0,
                    "cabinet_w_m": 0.36,
                    "cabinet_d_m": 0.38,
                    "cabinet_h_m": 0.38
                }
            ],
            "routing": {
                "input_id": null,
                "output_id": null,
                "calibration_path": null,
                "channels": null,
                "roles": { "0": "left", "1": "right", "2": "sub" }
            },
            "notes": "Any extra details (e.g. sealed vs ported mains, AVR room correction off, sub low-pass set to LFE/bypass)."
        })
    }
}

fn deep_merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                deep_merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// Resolve output/input device IDs, falling back to hardware profile routing defaults when omitted.
pub fn resolve_io_ids(hw: Option<&HardwareProfile>, args: &Value, default_id: &str) -> (String, String) {
    let out = opt_str(args, "output_id")
        .or_else(|| hw.and_then(|h| h.routing.output_id.as_deref()))
        .unwrap_or(default_id)
        .to_string();
    let inp = opt_str(args, "input_id")
        .or_else(|| hw.and_then(|h| h.routing.input_id.as_deref()))
        .unwrap_or(default_id)
        .to_string();
    (out, inp)
}

/// Resolve channels & roles for measurement, falling back to hardware profile routing when omitted.
pub fn resolve_channels_and_roles(
    hw: Option<&HardwareProfile>,
    args: &Value,
    total_ch: usize,
) -> Result<(Vec<usize>, Vec<Role>), String> {
    let roles_val = if args.get("roles").is_some() {
        args.get("roles").cloned()
    } else {
        hw.and_then(|h| h.routing.roles.as_ref()).and_then(|m| serde_json::to_value(m).ok())
    };
    let roles = default_roles_map(total_ch, roles_val.as_ref())?;

    let channels: Vec<usize> = match args.get("channels").and_then(Value::as_array) {
        Some(arr) => {
            let list: Vec<usize> = arr.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect();
            if list.is_empty() {
                return Err("channels array must not be empty".into());
            }
            list
        }
        None => match hw.and_then(|h| h.routing.channels.as_ref()).filter(|v| !v.is_empty()) {
            Some(list) => list.clone(),
            None => (0..total_ch).collect(),
        },
    };
    for &ch in &channels {
        if ch >= total_ch {
            return Err(format!("channel {ch} out of range for device with {total_ch} channels"));
        }
    }
    Ok((channels, roles))
}

/// Apply hardware profile defaults onto an [`EqConfig`] for any fields the caller did not specify explicitly.
pub fn apply_hardware_eq_defaults(hw: &HardwareProfile, args: &Value, cfg: &mut EqConfig) {
    if args.get("peq_point_limit").is_none() {
        if let Some(limit) = hw.peq_band_limit {
            cfg.peq_point_limit = Some(limit.clamp(1, 16));
        }
    }
    if args.get("fir_taps").is_none() {
        if let Some(max_taps) = hw.max_fir_taps {
            let capped = if max_taps < 1024 { max_taps } else { 1usize << max_taps.min(32_768).ilog2() };
            if cfg.fir_taps > capped {
                cfg.fir_taps = capped;
            }
        }
    }
}

pub fn tool_schema() -> Value {
    tool_def(
        "hardware_profile_manage",
        "Manage a universal, hardware-agnostic rig profile describing the user's speakers, subwoofers, DSP platform (PipeWire, CamillaDSP, EqualizerAPO, miniDSP, REW, AVR, plate amp, etc.), PEQ/FIR/delay capabilities, and default audio device routing. Automatically provides safe defaults to run_measurement, solve_eq, export_eq, and the 3D Room Planner.",
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["get", "set", "update", "load", "save", "clear", "apply_to_planner", "template"],
                    "description": "Operation to perform on the active hardware profile."
                },
                "profile": {
                    "type": "object",
                    "description": "HardwareProfile JSON object (full replacement for action='set', partial merge patch for action='update')."
                },
                "path": {
                    "type": "string",
                    "description": "File path to a hardware profile .json file (for action='load' or 'save')."
                },
                "auto_load_calibration": {
                    "type": "boolean",
                    "description": "If routing.calibration_path is set and exists on disk, load it automatically (default true)."
                },
                "apply_to_planner": {
                    "type": "boolean",
                    "description": "Also apply speaker cabinet sizes/kinds and default_crossover_hz to the active room layout (default false)."
                },
                "live_reload": {
                    "type": "boolean",
                    "description": "For action='load' or 'save', live-reload this hardware profile into the running SweepSpot desktop app without restarting (default false)."
                },
                "switch_tab": {
                    "type": "boolean",
                    "description": "When live_reload=true, switch the running desktop app to the MCP tab (default false)."
                }
            },
            "required": ["action"]
        }),
        false,
        false,
        true,
    )
}

pub fn hardware_profile_manage(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").ok_or("hardware_profile_manage requires 'action'")?;
    let auto_cal = opt_bool(args, "auto_load_calibration", true);
    let also_planner = opt_bool(args, "apply_to_planner", false);

    match action {
        "template" => Ok(json!({
            "action": "template",
            "template": HardwareProfile::template_json(),
            "hint": "Customize this JSON for any audio setup and pass it to hardware_profile_manage with action='set', or save it and launch sweepspot-mcp --hardware <path>."
        })),
        "get" => Ok(json!({
            "loaded": state.hardware.is_some(),
            "path": state.hardware_path,
            "profile": state.hardware,
        })),
        "clear" => {
            state.hardware = None;
            state.hardware_path = None;
            Ok(json!({ "cleared": true }))
        }
        "set" => {
            let raw = args.get("profile").ok_or("action='set' requires 'profile' object")?;
            let profile: HardwareProfile =
                serde_json::from_value(raw.clone()).map_err(|e| format!("invalid hardware profile: {e}"))?;
            state.hardware = Some(profile);
            finish_profile_update(state, args, auto_cal, also_planner, also_planner)
        }
        "update" => {
            let patch = args.get("profile").ok_or("action='update' requires 'profile' patch object")?;
            let profile = state.hardware.get_or_insert_with(HardwareProfile::default);
            profile.merge_patch(patch)?;
            finish_profile_update(state, args, auto_cal, also_planner, also_planner)
        }
        "load" => {
            let path = PathBuf::from(opt_str(args, "path").ok_or("action='load' requires 'path'")?);
            let profile = HardwareProfile::load(&path)?;
            state.hardware = Some(profile);
            state.hardware_path = Some(path.clone());
            let mut out = finish_profile_update(state, args, auto_cal, also_planner, false)?;
            let live = maybe_live_reload_file(state, args, &path, LiveFileKind::HardwareProfile, false)?;
            if also_planner {
                let layout_live = crate::tools::live_reload::sync_modified_layout_to_desktop(state, args)?;
                if let (Some(info), Some(obj)) = (layout_live, out.as_object_mut()) {
                    obj.insert("desktop_layout_live_reload".into(), info);
                }
            }
            Ok(attach_live_reload(out, live))
        }
        "save" => {
            let profile = state
                .hardware
                .as_ref()
                .ok_or("no active hardware profile to save; call action='set' first")?;
            let path = opt_str(args, "path")
                .map(PathBuf::from)
                .or_else(|| state.hardware_path.clone())
                .ok_or("action='save' requires 'path' (no bound hardware profile path)")?;
            profile.save(&path)?;
            state.hardware_path = Some(path.clone());
            let live = maybe_live_reload_file(state, args, &path, LiveFileKind::HardwareProfile, false)?;
            Ok(attach_live_reload(json!({ "saved": true, "path": path }), live))
        }
        "apply_to_planner" => {
            if state.hardware.is_none() {
                return Err("no active hardware profile loaded".into());
            }
            crate::tools::live_reload::ensure_desktop_layout_handover(state, args);
            let prev = state.layout.clone();
            let updated = state.hardware.as_ref().map(|hw| hw.apply_to_layout(&mut state.layout)).unwrap_or(0);
            if state.layout != prev {
                let after = std::mem::replace(&mut state.layout, prev);
                state.push_layout_undo();
                state.layout = after;
            }
            let live = crate::tools::live_reload::sync_modified_layout_to_desktop(state, args)?;
            Ok(attach_live_reload(
                json!({
                    "applied": true,
                    "speakers_updated": updated,
                    "crossover_hz": state.layout.crossover_hz,
                }),
                live,
            ))
        }
        other => Err(format!(
            "unknown hardware_profile_manage action '{other}' (expected get, set, update, load, save, clear, apply_to_planner, template)"
        )),
    }
}

fn finish_profile_update(
    state: &mut ServerState,
    args: &Value,
    auto_cal: bool,
    also_planner: bool,
    sync_planner_live: bool,
) -> Result<Value, String> {
    let mut warnings = Vec::new();
    let mut cal_loaded = false;
    if auto_cal {
        if let Some(cal_path) = state
            .hardware
            .as_ref()
            .and_then(|h| h.routing.calibration_path.as_deref())
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
        {
            match Calibration::load(&cal_path) {
                Ok(cal) => {
                    state.calibration = Some(cal);
                    state.calibration_path = Some(cal_path);
                    cal_loaded = true;
                }
                Err(e) => warnings.push(format!("could not auto-load routing.calibration_path: {e}")),
            }
        }
    }
    let mut layout_live = None;
    let planner_updated = if also_planner {
        crate::tools::live_reload::ensure_desktop_layout_handover(state, args);
        let prev = state.layout.clone();
        let n = state.hardware.as_ref().map(|hw| hw.apply_to_layout(&mut state.layout)).unwrap_or(0);
        if state.layout != prev {
            let after = std::mem::replace(&mut state.layout, prev);
            state.push_layout_undo();
            state.layout = after;
            if sync_planner_live {
                layout_live = crate::tools::live_reload::sync_modified_layout_to_desktop(state, args)?;
            }
        }
        n
    } else {
        0
    };
    Ok(attach_live_reload(
        json!({
            "loaded": true,
            "path": state.hardware_path,
            "calibration_auto_loaded": cal_loaded,
            "planner_speakers_updated": planner_updated,
            "warnings": warnings,
            "profile": state.hardware,
        }),
        layout_live,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp10_apply_hardware_eq_defaults_rounds_max_fir_taps_down() {
        for (limit, expected) in [(3000, 2048), (6000, 4096), (4096, 4096), (512, 512)] {
            let hw = HardwareProfile { max_fir_taps: Some(limit), ..Default::default() };
            let mut cfg = EqConfig { mode: EqMode::MixedPhase, fir_taps: 8192, ..Default::default() };
            apply_hardware_eq_defaults(&hw, &json!({}), &mut cfg);
            assert_eq!(cfg.fir_taps, expected, "limit={limit}");
            assert!(cfg.fir_taps <= limit);
            if limit < 1024 {
                assert!(hw.eq_capability_warnings(&cfg).iter().any(|w| w.contains("1024")));
            }
        }
    }
}
