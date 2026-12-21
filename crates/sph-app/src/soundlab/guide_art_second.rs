//! Crisp 260×96 SVG mini-diagrams for the Sound lab visual guide card (Labs 11–21).

use super::catalog::Pal;
use super::guide_art::{arrow_head, cap};
use super::svg::{fill_layer, stroke_layer, SvgBuf};
use crate::{LearningCaption, LearningLayer};

pub(super) fn build_second(lab: usize, p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    match lab {
        11 => art_rugs(p),
        12 => art_excursion(p),
        13 => art_phase(p),
        14 => art_race(p),
        15 => art_triangle(p),
        16 => art_toein(p),
        17 => art_early(p),
        18 => art_c50(p),
        19 => art_objects(p),
        20 => art_couch(p),
        21 => art_eq(p),
        _ => super::guide_art_third::build_third(lab, p),
    }
}

fn art_rugs(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut rug, mut bass, mut treble, mut trap) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    rug.rect(122.0, 20.0, 12.0, 56.0);
    treble.sine_wave(22.0, 120.0, 34.0, 9.0, 5.0, 0.0, 50, false);
    bass.sine_wave(22.0, 208.0, 62.0, 11.0, 1.5, 0.0, 48, false);
    trap.rect(210.0, 46.0, 30.0, 32.0);
    let layers = vec![
        fill_layer(rug.finish(), p.amber, 0.72),
        stroke_layer(treble.finish(), p.blue, 1.8, 0.95),
        stroke_layer(bass.finish(), p.red, 2.2, 0.95),
        fill_layer(trap.finish(), p.green, 0.65),
    ];
    let caps = vec![
        cap(70.0, 14.0, "Tiny treble stops", p.blue, true),
        cap(128.0, 86.0, "Thin rug", p.amber, false),
        cap(76.0, 83.0, "Bass goes through", p.red, false),
        cap(225.0, 34.0, "Trap", p.green, true),
    ];
    (layers, caps)
}

fn art_excursion(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut sm, mut lim, mut lg, mut lg_rim, mut arr) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    sm.circle(64.0, 46.0, 11.0, 20);
    lim.circle(64.0, 46.0, 22.0, 24);
    arr.line(42.0, 46.0, 86.0, 46.0);
    arrow_head(&mut arr, 42.0, 46.0, -1.0, 0.0, 5.0);
    arrow_head(&mut arr, 86.0, 46.0, 1.0, 0.0, 5.0);
    lg.circle(194.0, 46.0, 24.0, 28);
    lg_rim.circle(194.0, 46.0, 24.0, 28);
    let layers = vec![
        fill_layer(sm.finish(), p.red, 0.55),
        stroke_layer(lim.finish(), p.red, 1.6, 0.9),
        stroke_layer(arr.finish(), p.red, 1.8, 1.0),
        fill_layer(lg.finish(), p.green, 0.30),
        stroke_layer(lg_rim.finish(), p.green, 2.0, 0.95),
    ];
    let caps = vec![
        cap(64.0, 13.0, "4\" works hard!", p.red, true),
        cap(194.0, 13.0, "12\" coasts", p.green, true),
        cap(130.0, 46.0, "Same bass", p.muted, false),
        cap(64.0, 82.0, "Hits limit", p.red, false),
        cap(194.0, 82.0, "Easy motion", p.green, false),
    ];
    (layers, caps)
}

