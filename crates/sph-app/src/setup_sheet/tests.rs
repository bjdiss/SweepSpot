//! Unit tests for Setup Sheet data assembly, tape-measure guides, vector SVG, HTML, and checklist export.

use super::export::{render_html, render_text_checklist};
use super::model::{build_setup_sheet, HexColor, MeasureSheetInfo, ReceiverSettingRow, SubSettingRow};
use super::svg::render_blueprint_svg;
use crate::planner_view::test_units;
use crate::planner_view::{format_move_delta_long, format_move_delta_short, PlannerSheetSource};
use sph_core::channels::Role;
use sph_core::planner::{analyze, Layout, ObjectKind, PlannedSpeaker, RoomObject};
use sph_core::room::{Point3, RoomDims};

fn sample_layout_with_treatment() -> Layout {
    let mut layout = Layout {
        room: RoomDims::new(4.0, 5.0, 2.5),
        seat: Point3::new(2.0, 3.4, 0.98),
        speakers: vec![
            PlannedSpeaker::new(Role::Left, Point3::new(0.85, 0.90, 0.98)),
            PlannedSpeaker::new(Role::Right, Point3::new(3.15, 0.90, 0.98)),
            PlannedSpeaker::new(Role::Sub, Point3::new(0.45, 2.40, 0.25)),
        ],
        ..Layout::default()
    };
    layout.set_speaker_name(0, "Main L <B&W> \"1\"");

    // Add 2 wall panels on left/right walls + 1 ceiling panel + 1 corner soffit trap + 1 disabled panel.
    let mut p_left = RoomObject::sized(ObjectKind::Panel10, 0.0, 1.40, 0.10, 0.60);
    p_left.air_gap = Some(0.05);
    let p_right = RoomObject::sized(ObjectKind::Panel10, 3.90, 1.40, 0.10, 0.60);
    let p_ceil = RoomObject::ceiling_panel(ObjectKind::Panel10, 2.0, 2.1, false);
    let bt = RoomObject::sized(ObjectKind::Soffit, 0.0, 0.0, 0.42, 0.42);
    let mut p_disabled = RoomObject::sized(ObjectKind::Panel5, 0.0, 2.80, 0.05, 0.60);
    p_disabled.disabled = true;
    layout.objects = vec![p_left, p_right, p_ceil, bt, p_disabled];
    layout
}

fn source_for(layout: Layout, compare_layout: Option<Layout>) -> PlannerSheetSource {
    let analysis = analyze(&layout);
    let compare_ref_overall = compare_layout.as_ref().map(|r| analyze(r).scores.overall);
    PlannerSheetSource {
        layout,
        analysis,
        acoustics: None,
        compare_name: compare_layout.as_ref().map(|_| "Before Auto-place".to_string()),
        compare_layout,
        compare_ref_overall,
    }
}

#[test]
fn setup_sheet_computes_nearest_walls_shopping_list_and_moves() {
    let _g = test_units::metric();
    let cur = sample_layout_with_treatment();
    let mut before = cur.clone();
    before.seat.y = 3.80; // moved 40 cm toward front wall
    before.speakers[0].pos.x = 0.65; // moved 20 cm right
    before.speakers[0].pos.y = 1.15; // moved 25 cm toward front wall

    let src = source_for(cur, Some(before));
    let sheet = build_setup_sheet(&src, None, None);

    // Seat + 3 active speakers = 4 placements.
    assert_eq!(sheet.placements.len(), 4);
    assert_eq!(sheet.placements[0].tag, "Seat");
    assert!(sheet.placements[0].wall_fb.contains("Back wall: 160 cm"), "got {}", sheet.placements[0].wall_fb);
    assert!(sheet.placements[1].wall_side.contains("Left wall: 85 cm"), "got {}", sheet.placements[1].wall_side);
    assert!(sheet.placements[1].wall_fb.contains("Front wall: 90 cm"), "got {}", sheet.placements[1].wall_fb);
    assert!(sheet.placements[2].wall_side.contains("Right wall: 85 cm"), "got {}", sheet.placements[2].wall_side);

    // Disabled panel is excluded: 2 wall panels + 1 ceiling panel + 1 corner trap = 4 treatments.
    assert_eq!(sheet.treatments.len(), 4);
    assert_eq!(sheet.treatments[0].tag, "P1");
    assert!(sheet.treatments[0].mount_text.contains("5 cm air gap"), "got {}", sheet.treatments[0].mount_text);
    assert_eq!(sheet.treatments[2].tag, "C1");
    assert_eq!(sheet.treatments[3].tag, "BT1");
    assert!(sheet.shopping_list.iter().any(|s| s.starts_with("2× Wall panel")), "shop: {:?}", sheet.shopping_list);

    // Move checklist captures Seat & Left speaker moves.
    assert_eq!(sheet.move_steps.len(), 2);
    assert!(sheet.move_steps[0].instruction.contains("40 cm toward front wall"));
    assert!(sheet.move_steps[1].instruction.contains("25 cm toward front wall"));
    assert!(sheet.move_steps[1].instruction.contains("20 cm right"));
}

