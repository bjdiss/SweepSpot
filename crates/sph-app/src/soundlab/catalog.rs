//! Metadata & theme palette for the 40 interactive labs in the Sound lab tab.

use slint::Color;

pub const LAB_COUNT: usize = 40;
pub const SPEED_OF_SOUND: f64 = 343.0;

/// Stage, sum-ribbon, and chart SVG viewbox dimensions (matched in `soundlab_view.slint`).
pub const STAGE_W: f64 = 760.0;
pub const STAGE_H: f64 = 440.0;
pub const MINI_W: f64 = 440.0;
pub const MINI_H: f64 = 120.0;

/// Theme-aware palette shared by every lab so all 40 lock into one SweepSpot visual style.
#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: (u8, u8, u8),
    pub mirror_bg: (u8, u8, u8),
    pub blue: Color,
    pub red: Color,
    pub violet: Color,
    pub green: Color,
    pub amber: Color,
    pub wall: Color,
    pub hatch: Color,
    pub grid: Color,
    pub grid_strong: Color,
    pub muted: Color,
    pub faint: Color,
}

impl Pal {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: (22, 22, 22),
                mirror_bg: (35, 35, 35),
                blue: Color::from_rgb_u8(96, 165, 250),
                red: Color::from_rgb_u8(248, 113, 113),
                violet: Color::from_rgb_u8(177, 151, 252),
                green: Color::from_rgb_u8(74, 222, 128),
                amber: Color::from_rgb_u8(251, 191, 36),
                wall: Color::from_rgb_u8(116, 116, 116),
                hatch: Color::from_argb_u8(52, 165, 165, 165),
                grid: Color::from_argb_u8(20, 165, 165, 165),
                grid_strong: Color::from_argb_u8(46, 165, 165, 165),
                muted: Color::from_rgb_u8(166, 166, 166),
                faint: Color::from_rgb_u8(130, 130, 130),
            }
        } else {
            Self {
                bg: (246, 248, 252),
                mirror_bg: (226, 232, 240),
                blue: Color::from_rgb_u8(37, 99, 235),
                red: Color::from_rgb_u8(220, 38, 38),
                violet: Color::from_rgb_u8(112, 72, 232),
                green: Color::from_rgb_u8(21, 128, 61),
                amber: Color::from_rgb_u8(180, 83, 9),
                wall: Color::from_rgb_u8(51, 65, 85),
                hatch: Color::from_argb_u8(44, 15, 23, 42),
                grid: Color::from_argb_u8(18, 15, 23, 42),
                grid_strong: Color::from_argb_u8(40, 15, 23, 42),
                muted: Color::from_rgb_u8(71, 85, 105),
                faint: Color::from_rgb_u8(100, 116, 139),
            }
        }
    }

    pub fn severity(&self, dip_rel_db: f64) -> Color {
        if dip_rel_db <= -7.5 {
            self.red
        } else if dip_rel_db <= -4.5 {
            self.amber
        } else {
            self.green
        }
    }

    pub fn transparent() -> Color {
        Color::from_argb_u8(0, 0, 0, 0)
    }
}

pub struct LabMeta {
    pub id: i32,
    pub group: &'static str,
    pub title: &'static str,
    pub short_sub: &'static str,
    pub subtitle: &'static str,
    pub icon: &'static str,
    pub drag_hint: &'static str,
    pub accent_kind: u8,
}

impl LabMeta {
    pub fn accent(&self, p: &Pal) -> Color {
        match self.accent_kind {
            0 => p.blue,
            1 => p.red,
            2 => p.violet,
            3 => p.green,
            _ => p.amber,
        }
    }
}

