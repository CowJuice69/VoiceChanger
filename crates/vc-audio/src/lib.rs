//! Audio I/O for VoiceChanger.
//!
//! Pipeline: capture (default input device) -> DSP chain -> lock-free ring
//! buffer -> monitor playback (default output device). The output callback
//! always drains the ring, even with monitoring off, so latency can be
//! measured without making sound.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use vc_dsp::{AtomicDspParams, DEFAULT_PITCH_WINDOW_MS, DspChain, DspParams};
use vc_neural::{NeuralStats, NeuralStream};

pub mod probe;
pub mod record;
mod trim;

pub use probe::{MicProbe, test_microphone};
pub use record::{RecordedFile, Recording, unique_recording_path};

/// Error raised while setting up or running the audio engine.
#[derive(Debug, Clone)]
pub struct AudioError(pub String);

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AudioError {}

/// Which stream reported a [`StreamError`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamSource {
    Capture,
    Playback,
}

/// Problem reported by the audio backend while the engine is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamError {
    pub source: StreamSource,
    pub message: String,
    /// `true` when the stream ended (e.g. the device was unplugged) and the
    /// engine must be stopped. `false` when it may still be running: Windows
    /// reports a change of the default device this way, but also a lost audio
    /// session, so callers should check [`SharedAudio::stream_progress`].
    pub fatal: bool,
}

/// State shared between the audio callbacks and the UI thread. All fields are
/// lock-free except `last_error`, which is only touched by error callbacks and
/// the UI (never by the real-time path).
pub struct SharedAudio {
    pub params: AtomicDspParams,
    pub monitor: AtomicBool,
    /// RNNoise background noise suppression before the neural stage (default on).
    pub noise_suppression: AtomicBool,
    latency_us: AtomicU64,
    input_dev_us: AtomicU64,
    output_dev_us: AtomicU64,
    xruns: AtomicU32,
    device_xruns: AtomicU32,
    input_peak_bits: AtomicU32,
    processed_blocks: AtomicU64,
    played_blocks: AtomicU64,
    /// True while a WAV recording session is active.
    pub(crate) recording: AtomicBool,
    /// Producer side of the recording ring buffer (audio thread -> writer).
    pub(crate) record_producer: Mutex<Option<ringbuf::HeapProd<f32>>>,
    pub(crate) record_overruns: AtomicU64,
    last_error: Mutex<Option<StreamError>>,
}

impl Default for SharedAudio {
    fn default() -> Self {
        Self {
            params: AtomicDspParams::default(),
            monitor: AtomicBool::new(false),
            noise_suppression: AtomicBool::new(true),
            latency_us: AtomicU64::new(0),
            input_dev_us: AtomicU64::new(0),
            output_dev_us: AtomicU64::new(0),
            xruns: AtomicU32::new(0),
            device_xruns: AtomicU32::new(0),
            input_peak_bits: AtomicU32::new(0),
            processed_blocks: AtomicU64::new(0),
            played_blocks: AtomicU64::new(0),
            recording: AtomicBool::new(false),
            record_producer: Mutex::new(None),
            record_overruns: AtomicU64::new(0),
            last_error: Mutex::new(None),
        }
    }
}

impl SharedAudio {
    /// Smoothed callback-to-callback latency in milliseconds, or `None` until
    /// the first block has gone through the pipeline.
    pub fn latency_ms(&self) -> Option<f32> {
        let us = self.latency_us.load(Ordering::Relaxed);
        (us > 0).then_some(us as f32 / 1000.0)
    }

    /// Count of dropped (ring full) or missing (ring empty) samples since the
    /// engine started.
    pub fn xruns(&self) -> u32 {
        self.xruns.load(Ordering::Relaxed)
    }

    /// Count of transient device-level buffer glitches (`ErrorKind::Xrun`)
    /// reported by the audio backend since the engine started. These are
    /// non-fatal: the stream keeps running and only a brief glitch may occur.
    pub fn device_xruns(&self) -> u32 {
        self.device_xruns.load(Ordering::Relaxed)
    }

    fn record_device_xrun(&self) {
        self.device_xruns.fetch_add(1, Ordering::Relaxed);
    }

    /// Number of input blocks processed since the engine started.
    pub fn processed_blocks(&self) -> u64 {
        self.processed_blocks.load(Ordering::Relaxed)
    }

