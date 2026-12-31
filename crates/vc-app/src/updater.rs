//! In-app updater for the portable Windows build.
//!
//! The app checks the GitHub Releases of the project (including pre-releases,
//! since the project is in beta), picks the newest published release with a
//! version newer than [`CURRENT_VERSION`] and offers a one-click update:
//!
//! 1. downloads the new `voicechanger.exe` into `<data_dir>/update/`, verifying
//!    size and the SHA-256 digest published by GitHub for the release asset;
//! 2. [`install_update`] copies the new exe beside the running one, renames the
//!    running exe to `voicechanger.old.exe`, renames the copy to the original
//!    path, starts it and the caller exits;
//! 3. the new process deletes the old exe at startup ([`cleanup_old_exe`]).
//!
//! No admin rights or installer are needed as long as the app folder is
//! writable (it is when the portable exe is run from a user folder).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// GitHub API endpoint listing the releases of the project (newest first).
pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/CowJuice69/VoiceChanger/releases?per_page=20";
/// Current app version (the Cargo package version, e.g. `0.7.0-beta.1`).
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// One newer release found on GitHub, with the Windows executable asset.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateInfo {
    pub version: Version,
    pub tag: String,
    pub page_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub size: u64,
    /// Lowercase hex SHA-256 published by GitHub for the asset (`digest`).
    pub sha256: Option<String>,
}

impl UpdateInfo {
    pub fn version_label(&self) -> &str {
        self.tag.trim_start_matches(['v', 'V'])
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(rename = "html_url")]
    page_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

fn parse_sha256_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?.trim().to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

/// Parses the GitHub releases JSON and returns the newest published release
/// (pre-releases included, drafts ignored) whose version is greater than
/// `current` and that ships a Windows `.exe` asset.
pub fn select_update_from_json(
    json: &str,
    current: &Version,
) -> Result<Option<UpdateInfo>, String> {
    let releases: Vec<GhRelease> =
        serde_json::from_str(json).map_err(|err| format!("unexpected GitHub response: {err}"))?;
    let mut best: Option<UpdateInfo> = None;
    for release in releases {
        if release.draft {
            continue;
        }
        let tag = release.tag_name.trim();
        let Ok(version) = Version::parse(tag.trim_start_matches(['v', 'V'])) else {
            continue;
        };
        if version <= *current {
            continue;
        }
        if best.as_ref().is_some_and(|found| found.version >= version) {
            continue;
        }
        let wanted = format!("VoiceChanger-{version}-windows-x64.exe");
        let asset = release
            .assets
            .iter()
            .find(|asset| asset.name == wanted)
            .or_else(|| {
                release.assets.iter().find(|asset| {
                    let lower = asset.name.to_ascii_lowercase();
                    lower.starts_with("voicechanger-")
                        && lower.ends_with(".exe")
                        && !lower.contains("setup")
                        && !lower.contains("converter")
                })
            });
        let Some(asset) = asset else {
            continue;
        };
        best = Some(UpdateInfo {
            version: version.clone(),
            tag: tag.to_string(),
            page_url: release.page_url.clone(),
            asset_name: asset.name.clone(),
            download_url: asset.browser_download_url.clone(),
            size: asset.size,
            sha256: asset.digest.as_deref().and_then(parse_sha256_digest),
        });
    }
    Ok(best)
}

fn http_get(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .build();
    let user_agent = format!("VoiceChanger/{CURRENT_VERSION}");
    let response = agent
        .get(url)
        .set("User-Agent", &user_agent)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => format!("GitHub returned HTTP {code}"),
            other => format!("could not reach GitHub: {other}"),
        })?;
    response
        .into_string()
        .map_err(|err| format!("could not read the GitHub response: {err}"))
}

/// Queries the GitHub releases and returns the newest version newer than the
/// running app, or `None` when the app is up to date. Blocking: call it from
/// a background thread.
pub fn check_for_update() -> Result<Option<UpdateInfo>, String> {
    let current = Version::parse(CURRENT_VERSION)
        .map_err(|err| format!("invalid current version '{CURRENT_VERSION}': {err}"))?;
    let json = http_get(RELEASES_API_URL)?;
    select_update_from_json(&json, &current)
}