pub const LABS: [LabMeta; LAB_COUNT] = [
    LabMeta { id: 0, group: "BOUNDARIES & BASS", title: "Ghost Speakers", short_sub: "Walls bounce bass back at you", subtitle: "Walls act like mirrors for bass: bounced copies cancel the real wave, and EQ boosts both at 4× the power.", icon: "M 4 2 L 4 14 M 7 6 L 10 6 L 10 10 L 7 10 Z M 2 6 L 4 6 M 2 10 L 4 10 M 12 4.5 Q 14.5 8 12 11.5", drag_hint: "Drag speaker", accent_kind: 0 },
    LabMeta { id: 1, group: "", title: "Standing Waves", short_sub: "Loud spots & silent dead spots", subtitle: "Bouncing bass locks between opposite walls: loud near the walls, nearly silent at fixed dead spots.", icon: "M 2 2 L 2 14 M 14 2 L 14 14 M 2 8 Q 5 2 8 8 Q 11 14 14 8", drag_hint: "Drag seat along room", accent_kind: 2 },
    LabMeta { id: 2, group: "", title: "Two Subs vs. One", short_sub: "Even bass at every seat", subtitle: "A second sub on the opposite wall pushes evenly from both ends, canceling the room's lopsided boom.", icon: "M 1.5 5.5 L 5.5 5.5 L 5.5 10.5 L 1.5 10.5 Z M 10.5 5.5 L 14.5 5.5 L 14.5 10.5 L 10.5 10.5 Z M 6 8 L 10 8", drag_hint: "Drag seat across room", accent_kind: 3 },
    LabMeta { id: 3, group: "", title: "Back-Wall Sofa Trap", short_sub: "Why couches boom on the wall", subtitle: "Sitting flush on the back wall piles up bass and bounces sound straight back to cancel notes. Leave ≥ 0.8 m.", icon: "M 13 2 L 13 14 M 4 6 L 10 6 L 10 10 L 4 10 Z M 2 8 L 4 8 M 10 8 L 13 8", drag_hint: "Drag sofa forward or back", accent_kind: 1 },
    LabMeta { id: 4, group: "", title: "Room Ratios", short_sub: "Why square rooms sound boomy", subtitle: "Matching room sides stack their favorite booming notes on top of each other instead of spreading them out.", icon: "M 2 3 L 14 3 L 14 13 L 2 13 Z M 5 13 L 5 8 M 8 13 L 8 5 M 11 13 L 11 9", drag_hint: "Resize room or pick a preset", accent_kind: 4 },
    LabMeta { id: 5, group: "", title: "Port & Wall Gap", short_sub: "How much space behind a speaker", subtitle: "A rear bass vent only chokes closer than ~10 cm from a wall. Beyond 12 cm, wall gap sets bass — not port side.", icon: "M 2 2 L 2 14 M 6 4 L 12 4 L 12 12 L 6 12 Z M 3 8 L 6 8", drag_hint: "Drag speaker gap", accent_kind: 2 },
    LabMeta { id: 6, group: "", title: "Corner Loading", short_sub: "Free bass near walls & corners", subtitle: "Each nearby wall bounces wasted bass forward: open air (0 dB), 1 wall (+3), wall + floor (+6), corner (+9 dB).", icon: "M 2 2 L 14 2 M 2 2 L 2 14 M 5 5 L 8 5 L 8 8 L 5 8 Z", drag_hint: "Drag sub toward corner", accent_kind: 1 },
    LabMeta { id: 7, group: "", title: "Subwoofer Crawl", short_sub: "Why swapping Sub & Ears works", subtitle: "Bass travels the exact same path forward or backward, so putting the sub on your couch finds the best wall spot.", icon: "M 4 5 L 12 5 M 10 3 L 12 5 L 10 7 M 12 11 L 4 11 M 6 9 L 4 11 L 6 13", drag_hint: "Drag Sub or Ears, then Swap", accent_kind: 3 },
    LabMeta { id: 8, group: "ROOM & SPACE", title: "Floor Bounce", short_sub: "Sound bouncing off the floor", subtitle: "A second copy of the sound bounces off the floor right in front of you. Speaker height sets which note dips.", icon: "M 2 12 L 14 12 M 3.5 5 L 12.5 8 M 3.5 5 L 8 12 L 12.5 8", drag_hint: "Drag woofer height", accent_kind: 0 },
    LabMeta { id: 9, group: "", title: "Room Flip Point", short_sub: "Bell-like bass vs. bouncy treble", subtitle: "Low bass makes the whole room ring like a bell; high notes bounce like pool balls. SweepSpot models both.", icon: "M 8 2 L 8 14 M 2 10 Q 4.5 4 7 10 M 9 6 L 14 4 M 9 8 L 14 11", drag_hint: "Sweep frequency across the split", accent_kind: 4 },
    LabMeta { id: 10, group: "", title: "Tweeter Ear-Level", short_sub: "Why speaker height matters", subtitle: "Sitting far above or below the tweeter makes the high and low drivers fight each other right around voices.", icon: "M 3 3 L 7 3 L 7 13 L 3 13 Z M 7 5.5 L 13 5.5 M 7 9.5 L 13 5.5", drag_hint: "Drag ear height", accent_kind: 3 },
    LabMeta { id: 11, group: "", title: "Why Rugs Miss Bass", short_sub: "Thin fabric vs. thick corner traps", subtitle: "Thin rugs and sofas quickly quiet bright treble echoes, while giant bass waves need thick corner traps.", icon: "M 2 13 L 14 13 M 4 13 L 4 3 M 8 13 L 8 6 M 12 13 L 12 9", drag_hint: "Toggle rug, sofa, and bass traps", accent_kind: 3 },
    LabMeta { id: 12, group: "", title: "Cone Excursion", short_sub: "Why small speakers need a sub", subtitle: "Every octave lower asks the cone to move 4× farther. Deep bass maxes out tiny 4\" drivers while a 12\" sub coasts.", icon: "M 8 8 M 5 8 A 3 3 0 1 0 11 8 A 3 3 0 1 0 5 8 M 2 8 A 6 6 0 1 0 14 8 A 6 6 0 1 0 2 8", drag_hint: "Sweep frequency down to 30 Hz", accent_kind: 1 },
    LabMeta { id: 13, group: "TIMING & IMAGE", title: "Sub Timing & Phase", short_sub: "Getting sub & mains in step", subtitle: "If the sub pulls while mains push, bass cancels right at the hand-off note. Match delay so they add together.", icon: "M 1.5 8 Q 4.5 2.5 8 8 Q 11.5 13.5 14.5 8 M 1.5 10 Q 4.5 4.5 8 10 Q 11.5 15.5 14.5 10", drag_hint: "Adjust delay or flip 180°", accent_kind: 2 },
    LabMeta { id: 14, group: "", title: "Stereo Arrival Race", short_sub: "Why sitting off-center pulls sound", subtitle: "Sound must hit both ears at once to center a voice. Moving a hand's width sideways lets one speaker win the race.", icon: "M 2.5 3.5 L 5 3.5 L 5 6 L 2.5 6 Z M 11 3.5 L 13.5 3.5 L 13.5 6 L 11 6 Z M 4 6 L 8 13 L 12 6 M 8 4.8 L 8.01 4.8", drag_hint: "Drag seat left or right", accent_kind: 1 },
    LabMeta { id: 15, group: "", title: "60° Sweet Spot", short_sub: "Equal-sided speaker triangle", subtitle: "Too narrow feels squeezed together; too wide opens a hole in the middle. Aim for an equal-sided triangle.", icon: "M 2.5 3 L 13.5 3 L 8 13 Z", drag_hint: "Drag seat forward or back", accent_kind: 3 },
    LabMeta { id: 16, group: "", title: "Toe-In & Beaming", short_sub: "Lantern bass vs. flashlight treble", subtitle: "Bass spreads evenly all around, while treble shoots like a flashlight. Angle speakers toward your ears.", icon: "M 3 3 L 13 6 M 3 3 L 9 13 M 3 3 L 12 10 M 2 3 L 2.01 3", drag_hint: "Adjust toe-in angle", accent_kind: 0 },
    LabMeta { id: 17, group: "REFLECTIONS & EQ", title: "Early Reflections", short_sub: "Side-wall bounce notches", subtitle: "A close bare wall fires a fast echo that alternates loud/quiet across high notes, carving jagged dips.", icon: "M 2 2 L 2 14 M 12 3 L 2 7.5 L 11.5 13 M 12 3 L 11.5 13", drag_hint: "Drag speaker or seat", accent_kind: 4 },
    LabMeta { id: 18, group: "", title: "Fast vs. Late Echo", short_sub: "50 ms clarity vs. muddy echo", subtitle: "Echoes within ~50 ms (a blink) blend in and enrich sound. Later echoes split off and blur speech.", icon: "M 3 13 L 3 4 M 6.5 13 L 6.5 7 M 9.5 2 L 9.5 14 M 12.5 13 L 12.5 8", drag_hint: "Slide echo delay past 50 ms", accent_kind: 3 },
    LabMeta { id: 19, group: "", title: "Bass vs. Objects", short_sub: "Why sofas don't block bass", subtitle: "Tiny treble ripples stop behind a sofa and leave a shadow; giant bass waves bend right around furniture.", icon: "M 2 3 Q 4 5.5 2 8 Q 4 10.5 2 13 M 7 5 L 10 5 L 10 11 L 7 11 Z M 12.5 4 Q 14.5 8 12.5 12", drag_hint: "Drag obstacle", accent_kind: 0 },
    LabMeta { id: 20, group: "", title: "One Seat vs. Couch", short_sub: "Why single-seat EQ breaks others", subtitle: "Boosting a dip at the middle seat turns into a boom for your neighbor. Averaging seats keeps everyone happy.", icon: "M 2 9 L 14 9 L 14 13 L 2 13 Z M 4.5 6 L 4.5 9 M 8 5 L 8 9 M 11.5 6 L 11.5 9", drag_hint: "Compare middle-only vs average EQ", accent_kind: 3 },
    LabMeta { id: 21, group: "", title: "Cut vs. Boost EQ", short_sub: "Taming bumps vs. feeding holes", subtitle: "Turning down a loud bump quiets it and stops it ringing. Boosting a dead dip wastes huge power for tiny gain.", icon: "M 2 12 L 5 12 Q 8 2 11 12 L 14 12 M 8 5 L 8 10 M 6 8 L 8 10 L 10 8", drag_hint: "Toggle Peak / Dip and sweep EQ", accent_kind: 4 },
    LabMeta { id: 22, group: "PANELS & OPENINGS", title: "Panel Air Gap", short_sub: "Why spacing beats thickness", subtitle: "Air motion is zero at a hard wall and peaks a quarter-wave out. A small air gap lets thinner panels absorb deeper.", icon: "M 2 2 L 2 14 M 7 4 L 12 4 L 12 12 L 7 12 Z M 2 8 L 7 8", drag_hint: "Drag panel off wall", accent_kind: 3 },
    LabMeta { id: 23, group: "", title: "Desk & Console Bounce", short_sub: "Harsh notches off flat tops", subtitle: "A bare desk or TV console fires a fast bounce straight back into voices. Lifting speakers breaks the path.", icon: "M 2 10 L 14 10 M 4 10 L 4 14 M 12 10 L 12 14 M 3 5 L 6 5 L 6 8 L 3 8 Z M 6 6.5 L 13 6 M 6 6.5 L 9.5 10 L 13 6", drag_hint: "Drag speaker height", accent_kind: 4 },
    LabMeta { id: 24, group: "", title: "Lifting a Sub", short_sub: "Floor lift, driver centre & ceiling", subtitle: "Raising a sub moves its bottom (lift), driver centre, and top together — shifting floor dips and ceiling modes.", icon: "M 2 2 L 14 2 M 2 14 L 14 14 M 6 7 L 10 7 L 10 11 L 6 11 Z M 8 2.5 L 8 6 M 8 11.5 L 8 13.5", drag_hint: "Drag sub up or down", accent_kind: 2 },
    LabMeta { id: 25, group: "", title: "Doors, Glass & Drapes", short_sub: "What leaks, flexes, or absorbs", subtitle: "Open doors let bass escape, glass flexes gently in bass while reflecting treble, and drapes soak only mids/highs.", icon: "M 3 2 L 13 2 L 13 14 L 3 14 Z M 8 2 L 8 14 M 3 8 L 13 8", drag_hint: "Switch door, glass, or drapes", accent_kind: 0 },
    LabMeta { id: 26, group: "CROSSOVER & BALANCE", title: "Sub Delay vs. Distance", short_sub: "Why tape measures fall short", subtitle: "A sub's low-pass filter and DSP add hidden milliseconds on top of distance, so matching tape alone leaves a dip.", icon: "M 2 5 L 10 5 M 2 11 L 14 11 M 10 3 L 10 7 M 14 9 L 14 13 M 2 3 L 2 13", drag_hint: "Drag sub distance", accent_kind: 2 },
    LabMeta { id: 27, group: "", title: "Asymmetric Walls", short_sub: "Why side symmetry matters", subtitle: "One close wall and one open side load bass and bounce treble unevenly, pulling voices sideways and shifting tone.", icon: "M 2 2 L 2 14 M 14 2 L 14 6 M 14 10 L 14 14 M 4 6 L 6 6 L 6 8 L 4 8 Z M 10 6 L 12 6 L 12 8 L 10 8 Z", drag_hint: "Drag right wall or L speaker", accent_kind: 1 },
    LabMeta { id: 28, group: "", title: "House Curve & Volume", short_sub: "Why quiet flat sound feels thin", subtitle: "At low listening volume your ears lose sensitivity to deep bass. A gentle bass tilt restores natural warmth.", icon: "M 2 13 L 14 13 M 2 4 Q 6 6 10 9 L 14 10 M 2 8 L 14 8", drag_hint: "Slide volume down to night level", accent_kind: 4 },
    LabMeta { id: 29, group: "", title: "Crossover Slopes", short_sub: "LR12 flip vs. LR24 & protection", subtitle: "Matching slopes sum flat through the hand-off — LR12 needs a 180° flip, while LR24 sums flat and shields woofers.", icon: "M 2 12 Q 6 12 8 6 Q 10 4 14 4 M 2 4 Q 6 4 8 6 Q 10 12 14 12", drag_hint: "Compare No HPF, LR12, and LR24", accent_kind: 3 },
    LabMeta { id: 30, group: "COUNTERINTUITIVE PHYSICS", title: "Decibel & Power Trap", short_sub: "Why +3 dB isn't twice as loud", subtitle: "Doubling amp power adds only +3 dB; making music feel twice as loud (+10 dB) demands 10× the watts.", icon: "M 2 13 L 14 13 M 4 13 L 4 10 M 8 13 L 8 6 M 12 13 L 12 2", drag_hint: "Slide power from 10 W to 1,000 W", accent_kind: 1 },
    LabMeta { id: 31, group: "", title: "Critical Distance", short_sub: "Why quiet doesn't stop echo", subtitle: "Turning volume down lowers direct sound and room echo equally. Only sitting closer or treating the room beats echo.", icon: "M 2 8 L 14 8 M 7 2 L 7 14 M 3 4 Q 5 8 3 12", drag_hint: "Drag seat closer or farther", accent_kind: 4 },
    LabMeta { id: 32, group: "", title: "1% Gap Sound Leak", short_sub: "Why tiny cracks ruin soundproofing", subtitle: "Acoustic foam stops echo, not noise — and a 1% air gap collapses a heavy 45 dB door down to ~20 dB.", icon: "M 7.5 2 L 8.5 2 L 8.5 7 L 7.5 7 Z M 7.5 9 L 8.5 9 L 8.5 14 L 7.5 14 Z M 2 8 L 14 8", drag_hint: "Slide gap from 0% to 5%", accent_kind: 1 },
    LabMeta { id: 33, group: "", title: "Two Speakers in Mono", short_sub: "Why dual centers wreck voices", subtitle: "Two speakers playing the exact same mono voice carve harsh dips across speech the moment your head shifts slightly.", icon: "M 3 3 L 5 3 L 5 5 L 3 5 Z M 11 3 L 13 3 L 13 5 L 11 5 Z M 4 5 L 8 13 L 12 5", drag_hint: "Drag head slightly sideways", accent_kind: 0 },
    LabMeta { id: 34, group: "PRACTICAL ACOUSTICS", title: "Baffle Step", short_sub: "Why narrow boxes lose bass", subtitle: "Low notes wrap behind narrow speakers (−6 dB) unless internal crossover EQ or a nearby wall bounces them forward.", icon: "M 7 3 L 9 3 L 9 13 L 7 13 Z M 4 5 A 5 5 0 0 0 4 11 M 11 4 A 6 6 0 0 1 11 12", drag_hint: "Toggle EQ or wall placement", accent_kind: 2 },
    LabMeta { id: 35, group: "", title: "Absorption vs. Diffusion", short_sub: "Calming echoes without deadness", subtitle: "Panels swallow energy; a QRD diffuser keeps the room alive by scattering one sharp echo into soft even bounces.", icon: "M 13 2 L 13 14 M 11 3 L 13 3 L 13 6 L 11 6 M 9 6 L 13 6 L 13 10 L 9 10 M 10 10 L 13 10 L 13 13 L 10 13 M 2 8 L 8 4 M 2 8 L 8 8 M 2 8 L 8 12", drag_hint: "Switch wall treatment", accent_kind: 2 },
    LabMeta { id: 36, group: "", title: "Sensitivity & Headroom", short_sub: "Why efficiency beats big amps", subtitle: "+6 dB speaker sensitivity equals a 4× bigger amp — and music peaks jump 12–20 dB above average loudness.", icon: "M 2 13 L 5 13 L 5 9 L 2 9 Z M 6.5 13 L 9.5 13 L 9.5 4 L 6.5 4 Z M 11 13 L 14 13 L 14 6 L 11 6 Z M 2 4 L 14 4", drag_hint: "Drag listening distance", accent_kind: 4 },
    LabMeta { id: 37, group: "", title: "Cabin / Room Gain", short_sub: "Why small rooms hit 20 Hz", subtitle: "Below the lowest room mode, small tight spaces pressurize uniformly (+12 dB/oct ideal), pairing with sealed subs.", icon: "M 2 4 L 14 4 L 14 12 L 2 12 Z M 5 8 L 11 8 M 6 6 L 4 8 L 6 10 M 10 6 L 12 8 L 10 10", drag_hint: "Slide room length", accent_kind: 3 },
    LabMeta { id: 38, group: "", title: "Smoothing & Raw Sweeps", short_sub: "Why not to EQ raw grass", subtitle: "Ears blur razor-thin room cancellations. Smoothing shows real tonal balance so EQ trims bumps instead of noise.", icon: "M 2 10 L 4 5 L 6 12 L 8 4 L 10 11 L 12 6 L 14 9 M 2 8 Q 8 6 14 8", drag_hint: "Compare smoothing widths", accent_kind: 3 },
    LabMeta { id: 39, group: "", title: "Pink vs. White Noise", short_sub: "Why pink noise matches ears", subtitle: "Each higher octave holds 2× as many Hz, so white noise tilts +3 dB/oct bright while pink noise sounds flat and even.", icon: "M 2 11 L 14 5 M 2 8 L 14 8 M 2 5 L 14 11", drag_hint: "Flip RTA vs. FFT view", accent_kind: 0 },
];

