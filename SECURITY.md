# Security Policy

## Supported versions

Security fixes are provided for the **latest published release** (currently the `0.8.x` pre-release line). Older pre-releases are not maintained.

## Reporting a vulnerability

Please **do not open a public issue** for security problems. Use GitHub's private vulnerability reporting:

1. Go to the repository's [Security tab](https://github.com/CowJuice69/VoiceChanger/security) → **Report a vulnerability** (direct link: https://github.com/CowJuice69/VoiceChanger/security/advisories/new).
2. Include:
   - VoiceChanger version (footer or *Advanced & diagnostics*),
   - Windows version,
   - clear steps to reproduce and the impact,
   - any proof of concept or logs (remove personal data first).

You can also open a regular issue asking the maintainer for a private contact channel. We aim to acknowledge reports within a few days and will coordinate disclosure and a fixed release with you. There is no bug bounty.

## What VoiceChanger does (security model)

- **Local-only by design:** microphone audio is captured, processed and played back on your PC. There is no account, no cloud processing and no telemetry. Settings, presets, voices, converter pack and recordings stay under `%APPDATA%\VoiceChanger\`.
- **Network access:** only to download the shared RVC base models (Hugging Face), the optional converter pack and the converter's Python/PyTorch dependencies (GitHub release assets), and to check for app updates (GitHub Releases API). Every downloaded model/pack/update is verified against a **pinned size and SHA-256** (the updater uses the GitHub release asset's SHA-256 digest and size) before use.
- **Auto-update:** the portable exe downloads the new `VoiceChanger-<version>-windows-x64.exe` from GitHub Releases, verifies size and SHA-256, swaps itself in place (renaming the running exe to `voicechanger.old.exe`) and relaunches. The update check runs over HTTPS and ignores drafts. Releases are built by the GitHub Actions `Release` workflow from the public source.
- **Unsigned binaries:** the app is not code-signed yet, so Windows SmartScreen may warn. Download releases only from https://github.com/CowJuice69/VoiceChanger/releases and verify the SHA-256 checksums or build it yourself from source.
- **Voice models and converter:** `.pth` models are converted by a locally downloaded Python/PyTorch converter pack; `.onnx` voice models are loaded with ONNX Runtime (DirectML/CPU). `.index` files are parsed by a pure-Rust FAISS reader in `crates/vc-rvc/src/faiss.rs` with size/format checks. Treat third-party `.pth`/`.onnx`/`.index` files like any untrusted data — only use models you trust and are allowed to use.
- **Checkpoints can contain code:** `.pth`/`.pt`/`.ckpt` files are Python pickles. The converter source (`tools/converter/convert_pth.py`) loads them with `weights_only=True`, which refuses anything but tensors and plain values. **The converter pack published with v0.8.0-beta.9 and earlier does not have this protection** and stays vulnerable until a rebuilt pack is published and pinned in `crates/vc-app/src/converter.rs` (the release workflow reuses the old pack unless that is done). Until then a malicious checkpoint can run code with your user rights during conversion.
- **VB-Cable:** the official VB-Audio package is embedded unmodified (AS IS). Driver installation happens through VB-Audio's own installer with its UAC prompt.

## Out of scope

- SmartScreen warnings caused by the missing Authenticode signature (known; code signing is planned).
- Malicious voice models, converter files, or a modified/tampered local `voicechanger.exe` / `settings.json`.
- Issues in third-party components (VB-Cable, ONNX Runtime, DirectML, Python/PyTorch) without a VoiceChanger-specific exploit path — report them upstream; we still appreciate a heads-up.
- Denial of service from extremely large local model files (loading models is expected to use RAM/CPU).