    /// Blocks handled so far by the capture and playback callbacks. Both keep
    /// growing while the streams are alive.
    pub fn stream_progress(&self) -> (u64, u64) {
        (
            self.processed_blocks.load(Ordering::Relaxed),
            self.played_blocks.load(Ordering::Relaxed),
        )
    }

    /// Peak amplitude observed at the input (linear, 0..=1).
    pub fn input_peak(&self) -> f32 {
        f32::from_bits(self.input_peak_bits.load(Ordering::Relaxed))
    }

    /// Input device latency reported by the backend timestamps (capture ->
    /// callback), in milliseconds. `None` when the backend does not report it.
    pub fn input_device_latency_ms(&self) -> Option<f32> {
        let us = self.input_dev_us.load(Ordering::Relaxed);
        (us > 0).then_some(us as f32 / 1000.0)
    }

    /// Output device latency reported by the backend timestamps (callback ->
    /// predicted playback), in milliseconds. `None` when unknown.
    pub fn output_device_latency_ms(&self) -> Option<f32> {
        let us = self.output_dev_us.load(Ordering::Relaxed);
        (us > 0).then_some(us as f32 / 1000.0)
    }

    /// Clears per-run counters and errors; keeps parameters and the monitor flag.
    pub fn reset_stats(&self) {
        self.latency_us.store(0, Ordering::Relaxed);
        self.input_dev_us.store(0, Ordering::Relaxed);
        self.output_dev_us.store(0, Ordering::Relaxed);
        self.xruns.store(0, Ordering::Relaxed);
        self.device_xruns.store(0, Ordering::Relaxed);
        self.input_peak_bits.store(0, Ordering::Relaxed);
        self.processed_blocks.store(0, Ordering::Relaxed);
        self.played_blocks.store(0, Ordering::Relaxed);
        self.take_error();
    }

    /// True while a WAV recording session is active.
    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::Acquire)
    }

    /// Samples dropped because the recording ring buffer was full.
    pub fn record_overruns(&self) -> u64 {
        self.record_overruns.load(Ordering::Relaxed)
    }

    /// Pushes a processed mono block into the recording ring buffer when a
    /// recording is active. Called from the audio callback: never blocks
    /// (the mutex is only `try_lock`ed and the ring `try_push`-style).
    pub(crate) fn push_record_block(&self, samples: &[f32]) {
        if !self.recording.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut guard) = self.record_producer.try_lock()
            && let Some(producer) = guard.as_mut()
        {
            let pushed = producer.push_slice(samples);
            if pushed < samples.len() {
                self.record_overruns
                    .fetch_add((samples.len() - pushed) as u64, Ordering::Relaxed);
            }
        }
    }

    /// Records an error from a stream error callback for the UI.
    fn report_stream_error(&self, source: StreamSource, err: &cpal::Error) {
        let fatal = match err.kind() {
            // Transient glitch: the stream keeps running, so only count it.
            cpal::ErrorKind::Xrun => {
                self.record_device_xrun();
                return;
            }
            // Audio keeps flowing: rerouted stream, or no real-time priority.
            cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied => return,
            cpal::ErrorKind::StreamInvalidated => false,
            _ => true,
        };
        if let Ok(mut slot) = self.last_error.lock()
            // A later, milder report must not hide that a stream ended.
            && (fatal || !slot.as_ref().is_some_and(|last| last.fatal))
        {
            *slot = Some(StreamError {
                source,
                message: err.to_string(),
                fatal,
            });
        }
    }

    pub fn take_error(&self) -> Option<StreamError> {
        self.last_error.lock().ok().and_then(|mut slot| slot.take())
    }
}

/// Devices and formats actually opened by the engine.
#[derive(Clone, Debug)]
pub struct EngineInfo {
    pub input_name: String,
    pub output_name: String,
    pub input_rate: u32,
    pub output_rate: u32,
    pub input_channels: u16,
    pub output_channels: u16,
    pub input_format: String,
    pub output_format: String,
    pub pitch_window_ms: f32,
    /// Display name of the active neural model, if any.
    pub neural_name: Option<String>,
    /// Warning when a requested neural model could not be loaded (the engine
    /// still starts with the DSP-only path).
    pub neural_warning: Option<String>,
    /// Backend actually running the neural model (`"DirectML (GPU)"`,
    /// `"ONNX Runtime (CPU)"`, `"tract (CPU)"`), when active.
    pub neural_backend: Option<String>,
    /// Estimated latency added by the neural stage, in milliseconds.
    pub neural_latency_ms: Option<f32>,
}

