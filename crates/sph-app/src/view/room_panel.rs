//! Measurement-calibrated room prediction, bass map computation, room UI panel, and CSV export.

use super::*;
use crate::app::{default_geometry, model, set_status, Shared, State, ERROR, OK};
use crate::plot::{self, RoomMarker};
use crate::{AppWindow, LegendItem, RoomPlaceChip};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::assess::{mic_pattern, SystemView};
use sph_core::channels::Role;
use sph_core::insights::bass_grid;
use sph_core::panel_type::PanelType;
use sph_core::planner::{build_calibration_from_fit_with_wall, RoomCalibration, RoomObject, WallConstruction};
use sph_core::room::{bass_map, fit, fit_in_band, BassMap, Ceiling, Geometry, MapRequest, Point3, PredictMember};
use sph_core::score::EqPlan;
use sph_core::stereo_sub::StereoSubKind;
use sph_core::sub_config::CrossoverFilterMode;
use sph_core::sum::{MemberCfg, Xover};
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub fn current_geometry(st: &State) -> Option<Geometry> {
    st.selected
        .and_then(|s| st.positions.get(s))
        .and_then(|p| p.main().data.geometry.clone())
        .or_else(|| st.geometry.clone())
}

/// The geometry to draw: current, completed with defaults for speakers it lacks.
pub(super) fn display_geometry(st: &State) -> Geometry {
    let def = default_geometry(st);
    let mut g = current_geometry(st).unwrap_or_else(|| def.clone());
    for ch in channels_to_place(st) {
        g.speakers.entry(ch).or_insert_with(|| def.speakers.get(&ch).copied().unwrap_or(Point3::new(1.0, 1.0, 1.0)));
    }
    g
}

pub(super) fn channels_to_place(st: &State) -> Vec<usize> {
    match st.selected.and_then(|s| st.positions.get(s)) {
        Some(p) => p.report().speakers.iter().map(|s| s.channel).collect(),
        None => {
            let mut list = st.enabled_channels();
            if st.stereo_sub_mode() == StereoSubKind::Separated {
                let vsub = st.virtual_sub_channel();
                if !list.contains(&vsub) {
                    list.push(vsub);
                }
            }
            list
        }
    }
}

/// What a click on the room places: the seat, then every speaker.
pub fn place_targets(st: &State) -> Vec<(usize, String)> {
    let sel_pos = st.selected.and_then(|s| st.positions.get(s));
    channels_to_place(st)
        .into_iter()
        .map(|ch| {
            let label = sel_pos.and_then(|p| p.speaker(ch).map(|s| s.label.clone())).unwrap_or_else(|| {
                if ch == st.virtual_sub_channel() && st.stereo_sub_mode() == StereoSubKind::Separated {
                    "Subwoofer (2.1)".to_string()
                } else {
                    st.label(ch)
                }
            });
            (ch, label)
        })
        .collect()
}

/// What the map can move: (index of the member, mirror member, label).
pub fn map_targets(st: &State) -> Vec<(usize, Option<usize>, String)> {
    let Some(sv) = selected_system(st) else { return Vec::new() };
    let Some(p) = st.selected.and_then(|s| st.positions.get(s)) else { return Vec::new() };
    let role = |ch: usize| p.speaker(ch).map_or(Role::Other, |s| s.role);
    let name = |ch: usize| p.speaker(ch).map_or_else(|| format!("Ch {}", ch + 1), |s| s.label.clone());
    let mut out = Vec::new();
    let l = sv.channels.iter().position(|c| role(*c) == Role::Left);
    let r = sv.channels.iter().position(|c| role(*c) == Role::Right);
    if let (Some(l), Some(r)) = (l, r) {
        out.push((l, Some(r), "Left + Right, mirrored".to_string()));
    }
    for (i, ch) in sv.channels.iter().enumerate() {
        out.push((i, None, name(*ch)));
    }
    out
}

pub(super) fn selected_system(st: &State) -> Option<&SystemView> {
    st.selected.and_then(|s| st.positions.get(s))?.eval.as_ref()?.assessment.system.as_ref()
}

/// A computed bass map, with what it was computed from.
#[derive(Clone)]
pub struct RoomPrediction {
    pub map: Option<BassMap>,
    pub fit_residual_db: Option<f64>,
    pub calibration: Option<RoomCalibration>,
    pub move_title: String,
    pub move_detail: String,
    pub text: String,
}

