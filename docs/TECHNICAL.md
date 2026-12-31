# VoiceChanger — Technical documentation

Architecture, streaming internals, measurements, limitations and roadmap. For the user guide, screenshots and quick start, see the [README](../README.md).


> **Status: Phase 11 — pre-release v0.8.0-beta.10 — Voice-quality pass (PyTorch-equivalent RVC latent noise scale 0.66666, only the gate + RNNoise reach an active AI voice, automatic pitch matching per voice with `target_f0` default 210 Hz, TD-PSOLA pitch shifter with a light YIN f0 tracker, target-f0 Woman/Baby presets with schema-2 migration, single-instance guard) — Converter quality audit (fp32 conversion, no loss) and `.pt`/`.ckpt` checkpoint extensions; VCClient v3 noise controls (noise filter, gate + live readout, level matching) and RVC index protect in the AI tab** — complete DSP, persistent presets, global hotkeys, virtual microphone via VB-Cable, ONNX neural engine streaming with **ONNX Runtime + DirectML** and **real neural voice via RVC** (ContentVec + RMVPE + RVC v2 generator) with **300 ms left context, SOLA alignment and overlap-add**, **default 300 ms block** (quality mode, ~0.6 s) and a **"Minimum latency"** button (100 ms + neutral DSP, now also with 300 ms left context + SOLA and an adaptive 80→30 ms cushion, estimated ~0.26–0.34 s), with automatic fallback to DSP. Redesigned card-based interface (dark theme, tab badges, voice selector, output cards and gradient primary button).

## How it works inside

### Processing chain (mono, real time)

```
effects-only: microphone → gate → formant warper → pitch shifter → 3-band EQ → drive/robot → reverb → gain → output

AI voice:     microphone → gate → RNNoise → RVC/neural stage → output
              (effects bypassed; if the AI stage falls back, the block is
               gated/denoised and then goes through the effects chain)

fallback:     microphone → gate → [neural leaves block untouched] → formant → pitch → EQ → drive/robot → reverb → gain → output
```

- **Routing with an AI voice** (`vc-audio/src/lib.rs`, `DspChain::process_gate` / `process_after_gate`): while a neural/RVC stage is converting, only the RMS noise gate (`gate_threshold_db`, attack, release) and the optional RNNoise suppression run before the model. Pitch, formants, EQ, drive, robot, reverb and gain are bypassed (their state is cleared once on entry) so a Voice-effects preset such as Monster can never distort or reverberate the audio the AI model sees. If the AI stage is not ready, fails or falls back (`NeuralStats::is_fallback`), `process_after_gate` finishes the same DSP chain on the untouched gated block, so the fallback keeps the full effects voice instead of leaking a raw microphone signal. The UI states this in both the Voice effects tab and the Real voice (AI) tab (EN/PT).
- **Gate** (`NoiseGate`): envelope follower with configurable threshold, attack and release.
- **Independent formants** (`FormantWarper`): 1024-point STFT, cepstral spectral envelope, frequency-axis warp re-applied onto the original phase — changes formants without changing pitch (`pitch +4, formant +2` = +4 st pitch, +2 st formants). Latency while active = 1023 samples (~21.3 ms at 48 kHz). Exact bypass when `formant_semitones == 0`.
- **Pitch** (`PitchShifter` in `vc-dsp/src/pitch.rs`): pitch-tracked **TD-PSOLA** with a light streaming **YIN f0 tracker** (40 ms window on a ~12 kHz decimated ring, refreshed every 10 ms, cumulative-mean-normalized difference function, first dip below 0.25, continuity window + pending re-latch to reject octave errors). Pitch marks are the maxima of a 2.5 ms boxcar-smoothed causal copy of the input in the one period before the target time (one dominant positive peak per period); Hann grains (half-width `clamp(1.25·T_input/ratio, 0.30·T_input, T_input)`) are copied verbatim around those marks and overlap-added every `T_s = T_input / ratio`, normalized by the window sum. Formants are therefore **not** moved by the pitch shifter (the formant warper applies `formant_semitones` as the final formant position; no compensation of pitch is needed anymore). Unvoiced/silent frames bypass the grain mixer and pass the delayed dry signal, with a 6 ms smoothed crossfade; ratio 1 is an exact zero-latency passthrough. Supported ratio **0.58–4.0** (≈ −9.4 to +24 st); ratios near 0.5 are skipped because exact one-octave down via OLA is degenerate (grains repeat whole input periods and reconstruct the input). Fixed algorithmic latency while active: **15 ms** (+ up to half a pitch period of mark-phase alignment, ~2–6 ms) versus the old 10 ms average delay line; total effects latency pitch-only ~15 ms (was 10 ms) and pitch + formants ~36.3 ms (was 31.3 ms) at 48 kHz. No allocations in the audio callback.
- **Target pitch for effects presets** (`DspParams::target_f0`, `TargetPitch`): when a preset sets a target speaking f0 (Woman 205 Hz, Baby 400 Hz), the chain tracks the speaker's median voiced f0 from the same `F0Tracker` (slow 2 s adaptation, 1.5 st/s glide) and computes `auto_shift = 12·log2(target / speaker_f0)` clamped to −12..+24 st. The first estimate needs 3 agreeing updates over ≥ 0.12 s (unshifted meanwhile); brief outliers are ignored; consistent medians outside ±0.55 octave for ≥ 1.0 s re-latch and glide. Changing the target (another preset) or leaving target mode (`target_f0 = None`) resets the estimate and applied shift completely, so returning to a target preset starts fresh. The manual Pitch slider is an offset added on top; effective shift is clamped to −12..+24 st. No target → fixed semitones as before. A target slider (60–500 Hz, checkbox) is available in *Voice effects → Advanced effect settings → Voice*.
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
48 kHz → 16 kHz (Kaiser-sinc)
  ├─ ContentVec ONNX   source [1,1,n] → embed [1,F,768]   (50 fps)
  │       ├─ optional FAISS .index retrieval: 8 nearest neighbours (1/d² weighted),
  │       │  blend index_rate (default 0.75): rate × retrieved + (1 − rate) × frame
  │       └─ each frame duplicated ×2 (nearest ×2) → phone [1,2F,768] (100 fps)
  └─ RMVPE ONNX        log-mel 128 HTK bands [1,128,T] → salience [1,T,360] → f0
           └─ last 2F frames, transposed by f0_up_key:
              pitch = coarse bins 1..255 (f0_to_coarse), pitchf = Hz
generator ONNX: phone, phone_lengths, pitch, pitchf, ds, rnd → audio [1,1,2F*hop]
  └─ resampled from the model rate (e.g. 40 kHz) to 48 kHz (Kaiser-sinc), trimmed/padded to the input length
