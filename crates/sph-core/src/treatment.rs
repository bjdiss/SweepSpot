//! Acoustic treatment components (soffit bass traps and 5/10/15 cm porous panels):
//! octave-band absorption for 3D ray tracing, continuous low-frequency porous-layer absorption,
//! Morse & Ingard position-dependent modal bass damping, and wall-reflection coverage.

use crate::acoustics::Material;
use crate::planner::{ObjectKind, RoomObject, Wall};
use crate::room::{ModalModel, Point3, RoomDims, SlopeWall};
use std::f64::consts::PI;

/// Floor-to-ceiling broadband porous soffit / corner bass trap (~42 cm deep).
pub const SOFFIT_MAT: Material =
    Material { name: "Soffit bass trap", alpha: [0.88, 0.98, 0.99, 0.97, 0.94, 0.90], scattering: 0.15 };

/// Standard 5 cm (2") porous mineral-wool / fiberglass acoustic panel.
pub const PANEL_5_MAT: Material =
    Material { name: "5 cm acoustic panel", alpha: [0.20, 0.55, 0.90, 0.98, 0.96, 0.94], scattering: 0.10 };

/// Standard 10 cm (4") broadband porous acoustic panel.
pub const PANEL_10_MAT: Material =
    Material { name: "10 cm acoustic panel", alpha: [0.48, 0.85, 0.99, 0.99, 0.97, 0.95], scattering: 0.10 };

/// Deep 15 cm (6") broadband / upper-bass porous acoustic panel.
pub const PANEL_15_MAT: Material =
    Material { name: "15 cm acoustic panel", alpha: [0.72, 0.95, 0.99, 0.99, 0.97, 0.95], scattering: 0.10 };

/// Wall-flush tolerance (m): a treatment face within this distance of a wall counts as mounted on it.
pub(crate) const WALL_FLUSH_M: f64 = 0.035;
/// Nominal ear-height centre for wall-hung acoustic panels, m.
const PANEL_CENTER_Z_M: f64 = 1.10;

/// Where a treatment piece sits relative to the room boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreatmentZone {
    Corner,
    Wall,
    Freestanding,
}

/// Octave-band material for a treatment [`ObjectKind`], or `None` for non-treatment objects.
pub const fn material_for(kind: ObjectKind) -> Option<&'static Material> {
    match kind {
        ObjectKind::Soffit => Some(&SOFFIT_MAT),
        ObjectKind::Panel5 => Some(&PANEL_5_MAT),
        ObjectKind::Panel10 => Some(&PANEL_10_MAT),
        ObjectKind::Panel15 => Some(&PANEL_15_MAT),
        _ => None,
    }
}

/// Vertical `[lo_z, hi_z]` bounds of a treatment object inside a room with ceiling `max_h`, m.
pub fn z_bounds(kind: ObjectKind, height_m: f64, max_h: f64) -> (f64, f64) {
    let ceil = (max_h - 0.02).max(0.10);
    let h = height_m.clamp(0.10, ceil);
    if kind.is_wall_panel() {
        let lo = (PANEL_CENTER_Z_M - 0.5 * h).clamp(0.0, (ceil - h).max(0.0));
        (lo, (lo + h).min(ceil))
    } else {
        (0.0, h)
    }
}

/// 3D bounding box `(lo, hi)` of a treatment object in `room`.
pub fn treatment_box(room: RoomDims, o: &RoomObject) -> ([f64; 3], [f64; 3]) {
    let c = o.clamped(room);
    let max_h = room.min_ceiling_over_rect(c.x, c.y, c.x + c.w, c.y + c.d);
    let (lo_z, hi_z) = z_bounds(c.kind, c.height(), max_h);
    ([c.x, c.y, lo_z], [c.x + c.w, c.y + c.d, hi_z])
}

