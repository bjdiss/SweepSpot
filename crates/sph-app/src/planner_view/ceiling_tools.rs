//! Ceiling panels in the Room planner: the Thickness field, the card for a selection of several
//! ceiling panels, the Select all ceiling panels button of the Acoustic treatment section, Arrange
//! as grid, and moving a selection together with a dragged ceiling panel.

use super::selection::SelectionState;
use super::selection_actions::refresh_selection_only;
use super::{apply_item_move, commit_edit, item_count, item_locks, object_index, object_item, panel_types, Controller};
use crate::{AppWindow, Planner, PlannerCeilingGroup};
use slint::{ComponentHandle, SharedString};
use sph_core::ceiling_grid::{GridError, GridOptions};
use sph_core::planner::{Layout, RoomObject, CEILING_PANEL_THICKNESS_RANGE_M};
use sph_core::units;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What a field of the group card shows when the selected panels differ.
pub(super) const MIXED: &str = "mixed";

/// Space between the panels of a grid until another is typed, m: 5 cm, or 2″ in imperial.
fn default_grid_spacing_m() -> f64 {
    if units::imperial() {
        2.0 * 0.0254
    } else {
        0.05
    }
}

/// What the plan shows about the ceiling panels as a whole.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CeilingTools {
    /// The layout has a ceiling panel (the Select all ceiling panels button shows).
    pub(super) has_panels: bool,
    /// The card for a selection of two or more ceiling panels (`count` 0: no such selection).
    pub(super) group: PlannerCeilingGroup,
}

/// The selected objects, in the order they were selected, when the selection is two or more
/// ceiling panels and nothing else.
pub(super) fn selected_ceiling_panels(layout: &Layout, selection: &SelectionState) -> Option<Vec<usize>> {
    if selection.len() < 2 {
        return None;
    }
    selection
        .items()
        .iter()
        .map(|&i| object_index(layout, i).filter(|&k| layout.objects[k].is_ceiling_panel()))
        .collect()
}

/// The text all of `texts` share, or [`MIXED`].
fn common_text(mut texts: impl Iterator<Item = String>) -> String {
    let Some(first) = texts.next() else { return String::new() };
    if texts.all(|t| t == first) {
        first
    } else {
        MIXED.to_string()
    }
}

/// The air gap above ceiling panel `o` as its field shows it: the one in effect.
fn shown_gap(layout: &Layout, o: &RoomObject) -> f64 {
    sph_core::mounting::mounting(layout.room, o).gap
}

/// A number for the selection `indices` of the group card: a value typed in one of its fields
/// goes to the panels the card showed when it was typed ([`group_is`]).
fn group_tag(indices: &[usize]) -> i32 {
    let hash = indices.iter().fold(indices.len() as u32, |h, &k| h.wrapping_mul(31).wrapping_add(k as u32 + 1));
    (hash & 0x7fff_ffff) as i32
}

/// Whether the group card still shows the selection it had the tag `tag` for.
pub(super) fn group_is(c: &Controller, tag: i32) -> bool {
    selected_ceiling_panels(&c.layout, &c.selection).is_some_and(|indices| group_tag(&indices) == tag)
}

pub(super) fn build_ceiling_tools(layout: &Layout, selection: &SelectionState) -> CeilingTools {
    let mut tools =
        CeilingTools { has_panels: layout.objects.iter().any(|o| o.is_ceiling_panel()), ..CeilingTools::default() };
    let Some(indices) = selected_ceiling_panels(layout, selection) else { return tools };
    let panels = || indices.iter().map(|&k| &layout.objects[k]);
    let first_type = panel_types::chooser_index(layout, indices[0]);
    let same_type = indices.iter().all(|&k| panel_types::chooser_index(layout, k) == first_type);
    let first = layout.objects[indices[0]];
    tools.group = PlannerCeilingGroup {
        count: indices.len() as i32,
        first_item: object_item(layout, indices[0]) as i32,
        all_disabled: panels().all(|o| o.disabled),
        tag: group_tag(&indices),
        thickness_text: common_text(panels().map(RoomObject::thickness_text)).into(),
        air_gap_text: common_text(panels().map(|o| units::small(shown_gap(layout, o)))).into(),
        panel_type_index: if same_type { first_type } else { -1 },
        // As near to a square of panels as their count allows.
        grid_rows: (indices.len() as f64).sqrt().round().max(1.0) as i32,
        grid_spacing_text: units::small(default_grid_spacing_m()).into(),
        grid_along_length: first.d >= first.w,
    };
    tools
}