/// Format a suggested horizontal move in the user's current units (cm or inches).
pub(super) fn format_move_units(dx_m: f64, dy_m: f64, mirrored: bool) -> String {
    let mut parts = Vec::new();
    if dy_m.abs() >= 0.03 {
        let dir = if dy_m > 0.0 { "further from the front wall" } else { "closer to the front wall" };
        parts.push(format!("{} {dir}", sph_core::units::short(dy_m.abs())));
    }
    if dx_m.abs() >= 0.03 {
        let dir = if mirrored { if dx_m > 0.0 { "inward (each)" } else { "outward (each)" } } else if dx_m > 0.0 { "right" } else { "left" };
        parts.push(format!("{} {dir}", sph_core::units::short(dx_m.abs())));
    }
    if parts.is_empty() {
        "Keep it where it is".to_string()
    } else {
        parts.join(", ")
    }
}

/// Inputs for the room worker.
pub(super) struct RoomJob {
    geometry: Geometry,
    measured: BTreeMap<usize, Vec<f64>>,
    roles: BTreeMap<usize, Role>,
    source_position: String,
    planner_wall: WallConstruction,
    planner_objects: Vec<RoomObject>,
    planner_types: Vec<PanelType>,
    members: Vec<PredictMember>,
    moving: usize,
    mirror: Option<usize>,
    points: Vec<Point3>,
    plan: EqPlan,
    band: (f64, f64),
    front_only: bool,
    c: f64,
    label: String,
}

pub(super) fn room_job(st: &State) -> Result<RoomJob, String> {
    let p = st.selected.and_then(|s| st.positions.get(s)).filter(|p| !p.hidden).ok_or("Select a position.")?;
    if p.main().data.stereo_sub == StereoSubKind::Combined {
        return Err("In Combined stereo 2.1 mode, the subwoofer's bass is mixed into Left and Right, so the \
             room model cannot tell which bass came from the sub. Switch Setup → Shared sub (2.1) to \
             \u{201c}Separate (2 passes)\u{201d} to map subwoofer positions."
            .to_string());
    }
    let geometry = current_geometry(st).ok_or(
        "Click \u{201c}Copy from Room Planner\u{201d} above to link your room dimensions and speaker layout to this measurement.",
    )?;
    let sv = selected_system(st).ok_or("This position has no bass system to predict.")?;
    if let Some(ch) = sv.channels.iter().find(|c| !geometry.speakers.contains_key(c)) {
        let name = p.speaker(*ch).map_or_else(|| st.label(*ch), |s| s.label.clone());
        return Err(format!("Place {name} on the map (or add it in the Room Planner and sync)."));
    }
    let targets = map_targets(st);
    let idx = if targets.is_empty() { 0 } else { st.room.map_index.clamp(0, targets.len() as i32 - 1) as usize };
    let (moving, mirror, label) = targets.get(idx).cloned().ok_or("Nothing to move.")?;
    let main = p.main();
    let measured: BTreeMap<usize, Vec<f64>> = main
        .report
        .speakers
        .iter()
        .filter(|s| sv.channels.contains(&s.channel))
        .map(|s| (s.channel, s.bass_db.clone()))
        .collect();
    let opts = st.options();
    let assess_opts = opts.assess_for_position(p);
    let subs: Vec<usize> = sv.channels.iter().copied().filter(|c| p.speaker(*c).is_some_and(|s| s.is_sub)).collect();
    let fc = sv.effective_crossover_hz.or(assess_opts.crossover_hz).filter(|_| !subs.is_empty());
    let cfgs: Vec<MemberCfg> = match &sv.alignment {
        Some(a) => a.cfg.clone(),
        None => sv
            .channels
            .iter()
            .map(|ch| {
                let is_sub = subs.contains(ch);
                let xover = match (fc, is_sub, assess_opts.crossover_mode) {
                    (Some(f), true, _) => Xover::LowPass(f),
                    (Some(f), false, CrossoverFilterMode::Lr24Both) => Xover::HighPass(f),
                    (Some(_), false, CrossoverFilterMode::MainsFullRange) | (None, _, _) => Xover::None,
                };
                let mut cfg = MemberCfg { xover, ..Default::default() };
                if is_sub {
                    if let Some(t) = assess_opts.manual_subs.get(ch).map(|v| v.clamped()) {
                        cfg.delay_ms = t.delay_ms;
                        cfg.invert = t.invert;
                        cfg.phase_deg = t.phase_deg;
                        cfg.gain_db = t.gain_db;
                    }
                }
                cfg
            })
            .collect(),
    };
    let members: Vec<PredictMember> = sv
        .channels
        .iter()
        .zip(cfgs)
        .map(|(ch, cfg)| PredictMember { channel: *ch, pos: geometry.speakers[ch], cfg })
        .collect();
    let pattern = mic_pattern(5, st.settings.mic_spacing_m());
    let pts = p.eval.as_ref().map_or_else(|| vec![0], |e| e.assessment.points.clone());
    let points: Vec<Point3> =
        pts.iter().filter_map(|i| pattern.get(*i)).map(|m| geometry.offset(m.dx_m, m.dy_m)).collect();
    let roles: BTreeMap<usize, Role> = sv
        .channels
        .iter()
        .map(|ch| {
            let r = p.speaker(*ch).map_or_else(|| st.role(*ch), |s| s.role);
            (*ch, r)
        })
        .collect();
    let planner_layout = crate::planner_view::current_layout();
    let room_matches = sph_core::planner::rooms_match(planner_layout.room, geometry.room);
    let planner_wall = if room_matches { planner_layout.wall_construction } else { WallConstruction::Standard };
    let planner_objects = if room_matches { planner_layout.objects } else { Vec::new() };
    let planner_types = if room_matches { planner_layout.panel_types } else { Vec::new() };
    let front_only = !subs.contains(&sv.channels[moving]);
    Ok(RoomJob {
        geometry,
        measured,
        roles,
        source_position: p.name.clone(),
        planner_wall,
        planner_objects,
        planner_types,
        members,
        moving,
        mirror,
        points,
        plan: opts.assess.eq_plan,
        band: sv.band,
        front_only,
        c: opts.speed_of_sound(),
        label,
    })
}

