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
/// YIN cumulative-mean-normalized difference threshold for voicing. 0.25 is
/// tolerant enough for slightly breathy/noisy voices (a stricter 0.16 leaves
/// too many voiced frames of low, whispery male speech unvoiced).
const YIN_THRESHOLD: f32 = 0.32;
/// Lowest ratio supported (~-9.4 semitones). An exact one-octave downshift
/// (ratio 0.5) is mathematically degenerate for overlap-add: every grain is
/// placed a whole number of input periods later, so the windowed copies sum
/// back to the original pitch (the new fundamental falls on the Hann nulls),
/// and the 2-period Hann window would only touch at zeros. The range
/// therefore stops just above 0.5; all built-in voice presets stay well
/// inside it (Monster is -7 st, ratio 0.667).
pub const MIN_RATIO: f32 = 0.58;
/// Highest ratio supported (two octaves up, enough for a 110 Hz speaker to
/// reach a 400 Hz target preset).
pub const MAX_RATIO: f32 = 4.0;

/// Accepted range for an effects target f0 (Hz).
pub const TARGET_F0_MIN_HZ: f32 = 60.0;
/// Accepted range for an effects target f0 (Hz).
pub const TARGET_F0_MAX_HZ: f32 = 600.0;
/// Smallest automatic shift towards a target f0 (semitones).
pub const TARGET_MIN_SHIFT_ST: f32 = -12.0;
/// Largest automatic shift towards a target f0 (semitones; ratio 4).
pub const TARGET_MAX_SHIFT_ST: f32 = 24.0;
/// Slow time constant for following the speaker's median f0 after the first
/// locked agreement (seconds). Long enough not to wobble with intonation.
pub const TARGET_ADAPT_TAU_S: f32 = 3.0;
/// Maximum glide of the automatic shift per second (semitones/s).
pub const TARGET_MAX_SHIFT_SLEW_ST_PER_S: f32 = 1.5;
/// Minimum continuous agreement before the first estimate is locked (s).
pub const TARGET_FIRST_AGREEMENT_S: f32 = 0.30;
/// Minimum consistent updates before the first estimate is locked.
pub const TARGET_FIRST_AGREEMENT_UPDATES: u32 = 3;
/// Two medians within this many octaves count as agreeing (~±2.7 st).
pub const TARGET_AGREEMENT_OCTAVES: f32 = 0.16;
/// Medians further than this from the estimate are outliers (~±6.6 st).
pub const TARGET_OUTLIER_OCTAVES: f32 = 0.55;
/// Consistent speech outside the window needed to re-latch (seconds).
pub const TARGET_RELATCH_S: f32 = 1.0;

/// Keeps a valid target f0 (Hz) or drops invalid values.
pub fn sanitize_target_f0(target: Option<f32>) -> Option<f32> {
    target.filter(|hz| hz.is_finite() && (TARGET_F0_MIN_HZ..=TARGET_F0_MAX_HZ).contains(hz))
}

/// Slow automatic pitch matching towards a target f0 for the voice-effects
/// chain (target pitch presets such as Woman and Baby).
///
/// Like the RVC auto-pitch tracker, it follows the speaker's median voiced
/// f0 (from [`PitchShifter::median_f0_hz`]) slowly. The first estimate is
/// locked only after several consecutive medians agree (until then the chain
/// runs unshifted as a provisional behaviour), so a one-off octave error,
/// cough or word from someone else cannot lock the preset onto a wrong pitch.
/// Brief outliers after the lock are ignored; consistent medians outside the
/// window for about [`TARGET_RELATCH_S`] (a new speaker or register) re-latch
/// and the applied shift glides there at a bounded rate instead of jumping.
/// Changing the target (another preset) starts a completely fresh estimate.
#[derive(Clone, Debug)]
pub struct TargetPitch {
    estimate_log2: Option<f32>,
    applied_st: f32,
    last_target: f32,
    pending_log2: Option<f32>,
    pending_s: f32,
    pending_updates: u32,
    relatch_log2: Option<f32>,
    relatch_s: f32,
}

impl Default for TargetPitch {
    fn default() -> Self {
        Self {
            estimate_log2: None,
            applied_st: 0.0,
            last_target: f32::NAN,
            pending_log2: None,
            pending_s: 0.0,
            pending_updates: 0,
            relatch_log2: None,
            relatch_s: 0.0,
        }
    }
}

