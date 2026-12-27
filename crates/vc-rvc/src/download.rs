//! Downloader for the shared RVC base models (ContentVec 768 + RMVPE ONNX),
//! with pinned SHA-256 and size verification.
//!
//! Voice models are not downloaded automatically here: only the generic base
//! models (MIT-tagged Hugging Face repositories) are fetched on demand. Users
//! place voice packs under `<models_root>/rvc/<id>/` with their own `rvc.json`
//! declaring license and consent.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{BASE_CONTENTVEC_FILE, BASE_RMVPE_FILE, RvcError};

/// One file the RVC pipeline needs from the network.
#[derive(Clone, Copy, Debug)]
pub struct RemoteFile {
    /// File name written into the base models folder.
    pub name: &'static str,
    pub url: &'static str,
    /// Expected SHA-256 (lowercase hex) of the downloaded file.
    pub sha256: &'static str,
    /// Expected size in bytes.
    pub size: u64,
    /// Human-readable origin/license note.
    pub origin: &'static str,
}

/// Shared base models used by every RVC voice pack.
pub const BASE_FILES: &[RemoteFile] = &[
    RemoteFile {
        name: BASE_RMVPE_FILE,
        url: "https://huggingface.co/ohnoitsaninja/rvc-base-onnx/resolve/main/assets/rmvpe.onnx",
        sha256: "5370e71ac80af8b4b7c793d27efd51fd8bf962de3a7ede0766dac0befa3660fd",
        size: 361_688_443,
        origin: "ohnoitsaninja/rvc-base-onnx (MIT; original RVC/RMVPE/HuBERT authors)",
    },
    RemoteFile {
        name: BASE_CONTENTVEC_FILE,
        url: "https://huggingface.co/ozada/onnx_rvc/resolve/main/vec-768-layer-12.onnx",
        sha256: "b3886e7dff1495cda514f94f4680a7b1261e05d6929f5c764cdb17934b413c2a",
        size: 377_655_729,
        origin: "ozada/onnx_rvc (MIT-tagged; original ContentVec authors)",
    },
];

/// State of one base model file on disk.
#[derive(Clone, Debug)]
pub struct BaseFileStatus {
    pub file: &'static RemoteFile,
    pub present: bool,
    pub verified: bool,
}

