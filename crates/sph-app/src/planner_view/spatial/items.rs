//! 3D mesh builders for room contents: furniture, acoustic treatments, speakers, subwoofers, and seats.

use super::mesh::{point, rgb, Block, Mesh, MAT_ACOUSTIC, MAT_CABINET, MAT_FABRIC, MAT_METAL, MAT_RUG, MAT_WOOD};
use super::openings;
use glam::{vec3, Vec3};
use sph_core::mounting::mounting;
use sph_core::planner::{Layout, ObjectKind, PlannedSpeaker, RoomObject, Wall, MAIN_WIDTH_M, SEAT_PITCH_M};

fn sofa(m: &mut Mesh, b: Block, count: usize, base: Vec3) {
    let dark = base * 0.72;
    let full = [0., 1.];
    for x in [0.06, 0.88] {
        for y in [0.06, 0.84] {
            m.block_mat(b.section([x, x + 0.06], [y, y + 0.09], [0., 0.18]), rgb(0x523d2c), MAT_WOOD);
        }
    }
    m.block_mat(b.section([0.002, 0.998], [0.003, 0.997], [0.15, 0.42]), dark, MAT_FABRIC);
    for x in [0., 0.92] {
        m.block_mat(b.section([x, x + 0.08], full, [0.26, 0.76]), base, MAT_FABRIC);
    }
    let w = 0.84 / count as f32;
    for i in 0..count {
        let start = 0.08 + i as f32 * w;
        let x = [start + 0.004, start + w - 0.004];
        m.block_mat(b.section(x, [0.16, 0.99], [0.41, 0.62]), base * 1.12, MAT_FABRIC);
        m.block_mat(b.section(x, [0.01, 0.22], [0.30, 1.]), base * 1.03, MAT_FABRIC);
    }
}

fn object(m: &mut Mesh, o: &RoomObject, color: Option<Vec3>) -> Block {
    let o = o.clamped(m.room);
    let [x, y, w, d] = [o.x, o.y, o.w, o.d].map(|v| v as f32);
    let top = (m.room.min_ceiling_over_rect(o.x, o.y, o.x + o.w, o.y + o.d) - 0.05).max(0.05);
    let h = o.height().min(top) as f32;
    let b = Block::aligned(vec3(x, y, 0.), vec3(x + w, y + d, h));
    let full = [0., 1.];
    // A ceiling panel stands on nothing.
    if !matches!(o.kind, ObjectKind::Rug | ObjectKind::Door | ObjectKind::Window) && !o.is_ceiling_panel() {
        m.shadow(b);
    }
    match o.kind {
        ObjectKind::Sofa => {
            let seat = if w < d { Block::oriented(b.at(0.5, 0.5, 0.), Vec3::X, vec3(d, w, h)) } else { b };
            sofa(m, seat, ((w.max(d) / 0.6).round() as usize).clamp(1, 6), color.unwrap_or(rgb(0x88839c)));
        }
        ObjectKind::Desk => {
            let wood = color.unwrap_or(rgb(0xb88962));
            m.block_mat(b.section(full, full, [0.91, 1.]), wood, MAT_WOOD);
            m.block_mat(b.section([0.04, 0.96], [0.06, 0.92], [0.83, 0.91]), wood * 0.84, MAT_WOOD);
            for u in [0.04, 0.91] {
                for v in [0.06, 0.86] {
                    m.block_mat(b.section([u, u + 0.045], [v, v + 0.075], [0., 0.89]), rgb(0x4b5566), MAT_METAL);
                }
            }
        }
        ObjectKind::Bed => {
            let frame = rgb(0x8c6449);
            let duvet = color.unwrap_or(rgb(0xaab8c7));
            m.block_mat(b.section(full, full, [0., 0.44]), frame, MAT_WOOD);
            m.block_mat(b.section(full, [0.0, 0.06], [0.35, 1.48]), frame * 1.06, MAT_WOOD);
            m.block_mat(b.section([0.02, 0.98], [0.05, 0.98], [0.44, 0.88]), rgb(0xe7eaef), MAT_FABRIC);
            m.block_mat(b.section([0.015, 0.985], [0.27, 0.99], [0.48, 0.95]), duvet, MAT_FABRIC);
            m.block_mat(b.section([0.015, 0.985], [0.25, 0.34], [0.86, 0.97]), duvet * 1.12, MAT_FABRIC);
            for u in [0.07, 0.53] {
                m.block_mat(b.section([u, u + 0.40], [0.07, 0.25], [0.86, 1.04]), rgb(0xf1f3f6), MAT_FABRIC);
            }
        }
        ObjectKind::Cabinet => {
            let c = color.unwrap_or(rgb(0xab805c));
            m.block_mat(b, c, MAT_WOOD);
            let doors = (w / 0.55).ceil().clamp(1., 8.) as usize;
            for k in 0..doors {
                let u = 1. / doors as f32;
                let x0 = k as f32 * u + 0.008;
                let x1 = (k + 1) as f32 * u - 0.008;
                m.block_mat(b.section([x0, x1], [1., 1.015], [0.07, 0.95]), c * 1.08, MAT_WOOD);
                let hx = if k % 2 == 0 { x1 - 0.055 * u } else { x0 + 0.03 * u };
                m.block_mat(b.section([hx, hx + 0.025 * u], [1.015, 1.035], [0.42, 0.62]), rgb(0xc4ccd6), MAT_METAL);
            }
        }
        ObjectKind::Rug => {
            let mat = Block { height: 0.014, ..b };
            m.block_mat(mat, color.unwrap_or(rgb(0xb8a69d)), MAT_RUG);
            return mat;
        }
        ObjectKind::Door => return openings::door(m, &o, b, color),
        ObjectKind::Window => return openings::window(m, &o, color),
        _ => {
            // Where it stands: a wall panel with an air gap is off its wall by the gap, a
            // ceiling panel hangs under the ceiling.
            let (lo, hi) = mounting(m.room, &o).panel;
            let panel = Block::aligned(Vec3::from_array(lo.map(|x| x as f32)), Vec3::from_array(hi.map(|x| x as f32)));
            m.block_mat(panel, color.unwrap_or(rgb(0x3f9686)), MAT_ACOUSTIC);
            return panel;
        }
    }
    b
}

