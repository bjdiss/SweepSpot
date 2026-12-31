//! Tape-measure placement rows, room geometry descriptions, and acoustic treatment schedules.

use super::model::{speaker_hex, HexColor, PlacementRow, TreatmentRow};
use crate::planner_view::wall_reach;
use sph_core::channels::Role;
use sph_core::floor_covering::FloorCovering;
use sph_core::mounting::mounting;
use sph_core::planner::{Analysis, Layout, RoomObject, Wall, WallConstruction};
use sph_core::room::{Ceiling, Footprint, RoomDims};
use sph_core::units;
use std::collections::BTreeMap;

pub(super) fn describe_arch(layout: &Layout) -> String {
    let r = layout.room;
    let mut bits = Vec::new();
    match r.footprint {
        Footprint::Rectangle => {}
        Footprint::LShape { .. } => bits.push("L-shaped"),
        Footprint::UShape { .. } => {
            if r.cutout_rects().len() > 1 {
                bits.push("Multi-notch");
            } else {
                bits.push("U-shaped");
            }
        }
        Footprint::Polygon(_) => bits.push("Custom walls"),
    }
    if r.bay.is_some() || r.extra_bays.iter().any(|b| b.is_some()) {
        bits.push("Bay window");
    }
    match r.ceiling {
        Ceiling::Flat => {}
        Ceiling::Slanted { .. } => bits.push("Sloped ceiling"),
        Ceiling::Gable { .. } => bits.push("Gable ceiling"),
        Ceiling::DoubleGable { .. } => bits.push("Attic ceiling"),
    }
    bits.push(match layout.floor_covering {
        FloorCovering::Hard => "Hard floor",
        FloorCovering::ThinCarpet => "Thin carpet",
        FloorCovering::Carpet => "Carpet",
        FloorCovering::CarpetOnUnderlay => "Carpet on underlay",
    });
    bits.push(match layout.wall_construction {
        WallConstruction::Standard => "Standard walls",
        WallConstruction::Concrete => "Concrete / masonry walls",
        WallConstruction::Drywall => "Drywall / stud walls",
        WallConstruction::OpenTimber => "Light timber walls",
    });
    bits.join(" · ")
}

pub(super) fn describe_room_dims(r: RoomDims) -> String {
    let [mx0, my0, mx1, my1] = r.main_box();
    let h = if r.is_flat() {
        units::len(r.height)
    } else {
        format!("{}–{}", units::len(r.min_height()), units::len(r.max_height()))
    };
    format!("{} × {} × {h} (W × L × H)", units::len(mx1 - mx0), units::len(my1 - my0))
}

pub(super) fn nearest_wall_texts(room: RoomDims, x: f64, y: f64) -> (String, String) {
    let [dl, dr, df, db] = wall_reach(room, x, y);
    let side =
        if dl <= dr { format!("Left wall: {}", units::len(dl)) } else { format!("Right wall: {}", units::len(dr)) };
    let fb =
        if df <= db { format!("Front wall: {}", units::len(df)) } else { format!("Back wall: {}", units::len(db)) };
    (side, fb)
}

pub(super) fn build_triangle_summary(layout: &Layout, analysis: &Analysis) -> String {
    let l = layout.speakers.iter().find(|s| !s.disabled && s.role == Role::Left);
    let r = layout.speakers.iter().find(|s| !s.disabled && s.role == Role::Right);
    let (Some(l), Some(r)) = (l, r) else {
        return String::new();
    };
    let angle = analysis.stereo_angle_deg.unwrap_or_else(|| {
        let a = (l.pos.x - layout.seat.x).atan2(layout.seat.y - l.pos.y);
        let b = (r.pos.x - layout.seat.x).atan2(layout.seat.y - r.pos.y);
        let d = (b - a).abs();
        (if d > std::f64::consts::PI { 2.0 * std::f64::consts::PI - d } else { d }).to_degrees()
    });
    format!(
        "L–R spacing {} · L–Seat {} · R–Seat {} · Stereo angle {angle:.0}°",
        units::len(l.pos.dist(&r.pos)),
        units::len(l.pos.dist(&layout.seat)),
        units::len(r.pos.dist(&layout.seat)),
    )
}

