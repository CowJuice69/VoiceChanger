# Voice models (`rvc.json`, `.pth`, `.onnx`, `.index`)

This guide explains how VoiceChanger stores and uses RVC v2 voice models. Only use your own voice or voices you have permission to use — every voice pack must declare a `license` and a `consent` statement.

## Where voices live

```
%APPDATA%\VoiceChanger\
├─ models\
│  ├─ _base\                 shared base models (downloaded once, ~740 MB)
│  │  ├─ contentvec_768.onnx ContentVec 768 (50 fps features)
│  │  └─ rmvpe.onnx          RMVPE pitch extractor
│  └─ rvc\
│     └─ <id>\               one folder per voice (e.g. egirl)
│        ├─ rvc.json         manifest (required)
│        ├─ generator.onnx   RVC v2 generator (required; name from rvc.json)
│        └─ *.index          optional FAISS retrieval index
├─ converter\                optional converter pack (Python + PyTorch CPU)
├─ recordings\               WAV recordings made with Record WAV
├─ presets.json              presets (built-in + your own)
└─ settings.json             app settings
```

Set `VOICECHANGER_DATA_DIR` to use a different data folder (portable installs, tests).

## Supported RVC models

VoiceChanger accepts **RVC v2 generators with f0 (pitch)**:

- `content_dim = 768` (RVC v2; v1 / 256-dim models are not supported)
- `f0 = true` (pitch inputs required; "nono" models are not supported)
- sample rate **40 kHz or 48 kHz**, `hop_length = sample_rate / 100`
- ONNX inputs `phone, phone_lengths, pitch, pitchf, ds, rnd` → output `audio`
- `rnd` is the generator latent noise (`randn(1, 192, 2F)`); VoiceChanger fills it with fresh standard-normal noise per frame

## Adding a voice

### 1. Convert a `.pth` checkpoint (Converter tab)

