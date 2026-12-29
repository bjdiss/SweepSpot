//! Spec-compliant DSP & Impulse-Response exporters:
//! - **CamillaDSP YAML** (v2/v3: `Biquad`, `Delay`, `Gain`, `Conv`, full MIMO `mixers` + `pipeline`)
//! - **EqualizerAPO** (`config.txt`: `Preamp`, `Channel`, `Delay`, `Filter: ON ...`, `Convolution`)
//! - **miniDSP** (`biquads.txt`: normalized RBJ coefficients with miniDSP's inverted `a1, a2` sign convention)
//! - **REW Generic PEQ** (`.txt` filter table)
//! - **IEEE 32-bit Float WAV** (zero-dependency RIFF WAVE writer for FIR convolution filters & raw IRs)

use super::{EqFilter, EqResult, FilterKind};
use std::fmt::Write;

pub use super::export_pipewire::{
    export_pipewire_filter_chain, PipeWireCombineTarget, PipeWireExportOptions, PipeWireExportOutput,
};
pub use super::export_text::{
    encode_wav_f32, export_equalizer_apo, export_minidsp_biquads, export_rew_peq, write_wav_f32,
};

/// Return the effective continuous phase angle when it is neither ~0° nor ~180° (i.e. cannot be
/// represented by a pure polarity invert flag in hardware IIR exporters).
pub(super) fn unrepresented_phase_deg(ch: &super::ChannelEq) -> Option<f64> {
    let p = ch.effective_phase_deg();
    (p > 1.0 && (p - 180.0).abs() > 1.0 && p < 359.0).then_some(p)
}

/// Strip line breaks from free-form labels/paths so comments cannot inject live DSP directives.
pub(super) fn sanitize_comment(s: &str) -> String {
    s.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect()
}

/// Shift all channel delays forward if any channel has a negative delay so every exported DSP
/// delay is strictly causal (`>= 0 ms`) while preserving exact inter-channel phase alignment.
pub(super) fn normalized_channel_delays(channels: &[super::ChannelEq]) -> Vec<f64> {
    let min_d = channels.iter().map(|c| if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 }).fold(0.0_f64, f64::min);
    let shift = if min_d < 0.0 { -min_d } else { 0.0 };
    channels
        .iter()
        .map(|c| {
            let d = if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 };
            (d + shift).max(0.0)
        })
        .collect()
}

/// True when a filter is enabled and has finite, physically valid parameters for export.
pub(super) fn is_valid_export_filter(flt: &EqFilter, fs: f64) -> bool {
    if !flt.enabled
        || !fs.is_finite()
        || fs <= 0.0
        || !flt.freq_hz.is_finite()
        || flt.freq_hz <= 0.0
        || flt.freq_hz >= 0.495 * fs
        || !flt.q.is_finite()
        || flt.q <= 0.0
        || !flt.gain_db.is_finite()
    {
        return false;
    }
    let (b0, b1, b2, a1, a2) = flt.biquad(fs).coeffs();
    b0.is_finite() && b1.is_finite() && b2.is_finite() && a1.is_finite() && a2.is_finite()
}

pub(super) fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

/// Effective digital preamp attenuation (`<= 0 dB`) covering both `res.metrics.preamp_db` and
/// the full exported per-channel gains (preventing digital clipping when `base_gain_db > 0`).
pub(crate) fn safe_export_preamp_db(res: &EqResult) -> f64 {
    let base = finite_or(res.metrics.preamp_db, 0.0).min(0.0);
    let fs = if res.config.sample_rate.is_finite() && res.config.sample_rate > 1000.0 {
        res.config.sample_rate
    } else {
        48_000.0
    };
    let actual = crate::eq::psycho::compute_headroom(&res.channels, &res.shared_filters, res.mimo_fir.as_ref(), fs).2;
    let actual = if actual.is_finite() { actual.min(0.0) } else { 0.0 };
    base.min(actual).clamp(-36.0, 0.0)
}

