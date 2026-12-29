//! RBJ Audio-EQ-Cookbook biquads: time-domain filtering (causal & zero-phase `filtfilt`),
//! complex frequency-response evaluation, and normalized coefficients for DSP export.

use rustfft::num_complex::Complex64;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Biquad {
    /// Unity pass-through biquad.
    pub const fn identity() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }
    }

    pub fn from_normalized(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self { b0, b1, b2, a1, a2 }
    }

    /// Normalized RBJ coefficients `(b0, b1, b2, a1, a2)` with `a0 = 1`.
    pub const fn coeffs(&self) -> (f64, f64, f64, f64, f64) {
        (self.b0, self.b1, self.b2, self.a1, self.a2)
    }

    fn normalized(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    fn sanitize_fs(fs: f64) -> f64 {
        if fs.is_finite() && fs > 10.0 {
            fs
        } else {
            48_000.0
        }
    }

    fn sanitize_f0(f0: f64, fs: f64) -> f64 {
        let hi = (0.49 * fs).max(2.0);
        if f0.is_finite() {
            f0.clamp(1.0, hi)
        } else {
            100.0_f64.min(hi)
        }
    }

    fn sanitize_q(q: f64) -> f64 {
        if q.is_finite() {
            q.clamp(0.1, 100.0)
        } else {
            0.707
        }
    }

    fn sanitize_gain(gain_db: f64) -> f64 {
        if gain_db.is_finite() {
            gain_db.clamp(-60.0, 60.0)
        } else {
            0.0
        }
    }

    pub fn lowpass(fs: f64, f0: f64, q: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        Self::normalized((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    pub fn highpass(fs: f64, f0: f64, q: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        Self::normalized((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    pub fn peaking(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let a = 10f64.powf(Self::sanitize_gain(gain_db) / 40.0);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        Self::normalized(1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a)
    }

    pub fn low_shelf(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let a = 10f64.powf(Self::sanitize_gain(gain_db) / 40.0);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        let beta = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            a * ((a + 1.0) - (a - 1.0) * c + beta),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - beta),
            (a + 1.0) + (a - 1.0) * c + beta,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - beta,
        )
    }

    pub fn high_shelf(fs: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let a = 10f64.powf(Self::sanitize_gain(gain_db) / 40.0);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        let beta = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            a * ((a + 1.0) + (a - 1.0) * c + beta),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - beta),
            (a + 1.0) - (a - 1.0) * c + beta,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - beta,
        )
    }

    /// First-order all-pass filter (0° at DC → −90° at `f0` → −180° at Nyquist, unity gain).
    pub fn allpass1(fs: f64, f0: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let t = (PI * Self::sanitize_f0(f0, fs) / fs).tan();
        let k = (t - 1.0) / (t + 1.0);
        Self { b0: k, b1: 1.0, b2: 0.0, a1: k, a2: 0.0 }
    }

    /// Second-order all-pass filter (0° at DC → −180° at `f0` → −360° at Nyquist, unity gain).
    pub fn allpass2(fs: f64, f0: f64, q: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        Self::normalized(1.0 - alpha, -2.0 * c, 1.0 + alpha, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    pub fn notch(fs: f64, f0: f64, q: f64) -> Self {
        let fs = Self::sanitize_fs(fs);
        let w = 2.0 * PI * Self::sanitize_f0(f0, fs) / fs;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * Self::sanitize_q(q));
        Self::normalized(1.0, -2.0 * c, 1.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    /// Complex transfer function `H(e^{jω})` at frequency `f` (Hz) for sample rate `fs`.
    #[inline]
    pub fn response(&self, f: f64, fs: f64) -> Complex64 {
        if !f.is_finite() || !fs.is_finite() || fs <= 0.0 {
            return Complex64::new(1.0, 0.0);
        }
        let w = 2.0 * PI * f / fs;
        let z1 = Complex64::from_polar(1.0, -w);
        let z2 = z1 * z1;
        let num = Complex64::new(self.b0, 0.0) + z1 * self.b1 + z2 * self.b2;
        let den = Complex64::new(1.0, 0.0) + z1 * self.a1 + z2 * self.a2;
        num / den
    }

    /// Filter `x` in place (transposed direct form II, zero initial state).
    pub fn process(&self, x: &mut [f64]) {
        let (mut z1, mut z2) = (0.0, 0.0);
        for v in x.iter_mut() {
            let input = *v;
            let out = self.b0 * input + z1;
            z1 = self.b1 * input - self.a1 * out + z2;
            z2 = self.b2 * input - self.a2 * out;
            *v = out;
        }
    }

    /// Transposed Direct Form II processing initialized to the DC steady state of `x[0]`,
    /// avoiding boundary step transients in forward–backward zero-phase filtering.
    fn process_with_dc_init(&self, x: &mut [f64]) {
        let denom = 1.0 + self.a1 + self.a2;
        let u0 = x.first().copied().unwrap_or(0.0);
        let (mut z1, mut z2) = if denom.abs() > 1e-12 && u0.is_finite() {
            let h_dc = (self.b0 + self.b1 + self.b2) / denom;
            ((h_dc - self.b0) * u0, (self.b2 - self.a2 * h_dc) * u0)
        } else {
            (0.0, 0.0)
        };
        for v in x.iter_mut() {
            let input = *v;
            let out = self.b0 * input + z1;
            z1 = self.b1 * input - self.a1 * out + z2;
            z2 = self.b2 * input - self.a2 * out;
            *v = out;
        }
    }

    /// Zero-phase forward–backward filtering (`filtfilt`) with odd-symmetric edge reflection
    /// and DC steady-state initialization.
    pub fn process_zero_phase(&self, x: &mut [f64]) {
        let n = x.len();
        if n < 4 {
            return;
        }
        let pad = 36.min(n - 1);
        let mut buf = Vec::with_capacity(n + 2 * pad);
        let x0 = x[0];
        let xn = x[n - 1];
        for i in (1..=pad).rev() {
            buf.push(2.0 * x0 - x[i]);
        }
        buf.extend_from_slice(x);
        for i in 1..=pad {
            buf.push(2.0 * xn - x[n - 1 - i]);
        }
        self.process_with_dc_init(&mut buf);
        buf.reverse();
        self.process_with_dc_init(&mut buf);
        buf.reverse();
        x.copy_from_slice(&buf[pad..pad + n]);
    }
}
