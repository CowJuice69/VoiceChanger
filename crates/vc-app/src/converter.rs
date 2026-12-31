//! Voice conversion helpers for the "Converter" tab.
//!
//! VoiceChanger loads RVC voices as ONNX generators + `rvc.json`. Most models
//! shared online are `.pth` checkpoints (RVC WebUI / Applio) plus a FAISS
//! `.index`; converting them needs PyTorch, so the app downloads an optional
//! *converter pack* (embeddable Python + PyTorch CPU + the RVC exporter
//! sources) once and runs it in a child process, headless. Already-converted
//! `.onnx` generators can be installed directly without the pack.

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;

/// File name of the converter pack attached to the GitHub release.
pub const PACK_FILE_NAME: &str = "VoiceChanger-Converter-Pack-0.8.0-beta.11-windows-x64.zip";
/// Download URL of the converter pack (same release as the app).
pub const PACK_URL: &str = "https://github.com/CowJuice69/VoiceChanger/releases/download/v0.8.0-beta.11/VoiceChanger-Converter-Pack-0.8.0-beta.11-windows-x64.zip";
/// Pinned size (bytes) of the converter pack zip.
pub const PACK_SIZE: u64 = 212_250_761;
/// Pinned SHA-256 (lowercase hex) of the converter pack zip.
pub const PACK_SHA256: &str = "a255d2d376baf1bd4bedc6eeaa22f1bda36907904d3fd0e2c41f74b7ebc1ea13";

/// Marker written inside the pack folder after a successful extraction.
const INSTALLED_MARKER: &str = ".installed";

/// Folder that holds the optional converter pack (`<data_dir>/converter`).
pub fn pack_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("converter")
}

fn python_exe(pack_dir: &Path) -> PathBuf {
    pack_dir.join("python").join("python.exe")
}

fn script_path(pack_dir: &Path) -> PathBuf {
    pack_dir.join("convert_pth.py")
}

/// True when the converter pack has been downloaded and extracted completely.
pub fn pack_installed(data_dir: &Path) -> bool {
    let dir = pack_dir(data_dir);
    dir.join(INSTALLED_MARKER).is_file()
        && python_exe(&dir).is_file()
        && script_path(&dir).is_file()
}

/// Outcome of a converter pack download attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackDownloadOutcome {
    /// Download, extraction and final checks finished.
    Installed,
    /// The user cancelled; partial data is kept so a later call resumes.
    Cancelled,
}

/// Full path of the converter pack zip inside the data folder.
pub fn pack_zip_path(data_dir: &Path) -> PathBuf {
    pack_dir(data_dir).join(PACK_FILE_NAME)
}

/// Bytes already downloaded for a paused converter pack: the `.part` size, or
/// `PACK_SIZE` when the zip finished downloading and only extraction is left.
pub fn pack_resume_bytes(data_dir: &Path) -> u64 {
    let zip = pack_zip_path(data_dir);
    let zip_len = fs::metadata(&zip).ok().map(|meta| meta.len());
    let part_len = fs::metadata(vc_rvc::part_path(&zip))
        .ok()
        .map(|meta| meta.len());
    resume_bytes(zip_len, part_len)
}

fn resume_bytes(zip_len: Option<u64>, part_len: Option<u64>) -> u64 {
    if zip_len == Some(PACK_SIZE) && PACK_SIZE > 0 {
        PACK_SIZE
    } else {
        part_len.unwrap_or(0).min(PACK_SIZE)
    }
}

