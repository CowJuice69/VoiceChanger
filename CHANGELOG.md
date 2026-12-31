# Changelog

All notable changes of VoiceChanger.

## Unreleased — formant-aware PSOLA voice shaper

- **Formant-aware PSOLA engine**: formants are moved inside the PSOLA grains themselves — voiced grains are Hann windows with half-width `period / formant_ratio`, placed every `period / pitch_ratio` and replayed at `formant_ratio` speed (cubic Hermite), with `clamp(sqrt(pitch_ratio / formant_ratio), 0.5, 2.0)` gain and per-sample window-sum normalization. The first mark in a voiced run is the low-band peak; following marks follow the previous mark by waveform similarity in the next period. When the tracker briefly loses f0, voicing is held for up to 300 ms while the sound is dominated by the low band (fricatives release at once); unvoiced frames use short warped Hann grains. Pitch ratio range 0.58–4.0, formant ratio 0.5–2.0 (±12 st). One fixed **20 ms** latency at 48 kHz is shared by pitch and formants (the old formant STFT/independent warper is removed; Natural remains an exact zero-latency bypass). A custom preset's Formant value now moves the spectral envelope close to the requested ratio instead of only tilting it. No allocations in `process_shaped` (counting-allocator test).
- **Presets retuned for the new engine (schema 4)**: Baby target 310 Hz, formants +5.0 st, gain +1.0 dB; Woman target 200 Hz, formants +2.8 st, gain +1.0 dB; Radio/Megaphone/Robot use −45 dB gates and near-dry gains (−4 / −7 / −4 dB); High/Chipmunk/Deep/Monster/Cave gains are brought back near dry (character, EQ, drive and reverb kept). The target-pitch estimate keeps its first locked agreement, slow 3 s adaptation and bounded 1.5 st/s glide; changing target or leaving target mode resets it.
- **Preset migration (schema 4)**: `migrate_retuned_builtins` replaces a built-in only while every value still exactly matches an untouched copy of either the beta.10 schema-2 built-ins (Woman 205 Hz/+2.75 st, Baby 400 Hz/+7 st, louder Radio/Megaphone, etc.) or the initial schema-3 test-build presets (High −1.7 dB, Chipmunk −3.4 dB, Baby 300 Hz/+5.5 st/−2.6 dB, Woman 200 Hz/+2.5 st/−1.5 dB, old EQ, etc.). Localized display names survive; user edits, renamed copies, custom presets and deleted built-ins are never touched. The schema-2 migration for legacy fixed-semitone Baby/Woman and schema-1 merge behaviour remain. Preset tests now derive expectations from `Preset::builtin()` so candidate Woman/Baby tunings do not break them.
- **Synthetic-vowel regression tests** (`crates/vc-dsp/tests/vowel_regressions.rs`): /a/, /i/, /u/ additive cascade-resonator vowels at 88/110/175 Hz across 44.1/48/96 kHz, checking tracker range 70–500 Hz, formant ratio within 5 % at pitch ratio 1 and 200/310 Hz targets, cycle jitter < 1 %, level within 3 dB, extreme ratios 4.0/0.58 with formant ±12 st and f0 70–500 Hz, sudden ratio/formant/target changes (finite, no large click), no allocation in `process_shaped`, and a white-box check that grains never read past the newest sample. Three pass; **five currently fail and document real engine defects** (reported, engine intentionally not changed here): the tracker cannot reach 500 Hz (250/471 Hz); formant +12 at unity pitch changes pitch/level and misses the formant ratio; extreme ratio/formant combinations lose > 3 dB or emit ~42 % zero samples (ratio 0.58 + formant +12); 200 Hz target on `/i/` at 88 Hz loses ~3.6 dB; switching from an active target preset to Natural can jump ~0.31 at the switch.
- **Dependencies/tooling/docs**: removed the unused `rustfft` dependency from `vc-dsp` (still used by `vc-rvc`); fixed `render_wav` and test clippy lints; `render_wav` remains the offline measurement tool (prints 10 ms block time). Docs/comments updated for the 20 ms shared latency and new mechanics; old invalid HNR/jitter numbers from the withdrawn autocorrelation meter are removed (Praat/parselmouth is the validated meter). RVC voice path unchanged. Tests: 210 total (202 passing, 5 known-failing vc-dsp regression tests, 3 ignored network tests).

