//! Simple visual guide copy for Sound lab modules 22–33.

use super::guides::GuideSpec;

pub(super) const GUIDES_EXTRA: [GuideSpec; 12] = [
    // 22: Panel Air Gap
    GuideSpec {
        headline: "Pull the panel out where air moves fastest",
        body: "Right against a hard wall, air stops moving — so thin foam glued flat barely slows down low notes. A quarter-wave away, air rushes back and forth the fastest. Adding an air gap lets a thinner panel reach deeper into upper bass.",
        try_it: "Keep the 5 cm panel selected and drag Gap from 0 cm to 12 cm while watching the 250 Hz curve jump.",
        rule: "An air gap roughly equal to the panel's thickness gives you deeper absorption without buying double-thick panels.",
        physics: "Normal-incidence porous absorption (Delany-Bazley mineral wool) over a rigid-wall air cavity; particle velocity peaks at λ/4 = c / (4f).",
        keys: &[
            (0, "Blue wave = air motion speed (0 at wall)", 0),
            (1, "Amber line = fastest air (λ/4 mark)", 4),
            (1, "Dashed gray = same panel glued flush", 5),
        ],
    },
    // 23: Desk & Console Bounce
    GuideSpec {
        headline: "Flat tops bounce sound right into voices",
        body: "A bare desk or TV console acts like a tabletop mirror just centimeters beneath your speakers. That fast echo arrives right behind the direct sound and carves jagged dips right where voices and instruments live.",
        try_it: "Drag the speaker up on a riser, then toggle Desk mat and Console to see the bounce miss or soften.",
        rule: "Lift desktop or console speakers on risers, pull them toward the front edge, or put a soft mat at the bounce spot.",
        physics: "Specular surface reflection with extra path Δ = √(d²+(h_s+h_e)²) − √(d²+(h_e−h_s)²); cancellation hits c / (2Δ).",
        keys: &[
            (0, "Direct sound straight to your ears", 0),
            (1, "Fast bounce off desk or console top", 1),
            (0, "Felt mat or missed edge (green = calmer)", 3),
        ],
    },
    // 24: Lifting a Sub
    GuideSpec {
        headline: "Lift is the bottom — driver centre is higher",
        body: "Three measurements move together when you raise a sub: Lift is the floor gap under the cabinet, Driver centre is the middle of the woofer (where bass radiates), and Top is the highest edge. Moving off the floor shifts bounce dips and wakes or calms floor-to-ceiling modes.",
        try_it: "Click Mid-wall and watch the 1st vertical mode drop quiet while Driver centre sits at half ceiling height.",
        rule: "Always measure subwoofer height to the driver centre for acoustics — Lift simply adds the floor gap underneath.",
        physics: "For a cube sub, Driver centre = Lift + cabinet/2. Vertical axial modes sit at n·c/(2H) with a null at H/2 for n = 1.",
        keys: &[
            (0, "Amber = Lift (bottom gap above floor)", 4),
            (0, "Violet = Driver centre (acoustic point)", 2),
            (0, "Red/blue glow = vertical room pressure", 1),
        ],
    },
    // 25: Doors, Glass & Drapes
    GuideSpec {
        headline: "Doors leak, glass flexes, drapes calm highs",
        body: "Every wall opening treats bass and treble differently. An open doorway lets both bass and echo escape into the next room. Bare window glass flexes slightly in low bass while reflecting bright treble glare. Heavy curtains soak up treble but let bass pass straight through.",
        try_it: "Flip from Door closed to Door open, then test Single glass with Heavy drapes.",
        rule: "An open door lowers boom and echo (though neighboring rooms aren't modeled); curtains never substitute for bass traps.",
        physics: "Octave-band absorption synced to SweepSpot's openings model (DOOR, OPEN_DOORWAY, GLASS_SINGLE/DOUBLE, DRAPES_HEAVY, layered 1−(1−αg)(1−αd)); 63 Hz extrapolated.",
        keys: &[
            (0, "Violet = bass wave (long)", 2),
            (0, "Blue = treble wave (short)", 0),
            (0, "Green = escaped into next room", 3),
        ],
    },
    // 26: Sub Delay vs. Distance
    GuideSpec {
        headline: "A tape measure misses hidden filter lag",
        body: "Active subwoofers run the signal through a low-pass filter and often DSP processing before air even moves. That adds several extra milliseconds of delay — so even a sub sitting closer than your mains often needs the mains to wait.",
        try_it: "Click Sub 1 m close, then toggle Match delay to watch the hidden red filter bar get aligned.",
        rule: "Use a sweep measurement (not just a ruler) to set sub delay so mains and sub arrive together at the crossover.",
        physics: "An LR24 low-pass at 80 Hz has ~5.6 ms group delay relative to full-range mains (matched HPF cancels that offset). Real hidden lag comes from ADC/DSP (~2–5 ms) or double-filtering, on top of Δd / 343 m/s.",
        keys: &[
            (0, "Blue / violet bars = physical travel time", 0),
            (0, "Red bar = hidden filter & DSP delay", 1),
            (0, "Green bar = added delay to align arrival", 3),
        ],
    },
    // 27: Asymmetric Walls
    GuideSpec {
        headline: "Uneven walls pull the sound off-center",
        body: "When one speaker sits close to a solid wall and the other faces an open doorway or a farther wall, they stop sounding like a matched pair. One side gets louder bass and sharper early reflections, pulling voices sideways and tilting tone.",
        try_it: "Click Open right or drag L speaker close to the wall, then turn Mirror lock on to restore balance.",
        rule: "Keep left and right speakers equally far from matching walls whenever the room layout allows it.",
        physics: "Nearby walls raise low-end boundary loading and add a fast side reflection; asymmetric loading imbalances L/R level and comb structure.",
        keys: &[
            (0, "Left speaker & its wall bounce (blue)", 0),
            (0, "Right speaker & its wall bounce (red)", 1),
            (0, "Image dot = perceived voice centre", 3),
        ],
    },
    // 28: House Curve & Volume
    GuideSpec {
        headline: "Quiet flat sound feels thin to human ears",
        body: "Your ears lose sensitivity to deep bass far faster than to voices when you turn the volume down. A system tuned ruler-flat for loud movies sounds lean late at night unless you add a gentle downward-tilted bass boost.",
        try_it: "Select Night (62), notice the missing bass, then toggle House curve on to restore natural balance.",
        rule: "A gentle +4 to +6 dB bass tilt ('house curve') sounds warmer and more natural at normal living-room volumes.",
        physics: "Inspired by ISO 226 equal-loudness contours relative to 85 dB SPL, paired with a smooth shelf + tilt target curve.",
        keys: &[
            (1, "Dashed gray = flat 85 dB target", 5),
            (0, "Solid line = perceived balance at your volume", 4),
            (0, "Bottom bars = bass, mids & air balance", 2),
        ],
    },
    // 29: Crossover Slopes
    GuideSpec {
        headline: "Slopes decide polarity & save small cones",
        body: "Running small speakers without a high-pass filter makes them fight deep bass right alongside the sub. Matching Linkwitz-Riley slopes hand off cleanly — but LR12 puts the two waves opposite in phase (needing a 180° flip), while LR24 sums flat right out of the box.",
        try_it: "Pick LR12 and watch the dip at 80 Hz vanish when you flip 180°. Then try LR24 without flipping.",
        rule: "Use LR24 (24 dB/oct) when possible: it sums flat with normal polarity and protects small main woofers best.",
        physics: "Exact 2nd-order (LR12: HP+LP nulls at r=1) and 4th-order (LR24: |HP+LP|=1 at all r) Linkwitz-Riley transfer sums.",
        keys: &[
            (0, "Blue = mains high-pass curve", 0),
            (1, "Violet = sub low-pass curve", 2),
            (0, "Green/red = combined sum & 40 Hz stress bar", 3),
        ],
    },
    // 30: Decibel & Power Trap
    GuideSpec {
        headline: "Twice as loud needs 10× the watts, not 2×",
        body: "Human hearing compresses loudness logarithmically. Doubling amplifier power only buys +3 dB (a modest nudge). To make music feel genuinely twice as loud (+10 dB), your amp has to deliver ten times the watts — from 10 W to 100 W, then 1,000 W for 4×.",
        try_it: "Compare 10 W vs. 100 W vs. 1,000 W, then switch between 2 speakers playing music (+3 dB) and in-phase tones (+6 dB).",
        rule: "Chasing huge volume with bigger amps hits a brick wall fast — higher speaker sensitivity or sitting closer saves massive power.",
        physics: "ΔdB = 10·log₁₀(P₂/P₁); perceived loudness roughly doubles every +10 dB. At equal watts per speaker, uncorrelated sources sum +3 dB; coherent in-phase waves sum +6 dB.",
        keys: &[
            (0, "Red bar = amplifier watts (linear)", 1),
            (0, "Blue bar = decibel gain (log)", 0),
            (0, "Green bar = perceived loudness multiplier", 3),
        ],
    },
    // 31: Critical Distance
    GuideSpec {
        headline: "Turning down the volume never cuts echo",
        body: "Direct sound from a speaker gets quieter quickly as you back up (−6 dB every time distance doubles), while room echo spreads out nearly evenly everywhere. Past the equal point, the room echo actually beats the speaker — and lowering volume drops both together.",
        try_it: "Click Volume −10 dB and watch the D/R readout stay frozen. Then drag Seat closer than the amber line.",
        rule: "To hear clearer sound in an echoey room, sit closer or add absorption — turning the knob down never changes the ratio.",
        physics: "Critical distance d_c = 0.057·√(Q·V / RT60). Beyond d_c, the diffuse reverberant field dominates direct speaker sound.",
        keys: &[
            (0, "Blue rings = direct sound (fades fast)", 0),
            (0, "Red wash = room echo (flat everywhere)", 1),
            (1, "Amber line = equal point (critical distance)", 4),
        ],
    },
    // 32: 1% Gap Sound Leak
    GuideSpec {
        headline: "A 1% crack ruins a 45 dB solid door",
        body: "Soundproofing and echo absorption are completely different jobs. Soft foam absorbs room echo yet lets noise walk right through. Even worse, a tiny 1% air gap under a heavy airtight door leaks so much energy that it drops the door from 45 dB blocked down to ~20 dB.",
        try_it: "Select Solid door, move Gap from 0.0% to just 1.0%, and watch 25 dB of quiet vanish immediately. Then try Foam.",
        rule: "Stop outside noise with heavy mass and airtight weatherstripping; use soft foam and panels only to calm echo inside the room.",
        physics: "Area-weighted transmission loss: τ_eff = (1 − f)·10^(−TL/10) + f, TL_eff = −10·log₁₀(τ_eff).",
        keys: &[
            (0, "Blue waves = noise on the loud side", 0),
            (0, "Right waves = energy leaking through crack", 1),
            (0, "Chart cliff = steep loss from tiny gaps", 4),
        ],
    },
    // 33: Two Speakers in Mono
    GuideSpec {
        headline: "Two speakers on one voice fight off-axis",
        body: "When two speakers play the exact same mono voice, their waves only arrive together on the exact centerline. Move your head just a few centimeters sideways and one speaker arrives slightly late — carving deep hollow notches right across speech and cymbals.",
        try_it: "Compare 1 center (flat everywhere!) with 2 close (0.5 m) while dragging Head just 10 cm left or right.",
        rule: "One dedicated center speaker stays smooth across a whole couch; dual side-by-side speakers playing mono blur off-center seats.",
        physics: "Two coherent equal-level sources produce periodic comb nulls at f = (2k+1)·c / (2Δd) where Δd is the path-length difference.",
        keys: &[
            (0, "Blue & red waves = two identical mono copies", 0),
            (1, "Dashed gray = single center speaker (flat)", 5),
            (0, "Solid line = hollow comb dips off center", 1),
        ],
    },
];
