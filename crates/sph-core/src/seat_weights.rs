//! Multi-seat bass averaging weights, presets, and proportional percentage editing.
//!
//! Seat index order matches `planner::area_offsets`:
//! - `0`: Center (main listening seat)
//! - `1`: Left (`sideL`, listener's left)
//! - `2`: Right (`sideR`, listener's right)
//! - `3`: Far Left (`farL`, 5-seat mode)
//! - `4`: Far Right (`farR`, 5-seat mode)

/// Default equal relative weights for up to 5 listening seats.
pub const DEFAULT_SEAT_WEIGHTS: [f64; 5] = [1.0; 5];

/// Number of active listening positions for `Layout::area` (`0 => 1`, `1 => 3`, `2 => 5`).
#[inline]
pub const fn seat_count(area: u8) -> usize {
    match area {
        0 => 1,
        1 => 3,
        _ => 5,
    }
}

/// Normalize the first `n_pts` entries of `raw` so they are non-negative and sum to `1.0`.
/// Entries at `n_pts..5` are set to `0.0`. Falls back to equal weights if all active entries are 0.
pub fn normalize(raw: [f64; 5], n_pts: usize) -> [f64; 5] {
    let n = n_pts.clamp(1, 5);
    let mut out = [0.0; 5];
    let mut sum = 0.0;
    for i in 0..n {
        let v = if raw[i].is_finite() && raw[i] > 0.0 { raw[i] } else { 0.0 };
        out[i] = v;
        sum += v;
    }
    if sum > 1e-9 {
        let inv = 1.0 / sum;
        for w in &mut out[..n] {
            *w *= inv;
        }
    } else {
        let inv = 1.0 / n as f64;
        for w in &mut out[..n] {
            *w = inv;
        }
    }
    out
}

/// Preset weights for `area` (`preset`: `0` Equal, `1` Center 50% / 40%, `2` Center 60% / 50%).
pub fn preset_weights(area: u8, preset: usize) -> [f64; 5] {
    match (area, preset) {
        (1, 1) => [0.50, 0.25, 0.25, 0.0, 0.0],
        (1, 2) => [0.60, 0.20, 0.20, 0.0, 0.0],
        (2, 1) => [0.40, 0.20, 0.20, 0.10, 0.10],
        (2, 2) => [0.50, 0.15, 0.15, 0.10, 0.10],
        _ => DEFAULT_SEAT_WEIGHTS,
    }
}

/// Detect which preset matches `raw` for `area`: `0` Equal, `1` preset 1, `2` preset 2, `3` Custom.
pub fn detect_preset(raw: [f64; 5], area: u8) -> usize {
    let n = seat_count(area);
    let cur = normalize(raw, n);
    for p in 0..3 {
        let target = normalize(preset_weights(area, p), n);
        if (0..n).all(|i| (cur[i] - target[i]).abs() < 0.008) {
            return p;
        }
    }
    3
}

/// Whether all active seats for `area` have effectively equal weights.
pub fn is_equal(raw: [f64; 5], area: u8) -> bool {
    detect_preset(raw, area) == 0
}

/// Update one active seat's percentage (`0..=100`) and rescale the remaining active seats
/// proportionally so the total stays exactly `100%`.
pub fn set_seat_percent(raw: [f64; 5], area: u8, seat_idx: usize, pct: f64) -> [f64; 5] {
    let n = seat_count(area);
    if seat_idx >= n || !pct.is_finite() {
        return raw;
    }
    let mut cur = normalize(raw, n);
    let target = (pct.clamp(0.0, 100.0)) / 100.0;
    let rem = (1.0 - target).max(0.0);
    let other_sum: f64 = (0..n).filter(|&i| i != seat_idx).map(|i| cur[i]).sum();
    cur[seat_idx] = target;
    if n > 1 {
        if other_sum > 1e-9 {
            let scale = rem / other_sum;
            for (i, w) in cur[..n].iter_mut().enumerate() {
                if i != seat_idx {
                    *w *= scale;
                }
            }
        } else {
            let share = rem / (n - 1) as f64;
            for (i, w) in cur[..n].iter_mut().enumerate() {
                if i != seat_idx {
                    *w = share;
                }
            }
        }
    }
    // Preserve inactive slots as equal fallback if user later expands 3 -> 5 seats.
    for w in &mut cur[n..5] {
        *w = 0.10;
    }
    cur
}