## v0.8.0-beta.10 — 2026-12-31

- **Review follow-up (automatic pitch + single instance):** `AutoPitch` (RVC) and `TargetPitch` (effects) now require a short agreement (2 chunks ≥0.25 s voiced / 3 updates ≥0.12 s) before locking the first estimate, staying unshifted meanwhile, so a one-off octave error, cough or another person's word cannot lock a wrong shift; brief outliers after the lock are still ignored, while consistent medians outside ±0.55 octave for about 1 s of voiced speech re-latch and the shift glides there (≤1.5 st/s) instead of jumping. Turning Automatic pitch off/on, changing the voice or changing the target preset starts a fresh estimate; `AutoPitchStatus::clear()` and `AudioEngine::set_rvc_auto_pitch` clear the UI Hz/shift readout immediately. The single-instance guard now matches only another `voicechanger.exe` process window titled `VoiceChanger` (EnumWindows + process image name; never Explorer/other programs), signals the primary instance's show event so its own `show_window` path restores a tray-hidden window with egui state in agreement (plus native show/foreground fallback), and shows a localized message when the instance exists but no window can be found instead of exiting silently. When automatic pitch starts off because an older settings file already had a manual Pitch value, the UI says so clearly in English and Portuguese and explains how to enable it. Stale "delay-line pitch shifter" comments/docs corrected. Tests updated first: agreement, octave-low/high first estimates, brief outlier, new-speaker relatch, toggle/reset readout, preset switch, window matching, show event, localized message and off-state UI strings.
- **Converter security:** `convert_pth.py` loads checkpoints with `weights_only=True`, so a malicious `.pth`/`.pt`/`.ckpt` can no longer run code. **This only takes effect once the converter pack is rebuilt and re-pinned; the published pack is still vulnerable.** The Converter tab now warns about untrusted files.
- **Presets and settings are no longer lost:** a damaged `presets.json` or `settings.json` is kept as `*.invalid-<n>.json` and valid presets in it survive. Deleted Baby/Woman presets stay deleted.
- **Hotkeys and tray work while the window is minimized**, including the emergency mute.
- **Unplugged devices turn the engine off** with a clear message instead of leaving it "On" without audio; a changed Windows default device shows a notice.
- **Latency no longer grows in long sessions:** unneeded audio in the output buffer is skipped with a short crossfade.
- **Effects are soft-limited** above -1 dBFS like the AI voice, so boosted presets do not clip hard.
- **Downloads time out** after 30 s without data instead of hanging, which also lets a cancel through.
- **Updater:** the new exe is copied beside the old one and renamed into place, and an active WAV recording is finalized before the restart.
- **Home screen layout cleanup (no audio/settings changes):** the Real voice (AI) tab now always shows only the voice picker, Pitch, Noise suppression and active warnings/errors; processing block, minimum latency, context/SOLA note, noise filter, gate, level matching, index retrieval, protect, index line and model details live in one collapsed-by-default **Advanced voice settings** section whose header shows the current block size (plain labels, technical tooltips kept). The Turn On/Off button and its status line sit in a fixed bottom panel outside the scroll area on every tab. Aligned slider rows (shared helper in `ui_kit.rs`, unit-tested) and the pitch/noise suppression rows share one label/slider/value grid in English and Portuguese.
- **Low-latency AI voice:** the **100 ms "Minimum latency" block now gets left context + SOLA** like the larger blocks (300 ms context → 420 ms window, p95 inference 65.2 ms after vs 74.4 ms before on the dev GPU); `compare_stream` seams at 100 ms drop from 18.18 to 15.05 dB p95 (worst 29.79 → 23.02 dB) with body 10.40 → 9.74 dB median. UI texts updated in English and Portuguese (label "100 ms (low latency)", context/SOLA note, Minimum latency notice).
- **Adaptive safety cushion** (pure, unit-tested `CushionController`): starts at 80 ms, lowers in 5 ms steps when the measured inference p95 + jitter plus a safety margin fits the block (floor 30 ms), raises quickly on an underrun or a clear inference rise: underrun target = max(80, X+20) with a learned floor max(50, X+15) kept 5 minutes (then relaxed 5 ms/minute) and underrun holds 15 s doubling to 120 s; inference-only raises keep a 4 s hold. The audio callback follows the target lock-free: raising inserts **one contiguous silence gap** (fade out once, silent callbacks popping nothing, fade in once; 5 ms fades); lowering skips only when the dropped + join samples are quiet (< -45 dBFS RMS, ring peek without allocation) or after 10 s of waiting, with a 5 ms crossfade (preallocated scratch; no allocation, locks, logging or I/O). Silent windows are paced to the recent inference time so pauses no longer shift the ring fill. The latency shown in the UI/probe follows the real applied cushion. Device-less `sim_stream` (100 ms block): **180 s `game` scenario (+60 ms every 12 s): 2 underrun events, 40 ms missing, cushion 30–80 ms settling at the 65 ms learned floor, no fallback**; 65 s scenario (+80 ms at 20 s, two +60 ms at 35 s): 2 events, 80 ms missing, cushion 30–130 ms, no fallback. Default block stays 300 ms; slow PCs keep the existing fallback/underrun reporting. No new dependencies.
- **Voice quality pass (2026-12-31):**
  - **RVC latent noise** `rnd` now uses the PyTorch posterior standard deviation **0.66666** (was 1.0). Both installed ONNX graphs (`woman1`, `egirl`) were inspected: `rnd` only feeds `Mul(Exp(logs_p), rnd)`, no exported graph contains the factor, so it is not applied twice.
  - **Only the gate reaches an active AI voice**: while the AI voice converts, pitch, formant, EQ, drive, robot, reverb and gain are bypassed (and their state cleared); if the AI falls back, the full effects chain is applied to the gated block so no raw microphone leaks. UI hints updated in English and Portuguese.
  - **Automatic pitch for RVC** (on by default unless an older settings file already moved the Pitch slider): tracks the speaker's median voiced f0 from RMVPE slowly with octave-outlier rejection and a ≤1.5 st/s glide, shifting towards the voice's `target_f0` (optional in `rvc.json`, 60–600 Hz, default **210 Hz**, never inferred from the name); manual Pitch remains an offset; live toggle + detected Hz readout; `rvc_auto_pitch` in `settings.json`.
  - **TD-PSOLA pitch shifter** replaces the 20 ms two-tap delay line for voiced speech: light YIN f0 tracker (~12 kHz decimated, 10 ms refresh, continuity window), causal 2.5 ms smoothed pitch-mark peak picking, Hann grains around the marks with window sum normalization and synthesis-period-scaled window width, unvoiced frames pass the delayed dry signal with a 6 ms crossfade; formants are preserved (formant warper now applies the absolute `formant_semitones`). Ratio range 0.58–4.0. Latency while active: **15 ms** (was 10 ms average), total pitch+formants **~36.3 ms** (was 31.3 ms) at 48 kHz; no allocations in the callback.
  - **Woman and Baby redesigned with `target_f0`**: Woman targets **205 Hz** with formants +2.75 st and a gentle low cut/presence (no big boosts); Baby targets **400 Hz** with formants +7 st and no extra EQ boost. Optional `target_f0` in `presets.json` (60–600 Hz), editable in *Voice effects → Advanced effect settings → Voice*. Schema-2 migration (`PRESETS_SCHEMA = 2`) replaces old Baby/Woman only when every value still exactly matches the old built-ins (+9/+9 and +6/+5), keeps localized names, never overwrites user edits, custom presets or deleted built-ins. Text says clearly that an adult voice never becomes a real baby's or woman's voice.
  - **Single-instance guard**: a second launch finds the running app through a per-session named mutex (raw kernel32/user32 FFI, no new dependency), restores/brings its window to the foreground and exits; the updater starts the new exe with `--restarted-by-update` so it waits for the old process to release the mutex and takes over (self-update still works).
  - **Offline measurements**: the HNR and jitter figures originally reported here came from the withdrawn autocorrelation meter (invalid even on clean synthetic voices) and are not reproduced; validated voice-quality checks use Praat (parselmouth). The functional changes (RVC posterior noise scale, gate-only routing before the active AI, automatic pitch matching) are covered by unit tests and the current RVC sections; the DSP shifter was subsequently replaced by the formant-aware PSOLA engine described under Unreleased. Current `.index` absent for Egirl; RNNoise/noise filter were not part of the offline renders.
