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
/// Smallest automatic shift (semitones; ratio 0.5).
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
/// estimate are treated as octave errors / another speaker and ignored.
const OUTLIER_OCTAVES: f32 = 0.55;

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
    /// Speaker f0 estimate in log2(Hz), `None` until the first voiced chunk.
    estimate_log2: Option<f32>,
    /// Currently applied automatic shift in semitones (slew-limited).
    applied_st: f32,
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
    }

    /// Current smoothed speaker f0 estimate (Hz), if any voiced chunk was seen.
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
    /// - The chunk median of the voiced frames updates a slow log-domain
    ///   speaker estimate (first estimate taken directly, later ones blended
    ///   with [`ADAPT_TAU_S`] and bounded per update).
    /// - Chunks with fewer than [`MIN_VOICED_FRAMES`] voiced frames are ignored.
    /// - Chunk medians more than [`OUTLIER_OCTAVES`] away from the estimate
    ///   are ignored (octave errors, coughs, another speaker).
    /// - The applied shift glides towards the desired shift at no more than
    ///   [`MAX_SHIFT_SLEW_ST_PER_S`]; only the very first estimate jumps to its
    ///   value so a stream starts at the right pitch.
    pub fn update(&mut self, f0_frames: &[f32], frame_period_s: f32) {
        if f0_frames.is_empty() || !frame_period_s.is_finite() || frame_period_s <= 0.0 {
            return;
        }
        let mut voiced: Vec<f32> = f0_frames
            .iter()
            .copied()
            .filter(|f| f.is_finite() && (SPEAKER_MIN_F0_HZ..=SPEAKER_MAX_F0_HZ).contains(f))
            .collect();
        if voiced.len() < MIN_VOICED_FRAMES {
            // Not enough voiced speech to judge the speaker; keep gliding
            // towards whatever shift is already desired.
            self.slew(frame_period_s * f0_frames.len() as f32);
            return;
        }
        voiced.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = voiced[voiced.len() / 2];
        let sample_log2 = median.log2();
        let first = self.estimate_log2.is_none();
        match self.estimate_log2 {
            None => {
                self.estimate_log2 = Some(sample_log2);
            }
            Some(est) => {
                if (sample_log2 - est).abs() <= OUTLIER_OCTAVES {
                    let voiced_s = voiced.len() as f32 * frame_period_s;
                    let alpha = 1.0 - (-voiced_s / ADAPT_TAU_S).exp();
                    // Bound a single update to ~0.6 semitone even if the chunk
                    // median sits at the edge of the outlier window.
                    let step = (alpha * (sample_log2 - est)).clamp(-0.05, 0.05);
                    self.estimate_log2 = Some(est + step);
                }
            }
        }
        let window_s = f0_frames.len() as f32 * frame_period_s;
        if first {
            // The stream has just started: apply the initial matching shift
            // right away (the next chunk uses it).
            self.applied_st = self.desired_shift();
        } else {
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

    #[test]
    fn low_speaker_is_shifted_towards_the_target() {
        let mut auto = AutoPitch::new(210.0);
        auto.update(&frames(110.0, 64), 0.01);
        let est = auto.estimate_hz().unwrap();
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
    fn octave_errors_do_not_move_the_estimate() {
        let mut auto = AutoPitch::new(210.0);
        auto.update(&frames(110.0, 64), 0.01);
        let before = auto.estimate_hz().unwrap();
        let shift = auto.shift_semitones();
        // A sudden 440 Hz chunk (two octaves up) is rejected as an outlier.
        for _ in 0..20 {
            auto.update(&frames(440.0, 64), 0.01);
        }
        assert_eq!(auto.estimate_hz().unwrap(), before);
        assert_eq!(auto.shift_semitones(), shift);
    }

    #[test]
    fn estimate_and_shift_adapt_slowly_without_jumps() {
        let mut auto = AutoPitch::new(210.0);
        auto.update(&frames(110.0, 64), 0.01);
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
        // After 10 chunks (~6.4 s of overlapping windows) it moved part of the
        // way towards the new pitch but not instantly.
        assert!(auto.estimate_hz().unwrap() > start_est + 1.0);
        // A higher-pitched speaker needs less upward shift.
        assert!(auto.shift_semitones() < start_shift);
        let desired = auto.desired_shift();
        assert!(auto.shift_semitones() >= desired - 1e-4);
    }

    #[test]
    fn shift_is_clamped_to_the_supported_ratio_range() {
        let mut auto = AutoPitch::new(400.0);
        auto.update(&frames(80.0, 64), 0.01);
        assert_eq!(auto.shift_semitones(), MAX_AUTO_SHIFT_ST);
        let mut low = AutoPitch::new(100.0);
        low.update(&frames(300.0, 64), 0.01);
        assert_eq!(low.shift_semitones(), MIN_AUTO_SHIFT_ST);
    }

    #[test]
    fn already_matched_speaker_gets_almost_no_shift() {
        let mut auto = AutoPitch::new(210.0);
        auto.update(&frames(205.0, 64), 0.01);
        assert!(auto.shift_semitones().abs() < 0.5);
    }
}
