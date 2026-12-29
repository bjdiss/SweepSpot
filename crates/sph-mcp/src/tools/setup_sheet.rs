//! Printable tape-measure setup sheet & structured JSON blueprint generator (`generate_setup_sheet`).

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::desktop_sync::resolve_desktop_data_dir;
use crate::tools::helpers::{
    assess_options_for_position, build_position_reports, make_take_inputs, opt_bool, opt_str, serialize_sub_setting,
};
use crate::tools::live_reload::ensure_desktop_layout_handover;
use serde_json::{json, Value};
use sph_core::assess::assess;
use sph_core::channels::Role;
use sph_core::layout_file::LayoutFile;
use sph_core::mounting::mounting;
use sph_core::planner::{analyze, spacing, Analysis, Layout, PlannedSpeaker, Wall};
use sph_core::room::{Ceiling, Footprint, Point3, RoomDims};
use sph_core::units;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_SNAPSHOT_ID_LEN: usize = 48;
const MOVE_THRESHOLD_M: f64 = 0.005;
const EARLY_REFL_ALERT_DB: f64 = -10.0;
static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn r3(v: f64) -> Option<f64> {
    round_f64(v, 3)
}
fn r2(v: f64) -> Option<f64> {
    round_f64(v, 2)
}
fn r1(v: f64) -> Option<f64> {
    round_f64(v, 1)
}
fn vf(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}
fn vs<'a>(v: &'a Value, d: &'a str) -> &'a str {
    v.as_str().unwrap_or(d)
}

/// Generate a structured JSON setup sheet and printable Markdown tape-measure blueprint.
pub fn generate_setup_sheet(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    ensure_desktop_layout_handover(state, args);
    let (units_name, imperial) = parse_units(opt_str(args, "units"))?;
    let output_path = opt_str(args, "output_path");
    let include_md = opt_bool(args, "include_markdown", output_path.is_none());
    let cmp_id = match args.get("compare_snapshot_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(_) => return Err("'compare_snapshot_id' must be a string".into()),
    };
    let baseline = cmp_id.as_deref().map(|id| load_snapshot_layout(state, args, id)).transpose()?;
    let an = analyze(&state.layout);
    let measured = build_measured_section(state, args)?;
    let mut sheet = json!({
        "units": units_name,
        "room": build_room_section(&state.layout, &an, imperial),
        "placements": build_placements_section(&state.layout),
        "moves": baseline.as_ref().map(|prev| build_moves(prev, &state.layout, imperial)),
        "treatments": build_treatments_section(&state.layout, &an, imperial),
        "subwoofer_and_receiver": build_receiver_section(state, &state.layout, &an, measured),
    });
    if let Some(ref id) = cmp_id {
        sheet["compare_snapshot_id"] = json!(id);
    }
    let markdown = render_markdown(&sheet, imperial);
    if let Some(path_str) = output_path {
        let path = Path::new(path_str);
        let is_json = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let payload = if is_json {
            let mut doc = sheet.clone();
            if include_md {
                doc["markdown"] = json!(markdown);
            }
            serde_json::to_string_pretty(&doc).map_err(|e| format!("failed to serialize JSON: {e}"))?
        } else {
            markdown.clone()
        };
        write_atomic(path, &payload).map_err(|e| format!("failed to write setup sheet to '{path_str}': {e}"))?;
        sheet["output_path"] = json!(path_str);
        sheet["bytes"] = json!(payload.len());
    }
    if include_md {
        sheet["markdown"] = json!(markdown);
    }
    Ok(sheet)
}

fn parse_units(raw: Option<&str>) -> Result<(&'static str, bool), String> {
    match raw.unwrap_or("metric").to_ascii_lowercase().as_str() {
        "metric" | "m" | "cm" => Ok(("metric", false)),
        "imperial" | "ft" | "in" => Ok(("imperial", true)),
        other => Err(format!("unknown units '{other}' (expected metric or imperial)")),
    }
}

