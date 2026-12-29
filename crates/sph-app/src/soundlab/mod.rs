//! Controller for the Sound lab tab (`ui/soundlab_view.slint`).
//! Drives 40 interactive acoustic visualizations sharing one blueprint grammar,
//! with a 33 ms animation timer that stays stopped whenever another tab is active.

mod catalog;
pub use catalog::resolve_lab_query;
mod controls;
mod controls_extra;
mod controls_intuition;
mod controls_meta;
mod controls_practical;
mod deep_link;
mod guide_art;
mod guide_art_fourth;
mod guide_art_second;
mod guide_art_third;
mod guides;
mod guides_extra;
mod guides_practical;
mod labs_bass;
mod labs_couch_eq;
mod labs_curve_xo;
mod labs_delay_asym;
mod labs_dual_subs;
mod labs_extra;
mod labs_height_open;
mod labs_intuition;
mod labs_intuition_two;
mod labs_more;
mod labs_physics;
mod labs_practical;
mod labs_practical_two;
mod labs_room;
mod labs_schroeder;
mod labs_surfaces;
mod labs_timing;
mod labs_vertical;
mod room_seed;
mod state;
mod svg;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel, Weak};

use catalog::{Pal, LAB_COUNT, STAGE_H, STAGE_W};
use labs_bass::{GHOST_MAX_M, GHOST_MIN_M, GHOST_PX_PER_M, GHOST_WALL_X, GHOST_WALL_Y};
use labs_extra::{EQT_IDEAL_Y, EQT_SEAT_Y_MAX, EQT_SEAT_Y_MIN, PORT_PX_PER_M, PORT_WALL_X, VL_FLOOR_Y, VL_PX_PER_M};
use labs_more::{CL_PX_PER_M, CL_WALL_X, CL_WALL_Y};
use labs_room::{BACK_MAX_M, BACK_MIN_M, BACK_PX_PER_M, BACK_WALL_X};
use labs_vertical::{FB_FLOOR_Y, FB_PX_PER_M};
pub(crate) use state::{FrameOut, LabState};

use crate::{AppWindow, Learning, LearningHandle as UiHandle, LearningSlider};

const FRAME_MS: u64 = 33;

thread_local! {
    static ACTIVE: RefCell<Option<std::rc::Weak<RefCell<LearningCtrl>>>> = const { RefCell::new(None) };
}

pub struct LearningHandle {
    _ctrl: Rc<RefCell<LearningCtrl>>,
}

struct LearningCtrl {
    ui: Weak<AppWindow>,
    lab: usize,
    return_mode: Option<i32>,
    playing: bool,
    dark: bool,
    st: LabState,
    timer: Rc<Timer>,
    handles_model: Rc<VecModel<UiHandle>>,
    sliders_model: Rc<VecModel<LearningSlider>>,
}

impl LearningCtrl {
    fn pal(&self) -> Pal {
        Pal::new(self.dark)
    }

    fn push_controls(&self, ui: &AppWindow) {
        let g = ui.global::<Learning>();
        let (presets, sliders, toggles) = controls::build_controls(self.lab, &self.st, &self.pal());
        g.set_presets(ModelRc::new(VecModel::from(presets)));
        self.sliders_model.set_vec(sliders);
        g.set_sliders(self.sliders_model.clone().into());
        g.set_toggles(ModelRc::new(VecModel::from(toggles)));
    }

