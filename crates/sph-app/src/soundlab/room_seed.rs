//! Seeds key interactive Sound lab simulations from the user's live Room Planner layout.

use sph_core::planner::Layout;

use super::labs_extra::{EQT_SEAT_Y_MAX, EQT_SEAT_Y_MIN};
use super::state::LabState;

/// Labs that support one-click seeding from the user's Room Planner dimensions & positions.
pub(crate) fn supports_room_seed(lab: usize) -> bool {
    matches!(lab, 0 | 1 | 2 | 3 | 4 | 6 | 7 | 8 | 15)
}

/// Apply live room geometry from `layout` into `st` for the active `lab`.
/// Returns a concise confirmation message when seeded, or `None` if unsupported.
pub(crate) fn seed_lab_from_layout(lab: usize, st: &mut LabState, layout: &Layout) -> Option<String> {
    if !supports_room_seed(lab) {
        return None;
    }
    let rw = layout.room.width.max(1.5);
    let rl = layout.room.length.max(2.0);
    let rh = layout.room.height.max(1.8);
    let spk = layout.speakers.iter().find(|s| !s.disabled && !s.role.is_sub());
    let sub = layout.speakers.iter().find(|s| !s.disabled && s.role.is_sub());
    let sub_count = layout.speakers.iter().filter(|s| !s.disabled && s.role.is_sub()).count();

    match lab {
        0 => {
            // Ghost Speakers: nearest side wall, front wall, and woofer/driver height.
            if let Some(s) = spk {
                let side = s.pos.x.min((rw - s.pos.x).max(0.0)).clamp(0.25, 2.0);
                let front = s.pos.y.clamp(0.25, 2.0);
                let height = s.pos.z.clamp(0.30, 1.80);
                st.g_x = side;
                st.g_y = front;
                st.g_z = height;
                st.g_tx = side;
                st.g_ty = front;
                st.g_tz = height;
                st.g_auto_track = true;
            }
        }
        1 => {
            // Standing Waves: room length + seat longitudinal position.
            st.m_length_m = rl.clamp(2.5, 9.0);
            st.m_seat_u = (layout.seat.y / rl).clamp(0.12, 0.88);
        }
        2 => {
            // Two Subs vs. One: active sub count & listening seat position.
            st.s_count = if sub_count >= 4 {
                3
            } else if sub_count >= 2 {
                2
            } else {
                1
            };
            st.s_seat_u = (layout.seat.x / rw).clamp(0.08, 0.92);
            st.s_seat_v = (layout.seat.y / rl).clamp(0.08, 0.92);
        }
        3 => {
            // Back-Wall Sofa Trap: seat distance from back wall.
            st.bw_dist_m = (rl - layout.seat.y).clamp(0.15, 2.5);
        }
        4 => {
            // Room Ratios: width × length × height.
            st.rr_w_m = rw.clamp(2.0, 9.0);
            st.rr_l_m = rl.clamp(2.5, 10.0);
            st.rr_h_m = rh.clamp(2.0, 4.5);
        }
        6 => {
            // Corner Loading: first sub (or main) nearest side/end wall distances.
            if let Some(s) = sub.or(spk) {
                let side = s.pos.x.min((rw - s.pos.x).max(0.0));
                let end = s.pos.y.min((rl - s.pos.y).max(0.0));
                st.cl_x_m = side.clamp(0.18, 2.20);
                st.cl_y_m = end.clamp(0.18, 1.35);
                st.cl_on_floor = s.pos.z <= 0.55;
            }
        }
        7 => {
            // Subwoofer Crawl: first sub (or main) & seat positions.
            if let Some(s) = sub.or(spk) {
                st.scw_a_u = (s.pos.x / rw).clamp(0.08, 0.92);
                st.scw_a_v = (s.pos.y / rl).clamp(0.08, 0.92);
            }
            st.scw_b_u = (layout.seat.x / rw).clamp(0.08, 0.92);
            st.scw_b_v = (layout.seat.y / rl).clamp(0.08, 0.92);
            st.scw_swapped = false;
        }
        8 => {
            // Floor Bounce: first main speaker height & speaker-to-seat distance.
            if let Some(s) = spk {
                st.fb_spk_h_m = s.pos.z.clamp(0.35, 1.35);
                let d = (s.pos.x - layout.seat.x).hypot(s.pos.y - layout.seat.y);
                st.fb_dist_m = d.clamp(1.0, 5.0);
            }
        }
        15 => {
            // 60° Sweet Spot: map actual stereo angle span into [EQT_SEAT_Y_MIN..EQT_SEAT_Y_MAX].
            let mains: Vec<_> = layout.speakers.iter().filter(|s| !s.disabled && !s.role.is_sub()).collect();
            if mains.len() >= 2 {
                let a = mains[0].pos;
                let b = mains[1].pos;
                let da = ((a.x - layout.seat.x).hypot(a.y - layout.seat.y)).max(0.2);
                let db = ((b.x - layout.seat.x).hypot(b.y - layout.seat.y)).max(0.2);
                let dot = (a.x - layout.seat.x) * (b.x - layout.seat.x) + (a.y - layout.seat.y) * (b.y - layout.seat.y);
                let angle_deg = (dot / (da * db)).clamp(-1.0, 1.0).acos().to_degrees();
                // EQT_SEAT_Y_MIN (~105°) .. EQT_SEAT_Y_MAX (~30°)
                let t = ((105.0 - angle_deg) / (105.0 - 30.0)).clamp(0.0, 1.0);
                st.eqt_seat_y = EQT_SEAT_Y_MIN + t * (EQT_SEAT_Y_MAX - EQT_SEAT_Y_MIN);
            }
        }
        _ => return None,
    }
    Some(format!("Loaded {:.1} × {:.1} × {:.1} m room", rw, rl, rh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_supported_labs_from_default_layout() {
        let layout = Layout::default();
        for lab in [0, 1, 2, 3, 4, 6, 7, 8, 15] {
            let mut st = LabState::default();
            assert!(supports_room_seed(lab), "lab {lab} should support room seed");
            let msg = seed_lab_from_layout(lab, &mut st, &layout).expect("expected confirmation note");
            assert!(msg.starts_with("Loaded "), "unexpected note: {msg}");
        }
        assert!(!supports_room_seed(5));
        let mut st = LabState::default();
        assert!(seed_lab_from_layout(5, &mut st, &layout).is_none());
    }
}