/// Downloads and extracts the converter pack into `<data_dir>/converter`.
///
/// `progress(phase, done, total)` is called while downloading (and once with
/// `total == 0` when extracting). The zip is verified against the pinned
/// SHA-256 and size before anything is extracted, then deleted.
///
/// The download is resumable and cancellable: setting `cancel` stops the
/// transfer (or extraction) and returns `Ok(PackDownloadOutcome::Cancelled)`
/// while keeping the partial zip (`.part`) so the next call resumes from it.
pub fn download_and_extract_pack(
    data_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&'static str, u64, u64),
) -> Result<PackDownloadOutcome, String> {
    if PACK_SIZE == 0 || PACK_SHA256.is_empty() {
        return Err("the converter pack is not configured in this build".to_string());
    }
    let dir = pack_dir(data_dir);
    fs::create_dir_all(&dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    let _ = fs::remove_file(dir.join(INSTALLED_MARKER));
    let zip_path = pack_zip_path(data_dir);
    let is_cancelled = || cancel.load(Ordering::Relaxed);

    // A complete zip left by an interrupted extraction is verified and reused.
    let zip_ready = fs::metadata(&zip_path).ok().map(|meta| meta.len()) == Some(PACK_SIZE)
        && vc_rvc::verify_file(&zip_path, PACK_SHA256);
    if !zip_ready {
        if is_cancelled() {
            return Ok(PackDownloadOutcome::Cancelled);
        }
        let result = vc_rvc::download_verified_with(
            PACK_URL,
            &zip_path,
            PACK_SHA256,
            PACK_SIZE,
            Some(cancel),
            &mut |done, total| {
                progress("Downloading converter pack", done, total);
            },
        );
        match result {
            Ok(()) => {}
            Err(_) if is_cancelled() => return Ok(PackDownloadOutcome::Cancelled),
            Err(err) => return Err(err.to_string()),
        }
    }
    if is_cancelled() {
        return Ok(PackDownloadOutcome::Cancelled);
    }

    progress("Extracting converter pack", 0, 0);
    match extract_zip(&zip_path, &dir, cancel)? {
        true => {}
        false => return Ok(PackDownloadOutcome::Cancelled),
    }
    let _ = fs::remove_file(&zip_path);

    if !python_exe(&dir).is_file() || !script_path(&dir).is_file() {
        return Err("the converter pack is incomplete (missing python/ or convert_pth.py)".into());
    }
    fs::write(dir.join(INSTALLED_MARKER), format!("{PACK_SHA256}\n"))
        .map_err(|err| format!("could not mark the converter pack as installed: {err}"))?;
    Ok(PackDownloadOutcome::Installed)
}

/// Extracts `zip_path` into `dest`. Returns `Ok(false)` when cancelled between
/// entries (the zip is kept so the extraction can be retried).
fn extract_zip(zip_path: &Path, dest: &Path, cancel: &AtomicBool) -> Result<bool, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }
    let file =
        File::open(zip_path).map_err(|err| format!("could not open the converter pack: {err}"))?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|err| format!("invalid converter pack zip: {err}"))?;
    for index in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("invalid converter pack entry: {err}"))?;
        // `enclosed_name` rejects absolute paths and `..` components.
        let Some(relative) = entry.enclosed_name().map(|path| path.to_path_buf()) else {
            continue;
        };
        let out_path = dest.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|err| format!("could not create {}: {err}", out_path.display()))?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
        }
        let mut out_file = File::create(&out_path)
            .map_err(|err| format!("could not create {}: {err}", out_path.display()))?;
        io::copy(&mut entry, &mut out_file)
            .map_err(|err| format!("could not extract {}: {err}", out_path.display()))?;
    }
    Ok(true)
}

/// Metadata written by `convert_pth.py` next to the exported ONNX file.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConvertMeta {
    pub version: String,
    pub f0: bool,
    pub sample_rate: u32,
    pub hop_length: u32,
    pub speakers: u32,
}

impl ConvertMeta {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != "v2" {
            return Err(format!(
                "unsupported RVC version '{}' — VoiceChanger needs RVC v2",
                self.version
            ));
        }
        if !self.f0 {
            return Err("models without f0 (nono) are not supported by VoiceChanger".to_string());
        }
        if !matches!(self.sample_rate, 40_000 | 48_000) {
            return Err(format!(
                "unsupported sample rate {} Hz — VoiceChanger supports RVC v2 40 kHz and 48 kHz models",
                self.sample_rate
            ));
        }
        if self.hop_length != self.sample_rate / 100 {
            return Err(format!(
                "unexpected hop length {} for {} Hz (expected {})",
                self.hop_length,
                self.sample_rate,
                self.sample_rate / 100
            ));
        }
        Ok(())
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let meta: Self = serde_json::from_str(text)
            .map_err(|err| format!("invalid converter metadata: {err}"))?;
        meta.validate()?;
        Ok(meta)
    }
}