    fn sync_sliders_in_place(&self) {
        let (presets, sliders, toggles) = controls::build_controls(self.lab, &self.st, &self.pal());
        for (i, s) in sliders.into_iter().enumerate() {
            if i < self.sliders_model.row_count() {
                self.sliders_model.set_row_data(i, s);
            }
        }
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<Learning>();
            g.set_presets(ModelRc::new(VecModel::from(presets)));
            g.set_toggles(ModelRc::new(VecModel::from(toggles)));
        }
    }

    fn push_handles_fresh(&self, ui: &AppWindow) {
        self.handles_model.set_vec(controls::compute_handles(self.lab, &self.st));
        ui.global::<Learning>().set_stage_handles(self.handles_model.clone().into());
    }

    fn sync_handles_in_place(&self) {
        for (i, h) in controls::compute_handles(self.lab, &self.st).into_iter().enumerate() {
            if i < self.handles_model.row_count() {
                self.handles_model.set_row_data(i, h);
            }
        }
    }

    fn render_frame(&self, ui: &AppWindow) {
        let pal = self.pal();
        let out = match self.lab {
            0 => labs_bass::render_ghost(&self.st, &pal),
            1 => labs_bass::render_modes(&self.st, &pal),
            2 => labs_dual_subs::render_dual_subs(&self.st, &pal),
            3 => labs_room::render_back_wall(&self.st, &pal),
            4 => labs_room::render_room_ratios(&self.st, &pal),
            5 => labs_extra::render_port_wall(&self.st, &pal),
            6 => labs_more::render_corner_loading(&self.st, &pal),
            7 => labs_more::render_sub_crawl(&self.st, &pal),
            8 => labs_vertical::render_floor_bounce(&self.st, &pal),
            9 => labs_schroeder::render_schroeder(&self.st, &pal),
            10 => labs_extra::render_vertical_axis(&self.st, &pal),
            11 => labs_schroeder::render_absorption(&self.st, &pal),
            12 => labs_more::render_excursion(&self.st, &pal),
            13 => labs_timing::render_sub_phase(&self.st, &pal),
            14 => labs_timing::render_stereo(&self.st, &pal),
            15 => labs_extra::render_equilateral(&self.st, &pal),
            16 => labs_vertical::render_toe_in(&self.st, &pal),
            17 => labs_timing::render_reflections(&self.st, &pal),
            18 => labs_more::render_clarity(&self.st, &pal),
            19 => labs_physics::render_diffraction(&self.st, &pal),
            20 => labs_couch_eq::render_couch_eq(&self.st, &pal),
            21 => labs_physics::render_eq_lesson(&self.st, &pal),
            22 => labs_surfaces::render_panel_air_gap(&self.st, &pal),
            23 => labs_surfaces::render_desk_bounce(&self.st, &pal),
            24 => labs_height_open::render_lift_sub(&self.st, &pal),
            25 => labs_height_open::render_openings(&self.st, &pal),
            26 => labs_delay_asym::render_sub_delay(&self.st, &pal),
            27 => labs_delay_asym::render_asymmetric(&self.st, &pal),
            28 => labs_curve_xo::render_house_curve(&self.st, &pal),
            29 => labs_curve_xo::render_xo_slopes(&self.st, &pal),
            30 => labs_intuition::render_db_power(&self.st, &pal),
            31 => labs_intuition::render_critical_dist(&self.st, &pal),
            32 => labs_intuition_two::render_gap_leak(&self.st, &pal),
            33 => labs_intuition_two::render_mono_comb(&self.st, &pal),
            34 => labs_practical::render_baffle_step(&self.st, &pal),
            35 => labs_practical::render_diffusion(&self.st, &pal),
            36 => labs_practical::render_sensitivity(&self.st, &pal),
            37 => labs_practical_two::render_room_gain(&self.st, &pal),
            38 => labs_practical_two::render_smoothing(&self.st, &pal),
            _ => labs_practical_two::render_noise(&self.st, &pal),
        };
        let g = ui.global::<Learning>();
        g.set_verdict_text(out.verdict_text.into());
        g.set_verdict_color(out.verdict_color);
        g.set_stage_badge(out.stage_badge.into());
        g.set_stage_top_label(out.stage_top_label.into());
        g.set_stage_left_label(out.stage_left_label.into());
        g.set_stage_corner_note(out.stage_corner_note.into());
        if let Some(img) = out.stage_field {
            g.set_show_stage_field(true);
            g.set_stage_field(img);
        } else {
            g.set_show_stage_field(false);
        }
        g.set_stage_layers(ModelRc::new(VecModel::from(out.stage_layers)));
        g.set_stage_nodes(ModelRc::new(VecModel::from(out.stage_nodes)));
        g.set_stage_pills(ModelRc::new(VecModel::from(out.stage_pills)));
        g.set_sum_layers(ModelRc::new(VecModel::from(out.sum_layers)));
        g.set_sum_badge(out.sum_badge.into());
        g.set_sum_badge_color(out.sum_badge_color);
        g.set_sum_readout(out.sum_readout.into());
        g.set_sum_readout_color(out.sum_readout_color);
        g.set_chart_title(out.chart_title.into());
        g.set_chart_badge(out.chart_badge.into());
        g.set_chart_badge_color(out.chart_badge_color);
        g.set_chart_layers(ModelRc::new(VecModel::from(out.chart_layers)));
        g.set_chart_track_shown(out.chart_track_shown);
        g.set_footer_readout(out.footer_readout.into());
    }

    fn tick(&mut self, dt: f64) {
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.get_app_mode() != 4 {
            self.timer.stop();
            return;
        }
        if ui.window().is_minimized() {
            return;
        }
        let ease = 1.0 - (-dt * 9.0).exp();
        if !self.st.g_dragging {
            self.st.g_x += (self.st.g_tx - self.st.g_x) * ease;
            self.st.g_y += (self.st.g_ty - self.st.g_y) * ease;
            self.st.g_z += (self.st.g_tz - self.st.g_z) * ease;
        }
        let eq_target = if self.st.g_eq_on { 1.0 } else { 0.0 };
        self.st.g_eq_blend += (eq_target - self.st.g_eq_blend) * (1.0 - (-dt * 11.0).exp());
        if self.playing {
            self.st.phase += dt * 3.1;
        }
        if self.lab == 0 && !self.st.g_dragging {
            self.sync_handles_in_place();
        }
        self.render_frame(&ui);
    }

    fn sync_timer(&self, active: bool) {
        if active && self.playing {
            if !self.timer.running() {
                self.timer.start(TimerMode::Repeated, Duration::from_millis(FRAME_MS), || {
                    ACTIVE.with(|slot| {
                        if let Some(rc) = slot.borrow().as_ref().and_then(|w| w.upgrade()) {
                            rc.borrow_mut().tick(FRAME_MS as f64 / 1000.0);
                        }
                    });
                });
            }
        } else {
            self.timer.stop();
        }
    }

    fn apply_preset(&mut self, idx: usize) {
        let paused = !self.playing;
        let st = &mut self.st;
        match self.lab {
            0 => {
                if idx == 0 {
                    st.g_tx = 1.0;
                    st.g_ty = 1.0;
                    st.g_tz = 1.0;
                } else {
                    st.g_tx = 0.75;
                    st.g_ty = 0.45;
                    st.g_tz = 1.05;
                }
                if paused {
                    st.g_x = st.g_tx;
                    st.g_y = st.g_ty;
                    st.g_z = st.g_tz;
                }
                st.g_auto_track = true;
            }
            1 => st.m_order = (idx as i32 + 1).clamp(1, 4),
            2 => st.s_count = (idx as i32 + 1).clamp(1, 3),
            3 => st.bw_dist_m = [0.15, 0.47, 1.00][idx.min(2)],
            4 => {
                let (w, l, h) = [(4.0, 4.0, 2.0), (4.2, 5.4, 2.6), (3.8, 5.6, 2.4)][idx.min(2)];
                st.rr_w_m = w;
                st.rr_l_m = l;
                st.rr_h_m = h;
            }
            5 => st.pw_gap_m = [0.05, 0.15, 0.60][idx.min(2)],
            6 => {
                let (x, y, fl) = [(1.25, 0.85, false), (0.28, 0.85, false), (0.28, 0.28, true)][idx.min(2)];
                st.cl_x_m = x;
                st.cl_y_m = y;
                st.cl_on_floor = fl;
            }
            7 => st.scw_swapped = idx == 1,
            8 => st.fb_spk_h_m = if idx == 0 { 0.45 } else { 0.85 },
            9 => st.sc_room = idx.min(2) as i32,
            10 => st.vl_ear_h_m = [0.65, 0.95, 1.35][idx.min(2)],
            12 => st.ex_freq_hz = [40.0, 80.0, 160.0][idx.min(2)],
            13 => st.p_xover_hz = [60.0, 80.0, 100.0][idx.min(2)],
            14 => {
                st.st_seat_x = STAGE_W * 0.5 + [0.0, 22.0, 44.0][idx.min(2)];
                st.st_seat_y = 336.0;
            }
            15 => st.eqt_seat_y = [305.3, EQT_IDEAL_Y, 148.0][idx.min(2)],
            16 => st.ti_deg = [0.0, 30.0, 45.0][idx.min(2)],
            17 => st.r_spk_x = if idx == 0 { 188.0 } else { 296.0 },
            18 => st.clr_delay_ms = [8.0, 26.0, 70.0, 110.0][idx.min(3)],
            19 => {
                st.d_obstacle = if idx == 0 { 0 } else { 1 };
                if st.d_obstacle == 1 {
                    st.d_obs_ny = st.d_obs_ny.clamp(0.29, 0.71);
                }
            }
            20 => st.ce_mode = idx.min(2) as i32,
            21 => {
                st.eq_is_peak = idx == 0;
                st.eq_gain_db = 0.0;
            }
            n if n >= 34 => controls_practical::apply_preset_practical(n, st, idx),
            n if n >= 30 => controls_intuition::apply_preset_intuition(n, st, idx),
            n => controls_extra::apply_preset_extra(n, st, idx),
        }
    }

    fn apply_slider(&mut self, id: i32, val: f64) {
        let st = &mut self.st;
        match self.lab {
            0 => {
                st.g_z = val;
                st.g_tz = val;
            }
            1 => st.m_length_m = val,
            3 => st.bw_dist_m = val,
            4 => {
                if id == 0 {
                    st.rr_w_m = val;
                } else {
                    st.rr_l_m = val;
                }
            }
            5 => st.pw_gap_m = val,
            8 => st.fb_spk_h_m = val,
            9 => st.sc_freq_hz = val.exp(),
            10 => st.vl_ear_h_m = val,
            12 => st.ex_freq_hz = val.exp(),
            13 => st.p_delay_ms = val,
            16 => st.ti_deg = val,
            18 => st.clr_delay_ms = val,
            19 => st.d_freq_hz = val.exp(),
            21 => st.eq_gain_db = val,
            n if n >= 34 => controls_practical::apply_slider_practical(n, st, id, val),
            n if n >= 30 => controls_intuition::apply_slider_intuition(n, st, val),
            n if n >= 22 => controls_extra::apply_slider_extra(n, st, id, val),
            _ => {}
        }
    }

    fn apply_toggle(&mut self, id: i32) {
        let st = &mut self.st;
        match self.lab {
            0 => {
                st.g_eq_on = !st.g_eq_on;
                if !self.playing {
                    st.g_eq_blend = if st.g_eq_on { 1.0 } else { 0.0 };
                }
            }
            2 => st.s_mode = if st.s_mode == 1 { 2 } else { 1 },
            5 => st.pw_rear_port = !st.pw_rear_port,
            6 => st.cl_on_floor = !st.cl_on_floor,
            8 => st.fb_rug_on = !st.fb_rug_on,
            11 => match id {
                0 => st.ab_rug = !st.ab_rug,
                1 => st.ab_sofa = !st.ab_sofa,
                _ => st.ab_traps = !st.ab_traps,
            },
            13 => st.p_invert = !st.p_invert,
            17 => st.r_panel_on = !st.r_panel_on,
            21 => {
                if st.eq_is_peak && (st.eq_gain_db + 8.0).abs() < 0.25 {
                    st.eq_gain_db = 0.0;
                } else {
                    st.eq_is_peak = true;
                    st.eq_gain_db = -8.0;
                }
            }
            n if n >= 34 => controls_practical::apply_toggle_practical(n, st, id),
            n if n >= 30 => controls_intuition::apply_toggle_intuition(n, st),
            n if n >= 22 => controls_extra::apply_toggle_extra(n, st, id),
            _ => {}
        }
    }

    fn handle_drag(&mut self, id: i32, nx: f32, ny: f32) {
        let (px, py) = (nx as f64 * STAGE_W, ny as f64 * STAGE_H);
        let st = &mut self.st;
        match self.lab {
            0 => {
                st.g_dragging = true;
                st.g_x = ((px - GHOST_WALL_X) / GHOST_PX_PER_M).clamp(GHOST_MIN_M, GHOST_MAX_M);
                st.g_y = ((py - GHOST_WALL_Y) / GHOST_PX_PER_M).clamp(GHOST_MIN_M, GHOST_MAX_M);
                st.g_tx = st.g_x;
                st.g_ty = st.g_y;
            }
            1 => st.m_seat_u = ((px - 64.0) / (STAGE_W - 128.0)).clamp(0.06, 0.94),
            2 => {
                st.s_seat_u = ((px - 110.0) / (STAGE_W - 220.0)).clamp(0.08, 0.92);
                st.s_seat_v = ((py - 44.0) / (STAGE_H - 88.0)).clamp(0.18, 0.82);
            }
            3 => st.bw_dist_m = ((BACK_WALL_X - px) / BACK_PX_PER_M).clamp(BACK_MIN_M, BACK_MAX_M),
            5 => st.pw_gap_m = ((px - PORT_WALL_X - 44.0) / PORT_PX_PER_M).clamp(0.02, 1.10),
            6 => {
                st.cl_x_m = ((px - CL_WALL_X) / CL_PX_PER_M).clamp(0.18, 2.20);
                st.cl_y_m = ((py - CL_WALL_Y) / CL_PX_PER_M).clamp(0.18, 1.35);
            }
            7 => {
                let u = ((px - 110.0) / (STAGE_W - 220.0)).clamp(0.08, 0.92);
                let v = ((py - 48.0) / (STAGE_H - 96.0)).clamp(0.08, 0.92);
                if (id == 0) != st.scw_swapped {
                    st.scw_a_u = u;
                    st.scw_a_v = v;
                } else {
                    st.scw_b_u = u;
                    st.scw_b_v = v;
                }
            }
            8 => st.fb_spk_h_m = ((FB_FLOOR_Y - py) / FB_PX_PER_M).clamp(0.30, 1.35),
            10 => st.vl_ear_h_m = ((VL_FLOOR_Y - py) / VL_PX_PER_M).clamp(0.45, 1.45),
            14 => {
                st.st_seat_x = px.clamp(120.0, STAGE_W - 120.0);
                st.st_seat_y = py.clamp(210.0, STAGE_H - 54.0);
            }
            15 => st.eqt_seat_y = py.clamp(EQT_SEAT_Y_MIN, EQT_SEAT_Y_MAX),
            17 => {
                if id == 0 {
                    st.r_spk_x = px.clamp(170.0, 480.0);
                } else {
                    st.r_seat_x = px.clamp(210.0, STAGE_W - 100.0);
                }
            }
            19 => {
                let (lo, hi) = if st.d_obstacle == 1 { (0.29, 0.71) } else { (0.24, 0.76) };
                st.d_obs_nx = (nx as f64).clamp(0.28, 0.72);
                st.d_obs_ny = (ny as f64).clamp(lo, hi);
            }
            n if n >= 34 => controls_practical::handle_drag_practical(n, st, nx),
            n if n >= 30 => controls_intuition::handle_drag_intuition(n, st, nx),
            n if n >= 22 => controls_extra::handle_drag_extra(n, st, id, nx, ny),
            _ => {}
        }
    }
}

