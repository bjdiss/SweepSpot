//! Screen-space obstacle bounding boxes (markers and floor-plan items) and segment clearance
//! geometry for 2D plan pill collision avoidance.

use super::*;

pub(super) const MARKER_HALF: f64 = 16.0;
const SMALL_MARKER_SIZE: f64 = 18.0;

#[derive(Clone, Copy, Debug)]
pub(super) struct Rect {
    pub(super) cx: f64,
    pub(super) cy: f64,
    pub(super) w: f64,
    pub(super) h: f64,
}

impl Rect {
    pub(super) fn overlaps(self, other: Self, gap_x: f64, gap_y: f64) -> bool {
        (self.cx - other.cx).abs() < (self.w + other.w) * 0.5 + gap_x
            && (self.cy - other.cy).abs() < (self.h + other.h) * 0.5 + gap_y
    }
}

pub(super) fn collect_marker_obstacles(
    markers: &[PlannerMarker],
    ppm: f64,
    show_reflections: bool,
) -> Vec<(usize, Rect)> {
    markers
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            if matches!(m.kind, 1 | 2) {
                Some((
                    i,
                    Rect { cx: m.x as f64 * ppm, cy: m.y as f64 * ppm, w: MARKER_HALF * 2.0, h: MARKER_HALF * 2.0 },
                ))
            } else if show_reflections && matches!(m.kind, 0 | 3 | 4 | 5 | 6) {
                let lift =
                    if m.kind == 6 && m.neighbour >= 0.0 && (m.neighbour as f64) * ppm < 14.0 { 16.0 } else { 0.0 };
                Some((
                    i,
                    Rect {
                        cx: m.x as f64 * ppm,
                        cy: m.y as f64 * ppm - lift,
                        w: SMALL_MARKER_SIZE,
                        h: SMALL_MARKER_SIZE,
                    },
                ))
            } else {
                None
            }
        })
        .collect()
}

/// Screen-space bounding boxes of the seat/sofa, main speakers, and subwoofers
/// (matching `planner_canvas_items.slint`) so pills clear furniture and icons.
pub(super) fn collect_item_obstacles(layout: &Layout, ppm: f64) -> Vec<Rect> {
    let mut out = Vec::with_capacity(1 + layout.speakers.len());
    let is_head = layout.seat_style.is_head();
    let seats = match layout.area {
        0 => 1.0,
        1 => 3.0,
        _ => 5.0,
    };
    let head_unit = (0.26 * ppm).max(26.0);
    let head_pitch = (0.55 * ppm).max(28.0);
    let seat_w = if is_head {
        if seats <= 1.0 {
            head_unit
        } else {
            (seats - 1.0) * head_pitch + head_unit
        }
    } else {
        (40.0 * seats).max((if seats <= 1.0 { 0.78 } else { seats * 0.55 + 0.2 }) * ppm)
    };
    let seat_h = if is_head { (0.28 * ppm).max(28.0) } else { (0.85 * ppm).max(36.0) };
    let ears = (0.25 * ppm).min(seat_h * 0.4).max(10.0);
    let seat_fwd = if is_head { 0.0 } else { seat_h * 0.5 - ears };
    let sf = layout.facing();
    let seat_ang = f64::from(facing_angle_deg(0.0, 0.0, sf.0, sf.1)).to_radians();
    out.push(rotated_rect(layout.seat.x * ppm, layout.seat.y * ppm, seat_w, seat_h, seat_fwd, seat_ang));

    for (i, sp) in layout.speakers.iter().enumerate() {
        let is_sub = sp.role.is_sub();
        let w = if is_sub {
            (if sp.width() > 0.0 { sp.width() } else { sp.depth() } * ppm).max(30.0)
        } else {
            (if sp.width() > 0.0 { sp.width() } else { 0.22 } * ppm).max(26.0)
        };
        let h = if is_sub { (sp.depth() * ppm).max(30.0) } else { (sp.depth() * ppm).max(24.0) };
        let fwd = if is_sub { 0.0 } else { -h * 0.5 };
        let dir = layout.speaker_dir_xy(i);
        let ang = f64::from(facing_angle_deg(0.0, 0.0, dir.0, dir.1)).to_radians();
        out.push(rotated_rect(sp.pos.x * ppm, sp.pos.y * ppm, w, h, fwd, ang));
    }
    out
}

fn rotated_rect(rx: f64, ry: f64, icon_w: f64, icon_h: f64, fwd: f64, ang_rad: f64) -> Rect {
    let (sa, ca) = ang_rad.sin_cos();
    Rect {
        cx: rx + fwd * sa,
        cy: ry + fwd * ca,
        w: icon_w * ca.abs() + icon_h * sa.abs(),
        h: icon_w * sa.abs() + icon_h * ca.abs(),
    }
}

/// Returns the `(t_lo, t_hi)` interval along unit ray `(ux, uy)` from `(ax, ay)` where a pill of
/// size `(pw, ph)` overlaps obstacle `b` with margin `(gap_x, gap_y)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn segment_overlap_interval(
    ax: f64,
    ay: f64,
    ux: f64,
    uy: f64,
    pw: f64,
    ph: f64,
    b: Rect,
    gap_x: f64,
    gap_y: f64,
) -> Option<(f64, f64)> {
    let hx = (pw + b.w) * 0.5 + gap_x;
    let hy = (ph + b.h) * 0.5 + gap_y;
    let ox = ax - b.cx;
    let oy = ay - b.cy;

    let (tx_lo, tx_hi) = if ux.abs() > 1e-4 {
        let a = (-hx - ox) / ux;
        let c = (hx - ox) / ux;
        (a.min(c), a.max(c))
    } else if ox.abs() < hx {
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        return None;
    };
    let (ty_lo, ty_hi) = if uy.abs() > 1e-4 {
        let a = (-hy - oy) / uy;
        let c = (hy - oy) / uy;
        (a.min(c), a.max(c))
    } else if oy.abs() < hy {
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        return None;
    };
    let t_lo = tx_lo.max(ty_lo);
    let t_hi = tx_hi.min(ty_hi);
    (t_lo < t_hi && t_lo.is_finite() && t_hi.is_finite()).then_some((t_lo, t_hi))
}
