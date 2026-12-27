//! Actionable subwoofer configuration guidance (AVR/DSP settings + plate-amp knobs) for both
//! measured sessions and 3D Room Planner predictions.

use crate::hardware::HardwareProfile;
use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::helpers::{opt_bool, opt_f64, opt_str, parse_crossover_mode};
use crate::tools::live_reload::{attach_live_reload, ensure_desktop_layout_handover, sync_modified_layout_to_desktop};
use serde_json::{json, Value};
use sph_core::crossover::DEFAULT_CANDIDATES_HZ;
use sph_core::layout_file::sanitize_layout;
use sph_core::planner::{analyze, Layout};
use sph_core::sub_config::{clamp_crossover_hz, CrossoverFilterMode, SubHardwareReadout};
use sph_core::SPEED_OF_SOUND;

const FT_PER_M: f64 = 1.0 / 0.3048;

pub struct SubConfigEntry {
    pub label: String,
    pub delay_ms: f64,
    pub invert: bool,
    pub phase_deg: f64,
    pub gain_db: f64,
    pub physical_distance_m: Option<f64>,
}

/// Build an actionable, hardware-adapted subwoofer setup guide (AVR/DSP + subwoofer plate-amp
/// controls) from either measured alignment results or 3D Room Planner predictions.
pub fn build_hardware_setup_guide(
    crossover_hz: f64,
    crossover_mode: CrossoverFilterMode,
    subs: &[SubConfigEntry],
    hw: Option<&HardwareProfile>,
    speed_of_sound: f64,
    source: &str,
) -> Value {
    let fc = clamp_crossover_hz(crossover_hz);
    let mains_hpf = crossover_mode == CrossoverFilterMode::Lr24Both;
    let supports_delay = hw.and_then(|h| h.supports_delay).unwrap_or(true);
    let supports_continuous_phase = hw.and_then(|h| h.supports_continuous_phase).unwrap_or(false);
    let max_delay_ms = hw.and_then(|h| h.max_delay_ms);

    let mut warnings = Vec::new();
    let mut sub_rows = Vec::with_capacity(subs.len());
    for entry in subs {
        let readout = SubHardwareReadout::compute(entry.delay_ms, fc, speed_of_sound, entry.physical_distance_m);
        if let Some(lim) = max_delay_ms {
            if entry.delay_ms.abs() > lim + 0.05 {
                warnings.push(format!(
                    "{}: optimal delay {:+.2} ms exceeds hardware max_delay_ms ({lim:.1} ms); use polarity/phase dial or reposition closer to match mains.",
                    entry.label, entry.delay_ms
                ));
            }
        }
        let eff_phase = (if entry.invert { 180.0 } else { 0.0 } + entry.phase_deg).rem_euclid(360.0);
        let polarity_label = if (eff_phase - 180.0).abs() < 45.0 { "180° (Inverted)" } else { "0° (Normal)" };
        let phase_dial_advice = if supports_delay {
            format!(
                "Set plate-amp phase to {polarity_label} and handle fine timing via AVR/DSP delay ({:+.2} ms / {}).",
                entry.delay_ms,
                readout.format_compact()
            )
        } else if supports_continuous_phase {
            let total_phase = (eff_phase + readout.phase_deg).rem_euclid(360.0);
            format!(
                "No DSP delay available: set plate-amp continuous phase dial to ~{:.0}° (closest to {:+.2} ms at {:.0} Hz).",
                total_phase, entry.delay_ms, fc
            )
        } else {
            let total_phase = (eff_phase + readout.phase_deg).rem_euclid(360.0);
            let switch_0_180 = if (90.0..270.0).contains(&total_phase) { "180° (Inverted)" } else { "0° (Normal)" };
            format!("No DSP delay available: set plate-amp 0°/180° phase switch to {switch_0_180}.")
        };

        let gain_advice = if entry.gain_db.abs() < 0.4 {
            "Keep current subwoofer volume/gain".to_string()
        } else if entry.gain_db > 0.0 {
            format!("Raise subwoofer trim/volume by {:+.1} dB", entry.gain_db)
        } else {
            format!("Lower subwoofer trim/volume by {:+.1} dB", entry.gain_db)
        };

        sub_rows.push(json!({
            "label": entry.label,
            "delay_ms": round_f64(entry.delay_ms, 2),
            "invert": entry.invert,
            "phase_deg": round_f64(eff_phase, 1),
            "gain_db": round_f64(entry.gain_db, 2),
            "physical_distance_m": entry.physical_distance_m.and_then(|d| round_f64(d, 3)),
            "avr_distance_m": readout.avr_distance_m.and_then(|d| round_f64(d, 3)),
            "avr_distance_ft": readout.avr_distance_m.and_then(|d| round_f64(d * FT_PER_M, 2)),
            "avr_distance_delta_cm": round_f64(readout.avr_delta_m * 100.0, 1),
            "equivalent_phase_at_xo_deg": round_f64(readout.phase_deg, 1),
            "readout": readout.format_compact(),
            "plate_amp_phase": phase_dial_advice,
            "plate_amp_gain": gain_advice,
        }));
    }

    let lpf_knob = if mains_hpf {
        format!(
            "Set subwoofer Low-Pass Filter (LPF) knob to LFE / Bypass / maximum (~120-200 Hz) so the AVR/DSP handles the {fc:.0} Hz LR24 crossover cleanly without double-filtering."
        )
    } else {
        format!(
            "Mains are running full-range: set subwoofer Low-Pass Filter (LPF) knob to ~{fc:.0} Hz to blend smoothly below the mains."
        )
    };
    let mains_setting = if mains_hpf {
        format!("Set main speakers to 'Small' (or enable LR24 High-Pass Filter at {fc:.0} Hz).")
    } else {
        format!("Main speakers remain Full-Range / 'Large'; low-pass subwoofer only at {fc:.0} Hz.")
    };

    let mut checklist = vec![
        mains_setting.clone(),
        lpf_knob.clone(),
        "Set AVR LFE Low-Pass Filter (if separate from speaker crossover) to 120 Hz.".to_string(),
    ];
    for row in &sub_rows {
        let lbl = row["label"].as_str().unwrap_or("Subwoofer");
        let phase = row["plate_amp_phase"].as_str().unwrap_or("");
        let gain = row["plate_amp_gain"].as_str().unwrap_or("");
        checklist.push(format!("{lbl}: {phase} {gain}."));
    }
    if source == "planner_prediction" {
        checklist.push(
            "Verify in-room with a quick measurement sweep (`run_measurement`) and `align_subwoofers` once dialed in."
                .into(),
        );
    }

    json!({
        "source": source,
        "crossover_hz": round_f64(fc, 1),
        "crossover_mode": if mains_hpf { "lr24_both" } else { "mains_full_range" },
        "avr_or_dsp": {
            "mains_setting": mains_setting,
            "lfe_low_pass_hz": 120,
            "dsp_target": hw.and_then(|h| h.dsp_target.as_deref()),
        },
        "plate_amp_lpf_knob": lpf_knob,
        "subwoofers": sub_rows,
        "checklist": checklist,
        "warnings": warnings,
    })
}

