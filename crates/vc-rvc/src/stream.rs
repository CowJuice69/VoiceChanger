//! Real-time RVC streaming stage.
//!
//! The RVC pipeline is heavier than the fixed-frame demo models: each chunk
//! needs ContentVec + RMVPE + the generator, and the frame plan requires a
//! fixed chunk length. [`spawn_rvc_stream`] loads the voice pack and shared
//! models, then runs the pipeline inside a dedicated worker thread of
//! [`NeuralStream`], reusing its ring buffers, statistics and automatic
//! fallback to the DSP.
//!
//! ## Streaming mode: left context + SOLA + overlap-add
//!
//! Each worker frame has `C` new input samples. [`StreamProcessor`] keeps:
//!
//! - `H` samples of **left context** (up to 300 ms of previous audio) in a
//!   rolling tail buffer, so the RVC encoder sees the preceding phonemes and
//!   the output is stable across block boundaries regardless of the chunk
//!   size. The context is audio already received, so it adds no latency;
//! - `L` samples of **lookahead** (20–40 ms) from the previous frame for the
//!   overlap region between adjacent chunks;
//! - `S` samples of **SOLA search** (up to 10 ms): before blending, the
//!   processor searches the small delay `d` that best aligns the previous
//!   chunk's tail with the new chunk's audio for the same timeline (normalized
//!   cross-correlation), so the overlap is blended in phase instead of
//!   comb-filtering. SOLA delays the new chunk by `d` (at most 10 ms) and is
//!   only enabled when there is left context to read the delayed samples from.
//!
//! It feeds the RVC pipeline a window of `H + L + C` samples, aligned as
//! `[kC - L - H, kC + C)`. The window is always a multiple of 20 ms (the RVC
//! frame period, 2 × 10 ms), so the frame plan covers it exactly and the
//! pipeline never pads the end with zeros (which would otherwise land in the
//! saved fade-out tail). The pipeline output maps to the same timeline; the
//! first `H` samples (left-context output) are discarded, leaving `y` for
//! `[kC - L, kC + C)`.
//!
//! With SOLA delay `d`, the new chunk's audio for output offset `i` is
//! `converted[H + i - d]` (for `i < d` it comes from the left-context part of
//! the converted window). The frame emitted on call `k` covers
//! `[kC - L, kC + C - L)`:
//!
//! ```text
//! frame[0..L] = blend(prev_tail, converted[H - d .. H - d + L])   (overlap)
//! frame[L..C] = converted[H + L - d .. H + C - d]                 (full-weight body)
//! next prev_tail = converted[H + C - d .. H + C + L - d]          (fade-out tail)
//! ```
//!
//! The blend uses the measured correlation `rho` between the two overlap
//! signals so that the crossfade preserves amplitude in both extremes:
//! `w_in(g) = g` and `w_out(g) = sqrt(1 - g²(1 - rho²)) - rho·g` (equal-gain
//! for `rho = 1`, equal-power for `rho = 0`). The fixed latency is only `L`
//! (plus up to `S` for the SOLA shift); the left context costs compute but
//! adds no latency.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use vc_neural::{NeuralError, NeuralStats, NeuralStream};
use vc_ort::Backend;

use crate::faiss::{DEFAULT_INDEX_RATE, DEFAULT_PROTECT};
use crate::pitch::{AutoPitch, sanitize_target_f0};
use crate::{RvcError, RvcManifest, RvcPipeline};

/// Default chunk duration for the real-time RVC stage (milliseconds).
/// 300 ms is the quality-oriented default: the pipeline sees 300 ms of extra
/// left context and the chunk has plenty of room for DirectML inference.
/// 100 ms remains available as the "Minimum latency" option and also gets
/// left context + SOLA.
pub const DEFAULT_CHUNK_MS: u32 = 300;
/// Smallest accepted chunk duration (ms), used by the "Minimum latency" mode.
pub const MIN_CHUNK_MS: u32 = 100;
/// Largest accepted chunk duration (ms).
pub const MAX_CHUNK_MS: u32 = 2000;
/// Maximum lookahead/overlap used for the crossfade and SOLA between chunks (ms).
pub const MAX_LOOKAHEAD_MS: u32 = 40;
/// Minimum lookahead (ms): short chunks keep at least 20 ms.
pub const MIN_LOOKAHEAD_MS: u32 = 20;
/// Left context fed to the RVC pipeline before each chunk (ms; the effective
/// value is trimmed by up to 10 ms to keep the window a multiple of 20 ms).
pub const CONTEXT_MS: u32 = 300;
/// Maximum SOLA shift searched before blending adjacent chunks (ms).
pub const SOLA_SEARCH_MS: u32 = 10;
/// RVC frames last 20 ms (100 fps over ContentVec's 50 fps); streaming windows
/// are kept a multiple of this so the generator output needs no zero padding.
const WINDOW_UNIT_MS: u32 = 20;
/// Safety cushion of silence emitted before the first real chunk so that
/// inference-time jitter between chunks does not starve the audio callback (ms).
pub const PREFILL_CUSHION_MS: u32 = 80;
/// RMS level below which a streaming window is treated as silence (about
/// -55 dBFS). Silent windows bypass the generator: they keep pauses truly
/// silent (no network hiss) and save inference.
pub const SILENCE_RMS: f32 = 0.0018;

/// True when the RMS of a streaming window is below [`SILENCE_RMS`].
pub fn is_silent_window(window: &[f32]) -> bool {
    if window.is_empty() {
        return true;
    }
    let sum_sq: f64 = window.iter().map(|&x| (x as f64) * (x as f64)).sum();
    (sum_sq / window.len() as f64).sqrt() < SILENCE_RMS as f64
}

fn round_to_10(ms: u32) -> u32 {
    ((ms + 5) / 10) * 10
}

/// Streaming geometry computed from the chunk duration and sample rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamPlan {
    /// New input samples per worker frame (`C`).
    pub chunk_samples: usize,
    /// Lookahead/overlap between adjacent chunks (`L`), 20–40 ms.
    pub lookahead_samples: usize,
    /// Extra left context before the carry (`H`), up to 300 ms.
    pub context_samples: usize,
    /// Maximum SOLA shift (`S`), 10 ms when there is left context.
    pub sola_samples: usize,
}

impl StreamPlan {
    /// Total number of samples fed to the RVC pipeline per frame (`H + L + C`).
    pub fn window_samples(&self) -> usize {
        self.context_samples + self.lookahead_samples + self.chunk_samples
    }

    /// Lookahead latency in milliseconds at `engine_rate` (excludes the
    /// variable SOLA shift, which is at most [`SOLA_SEARCH_MS`]).
    pub fn lookahead_ms(&self, engine_rate: u32) -> f32 {
        self.lookahead_samples as f32 * 1000.0 / engine_rate.max(1) as f32
    }
}