/// Export a complete CamillaDSP v2/v3 YAML configuration.
///
/// When `fir_filenames` is provided (mapping `(from_channel, to_channel) -> relative .wav path`),
/// emits `Conv` filters and a full MIMO `mixers` + `pipeline` routing block for ART / Mixed-Phase!
pub fn export_camilladsp_yaml(res: &EqResult, fir_filenames: &[(usize, usize, String)]) -> String {
    let mut out = String::new();
    let fs_f64 = if res.config.sample_rate.is_finite() && res.config.sample_rate >= 1.0 {
        res.config.sample_rate
    } else {
        48_000.0
    };
    let fs = fs_f64.round().clamp(1.0, u32::MAX as f64) as u32;
    let skip_ch_trim = !fir_filenames.is_empty() && res.mimo_fir.as_ref().is_some_and(|m| m.embeds_channel_dsp);
    let preamp_db =
        if skip_ch_trim { finite_or(res.metrics.preamp_db, 0.0).clamp(-36.0, 0.0) } else { safe_export_preamp_db(res) };
    let schroeder_hz = finite_or(res.metrics.schroeder_hz, 200.0);
    let rough_before = finite_or(res.metrics.roughness_before_db, 0.0);
    let rough_after = finite_or(res.metrics.roughness_after_db, 0.0);
    let hw_ch = res
        .channels
        .iter()
        .map(|c| c.channel + 1)
        .chain(fir_filenames.iter().flat_map(|&(f, t, _)| [f + 1, t + 1]))
        .max()
        .unwrap_or(1)
        .max(res.channels.len());
    let delays_ms = normalized_channel_delays(&res.channels);

    let _ = writeln!(out, "# SweepSpot Equalisation — CamillaDSP v2/v3 configuration");
    let _ = writeln!(
        out,
        "# Mode: {} | Preamp: {:.1} dB | Schroeder f_S: {:.0} Hz",
        res.config.mode.label(),
        preamp_db,
        schroeder_hz
    );
    let _ = writeln!(out, "title: \"SweepSpot {}\"", res.config.mode.label());
    let _ = writeln!(
        out,
        "description: \"Generated by SweepSpot (Roughness {:.1} -> {:.1} dB)\"",
        rough_before, rough_after
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "devices:");
    let _ = writeln!(out, "  samplerate: {fs}");
    let _ = writeln!(out, "  chunksize: 1024");
    let _ = writeln!(out, "  capture:");
    let _ = writeln!(out, "    type: Wasapi");
    let _ = writeln!(out, "    channels: {hw_ch}");
    let _ = writeln!(out, "    device: null");
    let _ = writeln!(out, "    format: FLOAT32LE");
    let _ = writeln!(out, "  playback:");
    let _ = writeln!(out, "    type: Wasapi");
    let _ = writeln!(out, "    channels: {hw_ch}");
    let _ = writeln!(out, "    device: null");
    let _ = writeln!(out, "    format: FLOAT32LE");
    let _ = writeln!(out);

    let mut filters_block = String::new();
    let has_preamp = preamp_db.abs() > 0.05;
    if has_preamp {
        let _ = writeln!(filters_block, "  sweepspot_preamp:");
        let _ = writeln!(filters_block, "    type: Gain");
        let _ = writeln!(filters_block, "    parameters:");
        let _ = writeln!(filters_block, "      gain: {:.2}", preamp_db);
        let _ = writeln!(filters_block, "      inverted: false");
    }

    // Shared global biquads
    let mut shared_names = Vec::new();
    for (idx, flt) in res.shared_filters.iter().filter(|f| is_valid_export_filter(f, fs_f64)).enumerate() {
        let name = format!("shared_f{}", idx + 1);
        write_camilla_biquad(&mut filters_block, &name, flt, fs_f64);
        shared_names.push(name);
    }

    // Per-channel gain, delay, biquads (routed by hardware `ch.channel`)
    let mut per_ch_names: Vec<(usize, Vec<String>)> = Vec::with_capacity(res.channels.len());
    for (ci, ch) in res.channels.iter().enumerate() {
        let hw = ch.channel;
        let mut names = Vec::new();
        if !skip_ch_trim {
            if let Some(deg) = unrepresented_phase_deg(ch) {
                let _ = writeln!(
                    out,
                    "# WARNING: {} continuous phase ({deg:.0} deg) cannot be represented in CamillaDSP IIR; set phase knob on sub hardware.",
                    sanitize_comment(&ch.label)
                );
            }
            let ch_gain = finite_or(ch.gain_db, 0.0);
            let inv = ch.is_effectively_inverted();
            if ch_gain.abs() > 0.05 || inv {
                let name = format!("ch{hw}_trim");
                let _ = writeln!(filters_block, "  {name}:");
                let _ = writeln!(filters_block, "    type: Gain");
                let _ = writeln!(filters_block, "    parameters:");
                let _ = writeln!(filters_block, "      gain: {:.2}", ch_gain);
                let _ = writeln!(filters_block, "      inverted: {inv}");
                names.push(name);
            }
            let d_ms = delays_ms.get(ci).copied().unwrap_or(0.0);
            if d_ms > 0.01 {
                let name = format!("ch{hw}_delay");
                let _ = writeln!(filters_block, "  {name}:");
                let _ = writeln!(filters_block, "    type: Delay");
                let _ = writeln!(filters_block, "    parameters:");
                let _ = writeln!(filters_block, "      delay: {d_ms:.3}");
                let _ = writeln!(filters_block, "      unit: ms");
                let _ = writeln!(filters_block, "      subsample: true");
                names.push(name);
            }
            for (fi, flt) in ch.filters.iter().filter(|f| is_valid_export_filter(f, fs_f64)).enumerate() {
                let name = format!("ch{hw}_f{}", fi + 1);
                write_camilla_biquad(&mut filters_block, &name, flt, fs_f64);
                names.push(name);
            }
        }
        if !names.is_empty() {
            per_ch_names.push((hw, names));
        }
    }

    // Convolution FIR filters (for MIMO ART or Mixed-Phase)
    let mut fir_entries: Vec<(usize, usize, String)> = Vec::new();
    let mut used_to: Vec<usize> = Vec::new();
    for (idx, &(from, to, ref fname)) in fir_filenames.iter().enumerate() {
        let name = if used_to.contains(&to) || from != to {
            format!("fir_{idx}_from{from}_to{to}")
        } else {
            format!("fir_ch{to}")
        };
        used_to.push(to);
        let _ = writeln!(filters_block, "  {name}:");
        let _ = writeln!(filters_block, "    type: Conv");
        let _ = writeln!(filters_block, "    parameters:");
        let _ = writeln!(filters_block, "      type: Wav");
        let escaped = fname
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t");
        let _ = writeln!(filters_block, "      filename: \"{escaped}\"");
        fir_entries.push((from, to, name));
    }

    if filters_block.is_empty() {
        let _ = writeln!(out, "filters: {{}}");
    } else {
        let _ = writeln!(out, "filters:");
        out.push_str(&filters_block);
    }

    let active_chs: Vec<usize> =
        if res.channels.is_empty() { vec![0] } else { res.channels.iter().map(|c| c.channel).collect() };
    let embeds_dsp = res.mimo_fir.as_ref().is_some_and(|m| m.embeds_channel_dsp);
    write_camilla_mixers_and_pipeline(
        &mut out,
        res,
        hw_ch,
        &active_chs,
        has_preamp,
        &shared_names,
        &per_ch_names,
        &fir_entries,
        embeds_dsp,
    );
    out
}