pub(super) fn driver_clearances(sp: &PlannedSpeaker) -> (f64, f64) {
    if sp.role.is_sub() {
        let half = sp.depth() * 0.5;
        (half, half)
    } else if sp.is_tower() {
        (1.0, 0.135)
    } else {
        (0.26, 0.135)
    }
}

fn speaker(m: &mut Mesh, sp: &PlannedSpeaker, dir_xy: (f64, f64), color: Option<Vec3>) -> Block {
    let p = point(sp.pos);
    let f = vec3(dir_xy.0 as f32, dir_xy.1 as f32, 0.).normalize_or(Vec3::Y);
    let side = vec3(f.y, -f.x, 0.);
    let sub = sp.role.is_sub();
    let d = sp.depth() as f32;
    let w = if sub { d } else { MAIN_WIDTH_M as f32 };
    let center = if sub { p } else { p - f * d * 0.5 };
    let (below, above) = driver_clearances(sp);
    let height = (below + above) as f32;
    let ceiling = m.room.ceiling_height_at(sp.pos.x, sp.pos.y) as f32;
    let bottom = (p.z - below as f32).clamp(0., (ceiling - height).max(0.));
    let b = Block::oriented(center.with_z(bottom), f, vec3(w, d, height));
    m.shadow(b);
    if bottom > 0. {
        let base = center.with_z(0.);
        if m.projection.side {
            let item = m.item.take();
            m.dashed(base, center.with_z(bottom), 1.2, rgb(0x7d8da5), false);
            m.item = item;
        } else if !sub && !sp.is_tower() {
            m.block_mat(Block::oriented(base, f, vec3(w * 1.2, d, bottom.min(0.045))), rgb(0x3f4754), MAT_METAL);
            m.block_mat(Block::oriented(base, f, vec3(0.068, 0.068, bottom)), rgb(0x5a6575), MAT_METAL);
        }
    }
    let c = color.unwrap_or(rgb(0x323b4a));
    m.block_mat(b, c, MAT_CABINET);
    let mut driver = |z: f32, radius: f32| {
        let center = b.at(0.5, 1., 0.).with_z(z);
        for (i, (r, shade)) in
            [(1., 0x99a5b1), (0.90, 0x151d27), (0.68, 0x424c5c), (0.35, 0x1c2737)].into_iter().enumerate()
        {
            m.disc(center + f * (0.002 + i as f32 * 0.002), side * r * radius, Vec3::Z * r * radius, rgb(shade), false);
        }
    };
    if sub {
        driver(bottom + height * 0.5, w * 0.39);
    } else {
        let tweeter = bottom + below as f32;
        driver(tweeter, 0.042);
        let woofer =
            if sp.is_tower() { (sp.bass_z() as f32).clamp(bottom + 0.10, tweeter - 0.15) } else { tweeter - 0.15 };
        driver(woofer, 0.088);
    }
    b
}

