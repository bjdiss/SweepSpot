//! Translates `EqInput` + `EqResult` into Slint `EqStudio` properties, filter cards, and plots.

use std::collections::HashSet;

use slint::{ComponentHandle, SharedString};

use sph_core::eq::{EqFilter, EqInput, EqResult, FilterKind};

use crate::app::model;
use crate::plot::{
    build_eq_decay_plot, build_eq_gd_plot, build_eq_main_plot, build_eq_seats_plot, EqMainPlotOpts, PlotData,
};
use crate::{AppWindow, EqChannelSummary, EqFilterRow, EqStudio, PlotMarker};

/// Display & visibility options for pushing an EQ result into the workspace.
#[derive(Clone, Copy, Debug)]
pub struct PushDisplayOpts {
    pub range_index: i32,
    pub bottom_tab: i32,
    pub show_before: bool,
    pub show_target: bool,
    pub show_filter_curve: bool,
    pub bypass: bool,
    pub dark: bool,
}

/// One display-ordered filter entry pairing the filter with its channel scope and 1-based band index.
struct OrderedFilter<'a> {
    band_num: i32,
    ch_idx: i32,
    scope: &'a str,
    flt: &'a EqFilter,
}

pub fn push_mode_description(studio: &EqStudio<'_>, mode_idx: i32) {
    let (text, hw) = match mode_idx {
        0 => (
            "Smooths room-mode peaks safely without over-boosting cancellation dips.",
            "Best for: AVR · WiiM · Roon · miniDSP · EqualizerAPO",
        ),
        1 => (
            "Optimizes delay, level, phase & EQ across all subs for even bass at every seat.",
            "Best for: miniDSP 2×4 HD · multi-sub DSP · MSO",
        ),
        2 => (
            "Uses cooperating speakers to actively cancel bass resonances and shorten ringing.",
            "Requires FIR convolver (CamillaDSP · multi-ch WAV)",
        ),
        _ => (
            "Balances tonal response and tightens timing across the main listening area.",
            "Requires FIR convolver (CamillaDSP · EqualizerAPO · WAV)",
        ),
    };
    studio.set_mode_description(SharedString::from(text));
    studio.set_mode_hardware_hint(SharedString::from(hw));
}

pub fn push_empty(ui: &AppWindow) {
    let studio = ui.global::<EqStudio>();
    studio.set_has_data(false);
    studio.set_filters(model(Vec::new()));
    studio.set_channels(model(Vec::new()));
    studio.set_notes(model(Vec::new()));
    studio.set_main_markers(model(Vec::new()));
    studio.set_enabled_filter_count(0);
    studio.set_applied_filter_count(0);
    studio.set_preamp_label(SharedString::from("0.0 dB"));
}

pub fn push_result(ui: &AppWindow, input: &EqInput, res: &EqResult, opts: PushDisplayOpts, applied_ids: &HashSet<u32>) {
    let studio = ui.global::<EqStudio>();
    studio.set_has_data(true);
    studio.set_schroeder_label(SharedString::from(format!("{:.0} Hz", res.metrics.schroeder_hz)));
    studio.set_has_fir(res.mimo_fir.is_some());
    studio.set_has_multi_seat(input.seat_labels.len() >= 2);

    push_kpis(&studio, res, opts.bypass);

    let notes: Vec<SharedString> = res.metrics.notes.iter().map(|s| SharedString::from(s.as_str())).collect();
    studio.set_notes(model(notes));

    let ordered = collect_ordered_filters(res);
    push_filters(&studio, &ordered, res.metrics.preamp_db, applied_ids);
    push_channels(&studio, input, res);
    push_plots(&studio, input, res, &ordered, opts, applied_ids);
}

