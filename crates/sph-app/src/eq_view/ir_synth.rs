//! Synthesize causal EQ correction impulse responses for playback convolver WAV export
//! when no MIMO FIR matrix is present (Auto PEQ / Multi-Sub MSO modes).

use sph_core::db_to_lin;
use sph_core::eq::{EqFilter, EqInput, EqResult};
use std::f64::consts::PI;

fn is_valid_biquad(flt: &EqFilter, fs: f64) -> bool {
    flt.enabled
        && fs.is_finite()
        && fs > 0.0
        && flt.freq_hz.is_finite()
        && flt.freq_hz > 0.0
        && flt.freq_hz < 0.495 * fs
        && flt.gain_db.is_finite()
        && (!flt.kind.uses_q() || (flt.q.is_finite() && flt.q > 0.0))
}

/// Synthesize hardware-aligned per-channel EQ correction impulse responses (unit impulse filtered
/// through `preamp_db`, `shared_filters`, channel biquads, channel gain, polarity, and causally
/// normalized delay).
pub(super) fn synthesize_eq_irs(input: &EqInput, res: &EqResult) -> Result<(Vec<Vec<f64>>, u32), String> {
    let fs = if res.config.sample_rate.is_finite() && res.config.sample_rate >= 1.0 {
        res.config.sample_rate
    } else if input.fs.is_finite() && input.fs >= 1.0 {
        input.fs
    } else {
        return Err("invalid sample rate".into());
    };
    if res.channels.is_empty() {
        return Err("no EQ channels available to synthesize impulse response".into());
    }
    let n_hw = res.channels.iter().map(|c| c.channel + 1).max().unwrap_or(0).max(res.channels.len());
    if n_hw == 0 {
        return Err("no EQ channels available to synthesize impulse response".into());
    }

    let min_d = res
        .channels
        .iter()
        .map(|c| if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 })
        .fold(0.0_f64, f64::min);
    let shift_ms = if min_d < 0.0 { -min_d } else { 0.0 };
    let max_delay_samples = (fs * 0.5).max(0.0);
    let delay_samples: Vec<usize> = res
        .channels
        .iter()
        .map(|c| {
            let d = if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 };
            ((d + shift_ms).max(0.0) * 1e-3 * fs).round().clamp(0.0, max_delay_samples) as usize
        })
        .collect();
    let max_delay = delay_samples.iter().copied().max().unwrap_or(0);

    let mut tail = ((0.1 * fs).round() as usize).max(256);
    for flt in res.shared_filters.iter().chain(res.channels.iter().flat_map(|c| c.filters.iter())) {
        if is_valid_biquad(flt, fs) {
            let q_eff = if flt.kind.uses_q() { flt.q } else { 1.0 };
            let tau_s = q_eff / (PI * flt.freq_hz);
            let need = (8.0 * tau_s * fs).ceil() as usize;
            tail = tail.max(need);
        }
    }
    let tail = tail.clamp(256, 65_536);
    let n_taps = max_delay.saturating_add(tail).max(1);

    let preamp_db = if res.metrics.preamp_db.is_finite() { res.metrics.preamp_db } else { 0.0 };
    let mut slots = vec![vec![0.0_f64; n_taps]; n_hw];
    let mut populated = vec![false; n_hw];
    let mut buf = Vec::with_capacity(n_taps);

    for (ci, ch) in res.channels.iter().enumerate() {
        let hw = ch.channel;
        if hw >= n_hw {
            continue;
        }
        populated[hw] = true;
        let ch_gain_db = if ch.gain_db.is_finite() { ch.gain_db } else { 0.0 };
        let sign = if ch.is_effectively_inverted() { -1.0 } else { 1.0 };
        let gain_lin = sign * db_to_lin(preamp_db + ch_gain_db);
        let delay_idx = delay_samples[ci].min(n_taps - 1);

        buf.clear();
        buf.resize(n_taps, 0.0);
        buf[delay_idx] = gain_lin;
        for flt in res.shared_filters.iter().chain(&ch.filters) {
            if is_valid_biquad(flt, fs) {
                let bq = flt.biquad(fs);
                let (b0, b1, b2, a1, a2) = bq.coeffs();
                if b0.is_finite() && b1.is_finite() && b2.is_finite() && a1.is_finite() && a2.is_finite() {
                    bq.process(&mut buf);
                }
            }
        }
        for (dst, &src) in slots[hw].iter_mut().zip(&buf) {
            if src.is_finite() {
                *dst += src;
            }
        }
    }
    if !populated.iter().any(|&p| p) {
        return Err("no EQ channels available to synthesize impulse response".into());
    }
    for (hw, has) in populated.iter().enumerate() {
        if !*has {
            slots[hw][0] = 1.0;
        }
    }

    Ok((slots, fs.round().clamp(1.0, u32::MAX as f64) as u32))
}

#[cfg(test)]
mod tests {
    use super::synthesize_eq_irs;
    use sph_core::db_to_lin;
    use sph_core::eq::export::encode_wav_f32;
    use sph_core::eq::{input_from_planner_layout, optimize_eq, ChannelEq, EqConfig, EqFilter, FilterKind};
    use sph_core::planner::Layout;
    use std::f64::consts::PI;

