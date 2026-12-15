//! General orthogonal floor decomposition & polygon tracing for rooms with multiple wall
//! notches (up to one per wall) and/or an L-corner cutout.

use super::{RoomDims, SlopeWall, WallNotch, MIN_CUTOUT_M, MIN_WING_M};

/// Collect sorted, deduplicated grid coordinates along X and Y from `[0, mw] × [0, ml]` and all
/// cutout rectangles.
fn grid_axes(mw: f64, ml: f64, cuts: &[[f64; 4]]) -> (Vec<f64>, Vec<f64>) {
    let mut xs = vec![0.0, mw];
    let mut ys = vec![0.0, ml];
    for &[x0, y0, x1, y1] in cuts {
        if x1 > x0 + 1e-6 && y1 > y0 + 1e-6 {
            xs.push(x0.clamp(0.0, mw));
            xs.push(x1.clamp(0.0, mw));
            ys.push(y0.clamp(0.0, ml));
            ys.push(y1.clamp(0.0, ml));
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    (xs, ys)
}

fn cell_inside(mx: f64, my: f64, cuts: &[[f64; 4]]) -> bool {
    !cuts.iter().any(|&[x0, y0, x1, y1]| mx > x0 && mx < x1 && my > y0 && my < y1)
}

/// Disjoint axis-aligned rectangles covering `[0, mw] × [0, ml] \ ⋃ cuts`, merged into minimal
/// horizontal then vertical strips.
pub(crate) fn grid_floor_rects(mw: f64, ml: f64, cuts: &[[f64; 4]]) -> Vec<[f64; 4]> {
    if cuts.is_empty() {
        return vec![[0.0, 0.0, mw, ml]];
    }
    let (xs, ys) = grid_axes(mw, ml, cuts);
    let nx = xs.len().saturating_sub(1);
    let ny = ys.len().saturating_sub(1);
    let mut strips: Vec<[f64; 4]> = Vec::new();
    for j in 0..ny {
        let (y0, y1) = (ys[j], ys[j + 1]);
        let my = 0.5 * (y0 + y1);
        let mut run_start = None;
        for i in 0..nx {
            let mx = 0.5 * (xs[i] + xs[i + 1]);
            if cell_inside(mx, my, cuts) {
                run_start.get_or_insert(xs[i]);
            } else if let Some(x0) = run_start.take() {
                strips.push([x0, y0, xs[i], y1]);
            }
        }
        if let Some(x0) = run_start {
            strips.push([x0, y0, xs[nx], y1]);
        }
    }
    // Merge strips vertically when x0 and x1 match and y touches.
    let mut merged: Vec<[f64; 4]> = Vec::with_capacity(strips.len());
    for s in strips {
        if let Some(prev) = merged
            .iter_mut()
            .find(|p| (p[0] - s[0]).abs() < 1e-7 && (p[2] - s[2]).abs() < 1e-7 && (p[3] - s[1]).abs() < 1e-7)
        {
            prev[3] = s[3];
        } else {
            merged.push(s);
        }
    }
    merged
}

/// All maximal axis-aligned rectangles inside `[0, mw] × [0, ml] \ ⋃ cuts`.
pub(crate) fn grid_maximal_rects(mw: f64, ml: f64, cuts: &[[f64; 4]]) -> Vec<[f64; 4]> {
    if cuts.is_empty() {
        return vec![[0.0, 0.0, mw, ml]];
    }
    let (xs, ys) = grid_axes(mw, ml, cuts);
    let nx = xs.len().saturating_sub(1);
    let ny = ys.len().saturating_sub(1);
    let mut ok = vec![false; nx * ny];
    for j in 0..ny {
        let my = 0.5 * (ys[j] + ys[j + 1]);
        for i in 0..nx {
            let mx = 0.5 * (xs[i] + xs[i + 1]);
            ok[j * nx + i] = cell_inside(mx, my, cuts);
        }
    }
    let all_ok =
        |i0: usize, i1: usize, j0: usize, j1: usize| -> bool { (j0..=j1).all(|j| (i0..=i1).all(|i| ok[j * nx + i])) };
    let mut out = Vec::new();
    for j0 in 0..ny {
        for j1 in j0..ny {
            for i0 in 0..nx {
                for i1 in i0..nx {
                    if !all_ok(i0, i1, j0, j1) {
                        continue;
                    }
                    let exp_l = i0 > 0 && all_ok(i0 - 1, i0 - 1, j0, j1);
                    let exp_r = i1 + 1 < nx && all_ok(i1 + 1, i1 + 1, j0, j1);
                    let exp_u = j0 > 0 && all_ok(i0, i1, j0 - 1, j0 - 1);
                    let exp_d = j1 + 1 < ny && all_ok(i0, i1, j1 + 1, j1 + 1);
                    if !(exp_l || exp_r || exp_u || exp_d) {
                        out.push([xs[i0], ys[j0], xs[i1 + 1], ys[j1 + 1]]);
                    }
                }
            }
        }
    }
    out
}

/// Simple clockwise (screen coords: `+x` right, `+y` down) boundary polygon of
/// `[0, mw] × [0, ml] \ ⋃ cuts`, with collinear edges merged.
pub(crate) fn grid_floor_polygon(mw: f64, ml: f64, cuts: &[[f64; 4]]) -> Vec<[f64; 2]> {
    if cuts.is_empty() {
        return vec![[0.0, 0.0], [mw, 0.0], [mw, ml], [0.0, ml]];
    }
    let (xs, ys) = grid_axes(mw, ml, cuts);
    let nx = xs.len().saturating_sub(1);
    let ny = ys.len().saturating_sub(1);
    let mut ok = vec![false; nx * ny];
    for j in 0..ny {
        let my = 0.5 * (ys[j] + ys[j + 1]);
        for i in 0..nx {
            let mx = 0.5 * (xs[i] + xs[i + 1]);
            ok[j * nx + i] = cell_inside(mx, my, cuts);
        }
    }
    let is_in = |i: isize, j: isize| -> bool {
        if i < 0 || j < 0 || i as usize >= nx || j as usize >= ny {
            false
        } else {
            ok[j as usize * nx + i as usize]
        }
    };
    // Emit directed boundary edges in clockwise screen order (interior to the right of `p0 -> p1`
    // in screen coords, i.e. inward normal `(-dy, dx) / len`).
    let mut edges: Vec<((usize, usize), (usize, usize))> = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            if !ok[j * nx + i] {
                continue;
            }
            let (ii, jj) = (i as isize, j as isize);
            if !is_in(ii, jj - 1) {
                edges.push(((i, j), (i + 1, j)));
            }
            if !is_in(ii + 1, jj) {
                edges.push(((i + 1, j), (i + 1, j + 1)));
            }
            if !is_in(ii, jj + 1) {
                edges.push(((i + 1, j + 1), (i, j + 1)));
            }
            if !is_in(ii - 1, jj) {
                edges.push(((i, j + 1), (i, j)));
            }
        }
    }
    if edges.is_empty() {
        return vec![[0.0, 0.0], [mw, 0.0], [mw, ml], [0.0, ml]];
    }
    // Start at the top-leftmost vertex so polygon order matches legacy canonical output.
    let start_idx = edges.iter().enumerate().min_by_key(|&(_, &(a, _))| (a.1, a.0)).map_or(0, |(idx, _)| idx);
    let mut used = vec![false; edges.len()];
    let mut loop_pts: Vec<[f64; 2]> = Vec::with_capacity(edges.len());
    let mut cur_idx = start_idx;
    let start_v = edges[start_idx].0;
    loop {
        used[cur_idx] = true;
        let (a, b) = edges[cur_idx];
        loop_pts.push([xs[a.0], ys[a.1]]);
        if b == start_v {
            break;
        }
        // Prefer turning right (or straight) if multiple edges leave a pinch vertex.
        let dir = (b.0 as isize - a.0 as isize, b.1 as isize - a.1 as isize);
        let next = edges
            .iter()
            .enumerate()
            .filter(|&(k, &(u, _))| !used[k] && u == b)
            .min_by_key(|&(_, &(_, w))| {
                let nd = (w.0 as isize - b.0 as isize, w.1 as isize - b.1 as isize);
                // Priority: right turn (0), straight (1), left turn (2).
                let cross = dir.0 * nd.1 - dir.1 * nd.0;
                if cross > 0 {
                    0
                } else if cross == 0 {
                    1
                } else {
                    2
                }
            })
            .map(|(k, _)| k);
        match next {
            Some(k) => cur_idx = k,
            None => break,
        }
    }
    // Merge collinear consecutive vertices.
    let mut clean: Vec<[f64; 2]> = Vec::with_capacity(loop_pts.len());
    let n = loop_pts.len();
    for i in 0..n {
        let prev = loop_pts[(i + n - 1) % n];
        let cur = loop_pts[i];
        let next = loop_pts[(i + 1) % n];
        let cross = (cur[0] - prev[0]) * (next[1] - cur[1]) - (cur[1] - prev[1]) * (next[0] - cur[0]);
        if cross.abs() > 1e-9 {
            clean.push(cur);
        }
    }
    if clean.len() >= 3 {
        clean
    } else {
        vec![[0.0, 0.0], [mw, 0.0], [mw, ml], [0.0, ml]]
    }
}

