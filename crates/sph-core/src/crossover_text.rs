//! Plain-language summary and warning builders for [`super::CrossoverRecommendation`].

use super::{BassThdAlert, CrossoverCandidate, CrossoverCaution};

pub(super) fn build_summary(
    best: &CrossoverCandidate,
    current: Option<&CrossoverCandidate>,
    is_same: bool,
    current_is_good: bool,
    mains_ext: f64,
    mains_floor: f64,
    sub_upper: f64,
) -> String {
    let fc = best.freq_hz;
    if is_same {
        let mut s =
            format!("{fc:.0} Hz is the best match for this placement (bass smoothness ±{:.1} dB", best.roughness_db);
        if let Some(eff) = best.summation_db {
            if eff >= 0.5 {
                s.push_str(&format!(", clean {eff:+.1} dB summation"));
            }
        }
        s.push_str(").");
        if best.cautions.contains(&CrossoverCaution::LocalizationRisk) {
            s.push_str(" Higher than 100 Hz to stay above the mains' roll-off or room dips.");
        }
        return s;
    }

    let Some(cur) = current else {
        return format!(
            "{fc:.0} Hz gives the smoothest overall integration (±{:.1} dB bass smoothness).",
            best.roughness_db
        );
    };

    if current_is_good {
        let diff = (best.assess_score - cur.assess_score).abs();
        return format!(
            "Your current {:.0} Hz crossover is already a great fit (within {diff:.1} pts of {fc:.0} Hz). Click any frequency below to compare.",
            cur.freq_hz
        );
    }

    let mut reasons: Vec<String> = Vec::new();
    if cur.cautions.contains(&CrossoverCaution::BelowMainsRollOff)
        && !best.cautions.contains(&CrossoverCaution::BelowMainsRollOff)
    {
        reasons.push(format!("keeps mains above their {mains_ext:.0} Hz roll-off (safe floor ~{mains_floor:.0} Hz)"));
    }
    if cur.cautions.contains(&CrossoverCaution::AboveSubLimit)
        && !best.cautions.contains(&CrossoverCaution::AboveSubLimit)
    {
        reasons.push(format!("stays below the subwoofer's {sub_upper:.0} Hz upper limit"));
    }
    if cur.cautions.contains(&CrossoverCaution::MainsBassDistortion)
        && !best.cautions.contains(&CrossoverCaution::MainsBassDistortion)
    {
        reasons.push("takes bass distortion strain off the main speakers".to_string());
    }
    if cur.roughness_db - best.roughness_db >= 0.25 {
        reasons.push(format!("smooths bass (±{:.1} → ±{:.1} dB)", cur.roughness_db, best.roughness_db));
    }
    if let (Some(ce), Some(be)) = (cur.summation_db, best.summation_db) {
        if be - ce >= 1.0 {
            reasons.push(format!("improves crossover summation ({ce:+.1} → {be:+.1} dB)"));
        }
    }
    if let (Some(cr), Some(br)) = (cur.ringing_ms, best.ringing_ms) {
        if cr - br >= 15.0 {
            reasons.push(format!("reduces bass ringing ({cr:.0} → {br:.0} ms)"));
        }
    }

    let score_delta = best.assess_score - cur.assess_score;
    let delta_str = if score_delta >= 0.5 {
        format!(" (+{score_delta:.1} pts vs {:.0} Hz)", cur.freq_hz)
    } else if score_delta <= -0.5 {
        format!(" (safer acoustic margin than {:.0} Hz)", cur.freq_hz)
    } else {
        String::new()
    };

    if reasons.is_empty() {
        format!("{fc:.0} Hz offers the best balance of bass smoothness, summation and speaker headroom{delta_str}.")
    } else {
        format!("{fc:.0} Hz {}{delta_str}.", reasons.join(" and "))
    }
}

pub(super) fn build_warning(
    bass_management_suspected: bool,
    thd: Option<BassThdAlert>,
    best: &CrossoverCandidate,
) -> Option<String> {
    if bass_management_suspected {
        return Some(
            "Mains' deep bass matches the subwoofer's room pattern (receiver likely set to “Small”). \
             Set mains to “Large” (crossover off) and re-measure for an accurate crossover recommendation."
                .to_string(),
        );
    }
    if let Some(t) = thd {
        if best.freq_hz >= t.freq_hz * 1.25 {
            return Some(format!(
                "Reference main showed {:.0} % THD at {:.0} Hz during the sweep — crossing at {:.0} Hz relieves it.",
                t.percent, t.freq_hz, best.freq_hz
            ));
        } else {
            return Some(format!(
                "Reference main showed {:.0} % THD at {:.0} Hz — consider crossing higher or checking volume.",
                t.percent, t.freq_hz
            ));
        }
    }
    if best.cautions.contains(&CrossoverCaution::BelowMainsRollOff) {
        return Some(
            "Your main speakers roll off high enough that even 120 Hz is near their low-end limit.".to_string(),
        );
    }
    None
}
