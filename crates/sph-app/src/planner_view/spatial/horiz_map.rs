use super::*;
use crate::planner_view::render::{render_heatmap, render_wave_frame, RenderedHeatmap, WaveField, CVD_PALETTE};
use slint::{Timer, TimerMode};
use sph_core::planner::heatmap_at_z;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HORIZ_DRAG_CELLS_PER_M: f64 = 7.0;
const HORIZ_IDLE_CELLS_PER_M: f64 = 12.0;
const HORIZ_SLOW_THRESHOLD: Duration = Duration::from_millis(250);
const HORIZ_WAVE_FRAME_MS: u64 = 33;

/// Default evaluation height `Z` (m) of the standard horizontal planner heatmap for `kind`.
pub(super) fn default_slice_z(layout: &Layout, kind: MapKind) -> f64 {
    let max_h = layout.room.max_height();
    let z = match kind {
        MapKind::Speaker { index, .. } => layout.speakers.get(index).map_or(layout.seat.z, |s| s.pos.z),
        MapKind::Seat | MapKind::Frequency { .. } | MapKind::Clarity => layout.seat.z,
    };
    z.clamp(0.05, (max_h - 0.05).max(0.05))
}

fn layout_at_z(layout: &Layout, kind: MapKind, z: f64) -> (Layout, Option<f64>) {
    let mut out = layout.clone();
    let max_h = out.room.max_height();
    let zc = z.clamp(0.05, (max_h - 0.05).max(0.05));
    match kind {
        MapKind::Speaker { index, mirror } => {
            let shift_sp = |sp: &mut sph_core::planner::PlannedSpeaker| {
                let dz = zc - sp.pos.z;
                sp.pos.z = zc;
                if sp.is_tower() && sp.woofer_z.is_finite() && sp.woofer_z > 0.0 {
                    sp.woofer_z = (sp.woofer_z + dz).clamp(0.05, zc.max(0.05));
                }
            };
            if let Some(sp) = out.speakers.get_mut(index) {
                shift_sp(sp);
            }
            if mirror {
                if let Some(partner) = out.mirror_of(index) {
                    shift_sp(&mut out.speakers[partner]);
                }
            }
            (out, None)
        }
        // Keep physical `seat.z` untouched so sub alignment, crossover, and sloped-ceiling
        // clamping never distort; pass `Some(zc)` as explicit horizontal evaluation height.
        MapKind::Seat | MapKind::Frequency { .. } | MapKind::Clarity => (out, Some(zc)),
    }
}

#[derive(Clone, PartialEq)]
struct Key {
    layout: Layout,
    kind: MapKind,
    z_mm: i32,
    coarse: bool,
}

impl Key {
    fn new(layout: &Layout, kind: MapKind, z: f64, coarse: bool) -> Self {
        let (mut norm, _) = layout_at_z(layout, kind, z);
        // What no map of this kind reads (for the bass maps the floor covering) is no part of
        // the key.
        norm.keep_map_inputs(kind);
        if matches!(kind, MapKind::Seat) {
            let has_active_sub = norm.speakers.iter().any(|s| s.is_active_sub());
            let sub_depends_on_seat = has_active_sub
                && (norm.auto_align_subs
                    || norm.auto_crossover
                    || norm.speakers.iter().filter(|s| s.is_active_sub()).any(|s| s.sub_facing.is_none()));
            if !sub_depends_on_seat {
                norm.seat.x = 0.0;
                norm.seat.y = 0.0;
            }
        }
        Self { layout: norm, kind, z_mm: (z * 1000.0).round() as i32, coarse }
    }
}

/// Whether `a` and `b` share one slice map of `kind` at height `z`.
#[cfg(test)]
pub(super) fn same_key(a: &Layout, b: &Layout, kind: MapKind, z: f64) -> bool {
    Key::new(a, kind, z, false) == Key::new(b, kind, z, false)
}

struct Job {
    key: Key,
    layout: Layout,
    slice_z: Option<f64>,
    cells_per_m: f64,
    dark: bool,
    cvd: bool,
}

pub(super) struct HorizMap {
    running: bool,
    gen: u64,
    cancel: Arc<AtomicBool>,
    pending: Option<Job>,
    requested_key: Option<Key>,
    last_dark: bool,
    last_cvd: bool,
    last_drag_dur: Duration,
    cached_hm: Option<Heatmap>,
    cached_wave: Option<WaveField>,
    static_image: Image,
    image: Image,
    wave_timer: Timer,
    wave_start: Instant,
}

