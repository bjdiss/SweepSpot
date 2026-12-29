use super::*;
use std::time::Instant;

pub(super) fn living_room() -> RoomDims {
    ROOM_PRESETS[2].1
}

/// The map's value at its best cell.
pub(super) fn value_at_best(map: &Heatmap, room: RoomDims) -> f64 {
    let (bx, by) = map.best.expect("best cell");
    let i = ((bx / room.width * map.nx as f64) as usize).min(map.nx - 1);
    let j = ((by / room.length * map.ny as f64) as usize).min(map.ny - 1);
    map.values[j * map.nx + i]
}

#[test]
fn presets_are_inside_room_and_symmetric() {
    let all_presets =
        [LayoutPreset::Stereo, LayoutPreset::StereoSub, LayoutPreset::StereoTwoSubs, LayoutPreset::Surround51];
    for &(_, room) in &ROOM_PRESETS {
        for preset in all_presets {
            let lay = Layout::preset(room, preset);
            assert!(lay.seat.x >= 0.05 && lay.seat.x <= room.width - 0.05);
            assert!(lay.seat.y >= 0.05 && lay.seat.y <= room.length - 0.05);
            assert!(lay.seat.z >= 0.05 && lay.seat.z <= room.height - 0.05);
            assert!((lay.seat.x - room.width * 0.5).abs() < 1e-9);
            for sp in &lay.speakers {
                assert!(sp.pos.x >= 0.05 && sp.pos.x <= room.width - 0.05, "{preset:?} {sp:?}");
                assert!(sp.pos.y >= 0.05 && sp.pos.y <= room.length - 0.05, "{preset:?} {sp:?}");
                assert!(sp.pos.z >= 0.05 && sp.pos.z <= room.height - 0.05, "{preset:?} {sp:?}");
            }
            // Check every mirror pair is symmetric about the room centre line.
            for (i, sp) in lay.speakers.iter().enumerate() {
                if let Some(j) = lay.mirror_of(i) {
                    let p = lay.speakers[j].pos;
                    assert!((sp.pos.x + p.x - room.width).abs() < 1e-9, "{preset:?} {i} {j}");
                    assert!((sp.pos.y - p.y).abs() < 1e-9, "{preset:?} {i} {j}");
                    assert!((sp.pos.z - p.z).abs() < 1e-9, "{preset:?} {i} {j}");
                }
            }
            if preset == LayoutPreset::StereoTwoSubs {
                let subs: Vec<_> = lay.speakers.iter().filter(|s| s.role.is_sub()).collect();
                assert_eq!(subs.len(), 2);
                assert!((subs[0].pos.x + subs[1].pos.x - room.width).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn mirror_of_and_spot_for_new_and_clamp() {
    let mut lay = Layout::preset(living_room(), LayoutPreset::Surround51);
    assert_eq!(lay.mirror_of(0), Some(1));
    assert_eq!(lay.mirror_of(1), Some(0));
    assert_eq!(lay.mirror_of(2), None); // Center
    assert_eq!(lay.mirror_of(3), None); // Sub
    assert_eq!(lay.mirror_of(4), Some(5)); // SL <-> SR
    assert_eq!(lay.mirror_of(5), Some(4));
    assert_eq!(lay.mirror_of(99), None);

    // Adding a new Sub must not land on top of existing speakers or seat.
    let p = lay.spot_for_new(Role::Sub);
    assert!(p.x >= 0.05 && p.x <= lay.room.width - 0.05);
    assert!(p.y >= 0.05 && p.y <= lay.room.length - 0.05);
    for sp in &lay.speakers {
        assert!((p.x - sp.pos.x).hypot(p.y - sp.pos.y) >= 0.30, "{p:?} vs {:?}", sp.pos);
    }

    // Shrinking the room and clamping brings everything inside with >= 5 cm margin.
    lay.room = RoomDims::new(2.5, 3.0, 2.2);
    lay.clamp_into_room();
    assert!(lay.seat.x >= 0.05 && lay.seat.x <= 2.45);
    assert!(lay.seat.y >= 0.05 && lay.seat.y <= 2.95);
    for sp in &lay.speakers {
        assert!(sp.pos.x >= 0.05 && sp.pos.x <= 2.45);
        assert!(sp.pos.y >= 0.05 && sp.pos.y <= 2.95);
        assert!(sp.pos.z >= 0.05 && sp.pos.z <= 2.15);
    }
}

#[test]
fn analyze_scores_curve_modes_reflections_and_boundaries() {
    let lay = Layout::preset(living_room(), LayoutPreset::StereoSub);
    let a = analyze(&lay);
    assert!(a.scores.overall.is_finite() && (0.0..=100.0).contains(&a.scores.overall));
    assert!(a.scores.bass.is_finite() && (0.0..=100.0).contains(&a.scores.bass));
    assert!(a.scores.boundary.is_finite() && (0.0..=100.0).contains(&a.scores.boundary));
    assert!(a.scores.rough_db.is_finite() && a.scores.rough_db >= 0.0);
    assert!(a.scores.consistency.is_some_and(|c| c.is_finite() && (0.0..=100.0).contains(&c)));
    assert!(a.scores.image.is_some_and(|im| im.is_finite() && (0.0..=100.0).contains(&im)));

    // Curve runs from 20 to 250 Hz, normalized over 40–160 Hz.
    assert!((a.curve.first().unwrap().0 - 20.0).abs() < 1e-6);
    assert!((a.curve.last().unwrap().0 - 250.0).abs() < 1e-6);
    assert!(a.curve.iter().all(|(f, db)| f.is_finite() && db.is_finite()));
    let mid: Vec<f64> = a.curve.iter().filter(|(f, _)| (40.0..=160.0).contains(f)).map(|(_, db)| *db).collect();
    let mean_mid = mid.iter().sum::<f64>() / mid.len() as f64;
    assert!(mean_mid.abs() < 1e-6, "mean over 40–160 Hz was {mean_mid}");

    // Modes: 8 lowest, valid labels and at_seat in 0..=1.
    assert_eq!(a.modes.len(), 8);
    assert!(a.modes.windows(2).all(|w| w[0].hz <= w[1].hz));
    assert!(a.modes.iter().all(|m| (0.0..=1.0).contains(&m.at_seat) && !m.label.is_empty()));
    assert_eq!(a.modes[0].label, "Length 1st");

    // Boundaries: one per non-sub speaker.
    assert_eq!(a.boundaries.len(), 2);

    // Reflections: two per non-sub speaker, lying strictly on Left (x=0) and Right (x=width) walls.
    assert_eq!(a.reflections.len(), 4);
    for r in &a.reflections {
        match r.wall {
            Wall::Left => assert!((r.x - 0.0).abs() < 1e-12),
            Wall::Right => assert!((r.x - lay.room.width).abs() < 1e-12),
            _ => panic!("unexpected reflection wall {:?}", r.wall),
        }
        assert!(r.y >= 0.0 && r.y <= lay.room.length);
        assert!(r.extra_m >= 0.0 && r.extra_m.is_finite());
    }

    assert!(a.tips.len() <= 5);
}

#[test]
fn symmetric_60_deg_image_beats_asymmetric() {
    let room = living_room();
    let mut sym = Layout::preset(room, LayoutPreset::Stereo);
    // Equilateral 60° triangle: seat at y = 3.2, speakers at y = 1.2 => dy = 2.0, half_dx = 2 / sqrt(3) ≈ 1.1547.
    sym.seat = Point3::new(room.width * 0.5, 3.2, 1.1);
    let half = 2.0 / 3.0_f64.sqrt();
    sym.speakers[0].pos = Point3::new(room.width * 0.5 - half, 1.2, 1.0);
    sym.speakers[1].pos = Point3::new(room.width * 0.5 + half, 1.2, 1.0);

    let a_sym = analyze(&sym);
    let img_sym = a_sym.scores.image.unwrap();
    assert!(img_sym >= 90.0, "expected >= 90, got {img_sym}");
    assert!((a_sym.stereo_angle_deg.unwrap() - 60.0).abs() < 0.1);
    assert!(a_sym.distance_diff_m.unwrap() < 1e-9);

    let mut asym = sym.clone();
    asym.speakers[0].pos.x -= 0.4;
    asym.speakers[0].pos.y += 0.35;
    let a_asym = analyze(&asym);
    let img_asym = a_asym.scores.image.unwrap();
    assert!(img_asym < img_sym - 20.0, "sym={img_sym}, asym={img_asym}");
}

#[test]
fn seat_at_50_percent_scores_worse_bass_than_38_percent() {
    // Classic 38 % rule physics check: at exactly 50 % of the room length every odd length
    // mode (1st, 3rd, 5th) has a pressure null at the seat (cos(n*pi/2) = 0), leaving deep
    // gaps between even modes. Sitting at 38 % of the length avoids that null and keeps
    // direct-to-reverberant ratio higher, scoring noticeably smoother bass — both on the
    // standard Stereo preset and even more clearly when speakers are near the front wall
    // (avoiding the 107 Hz front-wall SBIR canyon at y = 0.8 m).
    let room = living_room();

    let mut preset_50 = Layout::preset(room, LayoutPreset::Stereo);
    preset_50.seat.y = 0.50 * room.length;
    let mut preset_38 = preset_50.clone();
    preset_38.seat.y = 0.38 * room.length;
    let a50 = analyze(&preset_50);
    let a38 = analyze(&preset_38);
    assert!(
        a38.scores.bass > a50.scores.bass && a38.scores.rough_db < a50.scores.rough_db,
        "preset 38% bass {:.1} ({:.2} dB) vs 50% bass {:.1} ({:.2} dB)",
        a38.scores.bass,
        a38.scores.rough_db,
        a50.scores.bass,
        a50.scores.rough_db
    );

    let mut near_50 = preset_50;
    near_50.speakers[0].pos.y = 0.20;
    near_50.speakers[1].pos.y = 0.20;
    let mut near_38 = near_50.clone();
    near_38.seat.y = 0.38 * room.length;
    let b50 = analyze(&near_50);
    let b38 = analyze(&near_38);
    assert!(
        b38.scores.bass > b50.scores.bass + 10.0,
        "near-wall 38% bass {:.1} ({:.2} dB) vs 50% bass {:.1} ({:.2} dB)",
        b38.scores.bass,
        b38.scores.rough_db,
        b50.scores.bass,
        b50.scores.rough_db
    );
}

#[test]
fn kernel_matches_modal_model_transfer() {
    let room = living_room();
    let grid = BassGrid::new();
    let kernel = RoomKernel::new_with_objects(room, 0.4, &[], &grid);
    let sp = Point3::new(1.1, 0.8, 1.0);
    let rcv = Point3::new(2.25, 3.72, 1.1);
    let h_ref = kernel.model.transfer(&kernel.model.shapes(&sp), &kernel.model.shapes(&rcv), &grid.fine);
    let mut ref_pw = [0.0; FINE_POINTS];
    for (dst, (v, &f)) in ref_pw.iter_mut().zip(h_ref.iter().zip(&grid.fine)) {
        *dst = (v * bookshelf_hp(f)).norm_sqr();
    }
    let ref_db = smooth_sixth_oct(&ref_pw);
    let target_db = grid.target_curve(DEFAULT_BASS_SHELF_DB);
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.speakers = vec![PlannedSpeaker::new(Role::Left, sp)];
    let k_db = planner_sub::eval_bass_for_layout(&kernel, &lay, &[rcv], &target_db, &grid, SubEvalMode::Fixed).area_db;
    let max_err = ref_db.iter().zip(&k_db).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(max_err < 1e-11, "max err = {max_err}");
}

#[test]
fn heatmaps_area_variants_sub_surround_and_edge_cases() {
    let cancel = AtomicBool::new(false);
    let room = living_room();

    // Check fast-vs-direct agreement for area = 0, 1, 2 on both Seat and Speaker maps.
    for area in [0u8, 1, 2] {
        let mut lay = Layout::preset(room, LayoutPreset::StereoSub);
        lay.auto_align_subs = false;
        lay.area = area;
        let smap = heatmap(&lay, MapKind::Seat, 3.0, &cancel).unwrap();
        let (bx, by) = smap.best.unwrap();
        let mut at_best = lay.clone();
        at_best.seat.x = bx;
        at_best.seat.y = by;
        let fast = value_at_best(&smap, room);
        let direct = analyze(&at_best).scores.overall / 100.0;
        assert!((fast - direct).abs() < 1e-6, "Seat area={area}: fast={fast} direct={direct}");

        let spmap = heatmap(&lay, MapKind::Speaker { index: 2, mirror: true }, 3.0, &cancel).unwrap();
        // Sub is allowed behind the seat (y > seat.y).
        let ys: Vec<f64> = (0..spmap.ny).map(|j| (j as f64 + 0.5) * room.length / spmap.ny as f64).collect();
        let has_behind = ys
            .iter()
            .enumerate()
            .any(|(j, &y)| y > lay.seat.y + 0.8 && (0..spmap.nx).any(|i| spmap.values[j * spmap.nx + i].is_finite()));
        assert!(has_behind, "Subwoofer should be allowed behind the seat");
        let (sx, sy) = spmap.best.unwrap();
        let mut at_sub = lay.clone();
        at_sub.speakers[2].pos.x = sx;
        at_sub.speakers[2].pos.y = sy;
        let fast_s = value_at_best(&spmap, room);
        let direct_s = analyze(&at_sub).scores.overall / 100.0;
        assert!((fast_s - direct_s).abs() < 1e-6, "Sub area={area}: fast={fast_s} direct={direct_s}");
    }

    let mut lay51 = Layout::preset(room, LayoutPreset::Surround51);
    lay51.auto_align_subs = false;
    let sur_map = heatmap(&lay51, MapKind::Speaker { index: 4, mirror: true }, 3.0, &cancel).unwrap();
    let (sx, sy) = sur_map.best.unwrap();
    let mut at_sur = lay51.clone();
    at_sur.speakers[4].pos.x = sx;
    at_sur.speakers[4].pos.y = sy;
    at_sur.speakers[5].pos.x = 2.0 * lay51.seat.x - sx;
    at_sur.speakers[5].pos.y = sy;
    let fast_sur = value_at_best(&sur_map, room);
    let direct_sur = analyze(&at_sur).scores.overall / 100.0;
    assert!((fast_sur - direct_sur).abs() < 1e-6, "Surround: fast={fast_sur} direct={direct_sur}");

    // Unmirrored Left speaker heatmap agrees with direct analyze.
    let lay2 = Layout::preset(room, LayoutPreset::Stereo);
    let unmir = heatmap(&lay2, MapKind::Speaker { index: 0, mirror: false }, 3.0, &cancel).unwrap();
    let (lx, ly) = unmir.best.unwrap();
    let mut at_l = lay2.clone();
    at_l.speakers[0].pos.x = lx;
    at_l.speakers[0].pos.y = ly;
    let fast_l = value_at_best(&unmir, room);
    let direct_l = analyze(&at_l).scores.overall / 100.0;
    assert!((fast_l - direct_l).abs() < 1e-6, "Unmirrored L: fast={fast_l} direct={direct_l}");

    // Out-of-range speaker index and empty speaker layout do not panic.
    let bad = heatmap(&lay2, MapKind::Speaker { index: 99, mirror: true }, 3.0, &cancel).unwrap();
    assert!(bad.values.iter().all(|v| v.is_nan()) && bad.best.is_none());

    let mut empty = lay2;
    empty.speakers.clear();
    let a_empty = analyze(&empty);
    assert_eq!(a_empty.scores.overall, 0.0);
    assert_eq!(a_empty.curve.len(), OUT_POINTS);
    let f_empty = heatmap(&empty, MapKind::Frequency { hz: 60.0 }, 3.0, &cancel).unwrap();
    assert!(f_empty.values.iter().all(|&v| v == 0.0));
    assert_eq!(optimize(&empty, OptimizeWhat { seat: true, mains: true, subs: true }, &cancel), Some(empty));
}

#[test]
fn boundary_power_reproduces_allison() {
    // In free space the power is 0 dB; against three surfaces at low frequencies, +9 dB.
    let far = boundary_power_db(50.0, 50.0, 50.0);
    assert!(far.iter().all(|v| v.abs() < 0.3), "{far:?}");
    let corner = boundary_power_db(0.01, 0.01, 0.01);
    assert!((corner[0] - 10.0 * 8f64.log10()).abs() < 0.1, "{}", corner[0]);
    // Equal distances to the floor and two walls: one deep dip near 100 Hz (Allison's case).
    let equal = boundary_power(1.0, 1.0, 1.0);
    assert!(equal.dip_db < -9.0 && (85.0..125.0).contains(&equal.dip_hz), "{equal:?}");
    assert!(equal.quality < 0.05);
    // Staggered distances spread it out; close to a wall, the dip moves up out of the band.
    let staggered = boundary_power(0.75, 0.45, 1.05);
    assert!(staggered.dip_db > -4.0 && staggered.quality > 0.75, "{staggered:?}");
    let flush = boundary_power(0.6, 0.1, 0.9);
    assert!(flush.quality > staggered.quality, "{flush:?}");
    // The suggested end-wall distances beat the equal ones and leave room for the cabinet.
    let (near, far) = better_end_distances(1.0, 1.0, 0.25, 6.0);
    let (near, far) = (near.unwrap(), far.unwrap());
    assert!(near.0 >= 0.3 - 1e-9 && near.0 <= 0.6 && near.1 > equal.quality + 0.3, "{near:?}");
    assert!(far.0 >= 0.65 && far.1 > equal.quality + 0.3, "{far:?}");

    // In a layout: staggering the distances raises the boundary score.
    let room = living_room();
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.speakers[0].pos = Point3::new(1.0, 1.0, 1.0);
    lay.speakers[1].pos = Point3::new(room.width - 1.0, 1.0, 1.0);
    let worst = analyze(&lay);
    let b = worst.boundaries[0];
    assert_eq!((b.side, b.end), ((Wall::Left, 1.0), (Wall::Front, 1.0)));
    assert!((b.floor_m - 1.0).abs() < 1e-12 && b.dip_db < -9.0);
    lay.speakers[0].pos.y = 0.45;
    lay.speakers[1].pos.y = 0.45;
    lay.speakers[0].pos.x = 0.75;
    lay.speakers[1].pos.x = room.width - 0.75;
    assert!(analyze(&lay).scores.boundary > worst.scores.boundary + 40.0);
}

#[test]
fn modes_ring_longest_on_the_axes_and_proportions_are_checked() {
    let a = analyze(&Layout::default());
    let rt = Layout::default().rt60_s;
    for m in &a.modes {
        let axial = m.n.iter().filter(|&&k| k > 0).count() == 1;
        assert!(m.t60_s >= rt - 1e-9, "{m:?}");
        if axial {
            assert!(m.t60_s > 1.2 * rt, "{m:?}");
        }
    }
    // Schroeder frequency of a 70 m³ room at 0.4 s: ≈ 150 Hz.
    assert!((a.schroeder_hz - 2000.0 * (rt / 70.2f64).sqrt()).abs() < 1e-6, "{}", a.schroeder_hz);
    // 4 × 4 × 2 m: equal width and length, and 2:1 against the height.
    let (hz, ma, mb) = coincident_axial_modes(RoomDims::new(4.0, 4.0, 2.0)).unwrap();
    assert!((hz - SPEED_OF_SOUND / 8.0).abs() < 1e-9, "{hz} {ma:?} {mb:?}");
    // 4.5 × 6 × 2.6 m (3:4, not a whole-number ratio) and 4.2 × 5.5 × 2.5: nothing to report.
    assert!(coincident_axial_modes(living_room()).is_none());
    assert!(coincident_axial_modes(RoomDims::new(4.2, 5.5, 2.5)).is_none());
    let mut lay = Layout::preset(RoomDims::new(4.0, 6.0, 2.0), LayoutPreset::Stereo);
    lay.rt60_s = 0.4;
    assert!(analyze(&lay).tips.iter().any(|t| t.text.contains("proportions")));
}

#[test]
fn tips_cover_warnings_and_good_news() {
    let room = living_room();
    // Problematic layout: seat near the back wall, and the woofers 1 m from the front wall, the
    // side walls and the floor alike (Allison's worst case).
    let mut bad = Layout::preset(room, LayoutPreset::Stereo);
    bad.seat.y = room.length - 0.30;
    bad.speakers[0].pos = Point3::new(1.0, 1.0, 1.0);
    bad.speakers[1].pos = Point3::new(room.width - 1.0, 1.0, 1.0);
    let a_bad = analyze(&bad);
    assert!(a_bad.tips.iter().any(|t| t.kind == TipKind::Warn && t.text.contains("back wall")));
    assert!(a_bad.tips.iter().any(|t| t.kind == TipKind::Warn
        && t.full().contains("Left and right sit")
        && t.full().contains("front wall")
        && t.full().contains("similar distances")));

    // Seat in the exact middle of the room triggers the 50 % warning.
    let mut mid = Layout::preset(room, LayoutPreset::Stereo);
    mid.seat.y = 0.50 * room.length;
    let a_mid = analyze(&mid);
    assert!(a_mid.tips.iter().any(|t| t.kind == TipKind::Warn && t.text.contains("middle of the room")));

    // Spot-on 60° triangle gives Good news.
    let mut good = Layout::preset(room, LayoutPreset::Stereo);
    good.seat = Point3::new(room.width * 0.5, 2.8, 1.1);
    let half = (2.8 - 0.2) * 30.0_f64.to_radians().tan();
    good.speakers[0].pos = Point3::new(room.width * 0.5 - half, 0.2, 1.0);
    good.speakers[1].pos = Point3::new(room.width * 0.5 + half, 0.2, 1.0);
    let a_good = analyze(&good);
    assert!(a_good.tips.iter().any(|t| t.kind == TipKind::Good && t.text.contains("Stereo triangle")));
}

#[test]
fn heatmaps_sizes_nan_rules_consistency_and_cancel() {
    let mut lay = Layout::preset(living_room(), LayoutPreset::StereoSub);
    lay.auto_align_subs = false;
    let cancel = AtomicBool::new(false);

    // Seat heatmap.
    let smap = heatmap(&lay, MapKind::Seat, 4.0, &cancel).unwrap();
    assert_eq!(smap.values.len(), smap.nx * smap.ny);
    assert!(smap.nx <= 96 && smap.ny <= 96);
    assert!(smap.phase.is_none());
    assert!(smap.values.iter().all(|v| v.is_finite()), "the seat map scores every spot");
    assert!(smap.values.iter().filter(|v| v.is_finite()).all(|&v| (0.0..=1.0).contains(&v)));
    let (bx, by) = smap.best.expect("best seat cell");
    assert!(bx >= 0.3 && bx <= lay.room.width - 0.3);
    assert!(by >= 0.3 && by <= lay.room.length - 0.3);
    assert!(by >= lay.speakers[0].pos.y + 0.6);
    let cur = smap.current.unwrap();
    let direct = analyze(&lay).scores.overall / 100.0;
    assert!((cur - direct).abs() < 1e-9, "cur={cur} direct={direct}");

    // Verify the fast separable Seat evaluator agrees with analyze() at the best cell.
    let mut at_best = lay.clone();
    at_best.seat.x = bx;
    at_best.seat.y = by;
    let best_cell_val = value_at_best(&smap, lay.room);
    let direct_best = analyze(&at_best).scores.overall / 100.0;
    assert!((best_cell_val - direct_best).abs() < 1e-6, "fast={best_cell_val} direct={direct_best}");

    // Speaker heatmap with mirror.
    let spmap = heatmap(&lay, MapKind::Speaker { index: 0, mirror: true }, 4.0, &cancel).unwrap();
    assert_eq!(spmap.values.len(), spmap.nx * spmap.ny);
    assert!(spmap.values.iter().all(|v| v.is_finite()), "the speaker map scores every spot");
    let (sx, sy) = spmap.best.expect("best speaker cell");
    assert!(sx >= 0.1 && sx <= lay.room.width - 0.1);
    assert!(sy >= 0.1 && sy <= lay.room.length - 0.1);
    assert!((sx - lay.seat.x).hypot(sy - lay.seat.y) >= 0.7 - 1e-9);
    assert!((sx - lay.seat.x).abs() >= 0.3);
    let mut at_sp_best = lay.clone();
    at_sp_best.speakers[0].pos.x = sx;
    at_sp_best.speakers[0].pos.y = sy;
    at_sp_best.speakers[1].pos.x = 2.0 * lay.seat.x - sx;
    at_sp_best.speakers[1].pos.y = sy;
    let sp_best_val = value_at_best(&spmap, lay.room);
    let sp_direct = analyze(&at_sp_best).scores.overall / 100.0;
    assert!((sp_best_val - sp_direct).abs() < 1e-6, "fast={sp_best_val} direct={sp_direct}");

    // Frequency map.
    let fmap = heatmap(&lay, MapKind::Frequency { hz: 57.0 }, 4.0, &cancel).unwrap();
    assert_eq!(fmap.values.len(), fmap.nx * fmap.ny);
    assert!(fmap.values.iter().all(|v| v.is_finite()));
    let mean_pow = fmap.values.iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>() / fmap.values.len() as f64;
    assert!((mean_pow - 1.0).abs() < 1e-9, "mean linear power {mean_pow} != 1.0");
    let ph = fmap.phase.as_ref().unwrap();
    assert_eq!(ph.len(), fmap.nx * fmap.ny);
    assert!(ph.iter().all(|&p| p.is_finite() && (-PI - 1e-9..=PI + 1e-9).contains(&p)));
    assert!(fmap.best.is_none() && fmap.current.is_none());

    // Clamping at <= 96 cells per side even for high resolution.
    let hi = heatmap(&lay, MapKind::Frequency { hz: 60.0 }, 50.0, &cancel).unwrap();
    assert!(hi.nx <= 96 && hi.ny <= 96);

    // Cancellation returns None.
    let cancelled = AtomicBool::new(true);
    assert!(heatmap(&lay, MapKind::Seat, 4.0, &cancelled).is_none());
    assert!(heatmap(&lay, MapKind::Speaker { index: 0, mirror: true }, 4.0, &cancelled).is_none());
    assert!(heatmap(&lay, MapKind::Frequency { hz: 60.0 }, 4.0, &cancelled).is_none());
}

#[test]
fn optimize_never_lowers_overall_and_respects_constraints() {
    let lay = Layout::preset(living_room(), LayoutPreset::StereoSub);
    let before = analyze(&lay).scores.overall;
    let cancel = AtomicBool::new(false);

    let what_all = OptimizeWhat { seat: true, mains: true, subs: true };
    let opt = optimize(&lay, what_all, &cancel).unwrap();
    let after = analyze(&opt).scores.overall;
    assert!(after >= before - 1e-9, "before={before}, after={after}");
    assert!(after > before + 5.0, "expected meaningful improvement: before={before:.1}, after={after:.1}");
    // Seat stayed on the room's centre line.
    assert!((opt.seat.x - lay.room.width * 0.5).abs() < 1e-9);
    // L/R stayed mirrored about seat.x and in front of seat.
    assert!((opt.speakers[0].pos.x + opt.speakers[1].pos.x - 2.0 * opt.seat.x).abs() < 1e-9);
    assert!((opt.speakers[0].pos.y - opt.speakers[1].pos.y).abs() < 1e-9);
    assert!(opt.speakers[0].pos.y <= opt.seat.y - 0.5 + 1e-9);
    for sp in &opt.speakers {
        assert!(sp.pos.x >= 0.1 - 1e-9 && sp.pos.x <= lay.room.width - 0.1 + 1e-9);
        assert!(sp.pos.y >= 0.1 - 1e-9 && sp.pos.y <= lay.room.length - 0.1 + 1e-9);
    }

    // Subs-only must leave seat and mains untouched.
    let what_sub = OptimizeWhat { seat: false, mains: false, subs: true };
    let opt_sub = optimize(&lay, what_sub, &cancel).unwrap();
    assert_eq!(opt_sub.seat, lay.seat);
    assert_eq!(opt_sub.speakers[0], lay.speakers[0]);
    assert_eq!(opt_sub.speakers[1], lay.speakers[1]);
    assert!(analyze(&opt_sub).scores.overall >= before - 1e-9);

    // Cancelled returns None.
    let cancelled = AtomicBool::new(true);
    assert!(optimize(&lay, what_all, &cancelled).is_none());
}

#[test]
#[ignore]
fn timing_benchmarks() {
    let cancel = AtomicBool::new(false);

    let lay_51 = Layout::preset(ROOM_PRESETS[3].1, LayoutPreset::Surround51);
    let t0 = Instant::now();
    let mut a_last = Analysis::default();
    for _ in 0..10 {
        a_last = analyze(&lay_51);
    }
    let analyze_ms = t0.elapsed().as_secs_f64() * 1000.0 / 10.0;

    let lay_21 = Layout::preset(ROOM_PRESETS[2].1, LayoutPreset::StereoSub);

    let t1 = Instant::now();
    let smap = heatmap(&lay_21, MapKind::Seat, 10.0, &cancel).unwrap();
    let seat_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    let spmap = heatmap(&lay_21, MapKind::Speaker { index: 0, mirror: true }, 10.0, &cancel).unwrap();
    let speaker_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    let fmap = heatmap(&lay_21, MapKind::Frequency { hz: 57.0 }, 10.0, &cancel).unwrap();
    let freq_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let t4 = Instant::now();
    let opt = optimize(&lay_21, OptimizeWhat { seat: true, mains: true, subs: true }, &cancel).unwrap();
    let opt_ms = t4.elapsed().as_secs_f64() * 1000.0;

    let corner = lay_21.arrange(Anchor::FrontLeft);
    let t5 = Instant::now();
    let cmap = heatmap(&corner, MapKind::Speaker { index: 0, mirror: true }, 10.0, &cancel).unwrap();
    let corner_map_ms = t5.elapsed().as_secs_f64() * 1000.0;
    let t6 = Instant::now();
    let copt = optimize(&corner, OptimizeWhat { seat: true, mains: true, subs: true }, &cancel).unwrap();
    let corner_opt_ms = t6.elapsed().as_secs_f64() * 1000.0;

    println!("=== Room Planner Timings ===");
    println!("heatmap Speaker, corner ({}x{}):       {corner_map_ms:.2} ms", cmap.nx, cmap.ny);
    println!(
        "optimize, corner:                     {corner_opt_ms:.2} ms  (overall {:.1} -> {:.1})",
        analyze(&corner).scores.overall,
        analyze(&copt).scores.overall
    );
    println!("analyze (5.1, 5x7 m):                 {analyze_ms:.2} ms  (overall {:.1})", a_last.scores.overall);
    println!("heatmap Seat (2.1, 4.5x6 m, {}x{}):   {seat_ms:.2} ms  (best {:?})", smap.nx, smap.ny, smap.best);
    println!("heatmap Speaker (2.1, 4.5x6 m, {}x{}):{speaker_ms:.2} ms  (best {:?})", spmap.nx, spmap.ny, spmap.best);
    println!("heatmap Freq (2.1, 4.5x6 m, {}x{}):   {freq_ms:.2} ms", fmap.nx, fmap.ny);
    println!(
        "optimize (2.1, 4.5x6 m):              {opt_ms:.2} ms  (overall {:.1} -> {:.1})",
        analyze(&lay_21).scores.overall,
        analyze(&opt).scores.overall
    );
}

#[test]
fn best_seat_stays_near_the_centre_line_of_a_stereo_pair() {
    // Regression: with the pair pushed to the front corners, smooth bass at a seat against a
    // side wall used to outweigh a stereo image of zero and win the seat map.
    let mut lay = Layout::preset(living_room(), LayoutPreset::StereoSub);
    let (li, ri) = find_lr(&lay.speakers).unwrap();
    lay.speakers[li].pos = Point3::new(0.66, 0.14, 1.0);
    lay.speakers[ri].pos = Point3::new(3.84, 0.14, 1.0);
    let cancel = AtomicBool::new(false);
    let map = heatmap(&lay, MapKind::Seat, 10.0, &cancel).unwrap();
    let (bx, _) = map.best.unwrap();
    assert!((bx - 2.25).abs() < 0.5, "best seat at x = {bx}");
}

fn stereo_with(room: RoomDims, seat: Point3, l: Point3, r: Point3) -> Layout {
    let mut lay = Layout::preset(room, LayoutPreset::Stereo);
    lay.seat = seat;
    lay.speakers[0].pos = l;
    lay.speakers[1].pos = r;
    lay
}

#[test]
fn seat_turns_to_speakers_behind_or_level_with_it() {
    let room = living_room();
    // Front-facing 60° triangle and the same triangle turned around (speakers behind the
    // seat's old direction, near the back wall): same image, seat faces the back wall.
    let half = 2.0 / 3.0_f64.sqrt();
    let front = stereo_with(
        room,
        Point3::new(2.25, 3.2, 1.1),
        Point3::new(2.25 - half, 1.2, 1.0),
        Point3::new(2.25 + half, 1.2, 1.0),
    );
    let back = stereo_with(
        room,
        Point3::new(2.25, 2.8, 1.1),
        Point3::new(2.25 + half, 4.8, 1.0),
        Point3::new(2.25 - half, 4.8, 1.0),
    );
    assert_eq!(front.facing(), (0.0, -1.0));
    assert_eq!(back.facing(), (0.0, 1.0));
    assert_eq!(back.anchor(), Anchor::BackWall);
    let (af, ab) = (analyze(&front), analyze(&back));
    assert!((ab.stereo_angle_deg.unwrap() - 60.0).abs() < 0.1);
    assert!((af.scores.image.unwrap() - ab.scores.image.unwrap()).abs() < 1e-6);
    assert!(!ab.tips.iter().any(|t| t.text.contains("Left is on your right")));
    // Mirror lock mirrors about the seat's line toward the back wall too.
    assert_eq!(back.mirror_of(0), Some(1));
    let m = back.mirror_point(back.speakers[0].pos);
    assert!((m.x - back.speakers[1].pos.x).abs() < 1e-12 && (m.y - back.speakers[1].pos.y).abs() < 1e-12);

    // Left/right as placed for a front-facing listener, but behind the seat: seat turns,
    // Left ends up on its right and a tip says so.
    let swapped = stereo_with(
        room,
        Point3::new(2.25, 2.8, 1.1),
        Point3::new(2.25 - half, 4.8, 1.0),
        Point3::new(2.25 + half, 4.8, 1.0),
    );
    assert!(analyze(&swapped).tips.iter().any(|t| t.kind == TipKind::Warn && t.text.contains("Left is on your right")));

    // Level with the seat: faces square to the pair with Left on its left; a 180° spread
    // rates far below the 60° triangle.
    let level =
        stereo_with(room, Point3::new(2.25, 3.0, 1.1), Point3::new(1.25, 3.0, 1.0), Point3::new(3.25, 3.0, 1.0));
    assert_eq!(level.facing(), (0.0, -1.0));
    let al = analyze(&level);
    assert!((al.stereo_angle_deg.unwrap() - 180.0).abs() < 1e-6);
    assert!(al.scores.image.unwrap() < af.scores.image.unwrap() - 30.0);
    assert!(!al.tips.iter().any(|t| t.text.contains("Left is on your right")));

    // Seat map: seats in front of the speakers (between them and the front wall) are rated.
    let cancel = AtomicBool::new(false);
    let mut mid = Layout::preset(room, LayoutPreset::Stereo);
    mid.speakers[0].pos.y = 2.5;
    mid.speakers[1].pos.y = 2.5;
    let map = heatmap(&mid, MapKind::Seat, 4.0, &cancel).unwrap();
    let ys: Vec<f64> = (0..map.ny).map(|j| (j as f64 + 0.5) * room.length / map.ny as f64).collect();
    assert!(ys
        .iter()
        .enumerate()
        .any(|(j, &y)| y < 1.5 && (0..map.nx).any(|i| map.values[j * map.nx + i].is_finite())));
    // Speaker map: Left may go behind the seat.
    let spmap = heatmap(&front, MapKind::Speaker { index: 0, mirror: true }, 4.0, &cancel).unwrap();
    let ys: Vec<f64> = (0..spmap.ny).map(|j| (j as f64 + 0.5) * room.length / spmap.ny as f64).collect();
    assert!(ys
        .iter()
        .enumerate()
        .any(|(j, &y)| y > front.seat.y + 0.5 && (0..spmap.nx).any(|i| spmap.values[j * spmap.nx + i].is_finite())));
}

#[test]
fn arrange_faces_every_wall_and_corner() {
    for &(_, room) in &ROOM_PRESETS {
        for preset in [LayoutPreset::Stereo, LayoutPreset::StereoSub, LayoutPreset::Surround51] {
            let base = Layout::preset(room, preset);
            for anchor in Anchor::ALL {
                let lay = base.arrange(anchor);
                let ctx = format!("{room:?} {preset:?} {anchor:?}");
                assert_eq!(lay.anchor(), anchor, "{ctx}");
                assert_eq!(lay.speakers.len(), base.speakers.len());
                for p in std::iter::once(lay.seat).chain(lay.speakers.iter().map(|s| s.pos)) {
                    assert!(
                        p.x >= 0.05 && p.x <= room.width - 0.05 && p.y >= 0.05 && p.y <= room.length - 0.05,
                        "{ctx} {p:?}"
                    );
                }
                // Subs stay put; heights are kept.
                for (a, b) in lay.speakers.iter().zip(&base.speakers) {
                    assert_eq!(a.pos.z, b.pos.z);
                    if a.role.is_sub() {
                        assert_eq!(a.pos, b.pos);
                    }
                }
                let (li, ri) = find_lr(&lay.speakers).unwrap();
                let (l, r) = (lay.speakers[li].pos, lay.speakers[ri].pos);
                assert!(!lr_swapped(lay.seat, l, r), "{ctx}");
                assert!((l.dist(&lay.seat) - r.dist(&lay.seat)).abs() < 1e-9, "{ctx}");
                let m = lay.mirror_point(l);
                assert!((m.x - r.x).abs() < 1e-9 && (m.y - r.y).abs() < 1e-9, "{ctx}");
                let a = analyze(&lay);
                assert!(a.stereo_angle_deg.unwrap() > 40.0 && a.stereo_angle_deg.unwrap() < 61.0, "{ctx}");
                if anchor.wall().is_none() {
                    // Corner: one speaker close to each corner wall, the pair at 45° to both.
                    let near = |p: Point3| p.x.min(room.width - p.x).min(p.y).min(room.length - p.y);
                    assert!((near(l) - CORNER_GAP_M).abs() < 1e-9 && (near(r) - CORNER_GAP_M).abs() < 1e-9, "{ctx}");
                    assert!(((l.x - r.x).abs() - (l.y - r.y).abs()).abs() < 1e-9, "{ctx}");
                    assert!((a.stereo_angle_deg.unwrap() - 60.0).abs() < 0.5, "{ctx}");
                    // Reflections come off the two corner walls.
                    let walls: Vec<Wall> = a.reflections.iter().map(|r| r.wall).collect();
                    let (wx, wy) = match anchor {
                        Anchor::FrontLeft => (Wall::Left, Wall::Front),
                        Anchor::FrontRight => (Wall::Right, Wall::Front),
                        Anchor::BackLeft => (Wall::Left, Wall::Back),
                        _ => (Wall::Right, Wall::Back),
                    };
                    assert!(walls.contains(&wx) && walls.contains(&wy), "{ctx} {walls:?}");
                }
            }
        }
    }
    // Aiming at the front wall keeps a front-facing layout front-facing.
    let lay = Layout::preset(living_room(), LayoutPreset::Stereo).arrange(Anchor::FrontWall);
    assert_eq!(lay.facing(), (0.0, -1.0));
}

#[test]
fn snapping_favours_walls() {
    let deg = |a: f64| (a.to_radians().cos(), a.to_radians().sin());
    assert_eq!(snap8(deg(-90.0)), (0.0, -1.0));
    assert_eq!(snap8(deg(-90.0 + 29.0)), (0.0, -1.0));
    assert_eq!(snap8(deg(-90.0 - 29.0)), (0.0, -1.0));
    assert_eq!(snap8(deg(-45.0 + 14.0)), (R2, -R2));
    assert_eq!(snap8(deg(-45.0 - 14.0)), (R2, -R2));
    assert_eq!(snap8(deg(135.0)), (-R2, R2));
    assert_eq!(snap8(deg(178.0)), (-1.0, 0.0));
    assert_eq!(snap8(deg(-178.0)), (-1.0, 0.0));
    // A seat moved well off the centre of a front-wall pair still mirrors left/right.
    let mut lay = Layout::preset(living_room(), LayoutPreset::Stereo);
    lay.seat.x = 1.0;
    assert_eq!(lay.mirror_axis(), (0.0, -1.0));
    let f = lay.facing();
    assert!(f.0 > 0.2 && f.1 < 0.0, "seat turns toward the pair: {f:?}");
}

#[test]
fn frames_round_trip() {
    let lay = Layout::preset(living_room(), LayoutPreset::Surround51);
    for frame in [Frame::Front, Frame::Back, Frame::Left, Frame::Right] {
        let canon = frame.layout_to(&lay);
        for sp in &canon.speakers {
            let p = frame.point_from(frame.point_to(sp.pos, lay.room), lay.room);
            let q = frame.point_to(frame.point_from(sp.pos, lay.room), lay.room);
            assert!(p.dist(&sp.pos) < 1e-12 || q.dist(&sp.pos) < 1e-12);
        }
        assert_eq!(frame.layout_from(&canon, &lay), lay);
    }
    // Facing the left wall turns into facing the front wall.
    let left = lay.arrange(Anchor::LeftWall);
    assert_eq!(Frame::Left.layout_to(&left).mirror_axis(), (0.0, -1.0));
    let right = lay.arrange(Anchor::RightWall);
    assert_eq!(Frame::Right.layout_to(&right).mirror_axis(), (0.0, -1.0));
}

#[test]
fn rotated_heatmaps_agree_with_analyze() {
    let cancel = AtomicBool::new(false);
    let room = living_room();
    let check_seat = |lay: &Layout, ctx: &str| {
        let mut lay = lay.clone();
        lay.auto_align_subs = false;
        let lay = &lay;
        let map = heatmap(lay, MapKind::Seat, 4.0, &cancel).unwrap();
        let fast = value_at_best(&map, room);
        let (bx, by) = map.best.unwrap();
        let mut at = lay.clone();
        at.seat.x = bx;
        at.seat.y = by;
        let direct = analyze(&at).scores.overall / 100.0;
        assert!((fast - direct).abs() < 1e-6, "{ctx} seat: fast={fast} direct={direct}");
    };
    let check_speaker = |lay: &Layout, index: usize, mirror: bool, ctx: &str| {
        let mut lay = lay.clone();
        lay.auto_align_subs = false;
        let lay = &lay;
        let map = heatmap(lay, MapKind::Speaker { index, mirror }, 4.0, &cancel).unwrap();
        let nx = map.nx;
        let xs: Vec<f64> = (0..nx).map(|i| (i as f64 + 0.5) * room.width / nx as f64).collect();
        let ys: Vec<f64> = (0..map.ny).map(|j| (j as f64 + 0.5) * room.length / map.ny as f64).collect();
        let partner = if mirror { lay.mirror_of(index) } else { None };
        let mut checked = 0;
        // Best cell plus a spread of others.
        for (j, &y) in ys.iter().enumerate().step_by(3) {
            for (i, &x) in xs.iter().enumerate().step_by(3) {
                let v = map.values[j * nx + i];
                if !v.is_finite() {
                    continue;
                }
                let mut at = lay.clone();
                at.speakers[index].pos.x = x;
                at.speakers[index].pos.y = y;
                if let Some(p) = partner {
                    let m = lay.mirror_point(at.speakers[index].pos);
                    if m.x < 0.0 || m.x > room.width || m.y < 0.0 || m.y > room.length {
                        continue; // faded out on the map: the partner can't follow there
                    }
                    at.speakers[p].pos.x = m.x;
                    at.speakers[p].pos.y = m.y;
                }
                let direct = analyze(&at).scores.overall / 100.0;
                assert!(
                    (v - direct).abs() < 1e-6,
                    "{ctx} speaker {index} at ({x:.2}, {y:.2}): fast={v} direct={direct}"
                );
                checked += 1;
            }
        }
        assert!(checked > 10, "{ctx}: only {checked} cells");
        assert!(map.best.is_some());
    };

    for area in [0u8, 1, 2] {
        for anchor in [Anchor::LeftWall, Anchor::BackWall, Anchor::FrontRight, Anchor::BackLeft] {
            let mut lay = Layout::preset(room, LayoutPreset::StereoSub).arrange(anchor);
            lay.area = area;
            let ctx = format!("{anchor:?} area={area}");
            check_seat(&lay, &ctx);
            check_speaker(&lay, 0, true, &ctx);
            check_speaker(&lay, 1, false, &ctx);
            check_speaker(&lay, 2, true, &ctx);
        }
    }
    // Mirrored pair with different heights (separate partner response) on a diagonal.
    let mut lay = Layout::preset(room, LayoutPreset::Stereo).arrange(Anchor::FrontLeft);
    lay.speakers[1].pos.z = 1.4;
    check_speaker(&lay, 0, true, "diagonal, unequal heights");
}

#[test]
fn optimize_keeps_the_way_a_layout_faces() {
    let cancel = AtomicBool::new(false);
    let what = OptimizeWhat { seat: true, mains: true, subs: true };
    for anchor in [Anchor::BackWall, Anchor::LeftWall, Anchor::FrontLeft, Anchor::BackRight] {
        let lay = Layout::preset(living_room(), LayoutPreset::StereoSub).arrange(anchor);
        let before = analyze(&lay).scores.overall;
        let opt = optimize(&lay, what, &cancel).unwrap();
        let after = analyze(&opt).scores.overall;
        assert!(after >= before - 1e-9, "{anchor:?}: before={before} after={after}");
        assert_eq!(opt.anchor(), anchor, "{anchor:?}");
        let (l, r) = (opt.speakers[0].pos, opt.speakers[1].pos);
        let m = opt.mirror_point(l);
        assert!((m.x - r.x).abs() < 1e-6 && (m.y - r.y).abs() < 1e-6, "{anchor:?}: pair not mirrored");
        for p in std::iter::once(opt.seat).chain(opt.speakers.iter().map(|s| s.pos)) {
            assert!(
                p.x >= 0.1 - 1e-9 && p.x <= 4.4 + 1e-9 && p.y >= 0.1 - 1e-9 && p.y <= 5.9 + 1e-9,
                "{anchor:?} {p:?}"
            );
        }
    }
}

#[test]
fn spot_for_new_follows_the_layout() {
    // Adding Right to a lone Left in a corner layout mirrors it about the diagonal.
    let mut lay = Layout::preset(living_room(), LayoutPreset::Stereo).arrange(Anchor::FrontLeft);
    let right = lay.speakers.remove(1);
    lay.speakers.push(PlannedSpeaker::new(Role::Center, Point3::new(0.9, 0.9, 1.0)));
    let p = lay.spot_for_new(Role::Right);
    assert!(p.dist(&right.pos) < 0.05, "{p:?} vs {:?}", right.pos);
    // A surround in a back-facing layout lands beside or behind the listener.
    let back = Layout::preset(living_room(), LayoutPreset::Stereo).arrange(Anchor::BackWall);
    let p = back.spot_for_new(Role::SurroundLeft);
    assert!(p.y <= back.seat.y + 0.3, "{p:?} seat {:?}", back.seat);
    assert!(p.x > back.seat.x, "surround left of a back-facing listener is at +x: {p:?}");
}

#[test]
fn pinned_things_stay_put_and_the_rest_still_moves() {
    let cancel = AtomicBool::new(false);
    let all = OptimizeWhat { seat: true, mains: true, subs: true };
    let base = Layout::preset(living_room(), LayoutPreset::StereoSub);

    // Seat pinned: only speakers move.
    let mut lay = base.clone();
    lay.seat_pinned = true;
    let opt = optimize(&lay, all, &cancel).unwrap();
    assert_eq!(opt.seat, lay.seat);
    assert!(analyze(&opt).scores.overall >= analyze(&lay).scores.overall - 1e-9);

    // Left pinned (holds its mirror partner too) and the sub pinned: only the seat moves.
    let mut lay = base.clone();
    lay.seat.y = 4.9;
    lay.speakers[0].pinned = true;
    lay.speakers[2].pinned = true;
    let opt = optimize(&lay, all, &cancel).unwrap();
    for (a, b) in opt.speakers.iter().zip(&lay.speakers) {
        assert_eq!(a.pos, b.pos);
    }
    assert_ne!(opt.seat, lay.seat, "the free seat should find a better spot");

    // Everything pinned: nothing moves.
    let mut lay = base.clone();
    lay.seat_pinned = true;
    for sp in &mut lay.speakers {
        sp.pinned = true;
    }
    assert_eq!(optimize(&lay, all, &cancel).unwrap(), lay);
}

#[test]
fn auto_place_keeps_cabinets_inside_the_room() {
    let cancel = AtomicBool::new(false);
    let all = OptimizeWhat { seat: true, mains: true, subs: true };
    for preset in [LayoutPreset::StereoSub, LayoutPreset::StereoTwoSubs] {
        let lay = Layout::preset(living_room(), preset);
        let opt = optimize(&lay, all, &cancel).unwrap();
        for sp in &opt.speakers {
            assert!(cabinet_fits(opt.room, opt.seat, sp), "{preset:?} {sp:?}");
        }
    }
}

#[test]
fn auto_place_first_pulls_cabinets_out_of_the_walls() {
    let cancel = AtomicBool::new(false);
    let mut lay = Layout::preset(living_room(), LayoutPreset::StereoSub);
    lay.speakers[2].pos.x = 0.08; // sub pushed into the left wall
    lay.speakers[2].pos.y = 0.08;
    let opt = optimize(&lay, OptimizeWhat { seat: true, mains: true, subs: true }, &cancel).unwrap();
    for sp in &opt.speakers {
        assert!(cabinet_fits(opt.room, opt.seat, sp), "{sp:?}");
    }
    // And the seat search was not blocked by it.
    assert!(analyze(&opt).scores.overall > analyze(&lay).scores.overall);
}

#[test]
fn maps_score_everywhere_but_the_best_spot_stays_placeable() {
    let cancel = AtomicBool::new(false);
    let lay = Layout::preset(living_room(), LayoutPreset::StereoSub);
    for kind in
        [MapKind::Seat, MapKind::Speaker { index: 0, mirror: true }, MapKind::Speaker { index: 2, mirror: false }]
    {
        let hm = heatmap(&lay, kind, 8.0, &cancel).unwrap();
        assert!(hm.values.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{kind:?}");
        let mask = MapMask::new(&lay, kind).unwrap();
        let (bx, by) = hm.best.unwrap();
        assert!(mask.margin(bx, by) >= 0.0, "{kind:?}: best spot ({bx}, {by}) can't be used");
        // Some cells outside the mask exist and are scored too.
        let (cw, cl) = (lay.room.width / hm.nx as f64, lay.room.length / hm.ny as f64);
        let outside = (0..hm.ny)
            .flat_map(|j| (0..hm.nx).map(move |i| (i, j)))
            .filter(|&(i, j)| mask.margin((i as f64 + 0.5) * cw, (j as f64 + 0.5) * cl) < -0.05)
            .count();
        assert!(outside > 0, "{kind:?}");
    }
    assert!(MapMask::new(&lay, MapKind::Frequency { hz: 50.0 }).is_none());
}
