//! Live Tape-Measure Mode (blueprint overlay) guides and Planner-to-Setup-Sheet live data bridge.

use super::*;
use sph_core::mounting::backing_wall;
use sph_core::planner::footprints_match;

/// Snapshot of live Room Planner state handed to the Setup Sheet overlay and exporters.
pub(crate) struct PlannerSheetSource {
    pub layout: Layout,
    pub analysis: Analysis,
    pub acoustics: Option<Acoustics>,
    pub compare_name: Option<String>,
    pub compare_layout: Option<Layout>,
    pub compare_ref_overall: Option<f64>,
}

/// Read the active Room Planner layout, analysis, acoustics, and optional Snapshot A compare state.
pub(crate) fn live_sheet_source() -> PlannerSheetSource {
    let mut out = None;
    with_active(|ctrl| {
        let c = ctrl.borrow();
        let acoustics = (c.acoustics_for.as_ref() == Some(&c.layout)).then(|| c.acoustics.clone()).flatten();
        let (compare_name, compare_layout, compare_ref_overall) = match &c.compare {
            Some(cmp) => (Some(cmp.name.clone()), Some(cmp.saved.layout.clone()), Some(cmp.analysis.scores.overall)),
            None => (None, None, None),
        };
        out = Some(PlannerSheetSource {
            layout: c.layout.clone(),
            analysis: c.analysis.clone(),
            acoustics,
            compare_name,
            compare_layout,
            compare_ref_overall,
        });
    });
    if let Some(src) = out {
        return src;
    }
    let saved = SavedPlanner::load();
    let analysis = analyze(&saved.layout);
    PlannerSheetSource {
        layout: saved.layout,
        analysis,
        acoustics: None,
        compare_name: None,
        compare_layout: None,
        compare_ref_overall: None,
    }
}

/// Toggle Tape-Measure Mode programmatically (e.g. from the `Ctrl+K` command palette).
pub(crate) fn set_tape_measure_mode(ui: &AppWindow, on: bool) {
    let pg = ui.global::<Planner>();
    pg.set_tape_measure_mode(on);
    pg.invoke_tape_measure_toggled(on);
}

/// Compact directional move string for floor-plan move arrows (e.g. `"→ 18 cm · ↑ 22 cm"`).
pub(crate) fn format_move_delta_short(dx_m: f64, dy_m: f64) -> String {
    let mut parts = Vec::with_capacity(2);
    if dx_m.abs() >= 0.015 {
        let arrow = if dx_m > 0.0 { "→" } else { "←" };
        parts.push(format!("{arrow} {}", units::short(dx_m.abs())));
    }
    if dy_m.abs() >= 0.015 {
        let arrow = if dy_m < 0.0 { "↑" } else { "↓" };
        parts.push(format!("{arrow} {}", units::short(dy_m.abs())));
    }
    if parts.is_empty() {
        units::short(dx_m.hypot(dy_m))
    } else {
        parts.join(" · ")
    }
}

/// Human-readable move instruction for Setup Sheet checklists (e.g. `"22 cm toward front wall, 18 cm right"`).
pub(crate) fn format_move_delta_long(dx_m: f64, dy_m: f64) -> String {
    let mut parts = Vec::with_capacity(2);
    if dy_m.abs() >= 0.015 {
        let dir = if dy_m < 0.0 { "toward front wall" } else { "toward back wall" };
        parts.push(format!("{} {dir}", units::short(dy_m.abs())));
    }
    if dx_m.abs() >= 0.015 {
        let dir = if dx_m < 0.0 { "left" } else { "right" };
        parts.push(format!("{} {dir}", units::short(dx_m.abs())));
    }
    if parts.is_empty() {
        "in place".to_string()
    } else {
        parts.join(", ")
    }
}

