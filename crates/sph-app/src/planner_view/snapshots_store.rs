//! Pure disk persistence for saved room snapshots (`snapshots.json` + `snapshots/<id>.json`).
//!
//! Keeps `planner.json` untouched as the active live working copy for full backward compatibility.

use super::{room_summary, SavedPlanner};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const INDEX_FILE: &str = "snapshots.json";
const SNAPSHOTS_DIR: &str = "snapshots";
const INDEX_VERSION: u32 = 1;
pub(super) const MAX_NAME_LEN: usize = 64;
const MAX_SNAPSHOTS: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct SnapshotMeta {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) updated_unix: u64,
    pub(super) room_summary: String,
    pub(super) overall_score: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SnapshotIndex {
    pub(super) version: u32,
    pub(super) active_id: Option<String>,
    pub(super) pinned_compare_id: Option<String>,
    pub(super) snapshots: Vec<SnapshotMeta>,
}

impl Default for SnapshotIndex {
    fn default() -> Self {
        Self { version: INDEX_VERSION, active_id: None, pinned_compare_id: None, snapshots: Vec::new() }
    }
}

pub(super) struct SnapshotStore {
    index_path: PathBuf,
    dir: PathBuf,
}

impl SnapshotStore {
    pub(super) fn default_store() -> Option<Self> {
        let folder = crate::storage::folder()?;
        Some(Self { index_path: folder.join(INDEX_FILE), dir: folder.join(SNAPSHOTS_DIR) })
    }

    #[cfg(test)]
    pub(super) fn in_dir(root: &Path) -> Self {
        Self { index_path: root.join(INDEX_FILE), dir: root.join(SNAPSHOTS_DIR) }
    }

    fn item_path(&self, id: &str) -> Option<PathBuf> {
        is_safe_id(id).then(|| self.dir.join(format!("{id}.json")))
    }

