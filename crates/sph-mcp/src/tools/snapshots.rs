//! Persistent room snapshots tool (`room_snapshots`), disk-compatible with `sph-app`'s
//! `snapshots.json` index and `snapshots/<id>.json` (`SavedPlanner`) item files.

use crate::safety::round_f64;
use crate::state::ServerState;
use crate::tools::desktop_sync::resolve_desktop_data_dir;
use crate::tools::helpers::{opt_bool, opt_str, req_str};
use crate::tools::live_reload::{attach_live_reload, ensure_desktop_layout_handover, sync_modified_layout_to_desktop};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sph_core::layout_file::{sanitize_layout, LayoutFile};
use sph_core::planner::{analyze, Analysis, Layout};
use sph_core::room::{Bay, Ceiling, Footprint, RoomDims};
use sph_core::units;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const INDEX_FILE: &str = "snapshots.json";
const SNAPSHOTS_DIR: &str = "snapshots";
const INDEX_VERSION: u32 = 1;
const MAX_NAME_LEN: usize = 64;
const MAX_ID_LEN: usize = 48;
const MAX_SNAPSHOTS: usize = 100;
static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn default_map_freq() -> f64 {
    45.0
}
fn default_true() -> bool {
    true
}
fn default_map_modes_version() -> u32 {
    1
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SnapshotMeta {
    id: String,
    name: String,
    updated_unix: u64,
    room_summary: String,
    overall_score: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SnapshotIndex {
    version: u32,
    active_id: Option<String>,
    pinned_compare_id: Option<String>,
    snapshots: Vec<SnapshotMeta>,
}

impl Default for SnapshotIndex {
    fn default() -> Self {
        Self { version: INDEX_VERSION, active_id: None, pinned_compare_id: None, snapshots: Vec::new() }
    }
}

/// Disk-compatible representation of `sph-app`'s `SavedPlanner`.
/// Unknown/UI-only desktop fields (`auto_rules`, `lr_distance_lock`, `head_distance_lock`,
/// `hide_end_reflections`, etc.) are preserved untouched via `extra`.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedPlannerFile {
    layout: Layout,
    #[serde(default)]
    map_mode: i32,
    #[serde(default = "default_map_freq")]
    map_freq: f64,
    #[serde(default = "default_true")]
    mirror_lock: bool,
    #[serde(default = "default_true")]
    show_reflections: bool,
    #[serde(default = "default_true")]
    show_ceiling: bool,
    #[serde(default)]
    area_index: i32,
    #[serde(default)]
    eq_index: i32,
    #[serde(default = "default_true")]
    show_intro: bool,
    #[serde(default = "default_map_modes_version")]
    map_modes_version: u32,
    #[serde(default)]
    last_bay: Option<Bay>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl SavedPlannerFile {
    fn from_layout(layout: Layout) -> Self {
        Self {
            area_index: (layout.area as i32).clamp(0, 2),
            eq_index: layout.eq.index(),
            layout,
            map_mode: 0,
            map_freq: default_map_freq(),
            mirror_lock: true,
            show_reflections: true,
            show_ceiling: true,
            show_intro: true,
            map_modes_version: default_map_modes_version(),
            last_bay: None,
            extra: BTreeMap::new(),
        }
    }

    fn apply_layout(&mut self, layout: Layout) {
        self.area_index = (layout.area as i32).clamp(0, 2);
        self.eq_index = layout.eq.index();
        self.layout = layout;
    }

    fn load_from(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let trimmed = raw.trim_start_matches('\u{FEFF}');
        let val: Value = serde_json::from_str(trimmed).map_err(|e| format!("invalid JSON {}: {e}", path.display()))?;
        let obj = val.as_object();
        let mut saved = if obj.is_some_and(|o| o.contains_key("layout") && !o.contains_key("format")) {
            let (has_area, has_eq) =
                obj.map_or((false, false), |o| (o.contains_key("area_index"), o.contains_key("eq_index")));
            let mut s: Self = serde_json::from_value(val).map_err(|e| format!("invalid planner data: {e}"))?;
            if !has_area {
                s.area_index = s.layout.area.min(2) as i32;
            }
            if !has_eq {
                s.eq_index = s.layout.eq.index();
            }
            s
        } else {
            Self::from_layout(LayoutFile::parse(trimmed).map_err(|e| format!("invalid layout: {e}"))?)
        };
        saved.area_index = saved.area_index.clamp(0, 2);
        saved.eq_index = saved.eq_index.clamp(0, 2);
        sanitize_layout(&mut saved.layout);
        Ok(saved)
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, &serde_json::to_string_pretty(self).map_err(std::io::Error::other)?)
    }
}

struct SnapshotStore {
    root: PathBuf,
    index_path: PathBuf,
    dir: PathBuf,
}

impl SnapshotStore {
    fn in_dir(root: PathBuf) -> Self {
        Self { index_path: root.join(INDEX_FILE), dir: root.join(SNAPSHOTS_DIR), root }
    }

    fn item_path(&self, id: &str) -> Result<PathBuf, String> {
        if !is_safe_id(id) {
            return Err(format!("invalid snapshot id '{id}' (use 1..={MAX_ID_LEN} ASCII alphanumeric, '-', or '_')"));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    fn load_index(&self) -> (SnapshotIndex, bool) {
        match std::fs::read_to_string(&self.index_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (SnapshotIndex::default(), false),
            Err(_) => (SnapshotIndex::default(), true),
            Ok(raw) => match serde_json::from_str::<SnapshotIndex>(raw.trim_start_matches('\u{FEFF}')) {
                Ok(mut idx) => {
                    idx.version = INDEX_VERSION;
                    idx.snapshots.retain(|m| is_safe_id(&m.id) && !m.name.trim().is_empty());
                    idx.snapshots.truncate(MAX_SNAPSHOTS);
                    if idx.active_id.as_deref().is_some_and(|id| !idx.snapshots.iter().any(|m| m.id == id)) {
                        idx.active_id = None;
                    }
                    if idx.pinned_compare_id.as_deref().is_some_and(|id| !idx.snapshots.iter().any(|m| m.id == id)) {
                        idx.pinned_compare_id = None;
                    }
                    (idx, false)
                }
                Err(_) => {
                    quarantine_unreadable(&self.index_path);
                    (SnapshotIndex::default(), true)
                }
            },
        }
    }

    fn save_index(&self, idx: &SnapshotIndex) -> std::io::Result<()> {
        write_atomic(&self.index_path, &serde_json::to_string_pretty(idx).map_err(std::io::Error::other)?)
    }

    fn find(&self, idx: &SnapshotIndex, id: &str) -> Result<(usize, SnapshotMeta), String> {
        let _ = self.item_path(id)?;
        let pos = idx.snapshots.iter().position(|m| m.id == id).ok_or_else(|| format!("snapshot '{id}' not found"))?;
        Ok((pos, idx.snapshots[pos].clone()))
    }

    fn save_new(
        &self,
        idx: &mut SnapshotIndex,
        raw_name: Option<&str>,
        saved: &SavedPlannerFile,
        score: Option<f32>,
        set_active: bool,
        pin_compare: bool,
    ) -> Result<SnapshotMeta, String> {
        if idx.snapshots.len() >= MAX_SNAPSHOTS {
            return Err(format!("maximum of {MAX_SNAPSHOTS} snapshots reached"));
        }
        let now = now_unix();
        let id = next_id(idx, now);
        let name = raw_name.and_then(sanitize_name).unwrap_or_else(|| format!("Snapshot {}", idx.snapshots.len() + 1));
        let path = self.item_path(&id)?;
        saved.save_to(&path).map_err(|e| format!("could not save snapshot: {e}"))?;
        let meta = SnapshotMeta {
            id: id.clone(),
            name,
            updated_unix: now,
            room_summary: room_summary(saved.layout.room),
            overall_score: score,
        };
        let prev_active = if set_active { idx.active_id.replace(id.clone()) } else { idx.active_id.clone() };
        let prev_pinned = if pin_compare { idx.pinned_compare_id.replace(id) } else { idx.pinned_compare_id.clone() };
        idx.snapshots.push(meta.clone());
        if let Err(e) = self.save_index(idx) {
            let _ = std::fs::remove_file(&path);
            idx.snapshots.pop();
            if set_active {
                idx.active_id = prev_active;
            }
            if pin_compare {
                idx.pinned_compare_id = prev_pinned;
            }
            return Err(format!("could not update snapshot index: {e}"));
        }
        Ok(meta)
    }

    fn update_item(
        &self,
        idx: &mut SnapshotIndex,
        id: &str,
        saved: &SavedPlannerFile,
        score: Option<f32>,
    ) -> Result<SnapshotMeta, String> {
        let (pos, prev) = self.find(idx, id)?;
        let path = self.item_path(id)?;
        saved.save_to(&path).map_err(|e| format!("could not update snapshot: {e}"))?;
        let prev_active = idx.active_id.replace(id.to_string());
        let meta = &mut idx.snapshots[pos];
        meta.updated_unix = now_unix();
        meta.room_summary = room_summary(saved.layout.room);
        meta.overall_score = score;
        let out = meta.clone();
        if let Err(e) = self.save_index(idx) {
            idx.snapshots[pos] = prev;
            idx.active_id = prev_active;
            return Err(format!("could not update snapshot index: {e}"));
        }
        Ok(out)
    }
}

/// Manage saved room snapshots compatible with the SweepSpot desktop app (`snapshots.json`).
pub fn room_snapshots(state: &mut ServerState, args: &Value) -> Result<Value, String> {
    let action = req_str(args, "action")?;
    let store = SnapshotStore::in_dir(resolve_snapshots_dir(state, opt_str(args, "data_dir"))?);
    let (mut idx, index_recovered) = store.load_index();

    match action {
        "list" => {
            let mut out = json!({
                "action": "list",
                "dir": store.root,
                "active_id": idx.active_id,
                "pinned_compare_id": idx.pinned_compare_id,
                "snapshots": idx.snapshots,
            });
            if index_recovered { out["index_recovered"] = json!(true); }
            Ok(out)
        }
        "save" => {
            ensure_desktop_layout_handover(state, args);
            let saved = SavedPlannerFile::from_layout(state.layout.clone());
            let pin = opt_bool(args, "pin_compare", false);
            let meta = store.save_new(&mut idx, opt_str(args, "name"), &saved, analyze_score_f32(&state.layout), true, pin)?;
            let live = crate::tools::session_sync::sync_snapshots_to_desktop(state, args, &store.root)?;
            Ok(attach_live_reload(json!({ "action": "save", "dir": store.root, "snapshot": meta, "active_id": idx.active_id, "pinned_compare_id": idx.pinned_compare_id }), live))
        }
        "update" => {
            ensure_desktop_layout_handover(state, args);
            let id = req_str(args, "id")?;
            let path = store.item_path(id)?;
            let _ = store.find(&idx, id)?;
            let mut saved = SavedPlannerFile::load_from(&path)?;
            saved.apply_layout(state.layout.clone());
            let meta = store.update_item(&mut idx, id, &saved, analyze_score_f32(&state.layout))?;
            let live = crate::tools::session_sync::sync_snapshots_to_desktop(state, args, &store.root)?;
            Ok(attach_live_reload(json!({ "action": "update", "dir": store.root, "snapshot": meta, "active_id": idx.active_id, "pinned_compare_id": idx.pinned_compare_id }), live))
        }
        "load" => action_load(state, args, &store, &mut idx),
        "rename" => {
            let out = action_rename(args, &store, &mut idx)?;
            let live = crate::tools::session_sync::sync_snapshots_to_desktop(state, args, &store.root)?;
            Ok(attach_live_reload(out, live))
        }
        "duplicate" => {
            let out = action_duplicate(args, &store, &mut idx)?;
            let live = crate::tools::session_sync::sync_snapshots_to_desktop(state, args, &store.root)?;
            Ok(attach_live_reload(out, live))
        }
        "delete" => {
            let out = action_delete(args, &store, &mut idx)?;
            let live = crate::tools::session_sync::sync_snapshots_to_desktop(state, args, &store.root)?;
            Ok(attach_live_reload(out, live))
        }
        "set_pinned_compare" => {
            let out = action_set_pinned_compare(args, &store, &mut idx)?;
            let live = crate::tools::session_sync::sync_snapshots_to_desktop(state, args, &store.root)?;
            Ok(attach_live_reload(out, live))
        }
        "compare" => action_compare(state, args, &store, &idx),
        other => Err(format!("unknown room_snapshots action '{other}' (expected list, save, update, load, rename, duplicate, delete, set_pinned_compare, compare)")),
    }
}

fn action_load(
    state: &mut ServerState,
    args: &Value,
    store: &SnapshotStore,
    idx: &mut SnapshotIndex,
) -> Result<Value, String> {
    let id = req_str(args, "id")?;
    let (_, meta) = store.find(idx, id)?;
    let mut saved = SavedPlannerFile::load_from(&store.item_path(id)?)?;
    sanitize_layout(&mut saved.layout);
    let prev_active = idx.active_id.replace(id.to_string());
    if let Err(e) = store.save_index(idx) {
        idx.active_id = prev_active;
        return Err(format!("could not update snapshot index: {e}"));
    }
    if saved.layout != state.layout {
        state.push_layout_undo();
    }
    state.layout = saved.layout;
    let live = sync_modified_layout_to_desktop(state, args)?;
    let resp = json!({ "action": "load", "dir": store.root, "snapshot": meta, "active_id": idx.active_id, "room": layout_counts(&state.layout) });
    Ok(attach_live_reload(resp, live))
}

fn action_rename(args: &Value, store: &SnapshotStore, idx: &mut SnapshotIndex) -> Result<Value, String> {
    let id = req_str(args, "id")?;
    let (pos, prev) = store.find(idx, id)?;
    let name = sanitize_name(req_str(args, "name")?).ok_or_else(|| "snapshot name cannot be empty".to_string())?;
    idx.snapshots[pos].name = name;
    idx.snapshots[pos].updated_unix = now_unix();
    let out = idx.snapshots[pos].clone();
    if let Err(e) = store.save_index(idx) {
        idx.snapshots[pos] = prev;
        return Err(format!("could not update snapshot index: {e}"));
    }
    Ok(json!({ "action": "rename", "dir": store.root, "snapshot": out }))
}

fn action_duplicate(args: &Value, store: &SnapshotStore, idx: &mut SnapshotIndex) -> Result<Value, String> {
    let id = req_str(args, "id")?;
    let (_, orig) = store.find(idx, id)?;
    let saved = SavedPlannerFile::load_from(&store.item_path(id)?)?;
    let fallback = format!("{} copy", orig.name);
    let meta = store.save_new(
        idx,
        Some(opt_str(args, "name").unwrap_or(&fallback)),
        &saved,
        orig.overall_score,
        false,
        false,
    )?;
    Ok(json!({ "action": "duplicate", "dir": store.root, "snapshot": meta, "active_id": idx.active_id }))
}

fn action_delete(args: &Value, store: &SnapshotStore, idx: &mut SnapshotIndex) -> Result<Value, String> {
    let id = req_str(args, "id")?;
    let (pos, _) = store.find(idx, id)?;
    let path = store.item_path(id)?;
    let prev = idx.clone();
    idx.snapshots.remove(pos);
    if idx.active_id.as_deref() == Some(id) {
        idx.active_id = None;
    }
    if idx.pinned_compare_id.as_deref() == Some(id) {
        idx.pinned_compare_id = None;
    }
    if let Err(e) = store.save_index(idx) {
        *idx = prev;
        return Err(format!("could not update snapshot index: {e}"));
    }
    let _ = std::fs::remove_file(path);
    Ok(
        json!({ "action": "delete", "dir": store.root, "deleted_id": id, "active_id": idx.active_id, "pinned_compare_id": idx.pinned_compare_id }),
    )
}

fn action_set_pinned_compare(args: &Value, store: &SnapshotStore, idx: &mut SnapshotIndex) -> Result<Value, String> {
    let next_id = match args.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            let _ = store.find(idx, trimmed)?;
            Some(trimmed.to_string())
        }
        Some(_) => return Err("'id' must be a snapshot id string or null".into()),
    };
    let prev = std::mem::replace(&mut idx.pinned_compare_id, next_id);
    if let Err(e) = store.save_index(idx) {
        idx.pinned_compare_id = prev;
        return Err(format!("could not update snapshot index: {e}"));
    }
    Ok(json!({ "action": "set_pinned_compare", "dir": store.root, "pinned_compare_id": idx.pinned_compare_id }))
}

fn action_compare(
    state: &mut ServerState,
    args: &Value,
    store: &SnapshotStore,
    idx: &SnapshotIndex,
) -> Result<Value, String> {
    let id_a = opt_str(args, "id_a").or_else(|| opt_str(args, "id")).ok_or("compare requires 'id_a' (or 'id')")?;
    let (_, meta_a) = store.find(idx, id_a)?;
    let saved_a = SavedPlannerFile::load_from(&store.item_path(id_a)?)?;
    let (label_b, layout_b, id_b_out) = match opt_str(args, "id_b") {
        Some(id_b) => {
            let (_, meta_b) = store.find(idx, id_b)?;
            (meta_b.name, SavedPlannerFile::load_from(&store.item_path(id_b)?)?.layout, json!(id_b))
        }
        None => {
            ensure_desktop_layout_handover(state, args);
            ("live".to_string(), state.layout.clone(), Value::Null)
        }
    };
    let (an_a, an_b) = (analyze(&saved_a.layout), analyze(&layout_b));
    Ok(json!({
        "action": "compare",
        "dir": store.root,
        "a": { "id": id_a, "name": meta_a.name, "scores": scores_json(&an_a), "counts": layout_counts(&saved_a.layout) },
        "b": { "id": id_b_out, "name": label_b, "scores": scores_json(&an_b), "counts": layout_counts(&layout_b) },
        "delta_b_minus_a": score_deltas_json(&an_a, &an_b),
    }))
}

fn resolve_snapshots_dir(state: &ServerState, explicit: Option<&str>) -> Result<PathBuf, String> {
    if let Some(d) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    if let Some(d) = resolve_desktop_data_dir(state, None) {
        return Ok(d);
    }
    if let Some(ref d) = state.config.data_dir {
        return Ok(d.clone());
    }
    if let Some(p) = state.layout_path.as_ref().and_then(|p| p.parent().filter(|d| !d.as_os_str().is_empty())) {
        return Ok(p.to_path_buf());
    }
    Err("could not locate snapshots directory; pass 'data_dir' explicitly".into())
}

fn scores_json(an: &Analysis) -> Value {
    let s = &an.scores;
    json!({
        "overall": round_f64(s.overall, 2),
        "bass": round_f64(s.bass, 2),
        "consistency": s.consistency.and_then(|v| round_f64(v, 2)),
        "image": s.image.and_then(|v| round_f64(v, 2)),
        "boundary": s.boundary_available.then(|| round_f64(s.boundary, 2)).flatten(),
        "reflections": s.reflections.and_then(|v| round_f64(v, 2)),
        "rough_db": round_f64(s.rough_db, 2),
    })
}

fn opt_delta(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(va), Some(vb)) => round_f64(vb - va, 2),
        _ => None,
    }
}