fn push_nearest_wall_guides(room: RoomDims, x: f64, y: f64, col: Color, guides: &mut Vec<PlannerGuide>) {
    let [dl, dr, df, db] = wall_reach(room, x, y);
    let min_gap = 0.03;
    if dl <= dr {
        if dl >= min_gap {
            guides.push(plain_guide(x - dl, y, x, y, units::len(dl).into(), 0, col));
        }
    } else if dr >= min_gap {
        guides.push(plain_guide(x, y, x + dr, y, units::len(dr).into(), 0, col));
    }
    if df <= db {
        if df >= min_gap {
            guides.push(plain_guide(x, y - df, x, y, units::len(df).into(), 0, col));
        }
    } else if db >= min_gap {
        guides.push(plain_guide(x, y, x, y + db, units::len(db).into(), 0, col));
    }
}

fn push_panel_tape_guides(layout: &Layout, guides: &mut Vec<PlannerGuide>) {
    let panel_col = Color::from_rgb_u8(16, 185, 129);
    for o in &layout.objects {
        if o.disabled || !o.kind.is_wall_panel() {
            continue;
        }
        let (cx, cy) = o.centre();
        if o.is_ceiling_panel() {
            push_nearest_wall_guides(layout.room, cx, cy, panel_col, guides);
            continue;
        }
        let Some(wall) = backing_wall(layout.room, o) else {
            if let Some(seg) = sph_core::mounting::angled_backing_segment(layout.room, o) {
                let len = seg.len().max(1e-6);
                let (tx, ty) = ((seg.x1 - seg.x0) / len, (seg.y1 - seg.y0) / len);
                let proj = ((cx - seg.x0) * tx + (cy - seg.y0) * ty).clamp(0.0, len);
                let (wx, wy) = (seg.x0 + tx * proj, seg.y0 + ty * proj);
                if proj <= len - proj && proj >= 0.05 {
                    guides.push(plain_guide(seg.x0, seg.y0, wx, wy, units::len(proj).into(), 0, panel_col));
                } else if len - proj >= 0.05 {
                    guides.push(plain_guide(wx, wy, seg.x1, seg.y1, units::len(len - proj).into(), 0, panel_col));
                }
            } else {
                push_nearest_wall_guides(layout.room, cx, cy, panel_col, guides);
            }
            continue;
        };
        let [dl, dr, df, db] = wall_reach(layout.room, cx, cy);
        match wall {
            Wall::Left | Wall::Right => {
                let wx = if wall == Wall::Left { cx - dl } else { cx + dr };
                if df <= db && df >= 0.05 {
                    guides.push(plain_guide(wx, cy - df, wx, cy, units::len(df).into(), 0, panel_col));
                } else if db >= 0.05 {
                    guides.push(plain_guide(wx, cy, wx, cy + db, units::len(db).into(), 0, panel_col));
                }
            }
            Wall::Front | Wall::Back => {
                let wy = if wall == Wall::Front { cy - df } else { cy + db };
                if dl <= dr && dl >= 0.05 {
                    guides.push(plain_guide(cx - dl, wy, cx, wy, units::len(dl).into(), 0, panel_col));
                } else if dr >= 0.05 {
                    guides.push(plain_guide(cx, wy, cx + dr, wy, units::len(dr).into(), 0, panel_col));
                }
            }
        }
    }
}

fn active_role_key(layout: &Layout, idx: usize) -> Option<(Role, usize)> {
    let sp = layout.speakers.get(idx)?;
    if sp.disabled {
        return None;
    }
    let occ = layout.speakers[..idx].iter().filter(|s| !s.disabled && s.role == sp.role).count();
    Some((sp.role, occ))
}

