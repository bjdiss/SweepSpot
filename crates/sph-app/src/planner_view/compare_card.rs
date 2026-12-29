//! Clean, shareable HTML/SVG Before-vs-After floorplan card for household sign-off.

use super::item_ops::show_toast;
use super::Controller;
use sph_core::planner::{analyze, max_layout_shift_m, Layout};
use sph_core::units;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

fn html_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Generate a standalone printable HTML card showing ghost "Before" vs solid "After" placements.
pub(super) fn build_compare_card_html(before_label: &str, before: &Layout, after: &Layout) -> String {
    let score_a = analyze(before).scores.overall;
    let score_b = analyze(after).scores.overall;
    let delta = score_b - score_a;
    let (_, summary) = max_layout_shift_m(before, after);

    let [x0, y0, x1, y1] = after.room.main_box();
    let rw = (x1 - x0).max(1.0);
    let rl = (y1 - y0).max(1.0);
    let pad = 28.0_f64;
    let max_dim = 460.0_f64;
    let scale = max_dim / rw.max(rl);
    let svg_w = rw * scale + 2.0 * pad;
    let svg_h = rl * scale + 2.0 * pad;
    let sx = |x: f64| pad + (x - x0) * scale;
    let sy = |y: f64| pad + (y - y0) * scale;

    let mut svg = String::new();
    let _ = write!(
        svg,
        "<svg viewBox=\"0 0 {svg_w:.1} {svg_h:.1}\" width=\"100%\" style=\"max-width:520px;display:block;margin:0 auto\" xmlns=\"http://www.w3.org/2000/svg\">"
    );
    let _ = write!(
        svg,
        "<defs><marker id=\"arr\" markerWidth=\"8\" markerHeight=\"8\" refX=\"6\" refY=\"3\" orient=\"auto\"><path d=\"M0,0 L0,6 L7,3 z\" fill=\"#15803d\"/></marker></defs>"
    );
    // Room background & walls.
    let _ = write!(
        svg,
        "<rect x=\"{pad:.1}\" y=\"{pad:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"6\" fill=\"#f8fafc\" stroke=\"#334155\" stroke-width=\"3\"/>",
        rw * scale,
        rl * scale
    );
    let _ = write!(
        svg,
        "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"10\" font-weight=\"700\" fill=\"#64748b\" letter-spacing=\"1.2\">FRONT WALL</text>",
        svg_w / 2.0,
        pad - 10.0
    );

    // Draw furniture from `after` (soft fills).
    for o in after.objects.iter().filter(|o| !o.disabled) {
        let rx = sx(o.x);
        let ry = sy(o.y);
        let ow = (o.w * scale).max(4.0);
        let od = (o.d * scale).max(4.0);
        let _ = write!(
            svg,
            "<rect x=\"{rx:.1}\" y=\"{ry:.1}\" width=\"{ow:.1}\" height=\"{od:.1}\" rx=\"3\" fill=\"#e2e8f0\" stroke=\"#94a3b8\" stroke-width=\"1\" opacity=\"0.7\"/>"
        );
    }

    let mut bullets = Vec::new();

    // Seat ghost -> solid + arrow.
    let bs = before.seat;
    let as_ = after.seat;
    let seat_d = (as_.x - bs.x).hypot(as_.y - bs.y);
    if seat_d >= 0.03 {
        let _ = write!(
            svg,
            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"10\" fill=\"none\" stroke=\"#94a3b8\" stroke-width=\"2\" stroke-dasharray=\"3 3\"/>",
            sx(bs.x),
            sy(bs.y)
        );
        let _ = write!(
            svg,
            "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#15803d\" stroke-width=\"2\" marker-end=\"url(#arr)\"/>",
            sx(bs.x),
            sy(bs.y),
            sx(as_.x),
            sy(as_.y)
        );
        bullets.push(format!("Listening seat moves {}", units::short(seat_d)));
    }
    let _ = write!(
        svg,
        "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"10\" fill=\"#0ea5e9\" stroke=\"#0369a1\" stroke-width=\"2\"/>",
        sx(as_.x),
        sy(as_.y)
    );
    let _ = write!(
        svg,
        "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" dy=\"3.5\" font-size=\"8.5\" font-weight=\"700\" fill=\"#fff\">Seat</text>",
        sx(as_.x),
        sy(as_.y)
    );

    // Speakers ghost -> solid + arrows.
    for (i, sp) in after.speakers.iter().enumerate() {
        if sp.disabled {
            continue;
        }
        let color = if sp.role.is_sub() { "#d97706" } else { "#2563eb" };
        let label = sp.role.short();
        if let Some(old_sp) = before.speakers.get(i) {
            let d = (sp.pos.x - old_sp.pos.x).hypot(sp.pos.y - old_sp.pos.y);
            if d >= 0.03 {
                let _ = write!(
                    svg,
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"18\" height=\"14\" rx=\"3\" fill=\"none\" stroke=\"#94a3b8\" stroke-width=\"1.8\" stroke-dasharray=\"3 3\"/>",
                    sx(old_sp.pos.x) - 9.0,
                    sy(old_sp.pos.y) - 7.0
                );
                let _ = write!(
                    svg,
                    "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#15803d\" stroke-width=\"2\" marker-end=\"url(#arr)\"/>",
                    sx(old_sp.pos.x),
                    sy(old_sp.pos.y),
                    sx(sp.pos.x),
                    sy(sp.pos.y)
                );
                bullets.push(format!("{label} moves {}", units::short(d)));
            }
        }
        let _ = write!(
            svg,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"20\" height=\"16\" rx=\"4\" fill=\"{color}\" stroke=\"#1e293b\" stroke-width=\"1.2\"/>",
            sx(sp.pos.x) - 10.0,
            sy(sp.pos.y) - 8.0
        );
        let _ = write!(
            svg,
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" dy=\"3\" font-size=\"7.5\" font-weight=\"700\" fill=\"#fff\">{}</text>",
            sx(sp.pos.x),
            sy(sp.pos.y),
            html_esc(label)
        );
    }
    svg.push_str("</svg>");

    let list_html = if bullets.is_empty() {
        "<li>No speakers or seat moved.</li>".to_string()
    } else {
        bullets.iter().map(|b| format!("<li>{}</li>", html_esc(b))).collect::<Vec<_>>().join("\n")
    };
    let delta_color = if delta >= 1.0 {
        "#15803d"
    } else if delta <= -1.0 {
        "#b91c1c"
    } else {
        "#475569"
    };
    let delta_word = if delta >= 1.0 {
        "Noticeably smoother bass and clearer sound at your seat."
    } else if delta <= -1.0 {
        "Trade-off layout compared to the previous spot."
    } else {
        "Nearly identical acoustic balance with a different floorplan."
    };

    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Room Layout Comparison — SweepSpot</title>\
<style>body{{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;background:#f1f5f9;color:#0f172a;margin:0;padding:32px 16px}}\
.card{{max-width:640px;margin:0 auto;background:#fff;border-radius:16px;padding:28px;box-shadow:0 8px 30px rgba(15,23,42,.08);border:1px solid #e2e8f0}}\
h1{{margin:0 0 6px;font-size:22px}}.sub{{color:#64748b;font-size:13.5px;margin-bottom:20px}}\
.scores{{display:flex;gap:12px;margin:18px 0;align-items:center}}\
.pill{{background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;padding:10px 16px;font-size:13px}}\
.big{{font-size:24px;font-weight:800;display:block}}\
ul{{margin:8px 0 0;padding-left:20px;line-height:1.7;font-size:14px}}\
.legend{{font-size:11.5px;color:#64748b;text-align:center;margin-top:8px}}</style></head>\
<body><div class=\"card\"><h1>Living Room Before &amp; After</h1>\
<div class=\"sub\">Comparing <b>{}</b> → <b>Current layout</b> ({})</div>\
{svg}<div class=\"legend\">Dashed outline = before · Solid = proposed · Green arrow = what moves</div>\
<div class=\"scores\"><div class=\"pill\">Before<span class=\"big\">{score_a:.0}</span></div>\
<div class=\"pill\">Proposed<span class=\"big\">{score_b:.0}</span></div>\
<div class=\"pill\">Change<span class=\"big\" style=\"color:{delta_color}\">{delta:+.0} pts</span></div></div>\
<p style=\"font-size:14px;margin:6px 0 12px\">{delta_word}</p>\
<h3 style=\"margin:14px 0 4px;font-size:14px\">What actually moves</h3><ul>{list_html}</ul></div></body></html>",
        html_esc(before_label),
        html_esc(&summary),
    )
}

pub(super) fn export_before_after_card(ctrl: &Rc<RefCell<Controller>>) {
    let (before_label, before, after) = {
        let c = ctrl.borrow();
        if let Some(cmp) = c.compare.as_ref() {
            (cmp.name.clone(), cmp.saved.layout.clone(), c.layout.clone())
        } else if let Some(prev) = c.auto_place_before.as_ref() {
            ("Before Auto-place".to_string(), prev.layout.clone(), c.layout.clone())
        } else {
            drop(c);
            show_toast(ctrl, 2, "Compare against a snapshot or run Auto-place first to export a Before/After card.");
            return;
        }
    };
    let html = build_compare_card_html(&before_label, &before, &after);
    let Some(base) = crate::storage::folder() else {
        show_toast(ctrl, 2, "Data folder is unavailable.");
        return;
    };
    let dir = base.join("reports");
    let path = dir.join("before-after-comparison.html");
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, html)) {
        show_toast(ctrl, 2, format!("Could not write comparison card: {e}"));
        return;
    }
    if let Err(e) = crate::storage::open_local_html(&path) {
        show_toast(ctrl, 1, format!("Saved {} ({e})", path.display()));
    } else {
        show_toast(ctrl, 1, "Opened Before/After floorplan card in browser.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::planner::LayoutPreset;
    use sph_core::room::RoomDims;

    #[test]
    fn compare_card_contains_svg_and_deltas() {
        let before = Layout::preset(RoomDims::new(4.0, 4.0, 2.6), LayoutPreset::Stereo);
        let mut after = before.clone();
        after.seat.y -= 0.35;
        let html = build_compare_card_html("Original", &before, &after);
        assert!(html.contains("<svg"));
        assert!(html.contains("Original"));
        assert!(html.contains("Listening seat moves"));
    }
}
