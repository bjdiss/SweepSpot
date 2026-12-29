//! Text-based DSP exporters (EqualizerAPO, miniDSP biquads, REW Generic PEQ) and
//! IEEE 32-bit float RIFF WAVE encoder for FIR convolution filters & impulse responses.

use super::export::{
    finite_or, is_valid_export_filter, normalized_channel_delays, sanitize_comment, unrepresented_phase_deg,
};
use super::{EqFilter, EqResult, FilterKind};
use std::fmt::Write;
use std::path::Path;

/// Export EqualizerAPO `config.txt` format.
pub fn export_equalizer_apo(res: &EqResult, wav_file: Option<&str>) -> String {
    let mut out = String::new();
    let fs = if res.config.sample_rate.is_finite() && res.config.sample_rate >= 1.0 {
        res.config.sample_rate
    } else {
        48_000.0
    };
    let delays_ms = normalized_channel_delays(&res.channels);
    let multi_sub = res.channels.iter().filter(|c| c.is_sub).count() > 1;
    let skip_ch_trim = wav_file.is_some() && res.mimo_fir.as_ref().is_some_and(|m| m.embeds_channel_dsp);

    let preamp_db = if skip_ch_trim {
        finite_or(res.metrics.preamp_db, 0.0).clamp(-36.0, 0.0)
    } else {
        super::export::safe_export_preamp_db(res)
    };
    let rough_before = finite_or(res.metrics.roughness_before_db, 0.0);
    let rough_after = finite_or(res.metrics.roughness_after_db, 0.0);
    let _ = writeln!(out, "# SweepSpot Equalisation — EqualizerAPO configuration");
    let _ = writeln!(
        out,
        "# Mode: {} | Sample rate: {:.0} Hz | Roughness: {:.1} -> {:.1} dB",
        res.config.mode.label(),
        fs,
        rough_before,
        rough_after
    );
    let _ = writeln!(out, "Preamp: {:.2} dB", preamp_db);
    for flt in res.shared_filters.iter().filter(|f| is_valid_export_filter(f, fs)) {
        write_apo_filter(&mut out, flt, fs);
    }
    for (ci, ch) in res.channels.iter().enumerate() {
        let d_ms = if skip_ch_trim { 0.0 } else { delays_ms.get(ci).copied().unwrap_or(0.0) };
        let ch_gain = finite_or(ch.gain_db, 0.0);
        let has_gain = !skip_ch_trim && ch_gain.abs() > 0.05;
        let has_inv = !skip_ch_trim && ch.is_effectively_inverted();
        let has_delay = d_ms > 0.01;
        let has_flts = !skip_ch_trim && ch.filters.iter().any(|f| is_valid_export_filter(f, fs));
        let unrep_phase = if skip_ch_trim { None } else { unrepresented_phase_deg(ch) };
        if !has_gain && !has_inv && !has_delay && !has_flts && unrep_phase.is_none() {
            continue;
        }
        let ch_token = apo_channel_token(&ch.label, ch.is_sub, ch.channel, multi_sub);
        let label = sanitize_comment(&ch.label);
        let _ = writeln!(out);
        let _ = writeln!(out, "# {label}");
        if let Some(deg) = unrep_phase {
            let _ = writeln!(
                out,
                "# WARNING: {label} continuous phase ({deg:.0} deg) cannot be represented directly in EqualizerAPO IIR; set phase knob on sub hardware."
            );
        }
        if !has_gain && !has_inv && !has_delay && !has_flts {
            continue;
        }
        let _ = writeln!(out, "Channel: {ch_token}");
        if has_gain {
            let _ = writeln!(out, "Preamp: {:.2} dB", ch_gain);
        }
        if has_inv {
            let _ = writeln!(out, "Copy: {ch_token}=-1*{ch_token}");
        }
        if has_delay {
            let _ = writeln!(out, "Delay: {d_ms:.3} ms");
        }
        if !skip_ch_trim {
            for flt in ch.filters.iter().filter(|f| is_valid_export_filter(f, fs)) {
                write_apo_filter(&mut out, flt, fs);
            }
        }
    }
    if let Some(wav) = wav_file {
        let wav_clean = sanitize_comment(wav);
        let _ = writeln!(out);
        if skip_ch_trim {
            let main_tokens: Vec<String> = res
                .channels
                .iter()
                .filter(|c| !c.is_sub)
                .map(|c| apo_channel_token(&c.label, false, c.channel, multi_sub))
                .collect();
            let sub_tokens: Vec<String> = res
                .channels
                .iter()
                .filter(|c| c.is_sub)
                .map(|c| apo_channel_token(&c.label, true, c.channel, multi_sub))
                .collect();
            if !main_tokens.is_empty() && !sub_tokens.is_empty() {
                let scale = 1.0 / (main_tokens.len() as f64);
                let _ = writeln!(out, "# Bass management sum for stereo playback into subwoofer FIR channel(s)");
                for sub_tok in &sub_tokens {
                    let terms: Vec<String> = main_tokens.iter().map(|m| format!("{scale:.4}*{m}")).collect();
                    let _ = writeln!(out, "Copy: {sub_tok}={sub_tok}+{}", terms.join("+"));
                }
            }
        }
        let _ = writeln!(out, "Channel: all");
        let _ = writeln!(out, "Convolution: {wav_clean}");
    }
    out
}

