//! Adaptive safety cushion for the streaming neural stage.
//!
//! The cushion is extra converted audio kept in the output ring between the
//! worker and the audio callback. It absorbs inference-time jitter: the worker
//! starts a frame when a full block of input has arrived, and a slower frame
//! shifts the ring fill. Starting at 80 ms (the previous fixed cushion) and
//! staying stable, the controller lowers the cushion in 5 ms steps down to a
//! 30 ms floor (or a learned floor after underruns) when the measured
//! inference p95 + jitter leaves comfortable spare time in the block.
//!
//! On an underrun the target jumps to at least 80 ms (`max(80, current+20)`)
//! and a learned floor (`max(50, cushion+15)` ms, kept for 5 minutes, then
//! relaxed 5 ms per minute) prevents dropping back into the same spike.
//! Underrun holds start at 15 s and double up to 120 s; raises caused only by
//! the inference p95 keep the shorter 4 s hold (doubling up to 30 s).
//!
//! The type is pure and deterministic (time advances by `block_ms` per
//! observation), so it is unit-tested without threads or audio devices.

/// Fixed starting cushion before the stream has measurements (ms), same value
/// as the former fixed prefill cushion.
pub const CUSHION_START_MS: u32 = 80;
/// Lowest cushion the controller may settle on (ms).
pub const CUSHION_FLOOR_MS: u32 = 30;
/// Highest cushion the controller may raise to (ms). Fits the 4-frame ring
/// even with a 100 ms block (160 ms cushion + 100 ms frame < 400 ms).
pub const CUSHION_CEILING_MS: u32 = 160;
/// Amount the cushion is lowered per step (ms).
pub const CUSHION_STEP_DOWN_MS: u32 = 5;
/// Amount the cushion is raised per step on underrun or a clear rise (ms).
pub const CUSHION_STEP_UP_MS: u32 = 20;
/// Number of recent frames in the sliding inference window.
pub const CUSHION_WINDOW: usize = 16;
/// Safety margin added to `p95 + jitter` before comparing with the block
/// budget (ms). It is a margin for the measurement window, not an average:
/// the controller never looks at the mean.
pub const CUSHION_SAFETY_MS: f32 = 10.0;
/// Minimum stable time before the first lowering step (ms).
pub const CUSHION_INITIAL_HOLD_MS: u64 = 3_000;
/// First wait after an upward adjustment before lowering again (ms).
pub const CUSHION_UP_HOLD_MS: u64 = 4_000;
/// Cap of the exponential wait after repeated upward adjustments (ms).
pub const CUSHION_MAX_HOLD_MS: u64 = 30_000;
/// Minimum time between two lowering steps (ms).
pub const CUSHION_DOWN_INTERVAL_MS: u64 = 500;
/// Frames faster than this (ms) are treated as bypassed (silent windows skip
/// the network) and do not enter the inference window: mixing 0 ms bypassed
/// frames with real ones would make the median collapse and the jitter
/// meaningless.
pub const CUSHION_BYPASS_BELOW_MS: f32 = 1.0;
/// Margin above the cushion in force during an underrun for the learned floor.
pub const CUSHION_LEARNED_MARGIN_MS: u32 = 15;
/// Lowest learned floor after any underrun (ms).
pub const CUSHION_LEARNED_MIN_MS: u32 = 50;
/// How long an underrun-learned floor is kept before it starts relaxing (ms).
pub const CUSHION_LEARNED_HOLD_MS: u64 = 300_000;
/// Relaxation step interval after the learned floor expires (ms).
pub const CUSHION_RELAX_INTERVAL_MS: u64 = 60_000;
/// First hold after an underrun before lowering again (ms).
pub const CUSHION_UNDERRUN_HOLD_MS: u64 = 15_000;
/// Cap of the exponential wait after repeated underrun episodes (ms).
pub const CUSHION_UNDERRUN_MAX_HOLD_MS: u64 = 120_000;

/// Why the controller changed (or kept) the cushion on an observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CushionReason {
    /// No change (warming up, holding after a raise, or already at the floor
    /// with comfortable timing).
    Hold,
    /// Lowered one step because the window showed spare time.
    Lowered,
    /// Raised because output underruns were reported.
    RaisedUnderrun,
    /// Raised because the inference p95 + jitter no longer fits the block.
    RaisedInference,
}