- Tests: 197 passing (+3 ignored network tests). No new dependencies.

## v0.8.0-beta.9 — 2026-12-31

- **Converter accepts more PyTorch checkpoint extensions**: `.pt` and `.ckpt` (same format as `.pth`, any letter case) are accepted in the file dialog and by drag & drop and converted like `.pth`; `.onnx` is still installed directly; `.safetensors` gets a clear message ("not an RVC voice model — use the original `.pth` or an `.onnx`"). New `converter_file_kind` classifier + test.
- **Conversion fidelity audited** (documented in `docs/TECHNICAL.md` § "Converter fidelity" and `docs/MODELS.md`/README FAQ): `.pth → ONNX` loads fp32 (`is_half=False`), keeps every generator weight (only training-only `enc_q` dropped), weight-norm folding is bit-identical (104 tensors, max diff 0.0), exports fp32 ONNX opset 16 with `do_constant_folding=False` — all 325 initializers float32, dynamic axes confirmed. Synthetic RVC v2 48k checkpoint: ONNX Runtime CPU vs float64 reference 33.34 dB SNR vs PyTorch fp32's own 33.67 dB (random-weight network is ill-conditioned: 1e-6 input perturbation → 32.88 dB SNR), so no measurable loss beyond fp32 rounding; no quantization/pruning/fp16.
- Tests: 129 passing (+3 ignored network tests). No DSP/engine changes; docs and release notes `docs/releases/v0.8.0-beta.9.md` updated.

