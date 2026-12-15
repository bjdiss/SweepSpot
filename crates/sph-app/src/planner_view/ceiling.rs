//! Sloped, gable, and 4-way attic ceiling UI state, edits, iso-height contours, and descriptions.

use super::{main_frame, parse_len};
use crate::PlannerCeilingContour;
use slint::SharedString;
use sph_core::room::{Ceiling, RidgeAxis, RoomDims, SlopeWall};
use sph_core::units;

pub(super) fn ceiling_ui_state(r: RoomDims) -> (i32, i32, f64) {
    match r.ceiling {
        Ceiling::Flat => (0, SlopeWall::Back.index() as i32, r.height),
        Ceiling::Slanted { high_wall, high_height } => (1, high_wall.index() as i32, high_height),
        Ceiling::Gable { ridge, peak_height } => (2, ridge.index() as i32, peak_height),
        Ceiling::DoubleGable { flat_height, .. } => (3, 0, flat_height),
    }
}

pub(super) fn ceiling_run_state(r: RoomDims) -> (f64, f32, String) {
    match r.ceiling {
        Ceiling::DoubleGable { slope_run, .. } => {
            let (_, _, w, l) = main_frame(r);
            let half_min = 0.5 * w.min(l);
            let run = slope_run.clamp(0.05, half_min);
            let flat_w = (w - 2.0 * run).max(0.0);
            let flat_l = (l - 2.0 * run).max(0.0);
            let flat_frac = ((1.0 - run / half_min.max(1e-6)) * 0.85).clamp(0.0, 0.82) as f32;
            let flat_label = if flat_w > 0.05 && flat_l > 0.05 {
                format!("Flat {} × {}", units::len(flat_w), units::len(flat_l))
            } else {
                "Pyramid peak".to_string()
            };
            (run, flat_frac, flat_label)
        }
        _ => (0.0, 0.0, String::new()),
    }
}

pub(super) fn apply_ceiling_edit(current: RoomDims, kind: i32, dir: i32, high_text: &str) -> Option<RoomDims> {
    let (cur_kind, _, cur_high) = ceiling_ui_state(current);
    let keep = |r: RoomDims| r.with_shape_from(current);
    let next = match kind {
        0 => keep(RoomDims::new(current.width, current.length, current.mean_height().clamp(1.5, 40.0))),
        1 => {
            let high_wall = SlopeWall::from_index(dir.clamp(0, 3) as usize);
            if cur_kind == 0 {
                let lo = current.height.min(2.0).clamp(0.5, 39.5);
                let hi = (current.height + 0.8).clamp(lo.max(1.5) + 0.2, 40.0);
                keep(RoomDims::slanted(current.width, current.length, lo, hi, high_wall))
            } else {
                let hi = parse_len(high_text, cur_high, 0.5, 40.0)?;
                keep(RoomDims::slanted(current.width, current.length, current.height, hi, high_wall)).normalized()
            }
        }
        2 => {
            let ridge = RidgeAxis::from_index(dir.clamp(0, 1) as usize);
            if cur_kind == 0 {
                let lo = current.height.min(2.0).clamp(0.5, 39.5);
                let hi = (current.height + 0.8).clamp(lo.max(1.5) + 0.2, 40.0);
                keep(RoomDims::gable(current.width, current.length, lo, hi, ridge))
            } else {
                let hi = parse_len(high_text, cur_high, 0.5, 40.0)?;
                keep(RoomDims::gable(current.width, current.length, current.height, hi, ridge)).normalized()
            }
        }
        3 => {
            let (_, _, mw, ml) = main_frame(current);
            let half_min = 0.5 * mw.min(ml);
            let default_run = (0.25 * mw.min(ml)).clamp(0.35, half_min);
            if cur_kind == 0 {
                let lo = current.height.min(1.5).clamp(0.5, 39.5);
                let hi = current.height.max(lo + 0.8).clamp(1.5, 40.0);
                keep(RoomDims::double_gable(current.width, current.length, lo, hi, default_run)).normalized()
            } else {
                let hi = parse_len(high_text, cur_high, 0.5, 40.0)?;
                let run = match current.ceiling {
                    Ceiling::DoubleGable { slope_run, .. } => slope_run,
                    _ => default_run,
                };
                keep(RoomDims::double_gable(current.width, current.length, current.height, hi, run)).normalized()
            }
        }
        _ => return None,
    };
    next.is_valid().then_some(next)
}