```

- **Shared base models** (`%APPDATA%\VoiceChanger\models\_base\`): `contentvec_768.onnx` (ContentVec 768, ~378 MB) and `rmvpe.onnx` (RMVPE, ~362 MB), downloaded **on demand** by the app with **size and SHA-256 pinned in the code** (source: `ohnoitsaninja/rvc-base-onnx` and `ozada/onnx_rvc`, both MIT-licensed on Hugging Face; credit to the original RVC/ContentVec/RMVPE authors).
- **RVC voices** (`%APPDATA%\VoiceChanger\models\rvc\<id>\`): folder with `rvc.json` + generator ONNX. `license` and `consent` are **mandatory** (validated); models without them are rejected. **No voice is ever downloaded automatically** by the app — only the generic base models.
- **FAISS retrieval index (optional)** (`vc-rvc/src/faiss.rs`): voice folders may include an RVC `.index` file (FAISS `IndexIVFFlat` L2 — modern `IwFl` and legacy `IvFl`/`IvFL` layouts — or `IndexFlatL2` `IxF2`). It is auto-detected (`*.index`, `added_*` preferred when several exist) or declared with `"index_file": "voice.index"` in `rvc.json`. The file is parsed in pure Rust (no FAISS/C++ dependency); vectors are stored by FAISS id (matching `index.reconstruct_n(0, ntotal)`). For every ContentVec frame the index returns its 8 nearest neighbours (IVF: `nprobe` nearest centroids, then exact squared-L2 inside the probed inverted lists; flat: brute force), which are averaged with weights `1 / distance²` (distance clamped at 1e-12 to avoid inf on exact matches) and blended before the ×2 interpolation: `index_rate × retrieved + (1 − index_rate) × frame` — the same order and formula as the official RVC `pipeline.py` (`k=8`, default `index_rate = 0.75`). The **Index retrieval (FAISS)** slider (0–100 %) appears in *Real voice (AI)* when the selected voice has an index; it is persisted as `rvc_index_rate` and applied live from the next block via `IndexRateHandle` (same pattern as the live transpose handle). **Unvoiced protection (`protect`, adopted from VCClient v3, official RVC `protect`)**: `rvc_protect` in `0..=0.5` (`0.5` = off, the default and VCClient's default) protects unvoiced frames from retrieval when an index is loaded. Before the index blend the pipeline keeps a copy of the original ContentVec features (only when `protect < 0.5`, an index is loaded and `index_rate > 0`); while duplicating frames ×2 to 100 fps, each 10 ms frame whose raw RMVPE f0 is 0 Hz (unvoiced: s/t/f consonants, breaths - decided before transposition/interpolation, matching the offline RVC `pipeline.py` and VCClient's `IndexMixer`) is built as `protect × (index_rate × retrieved + (1 − index_rate) × original) + (1 − protect) × original` (`protect_weight` in `faiss.rs`); voiced frames use the full index mix. `0` keeps unvoiced frames fully original; `0.33` is the RVC WebUI default; `0.5` leaves the output byte-identical to before (no copy is made). Persisted as `rvc_protect`, live via `ProtectHandle` (`RvcStreamControl.protect`), reported in diagnostics; `convert_wav --protect` and `probe --rvc ... [protect]` expose it for offline checks. Unit tests cover the weight table, NaN/clamp handling and the blend arithmetic; the path was also exercised end-to-end with the Egirl model and a synthetic 768-dim IVF index on the CPU backend (11.2 s TTS in ~3.1 s, all outputs finite; protect 0.50 / 0.33 / 0.00 gave RMS 0.0937 / 0.1046 / 0.1065 with synthetic vectors), but the Egirl voice on disk has no `.index`, so the timbre effect with a real trained index was not listened to. The Converter copies a `.index` sitting next to the installed `.pth`/`.onnx` into the new voice folder and records it in `rvc.json`. A corrupt/unsupported auto-detected index is ignored (voice works without retrieval); an explicit `index_file` failure is an error. Performance: a 33.6 MB synthetic IVF-Flat index (2182 lists, 8728 vectors) loads in ~30 ms and blending 32 frames (one 640 ms streaming window) takes ~6.9 ms (~0.22 ms/frame, about 2.3 % of a 300 ms chunk) on the development machine.
- **Resampler** (`vc-rvc/src/dsp.rs`): per-phase Kaiser-windowed sinc (β = 10, half-width 48 input samples — widened to `ceil(48 × from / to)` when downsampling — cutoff at 0.94 × the lower-rate Nyquist), rational phase table (up to 4096 phases, kernel computed on the fly for exotic rate pairs), coefficients normalized per phase (unity DC gain), edges clamped, f64 accumulation. Objective evaluation replaced the old 31-tap Hamming low-pass + linear interpolator: **48 kHz → 16 kHz** passband at 6.8 kHz went from **−4.0 dB** to **−0.05 dB** and a 9 kHz tone (alias) from **−25.6 dB** to **−111 dB**; **40 kHz → 48 kHz** passband at 10 kHz went from **−1.8 dB** to **0.0 dB** and the interpolation image spur from **−20.5 dB** to **−138 dB**. Unit tests assert passband, alias/image rejection (< −60 dB), DC gain, output length and Bessel I₀ values. Measured throughput on the development machine: ~2.8 ms per 640 ms window for 48→16 kHz and ~2.4 ms per 640 ms window for 40→48 kHz (~230–260× real time).
- **`rnd` latent noise (corrected 2026-12-31)**: the vendored ONNX exporter model (`infer/lib/infer_pack/models_onnx.py`, `z_p = (m_p + exp(logs_p) * rnd) * x_mask`) has **no** posterior noise scale, while the PyTorch RVC model uses `randn * 0.66666`. Earlier this section wrongly reported "no behaviour change needed" from the official ONNX inference script. Both installed graphs (`woman1/generator.onnx`, `egirl/egirl.onnx`) were inspected with ONNX: `rnd` feeds only `Mul(Exp_logs_p, rnd)` → `Add(m_p, …)` → `Mul(x_mask)` → flow, with **no constant 0.66666 factor** in either graph, so the scale is not applied twice. `RvcPipeline` now fills `[1, 192, 2F]` with the same Box–Muller samples and multiplies them by `RND_STD_SCALE = 0.66666` (`fill_rnd_noise`); unit test verifies mean≈0, std≈0.66666 and exact equivalence to `raw * 0.66666`.
- **Noise control for the AI voice (inspired by w-okada/VCClient v3)**: three optional stages, all applied only to the RVC path unless noted and all live from the next block through `RvcStreamControl` handles (`spawn_rvc_stream` returns a `RvcStreamControl { transpose, index_rate, protect, rms_mix, noise_filter }`); index protection (`rvc_protect`) is described in the FAISS bullet above:
  - **Noise filter** (`rvc_noise_filter`, off by default): 4th-order Butterworth high-pass at 100 Hz + low-pass at 7.6 kHz on the 16 kHz input before ContentVec/RMVPE (`vc_dsp::apply_noise_filter` in `vc-rvc/src/dsp.rs`), the same defaults as VCClient's noise filter. 1 kHz stays within 1 dB while 40 Hz rumble and 15 kHz hiss are attenuated by more than 20 dB (tested).
  - **Level matching** (`rvc_level_match`, 0–100 % strength in the UI, off by default; 75 % recommended): official RVC `rms_mix_rate` / VCClient level matching. The converted buffer is scaled over 10 ms pieces with a 40 ms one-pole envelope (keep = exp(-10/40 ms)): gain = (input RMS / output RMS)^(1 − mix_rate), capped at +12 dB (+4×) and ramped linearly inside each piece; state is reset after a skipped silent window. `mix_rate = 0` makes quiet input between words come out as quiet as it went in; `mix_rate = 1` disables it. The UI slider stores the inverse strength (`rms_mix_rate = 1 − strength`). On the Egirl model with a 12.9 s TTS clip, 75 % strength changed the output RMS from 0.1129 to 0.0942 (input RMS 0.0928) and raised speech-envelope correlation from 0.87 to 0.91.
  - **Noise gate** (`params.gate_threshold_db`, shared with the DSP chain): the existing RMS gate with ~-3 dB hysteresis is now also exposed as a **NOISE GATE** slider in the AI tab (same value as *Effects → Advanced effect settings → Gate*); raising it 6–10 dB above the measured room noise keeps pauses below the gate and lets `is_silent_window` skip the RVC inference (true silence).
- **Streaming with context, SOLA and a 300 ms default block**: block size configurable in the app (100/150/200/250/300/400/500/750/1000 ms) on the `vc-neural` worker. Each block is converted with **left context** (up to 300 ms of previous audio, discarded from the output — no latency cost), **20–40 ms lookahead** (`block/8` clamped to 20–40 ms) and a **SOLA** search of up to 10 ms for the best phase alignment before the crossfade. The crossfade uses weights that depend on the correlation measured between the two blocks in the overlap region (equal-gain when aligned, equal-power when not), avoiding both the amplitude "step" and out-of-phase cancellation. **Every block size uses context + SOLA** (there is no context-less turbo mode anymore): the 100 ms "Minimum latency" block has a 420 ms window (100 C + 20 L + 300 H) chosen from the DirectML bench (p95 74.4 ms before / 65.2 ms after, below the ~75 % of the 100 ms budget target; 200 ms context was faster but was not needed). Windows are always multiples of 20 ms (the RVC frame period: 100 fps = 2 × ContentVec's 50 fps), so the frame plan covers the exact window and the converted buffer never gets zero padding at the end that would land in the crossfade tail. The first real block is warmed up when the engine loads (~3 s).
- **Adaptive safety cushion** (`CushionController` in `crates/vc-neural/src/cushion.rs`, unit-tested pure type): the stream starts with the previous **80 ms** of silence before the first real frame; the worker then feeds every converted frame's measured inference time to the controller. Over a sliding window of 16 real conversions (silent bypass frames are ignored) it computes `p95`, `jitter = p95 − p50` and `stress = p95 + jitter`; when `stress + 10 ms safety ≤ block` and the hold time elapsed it lowers the cushion in **5 ms steps every 500 ms** down to the **30 ms floor** or the **learned floor** after underruns. Policies:
  - **Underrun**: at cushion X the target jumps to `max(80 ms, X + 20 ms)` (capped at 160 ms); the learned floor becomes `max(50 ms, X + 15 ms)` and is kept for **5 minutes of stream time** — each new underrun raises it from the cushion in force at that moment and restarts the 5 minutes; after it expires the floor relaxes by one 5 ms step per minute down to 30 ms. Underrun holds start at **15 s**, doubling per new episode up to **120 s** (consecutive raises in the same episode restart the wait without doubling). Raises caused only by the inference p95 keep the shorter **4 s** hold (doubling up to 30 s). This prevents the old behaviour where a 40 ms gap at 30 ms only raised the target to 50 ms and was back at 30 ms 6 s later.
  - **Contiguous silence when raising**: the callback has a small state machine (`FadeOut → Silent → FadeIn`): it fades the audio out once over 5 ms, emits one contiguous stretch of silence across as many callbacks as needed (popping nothing, so the ring keeps the difference), then fades the audio in once over 5 ms. No alternating sound/silence pieces (no buzz) even with 5 ms callbacks and a 20 ms raise.
  - **Lowering only during quiet audio**: before skipping samples, the callback peeks at the ring (`as_slices`, no allocation) and checks that the samples to drop plus the join are quiet (RMS below **-45 dBFS**); otherwise it waits and retries at the next callback, and after **10 s of waiting** does the skip anyway with the 5 ms raised-cosine crossfade. All scratch (`fade_buf`, states) is preallocated; the callback has no allocation, locks, logging or I/O.
  - Underrun missing samples are added to the applied cushion so the reported latency stays truthful. `NeuralStats::latency_ms()` / `cushion_ms()` publish the live values; the UI meters and probe read them instead of the initial 80 ms snapshot.
  - **Silence pacing**: skipping inference on silent windows made their conversion ~0 ms while speech frames take ~60–75 ms, and that delivery-phase step shifted the output-ring fill by the difference (draining a lowered cushion at every pause → underrun on resume). Silent windows still bypass ContentVec/RMVPE/generator (true zeros, no GPU work), but the worker paces them to a slow EMA (0.85/0.15) of recent real inference time; the first silent window, when no timing is known yet, is converted once and discarded to learn the model cost. This keeps the ring fill stable across pauses, so the cushion can actually go down to 30 ms.
  - **Coordination with `trim.rs`**: `TrimmedReader` only owns the 500 ms ring between the input callback and the device output callback (clock drift/stall backlog in `vc-audio`); the adaptive cushion lives in the `vc-neural` worker→callback output ring. They act on different buffers and do not compete: the cushion sets the streaming headroom, the trim removes device-clock drift in the 500 ms ring.

  | Block | Lookahead | Context | RVC window | SOLA |
  |------:|----------:|--------:|-----------:|:----:|
  | 100 ms (low latency) | 20 ms | 300 ms | 420 ms | 10 ms |
  | 150 ms | 20 ms | 290 ms | 460 ms | 10 ms |
  | 200 ms | 30 ms | 290 ms | 520 ms | 10 ms |
  | 250 ms | 30 ms | 300 ms | 580 ms | 10 ms |
  | **300 ms (default)** | 40 ms | 300 ms | 640 ms | 10 ms |
  | 400 ms | 40 ms | 300 ms | 740 ms | 10 ms |
  | 500 ms | 40 ms | 300 ms | 840 ms | 10 ms |
  | 750 ms | 40 ms | 290 ms | 1080 ms | 10 ms |
  | 1000 ms | 40 ms | 300 ms | 1340 ms | 10 ms |

- **Measured latency**: earlier **device probe** (`probe --rvc`, DirectML, Natural preset / neutral DSP, HDMI output ~32 ms + input ~10 ms, 3 s, fixed 80 ms cushion, 0 fallbacks/underruns): **300 ms block ≈ 0.56–0.57 s** (300 ms block + 80 ms cushion + 40 ms lookahead + ~90–97 ms inference + ~3.7 ms callbacks + ~42 ms device buffers; + up to 10 ms SOLA → ~0.6 s in practice); **old 100 ms turbo block ≈ 0.29 s** (100 + 80 + 20 + ~48 ms inference + ~8.6 ms callbacks + ~32 ms output). **After the low-latency pass (device-free measurements; the probe was not rerun):** 100 ms block with the adaptive cushion at its 30 ms floor: **estimate ~0.26 s** (100 block + 20 lookahead + 30 cushion + ~59 ms bench inference + 47 ms callbacks/devices from the old probe), or **~0.31 s** with the initial 80 ms cushion; the app's idle estimate (conservative 95 ms inference) shows **~0.34 s** for 100 ms and **~0.56 s** for 300 ms; while running, the UI meters show the live cushion-adjusted value. In the revised device-less simulations the controller raised the cushion to 80–130 ms after injected +60/+80 ms spikes (estimate up to ~0.25 s during recovery) and kept a learned floor (65 ms in the 180 s game scenario) instead of falling back to 30 ms. With active pitch/formant DSP, add the DSP cost (~15–36 ms: 15 ms TD-PSOLA, +21.3 ms formant STFT). The DSP-only path remains at ~0–36 ms. Details in the [measurements](#real-rvc--real-time-streaming-context--sola-adaptive-cushion).
- **Transpose**: verified offline — with `transpose +12`, the median output/input f0 ratio was **1.96** (≈ one octave); with `transpose 0`, **0.99**.
- **Automatic pitch matching (`vc-rvc/src/pitch.rs`, `AutoPitch`)**: `rvc.json` accepts an optional `target_f0` (Hz, 60–600; absent = **210 Hz**; never inferred from the model name; default sits in `RvcManifest::effective_target_f0`). Each converted window's raw RMVPE f0 frames (`RvcPipeline::last_f0`, 100 fps, before transposition) update a slow log-domain speaker estimate: median of voiced frames (≥ 8 frames in 60–600 Hz). **Agreement first:** the first estimate is locked only after 2 consecutive chunk medians agree within 0.16 octave (≥ 0.25 s of voiced speech); until then no automatic shift is applied (provisional: manual offset only), so a single octave error, cough or another person's word cannot lock the stream onto a wrong pitch. After the lock, medians within ±0.55 octave adapt with tau = 4 s, bounded to ±0.5 octave per second (≈0.6 st per chunk); brief outliers outside the window are ignored, while consistent outside medians for ≥ 1.0 s of voiced speech (a new speaker or register change) re-latch the estimate and the applied shift **glides** there at ≤ 1.5 st/s instead of jumping. Desired shift = `12·log2(target / speaker_f0)` clamped to −12..+24 st. Turning Automatic pitch off/on (or a voice change / new worker) resets the estimate, the applied shift and the UI readout (`AutoPitchStatus::clear`), so old Hz/shift values never linger and a new agreement is required. Live via `RvcStreamControl.auto_pitch` (`set_rvc_auto_pitch`) and `AutoPitchStatus` (detected Hz / applied semitones); persisted as `rvc_auto_pitch` (`None` = on when `rvc_transpose` is still 0, off when the user had already moved the slider; the UI then shows clearly that automatic pitch is off and how to enable it). On the 110 Hz lowered test input, both woman1 and egirl moved from a median ~112–129 Hz to **~207 Hz** with HNR ~15 dB (vs 8.4–10.8 dB before); on the 174 Hz input they moved to ~204–205 Hz (HNR 14.3–14.4 dB vs 12.3–10.2 dB).
- **CLI examples** (`crates/vc-rvc/examples/`):
  - `convert_wav` — converts a WAV offline, prints timings/RMS, noise-control settings and the loaded FAISS index, accepts `--index-rate <0..1>`, `--protect <0..0.5>`, `--rms-mix <0..1>` and `--noise-filter`;
  - `bench_chunks` — measures ms per converted window (default 0.5 s; accepts window ms, iterations=50 and an optional speech WAV) on CPU or DirectML and prints avg/p50/p95/max plus stage averages;
  - `compare_stream` — converts the same WAV as a whole, in blocks the old way, with context only, and with the new mode (context + SOLA), saves the 4 WAVs and measures spectral distance from the whole-file output in the body and at the seams;
  - `sim_stream` — simulated real-time run without audio devices (10 ms device ticks at real pace, real DirectML pipeline, adaptive cushion, optional injected conversion delays `at_s:delay_ms:frames` or the `game` scenario = one +60 ms block every 12 s), prints cushion/latency/underrun events/missing ms over time;
  - `probe_backend` (`vc-neural`) — compares tract / ORT CPU / DirectML on the demo model.
- **Audio probe** (`vc-audio --example probe`): `--neural` (demo model) or `--rvc <pack_dir> <shared_dir> [transpose_st] [chunk_ms] [index_rate] [rms_mix_rate] [noise_filter] [protect]`.

### Desktop app (egui/eframe) and other features

- **Friendly home screen (2-step flow, redesigned 2026-12)** — 880×1000 window, dark theme (Windows Segoe UI / Segoe UI Semibold), rounded cards, everything painted with `egui::Painter` in `vc-app/src/ui_kit.rs` (no external images):
  - **Header**: audio-bar logo, name + tagline, pills **"● Off/On"** and **"✓ VB-Cable installed"** (or **"⚠ VB-Cable not installed"** in amber).
  - **Step 1 "Choose how your voice will sound"**: segmented tabs with badges (`Voice effects · fast` | `Real voice (AI) · ~0.6 s`, active tab with a green underline). In Effects: preset chips, advanced settings and "My presets" collapsed. Built-in chips: Natural, High, Deep, Chipmunk, Monster, Radio, Robot, Cave, Megaphone, Baby (target f0 300 Hz, formants +5.5 st, gain -2.6 dB) and Woman (target f0 200 Hz, formants +2.5 st, gentle low cut +0.5 dB presence/high, gain -1.5 dB); the first eight map to the Ctrl+Alt+1..8 hotkey slots. Baby/Woman use `target_f0` so the shift adapts to the speaker instead of fixed semitones; they approximate an adult's higher voice, never a real baby's or woman's voice. In Real voice (AI): voice selector card (initial avatar, name + `AI` tag, metadata `RVC v2 · 40 kHz · license … · consent declared`; click opens the voice list + "Open folder"/"Refresh" inline), always visible only **Pitch** (offset slider on the shared aligned row grid, scale below the rail), **Automatic pitch** checkbox with target/detected Hz readout (target from `rvc.json`, default 210 Hz), **Noise suppression** (checkbox + short explanation on the same grid), a hint that only the gate and noise suppression run before the AI voice (effects stay in Voice effects / return on fallback), engine status/warnings/errors, and one collapsed-by-default **"Advanced voice settings"** section whose header shows the current block size (`300 ms (recommended)`); it holds the **Processing block** field opening the blocks inline, the context + SOLA tip (every block, 100 ms included, sees up to 300 ms of previous audio) next to the **"⚡ Minimum latency"** button, **Noise filter**, **Silence background when not speaking**, **Follow my volume**, **Similarity to the target voice**, **Protect consonants and breaths** (aligned label/slider/right-aligned value columns, technical tooltips), the FAISS index line and "Model technical details". The block chip for 100 ms reads "100 ms (low latency)" / "100 ms (baixa latência)" and its notice says the 100 ms mode uses context + SOLA. Whether the section is open is UI state only (not persisted).
  - **Step 2 "Choose where the sound goes"**: two radio cards with icons (headphones/microphone) — **"Listen on my headphones or speakers"** (shows the real target: explicit choice, Windows default, or the first real speaker when the default is `CABLE Input`; never the virtual cable) and **"Use as a microphone in Discord, OBS or games"** (shows "✓ VB-Cable installed" or, when missing, the disabled card with "⚠ Requires VB-Cable (free)" and the amber panel "To use it as a microphone, install VB-Cable (free) — it is required" with the guided install button). Selecting the virtual microphone shows the green "Virtual microphone ready" strip with `CABLE Output` instructions.
  - **Primary button** in a fixed bottom panel outside the scroll area (visible on every tab; the content above scrolls, including the footer): a green gradient (or red "Turn Off VoiceChanger" while running) with a power icon, and a status line below: "All set · DirectML (GPU) · estimated latency ~0.56 s · AI takes ~5 s to load" (the estimate follows the chosen block; in Effects it shows the DSP latency) or, while running, "Capturing … playing on …". On the right of the same row (wrapping below on narrow windows) sit **Test microphone** and **● Record WAV** (enabled while the engine is running; during a recording it becomes **■ Stop (0.0 s)** with a timer).
  - **Noise suppression**: the checkbox in the Real voice (AI) main part toggles RNNoise (`vc_dsp::NoiseSuppressor`, 48 kHz; pass-through at other capture rates) before the neural stage; enabled by default and persisted as `noise_suppression` in `settings.json`. The DSP gate uses an RMS detector (~10 ms, ×√2 peak-equivalent) with ~-3 dB hysteresis (closes below 70 % of the threshold), and the processed voice (effects or AI) passes through a soft limiter (`vc_dsp::soft_limit`: transparent below -1 dBFS, tanh ceiling at -0.0009 dBFS).
- **AI noise controls (Real voice (AI))**: inside the collapsed **Advanced voice settings** section the tab shows **Noise filter** (100 Hz high-pass + 7.6 kHz low-pass before the AI voice), **Silence background when not speaking** (noise gate, -80..0 dB, synced with the shared gate), **Follow my volume** (level matching, 0–100 %, default off; 75 % recommended; live from the next block, `rvc_level_match` in `settings.json`), **Similarity to the target voice** (index retrieval) and **Protect consonants and breaths** (unvoiced sounds, 0–50 %, default 50 % = off, live through `AudioEngine::set_rvc_protect`); each slider row uses the shared three-column helper in `ui_kit.rs` (label, slider, right-aligned value pill) and keeps its technical tooltip. Together with RNNoise and the gate they keep room noise between words from being converted into whisper-like noise. Two VCClient-style helpers sit next to them: while the engine runs, a line under the noise gate shows **Input now: -xx dBFS (peak)** (smoothed raw microphone peak from `SharedAudio::input_peak()`, 30 ms attack / 250 ms release in `gate_meter_step`, updated every 50 ms) with a **GATE CLOSED** pill while the reading is more than 3 dB below the threshold, so the threshold can be set 6–10 dB above the room noise; and when the voice has an index, the protect slider sits under the similarity slider. The *Model technical details* section and **Copy diagnostics** also report `rvc_protect`, `rvc_level_match` / `rvc_noise_filter` (the index details line shows blend and protect percentages).
- **Converter tab** (third tab of Step 1): choose or drag & drop a `.pth`, `.pt` or `.ckpt` model (RVC v2 with f0, 40 or 48 kHz; same PyTorch checkpoint format) — downloads the one-time converter pack (~212 MB) if needed, converts in the background and installs the voice — or install an `.onnx` generator directly (40/48 kHz, no pack needed). `.safetensors` is refused with a specific message (not an RVC checkpoint format: use the original `.pth` or an `.onnx`); `converter_file_kind` classifies by extension in any letter case. New voices are selected automatically in Real voice (AI). If a FAISS `.index` file sits next to the chosen `.pth`/`.onnx`, it is copied into the voice folder and recorded as `index_file` in `rvc.json`. The pack download is **cancellable and resumable** (`vc_rvc::download_verified_with` keeps a `.part` file, resumes with HTTP `Range`/206, restarts cleanly on 200, pre-hashes existing bytes and discards corrupt downloads; `converter::download_and_extract_pack(data_dir, &cancel, progress)` returns `Installed` or `Cancelled`, keeps a verified zip when extraction is cancelled, and `pack_resume_bytes` drives the **Resume converter pack download (x / y MB)** button).
- **System tray** (`crates/vc-app/src/tray.rs`, `tray-icon` 0.29 + `muda` 0.22): left-click shows the window; the menu has **Show window**, **Turn On/Off VoiceChanger** (or **Cancel loading**), **Mute/Unmute output** and **Quit**; the tooltip shows the state (`VoiceChanger — on/off/loading/on (muted)`). The icon uses the same GUID as the installer AppId for a stable identity. Closing the window hides it to the tray and keeps the engine running (default; `close_to_tray` in `settings.json`, checkbox in *Advanced & diagnostics*); **Quit** exits for real. Tray events, hotkeys, background results and stream errors are polled in `App::logic`, which eframe keeps calling (throttled) while the window is hidden or minimized; `App::ui` is skipped while minimized.
- **Stream errors** (`SharedAudio::take_error`, `App::poll_stream_errors`): when a device disappears the engine is turned off, an active recording is finalized and the reason is shown. It is not restarted on another device by itself. A change of the Windows default device only shows a notice, because the open streams keep running; if capture or playback made no progress 1.5 s later the engine is turned off as well.
- **Bounded latency** (`crates/vc-audio/src/trim.rs`): clock drift between microphone and output, or a playback stall, leaves unneeded audio in the 500 ms output ring. When a 4 s window never had less than 60 ms to spare, the excess above 30 ms is skipped with a 5 ms crossfade. This is separate from the adaptive cushion (which lives in the `vc-neural` ring): `TrimmedReader` only trims the device-side 500 ms ring, so the two do not fight; both use a 5 ms crossfade for skipped audio.
- **Damaged JSON files**: an invalid `presets.json`/`settings.json` is renamed to `presets.invalid-<n>.json`/`settings.invalid-<n>.json` before defaults are written; preset entries that still parse are kept.
- **Window geometry**: inner size and outer position (logical points) are saved as `window_size`/`window_pos` in `settings.json` while the window is visible and not minimized, and restored on startup through `ViewportBuilder::with_inner_size`/`with_position` (clamped to at least 660x720; invalid/out-of-range values are ignored). Default window: **880x1000**.
- **WAV recording** (`crates/vc-audio/src/record.rs`): `Recording::start(shared, sample_rate, path)` installs a lock-free ring buffer producer (2 s of mono audio) in `SharedAudio`; the audio callback pushes the final processed block (mono, capture rate, after DSP/neural gain/soft limiter, before resampling) without blocking; a `vc-record` thread drains the ring, writes 16-bit PCM mono WAV and patches the RIFF header when stopped. Files are saved as `<data_dir>/recordings/recording-YYYYMMDD-HHMMSS.wav` (UTC, `-2`, `-3`... on collision). Stopping the engine or exiting finalizes the recording.
- **Microphone test** (`crates/vc-audio/src/probe.rs`): `test_microphone(2 s)` opens the same capture device as the engine (`pick_input_device`, never `CABLE Output`), accumulates peak and RMS in dBFS on a background thread without playback, and the UI reports the device and levels (warning when peak ≤ -70 dBFS).
- **In-app updates**: at startup (one GitHub API request, silent) the app checks the releases and, if a newer version exists, shows an **Update available: vX (you have vY)** banner with *Release notes* / *Download and install* / *Later* (then *Restart now to update*). *Advanced & diagnostics* shows the current version and a *Check for updates* button, with the update state/errors.
- **Footer**: **"▸ Advanced & diagnostics — devices, latency, tests"** expands a card with output device, output checkbox, measurements (`ui_meters`), neural test model, hotkeys and data folder; shortcuts highlighted on the right. Responsive layout (minimum 660×720; cards and text adapt). The footer also shows the app version (`vX.Y.Z`) on the left of the shortcut keycaps. *Advanced & diagnostics* adds the **Close window to the system tray** checkbox, an **Open recordings folder** button and the last recording.
  - **Language**: English by default, with an **EN | PT** toggle in the footer (Brazilian Portuguese); the choice is stored as `"language"` in `settings.json`. Built-in preset names are localized too (e.g. "Monster" / "Monstro"), in both directions: `presets.json` files saved by older Portuguese builds (Agudo, Grave, Caverna, ...) display the canonical English names in the English UI and user presets keep their own text; notifications from lower-level components (devices, model loading) are in English.
  - States verified by screenshots: idle AI tab, voice and block menus open, Effects tab, virtual microphone selected, advanced expanded, **running with RVC** (green status, blocks converted, "Turn Off" CTA), narrow window, the **no-VB-Cable** state (amber pill, disabled microphone card and install panel) and the Portuguese toggle.
- **VB-Cable**: detects `CABLE Input`/`CABLE Output` and also the multichannel endpoints `CABLE In 16ch`/`CABLE Out 16ch` (the canonical pair is preferred; the `16ch` endpoint is recognized as a virtual cable and is never treated as a "real speaker"), guided installation through the official VB-Audio installer (official package bundled AS IS), onboarding instructions and attribution (www.vb-cable.com, donationware, link to donate).
- **Presets (schema 3; schema 2 note: Woman 205/2.75 and Baby 400/7 were the previous beta.10 values, migrated only when untouched)**: 11 built-in + save current settings with a name, overwrite, delete, restore defaults. `Preset` gained an optional `target_f0` (Hz, 60–600; omitted from JSON when `None`; sanitized on load) mapped to `DspParams::target_f0`. `PRESETS_SCHEMA = 2`: on load with an older schema, `migrate_target_f0_builtins` replaces Baby/Woman **only when all their values still exactly match the old built-ins** (fixed +9/+9 and +6/+5 st, old EQ/gate), preserving the stored display name (`Baby`/`Bebê`, `Woman`/`Mulher`); user edits, renamed copies and custom presets are never overwritten, deleted built-ins stay deleted, and the upgraded list is saved once. Schema-0 files still gain missing Baby/Woman first (`merge_new_builtins`). Settings get `rvc_auto_pitch: Option<bool>`.
- **Single instance** (`crates/vc-app/src/single_instance.rs`): a second launch detects the running app through a per-session Windows named mutex (`Local\\VoiceChanger.SingleInstance.v1`), restores/shows the existing `VoiceChanger` window and brings it to the foreground (`FindWindowW`/`IsIconic`/`ShowWindow`/`AllowSetForegroundWindow`/`BringWindowToTop`/`SetForegroundWindow`), then exits without opening any audio stream. The updater starts the new executable with `--restarted-by-update`, which makes the new process wait up to 3 s for the old process to release the mutex and take over as primary instead of quitting. Implemented with raw `extern "system"` declarations of kernel32/user32 functions already present in the process — no new crate dependency, no `Cargo.lock`/license change. Unit tests cover the argument flag and that a named mutex reports a second instance until the guard drops (the window activation itself is not run headless).
- **Persistence** in `%APPDATA%\VoiceChanger\` (or `VOICECHANGER_DATA_DIR` if set): `presets.json`, `settings.json` (preset, parameters, monitor, output, neural model, RVC voice, transpose, language, noise suppression, close_to_tray, window_size, window_pos, rvc_index_rate, rvc_protect, rvc_level_match, rvc_noise_filter, rvc_auto_pitch), `models/`, `recordings/` (WAV takes). Presets in `presets.json` may carry `target_f0` and `presets_schema` is now 2.
- **Global hotkeys** (`global-hotkey`): `Ctrl+Alt+1…8` = presets; `Ctrl+Alt+V` = turn VoiceChanger on/off (or cancel a pending load); `Ctrl+Alt+M` = mute/unmute output (emergency mute). They are handled in every frame, including while the window is hidden in the tray.

- **Diagnostics & support**: *Advanced & diagnostics* has **Copy diagnostics** (copies a plain-text report with version, language, OS/architecture, tab, preset, monitor/RNNoise/tray/hotkey state, RVC voice/chunk/transpose/index-rate and, while the engine runs, capture/output names and formats, neural model/backend/stats, callback/device latency, xruns and processed blocks; built by the pure `format_diagnostics` function and tested), **Open data folder**, **Open recordings folder** and links to the source code, issue tracker and voice model guide. Community files: `docs/MODELS.md` (voice models, `.index`, `rvc.json`, troubleshooting), `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `.github/ISSUE_TEMPLATE/{bug_report,feature_request,config}.yml` and `.github/PULL_REQUEST_TEMPLATE.md`.
### Layout

