//! Optional neural voice engine for VoiceChanger.
//!
//! Design goals for Phase 3:
//!
//! - **Optional**: the app works exactly as before with the DSP-only path.
//! - **Streaming with a worker thread**: the audio callback never runs the
//!   model synchronously. It pushes audio into a lock-free ring buffer and pops
//!   converted audio from another ring; a dedicated thread feeds fixed-size
//!   frames to the model.
//! - **Automatic fallback to the DSP**: if the model cannot be loaded the caller
//!   simply keeps using the DSP chain; if inference fails, or the worker cannot
//!   keep up with real time (ring full / output underruns), [`NeuralStream`]
//!   marks a fallback flag and stops touching the buffer, so the DSP output
//!   passes through untouched from then on.
//!
//! Model format (Phase 3): a folder with `model.json` + an ONNX file. The ONNX
//! model must map one mono f32 frame `[1, frame_samples]` (values in -1..1) to
//! one frame `[1, frame_samples]`. `model.json` must declare name, license and
//! consent/usage rights. The built-in demo model is embedded in the binary and
//! written to the user's models folder on startup; it is a tiny synthetic frame
//! filter meant to exercise this path, not a voice conversion model.

pub mod cushion;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ndarray::Array2;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

pub use cushion::{CushionController, CushionReason, CushionUpdate};
use serde::{Deserialize, Serialize};
use tract::prelude::*;

tract::impl_ndarray_interop!();

/// Stable id of the built-in demo model folder.
pub const DEMO_MODEL_ID: &str = "demo";
/// Manifest file name inside a model folder.
pub const MANIFEST_FILE: &str = "model.json";

/// Embedded demo model (see `tools/gen_demo_model.py` and `assets/demo/model.json`).
const DEMO_MODEL_BYTES: &[u8] = include_bytes!("../assets/demo/model.onnx");
const DEMO_MANIFEST_JSON: &str = include_str!("../assets/demo/model.json");

const FALLBACK_NONE: u8 = 0;
const FALLBACK_WORKER_ERROR: u8 = 1;
const FALLBACK_WORKER_SLOW: u8 = 2;
const FALLBACK_UNDERRUN: u8 = 3;

/// Number of frames each ring buffer can hold between the audio callback and
/// the neural worker.
const RING_FRAMES: usize = 4;
/// Length of the crossfade used when the adaptive cushion removes or inserts
/// audio (ms).
const CUSHION_FADE_MS: u32 = 5;
/// RMS threshold below which audio is considered quiet enough to skip for
/// lowering the cushion (about -45 dBFS).
const QUIET_SKIP_RMS: f32 = 0.005_623_413;
/// Wait before lowering the cushion over non-quiet audio anyway (ms).
const SKIP_FORCE_AFTER_MS: usize = 10_000;

/// Callback-side state of a cushion raise: the audio is faded out once, then
/// a contiguous stretch of silence is emitted across as many callbacks as
/// needed (popping nothing), then the audio is faded in once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CushionRaise {
    Idle,
    FadeOut,
    Silent,
    FadeIn,
}

/// Error raised while loading a neural model or running the neural worker.
#[derive(Debug, Clone)]
pub struct NeuralError(pub String);

impl NeuralError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for NeuralError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NeuralError {}

/// Declaration shipped with every neural model folder (`model.json`).
///
/// `license` and `consent` are mandatory so a model always states its license
/// and the usage rights / consent behind the voice data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelManifest {
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    /// License of the model file (required, non-empty).
    pub license: String,
    /// Consent / usage rights declaration, e.g. "own voice" (required).
    pub consent: String,
    /// Sample rate the model expects, or `0` for "any rate".
    pub sample_rate: u32,
    /// Fixed audio frame length in samples (mono f32, -1..1).
    pub frame_samples: usize,
    /// ONNX file name inside the model folder (simple file name only).
    pub model_file: String,
    /// Inference backend preference: `auto` (DirectML → ONNX Runtime CPU →
    /// tract CPU), `directml`, `ort-cpu` or `tract`.
    pub backend: String,
}

impl Default for ModelManifest {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            version: String::new(),
            author: String::new(),
            license: String::new(),
            consent: String::new(),
            sample_rate: 0,
            frame_samples: 480,
            model_file: "model.onnx".to_string(),
            backend: "auto".to_string(),
        }
    }
}