/// Spatial left-to-right seat order and short labels for UI display.
pub fn spatial_order(area: u8) -> &'static [(usize, &'static str)] {
    match area {
        0 => &[(0, "Center")],
        1 => &[(1, "Left"), (0, "Center"), (2, "Right")],
        _ => &[(3, "Far L"), (1, "Left"), (0, "Center"), (2, "Right"), (4, "Far R")],
    }
}

/// Rounded integer percentages (summing to 100 via largest-remainder rounding) for active seats,
/// indexed by canonical seat index `0..5`.
pub fn rounded_percents(raw: [f64; 5], area: u8) -> [i32; 5] {
    let n = seat_count(area);
    let w = normalize(raw, n);
    let mut floors = [0i32; 5];
    let mut rems = [(0.0f64, 0usize); 5];
    let mut total = 0i32;
    for i in 0..n {
        let exact = w[i] * 100.0;
        let fl = exact.floor() as i32;
        floors[i] = fl;
        total += fl;
        rems[i] = (exact - fl as f64, i);
    }
    let mut leftover = (100 - total).max(0) as usize;
    let active_rems = &mut rems[..n];
    active_rems.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for &(_, idx) in active_rems.iter() {
        if leftover == 0 {
            break;
        }
        floors[idx] += 1;
        leftover -= 1;
    }
    floors
}

/// Compact human-readable summary of multi-seat weighting for captions and labels.
pub fn summary_text(raw: [f64; 5], area: u8) -> String {
    let n = seat_count(area);
    if n <= 1 {
        return "seat".to_string();
    }
    if is_equal(raw, area) {
        return format!("{n} seats avg");
    }
    let pct = rounded_percents(raw, area);
    if n == 3 {
        format!("3 seats · C {}% / L {}% / R {}%", pct[0], pct[1], pct[2])
    } else {
        format!("5 seats · {}/{}/{}/{}/{}%", pct[3], pct[1], pct[0], pct[2], pct[4])
    }
}

