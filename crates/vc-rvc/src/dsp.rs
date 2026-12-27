//! DSP helpers for the RVC pipeline: resampling, the RMVPE log-mel front-end,
//! pitch decoding/quantization and noise generation.

use std::f32::consts::PI;
use std::f64::consts::PI as PI64;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// Sample rate used by the content encoder and pitch extractor.
pub const SR_16K: u32 = 16_000;
/// Hop between HuBERT/ContentVec frames at 16 kHz (50 fps).
pub const HOP_HUBERT: usize = 320;
/// Hop between RVC pitch/frame steps at 16 kHz (100 fps / 10 ms).
pub const HOP_PITCH: usize = 160;
/// Frames per second of the RVC generator (`100` for all RVC models: the
/// generator hop length is `sample_rate / 100`).
pub const RVC_FPS: f32 = 100.0;

pub const F0_MIN: f32 = 50.0;
pub const F0_MAX: f32 = 1100.0;
pub const F0_BIN: f32 = 256.0;
pub const RMVPE_THRESHOLD: f32 = 0.03;

const N_MELS: usize = 128;
const N_FFT: usize = 1024;
const MEL_HOP: usize = 160;
const FMIN: f64 = 30.0;
const FMAX: f64 = 8000.0;
const RMVPE_BINS: usize = 360;
const CENTS_OFFSET: f64 = 1997.379408437619;

/// Resamples mono f32 audio between two sample rates. Uses a windowed-sinc
/// FIR low-pass when downsampling and linear interpolation for the rate
/// conversion (adequate for voice bandwidth; not a mastering-grade resampler).
pub fn resample(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    let filtered;
    let src: &[f32] = if to_rate < from_rate {
        filtered = lowpass(input, 0.45 * to_rate as f64, from_rate as f64);
        &filtered
    } else {
        input
    };
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) * to_rate as f64 / from_rate as f64).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let i0 = pos.floor() as usize;
        let frac = pos - i0 as f64;
        let a = src.get(i0).copied().unwrap_or(0.0);
        let b = src.get(i0 + 1).copied().unwrap_or(a);
        out.push((a as f64 * (1.0 - frac) + b as f64 * frac) as f32);
    }
    out
}

/// 31-tap Hamming-windowed sinc low-pass. Edge samples are clamped.
fn lowpass(input: &[f32], cutoff_hz: f64, sample_rate: f64) -> Vec<f32> {
    let taps = 31usize;
    let half = (taps / 2) as isize;
    let fc = (cutoff_hz / sample_rate).clamp(1e-4, 0.49);
    let mut kernel = vec![0.0_f64; taps];
    let mut sum = 0.0_f64;
    for (n, tap) in kernel.iter_mut().enumerate() {
        let x = (n as isize - half) as f64;
        let sinc = if x == 0.0 {
            2.0 * fc
        } else {
            (2.0 * PI64 * fc * x).sin() / (PI64 * x)
        };
        let window = 0.54 - 0.46 * (2.0 * PI64 * n as f64 / (taps as f64 - 1.0)).cos();
        *tap = sinc * window;
        sum += *tap;
    }
    for tap in &mut kernel {
        *tap /= sum;
    }
    let len = input.len();
    (0..len)
        .map(|i| {
            let mut acc = 0.0_f64;
            for (n, &tap) in kernel.iter().enumerate() {
                let idx = (i as isize + n as isize - half).clamp(0, len as isize - 1) as usize;
                acc += tap * input[idx] as f64;
            }
            acc as f32
        })
        .collect()
}

fn hz_to_mel_htk(freq: f64) -> f64 {
    2595.0 * (1.0 + freq / 700.0).log10()
}

fn mel_to_hz_htk(mel: f64) -> f64 {
    700.0 * (10.0_f64.powf(mel / 2595.0) - 1.0)
}

