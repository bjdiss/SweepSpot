//! Room geometry, wall/object enum parsers, and layout sanitization diff helpers for MCP tools.

use crate::tools::helpers::{opt_f64, opt_length_m, opt_str, parse_length_m_value};
use serde_json::Value;
use sph_core::coupled_space::CoupledSpace;
use sph_core::layout_file::sanitize_layout;
use sph_core::planner::{Anchor, Drapes, Layout, Mount, ObjectKind, Wall, WindowSpec};
use sph_core::room::{
    Bay, Ceiling, CutoutCorner, Footprint, RidgeAxis, RoomDims, RoomPolygon, SlopeWall, WallNotch, MIN_POLY_AREA_M2,
};

pub fn parse_wall(s: &str) -> Result<Wall, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "left" => Ok(Wall::Left),
        "right" => Ok(Wall::Right),
        "front" => Ok(Wall::Front),
        "back" => Ok(Wall::Back),
        other => Err(format!("unknown wall '{other}' (expected left, right, front, back)")),
    }
}

pub fn parse_slope_wall(s: &str) -> Result<SlopeWall, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "front" => Ok(SlopeWall::Front),
        "back" => Ok(SlopeWall::Back),
        "left" => Ok(SlopeWall::Left),
        "right" => Ok(SlopeWall::Right),
        other => Err(format!("unknown wall '{other}' (expected front, back, left, right)")),
    }
}

pub fn parse_anchor(s: &str) -> Result<Anchor, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "front" | "front_wall" => Ok(Anchor::FrontWall),
        "front_right" => Ok(Anchor::FrontRight),
        "right" | "right_wall" => Ok(Anchor::RightWall),
        "back_right" => Ok(Anchor::BackRight),
        "back" | "back_wall" => Ok(Anchor::BackWall),
        "back_left" => Ok(Anchor::BackLeft),
        "left" | "left_wall" => Ok(Anchor::LeftWall),
        "front_left" => Ok(Anchor::FrontLeft),
        other => Err(format!("unknown anchor '{other}'")),
    }
}

pub fn parse_object_kind(s: &str) -> Result<ObjectKind, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "bed" => Ok(ObjectKind::Bed),
        "desk" => Ok(ObjectKind::Desk),
        "cabinet" => Ok(ObjectKind::Cabinet),
        "door" => Ok(ObjectKind::Door),
        "rug" => Ok(ObjectKind::Rug),
        "sofa" | "couch" => Ok(ObjectKind::Sofa),
        "soffit" | "bass_trap" => Ok(ObjectKind::Soffit),
        "panel5" | "panel_5" | "5cm" => Ok(ObjectKind::Panel5),
        "panel10" | "panel_10" | "10cm" => Ok(ObjectKind::Panel10),
        "panel15" | "panel_15" | "15cm" => Ok(ObjectKind::Panel15),
        "window" => Ok(ObjectKind::Window),
        "tv_console" | "tvconsole" => Ok(ObjectKind::TvConsole),
        "tv" => Ok(ObjectKind::Tv),
        "opening" | "wall_opening" => Ok(ObjectKind::Opening),
        "dining_table" | "table" => Ok(ObjectKind::DiningTable),
        "chair" => Ok(ObjectKind::Chair),
        "bookshelf" | "bookcase" => Ok(ObjectKind::Bookshelf),
        "wall" | "partition" => Ok(ObjectKind::Wall),
        other => Err(format!("unknown object kind '{other}'")),
    }
}

pub fn parse_mount(s: &str) -> Result<Mount, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "wall" => Ok(Mount::Wall),
        "ceiling" => Ok(Mount::Ceiling),
        "ceiling_corner" | "ceilingcorner" => Ok(Mount::CeilingCorner),
        other => Err(format!("unknown mount '{other}' (expected wall, ceiling, ceiling_corner)")),
    }
}