/// Folder where downloaded updates are stored (`<data_dir>/update`).
pub fn updates_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("update")
}

/// Downloads the update executable into `<data_dir>/update/`, verifying the
/// expected size and the SHA-256 digest from the GitHub asset. Blocking:
/// call it from a background thread. `progress(done, total)` is called while
/// downloading.
pub fn download_update(
    info: &UpdateInfo,
    data_dir: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let Some(expected_sha) = info.sha256.clone() else {
        return Err(
            "the release asset has no SHA-256 digest; download it manually from the release page"
                .to_string(),
        );
    };
    let dir = updates_dir(data_dir);
    fs::create_dir_all(&dir)
        .map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    let dest = dir.join(&info.asset_name);
    let part = dest.with_extension("part");
    let _ = fs::remove_file(&part);

    let agent = vc_rvc::download_agent();
    let user_agent = format!("VoiceChanger/{CURRENT_VERSION}");
    let response = agent
        .get(&info.download_url)
        .set("User-Agent", &user_agent)
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => format!("download failed: GitHub returned HTTP {code}"),
            other => format!("download failed: {other}"),
        })?;
    let total = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(info.size);
    let mut reader = response.into_reader();
    let mut file = File::create(&part)
        .map_err(|err| format!("could not create {}: {err}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 128 * 1024];
    let mut done = 0u64;
    let result: Result<(), String> = (|| {
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|err| format!("download failed: {err}"))?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])
                .map_err(|err| format!("could not write {}: {err}", part.display()))?;
            hasher.update(&buffer[..read]);
            done += read as u64;
            progress(done, total.max(info.size));
        }
        file.flush()
            .map_err(|err| format!("could not write {}: {err}", part.display()))
    })();
    drop(file);
    if let Err(err) = result {
        let _ = fs::remove_file(&part);
        return Err(err);
    }
    if info.size > 0 && done != info.size {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "size mismatch for the update (expected {} bytes, got {done}); download discarded",
            info.size
        ));
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != expected_sha {
        let _ = fs::remove_file(&part);
        return Err("SHA-256 mismatch for the update; download discarded".to_string());
    }
    let _ = fs::remove_file(&dest);
    fs::rename(&part, &dest).map_err(|err| {
        let _ = fs::remove_file(&part);
        format!("could not move the update into {}: {err}", dest.display())
    })?;
    Ok(dest)
}

/// Replaces the running executable with the downloaded one and starts it.
///
/// On success the new version is already running and the caller must exit
/// this process (`std::process::exit(0)`). On failure the previous executable
/// is restored and the downloaded file is kept for a retry.
pub fn install_update(new_exe: &Path) -> Result<(), String> {
    if !new_exe.is_file() {
        return Err("the downloaded update file is missing".to_string());
    }
    let current = std::env::current_exe()
        .map_err(|err| format!("could not locate the running executable: {err}"))?;
    let backup = swap_exe(new_exe, &current)?;
    // Tell the new version it was started by the updater so the
    // single-instance guard lets it take over from this (exiting) process.
    match std::process::Command::new(&current)
        .arg(crate::single_instance::UPDATE_RESTART_ARG)
        .spawn()
    {
        Ok(_) => {
            let _ = fs::remove_file(new_exe);
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_file(&current);
            let _ = fs::rename(&backup, &current);
            Err(format!("could not start the updated version: {err}"))
        }
    }
}

