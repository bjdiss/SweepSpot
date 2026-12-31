use super::*;
use crate::eq::export::{export_camilladsp_yaml, export_equalizer_apo, export_minidsp_biquads, export_rew_peq};
use crate::eq::{input_from_planner_layout, optimize_eq, EqConfig, EqMode, FilterKind, MimoFirMatrix, MimoTapEntry};
use crate::planner::{Layout, LayoutPreset};
use crate::room::RoomDims;

#[test]
fn exports_iir_crossover_with_combine_stream_and_dual_mono_sub() {
    let layout = Layout::preset(RoomDims::new(4.0, 5.0, 2.5), LayoutPreset::StereoSub);
    let inp = input_from_planner_layout(&layout, 48_000.0).unwrap();
    let res = optimize_eq(&inp, &EqConfig { mode: EqMode::AutoPeq, ..Default::default() });
    let opts = PipeWireExportOptions {
        node_name: "stereo_sub_2_1".into(),
        node_description: "Stereo + Sub 2.1".into(),
        crossover_hz: Some(95.0),
        dual_mono_sub: true,
        combine_node_name: "combine_stereo_sub_4ch".into(),
        combine_sinks: vec![
            PipeWireCombineTarget {
                node_name: "alsa_output.mains_dac".into(),
                comment: Some("MAINS_DAC".into()),
                combine_positions: vec!["FL".into(), "FR".into()],
                target_positions: vec!["FL".into(), "FR".into()],
            },
            PipeWireCombineTarget {
                node_name: "alsa_output.sub_dac".into(),
                comment: Some("SUB_DAC".into()),
                combine_positions: vec!["RL".into(), "RR".into()],
                target_positions: vec!["FL".into(), "FR".into()],
            },
        ],
        ..Default::default()
    };
    let out = export_pipewire_filter_chain(&res, &opts);
    assert!(out.conf.contains("libpipewire-module-combine-stream"));
    assert!(out.conf.contains("combine.latency-compensate = true"));
    assert!(out.conf.contains("node.dont-reconnect = true"));
    assert!(out.conf.contains("stream.dont-remix = true"));
    assert!(out.conf.contains("target.object       = \"combine_stereo_sub_4ch\""));
    assert!(out.conf.contains("bq_highpass"));
    assert!(out.conf.contains("bq_lowpass"));
    assert!(out.conf.contains("sub_bus"));
    assert!(out.conf.contains("audio.channels      = 4"));
    assert!(out.conf.contains("[ FL FR RL RR ]"));
    assert!(out.wav_files.is_empty());
}

#[test]
fn exports_mimo_art_and_mixed_phase_with_convolver_wavs() {
    let layout = Layout::preset(RoomDims::new(4.0, 5.0, 2.5), LayoutPreset::StereoSub);
    let inp = input_from_planner_layout(&layout, 48_000.0).unwrap();

    let art = optimize_eq(&inp, &EqConfig { mode: EqMode::MimoArt, fir_taps: 2048, ..Default::default() });
    let out_art = export_pipewire_filter_chain(
        &art,
        &PipeWireExportOptions { fir_dir: Some("/tmp/fir".into()), dual_mono_sub: true, ..Default::default() },
    );
    assert!(out_art.conf.contains("label = convolver"));
    assert!(out_art.conf.contains("/tmp/fir/sweepspot_fir_ch"));
    assert!(out_art.conf.contains("sub_bus"));
    assert_eq!(out_art.wav_files.len(), art.mimo_fir.as_ref().unwrap().entries.len());

    let mp = optimize_eq(&inp, &EqConfig { mode: EqMode::MixedPhase, fir_taps: 2048, ..Default::default() });
    let out_mp =
        export_pipewire_filter_chain(&mp, &PipeWireExportOptions { crossover_hz: Some(80.0), ..Default::default() });
    assert!(out_mp.conf.contains("label = convolver"));
    assert!(out_mp.conf.contains("bq_highpass"));
    assert!(!out_mp.wav_files.is_empty());
}

#[test]
fn exports_allpass1_as_bq_raw_with_rate_and_coeffs() {
    let layout = Layout::preset(RoomDims::new(4.0, 5.0, 2.5), LayoutPreset::Stereo);
    let inp = input_from_planner_layout(&layout, 48_000.0).unwrap();
    let mut res = optimize_eq(&inp, &EqConfig::default());
    res.channels[0].filters.push(EqFilter {
        id: 99,
        channel: Some(0),
        kind: FilterKind::AllPass1,
        freq_hz: 80.0,
        gain_db: 0.0,
        q: 0.707,
        enabled: true,
    });
    let out = export_pipewire_filter_chain(&res, &PipeWireExportOptions::default());
    assert!(out.conf.contains("label = bq_raw"));
    assert!(out.conf.contains("rate = 48000"));
    assert!(out.conf.contains("b0 ="));
    assert!(out.conf.contains("a2 ="));
}

fn ch_eq(channel: usize, label: &str, is_sub: bool) -> ChannelEq {
    ChannelEq {
        channel,
        label: label.into(),
        is_sub,
        delay_ms: 0.0,
        gain_db: 0.0,
        invert: false,
        phase_deg: 0.0,
        filters: Vec::new(),
    }
}

fn base_result(channels: Vec<ChannelEq>) -> EqResult {
    let layout = Layout::preset(RoomDims::new(4.0, 5.0, 2.5), LayoutPreset::Stereo);
    let inp = input_from_planner_layout(&layout, 48_000.0).unwrap();
    let mut res = optimize_eq(&inp, &EqConfig::default());
    res.channels = channels;
    res.shared_filters.clear();
    res.mimo_fir = None;
    res
}

