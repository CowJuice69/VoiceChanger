//! RVC manifest (`rvc.json`), model discovery and the ONNX inference pipeline.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::dsp::{self, HOP_HUBERT, LevelMatch, MelFrontend, NoiseRng, RVC_FPS, SR_16K};
use crate::faiss::{
    DEFAULT_INDEX_RATE, DEFAULT_PROTECT, FaissIndex, protect_weight, resolve_index_path,
};
use crate::{BASE_CONTENTVEC_FILE, BASE_RMVPE_FILE, RVC_DIR, RVC_MANIFEST_FILE, RvcError};
use vc_ort::{Backend, OrtInput, OrtSession};

const CONTENT_DIM: usize = 768;
const RMVPE_BINS: usize = 360;
const LATENT_CHANNELS: usize = 192;
/// Standard deviation of the generator latent noise `rnd`.
///
/// The PyTorch RVC posterior sampler (`SynthesizerTrnMsNSFsidM.forward` in
/// `infer_pack/models.py`) draws `rnd * 0.66666`, while the ONNX exporter
/// model (`infer_pack/models_onnx.py`, also vendored here) multiplies `rnd`
/// straight by `exp(logs_p)`. ONNX graphs exported from `models_onnx.py`
/// (including both installed voices) therefore have no 0.66666 factor inside
/// and the pipeline has to supply it. `generator_has_rnd_scale` is the guard
/// used by the docs/tests to make sure an already-scaled graph is not scaled
/// twice.
pub const RND_STD_SCALE: f32 = 0.66666;

/// Fills `out` with the generator latent noise: standard normal samples
/// scaled to the PyTorch posterior standard deviation [`RND_STD_SCALE`].
pub fn fill_rnd_noise(rng: &mut NoiseRng, out: &mut [f32]) {
    rng.fill_normal(out);
    for sample in out.iter_mut() {
        *sample *= RND_STD_SCALE;
    }
}

/// Per-stage timings of one [`RvcPipeline::convert_profiled`] call, in ms.
#[derive(Clone, Copy, Debug, Default)]
pub struct RvcStageTimes {
    pub resample_in_ms: f32,
    pub contentvec_ms: f32,
    pub index_ms: f32,
    pub mel_ms: f32,
    pub rmvpe_ms: f32,
    pub pitch_prep_ms: f32,
    pub generator_ms: f32,
    pub resample_out_ms: f32,
    pub total_ms: f32,
}

/// `rvc.json`: describes one RVC voice model pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RvcManifest {
    pub name: String,
    pub description: String,
    /// License of the generator weights (required, non-empty).
    pub license: String,
    /// Consent / usage rights declaration (required, non-empty).
    pub consent: String,
    /// Output sample rate of the generator (RVC v2: 40000 or 48000).
    pub sample_rate: u32,
    /// Samples per generator frame; must be `sample_rate / 100` (RVC 100 fps).
    pub hop_length: usize,
    /// Content feature dimension (only 768 / RVC v2 is supported for now).
    pub content_dim: usize,
    /// Speaker id passed as `ds` to the generator (usually 0).
    pub speaker_id: i64,
    /// Whether the generator uses pitch inputs (models with f0). Only `true`
    /// is supported for now.
    pub f0: bool,
    /// Generator ONNX file name inside the model folder (simple file name).
    pub generator_file: String,
    /// Optional FAISS retrieval index file name inside the model folder
    /// (plain `.index` file name). When omitted, a `*.index` file in the model
    /// folder is detected automatically (`added_*` preferred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_file: Option<String>,
    /// Optional target speaking f0 of this voice in Hz. Automatic pitch
    /// (when enabled) shifts the speaker's median voiced f0 towards this
    /// value; `None` uses [`crate::pitch::DEFAULT_TARGET_F0_HZ`] (210 Hz).
    /// Set it explicitly to tune a voice; it is never inferred from the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_f0: Option<f32>,
}