impl Default for HorizMap {
    fn default() -> Self {
        Self {
            running: false,
            gen: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            pending: None,
            requested_key: None,
            last_dark: false,
            last_cvd: false,
            last_drag_dur: Duration::ZERO,
            cached_hm: None,
            cached_wave: None,
            static_image: Image::default(),
            image: Image::default(),
            wave_timer: Timer::default(),
            wave_start: Instant::now(),
        }
    }
}

impl HorizMap {
    pub(super) fn deactivate(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.pending = None;
        self.wave_timer.stop();
        self.requested_key = None;
        self.cached_hm = None;
        self.cached_wave = None;
        self.static_image = Image::default();
        self.image = Image::default();
        self.last_drag_dur = Duration::ZERO;
        if self.running {
            self.gen = self.gen.wrapping_add(1);
        }
    }

    pub(super) fn sync(&mut self, ui: &AppWindow, c: &Controller, z_slice: f64, coarse: bool) -> Image {
        let Some(kind) = c.current_map_kind() else {
            self.deactivate();
            return Image::default();
        };

        let def_z = default_slice_z(&c.layout, kind);
        if (z_slice - def_z).abs() < 0.008 {
            // Matches the existing horizontal planner heatmap height: zero extra compute.
            self.deactivate();
            return ui.global::<Planner>().get_heatmap();
        }

        let dark = ui.get_is_dark();
        let cvd = CVD_PALETTE.load(Ordering::Relaxed);
        let key = Key::new(&c.layout, kind, z_slice, coarse);
        if self.requested_key.as_ref() != Some(&key) {
            let major_change = self
                .requested_key
                .as_ref()
                .is_some_and(|prev| prev.kind != key.kind || prev.layout.room != key.layout.room);
            if major_change {
                self.wave_timer.stop();
                self.cached_hm = None;
                self.cached_wave = None;
                self.static_image = Image::default();
                self.image = Image::default();
                self.last_drag_dur = Duration::ZERO;
            }
            let cells_per_m = if coarse || self.last_drag_dur > HORIZ_SLOW_THRESHOLD {
                HORIZ_DRAG_CELLS_PER_M
            } else {
                HORIZ_IDLE_CELLS_PER_M
            };
            let (layout, slice_z) = layout_at_z(&c.layout, kind, z_slice);
            let job = Job { key: key.clone(), layout, slice_z, cells_per_m, dark, cvd };
            let force_cancel = !coarse;
            self.requested_key = Some(key);
            self.last_dark = dark;
            self.last_cvd = cvd;
            if self.running {
                if force_cancel {
                    self.cancel.store(true, Ordering::Relaxed);
                    self.gen = self.gen.wrapping_add(1);
                }
                self.pending = Some(job);
            } else {
                self.launch(ui.as_weak(), job);
            }
        } else if dark != self.last_dark || cvd != self.last_cvd {
            self.last_dark = dark;
            self.last_cvd = cvd;
            if let Some(hm) = &self.cached_hm {
                let rendered = render_heatmap(hm, dark);
                self.cached_wave = rendered.wave;
                self.static_image = Image::from_rgba8(rendered.buffer);
                if !(matches!(kind, MapKind::Frequency { .. }) && c.wave_playing) {
                    self.image = self.static_image.clone();
                }
            }
        }

        let want_wave = matches!(kind, MapKind::Frequency { .. }) && c.wave_playing && self.cached_wave.is_some();
        if want_wave {
            if !self.wave_timer.running() {
                self.wave_start = Instant::now();
                if let Some(field) = &self.cached_wave {
                    self.image = Image::from_rgba8(render_wave_frame(field, 0.0, dark));
                }
                self.start_wave_timer(ui.as_weak());
            }
        } else {
            if self.wave_timer.running() {
                self.wave_timer.stop();
            }
            if self.static_image.size().width > 1 && self.image != self.static_image {
                self.image = self.static_image.clone();
            }
        }

        if self.image.size().width > 1 {
            self.image.clone()
        } else {
            ui.global::<Planner>().get_heatmap()
        }
    }

