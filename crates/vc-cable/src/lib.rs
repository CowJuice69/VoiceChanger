//! VB-CABLE integration for VoiceChanger.
//!
//! VB-CABLE is donationware from VB-Audio (<https://www.vb-cable.com>). The
//! official driver package is redistributed here AS IS, unmodified, as
//! `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` (SHA-256 pinned below). The
//! package is embedded byte-for-byte into the app.
//!
//! Installing is always user-initiated: the app extracts the official package
//! to a temporary folder and launches the **official setup** elevated via UAC,
//! with its own UI. Attribution: origin www.vb-cable.com; VB-CABLE is a
//! donationware, all participations are welcome.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub const VB_CABLE_ORIGIN: &str = "https://www.vb-cable.com";
pub const VB_CABLE_PAGE: &str = "https://vb-audio.com/Cable/";
pub const VB_CABLE_DONATE_URL: &str = "https://shop.vb-audio.com/en/win-apps/11-vb-cable.html";
pub const BUNDLED_PACKAGE_NAME: &str = "VBCABLE_Driver_Pack46.zip";
/// SHA-256 of the official package, lowercase hex.
pub const BUNDLED_PACKAGE_SHA256: &str =
    "bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90";

/// Official VB-CABLE driver package, embedded byte-for-byte as downloaded.
const BUNDLED_PACKAGE: &[u8] = include_bytes!("../../../vendor/vb-cable/VBCABLE_Driver_Pack46.zip");

/// Errors raised while extracting or launching the VB-CABLE installer.
#[derive(Debug)]
pub enum CableError {
    Io(io::Error),
    Zip(String),
    MissingSetup(String),
    Unsupported,
    Cancelled,
    Launch { code: u32, message: String },
}

impl fmt::Display for CableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CableError::Io(err) => write!(f, "erro de arquivo: {err}"),
            CableError::Zip(err) => write!(f, "pacote do VB-Cable inválido: {err}"),
            CableError::MissingSetup(path) => {
                write!(
                    f,
                    "executável de instalação do VB-Cable não encontrado: {path}"
                )
            }
            CableError::Unsupported => {
                f.write_str("a instalação do VB-Cable só é suportada no Windows")
            }
            CableError::Cancelled => {
                f.write_str("instalação cancelada (o pedido de administrador foi recusado)")
            }
            CableError::Launch { code, message } => {
                write!(
                    f,
                    "falha ao abrir o instalador do VB-Cable ({code}): {message}"
                )
            }
        }
    }
}

impl std::error::Error for CableError {}

impl From<io::Error> for CableError {
    fn from(value: io::Error) -> Self {
        CableError::Io(value)
    }
}

/// Endpoints found in the system device list that belong to VB-CABLE.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CableEndpoints {
    /// Playback endpoint the app should render to ("CABLE Input").
    pub playback: Option<String>,
    /// Recording endpoint other apps select as microphone ("CABLE Output").
    pub capture: Option<String>,
}

impl CableEndpoints {
    /// Both ends exist, so the cable can carry audio end to end.
    pub fn is_installed(&self) -> bool {
        self.playback.is_some() && self.capture.is_some()
    }

    /// At least one end exists (driver installed, maybe pending a reboot).
    pub fn any(&self) -> bool {
        self.playback.is_some() || self.capture.is_some()
    }
}

/// True when a playback device name looks like the VB-CABLE input end,
/// including the multi-channel variant ("CABLE In 16ch").
pub fn is_vb_cable_playback(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("cable input") || lower.contains("cable in ")
}

/// True when a recording device name looks like the VB-CABLE output end,
/// including the multi-channel variant ("CABLE Out 16ch").
pub fn is_vb_cable_capture(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("cable output") || lower.contains("cable out ")
}

/// Finds the VB-CABLE endpoints among the system playback/capture devices.
/// Prefers the canonical "CABLE Input"/"CABLE Output" pair and only falls back
/// to the multi-channel ("16ch") endpoints when the canonical ones are absent.
pub fn detect_endpoints(playback_devices: &[String], capture_devices: &[String]) -> CableEndpoints {
    let named = |devices: &[String], needle: &str| -> Option<String> {
        devices
            .iter()
            .find(|name| name.to_ascii_lowercase().contains(needle))
            .cloned()
    };
    CableEndpoints {
        playback: named(playback_devices, "cable input").or_else(|| {
            playback_devices
                .iter()
                .find(|name| is_vb_cable_playback(name))
                .cloned()
        }),
        capture: named(capture_devices, "cable output").or_else(|| {
            capture_devices
                .iter()
                .find(|name| is_vb_cable_capture(name))
                .cloned()
        }),
    }
}

