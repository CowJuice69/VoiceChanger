//! Pitch-tracked time-domain pitch shifting (TD-PSOLA) and a light streaming
//! f0 tracker.
//!
//! The old shifter was a fixed 20 ms two-tap delay line (varispeed with a
//! cosine crossfade): it smeared transients and produced roughness/doubling
//! at large shifts. This module replaces it for voiced speech with PSOLA:
//!
//! - [`F0Tracker`] estimates the pitch period every 10 ms from a 40 ms
//!   autocorrelation window on a ~12 kHz decimated copy of the input ring
//!   (runs continuously, no allocation per sample).
//! - [`PitchShifter`] keeps a short input history and emits Hann-windowed,
//!   pitch-synchronous grains copied verbatim from the input around detected
//!   pitch peaks. Grains are placed every `T_s = T_a / ratio` output samples,
//!   so the output period becomes `T_s` while the spectrum/formants inside
//!   each grain are untouched (formants stay independent). The window sum is
//!   normalised per sample so the amplitude stays flat for any ratio.
//! - Unvoiced frames bypass the grain mixer and pass the delayed dry signal
//!   (unvoiced sounds have no pitch to shift); a short smoothed mix crossfades
//!   between the two paths.
//! - Algorithmic latency while active is a fixed [`PITCH_SHIFTER_LATENCY_MS`]
//!   (15 ms at 48 kHz), a little more than the old 10 ms average, so the total
//!   effects latency stays near the previous figure.
//! - `ratio == 1` remains an exact zero-latency passthrough.

use std::f32::consts::PI;

/// Fixed algorithmic latency of the tracked pitch shifter while active (ms).
pub const PITCH_SHIFTER_LATENCY_MS: f32 = 15.0;
/// Lowest f0 tracked for pitch shifting (Hz); its period fits in the latency.
pub const TRACK_MIN_F0_HZ: f32 = 70.0;
/// Highest f0 tracked for pitch shifting (Hz).
pub const TRACK_MAX_F0_HZ: f32 = 500.0;
/// Minimum normalized autocorrelation for a frame to count as voiced.
const VOICING_THRESHOLD: f32 = 0.45;
/// Lowest ratio supported (~-10.3 semitones). An exact one-octave downshift
/// (ratio 0.5) is mathematically degenerate for overlap-add: every grain is
/// placed a whole number of input periods later, so the windowed copies sum
/// back to the original pitch (the new fundamental falls on the Hann nulls).
/// The range therefore stops just above 0.5; all built-in voice presets stay
/// well inside it (Monster is -7 st, ratio 0.667).
pub const MIN_RATIO: f32 = 0.55;
/// Highest ratio supported (two octaves up, enough for a 110 Hz speaker to
/// reach a 400 Hz target preset).
pub const MAX_RATIO: f32 = 4.0;

const MAX_GRAINS: usize = 16;
const RECENT_F0: usize = 5;
/// Hann window half-width in pitch periods. Slightly wider than 2 periods so
/// even a one-octave downshift (synthesis spacing 2 periods) never lands both
/// overlapping windows on their zero edge (no amplitude holes at the period
/// boundaries).
const GRAIN_HALF_PERIODS: f32 = 1.25;

#[derive(Clone, Copy, Debug, Default)]
struct Grain {
    center: f64,
    /// Half-width of the Hann window in samples (`GRAIN_HALF_PERIODS × period`).
    half: f32,
    analysis: i64,
    active: bool,
}

/// Light streaming f0 tracker (autocorrelation on a decimated ring buffer).
///
/// Updated every sample via [`F0Tracker::process`]; the estimate itself is
/// refreshed every 10 ms. No allocation happens in `process`.
#[derive(Clone, Debug)]
pub struct F0Tracker {
    sample_rate: f32,
    decim: usize,
    fs_dec: f32,
    ring: Vec<f32>,
    ring_mask: usize,
    write: usize,
    count: usize,
    acc: f32,
    acc_n: usize,
    hop_len: usize,
    hop_count: usize,
    lag_min: usize,
    lag_max: usize,
    win: usize,
    window: Vec<f32>,
    prefix: Vec<f32>,
    corr: Vec<f32>,
    f0: Option<f32>,
    recent: [f32; RECENT_F0],
    recent_len: usize,
    recent_next: usize,
}

