//! UX interaction helpers for the Room planner: metric/imperial numeric field stepping,
//! clamped float parsing for inline alignment inputs, CVD-safe palette toggle, and mode bridge.

use super::*;
use std::sync::atomic::Ordering;

/// Step a numeric or length field value by `steps` increments (`coarse` = 10x / 3 in).
/// Returns an empty string when `text` cannot be parsed so callers preserve user input.
pub(super) fn step_field_value(text: &str, unit: &str, steps: i32, coarse: bool) -> String {
    if steps == 0 {
        return text.to_string();
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let s = steps as f64;
    match unit {
        "°" => {
            let clean = trimmed.trim_end_matches('°').trim();
            let Some(v) = units::eval_number(clean) else { return String::new() };
            let next = (v + s * if coarse { 5.0 } else { 1.0 }).round();
            format!("{next:.0}")
        }
        "%" => {
            let clean = trimmed.trim_end_matches('%').trim();
            let Some(v) = units::eval_number(clean) else { return String::new() };
            let next = (v + s * if coarse { 5.0 } else { 1.0 }).clamp(0.0, 100.0).round();
            format!("{next:.0}")
        }
        "Hz" => {
            let clean = trimmed.trim_end_matches("Hz").trim_end_matches("hz").trim();
            let Some(v) = units::eval_number(clean) else { return String::new() };
            let next = (v + s * if coarse { 10.0 } else { 1.0 }).clamp(10.0, 20000.0).round();
            format!("{next:.0}")
        }
        _ => {
            let Some(cur_m) = units::parse_field_range(trimmed, 0.0, -50.0, 50.0) else {
                return String::new();
            };
            let delta_m = if units::imperial() {
                s * if coarse { 3.0 } else { 0.5 } * 0.0254
            } else {
                s * if coarse { 0.10 } else { 0.01 }
            };
            units::field(cur_m + delta_m)
        }
    }
}

/// Parse a signed float (stripping optional ms/dB/° suffixes), clamp to `[min, max]`, and quantize.
pub(super) fn parse_float_clamped_value(text: &str, fallback: f32, min: f32, max: f32, step: f32) -> f32 {
    let cleaned =
        text.trim().trim_end_matches("ms").trim_end_matches("dB").trim_end_matches("db").trim_end_matches('°').trim();
    let Some(v) = units::eval_number(cleaned) else { return fallback };
    let clamped = (v as f32).clamp(min, max);
    if step > 0.0 {
        ((clamped / step).round() * step).clamp(min, max)
    } else {
        clamped
    }
}

pub(super) fn connect_ux_callbacks(ui: &AppWindow, ctrl: &Rc<RefCell<Controller>>) {
    let p = ui.global::<Planner>();
    {
        let weak = Rc::downgrade(ctrl);
        p.on_wall_middle(move |x, y| {
            let Some(ctrl) = weak.upgrade() else { return crate::WallMiddle { x, y } };
            let room = ctrl.borrow().layout.room;
            let (x, y) = guides::wall_middle(room, f64::from(x), f64::from(y));
            crate::WallMiddle { x: x as f32, y: y as f32 }
        });
    }
    p.on_step_field(|text, unit, steps, coarse| step_field_value(text.as_str(), unit.as_str(), steps, coarse).into());
    p.on_parse_float_clamped(|text, fallback, min, max, step| {
        parse_float_clamped_value(text.as_str(), fallback, min, max, step)
    });
    {
        let weak = Rc::downgrade(ctrl);
        p.on_toast_action_clicked(move || {
            let Some(ctrl) = weak.upgrade() else { return };
            let action = ctrl.borrow().toast_action;
            match action {
                Some(item_ops::ToastAction::Undo) => {
                    item_ops::dismiss_toast(&ctrl);
                    apply_history_step(&ctrl, true);
                }
                Some(item_ops::ToastAction::AutoPlaceCompare) | None => {
                    snapshots::activate_auto_place_compare(&ctrl);
                }
            }
        });
    }
    {
        let weak = ui.as_weak();
        p.on_open_measure(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_app_mode(1);
                ui.invoke_app_mode_changed(1);
            }
        });
    }
    {
        let weak = ui.as_weak();
        p.on_open_tune(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_app_mode(2);
                ui.invoke_app_mode_changed(2);
            }
        });
    }
    {
        let weak = Rc::downgrade(ctrl);
        p.on_cvd_palette_toggled(move |on| {
            let Some(ctrl) = weak.upgrade() else { return };
            render::CVD_PALETTE.store(on, Ordering::Relaxed);
            let (ui, legend_patch, has_map) = {
                let mut c = ctrl.borrow_mut();
                let dark = c.ui.upgrade().is_some_and(|u| u.get_is_dark());
                let cached = c.cached_heatmap.as_ref().map(|h| render_heatmap(h, dark));
                let ramp = cached.as_ref().map(|r| r.ramp).or(c.cached_ramp);
                let mut patch = UiPatch::empty();
                patch.legend = Some(prepare_legend_patch(&c, ramp));
                if let Some(r) = cached {
                    c.cached_ramp = Some(r.ramp);
                    patch.heatmap_image = Some(Image::from_rgba8(r.buffer));
                }
                (c.ui.upgrade(), patch, c.map_mode != MAP_OFF)
            };
            if let Some(ui) = ui {
                ui.global::<Planner>().set_cvd_palette(on);
                legend_patch.apply(&ui);
                if ui.global::<crate::RoomView>().get_mode() != 0 {
                    ui.window().request_redraw();
                }
            }
            if has_map {
                request_heatmap(&ctrl, false, true);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_field_handles_degrees_percent_hz_and_metric() {
        assert_eq!(step_field_value("15", "°", 1, false), "16");
        assert_eq!(step_field_value("15", "°", -1, true), "10");
        assert_eq!(step_field_value("98", "%", 1, true), "100");
        assert_eq!(step_field_value("80", "Hz", 1, true), "90");
        assert_eq!(step_field_value("not-a-number", "°", 1, false), "");
    }

    #[test]
    fn parse_float_clamped_strips_units_and_quantizes() {
        assert!((parse_float_clamped_value("+2.3 ms", 0.0, -15.0, 15.0, 0.25) - 2.25).abs() < 1e-5);
        assert!((parse_float_clamped_value("-18 dB", 0.0, -12.0, 12.0, 0.5) - (-12.0)).abs() < 1e-5);
        assert!((parse_float_clamped_value("bad", 1.5, -12.0, 12.0, 0.5) - 1.5).abs() < 1e-5);
    }
}
