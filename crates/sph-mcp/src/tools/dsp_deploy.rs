//! Cross-platform, atomic, backup-safe live DSP deployment & closed-loop EQ verification tool
//! (`dsp_deploy`) for EqualizerAPO (Windows), PipeWire `filter-chain` (Linux), and CamillaDSP.

use crate::hardware::HardwareProfile;
use crate::state::ServerState;
use crate::tools::eq_export::{build_hardware_aligned_fir_wav, has_mimo_cross_feeds};
use crate::tools::helpers::{opt_bool, opt_f64, opt_str, parse_crossover_mode};
use crate::tools::schemas::tool_def;
use serde_json::{json, Value};
use sph_core::eq::export::{
    export_camilladsp_yaml, export_equalizer_apo, export_pipewire_filter_chain, write_wav_f32, PipeWireExportOptions,
};
use sph_core::eq::EqResult;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn tool_schema() -> Value {
    tool_def(
        "dsp_deploy",
        "Deploy, bypass/toggle, inspect, or remove the currently solved SweepSpot EQ directly into a live DSP host (EqualizerAPO on Windows, PipeWire filter-chain on Linux, or CamillaDSP) with atomic backups so the AI can immediately run closed-loop confirmation sweeps to verify the EQ in-room.",
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["status", "apply", "bypass", "remove"],
                    "description": "'status' inspects deployment; 'apply' exports & activates solved EQ; 'bypass' toggles/sets bypass for A/B verification sweeps; 'remove' removes the SweepSpot hook cleanly."
                },
                "target": {
                    "type": "string",
                    "enum": ["auto", "equalizer_apo", "pipewire", "camilladsp"],
                    "description": "Live DSP target (default 'auto': uses hardware_profile.dsp_target, else equalizer_apo on Windows / pipewire on Linux / camilladsp on macOS)."
                },
                "config_dir": {
                    "type": "string",
                    "description": "Optional explicit DSP config folder (auto-discovers EqualizerAPO\\config or ~/.config/pipewire/pipewire.conf.d when omitted)."
                },
                "stem": {
                    "type": "string",
                    "description": "Filename stem for deployed SweepSpot EQ files (default 'sweepspot')."
                },
                "bypass": {
                    "type": "boolean",
                    "description": "For action='bypass': true disables SweepSpot EQ, false re-enables it (toggles if omitted)."
                },
                "reload": {
                    "type": "boolean",
                    "description": "For PipeWire: restart pipewire user service after apply/bypass/remove (default false; EqualizerAPO hot-reloads automatically)."
                },
                "crossover_hz": { "type": "number", "description": "Optional PipeWire LR24 crossover override Hz." },
                "crossover_mode": { "type": "string", "enum": ["lr24_both", "mains_full_range"] },
                "pipewire_options": { "type": "object", "description": "Optional PipeWireExportOptions JSON." }
            },
            "required": ["action"]
        }),
        false,
        false,
        false,
    )
}

pub fn dsp_deploy(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = opt_str(args, "action").ok_or("dsp_deploy requires 'action'")?;
    let target = resolve_target(state.hardware.as_ref(), opt_str(args, "target"))?;
    let explicit_dir = opt_str(args, "config_dir");
    let stem = sanitize_stem(opt_str(args, "stem").unwrap_or("sweepspot"));

    if state.config.demo_only && explicit_dir.is_none() && action != "status" {
        return Err(
            "dsp_deploy cannot modify live host DSP configs in --demo-only mode (pass an explicit sandbox 'config_dir' to test deployment safely)"
                .into(),
        );
    }

    match target {
        "equalizer_apo" => handle_equalizer_apo(state, action, explicit_dir, &stem, args),
        "pipewire" => handle_pipewire(state, action, explicit_dir, &stem, args),
        "camilladsp" => handle_camilladsp(state, action, explicit_dir, &stem),
        other => Err(format!("unsupported dsp_deploy target '{other}'")),
    }
}