    fn parse_wav_f32_channels(bytes: &[u8]) -> (u32, Vec<Vec<f64>>) {
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let mut pos = 12usize;
        let mut fmt_tag = 0u16;
        let mut n_ch = 0u16;
        let mut sr = 0u32;
        let mut bits = 0u16;
        let mut data_slice: &[u8] = &[];
        while pos + 8 <= bytes.len() {
            let id = &bytes[pos..pos + 4];
            let sz = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
            let body = &bytes[pos + 8..pos + 8 + sz];
            match id {
                b"fmt " => {
                    fmt_tag = u16::from_le_bytes(body[0..2].try_into().unwrap());
                    n_ch = u16::from_le_bytes(body[2..4].try_into().unwrap());
                    sr = u32::from_le_bytes(body[4..8].try_into().unwrap());
                    bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
                }
                b"data" => data_slice = body,
                _ => {}
            }
            pos += 8 + sz + (sz & 1);
        }
        assert_eq!(fmt_tag, 3, "expected IEEE float WAV");
        assert_eq!(bits, 32, "expected 32-bit float samples");
        let n_ch = n_ch as usize;
        let n_frames = data_slice.len() / (4 * n_ch);
        let mut chs = vec![Vec::with_capacity(n_frames); n_ch];
        for f in 0..n_frames {
            for (c, ch) in chs.iter_mut().enumerate() {
                let off = (f * n_ch + c) * 4;
                let sample = f32::from_le_bytes(data_slice[off..off + 4].try_into().unwrap());
                ch.push(sample as f64);
            }
        }
        (sr, chs)
    }

    fn dtft(ir: &[f64], f_hz: f64, fs: f64) -> (f64, f64) {
        let w = 2.0 * PI * f_hz / fs;
        let (mut re, mut im) = (0.0, 0.0);
        for (n, &x) in ir.iter().enumerate() {
            let (s, c) = (-w * n as f64).sin_cos();
            re += x * c;
            im += x * s;
        }
        (re, im)
    }

    #[test]
    fn synthesized_wav_matches_eq_transfer_response_and_normalizes_delays() {
        let fs = 48_000.0;
        let layout = Layout::default();
        let inp = input_from_planner_layout(&layout, fs).unwrap();
        let mut res = optimize_eq(&inp, &EqConfig::default());
        res.mimo_fir = None;
        res.config.sample_rate = fs;
        res.metrics.preamp_db = -3.0;
        res.shared_filters = vec![EqFilter {
            id: 1,
            channel: None,
            kind: FilterKind::Peaking,
            freq_hz: 80.0,
            gain_db: -6.0,
            q: 4.0,
            enabled: true,
        }];
        res.channels = vec![
            ChannelEq {
                channel: 0,
                label: "L".into(),
                is_sub: false,
                delay_ms: -1.5,
                gain_db: 1.5,
                invert: false,
                phase_deg: 0.0,
                filters: vec![],
            },
            ChannelEq {
                channel: 1,
                label: "Sub".into(),
                is_sub: true,
                delay_ms: 1.0,
                gain_db: -2.0,
                invert: true,
                phase_deg: 0.0,
                filters: vec![EqFilter {
                    id: 2,
                    channel: Some(1),
                    kind: FilterKind::Peaking,
                    freq_hz: 55.0,
                    gain_db: -4.0,
                    q: 3.0,
                    enabled: true,
                }],
            },
        ];

        let (irs, sr) = synthesize_eq_irs(&inp, &res).expect("should synthesize IRs");
        assert_eq!(sr, 48_000);
        let tap_refs: Vec<&[f64]> = irs.iter().map(Vec::as_slice).collect();
        let wav_bytes = encode_wav_f32(&tap_refs, sr);
        let (parsed_sr, parsed_chs) = parse_wav_f32_channels(&wav_bytes);
        assert_eq!(parsed_sr, 48_000);
        assert_eq!(parsed_chs.len(), 2);
        assert!(parsed_chs[0].len() >= 4800);

        let preamp = db_to_lin(res.metrics.preamp_db);
        let shift_ms = 1.5;
        for (ci, ch) in res.channels.iter().enumerate() {
            let mut shifted_ch = ch.clone();
            shifted_ch.delay_ms += shift_ms;
            for &f in &[30.0, 55.0, 80.0, 120.0, 500.0, 2000.0] {
                let expected = res.shared_filters.iter().fold(
                    shifted_ch.response(f, fs) * preamp,
                    |acc, flt| acc * flt.response(f, fs),
                );
                let (ar, ai) = dtft(&parsed_chs[ci], f, fs);
                let (er, ei) = (expected.re, expected.im);
                let mag_actual = (ar * ar + ai * ai).sqrt();
                let mag_expected = (er * er + ei * ei).sqrt();
                let err_db = (20.0 * mag_actual.log10() - 20.0 * mag_expected.log10()).abs();
                let phase_diff = (ai * er - ar * ei).atan2(ar * er + ai * ei).abs();
                assert!(err_db < 0.05, "ch {ci} @ {f} Hz mag err {err_db:.4} dB");
                assert!(phase_diff < 0.02, "ch {ci} @ {f} Hz phase err {phase_diff:.4} rad");
            }
        }
    }

    #[test]
    fn synthesize_eq_irs_rejects_empty_channels_and_invalid_sample_rate() {
        let layout = Layout::default();
        let mut inp = input_from_planner_layout(&layout, 48_000.0).unwrap();
        let mut res = optimize_eq(&inp, &EqConfig::default());
        res.mimo_fir = None;
        res.channels.clear();
        assert!(synthesize_eq_irs(&inp, &res).is_err());

        res = optimize_eq(&inp, &EqConfig::default());
        res.mimo_fir = None;
        res.config.sample_rate = 0.0;
        inp.fs = f64::NAN;
        assert!(synthesize_eq_irs(&inp, &res).is_err());
    }
}