/// librosa-compatible HTK mel filterbank (128 mels, 30..8000 Hz, Slaney
/// normalization) matching `MelSpectrogram` in the RMVPE reference code.
fn mel_filterbank(sr: f64, n_fft: usize, n_mels: usize, fmin: f64, fmax: f64) -> Vec<f32> {
    let n_bins = 1 + n_fft / 2;
    let fft_freqs: Vec<f64> = (0..n_bins).map(|k| k as f64 * sr / n_fft as f64).collect();
    let mel_min = hz_to_mel_htk(fmin);
    let mel_max = hz_to_mel_htk(fmax);
    let n_pts = n_mels + 2;
    let hz_pts: Vec<f64> = (0..n_pts)
        .map(|i| {
            let mel = mel_min + (mel_max - mel_min) * i as f64 / (n_pts as f64 - 1.0);
            mel_to_hz_htk(mel)
        })
        .collect();
    let mut weights = vec![0.0_f32; n_mels * n_bins];
    for m in 0..n_mels {
        let f_left = hz_pts[m];
        let f_center = hz_pts[m + 1];
        let f_right = hz_pts[m + 2];
        let norm = 2.0 / (f_right - f_left);
        for (k, &freq) in fft_freqs.iter().enumerate() {
            let lower = (freq - f_left) / (f_center - f_left);
            let upper = (f_right - freq) / (f_right - f_center);
            let w = lower.min(upper).max(0.0);
            weights[m * n_bins + k] = (w * norm) as f32;
        }
    }
    weights
}

/// Reflect padding compatible with `torch.nn.functional.pad(mode="reflect")`
/// (the edge value is not repeated).
fn reflect_pad(audio: &[f32], pad: usize) -> Vec<f32> {
    let n = audio.len();
    if n == 0 {
        return vec![0.0; pad * 2];
    }
    if n == 1 {
        return vec![audio[0]; 1 + 2 * pad];
    }
    let pad = pad.min(n - 1);
    let mut out = Vec::with_capacity(n + 2 * pad);
    for j in (1..=pad).rev() {
        out.push(audio[j]);
    }
    out.extend_from_slice(audio);
    for j in 0..pad {
        out.push(audio[n - 2 - j]);
    }
    out
}

/// Log-mel front-end of RMVPE (16 kHz, n_fft 1024, hop 160, 128 HTK mels,
/// 30..8000 Hz, center=True with reflect padding).
pub struct MelFrontend {
    n_fft: usize,
    hop: usize,
    window: Vec<f32>,
    basis: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
}

impl MelFrontend {
    pub fn new() -> Self {
        let n_fft = N_FFT;
        let window: Vec<f32> = (0..n_fft)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n_fft as f32).cos())
            .collect();
        let basis = mel_filterbank(SR_16K as f64, n_fft, N_MELS, FMIN, FMAX);
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n_fft);
        Self {
            n_fft,
            hop: MEL_HOP,
            window,
            basis,
            fft,
        }
    }

    /// Returns `(mel, n_frames)` where `mel` is row-major `[128][n_frames]`
    /// (`mel[m * n_frames + t]`) and `n_frames = samples / hop + 1`.
    pub fn log_mel(&self, audio: &[f32]) -> (Vec<f32>, usize) {
        let n_fft = self.n_fft;
        let padded = reflect_pad(audio, n_fft / 2);
        let n_frames = if padded.len() >= n_fft {
            1 + (padded.len() - n_fft) / self.hop
        } else {
            0
        };
        let bins = n_fft / 2 + 1;
        let mut mel = vec![0.0_f32; N_MELS * n_frames];
        let mut buf = vec![Complex32::new(0.0, 0.0); n_fft];
        let mut mag = vec![0.0_f32; bins];
        for t in 0..n_frames {
            let start = t * self.hop;
            for i in 0..n_fft {
                buf[i] = Complex32::new(padded[start + i] * self.window[i], 0.0);
            }
            self.fft.process(&mut buf);
            for k in 0..bins {
                mag[k] = buf[k].norm();
            }
            for m in 0..N_MELS {
                let row = &self.basis[m * bins..(m + 1) * bins];
                let mut acc = 0.0_f32;
                for k in 0..bins {
                    acc += row[k] * mag[k];
                }
                mel[m * n_frames + t] = acc.max(1e-5).ln();
            }
        }
        (mel, n_frames)
    }
}

impl Default for MelFrontend {
    fn default() -> Self {
        Self::new()
    }
}

