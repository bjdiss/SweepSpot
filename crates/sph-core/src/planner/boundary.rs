//! Speaker-boundary interference (SBIR / Allison loading) power and distance metrics.

use super::*;
use crate::room::{Point3, RoomDims};
use crate::score::ramp;
use std::f64::consts::PI;

/// Nearest wall to a speaker's front baffle (where its woofer is) and the distance to it, m.
pub(super) fn nearest_wall(room: RoomDims, pos: Point3) -> (Wall, f64) {
    if room.is_rectangular() {
        let candidates = [
            (Wall::Left, pos.x.max(0.0)),
            (Wall::Right, (room.width - pos.x).max(0.0)),
            (Wall::Front, pos.y.max(0.0)),
            (Wall::Back, (room.length - pos.y).max(0.0)),
        ];
        return candidates.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((Wall::Front, pos.y.max(0.0)));
    }
    room.wall_segments()
        .into_iter()
        .map(|s| (wall_from_side(s.side), s.dist_xy(pos.x, pos.y)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((Wall::Front, pos.y.max(0.0)))
}

/// The three surfaces that load a woofer at `pos` (height `bass_z`) the most: the nearer side
/// wall, the nearer end wall (front or back) and the floor, or the ceiling if that is nearer; with
/// the distances to them, m.
pub(super) fn loading_surfaces(room: RoomDims, pos: Point3, bass_z: f64) -> ((Wall, f64), (Wall, f64), f64) {
    let (side, end) = if room.is_rectangular() {
        let side = if pos.x <= room.width - pos.x { (Wall::Left, pos.x) } else { (Wall::Right, room.width - pos.x) };
        let end = if pos.y <= room.length - pos.y { (Wall::Front, pos.y) } else { (Wall::Back, room.length - pos.y) };
        (side, end)
    } else {
        let walls = room.wall_segments();
        let (wl, dl, _) = ray_to_wall_in(room, &walls, pos, (-1.0, 0.0));
        let (wr, dr, _) = ray_to_wall_in(room, &walls, pos, (1.0, 0.0));
        let side = if dl <= dr { (wl, dl) } else { (wr, dr) };
        let (wf, df, _) = ray_to_wall_in(room, &walls, pos, (0.0, -1.0));
        let (wb, db, _) = ray_to_wall_in(room, &walls, pos, (0.0, 1.0));
        let end = if df <= db { (wf, df) } else { (wb, db) };
        (side, end)
    };
    // Only include the ceiling in Waterhouse's 3-perpendicular-plane model when it is horizontal
    // directly above the speaker (a sloped facet is not orthogonal to the vertical walls).
    let (gx, gy) = room.ceiling_gradient_at(pos.x, pos.y);
    let floor =
        if gx * gx + gy * gy < 1e-4 { bass_z.min(room.ceiling_clearance(Point3 { z: bass_z, ..pos })) } else { bass_z };
    ((side.0, side.1.max(0.0)), (end.0, end.1.max(0.0)), floor.max(0.0))
}

/// Band of the boundary power response, Hz: from where a living room's modes still dominate to
/// where a box speaker stops radiating evenly in all directions.
pub(super) const BOUNDARY_LO_HZ: f64 = 40.0;
pub(super) const BOUNDARY_HI_HZ: f64 = 300.0;
/// Points of the boundary power response (1/12 octave).
pub(super) const BOUNDARY_POINTS: usize = 36;

/// Lower frequency of main-speaker boundary-interference evaluation, Hz: full-range starts at
/// 40 Hz; when crossed over to a subwoofer, mains barely play below `0.75 * crossover_hz`.
pub(super) fn boundary_lo_hz_for(speakers: &[PlannedSpeaker], crossover_hz: f64) -> f64 {
    if speakers.iter().any(PlannedSpeaker::is_active_sub) {
        (0.75 * safe_xover(crossover_hz)).clamp(BOUNDARY_LO_HZ, 180.0)
    } else {
        BOUNDARY_LO_HZ
    }
}

/// Wavenumbers 2πf/c of the boundary power response's frequencies.
pub(super) fn boundary_k() -> &'static [f64; BOUNDARY_POINTS] {
    static K: std::sync::OnceLock<[f64; BOUNDARY_POINTS]> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        std::array::from_fn(|i| {
            let f = BOUNDARY_LO_HZ * (BOUNDARY_HI_HZ / BOUNDARY_LO_HZ).powf(i as f64 / (BOUNDARY_POINTS - 1) as f64);
            2.0 * PI * f / SPEED_OF_SOUND
        })
    })
}

