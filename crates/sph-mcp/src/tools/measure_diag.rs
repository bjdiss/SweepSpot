//! Post-capture analysis failure diagnostics and passive preflight microphone checks.

use crate::safety::round_f64;
use serde_json::{json, Value};
use sph_audio::{InputMeter, Monitor};
use sph_core::analysis::AnalysisError;
use sph_core::channels::Role;
use sph_core::plan::{EventKind, MeasurementPlan};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

const MIN_AMP_FLOOR: f64 = 1e-12;
const EVENT_PAD_S: f64 = 0.25;
const SILENT_PEAK_DBFS: f64 = -55.0;
const LOW_SNR_PEAK_DBFS: f64 = -40.0;
const MIN_EVENT_SNR_DB: f64 = 6.0;
const DEAD_ZERO_PEAK: f32 = 1e-7;
const CLIP_PEAK_DBFS: f64 = -0.5;
const HIGH_NOISE_RMS_DBFS: f64 = -35.0;
const PREFLIGHT_DURATION_MS: u64 = 300;
const PREFLIGHT_STEP_MS: u64 = 50;

#[derive(Clone, Copy, Debug)]
struct WindowLevels {
    peak_dbfs: f64,
    rms_dbfs: f64,
}

#[derive(Clone, Debug)]
struct EventDiag {
    ch: usize,
    label: &'static str,
    kind: &'static str,
    peak_dbfs: f64,
    rms_dbfs: f64,
    snr_db: Option<f64>,
    quiet: bool,
}

fn lin_to_dbfs(lin: f64) -> f64 {
    if !lin.is_finite() || lin <= 0.0 {
        f64::NEG_INFINITY
    } else {
        20.0 * lin.max(MIN_AMP_FLOOR).log10()
    }
}

fn fmt_dbfs(db: f64) -> String {
    if db.is_finite() {
        format!("{db:.1} dBFS")
    } else {
        "-inf dBFS".into()
    }
}

fn window_levels(samples: &[f32]) -> WindowLevels {
    let (mut peak, mut sum_sq) = (0.0f64, 0.0f64);
    for &raw in samples {
        let v = if raw.is_finite() { raw as f64 } else { 0.0 };
        peak = peak.max(v.abs());
        sum_sq += v * v;
    }
    let rms = if samples.is_empty() { 0.0 } else { (sum_sq / samples.len() as f64).sqrt() };
    WindowLevels { peak_dbfs: lin_to_dbfs(peak), rms_dbfs: lin_to_dbfs(rms) }
}

fn kind_label(kind: EventKind) -> &'static str {
    match kind {
        EventKind::ReferenceFirst => "ref sweep",
        EventKind::Speaker => "sweep",
        EventKind::Probe => "probe",
        EventKind::ReferenceLast => "ref repeat",
        EventKind::ChirpFirst => "chirp start",
        EventKind::ChirpLast => "chirp end",
    }
}

fn role_name(roles: &[Role], ch: usize) -> &'static str {
    roles.get(ch).map_or("Speaker", |r| r.name())
}

fn collect_event_diags(
    samples: &[f32],
    input_rate: f64,
    plan: &MeasurementPlan,
    roles: &[Role],
) -> (f64, Vec<EventDiag>) {
    let valid_rate = input_rate.is_finite() && input_rate > 0.0 && plan.fs > 0;
    let scale = if valid_rate { input_rate / plan.fs as f64 } else { 0.0 };
    let pad = if valid_rate { (EVENT_PAD_S * input_rate).round().max(0.0) } else { 0.0 };
    let len = samples.len() as f64;
    let pre_end = if valid_rate && !samples.is_empty() {
        let pre_plan = plan.events.first().map_or(0, |e| e.start) as f64;
        (pre_plan * scale).round().clamp(0.0, len) as usize
    } else {
        0
    };
    let preroll = window_levels(&samples[..pre_end]).rms_dbfs;
    let diags = plan
        .events
        .iter()
        .map(|ev| {
            let levels = if valid_rate && !samples.is_empty() {
                let start = (ev.start as f64 * scale - pad).round().clamp(0.0, len) as usize;
                let end = ((ev.start as f64 + plan.event_len(ev) as f64) * scale + pad).round().clamp(start as f64, len)
                    as usize;
                window_levels(&samples[start..end])
            } else {
                WindowLevels { peak_dbfs: f64::NEG_INFINITY, rms_dbfs: f64::NEG_INFINITY }
            };
            let snr_db = preroll.is_finite().then_some(levels.rms_dbfs - preroll);
            let quiet = levels.peak_dbfs < SILENT_PEAK_DBFS
                || (snr_db.is_some_and(|s| s < MIN_EVENT_SNR_DB) && levels.peak_dbfs < LOW_SNR_PEAK_DBFS);
            EventDiag {
                ch: ev.channel,
                label: role_name(roles, ev.channel),
                kind: kind_label(ev.kind),
                peak_dbfs: levels.peak_dbfs,
                rms_dbfs: levels.rms_dbfs,
                snr_db,
                quiet,
            }
        })
        .collect();
    (preroll, diags)
}