/// Computes the streaming geometry for a chunk duration (ms) and sample rate.
///
/// - `C` = chunk duration (rounded to 10 ms, clamped to 100..=2000 ms).
/// - `L` = `chunk/8` clamped to 20–40 ms and rounded to 10 ms, so short chunks
///   keep 20 ms (not 12.5 ms) and long chunks cap at 40 ms.
/// - `H` = [`CONTEXT_MS`] (300 ms) for every chunk size (the 100 ms block
///   included), trimmed by 0 or 10 ms so that `H + L + C` is a multiple of
///   20 ms. Context is audio already received: it costs compute, not latency.
/// - `S` = 10 ms when there is left context (`d <= H`) and `L` is long
///   enough (always true for the supported sizes), otherwise 0.
pub fn stream_plan(chunk_ms: u32, engine_rate: u32) -> StreamPlan {
    let rate = engine_rate.max(1) as u64;
    let to_samples = |ms: u32| ((rate * ms as u64) / 1000) as usize;

    let chunk_ms = round_to_10(chunk_ms.clamp(MIN_CHUNK_MS, MAX_CHUNK_MS));
    let lookahead_ms = round_to_10((chunk_ms / 8).clamp(MIN_LOOKAHEAD_MS, MAX_LOOKAHEAD_MS));
    let mut context_ms = CONTEXT_MS;
    let remainder = (chunk_ms + lookahead_ms + context_ms) % WINDOW_UNIT_MS;
    if remainder > 0 && context_ms >= remainder {
        context_ms -= remainder;
    }

    let chunk_samples = to_samples(chunk_ms).max(1);
    let lookahead_samples = to_samples(lookahead_ms).min(chunk_samples / 4);
    let context_samples = to_samples(context_ms);
    // SOLA delays the new chunk by up to `S` samples, reading the delayed
    // samples from the left-context part of the converted window: that needs
    // real left context and an overlap at least twice the search range.
    let sola_samples = if context_samples > 0 {
        to_samples(SOLA_SEARCH_MS)
            .min(context_samples)
            .min(lookahead_samples / 2)
    } else {
        0
    };

    StreamPlan {
        chunk_samples,
        lookahead_samples,
        context_samples,
        sola_samples,
    }
}

