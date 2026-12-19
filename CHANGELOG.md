# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Wall panel height above the floor**: set how high a 5/10/15 cm wall panel hangs with the new Above floor field, or centre it on the listening seat's ear height in one click; reflections, absorption, and the 3D/Side views follow. A panel moved under a lower part of the ceiling hangs lower there and is back at the height that was set when it is moved away again.
- **Named panel types**: type in the absorption coefficients from a panel's test report (third-octave values from 50 Hz to 5 kHz) as a named panel type in the new panel-type editor and give it to any wall panel or soffit with the Panel type chooser on its Properties card; bass-mode damping, reverberation, reflections, and the absorption list then use those values, and editing a type updates every piece that uses it. The reflection markers of the Plan view follow the type as well: the level of a reflection that such a panel takes is worked out from the type's values, as in the acoustic simulation, and its marker shows as treated only if the panel absorbs, on average from 500 Hz up, at least as much as a rug does; where one piece covers the wall at the reflection and another panel stands in the path beside it, the piece over the reflection decides, the one a click removes. Under a panel that absorbs less the marker stays untreated and its tooltip says that a panel covers it but absorbs little there; a click still removes that panel, and neither the tips nor a newly added panel put a second one on the same spot. The same holds for ceiling panels, and the built-in 5/10/15 cm panels treat a reflection as before. A room file in which a panel type's number or name, a piece's panel type, one of a type's values, an entry of the list of panel types, or that list itself is not written as expected still opens: that type, name or value is left out and the rest of the room is kept.
- **Air gap behind a wall panel**: stand a 5/10/15 cm wall panel off its wall with the new Air gap field on its Properties card (up to 30 cm); the gap moves the panel's bass absorption lower in frequency, for the built-in panels and for named panel types alike, and bass-mode damping, reverberation, the absorption list, and the Plan, Side and 3D views follow. Dragged on the plan, such a panel stays under the pointer where it is drawn: along its wall, off the wall, and back onto it. Brought nearer to a wall than its air gap, it goes onto that wall and stands the gap off it, so it cannot be left standing free closer to the wall than its gap.
- **Ceiling panels**: hang a 5/10/15 cm panel under the ceiling, flush or lowered by an air gap, from the new Ceiling panel entry of the treatment picker; the plan marks each main speaker's ceiling first-reflection point whenever reflections are shown, and a click on a marker adds a 10 cm ceiling panel there (beside a ceiling panel already there, not over it, where there is room) or removes the one covering it. Bass-mode damping, reverberation, the absorption list, line of sight, and the Plan, Side and 3D views follow, and named panel types work on ceiling panels too.
- **Floor covering**: say what covers the whole floor with the new Floor chooser in the room settings (hard floor, thin carpet, carpet, or carpet on underlay); reverberation, clarity, the absorption list, and the floor reflection follow, a rug lying on a carpet never absorbs less than the carpet under it, the bass prediction is unchanged, and the 3D view draws a carpeted floor as carpet. With a carpet chosen, a note under the chooser says that Room sound already includes typical furnishings and to choose a livelier Room sound if it was set with this carpet in the room.
- **Ceiling panel thickness and ceiling clouds**: give a ceiling panel any thickness from 2 to 30 cm (0.8″ to 11.8″) with the new Thickness field on its Properties card; thicknesses other than 5/10/15 cm continue the built-in absorption curves (an estimate, not a measured value), and a named panel type still sets the absorption when one is assigned. Thickness and air gap (of wall panels too) are shown and typed as small lengths (for example 0.125″, 1 1/2 in or 2.5 cm); a number typed without a unit is inches, or centimetres in metric. Several ceiling panels can be selected (drag a box, Ctrl+click, or Select all ceiling panels in the Acoustic treatment section), moved by dragging one of them, edited on one card (thickness, air gap, panel type), disabled or deleted together, and laid out as an even grid with Arrange as grid.
- **Reflections off the face of a panel**: where a wall panel or a ceiling panel takes a first reflection, the Plan view now puts its marker and path on the panel's front face or underside (with any air gap), where the acoustic simulation and the Side and 3D views have it, and its delay and level are those of that shorter path; in the Side and 3D views a reflection off a panel mounted on a wall is shown with the walls. A click on a marker still adds a panel or removes the one that treats it; a panel that the sound passes through on its way to or from the wall or the ceiling beside it treats the reflection too, and is the one the click removes.
- **Group card for several objects**: select two or more room objects of any kind (drag a box or Ctrl+click) and the Properties panel shows one card for all of them: disable or enable them, remove them, and drag any one or press the arrow keys to move them together; they stop together where the first of them reaches a wall. Dragging any selected item, or pressing the arrow keys, moves everything selected, the seat and speakers too: the seat and the speakers are kept inside the room as when they are moved alone, an item with a locked axis stays on it, a pinned seat or speaker stays where it is unless it is the one dragged, and with Mirror L/R on a left and right speaker that are both selected move by the same step (with only one of them selected the other follows mirrored, as before). The live map follows such a drag, and one drag is one undo step. The card also offers the settings every selected object has (air gap, panel type, thickness, width, depth or length, height), each showing the shared value or "mixed"; a value typed there goes to all of them, each within its own limits, and a wall panel stays on its wall when its size changes. Wall panels on walls of different directions (a side wall and the front wall) share no width or depth. The single cards are folded under the group card until "Show the N single cards" is clicked. With the seat or a speaker in the selection there is no group card, and a note says so and that the selected items still move together.
- **Backup of the saved room**: the Room planner keeps one backup of the saved room, `planner.backup.json`, copied at each start from the file that loaded; when the room cannot be read at start, that backup is also kept as `planner.earlier.json`, which Import can open.

