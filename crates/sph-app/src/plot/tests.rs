use super::delta::{delta_axes, delta_summary_line, interp_on_grid};
use super::measure::colormap;
use super::probe::{dynamic_y_ticks, range_mean, PROBE_MISSING, PROBE_SAMPLES};
use super::*;

#[test]
fn nice_steps() {
    assert_eq!(nice_step(10.0, 5.0), 2.0);
    assert_eq!(nice_step(300.0, 6.0), 50.0);
    assert_eq!(nice_step(4.4, 6.0), 1.0);
}

#[test]
fn colormap_ends() {
    assert_eq!(colormap(0.0), (8, 6, 28));
    assert_eq!(colormap(2.0), (252, 250, 190));
}

#[test]
fn delta_helpers_compute_exact_difference_and_symmetric_axes() {
    let grid = vec![20.0, 50.0, 100.0, 200.0, 500.0];
    let a = [-10.0, -4.0, -8.0, -12.0, -6.0];
    let b = vec![-10.0, -10.0, -5.0, -12.0, -6.0];
    let interp = interp_on_grid(&grid, &b, &grid);
    assert_eq!(interp, b);
    let delta: Vec<f64> = a.iter().zip(&interp).map(|(x, y)| x - y).collect();
    assert!((delta[1] - 6.0).abs() < 1e-9);
    assert!((delta[2] - (-3.0)).abs() < 1e-9);

    let (axes, step) = delta_axes(View::Bass, &[(&grid, &delta)]);
    assert_eq!(axes.top, 10.0);
    assert_eq!(axes.bottom, -10.0);
    assert_eq!(step, 5.0);

    let (pos, neg) = axes.zero_fills(&grid, &delta);
    assert!(!pos.is_empty());
    assert!(!neg.is_empty());

    let dashed = axes.dashed_path(&grid, &delta, 12.0, 9.0);
    assert!(dashed.contains("M ") && dashed.contains("L "));

    let summary = delta_summary_line("L", &grid, &delta, 20.0, 500.0);
    assert!(summary.contains("+6.0 dB @ 50 Hz"), "{summary}");
    assert!(summary.contains("-3.0 dB @ 100 Hz"), "{summary}");
}

#[test]
fn bass_breakdown_plots_generate_overlay_impact_and_phase() {
    use sph_core::planner::{Layout, LayoutPreset, PlannerBassContext, SpeakerKind};
    use sph_core::room::RoomDims;

    let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoTwoSubs);
    for sp in &mut lay.speakers {
        if !sp.role.is_sub() {
            sp.kind = SpeakerKind::Tower;
        }
    }
    let ctx = PlannerBassContext::new(&lay).unwrap();
    let bd = ctx.evaluate(&[], None);

    let ov = build_bass_overlay(
        &bd,
        &BassOverlayOptions {
            focused: Some(3),
            show_target: true,
            show_power_sum: true,
            show_baseline: true,
            dark: true,
            f_max_hz: 250.0,
        },
    );
    assert_eq!(ov.y_unit, "dB");
    assert!(ov.curves.len() >= 6, "expected band, target, crossover, power sum, components, final sum");
    assert!(ov.legend.iter().any(|l| l.label.as_str() == "Final sum"));
    assert!(ov.legend.iter().any(|l| l.label.as_str() == "Without Sub 2"));

    let (imp_all, cap_all) = build_bass_impact(&bd, ImpactPlotMode::ComponentImpact, None, 250.0);
    assert_eq!(imp_all.y_unit, "Δ dB");
    assert!(!cap_all.is_empty());
    assert!(imp_all.legend.iter().any(|l| l.label.as_str() == "Δ Sub 1"));
    assert!(imp_all.legend.iter().any(|l| l.label.as_str() == "Δ Sub 2"));

    let (imp_one, cap_one) = build_bass_impact(&bd, ImpactPlotMode::ComponentImpact, Some(3), 250.0);
    assert!(cap_one.contains("Sub 2"));
    assert!(imp_one.legend.iter().any(|l| l.label.as_str() == "Δ Sub 2"));

    let (interf, cap_interf) = build_bass_impact(&bd, ImpactPlotMode::Interference, None, 250.0);
    assert!(cap_interf.contains("Coherent"));
    assert!(interf.legend.iter().any(|l| l.label.as_str() == "Coherent − Power"));

    let ph = build_bass_phase(&bd, Some(3), 250.0);
    assert_eq!(ph.y_unit, "°");
    assert_eq!(ph.y_top, 180.0);
    assert_eq!(ph.y_bottom, -180.0);
    assert!(ph.legend.iter().any(|l| l.label.as_str() == "φ Sub 2"));

    // Verify interactive hover-snap samples and auto-delta are attached.
    use slint::Model;
    let sum_curve = ov.curves.iter().find(|c| c.label.as_str() == "Final sum").expect("Final sum curve");
    assert_eq!(sum_curve.role, 1);
    assert_eq!(sum_curve.samples.row_count(), PROBE_SAMPLES);
    assert_eq!(sum_curve.delta_samples.row_count(), PROBE_SAMPLES);
    assert_eq!(sum_curve.delta_ref.as_str(), "T");

    let target_curve = ov.curves.iter().find(|c| c.label.as_str() == "Target (T)").expect("Target (T) curve");
    assert_eq!(target_curve.role, 2);
    assert_eq!(target_curve.samples.row_count(), PROBE_SAMPLES);
    // Delta at midpoint equals Final sum − Target.
    let mid = PROBE_SAMPLES / 2;
    let expected = sum_curve.samples.row_data(mid).unwrap() - target_curve.samples.row_data(mid).unwrap();
    let got = sum_curve.delta_samples.row_data(mid).unwrap();
    assert!((got - expected).abs() < 1e-4, "expected {expected}, got {got}");
}

