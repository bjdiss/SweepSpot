//! Architectural drawing layers for the Setup Sheet vector SVG floor-plan blueprint.

use super::model::speaker_hex;
use super::svg::{draw_dim_line, escape_xml, Palette, PillPlacer, Xform};
use crate::planner_view::wall_reach;
use sph_core::channels::Role;
use sph_core::mounting::mounting;
use sph_core::planner::{footprints_match, Analysis, Layout, ObjectKind, Wall};
use sph_core::room::RoomDims;
use sph_core::units;
use std::collections::HashMap;
use std::fmt::Write as _;

pub(super) fn draw_grid_and_rulers(svg: &mut String, xf: &Xform, pal: &Palette, room: RoomDims) {
    let (fw, fh) = (xf.s(room.width), xf.s(room.length));
    let [mx0, my0, mx1, my1] = room.main_box();
    if room.is_polygon() {
        let pts: String = room
            .floor_polygon()
            .into_iter()
            .map(|[x, y]| format!("{:.1},{:.1}", xf.x(x), xf.y(y)))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(
            svg,
            r#"  <defs><clipPath id="poly-floor-{}"><polygon points="{pts}"/></clipPath></defs>"#,
            pal.id_suffix
        );
        let _ = writeln!(svg, r#"  <polygon points="{pts}" fill="{}"/>"#, pal.floor);
        let _ = writeln!(svg, r#"  <g clip-path="url(#poly-floor-{})">"#, pal.id_suffix);
    } else {
        let _ = writeln!(
            svg,
            r#"  <rect x="{:.1}" y="{:.1}" width="{fw:.1}" height="{fh:.1}" fill="{}"/>"#,
            xf.ox, xf.oy, pal.floor
        );
    }
    let step_m = if units::imperial() { 0.3048 } else { 0.5 };
    let mut x = mx0 - (mx0 / step_m).floor() * step_m;
    while x <= room.width + 1e-6 {
        if x >= -1e-6 {
            let px = xf.x(x);
            let _ = writeln!(
                svg,
                r#"  <line x1="{px:.1}" y1="{:.1}" x2="{px:.1}" y2="{:.1}" stroke="{}" stroke-width="0.8"/>"#,
                xf.oy,
                xf.oy + fh,
                pal.grid
            );
        }
        x += step_m;
    }
    let mut y = my0 - (my0 / step_m).floor() * step_m;
    while y <= room.length + 1e-6 {
        if y >= -1e-6 {
            let py = xf.y(y);
            let _ = writeln!(
                svg,
                r#"  <line x1="{:.1}" y1="{py:.1}" x2="{:.1}" y2="{py:.1}" stroke="{}" stroke-width="0.8"/>"#,
                xf.ox,
                xf.ox + fw,
                pal.grid
            );
        }
        y += step_m;
    }
    if room.is_polygon() {
        let _ = writeln!(svg, "  </g>");
    }
    for [cx0, cy0, cx1, cy1] in room.cutout_rects() {
        let _ = writeln!(
            svg,
            r#"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}" stroke="{}" stroke-dasharray="4 4" stroke-width="1"/>"#,
            xf.x(cx0),
            xf.y(cy0),
            xf.s(cx1 - cx0),
            xf.s(cy1 - cy0),
            pal.bg,
            pal.grid
        );
    }
    draw_rulers(svg, xf, pal, room, [mx0, my0, mx1, my1], fw);
}

fn draw_rulers(svg: &mut String, xf: &Xform, pal: &Palette, room: RoomDims, main_box: [f64; 4], fw: f64) {
    let [mx0, my0, mx1, my1] = main_box;
    let major_m = if units::imperial() { 0.3048 } else { 1.0 };
    let _ = writeln!(
        svg,
        r#"  <text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="10.5" font-weight="800" letter-spacing="1.6" fill="{}">FRONT WALL</text>"#,
        xf.ox + 0.5 * fw,
        xf.oy - 32.0,
        pal.faint
    );
    let mut i = 0;
    while mx0 + i as f64 * major_m <= mx1 + 1e-4 {
        let px = xf.x(mx0 + i as f64 * major_m);
        let lbl = if i == 0 {
            "0".into()
        } else if units::imperial() {
            format!("{i}′")
        } else {
            format!("{} cm", i * 100)
        };
        let _ = writeln!(
            svg,
            r#"  <line x1="{px:.1}" y1="{:.1}" x2="{px:.1}" y2="{:.1}" stroke="{}" stroke-width="1"/>"#,
            xf.oy - 6.0,
            xf.oy,
            pal.faint
        );
        let _ = writeln!(
            svg,
            r#"  <text x="{px:.1}" y="{:.1}" text-anchor="middle" font-size="9.5" fill="{}">{lbl}</text>"#,
            xf.oy - 10.0,
            pal.muted
        );
        i += if xf.s(major_m) < 38.0 { 2 } else { 1 };
    }
    let mut j = 0;
    while my0 + j as f64 * major_m <= my1 + 1e-4 {
        let py = xf.y(my0 + j as f64 * major_m);
        let lbl = if j == 0 {
            "0".into()
        } else if units::imperial() {
            format!("{j}′")
        } else {
            format!("{} cm", j * 100)
        };
        let _ = writeln!(
            svg,
            r#"  <line x1="{:.1}" y1="{py:.1}" x2="{:.1}" y2="{py:.1}" stroke="{}" stroke-width="1"/>"#,
            xf.ox - 6.0,
            xf.ox,
            pal.faint
        );
        let _ = writeln!(
            svg,
            r#"  <text x="{:.1}" y="{:.1}" text-anchor="end" font-size="9.5" fill="{}">{lbl}</text>"#,
            xf.ox - 10.0,
            py + 3.2,
            pal.muted
        );
        j += if xf.s(major_m) < 28.0 { 2 } else { 1 };
    }
    let _ = writeln!(
        svg,
        r#"  <text x="{:.1}" y="{:.1}" text-anchor="end" font-size="10" font-weight="700" fill="{}">{}</text>"#,
        xf.x(mx1),
        xf.oy - 22.0,
        pal.text,
        escape_xml(&units::len(room.width))
    );
    let _ = writeln!(
        svg,
        r#"  <text x="{:.1}" y="{:.1}" text-anchor="end" font-size="10" font-weight="700" fill="{}">{}</text>"#,
        xf.ox - 10.0,
        xf.y(my1) + 14.0,
        pal.text,
        escape_xml(&units::len(room.length))
    );
}

pub(super) fn draw_walls(svg: &mut String, xf: &Xform, pal: &Palette, room: RoomDims) {
    for seg in room.wall_segments() {
        let (x1, y1, x2, y2) = (xf.x(seg.x0), xf.y(seg.y0), xf.x(seg.x1), xf.y(seg.y1));
        if seg.bay {
            let _ = writeln!(
                svg,
                r#"  <line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="{}" stroke-width="4.5" stroke-linecap="round"/>"#,
                pal.glass
            );
        } else {
            let _ = writeln!(
                svg,
                r#"  <line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="{}" stroke-width="3.6" stroke-linecap="square"/>"#,
                pal.wall
            );
        }
    }
}

pub(super) fn draw_objects(
    svg: &mut String,
    xf: &Xform,
    pal: &Palette,
    layout: &Layout,
    tag_by_obj: &HashMap<usize, &str>,
) {
    for (idx, o) in layout.objects.iter().enumerate() {
        if o.disabled || o.kind.is_treatment() {
            continue;
        }
        let (rx, ry, rw, rh) = (xf.x(o.x), xf.y(o.y), xf.s(o.w).max(3.0), xf.s(o.d).max(3.0));
        let (fill, stroke, dash) = match o.kind {
            ObjectKind::Rug => (pal.rug_fill, pal.rug_stroke, "4 3"),
            ObjectKind::Window => (pal.bg, pal.glass, ""),
            ObjectKind::Opening => (pal.bg, pal.rug_stroke, "4 2"),
            ObjectKind::Wall => (pal.wall, pal.wall, ""),
            _ => (pal.furn_fill, pal.furn_stroke, ""),
        };
        let dash_attr = if dash.is_empty() { String::new() } else { format!(r#" stroke-dasharray="{dash}""#) };
        let rot_attr = if o.is_rotated() {
            format!(r#" transform="rotate({:.2} {:.1} {:.1})""#, o.angle_deg, rx + 0.5 * rw, ry + 0.5 * rh)
        } else {
            String::new()
        };
        let _ = writeln!(
            svg,
            r#"  <rect x="{rx:.1}" y="{ry:.1}" width="{rw:.1}" height="{rh:.1}" rx="3" fill="{fill}" stroke="{stroke}" stroke-width="1.2"{dash_attr}{rot_attr}/>"#,
        );
        if rw >= 34.0 && rh >= 16.0 && !matches!(o.kind, ObjectKind::Window | ObjectKind::Opening) {
            let lbl = escape_xml(&layout.object_display_name(idx));
            let _ = writeln!(
                svg,
                r#"  <text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="9.5" font-weight="600" fill="{}">{lbl}</text>"#,
                rx + 0.5 * rw,
                ry + 0.5 * rh + 3.2,
                pal.muted
            );
        }
    }

    for (idx, o) in layout.objects.iter().enumerate() {
        if o.disabled || !o.kind.is_treatment() {
            continue;
        }
        let m = mounting(layout.room, o);
        let (cx, cy) = (xf.x(0.5 * (m.panel.0[0] + m.panel.1[0])), xf.y(0.5 * (m.panel.0[1] + m.panel.1[1])));
        let rw = xf.s(m.panel.1[0] - m.panel.0[0]).max(6.0);
        let rh = xf.s(m.panel.1[1] - m.panel.0[1]).max(6.0);
        let (rx, ry) = (cx - 0.5 * rw, cy - 0.5 * rh);
        let dash = if o.is_overhead() { r#" stroke-dasharray="4 3""# } else { "" };
        let rot_attr = if o.is_rotated() {
            format!(r#" transform="rotate({:.2} {cx:.1} {cy:.1})""#, o.angle_deg)
        } else {
            String::new()
        };
        let _ = writeln!(
            svg,
            r#"  <rect x="{rx:.1}" y="{ry:.1}" width="{rw:.1}" height="{rh:.1}" rx="2.5" fill="{}" stroke="{}" stroke-width="1.6"{dash}{rot_attr}/>"#,
            pal.panel_fill, pal.panel_stroke
        );
        if let Some(&tag) = tag_by_obj.get(&idx) {
            let (cx, cy) = (rx + 0.5 * rw, ry + 0.5 * rh);
            let _ = writeln!(
                svg,
                r#"  <rect x="{:.1}" y="{:.1}" width="22" height="14" rx="4" fill="{}" stroke="{}" stroke-width="1"/>"#,
                cx - 11.0,
                cy - 7.0,
                pal.pill_bg,
                pal.panel_stroke
            );
            let _ = writeln!(
                svg,
                r#"  <text x="{cx:.1}" y="{:.1}" text-anchor="middle" font-size="9" font-weight="800" fill="{}">{}</text>"#,
                cy + 3.2,
                pal.panel_stroke,
                escape_xml(tag)
            );
        }
    }
}

pub(super) fn draw_triangle_and_items(
    svg: &mut String,
    xf: &Xform,
    pal: &Palette,
    placer: &mut PillPlacer,
    layout: &Layout,
    analysis: &Analysis,
) {
    let l = layout.speakers.iter().find(|s| !s.disabled && s.role == Role::Left);
    let r = layout.speakers.iter().find(|s| !s.disabled && s.role == Role::Right);
    if let (Some(l), Some(r)) = (l, r) {
        let angle = analysis.stereo_angle_deg.unwrap_or(60.0);
        let lr_lbl = format!("{} · {angle:.0}°", units::len(l.pos.dist(&r.pos)));
        draw_dim_line(svg, xf, pal, placer, l.pos.x, l.pos.y, r.pos.x, r.pos.y, &lr_lbl, pal.tri_stroke);
        draw_dim_line(
            svg,
            xf,
            pal,
            placer,
            l.pos.x,
            l.pos.y,
            layout.seat.x,
            layout.seat.y,
            &units::len(l.pos.dist(&layout.seat)),
            pal.tri_stroke,
        );
        draw_dim_line(
            svg,
            xf,
            pal,
            placer,
            r.pos.x,
            r.pos.y,
            layout.seat.x,
            layout.seat.y,
            &units::len(r.pos.dist(&layout.seat)),
            pal.tri_stroke,
        );
    }

    let (sx, sy) = (xf.x(layout.seat.x), xf.y(layout.seat.y));
    let _ = writeln!(
        svg,
        r#"  <circle cx="{sx:.1}" cy="{sy:.1}" r="11" fill="{}" stroke="{}" stroke-width="2"/>"#,
        pal.seat_fill, pal.seat_stroke
    );
    let _ = writeln!(svg, r#"  <circle cx="{sx:.1}" cy="{sy:.1}" r="3.5" fill="{}"/>"#, pal.text);
    let _ = writeln!(
        svg,
        r#"  <text x="{sx:.1}" y="{:.1}" text-anchor="middle" font-size="9.5" font-weight="750" fill="{}">{}</text>"#,
        sy + 23.0,
        pal.text,
        escape_xml(&layout.seat_display_name())
    );

    for (i, sp) in layout.speakers.iter().enumerate() {
        if sp.disabled {
            continue;
        }
        let col = speaker_hex(&layout.speakers, i).0;
        let dir = layout.speaker_dir_xy(i);
        let c = sp.cabinet_corners(dir);
        let pts = format!(
            "{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
            xf.x(c[0].0),
            xf.y(c[0].1),
            xf.x(c[1].0),
            xf.y(c[1].1),
            xf.x(c[3].0),
            xf.y(c[3].1),
            xf.x(c[2].0),
            xf.y(c[2].1),
        );
        let _ = writeln!(
            svg,
            r#"  <polygon points="{pts}" fill="{col}2b" stroke="{col}" stroke-width="2" stroke-linejoin="round"/>"#
        );
        let _ = writeln!(
            svg,
            r#"  <line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{col}" stroke-width="3.4" stroke-linecap="round"/>"#,
            xf.x(c[0].0),
            xf.y(c[0].1),
            xf.x(c[1].0),
            xf.y(c[1].1),
        );
        let (px, py) = (xf.x(sp.pos.x), xf.y(sp.pos.y));
        let _ = writeln!(svg, r#"  <circle cx="{px:.1}" cy="{py:.1}" r="2.8" fill="{col}"/>"#);
        let ly = py - xf.s(0.5 * sp.depth()).max(12.0) - 6.0;
        let _ = writeln!(
            svg,
            r#"  <text x="{px:.1}" y="{ly:.1}" text-anchor="middle" font-size="10.5" font-weight="800" fill="{col}">{}</text>"#,
            escape_xml(&layout.speaker_short_label(i))
        );
    }
}

pub(super) fn draw_tape_and_moves(
    svg: &mut String,
    xf: &Xform,
    pal: &Palette,
    placer: &mut PillPlacer,
    layout: &Layout,
    compare_layout: Option<&Layout>,
) {
    let mut push_pair = |x: f64, y: f64, col: &str| {
        let [dl, dr, df, db] = wall_reach(layout.room, x, y);
        if dl <= dr && dl >= 0.03 {
            draw_dim_line(svg, xf, pal, placer, x - dl, y, x, y, &units::len(dl), col);
        } else if dr >= 0.03 {
            draw_dim_line(svg, xf, pal, placer, x, y, x + dr, y, &units::len(dr), col);
        }
        if df <= db && df >= 0.03 {
            draw_dim_line(svg, xf, pal, placer, x, y - df, x, y, &units::len(df), col);
        } else if db >= 0.03 {
            draw_dim_line(svg, xf, pal, placer, x, y, x, y + db, &units::len(db), col);
        }
    };
    push_pair(layout.seat.x, layout.seat.y, pal.faint);
    for (i, sp) in layout.speakers.iter().enumerate() {
        if !sp.disabled {
            push_pair(sp.pos.x, sp.pos.y, speaker_hex(&layout.speakers, i).0);
        }
    }
    for o in &layout.objects {
        if o.disabled || !o.is_wall_panel() {
            continue;
        }
        let (cx, cy) = o.centre();
        let Some(w) = mounting(layout.room, o).backing else {
            if let Some(seg) = sph_core::mounting::angled_backing_segment(layout.room, o) {
                let len = seg.len().max(1e-6);
                let (tx, ty) = ((seg.x1 - seg.x0) / len, (seg.y1 - seg.y0) / len);
                let proj = ((cx - seg.x0) * tx + (cy - seg.y0) * ty).clamp(0.0, len);
                let (wx, wy) = (seg.x0 + tx * proj, seg.y0 + ty * proj);
                if proj <= len - proj && proj >= 0.05 {
                    draw_dim_line(svg, xf, pal, placer, seg.x0, seg.y0, wx, wy, &units::len(proj), pal.panel_stroke);
                } else if len - proj >= 0.05 {
                    draw_dim_line(
                        svg,
                        xf,
                        pal,
                        placer,
                        wx,
                        wy,
                        seg.x1,
                        seg.y1,
                        &units::len(len - proj),
                        pal.panel_stroke,
                    );
                }
            }
            continue;
        };
        let [dl, dr, df, db] = wall_reach(layout.room, cx, cy);
        match w {
            Wall::Left | Wall::Right => {
                let wx = if w == Wall::Left { cx - dl } else { cx + dr };
                if df <= db && df >= 0.05 {
                    draw_dim_line(svg, xf, pal, placer, wx, cy - df, wx, cy, &units::len(df), pal.panel_stroke);
                } else if db >= 0.05 {
                    draw_dim_line(svg, xf, pal, placer, wx, cy, wx, cy + db, &units::len(db), pal.panel_stroke);
                }
            }
            Wall::Front | Wall::Back => {
                let wy = if w == Wall::Front { cy - df } else { cy + db };
                if dl <= dr && dl >= 0.05 {
                    draw_dim_line(svg, xf, pal, placer, cx - dl, wy, cx, wy, &units::len(dl), pal.panel_stroke);
                } else if dr >= 0.05 {
                    draw_dim_line(svg, xf, pal, placer, cx, wy, cx + dr, wy, &units::len(dr), pal.panel_stroke);
                }
            }
        }
    }
    if let Some(ref_l) = compare_layout.filter(|r| footprints_match(r.room, layout.room)) {
        draw_move_arrows(svg, xf, pal, ref_l, layout);
    }
}

fn draw_move_arrows(svg: &mut String, xf: &Xform, pal: &Palette, ref_l: &Layout, cur: &Layout) {
    let mut draw_move = |x1: f64, y1: f64, x2: f64, y2: f64| {
        let (px1, py1, px2, py2) = (xf.x(x1), xf.y(y1), xf.x(x2), xf.y(y2));
        let _ = writeln!(
            svg,
            r#"  <circle cx="{px1:.1}" cy="{py1:.1}" r="6" fill="none" stroke="{}" stroke-width="1.6" stroke-dasharray="3 2"/>"#,
            pal.amber
        );
        let _ = writeln!(
            svg,
            r#"  <line x1="{px1:.1}" y1="{py1:.1}" x2="{px2:.1}" y2="{py2:.1}" stroke="{}" stroke-width="2" marker-end="url(#ss-arrow-{})"/>"#,
            pal.amber, pal.id_suffix
        );
    };
    if (cur.seat.x - ref_l.seat.x).hypot(cur.seat.y - ref_l.seat.y) > 0.02 {
        draw_move(ref_l.seat.x, ref_l.seat.y, cur.seat.x, cur.seat.y);
    }
    for (ci, csp) in cur.speakers.iter().enumerate() {
        if csp.disabled {
            continue;
        }
        let occ = cur.speakers[..ci].iter().filter(|s| !s.disabled && s.role == csp.role).count();
        if let Some(rsp) = ref_l.speakers.iter().filter(|s| !s.disabled && s.role == csp.role).nth(occ) {
            if (csp.pos.x - rsp.pos.x).hypot(csp.pos.y - rsp.pos.y) > 0.02 {
                draw_move(rsp.pos.x, rsp.pos.y, csp.pos.x, csp.pos.y);
            }
        }
    }
}