/// Extracts the most useful line from the converter's output (the `ERROR:`
/// line when present, otherwise the last non-empty line).
fn error_from_output(stderr: &str, stdout: &str) -> Option<String> {
    for text in [stderr, stdout] {
        if let Some(line) = text.lines().rev().find(|line| line.contains("ERROR:")) {
            let cleaned = line
                .split_once("ERROR:")
                .map(|(_, rest)| rest.trim())
                .unwrap_or(line.trim());
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    for text in [stderr, stdout] {
        if let Some(line) = text.lines().rev().find(|line| !line.trim().is_empty()) {
            return Some(line.trim().to_string());
        }
    }
    None
}

/// Converts an RVC v2 `.pth` checkpoint to ONNX by running the converter pack.
/// Blocking: call it from a background thread.
pub fn convert_pth(
    data_dir: &Path,
    input: &Path,
    output_onnx: &Path,
    meta_path: &Path,
) -> Result<ConvertMeta, String> {
    if !pack_installed(data_dir) {
        return Err("the converter pack is not installed yet".to_string());
    }
    let dir = pack_dir(data_dir);
    let mut command = Command::new(python_exe(&dir));
    command
        .arg(script_path(&dir))
        .arg("--input")
        .arg(input)
        .arg("--output")
        .arg(output_onnx)
        .arg("--meta")
        .arg(meta_path)
        .current_dir(&dir)
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let result = command
        .output()
        .map_err(|err| format!("could not run the converter: {err}"))?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let stdout = String::from_utf8_lossy(&result.stdout);
        let message = error_from_output(&stderr, &stdout)
            .unwrap_or_else(|| format!("the converter exited with {}", result.status));
        return Err(message);
    }
    if !output_onnx.is_file() || fs::metadata(output_onnx).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err("the converter finished but produced no ONNX file".to_string());
    }
    let text = fs::read_to_string(meta_path)
        .map_err(|err| format!("could not read the converter metadata: {err}"))?;
    ConvertMeta::from_json(&text)
}

/// Builds the manifest for a voice converted from `.pth` metadata.
pub fn manifest_from_meta(
    name: &str,
    license: &str,
    consent: &str,
    meta: &ConvertMeta,
) -> Result<vc_rvc::RvcManifest, String> {
    meta.validate()?;
    let manifest = vc_rvc::RvcManifest {
        name: name.trim().to_string(),
        description: format!(
            "RVC v2 {} kHz voice converted from a .pth checkpoint with the VoiceChanger converter.",
            meta.sample_rate / 1000
        ),
        license: license.trim().to_string(),
        consent: consent.trim().to_string(),
        sample_rate: meta.sample_rate,
        hop_length: meta.hop_length as usize,
        content_dim: 768,
        speaker_id: 0,
        f0: true,
        generator_file: "generator.onnx".to_string(),
        index_file: None,
        target_f0: None,
    };
    manifest.validate().map_err(|err| err.to_string())?;
    Ok(manifest)
}

/// Builds the manifest for an already-exported ONNX generator.
pub fn manifest_for_onnx(
    name: &str,
    license: &str,
    consent: &str,
    sample_rate: u32,
) -> Result<vc_rvc::RvcManifest, String> {
    if !matches!(sample_rate, 40_000 | 48_000) {
        return Err(format!("unsupported sample rate {sample_rate} Hz"));
    }
    let manifest = vc_rvc::RvcManifest {
        name: name.trim().to_string(),
        description: format!(
            "ONNX generator imported in VoiceChanger ({} kHz).",
            sample_rate / 1000
        ),
        license: license.trim().to_string(),
        consent: consent.trim().to_string(),
        sample_rate,
        hop_length: (sample_rate / 100) as usize,
        content_dim: 768,
        speaker_id: 0,
        f0: true,
        generator_file: "generator.onnx".to_string(),
        index_file: None,
        target_f0: None,
    };
    manifest.validate().map_err(|err| err.to_string())?;
    Ok(manifest)
}

/// Finds a FAISS `.index` file next to a model file (an `.index` in the same
/// folder, `added_*` preferred) so it can be installed with the voice.
pub fn find_sibling_index(model_path: &Path) -> Option<PathBuf> {
    vc_rvc::find_index_in_dir(model_path.parent()?)
}

