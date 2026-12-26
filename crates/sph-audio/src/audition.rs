//! Real-time EQ audition player: plays loudness-matched band-limited pink noise through the
//! active EQ filter bank with click-free Before/After crossfading, headroom protection, and
//! soft limiting.

use crate::devices::{build_stream_with_fallback, choose_output_config, find_device, host, is_demo_id};
use crate::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use sph_core::eq::EqResult;
use sph_core::filters::Biquad;
use sph_core::rng::Rng;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const BUILD_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DELAY_MS: f64 = 30.0;
const LIMIT_CEIL: f64 = 0.95;

/// Audition stimulus mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AuditionSignal {
    /// Band-limited full-range pink noise (25 Hz – 16 kHz).
    PinkFull = 0,
    /// Bass-focused pink noise (25 – 250 Hz) to isolate room modes and sub integration.
    PinkBass = 1,
}

impl AuditionSignal {
    pub fn from_index(idx: i32) -> Self {
        if idx == 1 {
            Self::PinkBass
        } else {
            Self::PinkFull
        }
    }

    fn from_u8(v: u8) -> Self {
        if v == 1 {
            Self::PinkBass
        } else {
            Self::PinkFull
        }
    }
}

/// One hardware channel's real-time EQ processing chain.
#[derive(Clone, Debug)]
pub struct AuditionChannel {
    pub channel: usize,
    pub gain_db: f64,
    pub delay_ms: f64,
    pub invert: bool,
    pub biquads: Vec<Biquad>,
}

/// Snapshot of the active EQ chain compiled for a specific sample rate.
#[derive(Clone, Debug, Default)]
pub struct AuditionChain {
    pub preamp_db: f64,
    pub shared: Vec<Biquad>,
    pub channels: Vec<AuditionChannel>,
}

impl AuditionChain {
    /// Compile enabled shared & per-channel filters from an [`EqResult`] at sample rate `fs`.
    pub fn from_eq_result(res: &EqResult, fs: f64) -> Self {
        let shared = res.shared_filters.iter().filter(|f| f.enabled).map(|f| f.biquad(fs)).collect();
        let channels = res
            .channels
            .iter()
            .map(|ch| AuditionChannel {
                channel: ch.channel,
                gain_db: ch.gain_db.clamp(-24.0, 12.0),
                delay_ms: ch.delay_ms.clamp(0.0, MAX_DELAY_MS),
                invert: ch.invert,
                biquads: ch.filters.iter().filter(|f| f.enabled).map(|f| f.biquad(fs)).collect(),
            })
            .collect();
        Self { preamp_db: res.metrics.preamp_db.clamp(-24.0, 0.0), shared, channels }
    }
}

/// Metadata reported when an audition stream starts successfully.
#[derive(Clone, Debug)]
pub struct AuditionStarted {
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub used_default_fallback: bool,
}

struct AuditionControl {
    stop: AtomicBool,
    bypass: AtomicBool,
    signal: AtomicU8,
    level_bits: AtomicU32,
    chain_version: AtomicU64,
    pending_chain: Mutex<Option<AuditionChain>>,
    error: Mutex<Option<String>>,
}

impl AuditionControl {
    fn new(level_dbfs: f32, bypass: bool, signal: AuditionSignal) -> Self {
        let clamped_db = level_dbfs.clamp(-40.0, -12.0);
        let gain = 10.0_f32.powf(clamped_db / 20.0);
        Self {
            stop: AtomicBool::new(false),
            bypass: AtomicBool::new(bypass),
            signal: AtomicU8::new(signal as u8),
            level_bits: AtomicU32::new(gain.to_bits()),
            chain_version: AtomicU64::new(0),
            pending_chain: Mutex::new(None),
            error: Mutex::new(None),
        }
    }

    fn set_error(&self, msg: String) {
        if let Ok(mut slot) = self.error.lock() {
            slot.get_or_insert(msg);
        }
    }
}

/// Live output-only stream for click-free Before/After EQ auditioning.
///
/// Dropping `AuditionPlayer` fades out cleanly and stops the output stream.
pub struct AuditionPlayer {
    ctrl: Arc<AuditionControl>,
    sample_rate: u32,
    thread: Option<JoinHandle<()>>,
}

