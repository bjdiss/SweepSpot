<!-- ctxmap:v1 repo=SweepSpot files=93 over_loc=12 mode=single hash=08e6e3990a22 updated=2026-12-13T20:02:06.070265Z -->
# Context Map

> Managed by `ctxmap`. Update via `ctxmap set <path> "<summary>"`, `ctxmap rm <path>`, or `ctxmap touch <path>`.

## Module Graph
- `crates/sph-app/` (34 files, 4 >600L)
- `crates/sph-audio/` (7 files)
- `crates/sph-core/` (49 files, 8 >600L)
- `scripts/` (3 files)

## File Map

### `crates/sph-app/`
- `build.rs` [73L] — [auto] fn main, windows_resources

### `crates/sph-app/examples/`
- `make_icon.rs` [133L] — [auto] fn main, load, render, write

### `crates/sph-app/src/`
- `app.rs` [3923L!] — Main application state, audio capture workflow, settings/session callbacks, and cross-tab wiring. `-> model.rs, session.rs, settings.rs, view.rs`
- `bass_view.rs` [756L!] — Bass graphs controller wiring live two-way synced crossover, filter mode, auto-align, and per-sub controls with plots. `-> app.rs, view.rs`
- `bass_view_format.rs` [187L] — Formatting helpers and plot builders for Bass graphs component items, overlays, impact bars, and phase charts. `-> app.rs`
- `build_info.rs` [20L] — [auto] fn setup `-> storage.rs`
- `main.rs` [232L] — Binary entry point compiling Slint UI, wiring synchronous window chrome callbacks, and bootstrapping controllers. `-> app.rs, bass_view.rs, build_info.rs, measure_sub.rs, model.rs, planner_view.rs`
- `measure_sub.rs` [354L] — Measure setup/results subwoofer UI synchronization, fast single-position re-assessment, and two-way Bass graphs sync helpers. `-> app.rs, model.rs, mod.rs, view.rs`
- `model.rs` [550L] — Session domain model, position evaluation with per-position sub settings, linking, and statistical ranking. `-> session.rs`
- `model_tests.rs` [287L] — Unit tests for session flow, linking, ranking, stereo-sub modes, and per-position sub override round-trips. `-> session.rs`
- `planner_view.rs` [5589L!] — Room planner UI controller, multi-selection wiring, canvas items, live bass view, and background workers. `-> bass_panel.rs, render.rs, selection.rs, selection_actions.rs, sim_cost.rs, planner_view/storage.rs`
- `session.rs` [296L] — Session file schema (.sphs) including per-position manual subwoofer alignment mode and per-sub delay/polarity/gain overrides. `<- app.rs, model.rs, model_tests.rs`
- `settings.rs` [404L] — Persistent Measure settings including exact/custom crossover Hz, auto-crossover, crossover filter mode, and unit preferences. `<- app.rs, view.rs`
- `storage.rs` [217L] — [auto] fn file, folder, is_portable, open_folder `<- build_info.rs`
- `view.rs` [2083L!] — Measure UI view projections for positions, plots, receiver settings, insights, and subwoofer summaries. `-> app.rs, model.rs, session.rs, settings.rs`

### `crates/sph-app/src/planner_view/`
- `bass_panel.rs` [407L] — Room planner inspector bass-view projection (Sum/All/solo component curves, seat spread), seat-weight UI helpers, and treatment descriptions. `<- planner_view.rs`
- `render.rs` [545L] — [auto] defines RampInfo, WaveField, RenderedHeatmap; fn color_rgb, empty_buffer, empty_image, image_size `<- planner_view.rs`
- `selection.rs` [408L] — Multi-selection state, manual card collapse tracking, show-all/selected-only projection, and in-place Properties card model updates. `-> sub_controls.rs`
- `selection_actions.rs` [573L] — Per-item and multi-selection editing helpers (including sub disable, live sliders, phase input) and Slint callbacks for Properties. `-> selection.rs, sub_controls.rs`
- `sim_cost.rs` [192L] — Live simulation workload estimator (3D ray-tracing + modal bass/subwoofer optimization) for the Room planner cost indicator. `<- planner_view.rs`
- `storage.rs` [158L] — Room planner layout persistence (including seat weights and treatment), history, and JSON export/import helpers. `<- planner_view.rs`
- `sub_controls.rs` [493L] — Room planner subwoofer rail/card sync, live drag/commit sub tuning callbacks, delay-disable toggle, and Bass graphs two-way sync. `-> selection.rs`