fn score_deltas_json(an_a: &Analysis, an_b: &Analysis) -> Value {
    let (a, b) = (&an_a.scores, &an_b.scores);
    json!({
        "overall": round_f64(b.overall - a.overall, 2),
        "bass": round_f64(b.bass - a.bass, 2),
        "consistency": opt_delta(a.consistency, b.consistency),
        "image": opt_delta(a.image, b.image),
        "boundary": opt_delta(a.boundary_available.then_some(a.boundary), b.boundary_available.then_some(b.boundary)),
        "reflections": opt_delta(a.reflections, b.reflections),
        "rough_db": round_f64(b.rough_db - a.rough_db, 2),
    })
}

fn layout_counts(layout: &Layout) -> Value {
    json!({
        "room_summary": room_summary(layout.room),
        "width_m": round_f64(layout.room.width, 3),
        "length_m": round_f64(layout.room.length, 3),
        "height_m": round_f64(layout.room.height, 3),
        "speakers": layout.speakers.len(),
        "objects": layout.objects.len(),
        "panels": layout.panels.len(),
    })
}

fn analyze_score_f32(layout: &Layout) -> Option<f32> {
    let s = analyze(layout).scores.overall;
    s.is_finite().then_some(s as f32)
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn sanitize_name(raw: &str) -> Option<String> {
    let collapsed =
        raw.chars().filter(|c| !c.is_control()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped: String = collapsed.chars().take(MAX_NAME_LEN).collect();
    let trimmed = clipped.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn next_id(idx: &SnapshotIndex, now: u64) -> String {
    (1..10_000)
        .map(|n| format!("s-{now}-{n}"))
        .find(|c| !idx.snapshots.iter().any(|m| m.id == *c))
        .unwrap_or_else(|| format!("s-{now}-x"))
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("snapshot");
    let tmp = path.with_file_name(format!(".{stem}.{}.{seq}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, content).and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn quarantine_unreadable(path: &Path) {
    for n in 1..100 {
        let name =
            if n == 1 { "snapshots.unreadable.json".to_string() } else { format!("snapshots.unreadable-{n}.json") };
        let dst = path.with_file_name(name);
        if !dst.exists() {
            let _ = std::fs::copy(path, dst);
            return;
        }
    }
}

/// Match `sph-app`'s `room_summary` format verbatim.
fn room_summary(r: RoomDims) -> String {
    let [x0, y0, x1, y1] = r.main_box();
    let (w, l) = (x1 - x0, y1 - y0);
    let notch_count = r.all_notches().iter().filter(|n| n.is_some()).count();
    let shape_prefix = match r.footprint {
        Footprint::Rectangle => String::new(),
        Footprint::LShape { .. } => "L-shape · ".to_string(),
        Footprint::UShape { .. } if notch_count > 1 => format!("{notch_count}-notch · "),
        Footprint::UShape { .. } => "U-shape · ".to_string(),
        Footprint::Polygon(p) => format!("Custom ({}-wall) · ", p.len()),
    };
    let slope_label = match r.ceiling {
        Ceiling::Slanted { .. } if !r.is_flat() => Some("sloped"),
        Ceiling::Gable { .. } if !r.is_flat() => Some("gable"),
        Ceiling::DoubleGable { .. } if !r.is_flat() => Some("attic"),
        _ => None,
    };
    let dims = match (r.ceiling, slope_label) {
        (Ceiling::Flat, _) => format!("{} × {} × {}", units::len(w), units::len(l), units::len(r.height)),
        (_, Some(lbl)) => format!(
            "{} × {} × {}–{} {lbl} ({:.1}°)",
            units::len(w),
            units::len(l),
            units::len(r.min_height()),
            units::len(r.max_height()),
            r.slope_angle_deg()
        ),
        _ => format!("{} × {} × {}", units::len(w), units::len(l), units::len(r.mean_height())),
    };
    let bays = r.bays();
    let bay = match bays.as_slice() {
        [] => String::new(),
        [b] => format!(" + {} bay", units::len(b.depth)),
        many => format!(" + {} bays", many.len()),
    };
    format!("{shape_prefix}{dims}{bay}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ServerConfig;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mcp-snapshot-test").join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn demo_state(dir: &Path) -> ServerState {
        ServerState::new(ServerConfig { demo_only: true, data_dir: Some(dir.to_path_buf()), ..Default::default() })
            .unwrap()
    }

    #[test]
    fn crud_preserve_desktop_extras_compare_and_pin() {
        let dir = temp_dir("crud");
        let dir_str = dir.to_string_lossy().to_string();
        let mut state = demo_state(&dir);

        let saved_a = room_snapshots(
            &mut state,
            &json!({ "action": "save", "data_dir": dir_str, "name": "  Baseline   room \n", "pin_compare": true, "sync_desktop": false }),
        ).unwrap();
        let id_a = saved_a["snapshot"]["id"].as_str().unwrap().to_string();
        assert_eq!(saved_a["snapshot"]["name"], "Baseline room");
        assert_eq!(saved_a["active_id"], id_a);
        assert_eq!(saved_a["pinned_compare_id"], id_a);

        // Inject desktop-only UI fields to verify update/duplicate preserve them untouched.
        let item_path = dir.join(SNAPSHOTS_DIR).join(format!("{id_a}.json"));
        let mut raw_val: Value = serde_json::from_str(&std::fs::read_to_string(&item_path).unwrap()).unwrap();
        raw_val["lr_distance_lock"] = json!(true);
        raw_val["head_distance_lock"] = json!(true);
        raw_val["hide_end_reflections"] = json!(true);
        raw_val["map_mode"] = json!(2);
        raw_val["map_freq"] = json!(63.5);
        raw_val["mirror_lock"] = json!(false);
        raw_val["auto_rules"] = json!({ "min_wall_m": 0.42, "custom_flag": "kept" });
        std::fs::write(&item_path, serde_json::to_string_pretty(&raw_val).unwrap()).unwrap();

        state.layout.room = RoomDims::new(5.2, 6.4, 2.7);
        room_snapshots(
            &mut state,
            &json!({ "action": "update", "data_dir": dir_str, "id": id_a, "sync_desktop": false }),
        )
        .unwrap();
        let after_update: Value = serde_json::from_str(&std::fs::read_to_string(&item_path).unwrap()).unwrap();
        assert_eq!(after_update["lr_distance_lock"], true);
        assert_eq!(after_update["head_distance_lock"], true);
        assert_eq!(after_update["hide_end_reflections"], true);
        assert_eq!(after_update["map_mode"], 2);
        assert_eq!(after_update["map_freq"], 63.5);
        assert_eq!(after_update["mirror_lock"], false);
        assert_eq!(after_update["auto_rules"]["custom_flag"], "kept");
        assert!((after_update["layout"]["room"]["width"].as_f64().unwrap() - 5.2).abs() < 1e-6);

        let dup =
            room_snapshots(&mut state, &json!({ "action": "duplicate", "data_dir": dir_str, "id": id_a })).unwrap();
        let id_dup = dup["snapshot"]["id"].as_str().unwrap().to_string();
        assert_eq!(dup["snapshot"]["name"], "Baseline room copy");
        assert_eq!(dup["active_id"], id_a);
        let dup_raw: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join(SNAPSHOTS_DIR).join(format!("{id_dup}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(dup_raw["auto_rules"]["custom_flag"], "kept");

        let ren = room_snapshots(
            &mut state,
            &json!({ "action": "rename", "data_dir": dir_str, "id": id_dup, "name": "  Second   room " }),
        )
        .unwrap();
        assert_eq!(ren["snapshot"]["name"], "Second room");

        state.layout.room = RoomDims::new(4.0, 5.0, 2.5);
        let saved_b = room_snapshots(
            &mut state,
            &json!({ "action": "save", "data_dir": dir_str, "name": "Compact", "sync_desktop": false }),
        )
        .unwrap();
        let id_b = saved_b["snapshot"]["id"].as_str().unwrap().to_string();

        let cmp_ab = room_snapshots(
            &mut state,
            &json!({ "action": "compare", "data_dir": dir_str, "id_a": id_a, "id_b": id_b }),
        )
        .unwrap();
        assert_eq!(cmp_ab["a"]["id"], id_a);
        assert_eq!(cmp_ab["b"]["id"], id_b);
        assert!(cmp_ab["delta_b_minus_a"]["overall"].is_number());
        assert_eq!(cmp_ab["a"]["counts"]["width_m"], 5.2);
        assert_eq!(cmp_ab["b"]["counts"]["width_m"], 4.0);

        state.layout.room = RoomDims::new(5.2, 6.4, 2.7);
        let cmp_live =
            room_snapshots(&mut state, &json!({ "action": "compare", "data_dir": dir_str, "id": id_a })).unwrap();
        assert!(cmp_live["b"]["id"].is_null());
        assert_eq!(cmp_live["b"]["name"], "live");
        assert_eq!(cmp_live["delta_b_minus_a"]["overall"], 0.0);

        let loaded = room_snapshots(
            &mut state,
            &json!({ "action": "load", "data_dir": dir_str, "id": id_b, "live_reload": false }),
        )
        .unwrap();
        assert_eq!(loaded["active_id"], id_b);
        assert!((state.layout.room.width - 4.0).abs() < 1e-6);

        let list = room_snapshots(&mut state, &json!({ "action": "list", "data_dir": dir_str })).unwrap();
        assert_eq!(list["snapshots"].as_array().unwrap().len(), 3);
        assert_eq!(list["active_id"], id_b);
        assert_eq!(list["pinned_compare_id"], id_a);

        assert_eq!(
            room_snapshots(&mut state, &json!({ "action": "set_pinned_compare", "data_dir": dir_str, "id": id_b }))
                .unwrap()["pinned_compare_id"],
            id_b
        );
        assert!(room_snapshots(
            &mut state,
            &json!({ "action": "set_pinned_compare", "data_dir": dir_str, "id": null })
        )
        .unwrap()["pinned_compare_id"]
            .is_null());

        room_snapshots(&mut state, &json!({ "action": "set_pinned_compare", "data_dir": dir_str, "id": id_b }))
            .unwrap();
        let del = room_snapshots(&mut state, &json!({ "action": "delete", "data_dir": dir_str, "id": id_b })).unwrap();
        assert!(del["active_id"].is_null());
        assert!(del["pinned_compare_id"].is_null());
        assert!(!dir.join(SNAPSHOTS_DIR).join(format!("{id_b}.json")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unsafe_ids_and_recovers_corrupt_index() {
        let dir = temp_dir("security");
        let dir_str = dir.to_string_lossy().to_string();
        let mut state = demo_state(&dir);

        let max_ok = "a".repeat(MAX_ID_LEN);
        assert!(is_safe_id(&max_ok));
        let too_long = "a".repeat(MAX_ID_LEN + 1);
        for bad in ["", "../planner", "a/b", "a\\b", "bad\0id", "dot.name", too_long.as_str()] {
            assert!(!is_safe_id(bad), "expected unsafe id rejected: {bad:?}");
            assert!(room_snapshots(&mut state, &json!({ "action": "load", "data_dir": dir_str, "id": bad })).is_err());
        }

        std::fs::write(dir.join(INDEX_FILE), "{not valid json").unwrap();
        let list = room_snapshots(&mut state, &json!({ "action": "list", "data_dir": dir_str })).unwrap();
        assert_eq!(list["index_recovered"], true);
        assert!(list["snapshots"].as_array().unwrap().is_empty());
        assert!(dir.join("snapshots.unreadable.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn action_load_does_not_mutate_state_when_index_save_fails() {
        let dir = temp_dir("load-rollback");
        let dir_str = dir.to_string_lossy().to_string();
        let mut state = demo_state(&dir);
        let saved = room_snapshots(
            &mut state,
            &json!({ "action": "save", "data_dir": dir_str, "name": "Snap", "sync_desktop": false }),
        )
        .unwrap();
        let id = saved["snapshot"]["id"].as_str().unwrap().to_string();
        let orig_w = state.layout.room.width;
        state.layout.room.width = 7.5;
        let before = state.layout.clone();
        assert!(orig_w != before.room.width);

        // Replace snapshots.json with a directory so atomic rename onto it fails.
        let idx_path = dir.join(INDEX_FILE);
        let raw_idx = std::fs::read_to_string(&idx_path).unwrap();
        let parsed_idx: SnapshotIndex = serde_json::from_str(&raw_idx).unwrap();
        std::fs::remove_file(&idx_path).unwrap();
        std::fs::create_dir(&idx_path).unwrap();

        let store = SnapshotStore::in_dir(dir.clone());
        let mut idx = parsed_idx;
        let err = action_load(&mut state, &json!({ "id": id, "live_reload": false }), &store, &mut idx);
        assert!(err.is_err());
        assert_eq!(state.layout, before);
        assert_eq!(state.layout_undo.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