impl AuditionPlayer {
    /// Start audition playback on `output_id` (or fall back to the OS default output device
    /// when `output_id` is `None` or a simulated demo device).
    pub fn start(
        output_id: Option<&str>,
        level_dbfs: f32,
        bypass: bool,
        signal: AuditionSignal,
        chain: AuditionChain,
    ) -> Result<(Self, AuditionStarted), AudioError> {
        let ctrl = Arc::new(AuditionControl::new(level_dbfs, bypass, signal));
        let ctrl_bg = ctrl.clone();
        let wanted = output_id.map(str::to_string);
        let (tx, rx) = mpsc::sync_channel::<Result<AuditionStarted, AudioError>>(1);
        let thread = std::thread::Builder::new()
            .name("sph-eq-audition".into())
            .spawn(move || {
                run_audition_thread(wanted.as_deref(), chain, ctrl_bg, tx);
            })
            .map_err(|e| AudioError::Backend(format!("failed to start audition thread: {e}")))?;
        let started = rx.recv_timeout(BUILD_TIMEOUT + Duration::from_secs(1)).map_err(|_| AudioError::Timeout)??;
        let sample_rate = started.sample_rate;
        Ok((Self { ctrl, sample_rate, thread: Some(thread) }, started))
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn set_bypass(&self, bypass: bool) {
        self.ctrl.bypass.store(bypass, Ordering::Relaxed);
    }

    pub fn set_signal(&self, signal: AuditionSignal) {
        self.ctrl.signal.store(signal as u8, Ordering::Relaxed);
    }

    pub fn update_chain(&self, chain: AuditionChain) {
        if let Ok(mut slot) = self.ctrl.pending_chain.lock() {
            *slot = Some(chain);
            self.ctrl.chain_version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn error(&self) -> Option<String> {
        self.ctrl.error.lock().ok().and_then(|e| e.clone())
    }
}

impl Drop for AuditionPlayer {
    fn drop(&mut self) {
        self.ctrl.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn resolve_output_device(output_id: Option<&str>) -> Result<(cpal::Device, bool), AudioError> {
    if let Some(id) = output_id.filter(|s| !s.is_empty() && !is_demo_id(s)) {
        if let Ok(dev) = find_device(id) {
            return Ok((dev, false));
        }
    }
    let dev = host()
        .default_output_device()
        .ok_or_else(|| AudioError::DeviceNotFound("no default audio output device available".into()))?;
    Ok((dev, true))
}

fn run_audition_thread(
    output_id: Option<&str>,
    initial_chain: AuditionChain,
    ctrl: Arc<AuditionControl>,
    ready_tx: mpsc::SyncSender<Result<AuditionStarted, AudioError>>,
) {
    let (dev, used_default_fallback) = match resolve_output_device(output_id) {
        Ok(pair) => pair,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    let cfg = match choose_output_config(&dev) {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    let fs = cfg.sample_rate();
    let channels = (cfg.channels() as usize).max(1);
    if fs == 0 {
        let _ = ready_tx.send(Err(AudioError::Backend("output device reported 0 Hz sample rate".into())));
        return;
    }
    let device_name = dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Audio output".into());
    let dsp = AuditionDsp::new(fs as f64, channels, initial_chain, ctrl.bypass.load(Ordering::Relaxed));
    let stream = match build_audition_stream(&dev, &cfg, dsp, ctrl.clone()) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    if let Err(e) = stream.play() {
        let _ = ready_tx.send(Err(AudioError::from(e)));
        return;
    }
    let _ = ready_tx.send(Ok(AuditionStarted { device_name, sample_rate: fs, channels, used_default_fallback }));

    while !ctrl.stop.load(Ordering::Relaxed) {
        if ctrl.error.lock().ok().and_then(|e| e.as_ref().map(|_| ())).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Let the audio callback complete its 20 ms fade-out before tearing down the stream.
    std::thread::sleep(Duration::from_millis(35));
    drop(stream);
}

macro_rules! with_audition_sample {
    ($fmt:expr, $func:ident, ( $($arg:expr),* )) => {
        match $fmt {
            SampleFormat::F32 => $func::<f32>($($arg),*),
            SampleFormat::I16 => $func::<i16>($($arg),*),
            SampleFormat::I32 => $func::<i32>($($arg),*),
            SampleFormat::I24 => $func::<cpal::I24>($($arg),*),
            SampleFormat::U16 => $func::<u16>($($arg),*),
            SampleFormat::I8 => $func::<i8>($($arg),*),
            SampleFormat::U8 => $func::<u8>($($arg),*),
            SampleFormat::F64 => $func::<f64>($($arg),*),
            other => Err(AudioError::UnsupportedFormat(other.to_string())),
        }
    };
}

fn build_audition_stream(
    dev: &cpal::Device,
    cfg: &cpal::SupportedStreamConfig,
    dsp: AuditionDsp,
    ctrl: Arc<AuditionControl>,
) -> Result<cpal::Stream, AudioError> {
    with_audition_sample!(cfg.sample_format(), build_audition_typed, (dev, cfg, dsp, ctrl))
}

fn build_audition_typed<T>(
    dev: &cpal::Device,
    cfg: &cpal::SupportedStreamConfig,
    dsp: AuditionDsp,
    ctrl: Arc<AuditionControl>,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let dsp_cell = Mutex::new(Some(dsp));
    build_stream_with_fallback(cfg, |config| {
        let channels = (config.channels as usize).max(1);
        let mut dsp =
            dsp_cell.lock().unwrap().take().unwrap_or_else(|| {
                AuditionDsp::new(config.sample_rate as f64, channels, AuditionChain::default(), true)
            });
        let ctrl_data = ctrl.clone();
        let ctrl_err = ctrl.clone();
        dev.build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                dsp.sync_from_control(&ctrl_data);
                let stop = ctrl_data.stop.load(Ordering::Relaxed);
                let bypass = ctrl_data.bypass.load(Ordering::Relaxed);
                let signal = AuditionSignal::from_u8(ctrl_data.signal.load(Ordering::Relaxed));
                let level = f32::from_bits(ctrl_data.level_bits.load(Ordering::Relaxed)) as f64;
                for frame in data.chunks_mut(channels) {
                    dsp.render_frame(frame, level, bypass, signal, stop);
                }
            },
            move |e| match e.kind() {
                cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied => {}
                _ => ctrl_err.set_error(e.to_string()),
            },
            Some(BUILD_TIMEOUT),
        )
    })
}

/// Transposed Direct Form II stateful biquad runner.
#[derive(Clone, Copy, Debug)]
struct BiquadState {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl BiquadState {
    fn new(bq: Biquad) -> Self {
        let (b0, b1, b2, a1, a2) = bq.coeffs();
        Self { b0, b1, b2, a1, a2, z1: 0.0, z2: 0.0 }
    }

    #[inline]
    fn tick(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        if y.is_finite() {
            y
        } else {
            self.z1 = 0.0;
            self.z2 = 0.0;
            0.0
        }
    }
}

/// Paul Kellet 7-pole pink noise generator (−3 dB/oct from white noise).
struct PinkNoise {
    rng: Rng,
    b: [f64; 7],
}

impl PinkNoise {
    fn new(seed: u64) -> Self {
        Self { rng: Rng::new(seed), b: [0.0; 7] }
    }

    #[inline]
    fn next_sample(&mut self) -> f64 {
        let w = self.rng.range(-1.0, 1.0);
        self.b[0] = 0.99886 * self.b[0] + w * 0.0555179;
        self.b[1] = 0.99332 * self.b[1] + w * 0.0750759;
        self.b[2] = 0.96900 * self.b[2] + w * 0.1538520;
        self.b[3] = 0.86650 * self.b[3] + w * 0.3104856;
        self.b[4] = 0.55000 * self.b[4] + w * 0.5329522;
        self.b[5] = -0.7616 * self.b[5] - w * 0.0168980;
        let pink = self.b[0] + self.b[1] + self.b[2] + self.b[3] + self.b[4] + self.b[5] + self.b[6] + w * 0.5362;
        self.b[6] = w * 0.115926;
        // Scale so RMS sits near ~0.35 (matches typical normalized pink noise headroom).
        pink * 0.11
    }
}

struct DelayLine {
    buf: Vec<f64>,
    pos: usize,
    delay_samples: usize,
}

impl DelayLine {
    fn new(delay_samples: usize) -> Self {
        let cap = delay_samples.max(1) + 1;
        Self { buf: vec![0.0; cap], pos: 0, delay_samples }
    }

    #[inline]
    fn tick(&mut self, x: f64) -> f64 {
        if self.delay_samples == 0 {
            return x;
        }
        let len = self.buf.len();
        self.buf[self.pos] = x;
        let read = (self.pos + len - self.delay_samples) % len;
        self.pos = (self.pos + 1) % len;
        self.buf[read]
    }
}

struct ChannelProcessor {
    channel: usize,
    gain_linear: f64,
    biquads: Vec<BiquadState>,
    delay: DelayLine,
}

/// Real-time sample-by-sample audition DSP engine (testable offline without audio hardware).
pub(crate) struct AuditionDsp {
    fs: f64,
    out_channels: usize,
    noise: PinkNoise,
    full_hpf: BiquadState,
    full_lpf: BiquadState,
    bass_hpf: BiquadState,
    bass_lpf1: BiquadState,
    bass_lpf2: BiquadState,
    preamp_linear: f64,
    shared: Vec<BiquadState>,
    channels: Vec<ChannelProcessor>,
    /// Linear crossfade: `0.0` = Bypassed (Before), `1.0` = EQ Active (After).
    wet_mix: f64,
    /// Linear envelope: `0.0` = silent, `1.0` = playing.
    env: f64,
    ramp_step: f64,
    env_step: f64,
    seen_version: u64,
}

impl AuditionDsp {
    pub(crate) fn new(fs: f64, out_channels: usize, chain: AuditionChain, initial_bypass: bool) -> Self {
        let fs = if fs.is_finite() && fs > 1000.0 { fs } else { 48_000.0 };
        let mut dsp = Self {
            fs,
            out_channels: out_channels.max(1),
            noise: PinkNoise::new(0x5A17_E0A1),
            full_hpf: BiquadState::new(Biquad::highpass(fs, 25.0, 0.707)),
            full_lpf: BiquadState::new(Biquad::lowpass(fs, (16_000.0_f64).min(0.45 * fs), 0.707)),
            bass_hpf: BiquadState::new(Biquad::highpass(fs, 25.0, 0.707)),
            bass_lpf1: BiquadState::new(Biquad::lowpass(fs, 250.0, 0.707)),
            bass_lpf2: BiquadState::new(Biquad::lowpass(fs, 250.0, 0.707)),
            preamp_linear: 1.0,
            shared: Vec::new(),
            channels: Vec::new(),
            wet_mix: if initial_bypass { 0.0 } else { 1.0 },
            env: 0.0,
            ramp_step: 1.0 / (0.015 * fs).max(1.0),
            env_step: 1.0 / (0.020 * fs).max(1.0),
            seen_version: 0,
        };
        dsp.install_chain(chain);
        dsp
    }

    fn install_chain(&mut self, chain: AuditionChain) {
        self.preamp_linear = 10.0_f64.powf(chain.preamp_db.clamp(-24.0, 0.0) / 20.0);
        self.shared = chain.shared.into_iter().map(BiquadState::new).collect();
        let mut mapped: Vec<ChannelProcessor> = chain
            .channels
            .into_iter()
            .filter(|ch| ch.channel < self.out_channels)
            .map(|ch| {
                let sign = if ch.invert { -1.0 } else { 1.0 };
                let gain_linear = sign * 10.0_f64.powf(ch.gain_db.clamp(-24.0, 12.0) / 20.0);
                let delay_samples = (ch.delay_ms.clamp(0.0, MAX_DELAY_MS) * self.fs / 1000.0).round() as usize;
                ChannelProcessor {
                    channel: ch.channel,
                    gain_linear,
                    biquads: ch.biquads.into_iter().map(BiquadState::new).collect(),
                    delay: DelayLine::new(delay_samples),
                }
            })
            .collect();
        if mapped.is_empty() {
            // Fallback for stereo desktop/headphone auditioning when no channel index matches.
            let n = self.out_channels.min(2);
            for ch in 0..n {
                mapped.push(ChannelProcessor {
                    channel: ch,
                    gain_linear: 1.0,
                    biquads: Vec::new(),
                    delay: DelayLine::new(0),
                });
            }
        }
        self.channels = mapped;
    }

    fn sync_from_control(&mut self, ctrl: &AuditionControl) {
        let ver = ctrl.chain_version.load(Ordering::Acquire);
        if ver != self.seen_version {
            if let Ok(mut guard) = ctrl.pending_chain.try_lock() {
                if let Some(next) = guard.take() {
                    self.install_chain(next);
                    self.seen_version = ver;
                }
            }
        }
    }

    #[inline]
    fn soft_limit(x: f64) -> f32 {
        if !x.is_finite() {
            return 0.0;
        }
        (LIMIT_CEIL * (x / LIMIT_CEIL).tanh()) as f32
    }

    /// Generate one frame of audio into `frame`.
    pub(crate) fn render_frame<T>(
        &mut self,
        frame: &mut [T],
        level: f64,
        bypass: bool,
        signal: AuditionSignal,
        stop: bool,
    ) where
        T: SizedSample + FromSample<f32>,
    {
        frame.fill(T::EQUILIBRIUM);
        let target_env = if stop { 0.0 } else { 1.0 };
        if self.env < target_env {
            self.env = (self.env + self.env_step).min(target_env);
        } else if self.env > target_env {
            self.env = (self.env - self.env_step).max(target_env);
        }
        if stop && self.env <= 1e-6 {
            return;
        }

        let target_wet = if bypass { 0.0 } else { 1.0 };
        if self.wet_mix < target_wet {
            self.wet_mix = (self.wet_mix + self.ramp_step).min(target_wet);
        } else if self.wet_mix > target_wet {
            self.wet_mix = (self.wet_mix - self.ramp_step).max(target_wet);
        }

        let raw = self.noise.next_sample();
        // Run both shaping paths continuously so switching Full ↔ Bass never clicks.
        let full_s = self.full_lpf.tick(self.full_hpf.tick(raw));
        let bass_s = self.bass_lpf2.tick(self.bass_lpf1.tick(self.bass_hpf.tick(raw))) * 1.45;
        let src = match signal {
            AuditionSignal::PinkFull => full_s,
            AuditionSignal::PinkBass => bass_s,
        };

        let dry_base = src * self.preamp_linear;
        let mut wet_shared = dry_base;
        for bq in &mut self.shared {
            wet_shared = bq.tick(wet_shared);
        }

        let scale = level * self.env;
        let dry_w = 1.0 - self.wet_mix;
        let wet_w = self.wet_mix;

        for ch in &mut self.channels {
            let mut wet = wet_shared;
            for bq in &mut ch.biquads {
                wet = bq.tick(wet);
            }
            wet = ch.delay.tick(wet) * ch.gain_linear;
            let mixed = (dry_base * dry_w + wet * wet_w) * scale;
            if ch.channel < frame.len() {
                frame[ch.channel] = T::from_sample(Self::soft_limit(mixed));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_mono(dsp: &mut AuditionDsp, n: usize, level: f64, bypass: bool, signal: AuditionSignal) -> Vec<f32> {
        let mut out = Vec::with_capacity(n);
        let mut frame = [0.0f32; 2];
        for _ in 0..n {
            dsp.render_frame(&mut frame, level, bypass, signal, false);
            out.push(frame[0]);
        }
        out
    }

    fn goertzel_power(samples: &[f32], fs: f64, freq_hz: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * freq_hz / fs;
        let coeff = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0, 0.0);
        for &x in samples {
            let s0 = x as f64 + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - coeff * s1 * s2) / (samples.len().max(1) as f64)
    }

    #[test]
    fn bass_signal_concentrates_energy_below_250_hz() {
        let fs = 48_000.0;
        let mut dsp = AuditionDsp::new(fs, 2, AuditionChain::default(), true);
        let buf = render_mono(&mut dsp, 24_000, 0.25, true, AuditionSignal::PinkBass);
        let body = &buf[4_000..];
        let low = goertzel_power(body, fs, 80.0);
        let high = goertzel_power(body, fs, 2_000.0);
        assert!(low > high * 100.0, "expected strong low-pass attenuation: low={low}, high={high}");
    }

    #[test]
    fn eq_bypass_toggle_audibly_applies_deep_peaking_cut_without_clipping() {
        let fs = 48_000.0;
        let chain =
            AuditionChain { preamp_db: 0.0, shared: vec![Biquad::peaking(fs, 80.0, 3.0, -15.0)], channels: Vec::new() };
        let mut dsp_dry = AuditionDsp::new(fs, 2, chain.clone(), true);
        let mut dsp_wet = AuditionDsp::new(fs, 2, chain, false);
        let dry = render_mono(&mut dsp_dry, 24_000, 0.25, true, AuditionSignal::PinkBass);
        let wet = render_mono(&mut dsp_wet, 24_000, 0.25, false, AuditionSignal::PinkBass);
        let p_dry = goertzel_power(&dry[4_000..], fs, 80.0);
        let p_wet = goertzel_power(&wet[4_000..], fs, 80.0);
        assert!(p_wet < p_dry * 0.15, "expected -15 dB cut at 80 Hz: p_dry={p_dry}, p_wet={p_wet}");
        assert!(wet.iter().all(|s| s.is_finite() && s.abs() <= LIMIT_CEIL as f32 + 1e-4));
    }

    #[test]
    fn soft_limiter_bounds_extreme_levels() {
        assert!(AuditionDsp::soft_limit(1000.0) <= LIMIT_CEIL as f32 + 1e-5);
        assert!(AuditionDsp::soft_limit(-1000.0) >= -(LIMIT_CEIL as f32) - 1e-5);
        assert_eq!(AuditionDsp::soft_limit(f64::NAN), 0.0);
    }
}
