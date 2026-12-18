//! Frequency grids, listening area sampling, modal RoomKernel, and bass roughness scoring.

use super::*;
use crate::channels::Role;
use crate::panel_type::PanelType;
use crate::preference::TargetCurve;
use crate::room::{Ceiling, ModalModel, Point3, RoomDims};
use crate::score::{bass_target_roughness, ramp, EqPlan};
use rustfft::num_complex::Complex64;
use std::f64::consts::{PI, SQRT_2};
use std::ops::Range;

pub(super) fn safe_room(room: RoomDims) -> RoomDims {
    let clamp = |v: f64, fallback: f64| if v.is_finite() { v.clamp(0.5, 40.0) } else { fallback };
    let width = clamp(room.width, 4.5);
    let length = clamp(room.length, 6.0);
    let base = match room.ceiling {
        Ceiling::Flat => RoomDims::new(width, length, clamp(room.height, 2.6)),
        Ceiling::Slanted { high_wall, high_height } => {
            RoomDims::slanted(width, length, clamp(room.height, 2.0), clamp(high_height, 3.0), high_wall).normalized()
        }
        Ceiling::Gable { ridge, peak_height } => {
            RoomDims::gable(width, length, clamp(room.height, 2.0), clamp(peak_height, 3.2), ridge).normalized()
        }
        Ceiling::DoubleGable { flat_height, slope_run } => {
            let max_run = (0.5 * width.min(length)).max(0.1);
            let run = if slope_run.is_finite() && slope_run > 0.0 {
                slope_run.clamp(0.1_f64.min(max_run), max_run)
            } else {
                (0.25 * width.min(length)).clamp(0.1_f64.min(max_run), max_run)
            };
            RoomDims::double_gable(width, length, clamp(room.height, 1.5), clamp(flat_height, 2.8), run).normalized()
        }
    };
    base.with_shape_from(room).normalized()
}

pub(super) fn safe_rt60(rt60: f64) -> f64 {
    if rt60.is_finite() {
        rt60.clamp(0.05, 5.0)
    } else {
        0.4
    }
}

pub(super) fn safe_xover(hz: f64) -> f64 {
    if hz.is_finite() {
        hz.clamp(20.0, 250.0)
    } else {
        80.0
    }
}

/// Whether a speaker with this role is one of the front ones: not a subwoofer, a surround or a
/// rear speaker.
pub(crate) fn is_front_main(role: Role) -> bool {
    !role.is_sub() && !matches!(role, Role::SurroundLeft | Role::SurroundRight | Role::RearLeft | Role::RearRight)
}

pub(super) fn is_right_side(role: Role) -> bool {
    matches!(role, Role::Right | Role::SurroundRight | Role::RearRight)
}

/// 2nd-order Butterworth high-pass at `fc`, Hz.
#[inline]
pub(super) fn bw2_hp(f: f64, fc: f64) -> Complex64 {
    let s = Complex64::new(0.0, f / fc);
    (s * s) / (s * s + s * SQRT_2 + 1.0)
}

/// 2nd-order Butterworth high-pass at 45 Hz for bookshelf mains when no sub is present.
pub(super) fn bookshelf_hp(f: f64) -> Complex64 {
    bw2_hp(f, BOOKSHELF_HP_HZ)
}