pub fn setup(ui: &AppWindow) -> LearningHandle {
    let dark = match ui.get_theme_mode() {
        1 => false,
        2 => true,
        _ => ui.get_is_dark(),
    };
    let ctrl = Rc::new(RefCell::new(LearningCtrl {
        ui: ui.as_weak(),
        lab: 0,
        return_mode: None,
        playing: true,
        dark,
        st: LabState::default(),
        timer: Rc::new(Timer::default()),
        handles_model: Rc::new(VecModel::default()),
        sliders_model: Rc::new(VecModel::default()),
    }));
    ACTIVE.with(|slot| *slot.borrow_mut() = Some(Rc::downgrade(&ctrl)));
    {
        let c = ctrl.borrow();
        controls_meta::push_lab_list(ui, &c.pal());
        controls_meta::push_static_meta(ui, c.lab, c.playing, &c.pal());
        ui.global::<Learning>().set_can_seed_from_room(room_seed::supports_room_seed(c.lab));
        c.push_controls(ui);
        c.push_handles_fresh(ui);
        c.render_frame(ui);
    }
    wire_callbacks(ui, &ctrl);
    deep_link::wire(ui, &ctrl);
    LearningHandle { _ctrl: ctrl }
}

fn wire_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<LearningCtrl>>) {
    let g = ui.global::<Learning>();
    let c = ctrl.clone();
    g.on_select_lab(move |id| {
        let mut m = c.borrow_mut();
        let next = (id.max(0) as usize).min(LAB_COUNT - 1);
        if next != m.lab {
            m.st.g_dragging = false;
            m.lab = next;
            if let Some(ui) = m.ui.upgrade() {
                controls_meta::push_static_meta(&ui, m.lab, m.playing, &m.pal());
                let g = ui.global::<Learning>();
                g.set_can_seed_from_room(room_seed::supports_room_seed(m.lab));
                g.set_room_seed_note("".into());
                m.push_controls(&ui);
                m.push_handles_fresh(&ui);
                m.render_frame(&ui);
            }
        }
    });
    let c = ctrl.clone();
    g.on_toggle_play(move || {
        let mut m = c.borrow_mut();
        m.playing = !m.playing;
        if let Some(ui) = m.ui.upgrade() {
            ui.global::<Learning>().set_playing(m.playing);
            m.sync_timer(ui.get_app_mode() == 4);
        }
    });
    let c = ctrl.clone();
    g.on_reset_lab(move || {
        let mut m = c.borrow_mut();
        state::reset_lab_state(m.lab, &mut m.st);
        if let Some(ui) = m.ui.upgrade() {
            m.push_controls(&ui);
            m.push_handles_fresh(&ui);
            m.render_frame(&ui);
            m.sync_timer(ui.get_app_mode() == 4);
        }
    });
    let c = ctrl.clone();
    g.on_handle_dragged(move |id, nx, ny| {
        let mut m = c.borrow_mut();
        m.handle_drag(id, nx, ny);
        m.sync_handles_in_place();
        m.sync_sliders_in_place();
        if let Some(ui) = m.ui.upgrade() {
            m.render_frame(&ui);
        }
    });
    let c = ctrl.clone();
    g.on_handle_released(move |_| {
        let mut m = c.borrow_mut();
        m.st.g_dragging = false;
        if let Some(ui) = m.ui.upgrade() {
            m.push_controls(&ui);
        }
    });
    let c = ctrl.clone();
    g.on_preset_clicked(move |idx| {
        let mut m = c.borrow_mut();
        m.apply_preset(idx.max(0) as usize);
        if let Some(ui) = m.ui.upgrade() {
            m.push_controls(&ui);
            m.push_handles_fresh(&ui);
            m.render_frame(&ui);
            m.sync_timer(ui.get_app_mode() == 4);
        }
    });
    let c = ctrl.clone();
    g.on_slider_changed(move |id, val| {
        let mut m = c.borrow_mut();
        m.apply_slider(id, val as f64);
        m.sync_sliders_in_place();
        m.sync_handles_in_place();
        if let Some(ui) = m.ui.upgrade() {
            m.render_frame(&ui);
        }
    });
    let c = ctrl.clone();
    g.on_toggle_clicked(move |id| {
        let mut m = c.borrow_mut();
        m.apply_toggle(id);
        if let Some(ui) = m.ui.upgrade() {
            m.push_controls(&ui);
            m.push_handles_fresh(&ui);
            m.render_frame(&ui);
            m.sync_timer(ui.get_app_mode() == 4);
        }
    });
    let c = ctrl.clone();
    g.on_chart_scrubbed(move |u| {
        let mut m = c.borrow_mut();
        if m.lab == 0 {
            m.st.g_auto_track = false;
            m.st.g_probe_hz = 40.0 * (300.0_f64 / 40.0).powf((u as f64).clamp(0.0, 1.0));
            if let Some(ui) = m.ui.upgrade() {
                m.render_frame(&ui);
            }
        }
    });
    let c = ctrl.clone();
    g.on_seed_from_room(move || {
        let mut m = c.borrow_mut();
        let layout = crate::planner_view::current_layout();
        if let Some(note) = room_seed::seed_lab_from_layout(m.lab, &mut m.st, &layout) {
            if let Some(ui) = m.ui.upgrade() {
                ui.global::<Learning>().set_room_seed_note(note.into());
                m.push_controls(&ui);
                m.push_handles_fresh(&ui);
                m.render_frame(&ui);
            }
        }
    });
    let c = ctrl.clone();
    g.on_chart_track_clicked(move || {
        let mut m = c.borrow_mut();
        m.st.g_auto_track = true;
        if let Some(ui) = m.ui.upgrade() {
            m.render_frame(&ui);
        }
    });
}