fn is_safe_snapshot_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SNAPSHOT_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn load_snapshot_layout(state: &ServerState, args: &Value, id: &str) -> Result<Layout, String> {
    if !is_safe_snapshot_id(id) {
        return Err(format!("invalid compare_snapshot_id '{id}' (use 1..={MAX_SNAPSHOT_ID_LEN} ASCII [A-Za-z0-9_-])"));
    }
    let dir = opt_str(args, "data_dir")
        .map(PathBuf::from)
        .or_else(|| resolve_desktop_data_dir(state, None))
        .or_else(|| state.config.data_dir.clone())
        .or_else(|| {
            state
                .layout_path
                .as_ref()
                .and_then(|p| p.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf))
        })
        .ok_or_else(|| "could not resolve data_dir for snapshot lookup; pass 'data_dir' explicitly".to_string())?;
    let path = dir.join("snapshots").join(format!("{id}.json"));
    LayoutFile::load(&path).map_err(|e| format!("failed to load snapshot '{id}' from {}: {e}", path.display()))
}

fn build_room_section(layout: &Layout, an: &Analysis, imp: bool) -> Value {
    let (r, sc) = (layout.room, &an.scores);
    let triangle = spacing(layout).map(|sp| {
        json!({
            "apart_m": r3(sp.apart), "to_seat_m": r3(sp.to_seat),
            "left_side_gap_m": r3(sp.sides.0), "right_side_gap_m": r3(sp.sides.1),
            "stereo_angle_deg": an.stereo_angle_deg.and_then(r1), "distance_diff_m": an.distance_diff_m.and_then(r3),
        })
    });
    json!({
        "width_m": r3(r.width), "length_m": r3(r.length), "height_m": r3(r.height), "volume_m3": r2(r.volume()),
        "footprint": footprint_label(&r.footprint), "ceiling": ceiling_label(&r.ceiling, imp),
        "wall_construction": layout.wall_construction.label(), "floor_covering": layout.floor_covering.name(),
        "schroeder_hz": r1(an.schroeder_hz),
        "scores": { "overall": r1(sc.overall), "bass": r1(sc.bass), "consistency": sc.consistency.and_then(r1),
            "image": sc.image.and_then(r1), "boundary": sc.boundary_available.then(|| r1(sc.boundary)).flatten(), "reflections": sc.reflections.and_then(r1), "rough_db": r2(sc.rough_db) },
        "triangle": triangle,
    })
}

fn build_placements_section(layout: &Layout) -> Value {
    let seat = json!({
        "name": layout.seat_display_name(), "pinned": layout.seat_pinned,
        "x_m": r3(layout.seat.x), "y_m": r3(layout.seat.y), "z_m": r3(layout.seat.z),
        "wall_distances": wall_distances(layout.room, layout.seat),
    });
    let speakers: Vec<Value> = layout
        .speakers
        .iter()
        .enumerate()
        .filter(|(_, sp)| !sp.disabled)
        .map(|(i, sp)| speaker_json(layout, i, sp))
        .collect();
    json!({ "seat": seat, "speakers": speakers })
}

fn speaker_json(layout: &Layout, idx: usize, sp: &PlannedSpeaker) -> Value {
    let is_sub = sp.role.is_sub();
    let kind = if is_sub {
        "sub"
    } else if sp.is_tower() {
        "tower"
    } else {
        "stand_mount"
    };
    json!({
        "index": idx, "name": layout.speaker_display_name(idx), "role": sp.role.name(), "kind": kind, "pinned": sp.pinned,
        "x_m": r3(sp.pos.x), "y_m": r3(sp.pos.y), "z_m": r3(sp.pos.z), "woofer_z_m": r3(sp.bass_z()),
        "wall_distances": wall_distances(layout.room, sp.pos), "distance_to_seat_m": r3(sp.pos.dist(&layout.seat)),
        "toe_deg": (!is_sub).then(|| layout.speaker_toe_deg(idx)).and_then(r1),
        "tilt_deg": (!is_sub).then(|| layout.speaker_tilt_deg(idx)).and_then(r1),
        "sub_facing": is_sub.then(|| wall_name(layout.sub_facing_wall(idx))),
        "cabinet": { "width_m": r3(sp.width()), "depth_m": r3(sp.depth()), "height_m": r3(sp.cabinet_height()) },
        "stand_disabled": !is_sub && !sp.is_tower() && sp.stand_disabled,
        "stand_height_m": sp.clamped_stand_height_m().and_then(r3),
    })
}

