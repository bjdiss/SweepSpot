//! Formatting and Slint plot-push helpers for the Bass Graphs tab.

use super::eval::EvalOutput;
use crate::app::model;
use crate::plot::{channel_color, PlotData};
use crate::{BassComponentItem, BassStudio};
use sph_core::bass_breakdown::{BassBreakdown, BassComponent, ComponentOverride, ImpactVerdict};
use sph_core::sub_config::SubHardwareReadout;

pub(super) fn format_base_info(c: &BassComponent) -> String {
    let mut parts = Vec::new();
    if c.base_delay_ms.abs() >= 0.05 {
        parts.push(format!("Delay {:+.2} ms", c.base_delay_ms));
    }
    if c.base_invert {
        parts.push("180°".to_string());
    }
    if c.base_gain_db.abs() >= 0.05 {
        parts.push(format!("{:+.1} dB", c.base_gain_db));
    }
    parts.join(" · ")
}

pub(super) fn format_tweak_summary(ov: &ComponentOverride) -> String {
    let mut parts = Vec::new();
    if ov.gain_db.abs() >= 0.05 {
        parts.push(format!("{:+.1} dB", ov.gain_db));
    }
    if ov.delay_ms.abs() >= 0.01 {
        parts.push(format!("{:+.2} ms", ov.delay_ms));
    }
    if ov.invert {
        parts.push("Ø".to_string());
    }
    parts.join(" · ")
}

pub(super) fn build_component_item(
    index: usize,
    c: &BassComponent,
    bd: &BassBreakdown,
    focused: bool,
) -> BassComponentItem {
    let (verdict_text, verdict_kind) = match c.verdict {
        ImpactVerdict::Helps => {
            let txt = match c.roughness_delta_db {
                Some(d) => format!("Smooths {:.1} dB", d.abs()),
                None => "Helps".to_string(),
            };
            (txt, 1)
        }
        ImpactVerdict::Hurts => {
            let txt = match (c.roughness_delta_db, c.worst_cancel) {
                (Some(d), _) if d >= 0.25 => format!("Hurts (+{:.1} dB)", d),
                (_, Some((f, _))) => format!("Cancels @ {f:.0} Hz"),
                _ => "Hurts".to_string(),
            };
            (txt, 2)
        }
        ImpactVerdict::Neutral => ("Neutral".to_string(), 0),
        ImpactVerdict::Solo => ("Solo".to_string(), 0),
        ImpactVerdict::Muted => ("Muted".to_string(), 3),
    };

    let detail_text = match c.verdict {
        ImpactVerdict::Solo => "Only active component".to_string(),
        ImpactVerdict::Muted => match c.roughness_delta_db {
            Some(d) if d <= -0.15 => format!("Enabling smooths by {:.1} dB", -d),
            Some(d) if d >= 0.15 => format!("Enabling adds +{:.1} dB roughness", d),
            Some(_) => "Enabling has neutral smoothness".to_string(),
            None => "Muted".to_string(),
        },
        _ => {
            let mut parts = Vec::new();
            if let Some((f, d)) = c.worst_cancel {
                parts.push(format!("{:.1} dB @ {:.0} Hz", d, f));
            }
            if let Some((f, d)) = c.best_boost {
                if d >= 20.0 {
                    parts.push(format!("Carries deep bass solo ({:.0} Hz)", f));
                } else {
                    parts.push(format!("+{:.1} dB @ {:.0} Hz", d, f));
                }
            }
            if parts.is_empty() {
                if let Some(d) = c.roughness_delta_db {
                    format!("{:+.1} dB roughness vs without", d)
                } else {
                    "Active in sum".to_string()
                }
            } else {
                parts.join(" · ")
            }
        }
    };

    let base_info = format_base_info(c);
    let tweak_summary = if c.is_sub { base_info.clone() } else { format_tweak_summary(&c.overrides) };
    let has_tweaks = !tweak_summary.is_empty();
    let soloed = c.enabled && bd.active_count == 1 && bd.components.len() > 1;

    let mut tip = format!("{}\n{}", c.label, detail_text);
    if !base_info.is_empty() {
        tip.push_str(&format!("\nActive settings: {base_info}"));
    }
    if c.is_sub && c.base_delay_ms <= -0.05 {
        tip.push_str(&format!(
            "\nAVR tip: if your receiver only accepts positive delays, add +{:.2} ms to Left & Right mains instead.",
            -c.base_delay_ms
        ));
    }
    tip.push_str("\nClick card to focus its impact and adjust delay, polarity, or level.");

    BassComponentItem {
        index: index as i32,
        label: c.label.clone().into(),
        short_label: c.short_label.clone().into(),
        color: channel_color(index),
        is_sub: c.is_sub,
        enabled: c.enabled,
        soloed,
        focused,
        verdict_text: verdict_text.into(),
        verdict_kind,
        detail_text: detail_text.into(),
        has_tweaks,
        tweak_summary: tweak_summary.into(),
        gain_db: if c.is_sub { c.base_gain_db as f32 } else { c.overrides.gain_db as f32 },
        delay_ms: if c.is_sub { c.base_delay_ms as f32 } else { c.overrides.delay_ms as f32 },
        invert: if c.is_sub { c.base_invert } else { c.overrides.invert },
        base_info: base_info.into(),
        tip: tip.into(),
    }
}