fn planner_sub_entries(layout: &Layout, an: &sph_core::planner::Analysis) -> Vec<SubConfigEntry> {
    layout
        .speakers
        .iter()
        .enumerate()
        .filter(|(_, sp)| sp.is_active_sub())
        .map(|(i, sp)| {
            let align = an.sub_alignments.iter().find(|a| a.speaker_index == i);
            let tune = align.map(|a| a.tune()).unwrap_or_else(|| sp.sub_tune.clamped());
            SubConfigEntry {
                label: layout.speaker_display_name(i),
                delay_ms: tune.delay_ms,
                invert: tune.invert,
                phase_deg: tune.phase_deg,
                gain_db: tune.gain_db,
                physical_distance_m: Some(sp.pos.dist(&layout.seat)),
            }
        })
        .collect()
}

/// Recommend crossover frequency and full subwoofer setup from the active 3D Room Planner layout
/// when no real subwoofer measurements are loaded yet (or when `source='planner'` is requested).
pub fn planner_recommend_crossover(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let sub_count = state.layout.speakers.iter().filter(|s| s.is_active_sub()).count();
    if sub_count == 0 {
        return Ok(json!({
            "source": "planner_prediction",
            "sub_count": 0,
            "hint": "No subwoofer is currently in the 3D Room Planner (and no measured subwoofer exists in the session). Add a subwoofer with room_layout_manage(action='upsert_speaker', role='sub') or run a measurement first.",
        }));
    }

    let mode = match opt_str(args, "crossover_mode") {
        Some(s) => parse_crossover_mode(Some(s))?,
        None => state.layout.crossover_mode,
    };
    let candidates_hz: Vec<f64> = args
        .get("candidates_hz")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_f64).filter(|f| f.is_finite()).collect())
        .filter(|v: &Vec<f64>| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_CANDIDATES_HZ.to_vec());

    let mut evaluated = Vec::with_capacity(candidates_hz.len());
    for &fc in &candidates_hz {
        let mut work = state.layout.clone();
        work.auto_crossover = false;
        work.crossover_hz = clamp_crossover_hz(fc);
        work.crossover_mode = mode;
        sanitize_layout(&mut work);
        let an = analyze(&work);
        let entries = planner_sub_entries(&work, &an);
        evaluated.push((fc, an.scores.overall, an.scores.rough_db, work, an, entries));
    }

    evaluated.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.2.total_cmp(&b.2)));
    let (best_fc, best_score, best_rough, best_layout, best_an, best_entries) =
        evaluated.first().ok_or("no crossover candidates evaluated")?;

    let guide = build_hardware_setup_guide(
        *best_fc,
        mode,
        best_entries,
        state.hardware.as_ref(),
        SPEED_OF_SOUND,
        "planner_prediction",
    );

    let apply = opt_bool(args, "apply_to_planner", false);
    let live = if apply {
        state.layout.crossover_hz = clamp_crossover_hz(*best_fc);
        state.layout.auto_crossover = false;
        state.layout.crossover_mode = mode;
        sanitize_layout(&mut state.layout);
        sync_modified_layout_to_desktop(state, args)?
    } else {
        None
    };

    let cand_json: Vec<Value> = evaluated
        .iter()
        .map(|(fc, sc, rough, _, an, _)| {
            json!({
                "freq_hz": round_f64(*fc, 1),
                "overall_score": round_f64(*sc, 1),
                "bass_rough_db": round_f64(*rough, 2),
                "eff_after_db": an.sub_align_eff_after_db.and_then(|v| round_f64(v, 2)),
            })
        })
        .collect();

    Ok(attach_live_reload(
        json!({
            "source": "planner_prediction",
            "sub_count": sub_count,
            "recommended_hz": round_f64(*best_fc, 1),
            "predicted_overall_score": round_f64(*best_score, 1),
            "predicted_bass_rough_db": round_f64(*best_rough, 2),
            "room_m": [best_layout.room.width, best_layout.room.length, best_layout.room.height],
            "applied_to_planner": apply,
            "candidates": cand_json,
            "sub_alignments_count": best_an.sub_alignments.len(),
            "hardware_setup_guide": guide,
        }),
        live,
    ))
}

