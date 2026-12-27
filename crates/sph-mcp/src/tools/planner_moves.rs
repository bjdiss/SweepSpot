//! Natural-language-friendly Room Planner moves (`move_speaker`, `move_seat`) with unit parsing,
//! wall/center/seat relative directions, and geometric distance/delay expectations for acoustic
//! confirmation.

use crate::safety::round_f64;
use crate::state::{PendingSpeakerMove, ServerState};
use crate::tools::helpers::{opt_bool, opt_length_m, opt_str, parse_length_m_value, parse_role};
use serde_json::{json, Map, Value};
use sph_core::channels::Role;
use sph_core::layout_file::sanitize_layout;
use sph_core::planner::{analyze, Layout};
use sph_core::room::Point3;
use sph_core::SPEED_OF_SOUND;

pub struct AppliedSpeakerMove {
    pub speaker_index: usize,
    pub role: Role,
    pub old_pos: Point3,
    pub new_pos: Point3,
    pub old_distance_m: f64,
    pub new_distance_m: f64,
    pub expected_distance_delta_m: f64,
    pub expected_delay_delta_ms: f64,
    pub mirrored_partner: Option<usize>,
    pub description: String,
    pub wall_distances_before: Value,
    pub wall_distances_after: Value,
}

impl AppliedSpeakerMove {
    pub fn to_pending(&self, seat: Point3) -> PendingSpeakerMove {
        PendingSpeakerMove {
            speaker_index: self.speaker_index,
            role: self.role,
            old_pos: self.old_pos,
            new_pos: self.new_pos,
            seat,
            old_distance_m: self.old_distance_m,
            new_distance_m: self.new_distance_m,
            expected_distance_delta_m: self.expected_distance_delta_m,
            description: self.description.clone(),
        }
    }
}

pub fn wall_distances_json(layout: &Layout, p: Point3) -> Value {
    json!({
        "from_left_wall_m": round_f64(p.x, 3),
        "from_right_wall_m": round_f64((layout.room.width - p.x).max(0.0), 3),
        "from_front_wall_m": round_f64(p.y, 3),
        "from_back_wall_m": round_f64((layout.room.length - p.y).max(0.0), 3),
        "height_z_m": round_f64(p.z, 3),
    })
}

fn resolve_speaker_index(layout: &Layout, obj: &Map<String, Value>) -> Result<usize, String> {
    if let Some(i) = obj.get("speaker_index").or_else(|| obj.get("index")).and_then(Value::as_u64) {
        let idx = i as usize;
        if idx >= layout.speakers.len() {
            return Err(format!("speaker index {idx} out of range (0..{})", layout.speakers.len()));
        }
        return Ok(idx);
    }
    if let Some(role_raw) = obj.get("role").or_else(|| obj.get("speaker")).and_then(Value::as_str) {
        let trimmed = role_raw.trim().to_ascii_lowercase();
        let (base_role, ordinal) =
            if let Some(n) = trimmed.strip_prefix("sub").and_then(|r| r.trim().parse::<usize>().ok()) {
                (Role::Sub, n.saturating_sub(1))
            } else {
                (parse_role(role_raw)?, 0)
            };
        let mut matches = layout.speakers.iter().enumerate().filter(|(_, s)| s.role == base_role);
        return matches
            .nth(ordinal)
            .map(|(i, _)| i)
            .ok_or_else(|| format!("no speaker matching '{role_raw}' in active room layout"));
    }
    if layout.speakers.is_empty() {
        return Err("active room layout has no speakers".into());
    }
    Ok(0)
}

fn opt_map_len(obj: &Map<String, Value>, keys: &[&str]) -> Result<Option<f64>, String> {
    for &k in keys {
        if let Some(v) = obj.get(k) {
            if !v.is_null() {
                return parse_length_m_value(v).map(Some).map_err(|e| format!("invalid '{k}': {e}"));
            }
        }
    }
    Ok(None)
}

