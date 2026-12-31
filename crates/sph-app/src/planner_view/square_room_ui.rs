//! UI wiring for the Square-Room Stacked-Mode Playbook, 3-tier Compromise Ladder,
//! Living-Room Auto-place preset, and shareable Before/After comparison card.

use super::compare_card::export_before_after_card;
use super::item_ops::show_toast;
use super::*;
use crate::{AppWindow, Planner, PlannerCompromiseTier};
use slint::{ComponentHandle, ModelRc, VecModel};
use sph_core::planner::{
    build_playbook_layout, compute_compromise_ladder, diagnose_square_room, CompromiseTier, Layout, RoomRules,
    SpacingRules, SquarePlaybookAction,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

thread_local! {
    static CACHED_TIERS: RefCell<Vec<CompromiseTier>> = const { RefCell::new(Vec::new()) };
    static LADDER_CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

pub(super) struct SquareRoomUiState {
    pub(super) active: bool,
    pub(super) headline: String,
    pub(super) detail: String,
    pub(super) modes_text: String,
}

pub(super) fn build_square_room_ui(layout: &Layout) -> SquareRoomUiState {
    let diag = diagnose_square_room(layout.room);
    if !diag.active {
        return SquareRoomUiState {
            active: false,
            headline: String::new(),
            detail: String::new(),
            modes_text: String::new(),
        };
    }
    let modes_text = diag
        .stacked_modes
        .iter()
        .map(|m| format!("{} · {}", m.label, m.modes_text))
        .collect::<Vec<_>>()
        .join("   |   ");
    SquareRoomUiState { active: true, headline: diag.headline, detail: diag.detail, modes_text }
}

pub(super) fn apply_square_room_ui(p: &Planner<'_>, st: SquareRoomUiState) {
    p.set_square_room_active(st.active);
    p.set_square_room_headline(st.headline.into());
    p.set_square_room_detail(st.detail.into());
    p.set_square_room_modes_text(st.modes_text.into());
}

fn push_tiers_ui(ui: &AppWindow, tiers: &[CompromiseTier], active_id: i32) {
    let rows: Vec<PlannerCompromiseTier> = tiers
        .iter()
        .map(|t| PlannerCompromiseTier {
            id: t.id,
            name: t.name.clone().into(),
            subtitle: t.subtitle.clone().into(),
            score_text: format!("{:.0}", t.score.round()).into(),
            delta_text: format!("{:+.0} pts", t.delta_pts.round()).into(),
            move_text: t.move_summary.clone().into(),
            active: t.id == active_id,
        })
        .collect();
    ui.global::<Planner>().set_compromise_tiers(ModelRc::new(VecModel::from(rows)));
}

pub(super) fn connect(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();

    // ---- Square-room playbook 1-click previews ----
    let weak = Rc::downgrade(ctrl);
    p.on_square_playbook_action(move |action_id| {
        let Some(ctrl) = weak.upgrade() else { return };
        let Some(action) = SquarePlaybookAction::from_id(action_id) else { return };
        finish_move(&ctrl);
        let (start, keep) = {
            let c = ctrl.borrow();
            // The room is still being solved: these moves need its modes.
            if c.modes_pending {
                return;
            }
            (c.layout.clone(), KeepDistances { lr: c.lr_distance_lock, head: c.head_distance_lock })
        };
        let (target, msg) = match build_playbook_layout(&start, action, keep) {
            Ok(found) => found,
            Err(why) => return show_toast(&ctrl, 2, why),
        };
        let (ui, patch) = {
            let mut c = ctrl.borrow_mut();
            let opt_stopped = c.cancel_optimize();
            snapshots::stash_auto_place_before(&mut c, &start);
            // A new subwoofer comes before the furniture: what is selected or locked stays so.
            if target.speakers.len() > start.speakers.len() {
                let new_item = 1 + start.speakers.len();
                shift_axis_locks_inserted(&mut c.axis_locks, new_item);
                c.selection.on_item_inserted(new_item);
            }
            let mut p = UiPatch::empty();
            if opt_stopped {
                p.optimizing = Some(false);
            }
            (c.ui.upgrade(), p)
        };
        if let Some(ui) = ui {
            patch.apply(&ui);
        }
        start_move_animation(&ctrl, target, AUTO_PLACE_ANIM_MS, None);
        snapshots::activate_auto_place_compare(&ctrl);
        show_toast(&ctrl, 1, format!("{msg} — Ctrl+Z to undo."));
    });

    // ---- 3-tier Compromise Ladder ----
    let weak = Rc::downgrade(ctrl);
    p.on_compute_compromise_ladder(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        finish_move(&ctrl);
        let (layout, rules, keep, ui) = {
            let mut c = ctrl.borrow_mut();
            if c.layout.speakers.is_empty() {
                drop(c);
                show_toast(&ctrl, 2, "Add speakers first to compute compromise tiers.");
                return;
            }
            let start = c.layout.clone();
            snapshots::stash_auto_place_before(&mut c, &start);
            let keep = KeepDistances { lr: c.lr_distance_lock, head: c.head_distance_lock };
            (start, c.auto_rules, keep, c.ui.upgrade())
        };
        if let Some(ui) = ui {
            let pg = ui.global::<Planner>();
            pg.set_compromise_busy(true);
            pg.set_compromise_note("Searching 3 tiers…".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        LADDER_CANCEL.with(|slot| {
            if let Some(prev) = slot.replace(Some(cancel.clone())) {
                prev.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let weak_ui = ctrl.borrow().ui.clone();
        std::thread::spawn(move || {
            let res = compute_compromise_ladder(&layout, rules, keep, &cancel);
            let _ = weak_ui.upgrade_in_event_loop(move |ui| {
                let pg = ui.global::<Planner>();
                pg.set_compromise_busy(false);
                if let Some(tiers) = res {
                    pg.set_compromise_note("".into());
                    push_tiers_ui(&ui, &tiers, -1);
                    CACHED_TIERS.with(|slot| *slot.borrow_mut() = tiers);
                } else {
                    pg.set_compromise_note("Cancelled.".into());
                }
            });
        });
    });

    let weak = Rc::downgrade(ctrl);
    p.on_apply_compromise_tier(move |tier_id| {
        let Some(ctrl) = weak.upgrade() else { return };
        let chosen = CACHED_TIERS.with(|slot| {
            let tiers = slot.borrow();
            tiers.iter().find(|t| t.id == tier_id).cloned().map(|t| (t, tiers.clone()))
        });
        let Some((tier, all)) = chosen else { return };
        finish_move(&ctrl);
        let ui = ctrl.borrow().ui.upgrade();
        if let Some(ref ui) = ui {
            push_tiers_ui(ui, &all, tier_id);
        }
        start_move_animation(&ctrl, tier.layout, AUTO_PLACE_ANIM_MS, None);
        snapshots::activate_auto_place_compare(&ctrl);
        show_toast(
            &ctrl,
            1,
            format!(
                "Applied \"{}\" ({:+.0} pts, {}). Ctrl+Z to undo.",
                tier.name,
                tier.delta_pts.round(),
                tier.move_summary
            ),
        );
    });

    let weak = Rc::downgrade(ctrl);
    p.on_dismiss_compromise_ladder(move || {
        LADDER_CANCEL.with(|slot| {
            if let Some(c) = slot.borrow_mut().take() {
                c.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        CACHED_TIERS.with(|slot| slot.borrow_mut().clear());
        if let Some(ui) = weak.upgrade().and_then(|c| c.borrow().ui.upgrade()) {
            let pg = ui.global::<Planner>();
            pg.set_compromise_busy(false);
            pg.set_compromise_note("".into());
            pg.set_compromise_tiers(ModelRc::new(VecModel::from(Vec::<PlannerCompromiseTier>::new())));
        }
    });

    // ---- Living-room friendly rules preset ----
    let weak = Rc::downgrade(ctrl);
    p.on_apply_living_room_rules(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        let next = SpacingRules {
            room: Some(RoomRules {
                max_front_m: 0.50,
                max_shift_m: 0.65,
                walkway: 0.9144,
                ..ctrl.borrow().auto_rules.room.unwrap_or_default()
            }),
            ..ctrl.borrow().auto_rules
        };
        ctrl.borrow_mut().auto_rules = next;
        super::auto_rules::show(&ctrl, "Applied living-room limits (50 cm front, 65 cm max move).");
        schedule_save(&ctrl);
    });

    // ---- Shareable Before/After floorplan card ----
    let weak = Rc::downgrade(ctrl);
    p.on_export_compare_card(move || {
        let Some(ctrl) = weak.upgrade() else { return };
        export_before_after_card(&ctrl);
    });
}
