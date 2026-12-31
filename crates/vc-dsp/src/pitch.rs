//! Formant-aware time-domain pitch shifting (TD-PSOLA) and a light streaming
//! f0 tracker.
//!
//! - [`F0Tracker`] estimates the pitch period every 10 ms with YIN's
//!   cumulative-mean-normalized difference on a 40 ms window of a ~12 kHz
//!   decimated copy of the input (threshold 0.32, continuity window and a
//!   pending re-latch; runs continuously, no allocation per sample).
//! - [`PitchShifter`] keeps a short input history plus a 2.5 ms causal boxcar
//!   low-band copy used for voicing and pitch marks. Voiced grains are Hann
//!   windows of half-width `period / formant_ratio` (clamped below the fixed
//!   latency); each is placed every `period / pitch_ratio` output samples and
//!   replayed from its analysis mark at `formant_ratio` speed. Placement sets
//!   the output pitch, playback speed moves the whole spectral envelope
//!   (formants), and a `sqrt(pitch_ratio / formant_ratio)` gain plus per-sample
//!   window-sum normalization keeps the loudness. The first mark in a voiced
//!   run is the low-band peak in the period before the target; following
//!   marks follow the previous mark by waveform similarity inside the next
//!   period. When the tracker briefly has no estimate, the last pitch is held
//!   for up to 300 ms while the sound is dominated by the low band (so onsets,
//!   creak and phrase ends stay voiced; fricatives are released at once).
//!   Unvoiced frames still use short Hann grains (6 ms half-width, 5 ms
//!   jittered hop) at the formant speed. Both paths share one fixed latency.
//! - Algorithmic latency while active is a fixed [`PITCH_SHIFTER_LATENCY_MS`]
//!   (20 ms at 48 kHz) for pitch and formants together.
//! - `pitch_ratio == 1` and `formant_ratio == 1` is an exact zero-latency
//!   passthrough (the tracker keeps running for target-f0 control).

use std::f32::consts::PI;

/// Fixed algorithmic latency of the tracked pitch shifter while active (ms).
pub const PITCH_SHIFTER_LATENCY_MS: f32 = 20.0;
/// Lowest f0 tracked for pitch shifting (Hz); its period fits in the latency.
pub const TRACK_MIN_F0_HZ: f32 = 70.0;
/// Upper end of the tracker's range (Hz). The search starts slightly above the
/// matching lag, so pitches are reliable up to about 450 Hz; higher ones are
/// followed near there or an octave lower.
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

const MAX_GRAINS: usize = 32;
const RECENT_F0: usize = 21;