/// Reliability-weighted RMS spread (dB) across per-seat curves over `range`.
/// Reproduces the exact unbiased sample standard deviation when weights are uniform; returns
/// `None` when fewer than two seats have positive weight.
pub fn weighted_spread_db<const N: usize>(
    point_curves: &[[f64; N]],
    seat_weights: &[f64],
    range: std::ops::Range<usize>,
) -> Option<f64> {
    if point_curves.len() < 2 {
        return None;
    }
    let mut w_sum = 0.0;
    let mut w_sq = 0.0;
    let fallback = 1.0 / point_curves.len() as f64;
    for i in 0..point_curves.len() {
        let wi = seat_weights.get(i).copied().unwrap_or(fallback).max(0.0);
        w_sum += wi;
        w_sq += wi * wi;
    }
    if w_sum <= 1e-12 {
        return None;
    }
    let inv_w = 1.0 / w_sum;
    let denom = 1.0 - w_sq * inv_w * inv_w;
    if denom <= 1e-6 {
        return None;
    }
    let mut var_sum = 0.0;
    let n_f = (range.end - range.start).max(1) as f64;
    for i in range {
        let mut mean = 0.0;
        for (pi, c) in point_curves.iter().enumerate() {
            mean += seat_weights.get(pi).copied().unwrap_or(fallback).max(0.0) * inv_w * c[i];
        }
        let mut sq = 0.0;
        for (pi, c) in point_curves.iter().enumerate() {
            let wi = seat_weights.get(pi).copied().unwrap_or(fallback).max(0.0) * inv_w;
            let d = c[i] - mean;
            sq += wi * d * d;
        }
        var_sum += sq / denom;
    }
    Some((var_sum / n_f).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner::{analyze, Layout, LayoutPreset, PlannerBassContext};
    use crate::room::RoomDims;

    #[test]
    fn presets_and_proportional_percent_editing_work() {
        let eq = DEFAULT_SEAT_WEIGHTS;
        assert_eq!(detect_preset(eq, 1), 0);
        assert!(is_equal(eq, 1));
        assert_eq!(rounded_percents(eq, 1)[..3], [34, 33, 33]);

        // Starting from equal 3-seat and entering 50% for center yields exact 50/25/25%.
        let w50 = set_seat_percent(eq, 1, 0, 50.0);
        assert_eq!(detect_preset(w50, 1), 1);
        assert_eq!(rounded_percents(w50, 1)[..3], [50, 25, 25]);
        assert_eq!(summary_text(w50, 1), "3 seats · C 50% / L 25% / R 25%");

        // Asymmetric editing preserves sum = 100%.
        let asym = set_seat_percent(w50, 1, 1, 40.0);
        let pct = rounded_percents(asym, 1);
        assert_eq!(pct[1], 40);
        assert_eq!(pct[0] + pct[1] + pct[2], 100);
        assert_eq!(detect_preset(asym, 1), 3);

        // 5-seat presets round cleanly to 100%.
        for p in 0..3 {
            let wp = preset_weights(2, p);
            let rp = rounded_percents(wp, 2);
            assert_eq!(rp.iter().sum::<i32>(), 100);
            assert_eq!(detect_preset(wp, 2), p);
        }
    }

    #[test]
    fn weighted_spread_matches_unbiased_std_and_handles_single_weighted_seat() {
        let curves = [[0.0, 2.0, -2.0], [3.0, 5.0, 1.0], [-3.0, -1.0, -5.0]];
        let eq = normalize(DEFAULT_SEAT_WEIGHTS, 3);
        let s = weighted_spread_db(&curves, &eq[..3], 0..3).unwrap();
        // Values at each bin are (-3, 0, +3) shifted -> unbiased sample std is 3.0 dB.
        assert!((s - 3.0).abs() < 1e-9, "got {s}");
        // 100% on one seat => no multi-seat spread.
        assert!(weighted_spread_db(&curves, &[1.0, 0.0, 0.0], 0..3).is_none());
    }

    #[test]
    fn analyze_and_bass_context_respect_seat_weights_and_return_component_curves() {
        let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoTwoSubs);
        lay.area = 1; // 3 seats
                      // Shift seat slightly off-centre so L, Center, R see distinct bass curves.
        lay.seat.x = 1.85;

        lay.seat_weights = preset_weights(1, 0); // Equal 33/33/33
        let a_eq = analyze(&lay);
        assert_eq!(a_eq.bass_components.len(), 4);
        assert!(a_eq.seat_spread.is_some());

        lay.seat_weights = preset_weights(1, 1); // 50/25/25
        let a_50 = analyze(&lay);

        lay.seat_weights = [1.0, 0.0, 0.0, 0.0, 0.0]; // 100% center
        let a_c = analyze(&lay);
        assert!(a_c.seat_spread.is_none());
        assert!(a_c.scores.consistency.is_none());

        // Weighted 50/25/25 curve must differ from both equal-average and 100%-center.
        let diff_eq: f64 = a_50.curve.iter().zip(&a_eq.curve).map(|(a, b)| (a.1 - b.1).abs()).fold(0.0, f64::max);
        let diff_c: f64 = a_50.curve.iter().zip(&a_c.curve).map(|(a, b)| (a.1 - b.1).abs()).fold(0.0, f64::max);
        assert!(diff_eq > 0.05 && diff_c > 0.05, "diff_eq={diff_eq:.3}, diff_c={diff_c:.3}");

        // PlannerBassContext matches analyze() curve & per-component curves under 50/25/25 weighting.
        lay.seat_weights = preset_weights(1, 1);
        let a = analyze(&lay);
        let ctx = PlannerBassContext::new(&lay).unwrap();
        let bd = ctx.evaluate(&[], None);
        assert!((bd.roughness_db - a.scores.rough_db).abs() < 0.05);
        assert_eq!(bd.components.len(), a.bass_components.len());
        for (bc, pc) in bd.components.iter().zip(&a.bass_components) {
            assert_eq!(bc.short_label, pc.short_label);
            let max_d = bc.curve_db.iter().zip(&pc.curve).map(|(&x, &(_, y))| (x - y).abs()).fold(0.0, f64::max);
            assert!(max_d < 1e-4, "component {} mismatch: {max_d}", bc.short_label);
        }

        // Legacy layout JSON without seat_weights defaults cleanly to equal weights.
        let legacy: Layout = serde_json::from_str(r#"{"area": 1}"#).unwrap();
        assert!(is_equal(legacy.seat_weights, legacy.area));
    }

    #[test]
    fn weighted_spread_returns_none_for_all_zero_weights() {
        assert_eq!(weighted_spread_db(&[[1.0, 2.0], [5.0, 6.0]], &[0.0, 0.0], 0..2), None);
    }
}