/// Sound power a small (monopole) source radiates at distances `x`, `y`, `z` from three mutually
/// perpendicular rigid surfaces, relative to free space, dB per [`boundary_k`] frequency.
///
/// The reflections act back on the source: with its seven image sources at distances dᵢ the
/// radiated power is W/W₀ = 1 + Σᵢ sin(k dᵢ)/(k dᵢ) (Waterhouse, JASA 1958; Allison, JAES 1974).
/// At low frequencies it rises to +9 dB (eight in-phase sources); where reflections from several
/// surfaces arrive in antiphase together it dips. Equal distances to the three surfaces put
/// their dips on top of each other: the "Allison effect", a dip of 10 dB or more.
pub(super) fn boundary_power_db(x: f64, y: f64, z: f64) -> [f64; BOUNDARY_POINTS] {
    let (x, y, z) = (x.max(0.01), y.max(0.01), z.max(0.01));
    let d = [
        2.0 * x,
        2.0 * y,
        2.0 * z,
        2.0 * x.hypot(y),
        2.0 * x.hypot(z),
        2.0 * y.hypot(z),
        2.0 * (x * x + y * y + z * z).sqrt(),
    ];
    let k = boundary_k();
    std::array::from_fn(|i| {
        let p = 1.0 + d.iter().map(|&di| (k[i] * di).sin() / (k[i] * di)).sum::<f64>();
        10.0 * p.max(1e-6).log10()
    })
}

/// What the room's surfaces do to the bass one speaker puts into the room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BoundaryPower {
    /// Deepest dip below the trend (straight line on log frequency), `lo_hz`–300 Hz: Hz and dB (≤ 0).
    pub(super) dip_hz: f64,
    pub(super) dip_db: f64,
    /// RMS deviation from the trend, dB.
    pub(super) ripple_db: f64,
    /// 0..1 (1 best).
    pub(super) quality: f64,
}

pub(super) fn boundary_power_in_band(x: f64, y: f64, z: f64, lo_hz: f64, hi_hz: f64) -> BoundaryPower {
    let db = boundary_power_db(x, y, z);
    let k = boundary_k();
    let lo_c = lo_hz.clamp(BOUNDARY_LO_HZ, BOUNDARY_HI_HZ * 0.8);
    let hi_c = hi_hz.clamp(lo_c * 1.1, BOUNDARY_HI_HZ);
    let k_lo = 2.0 * PI * lo_c / SPEED_OF_SOUND;
    let k_hi = 2.0 * PI * hi_c / SPEED_OF_SOUND;
    let start = k.iter().position(|&ki| ki >= k_lo - 1e-9).unwrap_or(0).min(BOUNDARY_POINTS - 3);
    let end = k
        .iter()
        .rposition(|&ki| ki <= k_hi + 1e-9)
        .map_or(BOUNDARY_POINTS, |i| i + 1)
        .max(start + 3)
        .min(BOUNDARY_POINTS);
    let slice = &db[start..end];
    // Straight-line trend on a log-frequency axis (the points are evenly spaced in log f): the
    // boundary gain rising toward low frequencies is a tilt EQ or the speaker's design takes out,
    // the dips are what placement can fix.
    let n = slice.len() as f64;
    let mx = (n - 1.0) / 2.0;
    let my = slice.iter().sum::<f64>() / n;
    let sxx: f64 = (0..slice.len()).map(|i| (i as f64 - mx).powi(2)).sum();
    let sxy: f64 = slice.iter().enumerate().map(|(i, v)| (i as f64 - mx) * (v - my)).sum();
    let b = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    let (mut ss, mut dip_db, mut dip_i) = (0.0, f64::INFINITY, start);
    for (i, v) in slice.iter().enumerate() {
        let r = v - (my + b * (i as f64 - mx));
        ss += r * r;
        if r < dip_db {
            dip_db = r;
            dip_i = start + i;
        }
    }
    let ripple_db = (ss / n).sqrt();
    let dip_db = dip_db.min(0.0);
    let dip_hz = k[dip_i] * SPEED_OF_SOUND / (2.0 * PI);
    // Calibrated on the textbook cases: flush with a wall ≈ 1, a typical stand-mount 0.7–0.85,
    // equal distances to the floor and two walls (≈ −11 dB) 0.
    let quality = 0.5 * ramp(ripple_db, 1.2, 4.0) + 0.5 * ramp(-dip_db, 2.0, 8.0);
    BoundaryPower { dip_hz, dip_db, ripple_db, quality }
}

#[cfg(test)]
pub(super) fn boundary_power_from(x: f64, y: f64, z: f64, lo_hz: f64) -> BoundaryPower {
    boundary_power_in_band(x, y, z, lo_hz, BOUNDARY_HI_HZ)
}

#[cfg(test)]
pub(super) fn boundary_power(x: f64, y: f64, z: f64) -> BoundaryPower {
    boundary_power_from(x, y, z, BOUNDARY_LO_HZ)
}

