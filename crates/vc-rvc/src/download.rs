//! Downloader for the shared RVC base models (ContentVec 768 + RMVPE ONNX),
//! with pinned SHA-256 and size verification.
//!
//! Voice models are not downloaded automatically here: only the generic base
//! models (MIT-tagged Hugging Face repositories) are fetched on demand. Users
//! place voice packs under `<models_root>/rvc/<id>/` with their own `rvc.json`
//! declaring license and consent.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::{BASE_CONTENTVEC_FILE, BASE_RMVPE_FILE, RvcError};

/// Longest wait for more data before a download fails. `ureq` waits forever by
/// default, which would hang on a stalled server and never notice a cancel.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// HTTP agent for large downloads: connecting and every single read have a
/// deadline, the transfer as a whole does not.
pub fn download_agent() -> ureq::Agent {
    agent_with_read_timeout(READ_TIMEOUT)
}

fn agent_with_read_timeout(read_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(read_timeout)
        .build()
}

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

/// Temporary file used while downloading `dest` (`*.part`). It is kept when a
/// download is cancelled or a network error interrupts it so the transfer can
/// resume where it stopped, and deleted when verification fails.
pub fn part_path(dest: &Path) -> PathBuf {
    dest.with_extension("part")
}

/// Downloads `url` to `dest` via a `.part` temp file, verifying SHA-256 and
/// size before replacing `dest`. `progress(downloaded, total)` is called
/// periodically (every ~128 KiB).
///
/// This is the non-resumable wrapper around [`download_verified_with`].
pub fn download_verified(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    expected_size: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), RvcError> {
    download_verified_with(url, dest, expected_sha256, expected_size, None, progress)
}

/// Resumable, cancellable variant of [`download_verified`].
///
/// If a `.part` file from an earlier attempt exists it is hashed and the
/// transfer continues from its length with an HTTP `Range` request (servers
/// that ignore `Range` simply restart the download from zero). When `cancel`
/// becomes `true` the transfer stops cleanly, keeping the `.part` file so a
/// later call resumes from the same point. A SHA-256 or size mismatch discards
/// the `.part` file.
pub fn download_verified_with(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    expected_size: u64,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), RvcError> {
    let agent = download_agent();
    download_with_agent(
        &agent,
        url,
        dest,
        expected_sha256,
        expected_size,
        cancel,
        progress,
    )
}

