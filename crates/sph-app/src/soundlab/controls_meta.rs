//! Static lab picker list, legends, and chart axis ticks for all 40 Sound lab modules.

use slint::{Color, ComponentHandle, ModelRc, VecModel};

use super::catalog::{Pal, LABS};
use super::guides;
use super::svg::{chart_frame, x_tick, y_tick};
use crate::{AppWindow, Learning, LearningLabItem, LearningLegend, LearningTick};

pub(super) fn push_lab_list(ui: &AppWindow, p: &Pal) {
    let items = build_filtered_labs("", p);
    let g = ui.global::<Learning>();
    g.set_labs(ModelRc::new(VecModel::from(items.clone())));
    let q = g.get_filter_query();
    if q.is_empty() {
        g.set_filtered_labs(ModelRc::new(VecModel::from(items)));
    } else {
        g.set_filtered_labs(ModelRc::new(VecModel::from(build_filtered_labs(&q, p))));
    }
}

pub(super) fn push_filtered_lab_list(ui: &AppWindow, query: &str, p: &Pal) {
    ui.global::<Learning>().set_filtered_labs(ModelRc::new(VecModel::from(build_filtered_labs(query, p))));
}

/// Compute the pixel y-offset of `target_id` inside `items`, matching `soundlab_view.slint` row metrics.
pub(super) fn row_y_in_filtered(items: &[LearningLabItem], target_id: i32) -> Option<i32> {
    let mut y = 0;
    for (idx, item) in items.iter().enumerate() {
        if !item.group.is_empty() {
            y += if idx == 0 { 20 } else { 28 };
        }
        if item.id == target_id {
            return Some(y);
        }
        y += 53;
    }
    None
}

pub(super) fn build_filtered_labs(query: &str, p: &Pal) -> Vec<LearningLabItem> {
    let q = query.trim().to_lowercase();
    let terms: Vec<&str> = q.split_whitespace().collect();
    let mut current_group = "";
    let mut shown_group = "";
    let mut items = Vec::with_capacity(LABS.len());
    for m in LABS {
        if !m.group.is_empty() {
            current_group = m.group;
        }
        let matches = terms.is_empty() || {
            let hay = format!("{} {} {} {}", current_group, m.title, m.short_sub, m.subtitle).to_lowercase();
            terms.iter().all(|t| hay.contains(t))
        };
        if !matches {
            continue;
        }
        let group_header = if current_group != shown_group {
            shown_group = current_group;
            current_group
        } else {
            ""
        };
        items.push(LearningLabItem {
            id: m.id,
            group: group_header.into(),
            title: m.title.into(),
            subtitle: m.short_sub.into(),
            icon: m.icon.into(),
            accent: m.accent(p),
        });
    }
    items
}

pub(super) fn push_static_meta(ui: &AppWindow, lab: usize, playing: bool, p: &Pal) {
    let g = ui.global::<Learning>();
    let m = &LABS[lab];
    g.set_selected_lab(lab as i32);
    g.set_lab_title(m.title.into());
    g.set_lab_subtitle(m.subtitle.into());
    g.set_drag_hint(m.drag_hint.into());
    g.set_playing(playing);
    g.set_chart_scrubbable(lab == 0);
    let (legend, xt, yt) = if lab >= 34 {
        super::controls_practical::meta_practical(lab, p)
    } else if lab >= 30 {
        super::controls_intuition::meta_intuition(lab, p)
    } else if lab >= 22 {
        super::controls_extra::meta_extra(lab, p)
    } else if lab <= 10 {
        meta_first(lab, p)
    } else {
        meta_second(lab, p)
    };
    g.set_sum_legend(ModelRc::new(VecModel::from(legend)));
    g.set_chart_x_ticks(ModelRc::new(VecModel::from(xt)));
    g.set_chart_y_ticks(ModelRc::new(VecModel::from(yt)));
    guides::push_guide(ui, lab, p);
}

