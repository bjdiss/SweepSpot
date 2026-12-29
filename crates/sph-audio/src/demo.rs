//! Demo devices: "play" the program into a physically simulated listening room.
//!
//! The room persists between runs like a real one: a speaker only moves when the app says the
//! user moved it ([`move_speakers`]), and the mic only moves between listening-area points
//! ([`set_mic_offset`]). So the whole workflow — compare positions, repeat a take, hold one
//! speaker and move another, measure the listening area, align a subwoofer — behaves as it
//! would at home, and the app can show the true geometry ([`geometry`]) for the room view.

use crate::devices::{demo_channels, DEMO_RATE, DEMO_STEREO_SUB_ID, DEMO_SURROUND_CHANNELS};
use crate::engine::{Capture, RunOptions};
use crate::AudioError;
use sph_core::channels::default_role;
use sph_core::plan::Program;
use sph_core::rng::Rng;
use sph_core::room::{Geometry, Point3};
use sph_core::sim::{simulate_recording, SharedSubSim, SimRoom};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

struct Scene {
    room: SimRoom,
    shared_sub: SharedSubSim,
    seat: Point3,
    runs: u64,
    rng: Rng,
}

static SCENE: Mutex<Option<Scene>> = Mutex::new(None);

fn with_scene<T>(f: impl FnOnce(&mut Scene) -> T) -> T {
    let mut guard = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    let scene = guard.get_or_insert_with(|| new_scene(0xD3E0_0001));
    f(scene)
}

fn new_scene(seed: u64) -> Scene {
    let n = DEMO_SURROUND_CHANNELS as usize;
    let roles: Vec<_> = (0..n).map(|ch| default_role(ch, n)).collect();
    let room = SimRoom::with_roles(&roles, seed);
    let shared_sub = SimRoom::stereo_shared_sub(seed).shared_sub.expect("shared sub");
    Scene { seat: room.mic, room, shared_sub, runs: 0, rng: Rng::new(seed ^ 0xA5A5) }
}

/// Serializable snapshot of the simulated demo room for cross-process MCP <-> GUI sync.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DemoSceneSnapshot {
    pub room: SimRoom,
    pub shared_sub: SharedSubSim,
    pub seat: Point3,
}

/// Export the current simulated demo room state so another process can mirror it identically.
pub fn export_snapshot() -> DemoSceneSnapshot {
    with_scene(|s| DemoSceneSnapshot { room: s.room.clone(), shared_sub: s.shared_sub.clone(), seat: s.seat })
}

/// Replace the simulated demo room state with a snapshot exported from another process.
pub fn import_snapshot(snap: DemoSceneSnapshot) {
    let mut guard = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_mut() {
        Some(s) => {
            s.room = snap.room;
            s.shared_sub = snap.shared_sub;
            s.seat = snap.seat;
        }
        None => {
            *guard = Some(Scene {
                seat: snap.seat,
                room: snap.room,
                shared_sub: snap.shared_sub,
                runs: 0,
                rng: Rng::new(0xD3E0_0001 ^ 0xA5A5),
            });
        }
    }
}

/// Start over with a freshly laid-out room.
pub fn reset(seed: u64) {
    let mut guard = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(new_scene(seed));
}

/// Mute or unmute the shared subwoofer of [`DEMO_STEREO_SUB_ID`] (used during two-pass stereo 2.1).
pub fn set_shared_sub_muted(muted: bool) {
    with_scene(|s| {
        s.shared_sub.muted = muted;
    });
}

/// The user moved these speakers: give each a random 10–40 cm step.
pub fn move_speakers(channels: &[usize]) {
    with_scene(|s| {
        for &ch in channels {
            let mut rng = s.rng.clone();
            s.room.nudge(ch, &mut rng);
            if ch == 2 {
                let dims = s.room.dims;
                let r = rng.range(0.10, 0.40);
                let a = rng.range(0.0, 2.0 * PI);
                let p = s.shared_sub.speaker.pos;
                s.shared_sub.speaker.pos = dims.clamp(Point3::new(p.x + r * a.cos(), p.y + r * a.sin(), p.z), 0.2);
            }
            s.rng = rng;
        }
    });
}