impl ModelManifest {
    /// Reads and validates `model.json` from `dir`.
    pub fn load(dir: &Path) -> Result<Self, NeuralError> {
        let path = dir.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path).map_err(|err| {
            NeuralError(format!("could not read {}: {err}", path.display()))
        })?;
        let manifest: Self = serde_json::from_str(&text)
            .map_err(|err| NeuralError(format!("invalid model.json: {err}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validates the manifest fields.
    pub fn validate(&self) -> Result<(), NeuralError> {
        if self.name.trim().is_empty() {
            return Err(NeuralError::new("model.json is missing 'name'"));
        }
        if self.license.trim().is_empty() {
            return Err(NeuralError::new(
                "model.json is missing 'license' (declare the model license)",
            ));
        }
        if self.consent.trim().is_empty() {
            return Err(NeuralError::new(
                "model.json is missing 'consent' (declare own/consented voice and usage rights)",
            ));
        }
        if !(16..=16_384).contains(&self.frame_samples) {
            return Err(NeuralError::new(format!(
                "frame_samples out of range 16..=16384: {}",
                self.frame_samples
            )));
        }
        if self.sample_rate != 0 && !(8_000..=192_000).contains(&self.sample_rate) {
            return Err(NeuralError::new(format!(
                "invalid sample_rate: {} (use 0 for any rate or 8000..=192000)",
                self.sample_rate
            )));
        }
        if self.model_file.trim().is_empty()
            || self.model_file.contains('/')
            || self.model_file.contains('\\')
            || self.model_file.contains("..")
        {
            return Err(NeuralError::new(
                "model_file must be a plain file name inside the model folder",
            ));
        }
        let backend = self.backend.trim().to_ascii_lowercase();
        if !matches!(backend.as_str(), "auto" | "directml" | "ort-cpu" | "tract") {
            return Err(NeuralError::new(format!(
                "unknown backend in model.json: \"{}\" (use auto, directml, ort-cpu or tract)",
                self.backend
            )));
        }
        Ok(())
    }

    /// Latency added by collecting one frame, in milliseconds, at `engine_rate`.
    pub fn latency_ms_at(&self, engine_rate: u32) -> f32 {
        let rate = if self.sample_rate > 0 {
            self.sample_rate
        } else {
            engine_rate.max(1)
        };
        self.frame_samples as f32 * 1000.0 / rate as f32
    }
}

/// A model folder discovered under the user's models directory.
#[derive(Clone, Debug)]
pub struct ModelEntry {
    /// Folder name (stable id used in settings).
    pub id: String,
    /// Folder containing `model.json` and the ONNX file.
    pub dir: PathBuf,
    pub manifest: ModelManifest,
}

/// Writes the embedded demo model to `<models_root>/demo/` and returns its
/// folder. Safe to call on every start: the files are rewritten so the demo
/// always matches the binary.
pub fn ensure_demo_model(models_root: &Path) -> Result<PathBuf, NeuralError> {
    let dir = models_root.join(DEMO_MODEL_ID);
    std::fs::create_dir_all(&dir)
        .map_err(|err| NeuralError(format!("failed to create {}: {err}", dir.display())))?;
    std::fs::write(dir.join(MANIFEST_FILE), DEMO_MANIFEST_JSON)
        .map_err(|err| NeuralError(format!("failed to write the demo model.json: {err}")))?;
    std::fs::write(dir.join("model.onnx"), DEMO_MODEL_BYTES)
        .map_err(|err| NeuralError(format!("failed to write the demo model.onnx: {err}")))?;
    Ok(dir)
}

/// Scans `models_root` for valid model folders (subfolder + valid `model.json`).
/// Invalid folders are ignored. Results are sorted by id.
pub fn discover_models(models_root: &Path) -> Vec<ModelEntry> {
    let mut entries = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(models_root) else {
        return entries;
    };
    for entry in read_dir.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(id) = dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Ok(manifest) = ModelManifest::load(&dir) {
            entries.push(ModelEntry {
                id: id.to_string(),
                dir,
                manifest,
            });
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries
}

/// Inference runtime behind a [`LoadedModel`].
enum Runner {
    /// Pure-Rust CPU runtime (`tract`), always available.
    Tract(Runnable),
    /// ONNX Runtime (`ort`): DirectML GPU or CPU execution provider.
    Ort(vc_ort::OrtModel),
}

/// A loaded ONNX model ready for frame inference.
pub struct LoadedModel {
    manifest: ModelManifest,
    runner: Runner,
}

impl LoadedModel {
    /// Loads `model.json` + the ONNX model from `dir` using the backend
    /// preference declared in the manifest (`auto` by default, which tries
    /// ONNX Runtime DirectML, then ONNX Runtime CPU, then tract CPU).
    pub fn load(dir: &Path) -> Result<Self, NeuralError> {
        Self::load_with_backend(dir, None)
    }

    /// Same as [`Self::load`], optionally overriding the manifest's backend
    /// (`Some("tract")`, `Some("ort-cpu")`, `Some("directml")`, `Some("auto")`).
    pub fn load_with_backend(
        dir: &Path,
        backend_override: Option<&str>,
    ) -> Result<Self, NeuralError> {
        let manifest = ModelManifest::load(dir)?;
        let model_path = dir.join(&manifest.model_file);
        let frame_len = manifest.frame_samples;
        let backend = backend_override
            .unwrap_or(&manifest.backend)
            .trim()
            .to_ascii_lowercase();

        let runner = match backend.as_str() {
            "tract" => Runner::Tract(load_tract_with_probe(&model_path, frame_len)?),
            "ort-cpu" => Runner::Ort(
                vc_ort::OrtModel::load_file(&model_path, vc_ort::Backend::Cpu, frame_len)
                    .map_err(|err| NeuralError(err.to_string()))?,
            ),
            "directml" => Runner::Ort(
                vc_ort::OrtModel::load_file(&model_path, vc_ort::Backend::DirectMl, frame_len)
                    .map_err(|err| NeuralError(err.to_string()))?,
            ),
            "auto" => {
                match vc_ort::OrtModel::load_file(&model_path, vc_ort::Backend::Auto, frame_len) {
                    Ok(model) => Runner::Ort(model),
                    Err(ort_err) => match load_tract_with_probe(&model_path, frame_len) {
                        Ok(runnable) => Runner::Tract(runnable),
                        Err(tract_err) => {
                            return Err(NeuralError(format!(
                                "could not load the ONNX model (ONNX Runtime: {ort_err}; tract CPU: {tract_err})"
                            )));
                        }
                    },
                }
            }
            other => {
                return Err(NeuralError(format!(
                    "unknown backend: \"{other}\" (use auto, directml, ort-cpu or tract)"
                )));
            }
        };

        Ok(Self { manifest, runner })
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    /// Backend actually in use: `"DirectML (GPU)"`, `"ONNX Runtime (CPU)"`
    /// or `"tract (CPU)"`.
    pub fn backend_name(&self) -> &'static str {
        match &self.runner {
            Runner::Tract(_) => "tract (CPU)",
            Runner::Ort(model) => model.backend_name(),
        }
    }

    pub fn frame_samples(&self) -> usize {
        self.manifest.frame_samples
    }

    /// Runs one frame in place: `frame` (length `frame_samples`) is replaced by
    /// the model output. Fails if the model shape/type does not match.
    pub fn infer(&mut self, frame: &mut [f32]) -> Result<(), NeuralError> {
        let n = self.manifest.frame_samples;
        if frame.len() != n {
            return Err(NeuralError(format!(
                "frame has {} samples, but the model expects {n}",
                frame.len()
            )));
        }
        match &mut self.runner {
            Runner::Tract(runnable) => infer_tract(runnable, frame, n),
            Runner::Ort(model) => model
                .run_frame(frame)
                .map_err(|err| NeuralError(err.to_string())),
        }
    }
}

fn load_tract_with_probe(model_path: &Path, frame_len: usize) -> Result<Runnable, NeuralError> {
    let runnable = tract::onnx()
        .map_err(|err| NeuralError::new(format!("ONNX backend unavailable: {err}")))?
        .load(model_path)
        .map_err(|err| NeuralError(format!("failed to load {}: {err}", model_path.display())))?
        .into_model()
        .map_err(|err| NeuralError(format!("failed to type the ONNX model: {err}")))?
        .into_runnable()
        .map_err(|err| NeuralError(format!("failed to prepare the ONNX model: {err}")))?;

    // Validate the frame interface right away with a silent probe frame.
    let mut probe = vec![0.0_f32; frame_len];
    infer_tract(&runnable, &mut probe, frame_len)?;
    Ok(runnable)
}

fn infer_tract(runnable: &Runnable, frame: &mut [f32], n: usize) -> Result<(), NeuralError> {
    let input = Array2::from_shape_vec((1, n), frame.to_vec())
        .map_err(|err| NeuralError(format!("failed to build the input tensor: {err}")))?;
    let input: Tensor = input
        .tract()
        .map_err(|err| NeuralError(format!("failed to convert the input: {err}")))?;

    let outputs = runnable
        .run([input])
        .map_err(|err| NeuralError(format!("inference error: {err}")))?;
    let output = outputs
        .first()
        .ok_or_else(|| NeuralError::new("the model returned no output"))?;
    let view = output
        .ndarray::<f32>()
        .map_err(|err| NeuralError(format!("model output is not f32: {err}")))?;
    let data = view
        .as_slice()
        .ok_or_else(|| NeuralError::new("model output is not contiguous"))?;
    if data.len() != n {
        return Err(NeuralError(format!(
            "the model returned {} samples; expected {n} (fixed frame [1, {n}])",
            data.len()
        )));
    }
    frame.copy_from_slice(data);
    Ok(())
}

/// Runtime counters shared between the audio callback, the neural worker and
/// the UI.
#[derive(Default)]
pub struct NeuralStats {
    frames_processed: AtomicU64,
    avg_inference_us: AtomicU64,
    underrun_samples: AtomicU64,
    fallback: AtomicBool,
    fallback_code: AtomicU8,
    error: Mutex<Option<String>>,
    /// Current neural-stage latency estimate (frame + applied cushion +
    /// extra), as f32 bits; updated by the worker/callback, read by the UI.
    latency_ms_bits: AtomicU32,
    /// Cushion currently applied in the output ring, as f32 bits.
    cushion_ms_bits: AtomicU32,
}

impl NeuralStats {
    /// Frames fully converted by the worker since the engine started.
    pub fn frames_processed(&self) -> u64 {
        self.frames_processed.load(Ordering::Relaxed)
    }

    /// Smoothed inference time per frame, in milliseconds (`None` before the
    /// first frame).
    pub fn avg_inference_ms(&self) -> Option<f32> {
        let us = self.avg_inference_us.load(Ordering::Relaxed);
        (us > 0).then_some(us as f32 / 1000.0)
    }

    /// Output samples that were missing after the pipeline started producing
    /// audio (startup buffering is not counted).
    pub fn underrun_samples(&self) -> u64 {
        self.underrun_samples.load(Ordering::Relaxed)
    }

    /// Live neural-stage latency estimate (frame + current cushion + extra)
    /// in milliseconds, or `None` if the stream never published one.
    pub fn latency_ms(&self) -> Option<f32> {
        let bits = self.latency_ms_bits.load(Ordering::Relaxed);
        (bits != 0).then(|| f32::from_bits(bits))
    }

    /// Cushion currently applied in the output ring, in milliseconds.
    pub fn cushion_ms(&self) -> f32 {
        f32::from_bits(self.cushion_ms_bits.load(Ordering::Relaxed))
    }

    fn publish_latency(&self, latency_ms: f32, cushion_ms: f32) {
        self.latency_ms_bits
            .store(latency_ms.to_bits(), Ordering::Relaxed);
        self.cushion_ms_bits
            .store(cushion_ms.to_bits(), Ordering::Relaxed);
    }

    /// True once the neural stage fell back to the DSP output.
    pub fn is_fallback(&self) -> bool {
        self.fallback.load(Ordering::Relaxed)
    }

    /// Human-readable fallback reason, if fallback is active.
    pub fn fallback_reason(&self) -> Option<&'static str> {
        match self.fallback_code.load(Ordering::Relaxed) {
            FALLBACK_WORKER_ERROR => Some("neural model error — using DSP only"),
            FALLBACK_WORKER_SLOW => {
                Some("the neural worker could not keep up with real time (queue full) — using DSP only")
            }
            FALLBACK_UNDERRUN => {
                Some("the neural worker did not deliver audio in time — using DSP only")
            }
            _ => None,
        }
    }

    /// Last error reported by the worker, if any.
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|slot| slot.clone())
    }

    fn record_inference(&self, micros: u64) {
        let prev = self.avg_inference_us.load(Ordering::Relaxed);
        let next = if prev == 0 {
            micros
        } else {
            (prev * 7 + micros) / 8
        };
        self.avg_inference_us.store(next, Ordering::Relaxed);
    }

    fn set_error(&self, message: String) {
        if let Ok(mut slot) = self.error.lock() {
            *slot = Some(message);
        }
    }

    fn set_fallback(&self, code: u8) {
        let _ = self.fallback_code.compare_exchange(
            FALLBACK_NONE,
            code,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        self.fallback.store(true, Ordering::Relaxed);
    }
}

/// Streaming neural stage. Cheap operations for the audio callback:
/// [`NeuralStream::process_block`] only pushes/pops from lock-free ring buffers.
/// The actual model runs on a dedicated worker thread.
pub struct NeuralStream {
    manifest: ModelManifest,
    backend_name: String,
    engine_rate: u32,
    frame_samples: usize,
    to_worker: HeapProd<f32>,
    from_worker: HeapCons<f32>,
    stats: Arc<NeuralStats>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    /// Estimated initial latency added by the output cushion before the first
    /// real frame, in milliseconds (reported before adaptive changes start).
    prefill_ms: f32,
    /// Fixed latency added by the streaming stage itself beyond frame + prefill
    /// (e.g. the RVC overlap-add lookahead), in milliseconds.
    extra_latency_ms: f32,
    /// Set once a full output block has been received (end of startup fill).
    started_output: bool,
    /// Consecutive post-startup blocks with missing output.
    bad_streak: u32,
    /// Output samples missing while the pipeline is still starting.
    startup_underrun_samples: u64,
    /// True when the adaptive cushion is active (spawned with a prefill
    /// cushion). The worker lowers/raises `cushion_target`; the callback
    /// follows it by skipping audio or inserting faded silence.
    adaptive_cushion: bool,
    /// Target cushion in samples, written by the worker thread.
    cushion_target: Arc<AtomicU32>,
    /// Cushion currently applied in the output ring (callback-owned, samples).
    /// Logical fill maintained by the callback: lowered by skipped audio,
    /// raised by inserted silence, and raised by the duration of any underrun
    /// (the gap the dropout adds to the stream) so the latency stays truthful.
    cushion_samples: usize,
    /// Preallocated scratch for crossfading skipped samples (callback-owned).
    fade_buf: Vec<f32>,
    /// State of a contiguous silence insertion (callback-owned).
    raise_phase: CushionRaise,
    /// Progress (samples) inside the current fade-out/fade-in.
    raise_fade_pos: usize,
    /// Silence samples still to emit for the active raise.
    raise_silence_left: usize,
    /// Samples waited while lowering was postponed for non-quiet audio.
    skip_wait_samples: usize,
    /// Test hook that pauses the worker controller (callback unit tests drive
    /// the target directly).
    #[cfg(test)]
    controller_locked: Arc<AtomicBool>,
}

impl NeuralStream {
    /// Loads the model from `model_dir` and spawns its worker thread.
    /// Fails if the manifest/model is invalid or the model's declared sample
    /// rate does not match `engine_rate`.
    pub fn spawn_from_dir(model_dir: &Path, engine_rate: u32) -> Result<Self, NeuralError> {
        Self::spawn_from_dir_with_backend(model_dir, engine_rate, None)
    }

    /// Same as [`Self::spawn_from_dir`], optionally overriding the backend
    /// declared in the manifest (`Some("tract")`, `Some("ort-cpu")`,
    /// `Some("directml")`, `Some("auto")`).
    pub fn spawn_from_dir_with_backend(
        model_dir: &Path,
        engine_rate: u32,
        backend_override: Option<&str>,
    ) -> Result<Self, NeuralError> {
        let mut model = LoadedModel::load_with_backend(model_dir, backend_override)?;
        if model.manifest.sample_rate != 0 && model.manifest.sample_rate != engine_rate {
            return Err(NeuralError::new(format!(
                "model \"{}\" requires {} Hz, but capture runs at {} Hz",
                model.manifest.name, model.manifest.sample_rate, engine_rate
            )));
        }
        let manifest = model.manifest.clone();
        let backend_name = model.backend_name().to_string();
        Self::spawn_with(
            manifest,
            engine_rate,
            backend_name,
            0,
            move |frame, _stats| model.infer(frame),
        )
    }

    /// Spawns a generic streaming processor on the same worker/ring-buffer
    /// machinery: the worker gathers `frame_samples` samples from the audio
    /// callback, runs `processor(frame, stats)` in place and sends the frame
    /// back to the audio callback. `latency_ms()` is `frame_samples / rate`.
    pub fn spawn_processor<F>(
        name: String,
        backend_name: String,
        engine_rate: u32,
        frame_samples: usize,
        processor: F,
    ) -> Result<Self, NeuralError>
    where
        F: FnMut(&mut [f32], &NeuralStats) -> Result<(), NeuralError> + Send + 'static,
    {
        Self::spawn_processor_with_prefill(
            name,
            backend_name,
            engine_rate,
            frame_samples,
            0,
            processor,
        )
    }

    /// Like [`Self::spawn_processor`], but emits `prefill_samples` of silence
    /// immediately before the first processed frame. That gives the output
    /// ring a safety cushion (the measured `prefill_samples / rate` is added
    /// to [`Self::latency_ms`]) so inference-time jitter between chunks does
    /// not starve the audio callback.
    pub fn spawn_processor_with_prefill<F>(
        name: String,
        backend_name: String,
        engine_rate: u32,
        frame_samples: usize,
        prefill_samples: usize,
        processor: F,
    ) -> Result<Self, NeuralError>
    where
        F: FnMut(&mut [f32], &NeuralStats) -> Result<(), NeuralError> + Send + 'static,
    {
        if frame_samples == 0 {
            return Err(NeuralError::new("frame_samples must not be zero"));
        }
        let manifest = ModelManifest {
            name,
            sample_rate: engine_rate.max(1),
            frame_samples,
            ..Default::default()
        };
        Self::spawn_with(
            manifest,
            engine_rate,
            backend_name,
            prefill_samples,
            processor,
        )
    }

    fn spawn_with<F>(
        manifest: ModelManifest,
        engine_rate: u32,
        backend_name: String,
        prefill_samples: usize,
        mut worker_body: F,
    ) -> Result<Self, NeuralError>
    where
        F: FnMut(&mut [f32], &NeuralStats) -> Result<(), NeuralError> + Send + 'static,
    {
        let frame_samples = manifest.frame_samples;
        let frame_ms = frame_samples as f32 * 1000.0 / engine_rate.max(1) as f32;
        let prefill_ms = prefill_samples as f32 * 1000.0 / engine_rate.max(1) as f32;
        let adaptive_cushion = prefill_samples > 0;
        let cushion_target = Arc::new(AtomicU32::new(prefill_samples as u32));
        let worker_target = Arc::clone(&cushion_target);
        #[cfg(test)]
        let controller_locked = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let worker_controller_locked = Arc::clone(&controller_locked);
        let capacity = frame_samples * RING_FRAMES;

        let input_ring = HeapRb::<f32>::new(capacity);
        let (to_worker, mut from_audio) = input_ring.split();
        let output_ring = HeapRb::<f32>::new(capacity);
        let (mut to_audio, from_worker) = output_ring.split();

        let stats = Arc::new(NeuralStats::default());
        stats.publish_latency(frame_ms + prefill_ms, prefill_ms);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stats = stats.clone();
        let worker_stop = stop.clone();

        let worker = std::thread::Builder::new()
            .name("vc-neural".to_string())
            .spawn(move || {
                let mut frame = vec![0.0_f32; frame_samples];
                let prefill = vec![0.0_f32; prefill_samples];
                let mut first_output = true;
                let mut controller = CushionController::with_start(prefill_ms.round() as u32);
                let mut last_underrun = 0u64;
                let mut stored_target = prefill_samples as u32;
                let controller_active = || {
                    #[cfg(test)]
                    {
                        !worker_controller_locked.load(Ordering::Relaxed)
                    }
                    #[cfg(not(test))]
                    {
                        true
                    }
                };
                while !worker_stop.load(Ordering::Relaxed) {
                    // Gather one full frame from the audio callback.
                    let mut filled = 0;
                    while filled < frame_samples && !worker_stop.load(Ordering::Relaxed) {
                        filled += from_audio.pop_slice(&mut frame[filled..]);
                        if filled < frame_samples {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                    if worker_stop.load(Ordering::Relaxed) {
                        break;
                    }

                    let start = Instant::now();
                    match worker_body(&mut frame, &worker_stats) {
                        Ok(()) => {
                            let elapsed = start.elapsed();
                            worker_stats.record_inference(elapsed.as_micros() as u64);
                            if adaptive_cushion && controller_active() {
                                // Adaptive cushion: feed the real inference time
                                // and whether the callback reported an underrun
                                // since the previous frame.
                                let underrun_total = worker_stats.underrun_samples();
                                let underrun = underrun_total > last_underrun;
                                last_underrun = underrun_total;
                                let update = controller.observe(
                                    elapsed.as_secs_f32() * 1000.0,
                                    underrun,
                                    frame_ms,
                                );
                                let target =
                                    (engine_rate as u64 * update.cushion_ms as u64 / 1000) as u32;
                                if target != stored_target {
                                    stored_target = target;
                                    worker_target.store(target, Ordering::Relaxed);
                                }
                            }
                            if first_output && !prefill.is_empty() {
                                // Safety cushion: silence played before the first
                                // real frame, so later inference jitter does not
                                // starve the output.
                                let mut pushed_prefill = 0;
                                while pushed_prefill < prefill.len()
                                    && !worker_stop.load(Ordering::Relaxed)
                                {
                                    pushed_prefill +=
                                        to_audio.push_slice(&prefill[pushed_prefill..]);
                                    if pushed_prefill < prefill.len() {
                                        std::thread::sleep(Duration::from_millis(1));
                                    }
                                }
                            }
                            first_output = false;
                            let mut pushed = 0;
                            while pushed < frame_samples && !worker_stop.load(Ordering::Relaxed) {
                                pushed += to_audio.push_slice(&frame[pushed..]);
                                if pushed < frame_samples {
                                    std::thread::sleep(Duration::from_millis(1));
                                }
                            }
                            worker_stats
                                .frames_processed
                                .fetch_add(1, Ordering::Relaxed);
                        }
                        Err(err) => {
                            worker_stats.set_error(err.to_string());
                            worker_stats.set_fallback(FALLBACK_WORKER_ERROR);
                            break;
                        }
                    }
                }
            })
            .map_err(|err| NeuralError::new(format!("failed to spawn the neural worker: {err}")))?;

        Ok(Self {
            manifest,
            backend_name,
            engine_rate,
            frame_samples,
            to_worker,
            from_worker,
            stats,
            stop,
            worker: Some(worker),
            prefill_ms,
            extra_latency_ms: 0.0,
            started_output: false,
            bad_streak: 0,
            startup_underrun_samples: 0,
            adaptive_cushion,
            cushion_target,
            cushion_samples: prefill_samples,
            fade_buf: vec![
                0.0;
                ((engine_rate as usize * CUSHION_FADE_MS as usize / 1000).max(1))
                    .min(frame_samples.max(1))
            ],
            raise_phase: CushionRaise::Idle,
            raise_fade_pos: 0,
            raise_silence_left: 0,
            skip_wait_samples: 0,
            #[cfg(test)]
            controller_locked,
        })
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    /// Runtime actually used by this stream (`"DirectML (GPU)"`,
    /// `"ONNX Runtime (CPU)"` or `"tract (CPU)"`).
    pub fn backend_name(&self) -> &str {
        &self.backend_name
    }

    pub fn stats(&self) -> &Arc<NeuralStats> {
        &self.stats
    }

    /// Adds a fixed extra latency (ms) to [`Self::latency_ms`], for stages
    /// whose lookahead is not part of the frame or the prefill cushion (such
    /// as the RVC overlap-add lookahead).
    pub fn set_extra_latency_ms(&mut self, ms: f32) {
        self.extra_latency_ms = ms.max(0.0);
        self.publish_latency();
    }

    fn publish_latency(&self) {
        let frame_ms = self.manifest.latency_ms_at(self.engine_rate);
        let cushion_ms = self.cushion_samples as f32 * 1000.0 / self.engine_rate.max(1) as f32;
        self.stats
            .publish_latency(frame_ms + cushion_ms + self.extra_latency_ms, cushion_ms);
    }

    /// Estimated latency added by the neural stage (frame collection + the
    /// cushion currently applied + fixed extras), in ms. Follows the adaptive
    /// cushion live.
    pub fn latency_ms(&self) -> f32 {
        self.stats.latency_ms().unwrap_or(
            self.manifest.latency_ms_at(self.engine_rate) + self.prefill_ms + self.extra_latency_ms,
        )
    }

    /// Pops audio for a raise phase; if the ring is short the remainder is
    /// zero-filled and counted as an underrun (rare: the ring grows while
    /// silence is inserted).
    fn pop_audio_or_zero(&mut self, dst: &mut [f32]) {
        let got = self.from_worker.pop_slice(dst);
        if got < dst.len() {
            let missing = dst.len() - got;
            dst[got..].fill(0.0);
            if self.started_output {
                self.stats
                    .underrun_samples
                    .fetch_add(missing as u64, Ordering::Relaxed);
                self.cushion_samples += missing;
                self.publish_latency();
                self.bad_streak += 1;
                if self.bad_streak >= 8 {
                    self.stats.set_fallback(FALLBACK_UNDERRUN);
                }
            }
        }
    }

    /// Raises the cushion with ONE contiguous silence gap: fade the audio out
    /// once, output silence across as many callbacks as needed (popping
    /// nothing, so the ring keeps the difference), then fade the audio in
    /// once. Returns true when the block was filled by this state machine.
    fn run_cushion_raise(&mut self, block: &mut [f32]) -> bool {
        let n = block.len();
        if self.raise_phase == CushionRaise::Idle {
            let target = self.cushion_target.load(Ordering::Relaxed) as usize;
            if target <= self.cushion_samples {
                return false;
            }
            // Only adjust on a healthy ring so an underrun is never made worse.
            if self.from_worker.occupied_len() < n {
                return false;
            }
            self.raise_silence_left = target - self.cushion_samples;
            self.raise_phase = CushionRaise::FadeOut;
            self.raise_fade_pos = 0;
            self.skip_wait_samples = 0;
        }
        let fade_len = self.fade_buf.len();
        let mut pos = 0usize;
        while pos < n {
            match self.raise_phase {
                CushionRaise::FadeOut => {
                    let take = (n - pos).min(fade_len.saturating_sub(self.raise_fade_pos));
                    if take == 0 {
                        self.raise_phase = CushionRaise::Silent;
                        continue;
                    }
                    let dst = &mut block[pos..pos + take];
                    self.pop_audio_or_zero(dst);
                    for (k, sample) in dst.iter_mut().enumerate() {
                        let p = self.raise_fade_pos + k;
                        let w = (std::f32::consts::FRAC_PI_2 * (p as f32 + 0.5)
                            / fade_len.max(1) as f32)
                            .cos();
                        *sample *= w;
                    }
                    self.raise_fade_pos += take;
                    pos += take;
                    if self.raise_fade_pos >= fade_len {
                        self.raise_fade_pos = 0;
                        self.raise_phase = if self.raise_silence_left > 0 {
                            CushionRaise::Silent
                        } else {
                            CushionRaise::FadeIn
                        };
                    }
                }
                CushionRaise::Silent => {
                    let take = (n - pos).min(self.raise_silence_left);
                    block[pos..pos + take].fill(0.0);
                    pos += take;
                    self.raise_silence_left -= take;
                    self.cushion_samples += take;
                    self.publish_latency();
                    if self.raise_silence_left == 0 {
                        self.raise_phase = CushionRaise::FadeIn;
                        self.raise_fade_pos = 0;
                    }
                }
                CushionRaise::FadeIn => {
                    let take = (n - pos).min(fade_len.saturating_sub(self.raise_fade_pos));
                    if take == 0 {
                        self.raise_phase = CushionRaise::Idle;
                        continue;
                    }
                    let dst = &mut block[pos..pos + take];
                    self.pop_audio_or_zero(dst);
                    for (k, sample) in dst.iter_mut().enumerate() {
                        let p = self.raise_fade_pos + k;
                        let w = (std::f32::consts::FRAC_PI_2 * (p as f32 + 0.5)
                            / fade_len.max(1) as f32)
                            .sin();
                        *sample *= w;
                    }
                    self.raise_fade_pos += take;
                    pos += take;
                    if self.raise_fade_pos >= fade_len {
                        self.raise_phase = CushionRaise::Idle;
                        self.raise_fade_pos = 0;
                    }
                }
                CushionRaise::Idle => {
                    let dst = &mut block[pos..];
                    self.pop_audio_or_zero(dst);
                    pos = n;
                }
            }
        }
        true
    }

    /// Peeks (without popping) at the next `count` ring samples and returns
    /// true when their RMS is below -45 dBFS.
    fn peek_is_quiet(&self, count: usize) -> bool {
        let (left, right) = self.from_worker.as_slices();
        let total = count.min(left.len() + right.len());
        if total == 0 {
            return true;
        }
        let mut remaining = total;
        let mut sum = 0.0_f64;
        for slice in [left, right] {
            let take = remaining.min(slice.len());
            for &sample in &slice[..take] {
                sum += sample as f64 * sample as f64;
            }
            remaining -= take;
            if remaining == 0 {
                break;
            }
        }
        (sum / total as f64).sqrt() < QUIET_SKIP_RMS as f64
    }

    /// Pops `block.len()` samples, first skipping up to `wanted_skip` samples
    /// (lowering the cushion) with a short crossfade between the audio that
    /// would have played and the audio after the skipped part.
    fn pop_with_cushion_skip(&mut self, block: &mut [f32], wanted_skip: usize) -> usize {
        let n = block.len();
        let available = self.from_worker.occupied_len();
        let skip = wanted_skip.min(available.saturating_sub(n));
        if skip == 0 {
            return self.from_worker.pop_slice(block);
        }
        let fade = self.fade_buf.len().min(n).min(skip);
        let old = self.from_worker.pop_slice(&mut self.fade_buf[..fade]);
        debug_assert_eq!(old, fade);
        self.from_worker.skip(skip - fade);
        let popped = self.from_worker.pop_slice(block);
        for i in 0..fade.min(popped) {
            let w = 0.5 - 0.5 * (std::f32::consts::PI * (i as f32 + 0.5) / fade as f32).cos();
            block[i] = self.fade_buf[i] * (1.0 - w) + block[i] * w;
        }
        self.cushion_samples = self.cushion_samples.saturating_sub(skip);
        self.publish_latency();
        popped
    }

    /// Audio-callback processing. Pushes the DSP-processed block into the
    /// worker queue and replaces it with converted audio when available.
    ///
    /// - While the worker is filling the first frame, the missing samples are
    ///   emitted as silence (startup latency).
    /// - If the worker cannot keep up or fails, the neural stage switches to
    ///   fallback mode: the block is left **untouched** (i.e. stays as the DSP
    ///   output) and all following blocks bypass the neural stage immediately.
    pub fn process_block(&mut self, block: &mut [f32]) {
        if block.is_empty() || self.stats.is_fallback() {
            return;
        }

        let pushed = self.to_worker.push_slice(block);
        if pushed < block.len() {
            // Input ring is full: the worker is not draining it in real time.
            self.stats.set_fallback(FALLBACK_WORKER_SLOW);
            return;
        }

        if self.adaptive_cushion {
            let target = self.cushion_target.load(Ordering::Relaxed) as usize;
            if (self.raise_phase != CushionRaise::Idle || target > self.cushion_samples)
                && self.run_cushion_raise(block)
            {
                self.started_output = true;
                self.bad_streak = 0;
                return;
            }
            if target < self.cushion_samples {
                let n = block.len();
                let skip = self.cushion_samples - target;
                let available = self.from_worker.occupied_len();
                let effective_skip = skip.min(available.saturating_sub(n));
                let fade = self.fade_buf.len().min(n).min(effective_skip);
                let quiet = self.peek_is_quiet(effective_skip + fade);
                let force_after = self.engine_rate as usize * SKIP_FORCE_AFTER_MS / 1000;
                if quiet || self.skip_wait_samples >= force_after {
                    self.skip_wait_samples = 0;
                    let popped = self.pop_with_cushion_skip(block, skip);
                    return self.finish_block(block, popped);
                }
                // Loud audio: wait and retry at the next callback. After 10 s
                // of waiting the skip is done anyway with the crossfade.
                self.skip_wait_samples = self.skip_wait_samples.saturating_add(n);
            } else {
                self.skip_wait_samples = 0;
            }
            let popped = self.from_worker.pop_slice(block);
            return self.finish_block(block, popped);
        }
        let popped = self.from_worker.pop_slice(block);
        self.finish_block(block, popped)
    }

    fn finish_block(&mut self, block: &mut [f32], popped: usize) {
        let n = block.len();
        if popped == n {
            self.started_output = true;
            self.bad_streak = 0;
            return;
        }

        let missing = n - popped;
        if self.started_output {
            self.stats
                .underrun_samples
                .fetch_add(missing as u64, Ordering::Relaxed);
            if self.adaptive_cushion {
                // The missing samples played as silence extend the stream:
                // the real cushion grows by the same amount (the worker's
                // catch-up delivery restores the ring), so bookkeeping and the
                // latency shown follow the real buffer.
                self.cushion_samples += missing;
                self.publish_latency();
            }
            self.bad_streak += 1;
            if self.bad_streak >= 8 {
                self.stats.set_fallback(FALLBACK_UNDERRUN);
            }
        } else {
            // Startup fill: one frame of latency is expected. If the worker is
            // still silent after several frames worth of samples, it is stuck.
            self.startup_underrun_samples += missing as u64;
            if self.startup_underrun_samples > (self.frame_samples * RING_FRAMES) as u64 {
                self.stats.set_fallback(FALLBACK_UNDERRUN);
            }
        }
        block[popped..].fill(0.0);
    }
}

impl Drop for NeuralStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_models_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vc-neural-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn sine_frame(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| 0.3 * (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin())
            .collect()
    }

    fn test_manifest() -> ModelManifest {
        ModelManifest {
            name: "Test".to_string(),
            license: "MIT".to_string(),
            consent: "synthetic test".to_string(),
            frame_samples: 480,
            ..Default::default()
        }
    }

    #[test]
    fn bundled_demo_manifest_is_valid() {
        let manifest: ModelManifest = serde_json::from_str(DEMO_MANIFEST_JSON).unwrap();
        manifest.validate().unwrap();
        assert_eq!(manifest.frame_samples, 480);
        assert_eq!(manifest.sample_rate, 0);
        assert!(!manifest.license.is_empty());
        assert!(!manifest.consent.is_empty());
    }

    #[test]
    fn manifest_validation_requires_license_and_consent() {
        let mut manifest = ModelManifest {
            name: "Model".to_string(),
            ..Default::default()
        };
        assert!(manifest.validate().is_err(), "validation must fail without a license");
        manifest.license = "MIT".to_string();
        assert!(manifest.validate().is_err(), "validation must fail without consent");
        manifest.consent = "own voice".to_string();
        assert!(manifest.validate().is_ok());

        manifest.model_file = "../outside.onnx".to_string();
        assert!(manifest.validate().is_err());
        manifest.model_file = "model.onnx".to_string();
        manifest.frame_samples = 0;
        assert!(manifest.validate().is_err());
        manifest.frame_samples = 480;
        manifest.sample_rate = 123;
        assert!(manifest.validate().is_err());
        manifest.sample_rate = 0;
        manifest.backend = "magic-gpu".to_string();
        assert!(manifest.validate().is_err());
        manifest.backend = "auto".to_string();
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn demo_model_loads_runs_and_keeps_energy_reasonable() {
        let dir = temp_models_dir("load");
        let demo = ensure_demo_model(&dir).unwrap();
        let mut model = LoadedModel::load_with_backend(&demo, Some("tract")).unwrap();
        assert_eq!(model.frame_samples(), 480);
        assert_eq!(model.manifest().name, "Demo — Neural Filter");
        assert_eq!(model.backend_name(), "tract (CPU)");

        let input = sine_frame(480);
        let mut output = input.clone();
        model.infer(&mut output).unwrap();

        assert!(output.iter().all(|sample| sample.is_finite()));
        let mean_abs_diff = input
            .iter()
            .zip(&output)
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / input.len() as f32;
        assert!(
            mean_abs_diff > 1e-4,
            "the network is residual but must not be the identity (mean diff {mean_abs_diff})"
        );
        let rms = |values: &[f32]| {
            (values.iter().map(|v| v * v).sum::<f32>() / values.len() as f32).sqrt()
        };
        let ratio = rms(&output) / rms(&input);
        assert!(
            (0.2..2.0).contains(&ratio),
            "output energy out of the expected range: ratio {ratio}"
        );

        let mut wrong_length = vec![0.0_f32; 100];
        assert!(model.infer(&mut wrong_length).is_err());

        // The model is deterministic.
        let mut again = input.clone();
        model.infer(&mut again).unwrap();
        assert_eq!(again, output);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_corrupt_model_files_are_rejected() {
        let dir = temp_models_dir("broken");
        let demo = ensure_demo_model(&dir).unwrap();

        // Valid manifest, missing ONNX.
        std::fs::remove_file(demo.join("model.onnx")).unwrap();
        assert!(LoadedModel::load(&demo).is_err());

        // Corrupt ONNX.
        std::fs::write(demo.join("model.onnx"), b"this is not an onnx").unwrap();
        assert!(LoadedModel::load(&demo).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sample_rate_mismatch_is_rejected_by_spawn() {
        let dir = temp_models_dir("rate");
        let demo = ensure_demo_model(&dir).unwrap();

        // Rewrites the manifest to require 16 kHz for the demo model.
        let mut manifest: ModelManifest = serde_json::from_str(DEMO_MANIFEST_JSON).unwrap();
        manifest.sample_rate = 16_000;
        std::fs::write(
            demo.join(MANIFEST_FILE),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let err = match NeuralStream::spawn_from_dir(&demo, 48_000) {
            Ok(_) => panic!("incompatible sample rate should fail"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("16000"), "unexpected error: {err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_finds_demo_and_ignores_invalid_folders() {
        let dir = temp_models_dir("discover");
        ensure_demo_model(&dir).unwrap();

        // Invalid folder (no model.json) and folder with an invalid manifest.
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::create_dir_all(dir.join("invalid")).unwrap();
        std::fs::write(dir.join("invalid").join(MANIFEST_FILE), "{ empty }").unwrap();

        // Valid copy of a second model (same demo ONNX, different id).
        let copy = dir.join("my-model");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::copy(dir.join("demo").join("model.onnx"), copy.join("model.onnx")).unwrap();
        let mut manifest: ModelManifest = serde_json::from_str(DEMO_MANIFEST_JSON).unwrap();
        manifest.name = "My model".to_string();
        std::fs::write(
            copy.join(MANIFEST_FILE),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let entries = discover_models(&dir);
        let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["demo", "my-model"]);
        assert_eq!(entries[1].manifest.name, "My model");

        // A missing folder does not panic.
        assert!(discover_models(&dir.join("does-not-exist")).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn neural_stream_roundtrips_demo_frames() {
        let dir = temp_models_dir("stream");
        let demo = ensure_demo_model(&dir).unwrap();

        let frame = sine_frame(480);

        // Reference (tract) and ONNX Runtime CPU must agree.
        let mut expected = frame.clone();
        let mut tract_model = LoadedModel::load_with_backend(&demo, Some("tract")).unwrap();
        tract_model.infer(&mut expected).unwrap();

        let mut ort_model = LoadedModel::load_with_backend(&demo, Some("ort-cpu")).unwrap();
        assert_eq!(ort_model.backend_name(), "ONNX Runtime (CPU)");
        let mut ort_out = frame.clone();
        ort_model.infer(&mut ort_out).unwrap();
        let max_diff = expected
            .iter()
            .zip(&ort_out)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-3,
            "ONNX Runtime CPU should match tract (max diff {max_diff})"
        );

        let mut stream =
            NeuralStream::spawn_from_dir_with_backend(&demo, 48_000, Some("ort-cpu")).unwrap();
        assert_eq!(stream.backend_name(), "ONNX Runtime (CPU)");
        assert!((stream.latency_ms() - 10.0).abs() < 0.01);
        stream.set_extra_latency_ms(40.0);
        assert!((stream.latency_ms() - 50.0).abs() < 0.01);

        let mut first = frame.clone();
        stream.process_block(&mut first); // sends the frame to the worker
        std::thread::sleep(Duration::from_millis(60));
        let mut second = vec![0.0_f32; 480];
        stream.process_block(&mut second); // should receive the first frame's output

        let concatenated: Vec<f32> = first.iter().chain(second.iter()).copied().collect();
        let matched = concatenated.as_chunks::<480>().0.iter().any(|chunk| {
            chunk
                .iter()
                .zip(&expected)
                .all(|(a, b)| (a - b).abs() < 1e-4)
        });
        assert!(
            matched,
            "the worker output should contain the frame converted by the model"
        );
        assert!(
            !stream.stats().is_fallback(),
            "should not fall back"
        );
        assert!(stream.stats().frames_processed() >= 1);
        assert!(stream.stats().avg_inference_ms().is_some());
        assert_eq!(stream.stats().underrun_samples(), 0);

        drop(stream);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_error_triggers_automatic_dsp_fallback() {
        let mut stream = NeuralStream::spawn_with(
            test_manifest(),
            48_000,
            "test".to_string(),
            0,
            |_frame, _stats| Err(NeuralError::new("intentional failure")),
        )
        .unwrap();

        // Feeds one frame so the worker tries to infer and fails.
        let mut feed = vec![0.05_f32; 480];
        stream.process_block(&mut feed);

        let deadline = Instant::now() + Duration::from_secs(2);
        while !stream.stats().is_fallback() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            stream.stats().is_fallback(),
            "fallback should have been activated"
        );
        assert!(
            stream
                .stats()
                .fallback_reason()
                .unwrap_or_default()
                .contains("error")
        );
        assert!(
            stream
                .stats()
                .error()
                .unwrap_or_default()
                .contains("intentional failure")
        );

        // After fallback the block must come out intact (DSP output).
        let original = vec![0.25_f32; 480];
        let mut block = original.clone();
        stream.process_block(&mut block);
        assert_eq!(block, original);
    }

    #[test]
    fn stalled_worker_falls_back_on_underrun() {
        let mut stream = NeuralStream::spawn_with(
            test_manifest(),
            48_000,
            "test".to_string(),
            0,
            |_frame, _stats| {
                std::thread::sleep(Duration::from_millis(150));
                Ok::<(), NeuralError>(())
            },
        )
        .unwrap();

        let mut fell_back = false;
        for _ in 0..12 {
            let mut block = vec![0.1_f32; 480];
            stream.process_block(&mut block);
            if stream.stats().is_fallback() {
                fell_back = true;
                break;
            }
            // Gives the worker time to consume the input frame and get stuck
            // in slow inference without filling the input queue.
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            fell_back,
            "a stalled worker should trigger a fallback on underrun"
        );
        assert!(
            stream
                .stats()
                .fallback_reason()
                .unwrap_or_default()
                .contains("in time")
        );

        let original = vec![0.3_f32; 480];
        let mut block = original.clone();
        stream.process_block(&mut block);
        assert_eq!(
            block, original,
            "after fallback the block must stay with the DSP"
        );
    }

    #[test]
    fn slow_worker_falls_back_when_input_queue_overflows() {
        let mut stream = NeuralStream::spawn_with(
            test_manifest(),
            48_000,
            "test".to_string(),
            0,
            |_frame, _stats| {
                std::thread::sleep(Duration::from_millis(150));
                Ok::<(), NeuralError>(())
            },
        )
        .unwrap();

        // Blocks larger than one frame fill the input ring quickly.
        let mut fell_back = false;
        for _ in 0..10 {
            let mut block = vec![0.1_f32; 1024];
            stream.process_block(&mut block);
            if stream.stats().is_fallback() {
                fell_back = true;
                break;
            }
        }
        assert!(
            fell_back,
            "a slow worker should trigger a fallback because the queue is full"
        );
        // Depending on worker start-up timing, the slow worker is detected by
        // the input ring overflowing ("queue full") or by startup underruns
        // ("in time"); either reason is valid for this scenario.
        let reason = stream.stats().fallback_reason().unwrap_or_default();
        assert!(
            reason.contains("queue full") || reason.contains("in time"),
            "unexpected fallback reason: {reason}"
        );

        let original = vec![0.3_f32; 1024];
        let mut block = original.clone();
        stream.process_block(&mut block);
        assert_eq!(
            block, original,
            "after fallback the block must stay with the DSP"
        );
    }

    fn pass_through_stream(rate: u32, frame_ms: u32) -> NeuralStream {
        let frame = rate as usize * frame_ms as usize / 1000;
        let prefill = rate as usize * 80 / 1000;
        let stream = NeuralStream::spawn_processor_with_prefill(
            "pass-through".to_string(),
            "test".to_string(),
            rate,
            frame,
            prefill,
            |_frame, _stats| Ok(()),
        )
        .unwrap();
        // Drive the cushion target directly; the worker controller stays out.
        stream.controller_locked.store(true, Ordering::Relaxed);
        stream
    }

    #[derive(Clone, Copy)]
    struct Tone {
        rate: u32,
        block_n: usize,
        freq: f32,
        amp: f32,
    }

    fn feed_ticks(
        stream: &mut NeuralStream,
        tone: &Tone,
        input_index: &mut usize,
        output: &mut Vec<f32>,
        ticks: usize,
    ) {
        for _ in 0..ticks {
            let mut block: Vec<f32> = (0..tone.block_n)
                .map(|k| {
                    let i = *input_index + k;
                    tone.amp
                        * (std::f32::consts::TAU * tone.freq * i as f32 / tone.rate as f32).sin()
                })
                .collect();
            *input_index += tone.block_n;
            stream.process_block(&mut block);
            output.extend_from_slice(&block);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn cushion_raise_inserts_one_contiguous_silence_gap() {
        let rate = 48_000u32;
        let prefill = rate as usize * 80 / 1000;
        let block_n = 240usize; // 5 ms callbacks
        let freq = 173.0_f32;
        let tone = Tone {
            rate,
            block_n,
            freq,
            amp: 0.5,
        };
        let mut stream = pass_through_stream(rate, 100);
        assert!((stream.latency_ms() - 180.0).abs() < 0.1);
        let mut output = Vec::new();
        let mut input_index = 0usize;
        feed_ticks(&mut stream, &tone, &mut input_index, &mut output, 80);
        // Raise the cushion by 20 ms (80 -> 100 ms): one fade-out, one
        // contiguous silence gap of 20 ms = 960 samples, one fade-in.
        let target_up = (prefill + rate as usize * 20 / 1000) as u32;
        stream.cushion_target.store(target_up, Ordering::Relaxed);
        feed_ticks(&mut stream, &tone, &mut input_index, &mut output, 30);
        assert!(
            (stream.latency_ms() - 200.0).abs() < 1.0,
            "latency {}",
            stream.latency_ms()
        );
        assert!((stream.stats().cushion_ms() - 100.0).abs() < 1.0);
        assert_eq!(output.len(), input_index, "output length must match input");
        assert_eq!(stream.stats().underrun_samples(), 0);
        let max_step = output
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_step < 0.05,
            "largest step after raising the cushion: {max_step}"
        );
        // Exact zeros only come from inserted silence (fades are > 0). Skip
        // the startup silence before the first real sample.
        let first = output
            .iter()
            .position(|&sample| sample != 0.0)
            .expect("audio should start");
        let mut gaps = Vec::new();
        let mut start = None;
        for (i, &sample) in output.iter().enumerate().skip(first) {
            if sample == 0.0 {
                start.get_or_insert(i);
            } else if let Some(s) = start.take() {
                gaps.push((s, i - s));
            }
        }
        if let Some(s) = start {
            gaps.push((s, output.len() - s));
        }
        let gaps: Vec<_> = gaps.into_iter().filter(|(_, len)| *len >= 100).collect();
        assert_eq!(gaps.len(), 1, "expected exactly one silent gap: {gaps:?}");
        assert_eq!(gaps[0].1, 960, "silent gap length in samples");
    }

    #[test]
    fn adaptive_cushion_removes_quiet_audio_immediately() {
        let rate = 48_000u32;
        let prefill = rate as usize * 80 / 1000;
        let block_n = 240usize;
        let mut stream = pass_through_stream(rate, 100);
        let mut output = Vec::new();
        let mut input_index = 0usize;
        // Quiet sine (amplitude 0.003 -> RMS ~ -53 dBFS, below -45 dBFS).
        let tone = Tone {
            rate,
            block_n,
            freq: 173.0,
            amp: 0.003,
        };
        feed_ticks(&mut stream, &tone, &mut input_index, &mut output, 80);
        let target_down = (prefill - rate as usize * 30 / 1000) as u32;
        stream.cushion_target.store(target_down, Ordering::Relaxed);
        feed_ticks(&mut stream, &tone, &mut input_index, &mut output, 3);
        assert!(
            (stream.latency_ms() - 150.0).abs() < 1.0,
            "quiet audio should skip immediately; latency {}",
            stream.latency_ms()
        );
        assert!((stream.stats().cushion_ms() - 50.0).abs() < 1.0);
        assert_eq!(output.len(), input_index);
        assert_eq!(stream.stats().underrun_samples(), 0);
    }

    #[test]
    fn adaptive_cushion_waits_on_loud_audio_then_forces_after_10s() {
        let rate = 48_000u32;
        let prefill = rate as usize * 80 / 1000;
        let block_n = 240usize;
        let freq = 173.0_f32;
        let amp = 0.5_f32;
        let mut stream = pass_through_stream(rate, 100);
        let mut output = Vec::new();
        let mut input_index = 0usize;
        let tone = Tone {
            rate,
            block_n,
            freq,
            amp,
        };
        feed_ticks(&mut stream, &tone, &mut input_index, &mut output, 80);
        // Lower the cushion by one 5 ms step (80 -> 75 ms) over loud audio.
        let target_down = (prefill - rate as usize * 5 / 1000) as u32;
        stream.cushion_target.store(target_down, Ordering::Relaxed);
        let force_after = rate as usize * SKIP_FORCE_AFTER_MS / 1000;
        let declined_callbacks = force_after / block_n; // 2000 callbacks = 10 s
        // Feed paced callbacks (keep the ring near its real fill so the worker
        // keeps up without real-time sleeps) for exactly 10 s of waiting.
        for _ in 0..declined_callbacks {
            while stream.from_worker.occupied_len() < stream.cushion_samples + block_n {
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut block: Vec<f32> = (0..block_n)
                .map(|k| {
                    let i = input_index + k;
                    amp * (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin()
                })
                .collect();
            input_index += block_n;
            stream.process_block(&mut block);
            output.extend_from_slice(&block);
            assert_eq!(stream.stats().cushion_ms(), 80.0, "still waiting");
            assert_eq!(stream.stats().underrun_samples(), 0);
        }
        // The next callback has waited 10 s: skip anyway with the crossfade.
        while stream.from_worker.occupied_len() < stream.cushion_samples + block_n {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut block: Vec<f32> = (0..block_n)
            .map(|k| {
                let i = input_index + k;
                amp * (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin()
            })
            .collect();
        input_index += block_n;
        stream.process_block(&mut block);
        output.extend_from_slice(&block);
        assert!(
            (stream.latency_ms() - 175.0).abs() < 1.0,
            "forced skip should lower to 75 ms; latency {}",
            stream.latency_ms()
        );
        assert!((stream.stats().cushion_ms() - 75.0).abs() < 1.0);
        assert_eq!(output.len(), input_index, "output length must match input");
        assert_eq!(stream.stats().underrun_samples(), 0);
        let max_step = output
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_step < 0.06, "largest step after forced skip: {max_step}");
    }

    #[test]
    fn fallback_stats_are_sticky() {
        let stats = NeuralStats::default();
        assert!(!stats.is_fallback());
        assert!(stats.fallback_reason().is_none());
        stats.set_fallback(FALLBACK_WORKER_ERROR);
        stats.set_fallback(FALLBACK_WORKER_SLOW);
        assert!(stats.is_fallback());
        assert!(stats.fallback_reason().unwrap().contains("error"));
        assert!(stats.avg_inference_ms().is_none());
        stats.record_inference(1000);
        stats.record_inference(3000);
        assert!(stats.avg_inference_ms().unwrap() > 1.0);
    }
}