pub(super) fn build_overlay_caption(bd: &BassBreakdown, focused: Option<usize>) -> String {
    if bd.active_count == 0 {
        return "All components muted".to_string();
    }
    if let Some(fi) = focused.filter(|&i| i < bd.components.len()) {
        let c = &bd.components[fi];
        if c.enabled && bd.active_count >= 2 {
            return format!(
                "Component overlay · highlighting {} vs sum without {} ({:.0}–{:.0} Hz band)",
                c.label, c.short_label, bd.band.0, bd.band.1
            );
        }
        return format!("Component overlay · highlighting {} ({:.0}–{:.0} Hz band)", c.label, bd.band.0, bd.band.1);
    }
    let names: Vec<&str> = bd.components.iter().filter(|c| c.enabled).map(|c| c.short_label.as_str()).collect();
    format!(
        "Overlay · {} → Final sum ({:.0}–{:.0} Hz)",
        names.join(" + "),
        bd.band.0,
        bd.band.1
    )
}

pub(super) fn push_overlay_plot(studio: &BassStudio, p: PlotData, caption: &str) {
    studio.set_overlay_curves(model(p.curves));
    studio.set_overlay_grid(p.grid.into());
    studio.set_overlay_x_ticks(model(p.x_ticks));
    studio.set_overlay_y_ticks(model(p.y_ticks));
    studio.set_overlay_legend(model(p.legend));
    studio.set_overlay_log_f_min(p.log_f_min);
    studio.set_overlay_log_f_max(p.log_f_max);
    studio.set_overlay_y_top(p.y_top);
    studio.set_overlay_y_bottom(p.y_bottom);
    studio.set_overlay_y_unit(p.y_unit.into());
    studio.set_overlay_caption(caption.into());
}

pub(super) fn push_impact_plot(studio: &BassStudio, p: PlotData, caption: &str) {
    studio.set_impact_curves(model(p.curves));
    studio.set_impact_grid(p.grid.into());
    studio.set_impact_x_ticks(model(p.x_ticks));
    studio.set_impact_y_ticks(model(p.y_ticks));
    studio.set_impact_legend(model(p.legend));
    studio.set_impact_log_f_min(p.log_f_min);
    studio.set_impact_log_f_max(p.log_f_max);
    studio.set_impact_y_top(p.y_top);
    studio.set_impact_y_bottom(p.y_bottom);
    studio.set_impact_y_unit(p.y_unit.into());
    studio.set_impact_caption(caption.into());
}

pub(super) fn push_phase_plot(studio: &BassStudio, p: PlotData, caption: &str) {
    studio.set_phase_curves(model(p.curves));
    studio.set_phase_grid(p.grid.into());
    studio.set_phase_x_ticks(model(p.x_ticks));
    studio.set_phase_y_ticks(model(p.y_ticks));
    studio.set_phase_legend(model(p.legend));
    studio.set_phase_log_f_min(p.log_f_min);
    studio.set_phase_log_f_max(p.log_f_max);
    studio.set_phase_y_top(p.y_top);
    studio.set_phase_y_bottom(p.y_bottom);
    studio.set_phase_y_unit(p.y_unit.into());
    studio.set_phase_caption(caption.into());
}

