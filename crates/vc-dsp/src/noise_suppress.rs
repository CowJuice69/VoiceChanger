//! Background noise suppression based on RNNoise (the pure-Rust
//! `nnnoiseless` port). Used before the neural voice stage so the RVC model
//! does not convert room/microphone noise into breathy artifacts.
//!
//! RNNoise works on 48 kHz mono audio in frames of 480 samples (10 ms). The
//! [`NoiseSuppressor`] wrapper accepts arbitrary block sizes (it buffers into
//! frames) and is a pass-through at other sample rates.

use std::collections::VecDeque;

use nnnoiseless::DenoiseState;

/// Sample rate required by RNNoise (Hz). At other rates the suppressor does
/// not touch the audio.
pub const NOISE_SUPPRESS_RATE: f32 = 48_000.0;

const FRAME: usize = DenoiseState::FRAME_SIZE;

/// Streaming RNNoise noise suppressor for mono audio.
pub struct NoiseSuppressor {
    state: Option<Box<DenoiseState<'static>>>,
    /// Samples waiting to complete a 480-sample RNNoise frame (i16 scale).
    pending: Vec<f32>,
    /// Processed samples ready to be handed back (normalized scale).
    ready: VecDeque<f32>,
}

impl NoiseSuppressor {
    /// Creates a suppressor for the given sample rate. Only 48 kHz is
    /// processed; other rates are passed through unchanged.
    pub fn new(sample_rate: f32) -> Self {
        let supported = (sample_rate - NOISE_SUPPRESS_RATE).abs() < 0.5;
        let mut ready = VecDeque::with_capacity(FRAME * 2);
        if supported {
            // One frame of leading silence: RNNoise uses a frame of history,
            // and this keeps `ready` never empty while processing.
            ready.extend(std::iter::repeat_n(0.0_f32, FRAME));
        }
        Self {
            state: supported.then(DenoiseState::new),
            pending: Vec::with_capacity(FRAME),
            ready,
        }
    }

    /// True when the suppressor is active (48 kHz input).
    pub fn is_active(&self) -> bool {
        self.state.is_some()
    }

    /// Clears the internal history.
    pub fn reset(&mut self) {
        let supported = self.state.is_some();
        self.state = supported.then(DenoiseState::new);
        self.pending.clear();
        self.ready.clear();
        if supported {
            self.ready.extend(std::iter::repeat_n(0.0_f32, FRAME));
        }
    }

    /// Processes a mono block in place. Any block length is accepted; at
    /// sample rates other than 48 kHz the block is left untouched.
    pub fn process_block(&mut self, block: &mut [f32]) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if block.is_empty() {
            return;
        }
        self.pending
            .extend(block.iter().map(|&x| x.clamp(-1.0, 1.0) * 32_768.0));
        while self.pending.len() >= FRAME {
            let mut input = [0.0_f32; FRAME];
            input.copy_from_slice(&self.pending[..FRAME]);
            self.pending.drain(..FRAME);
            let mut output = [0.0_f32; FRAME];
            state.process_frame(&mut output, &input);
            for &sample in &output {
                self.ready.push_back((sample / 32_768.0).clamp(-1.0, 1.0));
            }
        }
        for slot in block.iter_mut() {
            *slot = self.ready.pop_front().unwrap_or(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    /// Deterministic pseudo-random noise in [-1, 1] (xorshift32).
    fn noise(len: usize, seed: u32) -> Vec<f32> {
        let mut state = seed.max(1);
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state as f32 / u32::MAX as f32) * 2.0 - 1.0
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
    }

    #[test]
    fn passes_through_at_other_sample_rates() {
        let mut suppressor = NoiseSuppressor::new(44_100.0);
        assert!(!suppressor.is_active());
        let input = noise(1000, 7);
        let mut block = input.clone();
        suppressor.process_block(&mut block);
        assert_eq!(block, input);
    }

    #[test]
    fn reduces_stationary_noise_in_speech_pauses() {
        let rate = 48_000usize;
        let background = noise(rate * 3, 555);
        let noise_amp = 0.03;
        // 2 s of a voiced speech-like signal + stationary noise, then 1 s of
        // noise only (a pause). RNNoise should keep the voiced part and
        // suppress the noise floor in the pause.
        let mut mix = vec![0.0_f32; rate * 3];
        for (n, slot) in mix.iter_mut().enumerate() {
            let t = n as f32 / rate as f32;
            let mut speech = 0.0_f32;
            if n < rate * 2 {
                let f0 = 140.0;
                let env = 0.5 * (1.0 - (TAU * 3.0 * t).cos()) * 0.5;
                for h in 1..=12 {
                    speech += (TAU * f0 * h as f32 * t).sin() / h as f32;
                }
                speech *= 0.25 * env;
            }
            *slot = speech + background[n] * noise_amp;
        }
        let mut output = mix.clone();
        let mut suppressor = NoiseSuppressor::new(48_000.0);
        assert!(suppressor.is_active());
        for chunk in output.chunks_mut(480) {
            suppressor.process_block(chunk);
        }
        let pause = rate * 2..rate * 3;
        let input_rms = rms(&mix[pause.clone()]);
        let output_rms = rms(&output[pause]);
        eprintln!("pause noise: input rms {input_rms:.4} -> output rms {output_rms:.4}");
        assert!(
            output_rms < input_rms * 0.2,
            "expected at least 14 dB of noise reduction in the pause, got {input_rms:.4} -> {output_rms:.4}"
        );
        // The voiced part must come through (within ~2 dB of the input mix).
        let voiced = 4800..rate * 2;
        assert!(
            rms(&output[voiced.clone()]) > rms(&mix[voiced]) * 0.8,
            "voiced speech should pass through"
        );
        assert!(output.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn output_is_independent_of_block_size() {
        let input: Vec<f32> = noise(9600, 99).iter().map(|v| v * 0.1).collect();
        let mut whole = input.clone();
        let mut a = NoiseSuppressor::new(48_000.0);
        for chunk in whole.chunks_mut(960) {
            a.process_block(chunk);
        }
        let mut split = input.clone();
        let mut b = NoiseSuppressor::new(48_000.0);
        for chunk in split.chunks_mut(137) {
            b.process_block(chunk);
        }
        assert_eq!(whole.len(), split.len());
        for (index, (x, y)) in whole.iter().zip(split.iter()).enumerate() {
            assert!(
                (x - y).abs() < 1e-6,
                "block-size dependent output at sample {index}: {x} vs {y}"
            );
        }
    }

    #[test]
    fn reset_clears_history() {
        let mut suppressor = NoiseSuppressor::new(48_000.0);
        let mut warm = noise(4800, 5);
        suppressor.process_block(&mut warm);
        suppressor.reset();
        let input = noise(960, 77);
        let mut after_reset = input.clone();
        suppressor.process_block(&mut after_reset);
        let mut fresh_suppressor = NoiseSuppressor::new(48_000.0);
        let mut fresh = input.clone();
        fresh_suppressor.process_block(&mut fresh);
        for (x, y) in after_reset.iter().zip(fresh.iter()) {
            assert!((x - y).abs() < 1e-5, "{x} vs {y}");
        }
    }
}
