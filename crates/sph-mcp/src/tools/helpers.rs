//! Shared argument parsers and report/assessment builders used across MCP tools.

use crate::safety::round_f64;
use crate::state::ServerState;
use serde_json::{json, Value};
use sph_core::assess::{AssessOptions, TakeInput};
use sph_core::calibration::Calibration;
use sph_core::channels::{default_role, Role};
use sph_core::freq_limits::RatingFreqLimits;
use sph_core::insights::{build_report, MeasurementReport, ReportOptions};
use sph_core::preference::TargetCurve;
use sph_core::room::{speed_of_sound, Point3};
use sph_core::score::EqPlan;
use sph_core::session_file::{PositionData, TakeData};
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::{clamp_crossover_hz, CrossoverFilterMode, SubHardwareReadout, SubTune};
use std::collections::BTreeMap;

pub fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

pub fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    opt_str(args, key).ok_or_else(|| format!("missing required string parameter '{key}'"))
}

pub fn opt_f64(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
}

pub fn opt_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(Value::as_u64).map(|v| v as usize)
}

pub fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Parse a length value in metres from either a JSON number (metres) or a human-friendly string
/// with units such as `"236cm"`, `"2.3 meters"`, `"2.36 m"`, `"2360 mm"`, `"7 ft 9 in"`, `"-20cm"`.
pub fn parse_length_m_value(v: &Value) -> Result<f64, String> {
    if let Some(n) = v.as_f64().filter(|x| x.is_finite()) {
        return Ok(n);
    }
    let Some(raw) = v.as_str() else {
        return Err("expected a length in meters (number) or a string with units like '236cm' or '2.3 meters'".into());
    };
    let s = raw.trim();
    if s.is_empty() {
        return Err("empty length string".into());
    }
    if let Ok(n) = s.parse::<f64>() {
        if n.is_finite() {
            return Ok(n);
        }
    }
    let (sign, rest) = if let Some(r) = s.strip_prefix('-').or_else(|| s.strip_prefix('−')) {
        (-1.0, r.trim())
    } else if let Some(r) = s.strip_prefix('+') {
        (1.0, r.trim())
    } else {
        (1.0, s)
    };
    let mag = sph_core::units::parse(rest).ok_or_else(|| {
        format!("could not parse length '{raw}' (examples: 2.36, '236cm', '2.3 meters', '20 cm', '7 ft 9 in')")
    })?;
    Ok(sign * mag)
}

/// Look up an optional length across one or more metre/unit keys, plus an optional `*_cm` key.
pub fn opt_length_m(args: &Value, keys: &[&str], cm_key: Option<&str>) -> Result<Option<f64>, String> {
    for &k in keys {
        if let Some(v) = args.get(k) {
            if !v.is_null() {
                return parse_length_m_value(v).map(Some).map_err(|e| format!("invalid '{k}': {e}"));
            }
        }
    }
    if let Some(ck) = cm_key {
        if let Some(v) = args.get(ck) {
            if !v.is_null() {
                if let Some(cm) = v.as_f64().filter(|x| x.is_finite()) {
                    return Ok(Some(cm * 0.01));
                }
                return parse_length_m_value(v).map(Some).map_err(|e| format!("invalid '{ck}': {e}"));
            }
        }
    }
    Ok(None)
}

pub fn parse_role(s: &str) -> Result<Role, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "left" | "l" | "fl" | "front_left" => Ok(Role::Left),
        "right" | "r" | "fr" | "front_right" => Ok(Role::Right),
        "center" | "centre" | "c" | "fc" => Ok(Role::Center),
        "sub" | "subwoofer" | "lfe" | "sw" => Ok(Role::Sub),
        "surround_left" | "surround_l" | "sl" | "side_left" => Ok(Role::SurroundLeft),
        "surround_right" | "surround_r" | "sr" | "side_right" => Ok(Role::SurroundRight),
        "rear_left" | "rear_l" | "rl" | "bl" | "back_left" => Ok(Role::RearLeft),
        "rear_right" | "rear_r" | "rr" | "br" | "back_right" => Ok(Role::RearRight),
        "other" | "full_range" | "fr_mono" | "mono" => Ok(Role::Other),
        other => Err(format!(
            "unknown speaker role '{other}' (expected left, right, center, sub, surround_left, surround_right, rear_left, rear_right, other)"
        )),
    }
}

pub fn parse_eq_plan(s: Option<&str>) -> Result<EqPlan, String> {
    match s.unwrap_or("none").trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "none" | "raw" | "off" => Ok(EqPlan::None),
        "cut_only" | "cut" | "cuts" => Ok(EqPlan::CutOnly),
        "full" | "boost_and_cut" => Ok(EqPlan::Full),
        other => Err(format!("unknown eq_plan '{other}' (expected none, cut_only, full)")),
    }
}