/// Which outer/inner wall sides `[left, right, front, back]` the box `[lo, hi]` touches flush.
pub fn flush_walls(room: RoomDims, lo: [f64; 3], hi: [f64; 3]) -> [bool; 4] {
    let mut touched = [false; 4];
    // Things are only mounted on walls that run along `x` or `y` (not a bay's angled panes).
    for seg in room.wall_segments().into_iter().filter(|s| s.is_axis()) {
        let (s_lo, s_hi) = seg.span();
        match seg.side {
            SlopeWall::Left => {
                if (lo[0] - seg.coord()).abs() <= WALL_FLUSH_M && hi[1] > s_lo + 0.01 && lo[1] < s_hi - 0.01 {
                    touched[0] = true;
                }
            }
            SlopeWall::Right => {
                if (hi[0] - seg.coord()).abs() <= WALL_FLUSH_M && hi[1] > s_lo + 0.01 && lo[1] < s_hi - 0.01 {
                    touched[1] = true;
                }
            }
            SlopeWall::Front => {
                if (lo[1] - seg.coord()).abs() <= WALL_FLUSH_M && hi[0] > s_lo + 0.01 && lo[0] < s_hi - 0.01 {
                    touched[2] = true;
                }
            }
            SlopeWall::Back => {
                if (hi[1] - seg.coord()).abs() <= WALL_FLUSH_M && hi[0] > s_lo + 0.01 && lo[0] < s_hi - 0.01 {
                    touched[3] = true;
                }
            }
        }
    }
    touched
}

/// `(exposed_room_area_m2, covered_wall_area_m2)` of a box `[lo, hi]` inside `room`.
pub fn exposed_and_covered_areas(room: RoomDims, lo: [f64; 3], hi: [f64; 3]) -> (f64, f64) {
    let w = (hi[0] - lo[0]).max(0.0);
    let d = (hi[1] - lo[1]).max(0.0);
    let h = (hi[2] - lo[2]).max(0.0);
    let flush = flush_walls(room, lo, hi);
    let ceil = room.min_ceiling_over_rect(lo[0], lo[1], hi[0], hi[1]);
    let mut exposed = 0.0;
    let mut covered_wall = 0.0;
    // Left / Right vertical faces (area d * h)
    for is_flush in [flush[0], flush[1]] {
        if is_flush {
            covered_wall += d * h;
        } else {
            exposed += d * h;
        }
    }
    // Front / Back vertical faces (area w * h)
    for is_flush in [flush[2], flush[3]] {
        if is_flush {
            covered_wall += w * h;
        } else {
            exposed += w * h;
        }
    }
    // Top face (unless flush with ceiling)
    if hi[2] < ceil - 0.04 {
        exposed += w * d;
    }
    // Bottom face (only if elevated off the floor)
    if lo[2] > 0.01 {
        exposed += w * d;
    }
    (exposed, covered_wall)
}

/// Classify whether a treatment piece sits in a corner (two perpendicular walls), along a wall,
/// or freestanding in the room.
pub fn placement_zone(room: RoomDims, o: &RoomObject) -> TreatmentZone {
    let (lo, hi) = treatment_box(room, o);
    let [l, r, f, b] = flush_walls(room, lo, hi);
    let has_x = l || r;
    let has_y = f || b;
    if has_x && has_y {
        TreatmentZone::Corner
    } else if has_x || has_y {
        TreatmentZone::Wall
    } else {
        TreatmentZone::Freestanding
    }
}

/// Continuous low-frequency absorption coefficient `α(f)` (0..1) for a porous treatment piece,
/// scaling with its physical thickness when resized by the user.
pub fn lf_alpha(o: &RoomObject, f_hz: f64) -> f64 {
    if !f_hz.is_finite() || f_hz <= 0.0 || !o.kind.is_treatment() {
        return 0.0;
    }
    let (f0_nom, p, a_max, nom_thick, actual_thick) = match o.kind {
        ObjectKind::Panel5 => (235.0, 2.0, 0.98, 0.05, o.w.min(o.d).max(0.02)),
        ObjectKind::Panel10 => (128.0, 2.0, 0.99, 0.10, o.w.min(o.d).max(0.02)),
        ObjectKind::Panel15 => (80.0, 2.0, 0.99, 0.15, o.w.min(o.d).max(0.02)),
        ObjectKind::Soffit => (48.0, 1.6, 0.99, 0.42, (o.w.max(0.1) * o.d.max(0.1)).sqrt()),
        _ => return 0.0,
    };
    let f0 = f0_nom * (nom_thick / actual_thick).clamp(0.45, 2.2);
    let r = (f_hz / f0).powf(p);
    (a_max * r / (1.0 + r)).clamp(0.0, 0.99)
}