/// Optimize and report subwoofer alignment settings from the active 3D Room Planner layout when no
/// measured subwoofer exists yet (or when `source='planner'` is requested).
pub fn planner_align_subwoofers(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let sub_indices: Vec<usize> =
        state.layout.speakers.iter().enumerate().filter(|(_, s)| s.is_active_sub()).map(|(i, _)| i).collect();
    if sub_indices.is_empty() {
        return Ok(json!({
            "source": "planner_prediction",
            "sub_count": 0,
            "hint": "No subwoofer is currently placed in the 3D Room Planner. Add one via room_layout_manage(action='upsert_speaker', role='sub') or run a measurement first.",
        }));
    }

    let mut work = state.layout.clone();
    if let Some(fc) = opt_f64(args, "crossover_hz") {
        work.crossover_hz = clamp_crossover_hz(fc);
        work.auto_crossover = false;
    }
    if let Some(cm) = opt_str(args, "crossover_mode") {
        work.crossover_mode = parse_crossover_mode(Some(cm))?;
    }
    if let Some(hw) = state.hardware.as_ref() {
        if let Some(supports_delay) = hw.supports_delay {
            work.sub_use_delay = supports_delay;
        }
    }
    work.auto_align_subs = true;
    sanitize_layout(&mut work);

    let an = analyze(&work);
    let fc = clamp_crossover_hz(an.effective_crossover_hz);
    let entries = planner_sub_entries(&work, &an);
    let guide = build_hardware_setup_guide(
        fc,
        work.crossover_mode,
        &entries,
        state.hardware.as_ref(),
        SPEED_OF_SOUND,
        "planner_prediction",
    );

    let apply = opt_bool(args, "apply_to_planner", false);
    let live = if apply {
        state.layout = work.clone();
        sync_modified_layout_to_desktop(state, args)?
    } else {
        None
    };

    Ok(attach_live_reload(
        json!({
            "source": "planner_prediction",
            "sub_count": sub_indices.len(),
            "crossover_hz": round_f64(fc, 1),
            "predicted_overall_score": round_f64(an.scores.overall, 1),
            "predicted_bass_rough_db": round_f64(an.scores.rough_db, 2),
            "rms_before_db": an.sub_align_rms_before_db.and_then(|v| round_f64(v, 2)),
            "efficiency_before_db": an.sub_align_eff_before_db.and_then(|v| round_f64(v, 2)),
            "efficiency_after_db": an.sub_align_eff_after_db.and_then(|v| round_f64(v, 2)),
            "applied_to_planner": apply,
            "hardware_setup_guide": guide,
            "placement_tip": "Use auto_place_layout(move_speakers=false, move_seat=false, move_subs=true) or compute_room_heatmap(kind='speaker', speaker_index=...) to check if moving the subwoofer improves bass even further before measuring.",
        }),
        live,
    ))
}