pub(super) fn apply_ceiling_tools(p: &Planner<'_>, tools: CeilingTools) {
    p.set_has_ceiling_panels(tools.has_panels);
    if tools.group.count < 2 {
        p.set_grid_popup_open(false);
    }
    if p.get_ceiling_group() != tools.group {
        p.set_ceiling_group(tools.group);
    }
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

/// The thickness typed on the group card, given to every selected ceiling panel.
pub(super) fn apply_group_thickness(c: &mut Controller, text: &str) -> bool {
    let Some(indices) = selected_ceiling_panels(&c.layout, &c.selection) else { return false };
    // Still what the field showed: no edit, even where the panels differ by less than it shows.
    let shown = common_text(indices.iter().map(|&k| c.layout.objects[k].thickness_text()));
    if text.trim() == shown {
        return false;
    }
    let room = c.layout.room;
    let mut any = false;
    for k in indices {
        let o = c.layout.objects[k];
        let Some(next) = with_typed_thickness(o, text) else { return false };
        let next = next.clamped(room);
        c.layout.objects[k] = next;
        any |= next != o;
    }
    any
}

/// The air gap typed on the group card, given to every selected ceiling panel, each up to the
/// largest the ceiling above it leaves space for.
pub(super) fn apply_group_air_gap(c: &mut Controller, text: &str) -> bool {
    let Some(indices) = selected_ceiling_panels(&c.layout, &c.selection) else { return false };
    let shown = common_text(indices.iter().map(|&k| units::small(shown_gap(&c.layout, &c.layout.objects[k]))));
    if text.trim() == shown {
        return false;
    }
    let Some(typed) = units::parse_small(text, f64::NAN) else { return false };
    let room = c.layout.room;
    let mut any = false;
    for k in indices {
        let o = c.layout.objects[k];
        let gap = typed.clamp(0.0, sph_core::mounting::air_gap_limit(room, &o));
        if (gap - shown_gap(&c.layout, &o)).abs() < 1e-9 {
            continue;
        }
        c.layout.objects[k].air_gap = (gap > 0.0).then_some(gap);
        any = true;
    }
    any
}

/// Entry `choice` of the panel-type chooser (0: built-in), given to every selected ceiling panel.
pub(super) fn apply_group_panel_type(c: &mut Controller, choice: i32) -> bool {
    let Some(indices) = selected_ceiling_panels(&c.layout, &c.selection) else { return false };
    let id = match usize::try_from(choice) {
        Ok(0) => None,
        Ok(n) => match c.layout.panel_types.get(n - 1) {
            Some(t) => Some(t.id),
            None => return false,
        },
        Err(_) => return false,
    };
    let before = c.layout.objects.clone();
    for k in indices {
        c.layout.set_object_panel_type(k, id);
    }
    c.layout.objects != before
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

/// Whether dragging item `idx` moves the rest of the selection with it: it is a ceiling panel
/// and one of several selected items.
fn drags_selection(c: &Controller, idx: usize) -> bool {
    c.selection.len() > 1
        && c.selection.contains(idx)
        && object_index(&c.layout, idx).is_some_and(|k| c.layout.objects[k].is_ceiling_panel())
}

/// The dragged item `idx` goes to `(x, y)`. A ceiling panel that is one of several selected
/// items takes the others along ([`move_selection`]).
pub(super) fn move_dragged(c: &mut Controller, idx: usize, x: f64, y: f64) {
    let mirror = c.mirror_lock;
    let group = drags_selection(c, idx);
    let Controller { layout, drag_start_layout, selection, axis_locks, .. } = c;
    match drag_start_layout.as_ref().filter(|_| group) {
        Some(start) => move_selection(layout, start, selection.items(), idx, x, y, mirror, axis_locks),
        None => apply_item_move(layout, idx, x, y, mirror),
    }
}

/// Move the items `items` of `layout` together: each goes as far from its place in `start` (the
/// layout when the drag began) as the dragged object `dragged` is from its own when its centre is
/// at `(x, y)`. The move stops where the selected objects would leave the room's width or
/// length, so they keep their places among themselves; each item is then kept inside the room
/// as when it moves alone, and an item with a locked axis stays on it.
#[allow(clippy::too_many_arguments)]
pub(super) fn move_selection(
    layout: &mut Layout,
    start: &Layout,
    items: &[usize],
    dragged: usize,
    x: f64,
    y: f64,
    mirror: bool,
    axis_locks: &HashMap<usize, (bool, bool)>,
) {
    let same_items = start.speakers.len() == layout.speakers.len() && start.objects.len() == layout.objects.len();
    let Some(from) = object_index(start, dragged).filter(|_| same_items).map(|k| start.objects[k].centre()) else {
        apply_item_move(layout, dragged, x, y, mirror);
        return;
    };
    // How far the selected objects can go before one of them is at a wall.
    let mut reach = [f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY];
    for o in items.iter().filter_map(|&i| object_index(start, i)).map(|k| start.objects[k]) {
        reach[0] = reach[0].max(-o.x);
        reach[1] = reach[1].max(-o.y);
        reach[2] = reach[2].min(layout.room.width - o.x - o.w);
        reach[3] = reach[3].min(layout.room.length - o.y - o.d);
    }
    let within = |v: f64, lo: f64, hi: f64| if lo <= hi { v.clamp(lo, hi) } else { 0.0 };
    let (dx, dy) = (within(x - from.0, reach[0], reach[2]), within(y - from.1, reach[1], reach[3]));
    let mut moved_speakers = HashSet::new();
    for &idx in items {
        if idx >= item_count(start) {
            continue;
        }
        let is_speaker = idx > 0 && object_index(start, idx).is_none();
        if is_speaker {
            // A mirrored pair moves once: the partner follows the first of the two.
            if !moved_speakers.insert(idx - 1) {
                continue;
            }
            if let Some(partner) = layout.mirror_of(idx - 1).filter(|_| mirror) {
                moved_speakers.insert(partner);
            }
        }
        let (lock_x, lock_y) = if idx == dragged { (false, false) } else { item_locks(axis_locks, idx) };
        let (px, py) = if idx == 0 {
            (start.seat.x, start.seat.y)
        } else if let Some(k) = object_index(start, idx) {
            start.objects[k].centre()
        } else {
            (start.speakers[idx - 1].pos.x, start.speakers[idx - 1].pos.y)
        };
        let (tx, ty) = (if lock_x { px } else { px + dx }, if lock_y { py } else { py + dy });
        apply_item_move(layout, idx, tx, ty, mirror);
    }
}

pub(super) fn connect_ceiling_tools_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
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
        p.on_group_thickness_entered(move |tag, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            commit_edit(&ctrl, None, move |c| group_is(c, tag) && apply_group_thickness(c, &text));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_group_air_gap_entered(move |tag, text| {
            let Some(ctrl) = weak.upgrade() else { return };
            commit_edit(&ctrl, None, move |c| group_is(c, tag) && apply_group_air_gap(c, &text));
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_group_panel_type_chosen(move |choice| {
            let Some(ctrl) = weak.upgrade() else { return };
            commit_edit(&ctrl, None, move |c| apply_group_panel_type(c, choice));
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
