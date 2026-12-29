//! Crisp 260×96 SVG mini-diagrams for the Sound lab visual guide card (Labs 0–10).

use super::catalog::Pal;
use super::guide_art_second;
use super::svg::{fill_layer, stroke_layer, SvgBuf};
use crate::{LearningCaption, LearningLayer};

pub(super) const GW: f64 = 260.0;
pub(super) const GH: f64 = 96.0;

pub(super) fn cap(x: f64, y: f64, text: &str, tint: slint::Color, bold: bool) -> LearningCaption {
    LearningCaption { nx: (x / GW) as f32, ny: (y / GH) as f32, text: text.into(), tint, bold }
}

pub(super) fn arrow_head(buf: &mut SvgBuf, tip_x: f64, tip_y: f64, dx: f64, dy: f64, sz: f64) {
    let len = dx.hypot(dy).max(1e-6);
    let (ux, uy) = (dx / len, dy / len);
    let (px, py) = (-uy, ux);
    buf.move_to(tip_x - ux * sz + px * sz * 0.55, tip_y - uy * sz + py * sz * 0.55);
    buf.line_to(tip_x, tip_y);
    buf.line_to(tip_x - ux * sz - px * sz * 0.55, tip_y - uy * sz - py * sz * 0.55);
}

pub(super) fn build_guide_art(lab: usize, p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    match lab {
        0 => art_ghost(p),
        1 => art_standing(p),
        2 => art_two_subs(p),
        3 => art_back_wall(p),
        4 => art_ratios(p),
        5 => art_port(p),
        6 => art_corner(p),
        7 => art_crawl(p),
        8 => art_floor_bounce(p),
        9 => art_schroeder(p),
        10 => art_tweeter(p),
        _ => guide_art_second::build_second(lab, p),
    }
}

fn art_ghost(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wall, mut spk, mut mir, mut w1, mut w2, mut sum) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wall.rect(68.0, 14.0, 5.0, 68.0);
    spk.circle(96.0, 48.0, 7.0, 20);
    mir.circle(40.0, 48.0, 7.0, 20);
    w1.sine_wave(114.0, 198.0, 48.0, 15.0, 2.0, 0.0, 48, false);
    w2.sine_wave(114.0, 198.0, 48.0, 15.0, 2.0, std::f64::consts::PI, 48, true);
    sum.line(208.0, 48.0, 246.0, 48.0);
    let layers = vec![
        fill_layer(wall.finish(), p.wall, 0.9),
        fill_layer(spk.finish(), p.blue, 1.0),
        stroke_layer(mir.finish(), p.red, 1.8, 0.9),
        stroke_layer(w1.finish(), p.blue, 2.0, 0.85),
        stroke_layer(w2.finish(), p.red, 1.7, 0.85),
        stroke_layer(sum.finish(), p.green, 2.8, 1.0),
    ];
    let caps = vec![
        cap(36.0, 24.0, "Mirror", p.red, true),
        cap(98.0, 24.0, "Real", p.blue, true),
        cap(70.0, 86.0, "Wall", p.muted, false),
        cap(156.0, 18.0, "Peak + valley", p.muted, false),
        cap(218.0, 32.0, "= Cancel!", p.green, true),
        cap(218.0, 68.0, "EQ boosts both", p.amber, false),
    ];
    (layers, caps)
}

fn art_standing(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut walls, mut w1, mut w2, mut null) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    walls.rect(22.0, 16.0, 5.0, 62.0);
    walls.rect(233.0, 16.0, 5.0, 62.0);
    let pts1: Vec<(f64, f64)> = (0..=48)
        .map(|i| {
            let u = i as f64 / 48.0;
            (27.0 + u * 206.0, 47.0 - (u * std::f64::consts::PI).cos() * 22.0)
        })
        .collect();
    let pts2: Vec<(f64, f64)> = (0..=48)
        .map(|i| {
            let u = i as f64 / 48.0;
            (27.0 + u * 206.0, 47.0 + (u * std::f64::consts::PI).cos() * 22.0)
        })
        .collect();
    w1.polyline(&pts1, false);
    w2.polyline(&pts2, true);
    null.circle(130.0, 47.0, 5.5, 20);
    let layers = vec![
        fill_layer(walls.finish(), p.wall, 0.9),
        stroke_layer(w1.finish(), p.violet, 2.2, 0.95),
        stroke_layer(w2.finish(), p.violet, 1.5, 0.45),
        fill_layer(null.finish(), p.red, 1.0),
    ];
    let caps = vec![
        cap(50.0, 14.0, "Loud", p.amber, true),
        cap(210.0, 14.0, "Loud", p.amber, true),
        cap(130.0, 82.0, "Silent dead spot", p.red, true),
        cap(130.0, 14.0, "Trapped wave", p.muted, false),
    ];
    (layers, caps)
}

