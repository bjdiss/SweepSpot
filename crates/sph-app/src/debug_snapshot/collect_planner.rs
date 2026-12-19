//! Builders converting Room Planner live or offline state into [`PlannerSnapshot`].

use super::schema::{
    fin, fin_bands, fin_opt, fin_vec, AbsorptionEntrySnapshot, AcousticsEarlyReflectionSnapshot, AcousticsSnapshot,
    BoundarySnapshot, FloorReflectionSnapshot, OccludedSpeakerSnapshot, PlannedSubAlignmentSnapshot,
    PlannerAnalysisSnapshot, PlannerBassComponentSnapshot, PlannerPlotsSnapshot, PlannerReflectionSnapshot,
    PlannerScoresSnapshot, PlannerSnapshot, PlannerTipSnapshot, PlannerUiFlagsSnapshot, RoomModeSnapshot,
    SpeakerAcousticsSnapshot,
};
use crate::planner_view::SavedPlanner;
use sph_core::acoustics::{Acoustics, Surface, BANDS_HZ};
use sph_core::planner::{Analysis, Tip, TipKind};

/// Snapshot of live Room Planner controller data (passed from `planner_view`).
#[derive(Clone, Debug)]
pub struct PlannerLiveData {
    pub saved_state: SavedPlanner,
    pub analysis: Analysis,
    pub acoustics: Option<Acoustics>,
    pub ui_flags: PlannerUiFlagsSnapshot,
}

fn tip_kind_str(kind: TipKind) -> String {
    match kind {
        TipKind::Info => "info",
        TipKind::Good => "good",
        TipKind::Warn => "warn",
    }
    .to_string()
}

fn build_tips(tips: &[Tip]) -> Vec<PlannerTipSnapshot> {
    tips.iter()
        .map(|t| PlannerTipSnapshot { kind: tip_kind_str(t.kind), text: t.text.clone(), detail: t.detail.clone() })
        .collect()
}

fn surface_label(s: Surface) -> String {
    match s {
        Surface::Wall(w) => format!("Wall({w:?})"),
        Surface::Bay => "Bay".to_string(),
        Surface::Floor => "Floor".to_string(),
        Surface::Ceiling => "Ceiling".to_string(),
        Surface::Object { index, top } => {
            if top {
                format!("Object({index}, top)")
            } else {
                format!("Object({index})")
            }
        }
    }
}

