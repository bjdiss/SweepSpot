use super::delta::{delta_axes, delta_summary_line, interp_on_grid};
use super::measure::colormap;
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
}
