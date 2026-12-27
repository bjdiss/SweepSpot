//! UI synchronization, validation, and callbacks for measurement & rating frequency limits.

use super::*;
use crate::{AppWindow, MeasureUi};
use slint::{ComponentHandle, SharedString, Weak};
use sph_core::freq_limits::{
    format_freq_hz, format_freq_input, parse_freq_hz, RatingFreqLimits, SweepFreqLimits, DEFAULT_SWEEP_MAX_HZ,
    DEFAULT_SWEEP_MIN_HZ,
};

/// Compact badge string shown when custom sweep or rating limits are active (empty when all default).
pub(super) fn summary_badge(s: &Settings) -> String {
    let sweep = s.sweep_limits();
    let rating = s.rating_limits();
    let mut parts = Vec::new();
    if let Some(r) = rating.summary() {
        parts.push(format!("Rate {r}"));
    }
    if !sweep.is_default() {
        parts.push(format!("Sweep {}–{}", format_freq_hz(sweep.min_hz), format_freq_hz(sweep.max_hz)));
    }
    parts.join(" · ")
}

/// Setup warning if the configured rating range extends beyond the configured sweep range.
pub(super) fn setup_warning(st: &State) -> Option<String> {
    let sweep = st.settings.sweep_limits();
    let rating = st.settings.rating_limits();
    let low_mismatch = rating.min_hz.is_some_and(|lo| lo < sweep.min_hz - 0.5);
    let high_mismatch = rating.max_hz.is_some_and(|hi| hi > sweep.max_hz + 0.5);
    if !low_mismatch && !high_mismatch {
        return None;
    }
    Some(format!(
        "Rating range ({}) extends beyond the measurement sweep ({}–{}). Unmeasured frequencies will be clamped to the swept band.",
        rating.summary().unwrap_or_else(|| "Auto".to_string()),
        format_freq_hz(sweep.min_hz),
        format_freq_hz(sweep.max_hz),
    ))
}

/// Push current frequency-limit text fields and badge to the UI (both Measure and Room planner).
pub(super) fn sync_ui(ui: &AppWindow, st: &State) {
    let m = ui.global::<MeasureUi>();
    let p = ui.global::<crate::Planner>();
    let sweep = st.settings.sweep_limits();
    let rating = st.settings.rating_limits();
    let r_min: SharedString = rating.min_hz.map(format_freq_input).unwrap_or_default().into();
    let r_max: SharedString = rating.max_hz.map(format_freq_input).unwrap_or_default().into();
    m.set_sweep_min_hz(format_freq_input(sweep.min_hz).into());
    m.set_sweep_max_hz(format_freq_input(sweep.max_hz).into());
    m.set_rating_min_hz(r_min.clone());
    m.set_rating_max_hz(r_max.clone());
    m.set_freq_limits_badge(summary_badge(&st.settings).into());
    p.set_rating_min_hz(r_min);
    p.set_rating_max_hz(r_max);
}

/// Apply a user edit to one end of the measurement sweep limits. Returns `Ok(changed)` or an error message.
pub(crate) fn apply_sweep_edit(settings: &mut Settings, is_min: bool, text: &str) -> Result<bool, String> {
    let trimmed = text.trim();
    let val = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        if is_min {
            DEFAULT_SWEEP_MIN_HZ
        } else {
            DEFAULT_SWEEP_MAX_HZ
        }
    } else {
        parse_freq_hz(trimmed).ok_or_else(|| "Enter a frequency in Hz (e.g. 40, 50 Hz, 16k).".to_string())?
    };
    let cur = settings.sweep_limits();
    let cand = if is_min {
        SweepFreqLimits { min_hz: val, max_hz: cur.max_hz }
    } else {
        SweepFreqLimits { min_hz: cur.min_hz, max_hz: val }
    };
    let valid = cand.validate()?;
    let changed = (valid.min_hz - cur.min_hz).abs() > 1e-6 || (valid.max_hz - cur.max_hz).abs() > 1e-6;
    settings.sweep_min_hz = valid.min_hz;
    settings.sweep_max_hz = valid.max_hz;
    Ok(changed)
}

/// Apply a user edit to one end of the rating frequency limits. Empty or `"auto"` clears to Auto.
pub(crate) fn apply_rating_edit(settings: &mut Settings, is_min: bool, text: &str) -> Result<bool, String> {
    let trimmed = text.trim();
    let val = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        None
    } else {
        Some(
            parse_freq_hz(trimmed)
                .ok_or_else(|| "Enter a frequency in Hz (e.g. 50, 12k) or leave blank for Auto.".to_string())?,
        )
    };
    let cur = settings.rating_limits();
    let cand = if is_min {
        RatingFreqLimits { min_hz: val, max_hz: cur.max_hz }
    } else {
        RatingFreqLimits { min_hz: cur.min_hz, max_hz: val }
    };
    let valid = cand.validate()?;
    let changed = valid != cur;
    settings.rating_min_hz = valid.min_hz;
    settings.rating_max_hz = valid.max_hz;
    Ok(changed)
}

