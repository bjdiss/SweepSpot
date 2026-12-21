//! Simple visual guide copy for Sound lab modules 34–39.

use super::guides::GuideSpec;

pub(super) const GUIDES_PRACTICAL: [GuideSpec; 6] = [
    // 34: Baffle Step
    GuideSpec {
        headline: "Narrow boxes lose 6 dB of bass away from walls",
        body: "High notes bounce straight forward off a speaker's front face (half-space). Low notes are wider than the box, so they wrap behind it and spread in every direction — losing 6 dB out front unless the speaker's crossover compensates for it (or a wall behind bounces it back).",
        try_it: "Keep Internal EQ on and toggle On wall to hear why free-space speakers get muddy flush on a wall.",
        rule: "Free-space bookshelf speakers include baffle-step EQ; pull them off walls unless they have a wall-boundary switch.",
        physics: "Smooth 4π→2π transition centered around f_b ≈ 115 ÷ baffle width (m): exact −6.02 dB shelf at low frequencies.",
        keys: &[
            (0, "Violet rings = bass wrapping behind box (4π)", 2),
            (0, "Blue arcs = mids/highs pushed forward (2π)", 0),
            (1, "Dashed gray = raw uncompensated baffle step", 5),
        ],
    },
    // 35: Absorption vs. Diffusion
    GuideSpec {
        headline: "Absorb close echoes; scatter far walls",
        body: "Panels suck sound energy out of the room — great at close side walls, but too many make a room feel dead and boxy. A Quadratic Residue Diffuser (QRD) keeps the energy alive while breaking one sharp echo into many soft, evenly spaced bounces.",
        try_it: "Flip Bare wall → Absorber → QRD diffuser, then slide Depth to shift the scattering band lower.",
        rule: "Use absorbers for early first reflections; use diffusers on far rear walls to tame slapback without killing life.",
        physics: "Prime-7 Schroeder QRD sequence [0,1,4,2,2,4,1]: d_k = (s_k / 7)·λ₀/2, so lower cutoff f₀ = 4c ÷ (14·d_max).",
        keys: &[
            (0, "Red = sharp bare-wall echo spike", 1),
            (0, "Green = energy removed by absorber", 3),
            (0, "Violet = QRD scatters energy smoothly", 2),
        ],
    },
    // 36: Sensitivity & Headroom
    GuideSpec {
        headline: "Speaker sensitivity beats giant amp watts",
        body: "People agonize over 80 W vs. 160 W amps (+3 dB), while ignoring speaker sensitivity. Jumping from 84 dB to 90 dB sensitivity cuts the required amplifier power by 4×! And music peaks jump 12–20 dB above average loudness, causing small amps to clip unexpectedly.",
        try_it: "Toggle +20 dB cinema peaks with 80 W and 86 dB speakers, then slide Sens up to 92 dB.",
        rule: "Check sensitivity and seating distance first — +6 dB more sensitivity equals a 4× bigger amplifier.",
        physics: "Single speaker: SPL = Sens(2.83V/1m) + 10·log₁₀(W) − 20·log₁₀(r). Clipping occurs when Avg + Crest > Max SPL.",
        keys: &[
            (0, "Blue bar = average listening loudness (78 dB)", 0),
            (0, "Amber bar = transient peak demand", 4),
            (0, "Right bar = amp ceiling (red = clipping)", 1),
        ],
    },
    // 37: Cabin / Room Gain
    GuideSpec {
        headline: "Tiny rooms turn into bass pressure chambers",
        body: "Below a room's lowest standing-wave pitch (f₁ = 343 ÷ 2L), waves no longer fit back and forth. Instead, the whole room squeezes evenly like a bicycle pump, boosting deep bass up to +12 dB per octave — exactly why cars and small studies make tiny subs dig to 20 Hz.",
        try_it: "Click Car (2.4 m) and compare Sealed vs. Leaky drywall to see how wall stiffness traps deep pressure.",
        rule: "Sealed subs pair naturally with small rooms: their −12 dB/oct roll-off cancels the room's +12 dB/oct rise.",
        physics: "Ideal sealed room gain rises as +12 dB/oct below f₁ = c ÷ (2L). Drywall flex and door gaps vent pressure below ~28 Hz.",
        keys: &[
            (1, "Dashed gray = sealed sub in open air", 5),
            (0, "Violet = room pressurization boost", 2),
            (0, "Green = combined flat in-room bass", 3),
        ],
    },
    // 38: Smoothing & Raw Sweeps
    GuideSpec {
        headline: "Never EQ raw measurement grass",
        body: "An unsmoothed room sweep looks terrifying because sharp cancellations plunge −13 dB over a razor-thin pitch slice. Your ears naturally blur narrow dips across frequency bands, so applying fractional-octave smoothing shows what you actually hear — and prevents brutal over-EQing.",
        try_it: "Flip Raw → 1/12 oct → 1/3 oct → Psychoacoustic, then toggle Over-EQ raw dips.",
        rule: "Use 1/6 to 1/3 octave (or psychoacoustic) smoothing to judge tonal balance, and only cut broad bumps.",
        physics: "Power-averaged fractional-octave smoothing: 10·log₁₀(mean of 10^(dB/10) across ±width/2 octaves).",
        keys: &[
            (0, "Faint gray = raw unsmoothed sweep", 5),
            (0, "Bright curve = smoothed perceived trend", 3),
            (0, "Bottom-left = resulting EQ filter curve", 1),
        ],
    },
    // 39: Pink vs. White Noise
    GuideSpec {
        headline: "White noise sounds harsh because octaves double",
        body: "White noise puts equal energy into every single Hertz. Because each higher octave holds twice as many Hertz (100–200 Hz = 100 Hz; 5k–10k Hz = 5,000 Hz!), white noise tilts +3 dB/octave brighter to your ears. Pink noise drops −3 dB/octave per Hz so every octave feels flat and equal.",
        try_it: "Select White noise, then switch between Octave RTA view and Per-Hz FFT view — watch who turns flat!",
        rule: "Use pink noise for EQ checks and level matching; white noise is mainly for linear FFT lab tests.",
        physics: "PSD per Hz: White 0, Pink −3.01, Brown −6.02 dB/oct. Per octave band (∝ f): add +3.01 dB/oct → Pink is 0.0 dB/oct.",
        keys: &[
            (0, "Red = White (flat FFT, bright hiss)", 1),
            (0, "Green = Pink (flat RTA, balanced)", 3),
            (0, "Violet = Brown (warm waterfall rumble)", 2),
        ],
    },
];