fn resolve_target(hw: Option<&HardwareProfile>, requested: Option<&str>) -> Result<&'static str, String> {
    let raw = requested.unwrap_or("auto").trim().to_ascii_lowercase().replace('-', "_");
    let pick = if raw == "auto" {
        hw.and_then(|h| h.dsp_target.as_deref())
            .map(|s| s.trim().to_ascii_lowercase().replace('-', "_"))
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    "equalizer_apo".into()
                } else if cfg!(target_os = "linux") {
                    "pipewire".into()
                } else {
                    "camilladsp".into()
                }
            })
    } else {
        raw
    };
    match pick.as_str() {
        "equalizer_apo" | "apo" | "eqapo" => Ok("equalizer_apo"),
        "pipewire" => Ok("pipewire"),
        "camilladsp" | "camilla" => Ok("camilladsp"),
        other => Err(format!(
            "dsp_deploy supports equalizer_apo, pipewire, or camilladsp (got '{other}'; use export_eq for offline hardware formats like minidsp, rew, or peq_summary)"
        )),
    }
}

fn sanitize_stem(raw: &str) -> String {
    let clean: String =
        raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    if clean.is_empty() {
        "sweepspot".into()
    } else {
        clean
    }
}

// ================================================================================================
// EqualizerAPO (Windows hot-reloadable config.txt + Include: sweepspot_eqapo.txt)
// ================================================================================================

fn default_eqapo_config_dir() -> Option<PathBuf> {
    let mut cands = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(pf) = std::env::var_os(env_key).filter(|v| !v.is_empty()) {
            cands.push(PathBuf::from(pf).join("EqualizerAPO").join("config"));
        }
    }
    #[cfg(windows)]
    {
        cands.push(PathBuf::from(r"C:\Program Files\EqualizerAPO\config"));
    }
    cands.into_iter().find(|p| p.is_dir())
}

fn handle_equalizer_apo(
    state: &ServerState,
    action: &str,
    explicit_dir: Option<&str>,
    stem: &str,
    args: &Value,
) -> Result<Value, String> {
    let eq_filename = format!("{stem}_eqapo.txt");
    let dir = explicit_dir.map(PathBuf::from).or_else(default_eqapo_config_dir);

    let Some(config_dir) = dir else {
        return if action == "status" {
            Ok(json!({
                "target": "equalizer_apo",
                "found": false,
                "installed": false,
                "message": "EqualizerAPO config folder was not auto-detected. Install EqualizerAPO or pass explicit 'config_dir'."
            }))
        } else {
            Err("EqualizerAPO config folder not found (checked %ProgramFiles%\\EqualizerAPO\\config). Pass explicit 'config_dir' or use export_eq(format='equalizer_apo').".into())
        };
    };

    let config_txt = config_dir.join("config.txt");
    let eq_file = config_dir.join(&eq_filename);

    match action {
        "status" => {
            let (included, bypassed) = inspect_eqapo_include(&config_txt, &eq_filename);
            Ok(json!({
                "target": "equalizer_apo",
                "found": config_dir.is_dir(),
                "config_dir": config_dir,
                "config_txt_path": config_txt,
                "eq_file_path": eq_file,
                "eq_file_exists": eq_file.is_file(),
                "included": included,
                "bypassed": bypassed,
                "active": included && !bypassed && eq_file.is_file(),
            }))
        }
        "apply" => {
            let res = state
                .last_eq_result
                .as_ref()
                .ok_or("no solved EQ in memory; call solve_eq before dsp_deploy(action='apply')")?;
            apply_equalizer_apo(state, res, &config_dir, &config_txt, &eq_file, &eq_filename, stem)
        }
        "bypass" => {
            let (included, currently_bypassed) = inspect_eqapo_include(&config_txt, &eq_filename);
            if !included {
                return Err(format!("'Include: {eq_filename}' not found in {}", config_txt.display()));
            }
            let next_bypass = args.get("bypass").and_then(Value::as_bool).unwrap_or(!currently_bypassed);
            let existing = std::fs::read_to_string(&config_txt)
                .map_err(|e| format!("failed to read {}: {e}", config_txt.display()))?;
            let updated = set_eqapo_include_line(&existing, &eq_filename, next_bypass);
            atomic_write_with_backup(&config_txt, &updated)?;
            Ok(json!({
                "target": "equalizer_apo",
                "action": "bypass",
                "bypassed": next_bypass,
                "active": !next_bypass,
                "config_txt_path": config_txt,
                "recommended_settle_ms": 400,
                "next_step": if next_bypass {
                    "SweepSpot EQ is now bypassed in EqualizerAPO. Wait ~400 ms before running a baseline sweep."
                } else {
                    "SweepSpot EQ is now active in EqualizerAPO. Wait ~400 ms before running a verification sweep."
                }
            }))
        }
        "remove" => {
            if !config_txt.is_file() {
                return Ok(json!({ "target": "equalizer_apo", "removed": false, "config_txt_path": config_txt }));
            }
            let existing = std::fs::read_to_string(&config_txt)
                .map_err(|e| format!("failed to read {}: {e}", config_txt.display()))?;
            let (updated, removed) = remove_eqapo_include_line(&existing, &eq_filename);
            if removed {
                atomic_write_with_backup(&config_txt, &updated)?;
            }
            Ok(json!({
                "target": "equalizer_apo",
                "action": "remove",
                "removed": removed,
                "config_txt_path": config_txt,
                "eq_file_retained": eq_file.is_file(),
            }))
        }
        other => Err(format!("unknown dsp_deploy action '{other}' (expected status, apply, bypass, remove)")),
    }
}

