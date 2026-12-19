//! Non-blocking native save dialogs for CamillaDSP, EqualizerAPO, miniDSP, REW PEQ, and 32-bit
//! IEEE float FIR / Impulse WAV export.

use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};

use crate::file_dialog::{ensure_extension, save_file};
use crate::{AppWindow, EqStudio};
use slint::{ComponentHandle, SharedString};
use sph_core::eq::export;
use sph_core::eq::{EqFilter, EqInput, EqResult};

fn set_export_status(ui: &AppWindow, kind: i32, msg: impl Into<String>) {
    let studio = ui.global::<EqStudio>();
    studio.set_status_kind(kind);
    studio.set_status_text(SharedString::from(msg.into()));
}

pub fn export_camilla(ui: &AppWindow, res: EqResult) {
    save_file(
        ui,
        |d| {
            d.set_title("Export CamillaDSP YAML")
                .set_file_name("sweepspot_camilladsp.yml")
                .add_filter("YAML", &["yml", "yaml"])
        },
        move |ui, path| {
            let path = ensure_extension(path, "yml");
            let mut fir_files: Vec<(usize, usize, String)> = Vec::new();
            let mut created_wavs: Vec<std::path::PathBuf> = Vec::new();
            if let Some(ref mat) = res.mimo_fir {
                if !mat.fs.is_finite() || mat.fs < 1.0 {
                    set_export_status(&ui, 3, "FIR WAV error: invalid sample rate");
                    return;
                }
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sweepspot");
                let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
                let sr = mat.fs.round() as u32;
                for entry in &mat.entries {
                    let wav_name = if entry.from_channel == entry.to_channel {
                        format!("{stem}_fir_ch{}.wav", entry.to_channel)
                    } else {
                        format!("{stem}_fir_{}_to_{}.wav", entry.from_channel, entry.to_channel)
                    };
                    let wav_path = dir.join(&wav_name);
                    if let Err(e) = export::write_wav_f32(&wav_path, &[&entry.taps], sr) {
                        for p in &created_wavs {
                            let _ = std::fs::remove_file(p);
                        }
                        set_export_status(&ui, 3, format!("FIR WAV error: {e}"));
                        return;
                    }
                    created_wavs.push(wav_path);
                    fir_files.push((entry.from_channel, entry.to_channel, wav_name));
                }
            }
            let yaml = export::export_camilladsp_yaml(&res, &fir_files);
            match std::fs::write(&path, yaml) {
                Ok(()) => {
                    let extra =
                        if fir_files.is_empty() { String::new() } else { format!(" + {} FIR .wav", fir_files.len()) };
                    set_export_status(
                        &ui,
                        1,
                        format!(
                            "Exported CamillaDSP: {}{extra}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ),
                    );
                }
                Err(e) => {
                    for p in &created_wavs {
                        let _ = std::fs::remove_file(p);
                    }
                    set_export_status(&ui, 3, format!("Export failed: {e}"));
                }
            }
        },
    );
}

pub fn export_apo(ui: &AppWindow, res: EqResult) {
    save_file(
        ui,
        |d| d.set_title("Export EqualizerAPO config").set_file_name("sweepspot_eqapo.txt").add_filter("Text", &["txt"]),
        move |ui, path| {
            let path = ensure_extension(path, "txt");
            let mut created_wav: Option<std::path::PathBuf> = None;
            let wav_name = if let Some(ref mat) = res.mimo_fir {
                if !mat.fs.is_finite() || mat.fs < 1.0 {
                    set_export_status(&ui, 3, "Convolver WAV error: invalid sample rate");
                    return;
                }
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sweepspot");
                let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
                let fname = format!("{stem}_convolver.wav");
                let wav_path = dir.join(&fname);
                let taps: Vec<&[f64]> = mat.entries.iter().map(|e| e.taps.as_slice()).collect();
                if let Err(e) = export::write_wav_f32(&wav_path, &taps, mat.fs.round() as u32) {
                    set_export_status(&ui, 3, format!("Convolver WAV error: {e}"));
                    return;
                }
                created_wav = Some(wav_path);
                Some(fname)
            } else {
                None
            };
            let txt = export::export_equalizer_apo(&res, wav_name.as_deref());
            match std::fs::write(&path, txt) {
                Ok(()) => set_export_status(
                    &ui,
                    1,
                    format!("Exported EqualizerAPO: {}", path.file_name().unwrap_or_default().to_string_lossy()),
                ),
                Err(e) => {
                    if let Some(p) = &created_wav {
                        let _ = std::fs::remove_file(p);
                    }
                    set_export_status(&ui, 3, format!("Export failed: {e}"));
                }
            }
        },
    );
}

pub fn export_minidsp(ui: &AppWindow, res: EqResult) {
    save_file(
        ui,
        |d| {
            d.set_title("Export miniDSP Advanced Biquads")
                .set_file_name("sweepspot_minidsp_biquads.txt")
                .add_filter("Text", &["txt"])
        },
        move |ui, path| {
            let path = ensure_extension(path, "txt");
            let txt = export::export_minidsp_biquads(&res);
            match std::fs::write(&path, txt) {
                Ok(()) => set_export_status(
                    &ui,
                    1,
                    format!("Exported miniDSP biquads: {}", path.file_name().unwrap_or_default().to_string_lossy()),
                ),
                Err(e) => set_export_status(&ui, 3, format!("Export failed: {e}")),
            }
        },
    );
}

pub fn export_rew(ui: &AppWindow, res: EqResult) {
    save_file(
        ui,
        |d| d.set_title("Export REW Generic PEQ").set_file_name("sweepspot_rew_peq.txt").add_filter("Text", &["txt"]),
        move |ui, path| {
            let path = ensure_extension(path, "txt");
            let txt = export::export_rew_peq(&res);
            match std::fs::write(&path, txt) {
                Ok(()) => set_export_status(
                    &ui,
                    1,
                    format!("Exported REW PEQ: {}", path.file_name().unwrap_or_default().to_string_lossy()),
                ),
                Err(e) => set_export_status(&ui, 3, format!("Export failed: {e}")),
            }
        },
    );
}

pub fn export_wav(ui: &AppWindow, input: EqInput, res: EqResult) {
    let is_fir = res.mimo_fir.is_some();
    let default_name = if is_fir { "sweepspot_fir_convolver.wav" } else { "sweepspot_impulse.wav" };
    save_file(
        ui,
        |d| {
            d.set_title(if is_fir { "Export FIR Convolver WAV" } else { "Export Impulse Response WAV" })
                .set_file_name(default_name)
                .add_filter("WAV Audio", &["wav"])
        },
        move |ui, path| {
            let path = ensure_extension(path, "wav");
            let write_res = if let Some(ref mat) = res.mimo_fir {
                let taps: Vec<&[f64]> = mat.entries.iter().map(|e| e.taps.as_slice()).collect();
                export::write_wav_f32(&path, &taps, mat.fs.round() as u32)
            } else {
                let irs: Vec<&[f64]> =
                    input.channels.iter().filter_map(|c| c.seat_irs.first().map(Vec::as_slice)).collect();
                export::write_wav_f32(&path, &irs, input.fs.round() as u32)
            };
            match write_res {
                Ok(()) => set_export_status(
                    &ui,
                    1,
                    format!("Exported 32-bit float WAV: {}", path.file_name().unwrap_or_default().to_string_lossy()),
                ),
                Err(e) => set_export_status(&ui, 3, format!("WAV export failed: {e}")),
            }
        },
    );
}

/// Format enabled PEQ filters as a clean ASCII cheat-sheet for phone / subwoofer apps.
pub fn format_peq_clipboard_summary(input: &EqInput, res: &EqResult) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "SweepSpot PEQ - {} ({})", input.source_name, res.config.mode.label());
    if res.metrics.preamp_db.abs() < 0.05 {
        let _ = writeln!(out, "Preamp: 0.0 dB");
    } else {
        let _ = writeln!(out, "Preamp: {:+.1} dB", res.metrics.preamp_db);
    }

    let mut ordered: Vec<(String, &EqFilter)> = Vec::new();
    let mut shared: Vec<&EqFilter> = res.shared_filters.iter().filter(|f| f.enabled).collect();
    shared.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz).then_with(|| a.id.cmp(&b.id)));
    for f in shared {
        ordered.push((String::new(), f));
    }
    for ch in &res.channels {
        let mut ch_flts: Vec<&EqFilter> = ch.filters.iter().filter(|f| f.enabled).collect();
        ch_flts.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz).then_with(|| a.id.cmp(&b.id)));
        for f in ch_flts {
            ordered.push((ch.label.clone(), f));
        }
    }

    if ordered.is_empty() {
        let _ = writeln!(out, "\nNo active parametric filters.");
        return out;
    }

    let _ = writeln!(out);
    for (idx, (scope, flt)) in ordered.iter().enumerate() {
        let freq = if flt.freq_hz >= 1000.0 {
            format!("{:.2} kHz", flt.freq_hz / 1000.0)
        } else if flt.freq_hz < 100.0 {
            format!("{:.1} Hz", flt.freq_hz)
        } else {
            format!("{:.0} Hz", flt.freq_hz)
        };
        let gain = if flt.kind.uses_gain() { format!("{:+.1} dB", flt.gain_db) } else { "0.0 dB".to_string() };
        let q = if flt.kind.uses_q() { format!("Q {:.2}", flt.q) } else { "1st".to_string() };
        if scope.is_empty() {
            let _ =
                writeln!(out, "Band {:>2} | {:<3} | {:>8} | {:>8} | {}", idx + 1, flt.kind.short_code(), freq, gain, q);
        } else {
            let _ = writeln!(
                out,
                "Band {:>2} | {} | {:<3} | {:>8} | {:>8} | {}",
                idx + 1,
                scope,
                flt.kind.short_code(),
                freq,
                gain,
                q
            );
        }
    }
    out
}