/// Put the mic `dx` to the right and `dy` behind the seat (listening-area points).
pub fn set_mic_offset(dx: f64, dy: f64) {
    with_scene(|s| {
        s.room.mic = s.room.dims.clamp(Point3 { x: s.seat.x + dx, y: s.seat.y + dy, z: s.seat.z }, 0.1);
    });
}

/// Move one demo speaker to an explicit position (clamped inside the room walls).
/// Channel 2 also updates the shared subwoofer used by [`DEMO_STEREO_SUB_ID`].
pub fn set_speaker_pos(channel: usize, pos: Point3) -> Result<Point3, String> {
    with_scene(|s| {
        let len = s.room.speakers.len();
        let sp = s
            .room
            .speakers
            .get_mut(channel)
            .ok_or_else(|| format!("demo channel {channel} out of range (0..{len})"))?;
        let clamped = s.room.dims.clamp(pos, 0.15);
        sp.pos = clamped;
        if !sp.sub {
            sp.aim = s.seat;
        }
        if channel == 2 {
            s.shared_sub.speaker.pos = clamped;
        }
        Ok(clamped)
    })
}

/// Shift one demo speaker deterministically by `(dx, dy, dz)` meters (clamped inside the room).
/// Channel 2 also shifts the shared subwoofer used by [`DEMO_STEREO_SUB_ID`].
pub fn move_speaker_by(channel: usize, dx: f64, dy: f64, dz: f64) -> Result<Point3, String> {
    with_scene(|s| {
        let len = s.room.speakers.len();
        let sp = s
            .room
            .speakers
            .get_mut(channel)
            .ok_or_else(|| format!("demo channel {channel} out of range (0..{len})"))?;
        let next = Point3::new(sp.pos.x + dx, sp.pos.y + dy, sp.pos.z + dz);
        let clamped = s.room.dims.clamp(next, 0.15);
        sp.pos = clamped;
        if !sp.sub {
            sp.aim = s.seat;
        }
        if channel == 2 {
            let sub_p = s.shared_sub.speaker.pos;
            s.shared_sub.speaker.pos = s.room.dims.clamp(Point3::new(sub_p.x + dx, sub_p.y + dy, sub_p.z + dz), 0.15);
        }
        Ok(clamped)
    })
}