pub fn build_planner_snapshot(data: &PlannerLiveData) -> PlannerSnapshot {
    let a = &data.analysis;
    let scores = PlannerScoresSnapshot {
        overall: fin(a.scores.overall),
        bass: fin(a.scores.bass),
        bass_band_hz: a.scores.bass_band,
        consistency: fin_opt(a.scores.consistency),
        image: fin_opt(a.scores.image),
        boundary: fin(a.scores.boundary),
        boundary_available: a.scores.boundary_available,
        reflections: fin_opt(a.scores.reflections),
        rough_db: fin(a.scores.rough_db),
    };

    let sub_alignments = a
        .sub_alignments
        .iter()
        .map(|s| PlannedSubAlignmentSnapshot {
            speaker_index: s.speaker_index,
            delay_ms: fin(s.delay_ms),
            total_delay_ms: fin(s.total_delay_ms),
            invert: s.invert,
            tune_phase_deg: fin(s.tune_phase_deg),
            gain_db: fin(s.gain_db),
            distance_m: fin(s.distance_m),
            avr_distance_m: fin(s.avr_distance_m),
            phase_deg: fin(s.phase_deg),
        })
        .collect();

    let modes = a
        .modes
        .iter()
        .map(|m| RoomModeSnapshot {
            hz: fin(m.hz),
            n: m.n,
            label: m.label.clone(),
            at_seat: fin(m.at_seat),
            t60_s: fin(m.t60_s),
        })
        .collect();

    let boundaries = a
        .boundaries
        .iter()
        .map(|b| BoundarySnapshot {
            speaker: b.speaker,
            wall: b.wall,
            distance_m: fin(b.distance_m),
            side_wall: b.side.0,
            side_distance_m: fin(b.side.1),
            end_wall: b.end.0,
            end_distance_m: fin(b.end.1),
            floor_m: fin(b.floor_m),
            dip_hz: fin(b.dip_hz),
            dip_db: fin(b.dip_db),
            ripple_db: fin(b.ripple_db),
            floor_hz: fin(b.floor_hz),
        })
        .collect();

    let reflections = a
        .reflections
        .iter()
        .map(|r| PlannerReflectionSnapshot {
            speaker: r.speaker,
            wall: r.wall,
            x: fin(r.x),
            y: fin(r.y),
            extra_m: fin(r.extra_m),
            delay_ms: fin(r.delay_ms),
            level_db: fin(r.level_db),
            treated: r.treated,
        })
        .collect();

    let floor_reflections = a
        .floor_reflections
        .iter()
        .map(|r| FloorReflectionSnapshot { speaker: r.speaker, x: fin(r.x), y: fin(r.y), on_rug: r.on_rug })
        .collect();

    let occluded = a
        .occluded
        .iter()
        .map(|o| OccludedSpeakerSnapshot { speaker: o.speaker, by_object: o.by_object, loss_db: fin(o.loss_db) })
        .collect();

    let grid_hz: Vec<f64> = a.curve.iter().map(|&(f, _)| f).collect();
    let system_curve_db: Vec<Option<f64>> = a.curve.iter().map(|&(_, y)| fin(y)).collect();
    let target_curve_db: Vec<Option<f64>> = a.target_curve.iter().map(|&(_, y)| fin(y)).collect();
    let (seat_spread_lo_db, seat_spread_hi_db) = match &a.seat_spread {
        Some((lo, hi)) => {
            (Some(lo.iter().map(|&(_, y)| fin(y)).collect()), Some(hi.iter().map(|&(_, y)| fin(y)).collect()))
        }
        None => (None, None),
    };
    let components = a
        .bass_components
        .iter()
        .map(|c| PlannerBassComponentSnapshot {
            speaker_index: c.speaker_index,
            label: c.label.clone(),
            short_label: c.short_label.clone(),
            is_sub: c.is_sub,
            rough_db: fin_opt(c.rough_db),
            curve_db: c.curve.iter().map(|&(_, y)| fin(y)).collect(),
        })
        .collect();

    let analysis = PlannerAnalysisSnapshot {
        scores,
        schroeder_hz: fin(a.schroeder_hz),
        effective_crossover_hz: fin(a.effective_crossover_hz),
        stereo_angle_deg: fin_opt(a.stereo_angle_deg),
        distance_diff_m: fin_opt(a.distance_diff_m),
        sub_alignments,
        sub_align_rms_before_db: fin_opt(a.sub_align_rms_before_db),
        sub_align_eff_before_db: fin_opt(a.sub_align_eff_before_db),
        sub_align_eff_after_db: fin_opt(a.sub_align_eff_after_db),
        modes,
        boundaries,
        reflections,
        floor_reflections,
        occluded,
        tips: build_tips(&a.tips),
        plots: PlannerPlotsSnapshot {
            grid_hz,
            system_curve_db,
            target_curve_db,
            seat_spread_lo_db,
            seat_spread_hi_db,
            components,
        },
    };

    let acoustics = data.acoustics.as_ref().map(build_acoustics_snapshot);

    PlannerSnapshot { saved_state: data.saved_state.clone(), ui_flags: data.ui_flags.clone(), analysis, acoustics }
}

pub fn build_acoustics_snapshot(ac: &Acoustics) -> AcousticsSnapshot {
    let absorption = ac
        .absorption
        .iter()
        .map(|(name, bands)| AbsorptionEntrySnapshot { name: name.clone(), sabins_m2: fin_bands(*bands) })
        .collect();

    let speakers = ac
        .speakers
        .iter()
        .map(|s| SpeakerAcousticsSnapshot {
            speaker: s.speaker,
            distance_m: fin(s.distance_m),
            wall_blocked: s.wall_blocked,
            blocked_by: s.blocked_by.clone(),
            shadow_db: fin_bands(s.shadow_db),
            clear_below_m: fin_vec(&s.clear_below_m),
            rt60: fin_bands(s.rt60),
            edt: fin_bands(s.edt),
            c50: fin_bands(s.c50),
            c80: fin_bands(s.c80),
            dr_db: fin_bands(s.dr_db),
            reflections: s
                .reflections
                .iter()
                .map(|r| AcousticsEarlyReflectionSnapshot {
                    speaker: r.speaker,
                    surface: surface_label(r.surface),
                    material: r.material.to_string(),
                    point: r.point,
                    delay_ms: fin(r.delay_ms),
                    level_db: fin_bands(r.level_db),
                })
                .collect(),
            echogram_1ms_db: fin_vec(&s.echogram),
        })
        .collect();

    AcousticsSnapshot {
        bands_hz: BANDS_HZ.to_vec(),
        volume_m3: fin(ac.volume_m3),
        surface_m2: fin(ac.surface_m2),
        schroeder_hz: fin(ac.schroeder_hz),
        rt_mid_s: fin(ac.rt_mid()),
        eyring_s: fin_bands(ac.eyring),
        sabine_s: fin_bands(ac.sabine),
        rt60_s: fin_bands(ac.rt60),
        edt_s: fin_bands(ac.edt),
        c50_db: fin_bands(ac.c50),
        c80_db: fin_bands(ac.c80),
        dr_db: fin_bands(ac.dr_db),
        absorption,
        echogram_1ms_db: fin_vec(&ac.echogram),
        speakers,
        tips: build_tips(&ac.tips),
    }
}