/// One windowed piece of input being replayed.
#[derive(Clone, Copy, Debug, Default)]
struct Grain {
    /// Output position of the window centre.
    center: f64,
    /// Half-width of the Hann window in output samples.
    half: f32,
    /// Input position replayed at the window centre.
    analysis: f64,
    /// Read speed: moves the formants inside the grain.
    warp: f64,
    gain: f32,
    /// Smallest window sum to divide by. 1 keeps the natural fade between
    /// pulses that do not overlap; 0 evens out overlapping windows.
    floor: f32,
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
                // A strong upper formant (as in /i/) splits the dip into
                // ripples: take the deepest one next to the first.
                for near in lag + 1..=(lag + lag / 8 + 1).min(lag_max) {
                    if self.corr[near] < self.corr[lag] {
                        lag = near;
                    }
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

/// Input low band used for marks and voicing: length of the causal boxcar (ms).
const SMOOTH_MS: f32 = 2.5;
/// Window half-length and mean hop of the grains used for unvoiced sound (ms).
const UNVOICED_HALF_MS: f32 = 6.0;
const UNVOICED_HOP_MS: f32 = 5.0;
/// Longest time a low-band sound without a tracker estimate keeps the last
/// known pitch (s): covers onsets, creak and phrase ends.
const VOICING_HOLD_S: f32 = 0.30;
/// Share of the energy that must lie in the low band to count as voice.
const LOW_BAND_SHARE: f32 = 0.12;
/// Energy (mean square) below which nothing is treated as voice.
const VOICING_MIN_ENERGY: f32 = 0.000_02;
/// Weight of the low-band level against waveform similarity (0..=1) when the
/// next pitch mark is chosen.
const MARK_LEVEL_WEIGHT: f32 = 0.25;
/// Crossfade between the live input and the effect when it is switched (ms).
const SWITCH_FADE_MS: f32 = 10.0;
/// Range of the formant ratio (one octave each way).
const MIN_FORMANT_RATIO: f32 = 0.5;
const MAX_FORMANT_RATIO: f32 = 2.0;

/// Pitch and formant shifter (TD-PSOLA with resampled grains).
///
/// Every grain spans about one input period on each side of a pitch mark. It
/// is replayed every `period / ratio` samples, which sets the pitch, and read
/// at `formant_ratio` speed, which moves the whole spectral envelope and so
/// the formants. Both are independent and share one fixed latency.
#[derive(Clone, Debug)]
pub struct PitchShifter {
    window_ms: f32,
    sample_rate: f32,
    latency: usize,
    ring: Vec<f32>,
    /// Causal boxcar-smoothed copy of `ring`: it removes formant ringing, so
    /// each pitch period has one positive maximum.
    smooth_ring: Vec<f32>,
    smooth_sum: f64,
    smooth_h: usize,
    ring_mask: usize,
    written: u64,
    tracker: F0Tracker,
    grains: [Grain; MAX_GRAINS],
    next_center: f64,
    /// Last pitch mark, while the voice has not been interrupted.
    last_mark: Option<f64>,
    active: bool,
    /// Share of the shifted signal (0..=1): crossfades with the live input
    /// when the effect starts or stops, so switching does not click.
    mix: f32,
    mix_step: f32,
    voiced: bool,
    energy_env: f32,
    low_env: f32,
    energy_coeff: f32,
    last_voiced_f0: f32,
    hold_samples: usize,
    hold_max: usize,
    rng: u32,
}

impl PitchShifter {
    pub fn new(sample_rate: f32, window_ms: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let latency = ((sr * PITCH_SHIFTER_LATENCY_MS / 1000.0).round() as usize).max(16);
        // Oldest sample a grain can read: latency, one search period and one
        // warped half window. 100 ms of history is plenty.
        let span = (sr * 0.100).ceil() as usize + latency;
        let cap = span.next_power_of_two();
        Self {
            window_ms: window_ms.clamp(5.0, 100.0),
            sample_rate: sr,
            latency,
            ring: vec![0.0; cap],
            smooth_ring: vec![0.0; cap],
            smooth_sum: 0.0,
            smooth_h: ((sr * SMOOTH_MS / 1000.0).round() as usize).max(1),
            ring_mask: cap - 1,
            written: 0,
            tracker: F0Tracker::new(sr),
            grains: [Grain::default(); MAX_GRAINS],
            next_center: 0.0,
            last_mark: None,
            active: false,
            mix: 0.0,
            mix_step: 1000.0 / (sr * SWITCH_FADE_MS),
            voiced: false,
            energy_env: 0.0,
            low_env: 0.0,
            energy_coeff: 1.0 - (-1.0 / (sr * 0.010)).exp(),
            last_voiced_f0: 0.0,
            hold_samples: 0,
            hold_max: (sr * VOICING_HOLD_S) as usize,
            rng: 0x2545_F491,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.smooth_ring.fill(0.0);
        self.smooth_sum = 0.0;
        self.written = 0;
        self.tracker.reset();
        self.grains = [Grain::default(); MAX_GRAINS];
        self.next_center = 0.0;
        self.last_mark = None;
        self.active = false;
        self.mix = 0.0;
        self.voiced = false;
        self.energy_env = 0.0;
        self.low_env = 0.0;
        self.last_voiced_f0 = 0.0;
        self.hold_samples = 0;
        self.rng = 0x2545_F491;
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

    /// True while the pitch shifter currently treats the input as voiced.
    pub fn is_voiced(&self) -> bool {
        self.voiced
    }

    /// Input sample at `index`; `0.0` outside the recorded past.
    #[inline]
    fn read_at(&self, index: i64) -> f32 {
        if index < 0 || index as u64 >= self.written {
            return 0.0;
        }
        self.ring[(index as usize) & self.ring_mask]
    }

    /// Input at a fractional position (cubic Hermite interpolation).
    #[inline]
    fn read_frac(&self, position: f64) -> f32 {
        let base = position.floor();
        let t = (position - base) as f32;
        let i = base as i64;
        let y1 = self.read_at(i);
        if t < 1e-4 {
            return y1;
        }
        let y0 = self.read_at(i - 1);
        let y2 = self.read_at(i + 1);
        let y3 = self.read_at(i + 2);
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * t + c2) * t + c1) * t + y1
    }

    #[inline]
    fn smooth_at(&self, index: i64) -> f32 {
        if index < 0 || index as u64 >= self.written {
            return f32::NEG_INFINITY;
        }
        self.smooth_ring[(index as usize) & self.ring_mask]
    }

    /// Pitch mark for a grain: the low-band peak in the period that ends at
    /// `target`, moved to the true local maximum when it lies on the edge of
    /// that range (an edge sample would misalign the grain and sound rough).
    fn find_mark(&self, target: f64, period: f64, latest: i64) -> f64 {
        let hi = target.floor() as i64;
        let lo = ((target - period).ceil() as i64).max(0);
        let mut best = hi.max(0);
        let mut best_value = f32::NEG_INFINITY;
        for index in lo..=hi {
            let value = self.smooth_at(index);
            if value > best_value {
                best_value = value;
                best = index;
            }
        }
        let reach = (period * 0.5) as i64;
        let limit = (best + reach).min(latest);
        while best < limit && self.smooth_at(best + 1) > self.smooth_at(best) {
            best += 1;
        }
        let limit = (best - reach).max(1);
        while best > limit && self.smooth_at(best - 1) > self.smooth_at(best) {
            best -= 1;
        }
        // Undo the delay of the causal boxcar.
        best as f64 - (self.smooth_h as f64 - 1.0) * 0.5
    }

    /// Next pitch mark: the position in the period that ends at `target` whose
    /// surroundings look most like those of the `last` mark. Peaks alone move
    /// between the ripples of a vowel, which makes the output rough; a small
    /// weight on the low-band level keeps the marks from drifting off the
    /// pulses.
    fn follow_mark(&self, last: f64, target: f64, period: f64) -> f64 {
        const COARSE: i64 = 8;
        const FINE: i64 = 2;
        let delay = ((self.smooth_h - 1) / 2) as i64;
        let last = last.round() as i64;
        let hi = target.floor() as i64;
        let lo = (target - period).ceil() as i64;
        let span = (period * 0.5) as i64;
        let score = |ring: &[f32], shift: i64, candidate: i64, step: i64| -> f32 {
            let (mut dot, mut a2, mut b2) = (0.0_f32, 1e-9_f32, 1e-9_f32);
            let mut k = -span;
            while k <= span {
                let a = ring[((last + shift + k).max(0) as usize) & self.ring_mask];
                let b = ring[((candidate + shift + k).max(0) as usize) & self.ring_mask];
                dot += a * b;
                a2 += a * a;
                b2 += b * b;
                k += step;
            }
            dot / (a2 * b2).sqrt()
        };
        let mut peak = 1e-6_f32;
        let mut index = lo;
        while index <= hi {
            peak = peak.max(self.smooth_at(index + delay));
            index += COARSE;
        }
        let mut best = hi;
        let mut best_score = f32::NEG_INFINITY;
        let mut index = lo;
        while index <= hi {
            let level = (self.smooth_at(index + delay) / peak).clamp(-1.0, 1.0);
            let value = score(&self.smooth_ring, delay, index, COARSE) + MARK_LEVEL_WEIGHT * level;
            if value > best_score {
                best_score = value;
                best = index;
            }
            index += COARSE;
        }
        let around = best;
        best_score = f32::NEG_INFINITY;
        for index in (around - COARSE)..=(around + COARSE) {
            let value = score(&self.ring, 0, index, FINE);
            if value > best_score {
                best_score = value;
                best = index;
            }
        }
        best as f64
    }

    /// Pitch shift only (formants stay in place).
    pub fn process(&mut self, x: f32, ratio: f32) -> f32 {
        self.process_shaped(x, ratio, 1.0)
    }

    /// Processes one sample. With both ratios at 1 it is an exact zero-latency
    /// passthrough (the tracker still follows the voice so target-f0 control
    /// keeps working).
    pub fn process_shaped(&mut self, x: f32, ratio: f32, formant_ratio: f32) -> f32 {
        let x = if x.is_finite() { x } else { 0.0 };
        let n = self.written as i64;
        let slot = (self.written as usize) & self.ring_mask;
        self.smooth_sum += f64::from(x);
        if n >= self.smooth_h as i64 {
            let old = (n - self.smooth_h as i64) as usize & self.ring_mask;
            self.smooth_sum -= f64::from(self.ring[old]);
        }
        self.ring[slot] = x;
        let low = (self.smooth_sum / self.smooth_h as f64) as f32;
        self.smooth_ring[slot] = low;
        self.written += 1;
        self.tracker.process(x);
        self.energy_env += (x * x - self.energy_env) * self.energy_coeff;
        self.low_env += (low * low - self.low_env) * self.energy_coeff;

        let ratio = if ratio.is_finite() { ratio } else { 1.0 };
        let warp = if formant_ratio.is_finite() {
            formant_ratio.clamp(MIN_FORMANT_RATIO, MAX_FORMANT_RATIO)
        } else {
            1.0
        };
        let f0 = self.voicing();
        let bypass = (ratio - 1.0).abs() < 1e-4 && (warp - 1.0).abs() < 1e-3;
        if bypass {
            self.mix = (self.mix - self.mix_step).max(0.0);
            if self.mix == 0.0 {
                if self.active {
                    self.grains = [Grain::default(); MAX_GRAINS];
                    self.last_mark = None;
                    self.active = false;
                }
                return x;
            }
        }
        let ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
        if !self.active {
            self.active = true;
            self.next_center = n as f64;
            if n == 0 {
                self.mix = 1.0;
            }
        }
        if !bypass {
            self.mix = (self.mix + self.mix_step).min(1.0);
        }
        self.schedule(n, f0, ratio, warp);

        let mut sum_w = 0.0_f32;
        let mut sum_y = 0.0_f32;
        let mut floor = 0.0_f32;
        for index in 0..MAX_GRAINS {
            let grain = self.grains[index];
            if !grain.active {
                continue;
            }
            let offset = n as f64 - grain.center;
            let half = f64::from(grain.half);
            if offset > half {
                self.grains[index].active = false;
                continue;
            }
            if offset < -half {
                continue;
            }
            let w = 0.5 * (1.0 + (PI * (offset / half) as f32).cos());
            sum_w += w;
            floor += w * grain.floor;
            sum_y += w * grain.gain * self.read_frac(grain.analysis + offset * grain.warp);
        }
        let mut out = if sum_w > 1e-4 {
            sum_y / sum_w.max(floor / sum_w)
        } else {
            0.0
        };
        if self.mix < 1.0 {
            out = x + (out - x) * self.mix;
        }
        if out.is_finite() { out } else { 0.0 }
    }

    /// Current pitch when the input is voice. The tracker needs about 40 ms of
    /// regular periods; at onsets, in creaky parts and at phrase ends the last
    /// known pitch is kept while the sound is dominated by the low band, so
    /// the speaker's own low pitch does not leak through. Fricatives have
    /// almost no low band and are released at once.
    fn voicing(&mut self) -> Option<f32> {
        let f0 = if let Some(hz) = self.tracker.f0_hz() {
            self.last_voiced_f0 = hz;
            self.hold_samples = 0;
            Some(hz)
        } else if self.last_voiced_f0 > 0.0
            && self.energy_env > VOICING_MIN_ENERGY
            && self.low_env > LOW_BAND_SHARE * self.energy_env
        {
            if self.hold_samples < self.hold_max {
                self.hold_samples += 1;
                Some(self.last_voiced_f0)
            } else {
                None
            }
        } else {
            self.hold_samples = 0;
            None
        };
        self.voiced = f0.is_some();
        f0
    }

    /// Starts every grain whose window begins at sample `n`.
    fn schedule(&mut self, n: i64, f0: Option<f32>, ratio: f32, warp: f32) {
        let latency = self.latency as f64;
        for _ in 0..4 {
            let (half, hop, gain, floor, period) = match f0 {
                Some(hz) => {
                    let period = (self.sample_rate / hz).clamp(16.0, self.latency as f32);
                    let half = (period / warp).min(self.latency as f32 * 0.95);
                    let hop = period / ratio;
                    // Keeps the loudness: overlapping pulses are averaged by
                    // the window sum and separate pulses fade out between
                    // each other; both cost energy.
                    let overlap = half / hop;
                    let gain = overlap.max(1.0 / overlap).sqrt().min(2.83);
                    let floor = if overlap < 1.0 { 1.0 } else { 0.0 };
                    (half, hop, gain, floor, f64::from(period))
                }
                None => {
                    self.rng ^= self.rng << 13;
                    self.rng ^= self.rng >> 17;
                    self.rng ^= self.rng << 5;
                    let jitter = 0.8 + 0.4 * (self.rng as f32 / u32::MAX as f32);
                    let ms = self.sample_rate / 1000.0;
                    (
                        UNVOICED_HALF_MS * ms,
                        UNVOICED_HOP_MS * ms * jitter,
                        1.0,
                        0.0,
                        0.0,
                    )
                }
            };
            let mut center = self.next_center;
            let late = n as f64 - (center - f64::from(half));
            if late < 0.0 {
                break;
            }
            // A clearly late grain (change from unvoiced to voiced) starts
            // now, never in the middle of its window.
            if late > f64::from(half) * 0.06 {
                center = n as f64 + f64::from(half);
            }
            let target = center - latency;
            let analysis = if f0.is_some() {
                // Newest mark whose warped grain never reads the future.
                let reach = f64::from(half) * f64::from((warp - 1.0).max(0.0));
                let latest = ((center - reach).floor() as i64 - 3).min(n);
                let mark = match self.last_mark {
                    Some(last) => self.follow_mark(last, target, period),
                    None => self.find_mark(target, period, latest),
                };
                self.last_mark = Some(mark);
                mark
            } else {
                self.last_mark = None;
                target
            };
            if let Some(slot) = self.grains.iter_mut().find(|grain| !grain.active) {
                *slot = Grain {
                    center,
                    half,
                    analysis,
                    warp: f64::from(warp),
                    gain,
                    floor,
                    active: true,
                };
            }
            self.next_center = center + f64::from(hop);
        }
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
        let mut active_flags = Vec::new();
        for chunk in x.chunks(block) {
            let mut sum = 0.0f32;
            for &s in chunk {
                sum += s * s;
                let _ = shifter.process(s, 2.2);
            }
            let energy = sum / chunk.len() as f32;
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
            if (24_000 + 4_800..24_000 + 9_600).contains(&i) && shifter.is_voiced() {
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
            if (24_100..24_900).contains(&i) && shifter.is_voiced() {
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

    #[test]
    fn grains_never_read_past_the_newest_sample() {
        // At the extreme ratios and formant ratios the cubic interpolation of
        // every active grain must stay within the samples written so far.
        for rate in [44_100.0f32, 48_000.0, 96_000.0] {
            for f0 in [70.0f32, 175.0, 500.0] {
                for ratio in [4.0f32, 0.58] {
                    for warp in [0.5f32, 1.0, 2.0] {
                        let mut shifter = PitchShifter::new(rate, 20.0);
                        let samples = (rate * 0.3) as usize;
                        for n in 0..samples {
                            let t = n as f32 / rate;
                            let mut x = 0.0f32;
                            for h in 1..=12 {
                                x += (0.8 / h as f32) * (2.0 * PI * f0 * h as f32 * t).sin();
                            }
                            let _ = shifter.process_shaped(x * 0.2, ratio, warp);
                            for grain in &shifter.grains {
                                if !grain.active {
                                    continue;
                                }
                                let max_read = grain.analysis + f64::from(grain.half) * grain.warp;
                                let last_sample = grain.center + f64::from(grain.half);
                                // +2 for the cubic Hermite lookahead.
                                assert!(
                                    max_read + 2.0 <= last_sample + 1e-6,
                                    "rate {rate} f0 {f0} ratio {ratio} warp {warp} at {n}: \
                                     reads {max_read:.2} but the window ends at {last_sample:.2}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
