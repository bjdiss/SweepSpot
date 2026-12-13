# Changelog

All notable changes to **SweepSpot** are listed below in plain language, newest first.

---

## v0.1.7 — 2026-12-13

*Acoustic treatment, multi-seat bass weighting, and a docked Properties panel in the Room Planner.*

- **Acoustic treatment in the Room Planner**: Add corner bass traps (soffits) and 5 cm, 10 cm, or 15 cm acoustic wall panels directly to your room layout, and see how they smooth out booming bass, shorten room echo, and soften harsh wall reflections.
- **Live Bass plot in the Room Planner**: Inspect the combined bass curve at your seat alongside multi-seat spread, view all speakers and subwoofers layered together, or solo any individual speaker or sub right while planning.
- **Multi-seat bass weighting**: When planning for 3 or 5 listening seats, pick a preset or enter custom percentages for each seat so the placement score puts as much emphasis on the main seat as you want.
- **Docked Properties panel with multi-selection**: The floating popup over the floor plan is replaced by a dedicated scrollable Properties side panel. Select and edit several speakers, subwoofers, furniture pieces, or panels at once without blocking your view of the room, and toggle items on or off without losing your place.
- **Collapsible Room Planner sections**: Collapse control groups you aren't currently using to keep the workspace tidy.

---

## v0.1.6 — 2026-12-13

*Unified subwoofer tuning across the app and window button fixes.*

- **Consistent subwoofer controls everywhere**: Room Planner, Measure, and Bass Graphs now share the same subwoofer tuning panel — delay, level, polarity, and receiver distance/phase readouts work identically and stay in sync across the app.
- **Flexible crossover controls**: Enter any custom crossover frequency (30–200 Hz), turn on automatic crossover selection per position, or choose whether main speakers play full-range or are filtered at the crossover.
- **Measure-mode subwoofer cards & crossover suggestions**: Compare recommended crossover points at a glance and adjust each subwoofer's delay, polarity, and level interactively after measuring.
- **Fixed title-bar minimize and maximize buttons**: Minimizing and maximizing/restoring the window from the custom title bar now responds reliably on the first click.

---

## v0.1.5 — 2026-12-12

*New Bass Graphs breakdown, expanded Room Planner tools, and smoother Linux audio.*

- **New Bass Graphs view**: See how every speaker and subwoofer reinforces or cancels out in the bass for both measured rooms and planned layouts. Mute, solo, or tweak level, delay, and polarity live to see the effect right away.
- **Before-and-after difference plots**: Compare two placements directly to see where bass and overall response improved.
- **Expanded Room Planner & stereo tuning**: Improved room acoustics feedback, stereo setup tuning, and smoother linking between measurements and room layouts.
- **Simple math in measurement boxes**: Type quick calculations like `3.5 + 0.4` or `12 / 2` directly into room dimension and position fields.
- **Smoother Linux audio**: Improved audio responsiveness on Linux so test sweeps and live level meters run smoothly without long delays.

---

## v0.1.4 — 2026-12-12

*Release build reliability.*

- Behind-the-scenes packaging improvements to keep macOS release downloads building reliably. *(Version `v0.1.3` was skipped.)*

---

## v0.1.2 — 2026-12-11

*Public release and licensing.*

- Prepared SweepSpot for public release under the PolyForm Noncommercial 1.0.0 license.
- Added license details to the About dialog and bundled the license files inside Linux and macOS downloads.

---

## v0.1.1 — 2026-12-11

*Release packaging improvements.*

- Behind-the-scenes build and release automation updates (no changes to app features).

---

## v0.1.0 — 2026-12-11

*Initial release of SweepSpot.*

- **Interactive Room Planner**: Draw your room and drag speakers, subwoofers, furniture, rugs, and your seat — or start from stereo, 2.1, dual-sub, and 5.1 presets — with no microphone required.
- **Live acoustic heatmaps**: Explore where you will sit best, where a speaker sounds best, animated bass standing waves, and 3D room clarity including furniture shadows.
- **Guided USB microphone measurements**: Measure every speaker and subwoofer in a single sweep (from stereo up to 7.1+ surround), with automatic timing sync for USB mics like the miniDSP UMIK-1 and automatic music pause/resume while measuring.
- **Honest placement scores & receiver settings**: Compare positions with clear uncertainty ranges, catch hidden audio processing (like Dynamic EQ or automatic volume leveling) before it skews results, and get ready-to-enter receiver distances, delays, levels, and subwoofer polarity.
- **Built-in Demo Mode**: Try the full measurement and comparison workflow on a simulated room without needing a microphone.