fn art_phase(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut w1, mut w2, mut s1, mut w3, mut w4, mut s2) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 12.0, 130.0, 84.0, 3.0, 3.0);
    w1.sine_wave(18.0, 114.0, 48.0, 10.0, 1.5, 0.0, 32, false);
    w2.sine_wave(18.0, 114.0, 48.0, 10.0, 1.5, 0.2, 32, true);
    s1.sine_wave(18.0, 114.0, 48.0, 20.0, 1.5, 0.1, 32, false);
    w3.sine_wave(146.0, 242.0, 48.0, 12.0, 1.5, 0.0, 32, false);
    w4.sine_wave(146.0, 242.0, 48.0, 12.0, 1.5, std::f64::consts::PI, 32, true);
    s2.line(146.0, 48.0, 242.0, 48.0);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        stroke_layer(w1.finish(), p.blue, 1.4, 0.7),
        stroke_layer(w2.finish(), p.violet, 1.4, 0.7),
        stroke_layer(s1.finish(), p.green, 2.5, 1.0),
        stroke_layer(w3.finish(), p.blue, 1.4, 0.7),
        stroke_layer(w4.finish(), p.violet, 1.4, 0.7),
        stroke_layer(s2.finish(), p.red, 2.8, 1.0),
    ];
    let caps = vec![
        cap(66.0, 14.0, "In step = flat sum", p.green, true),
        cap(194.0, 14.0, "Opposite = silence", p.red, true),
        cap(66.0, 82.0, "Peaks add up", p.muted, false),
        cap(194.0, 82.0, "Peaks cancel out", p.muted, false),
    ];
    (layers, caps)
}

fn art_race(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut ln1, mut ln2, mut s, mut win) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    ln1.line(30.0, 34.0, 196.0, 34.0);
    ln2.line(30.0, 62.0, 226.0, 62.0);
    arrow_head(&mut ln1, 196.0, 34.0, 1.0, 0.0, 6.0);
    arrow_head(&mut ln2, 226.0, 62.0, 1.0, 0.0, 6.0);
    s.circle(196.0, 34.0, 5.0, 14);
    win.dashed_line(196.0, 18.0, 196.0, 74.0, 3.0, 3.0);
    let layers = vec![
        stroke_layer(win.finish(), p.green, 1.3, 0.7),
        stroke_layer(ln1.finish(), p.blue, 2.4, 0.95),
        stroke_layer(ln2.finish(), p.red, 2.4, 0.7),
        fill_layer(s.finish(), p.blue, 1.0),
    ];
    let caps = vec![
        cap(90.0, 21.0, "Left (shorter path)", p.blue, true),
        cap(112.0, 78.0, "Right arrives late", p.red, false),
        cap(228.0, 34.0, "Wins!", p.blue, true),
    ];
    (layers, caps)
}

fn art_triangle(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut good, mut wide, mut dots) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 14.0, 130.0, 82.0, 3.0, 3.0);
    good.move_to(36.0, 26.0);
    good.line_to(96.0, 26.0);
    good.line_to(66.0, 72.0);
    good.line_to(36.0, 26.0);
    wide.move_to(150.0, 34.0);
    wide.line_to(240.0, 34.0);
    wide.line_to(195.0, 62.0);
    wide.line_to(150.0, 34.0);
    dots.circle(66.0, 72.0, 4.5, 14);
    dots.circle(195.0, 62.0, 4.5, 14);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        stroke_layer(good.finish(), p.green, 2.2, 0.95),
        stroke_layer(wide.finish(), p.red, 2.2, 0.9),
        fill_layer(dots.finish(), p.amber, 1.0),
    ];
    let caps = vec![
        cap(66.0, 14.0, "60° equal sides", p.green, true),
        cap(195.0, 18.0, "Too wide", p.red, true),
        cap(66.0, 86.0, "Solid center", p.green, false),
        cap(195.0, 80.0, "Hole in middle", p.red, false),
    ];
    (layers, caps)
}