fn push_kpis(studio: &EqStudio<'_>, res: &EqResult, bypass: bool) {
    let m = &res.metrics;
    let d_smooth = m.roughness_after_db - m.roughness_before_db;
    studio.set_kpi_smooth_val(SharedString::from(format!(
        "±{:.1} → ±{:.1} dB",
        m.roughness_before_db,
        if bypass { m.roughness_before_db } else { m.roughness_after_db }
    )));
    studio.set_kpi_smooth_delta(SharedString::from(if bypass {
        "Bypassed".to_string()
    } else {
        format!("{d_smooth:+.1} dB")
    }));
    studio.set_kpi_smooth_kind(if bypass {
        2
    } else if d_smooth <= -0.3 {
        1
    } else if d_smooth > 0.3 {
        3
    } else {
        0
    });

    match (m.msv_before_db, m.msv_after_db) {
        (Some(b), Some(a)) => {
            let d = a - b;
            studio.set_kpi_msv_val(SharedString::from(format!("±{b:.1} → ±{:.1} dB", if bypass { b } else { a })));
            studio.set_kpi_msv_delta(SharedString::from(if bypass {
                "Bypassed".into()
            } else {
                format!("{d:+.1} dB")
            }));
            studio.set_kpi_msv_kind(if bypass {
                2
            } else if d <= -0.2 {
                1
            } else if d > 0.3 {
                3
            } else {
                0
            });
        }
        _ => {
            studio.set_kpi_msv_val(SharedString::from("Single seat"));
            studio.set_kpi_msv_delta(SharedString::from("N/A"));
            studio.set_kpi_msv_kind(0);
        }
    }

    let worst_in_band = |decays: &[sph_core::groupdelay::Ringing]| {
        decays
            .iter()
            .copied()
            .filter(|d| d.freq_hz >= 20.0 && d.freq_hz <= m.schroeder_hz && d.decay_ms > 0.0)
            .max_by(|a, b| {
                sph_core::score::fazenda_decay_ratio(a.freq_hz, a.decay_ms)
                    .total_cmp(&sph_core::score::fazenda_decay_ratio(b.freq_hz, b.decay_ms))
            })
    };
    let ring_before = worst_in_band(&res.before_decay).or(m.worst_ring_before);
    let ring_after = worst_in_band(&res.after_decay).or(m.worst_ring_after);
    let fb = ring_before.map_or(m.fazenda_ratio_before, |r| sph_core::score::fazenda_decay_ratio(r.freq_hz, r.decay_ms));
    let fa = if bypass {
        fb
    } else {
        ring_after.map_or(m.fazenda_ratio_after, |r| sph_core::score::fazenda_decay_ratio(r.freq_hz, r.decay_ms))
    };
    let ms_str = ring_after.map_or_else(String::new, |r| format!(" ({:.0} ms)", r.decay_ms));
    if bypass {
        studio.set_kpi_decay_val(SharedString::from(format!("{fb:.1}× aud. limit{ms_str}")));
        studio.set_kpi_decay_delta(SharedString::from("Bypassed"));
        studio.set_kpi_decay_kind(2);
    } else if fa <= 1.05 {
        studio.set_kpi_decay_val(SharedString::from(format!("{fb:.1}× → {fa:.1}×{ms_str}")));
        studio.set_kpi_decay_delta(SharedString::from("Below audible"));
        studio.set_kpi_decay_kind(1);
    } else if fa < fb - 0.15 {
        studio.set_kpi_decay_val(SharedString::from(format!("{fb:.1}× → {fa:.1}×{ms_str}")));
        studio.set_kpi_decay_delta(SharedString::from(format!("{:+.1}×", fa - fb)));
        studio.set_kpi_decay_kind(1);
    } else {
        let out_of_band = ring_after.is_some_and(|r| r.freq_hz > m.schroeder_hz);
        studio.set_kpi_decay_val(SharedString::from(format!("{fa:.1}× aud. limit{ms_str}")));
        studio.set_kpi_decay_delta(SharedString::from(ring_after.map_or_else(String::new, |r| {
            if out_of_band {
                format!("{:.0} Hz · above {:.0} Hz", r.freq_hz, m.schroeder_hz)
            } else {
                format!("{:.0} Hz · room-limited", r.freq_hz)
            }
        })));
        studio.set_kpi_decay_kind(if out_of_band { 0 } else { 2 });
    }

    studio.set_kpi_headroom_val(SharedString::from(format!("Preamp {:.1} dB", m.preamp_db)));
    let engine_sub = if m.fir_taps > 0 && m.active_filter_count > 0 {
        format!("{} IIR + {}t FIR", m.active_filter_count, m.fir_taps)
    } else if m.fir_taps > 0 {
        format!("{}t MIMO FIR", m.fir_taps)
    } else {
        format!("{} IIR bands", m.active_filter_count)
    };
    studio.set_kpi_headroom_sub(SharedString::from(engine_sub));
}