### `crates/sph-app/src/plot/`
- `bass_impact.rs` [360L] — Bass Graphs lower plot builders for leave-one-out impact, coherent interference, and relative phase. `-> bass_overlay.rs`
- `bass_overlay.rs` [339L] — Bass Graphs overlay plot builder for coherent sum, leave-one-out, power sum, target, and per-speaker curves. `<- bass_impact.rs, mod.rs`
- `delta.rs` [272L] — A-vs-B comparison delta plot builders and summary metrics for response and summed bass. `<- mod.rs, tests.rs`
- `measure.rs` [447L] — Frequency response, time-frequency spectrogram, and coherent bass system plot builders with legend tooltips. `<- mod.rs, tests.rs`
- `mod.rs` [390L] — Shared plot axes, SVG path builders, color palette, and public plot module re-exports. `-> bass_impact.rs, bass_overlay.rs, delta.rs, measure.rs, probe.rs, room.rs`
- `probe.rs` [299L] — Uniform log-frequency curve sampling, delta/range-mean computation, dynamic Y-axis ticks, PlotProbe callback wiring, and interactive Curve constructors. `<- mod.rs, tests.rs`
- `room.rs` [452L] — Top-down predicted-bass room heatmap image renderer for Measure mode's Room tab. `<- mod.rs`
- `tests.rs` [168L] — Unit tests for plot axes, colormaps, delta helpers, dynamic Y-axis ticks, and bass breakdown plots. `-> delta.rs, measure.rs, probe.rs`

### `crates/sph-app/ui/`
- `planner_bass_chart.slint` [599L] — Interactive 20-250 Hz Room Planner bass chart with cursor snap, drag-to-select frequency range average, and Y-axis pan, zoom, and reset.
- `planner_bass_plot.slint` [238L] — Room Planner Bass-at-seat inspector card with per-component view chips, reset button, PlannerBassChart, and legend.
- `planner_bass_probe.slint` [176L] — Compact floating probe readout card and frequency-axis pill for PlannerBassChart.
- `plot_probe.slint` [489L] — Shared PlotProbe math/formatting global, ProbeCard, PlotViewReset icon button, and PlotHeader components.

### `crates/sph-audio/examples/`
- `measure.rs` [121L] — [auto] fn main

### `crates/sph-audio/src/`
- `demo.rs` [165L] — [auto] fn reset, set_shared_sub_muted, move_speakers, set_mic_offset `-> devices.rs, engine.rs`
- `devices.rs` [362L] — [auto] defines DeviceInfo, OutputFormat; fn is_demo_id, demo_channels, is_demo, display_name `<- demo.rs, engine.rs, lib.rs`
- `engine.rs` [305L] — [auto] defines Capture, RunOptions; fn play_and_record, play_and_record_with `-> demo.rs, devices.rs, meter.rs`
- `lib.rs` [53L] — [auto] defines AudioError `-> demo.rs, devices.rs, engine.rs, media.rs, meter.rs`
- `media.rs` [299L] — [auto] defines PausedPlayer, PausedMedia; fn is_empty, names, resume, absorb `<- lib.rs`
- `meter.rs` [298L] — [auto] defines MeterReading, InputMeter, Monitor; fn new, set_weighting, feed, set_error `-> devices.rs`