/// Result of one [`CushionController::observe`] call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CushionUpdate {
    /// Cushion to target after this frame, in milliseconds.
    pub cushion_ms: u32,
    /// True when the cushion changed compared with the previous observation.
    pub changed: bool,
    pub reason: CushionReason,
}

/// Pure adaptive cushion controller. Feed it one observation per converted
/// frame (`inference_ms`, whether output underran since the previous frame,
/// and the block duration); it returns the cushion to target.
#[derive(Clone, Debug)]
pub struct CushionController {
    cushion_ms: u32,
    samples: [f32; CUSHION_WINDOW],
    len: usize,
    next: usize,
    now_ms: u64,
    /// Earliest time the cushion may lower again (max of active holds).
    hold_until_ms: u64,
    next_down_ms: u64,
    /// Last hold duration applied by a raise (reported for diagnostics/tests).
    backoff_ms: u64,
    /// Hold state of inference-p95 raises (4 s doubling to 30 s).
    inference_backoff_ms: u64,
    inference_hold_until_ms: u64,
    /// Hold state of underrun raises (15 s doubling to 120 s).
    underrun_backoff_ms: u64,
    underrun_hold_until_ms: u64,
    /// Learned floor after underruns (ms): kept for 5 minutes, then relaxed
    /// by one 5 ms step per minute down to [`CUSHION_FLOOR_MS`].
    learned_floor_ms: u32,
    learned_until_ms: u64,
    relax_next_ms: u64,
    last_reason: CushionReason,
}

impl Default for CushionController {
    fn default() -> Self {
        Self::new()
    }
}

impl CushionController {
    pub fn new() -> Self {
        Self {
            cushion_ms: CUSHION_START_MS,
            samples: [0.0; CUSHION_WINDOW],
            len: 0,
            next: 0,
            now_ms: 0,
            hold_until_ms: CUSHION_INITIAL_HOLD_MS,
            next_down_ms: 0,
            backoff_ms: 0,
            inference_backoff_ms: 0,
            inference_hold_until_ms: 0,
            underrun_backoff_ms: 0,
            underrun_hold_until_ms: 0,
            learned_floor_ms: CUSHION_FLOOR_MS,
            learned_until_ms: 0,
            relax_next_ms: 0,
            last_reason: CushionReason::Hold,
        }
    }

    /// Cushion starting at `start_ms` (clamped to `floor..=ceiling`), used to
    /// match the configured prefill cushion.
    pub fn with_start(start_ms: u32) -> Self {
        let mut c = Self::new();
        c.cushion_ms = start_ms.clamp(CUSHION_FLOOR_MS, CUSHION_CEILING_MS);
        c
    }

    pub fn cushion_ms(&self) -> u32 {
        self.cushion_ms
    }

    /// Current wait applied after the most recent upward adjustment (ms).
    pub fn backoff_ms(&self) -> u64 {
        self.backoff_ms
    }

    pub fn last_reason(&self) -> CushionReason {
        self.last_reason
    }

    /// Number of inference samples currently in the sliding window.
    pub fn window_len(&self) -> usize {
        self.len
    }

    /// Current learned floor after underruns (ms), never below
    /// [`CUSHION_FLOOR_MS`]. Lowers stop here until it relaxes.
    pub fn learned_floor_ms(&self) -> u32 {
        self.learned_floor_ms.max(CUSHION_FLOOR_MS)
    }

