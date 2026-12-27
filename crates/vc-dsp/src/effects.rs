//! Tone and creative effects: 3-band EQ, drive + ring-mod "robot" and a
//! compact Freeverb-style reverb.

use std::f32::consts::TAU;

/// Direct-form-II transposed biquad with normalized `a0 = 1`.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    pub const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn from_coeffs(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        let inv = 1.0 / a0;
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// RBJ low shelf (slope S = 1). `gain_db == 0` yields the identity.
    pub fn low_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        let (a, cosw, sinw) = shelf_base(sample_rate, freq, gain_db);
        let alpha = sinw * 0.5 * 2.0_f32.sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::from_coeffs(
            a * ((a + 1.0) - (a - 1.0) * cosw + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cosw),
            a * ((a + 1.0) - (a - 1.0) * cosw - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cosw + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cosw),
            (a + 1.0) + (a - 1.0) * cosw - two_sqrt_a_alpha,
        )
    }

    /// RBJ high shelf (slope S = 1).
    pub fn high_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        let (a, cosw, sinw) = shelf_base(sample_rate, freq, gain_db);
        let alpha = sinw * 0.5 * 2.0_f32.sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::from_coeffs(
            a * ((a + 1.0) + (a - 1.0) * cosw + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cosw),
            a * ((a + 1.0) + (a - 1.0) * cosw - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cosw + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cosw),
            (a + 1.0) - (a - 1.0) * cosw - two_sqrt_a_alpha,
        )
    }

    /// RBJ peaking EQ.
    pub fn peaking(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * (freq / sample_rate.max(1.0)).clamp(1e-4, 0.49);
        let cosw = w0.cos();
        let sinw = w0.sin();
        let alpha = sinw / (2.0 * q.max(0.1));
        Self::from_coeffs(
            1.0 + alpha * a,
            -2.0 * cosw,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cosw,
            1.0 - alpha / a,
        )
    }
}

fn shelf_base(sample_rate: f32, freq: f32, gain_db: f32) -> (f32, f32, f32) {
    let a = 10.0_f32.powf(gain_db / 40.0);
    let w0 = TAU * (freq / sample_rate.max(1.0)).clamp(1e-4, 0.49);
    (a, w0.cos(), w0.sin())
}

/// 3-band tone control: low shelf @ 250 Hz, peak @ 2.5 kHz (Q 0.9), high shelf
/// @ 6 kHz. Rebuilds coefficients only when the gains change.
pub struct ToneEq {
    sample_rate: f32,
    low: Biquad,
    mid: Biquad,
    high: Biquad,
    last: [f32; 3],
}

impl ToneEq {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate: sample_rate.max(1.0),
            low: Biquad::identity(),
            mid: Biquad::identity(),
            high: Biquad::identity(),
            last: [0.0; 3],
        }
    }

    pub fn reset(&mut self) {
        self.low.reset();
        self.mid.reset();
        self.high.reset();
    }

    /// Updates the band gains (dB). Cheap when values did not change.
    pub fn set(&mut self, low_db: f32, mid_db: f32, high_db: f32) {
        let wanted = [low_db, mid_db, high_db];
        if wanted
            .iter()
            .zip(self.last.iter())
            .all(|(a, b)| (a - b).abs() < 1e-4)
        {
            return;
        }
        self.last = wanted;
        let sr = self.sample_rate;
        self.low = if low_db.abs() < 1e-4 {
            Biquad::identity()
        } else {
            Biquad::low_shelf(sr, 250.0, low_db)
        };
        self.mid = if mid_db.abs() < 1e-4 {
            Biquad::identity()
        } else {
            Biquad::peaking(sr, 2500.0, 0.9, mid_db)
        };
        self.high = if high_db.abs() < 1e-4 {
            Biquad::identity()
        } else {
            Biquad::high_shelf(sr, 6000.0, high_db)
        };
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.low.process(x);
        let y = self.mid.process(y);
        self.high.process(y)
    }
}

