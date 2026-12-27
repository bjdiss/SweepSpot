use super::*;
use crate::planner_view::render::WAVE_CYCLE_S;
use slint::{Timer, TimerMode};
use sph_core::planner::{wave_volume, WaveVolume};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const VOL_DRAG_CELLS_PER_M: f64 = 5.0;
const VOL_IDLE_CELLS_PER_M: f64 = 8.0;
const VOL_SLOW_THRESHOLD: Duration = Duration::from_millis(220);
const VOL_ANIM_MS: u64 = 16;

#[derive(Clone, PartialEq)]
struct Key {
    layout: Layout,
    hz_bits: u64,
    coarse: bool,
}

impl Key {
    fn new(layout: &Layout, hz: f64, coarse: bool) -> Self {
        let mut norm = layout.clone();
        // The standing-wave field does not read the floor covering.
        norm.keep_map_inputs(MapKind::Frequency { hz });
        // Moving the listening seat does not change the acoustic standing-wave field
        // unless subwoofer delay alignment depends on seat distance.
        let has_active_sub = norm.speakers.iter().any(|s| s.is_active_sub());
        let seat_unused = !has_active_sub
            || (!norm.sub_use_delay
                && !norm.auto_align_subs
                && !norm.auto_crossover
                && norm.speakers.iter().filter(|s| s.is_active_sub()).all(|s| s.sub_facing.is_some()));
        if seat_unused {
            norm.seat = Point3::new(0.0, 0.0, 0.0);
        }
        Self { layout: norm, hz_bits: hz.to_bits(), coarse }
    }
}

/// Whether `a` and `b` share one standing-wave volume at `hz`.
#[cfg(test)]
pub(super) fn same_key(a: &Layout, b: &Layout, hz: f64) -> bool {
    Key::new(a, hz, false) == Key::new(b, hz, false)
}

struct Job {
    key: Key,
    layout: Layout,
    hz: f64,
    cells_per_m: f64,
}

struct PackedVolume {
    dims: (u32, u32, u32),
    rgba8: Arc<Vec<u8>>,
    peak_phase: f32,
}

#[derive(Clone)]
pub(super) struct VolumeData {
    pub id: u64,
    pub dims: (u32, u32, u32),
    pub rgba8: Arc<Vec<u8>>,
    pub peak_phase: f32,
}

impl PartialEq for VolumeData {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

pub(super) struct WaveVol {
    running: bool,
    gen: u64,
    next_id: u64,
    cancel: Arc<AtomicBool>,
    pending: Option<Job>,
    requested_key: Option<Key>,
    cached_key: Option<Key>,
    last_drag_dur: Duration,
    cached: Option<VolumeData>,
    anim_timer: Timer,
    anim_start: Instant,
    paused_phase: Option<f32>,
}

impl Default for WaveVol {
    fn default() -> Self {
        Self {
            running: false,
            gen: 0,
            next_id: 1,
            cancel: Arc::new(AtomicBool::new(false)),
            pending: None,
            requested_key: None,
            cached_key: None,
            last_drag_dur: Duration::ZERO,
            cached: None,
            anim_timer: Timer::default(),
            anim_start: Instant::now(),
            paused_phase: None,
        }
    }
}

impl WaveVol {
    pub(super) fn deactivate(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.pending = None;
        self.anim_timer.stop();
        self.last_drag_dur = Duration::ZERO;
        if self.running {
            self.gen = self.gen.wrapping_add(1);
            self.requested_key = None;
        }
    }

    pub(super) fn sync(&mut self, ui: &AppWindow, c: &Controller, hz: f64) -> Option<(VolumeData, f32)> {
        if !c.layout.speakers.iter().any(|s| !s.disabled) {
            self.deactivate();
            self.requested_key = None;
            self.cached_key = None;
            self.cached = None;
            return None;
        }

        let coarse = c.dragging.is_some();
        let key = Key::new(&c.layout, hz, coarse);
        if self.requested_key.as_ref() != Some(&key) {
            let geom_or_freq_changed = self
                .cached_key
                .as_ref()
                .or(self.requested_key.as_ref())
                .is_some_and(|prev| prev.hz_bits != key.hz_bits || prev.layout.room != key.layout.room);
            if geom_or_freq_changed {
                self.cached = None;
                self.cached_key = None;
                self.paused_phase = None;
                self.last_drag_dur = Duration::ZERO;
            }
            let cells_per_m = if coarse || self.last_drag_dur > VOL_SLOW_THRESHOLD {
                VOL_DRAG_CELLS_PER_M
            } else {
                VOL_IDLE_CELLS_PER_M
            };
            let job = Job { key: key.clone(), layout: c.layout.clone(), hz, cells_per_m };
            let force_cancel = !coarse;
            self.requested_key = Some(key);
            if self.running {
                if force_cancel {
                    self.cancel.store(true, Ordering::Relaxed);
                    self.gen = self.gen.wrapping_add(1);
                }
                self.pending = Some(job);
            } else {
                self.launch(ui.as_weak(), job);
            }
        }

        let playing = c.wave_playing && self.cached.is_some();
        if playing {
            if !self.anim_timer.running() {
                self.anim_start = Instant::now();
                self.start_timer(ui.as_weak());
            }
        } else if self.anim_timer.running() {
            let phase = self.current_phase();
            self.paused_phase = Some(phase);
            self.anim_timer.stop();
        }

        let data = self.cached.clone()?;
        let phase = self.current_phase();
        Some((data, phase))
    }