fn collect_ordered_filters(res: &EqResult) -> Vec<OrderedFilter<'_>> {
    let mut shared: Vec<&EqFilter> = res.shared_filters.iter().collect();
    shared.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz).then_with(|| a.id.cmp(&b.id)));

    let mut out: Vec<OrderedFilter<'_>> = Vec::new();
    let mut band_num = 1_i32;
    for flt in shared {
        out.push(OrderedFilter { band_num, ch_idx: -1, scope: "Shared", flt });
        band_num += 1;
    }
    for (ci, ch) in res.channels.iter().enumerate() {
        let mut ch_flts: Vec<&EqFilter> = ch.filters.iter().collect();
        ch_flts.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz).then_with(|| a.id.cmp(&b.id)));
        for flt in ch_flts {
            out.push(OrderedFilter { band_num, ch_idx: ci as i32, scope: &ch.label, flt });
            band_num += 1;
        }
    }
    out
}

fn push_filters(studio: &EqStudio<'_>, ordered: &[OrderedFilter<'_>], preamp_db: f64, applied_ids: &HashSet<u32>) {
    let mut rows: Vec<EqFilterRow> = Vec::with_capacity(ordered.len());
    let mut enabled_count = 0_i32;
    let mut applied_count = 0_i32;

    for entry in ordered {
        let applied = applied_ids.contains(&entry.flt.id);
        if entry.flt.enabled {
            enabled_count += 1;
        }
        if applied {
            applied_count += 1;
        }
        rows.push(filter_row(entry.flt, entry.band_num, entry.ch_idx, entry.scope, applied));
    }

    studio.set_filters(model(rows));
    studio.set_enabled_filter_count(enabled_count);
    studio.set_applied_filter_count(applied_count);
    let preamp_text = if preamp_db.abs() < 0.05 {
        "Preamp 0.0 dB (no trim)".to_string()
    } else {
        format!("Preamp {preamp_db:+.1} dB")
    };
    studio.set_preamp_label(SharedString::from(preamp_text));
}

fn push_channels(studio: &EqStudio<'_>, input: &EqInput, res: &EqResult) {
    let m = &res.metrics;
    let ch_rows: Vec<EqChannelSummary> = res
        .channels
        .iter()
        .map(|ch| {
            let sup = m.support_contributions.iter().find(|s| s.channel == ch.channel);
            let ch_in = input.channels.iter().find(|c| c.channel == ch.channel);
            let active = sup.map_or(!res.config.art_excluded_channels.contains(&ch.channel), |s| s.active);
            let band_lo = sup.map_or(ch_in.map_or(40.0, |c| c.f_low_hz), |s| s.band_lo_hz);
            let band_hi = sup.map_or(res.config.art_ceiling_hz, |s| s.band_hi_hz);
            EqChannelSummary {
                channel: ch.channel as i32,
                label: SharedString::from(ch.label.as_str()),
                is_sub: ch.is_sub,
                delay_text: SharedString::from(format!("{:+.2} ms", ch.delay_ms)),
                gain_text: SharedString::from(format!("{:+.1} dB", ch.gain_db)),
                invert: ch.is_effectively_inverted(),
                filter_count: ch.filters.iter().filter(|f| f.enabled).count() as i32,
                art_active: active,
                art_band: SharedString::from(format!("{band_lo:.0}–{band_hi:.0} Hz")),
                art_peak_db: SharedString::from(
                    sup.map_or_else(|| "—".into(), |s| format!("{:+.1} dB", s.peak_gain_db)),
                ),
                art_share_pct: sup.map_or(0.0, |s| s.energy_pct as f32),
            }
        })
        .collect();
    studio.set_channels(model(ch_rows));
}

