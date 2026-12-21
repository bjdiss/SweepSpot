//! Screen-space collision avoidance for measurement, distance, and map-marker pills on the 2D plan.

use super::*;

const GAP_X: f64 = 5.0;
const GAP_Y: f64 = 4.0;
const GUIDE_HEIGHT: f64 = 18.0;
const MARKER_HEIGHT: f64 = 17.0;
const MARKER_HALF: f64 = 16.0;
const MARKER_LABEL_GAP: f64 = 1.0;
const MIN_PPM: f64 = 10.0;
const MAX_PPM: f64 = 2000.0;
const PPM_EPS: f64 = 0.75;

#[derive(Clone, Copy, Debug)]
struct Rect {
    cx: f64,
    cy: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn overlaps(self, other: Self, gap_x: f64, gap_y: f64) -> bool {
        (self.cx - other.cx).abs() < (self.w + other.w) * 0.5 + gap_x
            && (self.cy - other.cy).abs() < (self.h + other.h) * 0.5 + gap_y
    }
}

#[derive(Clone, Copy, Debug)]
enum PillTarget {
    Guide(usize),
    Marker(usize),
}

#[derive(Clone, Copy, Debug)]
struct PillSpec {
    target: PillTarget,
    priority: u8,
    orig_ax: f64,
    orig_ay: f64,
    pref_cx: f64,
    pref_cy: f64,
    w: f64,
    h: f64,
    ux: f64,
    uy: f64,
    nx: f64,
    ny: f64,
    seg_len: f64,
    edit_kind: i32,
    stacked_with_higher: bool,
    marker_center: Option<(f64, f64)>,
}

/// Returns the canvas scale in px/m, estimating a typical viewport fit before the UI reports one.
pub(super) fn effective_ppm(canvas_ppm: f64, room: RoomDims) -> f64 {
    if canvas_ppm.is_finite() && canvas_ppm >= MIN_PPM {
        canvas_ppm.min(MAX_PPM)
    } else {
        let rw = room.width.max(0.5);
        let rl = room.length.max(0.5);
        (660.0 / rw).min(480.0 / rl).clamp(20.0, 220.0)
    }
}

/// Assigns `label_dx` and `label_dy` (in px) so visible guide pills and map-marker pills do not
/// overlap each other or cover text. Higher-priority pills stay closer to their natural anchor.
pub(super) fn layout_pills(
    guides: &mut [PlannerGuide],
    markers: &mut [PlannerMarker],
    ppm: f64,
    room: RoomDims,
    show_reflections: bool,
) {
    for g in guides.iter_mut() {
        g.label_dx = 0.0;
        g.label_dy = 0.0;
    }
    for m in markers.iter_mut() {
        m.label_dx = 0.0;
        m.label_dy = 0.0;
    }

    let ppm = effective_ppm(ppm, room);
    let room_w_px = room.width.max(0.5) * ppm;
    let room_l_px = room.length.max(0.5) * ppm;

    let mut pills = collect_pills(guides, markers, ppm, show_reflections);
    if pills.len() < 2 {
        return;
    }

    let marker_icons: Vec<(usize, Rect)> = markers
        .iter()
        .enumerate()
        .filter(|(_, m)| matches!(m.kind, 1 | 2))
        .map(|(i, m)| {
            (i, Rect { cx: m.x as f64 * ppm, cy: m.y as f64 * ppm, w: MARKER_HALF * 2.0, h: MARKER_HALF * 2.0 })
        })
        .collect();

    apply_symmetric_stereo_split(&mut pills);

    let mut order: Vec<usize> = (0..pills.len()).collect();
    order.sort_by_key(|&i| (pills[i].priority, i));

    let mut placed: Vec<Rect> = Vec::with_capacity(pills.len());
    for idx in order {
        let spec = pills[idx];
        let (cx, cy) = choose_best_spot(&spec, &placed, &marker_icons, room_w_px, room_l_px);
        placed.push(Rect { cx, cy, w: spec.w, h: spec.h });
        let dx = (cx - spec.orig_ax) as f32;
        let dy = (cy - spec.orig_ay) as f32;
        let (dx, dy) = if dx.abs() < 0.01 && dy.abs() < 0.01 { (0.0, 0.0) } else { (dx, dy) };
        match spec.target {
            PillTarget::Guide(gi) => {
                guides[gi].label_dx = dx;
                guides[gi].label_dy = dy;
            }
            PillTarget::Marker(mi) => {
                markers[mi].label_dx = dx;
                markers[mi].label_dy = dy;
            }
        }
    }
}

