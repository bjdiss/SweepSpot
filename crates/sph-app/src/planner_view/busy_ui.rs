//! Temporal smoothing for transient Room planner busy indicators (`Updating map…`,
//! `Sim: <load>`, and `simulating…`). Short jobs finish silently so the UI feels instant;
//! longer or rapid back-to-back updates fade in smoothly and stay steady without strobing.

use super::Controller;
use crate::{AppWindow, Planner};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Ignore jobs shorter than this so fast updates feel instant with zero badge flash.
const SHOW_DELAY: Duration = Duration::from_millis(160);
/// Keep an indicator readable for at least this long once shown.
const MIN_VISIBLE: Duration = Duration::from_millis(320);
/// Wait this long after work ends before hiding; bridges rapid drag ticks and the
/// 180 ms standing-wave frequency refine timer.
const CLEAR_GRACE: Duration = Duration::from_millis(220);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BusyChannel {
    Heatmap,
    Acoustics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BusyAction {
    NoChange,
    CancelTimer,
    Schedule(Duration),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimerOutcome {
    NoChange,
    SetShown(bool),
    Reschedule(Duration),
}

#[derive(Debug, Default)]
struct BusySmoother {
    raw: bool,
    shown: bool,
    shown_at: Option<Instant>,
    idle_since: Option<Instant>,
}

impl BusySmoother {
    fn set_raw(&mut self, raw: bool, now: Instant) -> BusyAction {
        if self.raw == raw {
            return BusyAction::NoChange;
        }
        self.raw = raw;
        match (raw, self.shown) {
            (true, false) => BusyAction::Schedule(SHOW_DELAY),
            (false, false) => BusyAction::CancelTimer,
            (true, true) => {
                self.idle_since = None;
                BusyAction::CancelTimer
            }
            (false, true) => {
                self.idle_since = Some(now);
                BusyAction::Schedule(self.hide_remaining(now))
            }
        }
    }

    fn on_timer(&mut self, now: Instant) -> TimerOutcome {
        if !self.shown && self.raw {
            self.shown = true;
            self.shown_at = Some(now);
            self.idle_since = None;
            TimerOutcome::SetShown(true)
        } else if self.shown && !self.raw {
            let rem = self.hide_remaining(now);
            if !rem.is_zero() {
                TimerOutcome::Reschedule(rem)
            } else {
                self.shown = false;
                self.shown_at = None;
                self.idle_since = None;
                TimerOutcome::SetShown(false)
            }
        } else {
            TimerOutcome::NoChange
        }
    }

    fn hide_remaining(&self, now: Instant) -> Duration {
        let grace =
            self.idle_since.map_or(Duration::ZERO, |t| CLEAR_GRACE.saturating_sub(now.saturating_duration_since(t)));
        let hold =
            self.shown_at.map_or(Duration::ZERO, |t| MIN_VISIBLE.saturating_sub(now.saturating_duration_since(t)));
        grace.max(hold)
    }

    fn reset(&mut self) -> bool {
        let was_shown = self.shown;
        *self = Self::default();
        was_shown
    }
}

#[derive(Default)]
struct BusySlot {
    smoother: BusySmoother,
    timer: Timer,
}

#[derive(Default)]
pub(super) struct BusyUi {
    heatmap: BusySlot,
    acoustics: BusySlot,
}

impl BusyUi {
    fn slot_mut(&mut self, ch: BusyChannel) -> &mut BusySlot {
        match ch {
            BusyChannel::Heatmap => &mut self.heatmap,
            BusyChannel::Acoustics => &mut self.acoustics,
        }
    }

    /// Stop all pending timers and clear smoothed state (e.g. when leaving the Planner tab).
    /// Returns whether either UI property was visible and needs clearing.
    pub(super) fn reset(&mut self) -> (bool, bool) {
        self.heatmap.timer.stop();
        self.acoustics.timer.stop();
        (self.heatmap.smoother.reset(), self.acoustics.smoother.reset())
    }
}

fn apply_channel(ui: &AppWindow, ch: BusyChannel, shown: bool) {
    let p = ui.global::<Planner>();
    match ch {
        BusyChannel::Heatmap => p.set_heatmap_busy(shown),
        BusyChannel::Acoustics => p.set_acoustics_busy(shown),
    }
}

fn start_channel_timer(slot: &BusySlot, weak: Weak<RefCell<Controller>>, ch: BusyChannel, delay: Duration) {
    slot.timer.start(TimerMode::SingleShot, delay, move || {
        on_timer(&weak, ch);
    });
}

fn on_timer(weak: &Weak<RefCell<Controller>>, ch: BusyChannel) {
    let Some(ctrl) = weak.upgrade() else { return };
    let (ui, shown) = {
        let mut c = ctrl.borrow_mut();
        let slot = c.busy_ui.slot_mut(ch);
        match slot.smoother.on_timer(Instant::now()) {
            TimerOutcome::NoChange => (None, None),
            TimerOutcome::Reschedule(rem) => {
                start_channel_timer(slot, Rc::downgrade(&ctrl), ch, rem);
                (None, None)
            }
            TimerOutcome::SetShown(shown) => (c.ui.upgrade(), Some(shown)),
        }
    };
    if let (Some(ui), Some(shown)) = (ui, shown) {
        apply_channel(&ui, ch, shown);
    }
}

fn set_busy(ctrl: &Rc<RefCell<Controller>>, ch: BusyChannel, raw: bool) {
    let mut c = ctrl.borrow_mut();
    let slot = c.busy_ui.slot_mut(ch);
    match slot.smoother.set_raw(raw, Instant::now()) {
        BusyAction::NoChange => {}
        BusyAction::CancelTimer => slot.timer.stop(),
        BusyAction::Schedule(delay) => start_channel_timer(slot, Rc::downgrade(ctrl), ch, delay),
    }
}

pub(super) fn set_heatmap_busy(ctrl: &Rc<RefCell<Controller>>, raw: bool) {
    set_busy(ctrl, BusyChannel::Heatmap, raw);
}

pub(super) fn set_acoustics_busy(ctrl: &Rc<RefCell<Controller>>, raw: bool) {
    set_busy(ctrl, BusyChannel::Acoustics, raw);
}

/// Immediately clear any visible busy indicators returned by [`BusyUi::reset`].
pub(super) fn clear_hidden_ui(ui: &AppWindow, (heatmap_was_shown, acoustics_was_shown): (bool, bool)) {
    if heatmap_was_shown {
        apply_channel(ui, BusyChannel::Heatmap, false);
    }
    if acoustics_was_shown {
        apply_channel(ui, BusyChannel::Acoustics, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_job_never_shows_indicator() {
        let t0 = Instant::now();
        let mut s = BusySmoother::default();
        assert_eq!(s.set_raw(true, t0), BusyAction::Schedule(SHOW_DELAY));
        assert_eq!(s.set_raw(false, t0 + Duration::from_millis(80)), BusyAction::CancelTimer);
        assert_eq!(s.on_timer(t0 + SHOW_DELAY), TimerOutcome::NoChange);
        assert!(!s.shown);
    }

    #[test]
    fn long_job_shows_at_delay_and_respects_min_visible_hold() {
        let t0 = Instant::now();
        let mut s = BusySmoother::default();
        assert_eq!(s.set_raw(true, t0), BusyAction::Schedule(SHOW_DELAY));
        assert_eq!(s.set_raw(true, t0 + Duration::from_millis(50)), BusyAction::NoChange);

        let t_show = t0 + SHOW_DELAY;
        assert_eq!(s.on_timer(t_show), TimerOutcome::SetShown(true));
        assert!(s.shown);

        // Finishes 40 ms after appearing: held until MIN_VISIBLE (320 ms) > CLEAR_GRACE (220 ms).
        let t_done = t_show + Duration::from_millis(40);
        assert_eq!(s.set_raw(false, t_done), BusyAction::Schedule(Duration::from_millis(280)));

        // Early wakeup reschedules the remaining duration instead of hiding early.
        let t_early = t_show + Duration::from_millis(250);
        assert_eq!(s.on_timer(t_early), TimerOutcome::Reschedule(Duration::from_millis(70)));
        assert!(s.shown);

        assert_eq!(s.on_timer(t_show + MIN_VISIBLE), TimerOutcome::SetShown(false));
        assert!(!s.shown);
    }

    #[test]
    fn brief_gap_between_jobs_keeps_indicator_steady() {
        let t0 = Instant::now();
        let mut s = BusySmoother::default();
        s.set_raw(true, t0);
        let t_show = t0 + SHOW_DELAY;
        assert_eq!(s.on_timer(t_show), TimerOutcome::SetShown(true));

        let t_done1 = t_show + Duration::from_millis(500);
        assert_eq!(s.set_raw(false, t_done1), BusyAction::Schedule(CLEAR_GRACE));

        // Next job begins 180 ms later (e.g. freq refine timer): stays on with zero blink.
        let t_next = t_done1 + Duration::from_millis(180);
        assert_eq!(s.set_raw(true, t_next), BusyAction::CancelTimer);
        assert!(s.shown);

        let t_done2 = t_next + Duration::from_millis(100);
        assert_eq!(s.set_raw(false, t_done2), BusyAction::Schedule(CLEAR_GRACE));
        assert_eq!(s.on_timer(t_done2 + CLEAR_GRACE), TimerOutcome::SetShown(false));
    }

    #[test]
    fn reset_clears_state_and_reports_previous_visibility() {
        let t0 = Instant::now();
        let mut s = BusySmoother::default();
        s.set_raw(true, t0);
        assert!(!s.reset());

        s.set_raw(true, t0);
        s.on_timer(t0 + SHOW_DELAY);
        assert!(s.reset());
        assert!(!s.shown && !s.raw);
    }
}