fn build_moves(prev: &Layout, curr: &Layout, imperial: bool) -> Value {
    let mut moves: Vec<Value> =
        delta_move("seat", None, &curr.seat_display_name(), None, prev.seat, curr.seat, imperial).into_iter().collect();
    let mut used = vec![false; prev.speakers.len()];
    for (ci, csp) in curr.speakers.iter().enumerate().filter(|(_, s)| !s.disabled) {
        let matched = if prev.speakers.get(ci).is_some_and(|p| !p.disabled && p.role == csp.role && !used[ci]) {
            Some(ci)
        } else {
            prev.speakers.iter().enumerate().position(|(pi, p)| !used[pi] && !p.disabled && p.role == csp.role)
        };
        if let Some(pi) = matched {
            used[pi] = true;
            if let Some(m) = delta_move(
                "speaker",
                Some(ci),
                &curr.speaker_display_name(ci),
                Some(csp.role.name()),
                prev.speakers[pi].pos,
                csp.pos,
                imperial,
            ) {
                moves.push(m);
            }
        }
    }
    Value::Array(moves)
}

fn delta_move(
    target: &str,
    idx: Option<usize>,
    name: &str,
    role: Option<&str>,
    from: Point3,
    to: Point3,
    imp: bool,
) -> Option<Value> {
    let (dx, dy, dz) = (to.x - from.x, to.y - from.y, to.z - from.z);
    let dist = (dx * dx + dy * dy + dz * dz).sqrt();
    if dist < MOVE_THRESHOLD_M {
        return None;
    }
    let parts: Vec<String> = [(dx, "right", "left"), (dy, "back", "forward"), (dz, "up", "down")]
        .into_iter()
        .filter(|(d, _, _)| d.abs() >= MOVE_THRESHOLD_M)
        .map(|(d, pos, neg)| format!("{} {}", fmt_delta(d.abs(), imp), if d > 0.0 { pos } else { neg }))
        .collect();
    Some(json!({
        "target": target, "index": idx, "name": name, "role": role,
        "dx_m": r3(dx), "dy_m": r3(dy), "dz_m": r3(dz), "total_dist_m": r3(dist),
        "instruction": format!("Move {name} {} ({} total).", parts.join(", "), fmt_delta(dist, imp)),
    }))
}

fn build_treatments_section(layout: &Layout, an: &Analysis, imp: bool) -> Value {
    let mut items = Vec::new();
    let mut counts: BTreeMap<(String, String, String, Option<String>), usize> = BTreeMap::new();
    for (idx, obj) in layout.objects.iter().enumerate().filter(|(_, o)| !o.disabled && o.kind.is_treatment()) {
        let m = mounting(layout.room, obj);
        let (lo_z, hi_z) = m.panel_z();
        let mount = if obj.is_ceiling_panel() {
            "ceiling"
        } else if obj.is_ceiling_soffit() {
            "ceiling_corner"
        } else if m.backing.is_some() || m.backing_normal.is_some() {
            "wall"
        } else {
            "freestanding"
        };
        let backing = m.backing.map(wall_name).or_else(|| m.backing_normal.map(|_| "angled"));
        let ptype = layout.panel_type_of(obj).map(|pt| pt.name.clone());
        let kind = obj.kind.name_in(imp).to_string();
        let (w, d, h) = (obj.w, obj.d, obj.height());
        let size = format!("{} x {} x {}", units::small_in(w, imp), units::small_in(d, imp), units::small_in(h, imp));
        *counts.entry((kind.clone(), mount.to_string(), size, ptype.clone())).or_insert(0) += 1;
        items.push(json!({
            "index": idx, "name": layout.object_display_name_in(idx, imp), "kind": kind,
            "mount": mount, "backing_wall": backing, "air_gap_m": r3(m.gap),
            "panel_z_m": [r3(lo_z), r3(hi_z)], "size_m": { "w": r3(w), "d": r3(d), "h": r3(h) }, "panel_type": ptype,
        }));
    }
    let shopping_list: Vec<Value> = counts
        .into_iter()
        .map(|((kind, mount, size, pt), count)| {
            let item = pt
                .as_ref()
                .map_or_else(|| format!("{kind} ({mount}, {size})"), |n| format!("{kind} ({n}, {mount}, {size})"));
            json!({ "item": item, "kind": kind, "mount": mount, "size": size, "panel_type": pt, "count": count })
        })
        .collect();
    let untreated: Vec<Value> = an.reflections.iter().filter(|r| !r.treated && r.level_db > EARLY_REFL_ALERT_DB).map(|r| json!({
        "speaker_index": r.speaker, "speaker_name": layout.speaker_display_name(r.speaker), "wall": wall_name(r.wall),
        "x_m": r3(r.x), "y_m": r3(r.y), "z_m": r3(r.z), "delay_ms": r2(r.delay_ms), "level_db": r1(r.level_db), "covered": r.covered,
    })).collect();
    json!({ "items": items, "shopping_list": shopping_list, "untreated_early_reflections": untreated })
}

