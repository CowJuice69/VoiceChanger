//! Real-time voice DSP primitives for VoiceChanger.
//!
//! This crate is pure DSP: it has no OS or audio-backend dependencies, so it
//! can be unit-tested offline with synthetic signals.
//!
//! Chain: noise gate -> independent formant warper -> pitch-tracked TD-PSOLA
//! pitch shifter (with a light streaming YIN f0 tracker and optional
//! target-f0 adaptation) -> 3-band EQ -> drive/robot -> reverb -> output gain.
//!
//! The chain can also be split at the gate: [`DspChain::process_gate`] runs
//! before an active AI voice and [`DspChain::process_after_gate`] runs the
//! effects after it (effects-only mode and the AI fallback path).

use std::sync::atomic::{AtomicU32, Ordering};

mod effects;
mod formant;
mod noise_suppress;
mod pitch;

pub use effects::{Biquad, DriveRobot, Reverb, ToneEq};
pub use formant::{
    FormantWarper, frame_size as formant_frame_size, latency_samples as formant_latency_samples,
};
pub use noise_suppress::{NOISE_SUPPRESS_RATE, NoiseSuppressor};
pub use pitch::{
    F0Tracker, PITCH_SHIFTER_LATENCY_MS, PitchShifter, TargetPitch, sanitize_target_f0,
};

/// Default analysis-window hint (ms) passed to [`PitchShifter::new`]. The
/// tracked TD-PSOLA shifter keeps a fixed latency of
/// [`PITCH_SHIFTER_LATENCY_MS`] while active; this value is only the legacy
/// window parameter clamped by the constructor (`5..=100` ms).
pub const DEFAULT_PITCH_WINDOW_MS: f32 = 20.0;

/// Parameters for one block of processing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DspParams {
    /// Pitch shift in semitones (-12..=12).
    pub pitch_semitones: f32,
    /// Final formant position in semitones relative to the natural voice
    /// (-12..=12). Independent from pitch: the TD-PSOLA pitch shifter keeps
    /// formants in place and this warper moves them separately, so
    /// `pitch = +4, formant = +2` sounds higher without sounding like a
    /// chipmunk.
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
    /// Optional target speaking f0 in Hz (60..=600) for presets such as Woman
    /// and Baby: the chain tracks the speaker's median voiced f0 and adapts
    /// the pitch shift towards this value, with `pitch_semitones` as a manual
    /// offset. `None` uses only the fixed `pitch_semitones` shift.
    pub target_f0: Option<f32>,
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
            target_f0: None,
        }
    }
}

impl DspParams {
    /// Returns a copy with every parameter clamped to its safe range.
    pub fn clamped(self) -> Self {
        Self {
            pitch_semitones: clamp_finite(self.pitch_semitones, -24.0, 24.0, 0.0),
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
            target_f0: sanitize_target_f0(self.target_f0),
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
    /// Target f0 in Hz; `0.0` bits mean `None` (no target pitch).
    target_f0: AtomicU32,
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
            target_f0: AtomicU32::new(p.target_f0.unwrap_or(0.0).to_bits()),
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
        self.target_f0
            .store(p.target_f0.unwrap_or(0.0).to_bits(), Ordering::Relaxed);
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
            target_f0: sanitize_target_f0(Some(f32::from_bits(
                self.target_f0.load(Ordering::Relaxed),
            ))),
        }
    }
}

/// Converts dBFS to a linear amplitude factor.
/// Knee of the output soft limiter (-1 dBFS): samples below it pass unchanged.
pub const SOFT_LIMIT_KNEE: f32 = 0.891_251;
/// Absolute ceiling approached (never reached) by the soft limiter.
pub const SOFT_LIMIT_CEILING: f32 = 0.999_9;

/// Soft-knee output limiter for the processed voice (effects and AI voice).
///
/// Transparent below [`SOFT_LIMIT_KNEE`]; above it the signal saturates
/// smoothly with `tanh` towards [`SOFT_LIMIT_CEILING`], so peaks from the RVC
/// generator (or a following gain) can never clip hard at ±1.0.
pub fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let magnitude = x.abs();
    if magnitude <= SOFT_LIMIT_KNEE {
        return x;
    }
    let span = SOFT_LIMIT_CEILING - SOFT_LIMIT_KNEE;
    let limited = SOFT_LIMIT_KNEE + span * ((magnitude - SOFT_LIMIT_KNEE) / span).tanh();
    limited.copysign(x)
}