fn apply_equalizer_apo(
    state: &ServerState,
    res: &EqResult,
    config_dir: &Path,
    config_txt: &Path,
    eq_file: &Path,
    eq_filename: &str,
    stem: &str,
) -> Result<Value, String> {
    if let Err(e) = std::fs::create_dir_all(config_dir) {
        return Err(format!("cannot access EqualizerAPO config dir '{}': {e}", config_dir.display()));
    }

    let mut warnings: Vec<String> = Vec::new();
    let wav_name = if let Some(ref mat) = res.mimo_fir {
        if has_mimo_cross_feeds(mat) {
            warnings.push(
                "EqualizerAPO Convolution: is diagonal per-channel only; cross-channel MIMO ART taps were omitted. Use target='pipewire' or 'camilladsp' for full MIMO matrices."
                    .into(),
            );
        }
        let fname = format!("{stem}_convolver.wav");
        let aligned = build_hardware_aligned_fir_wav(mat);
        let taps: Vec<&[f64]> = aligned.iter().map(Vec::as_slice).collect();
        let wav_path = config_dir.join(&fname);
        if let Err(e) = write_wav_f32(&wav_path, &taps, mat.fs.round().clamp(1.0, u32::MAX as f64) as u32) {
            return Err(format!(
                "could not write FIR WAV to '{}' ({e}); check folder write permissions or export to data_dir via export_eq",
                wav_path.display()
            ));
        }
        Some(fname)
    } else {
        None
    };

    let eq_content = export_equalizer_apo(res, wav_name.as_deref());
    if let Err(e) = atomic_write_with_backup(eq_file, &eq_content) {
        let fallback_dir = state.resolve_output_dir(None);
        let _ = std::fs::create_dir_all(&fallback_dir);
        let fallback = fallback_dir.join(eq_filename);
        let _ = std::fs::write(&fallback, &eq_content);
        return Err(format!(
            "cannot write to EqualizerAPO config folder '{}' ({e}). Saved a copy to '{}'; copy it into '{}' and add `Include: {eq_filename}` to config.txt.",
            config_dir.display(),
            fallback.display(),
            config_dir.display()
        ));
    }

    let existing_cfg = if config_txt.is_file() {
        std::fs::read_to_string(config_txt).map_err(|e| format!("failed to read {}: {e}", config_txt.display()))?
    } else {
        String::new()
    };
    let updated_cfg = set_eqapo_include_line(&existing_cfg, eq_filename, false);
    atomic_write_with_backup(config_txt, &updated_cfg)?;

    Ok(json!({
        "target": "equalizer_apo",
        "action": "apply",
        "applied": true,
        "ready_to_measure": true,
        "recommended_settle_ms": 400,
        "config_txt_path": config_txt,
        "eq_file_path": eq_file,
        "convolver_wav": wav_name,
        "include_line": format!("Include: {eq_filename}"),
        "active_filter_count": res.metrics.active_filter_count,
        "preamp_db": res.metrics.preamp_db,
        "warnings": warnings,
        "next_step": "EqualizerAPO hot-reloads automatically (~400 ms). Run run_measurement to confirm the in-room EQ result and call compare_positions against the pre-EQ baseline."
    }))
}

fn eqapo_line_matches(line: &str, eq_filename: &str) -> Option<bool> {
    let trimmed = line.trim();
    let (bypassed, rest) =
        if let Some(after) = trimmed.strip_prefix('#') { (true, after.trim()) } else { (false, trimmed) };
    let target = format!("include: {}", eq_filename.to_ascii_lowercase());
    let norm = rest.to_ascii_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    (norm == target).then_some(bypassed)
}