pub fn parse_crossover_mode(s: Option<&str>) -> Result<CrossoverFilterMode, String> {
    match s.unwrap_or("lr24_both").trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "lr24_both" | "lr24" | "both" | "hp_lp" => Ok(CrossoverFilterMode::Lr24Both),
        "mains_full_range" | "full_range" | "sub_lpf_only" => Ok(CrossoverFilterMode::MainsFullRange),
        other => Err(format!("unknown crossover_mode '{other}' (expected lr24_both, mains_full_range)")),
    }
}

pub fn parse_stereo_sub_kind(s: Option<&str>) -> Result<StereoSubKind, String> {
    match s.unwrap_or("none").trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "none" | "off" => Ok(StereoSubKind::None),
        "combined" | "shared" => Ok(StereoSubKind::Combined),
        "separated" | "two_pass" => Ok(StereoSubKind::Separated),
        other => Err(format!("unknown stereo_sub_mode '{other}' (expected none, combined, separated)")),
    }
}

pub fn parse_target_curve(args: &Value) -> TargetCurve {
    let mut target = TargetCurve::harman(opt_f64(args, "bass_shelf_db").unwrap_or(4.0).clamp(0.0, 12.0));
    if let Some(tilt) = opt_f64(args, "tilt_db_per_oct") {
        target.tilt_db_per_oct = tilt.clamp(-2.5, 1.0);
    }
    target
}

pub fn parse_rating_limits(args: &Value) -> Result<RatingFreqLimits, String> {
    let limits = RatingFreqLimits { min_hz: opt_f64(args, "rating_min_hz"), max_hz: opt_f64(args, "rating_max_hz") };
    limits.validate()
}

pub fn parse_sub_tune(v: &Value) -> Result<SubTune, String> {
    let obj = v.as_object().ok_or("sub_tune must be an object")?;
    let mut t = SubTune {
        delay_ms: obj.get("delay_ms").and_then(Value::as_f64).unwrap_or(0.0),
        invert: obj.get("invert").and_then(Value::as_bool).unwrap_or(false),
        phase_deg: obj.get("phase_deg").and_then(Value::as_f64).unwrap_or(0.0),
        gain_db: obj.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0),
    };
    if obj.contains_key("phase_deg") && !obj.contains_key("invert") {
        t.set_phase_deg(t.phase_deg);
    }
    Ok(t.clamped())
}

pub fn parse_point3(v: &Value, default_z: f64) -> Result<Point3, String> {
    let obj = v.as_object().ok_or("point must be an object with x, y (and optional z)")?;
    let x = obj.get("x").and_then(Value::as_f64).filter(|n| n.is_finite()).ok_or("point requires finite x")?;
    let y = obj.get("y").and_then(Value::as_f64).filter(|n| n.is_finite()).ok_or("point requires finite y")?;
    let z = obj.get("z").and_then(Value::as_f64).filter(|n| n.is_finite()).unwrap_or(default_z);
    Ok(Point3::new(x, y, z))
}

/// Build [`ReportOptions`] for a specific take combined with caller overrides.
pub fn report_options_for_take(take: &TakeData, args: &Value) -> Result<ReportOptions, String> {
    let temp_c = opt_f64(args, "temperature_c").or(take.provenance.temperature_c);
    let c = temp_c.map(speed_of_sound).unwrap_or(sph_core::SPEED_OF_SOUND);
    Ok(ReportOptions {
        smoothing: opt_f64(args, "smoothing_oct").unwrap_or(6.0).clamp(1.0, 48.0),
        grid_points: opt_usize(args, "grid_points").unwrap_or(240).clamp(48, 480),
        ref_distance_m: opt_f64(args, "ref_distance_m").or(take.ref_distance_m),
        speed_of_sound: c,
        channel_count: take.channel_count,
        roles: take.roles.clone(),
        target: parse_target_curve(args),
        eq_plan: parse_eq_plan(opt_str(args, "eq_plan"))?,
        stereo_sub: take.stereo_sub,
        freq_limits: parse_rating_limits(args)?,
        ..ReportOptions::default()
    })
}

