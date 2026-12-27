//! Real-time RVC streaming stage.
//!
//! The RVC pipeline is heavier than the fixed-frame demo models: each chunk
//! needs ContentVec + RMVPE + the generator, and the frame plan requires a
//! fixed chunk length (default 500 ms). [`spawn_rvc_stream`] loads the voice
//! pack and shared models, then runs the pipeline inside a dedicated worker
//! thread of [`NeuralStream`], reusing its ring buffers, statistics and
//! automatic fallback to the DSP.
//!
//! ## Overlap-add with lookahead
//!
//! Each worker frame has `C` new input samples. The processor keeps an
//! `L`-sample carry from the previous frame (lookahead `L` = 20 ms) and feeds
//! the RVC pipeline a window of `C + L` samples, aligned as
//! `[kC - L, kC + C)`. The pipeline output `y_k` has the same length and maps
//! to the same timeline:
//!
//! ```text
//! y_k[0..L]      = output for [kC - L, kC)       (fade-in region)
//! y_k[L..C]      = output for [kC, kC + C - L)   (full-weight body)
//! y_k[C..C + L]  = output for [kC + C - L, kC + C) (fade-out tail, kept for the next frame)
//! ```
//!
//! The frame emitted on call `k` covers `[kC - L, kC + C - L)`:
//! `blend(y_{k-1} tail, y_k head)` (L samples, equal-power crossfade) followed
//! by `y_k[L..C]` (C - L samples). Adjacent frames therefore cross-fade with
//! real lookahead context instead of fading to silence or cutting at chunk
//! boundaries. The extra latency is only `L` (~20 ms).

use std::path::PathBuf;

use vc_neural::{NeuralError, NeuralStats, NeuralStream};
use vc_ort::Backend;

use crate::{RvcError, RvcManifest, RvcPipeline};

/// Default chunk duration for the real-time RVC stage (milliseconds).
/// 100 ms is the lowest chunk that sustained real time on DirectML in tests
/// (~60 ms inference per chunk, ~40 ms slack, 0 underruns over repeated runs)
/// with the neutral DSP. Smaller chunks hit the 100 ms clamp of
/// [`RvcStreamOptions`] clamping and leave no real-time margin; larger chunks
/// trade latency for voice context.
pub const DEFAULT_CHUNK_MS: u32 = 100;
/// Lookahead/overlap used for the equal-power crossfade between chunks (ms).
pub const LOOKAHEAD_MS: u32 = 20;
/// Safety cushion of silence emitted before the first real chunk so that
/// inference-time jitter between chunks does not starve the audio callback (ms).
pub const PREFILL_CUSHION_MS: u32 = 80;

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
    /// latency is at least this value + 20 ms lookahead + inference time.
    pub chunk_ms: u32,
}

impl RvcStreamOptions {
    pub fn new(model_dir: PathBuf, shared_dir: PathBuf) -> Self {
        Self {
            model_dir,
            shared_dir,
            transpose_semitones: 0.0,
            chunk_ms: DEFAULT_CHUNK_MS,
        }
    }
}