## v0.8.0-beta.8 — 2026-12-30

- **New built-in voice effects: Baby and Woman** (appended after Megaphone; hotkey slots Ctrl+Alt+1…8 unchanged). **Baby**: pitch +9 st, formants +9 st, low −2 dB, mid +1 dB, high +2.5 dB, gate −45 dB (a high, bright, cute voice above Chipmunk). **Woman**: pitch +6 st, formants +5 st, low −2 dB, mid +1.5 dB, high +2 dB, gate −50 dB (natural feminine shift between High and Chipmunk). Portuguese names: **Bebê** and **Mulher** (bidirectional in `Lang::preset_name`).
- **Automatic migration**: `load_presets` appends Baby/Woman once to an existing `presets.json` that still has the original nine built-ins (even with custom presets added) and saves the upgraded list; no duplicate if `Bebê`/`Mulher` is already present; files where an original built-in was deleted are left untouched; `Restore defaults` gives all eleven.
- Tests: 128 passing (+3 ignored network tests) — builtin list/order/values, legacy migration and i18n names covered. No new dependencies; README, `docs/TECHNICAL.md` and release notes updated.

## v0.8.0-beta.7 — 2026-12-29

- **PROTECT (UNVOICED SOUNDS)** slider for voices with a FAISS `.index` (0–50 %, **50 % = off** default, RVC WebUI default 33 %): official RVC `protect` / VCClient `protect` — unvoiced frames (s/t/f consonants, breaths; raw RMVPE f0 = 0 Hz) keep `protect × index blend + (1 − protect) × original ContentVec features`, so consonants stay crisp instead of being pulled toward the training voice. Live via `ProtectHandle` (`RvcStreamControl.protect`), setting `rvc_protect`, `set_rvc_protect`, `convert_wav --protect`, `probe` 9th `--rvc` argument, diagnostics field `rvc_protect`.
- **Live noise-gate readout** in the AI tab: **Input now: -xx dBFS (peak)** (smoothed raw mic peak, 30 ms attack / 250 ms release) and a **GATE CLOSED** pill while below the closing point — set the threshold 6–10 dB above it.
- Tests: 127 passing (+3 ignored network tests); README, `docs/TECHNICAL.md`, release notes and home screenshot updated. No new dependencies.