1. Open **Converter** in Step 1 and choose the `.pth` file (or drag & drop it onto the window). Checkpoints saved as `.pt` or `.ckpt` (the same PyTorch format) work the same way; `.onnx` generators are installed directly (section 2). `.safetensors` files are not RVC voice checkpoints and get a clear error - use the original `.pth` or an `.onnx`.
2. The first time, download the **converter pack** (~212 MB: embedded Python + PyTorch CPU + the RVC exporter, SHA-256 verified). The download can be cancelled and resumed later.
3. If a `.index` file sits next to the `.pth` (prefer `added_*`), it is copied into the new voice folder automatically.
4. Fill in **Voice name**, **License** and **Consent**, then click **Convert and install**. Conversion runs on the CPU and can take 1–2 minutes.
5. The new voice is installed under `models\rvc\<id>\` and selected automatically in *Real voice (AI)*.

`.index` files are optional for conversion; `.pth` checkpoints with RVC v1, missing f0 or an unsupported sample rate are rejected with an error message.

**Does converting lose quality?** No. The converter loads the checkpoint in **float32**, keeps every generator weight (only the training-only `enc_q` encoder is dropped), folds weight normalization into plain weights (bit-identical to the weights PyTorch computes at runtime) and exports an **fp32 ONNX** model (opset 16, no quantization, pruning or constant folding). Audited with a synthetic RVC v2 48 kHz checkpoint: all 325 ONNX initializers are float32 and ONNX Runtime reaches the same error against a float64 reference as PyTorch itself (33.3 dB vs 33.7 dB SNR on the random-weight network, where fp32 rounding is the floor). `.pth` cannot be executed directly by ONNX Runtime; converting once avoids shipping PyTorch (~hundreds of MB) or rewriting the whole RVC network natively.

### 2. Install an existing `.onnx` generator (Converter tab)

1. Choose **Choose `.onnx` generator…**
2. Pick **48 kHz** or **40 kHz** (matching the model) and fill in Voice name, License and Consent.
3. Click **Install `.onnx` voice** — a `.index` next to the `.onnx` is copied too.

### 3. Install manually

Create `%APPDATA%\VoiceChanger\models\rvc\<id>\` with `rvc.json`, the generator `.onnx` and (optionally) a `.index` file, then click **Refresh** in the voice selector (or restart the app).

## `rvc.json` reference

```json
{
  "name": "My voice (RVC v2 48k)",
  "description": "Model trained on my own voice / consented voice",
  "license": "CC-BY-4.0 or the model's license",
  "consent": "my own voice, recorded and authorized by me",
  "sample_rate": 48000,
  "hop_length": 480,
  "content_dim": 768,
  "speaker_id": 0,
  "f0": true,
  "generator_file": "generator.onnx",
  "index_file": "added_IVF2182_Flat_nprobe_1_my_voice.index",
  "target_f0": 230
}
```

| Field | Required | Notes |
|---|---|---|
| `name` | yes | Display name in the voice selector |
| `description` | no | Free text |
| `license` | **yes** | License of the model; non-empty (e.g. `MIT`, `CC-BY-4.0`) |
| `consent` | **yes** | Declaration that you own the voice or have permission to use it |
| `sample_rate` | yes | 40000 or 48000 Hz (generator output rate) |
| `hop_length` | yes | Must equal `sample_rate / 100` (400 or 480) |
| `content_dim` | yes | 768 for RVC v2 |
| `speaker_id` | no | Passed as `ds` to the generator (usually 0) |
| `f0` | yes | Must be `true` |
| `generator_file` | yes | Plain file name of the ONNX generator inside the voice folder |
| `index_file` | no | Plain `.index` file name to pick a specific retrieval index (otherwise auto-detected) |
| `target_f0` | no | Target speaking f0 of the voice in Hz (60–600). Omit to use the default **210 Hz**; set it per voice to tune automatic pitch (e.g. 230 for a deeper female voice, 300 for a high one). It is never inferred from the model name. |

Paths (`/`, `\`, `..`) are rejected in `generator_file` and `index_file`. Unknown fields are ignored; missing optional fields fall back to defaults. Invalid packs (missing license/consent, wrong hop, missing generator, or `target_f0` outside 60–600 Hz) are ignored by the voice discovery and are not listed.

**Automatic pitch (`target_f0`):** in *Real voice (AI)*, **Automatic pitch** is on by default (unless an older settings file already had a custom Pitch value). The worker tracks the speaker's median voiced f0 from the RMVPE frames it already computes, adapts it slowly (no jumps inside a sentence), and adds a semitone shift towards the voice's `target_f0` (default 210 Hz); the **Pitch** slider stays as a manual offset. Before the first shift is applied, two consecutive voiced chunks must agree on the pitch (so a cough, a creaky onset or another person's brief word cannot lock it wrong; until then only the manual offset applies); brief outliers later are ignored, and a sustained new pitch (another speaker) re-latches after about a second of voiced speech while the shift glides there. Turning the checkbox off and on again, or changing the voice, starts a fresh estimate and clears the Hz/shift readout; when the checkbox is off the UI says so and explains how to turn it on. For example a 110 Hz speaker with a 210 Hz target gets about +11.2 st instead of driving a female model at 110 Hz (which sounds creaky). `target_f0` changes require restarting the voice (change `rvc.json`, then reselect the voice or restart the app). Offline `convert_wav` still applies only its `--transpose` argument.

**Latent noise:** the ONNX generator multiplies `rnd` directly by `exp(logs_p)`, whereas the PyTorch RVC posterior sampler uses `randn * 0.66666`. VoiceChanger now feeds `rnd` with standard deviation **0.66666** (both installed ONNX graphs were inspected and contain no such factor).

## Retrieval index (`.index`, FAISS)

RVC training can save a FAISS index of ContentVec features from the target speaker (usually named `added_IVF…_Flat_nprobe_1_<voice>.index`). At synthesis time VoiceChanger can blend each ContentVec frame with its nearest neighbours in that index, which pulls the timbre toward the target voice before the generator.

- **Auto-detection:** a `*.index` file in the voice folder is picked automatically. If there are several, files starting with `added_` are preferred; use `"index_file"` in `rvc.json` to choose explicitly.
- **Supported formats:** FAISS `IndexIVFFlat` with L2 metric (the usual RVC index) and `IndexFlatL2`. Both `full` and sparse inverted-list tables are read. The file is parsed in pure Rust — you do not need Python or FAISS installed.
- **Unsupported formats:** quantized indexes (PQ / OPQ / SQ), HNSW, LSH and other FAISS types. Convert them to an IVF-Flat L2 index with FAISS, for example:
  ```python
  import faiss
  index = faiss.index_factory(768, "IVF2182,Flat")  # L2 metric by default
  index.train(vectors)       # vectors: float32 [N, 768] ContentVec features
  index.add(vectors)
  index.nprobe = 1
  faiss.write_index(index, "added_IVF2182_Flat_nprobe_1_voice.index")
  ```
  (The converter pack does not build indexes; use RVC WebUI/Applio or your own feature extraction.)
- **Using it:** when the selected voice has an index, a slider **Index retrieval (FAISS)** appears under the processing options in *Real voice (AI)*. `0 %` disables retrieval; the RVC default is **75 %**; `100 %` replaces each frame fully with the retrieved average. Changes apply live from the next block and are saved in `settings.json` as `rvc_index_rate`.
- **Without an index:** voices work normally using the generator only. A corrupt or unsupported auto-detected index is ignored (the engine still starts and reports the voice as active). If `index_file` is explicitly set in `rvc.json` and cannot be loaded, the voice reports an error.
- **Memory:** the whole index is loaded into memory (about its file size; e.g. ~270 MB for a 768-d IVF-Flat index with ~87k vectors). Search cost is small: a 2182-list index blends a 32-frame streaming window in ~7 ms.
- **Vector requirement:** the index must store 768-d ContentVec features (matching the base `contentvec_768.onnx`). Indexes from other feature extractors are not meaningful even if they load.

## Licenses, consent and sharing voices

- VoiceChanger does **not** download, bundle or ship voice models. Only the generic base models (ContentVec and RMVPE) are downloaded on demand when you ask.
- `license` and `consent` are mandatory declarations; fill them truthfully. Using someone else's voice without permission may violate their rights and the law.
- If you share a voice pack, include its `license` and `consent` and respect the original model's license and the voice owner's wishes. Do not share other people's voices without consent.
- `rvc.json` fields are shown in *Real voice (AI) → Model technical details* so users can inspect provenance.

## Troubleshooting

- **Voice does not appear in the list** — check that the folder is under `%APPDATA%\VoiceChanger\models\rvc\` and `rvc.json` has non-empty `name`, `license`, `consent`, valid `sample_rate`/`hop_length` (e.g. 48000/480) and `content_dim: 768`. If you edited files while the app is open, click **Refresh** in the voice selector or restart the app.
- **"unsupported RVC version" / "models without f0"** — the `.pth` is not RVC v2 with pitch; VoiceChanger cannot convert it. Use a v2 f0 checkpoint (40 or 48 kHz).
- **"Choose an RVC model (.pth, .pt or .ckpt) or an .onnx generator" / safetensors message** — the Converter only reads PyTorch RVC checkpoints (`.pth`, `.pt`, `.ckpt`) and `.onnx` generators. `.safetensors` is not an RVC voice checkpoint format; use the original `.pth`/`.onnx` file.
- **Converter pack download paused** — choose the `.pth` again and click **Resume converter pack download**; the partial file is kept.
- **"AI voice unavailable"** — the base models in `models\_base\` are missing or failed SHA-256 verification, or the generator fails to load. *Advanced & diagnostics* shows the technical warning; copy diagnostics for a bug report.
- **Index ignored after copying it** — restart the engine (or the app) so the voice is loaded again. Check the extension is `.index` and the format is `IndexIVFFlat` L2 or `IndexFlatL2`; see *Model technical details* for the detected index file name.
- **Background noise in the AI voice** — keep **Noise suppression (RNNoise)** on (48 kHz microphones), use headphones and prefer the 300 ms block.