pub fn parse_coupled_space(s: &str) -> Result<CoupledSpace, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "free_space" | "freespace" | "none" => Ok(CoupledSpace::FreeSpace),
        "small_hall" | "smallhall" | "hallway" => Ok(CoupledSpace::SmallHall),
        "adjacent_room" | "adjacentroom" | "room" => Ok(CoupledSpace::AdjacentRoom),
        "stairwell" => Ok(CoupledSpace::Stairwell),
        "open_plan" | "openplan" => Ok(CoupledSpace::OpenPlan),
        other => Err(format!(
            "unknown coupled space '{other}' (expected free_space, small_hall, adjacent_room, stairwell, open_plan)"
        )),
    }
}

/// Parse `RoomObject::facing` (`0` = +Y / back, `1` = -X / left, `2` = -Y / front, `3` = +X / right).
pub fn parse_facing(v: &Value) -> Result<u8, String> {
    if let Some(n) = v.as_u64() {
        return match n {
            0..=3 => Ok(n as u8),
            other => Err(format!("facing must be 0..=3 (got {other})")),
        };
    }
    if let Some(s) = v.as_str() {
        return match s.trim().to_ascii_lowercase().as_str() {
            "back" | "+y" => Ok(0),
            "left" | "-x" => Ok(1),
            "front" | "-y" => Ok(2),
            "right" | "+x" => Ok(3),
            other => Err(format!("unknown facing '{other}' (expected 0..=3 or front, back, left, right)")),
        };
    }
    Err("facing must be an integer 0..=3 or wall name (front, back, left, right)".into())
}

fn parse_drapes(s: &str) -> Result<Drapes, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "none" | "off" => Ok(Drapes::None),
        "light" | "sheer" | "thin" => Ok(Drapes::Light),
        "heavy" | "lined" | "thick" => Ok(Drapes::Heavy),
        other => Err(format!("unknown drapes '{other}' (expected none, light, heavy)")),
    }
}

pub fn parse_window_spec(v: &Value, base: WindowSpec) -> Result<WindowSpec, String> {
    let obj = v.as_object().ok_or("window must be an object")?;
    let mut spec = base;
    if let Some(dv) = obj.get("double") {
        spec.double = dv.as_bool().ok_or("window.double must be a boolean")?;
    }
    if let Some(dr) = obj.get("drapes") {
        let s = dr.as_str().ok_or("window.drapes must be a string (none, light, heavy)")?;
        spec.drapes = parse_drapes(s)?;
    }
    if let Some(dc) = obj.get("drapes_closed") {
        spec.drapes_closed = dc.as_bool().ok_or("window.drapes_closed must be a boolean")?;
    }
    if let Some(sill_m) = opt_length_m(v, &["sill", "sill_m"], Some("sill_cm"))? {
        spec.sill = sill_m.max(0.0);
    }
    Ok(spec)
}

fn parse_cutout_corner(s: &str) -> Result<CutoutCorner, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "front_left" | "fl" => Ok(CutoutCorner::FrontLeft),
        "front_right" | "fr" => Ok(CutoutCorner::FrontRight),
        "back_left" | "bl" => Ok(CutoutCorner::BackLeft),
        "back_right" | "br" => Ok(CutoutCorner::BackRight),
        other => {
            Err(format!("unknown cutout corner '{other}' (expected front_left, front_right, back_left, back_right)"))
        }
    }
}

fn parse_ridge_axis(s: &str) -> Result<RidgeAxis, String> {
    match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "width" | "x" | "left_to_right" => Ok(RidgeAxis::LeftToRight),
        "length" | "y" | "front_to_back" => Ok(RidgeAxis::FrontToBack),
        other => Err(format!("unknown ridge axis '{other}' (expected front_to_back, left_to_right)")),
    }
}

fn req_length_m(v: &Value, keys: &[&str], cm_key: Option<&str>, ctx: &str) -> Result<f64, String> {
    opt_length_m(v, keys, cm_key)?.ok_or_else(|| format!("{ctx} requires '{}'", keys[0]))
}

