//! Automatic pitch matching for RVC voices.
//!
//! A voice model expects a speaker around its own training f0 (for example a
//! female model around 210 Hz). When the speaker is much lower (a male voice
//! around 110 Hz) the generator receives a low f0 and sounds creaky. This
//! module tracks the speaker's median voiced f0 from the RMVPE frames that
//! the pipeline already computes and slowly adapts a semitone shift towards
//! the voice's target f0 (`target_f0` in `rvc.json`, default
//! [`DEFAULT_TARGET_F0_HZ`]). The manual Pitch slider remains an offset added
//! on top of this automatic shift.
//!
//! Robustness:
//! - the first estimate is locked only after at least
//!   [`FIRST_AGREEMENT_CHUNKS`] consecutive chunk medians agree within
//!   [`AGREEMENT_OCTAVES`]; until then no shift is applied (provisional
//!   behaviour: manual offset only), so a single octave error, cough or word
//!   from another person cannot lock the stream onto a wrong pitch;
//! - after the lock, chunk medians inside ±[`OUTLIER_OCTAVES`] adapt slowly;
//! - medians outside that window are ignored while they are brief; when the
//!   same new pitch stays consistent for [`RELATCH_VOICED_S`] seconds of
//!   voiced speech (a new speaker or a real register change), the estimate
//!   re-latches to it and the applied shift **glides** there at no more than
//!   [`MAX_SHIFT_SLEW_ST_PER_S`] instead of jumping.

/// Target speaking f0 used when `rvc.json` has no `target_f0`.
pub const DEFAULT_TARGET_F0_HZ: f32 = 210.0;
/// Accepted range for `target_f0` in `rvc.json` and presets (Hz).
pub const MIN_TARGET_F0_HZ: f32 = 60.0;
/// Accepted range for `target_f0` in `rvc.json` and presets (Hz).
pub const MAX_TARGET_F0_HZ: f32 = 600.0;
/// Plausible speaker f0 range considered by the tracker (Hz).
pub const SPEAKER_MIN_F0_HZ: f32 = 60.0;
/// Plausible speaker f0 range considered by the tracker (Hz).
pub const SPEAKER_MAX_F0_HZ: f32 = 600.0;
/// Smallest automatic shift (semitones; downward for a speaker above target).
pub const MIN_AUTO_SHIFT_ST: f32 = -12.0;
/// Largest automatic shift (semitones; ratio 4.0).
pub const MAX_AUTO_SHIFT_ST: f32 = 24.0;
/// Adaptation time constant of the speaker f0 estimate (seconds of voiced
/// audio analysed by the tracker, including overlapping streaming context).
pub const ADAPT_TAU_S: f32 = 4.0;
/// Maximum change of the applied automatic shift per second (semitones/s),
/// so corrections glide instead of jumping in the middle of a sentence.
pub const MAX_SHIFT_SLEW_ST_PER_S: f32 = 1.5;
/// Minimum voiced frames in a chunk needed to trust its median.
pub const MIN_VOICED_FRAMES: usize = 8;
/// Chunks whose median is more than this many octaves away from the current
/// estimate are treated as octave errors / another speaker candidate.
const OUTLIER_OCTAVES: f32 = 0.55;
/// Consecutive chunks that must agree before the first estimate is locked.
pub const FIRST_AGREEMENT_CHUNKS: u32 = 2;
/// Maximum difference between two chunk medians that still counts as
/// "agreeing" for the first lock or a re-latch (about ±2.7 semitones).
pub const AGREEMENT_OCTAVES: f32 = 0.16;
/// Minimum voiced speech inside the agreeing chunks before the first lock.
pub const FIRST_AGREEMENT_VOICED_S: f32 = 0.25;
/// Consistent voiced speech outside the window needed to re-latch (seconds).
pub const RELATCH_VOICED_S: f32 = 1.0;

