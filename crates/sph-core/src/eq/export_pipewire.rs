//! Native Linux PipeWire `libpipewire-module-filter-chain` DSP exporter.
//!
//! Emits drop-in `~/.config/pipewire/pipewire.conf.d/*.conf` configurations using PipeWire's
//! real-time C builtins (`bq_highpass`, `bq_lowpass`, `bq_peaking`, `bq_lowshelf`, `bq_highshelf`,
//! `bq_notch`, `bq_allpass`, `bq_raw`, `delay`, `mixer`, `copy`, and `convolver` for Mixed-Phase
//! FIR and MIMO ART) plus optional `libpipewire-module-combine-stream` blocks for multi-DAC rigs.

#[path = "export_pipewire_fmt.rs"]
mod fmt;

use super::export::{
    finite_or, is_valid_export_filter, normalized_channel_delays, sanitize_comment, unrepresented_phase_deg,
};
use super::{ChannelEq, EqFilter, EqResult};
use crate::db_to_lin;
use crate::sub_config::CrossoverFilterMode;
use fmt::{
    default_input_positions, default_positions, escape_spa, format_pw_biquad, format_pw_convolver,
    render_pipewire_conf, sanitize_ident,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const LR24_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// One physical PipeWire sink mapped into a `libpipewire-module-combine-stream` bridge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipeWireCombineTarget {
    /// Stable PipeWire `node.name` (e.g. USB serial sink name).
    pub node_name: String,
    /// Optional human comment emitted above the match rule.
    #[serde(default)]
    pub comment: Option<String>,
    /// Channel positions on the combined bridge (e.g. `["FL", "FR"]` or `["RL", "RR"]`).
    pub combine_positions: Vec<String>,
    /// Channel positions on the physical sink (e.g. `["FL", "FR"]`).
    pub target_positions: Vec<String>,
}

/// Options controlling PipeWire `filter-chain` (and optional `combine-stream`) generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PipeWireExportOptions {
    pub node_name: String,
    pub node_description: String,
    pub priority_session: u32,
    pub target_object: Option<String>,
    pub combine_node_name: String,
    pub combine_description: String,
    pub combine_sinks: Vec<PipeWireCombineTarget>,
    pub input_channels: Option<usize>,
    pub input_positions: Option<Vec<String>>,
    pub output_positions: Option<Vec<String>>,
    pub crossover_hz: Option<f64>,
    pub crossover_mode: CrossoverFilterMode,
    /// Duplicate a single subwoofer output onto two consecutive channels (e.g. dual-mono RCA DAC).
    pub dual_mono_sub: bool,
    /// Directory prefix prepended to `convolver` WAV filenames (absolute path recommended by PipeWire).
    pub fir_dir: Option<String>,
    /// Stem for generated companion `.wav` FIR files.
    pub fir_stem: String,
    pub convolver_blocksize: Option<u32>,
    pub max_delay_s: f64,
}

impl Default for PipeWireExportOptions {
    fn default() -> Self {
        Self {
            node_name: "sweepspot_dsp".to_string(),
            node_description: "SweepSpot Room DSP".to_string(),
            priority_session: 1600,
            target_object: None,
            combine_node_name: "sweepspot_combine_bridge".to_string(),
            combine_description: "SweepSpot Hardware Bridge (Internal)".to_string(),
            combine_sinks: Vec::new(),
            input_channels: None,
            input_positions: None,
            output_positions: None,
            crossover_hz: None,
            crossover_mode: CrossoverFilterMode::Lr24Both,
            dual_mono_sub: false,
            fir_dir: None,
            fir_stem: "sweepspot".to_string(),
            convolver_blocksize: None,
            max_delay_s: 0.05,
        }
    }
}

/// Generated PipeWire configuration plus companion 32-bit float FIR WAV payloads.
#[derive(Clone, Debug)]
pub struct PipeWireExportOutput {
    pub conf: String,
    /// `(filename, sample_rate_hz, mono_taps)` for each FIR convolver WAV referenced by `conf`.
    pub wav_files: Vec<(String, u32, Vec<f64>)>,
    pub node_name: String,
    pub combine_node_name: Option<String>,
    /// Filter-chain node names controllable live via `pw-cli set-param`.
    pub control_nodes: Vec<String>,
    pub warnings: Vec<String>,
}