    /// Records one converted frame and returns the cushion to target.
    ///
    /// `underrun` is true when the audio callback reported missing output
    /// samples since the previous frame. `block_ms` is the frame/budget
    /// duration and also advances the controller clock.
    pub fn observe(&mut self, inference_ms: f32, underrun: bool, block_ms: f32) -> CushionUpdate {
        let step = block_ms.round().max(1.0) as u64;
        self.now_ms = self.now_ms.saturating_add(step);
        self.relax_learned_floor();
        let previous = self.cushion_ms;

        // Sliding inference window. Bypassed (silent) frames are ignored so
        // they do not distort the p50/p95 of real conversions.
        let value = if inference_ms.is_finite() {
            inference_ms.max(0.0)
        } else {
            0.0
        };
        if !underrun && value < CUSHION_BYPASS_BELOW_MS {
            self.last_reason = CushionReason::Hold;
            return CushionUpdate {
                cushion_ms: self.cushion_ms,
                changed: false,
                reason: CushionReason::Hold,
            };
        }
        self.samples[self.next] = value;
        self.next = (self.next + 1) % CUSHION_WINDOW;
        self.len = (self.len + 1).min(CUSHION_WINDOW);

        if underrun {
            // The cushion in force when the underrun happened defines the
            // learned floor; the target jumps to at least the 80 ms starting
            // cushion so the gap the dropout added is not thrown away.
            let in_force = previous;
            let learned = (in_force + CUSHION_LEARNED_MARGIN_MS)
                .clamp(CUSHION_LEARNED_MIN_MS, CUSHION_CEILING_MS);
            self.learned_floor_ms = self.learned_floor_ms.max(learned);
            self.learned_until_ms = self.now_ms + CUSHION_LEARNED_HOLD_MS;
            self.relax_next_ms = self.learned_until_ms + CUSHION_RELAX_INTERVAL_MS;

            let target = (in_force + CUSHION_STEP_UP_MS)
                .clamp(CUSHION_START_MS, CUSHION_CEILING_MS);
            self.cushion_ms = target;

            // Underrun episodes wait 15 s, doubling up to 120 s; consecutive
            // raises in the same episode keep that wait and restart it.
            if self.now_ms >= self.underrun_hold_until_ms {
                self.underrun_backoff_ms = if self.underrun_backoff_ms == 0 {
                    CUSHION_UNDERRUN_HOLD_MS
                } else {
                    (self.underrun_backoff_ms * 2).min(CUSHION_UNDERRUN_MAX_HOLD_MS)
                };
            }
            self.underrun_hold_until_ms = self.now_ms + self.underrun_backoff_ms;
            self.backoff_ms = self.underrun_backoff_ms;
            self.extend_hold(self.underrun_hold_until_ms);

            let reason = if self.cushion_ms != previous {
                CushionReason::RaisedUnderrun
            } else {
                CushionReason::Hold
            };
            self.last_reason = reason;
            return CushionUpdate {
                cushion_ms: self.cushion_ms,
                changed: self.cushion_ms != previous,
                reason,
            };
        }

        if self.len == CUSHION_WINDOW {
            let mut sorted = self.samples;
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let p50 = percentile(&sorted, 0.50);
            let p95 = percentile(&sorted, 0.95);
            let jitter = (p95 - p50).max(0.0);
            // Worst-case sustained inference plus its variability.
            let stress = p95 + jitter;
            let block = block_ms.max(1.0);
            let excess = stress + CUSHION_SAFETY_MS - block;
            if excess > 0.0 {
                // Not comfortable: raise to cover the excess above the floor.
                let needed_raw = (CUSHION_FLOOR_MS as f32 + excess)
                    .clamp(CUSHION_FLOOR_MS as f32, CUSHION_CEILING_MS as f32);
                let needed = round_up_to_step(needed_raw, CUSHION_STEP_DOWN_MS);
                if needed > self.cushion_ms {
                    self.cushion_ms = needed.min(CUSHION_CEILING_MS);
                    // Inference-only raises keep their shorter 4 s hold.
                    if self.now_ms >= self.inference_hold_until_ms {
                        self.inference_backoff_ms = if self.inference_backoff_ms == 0 {
                            CUSHION_UP_HOLD_MS
                        } else {
                            (self.inference_backoff_ms * 2).min(CUSHION_MAX_HOLD_MS)
                        };
                    }
                    self.inference_hold_until_ms = self.now_ms + self.inference_backoff_ms;
                    self.backoff_ms = self.inference_backoff_ms;
                    self.extend_hold(self.inference_hold_until_ms);
                    self.last_reason = CushionReason::RaisedInference;
                    return CushionUpdate {
                        cushion_ms: self.cushion_ms,
                        changed: true,
                        reason: CushionReason::RaisedInference,
                    };
                }
                // The current cushion already covers the measured excess:
                // hold, do not lower.
                self.last_reason = CushionReason::Hold;
                return CushionUpdate {
                    cushion_ms: self.cushion_ms,
                    changed: false,
                    reason: CushionReason::Hold,
                };
            }
        }

        // Comfortable and outside the hold window: lower one small step,
        // never below the learned floor.
        let lowest = self.learned_floor_ms();
        if self.len == CUSHION_WINDOW
            && self.cushion_ms > lowest
            && self.now_ms >= self.hold_until_ms
            && self.now_ms >= self.next_down_ms
        {
            self.cushion_ms = self
                .cushion_ms
                .saturating_sub(CUSHION_STEP_DOWN_MS)
                .max(lowest);
            self.next_down_ms = self.now_ms + CUSHION_DOWN_INTERVAL_MS;
            let changed = self.cushion_ms != previous;
            self.last_reason = if changed {
                CushionReason::Lowered
            } else {
                CushionReason::Hold
            };
            return CushionUpdate {
                cushion_ms: self.cushion_ms,
                changed,
                reason: self.last_reason,
            };
        }

        self.last_reason = CushionReason::Hold;
        CushionUpdate {
            cushion_ms: self.cushion_ms,
            changed: false,
            reason: CushionReason::Hold,
        }
    }

