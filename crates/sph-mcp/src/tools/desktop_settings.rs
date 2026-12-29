//! Desktop `settings.json` patching and incremental `run_measurement` live-reload helpers.

use crate::state::ServerState;
use crate::tools::desktop_sync::resolve_desktop_data_dir;
use crate::tools::helpers::{opt_bool, opt_f64, opt_str, parse_crossover_mode, parse_role, parse_stereo_sub_kind};
use crate::tools::live_reload::{dispatch_live_reload_with_options, wait_ms_from_args_with_default};
use serde_json::{json, Map, Value};
use sph_audio::is_demo_id;
use sph_core::channels::Role;
use sph_core::live_reload::{
    self, DesktopSettingsPatch, LiveReloadCommand, SessionTakeDelta, DEFAULT_WAIT_MS, PROTOCOL_VERSION,
};
use sph_core::stereo_sub::StereoSubKind;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Parse an explicit `args["settings"]` object into a [`DesktopSettingsPatch`].
///
/// Accepts both full per-output maps (`{"out-id": [0, 1]}`) and ergonomic flat values
/// (`enabled_channels: [0, 1]`, `roles: {"0": "left"}` or `["left", "right"]`,
/// `stereo_sub: "combined"`) when `output_id` is provided in the patch or via `default_output_id`.
pub fn parse_settings_patch(
    args: &Value,
    default_output_id: Option<&str>,
) -> Result<Option<DesktopSettingsPatch>, String> {
    let Some(raw) = args.get("settings") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let obj = raw.as_object().ok_or("'settings' must be a JSON object")?;
    let mut patch = DesktopSettingsPatch::default();

    if let Some(s) = obj.get("input_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        patch.input_id = Some(s.to_string());
    }
    if let Some(s) = obj.get("output_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        patch.output_id = Some(s.to_string());
    }

    let target_out = patch.output_id.as_deref().or(default_output_id);

    if let Some(v) = obj.get("enabled_channels").filter(|v| !v.is_null()) {
        patch.enabled_channels = Some(parse_enabled_channels(v, target_out)?);
    }
    if let Some(v) = obj.get("roles").filter(|v| !v.is_null()) {
        patch.roles = Some(parse_roles_map(v, target_out)?);
    }
    if let Some(v) = obj.get("stereo_sub").filter(|v| !v.is_null()) {
        patch.stereo_sub = Some(parse_stereo_sub_map(v, target_out)?);
    }
    if let Some(v) = obj.get("crossover_hz") {
        if v.is_null() {
            patch.crossover_hz = Some(0);
        } else if let Some(hz) = v.as_f64().filter(|n| n.is_finite()) {
            let rounded = hz.round() as i32;
            patch.crossover_hz = Some(if rounded <= 0 { 0 } else { rounded.clamp(30, 200) });
        } else {
            return Err("settings.crossover_hz must be a number (30..=200, or 0/null for in-chain)".into());
        }
    }
    if let Some(v) = obj.get("crossover_auto").and_then(Value::as_bool) {
        patch.crossover_auto = Some(v);
    }
    if let Some(s) = obj.get("crossover_mode").and_then(Value::as_str) {
        patch.crossover_mode = Some(parse_crossover_mode(Some(s))?);
    }
    if let Some(v) = obj.get("bass_shelf_db").and_then(Value::as_f64).filter(|n| n.is_finite()) {
        patch.bass_shelf_db = Some(v.round().clamp(0.0, 10.0) as i32);
    }

    Ok((!patch.is_empty()).then_some(patch))
}

/// Build a [`DesktopSettingsPatch`] from MCP's active hardware profile and room layout defaults.
pub fn build_settings_patch_from_state(state: &ServerState) -> DesktopSettingsPatch {
    let mut patch = DesktopSettingsPatch::default();
    if let Some(ref hw) = state.hardware {
        patch.input_id = hw.routing.input_id.clone();
        patch.output_id = hw.routing.output_id.clone();
        if let Some(ref out_id) = hw.routing.output_id {
            if let Some(ref chs) = hw.routing.channels {
                if !chs.is_empty() {
                    patch.enabled_channels = Some(BTreeMap::from([(out_id.clone(), chs.clone())]));
                }
            }
            if let Some(ref rmap) = hw.routing.roles {
                let mut parsed = BTreeMap::new();
                for (k, v) in rmap {
                    if let (Ok(ch), Ok(role)) = (k.parse::<usize>(), parse_role(v)) {
                        parsed.insert(ch, role);
                    }
                }
                if !parsed.is_empty() {
                    patch.roles = Some(BTreeMap::from([(out_id.clone(), parsed)]));
                }
            }
        }
        if hw.crossover_in_hardware == Some(true) {
            patch.crossover_hz = Some(0);
            patch.crossover_auto = Some(false);
        } else if let Some(hz) = hw.default_crossover_hz.filter(|v| v.is_finite() && *v > 0.0) {
            patch.crossover_hz = Some(hz.round().clamp(30.0, 200.0) as i32);
        }
    }
    if patch.crossover_hz.is_none() && state.layout.crossover_hz.is_finite() && state.layout.crossover_hz > 0.0 {
        patch.crossover_hz = Some(state.layout.crossover_hz.round().clamp(30.0, 200.0) as i32);
    }
    if state.layout.bass_shelf_db.is_finite() {
        patch.bass_shelf_db = Some(state.layout.bass_shelf_db.round().clamp(0.0, 10.0) as i32);
    }
    patch
}