/// 2nd-order Butterworth high-pass at 22 Hz for subwoofers (matches `sim.rs`, prevents unphysical
/// airtight `(0,0,0)` compliance boost down to 20 Hz).
pub(super) fn sub_hp(f: f64) -> Complex64 {
    bw2_hp(f, SUB_HP_HZ)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BassRole {
    Main,
    Sub,
    None,
}

/// Which speakers contribute to coherent bass summation in the planner, matching
/// [`crate::assess::bass_members`]: the front `Left` + `Right` pair (when both exist), otherwise
/// the single primary main speaker (`Center`, `Other`, `Left`, or `Right`, falling back to any
/// non-sub), plus every subwoofer.
///
/// Center, surround, and rear speakers in a 5.1/7.1 layout are excluded from coherent mono bass
/// summation so they do not create artificial un-delayed comb filtering against the front pair or
/// skew subwoofer time-of-flight alignment.
pub(super) fn bass_roles(speakers: &[PlannedSpeaker]) -> (Vec<BassRole>, usize, usize) {
    let mut roles = vec![BassRole::None; speakers.len()];
    let mut n_mains = 0usize;
    let mut n_subs = 0usize;
    for (i, sp) in speakers.iter().enumerate() {
        if sp.is_active_sub() {
            roles[i] = BassRole::Sub;
            n_subs += 1;
        }
    }
    if let Some((li, ri)) = find_lr(speakers) {
        roles[li] = BassRole::Main;
        roles[ri] = BassRole::Main;
        n_mains = 2;
    } else if let Some(i) = speakers
        .iter()
        .position(|s| !s.role.is_sub() && matches!(s.role, Role::Center | Role::Other | Role::Left | Role::Right))
        .or_else(|| speakers.iter().position(|s| !s.role.is_sub()))
    {
        roles[i] = BassRole::Main;
        n_mains = 1;
    }
    (roles, n_mains, n_subs)
}

#[cfg(test)]
pub(super) fn source_factors_at(
    f: f64,
    n_mains: usize,
    n_subs: usize,
    crossover_hz: f64,
    align_dt: f64,
) -> (Complex64, Complex64) {
    planner_sub::source_factors_for_mode(f, n_mains, n_subs, crossover_hz, CrossoverFilterMode::Lr24Both, align_dt)
}
pub(super) struct BassGrid {
    pub(super) fine: [f64; FINE_POINTS],
    pub(super) out: [f64; OUT_POINTS],
    pub(super) score_range: Range<usize>,
    pub(super) bookshelf_score_range: Range<usize>,
    pub(super) norm_range: Range<usize>,
}

impl BassGrid {
    pub(super) fn new() -> Self {
        let ratio = (CURVE_HI_HZ / CURVE_LO_HZ).powf(1.0 / (OUT_POINTS - 1) as f64);
        let mut fine = [0.0; FINE_POINTS];
        for (k, f) in fine.iter_mut().enumerate() {
            *f = CURVE_LO_HZ * ratio.powi(k as i32 - SMOOTH_PAD as i32);
        }
        let mut out = [0.0; OUT_POINTS];
        out.copy_from_slice(&fine[SMOOTH_PAD..SMOOTH_PAD + OUT_POINTS]);
        out[0] = CURVE_LO_HZ;
        out[OUT_POINTS - 1] = CURVE_HI_HZ;

        let range_for = |lo: f64, hi: f64| -> Range<usize> {
            let start = out.iter().position(|&f| f >= lo).unwrap_or(0);
            let end = out.iter().rposition(|&f| f <= hi).map_or(OUT_POINTS, |i| i + 1);
            start..end.max(start)
        };

        Self {
            fine,
            out,
            score_range: range_for(SCORE_LO_HZ, SCORE_HI_HZ),
            bookshelf_score_range: range_for(BOOKSHELF_SCORE_LO_HZ, SCORE_HI_HZ),
            norm_range: range_for(NORM_LO_HZ, NORM_HI_HZ),
        }
    }

    /// Preference target curve (`TargetCurve::harman(bass_shelf_db)`) on `self.out`, shifted so
    /// its mean over `norm_range` (40–160 Hz) is 0 dB.
    pub(super) fn target_curve(&self, bass_shelf_db: f64) -> [f64; OUT_POINTS] {
        let shelf = if bass_shelf_db.is_finite() { bass_shelf_db.clamp(0.0, 10.0) } else { DEFAULT_BASS_SHELF_DB };
        let t = TargetCurve::harman(shelf);
        let mut vals = [0.0; OUT_POINTS];
        for (dst, &f) in vals.iter_mut().zip(&self.out) {
            *dst = t.db_at(f);
        }
        let nr = self.norm_range.clone();
        if !nr.is_empty() {
            let mean = vals[nr.clone()].iter().sum::<f64>() / (nr.end - nr.start) as f64;
            for v in &mut vals {
                *v -= mean;
            }
        }
        vals
    }
}

/// 1/6-octave power smoothing of `fine_power` (uniform ~1/24-octave spacing) onto `OUT_POINTS`.
#[inline]
pub(super) fn smooth_sixth_oct(fine_power: &[f64; FINE_POINTS]) -> [f64; OUT_POINTS] {
    let mut out = [0.0; OUT_POINTS];
    for i in 0..OUT_POINTS {
        let p = 0.2 * (fine_power[i] + fine_power[i + 1] + fine_power[i + 2] + fine_power[i + 3] + fine_power[i + 4]);
        out[i] = 10.0 * p.max(1e-30).log10();
    }
    out
}

/// Distance between neighbouring seats on a sofa (seat centre to seat centre), m.
pub const SEAT_PITCH_M: f64 = 0.55;

/// Offsets of the listening-area points from the main seat for a listener facing direction
/// `axis`: the seat, then the seats either side of it on the sofa, then the next ones out.
#[inline]
pub(super) fn area_offsets(axis: Dir) -> [Dir; 5] {
    let lv = left_of(axis);
    let p = SEAT_PITCH_M;
    [
        (0.0, 0.0),
        (p * lv.0, p * lv.1),
        (-p * lv.0, -p * lv.1),
        (2.0 * p * lv.0, 2.0 * p * lv.1),
        (-2.0 * p * lv.0, -2.0 * p * lv.1),
    ]
}

/// Every coordinate an [`area_offsets`] entry can take, in the order [`area_off_index`] uses:
/// the first [`area_offs_needed`]`(3)` cover a three-seat sofa.
pub(super) const AREA_OFFS: [f64; 9] = [
    0.0,
    -SEAT_PITCH_M,
    SEAT_PITCH_M,
    -SEAT_PITCH_M * R2,
    SEAT_PITCH_M * R2,
    -2.0 * SEAT_PITCH_M,
    2.0 * SEAT_PITCH_M,
    -2.0 * SEAT_PITCH_M * R2,
    2.0 * SEAT_PITCH_M * R2,
];

/// How many [`AREA_OFFS`] entries `n_area` listening points use.
#[inline]
pub(super) fn area_offs_needed(n_area: usize) -> usize {
    match n_area {
        0 | 1 => 1,
        2 | 3 => 5,
        _ => AREA_OFFS.len(),
    }
}

#[inline]
pub(super) fn area_off_index(c: f64) -> usize {
    let mut best = 0;
    for (i, &v) in AREA_OFFS.iter().enumerate() {
        if (c - v).abs() < (c - AREA_OFFS[best]).abs() {
            best = i;
        }
    }
    best
}

#[inline]
pub(super) fn area_count(area: u8) -> usize {
    match area {
        0 => 1,
        1 => 3,
        _ => 5,
    }
}

/// Listening-area receiver points (1, 3 or 5), clamped inside the room. The row of seats turns
/// with the listener (`axis` is the facing snapped to 45°, see [`snap8`]).
pub(super) fn listening_points(room: RoomDims, seat: Point3, area: u8, axis: Dir) -> ([Point3; 5], usize) {
    let s = room.clamp(seat, 0.05);
    let mut pts = [s; 5];
    let n = area_count(area);
    for (pt, off) in pts.iter_mut().zip(area_offsets(axis)).take(n).skip(1) {
        *pt = room.clamp(Point3::new(s.x + off.0, s.y + off.1, s.z), 0.05);
    }
    (pts, n)
}

/// [`listening_points`] for `layout` as it stands.
pub(super) fn manual_sub_tune_for(sp: &PlannedSpeaker, use_delay: bool) -> SubTune {
    if !sp.role.is_sub() {
        return SubTune::default();
    }
    let t = sp.sub_tune.clamped();
    SubTune {
        delay_ms: if use_delay { t.delay_ms } else { 0.0 },
        invert: false,
        phase_deg: t.effective_phase_deg(),
        gain_db: t.gain_db,
    }
    .clamped()
}

pub(super) fn same_bass_geometry(a: &Layout, b: &Layout) -> bool {
    let strip = |l: &Layout| {
        let mut c = l.clone();
        c.auto_align_subs = false;
        c.auto_crossover = false;
        c.sub_use_delay = false;
        c.crossover_hz = 80.0;
        c.crossover_mode = CrossoverFilterMode::Lr24Both;
        for sp in &mut c.speakers {
            sp.sub_tune = SubTune::default();
        }
        c
    };
    strip(a) == strip(b)
}

pub(super) fn layout_points(room: RoomDims, layout: &Layout) -> ([Point3; 5], usize) {
    let seat = room.clamp(layout.seat, 0.05);
    listening_points(room, seat, layout.area, snap8(listener_facing(seat, &layout.speakers)))
}

use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, PartialEq)]
pub(super) struct KernelCacheKey {
    room: RoomDims,
    rt60_bits: u64,
    damping_objects: Vec<RoomObject>,
    /// The values of each panel type those objects use, in the order they first use it.
    panel_types: Vec<(u32, PanelAlpha)>,
    /// The door trial is on and one of those objects is a door on a wall ([`Layout::door_trial`]).
    door_trial: bool,
}