struct GraphBuilder {
    fs: f64,
    sr: u32,
    n_in: usize,
    main_count: usize,
    has_mains: bool,
    has_subs: bool,
    dual_mono: bool,
    max_delay_s: f64,
    convolver_blocksize: Option<u32>,
    nodes: Vec<String>,
    links: Vec<(String, String)>,
    in_ports: Vec<String>,
    in_tail: Vec<String>,
    out_ports: Vec<String>,
    bass_bus_out: Option<String>,
    control_nodes: Vec<String>,
    warnings: Vec<String>,
}

impl GraphBuilder {
    fn build_inputs(&mut self, preamp_db: f64, shared: &[&EqFilter]) {
        for i in 0..self.n_in {
            let in_node = format!("in_{i}");
            self.nodes.push(format!("{{ type = builtin name = {in_node} label = copy }}"));
            self.in_ports.push(format!("\"{in_node}:In\""));
            let mut tail = format!("{in_node}:Out");

            if preamp_db.abs() > 0.05 {
                let pname = format!("preamp_{i}");
                let g = db_to_lin(preamp_db);
                self.nodes.push(format!(
                    "{{ type = builtin name = {pname} label = mixer control = {{ \"Gain 1\" = {g:.8} }} }}"
                ));
                self.links.push((tail, format!("{pname}:In 1")));
                self.control_nodes.push(pname.clone());
                tail = format!("{pname}:Out");
            }
            for (fi, flt) in shared.iter().enumerate() {
                let fname = format!("sh{i}_f{}", fi + 1);
                self.nodes.push(format_pw_biquad(&fname, flt, self.sr, self.fs));
                self.links.push((tail, format!("{fname}:In")));
                self.control_nodes.push(fname.clone());
                tail = format!("{fname}:Out");
            }
            self.in_tail.push(tail);
        }
    }

    fn emit_mixer_node(&mut self, name: &str, inputs: &[String], gain: f64) -> String {
        let ctrl: String =
            (0..inputs.len()).map(|i| format!("\"Gain {}\" = {gain:.8}", i + 1)).collect::<Vec<_>>().join(" ");
        self.nodes.push(format!("{{ type = builtin name = {name} label = mixer control = {{ {ctrl} }} }}"));
        for (i, port) in inputs.iter().enumerate() {
            self.links.push((port.clone(), format!("{name}:In {}", i + 1)));
        }
        format!("{name}:Out")
    }

    // PipeWire's builtin mixer node accepts at most 8 inputs, so cascade larger sums in stages.
    fn build_mixer_tree(&mut self, base_name: &str, inputs: &[String], gain: f64) -> String {
        let mut stage: Vec<String> = inputs.to_vec();
        let mut level = 0usize;
        while stage.len() > 8 {
            let mut next = Vec::with_capacity(stage.len().div_ceil(8));
            for (gi, chunk) in stage.chunks(8).enumerate() {
                let g = if level == 0 { gain } else { 1.0 };
                next.push(self.emit_mixer_node(&format!("{base_name}_s{level}_{gi}"), chunk, g));
            }
            stage = next;
            level += 1;
        }
        let g = if level == 0 { gain } else { 1.0 };
        self.emit_mixer_node(base_name, &stage, g)
    }

    fn ensure_bass_bus(&mut self) -> String {
        if let Some(ref port) = self.bass_bus_out {
            return port.clone();
        }
        let n_sum = self.n_in.min(self.main_count.max(2));
        let gain = 1.0 / (n_sum.max(1) as f64);
        let inputs = self.in_tail[..n_sum].to_vec();
        let out = self.build_mixer_tree("sub_bus", &inputs, gain);
        self.bass_bus_out = Some(out.clone());
        out
    }

    fn source_for_channel(&mut self, channels: &[ChannelEq], hw: usize, is_sub: bool, fallback_idx: usize) -> String {
        let discrete_inputs = !self.has_mains || self.n_in > self.main_count.max(2);
        if is_sub && !discrete_inputs {
            self.ensure_bass_bus()
        } else {
            let in_i = if !discrete_inputs {
                channels.iter().filter(|c| !c.is_sub).position(|c| c.channel == hw)
            } else {
                channels.iter().position(|c| c.channel == hw)
            }
            .unwrap_or(fallback_idx)
            .min(self.n_in - 1);
            self.in_tail[in_i].clone()
        }
    }

