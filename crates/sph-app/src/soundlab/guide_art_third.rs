//! Crisp 260×96 SVG mini-diagrams for the Sound lab visual guide card (Labs 22–33).

use super::catalog::Pal;
use super::guide_art::{arrow_head, cap};
use super::svg::{fill_layer, stroke_layer, SvgBuf};
use crate::{LearningCaption, LearningLayer};

pub(super) fn build_third(lab: usize, p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    match lab {
        22 => art_air_gap(p),
        23 => art_desk(p),
        24 => art_lift_sub(p),
        25 => art_openings(p),
        26 => art_sub_delay(p),
        27 => art_asym(p),
        28 => art_house_curve(p),
        29 => art_xo_slopes(p),
        30 => art_db_power(p),
        31 => art_crit_dist(p),
        32 => art_gap_leak(p),
        33 => art_mono_comb(p),
        _ => super::guide_art_fourth::build_fourth(lab, p),
    }
}

fn art_air_gap(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wall, mut gap, mut panel, mut wave) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wall.rect(28.0, 14.0, 6.0, 68.0);
    gap.dashed_line(34.0, 48.0, 88.0, 48.0, 3.0, 3.0);
    panel.rect(88.0, 22.0, 24.0, 52.0);
    let pts: Vec<(f64, f64)> = (0..=48)
        .map(|i| {
            let u = i as f64 / 48.0;
            (34.0 + u * 198.0, 48.0 - (u * std::f64::consts::PI * 0.5).sin() * 24.0)
        })
        .collect();
    wave.polyline(&pts, false);
    let layers = vec![
        fill_layer(wall.finish(), p.wall, 0.92),
        stroke_layer(gap.finish(), p.amber, 1.5, 0.9),
        fill_layer(panel.finish(), p.green, 0.48),
        stroke_layer(wave.finish(), p.blue, 2.2, 0.95),
    ];
    let caps = vec![
        cap(31.0, 86.0, "Wall", p.muted, false),
        cap(61.0, 36.0, "Air gap", p.amber, true),
        cap(100.0, 86.0, "Panel", p.green, true),
        cap(196.0, 14.0, "Fastest air (λ/4)", p.blue, true),
    ];
    (layers, caps)
}

fn art_desk(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut desk, mut spk, mut ear, mut dir, mut bnc) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    desk.rect(36.0, 62.0, 188.0, 6.0);
    spk.rect(50.0, 34.0, 18.0, 26.0);
    ear.circle(204.0, 36.0, 6.5, 20);
    dir.line(68.0, 44.0, 198.0, 36.0);
    bnc.dashed_line(68.0, 44.0, 130.0, 62.0, 3.0, 3.0);
    bnc.dashed_line(130.0, 62.0, 198.0, 36.0, 3.0, 3.0);
    let layers = vec![
        fill_layer(desk.finish(), p.wall, 0.92),
        fill_layer(spk.finish(), p.blue, 0.95),
        stroke_layer(ear.finish(), p.green, 2.0, 0.95),
        stroke_layer(dir.finish(), p.blue, 2.0, 0.9),
        stroke_layer(bnc.finish(), p.red, 1.8, 0.9),
    ];
    let caps = vec![
        cap(59.0, 18.0, "Spk", p.blue, true),
        cap(204.0, 18.0, "Ears", p.green, true),
        cap(130.0, 82.0, "Desk bounce", p.red, true),
        cap(130.0, 22.0, "Direct", p.blue, false),
    ];
    (layers, caps)
}

fn art_lift_sub(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut floor, mut ceil, mut sub, mut drv, mut arr) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    ceil.rect(24.0, 10.0, 212.0, 4.0);
    floor.rect(24.0, 82.0, 212.0, 4.0);
    sub.rect(92.0, 36.0, 30.0, 30.0);
    drv.circle(107.0, 51.0, 4.5, 16);
    arr.line(107.0, 66.0, 107.0, 82.0);
    arrow_head(&mut arr, 107.0, 66.0, 0.0, -1.0, 4.5);
    let layers = vec![
        fill_layer(ceil.finish(), p.wall, 0.9),
        fill_layer(floor.finish(), p.wall, 0.9),
        fill_layer(sub.finish(), p.violet, 0.45),
        fill_layer(drv.finish(), p.violet, 1.0),
        stroke_layer(arr.finish(), p.amber, 1.8, 0.95),
    ];
    let caps = vec![
        cap(176.0, 36.0, "Top edge", p.muted, false),
        cap(180.0, 52.0, "Driver centre", p.violet, true),
        cap(172.0, 72.0, "Lift (bottom)", p.amber, true),
    ];
    (layers, caps)
}

