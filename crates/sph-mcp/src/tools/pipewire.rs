//! Optional Linux PipeWire live inspection, parameter tuning, gain-staging check, and config deployment.
//!
//! On non-Linux platforms, returns a clean unsupported-platform error without failing to compile.

use crate::state::ServerState;
use serde_json::Value;

#[cfg(target_os = "linux")]
pub fn pipewire_control(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    linux::pipewire_control(state, args)
}

#[cfg(not(target_os = "linux"))]
pub fn pipewire_control(_state: &mut ServerState, _args: &Value) -> Result<Value, String> {
    Err("pipewire_control is only supported on Linux with PipeWire installed; use export_eq for cross-platform DSP export".into())
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::safety::round_f64;
    use crate::state::ServerState;
    use crate::tools::helpers::{opt_bool, opt_f64, opt_str, req_str};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::path::{Component, Path, PathBuf};
    use std::process::Command;

    pub fn pipewire_control(state: &mut ServerState, args: &Value) -> Result<Value, String> {
        let action = opt_str(args, "action").unwrap_or("list_sinks_and_sources").to_ascii_lowercase();
        match action.as_str() {
            "list_sinks_and_sources" | "list" => list_nodes(),
            "inspect_filter_node" | "inspect" => inspect_filter_node(req_str(args, "node_name")?),
            "set_params" => {
                if state.config.demo_only {
                    return Err("pipewire_control set_params is blocked in --demo-only mode".into());
                }
                set_filter_params(req_str(args, "node_name")?, args.get("params"))
            }
            "toggle_eq_bypass" => {
                if state.config.demo_only {
                    return Err("pipewire_control toggle_eq_bypass is blocked in --demo-only mode".into());
                }
                toggle_eq_bypass(state, req_str(args, "node_name")?, opt_bool(args, "bypass", true))
            }
            "check_gain_staging" => check_gain_staging(args, false, state.config.demo_only),
            "fix_gain_staging" => check_gain_staging(args, true, state.config.demo_only),
            "deploy_config" => {
                if state.config.demo_only {
                    return Err("pipewire_control deploy_config is blocked in --demo-only mode".into());
                }
                deploy_config(args)
            }
            other => Err(format!(
                "unknown pipewire_control action '{other}' (expected list_sinks_and_sources, inspect_filter_node, set_params, toggle_eq_bypass, check_gain_staging, fix_gain_staging, deploy_config)"
            )),
        }
    }

    fn run_cmd(prog: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(prog).args(args).output().map_err(|e| format!("failed to run '{prog}': {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("'{prog} {}' failed: {err}", args.join(" ")));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn pw_dump() -> Result<Vec<Value>, String> {
        let raw = run_cmd("pw-dump", &[])?;
        serde_json::from_str(&raw).map_err(|e| format!("failed to parse pw-dump JSON: {e}"))
    }

    fn find_node<'a>(objs: &'a [Value], node_name: &str) -> Result<(u64, &'a Value), String> {
        for obj in objs {
            let props = obj.pointer("/info/props");
            if props.and_then(|p| p.get("node.name")).and_then(Value::as_str) == Some(node_name) {
                let id = obj.get("id").and_then(Value::as_u64).ok_or("PipeWire node missing id")?;
                return Ok((id, obj));
            }
        }
        Err(format!("PipeWire node '{node_name}' not found"))
    }

    fn extract_filter_params(node: &Value) -> BTreeMap<String, f64> {
        let mut out = BTreeMap::new();
        let Some(props_arr) = node.pointer("/info/params/Props").and_then(Value::as_array) else {
            return out;
        };
        for entry in props_arr {
            let Some(params) = entry.get("params").and_then(Value::as_array) else { continue };
            for [k_val, v_val] in params.as_chunks::<2>().0 {
                if let (Some(k), Some(v)) = (k_val.as_str(), v_val.as_f64()) {
                    // Filter-chain DSP control ports are always namespaced as "<node>:<Param>";
                    // exclude generic PipeWire stream properties like `channelmix.*` or `resample.*`.
                    if k.contains(':') && v.is_finite() {
                        out.insert(k.to_string(), v);
                    }
                }
            }
        }
        out
    }

    fn list_nodes() -> Result<Value, String> {
        let objs = pw_dump()?;
        let mut sinks = Vec::new();
        let mut sources = Vec::new();
        let mut filter_nodes = Vec::new();

        for obj in &objs {
            if obj.get("type").and_then(Value::as_str) != Some("PipeWire:Interface:Node") {
                continue;
            }
            let Some(props) = obj.pointer("/info/props") else { continue };
            let media_class = props.get("media.class").and_then(Value::as_str).unwrap_or("");
            if media_class != "Audio/Sink" && media_class != "Audio/Source" {
                continue;
            }
            let node_name = props.get("node.name").and_then(Value::as_str).unwrap_or("");
            let desc = props.get("node.description").and_then(Value::as_str).unwrap_or(node_name);
            let id = obj.get("id").and_then(Value::as_u64).unwrap_or(0);
            let params = extract_filter_params(obj);
            let entry = json!({
                "id": id,
                "node_name": node_name,
                "description": desc,
                "media_class": media_class,
                "priority_session": props.get("priority.session"),
                "channels": props.get("audio.channels"),
                "position": props.get("audio.position"),
                "is_filter_chain": !params.is_empty(),
                "param_count": params.len(),
            });
            if !params.is_empty() {
                filter_nodes.push(node_name.to_string());
            }
            if media_class == "Audio/Sink" {
                sinks.push(entry);
            } else {
                sources.push(entry);
            }
        }
        Ok(json!({
            "sinks": sinks,
            "sources": sources,
            "filter_chain_nodes": filter_nodes,
        }))
    }

    fn inspect_filter_node(node_name: &str) -> Result<Value, String> {
        let objs = pw_dump()?;
        let (id, node) = find_node(&objs, node_name)?;
        let params = extract_filter_params(node);
        let rounded: BTreeMap<String, Option<f64>> = params.into_iter().map(|(k, v)| (k, round_f64(v, 6))).collect();
        Ok(json!({
            "id": id,
            "node_name": node_name,
            "description": node.pointer("/info/props/node.description"),
            "param_count": rounded.len(),
            "params": rounded,
        }))
    }

    fn validate_param(key: &str, val: f64) -> Result<(), String> {
        if !val.is_finite() {
            return Err(format!("parameter '{key}' must be finite"));
        }
        if key.contains('"') || key.contains('{') || key.contains('}') || key.contains('\n') {
            return Err(format!("parameter name '{key}' contains forbidden characters"));
        }
        let param_part = key.rsplit(':').next().unwrap_or(key);
        match param_part {
            "Freq" if !(10.0..=22_000.0).contains(&val) => Err(format!("Freq '{key}'={val} outside 10..22000 Hz")),
            "Q" if !(0.1..=30.0).contains(&val) => Err(format!("Q '{key}'={val} outside 0.1..30")),
            "Gain" if !(-36.0..=12.0).contains(&val) => Err(format!("Gain '{key}'={val} dB outside -36..+12 dB")),
            "Delay (s)" if !(0.0..=0.25).contains(&val) => Err(format!("Delay '{key}'={val} s outside 0..0.25 s")),
            p if p.starts_with("Gain ") && val.abs() > 4.0 => {
                Err(format!("linear mixer gain '{key}'={val} exceeds safety cap (+/-4.0, ~+12 dB)"))
            }
            _ => Ok(()),
        }
    }

    fn set_filter_params(node_name: &str, params_val: Option<&Value>) -> Result<Value, String> {
        let map = params_val
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty())
            .ok_or("set_params requires non-empty 'params' object mapping 'node:Param' -> number")?;
        let objs = pw_dump()?;
        let (id, _) = find_node(&objs, node_name)?;
        let mut pairs = Vec::with_capacity(map.len());
        for (k, v) in map {
            let n = v.as_f64().ok_or_else(|| format!("parameter '{k}' must be a number"))?;
            validate_param(k, n)?;
            pairs.push(format!("\"{k}\" {n:.8}"));
        }
        let body = format!("{{ params = [ {} ] }}", pairs.join(" "));
        run_cmd("pw-cli", &["set-param", &id.to_string(), "Props", &body])?;
        Ok(json!({
            "updated": true,
            "id": id,
            "node_name": node_name,
            "params_applied": map,
        }))
    }

    fn toggle_eq_bypass(state: &mut ServerState, node_name: &str, bypass: bool) -> Result<Value, String> {
        let objs = pw_dump()?;
        let (id, node) = find_node(&objs, node_name)?;
        let params = extract_filter_params(node);

        if bypass {
            let mut eq_gains: BTreeMap<String, f64> = BTreeMap::new();
            for (k, v) in &params {
                if let Some(prefix) = k.strip_suffix(":Gain") {
                    // Exclude crossover high-pass / low-pass filters (`hp_*`, `lp_*`) which keep Gain=0.
                    let low = prefix.to_ascii_lowercase();
                    if !low.starts_with("hp_") && !low.starts_with("lp_") && v.abs() > 1e-6 {
                        eq_gains.insert(k.clone(), *v);
                    }
                }
            }
            if eq_gains.is_empty() {
                return Ok(json!({
                    "node_name": node_name,
                    "bypass": true,
                    "changed_count": 0,
                    "note": "No non-zero PEQ/shelf Gain parameters found (EQ may already be bypassed)."
                }));
            }
            let pairs: Vec<String> = eq_gains.keys().map(|k| format!("\"{k}\" 0.0")).collect();
            let body = format!("{{ params = [ {} ] }}", pairs.join(" "));
            run_cmd("pw-cli", &["set-param", &id.to_string(), "Props", &body])?;
            let count = eq_gains.len();
            state.pipewire_bypass_saved.insert(node_name.to_string(), eq_gains);
            Ok(json!({
                "node_name": node_name,
                "bypass": true,
                "changed_count": count,
                "note": "Room EQ bands bypassed live (crossover and delays preserved). Call toggle_eq_bypass with bypass=false to restore."
            }))
        } else {
            let (body, restored_count) = {
                let saved = state.pipewire_bypass_saved.get(node_name).ok_or_else(|| {
                    format!("no saved EQ gains in memory for '{node_name}'; set params explicitly or bypass first")
                })?;
                let pairs: Vec<String> = saved.iter().map(|(k, v)| format!("\"{k}\" {v:.8}")).collect();
                (format!("{{ params = [ {} ] }}", pairs.join(" ")), saved.len())
            };
            run_cmd("pw-cli", &["set-param", &id.to_string(), "Props", &body])?;
            let saved = state.pipewire_bypass_saved.remove(node_name).unwrap_or_default();
            Ok(json!({
                "node_name": node_name,
                "bypass": false,
                "restored_count": restored_count,
                "restored_params": saved,
            }))
        }
    }

    pub(crate) fn parse_sink_volumes_pct(raw: &str) -> Vec<f64> {
        raw.split_whitespace()
            .filter_map(|tok| tok.strip_suffix('%'))
            .filter_map(|num| num.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .collect()
    }

    pub(crate) fn is_sink_muted(raw: &str) -> Option<bool> {
        let low = raw.trim().to_ascii_lowercase();
        let val = low.strip_prefix("mute:").map(str::trim).unwrap_or(&low);
        match val {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        }
    }

    pub(crate) fn validate_config_filename(fname: &str) -> Result<(), String> {
        if fname.is_empty() || fname.contains('/') || fname.contains('\\') || fname == "." || fname == ".." {
            return Err(format!("invalid filename '{fname}': must be a single filename without path separators"));
        }
        let p = Path::new(fname);
        let mut comps = p.components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(_)), None) if p.file_name() == Some(OsStr::new(fname)) => Ok(()),
            _ => Err(format!("invalid filename '{fname}': must be a single filename component")),
        }
    }

    fn default_pipewire_conf_dir() -> Result<PathBuf, String> {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(xdg).join("pipewire").join("pipewire.conf.d"));
        }
        let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or("HOME env var not set")?;
        Ok(PathBuf::from(home).join(".config/pipewire/pipewire.conf.d"))
    }

    pub(crate) fn evaluate_sink_gain_staging(
        name: &str,
        is_internal: bool,
        vol_res: Result<String, String>,
        mute_res: Result<String, String>,
    ) -> (Value, Vec<String>) {
        let mut sink_issues = Vec::new();
        let vol_str = match vol_res {
            Ok(raw) => {
                let t = raw.trim().to_string();
                if t.is_empty() {
                    sink_issues.push(format!("Empty volume output for sink '{name}'"));
                }
                t
            }
            Err(e) => {
                sink_issues.push(format!("Failed to read volume for sink '{name}': {e}"));
                String::new()
            }
        };
        let pcts = parse_sink_volumes_pct(&vol_str);
        let is_100 = !pcts.is_empty() && pcts.iter().all(|&p| (p - 100.0).abs() < 0.5);
        if is_internal && !vol_str.is_empty() && !is_100 {
            sink_issues
                .push(format!("Internal/hardware sink '{name}' is not at 100% (0 dB) on all channels: {vol_str}"));
        }

        let (mute_str, muted) = match mute_res {
            Ok(raw) => {
                let t = raw.trim().to_string();
                if t.is_empty() {
                    sink_issues.push(format!("Empty mute state output for sink '{name}'"));
                }
                let m = is_sink_muted(&t);
                (t, m)
            }
            Err(e) => {
                sink_issues.push(format!("Failed to read mute state for sink '{name}': {e}"));
                (String::new(), None)
            }
        };
        if is_internal && muted == Some(true) {
            sink_issues.push(format!("Internal/hardware sink '{name}' is muted"));
        }

        let entry = json!({
            "node_name": name,
            "role": if is_internal { "internal_or_hardware" } else { "master" },
            "volume_raw": vol_str,
            "channel_volumes_pct": pcts,
            "mute_raw": mute_str,
            "muted": muted,
            "at_100_pct": is_100,
        });
        (entry, sink_issues)
    }

    fn check_gain_staging(args: &Value, apply_fix: bool, demo_only: bool) -> Result<Value, String> {
        if apply_fix && demo_only {
            return Err("fix_gain_staging is blocked in --demo-only mode".into());
        }
        let master = opt_str(args, "master_node");
        let internal: Vec<String> = args
            .get("internal_nodes")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(ToOwned::to_owned).collect())
            .unwrap_or_default();

        let mut report = Vec::new();
        let mut issues = Vec::new();
        let mut targets: Vec<(&str, bool)> = internal.iter().map(|s| (s.as_str(), true)).collect();
        if let Some(m) = master {
            targets.push((m, false));
        }
        for (name, is_internal) in targets {
            let vol = run_cmd("pactl", &["get-sink-volume", name]);
            let mute = run_cmd("pactl", &["get-sink-mute", name]);
            let (entry, sink_issues) = evaluate_sink_gain_staging(name, is_internal, vol, mute);
            issues.extend(sink_issues);
            report.push(entry);
        }

        let mut fixed = Vec::new();
        if apply_fix {
            for name in &internal {
                run_cmd("pactl", &["set-sink-volume", name, "100%"])?;
                run_cmd("pactl", &["set-sink-mute", name, "0"])?;
                fixed.push(format!("{name} -> 100%"));
            }
            if let Some(m) = master {
                let pct = opt_f64(args, "master_volume_pct").unwrap_or(70.0).clamp(5.0, 100.0).round() as u32;
                run_cmd("pactl", &["set-sink-volume", m, &format!("{pct}%")])?;
                fixed.push(format!("{m} -> {pct}%"));
            }
        }

        Ok(json!({
            "ok": issues.is_empty(),
            "issues": issues,
            "sinks": report,
            "applied_fixes": fixed,
        }))
    }

    fn deploy_config(args: &Value) -> Result<Value, String> {
        let src = PathBuf::from(req_str(args, "conf_path")?);
        if !src.is_file() {
            return Err(format!("conf_path '{}' does not exist", src.display()));
        }
        let target_dir = match opt_str(args, "target_dir") {
            Some(d) => PathBuf::from(d),
            None => default_pipewire_conf_dir()?,
        };
        std::fs::create_dir_all(&target_dir)
            .map_err(|e| format!("could not create '{}': {e}", target_dir.display()))?;
        let fname = opt_str(args, "filename")
            .map(ToOwned::to_owned)
            .or_else(|| src.file_name().map(|n| n.to_string_lossy().into_owned()))
            .ok_or("could not determine target filename")?;
        validate_config_filename(&fname)?;
        let dst = target_dir.join(&fname);
        let mut backup = None;
        if dst.exists() {
            let mut b = dst.as_os_str().to_os_string();
            b.push(".bak");
            let bp = PathBuf::from(b);
            std::fs::copy(&dst, &bp).map_err(|e| format!("failed to back up '{}': {e}", dst.display()))?;
            backup = Some(bp);
        }
        std::fs::copy(&src, &dst).map_err(|e| format!("failed to copy config to '{}': {e}", dst.display()))?;

        let restarted = if opt_bool(args, "restart_pipewire", false) {
            run_cmd("systemctl", &["--user", "restart", "pipewire", "pipewire-pulse", "wireplumber"])?;
            true
        } else {
            false
        };

        Ok(json!({
            "deployed": true,
            "source": src,
            "destination": dst,
            "backup": backup,
            "restarted_pipewire": restarted,
            "note": if restarted {
                "PipeWire restarted. Reminder: dual-USB-DAC bridges may shift relative startup latency by a few ms after restart; run a quick verification sweep."
            } else {
                "Config installed. Pass restart_pipewire=true or run `systemctl --user restart pipewire pipewire-pulse wireplumber` to activate."
            }
        }))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mcp06_gain_staging_flags_pactl_errors_partial_attenuation_and_mute() {
            let (_, e_err) = evaluate_sink_gain_staging("dac", true, Err("no such sink".into()), Ok("Mute: no".into()));
            assert!(!e_err.is_empty());

            let (_, e_empty) = evaluate_sink_gain_staging("dac", true, Ok("".into()), Ok("".into()));
            assert!(e_empty.len() >= 2);

            let (v_part, e_part) = evaluate_sink_gain_staging(
                "dac",
                true,
                Ok("Volume: front-left: 65536 / 100% / 0.00 dB,   front-right: 32768 /  50% / -6.02 dB".into()),
                Ok("Mute: no".into()),
            );
            assert_eq!(v_part["at_100_pct"], false);
            assert!(!e_part.is_empty());

            let (v_mute, e_mute) = evaluate_sink_gain_staging(
                "dac",
                true,
                Ok("Volume: front-left: 65536 / 100% / 0.00 dB,   front-right: 65536 / 100% / 0.00 dB".into()),
                Ok("Mute: yes".into()),
            );
            assert_eq!(v_mute["muted"], true);
            assert!(!e_mute.is_empty());

            let (v_ok, e_ok) = evaluate_sink_gain_staging(
                "dac",
                true,
                Ok("Volume: front-left: 65536 / 100% / 0.00 dB,   front-right: 65536 / 100% / 0.00 dB".into()),
                Ok("Mute: no".into()),
            );
            assert_eq!(v_ok["at_100_pct"], true);
            assert_eq!(v_ok["muted"], false);
            assert!(e_ok.is_empty());
        }

        #[test]
        fn mcp14_validate_config_filename_blocks_traversal() {
            assert!(validate_config_filename("60-sweepspot.conf").is_ok());
            for bad in ["", ".", "..", "../evil.conf", "sub/file.conf", "sub\\file.conf", "/etc/passwd"] {
                assert!(validate_config_filename(bad).is_err(), "should reject {bad:?}");
            }
        }
    }
}