pub(super) fn run_room_job(job: RoomJob) -> RoomPrediction {
    let bgrid = bass_grid();
    let Some(f) = fit_in_band(&job.geometry, &bgrid, &job.measured, job.c, job.band)
        .or_else(|| fit(&job.geometry, &bgrid, &job.measured, job.c))
    else {
        return RoomPrediction {
            map: None,
            fit_residual_db: None,
            calibration: None,
            move_title: String::new(),
            move_detail: String::new(),
            text: "The room model could not be fitted (check the room size in Room Planner).".to_string(),
        };
    };
    let captured_unix =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let cal = build_calibration_from_fit_with_wall(
        &f,
        &job.roles,
        job.planner_wall,
        &job.planner_objects,
        &job.planner_types,
        job.source_position,
        job.band,
        captured_unix,
    );
    let req = MapRequest {
        members: &job.members,
        moving: job.moving,
        mirror: job.mirror,
        points: &job.points,
        plan: job.plan,
        band: job.band,
        resolution: 5.0,
        front_only: job.front_only,
    };
    let map = bass_map(&f, &req);
    let (move_title, move_detail) = match &map.suggestion {
        Some(s) => (
            format!("Try moving {}: {}", job.label, format_move_units(s.dx_m, s.dy_m, job.mirror.is_some())),
            format!(
                "Predicted bass smoothness: ±{:.1} dB → ±{:.1} dB. Measure to confirm.",
                map.current_db, s.predicted_db
            ),
        ),
        None => (
            format!("{} is near a local optimum", job.label),
            format!("Predicted now ±{:.1} dB; nothing within 60 cm is clearly smoother.", map.current_db),
        ),
    };
    let text = if f.residual_db < 2.5 {
        "Modal model matches this measurement closely — suggestions are high confidence.".to_string()
    } else if f.residual_db < 4.5 {
        "Modal model matches roughly — treat the green zones as a directional guide.".to_string()
    } else {
        "Weak model fit (furniture, open doorways or wall flex) — treat this map as a rough hint only.".to_string()
    };
    RoomPrediction {
        map: Some(map),
        fit_residual_db: Some(f.residual_db),
        calibration: Some(cal),
        move_title,
        move_detail,
        text,
    }
}

