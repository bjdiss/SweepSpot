//! Reflection, treatment, open-door, preference-curve, and room-proportion diagnosis tips.

use super::*;
use crate::room::RoomDims;
use crate::units::{len, short};

pub(super) fn tip_reflections_and_room(
    layout: &Layout,
    room: RoomDims,
    scores: &Scores,
    reflections: &[Reflection],
    floor_reflections: &[FloorReflection],
    ceiling_reflections: &[CeilingReflection],
    items: &mut Vec<(f64, Tip)>,
) {
    let early: Vec<&Reflection> = reflections.iter().filter(|r| r.delay_ms <= EARLY_REFLECTION_MS).collect();
    let strong = |r: &Reflection| r.level_db > EARLY_REFLECTION_DB;
    // A reflection a panel already covers gets no second panel, also when that panel absorbs
    // too little to treat it.
    if let Some(r) = early.iter().filter(|r| strong(r) && !r.covered).max_by(|a, b| a.level_db.total_cmp(&b.level_db)) {
        let rel_phrase = if r.level_db <= -0.5 {
            format!("{:.0} dB below the direct sound", -r.level_db)
        } else if r.level_db >= 0.5 {
            format!("{:.0} dB above the direct sound", r.level_db)
        } else {
            "as loud as the direct sound".to_string()
        };
        let segments = layout
            .speakers
            .get(r.speaker)
            .map(|sp| {
                vec![
                    TipSegment::line(sp.pos.x, sp.pos.y, r.x, r.y),
                    TipSegment::line(r.x, r.y, layout.seat.x, layout.seat.y),
                ]
            })
            .unwrap_or_default();
        let mut tip = Tip::new(
            TipKind::Info,
            format!(
                "The {} reflects {} {rel_phrase}, {:.1} ms late. A panel at its marker reduces it.",
                wall_name(r.wall),
                speaker_phrase(layout, r.speaker),
                r.delay_ms,
            ),
            "ITU-R BS.1116 asks critical listening rooms for reflections within 15 ms to be at least 10 dB below \
             the direct sound. Absorbing it sharpens the image and centre; lateral reflections also widen the \
             apparent source, so treating it is optional. Most untreated rooms miss the criterion by a few dB.",
        )
        .with_topic(LabTopic::EarlyReflections)
        .with_spotlight(TipSpotlight {
            seat: true,
            speakers: vec![r.speaker],
            point: Some((r.x, r.y)),
            segments,
            badge: "Panel here".into(),
            ..Default::default()
        });
        if let Some(coord) = tip_actions::wall_reflection_panel_coord(room, r.wall, r.wall_x, r.wall_y) {
            let act =
                TipAction::PlaceWallPanel { speaker: r.speaker, wall: r.wall, coord, x: r.wall_x, y: r.wall_y, z: r.z };
            if tip_actions::preview_layout_for_action(layout, &act).is_some() {
                tip = tip.with_action(act);
            }
        }
        items.push((if r.level_db > -5.0 && r.delay_ms < 5.0 { 52.0 } else { 34.0 }, tip));
    } else if !early.is_empty() && early.iter().any(|r| r.treated) && !early.iter().any(|r| strong(r)) {
        items.push((
            36.0,
            Tip::new(
                TipKind::Good,
                "Early side-wall reflections are ≥ 10 dB below the direct sound (ITU-R BS.1116).",
                "Panels sharpen the image and centre; the bass is unchanged.",
            )
            .with_topic(LabTopic::EarlyReflections),
        ));
    }

    tip_floor_and_ceiling(layout, room, floor_reflections, ceiling_reflections, items);

    if crate::openings::any_open_door(layout.room, &layout.objects) {
        items.push((45.0, coupled_opening_tip(layout)));
    }

    if scores.bass_band.is_some() && scores.bass >= 80.0 {
        let shelf = layout.bass_shelf_db.clamp(0.0, 10.0);
        items.push((
            38.0,
            Tip::new(
                TipKind::Good,
                format!("Bass tracks your +{shelf:.0} dB preference curve within ±{:.1} dB.", scores.rough_db),
                "",
            )
            .with_topic(LabTopic::HouseCurveVolume),
        ));
    }

    if let Some((hz, a, b)) = coincident_axial_modes(room) {
        let name = |n: [u32; 3]| mode_label(n).to_lowercase();
        let mut tip = Tip::new(
            TipKind::Info,
            format!("The room's proportions stack two modes near {hz:.0} Hz."),
            format!(
                "The {} and the {} coincide: a stronger, longer-ringing resonance. Placement can't move it; the \
                 Standing waves map at {hz:.0} Hz shows where it is weakest.",
                name(a),
                name(b)
            ),
        )
        .with_topic(LabTopic::RoomRatios)
        .with_spotlight(TipSpotlight {
            freq_hz: (20.0..=250.0).contains(&hz).then_some(hz),
            badge: format!("{hz:.0} Hz modes"),
            ..Default::default()
        });
        if (20.0..=200.0).contains(&hz) {
            tip = tip.with_action(TipAction::ShowStandingWave { freq_hz: hz });
        }
        items.push((40.0, tip));
    }
}