fn build_measured_section(state: &ServerState, args: &Value) -> Result<Option<Value>, String> {
    let pos_idx = match args.get("position") {
        Some(v) if !v.is_null() => state.resolve_position_index(Some(v))?,
        _ => match state.session.positions.iter().rposition(|p| !p.hidden && !p.takes.is_empty()) {
            Some(i) => i,
            None => return Ok(None),
        },
    };
    let pos = state.position(pos_idx)?;
    let cal = state.active_calibration();
    let reports = build_position_reports(pos, cal, args)?;
    let takes = make_take_inputs(pos, &reports, cal);
    let opts = assess_options_for_position(state, pos, args)?;
    let assessment = assess(&takes, &opts);
    let r0 = &reports[0];
    let channel_settings: Vec<Value> = r0
        .channel_settings
        .iter()
        .map(|cs| {
            json!({
                "channel": cs.channel, "label": cs.label, "distance_m": cs.distance_m.and_then(r3),
                "delay_ms": r2(cs.delay_ms), "trim_db": r2(cs.trim_db),
            })
        })
        .collect();
    let aligned_subs: Vec<Value> = assessment
        .system
        .as_ref()
        .map(|sys| {
            let xo = sys.effective_crossover_hz.or(opts.crossover_hz).unwrap_or(80.0);
            let roles = &pos.takes[0].roles;
            let base = r0
                .channel_settings
                .iter()
                .find(|cs| roles.get(cs.channel).copied().unwrap_or(Role::Other) == Role::Left)
                .and_then(|cs| cs.distance_m);
            sys.active_subs.iter().map(|s| serialize_sub_setting(s, xo, sph_core::SPEED_OF_SOUND, base)).collect()
        })
        .unwrap_or_default();
    Ok(Some(json!({
        "position_index": pos_idx, "position_name": pos.name,
        "overall_score": r1(assessment.score), "channel_settings": channel_settings, "aligned_subs": aligned_subs,
    })))
}

fn build_receiver_section(state: &ServerState, layout: &Layout, an: &Analysis, measured: Option<Value>) -> Value {
    let sub_alignments: Vec<Value> = an.sub_alignments.iter().map(|sa| json!({
        "speaker_index": sa.speaker_index, "name": layout.speaker_display_name(sa.speaker_index),
        "delay_ms": r2(sa.delay_ms), "total_delay_ms": r2(sa.total_delay_ms), "invert": sa.invert,
        "tune_phase_deg": r1(sa.tune_phase_deg), "phase_at_xo_deg": r1(sa.phase_deg), "gain_db": r2(sa.gain_db), "distance_m": r3(sa.distance_m), "avr_distance_m": r3(sa.avr_distance_m),
    })).collect();
    let active_eq = state.last_eq_result.as_ref().map(|eq| json!({
        "mode": eq.config.mode.label(), "preamp_db": r2(eq.metrics.preamp_db),
        "active_filter_count": eq.metrics.active_filter_count,
        "roughness_before_db": r2(eq.metrics.roughness_before_db), "roughness_after_db": r2(eq.metrics.roughness_after_db),
    }));
    json!({ "crossover_hz": r1(an.effective_crossover_hz), "sub_alignments": sub_alignments, "measured": measured, "active_eq": active_eq })
}

