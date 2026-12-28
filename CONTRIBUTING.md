# Contributing to VoiceChanger

Thanks for your interest in improving VoiceChanger! This project is a Windows desktop voice changer written in Rust (egui/eframe UI, cpal audio, ONNX Runtime + DirectML for RVC AI voices). It is free, open source (MIT) and runs fully locally.

## Ways to help

- **Report bugs** with the [bug report template](https://github.com/CowJuice69/VoiceChanger/issues/new/choose). In the app, open *Advanced & diagnostics* and click **Copy diagnostics** to include version, engine, latency and error details.
- **Suggest features** with the [feature request template](https://github.com/CowJuice69/VoiceChanger/issues/new/choose).
- **Improve docs** (README, `docs/MODELS.md`, `docs/TECHNICAL.md`) or translations (English / Brazilian Portuguese).
- **Send pull requests**: small, focused changes with tests and a clear description.
- **Test** new releases with different microphones, headsets, GPUs and games/call apps, and tell us what worked or broke.

Please follow the [Code of Conduct](CODE_OF_CONDUCT.md). For security issues, read [SECURITY.md](SECURITY.md) instead of opening a public issue.

## Development setup

Requirements:

- Windows 10/11 x64
- Stable Rust with the MSVC toolchain (`rustup default stable`, Visual Studio Build Tools with "Desktop development with C++")
- The toolchain components listed in `rust-toolchain.toml` (`clippy`, `rustfmt`) — `rustup` installs them automatically when you run Cargo inside the repository
- For `cargo about`: `cargo install cargo-about --version 0.9.3 --locked --features cli`

```powershell
# Run the app (development)
cargo run -p vc-app
# Optimized build (binary at target\release\voicechanger.exe)
cargo build -p vc-app --release

# Tests (unit and light integration; large model files are not needed)
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app

# Lint (CI runs with -D warnings)
cargo clippy -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app --all-targets -- -D warnings
```

Some tests are ignored by default because they need network access (`--ignored` runs them):

- `vc-rvc`: `download_verified_live_small_file` (small file from Hugging Face)
- `vc-app`: `downloads_and_extracts_pack_from_release` (~212 MB converter pack) and `github_releases_endpoint_parses`

The AI voices need the base models (~740 MB) in `%APPDATA%\VoiceChanger\models\_base` and a voice pack under `%APPDATA%\VoiceChanger\models\rvc\<id>`. The app downloads the base models on demand; see [docs/MODELS.md](docs/MODELS.md) for voice packs and `.index` retrieval.

## Project layout

| Path | What it does |
|---|---|
| `crates/vc-dsp` | Pure DSP: RMS gate with hysteresis, RNNoise noise suppression, formant STFT, pitch shifter, EQ, drive/robot, reverb, soft limiter |
| `crates/vc-presets` | Preset/settings JSON schema and persistence (`%APPDATA%\VoiceChanger`) |
| `crates/vc-audio` | cpal capture/output engine, ring buffers, latency stats, WAV recording, microphone test probe |
| `crates/vc-cable` | VB-Cable detection and official package extraction/setup |
| `crates/vc-ort` | ONNX Runtime wrapper (DirectML + CPU) |
| `crates/vc-neural` | Streaming neural worker, fallback, built-in demo model |
| `crates/vc-rvc` | RVC ONNX pipeline (ContentVec + RMVPE + generator), FAISS `.index` retrieval, Kaiser-sinc resampler, streaming with context/SOLA, downloader (`download.rs`) |
| `crates/vc-app` | egui/eframe app: `main.rs`, `ui_kit.rs`, `tray.rs`, `i18n.rs`, `converter.rs`, `updater.rs` |
| `docs/` | Technical documentation, model guide, release notes, screenshots |
| `tools/` | RVC converter pack sources and helper scripts |
| `installer/` | Inno Setup 6 script; built and silently tested by the release workflow |
| `packaging/winget/` | winget manifest submission guide |
| `scripts/` | Version bump, release notes rendering, converter pack pin check, winget manifest generator |

More architecture details, pipeline diagrams, measurements and limitations are in [`docs/TECHNICAL.md`](docs/TECHNICAL.md).

## Conventions

- **Language:** all user-facing text, docs, comments, commit messages and release notes are in **English**. The app UI has an English (default) and Brazilian Portuguese mode; every new UI string must provide both (`lt!(lang, "English", "Português")` or `lf!` for formatted strings).
- **Formatting/style:** keep changes consistent with the surrounding code; run `cargo fmt` on the files you touch if convenient, and always run clippy with `-D warnings`.
- **Tests:** add focused unit tests for logic changes (pure functions, parsers, DSP, formatting). Avoid tests that need a GUI session, real microphones or network; mark network tests `#[ignore = "network: ..."]`.
- **Headless-first:** maintainers validate changes without opening the GUI window (tests, offline examples, off-screen rendering). Do not leave background processes, audio streams or temporary files running.
- **Dependencies:** new crates must have a permissive license accepted in `about.toml`. After changing `Cargo.lock`, update the crate counts in `THIRD_PARTY_NOTICES.md` / `about.hbs` and regenerate `THIRD_PARTY_LICENSES.md`:
  ```powershell
  cargo fetch
  cargo about generate --offline about.hbs -o THIRD_PARTY_LICENSES.md
  ```
  CI fails if `THIRD_PARTY_LICENSES.md` is out of date.
- **No bundled voices or audio:** never commit `.pth`, `.onnx` voice models, `.index` indexes, voice recordings or copyrighted audio. `rvc.json` must declare `license` and `consent`; only use voices you are allowed to use.
- **Versioning & releases:** releases are published by the GitHub Actions `Release` workflow using version + tag + release. Never move an existing tag or replace assets of a published release. See below.
- **Third-party files:** VB-Cable is bundled unmodified (AS IS) per its EULA; do not repackage or modify it. ONNX Runtime and DirectML are handled by the `ort` crate/build.

## Release process (maintainers)

1. Add release notes in `docs/releases/v<new-version>.md` (title `# VoiceChanger v<new-version> — pre-release`), using the placeholders `{{VERSION}}`, `{{EXE_SIZE}}`, `{{EXE_SHA256}}`, `{{SETUP_SIZE}}`, `{{SETUP_SHA256}}` where needed. Keep the `## Checksums`, `## Tests` sections.
2. Add the version to `CHANGELOG.md` and update docs/test counts.
3. Commit and push the changes to `main`.
4. Manually dispatch the `Release` workflow (Actions → Release → Run workflow) with the new version and `dry_run = true`; confirm the dry-run (tests, clippy, release build, Inno Setup build, silent install/uninstall test, winget manifests, assets) succeeds.
5. Dispatch again with `dry_run = false`. The workflow runs `scripts/bump_version.py <version>`, commits `Release v<version>`, creates the tag, builds everything and publishes a pre-release with: portable exe, Setup exe, winget manifest zip, converter pack (same content, renamed), `LICENSE`, `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_LICENSES.md`.
6. Pull `main` locally (`git pull --ff-only`) and delete `target/` if you want to keep the folder lean.

The workflow requires the secret `GITHUB_TOKEN` (provided automatically) and `contents: write` permission (configured in the workflow). The converter pack's size and SHA-256 are pinned in `crates/vc-app/src/converter.rs`; `scripts/check_pack_pin.py` verifies the reused asset. If the pack content ever changes, rebuild it with `tools/build_converter_pack.py` (see `tools/converter/README.md`), update `PACK_SIZE`/`PACK_SHA256` and the release notes checksum line.

## Questions

Open a [GitHub issue](https://github.com/CowJuice69/VoiceChanger/issues) or check [docs/MODELS.md](docs/MODELS.md) and [docs/TECHNICAL.md](docs/TECHNICAL.md) first. Thanks for contributing!