fn art_two_subs(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut box1, mut box2, mut bad, mut good, mut subs) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    box1.rect(92.0, 14.0, 144.0, 28.0);
    box2.rect(92.0, 54.0, 144.0, 28.0);
    bad.sine_wave(96.0, 232.0, 28.0, 9.0, 0.5, 1.57, 32, false);
    good.line(96.0, 68.0, 232.0, 68.0);
    subs.rect(82.0, 21.0, 10.0, 14.0);
    subs.rect(82.0, 61.0, 10.0, 14.0);
    subs.rect(236.0, 61.0, 10.0, 14.0);
    let layers = vec![
        stroke_layer(box1.finish(), p.wall, 1.5, 0.7),
        stroke_layer(box2.finish(), p.wall, 1.5, 0.7),
        stroke_layer(bad.finish(), p.red, 2.2, 0.95),
        stroke_layer(good.finish(), p.green, 2.6, 1.0),
        fill_layer(subs.finish(), p.violet, 1.0),
    ];
    let caps = vec![
        cap(42.0, 28.0, "1 sub", p.muted, true),
        cap(42.0, 68.0, "2 subs", p.green, true),
        cap(164.0, 28.0, "Sloshes", p.red, false),
        cap(164.0, 82.0, "Cancels out → even!", p.green, false),
    ];
    (layers, caps)
}

fn art_back_wall(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wall, mut glow, mut ear_bad, mut ear_ok, mut arr, mut gap) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wall.rect(214.0, 12.0, 6.0, 72.0);
    glow.rect(182.0, 12.0, 32.0, 72.0);
    ear_bad.circle(202.0, 30.0, 6.0, 16);
    ear_ok.circle(136.0, 66.0, 6.0, 16);
    gap.dashed_line(144.0, 66.0, 212.0, 66.0, 4.0, 3.0);
    arr.line(202.0, 66.0, 146.0, 66.0);
    arrow_head(&mut arr, 146.0, 66.0, -1.0, 0.0, 5.0);
    let layers = vec![
        fill_layer(glow.finish(), p.red, 0.22),
        fill_layer(wall.finish(), p.wall, 0.95),
        fill_layer(ear_bad.finish(), p.red, 1.0),
        fill_layer(ear_ok.finish(), p.green, 1.0),
        stroke_layer(gap.finish(), p.green, 1.5, 0.8),
        stroke_layer(arr.finish(), p.green, 1.5, 0.9),
    ];
    let caps = vec![
        cap(108.0, 30.0, "Flush = boom + notch", p.red, true),
        cap(66.0, 66.0, "Pulled out = clean", p.green, true),
        cap(177.0, 50.0, "≥ 0.8 m", p.green, true),
        cap(238.0, 48.0, "Wall", p.muted, false),
    ];
    (layers, caps)
}

fn art_ratios(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut base, mut bad_b, mut good_b) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 16.0, 130.0, 80.0, 3.0, 3.0);
    base.line(18.0, 70.0, 114.0, 70.0);
    base.line(146.0, 70.0, 242.0, 70.0);
    bad_b.rect(56.0, 52.0, 20.0, 18.0);
    bad_b.rect(56.0, 36.0, 20.0, 14.0);
    bad_b.rect(56.0, 22.0, 20.0, 12.0);
    good_b.rect(152.0, 52.0, 18.0, 18.0);
    good_b.rect(185.0, 46.0, 18.0, 24.0);
    good_b.rect(218.0, 52.0, 18.0, 18.0);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.9),
        stroke_layer(base.finish(), p.wall, 1.5, 0.8),
        fill_layer(bad_b.finish(), p.red, 0.88),
        fill_layer(good_b.finish(), p.green, 0.88),
    ];
    let caps = vec![
        cap(66.0, 12.0, "Piled up = Boom!", p.red, true),
        cap(194.0, 18.0, "Spread = Smooth", p.green, true),
        cap(66.0, 84.0, "Square / Cube", p.muted, false),
        cap(194.0, 84.0, "Staggered sides", p.muted, false),
    ];
    (layers, caps)
}