    fn launch(&mut self, ui_weak: Weak<AppWindow>, job: Job) {
        self.gen = self.gen.wrapping_add(1);
        let generation = self.gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.running = true;
        self.pending = None;
        let was_coarse = job.key.coarse;
        let dark = job.dark;
        let cvd = job.cvd;
        std::thread::spawn(move || {
            sph_core::threads::lower_current_thread_priority();
            let t0 = Instant::now();
            let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                heatmap_at_z(&job.layout, job.key.kind, job.slice_z, job.cells_per_m, &cancel).map(|hm| {
                    let img = render_heatmap(&hm, dark);
                    (hm, img)
                })
            }))
            .ok()
            .flatten();
            let elapsed = t0.elapsed();
            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                with_state(|state_rc| {
                    on_finished(&ui, state_rc, generation, was_coarse, (dark, cvd), elapsed, rendered);
                });
            });
        });
    }

    fn start_wave_timer(&mut self, ui_weak: Weak<AppWindow>) {
        self.wave_timer.start(TimerMode::Repeated, Duration::from_millis(HORIZ_WAVE_FRAME_MS), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            with_state(|state_rc| {
                let v = ui.global::<RoomView>();
                let p = ui.global::<Planner>();
                let active = ui.get_app_mode() == 0
                    && !ui.window().is_minimized()
                    && v.get_mode() == 1
                    && v.get_layer() == v.get_map_layer()
                    && v.get_map_3d_style() == 1
                    && p.get_map_mode() == 2
                    && p.get_wave_playing();
                let mut state = state_rc.borrow_mut();
                if !active {
                    state.horiz_map.wave_timer.stop();
                    return;
                }
                let dark = ui.get_is_dark();
                let t = state.horiz_map.wave_start.elapsed().as_secs_f64();
                if let Some(field) = &state.horiz_map.cached_wave {
                    state.horiz_map.image = Image::from_rgba8(render_wave_frame(field, t, dark));
                    ui.window().request_redraw();
                }
            });
        });
    }
}

fn on_finished(
    ui: &AppWindow,
    state_rc: &Rc<RefCell<State>>,
    generation: u64,
    was_coarse: bool,
    (job_dark, job_cvd): (bool, bool),
    elapsed: Duration,
    result: Option<(Heatmap, RenderedHeatmap)>,
) {
    let dark = ui.get_is_dark();
    let cvd = CVD_PALETTE.load(Ordering::Relaxed);
    let v = ui.global::<RoomView>();
    let p = ui.global::<Planner>();
    let active = ui.get_app_mode() == 0
        && !ui.window().is_minimized()
        && v.get_mode() == 1
        && v.get_layer() == v.get_map_layer()
        && v.get_map_3d_style() == 1;
    let wave_playing = active && p.get_wave_playing() && p.get_map_mode() == 2;
    let mut state = state_rc.borrow_mut();
    let hm_state = &mut state.horiz_map;
    hm_state.running = false;
    if was_coarse && result.is_some() {
        hm_state.last_drag_dur = elapsed;
    }

    let mut need_redraw = false;
    if generation == hm_state.gen {
        if let Some((hm, rendered)) = result {
            let rendered = if job_dark == dark && job_cvd == cvd { rendered } else { render_heatmap(&hm, dark) };
            hm_state.last_dark = dark;
            hm_state.last_cvd = cvd;
            let is_freq = matches!(hm.kind, MapKind::Frequency { .. });
            hm_state.cached_wave = rendered.wave;
            hm_state.cached_hm = Some(hm);
            hm_state.static_image = Image::from_rgba8(rendered.buffer);
            if is_freq && wave_playing {
                if let Some(field) = &hm_state.cached_wave {
                    let t = hm_state.wave_start.elapsed().as_secs_f64();
                    hm_state.image = Image::from_rgba8(render_wave_frame(field, t, dark));
                } else {
                    hm_state.image = hm_state.static_image.clone();
                }
                if !hm_state.wave_timer.running() {
                    hm_state.start_wave_timer(ui.as_weak());
                }
            } else {
                hm_state.image = hm_state.static_image.clone();
            }
            need_redraw = true;
        }
    }

    if let Some(next) = hm_state.pending.take() {
        hm_state.launch(ui.as_weak(), next);
    }
    drop(state);
    if need_redraw {
        ui.window().request_redraw();
    }
}
