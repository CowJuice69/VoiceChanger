//! Keeps the monitor latency bounded.
//!
//! Capture and playback run on different clocks, and playback can stall for a
//! moment. Both leave extra audio in the ring buffer that would stay there as
//! permanent delay. [`TrimmedReader`] watches how much of the ring was never
//! needed and skips the excess with a short crossfade.

use ringbuf::traits::Consumer;

/// How long the ring must hold unneeded audio before it is trimmed. Longer
/// than the bursts of uneven capture drivers, whose low points reset it.
const WINDOW_MS: usize = 4_000;
/// Unneeded audio tolerated before trimming.
const MAX_SPARE_MS: usize = 60;
/// Unneeded audio left after a trim, as headroom against jitter.
const KEEP_SPARE_MS: usize = 30;
/// Crossfade between the audio before and after the skipped part.
const FADE_MS: usize = 5;

/// Result of one [`TrimmedReader::read`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReadOutcome {
    /// Samples written to the output block.
    pub got: usize,
    /// Samples skipped to reduce latency (0 almost always).
    pub skipped: usize,
    /// Samples the ring held before this call.
    pub available: usize,
}

/// Reads playback blocks from the ring. Real-time safe: the only buffer is
/// allocated in [`TrimmedReader::new`].
pub(crate) struct TrimmedReader {
    window: usize,
    max_spare: usize,
    keep_spare: usize,
    fade: Vec<f32>,
    /// Samples played in the current window.
    played: usize,
    /// Smallest ring fill left after a block in the current window.
    lowest: usize,
}

impl TrimmedReader {
    pub fn new(sample_rate: u32) -> Self {
        let samples = |ms: usize| (sample_rate as usize * ms / 1000).max(1);
        Self {
            window: samples(WINDOW_MS),
            max_spare: samples(MAX_SPARE_MS),
            keep_spare: samples(KEEP_SPARE_MS),
            fade: vec![0.0; samples(FADE_MS)],
            played: 0,
            lowest: usize::MAX,
        }
    }

    /// Fills `out` from the ring, trimming when a whole window had more than
    /// `max_spare` samples to spare.
    pub fn read(&mut self, ring: &mut impl Consumer<Item = f32>, out: &mut [f32]) -> ReadOutcome {
        let available = ring.occupied_len();
        let mut skipped = 0;
        let mut fade = 0;
        if self.played >= self.window {
            if self.lowest > self.max_spare && available >= self.lowest + out.len() {
                // The skipped part starts with the samples that fade out.
                skipped = self.lowest - self.keep_spare;
                fade = self.fade.len().min(out.len()).min(skipped);
                ring.pop_slice(&mut self.fade[..fade]);
                ring.skip(skipped - fade);
            }
            self.played = 0;
            self.lowest = usize::MAX;
        }
        let got = ring.pop_slice(out);
        for (i, (sample, old)) in out.iter_mut().zip(&self.fade[..fade]).enumerate() {
            let mix = (i + 1) as f32 / (fade + 1) as f32;
            *sample = old + (*sample - old) * mix;
        }
        self.played += out.len();
        self.lowest = self.lowest.min(ring.occupied_len());
        ReadOutcome {
            got,
            skipped,
            available,
        }
    }
}

#[cfg(test)]
mod tests {
    use ringbuf::HeapRb;
    use ringbuf::traits::{Observer, Producer, Split};

    use super::*;

    const RATE: u32 = 48_000;
    const BLOCK: usize = 480;

    /// Plays `blocks` blocks while capture delivers `extra` additional samples
    /// per block, starting with `initial` queued samples of a 200 Hz sine.
    /// Returns the output and the final ring fill.
    fn simulate(initial: usize, extra: usize, blocks: usize) -> (Vec<f32>, usize) {
        let (mut producer, mut consumer) = HeapRb::<f32>::new(RATE as usize / 2).split();
        let mut reader = TrimmedReader::new(RATE);
        let mut phase = 0usize;
        let mut push = |count: usize| {
            for _ in 0..count {
                let t = phase as f32 / RATE as f32;
                let sample = (std::f32::consts::TAU * 200.0 * t).sin() * 0.5;
                producer
                    .try_push(sample)
                    .expect("the ring must not overflow");
                phase += 1;
                if phase == RATE as usize {
                    phase = 0;
                }
            }
        };
        push(initial);
        let mut played = Vec::new();
        let mut block = [0.0f32; BLOCK];
        for _ in 0..blocks {
            push(BLOCK + extra);
            assert_eq!(reader.read(&mut consumer, &mut block).got, BLOCK);
            played.extend_from_slice(&block);
        }
        (played, consumer.occupied_len())
    }

    fn largest_step(samples: &[f32]) -> f32 {
        samples
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn steady_ring_is_played_untouched() {
        // 50 ms of spare audio is within the tolerance: bit-identical output.
        let initial = RATE as usize / 20;
        let (played, left) = simulate(initial, 0, 2_000);
        assert_eq!(left, initial);
        for (i, sample) in played.iter().enumerate() {
            let t = (i % RATE as usize) as f32 / RATE as f32;
            assert_eq!(*sample, (std::f32::consts::TAU * 200.0 * t).sin() * 0.5);
        }
    }

    #[test]
    fn faster_capture_clock_does_not_accumulate_latency() {
        // 1 extra sample per 10 ms block (~0.2 % drift) for 5 minutes would
        // add 30,000 samples and overflow the 500 ms ring.
        let (played, left) = simulate(0, 1, 30_000);
        let limit = RATE as usize * (MAX_SPARE_MS + 20) / 1000;
        assert!(left <= limit, "{left} samples left in the ring");
        // The crossfade leaves no click: steps stay near those of the sine
        // itself (0.013), far from a hard cut (up to 1.0).
        let step = largest_step(&played);
        assert!(step < 0.03, "largest step {step}");
    }

    #[test]
    fn backlog_after_a_stall_is_removed_once() {
        let backlog = RATE as usize * 400 / 1000;
        let (played, left) = simulate(backlog, 0, 1_000);
        assert_eq!(left, RATE as usize * KEEP_SPARE_MS / 1000);
        assert!(largest_step(&played) < 0.03);
    }

    #[test]
    fn uneven_capture_bursts_are_not_trimmed() {
        // 100 ms bursts: the ring is briefly full but runs low before each one.
        let (mut producer, mut consumer) = HeapRb::<f32>::new(RATE as usize / 2).split();
        let mut reader = TrimmedReader::new(RATE);
        let mut block = [0.0f32; BLOCK];
        for i in 0..5_000 {
            if i % 10 == 0 {
                assert_eq!(producer.push_slice(&[0.1; BLOCK * 10]), BLOCK * 10);
            }
            let outcome = reader.read(&mut consumer, &mut block);
            assert_eq!((outcome.got, outcome.skipped), (BLOCK, 0));
        }
    }

    #[test]
    fn empty_ring_reports_an_underrun() {
        let (_producer, mut consumer) = HeapRb::<f32>::new(64).split();
        let mut reader = TrimmedReader::new(RATE);
        let mut block = [0.0f32; 16];
        assert_eq!(
            reader.read(&mut consumer, &mut block),
            ReadOutcome::default()
        );
    }
}