    fn current_phase(&self) -> f32 {
        let base = self.paused_phase.unwrap_or_else(|| self.cached.as_ref().map_or(0.0, |v| v.peak_phase));
        if self.anim_timer.running() {
            let elapsed = self.anim_start.elapsed().as_secs_f32();
            (base + (elapsed / WAVE_CYCLE_S as f32) * TAU).rem_euclid(TAU)
        } else {
            base
        }
    }

    fn launch(&mut self, ui_weak: Weak<AppWindow>, job: Job) {
        self.gen = self.gen.wrapping_add(1);
        let generation = self.gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.running = true;
        self.pending = None;
        let job_key = job.key.clone();
        let was_coarse = job.key.coarse;
        std::thread::spawn(move || {
            sph_core::threads::lower_current_thread_priority();
            let t0 = Instant::now();
            let packed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                wave_volume(&job.layout, job.hz, job.cells_per_m, &cancel).map(|vol: WaveVolume| PackedVolume {
                    dims: (vol.nx as u32, vol.ny as u32, vol.nz as u32),
                    rgba8: Arc::new(vol.pack_rgba8()),
                    peak_phase: vol.peak_phase,
                })
            }))
            .ok()
            .flatten();
            let elapsed = t0.elapsed();
            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                with_state(|state_rc| {
                    on_finished(&ui, state_rc, generation, job_key, was_coarse, elapsed, packed);
                });
            });
        });
    }

    fn start_timer(&mut self, ui_weak: Weak<AppWindow>) {
        self.anim_timer.start(TimerMode::Repeated, Duration::from_millis(VOL_ANIM_MS), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            with_state(|state_rc| {
                let v = ui.global::<RoomView>();
                let p = ui.global::<Planner>();
                let active = ui.get_app_mode() == 0
                    && !ui.window().is_minimized()
                    && v.get_mode() == 1
                    && v.get_layer() == v.get_map_layer()
                    && p.get_map_mode() == 2
                    && v.get_map_3d_style() == 2
                    && p.get_wave_playing();
                if !active {
                    state_rc.borrow_mut().wave_vol.anim_timer.stop();
                    return;
                }
                ui.window().request_redraw();
            });
        });
    }
}

fn on_finished(
    ui: &AppWindow,
    state_rc: &Rc<RefCell<State>>,
    generation: u64,
    job_key: Key,
    was_coarse: bool,
    elapsed: Duration,
    result: Option<PackedVolume>,
) {
    let v = ui.global::<RoomView>();
    let p = ui.global::<Planner>();
    let active = ui.get_app_mode() == 0
        && !ui.window().is_minimized()
        && v.get_mode() == 1
        && v.get_layer() == v.get_map_layer()
        && p.get_map_mode() == 2
        && v.get_map_3d_style() == 2;
    let playing = active && p.get_wave_playing();
    let mut state = state_rc.borrow_mut();
    let wv = &mut state.wave_vol;
    wv.running = false;
    if was_coarse && result.is_some() {
        wv.last_drag_dur = elapsed;
    }

    let mut need_redraw = false;
    if generation == wv.gen {
        if let Some(PackedVolume { dims, rgba8, peak_phase }) = result {
            let id = wv.next_id;
            wv.next_id = wv.next_id.wrapping_add(1).max(1);
            wv.cached_key = Some(job_key);
            wv.cached = Some(VolumeData { id, dims, rgba8, peak_phase });
            if !playing {
                wv.paused_phase = Some(peak_phase);
            } else if !wv.anim_timer.running() {
                wv.anim_start = Instant::now();
                wv.start_timer(ui.as_weak());
            }
            need_redraw = true;
        }
    }

    if let Some(next) = wv.pending.take() {
        wv.launch(ui.as_weak(), next);
    }
    drop(state);
    if need_redraw {
        ui.window().request_redraw();
    }
}