```
crates/
  vc-dsp/      pure DSP (RMS gate with hysteresis, RNNoise noise suppression, formant STFT, YIN f0 tracker + TD-PSOLA pitch shifter, agreement/re-latch target-f0 presets, EQ, drive/robot, reverb, soft limiter) — 44 tests
  vc-presets/  JSON schema, built-in presets (incl. target-f0 Baby/Woman + legacy/schema-2 migration), persistence — 15 tests
  vc-audio/    cpal (capture/output), devices, ring buffers, latency, neural/RVC stage with gate-only routing before AI, WAV recording (`record.rs`), microphone level probe (`probe.rs`), latency trim (`trim.rs`) — 17 tests
  vc-cable/    VB-Cable: detection (incl. CABLE In/Out 16ch), bundled official package, extraction and elevated setup — 5 tests
  vc-ort/      ONNX Runtime (ort 2.0): DirectML/CPU sessions and multi-input/output wrapper
  vc-neural/   ONNX streaming, worker, fallback, built-in demo, adaptive cushion (`cushion.rs`) — 23 tests
  vc-rvc/      RVC ONNX: ContentVec, RMVPE (mel + decode), generator, rnd scale 0.66666, auto pitch with agreement/re-latch/reset (`pitch.rs`), streaming with context + SOLA + overlap-add, live transpose/auto-pitch/index-rate/protect handles, FAISS .index retrieval reader (`faiss.rs`, unvoiced protect), Kaiser-sinc resampler, silence bypass, downloader, noise filter + level matching — 64 tests (1 network test ignored)
  vc-app/      egui/eframe binary (main.rs + ui_kit.rs: theme/fonts/painted widgets + tray.rs: system tray + i18n.rs: EN/PT + converter.rs: Converter tab and converter pack + updater.rs: in-app updates + single_instance.rs: named-mutex single instance, show event and process-checked window activation) — 29 tests (2 ignored network tests: pack download and GitHub releases API)
docs/screenshots/  real app screenshots used in this README
docs/MODELS.md     voice model guide (rvc.json, .pth/.onnx/.index, retrieval, troubleshooting)
docs/releases/     release notes per version (rendered into GitHub Releases)
CONTRIBUTING.md, SECURITY.md, CODE_OF_CONDUCT.md  contribution, security and community policies
.github/           CI + Release workflows, issue forms, PR template, FUNDING.yml
tools/gen_demo_model.py   demo neural model generator (Python + onnx + numpy)
tools/converter/          converter pack sources: convert_pth.py + RVC exporter modules (MIT)
tools/build_converter_pack.py  builds the optional converter pack zip (~212 MB)
vendor/vb-cable/          official VBCABLE_Driver_Pack46.zip (AS IS) + license README
installer/                VoiceChanger.iss, INFO-BEFORE.txt and build-installer.ps1 (Inno Setup 6)
packaging/winget/        winget manifests docs (CowJuice69.VoiceChanger; generated by scripts/winget_manifest.py)
scripts/                 bump_version.py, render_release_notes.py, check_pack_pin.py, winget_manifest.py
test-assets/              local test artifacts (gitignored — ~1 GB of downloaded models)
```