type PanelAlpha = [Option<f64>; crate::panel_type::PANEL_TYPE_POINTS];

/// The objects in `objects` that add damping to the room's modes.
fn damping_objects(objects: &[RoomObject]) -> Vec<RoomObject> {
    objects
        .iter()
        .filter(|o| !o.disabled && (o.kind.is_treatment() || matches!(o.kind, ObjectKind::Door | ObjectKind::Window)))
        .cloned()
        .collect()
}

/// The key of the kernel with the door trial off. A door's build is no part of it: only the
/// door trial reads it, so without the trial doors of any build share one kernel.
pub(super) fn kernel_cache_key(
    room: RoomDims,
    rt60_s: f64,
    objects: &[RoomObject],
    types: &[PanelType],
) -> KernelCacheKey {
    let mut damping_objects = damping_objects(objects);
    for o in &mut damping_objects {
        o.door_build = DoorBuild::default();
    }
    let mut panel_types: Vec<(u32, PanelAlpha)> = Vec::new();
    for t in damping_objects.iter().filter_map(|o| crate::panel_type::panel_type_of(types, o)) {
        if !panel_types.iter().any(|(id, _)| *id == t.id) {
            panel_types.push((t.id, t.alpha));
        }
    }
    KernelCacheKey {
        room: safe_room(room),
        rt60_bits: safe_rt60(rt60_s).to_bits(),
        damping_objects,
        panel_types,
        door_trial: false,
    }
}

