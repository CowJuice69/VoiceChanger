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

/// Resamples mono f32 audio between sample rates with a Kaiser-windowed sinc
/// interpolator (β = 10, 48 input samples half-width; for downsampling the
/// support is widened by `from / to` so the anti-alias transition stays
/// narrow), cutoff at 0.94 × the Nyquist rate of the lower rate. Coefficients
/// are normalized per phase (unity DC gain) and edges are clamped.
///
/// For 48 kHz → 16 kHz the passband stays within 0.1 dB up to 6.8 kHz (vs
/// -4 dB for the previous 31-tap + linear resampler) and aliases above 8 kHz
/// are attenuated by > 95 dB (vs -18 dB at 8.5 kHz). For 40 kHz → 48 kHz the
/// interpolation images are suppressed by > 100 dB and the passband droop is
/// removed.
pub fn resample(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    let out_len = ((input.len() as f64) * to_rate as f64 / from_rate as f64).round() as usize;
    if out_len == 0 {
        return Vec::new();
    }
    let divisor = gcd_u64(u64::from(from_rate), u64::from(to_rate));
    let up = u64::from(from_rate) / divisor;
    let down = u64::from(to_rate) / divisor;
    let half_eff: i64 = if from_rate > to_rate {
        (RESAMPLE_HALF_TAPS * i64::from(from_rate) + i64::from(to_rate) - 1)
            / i64::from(to_rate)
    } else {
        RESAMPLE_HALF_TAPS
    };
    let cutoff = RESAMPLE_CUTOFF * (f64::from(to_rate) / f64::from(from_rate)).min(1.0);
    let phases = down as usize;
    let kernels = if phases <= MAX_RESAMPLE_PHASES {
        (0..phases)
            .map(|phase| build_resample_kernel(phase as f64 / down as f64, half_eff, cutoff))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let len = input.len() as i64;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let position = i as u128 * u128::from(up);
        let base = (position / u128::from(down)) as i64;
        let phase = (position % u128::from(down)) as usize;
        let sample = if let Some(kernel) = kernels.get(phase) {
            convolve_kernel(input, base, kernel, half_eff, len)
        } else {
            // Extremely unusual rate pair (huge phase count): compute on the fly.
            let kernel =
                build_resample_kernel(phase as f64 / down as f64, half_eff, cutoff);
            convolve_kernel(input, base, &kernel, half_eff, len)
        };
        out.push(sample as f32);
    }
    out
}

/// Half-width of the resampler kernel in input samples (upsampling scale).
const RESAMPLE_HALF_TAPS: i64 = 48;
/// Kaiser window shape (≈ 100 dB stopband attenuation).
const RESAMPLE_BETA: f64 = 10.0;
/// Cutoff as a fraction of the lower-rate Nyquist frequency.
const RESAMPLE_CUTOFF: f64 = 0.94;
/// Phase tables above this size are computed on the fly instead of cached.
const MAX_RESAMPLE_PHASES: usize = 4096;

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let rem = a % b;
        a = b;
        b = rem;
    }
    a
}