fn tip_floor_and_ceiling(
    layout: &Layout,
    room: RoomDims,
    floor_reflections: &[FloorReflection],
    ceiling_reflections: &[CeilingReflection],
    items: &mut Vec<(f64, Tip)>,
) {
    if layout.objects.iter().any(|o| !o.disabled && o.kind == ObjectKind::Rug) {
        let front: Vec<&FloorReflection> =
            floor_reflections.iter().filter(|f| is_front_main(layout.speakers[f.speaker].role)).collect();
        let carpet_treats = layout.floor_covering.treats_floor_reflection();
        if !front.is_empty() && front.iter().all(|f| f.on_rug) && !carpet_treats {
            items.push((
                40.0,
                Tip::new(
                    TipKind::Good,
                    "The rug covers the front speakers' floor reflections.",
                    "It softens them in the mids and treble; the bass is unchanged.",
                )
                .with_topic(LabTopic::WhyRugsMissBass),
            ));
        } else if let Some(off) = front.iter().find(|f| !f.treated) {
            let mut spot = TipSpotlight {
                speakers: vec![off.speaker],
                point: Some((off.x, off.y)),
                badge: "Floor bounce".into(),
                ..Default::default()
            };
            let mut tip = Tip::new(
                TipKind::Info,
                format!(
                    "The {}'s floor reflection is off the rug. Move the rug under its marker.",
                    layout.speakers[off.speaker].role.name()
                ),
                format!(
                    "It lands {} from the front wall, {} from the left wall. A rug there softens that reflection in \
                     the mids and treble.",
                    len(off.y - layout.room.main_box()[1]),
                    len(off.x - layout.room.main_box()[0])
                ),
            )
            .with_topic(LabTopic::WhyRugsMissBass);
            if let Some((rug_k, rx, ry)) = tip_fixes::rug_cover_target(layout, room, &front) {
                let rug = layout.objects[rug_k];
                let (ox, oy) = rug.centre();
                let (nx, ny) = (rx + 0.5 * rug.w, ry + 0.5 * rug.d);
                spot.objects.push(rug_k);
                spot.segments.push(TipSegment::arrow(ox, oy, nx, ny));
                tip = tip.with_action(TipAction::MoveRug { object: rug_k, x: rx, y: ry });
            }
            items.push((46.0, tip.with_spotlight(spot)));
        }
    }

    let bare = ceiling_reflections
        .iter()
        .filter(|c| !c.covered && c.delay_ms <= EARLY_REFLECTION_MS && is_front_main(layout.speakers[c.speaker].role))
        .min_by(|a, b| a.delay_ms.total_cmp(&b.delay_ms));
    if let Some(c) = bare {
        let segments = layout
            .speakers
            .get(c.speaker)
            .map(|sp| {
                vec![
                    TipSegment::line(sp.pos.x, sp.pos.y, c.x, c.y),
                    TipSegment::line(c.x, c.y, layout.seat.x, layout.seat.y),
                ]
            })
            .unwrap_or_default();
        items.push((
            28.0,
            Tip::new(
                TipKind::Info,
                format!(
                    "The {}'s ceiling reflection is untreated, {:.1} ms late. A ceiling panel at its marker reduces it.",
                    layout.speakers[c.speaker].role.name(),
                    c.delay_ms,
                ),
                format!(
                    "It lands {} from the front wall, {} from the left wall. A panel hung there absorbs that \
                     reflection in the mids and treble; an air gap above the panel extends it lower.",
                    len(c.y - layout.room.main_box()[1]),
                    len(c.x - layout.room.main_box()[0])
                ),
            )
            .with_topic(LabTopic::PanelAirGap)
            .with_spotlight(TipSpotlight {
                seat: true,
                speakers: vec![c.speaker],
                point: Some((c.x, c.y)),
                segments,
                badge: "Ceiling panel".into(),
                ..Default::default()
            })
            .with_action(TipAction::PlaceCeilingPanel(*c)),
        ));
    }
}

