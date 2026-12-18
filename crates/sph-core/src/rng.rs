//! Tiny deterministic RNG (xorshift64*) — enough for test noise and the simulator,
//! without pulling in a dependency.

#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// Stream number `stream` of `seed`: a generator of its own, so that how many numbers one
    /// stream has used changes nothing in another (`seed` and `stream` are mixed as in
    /// SplitMix64, so neighbouring streams are unrelated).
    pub fn stream(seed: u64, stream: u64) -> Self {
        fn mix(z: u64) -> u64 {
            let z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        Self::new(mix(seed ^ mix(stream)))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in [0, 1).
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [lo, hi).
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.uniform()
    }

    /// Standard normal (Box–Muller).
    pub fn gaussian(&mut self) -> f64 {
        let u1 = self.uniform().max(1e-300);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_of_one_seed_are_repeatable_and_unrelated() {
        let first = |seed, stream| Rng::stream(seed, stream).next_u64();
        assert_eq!(first(7, 3), first(7, 3));
        assert_ne!(first(7, 3), first(7, 4));
        assert_ne!(first(7, 3), first(8, 3));
        // Stream 0 is not the seed's own sequence, which picks the rotation of the ray directions.
        assert_ne!(first(7, 0), Rng::new(7).next_u64());
        // The first numbers of neighbouring streams are spread evenly over [0, 1), and one
        // stream's number says nothing about the next stream's.
        let n = 20_000u64;
        let u: Vec<f64> = (0..n).map(|k| Rng::stream(0x5EED_AC05, k).uniform()).collect();
        assert!(u.iter().all(|v| (0.0..1.0).contains(v)));
        let mean = u.iter().sum::<f64>() / n as f64;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
        for tenth in 0..10 {
            let share = u.iter().filter(|&&v| (v * 10.0) as usize == tenth).count() as f64 / n as f64;
            assert!((share - 0.1).abs() < 0.01, "tenth {tenth}: {share}");
        }
        let cov = u.windows(2).map(|w| (w[0] - 0.5) * (w[1] - 0.5)).sum::<f64>() / (n - 1) as f64;
        assert!(cov.abs() < 0.003, "{cov}");
    }
}