fn format_unique_channels(channels: impl IntoIterator<Item = usize>, roles: &[Role]) -> String {
    let mut seen = BTreeSet::new();
    let parts: Vec<_> = channels
        .into_iter()
        .filter(|&ch| seen.insert(ch))
        .map(|ch| format!("ch {} ({})", ch + 1, role_name(roles, ch)))
        .collect();
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(", ")
    }
}

fn format_event_line(ev: &EventDiag) -> String {
    let snr = match ev.snr_db {
        Some(v) if v.is_finite() => format!(", SNR {v:+.1} dB"),
        Some(_) => ", SNR -inf dB".into(),
        None => String::new(),
    };
    let (p, r, tag) = (fmt_dbfs(ev.peak_dbfs), fmt_dbfs(ev.rms_dbfs), if ev.quiet { "quiet/silent" } else { "signal" });
    format!("  - ch {} ({}, {}): peak {p}, RMS {r}{snr} [{tag}]", ev.ch + 1, ev.label, ev.kind)
}

/// Produce an actionable, per-channel diagnostic message when [`sph_core::analysis::analyze`] fails.
pub fn diagnose_analysis_failure(
    err: &AnalysisError,
    samples: &[f32],
    input_rate: f64,
    plan: &MeasurementPlan,
    roles: &[Role],
) -> String {
    let overall = window_levels(samples);
    let (preroll, events) = collect_event_diags(samples, input_rate, plan, roles);
    let all_quiet = matches!(err, AnalysisError::Silence) || (!events.is_empty() && events.iter().all(|e| e.quiet));
    let any_quiet = events.iter().any(|e| e.quiet);
    let (op, or_, pf) = (fmt_dbfs(overall.peak_dbfs), fmt_dbfs(overall.rms_dbfs), fmt_dbfs(preroll));
    if all_quiet {
        let silent_chs: Vec<usize> =
            if events.is_empty() { plan.speakers.clone() } else { events.iter().map(|e| e.ch).collect() };
        let mut lines = vec![
            format!("no usable sweep signal recorded across all scheduled channels: {err}"),
            format!("recording overall: peak {op}, RMS {or_}, pre-roll floor {pf}"),
            format!("silent channels: {}", format_unique_channels(silent_chs, roles)),
        ];
        lines.extend(events.iter().map(format_event_line));
        lines.extend([
            "troubleshooting:".into(),
            "  - check DAC / amplifier power, mute switch, and playback volume".into(),
            "  - check output device routing and channel mapping".into(),
            "  - check OS microphone mute, privacy/permissions, and input gain".into(),
        ]);
        return lines.join("\n");
    }

    if any_quiet {
        let healthy_set: BTreeSet<usize> = events.iter().filter(|e| !e.quiet).map(|e| e.ch).collect();
        let quiet_chs: Vec<usize> = events.iter().filter(|e| e.quiet).map(|e| e.ch).collect();
        let silent_only: Vec<usize> = quiet_chs.iter().copied().filter(|ch| !healthy_set.contains(ch)).collect();
        let bad = if silent_only.is_empty() { quiet_chs } else { silent_only };
        let mut lines = vec![
            format!("deconvolution / analysis failed: {err}"),
            format!("recording overall: peak {op}, RMS {or_}, pre-roll floor {pf}"),
            format!("healthy channels: {}", format_unique_channels(healthy_set, roles)),
            format!("silent/weak channels: {}", format_unique_channels(bad, roles)),
        ];
        lines.extend(events.iter().map(format_event_line));
        return lines.join("\n");
    }

    format!("deconvolution / analysis failed: {err} (recording peak {op}, RMS {or_})")
}