/// [`kernel_cache_key`] for `layout` in `room`, with its door trial switch.
pub(super) fn layout_kernel_cache_key(room: RoomDims, layout: &Layout) -> KernelCacheKey {
    let mut key = kernel_cache_key(room, layout.rt60_s, &layout.objects, &layout.panel_types);
    key.door_trial =
        layout.door_trial && key.damping_objects.iter().any(|o| crate::openings::doorway_box(key.room, o).is_some());
    if key.door_trial {
        // The trial reads each door's build.
        key.damping_objects = damping_objects(&layout.objects);
    }
    key
}

/// Precomputed modal kernel for a room and RT60 on [`BassGrid`].
pub(super) struct RoomKernel {
    pub(super) model: ModalModel,
    pub(super) nx_count: usize,
    pub(super) ny_count: usize,
    pub(super) nz_count: usize,
    /// `K[f * n_modes + m] = scale / (lambda_m * (omega_m^2 - w^2 + 2j*delta_m*w))`
    pub(super) k_re: Vec<f64>,
    pub(super) k_im: Vec<f64>,
    /// The door trial's corrections, when it is on and the room has a door on a wall
    /// ([`crate::door_coupling`]). Applied by [`Self::correct_for_doors`]; `k_re` and `k_im`
    /// then hold the room without its doors.
    pub(super) door: Option<crate::door_coupling::DoorKernel>,
    /// With [`Self::door`]: the older door model's values, for what the trial does not cover
    /// (the mode list's decay times and the reverberation of the bass modes).
    older: Option<OlderDoors>,
}

/// The older door model (a door only adds damping) for a kernel that has the door trial on.
struct OlderDoors {
    /// Each mode's damping constant with the doors' damping in it, 1/s.
    delta: Vec<f64>,
    /// [`crate::treatment::effective_lf_rt60`] with the doors' damping in it, s.
    lf_rt60: f64,
}

/// `layout` as the maps work with it. The door trial does not cover the maps (plan, side view
/// and 3D wave view), so they are worked out with the trial off: every map of a layout with the
/// trial on is the map of the same layout with it off.
pub(super) fn map_layout(layout: &Layout) -> std::borrow::Cow<'_, Layout> {
    if layout.door_trial {
        std::borrow::Cow::Owned(Layout { door_trial: false, ..layout.clone() })
    } else {
        std::borrow::Cow::Borrowed(layout)
    }
}

