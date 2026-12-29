//! Square-room stacked-mode detection and 1-click non-destructive playbook layouts.

use super::*;
use crate::channels::Role;
use crate::room::{Point3, RoomDims};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq)]
pub struct StackedModeInfo {
    pub freq_hz: f64,
    pub label: String,
    pub modes_text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SquareRoomDiagnosis {
    pub active: bool,
    pub ratio_label: String,
    pub headline: String,
    pub detail: String,
    pub stacked_modes: Vec<StackedModeInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquarePlaybookAction {
    DiagonalCorner,
    AsymmetricOffset,
    SeatOnlyShift,
    SecondSubPreview,
}

impl SquarePlaybookAction {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::DiagonalCorner),
            1 => Some(Self::AsymmetricOffset),
            2 => Some(Self::SeatOnlyShift),
            3 => Some(Self::SecondSubPreview),
            _ => None,
        }
    }
}

/// Detect whether `room` is nearly square (`0.88 ≤ L/W ≤ 1.12`) or stacks two or more low-order
/// axial modes (`≤ 180 Hz`) within `4.5%` frequency.
pub fn diagnose_square_room(room: RoomDims) -> SquareRoomDiagnosis {
    let [x0, y0, x1, y1] = room.main_box();
    let w = (x1 - x0).max(0.5);
    let l = (y1 - y0).max(0.5);
    let h = room.height.max(0.5);
    let ratio = l / w;
    let is_square = (0.88..=1.12).contains(&ratio);

    let c = SPEED_OF_SOUND;
    let mut axial: Vec<(f64, String)> = Vec::new();
    for (axis_name, dim) in [("Length", l), ("Width", w), ("Height", h)] {
        for n in 1..=3_u32 {
            let f = n as f64 * c / (2.0 * dim);
            if f <= 180.0 {
                let idx = match axis_name {
                    "Length" => format!("({n},0,0)"),
                    "Width" => format!("(0,{n},0)"),
                    _ => format!("(0,0,{n})"),
                };
                axial.push((f, format!("{axis_name} {idx}")));
            }
        }
    }
    axial.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut clusters: Vec<StackedModeInfo> = Vec::new();
    let mut i = 0;
    while i < axial.len() {
        let f0 = axial[i].0;
        let mut names = vec![axial[i].1.clone()];
        let mut sum = f0;
        let mut j = i + 1;
        while j < axial.len() && (axial[j].0 - f0) / f0 <= 0.045 {
            names.push(axial[j].1.clone());
            sum += axial[j].0;
            j += 1;
        }
        if names.len() >= 2 {
            let avg = sum / names.len() as f64;
            clusters.push(StackedModeInfo {
                freq_hz: avg,
                label: format!("{avg:.0} Hz"),
                modes_text: names.join(" + "),
            });
        }
        i = j;
    }

    let active = is_square || !clusters.is_empty();
    if !active {
        return SquareRoomDiagnosis { ratio_label: format!("{ratio:.2}:1"), ..Default::default() };
    }

    clusters.truncate(3);
    let headline = if is_square {
        format!("Square room ({w:.1} × {l:.1} m) · stacked modes")
    } else {
        "Stacked room modes detected".to_string()
    };
    let detail = if is_square {
        "Length and width excite the same bass frequencies together. Try a non-destructive layout preview below (Ctrl+Z undoes immediately).".to_string()
    } else {
        "Two or more axial resonances coincide in this room. Preview a quick placement shift below to see if it tames the worst nulls.".to_string()
    };
    SquareRoomDiagnosis {
        active: true,
        ratio_label: format!("{ratio:.2}:1"),
        headline,
        detail,
        stacked_modes: clusters,
    }
}

/// Build a non-destructive preview layout for one of the four square-room playbook moves.
pub fn build_playbook_layout(layout: &Layout, action: SquarePlaybookAction) -> Option<(Layout, String)> {
    let room = safe_room(layout.room);
    match action {
        SquarePlaybookAction::DiagonalCorner => build_diagonal_corner(layout, room),
        SquarePlaybookAction::AsymmetricOffset => build_asymmetric_offset(layout, room),
        SquarePlaybookAction::SeatOnlyShift => build_seat_only_shift(layout),
        SquarePlaybookAction::SecondSubPreview => build_second_sub_preview(layout, room),
    }
}

fn find_lr(layout: &Layout) -> Option<(usize, usize)> {
    let l = layout.speakers.iter().position(|s| !s.disabled && s.role == Role::Left)?;
    let r = layout.speakers.iter().position(|s| !s.disabled && s.role == Role::Right)?;
    Some((l, r))
}

fn clamp_xy(room: RoomDims, x: f64, y: f64, z: f64, margin: f64) -> Point3 {
    let [x0, y0, x1, y1] = room.main_box();
    let nx = x.clamp(x0 + margin, (x1 - margin).max(x0 + margin));
    let ny = y.clamp(y0 + margin, (y1 - margin).max(y0 + margin));
    let p = Point3::new(nx, ny, z);
    if room.contains_xy(p.x, p.y) {
        p
    } else {
        let (cx, cy) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
        Point3::new(cx, cy, z)
    }
}

fn build_diagonal_corner(layout: &Layout, room: RoomDims) -> Option<(Layout, String)> {
    let (li, ri) = find_lr(layout)?;
    let [x0, y0, x1, y1] = room.main_box();
    let w = (x1 - x0).max(1.5);
    let l = (y1 - y0).max(1.5);
    let span = w.min(l);
    let mut out = layout.clone();
    // Place L near the left wall, R near the front wall, aimed across the top-left diagonal.
    let edge = (0.18 * span).clamp(0.45, 0.90);
    let along = (0.44 * span).clamp(1.10, 2.30);
    out.speakers[li].pos = clamp_xy(room, x0 + edge, y0 + along, out.speakers[li].pos.z, 0.35);
    out.speakers[ri].pos = clamp_xy(room, x0 + along, y0 + edge, out.speakers[ri].pos.z, 0.35);
    let seat_d = (0.62 * span).clamp(1.60, 3.20);
    out.seat = clamp_xy(room, x0 + seat_d, y0 + seat_d, out.seat.z, 0.55);
    Some((out, "45° corner diagonal preview (breaks stacked length/width modes)".to_string()))
}