pub(super) fn push_summary_and_focused(studio: &BassStudio, ev: &EvalOutput, source_mode: i32, focused: Option<usize>) {
    let bd = &ev.bd;
    if bd.active_count == 0 {
        studio.set_roughness_text("—".into());
        studio.set_has_roughness_delta(false);
        studio.set_roughness_delta_text("".into());
        studio.set_roughness_delta_kind(0);
        studio.set_interference_badge("".into());
        studio.set_interference_badge_kind(0);
    } else {
        studio.set_roughness_text(format!("±{:.1} dB", bd.roughness_db).into());
        let delta = bd.roughness_db - bd.baseline_roughness_db;
        if bd.has_overrides && delta.abs() >= 0.08 {
            studio.set_has_roughness_delta(true);
            studio.set_roughness_delta_text(format!("({:+.1} dB)", delta).into());
            studio.set_roughness_delta_kind(if delta < 0.0 { 1 } else { 2 });
        } else {
            studio.set_has_roughness_delta(false);
            studio.set_roughness_delta_text("".into());
            studio.set_roughness_delta_kind(0);
        }

        if bd.active_count < 2 {
            studio.set_interference_badge("Solo component".into());
            studio.set_interference_badge_kind(0);
        } else if let Some((f, d)) = bd.worst_cancellation {
            studio.set_interference_badge(format!("Cancel {:.1} dB @ {:.0} Hz", d, f).into());
            studio.set_interference_badge_kind(if d <= -4.0 { 2 } else { 0 });
        } else {
            studio.set_interference_badge(format!("In-phase {:+.1} dB", bd.mean_interference_db).into());
            studio.set_interference_badge_kind(1);
        }
    }

    let items: Vec<BassComponentItem> =
        bd.components.iter().enumerate().map(|(k, c)| build_component_item(k, c, bd, focused == Some(k))).collect();
    studio.set_components(model(items));

    if let Some(fi) = focused {
        let c = &bd.components[fi];
        let continuous_phase = source_mode == 0 && c.is_sub;
        let phase_deg = ev.component_phases_deg.get(fi).copied().unwrap_or(0.0);
        studio.set_focused_index(fi as i32);
        studio.set_focused_label(c.label.clone().into());
        studio.set_focused_color(channel_color(fi));
        studio.set_focused_enabled(c.enabled);
        studio.set_focused_is_sub(c.is_sub);
        studio.set_focused_use_continuous_phase(continuous_phase);
        if c.is_sub {
            let base_d = ev.sub_base_distances.iter().find(|(id, _)| *id == c.id).map(|(_, d)| *d);
            let eff_fc = bd.crossover_hz.unwrap_or(ev.xover.effective_hz as f64);
            let hw_text = if continuous_phase && !ev.sub_use_delay {
                format!("Phase {phase_deg:.0}° · Delay disabled")
            } else {
                SubHardwareReadout::compute(c.base_delay_ms, eff_fc, ev.speed_of_sound, base_d).format_compact()
            };
            studio.set_focused_gain_db(c.base_gain_db as f32);
            studio.set_focused_delay_ms(c.base_delay_ms as f32);
            studio.set_focused_invert(c.base_invert);
            studio.set_focused_phase_deg(phase_deg as f32);
            studio.set_focused_base_info(format_base_info(c).into());
            studio.set_focused_hw_readout(hw_text.into());
        } else {
            studio.set_focused_gain_db(c.overrides.gain_db as f32);
            studio.set_focused_delay_ms(c.overrides.delay_ms as f32);
            studio.set_focused_invert(c.overrides.invert);
            studio.set_focused_phase_deg(if c.overrides.invert { 180.0 } else { 0.0 });
            studio.set_focused_base_info(format_base_info(c).into());
            studio.set_focused_hw_readout("".into());
        }
    } else {
        studio.set_focused_index(-1);
        studio.set_focused_label("".into());
        studio.set_focused_is_sub(false);
        studio.set_focused_use_continuous_phase(false);
        studio.set_focused_phase_deg(0.0);
        studio.set_focused_base_info("".into());
        studio.set_focused_hw_readout("".into());
    }
}