fn pipe_to_cmd(program: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{program}: {e}"))?;
    let write_res = if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(|e| format!("{program} write: {e}"))
    } else {
        Ok(())
    };
    let status = child.wait().map_err(|e| format!("{program} wait: {e}"))?;
    write_res?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}

fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        pipe_to_cmd("clip", &[], text)
    }
    #[cfg(target_os = "macos")]
    {
        pipe_to_cmd("pbcopy", &[], text)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        pipe_to_cmd("wl-copy", &[], text)
            .or_else(|_| pipe_to_cmd("xclip", &["-selection", "clipboard"], text))
            .or_else(|_| pipe_to_cmd("xsel", &["--clipboard", "--input"], text))
    }
}

pub fn copy_peq_summary(ui: &AppWindow, input: &EqInput, res: &EqResult) {
    let text = format_peq_clipboard_summary(input, res);
    let enabled_n = res.shared_filters.iter().filter(|f| f.enabled).count()
        + res.channels.iter().flat_map(|c| c.filters.iter()).filter(|f| f.enabled).count();
    match copy_text_to_clipboard(&text) {
        Ok(()) => set_export_status(
            ui,
            1,
            format!("Copied {enabled_n} PEQ {} to clipboard", if enabled_n == 1 { "band" } else { "bands" }),
        ),
        Err(e) => set_export_status(ui, 3, format!("Clipboard copy failed: {e}")),
    }
}