pub fn parse_ceiling(v: &Value) -> Result<Ceiling, String> {
    if let Ok(c) = serde_json::from_value::<Ceiling>(v.clone()) {
        return Ok(c);
    }
    if !v.is_object() {
        return Err("ceiling must be an object".into());
    }
    let kind = opt_str(v, "type").or_else(|| opt_str(v, "kind")).unwrap_or("flat");
    match kind.to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "flat" => Ok(Ceiling::Flat),
        "slanted" => {
            let high_wall = opt_str(v, "high_wall").map(parse_slope_wall).transpose()?.unwrap_or(SlopeWall::Back);
            let high_height =
                req_length_m(v, &["high_height", "high_height_m"], Some("high_height_cm"), "slanted ceiling")?;
            Ok(Ceiling::Slanted { high_wall, high_height })
        }
        "gable" => {
            let ridge = opt_str(v, "ridge").map(parse_ridge_axis).transpose()?.unwrap_or(RidgeAxis::FrontToBack);
            let peak_height =
                req_length_m(v, &["peak_height", "peak_height_m"], Some("peak_height_cm"), "gable ceiling")?;
            Ok(Ceiling::Gable { ridge, peak_height })
        }
        "double_gable" | "doublegable" => {
            let flat_height =
                req_length_m(v, &["flat_height", "flat_height_m"], Some("flat_height_cm"), "double_gable")?;
            let slope_run = req_length_m(v, &["slope_run", "slope_run_m"], Some("slope_run_cm"), "double_gable")?;
            Ok(Ceiling::DoubleGable { flat_height, slope_run })
        }
        other => Err(format!("unknown ceiling type '{other}' (expected flat, slanted, gable, double_gable)")),
    }
}

fn validate_and_normalize_polygon(poly: RoomPolygon) -> Result<(Footprint, Option<(f64, f64)>), String> {
    let Some((norm, _dx, _dy, norm_w, norm_l)) = poly.normalized_with_shift() else {
        return Err("invalid polygon: needs 3..=24 finite non-degenerate vertices with non-zero area".into());
    };
    let area = norm.area();
    if area < MIN_POLY_AREA_M2 - 1e-6 {
        return Err(format!("polygon area {area:.2} m² is below minimum {MIN_POLY_AREA_M2:.2} m²"));
    }
    if !norm.is_simple() {
        return Err("invalid polygon: edges must be >= 0.08 m, non-collinear, and not self-intersecting".into());
    }
    Ok((Footprint::Polygon(norm), Some((norm_w, norm_l))))
}

fn parse_polygon_verts(arr: &[Value]) -> Result<RoomPolygon, String> {
    let mut pts = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let pair = item
            .as_array()
            .filter(|p| p.len() == 2)
            .ok_or_else(|| format!("polygon vertex {i} must be a 2-element array [x, y]"))?;
        let x = parse_length_m_value(&pair[0]).map_err(|e| format!("invalid polygon vertex {i} x: {e}"))?;
        let y = parse_length_m_value(&pair[1]).map_err(|e| format!("invalid polygon vertex {i} y: {e}"))?;
        pts.push([x, y]);
    }
    RoomPolygon::from_slice(&pts).ok_or_else(|| {
        format!("polygon requires 3..={} finite vertices (got {})", sph_core::room::MAX_POLY_VERTS, pts.len())
    })
}