/// Run a quick 300 ms passive microphone capture before live measurements to catch dead mics or clipping.
pub fn run_preflight_mic_check(input_id: &str, is_demo: bool) -> Result<Value, String> {
    if is_demo {
        return Ok(json!({ "checked": true, "skipped_demo": true }));
    }
    let meter = Arc::new(InputMeter::new());
    let monitor = Monitor::start(input_id, meter.clone());
    let mut frames = 0usize;
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;

    let steps = (PREFLIGHT_DURATION_MS / PREFLIGHT_STEP_MS).max(1);
    for _ in 0..steps {
        std::thread::sleep(Duration::from_millis(PREFLIGHT_STEP_MS));
        let r = meter.take();
        if r.frames > 0 {
            sum_sq += r.mean_square * r.frames as f64;
            frames += r.frames;
            peak = peak.max(r.peak);
        }
    }
    drop(monitor);

    if let Some(err) = meter.error() {
        return Err(format!("preflight mic check failed: {err}"));
    }
    if frames == 0 {
        return Err(
            "preflight mic check failed: microphone delivered 0 samples (check permissions, mute switch, USB connection, or device ID)."
                .into(),
        );
    }
    if peak < DEAD_ZERO_PEAK {
        return Err(
            "preflight mic check failed: input appears completely silent (dead digital zero). Check microphone mute switch, USB connection, or OS microphone permissions/selection."
                .into(),
        );
    }

    let rms_dbfs = lin_to_dbfs((sum_sq / frames as f64).sqrt());
    let peak_dbfs = lin_to_dbfs(peak as f64);
    if peak_dbfs >= CLIP_PEAK_DBFS {
        return Err(format!(
            "preflight mic check failed: ambient input is clipping ({peak_dbfs:.1} dBFS). Lower microphone gain or reduce room noise before measuring."
        ));
    }

    let warning = (rms_dbfs > HIGH_NOISE_RMS_DBFS)
        .then(|| format!("ambient room noise is high ({rms_dbfs:.1} dBFS RMS) and may lower low-frequency SNR"));

    Ok(json!({
        "checked": true,
        "skipped_demo": false,
        "duration_ms": PREFLIGHT_DURATION_MS,
        "ambient_rms_dbfs": round_f64(rms_dbfs, 2),
        "ambient_peak_dbfs": round_f64(peak_dbfs, 2),
        "warning": warning,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::plan::PlanSettings;

    fn stereo_plan() -> MeasurementPlan {
        MeasurementPlan::new(48_000, &[0, 1], &PlanSettings::default()).unwrap()
    }

    fn fill_sine(buf: &mut [f32], start: usize, end: usize, amp: f32, fs: f64) {
        let len = buf.len();
        let clamped_start = start.min(len);
        let clamped_end = end.min(len);
        for (i, sample) in buf[clamped_start..clamped_end].iter_mut().enumerate() {
            *sample = amp * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / fs).sin() as f32;
        }
    }

    #[test]
    fn all_silent_with_silence_error_names_all_channels() {
        let plan = stereo_plan();
        let buf = vec![0.0f32; plan.total_len];
        let roles = [Role::Left, Role::Right];
        let msg = diagnose_analysis_failure(&AnalysisError::Silence, &buf, 48_000.0, &plan, &roles);
        assert!(msg.contains("ch 1 (Left)"), "missing ch 1: {msg}");
        assert!(msg.contains("ch 2 (Right)"), "missing ch 2: {msg}");
        assert!(msg.contains("-inf dBFS"), "expected -inf dBFS: {msg}");
        assert!(msg.contains("DAC"), "missing DAC hint: {msg}");
        assert!(msg.contains("microphone"), "missing mic hint: {msg}");
    }

    #[test]
    fn all_silent_with_speaker_not_detected_names_all_channels() {
        let plan = stereo_plan();
        let buf = vec![0.0f32; plan.total_len];
        let roles = [Role::Left, Role::Right];
        let err = AnalysisError::SpeakerNotDetected { channel: 0 };
        let msg = diagnose_analysis_failure(&err, &buf, 48_000.0, &plan, &roles);
        assert!(msg.contains("ch 1 (Left)"), "missing ch 1: {msg}");
        assert!(msg.contains("ch 2 (Right)"), "missing ch 2: {msg}");
        assert!(msg.contains("silent channels:"), "missing silent channels header: {msg}");
    }

    #[test]
    fn single_silent_channel_distinguishes_healthy_and_silent() {
        let plan = stereo_plan();
        let mut buf = vec![0.0f32; plan.total_len];
        for ev in &plan.events {
            if ev.channel == 0 {
                fill_sine(&mut buf, ev.start, ev.start + plan.event_len(ev), 0.25, 48_000.0);
            }
        }
        let roles = [Role::Left, Role::Right];
        let err = AnalysisError::SpeakerNotDetected { channel: 1 };
        let msg = diagnose_analysis_failure(&err, &buf, 48_000.0, &plan, &roles);
        assert!(msg.contains("healthy channels: ch 1 (Left)"), "unexpected healthy line: {msg}");
        assert!(msg.contains("silent/weak channels: ch 2 (Right)"), "unexpected silent line: {msg}");
        assert!(msg.contains("output channel 2"), "should include original error: {msg}");
    }

    #[test]
    fn empty_buffer_and_bad_rates_never_panic() {
        let plan = stereo_plan();
        let roles = [];
        for rate in [0.0, -48_000.0, f64::NAN, f64::INFINITY] {
            let msg = diagnose_analysis_failure(&AnalysisError::RecordingTooShort, &[], rate, &plan, &roles);
            assert!(msg.contains("ch 1 (Speaker)"), "missing fallback role ch 1 for rate {rate}: {msg}");
            assert!(msg.contains("ch 2 (Speaker)"), "missing fallback role ch 2 for rate {rate}: {msg}");
        }
    }

    #[test]
    fn low_snr_against_noisy_preroll_flags_quiet_event() {
        let plan = stereo_plan();
        let mut buf = vec![0.0f32; plan.total_len];
        fill_sine(&mut buf, 0, plan.total_len, 0.004, 48_000.0);
        for ev in &plan.events {
            if ev.channel == 0 {
                fill_sine(&mut buf, ev.start, ev.start + plan.event_len(ev), 0.2, 48_000.0);
            }
        }
        let roles = [Role::Left, Role::Right];
        let err = AnalysisError::SpeakerNotDetected { channel: 1 };
        let msg = diagnose_analysis_failure(&err, &buf, 48_000.0, &plan, &roles);
        assert!(msg.contains("healthy channels: ch 1 (Left)"), "expected ch 1 healthy: {msg}");
        assert!(msg.contains("silent/weak channels: ch 2 (Right)"), "expected ch 2 quiet via low SNR: {msg}");
    }

    #[test]
    fn all_healthy_returns_concise_summary() {
        let plan = stereo_plan();
        let mut buf = vec![0.0f32; plan.total_len];
        for ev in &plan.events {
            fill_sine(&mut buf, ev.start, ev.start + plan.event_len(ev), 0.25, 48_000.0);
        }
        let roles = [Role::Left, Role::Right];
        let err = AnalysisError::ClockMismatch(2500.0);
        let msg = diagnose_analysis_failure(&err, &buf, 48_000.0, &plan, &roles);
        assert!(msg.starts_with("deconvolution / analysis failed:"), "unexpected prefix: {msg}");
        assert!(msg.contains("2500 ppm"), "missing clock mismatch: {msg}");
    }

    #[test]
    fn preflight_skips_demo_devices() {
        let res = run_preflight_mic_check("demo", true).unwrap();
        assert_eq!(res, json!({ "checked": true, "skipped_demo": true }));
    }
}