/// Convert one `WallNotch` on `wall` inside main room `mw × ml` into `[x0, y0, x1, y1]`.
pub(crate) fn notch_rect_in_main(mw: f64, ml: f64, wall: SlopeWall, n: WallNotch) -> [f64; 4] {
    match wall {
        SlopeWall::Front => {
            let cx = 0.5 * mw + n.offset;
            [cx - 0.5 * n.width, 0.0, cx + 0.5 * n.width, n.depth]
        }
        SlopeWall::Back => {
            let cx = 0.5 * mw + n.offset;
            [cx - 0.5 * n.width, ml - n.depth, cx + 0.5 * n.width, ml]
        }
        SlopeWall::Left => {
            let cy = 0.5 * ml + n.offset;
            [0.0, cy - 0.5 * n.width, n.depth, cy + 0.5 * n.width]
        }
        SlopeWall::Right => {
            let cy = 0.5 * ml + n.offset;
            [mw - n.depth, cy - 0.5 * n.width, mw, cy + 0.5 * n.width]
        }
    }
}

/// Normalize a single `WallNotch` against main room dimensions `mw × ml`.
pub(crate) fn normalize_notch(mw: f64, ml: f64, wall: SlopeWall, n: WallNotch) -> WallNotch {
    let (along, perp) = match wall {
        SlopeWall::Front | SlopeWall::Back => (mw, ml),
        SlopeWall::Left | SlopeWall::Right => (ml, mw),
    };
    let max_nw = (along - 2.0 * MIN_WING_M).max(0.1);
    let max_nd = (perp - MIN_WING_M).max(0.1);
    let width = if n.width.is_finite() {
        n.width.clamp(MIN_CUTOUT_M.min(max_nw), max_nw)
    } else {
        (0.36 * along).clamp(MIN_CUTOUT_M.min(max_nw), max_nw)
    };
    let depth = if n.depth.is_finite() {
        n.depth.clamp(MIN_CUTOUT_M.min(max_nd), max_nd)
    } else {
        (0.36 * perp).clamp(MIN_CUTOUT_M.min(max_nd), max_nd)
    };
    let max_off = (0.5 * (along - width) - MIN_WING_M).max(0.0);
    let offset = if n.offset.is_finite() { n.offset.clamp(-max_off, max_off) } else { 0.0 };
    WallNotch { width, depth, offset }
}

