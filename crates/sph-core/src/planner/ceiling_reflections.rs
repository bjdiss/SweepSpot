//! First-order ceiling reflections and ceiling-panel underside bounces.

use super::reflections::{bounce_blocked, objects_blocking_segment, taker_material, DirectObstacle};
use super::{CeilingReflection, PlannedSpeaker, RoomObject, SPEED_OF_SOUND};
use crate::room::{Point3, RoomDims};

/// The first reflection of a speaker at `s`, heard at `seat`, off the underside of the ceiling
/// panel that takes up the space `ob`, as the 3D simulation finds it ([`crate::acoustics`]): the
/// panel's object, the bounce point and the length of the path. `None` when the bounce misses
/// the underside or something else is in the way.
fn ceiling_panel_bounce(
    room: RoomDims,
    ob: &DirectObstacle,
    s: Point3,
    seat: Point3,
    obstacles: &[DirectObstacle],
) -> Option<(usize, Point3, f64)> {
    let r = [seat.x, seat.y, seat.z];
    let (image, p) = crate::acoustics::obb_face_bounce([s.x, s.y, s.z], r, ob.lo, ob.hi, ob.yaw_rad, 2, false)?;
    let point = Point3::new(p[0], p[1], p[2]);
    if bounce_blocked(room, s, point, seat, obstacles, ob.object) {
        return None;
    }
    Some((ob.object, point, Point3::new(image[0], image[1], image[2]).dist(&seat)))
}