pub fn parse_footprint(v: &Value) -> Result<(Footprint, Option<(f64, f64)>), String> {
    if let Ok(fp) = serde_json::from_value::<Footprint>(v.clone()) {
        return match fp {
            Footprint::Polygon(poly) => validate_and_normalize_polygon(poly),
            other => Ok((other, None)),
        };
    }
    if !v.is_object() {
        return Err("footprint must be an object".into());
    }
    let kind = opt_str(v, "type").or_else(|| opt_str(v, "kind")).unwrap_or("rectangular");
    match kind.to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "rectangular" | "rectangle" | "rect" => Ok((Footprint::Rectangle, None)),
        "l_shape" | "lshape" => {
            let corner = opt_str(v, "corner").map(parse_cutout_corner).transpose()?.unwrap_or(CutoutCorner::BackRight);
            let cut_width = req_length_m(v, &["cut_width", "cut_w"], Some("cut_width_cm"), "l_shape")?;
            let cut_length = req_length_m(v, &["cut_length", "cut_l"], Some("cut_length_cm"), "l_shape")?;
            Ok((Footprint::LShape { corner, cut_width, cut_length }, None))
        }
        "u_shape" | "ushape" => {
            let side = opt_str(v, "side").map(parse_slope_wall).transpose()?.unwrap_or(SlopeWall::Back);
            let notch_width = req_length_m(v, &["notch_width", "width"], Some("notch_width_cm"), "u_shape")?;
            let notch_depth = req_length_m(v, &["notch_depth", "depth"], Some("notch_depth_cm"), "u_shape")?;
            let notch_offset = opt_length_m(v, &["notch_offset", "offset"], Some("notch_offset_cm"))?.unwrap_or(0.0);
            Ok((Footprint::UShape { side, notch_width, notch_depth, notch_offset }, None))
        }
        "polygon" => {
            let verts = v
                .get("verts")
                .or_else(|| v.get("vertices"))
                .and_then(Value::as_array)
                .ok_or("polygon requires 'verts' (or 'vertices') array of [x, y]")?;
            let poly = parse_polygon_verts(verts)?;
            validate_and_normalize_polygon(poly)
        }
        other => Err(format!("unknown footprint type '{other}' (expected rectangle, l_shape, u_shape, polygon)")),
    }
}

pub fn apply_notches(room: &mut RoomDims, args: &Value) -> Result<(), String> {
    let Some(nv) = args.get("notches").filter(|v| !v.is_null()) else { return Ok(()) };
    let map = nv.as_object().ok_or("'notches' must be an object keyed by wall (front, back, left, right)")?;
    for (k, spec) in map {
        let wall = parse_slope_wall(k)?;
        if spec.is_null() {
            *room = room.with_notch_on(wall, None);
            continue;
        }
        if !spec.is_object() {
            return Err(format!("notches.{k} must be an object {{width, depth, offset?}} or null"));
        }
        let width = req_length_m(spec, &["width", "width_m"], Some("width_cm"), &format!("notches.{k}"))?;
        let depth = req_length_m(spec, &["depth", "depth_m"], Some("depth_cm"), &format!("notches.{k}"))?;
        let offset = opt_length_m(spec, &["offset", "offset_m"], Some("offset_cm"))?.unwrap_or(0.0);
        *room = room.with_notch_on(wall, Some(WallNotch { width, depth, offset }));
    }
    Ok(())
}

fn parse_bay_spec(wall: SlopeWall, base: Bay, v: &Value) -> Result<Bay, String> {
    if !v.is_object() {
        return Err(format!("bay spec on {wall:?} must be an object"));
    }
    let mut bay = base;
    bay.wall = wall;
    if let Some(o) = opt_length_m(v, &["opening", "opening_m"], Some("opening_cm"))? {
        bay.opening = o;
    }
    if let Some(f) = opt_length_m(v, &["front", "front_m"], Some("front_cm"))? {
        bay.front = f;
    }
    if let Some(d) = opt_length_m(v, &["depth", "depth_m"], Some("depth_cm"))? {
        bay.depth = d;
    }
    if let Some(off) = opt_length_m(v, &["offset", "offset_m"], Some("offset_cm"))? {
        bay.offset = off;
    }
    if let Some(hg) = opt_length_m(v, &["head_gap", "head_gap_m"], Some("head_gap_cm"))? {
        bay.head_gap = hg;
    }
    if let Some(g) = v.get("glass") {
        bay.glass = parse_window_spec(g, bay.glass)?;
    }
    if let Some(raw_wall) = opt_f64(v, "wall") {
        return Err(format!("bay.wall must be a string wall name, got {raw_wall}"));
    }
    Ok(bay)
}