## v0.8.0-beta.6 — 2026-12-29

- UI text cleanup: the AI loading strip now reads only **"Loading the AI voice (models + warm-up)…"** (removed the trailing "the window stays responsive" wording in English and Portuguese).

## v0.8.0-beta.5 — 2026-12-29

- **Fix:** built-in preset chips now show the English names (High, Deep, Monster, Radio, Robot, Cave, Megaphone) even when `presets.json` was created by an older Portuguese build and stores "Agudo", "Grave", "Caverna", etc. `Lang::preset_name` maps both directions; user presets keep their own names; overwrite detection and the delete message use the localized display name. Workaround in earlier builds: *Voice effects → My presets → Restore defaults*.
- Tests: 124 passing (+3 ignored network tests); i18n test extended.

## v0.8.0-beta.4 — 2026-12-29

- **AI noise controls (inspired by w-okada/VCClient v3)** in *Real voice (AI)*: **Noise filter** checkbox (4th-order Butterworth 100 Hz high-pass + 7.6 kHz low-pass on the 16 kHz RVC input, off by default, live), **NOISE GATE** threshold slider (-80..0 dB, synced with the shared gate), **LEVEL MATCHING (RVC ENVELOPE)** slider (official RVC `rms_mix_rate`; 0 % off, 75 % recommended, +12 dB cap, live).
- Settings `rvc_noise_filter`, `rvc_level_match`; live `RvcStreamControl` handles (`rms_mix`, `noise_filter`, plus transpose/index-rate); diagnostics report includes both.
- Objective evaluation on the Egirl model: 75 % level matching output RMS 0.1129 → 0.0942 (input 0.0928) and envelope correlation 0.87 → 0.91; unit tests for level matching, envelope cap and filter response (40 Hz / 15 kHz > 20 dB attenuation, 1 kHz within 1 dB). README, TECHNICAL, release notes and home screenshot updated; no new dependencies. Tests: 124 passing (+3 ignored network tests).

## v0.8.0-beta.3 — 2026-12-28