/// Running audio engine. Dropping it stops both streams.
pub struct AudioEngine {
    _input: cpal::Stream,
    _output: cpal::Stream,
    pub info: EngineInfo,
    neural_stats: Option<Arc<NeuralStats>>,
    rvc_control: Option<vc_rvc::RvcStreamControl>,
}

impl AudioEngine {
    /// Runtime counters of the neural stage, when a model is active.
    pub fn neural_stats(&self) -> Option<&Arc<NeuralStats>> {
        self.neural_stats.as_ref()
    }

    /// Updates the RVC pitch transposition (semitones) live: the worker applies
    /// it from the next chunk, with no engine restart or model reload. No-op
    /// when the engine is not running an RVC voice.
    pub fn set_rvc_transpose(&self, semitones: f32) {
        if let Some(control) = &self.rvc_control {
            vc_rvc::set_transpose(&control.transpose, semitones);
        }
    }

    /// Updates the FAISS retrieval blend (`index_rate`, 0 disables retrieval)
    /// live: the worker applies it from the next chunk. No-op when the engine
    /// is not running an RVC voice (or the voice has no index).
    pub fn set_rvc_index_rate(&self, index_rate: f32) {
        if let Some(control) = &self.rvc_control {
            vc_rvc::set_index_rate(&control.index_rate, index_rate);
        }
    }

    /// Updates the RVC unvoiced-frame protection for index retrieval (official
    /// RVC `protect`, 0.5 = off; below 0.5 keeps unvoiced frames closer to the
    /// original ContentVec features) live from the next chunk. No-op when the
    /// engine is not running an RVC voice (or the voice has no index).
    pub fn set_rvc_protect(&self, protect: f32) {
        if let Some(control) = &self.rvc_control {
            vc_rvc::set_protect(&control.protect, protect);
        }
    }

    /// Updates the RVC RMS level matching mix rate (`rms_mix_rate`:
    /// 0 = output follows the input level, 1 = off) live from the next chunk.
    pub fn set_rvc_rms_mix_rate(&self, rate: f32) {
        if let Some(control) = &self.rvc_control {
            vc_rvc::set_rms_mix(&control.rms_mix, rate);
        }
    }

    /// Enables/disables the RVC input noise filter live from the next chunk.
    pub fn set_rvc_noise_filter(&self, enabled: bool) {
        if let Some(control) = &self.rvc_control {
            vc_rvc::set_noise_filter(&control.noise_filter, enabled);
        }
    }

    /// Turns automatic pitch matching on/off live from the next chunk. Any
    /// change starts a fresh estimate and clears the UI readout immediately.
    pub fn set_rvc_auto_pitch(&self, enabled: bool) {
        if let Some(control) = &self.rvc_control {
            let changed = vc_rvc::auto_pitch(&control.auto_pitch) != enabled;
            vc_rvc::set_auto_pitch(&control.auto_pitch, enabled);
            if changed {
                control.auto_pitch_status.clear();
            }
        }
    }

    /// Live automatic-pitch readout when an RVC voice is active:
    /// `(detected speaker f0 in Hz, automatic shift in semitones)`.
    pub fn rvc_auto_pitch_status(&self) -> Option<(Option<f32>, f32)> {
        self.rvc_control.as_ref().map(|control| {
            (
                control.auto_pitch_status.detected_f0_hz(),
                control.auto_pitch_status.shift_semitones(),
            )
        })
    }
}

/// Options for the real-time RVC voice stage.
#[derive(Clone, Debug)]
pub struct RvcEngineOptions {
    /// Voice pack folder (`rvc.json` + generator ONNX).
    pub model_dir: PathBuf,
    /// Shared base models folder (`contentvec_768.onnx`, `rmvpe.onnx`).
    pub shared_dir: PathBuf,
    /// Pitch transposition (`f0_up_key`) in semitones.
    pub transpose_semitones: f32,
    /// Chunk duration in milliseconds (streaming latency floor).
    pub chunk_ms: u32,
    /// FAISS retrieval blend for the optional `.index` (0 disables it).
    pub index_rate: f32,
    /// Unvoiced-frame protection for index retrieval (official RVC `protect`,
    /// 0..=0.5; 0.5 = off).
    pub protect: f32,
    /// RMS level matching mix rate (`rms_mix_rate`, 0 = follow input level,
    /// 1 = off).
    pub rms_mix_rate: f32,
    /// Enables the RVC input noise filter (100 Hz high-pass + 7.6 kHz low-pass).
    pub noise_filter: bool,
    /// Automatic pitch matching: shifts the speaker's median voiced f0
    /// towards the voice's `target_f0` (default 210 Hz); the manual transpose
    /// stays as an offset.
    pub auto_pitch: bool,
}