#[test]
fn probe_sampling_interpolates_log_frequency_delta_and_phase_wrap() {
    let grid = vec![20.0, 100.0, 500.0];
    let vals = vec![0.0, 10.0, 20.0];
    let s = sample_log_grid(20.0, 500.0, &grid, &vals);
    assert_eq!(s.len(), PROBE_SAMPLES);
    assert!((s[0] - 0.0).abs() < 1e-3);
    assert!((s[PROBE_SAMPLES - 1] - 20.0).abs() < 1e-3);

    // Out-of-range / NaN propagates PROBE_MISSING through sample_delta.
    let pairs = vec![(50.0, 4.0), (200.0, 8.0)];
    let p = sample_log_pairs(20.0, 500.0, &pairs);
    assert_eq!(p[0], PROBE_MISSING);
    assert_eq!(p[PROBE_SAMPLES - 1], PROBE_MISSING);
    let d = sample_delta(&s, &p);
    assert_eq!(d[0], PROBE_MISSING);
    assert!(d[PROBE_SAMPLES / 2] > -9999.0);

    // Phase wrapping across ±180° stays near ±180° rather than passing through 0°.
    let ph = sample_log_phase(20.0, 200.0, &[20.0, 200.0], &[170.0, -170.0]);
    let mid = ph[PROBE_SAMPLES / 2];
    assert!(mid.abs() > 165.0, "expected wrapped phase near ±180°, got {mid}");

    // Range mean averages valid samples, ignores PROBE_MISSING, and handles reversed bounds.
    let model = slint::ModelRc::new(slint::VecModel::from(vec![PROBE_MISSING, 2.0, 4.0, 6.0, PROBE_MISSING]));
    assert!((range_mean(&model, 0.0, 1.0, false) - 4.0).abs() < 1e-4);
    assert!((range_mean(&model, 0.75, 0.25, false) - 4.0).abs() < 1e-4);
    assert_eq!(range_mean(&model, 0.0, 0.0, false), PROBE_MISSING);

    // Circular phase mean across ±180° stays near ±180° instead of averaging to 0°.
    let ph_model = slint::ModelRc::new(slint::VecModel::from(vec![175.0, -175.0]));
    assert!(range_mean(&ph_model, 0.0, 1.0, true).abs() > 179.0);
}

#[test]
fn dynamic_y_ticks_formats_db_and_delta_db_cleanly() {
    use slint::Model;

    // Standard dB range (−5..−35 dB -> 30 dB span, step = 5 dB).
    let db = dynamic_y_ticks(-5.0, -35.0, "dB");
    let labels: Vec<String> = (0..db.row_count()).map(|i| db.row_data(i).unwrap().label.to_string()).collect();
    assert_eq!(labels, vec!["-5", "-10", "-15", "-20", "-25", "-30", "-35"]);
    assert!((db.row_data(0).unwrap().pos - 0.0).abs() < 1e-5);
    assert!((db.row_data(db.row_count() - 1).unwrap().pos - 1.0).abs() < 1e-5);

    // Signed Δ dB range (+10..−10 dB -> step = 5 dB, unsigned 0).
    let delta = dynamic_y_ticks(10.0, -10.0, "Δ dB");
    let dlabels: Vec<String> = (0..delta.row_count()).map(|i| delta.row_data(i).unwrap().label.to_string()).collect();
    assert_eq!(dlabels, vec!["+10", "+5", "0", "-5", "-10"]);

    // Degenerate / inverted span returns empty model.
    assert_eq!(dynamic_y_ticks(0.0, 0.0, "dB").row_count(), 0);
    assert_eq!(dynamic_y_ticks(-10.0, 10.0, "dB").row_count(), 0);
}

#[test]
fn rating_limit_markers_draw_only_for_in_range_custom_limits() {
    use sph_core::freq_limits::RatingFreqLimits;

    let empty = || PlotData {
        curves: Vec::new(),
        grid: String::new(),
        x_ticks: Vec::new(),
        y_ticks: Vec::new(),
        legend: Vec::new(),
        log_f_min: 20.0_f64.log10() as f32,
        log_f_max: 500.0_f64.log10() as f32,
        y_top: 0.0,
        y_bottom: -40.0,
        y_unit: "dB",
        heatmap: None,
    };

    // Auto adds nothing.
    let mut p_auto = empty();
    add_rating_limit_markers(&mut p_auto, (20.0, 500.0), RatingFreqLimits::default());
    assert!(p_auto.curves.is_empty());
    assert!(p_auto.legend.is_empty());

    // 50 Hz low limit adds 1 dashed line + 1 legend item inside 20..500 Hz.
    let mut p_50 = empty();
    add_rating_limit_markers(&mut p_50, (20.0, 500.0), RatingFreqLimits::new(Some(50.0), None));
    assert_eq!(p_50.curves.len(), 1);
    assert_eq!(p_50.legend.len(), 1);
    assert!(p_50.legend[0].label.as_str().contains("50 Hz"));

    // Both 50 Hz and 200 Hz inside 20..500 Hz add 2 lines + 1 combined legend item.
    let mut p_both = empty();
    add_rating_limit_markers(&mut p_both, (20.0, 500.0), RatingFreqLimits::new(Some(50.0), Some(200.0)));
    assert_eq!(p_both.curves.len(), 2);
    assert_eq!(p_both.legend.len(), 1);

    // Limits strictly outside 20..500 Hz add nothing.
    let mut p_out = empty();
    add_rating_limit_markers(&mut p_out, (20.0, 500.0), RatingFreqLimits::new(None, Some(10_000.0)));
    assert!(p_out.curves.is_empty());
    assert!(p_out.legend.is_empty());
}
