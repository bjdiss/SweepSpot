//! MCP workflow prompts guiding agents through complete acoustic calibration workflows.

use serde_json::{json, Value};

pub fn list_prompts() -> Value {
    json!({
        "prompts": [
            {
                "name": "calibrate-stereo-sub",
                "description": "End-to-end speaker + subwoofer measurement, crossover recommendation, sub alignment, Room EQ / FIR synthesis, DSP export, and verification sweep (adapts to any user hardware profile).",
                "arguments": [
                    { "name": "calibration_path", "description": "Path to microphone calibration .txt file", "required": false },
                    { "name": "export_format", "description": "Target DSP format: pipewire, camilladsp, equalizer_apo, minidsp, rew, fir_wav, or peq_summary", "required": false }
                ]
            },
            {
                "name": "configure-subwoofer",
                "description": "Actionable subwoofer setup checklist (crossover Hz, AVR speaker size/distance/delay, subwoofer plate-amp LPF/phase/gain knobs, and placement check) using measurements if available or the 3D Room Planner.",
                "arguments": [
                    { "name": "source", "description": "auto, measured, or planner", "required": false }
                ]
            },
            {
                "name": "optimize-room-placement",
                "description": "Load a .sphroom layout, analyze modal bass & 3D reflections, optimize speaker/sub/panel placement, evaluate practical candidate spots, and compare with real measurements.",
                "arguments": [
                    { "name": "room_path", "description": "Path to .sphroom or planner.json file", "required": false }
                ]
            },
            {
                "name": "design-mimo-art",
                "description": "Design and compare Auto PEQ, Mixed-Phase FIR, and MIMO Active Room Treatment (ART / CABS) filters for multi-speaker bass arrays and export to PipeWire convolver or CamillaDSP.",
                "arguments": [
                    { "name": "source", "description": "Source: measured or planner", "required": false }
                ]
            },
            {
                "name": "verify-pipewire-rig",
                "description": "Audit a Linux PipeWire crossover/filter-chain setup for gain staging, WirePlumber safety, live parameters, and closed-loop microphone verification.",
                "arguments": [
                    { "name": "node_name", "description": "PipeWire filter-chain sink node.name", "required": false }
                ]
            },
            {
                "name": "guided-speaker-walk",
                "description": "Interactive incremental single-speaker or subwoofer placement sweep series (e.g. moving left speaker step-by-step from front and side walls) with live SBIR/bass comparison after every move.",
                "arguments": [
                    { "name": "speaker", "description": "Which speaker/sub is being moved (e.g. left, right, sub)", "required": false },
                    { "name": "step_cm", "description": "Increment size in cm (e.g. 10 or 15)", "required": false }
                ]
            },
            {
                "name": "apply-eq-and-verify",
                "description": "Deploy solved SweepSpot EQ live into EqualizerAPO, PipeWire, or CamillaDSP via dsp_deploy, run a confirmation verification sweep, and compare Before vs After EQ.",
                "arguments": [
                    { "name": "target", "description": "DSP target: auto, equalizer_apo, pipewire, or camilladsp", "required": false }
                ]
            }
        ]
    })
}