/// Compute the room map on a worker if the Room tab is open OR a room layout is entered (so the
/// "What to try next" card receives the modal room suggestion even while viewing other tabs).
pub fn maybe_compute_room(ui: &AppWindow, shared: &Shared) {
    let mut st = shared.lock().unwrap();
    if st.reanalysing || (ui.get_graph_tab() != 3 && current_geometry(&st).is_none()) {
        return;
    }
    push_room(ui, &st);
    let Some(sel) = st.selected.filter(|s| *s < st.positions.len()) else { return };
    let key = (sel, st.positions[sel].takes.len(), st.room.map_index, st.version, st.room.gen);
    if st.room.cache_key == Some(key) || st.room.computing {
        return;
    }
    let job = match room_job(&st) {
        Ok(j) => j,
        Err(msg) => {
            st.room.cache = Some(RoomPrediction {
                map: None,
                fit_residual_db: None,
                calibration: None,
                move_title: String::new(),
                move_detail: String::new(),
                text: msg,
            });
            st.room.cache_key = Some(key);
            push_room(ui, &st);
            push_next_move(ui, &st);
            return;
        }
    };
    st.room.computing = true;
    ui.set_room_busy(true);
    drop(st);
    let weak: Weak<AppWindow> = ui.as_weak();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let pred = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_room_job(job))).ok();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            {
                let mut st = shared.lock().unwrap();
                st.room.computing = false;
                ui.set_room_busy(false);
                // Store only if nothing (including room geometry `gen`) changed meanwhile.
                let now = st
                    .selected
                    .filter(|s| *s < st.positions.len())
                    .map(|s| (s, st.positions[s].takes.len(), st.room.map_index, st.version, st.room.gen));
                if now == Some(key) {
                    if let Some(pred) = pred {
                        st.room.cache = Some(pred);
                        st.room.cache_key = Some(key);
                    }
                    push_room(&ui, &st);
                    push_next_move(&ui, &st);
                    return;
                }
            }
            maybe_compute_room(&ui, &shared);
        });
    });
}