impl RoomKernel {
    pub(super) fn for_layout(room: RoomDims, layout: &Layout, grid: &BassGrid) -> Arc<Self> {
        type Entry = (KernelCacheKey, Arc<RoomKernel>);
        static CACHE: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
        let key = layout_kernel_cache_key(room, layout);
        if let Ok(mut guard) = cache.lock() {
            if let Some(pos) = guard.iter().position(|(k, _)| *k == key) {
                let entry = guard.remove(pos);
                let hit = entry.1.clone();
                guard.push(entry);
                return hit;
            }
        }
        let built =
            Arc::new(Self::new_for(room, layout.rt60_s, &layout.objects, &layout.panel_types, key.door_trial, grid));
        if let Ok(mut guard) = cache.lock() {
            if let Some(pos) = guard.iter().position(|(k, _)| *k == key) {
                guard.remove(pos);
            } else if guard.len() >= 4 {
                guard.remove(0);
            }
            guard.push((key, built.clone()));
        }
        built
    }

    /// [`Self::new_for`] with every treatment piece at the built-in values of its kind and the
    /// door trial off.
    #[cfg(test)]
    pub(super) fn new_with_objects(room: RoomDims, rt60_s: f64, objects: &[RoomObject], grid: &BassGrid) -> Self {
        Self::new_for(room, rt60_s, objects, &[], false, grid)
    }

    /// The kernel for a room and what is in it. With `door_trial`, the doors on a wall are left
    /// out of the modes' damping and kept as corrections instead ([`Self::door`]).
    pub(super) fn new_for(
        room: RoomDims,
        rt60_s: f64,
        objects: &[RoomObject],
        types: &[PanelType],
        door_trial: bool,
        grid: &BassGrid,
    ) -> Self {
        let room = safe_room(room);
        let rt60 = safe_rt60(rt60_s);
        let mut model = ModalModel::new(room, MODAL_MAX_HZ, rt60, SPEED_OF_SOUND);
        let coupling = if door_trial { crate::door_coupling::DoorCoupling::for_objects(&model, objects) } else { None };
        let older = coupling.as_ref().map(|_| {
            let mut with_doors = model.clone();
            crate::treatment::apply_modal_damping_opts(&mut with_doors, objects, types, false);
            OlderDoors {
                delta: with_doors.modes.iter().map(|m| m.delta).collect(),
                lf_rt60: crate::treatment::effective_lf_rt60(&with_doors),
            }
        });
        crate::treatment::apply_modal_damping_opts(&mut model, objects, types, coupling.is_some());
        let n_modes = model.modes.len();
        let nx_count = model.ix_count();
        let ny_count = model.iy_count();
        let nz_count = model.iz_count();

        let scale = 4.0 * PI * SPEED_OF_SOUND * SPEED_OF_SOUND / room.volume();
        let mut k_re = vec![0.0; FINE_POINTS * n_modes];
        let mut k_im = vec![0.0; FINE_POINTS * n_modes];
        for (fi, &f) in grid.fine.iter().enumerate() {
            let w = 2.0 * PI * f;
            let w2 = w * w;
            let base = fi * n_modes;
            for (mi, m) in model.modes.iter().enumerate() {
                let im_den = 2.0 * m.delta * w;
                let re_den = m.omega * m.omega - w2;
                let norm2 = re_den * re_den + im_den * im_den;
                let factor = scale / (m.lambda * norm2);
                k_re[base + mi] = factor * re_den;
                k_im[base + mi] = -factor * im_den;
            }
        }
        let door =
            coupling.map(|cp| crate::door_coupling::DoorKernel::new(&cp, SPEED_OF_SOUND, &grid.fine, &k_re, &k_im));
        Self { model, nx_count, ny_count, nz_count, k_re, k_im, door, older }
    }

    /// Time mode `idx` of [`Self::model`] takes to decay by 60 dB, s, for the mode list. With
    /// the door trial on it is the older door model's value: the trial corrects transfers and
    /// gives no decay time for a single mode.
    pub(super) fn listed_mode_t60(&self, idx: usize) -> f64 {
        match &self.older {
            Some(older) => 6.91 / older.delta[idx].max(1e-6),
            None => self.model.mode_t60_at(idx),
        }
    }