fn collect_pills(
    guides: &[PlannerGuide],
    markers: &[PlannerMarker],
    ppm: f64,
    show_reflections: bool,
) -> Vec<PillSpec> {
    let stereo_segs: Vec<(f64, f64, f64, f64)> = guides
        .iter()
        .filter(|g| g.kind == 1 && !g.label.is_empty())
        .map(|g| (g.x1 as f64 * ppm, g.y1 as f64 * ppm, g.x2 as f64 * ppm, g.y2 as f64 * ppm))
        .collect();

    let mut pills = Vec::new();
    for (i, g) in guides.iter().enumerate() {
        if g.label.is_empty() || (g.kind == 2 && !show_reflections) {
            continue;
        }
        let x1 = g.x1 as f64 * ppm;
        let y1 = g.y1 as f64 * ppm;
        let x2 = g.x2 as f64 * ppm;
        let y2 = g.y2 as f64 * ppm;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let seg_len = dx.hypot(dy);
        let (ux, uy) = if seg_len > 1e-3 { (dx / seg_len, dy / seg_len) } else { (1.0, 0.0) };
        let (nx, ny) = (-uy, ux);
        let (w, h) = estimate_guide_pill_size(&g.label, g.locked);
        let priority = match g.kind {
            1 => 0,
            0 => 2,
            _ => 3,
        };
        let stacked_with_higher = g.kind == 2
            && stereo_segs.iter().any(|&(sx1, sy1, sx2, sy2)| {
                let same = (x1 - sx1).hypot(y1 - sy1) < 1.5 && (x2 - sx2).hypot(y2 - sy2) < 1.5;
                let rev = (x1 - sx2).hypot(y1 - sy2) < 1.5 && (x2 - sx1).hypot(y2 - sy1) < 1.5;
                same || rev
            });
        let ax = (x1 + x2) * 0.5;
        let ay = (y1 + y2) * 0.5;
        pills.push(PillSpec {
            target: PillTarget::Guide(i),
            priority,
            orig_ax: ax,
            orig_ay: ay,
            pref_cx: ax,
            pref_cy: ay,
            w,
            h,
            ux,
            uy,
            nx,
            ny,
            seg_len,
            edit_kind: g.edit_kind,
            stacked_with_higher,
            marker_center: None,
        });
    }

    for (i, m) in markers.iter().enumerate() {
        if !matches!(m.kind, 1 | 2) || m.label.is_empty() {
            continue;
        }
        let ix = m.x as f64 * ppm;
        let iy = m.y as f64 * ppm;
        let (w, h) = estimate_marker_pill_size(&m.label);
        let ay = iy + MARKER_HALF + MARKER_LABEL_GAP + h * 0.5;
        pills.push(PillSpec {
            target: PillTarget::Marker(i),
            priority: 1,
            orig_ax: ix,
            orig_ay: ay,
            pref_cx: ix,
            pref_cy: ay,
            w,
            h,
            ux: 1.0,
            uy: 0.0,
            nx: 0.0,
            ny: 1.0,
            seg_len: 0.0,
            edit_kind: 0,
            stacked_with_higher: false,
            marker_center: Some((ix, iy)),
        });
    }
    pills
}

/// Splits colliding `L ↔ Head` and `R ↔ Head` pills evenly apart so narrow or zoomed-out
/// stereo triangles stay visually balanced instead of pushing only one leg sideways.
fn apply_symmetric_stereo_split(pills: &mut [PillSpec]) {
    let Some(a) = pills.iter().position(|p| p.edit_kind == 2) else { return };
    let Some(b) = pills.iter().position(|p| p.edit_kind == 3) else { return };
    let ra = Rect { cx: pills[a].orig_ax, cy: pills[a].orig_ay, w: pills[a].w, h: pills[a].h };
    let rb = Rect { cx: pills[b].orig_ax, cy: pills[b].orig_ay, w: pills[b].w, h: pills[b].h };
    if !ra.overlaps(rb, GAP_X, GAP_Y) {
        return;
    }
    let need_x = (ra.w + rb.w) * 0.5 + GAP_X;
    let need_y = (ra.h + rb.h) * 0.5 + GAP_Y;
    let sep_x = (ra.cx - rb.cx).abs();
    let sep_y = (ra.cy - rb.cy).abs();
    if sep_x / need_x >= sep_y / need_y {
        let shift = (need_x - sep_x) * 0.5 + 0.5;
        let (left, right) = if ra.cx <= rb.cx { (a, b) } else { (b, a) };
        pills[left].pref_cx -= shift;
        pills[right].pref_cx += shift;
    } else {
        let shift = (need_y - sep_y) * 0.5 + 0.5;
        let (top, bot) = if ra.cy <= rb.cy { (a, b) } else { (b, a) };
        pills[top].pref_cy -= shift;
        pills[bot].pref_cy += shift;
    }
}