/// Clamp opposing and adjacent wall notches so they never overlap or choke the room below
/// `MIN_WING_M`, keeping each notch valid in `[0, mw] × [0, ml]`.
pub(crate) fn resolve_notch_conflicts(mw: f64, ml: f64, l_cut: Option<[f64; 4]>, notches: &mut [Option<WallNotch>; 4]) {
    for wall in SlopeWall::ALL {
        if let Some(n) = notches[wall.index()] {
            notches[wall.index()] = Some(normalize_notch(mw, ml, wall, n));
        }
    }
    // Opposing wall pairs: sum of depths must leave at least MIN_WING_M between them.
    for (a, b, span) in [(SlopeWall::Front, SlopeWall::Back, ml), (SlopeWall::Left, SlopeWall::Right, mw)] {
        if let (Some(mut na), Some(mut nb)) = (notches[a.index()], notches[b.index()]) {
            let max_sum = (span - MIN_WING_M).max(0.2);
            if na.depth + nb.depth > max_sum {
                let scale = max_sum / (na.depth + nb.depth);
                let min_d = MIN_CUTOUT_M.min(0.5 * max_sum);
                let max_one = (max_sum - min_d).max(min_d);
                na.depth = (na.depth * scale).clamp(min_d, max_one);
                nb.depth = (max_sum - na.depth).clamp(min_d, max_one);
                notches[a.index()] = Some(na);
                notches[b.index()] = Some(nb);
            }
        }
    }
    // Keep notches clear of any L-shape cutout and of each other on perpendicular walls.
    let mut accepted: Vec<[f64; 4]> = l_cut.into_iter().collect();
    for wall in SlopeWall::ALL {
        let Some(mut n) = notches[wall.index()] else { continue };
        let gap = 0.20;
        for &other in &accepted {
            let r = notch_rect_in_main(mw, ml, wall, n);
            let overlap_x = r[0] < other[2] + gap && r[2] > other[0] - gap;
            let overlap_y = r[1] < other[3] + gap && r[3] > other[1] - gap;
            if !(overlap_x && overlap_y) {
                continue;
            }
            // Shrink depth first to clear the other cutout cleanly.
            let max_d = match wall {
                SlopeWall::Front => (other[1] - gap).max(0.0),
                SlopeWall::Back => (ml - other[3] - gap).max(0.0),
                SlopeWall::Left => (other[0] - gap).max(0.0),
                SlopeWall::Right => (mw - other[2] - gap).max(0.0),
            };
            if max_d >= MIN_CUTOUT_M {
                n.depth = n.depth.min(max_d);
            } else {
                // Other cutout touches this same wall; keep notch on the larger free stretch.
                let (along, o0, o1) = match wall {
                    SlopeWall::Front | SlopeWall::Back => (mw, other[0], other[2]),
                    SlopeWall::Left | SlopeWall::Right => (ml, other[1], other[3]),
                };
                let left_span = (o0 - MIN_WING_M - gap).max(0.0);
                let right_span = (along - o1 - MIN_WING_M - gap).max(0.0);
                let (s0, s1) =
                    if right_span >= left_span { (o1 + gap, along - MIN_WING_M) } else { (MIN_WING_M, o0 - gap) };
                if s1 - s0 >= MIN_CUTOUT_M {
                    n.width = n.width.min(s1 - s0);
                    let mid = 0.5 * along;
                    let lo_off = s0 + 0.5 * n.width - mid;
                    let hi_off = s1 - 0.5 * n.width - mid;
                    n.offset = if lo_off <= hi_off { n.offset.clamp(lo_off, hi_off) } else { 0.5 * (lo_off + hi_off) };
                } else {
                    notches[wall.index()] = None;
                    continue;
                }
            }
        }
        if notches[wall.index()].is_some() {
            let n = normalize_notch(mw, ml, wall, n);
            notches[wall.index()] = Some(n);
            accepted.push(notch_rect_in_main(mw, ml, wall, n));
        }
    }
}

