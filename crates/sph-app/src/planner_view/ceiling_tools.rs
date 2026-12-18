//! Ceiling panels in the Room planner: the Thickness field, the Select all ceiling panels button
//! of the Acoustic treatment section and Arrange as grid. The card for several selected objects, ceiling panels
//! among them, is in [`super::group_tools`].

use super::group_tools::selected_objects;
use super::selection::SelectionState;
use super::selection_actions::refresh_selection_only;
use super::{commit_edit, object_index, object_item, Controller};
use crate::{AppWindow, Planner};
use slint::{ComponentHandle, SharedString};
use sph_core::ceiling_grid::{GridError, GridOptions};
use sph_core::planner::{Layout, RoomObject, CEILING_PANEL_THICKNESS_RANGE_M};
use sph_core::units;
use std::cell::RefCell;
use std::rc::Rc;

/// Whether the layout has a ceiling panel, disabled ones included: the Select all ceiling
/// panels button shows.
pub(super) fn has_ceiling_panels(layout: &Layout) -> bool {
    layout.objects.iter().any(|o| o.is_ceiling_panel())
}

/// The selected objects, in the order they were selected, when the selection is two or more
/// ceiling panels and nothing else.
pub(super) fn selected_ceiling_panels(layout: &Layout, selection: &SelectionState) -> Option<Vec<usize>> {
    selected_objects(layout, selection).filter(|indices| indices.iter().all(|&k| layout.objects[k].is_ceiling_panel()))
}

/// Ceiling panel `o` with the thickness typed as `text`, kept in its range; `None` when the text
/// is no length.
fn with_typed_thickness(o: RoomObject, text: &str) -> Option<RoomObject> {
    let (lo, hi) = CEILING_PANEL_THICKNESS_RANGE_M;
    let typed = units::parse_small(text, f64::NAN)?;
    Some(o.with_typed_thickness_in(typed.clamp(lo, hi), units::imperial()))
}

/// A ceiling panel's thickness typed in the Properties panel: from 2 to 30 cm.
pub(super) fn apply_thickness_for_item(c: &mut Controller, idx: usize, text: &str) -> bool {
    let Some(k) = object_index(&c.layout, idx) else { return false };
    let o = c.layout.objects[k];
    if !o.is_ceiling_panel() {
        return false;
    }
    // Still what the field showed: no edit.
    if text.trim() == o.thickness_text() {
        return false;
    }
    let Some(next) = with_typed_thickness(o, text) else { return false };
    let next = next.clamped(c.layout.room);
    c.layout.objects[k] = next;
    next != o
}

/// Select every ceiling panel of the layout, and nothing else.
pub(super) fn select_ceiling_panels(c: &mut Controller) {
    c.selection.clear();
    for k in c.layout.ceiling_panel_indices() {
        c.selection.toggle_item(object_item(&c.layout, k));
    }
}

/// Lay the selected ceiling panels out as a grid, as the pop-up asks: `rows` and `spacing` as
/// typed, the panels' long side along the room's length or its width, centred where the panels
/// are now or on the listening area. `Err` is the note the pop-up shows; nothing changes then.
pub(super) fn arrange_selected_as_grid(
    c: &mut Controller,
    rows: &str,
    spacing: &str,
    along_length: bool,
    on_listening_area: bool,
) -> Result<(), String> {
    let Some(indices) = selected_ceiling_panels(&c.layout, &c.selection) else {
        // Enough is selected, but one of the items is no ceiling panel.
        let error = if c.selection.len() >= 2 { GridError::NotCeilingPanels } else { GridError::TooFewPanels };
        return Err(error.message().to_string());
    };
    let Some(rows) = rows.trim().parse::<usize>().ok().filter(|r| *r >= 1) else {
        return Err("Rows: type a whole number, 1 or more.".to_string());
    };
    let Some(spacing_m) = units::parse_small(spacing, f64::NAN).filter(|s| *s >= 0.0) else {
        return Err("Spacing: type a length, 0 or more (for example 5 cm or 2 in).".to_string());
    };
    let centre = if on_listening_area {
        c.layout.ceiling_panel_spot()
    } else {
        c.layout.objects_centre(&indices).unwrap_or_else(|| c.layout.ceiling_panel_spot())
    };
    let opts = GridOptions { rows, spacing_m, long_side_along_length: along_length, centre };
    c.layout.arrange_ceiling_panels(&indices, opts).map(|_| ()).map_err(|e| e.message().to_string())
}

pub(super) fn connect_ceiling_panel_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    {
        let weak = Rc::downgrade(ctrl);
        p.on_item_thickness_entered(move |index, text| {
            let (Some(ctrl), Ok(idx)) = (weak.upgrade(), usize::try_from(index)) else { return };
            commit_edit(&ctrl, None, move |c| apply_thickness_for_item(c, idx, &text));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_select_ceiling_panels(move || {
            let Some(ctrl) = weak.upgrade() else { return };
            refresh_selection_only(&ctrl, true, select_ceiling_panels);
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_arrange_grid(move |rows, spacing, along_length, on_listening_area| {
            let Some(ctrl) = weak.upgrade() else { return SharedString::default() };
            let mut note = String::new();
            commit_edit(&ctrl, None, |c| {
                match arrange_selected_as_grid(c, &rows, &spacing, along_length, on_listening_area) {
                    Ok(()) => true,
                    Err(e) => {
                        note = e;
                        false
                    }
                }
            });
            note.into()
        });
    }
}