#[test]
fn svg_html_and_checklist_escape_custom_names_and_include_measure_settings() {
    let _g = test_units::metric();
    let cur = sample_layout_with_treatment();
    let src = source_for(cur, None);
    let meas = MeasureSheetInfo {
        position_name: "Position 2".into(),
        position_score: Some(79.0),
        crossover_text: Some("80 Hz · Split (LR24)".into()),
        sub_rows: vec![SubSettingRow {
            label: "Subwoofer".into(),
            color: HexColor("#8b5cf6"),
            delay_text: "+1.25 ms".into(),
            phase_text: "180° (Inverted)".into(),
            gain_text: "+3.5 dB".into(),
            avr_text: "AVR 43 cm shorter · +36° @ 80 Hz".into(),
        }],
        receiver_rows: vec![
            ReceiverSettingRow {
                label: "Left".into(),
                distance: "275 cm".into(),
                delay: "0.00 ms".into(),
                trim: "+0.0 dB".into(),
            },
            ReceiverSettingRow {
                label: "Right".into(),
                distance: "273 cm".into(),
                delay: "0.06 ms".into(),
                trim: "-0.4 dB".into(),
            },
        ],
        has_distances: true,
    };

    let sheet = build_setup_sheet(&src, Some(&meas), None);
    assert!(sheet.hardware_from_measure);
    assert!(sheet.hardware_source.contains("Position 2"));

    let svg_light = render_blueprint_svg(&src.layout, &src.analysis, None, &sheet, false);
    let svg_dark = render_blueprint_svg(&src.layout, &src.analysis, None, &sheet, true);
    assert!(svg_light.starts_with("<svg ") && svg_light.trim_end().ends_with("</svg>"));
    assert!(svg_light.contains("P1") && svg_light.contains("C1") && svg_light.contains("BT1"));
    assert!(!svg_light.contains("<B&W>"), "SVG must XML-escape custom names");

    let html = render_html(&sheet, &svg_light, &svg_dark, false);
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("@media print"));
    assert!(html.contains("Main L &lt;B&amp;W&gt; &quot;1&quot;"));
    assert!(html.contains("80 Hz"));
    assert!(html.contains("275 cm"));

    let text = render_text_checklist(&sheet);
    assert!(text.contains("# SweepSpot Room Setup Sheet"));
    assert!(text.contains("Main L <B&W> \"1\""));
    assert!(text.contains("Left wall: 85 cm"));
    assert!(text.contains("AVR 43 cm shorter"));
    assert!(text.contains("275 cm"));
}

#[test]
fn move_delta_formatters_work_in_metric_and_imperial() {
    {
        let _g = test_units::metric();
        assert_eq!(format_move_delta_short(0.18, -0.22), "→ 18 cm · ↑ 22 cm");
        assert_eq!(format_move_delta_long(-0.10, 0.30), "30 cm toward back wall, 10 cm left");
    }
    {
        let _g = test_units::imperial();
        let short = format_move_delta_short(0.254, -0.127);
        assert!(short.contains("→") && short.contains("↑") && short.contains('″'), "got {short}");
    }
}

#[test]
fn render_html_escapes_script_breakout_and_line_separators_in_checklist_json() {
    let _g = test_units::metric();
    let mut cur = sample_layout_with_treatment();
    let payload = "Evil </script><script>alert(1)</script> & <!--";
    cur.set_speaker_name(0, payload);
    let mut before = cur.clone();
    before.seat.y = 3.80;
    let mut src = source_for(cur, Some(before));
    let compare_payload = "Before </script>\u{2028}\u{2029} Compare";
    src.compare_name = Some(compare_payload.into());

    let sheet = build_setup_sheet(&src, None, None);
    let svg_light = render_blueprint_svg(&src.layout, &src.analysis, None, &sheet, false);
    let svg_dark = render_blueprint_svg(&src.layout, &src.analysis, None, &sheet, true);
    let html = render_html(&sheet, &svg_light, &svg_dark, false);

    let lower = html.to_ascii_lowercase();
    assert_eq!(lower.matches("<script>").count(), 1, "HTML must not contain injected <script> tags");
    assert_eq!(lower.matches("</script>").count(), 1, "HTML must not allow </script> breakout");
    let script_start = html.find("<script>").expect("<script> block");
    let script_end = html[script_start..].find("</script>").expect("</script> terminator") + script_start;
    let script_block = &html[script_start..script_end];
    assert!(
        !script_block.contains('\u{2028}') && !script_block.contains('\u{2029}'),
        "JS line separators must be escaped inside <script>"
    );
    assert!(script_block.contains(r"\u003c/script\u003e"), "expected unicode-escaped </script> in CHECKLIST literal");
    assert!(
        script_block.contains(r"\u2028") && script_block.contains(r"\u2029"),
        "expected escaped line separators in CHECKLIST"
    );

    let start = html.find("const CHECKLIST = ").expect("CHECKLIST assignment") + "const CHECKLIST = ".len();
    let end = html[start..].find(";\n").expect("CHECKLIST terminator") + start;
    let decoded: String = serde_json::from_str(&html[start..end]).expect("CHECKLIST literal must be valid JSON");
    assert_eq!(decoded, render_text_checklist(&sheet));
    assert!(decoded.contains(payload));
    assert!(decoded.contains(compare_payload));
}

