use super::render::{
    build_wave_field, fill_gaps, image_size, percentile_range, percentile_sorted, render_heatmap,
    render_quality_values_with_palette, sample_bicubic, CVD_HI, CVD_LO, CVD_MID, FREQ_LO, QUALITY_HI, QUALITY_LO,
    QUALITY_MID,
};
use super::render_resample::{eval_oklab_ramp, resample_bicubic_f32, BicubicTaps};
use sph_core::planner::{Heatmap, MapKind};

#[test]
fn quickselect_percentile_range_matches_full_sort() {
    for n in 1..=25 {
        let vals: Vec<f64> = (0..n).map(|i| ((i * 37) % 29) as f64 / 29.0).collect();
        let mut sorted = vals.clone();
        sorted.sort_by(f64::total_cmp);
        let expected = (percentile_sorted(&sorted, 0.05), percentile_sorted(&sorted, 0.95));
        let got = percentile_range(&vals).unwrap();
        assert!((got.0 - expected.0).abs() < 1e-12, "n={n}: lo {got:?} vs {expected:?}");
        assert!((got.1 - expected.1).abs() < 1e-12, "n={n}: hi {got:?} vs {expected:?}");
    }
    assert!(percentile_range(&[f64::NAN, f64::INFINITY]).is_none());
}

#[test]
fn separable_bicubic_matches_2d_reference() {
    let (nx, ny) = (8, 6);
    let src: Vec<f64> = (0..nx * ny).map(|i| ((i as f64) * 0.37).sin() + ((i as f64) * 0.13).cos()).collect();
    let (w, h) = (32, 24);
    let taps_x = BicubicTaps::new(nx, w);
    let taps_y = BicubicTaps::new(ny, h);
    let mut horiz = Vec::new();
    let mut out = vec![0.0_f32; w * h];
    resample_bicubic_f32(&src, nx, ny, &taps_x, &taps_y, &mut horiz, &mut out);

    for y in 0..h {
        let fy = (y as f64 + 0.5) / h as f64 * ny as f64 - 0.5;
        for x in 0..w {
            let fx = (x as f64 + 0.5) / w as f64 * nx as f64 - 0.5;
            let ref_v = sample_bicubic(&src, nx, ny, fx, fy);
            assert!((out[y * w + x] as f64 - ref_v).abs() < 1e-4, "mismatch at ({x},{y})");
        }
    }
}

#[test]
fn bfs_fill_gaps_fills_large_cutout_and_handles_edge_cases() {
    let (nx, ny) = (10, 10);
    let mut values = vec![1.0; nx * ny];
    for j in 5..10 {
        for i in 5..10 {
            values[j * nx + i] = f64::NAN;
        }
    }
    let filled = fill_gaps(&values, nx, ny).expect("filled");
    assert!(filled.iter().all(|v| v.is_finite() && (*v - 1.0).abs() < 1e-12));
    assert!(fill_gaps(&[f64::NAN; 16], 4, 4).is_none());
    assert!(fill_gaps(&[1.0; 3], 2, 2).is_none());
    assert!(fill_gaps(&[1.0; 4], usize::MAX, 2).is_none());
    assert!(fill_gaps(&[], 0, 4).is_none());
}

#[test]
fn oklab_ramp_preserves_stops_and_frequency_interpolates_nodal_null() {
    assert_eq!(eval_oklab_ramp(0.0, QUALITY_LO, QUALITY_MID, QUALITY_HI), QUALITY_LO);
    assert_eq!(eval_oklab_ramp(0.5, QUALITY_LO, QUALITY_MID, QUALITY_HI), QUALITY_MID);
    assert_eq!(eval_oklab_ramp(1.0, QUALITY_LO, QUALITY_MID, QUALITY_HI), QUALITY_HI);
    assert_eq!(eval_oklab_ramp(0.0, CVD_LO, CVD_MID, CVD_HI), CVD_LO);
    assert_eq!(eval_oklab_ramp(0.5, CVD_LO, CVD_MID, CVD_HI), CVD_MID);
    assert_eq!(eval_oklab_ramp(1.0, CVD_LO, CVD_MID, CVD_HI), CVD_HI);

    assert_eq!(image_size(10, 20, 420), (70, 140));

    // Equal-amplitude opposite-phase cells must create a deep blue nodal null at the midpoint,
    // not a transparent 0 dB hole from bilinear dB averaging.
    let hm = Heatmap {
        kind: MapKind::Frequency { hz: 60.0 },
        nx: 4,
        ny: 2,
        values: vec![6.0; 8],
        phase: Some(vec![
            0.0,
            0.0,
            std::f64::consts::PI,
            std::f64::consts::PI,
            0.0,
            0.0,
            std::f64::consts::PI,
            std::f64::consts::PI,
        ]),
        best: None,
        current: None,
    };
    let rendered = render_heatmap(&hm, true);
    let w = rendered.buffer.width() as usize;
    let mid_px = rendered.buffer.as_slice()[w / 2];
    assert_eq!((mid_px.r, mid_px.g, mid_px.b), FREQ_LO, "expected deep null (blue) at phase reversal");
    assert!(mid_px.a > 120, "expected strong null opacity, got {}", mid_px.a);
    assert!(build_wave_field(&hm, 16, 8).is_some());
}