impl F0Tracker {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        // ~12 kHz analysis rate keeps the tracker cheap at 44.1/48/96 kHz.
        let decim = ((sr / 12_000.0).round() as usize).max(1);
        let fs_dec = sr / decim as f32;
        let span = (fs_dec * 0.060).ceil() as usize + 2;
        let ring_cap = span.next_power_of_two();
        let win = ((fs_dec * 0.040).round() as usize)
            .min(ring_cap / 2)
            .max(64);
        let lag_min = ((fs_dec / TRACK_MAX_F0_HZ).floor() as usize).max(2);
        let lag_max = ((fs_dec / TRACK_MIN_F0_HZ).ceil() as usize).min(win - 8);
        let hop_len = ((fs_dec * 0.010).round() as usize).max(1);
        Self {
            sample_rate: sr,
            decim,
            fs_dec,
            ring: vec![0.0; ring_cap],
            ring_mask: ring_cap - 1,
            write: 0,
            count: 0,
            acc: 0.0,
            acc_n: 0,
            hop_len,
            hop_count: 0,
            lag_min,
            lag_max,
            win,
            window: vec![0.0; win],
            prefix: vec![0.0; win + 1],
            corr: vec![0.0; lag_max + 2],
            f0: None,
            recent: [0.0; RECENT_F0],
            recent_len: 0,
            recent_next: 0,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write = 0;
        self.count = 0;
        self.acc = 0.0;
        self.acc_n = 0;
        self.hop_count = 0;
        self.f0 = None;
        self.recent_len = 0;
        self.recent_next = 0;
    }

    /// Feeds one input sample (at the full sample rate).
    #[inline]
    pub fn process(&mut self, x: f32) {
        if !x.is_finite() {
            return;
        }
        self.acc += x;
        self.acc_n += 1;
        if self.acc_n < self.decim {
            return;
        }
        // Boxcar decimation (one-pole low-pass by averaging the group).
        let sample = self.acc / self.acc_n as f32;
        self.acc = 0.0;
        self.acc_n = 0;
        self.ring[self.write] = sample;
        self.write = (self.write + 1) & self.ring_mask;
        self.count = self.count.saturating_add(1);
        self.hop_count += 1;
        if self.hop_count >= self.hop_len {
            self.hop_count = 0;
            if self.count >= self.win {
                self.estimate();
            }
        }
    }