#[test]
fn svg_namespaces_defs_strips_control_chars_uses_seat_name_and_html_has_copy_fallback() {
    let _g = test_units::metric();
    let mut cur = sample_layout_with_treatment();
    cur.seat_name = "Sweet\x00Spot\x07Chair".into();
    let mut before = cur.clone();
    before.seat.y = 3.85;
    let src = source_for(cur, Some(before));

    let sheet = build_setup_sheet(&src, None, None);
    let svg_light = render_blueprint_svg(&src.layout, &src.analysis, src.compare_layout.as_ref(), &sheet, false);
    let svg_dark = render_blueprint_svg(&src.layout, &src.analysis, src.compare_layout.as_ref(), &sheet, true);

    assert!(svg_light.contains("id=\"ss-arrow-light\"") && svg_light.contains("url(#ss-arrow-light)"));
    assert!(svg_dark.contains("id=\"ss-arrow-dark\"") && svg_dark.contains("url(#ss-arrow-dark)"));
    assert!(!svg_light.contains('\x00') && !svg_light.contains('\x07'));
    assert!(svg_light.contains("SweetSpotChair"), "SVG should show custom seat display name");

    let html = render_html(&sheet, &svg_light, &svg_dark, true);
    assert!(html.contains("execCommand('copy')"), "HTML copyChecklist should include file:// fallback");
}

#[test]
fn planner_sub_rows_use_planned_alignment_and_respect_sub_use_delay() {
    let _g = test_units::metric();
    let mut cur = sample_layout_with_treatment();
    cur.speakers.push(PlannedSpeaker::new(Role::Sub, Point3::new(3.55, 2.60, 0.25)));
    cur.speakers[2].sub_tune.delay_ms = 2.0;
    cur.sub_use_delay = true;
    let src = source_for(cur.clone(), None);
    let expected = crate::planner_view::sub_controls::align_for_speaker(&src.layout, &src.analysis, 2);
    let sheet = build_setup_sheet(&src, None, None);
    assert_eq!(sheet.sub_rows.len(), 2);
    let exp_avr = sph_core::units::len(expected.avr_distance_m);
    assert!(
        sheet.sub_rows[0].avr_text.contains(&exp_avr),
        "expected AVR distance {exp_avr} in {}",
        sheet.sub_rows[0].avr_text
    );

    // When sub_use_delay is false, AVR distance/phase must be suppressed and delay zeroed in fallback.
    let mut no_delay = cur;
    no_delay.sub_use_delay = false;
    let mut src_nd = source_for(no_delay, None);
    src_nd.analysis.sub_alignments.clear();
    let sheet_nd = build_setup_sheet(&src_nd, None, None);
    assert_eq!(sheet_nd.sub_rows[0].avr_text, "Delay disabled");
    assert_eq!(sheet_nd.sub_rows[0].delay_text, "+0.00 ms");
}

#[test]
fn bay_room_dims_and_rulers_use_main_box_span_instead_of_total_bbox() {
    let _g = test_units::metric();
    let mut cur = sample_layout_with_treatment();
    cur.room = RoomDims::new(5.3, 6.0, 2.6).with_bay(Some(sph_core::room::Bay {
        wall: sph_core::room::SlopeWall::Left,
        opening: 2.4,
        depth: 0.8,
        front: 1.6,
        offset: 0.0,
        head_gap: 0.0,
        glass: sph_core::planner::WindowSpec::default(),
    }));
    let src = source_for(cur, None);
    let sheet = build_setup_sheet(&src, None, None);
    assert!(sheet.room_dims_text.starts_with("450 cm × 600 cm"), "got {}", sheet.room_dims_text);
    let svg = render_blueprint_svg(&src.layout, &src.analysis, None, &sheet, false);
    assert!(svg.contains(">450 cm</text>"), "X ruler endpoint must show main width 450 cm");
    assert!(!svg.contains(">530 cm</text>"), "X ruler must not print bbox width 530 cm at main_box end");
}
