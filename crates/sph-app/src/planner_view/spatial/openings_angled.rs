//! 3D mesh builders for doors, windows, and wall openings mounted on custom angled walls.

use super::mesh::{rgb, Block, Mesh, MAT_DRAPE, MAT_GLASS, MAT_METAL, MAT_WOOD};
use super::openings::{door_swing_arc, wooden_door_slab};
use glam::{vec3, Vec3};
use sph_core::openings::{
    angled_door_hinge_high, angled_opening_mount, angled_standing_mount, door_top, opening_top, same_wall_segment,
    window_z,
};
use sph_core::planner::{Drapes, ObjectKind, RoomObject};
use sph_core::room::{RoomDims, WallSegment};

/// Parametric through-wall cutout spans `(t0, t1, height_m, plain_opening)` along a solid custom
/// angled wall segment (`!seg.is_axis() && !seg.bay`) for active open doors and wall openings.
pub(super) fn angled_wall_door_cutouts(
    room: RoomDims,
    seg: WallSegment,
    objects: &[RoomObject],
) -> Vec<(f32, f32, f32, bool)> {
    if seg.is_axis() || seg.bay {
        return Vec::new();
    }
    let seg_len = seg.len();
    if seg_len < 1e-4 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for o in objects {
        if o.disabled {
            continue;
        }
        let plain = match o.kind {
            ObjectKind::Door if o.open => false,
            ObjectKind::Opening => true,
            _ => continue,
        };
        let Some(mount) = angled_opening_mount(room, o) else { continue };
        if !same_wall_segment(mount.seg, seg) {
            continue;
        }
        let c = o.clamped(room);
        let h = if plain { opening_top(room, &c) } else { door_top(room, &c) } as f32;
        let t0 = (mount.s0 / seg_len).clamp(0.0, 1.0) as f32;
        let t1 = (mount.s1 / seg_len).clamp(0.0, 1.0) as f32;
        if t1 - t0 > 1e-4 && h > 0.2 {
            out.push((t0, t1, h, plain));
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

/// Render a rotated [`ObjectKind::Door`] in 3D/Side view (swing arc(s) on the floor, plus closed
/// wooden door panel(s) or open standing single-door wooden leaf when mounted on an angled wall).
pub(super) fn angled_door(m: &mut Mesh, o: &RoomObject, b: Block, color: Option<Vec3>) -> Block {
    let arc_col = color.unwrap_or(rgb(if o.open { 0xd97706 } else { 0x8f6b48 }));
    let z_arc = 0.012;

    if let Some(mount) = angled_standing_mount(m.room, o) {
        let t = vec3(mount.tangent[0] as f32, mount.tangent[1] as f32, 0.0);
        let n = vec3(mount.normal[0] as f32, mount.normal[1] as f32, 0.0);
        let [p0x, p0y] = mount.point_at(mount.s0, 0.0);
        let [p1x, p1y] = mount.point_at(mount.s1, 0.0);
        let p0 = vec3(p0x as f32, p0y as f32, z_arc);
        let p1 = vec3(p1x as f32, p1y as f32, z_arc);
        let (w, d) = (mount.width as f32, mount.depth as f32);
        if o.double_door {
            let half = 0.5 * w;
            door_swing_arc(m, p0, t * half, n * half, arc_col, !o.open);
            door_swing_arc(m, p1, -t * half, n * half, arc_col, !o.open);
        } else if angled_door_hinge_high(&mount, o) {
            door_swing_arc(m, p1, -t * w, n * d, arc_col, !o.open);
        } else {
            door_swing_arc(m, p0, t * w, n * d, arc_col, !o.open);
        }
    } else {
        let origin = b.at(0.0, 0.0, 0.0).with_z(z_arc);
        door_swing_arc(m, origin, b.width, b.depth, arc_col, !o.open);
    }

    let mut select_block = Block { up: Vec3::Z * 0.014, ..b };

    if let Some(mount) = angled_opening_mount(m.room, o) {
        let top = door_top(m.room, &o.clamped(m.room)) as f32;
        let n = vec3(mount.normal[0] as f32, mount.normal[1] as f32, 0.0);
        let [pcx, pcy] = mount.patch_center;
        let pc = vec3(pcx as f32, pcy as f32, 0.0);

        if o.open {
            if !o.double_door {
                let leaf_t = 0.04_f32;
                let s_leaf = if angled_door_hinge_high(&mount, o) {
                    mount.s1 - 0.5 * f64::from(leaf_t)
                } else {
                    mount.s0 + 0.5 * f64::from(leaf_t)
                };
                let [lx, ly] = mount.point_at(s_leaf, 0.5 * mount.depth);
                let leaf = Block::oriented(vec3(lx as f32, ly as f32, 0.0), n, vec3(leaf_t, mount.depth as f32, top));
                wooden_door_slab(m, leaf, color, true);
                select_block = leaf;
            } else {
                let thresh = Block::oriented(pc, n, vec3(mount.width as f32, 0.02, 0.018));
                m.block_mat(thresh, arc_col, MAT_WOOD);
                select_block = Block::oriented(pc, n, vec3(mount.width as f32, 0.02, top));
            }
        } else {
            let panel = Block::oriented(pc, n, vec3(mount.width as f32, 0.035, top));
            let frame = panel.section([-0.04, 1.04], [-0.25, 1.25], [0.0, 1.02]);
            m.block_mat(frame, color.unwrap_or(rgb(0x8a613c)), MAT_WOOD);
            if o.double_door {
                let l = panel.section([0.0, 0.492], [0.0, 1.0], [0.0, 1.0]);
                let r = panel.section([0.508, 1.0], [0.0, 1.0], [0.0, 1.0]);
                wooden_door_slab(m, l, color, true);
                wooden_door_slab(m, r, color, false);
            } else {
                let handle_near_hi = !angled_door_hinge_high(&mount, o);
                wooden_door_slab(m, panel, color, handle_near_hi);
            }
            select_block = panel;
        }
    }
    select_block
}

/// Render a rotated [`ObjectKind::Window`] in 3D/Side view: framed architectural glass, interior
/// sill ledge, center mullion, metallic curtain rod, and twin pleated drapes aligned to the angled wall.
pub(super) fn angled_window(m: &mut Mesh, o: &RoomObject, color: Option<Vec3>) -> Block {
    let (z0, z1) = window_z(m.room, o);
    let (z0f, hf) = (z0 as f32, (z1 - z0).max(0.05) as f32);
    let pane = if let Some(mount) = angled_opening_mount(m.room, o) {
        let n = vec3(mount.normal[0] as f32, mount.normal[1] as f32, 0.0);
        let [pcx, pcy] = mount.patch_center;
        Block::oriented(vec3(pcx as f32, pcy as f32, z0f), n, vec3(mount.width as f32, 0.02, hf))
    } else {
        let (cx, cy) = o.centre();
        let (s, c) = (o.yaw_rad() as f32).sin_cos();
        let (span, forward) = if o.w >= o.d { (o.w as f32, vec3(-s, c, 0.0)) } else { (o.d as f32, vec3(c, s, 0.0)) };
        Block::oriented(vec3(cx as f32, cy as f32, z0f), forward, vec3(span, 0.02, hf))
    };
    let span_m = pane.width.length();
    let frame_col = rgb(0xdde4ec);
    let sill_col = rgb(0xcbd5e1);

    // Outer casing frame + interior sill ledge (projecting inward into the room).
    m.block_mat(pane.section([-0.03, 1.03], [-0.20, 1.20], [-0.03, 1.03]), frame_col, MAT_WOOD);
    if z0 > 0.05 {
        m.block_mat(pane.section([-0.05, 1.05], [-0.20, 2.20], [-0.04, 0.01]), sill_col, MAT_WOOD);
    }

    // Glazed pane.
    let glass_col = color.unwrap_or(rgb(if o.window.double { 0x62addf } else { 0x8bcaf0 }));
    m.block_mat(pane.section([0.02, 0.98], [-0.30, 1.30], [0.02, 0.98]), glass_col, MAT_GLASS);

    if span_m > 0.85 {
        m.block_mat(pane.section([0.485, 0.515], [-0.42, 1.42], [0.02, 0.98]), frame_col * 0.94, MAT_WOOD);
    }

    // Metallic curtain rod + two distinct pleated drapes on the room side.
    if o.window.drapes != Drapes::None {
        m.block_mat(pane.section([-0.08, 1.08], [1.05, 2.35], [1.03, 1.055]), rgb(0x526074), MAT_METAL);
        let drape = color.unwrap_or(rgb(if o.window.drapes == Drapes::Heavy { 0x76688c } else { 0xa8a1bc }));
        let spans: &[(f32, f32)] =
            if o.window.drapes_closed { &[(0.0, 0.486), (0.514, 1.0)] } else { &[(0.0, 0.21), (0.79, 1.0)] };
        for &(u0, u1) in spans {
            m.block_mat(pane.section([u0, u1], [1.05, 2.25], [-0.03, 1.03]), drape, MAT_DRAPE);
        }
    }
    pane
}