fn write_apo_filter(out: &mut String, flt: &EqFilter, fs: f64) {
    match flt.kind {
        FilterKind::Peaking => {
            let _ = writeln!(out, "Filter: ON PK Fc {:.1} Hz Gain {:.2} dB Q {:.3}", flt.freq_hz, flt.gain_db, flt.q);
        }
        FilterKind::LowShelf => {
            let _ = writeln!(out, "Filter: ON LSC Fc {:.1} Hz Gain {:.2} dB Q {:.3}", flt.freq_hz, flt.gain_db, flt.q);
        }
        FilterKind::HighShelf => {
            let _ = writeln!(out, "Filter: ON HSC Fc {:.1} Hz Gain {:.2} dB Q {:.3}", flt.freq_hz, flt.gain_db, flt.q);
        }
        FilterKind::LowPass => {
            let _ = writeln!(out, "Filter: ON LPQ Fc {:.1} Hz Q {:.3}", flt.freq_hz, flt.q);
        }
        FilterKind::HighPass => {
            let _ = writeln!(out, "Filter: ON HPQ Fc {:.1} Hz Q {:.3}", flt.freq_hz, flt.q);
        }
        FilterKind::Notch => {
            let _ = writeln!(out, "Filter: ON NO Fc {:.1} Hz Q {:.3}", flt.freq_hz, flt.q);
        }
        FilterKind::AllPass1 => {
            // EqualizerAPO's `AP` is 2nd-order; emit exact IIR coefficients for 1st-order all-pass.
            let (b0, b1, b2, a1, a2) = flt.biquad(fs).coeffs();
            let _ =
                writeln!(out, "Filter: ON IIR Order 2 Coefficients {b0:.10} {b1:.10} {b2:.10} 1.0 {a1:.10} {a2:.10}");
        }
        FilterKind::AllPass2 => {
            let _ = writeln!(out, "Filter: ON AP Fc {:.1} Hz Q {:.3}", flt.freq_hz, flt.q);
        }
    }
}

fn apo_channel_token(label: &str, is_sub: bool, ch_idx: usize, multi_sub: bool) -> String {
    let l = label.to_ascii_lowercase();
    if is_sub || l.contains("sub") || l.contains("lfe") {
        if !multi_sub {
            "LFE".into()
        } else {
            format!("{}", ch_idx + 1)
        }
    } else if l.contains("side") && l.contains("left") {
        "SL".into()
    } else if l.contains("side") && l.contains("right") {
        "SR".into()
    } else if l.contains("left") && !l.contains("surr") && !l.contains("rear") {
        "L".into()
    } else if l.contains("right") && !l.contains("surr") && !l.contains("rear") {
        "R".into()
    } else if l.contains("cent") {
        "C".into()
    } else {
        format!("{}", ch_idx + 1)
    }
}

/// Export miniDSP Advanced Biquad text (`biquad1, b0=..., b1=..., b2=..., a1=..., a2=...`).
///
/// Strictly follows miniDSP's sign convention: `a1` and `a2` are negated relative to RBJ cookbook
/// (`a1_minidsp = -a1_rbj`, `a2_minidsp = -a2_rbj`).
pub fn export_minidsp_biquads(res: &EqResult) -> String {
    let mut out = String::new();
    let fs = if res.config.sample_rate.is_finite() && res.config.sample_rate >= 1.0 {
        res.config.sample_rate
    } else {
        48_000.0
    };
    let delays_ms = normalized_channel_delays(&res.channels);
    let _ = writeln!(out, "# SweepSpot Equalisation — miniDSP Advanced Biquads (Fs = {:.0} Hz)", fs);
    let _ = writeln!(out, "# Sign convention: a1, a2 negated per miniDSP 2x4 HD / Flex / HTx spec.");
    let _ = writeln!(out);

    if res.shared_filters.iter().any(|f| is_valid_export_filter(f, fs)) {
        let _ = writeln!(out, "# === SHARED / INPUT BIQUADS ===");
        for (i, flt) in res.shared_filters.iter().filter(|f| is_valid_export_filter(f, fs)).enumerate() {
            write_minidsp_biquad(&mut out, i + 1, flt, fs);
        }
        let _ = writeln!(out);
    }

    for (ci, ch) in res.channels.iter().enumerate() {
        let active: Vec<&EqFilter> = ch.filters.iter().filter(|f| is_valid_export_filter(f, fs)).collect();
        let d_ms = delays_ms.get(ci).copied().unwrap_or(0.0);
        let ch_gain = finite_or(ch.gain_db, 0.0);
        let inv = ch.is_effectively_inverted();
        let unrep_phase = unrepresented_phase_deg(ch);
        if active.is_empty() && d_ms < 0.01 && ch_gain.abs() < 0.05 && !inv && unrep_phase.is_none() {
            continue;
        }
        let label = sanitize_comment(&ch.label);
        let _ = writeln!(
            out,
            "# === {} (Delay: {:.2} ms, Gain: {:+.1} dB, Invert: {}) ===",
            label,
            d_ms,
            ch_gain,
            if inv { "YES" } else { "NO" }
        );
        if let Some(deg) = unrep_phase {
            let _ = writeln!(
                out,
                "# WARNING: {label} continuous phase ({deg:.0} deg) is not represented as a biquad; set phase knob on sub hardware."
            );
        }
        for (i, flt) in active.iter().enumerate() {
            write_minidsp_biquad(&mut out, i + 1, flt, fs);
        }
        let _ = writeln!(out);
    }
    out
}