/// Where each main speaker's sound bounces off the ceiling on its way to the ears, and whether a
/// ceiling panel hangs there: the mirror image of the tweeter in each ceiling facet (one for a
/// flat or slanted ceiling, several for a gable), as the 3D simulation does it
/// ([`crate::acoustics`]), kept where the bounce point is on the ceiling. Skips bounces with
/// either leg blocked in plan by an inner room wall (L/U cutout). The faces above a bay's
/// opening are not included.
///
/// Where a ceiling panel hangs over that point or stands in a leg of the path, the sound bounces
/// off a panel's underside instead: the reflection is then the one off that underside
/// ([`ceiling_panel_bounce`]), if there is one. If there is none, the reflection stays at the
/// ceiling's point and the panel over the point or in the leg takes it
/// ([`CeilingReflection::through`]), the rule a wall panel in a leg of a wall reflection follows.
///
/// A reflection that a panel takes is treated only if that panel's own material
/// ([`taker_material`], with the panel types `types`) absorbs enough there
/// ([`crate::acoustics::treats_reflection`]).
pub(super) fn compute_ceiling_reflections(
    room: RoomDims,
    seat: Point3,
    speakers: &[PlannedSpeaker],
    objects: &[RoomObject],
    types: &[crate::panel_type::PanelType],
    obstacles: &[DirectObstacle],
) -> Vec<CeilingReflection> {
    let planes = room.ceiling_planes();
    let shape = crate::room::RoomShape::new(room);
    let r = [seat.x, seat.y, seat.z];
    // The space each active ceiling panel takes up.
    let hung: Vec<DirectObstacle> =
        obstacles.iter().filter(|ob| objects.get(ob.object).is_some_and(|o| o.is_ceiling_panel())).copied().collect();
    // The face of each active ceiling panel, worked out once for all the speakers and planes.
    let faces = crate::treatment::ceiling_panel_faces(room, objects);
    let mut out = Vec::new();
    for (idx, sp) in speakers.iter().enumerate().filter(|(_, sp)| sp.is_active_main()) {
        let s = [sp.pos.x, sp.pos.y, sp.pos.z];
        // The panels whose underside already has a reflection of this speaker.
        let mut used: Vec<usize> = Vec::new();
        for pl in &planes {
            if pl.signed_dist(s) <= 1e-6 || pl.signed_dist(r) <= 1e-6 {
                continue;
            }
            let image = pl.reflect_point(s);
            let to_seat = [r[0] - image[0], r[1] - image[1], r[2] - image[2]];
            let denom = pl.normal[0] * to_seat[0] + pl.normal[1] * to_seat[1] + pl.normal[2] * to_seat[2];
            if denom.abs() < 1e-9 {
                continue;
            }
            let t = -pl.signed_dist(image) / denom;
            if !(0.0..=1.0).contains(&t) {
                continue;
            }
            let p = [image[0] + t * to_seat[0], image[1] + t * to_seat[1], image[2] + t * to_seat[2]];
            if !shape.on_ceiling(&planes, p)
                || room.segment_blocked_2d(s[0], s[1], p[0], p[1])
                || room.segment_blocked_2d(p[0], p[1], r[0], r[1])
            {
                continue;
            }
            let path = (to_seat[0] * to_seat[0] + to_seat[1] * to_seat[1] + to_seat[2] * to_seat[2]).sqrt();
            let covering = crate::treatment::ceiling_face_over(&faces, p[0], p[1]);
            // Off the underside of a panel, where the simulation has it, when a panel is over
            // the point or in the way of the path to it: the panel over the point first.
            let on_ceiling = Point3::new(p[0], p[1], p[2]);
            let headers = room.bay_headers();
            if headers.iter().any(|&(seg, h)| {
                let hit = |a: Point3, b: Point3| {
                    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
                    let denom = seg.normal[0] * dx + seg.normal[1] * dy;
                    if denom.abs() <= 1e-12 {
                        return false;
                    }
                    let t = -seg.signed_dist(a.x, a.y) / denom;
                    (1e-6..(1.0 - 1e-6)).contains(&t)
                        && seg.covers(a.x + t * dx, a.y + t * dy, 1e-5)
                        && a.z + t * dz >= h - 1e-5
                };
                hit(sp.pos, on_ceiling) || hit(on_ceiling, seat)
            }) {
                continue;
            }
            let solid_blocked = objects_blocking_segment(sp.pos, on_ceiling, obstacles, None)
                .chain(objects_blocking_segment(on_ceiling, seat, obstacles, None))
                .any(|k| !objects.get(k).is_some_and(|o| !o.disabled && o.is_ceiling_panel()));
            if solid_blocked {
                continue;
            }
            let in_leg = objects_blocking_segment(sp.pos, on_ceiling, &hung, None)
                .chain(objects_blocking_segment(on_ceiling, seat, &hung, None))
                .find(|&k| Some(k) != covering);
            let taken = covering.is_some() || in_leg.is_some();
            let off_panel = taken
                .then(|| {
                    let rest = hung.iter().filter(|ob| Some(ob.object) != covering);
                    hung.iter()
                        .filter(|ob| Some(ob.object) == covering)
                        .chain(rest)
                        .filter(|ob| !used.contains(&ob.object))
                        .find_map(|ob| ceiling_panel_bounce(room, ob, sp.pos, seat, obstacles))
                })
                .flatten();
            let (p, path, panel) = match off_panel {
                Some((k, point, path)) => {
                    used.push(k);
                    ([point.x, point.y, point.z], path, Some(k))
                }
                None => (p, path, None),
            };
            // A panel in a leg with no bounce off an underside takes the reflection all the
            // same, as a wall panel does: the simulation has no reflection there at all.
            let through = if panel.is_none() { in_leg } else { None };
            // The panel the sound meets: the one whose underside it bounces off, else the one
            // over the ceiling's point, else the one in a leg of the path.
            let taker = panel.or(covering).or(through);
            let treated = taker
                .is_some_and(|k| crate::acoustics::treats_reflection(taker_material(room, &objects[k], types).alpha));
            let extra_m = (path - sp.pos.dist(&seat)).max(0.0);
            out.push(CeilingReflection {
                speaker: idx,
                x: p[0],
                y: p[1],
                z: p[2],
                panel,
                through,
                extra_m,
                delay_ms: extra_m / SPEED_OF_SOUND * 1000.0,
                covered: taker.is_some(),
                treated,
            });
        }
    }
    out
}