/// Draw the room (and the cached map if it belongs to the current selection).
pub fn push_room(ui: &AppWindow, st: &State) {
    let g = display_geometry(st);
    let targets = place_targets(st);
    let entered = current_geometry(st).is_some();

    let mut place_chips: Vec<RoomPlaceChip> =
        vec![RoomPlaceChip { label: "Seat".into(), color: slint::Color::from_rgb_u8(150, 150, 160), index: 0 }];
    for (k, (ch, label)) in targets.iter().enumerate() {
        let short = label.split_once(" · ").map_or(label.as_str(), |(a, _)| a);
        place_chips.push(RoomPlaceChip { label: short.into(), color: channel_color(*ch), index: (k + 1) as i32 });
    }
    ui.set_place_chips(model(place_chips));
    ui.set_place_index(st.room.place_index.clamp(-1, targets.len() as i32));
    let map_opts = map_targets(st);
    let map_idx = if map_opts.is_empty() { 0 } else { st.room.map_index.clamp(0, map_opts.len() as i32 - 1) };
    ui.set_map_options(model(map_opts.iter().map(|(_, _, l)| SharedString::from(l.as_str())).collect()));
    ui.set_map_index(map_idx);
    ui.set_room_summary(crate::planner_view::room_summary(g.room).into());
    ui.set_room_entered(entered);
    ui.set_room_aspect((g.room.width.max(0.01) / g.room.length.max(0.01)) as f32);

    let has_slope = !g.room.is_flat();
    ui.set_room_has_ceiling_slope(has_slope);
    let ceiling_badge = match g.room.ceiling {
        Ceiling::Flat => String::new(),
        Ceiling::Slanted { .. } => format!("Slope {:.1}°", g.room.slope_angle_deg()),
        Ceiling::Gable { .. } => format!("Gable {:.1}°", g.room.slope_angle_deg()),
        Ceiling::DoubleGable { .. } => format!("Attic {:.1}°", g.room.slope_angle_deg()),
    };
    ui.set_room_ceiling_badge(ceiling_badge.into());

    let sel = st.selected.filter(|s| *s < st.positions.len());
    let key_now = sel.map(|s| (s, st.positions[s].takes.len(), st.room.map_index, st.version, st.room.gen));
    let pred = st.room.cache.as_ref().filter(|_| st.room.cache_key.is_some() && st.room.cache_key == key_now);
    let map = pred.and_then(|p| p.map.as_ref());
    let pattern = mic_pattern(5, st.settings.mic_spacing_m());
    let pts: Vec<usize> = sel
        .and_then(|s| st.positions[s].eval.as_ref())
        .map_or_else(|| (0..st.settings.mic_points()).collect(), |e| e.assessment.points.clone());
    let mic_points: Vec<Point3> =
        pts.iter().filter_map(|i| pattern.get(*i)).map(|m| g.offset(m.dx_m, m.dy_m)).collect();
    let markers: Vec<RoomMarker> = targets
        .iter()
        .filter_map(|(ch, l)| {
            let ring = map.is_some_and(|m| m.channel == *ch || m.mirror == Some(*ch));
            g.speakers.get(ch).map(|p| RoomMarker { pos: *p, color: channel_color(*ch), ring, label: l.clone() })
        })
        .collect();
    let dark = match st.settings.theme_mode {
        1 => false,
        2 => true,
        _ => ui.get_is_dark(),
    };
    let img = plot::room_image(&g.room, &g.listener, &mic_points, &markers, map, dark, ui.get_room_show_ceiling());
    ui.set_room_image(img);
    let mut legend: Vec<LegendItem> = targets
        .iter()
        .map(|(ch, l)| LegendItem {
            label: l.clone().into(),
            color: channel_color(*ch),
            kind: 0,
            tip: Default::default(),
        })
        .collect();
    if entered {
        let role_of =
            |ch: usize| sel.and_then(|s| st.positions[s].speaker(ch).map(|sp| sp.role)).unwrap_or_else(|| st.role(ch));
        if let Some(a) = g.stereo_angle_deg(
            targets.iter().find(|(ch, _)| role_of(*ch) == Role::Left).map_or(usize::MAX, |t| t.0),
            targets.iter().find(|(ch, _)| role_of(*ch) == Role::Right).map_or(usize::MAX, |t| t.0),
        ) {
            legend.push(LegendItem {
                label: format!("Stereo angle: {a:.0}° (ideal ~60°)").into(),
                color: slint::Color::from_rgb_u8(128, 128, 128),
                kind: 0,
                tip: Default::default(),
            });
        }
    }
    ui.set_room_legend(model(legend));
    let (fit_label, fit_kind) = match pred.and_then(|p| p.fit_residual_db) {
        Some(res) if res < 2.5 => (format!("Good fit ±{res:.1} dB"), 1),
        Some(res) if res < 4.5 => (format!("Rough fit ±{res:.1} dB"), 2),
        Some(res) => (format!("Weak fit ±{res:.1} dB"), 3),
        None => (String::new(), 0),
    };
    ui.set_room_fit_label(fit_label.into());
    ui.set_room_fit_kind(fit_kind);
    let cal_opt = pred.and_then(|p| p.calibration.as_ref());
    ui.set_room_has_calibration(cal_opt.is_some());
    let cal_summary = cal_opt
        .map(|cal| {
            let scope = match (!cal.mains_corr_db.is_empty(), !cal.subs_corr_db.is_empty()) {
                (true, true) => "RT60 + mains & sub curve",
                (true, false) => "RT60 + mains curve",
                (false, true) => "RT60 + sub curve",
                (false, false) => "RT60 only",
            };
            format!("Transfers {scope} ({:.2} s, fit ±{:.1} dB)", cal.measured_rt60_s, cal.residual_db)
        })
        .unwrap_or_default();
    ui.set_room_calibration_summary(cal_summary.into());
    if st.room.computing {
        ui.set_room_move_title("".into());
        ui.set_room_move_detail("".into());
        ui.set_room_text("Fitting modal room model to this measurement…".into());
    } else if let Some(p) = pred {
        // Re-format suggestion dynamically in case imperial/metric changed since caching.
        let (title, detail) = match p.map.as_ref().and_then(|m| m.suggestion.map(|s| (m, s))) {
            Some((m, s)) => {
                let lbl =
                    map_opts.get(map_idx as usize).map(|(_, _, l)| l.clone()).unwrap_or_else(|| "speaker".to_string());
                (
                    format!("Try moving {lbl}: {}", format_move_units(s.dx_m, s.dy_m, lbl.contains("mirrored"))),
                    format!(
                        "Predicted bass smoothness: ±{:.1} dB → ±{:.1} dB. Measure to confirm.",
                        m.current_db, s.predicted_db
                    ),
                )
            }
            None => (p.move_title.clone(), p.move_detail.clone()),
        };
        ui.set_room_move_title(title.into());
        ui.set_room_move_detail(detail.into());
        ui.set_room_text(p.text.clone().into());
    } else {
        ui.set_room_move_title("".into());
        ui.set_room_move_detail("".into());
        ui.set_room_text("".into());
    }
}