/// Lowercase hex SHA-256 of a file (streamed in 128 KiB chunks).
pub fn sha256_file(path: &Path) -> Result<String, RvcError> {
    let mut file = File::open(path)
        .map_err(|err| RvcError::new(format!("failed to open {}: {err}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 128 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|err| RvcError::new(format!("failed to read {}: {err}", path.display())))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// True when `path` exists and its SHA-256 matches `expected_sha256`.
pub fn verify_file(path: &Path, expected_sha256: &str) -> bool {
    path.is_file()
        && matches!(sha256_file(path), Ok(hash) if hash.eq_ignore_ascii_case(expected_sha256))
}

/// Checks which base model files are present and valid.
pub fn base_model_status(shared_dir: &Path) -> Vec<BaseFileStatus> {
    BASE_FILES
        .iter()
        .map(|file| {
            let path = shared_dir.join(file.name);
            let present = path.is_file();
            let verified = present && verify_file(&path, file.sha256);
            BaseFileStatus {
                file,
                present,
                verified,
            }
        })
        .collect()
}

/// True when every base model file is present and passes SHA-256 verification.
pub fn base_models_ready(shared_dir: &Path) -> bool {
    base_model_status(shared_dir)
        .iter()
        .all(|status| status.verified)
}

/// Downloads `url` to `dest` via a `.part` temp file, verifying SHA-256 and
/// size before replacing `dest`. `progress(downloaded, total)` is called
/// periodically (every ~128 KiB).
pub fn download_verified(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    expected_size: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), RvcError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| RvcError::new(format!("failed to create {}: {err}", parent.display())))?;
    }
    let part = dest.with_extension("part");
    let response = ureq::get(url)
        .call()
        .map_err(|err| RvcError::new(format!("failed to download {url}: {err}")))?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(expected_size);
    let mut reader = response.into_reader();
    let mut file = File::create(&part)
        .map_err(|err| RvcError::new(format!("failed to create {}: {err}", part.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 128 * 1024];
    let mut downloaded = 0u64;
    let result: Result<(), RvcError> = (|| {
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|err| RvcError::new(format!("network error while downloading {url}: {err}")))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|err| {
                RvcError::new(format!("failed to write {}: {err}", part.display()))
            })?;
            hasher.update(&buf[..n]);
            downloaded += n as u64;
            progress(downloaded, total.max(expected_size));
        }
        file.flush()
            .map_err(|err| RvcError::new(format!("failed to write {}: {err}", part.display())))?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = result {
        let _ = std::fs::remove_file(&part);
        return Err(err);
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        let _ = std::fs::remove_file(&part);
        return Err(RvcError::new(format!(
            "SHA-256 mismatch for {} (expected {expected_sha256}, got {actual}); download discarded",
            dest.display()
        )));
    }
    if expected_size > 0 && downloaded != expected_size {
        let _ = std::fs::remove_file(&part);
        return Err(RvcError::new(format!(
            "size mismatch for {} (expected {expected_size} bytes, got {downloaded})",
            dest.display()
        )));
    }
    std::fs::rename(&part, dest).map_err(|err| {
        RvcError::new(format!(
            "failed to move {} to {}: {err}",
            part.display(),
            dest.display()
        ))
    })?;
    Ok(())
}

/// Ensures every shared base model is present and verified, downloading the
/// missing/invalid ones. `progress(file_name, downloaded, total)` is called
/// during downloads.
pub fn ensure_base_models(
    shared_dir: &Path,
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<(), RvcError> {
    for file in BASE_FILES {
        let dest = shared_dir.join(file.name);
        if verify_file(&dest, file.sha256) {
            progress(file.name, file.size, file.size);
            continue;
        }
        download_verified(
            file.url,
            &dest,
            file.sha256,
            file.size,
            &mut |done, total| {
                progress(file.name, done, total);
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_verify_behave_as_expected() {
        let dir = std::env::temp_dir().join(format!("vc-rvc-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.bin");
        std::fs::write(&path, b"vc-rvc test content").unwrap();
        let hash = sha256_file(&path).unwrap();
        assert_eq!(hash.len(), 64);
        assert!(
            hash.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert!(verify_file(&path, &hash));
        assert!(verify_file(&path, &hash.to_uppercase()));
        assert!(!verify_file(&path, "00"));
        assert!(!verify_file(&dir.join("missing.bin"), &hash));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn base_files_are_well_formed() {
        assert_eq!(BASE_FILES.len(), 2);
        for file in BASE_FILES {
            assert!(file.url.starts_with("https://"));
            assert_eq!(file.sha256.len(), 64);
            assert!(file.size > 100_000_000);
            assert!(!file.origin.is_empty());
        }
        assert!(BASE_FILES.iter().any(|f| f.name == BASE_RMVPE_FILE));
        assert!(BASE_FILES.iter().any(|f| f.name == BASE_CONTENTVEC_FILE));
    }

    /// Live network test (ignored by default): downloads a tiny text file from
    /// Hugging Face, rejects a wrong hash and accepts the pinned hash.
    #[test]
    #[ignore]
    fn download_verified_live_small_file() {
        let dir = std::env::temp_dir().join(format!("vc-rvc-live-{}", std::process::id()));
        let dest = dir.join("sha.txt");
        let url = "https://huggingface.co/ohnoitsaninja/rvc-base-onnx/resolve/main/SHA256SUMS.txt";
        let expected = "fa915dd135c64d3735423071b9496e15cfecb4451a8f5c27437aae7e9d3a435f";
        // Wrong hash must be rejected and leave no destination file behind.
        let err = download_verified(url, &dest, "00", 540, &mut |_, _| {});
        assert!(err.is_err(), "hash errado deveria falhar");
        assert!(!dest.exists());
        // Correct hash downloads and verifies.
        let mut calls = 0u32;
        download_verified(url, &dest, expected, 540, &mut |_, _| calls += 1).unwrap();
        assert!(calls >= 1);
        assert!(verify_file(&dest, expected));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