fn choose_best_spot(
    spec: &PillSpec,
    placed: &[Rect],
    marker_icons: &[(usize, Rect)],
    room_w_px: f64,
    room_l_px: f64,
) -> (f64, f64) {
    let pref_rect = Rect { cx: spec.pref_cx, cy: spec.pref_cy, w: spec.w, h: spec.h };
    let hits_placed = placed.iter().any(|&b| pref_rect.overlaps(b, GAP_X, GAP_Y));
    let hits_icon = hits_other_marker_icon(spec, pref_rect, marker_icons);
    if !hits_placed && !hits_icon {
        return (spec.pref_cx, spec.pref_cy);
    }

    let mut cands = Vec::with_capacity(48);
    if let Some((ix, iy)) = spec.marker_center {
        push_marker_candidates(spec, ix, iy, placed, &mut cands);
    } else {
        push_guide_candidates(spec, placed, &mut cands);
    }

    let mut best: Option<(f64, f64, f64)> = None;
    for (cx, cy, bias) in cands {
        let r = Rect { cx, cy, w: spec.w, h: spec.h };
        if placed.iter().any(|&b| r.overlaps(b, GAP_X, GAP_Y)) {
            continue;
        }
        let score = score_candidate(spec, r, bias, marker_icons, room_w_px, room_l_px);
        if best.is_none_or(|b| score < b.2 - 1e-6) {
            best = Some((cx, cy, score));
        }
    }

    if let Some((cx, cy, _)) = best {
        (cx, cy)
    } else {
        fallback_outside_union(spec, placed, room_w_px, room_l_px)
    }
}

fn push_marker_candidates(spec: &PillSpec, ix: f64, iy: f64, placed: &[Rect], out: &mut Vec<(f64, f64, f64)>) {
    let below_y = iy + MARKER_HALF + MARKER_LABEL_GAP + spec.h * 0.5;
    let above_y = iy - MARKER_HALF - MARKER_LABEL_GAP - spec.h * 0.5;
    out.push((ix, below_y, 0.0));
    out.push((ix, above_y, 2.0));
    out.push((ix + MARKER_HALF + 4.0 + spec.w * 0.5, iy, 5.0));
    out.push((ix - MARKER_HALF - 4.0 - spec.w * 0.5, iy, 5.0));

    for &b in placed {
        let sx = (b.w + spec.w) * 0.5 + GAP_X;
        let sy = (b.h + spec.h) * 0.5 + GAP_Y;
        out.push((ix, b.cy + sy, 10.0));
        out.push((ix, b.cy - sy, 11.0));
        out.push((b.cx + sx, below_y, 12.0));
        out.push((b.cx - sx, below_y, 12.0));
        out.push((b.cx + sx, above_y, 13.0));
        out.push((b.cx - sx, above_y, 13.0));
    }
}

