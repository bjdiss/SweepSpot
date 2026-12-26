//! Publication-grade vector SVG architectural floor-plan blueprint: primitives & entry point.

use super::model::SetupSheetData;
use super::svg_layers::{draw_grid_and_rulers, draw_objects, draw_tape_and_moves, draw_triangle_and_items, draw_walls};
use sph_core::planner::{Analysis, Layout};
use sph_core::units;
use std::collections::HashMap;
use std::fmt::Write as _;

pub(crate) fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Strip XML 1.0 illegal control characters (allow tab, LF, CR).
            '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' | '\u{007F}' => {}
            _ => out.push(ch),
        }
    }
    out
}

pub(super) struct Palette {
    pub id_suffix: &'static str,
    pub bg: &'static str,
    pub floor: &'static str,
    pub grid: &'static str,
    pub wall: &'static str,
    pub glass: &'static str,
    pub text: &'static str,
    pub muted: &'static str,
    pub faint: &'static str,
    pub furn_fill: &'static str,
    pub furn_stroke: &'static str,
    pub rug_fill: &'static str,
    pub rug_stroke: &'static str,
    pub panel_fill: &'static str,
    pub panel_stroke: &'static str,
    pub pill_bg: &'static str,
    pub seat_fill: &'static str,
    pub seat_stroke: &'static str,
    pub tri_stroke: &'static str,
    pub amber: &'static str,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            id_suffix: "dark",
            bg: "#141414",
            floor: "#1d1d1d",
            grid: "#2e2e2e",
            wall: "#d4d4d4",
            glass: "#38bdf8",
            text: "#f2f2f2",
            muted: "#a6a6a6",
            faint: "#7d7d7d",
            furn_fill: "#262626",
            furn_stroke: "#595959",
            rug_fill: "#78350f33",
            rug_stroke: "#d97706",
            panel_fill: "#05966944",
            panel_stroke: "#10b981",
            pill_bg: "#141414f0",
            seat_fill: "#3d3d3d",
            seat_stroke: "#a6a6a6",
            tri_stroke: "#22c55e",
            amber: "#f59e0b",
        }
    } else {
        Palette {
            id_suffix: "light",
            bg: "#ffffff",
            floor: "#f8fafc",
            grid: "#e2e8f0",
            wall: "#1e293b",
            glass: "#0284c7",
            text: "#0f172a",
            muted: "#475569",
            faint: "#64748b",
            furn_fill: "#eef2f6",
            furn_stroke: "#94a3b8",
            rug_fill: "#fef3c788",
            rug_stroke: "#d97706",
            panel_fill: "#d1fae5cc",
            panel_stroke: "#059669",
            pill_bg: "#ffffffeb",
            seat_fill: "#e2e8f0",
            seat_stroke: "#475569",
            tri_stroke: "#16a34a",
            amber: "#d97706",
        }
    }
}

pub(super) struct Xform {
    pub ox: f64,
    pub oy: f64,
    pub ppm: f64,
}

impl Xform {
    pub fn x(&self, xm: f64) -> f64 {
        self.ox + xm * self.ppm
    }
    pub fn y(&self, ym: f64) -> f64 {
        self.oy + ym * self.ppm
    }
    pub fn s(&self, dm: f64) -> f64 {
        dm * self.ppm
    }
}

#[derive(Clone, Copy)]
struct Box2 {
    cx: f64,
    cy: f64,
    w: f64,
    h: f64,
}

impl Box2 {
    fn hits(self, o: Self) -> bool {
        (self.cx - o.cx).abs() < 0.5 * (self.w + o.w) + 4.0 && (self.cy - o.cy).abs() < 0.5 * (self.h + o.h) + 3.0
    }
}

pub(super) struct PillPlacer {
    placed: Vec<Box2>,
}

impl PillPlacer {
    fn new() -> Self {
        Self { placed: Vec::new() }
    }