/// Searches the delay `d` in `0..=max_shift` that best aligns the previous
/// chunk's tail `prev[0..L]` with the new chunk's audio for the same timeline,
/// `converted[h - d .. h - d + L]`. Returns `(d, rho)`, where `rho` is the
/// normalized correlation at the chosen delay (`0` when either side is silent).
///
/// Ties prefer the smallest delay (`>` with a small epsilon), which minimizes
/// the timing slip for periodic voiced sounds.
pub fn best_alignment(prev: &[f32], converted: &[f32], h: usize, max_shift: usize) -> (usize, f32) {
    let l = prev.len();
    if l == 0 {
        return (0, 0.0);
    }
    let max_shift = max_shift.min(h).min(l.saturating_sub(1));
    let prev_energy: f32 = prev.iter().map(|v| v * v).sum();
    if prev_energy <= 1e-9 * l as f32 {
        return (0, 0.0);
    }
    let mut best_d = 0usize;
    let mut best = f32::NEG_INFINITY;
    for d in 0..=max_shift {
        let start = h - d;
        if start + l > converted.len() {
            continue;
        }
        let candidate = &converted[start..start + l];
        let mut dot = 0.0_f32;
        let mut energy = 0.0_f32;
        for (a, b) in prev.iter().zip(candidate) {
            dot += a * b;
            energy += b * b;
        }
        let corr = if energy > 1e-12 {
            (dot / (prev_energy * energy).sqrt()).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        if corr > best + 1e-6 {
            best = corr;
            best_d = d;
        }
    }
    (best_d, best.max(0.0))
}

/// Stateful streaming processor: feeds extended windows to the RVC converter
/// and assembles the output with left-context discard, SOLA alignment and a
/// correlation-aware equal-gain/equal-power crossfade.
pub struct StreamProcessor {
    plan: StreamPlan,
    /// Equal-power fade-in curve `g(i)`; also the input weight `w_in` of the
    /// correlation-aware blend.
    fade_in: Vec<f32>,
    /// Last `H + L` input samples before the current frame.
    input_tail: Vec<f32>,
    /// Last `L` output samples of the previous chunk (fade-out tail).
    prev_tail: Vec<f32>,
    extended: Vec<f32>,
    converted: Vec<f32>,
    last_shift: usize,
    last_correlation: f32,
}

impl StreamProcessor {
    pub fn new(plan: StreamPlan) -> Self {
        let l = plan.lookahead_samples;
        let fade_in: Vec<f32> = (0..l)
            .map(|i| {
                let x = (i as f32 + 0.5) / l.max(1) as f32;
                (std::f32::consts::FRAC_PI_2 * x).sin()
            })
            .collect();
        let window = plan.window_samples();
        Self {
            plan,
            fade_in,
            input_tail: vec![0.0; plan.context_samples + plan.lookahead_samples],
            prev_tail: vec![0.0; l],
            extended: vec![0.0; window],
            converted: vec![0.0; window],
            last_shift: 0,
            last_correlation: 0.0,
        }
    }

    pub fn plan(&self) -> StreamPlan {
        self.plan
    }

    /// SOLA shift (samples) chosen for the most recent frame.
    pub fn last_shift_samples(&self) -> usize {
        self.last_shift
    }

    /// Correlation between the blended chunks on the most recent frame.
    pub fn last_correlation(&self) -> f32 {
        self.last_correlation
    }

    /// Processes one frame of exactly `plan.chunk_samples` samples in place.
    ///
    /// `convert` receives the extended window (`H + L + C` samples for the
    /// timeline `[kC - L - H, kC + C)`) and must return the converted audio for
    /// the same timeline; a shorter result is zero-padded, a longer one is
    /// trimmed to the window length.
    pub fn process<F>(&mut self, frame: &mut [f32], mut convert: F) -> Result<(), RvcError>
    where
        F: FnMut(&[f32]) -> Result<Vec<f32>, RvcError>,
    {
        let StreamPlan {
            chunk_samples: c,
            lookahead_samples: l,
            context_samples: h,
            sola_samples,
        } = self.plan;
        // The worker always sends one fixed-size frame; a wrong size would
        // otherwise corrupt the ring/tail math silently.
        assert_eq!(
            frame.len(),
            c,
            "StreamProcessor: frame size must equal plan.chunk_samples"
        );
        let window = h + l + c;
        debug_assert_eq!(self.extended.len(), window);
        debug_assert_eq!(self.input_tail.len(), h + l);
        debug_assert_eq!(self.prev_tail.len(), l);

        // Extended window = left context + lookahead carry + current frame.
        self.extended[..h + l].copy_from_slice(&self.input_tail);
        self.extended[h + l..].copy_from_slice(frame);
        // Next input tail: the last H + L samples of this extended window.
        self.input_tail
            .copy_from_slice(&self.extended[c..c + h + l]);

        let out = convert(&self.extended)?;
        let copied = out.len().min(window);
        self.converted[..copied].copy_from_slice(&out[..copied]);
        self.converted[copied..].fill(0.0);

        // Find the SOLA delay and the correlation at that delay. The delay is
        // bounded by `sola_samples` (at most the available left context); the
        // correlation still picks between equal-power (uncorrelated) and
        // equal-gain (aligned) blending.
        let (shift, rho) = best_alignment(&self.prev_tail, &self.converted, h, sola_samples);
        self.last_shift = shift;
        self.last_correlation = rho;
        let base = h - shift;

        // Overlap [kC - L, kC): previous fade-out tail + new chunk audio,
        // blended with weights that keep amplitude for the measured correlation.
        let one_minus_rho2 = 1.0 - rho * rho;
        for i in 0..l {
            let g = self.fade_in[i];
            let w_in = g;
            let w_out = (1.0 - g * g * one_minus_rho2).max(0.0).sqrt() - rho * g;
            frame[i] = self.prev_tail[i] * w_out + self.converted[base + i] * w_in;
        }
        // Body [kC, kC + C - L): full-weight output of this chunk.
        frame[l..c].copy_from_slice(&self.converted[base + l..base + c]);
        // Fade-out tail [kC + C - L, kC + C) for the next call.
        self.prev_tail
            .copy_from_slice(&self.converted[base + c..base + c + l]);

        Ok(())
    }
}

/// Options for [`spawn_rvc_stream`].
#[derive(Clone, Debug)]
pub struct RvcStreamOptions {
    /// Voice pack folder (`rvc.json` + generator ONNX).
    pub model_dir: PathBuf,
    /// Folder with the shared base models (`contentvec_768.onnx`, `rmvpe.onnx`).
    pub shared_dir: PathBuf,
    /// Pitch transposition (`f0_up_key`) in semitones.
    pub transpose_semitones: f32,
    /// Chunk duration in milliseconds (clamped to 100..=2000). The streaming
    /// latency is at least this value + cushion + lookahead + inference time.
    pub chunk_ms: u32,
    /// Retrieval blend for the optional FAISS `.index` (`0.0` disables it,
    /// `1.0` replaces every ContentVec frame with the retrieved neighbours).
    /// Ignored when the voice folder has no index.
    pub index_rate: f32,
    /// Unvoiced-frame protection for index retrieval (official RVC `protect`,
    /// clamped to `0..=0.5`): `0.5` = off (default, as in VCClient), below
    /// `0.5` blends unvoiced frames (consonants, breaths) toward the original
    /// ContentVec features. Only applies when the voice has an index.
    pub protect: f32,
    /// RMS level matching mix rate (official RVC `rms_mix_rate`): `0.0` makes
    /// the output level follow the input envelope, `1.0` leaves it unchanged.
    pub rms_mix_rate: f32,
    /// Enables the RVC input noise filter (100 Hz high-pass + 7.6 kHz low-pass
    /// on the 16 kHz input before ContentVec/RMVPE).
    pub noise_filter: bool,
    /// Automatic pitch matching: track the speaker's median voiced f0 and
    /// shift it towards the voice's `target_f0` (default 210 Hz), on top of
    /// `transpose_semitones` (which stays as a manual offset). On by default.
    pub auto_pitch: bool,
}

impl RvcStreamOptions {
    pub fn new(model_dir: PathBuf, shared_dir: PathBuf) -> Self {
        Self {
            model_dir,
            shared_dir,
            transpose_semitones: 0.0,
            chunk_ms: DEFAULT_CHUNK_MS,
            index_rate: DEFAULT_INDEX_RATE,
            protect: DEFAULT_PROTECT,
            rms_mix_rate: 1.0,
            noise_filter: false,
            auto_pitch: true,
        }
    }
}

/// Live handles for the streaming RVC stage; every change applies from the
/// next chunk without reloading the models.
#[derive(Clone)]
pub struct RvcStreamControl {
    pub transpose: TransposeHandle,
    pub index_rate: IndexRateHandle,
    pub protect: ProtectHandle,
    pub rms_mix: RmsMixHandle,
    pub noise_filter: NoiseFilterHandle,
    /// Automatic pitch matching (on by default; see [`AutoPitchHandle`]).
    pub auto_pitch: AutoPitchHandle,
    /// Live values of the automatic pitch tracker for the UI.
    pub auto_pitch_status: AutoPitchStatus,
}

/// Live read-only values of the automatic pitch tracker: the speaker's
/// smoothed median f0 and the automatic shift currently applied (semitones).
#[derive(Clone, Debug)]
pub struct AutoPitchStatus {
    detected_f0_bits: Arc<AtomicU32>,
    shift_bits: Arc<AtomicU32>,
}

impl AutoPitchStatus {
    fn new() -> Self {
        Self {
            detected_f0_bits: Arc::new(AtomicU32::new(0)),
            shift_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
        }
    }

    fn publish(&self, f0_hz: Option<f32>, shift_semitones: f32) {
        self.detected_f0_bits
            .store(f0_hz.unwrap_or(0.0).to_bits(), Ordering::Relaxed);
        self.shift_bits
            .store(shift_semitones.to_bits(), Ordering::Relaxed);
    }

    /// Forgets the published values (no detected pitch, zero shift). Called
    /// whenever automatic pitch is turned off/on or restarted so the UI never
    /// shows an estimate from the previous state.
    pub fn clear(&self) {
        self.publish(None, 0.0);
    }

    /// Smoothed speaker f0 estimate in Hz, or `None` until voiced speech was
    /// heard (or while automatic pitch is off).
    pub fn detected_f0_hz(&self) -> Option<f32> {
        let hz = f32::from_bits(self.detected_f0_bits.load(Ordering::Relaxed));
        (hz > 0.0).then_some(hz)
    }

    /// Automatic shift currently applied, in semitones.
    pub fn shift_semitones(&self) -> f32 {
        f32::from_bits(self.shift_bits.load(Ordering::Relaxed))
    }
}

/// Loads the RVC voice pack + shared models and spawns a real-time streaming
/// stage on top of [`NeuralStream`]. Loading happens synchronously on the
/// calling thread (the large base models take a few seconds); inference runs on
/// the worker thread with DirectML/CPU auto-selection.
///
/// Returns the stream together with a [`TransposeHandle`] so the caller can
/// change the pitch transposition live ([`set_transpose`]) without reloading
/// the models or restarting the audio streams.
pub fn spawn_rvc_stream(
    options: &RvcStreamOptions,
    engine_rate: u32,
) -> Result<(NeuralStream, RvcStreamControl), RvcError> {
    if engine_rate < 8_000 {
        return Err(RvcError::new(format!(
            "capture rate {engine_rate} Hz is not supported by RVC"
        )));
    }
    if !options.model_dir.is_dir() {
        return Err(RvcError::new(format!(
            "RVC model folder not found: {}",
            options.model_dir.display()
        )));
    }
    let manifest = RvcManifest::load(&options.model_dir)?;
    let mut pipeline =
        RvcPipeline::load_from_pack(&options.model_dir, &options.shared_dir, Backend::Auto)?;
    let backend_name = pipeline.backend_name().to_string();
    let name = manifest.name.clone();
    let target_f0_hz = sanitize_target_f0(manifest.target_f0);

    let plan = stream_plan(options.chunk_ms, engine_rate);
    // Live-adjustable transposition: the worker reads it once per chunk, so
    // moving the pitch slider never restarts the engine.
    let transpose = transpose_handle(options.transpose_semitones);
    let worker_transpose = Arc::clone(&transpose);
    // Live-adjustable retrieval blend: `0.0` disables the FAISS index.
    let index_rate_ctrl = index_rate_handle(options.index_rate);
    let worker_index_rate = Arc::clone(&index_rate_ctrl);
    // Live-adjustable unvoiced protection (official RVC `protect`).
    let protect_ctrl = protect_handle(options.protect);
    let worker_protect = Arc::clone(&protect_ctrl);
    // Live-adjustable RMS level matching (`rms_mix_rate`) and noise filter.
    let rms_mix_ctrl = rms_mix_handle(options.rms_mix_rate);
    let worker_rms_mix = Arc::clone(&rms_mix_ctrl);
    let noise_filter_ctrl = noise_filter_handle(options.noise_filter);
    let worker_noise_filter = Arc::clone(&noise_filter_ctrl);
    // Live-adjustable automatic pitch matching (target comes from rvc.json).
    let auto_pitch_ctrl = auto_pitch_handle(options.auto_pitch);
    let worker_auto_pitch = Arc::clone(&auto_pitch_ctrl);
    let auto_pitch_status = AutoPitchStatus::new();
    let worker_auto_status = auto_pitch_status.clone();
    let mut auto_pitch = AutoPitch::new(target_f0_hz);
    pipeline.set_index_rate(options.index_rate);
    pipeline.set_protect(options.protect);
    pipeline.set_rms_mix_rate(options.rms_mix_rate);
    pipeline.set_noise_filter(options.noise_filter);

    // Warm-up: DirectML compiles kernels/allocates buffers on the first real
    // inference of each session (measured seconds for the first call). Doing
    // it here keeps the worker's first chunk inside the startup grace period
    // and uses the same extended window shape as the streaming processor.
    let warmup = vec![0.0_f32; plan.window_samples()];
    pipeline
        .convert(&warmup, engine_rate, options.transpose_semitones)
        .map_err(|err| RvcError::new(format!("RVC pipeline warm-up failed: {err}")))?;

    let mut processor = StreamProcessor::new(plan);
    // Recent real inference time (ms). Silent windows are paced to roughly
    // this duration: a fast bypass followed by a slower real conversion (or
    // the reverse) shifts the output-ring fill by the difference, which would
    // drain a lowered adaptive cushion at every pause. Silent frames are still
    // not converted (no hiss, no GPU work); the first one is converted and its
    // output discarded only when no inference time is known yet.
    let mut recent_inference_ms: f32 = 0.0;
    let mut auto_pitch_was_on = options.auto_pitch;
    let processor = move |frame: &mut [f32], _stats: &NeuralStats| -> Result<(), NeuralError> {
        let manual_transpose = f32::from_bits(worker_transpose.load(Ordering::Relaxed));
        let auto_on = worker_auto_pitch.load(Ordering::Relaxed);
        // Toggling automatic pitch starts from a fresh estimate and forgets
        // the published readout (no stale Hz/shift from the previous state).
        sync_auto_pitch_toggle(
            &mut auto_pitch_was_on,
            auto_on,
            &mut auto_pitch,
            &worker_auto_status,
        );
        // The manual slider stays an offset on top of the automatic shift.
        let transpose = if auto_on {
            (manual_transpose + auto_pitch.shift_semitones()).clamp(-24.0, 24.0)
        } else {
            manual_transpose
        };
        pipeline.set_index_rate(f32::from_bits(worker_index_rate.load(Ordering::Relaxed)));
        pipeline.set_protect(f32::from_bits(worker_protect.load(Ordering::Relaxed)));
        pipeline.set_rms_mix_rate(f32::from_bits(worker_rms_mix.load(Ordering::Relaxed)));
        pipeline.set_noise_filter(worker_noise_filter.load(Ordering::Relaxed));
        let call_start = Instant::now();
        processor
            .process(frame, |window| {
                let silent = is_silent_window(window);
                if silent && recent_inference_ms > 0.0 {
                    // Silent window: bypass ContentVec/RMVPE/generator so the
                    // pauses stay silent, but keep the worker cadence near the
                    // recent inference time (the worker would wait for the
                    // next frame anyway).
                    pipeline.reset_level_match();
                    let target = Duration::from_secs_f32(recent_inference_ms / 1000.0);
                    let spent = call_start.elapsed();
                    if target > spent {
                        std::thread::sleep(target - spent);
                    }
                    return Ok(vec![0.0_f32; window.len()]);
                }
                if silent {
                    // No inference time measured yet: convert this silent
                    // window for real once, discard the output and learn the
                    // model timing so the cadence matches later speech.
                    let start = Instant::now();
                    let _ = pipeline.convert(window, engine_rate, transpose)?;
                    recent_inference_ms = (start.elapsed().as_secs_f32() * 1000.0).max(0.25);
                    pipeline.reset_level_match();
                    return Ok(vec![0.0_f32; window.len()]);
                }
                let start = Instant::now();
                let out = pipeline.convert(window, engine_rate, transpose)?;
                if auto_on {
                    // Feed the raw RMVPE f0 frames of this window (100 fps) to
                    // the slow automatic pitch matcher; the shift applies from
                    // the next chunk and glides instead of jumping.
                    auto_pitch.update(pipeline.last_f0(), 0.01);
                    worker_auto_status
                        .publish(auto_pitch.estimate_hz(), auto_pitch.shift_semitones());
                }
                let ms = start.elapsed().as_secs_f32() * 1000.0;
                // Smooth estimate for pacing silent frames: it tracks a real
                // change on a slow/fast machine, but a single slow spike does
                // not drag the pacing (and the controller window) up with it.
                recent_inference_ms = if recent_inference_ms <= 0.0 {
                    ms
                } else {
                    recent_inference_ms * 0.85 + ms * 0.15
                };
                Ok(out)
            })
            .map_err(|err| NeuralError(err.to_string()))
    };

    // Output cushion: silence before the first real chunk gives the output
    // ring slack for inference-time jitter between chunks.
    let prefill_samples = (engine_rate as usize * PREFILL_CUSHION_MS as usize) / 1000;
    let mut stream = NeuralStream::spawn_processor_with_prefill(
        name,
        backend_name,
        engine_rate,
        plan.chunk_samples,
        prefill_samples,
        processor,
    )
    .map_err(|err| RvcError::new(err.to_string()))?;
    // The overlap lookahead adds latency that is not part of the chunk or the
    // cushion; report it so UI/probe estimates include it.
    stream.set_extra_latency_ms(plan.lookahead_ms(engine_rate));
    Ok((
        stream,
        RvcStreamControl {
            transpose,
            index_rate: index_rate_ctrl,
            protect: protect_ctrl,
            rms_mix: rms_mix_ctrl,
            noise_filter: noise_filter_ctrl,
            auto_pitch: auto_pitch_ctrl,
            auto_pitch_status,
        },
    ))
}

/// Shared, live-adjustable RVC pitch transposition (`f0_up_key` in semitones),
/// stored as the bits of an `f32`. The streaming worker reads it once per chunk,
/// so UI changes apply from the next chunk without reloading the models.
pub type TransposeHandle = Arc<AtomicU32>;

/// Creates a [`TransposeHandle`] for a starting transposition (clamped to
/// -24..=24 semitones; non-finite values become 0).
pub fn transpose_handle(transpose_semitones: f32) -> TransposeHandle {
    Arc::new(AtomicU32::new(
        clamp_transpose(transpose_semitones).to_bits(),
    ))
}

/// Updates a [`TransposeHandle`]; the worker picks the new value up on its
/// next chunk.
pub fn set_transpose(handle: &TransposeHandle, transpose_semitones: f32) {
    handle.store(
        clamp_transpose(transpose_semitones).to_bits(),
        Ordering::Relaxed,
    );
}

/// Current transposition stored in a [`TransposeHandle`].
pub fn transpose(handle: &TransposeHandle) -> f32 {
    f32::from_bits(handle.load(Ordering::Relaxed))
}

fn clamp_transpose(transpose_semitones: f32) -> f32 {
    if transpose_semitones.is_finite() {
        transpose_semitones.clamp(-24.0, 24.0)
    } else {
        0.0
    }
}

/// Shared, live-adjustable RVC retrieval blend (FAISS `.index` `index_rate`),
/// stored as the bits of an `f32`. The streaming worker reads it once per
/// chunk, so UI changes apply from the next chunk without reloading models.
pub type IndexRateHandle = Arc<AtomicU32>;

/// Creates an [`IndexRateHandle`] (finite values clamped to `0..=1`).
pub fn index_rate_handle(index_rate: f32) -> IndexRateHandle {
    Arc::new(AtomicU32::new(clamp_index_rate(index_rate).to_bits()))
}

/// Updates an [`IndexRateHandle`]; the worker picks it up on its next chunk.
pub fn set_index_rate(handle: &IndexRateHandle, index_rate: f32) {
    handle.store(clamp_index_rate(index_rate).to_bits(), Ordering::Relaxed);
}

/// Current retrieval blend stored in an [`IndexRateHandle`].
pub fn index_rate(handle: &IndexRateHandle) -> f32 {
    f32::from_bits(handle.load(Ordering::Relaxed))
}

fn clamp_index_rate(index_rate: f32) -> f32 {
    if index_rate.is_finite() {
        index_rate.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Shared, live-adjustable unvoiced-frame protection for index retrieval
/// (official RVC `protect`, `0.5` = off), stored as the bits of an `f32`.
/// The worker reads it once per chunk.
pub type ProtectHandle = Arc<AtomicU32>;

/// Creates a [`ProtectHandle`] (finite values clamped to `0..=0.5`;
/// non-finite values become `0.5` = off).
pub fn protect_handle(protect: f32) -> ProtectHandle {
    Arc::new(AtomicU32::new(clamp_protect(protect).to_bits()))
}

/// Updates a [`ProtectHandle`]; the worker picks it up on its next chunk.
pub fn set_protect(handle: &ProtectHandle, protect: f32) {
    handle.store(clamp_protect(protect).to_bits(), Ordering::Relaxed);
}

/// Current unvoiced protection stored in a [`ProtectHandle`].
pub fn protect(handle: &ProtectHandle) -> f32 {
    f32::from_bits(handle.load(Ordering::Relaxed))
}

fn clamp_protect(protect: f32) -> f32 {
    if protect.is_finite() {
        protect.clamp(0.0, 0.5)
    } else {
        DEFAULT_PROTECT
    }
}

/// Shared, live-adjustable RVC RMS level matching mix rate (`rms_mix_rate`),
/// stored as the bits of an `f32`. The worker reads it once per chunk.
pub type RmsMixHandle = Arc<AtomicU32>;

/// Creates an [`RmsMixHandle`] (finite values clamped to `0..=1`; 1 = off).
pub fn rms_mix_handle(rate: f32) -> RmsMixHandle {
    Arc::new(AtomicU32::new(clamp_rms_mix(rate).to_bits()))
}

/// Updates an [`RmsMixHandle`]; the worker picks it up on its next chunk.
pub fn set_rms_mix(handle: &RmsMixHandle, rate: f32) {
    handle.store(clamp_rms_mix(rate).to_bits(), Ordering::Relaxed);
}

/// Current RMS mix rate stored in an [`RmsMixHandle`].
pub fn rms_mix(handle: &RmsMixHandle) -> f32 {
    f32::from_bits(handle.load(Ordering::Relaxed))
}

fn clamp_rms_mix(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// Shared switch for the RVC input noise filter (100 Hz high-pass + 7.6 kHz
/// low-pass on the 16 kHz input).
pub type NoiseFilterHandle = Arc<AtomicBool>;

/// Creates a [`NoiseFilterHandle`].
pub fn noise_filter_handle(enabled: bool) -> NoiseFilterHandle {
    Arc::new(AtomicBool::new(enabled))
}

/// Updates a [`NoiseFilterHandle`]; the worker picks it up on its next chunk.
pub fn set_noise_filter(handle: &NoiseFilterHandle, enabled: bool) {
    handle.store(enabled, Ordering::Relaxed);
}

/// Current noise filter switch stored in a [`NoiseFilterHandle`].
pub fn noise_filter(handle: &NoiseFilterHandle) -> bool {
    handle.load(Ordering::Relaxed)
}

/// Resets the automatic-pitch state and readout when its on/off switch
/// changes, so turning it off and on again (or any fresh start) needs a new
/// speaker agreement instead of reusing an old estimate.
fn sync_auto_pitch_toggle(
    enabled_before: &mut bool,
    enabled_now: bool,
    auto: &mut AutoPitch,
    status: &AutoPitchStatus,
) {
    if *enabled_before != enabled_now {
        *enabled_before = enabled_now;
        auto.reset();
        status.clear();
    }
}

/// Shared switch for automatic pitch matching (shift the speaker's median f0
/// towards the voice's `target_f0`; the manual transpose stays an offset).
pub type AutoPitchHandle = Arc<AtomicBool>;

/// Creates a [`AutoPitchHandle`] (on by default in [`RvcStreamOptions::new`]).
pub fn auto_pitch_handle(enabled: bool) -> AutoPitchHandle {
    Arc::new(AtomicBool::new(enabled))
}

/// Updates an [`AutoPitchHandle`]; the worker picks it up on its next chunk.
pub fn set_auto_pitch(handle: &AutoPitchHandle, enabled: bool) {
    handle.store(enabled, Ordering::Relaxed);
}

/// Current automatic pitch switch stored in a [`AutoPitchHandle`].
pub fn auto_pitch(handle: &AutoPitchHandle) -> bool {
    handle.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: f32, len: usize, phase: f32) -> Vec<f32> {
        (0..len)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / rate + phase).sin())
            .collect()
    }

    #[test]
    fn options_default_chunk_is_300ms_quality() {
        let options = RvcStreamOptions::new(PathBuf::from("model"), PathBuf::from("base"));
        assert_eq!(options.chunk_ms, 300);
        assert_eq!(options.transpose_semitones, 0.0);
        assert_eq!(options.index_rate, crate::DEFAULT_INDEX_RATE);
        assert_eq!(options.protect, crate::DEFAULT_PROTECT);
        assert_eq!(options.protect, 0.5);
        assert_eq!(options.rms_mix_rate, 1.0);
        assert!(!options.noise_filter);
        assert!(options.auto_pitch, "automatic pitch is on by default");
    }

    #[test]
    fn auto_pitch_handle_toggles_and_status_starts_empty() {
        let handle = auto_pitch_handle(true);
        assert!(auto_pitch(&handle));
        set_auto_pitch(&handle, false);
        assert!(!auto_pitch(&handle));
        let status = AutoPitchStatus::new();
        assert_eq!(status.detected_f0_hz(), None);
        assert_eq!(status.shift_semitones(), 0.0);
        status.publish(Some(112.5), 10.75);
        assert_eq!(status.detected_f0_hz(), Some(112.5));
        assert_eq!(status.shift_semitones(), 10.75);
        status.publish(None, 0.0);
        assert_eq!(status.detected_f0_hz(), None);
    }

    #[test]
    fn toggling_auto_pitch_off_and_on_starts_fresh_and_clears_readout() {
        let mut auto = AutoPitch::new(210.0);
        let chunks = vec![110.0_f32; 64];
        auto.update(&chunks, 0.01);
        auto.update(&chunks, 0.01);
        let warm = auto.estimate_hz().expect("two agreeing chunks lock");
        let status = AutoPitchStatus::new();
        status.publish(Some(warm), auto.shift_semitones());
        assert!(status.detected_f0_hz().is_some());

        // Turning automatic pitch off forgets the estimate, the applied shift
        // and the UI readout.
        let mut before = true;
        sync_auto_pitch_toggle(&mut before, false, &mut auto, &status);
        assert!(!before);
        assert_eq!(auto.estimate_hz(), None);
        assert_eq!(auto.shift_semitones(), 0.0);
        assert_eq!(status.detected_f0_hz(), None);
        assert_eq!(status.shift_semitones(), 0.0);

        // Re-enabling does not reuse the old estimate: a fresh agreement is
        // needed before any shift/readout comes back.
        sync_auto_pitch_toggle(&mut before, true, &mut auto, &status);
        assert!(before);
        auto.update(&vec![150.0_f32; 64], 0.01);
        assert_eq!(auto.estimate_hz(), None, "old estimate must not be reused");
        assert_eq!(auto.shift_semitones(), 0.0);
        // Staying enabled does not reset an in-progress fresh estimate.
        auto.update(&vec![150.0_f32; 64], 0.01);
        let fresh = auto.estimate_hz().expect("fresh estimate locks");
        sync_auto_pitch_toggle(&mut before, true, &mut auto, &status);
        assert_eq!(auto.estimate_hz(), Some(fresh));
    }

    #[test]
    fn auto_pitch_status_clear_forgets_previous_readout() {
        let status = AutoPitchStatus::new();
        status.publish(Some(120.0), 9.5);
        assert_eq!(status.detected_f0_hz(), Some(120.0));
        assert_eq!(status.shift_semitones(), 9.5);
        status.clear();
        assert_eq!(status.detected_f0_hz(), None);
        assert_eq!(status.shift_semitones(), 0.0);
    }

    #[test]
    fn index_rate_handle_clamps_and_updates() {
        let handle = index_rate_handle(0.5);
        assert!((index_rate(&handle) - 0.5).abs() < 1e-6);
        set_index_rate(&handle, 2.0);
        assert_eq!(index_rate(&handle), 1.0);
        set_index_rate(&handle, -1.0);
        assert_eq!(index_rate(&handle), 0.0);
        set_index_rate(&handle, f32::NAN);
        assert_eq!(index_rate(&handle), 0.0);
    }

    #[test]
    fn protect_handle_clamps_to_half_and_defaults_off() {
        let handle = protect_handle(0.33);
        assert!((protect(&handle) - 0.33).abs() < 1e-6);
        set_protect(&handle, 0.5);
        assert_eq!(protect(&handle), 0.5);
        set_protect(&handle, 0.9);
        assert_eq!(protect(&handle), 0.5);
        set_protect(&handle, -1.0);
        assert_eq!(protect(&handle), 0.0);
        set_protect(&handle, f32::NAN);
        assert_eq!(protect(&handle), 0.5);
        assert_eq!(protect(&protect_handle(f32::INFINITY)), 0.5);
    }

    #[test]
    fn rms_mix_and_noise_filter_handles_clamp_and_update() {
        let mix = rms_mix_handle(0.25);
        assert!((rms_mix(&mix) - 0.25).abs() < 1e-6);
        set_rms_mix(&mix, 2.0);
        assert_eq!(rms_mix(&mix), 1.0);
        set_rms_mix(&mix, -1.0);
        assert_eq!(rms_mix(&mix), 0.0);
        set_rms_mix(&mix, f32::NAN);
        assert_eq!(rms_mix(&mix), 1.0);

        let filter = noise_filter_handle(false);
        assert!(!noise_filter(&filter));
        set_noise_filter(&filter, true);
        assert!(noise_filter(&filter));
        set_noise_filter(&filter, false);
        assert!(!noise_filter(&filter));
    }

    #[test]
    fn stream_plan_keeps_windows_on_the_20ms_grid() {
        // Default 300 ms chunk: 300 ms context + 40 ms lookahead + 300 ms
        // block + 10 ms SOLA search → 640 ms (32 RVC frames of 20 ms).
        let q = stream_plan(300, 48_000);
        assert_eq!(q.chunk_samples, 14_400);
        assert_eq!(q.lookahead_samples, 1_920);
        assert_eq!(q.context_samples, 14_400);
        assert_eq!(q.sola_samples, 480);
        assert_eq!(q.window_samples(), 30_720);
        assert_eq!(q.window_samples() % (48_000 / 50), 0);
        assert!((q.lookahead_ms(48_000) - 40.0).abs() < 1e-6);

        // 100 ms ("Minimum latency") block: 20 ms lookahead (not 12.5 ms)
        // plus the same 300 ms left context and 10 ms SOLA search → 420 ms
        // window (21 RVC frames of 20 ms). Chosen from the DirectML bench:
        // p95 inference 74.4 ms stays below 75% of the 100 ms block.
        let min = stream_plan(100, 48_000);
        assert_eq!(min.chunk_samples, 4_800);
        assert_eq!(min.lookahead_samples, 960);
        assert_eq!(min.context_samples, 14_400);
        assert_eq!(min.sola_samples, 480);
        assert_eq!(min.window_samples(), 20_160);
        assert_eq!(min.window_samples() % 960, 0);
        assert!((min.lookahead_ms(48_000) - 20.0).abs() < 1e-6);

        // 150 ms gets left context; the 10 ms remainder is trimmed from the
        // context so the window stays 460 ms (23 frames of 20 ms).
        let first = stream_plan(150, 48_000);
        assert_eq!(first.lookahead_samples, 960);
        assert_eq!(first.context_samples, 13_920);
        assert_eq!(first.window_samples(), 22_080);
        assert_eq!(first.window_samples() % 960, 0);

        // Every selectable chunk size, at both common engine rates, gives a
        // whole number of 20 ms RVC frames, a lookahead within 20..=40 ms and
        // left context + SOLA (no size drops into a context-less mode).
        for rate in [44_100u32, 48_000] {
            let unit = rate / 50;
            for chunk_ms in [100u32, 150, 200, 250, 300, 400, 500, 750, 1000] {
                let plan = stream_plan(chunk_ms, rate);
                assert_eq!(
                    plan.window_samples() % unit as usize,
                    0,
                    "chunk {chunk_ms} ms @ {rate} Hz: window off the 20 ms grid"
                );
                let look_ms = plan.lookahead_samples as f32 * 1000.0 / rate as f32;
                assert!(
                    (20.0..=40.0).contains(&look_ms),
                    "chunk {chunk_ms} ms @ {rate} Hz: lookahead {look_ms} ms"
                );
                let ctx_ms = plan.context_samples as f32 * 1000.0 / rate as f32;
                assert!((290.0..=300.0).contains(&ctx_ms), "context {ctx_ms} ms");
                assert!(plan.sola_samples > 0);
            }
        }
    }

    #[test]
    fn stream_plan_100ms_handles_first_block_silence_and_output_length() {
        let plan = stream_plan(100, 48_000);
        let c = plan.chunk_samples;
        let l = plan.lookahead_samples;
        let chunks = 12;
        let total = c * chunks;
        // First three blocks are silence (first block included: the context
        // buffer starts empty/zero), then a 180 Hz tone.
        let mut input = vec![0.0_f32; total];
        let tone = sine(180.0, 48_000.0, total - 3 * c, 0.2);
        input[3 * c..].copy_from_slice(&tone);
        let mut processor = StreamProcessor::new(plan);
        let out = run_stream(plan, &input, &mut processor, |_, window| window.to_vec());
        // Output length equals input length: one C-sample frame per input block.
        assert_eq!(out.len(), total);
        // Silent prefix stays exactly silent; the first audible block starts
        // with the L samples of lookahead silence and then the delayed tone.
        assert!(out[..3 * c].iter().all(|v| v.abs() < 1e-9));
        let start = 3 * c + l;
        assert!(out[3 * c..start].iter().all(|v| v.abs() < 1e-9));
        let max_err = out[start..]
            .iter()
            .zip(&tone[..tone.len() - l])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_err < 1e-4, "max error after silence {max_err}");
        // Identity conversion with a real left context: SOLA finds no lag.
        assert_eq!(processor.last_shift_samples(), 0);
        assert!(processor.last_correlation() > 0.99);
        // With a silent context (all-zero tail) the first block of a fresh
        // processor must not search a non-zero SOLA shift either.
        let mut fresh = StreamProcessor::new(plan);
        let mut first = vec![0.0_f32; c];
        fresh
            .process(&mut first, |window| Ok(window.to_vec()))
            .unwrap();
        assert_eq!(fresh.last_shift_samples(), 0);
        assert_eq!(fresh.last_correlation(), 0.0);
        assert!(first.iter().all(|v| v.abs() < 1e-9));
    }

    #[test]
    fn alignment_finds_delayed_copy_and_prefers_smallest_lag() {
        let h = 4_800usize;
        let l = 1_920usize;
        let mut converted = vec![0.0_f32; h + l + 4_800];
        let src = sine(220.0, 48_000.0, h + l + 4_800, 0.0);
        converted.copy_from_slice(&src);
        // prev = converted[h - 120 .. h - 120 + l]: the new signal is that
        // exact waveform 120 samples later.
        let prev = converted[h - 120..h - 120 + l].to_vec();
        let (shift, rho) = best_alignment(&prev, &converted, h, 480);
        assert_eq!(shift, 120);
        assert!((rho - 1.0).abs() < 1e-4, "rho {rho}");

        // Silence never produces a spurious shift.
        let silent = vec![0.0_f32; l];
        assert_eq!(best_alignment(&silent, &converted, h, 480), (0, 0.0));
        // Zero search range keeps the nominal alignment.
        assert_eq!(best_alignment(&prev, &converted, h, 0).0, 0);
    }

    fn run_stream(
        plan: StreamPlan,
        input: &[f32],
        processor: &mut StreamProcessor,
        mut convert: impl FnMut(usize, &[f32]) -> Vec<f32>,
    ) -> Vec<f32> {
        let c = plan.chunk_samples;
        let mut output = Vec::with_capacity(input.len() + c);
        for (call, chunk) in input.chunks_exact(c).enumerate() {
            let mut frame = chunk.to_vec();
            processor
                .process(&mut frame, |window| Ok(convert(call, window)))
                .unwrap();
            output.extend_from_slice(&frame);
        }
        output
    }

    #[test]
    fn identity_conversion_passes_audio_through_after_the_first_overlap() {
        // With an identity converter the new chunk already matches the previous
        // tail (rho = 1), so the blend collapses to an exact pass-through (no
        // equal-power bump) and SOLA keeps shift = 0.
        for chunk_ms in [100u32, 300] {
            let plan = stream_plan(chunk_ms, 48_000);
            let total = plan.chunk_samples * 10;
            let input = sine(180.0, 48_000.0, total, 0.3);
            let mut processor = StreamProcessor::new(plan);
            let out = run_stream(plan, &input, &mut processor, |_, window| window.to_vec());
            let l = plan.lookahead_samples;
            // The lookahead delays the output by L samples: out[j] contains
            // input[j - L]. After the first overlap (L samples), an identity
            // converter is an exact delayed pass-through with no equal-power
            // bump.
            let max_error = out[l..]
                .iter()
                .zip(&input[..input.len() - l])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_error < 1e-4,
                "chunk {chunk_ms} ms: max error {max_error} after the initial overlap"
            );
        }
    }

    #[test]
    fn sola_aligns_a_phase_flipped_chunk_boundary() {
        // Converter that flips the sign on every call: adjacent chunks arrive in
        // anti-phase at the boundary. SOLA should find the half-period shift
        // (120 samples for 200 Hz at 48 kHz) so the chunk 1 overlap stays a
        // full-amplitude sine instead of collapsing into an amplitude notch.
        let plan = stream_plan(300, 48_000);
        let c = plan.chunk_samples;
        let l = plan.lookahead_samples;
        let total = c * 4;
        let input = sine(200.0, 48_000.0, total, 0.5);
        let flipped = |call: usize, window: &[f32]| -> Vec<f32> {
            let sign = if call.is_multiple_of(2) { 1.0 } else { -1.0 };
            window.iter().map(|v| v * sign).collect()
        };
        // RMS over the middle third of frame 1's overlap [C, C + L).
        let overlap_mid_rms = |out: &[f32]| -> f32 {
            let mid = &out[c + l / 3..c + 2 * l / 3];
            (mid.iter().map(|v| v * v).sum::<f32>() / mid.len() as f32).sqrt()
        };
        let sine_rms = std::f32::consts::FRAC_1_SQRT_2;

        let mut with_sola = StreamProcessor::new(plan);
        let out = run_stream(plan, &input, &mut with_sola, flipped);
        let aligned_rms = overlap_mid_rms(&out);
        assert!(
            (aligned_rms - sine_rms).abs() < 0.05 * sine_rms,
            "SOLA should keep the amplitude across the overlap; RMS {aligned_rms:.3} (sine {sine_rms:.3})"
        );
        assert_eq!(with_sola.last_shift_samples(), 120);
        assert!(with_sola.last_correlation() > 0.99);

        // Without SOLA the anti-phase chunks cancel in the middle of the blend.
        let no_sola = StreamPlan {
            sola_samples: 0,
            ..plan
        };
        let mut plain = StreamProcessor::new(no_sola);
        let out = run_stream(no_sola, &input, &mut plain, flipped);
        let cancelled_rms = overlap_mid_rms(&out);
        assert!(
            cancelled_rms < 0.6 * sine_rms,
            "without SOLA the overlap should cancel; RMS {cancelled_rms:.3} (sine {sine_rms:.3})"
        );
        assert_eq!(plain.last_shift_samples(), 0);
    }

    #[test]
    fn crossfade_weights_preserve_power_for_every_correlation() {
        for rho in [0.0_f32, 0.25, 0.5, 0.8, 1.0] {
            let l = 480usize;
            let mut power_at_start = 0.0;
            let mut power_at_mid = 0.0;
            let mut power_at_end = 0.0;
            for i in 0..l {
                let g = (std::f32::consts::FRAC_PI_2 * (i as f32 + 0.5) / l as f32).sin();
                let w_in = g;
                let w_out = (1.0 - g * g * (1.0 - rho * rho)).max(0.0).sqrt() - rho * g;
                // Power of w_out·a + w_in·b for two unit signals with correlation rho.
                let power = w_out * w_out + w_in * w_in + 2.0 * rho * w_out * w_in;
                assert!((power - 1.0).abs() < 2e-3, "rho {rho} i {i}: power {power}");
                if i == 0 {
                    power_at_start = w_out;
                }
                if i == l / 2 {
                    power_at_mid = w_out + w_in;
                }
                if i == l - 1 {
                    power_at_end = w_in;
                }
            }
            // Fade-out starts at ~1 (minus rho·g at the very first sample) and
            // the fade-in ends at ~1.
            let g0 = std::f32::consts::FRAC_PI_2 * 0.5 / 480.0;
            let g0 = g0.sin();
            assert!(
                (power_at_start - (1.0 - rho * g0)).abs() < 5e-3,
                "rho {rho}: initial w_out {power_at_start}"
            );
            assert!(power_at_end > 0.99);
            // Aligned signals sum to 1 (no bump); uncorrelated ones get the
            // usual equal-power boost of √2 at the midpoint.
            if rho == 1.0 {
                assert!((power_at_mid - 1.0).abs() < 1e-3, "mid {power_at_mid}");
            } else if rho == 0.0 {
                assert!((power_at_mid - std::f32::consts::SQRT_2).abs() < 1e-3);
            }
        }
    }

    #[test]
    #[should_panic(expected = "frame size")]
    fn wrong_frame_size_panics_instead_of_corrupting_state() {
        let plan = stream_plan(300, 48_000);
        let mut processor = StreamProcessor::new(plan);
        let mut short = vec![0.0_f32; plan.chunk_samples - 1];
        let _ = processor.process(&mut short, |window| Ok(window.to_vec()));
    }

    #[test]
    fn silent_windows_are_detected_by_rms() {
        assert!(is_silent_window(&[]));
        assert!(is_silent_window(&vec![0.0_f32; 4800]));
        // Very low-level noise (~ -73 dBFS RMS) still counts as silence.
        let hiss: Vec<f32> = (0..4800)
            .map(|i| 0.0003 * (i as f32 * 0.37).sin())
            .collect();
        assert!(is_silent_window(&hiss));
        // A quiet audible tone (~ -37 dBFS RMS) is not silence.
        let tone: Vec<f32> = (0..4800).map(|i| 0.02 * (i as f32 * 0.1).sin()).collect();
        assert!(!is_silent_window(&tone));
    }

    #[test]
    fn live_transpose_handle_clamps_and_updates() {
        let handle = transpose_handle(2.5);
        assert_eq!(transpose(&handle), 2.5);
        set_transpose(&handle, 50.0);
        assert_eq!(transpose(&handle), 24.0);
        set_transpose(&handle, -50.0);
        assert_eq!(transpose(&handle), -24.0);
        set_transpose(&handle, f32::NAN);
        assert_eq!(transpose(&handle), 0.0);
        set_transpose(&handle, -7.0);
        assert_eq!(transpose(&handle), -7.0);
    }

    #[test]
    fn missing_model_folder_is_rejected() {
        let options = RvcStreamOptions::new(
            PathBuf::from("does-not-exist-rvc-model"),
            PathBuf::from("does-not-exist-base"),
        );
        let err = match spawn_rvc_stream(&options, 48_000) {
            Ok(_) => panic!("missing folder should fail"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("not found"), "{err}");
    }
}