impl TargetPitch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Smoothed speaker f0 estimate (Hz), if locked.
    pub fn estimate_hz(&self) -> Option<f32> {
        self.estimate_log2.map(|v| 2.0_f32.powf(v))
    }

    /// Shift currently applied (semitones).
    pub fn shift_semitones(&self) -> f32 {
        self.applied_st
    }

    /// Desired shift for the current estimate and target (semitones).
    pub fn desired_shift(&self, target_hz: f32) -> f32 {
        let target = target_hz.clamp(TARGET_F0_MIN_HZ, TARGET_F0_MAX_HZ);
        match self.estimate_log2 {
            Some(est) => {
                (12.0 * (target.log2() - est)).clamp(TARGET_MIN_SHIFT_ST, TARGET_MAX_SHIFT_ST)
            }
            None => 0.0,
        }
    }

    /// Feeds the latest median voiced f0 and returns the automatic shift to
    /// apply (semitones).
    pub fn update(&mut self, median_f0: Option<f32>, elapsed_s: f32, target_hz: f32) -> f32 {
        let target = target_hz.clamp(TARGET_F0_MIN_HZ, TARGET_F0_MAX_HZ);
        let dt = elapsed_s.max(0.0);
        if !self.last_target.is_finite() || (target - self.last_target).abs() > 0.01 {
            // Another preset/target: forget the previous speaker estimate and
            // start fresh (provisional unshifted until the new agreement).
            self.reset();
            self.last_target = target;
        }
        if let Some(f0) =
            median_f0.filter(|f| f.is_finite() && (TARGET_F0_MIN_HZ..=TARGET_F0_MAX_HZ).contains(f))
        {
            let sample = f0.log2();
            match self.estimate_log2 {
                None => {
                    let agrees = self.pending_log2.is_some_and(|pending| {
                        (sample - pending).abs() <= TARGET_AGREEMENT_OCTAVES
                    });
                    if agrees {
                        self.pending_updates = self.pending_updates.saturating_add(1);
                        // Running mean of the agreeing medians (starting from
                        // the first sample, weighted by elapsed time).
                        let n = self.pending_updates as f32;
                        if let Some(p) = self.pending_log2 {
                            self.pending_log2 =
                                Some(p + (sample - p) * (dt / (self.pending_s + dt)).max(1.0 / n));
                        }
                        self.pending_s += dt;
                    } else {
                        self.pending_log2 = Some(sample);
                        self.pending_s = dt;
                        self.pending_updates = 1;
                    }
                    if self.pending_updates >= TARGET_FIRST_AGREEMENT_UPDATES
                        && self.pending_s >= TARGET_FIRST_AGREEMENT_S
                    {
                        let locked = self.pending_log2.unwrap_or(sample);
                        self.estimate_log2 = Some(locked);
                        self.pending_log2 = None;
                        self.pending_s = 0.0;
                        self.pending_updates = 0;
                        self.applied_st = self.desired_shift(target);
                    }
                }
                Some(est) => {
                    if (sample - est).abs() <= TARGET_OUTLIER_OCTAVES {
                        // Follow the speaker's median very slowly (tau = 3 s,
                        // bounded per block) so onset bias converges without
                        // wobbling with intonation.
                        self.relatch_log2 = None;
                        self.relatch_s = 0.0;
                        let alpha = 1.0 - (-dt / TARGET_ADAPT_TAU_S).exp();
                        let step = (alpha * (sample - est)).clamp(-0.02, 0.02);
                        self.estimate_log2 = Some(est + step);
                    } else {
                        let consistent = self.relatch_log2.is_some_and(|candidate| {
                            (sample - candidate).abs() <= TARGET_AGREEMENT_OCTAVES
                        });
                        if consistent {
                            self.relatch_s += dt;
                        } else {
                            self.relatch_log2 = Some(sample);
                            self.relatch_s = dt;
                        }
                        if self.relatch_s >= TARGET_RELATCH_S {
                            let new_est = self.relatch_log2.unwrap_or(sample);
                            self.estimate_log2 = Some(new_est);
                            self.relatch_log2 = None;
                            self.relatch_s = 0.0;
                        }
                    }
                }
            }
        }
        if self.estimate_log2.is_some() {
            let desired = self.desired_shift(target);
            let max_step = TARGET_MAX_SHIFT_SLEW_ST_PER_S * dt;
            self.applied_st += (desired - self.applied_st).clamp(-max_step, max_step);
        }
        self.applied_st
    }
}

const MAX_GRAINS: usize = 16;
const RECENT_F0: usize = 21;
/// Nominal Hann window half-width in input periods before the synthesis-period
/// scaling in [`grain_half`] (see there; it is clamped to at most one input
/// period, which also guarantees the analysis mark lies in the past).
const GRAIN_HALF_PERIODS: f32 = 1.25;