fn push_compare_move_guides(layout: &Layout, cmp: &snapshots_compare::ActiveCompare, guides: &mut Vec<PlannerGuide>) {
    let ref_layout = &cmp.saved.layout;
    if !footprints_match(ref_layout.room, layout.room) {
        return;
    }
    let amber = Color::from_rgb_u8(245, 158, 11);
    let dx_seat = layout.seat.x - ref_layout.seat.x;
    let dy_seat = layout.seat.y - ref_layout.seat.y;
    if dx_seat.hypot(dy_seat) > 0.02 {
        guides.push(plain_guide(
            ref_layout.seat.x,
            ref_layout.seat.y,
            layout.seat.x,
            layout.seat.y,
            format_move_delta_short(dx_seat, dy_seat).into(),
            3,
            amber,
        ));
    }
    for (ri, rsp) in ref_layout.speakers.iter().enumerate() {
        let Some(key) = active_role_key(ref_layout, ri) else { continue };
        let cur_match = layout
            .speakers
            .iter()
            .enumerate()
            .find(|(ci, _)| active_role_key(layout, *ci) == Some(key))
            .map(|(_, s)| s);
        if let Some(csp) = cur_match {
            let dx = csp.pos.x - rsp.pos.x;
            let dy = csp.pos.y - rsp.pos.y;
            if dx.hypot(dy) > 0.02 {
                guides.push(plain_guide(
                    rsp.pos.x,
                    rsp.pos.y,
                    csp.pos.x,
                    csp.pos.y,
                    format_move_delta_short(dx, dy).into(),
                    3,
                    amber,
                ));
            }
        }
    }
}

/// Append all-items nearest-wall dimension guides and optional Snapshot A move arrows for
/// Tape-Measure Mode on the 2D floor plan.
pub(super) fn append_tape_measure_guides(
    layout: &Layout,
    compare: Option<&snapshots_compare::ActiveCompare>,
    guides: &mut Vec<PlannerGuide>,
) {
    let seat_col = Color::from_rgb_u8(100, 116, 139);
    push_nearest_wall_guides(layout.room, layout.seat.x, layout.seat.y, seat_col, guides);

    for (i, sp) in layout.speakers.iter().enumerate() {
        if sp.disabled {
            continue;
        }
        let col = speaker_color(&layout.speakers, i);
        push_nearest_wall_guides(layout.room, sp.pos.x, sp.pos.y, col, guides);
    }

    push_panel_tape_guides(layout, guides);

    if let Some(cmp) = compare {
        push_compare_move_guides(layout, cmp, guides);
    }
}

/// Wire the Tape-Measure Mode toggle callback on the `Planner` global.
pub(super) fn connect(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    let weak = Rc::downgrade(ctrl);
    p.on_tape_measure_toggled(move |on| {
        let Some(ctrl) = weak.upgrade() else { return };
        let (ui, patch) = {
            let mut c = ctrl.borrow_mut();
            if c.tape_measure_mode == on {
                return;
            }
            c.tape_measure_mode = on;
            let (guides, markers) = prepare_guides_and_markers(&mut c);
            let mut patch = UiPatch::empty();
            patch.guides = Some(guides);
            patch.markers = Some(markers);
            (c.ui.upgrade(), patch)
        };
        if let Some(ui) = ui {
            patch.apply(&ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planner_view::test_units;

    #[test]
    fn tape_guides_emit_nearest_wall_lines_and_skip_disabled_items() {
        let _g = test_units::metric();
        let mut layout = Layout {
            room: RoomDims::new(4.0, 5.0, 2.5),
            seat: Point3::new(2.0, 3.5, 0.98),
            speakers: vec![
                PlannedSpeaker::new(Role::Left, Point3::new(0.8, 0.9, 0.98)),
                PlannedSpeaker::new(Role::Right, Point3::new(3.2, 0.9, 0.98)),
                PlannedSpeaker { disabled: true, ..PlannedSpeaker::new(Role::Sub, Point3::new(0.4, 2.0, 0.25)) },
            ],
            ..Layout::default()
        };
        layout.objects.push(RoomObject::sized(ObjectKind::Panel10, 0.0, 1.5, 0.10, 0.60));
        let mut guides = Vec::new();
        append_tape_measure_guides(&layout, None, &mut guides);
        // Seat (2 lines) + Left (2 lines) + Right (2 lines) + 1 wall panel (1 line) = 7 guides; disabled sub skipped.
        assert_eq!(guides.len(), 7, "guides: {:?}", guides.iter().map(|g| g.label.as_str()).collect::<Vec<_>>());
        assert!(guides.iter().any(|g| g.label.as_str() == "80 cm"));
        assert!(guides.iter().any(|g| g.label.as_str() == "90 cm"));
        assert!(guides.iter().any(|g| g.label.as_str() == "150 cm"));
    }
}