/// All normalized cutout rectangles inside the main room `[0, mw] × [0, ml]` (L-corner + up to 4
/// wall notches), without bay shift.
pub(crate) fn main_cutout_rects(r: &RoomDims) -> Vec<[f64; 4]> {
    let [mx0, my0, mx1, my1] = r.main_box_raw();
    let (mw, ml) = ((mx1 - mx0).max(1e-3), (my1 - my0).max(1e-3));
    let mut out = Vec::new();
    if let super::Footprint::LShape { corner, cut_width: cw, cut_length: cl } = r.footprint {
        out.push(match corner {
            super::CutoutCorner::FrontLeft => [0.0, 0.0, cw, cl],
            super::CutoutCorner::FrontRight => [mw - cw, 0.0, mw, cl],
            super::CutoutCorner::BackLeft => [0.0, ml - cl, cw, ml],
            super::CutoutCorner::BackRight => [mw - cw, ml - cl, mw, ml],
        });
    }
    let notches = r.all_notches();
    for wall in SlopeWall::ALL {
        if let Some(n) = notches[wall.index()] {
            out.push(notch_rect_in_main(mw, ml, wall, n));
        }
    }
    out
}

/// Subtract multiple cutout intervals from a wall stretch `[lo, hi]`, returning all remaining
/// non-empty stretches longer than `min_len`.
pub(crate) fn subtract_wall_intervals(lo: f64, hi: f64, blocked: &[(f64, f64)], min_len: f64) -> Vec<(f64, f64)> {
    let mut spans = vec![(lo, hi)];
    for &(b0, b1) in blocked {
        let mut next = Vec::with_capacity(spans.len() + 1);
        for (s0, s1) in spans {
            if b1 <= s0 + 1e-7 || b0 >= s1 - 1e-7 {
                next.push((s0, s1));
            } else {
                if b0 > s0 + 1e-7 {
                    next.push((s0, b0.min(s1)));
                }
                if b1 < s1 - 1e-7 {
                    next.push((b1.max(s0), s1));
                }
            }
        }
        spans = next;
    }
    spans.into_iter().filter(|&(a, b)| b - a > min_len).collect()
}