## Building and running (development)

Requires stable Rust (tested with 1.100) and the MSVC toolchain on Windows.

```powershell
# app
cargo run -p vc-app --release

# tests (unit and light integration; does not use the large models)
# current total: 197 tests passing (3 network tests are ignored by default)
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app

# network test ignored by default (downloads a small file from Hugging Face and validates SHA-256)
cargo test -p vc-rvc -- --ignored download_verified_live_small_file

# converter pack download test (ignored by default; downloads the ~212 MB zip from the GitHub release)
cargo test -p vc-app -- --ignored downloads_and_extracts_pack_from_release

# updater API test (ignored by default; queries the GitHub releases of the project)
cargo test -p vc-app -- --ignored github_releases_endpoint_parses

# compare backends on the demo model (tract / ORT CPU / DirectML / auto)
cargo run -q -p vc-neural --example probe_backend --release

# latency probe (silent)
cargo run -q -p vc-audio --example probe --release
cargo run -q -p vc-audio --example probe --release -- --neural
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0          # default 300 ms block
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0 100      # 100 ms low latency (context + SOLA)

# offline RVC conversion (example; requires models downloaded to test-assets\rvc-test)
cargo run -q -p vc-rvc --example convert_wav --release -- --generator "test-assets\rvc-test\woman_1.onnx" --shared "test-assets\rvc-test" --input "test-assets\speech.wav" --output "test-assets\out_woman1.wav" --transpose 0 --sample-rate 40000 --hop 400

# per-window inference cost on each backend (window in ms; e.g. 420 = 100 block + 20 lookahead + 300 context)
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" directml 640 50 speech.wav
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" cpu 640 50 speech.wav

# device-less real-time runs of the DirectML stream: 65 s with injected bursts, and 180 s "game" (+60 ms every 12 s)
cargo run -q -p vc-rvc --example sim_stream --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" speech.wav 100 65 20:80:1 35:60:2
cargo run -q -p vc-rvc --example sim_stream --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" speech.wav 100 180 game

# compare the same WAV as a whole x in blocks (old, context, context + SOLA) and listen to the seams
cargo run -q -p vc-rvc --example compare_stream --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" "test-assets\speech.wav" --chunk-ms 300 --backend directml
```