pub(super) fn build_placements(layout: &Layout) -> Vec<PlacementRow> {
    let mut rows = Vec::with_capacity(1 + layout.speakers.len());
    let (s_side, s_fb) = nearest_wall_texts(layout.room, layout.seat.x, layout.seat.y);
    rows.push(PlacementRow {
        tag: "Seat".into(),
        name: layout.seat_display_name(),
        kind_label: "Listening position (ear reference)".into(),
        color: HexColor("#64748b"),
        wall_side: s_side,
        wall_fb: s_fb,
        height_note: format!("Ear height {}", units::len(layout.seat.z)),
        aim_note: format!("Faces {}", layout.anchor().name()),
        seat_dist: "Reference".into(),
        extra_note: match layout.area {
            1 => "3-seat listening area".into(),
            2 => "5-seat listening area".into(),
            _ => "Single seat".into(),
        },
    });

    for (i, sp) in layout.speakers.iter().enumerate() {
        if sp.disabled {
            continue;
        }
        let (side, fb) = nearest_wall_texts(layout.room, sp.pos.x, sp.pos.y);
        let dist_seat = units::len(sp.pos.dist(&layout.seat));
        let col = speaker_hex(&layout.speakers, i);
        let tag = layout.speaker_short_label(i);
        let name = layout.speaker_display_name(i);

        if sp.role.is_sub() {
            let facing = layout.sub_facing_wall(i);
            let dir = layout.speaker_dir_xy(i);
            let (aim_note, gap_note) = match layout.sub_driver_wall_gap(i) {
                Some((w, g)) if g > 1.5 => {
                    let rear_x = sp.pos.x - dir.0 * (sp.depth() * 0.5);
                    let rear_y = sp.pos.y - dir.1 * (sp.depth() * 0.5);
                    let [rl, rr, rf, rb] = wall_reach(layout.room, rear_x, rear_y);
                    let min_rear = rl.min(rr).min(rf).min(rb);
                    (
                        format!("Driver faces room (toward {})", w.name()),
                        format!("Rear clearance ~{}", units::len(min_rear)),
                    )
                }
                Some((w, g)) => (
                    format!("Driver faces {}", facing.name()),
                    format!("Driver {} clear of {}", units::len(g), w.name()),
                ),
                None => (format!("Driver faces {}", facing.name()), String::new()),
            };
            rows.push(PlacementRow {
                tag,
                name,
                kind_label: format!("Subwoofer ({} × {})", units::len(sp.width()), units::len(sp.depth())),
                color: col,
                wall_side: side,
                wall_fb: fb,
                height_note: format!(
                    "Driver height {} · Bottom {}",
                    units::len(sp.pos.z),
                    units::len(sp.cabinet_bottom_z())
                ),
                aim_note,
                seat_dist: dist_seat,
                extra_note: gap_note,
            });
        } else {
            let dir = layout.speaker_dir_xy(i);
            let toe = layout.speaker_toe_deg(i);
            let tilt = layout.speaker_tilt_deg(i);
            let toe_mode = if sp.toe_deg.is_some() { "" } else { " (auto)" };
            let toe_str = if toe.abs() < 0.5 {
                "0° straight".into()
            } else if toe > 0.0 {
                format!("{toe:.0}° toe-in{toe_mode}")
            } else {
                format!("{:.0}° toe-out{toe_mode}", -toe)
            };
            let tilt_str = if tilt.abs() < 0.5 { "0° level".into() } else { format!("{tilt:+.0}° tilt") };
            let kind_label = if sp.is_tower() {
                "Floorstanding tower".into()
            } else if sp.stand_disabled {
                "Bookshelf (no floor stand)".into()
            } else if let Some(sh) = sp.stand_height_m {
                format!("Bookshelf on {} stand", units::len(sh))
            } else {
                "Bookshelf on stand".into()
            };
            let rear_x = sp.pos.x - dir.0 * sp.depth();
            let rear_y = sp.pos.y - dir.1 * sp.depth();
            let [rl, rr, rf, rb] = wall_reach(layout.room, rear_x, rear_y);
            let min_rear = rl.min(rr).min(rf).min(rb);
            rows.push(PlacementRow {
                tag,
                name,
                kind_label,
                color: col,
                wall_side: side,
                wall_fb: fb,
                height_note: format!("Tweeter {} · Bottom {}", units::len(sp.pos.z), units::len(sp.cabinet_bottom_z())),
                aim_note: format!("{toe_str} · {tilt_str}"),
                seat_dist: dist_seat,
                extra_note: format!(
                    "Measured to front face · Cabinet {} deep · Rear clearance ~{}",
                    units::len(sp.depth()),
                    units::len(min_rear)
                ),
            });
        }
    }
    rows
}

