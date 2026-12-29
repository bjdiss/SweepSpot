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

/// Normalize any phase angle (in degrees) to a subwoofer plate-amp `0–180°` continuous dial
/// plus polarity switch (`invert = true` means `180° (Inverted)`).
///
/// Non-finite inputs map safely to `(false, 0.0)`. Values within `0.5°` of `0°`/`360°` snap to
/// `(false, 0.0)`, and values within `0.5°` of `180°` snap to `(true, 0.0)`.
pub fn normalize_phase_dial_0_180(total_deg: f64) -> (bool, f64) {
    if !total_deg.is_finite() {
        return (false, 0.0);
    }
    let deg = total_deg.rem_euclid(360.0);
    if deg <= 0.5 || deg >= 359.5 {
        (false, 0.0)
    } else if (deg - 180.0).abs() <= 0.5 {
        (true, 0.0)
    } else if deg >= 180.0 {
        (true, deg - 180.0)
    } else {
        (false, deg)
    }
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
        let base_phase = if entry.phase_deg.is_finite() { entry.phase_deg } else { 0.0 };
        let eff_phase = (if entry.invert { 180.0 } else { 0.0 } + base_phase).rem_euclid(360.0);
        let (eff_invert, eff_dial_deg) = normalize_phase_dial_0_180(eff_phase);
        let (dial_invert, dial_deg, phase_dial_advice) = if supports_delay {
            let pol = if eff_invert { "180° (Inverted)" } else { "0° (Normal)" };
            let advice = if eff_dial_deg > 0.0 {
                format!(
                    "Set plate-amp polarity to {pol} (phase dial ~{eff_dial_deg:.0}° on 0–180° scale) and handle fine timing via AVR/DSP delay ({:+.2} ms / {}).",
                    entry.delay_ms,
                    readout.format_compact()
                )
            } else {
                format!(
                    "Set plate-amp phase to {pol} and handle fine timing via AVR/DSP delay ({:+.2} ms / {}).",
                    entry.delay_ms,
                    readout.format_compact()
                )
            };
            (eff_invert, eff_dial_deg, advice)
        } else if supports_continuous_phase {
            let total_phase = (eff_phase + readout.phase_deg).rem_euclid(360.0);
            let (d_inv, d_deg) = normalize_phase_dial_0_180(total_phase);
            let pol_word = if d_inv { "Inverted" } else { "Normal" };
            let advice = format!(
                "No DSP delay available: set plate-amp polarity to {pol_word} and phase dial to ~{d_deg:.0}° (0–180° scale; equivalent to {total_phase:.0}° total phase)."
            );
            (d_inv, d_deg, advice)
        } else {
            let total_phase = (eff_phase + readout.phase_deg).rem_euclid(360.0);
            let switch_inv = (90.0..270.0).contains(&total_phase);
            let pol = if switch_inv { "180° (Inverted)" } else { "0° (Normal)" };
            let advice = format!(
                "No DSP delay available: set plate-amp 0°/180° phase switch to {pol} (equivalent to {total_phase:.0}° total phase)."
            );
            (switch_inv, 0.0, advice)
        };
        let plate_amp_polarity = if dial_invert { "180° (Inverted)" } else { "0° (Normal)" };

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
            "invert": eff_invert,
            "phase_deg": round_f64(eff_dial_deg, 1),
            "plate_amp_polarity": plate_amp_polarity,
            "plate_amp_phase_dial_deg": round_f64(dial_deg, 1),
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
        let mut next = state.layout.clone();
        next.crossover_hz = clamp_crossover_hz(*best_fc);
        next.auto_crossover = false;
        next.crossover_mode = mode;
        sanitize_layout(&mut next);
        if next != state.layout {
            state.push_layout_undo();
        }
        state.layout = next;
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
        if work != state.layout {
            state.push_layout_undo();
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_phase_dial_folds_and_snaps_cleanly() {
        assert_eq!(normalize_phase_dial_0_180(0.0), (false, 0.0));
        assert_eq!(normalize_phase_dial_0_180(45.0), (false, 45.0));
        assert_eq!(normalize_phase_dial_0_180(179.7), (true, 0.0));
        assert_eq!(normalize_phase_dial_0_180(180.0), (true, 0.0));
        let (inv, deg) = normalize_phase_dial_0_180(225.0);
        assert!(inv);
        assert!((deg - 45.0).abs() < 1e-9);
        let (inv, deg) = normalize_phase_dial_0_180(350.0);
        assert!(inv);
        assert!((deg - 170.0).abs() < 1e-9);
        assert_eq!(normalize_phase_dial_0_180(359.8), (false, 0.0));
        assert_eq!(normalize_phase_dial_0_180(f64::NAN), (false, 0.0));
        assert_eq!(normalize_phase_dial_0_180(f64::INFINITY), (false, 0.0));
    }

    #[test]
    fn hardware_setup_guide_no_delay_continuous_phase_stays_0_to_180() {
        let hw = HardwareProfile {
            supports_delay: Some(false),
            supports_continuous_phase: Some(true),
            ..Default::default()
        };
        let subs = [SubConfigEntry {
            label: "Sub".into(),
            delay_ms: 2.0,
            invert: true,
            phase_deg: 210.0,
            gain_db: -2.5,
            physical_distance_m: Some(3.0),
        }];
        let guide = build_hardware_setup_guide(
            80.0,
            CrossoverFilterMode::Lr24Both,
            &subs,
            Some(&hw),
            SPEED_OF_SOUND,
            "measured",
        );
        let row = &guide["subwoofers"][0];
        let phase_deg = row["phase_deg"].as_f64().unwrap();
        let dial_deg = row["plate_amp_phase_dial_deg"].as_f64().unwrap();
        assert!((0.0..180.0).contains(&phase_deg));
        assert!((0.0..180.0).contains(&dial_deg));
        assert_eq!(row["invert"], false);
        assert!((phase_deg - 30.0).abs() < 0.2);
        let advice = row["plate_amp_phase"].as_str().unwrap();
        assert!(advice.contains("0–180° scale; equivalent to"));
        assert!(row["plate_amp_polarity"] == "0° (Normal)" || row["plate_amp_polarity"] == "180° (Inverted)");
    }

    #[test]
    fn hardware_setup_guide_no_delay_switch_only_picks_0_or_180() {
        let hw = HardwareProfile {
            supports_delay: Some(false),
            supports_continuous_phase: Some(false),
            ..Default::default()
        };
        let subs = [SubConfigEntry {
            label: "Sub".into(),
            delay_ms: 0.0,
            invert: false,
            phase_deg: 200.0,
            gain_db: 0.0,
            physical_distance_m: Some(3.0),
        }];
        let guide = build_hardware_setup_guide(
            80.0,
            CrossoverFilterMode::Lr24Both,
            &subs,
            Some(&hw),
            SPEED_OF_SOUND,
            "measured",
        );
        let row = &guide["subwoofers"][0];
        assert_eq!(row["invert"], true);
        assert!((row["phase_deg"].as_f64().unwrap() - 20.0).abs() < 0.2);
        assert_eq!(row["plate_amp_polarity"], "180° (Inverted)");
        assert_eq!(row["plate_amp_phase_dial_deg"], 0.0);
        assert!(row["plate_amp_phase"].as_str().unwrap().contains("0°/180° phase switch to 180° (Inverted)"));
    }
}