/// Apply absolute wall/coordinate placements and/or natural relative shifts (`away_from_front_wall`,
/// `away_from_side_wall`, `away_from_nearest_wall`, `toward_room_center`, `toward_seat`, `dx`/`dy`/`dz`)
/// to a speaker in `layout`.
pub fn apply_speaker_move_spec(layout: &mut Layout, obj: &Map<String, Value>) -> Result<AppliedSpeakerMove, String> {
    let idx = resolve_speaker_index(layout, obj)?;
    let room = layout.room;
    let seat = layout.seat;
    let role = layout.speakers[idx].role;
    let old_pos = layout.speakers[idx].pos;
    let before_walls = wall_distances_json(layout, old_pos);

    let mut pos = old_pos;
    let mut notes: Vec<String> = Vec::new();

    // Absolute coordinates & wall distances.
    if let Some(x) = opt_map_len(obj, &["x", "x_m", "from_left_wall", "from_left_wall_m"])? {
        pos.x = x;
        notes.push(format!("{:.0} cm from left wall", x * 100.0));
    } else if let Some(r) = opt_map_len(obj, &["from_right_wall", "from_right_wall_m"])? {
        pos.x = room.width - r;
        notes.push(format!("{:.0} cm from right wall", r * 100.0));
    }
    if let Some(y) = opt_map_len(obj, &["y", "y_m", "from_front_wall", "from_front_wall_m"])? {
        pos.y = y;
        notes.push(format!("{:.0} cm from front wall", y * 100.0));
    } else if let Some(b) = opt_map_len(obj, &["from_back_wall", "from_back_wall_m"])? {
        pos.y = room.length - b;
        notes.push(format!("{:.0} cm from back wall", b * 100.0));
    }
    if let Some(z) = opt_map_len(obj, &["z", "z_m", "height_z", "height_z_m"])? {
        pos.z = z;
    }

    // Relative axis shifts.
    if let Some(dx) = opt_map_len(obj, &["dx", "dx_m"])? {
        pos.x += dx;
        notes.push(format!("dx {:+.0} cm", dx * 100.0));
    }
    if let Some(dy) = opt_map_len(obj, &["dy", "dy_m"])? {
        pos.y += dy;
        notes.push(format!("dy {:+.0} cm", dy * 100.0));
    }
    if let Some(dz) = opt_map_len(obj, &["dz", "dz_m"])? {
        pos.z += dz;
    }

    // Natural wall-relative shifts.
    if let Some(d) = opt_map_len(obj, &["away_from_front_wall", "away_from_front_wall_m"])? {
        pos.y += d;
        notes.push(format!("{:.0} cm farther from front wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["toward_front_wall", "toward_front_wall_m"])? {
        pos.y -= d;
        notes.push(format!("{:.0} cm closer to front wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["away_from_back_wall", "away_from_back_wall_m"])? {
        pos.y -= d;
        notes.push(format!("{:.0} cm farther from back wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["toward_back_wall", "toward_back_wall_m"])? {
        pos.y += d;
        notes.push(format!("{:.0} cm closer to back wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["away_from_left_wall", "away_from_left_wall_m"])? {
        pos.x += d;
        notes.push(format!("{:.0} cm farther from left wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["toward_left_wall", "toward_left_wall_m"])? {
        pos.x -= d;
        notes.push(format!("{:.0} cm closer to left wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["away_from_right_wall", "away_from_right_wall_m"])? {
        pos.x -= d;
        notes.push(format!("{:.0} cm farther from right wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["toward_right_wall", "toward_right_wall_m"])? {
        pos.x += d;
        notes.push(format!("{:.0} cm closer to right wall", d * 100.0));
    }

    // Side-wall / center-line horizontal shifts.
    let center_x = room.width * 0.5;
    let inward_x_sign = if (pos.x - center_x).abs() > 1e-3 {
        if pos.x < center_x {
            1.0
        } else {
            -1.0
        }
    } else if role == Role::Right || role == Role::SurroundRight || role == Role::RearRight {
        -1.0
    } else {
        1.0
    };
    if let Some(d) = opt_map_len(obj, &["away_from_side_wall", "toward_center_x", "toward_middle_x"])? {
        pos.x += inward_x_sign * d;
        notes.push(format!("{:.0} cm inward from side wall", d * 100.0));
    }
    if let Some(d) = opt_map_len(obj, &["toward_side_wall"])? {
        pos.x -= inward_x_sign * d;
        notes.push(format!("{:.0} cm toward side wall", d * 100.0));
    }

    // Nearest wall inward shift ("20cm farther from the wall").
    if let Some(d) = opt_map_len(obj, &["away_from_nearest_wall", "away_from_wall"])? {
        let dists = [
            (pos.x, 1.0, 0.0, "left wall"),
            ((room.width - pos.x).max(0.0), -1.0, 0.0, "right wall"),
            (pos.y, 0.0, 1.0, "front wall"),
            ((room.length - pos.y).max(0.0), 0.0, -1.0, "back wall"),
        ];
        let (_, ux, uy, wname) = dists.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        pos.x += ux * d;
        pos.y += uy * d;
        notes.push(format!("{:.0} cm farther from nearest wall ({wname})", d * 100.0));
    }

    // Vector shift toward/away from room center ("towards middle of room").
    if let Some(d) = opt_map_len(obj, &["toward_room_center", "toward_middle", "toward_center"])? {
        let vx = center_x - pos.x;
        let vy = room.length * 0.5 - pos.y;
        let len = vx.hypot(vy);
        if len > 1e-4 {
            pos.x += (vx / len) * d;
            pos.y += (vy / len) * d;
            notes.push(format!("{:.0} cm toward room center", d * 100.0));
        }
    }
    if let Some(d) = opt_map_len(obj, &["away_from_room_center"])? {
        let vx = pos.x - center_x;
        let vy = pos.y - room.length * 0.5;
        let len = vx.hypot(vy);
        if len > 1e-4 {
            pos.x += (vx / len) * d;
            pos.y += (vy / len) * d;
            notes.push(format!("{:.0} cm away from room center", d * 100.0));
        }
    }

    // Vector shift toward/away from listening seat (mic).
    if let Some(d) = opt_map_len(obj, &["toward_seat", "closer_to_mic", "closer_to_seat"])? {
        let vx = seat.x - pos.x;
        let vy = seat.y - pos.y;
        let len = vx.hypot(vy);
        if len > 1e-4 {
            pos.x += (vx / len) * d;
            pos.y += (vy / len) * d;
            notes.push(format!("{:.0} cm toward listening seat", d * 100.0));
        }
    }
    if let Some(d) = opt_map_len(obj, &["away_from_seat", "farther_from_mic", "farther_from_seat"])? {
        let vx = pos.x - seat.x;
        let vy = pos.y - seat.y;
        let len = vx.hypot(vy);
        if len > 1e-4 {
            pos.x += (vx / len) * d;
            pos.y += (vy / len) * d;
            notes.push(format!("{:.0} cm away from listening seat", d * 100.0));
        }
    }

    layout.speakers[idx].pos = pos;

    let mut mirrored_partner = None;
    if obj.get("mirror_partner").and_then(Value::as_bool).unwrap_or(false) {
        if let Some(partner_role) = mirror_role(role) {
            if let Some(p_idx) = layout.speakers.iter().position(|s| s.role == partner_role) {
                layout.speakers[p_idx].pos = Point3::new(room.width - pos.x, pos.y, pos.z);
                mirrored_partner = Some(p_idx);
            }
        }
    }

    sanitize_layout(layout);
    let new_pos = layout.speakers[idx].pos;
    let after_walls = wall_distances_json(layout, new_pos);
    let old_distance_m = old_pos.dist(&seat);
    let new_distance_m = new_pos.dist(&seat);
    let expected_distance_delta_m = new_distance_m - old_distance_m;
    let expected_delay_delta_ms = expected_distance_delta_m / SPEED_OF_SOUND * 1_000.0;
    let description = if notes.is_empty() {
        format!("Moved {} speaker", role.name())
    } else {
        format!("Moved {} speaker: {}", role.name(), notes.join(", "))
    };

    Ok(AppliedSpeakerMove {
        speaker_index: idx,
        role,
        old_pos,
        new_pos,
        old_distance_m,
        new_distance_m,
        expected_distance_delta_m,
        expected_delay_delta_ms,
        mirrored_partner,
        description,
        wall_distances_before: before_walls,
        wall_distances_after: after_walls,
    })
}

fn mirror_role(role: Role) -> Option<Role> {
    match role {
        Role::Left => Some(Role::Right),
        Role::Right => Some(Role::Left),
        Role::SurroundLeft => Some(Role::SurroundRight),
        Role::SurroundRight => Some(Role::SurroundLeft),
        Role::RearLeft => Some(Role::RearRight),
        Role::RearRight => Some(Role::RearLeft),
        _ => None,
    }
}

pub fn move_speaker(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let obj = args.as_object().ok_or("move_speaker requires an object")?;
    let before_an = analyze(&state.layout);
    let applied = apply_speaker_move_spec(&mut state.layout, obj)?;
    let after_an = analyze(&state.layout);
    let seat = state.layout.seat;
    state.pending_move = Some(applied.to_pending(seat));

    let shift_m = applied.new_pos.dist(&applied.old_pos);
    let dir_label = if applied.expected_distance_delta_m <= -0.015 {
        "closer_to_mic"
    } else if applied.expected_distance_delta_m >= 0.015 {
        "farther_from_mic"
    } else {
        "lateral_minimal_distance_change"
    };

    Ok(json!({
        "speaker_index": applied.speaker_index,
        "role": applied.role.name(),
        "mirrored_partner_index": applied.mirrored_partner,
        "description": applied.description,
        "old_pos_m": [round_f64(applied.old_pos.x, 3), round_f64(applied.old_pos.y, 3), round_f64(applied.old_pos.z, 3)],
        "new_pos_m": [round_f64(applied.new_pos.x, 3), round_f64(applied.new_pos.y, 3), round_f64(applied.new_pos.z, 3)],
        "actual_shift_m": round_f64(shift_m, 3),
        "actual_shift_cm": round_f64(shift_m * 100.0, 1),
        "wall_distances_before": applied.wall_distances_before,
        "wall_distances_after": applied.wall_distances_after,
        "acoustic_expectation": {
            "distance_to_seat_before_m": round_f64(applied.old_distance_m, 3),
            "distance_to_seat_after_m": round_f64(applied.new_distance_m, 3),
            "expected_distance_delta_m": round_f64(applied.expected_distance_delta_m, 3),
            "expected_distance_delta_cm": round_f64(applied.expected_distance_delta_m * 100.0, 1),
            "expected_delay_delta_ms": round_f64(applied.expected_delay_delta_ms, 2),
            "direction": dir_label,
            "confirm_hint": format!(
                "Run run_measurement (mode='single_anchored' with an unmoved anchor speaker, or a full sweep) to verify this {:+.1} cm ({:+.2} ms) radial distance/delay change acoustically.",
                applied.expected_distance_delta_m * 100.0,
                applied.expected_delay_delta_ms
            ),
        },
        "predicted_impact": {
            "overall_before": round_f64(before_an.scores.overall, 1),
            "overall_after": round_f64(after_an.scores.overall, 1),
            "overall_delta": round_f64(after_an.scores.overall - before_an.scores.overall, 1),
            "bass_rough_before_db": round_f64(before_an.scores.rough_db, 2),
            "bass_rough_after_db": round_f64(after_an.scores.rough_db, 2),
        },
    }))
}

pub fn move_seat(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let before_an = analyze(&state.layout);
    let room = state.layout.room;
    let old_seat = state.layout.seat;
    let mut seat = old_seat;

    if let Some(x) = opt_length_m(args, &["x", "x_m", "from_left_wall", "from_left_wall_m"], None)? {
        seat.x = x;
    } else if let Some(r) = opt_length_m(args, &["from_right_wall", "from_right_wall_m"], None)? {
        seat.x = room.width - r;
    }
    if let Some(y) = opt_length_m(args, &["y", "y_m", "from_front_wall", "from_front_wall_m"], None)? {
        seat.y = y;
    } else if let Some(b) = opt_length_m(args, &["from_back_wall", "from_back_wall_m"], None)? {
        seat.y = room.length - b;
    }
    if let Some(z) = opt_length_m(args, &["z", "z_m", "ear_height", "ear_height_m"], None)? {
        seat.z = z;
    }
    if let Some(dx) = opt_length_m(args, &["dx", "dx_m"], None)? {
        seat.x += dx;
    }
    if let Some(dy) = opt_length_m(args, &["dy", "dy_m"], None)? {
        seat.y += dy;
    }
    if let Some(d) = opt_length_m(args, &["away_from_back_wall", "forward", "toward_front_wall"], None)? {
        seat.y -= d;
    }
    if let Some(d) = opt_length_m(args, &["toward_back_wall", "backward", "away_from_front_wall"], None)? {
        seat.y += d;
    }
    if opt_bool(args, "center_x", false) || opt_str(args, "align").is_some_and(|s| s.eq_ignore_ascii_case("center")) {
        seat.x = room.width * 0.5;
    }

    state.layout.seat = seat;
    sanitize_layout(&mut state.layout);
    let new_seat = state.layout.seat;
    let after_an = analyze(&state.layout);
    let shift_m = new_seat.dist(&old_seat);

    Ok(json!({
        "old_seat_m": [round_f64(old_seat.x, 3), round_f64(old_seat.y, 3), round_f64(old_seat.z, 3)],
        "new_seat_m": [round_f64(new_seat.x, 3), round_f64(new_seat.y, 3), round_f64(new_seat.z, 3)],
        "actual_shift_cm": round_f64(shift_m * 100.0, 1),
        "wall_distances_after": wall_distances_json(&state.layout, new_seat),
        "predicted_impact": {
            "overall_before": round_f64(before_an.scores.overall, 1),
            "overall_after": round_f64(after_an.scores.overall, 1),
            "overall_delta": round_f64(after_an.scores.overall - before_an.scores.overall, 1),
            "bass_rough_before_db": round_f64(before_an.scores.rough_db, 2),
            "bass_rough_after_db": round_f64(after_an.scores.rough_db, 2),
        },
    }))
}

/// Optional explicit index lookup helper reused by move verification.
pub fn find_speaker_index_for_channel(layout: &Layout, roles: &[Role], channel: usize) -> Option<usize> {
    let role = *roles.get(channel)?;
    let ordinal = roles.iter().take(channel).filter(|&&r| r == role).count();
    layout.speakers.iter().enumerate().filter(|(_, s)| s.role == role).nth(ordinal).map(|(i, _)| i)
}