fn render_markdown(sheet: &Value, imp: bool) -> String {
    let mut md = String::new();
    let r = &sheet["room"];
    let _ = writeln!(md, "# SweepSpot Setup Sheet ({})\n\n## Room", vs(&sheet["units"], "metric"));
    let vol_str = if imp {
        format!("{:.1} ft³", vf(&r["volume_m3"]) * 35.314_667)
    } else {
        format!("{:.1} m³", vf(&r["volume_m3"]))
    };
    let _ = writeln!(
        md,
        "- Size: {} W × {} L × {} H ({vol_str}) — {}, {}",
        fmt_len(vf(&r["width_m"]), imp),
        fmt_len(vf(&r["length_m"]), imp),
        fmt_len(vf(&r["height_m"]), imp),
        vs(&r["footprint"], "Rectangle"),
        vs(&r["ceiling"], "Flat")
    );
    let _ = writeln!(
        md,
        "- Walls / Floor: {} / {} | Schroeder f_S: {:.0} Hz | Overall: {:.1}/100",
        vs(&r["wall_construction"], "Standard"),
        vs(&r["floor_covering"], "Hard floor"),
        vf(&r["schroeder_hz"]),
        vf(&r["scores"]["overall"])
    );
    if r["triangle"].is_object() {
        let t = &r["triangle"];
        let _ = writeln!(
            md,
            "- Stereo triangle: {} apart, {} to seat, {:.1}° angle",
            fmt_len(vf(&t["apart_m"]), imp),
            fmt_len(vf(&t["to_seat_m"]), imp),
            vf(&t["stereo_angle_deg"])
        );
    }
    let _ = writeln!(md, "\n## Placements (Tape-Measure Distances)\n| Item | Left | Right | Front | Back | Height | To Seat | Aim |\n|---|---|---|---|---|---|---|---|");
    write_placement_row(&mut md, &sheet["placements"]["seat"], true, imp);
    for sp in sheet["placements"]["speakers"].as_array().into_iter().flatten() {
        write_placement_row(&mut md, sp, false, imp);
    }
    if let Some(moves) = sheet["moves"].as_array() {
        let _ = writeln!(md, "\n## Moves from Snapshot `{}`", vs(&sheet["compare_snapshot_id"], "?"));
        if moves.is_empty() {
            let _ = writeln!(md, "- No position changes (≥ 5 mm).");
        }
        for m in moves {
            let _ = writeln!(md, "- {}", vs(&m["instruction"], ""));
        }
    }
    render_treatments_and_rx_md(&mut md, &sheet["treatments"], &sheet["subwoofer_and_receiver"], imp);
    md
}

fn write_placement_row(md: &mut String, item: &Value, is_seat: bool, imp: bool) {
    let wd = &item["wall_distances"];
    let to_seat = if is_seat { "—".into() } else { fmt_len(vf(&item["distance_to_seat_m"]), imp) };
    let aim = if is_seat {
        "—".into()
    } else if let Some(f) = item["sub_facing"].as_str() {
        format!("faces {f}")
    } else {
        format!("toe {:.1}° / tilt {:.1}°", vf(&item["toe_deg"]), vf(&item["tilt_deg"]))
    };
    let _ = writeln!(
        md,
        "| {} | {} | {} | {} | {} | {} | {to_seat} | {aim} |",
        vs(&item["name"], "?"),
        fmt_len(vf(&wd["left_m"]), imp),
        fmt_len(vf(&wd["right_m"]), imp),
        fmt_len(vf(&wd["front_m"]), imp),
        fmt_len(vf(&wd["back_m"]), imp),
        fmt_len(vf(&item["z_m"]), imp)
    );
}

fn render_treatments_and_rx_md(md: &mut String, tr: &Value, rx: &Value, imp: bool) {
    let _ = writeln!(md, "\n## Acoustic Treatment");
    let shop = tr["shopping_list"].as_array();
    if shop.is_none_or(Vec::is_empty) {
        let _ = writeln!(md, "- No active treatment panels or bass traps placed.");
    }
    for row in shop.into_iter().flatten() {
        let _ = writeln!(md, "- {}× {}", row["count"].as_u64().unwrap_or(0), vs(&row["item"], ""));
    }
    if let Some(untr) = tr["untreated_early_reflections"].as_array().filter(|a| !a.is_empty()) {
        let _ = writeln!(md, "\n### Untreated Early Reflections (> -10 dB)");
        for r in untr {
            let _ = writeln!(
                md,
                "- {} off {} wall at ({}, {}, {}): {:.1} dB @ {:.1} ms",
                vs(&r["speaker_name"], "?"),
                vs(&r["wall"], "?"),
                fmt_len(vf(&r["x_m"]), imp),
                fmt_len(vf(&r["y_m"]), imp),
                fmt_len(vf(&r["z_m"]), imp),
                vf(&r["level_db"]),
                vf(&r["delay_ms"])
            );
        }
    }
    let _ = writeln!(md, "\n## Subwoofer & Receiver Settings\n- Crossover: {:.1} Hz", vf(&rx["crossover_hz"]));
    for s in rx["sub_alignments"].as_array().into_iter().flatten() {
        let _ = writeln!(
            md,
            "- {} (planned): delay {:.2} ms, gain {:+.2} dB, phase {:.0}°, invert {}",
            vs(&s["name"], "Sub"),
            vf(&s["delay_ms"]),
            vf(&s["gain_db"]),
            vf(&s["tune_phase_deg"]),
            if s["invert"].as_bool().unwrap_or(false) { "YES" } else { "NO" }
        );
    }
    if rx["measured"].is_object() {
        let m = &rx["measured"];
        let _ =
            writeln!(md, "- Measured `{}` (score {:.1}/100):", vs(&m["position_name"], "?"), vf(&m["overall_score"]));
        for ch in m["channel_settings"].as_array().into_iter().flatten() {
            let _ = writeln!(
                md,
                "  - {}: delay {:.2} ms, trim {:+.2} dB",
                vs(&ch["label"], "?"),
                vf(&ch["delay_ms"]),
                vf(&ch["trim_db"])
            );
        }
    }
    if rx["active_eq"].is_object() {
        let eq = &rx["active_eq"];
        let _ = writeln!(
            md,
            "- Active EQ: {} ({} filters, preamp {:+.2} dB, roughness {:.2} → {:.2} dB)",
            vs(&eq["mode"], "?"),
            eq["active_filter_count"].as_u64().unwrap_or(0),
            vf(&eq["preamp_db"]),
            vf(&eq["roughness_before_db"]),
            vf(&eq["roughness_after_db"])
        );
    }
}