fn art_port(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut walls, mut boxes, mut red_p, mut ok_p) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 14.0, 130.0, 82.0, 3.0, 3.0);
    walls.rect(20.0, 22.0, 5.0, 54.0);
    walls.rect(144.0, 22.0, 5.0, 54.0);
    boxes.rect(36.0, 30.0, 46.0, 38.0);
    boxes.rect(184.0, 30.0, 46.0, 38.0);
    red_p.circle(30.0, 49.0, 4.0, 12);
    ok_p.circle(172.0, 49.0, 4.0, 12);
    ok_p.circle(162.0, 49.0, 6.0, 14);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        fill_layer(walls.finish(), p.wall, 0.95),
        fill_layer(boxes.finish(), p.blue, 0.35),
        stroke_layer(red_p.finish(), p.red, 2.0, 1.0),
        stroke_layer(ok_p.finish(), p.green, 1.8, 1.0),
    ];
    let caps = vec![
        cap(66.0, 14.0, "Choked (<10 cm)", p.red, true),
        cap(196.0, 14.0, "Free (≥12 cm)", p.green, true),
        cap(59.0, 84.0, "Blocked puff", p.red, false),
        cap(196.0, 84.0, "Smooth air", p.green, false),
    ];
    (layers, caps)
}

fn art_corner(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut b, mut w, mut s) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    let xs = [36.0, 100.0, 164.0, 226.0];
    b.circle(xs[0], 46.0, 16.0, 24);
    w.line(xs[1] - 16.0, 60.0, xs[1] + 16.0, 60.0);
    s.move_to(xs[1] - 16.0, 60.0);
    for i in 0..=14 {
        let a = std::f64::consts::PI + i as f64 / 14.0 * std::f64::consts::PI;
        s.line_to(xs[1] + a.cos() * 19.0, 60.0 + a.sin() * 19.0);
    }
    w.line(xs[2] - 14.0, 32.0, xs[2] - 14.0, 60.0);
    w.line(xs[2] - 14.0, 60.0, xs[2] + 16.0, 60.0);
    s.move_to(xs[2] - 14.0, 60.0);
    for i in 0..=10 {
        let a = -std::f64::consts::FRAC_PI_2 + i as f64 / 10.0 * std::f64::consts::FRAC_PI_2;
        s.line_to(xs[2] - 14.0 + a.cos() * 23.0, 60.0 + a.sin() * 23.0);
    }
    w.line(xs[3] - 14.0, 30.0, xs[3] - 14.0, 60.0);
    w.line(xs[3] - 14.0, 60.0, xs[3] + 16.0, 60.0);
    w.line(xs[3] - 14.0, 60.0, xs[3] - 24.0, 70.0);
    let mut corner_arc = SvgBuf::new();
    corner_arc.circle(xs[3] - 8.0, 54.0, 9.0, 16);
    let layers = vec![
        stroke_layer(b.finish(), p.blue, 1.8, 0.9),
        stroke_layer(s.finish(), p.amber, 2.0, 0.95),
        fill_layer(corner_arc.finish(), p.red, 0.45),
        stroke_layer(w.finish(), p.wall, 2.4, 0.95),
    ];
    let caps = vec![
        cap(xs[0], 14.0, "Open", p.blue, true),
        cap(xs[1], 14.0, "1 wall", p.green, true),
        cap(xs[2], 14.0, "2 walls", p.amber, true),
        cap(xs[3], 14.0, "Corner", p.red, true),
        cap(xs[0], 82.0, "0 dB", p.blue, false),
        cap(xs[1], 82.0, "+3 dB", p.green, false),
        cap(xs[2], 82.0, "+6 dB", p.amber, false),
        cap(xs[3], 82.0, "+9 dB", p.red, true),
    ];
    (layers, caps)
}

fn art_crawl(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut sub, mut ear, mut top, mut bot) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    sub.rect(42.0, 34.0, 26.0, 26.0);
    ear.circle(205.0, 47.0, 12.0, 20);
    top.move_to(78.0, 38.0);
    for i in 0..=16 {
        let t = i as f64 / 16.0;
        top.line_to(78.0 + t * 106.0, 38.0 - (t * std::f64::consts::PI).sin() * 14.0);
    }
    arrow_head(&mut top, 184.0, 38.0, 1.0, 0.5, 6.0);
    bot.move_to(184.0, 56.0);
    for i in 0..=16 {
        let t = i as f64 / 16.0;
        bot.line_to(184.0 - t * 106.0, 56.0 + (t * std::f64::consts::PI).sin() * 14.0);
    }
    arrow_head(&mut bot, 78.0, 56.0, -1.0, -0.5, 6.0);
    let layers = vec![
        fill_layer(sub.finish(), p.violet, 0.9),
        stroke_layer(ear.finish(), p.green, 2.2, 1.0),
        stroke_layer(top.finish(), p.violet, 2.0, 0.9),
        stroke_layer(bot.finish(), p.green, 2.0, 0.9),
    ];
    let caps = vec![
        cap(55.0, 78.0, "Sub", p.violet, true),
        cap(205.0, 78.0, "Ears", p.green, true),
        cap(130.0, 14.0, "Identical path", p.green, true),
        cap(130.0, 82.0, "Swap = exact same bass", p.muted, false),
    ];
    (layers, caps)
}

