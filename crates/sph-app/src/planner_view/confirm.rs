//! The pop-up that asks before Reset or Import replaces a room holding the user's work, and
//! that shows a message the user needs to read before going on.

use super::{commit_edit, item_ops, Controller, PlannerTip};
use crate::{AppWindow, Planner};
use slint::{ComponentHandle, SharedString};
use sph_core::planner::Layout;
use std::cell::RefCell;
use std::rc::Rc;

/// What the open pop-up does when its confirm button is chosen.
pub(super) enum PendingConfirm {
    Reset,
    Import { layout: Box<Layout>, tip: PlannerTip },
}

/// What the pop-up says and offers.
struct ConfirmText {
    title: String,
    text: String,
    label: String,
    danger: bool,
    can_cancel: bool,
}

fn count_phrase(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// What Reset or Import takes away with the room: "3 objects", "8 wall panels", "3 objects and
/// 8 wall panels", or "" when the room holds neither.
fn removed_phrase(current: &Layout) -> String {
    let mut parts = Vec::new();
    if !current.objects.is_empty() {
        parts.push(count_phrase(current.objects.len(), "object", "objects"));
    }
    if !current.panels.is_empty() {
        parts.push(count_phrase(current.panels.len(), "wall panel", "wall panels"));
    }
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    join_with_and(&parts)
}

/// "a", "a and b", "a, b and c".
fn join_with_and(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [one] => (*one).to_string(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// The default room Reset puts back (the preference curve, rating limits, and panel types stay).
fn fresh_layout(current: &Layout) -> Layout {
    Layout {
        bass_shelf_db: current.bass_shelf_db,
        rating_limits: current.rating_limits,
        panel_types: current.panel_types.clone(),
        ..Layout::default()
    }
}

/// What resetting `current` to `fresh` removes or puts back, or `None` when the room holds no
/// objects or wall panels and its room, speakers and seat are the defaults (then Reset acts at
/// once).
pub(super) fn reset_warning(current: &Layout, fresh: &Layout) -> Option<String> {
    let mut resets = Vec::new();
    if current.room != fresh.room || current.floor_covering != fresh.floor_covering {
        resets.push("the room");
    }
    if current.speakers != fresh.speakers {
        resets.push("the speakers");
    }
    if current.seat != fresh.seat {
        resets.push("the seat");
    }
    let removed = removed_phrase(current);
    if removed.is_empty() && resets.is_empty() {
        return None;
    }
    let mut text = String::from("This ");
    if !removed.is_empty() {
        text += &format!("removes {removed}");
        if !resets.is_empty() {
            text += if removed.contains(" and ") { ", and " } else { " and " };
        }
    }
    if !resets.is_empty() {
        text += "resets ";
        text += &join_with_and(&resets);
    }
    text += " (Ctrl+Z to undo).";
    Some(text)
}

/// What importing `imported` from `file_name` replaces, or `None` when the current room is the
/// default one or already the same (then Import acts at once).
pub(super) fn import_warning(current: &Layout, imported: &Layout, file_name: &str) -> Option<String> {
    if current == &(Layout { rating_limits: current.rating_limits, ..imported.clone() }) {
        return None;
    }
    reset_warning(current, &fresh_layout(current))?;
    let removed = removed_phrase(current);
    Some(if removed.is_empty() {
        format!("Importing {file_name} replaces the current room, its speakers and its seat (Ctrl+Z to undo).")
    } else {
        format!("Importing {file_name} replaces the current room, including its {removed} (Ctrl+Z to undo).")
    })
}

fn show(ctrl: &Rc<RefCell<Controller>>, pending: Option<PendingConfirm>, t: ConfirmText) {
    let ui = {
        let mut c = ctrl.borrow_mut();
        c.pending_confirm = pending;
        c.ui.upgrade()
    };
    if let Some(ui) = ui {
        let p = ui.global::<Planner>();
        p.set_confirm_text(SharedString::from(t.text));
        p.set_confirm_label(SharedString::from(t.label));
        p.set_confirm_danger(t.danger);
        p.set_confirm_can_cancel(t.can_cancel);
        p.set_confirm_title(SharedString::from(t.title));
    }
}

/// Show a message the user needs to read, with only an OK button.
pub(super) fn show_message(ctrl: &Rc<RefCell<Controller>>, title: &str, text: String) {
    show(ctrl, None, ConfirmText { title: title.into(), text, label: "OK".into(), danger: false, can_cancel: false });
}

/// Close the pop-up and hand back what it was asking about.
fn hide(ctrl: &Rc<RefCell<Controller>>) -> Option<PendingConfirm> {
    let (ui, pending) = {
        let mut c = ctrl.borrow_mut();
        (c.ui.upgrade(), c.pending_confirm.take())
    };
    if let Some(ui) = ui {
        ui.global::<Planner>().set_confirm_title(SharedString::default());
    }
    pending
}

/// Reset the room, first asking when that removes objects or wall panels or resets the room,
/// speakers or seat.
pub(super) fn request_reset(ctrl: &Rc<RefCell<Controller>>) {
    let warning = {
        let c = ctrl.borrow();
        reset_warning(&c.layout, &fresh_layout(&c.layout))
    };
    match warning {
        None => item_ops::reset_room(ctrl),
        Some(text) => show(
            ctrl,
            Some(PendingConfirm::Reset),
            ConfirmText {
                title: "Reset the room and layout?".into(),
                text,
                label: "Reset".into(),
                danger: true,
                can_cancel: true,
            },
        ),
    }
}

/// Put an imported layout in place of the current one, first asking when the current room is
/// not the default one.
pub(super) fn request_import(ctrl: &Rc<RefCell<Controller>>, imported: Layout, file_name: &str, tip: PlannerTip) {
    let warning = import_warning(&ctrl.borrow().layout, &imported, file_name);
    match warning {
        None => apply_import(ctrl, imported, tip),
        Some(text) => show(
            ctrl,
            Some(PendingConfirm::Import { layout: Box::new(imported), tip }),
            ConfirmText {
                title: "Replace the current room?".into(),
                text,
                label: "Replace".into(),
                danger: true,
                can_cancel: true,
            },
        ),
    }
}

fn apply_import(ctrl: &Rc<RefCell<Controller>>, imported: Layout, tip: PlannerTip) {
    commit_edit(ctrl, Some(tip), move |c| {
        c.selection.clear();
        c.axis_locks.clear();
        c.last_bay = None;
        c.last_bays = [None; 4];
        c.sub_drag_start_layout = None;
        c.orient_drag_start_layout = None;
        let rating_limits = c.layout.rating_limits;
        c.layout = imported;
        c.layout.rating_limits = rating_limits;
        c.sync_active_walls();
        true
    });
}

pub(super) fn connect_confirm_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let weak = Rc::downgrade(ctrl);
    ui.global::<Planner>().on_confirm_chosen(move |confirmed| {
        let Some(ctrl) = weak.upgrade() else { return };
        let pending = hide(&ctrl);
        if !confirmed {
            return;
        }
        match pending {
            Some(PendingConfirm::Reset) => item_ops::reset_room(&ctrl),
            Some(PendingConfirm::Import { layout, tip }) => apply_import(&ctrl, *layout, tip),
            None => {}
        }
    });
}