    pub(super) fn load_index(&self) -> (SnapshotIndex, bool) {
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

    pub(super) fn save_index(&self, idx: &SnapshotIndex) -> std::io::Result<()> {
        write_atomic(&self.index_path, &serde_json::to_string_pretty(idx).map_err(std::io::Error::other)?)
    }

    pub(super) fn load_item(&self, id: &str) -> Result<SavedPlanner, String> {
        let path = self.item_path(id).ok_or_else(|| "invalid snapshot id".to_string())?;
        SavedPlanner::load_from(&path)
    }

    #[cfg(test)]
    pub(super) fn save_new(
        &self,
        idx: &mut SnapshotIndex,
        name: &str,
        saved: &SavedPlanner,
        score: Option<f32>,
    ) -> Result<SnapshotMeta, String> {
        self.save_new_opt(idx, name, saved, score, false)
    }

    pub(super) fn save_new_opt(
        &self,
        idx: &mut SnapshotIndex,
        name: &str,
        saved: &SavedPlanner,
        score: Option<f32>,
        pin_compare: bool,
    ) -> Result<SnapshotMeta, String> {
        self.save_new_inner(idx, name, saved, score, true, pin_compare)
    }

    /// Save a snapshot without changing `active_id` or `pinned_compare_id` (used before switching rooms).
    pub(super) fn save_backup(
        &self,
        idx: &mut SnapshotIndex,
        name: &str,
        saved: &SavedPlanner,
        score: Option<f32>,
    ) -> Result<SnapshotMeta, String> {
        self.save_new_inner(idx, name, saved, score, false, false)
    }

    fn save_new_inner(
        &self,
        idx: &mut SnapshotIndex,
        name: &str,
        saved: &SavedPlanner,
        score: Option<f32>,
        set_active: bool,
        pin_compare: bool,
    ) -> Result<SnapshotMeta, String> {
        if idx.snapshots.len() >= MAX_SNAPSHOTS {
            return Err(format!("Maximum of {MAX_SNAPSHOTS} snapshots reached."));
        }
        let now = now_unix();
        let id = next_id(idx, now);
        let final_name = sanitize_name(name).unwrap_or_else(|| format!("Snapshot {}", idx.snapshots.len() + 1));
        let path = self.item_path(&id).ok_or_else(|| "could not build snapshot path".to_string())?;
        saved.save_to(&path).map_err(|e| format!("could not save snapshot: {e}"))?;
        let meta = SnapshotMeta {
            id: id.clone(),
            name: final_name,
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

    pub(super) fn update_item(
        &self,
        idx: &mut SnapshotIndex,
        id: &str,
        saved: &SavedPlanner,
        score: Option<f32>,
    ) -> Result<SnapshotMeta, String> {
        let Some(pos) = idx.snapshots.iter().position(|m| m.id == id) else {
            return Err("snapshot not found".to_string());
        };
        let path = self.item_path(id).ok_or_else(|| "invalid snapshot id".to_string())?;
        saved.save_to(&path).map_err(|e| format!("could not update snapshot: {e}"))?;
        let prev_active = idx.active_id.replace(id.to_string());
        let prev = idx.snapshots[pos].clone();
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

    pub(super) fn rename_item(&self, idx: &mut SnapshotIndex, id: &str, raw_name: &str) -> Result<String, String> {
        let name = sanitize_name(raw_name).ok_or_else(|| "Enter a snapshot name.".to_string())?;
        let Some(pos) = idx.snapshots.iter().position(|m| m.id == id) else {
            return Err("snapshot not found".to_string());
        };
        let prev = idx.snapshots[pos].clone();
        idx.snapshots[pos].name = name.clone();
        idx.snapshots[pos].updated_unix = now_unix();
        if let Err(e) = self.save_index(idx) {
            idx.snapshots[pos] = prev;
            return Err(format!("could not update snapshot index: {e}"));
        }
        Ok(name)
    }

    pub(super) fn duplicate_item(&self, idx: &mut SnapshotIndex, id: &str) -> Result<SnapshotMeta, String> {
        let Some(orig) = idx.snapshots.iter().find(|m| m.id == id).cloned() else {
            return Err("snapshot not found".to_string());
        };
        let saved = self.load_item(id)?;
        // Duplicating a snapshot creates a copy on disk without hijacking the currently active snapshot.
        self.save_new_inner(idx, &format!("{} copy", orig.name), &saved, orig.overall_score, false, false)
    }

    pub(super) fn delete_item(&self, idx: &mut SnapshotIndex, id: &str) -> Result<(), String> {
        let Some(pos) = idx.snapshots.iter().position(|m| m.id == id) else {
            return Err("snapshot not found".to_string());
        };
        let prev = idx.clone();
        idx.snapshots.remove(pos);
        if idx.active_id.as_deref() == Some(id) {
            idx.active_id = None;
        }
        if idx.pinned_compare_id.as_deref() == Some(id) {
            idx.pinned_compare_id = None;
        }
        if let Err(e) = self.save_index(idx) {
            *idx = prev;
            return Err(format!("could not update snapshot index: {e}"));
        }
        if let Some(path) = self.item_path(id) {
            let _ = std::fs::remove_file(path);
        }
        Ok(())
    }
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn sanitize_name(raw: &str) -> Option<String> {
    let clean: String = raw.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME_LEN).collect();
    let trimmed = clean.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn next_id(idx: &SnapshotIndex, now: u64) -> String {
    for n in 1..10_000 {
        let cand = format!("s-{now}-{n}");
        if !idx.snapshots.iter().any(|m| m.id == cand) {
            return cand;
        }
    }
    format!("s-{now}-x")
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn write_atomic(path: &Path, json: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    std::fs::write(&tmp, json)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::room::RoomDims;

    #[test]
    fn snapshot_store_crud_and_quarantine_round_trip() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/snapshot-test")
            .join(format!("crud-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SnapshotStore::in_dir(&dir);

        let (mut idx, unreadable) = store.load_index();
        assert!(!unreadable);
        assert!(idx.snapshots.is_empty());

        let s1 = SavedPlanner::default();
        let meta = store.save_new(&mut idx, "Before panels", &s1, Some(68.0)).unwrap();
        assert_eq!(idx.snapshots.len(), 1);
        assert_eq!(store.load_item(&meta.id).unwrap().layout.room, s1.layout.room);

        let mut s2 = s1.clone();
        s2.layout.room = RoomDims::new(5.2, 6.4, 2.7);
        let upd = store.update_item(&mut idx, &meta.id, &s2, Some(74.0)).unwrap();
        assert_eq!(upd.overall_score, Some(74.0));
        assert!((store.load_item(&meta.id).unwrap().layout.room.width - 5.2).abs() < 1e-9);

        let renamed = store.rename_item(&mut idx, &meta.id, "  After panels \n").unwrap();
        assert_eq!(renamed, "After panels");
        assert_eq!(idx.active_id.as_deref(), Some(meta.id.as_str()));
        let dup = store.duplicate_item(&mut idx, &meta.id).unwrap();
        assert_eq!(dup.name, "After panels copy");
        assert_eq!(idx.snapshots.len(), 2);
        // Duplicating must not hijack the currently active snapshot.
        assert_eq!(idx.active_id.as_deref(), Some(meta.id.as_str()));

        store.delete_item(&mut idx, &meta.id).unwrap();
        assert_eq!(idx.snapshots.len(), 1);

        std::fs::write(&store.index_path, "{broken json").unwrap();
        let (clean, bad) = store.load_index();
        assert!(bad);
        assert!(clean.snapshots.is_empty());
        assert!(dir.join("snapshots.unreadable.json").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_new_opt_rolls_back_index_when_index_write_fails() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/snapshot-test")
            .join(format!("rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SnapshotStore::in_dir(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Create a directory at `<index_path>.tmp` so atomic index write deterministically fails.
        std::fs::create_dir_all(dir.join("snapshots.json.tmp")).unwrap();

        let mut idx = SnapshotIndex::default();
        let res = store.save_new_opt(&mut idx, "Should rollback", &SavedPlanner::default(), Some(55.0), true);
        assert!(res.is_err());
        assert!(idx.snapshots.is_empty());
        assert!(idx.active_id.is_none());
        assert!(idx.pinned_compare_id.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_ids_are_rejected() {
        assert!(is_safe_id("s-1700000-1"));
        assert!(!is_safe_id("../planner"));
        assert!(!is_safe_id("a/b"));
        assert!(!is_safe_id(""));
    }

    #[test]
    fn update_item_updates_active_id_and_rolls_back_on_index_failure() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/snapshot-test")
            .join(format!("update-active-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SnapshotStore::in_dir(&dir);

        let mut idx = SnapshotIndex::default();
        let s_a = SavedPlanner::default();
        let mut s_b = s_a.clone();
        s_b.layout.room = RoomDims::new(5.0, 6.2, 2.7);
        let meta_a = store.save_new(&mut idx, "Snap A", &s_a, Some(70.0)).unwrap();
        let meta_b = store.save_backup(&mut idx, "Snap B", &s_b, Some(65.0)).unwrap();
        assert_eq!(idx.active_id.as_deref(), Some(meta_a.id.as_str()));

        let mut s_b2 = s_b.clone();
        s_b2.layout.room = RoomDims::new(5.4, 6.5, 2.8);
        store.update_item(&mut idx, &meta_b.id, &s_b2, Some(78.0)).unwrap();
        assert_eq!(idx.active_id.as_deref(), Some(meta_b.id.as_str()));

        let (reloaded, bad) = store.load_index();
        assert!(!bad);
        assert_eq!(reloaded.active_id.as_deref(), Some(meta_b.id.as_str()));

        // Force index save failure to confirm active_id and metadata roll back cleanly.
        std::fs::create_dir_all(dir.join("snapshots.json.tmp")).unwrap();
        let prev_a_score = idx.snapshots.iter().find(|m| m.id == meta_a.id).unwrap().overall_score;
        let err = store.update_item(&mut idx, &meta_a.id, &s_a, Some(91.0));
        assert!(err.is_err());
        assert_eq!(idx.active_id.as_deref(), Some(meta_b.id.as_str()));
        assert_eq!(idx.snapshots.iter().find(|m| m.id == meta_a.id).unwrap().overall_score, prev_a_score);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