### In-app updater (portable exe)

`crates/vc-app/src/updater.rs` implements self-updates for the portable Windows build:

1. **Check** — `GET https://api.github.com/repos/CowJuice69/VoiceChanger/releases?per_page=20` (User-Agent `VoiceChanger/<version>`, `Accept: application/vnd.github+json`; unauthenticated limit is 60 requests/hour per IP and the app makes one silent request per launch, plus manual checks). Drafts are ignored, pre-releases are included, tags are parsed with the `semver` crate and the newest version greater than `CURRENT_VERSION` (`env!("CARGO_PKG_VERSION")`) wins. The asset `VoiceChanger-<version>-windows-x64.exe` (fallback: first `VoiceChanger-*.exe` that is not a Setup/converter file) provides `browser_download_url`, size and the GitHub `digest` (`sha256:<hex>`).
2. **Download** — the new exe is streamed to `%APPDATA%\VoiceChanger\update\` (`<name>.part` then rename), hashing while writing; size and SHA-256 are verified against the release metadata, otherwise the file is discarded. Errors (no digest, mismatch, HTTP error) are shown in the banner.
3. **Install** — the running exe is renamed to `voicechanger.old.exe` (Windows allows renaming a running image but not overwriting it), after the new exe was copied beside it as `voicechanger.new.exe`; that copy is then renamed to the original path and started, and this process exits (`persist_settings()` runs and an active WAV recording is finalized first). If copying or spawning fails, the old exe is restored and the error is shown; the downloaded file stays for a retry.
4. **Cleanup** — the new process calls `cleanup_old_exe()` at startup to delete `voicechanger.old.exe` (and an interrupted `voicechanger.new.exe`).

The feature needs the exe folder to be writable and internet access to GitHub; `updater.rs` unit tests cover version selection (prerelease ordering, drafts ignored, asset/digest parsing) and there is an ignored network test (`github_releases_endpoint_parses`) for the live API.

### Converter fidelity (audited 2026-12-31)

The `.pth` -> ONNX step does not reduce model quality:

- `tools/converter/convert_pth.py` loads the checkpoint with `torch.load(map_location="cpu", weights_only=True)` in **float32** (`is_half=False`), builds the generator, calls `remove_weight_norm()` on every module and exports **fp32 ONNX** (opset 16, `do_constant_folding=False`, batch/length axes dynamic). Missing generator weights abort the conversion; only the training-only posterior encoder `enc_q.*` is absent from inference (expected).
- Checked on a synthetic RVC v2 48 kHz checkpoint built from the vendored `SynthesizerTrnMsNSFsidM` (31,394,242 generator parameters in `enc_p`/`flow`/`dec`/`emb_g`, of which 40,896 are `weight_g` norms folded away; 12,067,200 `enc_q` parameters). All **325 ONNX initializers are float32** (31,311,778 floats; a few remaining tensors live in `Constant` nodes), opset 16, IR 8; graph inputs `phone [1, T, 768]`, `pitchf [1, T]`, `rnd [1, 192, T]` and output `audio [T*hop]` confirmed dynamic. Conversion took 4.5 s for a 126 MB ONNX (pack: Python 3.14 embeddable, torch 2.16 CPU, onnx 1.24).
- Weight-norm folding: the 104 normalized tensors in `enc_p`/`flow`/`dec` produced by `remove_weight_norm()` were **bit-identical** (max abs diff 0.0) to the effective weights PyTorch computes during `forward` with weight norm active.
- Numerics (T = 8 frames, 3,840 output samples): against a float64 reference of the same weights, PyTorch float32 gives 33.67 dB SNR and ONNX Runtime CPU 33.34 dB; the random-weight network is itself ill-conditioned (a 1e-6 input perturbation moves the output to 32.88 dB SNR), so both sit at the fp32 rounding floor - the export adds no measurable error. No quantization (int8/fp16), pruning or constant folding is applied; training/GPU half precision is never used. For real trained voices the same fp32 export applies.
- Why not run `.pth` directly: a `.pth` is a PyTorch pickle of weights, not an executable model for ONNX Runtime. Loading it without conversion would mean embedding PyTorch/LibTorch (hundreds of MB, CPU-only, slower) or rewriting the RVC v2 network natively in Rust/C++ (as VCClient's rvcn engine does). Converting once with the converter pack keeps the portable app small and preserves the weights; `.pt` and `.ckpt` PyTorch checkpoints are accepted like `.pth`, `.onnx` generators are installed directly, and `.safetensors` files get a clear 'not an RVC voice checkpoint' message.

### Building the converter pack (optional .pth -> ONNX)

The Converter tab's `.pth` conversion needs Python + PyTorch, which are **not** part of `voicechanger.exe`. `tools/build_converter_pack.py` assembles the optional pack zip (Python embeddable + torch CPU + numpy/scipy/onnx + `tools/converter/`) from a Windows x64 Python that has those packages installed, plus the python.org embeddable zip:

```powershell
python tools\build_converter_pack.py --embed-zip python-3.14.2-embed-amd64.zip --out dist\VoiceChanger-Converter-Pack-0.8.0-beta.10-windows-x64.zip
```

The resulting size and SHA-256 are pinned in `crates/vc-app/src/converter.rs` (`PACK_SIZE`, `PACK_SHA256`) and the zip is attached to the GitHub release. At runtime the app downloads and verifies it into `%APPDATA%\VoiceChanger\converter\`, extracts it and runs `python\python.exe convert_pth.py --input <voice.pth> --output <generator.onnx> --meta <meta.json>` in a background thread (`CREATE_NO_WINDOW`), then installs `generator.onnx` + `rvc.json` under `models\rvc\<id>\`.

### Building the installer (Inno Setup 6)

The app installer (which only copies `voicechanger.exe`, the official VB-CABLE package and the attribution files; **it does not install drivers or download models**) is built with:

```powershell
winget install --id JRSoftware.InnoSetup -e   # if Inno Setup 6 is not installed yet
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