/// Puts `new_exe` at `current` and returns the path of the previous executable.
///
/// The slow part (copying, possibly from another drive) goes to a temporary
/// file beside the target, so an interruption or a full disk never leaves a
/// partial executable at `current`; only two renames touch the real path.
fn swap_exe(new_exe: &Path, current: &Path) -> Result<PathBuf, String> {
    let staged = current.with_extension("new.exe");
    let backup = current.with_extension("old.exe");
    let copied = fs::copy(new_exe, &staged)
        .and_then(|_| File::options().write(true).open(&staged)?.sync_all());
    if let Err(err) = copied {
        let _ = fs::remove_file(&staged);
        return Err(format!(
            "could not copy the new version (is the app folder writable?): {err}"
        ));
    }
    let _ = fs::remove_file(&backup);
    // Windows cannot overwrite a running .exe, but it can rename it.
    if let Err(err) = fs::rename(current, &backup) {
        let _ = fs::remove_file(&staged);
        return Err(format!("could not replace the running executable: {err}"));
    }
    if let Err(err) = fs::rename(&staged, current) {
        let _ = fs::rename(&backup, current);
        let _ = fs::remove_file(&staged);
        return Err(format!("could not install the new version: {err}"));
    }
    Ok(backup)
}

/// Removes the previous executable left behind by an update (best effort;
/// called at startup by the new version), plus an interrupted copy.
pub fn cleanup_old_exe() {
    if let Ok(current) = std::env::current_exe() {
        let _ = fs::remove_file(current.with_extension("old.exe"));
        let _ = fs::remove_file(current.with_extension("new.exe"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn digest(ch: char) -> String {
        format!("sha256:{}", ch.to_string().repeat(64))
    }

    #[test]
    fn selects_newest_newer_prerelease_and_its_exe_asset() {
        let json = r#"[
            {"tag_name":"v0.8.0-beta.2","html_url":"https://example/0.8.0-beta.2","draft":false,
             "assets":[
                {"name":"VoiceChanger-Converter-Pack-0.8.0-beta.2-windows-x64.zip","browser_download_url":"https://example/pack.zip","size":10,"digest":"sha256:aaaa"},
                {"name":"VoiceChanger-0.8.0-beta.2-windows-x64.exe","browser_download_url":"https://example/0.8.0-beta.2.exe","size":1234,"digest":"sha256:ABCDEF0123456789abcdef0123456789ABCDEF0123456789abcdef0123456789"}
             ]},
            {"tag_name":"v0.9.0-beta.1","html_url":"https://example/draft","draft":true,
             "assets":[{"name":"VoiceChanger-0.9.0-beta.1-windows-x64.exe","browser_download_url":"https://example/draft.exe","size":1}]},
            {"tag_name":"v0.8.0","html_url":"https://example/0.8.0","draft":false,
             "assets":[{"name":"VoiceChanger-0.8.0-windows-x64.exe","browser_download_url":"https://example/0.8.0.exe","size":4321,"digest":"sha256:bbbb..."}]},
            {"tag_name":"v0.7.0-beta.1","html_url":"https://example/current","draft":false,
             "assets":[{"name":"VoiceChanger-0.7.0-beta.1-windows-x64.exe","browser_download_url":"https://example/current.exe","size":1}]},
            {"tag_name":"not-a-version","html_url":"https://example/x","draft":false,"assets":[]}
        ]"#;
        let info = select_update_from_json(json, &version("0.7.0-beta.1"))
            .unwrap()
            .expect("a newer release");
        // 0.8.0 (final) > 0.8.0-beta.2 (prerelease); drafts are ignored.
        assert_eq!(info.version, version("0.8.0"));
        assert_eq!(info.tag, "v0.8.0");
        assert_eq!(info.page_url, "https://example/0.8.0");
        assert_eq!(info.asset_name, "VoiceChanger-0.8.0-windows-x64.exe");
        assert_eq!(info.download_url, "https://example/0.8.0.exe");
        assert_eq!(info.size, 4321);
        // Only a truncated digest was provided for 0.8.0 -> treated as absent.
        assert!(info.sha256.is_none());
    }

    #[test]
    fn digest_is_parsed_and_lowercased() {
        assert_eq!(
            parse_sha256_digest(&digest('a')),
            Some("a".repeat(64))
        );
        let upper = format!("sha256:{}", "AB".repeat(32));
        assert_eq!(parse_sha256_digest(&upper), Some("ab".repeat(32)));
        assert!(parse_sha256_digest("md5:abc").is_none());
        assert!(parse_sha256_digest("sha256:1234").is_none());
    }

    #[test]
    fn prerelease_beats_same_core_final_when_newer_is_prerelease_only() {
        let json = r#"[
            {"tag_name":"v0.7.0-beta.2","html_url":"https://example/b2","draft":false,
             "assets":[{"name":"VoiceChanger-0.7.0-beta.2-windows-x64.exe","browser_download_url":"https://example/b2.exe","size":99,"digest":"sha256:cccc"}]},
            {"tag_name":"v0.7.0-beta.1","html_url":"https://example/b1","draft":false,
             "assets":[{"name":"VoiceChanger-0.7.0-beta.1-windows-x64.exe","browser_download_url":"https://example/b1.exe","size":1}]}
        ]"#;
        let info = select_update_from_json(json, &version("0.7.0-beta.1"))
            .unwrap()
            .expect("beta.2 is newer than beta.1");
        assert_eq!(info.version, version("0.7.0-beta.2"));
        assert_eq!(info.version_label(), "0.7.0-beta.2");
    }

    #[test]
    fn no_update_when_current_or_older_only() {
        let json = r#"[
            {"tag_name":"v0.6.0-beta.1","html_url":"https://example/old","draft":false,
             "assets":[{"name":"VoiceChanger-0.6.0-beta.1-windows-x64.exe","browser_download_url":"https://example/old.exe","size":1}]},
            {"tag_name":"v0.7.0-beta.1","html_url":"https://example/now","draft":false,
             "assets":[{"name":"VoiceChanger-0.7.0-beta.1-windows-x64.exe","browser_download_url":"https://example/now.exe","size":1}]}
        ]"#;
        assert_eq!(
            select_update_from_json(json, &version("0.7.0-beta.1")).unwrap(),
            None
        );
        assert_eq!(select_update_from_json("[]", &version("0.7.0-beta.1")).unwrap(), None);
        assert!(select_update_from_json("not json", &version("0.7.0-beta.1")).is_err());
    }

    #[test]
    fn update_without_an_exe_asset_is_skipped() {
        let json = r#"[
            {"tag_name":"v9.9.9","html_url":"https://example/x","draft":false,
             "assets":[{"name":"VoiceChanger-Converter-Pack-9.9.9-windows-x64.zip","browser_download_url":"https://example/pack.zip","size":1}]}
        ]"#;
        assert_eq!(
            select_update_from_json(json, &version("0.7.0-beta.1")).unwrap(),
            None
        );
    }

    #[test]
    fn exe_swap_keeps_the_old_version_and_survives_a_failed_copy() {
        let dir = std::env::temp_dir().join(format!("vc-upd-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let current = dir.join("voicechanger.exe");
        let staged = dir.join("voicechanger.new.exe");
        let download = dir.join("download.exe");
        fs::write(&current, b"old").unwrap();

        // The copy fails (missing source): the installed exe is untouched.
        assert!(swap_exe(&download, &current).is_err());
        assert_eq!(fs::read(&current).unwrap(), b"old");
        assert!(!staged.exists());

        // A stale backup and staged copy from earlier attempts are replaced.
        fs::write(&download, b"new").unwrap();
        fs::write(&staged, b"partial").unwrap();
        fs::write(dir.join("voicechanger.old.exe"), b"older").unwrap();
        let backup = swap_exe(&download, &current).unwrap();
        assert_eq!(backup, dir.join("voicechanger.old.exe"));
        assert_eq!(fs::read(&current).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        assert!(!staged.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "network: queries the GitHub releases API of the project"]
    fn github_releases_endpoint_parses() {
        let result = check_for_update().expect("GitHub releases API should answer");
        // The running version must be the newest release (or an even newer
        // release exists); either way the response has to parse cleanly.
        if let Some(info) = result {
            assert!(info.version > version(CURRENT_VERSION));
        }
    }
}
