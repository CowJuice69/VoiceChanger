//! RVC (Retrieval-based Voice Conversion) ONNX pipeline for VoiceChanger.
//!
//! ## Pipeline (`RvcPipeline::convert`)
//!
//! ```text
//! engine-rate audio ──resample──▶ 16 kHz
//!      ├─ ContentVec ONNX `[1,1,n] → [1,F,768]` (50 fps)
//!      │       └─ duplicate each frame ×2 (nearest ×2) ─▶ phone [1,2F,768] (100 fps)
//!      └─ RMVPE ONNX: log-mel 128 HTK bands `[1,128,T]` → salience `[1,T,360]` → f0 (100 fps)
//!              └─ take the last 2F frames, transpose by f0_up_key:
//!                 pitch = coarse bins 1..255, pitchf = Hz
//! generator ONNX: phone, phone_lengths, pitch, pitchf, ds, rnd → audio `[1,1,2F*hop]`
//!      └─ resample model sample rate → engine rate, trim/pad to input length
//! ```
//!
//! The shared base models (ContentVec 768 and RMVPE ONNX) live in
//! `<models_root>/_base/`; voice packs live in `<models_root>/rvc/<id>/` with
//! `rvc.json` + the generator ONNX. See `download` for the base model downloader.

pub mod download;
pub mod dsp;
pub mod faiss;
pub mod pipeline;
pub mod pitch;
pub mod stream;

use std::fmt;

pub use download::{
    BASE_FILES, BaseFileStatus, base_model_status, base_models_ready, download_agent,
    download_verified, download_verified_with, ensure_base_models, part_path, sha256_file,
    verify_file,
};
pub use faiss::{
    DEFAULT_INDEX_RATE, DEFAULT_PROTECT, FaissIndex, find_index_in_dir, protect_weight,
    resolve_index_path,
};
pub use pipeline::{
    RND_STD_SCALE, RvcManifest, RvcModelEntry, RvcPipeline, RvcStageTimes, discover_rvc_models,
    fill_rnd_noise, find_rvc_model,
};
pub use pitch::{
    ADAPT_TAU_S, AutoPitch, DEFAULT_TARGET_F0_HZ, MAX_AUTO_SHIFT_ST, MAX_TARGET_F0_HZ,
    MIN_AUTO_SHIFT_ST, MIN_TARGET_F0_HZ, sanitize_target_f0,
};
pub use stream::{
    AutoPitchHandle, AutoPitchStatus, CONTEXT_MS, DEFAULT_CHUNK_MS, IndexRateHandle, MAX_CHUNK_MS,
    MAX_LOOKAHEAD_MS, MIN_CHUNK_MS, MIN_LOOKAHEAD_MS, NoiseFilterHandle, PREFILL_CUSHION_MS,
    ProtectHandle, RmsMixHandle, RvcStreamControl, RvcStreamOptions, SILENCE_RMS, SOLA_SEARCH_MS,
    StreamPlan, StreamProcessor, TransposeHandle, auto_pitch, auto_pitch_handle, best_alignment,
    index_rate, index_rate_handle, is_silent_window, noise_filter, noise_filter_handle, protect,
    protect_handle, rms_mix, rms_mix_handle, set_auto_pitch, set_index_rate, set_noise_filter,
    set_protect, set_rms_mix, set_transpose, spawn_rvc_stream, stream_plan, transpose,
    transpose_handle,
};

/// Folder (under `<models_root>/rvc/`) containing one `<id>/` folder per voice.
pub const RVC_DIR: &str = "rvc";
/// Shared base models folder (under `<models_root>/_base/`).
pub const BASE_DIR: &str = "_base";
/// Shared RMVPE pitch extractor file name.
pub const BASE_RMVPE_FILE: &str = "rmvpe.onnx";
/// Shared ContentVec 768 (layer 12) ONNX file name.
pub const BASE_CONTENTVEC_FILE: &str = "contentvec_768.onnx";
/// Manifest file name inside an RVC voice model folder.
pub const RVC_MANIFEST_FILE: &str = "rvc.json";

/// Error raised by the RVC pipeline, manifest validation or model downloads.
#[derive(Debug, Clone)]
pub struct RvcError(pub String);

impl RvcError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for RvcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RvcError {}
