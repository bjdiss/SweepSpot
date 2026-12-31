//! Shared state struct and frame output contract for all 40 Sound lab modules.

use slint::{Color, Image};

use super::catalog::STAGE_W;
use crate::{LearningLayer, LearningNode, LearningPill};

pub(crate) struct FrameOut {
    pub verdict_text: String,
    pub verdict_color: Color,
    pub stage_badge: String,
    pub stage_top_label: String,
    pub stage_left_label: String,
    pub stage_corner_note: String,
    pub stage_field: Option<Image>,
    pub stage_layers: Vec<LearningLayer>,
    pub stage_nodes: Vec<LearningNode>,
    pub stage_pills: Vec<LearningPill>,
    pub sum_layers: Vec<LearningLayer>,
    pub sum_badge: String,
    pub sum_badge_color: Color,
    pub sum_readout: String,
    pub sum_readout_color: Color,
    pub chart_title: String,
    pub chart_badge: String,
    pub chart_badge_color: Color,
    pub chart_layers: Vec<LearningLayer>,
    pub chart_track_shown: bool,
    pub footer_readout: String,
}

#[derive(Clone)]
pub(crate) struct LabState {
    pub phase: f64,
    // 0 Ghost Speakers
    pub g_x: f64,
    pub g_y: f64,
    pub g_z: f64,
    pub g_tx: f64,
    pub g_ty: f64,
    pub g_tz: f64,
    pub g_eq_on: bool,
    pub g_eq_blend: f64,
    pub g_auto_track: bool,
    pub g_probe_hz: f64,
    pub g_dragging: bool,
    // 1 Standing Waves
    pub m_order: i32,
    pub m_length_m: f64,
    pub m_seat_u: f64,
    // 2 Two Subs vs. One
    pub s_count: i32,
    pub s_mode: i32,
    pub s_seat_u: f64,
    pub s_seat_v: f64,
    // 3 Back-Wall Sofa Trap
    pub bw_dist_m: f64,
    // 4 Room Ratios
    pub rr_w_m: f64,
    pub rr_l_m: f64,
    pub rr_h_m: f64,
    // 5 Port & Wall Gap
    pub pw_gap_m: f64,
    pub pw_rear_port: bool,
    // 6 Corner Loading
    pub cl_x_m: f64,
    pub cl_y_m: f64,
    pub cl_on_floor: bool,
    // 7 Subwoofer Crawl
    pub scw_a_u: f64,
    pub scw_a_v: f64,
    pub scw_b_u: f64,
    pub scw_b_v: f64,
    pub scw_swapped: bool,
    // 8 Floor Bounce
    pub fb_spk_h_m: f64,
    pub fb_dist_m: f64,
    pub fb_rug_on: bool,
    // 9 Schroeder Split
    pub sc_room: i32,
    pub sc_freq_hz: f64,
    // 10 Tweeter Ear-Level
    pub vl_ear_h_m: f64,
    // 11 Why Rugs Miss Bass
    pub ab_rug: bool,
    pub ab_sofa: bool,
    pub ab_traps: bool,
    // 12 Cone Excursion
    pub ex_freq_hz: f64,
    // 13 Sub Phase & Crossover
    pub p_xover_hz: f64,
    pub p_delay_ms: f64,
    pub p_invert: bool,
    // 14 Stereo Arrival Race
    pub st_seat_x: f64,
    pub st_seat_y: f64,
    // 15 60° Sweet Spot
    pub eqt_seat_y: f64,
    // 16 Toe-In & Beaming
    pub ti_deg: f64,
    // 17 Early Reflections
    pub r_spk_x: f64,
    pub r_seat_x: f64,
    pub r_panel_on: bool,
    // 18 First vs. Late (C50)
    pub clr_delay_ms: f64,
    // 19 Bass vs. Objects
    pub d_freq_hz: f64,
    pub d_obstacle: i32,
    pub d_obs_nx: f64,
    pub d_obs_ny: f64,
    // 20 One Seat vs. Whole Couch
    pub ce_mode: i32,
    // 21 Cut vs. Boost EQ
    pub eq_is_peak: bool,
    pub eq_gain_db: f64,
    // 22 Panel Air Gap
    pub ag_gap_cm: f64,
    pub ag_thick_cm: f64,
    pub ag_freq_hz: f64,
    // 23 Desk & Console Bounce
    pub dk_riser_m: f64,
    pub dk_mat_on: bool,
    pub dk_depth_idx: i32,
    // 24 Lifting a Sub & Ceiling Modes
    pub ls_lift_m: f64,
    pub ls_ceil_m: f64,
    pub ls_mode: i32,
    // 25 Doors, Glass & Drapes
    pub op_kind: i32, // 0 closed door, 1 open door, 2 single glass, 3 double glass
    pub op_drapes: bool,
    // 26 Sub Delay vs. Distance
    pub sd_dist_m: f64, // sub distance minus main distance (>0 = sub farther)
    pub sd_lag_ms: f64, // electronic/filter group delay on sub
    pub sd_matched: bool,
    // 27 Asymmetric Side Walls
    pub as_wall_r_x: f64,
    pub as_spk_l_x: f64,
    pub as_open_right: bool,
    pub as_mirror: bool,
    // 28 House Curve & Listening Volume
    pub hc_spl_db: f64,
    pub hc_tilt_on: bool,
    // 29 Crossover Slope Matching
    pub xo_slope: i32, // 0 no HPF, 1 LR12, 2 LR24
    pub xo_freq_hz: f64,
    pub xo_invert: bool,
    // 30 Decibel & Power Trap
    pub db_watts: f64,
    pub db_spk_mode: i32, // 0 single, 1 two uncorrelated (+3), 2 two coherent (+6)
    // 31 Critical Distance
    pub cd_dist_m: f64,
    pub cd_rt60_s: f64,
    pub cd_quiet: bool,
    // 32 1% Gap Sound Leak
    pub gl_material: i32, // 0 foam (3 dB), 1 hollow door (30 dB), 2 solid door (45 dB)
    pub gl_gap_pct: f64,
    // 33 Two Speakers in Mono
    pub mc_mode: i32, // 0 single center, 1 dual close (0.5 m), 2 stereo (1.8 m)
    pub mc_head_cm: f64,
    // 34 Baffle Step
    pub bs_width_cm: f64,
    pub bs_on_wall: bool,
    pub bs_internal_eq: bool,
    // 35 Absorption vs. Diffusion
    pub df_mode: i32, // 0 bare wall, 1 absorber, 2 QRD diffuser
    pub df_depth_cm: f64,
    // 36 Sensitivity & Headroom
    pub sn_sens_db: f64,
    pub sn_watts: f64,
    pub sn_dist_m: f64,
    pub sn_cinema_peaks: bool,
    // 37 Cabin / Room Gain
    pub cg_length_m: f64,
    pub cg_sealed: bool,
    // 38 Smoothing & Raw Sweeps
    pub sm_mode: i32, // 0 raw, 1 1/12 oct, 2 1/3 oct, 3 psychoacoustic
    pub sm_chase_eq: bool,
    // 39 Pink vs. White Noise
    pub ns_kind: i32, // 0 white, 1 pink, 2 brown
    pub ns_log_view: bool,
}