fn inspect_eqapo_include(config_txt: &Path, eq_filename: &str) -> (bool, bool) {
    let Ok(raw) = std::fs::read_to_string(config_txt) else {
        return (false, false);
    };
    for line in raw.lines() {
        if let Some(bypassed) = eqapo_line_matches(line, eq_filename) {
            return (true, bypassed);
        }
    }
    (false, false)
}

fn set_eqapo_include_line(existing: &str, eq_filename: &str, bypassed: bool) -> String {
    let desired = if bypassed { format!("# Include: {eq_filename}") } else { format!("Include: {eq_filename}") };
    let mut lines: Vec<String> = existing.lines().map(ToOwned::to_owned).collect();
    let mut replaced = false;
    for line in &mut lines {
        if eqapo_line_matches(line, eq_filename).is_some() {
            *line = desired.clone();
            replaced = true;
        }
    }
    if !replaced {
        lines.push(desired);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn remove_eqapo_include_line(existing: &str, eq_filename: &str) -> (String, bool) {
    let mut kept = Vec::new();
    let mut removed = false;
    for line in existing.lines() {
        if eqapo_line_matches(line, eq_filename).is_some() {
            removed = true;
            continue;
        }
        kept.push(line.to_string());
    }
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    (out, removed)
}

// ================================================================================================
// PipeWire (Linux ~/.config/pipewire/pipewire.conf.d/) & CamillaDSP
// ================================================================================================

fn default_pipewire_conf_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("pipewire").join("pipewire.conf.d"));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("pipewire").join("pipewire.conf.d"))
}

fn maybe_reload_pipewire(state: &ServerState, args: &Value) -> Result<bool, String> {
    if opt_bool(args, "reload", false) && !state.config.demo_only {
        let st = std::process::Command::new("systemctl")
            .args(["--user", "restart", "pipewire", "wireplumber"])
            .status()
            .map_err(|e| format!("failed to restart pipewire: {e}"))?;
        Ok(st.success())
    } else {
        Ok(false)
    }
}