/// Soft saturation ("drive") followed by an optional ring modulator for a
/// robotic flavour. `drive_db = 0` and `robot_mix = 0` is an exact passthrough.
#[derive(Clone, Debug)]
pub struct DriveRobot {
    phase: f32,
}

impl DriveRobot {
    pub fn new() -> Self {
        Self { phase: 0.0 }
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    pub fn process(&mut self, x: f32, drive_db: f32, robot_mix: f32, sample_rate: f32) -> f32 {
        let mut y = x;
        if drive_db > 0.01 {
            let gain = 10.0_f32.powf(drive_db / 20.0);
            let comp = gain.tanh().max(1e-3);
            y = (y * gain).tanh() / comp;
        }
        if robot_mix > 0.001 {
            self.phase += TAU * 55.0 / sample_rate.max(1.0);
            if self.phase >= TAU {
                self.phase -= TAU;
            }
            let carrier = self.phase.sin();
            let modulated = y * carrier * 1.6;
            y = y * (1.0 - robot_mix) + modulated * robot_mix;
        }
        y
    }
}

impl Default for DriveRobot {
    fn default() -> Self {
        Self::new()
    }
}

struct Comb {
    buffer: Vec<f32>,
    index: usize,
    store: f32,
}

impl Comb {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            index: 0,
            store: 0.0,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.store = 0.0;
        self.index = 0;
    }

    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buffer[self.index];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buffer[self.index] = x + self.store * feedback;
        self.index += 1;
        if self.index == self.buffer.len() {
            self.index = 0;
        }
        out
    }
}

struct Allpass {
    buffer: Vec<f32>,
    index: usize,
}

impl Allpass {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            index: 0,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }

    fn process(&mut self, x: f32) -> f32 {
        let delayed = self.buffer[self.index];
        let out = -x + delayed;
        self.buffer[self.index] = x + delayed * 0.5;
        self.index += 1;
        if self.index == self.buffer.len() {
            self.index = 0;
        }
        out
    }
}

