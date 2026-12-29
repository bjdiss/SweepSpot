//! Plain-language acoustic diagnosis tips generated from a planner analysis.

use super::*;
use crate::room::RoomDims;
use crate::units::{len, short};

fn tip_occlusions(layout: &Layout, occluded: &[OccludedSpeaker], items: &mut Vec<(f64, Tip)>) {
    let wall_blocked: Vec<&OccludedSpeaker> = occluded.iter().filter(|o| o.by_object.is_none()).collect();
    if !wall_blocked.is_empty() {
        let names: Vec<String> = wall_blocked.iter().map(|o| speaker_phrase(layout, o.speaker)).collect();
        let (subj, verb, pron) = match names.as_slice() {
            [a] => (a.clone(), "is", "it"),
            [a, b] => (format!("{a} and {b}"), "are", "them"),
            _ => (names.join(", "), "are", "them"),
        };
        let speakers: Vec<usize> = wall_blocked.iter().map(|o| o.speaker).collect();
        let segments: Vec<TipSegment> = speakers
            .iter()
            .filter_map(|&si| layout.speakers.get(si))
            .map(|sp| TipSegment::line(sp.pos.x, sp.pos.y, layout.seat.x, layout.seat.y))
            .collect();
        let mut tip = Tip::new(
            TipKind::Warn,
            format!("{subj} {verb} blocked by a wall. Move {pron} or the seat into line of sight."),
            "There is no direct path from the speaker to your ears — the room wall sits in between. Midrange \
             and treble only arrive by diffracting around the corner and bouncing off walls, which collapses \
             the stereo image and dulls the sound.",
        )
        .with_topic(LabTopic::BassVsObjects)
        .with_spotlight(TipSpotlight {
            seat: true,
            speakers: speakers.clone(),
            segments,
            ..Default::default()
        });
        if let Some(&first) = speakers.first() {
            tip = tip.with_action(TipAction::ShowSpeakerMap { speaker: first });
        }
        items.push((98.0, tip));
    }
    for occ in occluded.iter().filter(|o| o.by_object.is_some()) {
        let Some(k) = occ.by_object else { continue };
        let obj = layout.object_custom_name(k).map(str::to_string).unwrap_or_else(|| {
            layout.objects.get(k).map_or_else(|| "furniture".to_string(), |o| o.display_name().to_lowercase())
        });
        let sp = speaker_phrase(layout, occ.speaker);
        let hung = layout.objects.get(k).is_some_and(|o| o.is_overhead());
        let (fix, is_there) = if layout.objects.get(k).is_some_and(|o| o.is_ceiling_panel()) {
            ("Move it out of the line or hang it closer to the ceiling (a smaller air gap)", "hangs")
        } else if hung {
            ("Move it out of the line or reduce its drop from the ceiling", "hangs")
        } else {
            ("Move it out of the line or lower it", "stands")
        };
        let segments = layout
            .speakers
            .get(occ.speaker)
            .map(|s| vec![TipSegment::line(s.pos.x, s.pos.y, layout.seat.x, layout.seat.y)])
            .unwrap_or_default();
        items.push((
            95.0,
            Tip::new(
                TipKind::Warn,
                format!("The {obj} blocks {sp} (~{:.0} dB loss). {fix}.", occ.loss_db),
                format!(
                    "It {is_there} directly between the speaker and your ears. Bass bends around it, but midrange \
                     and treble are shadowed, dulling the sound and collapsing the stereo image."
                ),
            )
            .with_topic(LabTopic::BassVsObjects)
            .with_spotlight(TipSpotlight {
                seat: true,
                speakers: vec![occ.speaker],
                objects: vec![k],
                segments,
                ..Default::default()
            })
            .with_action(TipAction::SelectObject {
                object: k,
                open_props: true,
                label: format!("Select {}", layout.object_display_name(k)),
            }),
        ));
    }
}