fn art_toein(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut bass, mut beam, mut spk) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 14.0, 130.0, 82.0, 3.0, 3.0);
    bass.circle(64.0, 48.0, 14.0, 20);
    bass.circle(64.0, 48.0, 25.0, 24);
    beam.move_to(162.0, 48.0);
    beam.line_to(228.0, 24.0);
    beam.line_to(228.0, 72.0);
    beam.line_to(162.0, 48.0);
    spk.circle(64.0, 48.0, 5.0, 14);
    spk.circle(162.0, 48.0, 5.0, 14);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        stroke_layer(bass.finish(), p.violet, 1.8, 0.9),
        fill_layer(beam.finish(), p.blue, 0.25),
        fill_layer(spk.finish(), p.blue, 1.0),
    ];
    let caps = vec![
        cap(64.0, 14.0, "Bass = lantern", p.violet, true),
        cap(198.0, 14.0, "Treble = flashlight", p.blue, true),
        cap(64.0, 84.0, "Goes all ways", p.muted, false),
        cap(198.0, 84.0, "Aim at ears", p.muted, false),
    ];
    (layers, caps)
}

fn art_early(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wall, mut dir, mut bnc, mut teeth) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wall.rect(20.0, 14.0, 5.0, 68.0);
    dir.line(58.0, 24.0, 118.0, 70.0);
    bnc.dashed_line(58.0, 24.0, 25.0, 48.0, 3.0, 2.5);
    bnc.dashed_line(25.0, 48.0, 118.0, 70.0, 3.0, 2.5);
    let pts: Vec<(f64, f64)> = (0..=40)
        .map(|i| {
            let t = i as f64 / 40.0;
            (142.0 + t * 102.0, 36.0 + (t * std::f64::consts::TAU * 3.5).sin().abs() * 20.0)
        })
        .collect();
    teeth.polyline(&pts, false);
    let layers = vec![
        fill_layer(wall.finish(), p.wall, 0.95),
        stroke_layer(dir.finish(), p.blue, 2.2, 0.95),
        stroke_layer(bnc.finish(), p.red, 1.9, 0.9),
        stroke_layer(teeth.finish(), p.amber, 2.2, 0.95),
    ];
    let caps = vec![
        cap(98.0, 22.0, "Direct", p.blue, true),
        cap(58.0, 76.0, "Echo", p.red, true),
        cap(194.0, 16.0, "Comb-tooth dips", p.amber, true),
        cap(194.0, 82.0, "Panel softens echo", p.green, false),
    ];
    (layers, caps)
}

fn art_c50(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut ok, mut late, mut cut, mut bar) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    ok.rect(20.0, 24.0, 108.0, 46.0);
    late.rect(132.0, 24.0, 108.0, 46.0);
    cut.dashed_line(130.0, 14.0, 130.0, 82.0, 4.0, 3.0);
    bar.line(34.0, 62.0, 34.0, 32.0);
    bar.line(66.0, 62.0, 66.0, 40.0);
    bar.line(188.0, 62.0, 188.0, 40.0);
    let layers = vec![
        fill_layer(ok.finish(), p.green, 0.16),
        fill_layer(late.finish(), p.red, 0.14),
        stroke_layer(cut.finish(), p.amber, 1.8, 0.95),
        stroke_layer(bar.finish(), p.blue, 3.2, 0.95),
    ];
    let caps = vec![
        cap(74.0, 14.0, "0–50 ms: Clear", p.green, true),
        cap(186.0, 14.0, "> 50 ms: Muddy", p.red, true),
        cap(74.0, 82.0, "Blends as one", p.muted, false),
        cap(186.0, 82.0, "Separate echo", p.muted, false),
    ];
    (layers, caps)
}

fn art_objects(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut r1, mut r2, mut sh, mut b1, mut b2) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 12.0, 130.0, 84.0, 3.0, 3.0);
    r1.rect(58.0, 32.0, 14.0, 34.0);
    sh.rect(72.0, 32.0, 44.0, 34.0);
    b1.sine_wave(18.0, 56.0, 48.0, 9.0, 3.5, 0.0, 28, false);
    r2.rect(188.0, 32.0, 14.0, 34.0);
    b2.move_to(146.0, 48.0);
    for i in 0..=28 {
        let t = i as f64 / 28.0;
        let x = 146.0 + t * 98.0;
        let y = 48.0 - (t * std::f64::consts::PI).sin() * 26.0;
        b2.line_to(x, y);
    }
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        fill_layer(sh.finish(), p.red, 0.22),
        fill_layer(r1.finish(), p.wall, 0.9),
        fill_layer(r2.finish(), p.wall, 0.9),
        stroke_layer(b1.finish(), p.blue, 1.8, 0.95),
        stroke_layer(b2.finish(), p.green, 2.2, 0.95),
    ];
    let caps = vec![
        cap(66.0, 14.0, "Treble blocked", p.red, true),
        cap(194.0, 14.0, "Bass bends over", p.green, true),
        cap(94.0, 50.0, "Shadow", p.red, false),
        cap(194.0, 82.0, "Wraps around sofa", p.muted, false),
    ];
    (layers, caps)
}

