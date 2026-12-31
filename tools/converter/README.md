# VoiceChanger converter pack sources

Optional helper used by VoiceChanger's **Converter** tab to turn RVC v2 `.pth`
checkpoints (RVC WebUI / Applio) into the ONNX generator + `rvc.json` that the
app loads.

- `convert_pth.py` — CLI run by the app inside the downloaded converter pack
  (`python.exe convert_pth.py --input model.pth --output model.onnx --meta meta.json`).
  Supports RVC **v2 with f0**, 40 kHz or 48 kHz. Other formats (v1, models
  without f0) are rejected with a clear message.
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
  --out dist\VoiceChanger-Converter-Pack-0.8.0-beta.11-windows-x64.zip
```