fn wall_distances(room: RoomDims, p: Point3) -> Value {
    json!({ "left_m": r3(p.x.max(0.0)), "right_m": r3((room.width - p.x).max(0.0)), "front_m": r3(p.y.max(0.0)), "back_m": r3((room.length - p.y).max(0.0)) })
}

fn wall_name(w: Wall) -> &'static str {
    match w {
        Wall::Left => "left",
        Wall::Right => "right",
        Wall::Front => "front",
        Wall::Back => "back",
    }
}

fn footprint_label(fp: &Footprint) -> String {
    match fp {
        Footprint::Rectangle => "Rectangle".into(),
        Footprint::LShape { .. } => "L-shape".into(),
        Footprint::UShape { .. } => "U-shape".into(),
        Footprint::Polygon(p) => format!("Polygon ({} vertices)", p.len()),
    }
}

fn ceiling_label(c: &Ceiling, imp: bool) -> String {
    let h = |m: f64| if imp { units::ft_in(m) } else { format!("{m:.2} m") };
    match c {
        Ceiling::Flat => "Flat".into(),
        Ceiling::Slanted { high_wall, high_height } => format!("Slanted ({} {})", high_wall.name(), h(*high_height)),
        Ceiling::Gable { peak_height, .. } => format!("Gable (peak {})", h(*peak_height)),
        Ceiling::DoubleGable { flat_height, .. } => format!("Double gable (flat {})", h(*flat_height)),
    }
}

fn fmt_len(m: f64, imp: bool) -> String {
    if imp {
        units::ft_in(m)
    } else if m.is_finite() {
        let cm = (m * 100.0).round() as i64;
        format!("{} cm", if cm == 0 { 0 } else { cm })
    } else {
        "—".into()
    }
}