/// Clamps a target f0 to the accepted range, falling back to the default.
pub fn sanitize_target_f0(target: Option<f32>) -> f32 {
    match target {
        Some(hz) if hz.is_finite() && (MIN_TARGET_F0_HZ..=MAX_TARGET_F0_HZ).contains(&hz) => hz,
        _ => DEFAULT_TARGET_F0_HZ,
    }
}

/// Slow, slew-limited automatic pitch matcher.
#[derive(Clone, Debug)]
pub struct AutoPitch {
    target_hz: f32,
    /// Speaker f0 estimate in log2(Hz), `None` until the first agreement.
    estimate_log2: Option<f32>,
    /// Currently applied automatic shift in semitones (slew-limited).
    applied_st: f32,
    /// Candidate for the first lock (before `estimate_log2` is set).
    pending_log2: Option<f32>,
    pending_chunks: u32,
    pending_voiced_s: f32,
    /// Candidate for a re-latch when medians stay outside the window.
    relatch_log2: Option<f32>,
    relatch_voiced_s: f32,
}

impl AutoPitch {
    pub fn new(target_hz: f32) -> Self {
        Self {
            target_hz: if target_hz.is_finite() && target_hz > 0.0 {
                target_hz.clamp(MIN_TARGET_F0_HZ, MAX_TARGET_F0_HZ)
            } else {
                DEFAULT_TARGET_F0_HZ
            },
            estimate_log2: None,
            applied_st: 0.0,
            pending_log2: None,
            pending_chunks: 0,
            pending_voiced_s: 0.0,
            relatch_log2: None,
            relatch_voiced_s: 0.0,
        }
    }

    pub fn target_hz(&self) -> f32 {
        self.target_hz
    }

    pub fn set_target_hz(&mut self, target_hz: f32) {
        if target_hz.is_finite() && target_hz > 0.0 {
            self.target_hz = target_hz.clamp(MIN_TARGET_F0_HZ, MAX_TARGET_F0_HZ);
        }
    }

    pub fn reset(&mut self) {
        self.estimate_log2 = None;
        self.applied_st = 0.0;
        self.pending_log2 = None;
        self.pending_chunks = 0;
        self.pending_voiced_s = 0.0;
        self.relatch_log2 = None;
        self.relatch_voiced_s = 0.0;
    }

    /// Current smoothed speaker f0 estimate (Hz), if locked.
    pub fn estimate_hz(&self) -> Option<f32> {
        self.estimate_log2.map(|value| 2.0_f32.powf(value))
    }

    /// Automatic shift currently applied (semitones).
    pub fn shift_semitones(&self) -> f32 {
        self.applied_st
    }

    /// Shift that would bring the current estimate to the target (semitones,
    /// clamped to [`MIN_AUTO_SHIFT_ST`]..=[`MAX_AUTO_SHIFT_ST`]).
    pub fn desired_shift(&self) -> f32 {
        match self.estimate_log2 {
            Some(est) => {
                (12.0 * (self.target_hz.log2() - est)).clamp(MIN_AUTO_SHIFT_ST, MAX_AUTO_SHIFT_ST)
            }
            None => 0.0,
        }
    }