/// [`boundary_power_in_band`] of a woofer at `pos`, height `bass_z`, in `room`.
pub(super) fn speaker_boundary_power_in_band(
    room: RoomDims,
    pos: Point3,
    bass_z: f64,
    lo_hz: f64,
    hi_hz: f64,
) -> BoundaryPower {
    let (side, end, floor) = loading_surfaces(room, pos, bass_z);
    boundary_power_in_band(side.1, end.1, floor, lo_hz, hi_hz)
}

/// Distances from the end wall (keeping the side-wall gap and the height) that would give a
/// speaker the best boundary power response: (best up to 0.6 m, best 0.65–2 m), m, each with its
/// quality; the near one leaves room for a cabinet `cabinet_m` deep. `None` where the room has no
/// space for it.
pub(super) type DistQ = (f64, f64);

pub(super) fn better_end_distances_in_band(
    side: f64,
    floor: f64,
    cabinet_m: f64,
    room_depth: f64,
    lo_hz: f64,
    hi_hz: f64,
) -> (Option<DistQ>, Option<DistQ>) {
    let best = |lo: f64, hi: f64| -> Option<DistQ> {
        let hi = hi.min(room_depth * 0.5);
        let mut out: Option<(f64, f64)> = None;
        let mut d = lo;
        while d <= hi + 1e-9 {
            let q = boundary_power_in_band(side, d, floor, lo_hz, hi_hz).quality;
            if out.is_none_or(|(_, bq)| q > bq + 1e-9) {
                out = Some((d, q));
            }
            d += 0.05;
        }
        out
    };
    let near_lo = ((cabinet_m + 0.05) / 0.05).ceil() * 0.05;
    (best(near_lo.max(0.1), 0.6), best(0.65, 2.0))
}

#[cfg(test)]
pub(super) fn better_end_distances(
    side: f64,
    floor: f64,
    cabinet_m: f64,
    room_depth: f64,
) -> (Option<DistQ>, Option<DistQ>) {
    better_end_distances_in_band(side, floor, cabinet_m, room_depth, BOUNDARY_LO_HZ, BOUNDARY_HI_HZ)
}

/// First cancellation of the floor bounce at `ear` for a source at `src`, Hz: c / 2Δ with Δ the
/// extra path length of the bounce.
pub(super) fn floor_bounce_hz(src: Point3, ear: Point3) -> f64 {
    let h = (src.x - ear.x).hypot(src.y - ear.y);
    let extra = h.hypot(src.z.max(0.0) + ear.z.max(0.0)) - h.hypot(src.z - ear.z);
    SPEED_OF_SOUND / (2.0 * extra.max(1e-3))
}

/// Share of the floor bounce at the ears in a speaker's boundary quality (the boundary power
/// response has the rest).
pub(super) const FLOOR_WEIGHT: f64 = 0.25;

/// 0..1 boundary quality of one main speaker at `pos` (bass from height `bass_z`) heard at `ear`.
#[inline]
pub(super) fn speaker_boundary_q(room: RoomDims, pos: Point3, bass_z: f64, ear: Point3, lo_hz: f64, hi_hz: f64) -> f64 {
    let power = speaker_boundary_power_in_band(room, pos, bass_z, lo_hz, hi_hz).quality;
    boundary_q_with(power, Point3 { z: bass_z, ..pos }, ear, lo_hz, hi_hz)
}

/// [`speaker_boundary_q`] from a known boundary power quality and the woofer's position.
/// Floor-bounce cancellations outside the active evaluation band `[lo_hz, hi_hz]` are ignored.
#[inline]
pub(super) fn boundary_q_with(power_quality: f64, bass_pos: Point3, ear: Point3, lo_hz: f64, hi_hz: f64) -> f64 {
    let fb = floor_bounce_hz(bass_pos, ear);
    let floor = if fb < lo_hz * 0.85 || (hi_hz < BOUNDARY_HI_HZ - 1e-6 && fb > hi_hz * 1.15) {
        1.0
    } else {
        boundary_quality(fb)
    };
    (1.0 - FLOOR_WEIGHT) * power_quality + FLOOR_WEIGHT * floor
}

/// 0..1 quality of the floor-bounce cancellation at the ears: worst in 80–250 Hz, good if < 60 Hz
/// or > 350 Hz.
#[inline]
pub(super) fn boundary_quality(dip_hz: f64) -> f64 {
    if !dip_hz.is_finite() {
        return 0.0;
    }
    if dip_hz <= 60.0 || dip_hz >= 350.0 {
        1.0
    } else if dip_hz < 80.0 {
        ramp(dip_hz, 60.0, 80.0)
    } else if dip_hz <= 250.0 {
        0.0
    } else {
        ramp(dip_hz, 350.0, 250.0)
    }
}