Output in `dist\VoiceChanger-Setup-<version>.exe`. The `Release` workflow installs Inno Setup 6 (`choco install innosetup`), compiles the `.iss`, runs a silent install + uninstall test (checks the installed files and the exe `ProductVersion`) and publishes the installer as a release asset; the portable `voicechanger.exe` remains available. `scripts/winget_manifest.py` generates the winget manifests for `CowJuice69.VoiceChanger` from the Setup exe and attaches them as `VoiceChanger-winget-<version>.zip` (submission steps in `packaging/winget/README.md`).

## Measurements on the development machine (AMD Ryzen + Radeon RX 7600, 32 GB)

### Voice quality pass (2026-12-31, offline WAV measurements)

Objective check of the six fixes on the 20.19 s Windows TTS `dist/ouvir/fala_entrada.wav` (48 kHz, median f0 **174.5 Hz**, HNR 14.36 dB, periodicity 0.965, jitter 6.01 %) and on `dist/ouvir/fala_110hz.wav`, a lowered copy at a median of **111.9 Hz** (HNR 11.43 dB, periodicity 0.933, jitter 5.76 %). The lowered file was made with a Python phase vocoder (Hann 2048, analysis hop 512, synthesis hop 512×0.63) followed by band-limited resampling back to the original duration: pitch **and formants** are scaled by 0.63. It is a synthetic low voice, not a real low-pitched speaker; a real low male TTS (`Microsoft David`, 87.6 Hz) was also checked for the effect presets. Analysis script: 40 ms Hann frames every 10 ms, unbiased autocorrelation over 50–500 Hz, voicing threshold 0.45; HNR = `10·log10(r/(1−r))`; jitter = mean absolute period difference between consecutive voiced frames ÷ mean period. RVC offline runs use `convert_wav --backend cpu` (or the same `StreamProcessor` + `RvcPipeline` + `AutoPitch` loop as the worker for auto pitch); DSP runs use blocks of 480 samples. These are metrics, not a substitute for listening (`dist/ouvir/ROUQUIDAO/`).

| Fix / comparison | Input | Before: f0 / HNR / jitter | After: f0 / HNR / jitter |
|---|---|---|---|
| 1. rnd std 1.0 → 0.66666, woman1 | 174.5 Hz | 172.0 Hz / 12.36 dB / 10.10 % | 172.0 Hz / 12.28 dB / 10.91 % |
| 1. rnd std 1.0 → 0.66666, egirl | 174.5 Hz | 175.8 Hz / 10.18 dB / 17.20 % | 175.2 Hz / 10.53 dB / 17.69 % |
| 1. rnd std 1.0 → 0.66666, woman1 | 111.9 Hz | 111.9 Hz / 8.38 dB / 15.31 % | 111.9 Hz / 8.40 dB / 17.52 % |
| 1. rnd std 1.0 → 0.66666, egirl | 111.9 Hz | 128.7 Hz / 10.50 dB / 15.25 % | 128.0 Hz / 10.82 dB / 13.72 % |
| 2. Monster preset before AI vs gate only, woman1 | 174.5 Hz | 115.4 Hz / 7.42 dB / 22.90 % | 172.4 Hz / 12.41 dB / 10.61 % |
| 2. Monster preset before AI vs gate only, egirl | 174.5 Hz | 136.8 Hz / 9.91 dB / 16.77 % | 175.2 Hz / 10.12 dB / 16.87 % |
| 3. auto pitch off → on (210 Hz target), woman1 | 174.5 Hz | 172.0 Hz / 12.28 dB / 10.91 % | 204.3 Hz / 14.43 dB / 11.66 % |
| 3. auto pitch off → on, egirl | 174.5 Hz | 175.2 Hz / 10.53 dB / 17.69 % | 205.1 Hz / 14.26 dB / 13.87 % |
| 3. auto pitch off → on, woman1 | 111.9 Hz | 111.9 Hz / 8.40 dB / 17.52 % | 207.8 Hz / 15.09 dB / 12.09 % |
| 3. auto pitch off → on, egirl | 111.9 Hz | 128.0 Hz / 10.82 dB / 13.72 % | 206.9 Hz / 15.30 dB / 12.58 % |
| 4. delay line → TD-PSOLA, Monster (-7/-7, reverb .15) | 174.5 Hz | 112.4 Hz / 7.33 dB / 24.13 % | 118.2 Hz / 12.08 dB / 11.07 % |
| 4. delay line → TD-PSOLA, Monster | 111.9 Hz | 76.3 Hz / 5.53 dB / 16.41 % | 77.8 Hz / 7.29 dB / 12.76 % |
| 5. Woman old (+6/+5) → target 205 Hz, +2.75 st | 174.5 Hz | 233.0 Hz / 10.13 dB / 46.33 % | 209.6 Hz / 11.87 dB / 17.93 % |
| 5. Baby old (+9/+9) → target 400 Hz, +7 st | 174.5 Hz | 265.2 Hz / 8.43 dB / 26.88 % | 384.0 Hz / 11.40 dB / 22.94 % |
| 5. Woman old → target 205 Hz | 111.9 Hz | 142.4 Hz / 9.02 dB / 36.31 % | 203.4 Hz / 9.49 dB / 24.13 % |
| 5. Baby old → target 400 Hz | 111.9 Hz | 165.5 Hz / 8.69 dB / 14.20 % | 381.0 Hz / 6.71 dB / 28.79 % |
| 5. Woman target 205 Hz / Baby target 400 Hz (real 87.6 Hz male TTS) | David | — | 189.7 Hz / 6.05 dB / 26.70 % — 315.8 Hz / 6.52 dB / 32.85 % |

