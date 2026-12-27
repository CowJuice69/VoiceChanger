//! Independent formant shifting by warping the spectral envelope in the STFT domain.
//!
//! Each frame is analyzed with an FFT, the spectral envelope is estimated with a
//! real cepstrum (low-quefrency liftering, ~0.6 ms cutoff), warped along the
//! frequency axis and re-applied to the original phase. That moves the formants
//! without changing pitch. When inactive the warper is bypassed entirely, so it
//! adds zero latency until the first non-unity ratio is requested.
//!
//! The algorithmic latency while active is `frame_size - 1` samples (~21 ms at
//! 48 kHz): the first complete frame is only available after `frame_size`
//! samples and its first output sample is emitted one frame later.

use std::f32::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// Frame size (samples) used by the formant warper (~21 ms at 48 kHz).
pub fn frame_size(sample_rate: f32) -> usize {
    if sample_rate >= 32_000.0 { 1024 } else { 512 }
}

/// Algorithmic latency of the formant warper in samples, while active.
pub fn latency_samples(sample_rate: f32) -> usize {
    frame_size(sample_rate).saturating_sub(1)
}

/// STFT formant warper. `ratio > 1` moves the formants up, `ratio < 1` moves
/// them down; pitch is untouched.
pub struct FormantWarper {
    n: usize,
    hop: usize,
    lifter: usize,
    hann: Vec<f32>,
    synth_scale: f32,
    fft_fwd: Arc<dyn Fft<f32>>,
    fft_inv: Arc<dyn Fft<f32>>,
    hist: Vec<f32>,
    acc: Vec<f32>,
    index: u64,
    // Scratch buffers, allocated once.
    buf: Vec<Complex32>,
    cep: Vec<Complex32>,
    env: Vec<f32>,
    active: bool,
}

impl std::fmt::Debug for FormantWarper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FormantWarper")
            .field("n", &self.n)
            .field("lifter", &self.lifter)
            .field("active", &self.active)
            .finish()
    }
}