fn write_minidsp_biquad(out: &mut String, index: usize, flt: &EqFilter, fs: f64) {
    let (b0, b1, b2, a1, a2) = flt.biquad(fs).coeffs();
    let _ = writeln!(out, "biquad{index},");
    let _ = writeln!(out, "b0={b0:.10},");
    let _ = writeln!(out, "b1={b1:.10},");
    let _ = writeln!(out, "b2={b2:.10},");
    let _ = writeln!(out, "a1={:.10},", -a1);
    let _ = writeln!(out, "a2={:.10},", -a2);
}

/// Export REW Generic PEQ filter table (`.txt`).
pub fn export_rew_peq(res: &EqResult) -> String {
    let mut out = String::new();
    let fs = if res.config.sample_rate.is_finite() && res.config.sample_rate >= 1.0 {
        res.config.sample_rate
    } else {
        48_000.0
    };
    let preamp_db = super::export::safe_export_preamp_db(res);
    let _ = writeln!(out, "Filter Settings file");
    let _ = writeln!(out);
    let _ = writeln!(out, "SweepSpot Equalisation ({})", res.config.mode.label());
    let _ = writeln!(out, "Preamp: {:.2} dB", preamp_db);
    let delays_ms = normalized_channel_delays(&res.channels);
    let shared: Vec<&EqFilter> = res.shared_filters.iter().filter(|f| is_valid_export_filter(f, fs)).collect();
    if !shared.is_empty() {
        let _ = writeln!(out, "\n# === Shared / All Channels ===");
        let mut n = 1usize;
        for flt in shared {
            if write_rew_line(&mut out, n, "Shared", flt) {
                n += 1;
            }
        }
    }
    let ch_banks: Vec<(usize, &super::ChannelEq, Vec<&EqFilter>)> = res
        .channels
        .iter()
        .enumerate()
        .filter_map(|(ci, ch)| {
            let flts: Vec<&EqFilter> = ch.filters.iter().filter(|f| is_valid_export_filter(f, fs)).collect();
            let d_ms = delays_ms.get(ci).copied().unwrap_or(0.0);
            let ch_gain = finite_or(ch.gain_db, 0.0);
            let has_meta = d_ms >= 0.01
                || ch_gain.abs() >= 0.05
                || ch.is_effectively_inverted()
                || unrepresented_phase_deg(ch).is_some();
            (!flts.is_empty() || has_meta).then_some((ci, ch, flts))
        })
        .collect();
    if ch_banks.len() > 1 || (!ch_banks.is_empty() && res.shared_filters.iter().any(|f| is_valid_export_filter(f, fs)))
    {
        let _ = writeln!(
            out,
            "\n# Note: REW imports one channel bank per file. Split or copy each channel section below separately."
        );
    }
    for (ci, ch, flts) in ch_banks {
        let d_ms = delays_ms.get(ci).copied().unwrap_or(0.0);
        let ch_gain = finite_or(ch.gain_db, 0.0);
        let label = sanitize_comment(&ch.label);
        let _ = writeln!(
            out,
            "\n# === {} (Delay: {:.2} ms, Gain: {:+.2} dB, Invert: {}) ===",
            label,
            d_ms,
            ch_gain,
            if ch.is_effectively_inverted() { "YES" } else { "NO" }
        );
        if let Some(deg) = unrepresented_phase_deg(ch) {
            let _ = writeln!(
                out,
                "# WARNING: {label} continuous phase ({deg:.0} deg) is not represented in REW Generic PEQ; set phase knob on sub hardware."
            );
        }
        let mut n = 1usize;
        for flt in flts {
            if write_rew_line(&mut out, n, &label, flt) {
                n += 1;
            }
        }
    }
    out
}