Notes: fix 1's effect on these metrics is small (it changes the random draw itself, standard deviation 1.0 → 0.66666, noise power ×0.44, i.e. PyTorch-equivalent; the audible difference is model-dependent). Fix 2 shows the pre-AI Monster chain lowering woman1 from 172 to 115 Hz and HNR from 12.4 to 7.4 dB; with only the gate reaching the model the output matches the unprocessed-input conversion. The remaining gap on the synthetic 110 Hz copy and on the very low 87.6 Hz David voice is real: TD-PSOLA at ratios 3.5–4× (Baby target 400 Hz) degrades periodicity, auto pitch clamps at +24 st, and David/Baby reached 316 Hz instead of 400 Hz; the lowered-file HNR cannot be better than the phase-vocoder input (11.4 dB). An adult voice never becomes a real baby's or woman's voice.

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

### Real RVC — real-time streaming (context + SOLA, adaptive cushion)

**Low-latency pass (2026-12-31, device-free; DirectML, model `woman1` + shared base, 48 kHz).** Speech input: 20.19 s Windows `System.Speech` (Zira) WAV written to a file with pauses and long vowels; `bench_chunks` 50 steady iterations after warm-up; `compare_stream` with the same WAV. Estimates use the bench average plus lookahead/cushion and the ~47 ms callbacks + device buffers from the earlier probe; they are **estimates**, not a new device probe.

`bench_chunks` per converted window (before = baseline code, after = this branch; same model, backend and WAV):

| Block / context | RVC window | Before avg / p95 / max | After avg / p95 / max |
|-----------------|-----------:|------------------------|-----------------------|
| 100 ms (no context, old turbo) | 120 ms | 44.5 / 47.1 / 47.3 ms | 42.8 / 44.5 / 45.1 ms |
| 100 ms + 200 ms context | 320 ms | 61.9 / 66.8 / 67.0 ms | 58.2 / 60.9 / 61.4 ms |
| 100 ms + 300 ms context | 420 ms | 70.2 / 74.4 / 75.5 ms | 59.0 / 65.2 / 66.5 ms |
| 150 ms + ~290 ms context | 460 ms | 67.1 / 72.4 / 74.3 ms | 63.1 / 66.5 / 68.8 ms |
| 200 ms + ~290 ms context | 520 ms | 67.3 / 71.3 / 74.8 ms | 64.4 / 71.0 / 72.1 ms |
| 300 ms + 300 ms context | 640 ms | 69.9 / 75.1 / 83.5 ms | 69.4 / 77.5 / 84.3 ms |

The before and after runs differ by run-to-run DirectML variance (after was a little faster on most rows, the 640 ms row slightly slower), not by code in the inference path. **Context choice for the 100 ms block:** 300 ms context (420 ms window, 21 frames of 20 ms) gives p95 **74.4 ms before / 65.2 ms after** — 74 % of the 100 ms block budget, under the ~75 % target — so the larger context was kept instead of 200 ms (320 ms window, p95 66.8 ms). Older 5-iteration averages on the GPU were: 120 ms window 65 ms, 460 ms 83 ms, 520 ms 89 ms, 640 ms 89 ms (before this pass).

**Offline comparison with the same WAV** (`compare_stream`, 20.19 s speech, DirectML, log-spectral distance in dB against the whole-file conversion; body / seams median, p95, worst):

| Run | Variant (`novo` = context + 10 ms SOLA + correlation crossfade) | Body median / p95 | Seams median / p95 / worst | SOLA shift avg / max |
|-----|------------------------------------------------------------------|-------------------|----------------------------|----------------------|
| 100 ms before (turbo, 120 ms window, no context/SOLA) | `novo` (= `antigo`) | 10.40 / 17.83 | 11.58 / 18.18 / 29.79 | 0.0 / 0.0 ms |
| 100 ms after (420 ms window, 300 ms context + SOLA) | `contexto` (no SOLA) | 9.80 / 14.59 | 10.25 / 15.47 / 23.11 | 0.0 / 0.0 ms |
| 100 ms after | **`novo`** | **9.74 / 14.54** | **10.13 / 15.05 / 23.02** | 4.0 / 10.0 ms |
| 150 ms before | `novo` (C 150 + L 20 + H 290) | 9.48 / 14.86 | 9.95 / 14.80 / 21.48 | 4.1 / 10.0 ms |
| 150 ms after | `novo` (same plan) | 9.50 / 14.92 | 9.97 / 14.76 / 20.98 | 4.4 / 10.0 ms |
| 300 ms before (default) | `novo` (C 300 + L 40 + H 300) | 9.26 / 13.91 | 9.57 / 14.22 / 16.71 | 4.1 / 10.0 ms |
| 300 ms after (default) | `novo` (same plan) | 9.26 / 13.96 | 9.54 / 14.14 / 16.73 | 3.7 / 10.0 ms |

Left context brings the 100 ms seams from 18.18 to 14.59 dB p95 (worst 29.79 → 23.11) and SOLA trims them further to 15.05 dB p95 (worst 23.02); SOLA shift averages 4.0–4.4 ms. 150/300 ms are unchanged within run-to-run DirectML jitter.

**Device-less simulated real-time runs (revised cushion policy, 2026-12-31)** (`sim_stream`, 100 ms block, 10 ms device ticks at real pace, real DirectML pipeline; LTO-off example build while iterating; `game` = one +60 ms conversion every 12 s):

- **Game scenario** (`... 100 180 game`, 180 s, 14 injected +60 ms blocks at t=12,24,…,168 s): lowered 80 → 30 ms by t=9 s with 0 underruns. Event 1 at t=12 s: **1440 samples (30 ms)** missing; cushion 30 → 80 ms (target `max(80, 30+20)`, learned floor 50 ms, 15 s hold); after the hold it lowered during quiet audio to 50 ms (29–30 s). Event 2 at t=36 s: **+480 samples (10 ms)** missing (cumulative 1920 samples = 40 ms); cushion 50 → 80 ms, learned floor `max(50, 50+15)` = 65 ms, hold doubled to 30 s; lowered to 65 ms at 66.5–67.5 s. No further underruns at t=48…168 s (cushion ≥ 65 ms absorbs the +60 ms delays). **Summary: 2 underrun events, 40.0 ms missing, no fallback, cushion 30–80 ms, final 65 ms (latency 185 ms = 100 frame + 65 cushion + 20 lookahead), 1799 frames, avg inference 70.4 ms.** The target (at most 2 events, then none) was met.
- **Original 65 s scenario** (`... 100 65 20:80:1 35:60:2` = single +80 ms at t=20 s, two consecutive +60 ms at t=35 s): 30 ms floor reached by t=9 s with 0 underruns until t=20. t=20 s (+80 ms): **2880 samples (60 ms)** missing; cushion 30 → 80 ms (learned floor 50 ms, 15 s hold); no lowering before t=35. t=35 s (two +60 ms): **+960 samples (20 ms)** missing (cumulative 3840 = 80 ms); cushion 80 → 130 ms (inference p95 rise), hold 30 s, stays 130 ms to the end at 65 s. **Summary: 2 events, 80.0 ms missing, no fallback, cushion 30–130 ms, final 130 ms (latency 250 ms), 649 frames, avg inference 70.5 ms.**
- Earlier revisions without silence pacing underran at pauses (240–480 samples) because bypassed frames shifted the ring fill; pacing silent frames to the recent inference EMA removed those underruns (0 in the stable stretches). The revised policy keeps the learned floor after underruns (the old policy returned to 30 ms within 6 s) and inserts one contiguous silence gap when raising.

**Earlier device probe** (kept as historical baseline; `probe --rvc`, neutral DSP, monitor off, 3 s, HDMI output, fixed 80 ms cushion, 0 fallbacks/underruns; **not rerun** in this pass because audio devices were out of scope):

| Block (old plans) | neural (block + cushion + lookahead) | average inference | estimated total | blocks in 3 s | underruns | fallback |
|------:|-------------------------------------:|------------------:|----------------:|--------------:|----------:|:--------:|
| 100 ms (old turbo, no context) | 200 ms | 48.2 ms | 289 ms | 29 | 0 | no |
| 150 ms | 250 ms | 83.8 ms | 382 ms | 19 | 0 | no |
| 200 ms | 310 ms | 72.1 ms | 433 ms | 14 | 0 | no |
| **300 ms (default)** | 420 ms | 97.2 ms | 561 ms | 9 | 0 | no |
| 500 ms | 620 ms | 107.0 ms | 767 ms | 5 | 0 | no |

- The "neural" value summed block + 80 ms cushion + lookahead (20 ms in old turbo, 40 ms in quality mode); total = callbacks (~3.5–8.6 ms) + DSP (0) + neural + inference + device buffers (~10 ms input + ~32 ms HDMI output).
- **DSP cost**: with an active pitch/formant preset, add ~31 ms of DSP (the **Minimum latency** button applies the Natural preset to zero that out; a hint appears when the current DSP adds latency).
- `--rvc` without warm-up failed as expected (1.7 s/block on first use → automatic fallback to DSP in ~3 s).

