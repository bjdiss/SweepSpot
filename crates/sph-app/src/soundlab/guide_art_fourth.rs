//! Crisp 260×96 SVG mini-diagrams for the Sound lab visual guide card (Labs 34–39).

use super::catalog::Pal;
use super::guide_art::{arrow_head, cap};
use super::svg::{fill_layer, stroke_layer, SvgBuf};
use crate::{LearningCaption, LearningLayer};

pub(super) fn build_fourth(lab: usize, p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    match lab {
        34 => art_baffle(p),
        35 => art_diffusion(p),
        36 => art_sensitivity(p),
        37 => art_room_gain(p),
        38 => art_smoothing(p),
        _ => art_noise(p),
    }
}

fn art_baffle(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut spk, mut hi, mut lo) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    spk.rect(112.0, 28.0, 14.0, 40.0);
    lo.circle(119.0, 48.0, 32.0, 32);
    hi.circle_clipped(126.0, 48.0, 24.0, 32, false, (126.0, 10.0, 250.0, 86.0));
    hi.circle_clipped(126.0, 48.0, 40.0, 32, false, (126.0, 10.0, 250.0, 86.0));
    let layers = vec![
        stroke_layer(lo.finish(), p.violet, 1.8, 0.85),
        stroke_layer(hi.finish(), p.blue, 2.0, 0.92),
        fill_layer(spk.finish(), p.wall, 0.95),
    ];
    let caps = vec![
        cap(56.0, 18.0, "Bass wraps (4π)", p.violet, true),
        cap(200.0, 18.0, "Mids forward (2π)", p.blue, true),
        cap(130.0, 84.0, "−6 dB shelf below f_b", p.amber, false),
    ];
    (layers, caps)
}

fn art_diffusion(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut div, mut wall, mut bad, mut qrd, mut rays) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    div.dashed_line(130.0, 12.0, 130.0, 84.0, 3.0, 3.0);
    wall.rect(108.0, 20.0, 6.0, 56.0);
    bad.line(42.0, 34.0, 108.0, 48.0);
    bad.line(108.0, 48.0, 42.0, 64.0);
    arrow_head(&mut bad, 42.0, 64.0, -66.0, 16.0, 5.0);
    for (i, s) in [0, 1, 4, 2, 2, 4, 1].into_iter().enumerate() {
        let w = (4 - s) as f64 * 4.0 + 3.0;
        qrd.rect(236.0 - w, 20.0 + i as f64 * 8.0, w, 7.0);
    }
    for dy in [-26.0, -13.0, 0.0, 13.0, 26.0] {
        rays.dashed_line(218.0, 48.0, 156.0, 48.0 + dy, 3.0, 2.5);
    }
    let layers = vec![
        stroke_layer(div.finish(), p.grid_strong, 1.0, 0.8),
        fill_layer(wall.finish(), p.wall, 0.92),
        stroke_layer(bad.finish(), p.red, 2.0, 0.95),
        fill_layer(qrd.finish(), p.violet, 0.8),
        stroke_layer(rays.finish(), p.violet, 1.6, 0.9),
    ];
    let caps = vec![
        cap(66.0, 14.0, "Bare: 1 echo", p.red, true),
        cap(194.0, 14.0, "QRD: scatters", p.violet, true),
        cap(194.0, 84.0, "Keeps room alive", p.muted, false),
    ];
    (layers, caps)
}

fn art_sensitivity(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut b1, mut b2, mut lim) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    b1.rect(36.0, 44.0, 38.0, 34.0);
    b2.rect(104.0, 24.0, 38.0, 54.0);
    lim.dashed_line(22.0, 32.0, 238.0, 32.0, 4.0, 3.0);
    let mut b3 = SvgBuf::new();
    b3.rect(172.0, 24.0, 38.0, 54.0);
    let layers = vec![
        fill_layer(b1.finish(), p.blue, 0.85),
        fill_layer(b2.finish(), p.amber, 0.85),
        fill_layer(b3.finish(), p.green, 0.82),
        stroke_layer(lim.finish(), p.red, 1.5, 0.9),
    ];
    let caps = vec![
        cap(55.0, 84.0, "Avg", p.blue, false),
        cap(123.0, 84.0, "Peaks", p.amber, true),
        cap(191.0, 84.0, "92 dB", p.green, true),
        cap(130.0, 14.0, "+6 dB sens = 4× amp!", p.green, true),
    ];
    (layers, caps)
}

fn art_room_gain(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut room, mut sub, mut rg, mut tot) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    room.rect(24.0, 22.0, 212.0, 54.0);
    sub.dashed_line(28.0, 68.0, 128.0, 42.0, 3.0, 2.5);
    sub.dashed_line(128.0, 42.0, 232.0, 42.0, 3.0, 2.5);
    rg.line(28.0, 28.0, 128.0, 54.0);
    tot.line(28.0, 44.0, 232.0, 44.0);
    let layers = vec![
        fill_layer(room.finish(), p.violet, 0.14),
        stroke_layer(sub.finish(), p.muted, 1.5, 0.8),
        stroke_layer(rg.finish(), p.violet, 2.0, 0.95),
        stroke_layer(tot.finish(), p.green, 2.4, 1.0),
    ];
    let caps = vec![
        cap(70.0, 14.0, "Room +12 dB/oct", p.violet, true),
        cap(190.0, 14.0, "Flat in room!", p.green, true),
        cap(70.0, 84.0, "Sub −12 dB/oct", p.muted, false),
    ];
    (layers, caps)
}

fn art_smoothing(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut raw, mut sm) = (SvgBuf::new(), SvgBuf::new());
    let rpts: Vec<(f64, f64)> = (0..=44)
        .map(|i| {
            let u = i as f64 / 44.0;
            let dip = if (u - 0.36).abs() < 0.05 { 26.0 } else { 0.0 };
            (20.0 + u * 220.0, 44.0 - (u * 20.0).sin() * 9.0 + dip)
        })
        .collect();
    let spts: Vec<(f64, f64)> = (0..=24)
        .map(|i| {
            let u = i as f64 / 24.0;
            (20.0 + u * 220.0, 44.0 + (u * 6.0).sin() * 5.0)
        })
        .collect();
    raw.polyline(&rpts, false);
    sm.polyline(&spts, false);
    let layers = vec![stroke_layer(raw.finish(), p.muted, 1.3, 0.65), stroke_layer(sm.finish(), p.green, 2.5, 1.0)];
    let caps = vec![
        cap(66.0, 14.0, "Raw grass", p.muted, false),
        cap(188.0, 14.0, "1/3 oct trend", p.green, true),
        cap(104.0, 82.0, "Ignore tiny dips", p.red, true),
    ];
    (layers, caps)
}

fn art_noise(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut w, mut pk, mut br) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    w.line(26.0, 62.0, 234.0, 26.0);
    pk.line(26.0, 44.0, 234.0, 44.0);
    br.line(26.0, 26.0, 234.0, 62.0);
    let layers = vec![
        stroke_layer(w.finish(), p.red, 2.0, 0.9),
        stroke_layer(pk.finish(), p.green, 2.6, 1.0),
        stroke_layer(br.finish(), p.violet, 2.0, 0.9),
    ];
    let caps = vec![
        cap(196.0, 16.0, "White +3", p.red, true),
        cap(130.0, 36.0, "Pink = flat!", p.green, true),
        cap(196.0, 74.0, "Brown −3", p.violet, true),
        cap(70.0, 84.0, "Per octave (RTA)", p.muted, false),
    ];
    (layers, caps)
}