    fn extend_hold(&mut self, until_ms: u64) {
        if until_ms > self.hold_until_ms {
            self.hold_until_ms = until_ms;
        }
        if self.next_down_ms < self.hold_until_ms {
            self.next_down_ms = self.hold_until_ms;
        }
    }

    /// After the 5-minute hold expires, drop the learned floor one 5 ms step
    /// per minute down to the normal floor.
    fn relax_learned_floor(&mut self) {
        while self.learned_floor_ms > CUSHION_FLOOR_MS
            && self.relax_next_ms > 0
            && self.now_ms >= self.relax_next_ms
        {
            self.learned_floor_ms = self
                .learned_floor_ms
                .saturating_sub(CUSHION_STEP_DOWN_MS)
                .max(CUSHION_FLOOR_MS);
            self.relax_next_ms += CUSHION_RELAX_INTERVAL_MS;
        }
    }
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn round_up_to_step(ms: f32, step: u32) -> u32 {
    let step = step.max(1);
    ((ms / step as f32).ceil() as u32) * step
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK_100: f32 = 100.0;

    /// Runs `frames` observations at `inference_ms` and returns the last
    /// update. Underruns are only injected where requested.
    fn run(
        c: &mut CushionController,
        frames: usize,
        inference_ms: f32,
        block_ms: f32,
    ) -> CushionUpdate {
        let mut last = c.observe(inference_ms, false, block_ms);
        for _ in 1..frames {
            last = c.observe(inference_ms, false, block_ms);
        }
        last
    }

    #[test]
    fn starts_at_80ms_and_lowers_to_floor_when_stable() {
        let mut c = CushionController::new();
        assert_eq!(c.cushion_ms(), CUSHION_START_MS);
        assert_eq!(CUSHION_START_MS, 80);
        let mut previous = c.cushion_ms();
        let mut steps = Vec::new();
        for _ in 0..300 {
            let u = c.observe(50.0, false, BLOCK_100);
            assert!(u.cushion_ms >= CUSHION_FLOOR_MS);
            assert!(u.cushion_ms <= CUSHION_CEILING_MS);
            if u.changed {
                assert_eq!(u.reason, CushionReason::Lowered);
                assert_eq!(previous - u.cushion_ms, CUSHION_STEP_DOWN_MS);
                steps.push(u.cushion_ms);
            }
            previous = u.cushion_ms;
        }
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);
        assert_eq!(steps.last().copied(), Some(CUSHION_FLOOR_MS));
        // Never lowered below the floor and stayed there.
        let settled = run(&mut c, 100, 50.0, BLOCK_100);
        assert!(!settled.changed);
        assert_eq!(settled.cushion_ms, CUSHION_FLOOR_MS);
    }

    #[test]
    fn raises_on_underrun_and_waits_longer_before_lowering_again() {
        let mut c = CushionController::new();
        // Reach the floor first.
        run(&mut c, 200, 50.0, BLOCK_100);
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);

        // An underrun at 30 ms targets max(80, 30 + 20) = 80 ms, learns a
        // floor of max(50, 30 + 15) = 50 ms and holds 15 s.
        let up = c.observe(55.0, true, BLOCK_100);
        assert_eq!(up.reason, CushionReason::RaisedUnderrun);
        assert!(up.changed);
        assert_eq!(up.cushion_ms, 80);
        assert_eq!(c.learned_floor_ms(), 50);
        assert_eq!(c.backoff_ms(), CUSHION_UNDERRUN_HOLD_MS);
        assert_eq!(c.backoff_ms(), 15_000);

        // While comfortable, it waits the full 15 s before lowering: 150
        // frames of 100 ms, so the first 149 observations hold.
        let held = run(
            &mut c,
            CUSHION_UNDERRUN_HOLD_MS as usize / 100 - 1,
            50.0,
            BLOCK_100,
        );
        assert_eq!(held.cushion_ms, up.cushion_ms);
        // Then it lowers by one small step.
        let lowered = c.observe(50.0, false, BLOCK_100);
        assert_eq!(lowered.reason, CushionReason::Lowered);
        assert_eq!(lowered.cushion_ms, up.cushion_ms - CUSHION_STEP_DOWN_MS);

