//! Persistence for the Room planner (`planner.json`).

use super::{default_layout, living_room_dims, MAP_OFF};
use serde::{Deserialize, Serialize};
use sph_core::planner::{Layout, SET_ASIDE_MAX};
use sph_core::room::{Bay, Ceiling, Point3, RoomDims};
use sph_core::score::EqPlan;
use sph_core::sub_config::clamp_crossover_hz;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPlanner {
    pub layout: Layout,
    pub map_mode: i32,
    pub map_freq: f64,
    pub mirror_lock: bool,
    pub show_reflections: bool,
    pub show_ceiling: bool,
    pub area_index: i32,
    pub eq_index: i32,
    pub show_intro: bool,
    #[serde(default)]
    pub map_modes_version: u32,
    /// The bay last taken away, which turning the bay on brings back.
    pub last_bay: Option<Bay>,
}

impl Default for SavedPlanner {
    fn default() -> Self {
        let layout = default_layout();
        Self {
            area_index: layout.area as i32,
            eq_index: layout.eq.index(),
            layout,
            map_mode: 0,
            map_freq: 45.0,
            mirror_lock: true,
            show_reflections: true,
            show_ceiling: true,
            show_intro: true,
            map_modes_version: 1,
            last_bay: None,
        }
    }
}

impl SavedPlanner {
    pub(super) fn path() -> Option<PathBuf> {
        crate::storage::file("planner.json")
    }

    pub fn load() -> Self {
        let mut s: Self = Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        s.sanitize();
        s
    }

    pub(super) fn sanitize(&mut self) {
        if !self.layout.room.is_valid() {
            self.layout.room = living_room_dims();
        }
        self.layout.room.width = self.layout.room.width.clamp(1.5, 15.0);
        self.layout.room.length = self.layout.room.length.clamp(1.5, 15.0);
        // A rebuilt ceiling keeps the room's floor shape, wall notches, and bays.
        let orig = self.layout.room;
        let keep = |r: RoomDims| r.with_shape_from(orig).normalized();
        match self.layout.room.ceiling {
            Ceiling::Flat => {
                self.layout.room.height = self.layout.room.height.clamp(1.5, 40.0);
                self.layout.room = self.layout.room.normalized();
            }
            Ceiling::Slanted { high_wall, high_height } => {
                self.layout.room = keep(RoomDims::slanted(
                    self.layout.room.width,
                    self.layout.room.length,
                    self.layout.room.height.clamp(0.5, 40.0),
                    high_height.clamp(1.5, 40.0),
                    high_wall,
                ));
            }
            Ceiling::Gable { ridge, peak_height } => {
                self.layout.room = keep(RoomDims::gable(
                    self.layout.room.width,
                    self.layout.room.length,
                    self.layout.room.height.clamp(0.5, 40.0),
                    peak_height.clamp(1.5, 40.0),
                    ridge,
                ));
            }
            Ceiling::DoubleGable { flat_height, slope_run } => {
                let max_run = 0.5 * self.layout.room.width.min(self.layout.room.length);
                self.layout.room = keep(RoomDims::double_gable(
                    self.layout.room.width,
                    self.layout.room.length,
                    self.layout.room.height.clamp(0.5, 40.0),
                    flat_height.clamp(1.5, 40.0),
                    slope_run.clamp(0.05, max_run),
                ));
            }
        }
        if !self.layout.seat.x.is_finite() || !self.layout.seat.y.is_finite() || !self.layout.seat.z.is_finite() {
            self.layout.seat = Point3::new(self.layout.room.width * 0.5, self.layout.room.length * 0.62, 1.1);
        }
        self.layout.speakers.retain(|sp| sp.pos.x.is_finite() && sp.pos.y.is_finite() && sp.pos.z.is_finite());
        for sp in &mut self.layout.speakers {
            sp.sub_tune = sp.sub_tune.clamped();
        }
        self.layout.set_aside.truncate(SET_ASIDE_MAX);
        for s in &mut self.layout.set_aside {
            s.speaker.sub_tune = s.speaker.sub_tune.clamped();
        }
        self.layout.crossover_hz = clamp_crossover_hz(self.layout.crossover_hz);
        self.layout.clamp_into_room();
        if self.map_modes_version < 1 && self.map_mode == 3 {
            self.map_mode = MAP_OFF;
        }
        self.map_modes_version = 1;
        self.map_mode = self.map_mode.clamp(0, MAP_OFF);
        self.map_freq = if self.map_freq.is_finite() { self.map_freq.clamp(20.0, 200.0) } else { 45.0 };
        self.area_index = self.area_index.clamp(0, 2);
        self.eq_index = self.eq_index.clamp(0, 2);
        self.layout.area = self.area_index as u8;
        for w in &mut self.layout.seat_weights {
            if !w.is_finite() || *w < 0.0 {
                *w = 0.0;
            }
        }
        if self.layout.seat_weights.iter().all(|&w| w <= 1e-9) {
            self.layout.seat_weights = sph_core::seat_weights::DEFAULT_SEAT_WEIGHTS;
        }
        self.layout.eq = EqPlan::from_index(self.eq_index);
        self.layout.bass_shelf_db = if self.layout.bass_shelf_db.is_finite() {
            self.layout.bass_shelf_db.clamp(0.0, 10.0)
        } else {
            sph_core::planner::DEFAULT_BASS_SHELF_DB
        };
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let _ = self.save_to(&path);
    }

    pub(super) fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &json)?;
        if std::fs::rename(&tmp, path).is_err() {
            std::fs::write(path, &json)?;
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(())
    }
}