fn art_openings(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wall, mut b_in, mut b_out, mut t_ref) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wall.rect(126.0, 12.0, 6.0, 20.0);
    wall.rect(126.0, 64.0, 6.0, 20.0);
    b_in.sine_wave(22.0, 124.0, 48.0, 12.0, 2.0, 0.0, 36, false);
    b_out.sine_wave(134.0, 238.0, 48.0, 11.0, 2.0, 0.0, 36, false);
    t_ref.sine_wave(26.0, 120.0, 22.0, 6.0, 4.0, 0.0, 36, true);
    let layers = vec![
        fill_layer(wall.finish(), p.wall, 0.92),
        stroke_layer(b_in.finish(), p.violet, 2.0, 0.92),
        stroke_layer(b_out.finish(), p.green, 2.0, 0.92),
        stroke_layer(t_ref.finish(), p.blue, 1.4, 0.8),
    ];
    let caps = vec![
        cap(70.0, 82.0, "Inside room", p.muted, false),
        cap(188.0, 82.0, "Escapes out!", p.green, true),
        cap(72.0, 12.0, "Glass/drapes bounce or soak", p.blue, false),
    ];
    (layers, caps)
}

fn art_sub_delay(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut m, mut s, mut lag, mut ln) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    m.rect(34.0, 24.0, 96.0, 16.0);
    s.rect(34.0, 52.0, 82.0, 16.0);
    lag.rect(116.0, 52.0, 74.0, 16.0);
    ln.dashed_line(190.0, 14.0, 190.0, 80.0, 3.0, 3.0);
    let layers = vec![
        fill_layer(m.finish(), p.blue, 0.85),
        fill_layer(s.finish(), p.violet, 0.82),
        fill_layer(lag.finish(), p.red, 0.85),
        stroke_layer(ln.finish(), p.green, 1.6, 0.9),
    ];
    let caps = vec![
        cap(82.0, 14.0, "Main distance", p.blue, true),
        cap(74.0, 82.0, "Sub dist", p.violet, false),
        cap(153.0, 82.0, "+ Filter lag!", p.red, true),
        cap(214.0, 46.0, "Match\nhere", p.green, true),
    ];
    (layers, caps)
}

fn art_asym(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wl, mut wr, mut l, mut r, mut img) =
        (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wl.rect(26.0, 14.0, 6.0, 68.0);
    wr.rect(228.0, 14.0, 6.0, 20.0);
    wr.rect(228.0, 62.0, 6.0, 20.0);
    l.circle(58.0, 48.0, 7.0, 20);
    r.circle(196.0, 48.0, 7.0, 20);
    img.circle(102.0, 26.0, 5.0, 16);
    let layers = vec![
        fill_layer(wl.finish(), p.wall, 0.92),
        fill_layer(wr.finish(), p.wall, 0.92),
        fill_layer(l.finish(), p.blue, 1.0),
        fill_layer(r.finish(), p.red, 1.0),
        fill_layer(img.finish(), p.amber, 1.0),
    ];
    let caps = vec![
        cap(58.0, 72.0, "Close wall", p.blue, true),
        cap(196.0, 72.0, "Open side", p.red, true),
        cap(136.0, 16.0, "Voice pulls left", p.amber, true),
    ];
    (layers, caps)
}

fn art_house_curve(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut flat, mut heard, mut tilt) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    flat.dashed_line(24.0, 42.0, 236.0, 42.0, 3.0, 3.0);
    let hpts: Vec<(f64, f64)> = (0..=36)
        .map(|i| {
            let u = i as f64 / 36.0;
            (24.0 + u * 212.0, 76.0 - (u * 2.1).min(1.0) * 34.0)
        })
        .collect();
    let tpts: Vec<(f64, f64)> = (0..=36)
        .map(|i| {
            let u = i as f64 / 36.0;
            (24.0 + u * 212.0, 22.0 + u * 24.0)
        })
        .collect();
    heard.polyline(&hpts, false);
    tilt.polyline(&tpts, false);
    let layers = vec![
        stroke_layer(flat.finish(), p.muted, 1.4, 0.7),
        stroke_layer(heard.finish(), p.red, 2.2, 0.92),
        stroke_layer(tilt.finish(), p.green, 2.2, 0.95),
    ];
    let caps = vec![
        cap(84.0, 14.0, "House curve tilt", p.green, true),
        cap(190.0, 32.0, "Flat sweep", p.muted, false),
        cap(76.0, 84.0, "Quiet = thin bass", p.red, true),
    ];
    (layers, caps)
}