fn write_rew_line(out: &mut String, idx: usize, scope: &str, flt: &EqFilter) -> bool {
    match flt.kind {
        FilterKind::Peaking => {
            let _ = writeln!(
                out,
                "Filter {:>2}: ON PK  Fc {:>7.1} Hz  Gain {:>+6.2} dB  Q {:>5.2}   # {}",
                idx, flt.freq_hz, flt.gain_db, flt.q, scope
            );
            true
        }
        FilterKind::LowShelf => {
            let _ = writeln!(
                out,
                "Filter {:>2}: ON LSQ Fc {:>7.1} Hz  Gain {:>+6.2} dB  Q {:>5.2}   # {}",
                idx, flt.freq_hz, flt.gain_db, flt.q, scope
            );
            true
        }
        FilterKind::HighShelf => {
            let _ = writeln!(
                out,
                "Filter {:>2}: ON HSQ Fc {:>7.1} Hz  Gain {:>+6.2} dB  Q {:>5.2}   # {}",
                idx, flt.freq_hz, flt.gain_db, flt.q, scope
            );
            true
        }
        FilterKind::LowPass => {
            let _ =
                writeln!(out, "Filter {:>2}: ON LPQ Fc {:>7.1} Hz  Q {:>5.2}   # {}", idx, flt.freq_hz, flt.q, scope);
            true
        }
        FilterKind::HighPass => {
            let _ =
                writeln!(out, "Filter {:>2}: ON HPQ Fc {:>7.1} Hz  Q {:>5.2}   # {}", idx, flt.freq_hz, flt.q, scope);
            true
        }
        FilterKind::Notch => {
            let _ =
                writeln!(out, "Filter {:>2}: ON NO  Fc {:>7.1} Hz  Q {:>5.2}   # {}", idx, flt.freq_hz, flt.q, scope);
            true
        }
        FilterKind::AllPass2 => {
            let _ =
                writeln!(out, "Filter {:>2}: ON AP  Fc {:>7.1} Hz  Q {:>5.2}   # {}", idx, flt.freq_hz, flt.q, scope);
            true
        }
        FilterKind::AllPass1 => {
            let _ = writeln!(
                out,
                "# Unsupported in REW Generic PEQ: 1st-order AllPass Fc {:.1} Hz ({})",
                flt.freq_hz, scope
            );
            false
        }
    }
}

/// Write a standard IEEE 32-bit float multi-channel WAV file (`WAVE_FORMAT_IEEE_FLOAT`, tag 3)
/// for FIR convolution filters or raw impulse responses.
pub fn write_wav_f32(path: &Path, channels: &[&[f64]], sample_rate: u32) -> std::io::Result<()> {
    let bytes = encode_wav_f32(channels, sample_rate);
    std::fs::write(path, bytes)
}

/// Encode interleaved 32-bit IEEE float WAV bytes in memory.
pub fn encode_wav_f32(channels: &[&[f64]], sample_rate: u32) -> Vec<u8> {
    let sample_rate = sample_rate.max(1);
    let n_ch = channels.len().max(1).min(u16::MAX as usize) as u16;
    let n_frames = channels.iter().map(|c| c.len()).max().unwrap_or(0);
    let bits_per_sample: u16 = 32;
    let block_align = n_ch.saturating_mul(bits_per_sample / 8);
    let byte_rate = sample_rate.saturating_mul(block_align as u32);
    let data_bytes = u32::try_from(n_frames.saturating_mul(block_align as usize)).unwrap_or(u32::MAX);
    let riff_size = data_bytes.saturating_add(4 + (8 + 18) + (8 + 4) + 8);

    let mut buf = Vec::with_capacity((riff_size as usize).saturating_add(8));
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    // fmt chunk (18 bytes for IEEE float format tag = 3)
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&18u32.to_le_bytes());
    buf.extend_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    buf.extend_from_slice(&n_ch.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // cbSize

    // fact chunk (required by WAVE spec for non-PCM float files)
    buf.extend_from_slice(b"fact");
    buf.extend_from_slice(&4u32.to_le_bytes());
    buf.extend_from_slice(&(n_frames.min(u32::MAX as usize) as u32).to_le_bytes());

    // data chunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..n_frames {
        for ch in channels {
            let v = ch.get(i).copied().unwrap_or(0.0);
            let s = if v.is_finite() { v as f32 } else { 0.0 };
            let s = if s.is_finite() { s } else { 0.0 };
            buf.extend_from_slice(&s.to_le_bytes());
        }
    }
    buf
}