#[allow(clippy::too_many_arguments)]
fn write_camilla_mixers_and_pipeline(
    out: &mut String,
    res: &EqResult,
    hw_ch: usize,
    active_chs: &[usize],
    has_preamp: bool,
    shared_names: &[String],
    per_ch_names: &[(usize, Vec<String>)],
    fir_entries: &[(usize, usize, String)],
    embeds_dsp: bool,
) {
    let mut seen_to = Vec::new();
    let is_mimo_matrix = fir_entries.iter().any(|&(f, t, _)| f != t)
        || fir_entries.iter().any(|&(_, t, _)| {
            if seen_to.contains(&t) {
                true
            } else {
                seen_to.push(t);
                false
            }
        });
    let main_chs: Vec<usize> = res.channels.iter().filter(|c| !c.is_sub).map(|c| c.channel).collect();
    let sub_chs: Vec<usize> = res.channels.iter().filter(|c| c.is_sub).map(|c| c.channel).collect();
    let needs_bass_bus =
        !is_mimo_matrix && !fir_entries.is_empty() && embeds_dsp && !main_chs.is_empty() && !sub_chs.is_empty();

    if is_mimo_matrix {
        let n_br = fir_entries.len();
        let _ = writeln!(
            out,
            "\nmixers:\n  mimo_fanout:\n    channels:\n      in: {hw_ch}\n      out: {n_br}\n    mapping:"
        );
        for (bi, &(from, _, _)) in fir_entries.iter().enumerate() {
            let _ = writeln!(out, "      - dest: {bi}\n        sources:\n          - channel: {from}\n            gain: 0.0\n            inverted: false");
        }
        let _ = writeln!(out, "  mimo_sum:\n    channels:\n      in: {n_br}\n      out: {hw_ch}\n    mapping:");
        for dst in 0..hw_ch {
            let srcs: Vec<usize> =
                fir_entries.iter().enumerate().filter(|(_, &(_, to, _))| to == dst).map(|(bi, _)| bi).collect();
            if srcs.is_empty() {
                continue;
            }
            let _ = writeln!(out, "      - dest: {dst}\n        sources:");
            for bi in srcs {
                let _ = writeln!(out, "          - channel: {bi}\n            gain: 0.0\n            inverted: false");
            }
        }
    } else if needs_bass_bus {
        let sum_gain = -20.0 * (main_chs.len() as f64).log10();
        let _ =
            writeln!(out, "\nmixers:\n  bass_bus:\n    channels:\n      in: {hw_ch}\n      out: {hw_ch}\n    mapping:");
        for ch in 0..hw_ch {
            let _ = writeln!(out, "      - dest: {ch}\n        sources:");
            if sub_chs.contains(&ch) {
                let _ = writeln!(out, "          - channel: {ch}\n            gain: 0.0\n            inverted: false");
                for &mc in &main_chs {
                    let _ = writeln!(
                        out,
                        "          - channel: {mc}\n            gain: {sum_gain:.2}\n            inverted: false"
                    );
                }
            } else {
                let _ = writeln!(out, "          - channel: {ch}\n            gain: 0.0\n            inverted: false");
            }
        }
    }

    let mut pipe = String::new();
    let all_chs: Vec<String> = active_chs.iter().map(|i| i.to_string()).collect();
    if has_preamp {
        let _ = writeln!(
            pipe,
            "  - type: Filter\n    channels: [{}]\n    names:\n      - sweepspot_preamp",
            all_chs.join(", ")
        );
    }
    if !shared_names.is_empty() {
        let _ = writeln!(pipe, "  - type: Filter\n    channels: [{}]\n    names:", all_chs.join(", "));
        for name in shared_names {
            let _ = writeln!(pipe, "      - {name}");
        }
    }
    for (hw, names) in per_ch_names {
        let _ = writeln!(pipe, "  - type: Filter\n    channels: [{hw}]\n    names:");
        for name in names {
            let _ = writeln!(pipe, "      - {name}");
        }
    }
    if is_mimo_matrix {
        let _ = writeln!(pipe, "  - type: Mixer\n    name: mimo_fanout");
        for (bi, (_, _, name)) in fir_entries.iter().enumerate() {
            let _ = writeln!(pipe, "  - type: Filter\n    channels: [{bi}]\n    names:\n      - {name}");
        }
        let _ = writeln!(pipe, "  - type: Mixer\n    name: mimo_sum");
    } else {
        if needs_bass_bus {
            let _ = writeln!(pipe, "  - type: Mixer\n    name: bass_bus");
        }
        for (_, to, name) in fir_entries {
            let _ = writeln!(pipe, "  - type: Filter\n    channels: [{to}]\n    names:\n      - {name}");
        }
    }
    let _ = writeln!(out);
    if pipe.is_empty() {
        let _ = writeln!(out, "pipeline: []");
    } else {
        let _ = writeln!(out, "pipeline:");
        out.push_str(&pipe);
    }
}