impl Default for LabState {
    fn default() -> Self {
        Self {
            phase: 0.0,
            g_x: 1.0,
            g_y: 1.0,
            g_z: 1.0,
            g_tx: 1.0,
            g_ty: 1.0,
            g_tz: 1.0,
            g_eq_on: false,
            g_eq_blend: 0.0,
            g_auto_track: true,
            g_probe_hz: 100.0,
            g_dragging: false,
            m_order: 1,
            m_length_m: 4.8,
            m_seat_u: 0.50,
            s_count: 1,
            s_mode: 1,
            s_seat_u: 0.50,
            s_seat_v: 0.50,
            bw_dist_m: 0.15,
            rr_w_m: 4.0,
            rr_l_m: 4.0,
            rr_h_m: 2.0,
            pw_gap_m: 0.05,
            pw_rear_port: true,
            cl_x_m: 1.25,
            cl_y_m: 0.85,
            cl_on_floor: true,
            scw_a_u: 0.14,
            scw_a_v: 0.16,
            scw_b_u: 0.52,
            scw_b_v: 0.72,
            scw_swapped: false,
            fb_spk_h_m: 0.72,
            fb_dist_m: 2.7,
            fb_rug_on: false,
            sc_room: 0,
            sc_freq_hz: 80.0,
            vl_ear_h_m: 0.95,
            ab_rug: false,
            ab_sofa: false,
            ab_traps: false,
            ex_freq_hz: 55.0,
            p_xover_hz: 80.0,
            p_delay_ms: 6.2,
            p_invert: false,
            st_seat_x: STAGE_W * 0.5 + 22.0,
            st_seat_y: 336.0,
            eqt_seat_y: 213.9,
            ti_deg: 0.0,
            r_spk_x: 215.0,
            r_seat_x: 420.0,
            r_panel_on: false,
            clr_delay_ms: 14.0,
            d_freq_hz: 120.0,
            d_obstacle: 0,
            d_obs_nx: 0.46,
            d_obs_ny: 0.50,
            ce_mode: 0,
            eq_is_peak: true,
            eq_gain_db: 0.0,
            ag_gap_cm: 5.0,
            ag_thick_cm: 5.0,
            ag_freq_hz: 250.0,
            dk_riser_m: 0.0,
            dk_mat_on: false,
            dk_depth_idx: 0,
            ls_lift_m: 0.0,
            ls_ceil_m: 2.4,
            ls_mode: 1,
            op_kind: 1,
            op_drapes: false,
            sd_dist_m: -0.9,
            sd_lag_ms: 6.5,
            sd_matched: false,
            as_wall_r_x: 650.0,
            as_spk_l_x: 200.0,
            as_open_right: false,
            as_mirror: false,
            hc_spl_db: 65.0,
            hc_tilt_on: false,
            xo_slope: 2,
            xo_freq_hz: 80.0,
            xo_invert: false,
            db_watts: 100.0,
            db_spk_mode: 0,
            cd_dist_m: 2.4,
            cd_rt60_s: 0.45,
            cd_quiet: false,
            gl_material: 2,
            gl_gap_pct: 1.0,
            mc_mode: 1,
            mc_head_cm: 12.0,
            bs_width_cm: 22.0,
            bs_on_wall: false,
            bs_internal_eq: true,
            df_mode: 2,
            df_depth_cm: 12.0,
            sn_sens_db: 86.0,
            sn_watts: 80.0,
            sn_dist_m: 2.8,
            sn_cinema_peaks: false,
            cg_length_m: 5.2,
            cg_sealed: true,
            sm_mode: 0,
            sm_chase_eq: false,
            ns_kind: 1,
            ns_log_view: true,
        }
    }
}

