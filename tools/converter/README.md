# VoiceChanger converter pack sources

Optional helper used by VoiceChanger's **Converter** tab to turn RVC v2 `.pth`
checkpoints (RVC WebUI / Applio) into the ONNX generator + `rvc.json` that the
app loads.

- `convert_pth.py` — CLI run by the app inside the downloaded converter pack
  (`python.exe convert_pth.py --input model.pth --output model.onnx --meta meta.json`).
  Supports RVC **v2 with f0**, 40 kHz or 48 kHz. Sample rates are read from
  the checkpoint's `config` and optional `sr`: RVC WebUI tags (`"40k"`, `"48k"`)
  and Applio values (`40000`, `48000`, `"40000"`, `"48000"`) are accepted.
  Other formats (v1, models without f0) are rejected with a clear message.
  Unit tests (standard library only, no torch): `python -m unittest discover -s tools/converter -p "test_*.py"`.
- `infer/lib/infer_pack/` — the network definitions used to rebuild the
  generator from the `.pth` before exporting it with `torch.onnx.export`
  (opset 16, dynamic length, inputs `phone, phone_lengths, pitch, pitchf, ds, rnd`).
  Vendored from [RVC-Project/Retrieval-based-Voice-Conversion-WebUI](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI)
  branch `20240604` (MIT — see `RVC_LICENSE.txt`): `models_onnx.py`,
  `attentions_onnx.py`, `commons.py`, `modules.py`.
- `build_converter_pack.py` — builds the Windows x64 pack zip: Python
  embeddable (python.org) + `torch` CPU + `numpy` + `scipy` + `onnx` (copied
  from the running Python's site-packages) + the files above.
  It is **not** part of the `.exe`; it is attached to the GitHub release and
  downloaded on demand from the Converter tab (pinned size + SHA-256 in
  `crates/vc-app/src/converter.rs`).

Example:

```powershell
python tools\build_converter_pack.py `
  --embed-zip python-3.14.2-embed-amd64.zip `
  --out dist\VoiceChanger-Converter-Pack-0.8.0-beta.9-windows-x64.zip
```

## Updating a published pack

`tools/build_converter_pack.py` needs the original embeddable Python and the
exact site-packages, so to ship converter-source fixes without rebuilding all
of that, repack the currently published zip instead:

```powershell
python scripts\build_converter_pack.py `
  dist\VoiceChanger-Converter-Pack-0.8.0-beta.9-windows-x64.zip `
  --out new\VoiceChanger-Converter-Pack-<version>-windows-x64.zip
```

- `scripts/build_converter_pack.py` first checks the existing zip's SHA-256
  against `PACK_SHA256` in `crates/vc-app/src/converter.rs`, rejects unsafe or
  duplicate entry names, and writes a reproducible zip (sorted entries, fixed
  1980-01-01 timestamps, fixed permissions/deflate level; two runs are
  byte-identical). Only `convert_pth.py`, `infer/**` and `RVC_LICENSE.txt` are
  replaced by the repository versions (plus any new required files in those
  paths); all other entries keep identical content. It prints the size, the
  SHA-256 and the replaced/added files, and never edits `converter.rs`.
- Tests (tiny fake zip, standard library only): `python -m unittest discover -s scripts -p "test_build_converter_pack.py"`.

Release steps (the pins in `converter.rs` are **not** changed by the script):

1. Repack the published pack with the command above; run it twice and confirm
   identical SHA-256, then extract the result and smoke-test the bundled
   Python with `convert_pth.py --help`.
2. Update `PACK_FILE_NAME`, `PACK_URL`, `PACK_SIZE` and `PACK_SHA256` in
   `crates/vc-app/src/converter.rs` (plus version/docs references via
   `scripts/bump_version.py`), commit and let CI pass.
3. Supply the new pack to GitHub **before** dispatching `release.yml`: the
   workflow does not rebuild or repack; it downloads the newest published
   release asset named `VoiceChanger-Converter-Pack-*.zip`, renames it to the
   new version and validates it with `scripts/check_pack_pin.py` against the
   pins. Upload the new zip as a `VoiceChanger-Converter-Pack-*.zip` asset on a
   published release (newest wins, and never replace an asset already
   published under an old version), with `PACK_URL` pointing at it. A stale
   newest pack or outdated pins fail the release at the pin check.