### Changed

- **Panning the floor plan**: right-drag now moves the Plan view from anywhere on it, including over items, as in the 3D and Side views; a right-click that does not move still opens the item's menu. Middle-drag and Alt-drag also pan when started over an item, and a hint above the zoom controls shows while part of the room is out of view.
- **Speaker layout chips keep the room**: choosing Stereo, Stereo + sub, Stereo + 2 subs or 5.1 now changes only the speakers. The seat, furniture and treatment stay, speakers both layouts share stay where they are, new ones are placed relative to the seat and the main pair, and speakers taken away are remembered (also after a restart), so switching back restores them as they were. What was selected stays selected (a speaker taken away drops out of the selection). Choosing the layout already in use changes nothing.
- **Reset and Import ask first**: Reset and Import in the Room planner ask first when the room holds objects or wall panels, or a changed room, speakers or seat, and say what will be removed or replaced; a default room is still reset or replaced at once.
- **Note after deleting several items**: deleting several selected items at once shows how many were deleted and that Ctrl+Z brings them back.
- **Steadier reverberation and clarity figures**: a change that only makes a surface scatter sound differently (a rug, a piece of furniture) no longer moves the simulated reverberation time, clarity and echogram by as much as a fresh random run would. Each simulated ray now draws its own random numbers, so only the rays that meet the changed surface take a new path. Laying a rug in a bare box room, which absorbs what the floor absorbs at 125 Hz, moved the 125 Hz reverberation time about half as much from one random seed to the next as before. The figures of an unchanged room differ slightly from earlier versions, by no more than they differed between two random seeds before.

### Fixed

- **Unreadable room file kept**: a saved room that cannot be read when the app starts is no longer overwritten by the next save. It is kept as `planner.unreadable.json` (numbered when that exists), the default room opens, and a message says so and where the copy is, in whichever mode the app opens.

## [0.2.0] - 2026-12-15

### Added

- **3D and Side views in the Room Planner** (on GPU/wgpu systems): switch between Plan, 3D, and Side views to inspect your room from any angle, drag speakers, subwoofers, furniture, and seating in 3D, and adjust speaker or listening height directly in Side view.
- **Map projection, 3D standing waves, and reflection inspection**: project the active Best Seat, Speaker Spot, Standing Waves, or Clarity map onto the 3D floor or Side vertical cross-section, view animated standing waves across the full 3D room volume, and inspect individual reflection paths directly from the Acoustics panel.
- **Doors, windows, and bay windows**:
  - Model open or closed, single or double doors on any wall (including corner placement and doorway acoustic leakage).
  - Add glazed windows with optional drapes on any wall, included in both bass absorption and mid/high reflections.
  - Add bay windows on one or more walls with configurable opening, front pane, depth, offset, glazing, and drapes (including flat bay ceilings under sloped roofs).
- **Multi-wall notches**: add and adjust independent wall notches/alcoves on multiple walls alongside standard L-shaped and U-shaped rooms.
- **Speaker toe-in and subwoofer orientation controls**: set custom toe-in angles (or auto-aim at the seat) for main speakers, and choose which wall a subwoofer's driver faces with wall-clearance warnings and acoustic loading modeled automatically.
- **Subwoofer delay toggle**: turn time delay on or off during subwoofer alignment for systems that only offer phase/polarity and level controls, kept in sync across Room Planner and Bass Graphs.
- **Keyboard shortcuts overlay**: quick in-app reference of planner and view shortcuts.

### Changed

- **Faster room-mode solver and non-blocking room edits**: sped up room-mode calculations by 2×–4.5× for L/U-shaped rooms, bay windows, and sloped/attic ceilings, moved mode solves onto a background worker thread with shared deduplicated caching so changing room shapes no longer freezes the window, and added smooth visual-only wall/cutout resize previews.
- **Smoother dragging and background responsiveness**: added modal kernel caching, throttled fast live-drag bass analysis, in-place UI updates, incremental manual subwoofer tuning in Bass Graphs, background settings saving, and CPU core/priority budgeting so heatmaps and 3D simulations stay responsive alongside audio and OS file dialogs.
- **Cleaner Room Planner and Measure layout**: floated the Plan/3D/Side view controls beside the canvas tools for more floor-plan space, added clearer relative placement map labels, and showed tied measurement results without a winner's crown.

### Fixed

- Show acoustic treatment and furniture sizes in the selected length units (metric or imperial) consistently across cards and input fields.
- Keep speaker cabinets and seating the same physical size when dragging vertically in Side view.
- Refresh reflection paths after moving the listening seat and recalculate maps after speaker or seat height changes.
- Guard native file dialogs so concurrent dialogs cannot open over each other and saved files always receive the expected extension.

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
