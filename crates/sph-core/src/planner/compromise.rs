//! Three-tier "Compromise Ladder" showing acoustic payoff versus living-room disruption.

use super::*;
use crate::units;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq)]
pub struct CompromiseTier {
    pub id: i32,
    pub name: String,
    pub subtitle: String,
    pub layout: Layout,
    pub score: f64,
    pub delta_pts: f64,
    pub max_move_m: f64,
    pub move_summary: String,
}

/// Compute the maximum XY displacement across seat and speakers plus a concise move summary.
pub fn max_layout_shift_m(before: &Layout, after: &Layout) -> (f64, String) {
    let mut max_m = 0.0_f64;
    let mut parts = Vec::new();
    let seat_d = (after.seat.x - before.seat.x).hypot(after.seat.y - before.seat.y);
    max_m = max_m.max(seat_d);
    if seat_d >= 0.03 {
        parts.push(format!("Seat {}", units::short(seat_d)));
    }
    let n = before.speakers.len().min(after.speakers.len());
    let mut sp_max = 0.0_f64;
    for i in 0..n {
        let d = (after.speakers[i].pos.x - before.speakers[i].pos.x)
            .hypot(after.speakers[i].pos.y - before.speakers[i].pos.y);
        sp_max = sp_max.max(d);
    }
    max_m = max_m.max(sp_max);
    if sp_max >= 0.03 {
        parts.push(format!("Speakers up to {}", units::short(sp_max)));
    }
    let summary = if parts.is_empty() { "No move".to_string() } else { parts.join(" · ") };
    (max_m, summary)
}

/// Run three optimization tiers ranging from minimal nudge to unconstrained acoustics-first.
pub fn compute_compromise_ladder(
    layout: &Layout,
    base_rules: SpacingRules,
    keep: KeepDistances,
    cancel: &AtomicBool,
) -> Option<Vec<CompromiseTier>> {
    if layout.speakers.is_empty() {
        return Some(Vec::new());
    }
    let base_score = analyze(layout).scores.overall;
    let base_room = base_rules.room.unwrap_or_default();
    let what = OptimizeWhat { seat: true, mains: true, subs: true };

    let specs = [
        (
            0,
            "Minimal nudge",
            "≤ 25 cm shift · easy tweak",
            SpacingRules { room: Some(RoomRules { max_shift_m: 0.25, ..base_room }), ..base_rules },
        ),
        (
            1,
            "Living room",
            "≤ 65 cm shift · practical",
            SpacingRules {
                room: Some(RoomRules {
                    max_shift_m: 0.65,
                    max_front_m: if base_room.max_front_m > 0.0 { base_room.max_front_m } else { 0.60 },
                    ..base_room
                }),
                ..base_rules
            },
        ),
        (
            2,
            "Best acoustic",
            "Full room search",
            SpacingRules { room: Some(RoomRules { max_shift_m: 0.0, max_front_m: 0.0, ..base_room }), ..base_rules },
        ),
    ];

    let mut tiers = Vec::with_capacity(3);
    for (id, name, subtitle, rules) in specs {
        let placement = auto_place_keeping(layout, what, false, keep, Some(rules), cancel)?;
        let cand = placement.layout;
        let score = analyze(&cand).scores.overall;
        let (max_move_m, move_summary) = max_layout_shift_m(layout, &cand);
        tiers.push(CompromiseTier {
            id,
            name: name.to_string(),
            subtitle: subtitle.to_string(),
            layout: cand,
            score,
            delta_pts: score - base_score,
            max_move_m,
            move_summary,
        });
    }
    Some(tiers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compromise_ladder_returns_three_tiers() {
        let layout = Layout::preset(RoomDims::new(4.0, 4.0, 2.6), LayoutPreset::Stereo);
        let cancel = AtomicBool::new(false);
        let tiers = compute_compromise_ladder(&layout, SpacingRules::default(), KeepDistances::default(), &cancel)
            .expect("tiers");
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "Minimal nudge");
        assert_eq!(tiers[1].name, "Living room");
        assert_eq!(tiers[2].name, "Best acoustic");
    }
}