/// SHA-256 (lowercase hex) of the embedded VB-CABLE package. Tests pin it to
/// [`BUNDLED_PACKAGE_SHA256`] so the bundled bytes cannot drift silently.
pub fn bundled_sha256() -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(BUNDLED_PACKAGE);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Official setup executable name for the current Windows architecture.
pub fn setup_executable_name() -> &'static str {
    if cfg!(target_pointer_width = "32") {
        "VBCABLE_Setup.exe"
    } else {
        "VBCABLE_Setup_x64.exe"
    }
}

/// Extracts the embedded official package to `dest` (created if needed) and
/// returns the path to the official setup executable.
pub fn extract_package(dest: &Path) -> Result<PathBuf, CableError> {
    std::fs::create_dir_all(dest)?;
    let mut archive = zip::ZipArchive::new(io::Cursor::new(BUNDLED_PACKAGE))
        .map_err(|err| CableError::Zip(err.to_string()))?;
    archive
        .extract(dest)
        .map_err(|err| CableError::Zip(err.to_string()))?;
    let setup = dest.join(setup_executable_name());
    if !setup.is_file() {
        return Err(CableError::MissingSetup(setup.display().to_string()));
    }
    Ok(setup)
}

/// Summary of an interactive installation run.
#[derive(Clone, Debug)]
pub struct InstallSummary {
    /// Exit code of the official setup program, when available.
    pub setup_exit_code: Option<u32>,
}

/// Extracts the official package into a temporary folder and launches the
/// official VB-CABLE setup elevated (`runas`). The setup shows its own UI and
/// requires administrator rights. Blocks until the setup exits.
///
/// This never installs silently: it runs the original VB-Audio installer, so
/// the user sees exactly what is being installed.
pub fn install_interactive() -> Result<InstallSummary, CableError> {
    let temp_root =
        std::env::temp_dir().join(format!("VoiceChanger-vbcable-{}", std::process::id()));
    let setup = extract_package(&temp_root)?;
    let result = platform::run_elevated_and_wait(&setup);
    // The setup has exited (or failed to launch): the extracted copy is no
    // longer needed. Ignore cleanup errors.
    let _ = std::fs::remove_dir_all(&temp_root);
    result.map(|setup_exit_code| InstallSummary { setup_exit_code })
}

#[cfg(windows)]
mod platform {
    use super::CableError;
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn run_elevated_and_wait(exe: &Path) -> Result<Option<u32>, CableError> {
        let verb = wide(OsStr::new("runas"));
        let file = wide(exe.as_os_str());
        let directory = wide(
            exe.parent()
                .map(OsStr::new)
                .unwrap_or_else(|| OsStr::new(".")),
        );

        // SAFETY: a zeroed SHELLEXECUTEINFOW is a valid starting state for this
        // Win32 structure; the UTF-16 buffers outlive the ShellExecuteExW call.
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpDirectory = directory.as_ptr();
        info.nShow = SW_SHOWNORMAL;

        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return if code == ERROR_CANCELLED {
                Err(CableError::Cancelled)
            } else {
                Err(CableError::Launch {
                    code,
                    message: std::io::Error::from_raw_os_error(code as i32).to_string(),
                })
            };
        }
        if info.hProcess.is_null() {
            return Ok(None);
        }

        unsafe {
            WaitForSingleObject(info.hProcess, INFINITE);
        }
        let mut exit_code: u32 = 0;
        let got_code = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) };
        unsafe {
            CloseHandle(info.hProcess);
        }
        Ok((got_code != 0).then_some(exit_code))
    }
}

#[cfg(not(windows))]
mod platform {
    use super::CableError;
    use std::path::Path;

