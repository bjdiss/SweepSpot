//! Plan view panning: a right, middle or Alt + left drag moves the plan from anywhere on it,
//! over items too. A press that does not move keeps its click (a right click opens the item's
//! menu). Every touch area on the plan forwards its pointer events here through the `RoomView`
//! global, so a pan carries on over whatever the pointer passes.

use crate::{AppWindow, RoomView};
use glam::{vec2, Vec2};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// Pointer travel, px, on either axis before a press becomes a pan: the item drag threshold.
pub(super) const PAN_THRESHOLD_PX: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Button {
    Other,
    Left,
    Right,
    Middle,
}

impl Button {
    /// From `RoomView.plan-pointer`'s button: 1 left, 2 right, 3 middle, anything else other.
    fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Left,
            2 => Self::Right,
            3 => Self::Middle,
            _ => Self::Other,
        }
    }
}

/// What the touch area that got the event does with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reply {
    /// Not a pan's event: the touch area handles it as before.
    Ignored = 0,
    /// The pan used it: the touch area does nothing more.
    Used = 1,
    /// A pan press released without moving: the touch area runs its click for that button.
    Click = 2,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    button: Button,
    start: Vec2,
    from: Vec2,
    moving: bool,
}

#[derive(Default)]
pub(super) struct PlanPan {
    press: Option<Press>,
}

impl PlanPan {
    /// A press at `at` (window px) with the view offset `pan`: right and middle start a pan,
    /// left only with Alt held. Another press during a pan is used up by it.
    pub(super) fn down(&mut self, button: Button, alt: bool, at: Vec2, pan: Vec2) -> Reply {
        if self.press.is_some() {
            return Reply::Used;
        }
        if !matches!(button, Button::Right | Button::Middle) && !(button == Button::Left && alt) {
            return Reply::Ignored;
        }
        self.press = Some(Press { button, start: at, from: pan, moving: false });
        Reply::Used
    }

    /// The pointer moved to `at`: the view's new offset once the press has gone past the
    /// threshold, `None` before that or when there is no pan.
    pub(super) fn motion(&mut self, at: Vec2) -> Option<Vec2> {
        let press = self.press.as_mut()?;
        let d = at - press.start;
        if !press.moving && d.x.abs() < PAN_THRESHOLD_PX && d.y.abs() < PAN_THRESHOLD_PX {
            return None;
        }
        press.moving = true;
        Some(press.from + d)
    }

    /// A release ends the pan: as a click when it is the pan's button and it never moved.
    /// The release of another button ends it too, because the touch area that took the press
    /// gives up the pointer on any release; the pan's own release may then land on an area
    /// that does not forward it here, and the view would go on following the pointer.
    pub(super) fn up(&mut self, button: Button) -> Reply {
        match self.press.take() {
            None => Reply::Ignored,
            Some(press) if press.button == button && !press.moving => Reply::Click,
            Some(_) => Reply::Used,
        }
    }

    /// The press was cancelled (the pointer left the window): the pan ends without a click.
    pub(super) fn cancel(&mut self) -> Reply {
        if self.press.take().is_some() {
            Reply::Used
        } else {
            Reply::Ignored
        }
    }

    /// Whether the view is following the pointer.
    pub(super) fn panning(&self) -> bool {
        self.press.is_some_and(|p| p.moving)
    }

    /// One `RoomView.plan-pointer` event (kind 0 down, 1 move, 2 up, 3 cancel): the reply and
    /// the view's new offset, if it moved.
    pub(super) fn pointer(&mut self, kind: i32, button: i32, alt: bool, at: Vec2, pan: Vec2) -> (Reply, Option<Vec2>) {
        match kind {
            0 => (self.down(Button::from_index(button), alt, at, pan), None),
            1 => {
                let moved = self.motion(at);
                (if self.press.is_some() { Reply::Used } else { Reply::Ignored }, moved)
            }
            2 => (self.up(Button::from_index(button)), None),
            _ => (self.cancel(), None),
        }
    }
}