fn panel_type_label(layout: &Layout, o: &RoomObject) -> String {
    if let Some(id) = o.panel_type {
        if let Some(pt) = layout.panel_types.iter().find(|p| p.id == id) {
            return pt.name.clone();
        }
    }
    if o.is_ceiling_soffit() {
        "Ceiling–wall soffit trap".into()
    } else if o.is_vertical_soffit() {
        "Corner soffit bass trap".into()
    } else if o.is_ceiling_panel() {
        let th = o.thickness.unwrap_or_else(|| o.kind.nominal_thickness_m().unwrap_or(0.10));
        format!("Ceiling absorber ({} thick)", units::small(th))
    } else {
        o.kind.name().to_string()
    }
}

fn describe_wall_panel_location(room: RoomDims, o: &RoomObject, wall: Wall) -> String {
    let (cx, cy) = o.centre();
    let [dl, dr, df, db] = wall_reach(room, cx, cy);
    match wall {
        Wall::Left | Wall::Right => {
            let side_lbl = if wall == Wall::Left { "Left wall" } else { "Right wall" };
            let half = 0.5 * o.d;
            if df <= db {
                format!(
                    "{side_lbl} · centre {} from front ({}–{})",
                    units::len(df),
                    units::len((df - half).max(0.0)),
                    units::len(df + half)
                )
            } else {
                format!(
                    "{side_lbl} · centre {} from back ({}–{})",
                    units::len(db),
                    units::len((db - half).max(0.0)),
                    units::len(db + half)
                )
            }
        }
        Wall::Front | Wall::Back => {
            let wall_lbl = if wall == Wall::Front { "Front wall" } else { "Back wall" };
            let half = 0.5 * o.w;
            if dl <= dr {
                format!(
                    "{wall_lbl} · centre {} from left ({}–{})",
                    units::len(dl),
                    units::len((dl - half).max(0.0)),
                    units::len(dl + half)
                )
            } else {
                format!(
                    "{wall_lbl} · centre {} from right ({}–{})",
                    units::len(dr),
                    units::len((dr - half).max(0.0)),
                    units::len(dr + half)
                )
            }
        }
    }
}