/// Options for opening the audio engine.
#[derive(Clone, Debug, Default)]
pub struct EngineOptions {
    /// Exact output device name to render to (e.g. the VB-CABLE playback
    /// endpoint "CABLE Input (VB-Audio Virtual Cable)"). `None` uses the system
    /// default output. When set but not found, the engine falls back to the
    /// default output; callers can compare [`EngineInfo::output_name`] with the
    /// requested name to detect that.
    pub output_device: Option<String>,
    /// Folder of the neural model to load (with `model.json` + ONNX file).
    /// `None` keeps the engine on the DSP-only path. If the model cannot be
    /// loaded the engine still starts with the DSP and reports why in
    /// [`EngineInfo::neural_warning`].
    pub neural_model: Option<PathBuf>,
    /// Optional real-time RVC voice stage. Takes precedence over
    /// `neural_model` when both are set. Loading failures also degrade to the
    /// DSP-only path with a warning in [`EngineInfo::neural_warning`].
    pub rvc: Option<RvcEngineOptions>,
}

/// Names of all playback devices currently visible to the audio backend.
pub fn output_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let mut names: Vec<String> = host
        .output_devices()
        .map(|devices| devices.map(|device| device.to_string()).collect())
        .unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

/// True when a recording device name looks like the VB-CABLE virtual
/// microphone end ("CABLE Output"). The engine never picks it as the capture
/// source by default, to avoid feeding its own output back into the pipeline.
pub fn is_virtual_cable_input(name: &str) -> bool {
    name.to_ascii_lowercase().contains("cable output")
}

/// Name of the system default output device, if available.
pub fn default_output_device_name() -> Option<String> {
    cpal::default_host()
        .default_output_device()
        .map(|device| device.to_string())
}

/// Names of all recording devices currently visible to the audio backend.
pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let mut names: Vec<String> = host
        .input_devices()
        .map(|devices| devices.map(|device| device.to_string()).collect())
        .unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

/// Picks the capture device: the system default microphone, but never the
/// VB-CABLE capture end ("CABLE Output"): after installing VB-Cable, Windows
/// may switch the default input to it and the engine would capture its own
/// output (silence or feedback loop).
pub(crate) fn pick_input_device(host: &cpal::Host) -> Result<cpal::Device, AudioError> {
    let default_input = host.default_input_device();
    match default_input {
        Some(device) if !is_virtual_cable_input(&device.to_string()) => Ok(device),
        fallback => {
            let real_input = host.input_devices().ok().and_then(|devices| {
                devices
                    .into_iter()
                    .find(|device| !is_virtual_cable_input(&device.to_string()))
            });
            real_input
                .or(fallback)
                .ok_or_else(|| AudioError("no input device (microphone) found".into()))
        }
    }
}

impl AudioEngine {
    /// Opens the default input and output devices and starts processing.
    pub fn start(shared: Arc<SharedAudio>) -> Result<Self, AudioError> {
        Self::start_with(shared, EngineOptions::default())
    }

