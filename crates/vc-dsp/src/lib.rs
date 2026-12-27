//! Real-time voice DSP primitives for VoiceChanger.
//!
//! This crate is pure DSP: it has no OS or audio-backend dependencies, so it
//! can be unit-tested offline with synthetic signals.
//!
//! Chain: noise gate -> independent formant warper -> delay-line pitch shifter
//! -> 3-band EQ -> drive/robot -> reverb -> output gain.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};

mod effects;
mod formant;

pub use effects::{Biquad, DriveRobot, Reverb, ToneEq};
pub use formant::{
    FormantWarper, frame_size as formant_frame_size, latency_samples as formant_latency_samples,
};

/// Window used by the delay-line pitch shifter, in milliseconds.
pub const DEFAULT_PITCH_WINDOW_MS: f32 = 20.0;

/// Parameters for one block of processing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DspParams {
    /// Pitch shift in semitones (-12..=12).
    pub pitch_semitones: f32,
    /// Final formant position in semitones relative to the natural voice
    /// (-12..=12). Independent from pitch: the chain compensates for the
    /// varispeed pitch shifter so `pitch = +4, formant = +2` sounds higher
    /// without sounding like a chipmunk.
    pub formant_semitones: f32,
    /// Noise gate threshold in dBFS (-80..=0).
    pub gate_threshold_db: f32,
    /// Noise gate attack time in milliseconds (0.2..=200).
    pub gate_attack_ms: f32,
    /// Noise gate release time in milliseconds (5..=2000).
    pub gate_release_ms: f32,
    /// Low shelf gain in dB @ 250 Hz (-12..=12).
    pub eq_low_db: f32,
    /// Presence peak gain in dB @ 2.5 kHz (-12..=12).
    pub eq_mid_db: f32,
    /// High shelf gain in dB @ 6 kHz (-12..=12).
    pub eq_high_db: f32,
    /// Soft saturation drive in dB (0..=24).
    pub drive_db: f32,
    /// Ring-modulator ("robot") mix (0..=1).
    pub robot_mix: f32,
    /// Reverb mix (0..=1).
    pub reverb_mix: f32,
    /// Output gain in dB (-24..=12).
    pub gain_db: f32,
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            pitch_semitones: 0.0,
            formant_semitones: 0.0,
            gate_threshold_db: -50.0,
            gate_attack_ms: 5.0,
            gate_release_ms: 80.0,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            drive_db: 0.0,
            robot_mix: 0.0,
            reverb_mix: 0.0,
            gain_db: 0.0,
        }
    }
}

impl DspParams {
    /// Returns a copy with every parameter clamped to its safe range.
    pub fn clamped(self) -> Self {
        Self {
            pitch_semitones: clamp_finite(self.pitch_semitones, -12.0, 12.0, 0.0),
            formant_semitones: clamp_finite(self.formant_semitones, -12.0, 12.0, 0.0),
            gate_threshold_db: clamp_finite(self.gate_threshold_db, -80.0, 0.0, -50.0),
            gate_attack_ms: clamp_finite(self.gate_attack_ms, 0.2, 200.0, 5.0),
            gate_release_ms: clamp_finite(self.gate_release_ms, 5.0, 2000.0, 80.0),
            eq_low_db: clamp_finite(self.eq_low_db, -12.0, 12.0, 0.0),
            eq_mid_db: clamp_finite(self.eq_mid_db, -12.0, 12.0, 0.0),
            eq_high_db: clamp_finite(self.eq_high_db, -12.0, 12.0, 0.0),
            drive_db: clamp_finite(self.drive_db, 0.0, 24.0, 0.0),
            robot_mix: clamp_finite(self.robot_mix, 0.0, 1.0, 0.0),
            reverb_mix: clamp_finite(self.reverb_mix, 0.0, 1.0, 0.0),
            gain_db: clamp_finite(self.gain_db, -24.0, 12.0, 0.0),
        }
    }
}

