//! SPA-JSON formatting and PipeWire module rendering helpers for [`super::export_pipewire`].

use super::super::export::{finite_or, sanitize_comment};
use super::super::{EqFilter, EqResult, FilterKind};
use super::{GraphBuilder, PipeWireExportOptions};
use std::fmt::Write;

pub(super) fn sanitize_ident(s: &str, fallback: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn escape_spa(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace(['\n', '\r'], " ")
}

pub(super) fn default_positions(count: usize, dual_mono_4ch: bool) -> Vec<String> {
    if dual_mono_4ch && count == 4 {
        return vec!["FL".into(), "FR".into(), "RL".into(), "RR".into()];
    }
    const STD: [&str; 8] = ["FL", "FR", "FC", "LFE", "RL", "RR", "SL", "SR"];
    match count {
        0 => Vec::new(),
        1 => vec!["MONO".into()],
        2 => vec!["FL".into(), "FR".into()],
        3 => vec!["FL".into(), "FR".into(), "LFE".into()],
        4 => vec!["FL".into(), "FR".into(), "RL".into(), "RR".into()],
        n => (0..n).map(|i| STD.get(i).map(|s| (*s).to_string()).unwrap_or_else(|| format!("AUX{i}"))).collect(),
    }
}

pub(super) fn default_input_positions(count: usize, main_count: usize, sub_count: usize) -> Vec<String> {
    const STD_MAINS: [&str; 7] = ["FL", "FR", "FC", "RL", "RR", "SL", "SR"];
    if sub_count > 0 && main_count == count && (3..=7).contains(&count) {
        return match count {
            3 => vec!["FL".into(), "FR".into(), "FC".into()],
            4 => vec!["FL".into(), "FR".into(), "RL".into(), "RR".into()],
            n => STD_MAINS[..n].iter().map(|s| (*s).to_string()).collect(),
        };
    }
    default_positions(count, false)
}

pub(super) fn format_pos_array(pos: &[String]) -> String {
    format!("[ {} ]", pos.iter().map(|p| sanitize_ident(p, "AUX0")).collect::<Vec<_>>().join(" "))
}

pub(super) fn format_pw_convolver(name: &str, filename: &str, blocksize: Option<u32>) -> String {
    let escaped = escape_spa(filename);
    let bs = blocksize.map(|b| format!(" blocksize = {b}")).unwrap_or_default();
    format!(
        "{{ type = builtin name = {name} label = convolver config = {{ filename = \"{escaped}\" channel = 0{bs} }} }}"
    )
}

pub(super) fn format_pw_biquad(name: &str, flt: &EqFilter, sr: u32, fs: f64) -> String {
    match flt.kind {
        FilterKind::Peaking => format!(
            "{{ type = builtin name = {name} label = bq_peaking control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = {:.4} }} }}",
            flt.freq_hz, flt.q, flt.gain_db
        ),
        FilterKind::LowShelf => format!(
            "{{ type = builtin name = {name} label = bq_lowshelf control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = {:.4} }} }}",
            flt.freq_hz, flt.q, flt.gain_db
        ),
        FilterKind::HighShelf => format!(
            "{{ type = builtin name = {name} label = bq_highshelf control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = {:.4} }} }}",
            flt.freq_hz, flt.q, flt.gain_db
        ),
        FilterKind::LowPass => format!(
            "{{ type = builtin name = {name} label = bq_lowpass control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = 0.0 }} }}",
            flt.freq_hz, flt.q
        ),
        FilterKind::HighPass => format!(
            "{{ type = builtin name = {name} label = bq_highpass control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = 0.0 }} }}",
            flt.freq_hz, flt.q
        ),
        FilterKind::Notch => format!(
            "{{ type = builtin name = {name} label = bq_notch control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = 0.0 }} }}",
            flt.freq_hz, flt.q
        ),
        FilterKind::AllPass2 => format!(
            "{{ type = builtin name = {name} label = bq_allpass control = {{ \"Freq\" = {:.4} \"Q\" = {:.4} \"Gain\" = 0.0 }} }}",
            flt.freq_hz, flt.q
        ),
        FilterKind::AllPass1 => {
            let (b0, b1, b2, a1, a2) = flt.biquad(fs).coeffs();
            format!(
                "{{ type = builtin name = {name} label = bq_raw config = {{ coefficients = [ {{ rate = {sr} b0 = {b0:.10} b1 = {b1:.10} b2 = {b2:.10} a1 = {a1:.10} a2 = {a2:.10} }} ] }} }}"
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_pipewire_conf(
    res: &EqResult,
    opts: &PipeWireExportOptions,
    node_name: &str,
    node_desc: &str,
    combine_name: Option<&str>,
    target_obj: Option<&str>,
    gb: &GraphBuilder,
    in_pos: &[String],
    out_pos: &[String],
) -> String {
    let mut out = String::with_capacity(4096);
    let _ = writeln!(out, "# SweepSpot Equalisation — PipeWire filter-chain configuration");
    let _ = writeln!(
        out,
        "# Mode: {} | Preamp: {:.2} dB | Roughness: {:.1} -> {:.1} dB",
        res.config.mode.label(),
        finite_or(res.metrics.preamp_db, 0.0),
        finite_or(res.metrics.roughness_before_db, 0.0),
        finite_or(res.metrics.roughness_after_db, 0.0)
    );
    let _ = writeln!(out, "# Gain-staging note: keep physical DAC sink(s) and any combine bridge at 100% (0.00 dB);");
    let _ = writeln!(out, "# adjust master listening volume on \"{node_name}\" only.");
    for w in &gb.warnings {
        let _ = writeln!(out, "# WARNING: {}", sanitize_comment(w));
    }
    let _ = writeln!(out, "\ncontext.modules = [");
    if let Some(cname) = combine_name {
        write_combine_module(&mut out, opts, cname, out_pos);
    }
    write_filter_chain_module(&mut out, opts, node_name, node_desc, target_obj, gb, in_pos, out_pos);
    let _ = writeln!(out, "]");
    out
}

fn write_combine_module(out: &mut String, opts: &PipeWireExportOptions, cname: &str, out_pos: &[String]) {
    let cdesc = escape_spa(&opts.combine_description);
    let mut all_pos: Vec<String> = Vec::new();
    for p in opts.combine_sinks.iter().flat_map(|s| s.combine_positions.iter()) {
        if !all_pos.contains(p) {
            all_pos.push(p.clone());
        }
    }
    let bridge_pos = if all_pos.is_empty() { out_pos.to_vec() } else { all_pos };
    let _ = writeln!(
        out,
        "{{   name = libpipewire-module-combine-stream\n    args = {{\n        combine.mode = sink\n        node.name = \"{cname}\"\n        node.description = \"{cdesc}\"\n        combine.latency-compensate = true\n        combine.props = {{\n            audio.position = {}\n            priority.session = 1\n            priority.driver = 1\n        }}\n        stream.props = {{\n            stream.dont-remix = true\n            node.dont-reconnect = true\n        }}\n        stream.rules = [",
        format_pos_array(&bridge_pos)
    );
    for target in &opts.combine_sinks {
        let _ = writeln!(out, "            {{   matches = [\n                    {{   media.class = \"Audio/Sink\"");
        if let Some(ref c) = target.comment {
            let _ = writeln!(out, "                        # {}", sanitize_comment(c));
        }
        let _ = writeln!(
            out,
            "                        node.name = \"{}\"\n                    }} ]\n                actions = {{ create-stream = {{\n                    combine.audio.position = {}\n                    audio.position = {}\n                }} }} }}",
            escape_spa(&target.node_name),
            format_pos_array(&target.combine_positions),
            format_pos_array(&target.target_positions)
        );
    }
    let _ = writeln!(out, "        ]\n    }}\n}}");
}

#[allow(clippy::too_many_arguments)]
fn write_filter_chain_module(
    out: &mut String,
    opts: &PipeWireExportOptions,
    node_name: &str,
    node_desc: &str,
    target_obj: Option<&str>,
    gb: &GraphBuilder,
    in_pos: &[String],
    out_pos: &[String],
) {
    let _ = writeln!(
        out,
        "{{   name = libpipewire-module-filter-chain\n    args = {{\n        node.description = \"{node_desc}\"\n        media.name       = \"{node_desc}\"\n        filter.graph = {{\n            nodes = ["
    );
    for n in &gb.nodes {
        let _ = writeln!(out, "                {n}");
    }
    let _ = writeln!(out, "            ]\n            links = [");
    for (o, i) in &gb.links {
        let _ = writeln!(out, "                {{ output = \"{o}\" input = \"{i}\" }}");
    }
    let _ = writeln!(
        out,
        "            ]\n            inputs  = [ {} ]\n            outputs = [ {} ]\n        }}\n        capture.props = {{\n            node.name        = \"{node_name}\"\n            media.class      = \"Audio/Sink\"\n            audio.channels   = {}\n            audio.position   = {}\n            priority.session = {}\n            priority.driver  = {}\n        }}\n        playback.props = {{\n            node.name           = \"{node_name}_out\"\n            node.passive        = true\n            node.dont-reconnect = true\n            audio.channels      = {}\n            audio.position      = {}\n            stream.dont-remix   = true",
        gb.in_ports.join(" "),
        gb.out_ports.join(" "),
        gb.in_ports.len(),
        format_pos_array(in_pos),
        opts.priority_session,
        opts.priority_session,
        gb.out_ports.len(),
        format_pos_array(out_pos),
    );
    if let Some(target) = target_obj {
        let _ = writeln!(out, "            target.object       = \"{}\"", escape_spa(target));
    }
    let _ = writeln!(out, "        }}\n    }}\n}}");
}
