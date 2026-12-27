//! Non-blocking native save dialogs for CamillaDSP, EqualizerAPO, miniDSP, REW PEQ, and 32-bit
//! IEEE float FIR / Impulse WAV export.

use std::fmt::Write as _;
#[cfg(not(target_os = "windows"))]
use std::io::Write as _;
#[cfg(not(target_os = "windows"))]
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
                let aligned = build_hardware_aligned_fir_wav(mat);
                let taps: Vec<&[f64]> = aligned.iter().map(Vec::as_slice).collect();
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
                if !mat.fs.is_finite() || mat.fs < 1.0 {
                    set_export_status(&ui, 3, "WAV export failed: invalid sample rate");
                    return;
                }
                let aligned = build_hardware_aligned_fir_wav(mat);
                if aligned.is_empty() || aligned.iter().all(Vec::is_empty) {
                    set_export_status(&ui, 3, "WAV export failed: no FIR taps available");
                    return;
                }
                let taps: Vec<&[f64]> = aligned.iter().map(Vec::as_slice).collect();
                export::write_wav_f32(&path, &taps, mat.fs.round() as u32)
            } else {
                match super::ir_synth::synthesize_eq_irs(&input, &res) {
                    Ok((irs, sr)) => {
                        let taps: Vec<&[f64]> = irs.iter().map(Vec::as_slice).collect();
                        export::write_wav_f32(&path, &taps, sr)
                    }
                    Err(e) => {
                        set_export_status(&ui, 3, format!("WAV export failed: {e}"));
                        return;
                    }
                }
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

/// Pack FIR matrix entries by hardware `to_channel` index so sparse setups (e.g. L=0, R=1, LFE=3
/// with Center=2 unmeasured) keep every filter on its real hardware channel and pass unmeasured
/// intermediate channels through at matching `causal_delay_samples` latency.
fn build_hardware_aligned_fir_wav(mat: &sph_core::eq::MimoFirMatrix) -> Vec<Vec<f64>> {
    let n_hw = mat.entries.iter().map(|e| e.to_channel + 1).max().unwrap_or(0).max(mat.entries.len());
    let n_taps = mat.entries.iter().map(|e| e.taps.len()).max().unwrap_or(mat.tap_len).max(1);
    let mut slots = vec![vec![0.0_f64; n_taps]; n_hw];
    let mut populated = vec![false; n_hw];
    for e in &mat.entries {
        let ch = e.to_channel;
        if ch < n_hw {
            populated[ch] = true;
            for (dst, &src) in slots[ch].iter_mut().zip(e.taps.iter()) {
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

#[cfg(not(target_os = "windows"))]
fn pipe_to_cmd(program: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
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

#[cfg(target_os = "windows")]
fn set_windows_clipboard_utf16(text: &str) -> Result<(), String> {
    use std::ffi::c_void;
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    extern "system" {
        fn OpenClipboard(hwnd: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, hmem: *mut c_void) -> *mut c_void;
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(hmem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(hmem: *mut c_void) -> i32;
        fn GlobalFree(hmem: *mut c_void) -> *mut c_void;
    }

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len().checked_mul(std::mem::size_of::<u16>()).ok_or("clipboard text too large")?;

    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !opened {
            return Err("could not open Windows clipboard (in use by another app)".into());
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("could not clear Windows clipboard".into());
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            CloseClipboard();
            return Err("could not allocate Windows clipboard buffer".into());
        }
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("could not lock Windows clipboard buffer".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        GlobalUnlock(hmem);
        if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("could not write UTF-16 text to Windows clipboard".into());
        }
        CloseClipboard();
    }
    Ok(())
}

pub(crate) fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        set_windows_clipboard_utf16(text)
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