    /// Opens the default input device and the chosen output device and starts
    /// processing.
    pub fn start_with(
        shared: Arc<SharedAudio>,
        options: EngineOptions,
    ) -> Result<Self, AudioError> {
        shared.reset_stats();

        let host = cpal::default_host();

        // Prefer the system default microphone, never the VB-CABLE capture
        // end ("CABLE Output") which would loop our own output back in.
        let input_device = pick_input_device(&host)?;

        let mut output_device = None;
        if let Some(name) = &options.output_device
            && let Ok(devices) = host.output_devices()
        {
            output_device = devices
                .into_iter()
                .find(|device| device.to_string() == *name);
        }
        let output_device = match output_device.or_else(|| host.default_output_device()) {
            Some(device) => device,
            None => {
                return Err(AudioError(
                    "no output device (speaker/headphones) found".into(),
                ));
            }
        };

        let input_supported = input_device
            .default_input_config()
            .map_err(|e| AudioError(format!("failed to query the input configuration: {e}")))?;
        let output_supported = output_device
            .default_output_config()
            .map_err(|e| AudioError(format!("failed to query the output configuration: {e}")))?;

        let input_format = input_supported.sample_format();
        let output_format = output_supported.sample_format();
        let input_config: StreamConfig = input_supported.config();
        let output_config: StreamConfig = output_supported.config();

        // Optional neural stage (RVC voice or fixed-frame model). Any failure
        // here degrades gracefully to the DSP-only path, with a warning the
        // caller can show.
        let mut neural_warning = None;
        let mut rvc_control: Option<vc_rvc::RvcStreamControl> = None;
        let neural = if let Some(rvc) = &options.rvc {
            let stream_options = vc_rvc::RvcStreamOptions {
                model_dir: rvc.model_dir.clone(),
                shared_dir: rvc.shared_dir.clone(),
                transpose_semitones: rvc.transpose_semitones,
                chunk_ms: rvc.chunk_ms,
                index_rate: rvc.index_rate,
                protect: rvc.protect,
                rms_mix_rate: rvc.rms_mix_rate,
                noise_filter: rvc.noise_filter,
                auto_pitch: rvc.auto_pitch,
            };
            match vc_rvc::spawn_rvc_stream(&stream_options, input_config.sample_rate) {
                Ok((stream, control)) => {
                    rvc_control = Some(control);
                    Some(stream)
                }
                Err(err) => {
                    neural_warning = Some(format!("RVC voice unavailable: {err}. Using DSP only."));
                    None
                }
            }
        } else {
            match &options.neural_model {
                Some(dir) => match NeuralStream::spawn_from_dir(dir, input_config.sample_rate) {
                    Ok(stream) => Some(stream),
                    Err(err) => {
                        neural_warning =
                            Some(format!("Neural model unavailable: {err}. Using DSP only."));
                        None
                    }
                },
                None => None,
            }
        };
        let neural_name = neural.as_ref().map(|s| s.manifest().name.clone());
        let neural_backend = neural.as_ref().map(|s| s.backend_name().to_string());
        let neural_latency_ms = neural.as_ref().map(|s| s.latency_ms());
        let neural_stats = neural.as_ref().map(|s| s.stats().clone());

        let info = EngineInfo {
            input_name: input_device.to_string(),
            output_name: output_device.to_string(),
            input_rate: input_config.sample_rate,
            output_rate: output_config.sample_rate,
            input_channels: input_config.channels,
            output_channels: output_config.channels,
            input_format: format!("{input_format:?}"),
            output_format: format!("{output_format:?}"),
            pitch_window_ms: DEFAULT_PITCH_WINDOW_MS,
            neural_name,
            neural_warning,
            neural_backend,
            neural_latency_ms,
        };

        let epoch = Instant::now();

        macro_rules! build {
            ($input_type:ty, $output_type:ty) => {
                run_typed::<$input_type, $output_type>(
                    &input_device,
                    &output_device,
                    &input_config,
                    &output_config,
                    shared.clone(),
                    epoch,
                    neural,
                )
            };
        }

        let (input_stream, output_stream) = match (input_format, output_format) {
            (SampleFormat::F32, SampleFormat::F32) => build!(f32, f32),
            (SampleFormat::F32, SampleFormat::I16) => build!(f32, i16),
            (SampleFormat::F32, SampleFormat::U16) => build!(f32, u16),
            (SampleFormat::I16, SampleFormat::F32) => build!(i16, f32),
            (SampleFormat::I16, SampleFormat::I16) => build!(i16, i16),
            (SampleFormat::I16, SampleFormat::U16) => build!(i16, u16),
            (SampleFormat::U16, SampleFormat::F32) => build!(u16, f32),
            (SampleFormat::U16, SampleFormat::I16) => build!(u16, i16),
            (SampleFormat::U16, SampleFormat::U16) => build!(u16, u16),
            _ => {
                return Err(AudioError(format!(
                    "sample formats not supported yet: input {input_format:?}, output {output_format:?}"
                )));
            }
        }?;

        input_stream
            .play()
            .map_err(|e| AudioError(format!("failed to start capture: {e}")))?;
        output_stream
            .play()
            .map_err(|e| AudioError(format!("failed to start playback: {e}")))?;

        Ok(Self {
            _input: input_stream,
            _output: output_stream,
            info,
            neural_stats,
            rvc_control,
        })
    }
}

/// Soft-limits the processed voice before it is recorded and played.
fn limit_block(samples: &mut [f32]) {
    for sample in samples {
        *sample = vc_dsp::soft_limit(*sample);
    }
}

/// Streaming linear resampler used when input and output sample rates differ.
struct LinearResampler {
    step: f64,
    pos: f64,
    prev: f32,
    initialized: bool,
}