/// Compact mono Freeverb-style reverb: 4 parallel damped comb filters followed
/// by 2 series allpass filters. `mix = 0` is an exact, zero-latency passthrough.
pub struct Reverb {
    combs: [Comb; 4],
    allpasses: [Allpass; 2],
    feedback: f32,
    damp: f32,
    input_scale: f32,
    wet_scale: f32,
    active: bool,
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        let scale = (sample_rate / 44_100.0).max(0.25);
        let scaled = |len: f32| (len * scale).round() as usize;
        Self {
            combs: [
                Comb::new(scaled(1116.0)),
                Comb::new(scaled(1188.0)),
                Comb::new(scaled(1277.0)),
                Comb::new(scaled(1356.0)),
            ],
            allpasses: [Allpass::new(scaled(556.0)), Allpass::new(scaled(441.0))],
            feedback: 0.88,
            damp: 0.2,
            input_scale: 0.07,
            wet_scale: 0.5,
            active: false,
        }
    }

    pub fn reset(&mut self) {
        for comb in &mut self.combs {
            comb.reset();
        }
        for allpass in &mut self.allpasses {
            allpass.reset();
        }
        self.active = false;
    }

    pub fn process(&mut self, x: f32, mix: f32) -> f32 {
        let mix = mix.clamp(0.0, 1.0);
        if mix <= 1e-4 {
            if self.active {
                self.reset();
            }
            return x;
        }
        self.active = true;

        let feed = x * self.input_scale;
        let mut wet = 0.0;
        for comb in &mut self.combs {
            wet += comb.process(feed, self.feedback, self.damp);
        }
        for allpass in &mut self.allpasses {
            wet = allpass.process(wet);
        }
        x + wet * self.wet_scale * mix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
    }

    fn sine(freq: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| 0.5 * (TAU * freq * n as f32 / SR).sin())
            .collect()
    }

    #[test]
    fn eq_identity_with_zero_gains() {
        let mut eq = ToneEq::new(SR);
        eq.set(0.0, 0.0, 0.0);
        for x in [0.2_f32, -0.7, 0.1] {
            assert_eq!(eq.process(x), x);
        }
    }

    #[test]
    fn eq_high_shelf_boosts_highs_and_leaves_lows() {
        let input = sine(8000.0, 48_000);
        let mut boosted = ToneEq::new(SR);
        boosted.set(0.0, 0.0, 9.0);
        let out: Vec<f32> = input.iter().map(|&x| boosted.process(x)).collect();
        let gain = rms(&out[24_000..]) / rms(&input[24_000..]);
        assert!(gain > 1.8, "expected > +5 dB at 8 kHz, got {:.2}x", gain);

        let low = sine(120.0, 48_000);
        let mut high_shelf_only = ToneEq::new(SR);
        high_shelf_only.set(0.0, 0.0, 9.0);
        let out_low: Vec<f32> = low.iter().map(|&x| high_shelf_only.process(x)).collect();
        let low_gain = rms(&out_low[24_000..]) / rms(&low[24_000..]);
        assert!(
            (low_gain - 1.0).abs() < 0.15,
            "120 Hz should stay roughly unchanged, got {low_gain:.2}x"
        );
    }

    #[test]
    fn eq_low_shelf_boosts_lows() {
        let input = sine(100.0, 48_000);
        let mut eq = ToneEq::new(SR);
        eq.set(9.0, 0.0, 0.0);
        let out: Vec<f32> = input.iter().map(|&x| eq.process(x)).collect();
        let gain = rms(&out[24_000..]) / rms(&input[24_000..]);
        assert!(gain > 1.8, "expected boost at 100 Hz, got {gain:.2}x");
    }

    #[test]
    fn drive_robot_passthrough_and_bounded_output() {
        let mut fx = DriveRobot::new();
        assert_eq!(fx.process(0.42, 0.0, 0.0, SR), 0.42);

        let mut fx = DriveRobot::new();
        let mut peak = 0.0_f32;
        for n in 0..48_000 {
            let x = (TAU * 220.0 * n as f32 / SR).sin() * 0.8;
            let y = fx.process(x, 12.0, 0.0, SR);
            peak = peak.max(y.abs());
        }
        assert!(peak.is_finite() && peak <= 1.01, "peak {peak}");

        let mut fx = DriveRobot::new();
        let a = fx.process(0.5, 0.0, 1.0, SR);
        let b = fx.process(0.5, 0.0, 1.0, SR);
        assert!(a.is_finite() && b.is_finite() && (a - b).abs() > 1e-5);
    }

    #[test]
    fn reverb_zero_mix_is_exact_passthrough() {
        let mut reverb = Reverb::new(SR);
        for x in [0.3_f32, -0.2, 0.0, 0.9] {
            assert_eq!(reverb.process(x, 0.0), x);
        }
    }

    #[test]
    fn reverb_produces_a_decaying_tail() {
        let mut reverb = Reverb::new(SR);
        let mut out = Vec::with_capacity(96_000);
        out.push(reverb.process(1.0, 0.5));
        for _ in 1..96_000 {
            out.push(reverb.process(0.0, 0.5));
        }
        let early = rms(&out[1..9_000]);
        let late = rms(&out[48_000..96_000]);
        assert!(
            early > 1e-4,
            "expected reverb energy after impulse, early={early}"
        );
        assert!(
            late > 1e-6,
            "expected a measurable tail after 1 s, late={late}"
        );
        assert!(
            late < early,
            "tail should decay (early={early}, late={late})"
        );
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn reverb_resets_when_mix_returns_to_zero() {
        let mut reverb = Reverb::new(SR);
        let _ = reverb.process(1.0, 0.5);
        assert_eq!(reverb.process(0.25, 0.0), 0.25);
        // Turning the reverb back on starts from silence (no stale tail).
        let out = reverb.process(0.0, 0.5);
        assert_eq!(out, 0.0);
    }
}