#[test]
fn cvd_contour_ink_adapts_to_dark_vs_light_theme() {
    let (nx, ny) = (16, 4);
    let vals: Vec<f64> = (0..ny).flat_map(|_| (0..nx).map(|i| i as f64 / (nx - 1) as f64)).collect();
    let lum = |p: slint::Rgba8Pixel| 0.2126 * p.r as f32 + 0.7152 * p.g as f32 + 0.0722 * p.b as f32;

    let dark = render_quality_values_with_palette(&vals, nx, ny, true, true);
    let light = render_quality_values_with_palette(&vals, nx, ny, false, true);
    let w = dark.buffer.width() as usize;
    let row = dark.buffer.height() as usize / 2;
    let dark_row = &dark.buffer.as_slice()[row * w..(row + 1) * w];
    let light_row = &light.buffer.as_slice()[row * w..(row + 1) * w];
    // Around t = 0.20 in the deep-indigo/slate zone, dark theme uses pale ink (brighter than
    // neighboring pixels) while light theme uses dark ink (darker than neighboring pixels).
    let lo_band = &dark_row[(w * 15 / 100)..(w * 28 / 100)];
    let dark_peak = lo_band.iter().map(|&p| lum(p)).fold(0.0_f32, f32::max);
    let dark_neighbor = lum(lo_band[0]);
    assert!(dark_peak > dark_neighbor + 10.0, "dark CVD contour should brighten over indigo");

    let lo_band_l = &light_row[(w * 15 / 100)..(w * 28 / 100)];
    let light_min = lo_band_l.iter().map(|&p| lum(p)).fold(f32::INFINITY, f32::min);
    let light_neighbor = lum(lo_band_l[0]);
    assert!(light_min < light_neighbor - 10.0, "light CVD contour should darken over white-backed indigo");
}

#[test]
fn degenerate_and_out_of_range_maps_do_not_panic_or_invert() {
    // Overflow dimensions.
    let ovf = Heatmap {
        kind: MapKind::Seat,
        nx: usize::MAX,
        ny: 2,
        values: vec![0.5; 4],
        phase: None,
        best: None,
        current: None,
    };
    assert!(!render_heatmap(&ovf, true).ramp.has_data);

    // 1x1 grid.
    let one = Heatmap { kind: MapKind::Seat, nx: 1, ny: 1, values: vec![0.5], phase: None, best: None, current: None };
    let r1 = render_heatmap(&one, true);
    assert!(r1.ramp.has_data && r1.buffer.width() == 16 && r1.buffer.height() == 16);

    // Uniform out-of-range Clarity maps (+12 dB -> green, -12 dB -> red).
    let clear = Heatmap {
        kind: MapKind::Clarity,
        nx: 4,
        ny: 4,
        values: vec![12.0; 16],
        phase: None,
        best: None,
        current: None,
    };
    let px_hi = render_heatmap(&clear, true).buffer.as_slice()[0];
    assert_eq!((px_hi.r, px_hi.g, px_hi.b), QUALITY_HI);

    let muddy = Heatmap { values: vec![-12.0; 16], ..clear };
    let px_lo = render_heatmap(&muddy, true).buffer.as_slice()[0];
    assert_eq!((px_lo.r, px_lo.g, px_lo.b), QUALITY_LO);

    // Extreme finite values must not produce NaN.
    let huge = Heatmap {
        kind: MapKind::Seat,
        nx: 4,
        ny: 4,
        values: (0..16).map(|i| if i % 2 == 0 { -1e300 } else { 1e300 }).collect(),
        phase: None,
        best: None,
        current: None,
    };
    assert!(render_heatmap(&huge, true).ramp.has_data);

    // Standing wave with all-NaN phase or short phase slice.
    let nan_phase = Heatmap {
        kind: MapKind::Frequency { hz: 50.0 },
        nx: 4,
        ny: 4,
        values: vec![6.0; 16],
        phase: Some(vec![f64::NAN; 16]),
        best: None,
        current: None,
    };
    assert!(!render_heatmap(&nan_phase, true).ramp.has_data);

    let short_phase = Heatmap { phase: Some(vec![0.0; 2]), ..nan_phase };
    assert!(render_heatmap(&short_phase, true).ramp.has_data);

    // All-NEG_INFINITY standing wave returns empty without panicking.
    let neg_inf = Heatmap { values: vec![f64::NEG_INFINITY; 16], phase: Some(vec![0.0; 16]), ..short_phase };
    assert!(!render_heatmap(&neg_inf, true).ramp.has_data);
}