- **Voice model guide** (`docs/MODELS.md`): supported RVC v2 formats, adding voices (`.pth` converter, `.onnx`, manual), full `rvc.json` reference, FAISS `.index` retrieval (formats, auto-detection, slider, unsupported formats), license/consent and troubleshooting; linked from README, issue templates and the app.
- **Copy diagnostics** in *Advanced & diagnostics*: copies a plain-text report (version, OS, tab, toggles, hotkeys, RVC voice/index rate, engine devices, neural stats, latencies, xruns, blocks) to the clipboard for bug reports, with inline "Diagnostics copied ✓" feedback; pure `format_diagnostics` function + unit test.
- **QoL**: **Open data folder** button; links to source code, issue tracker ("Report a bug or idea") and voice model guide; README CI badge and "Community & contributing" section.
- **Community files**: `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, GitHub issue forms (bug report, feature request), issue template config and PR template.
- No new dependencies; tests: 121 passing (+3 ignored network tests).

## v0.8.0-beta.2 — 2026-12-28

- **FAISS `.index` retrieval** (`vc-rvc/src/faiss.rs`, pure Rust, no FAISS dependency): reads RVC `IndexIVFFlat` (L2 — modern `IwFl` and legacy) and `IndexFlatL2` files, blends each ContentVec frame with its 8 nearest neighbours (`weight = 1/distance²`, default `index_rate` 0.75) before the generator, auto-detects `*.index` in the voice folder (`added_*` preferred) or `index_file` in `rvc.json`; live **Index retrieval (FAISS)** slider (0–100 %, persisted as `rvc_index_rate`); Converter copies a sibling `.index` when installing a voice. Verified against FAISS 1.16.1 fixtures; feature-level evaluation 79.4 → 12.4 mean distance at 75 %.
- **Kaiser-sinc resampler** in `vc-rvc` (β=10, 48-tap half-width scaled when downsampling, cutoff 0.94×Nyquist): 48→16 kHz passband 6.8 kHz −4.0 dB → −0.05 dB and 9 kHz alias −25.6 dB → −111 dB; 40→48 kHz 10 kHz droop −1.8 dB → 0.0 dB and image −20.5 dB → −138 dB.
- **`rnd` verified** against official RVC ONNX inference (`randn(1, 192, 2F)`): no change needed; RNG distribution/determinism tests added; `RvcStageTimes.index_ms`.
- Tests: 120 passing (+3 ignored network tests).

## v0.8.0-beta.1 — 2026-12-28

- **System tray icon** (`tray-icon` 0.29 + `muda` 0.22): show window, turn VoiceChanger on/off (or cancel loading), mute/unmute output, quit; tooltip shows the state; left-click restores the window. Closing the window now **hides it to the tray and keeps the engine running** by default (`close_to_tray`, checkbox in *Advanced & diagnostics*).
- **Window geometry** remembered in `settings.json` (`window_size`, `window_pos`) and restored on startup; default window is now 880×1000 so every section fits without scrolling.
- **Hotkeys**: new `Ctrl+Alt+V` turns VoiceChanger on/off; `Ctrl+Alt+M` is the emergency mute/unmute of the output (`Ctrl+Alt+1…8` presets unchanged). Toolbar shortcut hint updated.
- **WAV recording**: **● Record WAV** next to the status line records the processed mono voice (16-bit PCM, capture rate) from a lock-free ring buffer to `%APPDATA%\VoiceChanger\recordings\recording-<UTC timestamp>.wav`; finalized on stop, engine off or exit.
- **Test microphone**: 2-second capture of the engine microphone reporting peak/RMS in dBFS without playback, warning when the signal is almost zero.
- **Resumable/cancellable converter pack download**: Cancel keeps the `.part`, Resume continues with HTTP `Range` (and restarts cleanly on 200); verified zip is reused when extraction is cancelled; `vc_rvc::download_verified_with` + local-server tests.
- **Screenshots**: new headless-rendered `home.png` and `converter.png` (old `ai-voice-active.png` removed); Segoe UI Symbol fallback for ✓/⚠ glyphs.
- Dependencies: `tray-icon` 0.29.0, `muda` 0.22.3 → 312 runtime crates / 574 Cargo.lock crates in the notices. Tests: 109 passing (+3 ignored network tests).

## v0.7.0-beta.4 — 2026-12-28

- **Windows installer (Inno Setup 6)**: `VoiceChanger-Setup-<version>.exe` — per-user (no admin), Start Menu + optional desktop shortcut, uninstaller, English/Brazilian Portuguese wizard, bundled VB-Cable package (not installed), notices/licenses; built and silently install/uninstall-tested by the `Release` workflow; portable exe still available.
- **Winget manifests**: `scripts/winget_manifest.py` generates `CowJuice69.VoiceChanger` manifests (version, installer with SHA-256, en-US locale) from the Setup exe; attached to the release as `VoiceChanger-winget-<version>.zip`; submission steps in `packaging/winget/README.md`.

## v0.7.0-beta.3 — 2026-12-28

- **Noise suppression (RNNoise)** before the AI voice: on by default in Real voice (AI) with a live checkbox under the Processing block (`nnnoiseless`, 48 kHz; pass-through at other capture rates), persisted in `settings.json` as `noise_suppression`.
- **RMS noise gate with hysteresis** in the DSP chain: smoothed RMS detector (~10 ms, √2 peak-equivalent), opens at the threshold and closes below 70 % of it (~-3 dB) so short noise peaks do not flap the gate.
- **Soft limiter** on the neural output: transparent below -1 dBFS, smooth tanh saturation towards -0.0009 dBFS.
- Dependencies: `nnnoiseless` 0.5.2 (BSD-3-Clause, pure Rust port of RNNoise) added to `vc-dsp`; 310 runtime crates / 572 Cargo.lock crates in the notices.
- Tests: 95 passing (+3 ignored network tests); `vc-dsp` 29 tests.

## v0.7.0-beta.2 — 2026-12-28

- Maintenance pre-release with no functional changes: validates the GitHub Actions release pipeline (`CI` + `Release` workflows), `scripts/bump_version.py`, versioned release notes in `docs/releases/`, `CHANGELOG.md` and the in-app updater path `0.7.0-beta.1 → 0.7.0-beta.2`.

## v0.7.0-beta.1 — 2026-12-27

- **App icon** embedded in `voicechanger.exe` (Explorer, taskbar, shortcuts, UAC) and shown in the window title bar.
- **Responsive Real voice (AI) tab**: RVC models load on a background thread (`Cancel loading`, loading strip); voice/block/output changes restart in the background; **Pitch (transpose)** applies live on the next chunk; the base-model SHA-256 check runs in the background.
- **Converter tab** (third tab of Step 1): convert RVC v2 `.pth` checkpoints to ONNX with an optional one-time **converter pack** (~212 MB, SHA-256 verified: embedded Python 3.14 + PyTorch 2.16 CPU + RVC exporter modules), or install an `.onnx` generator directly; drag & drop supported; RVC v1 and non-f0 models rejected with clear messages.
- **Less background noise in turbo mode**: silent streaming windows (below -55 dBFS RMS) bypass the network, removing the 100 ms "Minimum latency" hiss in pauses.
- **In-app auto-updater**: checks GitHub Releases at startup and via *Advanced & diagnostics → Check for updates*; `Update available → Download and install → Restart now to update` (size + SHA-256 verified, exe swapped in place and relaunched).
- Ko-fi support link (README, app, `.github/FUNDING.yml`), complete third-party license texts (notices §7 + generated `THIRD_PARTY_LICENSES.md`), shorter README with deep documentation in `docs/TECHNICAL.md`.
- Tests: 88 passing (+3 ignored network tests).

## v0.6.0-beta.1 — 2026-12-27

- First public pre-release: portable Windows x64 app with real-time DSP effects (Natural, High, Deep, Chipmunk, Monster, Radio, Robot, Cave, Megaphone), RVC v2 ONNX voice conversion (ONNX Runtime + DirectML, tract fallback) and VB-Cable virtual microphone (official package embedded, guided install).
- RVC quality mode: 300 ms block + 300 ms left context + 40 ms lookahead + SOLA search + correlation-aware crossfade; turbo 100 ms mode for minimum latency.
- Redesigned egui home screen (EN default, PT toggle), preset persistence, global hotkeys (`Ctrl+Alt+1..8`, `Ctrl+Alt+M`).
- Tests: 75 passing (+1 ignored network test).


> **Later correction:** the HNR/jitter numbers originally in this changelog and in the v0.8.0-beta.10 release notes were measured with an invalid autocorrelation meter and are withdrawn; they are not cited here. Validated periodicity/jitter measurements use Praat (parselmouth).
