//! Measurement-calibrated room-mode fitting, coherent bass prediction, and room bass maps.

use super::{fine_grid, smooth_db, smooth_log, Ceiling, ModalModel, Point3, RoomDims};
use crate::score::{bass_roughness, EqPlan};
use crate::sum::MemberCfg;
use crate::SPEED_OF_SOUND;
use rustfft::num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where everything is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    pub room: RoomDims,
    /// The main seat (mic point 0).
    pub listener: Point3,
    /// Speaker positions by output channel.
    pub speakers: BTreeMap<usize, Point3>,
}

impl Geometry {
    pub fn distance(&self, channel: usize) -> Option<f64> {
        self.speakers.get(&channel).map(|p| p.dist(&self.listener))
    }

    /// Angle the two speakers span at the seat (horizontal plane), degrees (`0..=180`).
    pub fn stereo_angle_deg(&self, left: usize, right: usize) -> Option<f64> {
        let (l, r) = (self.speakers.get(&left)?, self.speakers.get(&right)?);
        let (lx, ly) = (l.x - self.listener.x, l.y - self.listener.y);
        let (rx, ry) = (r.x - self.listener.x, r.y - self.listener.y);
        let dl = lx.hypot(ly);
        let dr = rx.hypot(ry);
        if dl < 1e-9 || dr < 1e-9 {
            return Some(0.0);
        }
        let cos = ((lx * rx + ly * ry) / (dl * dr)).clamp(-1.0, 1.0);
        Some(cos.acos().to_degrees())
    }

    /// Absolute position of a mic point offset (dx to the right, dy toward the back).
    pub fn offset(&self, dx: f64, dy: f64) -> Point3 {
        self.room.clamp(Point3 { x: self.listener.x + dx, y: self.listener.y + dy, z: self.listener.z }, 0.1)
    }
}

/// Band of the fit and of the predictions, Hz.
pub const FIT_BAND: (f64, f64) = (25.0, 250.0);

/// The model calibrated to one measurement.
#[derive(Clone, Debug)]
pub struct RoomFit {
    pub geometry: Geometry,
    pub model: ModalModel,
    /// Grid the corrections live on ([`crate::insights::bass_grid`] within [`FIT_BAND`]).
    pub grid: Vec<f64>,
    /// Smooth correction per channel, dB.
    pub corrections: BTreeMap<usize, Vec<f64>>,
    /// RMS of measured − calibrated prediction across channels, dB (how far to trust it).
    pub residual_db: f64,
}

/// Fit RT60 and per-speaker corrections over [`FIT_BAND`]. `measured` holds each channel's
/// 1/6-octave bass curve on `bass_grid` at the main seat.
pub fn fit(geometry: &Geometry, bass_grid: &[f64], measured: &BTreeMap<usize, Vec<f64>>, c: f64) -> Option<RoomFit> {
    fit_in_band(geometry, bass_grid, measured, c, FIT_BAND)
}

/// Like [`fit`], restricting the modal calibration band to `band` (clamped inside [`FIT_BAND`]).
pub fn fit_in_band(
    geometry: &Geometry,
    bass_grid: &[f64],
    measured: &BTreeMap<usize, Vec<f64>>,
    c: f64,
    band: (f64, f64),
) -> Option<RoomFit> {
    if !geometry.room.is_valid() || !c.is_finite() || c <= 0.0 {
        return None;
    }
    let lo = band.0.max(FIT_BAND.0);
    let hi = band.1.min(FIT_BAND.1);
    let sel: Vec<usize> = (0..bass_grid.len()).filter(|&i| bass_grid[i] >= lo && bass_grid[i] <= hi).collect();
    let grid: Vec<f64> = sel.iter().map(|&i| bass_grid[i]).collect();
    let chans: Vec<usize> = measured
        .keys()
        .copied()
        .filter(|ch| {
            geometry.speakers.contains_key(ch)
                && measured[ch].len() >= bass_grid.len()
                && sel.iter().all(|&i| measured[ch][i].is_finite())
        })
        .collect();
    if chans.is_empty() || grid.len() < 8 {
        return None;
    }
    let fine = fine_grid();
    let is_non_separable_3d = !geometry.room.is_flat()
        && (!geometry.room.is_rectangular() || matches!(geometry.room.ceiling, Ceiling::DoubleGable { .. }));
    let fit_fmax = if is_non_separable_3d { 340.0 } else { 450.0 };
    let base_model = ModalModel::new(geometry.room, fit_fmax, 0.4, c);
    let rcv = base_model.shapes(&geometry.listener);
    let srcs: Vec<(usize, Vec<f64>)> =
        chans.iter().map(|&ch| (ch, base_model.shapes(&geometry.speakers[&ch]))).collect();

    const RT_GRID: [f64; 11] = [0.2, 0.25, 0.3, 0.35, 0.4, 0.5, 0.6, 0.7, 0.85, 1.0, 1.2];
    let eval_rt = |rt: f64| -> (f64, RoomFit) {
        let model = base_model.with_rt60(rt);
        let mut corrections = BTreeMap::new();
        let mut err = 0.0;
        let mut count = 0usize;
        for (ch, src) in &srcs {
            let h = model.transfer(src, &rcv, &fine);
            let pred = smooth_log(&fine, &h.iter().map(|v| v.norm_sqr()).collect::<Vec<_>>(), &grid, 6.0);
            let meas: Vec<f64> = sel.iter().map(|&i| measured[ch][i]).collect();
            let diff: Vec<f64> = meas.iter().zip(&pred).map(|(m, p)| m - p).collect();
            let corr = smooth_db(&grid, &diff, 0.5);
            for (d, k) in diff.iter().zip(&corr) {
                err += (d - k).powi(2);
                count += 1;
            }
            corrections.insert(*ch, corr);
        }
        let rms = (err / count.max(1) as f64).sqrt();
        (rms, RoomFit { geometry: geometry.clone(), model, grid: grid.clone(), corrections, residual_db: rms })
    };

    let mut best_idx = 0usize;
    let mut best: Option<(f64, RoomFit)> = None;
    for (idx, &rt) in RT_GRID.iter().enumerate() {
        let cand = eval_rt(rt);
        if best.as_ref().is_none_or(|(e, _)| cand.0 < *e) {
            best_idx = idx;
            best = Some(cand);
        }
    }
    // Refine RT60 locally in log space without re-solving room eigenmodes (including outer bounds).
    let lo_rt = if best_idx == 0 { 0.14 } else { RT_GRID[best_idx - 1] };
    let hi_rt = if best_idx + 1 >= RT_GRID.len() { 1.6 } else { RT_GRID[best_idx + 1] };
    let start = usize::from(best_idx != 0);
    let end = if best_idx + 1 >= RT_GRID.len() { 7 } else { 6 };
    for step in start..=end {
        let frac = step as f64 / 7.0;
        let rt = (lo_rt.ln() + frac * (hi_rt.ln() - lo_rt.ln())).exp();
        let cand = eval_rt(rt);
        if best.as_ref().is_none_or(|(e, _)| cand.0 < *e) {
            best = Some(cand);
        }
    }
    best.map(|(_, f)| f)
}

