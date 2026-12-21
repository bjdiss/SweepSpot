//! Simple visual guide copy for all 40 Sound lab modules.
//! Each entry pairs an everyday mental picture with accurate physics:
//! as simple as possible, but not simpler.

use slint::{Color, ComponentHandle, ModelRc, VecModel};

use super::catalog::Pal;
use super::guide_art;
use crate::{AppWindow, Learning, LearningKeyItem};

pub(super) struct GuideSpec {
    pub headline: &'static str,
    pub body: &'static str,
    pub try_it: &'static str,
    pub rule: &'static str,
    pub physics: &'static str,
    pub keys: &'static [(i32, &'static str, u8)], // (kind: 0 dot / 1 dash / 2 hollow, label, color_idx)
}

// color_idx: 0 blue, 1 red, 2 violet, 3 green, 4 amber, 5 muted
fn key_color(idx: u8, p: &Pal) -> Color {
    match idx {
        0 => p.blue,
        1 => p.red,
        2 => p.violet,
        3 => p.green,
        4 => p.amber,
        _ => p.muted,
    }
}

pub(super) fn push_guide(ui: &AppWindow, lab: usize, p: &Pal) {
    let spec = if lab < GUIDES.len() {
        &GUIDES[lab]
    } else if lab < GUIDES.len() + super::guides_extra::GUIDES_EXTRA.len() {
        &super::guides_extra::GUIDES_EXTRA[lab - GUIDES.len()]
    } else {
        let p_guides = &super::guides_practical::GUIDES_PRACTICAL;
        &p_guides[(lab - GUIDES.len() - super::guides_extra::GUIDES_EXTRA.len()).min(p_guides.len() - 1)]
    };
    let g = ui.global::<Learning>();
    g.set_guide_headline(spec.headline.into());
    g.set_guide_body(spec.body.into());
    g.set_guide_try_it(spec.try_it.into());
    g.set_guide_rule(spec.rule.into());
    g.set_guide_physics(spec.physics.into());
    let keys: Vec<LearningKeyItem> = spec
        .keys
        .iter()
        .map(|&(kind, label, c)| LearningKeyItem { kind, label: label.into(), tint: key_color(c, p) })
        .collect();
    g.set_guide_keys(ModelRc::new(VecModel::from(keys)));
    let (layers, captions) = guide_art::build_guide_art(lab, p);
    g.set_guide_layers(ModelRc::new(VecModel::from(layers)));
    g.set_guide_captions(ModelRc::new(VecModel::from(captions)));
}