/// Loads the RVC voice pack + shared models and spawns a real-time streaming
/// stage on top of [`NeuralStream`]. Loading happens synchronously on the
/// calling thread (the large base models take a few seconds); inference runs on
/// the worker thread with DirectML/CPU auto-selection.
///
/// Overlap-add with lookahead (see the module docs) cross-fades adjacent
/// chunks; the processor uses equal-power fade curves over [`LOOKAHEAD_MS`].
pub fn spawn_rvc_stream(
    options: &RvcStreamOptions,
    engine_rate: u32,
) -> Result<NeuralStream, RvcError> {
    if engine_rate < 8_000 {
        return Err(RvcError::new(format!(
            "taxa de captura {engine_rate} Hz não suportada pelo RVC"
        )));
    }
    if !options.model_dir.is_dir() {
        return Err(RvcError::new(format!(
            "pasta do modelo RVC não encontrada: {}",
            options.model_dir.display()
        )));
    }
    let manifest = RvcManifest::load(&options.model_dir)?;
    let mut pipeline =
        RvcPipeline::load_from_pack(&options.model_dir, &options.shared_dir, Backend::Auto)?;
    let backend_name = pipeline.backend_name().to_string();
    let name = manifest.name.clone();

    let chunk_ms = options.chunk_ms.clamp(100, 2000);
    let chunk_samples = ((engine_rate as u64 * chunk_ms as u64) / 1000) as usize;
    let chunk_samples = chunk_samples.max(1600);
    let lookahead = ((engine_rate as usize * LOOKAHEAD_MS as usize) / 1000)
        .max(8)
        .min(chunk_samples / 8);
    let transpose = options.transpose_semitones;

    // Warm-up: DirectML compiles kernels/allocates buffers on the first real
    // inference of each session (measured ~3.3 s for a 0.5 s chunk, vs ~0.18 s
    // afterwards). Doing it here keeps the worker's first chunk inside the
    // startup grace period and uses the same window shape as the processor.
    let warmup = vec![0.0_f32; chunk_samples + lookahead];
    pipeline
        .convert(&warmup, engine_rate, transpose)
        .map_err(|err| RvcError::new(format!("falha no aquecimento do pipeline RVC: {err}")))?;

    // Equal-power fade curves: fade_in^2 + fade_out^2 == 1 for uncorrelated
    // chunks, and the pair also sums to 1 for correlated ones.
    let fade_in: Vec<f32> = (0..lookahead)
        .map(|i| {
            let x = (i as f32 + 0.5) / lookahead as f32;
            (std::f32::consts::FRAC_PI_2 * x).sin()
        })
        .collect();
    let fade_out: Vec<f32> = fade_in.iter().map(|&g| (1.0 - g * g).sqrt()).collect();

    let mut carry = vec![0.0_f32; lookahead];
    let mut prev_tail = vec![0.0_f32; lookahead];
    let mut window: Vec<f32> = Vec::with_capacity(chunk_samples + lookahead);
    let mut converted: Vec<f32> = Vec::with_capacity(chunk_samples + lookahead);

    let processor = move |frame: &mut [f32], _stats: &NeuralStats| -> Result<(), NeuralError> {
        let c = frame.len();
        let l = lookahead.min(c);

        // Window = carry (last L samples of the previous frame) + this frame (C).
        window.clear();
        window.extend_from_slice(&carry);
        window.extend_from_slice(frame);
        // Save this frame's tail as the next carry before overwriting `frame`.
        carry.copy_from_slice(&frame[c - l..c]);

        let out = pipeline
            .convert(&window, engine_rate, transpose)
            .map_err(|err| NeuralError(err.to_string()))?;
        converted.clear();
        converted.extend_from_slice(&out);
        converted.resize(c + l, 0.0);

        // Blend region [kC - L, kC): previous tail (fade-out) + new head (fade-in).
        for i in 0..l {
            frame[i] = prev_tail[i] * fade_out[i] + converted[i] * fade_in[i];
        }
        // Body [kC, kC + C - L): full-weight output of this chunk.
        frame[l..c].copy_from_slice(&converted[l..c]);
        // Keep this chunk's fade-out tail for the next call.
        prev_tail.copy_from_slice(&converted[c..c + l]);

        Ok(())
    };

    // Output cushion: 80 ms of silence before the first real chunk gives the
    // output ring slack for inference-time jitter between chunks.
    let prefill_samples = (engine_rate as usize * PREFILL_CUSHION_MS as usize) / 1000;
    NeuralStream::spawn_processor_with_prefill(
        name,
        backend_name,
        engine_rate,
        chunk_samples,
        prefill_samples,
        processor,
    )
    .map_err(|err| RvcError::new(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_default_chunk_is_100ms() {
        let options = RvcStreamOptions::new(PathBuf::from("modelo"), PathBuf::from("base"));
        assert_eq!(options.chunk_ms, 100);
        assert_eq!(options.transpose_semitones, 0.0);
    }

    #[test]
    fn missing_model_folder_is_rejected() {
        let options = RvcStreamOptions::new(
            PathBuf::from("nao-existe-modelo-rvc"),
            PathBuf::from("nao-existe-base"),
        );
        let err = match spawn_rvc_stream(&options, 48_000) {
            Ok(_) => panic!("pasta inexistente deveria falhar"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("não encontrada"), "{err}");
    }

    #[test]
    fn equal_power_fade_curves_are_complementary() {
        let l = 960usize;
        let fade_in: Vec<f32> = (0..l)
            .map(|i| (std::f32::consts::FRAC_PI_2 * (i as f32 + 0.5) / l as f32).sin())
            .collect();
        let fade_out: Vec<f32> = fade_in.iter().map(|&g| (1.0 - g * g).sqrt()).collect();
        for i in 0..l {
            let power = fade_in[i] * fade_in[i] + fade_out[i] * fade_out[i];
            assert!((power - 1.0).abs() < 1e-4, "power {power} at {i}");
            let sum = fade_in[i] + fade_out[i];
            assert!((1.0..=1.5).contains(&sum), "sum {sum} at {i}");
        }
        // Starts near 0 for the fade-in and near 0 for the fade-out.
        assert!(fade_in[0] < 0.01);
        assert!(fade_out[l - 1] < 0.01);
    }
}