/// A member of a predicted sum: which channel (for its correction), where it is, how it plays.
#[derive(Clone, Copy, Debug)]
pub struct PredictMember {
    pub channel: usize,
    pub pos: Point3,
    pub cfg: MemberCfg,
}

impl RoomFit {
    fn correction_lin(&self, ch: usize, f: f64) -> f64 {
        let Some(c) = self.corrections.get(&ch) else { return 1.0 };
        let g = &self.grid;
        let db = if f <= g[0] {
            c[0]
        } else if f >= g[g.len() - 1] {
            c[c.len() - 1]
        } else {
            let i = g.partition_point(|x| *x < f).max(1);
            let t = (f / g[i - 1]).ln() / (g[i] / g[i - 1]).ln();
            c[i - 1] + t * (c[i] - c[i - 1])
        };
        crate::db_to_lin(db)
    }

    /// Predicted 1/6-octave curve (dB, on `self.grid`) of the coherent sum of `members`,
    /// power-averaged over `points`.
    pub fn predict(&self, members: &[PredictMember], points: &[Point3]) -> Vec<f64> {
        let fine = fine_grid();
        let srcs: Vec<(Vec<f64>, &PredictMember)> = members.iter().map(|m| (self.model.shapes(&m.pos), m)).collect();
        let mut power = vec![0.0; fine.len()];
        for p in points {
            let rcv = self.model.shapes(p);
            let mut sum = vec![Complex64::new(0.0, 0.0); fine.len()];
            for (src, m) in &srcs {
                let h = self.model.transfer(src, &rcv, &fine);
                for ((acc, v), f) in sum.iter_mut().zip(h).zip(&fine) {
                    *acc += v * self.correction_lin(m.channel, *f) * cfg_factor(&m.cfg, *f);
                }
            }
            for (pw, v) in power.iter_mut().zip(&sum) {
                *pw += v.norm_sqr() / points.len() as f64;
            }
        }
        smooth_log(&fine, &power, &self.grid, 6.0)
    }

    /// Predicted bass roughness (dB) of a sum, over `band`.
    pub fn roughness(&self, members: &[PredictMember], points: &[Point3], plan: EqPlan, band: (f64, f64)) -> f64 {
        let y = self.predict(members, points);
        let (g, v): (Vec<f64>, Vec<f64>) =
            self.grid.iter().zip(&y).filter(|(f, _)| **f >= band.0 && **f <= band.1).map(|(f, v)| (*f, *v)).unzip();
        bass_roughness(&g, &v, plan)
    }
}

fn cfg_factor(cfg: &MemberCfg, f: f64) -> Complex64 {
    cfg.factor(f)
}

