//! Interactive tip spotlights (floor plan + Bass-at-seat chart) and 1-click tip fix actions.

use super::*;
use crate::{TipSpotlightItem, TipSpotlightSegment};
use sph_core::planner::{preview_layout_for_action, Tip, TipAction, TipKind};
use std::cell::Cell;

thread_local! {
    /// Tracks which `(source, tip_index)` currently owns the hover spotlight so adjacent
    /// enter/exit transitions never race and clear a newly entered tip.
    static ACTIVE_HOVER: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// Construct a non-actionable status banner [`PlannerTip`].
pub(super) fn banner_tip(kind: i32, text: impl Into<SharedString>, detail: impl Into<SharedString>) -> PlannerTip {
    PlannerTip {
        kind,
        text: text.into(),
        detail: detail.into(),
        lab_id: -1,
        action_label: SharedString::default(),
        action_tip: SharedString::default(),
        impact_badge: SharedString::default(),
        has_spotlight: false,
    }
}

/// Project a core [`Tip`] into the Slint [`PlannerTip`] row with action pill & payoff badge.
pub(super) fn build_planner_tip(t: &Tip) -> PlannerTip {
    let kind = match t.kind {
        TipKind::Info => 0,
        TipKind::Good => 1,
        TipKind::Warn => 2,
    };
    let lab_id = t.topic.map_or(-1, bass_panel::lab_id_for_topic);
    let action_label = t.action.as_ref().map_or_else(String::new, TipAction::button_label);
    let action_tip = t.action.as_ref().map_or_else(String::new, TipAction::button_tip);
    let impact_badge = t
        .expected_delta_pts
        .filter(|&d| d.is_finite() && d >= 1.0)
        .map(|d| format!("+{:.0} pts", d.round()))
        .unwrap_or_default();
    let has_spotlight = t.spotlight.as_ref().is_some_and(|s| !s.is_empty());
    PlannerTip {
        kind,
        text: t.text.clone().into(),
        detail: t.detail.clone().into(),
        lab_id,
        action_label: action_label.into(),
        action_tip: action_tip.into(),
        impact_badge: impact_badge.into(),
        has_spotlight,
    }
}

/// Clear all active floor-plan and Bass-at-seat chart tip spotlights.
pub(super) fn clear_spotlight(ui: &AppWindow) {
    ACTIVE_HOVER.with(|slot| slot.set(None));
    let p = ui.global::<Planner>();
    p.set_tip_spotlight_active(false);
    p.set_tip_spotlight_has_point(false);
    p.set_tip_spotlight_freq_hz(0.0);
    p.set_tip_spotlight_freq_label(SharedString::default());
    p.set_tip_spotlight_badge(SharedString::default());
    sync_model(p.get_tip_spotlight_items(), |m| p.set_tip_spotlight_items(m), Vec::new());
    sync_model(p.get_tip_spotlight_segments(), |m| p.set_tip_spotlight_segments(m), Vec::new());
}

fn resolve_tip(c: &Controller, source: i32, ui_idx: i32) -> Option<Tip> {
    if ui_idx < 0 {
        return None;
    }
    let idx = ui_idx as usize;
    match source {
        0 => {
            let offset = usize::from(c.banner_tip.is_some());
            if idx < offset {
                return None;
            }
            c.analysis.tips.get(idx - offset).cloned()
        }
        1 => {
            if c.acoustics_for.as_ref() != Some(&c.layout) {
                return None;
            }
            c.acoustics.as_ref()?.tips.get(idx).cloned()
        }
        _ => None,
    }
}

fn spotlight_color_for_tip(tip: &Tip) -> Color {
    let red = Color::from_rgb_u8(239, 68, 68);
    let amber = Color::from_rgb_u8(245, 158, 11);
    let green = Color::from_rgb_u8(34, 197, 94);
    let blue = Color::from_rgb_u8(59, 130, 246);
    if matches!(tip.kind, TipKind::Warn) && matches!(tip.topic, Some(sph_core::planner::LabTopic::BassVsObjects)) {
        return red;
    }
    match tip.kind {
        TipKind::Warn => amber,
        TipKind::Good => green,
        TipKind::Info => blue,
    }
}

fn push_spotlight(ui: &AppWindow, c: &Controller, tip: &Tip) {
    let Some(spot) = tip.spotlight.as_ref().filter(|s| !s.is_empty()) else {
        clear_spotlight(ui);
        return;
    };
    let tint = spotlight_color_for_tip(tip);
    let arrow_tint = Color::from_rgb_u8(34, 197, 94);
    let n_items = item_count(&c.layout);

    let mut items = Vec::new();
    if spot.seat && n_items > 0 {
        items.push(TipSpotlightItem { item_index: 0, color: tint });
    }
    for &si in &spot.speakers {
        let item_idx = 1 + si;
        if item_idx < n_items {
            items.push(TipSpotlightItem { item_index: item_idx as i32, color: tint });
        }
    }
    for &obj_k in &spot.objects {
        let item_idx = object_item(&c.layout, obj_k);
        if item_idx < n_items {
            items.push(TipSpotlightItem { item_index: item_idx as i32, color: tint });
        }
    }

    let segments: Vec<TipSpotlightSegment> = spot
        .segments
        .iter()
        .map(|s| TipSpotlightSegment {
            x1: s.x1 as f32,
            y1: s.y1 as f32,
            x2: s.x2 as f32,
            y2: s.y2 as f32,
            color: if s.arrow { arrow_tint } else { tint },
            arrow: s.arrow,
        })
        .collect();

    let has_point = spot.point.is_some();
    let (px, py) = spot.point.unwrap_or((0.0, 0.0));
    let canvas_active = !items.is_empty() || !segments.is_empty() || has_point;
    let point_tint = if segments.iter().any(|s| s.arrow) { arrow_tint } else { tint };

    let (freq_hz, freq_label) = match spot.freq_hz.filter(|f| (20.0..=250.0).contains(f)) {
        Some(hz) => {
            let lbl = if spot.badge.contains("Hz") { spot.badge.clone() } else { format!("{hz:.0} Hz") };
            (hz as f32, lbl)
        }
        None => (0.0, String::new()),
    };

    let p = ui.global::<Planner>();
    p.set_tip_spotlight_active(canvas_active);
    sync_model(p.get_tip_spotlight_items(), |m| p.set_tip_spotlight_items(m), items);
    sync_model(p.get_tip_spotlight_segments(), |m| p.set_tip_spotlight_segments(m), segments);
    p.set_tip_spotlight_has_point(has_point);
    p.set_tip_spotlight_x(px as f32);
    p.set_tip_spotlight_y(py as f32);
    p.set_tip_spotlight_badge(if has_point { spot.badge.clone().into() } else { SharedString::default() });
    p.set_tip_spotlight_color(if has_point { point_tint } else { tint });
    p.set_tip_spotlight_freq_hz(freq_hz);
    p.set_tip_spotlight_freq_label(freq_label.into());
}

/// Wire hover spotlighting and 1-click tip actions onto the `Planner` global.
pub(super) fn connect(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    {
        let weak = Rc::downgrade(ctrl);
        p.on_tip_hovered(move |source, index, entered| {
            let Some(ctrl) = weak.upgrade() else { return };
            if !entered {
                let is_owner = ACTIVE_HOVER.with(|slot| slot.get() == Some((source, index)));
                if is_owner {
                    let ui = ctrl.borrow().ui.upgrade();
                    if let Some(ui) = ui {
                        clear_spotlight(&ui);
                    }
                }
                return;
            }
            let (ui, tip) = {
                let c = ctrl.borrow();
                (c.ui.upgrade(), resolve_tip(&c, source, index))
            };
            let Some(ui) = ui else { return };
            match tip {
                Some(t) => {
                    ACTIVE_HOVER.with(|slot| slot.set(Some((source, index))));
                    let c = ctrl.borrow();
                    push_spotlight(&ui, &c, &t);
                }
                None => clear_spotlight(&ui),
            }
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_tip_action_clicked(move |source, index| {
            let Some(ctrl) = weak.upgrade() else { return };
            execute_tip_action(&ctrl, source, index);
        });
    }
}

/// Execute the 1-click [`TipAction`] belonging to `(source, ui_idx)` with full undo & feedback.
pub(super) fn execute_tip_action(ctrl: &Rc<RefCell<Controller>>, source: i32, ui_idx: i32) {
    finish_move(ctrl);
    let (ui, action, modes_pending) = {
        let c = ctrl.borrow();
        let act = resolve_tip(&c, source, ui_idx).and_then(|t| t.action);
        (c.ui.upgrade(), act, c.modes_pending)
    };
    if let Some(ref ui) = ui {
        clear_spotlight(ui);
    }
    let Some(action) = action else { return };
    if modes_pending && action.mutates_layout() {
        return;
    }

    match action {
        TipAction::MoveSeat { .. } | TipAction::MoveSpeakers { .. } | TipAction::MoveRug { .. } => {
            animate_layout_action(ctrl, &action);
        }
        TipAction::FixSubClearance { pos: Some(_), .. } => {
            animate_layout_action(ctrl, &action);
        }
        TipAction::FixSubClearance { facing: Some(_), .. } => {
            commit_edit(ctrl, None, |c| {
                let Some(next) = preview_layout_for_action(&c.layout, &action) else { return false };
                c.layout = next;
                true
            });
            item_ops::show_toast(ctrl, 1, "Rotated subwoofer away from wall (Ctrl+Z to undo).");
        }
        TipAction::FixSubClearance { .. } => {}
        TipAction::SwapLeftRight => {
            commit_edit(ctrl, None, |c| {
                let Some(next) = preview_layout_for_action(&c.layout, &action) else { return false };
                c.layout = next;
                true
            });
            item_ops::show_toast(ctrl, 1, "Swapped Left and Right speaker channels (Ctrl+Z to undo).");
        }
        TipAction::PlaceWallPanel { wall, coord, x, y, z, .. } => {
            item_ops::toggle_reflection_panel(ctrl, wall, coord, (None, None), x, y, z);
        }
        TipAction::PlaceCeilingPanel(r) => {
            item_ops::toggle_ceiling_reflection_panel(ctrl, r);
        }
        TipAction::AddSpeaker { is_sub, .. } => {
            add_speaker_from_tip(ctrl, is_sub);
        }
        TipAction::AddObject { kind, .. } => {
            commit_edit(ctrl, None, |c| {
                let obj = c.layout.new_object(kind);
                c.layout.objects.push(obj);
                let idx = object_item(&c.layout, c.layout.objects.len() - 1);
                c.selection.select_single(idx);
                true
            });
            item_ops::show_toast(ctrl, 1, format!("Added {} (Ctrl+Z to undo).", kind.name().to_lowercase()));
        }
        TipAction::TreatReflections => {
            let mut added = 0usize;
            commit_edit(ctrl, None, |c| {
                let before = c.layout.objects.len();
                let Some(next) = preview_layout_for_action(&c.layout, &TipAction::TreatReflections) else {
                    return false;
                };
                added = next.objects.len().saturating_sub(before);
                c.layout = next;
                if added > 0 {
                    c.selection.clear();
                    for k in before..c.layout.objects.len() {
                        c.selection.toggle_item(object_item(&c.layout, k));
                    }
                }
                added > 0
            });
            if added > 0 {
                let word = if added == 1 { "wall panel" } else { "wall panels" };
                item_ops::show_toast(ctrl, 1, format!("Placed {added} {word} at reflection points (Ctrl+Z to undo)."));
            }
        }
        TipAction::ShowBestSeatMap => switch_map(ctrl, 0, None, None),
        TipAction::ShowSpeakerMap { speaker } => switch_map(ctrl, 1, Some(1 + speaker), None),
        TipAction::ShowStandingWave { freq_hz } => switch_map(ctrl, 2, None, Some(freq_hz.clamp(20.0, 200.0))),
        TipAction::SelectObject { object, open_props, .. } => {
            let idx = object_item(&ctrl.borrow().layout, object);
            focus_item_from_tip(ctrl, idx, open_props);
        }
        TipAction::SelectSpeaker { speaker, open_props, .. } => {
            focus_item_from_tip(ctrl, 1 + speaker, open_props);
        }
        TipAction::OpenEq => {
            if let Some(ui) = ui {
                ui.set_app_mode(3);
                ui.invoke_app_mode_changed(3);
            }
        }
    }
}

/// Why `action` is not done: it would change a distance that is locked.
fn blocked_by_lock(c: &Controller, action: &TipAction) -> Option<String> {
    let target = preview_layout_for_action(&c.layout, action)?;
    let name = distance_locks::locked_distance_changed(&c.layout, &target, c.distance_locks())?;
    Some(format!("\"{}\" would change the {name} distance, which is locked. Unlock it first.", action.button_label()))
}

fn animate_layout_action(ctrl: &Rc<RefCell<Controller>>, action: &TipAction) {
    let blocked = blocked_by_lock(&ctrl.borrow(), action);
    if let Some(why) = blocked {
        item_ops::show_toast(ctrl, 0, why);
        return;
    }
    let (ui, opt_patch, target, toast) = {
        let mut c = ctrl.borrow_mut();
        let Some(target) = preview_layout_for_action(&c.layout, action) else { return };
        let opt_stopped = c.cancel_optimize();
        c.banner_tip = None;
        c.stop_move_animation();
        if let TipAction::MoveRug { object, .. } = action {
            let idx = object_item(&c.layout, *object);
            c.selection.select_single(idx);
        }
        let mut patch = UiPatch::empty();
        if opt_stopped {
            patch.optimizing = Some(false);
        }
        let msg = match action {
            TipAction::MoveSeat { label, .. } => format!("Applied \"{label}\" (Ctrl+Z to undo)."),
            TipAction::MoveSpeakers { label, .. } => format!("Applied \"{label}\" (Ctrl+Z to undo)."),
            TipAction::MoveRug { .. } => "Moved rug under floor reflection (Ctrl+Z to undo).".to_string(),
            TipAction::FixSubClearance { .. } => "Pulled subwoofer clear of wall (Ctrl+Z to undo).".to_string(),
            _ => "Applied fix (Ctrl+Z to undo).".to_string(),
        };
        (c.ui.upgrade(), patch, target, msg)
    };
    if let Some(ui) = ui {
        opt_patch.apply(&ui);
    }
    start_move_animation(ctrl, target, MARKER_ANIM_MS, None);
    item_ops::show_toast(ctrl, 1, toast);
}

fn add_speaker_from_tip(ctrl: &Rc<RefCell<Controller>>, is_sub: bool) {
    let (ui, patch) = {
        let mut c = ctrl.borrow_mut();
        let opt_stopped = c.cancel_optimize();
        c.stop_move_animation();
        c.banner_tip = None;
        c.ghost_curve.clear();
        let role = if is_sub { Role::Sub } else { pick_next_main_role(&c.layout.speakers) };
        let prev = c.layout.clone();
        let pos = c.layout.spot_for_new(role);
        let new_item = 1 + c.layout.speakers.len();
        c.layout.speakers.push(PlannedSpeaker::new(role, pos));
        shift_axis_locks_inserted(&mut c.axis_locks, new_item);
        c.selection.on_item_inserted(new_item);
        c.layout.clamp_into_room();
        c.selection.select_single(new_item);
        c.push_undo_step(prev);
        c.run_analyze();
        let mut patch = prepare_full_patch(&mut c, false);
        if opt_stopped {
            patch.optimizing = Some(false);
        }
        (c.ui.upgrade(), patch)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    request_heatmap(ctrl, false, true);
    schedule_save(ctrl);
    let what = if is_sub { "subwoofer" } else { "speaker" };
    item_ops::show_toast(ctrl, 1, format!("Added {what} (Ctrl+Z to undo)."));
}

fn switch_map(ctrl: &Rc<RefCell<Controller>>, mode: i32, focus_item: Option<usize>, freq_hz: Option<f64>) {
    let (ui, patch) = {
        let mut c = ctrl.borrow_mut();
        if let Some(idx) = focus_item {
            if idx < item_count(&c.layout) {
                c.selection.select_single(idx);
            }
        }
        c.map_mode = mode;
        if mode != 2 {
            c.stop_wave_animation();
        }
        if let Some(hz) = freq_hz {
            c.map_freq = hz;
        }
        let mut patch = UiPatch::empty();
        patch.sync_map = Some((mode, c.map_freq as f32));
        patch.legend = Some(prepare_legend_patch(&c, None));
        if focus_item.is_some() {
            patch.items_update = Some(prepare_items_update(&mut c));
            patch.selected = Some(c.selection.primary().map_or(-1, |i| i as i32));
            patch.selection_card = Some(build_selection_card_with_locks(
                &c.layout,
                &c.analysis,
                c.selection.primary(),
                c.mirror_lock,
                &c.axis_locks,
            ));
            patch.cards_update = Some(selection::prepare_cards_update(&mut c));
            let (guides, markers) = prepare_guides_and_markers(&mut c);
            patch.guides = Some(guides);
            patch.markers = Some(markers);
        }
        (c.ui.upgrade(), patch)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
    }
    request_heatmap(ctrl, false, true);
    schedule_save(ctrl);
}

fn focus_item_from_tip(ctrl: &Rc<RefCell<Controller>>, idx: usize, open_props: bool) {
    let (ui, patch, need_hm) = {
        let mut c = ctrl.borrow_mut();
        if idx >= item_count(&c.layout) {
            return;
        }
        let prev_kind = c.current_map_kind();
        c.selection.select_single(idx);
        let new_kind = c.current_map_kind();
        let mut patch = UiPatch::empty();
        patch.items_update = Some(prepare_items_update(&mut c));
        patch.selected = Some(idx as i32);
        patch.selection_card = Some(build_selection_card_with_locks(
            &c.layout,
            &c.analysis,
            c.selection.primary(),
            c.mirror_lock,
            &c.axis_locks,
        ));
        patch.cards_update = Some(selection::prepare_cards_update(&mut c));
        let (guides, markers) = prepare_guides_and_markers(&mut c);
        patch.guides = Some(guides);
        patch.markers = Some(markers);
        (c.ui.upgrade(), patch, c.map_mode == 1 && new_kind != prev_kind)
    };
    if let Some(ui) = ui {
        patch.apply(&ui);
        if open_props {
            let p = ui.global::<Planner>();
            p.set_inspector_open(true);
            if !p.get_properties_pinned_split() {
                p.set_inspector_tab(1);
            }
        }
    }
    if need_hm {
        request_heatmap(ctrl, false, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::planner::{analyze, Layout, LayoutPreset, Tip, TipAction, TipKind, TipSpotlight};
    use sph_core::room::RoomDims;

    #[test]
    fn planner_tip_projection_preserves_action_payoff_and_spotlight() {
        let mut tip = Tip::new(TipKind::Warn, "Seat too close", "Detail")
            .with_spotlight(TipSpotlight { seat: true, freq_hz: Some(137.0), ..Default::default() })
            .with_action(TipAction::MoveSeat { x: 2.25, y: 4.95, label: "Move out".into() });
        tip.expected_delta_pts = Some(7.4);

        let ui_tip = build_planner_tip(&tip);
        assert_eq!(ui_tip.kind, 2);
        assert_eq!(ui_tip.action_label.as_str(), "Move out");
        assert!(!ui_tip.action_tip.is_empty());
        assert_eq!(ui_tip.impact_badge.as_str(), "+7 pts");
        assert!(ui_tip.has_spotlight);

        // Sub-1-point gains omit the payoff pill to avoid "+0 pts" noise.
        tip.expected_delta_pts = Some(0.6);
        assert_eq!(build_planner_tip(&tip).impact_badge.as_str(), "");
    }

    #[test]
    fn resolve_tip_accounts_for_banner_offset_and_executes_undoable_actions() {
        let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        let lx = lay.speakers[0].pos.x;
        let rx = lay.speakers[1].pos.x;
        lay.speakers[0].pos.x = rx;
        lay.speakers[1].pos.x = lx;
        let mut c = super::super::tests::test_controller_pub(lay);
        c.banner_tip = Some(banner_tip(0, "Notice", ""));
        let swap_pos =
            c.analysis.tips.iter().position(|t| matches!(t.action, Some(TipAction::SwapLeftRight))).expect("swap tip");

        // Index 0 is the banner tip (not actionable); swap tip sits at index 1 + swap_pos.
        assert!(resolve_tip(&c, 0, 0).is_none());
        assert_eq!(resolve_tip(&c, 0, (1 + swap_pos) as i32).and_then(|t| t.action), Some(TipAction::SwapLeftRight));

        let ctrl = Rc::new(RefCell::new(c));
        execute_tip_action(&ctrl, 0, (1 + swap_pos) as i32);
        assert!(ctrl.borrow().undo.can_undo());
        let after = analyze(&ctrl.borrow().layout);
        assert!(!after.tips.iter().any(|t| matches!(t.action, Some(TipAction::SwapLeftRight))));
    }

    #[test]
    fn a_tip_leaves_a_locked_distance_alone() {
        let lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        let (x, y) = (lay.seat.x, lay.seat.y + 0.4);
        let action = TipAction::MoveSeat { x, y, label: "Move out".into() };
        let ctrl = Rc::new(RefCell::new(super::super::tests::test_controller_pub(lay.clone())));
        ctrl.borrow_mut().lr_distance_lock = true;
        assert_eq!(blocked_by_lock(&ctrl.borrow(), &action), None);
        ctrl.borrow_mut().head_distance_lock = true;
        assert!(blocked_by_lock(&ctrl.borrow(), &action).is_some_and(|why| why.contains("Head–Spk")));
        animate_layout_action(&ctrl, &action);
        assert_eq!(ctrl.borrow().layout, lay);
        assert!(ctrl.borrow().move_anim.is_none() && !ctrl.borrow().undo.can_undo());
    }

    #[test]
    fn standing_wave_and_speaker_map_actions_update_controller_state() {
        let lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        let ctrl = Rc::new(RefCell::new(super::super::tests::test_controller_pub(lay)));

        switch_map(&ctrl, 2, None, Some(137.0));
        assert_eq!(ctrl.borrow().map_mode, 2);
        assert!((ctrl.borrow().map_freq - 137.0).abs() < 1e-6);

        switch_map(&ctrl, 1, Some(1), None);
        assert_eq!(ctrl.borrow().map_mode, 1);
        assert_eq!(ctrl.borrow().selection.primary(), Some(1));
    }
}