fn handle_pipewire(
    state: &ServerState,
    action: &str,
    explicit_dir: Option<&str>,
    stem: &str,
    args: &Value,
) -> Result<Value, String> {
    let conf_dir = explicit_dir
        .map(PathBuf::from)
        .or_else(default_pipewire_conf_dir)
        .ok_or("could not determine PipeWire pipewire.conf.d directory; pass explicit 'config_dir'")?;
    let conf_path = conf_dir.join(format!("60-{stem}-pipewire.conf"));
    let disabled_path = conf_dir.join(format!("60-{stem}-pipewire.conf.disabled"));

    match action {
        "status" => Ok(json!({
            "target": "pipewire",
            "config_dir": conf_dir,
            "conf_path": conf_path,
            "active": conf_path.is_file(),
            "bypassed": !conf_path.is_file() && disabled_path.is_file(),
        })),
        "apply" => {
            let res = state
                .last_eq_result
                .as_ref()
                .ok_or("no solved EQ in memory; call solve_eq before dsp_deploy(action='apply')")?;
            std::fs::create_dir_all(&conf_dir)
                .map_err(|e| format!("could not create '{}': {e}", conf_dir.display()))?;
            let mut opts: PipeWireExportOptions = if let Some(pw) = args.get("pipewire_options") {
                serde_json::from_value(pw.clone()).map_err(|e| format!("invalid pipewire_options: {e}"))?
            } else {
                state.hardware.as_ref().and_then(|h| h.routing.pipewire_options.clone()).unwrap_or_default()
            };
            opts.fir_stem = stem.to_string();
            if let Some(xo) = opt_f64(args, "crossover_hz") {
                opts.crossover_hz = Some(xo);
            } else if opts.crossover_hz.is_none() {
                opts.crossover_hz = state
                    .last_eq_input
                    .as_ref()
                    .and_then(|i| i.crossover_hz)
                    .or_else(|| state.hardware.as_ref().and_then(|h| h.default_crossover_hz));
            }
            if let Some(cm) = opt_str(args, "crossover_mode") {
                opts.crossover_mode = parse_crossover_mode(Some(cm))?;
            }
            let explicit_fir_dir = opts.fir_dir.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let wav_dir = explicit_fir_dir.map(PathBuf::from).unwrap_or_else(|| conf_dir.join("fir"));
            if res.mimo_fir.is_some() && explicit_fir_dir.is_none() {
                std::fs::create_dir_all(&wav_dir)
                    .map_err(|e| format!("could not create '{}': {e}", wav_dir.display()))?;
                let abs = std::fs::canonicalize(&wav_dir).unwrap_or_else(|_| wav_dir.clone());
                opts.fir_dir = Some(abs.to_string_lossy().into_owned());
            }
            let exported = export_pipewire_filter_chain(res, &opts);
            let mut wav_paths = Vec::new();
            if !exported.wav_files.is_empty() {
                std::fs::create_dir_all(&wav_dir)
                    .map_err(|e| format!("could not create '{}': {e}", wav_dir.display()))?;
            }
            for (fname, sr, taps) in &exported.wav_files {
                let p = wav_dir.join(fname);
                write_wav_f32(&p, &[taps.as_slice()], *sr)
                    .map_err(|e| format!("failed to write FIR WAV '{}': {e}", p.display()))?;
                wav_paths.push(p);
            }
            let _ = std::fs::remove_file(&disabled_path);
            atomic_write_with_backup(&conf_path, &exported.conf)?;

            let reloaded = maybe_reload_pipewire(state, args)?;

            Ok(json!({
                "target": "pipewire",
                "action": "apply",
                "applied": true,
                "node_name": exported.node_name,
                "conf_path": conf_path,
                "wav_paths": wav_paths,
                "reloaded": reloaded,
                "next_step": if reloaded {
                    "PipeWire reloaded. Wait ~1.5 s, verify gain staging with pipewire_control, then run_measurement to confirm."
                } else {
                    "Config written. Call dsp_deploy(action='apply', target='pipewire', reload=true) to activate, then run_measurement to confirm."
                }
            }))
        }
        "bypass" => {
            let want_bypass = args.get("bypass").and_then(Value::as_bool).unwrap_or(conf_path.is_file());
            if want_bypass && conf_path.is_file() {
                std::fs::rename(&conf_path, &disabled_path).map_err(|e| e.to_string())?;
            } else if !want_bypass && disabled_path.is_file() {
                std::fs::rename(&disabled_path, &conf_path).map_err(|e| e.to_string())?;
            }
            let reloaded = maybe_reload_pipewire(state, args)?;
            Ok(json!({
                "target": "pipewire",
                "action": "bypass",
                "bypassed": want_bypass,
                "conf_path": conf_path,
                "reloaded": reloaded,
                "hint": "For instant zero-restart A/B bypass of IIR bands, you can also call pipewire_control(action='toggle_eq_bypass')."
            }))
        }
        "remove" => {
            let r1 = conf_path.is_file() && std::fs::remove_file(&conf_path).is_ok();
            let r2 = disabled_path.is_file() && std::fs::remove_file(&disabled_path).is_ok();
            let reloaded = maybe_reload_pipewire(state, args)?;
            Ok(
                json!({ "target": "pipewire", "action": "remove", "removed": r1 || r2, "conf_path": conf_path, "reloaded": reloaded }),
            )
        }
        other => Err(format!("unknown dsp_deploy action '{other}'")),
    }
}

fn handle_camilladsp(
    state: &ServerState,
    action: &str,
    explicit_dir: Option<&str>,
    stem: &str,
) -> Result<Value, String> {
    let dir = state.resolve_output_dir(explicit_dir);
    let yml_path = dir.join(format!("{stem}_camilladsp.yml"));
    match action {
        "status" => Ok(json!({
            "target": "camilladsp",
            "config_dir": dir,
            "yaml_path": yml_path,
            "exists": yml_path.is_file(),
        })),
        "apply" => {
            let res = state
                .last_eq_result
                .as_ref()
                .ok_or("no solved EQ in memory; call solve_eq before dsp_deploy(action='apply')")?;
            std::fs::create_dir_all(&dir).map_err(|e| format!("could not create '{}': {e}", dir.display()))?;
            let mut fir_files = Vec::new();
            if let Some(ref mat) = res.mimo_fir {
                let sr = mat.fs.round().clamp(1.0, u32::MAX as f64) as u32;
                for entry in &mat.entries {
                    let wav_name = if entry.from_channel == entry.to_channel {
                        format!("{stem}_fir_ch{}.wav", entry.to_channel)
                    } else {
                        format!("{stem}_fir_{}_to_{}.wav", entry.from_channel, entry.to_channel)
                    };
                    write_wav_f32(&dir.join(&wav_name), &[&entry.taps], sr)
                        .map_err(|e| format!("write FIR WAV failed: {e}"))?;
                    fir_files.push((entry.from_channel, entry.to_channel, wav_name));
                }
            }
            let yaml = export_camilladsp_yaml(res, &fir_files);
            atomic_write_with_backup(&yml_path, &yaml)?;
            Ok(json!({
                "target": "camilladsp",
                "action": "apply",
                "applied": true,
                "yaml_path": yml_path,
                "fir_count": fir_files.len(),
                "next_step": "Reload CamillaDSP with this YAML (GUI or SIGHUP/websocket), then run_measurement to verify in-room."
            }))
        }
        "remove" => {
            let removed = yml_path.is_file() && std::fs::remove_file(&yml_path).is_ok();
            Ok(json!({ "target": "camilladsp", "action": "remove", "removed": removed, "yaml_path": yml_path }))
        }
        "bypass" => Err("CamillaDSP bypass is controlled in CamillaDSP's UI/websocket; use action='remove' or load your flat config.".into()),
        other => Err(format!("unknown dsp_deploy action '{other}'")),
    }
}