fn art_xo_slopes(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut lp, mut hp, mut sum) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    let lpts: Vec<(f64, f64)> = (0..=32)
        .map(|i| {
            let u = i as f64 / 32.0;
            (24.0 + u * 212.0, 28.0 + (1.0 / (1.0 + (-(u - 0.5) * 12.0).exp())) * 46.0)
        })
        .collect();
    let hpts: Vec<(f64, f64)> = (0..=32)
        .map(|i| {
            let u = i as f64 / 32.0;
            (24.0 + u * 212.0, 74.0 - (1.0 / (1.0 + (-(u - 0.5) * 12.0).exp())) * 46.0)
        })
        .collect();
    lp.polyline(&lpts, true);
    hp.polyline(&hpts, false);
    sum.line(24.0, 28.0, 236.0, 28.0);
    let layers = vec![
        stroke_layer(lp.finish(), p.violet, 1.8, 0.85),
        stroke_layer(hp.finish(), p.blue, 1.8, 0.85),
        stroke_layer(sum.finish(), p.green, 2.5, 1.0),
    ];
    let caps = vec![
        cap(130.0, 14.0, "Flat combined sum", p.green, true),
        cap(66.0, 84.0, "Sub LPF", p.violet, false),
        cap(194.0, 84.0, "Mains HPF", p.blue, false),
    ];
    (layers, caps)
}

fn art_db_power(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut w1, mut w2, mut l2) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    w1.rect(34.0, 22.0, 20.0, 14.0);
    w2.rect(34.0, 48.0, 196.0, 14.0);
    l2.rect(34.0, 72.0, 72.0, 10.0);
    let layers = vec![
        fill_layer(w1.finish(), p.blue, 0.85),
        fill_layer(w2.finish(), p.red, 0.85),
        fill_layer(l2.finish(), p.green, 0.9),
    ];
    let caps = vec![
        cap(118.0, 29.0, "10 W = 1× loud", p.blue, false),
        cap(132.0, 55.0, "100 W (10× watts!)", p.red, true),
        cap(160.0, 77.0, "Only 2× loud", p.green, true),
    ];
    (layers, caps)
}

fn art_crit_dist(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut dir, mut rev, mut dc) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    let pts: Vec<(f64, f64)> = (0..=28)
        .map(|i| {
            let u = i as f64 / 28.0;
            (26.0 + u * 208.0, 18.0 + u.powf(0.65) * 58.0)
        })
        .collect();
    dir.polyline(&pts, false);
    rev.dashed_line(26.0, 48.0, 234.0, 48.0, 3.0, 3.0);
    dc.dashed_line(118.0, 14.0, 118.0, 82.0, 3.0, 3.0);
    let layers = vec![
        stroke_layer(rev.finish(), p.red, 1.8, 0.9),
        stroke_layer(dir.finish(), p.blue, 2.4, 0.95),
        stroke_layer(dc.finish(), p.amber, 1.4, 0.85),
    ];
    let caps = vec![
        cap(68.0, 18.0, "Direct", p.blue, true),
        cap(196.0, 38.0, "Flat echo", p.red, true),
        cap(118.0, 84.0, "d_c", p.amber, true),
    ];
    (layers, caps)
}

fn art_gap_leak(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut wall, mut wi, mut wo) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    wall.rect(126.0, 12.0, 10.0, 30.0);
    wall.rect(126.0, 52.0, 10.0, 32.0);
    wi.sine_wave(24.0, 122.0, 47.0, 14.0, 2.2, 0.0, 36, false);
    wo.sine_wave(140.0, 236.0, 47.0, 11.0, 2.2, 0.0, 36, true);
    let layers = vec![
        fill_layer(wall.finish(), p.wall, 0.95),
        stroke_layer(wi.finish(), p.blue, 2.1, 0.92),
        stroke_layer(wo.finish(), p.red, 2.1, 0.92),
    ];
    let caps = vec![
        cap(131.0, 86.0, "1% gap", p.red, true),
        cap(68.0, 18.0, "45 dB wall", p.muted, false),
        cap(192.0, 18.0, "Drops to ~20 dB!", p.red, true),
    ];
    (layers, caps)
}

fn art_mono_comb(p: &Pal) -> (Vec<LearningLayer>, Vec<LearningCaption>) {
    let (mut s1, mut s2, mut head, mut comb) = (SvgBuf::new(), SvgBuf::new(), SvgBuf::new(), SvgBuf::new());
    s1.circle(78.0, 22.0, 6.0, 18);
    s2.circle(182.0, 22.0, 6.0, 18);
    head.circle(152.0, 64.0, 6.0, 18);
    comb.dashed_line(78.0, 28.0, 152.0, 60.0, 3.0, 3.0);
    comb.dashed_line(182.0, 28.0, 152.0, 60.0, 3.0, 3.0);
    let layers = vec![
        fill_layer(s1.finish(), p.blue, 0.95),
        fill_layer(s2.finish(), p.red, 0.95),
        stroke_layer(head.finish(), p.amber, 2.0, 0.95),
        stroke_layer(comb.finish(), p.muted, 1.4, 0.85),
    ];
    let caps = vec![
        cap(78.0, 8.0, "Spk 1", p.blue, true),
        cap(182.0, 8.0, "Spk 2", p.red, true),
        cap(130.0, 83.0, "Tiny shift = voice dips", p.amber, true),
    ];
    (layers, caps)
}