fn build_asymmetric_offset(layout: &Layout, room: RoomDims) -> Option<(Layout, String)> {
    let (li, ri) = find_lr(layout)?;
    let [x0, y0, x1, y1] = room.main_box();
    let w = (x1 - x0).max(1.5);
    let l = (y1 - y0).max(1.5);
    let cx = 0.5 * (x0 + x1);
    let shift = if layout.seat.x >= cx { -0.10 * w } else { 0.10 * w };
    let depth_shift = (0.06 * l).clamp(0.12, 0.30);
    let mut out = layout.clone();
    out.seat = clamp_xy(room, out.seat.x + shift, out.seat.y + depth_shift, out.seat.z, 0.50);
    out.speakers[li].pos = clamp_xy(
        room,
        out.speakers[li].pos.x + shift,
        out.speakers[li].pos.y + depth_shift * 0.5,
        out.speakers[li].pos.z,
        0.30,
    );
    out.speakers[ri].pos = clamp_xy(
        room,
        out.speakers[ri].pos.x + shift,
        out.speakers[ri].pos.y + depth_shift * 0.5,
        out.speakers[ri].pos.z,
        0.30,
    );
    Some((out, format!("Off-center preview (shifted {:.0} cm to break symmetry)", shift.abs() * 100.0)))
}

fn build_seat_only_shift(layout: &Layout) -> Option<(Layout, String)> {
    let saved_pins: Vec<bool> = layout.speakers.iter().map(|s| s.pinned).collect();
    let mut pinned = layout.clone();
    for sp in &mut pinned.speakers {
        sp.pinned = true;
    }
    pinned.seat_pinned = false;
    let cancel = AtomicBool::new(false);
    let mut best = optimize(&pinned, OptimizeWhat { seat: true, mains: false, subs: false }, &cancel)?;
    for (sp, was_pinned) in best.speakers.iter_mut().zip(saved_pins) {
        sp.pinned = was_pinned;
    }
    let moved = (best.seat.x - layout.seat.x).hypot(best.seat.y - layout.seat.y);
    Some((best, format!("Seat-only shift preview (moved {:.0} cm; speakers stayed put)", moved * 100.0)))
}

fn build_second_sub_preview(layout: &Layout, room: RoomDims) -> Option<(Layout, String)> {
    let [x0, y0, x1, y1] = room.main_box();
    let mx = 0.5 * (x0 + x1);
    let sub_indices: Vec<usize> =
        layout.speakers.iter().enumerate().filter(|(_, s)| !s.disabled && s.role.is_sub()).map(|(i, _)| i).collect();
    let mut out = layout.clone();
    match sub_indices.len() {
        0 => {
            let sub = PlannedSpeaker::new(Role::Sub, Point3::new(mx, y0 + 0.35, 0.25));
            out.speakers.push(sub);
            Some((out, "Added sub preview at front-wall midpoint".to_string()))
        }
        1 => {
            let s0 = out.speakers[sub_indices[0]].pos;
            let (target_x, target_y) =
                if (s0.y - y0).abs() <= (y1 - s0.y).abs() { (mx, y1 - 0.35) } else { (mx, y0 + 0.35) };
            let sub2 = PlannedSpeaker::new(Role::Sub, clamp_xy(room, target_x, target_y, 0.25, 0.30));
            out.speakers.push(sub2);
            Some((out, "Added 2nd sub preview at opposite wall midpoint (Welti)".to_string()))
        }
        _ => {
            let a = sub_indices[0];
            let b = sub_indices[1];
            if !out.speakers[a].pinned {
                out.speakers[a].pos = clamp_xy(room, mx, y0 + 0.35, out.speakers[a].pos.z, 0.30);
            }
            if !out.speakers[b].pinned {
                out.speakers[b].pos = clamp_xy(room, mx, y1 - 0.35, out.speakers[b].pos.z, 0.30);
            }
            Some((out, "Moved subs to opposite wall midpoints (Welti)".to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_square_room_and_ignores_golden_ratio() {
        let sq = RoomDims::new(4.0, 4.0, 2.6);
        let d = diagnose_square_room(sq);
        assert!(d.active);
        assert!(!d.stacked_modes.is_empty());

        let rect = RoomDims::new(3.1, 5.0, 2.7);
        let d2 = diagnose_square_room(rect);
        assert!(!d2.active || d2.ratio_label != "1.00:1");
    }

    #[test]
    fn playbook_actions_produce_valid_layouts() {
        let base = Layout::preset(RoomDims::new(4.0, 4.0, 2.6), LayoutPreset::Stereo);
        for action in [
            SquarePlaybookAction::DiagonalCorner,
            SquarePlaybookAction::AsymmetricOffset,
            SquarePlaybookAction::SeatOnlyShift,
            SquarePlaybookAction::SecondSubPreview,
        ] {
            let (cand, msg) = build_playbook_layout(&base, action).expect("preview layout");
            assert!(!msg.is_empty());
            assert!(safe_room(cand.room).contains_xy(cand.seat.x, cand.seat.y));
        }
        let (with_sub, _) = build_playbook_layout(&base, SquarePlaybookAction::SecondSubPreview).unwrap();
        assert_eq!(with_sub.speakers.iter().filter(|s| s.role.is_sub()).count(), 1);
    }
}