    pub fn place(&mut self, ax: f64, ay: f64, nx: f64, ny: f64, w: f64, h: f64) -> (f64, f64) {
        let offsets = [
            (0.0, 0.0),
            (nx * 14.0, ny * 14.0),
            (-nx * 14.0, -ny * 14.0),
            (nx * 26.0, ny * 26.0),
            (-nx * 26.0, -ny * 26.0),
            (0.0, -18.0),
            (0.0, 18.0),
            (22.0, 0.0),
            (-22.0, 0.0),
        ];
        for (dx, dy) in offsets {
            let b = Box2 { cx: ax + dx, cy: ay + dy, w, h };
            if !self.placed.iter().any(|&p| p.hits(b)) {
                self.placed.push(b);
                return (b.cx, b.cy);
            }
        }
        let b = Box2 { cx: ax, cy: ay, w, h };
        self.placed.push(b);
        (ax, ay)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_dim_line(
    svg: &mut String,
    xf: &Xform,
    pal: &Palette,
    placer: &mut PillPlacer,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    label: &str,
    color: &str,
) {
    let (px1, py1, px2, py2) = (xf.x(x1), xf.y(y1), xf.x(x2), xf.y(y2));
    let len = (px2 - px1).hypot(py2 - py1);
    if len < 8.0 {
        return;
    }
    let (ux, uy) = ((px2 - px1) / len, (py2 - py1) / len);
    let (nx, ny) = (-uy, ux);
    let _ = writeln!(
        svg,
        r#"  <line x1="{px1:.1}" y1="{py1:.1}" x2="{px2:.1}" y2="{py2:.1}" stroke="{color}" stroke-width="1.25" stroke-dasharray="4 3" opacity="0.78"/>"#,
    );
    for (tx, ty) in [(px1, py1), (px2, py2)] {
        let _ = writeln!(
            svg,
            r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="1.35" opacity="0.85"/>"#,
            tx - nx * 3.5,
            ty - ny * 3.5,
            tx + nx * 3.5,
            ty + ny * 3.5
        );
    }
    let pill_w = (label.chars().count() as f64 * 6.4 + 12.0).max(34.0);
    let pill_h = 17.0;
    let (mx, my) = (0.5 * (px1 + px2), 0.5 * (py1 + py2));
    let (cx, cy) = placer.place(mx, my, nx, ny, pill_w, pill_h);
    if (cx - mx).hypot(cy - my) > 10.0 {
        let _ = writeln!(
            svg,
            r#"  <line x1="{mx:.1}" y1="{my:.1}" x2="{cx:.1}" y2="{cy:.1}" stroke="{color}" stroke-width="0.9" opacity="0.45"/>"#,
        );
    }
    let esc = escape_xml(label);
    let _ = writeln!(
        svg,
        r#"  <rect x="{:.1}" y="{:.1}" width="{pill_w:.1}" height="{pill_h:.1}" rx="5" fill="{}" stroke="{color}" stroke-opacity="0.55" stroke-width="1"/>"#,
        cx - 0.5 * pill_w,
        cy - 0.5 * pill_h,
        pal.pill_bg
    );
    let _ = writeln!(
        svg,
        r#"  <text x="{cx:.1}" y="{:.1}" text-anchor="middle" font-size="10.5" font-weight="700" fill="{}">{esc}</text>"#,
        cy + 3.6,
        pal.text
    );
}

fn draw_scale_bar(svg: &mut String, xf: &Xform, pal: &Palette, pad_l: f64, pad_r: f64, vb_w: f64, vb_h: f64) {
    let scale_m = if units::imperial() { 0.9144 } else { 1.0 };
    let scale_px = xf.s(scale_m);
    let scale_lbl = if units::imperial() { "3 ft" } else { "100 cm" };
    let sy = vb_h - 18.0;
    let _ = writeln!(
        svg,
        r#"  <line x1="{pad_l:.1}" y1="{sy:.1}" x2="{:.1}" y2="{sy:.1}" stroke="{}" stroke-width="2"/>"#,
        pad_l + scale_px,
        pal.muted
    );
    for x in [pad_l, pad_l + scale_px] {
        let _ = writeln!(
            svg,
            r#"  <line x1="{x:.1}" y1="{:.1}" x2="{x:.1}" y2="{:.1}" stroke="{}" stroke-width="2"/>"#,
            sy - 4.0,
            sy + 4.0,
            pal.muted
        );
    }
    let _ = writeln!(
        svg,
        r#"  <text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="9.5" font-weight="700" fill="{}">{scale_lbl}</text>"#,
        pad_l + 0.5 * scale_px,
        sy - 6.0,
        pal.muted
    );
    let _ = writeln!(
        svg,
        r#"  <text x="{:.1}" y="{:.1}" text-anchor="end" font-size="9.5" fill="{}">SweepSpot Blueprint · Main speakers: front baffle · Subs: centre · Seat: ears</text>"#,
        vb_w - pad_r,
        sy + 3.0,
        pal.faint
    );
}

/// Render a standalone, infinitely sharp vector SVG floor-plan blueprint for `layout`.
pub fn render_blueprint_svg(
    layout: &Layout,
    analysis: &Analysis,
    compare_layout: Option<&Layout>,
    data: &SetupSheetData,
    dark: bool,
) -> String {
    let pal = palette(dark);
    let rw = layout.room.width.max(0.5);
    let rl = layout.room.length.max(0.5);
    let (pad_l, pad_r, pad_t, pad_b) = (74.0, 44.0, 56.0, 46.0);
    let ppm = (640.0 / rw).min(520.0 / rl).clamp(32.0, 220.0);
    let vb_w = pad_l + rw * ppm + pad_r;
    let vb_h = pad_t + rl * ppm + pad_b;
    let xf = Xform { ox: pad_l, oy: pad_t, ppm };

    let tag_by_obj: HashMap<usize, &str> = data.treatments.iter().map(|t| (t.object_index, t.tag.as_str())).collect();
    let mut placer = PillPlacer::new();

    let mut svg = String::with_capacity(8192);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {vb_w:.0} {vb_h:.0}" width="{vb_w:.0}" height="{vb_h:.0}" style="font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;">"#,
    );
    let _ = writeln!(
        svg,
        r#"  <defs><marker id="ss-arrow-{}" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="{}"/></marker></defs>"#,
        pal.id_suffix, pal.amber
    );
    let _ = writeln!(svg, r#"  <rect width="100%" height="100%" rx="10" fill="{}"/>"#, pal.bg);

    draw_grid_and_rulers(&mut svg, &xf, &pal, layout.room);
    draw_objects(&mut svg, &xf, &pal, layout, &tag_by_obj);
    draw_walls(&mut svg, &xf, &pal, layout.room);
    draw_triangle_and_items(&mut svg, &xf, &pal, &mut placer, layout, analysis);
    draw_tape_and_moves(&mut svg, &xf, &pal, &mut placer, layout, compare_layout);
    draw_scale_bar(&mut svg, &xf, &pal, pad_l, pad_r, vb_w, vb_h);
    let _ = writeln!(svg, "</svg>");
    svg
}
