//! Cross-cutting UI polish: Measure rail persistence, unit/temperature conversion, and undo toast.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, SharedString, Timer, TimerMode};

use super::checks::parse_ref_distance;
use super::{push_speakers, reevaluate, relink, set_status, Shared, INFO, OK};
use crate::model::Position;
use crate::settings::{format_temperature, parse_temperature_c_default};
use crate::view;
use crate::{AppWindow, MeasureUi};

const TOAST_TTL: Duration = Duration::from_secs(8);

/// Snapshot of one or more permanently deleted measurement positions for one-step undo.
pub struct DeletedPositionUndo {
    /// Original `(index, position)` pairs sorted by ascending original index.
    pub entries: Vec<(usize, Position)>,
    pub prev_selected: Option<usize>,
    pub prev_compare: Option<usize>,
}

/// Which destructive action the current toast's Undo button restores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UndoTarget {
    MeasureDelete,
    EqReset,
}

#[derive(Default)]
struct ToastState {
    target: Option<UndoTarget>,
    timer: Rc<Timer>,
}

thread_local! {
    static TOAST: RefCell<ToastState> = RefCell::new(ToastState::default());
}

/// Display a transient undo toast at the bottom center of the window.
pub(crate) fn show_undo_toast(ui: &AppWindow, message: impl Into<String>, target: UndoTarget) {
    ui.set_toast_text(message.into().into());
    ui.set_toast_action_label("Undo".into());
    let weak = ui.as_weak();
    TOAST.with(|cell| {
        let mut t = cell.borrow_mut();
        t.target = Some(target);
        t.timer.stop();
        t.timer.start(TimerMode::SingleShot, TOAST_TTL, move || {
            if let Some(ui) = weak.upgrade() {
                dismiss_toast(&ui);
            }
        });
    });
}

/// Dismiss the toast and clear its pending undo target.
pub(crate) fn dismiss_toast(ui: &AppWindow) {
    ui.set_toast_text("".into());
    ui.set_toast_action_label("".into());
    TOAST.with(|cell| {
        let mut t = cell.borrow_mut();
        t.target = None;
        t.timer.stop();
    });
}

/// Dismiss the undo toast if it belongs to a deleted measurement position.
pub(super) fn dismiss_measure_toast(ui: &AppWindow) {
    let is_measure = TOAST.with(|cell| cell.borrow().target == Some(UndoTarget::MeasureDelete));
    if is_measure {
        dismiss_toast(ui);
    }
}

/// Sync persisted Measure rail layout into Slint on startup.
pub(super) fn sync_rail_layout(ui: &AppWindow, st: &super::State) {
    let m = ui.global::<MeasureUi>();
    let s = &st.settings;
    m.set_setup_rail_open(s.measure_setup_rail_open);
    let sw = if s.measure_setup_width.is_finite() { s.measure_setup_width.clamp(252.0, 400.0) } else { 318.0 };
    let pw = if s.measure_positions_width.is_finite() { s.measure_positions_width.clamp(228.0, 380.0) } else { 296.0 };
    m.set_setup_rail_width(sw);
    m.set_positions_rail_width(pw);
}