    /// [`crate::treatment::effective_lf_rt60`] of the room, s; with the door trial on, the older
    /// door model's value (as [`Self::listed_mode_t60`]).
    pub(super) fn listed_lf_rt60(&self) -> f64 {
        match &self.older {
            Some(older) => older.lf_rt60,
            None => crate::treatment::effective_lf_rt60(&self.model),
        }
    }

    /// Subtract the doors' part (door trial) from `h[f] = Σₘ r_shp[m] · s_w[m] · K[f, m]`; does
    /// nothing while the trial is off or the room has no door on a wall. It works out the sums
    /// of both ends for this one pair; [`Self::door_sums`] and [`Self::subtract_doors`] do the
    /// same for many pairs.
    #[cfg(test)]
    pub(super) fn correct_for_doors(&self, r_shp: &[f64], s_w: &[f64], h: &mut [Complex64; FINE_POINTS]) {
        if let Some(door) = &self.door {
            door.correct(r_shp, s_w, h);
        }
    }

    /// What [`Self::subtract_doors`] needs of one end of a transfer: of a listening point with
    /// the mode shapes `shapes`, or of a source (or a sum of sources) with those weights. Worked
    /// out once for each point and each source. Empty while the trial is off or the room has no
    /// door on a wall.
    pub(super) fn door_sums(&self, shapes: &[f64]) -> Vec<Complex64> {
        self.door.as_ref().map_or_else(Vec::new, |door| door.project(shapes))
    }

    /// Subtract the doors' part (door trial) from `h[f] = Σₘ r_shp[m] · s_w[m] · K[f, m]`, given
    /// [`Self::door_sums`] of the receiver's mode shapes and of the source weights; does nothing
    /// while the trial is off or the room has no door on a wall.
    #[inline]
    pub(super) fn subtract_doors(&self, r_sums: &[Complex64], s_sums: &[Complex64], h: &mut [Complex64; FINE_POINTS]) {
        if let Some(door) = &self.door {
            door.combine(r_sums, s_sums, h);
        }
    }

    pub(super) fn shapes_into(&self, p: Point3, out: &mut [f64], tx: &mut [f64], ty: &mut [f64], tz: &mut [f64]) {
        if !self.model.is_separable_xy() {
            self.model.shapes_into(&p, out);
            return;
        }
        self.model.eval_x_into(p.x, p.z, tx);
        self.model.eval_y_into(p.y, p.z, ty);
        self.model.eval_z_into(p.z, tz);
        for (dst, m) in out.iter_mut().zip(&self.model.modes) {
            *dst = tx[m.n[0] as usize] * ty[m.n[1] as usize] * tz[m.n[2] as usize];
        }
    }
}

/// 0..1 bass quality from RMS deviation against the user's preference curve (dB).
/// Because this scores both modal ripple and preference-shelf alignment (not just detrended
/// flatness), its 0-point sits slightly wider than pure detrended roughness (7.5 vs 6.0 dB) so
/// real placements retain a smooth gradient across the whole 0–100 scale.
#[inline]
pub(super) fn target_roughness_quality(rough_db: f64) -> f64 {
    ramp(rough_db, 1.5, 7.5)
}

/// Turn area fine power and optional per-point 1/6-oct curves into `(bass_01, rough_db,
/// consistency_01, area_curve_db)`.
#[inline]
pub(super) fn score_from_powers(
    area_power: &[f64; FINE_POINTS],
    point_curves: &[[f64; OUT_POINTS]],
    seat_weights: &[f64],
    eq: EqPlan,
    target_db: &[f64; OUT_POINTS],
    has_sub: bool,
    grid: &BassGrid,
) -> (f64, f64, Option<f64>, [f64; OUT_POINTS]) {
    let area_db = smooth_sixth_oct(area_power);
    let sr = if has_sub { grid.score_range.clone() } else { grid.bookshelf_score_range.clone() };
    let rough_db = bass_target_roughness(&area_db[sr.clone()], &target_db[sr.clone()], eq);
    let bass_01 = target_roughness_quality(rough_db);

    let consistency_01 = crate::seat_weights::weighted_spread_db(point_curves, seat_weights, sr)
        .map(|spread_db| ramp(spread_db, 1.5, 6.0));

    (bass_01, rough_db, consistency_01, area_db)
}