/// Build a [`DesktopSettingsPatch`] mirroring the I/O, channels, roles, shared-sub mode, and any
/// explicit crossover/shelf parameters used in a `run_measurement` call.
pub fn build_settings_patch_from_measurement(
    args: &Value,
    input_id: &str,
    output_id: &str,
    channels: &[usize],
    roles: &[Role],
    stereo_sub: StereoSubKind,
) -> Result<DesktopSettingsPatch, String> {
    let mut role_map = BTreeMap::new();
    for (ch, role) in roles.iter().enumerate() {
        role_map.insert(ch, *role);
    }

    let mut patch = DesktopSettingsPatch {
        input_id: Some(input_id.to_string()),
        output_id: Some(output_id.to_string()),
        enabled_channels: (!channels.is_empty()).then(|| BTreeMap::from([(output_id.to_string(), channels.to_vec())])),
        roles: (!role_map.is_empty()).then(|| BTreeMap::from([(output_id.to_string(), role_map)])),
        stereo_sub: Some(BTreeMap::from([(output_id.to_string(), stereo_sub)])),
        ..Default::default()
    };

    if let Some(v) = args.get("crossover_hz") {
        if v.is_null() {
            patch.crossover_hz = Some(0);
            patch.crossover_auto = Some(false);
        } else if let Some(hz) = v.as_f64().filter(|n| n.is_finite()) {
            let rounded = hz.round() as i32;
            patch.crossover_hz = Some(if rounded <= 0 { 0 } else { rounded.clamp(30, 200) });
        }
    }
    if let Some(auto) = args.get("crossover_auto").and_then(Value::as_bool) {
        patch.crossover_auto = Some(auto);
    }
    if let Some(mode) = opt_str(args, "crossover_mode") {
        patch.crossover_mode = Some(parse_crossover_mode(Some(mode))?);
    }
    if let Some(db) = opt_f64(args, "bass_shelf_db") {
        patch.bass_shelf_db = Some(db.round().clamp(0.0, 10.0) as i32);
    }
    if let Some(extra) = parse_settings_patch(args, Some(output_id))? {
        patch.merge_from(extra);
    }
    Ok(patch)
}

/// Atomically patch `settings.json` in `dir`, updating only the fields set in `patch` while
/// preserving all other desktop preferences (theme, window geometry, SPL offsets, etc.).
pub fn write_settings_json_patch(dir: &Path, patch: &DesktopSettingsPatch) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create '{}': {e}", dir.display()))?;
    let p = dir.join("settings.json");
    let mut root = if p.is_file() {
        std::fs::read_to_string(&p)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(raw.trim_start_matches('\u{FEFF}')).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| Value::Object(Map::new()))
    } else {
        Value::Object(Map::new())
    };

    let obj = root.as_object_mut().expect("root is an object");
    if let Some(ref v) = patch.input_id {
        obj.insert("input_id".into(), json!(v));
    }
    if let Some(ref v) = patch.output_id {
        obj.insert("output_id".into(), json!(v));
    }
    if let Some(ref map) = patch.enabled_channels {
        let target = ensure_object_field(obj, "enabled_channels");
        for (out_id, chs) in map {
            target.insert(out_id.clone(), json!(chs));
        }
    }
    if let Some(ref map) = patch.roles {
        let target = ensure_object_field(obj, "roles");
        for (out_id, rmap) in map {
            let mut inner = Map::new();
            for (ch, role) in rmap {
                inner.insert(ch.to_string(), serde_json::to_value(role).map_err(|e| e.to_string())?);
            }
            target.insert(out_id.clone(), Value::Object(inner));
        }
    }
    if let Some(ref map) = patch.stereo_sub {
        let target = ensure_object_field(obj, "stereo_sub");
        for (out_id, kind) in map {
            target.insert(out_id.clone(), serde_json::to_value(kind).map_err(|e| e.to_string())?);
        }
    }
    if let Some(hz) = patch.crossover_hz {
        obj.insert("crossover_hz".into(), json!(hz));
        if hz <= 0 {
            obj.insert("crossover_index".into(), json!(0));
            obj.insert("crossover_auto".into(), json!(false));
        }
    }
    if let Some(auto) = patch.crossover_auto {
        obj.insert("crossover_auto".into(), json!(auto));
    }
    if let Some(mode) = patch.crossover_mode {
        obj.insert("crossover_mode".into(), serde_json::to_value(mode).map_err(|e| e.to_string())?);
    }
    if let Some(db) = patch.bass_shelf_db {
        obj.insert("bass_shelf_db".into(), json!(db.clamp(0, 10)));
    }

    live_reload::atomic_write_json(&p, &root).map_err(|e| format!("write settings.json: {e}"))?;
    Ok(p)
}