### `crates/sph-core/src/`
- `acoustics.rs` [1708L!] — 3D room acoustics above the bass: ray tracing, early reflections, diffraction, and furniture/treatment absorption. `-> planner.rs, rng.rs, room.rs, sim.rs, units.rs`
- `acoustics_tests.rs` [427L] — Unit tests for 3D ray-tracing acoustics, early reflections, diffraction, ceilings, and non-convex rooms. `-> channels.rs, planner.rs, room.rs`
- `analysis.rs` [554L] — [auto] defines AnalysisSettings, AnalysisError, SpeakerCapture; fn capture, with_reference_last, analyze `-> deconv.rs, fft.rs, plan.rs, resample.rs, response.rs, timing.rs`
- `assess.rs` [433L] — Measurement assessment options, per-speaker diagnostics, and full-band/bass scoring entry points. `-> analysis.rs, calibration.rs, channels.rs, groupdelay.rs, insights.rs, preference.rs`
- `assess_system.rs` [285L] — Bass system combination supporting auto-crossover, LR24 HP+LP vs mains full-range topology, and manual per-sub overrides. `-> groupdelay.rs, insights.rs, response.rs, score.rs, sub_config.rs, sum.rs`
- `bass_breakdown.rs` [235L] — Bass speaker/sub contribution breakdown types, impact verdicts, and shared scoring helpers. `<- lib.rs, planner_bass.rs`
- `bass_breakdown_measured.rs` [484L] — Measured-take bass breakdown engine supporting crossover mode, auto-align, manual sub overrides, and solo/mute inspection. `-> assess.rs, calibration.rs, channels.rs, insights.rs, preference.rs, response.rs`
- `bass_breakdown_tests.rs` [115L] — Unit tests for measured and planner bass breakdown summation, alignment, and overrides. `-> analysis.rs, assess.rs, channels.rs, insights.rs, resample.rs`
- `calibration.rs` [190L] — [auto] defines CalibrationError, Calibration; fn load, parse, gain_db, fingerprint `<- assess.rs, bass_breakdown_measured.rs, chain.rs`
- `chain.rs` [215L] — [auto] defines ProbeResult, ChainReport; fn evaluate, device_warnings `-> analysis.rs, calibration.rs, response.rs`
- `channels.rs` [207L] — [auto] defines Role; fn index, from_index, name, short `<- acoustics_tests.rs, assess.rs, bass_breakdown_measured.rs`
- `codec.rs` [142L] — [auto] fn base64_encode, base64_decode, serialize, deserialize
- `crossover.rs` [461L] — Virtual crossover evaluator and recommender across candidate frequencies with LR24 HP+LP and mains full-range support. `-> assess.rs, insights.rs, response.rs, sub_config.rs, sum.rs`
- `crossover_tests.rs` [315L] — Unit tests for crossover evaluation, auto-crossover, and mains full-range behavior. `-> analysis.rs, channels.rs, fft.rs, insights.rs, sum.rs`
- `crossover_text.rs` [122L] — Human-readable rationale and tradeoff copy for crossover frequency recommendations.
- `deconv.rs` [90L] — [auto] fn band_weight, deconvolve `-> fft.rs, sweep.rs`
- `fft.rs` [90L] — [auto] fn rfft, irfft, ifft_complex, fft_convolve `<- analysis.rs, crossover_tests.rs, deconv.rs`
- `filters.rs` [52L] — [auto] defines Biquad; fn lowpass, highpass, peaking, process `<- groupdelay.rs, level.rs, sim.rs`
- `groupdelay.rs` [417L] — [auto] defines GroupDelay, TimeFrequencyMap, Ringing; fn group_delay, audibility_threshold_ms, at, time_frequency_map `-> fft.rs, filters.rs, resample.rs, response.rs`
- `insights.rs` [775L!] — [auto] defines ReportOptions, Feature, HintKind; fn bass_grid, role, speaker, front_pair `-> analysis.rs, calibration.rs, channels.rs, groupdelay.rs, preference.rs, response.rs`
- `level.rs` [429L] — [auto] defines LevelVerdict, LevelReading, Weighting; fn noise_program, noise_program_channels, message, from_levels `-> filters.rs, plan.rs, rng.rs, window.rs`
- `lib.rs` [74L] — Root library exports for sph-core DSP, assessment, planner, seat weights, acoustic treatment, and subwoofer config modules. `-> acoustics.rs, analysis.rs, assess.rs, bass_breakdown.rs, calibration.rs, chain.rs`
- `linking.rs` [339L] — [auto] defines SpeakerChange, Link, SplicedMeasurement; fn compare_channel_band, compare_channel, link, link_with_min_hz `-> analysis.rs, calibration.rs, resample.rs, response.rs`
- `modal2d.rs` [912L!] — [auto] defines Mode2D, CrossSection2D; fn solve_cached, eval_into, eval, legendre_values `<- modal_fem.rs, room.rs`
- `modal_fem.rs` [2122L!] — [auto] defines FloorMode2D, FloorModes2D, Mode3D; fn solve_cached, solve, eval_into, eval_one `-> modal2d.rs, room.rs`
- `plan.rs` [394L] — [auto] defines PlanError, PlanSettings, Route; fn len, is_empty, duration_s, max_channel `-> sweep.rs`
- `planner.rs` [8115L!] — Room acoustics planner model, modal analysis with treatment damping, weighted multi-seat heatmaps, and layout optimizer. `-> channels.rs, planner_bass.rs, planner_objects.rs, planner_sub.rs, preference.rs, room.rs`
- `planner_bass.rs` [541L] — Room planner per-component bass curves and breakdown context sharing weighted multi-seat modal alignment and crossover. `-> bass_breakdown.rs, planner_sub.rs, room.rs, score.rs, seat_weights.rs, sub_config.rs`
- `planner_objects.rs` [312L] — Room planner furniture, acoustic treatment kinds (Soffit, 5/10/15 cm panels), wall panels, and seat style types. `-> room.rs`
- `planner_sub.rs` [588L] — Room planner per-sub auto-alignment (full and fast modes), geometric sub delay, total DSP delay/AVR readouts, and auto-crossover search. `-> room.rs, score.rs, sub_config.rs, sum.rs`
- `planner_sub_tests.rs` [131L] — Unit tests for Room planner subwoofer auto-alignment, total DSP delay, multi-sub AVR distance, no-delay heatmaps, and Auto-place sub alignment. `-> room.rs, sub_config.rs`
- `preference.rs` [334L] — [auto] defines TargetCurve, PreferenceScore; fn harman, db_at, range_at, alignment_db `-> response.rs, window.rs`
- `ranking.rs` [229L] — [auto] defines NoiseSample, Candidate, Verdict; fn pooled_sigma, from_pair, from_repeats, rank `-> rng.rs`
- `resample.rs` [146L] — [auto] fn resample, fractional_impulse `<- analysis.rs, bass_breakdown_tests.rs, groupdelay.rs`
- `response.rs` [150L] — [auto] defines Spectrum; fn log_grid, window_ir, from_ir, from_power `-> calibration.rs, fft.rs, window.rs`
- `rng.rs` [37L] — [auto] defines Rng; fn new, next_u64, uniform, range `<- acoustics.rs, level.rs, ranking.rs`
- `room.rs` [2868L!] — [auto] defines Point3, SlopeWall, CutoutCorner; fn dist, len, is_constant_x, coord `-> modal2d.rs, modal_fem.rs, response.rs, score.rs, sum.rs`
- `score.rs` [373L] — [auto] defines EqPlan, EarlyReflections, TonalFit; fn bass_low_edge_hz, ringing_quality, roughness_quality, ramp `<- assess_system.rs, planner_bass.rs, planner_sub.rs`
- `seat_weights.rs` [297L] — Multi-seat bass averaging weights, presets (50/25/25%, etc.), proportional percentage editing, and weighted spread metrics. `-> planner.rs, room.rs`
- `sim.rs` [840L!] — [auto] defines SimSpeaker, SharedSubSim, SimRoom; fn ir_seconds_for, typical, with_roles, stereo_shared_sub `-> channels.rs, fft.rs, filters.rs, plan.rs, resample.rs, rng.rs`
- `stereo_sub.rs` [677L!] — [auto] defines StereoSubKind, SharedSubDetection, SeparateSubError; fn index, from_index, is_active, detect_shared_sub `-> analysis.rs, fft.rs, insights.rs, response.rs, sum.rs, timing.rs`
- `sub_config.rs` [283L] — Shared subwoofer crossover topology, per-sub delay/continuous-phase/gain tuning, custom Hz/phase parsing, and AVR/phase readouts. `<- assess_system.rs, crossover.rs, planner_bass.rs`
- `sum.rs` [509L] — Linkwitz-Riley crossover filtering, coherent channel summation, and +/-15 ms subwoofer delay/polarity/gain alignment. `-> analysis.rs, fft.rs, preference.rs, resample.rs, response.rs`
- `sweep.rs` [114L] — [auto] defines SweepSpec, Sweep; fn timing_chirp, synchronized, len, is_empty `-> window.rs`
- `timing.rs` [163L] — [auto] defines PeakEstimate; fn abs_argmax, analytic_envelope, parabolic_offset, refine_peak `-> fft.rs, resample.rs, window.rs`
- `treatment.rs` [496L] — Acoustic treatment physics (soffit bass traps and 5/10/15 cm porous panels), Morse-Ingard modal damping, 3D exposure, and smart wall/corner placement. `-> acoustics.rs, planner.rs, room.rs`
- `units.rs` [548L] — [auto] fn set_imperial, imperial, len, short `<- acoustics.rs`
- `window.rs` [48L] — [auto] fn fade_in, fade_out, tukey `<- level.rs, preference.rs, response.rs`

### `crates/sph-core/tests/`
- `end_to_end.rs` [460L] — [auto] fn run, place, report, recovers_relative_delay_and_clock_drift

### `scripts/`
- `build-wsl.ps1` [76L] — [auto] source module (<#)
- `build.ps1` [223L] — [auto] source module (<#)
- `release.ps1` [503L] — [auto] source module (<#)
