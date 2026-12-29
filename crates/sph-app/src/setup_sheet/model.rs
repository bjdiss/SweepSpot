//! Unified Setup Sheet data types and assembly from Room Planner, Measure, and EQ Studio.

use super::placement::{build_placements, build_treatments, build_triangle_summary, describe_arch, describe_room_dims};
use crate::app::State;
use crate::debug_snapshot::EqLiveData;
use crate::planner_view::{format_move_delta_long, PlannerSheetSource};
use sph_core::channels::Role;
use sph_core::planner::{footprints_match, Analysis, Layout, PlannedSpeaker};
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::{clamp_crossover_hz, SubHardwareReadout};
use sph_core::units;

/// RGB hex color for consistent badges across the Slint overlay, SVG blueprint, and HTML sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HexColor(pub &'static str);

impl HexColor {
    pub fn to_rgb(self) -> (u8, u8, u8) {
        let s = self.0.trim_start_matches('#');
        if s.len() != 6 {
            return (59, 130, 246);
        }
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(59);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(130);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(246);
        (r, g, b)
    }
}

pub fn role_hex(role: Role, sub_ordinal: usize) -> HexColor {
    match role {
        Role::Left => HexColor("#3b82f6"),
        Role::Right => HexColor("#ef4444"),
        Role::Center => HexColor("#10b981"),
        Role::Sub => match sub_ordinal % 4 {
            0 => HexColor("#8b5cf6"),
            1 => HexColor("#f59e0b"),
            2 => HexColor("#06b6d4"),
            _ => HexColor("#ec4899"),
        },
        Role::SurroundLeft => HexColor("#6366f1"),
        Role::SurroundRight => HexColor("#ec4899"),
        Role::RearLeft => HexColor("#14b8a6"),
        Role::RearRight => HexColor("#f97316"),
        Role::Other => HexColor("#64748b"),
    }
}

pub fn speaker_hex(speakers: &[PlannedSpeaker], index: usize) -> HexColor {
    let Some(sp) = speakers.get(index) else { return HexColor("#64748b") };
    let ord = if sp.role.is_sub() { speakers[..index].iter().filter(|s| s.role.is_sub()).count() } else { 0 };
    role_hex(sp.role, ord)
}