fn coupled_opening_tip(layout: &Layout) -> Tip {
    let mut coupled_desc: Option<(crate::coupled_space::CoupledSpace, f64, f64)> = None;
    let mut has_opening = false;
    let mut active_objects = Vec::new();
    for (k, o) in layout.objects.iter().enumerate() {
        let active = (o.kind == ObjectKind::Opening || (o.kind == ObjectKind::Door && o.open))
            && crate::openings::is_mounted_opening(layout.room, o);
        if !active {
            continue;
        }
        active_objects.push(k);
        if o.kind == ObjectKind::Opening {
            has_opening = true;
        }
        if !o.coupled.is_free_space() {
            if let Some((lo, hi, _)) = crate::openings::opening_obb(layout.room, o) {
                let area = (hi[0] - lo[0]).max(hi[1] - lo[1]) * (hi[2] - lo[2]);
                if coupled_desc.is_none_or(|(_, best_area, _)| area > best_area) {
                    coupled_desc = Some((o.coupled, area, o.coupled.transmission_loss_factor(area, 80.0)));
                }
            }
        }
    }
    let spotlight = TipSpotlight { objects: active_objects.clone(), ..Default::default() };
    if let Some((space, _, loss)) = coupled_desc {
        let lost_pct = (loss * 100.0).round();
        let ret_pct = (100.0 - lost_pct).max(0.0);
        let tail_note = if space == crate::coupled_space::CoupledSpace::Stairwell {
            " Real stairwells also add a longer, lively mid/high reverb tail."
        } else {
            ""
        };
        Tip::new(
            TipKind::Info,
            format!(
                "Open to {}: ~{lost_pct:.0}% absorbed, ~{ret_pct:.0}% returns at ~80 Hz.{tail_note}",
                space.long_label()
            ),
            "Uses the Sabine coupled-volume energy balance α_eff = A₂ / (S_open + A₂) for low-frequency damping \
             (minus the replaced wall's absorption). 3D Acoustics ray tracing still treats open apertures as α = 1, \
             and coupled cavities can shift standing-wave frequencies; measure with the opening as you listen.",
        )
        .with_topic(LabTopic::DoorsGlassDrapes)
        .with_spotlight(spotlight)
    } else {
        let headline = if has_opening {
            "An open door or wall opening lets sound out into the next room: shorter echo, a little less bass ringing."
        } else {
            "An open door lets sound out into the next room: shorter echo, a little less bass ringing."
        };
        let mut tip = Tip::new(
            TipKind::Info,
            headline,
            "The opening currently assumes free space (α = 1). Pick a coupled space (hallway, room, stairwell, or open plan) \
             in Properties to model sound returning from the adjacent volume.",
        )
        .with_topic(LabTopic::DoorsGlassDrapes)
        .with_spotlight(spotlight);
        if let Some(&first_k) = active_objects.first() {
            tip = tip.with_action(TipAction::SelectObject {
                object: first_k,
                open_props: true,
                label: "Set space".into(),
            });
        }
        tip
    }
}