/// Build [`AssessOptions`] for a position with caller overrides.
pub fn assess_options_for_position(
    state: &ServerState,
    pos: &PositionData,
    args: &Value,
) -> Result<AssessOptions, String> {
    let first = pos.takes.first();
    let stereo_sub = first.map_or(StereoSubKind::None, |t| t.stereo_sub);
    let crossover_hz = match args.get("crossover_hz") {
        Some(Value::Null) => None,
        Some(v) => v.as_f64().filter(|f| f.is_finite()).map(clamp_crossover_hz),
        None => match stereo_sub {
            StereoSubKind::Separated => None,
            _ => Some(80.0),
        },
    };
    let align_crossover_hz = opt_f64(args, "align_crossover_hz")
        .or_else(|| first.and_then(|t| t.stereo_sub_crossover_hz))
        .map(clamp_crossover_hz);
    let align_subs = args.get("align_subs").and_then(Value::as_bool).unwrap_or(!pos.sub_align_manual);
    let mut manual_subs = pos.manual_subs.clone();
    if let Some(map) = args.get("manual_subs").and_then(Value::as_object) {
        for (k, v) in map {
            if let Ok(ch) = k.parse::<usize>() {
                manual_subs.insert(ch, parse_sub_tune(v)?);
            }
        }
    }
    let geom = first.and_then(|t| t.geometry.as_ref()).or(state.session.geometry.as_ref());
    let stereo_angle_deg = geom.and_then(|g| {
        let roles = first.map(|t| t.roles.as_slice()).unwrap_or(&[]);
        let l = roles.iter().position(|r| *r == Role::Left).unwrap_or(0);
        let r = roles.iter().position(|r| *r == Role::Right).unwrap_or(1);
        g.stereo_angle_deg(l, r)
    });

    Ok(AssessOptions {
        target: parse_target_curve(args),
        eq_plan: parse_eq_plan(opt_str(args, "eq_plan"))?,
        crossover_hz,
        crossover_mode: parse_crossover_mode(opt_str(args, "crossover_mode"))?,
        auto_crossover: opt_bool(args, "auto_crossover", false),
        align_crossover_hz,
        shared_sub: stereo_sub == StereoSubKind::Combined,
        align_subs,
        manual_subs,
        stereo_angle_deg,
        include_image: opt_bool(args, "include_image", true),
        display_smoothing: opt_f64(args, "smoothing_oct").unwrap_or(6.0).clamp(1.0, 48.0),
        freq_limits: parse_rating_limits(args)?,
    })
}

/// Build reports for every take of `pos` and return them ready to borrow as [`TakeInput`].
pub fn build_position_reports(
    pos: &PositionData,
    cal: Option<&Calibration>,
    args: &Value,
) -> Result<Vec<MeasurementReport>, String> {
    if pos.takes.is_empty() {
        return Err(format!("position '{}' has no measured takes", pos.name));
    }
    pos.takes
        .iter()
        .map(|take| {
            let ropts = report_options_for_take(take, args)?;
            Ok(build_report(&take.measurement, cal, &ropts))
        })
        .collect()
}

pub fn make_take_inputs<'a>(
    pos: &'a PositionData,
    reports: &'a [MeasurementReport],
    cal: Option<&'a Calibration>,
) -> Vec<TakeInput<'a>> {
    pos.takes
        .iter()
        .zip(reports)
        .map(|(t, r)| TakeInput { measurement: &t.measurement, report: r, calibration: cal, point: t.point })
        .collect()
}

pub fn default_roles_map(channel_count: usize, overrides: Option<&Value>) -> Result<Vec<Role>, String> {
    let mut map: BTreeMap<usize, Role> = BTreeMap::new();
    if let Some(val) = overrides {
        if let Some(arr) = val.as_array() {
            for (i, item) in arr.iter().enumerate() {
                let s = item.as_str().ok_or("roles array entries must be strings")?;
                map.insert(i, parse_role(s)?);
            }
        } else if let Some(obj) = val.as_object() {
            for (k, v) in obj {
                let ch: usize = k.parse().map_err(|_| format!("invalid channel key '{k}' in roles"))?;
                let s = v.as_str().ok_or("roles map values must be strings")?;
                map.insert(ch, parse_role(s)?);
            }
        } else {
            return Err("roles must be an array of role names or object mapping channel index -> role".into());
        }
    }
    Ok((0..channel_count).map(|ch| map.get(&ch).copied().unwrap_or_else(|| default_role(ch, channel_count))).collect())
}

pub fn serialize_sub_setting(
    sub: &sph_core::sum::SubSetting,
    crossover_hz: f64,
    speed_of_sound_mps: f64,
    base_distance_m: Option<f64>,
) -> Value {
    let hw = SubHardwareReadout::compute(sub.delay_ms, crossover_hz, speed_of_sound_mps, base_distance_m);
    json!({
        "channel": sub.channel,
        "delay_ms": round_f64(sub.delay_ms, 2),
        "invert": sub.invert,
        "phase_deg": round_f64(sub.phase_deg, 1),
        "gain_db": round_f64(sub.gain_db, 2),
        "hardware_readout": {
            "avr_delta_m": round_f64(hw.avr_delta_m, 3),
            "avr_distance_m": hw.avr_distance_m.and_then(|v| round_f64(v, 3)),
            "equivalent_phase_at_xo_deg": round_f64(hw.phase_deg, 1),
            "summary": hw.format_compact(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_natural_length_strings_and_numbers() {
        assert!((parse_length_m_value(&json!(2.36)).unwrap() - 2.36).abs() < 1e-9);
        assert!((parse_length_m_value(&json!("236cm")).unwrap() - 2.36).abs() < 1e-9);
        assert!((parse_length_m_value(&json!("2.3 meters")).unwrap() - 2.3).abs() < 1e-9);
        assert!((parse_length_m_value(&json!("-20 cm")).unwrap() + 0.20).abs() < 1e-9);
        assert!((parse_length_m_value(&json!("2360 mm")).unwrap() - 2.36).abs() < 1e-9);
        assert!((parse_length_m_value(&json!("7 ft 9 in")).unwrap() - 2.3622).abs() < 1e-3);
        assert!((parse_length_m_value(&json!("2.3")).unwrap() - 2.3).abs() < 1e-9);
    }
}