/// Pads (with reflect, like the RMVPE reference) the time axis of a
/// `[128][n_frames]` mel spectrogram to a multiple of 32 frames, as required
/// by the RMVPE UNet.
pub fn pad_mel_to_multiple_of_32(mel: &[f32], n_frames: usize) -> (Vec<f32>, usize) {
    let padded_frames = 32 * ((n_frames.saturating_sub(1)) / 32 + 1);
    if padded_frames == n_frames {
        return (mel.to_vec(), n_frames);
    }
    let pad = padded_frames - n_frames;
    let mut out = vec![0.0_f32; N_MELS * padded_frames];
    for m in 0..N_MELS {
        let src = &mel[m * n_frames..(m + 1) * n_frames];
        let dst = &mut out[m * padded_frames..(m + 1) * padded_frames];
        dst[..n_frames].copy_from_slice(src);
        for i in 0..pad {
            let idx = n_frames.saturating_sub(2 + (i % n_frames.max(2)));
            dst[n_frames + i] = src[idx.min(n_frames - 1)];
        }
    }
    (out, padded_frames)
}

/// Decodes one RMVPE frame (360 salience bins) into f0 in Hz (0 = unvoiced),
/// replicating `RMVPE.decode` / `to_local_average_cents`.
pub fn rmvpe_decode_frame(salience: &[f32]) -> f32 {
    let mut best_idx = 0usize;
    let mut best_val = f32::MIN;
    for (i, &v) in salience.iter().enumerate() {
        if v > best_val {
            best_val = v;
            best_idx = i;
        }
    }
    if best_val <= RMVPE_THRESHOLD {
        return 0.0;
    }
    let start = best_idx as isize - 4;
    let end = best_idx as isize + 5;
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for idx in start..end {
        if !(0..RMVPE_BINS as isize).contains(&idx) {
            continue;
        }
        let weight = salience[idx as usize] as f64;
        let cents = 20.0 * idx as f64 + CENTS_OFFSET;
        num += weight * cents;
        den += weight;
    }
    if den <= 0.0 {
        return 0.0;
    }
    let cents = num / den;
    let f0 = 10.0 * 2.0_f64.powf(cents / 1200.0);
    if (f0 - 10.0).abs() < 1e-6 {
        0.0
    } else {
        f0 as f32
    }
}

/// Decodes an RMVPE output tensor `[n_frames][360]` into per-frame f0 (Hz).
pub fn rmvpe_f0(salience: &[f32], n_frames: usize) -> Vec<f32> {
    (0..n_frames)
        .map(|t| {
            let row = &salience[t * RMVPE_BINS..(t + 1) * RMVPE_BINS];
            rmvpe_decode_frame(row)
        })
        .collect()
}

/// RVC coarse pitch bin (1..=255) from an f0 value in Hz (already transposed),
/// matching the official `f0_to_coarse` formula (f0 50..1100 Hz, 256 bins).
pub fn f0_to_coarse(f0: f32) -> i64 {
    let f0_mel_min = 1127.0 * (1.0 + F0_MIN / 700.0).ln();
    let f0_mel_max = 1127.0 * (1.0 + F0_MAX / 700.0).ln();
    let mut mel = 1127.0 * (1.0 + f0.max(0.0) / 700.0).ln();
    if mel > 0.0 {
        mel = (mel - f0_mel_min) * (F0_BIN - 2.0) / (f0_mel_max - f0_mel_min) + 1.0;
    }
    mel.clamp(1.0, 255.0).round() as i64
}

/// Small deterministic xorshift RNG producing standard-normal samples for the
/// generator's latent noise input (`rnd`).
pub struct NoiseRng {
    state: u64,
}

impl NoiseRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    pub fn next_normal(&mut self) -> f32 {
        let u1 = self.next_uniform();
        let u2 = self.next_uniform();
        ((-2.0 * u1.ln()).sqrt() * (2.0 * PI64 * u2).cos()) as f32
    }

    pub fn fill_normal(&mut self, out: &mut [f32]) {
        for sample in out.iter_mut() {
            *sample = self.next_normal();
        }
    }
}