fn push_plots(
    studio: &EqStudio<'_>,
    input: &EqInput,
    res: &EqResult,
    ordered: &[OrderedFilter<'_>],
    opts: PushDisplayOpts,
    applied_ids: &HashSet<u32>,
) {
    let m = &res.metrics;
    let f_max_hz = match opts.range_index {
        0 => 250.0,
        1 => 500.0,
        _ => 20_000.0,
    };
    let main_plot = build_eq_main_plot(
        res,
        EqMainPlotOpts {
            f_max_hz,
            show_before: opts.show_before,
            show_target: opts.show_target,
            show_filter_curve: opts.show_filter_curve,
            bypass: opts.bypass,
            dark: opts.dark,
        },
    );

    let markers = build_peq_band_markers(
        res,
        ordered,
        main_plot.y_top as f64,
        20.0,
        f_max_hz,
        opts.show_filter_curve,
        opts.bypass,
        applied_ids,
    );
    studio.set_main_markers(model(markers));

    let main_cap = if opts.bypass {
        format!(
            "{} · {} (Bypassed) · Evenness ±{:.1} dB ({:.0}–{:.0} Hz)",
            input.source_name,
            res.config.mode.label(),
            m.roughness_before_db,
            m.eval_band_hz.0,
            m.eval_band_hz.1
        )
    } else {
        format!(
            "{} · {} · Evenness ±{:.1} → ±{:.1} dB ({:.0}–{:.0} Hz) · Preamp {:.1} dB",
            input.source_name,
            res.config.mode.label(),
            m.roughness_before_db,
            m.roughness_after_db,
            m.eval_band_hz.0,
            m.eval_band_hz.1,
            m.preamp_db
        )
    };
    apply_main_plot(studio, main_plot, main_cap);

    match opts.bottom_tab {
        0 => {
            let p = build_eq_decay_plot(res, opts.bypass, opts.dark);
            let worst_in_band = |decays: &[sph_core::groupdelay::Ringing]| {
                decays
                    .iter()
                    .copied()
                    .filter(|d| d.freq_hz >= 20.0 && d.freq_hz <= m.schroeder_hz && d.decay_ms > 0.5)
                    .max_by(|a, b| {
                        sph_core::score::fazenda_decay_ratio(a.freq_hz, a.decay_ms)
                            .total_cmp(&sph_core::score::fazenda_decay_ratio(b.freq_hz, b.decay_ms))
                    })
            };
            let rb = worst_in_band(&res.before_decay).or(m.worst_ring_before);
            let ra = worst_in_band(&res.after_decay).or(m.worst_ring_after);
            let fb = rb.map_or(m.fazenda_ratio_before, |r| sph_core::score::fazenda_decay_ratio(r.freq_hz, r.decay_ms));
            let fa = ra.map_or(m.fazenda_ratio_after, |r| sph_core::score::fazenda_decay_ratio(r.freq_hz, r.decay_ms));
            let cap = match (opts.bypass, rb, ra) {
                (true, Some(b), _) => format!(
                    "Bass ringing (T20) · Worst ≤ {:.0} Hz: {:.0} ms @ {:.0} Hz ({:.1}× · bypassed)",
                    m.schroeder_hz, b.decay_ms, b.freq_hz, fb
                ),
                (false, Some(b), Some(a)) if fa < fb - 0.15 => format!(
                    "Bass ringing (T20) · Worst ≤ {:.0} Hz: {:.0} → {:.0} ms @ {:.0} Hz ({:.1}× → {:.1}×)",
                    m.schroeder_hz, b.decay_ms, a.decay_ms, a.freq_hz, fb, fa
                ),
                (false, _, Some(a)) => format!(
                    "Bass ringing (T20) · Worst ≤ {:.0} Hz: {:.0} ms @ {:.0} Hz ({:.1}×) · green zone = safe",
                    m.schroeder_hz, a.decay_ms, a.freq_hz, fa
                ),
                _ => "Bass ringing (T20 ms) vs audibility threshold".into(),
            };
            apply_sub_plot(studio, p, cap);
        }
        1 => {
            let p = build_eq_gd_plot(res, opts.bypass, opts.dark);
            let cap =
                "Total & Excess Group Delay (ms) before vs after equalisation · Blauert & Laws audibility guide".into();
            apply_sub_plot(studio, p, cap);
        }
        2 => {
            let p = build_eq_seats_plot(res, &input.seat_labels, opts.bypass, opts.dark);
            let cap = match (opts.bypass, m.msv_before_db, m.msv_after_db) {
                (true, Some(b), _) => format!(
                    "Seat-to-seat consistency across {} seats (Bypassed) · MSV ±{b:.1} dB",
                    input.seat_labels.len()
                ),
                (false, Some(b), Some(a)) => format!(
                    "Seat-to-seat consistency across {} seats · MSV ±{b:.1} → ±{a:.1} dB",
                    input.seat_labels.len()
                ),
                _ => "Single listening position (add 3 or 5 seats in Room planner / Measure to inspect multi-seat MSV)"
                    .into(),
            };
            apply_sub_plot(studio, p, cap);
        }
        _ => {}
    }
}

/// Interpolate a response curve (`vals`) sampled on `grid_hz` at frequency `freq_hz`.
fn interp_at_freq(grid_hz: &[f64], vals: &[f64], freq_hz: f64) -> Option<f64> {
    if grid_hz.is_empty() || grid_hz.len() != vals.len() {
        return None;
    }
    let idx = grid_hz.partition_point(|&f| f < freq_hz);
    let (v0, v1, t) = if idx == 0 {
        (vals[0], vals[0], 0.0)
    } else if idx >= grid_hz.len() {
        let last = vals[vals.len() - 1];
        (last, last, 0.0)
    } else {
        let f0 = grid_hz[idx - 1];
        let f1 = grid_hz[idx];
        let t = if f1 > f0 { ((freq_hz - f0) / (f1 - f0)).clamp(0.0, 1.0) } else { 0.0 };
        (vals[idx - 1], vals[idx], t)
    };
    let v = v0 + (v1 - v0) * t;
    v.is_finite().then_some(v)
}

#[allow(clippy::too_many_arguments)]
fn build_peq_band_markers(
    res: &EqResult,
    ordered: &[OrderedFilter<'_>],
    y_top: f64,
    f_min_hz: f64,
    f_max_hz: f64,
    show_filter_curve: bool,
    bypass: bool,
    applied_ids: &HashSet<u32>,
) -> Vec<PlotMarker> {
    if bypass {
        return Vec::new();
    }
    let mid_ref = y_top - 20.0;
    let mut markers = Vec::with_capacity(ordered.len());
    for entry in ordered {
        let flt = entry.flt;
        if flt.freq_hz < f_min_hz || flt.freq_hz > f_max_hz {
            continue;
        }
        let (y_val, has_stem) = if show_filter_curve {
            let transfer = if flt.kind.uses_gain() {
                flt.gain_db
            } else {
                interp_at_freq(&res.grid_hz, &res.filter_transfer_db, flt.freq_hz).unwrap_or(0.0)
            };
            (mid_ref + transfer.clamp(-18.0, 15.0), true)
        } else {
            let y = interp_at_freq(&res.grid_hz, &res.after_system_db, flt.freq_hz).unwrap_or(mid_ref);
            (y, false)
        };

        let kind = if !flt.kind.uses_gain() {
            3
        } else if flt.gain_db < -0.05 {
            1
        } else if flt.gain_db > 0.05 {
            2
        } else {
            0
        };

        let freq_txt = fmt_freq_hz(flt.freq_hz);
        let tip = if flt.kind.uses_gain() && flt.kind.uses_q() {
            format!(
                "Band {} ({}) · {} · {:+.1} dB · Q {:.2} — click to highlight",
                entry.band_num,
                filter_kind_name(flt.kind),
                freq_txt,
                flt.gain_db,
                flt.q
            )
        } else {
            format!(
                "Band {} ({}) · {} · Q {:.2} — drag to move, scroll for Q, click to edit",
                entry.band_num,
                filter_kind_name(flt.kind),
                freq_txt,
                flt.q
            )
        };

        markers.push(PlotMarker {
            id: flt.id as i32,
            label: SharedString::from(format!("{}", entry.band_num)),
            log_f: flt.freq_hz.log10() as f32,
            y_val: y_val as f32,
            base_y: mid_ref as f32,
            has_stem,
            kind,
            enabled: flt.enabled,
            applied: applied_ids.contains(&flt.id),
            tip: SharedString::from(tip),
        });
    }
    markers
}

fn fmt_freq_hz(freq_hz: f64) -> String {
    if freq_hz >= 1000.0 {
        format!("{:.2} kHz", freq_hz / 1000.0)
    } else if freq_hz < 100.0 {
        format!("{:.1} Hz", freq_hz)
    } else {
        format!("{:.0} Hz", freq_hz)
    }
}

fn filter_kind_name(kind: FilterKind) -> &'static str {
    match kind {
        FilterKind::Peaking => "Peak",
        FilterKind::LowShelf => "Low Shelf",
        FilterKind::HighShelf => "High Shelf",
        FilterKind::LowPass => "Low Pass",
        FilterKind::HighPass => "High Pass",
        FilterKind::AllPass1 => "All-Pass 1",
        FilterKind::AllPass2 => "All-Pass 2",
        FilterKind::Notch => "Notch",
    }
}

fn filter_row(flt: &EqFilter, band_num: i32, ch_idx: i32, scope: &str, applied: bool) -> EqFilterRow {
    let gain_norm = if flt.kind.uses_gain() { (flt.gain_db / 12.0).clamp(-1.0, 1.0) as f32 } else { 0.0 };
    let q_norm = if flt.kind.uses_q() { ((flt.q.max(0.25).log2() + 2.0) / 6.0).clamp(0.08, 1.0) as f32 } else { 0.35 };
    EqFilterRow {
        id: flt.id as i32,
        band_num,
        channel_index: ch_idx,
        scope_label: SharedString::from(scope),
        kind_index: flt.kind.index(),
        kind_code: SharedString::from(flt.kind.short_code()),
        kind_name: SharedString::from(filter_kind_name(flt.kind)),
        freq_hz: flt.freq_hz as f32,
        freq_text: SharedString::from(fmt_freq_hz(flt.freq_hz)),
        gain_db: flt.gain_db as f32,
        gain_text: SharedString::from(format!("{:+.1} dB", flt.gain_db)),
        gain_norm,
        q: flt.q as f32,
        q_text: SharedString::from(format!("{:.2}", flt.q)),
        q_norm,
        enabled: flt.enabled,
        applied,
        uses_gain: flt.kind.uses_gain(),
        uses_q: flt.kind.uses_q(),
    }
}

fn apply_main_plot(studio: &EqStudio<'_>, p: PlotData, caption: String) {
    studio.set_main_curves(model(p.curves));
    studio.set_main_grid(SharedString::from(p.grid));
    studio.set_main_x_ticks(model(p.x_ticks));
    studio.set_main_y_ticks(model(p.y_ticks));
    studio.set_main_legend(model(p.legend));
    studio.set_main_log_f_min(p.log_f_min);
    studio.set_main_log_f_max(p.log_f_max);
    studio.set_main_y_top(p.y_top);
    studio.set_main_y_bottom(p.y_bottom);
    studio.set_main_y_unit(SharedString::from(p.y_unit));
    studio.set_main_caption(SharedString::from(caption));
}

fn apply_sub_plot(studio: &EqStudio<'_>, p: PlotData, caption: String) {
    studio.set_sub_curves(model(p.curves));
    studio.set_sub_grid(SharedString::from(p.grid));
    studio.set_sub_x_ticks(model(p.x_ticks));
    studio.set_sub_y_ticks(model(p.y_ticks));
    studio.set_sub_legend(model(p.legend));
    studio.set_sub_log_f_min(p.log_f_min);
    studio.set_sub_log_f_max(p.log_f_max);
    studio.set_sub_y_top(p.y_top);
    studio.set_sub_y_bottom(p.y_bottom);
    studio.set_sub_y_unit(SharedString::from(p.y_unit));
    studio.set_sub_caption(SharedString::from(caption));
}