fn push_guide_candidates(spec: &PillSpec, placed: &[Rect], out: &mut Vec<(f64, f64, f64)>) {
    out.push((spec.pref_cx, spec.pref_cy, 0.0));

    // Exact clearance around every already-placed pill (plus projection onto the guide line).
    for &b in placed {
        let sx = (b.w + spec.w) * 0.5 + GAP_X;
        let sy = (b.h + spec.h) * 0.5 + GAP_Y;
        let top_y = b.cy - sy;
        let bot_y = b.cy + sy;
        let left_x = b.cx - sx;
        let right_x = b.cx + sx;
        out.push((spec.orig_ax, bot_y, 0.0));
        out.push((spec.orig_ax, top_y, 0.5));
        out.push((left_x, spec.orig_ay, 0.5));
        out.push((right_x, spec.orig_ay, 0.5));
        if spec.uy.abs() > 0.15 {
            for target_y in [top_y, bot_y] {
                let t = (target_y - spec.orig_ay) / spec.uy;
                out.push((spec.orig_ax + t * spec.ux, target_y, 0.0));
            }
        }
        if spec.ux.abs() > 0.15 {
            for target_x in [left_x, right_x] {
                let t = (target_x - spec.orig_ax) / spec.ux;
                out.push((target_x, spec.orig_ay + t * spec.uy, 0.0));
            }
        }
    }

    // Slides along the segment so long guides stay cleanly on their dashed line.
    if spec.seg_len > 20.0 {
        let max_t = (spec.seg_len * 0.5 - 12.0).max(0.0);
        for step in [14.0_f64, 26.0, 38.0, 52.0, 68.0, 86.0, 108.0, 132.0] {
            let t = step.min(max_t);
            if t < 1.0 {
                break;
            }
            out.push((spec.orig_ax - t * spec.ux, spec.orig_ay - t * spec.uy, 0.0));
            out.push((spec.orig_ax + t * spec.ux, spec.orig_ay + t * spec.uy, 0.25));
            if step >= max_t {
                break;
            }
        }
    }

    // Vertical and perpendicular stacks near the midpoint.
    let step_y = spec.h + GAP_Y;
    for k in 1..=4 {
        let dy = k as f64 * step_y;
        out.push((spec.orig_ax, spec.orig_ay + dy, 0.0));
        out.push((spec.orig_ax, spec.orig_ay - dy, 0.5));
    }
    if spec.ux.abs() > 0.15 && spec.uy.abs() > 0.15 {
        for d in [step_y, 2.0 * step_y] {
            out.push((spec.orig_ax + d * spec.nx, spec.orig_ay + d * spec.ny, 0.0));
            out.push((spec.orig_ax - d * spec.nx, spec.orig_ay - d * spec.ny, 0.25));
        }
    }
}

fn score_candidate(
    spec: &PillSpec,
    r: Rect,
    bias: f64,
    marker_icons: &[(usize, Rect)],
    room_w_px: f64,
    room_l_px: f64,
) -> f64 {
    let dist = (r.cx - spec.pref_cx).hypot(r.cy - spec.pref_cy);
    let mut score = if spec.marker_center.is_some() {
        dist * 0.5 + bias
    } else if spec.stacked_with_higher {
        dist + (r.cx - spec.orig_ax).abs() * 0.8 + if r.cy >= spec.orig_ay { 0.0 } else { 2.0 } + bias
    } else {
        let ox = r.cx - spec.orig_ax;
        let oy = r.cy - spec.orig_ay;
        let perp = (ox * spec.nx + oy * spec.ny).abs();
        let along = (ox * spec.ux + oy * spec.uy).abs();
        let overshoot = (along - (spec.seg_len * 0.5 - 8.0).max(0.0)).max(0.0);
        dist + perp * 0.65 + overshoot * 0.35 + bias
    };

    if hits_other_marker_icon(spec, r, marker_icons) {
        score += 30.0;
    }

    let out_left = (-4.0 - (r.cx - r.w * 0.5)).max(0.0);
    let out_right = (r.cx + r.w * 0.5 - (room_w_px + 4.0)).max(0.0);
    let out_top = (-4.0 - (r.cy - r.h * 0.5)).max(0.0);
    let out_bot = (r.cy + r.h * 0.5 - (room_l_px + 4.0)).max(0.0);
    score + (out_left + out_right + out_top + out_bot) * 0.8
}

fn hits_other_marker_icon(spec: &PillSpec, r: Rect, marker_icons: &[(usize, Rect)]) -> bool {
    let own = match spec.target {
        PillTarget::Marker(mi) => Some(mi),
        PillTarget::Guide(_) => None,
    };
    marker_icons.iter().any(|&(mi, icon)| own != Some(mi) && r.overlaps(icon, 1.0, 1.0))
}