/// Parse a typed slope angle in degrees (e.g. `"13.1"`, `"13.1°"`, `"13,1 deg"`, `"45/2"`), `0..=75°`.
pub(super) fn parse_angle_deg(text: &str) -> Option<f64> {
    let cleaned = text.trim();
    let cleaned = cleaned.trim_end_matches(|c: char| c == '°' || c.is_ascii_alphabetic() || c.is_whitespace());
    let v = units::eval_number(cleaned)?;
    (v.is_finite() && (0.0..=75.0).contains(&v)).then_some(v)
}

/// Standing-headroom reference threshold: 2.0 m (metric) or 6′ 6″ (imperial).
fn headroom_threshold_m(imperial: bool) -> f64 {
    if imperial {
        6.5 * 0.3048
    } else {
        2.0
    }
}

/// Compact height label for iso-height contour lines on the top-down floor plan.
fn format_contour_height(h_m: f64, imperial: bool) -> String {
    if imperial {
        let total_in = (h_m / 0.0254).round() as i64;
        let (ft, inch) = (total_in / 12, total_in % 12);
        if inch == 0 {
            format!("{ft}′")
        } else {
            format!("{ft}′ {inch}″")
        }
    } else if (h_m * 10.0 - (h_m * 10.0).round()).abs() < 0.05 {
        format!("{h_m:.1} m")
    } else {
        format!("{h_m:.2} m")
    }
}

/// Fraction (`0..=1`) of the ceiling slope run where height is below standing headroom.
pub(super) fn ceiling_low_zone_frac(r: RoomDims) -> f32 {
    if r.is_flat() {
        return 0.0;
    }
    let hr = headroom_threshold_m(units::imperial());
    let lo = r.min_height();
    let hi = r.max_height();
    if lo >= hr {
        0.0
    } else if hi <= hr {
        1.0
    } else {
        ((hr - lo) / (hi - lo)).clamp(0.0, 1.0) as f32
    }
}