impl LinearResampler {
    fn new(input_rate: u32, output_rate: u32) -> Self {
        Self {
            step: (input_rate.max(1) as f64) / (output_rate.max(1) as f64),
            pos: 0.0,
            prev: 0.0,
            initialized: false,
        }
    }

    fn process_block(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &x in input {
            if !self.initialized {
                self.prev = x;
                self.initialized = true;
                continue;
            }
            while self.pos < 1.0 {
                out.push(self.prev + (x - self.prev) * self.pos as f32);
                self.pos += self.step;
            }
            self.pos -= 1.0;
            self.prev = x;
        }
    }
}

fn run_typed<TIn, TOut>(
    input_device: &cpal::Device,
    output_device: &cpal::Device,
    input_config: &StreamConfig,
    output_config: &StreamConfig,
    shared: Arc<SharedAudio>,
    epoch: Instant,
    neural: Option<NeuralStream>,
) -> Result<(cpal::Stream, cpal::Stream), AudioError>
where
    TIn: SizedSample + Sample + Send + 'static,
    f32: FromSample<TIn>,
    TOut: SizedSample + Sample + FromSample<f32> + Send + 'static,
{
    let in_channels = input_config.channels as usize;
    let out_channels = output_config.channels as usize;
    let in_rate = input_config.sample_rate;
    let out_rate = output_config.sample_rate;

    // 500 ms of ring buffer: plenty of headroom for a PoC; the actual latency
    // is whatever the ring currently holds, not the ring capacity
    // (`TrimmedReader` keeps that bounded).
    let ring_capacity = ((out_rate as usize) / 2).max(4096);
    let ring = HeapRb::<f32>::new(ring_capacity);
    let (mut producer, mut consumer) = ring.split();

    // One timestamp per input block, so the output callback can measure the
    // age of the exact block it is consuming.
    let timestamp_ring = HeapRb::<u64>::new(4096);
    let (mut ts_producer, mut ts_consumer) = timestamp_ring.split();

    // ---------- input (capture + DSP) ----------
    let in_shared = shared.clone();
    let mut chain = DspChain::new(in_rate as f32, DEFAULT_PITCH_WINDOW_MS);
    let mut mono: Vec<f32> = Vec::with_capacity(16_384);
    let mut processed: Vec<f32> = Vec::with_capacity(16_384);
    let mut resampled: Vec<f32> = Vec::with_capacity(32_768);
    let mut resampler = (in_rate != out_rate).then(|| LinearResampler::new(in_rate, out_rate));
    let mut neural = neural;
    // RNNoise background noise suppression before the neural voice stage
    // (active at 48 kHz; pass-through at other capture rates).
    let mut noise_suppressor = vc_dsp::NoiseSuppressor::new(in_rate as f32);
    // While an AI voice is converting, the post-gate effects are bypassed:
    // their state is cleared once on entry so a later fallback starts clean.
    let mut effects_bypassed = false;

    let input_err_shared = shared.clone();
    let input_stream = input_device
        .build_input_stream::<TIn, _, _>(
            *input_config,
            move |data: &[TIn], info: &cpal::InputCallbackInfo| {
                let arrival_us = epoch.elapsed().as_micros() as u64;
                let ts = info.timestamp();
                let dev_us = ts
                    .callback
                    .saturating_duration_since(ts.capture)
                    .as_micros() as u64;
                if dev_us < 1_000_000 {
                    in_shared.input_dev_us.store(dev_us, Ordering::Relaxed);
                }
                let params = in_shared.params.load();

                mono.clear();
                for frame in data.chunks_exact(in_channels) {
                    let mut sum = 0.0_f32;
                    for raw in frame {
                        sum += f32::from_sample(*raw);
                    }
                    mono.push(sum / in_channels as f32);
                }
                if mono.is_empty() {
                    return;
                }

                let peak = mono.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
                in_shared
                    .input_peak_bits
                    .store(peak.to_bits(), Ordering::Relaxed);

                processed.clear();
                processed.extend_from_slice(&mono);
                if let Some(neural) = neural.as_mut() {
                    // AI voice active: only the noise gate runs before the
                    // model (plus RNNoise below). Pitch, formant, EQ, drive,
                    // robot, reverb and gain never reach the AI voice; they
                    // stay bypassed (and cleared) while it is converting.
                    chain.process_gate(&mut processed, &params);
                    // Background noise suppression (RNNoise) before the AI
                    // voice so room noise is not converted into artifacts.
                    if in_shared.noise_suppression.load(Ordering::Relaxed) {
                        noise_suppressor.process_block(&mut processed);
                    }
                    neural.process_block(&mut processed);
                    if neural.stats().is_fallback() {
                        // The AI voice failed or is unavailable: finish the
                        // effects chain on the untouched (gated) block so the
                        // fallback keeps the DSP voice instead of a raw mic.
                        chain.process_after_gate(&mut processed, &params);
                        effects_bypassed = false;
                    } else if !effects_bypassed {
                        chain.reset_effects();
                        effects_bypassed = true;
                    }
                } else {
                    // Effects-only mode: full DSP chain as before.
                    chain.process_block(&mut processed, &params);
                }
                // Neither generator peaks nor boosted effects clip hard.
                limit_block(&mut processed);
                // WAV recording taps the processed voice (mono, input rate).
                in_shared.push_record_block(&processed);

                let (samples, pushed) = match resampler.as_mut() {
                    Some(rs) => {
                        resampled.clear();
                        rs.process_block(&processed, &mut resampled);
                        (resampled.as_slice(), producer.push_slice(&resampled))
                    }
                    None => (processed.as_slice(), producer.push_slice(&processed)),
                };
                if pushed < samples.len() {
                    in_shared
                        .xruns
                        .fetch_add((samples.len() - pushed) as u32, Ordering::Relaxed);
                }
                let _ = ts_producer.try_push(arrival_us);
                in_shared.processed_blocks.fetch_add(1, Ordering::Relaxed);
            },
            move |err: cpal::Error| {
                input_err_shared.report_stream_error(StreamSource::Capture, &err);
            },
            None,
        )
        .map_err(|e| AudioError(format!("failed to open the input stream: {e}")))?;

    // ---------- output (monitor playback) ----------
    let out_shared = shared.clone();
    let mut scratch: Vec<f32> = Vec::with_capacity(16_384);
    let mut reader = trim::TrimmedReader::new(out_rate);
    let mut latency_smoothed_us = 0.0_f32;
    let mut has_latency = false;
    // Output callbacks run briefly before the capture stream has filled the
    // pipeline; underruns during that warm-up window are expected.
    let mut warmup_callbacks: u32 = 60;

    let output_err_shared = shared.clone();
    let output_stream = output_device
        .build_output_stream::<TOut, _, _>(
            *output_config,
            move |data: &mut [TOut], info: &cpal::OutputCallbackInfo| {
                let frames = data.len() / out_channels;
                scratch.clear();
                scratch.resize(frames, 0.0);

                let ts = info.timestamp();
                let dev_us = ts
                    .playback
                    .saturating_duration_since(ts.callback)
                    .as_micros() as u64;
                if dev_us < 1_000_000 {
                    out_shared.output_dev_us.store(dev_us, Ordering::Relaxed);
                }

                let read = reader.read(&mut consumer, &mut scratch[..frames]);
                let got = read.got;
                if read.skipped > 0 {
                    // Forget the timestamps of the skipped blocks as well, so
                    // the measured latency follows the trim.
                    let stale = ts_consumer.occupied_len() * read.skipped / read.available;
                    ts_consumer.skip(stale);
                }
                out_shared.played_blocks.fetch_add(1, Ordering::Relaxed);
                let monitor = out_shared.monitor.load(Ordering::Relaxed);
                for (i, frame) in data.chunks_mut(out_channels).enumerate() {
                    let value = if monitor && i < got { scratch[i] } else { 0.0 };
                    let sample: TOut = TOut::from_sample(value);
                    frame.fill(sample);
                }

                if got > 0
                    && let Some(sent_us) = ts_consumer.try_pop()
                {
                    let now_us = epoch.elapsed().as_micros() as u64;
                    let age_us = now_us.saturating_sub(sent_us) as f32;
                    // Ignore absurd values (e.g. after the input stalled).
                    if age_us < 2_000_000.0 {
                        latency_smoothed_us = if has_latency {
                            latency_smoothed_us * 0.9 + age_us * 0.1
                        } else {
                            has_latency = true;
                            age_us
                        };
                        out_shared
                            .latency_us
                            .store(latency_smoothed_us as u64, Ordering::Relaxed);
                    }
                }

                let steady = if warmup_callbacks > 0 {
                    warmup_callbacks -= 1;
                    false
                } else {
                    true
                };
                if got < frames && steady {
                    out_shared
                        .xruns
                        .fetch_add((frames - got) as u32, Ordering::Relaxed);
                }
            },
            move |err: cpal::Error| {
                output_err_shared.report_stream_error(StreamSource::Playback, &err);
            },
            None,
        )
        .map_err(|e| AudioError(format!("failed to open the output stream: {e}")))?;

    Ok((input_stream, output_stream))
}