fn write_camilla_biquad(out: &mut String, name: &str, flt: &EqFilter, fs: f64) {
    let _ = writeln!(out, "  {name}:");
    let _ = writeln!(out, "    type: Biquad");
    let _ = writeln!(out, "    parameters:");
    match flt.kind {
        FilterKind::Peaking => {
            let _ = writeln!(out, "      type: Peaking");
            let _ = writeln!(out, "      freq: {:.2}", flt.freq_hz);
            let _ = writeln!(out, "      gain: {:.2}", flt.gain_db);
            let _ = writeln!(out, "      q: {:.3}", flt.q);
        }
        FilterKind::LowShelf => {
            let _ = writeln!(out, "      type: Lowshelf");
            let _ = writeln!(out, "      freq: {:.2}", flt.freq_hz);
            let _ = writeln!(out, "      gain: {:.2}", flt.gain_db);
            let _ = writeln!(out, "      q: {:.3}", flt.q);
        }
        FilterKind::HighShelf => {
            let _ = writeln!(out, "      type: Highshelf");
            let _ = writeln!(out, "      freq: {:.2}", flt.freq_hz);
            let _ = writeln!(out, "      gain: {:.2}", flt.gain_db);
            let _ = writeln!(out, "      q: {:.3}", flt.q);
        }
        FilterKind::LowPass => {
            let _ = writeln!(out, "      type: Lowpass");
            let _ = writeln!(out, "      freq: {:.2}", flt.freq_hz);
            let _ = writeln!(out, "      q: {:.3}", flt.q);
        }
        FilterKind::HighPass => {
            let _ = writeln!(out, "      type: Highpass");
            let _ = writeln!(out, "      freq: {:.2}", flt.freq_hz);
            let _ = writeln!(out, "      q: {:.3}", flt.q);
        }
        FilterKind::Notch => {
            let _ = writeln!(out, "      type: Notch");
            let _ = writeln!(out, "      freq: {:.2}", flt.freq_hz);
            let _ = writeln!(out, "      q: {:.3}", flt.q);
        }
        FilterKind::AllPass1 | FilterKind::AllPass2 => {
            let (b0, b1, b2, a1, a2) = flt.biquad(fs).coeffs();
            let _ = writeln!(out, "      type: Free");
            let _ = writeln!(out, "      a1: {a1:.10}");
            let _ = writeln!(out, "      a2: {a2:.10}");
            let _ = writeln!(out, "      b0: {b0:.10}");
            let _ = writeln!(out, "      b1: {b1:.10}");
            let _ = writeln!(out, "      b2: {b2:.10}");
        }
    }
}