/// Read-only snapshot of live EQ Studio controller state for global debug export.
pub(crate) fn snapshot_data() -> Option<crate::debug_snapshot::EqLiveData> {
    super::ACTIVE.with(|slot| {
        let ctrl = slot.borrow().as_ref()?.upgrade()?;
        let c = ctrl.try_borrow().ok()?;
        Some(crate::debug_snapshot::EqLiveData {
            source_mode: c.source_mode,
            measured_pos_id: c.measured_pos_id,
            range_index: c.range_index,
            bottom_tab: c.bottom_tab,
            show_before: c.show_before,
            show_target: c.show_target,
            show_filter_curve: c.show_filter_curve,
            bypass: c.bypass,
            cfg: c.cfg.clone(),
            input: c.input.as_deref().cloned(),
            result: c.result.clone(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::format_peq_clipboard_summary;
    use sph_core::eq::{input_from_planner_layout, optimize_eq, EqConfig, EqFilter, FilterKind};
    use sph_core::planner::Layout;

    #[test]
    fn peq_clipboard_summary_sorts_enabled_bands_and_is_ascii() {
        let layout = Layout::default();
        let inp = input_from_planner_layout(&layout, 48_000.0).unwrap();
        let mut res = optimize_eq(&inp, &EqConfig::default());
        res.shared_filters = vec![
            EqFilter {
                id: 2,
                channel: None,
                kind: FilterKind::Peaking,
                freq_hz: 82.0,
                gain_db: -4.5,
                q: 4.0,
                enabled: true,
            },
            EqFilter {
                id: 1,
                channel: None,
                kind: FilterKind::Peaking,
                freq_hz: 38.5,
                gain_db: -6.0,
                q: 5.2,
                enabled: true,
            },
            EqFilter {
                id: 3,
                channel: None,
                kind: FilterKind::Peaking,
                freq_hz: 60.0,
                gain_db: 2.0,
                q: 2.0,
                enabled: false,
            },
        ];
        res.channels.iter_mut().for_each(|c| c.filters.clear());
        let txt = format_peq_clipboard_summary(&inp, &res);
        assert!(txt.contains("Band  1 | PK  |  38.5 Hz |  -6.0 dB | Q 5.20"));
        assert!(txt.contains("Band  2 | PK  |  82.0 Hz |  -4.5 dB | Q 4.00"));
        assert!(!txt.contains("60.0 Hz"));
    }
}