fn download_with_agent(
    agent: &ureq::Agent,
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    expected_size: u64,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), RvcError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| RvcError::new(format!("failed to create {}: {err}", parent.display())))?;
    }
    let part = part_path(dest);
    let is_cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));

    // Hash any partial data so the checksum covers the resumed transfer too.
    let mut hasher = Sha256::new();
    let mut offset = 0u64;
    if part.is_file() {
        let mut existing = File::open(&part)
            .map_err(|err| RvcError::new(format!("failed to open {}: {err}", part.display())))?;
        let mut buf = [0u8; 128 * 1024];
        loop {
            let n = existing.read(&mut buf).map_err(|err| {
                RvcError::new(format!("failed to read {}: {err}", part.display()))
            })?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            offset += n as u64;
        }
    }
    if expected_size > 0 && offset > expected_size {
        let _ = std::fs::remove_file(&part);
        hasher = Sha256::new();
        offset = 0;
    }
    let mut downloaded = offset;

    // A complete `.part` needs no (more) network: just verify and move it.
    let already_complete = expected_size > 0 && downloaded == expected_size;
    if !already_complete {
        if is_cancelled() {
            return Err(RvcError::new("download cancelled"));
        }
        let mut request = agent.get(url);
        if offset > 0 {
            request = request.set("Range", &format!("bytes={offset}-"));
        }
        let response = request
            .call()
            .map_err(|err| RvcError::new(format!("failed to download {url}: {err}")))?;
        let status = response.status();
        let content_len = response
            .header("Content-Length")
            .and_then(|value| value.parse::<u64>().ok());
        let mut append = false;
        if offset > 0 {
            if status == 206 {
                let starts_at_offset = response
                    .header("Content-Range")
                    .map(|value| value.trim_start().starts_with(&format!("bytes {offset}-")))
                    .unwrap_or(true);
                if starts_at_offset {
                    append = true;
                } else {
                    // Unexpected range: start over instead of corrupting the file.
                    offset = 0;
                    downloaded = 0;
                    hasher = Sha256::new();
                }
            } else {
                // The server ignored `Range` and sent the whole file again.
                offset = 0;
                downloaded = 0;
                hasher = Sha256::new();
            }
        }
        let total = match content_len {
            Some(len) if append => offset + len,
            Some(len) => len,
            None => expected_size,
        }
        .max(expected_size)
        .max(downloaded);
        let mut file = if append {
            OpenOptions::new().append(true).open(&part)
        } else {
            File::create(&part)
        }
        .map_err(|err| RvcError::new(format!("failed to create {}: {err}", part.display())))?;
        let mut reader = response.into_reader();
        let mut buf = [0u8; 128 * 1024];
        loop {
            if is_cancelled() {
                let _ = file.flush();
                return Err(RvcError::new("download cancelled"));
            }
            let n = match reader.read(&mut buf) {
                Ok(n) => n,
                Err(err) => {
                    let _ = file.flush();
                    return Err(RvcError::new(format!(
                        "network error while downloading {url}: {err}"
                    )));
                }
            };
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|err| {
                RvcError::new(format!("failed to write {}: {err}", part.display()))
            })?;
            hasher.update(&buf[..n]);
            downloaded += n as u64;
            progress(downloaded, total.max(downloaded));
        }
        file.flush()
            .map_err(|err| RvcError::new(format!("failed to write {}: {err}", part.display())))?;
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
    use std::sync::{Arc, Mutex};
    use std::thread;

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

    fn sha256_of(data: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Minimal HTTP server for `requests` sequential GET requests (no
    /// keep-alive). Records each request head and optionally honors `Range`.
    fn spawn_test_server(
        body: Vec<u8>,
        requests: usize,
        honor_range: bool,
    ) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_server = seen.clone();
        let handle = thread::spawn(move || {
            for _ in 0..requests {
                let (mut socket, _) = listener.accept().unwrap();
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match socket.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => break,
                    }
                }
                let text = String::from_utf8_lossy(&head).to_string();
                seen_server.lock().unwrap().push(text.clone());
                let mut start = 0usize;
                let mut has_range = false;
                for line in text.lines() {
                    let lower = line.to_ascii_lowercase();
                    if let Some(rest) = lower.strip_prefix("range:")
                        && let Some(spec) = rest.trim().strip_prefix("bytes=")
                        && let Some(value) = spec.strip_suffix('-')
                        && let Ok(parsed) = value.trim().parse::<usize>()
                    {
                        start = parsed;
                        has_range = true;
                    }
                }
                let (status, extra) = if honor_range && has_range && start < body.len() {
                    (
                        "206 Partial Content",
                        format!(
                            "Content-Range: bytes {start}-{}/{}\r\n",
                            body.len() - 1,
                            body.len()
                        ),
                    )
                } else {
                    start = 0;
                    ("200 OK", "Accept-Ranges: bytes\r\n".to_string())
                };
                let slice = &body[start.min(body.len())..];
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                    slice.len()
                );
                let _ = socket.write_all(header.as_bytes());
                let _ = socket.write_all(slice);
                let _ = socket.flush();
            }
        });
        (format!("http://{addr}/file.bin"), seen, handle)
    }

    fn temp_file(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vc-rvc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("download.bin");
        (dir, dest.clone(), part_path(&dest))
    }

    #[test]
    fn resumed_download_uses_http_range() {
        let body: Vec<u8> = (0..50_000u32).map(|i| (i * 17 % 251) as u8).collect();
        let sha = sha256_of(&body);
        let (dir, dest, part) = temp_file("resume");
        std::fs::write(&part, &body[..12_345]).unwrap();
        let (url, seen, handle) = spawn_test_server(body.clone(), 1, true);
        let mut last_done = 0u64;
        let mut total = 0u64;
        download_verified_with(
            &url,
            &dest,
            &sha,
            body.len() as u64,
            None,
            &mut |done, t| {
                last_done = done;
                total = t;
            },
        )
        .unwrap();
        handle.join().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part.exists());
        assert_eq!(last_done, body.len() as u64);
        assert_eq!(total, body.len() as u64);
        let request = seen.lock().unwrap()[0].to_ascii_lowercase();
        assert!(request.contains("range: bytes=12345-"), "{request}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn complete_part_file_is_verified_without_network() {
        let body: Vec<u8> = (0..4_000u32).map(|i| (i % 199) as u8).collect();
        let sha = sha256_of(&body);
        let (dir, dest, part) = temp_file("complete-part");
        std::fs::write(&part, &body).unwrap();
        // No server listens on port 1: success proves the network is skipped.
        download_verified_with(
            "http://127.0.0.1:1/unreachable",
            &dest,
            &sha,
            body.len() as u64,
            None,
            &mut |_, _| panic!("progress must not be reported for a complete part"),
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelled_download_keeps_part_and_resumes() {
        let body: Vec<u8> = (0..300_000u32).map(|i| (i * 31 % 251) as u8).collect();
        let sha = sha256_of(&body);
        let (dir, dest, part) = temp_file("cancel");
        let (url, seen, handle) = spawn_test_server(body.clone(), 2, true);
        let cancel = AtomicBool::new(false);
        let mut first_done = 0u64;
        let err = download_verified_with(
            &url,
            &dest,
            &sha,
            body.len() as u64,
            Some(&cancel),
            &mut |done, _| {
                first_done = done;
                cancel.store(true, Ordering::Relaxed);
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("cancelled"), "{err}");
        assert!(!dest.exists());
        let partial_len = std::fs::metadata(&part).unwrap().len();
        assert!(partial_len > 0 && partial_len < body.len() as u64);
        assert_eq!(partial_len, first_done);

        download_verified_with(&url, &dest, &sha, body.len() as u64, None, &mut |_, _| {})
            .unwrap();
        handle.join().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part.exists());
        let seen = seen.lock().unwrap();
        assert!(
            seen[1]
                .to_ascii_lowercase()
                .contains(&format!("range: bytes={partial_len}-")),
            "second request: {}",
            seen[1]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stalled_download_times_out_and_keeps_the_part() {
        let (dir, dest, part) = temp_file("stalled");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut head = [0u8; 1024];
            let _ = socket.read(&mut head);
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nabc");
            // Keep the connection open without sending anything else.
            let _ = done_rx.recv_timeout(Duration::from_secs(20));
        });
        let agent = agent_with_read_timeout(Duration::from_millis(300));
        let started = std::time::Instant::now();
        let err =
            download_with_agent(&agent, &url, &dest, "00", 1000, None, &mut |_, _| {}).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(err.to_string().contains("network error"), "{err}");
        assert!(!dest.exists());
        assert_eq!(std::fs::read(&part).unwrap(), b"abc");
        drop(done_tx);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn server_ignoring_range_restarts_cleanly_and_bad_hash_is_discarded() {
        let body: Vec<u8> = (0..20_000u32).map(|i| (i * 7 % 241) as u8).collect();
        let sha = sha256_of(&body);
        let (dir, dest, part) = temp_file("ignored-range");
        // A stale partial file with the wrong bytes must not corrupt the result.
        std::fs::write(&part, b"stale partial bytes").unwrap();
        let (url, seen, handle) = spawn_test_server(body.clone(), 1, false);
        download_verified_with(&url, &dest, &sha, body.len() as u64, None, &mut |_, _| {})
            .unwrap();
        handle.join().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part.exists());
        assert!(seen.lock().unwrap()[0].to_ascii_lowercase().contains("range: bytes=19-"));

        // Wrong expected hash: the download is discarded (no dest, no part).
        let (dir2, dest2, part2) = temp_file("bad-hash");
        let (url2, _seen2, handle2) = spawn_test_server(body.clone(), 1, false);
        let err = download_verified(&url2, &dest2, "00", body.len() as u64, &mut |_, _| {})
            .unwrap_err();
        handle2.join().unwrap();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
        assert!(!dest2.exists());
        assert!(!part2.exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }
}