fn meta_first(lab: usize, p: &Pal) -> (Vec<LearningLegend>, Vec<LearningTick>, Vec<LearningTick>) {
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let log_x = |f: f64, lo: f64, hi: f64| cx0 + (f / lo).ln() / (hi / lo).ln() * (cx1 - cx0);
    let lin_y = |v: f64, lo: f64, span: f64| cy1 - (v - lo) / span * (cy1 - cy0);
    match lab {
        0 => (
            vec![leg("Speaker", p.blue), leg("Wall echoes", p.red), leg("You hear", p.green)],
            vec![
                x_tick(log_x(50.0, 40.0, 300.0), "50"),
                x_tick(log_x(100.0, 40.0, 300.0), "100"),
                x_tick(log_x(200.0, 40.0, 300.0), "200"),
                x_tick(cx1 - 8.0, "300"),
            ],
            vec![
                y_tick(lin_y(-12.0, -16.0, 27.0), "-12"),
                y_tick(lin_y(0.0, -16.0, 27.0), "0"),
                y_tick(lin_y(6.0, -16.0, 27.0), "+6"),
            ],
        ),
        1 => (
            vec![leg("Going out", p.blue), leg("Bouncing back", p.red), leg("Result", p.violet)],
            vec![x_tick(cx0, "0"), x_tick((cx0 + cx1) * 0.5, "50%"), x_tick(cx1 - 8.0, "L")],
            vec![
                y_tick(lin_y(-18.0, -24.0, 26.0), "-18"),
                y_tick(lin_y(-6.0, -24.0, 26.0), "-6"),
                y_tick(lin_y(0.0, -24.0, 26.0), "0"),
            ],
        ),
        2 => (
            vec![leg("Sub 1", p.violet), leg("Sub 2+", p.red), leg("Sum", p.green)],
            vec![x_tick(cx0, "Front"), x_tick((cx0 + cx1) * 0.5, "Mid"), x_tick(cx1 - 10.0, "Back")],
            vec![
                y_tick(lin_y(-12.0, -18.0, 26.0), "-12"),
                y_tick(lin_y(0.0, -18.0, 26.0), "0"),
                y_tick(lin_y(6.0, -18.0, 26.0), "+6"),
            ],
        ),
        3 => (
            vec![leg("Direct", p.blue), leg("Wall echo", p.red), leg("Sum", p.green)],
            vec![
                x_tick(log_x(80.0, 40.0, 1000.0), "80"),
                x_tick(log_x(200.0, 40.0, 1000.0), "200"),
                x_tick(log_x(500.0, 40.0, 1000.0), "500"),
                x_tick(cx1 - 10.0, "1k"),
            ],
            vec![
                y_tick(lin_y(-12.0, -16.0, 24.0), "-12"),
                y_tick(lin_y(0.0, -16.0, 24.0), "0"),
                y_tick(lin_y(6.0, -16.0, 24.0), "+6"),
            ],
        ),
        4 => (
            vec![leg("Combined rumble", p.amber)],
            vec![
                x_tick(log_x(50.0, 30.0, 200.0), "50"),
                x_tick(log_x(80.0, 30.0, 200.0), "80"),
                x_tick(log_x(140.0, 30.0, 200.0), "140"),
            ],
            vec![
                y_tick(lin_y(-4.0, -8.0, 14.5), "-4"),
                y_tick(lin_y(0.0, -8.0, 14.5), "0"),
                y_tick(lin_y(4.0, -8.0, 14.5), "+4"),
            ],
        ),
        5 => (
            vec![leg("Open air", p.muted), leg("Near wall", p.blue)],
            vec![
                x_tick(log_x(50.0, 30.0, 300.0), "50"),
                x_tick(log_x(100.0, 30.0, 300.0), "100"),
                x_tick(log_x(200.0, 30.0, 300.0), "200"),
            ],
            vec![
                y_tick(lin_y(-6.0, -10.0, 18.0), "-6"),
                y_tick(lin_y(0.0, -10.0, 18.0), "0"),
                y_tick(lin_y(6.0, -10.0, 18.0), "+6"),
            ],
        ),
        6 => (
            vec![leg("Open air", p.muted), leg("Near walls", p.red)],
            vec![
                x_tick(log_x(40.0, 25.0, 200.0), "40"),
                x_tick(log_x(80.0, 25.0, 200.0), "80"),
                x_tick(log_x(140.0, 25.0, 200.0), "140"),
            ],
            vec![
                y_tick(lin_y(0.0, -6.0, 18.0), "0"),
                y_tick(lin_y(6.0, -6.0, 18.0), "+6"),
                y_tick(lin_y(9.0, -6.0, 18.0), "+9"),
            ],
        ),
        7 => (
            vec![leg("Normal", p.violet), leg("Swapped", p.green)],
            vec![
                x_tick(log_x(50.0, 30.0, 180.0), "50"),
                x_tick(log_x(80.0, 30.0, 180.0), "80"),
                x_tick(log_x(130.0, 30.0, 180.0), "130"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 30.0), "-12"),
                y_tick(lin_y(0.0, -18.0, 30.0), "0"),
                y_tick(lin_y(6.0, -18.0, 30.0), "+6"),
            ],
        ),
        8 => (
            vec![leg("Direct", p.blue), leg("Floor", p.red), leg("Sum", p.green)],
            vec![
                x_tick(log_x(250.0, 100.0, 2000.0), "250"),
                x_tick(log_x(500.0, 100.0, 2000.0), "500"),
                x_tick(log_x(1000.0, 100.0, 2000.0), "1k"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 26.0), "-12"),
                y_tick(lin_y(0.0, -18.0, 26.0), "0"),
                y_tick(lin_y(6.0, -18.0, 26.0), "+6"),
            ],
        ),
        9 => (
            vec![leg("Bell-like bass", p.violet), leg("Bouncy rays", p.blue)],
            vec![
                x_tick(log_x(100.0, 40.0, 2000.0), "100"),
                x_tick(log_x(300.0, 40.0, 2000.0), "300"),
                x_tick(log_x(1000.0, 40.0, 2000.0), "1k"),
            ],
            vec![
                y_tick(lin_y(0.0, 0.0, 1.0), "0"),
                y_tick(lin_y(0.5, 0.0, 1.0), "50%"),
                y_tick(lin_y(1.0, 0.0, 1.0), "100%"),
            ],
        ),
        _ => (
            vec![leg("Tweeter", p.blue), leg("Woofer", p.violet), leg("Sum", p.green)],
            vec![
                x_tick(log_x(1200.0, 800.0, 6000.0), "1.2k"),
                x_tick(log_x(2200.0, 800.0, 6000.0), "2.2k"),
                x_tick(log_x(4000.0, 800.0, 6000.0), "4k"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 22.0), "-12"),
                y_tick(lin_y(-6.0, -18.0, 22.0), "-6"),
                y_tick(lin_y(0.0, -18.0, 22.0), "0"),
            ],
        ),
    }
}