/// Lower frequency of main-speaker boundary-interference evaluation, respecting `crossover_mode`.
pub(super) fn effective_boundary_lo_hz(layout: &Layout, eff_xo: f64) -> f64 {
    if layout.crossover_mode == CrossoverFilterMode::MainsFullRange {
        BOUNDARY_LO_HZ
    } else {
        boundary_lo_hz_for(&layout.speakers, eff_xo)
    }
}

/// Manual `SubTune` for `sp` when `auto_align_subs` is off (default otherwise), respecting `use_delay`.
pub(super) fn active_map_sub_tune(layout: &Layout, sp: &PlannedSpeaker) -> SubTune {
    if layout.auto_align_subs {
        return SubTune::default();
    }
    let mut t = sp.sub_tune.clamped();
    if !layout.sub_use_delay {
        t.delay_ms = 0.0;
    }
    t
}

/// Effective crossover frequency and per-speaker `SubTune` for a fixed layout (resolving
/// auto-alignment and auto-crossover when enabled).
pub(super) fn resolved_sub_state(room: RoomDims, layout: &Layout) -> (f64, Vec<SubTune>) {
    let fixed_fc = safe_xover(layout.crossover_hz);
    let mut tunes = vec![SubTune::default(); layout.speakers.len()];
    if !layout.speakers.iter().any(PlannedSpeaker::is_active_sub) {
        return (fixed_fc, tunes);
    }
    if !layout.auto_align_subs && !layout.auto_crossover {
        for (i, sp) in layout.speakers.iter().enumerate() {
            if sp.is_active_sub() {
                tunes[i] = active_map_sub_tune(layout, sp);
            }
        }
        return (fixed_fc, tunes);
    }
    let grid = BassGrid::new();
    let kernel = RoomKernel::for_layout(room, layout, &grid);
    let (pts_arr, n_pts) = layout_points(room, layout);
    let target_db = grid.target_curve(layout.bass_shelf_db);
    let res =
        planner_sub::eval_bass_for_layout(&kernel, layout, &pts_arr[..n_pts], &target_db, &grid, SubEvalMode::FullAuto);
    for a in &res.alignments {
        if let Some(slot) = tunes.get_mut(a.speaker_index) {
            *slot = a.tune();
            if !layout.sub_use_delay {
                slot.delay_ms = 0.0;
            }
        }
    }
    (res.effective_crossover_hz, tunes)
}

/// Per-mode complex modal source excitation at standing-wave frequency `freq` (Hz), including
/// oriented subwoofer driver positions, near-wall loading, active `SubTune`s, effective crossover,
/// and geometric time-of-flight delay.
pub(super) fn standing_wave_mode_weights(
    layout: &Layout,
    room: RoomDims,
    seat: Point3,
    model: &ModalModel,
    freq: f64,
) -> Vec<Complex64> {
    let n_modes = model.modes.len();
    let mut weights = vec![Complex64::new(0.0, 0.0); n_modes];
    let (b_roles, n_mains, n_subs) = bass_roles(&layout.speakers);
    if n_mains == 0 && n_subs == 0 {
        return weights;
    }
    let (eff_xo, tunes) = resolved_sub_state(room, layout);
    let align_dt = if layout.sub_use_delay { sub_align_dt(room, seat, &layout.speakers) } else { 0.0 };
    let (g_main, g_sub) =
        planner_sub::source_factors_for_mode(freq, n_mains, n_subs, eff_xo, layout.crossover_mode, align_dt);
    let axis = snap8(listener_facing(seat, &layout.speakers));
    let walls = if room.is_rectangular() { Vec::new() } else { room.wall_segments() };
    let mut shp = vec![0.0; n_modes];
    for (idx, (sp, &br)) in layout.speakers.iter().zip(&b_roles).enumerate() {
        let g = match br {
            BassRole::Main => g_main,
            BassRole::Sub => {
                let gap = sub_driver_wall_gap_in(room, &walls, axis, sp).1;
                g_sub * tunes[idx].factor(freq) * sub_wall_loading_factor(freq, sp.depth(), gap)
            }
            BassRole::None => continue,
        };
        let pos = speaker_bass_pos_in(room, &walls, axis, sp);
        model.shapes_into(&pos, &mut shp);
        for (dst, &s) in weights.iter_mut().zip(&shp) {
            *dst += g * s;
        }
    }
    weights
}