fn seat_block(l: &Layout) -> Block {
    let (dx, dy) = l.facing();
    let forward = vec3(dx as f32, dy as f32, 0.).normalize_or(Vec3::NEG_Y);
    let n = 1 + 2 * l.area.min(2) as usize;
    let w = n as f32 * SEAT_PITCH_M as f32;
    let p = point(l.seat);
    if l.seat_style.is_head() {
        return Block::oriented(p - Vec3::Z * 0.10, forward, vec3(w - 0.30, 0.24, 0.23));
    }
    Block::oriented(p.with_z(0.) + forward * 0.175, forward, vec3(w + 0.2, 0.85, 0.9))
}

pub fn populate(m: &mut Mesh, layout: &Layout, selected: &[usize]) {
    let accent = rgb(0x3181ed);
    let tint = |idx, disabled| {
        if disabled {
            Some(rgb(0x9ca4ad))
        } else if selected.contains(&idx) {
            Some(accent)
        } else {
            None
        }
    };
    for (i, o) in layout.objects.iter().enumerate() {
        let idx = super::super::object_item(layout, i);
        m.item = Some(idx);
        let b = object(m, o, tint(idx, o.disabled));
        if selected.contains(&idx) {
            m.outline(b.corners(1.), accent, false);
        }
    }
    m.item = None;
    for panel in &layout.panels {
        let at = panel.at as f32;
        let coord = panel.wall_coord(layout.room) as f32;
        let width = panel.width as f32;
        let (p, n) = match panel.wall {
            Wall::Left => (vec3(coord, at, 0.5), Vec3::X),
            Wall::Right => (vec3(coord, at, 0.5), Vec3::NEG_X),
            Wall::Front => (vec3(at, coord, 0.5), Vec3::Y),
            Wall::Back => (vec3(at, coord, 0.5), Vec3::NEG_Y),
        };
        m.block_mat(Block::oriented(p + n * 0.032, n, vec3(width, 0.06, 1.2)), rgb(0x459a87), MAT_ACOUSTIC);
    }
    let seat = point(layout.seat);
    for (i, sp) in layout.speakers.iter().enumerate() {
        m.item = Some(i + 1);
        let b = speaker(m, sp, layout.speaker_dir_xy(i), tint(i + 1, sp.disabled));
        if selected.contains(&(i + 1)) {
            m.outline(b.corners(1.), accent, false);
        }
    }
    m.item = Some(0);
    let b = seat_block(layout);
    let n = 1 + 2 * layout.area.min(2) as usize;
    if layout.seat_style.is_head() {
        let right = b.width.normalize_or(Vec3::X);
        for i in 0..n {
            let at = seat + right * (i as f32 - (n / 2) as f32) * SEAT_PITCH_M as f32;
            m.disc(at, m.projection.right * 0.115, m.projection.up * 0.12, rgb(0x457193), false);
        }
    } else {
        m.shadow(b);
        sofa(m, b, n, tint(0, false).unwrap_or(rgb(0x527fa5)));
    }
    if selected.contains(&0) {
        m.outline(b.corners(0.), accent, false);
    }
    m.item = None;
}