fn clamp_finite(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Lock-free parameter block shared between the UI thread and the audio
/// callbacks. Floats are stored as raw `u32` bits.
pub struct AtomicDspParams {
    pitch: AtomicU32,
    formant: AtomicU32,
    gate_threshold: AtomicU32,
    gate_attack: AtomicU32,
    gate_release: AtomicU32,
    eq_low: AtomicU32,
    eq_mid: AtomicU32,
    eq_high: AtomicU32,
    drive: AtomicU32,
    robot: AtomicU32,
    reverb: AtomicU32,
    gain: AtomicU32,
}

impl Default for AtomicDspParams {
    fn default() -> Self {
        Self::new(DspParams::default())
    }
}

impl AtomicDspParams {
    pub fn new(p: DspParams) -> Self {
        let p = p.clamped();
        Self {
            pitch: AtomicU32::new(p.pitch_semitones.to_bits()),
            formant: AtomicU32::new(p.formant_semitones.to_bits()),
            gate_threshold: AtomicU32::new(p.gate_threshold_db.to_bits()),
            gate_attack: AtomicU32::new(p.gate_attack_ms.to_bits()),
            gate_release: AtomicU32::new(p.gate_release_ms.to_bits()),
            eq_low: AtomicU32::new(p.eq_low_db.to_bits()),
            eq_mid: AtomicU32::new(p.eq_mid_db.to_bits()),
            eq_high: AtomicU32::new(p.eq_high_db.to_bits()),
            drive: AtomicU32::new(p.drive_db.to_bits()),
            robot: AtomicU32::new(p.robot_mix.to_bits()),
            reverb: AtomicU32::new(p.reverb_mix.to_bits()),
            gain: AtomicU32::new(p.gain_db.to_bits()),
        }
    }

    pub fn store(&self, p: &DspParams) {
        let p = p.clamped();
        self.pitch
            .store(p.pitch_semitones.to_bits(), Ordering::Relaxed);
        self.formant
            .store(p.formant_semitones.to_bits(), Ordering::Relaxed);
        self.gate_threshold
            .store(p.gate_threshold_db.to_bits(), Ordering::Relaxed);
        self.gate_attack
            .store(p.gate_attack_ms.to_bits(), Ordering::Relaxed);
        self.gate_release
            .store(p.gate_release_ms.to_bits(), Ordering::Relaxed);
        self.eq_low.store(p.eq_low_db.to_bits(), Ordering::Relaxed);
        self.eq_mid.store(p.eq_mid_db.to_bits(), Ordering::Relaxed);
        self.eq_high
            .store(p.eq_high_db.to_bits(), Ordering::Relaxed);
        self.drive.store(p.drive_db.to_bits(), Ordering::Relaxed);
        self.robot.store(p.robot_mix.to_bits(), Ordering::Relaxed);
        self.reverb.store(p.reverb_mix.to_bits(), Ordering::Relaxed);
        self.gain.store(p.gain_db.to_bits(), Ordering::Relaxed);
    }

    pub fn load(&self) -> DspParams {
        DspParams {
            pitch_semitones: f32::from_bits(self.pitch.load(Ordering::Relaxed)),
            formant_semitones: f32::from_bits(self.formant.load(Ordering::Relaxed)),
            gate_threshold_db: f32::from_bits(self.gate_threshold.load(Ordering::Relaxed)),
            gate_attack_ms: f32::from_bits(self.gate_attack.load(Ordering::Relaxed)),
            gate_release_ms: f32::from_bits(self.gate_release.load(Ordering::Relaxed)),
            eq_low_db: f32::from_bits(self.eq_low.load(Ordering::Relaxed)),
            eq_mid_db: f32::from_bits(self.eq_mid.load(Ordering::Relaxed)),
            eq_high_db: f32::from_bits(self.eq_high.load(Ordering::Relaxed)),
            drive_db: f32::from_bits(self.drive.load(Ordering::Relaxed)),
            robot_mix: f32::from_bits(self.robot.load(Ordering::Relaxed)),
            reverb_mix: f32::from_bits(self.reverb.load(Ordering::Relaxed)),
            gain_db: f32::from_bits(self.gain.load(Ordering::Relaxed)),
        }
    }
}

/// Converts dBFS to a linear amplitude factor.
pub fn db_to_lin(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// One-pole smoothing coefficient for a time constant in milliseconds.
fn time_coeff(ms: f32, sample_rate: f32) -> f32 {
    let samples = (ms.max(0.01) / 1000.0) * sample_rate;
    (-1.0 / samples.max(1.0)).exp()
}

/// Envelope-following noise gate. Signals below the threshold are faded to
/// silence according to the attack/release times.
#[derive(Clone, Debug)]
pub struct NoiseGate {
    sample_rate: f32,
    envelope: f32,
}

impl NoiseGate {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate: sample_rate.max(1.0),
            envelope: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.envelope = 0.0;
    }

    /// Current gate opening (0 = closed, 1 = fully open).
    pub fn envelope(&self) -> f32 {
        self.envelope
    }

    /// Processes one sample with precomputed coefficients (used by block
    /// processing so `exp` is not called per sample).
    pub fn process_with(
        &mut self,
        x: f32,
        threshold: f32,
        attack_coeff: f32,
        release_coeff: f32,
    ) -> f32 {
        let target = if x.abs() >= threshold { 1.0 } else { 0.0 };
        let coeff = if target > self.envelope {
            attack_coeff
        } else {
            release_coeff
        };
        self.envelope = target + (self.envelope - target) * coeff;
        if self.envelope < 1e-4 {
            0.0
        } else {
            x * self.envelope
        }
    }

    /// Convenience one-shot processing (recomputes coefficients per sample).
    pub fn process(&mut self, x: f32, p: &DspParams) -> f32 {
        let p = p.clamped();
        self.process_with(
            x,
            db_to_lin(p.gate_threshold_db),
            time_coeff(p.gate_attack_ms, self.sample_rate),
            time_coeff(p.gate_release_ms, self.sample_rate),
        )
    }
}

/// Delay-line pitch shifter: two cross-faded varispeed read taps over a
/// circular buffer. `ratio > 1` shifts pitch up, `ratio < 1` shifts it down.
///
/// Formants follow the pitch (varispeed); the chain compensates for that with
/// the formant warper when independent formants are requested. When active,
/// the average added latency is about half the window. `ratio == 1` is a
/// zero-latency passthrough.
#[derive(Clone, Debug)]
pub struct PitchShifter {
    window_ms: f32,
    window: f32,
    buffer: Vec<f32>,
    write_pos: usize,
    phase: f32,
}

impl PitchShifter {
    pub fn new(sample_rate: f32, window_ms: f32) -> Self {
        let sr = sample_rate.max(1.0);
        let window_ms = window_ms.clamp(5.0, 100.0);
        let window = sr * window_ms / 1000.0;
        let capacity = window.ceil() as usize + 4;
        Self {
            window_ms,
            window,
            buffer: vec![0.0; capacity],
            write_pos: 0,
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.write_pos = 0;
        self.phase = 0.0;
    }

    pub fn window_ms(&self) -> f32 {
        self.window_ms
    }

    /// Average delay added by the shifter while it is active.
    pub fn average_latency_ms(&self) -> f32 {
        self.window_ms * 0.5
    }

    pub fn process(&mut self, x: f32, ratio: f32) -> f32 {
        let capacity = self.buffer.len();
        self.buffer[self.write_pos] = x;

        let ratio = ratio.clamp(0.5, 2.0);
        let output = if (ratio - 1.0).abs() < 1e-4 {
            self.phase = 0.0;
            x
        } else {
            let step = (1.0 - ratio) / self.window;
            self.phase = (self.phase + step).rem_euclid(1.0);
            let p1 = self.phase;
            let p2 = (self.phase + 0.5).rem_euclid(1.0);
            let tap1 = self.read(self.write_pos, p1 * self.window);
            let tap2 = self.read(self.write_pos, p2 * self.window);
            // Raised-cosine cross-fade: the wrap points (gain 0) are hidden.
            let g1 = 0.5 * (1.0 - (TAU * p1).cos());
            tap1 * g1 + tap2 * (1.0 - g1)
        };

        self.write_pos = (self.write_pos + 1) % capacity;
        output
    }

    fn read(&self, write_pos: usize, delay: f32) -> f32 {
        let capacity = self.buffer.len() as f32;
        let pos = (write_pos as f32 - delay).rem_euclid(capacity);
        let i0 = pos.floor() as usize;
        let frac = pos - i0 as f32;
        let i1 = (i0 + 1) % self.buffer.len();
        self.buffer[i0] * (1.0 - frac) + self.buffer[i1] * frac
    }
}

/// Full processing chain:
/// noise gate -> formant warper -> pitch shifter -> 3-band EQ -> drive/robot
/// -> reverb -> output gain.
pub struct DspChain {
    sample_rate: f32,
    gate: NoiseGate,
    formant: FormantWarper,
    pitch: PitchShifter,
    eq: ToneEq,
    drive: DriveRobot,
    reverb: Reverb,
}

impl DspChain {
    pub fn new(sample_rate: f32, pitch_window_ms: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            sample_rate: sr,
            gate: NoiseGate::new(sr),
            formant: FormantWarper::new(sr),
            pitch: PitchShifter::new(sr, pitch_window_ms),
            eq: ToneEq::new(sr),
            drive: DriveRobot::new(),
            reverb: Reverb::new(sr),
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    pub fn reset(&mut self) {
        self.gate.reset();
        self.formant.reset();
        self.pitch.reset();
        self.eq.reset();
        self.drive.reset();
        self.reverb.reset();
    }

    /// Processes one sample. Prefer [`Self::process_block`] in real-time code.
    pub fn process_sample(&mut self, x: f32, p: &DspParams) -> f32 {
        let mut buf = [x];
        self.process_block(&mut buf, p);
        buf[0]
    }

    /// Processes a block in place, computing all coefficients once.
    pub fn process_block(&mut self, block: &mut [f32], p: &DspParams) {
        let p = p.clamped();
        let threshold = db_to_lin(p.gate_threshold_db);
        let attack = time_coeff(p.gate_attack_ms, self.sample_rate);
        let release = time_coeff(p.gate_release_ms, self.sample_rate);

        let ratio = 2.0_f32.powf(p.pitch_semitones / 12.0);
        let formant_delta = p.formant_semitones - p.pitch_semitones;
        let formant_active = formant_delta.abs() > 0.05;
        let formant_ratio = 2.0_f32.powf(formant_delta / 12.0);

        self.eq.set(p.eq_low_db, p.eq_mid_db, p.eq_high_db);
        let gain = db_to_lin(p.gain_db);
        let sr = self.sample_rate;

        for sample in block.iter_mut() {
            let gated = self.gate.process_with(*sample, threshold, attack, release);
            let formed = if formant_active {
                self.formant.process(gated, formant_ratio)
            } else {
                self.formant.reset();
                gated
            };
            let pitched = self.pitch.process(formed, ratio);
            let toned = self.eq.process(pitched);
            let driven = self.drive.process(toned, p.drive_db, p.robot_mix, sr);
            let reverbed = self.reverb.process(driven, p.reverb_mix);
            *sample = reverbed * gain;
        }
    }
}

/// Estimated algorithmic latency added by the DSP chain (not counting device
/// buffers or hardware) for the given parameters.
pub fn estimate_dsp_latency_ms(sample_rate: f32, p: &DspParams) -> f32 {
    let p = p.clamped();
    let sr = sample_rate.max(1.0);
    let mut ms = 0.0;
    if p.pitch_semitones.abs() > 0.05 {
        ms += DEFAULT_PITCH_WINDOW_MS * 0.5;
    }
    if (p.formant_semitones - p.pitch_semitones).abs() > 0.05 {
        ms += formant::latency_samples(sr) as f32 * 1000.0 / sr;
    }
    ms
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(freq: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| (TAU * freq * n as f32 / SR).sin())
            .collect()
    }

    fn estimate_frequency(samples: &[f32], sample_rate: f32) -> f32 {
        let mut crossings = Vec::new();
        let mut prev = 0.0_f32;
        for (i, &s) in samples.iter().enumerate() {
            if prev <= 0.0 && s > 0.0 {
                crossings.push(i);
            }
            prev = s;
        }
        assert!(crossings.len() >= 3, "not enough zero crossings");
        let periods = (crossings.len() - 1) as f32;
        let span = (crossings[crossings.len() - 1] - crossings[0]) as f32;
        sample_rate * periods / span
    }

    #[test]
    fn db_conversion() {
        assert!((db_to_lin(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_lin(-6.0206) - 0.5).abs() < 1e-4);
        assert!((db_to_lin(-80.0) - 1e-4).abs() < 1e-7);
    }

    #[test]
    fn params_are_clamped() {
        let p = DspParams {
            pitch_semitones: 99.0,
            formant_semitones: f32::NAN,
            gate_threshold_db: 12.0,
            gate_attack_ms: 0.0,
            gate_release_ms: -3.0,
            eq_low_db: 50.0,
            eq_mid_db: -50.0,
            eq_high_db: f32::INFINITY,
            drive_db: 99.0,
            robot_mix: -1.0,
            reverb_mix: 5.0,
            gain_db: 100.0,
        }
        .clamped();
        assert_eq!(p.pitch_semitones, 12.0);
        assert_eq!(p.formant_semitones, 0.0);
        assert_eq!(p.gate_threshold_db, 0.0);
        assert_eq!(p.gate_attack_ms, 0.2);
        assert_eq!(p.gate_release_ms, 5.0);
        assert_eq!(p.eq_low_db, 12.0);
        assert_eq!(p.eq_mid_db, -12.0);
        assert_eq!(p.eq_high_db, 0.0);
        assert_eq!(p.drive_db, 24.0);
        assert_eq!(p.robot_mix, 0.0);
        assert_eq!(p.reverb_mix, 1.0);
        assert_eq!(p.gain_db, 12.0);
    }

    #[test]
    fn atomic_params_roundtrip() {
        let atomic = AtomicDspParams::default();
        let p = DspParams {
            pitch_semitones: -3.5,
            formant_semitones: 1.25,
            gate_threshold_db: -42.0,
            gate_attack_ms: 3.0,
            gate_release_ms: 120.0,
            eq_low_db: -4.0,
            eq_mid_db: 2.5,
            eq_high_db: 5.0,
            drive_db: 6.0,
            robot_mix: 0.25,
            reverb_mix: 0.4,
            gain_db: -6.0,
        };
        atomic.store(&p);
        let loaded = atomic.load();
        assert_eq!(loaded, p.clamped());
    }

    #[test]
    fn gate_blocks_quiet_signal_and_passes_loud_signal() {
        let mut gate = NoiseGate::new(SR);
        let params = DspParams {
            gate_threshold_db: -40.0,
            gate_attack_ms: 1.0,
            gate_release_ms: 20.0,
            ..Default::default()
        };

        // Quiet signal (well below -40 dBFS) stays silent.
        let mut quiet_peak = 0.0_f32;
        for n in 0..4800 {
            let x = 0.001 * (TAU * 200.0 * n as f32 / SR).sin();
            quiet_peak = quiet_peak.max(gate.process(x, &params).abs());
        }
        assert_eq!(quiet_peak, 0.0);

        // Loud signal opens the gate within a few attack constants.
        for _ in 0..480 {
            gate.process(0.5, &params);
        }
        assert!(gate.envelope() > 0.9);
        let out = gate.process(0.5, &params);
        assert!(
            (out - 0.5).abs() < 0.1,
            "loud sample should pass, got {out}"
        );
    }

    #[test]
    fn pitch_shifter_passthrough_at_ratio_one() {
        let mut shifter = PitchShifter::new(SR, 20.0);
        let input = sine(440.0, 2000);
        for &x in &input {
            let y = shifter.process(x, 1.0);
            assert_eq!(y, x);
        }
    }

    #[test]
    fn pitch_shifter_up_one_octave() {
        let mut shifter = PitchShifter::new(SR, 20.0);
        let input = sine(440.0, 48_000);
        let output: Vec<f32> = input.iter().map(|&x| shifter.process(x, 2.0)).collect();
        let measured = estimate_frequency(&output[9_600..38_400], SR);
        assert!(
            (measured - 880.0).abs() < 60.0,
            "expected ~880 Hz, measured {measured} Hz"
        );
    }

    #[test]
    fn pitch_shifter_down_one_octave() {
        let mut shifter = PitchShifter::new(SR, 20.0);
        let input = sine(440.0, 96_000);
        let output: Vec<f32> = input.iter().map(|&x| shifter.process(x, 0.5)).collect();
        let measured = estimate_frequency(&output[19_200..86_400], SR);
        assert!(
            (measured - 220.0).abs() < 30.0,
            "expected ~220 Hz, measured {measured} Hz"
        );
    }

    #[test]
    fn chain_is_block_size_independent_when_all_effects_are_active() {
        let params = DspParams {
            pitch_semitones: 3.0,
            formant_semitones: 1.5,
            gate_threshold_db: -45.0,
            gate_attack_ms: 2.0,
            gate_release_ms: 50.0,
            eq_low_db: -3.0,
            eq_mid_db: 4.0,
            eq_high_db: 2.0,
            drive_db: 6.0,
            robot_mix: 0.2,
            reverb_mix: 0.3,
            gain_db: -3.0,
        };
        let input = sine(330.0, 8192);

        let mut whole = input.clone();
        let mut chain_a = DspChain::new(SR, 20.0);
        chain_a.process_block(&mut whole, &params);

        let mut chunked = input;
        let mut chain_b = DspChain::new(SR, 20.0);
        for chunk in chunked.chunks_mut(257) {
            chain_b.process_block(chunk, &params);
        }

        for (i, (a, b)) in whole.iter().zip(chunked.iter()).enumerate() {
            assert!(
                a.is_finite() && b.is_finite() && (a - b).abs() < 1e-4,
                "mismatch at sample {i}: {a} vs {b}"
            );
        }
    }

    #[test]
    fn neutral_params_are_passthrough_after_gate_opens() {
        let params = DspParams {
            gate_threshold_db: -80.0,
            ..Default::default()
        };
        let mut chain = DspChain::new(SR, 20.0);
        for _ in 0..4000 {
            chain.process_sample(0.5, &params);
        }
        let out = chain.process_sample(0.25, &params);
        assert!((out - 0.25).abs() < 1e-3, "expected ~0.25, got {out}");
    }

    #[test]
    fn latency_estimate_reflects_active_stages() {
        let none = DspParams::default();
        assert_eq!(estimate_dsp_latency_ms(SR, &none), 0.0);

        let pitch_only = DspParams {
            pitch_semitones: 4.0,
            formant_semitones: 4.0,
            ..Default::default()
        };
        assert!((estimate_dsp_latency_ms(SR, &pitch_only) - 10.0).abs() < 0.01);

        let independent_formant = DspParams {
            pitch_semitones: 4.0,
            formant_semitones: 2.0,
            ..Default::default()
        };
        let expected = 10.0 + formant_latency_samples(SR) as f32 * 1000.0 / SR;
        assert!((estimate_dsp_latency_ms(SR, &independent_formant) - expected).abs() < 0.01);
    }
}
