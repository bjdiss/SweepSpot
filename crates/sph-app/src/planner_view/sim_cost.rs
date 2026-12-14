//! Estimates live simulation workload (3D ray-tracing + modal bass/subwoofer optimization)
//! from the current Room planner layout for the UI simulation cost indicator.

use crate::Planner;
use sph_core::planner::{Layout, ObjectKind};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SimCost {
    /// 0 = Light, 1 = Moderate, 2 = Heavy, 3 = Very heavy.
    pub level: i32,
    /// Normalized workload 0.0..=1.0 for meter rendering.
    pub load_01: f32,
    /// Short badge label ("Light", "Moderate", "Heavy", "Very heavy").
    pub label: String,
    /// Detailed breakdown shown on hover.
    pub detail: String,
}

pub(super) fn apply_sim_cost(p: &Planner, cost: SimCost) {
    p.set_sim_cost_level(cost.level);
    p.set_sim_cost_load(cost.load_01);
    p.set_sim_cost_label(cost.label.into());
    p.set_sim_cost_detail(cost.detail.into());
}

pub(super) fn estimate_sim_cost(layout: &Layout) -> SimCost {
    let n_mains = layout.speakers.iter().filter(|s| !s.role.is_sub()).count();
    let n_active_subs = layout.speakers.iter().filter(|s| s.is_active_sub()).count();
    let n_disabled_subs = layout.speakers.iter().filter(|s| s.role.is_sub() && s.disabled).count();

    let mut n_box_objects = 0usize;
    let mut n_flat_objects = 0usize;
    let mut n_disabled_objects = 0usize;
    for o in &layout.objects {
        if o.disabled {
            n_disabled_objects += 1;
        } else if matches!(o.kind, ObjectKind::Rug | ObjectKind::Door | ObjectKind::Window) {
            n_flat_objects += 1;
        } else {
            n_box_objects += 1;
        }
    }
    let n_panels = layout.panels.len();
    let n_seats: usize = match layout.area {
        0 => 1,
        1 => 3,
        _ => 5,
    };

    // Room geometry complexity (extra wall segments or sloped ceiling planes).
    let shape_extra = if layout.room.is_rectangular() { 0.0 } else { 0.35 };
    let ceiling_extra = if layout.room.is_flat() { 0.0 } else { 0.30 };
    let geo_mult = 1.0 + shape_extra + ceiling_extra;

    // 3D ray-tracing cost: scales linearly with main speakers and scene faces.
    let surface_factor = 1.0 + n_box_objects as f64 * 0.42 + n_flat_objects as f64 * 0.12 + n_panels as f64 * 0.08;
    let ray_units = (n_mains as f64) * surface_factor * geo_mult * 1.4;

    // Modal bass + subwoofer alignment cost.
    let seat_factor = match n_seats {
        1 => 0.7,
        3 => 1.0,
        _ => 1.45,
    };
    let sub_auto_mult = if n_active_subs == 0 {
        0.0
    } else {
        let base = if layout.auto_align_subs {
            if n_active_subs >= 2 {
                3.2
            } else {
                1.4
            }
        } else {
            0.4
        };
        let xo = if layout.auto_crossover && n_mains > 0 { 2.8 } else { 1.0 };
        base * xo * (n_active_subs as f64).powf(0.75)
    };
    let bass_units = if n_mains + n_active_subs == 0 { 0.0 } else { (1.0 + sub_auto_mult) * seat_factor };

    let total_units = ray_units + bass_units;
    // Calibrated so:
    // - Stereo, empty room, 3 seats ≈ 3.8 -> Light
    // - Stereo + sub + 3 objects ≈ 9.5 -> Moderate
    // - 5.1 + 6 objects + auto-crossover ≈ 18+ -> Heavy
    // - 5.1 + 2 subs + 10 objects + L-shape + 5 seats ≈ 28+ -> Very heavy
    let load_01 = (total_units / 26.0).clamp(0.06, 1.0) as f32;
    let (level, label) = if total_units < 6.5 {
        (0, "Light")
    } else if total_units < 13.5 {
        (1, "Moderate")
    } else if total_units < 22.0 {
        (2, "Heavy")
    } else {
        (3, "Very heavy")
    };

    let active_objects = n_box_objects + n_flat_objects;
    let mut parts = vec![format!("{n_mains} main{}", plural(n_mains))];
    if n_active_subs > 0 || n_disabled_subs > 0 {
        if n_disabled_subs > 0 {
            parts.push(format!("{n_active_subs} active sub{} ({n_disabled_subs} off)", plural(n_active_subs)));
        } else {
            parts.push(format!("{n_active_subs} sub{}", plural(n_active_subs)));
        }
    }
    if active_objects > 0 || n_disabled_objects > 0 {
        if n_disabled_objects > 0 {
            parts.push(format!("{active_objects} item{} ({n_disabled_objects} off)", plural(active_objects)));
        } else {
            parts.push(format!("{active_objects} item{}", plural(active_objects)));
        }
    }
    if n_panels > 0 {
        parts.push(format!("{n_panels} panel{}", plural(n_panels)));
    }
    parts.push(format!("{n_seats} seat{}", plural(n_seats)));

    let mut notes = Vec::new();
    if n_active_subs > 0 && layout.auto_align_subs {
        notes.push(if layout.auto_crossover { "Auto-align + Auto-crossover active" } else { "Auto-align subs active" });
    }
    if !layout.room.is_rectangular() || !layout.room.is_flat() {
        notes.push("Complex room geometry (non-box walls/ceiling)");
    }

    let detail = if notes.is_empty() {
        format!(
            "Simulation load: {label}\n{}\n\n3D ray-tracing scales with speakers and furniture; bass optimization scales with active subs and seats. Temporarily disable items or subs to speed up live updates.",
            parts.join(" · ")
        )
    } else {
        format!(
            "Simulation load: {label}\n{}\n{}\n\n3D ray-tracing scales with speakers and furniture; bass optimization scales with active subs and seats. Temporarily disable items or subs to speed up live updates.",
            parts.join(" · "),
            notes.join(" · ")
        )
    };

    SimCost { level, load_01, label: label.to_string(), detail }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sph_core::planner::LayoutPreset;
    use sph_core::room::RoomDims;

    #[test]
    fn sim_cost_scales_with_speakers_objects_and_disabled_state() {
        let mut lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Stereo);
        let light = estimate_sim_cost(&lay);
        assert_eq!(light.level, 0);

        let mut heavy_lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::Surround51);
        heavy_lay.auto_crossover = true;
        for kind in [ObjectKind::Sofa, ObjectKind::Desk, ObjectKind::Cabinet, ObjectKind::Bed, ObjectKind::Soffit] {
            let obj = heavy_lay.new_object(kind);
            heavy_lay.objects.push(obj);
        }
        let heavy = estimate_sim_cost(&heavy_lay);
        assert!(heavy.level >= 2, "expected heavy load, got {heavy:?}");
        assert!(heavy.load_01 > light.load_01);

        // Disabling objects reduces load.
        for o in &mut heavy_lay.objects {
            o.disabled = true;
        }
        let after_disable = estimate_sim_cost(&heavy_lay);
        assert!(after_disable.load_01 < heavy.load_01);

        // Disabling a sub reduces load.
        lay = Layout::preset(RoomDims::new(4.5, 6.0, 2.6), LayoutPreset::StereoSub);
        let with_sub = estimate_sim_cost(&lay);
        for s in &mut lay.speakers {
            if s.role.is_sub() {
                s.disabled = true;
            }
        }
        let without_sub = estimate_sim_cost(&lay);
        assert!(without_sub.load_01 < with_sub.load_01);
    }
}
