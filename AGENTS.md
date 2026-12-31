# AGENTS.md — VoiceChanger

Guidance for AI coding agents working in this repository. Read this before changing code, docs, or releases.

## Project

VoiceChanger is an open-source (MIT) Windows real-time voice changer: low-latency DSP voice effects plus an optional RVC v2 AI voice (ONNX Runtime + DirectML, with a VB-Cable virtual microphone). Repository: `https://github.com/CowJuice69/VoiceChanger` (owner `CowJuice69`, default branch `main`).

Current version lives in the root `Cargo.toml` and `README.md` badge; releases are GitHub pre-releases named `v<version>`.

## Stack and layout

Rust workspace (edition 2024, toolchain pinned in `rust-toolchain.toml`: stable + clippy + rustfmt). `egui`/`eframe` desktop UI, `cpal` audio, `ort` (ONNX Runtime + DirectML) for neural inference.

| Path | Role |
| --- | --- |
| `crates/vc-dsp` | Pure DSP: RMS gate with hysteresis, RNNoise suppression, formant/pitch shift, EQ, drive/robot, reverb, soft limiter. |
| `crates/vc-presets` | `Preset`, `AppSettings`, built-in presets (11), JSON persistence, legacy `presets.json` migration. |
| `crates/vc-audio` | Engine: cpal capture/playback, pipeline, `SharedAudio` atomics, WAV recording, mic test, `AudioEngine`, `RvcEngineOptions`. |
| `crates/vc-cable` | VB-Cable detection / installer integration. |
| `crates/vc-ort` | Thin ONNX Runtime wrapper with DirectML → CPU fallback (`OrtSession`). |
| `crates/vc-neural` | Streaming worker thread, ring buffers, stats, fallback to DSP (also hosts the demo model). |
| `crates/vc-rvc` | RVC pipeline: ContentVec, RMVPE, generator, FAISS reader (`faiss.rs`), Kaiser-sinc resampler, noise filter + level match (`dsp.rs`), streaming with context + SOLA + crossfade (`stream.rs`), base-model downloader. |
| `crates/vc-app` | `voicechanger.exe`: `main.rs` (UI, tabs, settings, diagnostics, converter UI, hotkeys, tray), `ui_kit.rs`, `i18n.rs`, `tray.rs`, `converter.rs`, `updater.rs`. |
| `tools/converter` | Sources shipped inside the optional converter pack: `convert_pth.py` + vendored RVC `infer/lib/infer_pack/*` (MIT). |
| `tools/build_converter_pack.py` | Builds the ~212 MB converter pack zip (Python embeddable + torch CPU + numpy/scipy/onnx + converter sources). |
| `docs/` | `TECHNICAL.md` (deep reference, phase roadmap, layouts, command cheat-sheet), `MODELS.md`, `releases/v<version>.md`, screenshots. |
| `scripts/bump_version.py` | Version bump across Cargo files, docs, installer, converter pins, regenerates `THIRD_PARTY_LICENSES.md`. |
| `installer/`, `packaging/` | Inno Setup script and winget manifests. |
| `.github/workflows` | `ci.yml` (tests, clippy `-D warnings`, cargo-about check) and `release.yml` (build, installer test, publish release). |