pub struct MeasurementLiveSyncParams<'a> {
    pub pos_idx: usize,
    pub take_idx: usize,
    pub is_new_position: bool,
    pub input_id: &'a str,
    pub output_id: &'a str,
    pub channels: &'a [usize],
    pub roles: &'a [Role],
    pub stereo_sub: StereoSubKind,
    pub planner_updated: bool,
    pub fallback_session_path: Option<PathBuf>,
}

/// Automatically send a lightweight incremental take delta (plus optional mirrored settings and
/// planner flag) to the running SweepSpot desktop app at the end of `run_measurement`.
pub fn sync_measurement_to_desktop(
    state: &ServerState,
    args: &Value,
    params: MeasurementLiveSyncParams<'_>,
) -> Result<Option<Value>, String> {
    let explicit_flag = args.get("live_reload").and_then(Value::as_bool);
    if explicit_flag == Some(false) {
        return Ok(None);
    }

    let explicit_dir = opt_str(args, "data_dir");
    let dir = resolve_desktop_data_dir(state, explicit_dir).or_else(|| state.desktop_data_dir.clone());
    let presence = dir.as_deref().and_then(live_reload::read_live_app);

    let Some(presence) = presence else {
        if explicit_flag == Some(true) {
            return Ok(Some(json!({
                "app_running": false,
                "live_reloaded": false,
                "in_progress": false,
                "timed_out": false,
                "data_dir": dir,
                "ack": Value::Null,
                "hint": "SweepSpot desktop app is not currently running; measurement saved in MCP session.",
            })));
        }
        return Ok(None);
    };

    let target_dir = if presence.data_dir.is_dir() {
        presence.data_dir.clone()
    } else {
        dir.unwrap_or_else(|| presence.data_dir.clone())
    };

    let is_demo = is_demo_id(params.output_id) && is_demo_id(params.input_id);
    let is_demo_target = is_demo || presence.demo_session;
    let sync_settings = args.get("sync_settings").and_then(Value::as_bool).unwrap_or(!is_demo || presence.demo_session);
    let fallback_session_path = match params.fallback_session_path {
        Some(p) => Some(p),
        None => crate::tools::session_sync::persist_desktop_autosave(state, &target_dir, is_demo_target).ok(),
    };

    let settings_patch = if sync_settings {
        let patch = build_settings_patch_from_measurement(
            args,
            params.input_id,
            params.output_id,
            params.channels,
            params.roles,
            params.stereo_sub,
        )?;
        if !patch.is_empty() {
            write_settings_json_patch(&target_dir, &patch)?;
            Some(patch)
        } else {
            None
        }
    } else {
        None
    };

    let pos = state.position(params.pos_idx)?;
    let take = pos.takes.get(params.take_idx).ok_or_else(|| format!("take index {} out of range", params.take_idx))?;

    let delta = SessionTakeDelta {
        version: PROTOCOL_VERSION,
        position_index: params.pos_idx,
        position_name: pos.name.clone(),
        note: pos.note.clone(),
        is_new_position: params.is_new_position,
        expected_total_positions: state.session.positions.len(),
        expected_position_takes: pos.takes.len(),
        next_position: state.session.next_position,
        take: take.clone(),
        calibration: state.active_calibration().cloned(),
        geometry: state.session.geometry.clone(),
        fallback_session_path,
    };

    let delta_path = live_reload::write_take_delta(&target_dir, &delta)?;
    let wait_ms = wait_ms_from_args_with_default(args, DEFAULT_WAIT_MS);
    let wait_for_complete = opt_bool(args, "wait_for_complete", true);
    let cmd = LiveReloadCommand::AppendTakeDelta {
        delta_path: delta_path.clone(),
        planner: params.planner_updated,
        settings: settings_patch,
        switch_tab: opt_bool(args, "switch_tab", true),
    };
    let outcome = dispatch_live_reload_with_options(Some(&target_dir), cmd, wait_ms, wait_for_complete)?;
    if outcome.timed_out {
        let _ = std::fs::remove_file(&delta_path);
    }
    Ok(Some(outcome.to_json()))
}