pub(super) fn build_treatments(layout: &Layout) -> (Vec<String>, Vec<TreatmentRow>) {
    let mut rows = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut p_n, mut c_n, mut bt_n, mut cb_n) = (0usize, 0usize, 0usize, 0usize);

    for (idx, o) in layout.objects.iter().enumerate() {
        if o.disabled || !o.kind.is_treatment() {
            continue;
        }
        let m = mounting(layout.room, o);
        let (z_lo, z_hi) = m.panel_z();
        let mat = panel_type_label(layout, o);
        let (tag, size_text, location_text, mount_text, shop_key) = if o.is_ceiling_panel() {
            c_n += 1;
            let th = o.thickness.unwrap_or_else(|| o.kind.nominal_thickness_m().unwrap_or(0.10));
            let (s_side, s_fb) = nearest_wall_texts(layout.room, o.centre().0, o.centre().1);
            let gap = if m.gap > 0.005 { format!(" · {} air gap", units::small(m.gap)) } else { " · flush".into() };
            let size = format!("{} × {} × {}", units::len(o.w), units::len(o.d), units::small(th));
            (
                format!("C{c_n}"),
                size.clone(),
                format!("Ceiling · {s_side}, {s_fb}"),
                format!("Underside {} off floor{gap}", units::len(z_lo)),
                format!("Ceiling panel ({size}) — {mat}"),
            )
        } else if o.is_ceiling_soffit() {
            cb_n += 1;
            let (s_side, s_fb) = nearest_wall_texts(layout.room, o.centre().0, o.centre().1);
            let size = format!(
                "{} × {} × {} drop",
                units::len(o.w.max(o.d)),
                units::len(o.w.min(o.d)),
                units::len(z_hi - z_lo)
            );
            (
                format!("CB{cb_n}"),
                size.clone(),
                format!("Ceiling corner · {s_side}, {s_fb}"),
                format!("Bottom {} to ceiling {}", units::len(z_lo), units::len(z_hi)),
                format!("Ceiling soffit bass trap ({size})"),
            )
        } else if o.is_vertical_soffit() {
            bt_n += 1;
            let (s_side, s_fb) = nearest_wall_texts(layout.room, o.centre().0, o.centre().1);
            let size = format!("{} × {} × {} tall", units::len(o.w), units::len(o.d), units::len(z_hi - z_lo));
            (
                format!("BT{bt_n}"),
                size.clone(),
                format!("Corner · {s_side}, {s_fb}"),
                format!("Bottom {} to top {}", units::len(z_lo), units::len(z_hi)),
                format!("Corner bass trap ({size})"),
            )
        } else {
            p_n += 1;
            let size =
                format!("{} × {} × {}", units::len(o.w.max(o.d)), units::len(z_hi - z_lo), units::small(o.w.min(o.d)));
            let loc = match m.backing {
                Some(w) => describe_wall_panel_location(layout.room, o, w),
                None => match sph_core::mounting::angled_backing_segment(layout.room, o) {
                    Some(seg) => {
                        let (cx, cy) = o.centre();
                        let len = seg.len().max(1e-6);
                        let (tx, ty) = ((seg.x1 - seg.x0) / len, (seg.y1 - seg.y0) / len);
                        let proj = ((cx - seg.x0) * tx + (cy - seg.y0) * ty).clamp(0.0, len);
                        let dist = proj.min(len - proj);
                        let half = 0.5 * o.w.max(o.d);
                        format!(
                            "Angled wall · centre {} from corner ({}–{})",
                            units::len(dist),
                            units::len((dist - half).max(0.0)),
                            units::len(dist + half)
                        )
                    }
                    None => {
                        let (s_side, s_fb) = nearest_wall_texts(layout.room, o.centre().0, o.centre().1);
                        format!("Freestanding · {s_side}, {s_fb}")
                    }
                },
            };
            let gap = if m.gap > 0.005 { format!(" · {} air gap", units::small(m.gap)) } else { " · flush".into() };
            (
                format!("P{p_n}"),
                size.clone(),
                loc,
                format!("Bottom {} to top {}{gap}", units::len(z_lo), units::len(z_hi)),
                format!("Wall panel ({size}) — {mat}"),
            )
        };
        *counts.entry(shop_key).or_insert(0) += 1;
        rows.push(TreatmentRow {
            tag,
            name: layout.object_display_name(idx),
            object_index: idx,
            size_text,
            material_text: mat,
            location_text,
            mount_text,
        });
    }
    let shopping_list = counts.into_iter().map(|(k, n)| format!("{n}× {k}")).collect();
    (shopping_list, rows)
}