pub fn apply_bays(room: &mut RoomDims, args: &Value) -> Result<(), String> {
    if let Some(bv) = args.get("bay") {
        if bv.is_null() {
            if let Some(primary) = room.bay {
                *room = room.with_bay_on(primary.wall, None);
            }
        } else {
            let w_str = opt_str(bv, "wall").ok_or("bay requires string 'wall' (front, back, left, right)")?;
            let wall = parse_slope_wall(w_str)?;
            let base = room.bay_on(wall).unwrap_or_else(|| Bay::new(wall));
            let bay = parse_bay_spec(wall, base, bv)?;
            *room = room.with_bay_on(wall, Some(bay));
        }
    }
    if let Some(map_v) = args.get("bays").filter(|v| !v.is_null()) {
        let map = map_v.as_object().ok_or("'bays' must be an object keyed by wall (front, back, left, right)")?;
        for (k, spec) in map {
            let wall = parse_slope_wall(k)?;
            if spec.is_null() {
                *room = room.with_bay_on(wall, None);
                continue;
            }
            let base = room.bay_on(wall).unwrap_or_else(|| Bay::new(wall));
            let bay = parse_bay_spec(wall, base, spec)?;
            *room = room.with_bay_on(wall, Some(bay));
        }
    }
    Ok(())
}

struct LayoutSnapshot {
    width: f64,
    length: f64,
    height: f64,
    footprint: Footprint,
    seat: [f64; 3],
    speakers: Vec<[f64; 3]>,
    objects: Vec<(ObjectKind, [f64; 5], Option<u32>)>,
}

fn snapshot_layout(layout: &Layout) -> LayoutSnapshot {
    LayoutSnapshot {
        width: layout.room.width,
        length: layout.room.length,
        height: layout.room.height,
        footprint: layout.room.footprint,
        seat: [layout.seat.x, layout.seat.y, layout.seat.z],
        speakers: layout.speakers.iter().map(|s| [s.pos.x, s.pos.y, s.pos.z]).collect(),
        objects: layout.objects.iter().map(|o| (o.kind, [o.x, o.y, o.w, o.d, o.h], o.panel_type)).collect(),
    }
}