WAVs to listen to (same voice, same text): `dist\ouvir\` (local, git-ignored): `100ms_antes_*.wav`, `100ms_depois_*.wav`, `150ms_antes_*.wav`, `150ms_depois_*.wav`, `300ms_antes_*.wav`, `300ms_depois_*.wav` with `{inteiro,antigo,contexto,novo}` and `fala_entrada.wav` + `LEIA-ME.txt`. `100ms_antes_novo.wav` is the old turbo (no context) output; `100ms_depois_novo.wav` is context + SOLA. These numbers are objective; final naturalness and timbre still need human listening, paying attention to long vowels.

## Known limitations

- **Real-time RVC is an MVP**: the default mode (300 ms block, Natural preset, DirectML) has an estimated total of **~0.56–0.57 s** from the earlier device probe (300 ms block + 80 ms initial cushion + 40 ms lookahead + ~90–97 ms inference + ~42 ms device buffers + ~4 ms callbacks; the adaptive cushion lowers this by ~50 ms once stable to ~0.49–0.51 s estimated), plus up to 10 ms of SOLA. The 100 ms "Minimum latency" block now also uses 300 ms left context + SOLA, so it no longer trades quality for latency the way the old turbo mode did; with the adaptive cushion at its 30 ms floor the estimate is **~0.26 s** (100 ms block + 20 ms lookahead + 30 ms cushion + ~59 ms bench inference + ~47 ms callbacks/devices), or ~0.31 s while the cushion is still at 80 ms. It is suitable for calls; for competitive games, the DSP-only path (~0–31 ms) remains the lowest-latency option. Voice quality **has not been evaluated by human listening** yet — compare the `compare_stream` WAVs and the fallback/underrun status in the app. The adaptive cushion was exercised in a device-less real-time simulation (above), not yet on a live audio device in this pass.
- **RVC — supported format**: only RVC v2 generators with real `f0`, `content_dim = 768`, output rate a multiple of 100 Hz × hop (`hop_length = sample_rate/100`) and the ONNX signature `phone, phone_lengths, pitch, pitchf, ds, rnd → audio`. v1 models (256), pitchless (nono) models and other input names are not accepted. **FAISS retrieval** reads `IndexIVFFlat` L2 (modern and legacy formats) and `IndexFlatL2` only — quantized (PQ/OPQ/SQ), HNSW and other FAISS index types are rejected and retrieval is disabled for them; the whole index is loaded in memory (roughly its file size, ~270 MB for a 768-d IVF-Flat index with ~87k vectors). No fp16. The model is loaded entirely (3 ONNX sessions, ~1.1 GB of weights; ~2 GB of RAM in total, plus the optional index).
- **RVC quality was evaluated only with metrics**: envelope, f0, centroid and spectral distance against the whole-file conversion (on TTS), not with human listening or a real voice. Listen to the `compare_stream` WAVs to judge. FAISS retrieval was verified against FAISS 1.16.1 reference search results and evaluated on a derived index (mean nearest-target feature distance 79.4 → 12.4 at `index_rate` 0.75); the original Egirl `.index` was not on disk, so its listening/timbre benefit with that file remains unverified. Noise filter and level matching follow VCClient/official RVC formulas and were checked with objective tests and metrics (no human listening yet); level matching defaults to off so the output loudness stays as before until the slider is raised. Unvoiced protection (`protect`) follows the offline RVC / VCClient formula and is covered by unit tests, but no real `.index` was available on disk to A/B its listening effect; it is off by default.
- **Test voice**: `woman_1.onnx` comes from `ozada/onnx_rvc` (MIT-licensed repository, but the voice's origin/consent is not verified) — use only for local tests; it is neither downloaded nor bundled by the app. The app only downloads the base models (ContentVec/RMVPE, MIT repositories); voices must be provided by the user with declared `license`/`consent`.
- **Demo neural model**: synthetic filter, not voice conversion.
- **DSP quality**: the formant warper is a PoC (may sound slightly metallic on large shifts); the TD-PSOLA pitch shifter smears transients and loses periodicity at high upward ratios (roughly > 2.5–3×, e.g. Baby's 400 Hz target from an 87–110 Hz voice) and intentionally stops at ratio 0.58 (an exact one-octave downshift is degenerate for overlap-add); mono reverb with fixed decay; mono processing.
- **VB-Cable**: real driver installation has not been exercised on the development machine (it would require UAC, a driver and a reboot); extraction of the official package, SHA-256, detection with the expected names and the app running without VB-Cable were tested.
- **App installer / winget**: the Inno Setup installer and winget manifests are built by the `Release` workflow and the installer is silently installed/uninstalled in CI; the first winget-pkgs submission is manual (see `packaging/winget/README.md`).
- **Tray, recording, geometry and microphone test**: the tray menu texts/state, WAV writer/ring, window geometry sanitization, download resume/cancel (against a local HTTP server) and microphone level math are covered by unit tests; the tray icon, geometry restore on a live desktop and capturing from a real microphone/engine were validated headlessly, not with automated GUI interaction.
- Input and output on different devices may drift (distinct clocks). Tested on Windows 11 only.

## Roadmap

- **Phase 0 (done)**: audio PoC, UI, first presets, latency measurement.
- **Phase 1 (done)**: independent formants, EQ, drive/robot, reverb, on-disk presets, global hotkeys, persistent config, detailed latency.
- **Phase 2 (done)**: VB-Cable bundled AS IS, detection, guided installation, routing to `CABLE Input`, `CABLE Output` onboarding, Inno Setup installer (script).
- **Phase 3 (done)**: ONNX neural streaming engine with worker and automatic fallback, manifest with license/consent, built-in demo.
- **Phase 4 (MVP done)**: ONNX Runtime + DirectML backend, complete RVC ONNX pipeline (ContentVec + RMVPE + generator), block streaming with automatic fallback — now with a 300 ms default block, 300 ms left context, 20–40 ms lookahead, 10 ms SOLA and correlation-aware crossfade for every block size (100 ms included) —, base model downloader with SHA-256, voice/transpose/status UI, offline, benchmark and stream-comparison examples. Adaptive cushion (80 ms start, 30 ms floor, raise on underrun/inference rise) added in the low-latency pass.
- **Phase 5 (done)**: system tray icon (show/hide, on/off, mute, quit), close-to-tray, window geometry persistence, `Ctrl+Alt+V` turn on/off + `Ctrl+Alt+M` mute, WAV recording of the processed voice, microphone level test, resumable/cancellable converter pack download, version in the footer and refreshed headless screenshots (home + converter).
- **Phase 6 (done)**: RVC quality — pure-Rust FAISS `.index` retrieval (`IndexIVFFlat`/`IndexFlatL2`, official RVC `k=8`, `1/d²` weights, default `index_rate` 0.75, live slider), voice installation copies sibling `.index`, Kaiser-sinc resampler (48→16 kHz and 40→48 kHz metrics improved by 20–100 dB), `rnd` verified against official ONNX inference.
- **Phase 7 (done)**: community & docs — `docs/MODELS.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, GitHub issue forms (bug report, feature request) and PR template, **Copy diagnostics** / **Open data folder** / community links in *Advanced & diagnostics*, CI badge, final pre-release `0.8.0-beta.10`.
- **Phase 8 (done)**: RVC noise control inspired by w-okada/VCClient v3 — noise filter (100 Hz high-pass + 7.6 kHz low-pass), **NOISE GATE** and **LEVEL MATCHING** (`rms_mix_rate`) sliders in the AI tab, live `RvcStreamControl` handles, settings `rvc_level_match` and `rvc_noise_filter`, diagnostics fields, updated home screenshot; release `0.8.0-beta.10`.
- **Phase 9 (done)**: VCClient v3 quality follow-up - **PROTECT (UNVOICED SOUNDS)** slider for FAISS retrieval (official RVC `protect`, 0–50 %, 50 % = off, live `ProtectHandle`, settings `rvc_protect`, diagnostics, CLI flags, unit tests), live **Input now: -xx dBFS** gate readout with **GATE CLOSED** pill in the AI tab, refreshed home screenshot; release notes in `docs/releases/v0.8.0-beta.10.md`.
- **Phase 10 (done)**: built-in effects **Baby** and **Woman** appended after Megaphone (hotkey slots Ctrl+Alt+1..8 unchanged; PT names Bebê / Mulher via the bidirectional preset-name mapping), and `load_presets` migration: files still containing the original nine built-ins get the new ones appended once and saved back (no localized duplicates; deleted built-ins respected; fresh files start with all eleven); tests for builtin list/values, migration and i18n; release notes in `docs/releases/v0.8.0-beta.10.md`.
- **Phase 11 (done)**: Converter accepted `.pt`/`.ckpt` PyTorch checkpoints and a specific `.safetensors` message (`converter_file_kind` + test); conversion fidelity audited (fp32, no quantization, weight-norm folding bit-identical, ONNX Runtime at the same fp32 rounding floor as PyTorch against a float64 reference); README FAQ, `docs/MODELS.md` and release notes `docs/releases/v0.8.0-beta.10.md` updated.
- **Next steps**: human listening of the `compare_stream` WAVs in `dist\ouvir` and parameter fine-tuning (context size, SOLA window, crossfade); a real device probe run to confirm the adaptive cushion on live hardware; parallelize ContentVec and RMVPE per block; sub-100 ms blocks with a causal/streaming model; curated voice catalog with clear license/consent (optional download from the app); fp16/DirectML and session caching; app code signing; human listening tests (including real FAISS indexes) and live-desktop QA of the tray icon and WAV recording.

### About a custom microphone driver

There is no free code-signing for a new Windows kernel driver (Microsoft attestation is free, but requires an EV certificate). An open-source custom driver derived from Microsoft's **SysVAD** sample (MS-PL) remains a future option if there is funding for the certificate or a signed open driver (e.g. `hostmic`, still experimental).

## VB-Cable: what is bundled and why

- `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` — official VB-Audio package (origin https://vb-audio.com/Cable/), **unmodified**, SHA-256 `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90` (verified by test). The binary embeds these bytes via `include_bytes!`.
- The EULA inside the package allows copying/redistributing AS IS with attribution, but conditions integrating the package into another installation procedure on the author's agreement; VB-Audio's licensing page allows AS IS distribution alongside another app and mentions silent installation in the donationware model. We took the conservative path: untouched package, installation started by the user, and the **official setup with its own window** (no silent mode), with attribution (www.vb-cable.com, donationware) and a donation link in the app, installer and README.
- In professional environments, distributors must buy volume licenses from VB-Audio. VB-CABLE A+B and C+D cannot be bundled.
- Full details: [`vendor/vb-cable/README.md`](../vendor/vb-cable/README.md).