Runtime data lives in `%APPDATA%\VoiceChanger\` (`settings.json`, `presets.json`, `models\_base\`, `models\rvc\<id>\`, `converter\`, `recordings\`). Never overwrite or delete a user's data/settings during testing; use temp data dirs (`VOICECHANGER_DATA_DIR` where supported).

## Build, test, lint

Run from the repository root (PowerShell fine; git may print CRLF warnings — repo blobs are LF, `core.autocrlf=true`):

```powershell
cargo check --workspace --all-targets
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app   # 210 tests: 202 passing, 5 known-failing vc-dsp regression tests (documented DSP defects), 3 ignored network tests (counts drift; verify)
cargo clippy -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app --all-targets -- -D warnings
```

- Ignored tests are network tests (downloads / GitHub releases API); they are expected to stay ignored by default.
- After release builds, delete `target/` to keep the folder lean (it can be >10 GB). Do not commit `target/` or `dist/`.
- A local `dist/` folder holds downloaded release assets (`VoiceChanger-<version>-windows-x64.exe`, `VoiceChanger-Setup-<version>.exe`) for updater testing; it is not part of the source.

## Architecture facts to preserve

- Audio flow: effects-only = mic → DSP chain (gate → formant-aware PSOLA (pitch + formants) → EQ → drive/robot → reverb → gain) → soft limiter → resampler/ring → output. With an active neural/RVC stage: mic → gate only (plus optional RNNoise 48 kHz) → neural stage → soft limiter → output; pitch/formant/EQ/drive/robot/reverb/gain are bypassed and cleared while AI converts, and `DspChain::process_after_gate` applies them only when the neural stage is not active or has fallen back (`is_fallback`), so fallback keeps the full effects voice. `AudioEngine::start` degrades to DSP-only on neural failure and records `neural_warning`.
- RVC pipeline (`RvcPipeline::convert_profiled`): resample to 16 kHz → optional noise filter (4th-order Butterworth HP 100 Hz + LP 7.6 kHz) → ContentVec 768 (50 fps) → optional FAISS retrieval (`k=8`, weights `1/d²`, `index_rate` blend) → unvoiced protection (`protect` < 0.5 blends unvoiced frames back toward the original ContentVec feature) → ×2 frames to 100 fps → RMVPE f0 (raw frames exposed via `last_f0()` for auto pitch) → transpose → generator ONNX (`phone, phone_lengths, pitch, pitchf, ds, rnd` → `audio`; `rnd` filled with std **0.66666**, PyTorch posterior scale, verified absent from both installed ONNX graphs) → resample back → RMS level matching (`rms_mix_rate`). Auto pitch (`vc-rvc/src/pitch.rs`): `target_f0` in `rvc.json` (60–600 Hz; absent = 210 Hz, never from model name), slow median-f0 estimate, +first-match jump then ≤1.5 st/s glide, manual transpose stays an offset; live handle `RvcStreamControl.auto_pitch`, setting `rvc_auto_pitch` (`None` = on when `rvc_transpose == 0`).
- `StreamProcessor`: every supported block size (100 ms included) uses 300 ms left context, 20–40 ms lookahead/overlap, up to 10 ms SOLA search and a correlation-aware fade; silent windows bypass inference (`is_silent_window`) and are paced to the recent inference EMA (first one is a discarded calibration conversion) so pauses do not shift the ring fill. Warm-up runs in `spawn_rvc_stream`. Windows: 100 ms → 420 ms (C 100 + L 20 + H 300), 150 → 460, 200 → 520, 300 → 640; default block stays 300 ms. 100 ms was chosen over 200 ms context because the 420 ms window p95 was 74.4 ms before / 65.2 ms after (< 75 % of the 100 ms block) on the DirectML dev GPU.
- Adaptive cushion (`crates/vc-neural/src/cushion.rs`, `CushionController`): pure controller in the neural worker (starts 80 ms, 30 ms floor, 160 ms ceiling; lowers 5 ms every 500 ms when stable; on underrun target = max(80, X+20) and learned floor = max(50, X+15) kept 5 min then relaxed 5 ms/min; underrun holds 15 s doubling to 120 s, inference-only raises keep 4 s doubling to 30 s). The audio callback follows the target lock-free: raising uses a `FadeOut → Silent → FadeIn` state for ONE contiguous silence gap (5 ms fades, no allocation/locks/logging); lowering skips audio only when the dropped+join samples are below -45 dBFS RMS (peek via `as_slices`) or after 10 s of waiting, with a 5 ms crossfade. It lives in the `vc-neural` output ring and does not touch `TrimmedReader` in `vc-audio`, which still bounds clock-drift backlog in the 500 ms device ring. `NeuralStats::latency_ms()` publishes the live latency (frame + applied cushion + extra); UI and probe use it. Non-RVC streams (prefill 0) keep the old fixed path. `sim_stream ... game` = 180 s, +60 ms every 12 s: 2 underrun events / 40 ms missing, then none.
- `RvcStreamControl` holds lock-free live handles read by the worker every chunk: `transpose`, `index_rate`, `protect`, `rms_mix`, `noise_filter`. UI sliders apply live; if the engine is still loading the AI voice, they call `restart_engine_if_running()`.
- Supported models: RVC v2 **with f0**, 40 or 48 kHz only, `content_dim = 768` (generator input signature above). Converter rejects v1, no-f0 ("nono"), 32 kHz and other layouts with clear messages.
- Converter (`.pth`/`.pt`/`.ckpt` → ONNX): `convert_pth.py` loads in float32 (`is_half=False`), keeps every generator weight (only training-only `enc_q` is absent), calls `remove_weight_norm()` (bit-identical weights), exports fp32 ONNX opset 16 with `do_constant_folding=False`. No quantization/pruning/fp16. See `docs/TECHNICAL.md` § "Converter fidelity (audited 2026-12-31)".
- Converter classification lives in `converter_file_kind()` (`crates/vc-app/src/main.rs`): `.pth`/`.pt`/`.ckpt` → convert, `.onnx` → install directly, `.safetensors` → specific error, everything else refused. Drag & drop uses the same set.
- Noise controls in the AI tab (inside the collapsed-by-default **Advanced voice settings** section, plain labels with the technical terms in their unchanged tooltips): RNNoise checkbox in the main part, then **Noise filter** (`rvc_noise_filter`), **Silence background when not speaking** (noise gate, shared `params.gate_threshold_db` with hysteresis; live readout `Input now: -xx dBFS (peak)` + `GATE CLOSED`), **Follow my volume** (`rvc_level_match` strength 0..1; `rms_mix_rate = 1 − strength`), **Similarity to the target voice** (`rvc_index_rate`) and **Protect consonants and breaths** (`rvc_protect`, 0..0.5, 0.5 = off; shown only with an index). `protect_weight` lives in `crates/vc-rvc/src/faiss.rs`.
- Built-in presets order: `Natural, High, Deep, Chipmunk, Monster, Radio, Robot, Cave, Megaphone, Baby, Woman`. The first eight fill the global hotkey slots `Ctrl+Alt+1…8` - append new built-ins after them, never insert before. PT names (`Agudo, Grave, Monstro, Rádio, Robô, Caverna, Megafone, Bebê, Mulher, Chipmunk, Natural`) map in both directions in `Lang::preset_name`. `PRESETS_SCHEMA = 4` in `vc-presets/src/lib.rs`: `load_presets` runs `merge_new_builtins` (schema < 1), `migrate_target_f0_builtins` (schema < 2, legacy fixed +9/+9 and +6/+5 Baby/Woman) and `migrate_retuned_builtins` (schema < 4, untouched beta.10 schema-2 or initial schema-3 test-build built-ins -> current presets; preserves localized names, edits, custom presets and deletions). Current Woman: target 200 Hz / formants +2.8 st / gain +1.0 dB; Baby: target 310 Hz / formants +5.0 st / gain +1.0 dB. Pitch/formants are one formant-aware TD-PSOLA stage (`vc-dsp/src/pitch.rs`, `process_shaped`, 20 ms fixed shared latency, pitch ratio 0.58-4.0, formant ratio 0.5-2.0, low-band voicing hold, similarity-followed marks; no separate formant warper). Synthetic-vowel regressions live in `crates/vc-dsp/tests/vowel_regressions.rs` (5 failing tests document known engine defects; do not fix DSP without owner approval). Single-instance guard in `vc-app/src/single_instance.rs` (named mutex; updater passes `--restarted-by-update`).

## UI, language and documentation rules

- **Every user-facing string must be added in English and Brazilian Portuguese** with `lt!`/`lf!` (`crates/vc-app/src/i18n.rs`); English is the default, PT is toggled in the footer. Preset display names go through `Lang::preset_name`. Repository docs, comments, commit messages and code identifiers are in English.
- **Headless testing only:** never launch the GUI, never use window/focus automation (`SetForegroundWindow`, clicks, topmost, etc.) in tests or scripts. Verify UI via `cargo test`, headless probes/examples, or (only if unavoidable) temporary `egui_kittest` snapshot tests that are removed afterwards together with the temporary dev-dependency (restore `Cargo.lock`).
- No new runtime dependencies unless truly necessary; adding any changes `Cargo.lock`, `THIRD_PARTY_NOTICES.md` and `THIRD_PARTY_LICENSES.md` (CI checks cargo-about output). Keep runtime-crate/license counts in docs in sync.
- Docs must stay in sync with behaviour: `README.md` (features, AI steps, FAQ, test count), `docs/TECHNICAL.md` (status line / phase, bullets, layouts, test counts, roadmap, known limitations), `docs/MODELS.md` (model formats, `rvc.json`, troubleshooting), `CHANGELOG.md`, and `docs/releases/v<version>.md`. Be honest about what was verified (metric/unit tests vs human listening; no real `.index` on disk for Egirl; synthetic index checks).
- Phase history and design rationale live in `docs/TECHNICAL.md`; read the relevant section before changing RVC/DSP/converter code.

## Verification tips

- `vc-rvc` examples: `convert_wav` (offline `.pth`-less ONNX conversion check: `--generator`, `--shared`, `--input`, `--output`, `--transpose`, `--index-rate`, `--protect`, `--rms-mix`, `--noise-filter`, `--sample-rate`, `--hop`, `--backend auto|directml|ort-cpu`); `bench_chunks <pack> <shared> <cpu|directml> [window_ms] [iters=50] [wav]` prints avg/p50/p95/max and stage averages; `compare_stream` for seam metrics; `sim_stream <pack> <shared> <wav> <chunk_ms> <seconds> [game] [at_s:delay_ms:frames ...]` runs the real DirectML stream without audio devices (real-time blocks, adaptive cushion, optional injected conversion delays; `game` = one +60 ms block every 12 s); `probe` example in `vc-audio` takes `--rvc <model_dir> <shared_dir> [transpose] [chunk_ms] [index_rate] [rms_mix_rate] [noise_filter] [protect]`.
- Weight packs / test audio generation can use Windows `System.Speech` (TTS to WAV); scratch files belong under `%TEMP%\opencode`, never inside the repo.
- DirectML results can vary slightly run-to-run (tiny floating-point differences); use the CPU backend (`--backend cpu` / `ORT`) when comparing outputs bit-for-bit. A synthetic FAISS index must be 768-dimensional to load (`dim != 768` indexes are ignored by auto-detection).
- Base model pins live in `crates/vc-rvc/src/download.rs`; converter pack pins (`PACK_FILE_NAME`, `PACK_URL`, `PACK_SIZE = 212_250_761`, `PACK_SHA256`) in `crates/vc-app/src/converter.rs`. The release workflow reuses the newest converter pack asset renamed to the new version.

## Releases (strict process)

Never move or delete an existing tag, and never replace assets under an already-published version. Every change that ships to users gets a **new version + new tag + new release**.

1. Update docs for the new version: `CHANGELOG.md`, `README.md`/`docs/TECHNICAL.md` as needed, and create `docs/releases/v<version>.md` using placeholders `{{VERSION}}`, `{{EXE_SIZE}}`, `{{EXE_SHA256}}`, `{{SETUP_SIZE}}`, `{{SETUP_SHA256}}` (the workflow validates/substitutes them). Mention the converter pack line (212,250,761 bytes, SHA-256 `a255d2d376baf1bd4bedc6eeaa22f1bda36907904d3fd0e2c41f74b7ebc1ea13`) if assets are listed.
2. Run `python scripts/bump_version.py <version> --dry-run`, then without `--dry-run`. It updates `Cargo.toml`/`Cargo.lock`, README badge, `about.hbs`, `THIRD_PARTY_NOTICES.md`, `docs/TECHNICAL.md`, `installer/VoiceChanger.iss`, converter pack references and regenerates `THIRD_PARTY_LICENSES.md` (needs `cargo-about` and cached crates). Commit the bump together with the feature/docs commit or as the feature commit before dispatch (the release workflow itself runs the bump on the runner).
3. Commit, push `main`, wait for the `CI` workflow to pass (`tests`, clippy, license check).
4. Dispatch `release.yml` via GitHub REST: `POST /repos/CowJuice69/VoiceChanger/actions/workflows/release.yml/dispatches` with `{"ref":"main","inputs":{"version":"<version>","dry_run":"true"}}`, wait for success; then dispatch again with `"dry_run":"false"`. Auth token can be read via `("protocol=https`nhost=github.com`n`n" | git credential fill)` (password line). Headers: `Authorization: Bearer <token>`, `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, a `User-Agent`.
5. The real run tests, clippy, builds the portable exe and Inno Setup installer, runs the silent install/uninstall test, uploads all assets to a prerelease, commits `Release v<version>` and creates tag `v<version>`. Verify via the releases API (id, assets, sizes, SHA-256 digests, no leftover `{{PLACEHOLDER}}`), then `git pull --ff-only`, download the exe/setup into `dist/`, verify SHA-256, remove `target/`, and clean temp scratch.

PowerShell on this machine has no `tar` on PATH and no `curl.exe` alias by default — use `Invoke-RestMethod`/`Invoke-WebRequest`/`System.Net.Http.HttpClient`, and Python's `zipfile`/`tarfile` when needed.