pub(super) fn tip_bass_curve_and_consistency(
    layout: &Layout,
    room: RoomDims,
    scores: &Scores,
    curve: &[(f64, f64)],
    target_curve: &[(f64, f64)],
    items: &mut Vec<(f64, Tip)>,
) {
    let Some((lo_hz, hi_hz)) = scores.bass_band else {
        return;
    };
    let in_band: Vec<(f64, f64)> = curve
        .iter()
        .zip(target_curve)
        .filter(|(&(f, _), _)| (lo_hz..=hi_hz).contains(&f))
        .map(|(&(f, db), &(_, t_db))| (f, db - t_db))
        .collect();
    let dip_thr = if layout.eq == EqPlan::Full { -12.0 } else { -9.0 };
    if let Some(&(dip_f, dip_db)) = in_band.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
        if dip_db < dip_thr {
            let prio = if dip_db < dip_thr - 4.0 { 84.0 } else { 66.0 };
            let action = if dip_f <= 200.0 {
                TipAction::ShowStandingWave { freq_hz: dip_f }
            } else if let Some(si) = layout.speakers.iter().position(|s| !s.disabled) {
                TipAction::ShowSpeakerMap { speaker: si }
            } else {
                TipAction::ShowBestSeatMap
            };
            items.push((
                prio,
                Tip::new(
                    TipKind::Warn,
                    format!(
                        "{:.0} dB below target around {dip_f:.0} Hz. Use the Best seat or Speaker spot map to \
                         move out of it.",
                        -dip_db
                    ),
                    "A cancellation is missing energy relative to your preference curve: room EQ cannot fill it, and \
                     boosting only wastes amplifier power. Moving the seat or the speaker is the fix.",
                )
                .with_topic(LabTopic::CutVsBoostEq)
                .with_spotlight(TipSpotlight {
                    seat: true,
                    freq_hz: (20.0..=250.0).contains(&dip_f).then_some(dip_f),
                    badge: format!("{dip_f:.0} Hz dip"),
                    ..Default::default()
                })
                .with_action(action),
            ));
        }
    }
    if layout.eq == EqPlan::None {
        if let Some(&(peak_f, peak_db)) = in_band.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            if peak_db > 8.0 {
                items.push((
                    58.0,
                    Tip::new(
                        TipKind::Info,
                        format!(
                            "+{peak_db:.0} dB above target around {peak_f:.0} Hz. Shift the seat, or cut it with room EQ."
                        ),
                        "A room resonance (mode) rising above your preference curve. Unlike a dip, a peak responds \
                         well to EQ cuts.",
                    )
                    .with_topic(LabTopic::CutVsBoostEq)
                    .with_spotlight(TipSpotlight {
                        seat: true,
                        freq_hz: (20.0..=250.0).contains(&peak_f).then_some(peak_f),
                        badge: format!("+{peak_db:.0} dB @ {peak_f:.0} Hz"),
                        ..Default::default()
                    })
                    .with_action(TipAction::OpenEq),
                ));
            }
        }
    }

    if let Some(c) = scores.consistency {
        if c < 50.0 {
            let n_subs = layout.speakers.iter().filter(|s| s.is_active_sub()).count();
            let (advice, detail) = if n_subs == 0 {
                (
                    "Move the seat off the walls, or add a subwoofer.",
                    "A dedicated subwoofer lets you place the bass independently of the main speakers, \
                     and a second at the opposite wall midpoint evens out the seats further (Welti & Devantier, JAES 2006).",
                )
            } else if n_subs == 1 {
                (
                    "Move the seat off the walls, or add a second subwoofer.",
                    "Two subwoofers at the midpoints of opposite walls even out the seats almost as well as four, \
                     one per wall midpoint (Welti & Devantier, JAES 2006).",
                )
            } else {
                (
                    "Put the subwoofers at the midpoints of opposite walls.",
                    "Front and back, or left and right; with four, one at the middle of each wall. These layouts \
                     even out the seats best (Welti & Devantier, JAES 2006).",
                )
            };
            let mut spot = TipSpotlight { seat: true, ..Default::default() };
            let mut tip =
                Tip::new(TipKind::Info, format!("Bass varies across the seats ({c:.0}/100). {advice}"), detail)
                    .with_topic(LabTopic::TwoSubsVsOne);
            if n_subs < 2 {
                let lbl = if n_subs == 1 { "+ Add 2nd sub" } else { "+ Add sub" };
                tip = tip.with_action(TipAction::AddSpeaker { is_sub: true, label: lbl.into() });
            } else if let Some(moves) = tip_fixes::dual_sub_midpoints_target(layout, room) {
                for &(idx, tx, ty) in &moves {
                    spot.speakers.push(idx);
                    let p = layout.speakers[idx].pos;
                    spot.segments.push(TipSegment::arrow(p.x, p.y, tx, ty));
                }
                tip = tip.with_action(TipAction::MoveSpeakers { moves, label: "Wall midpoints".into() });
            }
            items.push((55.0, tip.with_spotlight(spot)));
        } else if c >= 80.0 {
            items.push((
                30.0,
                Tip::new(TipKind::Good, "Bass is consistent across the seats.", "").with_topic(LabTopic::TwoSubsVsOne),
            ));
        }
    }
}