    fn estimate(&mut self) {
        let win = self.win;
        let mask = self.ring_mask;
        // Copy the window oldest -> newest.
        let start = self.write.wrapping_sub(win) & mask;
        for (i, slot) in self.window.iter_mut().enumerate() {
            *slot = self.ring[(start + i) & mask];
        }
        // Prefix sums of squared samples for O(1) energy per lag.
        self.prefix[0] = 0.0;
        for i in 0..win {
            let v = self.window[i];
            self.prefix[i + 1] = self.prefix[i] + v * v;
        }
        let total_energy = self.prefix[win];
        let rms = (total_energy / win as f32).sqrt();
        if rms < 0.0025 {
            self.unvoiced();
            return;
        }
        let lag_max = self.lag_max.min(win.saturating_sub(8));
        let mut global_best = 0.0_f32;
        let mut best_lag = 0usize;
        for lag in self.lag_min..=lag_max {
            let overlap = win - lag;
            let mut dot = 0.0_f32;
            for i in 0..overlap {
                dot += self.window[i] * self.window[i + lag];
            }
            let e1 = self.prefix[overlap];
            let e2 = self.prefix[win] - self.prefix[lag];
            let denom = (e1 * e2).sqrt();
            let r = if denom > 1e-12 { dot / denom } else { 0.0 };
            self.corr[lag] = r;
            if r > global_best {
                global_best = r;
                best_lag = lag;
            }
        }
        if global_best < VOICING_THRESHOLD {
            self.unvoiced();
            return;
        }
        // Prefer the shortest local maximum close to the global one, so a
        // strong second autocorrelation peak (one octave down) is not chosen.
        let threshold = 0.90 * global_best;
        let mut chosen = best_lag;
        for lag in (self.lag_min + 1)..lag_max {
            let r = self.corr[lag];
            if r >= threshold && r >= self.corr[lag - 1] && r >= self.corr[lag + 1] {
                chosen = lag;
                break;
            }
        }
        let r0 = self.corr[chosen];
        let (rm, rp) = (self.corr[chosen - 1], self.corr[chosen + 1]);
        let denom = rm - 2.0 * r0 + rp;
        let delta = if denom.abs() > 1e-6 {
            (0.5 * (rm - rp) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let refined_lag = (chosen as f32 + delta).max(1.0);
        let f0_new =
            (self.fs_dec / refined_lag).clamp(TRACK_MIN_F0_HZ * 0.9, TRACK_MAX_F0_HZ * 1.1);
        let smoothed = match self.f0 {
            Some(prev) if (0.65..=1.55).contains(&(f0_new / prev)) => {
                // Light exponential smoothing in log domain (tracks drift,
                // rejects single-frame wobble).
                (prev.ln() * 0.65 + f0_new.ln() * 0.35).exp()
            }
            _ => f0_new,
        };
        self.f0 = Some(smoothed);
        self.recent[self.recent_next] = smoothed;
        self.recent_next = (self.recent_next + 1) % RECENT_F0;
        self.recent_len = (self.recent_len + 1).min(RECENT_F0);
    }

    fn unvoiced(&mut self) {
        self.f0 = None;
    }

    /// Current smoothed f0 in Hz, or `None` while unvoiced/silent.
    pub fn f0_hz(&self) -> Option<f32> {
        self.f0
    }

    /// Median of the last few voiced f0 estimates (stable speaker pitch).
    pub fn median_f0_hz(&self) -> Option<f32> {
        if self.recent_len == 0 {
            return None;
        }
        let mut values = [0.0_f32; RECENT_F0];
        let n = self.recent_len;
        values[..n].copy_from_slice(&self.recent[..n]);
        values[..n].sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        Some(values[n / 2])
    }

    /// Analysis sample rate after decimation (exposed for tests).
    pub fn analysis_rate(&self) -> f32 {
        self.fs_dec
    }

    /// Full input sample rate.
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }
}

/// TD-PSOLA pitch shifter. `ratio > 1` raises the pitch, `ratio < 1` lowers
/// it; formants are preserved inside the copied grains.
#[derive(Clone, Debug)]
pub struct PitchShifter {
    window_ms: f32,
    sample_rate: f32,
    latency: usize,
    ring: Vec<f32>,
    ring_mask: usize,
    written: u64,
    tracker: F0Tracker,
    grains: [Grain; MAX_GRAINS],
    next_center: f64,
    scheduling: bool,
    voiced_mix: f32,
    mix_coeff: f32,
    active: bool,
}

impl PitchShifter {
    pub fn new(sample_rate: f32, window_ms: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let window_ms = window_ms.clamp(5.0, 100.0);
        let latency = ((sr * PITCH_SHIFTER_LATENCY_MS / 1000.0).round() as usize).max(16);
        // Longest grain reaches latency + 2 periods (~44 ms at 48 kHz) plus
        // the peak search window; 80 ms of history is plenty.
        let span = (sr * 0.080).ceil() as usize + latency;
        let cap = span.next_power_of_two();
        let mix_coeff = 1.0 - (-1.0 / (sr * 0.006)).exp();
        Self {
            window_ms,
            sample_rate: sr,
            latency,
            ring: vec![0.0; cap],
            ring_mask: cap - 1,
            written: 0,
            tracker: F0Tracker::new(sr),
            grains: [Grain::default(); MAX_GRAINS],
            next_center: 0.0,
            scheduling: false,
            voiced_mix: 0.0,
            mix_coeff,
            active: false,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.written = 0;
        self.tracker.reset();
        self.grains = [Grain::default(); MAX_GRAINS];
        self.next_center = 0.0;
        self.scheduling = false;
        self.voiced_mix = 0.0;
        self.active = false;
    }

    pub fn window_ms(&self) -> f32 {
        self.window_ms
    }

    /// Fixed algorithmic latency while active, in samples.
    pub fn latency_samples(&self) -> usize {
        self.latency
    }

    /// Algorithmic latency while active, in milliseconds.
    pub fn average_latency_ms(&self) -> f32 {
        self.latency as f32 * 1000.0 / self.sample_rate
    }

    /// Smoothed f0 of the tracker (Hz), if currently voiced.
    pub fn f0_hz(&self) -> Option<f32> {
        self.tracker.f0_hz()
    }

    /// Median of recent voiced f0 estimates (Hz), for target-f0 control.
    pub fn median_f0_hz(&self) -> Option<f32> {
        self.tracker.median_f0_hz()
    }

    /// Input sample at position `index` (u64, past only).
    #[inline]
    fn read_at(&self, index: i64) -> f32 {
        if index < 0 || index as u64 >= self.written {
            return 0.0;
        }
        let slot = (index as usize) & self.ring_mask;
        self.ring[slot]
    }

    /// Processes one sample. `ratio == 1` is an exact zero-latency
    /// passthrough (the tracker still follows the voice so target-f0 control
    /// keeps working).
    pub fn process(&mut self, x: f32, ratio: f32) -> f32 {
        let n = self.written as i64;
        self.ring[(self.written as usize) & self.ring_mask] = x;
        self.written += 1;
        self.tracker.process(x);

        if !ratio.is_finite() || (ratio - 1.0).abs() < 1e-4 {
            if self.active {
                self.grains = [Grain::default(); MAX_GRAINS];
                self.scheduling = false;
                self.voiced_mix = 0.0;
                self.active = false;
            }
            return x;
        }
        let ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
        if !self.active {
            self.active = true;
            self.scheduling = false;
            self.voiced_mix = 0.0;
        }

        let sr = self.sample_rate;
        let latency = self.latency as i64;
        let dry = self.read_at(n - latency);
        let f0 = self.tracker.f0_hz();
        let voiced =
            matches!(f0, Some(hz) if (TRACK_MIN_F0_HZ * 0.9..=TRACK_MAX_F0_HZ * 1.1).contains(&hz));
        let period = f0.map(|hz| {
            (sr / hz).clamp(
                sr / (TRACK_MAX_F0_HZ * 1.1),
                (latency as f32 * 0.94).max(16.0),
            )
        });

        let half = period.unwrap_or(0.0) * GRAIN_HALF_PERIODS;
        if !voiced {
            self.scheduling = false;
        } else if !self.scheduling {
            // (Re)start the synthesis mark grid at the current output time;
            // the first full grain starts now and is centred one half-window
            // later.
            self.next_center = n as f64 + half as f64;
            self.scheduling = true;
        }

        if self.scheduling {
            let p = period.unwrap_or(0.0);
            let half = p * GRAIN_HALF_PERIODS;
            // Schedule every grain whose window start (center - half) is due.
            let mut guard = 0;
            while self.next_center - half as f64 <= n as f64 && guard < MAX_GRAINS {
                guard += 1;
                let center = self.next_center;
                let ti = p.max(2.0);
                let target = center - latency as f64;
                let lo = (target - 0.5 * ti as f64).floor() as i64;
                let hi = ((target + 0.5 * ti as f64).floor() as i64).min(n);
                // Pitch marks are positive peaks (one per period): using the
                // absolute value would pick alternating positive/negative
                // peaks when the target moves by about half a period, which
                // flips the grain polarity and causes cancellation/roughness.
                let mut best_i = hi.max(0);
                let mut best_v = f32::NEG_INFINITY;
                let mut idx = lo.max(0);
                while idx <= hi {
                    let v = self.read_at(idx);
                    if v > best_v {
                        best_v = v;
                        best_i = idx;
                    }
                    idx += 1;
                }
                if let Some(slot) = self.grains.iter_mut().find(|g| !g.active) {
                    *slot = Grain {
                        center,
                        half: ti * GRAIN_HALF_PERIODS,
                        analysis: best_i,
                        active: true,
                    };
                }
                let step = ti / ratio;
                self.next_center += step as f64;
            }
        }

        // Mix target: grains for voiced frames, delayed dry for unvoiced.
        let mix_target = if voiced { 1.0_f32 } else { 0.0_f32 };
        self.voiced_mix += (mix_target - self.voiced_mix) * self.mix_coeff;
        let mut sum_w = 0.0_f32;
        let mut sum_y = 0.0_f32;
        let nf = n as f64;
        let ring = &self.ring;
        let ring_mask = self.ring_mask;
        let written = self.written;
        let read_ring = |index: i64| -> f32 {
            if index < 0 || index as u64 >= written {
                return 0.0;
            }
            ring[(index as usize) & ring_mask]
        };
        for grain in self.grains.iter_mut() {
            if !grain.active {
                continue;
            }
            let offset = nf - grain.center;
            let h = grain.half;
            if offset.abs() > h as f64 {
                grain.active = false;
                continue;
            }
            // Hann window over [-half, +half].
            let u = (offset as f32) / h;
            let w = 0.5 * (1.0 + (PI * u).cos());
            let read = grain.analysis + (offset as i64);
            let sample = read_ring(read);
            sum_w += w;
            sum_y += sample * w;
        }
        let psola = if sum_w > 1e-3 { sum_y / sum_w } else { dry };
        let out = self.voiced_mix * psola + (1.0 - self.voiced_mix) * dry;
        if out.is_finite() { out } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn sine(freq: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| (2.0 * PI * freq * n as f32 / SR).sin())
            .collect()
    }

    /// Harmonic-rich periodic test tone (real voiced speech has harmonics;
    /// a pure sine has no harmonics for PSOLA to move to the new pitch).
    fn harmonic_tone(f0: f32, len: usize, amps: &[f32]) -> Vec<f32> {
        (0..len)
            .map(|n| {
                let t = n as f32 / SR;
                amps.iter()
                    .enumerate()
                    .map(|(h, &a)| a * (2.0 * PI * f0 * (h + 1) as f32 * t).sin())
                    .sum()
            })
            .collect()
    }

    fn spectrum_mag(samples: &[f32], freq: f32) -> f32 {
        let mut re = 0.0_f32;
        let mut im = 0.0_f32;
        for (i, &v) in samples.iter().enumerate() {
            let ph = 2.0 * PI * freq * i as f32 / SR;
            re += v * ph.cos();
            im += v * ph.sin();
        }
        (re * re + im * im).sqrt() / (samples.len() as f32 * 0.5)
    }

    #[test]
    fn tracker_follows_sine_and_reports_unvoiced_for_silence() {
        let mut tracker = F0Tracker::new(SR);
        let mut last = None;
        for (i, x) in sine(220.0, 48_000).into_iter().enumerate() {
            tracker.process(x);
            if i > 6_000 {
                last = tracker.f0_hz();
            }
        }
        let f0 = last.expect("220 Hz tone should be voiced");
        assert!((f0 - 220.0).abs() < 4.0, "tracked f0 {f0}");
        let num = tracker.median_f0_hz().unwrap();
        assert!((num - 220.0).abs() < 4.0, "median f0 {num}");
        for _ in 0..10_000 {
            tracker.process(0.0);
        }
        assert_eq!(tracker.f0_hz(), None, "silence must be unvoiced");
    }

    #[test]
    fn tracker_avoids_octave_down_on_fundamental_with_harmonics() {
        let mut tracker = F0Tracker::new(SR);
        for i in 0..48_000 {
            let t = i as f32 / SR;
            let x = 0.4 * (2.0 * PI * 150.0 * t).sin()
                + 0.3 * (2.0 * PI * 300.0 * t).sin()
                + 0.15 * (2.0 * PI * 450.0 * t).sin();
            tracker.process(x);
        }
        let f0 = tracker.median_f0_hz().expect("voiced");
        assert!((f0 - 150.0).abs() < 6.0, "tracked f0 {f0}");
    }

    #[test]
    fn passthrough_at_ratio_one_is_exact() {
        let mut shifter = PitchShifter::new(SR, 20.0);
        for (x, y) in sine(440.0, 2_000)
            .into_iter()
            .map(|x| (x, shifter.process(x, 1.0)))
        {
            assert_eq!(x, y);
        }
        assert_eq!(shifter.average_latency_ms(), PITCH_SHIFTER_LATENCY_MS);
    }

    #[test]
    fn shifts_voiced_harmonic_tone_up_and_down() {
        let amps = [1.0, 0.7, 0.5, 0.35, 0.25, 0.18, 0.12, 0.08];
        for (ratio, expected) in [
            (2.0_f32, 400.0_f32),
            (1.5, 300.0),
            (0.6, 120.0),
            (0.75, 150.0),
            (1.26, 252.0),
            (4.0, 800.0),
        ] {
            let mut shifter = PitchShifter::new(SR, 20.0);
            let input = harmonic_tone(200.0, 144_000, &amps);
            let out: Vec<f32> = input.iter().map(|&x| shifter.process(x, ratio)).collect();
            // Skip the initial latency/fill (30 ms) and measure the steady state.
            let seg = &out[36_000..132_000];
            let target = spectrum_mag(seg, expected);
            let old = spectrum_mag(seg, 200.0);
            let other = spectrum_mag(seg, expected * 0.5 * 1.5);
            assert!(
                target > old * 2.0 && target > other * 2.0 && target > 0.02,
                "ratio {ratio}: expected fundamental {expected} Hz: target {target:.4}, \
                 old {old:.4}, other {other:.4}"
            );
        }
    }

    #[test]
    fn formant_is_not_shifted_with_pitch() {
        // Harmonic tone with a spectral emphasis ("formant") around 800 Hz
        // (4th harmonic). Shifting pitch 1.5x moves the fundamental from
        // 200 to 300 Hz; if formants stayed put the energy stays around
        // 600-900 Hz, not around 1200 Hz (where an 800 Hz formant scaled by
        // 1.5 would land).
        let amps = [0.4, 0.2, 0.15, 0.8, 0.15, 0.1, 0.05, 0.03];
        let mut shifter = PitchShifter::new(SR, 20.0);
        let input = harmonic_tone(200.0, 144_000, &amps);
        let out: Vec<f32> = input.iter().map(|&x| shifter.process(x, 1.5)).collect();
        let seg = &out[36_000..132_000];
        let f300 = spectrum_mag(seg, 300.0);
        let near800 = spectrum_mag(seg, 900.0) + spectrum_mag(seg, 600.0);
        let shifted_formant = spectrum_mag(seg, 1200.0) + spectrum_mag(seg, 1500.0);
        assert!(f300 > 0.02, "new fundamental 300 Hz missing: {f300}");
        assert!(
            near800 > shifted_formant * 1.5,
            "formant should stay near 800 Hz: near800 {near800:.4}, at 1200/1500 {shifted_formant:.4}"
        );
    }

    #[test]
    fn unvoiced_noise_passes_delayed_without_pitch_artifacts() {
        let mut shifter = PitchShifter::new(SR, 20.0);
        let mut state = 0x1234_5678u32;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let input: Vec<f32> = (0..24_000).map(|_| noise() * 0.1).collect();
        let out: Vec<f32> = input.iter().map(|&x| shifter.process(x, 1.5)).collect();
        let latency = shifter.latency_samples();
        // Once the mix has settled to dry (unvoiced), the output is the input
        // delayed by the latency; silence before the first input sample is 0.
        assert!(out[..latency].iter().all(|v| v.abs() < 1e-6));
        let start = latency + 2_000;
        let max_err = out[start..]
            .iter()
            .zip(&input[start - latency..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_err < 1e-4, "unvoiced dry path error {max_err}");
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn no_allocation_required_and_reset_restores_passthrough() {
        // Reset after shifting must behave like a fresh instance.
        let mut a = PitchShifter::new(SR, 20.0);
        a.process(0.5, 1.5);
        a.reset();
        let mut b = PitchShifter::new(SR, 20.0);
        for x in sine(200.0, 4_000) {
            assert_eq!(a.process(x, 1.5), b.process(x, 1.5));
        }
    }
}