fn tip_seat_position(layout: &Layout, room: RoomDims, scores: &Scores, items: &mut Vec<(f64, Tip)>) {
    let seat = layout.seat;
    let facing = listener_facing(seat, &layout.speakers);
    let axis = snap8(facing);

    let (back_wall, _, back_gap) = ray_to_wall(room, seat, (-axis.0, -axis.1));
    if back_gap < 0.8 {
        let prio = if back_gap < 0.45 { 96.0 } else { 80.0 };
        let notch_hz = SPEED_OF_SOUND / (4.0 * back_gap.max(0.05));
        let notch = if notch_hz <= 400.0 {
            format!(" Its reflection also cancels around {notch_hz:.0} Hz at your ears (quarter-wave notch).")
        } else {
            String::new()
        };
        let target = tip_fixes::seat_off_back_wall_target(layout, room, axis, back_gap);
        let mut spot = TipSpotlight {
            seat: true,
            freq_hz: (20.0..=250.0).contains(&notch_hz).then_some(notch_hz),
            badge: if target.is_some() { "Move seat here".into() } else { String::new() },
            ..Default::default()
        };
        let mut tip = Tip::new(
            TipKind::Warn,
            format!(
                "Seat {} from the {} behind it. Move it at least {} out.",
                len(back_gap),
                wall_name(back_wall),
                len(1.0)
            ),
            format!("Bass builds up near a wall: every room mode has a pressure maximum there.{notch}"),
        )
        .with_topic(LabTopic::BackWallSofaTrap);
        if let Some((tx, ty)) = target {
            spot.point = Some((tx, ty));
            spot.segments.push(TipSegment::arrow(seat.x, seat.y, tx, ty));
            tip = tip.with_action(TipAction::MoveSeat { x: tx, y: ty, label: "Move out".into() });
        }
        items.push((prio, tip.with_spotlight(spot)));
    }

    let axis_aligned = axis.0.abs() > 0.9 || axis.1.abs() > 0.9;
    if axis_aligned && scores.bass_band.is_some() && scores.bass < 75.0 {
        let (_, _, front_gap) = ray_to_wall(room, seat, axis);
        let span = front_gap + back_gap;
        let frac = front_gap / span.max(1e-6);
        if (frac - 0.5).abs() <= 0.05 {
            let dim = if axis.1.abs() > 0.9 { "length" } else { "width" };
            let target = tip_fixes::seat_off_midpoint_target(layout, room, axis, front_gap, back_gap);
            let mut spot = TipSpotlight { seat: true, ..Default::default() };
            let mut tip = Tip::new(
                TipKind::Warn,
                format!(
                    "Seat in the middle of the room's {dim} ({:.0} %). Move it about 10 % forward or back.",
                    frac * 100.0
                ),
                "Odd-order axial modes (1st, 3rd, …) have a pressure null halfway between the front and back \
                 walls, so those frequencies go missing at the seat. About 38 % from either wall avoids the \
                 deepest nulls.",
            )
            .with_topic(LabTopic::StandingWaves);
            if let Some((tx, ty)) = target {
                spot.point = Some((tx, ty));
                spot.badge = "38% spot".into();
                spot.segments.push(TipSegment::arrow(seat.x, seat.y, tx, ty));
                tip = tip.with_action(TipAction::MoveSeat { x: tx, y: ty, label: "Move to 38%".into() });
            }
            items.push((90.0, tip.with_spotlight(spot)));
        }
    }
}