impl Default for NoiseRng {
    fn default() -> Self {
        Self::new(0x1234_5678_9ABC_DEF0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_preserves_duration_and_energy() {
        let rate = 48_000u32;
        let input: Vec<f32> = (0..rate)
            .map(|i| (2.0 * PI * 440.0 * i as f32 / rate as f32).sin() * 0.5)
            .collect();
        let down = resample(&input, 48_000, 16_000);
        assert_eq!(down.len(), 16_000);
        let up = resample(&down, 16_000, 48_000);
        assert_eq!(up.len(), 48_000);
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let (in_rms, out_rms) = (rms(&input), rms(&up[2000..46_000]));
        assert!(
            (out_rms / in_rms - 1.0).abs() < 0.15,
            "rms ratio {}",
            out_rms / in_rms
        );
    }

    #[test]
    fn resample_identity_and_empty() {
        assert_eq!(resample(&[], 48_000, 16_000), Vec::<f32>::new());
        assert_eq!(resample(&[0.1, 0.2], 48_000, 48_000), vec![0.1, 0.2]);
    }

    #[test]
    fn mel_filterbank_shape_and_energy() {
        let basis = mel_filterbank(16_000.0, 1024, 128, 30.0, 8000.0);
        assert_eq!(basis.len(), 128 * 513);
        assert!(basis.iter().all(|w| w.is_finite() && *w >= 0.0));
        let energy: f32 = basis.iter().sum();
        assert!(energy > 1.0, "filterbank seems empty: {energy}");
        // Band 0 is the lowest (30 Hz region): its weight at 8 kHz must be zero.
        assert_eq!(basis[512], 0.0);
    }

    #[test]
    fn log_mel_frame_count_matches_center_true() {
        let front = MelFrontend::new();
        let audio = vec![0.0_f32; 8320];
        let (mel, frames) = front.log_mel(&audio);
        assert_eq!(frames, 8320 / 160 + 1);
        assert_eq!(mel.len(), 128 * frames);
        assert!(mel.iter().all(|v| v.is_finite()));
        assert!(mel.iter().all(|&v| (v - 1e-5_f32.ln()).abs() < 1e-3));
    }

    #[test]
    fn mel_padding_is_multiple_of_32_and_keeps_original_frames() {
        let mel = vec![1.0_f32; 128 * 53];
        let (padded, frames) = pad_mel_to_multiple_of_32(&mel, 53);
        assert_eq!(frames, 64);
        assert_eq!(padded.len(), 128 * 64);
        for m in 0..128 {
            assert_eq!(&padded[m * 64..m * 64 + 53], &mel[m * 53..m * 53 + 53]);
        }
    }

    #[test]
    fn rmvpe_decode_peak_gives_expected_frequency() {
        // A salience peak at bin b should decode to 10 * 2^((20*b + offset)/1200).
        let b = 80usize;
        let mut salience = vec![0.0_f32; 360];
        salience[b] = 0.9;
        let f0 = rmvpe_decode_frame(&salience);
        let expected = 10.0 * 2.0_f64.powf((20.0 * b as f64 + CENTS_OFFSET) / 1200.0) as f32;
        assert!((f0 - expected).abs() < 0.5, "f0={f0} expected={expected}");
        // Low salience → unvoiced.
        let quiet = vec![0.01_f32; 360];
        assert_eq!(rmvpe_decode_frame(&quiet), 0.0);
    }

    #[test]
    fn coarse_pitch_mapping_is_clamped() {
        assert_eq!(f0_to_coarse(0.0), 1);
        assert_eq!(f0_to_coarse(20.0), 1);
        assert_eq!(f0_to_coarse(5000.0), 255);
        let mid = f0_to_coarse(300.0);
        assert!((60..=200).contains(&mid), "midi pitch bin {mid}");
        assert!(f0_to_coarse(300.0) > f0_to_coarse(150.0));
    }

    #[test]
    fn noise_rng_is_roughly_normal_and_deterministic() {
        let mut a = NoiseRng::new(42);
        let mut b = NoiseRng::new(42);
        let mut samples = vec![0.0_f32; 20_000];
        a.fill_normal(&mut samples);
        let mut other = vec![0.0_f32; 20_000];
        b.fill_normal(&mut other);
        assert_eq!(samples, other);
        let mean = samples.iter().sum::<f32>() / samples.len() as f32;
        let var = samples.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / samples.len() as f32;
        assert!(mean.abs() < 0.05, "mean {mean}");
        assert!((var - 1.0).abs() < 0.1, "var {var}");
    }
}