    pub fn run_elevated_and_wait(_exe: &Path) -> Result<Option<u32>, CableError> {
        Err(CableError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vc-cable-{tag}-{}", std::process::id()))
    }

    #[test]
    fn bundled_package_matches_pinned_sha256() {
        assert_eq!(bundled_sha256(), BUNDLED_PACKAGE_SHA256);
    }

    #[test]
    fn endpoint_detection_matches_vb_cable_names() {
        let outputs = vec![
            "Alto-falantes (Realtek(R) Audio)".to_string(),
            "CABLE Input (VB-Audio Virtual Cable)".to_string(),
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)".to_string(),
        ];
        let inputs = vec![
            "Microphone (3- USB PnP Audio Device)".to_string(),
            "CABLE Output (VB-Audio Virtual Cable)".to_string(),
        ];

        let endpoints = detect_endpoints(&outputs, &inputs);
        assert_eq!(
            endpoints.playback.as_deref(),
            Some("CABLE Input (VB-Audio Virtual Cable)")
        );
        assert_eq!(
            endpoints.capture.as_deref(),
            Some("CABLE Output (VB-Audio Virtual Cable)")
        );
        assert!(endpoints.is_installed());
        assert!(endpoints.any());
    }

    #[test]
    fn multichannel_cable_endpoints_are_detected_without_shadowing_the_canonical_pair() {
        // VB-Audio also exposes "CABLE In 16ch"/"CABLE Out 16ch" endpoints.
        let outputs = vec![
            "CABLE In 16ch (VB-Audio Virtual Cable)".to_string(),
            "CABLE Input (VB-Audio Virtual Cable)".to_string(),
            "Realtek Digital Output (Realtek(R) Audio)".to_string(),
        ];
        let inputs = vec![
            "CABLE Out 16ch (VB-Audio Virtual Cable)".to_string(),
            "CABLE Output (VB-Audio Virtual Cable)".to_string(),
        ];
        let endpoints = detect_endpoints(&outputs, &inputs);
        assert_eq!(
            endpoints.playback.as_deref(),
            Some("CABLE Input (VB-Audio Virtual Cable)")
        );
        assert_eq!(
            endpoints.capture.as_deref(),
            Some("CABLE Output (VB-Audio Virtual Cable)")
        );

        // Without the canonical endpoints, the 16ch pair is used.
        let only_16 = detect_endpoints(&outputs[..1], &inputs[..1]);
        assert_eq!(
            only_16.playback.as_deref(),
            Some("CABLE In 16ch (VB-Audio Virtual Cable)")
        );
        assert_eq!(
            only_16.capture.as_deref(),
            Some("CABLE Out 16ch (VB-Audio Virtual Cable)")
        );
        assert!(only_16.is_installed());

        // The 16ch input is still a virtual cable, never a real speaker.
        assert!(is_vb_cable_playback("CABLE In 16ch (VB-Audio Virtual Cable)"));
        assert!(is_vb_cable_capture("CABLE Out 16ch (VB-Audio Virtual Cable)"));
        assert!(!is_vb_cable_playback(
            "Realtek Digital Output (Realtek(R) Audio)"
        ));
    }

    #[test]
    fn unrelated_devices_are_not_detected_as_cable() {
        let outputs = vec!["Alto-falantes (Realtek(R) Audio)".to_string()];
        let inputs = vec!["Microphone (USB)".to_string()];
        let endpoints = detect_endpoints(&outputs, &inputs);
        assert_eq!(endpoints, CableEndpoints::default());
        assert!(!endpoints.is_installed());
        assert!(!endpoints.any());
        assert!(!is_vb_cable_playback(
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"
        ));
        assert!(!is_vb_cable_capture(
            "VoiceMeeter Output (VB-Audio VoiceMeeter VAIO)"
        ));
    }

    #[test]
    fn extraction_produces_official_setup() {
        let dir = temp_dir("extract");
        let _ = std::fs::remove_dir_all(&dir);

        let setup = extract_package(&dir).unwrap();
        assert_eq!(setup.file_name().unwrap(), setup_executable_name());
        assert!(setup.is_file());
        assert!(dir.join("readme.txt").is_file());
        assert!(dir.join("vbMmeCable64_win10.inf").is_file());
        let metadata = std::fs::metadata(&setup).unwrap();
        assert!(metadata.len() > 100_000, "setup should not be empty");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