fn art_couch(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut sofa, mut seats, mut ok_c, mut bad_c) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    sofa.rect(28.0, 52.0, 204.0, 26.0);
    seats.circle(68.0, 46.0, 7.0, 14);
    seats.circle(130.0, 46.0, 7.0, 14);
    seats.circle(192.0, 46.0, 7.0, 14);
    ok_c.line(130.0, 34.0, 130.0, 20.0);
    arrow_head(&mut ok_c, 130.0, 20.0, 0.0, -1.0, 5.0);
    bad_c.line(192.0, 34.0, 192.0, 14.0);
    arrow_head(&mut bad_c, 192.0, 14.0, 0.0, -1.0, 5.0);
    let layers = vec![
        fill_layer(sofa.finish(), p.wall, 0.35),
        fill_layer(seats.finish(), p.muted, 0.8),
        stroke_layer(ok_c.finish(), p.green, 2.2, 1.0),
        stroke_layer(bad_c.finish(), p.red, 2.5, 1.0),
    ];
    let caps = vec![
        cap(68.0, 65.0, "Left", p.blue, true),
        cap(130.0, 65.0, "Middle", p.green, true),
        cap(192.0, 65.0, "Right", p.red, true),
        cap(124.0, 12.0, "Boost dip", p.green, false),
        cap(214.0, 22.0, "Boom!", p.red, true),
    ];
    (layers, caps)
}

fn art_eq(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut base, mut peak, mut dip, mut fix_a, mut bad_a) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 12.0, 130.0, 84.0, 3.0, 3.0);
    base.line(18.0, 50.0, 114.0, 50.0);
    base.line(146.0, 34.0, 242.0, 34.0);
    peak.move_to(22.0, 50.0);
    peak.line_to(46.0, 50.0);
    peak.line_to(66.0, 24.0);
    peak.line_to(86.0, 50.0);
    peak.line_to(110.0, 50.0);
    fix_a.line(66.0, 24.0, 66.0, 46.0);
    arrow_head(&mut fix_a, 66.0, 46.0, 0.0, 1.0, 5.0);
    dip.move_to(150.0, 34.0);
    dip.line_to(174.0, 34.0);
    dip.line_to(194.0, 64.0);
    dip.line_to(214.0, 34.0);
    dip.line_to(238.0, 34.0);
    bad_a.line(194.0, 66.0, 194.0, 40.0);
    arrow_head(&mut bad_a, 194.0, 40.0, 0.0, -1.0, 5.0);
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        stroke_layer(base.finish(), p.grid_strong, 1.2, 0.9),
        stroke_layer(peak.finish(), p.muted, 1.8, 0.85),
        stroke_layer(fix_a.finish(), p.green, 2.4, 1.0),
        stroke_layer(dip.finish(), p.muted, 1.8, 0.85),
        stroke_layer(bad_a.finish(), p.red, 2.4, 1.0),
    ];
    let caps = vec![
        cap(66.0, 14.0, "Cut peak = Easy", p.green, true),
        cap(194.0, 14.0, "Boost dip = 10× watts", p.red, true),
        cap(66.0, 82.0, "Less ringing", p.green, false),
        cap(194.0, 82.0, "Barely fills hole", p.red, false),
    ];
    (layers, caps)
}