/// Synchronize the simulated demo room from a 3D Room Planner [`sph_core::planner::Layout`].
/// Preserves L/R mains at channels 0/1 and pads remaining channels up to 6 so every built-in
/// demo device (`demo:simulated`, `demo:simulated-2.1-shared`, `demo:simulated-5.1`) stays valid.
pub fn set_room_from_layout(layout: &sph_core::planner::Layout) -> Geometry {
    use sph_core::channels::Role;
    use sph_core::sim::SimSpeaker;

    let n = DEMO_SURROUND_CHANNELS as usize;
    let default_roles: Vec<Role> = (0..n).map(|ch| default_role(ch, n)).collect();
    let mut room = SimRoom::with_roles(&default_roles, 0xD3E0_0001);
    room.dims = layout.room;
    room.mic = layout.room.clamp(layout.seat, 0.1);
    let eff = sph_core::planner::effective_rt60_s(layout);
    room.rt60_lf_s = (eff * 1.15).clamp(0.15, 2.0);
    room.rt60_hf_s = (eff * 0.85).clamp(0.12, 1.8);

    let active: Vec<_> = layout.speakers.iter().filter(|sp| !sp.disabled).collect();
    let mut first_sub_pos: Option<Point3> = None;
    let mut assigned = vec![false; n];
    let mut leftovers = Vec::new();

    for sp in active {
        if sp.role.is_sub() && first_sub_pos.is_none() {
            first_sub_pos = Some(room.dims.clamp(sp.pos, 0.15));
        }
        let target = default_roles.iter().enumerate().position(|(i, r)| !assigned[i] && *r == sp.role);
        if let Some(ch) = target {
            assigned[ch] = true;
            let is_sub = sp.role.is_sub();
            room.speakers[ch] = SimSpeaker {
                pos: room.dims.clamp(sp.pos, 0.15),
                aim: room.mic,
                gain_db: 0.0,
                low_cut_hz: if is_sub { 22.0 } else { 48.0 },
                sub: is_sub,
            };
        } else {
            leftovers.push(sp);
        }
    }
    for sp in leftovers {
        if let Some(ch) = assigned.iter().position(|&used| !used) {
            assigned[ch] = true;
            let is_sub = sp.role.is_sub();
            room.speakers[ch] = SimSpeaker {
                pos: room.dims.clamp(sp.pos, 0.15),
                aim: room.mic,
                gain_db: 0.0,
                low_cut_hz: if is_sub { 22.0 } else { 48.0 },
                sub: is_sub,
            };
        }
    }
    for (ch, sp) in room.speakers.iter_mut().enumerate() {
        if !assigned[ch] {
            sp.pos = room.dims.clamp(sp.pos, 0.15);
            sp.aim = room.mic;
        }
    }

    let mut shared_sub = SimRoom::stereo_shared_sub(0xD3E0_0001).shared_sub.expect("shared sub");
    shared_sub.speaker.pos = first_sub_pos.unwrap_or_else(|| room.dims.clamp(shared_sub.speaker.pos, 0.15));
    shared_sub.speaker.aim = room.mic;
    shared_sub.crossover_hz = layout.crossover_hz.clamp(40.0, 150.0);

    let mut guard = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    let geom = room.geometry();
    *guard = Some(Scene { seat: room.mic, room, shared_sub, runs: 0, rng: Rng::new(0xD3E0_0001 ^ 0xA5A5) });
    geom
}

/// The simulated room's true geometry (seat = the main listening position).
pub fn geometry() -> Geometry {
    with_scene(|s| {
        let mut g = s.room.geometry();
        g.listener = s.seat;
        g
    })
}

/// The simulated room's true geometry for a specific demo output device.
pub fn geometry_for(output_id: &str) -> Geometry {
    if output_id == DEMO_STEREO_SUB_ID {
        with_scene(|s| {
            let mut speakers = BTreeMap::new();
            for (i, sp) in s.room.speakers.iter().take(2).enumerate() {
                speakers.insert(i, sp.pos);
            }
            speakers.insert(2, s.shared_sub.speaker.pos);
            Geometry { room: s.room.dims, listener: s.seat, speakers }
        })
    } else {
        let ch = demo_channels(output_id) as usize;
        let mut g = geometry();
        g.speakers.retain(|&k, _| k < ch);
        g
    }
}