/// Current DSP parameters (re-exported for convenience in tests/examples).
pub fn default_params() -> DspParams {
    DspParams::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_preserves_length_when_rates_match() {
        let mut rs = LinearResampler::new(48_000, 48_000);
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let mut out = Vec::new();
        rs.process_block(&input, &mut out);
        assert_eq!(out.len(), 99);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[1], 1.0);
    }

    #[test]
    fn resampler_downsamples_and_upsamples() {
        let mut down = LinearResampler::new(96_000, 48_000);
        let input: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let mut out = Vec::new();
        down.process_block(&input, &mut out);
        assert!(
            (out.len() as isize - 500).unsigned_abs() <= 2,
            "len={}",
            out.len()
        );

        let mut up = LinearResampler::new(24_000, 48_000);
        let input: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let mut out = Vec::new();
        up.process_block(&input, &mut out);
        assert!(
            (out.len() as isize - 2000).unsigned_abs() <= 2,
            "len={}",
            out.len()
        );
    }

    #[test]
    fn virtual_cable_capture_is_not_picked_as_microphone() {
        assert!(is_virtual_cable_input(
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        assert!(is_virtual_cable_input(
            "cable output (vb-audio virtual cable)"
        ));
        assert!(!is_virtual_cable_input(
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
        assert!(!is_virtual_cable_input(
            "Microphone (3- USB PnP Audio Device)"
        ));
    }

    #[test]
    fn stream_errors_are_classified_by_severity() {
        use cpal::ErrorKind;

        let shared = SharedAudio::default();
        let report = |source, kind: ErrorKind| shared.report_stream_error(source, &kind.into());

        // Harmless reports never reach the UI.
        report(StreamSource::Capture, ErrorKind::Xrun);
        report(StreamSource::Playback, ErrorKind::RealtimeDenied);
        report(StreamSource::Playback, ErrorKind::DeviceChanged);
        assert_eq!(shared.device_xruns(), 1);
        assert_eq!(shared.take_error(), None);

        // Default device changed: the stream may still be running.
        report(StreamSource::Playback, ErrorKind::StreamInvalidated);
        assert!(!shared.take_error().unwrap().fatal);

        // An unplugged device ends the stream and is not hidden by the
        // default-device change Windows reports right after it.
        report(StreamSource::Capture, ErrorKind::DeviceNotAvailable);
        report(StreamSource::Playback, ErrorKind::StreamInvalidated);
        let lost = shared.take_error().unwrap();
        assert!(lost.fatal);
        assert_eq!(lost.source, StreamSource::Capture);

        // Errors of a stopped engine must not affect the next one.
        report(StreamSource::Capture, ErrorKind::DeviceNotAvailable);
        shared.reset_stats();
        assert_eq!(shared.take_error(), None);
    }

    #[test]
    fn boosted_effects_are_soft_limited() {
        let mut chain = DspChain::new(48_000.0, DEFAULT_PITCH_WINDOW_MS);
        let params = DspParams {
            gain_db: 12.0,
            ..DspParams::default()
        };
        let mut block: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.9)
            .collect();
        chain.process_block(&mut block, &params);
        assert!(block.iter().any(|x| x.abs() > 1.5), "gain should overshoot");
        limit_block(&mut block);
        assert!(block.iter().all(|x| x.abs() <= vc_dsp::SOFT_LIMIT_CEILING));
    }

    #[test]
    fn shared_audio_stats_reset() {
        let shared = SharedAudio::default();
        shared.monitor.store(true, Ordering::Relaxed);
        shared.input_dev_us.store(12_000, Ordering::Relaxed);
        shared.output_dev_us.store(8_500, Ordering::Relaxed);
        shared.record_device_xrun();
        assert_eq!(shared.device_xruns(), 1);
        assert_eq!(shared.input_device_latency_ms(), Some(12.0));
        shared.reset_stats();
        assert!(shared.latency_ms().is_none());
        assert!(shared.input_device_latency_ms().is_none());
        assert!(shared.output_device_latency_ms().is_none());
        assert_eq!(shared.xruns(), 0);
        assert_eq!(shared.device_xruns(), 0);
        assert_eq!(shared.processed_blocks(), 0);
        assert!(shared.monitor.load(Ordering::Relaxed));
    }
}