/// Guaranteed collision-free fallback outside the bounding box of all already-placed pills.
fn fallback_outside_union(spec: &PillSpec, placed: &[Rect], room_w_px: f64, room_l_px: f64) -> (f64, f64) {
    let Some(first) = placed.first() else { return (spec.pref_cx, spec.pref_cy) };
    let (mut min_x, mut max_x) = (first.cx - first.w * 0.5, first.cx + first.w * 0.5);
    let (mut min_y, mut max_y) = (first.cy - first.h * 0.5, first.cy + first.h * 0.5);
    for &b in &placed[1..] {
        min_x = min_x.min(b.cx - b.w * 0.5);
        max_x = max_x.max(b.cx + b.w * 0.5);
        min_y = min_y.min(b.cy - b.h * 0.5);
        max_y = max_y.max(b.cy + b.h * 0.5);
    }
    let options = [
        (spec.orig_ax, max_y + GAP_Y + spec.h * 0.5),
        (spec.orig_ax, min_y - GAP_Y - spec.h * 0.5),
        (max_x + GAP_X + spec.w * 0.5, spec.orig_ay),
        (min_x - GAP_X - spec.w * 0.5, spec.orig_ay),
    ];
    options
        .into_iter()
        .min_by(|&(ax, ay), &(bx, by)| {
            let sa = (ax - spec.orig_ax).hypot(ay - spec.orig_ay)
                + (-4.0 - (ax - spec.w * 0.5)).max(0.0)
                + (ax + spec.w * 0.5 - (room_w_px + 4.0)).max(0.0)
                + (-4.0 - (ay - spec.h * 0.5)).max(0.0)
                + (ay + spec.h * 0.5 - (room_l_px + 4.0)).max(0.0);
            let sb = (bx - spec.orig_ax).hypot(by - spec.orig_ay)
                + (-4.0 - (bx - spec.w * 0.5)).max(0.0)
                + (bx + spec.w * 0.5 - (room_w_px + 4.0)).max(0.0)
                + (-4.0 - (by - spec.h * 0.5)).max(0.0)
                + (by + spec.h * 0.5 - (room_l_px + 4.0)).max(0.0);
            sa.total_cmp(&sb)
        })
        .unwrap_or((spec.pref_cx, spec.pref_cy))
}

fn estimate_text_w(text: &str) -> f64 {
    let raw: f64 = text
        .chars()
        .map(|c| match c {
            'i' | 'l' | 'I' | 'j' | 'f' | 't' | 'r' | '.' | ',' | ':' | ';' | '\'' | '′' | ' ' | '·' | '|' => 3.5,
            '°' => 4.6,
            'm' | 'w' | 'M' | 'W' | '″' | '"' | '↔' | '–' | '—' => 8.0,
            '0'..='9' => 5.8,
            c if c.is_ascii() => 5.9,
            _ => 7.0,
        })
        .sum();
    raw * 1.08
}

fn estimate_guide_pill_size(label: &str, locked: bool) -> (f64, f64) {
    let lines = label.lines().count().max(1) as f64;
    let max_line = label.lines().map(estimate_text_w).fold(0.0_f64, f64::max);
    let w = max_line + 14.0 + if locked { 12.0 } else { 0.0 };
    let h = GUIDE_HEIGHT.max(lines * 13.0 + 5.0);
    (w, h)
}

fn estimate_marker_pill_size(label: &str) -> (f64, f64) {
    let w = estimate_text_w(label) + 12.0;
    (w, MARKER_HEIGHT)
}