#[derive(Clone, Debug)]
pub struct ScorePartSummary {
    pub label: String,
    pub value: Option<f64>,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct MoveStep {
    pub name: String,
    pub color: HexColor,
    pub instruction: String,
    pub total_dist: String,
}

#[derive(Clone, Debug)]
pub struct PlacementRow {
    pub tag: String,
    pub name: String,
    pub kind_label: String,
    pub color: HexColor,
    pub wall_side: String,
    pub wall_fb: String,
    pub height_note: String,
    pub aim_note: String,
    pub seat_dist: String,
    pub extra_note: String,
}

#[derive(Clone, Debug)]
pub struct TreatmentRow {
    pub tag: String,
    pub name: String,
    pub object_index: usize,
    pub size_text: String,
    pub material_text: String,
    pub location_text: String,
    pub mount_text: String,
}

#[derive(Clone, Debug)]
pub struct SubSettingRow {
    pub label: String,
    pub color: HexColor,
    pub delay_text: String,
    pub phase_text: String,
    pub gain_text: String,
    pub avr_text: String,
}

#[derive(Clone, Debug)]
pub struct ReceiverSettingRow {
    pub label: String,
    pub distance: String,
    pub delay: String,
    pub trim: String,
}

#[derive(Clone, Debug)]
pub struct EqBandRow {
    pub index: usize,
    pub scope: String,
    pub kind_code: String,
    pub freq_text: String,
    pub gain_text: String,
    pub q_text: String,
}

#[derive(Clone, Debug)]
pub struct EqSummary {
    pub source_name: String,
    pub mode_label: String,
    pub preamp_text: String,
    pub bypassed: bool,
    pub channel_settings: Vec<String>,
    pub bands: Vec<EqBandRow>,
}

/// Read-only Measure snapshot extracted safely from `app::State`.
#[derive(Clone, Debug)]
pub struct MeasureSheetInfo {
    pub position_name: String,
    pub position_score: Option<f64>,
    pub crossover_text: Option<String>,
    pub sub_rows: Vec<SubSettingRow>,
    pub receiver_rows: Vec<ReceiverSettingRow>,
    pub has_distances: bool,
}

#[derive(Clone, Debug)]
pub struct SetupSheetData {
    pub room_dims_text: String,
    pub room_arch_text: String,
    pub units_label: String,
    pub score: f64,
    pub verdict: String,
    pub acoustics_summary: String,
    pub triangle_summary: String,
    pub score_parts: Vec<ScorePartSummary>,
    pub compare_name: Option<String>,
    pub compare_delta_text: String,
    pub move_steps: Vec<MoveStep>,
    pub placements: Vec<PlacementRow>,
    pub shopping_list: Vec<String>,
    pub treatments: Vec<TreatmentRow>,
    pub hardware_source: String,
    pub hardware_from_measure: bool,
    pub crossover_text: String,
    pub sub_rows: Vec<SubSettingRow>,
    pub receiver_rows: Vec<ReceiverSettingRow>,
    pub receiver_has_distances: bool,
    pub eq: Option<EqSummary>,
}

/// Extract active/selected measured position's receiver & subwoofer settings from Measure state.
pub fn collect_measure_info(st: &State) -> Option<MeasureSheetInfo> {
    let sel = st.selected.filter(|&i| i < st.positions.len() && !st.positions[i].hidden)?;
    let pos = &st.positions[sel];
    let main = pos.main();
    let r = &main.report;
    let c = st.options().speed_of_sound();
    let sv = pos.eval.as_ref().and_then(|e| e.assessment.system.as_ref());

    let receiver_rows: Vec<ReceiverSettingRow> = r
        .channel_settings
        .iter()
        .map(|cs| {
            let d = main.distances.get(&cs.channel).copied().or(cs.distance_m);
            ReceiverSettingRow {
                label: cs.label.clone(),
                distance: d.map_or_else(|| "—".to_string(), units::len),
                delay: format!("{:.2} ms", cs.delay_ms),
                trim: format!("{:+.1} dB", cs.trim_db),
            }
        })
        .collect();
    let is_sep_21 = main.data.stereo_sub == StereoSubKind::Separated;
    let hw_fc = main.data.stereo_sub_crossover_hz.unwrap_or(80.0);
    let eff_fc = if is_sep_21 {
        Some(hw_fc)
    } else {
        sv.and_then(|s| s.effective_crossover_hz).or_else(|| st.settings.crossover_hz())
    };
    let crossover_text = sv.filter(|s| !s.active_subs.is_empty()).map(|_| {
        if is_sep_21 {
            format!("~{hw_fc:.0} Hz (hardware stereo 2.1)")
        } else if let Some(fc) = eff_fc {
            format!("{fc:.0} Hz · {}", st.settings.crossover_mode.short_label())
        } else {
            "In-chain hardware crossover".to_string()
        }
    });
    let non_sub_count = r.speakers.iter().filter(|s| !s.is_sub).count();
    let mains_lbl = if non_sub_count > 2 { "L/R/C/Surr" } else { "L/R" };
    let sub_rows = sv
        .map(|s| {
            let fc = eff_fc.unwrap_or(80.0);
            s.active_subs
                .iter()
                .enumerate()
                .map(|(k, sub)| {
                    let label =
                        pos.speaker(sub.channel).map_or_else(|| format!("Sub {}", k + 1), |sp| sp.label.clone());
                    let hw =
                        SubHardwareReadout::compute(sub.delay_ms, fc, c, main.distances.get(&sub.channel).copied());
                    let raw_ph = if sub.phase_deg.is_finite() { sub.phase_deg } else { 0.0 };
                    let combined = (raw_ph + if sub.invert { 180.0 } else { 0.0 }).rem_euclid(360.0);
                    let ph = if combined >= 359.5 || combined < 0.5 { 0.0 } else { combined.round() };
                    let phase_text = if ph < 0.5 {
                        "0° (Normal)".into()
                    } else if (ph - 180.0).abs() < 0.5 {
                        "180° (Inverted)".into()
                    } else {
                        format!("{ph:.0}°")
                    };
                    SubSettingRow {
                        label,
                        color: role_hex(Role::Sub, k),
                        delay_text: format!("{:+.2} ms", sub.delay_ms),
                        phase_text,
                        gain_text: if sub.gain_db >= 11.5 {
                            format!("{:+.1} dB (trim max — raise sub knob)", sub.gain_db)
                        } else if sub.gain_db >= 8.0 {
                            format!("{:+.1} dB (or raise sub knob)", sub.gain_db)
                        } else {
                            format!("{:+.1} dB", sub.gain_db)
                        },
                        avr_text: if sub.delay_ms <= -0.05 {
                            let pol = if sub.invert { " + 180° polarity" } else { "" };
                            let dist = units::short(hw.avr_delta_m.abs());
                            let net_ph = (combined + hw.phase_deg).rem_euclid(360.0);
                            format!(
                                "AVR delay: add +{:.2} ms to {mains_lbl} (keep Sub){pol}  |  AVR dist: Sub +{dist}{pol}\nOr sub phase dial: {net_ph:.0}° @ {fc:.0} Hz (0° polarity, 0 ms delay)",
                                -sub.delay_ms
                            )
                        } else {
                            hw.format_compact()
                        },
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    Some(MeasureSheetInfo {
        position_name: pos.name.clone(),
        position_score: pos.score(),
        crossover_text,
        sub_rows,
        receiver_rows: if receiver_rows.len() >= 2 { receiver_rows } else { Vec::new() },
        has_distances: main.distances.len() >= 2,
    })
}

fn verdict_label(overall: f64) -> &'static str {
    if overall >= 80.0 {
        "Great placement"
    } else if overall >= 65.0 {
        "Good placement"
    } else if overall >= 45.0 {
        "Fair placement"
    } else {
        "Rough placement"
    }
}

fn active_role_key(layout: &Layout, idx: usize) -> Option<(Role, usize)> {
    let sp = layout.speakers.get(idx)?;
    if sp.disabled {
        return None;
    }
    let occ = layout.speakers[..idx].iter().filter(|s| !s.disabled && s.role == sp.role).count();
    Some((sp.role, occ))
}

fn build_move_steps(ref_layout: &Layout, cur_layout: &Layout) -> Vec<MoveStep> {
    if !footprints_match(ref_layout.room, cur_layout.room) {
        return Vec::new();
    }
    let mut steps = Vec::new();
    let (dx_s, dy_s) = (cur_layout.seat.x - ref_layout.seat.x, cur_layout.seat.y - ref_layout.seat.y);
    let d_s = dx_s.hypot(dy_s);
    if d_s > 0.02 {
        steps.push(MoveStep {
            name: cur_layout.seat_display_name(),
            color: HexColor("#64748b"),
            instruction: format_move_delta_long(dx_s, dy_s),
            total_dist: units::short(d_s),
        });
    }
    for (ci, csp) in cur_layout.speakers.iter().enumerate() {
        let Some(key) = active_role_key(cur_layout, ci) else { continue };
        let ref_sp = ref_layout
            .speakers
            .iter()
            .enumerate()
            .find(|(ri, _)| active_role_key(ref_layout, *ri) == Some(key))
            .map(|(_, s)| s);
        if let Some(rsp) = ref_sp {
            let (dx, dy) = (csp.pos.x - rsp.pos.x, csp.pos.y - rsp.pos.y);
            let d = dx.hypot(dy);
            if d > 0.02 {
                steps.push(MoveStep {
                    name: cur_layout.speaker_display_name(ci),
                    color: speaker_hex(&cur_layout.speakers, ci),
                    instruction: format_move_delta_long(dx, dy),
                    total_dist: units::short(d),
                });
            }
        }
    }
    steps
}

fn build_planner_sub_rows(layout: &Layout, analysis: &Analysis) -> Vec<SubSettingRow> {
    let fc = clamp_crossover_hz(analysis.effective_crossover_hz);
    layout
        .speakers
        .iter()
        .enumerate()
        .filter(|(_, sp)| sp.is_active_sub())
        .map(|(i, _)| {
            let al = crate::planner_view::sub_controls::align_for_speaker(layout, analysis, i);
            let combined = al.tune_phase_deg.rem_euclid(360.0);
            let ph = if combined >= 359.5 || combined < 0.5 { 0.0 } else { combined.round() };
            let phase_text = if ph < 0.5 {
                "0° (Normal)".into()
            } else if (ph - 180.0).abs() < 0.5 {
                "180° (Inverted)".into()
            } else {
                format!("{ph:.0}°")
            };
            let avr_text = if !layout.sub_use_delay {
                "Delay disabled".into()
            } else {
                let avr = format!("AVR {}", units::len(al.avr_distance_m));
                let aph = if al.phase_deg.abs() < 0.5 { "0°".to_string() } else { format!("{:+.0}°", al.phase_deg) };
                if (al.total_delay_ms - al.delay_ms).abs() >= 0.05 {
                    format!("{avr} · DSP {:+.2} ms · {aph} @ {fc:.0} Hz", al.total_delay_ms)
                } else {
                    format!("{avr} · {aph} @ {fc:.0} Hz")
                }
            };
            SubSettingRow {
                label: layout.speaker_display_name(i),
                color: speaker_hex(&layout.speakers, i),
                delay_text: format!("{:+.2} ms", al.delay_ms),
                phase_text,
                gain_text: format!("{:+.1} dB", al.gain_db),
                avr_text,
            }
        })
        .collect()
}

fn build_eq_summary(eq: &EqLiveData) -> Option<EqSummary> {
    let (input, res) = (eq.input.as_ref()?, eq.result.as_ref()?);
    let mut ordered: Vec<(String, &sph_core::eq::EqFilter)> = Vec::new();
    let mut shared: Vec<_> = res.shared_filters.iter().filter(|f| f.enabled).collect();
    shared.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz).then_with(|| a.id.cmp(&b.id)));
    for f in shared {
        ordered.push((String::new(), f));
    }
    for ch in &res.channels {
        let mut flts: Vec<_> = ch.filters.iter().filter(|f| f.enabled).collect();
        flts.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz).then_with(|| a.id.cmp(&b.id)));
        for f in flts {
            ordered.push((ch.label.clone(), f));
        }
    }
    let min_delay =
        res.channels.iter().map(|c| if c.delay_ms.is_finite() { c.delay_ms } else { 0.0 }).fold(0.0_f64, f64::min);
    let delay_shift = if min_delay < 0.0 { -min_delay } else { 0.0 };
    let mut channel_settings = Vec::new();
    for ch in &res.channels {
        let d_ms = (if ch.delay_ms.is_finite() { ch.delay_ms } else { 0.0 } + delay_shift).max(0.0);
        let gain_db = if ch.gain_db.is_finite() { ch.gain_db } else { 0.0 };
        let eff_ph = ch.effective_phase_deg().rem_euclid(360.0);
        let ph = if eff_ph >= 359.5 || eff_ph < 0.5 { 0.0 } else { eff_ph.round() };
        let inv = ch.is_effectively_inverted();
        let has_phase = ph >= 0.5 && (ph - 180.0).abs() >= 0.5;
        let mut parts = Vec::new();
        if d_ms >= 0.01 {
            parts.push(format!("delay {d_ms:.2} ms"));
        }
        if gain_db.abs() >= 0.05 {
            parts.push(format!("gain {gain_db:+.1} dB"));
        }
        if inv {
            parts.push("polarity inverted".to_string());
        } else if has_phase {
            parts.push(format!("phase {ph:.0}°"));
        }
        if !parts.is_empty() {
            channel_settings.push(format!("{}: {}", ch.label, parts.join(", ")));
        }
    }
    if ordered.is_empty() && channel_settings.is_empty() {
        return None;
    }
    let preamp_db = if res.metrics.preamp_db.is_finite() { res.metrics.preamp_db } else { 0.0 };
    let preamp_text = if preamp_db.abs() < 0.05 { "0.0 dB".into() } else { format!("{preamp_db:+.1} dB") };
    let bands = ordered
        .into_iter()
        .enumerate()
        .map(|(idx, (scope, flt))| {
            let freq_text = if flt.freq_hz >= 1000.0 {
                format!("{:.2} kHz", flt.freq_hz / 1000.0)
            } else if flt.freq_hz < 100.0 {
                format!("{:.1} Hz", flt.freq_hz)
            } else {
                format!("{:.0} Hz", flt.freq_hz)
            };
            EqBandRow {
                index: idx + 1,
                scope,
                kind_code: flt.kind.short_code().to_string(),
                freq_text,
                gain_text: if flt.kind.uses_gain() { format!("{:+.1} dB", flt.gain_db) } else { "—".into() },
                q_text: if flt.kind.uses_q() { format!("Q {:.2}", flt.q) } else { "1st".into() },
            }
        })
        .collect();
    Some(EqSummary {
        source_name: input.source_name.clone(),
        mode_label: res.config.mode.label().to_string(),
        preamp_text,
        bypassed: eq.bypass,
        channel_settings,
        bands,
    })
}

fn score_parts(analysis: &Analysis) -> Vec<ScorePartSummary> {
    let mut parts = vec![ScorePartSummary {
        label: "Bass at seat".into(),
        value: Some(analysis.scores.bass),
        detail: format!("±{:.1} dB (Schroeder ≈ {:.0} Hz)", analysis.scores.rough_db, analysis.schroeder_hz),
    }];
    if let Some(c) = analysis.scores.consistency {
        parts.push(ScorePartSummary { label: "Seat-to-seat".into(), value: Some(c), detail: String::new() });
    }
    if let Some(img) = analysis.scores.image {
        parts.push(ScorePartSummary { label: "Stereo image".into(), value: Some(img), detail: String::new() });
    }
    if analysis.scores.boundary_available {
        parts.push(ScorePartSummary {
            label: "Wall & floor bounce".into(),
            value: Some(analysis.scores.boundary),
            detail: String::new(),
        });
    }
    if let Some(r) = analysis.scores.reflections {
        parts.push(ScorePartSummary { label: "Early reflections".into(), value: Some(r), detail: String::new() });
    }
    parts
}

/// Assemble the complete Setup Sheet data model from Room Planner, optional Measure state, and EQ Studio.
pub fn build_setup_sheet(
    planner: &PlannerSheetSource,
    measure: Option<&MeasureSheetInfo>,
    eq: Option<&EqLiveData>,
) -> SetupSheetData {
    let layout = &planner.layout;
    let analysis = &planner.analysis;
    let overall = if analysis.scores.overall.is_finite() { analysis.scores.overall.clamp(0.0, 100.0) } else { 0.0 };
    let acoustics_summary = planner
        .acoustics
        .as_ref()
        .map(|a| {
            format!(
                "RT60 (mids) {:.2} s · Clarity C50 {:+.1} dB · Volume {:.0} m³",
                0.5 * (a.rt60[2] + a.rt60[3]),
                0.5 * (a.c50[2] + a.c50[3]),
                a.volume_m3
            )
        })
        .unwrap_or_default();
    let compare_delta_text = match (planner.compare_name.as_ref(), planner.compare_ref_overall) {
        (Some(name), Some(ref_ov)) if ref_ov.is_finite() => {
            let d = (overall - ref_ov).round() as i32;
            let sign = if d > 0 {
                format!("+{d}")
            } else if d < 0 {
                format!("−{}", -d)
            } else {
                "±0".into()
            };
            format!("{sign} pts vs \"{name}\"")
        }
        _ => String::new(),
    };
    let move_steps = planner.compare_layout.as_ref().map(|r| build_move_steps(r, layout)).unwrap_or_default();
    let placements = build_placements(layout);
    let (shopping_list, treatments) = build_treatments(layout);

    let has_subs = layout.speakers.iter().any(|s| s.is_active_sub());
    let (hardware_source, hardware_from_measure, crossover_text, sub_rows, receiver_rows, receiver_has_distances) =
        if let Some(m) = measure.filter(|m| !m.receiver_rows.is_empty() || !m.sub_rows.is_empty()) {
            let sc = m.position_score.map(|v| format!(" · score {v:.0}")).unwrap_or_default();
            (
                format!("Measured ({}{sc})", m.position_name),
                true,
                m.crossover_text.clone().unwrap_or_default(),
                m.sub_rows.clone(),
                m.receiver_rows.clone(),
                m.has_distances,
            )
        } else {
            let fc = clamp_crossover_hz(analysis.effective_crossover_hz);
            let xo =
                if has_subs { format!("{fc:.0} Hz · {}", layout.crossover_mode.short_label()) } else { String::new() };
            ("Room Planner prediction".into(), false, xo, build_planner_sub_rows(layout, analysis), Vec::new(), false)
        };

    SetupSheetData {
        room_dims_text: describe_room_dims(layout.room),
        room_arch_text: describe_arch(layout),
        units_label: if units::imperial() { "Imperial (ft · in)".into() } else { "Metric (cm)".into() },
        score: overall,
        verdict: verdict_label(overall).into(),
        acoustics_summary,
        triangle_summary: build_triangle_summary(layout, analysis),
        score_parts: score_parts(analysis),
        compare_name: planner.compare_name.clone(),
        compare_delta_text,
        move_steps,
        placements,
        shopping_list,
        treatments,
        hardware_source,
        hardware_from_measure,
        crossover_text,
        sub_rows,
        receiver_rows,
        receiver_has_distances,
        eq: eq.and_then(build_eq_summary),
    }
}