#[test]
fn sub_preceding_mains_maps_non_sub_ordinals_and_main_only_positions() {
    let res_51 = base_result(vec![
        ch_eq(0, "FL", false),
        ch_eq(1, "FR", false),
        ch_eq(2, "FC", false),
        ch_eq(3, "LFE", true),
        ch_eq(4, "RL", false),
        ch_eq(5, "RR", false),
    ]);
    let out_51 = export_pipewire_filter_chain(&res_51, &PipeWireExportOptions::default());
    assert!(out_51.conf.contains("audio.position   = [ FL FR FC RL RR ]"), "{}", out_51.conf);
    assert!(
        out_51.conf.contains("output = \"preamp_3:Out\" input = \"ch4_eq")
            || out_51.conf.contains("output = \"preamp_3:Out\" input = \"delay_ch4:In\""),
        "{}",
        out_51.conf
    );
    assert!(
        out_51.conf.contains("output = \"preamp_4:Out\" input = \"ch5_eq")
            || out_51.conf.contains("output = \"preamp_4:Out\" input = \"delay_ch5:In\""),
        "{}",
        out_51.conf
    );

    let res_21 = base_result(vec![ch_eq(0, "Sub", true), ch_eq(1, "FL", false), ch_eq(2, "FR", false)]);
    let out_21 = export_pipewire_filter_chain(&res_21, &PipeWireExportOptions::default());
    assert!(out_21.conf.contains("output = \"preamp_0:Out\" input = \"delay_ch1:In\""), "{}", out_21.conf);
    assert!(out_21.conf.contains("output = \"preamp_1:Out\" input = \"delay_ch2:In\""), "{}", out_21.conf);
}

#[test]
fn mimo_cross_channel_sub_uses_source_and_cascades_mixers_over_8_inputs() {
    let mut res = base_result(vec![ch_eq(0, "FL", false), ch_eq(1, "FR", false), ch_eq(2, "Sub", true)]);
    let tap = MimoTapEntry {
        from_channel: 0,
        to_channel: 2,
        from_label: "FL".into(),
        to_label: "Sub".into(),
        taps: vec![1.0],
        energy_share: 1.0,
        peak_gain_db: 0.0,
    };
    res.mimo_fir = Some(MimoFirMatrix {
        fs: 48_000.0,
        tap_len: 1,
        causal_delay_samples: 0,
        active_band_hz: (20.0, 200.0),
        embeds_channel_dsp: true,
        entries: vec![tap.clone()],
    });
    let out_single = export_pipewire_filter_chain(&res, &PipeWireExportOptions::default());
    assert!(out_single.conf.contains("output = \"preamp_0:Out\" input = \"conv_ch2_0:In\""), "{}", out_single.conf);
    assert!(!out_single.conf.contains("sub_bus"), "{}", out_single.conf);

    res.mimo_fir.as_mut().unwrap().entries = (0..10).map(|_| tap.clone()).collect();
    let out_many = export_pipewire_filter_chain(&res, &PipeWireExportOptions::default());
    assert!(out_many.conf.contains("mimo_sum_ch2_s0_0"), "{}", out_many.conf);
    assert!(out_many.conf.contains("mimo_sum_ch2_s0_1"), "{}", out_many.conf);
    assert!(!out_many.conf.contains("In 9"), "{}", out_many.conf);
}

#[test]
fn combine_positions_deduplicated_and_mismatched_positions_reconciled() {
    let res = base_result(vec![ch_eq(0, "FL", false), ch_eq(1, "FR", false), ch_eq(2, "Sub", true)]);
    let opts = PipeWireExportOptions {
        dual_mono_sub: true,
        output_positions: Some(vec!["FL".into(), "FR".into(), "LFE".into()]),
        combine_sinks: vec![
            PipeWireCombineTarget {
                node_name: "dac1".into(),
                comment: None,
                combine_positions: vec!["FL".into(), "FR".into(), "LFE".into()],
                target_positions: vec!["FL".into(), "FR".into(), "LFE".into()],
            },
            PipeWireCombineTarget {
                node_name: "dac2".into(),
                comment: None,
                combine_positions: vec!["LFE".into()],
                target_positions: vec!["MONO".into()],
            },
        ],
        ..Default::default()
    };
    let out = export_pipewire_filter_chain(&res, &opts);
    assert!(out.conf.contains("audio.position = [ FL FR LFE ]"), "{}", out.conf);
    assert!(!out.conf.contains("[ FL FR LFE LFE ]"), "{}", out.conf);
    assert!(out.conf.contains("audio.channels      = 4"));
    assert!(out.conf.contains("audio.position      = [ FL FR RL RR ]"), "{}", out.conf);
    assert!(!out.warnings.is_empty());
}

#[test]
fn export_filters_reject_near_nyquist_frequencies() {
    let mut res = base_result(vec![ch_eq(0, "FL", false)]);
    res.channels[0].filters.push(EqFilter {
        id: 1,
        channel: Some(0),
        kind: FilterKind::Peaking,
        freq_hz: 24_000.0,
        gain_db: 3.0,
        q: 1.0,
        enabled: true,
    });
    assert!(!export_pipewire_filter_chain(&res, &PipeWireExportOptions::default()).conf.contains("24000"));
    assert!(!export_camilladsp_yaml(&res, &[]).contains("24000"));
    assert!(!export_equalizer_apo(&res, None).contains("24000"));
    assert!(!export_rew_peq(&res).contains("24000"));
    assert!(!export_minidsp_biquads(&res).contains("biquad1"));
}