// ------------------------------------------------------------------------------------------
// Export
// ------------------------------------------------------------------------------------------

pub fn export_csv(ui: &AppWindow, shared: &Shared) {
    let (name, csv) = {
        let st = shared.lock().unwrap();
        if st.reanalysing {
            return;
        }
        let Some(pos) = st.selected.and_then(|s| st.positions.get(s)).filter(|p| !p.hidden) else { return };
        let opts = st.options();
        let smoothing = crate::app::SMOOTHING[ui.get_smoothing_index().clamp(0, 3) as usize];
        let r_cow = pos.report_at_smoothing(smoothing, st.calibration.as_ref());
        let r = r_cow.as_ref();
        let target = opts.report.target;
        let off = plot::target_offset(r, &target);
        let sys_cow = pos.system_view_at_smoothing(smoothing, st.calibration.as_ref(), opts.assess.crossover_mode);
        let system = sys_cow.as_deref();
        let clean_hdr = |s: &str| s.replace([',', '"', '\r', '\n'], " ");
        let mut csv = String::from("frequency_hz");
        for s in &r.speakers {
            let _ = write!(csv, ",{} (dB)", clean_hdr(&s.label));
        }
        if let Some(sv) = system {
            let _ = write!(csv, ",{} sum (dB)", clean_hdr(&sv.label));
        }
        let _ = write!(csv, ",target bass +{} dB (dB)", st.settings.bass_shelf_db);
        csv.push('\n');
        for (i, f) in r.grid.iter().enumerate() {
            if f.is_finite() {
                let _ = write!(csv, "{f:.2}");
            }
            for s in &r.speakers {
                match s.curve_db.get(i).copied().filter(|v| v.is_finite()) {
                    Some(v) => {
                        let _ = write!(csv, ",{v:.2}");
                    }
                    None => csv.push(','),
                }
            }
            if let Some(sv) = system {
                match sv
                    .grid
                    .iter()
                    .position(|g| (g - f).abs() < 1e-6)
                    .and_then(|k| sv.curve_db.get(k).copied())
                    .filter(|v| v.is_finite())
                {
                    Some(v) => {
                        let _ = write!(csv, ",{v:.2}");
                    }
                    None => csv.push(','),
                }
            }
            let tv = target.db_at(*f) + off;
            if tv.is_finite() {
                let _ = write!(csv, ",{tv:.2}");
            } else {
                csv.push(',');
            }
            csv.push('\n');
        }
        (pos.name.clone(), csv)
    };
    let file_name = format!("{}.csv", sanitize_filename_stem(&name));
    crate::file_dialog::save_file(
        ui,
        |d| d.set_file_name(&file_name).add_filter("CSV", &["csv"]),
        move |ui, path| {
            let path = crate::file_dialog::ensure_extension(path, "csv");
            match std::fs::write(&path, csv) {
                Ok(()) => set_status(&ui, OK, format!("Exported {}.", path.display())),
                Err(e) => set_status(&ui, ERROR, format!("Export failed: {e}")),
            }
        },
    );
}

fn sanitize_filename_stem(name: &str) -> String {
    let mut s: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            ' ' => '-',
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while s.ends_with(['.', ' ', '-']) {
        s.pop();
    }
    if s.is_empty() {
        return "measurement".into();
    }
    let upper = s.to_ascii_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if reserved {
        format!("_{s}")
    } else {
        s
    }
}
