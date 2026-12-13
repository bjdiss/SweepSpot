# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.8] - 2026-12-13

### Added

- Interactive cursor probe on the Bass-at-seat, Bass Graphs, and delta plots that snaps to curves and reads out frequency and level.
- Simulation cost indicator in the Room Planner showing how heavy the current layout is for the live 3D and bass simulation.
- Continuous subwoofer phase control (0–360°) alongside delay and level, replacing the polarity-only toggle.

### Changed

- Reworked the Room Planner bass panel, subwoofer controls, and Properties panel for clearer and more consistent tuning.
- Refactored the subwoofer optimization model with expanded test coverage.

## [0.1.7] - 2026-12-13

### Added

- Acoustic treatment in the Room Planner: place corner soffit bass traps and 5 cm, 10 cm, or 15 cm porous wall panels directly on the floor plan, with modal bass damping and 3D room acoustics integration.
- Live Bass-at-seat plot in the Room Planner showing the combined seat response, multi-seat spread, overlaid per-speaker and per-subwoofer curves, and individual component soloing.
- Multi-seat bass weighting presets and custom per-seat percentage controls for 3-seat and 5-seat listening areas.
- Collapsible control sections in the Room Planner to fold unused groups out of the way.

### Changed

- Replaced the floating selection popup over the Room Planner floor plan with a docked, scrollable Properties side panel supporting multi-selection across speakers, subwoofers, furniture, and acoustic treatment without obstructing the room view.

## [0.1.6] - 2026-12-13

### Added

- Flexible crossover controls supporting custom frequencies (30–200 Hz), automatic per-position crossover selection, and choosing between full-range or high-passed main speakers.
- Measure-mode subwoofer cards with crossover recommendations and interactive per-subwoofer delay, polarity, and level tuning after measuring.

### Changed

- Unified subwoofer tuning across Room Planner, Measure, and Bass Graphs so delay, level, polarity, and receiver distance and phase readouts work identically and stay in sync.

### Fixed

- Fixed the custom title bar's minimize and maximize/restore buttons so they respond reliably on the first click.

## [0.1.5] - 2026-12-12

### Added

- Bass Graphs view breaking down per-speaker and per-subwoofer bass summation, interference, and phase for both measured takes and Room Planner layouts, with live mute, solo, gain, delay, and polarity controls.
- Before-and-after difference (delta) plots comparing two placements directly.
- Inline arithmetic expression support (such as `3.5 + 0.4` or `12 / 2`) in room dimension and position fields.

### Changed

- Expanded Room Planner acoustics feedback, stereo tuning, and linking between measurements and room layouts.

### Fixed

- Requested lower-latency (~21 ms) audio buffers on Linux with fallback to the default buffer size so test sweeps and live level meters stay responsive on PulseAudio and PipeWire.

## [0.1.4] - 2026-12-12

### Changed

- Hardened CI and release workflows against macOS runner provisioning flakes so release downloads build reliably. (Version `0.1.3` was skipped.)

## [0.1.2] - 2026-12-11

### Added

- PolyForm Noncommercial 1.0.0 license (`LICENSE.md` and `NOTICE`), displayed in the About dialog and bundled in Linux and macOS release archives.

### Changed

- Prepared the repository for public release, updated the documented MSRV to Rust 1.96, and clarified README badges and roadmap wording.

## [0.1.1] - 2026-12-11

### Changed

- Streamlined CI caching and added the automated release workflow and `scripts/release.ps1` helper (no changes to application features).

## [0.1.0] - 2026-12-11

Initial release.

### Added

- Interactive Room Planner for drawing rooms and positioning speakers, subwoofers, furniture, rugs, and the listening seat, with stereo, 2.1, dual-sub, and 5.1 presets and no microphone required.
- Live acoustic heatmaps for best seat, best speaker spot, animated bass standing waves, and 3D room clarity (C50) including furniture shadows.
- Synchronized log-sweep USB microphone measurements across stereo through 7.1+ surround systems with acoustic timing sync, clock-drift correction for USB mics such as the miniDSP UMIK-1, and automatic media-player pause/resume.
- Placement scoring with uncertainty ranges, tie detection, signal-chain checks for hidden processing (such as Dynamic EQ or automatic volume leveling), and receiver-ready distance, delay, level, and subwoofer polarity settings.
- Built-in Demo Mode (`--demo`) simulating a room so the measurement and comparison workflow can be used without hardware.