fn bessel_i0(x: f64) -> f64 {
    let half_x = x * 0.5;
    let mut sum = 1.0;
    let mut term = 1.0;
    for k in 1..=80 {
        let ratio = half_x / k as f64;
        term *= ratio * ratio;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

fn build_resample_kernel(frac: f64, half_eff: i64, cutoff: f64) -> Vec<f64> {
    let i0_beta = bessel_i0(RESAMPLE_BETA);
    let count = (2 * half_eff) as usize;
    let mut kernel = Vec::with_capacity(count);
    let mut sum = 0.0_f64;
    for offset in 0..count {
        // Taps cover input samples `floor(t) - half_eff + 1 ..= floor(t) + half_eff`.
        let m = offset as i64 - half_eff + 1;
        let d = m as f64 - frac;
        let u = d / half_eff as f64;
        let coefficient = if u.abs() < 1.0 {
            let window = bessel_i0(RESAMPLE_BETA * (1.0 - u * u).sqrt()) / i0_beta;
            let arg = PI64 * cutoff * d;
            let sinc = if arg.abs() < 1e-12 {
                1.0
            } else {
                arg.sin() / arg
            };
            cutoff * sinc * window
        } else {
            0.0
        };
        kernel.push(coefficient);
        sum += coefficient;
    }
    if sum != 0.0 {
        for coefficient in &mut kernel {
            *coefficient /= sum;
        }
    }
    kernel
}

fn convolve_kernel(input: &[f32], base: i64, kernel: &[f64], half_eff: i64, len: i64) -> f64 {
    let first = base - half_eff + 1;
    let mut acc = 0.0_f64;
    if first >= 0 && base + half_eff < len {
        let start = first as usize;
        let slice = &input[start..start + kernel.len()];
        for (&sample, &coefficient) in slice.iter().zip(kernel.iter()) {
            acc += f64::from(sample) * coefficient;
        }
    } else {
        for (offset, &coefficient) in kernel.iter().enumerate() {
            let index = (first + offset as i64).clamp(0, len - 1) as usize;
            acc += f64::from(input[index]) * coefficient;
        }
    }
    acc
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

/// RVC input noise filter cutoffs (same defaults as VCClient's noise filter).
pub const NOISE_FILTER_HIGHPASS_HZ: f32 = 100.0;
pub const NOISE_FILTER_LOWPASS_HZ: f32 = 7_600.0;

/// Stateful RMS-envelope level matching for the RVC output (official RVC
/// `rms_mix_rate` / VCClient "level matching").
///
/// Scales the converted audio so its level follows the input's 10 ms RMS
/// envelope (smoothed over 40 ms, gain capped at +12 dB). With `mix_rate = 0`
/// quiet input between words comes out as quiet as it went in instead of at
/// the model's own level; `mix_rate = 1` leaves the output unchanged.
#[derive(Clone, Debug)]
pub struct LevelMatch {
    env_in: f64,
    env_out: f64,
    gain: f64,
    fresh: bool,
}

impl Default for LevelMatch {
    fn default() -> Self {
        Self {
            env_in: 0.0,
            env_out: 0.0,
            gain: 1.0,
            fresh: true,
        }
    }
}

impl LevelMatch {
    /// Forgets the smoothed envelopes (e.g. after a skipped/silent block).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Scales `output` (aligned with `input`, both at `sample_rate`) so its RMS
    /// envelope follows the input. `mix_rate` is RVC's `rms_mix_rate`:
    /// 0 = output level matches the input, 1 = no change.
    pub fn process(&mut self, input: &[f32], output: &mut [f32], sample_rate: f32, mix_rate: f32) {
        let rate = if mix_rate.is_finite() {
            mix_rate.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if rate >= 1.0 {
            return;
        }
        let len = input.len().min(output.len());
        if len == 0 {
            return;
        }
        let piece = ((sample_rate as f64 * 0.010).round() as usize).max(1);
        // exp(-10 ms / 40 ms): one-pole envelope smoothing over 10 ms pieces.
        let keep = (-0.010_f64 / 0.040).exp();
        let power = (1.0 - f64::from(rate)) * 0.5;
        let mut offset = 0;
        while offset < len {
            let n = piece.min(len - offset);
            let input_piece = &input[offset..offset + n];
            let output_piece = &mut output[offset..offset + n];
            let input_power = input_piece
                .iter()
                .map(|&sample| f64::from(sample) * f64::from(sample))
                .sum::<f64>()
                / n as f64;
            let output_power = output_piece
                .iter()
                .map(|&sample| f64::from(sample) * f64::from(sample))
                .sum::<f64>()
                / n as f64;
            self.env_in = if self.fresh {
                input_power
            } else {
                keep * self.env_in + (1.0 - keep) * input_power
            };
            self.env_out = if self.fresh {
                output_power
            } else {
                keep * self.env_out + (1.0 - keep) * output_power
            };
            let gain = (self.env_in.max(1e-12) / self.env_out.max(1e-12))
                .powf(power)
                .min(4.0);
            let start = if self.fresh { gain } else { self.gain };
            let step = (gain - start) / n as f64;
            for (index, sample) in output_piece.iter_mut().enumerate() {
                *sample = (f64::from(*sample) * (start + step * (index as f64 + 1.0))) as f32;
            }
            self.gain = gain;
            self.fresh = false;
            offset += n;
        }
    }
}

#[derive(Clone, Copy)]
enum BiquadKind {
    LowPass,
    HighPass,
}

/// Direct-form II transposed biquad used by the RVC noise filter.
#[derive(Clone, Debug, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(kind: BiquadKind, frequency: f32, sample_rate: f32, q: f64) -> Self {
        let sample_rate = f64::from(sample_rate.max(1.0));
        let freq = f64::from(frequency).clamp(10.0, sample_rate * 0.49);
        let w0 = 2.0 * PI64 * freq / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = match kind {
            BiquadKind::LowPass => ((1.0 - cos) * 0.5, 1.0 - cos, (1.0 - cos) * 0.5),
            BiquadKind::HighPass => ((1.0 + cos) * 0.5, -(1.0 + cos), (1.0 + cos) * 0.5),
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, buffer: &mut [f32]) {
        for sample in buffer.iter_mut() {
            let x = f64::from(*sample);
            let y = self.b0 * x + self.z1;
            self.z1 = self.b1 * x - self.a1 * y + self.z2;
            self.z2 = self.b2 * x - self.a2 * y;
            *sample = y as f32;
        }
    }
}

/// Builds a 4th-order Butterworth filter as two cascaded biquads
/// (Q = 0.5412 and 1.3066).
fn butterworth_4th(kind: BiquadKind, frequency: f32, sample_rate: f32) -> [Biquad; 2] {
    [
        Biquad::new(kind, frequency, sample_rate, 0.541_196_100_146_197),
        Biquad::new(kind, frequency, sample_rate, 1.306_562_964_876_376_6),
    ]
}

/// Applies the RVC input noise filter in place: 4th-order Butterworth
/// high-pass at 100 Hz and low-pass at 7.6 kHz (same defaults as VCClient).
/// Called on the 16 kHz audio before ContentVec/RMVPE/the generator.
pub fn apply_noise_filter(buffer: &mut [f32], sample_rate: f32) {
    for mut stage in butterworth_4th(BiquadKind::HighPass, NOISE_FILTER_HIGHPASS_HZ, sample_rate)
    {
        stage.process(buffer);
    }
    for mut stage in butterworth_4th(BiquadKind::LowPass, NOISE_FILTER_LOWPASS_HZ, sample_rate) {
        stage.process(buffer);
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

    fn tone(freq: f32, rate: u32, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|i| (2.0 * PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    fn rms(values: &[f32]) -> f32 {
        (values.iter().map(|v| v * v).sum::<f32>() / values.len().max(1) as f32).sqrt()
    }

    fn interior(values: &[f32]) -> &[f32] {
        let margin = values.len() / 8;
        &values[margin..values.len() - margin]
    }

    /// Amplitude of the component at `freq` (quadrature projection).
    fn amplitude_at(values: &[f32], rate: u32, freq: f32) -> f32 {
        let (mut sin_sum, mut cos_sum) = (0.0_f64, 0.0_f64);
        for (i, &value) in values.iter().enumerate() {
            let phase = std::f64::consts::TAU * f64::from(freq) * i as f64 / f64::from(rate);
            sin_sum += f64::from(value) * phase.sin();
            cos_sum += f64::from(value) * phase.cos();
        }
        2.0 * ((sin_sum * sin_sum + cos_sum * cos_sum).sqrt() / values.len().max(1) as f64) as f32
    }

    #[test]
    fn resampler_keeps_passband_and_rejects_aliases() {
        // 48 kHz -> 16 kHz: 6.8 kHz passes almost untouched (previous: -4 dB).
        let input = tone(6_800.0, 48_000, 24_000);
        let out = resample(&input, 48_000, 16_000);
        let gain_db = 20.0 * (rms(interior(&out)) / rms(interior(&input))).log10();
        assert!(gain_db.abs() < 0.2, "6.8 kHz passband gain {gain_db:.2} dB");

        // 9 kHz is above the 8 kHz Nyquist of 16 kHz and must be filtered out
        // (previous resampler only attenuated it by ~25 dB).
        let alias_input = tone(9_000.0, 48_000, 24_000);
        let alias_out = resample(&alias_input, 48_000, 16_000);
        let ratio = rms(interior(&alias_out)) / rms(interior(&alias_input));
        assert!(
            ratio < 1e-3,
            "9 kHz alias should be below -60 dB, got {:.1} dB",
            20.0 * ratio.log10()
        );

        // 40 kHz -> 48 kHz: flat passband and interpolation image suppressed.
        let up_input = tone(10_000.0, 40_000, 20_000);
        let up_out = resample(&up_input, 40_000, 48_000);
        let up_gain_db = 20.0 * (rms(interior(&up_out)) / rms(interior(&up_input))).log10();
        assert!(up_gain_db.abs() < 0.2, "10 kHz upsample gain {up_gain_db:.2} dB");
        // The image of 10 kHz sampled from 40 kHz lands at 30 kHz, which folds
        // to 18 kHz in the 48 kHz output (previous: -20 dB audibly present).
        let image = amplitude_at(interior(&up_out), 48_000, 18_000.0);
        assert!(
            image < 1e-3,
            "upsampling image at 18 kHz should be below -60 dB, got {image}"
        );
    }

    #[test]
    fn resampler_preserves_dc_and_output_length() {
        let dc = vec![0.25_f32; 12_000];
        let down = resample(&dc, 48_000, 16_000);
        assert_eq!(down.len(), 4_000);
        assert!(interior(&down).iter().all(|&v| (v - 0.25).abs() < 1e-4));

        let up = resample(&dc, 40_000, 48_000);
        assert_eq!(up.len(), 14_400);
        assert!(interior(&up).iter().all(|&v| (v - 0.25).abs() < 1e-4));

        // Rational non-integer ratio length.
        let odd = resample(&vec![0.0_f32; 1_000], 44_100, 48_000);
        assert_eq!(odd.len(), 1088);
        assert!(odd.iter().all(|v| v.abs() < 1e-5));
    }

    #[test]
    fn bessel_i0_matches_known_values() {
        assert!((bessel_i0(0.0) - 1.0).abs() < 1e-12);
        assert!((bessel_i0(1.0) - 1.2660658777520084).abs() < 1e-10);
        assert!((bessel_i0(10.0) - 2815.716628466254).abs() < 1e-6);
    }

    #[test]
    fn noise_rng_is_deterministic_and_normal() {
        let mut a = NoiseRng::new(123);
        let mut b = NoiseRng::new(123);
        let mut values = vec![0.0_f32; 40_000];
        a.fill_normal(&mut values);
        let mut again = vec![0.0_f32; 40_000];
        b.fill_normal(&mut again);
        assert_eq!(values, again);
        let mean = values.iter().map(|&v| f64::from(v)).sum::<f64>() / values.len() as f64;
        let variance = values
            .iter()
            .map(|&v| (f64::from(v) - mean).powi(2))
            .sum::<f64>()
            / values.len() as f64;
        assert!(mean.abs() < 0.03, "mean {mean}");
        assert!((variance - 1.0).abs() < 0.05, "variance {variance}");
        assert!(values.iter().all(|v| v.is_finite()));
        // Different seeds produce different sequences.
        let mut c = NoiseRng::new(456);
        let mut other = vec![0.0_f32; 16];
        c.fill_normal(&mut other);
        assert_ne!(&values[..16], other.as_slice());
    }

    #[test]
    fn level_match_follows_input_envelope_and_can_be_disabled() {
        let rate = 16_000.0_f32;
        let piece = 160usize; // 10 ms at 16 kHz
        let total = piece * 60;
        let input: Vec<f32> = (0..total)
            .map(|i| {
                let amplitude = if i < total / 2 { 0.4 } else { 0.04 };
                amplitude * (2.0 * PI * 440.0 * i as f32 / rate).sin()
            })
            .collect();
        let output_orig: Vec<f32> = (0..total)
            .map(|i| 0.2 * (2.0 * PI * 660.0 * i as f32 / rate).sin())
            .collect();
        let rms = |values: &[f32]| {
            (values.iter().map(|v| v * v).sum::<f32>() / values.len().max(1) as f32).sqrt()
        };
        // mix_rate = 1 leaves the output untouched.
        let mut out = output_orig.clone();
        let mut matcher = LevelMatch::default();
        matcher.process(&input, &mut out, rate, 1.0);
        assert_eq!(out, output_orig);

        // mix_rate = 0: the quiet half follows the input (about 20 dB quieter)
        // and the loud half lands at the input RMS (~0.283).
        let mut out = output_orig.clone();
        let mut matcher = LevelMatch::default();
        matcher.process(&input, &mut out, rate, 0.0);
        let loud = rms(&out[piece * 10..total / 2 - piece * 2]);
        let quiet = rms(&out[total / 2 + piece * 20..total - piece * 2]);
        assert!((loud - 0.283).abs() < 0.04, "loud half RMS {loud}");
        let ratio = quiet / loud;
        assert!(
            (0.05..0.2).contains(&ratio),
            "quiet/loud ratio should be ~0.1, got {ratio} (loud {loud}, quiet {quiet})"
        );

        // mix_rate = 0.25 follows 75 % of the way: quiet ratio ~ 0.1^0.75.
        let mut out = output_orig.clone();
        let mut matcher = LevelMatch::default();
        matcher.process(&input, &mut out, rate, 0.25);
        let loud_partial = rms(&out[piece * 10..total / 2 - piece * 2]);
        let quiet_partial = rms(&out[total / 2 + piece * 20..total - piece * 2]);
        let ratio_partial = quiet_partial / loud_partial;
        assert!(
            (0.12..0.28).contains(&ratio_partial),
            "partial quiet/loud ratio {ratio_partial}"
        );

        // Gain is capped at +12 dB (4x).
        let loud_input = vec![0.4_f32; piece * 6];
        let mut tiny_output = vec![0.001_f32; piece * 6];
        let mut matcher = LevelMatch::default();
        matcher.process(&loud_input, &mut tiny_output, rate, 0.0);
        assert!(
            tiny_output[piece * 2] <= 0.004_f32 * 1.05,
            "gain cap exceeded: {}",
            tiny_output[piece * 2]
        );
        // reset() makes the next call start fresh again.
        matcher.reset();
        let mut fresh = vec![0.001_f32; piece * 6];
        matcher.process(&loud_input, &mut fresh, rate, 0.0);
        assert!((fresh[0] - tiny_output[0]).abs() < 1e-9);
    }

    #[test]
    fn noise_filter_removes_rumble_and_high_hiss_and_keeps_voice_band() {
        let rms = |values: &[f32]| {
            (values.iter().map(|v| v * v).sum::<f32>() / values.len().max(1) as f32).sqrt()
        };
        let gain_db = |freq: f32, rate: f32| {
            let input = tone(freq, rate as u32, (rate as usize) / 2);
            let mut filtered = input.clone();
            apply_noise_filter(&mut filtered, rate);
            let margin = filtered.len() / 8;
            20.0 * (rms(&filtered[margin..filtered.len() - margin])
                / rms(&input[margin..input.len() - margin]))
                .log10()
        };
        // High-pass at 16 kHz: 40 Hz rumble is strongly attenuated, 1 kHz passes.
        let low = gain_db(40.0, 16_000.0);
        let voice = gain_db(1_000.0, 16_000.0);
        assert!(low < -20.0, "40 Hz should be attenuated, got {low:.1} dB");
        assert!(voice.abs() < 1.0, "1 kHz should pass, got {voice:.1} dB");
        // Low-pass (tested at 48 kHz for headroom): 15 kHz hiss is removed, 1 kHz passes.
        let high = gain_db(15_000.0, 48_000.0);
        let voice48 = gain_db(1_000.0, 48_000.0);
        assert!(high < -20.0, "15 kHz should be attenuated, got {high:.1} dB");
        assert!(voice48.abs() < 1.0, "1 kHz should pass, got {voice48:.1} dB");
        // Empty buffer is harmless.
        apply_noise_filter(&mut [], 16_000.0);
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