    /// Feeds one converted window's f0 frames (Hz, `0.0` = unvoiced, at
    /// `frame_period_s` seconds per frame, usually 0.01 s for RVC's 100 fps).
    ///
    /// - Before the first lock the chunk medians must agree for
    ///   [`FIRST_AGREEMENT_CHUNKS`] chunks (≥ [`FIRST_AGREEMENT_VOICED_S`]);
    ///   meanwhile the applied shift stays at zero.
    /// - Once locked, the chunk median of voiced frames updates a slow
    ///   log-domain estimate (first lock taken directly, later ones blended
    ///   with [`ADAPT_TAU_S`] and bounded per update).
    /// - Chunks with fewer than [`MIN_VOICED_FRAMES`] voiced frames are ignored.
    /// - Medians more than [`OUTLIER_OCTAVES`] away from the estimate are
    ///   ignored while brief; consistent outside medians re-latch after
    ///   [`RELATCH_VOICED_S`] of voiced speech and the applied shift glides.
    pub fn update(&mut self, f0_frames: &[f32], frame_period_s: f32) {
        if f0_frames.is_empty() || !frame_period_s.is_finite() || frame_period_s <= 0.0 {
            return;
        }
        let window_s = f0_frames.len() as f32 * frame_period_s;
        let mut voiced: Vec<f32> = f0_frames
            .iter()
            .copied()
            .filter(|f| f.is_finite() && (SPEAKER_MIN_F0_HZ..=SPEAKER_MAX_F0_HZ).contains(f))
            .collect();
        if voiced.len() < MIN_VOICED_FRAMES {
            // Not enough voiced speech to judge the speaker; keep gliding
            // towards whatever shift is already desired.
            if self.estimate_log2.is_some() {
                self.slew(window_s);
            }
            return;
        }
        voiced.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = voiced[voiced.len() / 2];
        let sample_log2 = median.log2();
        let voiced_s = voiced.len() as f32 * frame_period_s;

        let Some(est) = self.estimate_log2 else {
            // First lock: wait for a short agreement, stay unshifted meanwhile.
            let agrees = self
                .pending_log2
                .is_some_and(|pending| (sample_log2 - pending).abs() <= AGREEMENT_OCTAVES);
            if agrees {
                self.pending_chunks = self.pending_chunks.saturating_add(1);
                self.pending_voiced_s += voiced_s;
            } else {
                self.pending_log2 = Some(sample_log2);
                self.pending_chunks = 1;
                self.pending_voiced_s = voiced_s;
            }
            if self.pending_chunks >= FIRST_AGREEMENT_CHUNKS
                && self.pending_voiced_s >= FIRST_AGREEMENT_VOICED_S
            {
                let locked = self.pending_log2.unwrap_or(sample_log2);
                self.estimate_log2 = Some(locked);
                self.pending_log2 = None;
                self.pending_chunks = 0;
                self.pending_voiced_s = 0.0;
                self.applied_st = self.desired_shift();
            }
            return;
        };

        if (sample_log2 - est).abs() <= OUTLIER_OCTAVES {
            // Inside the continuity window: slow adaptation.
            self.relatch_log2 = None;
            self.relatch_voiced_s = 0.0;
            let alpha = 1.0 - (-voiced_s / ADAPT_TAU_S).exp();
            // Bound a single update to ~0.6 semitone even if the chunk median
            // sits at the edge of the outlier window.
            let step = (alpha * (sample_log2 - est)).clamp(-0.05, 0.05);
            self.estimate_log2 = Some(est + step);
            self.slew(window_s);
        } else {
            // Outside the window: ignore brief outliers, re-latch when the
            // same new pitch persists for about a second of voiced speech.
            let consistent = self
                .relatch_log2
                .is_some_and(|candidate| (sample_log2 - candidate).abs() <= AGREEMENT_OCTAVES);
            if consistent {
                self.relatch_voiced_s += voiced_s;
            } else {
                self.relatch_log2 = Some(sample_log2);
                self.relatch_voiced_s = voiced_s;
            }
            if self.relatch_voiced_s >= RELATCH_VOICED_S {
                let new_est = self.relatch_log2.unwrap_or(sample_log2);
                self.estimate_log2 = Some(new_est);
                self.relatch_log2 = None;
                self.relatch_voiced_s = 0.0;
            }
            // Glide towards the (possibly new) desired shift; never jump.
            self.slew(window_s);
        }
    }

    /// Moves the applied shift towards the desired shift with a rate limit.
    fn slew(&mut self, elapsed_s: f32) {
        let desired = self.desired_shift();
        let max_step = MAX_SHIFT_SLEW_ST_PER_S * elapsed_s.max(0.0);
        let delta = (desired - self.applied_st).clamp(-max_step, max_step);
        self.applied_st += delta;
    }
}