pub fn on_app_mode_changed(ui: &AppWindow, active: bool, prev_mode: Option<i32>) {
    ACTIVE.with(|slot| {
        if let Some(rc) = slot.borrow().as_ref().and_then(|w| w.upgrade()) {
            let mut m = rc.borrow_mut();
            m.st.g_dragging = false;
            if active {
                deep_link::on_enter_soundlab(&mut m, ui, prev_mode);
                controls_meta::push_static_meta(ui, m.lab, m.playing, &m.pal());
                let g = ui.global::<Learning>();
                g.set_can_seed_from_room(room_seed::supports_room_seed(m.lab));
                g.set_room_seed_note("".into());
                m.push_controls(ui);
                m.push_handles_fresh(ui);
                m.render_frame(ui);
                deep_link::request_scroll(ui, m.lab);
            } else {
                deep_link::on_leave_soundlab(&mut m, ui);
            }
            m.sync_timer(active);
        }
    });
}

pub fn refresh_theme(ui: &AppWindow, dark: bool) {
    ACTIVE.with(|slot| {
        if let Some(rc) = slot.borrow().as_ref().and_then(|w| w.upgrade()) {
            let mut m = rc.borrow_mut();
            m.dark = dark;
            let p = m.pal();
            controls_meta::push_lab_list(ui, &p);
            controls_meta::push_static_meta(ui, m.lab, m.playing, &p);
            m.push_controls(ui);
            if ui.get_app_mode() == 4 {
                m.render_frame(ui);
            }
        }
    });
}