fn meta_second(lab: usize, p: &Pal) -> (Vec<LearningLegend>, Vec<LearningTick>, Vec<LearningTick>) {
    let (cx0, cy0, cx1, cy1) = chart_frame();
    let log_x = |f: f64, lo: f64, hi: f64| cx0 + (f / lo).ln() / (hi / lo).ln() * (cx1 - cx0);
    let lin_y = |v: f64, lo: f64, span: f64| cy1 - (v - lo) / span * (cy1 - cy0);
    match lab {
        11 => (
            vec![leg("Bass 80 Hz", p.red), leg("Treble 4 kHz", p.blue)],
            vec![
                x_tick(cx0 + (cx1 - cx0) * 0.17, "Bass"),
                x_tick(cx0 + (cx1 - cx0) * 0.50, "Mids"),
                x_tick(cx0 + (cx1 - cx0) * 0.83, "Treble"),
            ],
            vec![y_tick(lin_y(0.35, 0.0, 1.1), "0.35s"), y_tick(lin_y(0.7, 0.0, 1.1), "0.7s")],
        ),
        12 => (
            vec![leg("4\" mini", p.red), leg("12\" sub", p.green)],
            vec![
                x_tick(log_x(50.0, 30.0, 200.0), "50"),
                x_tick(log_x(80.0, 30.0, 200.0), "80"),
                x_tick(log_x(120.0, 30.0, 200.0), "120"),
            ],
            vec![y_tick(lin_y(1.0, 0.0, 2.0), "Limit")],
        ),
        13 => (
            vec![leg("Main", p.blue), leg("Sub", p.violet), leg("Sum", p.green)],
            vec![
                x_tick(log_x(50.0, 30.0, 240.0), "50"),
                x_tick(log_x(80.0, 30.0, 240.0), "80"),
                x_tick(log_x(160.0, 30.0, 240.0), "160"),
            ],
            vec![
                y_tick(lin_y(-18.0, -24.0, 30.0), "-18"),
                y_tick(lin_y(-6.0, -24.0, 30.0), "-6"),
                y_tick(lin_y(0.0, -24.0, 30.0), "0"),
            ],
        ),
        14 => (
            vec![leg("Left", p.blue), leg("Right", p.red), leg("Center", p.green)],
            vec![x_tick(cx0 + 18.0, "L"), x_tick((cx0 + cx1) * 0.5, "Center"), x_tick(cx1 - 18.0, "R")],
            vec![],
        ),
        15 => (
            vec![leg("Soundstage fullness (L → Center → R)", p.green)],
            vec![
                x_tick(cx0 + (45.0 - 25.0) / 80.0 * (cx1 - cx0), "45°"),
                x_tick(cx0 + (60.0 - 25.0) / 80.0 * (cx1 - cx0), "60°"),
                x_tick(cx0 + (85.0 - 25.0) / 80.0 * (cx1 - cx0), "85°"),
            ],
            vec![y_tick(lin_y(50.0, 0.0, 100.0), "50"), y_tick(lin_y(100.0, 0.0, 100.0), "100")],
        ),
        16 => (
            vec![leg("Bass", p.violet), leg("Treble", p.blue)],
            vec![
                x_tick(cx0, "0°"),
                x_tick(cx0 + (cx1 - cx0) / 3.0, "30°"),
                x_tick(cx0 + (cx1 - cx0) * 2.0 / 3.0, "60°"),
                x_tick(cx1 - 8.0, "90°"),
            ],
            vec![
                y_tick(lin_y(-12.0, -16.0, 18.0), "-12"),
                y_tick(lin_y(-6.0, -16.0, 18.0), "-6"),
                y_tick(lin_y(0.0, -16.0, 18.0), "0"),
            ],
        ),
        17 => (
            vec![leg("Direct", p.blue), leg("Wall echo", p.red)],
            vec![x_tick(cx0, "500"), x_tick((cx0 + cx1) * 0.5, "2.7k"), x_tick(cx1 - 10.0, "5k")],
            vec![
                y_tick(lin_y(-12.0, -16.0, 24.0), "-12"),
                y_tick(lin_y(0.0, -16.0, 24.0), "0"),
                y_tick(lin_y(6.0, -16.0, 24.0), "+6"),
            ],
        ),
        18 => (
            vec![leg("Direct + echo loudness", p.green)],
            vec![
                x_tick(cx0 + (30.0 / 120.0) * (cx1 - cx0), "30ms"),
                x_tick(cx0 + (50.0 / 120.0) * (cx1 - cx0), "50ms"),
                x_tick(cx0 + (90.0 / 120.0) * (cx1 - cx0), "90ms"),
            ],
            vec![y_tick(lin_y(0.0, -12.0, 24.0), "0")],
        ),
        19 => (
            vec![leg("Source", p.blue), leg("Behind sofa", p.green)],
            vec![
                x_tick(log_x(100.0, 40.0, 4000.0), "100"),
                x_tick(log_x(500.0, 40.0, 4000.0), "500"),
                x_tick(log_x(2000.0, 40.0, 4000.0), "2k"),
            ],
            vec![
                y_tick(lin_y(-12.0, -18.0, 20.0), "-12"),
                y_tick(lin_y(-6.0, -18.0, 20.0), "-6"),
                y_tick(lin_y(0.0, -18.0, 20.0), "0"),
            ],
        ),
        20 => (
            vec![leg("EQ curve applied to all seats", p.green)],
            vec![
                x_tick(log_x(55.0, 35.0, 200.0), "55"),
                x_tick(log_x(80.0, 35.0, 200.0), "80"),
                x_tick(log_x(130.0, 35.0, 200.0), "130"),
            ],
            vec![
                y_tick(lin_y(-8.0, -14.0, 30.0), "-8"),
                y_tick(lin_y(0.0, -14.0, 30.0), "0"),
                y_tick(lin_y(8.0, -14.0, 30.0), "+8"),
            ],
        ),
        _ => (
            vec![leg("Sent to speaker", p.blue), leg("What you hear", p.amber)],
            vec![
                x_tick(log_x(50.0, 30.0, 200.0), "50"),
                x_tick(log_x(80.0, 30.0, 200.0), "80"),
                x_tick(log_x(140.0, 30.0, 200.0), "140"),
            ],
            vec![
                y_tick(lin_y(-12.0, -16.0, 30.0), "-12"),
                y_tick(lin_y(0.0, -16.0, 30.0), "0"),
                y_tick(lin_y(8.0, -16.0, 30.0), "+8"),
            ],
        ),
    }
}

fn leg(label: &str, tint: Color) -> LearningLegend {
    LearningLegend { label: label.into(), tint }
}