fn fmt_delta(m: f64, imp: bool) -> String {
    if m < 0.30 {
        units::small_in(m, imp)
    } else {
        fmt_len(m, imp)
    }
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("setup_sheet");
    let tmp = path.with_file_name(format!(".{stem}.{}.{seq}.tmp", std::process::id()));
    let res = std::fs::write(&tmp, content).and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;
    use crate::tools::measure::run_measurement;
    use sph_core::planner::{ObjectKind, RoomObject};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mcp-setup-sheet-test").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn generates_metric_and_imperial_markdown_sheets() {
        let mut state = ServerState::new(ServerConfig { demo_only: true, ..Default::default() }).unwrap();
        state.layout = state.layout.with_speaker_preset(sph_core::planner::LayoutPreset::StereoSub);
        state.layout.room.ceiling = Ceiling::Slanted { high_wall: sph_core::room::SlopeWall::Back, high_height: 3.2 };
        state.layout.objects.push(RoomObject::new(ObjectKind::Panel10, 0.05, 2.0));
        let metric = generate_setup_sheet(&mut state, &json!({ "units": "metric", "sync_desktop": false })).unwrap();
        assert_eq!(metric["units"], "metric");
        assert!(metric["room"]["volume_m3"].as_f64().unwrap() > 0.0);
        let md_m = metric["markdown"].as_str().unwrap();
        assert!(
            md_m.contains("# SweepSpot Setup Sheet (metric)")
                && md_m.contains("m³")
                && md_m.contains("3.20 m")
                && md_m.contains("cm")
                && md_m.contains("## Acoustic Treatment")
        );
        let subs = metric["subwoofer_and_receiver"]["sub_alignments"].as_array().unwrap();
        assert!(!subs.is_empty());
        for s in subs {
            assert!(s.get("tune_phase_deg").is_some() && s.get("phase_at_xo_deg").is_some());
            assert!(s.get("phase_deg").is_none());
            assert!(md_m.contains(&format!("phase {:.0}°", vf(&s["tune_phase_deg"]))));
        }
        let imp = generate_setup_sheet(&mut state, &json!({ "units": "imperial", "sync_desktop": false })).unwrap();
        assert_eq!(imp["units"], "imperial");
        let md_i = imp["markdown"].as_str().unwrap();
        assert!(
            md_i.contains("# SweepSpot Setup Sheet (imperial)")
                && md_i.contains("ft³")
                && md_i.contains(&units::ft_in(3.2))
                && (md_i.contains('′') || md_i.contains('″'))
        );
        assert!(generate_setup_sheet(&mut state, &json!({ "units": "cubits", "sync_desktop": false })).is_err());
    }

    #[test]
    fn compares_snapshot_moves_and_rejects_traversal() {
        let dir = temp_dir("moves");
        let mut state =
            ServerState::new(ServerConfig { demo_only: true, data_dir: Some(dir.clone()), ..Default::default() })
                .unwrap();
        LayoutFile::new(state.layout.clone()).save(&dir.join("snapshots").join("base_1.json")).unwrap();
        state.layout.speakers[0].pos.x += 0.25;
        state.layout.seat.y -= 0.15;
        let res = generate_setup_sheet(
            &mut state,
            &json!({ "compare_snapshot_id": "base_1", "data_dir": dir.to_string_lossy(), "sync_desktop": false }),
        )
        .unwrap();
        let moves = res["moves"].as_array().unwrap();
        assert!(moves.iter().any(|m| m["target"] == "seat" && m["dy_m"].as_f64().unwrap() < -0.1));
        assert!(moves.iter().any(|m| m["target"] == "speaker" && m["dx_m"].as_f64().unwrap() > 0.2));
        assert!(res["markdown"].as_str().unwrap().contains("## Moves from Snapshot `base_1`"));
        for bad in ["", "../planner", "a/b", "a\\b", "dot.id"] {
            assert!(generate_setup_sheet(
                &mut state,
                &json!({ "compare_snapshot_id": bad, "data_dir": dir.to_string_lossy(), "sync_desktop": false })
            )
            .is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn integrates_measured_position_and_writes_md_and_json() {
        let dir = temp_dir("write");
        let mut state =
            ServerState::new(ServerConfig { demo_only: true, data_dir: Some(dir.clone()), ..Default::default() })
                .unwrap();
        run_measurement(
            &mut state,
            &json!({
                "output_id": "demo:simulated-5.1", "input_id": "demo:simulated",
                "channels": [0, 1, 3], "roles": { "0": "left", "1": "right", "3": "sub" },
                "mode": "fast_tail", "position_name": "Blueprint Spot", "sweep_duration_s": 0.5, "level_dbfs": -18.0
            }),
        )
        .unwrap();
        let md_path = dir.join("nested/setup.md");
        let md_res = generate_setup_sheet(
            &mut state,
            &json!({ "output_path": md_path.to_string_lossy(), "sync_desktop": false }),
        )
        .unwrap();
        assert!(md_res.get("markdown").is_none());
        assert_eq!(md_res["subwoofer_and_receiver"]["measured"]["position_name"], "Blueprint Spot");
        assert!(std::fs::read_to_string(&md_path).unwrap().contains("Blueprint Spot"));
        let json_path = dir.join("nested/setup.json");
        let json_res = generate_setup_sheet(
            &mut state,
            &json!({ "output_path": json_path.to_string_lossy(), "include_markdown": true, "sync_desktop": false }),
        )
        .unwrap();
        assert!(json_res.get("markdown").is_some());
        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        assert_eq!(parsed["subwoofer_and_receiver"]["measured"]["position_name"], "Blueprint Spot");
        assert!(parsed["markdown"].is_string());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