impl Default for RvcManifest {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            license: String::new(),
            consent: String::new(),
            sample_rate: 40_000,
            hop_length: 400,
            content_dim: CONTENT_DIM,
            speaker_id: 0,
            f0: true,
            generator_file: "generator.onnx".to_string(),
            index_file: None,
            target_f0: None,
        }
    }
}

impl RvcManifest {
    /// Reads and validates `rvc.json` from a model folder.
    pub fn load(dir: &Path) -> Result<Self, RvcError> {
        let path = dir.join(RVC_MANIFEST_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|err| RvcError::new(format!("could not read {}: {err}", path.display())))?;
        let text = text.trim_start_matches('\u{feff}');
        let manifest: Self = serde_json::from_str(text)
            .map_err(|err| RvcError::new(format!("invalid rvc.json: {err}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), RvcError> {
        if self.name.trim().is_empty() {
            return Err(RvcError::new("rvc.json is missing 'name'"));
        }
        if self.license.trim().is_empty() {
            return Err(RvcError::new(
                "rvc.json is missing 'license' (declare the voice model license)",
            ));
        }
        if self.consent.trim().is_empty() {
            return Err(RvcError::new(
                "rvc.json is missing 'consent' (declare own/consented voice and usage rights)",
            ));
        }
        if !(8_000..=96_000).contains(&self.sample_rate) {
            return Err(RvcError::new(format!(
                "invalid sample_rate: {}",
                self.sample_rate
            )));
        }
        if self.hop_length == 0
            || (self.sample_rate as usize) != self.hop_length.saturating_mul(RVC_FPS as usize)
        {
            return Err(RvcError::new(format!(
                "hop_length must be sample_rate/100 (RVC 100 fps); got sample_rate={} hop_length={}",
                self.sample_rate, self.hop_length
            )));
        }
        if self.content_dim != CONTENT_DIM {
            return Err(RvcError::new(format!(
                "content_dim {} is not supported (only {CONTENT_DIM}, RVC v2 / ContentVec 768)",
                self.content_dim
            )));
        }
        if !self.f0 {
            return Err(RvcError::new(
                "RVC models without f0 (nono) are not supported yet",
            ));
        }
        if self.generator_file.trim().is_empty()
            || self.generator_file.contains('/')
            || self.generator_file.contains('\\')
            || self.generator_file.contains("..")
        {
            return Err(RvcError::new(
                "generator_file must be a plain file name inside the model folder",
            ));
        }
        if let Some(index_file) = &self.index_file
            && (index_file.trim().is_empty()
                || index_file.contains('/')
                || index_file.contains('\\')
                || index_file.contains("..")
                || !index_file.to_ascii_lowercase().ends_with(".index"))
        {
            return Err(RvcError::new(
                "index_file must be a plain .index file name inside the model folder",
            ));
        }
        if let Some(target_f0) = self.target_f0
            && !(target_f0.is_finite()
                && (crate::pitch::MIN_TARGET_F0_HZ..=crate::pitch::MAX_TARGET_F0_HZ)
                    .contains(&target_f0))
        {
            return Err(RvcError::new(format!(
                "invalid target_f0 {target_f0}: expected Hz in {}..={}",
                crate::pitch::MIN_TARGET_F0_HZ,
                crate::pitch::MAX_TARGET_F0_HZ
            )));
        }
        Ok(())
    }

    /// Effective automatic-pitch target of this voice: `target_f0` when set,
    /// otherwise the default 210 Hz.
    pub fn effective_target_f0(&self) -> f32 {
        crate::pitch::sanitize_target_f0(self.target_f0)
    }
}

/// A voice pack folder discovered under `<models_root>/rvc/<id>/`.
#[derive(Clone, Debug)]
pub struct RvcModelEntry {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: RvcManifest,
}

/// Scans `<models_root>/rvc/*/rvc.json` for valid voice packs (sorted by id).
/// Invalid folders are ignored.
pub fn discover_rvc_models(models_root: &Path) -> Vec<RvcModelEntry> {
    let mut entries = Vec::new();
    let rvc_dir = models_root.join(RVC_DIR);
    let Ok(read_dir) = std::fs::read_dir(&rvc_dir) else {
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
        if let Ok(manifest) = RvcManifest::load(&dir) {
            entries.push(RvcModelEntry {
                id: id.to_string(),
                dir,
                manifest,
            });
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries
}

/// Finds one RVC voice pack by folder id.
pub fn find_rvc_model(models_root: &Path, id: &str) -> Option<RvcModelEntry> {
    discover_rvc_models(models_root)
        .into_iter()
        .find(|entry| entry.id == id)
}

/// Loaded RVC pipeline: shared ContentVec + RMVPE models, voice generator and
/// the small DSP helpers (log-mel front-end, RNG).
pub struct RvcPipeline {
    manifest: RvcManifest,
    contentvec: OrtSession,
    rmvpe: OrtSession,
    generator: OrtSession,
    mel: MelFrontend,
    rng: NoiseRng,
    /// Optional FAISS retrieval index (ContentVec-neighbour blending).
    index: Option<FaissIndex>,
    index_rate: f32,
    /// Unvoiced-frame protection for index retrieval (official RVC `protect`;
    /// `0.5` = off, below `0.5` keeps consonant/breath frames closer to the
    /// original ContentVec feature). Only used when an index is loaded.
    protect: f32,
    /// RMS envelope level matching (`rms_mix_rate`; 1.0 = off).
    level_match: LevelMatch,
    rms_mix_rate: f32,
    /// 4th-order Butterworth noise filter (100 Hz high-pass + 7.6 kHz low-pass)
    /// on the 16 kHz input before ContentVec/RMVPE.
    noise_filter: bool,
    /// Raw (untransposed) RMVPE f0 frames of the most recent conversion, at
    /// 100 fps (`0.0` = unvoiced). Used by automatic pitch tracking.
    last_f0: Vec<f32>,
}

impl RvcPipeline {
    /// Loads from `<models_root>/rvc/<id>/` using `<models_root>/_base/` for the
    /// shared ContentVec and RMVPE models.
    pub fn load_from_pack(
        model_dir: &Path,
        shared_dir: &Path,
        backend: Backend,
    ) -> Result<Self, RvcError> {
        let manifest = RvcManifest::load(model_dir)?;
        let generator_path = model_dir.join(&manifest.generator_file);
        Self::load(&generator_path, manifest, shared_dir, backend)
    }

    /// Loads the pipeline from explicit paths.
    pub fn load(
        generator_path: &Path,
        manifest: RvcManifest,
        shared_dir: &Path,
        backend: Backend,
    ) -> Result<Self, RvcError> {
        manifest.validate()?;
        let contentvec_path = shared_dir.join(BASE_CONTENTVEC_FILE);
        let rmvpe_path = shared_dir.join(BASE_RMVPE_FILE);
        for path in [&contentvec_path, &rmvpe_path, generator_path] {
            if !path.is_file() {
                return Err(RvcError::new(format!(
                    "model file not found: {}",
                    path.display()
                )));
            }
        }
        let map_ort = |err: vc_ort::OrtError| RvcError::new(err.to_string());
        let contentvec = OrtSession::load_file(&contentvec_path, backend).map_err(map_ort)?;
        let rmvpe = OrtSession::load_file(&rmvpe_path, backend).map_err(map_ort)?;
        let generator = OrtSession::load_file(generator_path, backend).map_err(map_ort)?;
        // Optional FAISS retrieval index next to the generator (`*.index` or
        // `manifest.index_file`). An explicitly declared index must load;
        // an auto-detected unsupported/corrupt file just disables retrieval.
        let model_dir = generator_path.parent().unwrap_or_else(|| Path::new("."));
        let mut index = None;
        if let Some(index_path) = resolve_index_path(model_dir, &manifest) {
            let explicit = manifest.index_file.is_some();
            match FaissIndex::load(&index_path) {
                Ok(loaded) if loaded.dim() == CONTENT_DIM => index = Some(loaded),
                Ok(loaded) => {
                    if explicit {
                        return Err(RvcError::new(format!(
                            "FAISS index {} has dimension {} (expected {CONTENT_DIM})",
                            index_path.display(),
                            loaded.dim()
                        )));
                    }
                }
                Err(err) => {
                    if explicit {
                        return Err(RvcError::new(format!(
                            "could not load FAISS index {}: {err}",
                            index_path.display()
                        )));
                    }
                }
            }
        }
        Ok(Self {
            manifest,
            contentvec,
            rmvpe,
            generator,
            mel: MelFrontend::new(),
            rng: NoiseRng::default(),
            index,
            index_rate: DEFAULT_INDEX_RATE,
            protect: DEFAULT_PROTECT,
            level_match: LevelMatch::default(),
            rms_mix_rate: 1.0,
            noise_filter: false,
            last_f0: Vec::new(),
        })
    }

    /// Raw RMVPE f0 frames (Hz, `0.0` = unvoiced, 100 fps) of the most recent
    /// conversion, before transposition. Empty before the first conversion.
    pub fn last_f0(&self) -> &[f32] {
        &self.last_f0
    }

    pub fn manifest(&self) -> &RvcManifest {
        &self.manifest
    }

    /// Number of vectors in the loaded FAISS retrieval index, if any.
    pub fn index_vectors(&self) -> Option<usize> {
        self.index.as_ref().map(FaissIndex::ntotal)
    }

    /// Sets the retrieval blend (`0.0` disables retrieval; clamped to `0..=1`).
    pub fn set_index_rate(&mut self, rate: f32) {
        self.index_rate = if rate.is_finite() {
            rate.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Current retrieval blend (`0.75` by default).
    pub fn index_rate(&self) -> f32 {
        self.index_rate
    }

    /// Sets the unvoiced-frame protection for index retrieval (official RVC
    /// `protect`): `0.5` = off, values in `0..0.5` blend unvoiced frames toward
    /// the original ContentVec feature (`0` = unvoiced frames stay fully
    /// original). Clamped to `0..=0.5`; non-finite values become `0.5` (off).
    pub fn set_protect(&mut self, protect: f32) {
        self.protect = if protect.is_finite() {
            protect.clamp(0.0, 0.5)
        } else {
            DEFAULT_PROTECT
        };
    }

    /// Current unvoiced-frame protection (`0.5` = off).
    pub fn protect(&self) -> f32 {
        self.protect
    }

    /// Sets the RMS level matching mix rate (official RVC `rms_mix_rate`):
    /// `0.0` makes the output level follow the input envelope (quiet input
    /// between words comes out quiet), `1.0` leaves it unchanged. Values are
    /// clamped to `0..=1`.
    pub fn set_rms_mix_rate(&mut self, rate: f32) {
        self.rms_mix_rate = if rate.is_finite() {
            rate.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    /// Current RMS level matching mix rate (`1.0` = off).
    pub fn rms_mix_rate(&self) -> f32 {
        self.rms_mix_rate
    }

    /// Forgets the smoothed level-matching envelopes (called after a skipped
    /// silent block so the next live block starts fresh).
    pub fn reset_level_match(&mut self) {
        self.level_match.reset();
    }

    /// Enables/disables the RVC input noise filter (4th-order Butterworth
    /// high-pass at 100 Hz + low-pass at 7.6 kHz, applied at 16 kHz before
    /// ContentVec/RMVPE).
    pub fn set_noise_filter(&mut self, enabled: bool) {
        self.noise_filter = enabled;
    }

    /// Whether the RVC input noise filter is enabled.
    pub fn noise_filter(&self) -> bool {
        self.noise_filter
    }

    /// Backend actually used by the generator (`"DirectML (GPU)"` or
    /// `"ONNX Runtime (CPU)"`).
    pub fn backend_name(&self) -> &'static str {
        self.generator.backend_name()
    }

    /// Converts a mono f32 buffer at `engine_rate` and returns audio at the
    /// same rate and length. `transpose_semitones` shifts the target pitch
    /// (`f0_up_key`, in semitones; `0.0` keeps the source pitch).
    ///
    /// Processes the whole buffer in one shot (best for clips up to a few
    /// seconds). The buffer is extended with up to 20 ms of silence so the
    /// RVC frame plan covers its full duration; the output is trimmed back to
    /// the original length.
    pub fn convert(
        &mut self,
        input: &[f32],
        engine_rate: u32,
        transpose_semitones: f32,
    ) -> Result<Vec<f32>, RvcError> {
        self.convert_profiled(input, engine_rate, transpose_semitones)
            .map(|(out, _)| out)
    }

    /// Like [`Self::convert`], also returning per-stage timings (milliseconds).
    pub fn convert_profiled(
        &mut self,
        input: &[f32],
        engine_rate: u32,
        transpose_semitones: f32,
    ) -> Result<(Vec<f32>, RvcStageTimes), RvcError> {
        let total_start = Instant::now();
        let mut times = RvcStageTimes::default();
        let out_len = input.len();
        if out_len == 0 || engine_rate == 0 {
            return Ok((Vec::new(), times));
        }

        // RVC frame plan: T frames at 100 fps, T = 2F where F is the number of
        // ContentVec frames (50 fps). To get F frames, the 16 kHz input needs
        // (F + 1) * 320 samples.
        let duration = out_len as f64 / engine_rate as f64;
        let f_plan = ((duration * 50.0).round() as usize).max(1);
        let n16_needed = (f_plan + 1) * HOP_HUBERT;
        let resample_in_start = Instant::now();
        let mut a16 = dsp::resample(input, engine_rate, SR_16K);
        if a16.len() < n16_needed {
            a16.resize(n16_needed, 0.0);
        } else {
            a16.truncate(n16_needed);
        }
        if self.noise_filter {
            dsp::apply_noise_filter(&mut a16, SR_16K as f32);
        }
        times.resample_in_ms = resample_in_start.elapsed().as_secs_f32() * 1000.0;

        // 1) ContentVec features: source [1,1,n] -> embed [1,F,768].
        let contentvec_start = Instant::now();
        let mut embed = self
            .contentvec
            .run(&[("source", OrtInput::f32(&[1, 1, a16.len()], a16.clone()))])
            .map_err(|err| RvcError::new(format!("ContentVec: {err}")))?
            .into_iter()
            .next()
            .ok_or_else(|| RvcError::new("ContentVec returned no output"))?;
        times.contentvec_ms = contentvec_start.elapsed().as_secs_f32() * 1000.0;
        if embed.shape.len() != 3 || embed.shape[2] != CONTENT_DIM {
            return Err(RvcError::new(format!(
                "ContentVec returned an unexpected shape {:?} (expected [1, F, {CONTENT_DIM}])",
                embed.shape
            )));
        }
        let f_frames = embed.shape[1];
        if f_frames == 0 {
            return Err(RvcError::new("ContentVec produced no frames"));
        }
        let t_frames = 2 * f_frames;

        // 1b) Retrieval: blend each ContentVec frame with the 8 nearest
        // neighbours in the optional FAISS index (official RVC pipeline order:
        // ContentVec -> retrieval blend -> unvoiced protection -> nearest ×2
        // interpolation). The pre-blend features are kept only when protection
        // is active (`protect < 0.5`, official RVC offline `protect`).
        let original_embed = (self.protect < 0.5 && self.index.is_some() && self.index_rate > 0.0)
            .then(|| embed.data.clone());
        if let Some(index) = &self.index
            && self.index_rate > 0.0
        {
            let index_start = Instant::now();
            index
                .blend(&mut embed.data, f_frames, self.index_rate)
                .map_err(|err| RvcError::new(format!("FAISS retrieval: {err}")))?;
            times.index_ms = index_start.elapsed().as_secs_f32() * 1000.0;
        }

        // 2) RMVPE: log-mel [1,128,T] -> salience [1,T,360] -> f0 (100 fps).
        let mel_start = Instant::now();
        let (mel, n_frames) = self.mel.log_mel(&a16);
        let (mel_padded, padded_frames) = dsp::pad_mel_to_multiple_of_32(&mel, n_frames);
        times.mel_ms = mel_start.elapsed().as_secs_f32() * 1000.0;
        let rmvpe_start = Instant::now();
        let salience = self
            .rmvpe
            .run(&[("input", OrtInput::f32(&[1, 128, padded_frames], mel_padded))])
            .map_err(|err| RvcError::new(format!("RMVPE: {err}")))?
            .into_iter()
            .next()
            .ok_or_else(|| RvcError::new("RMVPE returned no output"))?;
        times.rmvpe_ms = rmvpe_start.elapsed().as_secs_f32() * 1000.0;
        if salience.shape.len() != 3
            || salience.shape[1] < n_frames
            || salience.shape[2] != RMVPE_BINS
        {
            return Err(RvcError::new(format!(
                "RMVPE returned an unexpected shape {:?} (expected [1, >= {n_frames}, {RMVPE_BINS}])",
                salience.shape
            )));
        }
        let f0_all = dsp::rmvpe_f0(&salience.data, n_frames);
        if f0_all.len() < t_frames {
            return Err(RvcError::new(format!(
                "RMVPE returned {} f0 frames, but the generator needs {t_frames}",
                f0_all.len()
            )));
        }
        // The RVC pipeline keeps the LAST T pitch frames to align with the
        // ContentVec frames.
        let prep_start = Instant::now();
        let offset = f0_all.len() - t_frames;
        self.last_f0.clear();
        self.last_f0
            .extend_from_slice(&f0_all[offset..offset + t_frames]);
        let transpose = 2.0_f32.powf(transpose_semitones / 12.0);
        let mut pitch = Vec::with_capacity(t_frames);
        let mut pitchf = Vec::with_capacity(t_frames);
        for j in 0..t_frames {
            let f0 = f0_all[offset + j] * transpose;
            pitch.push(dsp::f0_to_coarse(f0));
            pitchf.push(f0);
        }

        // 2b) Duplicate every ContentVec frame twice (torch interpolate scale 2,
        // nearest) to reach the 100 fps generator frame rate. With unvoiced
        // protection active, frames whose raw RMVPE estimate is 0 Hz (unvoiced:
        // consonants, breaths — decided before transposition/interpolation)
        // blend back toward the original ContentVec feature:
        // phone = protect * retrieved_mix + (1 - protect) * original.
        let mut phone = Vec::with_capacity(t_frames * CONTENT_DIM);
        for frame in 0..f_frames {
            let mixed = &embed.data[frame * CONTENT_DIM..(frame + 1) * CONTENT_DIM];
            let original = original_embed
                .as_deref()
                .map(|data| &data[frame * CONTENT_DIM..(frame + 1) * CONTENT_DIM]);
            for sub in 0..2 {
                let t = 2 * frame + sub;
                let weight = match original {
                    Some(_) => protect_weight(self.protect, f0_all[offset + t] <= 0.0),
                    None => 1.0,
                };
                match original {
                    Some(orig) if weight < 1.0 => {
                        for (m, o) in mixed.iter().zip(orig.iter()) {
                            phone.push(weight * m + (1.0 - weight) * o);
                        }
                    }
                    _ => phone.extend_from_slice(mixed),
                }
            }
        }
        // 3) Generator: phone, phone_lengths, pitch, pitchf, ds, rnd -> audio.
        let mut rnd = vec![0.0_f32; LATENT_CHANNELS * t_frames];
        fill_rnd_noise(&mut self.rng, &mut rnd);
        times.pitch_prep_ms = prep_start.elapsed().as_secs_f32() * 1000.0;
        let generator_start = Instant::now();
        let audio = self
            .generator
            .run(&[
                ("phone", OrtInput::f32(&[1, t_frames, CONTENT_DIM], phone)),
                ("phone_lengths", OrtInput::i64(&[1], vec![t_frames as i64])),
                ("pitch", OrtInput::i64(&[1, t_frames], pitch)),
                ("pitchf", OrtInput::f32(&[1, t_frames], pitchf)),
                ("ds", OrtInput::i64(&[1], vec![self.manifest.speaker_id])),
                ("rnd", OrtInput::f32(&[1, LATENT_CHANNELS, t_frames], rnd)),
            ])
            .map_err(|err| RvcError::new(format!("RVC generator: {err}")))?
            .into_iter()
            .next()
            .ok_or_else(|| RvcError::new("RVC generator returned no output"))?;
        times.generator_ms = generator_start.elapsed().as_secs_f32() * 1000.0;
        let expected = t_frames * self.manifest.hop_length;
        if audio.data.len() < expected {
            return Err(RvcError::new(format!(
                "generator returned {} samples; expected {expected} ({t_frames} frames × hop {})",
                audio.data.len(),
                self.manifest.hop_length
            )));
        }

        // 4) Back to the engine sample rate, trimmed/padded to the input length.
        let resample_out_start = Instant::now();
        let mut out = dsp::resample(
            &audio.data[..expected],
            self.manifest.sample_rate,
            engine_rate,
        );
        out.resize(out_len, 0.0);
        if self.rms_mix_rate < 1.0 {
            self.level_match
                .process(input, &mut out, engine_rate as f32, self.rms_mix_rate);
        }
        times.resample_out_ms = resample_out_start.elapsed().as_secs_f32() * 1000.0;
        times.total_ms = total_start.elapsed().as_secs_f32() * 1000.0;
        Ok((out, times))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vc-rvc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn valid_manifest() -> RvcManifest {
        RvcManifest {
            name: "Test voice".to_string(),
            description: "test".to_string(),
            license: "MIT".to_string(),
            consent: "synthetic test voice".to_string(),
            ..Default::default()
        }
    }

    fn write_pack(dir: &Path, manifest: &RvcManifest) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join(RVC_MANIFEST_FILE),
            serde_json::to_string_pretty(manifest).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn manifest_validation_rules() {
        let mut manifest = valid_manifest();
        manifest.validate().unwrap();

        manifest.license.clear();
        assert!(
            manifest.validate().is_err(),
            "validation must fail without a license"
        );
        manifest.license = "MIT".into();

        manifest.consent.clear();
        assert!(
            manifest.validate().is_err(),
            "validation must fail without consent"
        );
        manifest.consent = "own voice".into();

        manifest.hop_length = 333;
        assert!(
            manifest.validate().is_err(),
            "hop length must be sample_rate/100"
        );
        manifest.hop_length = 400;

        manifest.content_dim = 256;
        assert!(manifest.validate().is_err(), "only 768 is supported");
        manifest.content_dim = 768;

        manifest.f0 = false;
        assert!(manifest.validate().is_err(), "nono is not supported yet");
        manifest.f0 = true;

        manifest.generator_file = "../outside.onnx".into();
        assert!(manifest.validate().is_err());
        manifest.generator_file = "voice.onnx".into();
        manifest.validate().unwrap();

        // Optional per-voice target f0: absent means the 210 Hz default.
        assert_eq!(manifest.target_f0, None);
        assert_eq!(manifest.effective_target_f0(), 210.0);
        manifest.target_f0 = Some(240.0);
        manifest.validate().unwrap();
        assert_eq!(manifest.effective_target_f0(), 240.0);
        for bad in [0.0, -100.0, 20.0, 5000.0, f32::NAN, f32::INFINITY] {
            manifest.target_f0 = Some(bad);
            assert!(
                manifest.validate().is_err(),
                "target_f0 {bad} must be rejected"
            );
        }
    }

    #[test]
    fn manifest_target_f0_round_trips_and_is_optional_in_json() {
        let manifest = valid_manifest();
        let json = serde_json::to_string(&manifest).unwrap();
        assert!(!json.contains("target_f0"), "None is omitted: {json}");
        let parsed: RvcManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.target_f0, None);
        let with_target = RvcManifest {
            target_f0: Some(235.0),
            ..manifest
        };
        let json = serde_json::to_string(&with_target).unwrap();
        assert!(json.contains("\"target_f0\":235.0"), "{json}");
        let parsed: RvcManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.target_f0, Some(235.0));
    }

    #[test]
    fn rnd_noise_uses_the_pytorch_posterior_std() {
        // The generator's latent noise must have std 0.66666 (PyTorch
        // `randn * 0.66666`) instead of 1.0, otherwise the generator adds
        // audible breathiness/hoarseness.
        let mut rng = NoiseRng::default();
        let mut rnd = vec![0.0_f32; 40_000];
        fill_rnd_noise(&mut rng, &mut rnd);
        let mean = rnd.iter().sum::<f32>() / rnd.len() as f32;
        let var = rnd.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / rnd.len() as f32;
        let std = var.sqrt();
        assert!(
            (std - 0.66666).abs() < 0.015,
            "rnd std {std} should be close to 0.66666"
        );
        assert!(mean.abs() < 0.02, "rnd mean {mean} should be near zero");
        assert!(rnd.iter().all(|v| v.is_finite()));
        // Same underlying normal draws as the unscaled RNG.
        let mut plain = NoiseRng::default();
        let mut unscaled = vec![0.0_f32; 40_000];
        plain.fill_normal(&mut unscaled);
        for (scaled, raw) in rnd.iter().zip(&unscaled) {
            assert!((scaled - raw * RND_STD_SCALE).abs() < 1e-6);
        }
    }

    #[test]
    fn manifest_load_accepts_utf8_bom() {
        let dir = temp_root("bom");
        let pack = dir.join("voice");
        std::fs::create_dir_all(&pack).unwrap();
        let mut text = String::from("\u{feff}");
        text.push_str(&serde_json::to_string(&valid_manifest()).unwrap());
        std::fs::write(pack.join(RVC_MANIFEST_FILE), text).unwrap();
        let loaded = RvcManifest::load(&pack).unwrap();
        assert_eq!(loaded.name, "Test voice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_finds_valid_packs_and_ignores_invalid_ones() {
        let root = temp_root("discover");
        let rvc = root.join(RVC_DIR);
        write_pack(&rvc.join("voice_a"), &valid_manifest());
        let mut other = valid_manifest();
        other.name = "Other voice".into();
        write_pack(&rvc.join("z_voice"), &other);
        // Folder without rvc.json and folder with an invalid manifest.
        std::fs::create_dir_all(rvc.join("empty")).unwrap();
        std::fs::create_dir_all(rvc.join("invalid")).unwrap();
        std::fs::write(rvc.join("invalid").join(RVC_MANIFEST_FILE), "{ empty").unwrap();

        let entries = discover_rvc_models(&root);
        let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["voice_a", "z_voice"]);
        assert_eq!(entries[1].manifest.name, "Other voice");
        assert_eq!(
            find_rvc_model(&root, "voice_a").unwrap().manifest.name,
            "Test voice"
        );
        assert!(find_rvc_model(&root, "does_not_exist").is_none());
        assert!(discover_rvc_models(&root.join("no_folder")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pipeline_load_reports_missing_model_files() {
        let root = temp_root("missing");
        let pack = root.join("voice");
        write_pack(&pack, &valid_manifest());
        std::fs::write(pack.join("generator.onnx"), b"fake").unwrap();
        let shared = root.join("base");
        std::fs::create_dir_all(&shared).unwrap();
        let err = match RvcPipeline::load_from_pack(&pack, &shared, Backend::Cpu) {
            Ok(_) => panic!("missing base files should fail"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("not found"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
