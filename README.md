<div align="center">

# 🎙️ VoiceChanger

### Change your voice in calls, games and recordings — free, open source and 100% on your PC

[![License: MIT](https://img.shields.io/badge/license-MIT-38d886?style=for-the-badge)](LICENSE)
[![Version](https://img.shields.io/badge/version-0.6.0--beta.1-38d886?style=for-the-badge)](https://github.com/CowJuice69/VoiceChanger/releases)
[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-2f81f7?style=for-the-badge&logo=windows11&logoColor=white)](#)
[![No account, no cloud](https://img.shields.io/badge/no%20account%20%C2%B7%20no%20cloud-100%25%20local-2f81f7?style=for-the-badge)](#)

<img src="docs/screenshots/home.png" alt="VoiceChanger home screen" width="540">

*Home screen: pick a voice, pick where the sound goes, and click **Turn On VoiceChanger**.*

</div>

---

## ✨ What is it?

**VoiceChanger** turns your microphone into another voice, in real time, on your own computer. It is built to be simple: **choose how you want to sound**, **choose where the sound goes**, and click **one button**. No sign-up, no subscription, and nothing is sent to the internet.

It works in two ways (and you can combine them):

- 🎭 **Voice effects (fast, no perceptible delay)** — Robot, Monster, Chipmunk, Cave, Radio, Megaphone… they change your timbre instantly, right on the audio output. Runs on any PC.
- 🤖 **Realistic AI voice** — a neural voice model (RVC) tries to make you sound like someone else. It needs a bit more latency (~0.6 s in the default mode, ~0.3 s in "Minimum latency" mode) and works faster with a graphics card (DirectML is used automatically; without a GPU it runs on the CPU).

The processed audio can go to your **headphones/speakers** (so you can hear yourself) or to a **virtual microphone** that Discord, OBS and games see as a real microphone.

## 😍 Why use it

- **Free and open source** (MIT license) — no account, no cloud, no watermark, no usage limit.
- **Actually simple** — a 2-step screen, one big button, no servers to configure.
- **Truly private** — the audio never leaves your PC; the app only uses the internet to download the base AI models (and only when you ask).
- **Effects with no delay** — most voice changers only do effects; here they are the fast, lightweight base.
- **Real-time AI** — RVC pipeline (ContentVec + RMVPE + generator) on ONNX Runtime/DirectML, with **SOLA alignment** and left context so the seams sound better; if the AI can't keep up, the app automatically falls back to the effects.
- **Works with any app** — Discord, OBS, games or any program that accepts a microphone: just use a virtual microphone (VB-Cable, free).

## ⚠️ Important: VB-Cable is required to use it as a microphone

For VoiceChanger to show up as a **microphone** in Discord, OBS or games, you need to install **VB-Cable** — a free "virtual audio cable" (donationware from VB-Audio). The app already includes the official package and handles the installation for you:

1. On the home screen, **Step 2**, below the **"Use as a microphone in Discord, OBS or games"** card, click **Install virtual microphone (VB-Cable)**.
2. Finish the official VB-Audio installer window (accept the administrator prompt). **Restart your PC** if `CABLE Output` does not show up afterwards.
3. Done: the header now shows **"✓ VB-Cable installed"** and the microphone card becomes selectable.

**Without VB-Cable**, the app still works normally in **"Listen on my headphones or speakers"** mode (effects and AI), but it warns you in the header (**"⚠ VB-Cable not installed"**) and leaves the microphone card disabled with the note **"⚠ Requires VB-Cable (free)"**. The executable is portable and does not install drivers by itself — you always start the VB-Cable installation yourself, from inside the app.

## 🚀 Quick start in 3 steps

1. **Download and open.** Grab the portable executable from the [**Releases**](https://github.com/CowJuice69/VoiceChanger/releases) page (`VoiceChanger-0.6.0-beta.1-windows-x64.exe`, ~65 MB, Windows 10/11 x64) and double-click it. Nothing to install. If Windows SmartScreen warns that the app is unsigned, click **"More info" → "Run anyway"** — the code is open source.
2. **Choose how your voice will sound.** On the **Voice effects** tab, click a preset and try it. For AI, go to **Real voice (AI)**, download the base models once (~740 MB) and pick an installed voice (see [Using AI voices (RVC)](#-using-ai-voices-rvc)).
3. **Choose where the sound goes and turn it on.** Select **"Listen on my headphones or speakers"** (to test) or **"Use as a microphone in Discord, OBS or games"** and click the green **Turn On VoiceChanger** button.

> 🎤 **For Discord/OBS/games:** install VB-Cable from the app (button in step 2), then pick `CABLE Output (VB-Audio Virtual Cable)` as the **microphone** in the app's voice settings. Turn off "Voice sensitivity / noise suppression" to hear the raw effect.

> 🌐 *English is the default. You can switch the interface to Brazilian Portuguese at any time with the **EN | PT** toggle in the footer (next to the shortcuts).*

<div align="center">

| Home screen | AI voice running |
|---|---|
| ![Home screen](docs/screenshots/home.png) | ![AI voice active](docs/screenshots/ai-voice-active.png) |

</div>

## ❓ FAQ

- **Do I need internet to use it?** Only to download the base AI models once (or the VB-Cable installer, if needed). After that, effects and AI run offline. The VB-Cable package is already inside the executable — nothing about it is downloaded.
- **Do I need a powerful graphics card?** No. Effects run on any PC. AI is faster with a GPU (DirectML is automatic) and also works on the CPU.
- **Why does the AI voice have ~0.6 s of delay?** RVC needs context (300 ms) to keep the voice stable and coherent across blocks. For less delay, use **"Minimum latency"** mode (~0.3 s) or the voice effects (almost no delay). For competitive games, prefer the effects.
- **The AI voice still sounds odd?** The AI is in beta and has been evaluated with objective metrics, not extensive human listening yet. The default mode (300 ms, with context) sounds much better than turbo mode (100 ms). Better voice models and more training data help a lot.
- **Where do I put my AI voices?** In `%APPDATA%\VoiceChanger\models\rvc\<voice-name>\` with `rvc.json` + the generator `.onnx` file. The voice selector has **Open folder** and **Refresh** buttons. See [Using AI voices (RVC)](#-using-ai-voices-rvc).
- **Where are my settings stored?** In `%APPDATA%\VoiceChanger\` (`settings.json`, `presets.json`, `models\`). Nothing is sent to servers.
- **Can I use any voice?** Use only your own voice or voices you are allowed to use. The app never downloads voices and requires `license` and `consent` in `rvc.json`.
- **Is the app code-signed?** Not yet — that is why Windows may show a warning the first time. The code is open source (MIT) and you can inspect or build it yourself.
- **Does it work on Windows 10?** Yes, Windows 10/11 x64. Tested on Windows 11.
- **Can I change the language?** Yes. The app is in English by default; click **PT** in the footer's language switch to use Brazilian Portuguese (click **EN** to switch back). The choice is saved in `settings.json`.

## 🛠️ Common problems

- **I lost sound after installing VB-Cable.** The VB-Audio installer often switches the **Windows default output to `CABLE Input`** (and the input to `CABLE Output`), so system sound goes into the virtual cable and comes out nowhere. Fix: Sound Settings → choose your speakers/headphones as the **default output** and your real microphone as the **default input** (or `Win+R` → `mmsys.cpl` → Playback/Recording tab → "Set as default"), then **restart your PC**. The app also protects itself: "Listen on my headphones" picks a real speaker/headphone if the Windows default is `CABLE Input`, and the engine never captures `CABLE Output`.
- **Discord/OBS does not list `CABLE Output`.** Restart your PC to finish the VB-Cable installation and check that the app header shows **"✓ VB-Cable installed"**.
- **"Audio capture error: A buffer underrun or overrun occurred".** That's a transient buffer hiccup (common when USB microphones start up), not an engine failure. The app keeps running and counts it as "device glitches" in "Advanced & diagnostics".
- **The AI voice sounds rough, choppy or cuts out.** Use the default **300 ms (recommended)** block (300 ms of left context + SOLA alignment + 40 ms crossfade); if it gets worse, try 400–500 ms. **100 ms (minimum)** is turbo mode (no context) and favours latency. Check the status strip for fallback/underrun notices.
- **The AI voice fell back to the effects.** The amber strip in step 1 shows the reason — usually the GPU is busy (heavy game) or the model is too slow. Close other GPU-heavy apps or try a larger block.
- **Windows warned that the app is unknown.** The executable is not code-signed (code signing is expensive, and this is an open project). Click "More info" → "Run anyway" or build it yourself.

## 🤖 Using AI voices (RVC)

1. Open the app, go to the **Real voice (AI)** tab (step 1) and click **Download base models (~740 MB)** — the download is verified with SHA-256 and saved to `%APPDATA%\VoiceChanger\models\_base\`.
2. Put an RVC voice in `%APPDATA%\VoiceChanger\models\rvc\<id>\` with `rvc.json` + the generator `.onnx` (the voice selector has **Open folder** and **Refresh** buttons). Use only your own or consented voices.
3. In the voice card, adjust **Pitch (transpose)**, **Processing block** (default **300 ms — recommended**; **100 ms — minimum** is turbo) and, if you want, the **Minimum latency** button.
4. In step 2 choose **Listen on my headphones/speakers** (to test) or **Use as a microphone…** and click the green **Turn On VoiceChanger** button (~5–8 s to load and warm up RVC the first time). The app shows **"✓ AI voice active (DirectML (GPU))"** with statistics; if something fails, it shows **"The AI voice fell back to the effects: …"** and audio continues with the voice effects.

Example `rvc.json` (`license` and `consent` are mandatory):

```json
{
  "name": "My voice (RVC v2 40k)",
  "description": "Model trained on my own voice / consented voice",
  "license": "CC-BY-4.0 or the model's license",
  "consent": "my own voice, recorded and authorized by me",
  "sample_rate": 40000,
  "hop_length": 400,
  "content_dim": 768,
  "speaker_id": 0,
  "f0": true,
  "generator_file": "generator.onnx"
}
```

> 🔒 **No voice is downloaded or bundled by the app.** Only the generic base models (ContentVec and RMVPE, MIT license) are downloaded — and only when you ask. RVC voices must be provided by you, with declared license and consent. The test model `woman_1.onnx` (from `ozada/onnx_rvc`; voice origin unverified) is used only in local tests; it is not part of the repository or the release.

## 🧩 What's inside (for the curious)

- **Desktop app** in Rust + egui/eframe: 820×944 window, dark theme, cards, tabs, voice selector, big buttons; global hotkeys `Ctrl+Alt+1…8` (presets) and `Ctrl+Alt+M` (toggle output).
- **Effects (pure DSP):** gate, formant warper, pitch shifter, 3-band EQ, drive/robot, reverb, gain — 9 built-in presets + your own saved presets.
- **AI (RVC ONNX):** ContentVec + RMVPE + RVC v2 generator, processed in blocks with left context (300 ms), 20–40 ms lookahead, a 10 ms SOLA alignment search and correlation-aware crossfade; backends DirectML → ONNX Runtime CPU → tract CPU, with automatic fallback.
- **VB-Cable:** official VB-Audio package bundled AS IS, endpoint detection (including `CABLE In/Out 16ch`) and guided installation using the official installer window.
- **All local:** models live in `%APPDATA%\VoiceChanger\`; base model downloads have size and SHA-256 pinned in the code.

---

# 📚 Technical documentation

> **Status: Phase 4 — pre-release v0.6.0-beta.1 — real-time RVC ONNX MVP with a new look** — complete DSP, persistent presets, global hotkeys, virtual microphone via VB-Cable, ONNX neural engine streaming with **ONNX Runtime + DirectML** and **real neural voice via RVC** (ContentVec + RMVPE + RVC v2 generator) with **300 ms left context, SOLA alignment and overlap-add**, **default 300 ms block** (quality mode, ~0.6 s) and a **"Minimum latency"** button (100 ms + neutral DSP, turbo mode, ~0.29 s), with automatic fallback to DSP. Redesigned card-based interface (dark theme, tab badges, voice selector, output cards and gradient primary button).

## How it works inside

### Processing chain (mono, real time)

```
microphone → gate → formant warper → pitch shifter → 3-band EQ → drive/robot → reverb → gain
                                                                                          │
                     optional neural stage: fixed-frame demo model OR RVC ONNX voice (default 300 ms block)
                                                                                          │
                                                                                        output
```

- **Gate** (`NoiseGate`): envelope follower with configurable threshold, attack and release.
- **Independent formants** (`FormantWarper`): 1024-point STFT, cepstral spectral envelope, frequency-axis warp re-applied onto the original phase — changes formants without changing pitch (`pitch +4, formant +2` = +4 st pitch, +2 st formants). Exact bypass when `formant == pitch`.
- **Pitch** (`PitchShifter`): two-tap varispeed delay line with cosine crossfade, 20 ms window (~10 ms average latency when active).
- **3-band EQ** (`ToneEq`): low shelf 250 Hz, peak 2.5 kHz (Q 0.9), high shelf 6 kHz (RBJ biquads).
- **Drive/robot** (`DriveRobot`): normalized `tanh` saturation + 55 Hz ring modulator.
- **Reverb** (`Reverb`): Freeverb-style (4 combs + 2 allpass, feedback 0.88); mix 0 is an exact passthrough.
- **Output gain** in dB. Parameters reach the callbacks through atomics (no locks).

### Neural streaming engine (`vc-neural` + `vc-ort`)

- Dedicated worker thread + lock-free ring buffers; the audio callback only pushes/pulls samples.
- **Automatic fallback to DSP** on any failure: invalid model, inference error, full queue (slow worker) or persistent underruns — the block continues as the DSP output and the UI shows the reason.
- Backends (`backend` in `model.json`): `auto` (DirectML GPU → ONNX Runtime CPU → tract CPU), `directml`, `ort-cpu`, `tract`. One ONNX Runtime environment per process.
- Built-in demo model (`models/demo/`): synthetic network 480 → 8 tanh → 480 that exercises the whole path — **not voice conversion**.

### Real neural voice — RVC ONNX (`vc-rvc`)

Pipeline (`RvcPipeline::convert`, replicating the reference RVC pipeline in ONNX):

```
48 kHz → 16 kHz
  ├─ ContentVec ONNX   source [1,1,n] → embed [1,F,768]   (50 fps)
  │        └─ each frame duplicated ×2 (nearest ×2) → phone [1,2F,768] (100 fps)
  └─ RMVPE ONNX        log-mel 128 HTK bands [1,128,T] → salience [1,T,360] → f0
           └─ last 2F frames, transposed by f0_up_key:
              pitch = coarse bins 1..255 (f0_to_coarse), pitchf = Hz
generator ONNX: phone, phone_lengths, pitch, pitchf, ds, rnd → audio [1,1,2F*hop]
  └─ resampled from the model rate (e.g. 40 kHz) to 48 kHz, trimmed/padded to the input length
```

- **Shared base models** (`%APPDATA%\VoiceChanger\models\_base\`): `contentvec_768.onnx` (ContentVec 768, ~378 MB) and `rmvpe.onnx` (RMVPE, ~362 MB), downloaded **on demand** by the app with **size and SHA-256 pinned in the code** (source: `ohnoitsaninja/rvc-base-onnx` and `ozada/onnx_rvc`, both MIT-licensed on Hugging Face; credit to the original RVC/ContentVec/RMVPE authors).
- **RVC voices** (`%APPDATA%\VoiceChanger\models\rvc\<id>\`): folder with `rvc.json` + generator ONNX. `license` and `consent` are **mandatory** (validated); models without them are rejected. **No voice is ever downloaded automatically** by the app — only the generic base models.
- **Streaming with context, SOLA and a 300 ms default block**: block size configurable in the app (100/150/200/250/300/400/500/750/1000 ms) on the `vc-neural` worker. Each block is converted with **left context** (up to 300 ms of previous audio, discarded from the output — no latency cost), **20–40 ms lookahead** (`block/8` clamped to 20–40 ms) and a **SOLA** search of up to 10 ms for the best phase alignment before the crossfade. The crossfade uses weights that depend on the correlation measured between the two blocks in the overlap region (equal-gain when aligned, equal-power when not), avoiding both the amplitude "step" and out-of-phase cancellation. Blocks under 150 ms run in **turbo mode**: no context, no SOLA and 20 ms lookahead (the minimum). Windows are always multiples of 20 ms (the RVC frame period: 100 fps = 2 × ContentVec's 50 fps), so the frame plan covers the exact window and the converted buffer never gets zero padding at the end that would land in the crossfade tail. An **80 ms safety cushion** of silence before the first real block absorbs inference jitter. The first real block is warmed up when the engine loads (~3 s).

  | Block | Lookahead | Context | RVC window | SOLA |
  |------:|----------:|--------:|-----------:|:----:|
  | 100 ms (turbo) | 20 ms | 0 ms | 120 ms | no |
  | 150 ms | 20 ms | 290 ms | 460 ms | 10 ms |
  | 200 ms | 30 ms | 290 ms | 520 ms | 10 ms |
  | 250 ms | 30 ms | 300 ms | 580 ms | 10 ms |
  | **300 ms (default)** | 40 ms | 300 ms | 640 ms | 10 ms |
  | 400 ms | 40 ms | 300 ms | 740 ms | 10 ms |
  | 500 ms | 40 ms | 300 ms | 840 ms | 10 ms |
  | 750 ms | 40 ms | 290 ms | 1080 ms | 10 ms |
  | 1000 ms | 40 ms | 300 ms | 1340 ms | 10 ms |

- **Measured latency** (`probe --rvc`, DirectML, Natural preset / neutral DSP, HDMI output ~32 ms + input ~10 ms, 3 s, 0 fallbacks/underruns): **300 ms block (default, quality) ≈ 0.56–0.57 s** (300 ms block + 80 ms cushion + 40 ms lookahead + ~90–97 ms inference + ~3.7 ms callbacks + ~42 ms device buffers; + up to 10 ms SOLA → ~0.6 s in practice); **100 ms block (turbo, "Minimum latency") ≈ 0.29 s** (100 + 80 + 20 + ~48 ms inference + ~8.6 ms callbacks + ~32 ms output). With active pitch/formant DSP, add the DSP cost (~10–31 ms). The DSP-only path remains at ~0–31 ms. Details in the [measurements](#rvc-in-real-time--streaming-quality-mode--turbo).
- **Transpose**: verified offline — with `transpose +12`, the median output/input f0 ratio was **1.96** (≈ one octave); with `transpose 0`, **0.99**.
- **CLI examples** (`crates/vc-rvc/examples/`):
  - `convert_wav` — converts a WAV offline and prints timings/RMS;
  - `bench_chunks` — measures ms per converted window (default 0.5 s; accepts the window in ms) on CPU or DirectML;
  - `compare_stream` — converts the same WAV as a whole, in blocks the old way, with context only, and with the new mode (context + SOLA), saves the 4 WAVs and measures spectral distance from the whole-file output in the body and at the seams;
  - `probe_backend` (`vc-neural`) — compares tract / ORT CPU / DirectML on the demo model.
- **Audio probe** (`vc-audio --example probe`): `--neural` (demo model) or `--rvc <pack_dir> <shared_dir> [transpose_st] [chunk_ms]`.

### Desktop app (egui/eframe) and other features

- **Friendly home screen (2-step flow, redesigned 2026-12)** — 820×944 window, dark theme (Windows Segoe UI / Segoe UI Semibold), rounded cards, everything painted with `egui::Painter` in `vc-app/src/ui_kit.rs` (no external images):
  - **Header**: audio-bar logo, name + tagline, pills **"● Off/On"** and **"✓ VB-Cable installed"** (or **"⚠ VB-Cable not installed"** in amber).
  - **Step 1 "Choose how your voice will sound"**: segmented tabs with badges (`Voice effects · fast` | `Real voice (AI) · ~0.6 s`, active tab with a green underline). In Effects: preset chips, advanced settings and "My presets" collapsed. In Real voice (AI): voice selector card (initial avatar, name + `AI` tag, metadata `RVC v2 · 40 kHz · license … · consent declared`; click opens the voice list + "Open folder"/"Refresh" inline), **Pitch (transpose)** with slider and value pill, **Processing block** field opening the blocks inline (`300 ms (recommended)`), context + SOLA tip next to the **"⚡ Minimum latency"** button, AI status strip (green "✓ AI voice active (DirectML (GPU))" with blocks/inference/failures, or amber fallback strip) and "Model technical details" collapsed.
  - **Step 2 "Choose where the sound goes"**: two radio cards with icons (headphones/microphone) — **"Listen on my headphones or speakers"** (shows the real target: explicit choice, Windows default, or the first real speaker when the default is `CABLE Input`; never the virtual cable) and **"Use as a microphone in Discord, OBS or games"** (shows "✓ VB-Cable installed" or, when missing, the disabled card with "⚠ Requires VB-Cable (free)" and the amber panel "To use it as a microphone, install VB-Cable (free) — it is required" with the guided install button). Selecting the virtual microphone shows the green "Virtual microphone ready" strip with `CABLE Output` instructions.
  - **Primary button** in a green gradient (or red "Turn Off VoiceChanger" while running) with a power icon, and a status line below: "All set · DirectML (GPU) · estimated latency ~0.56 s · AI takes ~5 s to load" (the estimate follows the chosen block; in Effects it shows the DSP latency) or, while running, "Capturing … playing on …".
  - **Footer**: **"▸ Advanced & diagnostics — devices, latency, tests"** expands a card with output device, output checkbox, measurements (`ui_meters`), neural test model, hotkeys and data folder; shortcuts highlighted on the right. Responsive layout (minimum 660×720; cards and text adapt).
  - **Language**: English by default, with an **EN | PT** toggle in the footer (Brazilian Portuguese); the choice is stored as `"language"` in `settings.json`. Built-in preset names are localized too (e.g. "Monster" / "Monstro"); notifications from lower-level components (devices, model loading) are in English.
  - States verified by screenshots: idle AI tab, voice and block menus open, Effects tab, virtual microphone selected, advanced expanded, **running with RVC** (green status, blocks converted, "Turn Off" CTA), narrow window, the **no-VB-Cable** state (amber pill, disabled microphone card and install panel) and the Portuguese toggle.
- **VB-Cable**: detects `CABLE Input`/`CABLE Output` and also the multichannel endpoints `CABLE In 16ch`/`CABLE Out 16ch` (the canonical pair is preferred; the `16ch` endpoint is recognized as a virtual cable and is never treated as a "real speaker"), guided installation through the official VB-Audio installer (official package bundled AS IS), onboarding instructions and attribution (www.vb-cable.com, donationware, link to donate).
- **Presets**: 9 built-in + save current settings with a name, overwrite, delete, restore defaults.
- **Persistence** in `%APPDATA%\VoiceChanger\` (or `VOICECHANGER_DATA_DIR` if set): `presets.json`, `settings.json` (preset, parameters, monitor, output, neural model, RVC voice, transpose), `models/`.
- **Global hotkeys**: `Ctrl+Alt+1…8` = presets; `Ctrl+Alt+M` = toggle output.

### Layout

```
crates/
  vc-dsp/      pure DSP (gate, formant STFT, pitch, EQ, drive/robot, reverb) — 22 tests
  vc-presets/  JSON schema, built-in presets, persistence — 8 tests
  vc-audio/    cpal (capture/output), devices, ring buffers, latency, neural/RVC stage — 4 tests
  vc-cable/    VB-Cable: detection (incl. CABLE In/Out 16ch), bundled official package, extraction and elevated setup — 5 tests
  vc-ort/      ONNX Runtime (ort 2.0): DirectML/CPU sessions and multi-input/output wrapper
  vc-neural/   ONNX streaming, worker, fallback, built-in demo — 11 tests
  vc-rvc/      RVC ONNX: ContentVec, RMVPE (mel + decode), generator, streaming with context + SOLA + overlap-add, downloader — 22 tests (1 network test ignored)
  vc-app/      egui/eframe binary (main.rs + ui_kit.rs: theme/fonts/painted widgets + i18n.rs: EN/PT) — 2 tests
docs/screenshots/  real app screenshots used in this README
tools/gen_demo_model.py   demo neural model generator (Python + onnx + numpy)
vendor/vb-cable/          official VBCABLE_Driver_Pack46.zip (AS IS) + license README
installer/                VoiceChanger.iss, INFO-BEFORE.txt and build-installer.ps1 (Inno Setup 6)
test-assets/              local test artifacts (gitignored — ~1 GB of downloaded models)
```

## Building and running (development)

Requires stable Rust (tested with 1.100) and the MSVC toolchain on Windows.

```powershell
# app
cargo run -p vc-app --release

# tests (unit and light integration; does not use the large models)
# current total: 74 tests passing (the network test is ignored by default; it was run with --ignored and passed)
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app

# network test ignored by default (downloads a small file from Hugging Face and validates SHA-256)
cargo test -p vc-rvc -- --ignored download_verified_live_small_file

# compare backends on the demo model (tract / ORT CPU / DirectML / auto)
cargo run -q -p vc-neural --example probe_backend --release

# latency probe (silent)
cargo run -q -p vc-audio --example probe --release
cargo run -q -p vc-audio --example probe --release -- --neural
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0          # default 300 ms block
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0 100      # turbo (Minimum latency)

# offline RVC conversion (example; requires models downloaded to test-assets\rvc-test)
cargo run -q -p vc-rvc --example convert_wav --release -- --generator "test-assets\rvc-test\woman_1.onnx" --shared "test-assets\rvc-test" --input "test-assets\speech.wav" --output "test-assets\out_woman1.wav" --transpose 0 --sample-rate 40000 --hop 400

# per-window inference cost on each backend (window in ms; e.g. 640 = 300 block + 40 lookahead + 300 context)
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" cpu 640
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" directml 640

# compare the same WAV as a whole x in blocks (old, context, context + SOLA) and listen to the seams
cargo run -q -p vc-rvc --example compare_stream --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" "test-assets\speech.wav" --chunk-ms 300 --backend directml
```

### Building the installer (Inno Setup 6)

The app installer (which only copies `voicechanger.exe`, the official VB-CABLE package and the attribution files; **it does not install drivers or download models**) is built with:

```powershell
winget install --id JRSoftware.InnoSetup -e   # if Inno Setup 6 is not installed yet
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

Output in `dist\VoiceChanger-Setup-0.6.0-beta.1.exe`. `iscc.exe` is not installed on the development machine, so the `.iss` has not been compiled/tested here yet; the pre-release ships the portable executable (`voicechanger.exe`).

## Measurements on the development machine (AMD Ryzen + Radeon RX 7600, 32 GB)

### DSP + HDMI output (Phases 1–2)

Probe with `pitch +4 st`, `formant +2 st`, EQ, 6 dB drive, 0.15 reverb; USB PnP microphone 48 kHz/2ch/F32; output `2 - LG ULTRAGEAR (AMD High Definition Audio Device)`:

```
Estimated DSP: 31.31 ms
t=0.5s  callbacks=8.76 ms  in_dev=10.04 ms  out_dev=31.75 ms  total≈81.86 ms  xruns=0
Median callback latency: 8.99 ms
```

- DSP = 31.3 ms with independent pitch and formants active (10 ms pitch + 21.3 ms warper); HDMI output reports ~32 ms of shared WASAPI buffer. Device timestamps are estimates; the total does not include ADC/DAC or propagation.

### Demo neural model (Phase 3/4)

- tract CPU: 0.020 ms/frame on the audio probe (301 frames in 3 s, 0 underruns, total ~78–102 ms).
- `probe_backend` on the demo model (200 iterations): tract **0.251 ms/frame**; ORT CPU **0.040 ms/frame**; DirectML **0.235 ms/frame**; `auto` → DirectML. On this tiny model DirectML loses to ORT CPU (dispatch overhead); the advantage shows up on large models such as RVC.
- `--neural` probe in release (DirectML): 301 frames in 3 s, 0.583 ms/frame, 0 underruns, 0 xruns, total ~79.1 ms.

### Real RVC — offline conversion (`convert_wav`, DirectML)

Synthetic TTS speech (Microsoft David voice, 48 kHz), **6.12 s**, converted with the `woman_1.onnx` test model (RVC v2 **40 kHz**, hop 400; ContentVec 768 + RMVPE):

```
pipeline loaded in 3.32 s — generator backend: DirectML (GPU)
converted in 5.16 s (0.84x real time) — 293976 samples at 48000 Hz
RMS input 0.0716 / output 0.0599 | output peak 0.705 | NaN/inf: 0
```

- Analysis of the converted WAV (same length, 293,976 samples): **envelope correlation 0.89** in the active region (aligned speech, not noise); **median f0 93.3 Hz → 92.8 Hz (ratio 0.99)** — pitch preserved; **spectral centroid 1655 Hz → 4010 Hz** — timbre changed clearly.
- With `--transpose 12`: median output/input f0 ratio **1.96** (≈ +1 octave), no NaN, peak 0.853.
- In later runs (DirectML already warm / clocks high), the same clip converted in **2.30 s (0.37× real time)**.

### Real RVC — real-time streaming (quality + turbo modes)

`bench_chunks` (converted window at 48 kHz, 5 iterations). The window is `context + lookahead + block`:

```
CPU      : 500 ms window: block 0 = 295 ms; blocks 1..4 = 286/310/289/291 ms   (average 294 ms)
DirectML : 500 ms window: block 0 = 3336 ms (kernel warm-up/compilation)
           blocks 1..4 = 180/172/180/173 ms                     (average 176 ms; older run)
```

→ DirectML is ~1.7× faster in steady state, but has warm-up on the first block (seconds); that is why `spawn_rvc_stream` **warms up the pipeline at load time** with the same streaming window (otherwise startup underrun fallback triggered).

**Inference cost per window** (release, DirectML, steady average of 4 blocks; ~50–70 ms is the generator, the rest is ContentVec + RMVPE + mel + resamples):

| Block | RVC window | Average inference | Block budget | Headroom |
|------:|-----------:|------------------:|-------------:|---------:|
| 100 ms (turbo) | 120 ms | 65 ms | 100 ms | ~35 ms |
| 150 ms | 460 ms | 83 ms | 150 ms | ~67 ms |
| 200 ms | 520 ms | 89 ms | 200 ms | ~111 ms |
| **300 ms (default)** | 640 ms | 89 ms (79–101 ms across runs) | 300 ms | ~210 ms |
| 500 ms | 840 ms | 87 ms | 500 ms | ~413 ms |

DirectML cost grows slowly with the window (a 640 ms window costs ~89 ms), so the 300 ms block has ~3× headroom for the worker. The 1340 ms window (1000 ms block) took ~122 ms (dev build). The quality gain comes from context, not from spending more GPU time.

**`--rvc` probe (neutral DSP, DirectML, monitor off, 3 s, HDMI output):**

| Block | neural (block + cushion + lookahead) | average inference | estimated total | blocks in 3 s | underruns | fallback |
|------:|-------------------------------------:|------------------:|----------------:|--------------:|----------:|:--------:|
| 100 ms (turbo) | 200 ms | 48.2 ms | 289 ms | 29 | 0 | no |
| 150 ms | 250 ms | 83.8 ms | 382 ms | 19 | 0 | no |
| 200 ms | 310 ms | 72.1 ms | 433 ms | 14 | 0 | no |
| **300 ms (default)** | 420 ms | 97.2 ms | 561 ms | 9 | 0 | no |
| 500 ms | 620 ms | 107.0 ms | 767 ms | 5 | 0 | no |

- The "neural" value already sums block + 80 ms cushion + lookahead (20 ms in turbo, 40 ms in quality mode). The total = callbacks (~3.5–8.6 ms) + DSP (0) + neural + inference + device buffers (~10 ms input + ~32 ms HDMI output). SOLA shifts the new block by up to 10 ms (average ~5.6 ms in the offline test), so the real total in the default mode is around ~0.57 s (the UI rounds to ~0.6 s).
- **DSP cost**: with an active pitch/formant preset, add ~31 ms of DSP (the **Minimum latency** button applies the Natural preset to zero that out; a hint appears when the current DSP adds latency).
- **Safety cushion**: with overlap-add but no cushion, an older run had **1 underrun of 480 samples (~10 ms)** because the output buffer had zero headroom between blocks. The 80 ms cushion before the first block fixed it: **0 underruns** across the five configurations above (including 150 and 200 ms, which now also use ~300 ms left context — the ~72–84 ms inference fits the 150/200 ms budget).
- `--rvc` without warm-up failed as expected (1.7 s/block on first use → automatic fallback to DSP in ~3 s).

**Offline comparison with the same WAV** (`compare_stream`, `test-assets\speech.wav`, 6.12 s, DirectML, 300 ms block): log-spectral distance (dB, 512-point FFT with Hann, 5 ms hops) against the whole-file conversion, after undoing lookahead and the SOLA shift; "seams" = frames whose window touches the 40 ms blend region. Lower is closer to the whole-file conversion:

| Variant (300 ms block) | Body: median / p95 | Seams: median / p95 / worst |
|---|---|---|
| `old` (no context, L = 20 ms, no SOLA) | 10.2 / 17.3 dB | 11.4 / 29.0 / 41.4 dB |
| `context` (300 ms context + L = 40 ms, no SOLA) | 9.5 / 14.2 dB | 9.9 / 16.1 / 18.5 dB |
| `new` (context + 10 ms SOLA + correlation-aware crossfade) | 9.6 / 13.9 dB | 9.6 / 14.8 / 16.3 dB |

Left context is what brings the seams closest to the body; SOLA reduces the p95 (16.1 → 14.8 dB) and the worst case (18.5 → 16.3 dB) at the seams. In turbo (100 ms block, no context/SOLA), the same test gives 11.5 dB median in the body and 12.2 dB at the seams (p95 ~25 dB): the 120 ms window makes RVC worse overall, not just at the seams — which is why 300 ms is now the default and turbo became an explicit option.

WAVs to listen to (same voice, same text): `test-assets\stream-compare\speech_{inteiro,antigo,contexto,novo}.wav` (300 ms block) and `test-assets\stream-compare-100\...` (100 ms block). These numbers are objective; final naturalness and timbre still need human listening, paying attention to long vowels.

## Known limitations

- **Real-time RVC is an MVP**: the default mode (300 ms block, Natural preset, DirectML) has an estimated total of **~0.56–0.57 s** (300 ms block + 80 ms cushion + 40 ms lookahead + ~90–97 ms inference + ~42 ms device buffers + ~4 ms callbacks), plus up to 10 ms of SOLA. Turbo mode (100 ms, no context) is **~0.29 s** (floor: 100 ms block + 80 ms cushion + 20 ms lookahead + ~48–65 ms inference + buffers), but sounds worse overall. It is suitable for calls; for competitive games, the DSP-only path (~0–31 ms) remains the lowest-latency option. Voice quality **has not been evaluated by human listening** yet — compare the `compare_stream` WAVs and the fallback/underrun status in the app.
- **RVC — supported format**: only RVC v2 generators with real `f0`, `content_dim = 768`, output rate a multiple of 100 Hz × hop (`hop_length = sample_rate/100`) and the ONNX signature `phone, phone_lengths, pitch, pitchf, ds, rnd → audio`. v1 models (256), pitchless (nono) models and other input names are not accepted. **No FAISS retrieval index** (timbre comes only from the generator). No fp16. Linear resampling (not mastering-grade). The model is loaded entirely (3 ONNX sessions, ~1.1 GB of weights; ~2 GB of RAM in total).
- **RVC quality was evaluated only with metrics**: envelope, f0, centroid and spectral distance against the whole-file conversion (on TTS), not with human listening or a real voice. Listen to the `compare_stream` WAVs to judge.
- **Test voice**: `woman_1.onnx` comes from `ozada/onnx_rvc` (MIT-licensed repository, but the voice's origin/consent is not verified) — use only for local tests; it is neither downloaded nor bundled by the app. The app only downloads the base models (ContentVec/RMVPE, MIT repositories); voices must be provided by the user with declared `license`/`consent`.
- **Demo neural model**: synthetic filter, not voice conversion.
- **DSP quality**: the formant warper is a PoC (may sound slightly metallic on large shifts); the delay-line pitch shifter has artefacts on large shifts; mono reverb with fixed decay; mono processing.
- **VB-Cable**: real driver installation has not been exercised on the development machine (it would require UAC, a driver and a reboot); extraction of the official package, SHA-256, detection with the expected names and the app running without VB-Cable were tested.
- **App installer**: Inno Setup script ready, but `iscc.exe` was not installed; not generated/tested yet.
- **No tray icon**: hotkeys work while the window is minimized, but closing the window exits the app.
- Input and output on different devices may drift (distinct clocks). Tested on Windows 11 only.

## Roadmap

- **Phase 0 (done)**: audio PoC, UI, first presets, latency measurement.
- **Phase 1 (done)**: independent formants, EQ, drive/robot, reverb, on-disk presets, global hotkeys, persistent config, detailed latency.
- **Phase 2 (done)**: VB-Cable bundled AS IS, detection, guided installation, routing to `CABLE Input`, `CABLE Output` onboarding, Inno Setup installer (script).
- **Phase 3 (done)**: ONNX neural streaming engine with worker and automatic fallback, manifest with license/consent, built-in demo.
- **Phase 4 (MVP done)**: ONNX Runtime + DirectML backend, complete RVC ONNX pipeline (ContentVec + RMVPE + generator), block streaming with automatic fallback — now with a 300 ms default block, 300 ms left context, 20–40 ms lookahead, 10 ms SOLA and correlation-aware crossfade (100 ms turbo without context) —, base model downloader with SHA-256, voice/transpose/status UI, offline, benchmark and stream-comparison examples.
- **Next steps**: human listening of the `compare_stream` WAVs and parameter fine-tuning (context size, SOLA window, crossfade); parallelize ContentVec and RMVPE per block; adaptive headroom and sub-100 ms blocks with a causal/streaming model to attack the ~0.29 s floor; curated voice catalog with clear license/consent (optional download from the app); fp16/DirectML and session caching; tray icon; build/validate the installer; app code signing.

### About a custom microphone driver

There is no free code-signing for a new Windows kernel driver (Microsoft attestation is free, but requires an EV certificate). An open-source custom driver derived from Microsoft's **SysVAD** sample (MS-PL) remains a future option if there is funding for the certificate or a signed open driver (e.g. `hostmic`, still experimental).

## VB-Cable: what is bundled and why

- `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` — official VB-Audio package (origin https://vb-audio.com/Cable/), **unmodified**, SHA-256 `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90` (verified by test). The binary embeds these bytes via `include_bytes!`.
- The EULA inside the package allows copying/redistributing AS IS with attribution, but conditions integrating the package into another installation procedure on the author's agreement; VB-Audio's licensing page allows AS IS distribution alongside another app and mentions silent installation in the donationware model. We took the conservative path: untouched package, installation started by the user, and the **official setup with its own window** (no silent mode), with attribution (www.vb-cable.com, donationware) and a donation link in the app, installer and README.
- In professional environments, distributors must buy volume licenses from VB-Audio. VB-CABLE A+B and C+D cannot be bundled.
- Full details: [`vendor/vb-cable/README.md`](vendor/vb-cable/README.md).

## Credits and third-party licenses

> 📄 The complete list of third-party components, licenses and attributions — including the **311 Rust libraries** compiled into the executable, ONNX Runtime, DirectML, bundled fonts, VB-Cable and downloaded models — is in **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)**.

- [VB-Cable](https://vb-audio.com/Cable/) — VB-Audio Software, donationware. Official package AS IS in `vendor/vb-cable/`; origin www.vb-cable.com; donate at https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
- **RVC / ContentVec / RMVPE / HuBERT**: RVC-Project (MIT), ContentVec (MIT), RMVPE (MIT), HuBERT/fairseq (MIT). ONNX weights used in tests/downloader: `ohnoitsaninja/rvc-base-onnx` and `ozada/onnx_rvc` (MIT license declared on Hugging Face), with credit to the original authors. The `woman_1.onnx` voice model is a local test artifact only.
- [cpal](https://github.com/RustAudio/cpal), [ringbuf](https://github.com/agerasev/ringbuf), [rustfft](https://github.com/ejmahler/RustFFT), [egui/eframe](https://github.com/emilk/egui), [global-hotkey](https://github.com/tauri-apps/global-hotkey), [zip-rs](https://github.com/zip-rs/zip2), [sha2](https://github.com/RustCrypto/hashes), [windows-sys](https://github.com/microsoft/windows-rs), [tract](https://github.com/sonos/tract), [ndarray](https://github.com/rust-ndarray/ndarray), [ort](https://github.com/pykeio/ort) / [ONNX Runtime](https://github.com/microsoft/onnxruntime) (MIT; © Microsoft), [DirectML](https://www.nuget.org/packages/Microsoft.AI.DirectML) (© Microsoft; proprietary redistributable), [ureq](https://github.com/algesten/ureq), [hound](https://github.com/ruuda/hound) — libraries used by the project (details and licenses in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)).
- Demo neural model: generated by this project (`tools/gen_demo_model.py`), MIT license.

## License

The project's own code is released under the **MIT license** — see [`LICENSE`](LICENSE) (Copyright © 2026 CowJuice69).

Third-party files and models keep their own licenses: the official VB-CABLE package is VB-Audio donationware (distributed AS IS; see `vendor/vb-cable/README.md`), `DirectML.dll` follows Microsoft's DirectML license terms, the ONNX models downloaded on demand (ContentVec, RMVPE) and the test model `woman_1.onnx` follow their origins' licenses, and the bundled demo model is MIT (generated by the project). Using voice models requires a license and consent declared in `rvc.json`. The complete list is in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