const GUIDES: [GuideSpec; 22] = [
    // 0: Ghost Speakers
    GuideSpec {
        headline: "Walls act like mirrors for bass",
        body: "When bass bounces off a wall, it sounds just like an imaginary copy of your speaker playing behind it. If a copy's valley lands on the real wave's peak, they cancel out. Turning up EQ boosts both the real speaker and its mirrors by the same amount — so the ratio never improves, you just burn 4× the power.",
        try_it: "Switch to Staggered, then toggle +6 dB EQ and watch both waves double for the same mirror ratio.",
        rule: "Give the speaker different distances to the front wall, side wall, and floor — don't try to EQ your way out of a wall dip.",
        physics: "Boundary interference (SBIR) with 7 mirror copies (Waterhouse, JASA 1958). +6 dB lifts a finite dip at 4× amp watts, while a true zero-pressure null stays dead.",
        keys: &[
            (0, "Real speaker & its direct wave", 0),
            (2, "Mirror copies behind front & side walls", 1),
            (0, "Side wall copy (amber rings)", 4),
            (0, "Combined sound you hear", 3),
        ],
    },
    // 1: Standing Waves
    GuideSpec {
        headline: "Bass gets trapped like a jump rope",
        body: "Bass waves bounce back and forth between two walls. At notes that fit neatly between the walls, outgoing and returning waves lock in place: super loud near the walls, nearly silent at fixed dead spots.",
        try_it: "Drag 'You' into a red dot — bass vanishes! Then try 2nd or 3rd mode.",
        rule: "Avoid sitting right at the exact center (kills odd-numbered notes) or pressed flat against a wall (boomy).",
        physics: "Wave fits in half-steps: f = n × 343 ÷ (2 × room length). Red/blue glow = air pressure swings; dots = zero pressure.",
        keys: &[
            (0, "Wave going forward vs. bouncing back", 0),
            (0, "Locked room pattern (bright purple)", 2),
            (0, "Silent dead spot (null)", 1),
        ],
    },
    // 2: Two Subs vs. One
    GuideSpec {
        headline: "Two pushers stop the sloshing",
        body: "Picture pushing bathwater from one end: it piles high at the walls and drops in the middle. Put a matching sub on the opposite wall and they push against the lopsided wave, keeping bass even across every seat.",
        try_it: "Click 2 Subs (F+B) to watch the whole room turn green, then toggle Even mode.",
        rule: "A second sub on the opposite wall fixes seat-to-seat unevenness far better than EQ ever can.",
        physics: "Opposite wall-midpoint subs cancel odd length modes (1st, 3rd…) everywhere. Four wall-midpoint subs cancel modes 1–3 on both axes (4th+ need more subs or seat changes).",
        keys: &[
            (0, "Green zone = even bass at every seat", 3),
            (1, "Dashed gray = single-sub curve for comparison", 5),
            (0, "Subwoofer cabinets on wall midpoints", 2),
        ],
    },
    // 3: Back-Wall Sofa Trap
    GuideSpec {
        headline: "Walls trap bass AND erase voices",
        body: "Sitting right against the back wall hits you twice. First, every trapped bass note piles up loud against hard walls (boom). Second, sound bounces off the wall behind your head and cancels notes right back at your ears.",
        try_it: "Drag the sofa from 0.15 m out to 1.0 m and watch the red boom glow fade and the notch drop.",
        rule: "Pull your ears at least 0.8 m (about an arm's length) away from the back wall if your room allows it.",
        physics: "Quarter-wave ear-to-wall notch at f = 343 ÷ (4 × d). At d = 0.15 m, cancellation hits ~572 Hz (voices/guitars).",
        keys: &[
            (0, "Red wall glow = bass pressure stacks up here", 1),
            (2, "Imaginary mirror copy behind your head", 1),
            (0, "Direct wave arriving from the speaker", 0),
        ],
    },
    // 4: Room Ratios
    GuideSpec {
        headline: "Equal sides pile all bumps on one note",
        body: "Length, width, and height each create their own favorite booming notes. In a square or cube-like room, those notes land on top of each other like stacked blocks — making a few notes roar while others feel thin.",
        try_it: "Compare Cube 4×4×2 (tall stacked bars) with Golden (spread evenly like piano keys).",
        rule: "If you get to pick a room, avoid exact whole-number shapes like 1:1 or 1:2 — staggered sizes sound smoother.",
        physics: "Axial mode frequency = n × 343 ÷ (2 × dimension). Pairs within ~5% beat together and exaggerate bass peaks.",
        keys: &[
            (0, "Length-wall notes (blue bars)", 0),
            (0, "Width-wall notes (red bars)", 1),
            (0, "Floor-to-ceiling notes (purple bars)", 2),
        ],
    },
    // 5: Port & Wall Gap
    GuideSpec {
        headline: "Give the back vent breathing room",
        body: "A bass port acts like a whistle tube that puffs air to help deep notes. Push a rear port closer than about 10 cm (one fist) to a wall and airflow chokes. Past 12 cm, front vs. rear port barely changes bass — wall distance does.",
        try_it: "Compare Choked (5 cm) vs. 15 cm, then toggle Rear port to see how little changes past 12 cm.",
        rule: "Leave ~12–15 cm behind a rear-ported speaker. Don't fear rear ports if you have a hand's width of space.",
        physics: "Wall bass gain rises as the speaker nears the wall regardless of port side; port choking is a flow restriction below ~10 cm.",
        keys: &[
            (2, "Port air puffs (turn red when choked)", 2),
            (1, "Dashed line = 10 cm minimum breathing gap", 1),
            (0, "Bass waves radiating into the room", 0),
        ],
    },
    // 6: Corner Loading
    GuideSpec {
        headline: "Every nearby wall funnels bass forward",
        body: "In open air, bass spreads out in every direction like a glowing bulb. Put a wall behind it and all the backward energy bounces forward instead. Add a side wall and floor and the sub sounds effortlessly louder.",
        try_it: "Click Open → Wall → Corner and toggle On floor to watch the gain jump +3 dB per surface.",
        rule: "Corners give free bass loudness and headroom — just plan on dialing back the boomy peaks they also boost.",
        physics: "Each rigid wall halves radiation space (0 → 1 → 3 → 7 mirrors): open 4π (0 dB), 1 wall 2π (+3), edge π (+6), corner π/2 (+9 dB room power; +6/+12/+18 dB on-axis pressure at constant velocity).",
        keys: &[
            (0, "Subwoofer box near the front-left corner", 0),
            (0, "Stronger rings = more walls pushing energy out", 1),
            (0, "Gray wave = same sub in open air", 5),
        ],
    },
    // 7: Subwoofer Crawl
    GuideSpec {
        headline: "Sound paths work the same both ways",
        body: "Physics has a magic shortcut for bass: swapping the subwoofer and your head gives the exact same curve. Instead of hauling a heavy sub everywhere, put it on your seat and crawl the walls to hear the smoothest spot.",
        try_it: "Drag Sub or Ears anywhere, then click Swap Sub ↔ Ears — the curve won't budge a hair.",
        rule: "Put the sub on the couch, play a bass loop, and place the sub wherever it sounded tightest when you listened.",
        physics: "Acoustic reciprocity theorem: the room transfer function between two points is symmetric, G(A, B) = G(B, A).",
        keys: &[
            (0, "Subwoofer (purple)", 2),
            (0, "Your ears (green)", 3),
            (1, "Exact same path forward or backward", 3),
        ],
    },
    // 8: Floor Bounce
    GuideSpec {
        headline: "The floor creates a sneakier second path",
        body: "Part of the sound goes straight from the speaker to your ears. Another part dips down, bounces off the floor in front of you, and arrives slightly late — cancelling one note where peak meets valley.",
        try_it: "Drag the woofer up and down, then toggle Thick rug to see which notes it actually softens.",
        rule: "A thick rug tames harsh upper-mids and treble bounce, but only woofer height moves the lower-frequency dip.",
        physics: "First notch hits at f = 343 ÷ (2 × extra path length Δ). Rugs absorb strongly above ~500 Hz, barely below ~250 Hz.",
        keys: &[
            (0, "Direct sound straight to your ears", 0),
            (1, "Bounced sound off the floor", 1),
            (2, "Imaginary twin speaker under the floor", 1),
        ],
    },
    // 9: Schroeder Split
    GuideSpec {
        headline: "A room plays by two different rulebooks",
        body: "Deep bass waves are meters wide — as big as the whole room — so the room rings like a bell with loud and quiet zones. Higher notes are tiny ripples that zip around and bounce straight off walls like pool balls.",
        try_it: "Slide Freq from 50 Hz up to 1 kHz and watch the room morph from bell glow into bouncing rays.",
        rule: "Fix low bass by moving speakers, subs, and seats. Fix mids & treble with rugs, panels, and speaker aim.",
        physics: "Transition (Schroeder) frequency f_S = 2000 × √(RT60 ÷ Volume). That is why SweepSpot uses different models below and above f_S.",
        keys: &[
            (0, "Purple glow = whole-room bass ringing (modes)", 2),
            (0, "Blue arrows = high-note bounces (rays)", 0),
            (1, "Dashed amber line = flip point f_S", 4),
        ],
    },
    // 10: Tweeter Ear-Level
    GuideSpec {
        headline: "Keep your ears level with the small driver",
        body: "Most speakers split sound between a high tweeter (Tw) and a low woofer (Wf). Right where both share notes, sitting too high or too low makes one driver slightly farther away, so they cancel a bite out of voices.",
        try_it: "Click Low sofa or Standing and watch the notch appear right around 2.2 kHz.",
        rule: "Raise stands or tilt speakers so the tweeters point straight at your ears when you sit normally.",
        physics: "Vertical lobing at crossover (2.2 kHz here): extra path difference Δ shifts phase between tweeter and woofer.",
        keys: &[
            (0, "Tw = tweeter (highs) · Wf = woofer (lows)", 0),
            (1, "Green dashed line = flat ear-level axis", 3),
            (0, "Your ears (green when aligned, red off-axis)", 3),
        ],
    },
    // 11: Why Rugs Miss Bass
    GuideSpec {
        headline: "Thin fluff catches tiny waves, not giant ones",
        body: "Treble waves are only centimeters long, so a thin rug or sofa stops them easily. Bass waves are meters long and sail right through thin fabric, still booming around hard corners until thick corner bass traps soak them up.",
        try_it: "Toggle Rug and Sofa first — treble drops fast, bass barely moves. Then add Bass traps!",
        rule: "Rugs and curtains stop bright, slap-y echoes; only thick corner traps calm slow, muddy bass ringing.",
        physics: "Porous absorbers work best when thickness ≈ ¼ wavelength. RT60 is the time for sound to drop by 60 dB (target ≈ 0.35 s).",
        keys: &[
            (0, "Red bar/wave = 80 Hz bass ringing", 1),
            (0, "Amber bar = 500 Hz midrange ringing", 4),
            (0, "Blue bar/wave = 4 kHz treble ringing", 0),
        ],
    },
    // 12: Cone Excursion
    GuideSpec {
        headline: "Deep bass needs giant pushes of air",
        body: "Every step (octave) lower in pitch cuts the wiggle speed in half, so a speaker cone must move 4× farther to stay equally loud. A tiny bookshelf woofer hits its physical limit fast, while a big sub barely breaks a sweat.",
        try_it: "Drag Freq down from 160 Hz to 40 Hz and watch the 4\" mini cone blow past its red ring.",
        rule: "Send notes below ~80 Hz to a subwoofer so small main speakers stay clean and undistorted.",
        physics: "Required cone stroke scales as 1 ÷ f² for constant sound pressure. Crossing the red ring means exceeding Xmax (distortion).",
        keys: &[
            (0, "Outer ring = safe cone travel limit (Xmax)", 1),
            (0, "Pulsing circle = how far the cone must move", 3),
        ],
    },
    // 13: Sub Phase & Crossover
    GuideSpec {
        headline: "Sub and mains have to push in step",
        body: "Around the hand-off note (~80 Hz), your main speakers and sub play together. If one pulls while the other pushes, they erase each other right where you want punch! Matching delay lines their peaks right back up.",
        try_it: "Slide Sub delay until the bottom-left wave grows tallest, or click Invert 180°.",
        rule: "If bass vanishes around 60–100 Hz after adding a sub, adjust sub distance/delay or flip the phase switch.",
        physics: "At 80 Hz one full wave lasts 12.5 ms, so half a cycle (180° / ~6.2 ms) turns a flat 0 dB LR24 sum (+6 dB over one driver at −6 dB) into cancellation.",
        keys: &[
            (0, "Main speaker wave (blue)", 0),
            (1, "Subwoofer wave (purple, dashed)", 2),
            (0, "Combined bass at your seat", 3),
        ],
    },
    // 14: Stereo Arrival Race
    GuideSpec {
        headline: "Whichever wave wins the race steals the singer",
        body: "When a singer plays equally from Left and Right, your brain hears them floating dead-center — but only if both waves hit your ears at the same instant. Slide slightly left and the Left wave wins the race, pulling the voice with it.",
        try_it: "Click 15 cm diff or drag the seat sideways and watch the glowing dot jump toward the closer speaker.",
        rule: "Sit equally far from Left and Right speakers — even a hand's width off-center shifts the phantom voice.",
        physics: "Haas (precedence) effect: sound travels 1 cm every 29 µs. Roughly 1 ms (~34 cm difference) pulls the image almost all the way over.",
        keys: &[
            (0, "Left speaker pulse (blue) vs. Right (red)", 0),
            (0, "Glowing dot = where your brain hears the singer", 3),
        ],
    },
    // 15: 60° Sweet Spot
    GuideSpec {
        headline: "Make an equal-sided triangle",
        body: "Imagine drawing a triangle between Left, Right, and your chair. Sit too far back and stereo collapses toward mono. Sit too close between wide speakers and a hole opens right in the middle of the music.",
        try_it: "Drag the seat forward and back between Narrow (40°), Sweet 60°, and Wide (90°).",
        rule: "Start with the distance from your seat to each speaker roughly matching the gap between the speakers.",
        physics: "Standard 60° stereo span (±30° off center, ITU-R BS.775) gives solid center focus without gaps.",
        keys: &[
            (1, "Dashed green = ideal equal-sided 60° triangle", 3),
            (0, "Solid triangle = your current layout", 0),
        ],
    },
    // 16: Toe-In & Beaming
    GuideSpec {
        headline: "Bass is a lantern; treble is a flashlight",
        body: "Low bass spills evenly in every direction, so turning the speakers barely moves it. High treble shoots forward like a narrow flashlight beam. Angling speakers inward aims crisp highs at you and away from side walls.",
        try_it: "Slide Toe-in from 0° to 30° and watch the side-wall splash fade while treble at your ears climbs.",
        rule: "Toe speakers gently toward your ears for sharper focus and fewer harsh reflections from nearby walls.",
        physics: "Wavelength shrinks relative to the woofer/tweeter width as pitch rises, narrowing radiation (directivity beaming).",
        keys: &[
            (1, "Purple circles = bass going 360° everywhere", 2),
            (0, "Colored wedge = directional treble beam", 0),
            (1, "Amber dashed ray = side-wall treble splash", 4),
        ],
    },
    // 17: Early Reflections
    GuideSpec {
        headline: "Close wall echoes chew notches into music",
        body: "A bare side wall shoots a slightly delayed copy of the speaker's sound into your ears. Across high notes, that delay alternates between lining up (+loud) and clashing (−quiet), carving jagged teeth into the sound.",
        try_it: "Toggle Absorption panel to soak up the bounce and watch the jagged comb smooth out instantly.",
        rule: "Use a thick panel, bookshelf, or curtain at the wall spot where you could see the speaker in a mirror.",
        physics: "Comb filtering: extra wall-bounce delay Δt puts notches every 1 ÷ Δt Hz. BS.1116 asks for reflections within 15 ms at −10 dB or lower.",
        keys: &[
            (0, "Direct sound straight to your seat", 0),
            (1, "Wall echo arriving slightly later", 1),
            (2, "Mirror copy behind the bare wall", 1),
        ],
    },
    // 18: First vs. Late (C50)
    GuideSpec {
        headline: "Fast echoes help; late echoes muddy words",
        body: "Your brain merges any reflection arriving within ~50 milliseconds (a quick blink) into the original sound, making voices feel richer and clearer. Wait longer than 50 ms and it splits into a separate echo that blurs speech.",
        try_it: "Click Fused (8 ms), then Muddy (70 ms) and Slapback (110 ms) to cross the 50 ms wall.",
        rule: "Keep rooms crisp by softening big bare walls that send strong echoes back after ~50 ms (~17 m extra path).",
        physics: "ISO 3382 C50 = 10·log₁₀(E₀₋₅₀ₘₛ ÷ E>₅₀ₘₛ) in dB, shown here with a small diffuse late room floor (0.55).",
        keys: &[
            (0, "Green zone (0–50 ms): fuses into clear sound", 3),
            (0, "Red zone (> 50 ms): smears into audible echo", 1),
            (1, "Amber line = 50 ms brain fusion cutoff", 4),
        ],
    },
    // 19: Bass vs. Objects
    GuideSpec {
        headline: "Short ripples get blocked; long swells bend right around",
        body: "Drop a pebble next to a rock in a pond: tiny ripples leave a flat shadow behind it, while big swells wrap effortlessly around and keep going. Sound does the exact same thing with sofas and thin dividers.",
        try_it: "Sweep Freq from 80 Hz up to 3 kHz and watch the crisp red shadow form behind the sofa.",
        rule: "Sofas and thin walls can't block booming bass — only treble needs a clear line of sight to your ears.",
        physics: "Diffraction scales with object size ÷ wavelength (λ = 343 ÷ f). At 80 Hz, λ is 4.3 m — far bigger than a sofa.",
        keys: &[
            (0, "Top bar = real length of one sound wave", 3),
            (0, "Dark wake behind obstacle = sound shadow", 1),
        ],
    },
    // 20: One Seat vs. Couch
    GuideSpec {
        headline: "Fixing one seat can wreck your neighbor's",
        body: "Two people sitting half a meter apart hear surprisingly different bass peaks and dips. If you crank EQ to fill a dip at the middle chair, that exact same boost hits the peak on the chair next door and makes it boom!",
        try_it: "Click EQ middle only (watch Right seat blow up), then switch to Average couch.",
        rule: "Measure several spots across your seating area and cut only the loud bumps they all share.",
        physics: "Spatial variance across a 3-seat sofa (±55 cm): boosting a local null adds headroom waste and severe side-seat peaks.",
        keys: &[
            (0, "Left seat curve (blue) · Right (red)", 0),
            (0, "Center seat curve (green)", 3),
            (0, "Mini chart above each seat = how flat it sounds", 4),
        ],
    },
    // 21: Cut vs. Boost EQ
    GuideSpec {
        headline: "Trimming a bump helps; digging up a hole backfires",
        body: "A bass peak is like a bell ringing too loud — turn it down with EQ and it gets quieter AND stops ringing faster. A dead dip is two waves erasing each other: turning up EQ burns huge amp power just to make both waves cancel louder.",
        try_it: "Pick Peak (+8 dB) and click Auto-cut peak. Then pick Dip (−12 dB) and push EQ up to +12 dB!",
        rule: "Use EQ to gently pull peaks down. To fill a deep dip, move the speaker, sub, or sofa instead.",
        physics: "Room peaks are mostly minimum-phase (cuts shorten ring-down). Raising a finite dip costs huge power (10× watts for +10 dB) and blows up nearby seats; true nulls stay dead.",
        keys: &[
            (1, "Faint wave = ringing before EQ", 5),
            (0, "Bright wave = ringing after EQ", 3),
            (0, "Top bar = amplifier watts required", 4),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soundlab::catalog::LAB_COUNT;
    use crate::soundlab::{guides_extra, guides_practical};

    #[test]
    fn all_guides_and_sketches_are_valid() {
        let total = GUIDES.len() + guides_extra::GUIDES_EXTRA.len() + guides_practical::GUIDES_PRACTICAL.len();
        assert_eq!(total, LAB_COUNT);
        let pal = Pal::new(true);
        for (lab, spec) in GUIDES
            .iter()
            .chain(guides_extra::GUIDES_EXTRA.iter())
            .chain(guides_practical::GUIDES_PRACTICAL.iter())
            .enumerate()
        {
            assert!(!spec.headline.is_empty(), "lab {lab} missing headline");
            assert!(!spec.body.is_empty(), "lab {lab} missing body");
            assert!(!spec.try_it.is_empty(), "lab {lab} missing try_it");
            assert!(!spec.rule.is_empty(), "lab {lab} missing rule");
            assert!(!spec.physics.is_empty(), "lab {lab} missing physics");
            assert!(!spec.keys.is_empty(), "lab {lab} missing keys");
            let (layers, caps) = guide_art::build_guide_art(lab, &pal);
            assert!(!layers.is_empty(), "lab {lab} missing sketch layers");
            assert!(!caps.is_empty(), "lab {lab} missing sketch captions");
            for l in &layers {
                assert!(!l.commands.is_empty(), "lab {lab} has empty SVG layer");
            }
            for c in &caps {
                assert!((0.0..=1.0).contains(&c.nx), "lab {lab} caption '{}' nx={}", c.text, c.nx);
                assert!((0.0..=1.0).contains(&c.ny), "lab {lab} caption '{}' ny={}", c.text, c.ny);
            }
        }
    }
}