/// Wire Measure rail persistence and global undo toast callbacks.
pub(super) fn connect(ui: &AppWindow, shared: &Shared) {
    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ui.global::<MeasureUi>().on_rail_layout_changed(move || {
            let Some(ui) = weak.upgrade() else { return };
            let m = ui.global::<MeasureUi>();
            let open = m.get_setup_rail_open();
            let sw = m.get_setup_rail_width().clamp(252.0, 400.0);
            let pw = m.get_positions_rail_width().clamp(228.0, 380.0);
            let mut st = sh.lock().unwrap();
            st.settings.measure_setup_rail_open = open;
            st.settings.measure_setup_width = sw;
            st.settings.measure_positions_width = pw;
            st.settings.save();
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_toast_dismiss(move || {
            if let Some(ui) = weak.upgrade() {
                dismiss_toast(&ui);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let sh = shared.clone();
        ui.on_toast_action(move || {
            let Some(ui) = weak.upgrade() else { return };
            let target = TOAST.with(|cell| cell.borrow().target);
            if target == Some(UndoTarget::MeasureDelete) {
                let blocked = {
                    let st = sh.lock().unwrap();
                    st.busy || st.reanalysing
                };
                if blocked {
                    set_status(&ui, INFO, "Wait for the current task to finish before undoing.");
                    return;
                }
            }
            TOAST.with(|cell| cell.borrow_mut().target = None);
            dismiss_toast(&ui);
            match target {
                Some(UndoTarget::MeasureDelete) => undo_delete_position(&ui, &sh),
                Some(UndoTarget::EqReset) => {
                    let _ = crate::eq_view::undo_last_reset(&ui);
                }
                None => {}
            }
        });
    }
}

/// Handle switching length/temperature units between metric and imperial.
pub(super) fn handle_units_changed(ui: &AppWindow, sh: &Shared, imperial: bool) {
    let (prev_ref_m, prev_temp_c) = {
        let st = sh.lock().unwrap();
        let temp_c = st.settings.temperature_c();
        (parse_ref_distance(&st.settings.ref_distance), temp_c)
    };
    sph_core::units::set_imperial(imperial);
    {
        let mut st = sh.lock().unwrap();
        st.settings.imperial = imperial;
        if let Some(m) = prev_ref_m {
            let formatted = sph_core::units::field(m);
            st.settings.ref_distance = formatted.clone();
            ui.set_ref_distance(formatted.into());
        }
        if let Some(c) = prev_temp_c {
            let formatted = format_temperature(c, imperial);
            st.settings.temperature = formatted.clone();
            ui.set_temperature(formatted.into());
        }
        st.settings.save();
    }
    ui.global::<crate::Planner>().set_imperial(imperial);
    crate::planner_view::refresh_units(ui);
    let st = sh.lock().unwrap();
    push_speakers(ui, &st);
    view::push_positions(ui, &st);
    view::push_results(ui, &st);
    view::push_room(ui, &st);
}

/// Accept a typed room temperature using the active unit system as default when no suffix is given.
pub(super) fn handle_temperature_accepted(ui: &AppWindow, shared: &Shared, text: SharedString) -> bool {
    let mut st = shared.lock().unwrap();
    let before = st.settings.temperature_c();
    if let Some(c) = parse_temperature_c_default(&text, st.settings.imperial) {
        let formatted = format_temperature(c, st.settings.imperial);
        st.settings.temperature = formatted.clone();
        ui.set_temperature(formatted.into());
    } else if text.trim().is_empty() {
        st.settings.temperature.clear();
    }
    st.settings.save();
    before != st.settings.temperature_c()
}

fn undo_delete_position(ui: &AppWindow, sh: &Shared) {
    let restored = {
        let mut st = sh.lock().unwrap();
        if st.busy || st.reanalysing {
            set_status(ui, INFO, "Wait for the current task to finish before undoing.");
            return;
        }
        let Some(undo) = st.deleted_undo.take() else { return };
        let count = undo.entries.len();
        if count == 0 {
            return;
        }
        let first_idx = undo.entries[0].0;
        let single_name = (count == 1).then(|| undo.entries[0].1.name.clone());
        for (orig_idx, pos) in undo.entries {
            let insert_at = orig_idx.min(st.positions.len());
            st.positions.insert(insert_at, pos);
            if let Some(seq) = &mut st.sequence {
                if seq.position >= insert_at {
                    seq.position += 1;
                }
            }
            if let Some(pm) = &mut st.pending_mains {
                match &mut pm.kind {
                    super::Kind::Repeat { position, .. } | super::Kind::Point { position, .. } => {
                        if *position >= insert_at {
                            *position += 1;
                        }
                    }
                    super::Kind::NewPosition => {}
                }
            }
        }
        // `prev_compare` was captured before deletion (pre-delete coordinates), so do not shift it again.
        st.compare = undo.prev_compare.filter(|&c| c < st.positions.len() && !st.positions[c].hidden);
        st.clear_multi_select();
        st.selected = undo
            .prev_selected
            .filter(|&s| s < st.positions.len() && !st.positions[s].hidden)
            .or_else(|| (first_idx < st.positions.len() && !st.positions[first_idx].hidden).then_some(first_idx));
        st.selection_anchor = st.selected;
        st.room.invalidate();
        st.version = st.version.wrapping_add(1);
        let opts = st.options();
        let cal = st.calibration.clone();
        relink(&mut st.positions, cal.as_ref(), &opts);
        reevaluate(&mut st);
        st.touch();
        view::push_all(ui, &st);
        push_speakers(ui, &st);
        crate::eq_view::refresh_with_state(ui, &st);
        let msg = match single_name {
            Some(name) => format!("Restored {name}."),
            None => format!("Restored {count} positions."),
        };
        set_status(ui, OK, msg);
        true
    };
    if restored {
        view::maybe_compute_room(ui, sh);
    }
}