fn atomic_write_with_backup(path: &Path, content: &str) -> Result<(), String> {
    if path.is_file() {
        if let Ok(old) = std::fs::read(path) {
            if !old.is_empty() {
                let mut bak_name = path.file_name().unwrap_or_default().to_os_string();
                bak_name.push(".sweepspot.bak");
                let _ = std::fs::write(path.with_file_name(bak_name), old);
            }
        }
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".sweepspot.tmp.{}", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let mut file = std::fs::File::create(&tmp).map_err(|e| format!("create '{}': {e}", tmp.display()))?;
    file.write_all(content.as_bytes()).and_then(|_| file.sync_all()).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("write '{}': {e}", tmp.display())
    })?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename to '{}': {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::eq::{MimoFirMatrix, MimoTapEntry};

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("sweepspot-dsp-deploy-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn mcp01_and_mcp09_pipewire_deploy_fir_dir_hints_and_reload_field() {
        let dir = temp_dir("pw-deploy");
        let conf_dir = dir.join("conf.d");
        let fir_dir = dir.join("custom").join("fir");
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        crate::tools::eq::solve_eq(&mut state, &json!({ "source": "planner", "mode": "auto_peq" })).unwrap();
        state.last_eq_result.as_mut().unwrap().mimo_fir = Some(MimoFirMatrix {
            fs: 48_000.0,
            tap_len: 4,
            causal_delay_samples: 1,
            active_band_hz: (20.0, 200.0),
            embeds_channel_dsp: false,
            entries: vec![MimoTapEntry {
                from_channel: 0,
                to_channel: 0,
                from_label: "Ch0".into(),
                to_label: "Ch0".into(),
                taps: vec![0.0, 1.0, 0.0, 0.0],
                energy_share: 1.0,
                peak_gain_db: 0.0,
            }],
        });

        let applied = dsp_deploy(
            &mut state,
            &json!({
                "action": "apply",
                "target": "pipewire",
                "config_dir": conf_dir,
                "crossover_hz": 72.0,
                "pipewire_options": { "fir_dir": fir_dir, "crossover_hz": 100.0 }
            }),
        )
        .unwrap();
        let wav_paths = applied["wav_paths"].as_array().unwrap();
        assert!(!wav_paths.is_empty());
        for p in wav_paths {
            let wp = PathBuf::from(p.as_str().unwrap());
            assert!(wp.starts_with(&fir_dir));
            assert!(wp.is_file());
        }
        assert!(applied["next_step"].as_str().unwrap().contains("dsp_deploy"));
        assert!(!applied["next_step"].as_str().unwrap().contains("reload_pipewire"));
        let conf_txt = std::fs::read_to_string(applied["conf_path"].as_str().unwrap()).unwrap();
        assert!(conf_txt.contains("72.0000"));

        let byp = dsp_deploy(
            &mut state,
            &json!({ "action": "bypass", "target": "pipewire", "config_dir": conf_dir, "bypass": true, "reload": true }),
        )
        .unwrap();
        assert_eq!(byp["reloaded"], false);
        assert!(byp["hint"].as_str().unwrap().contains("toggle_eq_bypass"));
        assert!(!byp["hint"].as_str().unwrap().contains("bypass_eq"));

        let rem = dsp_deploy(
            &mut state,
            &json!({ "action": "remove", "target": "pipewire", "config_dir": conf_dir, "reload": true }),
        )
        .unwrap();
        assert_eq!(rem["removed"], true);
        assert_eq!(rem["reloaded"], false);

        let _ = std::fs::remove_dir_all(dir);
    }
}