fn tip_stereo_geometry(
    layout: &Layout,
    room: RoomDims,
    stereo_angle_deg: Option<f64>,
    distance_diff_m: Option<f64>,
    occluded: &[OccludedSpeaker],
    items: &mut Vec<(f64, Tip)>,
) {
    let Some((li, ri)) = find_lr(&layout.speakers) else {
        return;
    };
    let seat = layout.seat;
    let lpos = layout.speakers[li].pos;
    let rpos = layout.speakers[ri].pos;
    let diff_m = distance_diff_m.unwrap_or(0.0);
    let diff_cm = diff_m * 100.0;
    let ((left_wall, left_gap), (right_wall, right_gap)) = side_gaps(room, seat, lpos, rpos);
    let wall_diff_m = (left_gap - right_gap).abs();
    let angle = stereo_angle_deg.unwrap_or(0.0);
    let swapped = lr_swapped(seat, lpos, rpos);

    if swapped {
        items.push((
            86.0,
            Tip::new(
                TipKind::Warn,
                "Left is on your right. Swap the left and right speaker cables.",
                "Facing the speakers from this seat, the channels are mirrored. Swap the cables, or turn the \
                 seat around.",
            )
            .with_topic(LabTopic::StereoArrivalRace)
            .with_spotlight(TipSpotlight {
                speakers: vec![li, ri],
                segments: vec![TipSegment::line(lpos.x, lpos.y, rpos.x, rpos.y)],
                ..Default::default()
            })
            .with_action(TipAction::SwapLeftRight),
        ));
    }

    if diff_cm > 5.0 {
        let prio = if diff_cm > 15.0 { 88.0 } else { 76.0 };
        let target = tip_fixes::seat_center_lr_target(layout, room, li, ri);
        let mut spot = TipSpotlight {
            seat: true,
            speakers: vec![li, ri],
            segments: vec![
                TipSegment::line(lpos.x, lpos.y, seat.x, seat.y),
                TipSegment::line(rpos.x, rpos.y, seat.x, seat.y),
            ],
            ..Default::default()
        };
        let mut tip = Tip::new(
            TipKind::Warn,
            format!(
                "L and R distances differ by {} (L {}, R {}). Centre the seat or equalise them.",
                short(diff_cm / 100.0),
                len(lpos.dist(&seat)),
                len(rpos.dist(&seat))
            ),
            "1 cm of path difference is about 29 µs of arrival time; about 1 ms pulls the phantom image \
             fully to the nearer speaker. Within 1–2 cm keeps the centre locked.",
        )
        .with_topic(LabTopic::StereoArrivalRace);
        if let Some((tx, ty)) = target {
            spot.point = Some((tx, ty));
            spot.badge = "Centred".into();
            spot.segments.push(TipSegment::arrow(seat.x, seat.y, tx, ty));
            tip = tip.with_action(TipAction::MoveSeat { x: tx, y: ty, label: "Centre seat".into() });
        }
        items.push((prio, tip.with_spotlight(spot)));
    }

    if wall_diff_m > 0.15 {
        let moves = tip_fixes::match_side_wall_gaps_target(layout, room, li, ri);
        let mut spot = TipSpotlight { speakers: vec![li, ri], ..Default::default() };
        let mut tip = Tip::new(
            TipKind::Warn,
            format!("Side-wall gaps differ: {} vs {}. Match them.", len(left_gap), len(right_gap)),
            format!(
                "The speaker on your left is {} from the {}, the one on your right {} from the {}. Equal gaps \
                 give both the same boundary gain and side reflection, so tonal balance and imaging stay \
                 symmetric.",
                len(left_gap),
                wall_name(left_wall),
                len(right_gap),
                wall_name(right_wall)
            ),
        )
        .with_topic(LabTopic::AsymmetricWalls);
        if let Some(m) = moves {
            for &(idx, tx, ty) in &m {
                let p = layout.speakers[idx].pos;
                spot.segments.push(TipSegment::arrow(p.x, p.y, tx, ty));
            }
            tip = tip.with_action(TipAction::MoveSpeakers { moves: m, label: "Match gaps".into() });
        }
        items.push((70.0, tip.with_spotlight(spot)));
    }

    let angle_detail = "ITU-R BS.775 puts Left and Right at ±30° (60° in total). A narrower angle shrinks the \
                        stage; a wider one weakens the phantom centre.";
    if !(50.0..=70.0).contains(&angle) {
        let narrow = angle < 50.0;
        let prio = if (narrow && angle < 44.0) || (!narrow && angle > 78.0) { 74.0 } else { 60.0 };
        let kind = if (narrow && angle < 40.0) || (!narrow && angle > 82.0) { TipKind::Warn } else { TipKind::Info };
        let text = if narrow {
            format!("Stereo angle {angle:.0}°. Move the speakers apart (or the seat closer) toward 60°.")
        } else {
            format!("Stereo angle {angle:.0}°. Move the speakers closer together (or the seat back) toward 60°.")
        };
        let mut spot = TipSpotlight {
            seat: true,
            speakers: vec![li, ri],
            segments: vec![
                TipSegment::line(lpos.x, lpos.y, rpos.x, rpos.y),
                TipSegment::line(lpos.x, lpos.y, seat.x, seat.y),
                TipSegment::line(rpos.x, rpos.y, seat.x, seat.y),
            ],
            ..Default::default()
        };
        let mut tip = Tip::new(kind, text, angle_detail).with_topic(LabTopic::SweetSpot);
        if let Some((action, arrows)) = tip_fixes::stereo_angle_60_action(layout, room, li, ri, angle) {
            spot.segments.extend(arrows);
            tip = tip.with_action(action);
        }
        items.push((prio, tip.with_spotlight(spot)));
    }

    let lr_occluded = occluded.iter().any(|o| o.speaker == li || o.speaker == ri);
    if !swapped && !lr_occluded && (angle - 60.0).abs() <= 5.0 && diff_cm <= 2.0 && wall_diff_m <= 0.05 {
        let within = if diff_cm < 1.0 { 1.0 } else { diff_cm.ceil() };
        items.push((
            42.0,
            Tip::new(
                TipKind::Good,
                format!("Stereo triangle on target: {angle:.0}°, distances equal within {}.", short(within / 100.0)),
                "",
            )
            .with_topic(LabTopic::SweetSpot),
        ));
    }
}