fn axis_nodes(extent_m: f64) -> &'static [f64] {
    if extent_m < 0.25 {
        &[0.5]
    } else if extent_m < 1.5 {
        &[1.0 / 6.0, 0.5, 5.0 / 6.0]
    } else {
        &[0.125, 0.375, 0.625, 0.875]
    }
}

/// Apply Morse & Ingard first-order modal perturbation damping from every active acoustic
/// treatment component in `objects` directly onto `model`'s room modes.
///
/// Each active treatment at position `p_t` with exposed area `S_t` adds
/// `Δδ_m = (c / (16 V)) · S_t · α_t(f_m) · <ψ_m(p_t)²> / Λ_m` (Morse & Ingard §9.5 with
/// Sabine random-incidence admittance `α ≈ 8ξ`), so corner soffit traps sit in every mode's
/// pressure antinode and strongly damp bass ringing, whereas thin 5 cm panels barely affect
/// deep modes and act primarily in the upper bass / midrange.
///
/// Doors and windows on a wall, and a bay's glass panes, count the same way, with their
/// absorption above the wall they replace ([`crate::openings::opening_lf_alpha`]): little for a
/// closed door, a lot for an open one, some for single glazing.
pub fn apply_modal_damping(model: &mut ModalModel, objects: &[RoomObject]) {
    let room = model.room;
    enum Absorber<'a> {
        Object(&'a RoomObject),
        Bay(crate::room::Bay),
    }
    // Every absorber as (exposed area, tensor-product quadrature points, the object or bay glass).
    let absorbers: Vec<(f64, Vec<Point3>, Absorber<'_>)> = objects
        .iter()
        .filter(|o| !o.disabled)
        .filter_map(|o| {
            let (lo, hi) =
                if o.kind.is_treatment() { treatment_box(room, o) } else { crate::openings::opening_box(room, o)? };
            // Tensor-product midpoint quadrature across the box: exact cosine-squared integration
            // for low-order modes without nodal blind spots on tall wall panels or soffit traps.
            let (us, vs, ws) = (axis_nodes(hi[0] - lo[0]), axis_nodes(hi[1] - lo[1]), axis_nodes(hi[2] - lo[2]));
            let mut samples = Vec::with_capacity(us.len() * vs.len() * ws.len());
            for &u in us {
                for &v in vs {
                    for &w in ws {
                        samples.push(Point3::new(
                            lo[0] + u * (hi[0] - lo[0]),
                            lo[1] + v * (hi[1] - lo[1]),
                            lo[2] + w * (hi[2] - lo[2]),
                        ));
                    }
                }
            }
            Some((exposed_and_covered_areas(room, lo, hi).0, samples, Absorber::Object(o)))
        })
        // Every bay's glass panes, sampled across width and height 2 cm into the room.
        .chain(room.wall_segments().into_iter().filter(|s| s.bay).filter_map(|s| {
            let (mx, my) = (0.5 * (s.x0 + s.x1), 0.5 * (s.y0 + s.y1));
            let b = room.bay_for_point(mx, my)?;
            let (z0, z1) = crate::openings::bay_glass_z(room, mx, my)?;
            let (ts, zs) = (axis_nodes(s.len()), axis_nodes(z1 - z0));
            let mut samples = Vec::with_capacity(ts.len() * zs.len());
            for &t in ts {
                for &z in zs {
                    let (x, y) = (s.x0 + t * (s.x1 - s.x0), s.y0 + t * (s.y1 - s.y0));
                    samples.push(Point3::new(x + 0.02 * s.normal[0], y + 0.02 * s.normal[1], z0 + z * (z1 - z0)));
                }
            }
            Some((s.len() * (z1 - z0), samples, Absorber::Bay(b)))
        }))
        .collect();
    if absorbers.is_empty() || model.modes.is_empty() {
        return;
    }
    let vol = room.volume().max(1.0);
    let coeff = model.c / (16.0 * vol);
    let n_modes = model.modes.len();
    let mut shapes = vec![0.0; n_modes];
    let mut delta_add = vec![0.0; n_modes];

    for (s_eff, samples, abs) in absorbers {
        if s_eff <= 1e-4 {
            continue;
        }
        let mut psi2_avg = vec![0.0; n_modes];
        let inv_n = 1.0 / samples.len().max(1) as f64;
        for sp in samples {
            let p = room.clamp(sp, 0.01);
            model.shapes_into(&p, &mut shapes);
            for (acc, &v) in psi2_avg.iter_mut().zip(&shapes) {
                *acc += inv_n * v * v;
            }
        }
        for (mi, m) in model.modes.iter().enumerate() {
            if m.omega <= 1e-6 {
                continue;
            }
            let f_m = m.omega / (2.0 * PI);
            let alpha = match abs {
                Absorber::Object(o) if o.kind.is_treatment() => lf_alpha(o, f_m),
                Absorber::Object(o) => crate::openings::opening_lf_alpha(o, f_m),
                Absorber::Bay(b) => crate::openings::bay_lf_alpha(&b, f_m),
            };
            if alpha <= 0.0 {
                continue;
            }
            let coupling = (psi2_avg[mi] / m.lambda.max(1e-6)).min(8.0);
            delta_add[mi] += coeff * s_eff * alpha * coupling;
        }
    }

    for (m, add) in model.modes.iter_mut().zip(delta_add) {
        if m.omega <= 1e-6 || add <= 0.0 {
            continue;
        }
        let max_delta = (6.91_f64 / 0.10).min(0.45 * m.omega);
        m.delta = (m.delta + add).min(max_delta.max(m.delta));
    }
}

/// Effective low-frequency RT60 after treatment damping, s.
/// Equals `model.rt60_s` exactly when no active treatment is present, and scales smoothly down as
/// bass traps increase modal damping over 40–160 Hz.
pub fn effective_lf_rt60(model: &ModalModel) -> f64 {
    let delta0 = 6.91 / model.rt60_s.max(0.05);
    let mut ratio_sum = 0.0;
    let mut count = 0usize;
    for m in &model.modes {
        let f = m.omega / (2.0 * PI);
        if (40.0..=160.0).contains(&f) && m.delta > 1e-6 {
            let base_delta = delta0 * m.damp_factor;
            ratio_sum += (base_delta / m.delta).clamp(0.1, 1.0);
            count += 1;
        }
    }
    if count > 0 {
        (model.rt60_s * (ratio_sum / count as f64)).clamp(0.10, 2.0)
    } else {
        model.rt60_s
    }
}

/// Return the index into `objects` of an active acoustic treatment component covering the wall
/// first-reflection point `(x, y, z)` on `wall` at line coordinate `coord`, if any.
pub fn covers_wall_reflection(
    room: RoomDims,
    objects: &[RoomObject],
    wall: Wall,
    coord: f64,
    x: f64,
    y: f64,
    z: f64,
) -> Option<usize> {
    for (idx, o) in objects.iter().enumerate() {
        if o.disabled || !o.kind.is_treatment() {
            continue;
        }
        let (lo, hi) = treatment_box(room, o);
        if z < lo[2] - 0.05 || z > hi[2] + 0.05 {
            continue;
        }
        let touches_wall = match wall {
            Wall::Left => (lo[0] - coord).abs() <= WALL_FLUSH_M,
            Wall::Right => (hi[0] - coord).abs() <= WALL_FLUSH_M,
            Wall::Front => (lo[1] - coord).abs() <= WALL_FLUSH_M,
            Wall::Back => (hi[1] - coord).abs() <= WALL_FLUSH_M,
        };
        if !touches_wall {
            continue;
        }
        let covers_along = match wall {
            Wall::Left | Wall::Right => y >= lo[1] - 0.02 && y <= hi[1] + 0.02,
            Wall::Front | Wall::Back => x >= lo[0] - 0.02 && x <= hi[0] + 0.02,
        };
        if covers_along {
            return Some(idx);
        }
    }
    None
}

/// Smart initial placement for a new treatment object:
/// - `Soffit` fills unoccupied room corners first (maximum modal damping).
/// - `Panel5`/`Panel10`/`Panel15` target untreated side-wall first-reflection points first,
///   auto-oriented flush against the wall (`(thick, span)` on Left/Right, `(span, thick)` on Front/Back).
pub fn new_treatment_object(
    room: RoomDims,
    kind: ObjectKind,
    reflections: &[crate::planner::Reflection],
    existing: &[RoomObject],
    speakers: &[crate::planner::PlannedSpeaker],
    seats: &[Point3],
) -> RoomObject {
    let (def_w, def_d) = kind.default_size();
    let clearance = |o: &RoomObject| -> f64 {
        let mut m = seats.iter().fold(f64::INFINITY, |m, p| m.min(o.gap(p.x, p.y) - 0.25));
        for sp in speakers {
            m = m.min(o.gap(sp.pos.x, sp.pos.y) - 0.15);
        }
        let (cx, cy) = o.centre();
        for other in existing.iter().filter(|e| e.blocks_speakers()) {
            let (ox, oy) = other.centre();
            let sep_x = (cx - ox).abs() - 0.5 * (o.w + other.w);
            let sep_y = (cy - oy).abs() - 0.5 * (o.d + other.d);
            m = m.min(sep_x.max(sep_y));
        }
        m
    };

    let mut candidates: Vec<RoomObject> = Vec::new();
    if kind == ObjectKind::Soffit {
        let (w, d) = (def_w.min(room.width), def_d.min(room.length));
        for (x, y) in [
            (0.0, 0.0),
            (room.width - w, 0.0),
            (0.0, room.length - d),
            (room.width - w, room.length - d),
            (0.5 * (room.width - w), 0.0),
            (0.5 * (room.width - w), room.length - d),
            (0.0, 0.5 * (room.length - d)),
            (room.width - w, 0.5 * (room.length - d)),
        ] {
            candidates.push(RoomObject::sized(kind, x, y, w, d).clamped(room));
        }
    } else {
        let span = def_w.max(def_d);
        let thick = def_w.min(def_d);
        // 1. Prioritize untreated first-reflection points on the walls.
        for r in reflections.iter().filter(|r| !r.treated) {
            let (x, y, w, d) = match r.wall {
                Wall::Left => (r.x, r.y - 0.5 * span, thick, span),
                Wall::Right => (r.x - thick, r.y - 0.5 * span, thick, span),
                Wall::Front => (r.x - 0.5 * span, r.y, span, thick),
                Wall::Back => (r.x - 0.5 * span, r.y - thick, span, thick),
            };
            candidates.push(RoomObject::sized(kind, x, y, w, d).clamped(room));
        }
        // 2. Fallback: evenly distributed wall-flush slots on side, back, and front walls.
        for frac in [0.35, 0.65, 0.50, 0.20, 0.80] {
            let y_side = (frac * room.length - 0.5 * span).clamp(0.0, (room.length - span).max(0.0));
            let x_end = (frac * room.width - 0.5 * span).clamp(0.0, (room.width - span).max(0.0));
            candidates.push(RoomObject::sized(kind, 0.0, y_side, thick, span).clamped(room));
            candidates.push(RoomObject::sized(kind, (room.width - thick).max(0.0), y_side, thick, span).clamped(room));
            candidates.push(RoomObject::sized(kind, x_end, (room.length - thick).max(0.0), span, thick).clamped(room));
            candidates.push(RoomObject::sized(kind, x_end, 0.0, span, thick).clamped(room));
        }
    }

    candidates
        .iter()
        .copied()
        .find(|c| clearance(c) >= -0.01)
        .or_else(|| candidates.into_iter().max_by(|a, b| clearance(a).total_cmp(&clearance(b))))
        .unwrap_or_else(|| RoomObject::new(kind, 0.5 * room.width, 0.5 * room.length).clamped(room))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::{simulate, SimOptions};
    use crate::planner::{analyze, Layout, LayoutPreset, Liveliness};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn lf_alpha_is_monotonic_in_thickness_and_frequency() {
        let p5 = RoomObject::new(ObjectKind::Panel5, 1.0, 1.0);
        let p10 = RoomObject::new(ObjectKind::Panel10, 1.0, 1.0);
        let p15 = RoomObject::new(ObjectKind::Panel15, 1.0, 1.0);
        let sof = RoomObject::new(ObjectKind::Soffit, 0.21, 0.21);
        for f in [30.0, 50.0, 80.0, 125.0, 200.0] {
            let (a5, a10, a15, asof) = (lf_alpha(&p5, f), lf_alpha(&p10, f), lf_alpha(&p15, f), lf_alpha(&sof, f));
            assert!(a5 < a10 && a10 < a15 && a15 < asof, "f={f}: {a5:.3} {a10:.3} {a15:.3} {asof:.3}");
        }
        assert!(lf_alpha(&sof, 30.0) < lf_alpha(&sof, 125.0));
    }

    #[test]
    fn corner_soffits_damp_bass_modes_more_than_thin_panels_and_respect_disabled() {
        let mut base = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        base.rt60_s = Liveliness::Bare.rt60_s();
        let a_base = analyze(&base);

        // Add 4 corner soffit traps via smart placement -> should fill all 4 corners.
        let mut with_soffits = base.clone();
        for _ in 0..4 {
            let s = with_soffits.new_object(ObjectKind::Soffit);
            assert_eq!(placement_zone(with_soffits.room, &s), TreatmentZone::Corner);
            with_soffits.objects.push(s);
        }
        let a_sof = analyze(&with_soffits);

        // Add 4 thin 5 cm panels on walls.
        let mut with_p5 = base.clone();
        for _ in 0..4 {
            let p = with_p5.new_object(ObjectKind::Panel5);
            with_p5.objects.push(p);
        }
        let a_p5 = analyze(&with_p5);

        // Lowest mode T60 must drop meaningfully with 4 corner soffits (Morse & Ingard c/(16V)),
        // and far more than with 5 cm panels.
        let t_base = a_base.modes[0].t60_s;
        let t_sof = a_sof.modes[0].t60_s;
        let t_p5 = a_p5.modes[0].t60_s;
        assert!(t_sof < t_base * 0.85, "soffit T60 {t_sof:.3} vs base {t_base:.3}");
        assert!(t_sof < t_p5 - 0.15, "soffit {t_sof:.3} vs 5 cm panel {t_p5:.3}");

        // Disabling all soffits restores the baseline modes and curve exactly.
        for o in &mut with_soffits.objects {
            o.disabled = true;
        }
        let a_off = analyze(&with_soffits);
        assert!((a_off.modes[0].t60_s - t_base).abs() < 1e-9);
        assert!((a_off.scores.rough_db - a_base.scores.rough_db).abs() < 1e-9);
    }

    #[test]
    fn uniform_wall_coverage_matches_sabine_damping_and_axial_ratio() {
        use crate::room::ModalModel;
        let l = 2.4;
        let room = RoomDims::new(l, l, l);
        let mut model = ModalModel::new(room, 260.0, 100.0, crate::SPEED_OF_SOUND);
        let base_deltas: Vec<f64> = model.modes.iter().map(|m| m.delta).collect();
        // Cover all 4 vertical walls with full-width, full-height 5 cm panels (l = 2.4 m fits within
        // OBJECT_HEIGHT_RANGE_M so panels span the full wall height without artificial side seams).
        let t = 0.05;
        let mut objs = Vec::new();
        for &x in &[0.0, l - t] {
            let mut o = RoomObject::new(ObjectKind::Panel5, 0.0, 0.0);
            o.x = x;
            o.y = 0.0;
            o.w = t;
            o.d = l;
            o.h = l;
            objs.push(o);
        }
        for &y in &[0.0, l - t] {
            let mut o = RoomObject::new(ObjectKind::Panel5, 0.0, 0.0);
            o.x = 0.0;
            o.y = y;
            o.w = l;
            o.d = t;
            o.h = l;
            objs.push(o);
        }
        apply_modal_damping(&mut model, &objs);
        let s_walls: f64 = objs
            .iter()
            .map(|o| {
                let (lo, hi) = treatment_box(room, o);
                exposed_and_covered_areas(room, lo, hi).0
            })
            .sum();
        let vol = l * l * l;
        let sample_panel = &objs[0];
        let mut checked_oblique = 0;
        let mut checked_axial = 0;
        for (m, base_d) in model.modes.iter().zip(base_deltas) {
            let [nx, ny, nz_i] = m.n;
            let f_m = m.omega / (2.0 * PI);
            let alpha = lf_alpha(sample_panel, f_m);
            if alpha <= 0.05 {
                continue;
            }
            let d_add = m.delta - base_d;
            let exact_oblique = model.c * s_walls * alpha / (8.0 * vol);
            let order = nx.min(1) + ny.min(1) + nz_i.min(1);
            if order == 3 && nx <= 2 && ny <= 2 && nz_i <= 2 {
                // Oblique mode: <ψ²>/Λ = 2 on all 4 vertical walls -> Δδ = c S_walls α / (8 V).
                let ratio = d_add / exact_oblique;
                assert!(
                    (ratio - 1.0).abs() < 0.15,
                    "oblique ({nx},{ny},{nz_i}) f={f_m:.1} d_add={d_add:.3} exact={exact_oblique:.3} s_walls={s_walls:.3} alpha={alpha:.3} ratio={ratio:.3} (expected ~1.0, not 2.0)"
                );
                checked_oblique += 1;
            } else if order == 1 && nz_i == 0 && (nx == 1 || ny == 1) {
                // Horizontal axial mode (1,0,0) or (0,1,0): 2 end walls (<ψ²>/Λ = 2) + 2 side walls (= 1)
                // -> average factor = 1.5 vs 2.0 for oblique -> Δδ = 0.75 * exact_oblique.
                let ratio = d_add / (0.75 * exact_oblique);
                assert!((ratio - 1.0).abs() < 0.15, "axial ({nx},{ny},{nz_i}) ratio={ratio:.3} (expected ~1.0)");
                checked_axial += 1;
            }
        }
        assert!(checked_oblique > 0 && checked_axial > 0);
    }

    #[test]
    fn wall_panels_treat_first_reflections_and_3d_rt60_orders_by_thickness() {
        let mut base = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        base.rt60_s = Liveliness::Bare.rt60_s();
        let a0 = analyze(&base);
        let untreated_before = a0.reflections.iter().filter(|r| !r.treated).count();
        assert!(untreated_before >= 2);

        // Adding 2 10 cm panels auto-targets untreated side-wall first reflections and marks them treated.
        let mut with_panels = base.clone();
        for _ in 0..2 {
            let p = with_panels.new_object(ObjectKind::Panel10);
            with_panels.objects.push(p);
        }
        let a1 = analyze(&with_panels);
        let untreated_after = a1.reflections.iter().filter(|r| !r.treated).count();
        assert!(untreated_after < untreated_before, "before={untreated_before}, after={untreated_after}");

        // 3D Eyring 125 Hz RT60 drops monotonically: Bare > 4×5cm > 4×10cm > 4×15cm > 4×Soffit.
        let run_125 = |kind: Option<ObjectKind>| {
            let mut l = base.clone();
            if let Some(k) = kind {
                for _ in 0..4 {
                    let o = l.new_object(k);
                    l.objects.push(o);
                }
            }
            simulate(&l, &SimOptions { rays: 2000, ..SimOptions::default() }, &AtomicBool::new(false)).unwrap().eyring
                [0]
        };
        let rt_bare = run_125(None);
        let rt_5 = run_125(Some(ObjectKind::Panel5));
        let rt_10 = run_125(Some(ObjectKind::Panel10));
        let rt_15 = run_125(Some(ObjectKind::Panel15));
        let rt_sof = run_125(Some(ObjectKind::Soffit));
        assert!(
            rt_bare > rt_5 && rt_5 > rt_10 && rt_10 > rt_15 && rt_15 > rt_sof,
            "125 Hz Eyring RT60: bare={rt_bare:.3} 5cm={rt_5:.3} 10cm={rt_10:.3} 15cm={rt_15:.3} soffit={rt_sof:.3}"
        );
    }
}