pub fn sanitize_and_diff(layout: &mut Layout) -> Vec<String> {
    let eps = 1e-4;
    let before = snapshot_layout(layout);
    sanitize_layout(layout);
    let mut warnings = Vec::new();
    let r = &layout.room;

    if (r.width - before.width).abs() > eps {
        warnings.push(format!("room.width clamped from {:.3}m to {:.3}m", before.width, r.width));
    }
    if (r.length - before.length).abs() > eps {
        warnings.push(format!("room.length clamped from {:.3}m to {:.3}m", before.length, r.length));
    }
    if (r.height - before.height).abs() > eps {
        warnings.push(format!("room.height clamped from {:.3}m to {:.3}m", before.height, r.height));
    }
    if r.footprint != before.footprint {
        let before_is_poly = matches!(before.footprint, Footprint::Polygon(_));
        let after_is_poly = matches!(r.footprint, Footprint::Polygon(_));
        if before_is_poly && !after_is_poly {
            warnings.push("room.footprint polygon was invalid and reset to Rectangle".into());
        } else if before_is_poly && after_is_poly {
            warnings.push("room.footprint polygon was normalized or scaled to fit room bounds".into());
        } else {
            warnings.push("room.footprint was adjusted or clamped to fit room dimensions".into());
        }
    }
    let after_seat = [layout.seat.x, layout.seat.y, layout.seat.z];
    if (0..3).any(|i| (after_seat[i] - before.seat[i]).abs() > eps) {
        warnings.push(format!(
            "seat clamped from ({:.3}, {:.3}, {:.3}) to ({:.3}, {:.3}, {:.3})",
            before.seat[0], before.seat[1], before.seat[2], after_seat[0], after_seat[1], after_seat[2]
        ));
    }
    if layout.speakers.len() != before.speakers.len() {
        warnings.push(format!(
            "dropped {} speaker(s) with non-finite coordinates",
            before.speakers.len().saturating_sub(layout.speakers.len())
        ));
    } else {
        for (idx, (old, sp)) in before.speakers.iter().zip(&layout.speakers).enumerate() {
            let new = [sp.pos.x, sp.pos.y, sp.pos.z];
            if (0..3).any(|i| (new[i] - old[i]).abs() > eps) {
                warnings.push(format!(
                    "speaker[{idx}] clamped from ({:.3}, {:.3}, {:.3}) to ({:.3}, {:.3}, {:.3})",
                    old[0], old[1], old[2], new[0], new[1], new[2]
                ));
            }
        }
    }
    for (idx, ((kind, old, old_pt), obj)) in before.objects.iter().zip(&layout.objects).enumerate() {
        let new = [obj.x, obj.y, obj.w, obj.d, obj.h];
        if (0..5).any(|i| (new[i] - old[i]).abs() > eps) {
            warnings.push(format!(
                "object[{idx}] ({kind:?}) clamped from (x={:.3}, y={:.3}, w={:.3}, d={:.3}, h={:.3}) to (x={:.3}, y={:.3}, w={:.3}, d={:.3}, h={:.3})",
                old[0], old[1], old[2], old[3], old[4], new[0], new[1], new[2], new[3], new[4]
            ));
        }
        if *old_pt != obj.panel_type {
            warnings.push(format!(
                "object[{idx}] ({kind:?}) dropped invalid panel_type {old_pt:?} -> {:?}",
                obj.panel_type
            ));
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sph_core::planner::LayoutPreset;

    #[test]
    fn parses_ceiling_with_unit_strings() {
        let c = parse_ceiling(&json!({ "type": "slanted", "high_wall": "left", "high_height": "320cm" })).unwrap();
        assert_eq!(c, Ceiling::Slanted { high_wall: SlopeWall::Left, high_height: 3.2 });
        let g = parse_ceiling(&json!({ "type": "gable", "ridge": "x", "peak_height": "3.5 m" })).unwrap();
        assert_eq!(g, Ceiling::Gable { ridge: RidgeAxis::LeftToRight, peak_height: 3.5 });
        let dg =
            parse_ceiling(&json!({ "type": "double_gable", "flat_height": "300cm", "slope_run": "80cm" })).unwrap();
        assert_eq!(dg, Ceiling::DoubleGable { flat_height: 3.0, slope_run: 0.8 });
        let raw = parse_ceiling(&json!({ "kind": "Flat" })).unwrap();
        assert_eq!(raw, Ceiling::Flat);
    }

    #[test]
    fn parses_all_footprint_variants_and_syncs_polygon_bbox() {
        let (l_fp, l_bb) = parse_footprint(&json!({
            "type": "l_shape", "corner": "front_left", "cut_width": "120cm", "cut_length": "1.5m"
        }))
        .unwrap();
        assert_eq!(l_fp, Footprint::LShape { corner: CutoutCorner::FrontLeft, cut_width: 1.2, cut_length: 1.5 });
        assert!(l_bb.is_none());

        let (u_fp, _) = parse_footprint(&json!({
            "type": "u_shape", "side": "right", "notch_width": "150cm", "notch_depth": "80cm", "notch_offset": "20cm"
        }))
        .unwrap();
        assert_eq!(
            u_fp,
            Footprint::UShape { side: SlopeWall::Right, notch_width: 1.5, notch_depth: 0.8, notch_offset: 0.2 }
        );

        let (p_fp, p_bb) = parse_footprint(&json!({
            "type": "polygon",
            "verts": [[1.0, 2.0], ["500cm", 2.0], [5.0, 6.0], [1.0, 6.0]]
        }))
        .unwrap();
        assert!(matches!(p_fp, Footprint::Polygon(_)));
        let (nw, nl) = p_bb.unwrap();
        assert!((nw - 4.0).abs() < 1e-6);
        assert!((nl - 4.0).abs() < 1e-6);

        let (pv_fp, _) = parse_footprint(&json!({
            "type": "polygon",
            "vertices": [[0.0, 0.0], [4.0, 0.0], [4.0, 5.0], [0.0, 5.0]]
        }))
        .unwrap();
        assert!(matches!(pv_fp, Footprint::Polygon(_)));

        let err = parse_footprint(&json!({
            "type": "polygon",
            "verts": [[0.0, 0.0], [0.5, 0.0], [0.5, 0.5], [0.0, 0.5]]
        }))
        .unwrap_err();
        assert!(err.contains("area"), "unexpected error: {err}");
    }

    #[test]
    fn applies_notches_and_bays() {
        let mut room = RoomDims::new(5.0, 6.0, 2.6);
        apply_notches(&mut room, &json!({ "notches": { "back": { "width": "150cm", "depth": "60cm" } } })).unwrap();
        assert!(room.notch_on(SlopeWall::Back).is_some());
        apply_notches(&mut room, &json!({ "notches": { "back": null } })).unwrap();
        assert!(room.notch_on(SlopeWall::Back).is_none());

        apply_bays(
            &mut room,
            &json!({ "bay": { "wall": "front", "opening": "220cm", "front": "120cm", "depth": "60cm", "glass": { "double": true, "drapes": "heavy", "sill": "20cm" } } }),
        )
        .unwrap();
        let b = room.bay_on(SlopeWall::Front).unwrap();
        assert!((b.opening - 2.2).abs() < 1e-6);
        assert!(b.glass.double);
        assert_eq!(b.glass.drapes, Drapes::Heavy);
        assert!((b.glass.sill - 0.2).abs() < 1e-6);

        apply_bays(
            &mut room,
            &json!({ "bays": { "left": { "opening": "180cm", "front": "100cm", "depth": "50cm" } } }),
        )
        .unwrap();
        assert_eq!(room.bays().len(), 2);
        apply_bays(&mut room, &json!({ "bay": null, "bays": { "left": null } })).unwrap();
        assert!(!room.has_any_bay());
    }

    #[test]
    fn parses_window_coupled_and_facing() {
        let w = parse_window_spec(
            &json!({ "double": true, "drapes": "light", "drapes_closed": true, "sill": "80cm" }),
            WindowSpec::DEFAULT,
        )
        .unwrap();
        assert!(w.double && w.drapes_closed && w.drapes == Drapes::Light && (w.sill - 0.8).abs() < 1e-6);
        assert_eq!(parse_coupled_space("hallway").unwrap(), CoupledSpace::SmallHall);
        assert_eq!(parse_coupled_space("open_plan").unwrap(), CoupledSpace::OpenPlan);
        assert_eq!(parse_coupled_space("none").unwrap(), CoupledSpace::FreeSpace);
        assert_eq!(parse_facing(&json!("back")).unwrap(), 0);
        assert_eq!(parse_facing(&json!("left")).unwrap(), 1);
        assert_eq!(parse_facing(&json!("front")).unwrap(), 2);
        assert_eq!(parse_facing(&json!("right")).unwrap(), 3);
        assert_eq!(parse_facing(&json!(2)).unwrap(), 2);
        assert!(parse_facing(&json!(4)).is_err());
    }

    #[test]
    fn sanitize_and_diff_reports_clamps_and_dropped_panel_type() {
        let mut layout = Layout::preset(RoomDims::new(4.0, 5.0, 2.6), LayoutPreset::Stereo);
        layout.room.width = 25.0;
        layout.seat.x = 50.0;
        layout.speakers[0].pos.x = -2.0;
        let mut panel = layout.new_object(ObjectKind::Panel10);
        panel.x = 100.0;
        panel.panel_type = Some(999);
        layout.objects.push(panel);

        let warnings = sanitize_and_diff(&mut layout);
        assert!(warnings.iter().any(|w| w.contains("room.width")));
        assert!(warnings.iter().any(|w| w.contains("seat clamped")));
        assert!(warnings.iter().any(|w| w.contains("speaker[0] clamped")));
        assert!(warnings.iter().any(|w| w.contains("object[0]")));
        assert!(warnings.iter().any(|w| w.contains("panel_type")));
    }
}