pub(super) struct FixedPressures {
    pub(super) main_re: [[f64; FINE_POINTS]; 5],
    pub(super) main_im: [[f64; FINE_POINTS]; 5],
    pub(super) sub_re: [[f64; FINE_POINTS]; 5],
    pub(super) sub_im: [[f64; FINE_POINTS]; 5],
}

/// Modal pressures at each listening point contributed by all non-moving speakers in a speaker heatmap.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_fixed_pressures_for_layout(
    layout: &Layout,
    room: RoomDims,
    room_walls: &[WallSegment],
    axis: Dir,
    b_roles: &[BassRole],
    index: usize,
    partner: Option<usize>,
    rcv_shapes: &[Vec<f64>],
    kernel: &RoomKernel,
    grid: &BassGrid,
    g_main: &[Complex64; FINE_POINTS],
    g_sub: &[Complex64; FINE_POINTS],
) -> FixedPressures {
    let n_modes = kernel.model.modes.len();
    let mut main_re = [[0.0; FINE_POINTS]; 5];
    let mut main_im = [[0.0; FINE_POINTS]; 5];
    let mut sub_re = [[0.0; FINE_POINTS]; 5];
    let mut sub_im = [[0.0; FINE_POINTS]; 5];

    let mut w_fixed_main = vec![0.0; n_modes];
    let mut has_fixed_main = false;
    let mut fixed_subs: Vec<(Vec<f64>, [Complex64; FINE_POINTS])> = Vec::new();
    let mut tx = vec![0.0; kernel.nx_count];
    let mut ty = vec![0.0; kernel.ny_count];
    let mut tz = vec![0.0; kernel.nz_count];
    let mut shp = vec![0.0; n_modes];

    for (idx, s) in layout.speakers.iter().enumerate() {
        if idx == index || Some(idx) == partner {
            continue;
        }
        match b_roles[idx] {
            BassRole::Main => {
                has_fixed_main = true;
                kernel.shapes_into(s.bass_pos(), &mut shp, &mut tx, &mut ty, &mut tz);
                for (d, &v) in w_fixed_main.iter_mut().zip(&shp) {
                    *d += v;
                }
            }
            BassRole::Sub => {
                let pos = speaker_bass_pos_in(room, room_walls, axis, s);
                let gap = sub_driver_wall_gap_in(room, room_walls, axis, s).1;
                let tune = active_map_sub_tune(layout, s);
                let mut sub_shp = vec![0.0; n_modes];
                kernel.shapes_into(pos, &mut sub_shp, &mut tx, &mut ty, &mut tz);
                let filt = std::array::from_fn(|fi| {
                    let f = grid.fine[fi];
                    g_sub[fi] * tune.factor(f) * sub_wall_loading_factor(f, s.depth(), gap)
                });
                fixed_subs.push((sub_shp, filt));
            }
            BassRole::None => {}
        }
    }

    if !(has_fixed_main || !fixed_subs.is_empty()) {
        return FixedPressures { main_re, main_im, sub_re, sub_im };
    }
    for (pi, rcv) in rcv_shapes.iter().enumerate() {
        for fi in 0..FINE_POINTS {
            let kr = &kernel.k_re[fi * n_modes..(fi + 1) * n_modes];
            let ki = &kernel.k_im[fi * n_modes..(fi + 1) * n_modes];
            if has_fixed_main {
                let (mut hm_re, mut hm_im) = (0.0, 0.0);
                for m in 0..n_modes {
                    let c = rcv[m] * w_fixed_main[m];
                    hm_re += c * kr[m];
                    hm_im += c * ki[m];
                }
                let gm = g_main[fi];
                main_re[pi][fi] = hm_re * gm.re - hm_im * gm.im;
                main_im[pi][fi] = hm_re * gm.im + hm_im * gm.re;
            }
            for (sub_shp, filt) in &fixed_subs {
                let (mut hs_re, mut hs_im) = (0.0, 0.0);
                for m in 0..n_modes {
                    let c = rcv[m] * sub_shp[m];
                    hs_re += c * kr[m];
                    hs_im += c * ki[m];
                }
                let gs = filt[fi];
                sub_re[pi][fi] += hs_re * gs.re - hs_im * gs.im;
                sub_im[pi][fi] += hs_re * gs.im + hs_im * gs.re;
            }
        }
    }
    FixedPressures { main_re, main_im, sub_re, sub_im }
}