/// Turns a display name into a safe folder id (`egirl`, `my-voice`, ...).
pub fn slugify(name: &str) -> String {
    fn fold(ch: char) -> char {
        match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ý' | 'ÿ' => 'y',
            other => other,
        }
    }
    let mut out = String::new();
    let mut last_dash = true;
    for ch in name.chars() {
        let lower = fold(ch.to_ascii_lowercase());
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    let limited: String = trimmed.chars().take(40).collect();
    let limited = limited.trim_end_matches('-').to_string();
    if limited.is_empty() {
        "voice".to_string()
    } else {
        limited
    }
}

/// Installs a voice pack under `<models_root>/rvc/<id>/` (`generator.onnx` +
/// `rvc.json`, plus the optional FAISS `.index` copied as `index_source`) and
/// returns the new folder id. Existing voices are never overwritten: a `-2`,
/// `-3`, ... suffix is added when the id is taken.
pub fn install_voice(
    models_root: &Path,
    name: &str,
    onnx_source: &Path,
    manifest: &vc_rvc::RvcManifest,
    index_source: Option<&Path>,
) -> Result<String, String> {
    manifest.validate().map_err(|err| err.to_string())?;
    let index_name = match index_source {
        Some(path) => Some(
            path.file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| "invalid FAISS index file name".to_string())?
                .to_string(),
        ),
        None => None,
    };
    let rvc_dir = models_root.join(vc_rvc::RVC_DIR);
    fs::create_dir_all(&rvc_dir)
        .map_err(|err| format!("could not create {}: {err}", rvc_dir.display()))?;
    let base = slugify(name);
    let mut id = base.clone();
    let mut suffix = 2;
    while rvc_dir.join(&id).exists() {
        id = format!("{base}-{suffix}");
        suffix += 1;
    }
    let dir = rvc_dir.join(&id);
    fs::create_dir_all(&dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    let result = (|| -> Result<(), String> {
        let generator = dir.join("generator.onnx");
        fs::copy(onnx_source, &generator)
            .map_err(|err| format!("could not copy the ONNX model into the voice folder: {err}"))?;
        let stored = vc_rvc::RvcManifest {
            generator_file: "generator.onnx".to_string(),
            index_file: index_name.clone(),
            ..manifest.clone()
        };
        stored.validate().map_err(|err| err.to_string())?;
        let json = serde_json::to_string_pretty(&stored)
            .map_err(|err| format!("could not serialize rvc.json: {err}"))?;
        fs::write(dir.join(vc_rvc::RVC_MANIFEST_FILE), json)
            .map_err(|err| format!("could not write rvc.json: {err}"))?;
        if let (Some(index_path), Some(index_name)) = (index_source, index_name.as_deref()) {
            fs::copy(index_path, dir.join(index_name)).map_err(|err| {
                format!("could not copy the FAISS index into the voice folder: {err}")
            })?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_dir_all(&dir);
        return Err(err);
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vc-conv-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slugify_folds_accents_and_separators() {
        assert_eq!(slugify("Egirl"), "egirl");
        assert_eq!(slugify("  My Voice (RVC v2 48k)  "), "my-voice-rvc-v2-48k");
        assert_eq!(slugify("Coração Ação"), "coracao-acao");
        assert_eq!(slugify("!!!"), "voice");
        assert!(slugify(&"a".repeat(80)).len() <= 40);
    }

    #[test]
    fn convert_meta_validation() {
        let good = r#"{"version":"v2","f0":true,"sample_rate":48000,"hop_length":480,"speakers":109,"onnx_bytes":1}"#;
        let meta = ConvertMeta::from_json(good).unwrap();
        assert_eq!(meta.sample_rate, 48000);
        assert_eq!(meta.hop_length, 480);
        // 40 kHz is accepted too.
        let meta40 = ConvertMeta::from_json(
            r#"{"version":"v2","f0":true,"sample_rate":40000,"hop_length":400,"speakers":2}"#,
        )
        .unwrap();
        assert_eq!(meta40.sample_rate, 40000);
        // v1, nono, wrong rate and wrong hop are rejected.
        assert!(
            ConvertMeta::from_json(
                r#"{"version":"v1","f0":true,"sample_rate":40000,"hop_length":400,"speakers":1}"#
            )
            .is_err()
        );
        assert!(
            ConvertMeta::from_json(
                r#"{"version":"v2","f0":false,"sample_rate":40000,"hop_length":400,"speakers":1}"#
            )
            .is_err()
        );
        assert!(
            ConvertMeta::from_json(
                r#"{"version":"v2","f0":true,"sample_rate":32000,"hop_length":320,"speakers":1}"#
            )
            .is_err()
        );
        assert!(
            ConvertMeta::from_json(
                r#"{"version":"v2","f0":true,"sample_rate":48000,"hop_length":400,"speakers":1}"#
            )
            .is_err()
        );
    }

    #[test]
    fn manifests_are_valid_and_require_declarations() {
        let meta = ConvertMeta {
            version: "v2".into(),
            f0: true,
            sample_rate: 48000,
            hop_length: 480,
            speakers: 109,
        };
        let manifest = manifest_from_meta("Egirl", "MIT", "my own voice", &meta).unwrap();
        assert_eq!(manifest.hop_length, 480);
        assert_eq!(manifest.generator_file, "generator.onnx");
        assert_eq!(manifest.content_dim, 768);
        assert!(manifest_from_meta("Egirl", "  ", "consent", &meta).is_err());
        assert!(manifest_from_meta("", "MIT", "consent", &meta).is_err());

        let onnx = manifest_for_onnx("Voice", "CC-BY-4.0", "consent", 40000).unwrap();
        assert_eq!(onnx.sample_rate, 40000);
        assert_eq!(onnx.hop_length, 400);
        assert!(manifest_for_onnx("Voice", "MIT", "consent", 32000).is_err());
    }

    #[test]
    fn install_voice_creates_pack_and_unique_ids() {
        let root = temp_dir("install");
        let src_dir = temp_dir("src");
        let fake_onnx = src_dir.join("model.onnx");
        fs::write(&fake_onnx, b"onnx-bytes").unwrap();
        let manifest = manifest_for_onnx("My Voice!", "MIT", "own voice", 48000).unwrap();

        let id = install_voice(&root, "My Voice!", &fake_onnx, &manifest, None).unwrap();
        assert_eq!(id, "my-voice");
        let dir = root.join("rvc").join(&id);
        assert_eq!(fs::read(dir.join("generator.onnx")).unwrap(), b"onnx-bytes");
        let stored = vc_rvc::RvcManifest::load(&dir).unwrap();
        assert_eq!(stored.name, "My Voice!");
        assert_eq!(stored.sample_rate, 48000);
        assert_eq!(stored.index_file, None);

        // A sibling .index can be installed with the voice.
        let index_src = src_dir.join("added_IVF4_Flat_nprobe_1_my_voice.index");
        fs::write(&index_src, b"index-bytes").unwrap();
        assert_eq!(
            find_sibling_index(&fake_onnx).unwrap().file_name().unwrap(),
            "added_IVF4_Flat_nprobe_1_my_voice.index"
        );
        let id2 =
            install_voice(&root, "My Voice!", &fake_onnx, &manifest, Some(&index_src)).unwrap();
        assert_eq!(id2, "my-voice-2");
        let dir2 = root.join("rvc").join("my-voice-2");
        assert_eq!(
            fs::read(dir2.join("added_IVF4_Flat_nprobe_1_my_voice.index")).unwrap(),
            b"index-bytes"
        );
        let stored2 = vc_rvc::RvcManifest::load(&dir2).unwrap();
        assert_eq!(
            stored2.index_file.as_deref(),
            Some("added_IVF4_Flat_nprobe_1_my_voice.index")
        );

        // A third voice with the same name gets another suffix instead of overwriting.
        let id3 = install_voice(&root, "My Voice!", &fake_onnx, &manifest, None).unwrap();
        assert_eq!(id3, "my-voice-3");
        assert!(
            root.join("rvc")
                .join("my-voice-3")
                .join("rvc.json")
                .is_file()
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&src_dir);
    }

    #[test]
    fn pack_is_not_installed_in_an_empty_data_dir() {
        let dir = temp_dir("pack");
        assert!(!pack_installed(&dir));
        // A partial folder without the marker is not considered installed.
        fs::create_dir_all(pack_dir(&dir).join("python")).unwrap();
        fs::write(python_exe(&pack_dir(&dir)), b"x").unwrap();
        fs::write(script_path(&pack_dir(&dir)), b"x").unwrap();
        assert!(!pack_installed(&dir));
        fs::write(pack_dir(&dir).join(INSTALLED_MARKER), b"x").unwrap();
        assert!(pack_installed(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_extraction_writes_nested_files() {
        use std::io::Write;

        let dir = temp_dir("zip");
        let zip_path = dir.join("pack.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            writer.add_directory("python/", options).unwrap();
            writer.start_file("python/python.exe", options).unwrap();
            writer.write_all(b"exe").unwrap();
            writer.start_file("convert_pth.py", options).unwrap();
            writer.write_all(b"script").unwrap();
            writer.finish().unwrap();
        }
        let dest = dir.join("out");
        let cancel = AtomicBool::new(false);
        assert!(extract_zip(&zip_path, &dest, &cancel).unwrap());
        assert_eq!(
            fs::read(dest.join("python").join("python.exe")).unwrap(),
            b"exe"
        );
        assert_eq!(fs::read(dest.join("convert_pth.py")).unwrap(), b"script");

        // A cancelled extraction stops before writing anything and reports it.
        let dest2 = dir.join("out-cancelled");
        let cancelled = AtomicBool::new(true);
        assert!(!extract_zip(&zip_path, &dest2, &cancelled).unwrap());
        assert!(!dest2.join("convert_pth.py").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_resume_bytes_and_cancelled_download() {
        // Pure resume arithmetic: a full-size zip means only extraction is left.
        assert_eq!(resume_bytes(None, None), 0);
        assert_eq!(resume_bytes(None, Some(4_000)), 4_000);
        assert_eq!(resume_bytes(Some(10), Some(4_000)), 4_000);
        assert_eq!(resume_bytes(Some(PACK_SIZE), None), PACK_SIZE);
        assert_eq!(resume_bytes(None, Some(PACK_SIZE + 99)), PACK_SIZE);

        let dir = temp_dir("resume");
        assert_eq!(pack_resume_bytes(&dir), 0);
        let zip = pack_zip_path(&dir);
        fs::create_dir_all(pack_dir(&dir)).unwrap();
        let part = vc_rvc::part_path(&zip);
        fs::write(&part, vec![0u8; 1_500]).unwrap();
        assert_eq!(pack_resume_bytes(&dir), 1_500);
        fs::write(&zip, vec![0u8; 10]).unwrap();
        // Tiny (incomplete) zip is ignored; the .part still counts.
        assert_eq!(pack_resume_bytes(&dir), 1_500);

        // An already-cancelled download returns immediately without network.
        let cancel = AtomicBool::new(true);
        let mut called = false;
        let outcome =
            download_and_extract_pack(&dir, &cancel, &mut |_, _, _| called = true).unwrap();
        assert_eq!(outcome, PackDownloadOutcome::Cancelled);
        assert!(!called);
        assert!(part.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "network: downloads the ~212 MB converter pack from the GitHub release"]
    fn downloads_and_extracts_pack_from_release() {
        let dir = temp_dir("pack-net");
        let cancel = AtomicBool::new(false);
        let mut last = 0u64;
        let outcome = download_and_extract_pack(&dir, &cancel, &mut |phase, done, _total| {
            if phase == "Downloading converter pack" && done > last {
                last = done;
            }
        })
        .unwrap();
        assert_eq!(outcome, PackDownloadOutcome::Installed);
        assert!(pack_installed(&dir));
        let pack = pack_dir(&dir);
        assert!(python_exe(&pack).is_file());
        assert!(script_path(&pack).is_file());
        assert!(
            pack.join("infer")
                .join("lib")
                .join("infer_pack")
                .join("models_onnx.py")
                .is_file()
        );
        assert!(last > 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converter_error_line_is_extracted() {
        let err = "Traceback...\nERROR: this model has no pitch input (f0)\nmore";
        assert_eq!(
            error_from_output(err, "").as_deref(),
            Some("this model has no pitch input (f0)")
        );
        assert_eq!(
            error_from_output("", "last line\n").as_deref(),
            Some("last line")
        );
        assert_eq!(error_from_output("", "  \n"), None);
    }
}