fn art_floor_bounce(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut fl, mut dir, mut ref_r, mut dots, mut mir) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    fl.rect(20.0, 62.0, 220.0, 4.0);
    dir.line(44.0, 34.0, 216.0, 34.0);
    arrow_head(&mut dir, 210.0, 34.0, 1.0, 0.0, 5.0);
    ref_r.dashed_line(44.0, 34.0, 130.0, 62.0, 4.0, 3.0);
    ref_r.dashed_line(130.0, 62.0, 216.0, 34.0, 4.0, 3.0);
    dots.circle(44.0, 34.0, 6.0, 16);
    dots.circle(216.0, 34.0, 6.0, 16);
    mir.circle(44.0, 82.0, 5.0, 16);
    let layers = vec![
        fill_layer(fl.finish(), p.wall, 0.95),
        stroke_layer(dir.finish(), p.blue, 2.2, 0.95),
        stroke_layer(ref_r.finish(), p.red, 1.9, 0.9),
        fill_layer(dots.finish(), p.blue, 0.95),
        stroke_layer(mir.finish(), p.red, 1.5, 0.75),
    ];
    let caps = vec![
        cap(130.0, 19.0, "Direct (shorter)", p.blue, true),
        cap(176.0, 50.0, "Late bounce", p.red, false),
        cap(108.0, 82.0, "Floor mirror copy", p.muted, false),
    ];
    (layers, caps)
}

fn art_schroeder(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut cut, mut glow, mut rays, mut wave) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    cut.dashed_line(130.0, 12.0, 130.0, 84.0, 4.0, 3.0);
    glow.rect(24.0, 24.0, 90.0, 46.0);
    wave.sine_wave(30.0, 108.0, 47.0, 14.0, 1.0, 0.0, 32, false);
    rays.move_to(146.0, 56.0);
    rays.line_to(182.0, 26.0);
    rays.line_to(216.0, 68.0);
    rays.line_to(238.0, 32.0);
    arrow_head(&mut rays, 238.0, 32.0, 22.0, -36.0, 6.0);
    let layers = vec![
        fill_layer(glow.finish(), p.violet, 0.16),
        stroke_layer(wave.finish(), p.violet, 2.2, 0.95),
        stroke_layer(rays.finish(), p.blue, 2.0, 0.95),
        stroke_layer(cut.finish(), p.amber, 1.8, 0.95),
    ];
    let caps = vec![
        cap(68.0, 13.0, "Low bass", p.violet, true),
        cap(194.0, 13.0, "High notes", p.blue, true),
        cap(68.0, 82.0, "Room rings (bell)", p.muted, false),
        cap(194.0, 82.0, "Pool-ball rays", p.muted, false),
        cap(130.0, 47.0, "f_S", p.amber, true),
    ];
    (layers, caps)
}

fn art_tweeter(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut cab, mut good_r, mut bad_r, mut ears) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 12.0, 130.0, 84.0, 3.0, 3.0);
    cab.rect(20.0, 30.0, 16.0, 38.0);
    cab.rect(148.0, 30.0, 16.0, 38.0);
    good_r.line(36.0, 40.0, 96.0, 40.0);
    good_r.line(36.0, 58.0, 96.0, 40.0);
    bad_r.line(164.0, 40.0, 224.0, 20.0);
    bad_r.line(164.0, 58.0, 224.0, 20.0);
    ears.circle(100.0, 40.0, 5.0, 14);
    let mut ear_b = SvgBuf::new();
    ear_b.circle(228.0, 20.0, 5.0, 14);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        fill_layer(cab.finish(), p.wall, 0.85),
        stroke_layer(good_r.finish(), p.green, 2.0, 0.95),
        stroke_layer(bad_r.finish(), p.red, 2.0, 0.95),
        fill_layer(ears.finish(), p.green, 1.0),
        fill_layer(ear_b.finish(), p.red, 1.0),
    ];
    let caps = vec![
        cap(66.0, 15.0, "Aligned = Flat", p.green, true),
        cap(192.0, 80.0, "Too high = Dip", p.red, true),
        cap(66.0, 80.0, "Ear level", p.muted, false),
    ];
    (layers, caps)
}