/// Iso-height contour lines across the floor plan for sloped and gable ceilings, in the main
/// room's own coordinates (the canvas draws them over the main room; a bay's ceiling is flat).
pub(super) fn build_ceiling_contours(r: RoomDims) -> Vec<PlannerCeilingContour> {
    if r.is_flat() {
        return Vec::new();
    }
    let r = r.normalized();
    if r.has_any_bay() {
        let (_, _, w, l) = main_frame(r);
        return build_ceiling_contours(RoomDims { width: w, length: l, bay: None, extra_bays: [None; 4], ..r });
    }
    let lo = r.min_height();
    let hi = r.max_height();
    let dh = hi - lo;
    if dh < 0.05 {
        return Vec::new();
    }
    let imp = units::imperial();
    let step = if imp {
        if dh <= 1.8 {
            0.3048
        } else if dh <= 4.2 {
            0.6096
        } else {
            0.9144
        }
    } else if dh <= 0.9 {
        0.25
    } else if dh <= 2.8 {
        0.5
    } else {
        1.0
    };

    let hr = headroom_threshold_m(imp);
    let mut levels: Vec<(f64, bool)> = Vec::new();
    let first_k = (lo / step).floor() as i64 + 1;
    let last_k = (hi / step).ceil() as i64 - 1;
    for k in first_k..=last_k {
        let h = k as f64 * step;
        let t = (h - lo) / dh;
        if (0.10..=0.90).contains(&t) {
            let is_hr = (h - hr).abs() < 0.04;
            levels.push((h, is_hr));
        }
    }
    let t_hr = (hr - lo) / dh;
    if (0.08..=0.92).contains(&t_hr) && !levels.iter().any(|&(h, _)| (h - hr).abs() < step * 0.35) {
        levels.push((hr, true));
        levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    let mut out = Vec::new();
    let w = r.width as f32;
    let l = r.length as f32;
    for (h, is_hr) in levels {
        let t = ((h - lo) / dh) as f32;
        let label =
            if is_hr { format!("{} headroom", format_contour_height(h, imp)) } else { format_contour_height(h, imp) };
        match r.ceiling {
            Ceiling::Flat => {}
            Ceiling::Slanted { high_wall, .. } => {
                let (x1, y1, x2, y2) = match high_wall {
                    SlopeWall::Back => (0.0, t * l, w, t * l),
                    SlopeWall::Front => (0.0, (1.0 - t) * l, w, (1.0 - t) * l),
                    SlopeWall::Right => (t * w, 0.0, t * w, l),
                    SlopeWall::Left => ((1.0 - t) * w, 0.0, (1.0 - t) * w, l),
                };
                out.push(PlannerCeilingContour { x1, y1, x2, y2, label: label.into(), low_headroom: is_hr });
            }
            Ceiling::Gable { ridge, .. } => match ridge {
                RidgeAxis::FrontToBack => {
                    let xa = 0.5 * t * w;
                    let xb = (1.0 - 0.5 * t) * w;
                    out.push(PlannerCeilingContour {
                        x1: xa,
                        y1: 0.0,
                        x2: xa,
                        y2: l,
                        label: label.clone().into(),
                        low_headroom: is_hr,
                    });
                    out.push(PlannerCeilingContour {
                        x1: xb,
                        y1: 0.0,
                        x2: xb,
                        y2: l,
                        label: label.into(),
                        low_headroom: is_hr,
                    });
                }
                RidgeAxis::LeftToRight => {
                    let ya = 0.5 * t * l;
                    let yb = (1.0 - 0.5 * t) * l;
                    out.push(PlannerCeilingContour {
                        x1: 0.0,
                        y1: ya,
                        x2: w,
                        y2: ya,
                        label: label.clone().into(),
                        low_headroom: is_hr,
                    });
                    out.push(PlannerCeilingContour {
                        x1: 0.0,
                        y1: yb,
                        x2: w,
                        y2: yb,
                        label: label.into(),
                        low_headroom: is_hr,
                    });
                }
            },
            Ceiling::DoubleGable { slope_run, .. } => {
                let d = t * (slope_run as f32).min(0.5 * w.min(l));
                let x0 = d;
                let x1 = (w - d).max(x0);
                let y0 = d;
                let y1 = (l - d).max(y0);
                out.push(PlannerCeilingContour {
                    x1: x0,
                    y1: y0,
                    x2: x1,
                    y2: y0,
                    label: label.into(),
                    low_headroom: is_hr,
                });
                out.push(PlannerCeilingContour {
                    x1: x0,
                    y1,
                    x2: x1,
                    y2: y1,
                    label: SharedString::default(),
                    low_headroom: is_hr,
                });
                out.push(PlannerCeilingContour {
                    x1: x0,
                    y1: y0,
                    x2: x0,
                    y2: y1,
                    label: SharedString::default(),
                    low_headroom: is_hr,
                });
                out.push(PlannerCeilingContour {
                    x1,
                    y1: y0,
                    x2: x1,
                    y2: y1,
                    label: SharedString::default(),
                    low_headroom: is_hr,
                });
            }
        }
    }
    out
}

/// Human-readable measurement tips, pitch info, and span for sloped/gable ceilings.
pub(super) struct CeilingDescriptions {
    pub(super) pitch_tip: String,
    pub(super) low_wall_tip: String,
    pub(super) high_wall_tip: String,
    pub(super) span_label: String,
    pub(super) measure_hint: String,
}

pub(super) fn ceiling_descriptions(r: RoomDims) -> CeilingDescriptions {
    let r = r.normalized();
    let deg = r.slope_angle_deg();
    let tan = deg.to_radians().tan();
    let grade_pct = tan * 100.0;
    let pitch_12 = tan * 12.0;
    let span = r.slope_span();
    let span_label = if span > 0.0 { units::len(span) } else { String::new() };
    match r.ceiling {
        Ceiling::Flat => CeilingDescriptions {
            pitch_tip: String::new(),
            low_wall_tip: String::new(),
            high_wall_tip: String::new(),
            span_label: String::new(),
            measure_hint: String::new(),
        },
        Ceiling::Slanted { high_wall, .. } => {
            let hi_w = high_wall.name();
            let lo_w = high_wall.opposite().name();
            CeilingDescriptions {
                pitch_tip: format!(
                    "Ceiling pitch: {deg:.1}° ({grade_pct:.0}% grade · {pitch_12:.1}:12 roof pitch) across {span_label}.\nType an angle in degrees (e.g. from a phone level app) to compute the {hi_w} wall height from the {lo_w} wall."
                ),
                low_wall_tip: format!(
                    "Measure straight up from the floor to the ceiling at the {lo_w} wall (lowest wall). Press Enter to apply."
                ),
                high_wall_tip: format!(
                    "Measure straight up from the floor to the ceiling at the {hi_w} wall (highest wall). Press Enter to apply."
                ),
                span_label,
                measure_hint: format!(
                    "Measure floor-to-ceiling at the {lo_w} (low) and {hi_w} (high) walls, or type the angle."
                ),
            }
        }
        Ceiling::Gable { ridge, .. } => {
            let eaves = match ridge {
                RidgeAxis::FrontToBack => "Left & Right",
                RidgeAxis::LeftToRight => "Front & Back",
            };
            CeilingDescriptions {
                pitch_tip: format!(
                    "Roof pitch: {deg:.1}° ({grade_pct:.0}% grade · {pitch_12:.1}:12) on both slopes.\nType an angle in degrees (e.g. from a phone level app) to compute the centre peak height from the outer walls."
                ),
                low_wall_tip: format!(
                    "Measure straight up from the floor to where the ceiling meets the {eaves} walls (eave height). Press Enter to apply."
                ),
                high_wall_tip: "Measure straight up from the floor to the highest centre ridge (peak height). Press Enter to apply."
                    .to_string(),
                span_label,
                measure_hint: format!(
                    "Measure at the {eaves} walls and the centre peak, or type the roof pitch angle."
                ),
            }
        }
        Ceiling::DoubleGable { slope_run, .. } => {
            let (_, _, w, l) = main_frame(r);
            let flat_w = (w - 2.0 * slope_run).max(0.0);
            let flat_l = (l - 2.0 * slope_run).max(0.0);
            let deck = if flat_w > 0.05 && flat_l > 0.05 {
                format!("flat centre {} × {}", units::len(flat_w), units::len(flat_l))
            } else {
                "pyramid hip peak".to_string()
            };
            CeilingDescriptions {
                pitch_tip: format!(
                    "4-way attic pitch: {deg:.1}° ({grade_pct:.0}% grade · {pitch_12:.1}:12) across {} on all four sides ({deck}).\nType an angle in degrees to compute the slope run from wall height and flat top.",
                    units::len(slope_run)
                ),
                low_wall_tip: "Measure straight up from the floor to the knee wall where all four roof slopes begin (eave height). Press Enter to apply."
                    .to_string(),
                high_wall_tip: "Measure straight up from the floor to the central flat ceiling deck. Press Enter to apply."
                    .to_string(),
                span_label,
                measure_hint: format!(
                    "4-way gable with {deck}. Set knee wall, flat top, and either angle or horizontal slope run."
                ),
            }
        }
    }
}