/// Resolve a Sound Lab lesson selector by index (`"0"`..`"39"`), acoustic alias (`"sbir"`,
/// `"dual_sub"`, `"phase"`), or case-insensitive title/description substring.
pub fn resolve_lab_query(query: &str) -> Option<(i32, &'static str)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(idx) = trimmed.parse::<usize>() {
        return LABS.get(idx).map(|m| (m.id, m.title));
    }
    let norm = trimmed.to_ascii_lowercase().replace(['-', ' '], "_");
    let alias: Option<usize> = match norm.as_str() {
        "sbir" | "ghost" | "ghost_speakers" | "boundary" => Some(0),
        "modes" | "room_modes" | "standing_waves" | "standing_wave" => Some(1),
        "dual_sub" | "dual_subs" | "two_subs" | "multi_sub" => Some(2),
        "sofa" | "couch" | "back_wall" | "back_wall_trap" => Some(3),
        "ratios" | "room_ratios" => Some(4),
        "port" | "rear_port" | "wall_gap" => Some(5),
        "corner" | "corner_loading" => Some(6),
        "sub_crawl" | "crawl" | "subwoofer_crawl" => Some(7),
        "floor_bounce" | "floor" => Some(8),
        "schroeder" | "flip_point" | "transition" => Some(9),
        "tweeter" | "ear_level" => Some(10),
        "rugs" | "bass_traps" | "traps" => Some(11),
        "excursion" | "cone_excursion" => Some(12),
        "phase" | "sub_timing" | "timing" => Some(13),
        "imaging" | "arrival" | "arrival_race" => Some(14),
        "triangle" | "sweet_spot" | "60_deg" => Some(15),
        "toe_in" | "beaming" => Some(16),
        "reflections" | "early_reflections" => Some(17),
        "clarity" | "echo" | "c50" => Some(18),
        "couch_eq" | "multi_seat" => Some(20),
        "cut_boost" | "cut_vs_boost" => Some(21),
        "air_gap" | "panel_air_gap" => Some(22),
        "desk_bounce" | "desk" | "console_bounce" => Some(23),
        "crossover" | "xo" | "slopes" | "lr24" => Some(29),
        "baffle_step" | "baffle" => Some(34),
        "diffusion" | "diffuser" | "qrd" => Some(35),
        "smoothing" | "raw_sweeps" => Some(38),
        "pink_noise" | "white_noise" | "pink" => Some(39),
        _ => None,
    };
    if let Some(i) = alias {
        return LABS.get(i).map(|m| (m.id, m.title));
    }
    let needle = trimmed.to_ascii_lowercase();
    let mut best: Option<(u32, &LabMeta)> = None;
    for lab in &LABS {
        let t = lab.title.to_ascii_lowercase();
        let s = lab.short_sub.to_ascii_lowercase();
        let d = lab.subtitle.to_ascii_lowercase();
        let score = if t == needle {
            100
        } else if t.contains(&needle) {
            60
        } else if s.contains(&needle) {
            30
        } else if d.contains(&needle) {
            10
        } else {
            0
        };
        if score > 0 && best.is_none_or(|(b, _)| score > b) {
            best = Some((score, lab));
        }
    }
    best.map(|(_, m)| (m.id, m.title))
}
