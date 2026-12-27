//! Acoustic verification of physical speaker moves using arrival delay and mic-to-speaker
//! radial displacement (`sph_core::linking`) compared against geometric Room Planner expectations.

use crate::safety::round_f64;
use crate::state::PendingSpeakerMove;
use crate::tools::planner_moves::find_speaker_index_for_channel;
use serde_json::{json, Value};
use sph_core::analysis::Measurement;
use sph_core::calibration::Calibration;
use sph_core::channels::Role;
use sph_core::linking::{link, link_with_min_hz, propagate_distances, Link};
use sph_core::planner::Layout;
use sph_core::session_file::TakeData;
use std::collections::BTreeMap;

pub struct BaselineRef<'a> {
    pub position_index: usize,
    pub position_name: &'a str,
    pub take: &'a TakeData,
    pub calibration: Option<&'a Calibration>,
}

/// Estimate baseline absolute speaker->mic distances (metres) from explicit `ref_distance_m`,
/// take geometry, or the Room Planner layout (using pre-move distance for a moved speaker).
fn baseline_distances(
    baseline: &TakeData,
    layout: &Layout,
    expectation: Option<&PendingSpeakerMove>,
    speed_of_sound: f64,
) -> BTreeMap<usize, f64> {
    let mut out = BTreeMap::new();
    let meas = &baseline.measurement;
    if let Some(ref_d) = baseline.ref_distance_m.filter(|v| v.is_finite() && *v > 0.05) {
        let ref_delay = meas.capture(meas.reference_channel).map_or(0.0, |c| c.delay_s);
        for s in &meas.speakers {
            let d = (ref_d + (s.delay_s - ref_delay) * speed_of_sound).max(0.05);
            out.insert(s.channel, d);
        }
        return out;
    }
    if let Some(ref g) = baseline.geometry {
        for s in &meas.speakers {
            if let Some(sp_pos) = g.speakers.get(&s.channel) {
                out.insert(s.channel, sp_pos.dist(&g.listener));
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    for s in &meas.speakers {
        if let Some(idx) = find_speaker_index_for_channel(layout, &baseline.roles, s.channel) {
            let d = if expectation.is_some_and(|e| e.speaker_index == idx) {
                expectation.unwrap().old_distance_m
            } else {
                layout.speakers[idx].pos.dist(&layout.seat)
            };
            out.insert(s.channel, d);
        }
    }
    out
}

fn channel_role_name(roles: &[Role], ch: usize) -> &'static str {
    roles.get(ch).map_or("other", |r| r.name())
}

fn target_channel_for_expectation(
    take: &TakeData,
    layout: &Layout,
    expectation: Option<&PendingSpeakerMove>,
    declared_moved: &[usize],
) -> Option<usize> {
    if let Some(exp) = expectation {
        for s in &take.measurement.speakers {
            if find_speaker_index_for_channel(layout, &take.roles, s.channel) == Some(exp.speaker_index) {
                return Some(s.channel);
            }
        }
        if let Some(s) = take.measurement.speakers.iter().find(|s| take.roles.get(s.channel).copied() == Some(exp.role))
        {
            return Some(s.channel);
        }
    }
    declared_moved.first().copied()
}

/// Compare a fresh measurement take against the previous baseline take via `sph_core::linking`
/// and evaluate how closely the measured radial distance & arrival delay shift matches any
/// expected physical move.
#[allow(clippy::too_many_arguments)]
pub fn verify_measurement_move(
    baseline: &BaselineRef<'_>,
    new_take: &TakeData,
    new_cal: Option<&Calibration>,
    layout: &Layout,
    expectation: Option<&PendingSpeakerMove>,
    explicit_expected_delta_m: Option<f64>,
    declared_moved: &[usize],
    is_single_anchored: bool,
    speed_of_sound: f64,
) -> Value {
    let subs: Vec<usize> = new_take
        .measurement
        .speakers
        .iter()
        .filter(|s| new_take.roles.get(s.channel).is_some_and(|r| r.is_sub()))
        .map(|s| s.channel)
        .collect();

    let target_ch = target_channel_for_expectation(new_take, layout, expectation, declared_moved);
    let mut moved_list: Vec<usize> = declared_moved.to_vec();
    if let Some(ch) = target_ch {
        if !moved_list.contains(&ch) {
            moved_list.push(ch);
        }
    }

    let lk: Link = if is_single_anchored {
        // Anchored single-speaker sweeps use a 500 Hz-8 kHz verification chirp on the anchor.
        link_with_min_hz(
            &baseline.take.measurement,
            baseline.calibration,
            &new_take.measurement,
            new_cal,
            &moved_list,
            &subs,
            speed_of_sound,
            500.0,
        )
    } else {
        link(
            &baseline.take.measurement,
            baseline.calibration,
            &new_take.measurement,
            new_cal,
            &moved_list,
            &subs,
            speed_of_sound,
        )
    };

    let old_abs = baseline_distances(baseline.take, layout, expectation, speed_of_sound);
    let new_abs = propagate_distances(&old_abs, &lk, &new_take.measurement, speed_of_sound);

    let anchor_change = lk.anchor.and_then(|a| lk.changes.iter().find(|c| c.channel == a));
    let speakers_json: Vec<Value> = lk
        .changes
        .iter()
        .map(|c| {
            let disp_m = lk.displacement_m.get(&c.channel).copied();
            let delay_ms = disp_m.map(|d| d / speed_of_sound * 1_000.0);
            json!({
                "channel": c.channel,
                "role": channel_role_name(&new_take.roles, c.channel),
                "unchanged": c.unchanged,
                "response_rms_db": round_f64(c.response_rms_db, 2),
                "level_diff_db": round_f64(c.level_diff_db, 2),
                "measured_distance_delta_m": disp_m.and_then(|d| round_f64(d, 3)),
                "measured_distance_delta_cm": disp_m.and_then(|d| round_f64(d * 100.0, 1)),
                "measured_delay_delta_ms": delay_ms.and_then(|t| round_f64(t, 3)),
                "old_distance_to_mic_m": old_abs.get(&c.channel).and_then(|d| round_f64(*d, 3)),
                "new_distance_to_mic_m": new_abs.as_ref().and_then(|m| m.get(&c.channel)).and_then(|d| round_f64(*d, 3)),
            })
        })
        .collect();

    let expected_delta_m = explicit_expected_delta_m.or_else(|| expectation.map(|e| e.expected_distance_delta_m));
    let expectation_check = build_expectation_check(
        &lk,
        &new_take.measurement,
        &new_take.roles,
        target_ch,
        expectation,
        expected_delta_m,
        speed_of_sound,
    );

    json!({
        "baseline_position_index": baseline.position_index,
        "baseline_position_name": baseline.position_name,
        "anchor_channel": lk.anchor,
        "anchor_role": lk.anchor.map(|ch| channel_role_name(&new_take.roles, ch)),
        "anchor_rms_db": anchor_change.and_then(|c| round_f64(c.response_rms_db, 2)),
        "anchor_level_diff_db": anchor_change.and_then(|c| round_f64(c.level_diff_db, 2)),
        "mic_moved_suspected": lk.mic_moved_suspected,
        "changed_unexpectedly": lk.changed_unexpectedly,
        "unchanged_unexpectedly": lk.unchanged_unexpectedly,
        "speakers": speakers_json,
        "expectation_check": expectation_check,
    })
}

fn build_expectation_check(
    lk: &Link,
    meas: &Measurement,
    roles: &[Role],
    target_ch: Option<usize>,
    expectation: Option<&PendingSpeakerMove>,
    expected_delta_m: Option<f64>,
    speed_of_sound: f64,
) -> Value {
    let expected_cm = expected_delta_m.map(|d| d * 100.0);
    let expected_ms = expected_delta_m.map(|d| d / speed_of_sound * 1_000.0);
    let target_role = target_ch.map(|ch| channel_role_name(roles, ch)).or_else(|| expectation.map(|e| e.role.name()));

    if lk.mic_moved_suspected {
        return json!({
            "verdict": "mic_moved",
            "channel": target_ch,
            "role": target_role,
            "expected_distance_delta_cm": expected_cm.and_then(|v| round_f64(v, 1)),
            "expected_delay_delta_ms": expected_ms.and_then(|v| round_f64(v, 3)),
            "summary": "All unmoved speakers changed significantly — the microphone or listening seat probably moved, so distance confirmation is unreliable.",
        });
    }
    if lk.anchor.is_none() {
        let single_ch = meas.speakers.len() < 2;
        let (verdict, summary) = if single_ch {
            (
                "no_anchor_single_channel",
                "Only 1 speaker channel was swept, so there is no unmoved anchor to measure relative arrival delay. Use mode='single_anchored' (with an unmoved anchor channel) or include an unmoved speaker to confirm the move acoustically.",
            )
        } else {
            (
                "no_unchanged_anchor",
                "No unchanged non-subwoofer anchor speaker matched the baseline closely enough to lock relative timing.",
            )
        };
        return json!({
            "verdict": verdict,
            "channel": target_ch,
            "role": target_role,
            "expected_distance_delta_cm": expected_cm.and_then(|v| round_f64(v, 1)),
            "expected_delay_delta_ms": expected_ms.and_then(|v| round_f64(v, 3)),
            "summary": summary,
        });
    }

    let Some(ch) = target_ch else {
        return Value::Null;
    };
    let Some(meas_m) = lk.displacement_m.get(&ch).copied() else {
        return Value::Null;
    };
    let meas_cm = meas_m * 100.0;
    let meas_ms = meas_m / speed_of_sound * 1_000.0;
    let role_name = channel_role_name(roles, ch);
    let anchor_role = lk.anchor.map_or("anchor", |a| channel_role_name(roles, a));

    let (verdict, residual_cm, residual_ms, summary) = if let Some(exp_m) = expected_delta_m {
        let exp_cm = exp_m * 100.0;
        let exp_ms = exp_m / speed_of_sound * 1_000.0;
        let res_m = meas_m - exp_m;
        let res_cm = res_m * 100.0;
        let res_ms = res_m / speed_of_sound * 1_000.0;
        if lk.unchanged_unexpectedly.contains(&ch) && exp_cm.abs() >= 3.0 && meas_cm.abs() < 1.5 {
            (
                "no_movement_detected",
                Some(res_cm),
                Some(res_ms),
                format!(
                    "No acoustic movement detected on {role_name} (measured {meas_cm:+.1} cm / {meas_ms:+.2} ms vs expected {exp_cm:+.1} cm / {exp_ms:+.2} ms)."
                ),
            )
        } else if exp_cm.abs() >= 4.0 && meas_cm.abs() >= 3.0 && exp_cm * meas_cm < 0.0 {
            (
                "opposite_direction",
                Some(res_cm),
                Some(res_ms),
                format!(
                    "{role_name} shifted in the opposite radial direction: measured {meas_cm:+.1} cm ({meas_ms:+.2} ms) against unmoved {anchor_role}, but expected {exp_cm:+.1} cm ({exp_ms:+.2} ms)."
                ),
            )
        } else if res_cm.abs() <= 3.5 {
            (
                "confirmed",
                Some(res_cm),
                Some(res_ms),
                format!(
                    "Move confirmed acoustically on {role_name}: measured {meas_cm:+.1} cm ({meas_ms:+.2} ms) relative to unmoved {anchor_role}, matching expected {exp_cm:+.1} cm ({exp_ms:+.2} ms, residual {res_cm:+.1} cm)."
                ),
            )
        } else if res_cm.abs() <= 10.0 {
            (
                "close_with_offset",
                Some(res_cm),
                Some(res_ms),
                format!(
                    "{role_name} moved in the expected direction: measured {meas_cm:+.1} cm ({meas_ms:+.2} ms) vs expected {exp_cm:+.1} cm ({exp_ms:+.2} ms, offset {res_cm:+.1} cm — check exact tape-measure distance or lateral angle)."
                ),
            )
        } else {
            (
                "mismatch",
                Some(res_cm),
                Some(res_ms),
                format!(
                    "{role_name} radial distance shift differs from expectation: measured {meas_cm:+.1} cm ({meas_ms:+.2} ms) vs expected {exp_cm:+.1} cm ({exp_ms:+.2} ms, residual {res_cm:+.1} cm)."
                ),
            )
        }
    } else if lk.unchanged_unexpectedly.contains(&ch) && meas_cm.abs() < 1.5 {
        (
            "no_movement_detected",
            None,
            None,
            format!("No acoustic movement detected on {role_name} ({meas_cm:+.1} cm / {meas_ms:+.2} ms)."),
        )
    } else {
        let dir = if meas_cm < -1.0 {
            "closer to mic"
        } else if meas_cm > 1.0 {
            "farther from mic"
        } else {
            "essentially unchanged distance to mic"
        };
        (
            "measured_shift",
            None,
            None,
            format!(
                "{role_name} measured {meas_cm:+.1} cm ({meas_ms:+.2} ms, {dir}) relative to unmoved {anchor_role}."
            ),
        )
    };

    json!({
        "verdict": verdict,
        "channel": ch,
        "role": role_name,
        "description": expectation.map(|e| e.description.as_str()),
        "measured_distance_delta_cm": round_f64(meas_cm, 1),
        "measured_delay_delta_ms": round_f64(meas_ms, 3),
        "expected_distance_delta_cm": expected_cm.and_then(|v| round_f64(v, 1)),
        "expected_delay_delta_ms": expected_ms.and_then(|v| round_f64(v, 3)),
        "residual_cm": residual_cm.and_then(|v| round_f64(v, 1)),
        "residual_ms": residual_ms.and_then(|v| round_f64(v, 3)),
        "summary": summary,
    })
}

/// Pairwise acoustic linking summary between two measured positions (used by `compare_positions`).
pub fn link_positions_pair(base: &BaselineRef<'_>, other: &BaselineRef<'_>, speed_of_sound: f64) -> Value {
    let subs: Vec<usize> = other
        .take
        .measurement
        .speakers
        .iter()
        .filter(|s| other.take.roles.get(s.channel).is_some_and(|r| r.is_sub()))
        .map(|s| s.channel)
        .collect();
    let moved = other.take.moved.as_deref().unwrap_or(&[]);
    let lk = link(
        &base.take.measurement,
        base.calibration,
        &other.take.measurement,
        other.calibration,
        moved,
        &subs,
        speed_of_sound,
    );
    json!({
        "from_position_index": base.position_index,
        "from_position_name": base.position_name,
        "to_position_index": other.position_index,
        "to_position_name": other.position_name,
        "anchor_channel": lk.anchor,
        "anchor_role": lk.anchor.map(|ch| channel_role_name(&other.take.roles, ch)),
        "mic_moved_suspected": lk.mic_moved_suspected,
        "displacements": lk.displacement_m.iter().map(|(&ch, &dm)| json!({
            "channel": ch,
            "role": channel_role_name(&other.take.roles, ch),
            "distance_delta_cm": round_f64(dm * 100.0, 1),
            "delay_delta_ms": round_f64(dm / speed_of_sound * 1_000.0, 3),
        })).collect::<Vec<_>>(),
    })
}