pub(crate) fn run(
    program: &Program,
    output_id: &str,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
    options: &RunOptions,
) -> Result<Capture, AudioError> {
    if program.fs != DEMO_RATE {
        return Err(AudioError::Backend(format!("demo device runs at {DEMO_RATE} Hz")));
    }
    let channels = demo_channels(output_id) as usize;
    if let Some(max) = program.max_channel() {
        if max >= channels {
            return Err(AudioError::NotEnoughChannels { requested: max + 1, available: channels });
        }
    }
    let room = with_scene(|s| {
        s.runs += 1;
        let mut room = s.room.clone();
        room.speakers.truncate(channels);
        if output_id == DEMO_STEREO_SUB_ID {
            room.shared_sub = Some(s.shared_sub.clone());
        }
        // Every run has its own noise, latency and clock drift, like real hardware.
        let mut rng = Rng::new(0x5EED_0000 + s.runs);
        room.seed = s.runs;
        room.latency_s = rng.range(0.06, 0.25);
        room.drift_ppm = rng.range(-80.0, 80.0);
        room
    });

    let samples = simulate_recording(program, &room);

    // Pace playback so the UI flow (progress bar, level meter) looks like a real measurement:
    // real time for the level check, compressed for sweeps.
    let total_s = samples.len() as f64 / room.input_rate;
    let wall_s = if options.demo_realtime { total_s } else { (program.duration_s() / 6.0).clamp(0.5, 2.5) };
    let steps = ((wall_s / 0.03).ceil() as usize).max(1);
    let step = Duration::from_secs_f64(wall_s / steps as f64);
    let chunk = samples.len().div_ceil(steps);
    for (i, block) in samples.chunks(chunk.max(1)).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(AudioError::Cancelled);
        }
        if let Some(m) = &options.meter {
            // Meter only a slice per step when compressed, so the bar still moves naturally.
            let take =
                if options.demo_realtime { block.len() } else { block.len().min((room.input_rate * 0.03) as usize) };
            m.feed(block[..take].iter().copied(), room.input_rate);
        }
        progress((i + 1) as f32 / steps as f32 * 0.95);
        std::thread::sleep(step);
    }
    progress(1.0);
    Ok(Capture { samples, input_rate: room.input_rate, xruns: 0, overflowed: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{DEMO_ID, DEMO_SURROUND_ID};
    use sph_core::planner::{Layout, LayoutPreset};
    use sph_core::room::RoomDims;

    #[test]
    fn geometry_for_matches_demo_output_channel_count() {
        assert_eq!(geometry_for(DEMO_ID).speakers.len(), 2);
        assert_eq!(geometry_for(DEMO_STEREO_SUB_ID).speakers.len(), 3);
        assert_eq!(geometry_for(DEMO_SURROUND_ID).speakers.len(), 6);
    }

    #[test]
    fn deterministic_speaker_pos_move_and_layout_sync() {
        reset(4242);
        let target = Point3::new(1.1, 1.4, 1.0);
        let placed = set_speaker_pos(0, target).unwrap();
        assert!((placed.x - 1.1).abs() < 1e-6 && (placed.y - 1.4).abs() < 1e-6);

        let moved = move_speaker_by(0, 0.2, 0.3, 0.0).unwrap();
        assert!((moved.x - 1.3).abs() < 1e-6 && (moved.y - 1.7).abs() < 1e-6);

        let sub_pos = set_speaker_pos(2, Point3::new(0.8, 0.6, 0.35)).unwrap();
        assert!((geometry_for(DEMO_STEREO_SUB_ID).speakers[&2].x - sub_pos.x).abs() < 1e-6);

        assert!(set_speaker_pos(99, target).is_err());
        assert!(move_speaker_by(99, 0.1, 0.0, 0.0).is_err());

        let layout = Layout::preset(RoomDims::new(5.2, 6.4, 2.8), LayoutPreset::StereoSub);
        let g = set_room_from_layout(&layout);
        assert!((g.room.width - 5.2).abs() < 1e-6);
        assert!((g.room.length - 6.4).abs() < 1e-6);
        assert!((g.room.height - 2.8).abs() < 1e-6);
        assert_eq!(geometry_for(DEMO_ID).speakers.len(), 2);
        assert_eq!(geometry_for(DEMO_STEREO_SUB_ID).speakers.len(), 3);
        assert_eq!(geometry_for(DEMO_SURROUND_ID).speakers.len(), 6);
    }

    #[test]
    fn snapshot_export_import_roundtrips_room_state() {
        reset(999);
        set_speaker_pos(0, Point3::new(1.05, 1.35, 1.0)).unwrap();
        set_mic_offset(0.25, -0.15);
        set_shared_sub_muted(true);
        let snap = export_snapshot();
        let json = serde_json::to_string(&snap).unwrap();

        reset(111);
        let decoded: DemoSceneSnapshot = serde_json::from_str(&json).unwrap();
        import_snapshot(decoded);
        let restored = export_snapshot();
        assert!((restored.room.speakers[0].pos.x - 1.05).abs() < 1e-6);
        assert!((restored.room.mic.x - (restored.seat.x + 0.25)).abs() < 1e-6);
        assert!((restored.room.mic.y - (restored.seat.y - 0.15)).abs() < 1e-6);
        assert!(restored.shared_sub.muted);
    }
}