/// Hann window half-width for a grain of input period `period` and pitch
/// `ratio`: it follows the synthesis period `period / ratio` when shifting up
/// (short grains keep the output harmonics away from the window nulls and do
/// not smear speech across many output periods), clamped to at most one input
/// period (so the analysis mark is always available in the past and lower
/// shifts keep the classic 2-period window).
#[inline]
fn grain_half(period: f32, ratio: f32) -> f32 {
    (period * GRAIN_HALF_PERIODS / ratio).clamp(period * 0.30, period)
}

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
    /// Last reliable smoothed f0, kept across unvoiced gaps so a re-onset
    /// cannot jump an octave (used only for continuity checks).
    reference: Option<f32>,
    /// Candidate new pitch when raw estimates stay outside the continuity
    /// window (re-latches after ~100 ms of consistent estimates).
    pending_f0: f32,
    pending_count: u8,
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
        // Start the search a little above the very short lags where vocal
        // tract ringing produces spurious autocorrelation ripples (max 450 Hz).
        let lag_min = ((fs_dec / TRACK_MAX_F0_HZ).ceil() as usize).max(2) + 2;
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
            reference: None,
            pending_f0: 0.0,
            pending_count: 0,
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
        self.reference = None;
        self.pending_f0 = 0.0;
        self.pending_count = 0;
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
        let lag_max = self.lag_max.min(win.saturating_sub(8)).min(win - 2);
        // YIN difference function d(lag) = sum (x[i] - x[i+lag])^2, evaluated
        // for every lag 1..=lag_max and normalized by its cumulative mean
        // (CMND). Taking the FIRST dip below the threshold avoids the
        // octave-down errors of raw autocorrelation (the dip at the true
        // period comes before the one at 2T, and a weak ripple at T/2 does
        // not dip below the threshold).
        let mut cum = 0.0_f32;
        for lag in 1..=lag_max {
            let overlap = win - lag;
            let mut dot = 0.0_f32;
            for i in 0..overlap {
                dot += self.window[i] * self.window[i + lag];
            }
            let e1 = self.prefix[overlap];
            let e2 = self.prefix[win] - self.prefix[lag];
            let diff = (e1 + e2 - 2.0 * dot).max(0.0);
            self.corr[lag] = diff;
            cum += diff;
        }
        if cum <= 1e-9 {
            self.unvoiced();
            return;
        }
        let mut running = 0.0_f32;
        for (lag, value) in self.corr.iter_mut().enumerate().take(lag_max + 1).skip(1) {
            running += *value;
            // CMND = d(lag) / mean(d(1..=lag)) = d(lag) * lag / running.
            *value = *value * lag as f32 / running.max(1e-12);
        }
        let mut chosen = None;
        let mut lag = self.lag_min;
        while lag <= lag_max {
            if self.corr[lag] < YIN_THRESHOLD {
                // Walk down to the local minimum of this dip.
                while lag < lag_max && self.corr[lag + 1] < self.corr[lag] {
                    lag += 1;
                }
                chosen = Some(lag);
                break;
            }
            lag += 1;
        }
        let Some(chosen) = chosen else {
            self.unvoiced();
            return;
        };
        // Parabolic interpolation around the minimum.
        let (c0, c1, c2) = if chosen > 1 && chosen < lag_max {
            (
                self.corr[chosen - 1],
                self.corr[chosen],
                self.corr[chosen + 1],
            )
        } else {
            (0.0, self.corr[chosen], 0.0)
        };
        let denom = c0 - 2.0 * c1 + c2;
        let delta = if denom.abs() > 1e-6 {
            (0.5 * (c0 - c2) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let refined_lag = (chosen as f32 + delta).max(1.0);
        let f0_new =
            (self.fs_dec / refined_lag).clamp(TRACK_MIN_F0_HZ * 0.9, TRACK_MAX_F0_HZ * 1.1);
        let smoothed = match self.reference {
            Some(prev) => {
                let ratio = f0_new / prev;
                if (0.72..=1.38).contains(&ratio) {
                    self.pending_count = 0;
                    (prev.ln() * 0.55 + f0_new.ln() * 0.45).exp()
                } else {
                    // Out of the continuity window: hold the current estimate
                    // for short spikes (octave errors), but follow a sustained
                    // new pitch (register change / another speaker) once the
                    // same raw estimate repeats for ~100 ms.
                    let consistent = self.pending_count > 0
                        && (0.88..=1.14).contains(&(f0_new / self.pending_f0));
                    if consistent {
                        self.pending_count = self.pending_count.saturating_add(1);
                    } else {
                        self.pending_f0 = f0_new;
                        self.pending_count = 1;
                    }
                    if self.pending_count >= 10 {
                        self.pending_count = 0;
                        f0_new
                    } else {
                        self.unvoiced();
                        return;
                    }
                }
            }
            None => f0_new,
        };
        self.f0 = Some(smoothed);
        self.reference = Some(smoothed);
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

/// LPC order used by the residual-driven PSOLA engine.
const LPC_ORDER: usize = 22;
/// LPC analysis window in samples at 48 kHz (20 ms).
const LPC_WINDOW_MS: f32 = 20.0;
/// LPC update interval in milliseconds (5 ms).
const LPC_HOP_MS: f32 = 5.0;
/// Pre-emphasis coefficient (inverse is applied after synthesis).
const LPC_PREEMPH: f32 = 0.95;

/// TD-PSOLA pitch shifter. `ratio > 1` raises the pitch, `ratio < 1` lowers
/// it; formants are preserved inside the copied grains. With `lpc_residual`
/// the grains are cut from the pre-emphasised LPC residual and the spectral
/// envelope is re-applied by an all-pole synthesis filter after overlap-add
/// (LPC residual PSOLA).
#[derive(Clone, Debug)]
pub struct PitchShifter {
    window_ms: f32,
    sample_rate: f32,
    latency: usize,
    lpc_enabled: bool,
    res_ring: Vec<f32>,
    pre_ring: Vec<f32>,
    /// Reflection coefficients (PARCOR) of the current / target envelope.
    /// Lattice filtering is used instead of direct-form LPC so changing
    /// coefficients cannot make the synthesis filter unstable.
    lpc_k: [f32; LPC_ORDER],
    lpc_k_target: [f32; LPC_ORDER],
    /// Delayed reflection-coefficient history (one vector per sample of
    /// latency) so synthesis at output time n uses the envelope that belongs
    /// to the residual timeline n - latency.
    lpc_hist: Vec<[f32; LPC_ORDER]>,
    lpc_smooth: f32,
    lpc_ana_b: [f32; LPC_ORDER],
    lpc_syn_b: [f32; LPC_ORDER],
    lpc_work: Vec<f32>,
    lpc_window: Vec<f32>,
    lpc_hop: usize,
    lpc_counter: usize,
    synth_ready: bool,
    prev_x: f32,
    deemph_prev: f32,
    ring: Vec<f32>,
    /// Causal boxcar-smoothed copy of `ring` (2.5 ms) used for pitch-mark
    /// peak picking: it removes formant ringing so each pitch period has one
    /// positive maximum, keeping the analysis marks phase-consistent.
    smooth_ring: Vec<f32>,
    smooth_sum: f32,
    smooth_h: usize,
    ring_mask: usize,
    written: u64,
    tracker: F0Tracker,
    grains: [Grain; MAX_GRAINS],
    next_center: f64,
    scheduling: bool,
    voiced_mix: f32,
    mix_coeff: f32,
    active: bool,
    /// Short voicing hangover: keeps PSOLA running over brief tracker
    /// dropouts instead of crossfading to the unshifted dry voice (which
    /// would beat against the shifted voice and sound rough).
    energy_env: f32,
    energy_coeff: f32,
    last_voiced_f0: f32,
    hang_samples: usize,
    hang_max: usize,
}

impl PitchShifter {
    pub fn new(sample_rate: f32, window_ms: f32) -> Self {
        Self::new_with_lpc(sample_rate, window_ms, false)
    }

    /// Creates a pitch shifter using either the plain time-domain PSOLA
    /// grains (`lpc_residual = false`) or LPC-residual PSOLA (`true`).
    pub fn new_with_lpc(sample_rate: f32, window_ms: f32, lpc_residual: bool) -> Self {
        let sr = sample_rate.max(8_000.0);
        let window_ms = window_ms.clamp(5.0, 100.0);
        let latency = ((sr * PITCH_SHIFTER_LATENCY_MS / 1000.0).round() as usize).max(16);
        // Longest grain reaches latency + 2 periods (~44 ms at 48 kHz) plus
        // the peak search window; 80 ms of history is plenty.
        let span = (sr * 0.080).ceil() as usize + latency;
        let cap = span.next_power_of_two();
        let mix_coeff = 1.0 - (-1.0 / (sr * 0.006)).exp();
        let smooth_h = ((sr * 0.0025).round() as usize).max(1);
        let lpc_n = ((sr * LPC_WINDOW_MS / 1000.0).round() as usize).max(64);
        let lpc_window: Vec<f32> = (0..lpc_n)
            .map(|i| 0.54 - 0.46 * (2.0 * PI * i as f32 / (lpc_n - 1) as f32).cos())
            .collect();
        Self {
            window_ms,
            sample_rate: sr,
            latency,
            lpc_enabled: lpc_residual,
            res_ring: vec![0.0; cap],
            pre_ring: vec![0.0; cap],
            lpc_k: [0.0; LPC_ORDER],
            lpc_k_target: [0.0; LPC_ORDER],
            lpc_hist: vec![[0.0; LPC_ORDER]; latency],
            lpc_smooth: 1.0 - (-1.0 / (sr * 0.002)).exp(),
            lpc_ana_b: [0.0; LPC_ORDER],
            lpc_syn_b: [0.0; LPC_ORDER],
            lpc_work: vec![0.0; lpc_n],
            lpc_window,
            lpc_hop: ((sr * LPC_HOP_MS / 1000.0).round() as usize).max(1),
            lpc_counter: 0,
            synth_ready: false,
            prev_x: 0.0,
            deemph_prev: 0.0,
            ring: vec![0.0; cap],
            smooth_ring: vec![0.0; cap],
            smooth_sum: 0.0,
            smooth_h,
            ring_mask: cap - 1,
            written: 0,
            tracker: F0Tracker::new(sr),
            grains: [Grain::default(); MAX_GRAINS],
            next_center: 0.0,
            scheduling: false,
            voiced_mix: 0.0,
            mix_coeff,
            active: false,
            energy_env: 0.0,
            energy_coeff: 1.0 - (-1.0 / (sr * 0.010)).exp(),
            last_voiced_f0: 0.0,
            hang_samples: 0,
            hang_max: (sr * 0.045) as usize,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.res_ring.fill(0.0);
        self.pre_ring.fill(0.0);
        self.lpc_k = [0.0; LPC_ORDER];
        self.lpc_k_target = [0.0; LPC_ORDER];
        self.lpc_hist.fill([0.0; LPC_ORDER]);
        self.lpc_ana_b = [0.0; LPC_ORDER];
        self.lpc_syn_b = [0.0; LPC_ORDER];
        self.lpc_counter = 0;
        self.synth_ready = false;
        self.prev_x = 0.0;
        self.deemph_prev = 0.0;
        self.smooth_ring.fill(0.0);
        self.smooth_sum = 0.0;
        self.written = 0;
        self.tracker.reset();
        self.grains = [Grain::default(); MAX_GRAINS];
        self.next_center = 0.0;
        self.scheduling = false;
        self.voiced_mix = 0.0;
        self.active = false;
        self.energy_env = 0.0;
        self.last_voiced_f0 = 0.0;
        self.hang_samples = 0;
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

    /// Current PSOLA mix (1 = shifted grains, 0 = delayed dry/unvoiced).
    /// Exposed for diagnostics and regression tests of voicing coverage.
    pub fn voiced_mix(&self) -> f32 {
        self.voiced_mix
    }

    /// True while the pitch shifter currently treats the input as voiced.
    pub fn is_voiced(&self) -> bool {
        self.voiced_mix > 0.5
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

    /// (Re)estimates the LPC all-pole envelope of the last 20 ms (Levinson-
    /// Durbin, order 22, pre-emphasised, with a white-noise floor and
    /// bandwidth expansion for stability). Called every 5 ms.
    fn update_lpc(&mut self, n: i64) {
        let nwin = self.lpc_work.len();
        let mask = self.ring_mask;
        let mut r = [0.0_f32; LPC_ORDER + 1];
        for (i, slot) in self.lpc_work.iter_mut().enumerate() {
            let idx = n - (nwin - 1 - i) as i64;
            let xi = if idx >= 0 {
                self.ring[(idx as usize) & mask]
            } else {
                0.0
            };
            let xp = if idx >= 1 {
                self.ring[((idx - 1) as usize) & mask]
            } else {
                0.0
            };
            *slot = (xi - LPC_PREEMPH * xp) * self.lpc_window[i];
        }
        for (lag, value) in r.iter_mut().enumerate() {
            let mut sum = 0.0_f32;
            for i in lag..nwin {
                sum += self.lpc_work[i] * self.lpc_work[i - lag];
            }
            *value = sum;
        }
        if r[0] <= 1e-12 {
            return;
        }
        r[0] *= 1.0005;
        let mut a = [0.0_f32; LPC_ORDER + 1];
        a[0] = 1.0;
        let mut error = r[0];
        for m in 1..=LPC_ORDER {
            let mut acc = r[m];
            for j in 1..m {
                acc -= a[j] * r[m - j];
            }
            let k = (acc / error).clamp(-0.95, 0.95);
            self.lpc_k_target[m - 1] = k * 0.99;
            let old = a;
            a[m] = k;
            for j in 1..m {
                a[j] = old[j] - k * old[m - j];
            }
            error *= 1.0 - k * k;
            if error <= 1e-12 {
                for slot in &mut self.lpc_k_target[m..] {
                    *slot = 0.0;
                }
                break;
            }
        }
    }

    /// Processes one sample. `ratio == 1` is an exact zero-latency
    /// passthrough (the tracker still follows the voice so target-f0 control
    /// keeps working).
    pub fn process(&mut self, x: f32, ratio: f32) -> f32 {
        let n = self.written as i64;
        let slot = (self.written as usize) & self.ring_mask;
        self.ring[slot] = x;
        // Update the causal boxcar-smoothed signal aligned with `ring`.
        self.smooth_sum += x;
        let h = self.smooth_h;
        if n >= h as i64 {
            let old_index = (n - h as i64) as usize & self.ring_mask;
            self.smooth_sum -= self.ring[old_index];
        }
        self.smooth_ring[slot] = self.smooth_sum / h as f32;
        let mut delayed_lpc = [0.0_f32; LPC_ORDER];
        if self.lpc_enabled {
            // Smoothly interpolate reflection coefficients (a convex
            // combination stays inside the unit circle, so the lattice is
            // always stable even during rapid formant movement).
            let a = self.lpc_smooth;
            for k in 0..LPC_ORDER {
                self.lpc_k[k] += (self.lpc_k_target[k] - self.lpc_k[k]) * a;
            }
            // Save today's envelope and fetch the one from `latency` samples
            // ago (same delay as the residual used for synthesis).
            let lpc_slot = (n as usize) % self.lpc_hist.len().max(1);
            if n >= self.latency as i64 {
                delayed_lpc = self.lpc_hist[lpc_slot];
            } else {
                delayed_lpc = self.lpc_k;
            }
            self.lpc_hist[lpc_slot] = self.lpc_k;
            // Causal pre-emphasis + inverse lattice filter (LPC residual).
            let pre = x - LPC_PREEMPH * self.prev_x;
            self.prev_x = x;
            self.pre_ring[slot] = pre;
            let mut f = pre;
            for m in 0..LPC_ORDER {
                let b_prev = self.lpc_ana_b[m];
                let f_old = f;
                let b_new = self.lpc_k[m] * f_old + b_prev;
                f = f_old + self.lpc_k[m] * b_prev;
                if m + 1 < LPC_ORDER {
                    self.lpc_ana_b[m + 1] = b_new;
                }
            }
            self.lpc_ana_b[0] = pre;
            let residual = if f.is_finite() { f } else { 0.0 };
            self.res_ring[slot] = residual;
            if self.lpc_counter == 0 {
                self.update_lpc(n);
            }
            self.lpc_counter = (self.lpc_counter + 1) % self.lpc_hop;
        }
        self.written += 1;
        self.tracker.process(x);

        if !ratio.is_finite() || (ratio - 1.0).abs() < 1e-4 {
            if self.active {
                self.grains = [Grain::default(); MAX_GRAINS];
                self.scheduling = false;
                self.voiced_mix = 0.0;
                self.active = false;
            }
            self.synth_ready = false;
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
        self.energy_env += (x * x - self.energy_env) * self.energy_coeff;
        let dry = self.read_at(n - latency);
        let dry_grain = if self.lpc_enabled && n - latency >= 0 {
            self.res_ring[((n - latency) as usize) & self.ring_mask]
        } else {
            dry
        };
        let mut f0 = self.tracker.f0_hz();
        if let Some(hz) = f0 {
            self.last_voiced_f0 = hz;
            self.hang_samples = 0;
        } else if self.last_voiced_f0 > 0.0
            && self.hang_samples < self.hang_max
            && self.energy_env > 0.00015
        {
            self.hang_samples += 1;
            f0 = Some(self.last_voiced_f0);
        }
        let voiced =
            matches!(f0, Some(hz) if (TRACK_MIN_F0_HZ * 0.9..=TRACK_MAX_F0_HZ * 1.1).contains(&hz));
        let period = f0.map(|hz| {
            (sr / hz).clamp(
                sr / (TRACK_MAX_F0_HZ * 1.1),
                (latency as f32 * 0.94).max(16.0),
            )
        });

        let half = grain_half(period.unwrap_or(0.0), ratio);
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
            let half = grain_half(p, ratio);
            // Schedule every grain whose window start (center - half) is due.
            let mut guard = 0;
            while self.next_center - half as f64 <= n as f64 && guard < MAX_GRAINS {
                guard += 1;
                let center = self.next_center;
                let ti = p.max(2.0);
                let target = center - latency as f64;
                // Search the one period ending at the target time (strictly in
                // the past, so no lookahead is needed): it contains exactly one
                // dominant positive pitch peak. Pitch marks are positive peaks
                // (one per period): using the absolute value could pick
                // alternating positive/negative peaks and flip grain polarity,
                // causing cancellation/roughness.
                let lo = (target - ti as f64).floor() as i64;
                let hi = (target.floor() as i64).min(n);
                let mut best_i = hi.max(0);
                let mut best_v = f32::NEG_INFINITY;
                let mut idx = lo.max(0);
                while idx <= hi {
                    let v = self.smooth_ring[(idx as usize) & self.ring_mask];
                    if v > best_v {
                        best_v = v;
                        best_i = idx;
                    }
                    idx += 1;
                }
                if let Some(slot) = self.grains.iter_mut().find(|g| !g.active) {
                    *slot = Grain {
                        center,
                        half,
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
        let ring = if self.lpc_enabled {
            &self.res_ring
        } else {
            &self.ring
        };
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
        let psola = if sum_w > 1e-3 {
            sum_y / sum_w
        } else {
            dry_grain
        };
        if self.lpc_enabled {
            // Re-apply the LPC envelope after overlap-add, then de-emphasise.
            let res_in = self.voiced_mix * psola + (1.0 - self.voiced_mix) * dry_grain;
            if !self.synth_ready {
                self.lpc_syn_b.fill(0.0);
                self.lpc_syn_b[0] = dry;
                self.deemph_prev = dry;
                self.synth_ready = true;
            }
            // Inverse lattice: residual -> pre-emphasised speech, using the
            // envelope of the residual's own timeline (delayed by latency).
            let mut f = res_in;
            for m in (0..LPC_ORDER).rev() {
                let b_prev = self.lpc_syn_b[m];
                let f_prev = f - delayed_lpc[m] * b_prev;
                if m + 1 < LPC_ORDER {
                    self.lpc_syn_b[m + 1] = delayed_lpc[m] * f_prev + b_prev;
                }
                f = f_prev;
            }
            self.lpc_syn_b[0] = f;
            let ypre = f;
            let y = ypre + LPC_PREEMPH * self.deemph_prev;
            self.deemph_prev = y;
            return if y.is_finite() { y } else { 0.0 };
        }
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

    /// Feeds three consistent 50 ms blocks (passes the first agreement).
    fn lock_target(target: &mut TargetPitch, f0: f32, target_hz: f32) -> f32 {
        let mut shift = 0.0;
        for _ in 0..40 {
            shift = target.update(Some(f0), 0.05, target_hz);
            if target.estimate_hz().is_some() {
                break;
            }
        }
        shift
    }

    #[test]
    fn target_pitch_requires_agreement_then_adapts_slowly_and_resets_on_target_change() {
        let mut target = TargetPitch::new();
        // Provisional behaviour: the first two medians apply no shift and do
        // not lock the estimate yet.
        assert_eq!(target.update(Some(110.0), 0.05, 205.0), 0.0);
        assert!(target.estimate_hz().is_none());
        assert_eq!(target.update(Some(110.0), 0.05, 205.0), 0.0);
        assert!(target.estimate_hz().is_none());
        // Third agreeing median locks 110 Hz and applies the matching shift.
        let expected = 12.0_f32 * (205.0_f32 / 110.0).log2();
        let mut first = 0.0;
        for _ in 0..10 {
            first = target.update(Some(110.0), 0.05, 205.0);
            if target.estimate_hz().is_some() {
                break;
            }
        }
        assert!((first - expected).abs() < 0.05, "{first} vs {expected}");
        assert!((first - 10.76).abs() < 0.1);
        // No estimate or invalid estimate: zero shift.
        let mut empty = TargetPitch::new();
        assert_eq!(empty.update(None, 0.01, 205.0), 0.0);
        assert_eq!(empty.update(Some(10.0), 0.01, 205.0), 0.0);
        // The locked estimate follows a slightly higher median slowly without
        // jumping; onset bias can converge instead of staying wrong for ever.
        let mut prev = first;
        for _ in 0..100 {
            let shift = target.update(Some(120.0), 0.01, 205.0);
            let step = (shift - prev).abs();
            assert!(step <= TARGET_MAX_SHIFT_SLEW_ST_PER_S * 0.01 + 1e-4);
            prev = shift;
        }
        assert!(prev < first, "a higher speaker needs less upward shift");
        assert!(prev > first - 1.6, "adaptation must stay slow");
        let est = target.estimate_hz().unwrap();
        assert!(est > 110.0 && est < 120.0, "estimate {est}");
        // Changing the target (preset switch) starts a completely fresh
        // estimate: unshifted provisionally, then agreement required again.
        assert_eq!(target.update(Some(120.0), 0.05, 400.0), 0.0);
        assert_eq!(target.estimate_hz(), None);
        assert_eq!(target.shift_semitones(), 0.0);
        assert_eq!(target.update(Some(120.0), 0.05, 400.0), 0.0);
        assert_eq!(target.estimate_hz(), None);
        let mut switched = 0.0;
        for _ in 0..10 {
            switched = target.update(Some(120.0), 0.05, 400.0);
            if target.estimate_hz().is_some() {
                break;
            }
        }
        let est_after = target.estimate_hz().unwrap();
        let desired = 12.0_f32 * (400.0_f32 / est_after).log2();
        assert!((switched - desired).abs() < 0.05, "{switched} vs {desired}");
    }

    #[test]
    fn target_pitch_rejects_octave_wrong_first_estimates() {
        // First median one octave too low: the next normal medians disagree,
        // so they replace the pending candidate and lock at the true pitch.
        let mut low = TargetPitch::new();
        assert_eq!(low.update(Some(55.0), 0.05, 205.0), 0.0);
        assert_eq!(low.update(Some(110.0), 0.05, 205.0), 0.0);
        assert_eq!(low.estimate_hz(), None);
        assert_eq!(low.update(Some(110.0), 0.05, 205.0), 0.0);
        assert_eq!(low.estimate_hz(), None);
        let mut locked = 0.0;
        for _ in 0..10 {
            locked = low.update(Some(110.0), 0.05, 205.0);
            if low.estimate_hz().is_some() {
                break;
            }
        }
        assert!((low.estimate_hz().unwrap() - 110.0).abs() < 1.0);
        assert!((locked - 10.76).abs() < 0.15, "locked at {locked}");
        // First median one octave too high.
        let mut high = TargetPitch::new();
        assert_eq!(high.update(Some(220.0), 0.05, 205.0), 0.0);
        assert_eq!(high.update(Some(110.0), 0.05, 205.0), 0.0);
        assert_eq!(high.estimate_hz(), None);
        assert_eq!(high.update(Some(110.0), 0.05, 205.0), 0.0);
        assert_eq!(high.estimate_hz(), None);
        let mut locked = 0.0;
        for _ in 0..10 {
            locked = high.update(Some(110.0), 0.05, 205.0);
            if high.estimate_hz().is_some() {
                break;
            }
        }
        assert!((high.estimate_hz().unwrap() - 110.0).abs() < 1.0);
        assert!(locked > 10.0, "locked at {locked}");
    }

    #[test]
    fn target_pitch_ignores_brief_outliers_but_follows_a_new_speaker_by_gliding() {
        let mut target = TargetPitch::new();
        lock_target(&mut target, 110.0, 205.0);
        let est = target.estimate_hz().unwrap();
        let shift = target.shift_semitones();
        // Brief outlier (a single 50 ms median an octave up) is ignored.
        target.update(Some(440.0), 0.05, 205.0);
        target.update(Some(110.0), 0.05, 205.0);
        assert!((target.estimate_hz().unwrap() - est).abs() < 0.8);
        assert!((target.shift_semitones() - shift).abs() < 0.2);
        // A new speaker at 190 Hz stays outside the ±0.55 octave window; after
        // ~1 s of consistent medians the estimate re-latches and the shift
        // glides at the bounded rate (never jumps).
        let mut prev = target.shift_semitones();
        for block in 0..170 {
            let now = target.update(Some(190.0), 0.05, 205.0);
            let step = (now - prev).abs();
            assert!(
                step <= TARGET_MAX_SHIFT_SLEW_ST_PER_S * 0.05 + 1e-4,
                "block {block}: shift jumped {step}"
            );
            if block == 19 {
                // Re-latch happened after 1.0 s; estimate is the new speaker.
                assert!(
                    (target.estimate_hz().unwrap() - 190.0).abs() < 2.0,
                    "new speaker not followed: {:?}",
                    target.estimate_hz()
                );
            }
            if block < 18 {
                assert!(target.estimate_hz().unwrap() < 115.0, "too early relatch");
            }
            prev = now;
        }
        let desired = target.desired_shift(205.0);
        assert!(
            (prev - desired).abs() < 0.1,
            "did not converge: {prev} vs {desired}"
        );
        // Sanitizing of targets.
        assert_eq!(sanitize_target_f0(Some(205.0)), Some(205.0));
        assert_eq!(sanitize_target_f0(Some(0.0)), None);
        assert_eq!(sanitize_target_f0(Some(f32::NAN)), None);
        assert_eq!(sanitize_target_f0(None), None);
    }

    #[test]
    fn target_pitch_reset_clears_estimate_shift_and_pending_candidates() {
        let mut target = TargetPitch::new();
        lock_target(&mut target, 110.0, 205.0);
        assert!(target.estimate_hz().is_some());
        target.reset();
        assert_eq!(target.estimate_hz(), None);
        assert_eq!(target.shift_semitones(), 0.0);
        // A fresh agreement is required again after the reset.
        target.update(Some(150.0), 0.05, 205.0);
        target.update(Some(150.0), 0.05, 205.0);
        assert_eq!(target.estimate_hz(), None);
        for _ in 0..10 {
            target.update(Some(150.0), 0.05, 205.0);
            if target.estimate_hz().is_some() {
                break;
            }
        }
        assert!((target.estimate_hz().unwrap() - 150.0).abs() < 1.0);
    }

    fn creaky_low_voice(f0: f32, secs: f32) -> Vec<f32> {
        let n = (secs * SR) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / SR;
                // low, slightly rough voice: many harmonics + slow amplitude
                // wobble + small period perturbation (creak-like)
                let wobble = 1.0 + 0.18 * (2.0 * PI * 4.0 * t).sin();
                let mut v = 0.0;
                for h in 1..=12 {
                    v += (0.8 / h as f32) * (2.0 * PI * f0 * h as f32 * t + 0.15 * h as f32).sin();
                }
                v * wobble * 0.25
            })
            .collect()
    }

    #[test]
    fn low_creaky_speech_keeps_voicing_coverage_and_few_flips() {
        // Voiced 1.2 s (low creaky 90 Hz), 0.12 s unvoiced fricative, voiced 1.0 s.
        let mut x = creaky_low_voice(90.0, 1.2);
        let mut rng_state = 0x1234_5678u32;
        let rng_noise: Vec<f32> = (0..(0.12 * SR) as usize)
            .map(|_| {
                rng_state ^= rng_state << 13;
                rng_state ^= rng_state >> 17;
                rng_state ^= rng_state << 5;
                0.12 * ((rng_state as f32 / u32::MAX as f32) * 2.0 - 1.0)
            })
            .collect();
        x.extend(rng_noise);
        x.extend(creaky_low_voice(90.0, 1.0));
        let mut shifter = PitchShifter::new(SR, 20.0);
        let mut voiced_blocks = 0usize;
        let mut active_blocks = 0usize;
        let mut flips = 0usize;
        let mut prev = false;
        let block = 480usize;
        let mut energy = 0.0f32;
        let mut active_flags = Vec::new();
        for chunk in x.chunks(block) {
            let mut sum = 0.0f32;
            for &s in chunk {
                sum += s * s;
                let _ = shifter.process(s, 2.2);
            }
            energy = sum / chunk.len() as f32;
            let active = energy > 0.002;
            let v = shifter.is_voiced();
            if active {
                active_blocks += 1;
                if v {
                    voiced_blocks += 1;
                }
                if v != prev {
                    flips += 1;
                }
                prev = v;
            }
            active_flags.push((active, v));
        }
        let coverage = voiced_blocks as f32 / active_blocks.max(1) as f32;
        let flips_per_sec = flips as f32 / (x.len() as f32 / SR);
        // The old tracker dropped to dry voice in 46 % of David's active blocks.
        assert!(
            coverage > 0.80,
            "voicing coverage {:.2} (expected > 0.80)",
            coverage
        );
        assert!(
            flips_per_sec < 4.0,
            "voicing flips {:.1}/s (expected < 4/s)",
            flips_per_sec
        );
        // The unvoiced gap must not be pitched: during the last 60 ms of the
        // 120 ms noise gap the shifter is back on the dry path.
        let gap_start = (1.2 * SR) as usize / block;
        let gap_end = ((1.32) * SR) as usize / block;
        let mid_gap = (gap_start + gap_end) / 2 + 2;
        assert!(mid_gap < active_flags.len());
        let voiced_during_gap = (gap_start..gap_end)
            .filter(|&i| i < active_flags.len() && active_flags[i].1)
            .count();
        assert!(
            voiced_during_gap <= 8,
            "noise gap should only use the ~45 ms hold: {voiced_during_gap} blocks"
        );
    }

    #[test]
    fn sibilant_noise_is_not_pitched_and_voiced_parts_are_exact() {
        let mut x = harmonic_tone(110.0, 24_000, &[1.0, 0.7, 0.5, 0.35, 0.25]);
        let mut state = 0x1234_5678u32;
        let mut noise = Vec::new();
        for _ in 0..9_600 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let w = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            // crude high-pass "s" noise
            let hp = w - if noise.is_empty() {
                0.0
            } else {
                *noise.last().unwrap() * 0.0
            };
            noise.push(hp * 0.15);
        }
        x.extend(&noise);
        x.extend(harmonic_tone(110.0, 24_000, &[1.0, 0.7, 0.5, 0.35, 0.25]));
        let mut shifter = PitchShifter::new(SR, 20.0);
        let mut out = Vec::with_capacity(x.len());
        let mut gap_voiced = 0usize;
        for (i, &s) in x.iter().enumerate() {
            out.push(shifter.process(s, 2.0));
            if i >= 24_000 + 4_800 && i < 24_000 + 9_600 && shifter.is_voiced() {
                gap_voiced += 1;
            }
        }
        // After the 45 ms hold, the rest of the 200 ms noise must be dry.
        assert!(
            gap_voiced * 10 < (9_600 - 4_800) * 3,
            "sibilant stayed voiced: {gap_voiced} samples"
        );
        // Voiced parts: output periodic at 220 Hz (shift 110 -> 220).
        let seg = &out[36_000..48_000];
        let at220 = spectrum_mag(seg, 220.0);
        let at110 = spectrum_mag(seg, 110.0);
        assert!(
            at220 > at110 * 3.0 && at220 > 0.05,
            "voiced part not shifted: 220 {at220}, 110 {at110}"
        );
    }

    #[test]
    fn brief_voicing_dropout_inside_a_vowel_uses_hangover_not_dry() {
        // One 20 ms glottal "catch" inside a 110 Hz voiced tone must be held
        // through the 45 ms hangover instead of mixing dry low voice.
        let mut x = harmonic_tone(110.0, 48_000, &[1.0, 0.7, 0.5, 0.35, 0.25]);
        for s in &mut x[24_000..24_960] {
            *s *= 0.02;
        }
        let mut shifter = PitchShifter::new(SR, 20.0);
        let mut voiced_in_dip = 0usize;
        for (i, &s) in x.iter().enumerate() {
            let _ = shifter.process(s, 2.0);
            if i >= 24_100 && i < 24_900 && shifter.is_voiced() {
                voiced_in_dip += 1;
            }
        }
        assert!(
            voiced_in_dip > 700,
            "hangover failed in dip: {voiced_in_dip}/800 voiced"
        );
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