pub fn get_prompt(name: &str, args: &Value) -> Result<Value, String> {
    let arg_str = |k: &str, def: &str| -> String {
        args.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).unwrap_or(def).to_string()
    };

    let (desc, text) = match name {
        "calibrate-stereo-sub" => {
            let cal = arg_str("calibration_path", "<ask user or auto-detect>");
            let fmt = arg_str("export_format", "pipewire");
            (
                "Guided end-to-end 2.1 speaker + subwoofer room calibration",
                format!(
                    "Execute a thorough, hardware-agnostic room calibration using SweepSpot MCP tools:\n\
                     1. Call `hardware_profile_manage` (action='get') to inspect the user's speakers, subwoofers, DSP capabilities, and PEQ/FIR limits (or ask the user to describe their rig and store it with action='set').\n\
                     2. Call `list_audio_devices` and `load_calibration` (calibration: {cal}).\n\
                     3. Call `check_mic_level` to confirm the mic is live, unclipped, and not silent.\n\
                     4. Optional preflight: run `run_signal_chain_check` on the reference main speaker to rule out hidden AGC/Dynamic EQ.\n\
                     5. Call `run_measurement` at safe level (-18 dBFS) across all active channels. Save the session via `session_manage`.\n\
                     6. Call `get_position_report`, `recommend_crossover`, `align_subwoofers`, and `analyze_bass_breakdown`.\n\
                     7. Compare `solve_eq` across modes supported by the hardware profile (`auto_peq`, `mso`, `mixed_phase`, `mimo_art`), respecting Toole-safe Schroeder ceiling and PEQ/FIR limits.\n\
                     8. Export the winning DSP chain with `export_eq` (format: {fmt}) and present clear before/after roughness, ringing decay, headroom, and hardware setup instructions."
                ),
            )
        }
        "configure-subwoofer" => {
            let src = arg_str("source", "auto");
            (
                "Actionable subwoofer crossover, delay/phase, plate-amp, and placement setup",
                format!(
                    "Answer 'how should I configure my subwoofer?' with concrete, hardware-ready settings (source: `{src}`):\n\
                     1. Check the user's hardware profile (`hardware_profile_manage` action='get') and live desktop room/session (`sync_desktop_app_state` action='inspect' / 'pull' if needed).\n\
                     2. Call `recommend_crossover(source='{src}')` and `align_subwoofers(source='{src}')` — both automatically use real measurements if a subwoofer was measured, or fall back seamlessly to the 3D Room Planner.\n\
                     3. Present the exact `hardware_setup_guide`: AVR/DSP speaker size & crossover Hz, AVR subwoofer distance (m & ft) / DSP delay (ms), subwoofer plate-amp LPF knob setting (Bypass/LFE vs Hz), 0°/180°/continuous phase setting, and volume trim (dB).\n\
                     4. If using planner predictions or if bass roughness is still high, offer to run `compute_room_heatmap(kind='speaker', speaker_index=...)` or `auto_place_layout(move_speakers=false, move_seat=false, move_subs=true)` to find an even smoother sub spot, and `sync_desktop_app_state(action='show_app', tab='planner')` to show it live."
                ),
            )
        }
        "optimize-room-placement" => {
            let room = arg_str("room_path", "<load existing .sphroom or create preset>");
            (
                "3D room placement optimization and acoustic treatment workflow",
                format!(
                    "Optimize physical speaker, subwoofer, listening seat, and panel placement:\n\
                     1. Load the room with `room_layout_manage` (action='load', path='{room}', live_reload=true) or `sync_desktop_app_state(action='load_file', path='{room}')` to also display it live in SweepSpot, or configure dimensions/furniture.\n\
                     2. Run `analyze_room_layout` with `include_3d_acoustics=true` to inspect modal bass, SBIR boundaries, early reflections, RT60, and tips.\n\
                     3. Use `compute_room_heatmap` (speaker/seat/frequency/clarity) and `evaluate_candidate_positions` to test practical spots that fit around furniture.\n\
                     4. Run `auto_place_layout` (respecting pinned items and usable-room rules) and inspect `apply_planner_tip` payoffs.\n\
                     5. If real measurements exist, run `fit_room_from_measurement` to calibrate the planner to the true room, then compare measured positions with `compare_positions`."
                ),
            )
        }
        "design-mimo-art" => {
            let source = arg_str("source", "measured");
            (
                "MIMO Active Room Treatment (ART) & Mixed-Phase FIR design comparison",
                format!(
                    "Design and benchmark multi-speaker active bass control on `{source}` data:\n\
                     1. Run `solve_eq` with mode='auto_peq' (baseline IIR).\n\
                     2. Run `solve_eq` with mode='mixed_phase' (IIR + regularized excess-phase FIR).\n\
                     3. Run `solve_eq` with mode='mimo_art' (cooperating speakers/subs active modal decay cancellation).\n\
                     4. Compare roughness_before/after, msv_before/after, fazenda_ratio_before/after, worst_ring decay ms, ISO T20/C50, preamp headroom, and per-speaker support contributions.\n\
                     5. Export the best candidate via `export_eq` (`pipewire` with `builtin:convolver` or `camilladsp`)."
                ),
            )
        }
        "verify-pipewire-rig" => {
            let node = arg_str("node_name", "sweepspot_dsp");
            (
                "Linux PipeWire filter-chain audit & live verification",
                format!(
                    "Audit and verify the live PipeWire DSP rig (node: {node}):\n\
                     1. Call `pipewire_control` with action='list_sinks_and_sources' to inspect physical DACs, combine bridges, and filter-chain sinks.\n\
                     2. Call `pipewire_control` with action='check_gain_staging' to verify physical DACs and combine bridges are at 100% (0 dB).\n\
                     3. Call `pipewire_control` with action='inspect_filter_node' for `{node}` to check live crossover, delays, gains, and PEQ bands.\n\
                     4. Run a verification `run_measurement` sweep and inspect `get_position_report` to verify measured in-room flatness."
                ),
            )
        }
        "guided-speaker-walk" => {
            let speaker = arg_str("speaker", "left");
            let step = arg_str("step_cm", "10");
            (
                "Interactive incremental single-speaker placement walk",
                format!(
                    "Guide the user through an incremental placement walk for `{speaker}` (step ~{step} cm):\n\
                     1. If the user configured their room in SweepSpot, call `sync_desktop_app_state(action='pull')` to load their exact room layout, audio devices, and calibration.\n\
                     2. Confirm the output channel for `{speaker}` and ask the user for their starting front-wall and side-wall distances.\n\
                     3. For each step, WAIT until the user says they are ready before firing a sweep. Call `run_measurement` with `channels=[ch]` (or `mode='single_anchored'` with an unmoved anchor channel for exact distance tracking), descriptive `position_name` (e.g. '{speaker}: front 40cm, side 60cm'), `note`, and `planner_move`.\n\
                     4. After each sweep, call `compare_positions` and report the per-speaker bass roughness, worst SBIR dip frequency/depth, overall score delta, and statistical significance (`verdict`/`sigma`) vs the baseline and current leader.\n\
                     5. Recommend the next move direction/increment or confirm when the user has found the sweet spot, then offer `sync_desktop_app_state(action='push')` so the winning coordinates and sweeps live-reload straight into the running SweepSpot window."
                ),
            )
        }
        "apply-eq-and-verify" => {
            let target = arg_str("target", "auto");
            (
                "Deploy solved EQ live and run closed-loop confirmation sweep",
                format!(
                    "Deploy the solved SweepSpot EQ live (target: `{target}`) and confirm the in-room improvement with a verification sweep:\n\
                     1. Confirm a solved EQ is active (`sweepspot://eq/current`) or run `solve_eq` respecting `hardware_profile_manage` limits.\n\
                     2. Call `dsp_deploy(action='apply', target='{target}')` to write the EQ atomically with backup and activate it.\n\
                     3. Wait briefly for the DSP host to reload (~400 ms for EqualizerAPO; reload PipeWire/CamillaDSP if requested).\n\
                     4. Ask the user to confirm the mic is in the same seat, then call `run_measurement(position_name='After EQ verification', note='Verified with live EQ active')`.\n\
                     5. Call `compare_positions` comparing the pre-EQ baseline vs 'After EQ verification' and report measured before/after bass roughness, dip/peak reduction, ringing, and overall score. Offer `dsp_deploy(action='bypass')` for instant A/B listening or rollback."
                ),
            )
        }
        _ => return Err(format!("unknown prompt: {name}")),
    };

    Ok(json!({
        "description": desc,
        "messages": [{
            "role": "user",
            "content": {
                "type": "text",
                "text": text
            }
        }]
    }))
}