fn tip_boundaries(layout: &Layout, room: RoomDims, eff_xo: f64, boundaries: &[Boundary], items: &mut Vec<(f64, Tip)>) {
    let Some((b_lo, b_hi)) = effective_boundary_band(layout, eff_xo) else {
        return;
    };
    if let Some(worst) = boundaries.iter().filter(|b| b.dip_db <= -4.0).min_by(|a, b| a.dip_db.total_cmp(&b.dip_db)) {
        let sp = &layout.speakers[worst.speaker];
        let pair = find_lr(&layout.speakers).filter(|&(li, ri)| {
            let (bl, br) = (boundaries.iter().find(|b| b.speaker == li), boundaries.iter().find(|b| b.speaker == ri));
            (worst.speaker == li || worst.speaker == ri)
                && bl.zip(br).is_some_and(|(bl, br)| {
                    (bl.side.1 - br.side.1).abs() <= 0.06
                        && (bl.end.1 - br.end.1).abs() <= 0.06
                        && (bl.floor_m - br.floor_m).abs() <= 0.06
                })
        });
        let (who, who_short) = if pair.is_some() {
            ("Left and right sit".to_string(), "Left and right".to_string())
        } else {
            (format!("{} sits", sp.role.name()), sp.role.name().to_string())
        };
        let woofer = if sp.is_tower() { "woofers" } else { "woofer" };
        let (gx, gy) = room.ceiling_gradient_at(sp.pos.x, sp.pos.y);
        let ceiling = gx * gx + gy * gy < 1e-4 && sp.bass_z() > room.ceiling_clearance(sp.bass_pos());
        let floor_word = if ceiling { "below the ceiling" } else { "above the floor" };
        let walls = if pair.is_some() && worst.side.0 != Wall::Front && worst.side.0 != Wall::Back {
            "the side walls".to_string()
        } else {
            format!("the {}", wall_name(worst.side.0))
        };
        let d = [worst.side.1, worst.end.1, worst.floor_m];
        let similar = (0..3).any(|i| (i + 1..3).any(|j| (d[i] / d[j].max(1e-3)).ln().abs() < 0.2));
        let why = if similar {
            "similar distances, so their reflections cancel together"
        } else {
            "their reflections cancel"
        };
        let lr_rear_is_x = speakers_rear_is_x(&layout.speakers, |i| layout.speakers[i].pos);
        let rear_is_x = rear_is_x_for_role(sp.role, lr_rear_is_x);
        let (rear_wall, fixed_dist) = if rear_is_x { (worst.side, worst.end.1) } else { (worst.end, worst.side.1) };
        let rear_depth = match rear_wall.0 {
            Wall::Left | Wall::Right => room.width,
            Wall::Front | Wall::Back => room.length,
        };
        let src = BoundarySource::from_speaker_facing(sp, layout.wall_construction, rear_is_x);
        let (near, far) = better_end_distances_for(fixed_dist, worst.floor_m, sp.depth(), rear_depth, b_lo, b_hi, src);
        let now = boundary_power_in_band_for(worst.side.1, worst.end.1, worst.floor_m, b_lo, b_hi, src).quality;
        let mut cand_dists: Vec<(f64, f64)> = [near, far]
            .into_iter()
            .flatten()
            .filter(|&(dist, q)| q > now + 0.1 && (dist - rear_wall.1).abs() > 0.08)
            .collect();
        cand_dists.sort_by(|a, b| b.1.total_cmp(&a.1));
        let best_dist = cand_dists.first().map(|&(d, _)| d);
        let mut options: Vec<String> = [near, far]
            .into_iter()
            .flatten()
            .filter(|&(dist, q)| q > now + 0.1 && (dist - rear_wall.1).abs() > 0.08)
            .map(|(dist, _)| len(dist))
            .collect();
        options.dedup();
        let fix = if options.is_empty() {
            "Change one wall or floor distance by a third.".to_string()
        } else {
            format!("Try {} from the {}.", options.join(" or "), wall_name(rear_wall.0))
        };
        let target_speakers: Vec<usize> = match pair {
            Some((li, ri)) => vec![li, ri],
            None => vec![worst.speaker],
        };
        let mut spot = TipSpotlight {
            speakers: target_speakers.clone(),
            freq_hz: (20.0..=250.0).contains(&worst.dip_hz).then_some(worst.dip_hz),
            badge: format!("{:.0} Hz dip", worst.dip_hz),
            ..Default::default()
        };
        let mut tip = Tip::new(
            if worst.dip_db <= -6.0 { TipKind::Warn } else { TipKind::Info },
            format!("{who_short}: {:.0} dB boundary dip at {:.0} Hz. {fix}", -worst.dip_db, worst.dip_hz),
            format!(
                "{who} {} from the {}, {} from {walls}, {woofer} {} {floor_word}: {why}. The floor and the two \
                 nearest walls reflect the woofer's output back at it (Allison effect); distances that differ \
                 spread the dip out. Baffle step ≈ {:.0} Hz.",
                len(worst.end.1),
                wall_name(worst.end.0),
                len(worst.side.1),
                len(worst.floor_m),
                worst.baffle_step_hz,
            ),
        )
        .with_topic(LabTopic::GhostSpeakers);
        if let Some(bd) = best_dist {
            if let Some(moves) =
                tip_fixes::boundary_end_move_target(layout, room, &target_speakers, rear_wall.0, rear_wall.1, bd)
            {
                for &(idx, tx, ty) in &moves {
                    let p = layout.speakers[idx].pos;
                    spot.segments.push(TipSegment::arrow(p.x, p.y, tx, ty));
                }
                tip = tip.with_action(TipAction::MoveSpeakers { moves, label: format!("Move to {}", len(bd)) });
            } else {
                tip = tip.with_action(TipAction::ShowSpeakerMap { speaker: worst.speaker });
            }
        } else {
            tip = tip.with_action(TipAction::ShowSpeakerMap { speaker: worst.speaker });
        }
        items.push((if worst.dip_db <= -6.0 { 78.0 } else { 62.0 }, tip.with_spotlight(spot)));
    } else if !boundaries.is_empty() && boundaries.iter().all(|b| b.dip_db > -3.0) {
        items.push((
            32.0,
            Tip::new(
                TipKind::Good,
                format!("No deep boundary dip between {b_lo:.0} and {b_hi:.0} Hz."),
                "The main speakers' distances to the walls and the floor differ enough that their reflections don't \
                 cancel together (Allison effect).",
            )
            .with_topic(LabTopic::GhostSpeakers),
        ));
    }

    if let Some(worst) = boundaries
        .iter()
        .filter(|b| (80.0_f64.max(b_lo * 0.85)..=250.0_f64.min(b_hi * 1.15)).contains(&b.floor_hz))
        .min_by(|a, b| (a.floor_hz / 140.0).ln().abs().total_cmp(&(b.floor_hz / 140.0).ln().abs()))
    {
        let sp = &layout.speakers[worst.speaker];
        let woofers = if sp.is_tower() { "'s woofers" } else { "" };
        items.push((
            44.0,
            Tip::new(
                TipKind::Info,
                format!(
                    "The floor bounce from {}{woofers} cancels around {:.0} Hz at your ears.",
                    sp.role.name(),
                    worst.floor_hz
                ),
                "The floor reflection travels further than the direct sound and cancels it where the difference is \
                 half a wavelength. Lower woofers (a tower's) or sitting further back push the notch higher; a rug \
                 is too thin to absorb this low.",
            )
            .with_topic(LabTopic::FloorBounce)
            .with_spotlight(TipSpotlight {
                seat: true,
                speakers: vec![worst.speaker],
                freq_hz: (20.0..=250.0).contains(&worst.floor_hz).then_some(worst.floor_hz),
                badge: format!("{:.0} Hz bounce", worst.floor_hz),
                ..Default::default()
            })
            .with_action(TipAction::SelectSpeaker {
                speaker: worst.speaker,
                open_props: true,
                label: "Adjust height".into(),
            }),
        ));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_tips(
    layout: &Layout,
    room: RoomDims,
    eff_xo: f64,
    scores: &Scores,
    curve: &[(f64, f64)],
    target_curve: &[(f64, f64)],
    stereo_angle_deg: Option<f64>,
    distance_diff_m: Option<f64>,
    boundaries: &[Boundary],
    reflections: &[Reflection],
    floor_reflections: &[FloorReflection],
    ceiling_reflections: &[CeilingReflection],
    occluded: &[OccludedSpeaker],
) -> Vec<Tip> {
    if !layout.speakers.iter().any(|s| !s.disabled) {
        return vec![Tip::new(TipKind::Info, "Add a speaker to analyse the room.", "")
            .with_action(TipAction::AddSpeaker { is_sub: false, label: "+ Add speaker".into() })];
    }

    let mut items: Vec<(f64, Tip)> = Vec::new();
    tip_occlusions(layout, occluded, &mut items);
    super::tips_room::tip_sub_clearance(layout, room, &mut items);
    tip_seat_position(layout, room, scores, &mut items);
    tip_stereo_geometry(layout, room, stereo_angle_deg, distance_diff_m, occluded, &mut items);
    tip_boundaries(layout, room, eff_xo, boundaries, &mut items);
    super::tips_room::tip_bass_curve_and_consistency(layout, room, scores, curve, target_curve, &mut items);
    super::tips_room::tip_reflections_and_room(
        layout,
        room,
        scores,
        reflections,
        floor_reflections,
        ceiling_reflections,
        &mut items,
    );

    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    items.truncate(6);
    items.into_iter().map(|(_, t)| t).collect()
}

// ---------------------------------------------------------------------------
// Public API: analyze