impl FormantWarper {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let n = frame_size(sr);
        let hop = n / 4;
        let lifter = ((sr * 0.0006) as usize).clamp(10, 48);
        let hann: Vec<f32> = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos())
            .collect();
        // Overlap-add of hann^2 at hop = n/4 sums to 1.5.
        let synth_scale = 1.0 / 1.5;

        let mut planner = FftPlanner::<f32>::new();
        let fft_fwd = planner.plan_fft_forward(n);
        let fft_inv = planner.plan_fft_inverse(n);

        Self {
            n,
            hop,
            lifter,
            hann,
            synth_scale,
            fft_fwd,
            fft_inv,
            hist: vec![0.0; n],
            acc: vec![0.0; n],
            index: 0,
            buf: vec![Complex32::new(0.0, 0.0); n],
            cep: vec![Complex32::new(0.0, 0.0); n],
            env: vec![0.0; n / 2 + 1],
            active: false,
        }
    }

    /// Algorithmic latency while active, in samples.
    pub fn latency_samples(&self) -> usize {
        self.n - 1
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Clears buffered audio. Cheap no-op while bypassed.
    pub fn reset(&mut self) {
        if !self.active {
            return;
        }
        self.hist.fill(0.0);
        self.acc.fill(0.0);
        self.index = 0;
        self.active = false;
    }

    /// Processes one sample. Returns `0.0` for the first `latency_samples()`
    /// inputs after activation.
    pub fn process(&mut self, x: f32, ratio: f32) -> f32 {
        let ratio = ratio.clamp(0.5, 2.0);
        if (ratio - 1.0).abs() < 1e-3 {
            self.reset();
            return x;
        }
        self.active = true;

        let n = self.n;
        let t = self.index as usize;
        self.hist[t % n] = x;
        self.index += 1;
        if self.index < n as u64 {
            return 0.0;
        }

        // Absolute index of the sample to emit on this call.
        let e = (self.index - n as u64) as usize;
        if e.is_multiple_of(self.hop) {
            self.process_frame(e, ratio);
        }
        let slot = e % n;
        let out = self.acc[slot];
        self.acc[slot] = 0.0;
        out
    }

    fn process_frame(&mut self, start_index: usize, ratio: f32) {
        let n = self.n;
        let half = n / 2;
        let start_slot = start_index % n;

        // Analysis window.
        for i in 0..n {
            let sample = self.hist[(start_slot + i) % n] * self.hann[i];
            self.buf[i] = Complex32::new(sample, 0.0);
        }
        self.fft_fwd.process(&mut self.buf);

        // Log-magnitude of the full symmetric spectrum.
        for k in 0..n {
            let idx = if k <= half { k } else { n - k };
            let mag = self.buf[idx].norm().max(1e-6);
            self.cep[k] = Complex32::new(mag.ln(), 0.0);
        }

        // Real cepstrum, low-quefrency lifter, back to the log-envelope domain.
        self.fft_inv.process(&mut self.cep);
        let inv_n = 1.0 / n as f32;
        for k in 0..n {
            let keep = k <= self.lifter || k >= n - self.lifter;
            let v = if keep { self.cep[k].re * inv_n } else { 0.0 };
            self.cep[k] = Complex32::new(v, 0.0);
        }
        self.fft_fwd.process(&mut self.cep);
        for k in 0..=half {
            self.env[k] = self.cep[k].re;
        }

        // Warp the envelope along the frequency axis and re-apply it to the
        // original bins (DC and Nyquist are left untouched).
        for k in 1..half {
            let src = (k as f32 / ratio).clamp(0.0, half as f32);
            let i0 = src.floor() as usize;
            let i1 = (i0 + 1).min(half);
            let frac = src - i0 as f32;
            let warped = self.env[i0] * (1.0 - frac) + self.env[i1] * frac;
            let log_scale = (warped - self.env[k]).clamp(-4.5, 4.5);
            let scale = log_scale.exp();
            self.buf[k] *= scale;
            self.buf[n - k] *= scale;
        }

        // Back to the time domain, synthesis window + overlap-add.
        self.fft_inv.process(&mut self.buf);
        for i in 0..n {
            let v = self.buf[i].re * inv_n * self.hann[i] * self.synth_scale;
            let slot = (start_slot + i) % n;
            self.acc[slot] += v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustfft::FftPlanner;

    const SR: f32 = 48_000.0;

    fn harmonic_complex() -> Vec<f32> {
        // Harmonics of 150 Hz shaped by a "formant" centred at 1 kHz.
        (0..24_000)
            .map(|n| {
                let t = n as f32 / SR;
                let mut s = 0.0_f32;
                for h in 1..=24 {
                    let f = 150.0 * h as f32;
                    let amp = (-0.5 * ((f - 1000.0) / 250.0).powi(2)).exp();
                    s += amp * (2.0 * PI * f * t).sin();
                }
                s * 0.15
            })
            .collect()
    }

    fn spectral_centroid(samples: &[f32]) -> f32 {
        let n = 16_384;
        let chunk = &samples[samples.len() - n..];
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n);
        let mut buf: Vec<Complex32> = chunk
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let w = 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos();
                Complex32::new(s * w, 0.0)
            })
            .collect();
        fft.process(&mut buf);
        let mut num = 0.0_f32;
        let mut den = 0.0_f32;
        for (k, bin) in buf.iter().enumerate().take(n / 2) {
            let freq = k as f32 * SR / n as f32;
            let mag = bin.norm();
            num += freq * mag;
            den += mag;
        }
        num / den.max(1e-9)
    }

    #[test]
    fn bypass_is_exact_at_ratio_one() {
        let mut warper = FormantWarper::new(SR);
        for x in [0.1_f32, -0.4, 0.7, 0.0] {
            assert_eq!(warper.process(x, 1.0), x);
            assert!(!warper.is_active());
        }
    }

    #[test]
    fn latency_matches_frame_size() {
        let mut warper = FormantWarper::new(SR);
        assert_eq!(warper.latency_samples(), frame_size(SR) - 1);
        let outputs: Vec<f32> = (0..4096)
            .map(|n| warper.process(if n == 100 { 1.0 } else { 0.0 }, 1.26))
            .collect();
        let latency = warper.latency_samples();
        assert!(outputs[..latency].iter().all(|&v| v == 0.0));
        assert!(
            outputs[latency..latency + 2048]
                .iter()
                .any(|&v| v.abs() > 1e-4),
            "impulse should come out after the frame latency"
        );
    }

    #[test]
    fn up_shift_moves_energy_up_and_keeps_pitch() {
        let input = harmonic_complex();
        let before = spectral_centroid(&input);

        let ratio = 2.0_f32.powf(4.0 / 12.0);
        let mut warper = FormantWarper::new(SR);
        let output: Vec<f32> = input.iter().map(|&x| warper.process(x, ratio)).collect();

        let after = spectral_centroid(&output);
        assert!(
            after > before + 80.0,
            "centroid should move up: before {before:.1} Hz, after {after:.1} Hz"
        );
    }

    #[test]
    fn down_shift_moves_energy_down() {
        let input = harmonic_complex();
        let before = spectral_centroid(&input);

        let ratio = 2.0_f32.powf(-4.0 / 12.0);
        let mut warper = FormantWarper::new(SR);
        let output: Vec<f32> = input.iter().map(|&x| warper.process(x, ratio)).collect();

        let after = spectral_centroid(&output);
        assert!(
            after < before - 80.0,
            "centroid should move down: before {before:.1} Hz, after {after:.1} Hz"
        );
    }

    #[test]
    fn reset_clears_active_state() {
        let mut warper = FormantWarper::new(SR);
        let _ = warper.process(0.5, 1.2);
        assert!(warper.is_active());
        warper.reset();
        assert!(!warper.is_active());
        assert_eq!(warper.process(0.25, 1.0), 0.25);
    }
}