        // It stops at the learned floor (50 ms), never back to 30 ms.
        run(&mut c, 100, 50.0, BLOCK_100);
        assert_eq!(c.cushion_ms(), 50);
        let settled = run(&mut c, 50, 50.0, BLOCK_100);
        assert!(!settled.changed);
        assert_eq!(settled.cushion_ms, 50);

        // A second underrun (new episode, after the 15 s hold expired) at
        // cushion 50 targets 80 again and raises the learned floor to
        // 50 + 15 = 65 ms; the hold doubles to 30 s.
        let up2 = c.observe(55.0, true, BLOCK_100);
        assert_eq!(up2.reason, CushionReason::RaisedUnderrun);
        assert_eq!(up2.cushion_ms, 80);
        assert_eq!(c.learned_floor_ms(), 65);
        assert_eq!(c.backoff_ms(), 30_000);
        let before_hold = run(&mut c, 299, 50.0, BLOCK_100);
        assert_eq!(before_hold.cushion_ms, 80);

        // Lowering now stops at 65 ms (three 5 ms steps from 80).
        run(&mut c, 50, 50.0, BLOCK_100);
        assert_eq!(c.cushion_ms(), 65);
        let settled2 = run(&mut c, 50, 50.0, BLOCK_100);
        assert!(!settled2.changed);
    }

    #[test]
    fn learned_floor_keeps_five_minutes_then_relaxes_five_ms_per_minute() {
        let mut c = CushionController::new();
        run(&mut c, 200, 50.0, BLOCK_100);
        let up = c.observe(55.0, true, BLOCK_100);
        assert_eq!(up.cushion_ms, 80);
        assert_eq!(c.learned_floor_ms(), 50);
        // 5 minutes of stream time (3000 frames of 100 ms): the floor is
        // still 50 ms (the cushion settles at it after the 15 s hold).
        run(&mut c, 3_000, 50.0, BLOCK_100);
        assert_eq!(c.learned_floor_ms(), 50);
        assert_eq!(c.cushion_ms(), 50);
        // Next minute: relaxes to 45 ms, and the cushion follows.
        run(&mut c, 600, 50.0, BLOCK_100);
        assert_eq!(c.learned_floor_ms(), 45);
        assert_eq!(c.cushion_ms(), 45);
        // One 5 ms step per minute, down to the normal 30 ms floor.
        run(&mut c, 600, 50.0, BLOCK_100);
        assert_eq!(c.learned_floor_ms(), 40);
        assert_eq!(c.cushion_ms(), 40);
        run(&mut c, 600, 50.0, BLOCK_100);
        assert_eq!(c.learned_floor_ms(), 35);
        run(&mut c, 600, 50.0, BLOCK_100);
        assert_eq!(c.learned_floor_ms(), 30);
        run(&mut c, 600, 50.0, BLOCK_100);
        assert_eq!(c.learned_floor_ms(), 30);
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);
    }

    #[test]
    fn underrun_hold_backoff_doubles_to_120s_cap() {
        let mut c = CushionController::new();
        run(&mut c, 200, 50.0, BLOCK_100);
        let expected = [15_000u64, 30_000, 60_000, 120_000, 120_000];
        for (i, want) in expected.into_iter().enumerate() {
            let up = c.observe(55.0, true, BLOCK_100);
            assert_eq!(up.reason, CushionReason::RaisedUnderrun, "episode {i}");
            assert_eq!(c.backoff_ms(), want, "episode {i}");
            // Wait out the hold plus enough time to lower back to the learned
            // floor before the next episode.
            let frames = (want / 100) as usize + 200;
            run(&mut c, frames, 50.0, BLOCK_100);
        }
    }

    #[test]
    fn does_not_oscillate_with_stable_measurements() {
        let mut c = CushionController::new();
        run(&mut c, 200, 60.0, BLOCK_100);
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);
        let mut changes = 0;
        let mut last = c.cushion_ms();
        for i in 0..1_000 {
            // Small deterministic jitter around 60 ms (58..62 ms).
            let jitter = if i % 3 == 0 { 58.0 } else { 62.0 };
            let u = c.observe(jitter, false, BLOCK_100);
            if u.cushion_ms != last {
                changes += 1;
            }
            last = u.cushion_ms;
            assert_eq!(u.cushion_ms, CUSHION_FLOOR_MS);
        }
        assert_eq!(changes, 0, "cushion must stay at the floor when stable");
    }

    #[test]
    fn clear_inference_rise_raises_quickly_and_respects_ceiling() {
        let mut c = CushionController::new();
        run(&mut c, 200, 50.0, BLOCK_100);
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);

        // Inference p95 rises to ~98 ms with jitter: 98 + ~5 + 10 > 100.
        let mut raised_at = None;
        for i in 0..CUSHION_WINDOW {
            let inference = if i % 2 == 0 { 95.0 } else { 100.0 };
            let u = c.observe(inference, false, BLOCK_100);
            if u.changed {
                assert_eq!(u.reason, CushionReason::RaisedInference);
                raised_at = Some(i);
                assert!(u.cushion_ms > CUSHION_FLOOR_MS);
                break;
            }
        }
        assert!(
            raised_at.is_some(),
            "a clear inference rise must raise the cushion"
        );
        // Raises caused only by the inference p95 keep the shorter 4 s hold.
        assert_eq!(c.backoff_ms(), CUSHION_UP_HOLD_MS);
        assert_eq!(c.backoff_ms(), 4_000);
        let held = run(&mut c, 39, 50.0, BLOCK_100);
        assert_eq!(held.cushion_ms, c.cushion_ms());
        let lowered = c.observe(50.0, false, BLOCK_100);
        assert_eq!(lowered.reason, CushionReason::Lowered);

        // Sustained terrible inference keeps raising but never above ceiling.
        run(&mut c, 200, 500.0, BLOCK_100);
        assert_eq!(c.cushion_ms(), CUSHION_CEILING_MS);

        // It never goes above the ceiling even on repeated underruns.
        let mut last = c.cushion_ms();
        for _ in 0..20 {
            last = c.observe(50.0, true, BLOCK_100).cushion_ms;
            assert!(last <= CUSHION_CEILING_MS);
        }
        assert_eq!(last, CUSHION_CEILING_MS);
    }

    #[test]
    fn uses_p95_and_jitter_not_the_average() {
        // 14 fast frames (40 ms) and 2 slow frames (130 ms): average ~51 ms
        // would look comfortable for a 100 ms block, but p95 (130 ms) plus
        // jitter (p95 - p50 = 90 ms) clearly exceeds it.
        let mut c = CushionController::new();
        for i in 0..CUSHION_WINDOW {
            let inference = if i < 2 { 130.0 } else { 40.0 };
            let u = c.observe(inference, false, BLOCK_100);
            if i == CUSHION_WINDOW - 1 {
                assert_eq!(u.reason, CushionReason::RaisedInference);
                assert!(u.cushion_ms > CUSHION_START_MS);
            }
        }
        assert!(c.cushion_ms() > CUSHION_FLOOR_MS);
    }

    #[test]
    fn bypassed_silent_frames_do_not_distort_the_window() {
        // Alternating real 70 ms conversions and ~0 ms silent bypasses: the
        // median must stay near 70 ms (no fake jitter) and the cushion must
        // keep lowering to the floor instead of jumping up.
        let mut c = CushionController::new();
        for i in 0..300 {
            let inference = if i % 3 == 0 { 0.02 } else { 70.0 };
            let u = c.observe(inference, false, BLOCK_100);
            assert_ne!(u.reason, CushionReason::RaisedInference, "frame {i}");
            assert!(u.cushion_ms <= CUSHION_START_MS);
        }
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);
    }

    #[test]
    fn long_frame_blocks_also_settle_and_raise_on_underrun() {
        // 300 ms block: 70 ms p95 is clearly comfortable, lowers to floor.
        let mut c = CushionController::new();
        run(&mut c, 200, 70.0, 300.0);
        assert_eq!(c.cushion_ms(), CUSHION_FLOOR_MS);
        let up = c.observe(70.0, true, 300.0);
        assert_eq!(up.reason, CushionReason::RaisedUnderrun);
        assert_eq!(up.cushion_ms, CUSHION_START_MS);
        assert_eq!(c.learned_floor_ms(), CUSHION_LEARNED_MIN_MS);
        assert_eq!(c.backoff_ms(), CUSHION_UNDERRUN_HOLD_MS);
    }
}