fn ensure_object_field<'a>(obj: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    if !obj.get(key).is_some_and(Value::is_object) {
        obj.insert(key.to_string(), Value::Object(Map::new()));
    }
    obj.get_mut(key).and_then(Value::as_object_mut).expect("inserted object")
}

fn parse_enabled_channels(v: &Value, default_output: Option<&str>) -> Result<BTreeMap<String, Vec<usize>>, String> {
    if let Some(arr) = v.as_array() {
        let out_id = default_output
            .ok_or("settings.enabled_channels array requires settings.output_id (or active hardware output_id)")?;
        let chs = parse_usize_vec(arr, "settings.enabled_channels")?;
        return Ok(BTreeMap::from([(out_id.to_string(), chs)]));
    }
    let obj = v.as_object().ok_or("settings.enabled_channels must be an array or {output_id: [channels]} map")?;
    let mut out = BTreeMap::new();
    for (k, val) in obj {
        let arr = val.as_array().ok_or_else(|| format!("settings.enabled_channels['{k}'] must be an array"))?;
        out.insert(k.clone(), parse_usize_vec(arr, &format!("settings.enabled_channels['{k}']"))?);
    }
    Ok(out)
}

fn parse_usize_vec(arr: &[Value], field: &str) -> Result<Vec<usize>, String> {
    arr.iter()
        .map(|x| x.as_u64().map(|n| n as usize).ok_or_else(|| format!("{field} entries must be non-negative integers")))
        .collect()
}

fn parse_roles_map(v: &Value, default_output: Option<&str>) -> Result<BTreeMap<String, BTreeMap<usize, Role>>, String> {
    if let Some(arr) = v.as_array() {
        let out_id =
            default_output.ok_or("settings.roles array requires settings.output_id (or active hardware output_id)")?;
        let mut inner = BTreeMap::new();
        for (i, item) in arr.iter().enumerate() {
            let s = item.as_str().ok_or("settings.roles array elements must be role strings")?;
            inner.insert(i, parse_role(s)?);
        }
        return Ok(BTreeMap::from([(out_id.to_string(), inner)]));
    }
    let obj =
        v.as_object().ok_or("settings.roles must be an array, {channel: role}, or {output_id: {channel: role}}")?;
    if obj.is_empty() {
        return Ok(BTreeMap::new());
    }
    let flat = obj.values().all(Value::is_string);
    if flat {
        let out_id = default_output
            .ok_or("flat settings.roles map requires settings.output_id (or active hardware output_id)")?;
        let mut inner = BTreeMap::new();
        for (k, val) in obj {
            let ch = k.parse::<usize>().map_err(|_| format!("invalid channel index '{k}' in settings.roles"))?;
            let role = parse_role(val.as_str().unwrap_or(""))?;
            inner.insert(ch, role);
        }
        return Ok(BTreeMap::from([(out_id.to_string(), inner)]));
    }
    let mut out = BTreeMap::new();
    for (out_id, val) in obj {
        let inner_obj = val.as_object().ok_or_else(|| format!("settings.roles['{out_id}'] must be an object"))?;
        let mut inner = BTreeMap::new();
        for (k, rval) in inner_obj {
            let ch =
                k.parse::<usize>().map_err(|_| format!("invalid channel index '{k}' in settings.roles['{out_id}']"))?;
            let role = parse_role(rval.as_str().ok_or("role value must be a string")?)?;
            inner.insert(ch, role);
        }
        out.insert(out_id.clone(), inner);
    }
    Ok(out)
}

fn parse_stereo_sub_map(v: &Value, default_output: Option<&str>) -> Result<BTreeMap<String, StereoSubKind>, String> {
    if let Some(s) = v.as_str() {
        let out_id = default_output
            .ok_or("settings.stereo_sub string requires settings.output_id (or active hardware output_id)")?;
        return Ok(BTreeMap::from([(out_id.to_string(), parse_stereo_sub_kind(Some(s))?)]));
    }
    let obj = v.as_object().ok_or("settings.stereo_sub must be a string or {output_id: mode} map")?;
    let mut out = BTreeMap::new();
    for (out_id, val) in obj {
        let s = val.as_str().ok_or_else(|| format!("settings.stereo_sub['{out_id}'] must be a string"))?;
        out.insert(out_id.clone(), parse_stereo_sub_kind(Some(s))?);
    }
    Ok(out)
}