/// A predicted map of bass roughness for moving one speaker (and, optionally, its mirror
/// partner symmetrically about the seat) around the room.
#[derive(Clone, Debug)]
pub struct BassMap {
    pub nx: usize,
    pub ny: usize,
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    pub rough_db: Vec<f64>,
    pub channel: usize,
    pub mirror: Option<usize>,
    pub current: Point3,
    pub current_db: f64,
    pub suggestion: Option<Suggestion>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suggestion {
    pub to: Point3,
    pub predicted_db: f64,
    pub dx_m: f64,
    pub dy_m: f64,
}

/// Radius of a "next move" suggestion, m.
pub const NEAR_M: f64 = 0.6;

/// Request for [`bass_map`].
#[derive(Clone, Debug)]
pub struct MapRequest<'a> {
    pub members: &'a [PredictMember],
    pub moving: usize,
    pub mirror: Option<usize>,
    pub points: &'a [Point3],
    pub plan: EqPlan,
    pub band: (f64, f64),
    pub resolution: f64,
    pub front_only: bool,
}

/// Predict the bass roughness for every cell of the room.
pub fn bass_map(fit: &RoomFit, req: &MapRequest) -> BassMap {
    let room = fit.geometry.room;
    let seat = fit.geometry.listener;
    let nx = ((room.width * req.resolution).round() as usize).clamp(8, 80);
    let ny = ((room.length * req.resolution).round() as usize).clamp(8, 80);
    let xs: Vec<f64> = (0..nx).map(|i| (i as f64 + 0.5) * room.width / nx as f64).collect();
    let ys: Vec<f64> = (0..ny).map(|j| (j as f64 + 0.5) * room.length / ny as f64).collect();
    let current = req.members[req.moving].pos;
    let mirror_pos = |p: Point3| Point3 { x: 2.0 * seat.x - p.x, ..p };
    let eval = |p: Point3| -> f64 {
        let mut m = req.members.to_vec();
        m[req.moving].pos = p;
        if let Some(k) = req.mirror {
            let mp = mirror_pos(p);
            let c = room.clamp(mp, 0.1);
            let max_z = (room.ceiling_height_at(c.x, c.y) - 0.05).max(0.05);
            m[k].pos = Point3 { z: mp.z.clamp(0.05, max_z), ..c };
        }
        fit.roughness(&m, req.points, req.plan, req.band)
    };
    let current_db = fit.roughness(req.members, req.points, req.plan, req.band);
    let mut rough_db = Vec::with_capacity(nx * ny);
    for &y in &ys {
        for &x in &xs {
            let p = Point3 { x, y, z: current.z };
            let mirror_fits = req.mirror.is_none_or(|_| {
                let mp = mirror_pos(p);
                room.signed_wall_distance_xy(mp.x, mp.y) > 0.1 && room.fits_under_ceiling(mp.x, mp.y, mp.z, 0.05)
            });
            let allowed = p.dist(&Point3 { z: current.z, ..seat }) > 0.7
                && (!req.front_only || y <= seat.y - 0.8)
                && req.mirror.is_none_or(|_| (x - seat.x).abs() > 0.3)
                && room.signed_wall_distance_xy(x, y) > 0.1
                && room.fits_under_ceiling(x, y, current.z, 0.05)
                && mirror_fits;
            rough_db.push(if allowed { eval(p) } else { f64::NAN });
        }
    }
    let mut suggestion: Option<Suggestion> = None;
    for (j, &y) in ys.iter().enumerate() {
        for (i, &x) in xs.iter().enumerate() {
            let v = rough_db[j * nx + i];
            let d = ((x - current.x).powi(2) + (y - current.y).powi(2)).sqrt();
            if v.is_finite() && d <= NEAR_M && suggestion.is_none_or(|s| v < s.predicted_db) {
                suggestion = Some(Suggestion {
                    to: Point3 { x, y, z: current.z },
                    predicted_db: v,
                    dx_m: x - current.x,
                    dy_m: y - current.y,
                });
            }
        }
    }
    let suggestion = suggestion.filter(|s| s.predicted_db < current_db - 0.4);
    BassMap {
        nx,
        ny,
        xs,
        ys,
        rough_db,
        channel: req.members[req.moving].channel,
        mirror: req.mirror.map(|k| req.members[k].channel),
        current,
        current_db,
        suggestion,
    }
}

/// "30 cm toward the front wall and 10 cm toward the left wall".
pub fn describe_move(dx_m: f64, dy_m: f64) -> String {
    let mut parts = Vec::new();
    let cm = |v: f64| (v.abs() * 100.0 / 5.0).round() * 5.0;
    if cm(dy_m) >= 5.0 {
        parts.push(format!(
            "{:.0} cm {}",
            cm(dy_m),
            if dy_m < 0.0 { "toward the front wall" } else { "away from the front wall" }
        ));
    }
    if cm(dx_m) >= 5.0 {
        parts.push(format!(
            "{:.0} cm {}",
            cm(dx_m),
            if dx_m < 0.0 { "toward the left wall" } else { "toward the right wall" }
        ));
    }
    if parts.is_empty() {
        "stay where it is".to_string()
    } else {
        parts.join(" and ")
    }
}

/// Speed of sound in air at `celsius`, m/s (331.3·√(1 + T/273.15)).
pub fn speed_of_sound(celsius: f64) -> f64 {
    if !celsius.is_finite() {
        return SPEED_OF_SOUND;
    }
    331.3 * (1.0 + celsius.clamp(-20.0, 50.0) / 273.15).sqrt()
}
