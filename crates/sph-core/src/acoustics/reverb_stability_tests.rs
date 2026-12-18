//! How much the traced reverberation time at 125 Hz moves when a rug is laid: the rug absorbs
//! what the floor absorbs at 125 Hz and only scatters more. A measurement, run on request:
//! `cargo test -p sph-core --release -- --ignored --nocapture reverb_stability`.

use super::*;
use crate::planner::{Layout, LayoutPreset};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// The seeds of the measurement.
const SEEDS: [u64; 8] = [0x5EED_AC05, 1, 2, 3, 0xDEAD_BEEF, 0x1234_5678_9ABC_DEF0, 77, 4096];

/// The traced reverberation time per band for each of [`SEEDS`], and the mean run time of one
/// simulation, ms.
fn traced(lay: &Layout, rays: usize) -> (Vec<Bands>, f64) {
    let start = Instant::now();
    let out = SEEDS
        .iter()
        .map(|&seed| simulate(lay, &SimOptions { rays, seed }, &AtomicBool::new(false)).expect("not cancelled").rt60)
        .collect();
    (out, start.elapsed().as_secs_f64() * 1000.0 / SEEDS.len() as f64)
}

#[test]
#[ignore = "a measurement, not a check: prints the numbers"]
fn reverb_stability_at_125_hz_when_a_rug_is_laid() {
    assert_eq!(RUG.alpha[0], FLOOR.alpha[0], "the rug and the floor absorb the same at 125 Hz");
    let mut bare = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
    bare.rt60_s = Liveliness::Bare.rt60_s();
    let mut rug = bare.clone();
    rug.objects.push(RoomObject::sized(ObjectKind::Rug, 0.25, 0.25, 4.0, 5.5));
    let rays = SimOptions::default().rays;
    let ((t0, ms0), (t1, ms1)) = (traced(&bare, rays), traced(&rug, rays));
    let diff: Vec<f64> = t0.iter().zip(&t1).map(|(a, b)| b[0] - a[0]).collect();
    let n = diff.len() as f64;
    let mean = diff.iter().sum::<f64>() / n;
    let spread = (diff.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    let largest = diff.iter().fold(0.0f64, |m, d| m.max(d.abs()));
    println!("box room, {rays} rays: {ms0:.1} ms bare, {ms1:.1} ms with the rug, per simulation");
    println!("125 Hz, rug minus bare: mean {mean:+.4} s, spread {spread:.4} s, largest {largest:.4} s");
    println!("each seed: {diff:+.4?}");
}