/// Wires the floor-plan scale callback so pills re-separate cleanly on zoom or window resize.
pub(super) fn connect_pill_layout_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    ui.global::<Planner>().on_canvas_ppm_changed(move |ppm_f32| {
        let ppm = ppm_f32 as f64;
        if !ppm.is_finite() || ppm < MIN_PPM {
            return;
        }
        let Some(ctrl) = weak.upgrade() else { return };
        let (ui, patch) = {
            let mut c = ctrl.borrow_mut();
            let ppm = ppm.clamp(MIN_PPM, MAX_PPM);
            if c.canvas_ppm >= MIN_PPM && (ppm - c.canvas_ppm).abs() < PPM_EPS {
                return;
            }
            c.canvas_ppm = ppm;
            let mut patch = UiPatch::empty();
            let (guides, markers) = prepare_guides_and_markers(&mut c);
            patch.guides = Some(guides);
            patch.markers = Some(markers);
            (c.ui.upgrade(), patch)
        };
        if let Some(ui) = ui {
            patch.apply(&ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(x1: f64, y1: f64, x2: f64, y2: f64, label: &str, kind: i32, edit_kind: i32) -> PlannerGuide {
        let mut g = plain_guide(x1, y1, x2, y2, label.into(), kind, Color::from_rgb_u8(36, 121, 231));
        g.edit_kind = edit_kind;
        g
    }

    fn marker(x: f64, y: f64, kind: i32, label: &str) -> PlannerMarker {
        PlannerMarker {
            x: x as f32,
            y: y as f32,
            kind,
            label: label.into(),
            color: Color::from_rgb_u8(16, 185, 129),
            treated: false,
            covered: false,
            on_rug: false,
            neighbour: -1.0,
            label_dx: 0.0,
            label_dy: 0.0,
        }
    }

    fn pill_rects(
        guides: &[PlannerGuide],
        markers: &[PlannerMarker],
        ppm: f64,
        show_refl: bool,
    ) -> Vec<(String, Rect)> {
        let mut out = Vec::new();
        for g in guides {
            if g.label.is_empty() || (g.kind == 2 && !show_refl) {
                continue;
            }
            let (w, h) = estimate_guide_pill_size(&g.label, g.locked);
            let cx = (g.x1 as f64 + g.x2 as f64) * 0.5 * ppm + g.label_dx as f64;
            let cy = (g.y1 as f64 + g.y2 as f64) * 0.5 * ppm + g.label_dy as f64;
            out.push((g.label.to_string(), Rect { cx, cy, w, h }));
        }
        for m in markers {
            if !matches!(m.kind, 1 | 2) || m.label.is_empty() {
                continue;
            }
            let (w, h) = estimate_marker_pill_size(&m.label);
            let cx = m.x as f64 * ppm + m.label_dx as f64;
            let cy = m.y as f64 * ppm + MARKER_HALF + MARKER_LABEL_GAP + h * 0.5 + m.label_dy as f64;
            out.push((m.label.to_string(), Rect { cx, cy, w, h }));
        }
        out
    }

    fn assert_no_overlaps(guides: &[PlannerGuide], markers: &[PlannerMarker], ppm: f64, show_refl: bool) {
        let rects = pill_rects(guides, markers, ppm, show_refl);
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                assert!(
                    !rects[i].1.overlaps(rects[j].1, GAP_X - 0.5, GAP_Y - 0.5),
                    "pills {:?} ({:?}) and {:?} ({:?}) overlap at ppm={ppm}",
                    rects[i].0,
                    rects[i].1,
                    rects[j].0,
                    rects[j].1
                );
            }
        }
    }

    #[test]
    fn non_overlapping_pills_stay_at_midpoint() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut guides = vec![
            guide(1.0, 1.2, 3.5, 1.2, "2.50 m · 60°", 1, 1),
            guide(1.0, 1.2, 2.25, 3.36, "2.50 m", 1, 2),
            guide(3.5, 1.2, 2.25, 3.36, "2.50 m", 1, 3),
        ];
        let mut markers = Vec::new();
        layout_pills(&mut guides, &mut markers, 110.0, room, true);
        for g in &guides {
            assert_eq!((g.label_dx, g.label_dy), (0.0, 0.0), "expected {} unshifted", g.label);
        }
    }

    #[test]
    fn blocked_label_stacks_cleanly_with_stereo_leg() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut guides = vec![
            guide(1.2, 1.2, 3.3, 1.2, "2.10 m · 60°", 1, 1),
            guide(1.2, 1.2, 2.25, 3.0, "2.10 m", 1, 2),
            guide(3.3, 1.2, 2.25, 3.0, "2.10 m", 1, 3),
            guide(1.2, 1.2, 2.25, 3.0, "L blocked by the cabinet", 2, 0),
        ];
        let mut markers = Vec::new();
        layout_pills(&mut guides, &mut markers, 100.0, room, true);
        assert_eq!((guides[1].label_dx, guides[1].label_dy), (0.0, 0.0), "stereo leg should stay put");
        assert!(guides[3].label_dy.abs() >= 18.0, "blocked label should stack off the leg: {:?}", guides[3]);
        assert_no_overlaps(&guides, &markers, 100.0, true);
    }

    #[test]
    fn hidden_blocked_label_does_not_push_visible_pills() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut guides = vec![
            guide(1.2, 1.2, 2.25, 3.0, "2.10 m", 1, 2),
            guide(1.2, 1.2, 2.25, 3.0, "L blocked by the cabinet", 2, 0),
            guide(0.0, 2.1, 1.725, 2.1, "1.73 m", 0, 0),
        ];
        let mut markers = Vec::new();
        layout_pills(&mut guides, &mut markers, 100.0, room, false);
        assert_eq!((guides[1].label_dx, guides[1].label_dy), (0.0, 0.0));
        assert_no_overlaps(&guides, &markers, 100.0, false);
    }

    #[test]
    fn corner_wall_guides_separate_cleanly() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut guides =
            vec![guide(0.0, 0.25, 0.25, 0.25, "0.25 m", 0, 0), guide(0.25, 0.0, 0.25, 0.25, "0.25 m", 0, 0)];
        let mut markers = Vec::new();
        layout_pills(&mut guides, &mut markers, 100.0, room, true);
        assert_no_overlaps(&guides, &markers, 100.0, true);
    }

    #[test]
    fn stereo_legs_split_symmetrically_when_narrow_or_zoomed_out() {
        let room = RoomDims::new(3.5, 4.0, 2.5);
        let mut guides = vec![
            guide(1.25, 1.0, 2.25, 1.0, "1.00 m · 40°", 1, 1),
            guide(1.25, 1.0, 1.75, 2.2, "1.30 m", 1, 2),
            guide(2.25, 1.0, 1.75, 2.2, "1.30 m", 1, 3),
        ];
        let mut markers = Vec::new();
        layout_pills(&mut guides, &mut markers, 75.0, room, true);
        assert!(guides[1].label_dx < 0.0, "left leg should nudge left, got {}", guides[1].label_dx);
        assert!(guides[2].label_dx > 0.0, "right leg should nudge right, got {}", guides[2].label_dx);
        assert!((guides[1].label_dx + guides[2].label_dx).abs() < 1e-3, "split should be symmetric");
        assert_no_overlaps(&guides, &markers, 75.0, true);
    }

    #[test]
    fn seat_front_guide_clears_stereo_lr_pill() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut guides = vec![
            guide(1.2, 1.5, 3.3, 1.5, "2.10 m · 60°", 1, 1),
            guide(1.2, 1.5, 2.25, 3.3, "2.10 m", 1, 2),
            guide(3.3, 1.5, 2.25, 3.3, "2.10 m", 1, 3),
            guide(2.25, 0.0, 2.25, 3.3, "3.30 m", 0, 0),
        ];
        let mut markers = Vec::new();
        layout_pills(&mut guides, &mut markers, 100.0, room, true);
        assert_eq!((guides[0].label_dx, guides[0].label_dy), (0.0, 0.0), "L-R stays centered");
        assert!(guides[3].label_dx.abs() < 1e-3, "vertical front guide should slide along itself");
        assert!(
            guides[3].label_dy >= 6.0,
            "vertical front guide should shift just below L-R, got {}",
            guides[3].label_dy
        );
        assert_no_overlaps(&guides, &markers, 100.0, true);
    }

    #[test]
    fn marker_pills_avoid_each_other_and_wall_guides() {
        let room = RoomDims::new(4.5, 6.0, 2.6);
        let mut guides = vec![guide(2.25, 0.0, 2.25, 3.2, "3.20 m", 0, 0)];
        let mut markers = vec![marker(2.25, 1.35, 2, "Try here (+4)"), marker(2.35, 1.35, 1, "Best seat")];
        layout_pills(&mut guides, &mut markers, 100.0, room, true);
        assert_no_overlaps(&guides, &markers, 100.0, true);
    }

    #[test]
    fn crowded_zoomed_out_cluster_still_has_zero_overlaps() {
        let room = RoomDims::new(3.0, 3.5, 2.4);
        let mut guides = vec![
            guide(1.0, 1.0, 2.0, 1.0, "1.00 m · 50°", 1, 1),
            guide(1.0, 1.0, 1.5, 1.8, "0.94 m · blocked", 1, 2),
            guide(2.0, 1.0, 1.5, 1.8, "0.94 m · blocked", 1, 3),
            guide(1.0, 1.0, 1.5, 1.8, "L blocked by the sofa", 2, 0),
            guide(2.0, 1.0, 1.5, 1.8, "R blocked by the coffee table", 2, 0),
            guide(1.5, 0.0, 1.5, 1.8, "1.80 m", 0, 0),
            guide(0.0, 1.8, 1.5, 1.8, "1.50 m", 0, 0),
            guide(1.5, 1.8, 1.5, 3.5, "1.70 m", 0, 0),
        ];
        let mut markers = vec![marker(1.5, 1.5, 2, "Try here (+6)"), marker(1.55, 1.52, 1, "Best seat")];
        guides[0].locked = true;
        layout_pills(&mut guides, &mut markers, 35.0, room, true);
        assert_no_overlaps(&guides, &markers, 35.0, true);
    }
}