/// Reset both measurement sweep limits and rating limits back to defaults.
pub(crate) fn reset_all(settings: &mut Settings) -> (bool, bool) {
    let sweep_changed = !settings.sweep_limits().is_default();
    let rating_changed = !settings.rating_limits().is_auto();
    settings.sweep_min_hz = DEFAULT_SWEEP_MIN_HZ;
    settings.sweep_max_hz = DEFAULT_SWEEP_MAX_HZ;
    settings.rating_min_hz = None;
    settings.rating_max_hz = None;
    (sweep_changed, rating_changed)
}

/// Reset only the rating frequency limits back to Auto (leaving measurement sweep range intact).
pub(crate) fn reset_rating_only(settings: &mut Settings) -> bool {
    let changed = !settings.rating_limits().is_auto();
    settings.rating_min_hz = None;
    settings.rating_max_hz = None;
    changed
}

fn show_rating_error_toast(ui: &AppWindow, msg: String) {
    if ui.get_app_mode() == 0 {
        crate::planner_view::show_warning_toast(msg);
        return;
    }
    let text: SharedString = msg.into();
    ui.set_toast_text(text.clone());
    ui.set_toast_action_label("".into());
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_secs(5), move || {
        if let Some(ui) = weak.upgrade() {
            if ui.get_toast_text() == text {
                ui.set_toast_text("".into());
            }
        }
    });
}

pub(super) fn connect(ui: &AppWindow, shared: &Shared) {
    let m = ui.global::<MeasureUi>();

    for (is_min, is_rating) in [(true, false), (false, false), (true, true), (false, true)] {
        let weak: Weak<AppWindow> = ui.as_weak();
        let sh = shared.clone();
        let handler = move |text: SharedString| {
            let Some(ui) = weak.upgrade() else { return };
            let (rescore, next_rating, err_toast) = {
                let mut st = sh.lock().unwrap();
                let res = if is_rating {
                    apply_rating_edit(&mut st.settings, is_min, &text)
                } else {
                    apply_sweep_edit(&mut st.settings, is_min, &text)
                };
                match res {
                    Ok(changed) => {
                        let rating = st.settings.rating_limits();
                        sync_ui(&ui, &st);
                        if changed {
                            st.settings.save();
                            push_setup_warnings(&ui, &st);
                            push_speakers(&ui, &st);
                            if is_rating {
                                let label = rating.summary().unwrap_or_else(|| "Auto".to_string());
                                set_status(&ui, INFO, format!("Rating range set to {label}."));
                            } else {
                                let sw = st.settings.sweep_limits();
                                set_status(
                                    &ui,
                                    INFO,
                                    format!(
                                        "Measurement sweep set to {}–{} (applies to new measurements).",
                                        format_freq_hz(sw.min_hz),
                                        format_freq_hz(sw.max_hz)
                                    ),
                                );
                            }
                        }
                        (is_rating && changed, (is_rating && changed).then_some(rating), None)
                    }
                    Err(msg) => {
                        sync_ui(&ui, &st);
                        set_status(&ui, ERROR, msg.clone());
                        let toast = (is_rating && ui.get_app_mode() != 1).then_some(msg);
                        (false, None, toast)
                    }
                }
            };
            if let Some(msg) = err_toast {
                show_rating_error_toast(&ui, msg);
            }
            if let Some(rating) = next_rating {
                crate::planner_view::set_rating_limits(&ui, rating);
            }
            if rescore {
                options_changed(&ui, &sh);
            }
        };
        match (is_rating, is_min) {
            (false, true) => m.on_sweep_min_accepted(handler),
            (false, false) => m.on_sweep_max_accepted(handler),
            (true, true) => m.on_rating_min_accepted(handler),
            (true, false) => m.on_rating_max_accepted(handler),
        }
    }

    let weak = ui.as_weak();
    let sh = shared.clone();
    m.on_reset_freq_limits(move || {
        let Some(ui) = weak.upgrade() else { return };
        let rescore = {
            let mut st = sh.lock().unwrap();
            let (sw_changed, rt_changed) = reset_all(&mut st.settings);
            if sw_changed || rt_changed {
                st.settings.save();
                sync_ui(&ui, &st);
                push_setup_warnings(&ui, &st);
                push_speakers(&ui, &st);
                set_status(&ui, INFO, "Frequency limits reset to defaults (Sweep 10 Hz–20 kHz, Rating Auto).");
            }
            rt_changed
        };
        if rescore {
            crate::planner_view::set_rating_limits(&ui, RatingFreqLimits::default());
            options_changed(&ui, &sh);
        }
    });

    let weak = ui.as_weak();
    let sh = shared.clone();
    m.on_reset_rating_limits(move || {
        let Some(ui) = weak.upgrade() else { return };
        let rescore = {
            let mut st = sh.lock().unwrap();
            let changed = reset_rating_only(&mut st.settings);
            if changed {
                st.settings.save();
                sync_ui(&ui, &st);
                push_setup_warnings(&ui, &st);
                push_speakers(&ui, &st);
                set_status(&ui, INFO, "Rating range reset to Auto.");
            }
            changed
        };
        if rescore {
            crate::planner_view::set_rating_limits(&ui, RatingFreqLimits::default());
            options_changed(&ui, &sh);
        }
    });
}
