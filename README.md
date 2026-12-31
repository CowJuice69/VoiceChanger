<div align="center">

# 🎙️ VoiceChanger

### Change your voice in calls, games and recordings — free, open source and 100% on your PC

[![License: MIT](https://img.shields.io/badge/license-MIT-38d886?style=for-the-badge)](LICENSE)
[![Version](https://img.shields.io/badge/version-0.8.0--beta.10-38d886?style=for-the-badge)](https://github.com/CowJuice69/VoiceChanger/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/CowJuice69/VoiceChanger/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/CowJuice69/VoiceChanger/actions/workflows/ci.yml)
[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-2f81f7?style=for-the-badge&logo=windows11&logoColor=white)](#)
[![No account, no cloud](https://img.shields.io/badge/no%20account%20%C2%B7%20no%20cloud-100%25%20local-2f81f7?style=for-the-badge)](#)
[![Support me on Ko-fi](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/cowjuice69)

<img src="docs/screenshots/home.png" alt="VoiceChanger home screen" width="540">

*Pick a voice, pick where the sound goes, click **Turn On VoiceChanger**.*

</div>

## ✨ What is it?

**VoiceChanger** turns your microphone into another voice, in real time, on your own computer. Choose how you want to sound, choose where the sound goes, click one button. No sign-up, no subscription, nothing sent to the internet.

- 🎭 **Voice effects** — Robot, Monster, Chipmunk, Cave, Radio, Megaphone, Baby, Woman. A fixed **20 ms** latency while pitch/formants are active (instant with Natural). Run on any PC. Woman and Baby adapt the pitch to your own speaking voice towards a gentle target f0 (200 Hz and 310 Hz) with a formant-aware TD-PSOLA shifter: grains are placed at the pitch ratio and replayed at the formant ratio, so pitch and formants move independently (formants inside the grains, one shared 20 ms latency; a custom preset's Formant slider now moves the spectral envelope close to the requested ratio). They approximate an adult's higher voice, not a real child's or woman's voice. The other effects keep their character with corrected loudness/clipping; Radio, Robot and Megaphone no longer boost the level or cut speech.
- 🤖 **AI voice (RVC)** — a real neural voice model makes you sound like someone else. About **0.6 s** of delay in the default mode, **~0.3 s** in "Minimum latency" mode (now also with context + SOLA; the cushion drops to 30 ms once stable); faster with a graphics card, works on CPU too.
- 🎧 **Goes anywhere** — hear yourself on your headphones, or send the voice to a **virtual microphone** that Discord, OBS and games use as a normal mic.
- 🎛️ **Made for calls and games** — the app lives in the **system tray** (closing the window keeps the voice running), **global hotkeys** switch it on/off and mute it, **Record WAV** saves the processed voice and **Test microphone** checks your mic level. Only one copy runs at a time: launching it again brings the existing window forward instead of opening a second microphone/output engine.

## ⚠️ VB-Cable is required to use it as a microphone

For Discord, OBS or games to see VoiceChanger as a microphone, install **VB-Cable** — a free virtual audio cable from VB-Audio. You don't need to download it: the official package is already inside the app.

In **Step 2**, below **"Use as a microphone in Discord, OBS or games"**, click **Install virtual microphone (VB-Cable)**, finish the installer and restart your PC if `CABLE Output` doesn't show up. Without VB-Cable the app still works for effects and AI in *"Listen on my headphones or speakers"* mode, and shows **"⚠ VB-Cable not installed"**.

## 🚀 Quick start

1. **Download and open** the portable `.exe` — or run the installer `VoiceChanger-Setup-…exe` (per-user, no admin, Start Menu shortcut + uninstaller) — from [**Releases**](https://github.com/CowJuice69/VoiceChanger/releases) (Windows 10/11 x64, ~65 MB). If SmartScreen warns that the app is unsigned, choose **More info → Run anyway**.
2. **Choose your voice** on the **Voice effects** tab, or open **Real voice (AI)** and download the base models once (~740 MB) to use an AI voice.
3. **Choose where the sound goes** and click the green **Turn On VoiceChanger** button.

*Interface in English by default — switch to Brazilian Portuguese with the **EN | PT** toggle in the footer.*

> 💡 While VoiceChanger is on, use **Test microphone** and **Record WAV** on the right of the status line. Closing the window hides the app in the **system tray** (left-click the tray icon to bring it back; right-click for on/off, mute and Quit). Hotkeys: `Ctrl+Alt+1…8` presets, `Ctrl+Alt+V` on/off, `Ctrl+Alt+M` mute.

## 🤖 Using an AI voice

<img src="docs/screenshots/converter.png" alt="Converter tab in VoiceChanger: convert a .pth model or install an .onnx voice" width="420" align="right">

1. In **Real voice (AI)**, click **Download base models (~740 MB)** (one time, SHA-256 verified).
2. Open the **Converter** tab and add a voice:
   - **`.pth` model (RVC WebUI / Applio — RVC v2 with f0, 40 or 48 kHz):** choose the file (or drag & drop it onto the window). `.pt` and `.ckpt` checkpoints (the same PyTorch format saved under another extension) work too. The conversion keeps the weights in fp32 (no quantization/pruning), so it does not reduce quality. The first time, the app downloads the **converter pack** (~212 MB: embedded Python + PyTorch CPU + the RVC exporter, SHA-256 verified), converts the model to ONNX and installs it for you. If a FAISS `.index` file sits next to the model, it is copied into the new voice folder and used for retrieval automatically (see step 4). If you cancel the download or the connection drops, the partial file is kept and the button becomes **Resume converter pack download** — nothing is downloaded twice.
   - **`.onnx` generator:** choose it, pick 40 or 48 kHz and install — no converter pack needed. A `.index` file next to the `.onnx` is copied too.
   You can also put a folder with `rvc.json` + the generator `.onnx` in `%APPDATA%\VoiceChanger\models\rvc\<name>\` yourself and click **Refresh** in the voice selector. Use only your own voice or voices you are allowed to use.
3. Keep **Processing block** at **300 ms (recommended)** — or press **Minimum latency** for the faster 100 ms mode, which now also uses left context + SOLA (the cushion lowers from 80 ms to 30 ms when the GPU keeps up). **Noise suppression (RNNoise)** is on by default: it removes background noise from the microphone before the AI voice (checkbox under the Processing block; 48 kHz only, other capture rates bypass it). **Noise filter** (high-pass 100 Hz + low-pass 7.6 kHz) removes rumble, hum and high hiss from the AI input. While an AI voice is active only the noise gate (and noise suppression) reach the model: presets/effects from the Voice effects tab are bypassed, and only come back if the AI voice falls back to the effects. **Automatic pitch** is on by default: it tracks your median speaking pitch and shifts it towards the voice's target f0 (`target_f0` in `rvc.json`, default **210 Hz**), slowly and without jumps inside a sentence; the **Pitch** slider stays as a manual offset. It waits for two agreeing voiced chunks before applying the first shift (a cough, creaky onset or another person's brief word cannot lock it onto a wrong pitch), ignores brief outliers, re-latches by gliding if a sustained new voice appears, and starts a fresh estimate whenever you toggle it, change the voice or choose another preset; the Hz/shift readout is cleared at the same time. For example a ~110 Hz speaker is lifted by about +11 st instead of driving a female model at a creaky pitch. Turn **Automatic pitch** off to use only the manual slider; if it was turned off because an older settings file already had a manual Pitch value, the app says so clearly and explains how to enable it.
4. If background noise still reaches the AI voice, use the noise controls in **Real voice (AI)**:
   - **NOISE GATE** threshold: raise it 6–10 dB above your room noise. While the engine runs, the line under the slider shows **Input now: -xx dBFS (peak)** (the same reading as the input meter under *Advanced & diagnostics*) and a **GATE CLOSED** pill while the input is below the gate; typical quiet rooms are around -60 dBFS, so try -40 to -35 dB. Pauses then stay truly silent instead of being converted into whisper-like noise.
   - **LEVEL MATCHING (RVC ENVELOPE)**: 0 % is off; **75 %** is recommended when you hear noise between words. It makes the output follow your microphone level (official RVC `rms_mix_rate`), so quiet gaps come out as quiet as they went in (gain capped at +12 dB).
   - **Noise filter**: tick it to cut desk rumble / air-conditioning hum (below 100 Hz) and very high hiss (above 7.6 kHz) before the model.
5. If the voice has a FAISS `.index` file (retrieval), an **Index retrieval (FAISS)** slider appears under the processing options — **75 %** is the RVC default, **0 %** turns retrieval off. It blends each ContentVec frame with its 8 nearest neighbours from the `.index` before the generator; changes apply live from the next block. Below it, **PROTECT (UNVOICED SOUNDS)** (0–50 %, **50 % = off**) is the official RVC `protect` (same as VCClient): values like **5–35 %** (RVC WebUI default 33 %) keep unvoiced frames – s/t/f consonants and breaths – closer to the original ContentVec features, so they stay crisp instead of being pulled toward the training voice. It only applies to voices with an index. Below it, **PROTECT (UNVOICED SOUNDS)** (0–50 %, **50 % = off**) is the official RVC `protect` (same as VCClient): values like **5–35 %** (RVC WebUI default 33 %) keep unvoiced frames – s/t/f consonants and breaths – closer to the original ContentVec features, so they stay crisp instead of being pulled toward the training voice. It only applies to voices with an index.
6. Click **Turn On VoiceChanger**. The first load takes ~5–8 s; the green strip shows **AI voice active** with live statistics. If the AI can't keep up, the app falls back to the effects by itself and tells you why.

See **[docs/MODELS.md](docs/MODELS.md)** for supported formats, `.pth`/`.onnx`/`.index` details, the full `rvc.json` reference and model troubleshooting.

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
  "generator_file": "generator.onnx",
  "target_f0": 230
}
```

`target_f0` is optional (Hz, 60–600; omit it for the 210 Hz default). It is the speaking pitch automatic pitch matches towards; set it per voice to tune the result (it is never guessed from the model name).

> 🔒 **No voice is downloaded or bundled by the app.** Only the generic base models (ContentVec and RMVPE) are downloaded, and only when you ask. The AI voice feature is in beta: it has been checked with objective measurements, not yet by extensive human listening.

## 🛠️ Troubleshooting

- **No sound after installing VB-Cable** — the installer often switches the Windows default output to `CABLE Input`. Set your speakers/headphones back as the **default output** and your real mic as the **default input** (Sound Settings, or `Win+R` → `mmsys.cpl`), then restart your PC. The app's *"Listen on my headphones"* mode also picks a real speaker automatically.
- **Discord/OBS doesn't list `CABLE Output`** — restart your PC to finish the VB-Cable installation; the header should show **✓ VB-Cable installed**.
- **AI voice sounds rough or choppy** — keep the **300 ms** block (try 400–500 ms); the 100 ms block now has context + SOLA too but a much smaller window than 300 ms. Usually the AI voice needs a bit more delay than the effects.
- **AI voice sounds hoarse or creaky** — leave **Automatic pitch** on (it matches a low voice to the model's target f0) and do not run a strong Voice-effects preset like Monster at the same time: while an AI voice is active only the gate runs before it. If the voice still sounds breathy, try another model; generated latent noise, missing `.index` files and the model itself also affect timbre.
- **Background noise or hiss in the AI voice** — keep **Noise suppression (RNNoise)** ticked, then, under the AI controls: raise the **NOISE GATE** threshold 6–10 dB above your room noise, set **LEVEL MATCHING** to **75 %** (quiet input between words stays quiet, like RVC's `rms_mix_rate`), and tick **Noise filter** if you have desk rumble or high hiss. Also use **headphones** (speakers loop the AI voice back into the mic), prefer the **300 ms** block over *Minimum latency*, and switch to another voice to check whether the model itself is breathy.
- **The window vanished when I clicked X** — closing hides VoiceChanger in the notification area (system tray) so the voice keeps running; left-click the tray icon or right-click → **Show window**. Right-click → **Quit** really exits (or untick **Close window to the system tray** in *Advanced & diagnostics*).
- **Microphone sounds silent or too quiet** — click **Test microphone** next to the On/Off status line: it listens for 2 seconds without playing anything back and reports the input peak and RMS in dBFS; almost no signal points to a muted mic or the wrong Windows input.
- **Converter pack download paused** — if you canceled it or the connection dropped, choose the `.pth` model again and click **Resume converter pack download**; the download continues from where it stopped.
- **"Buffer underrun or overrun"** — a harmless device hiccup (common when a USB mic starts); the app keeps running and counts it under *Advanced & diagnostics*.
- **Windows SmartScreen warning** — the app is not code-signed yet; choose *More info → Run anyway* or build it yourself.

## ❓ FAQ

- **Does it need internet?** Only to download the base AI models (~740 MB) and, if you convert `.pth` voices, the converter pack (~212 MB). Effects and installed voices run offline.
- **How do I update?** The app checks GitHub at startup; when a newer release exists an **Update available** banner appears — click **Download and install**, then **Restart now to update** (the new exe is downloaded, SHA-256 verified and the app relaunches itself). You can also use *Advanced & diagnostics → Check for updates* or download the exe from Releases.
- **Do I need a powerful GPU?** No. Effects run on any PC; AI uses DirectML automatically and falls back to the CPU.
- **Why is the AI voice delayed?** It needs ~300 ms of audio context to stay stable, plus inference and device buffers. For competitive games, use the voice effects (almost no delay).
- **Where are my settings, voices and recordings?** In `%APPDATA%\VoiceChanger\` (`settings.json`, `presets.json`, `models\`, `recordings\`). Nothing is sent to any server.
- **Does it keep working when the window is hidden?** Yes — audio runs on its own threads; closing the window hides the app in the tray, and the `Ctrl+Alt+1…8` / `Ctrl+Alt+V` / `Ctrl+Alt+M` hotkeys work from any app, including fullscreen games.
- **Which voices can I use?** Only your own voice or voices with permission — `rvc.json` must declare `license` and `consent`.
- **Why does the AI voice add noise between words?** RVC is a generator: it can turn low-level room or microphone noise into breathy sounds, and it outputs its own noise even for quiet input. Turn on the **Noise filter**, raise the **NOISE GATE** threshold above your room noise and try **LEVEL MATCHING** at 75 % (it follows your microphone level like the official RVC `rms_mix_rate`). A model trained on noisy audio can still sound breathy — try another voice to compare.
- **Does converting `.pth` to ONNX lose quality?** No - the Converter loads the checkpoint in float32, keeps every generator weight, folds weight normalization exactly (same tensors PyTorch uses at runtime) and exports an fp32 ONNX graph with no quantization or pruning. Only the training-only encoder (`enc_q`) is dropped, which inference never uses. Audited on a synthetic RVC v2 model: ONNX Runtime vs a float64 reference had the same fp32 rounding error as PyTorch itself.
- **Are `.index` files supported?** Yes — if a FAISS `.index` file (RVC retrieval index) is in the voice folder (or next to the model when you install it), VoiceChanger reads it in pure Rust and blends the retrieved target-voice features before the generator. The **Index retrieval (FAISS)** slider controls the blend (default 75 %) and **PROTECT (UNVOICED SOUNDS)** (default 50 % = off; try 33 %) protects consonants and breaths on unvoiced frames. A voice without an `.index` still works normally.
- **Why does Windows warn about the app?** It is not code-signed. The source is open (MIT) and you can inspect or build it.

## 👩‍💻 For developers

Built with **Rust** (egui/eframe UI, cpal audio, ONNX Runtime + DirectML for AI). Requires stable Rust and the MSVC toolchain on Windows.

```powershell
cargo run -p vc-app --release          # run the app
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app   # 210 tests (3 ignored network tests; 5 vc-dsp regression tests currently fail on known DSP defects - see docs/TECHNICAL.md)
cargo about generate --offline about.hbs -o THIRD_PARTY_LICENSES.md   # refresh crate license texts
```

- **Architecture, pipeline details, benchmarks and limitations:** [`docs/TECHNICAL.md`](docs/TECHNICAL.md)
- **Third-party notices:** [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) (components, font licenses, license texts) and [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) (generated per-crate texts and copyright notices)
- **Crates:** `vc-dsp` (effects DSP) · `vc-presets` · `vc-audio` (cpal engine, WAV recording, mic test) · `vc-cable` (VB-Cable integration) · `vc-ort` (ONNX Runtime/DirectML) · `vc-neural` (streaming worker, fallback) · `vc-rvc` (RVC pipeline, FAISS retrieval, resampler, streaming) · `vc-app` (UI, tray icon, i18n)
- **Installer:** `installer/` (Inno Setup 6; built and silently tested by the release workflow) · **winget manifests:** `packaging/winget/`

## 🤝 Community & contributing

- **Voice model guide:** [docs/MODELS.md](docs/MODELS.md) — add/convert voices, `.index` retrieval, `rvc.json` reference and troubleshooting.
- **Contributing:** [CONTRIBUTING.md](CONTRIBUTING.md) — development setup, tests, conventions and the release process.
- **Bug reports & ideas:** use the [issue templates](https://github.com/CowJuice69/VoiceChanger/issues/new/choose); in the app, *Advanced & diagnostics → Copy diagnostics* copies version, engine, latency and error details for your report.
- **Security:** report vulnerabilities privately — see [SECURITY.md](SECURITY.md).
- **Code of Conduct:** [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## ❤️ Support

VoiceChanger is free, open source and has no paid tier. If it's useful to you, you can buy me a coffee on Ko-fi: **[ko-fi.com/cowjuice69](https://ko-fi.com/cowjuice69)**.

## 🙏 Credits

Created and maintained by [CowJuice69](https://github.com/CowJuice69). Bug fixes, code review and translation with help from [Claude](https://claude.com) (Anthropic) and [DeepSeek](https://www.deepseek.com).

## 📄 License

Project code: **MIT** — see [`LICENSE`](LICENSE) (© 2026 CowJuice69). Third-party components keep their own licenses: VB-Cable is VB-Audio donationware (bundled AS IS, see [`vendor/vb-cable/README.md`](vendor/vb-cable/README.md)), DirectML follows Microsoft's DirectML terms, and the full list is in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