pub(super) fn tip_sub_clearance(layout: &Layout, room: RoomDims, items: &mut Vec<(f64, Tip)>) {
    let axis = snap8(listener_facing(layout.seat, &layout.speakers));
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    let mut worst: Option<(usize, Wall, f64, f64)> = None;
    for (idx, sp) in layout.speakers.iter().enumerate() {
        if !sp.is_active_sub() {
            continue;
        }
        let g_free = sub_driver_free_gap_m(sp.depth());
        let (wall, gap) = sub_driver_wall_gap_in(room, &walls, axis, sp);
        if gap < g_free && worst.is_none_or(|(_, _, bg, _)| gap < bg) {
            worst = Some((idx, wall, gap, g_free));
        }
    }
    if let Some((sp_idx, wall, gap, g_free)) = worst {
        let prio = if gap < 0.04 { 91.0 } else { 77.0 };
        let sev = if gap < 0.04 { " (severely restricted)" } else { "" };
        let mut spot = TipSpotlight { speakers: vec![sp_idx], ..Default::default() };
        let mut tip = Tip::new(
            TipKind::Warn,
            format!(
                "Subwoofer driver faces the {} only {} away{sev}. Rotate it or leave at least {} clearance.",
                wall_name(wall),
                short(gap),
                short(g_free),
            ),
            "Firing a driver almost flush into a rigid wall traps air in a narrow slit, choking excursion, rolling \
             off upper bass around the crossover, and shifting phase. Rotate the subwoofer or pull it out.",
        )
        .with_topic(LabTopic::PortWallGap);
        if let Some(action) = tip_fixes::sub_clearance_fix(layout, room, &walls, axis, sp_idx, wall, gap, g_free) {
            if let TipAction::FixSubClearance { pos: Some((tx, ty)), .. } = &action {
                let p = layout.speakers[sp_idx].pos;
                spot.point = Some((*tx, *ty));
                spot.segments.push(TipSegment::arrow(p.x, p.y, *tx, *ty));
            }
            tip = tip.with_action(action);
        }
        items.push((prio, tip.with_spotlight(spot)));
    }
}