pub fn db_to_lin(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// One-pole smoothing coefficient for a time constant in milliseconds.
fn time_coeff(ms: f32, sample_rate: f32) -> f32 {
    let samples = (ms.max(0.01) / 1000.0) * sample_rate;
    (-1.0 / samples.max(1.0)).exp()
}

/// Envelope-following noise gate with an RMS level detector and hysteresis.
///
/// The input level is tracked as a smoothed mean square (about 10 ms); the
/// gate opens when the equivalent sine peak (`sqrt(2) * rms`) reaches the
/// threshold and only closes when it falls below 70 % of it (~ -3 dB
/// hysteresis). Compared with a per-sample peak gate, brief noise peaks below
/// the threshold no longer flap the gate open, while the attack/release
/// envelope still fades the audio smoothly.
#[derive(Clone, Debug)]
pub struct NoiseGate {
    sample_rate: f32,
    envelope: f32,
    /// Smoothed mean square of the input (level detector).
    level_power: f32,
    /// One-pole coefficient of the level detector.
    level_coeff: f32,
    /// Gate state with hysteresis (true = open).
    open: bool,
}

/// Time constant of the RMS level detector (milliseconds).
const GATE_LEVEL_MS: f32 = 10.0;
/// Close threshold relative to the open threshold (~ -3 dB hysteresis).
const GATE_CLOSE_RATIO: f32 = 0.7;
/// `sqrt(2) * rms` approximates the peak of a sine at the detected level.
const RMS_TO_PEAK: f32 = std::f32::consts::SQRT_2;

impl NoiseGate {
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = sample_rate.max(1.0);
        Self {
            sample_rate,
            envelope: 0.0,
            level_power: 0.0,
            level_coeff: time_coeff(GATE_LEVEL_MS, sample_rate),
            open: false,
        }
    }

    pub fn reset(&mut self) {
        self.envelope = 0.0;
        self.level_power = 0.0;
        self.open = false;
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
        // Smoothed mean square -> equivalent sine peak (peak-ish level).
        self.level_power = x * x + (self.level_power - x * x) * self.level_coeff;
        let level = self.level_power.max(0.0).sqrt() * RMS_TO_PEAK;
        if level >= threshold {
            self.open = true;
        } else if level < threshold * GATE_CLOSE_RATIO {
            self.open = false;
        }
        let target = if self.open { 1.0 } else { 0.0 };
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

/// Full processing chain:
/// noise gate -> formant warper -> pitch shifter -> 3-band EQ -> drive/robot
/// -> reverb -> output gain.
pub struct DspChain {
    sample_rate: f32,
    gate: NoiseGate,
    formant: FormantWarper,
    pitch: PitchShifter,
    /// LPC-residual PSOLA engine (same pitch tracker/marks, grains cut from
    /// the LPC residual and the envelope re-applied by an all-pole filter).
    pitch_lpc: PitchShifter,
    eq: ToneEq,
    drive: DriveRobot,
    reverb: Reverb,
    /// Slow automatic pitch matching towards `DspParams::target_f0`.
    target_pitch: TargetPitch,
}

impl DspChain {
    pub fn new(sample_rate: f32, pitch_window_ms: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            sample_rate: sr,
            gate: NoiseGate::new(sr),
            formant: FormantWarper::new(sr),
            pitch: PitchShifter::new(sr, pitch_window_ms),
            pitch_lpc: PitchShifter::new_with_lpc(sr, pitch_window_ms, true),
            eq: ToneEq::new(sr),
            drive: DriveRobot::new(),
            reverb: Reverb::new(sr),
            target_pitch: TargetPitch::new(),
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    pub fn reset(&mut self) {
        self.gate.reset();
        self.formant.reset();
        self.pitch.reset();
        self.pitch_lpc.reset();
        self.eq.reset();
        self.drive.reset();
        self.reverb.reset();
        self.target_pitch.reset();
    }

    /// Processes one sample. Prefer [`Self::process_block`] in real-time code.
    pub fn process_sample(&mut self, x: f32, p: &DspParams) -> f32 {
        let mut buf = [x];
        self.process_block(&mut buf, p);
        buf[0]
    }

    /// Processes a block in place, computing all coefficients once.
    pub fn process_block(&mut self, block: &mut [f32], p: &DspParams) {
        self.process_gate(block, p);
        self.process_after_gate(block, p);
    }

    /// First half of the chain: the noise gate only (`gate_threshold_db`,
    /// `gate_attack_ms`, `gate_release_ms`). Used before an active AI voice so
    /// the model only sees gated microphone audio, never pitch, formants, EQ,
    /// drive, robot or reverb.
    pub fn process_gate(&mut self, block: &mut [f32], p: &DspParams) {
        let p = p.clamped();
        let threshold = db_to_lin(p.gate_threshold_db);
        let attack = time_coeff(p.gate_attack_ms, self.sample_rate);
        let release = time_coeff(p.gate_release_ms, self.sample_rate);
        for sample in block.iter_mut() {
            *sample = self.gate.process_with(*sample, threshold, attack, release);
        }
    }

    /// Second half of the chain: formant warper -> pitch shifter -> 3-band EQ
    /// -> drive/robot -> reverb -> output gain. Used after the AI voice on the
    /// fallback path (when the neural stage stops converting) so the fallback
    /// keeps the full effects voice instead of leaking a raw/gated microphone.
    pub fn process_after_gate(&mut self, block: &mut [f32], p: &DspParams) {
        self.process_after_gate_engine(block, p, 0);
    }

    /// Processes one block with an explicit pitch engine: `0` = TD-PSOLA,
    /// `1` = LPC-residual PSOLA. Used by the offline engine comparison.
    pub fn process_block_engine(&mut self, block: &mut [f32], p: &DspParams, engine: u8) {
        self.process_gate(block, p);
        self.process_after_gate_engine(block, p, engine);
    }

    pub fn process_after_gate_engine(&mut self, block: &mut [f32], p: &DspParams, engine: u8) {
        let p = p.clamped();
        let use_lpc = engine == 1;
        // Target-f0 presets (Woman, Baby, custom) adapt the pitch shift to the
        // speaker's tracked median f0; the manual Pitch slider is an offset.
        // The first estimate is locked only after a short agreement and then
        // applied at once; later drift, and a re-latch to a new speaker, glide
        // at the bounded rate.
        let effective_pitch = match p.target_f0 {
            Some(target_hz) => {
                let elapsed_s = block.len() as f32 / self.sample_rate;
                let median = if use_lpc {
                    self.pitch_lpc.median_f0_hz()
                } else {
                    self.pitch.median_f0_hz()
                };
                let auto = self.target_pitch.update(median, elapsed_s, target_hz);
                (p.pitch_semitones + auto).clamp(-12.0, 24.0)
            }
            None => {
                // No target (another preset, manual effects): drop the whole
                // target state, including a half-built agreement, so coming
                // back to a target preset starts a fresh estimate.
                self.target_pitch.reset();
                p.pitch_semitones
            }
        };
        let p = &p;
        let pitch_engine: &mut PitchShifter = if use_lpc {
            &mut self.pitch_lpc
        } else {
            &mut self.pitch
        };
        let ratio = ratio_from_semitones(effective_pitch);
        // The TD-PSOLA pitch shifter copies grains verbatim, so it moves pitch
        // without moving the formants: `formant_semitones` is the final
        // formant position relative to the natural voice (no compensation of
        // the pitch shift is needed anymore).
        let formant_active = p.formant_semitones.abs() > 0.05;
        let formant_ratio = ratio_from_semitones(p.formant_semitones);

        self.eq.set(p.eq_low_db, p.eq_mid_db, p.eq_high_db);
        let gain = db_to_lin(p.gain_db);
        let sr = self.sample_rate;

        for sample in block.iter_mut() {
            let formed = if formant_active {
                self.formant.process(*sample, formant_ratio)
            } else {
                self.formant.reset();
                *sample
            };
            let pitched = pitch_engine.process(formed, ratio);
            let toned = self.eq.process(pitched);
            let driven = self.drive.process(toned, p.drive_db, p.robot_mix, sr);
            let reverbed = self.reverb.process(driven, p.reverb_mix);
            *sample = reverbed * gain;
        }
    }

    /// Drops the state of every effect after the gate (formant, pitch, EQ,
    /// drive/robot, reverb) while keeping the gate envelope untouched.
    pub fn reset_effects(&mut self) {
        self.formant.reset();
        self.pitch.reset();
        self.pitch_lpc.reset();
        self.eq.reset();
        self.drive.reset();
        self.reverb.reset();
        self.target_pitch.reset();
    }
}

/// Frequency ratio for a shift in semitones (12-TET).
fn ratio_from_semitones(semitones: f32) -> f32 {
    2.0_f32.powf(semitones / 12.0)
}

/// Estimated algorithmic latency added by the DSP chain (not counting device
/// buffers or hardware) for the given parameters.
pub fn estimate_dsp_latency_ms(sample_rate: f32, p: &DspParams) -> f32 {
    let p = p.clamped();
    let sr = sample_rate.max(1.0);
    let mut ms = 0.0;
    if p.pitch_semitones.abs() > 0.05 || p.target_f0.is_some() {
        ms += PITCH_SHIFTER_LATENCY_MS;
    }
    if p.formant_semitones.abs() > 0.05 {
        ms += formant::latency_samples(sr) as f32 * 1000.0 / sr;
    }
    ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const SR: f32 = 48_000.0;

    fn sine(freq: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| (TAU * freq * n as f32 / SR).sin())
            .collect()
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
            target_f0: Some(9999.0),
        }
        .clamped();
        assert_eq!(p.pitch_semitones, 24.0);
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
        assert_eq!(p.target_f0, None, "out-of-range target f0 is dropped");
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
            target_f0: Some(205.0),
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

    fn goertzel(samples: &[f32], freq: f32) -> f32 {
        let mut re = 0.0_f32;
        let mut im = 0.0_f32;
        for (i, &v) in samples.iter().enumerate() {
            let ph = TAU * freq * i as f32 / SR;
            re += v * ph.cos();
            im += v * ph.sin();
        }
        (re * re + im * im).sqrt() / (samples.len() as f32 * 0.5)
    }

    #[test]
    fn target_f0_preset_adapts_the_pitch_to_the_speaker() {
        // A 150 Hz speaker with a preset targeting 300 Hz: the chain tracks
        // the speaker and shifts the voiced tone to ~300 Hz by itself.
        let params = DspParams {
            gate_threshold_db: -80.0,
            target_f0: Some(300.0),
            ..Default::default()
        };
        let input: Vec<f32> = (0..144_000)
            .map(|n| {
                let t = n as f32 / SR;
                let mut v = 0.0;
                for h in 1..=8 {
                    v += (0.8 / h as f32) * (TAU * 150.0 * h as f32 * t).sin();
                }
                v
            })
            .collect();
        let mut out = input;
        let mut chain = DspChain::new(SR, 20.0);
        for chunk in out.chunks_mut(480) {
            chain.process_block(chunk, &params);
        }
        let seg = &out[72_000..132_000];
        let at_target = goertzel(seg, 300.0);
        let at_source = goertzel(seg, 150.0);
        assert!(
            at_target > at_source * 2.0 && at_target > 0.05,
            "expected energy at 300 Hz: target {at_target:.3}, source {at_source:.3}"
        );
    }

    #[test]
    fn changing_target_preset_or_leaving_target_mode_starts_a_fresh_estimate() {
        let speech: Vec<f32> = (0..48_000)
            .map(|n| {
                let t = n as f32 / SR;
                let mut v = 0.0;
                for h in 1..=6 {
                    v += (0.7 / h as f32) * (TAU * 150.0 * h as f32 * t).sin();
                }
                v
            })
            .collect();
        let woman = DspParams {
            gate_threshold_db: -80.0,
            target_f0: Some(205.0),
            ..Default::default()
        };
        let baby = DspParams {
            target_f0: Some(400.0),
            ..woman
        };
        let natural = DspParams {
            target_f0: None,
            ..woman
        };
        let mut chain = DspChain::new(SR, 20.0);
        let mut block = speech[..12_000].to_vec();
        for chunk in block.chunks_mut(480) {
            chain.process_block(chunk, &woman);
        }
        assert!(
            chain.target_pitch.estimate_hz().is_some(),
            "speaker estimate should be locked after 250 ms"
        );
        assert!(chain.target_pitch.shift_semitones() > 1.0);
        // Switching Woman -> Baby resets the estimate: provisional zero shift
        // and no locked estimate after the first block of the new preset.
        let mut switched = vec![0.3_f32; 480];
        chain.process_block(&mut switched, &baby);
        assert_eq!(chain.target_pitch.estimate_hz(), None);
        assert_eq!(chain.target_pitch.shift_semitones(), 0.0);
        // Lock Baby, then go to a preset without target (Natural): state is
        // cleared; returning to Woman must not resume the old estimate.
        let mut block = speech[..12_000].to_vec();
        for chunk in block.chunks_mut(480) {
            chain.process_block(chunk, &baby);
        }
        assert!(chain.target_pitch.estimate_hz().is_some());
        let mut natural_block = vec![0.2_f32; 480];
        chain.process_block(&mut natural_block, &natural);
        assert_eq!(chain.target_pitch.estimate_hz(), None);
        let mut back = vec![0.2_f32; 480];
        chain.process_block(&mut back, &woman);
        assert_eq!(chain.target_pitch.estimate_hz(), None);
        assert_eq!(chain.target_pitch.shift_semitones(), 0.0);
    }

    #[test]
    fn target_f0_latency_counts_the_pitch_shifter() {
        let params = DspParams {
            target_f0: Some(205.0),
            ..Default::default()
        };
        assert!((estimate_dsp_latency_ms(SR, &params) - PITCH_SHIFTER_LATENCY_MS).abs() < 0.01);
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
            target_f0: None,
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
    fn gate_and_after_gate_halves_match_the_full_chain() {
        let params = DspParams {
            pitch_semitones: -7.0,
            formant_semitones: -7.0,
            gate_threshold_db: -45.0,
            eq_low_db: -6.0,
            eq_mid_db: 4.0,
            eq_high_db: 3.0,
            drive_db: 9.0,
            robot_mix: 0.25,
            reverb_mix: 0.3,
            gain_db: -2.0,
            ..Default::default()
        };
        let input = sine(330.0, 24_000);
        let mut whole = input.clone();
        DspChain::new(SR, 20.0).process_block(&mut whole, &params);
        let mut split = input;
        let mut chain = DspChain::new(SR, 20.0);
        chain.process_gate(&mut split, &params);
        chain.process_after_gate(&mut split, &params);
        for (i, (a, b)) in whole.iter().zip(&split).enumerate() {
            assert!((a - b).abs() < 1e-4, "mismatch at {i}: {a} vs {b}");
        }
    }

    #[test]
    fn gate_half_never_applies_voice_effects_before_the_ai() {
        // Monster-like effect settings: before an active AI voice only the
        // gate may run, so a 220 Hz tone keeps its pitch, has no drive
        // distortion, no reverb tail and no gain change.
        let params = DspParams {
            pitch_semitones: -7.0,
            formant_semitones: -7.0,
            gate_threshold_db: -45.0,
            eq_low_db: -12.0,
            eq_high_db: 8.0,
            drive_db: 18.0,
            robot_mix: 0.8,
            reverb_mix: 0.4,
            gain_db: 6.0,
            ..Default::default()
        };
        let input = sine(220.0, 48_000);
        let mut gated = input.clone();
        let mut chain = DspChain::new(SR, 20.0);
        chain.process_gate(&mut gated, &params);
        // After the gate opens the block is an exact copy of the input.
        for (i, (a, b)) in input.iter().zip(&gated).enumerate().skip(4_800) {
            assert!(
                (a - b).abs() < 1e-4,
                "gate-only changed sample {i}: {a} vs {b}"
            );
        }
        // The effects half by itself does change the same signal (sanity).
        let mut affected = gated.clone();
        chain.process_after_gate(&mut affected, &params);
        let diff = affected
            .iter()
            .zip(&gated)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            diff > 0.1,
            "effects half should alter the tone, diff {diff}"
        );
    }

    #[test]
    fn reset_effects_keeps_the_gate_envelope() {
        let params = DspParams {
            gate_threshold_db: -45.0,
            reverb_mix: 0.5,
            ..Default::default()
        };
        let mut chain = DspChain::new(SR, 20.0);
        let mut block = vec![0.5_f32; 4_800];
        chain.process_block(&mut block, &params);
        assert!(chain.gate.envelope() > 0.9);
        chain.reset_effects();
        assert!(chain.gate.envelope() > 0.9, "gate envelope must survive");
        // After an effects reset the reverb tail is gone.
        let mut silence = vec![0.0_f32; 4_800];
        chain.process_after_gate(&mut silence, &params);
        assert!(silence.iter().all(|v| v.abs() < 1e-6));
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
            formant_semitones: 0.0,
            ..Default::default()
        };
        assert!((estimate_dsp_latency_ms(SR, &pitch_only) - PITCH_SHIFTER_LATENCY_MS).abs() < 0.01);
        assert!((PITCH_SHIFTER_LATENCY_MS - 15.0).abs() < 0.01);

        // The PSOLA pitch shifter no longer moves formants, so formants are
        // active whenever `formant_semitones` is non-zero (independent of
        // pitch): total = 15 ms PSOLA + 21.3 ms formant STFT at 48 kHz.
        let independent_formant = DspParams {
            pitch_semitones: 4.0,
            formant_semitones: 2.0,
            ..Default::default()
        };
        let expected = 15.0 + formant_latency_samples(SR) as f32 * 1000.0 / SR;
        assert!((estimate_dsp_latency_ms(SR, &independent_formant) - expected).abs() < 0.01);
        let formant_only = DspParams {
            pitch_semitones: 0.0,
            formant_semitones: 2.0,
            ..Default::default()
        };
        assert!(
            (estimate_dsp_latency_ms(SR, &formant_only)
                - formant_latency_samples(SR) as f32 * 1000.0 / SR)
                .abs()
                < 0.01
        );
    }

    #[test]
    fn gate_rms_detector_ignores_short_noise_spikes() {
        let mut gate = NoiseGate::new(SR);
        let params = DspParams {
            gate_threshold_db: -40.0,
            gate_attack_ms: 1.0,
            gate_release_ms: 20.0,
            ..Default::default()
        };
        // Low-level noise (RMS ~0.0035 -> peak-ish ~0.005, well below -40 dBFS)
        // with an occasional single-sample spike above the threshold: the old
        // per-sample gate opened on every spike, the RMS detector must not.
        let mut peak = 0.0_f32;
        let mut rng: u32 = 123_456_789;
        for n in 0..4800 {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            let noise = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let mut x = noise * 0.006;
            if n % 500 == 0 {
                x = 0.02;
            }
            peak = peak.max(gate.process(x, &params).abs());
        }
        assert_eq!(peak, 0.0, "noise spikes must not open the gate");
    }

    #[test]
    fn gate_hysteresis_opens_above_threshold_and_closes_below_margin() {
        let params = DspParams {
            gate_threshold_db: -34.0,
            gate_attack_ms: 1.0,
            gate_release_ms: 5.0,
            ..Default::default()
        };
        let threshold = db_to_lin(params.gate_threshold_db);
        let mut gate = NoiseGate::new(SR);
        let run = |gate: &mut NoiseGate, amp: f32, secs: f32| {
            let n = (secs * SR) as usize;
            for i in 0..n {
                let x = amp * (TAU * 220.0 * i as f32 / SR).sin();
                gate.process(x, &params);
            }
        };
        // Below the threshold: closed.
        run(&mut gate, threshold * 0.8, 0.2);
        assert_eq!(gate.envelope(), 0.0);
        // Above the threshold: opens.
        run(&mut gate, threshold * 1.3, 0.2);
        assert!(
            gate.envelope() > 0.9,
            "gate should open: {}",
            gate.envelope()
        );
        // Between the close (70 %) and open thresholds: hysteresis keeps it open.
        run(&mut gate, threshold * 0.85, 0.2);
        assert!(
            gate.envelope() > 0.9,
            "hysteresis should keep the gate open: {}",
            gate.envelope()
        );
        // Below 70 % of the threshold: closes.
        run(&mut gate, threshold * 0.5, 0.3);
        assert!(
            gate.envelope() < 0.05,
            "gate should close: {}",
            gate.envelope()
        );
    }

    #[test]
    fn soft_limiter_is_transparent_below_knee_and_bounded() {
        for x in [-0.8_f32, -0.5, 0.0, 0.25, SOFT_LIMIT_KNEE] {
            assert_eq!(soft_limit(x), x);
        }
        let a = soft_limit(0.95);
        let b = soft_limit(1.5);
        let c = soft_limit(10.0);
        assert!(a > 0.93 && a < b && b <= c, "{a} {b} {c}");
        assert!(c <= SOFT_LIMIT_CEILING);
        assert!((soft_limit(-2.0) + soft_limit(2.0)).abs() < 1e-6);
        assert_eq!(soft_limit(f32::NAN), 0.0);
        assert!(soft_limit(f32::INFINITY).abs() <= SOFT_LIMIT_CEILING);
    }
}