impl Default for AutoPitch {
    fn default() -> Self {
        Self::new(DEFAULT_TARGET_F0_HZ)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(f0: f32, count: usize) -> Vec<f32> {
        vec![f0; count]
    }

    /// Feeds enough identical chunks to pass the first agreement.
    fn lock_on(auto: &mut AutoPitch, f0: f32, chunks: u32) {
        for _ in 0..chunks {
            auto.update(&frames(f0, 64), 0.01);
        }
    }

    #[test]
    fn low_speaker_is_shifted_towards_the_target_after_agreement() {
        let mut auto = AutoPitch::new(210.0);
        // First chunk: provisional, not locked, no shift yet.
        auto.update(&frames(110.0, 64), 0.01);
        assert!(auto.estimate_hz().is_none(), "one chunk must not lock");
        assert_eq!(auto.shift_semitones(), 0.0);
        // Second agreeing chunk locks the estimate and the initial shift.
        auto.update(&frames(110.0, 64), 0.01);
        let est = auto.estimate_hz().expect("two agreeing chunks lock");
        assert!((est - 110.0).abs() < 0.5, "estimate {est}");
        let expected = 12.0_f32 * (210.0_f32 / 110.0).log2();
        assert!(
            (auto.shift_semitones() - expected).abs() < 0.05,
            "shift {} vs {expected}",
            auto.shift_semitones()
        );
        assert!((auto.shift_semitones() - 11.23).abs() < 0.1);
    }

    #[test]
    fn first_estimate_one_octave_too_low_is_rejected_then_normal_speech_locks() {
        // Target 420 Hz, real speaker 210 Hz; one chunk an octave too low
        // (105 Hz) must not lock: the next normal chunk disagrees and
        // replaces the pending candidate.
        let mut auto = AutoPitch::new(420.0);
        auto.update(&frames(105.0, 64), 0.01);
        auto.update(&frames(210.0, 64), 0.01);
        assert!(
            auto.estimate_hz().is_none(),
            "disagreeing chunks must not lock"
        );
        assert_eq!(auto.shift_semitones(), 0.0);
        auto.update(&frames(210.0, 64), 0.01);
        let est = auto.estimate_hz().expect("two agreeing normal chunks lock");
        assert!((est - 210.0).abs() < 1.0, "estimate {est}");
        assert!((auto.shift_semitones() - 12.0).abs() < 0.2);
    }

    #[test]
    fn first_estimate_one_octave_too_high_is_rejected_then_normal_speech_locks() {
        let mut auto = AutoPitch::new(420.0);
        auto.update(&frames(420.0, 64), 0.01);
        auto.update(&frames(210.0, 64), 0.01);
        assert!(
            auto.estimate_hz().is_none(),
            "disagreeing chunks must not lock"
        );
        assert_eq!(auto.shift_semitones(), 0.0);
        auto.update(&frames(210.0, 64), 0.01);
        let est = auto.estimate_hz().unwrap();
        assert!((est - 210.0).abs() < 1.0, "estimate {est}");
        assert!((auto.shift_semitones() - 12.0).abs() < 0.2);
    }

    #[test]
    fn sustained_wrong_first_estimate_relatches_to_normal_speech_by_gliding() {
        // Even if the first two chunks agree on a wrong octave-down pitch
        // (105 Hz instead of 210 Hz), sustained normal speech must re-latch
        // instead of staying wrong for ever.
        let mut auto = AutoPitch::new(420.0);
        lock_on(&mut auto, 105.0, 2);
        assert!((auto.estimate_hz().unwrap() - 105.0).abs() < 1.0);
        let wrong_shift = auto.shift_semitones();
        assert!(
            wrong_shift > 20.0,
            "octave-low lock would over-shift: {wrong_shift}"
        );
        let mut prev_shift = wrong_shift;
        // 210 Hz normal speech: each chunk is 0.64 s of analysed window.
        for chunk in 0..20 {
            auto.update(&frames(210.0, 64), 0.01);
            let step = (auto.shift_semitones() - prev_shift).abs();
            assert!(
                step <= MAX_SHIFT_SLEW_ST_PER_S * 0.64 + 1e-3,
                "chunk {chunk}: shift jumped {step} st"
            );
            prev_shift = auto.shift_semitones();
        }
        let est = auto.estimate_hz().unwrap();
        assert!(
            (est - 210.0).abs() < 2.0,
            "estimate should re-latch to ~210, got {est}"
        );
        // The applied shift is lower than the wrong octave shift and glides
        // towards the new desired value instead of jumping there.
        assert!(auto.shift_semitones() < wrong_shift);
        assert!((auto.shift_semitones() - 12.0).abs() < 0.5);
    }

    #[test]
    fn sustained_octave_high_first_estimate_also_relatches() {
        let mut auto = AutoPitch::new(420.0);
        lock_on(&mut auto, 420.0, 2);
        assert!((auto.estimate_hz().unwrap() - 420.0).abs() < 2.0);
        let start = auto.shift_semitones();
        assert!(
            start.abs() < 0.5,
            "octave-high first lock applies ~0 st: {start}"
        );
        for _ in 0..20 {
            auto.update(&frames(210.0, 64), 0.01);
        }
        let est = auto.estimate_hz().unwrap();
        assert!((est - 210.0).abs() < 2.0, "estimate {est}");
        assert!(
            auto.shift_semitones() > start + 5.0,
            "shift should glide up"
        );
        // Still bounded by the slew rate, not an instant jump to +12 st.
        assert!(auto.shift_semitones() <= start + MAX_SHIFT_SLEW_ST_PER_S * 0.64 * 20.0 + 1e-3);
    }

    #[test]
    fn default_target_is_210_hz_and_invalid_targets_fall_back() {
        assert_eq!(DEFAULT_TARGET_F0_HZ, 210.0);
        assert_eq!(sanitize_target_f0(None), 210.0);
        assert_eq!(sanitize_target_f0(Some(f32::NAN)), 210.0);
        assert_eq!(sanitize_target_f0(Some(10.0)), 210.0);
        assert_eq!(sanitize_target_f0(Some(380.0)), 380.0);
        let mut auto = AutoPitch::default();
        assert_eq!(auto.target_hz(), 210.0);
        auto.set_target_hz(f32::INFINITY);
        assert_eq!(auto.target_hz(), 210.0);
        auto.set_target_hz(900.0);
        assert_eq!(auto.target_hz(), MAX_TARGET_F0_HZ);
    }

    #[test]
    fn unvoiced_and_silent_frames_are_ignored() {
        let mut auto = AutoPitch::new(210.0);
        auto.update(&vec![0.0; 64], 0.01);
        assert!(auto.estimate_hz().is_none());
        assert_eq!(auto.shift_semitones(), 0.0);
        // Sparse voiced frames (< 8) do not set an estimate either.
        let mut sparse = vec![0.0; 64];
        for slot in sparse.iter_mut().take(5) {
            *slot = 150.0;
        }
        auto.update(&sparse, 0.01);
        assert!(auto.estimate_hz().is_none());
        // Out-of-range values are ignored too.
        auto.update(&frames(20.0, 64), 0.01);
        assert!(auto.estimate_hz().is_none());
    }

    #[test]
    fn brief_outlier_is_ignored_after_lock() {
        let mut auto = AutoPitch::new(210.0);
        lock_on(&mut auto, 110.0, 2);
        // A short outlier (one chunk) far outside the window is ignored.
        auto.update(&frames(440.0, 64), 0.01);
        auto.update(&frames(110.0, 64), 0.01);
        let est = auto.estimate_hz().unwrap();
        assert!(
            (est - 110.0).abs() < 0.6,
            "brief outlier moved estimate to {est}"
        );
    }

    #[test]
    fn new_speaker_outside_window_is_followed_after_relatch() {
        let mut auto = AutoPitch::new(210.0);
        lock_on(&mut auto, 110.0, 2);
        let start = auto.shift_semitones();
        assert!(start > 10.0);
        // Another speaker at 190 Hz (~0.79 octave up: outside ±0.55 octave).
        for _ in 0..2 {
            auto.update(&frames(190.0, 64), 0.01);
        }
        let step = (auto.shift_semitones() - start).abs();
        assert!(
            step <= MAX_SHIFT_SLEW_ST_PER_S * 0.64 * 2.0 + 1e-3,
            "re-latch must glide, not jump: {step} st"
        );
        let est = auto.estimate_hz().unwrap();
        assert!((est - 190.0).abs() < 2.0, "new speaker not followed: {est}");
        // And from there it converges towards the new speaker's shift.
        let mut prev = auto.shift_semitones();
        for _ in 0..30 {
            auto.update(&frames(190.0, 64), 0.01);
            assert!((auto.shift_semitones() - prev).abs() <= MAX_SHIFT_SLEW_ST_PER_S * 0.64 + 1e-3);
            prev = auto.shift_semitones();
        }
        assert!(prev < auto.desired_shift() + 0.5);
    }

    #[test]
    fn reset_forgets_the_estimate_and_the_applied_shift() {
        let mut auto = AutoPitch::new(210.0);
        lock_on(&mut auto, 110.0, 2);
        assert!(auto.estimate_hz().is_some());
        auto.reset();
        assert_eq!(auto.estimate_hz(), None);
        assert_eq!(auto.shift_semitones(), 0.0);
        // After a reset a fresh agreement is required again.
        auto.update(&frames(150.0, 64), 0.01);
        assert_eq!(auto.estimate_hz(), None);
        auto.update(&frames(150.0, 64), 0.01);
        assert!((auto.estimate_hz().unwrap() - 150.0).abs() < 1.0);
    }

    #[test]
    fn estimate_and_shift_adapt_slowly_without_jumps() {
        let mut auto = AutoPitch::new(210.0);
        lock_on(&mut auto, 110.0, 2);
        let start_shift = auto.shift_semitones();
        let start_est = auto.estimate_hz().unwrap();
        // The speaker slowly drifts to 125 Hz over 10 chunks (6.4 s of windows).
        let mut prev_shift = start_shift;
        for _ in 0..10 {
            auto.update(&frames(125.0, 64), 0.01);
            let est = auto.estimate_hz().unwrap();
            assert!(est > start_est && est < 125.0, "est {est}");
            let step = (auto.shift_semitones() - prev_shift).abs();
            let limit = MAX_SHIFT_SLEW_ST_PER_S * 0.64 + 1e-4;
            assert!(step <= limit, "shift jumped {step} st in one chunk");
            prev_shift = auto.shift_semitones();
        }
        assert!(auto.estimate_hz().unwrap() > start_est + 1.0);
        assert!(auto.shift_semitones() < start_shift);
        let desired = auto.desired_shift();
        assert!(auto.shift_semitones() >= desired - 1e-4);
    }

    #[test]
    fn shift_is_clamped_to_the_supported_ratio_range() {
        let mut auto = AutoPitch::new(400.0);
        lock_on(&mut auto, 80.0, 2);
        assert_eq!(auto.shift_semitones(), MAX_AUTO_SHIFT_ST);
        let mut low = AutoPitch::new(100.0);
        lock_on(&mut low, 300.0, 2);
        assert_eq!(low.shift_semitones(), MIN_AUTO_SHIFT_ST);
    }

    #[test]
    fn already_matched_speaker_gets_almost_no_shift() {
        let mut auto = AutoPitch::new(210.0);
        lock_on(&mut auto, 205.0, 2);
        assert!(auto.shift_semitones().abs() < 0.5);
    }
}