    fn push_output(&mut self, is_sub: bool, hw: usize, tail: String) {
        if is_sub && self.dual_mono {
            let l = format!("sub_out_ch{hw}_L");
            let r = format!("sub_out_ch{hw}_R");
            self.nodes.push(format!("{{ type = builtin name = {l} label = copy }}"));
            self.nodes.push(format!("{{ type = builtin name = {r} label = copy }}"));
            self.links.push((tail.clone(), format!("{l}:In")));
            self.links.push((tail, format!("{r}:In")));
            self.out_ports.push(format!("\"{l}:Out\""));
            self.out_ports.push(format!("\"{r}:Out\""));
        } else {
            self.out_ports.push(format!("\"{tail}\""));
        }
    }

    fn build_mimo_channels(&mut self, channels: &[ChannelEq], fir_entries: Vec<(usize, usize, String)>) {
        let mut by_to: BTreeMap<usize, Vec<(usize, usize, String)>> = BTreeMap::new();
        for (idx, (from, to, path)) in fir_entries.into_iter().enumerate() {
            by_to.entry(to).or_default().push((idx, from, path));
        }
        for (ci, ch) in channels.iter().enumerate() {
            let hw = ch.channel;
            let entries = by_to.remove(&hw).unwrap_or_default();
            let final_port = match entries.as_slice() {
                [] => {
                    let src = self.source_for_channel(channels, hw, ch.is_sub, ci);
                    let pass = format!("pass_ch{hw}");
                    self.nodes.push(format!("{{ type = builtin name = {pass} label = copy }}"));
                    self.links.push((src, format!("{pass}:In")));
                    format!("{pass}:Out")
                }
                [(idx, from, path)] => {
                    let from_is_sub = channels.iter().find(|c| c.channel == *from).is_some_and(|c| c.is_sub);
                    let src = self.source_for_channel(channels, *from, from_is_sub, *from);
                    let cname = format!("conv_ch{hw}_{idx}");
                    self.nodes.push(format_pw_convolver(&cname, path, self.convolver_blocksize));
                    self.links.push((src, format!("{cname}:In")));
                    format!("{cname}:Out")
                }
                many => {
                    let mut conv_outs = Vec::with_capacity(many.len());
                    for (idx, from, path) in many {
                        let from_is_sub = channels.iter().find(|c| c.channel == *from).is_some_and(|c| c.is_sub);
                        let src = self.source_for_channel(channels, *from, from_is_sub, *from);
                        let cname = format!("conv_{idx}_f{from}_t{hw}");
                        self.nodes.push(format_pw_convolver(&cname, path, self.convolver_blocksize));
                        self.links.push((src, format!("{cname}:In")));
                        conv_outs.push(format!("{cname}:Out"));
                    }
                    self.build_mixer_tree(&format!("mimo_sum_ch{hw}"), &conv_outs, 1.0)
                }
            };
            self.push_output(ch.is_sub, hw, final_port);
        }
    }

    fn build_iir_channels(
        &mut self,
        channels: &[ChannelEq],
        delays_ms: &[f64],
        fir_entries: Vec<(usize, usize, String)>,
        fc: Option<f64>,
        xo_mode: CrossoverFilterMode,
    ) {
        let mut fir_by_to: BTreeMap<usize, String> = BTreeMap::new();
        for (_, to, path) in fir_entries {
            fir_by_to.insert(to, path);
        }
        let emit_live = fc.is_some() || self.has_subs;

        for (ci, ch) in channels.iter().enumerate() {
            let hw = ch.channel;
            if let Some(deg) = unrepresented_phase_deg(ch) {
                self.warnings.push(format!(
                    "{} continuous phase ({deg:.0} deg) cannot be represented in PipeWire IIR; set phase knob on sub hardware.",
                    sanitize_comment(&ch.label)
                ));
            }
            let mut tail = self.source_for_channel(channels, hw, ch.is_sub, ci);

            if let Some(freq) = fc {
                if ch.is_sub {
                    tail = self.append_lr24(&format!("lp_ch{hw}"), "bq_lowpass", freq, tail);
                } else if xo_mode == CrossoverFilterMode::Lr24Both {
                    tail = self.append_lr24(&format!("hp_ch{hw}"), "bq_highpass", freq, tail);
                }
            }

            for (fi, flt) in ch.filters.iter().filter(|f| is_valid_export_filter(f, self.fs)).enumerate() {
                let name = format!("ch{hw}_eq{}", fi + 1);
                self.nodes.push(format_pw_biquad(&name, flt, self.sr, self.fs));
                self.links.push((tail, format!("{name}:In")));
                self.control_nodes.push(name.clone());
                tail = format!("{name}:Out");
            }

            let d_ms = delays_ms.get(ci).copied().unwrap_or(0.0);
            if d_ms > 0.01 || emit_live {
                let d_s = d_ms * 1e-3;
                let name = format!("delay_ch{hw}");
                self.nodes.push(format!(
                    "{{ type = builtin name = {name} label = delay config = {{ \"max-delay\" = {:.4} \"latency\" = 0.0 }} control = {{ \"Delay (s)\" = {d_s:.6} \"Feedback\" = 0.0 \"Feedforward\" = 0.0 }} }}",
                    self.max_delay_s
                ));
                self.links.push((tail, format!("{name}:In")));
                self.control_nodes.push(name.clone());
                tail = format!("{name}:Out");
            }

            let ch_gain = finite_or(ch.gain_db, 0.0);
            let inv = ch.is_effectively_inverted();
            if ch_gain.abs() > 0.05 || inv || emit_live {
                let lin = db_to_lin(ch_gain) * if inv { -1.0 } else { 1.0 };
                let name = format!("gain_ch{hw}");
                self.nodes.push(format!(
                    "{{ type = builtin name = {name} label = mixer control = {{ \"Gain 1\" = {lin:.8} }} }}"
                ));
                self.links.push((tail, format!("{name}:In 1")));
                self.control_nodes.push(name.clone());
                tail = format!("{name}:Out");
            }

            if let Some(path) = fir_by_to.remove(&hw) {
                let cname = format!("conv_ch{hw}");
                self.nodes.push(format_pw_convolver(&cname, &path, self.convolver_blocksize));
                self.links.push((tail, format!("{cname}:In")));
                tail = format!("{cname}:Out");
            }

            self.push_output(ch.is_sub, hw, tail);
        }
    }