pub(super) fn connect(ui: &AppWindow) {
    let state = Rc::new(RefCell::new(PlanPan::default()));
    let weak = ui.as_weak();
    ui.global::<RoomView>().on_plan_pointer(move |kind, button, alt, x, y| {
        let Some(ui) = weak.upgrade() else { return Reply::Ignored as i32 };
        let v = ui.global::<RoomView>();
        let mut pan = state.borrow_mut();
        let (reply, moved) = pan.pointer(kind, button, alt, vec2(x, y), vec2(v.get_plan_pan_x(), v.get_plan_pan_y()));
        if let Some(offset) = moved {
            v.set_plan_pan_x(offset.x);
            v.set_plan_pan_y(offset.y);
        }
        v.set_plan_panning(pan.panning());
        reply as i32
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec2, b: Vec2) -> bool {
        (a - b).abs().max_element() < 1e-4
    }

    #[test]
    fn a_right_press_that_does_not_move_is_a_click_and_leaves_the_view() {
        let mut pan = PlanPan::default();
        assert_eq!(pan.down(Button::Right, false, vec2(100., 80.), vec2(5., -7.)), Reply::Used);
        // Under the threshold on both axes: no pan yet.
        assert_eq!(pan.motion(vec2(102., 78.)), None);
        assert!(!pan.panning());
        assert_eq!(pan.up(Button::Right), Reply::Click);
        assert!(!pan.panning());
        // The press is over: a later move is not the pan's.
        assert_eq!(pan.pointer(1, 0, false, vec2(140., 80.), Vec2::ZERO), (Reply::Ignored, None));
    }

    #[test]
    fn a_right_drag_past_the_threshold_pans_by_the_whole_pointer_travel() {
        let mut pan = PlanPan::default();
        pan.down(Button::Right, false, vec2(100., 80.), vec2(5., -7.));
        let moved = pan.motion(vec2(100., 80. + PAN_THRESHOLD_PX)).unwrap();
        assert!(near(moved, vec2(5., -7. + PAN_THRESHOLD_PX)));
        assert!(pan.panning());
        // Once moving, a step back under the threshold still follows the pointer.
        let back = pan.motion(vec2(101., 80.)).unwrap();
        assert!(near(back, vec2(6., -7.)));
        let far = pan.motion(vec2(40., 200.)).unwrap();
        assert!(near(far, vec2(-55., 113.)));
        assert_eq!(pan.up(Button::Right), Reply::Used);
        assert!(!pan.panning());
    }

    #[test]
    fn middle_and_alt_left_pan_but_a_plain_left_press_is_left_to_the_item() {
        let mut pan = PlanPan::default();
        assert_eq!(pan.down(Button::Left, false, Vec2::ZERO, Vec2::ZERO), Reply::Ignored);
        assert_eq!(pan.motion(vec2(50., 0.)), None);
        assert_eq!(pan.up(Button::Left), Reply::Ignored);

        assert_eq!(pan.down(Button::Middle, false, Vec2::ZERO, Vec2::ZERO), Reply::Used);
        assert!(near(pan.motion(vec2(-20., 4.)).unwrap(), vec2(-20., 4.)));
        assert_eq!(pan.up(Button::Middle), Reply::Used);

        assert_eq!(pan.down(Button::Left, true, Vec2::ZERO, vec2(1., 1.)), Reply::Used);
        assert!(near(pan.motion(vec2(0., 10.)).unwrap(), vec2(1., 11.)));
        assert_eq!(pan.up(Button::Left), Reply::Used);

        // Back and forward buttons do not pan.
        assert_eq!(pan.down(Button::Other, true, Vec2::ZERO, Vec2::ZERO), Reply::Ignored);
    }

    #[test]
    fn another_button_during_a_pan_is_used_up_and_its_release_ends_the_pan() {
        let mut pan = PlanPan::default();
        pan.down(Button::Right, false, Vec2::ZERO, Vec2::ZERO);
        pan.motion(vec2(10., 0.));
        assert_eq!(pan.down(Button::Left, false, vec2(10., 0.), Vec2::ZERO), Reply::Used);
        assert!(pan.panning());
        assert_eq!(pan.up(Button::Left), Reply::Used);
        // The pan's own release may now land somewhere that does not forward it: hover moves
        // and the next plain left press are no longer taken by a pan that never ended.
        assert!(!pan.panning());
        assert_eq!(pan.pointer(1, 0, false, vec2(30., 0.), Vec2::ZERO), (Reply::Ignored, None));
        assert_eq!(pan.down(Button::Left, false, vec2(30., 0.), Vec2::ZERO), Reply::Ignored);
        // Or it lands on the plan after all: nothing to end, and no click.
        assert_eq!(pan.up(Button::Right), Reply::Ignored);
    }

    #[test]
    fn a_right_press_ended_by_another_release_is_not_a_click() {
        let mut pan = PlanPan::default();
        pan.down(Button::Right, false, Vec2::ZERO, Vec2::ZERO);
        pan.down(Button::Left, false, Vec2::ZERO, Vec2::ZERO);
        assert_eq!(pan.up(Button::Left), Reply::Used);
        assert_eq!(pan.up(Button::Right), Reply::Ignored);
    }

    #[test]
    fn a_cancelled_press_ends_without_a_click() {
        let mut pan = PlanPan::default();
        assert_eq!(pan.cancel(), Reply::Ignored);
        pan.down(Button::Right, false, Vec2::ZERO, Vec2::ZERO);
        assert_eq!(pan.pointer(3, 0, false, Vec2::ZERO, Vec2::ZERO), (Reply::Used, None));
        assert_eq!(pan.up(Button::Right), Reply::Ignored);
    }

    #[test]
    fn pointer_reads_the_kind_and_button_codes_of_the_slint_side() {
        let mut pan = PlanPan::default();
        assert_eq!(pan.pointer(0, 2, false, vec2(10., 10.), vec2(3., 4.)), (Reply::Used, None));
        let (reply, moved) = pan.pointer(1, 0, false, vec2(10., 30.), Vec2::ZERO);
        assert_eq!(reply, Reply::Used);
        assert!(near(moved.unwrap(), vec2(3., 24.)));
        // The release of another button (1 = left) ends the right-button pan.
        assert_eq!(pan.pointer(2, 1, false, vec2(10., 30.), Vec2::ZERO).0, Reply::Used);
        assert_eq!(pan.pointer(2, 2, false, vec2(10., 30.), Vec2::ZERO).0, Reply::Ignored);
        assert_eq!(pan.pointer(0, 3, false, Vec2::ZERO, Vec2::ZERO).0, Reply::Used);
        assert_eq!(pan.pointer(2, 3, false, Vec2::ZERO, Vec2::ZERO).0, Reply::Click);
    }
}
