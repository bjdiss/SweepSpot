//! DSP export tool (`export_eq`) supporting PipeWire, CamillaDSP, EqualizerAPO, miniDSP,
//! REW Generic PEQ, 32-bit float FIR WAV, and ASCII PEQ summary formats.

use crate::hardware::HardwareProfile;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_f64, opt_str, parse_crossover_mode};
use serde_json::{json, Value};
use sph_core::eq::export::{
    export_camilladsp_yaml, export_equalizer_apo, export_minidsp_biquads, export_pipewire_filter_chain, export_rew_peq,
    write_wav_f32, PipeWireExportOptions,
};
use sph_core::eq::{EqInput, EqResult, MimoFirMatrix};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub fn export_eq(state: &ServerState, args: &Value) -> Result<Value, String> {
    let res = state.last_eq_result.as_ref().ok_or("no solved EQ in memory; call solve_eq first")?;
    let input = state.last_eq_input.as_ref();
    let default_fmt = state.hardware.as_ref().and_then(HardwareProfile::default_export_format).unwrap_or("pipewire");
    let format = opt_str(args, "format").unwrap_or(default_fmt).to_ascii_lowercase().replace('-', "_");
    let stem = opt_str(args, "stem").unwrap_or("sweepspot");
    let write_files = opt_bool(args, "write_files", args.get("output_dir").is_some());
    let include_content = opt_bool(args, "include_content", true);
    let out_dir = state.resolve_output_dir(opt_str(args, "output_dir"));

    if write_files {
        std::fs::create_dir_all(&out_dir)
            .map_err(|e| format!("could not create output_dir '{}': {e}", out_dir.display()))?;
    }

    match format.as_str() {
        "pipewire" => export_pipewire_tool(
            res,
            input,
            state.hardware.as_ref(),
            args,
            stem,
            &out_dir,
            write_files,
            include_content,
        ),
        "camilladsp" | "camilla" => export_camilla_tool(res, stem, &out_dir, write_files, include_content),
        "equalizer_apo" | "apo" | "eqapo" => export_apo_tool(res, stem, &out_dir, write_files, include_content),
        "minidsp" => export_text_tool(
            "minidsp",
            &format!("{stem}_minidsp_biquads.txt"),
            export_minidsp_biquads(res),
            &out_dir,
            write_files,
            include_content,
        ),
        "rew" | "rew_peq" => export_text_tool(
            "rew",
            &format!("{stem}_rew_peq.txt"),
            export_rew_peq(res),
            &out_dir,
            write_files,
            include_content,
        ),
        "peq_summary" | "summary" => {
            let src_name = input.map_or("SweepSpot", |i| i.source_name.as_str());
            let txt = format_peq_summary(src_name, res);
            export_text_tool("peq_summary", &format!("{stem}_peq_summary.txt"), txt, &out_dir, write_files, include_content)
        }
        "fir_wav" | "wav" => export_wav_tool(res, input, stem, &out_dir),
        other => Err(format!(
            "unknown export format '{other}' (expected pipewire, camilladsp, equalizer_apo, minidsp, rew, fir_wav, peq_summary)"
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn export_pipewire_tool(
    res: &EqResult,
    input: Option<&EqInput>,
    hardware: Option<&HardwareProfile>,
    args: &Value,
    stem: &str,
    out_dir: &Path,
    write_files: bool,
    include_content: bool,
) -> Result<Value, String> {
    let mut opts: PipeWireExportOptions = if let Some(pw) = args.get("pipewire_options") {
        serde_json::from_value(pw.clone()).map_err(|e| format!("invalid pipewire_options: {e}"))?
    } else {
        hardware.and_then(|h| h.routing.pipewire_options.clone()).unwrap_or_default()
    };
    if opts.fir_stem == "sweepspot" && stem != "sweepspot" {
        opts.fir_stem = stem.to_string();
    }
    if let Some(xo) = opt_f64(args, "crossover_hz") {
        opts.crossover_hz = Some(xo);
    } else if opts.crossover_hz.is_none() {
        opts.crossover_hz =
            input.and_then(|i| i.crossover_hz).or_else(|| hardware.and_then(|h| h.default_crossover_hz));
    }
    if let Some(cm) = opt_str(args, "crossover_mode") {
        opts.crossover_mode = parse_crossover_mode(Some(cm))?;
    }
    let explicit_fir_dir = opts.fir_dir.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let wav_dir = explicit_fir_dir.map(PathBuf::from).unwrap_or_else(|| out_dir.to_path_buf());
    if write_files && explicit_fir_dir.is_none() && res.mimo_fir.is_some() {
        std::fs::create_dir_all(&wav_dir)
            .map_err(|e| format!("could not create FIR dir '{}': {e}", wav_dir.display()))?;
        let abs_dir = std::fs::canonicalize(&wav_dir).unwrap_or_else(|_| wav_dir.clone());
        opts.fir_dir = Some(abs_dir.to_string_lossy().into_owned());
    }

    let exported = export_pipewire_filter_chain(res, &opts);
    let mut written: Vec<PathBuf> = Vec::new();
    if write_files {
        if !exported.wav_files.is_empty() {
            std::fs::create_dir_all(&wav_dir)
                .map_err(|e| format!("could not create FIR dir '{}': {e}", wav_dir.display()))?;
        }
        for (fname, sr, taps) in &exported.wav_files {
            let p = wav_dir.join(fname);
            write_wav_f32(&p, &[taps.as_slice()], *sr)
                .map_err(|e| format!("failed to write FIR WAV '{}': {e}", p.display()))?;
            written.push(p);
        }
        let conf_name =
            opt_str(args, "filename").map(ToOwned::to_owned).unwrap_or_else(|| format!("60-{stem}-pipewire.conf"));
        let conf_path = out_dir.join(conf_name);
        std::fs::write(&conf_path, &exported.conf)
            .map_err(|e| format!("failed to write PipeWire conf '{}': {e}", conf_path.display()))?;
        written.push(conf_path);
    }

    Ok(json!({
        "format": "pipewire",
        "node_name": exported.node_name,
        "combine_node_name": exported.combine_node_name,
        "control_nodes": exported.control_nodes,
        "wav_files": exported.wav_files.iter().map(|(n, sr, t)| json!({
            "filename": n, "sample_rate": sr, "taps": t.len()
        })).collect::<Vec<_>>(),
        "written_paths": written,
        "warnings": exported.warnings,
        "content": include_content.then_some(exported.conf),
    }))
}

fn export_camilla_tool(
    res: &EqResult,
    stem: &str,
    out_dir: &Path,
    write_files: bool,
    include_content: bool,
) -> Result<Value, String> {
    let mut fir_files: Vec<(usize, usize, String)> = Vec::new();
    let mut written: Vec<PathBuf> = Vec::new();
    if let Some(ref mat) = res.mimo_fir {
        let sr = mat.fs.round().clamp(1.0, u32::MAX as f64) as u32;
        for entry in &mat.entries {
            let wav_name = if entry.from_channel == entry.to_channel {
                format!("{stem}_fir_ch{}.wav", entry.to_channel)
            } else {
                format!("{stem}_fir_{}_to_{}.wav", entry.from_channel, entry.to_channel)
            };
            if write_files {
                let p = out_dir.join(&wav_name);
                write_wav_f32(&p, &[&entry.taps], sr)
                    .map_err(|e| format!("failed to write FIR WAV '{}': {e}", p.display()))?;
                written.push(p);
            }
            fir_files.push((entry.from_channel, entry.to_channel, wav_name));
        }
    }
    let yaml = export_camilladsp_yaml(res, &fir_files);
    if write_files {
        let p = out_dir.join(format!("{stem}_camilladsp.yml"));
        std::fs::write(&p, &yaml).map_err(|e| format!("failed to write CamillaDSP YAML '{}': {e}", p.display()))?;
        written.push(p);
    }
    Ok(json!({
        "format": "camilladsp",
        "fir_files": fir_files.iter().map(|(f, t, n)| json!({ "from": f, "to": t, "filename": n })).collect::<Vec<_>>(),
        "written_paths": written,
        "content": include_content.then_some(yaml),
    }))
}

fn export_apo_tool(
    res: &EqResult,
    stem: &str,
    out_dir: &Path,
    write_files: bool,
    include_content: bool,
) -> Result<Value, String> {
    let mut written = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let wav_name = if let Some(ref mat) = res.mimo_fir {
        if has_mimo_cross_feeds(mat) {
            warnings.push(
                "EqualizerAPO Convolution: is diagonal per-channel only; cross-channel MIMO ART taps were omitted. Use format='pipewire' or 'camilladsp' for full MIMO matrices."
                    .into(),
            );
        }
        let fname = format!("{stem}_convolver.wav");
        if write_files {
            let aligned = build_hardware_aligned_fir_wav(mat);
            let taps: Vec<&[f64]> = aligned.iter().map(Vec::as_slice).collect();
            let p = out_dir.join(&fname);
            write_wav_f32(&p, &taps, mat.fs.round().clamp(1.0, u32::MAX as f64) as u32)
                .map_err(|e| format!("failed to write APO WAV '{}': {e}", p.display()))?;
            written.push(p);
        }
        Some(fname)
    } else {
        None
    };
    let txt = export_equalizer_apo(res, wav_name.as_deref());
    if write_files {
        let p = out_dir.join(format!("{stem}_eqapo.txt"));
        std::fs::write(&p, &txt).map_err(|e| format!("failed to write APO config '{}': {e}", p.display()))?;
        written.push(p);
    }
    Ok(json!({
        "format": "equalizer_apo",
        "convolver_wav": wav_name,
        "written_paths": written,
        "warnings": warnings,
        "content": include_content.then_some(txt),
    }))
}

fn export_text_tool(
    format: &str,
    filename: &str,
    content: String,
    out_dir: &Path,
    write_files: bool,
    include_content: bool,
) -> Result<Value, String> {
    let mut written = Vec::new();
    if write_files {
        let p = out_dir.join(filename);
        std::fs::write(&p, &content).map_err(|e| format!("failed to write '{}': {e}", p.display()))?;
        written.push(p);
    }
    Ok(json!({
        "format": format,
        "written_paths": written,
        "content": include_content.then_some(content),
    }))
}

fn export_wav_tool(res: &EqResult, input: Option<&EqInput>, stem: &str, out_dir: &Path) -> Result<Value, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("could not create '{}': {e}", out_dir.display()))?;
    if let Some(ref mat) = res.mimo_fir {
        let mut warnings: Vec<String> = Vec::new();
        if has_mimo_cross_feeds(mat) {
            warnings.push(
                "Multi-channel FIR WAV export includes diagonal entries only; cross-channel MIMO ART taps were omitted. Use format='pipewire' or 'camilladsp' for full MIMO matrices."
                    .into(),
            );
        }
        let aligned = build_hardware_aligned_fir_wav(mat);
        let taps: Vec<&[f64]> = aligned.iter().map(Vec::as_slice).collect();
        let sr = mat.fs.round().clamp(1.0, u32::MAX as f64) as u32;
        let path = out_dir.join(format!("{stem}_fir_convolver.wav"));
        write_wav_f32(&path, &taps, sr).map_err(|e| format!("WAV write failed: {e}"))?;
        Ok(json!({
            "format": "fir_wav",
            "kind": "fir_convolver",
            "channels": aligned.len(),
            "taps": mat.tap_len,
            "sample_rate": sr,
            "written_paths": [path],
            "warnings": warnings,
        }))
    } else if let Some(inp) = input {
        let irs: Vec<&[f64]> = inp.channels.iter().filter_map(|c| c.seat_irs.first().map(Vec::as_slice)).collect();
        let sr = inp.fs.round().clamp(1.0, u32::MAX as f64) as u32;
        let path = out_dir.join(format!("{stem}_impulse.wav"));
        write_wav_f32(&path, &irs, sr).map_err(|e| format!("WAV write failed: {e}"))?;
        Ok(json!({
            "format": "fir_wav",
            "kind": "impulse_response",
            "channels": irs.len(),
            "sample_rate": sr,
            "written_paths": [path],
        }))
    } else {
        Err("no FIR matrix or impulse responses available to write WAV".into())
    }
}

pub(crate) fn has_mimo_cross_feeds(mat: &MimoFirMatrix) -> bool {
    mat.entries
        .iter()
        .any(|e| e.from_channel != e.to_channel && e.taps.iter().any(|&v| v.is_finite() && v.abs() > 1e-12))
}

/// Build a diagonal per-channel FIR WAV buffer indexed strictly by hardware channel numbers.
pub(crate) fn build_hardware_aligned_fir_wav(mat: &MimoFirMatrix) -> Vec<Vec<f64>> {
    let n_hw = mat.entries.iter().map(|e| e.to_channel.max(e.from_channel) + 1).max().unwrap_or(0);
    if n_hw == 0 {
        return Vec::new();
    }
    let n_taps = mat.entries.iter().map(|e| e.taps.len()).max().unwrap_or(mat.tap_len).max(1);
    let mut slots = vec![vec![0.0_f64; n_taps]; n_hw];
    let mut populated = vec![false; n_hw];
    for e in &mat.entries {
        if e.from_channel == e.to_channel && e.to_channel < n_hw {
            populated[e.to_channel] = true;
            for (dst, &src) in slots[e.to_channel].iter_mut().zip(e.taps.iter()) {
                if src.is_finite() {
                    *dst += src;
                }
            }
        }
    }
    let delay_idx = mat.causal_delay_samples.min(n_taps - 1);
    for (ch, has) in populated.iter().enumerate() {
        if !*has {
            slots[ch][delay_idx] = 1.0;
        }
    }
    slots
}

fn format_peq_summary(source_name: &str, res: &EqResult) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "SweepSpot PEQ - {source_name} ({})", res.config.mode.label());
    let _ = writeln!(out, "Preamp: {:+.1} dB", res.metrics.preamp_db);
    let mut idx = 0usize;
    for flt in res.shared_filters.iter().filter(|f| f.enabled) {
        idx += 1;
        let _ = writeln!(
            out,
            "Band {:>2} | Shared | {:<3} | {:>7.1} Hz | {:>+6.2} dB | Q {:>5.2}",
            idx,
            flt.kind.short_code(),
            flt.freq_hz,
            flt.gain_db,
            flt.q
        );
    }
    for ch in &res.channels {
        for flt in ch.filters.iter().filter(|f| f.enabled) {
            idx += 1;
            let _ = writeln!(
                out,
                "Band {:>2} | {} | {:<3} | {:>7.1} Hz | {:>+6.2} dB | Q {:>5.2}",
                idx,
                ch.label,
                flt.kind.short_code(),
                flt.freq_hz,
                flt.gain_db,
                flt.q
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use sph_core::eq::MimoTapEntry;

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("sweepspot-eq-export-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn sample_mimo_matrix() -> MimoFirMatrix {
        let entry = |from: usize, to: usize, val: f64| MimoTapEntry {
            from_channel: from,
            to_channel: to,
            from_label: format!("Ch{from}"),
            to_label: format!("Ch{to}"),
            taps: vec![0.0, val, 0.0, 0.0],
            energy_share: 0.25,
            peak_gain_db: 0.0,
        };
        MimoFirMatrix {
            fs: 48_000.0,
            tap_len: 4,
            causal_delay_samples: 1,
            active_band_hz: (20.0, 200.0),
            embeds_channel_dsp: true,
            entries: vec![entry(0, 0, 1.0), entry(0, 1, 0.5), entry(1, 0, -0.5), entry(1, 1, 0.8)],
        }
    }

    #[test]
    fn mcp02_mimo_fir_wav_keeps_hw_channel_count_and_omits_cross_feeds() {
        let mat = sample_mimo_matrix();
        assert!(has_mimo_cross_feeds(&mat));
        let aligned = build_hardware_aligned_fir_wav(&mat);
        assert_eq!(aligned.len(), 2);
        assert!((aligned[0][1] - 1.0).abs() < 1e-12);
        assert!((aligned[1][1] - 0.8).abs() < 1e-12);

        let empty = MimoFirMatrix { entries: Vec::new(), ..mat };
        assert!(!has_mimo_cross_feeds(&empty));
        assert!(build_hardware_aligned_fir_wav(&empty).is_empty());
    }

    #[test]
    fn mcp01_and_mcp09_pipewire_export_uses_explicit_fir_dir_and_crossover_override() {
        let dir = temp_dir("pw-fir-dir");
        let out_dir = dir.join("out");
        let fir_dir = dir.join("nested").join("custom_fir");
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        crate::tools::eq::solve_eq(&mut state, &json!({ "source": "planner", "mode": "auto_peq" })).unwrap();
        let mut mat = sample_mimo_matrix();
        mat.embeds_channel_dsp = false;
        state.last_eq_result.as_mut().unwrap().mimo_fir = Some(mat);

        let exported = export_eq(
            &state,
            &json!({
                "format": "pipewire",
                "output_dir": out_dir,
                "write_files": true,
                "crossover_hz": 75.0,
                "pipewire_options": {
                    "fir_dir": fir_dir,
                    "crossover_hz": 110.0,
                    "fir_stem": "rig"
                }
            }),
        )
        .unwrap();

        let wavs = exported["wav_files"].as_array().unwrap();
        assert!(!wavs.is_empty());
        assert!(fir_dir.is_dir());
        for w in wavs {
            let fname = w["filename"].as_str().unwrap();
            assert!(fir_dir.join(fname).is_file());
            assert!(!out_dir.join(fname).exists());
        }
        let conf = exported["content"].as_str().unwrap();
        let expected_fir_dir = fir_dir.to_string_lossy().replace('\\', "\\\\");
        assert!(
            conf.contains(&expected_fir_dir),
            "expected PipeWire conf to contain escaped fir_dir '{expected_fir_dir}', got:\n{conf}"
        );
        assert!(conf.contains("75.0000"));

        let apo = export_eq(&state, &json!({ "format": "equalizer_apo", "output_dir": out_dir, "write_files": true }))
            .unwrap();
        assert!(!apo["warnings"].as_array().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }
}