    fn append_lr24(&mut self, prefix: &str, label: &str, freq: f64, mut tail: String) -> String {
        for s in 1..=2 {
            let name = format!("{prefix}_{s}");
            self.nodes.push(format!(
                "{{ type = builtin name = {name} label = {label} control = {{ \"Freq\" = {freq:.4} \"Q\" = {LR24_Q:.8} \"Gain\" = 0.0 }} }}"
            ));
            self.links.push((tail, format!("{name}:In")));
            self.control_nodes.push(name.clone());
            tail = format!("{name}:Out");
        }
        tail
    }
}

/// Export an [`EqResult`] as a PipeWire `filter-chain` SPA-JSON configuration (plus optional
/// `combine-stream` block and companion 32-bit float FIR WAV tap vectors).
pub fn export_pipewire_filter_chain(res: &EqResult, opts: &PipeWireExportOptions) -> PipeWireExportOutput {
    let fs_f64 = if res.config.sample_rate.is_finite() && res.config.sample_rate >= 1.0 {
        res.config.sample_rate
    } else {
        48_000.0
    };
    let sr = fs_f64.round().clamp(1.0, u32::MAX as f64) as u32;
    let node_name = sanitize_ident(&opts.node_name, "sweepspot_dsp");
    let node_desc = escape_spa(&opts.node_description);
    let (wav_files, fir_entries) = collect_fir_entries(res, opts, sr);
    let embeds_dsp = res.mimo_fir.as_ref().is_some_and(|m| m.embeds_channel_dsp);
    let preamp_db = if embeds_dsp && !fir_entries.is_empty() {
        finite_or(res.metrics.preamp_db, 0.0).clamp(-36.0, 0.0)
    } else {
        super::export::safe_export_preamp_db(res)
    };
    let delays_ms = normalized_channel_delays(&res.channels);
    let max_ch_delay_s = delays_ms.iter().copied().fold(0.0_f64, f64::max) * 1e-3;
    let max_delay_s = opts.max_delay_s.max(max_ch_delay_s + 0.01).clamp(0.01, 0.5);

    let main_count = res.channels.iter().filter(|c| !c.is_sub).count();
    let sub_count = res.channels.iter().filter(|c| c.is_sub).count();
    let default_in_ch = if main_count > 0 && sub_count > 0 { main_count.max(2) } else { res.channels.len().max(1) };
    let n_in = opts.input_channels.unwrap_or(default_in_ch).max(1);
    let dual_mono = opts.dual_mono_sub && sub_count == 1;

    let mut gb = GraphBuilder {
        fs: fs_f64,
        sr,
        n_in,
        main_count,
        has_mains: main_count > 0,
        has_subs: sub_count > 0,
        dual_mono,
        max_delay_s,
        convolver_blocksize: opts.convolver_blocksize,
        nodes: Vec::new(),
        links: Vec::new(),
        in_ports: Vec::new(),
        in_tail: Vec::new(),
        out_ports: Vec::new(),
        bass_bus_out: None,
        control_nodes: Vec::new(),
        warnings: Vec::new(),
    };

    let active_shared: Vec<&EqFilter> =
        res.shared_filters.iter().filter(|f| is_valid_export_filter(f, fs_f64)).collect();
    gb.build_inputs(preamp_db, &active_shared);

    let channels_list = effective_channels(res, n_in);

    if embeds_dsp && !fir_entries.is_empty() {
        gb.build_mimo_channels(&channels_list, fir_entries);
    } else {
        let fc = opts.crossover_hz.filter(|f| f.is_finite() && *f >= 30.0 && *f <= 250.0);
        gb.build_iir_channels(&channels_list, &delays_ms, fir_entries, fc, opts.crossover_mode);
    }

    let n_in_ports = gb.in_ports.len().max(1);
    let n_out = gb.out_ports.len().max(1);
    let in_pos = resolve_positions(
        opts.input_positions.as_deref(),
        n_in_ports,
        "input_positions",
        || default_input_positions(n_in_ports, main_count, sub_count),
        &mut gb.warnings,
    );
    let out_pos = resolve_positions(
        opts.output_positions.as_deref(),
        n_out,
        "output_positions",
        || default_positions(n_out, dual_mono),
        &mut gb.warnings,
    );
    let combine_name =
        (!opts.combine_sinks.is_empty()).then(|| sanitize_ident(&opts.combine_node_name, "sweepspot_combine_bridge"));
    let target_obj = opts.target_object.clone().or_else(|| combine_name.clone());

    let conf = render_pipewire_conf(
        res,
        opts,
        &node_name,
        &node_desc,
        combine_name.as_deref(),
        target_obj.as_deref(),
        &gb,
        &in_pos,
        &out_pos,
    );

    PipeWireExportOutput {
        conf,
        wav_files,
        node_name,
        combine_node_name: combine_name,
        control_nodes: gb.control_nodes,
        warnings: gb.warnings,
    }
}