/// Restore only the state fields belonging to `lab`, preserving `phase` and all other labs.
pub(super) fn reset_lab_state(lab: usize, st: &mut LabState) {
    let d = LabState::default();
    match lab {
        0 => {
            (st.g_x, st.g_y, st.g_z) = (d.g_x, d.g_y, d.g_z);
            (st.g_tx, st.g_ty, st.g_tz) = (d.g_tx, d.g_ty, d.g_tz);
            (st.g_eq_on, st.g_eq_blend) = (d.g_eq_on, d.g_eq_blend);
            (st.g_auto_track, st.g_probe_hz, st.g_dragging) = (d.g_auto_track, d.g_probe_hz, d.g_dragging);
        }
        1 => (st.m_order, st.m_length_m, st.m_seat_u) = (d.m_order, d.m_length_m, d.m_seat_u),
        2 => (st.s_count, st.s_mode, st.s_seat_u, st.s_seat_v) = (d.s_count, d.s_mode, d.s_seat_u, d.s_seat_v),
        3 => st.bw_dist_m = d.bw_dist_m,
        4 => (st.rr_w_m, st.rr_l_m, st.rr_h_m) = (d.rr_w_m, d.rr_l_m, d.rr_h_m),
        5 => (st.pw_gap_m, st.pw_rear_port) = (d.pw_gap_m, d.pw_rear_port),
        6 => (st.cl_x_m, st.cl_y_m, st.cl_on_floor) = (d.cl_x_m, d.cl_y_m, d.cl_on_floor),
        7 => {
            (st.scw_a_u, st.scw_a_v, st.scw_b_u, st.scw_b_v, st.scw_swapped) =
                (d.scw_a_u, d.scw_a_v, d.scw_b_u, d.scw_b_v, d.scw_swapped)
        }
        8 => (st.fb_spk_h_m, st.fb_dist_m, st.fb_rug_on) = (d.fb_spk_h_m, d.fb_dist_m, d.fb_rug_on),
        9 => (st.sc_room, st.sc_freq_hz) = (d.sc_room, d.sc_freq_hz),
        10 => st.vl_ear_h_m = d.vl_ear_h_m,
        11 => (st.ab_rug, st.ab_sofa, st.ab_traps) = (d.ab_rug, d.ab_sofa, d.ab_traps),
        12 => st.ex_freq_hz = d.ex_freq_hz,
        13 => (st.p_xover_hz, st.p_delay_ms, st.p_invert) = (d.p_xover_hz, d.p_delay_ms, d.p_invert),
        14 => (st.st_seat_x, st.st_seat_y) = (d.st_seat_x, d.st_seat_y),
        15 => st.eqt_seat_y = d.eqt_seat_y,
        16 => st.ti_deg = d.ti_deg,
        17 => (st.r_spk_x, st.r_seat_x, st.r_panel_on) = (d.r_spk_x, d.r_seat_x, d.r_panel_on),
        18 => st.clr_delay_ms = d.clr_delay_ms,
        19 => {
            (st.d_freq_hz, st.d_obstacle, st.d_obs_nx, st.d_obs_ny) =
                (d.d_freq_hz, d.d_obstacle, d.d_obs_nx, d.d_obs_ny)
        }
        20 => st.ce_mode = d.ce_mode,
        21 => (st.eq_is_peak, st.eq_gain_db) = (d.eq_is_peak, d.eq_gain_db),
        22 => (st.ag_gap_cm, st.ag_thick_cm, st.ag_freq_hz) = (d.ag_gap_cm, d.ag_thick_cm, d.ag_freq_hz),
        23 => (st.dk_riser_m, st.dk_mat_on, st.dk_depth_idx) = (d.dk_riser_m, d.dk_mat_on, d.dk_depth_idx),
        24 => (st.ls_lift_m, st.ls_ceil_m, st.ls_mode) = (d.ls_lift_m, d.ls_ceil_m, d.ls_mode),
        25 => (st.op_kind, st.op_drapes) = (d.op_kind, d.op_drapes),
        26 => (st.sd_dist_m, st.sd_lag_ms, st.sd_matched) = (d.sd_dist_m, d.sd_lag_ms, d.sd_matched),
        27 => {
            (st.as_wall_r_x, st.as_spk_l_x, st.as_open_right, st.as_mirror) =
                (d.as_wall_r_x, d.as_spk_l_x, d.as_open_right, d.as_mirror)
        }
        28 => (st.hc_spl_db, st.hc_tilt_on) = (d.hc_spl_db, d.hc_tilt_on),
        29 => (st.xo_slope, st.xo_freq_hz, st.xo_invert) = (d.xo_slope, d.xo_freq_hz, d.xo_invert),
        30 => (st.db_watts, st.db_spk_mode) = (d.db_watts, d.db_spk_mode),
        31 => (st.cd_dist_m, st.cd_rt60_s, st.cd_quiet) = (d.cd_dist_m, d.cd_rt60_s, d.cd_quiet),
        32 => (st.gl_material, st.gl_gap_pct) = (d.gl_material, d.gl_gap_pct),
        33 => (st.mc_mode, st.mc_head_cm) = (d.mc_mode, d.mc_head_cm),
        34 => (st.bs_width_cm, st.bs_on_wall, st.bs_internal_eq) = (d.bs_width_cm, d.bs_on_wall, d.bs_internal_eq),
        35 => (st.df_mode, st.df_depth_cm) = (d.df_mode, d.df_depth_cm),
        36 => {
            (st.sn_sens_db, st.sn_watts, st.sn_dist_m, st.sn_cinema_peaks) =
                (d.sn_sens_db, d.sn_watts, d.sn_dist_m, d.sn_cinema_peaks)
        }
        37 => (st.cg_length_m, st.cg_sealed) = (d.cg_length_m, d.cg_sealed),
        38 => (st.sm_mode, st.sm_chase_eq) = (d.sm_mode, d.sm_chase_eq),
        39 => (st.ns_kind, st.ns_log_view) = (d.ns_kind, d.ns_log_view),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_lab_state_preserves_other_labs_and_phase() {
        let mut st =
            LabState { phase: 1.25, bw_dist_m: 0.99, df_mode: 0, df_depth_cm: 19.0, ns_kind: 2, ..LabState::default() };
        reset_lab_state(35, &mut st);
        let d = LabState::default();
        assert_eq!(st.df_mode, d.df_mode);
        assert_eq!(st.df_depth_cm, d.df_depth_cm);
        assert_eq!(st.bw_dist_m, 0.99);
        assert_eq!(st.ns_kind, 2);
        assert_eq!(st.phase, 1.25);
    }
}