type WavSpec = (String, u32, Vec<f64>);
type FirRoute = (usize, usize, String);

fn collect_fir_entries(
    res: &EqResult,
    opts: &PipeWireExportOptions,
    fallback_sr: u32,
) -> (Vec<WavSpec>, Vec<FirRoute>) {
    let mut wav_files = Vec::new();
    let mut fir_entries = Vec::new();
    let Some(ref mat) = res.mimo_fir else {
        return (wav_files, fir_entries);
    };
    let fir_stem = sanitize_ident(&opts.fir_stem, "sweepspot");
    let fir_prefix = opts.fir_dir.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let fir_sr = if mat.fs.is_finite() && mat.fs >= 1.0 { mat.fs.round() as u32 } else { fallback_sr };
    for entry in &mat.entries {
        let fname = if entry.from_channel == entry.to_channel {
            format!("{fir_stem}_fir_ch{}.wav", entry.to_channel)
        } else {
            format!("{fir_stem}_fir_{}_to_{}.wav", entry.from_channel, entry.to_channel)
        };
        let full_path = match fir_prefix {
            Some(dir) => format!("{}/{}", dir.trim_end_matches('/'), fname),
            None => fname.clone(),
        };
        wav_files.push((fname, fir_sr, entry.taps.clone()));
        fir_entries.push((entry.from_channel, entry.to_channel, full_path));
    }
    (wav_files, fir_entries)
}

fn effective_channels(res: &EqResult, n_in: usize) -> Vec<ChannelEq> {
    if !res.channels.is_empty() {
        return res.channels.clone();
    }
    (0..n_in)
        .map(|i| ChannelEq {
            channel: i,
            label: format!("Ch {}", i + 1),
            is_sub: false,
            delay_ms: 0.0,
            gain_db: 0.0,
            invert: false,
            phase_deg: 0.0,
            filters: Vec::new(),
        })
        .collect()
}

fn resolve_positions(
    requested: Option<&[String]>,
    expected: usize,
    kind: &str,
    default_fn: impl FnOnce() -> Vec<String>,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    match requested {
        Some(p) if p.len() == expected => p.to_vec(),
        Some(p) => {
            warnings.push(format!("{kind} has {} entries for {expected} channels; using defaults.", p.len()));
            default_fn()
        }
        None => default_fn(),
    }
}

#[cfg(test)]
#[path = "export_pipewire_tests.rs"]
mod tests;
