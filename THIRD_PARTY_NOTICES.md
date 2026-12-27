# Third-Party Notices — VoiceChanger

Last updated: 2026-12-27 · version **0.6.0-beta.1**

VoiceChanger is distributed under the **MIT license** (see [`LICENSE`](LICENSE), © 2026 CowJuice69). This document collects the third-party notices required or recommended by the licenses of the components used by the application: what is embedded in the executable, what is used or downloaded at runtime, and what exists only in the development environment. Names and trademarks mentioned belong to their respective owners.

## Summary

| Component | Where it lives | License |
|---|---|---|
| **Official VB-CABLE package** (VB-Audio Software) | **Embedded byte-for-byte in the executable** (`vendor/vb-cable/VBCABLE_Driver_Pack46.zip`); extracted only when the user starts the installation | VB-Audio proprietary donationware (package EULA), redistributed AS IS — see [§1](#1-vb-cable--vb-audio-software-embedded-in-the-executable) |
| **ONNX Runtime 1.31.0** (DirectML build) | Statically linked into `voicechanger.exe` (via `ort`/`ort-sys` 2.0.0-rc.15) | MIT (© Microsoft Corporation) — see [§2](#2-onnx-runtime-1310--mit) |
| **DirectML** (`DirectML.dll` 1.15.4, Microsoft.AI.DirectML) | Copied by `ort-sys` into the build output folder next to the exe; **not** embedded in the executable or in the portable release — in normal use the app loads the Windows DirectML | Microsoft Software License Terms for DirectML (proprietary, redistributable) — see [§2.1](#21-directml-directmldll-1154--microsoft-proprietary-redistributable) |
| **311 Rust libraries** | Compiled into the executable | MIT, Apache-2.0, ISC, BSD, Unicode-3.0, Zlib, CDLA-Permissive-2.0, Unlicense, BSL-1.0, bzip2-1.0.6 etc. — see [§5](#5-rust-libraries-in-the-executable) |
| **egui/epaint bundled fonts** (Ubuntu-Light, NotoEmoji, emoji-icon-font/egui-icons, Hack) | Inside the executable (fallback when Windows lacks Segoe UI) | Ubuntu Font Licence 1.0; SIL OFL 1.1; MIT; Hack/DejaVu/Bitstream Vera — see [§3](#3-fonts) |
| **Segoe UI / Segoe UI Semibold** | Loaded at runtime from `C:\Windows\Fonts`; **not redistributed** | Windows font license (Microsoft) — see [§3](#3-fonts) |
| **Base models ContentVec and RMVPE** | **Not embedded**: downloaded on demand by the app (pinned SHA-256) only when the user asks | MIT (as declared in the source repositories) — see [§4](#4-models-downloaded-at-runtime-not-distributed) |
| **RVC voices** | Provided by the user; never downloaded or bundled by the app | Defined by the user in `rvc.json` (`license` and `consent` are mandatory) |
| Build/test tools (`hound`, Python + onnx + numpy etc.) | Not distributed | See [§6](#6-development-only-tools-and-components-not-distributed) |

## 1. VB-CABLE — VB-Audio Software (embedded in the executable)

- **File:** `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` — official package **without any modification**, embedded in the executable via `include_bytes!` in `crates/vc-cable`.
- **Origin:** https://vb-audio.com/Cable/ (direct download: `https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip`)
- **Version:** Pack46 · **SHA-256:** `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90`
- **Author:** VB-Audio Software (Vincent Burel) — https://www.vb-cable.com
- **License:** VB-Audio proprietary donationware. All rights remain with the author, per the EULA in `readme.txt` inside the zip and the page https://vb-audio.com/Services/licensing.htm (section "VB-CABLE Distribution with another product").
- **What VoiceChanger does:** embeds and redistributes the package **AS IS**; only extracts and runs the **official** setup (`VBCABLE_Setup_x64.exe` / `VBCABLE_Setup.exe`) when the user clicks "Install virtual microphone (VB-Cable)" and confirms the UAC prompt; no silent installation, no modification or repackaging; shows attribution (www.vb-cable.com, donationware) and a link to donate/buy a license: https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
- **Not included:** the add-on packages VB-CABLE A+B and C+D must not be embedded or distributed by this project.
- **Professional environments:** companies/institutions with users who do not contribute must buy volume licenses from VB-Audio.
- More details: [`vendor/vb-cable/README.md`](vendor/vb-cable/README.md).

## 2. ONNX Runtime 1.31.0 — MIT

- **Use:** runs the ONNX models of RVC (ContentVec, RMVPE and the generator) on the GPU via DirectML and on the CPU via ONNX Runtime.
- **How it gets in:** crates `ort` 2.0.0-rc.15 / `ort-sys` 2.0.0-rc.15 (MIT OR Apache-2.0, https://github.com/pykeio/ort, © Pyke developers). With the `download-binaries` feature, `ort-sys` downloads the prebuilt ONNX Runtime 1.31.0 binaries (set `x86_64-pc-windows-msvc+directml`, SHA-256 `f99aaef23f12986abb05924c944d8433521263ad756b462df762a5a982c98405`, served by `cdn.pyke.io`) and links them statically into the executable.
- **Copyright:** © Microsoft Corporation. All rights reserved.
- **License:** MIT — https://github.com/microsoft/onnxruntime (reference text in [§7](#7-mit-license-reference-text)).

### 2.1 DirectML (`DirectML.dll` 1.15.4) — Microsoft proprietary redistributable

- **File:** `DirectML.dll` 1.15.4 (ProductVersion `1.15.4+241025-1615.1.dml-1.15.fac7597`, 18,527,776 bytes, SHA-256 `9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1`), part of the NuGet package **Microsoft.AI.DirectML** 1.15.4, © Microsoft Corporation. All rights reserved.
- **How it gets in:** `ort-sys` (build `x86_64-pc-windows-msvc+directml`) copies `DirectML.dll` into the build output folder (`target\<profile>\`). It is **not** embedded in `voicechanger.exe`; the portable executable in the release ships without this DLL. In normal use ONNX Runtime loads the Windows `DirectML.dll` (a DirectX 12 component present in `System32`); if DirectML is unavailable or fails, the app falls back to ONNX Runtime on the CPU and then to `tract`.
- **License:** **not open source.** Governed by the "MICROSOFT SOFTWARE LICENSE TERMS — MICROSOFT DIRECTX MACHINE LEARNING (DIRECTML)" — https://www.nuget.org/packages/Microsoft.AI.DirectML/1.15.4/license
- **Summary of terms (does not replace the official text):** the software is licensed, not sold; it may be installed and used only on Windows and Xbox; you may copy and distribute it in applications, services and games developed with Machine Learning tools/frameworks that run on Windows and Xbox; it is provided "as is", without warranties, with a limitation of liability (direct damages capped at US$ 5.00, where permitted); binding arbitration and class-action waiver apply to US residents/businesses; you may not work around technical limitations or remove Microsoft notices.
- When redistributing `DirectML.dll` together with the app, keep this notice and the official license text.

## 3. Fonts

- **Loaded from Windows at runtime (not redistributed):** `Segoe UI` (`C:\Windows\Fonts\segoeui.ttf`) and `Segoe UI Semibold` (`seguisb.ttf`). These are operating-system fonts, © Microsoft Corporation, used by the app like any other Windows application.
- **Embedded in the executable (via `epaint`/`egui` 0.38.1, MIT OR Apache-2.0):** used as a fallback when the Windows fonts are not available (or for icons):
  - `Ubuntu-Light.ttf` — © Canonical Ltd., **Ubuntu Font Licence 1.0**.
  - `NotoEmoji-Regular.ttf` — © Google LLC, **SIL Open Font License 1.1**.
  - `emoji-icon-font.ttf` — © 2014 John Slegers, **MIT** (https://github.com/jslegers/emoji-icon-font); the `egui-icons.ttf` subset (5 egui glyphs) is MIT as well.
  - `Hack-Regular.ttf` — © 2018 Source Foundry Authors, **MIT**; includes work derived from DejaVu (public domain) and Bitstream Vera Sans Mono © 2003 Bitstream Inc. (**Bitstream Vera License**, reserved names "Bitstream" and "Vera").
- The full texts of these licenses ship with the `epaint_default_fonts` crate (`UFL.txt`, `OFL.txt`, `emoji-icon-font-mit-license.txt`, `Hack-Regular.txt`, `egui-icons.txt`) at https://github.com/emilk/egui.

## 4. Models downloaded at runtime (not distributed)

No AI model is embedded in the executable. When you click "Download base models", the app downloads the following files with size and SHA-256 pinned in `crates/vc-rvc/src/download.rs`:

| File | Source (Hugging Face) | Declared license |
|---|---|---|
| `contentvec_768.onnx` (ContentVec 768, ~378 MB) | `ozada/onnx_rvc` | MIT |
| `rmvpe.onnx` (RMVPE, ~362 MB) | `ohnoitsaninja/rvc-base-onnx` | MIT |

- **ContentVec** — self-supervised speech representation for voice conversion; original project and weights © the ContentVec authors (MIT license). Built on **HuBERT** / **fairseq** © Meta Platforms, Inc. (MIT).
- **RMVPE** — pitch estimator for music/voice; ONNX weights converted from the original RMVPE model (© the authors; MIT license as declared).
- **RVC (Retrieval-based Voice Conversion)** — reference project © RVC-Project (MIT), used as the pipeline reference (ContentVec + RMVPE + generator).
- **RVC voices:** the app never downloads or bundles voice models. Each voice is provided by the user in `%APPDATA%\VoiceChanger\models\rvc\<id>\` with `rvc.json`, which requires `license` and `consent`; the `woman_1.onnx` model used in local tests (repository `ozada/onnx_rvc`, voice origin unverified) is not part of the repository or the release.

## 5. Rust libraries in the executable

- **Scope:** 311 third-party crates reached through normal runtime dependencies for `x86_64-pc-windows-msvc` (`cargo tree -p vc-app --target x86_64-pc-windows-msvc -e normal`), plus the internal workspace crates (`vc-*`, this project's MIT license).
- **Licenses:** as declared in each crate's `Cargo.toml` `license` field for the `Cargo.lock` versions (0.6.0-beta.1), listed below. Where `OR` or `/` appears, the crate is offered under any of the listed licenses; where `AND` appears, all apply. **216 of the 311 crates** use the MIT/Apache-2.0 dual choice. The rest include MIT, Apache-2.0 (11 crates, e.g. `cpal`, `winit`, `accesskit_winit`), ISC, BSD-2/3-Clause, Zlib, Unicode-3.0 (`icu_*`, `zerovec` etc.), Unlicense (e.g. `byteorder`, `memchr`), BSL-1.0 (`clipboard-win`, `error-code`), CDLA-Permissive-2.0 (`webpki-roots`) and bzip2-1.0.6 (`libbz2-rs-sys`). One crate offers the choice `Apache-2.0 OR GPL-2.0-only` (`self_cell`), for which Apache-2.0 applies. No copyleft obligation applies to the executable.
- **Full texts:** each crate is published on https://crates.io with its own `LICENSE` file; the sources are in the Cargo cache (`%USERPROFILE%\.cargo\registry\src\`). For the MIT license text applicable to these components, see [§7](#7-mit-license-reference-text).

### 5.1 Main direct dependencies

| Crate | Version | License | Project |
|---|---|---|---|
| `eframe`, `egui`, `epaint` | 0.38.1 | MIT OR Apache-2.0 | https://github.com/emilk/egui |
| `cpal` | 0.18.2 | Apache-2.0 | https://github.com/RustAudio/cpal |
| `ringbuf` | 0.6.1 | MIT OR Apache-2.0 | https://github.com/agerasev/ringbuf |
| `rustfft` | 6.4.1 | MIT OR Apache-2.0 | https://github.com/ejmahler/RustFFT |
| `global-hotkey` | 0.11.0 | Apache-2.0 OR MIT | https://github.com/tauri-apps/global-hotkey |
| `zip` | 9.10.1 | MIT | https://github.com/zip-rs/zip2 |
| `sha2` | 0.11.3 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hashes |
| `windows-sys` | 0.60.2 (plus transitive 0.52.0 / 0.59.0 / 0.61.2 / 0.101.0) | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| `ort`, `ort-sys` | 2.0.0-rc.15 | MIT OR Apache-2.0 | https://github.com/pykeio/ort |
| `tract`, `tract-onnx` | 0.23.12 | MIT OR Apache-2.0 | https://github.com/sonos/tract |
| `ndarray` | 0.17.2 | MIT OR Apache-2.0 | https://github.com/rust-ndarray/ndarray |
| `ureq` | 2.12.1 | MIT OR Apache-2.0 | https://github.com/algesten/ureq |
| `serde`, `serde_json` | 1.0.230 / 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | https://github.com/rust-lang/flate2-rs |
| `rustls` / `ring` / `webpki-roots` (downloader TLS) | 0.23.49 / 0.17.14 / 0.26.11 + 1.0.12 | Apache-2.0 OR ISC OR MIT / Apache-2.0 AND ISC / CDLA-Permissive-2.0 | https://github.com/rustls · https://github.com/briansmith/ring · https://github.com/rustls/webpki-roots |
| `hound` (dev/examples only — not in the executable) | 3.5.1 | Apache-2.0 | https://github.com/ruuda/hound |

### 5.2 Complete list (generated)

| Crate | Version | License |
|---|---|---|
| accesskit | 0.25.2 | MIT OR Apache-2.0 |
| accesskit_consumer | 0.39.3 | MIT OR Apache-2.0 |
| accesskit_windows | 0.35.3 | MIT OR Apache-2.0 |
| accesskit_winit | 0.34.3 | Apache-2.0 |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| aes | 0.9.4 | MIT OR Apache-2.0 |
| ahash | 0.8.17 | MIT OR Apache-2.0 |
| allocator-api2 | 0.2.22 | MIT OR Apache-2.0 |
| anyhow | 1.0.105 | MIT OR Apache-2.0 |
| anymap3 | 1.1.0 | BlueOak-1.0.0 OR MIT OR Apache-2.0 |
| arboard | 3.7.0 | MIT OR Apache-2.0 |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 |
| ash | 0.38.0+1.3.281 | MIT OR Apache-2.0 |
| base64 | 0.22.1 | MIT OR Apache-2.0 |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| bit-set | 0.10.0 | Apache-2.0 OR MIT |
| bit-set | 0.11.1 | Apache-2.0 OR MIT |
| bit-vec | 0.10.2 | Apache-2.0 OR MIT |
| bit-vec | 0.9.1 | Apache-2.0 OR MIT |
| block-buffer | 0.12.3 | MIT OR Apache-2.0 |
| boow | 0.1.3 | MIT |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| bytemuck_derive | 1.12.1 | Zlib OR Apache-2.0 OR MIT |
| byteorder | 1.5.1 | Unlicense OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| bytes | 1.12.2 | MIT |
| bzip2 | 0.6.1 | MIT OR Apache-2.0 |
| cfg-if | 0.1.10 | MIT/Apache-2.0 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 |
| cipher | 0.5.3 | MIT OR Apache-2.0 |
| clipboard-win | 5.5.1 | BSL-1.0 |
| cmov | 0.5.4 | Apache-2.0 OR MIT |
| codespan-reporting | 0.13.1 | Apache-2.0 |
| color | 0.3.3 | Apache-2.0 OR MIT |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| const-oid | 0.10.3 | Apache-2.0 OR MIT |
| cpal | 0.18.2 | Apache-2.0 |
| cpubits | 0.1.1 | MIT OR Apache-2.0 |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| crossbeam-channel | 0.5.17 | MIT OR Apache-2.0 |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 |
| ctutils | 0.4.9 | Apache-2.0 OR MIT |
| cursor-icon | 1.2.0 | MIT OR Apache-2.0 OR Zlib |
| dasp_sample | 0.11.0 | MIT OR Apache-2.0 |
| deflate64 | 0.1.12 | MIT |
| deranged | 0.5.9 | MIT OR Apache-2.0 |
| derive-new | 0.7.0 | MIT |
| digest | 0.11.3 | MIT OR Apache-2.0 |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 |
| document-features | 0.2.12 | MIT OR Apache-2.0 |
| downcast-rs | 2.0.2 | MIT OR Apache-2.0 |
| dpi | 0.1.2 | Apache-2.0 AND MIT |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 |
| dyn-hash | 1.0.0 | MIT OR Apache-2.0 |
| ecolor | 0.38.1 | MIT OR Apache-2.0 |
| eframe | 0.38.1 | MIT OR Apache-2.0 |
| egui | 0.38.1 | MIT OR Apache-2.0 |
| egui_system_font_provider | 0.38.1 | MIT OR Apache-2.0 |
| egui-wgpu | 0.38.1 | MIT OR Apache-2.0 |
| egui-winit | 0.38.1 | MIT OR Apache-2.0 |
| either | 1.19.0 | MIT OR Apache-2.0 |
| emath | 0.38.1 | MIT OR Apache-2.0 |
| epaint | 0.38.1 | MIT OR Apache-2.0 |
| epaint_default_fonts | 0.38.1 | (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| erased-serde | 0.4.12 | MIT OR Apache-2.0 |
| error-code | 3.4.0 | BSL-1.0 |
| euclid | 0.22.14 | MIT OR Apache-2.0 |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| fearless_simd | 1.4.0 | Apache-2.0 OR MIT |
| fearless_simd_macros | 0.1.0 | Apache-2.0 OR MIT |
| filetime | 0.2.30 | MIT/Apache-2.0 |
| flate2 | 1.1.11 | MIT OR Apache-2.0 |
| foldhash | 0.2.0 | Zlib |
| fontique | 0.13.0 | Apache-2.0 OR MIT |
| font-types | 0.12.7 | MIT OR Apache-2.0 |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 |
| getrandom | 0.2.17 | MIT OR Apache-2.0 |
| getrandom | 0.4.4 | MIT OR Apache-2.0 |
| glifo | 0.5.0 | Apache-2.0 OR MIT |
| global-hotkey | 0.11.0 | Apache-2.0 OR MIT |
| glow | 0.17.0 | MIT OR Apache-2.0 OR Zlib |
| glutin_wgl_sys | 0.6.1 | Apache-2.0 |
| gpu-allocator | 0.28.0 | MIT OR Apache-2.0 |
| guillotiere | 0.7.0 | MIT/Apache-2.0 |
| half | 2.7.1 | MIT OR Apache-2.0 |
| harfrust | 0.15.0 | MIT |
| hashbrown | 0.16.1 | MIT OR Apache-2.0 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| hmac | 0.13.0 | MIT OR Apache-2.0 |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 |
| icu_collections | 2.4.0 | Unicode-3.0 |
| icu_locale_core | 2.4.0 | Unicode-3.0 |
| icu_normalizer | 2.4.0 | Unicode-3.0 |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 |
| icu_properties | 2.4.0 | Unicode-3.0 |
| icu_properties_data | 2.4.0 | Unicode-3.0 |
| icu_provider | 2.4.0 | Unicode-3.0 |
| idna | 1.1.0 | MIT OR Apache-2.0 |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT |
| image | 0.25.10 | MIT OR Apache-2.0 |
| indexmap | 2.15.0 | Apache-2.0 OR MIT |
| inout | 0.2.6 | MIT OR Apache-2.0 |
| inventory | 0.3.29 | MIT OR Apache-2.0 |
| itertools | 0.15.0 | MIT OR Apache-2.0 |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| keyboard-types | 0.8.3 | MIT OR Apache-2.0 |
| khronos-egl | 6.0.0 | MIT/Apache-2.0 |
| kurbo | 0.13.2 | Apache-2.0 OR MIT |
| lazy_static | 1.5.1 | MIT OR Apache-2.0 |
| libbz2-rs-sys | 0.2.8 | bzip2-1.0.6 |
| libc | 0.2.192 | MIT OR Apache-2.0 |
| libloading | 0.8.9 | ISC |
| libm | 0.2.16 | MIT |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT |
| litemap | 0.8.3 | Unicode-3.0 |
| litrs | 1.1.0 | MIT OR Apache-2.0 |
| lock_api | 0.4.14 | MIT OR Apache-2.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| lzma-rust2 | 0.26.1 | Apache-2.0 |
| maplit | 1.0.2 | MIT/Apache-2.0 |
| matrixmultiply | 0.3.11 | MIT/Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| memmap2 | 0.9.12 | MIT OR Apache-2.0 |
| metrics | 0.24.6 | MIT |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| moxcms | 0.8.2 | BSD-3-Clause OR Apache-2.0 |
| naga | 30.0.2 | MIT OR Apache-2.0 |
| naga-types | 30.0.2 | MIT OR Apache-2.0 |
| ndarray | 0.17.2 | MIT OR Apache-2.0 |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT |
| nom | 8.0.0 | MIT |
| nom-language | 0.1.0 | MIT |
| num-bigint | 0.4.8 | MIT OR Apache-2.0 |
| num-complex | 0.4.6 | MIT OR Apache-2.0 |
| num-conv | 0.2.2 | MIT OR Apache-2.0 |
| num-integer | 0.1.47 | MIT OR Apache-2.0 |
| num-rational | 0.4.2 | MIT OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| ordered-float | 5.5.1 | MIT |
| ort | 2.0.0-rc.15 | MIT OR Apache-2.0 |
| ort-sys | 2.0.0-rc.15 | MIT OR Apache-2.0 |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 |
| parlance | 0.1.2 | Apache-2.0 OR MIT |
| pastey | 0.2.4 | MIT OR Apache-2.0 |
| pbkdf2 | 0.13.0 | MIT OR Apache-2.0 |
| peniko | 0.6.1 | Apache-2.0 OR MIT |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT |
| png | 0.18.1 | MIT OR Apache-2.0 |
| poll-promise | 0.3.0 | MIT OR Apache-2.0 |
| pollster | 1.0.3 | MIT OR Apache-2.0 |
| polycool | 0.4.0 | MIT OR Apache-2.0 |
| potential_utf | 0.1.6 | Unicode-3.0 |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 |
| ppmd-rust | 1.6.0 | CC0-1.0 OR MIT-0 |
| presser | 0.3.1 | MIT OR Apache-2.0 |
| primal-check | 0.3.4 | MIT OR Apache-2.0 |
| proc-macro2 | 1.0.112 | MIT OR Apache-2.0 |
| profiling | 1.0.18 | MIT OR Apache-2.0 |
| prost | 0.14.6 | Apache-2.0 |
| prost-derive | 0.14.6 | Apache-2.0 |
| pxfm | 0.2.4 | BSD-3-Clause OR Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| rand | 0.10.5 | MIT OR Apache-2.0 |
| rand_core | 0.10.1 | MIT OR Apache-2.0 |
| rand_distr | 0.6.0 | MIT OR Apache-2.0 |
| range-alloc | 0.1.5 | MIT OR Apache-2.0 |
| rapidhash | 4.5.1 | MIT OR Apache-2.0 |
| rawpointer | 0.2.1 | MIT/Apache-2.0 |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib |
| read-fonts | 0.46.0 | MIT OR Apache-2.0 |
| renderdoc-sys | 1.1.0 | MIT OR Apache-2.0 |
| ring | 0.17.14 | Apache-2.0 AND ISC |
| ringbuf | 0.6.1 | MIT OR Apache-2.0 |
| rustc-hash | 1.1.0 | Apache-2.0/MIT |
| rustc-hash | 2.1.5 | Apache-2.0 OR MIT |
| rustfft | 6.4.1 | MIT OR Apache-2.0 |
| rustls | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 |
| rustls-webpki | 0.103.17 | ISC |
| rustversion | 1.0.23 | MIT OR Apache-2.0 |
| same-file | 1.0.6 | Unlicense/MIT |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 |
| self_cell | 1.3.0 | Apache-2.0 OR GPL-2.0-only |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| sha1 | 0.11.0 | MIT OR Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 |
| simd-adler32 | 0.3.10 | MIT |
| skrifa | 0.49.0 | MIT OR Apache-2.0 |
| smallvec | 1.16.7 | MIT OR Apache-2.0 |
| smol_str | 0.2.2 | MIT OR Apache-2.0 |
| spirv | 0.4.0+sdk-1.4.341.0 | Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 |
| strength_reduce | 0.2.4 | MIT OR Apache-2.0 |
| string-interner | 0.20.0 | MIT/Apache-2.0 |
| subtle | 2.6.1 | BSD-3-Clause |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| sys-locale | 0.3.2 | MIT OR Apache-2.0 |
| tar | 0.4.47 | MIT OR Apache-2.0 |
| thiserror | 2.0.24 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.24 | MIT OR Apache-2.0 |
| time | 0.3.55 | MIT OR Apache-2.0 |
| time-core | 0.1.9 | MIT OR Apache-2.0 |
| tinystr | 0.8.5 | Unicode-3.0 |
| tracing | 0.1.45 | MIT |
| tracing-core | 0.1.37 | MIT |
| tract | 0.23.12 | MIT OR Apache-2.0 |
| tract-api | 0.23.12 | MIT OR Apache-2.0 |
| tract-core | 0.23.12 | MIT OR Apache-2.0 |
| tract-data | 0.23.12 | MIT OR Apache-2.0 |
| tract-extra | 0.23.12 | MIT OR Apache-2.0 |
| tract-hir | 0.23.12 | MIT OR Apache-2.0 |
| tract-linalg | 0.23.12 | MIT OR Apache-2.0 |
| tract-nnef | 0.23.12 | MIT OR Apache-2.0 |
| tract-onnx | 0.23.12 | MIT OR Apache-2.0 |
| tract-onnx-opl | 0.23.12 | MIT OR Apache-2.0 |
| tract-pulse-opl | 0.23.12 | MIT OR Apache-2.0 |
| transpose | 0.2.3 | MIT OR Apache-2.0 |
| typed-path | 0.13.0 | MIT OR Apache-2.0 |
| typeid | 1.0.3 | MIT OR Apache-2.0 |
| type-map | 0.5.1 | MIT/Apache-2.0 |
| typenum | 1.20.1 | MIT OR Apache-2.0 |
| unicode-general-category | 1.1.0 | Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-properties | 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-script | 0.5.9 | MIT OR Apache-2.0 |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 |
| untrusted | 0.9.0 | ISC |
| ureq | 2.12.1 | MIT OR Apache-2.0 |
| url | 2.5.9 | MIT OR Apache-2.0 |
| utf_types | 1.0.0 | Apache-2.0 OR MIT |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT |
| uuid | 1.30.0 | Apache-2.0 OR MIT |
| vc-app | 0.6.0-beta.1 | MIT |
| vc-audio | 0.6.0-beta.1 | MIT |
| vc-cable | 0.6.0-beta.1 | MIT |
| vc-dsp | 0.6.0-beta.1 | MIT |
| vc-neural | 0.6.0-beta.1 | MIT |
| vc-ort | 0.6.0-beta.1 | MIT |
| vc-presets | 0.6.0-beta.1 | MIT |
| vc-rvc | 0.6.0-beta.1 | MIT |
| vello_common | 0.4.0 | Apache-2.0 OR MIT |
| vello_cpu | 0.4.0 | Apache-2.0 OR MIT |
| walkdir | 3.1.1 | Unlicense OR MIT |
| webbrowser | 1.2.9 | MIT OR Apache-2.0 |
| webpki-roots | 0.26.11 | CDLA-Permissive-2.0 |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 |
| web-time | 1.1.0 | MIT OR Apache-2.0 |
| wgpu | 30.0.2 | MIT OR Apache-2.0 |
| wgpu-core | 30.0.2 | MIT OR Apache-2.0 |
| wgpu-core-deps-windows-linux-android | 30.0.2 | MIT OR Apache-2.0 |
| wgpu-hal | 30.0.2 | MIT OR Apache-2.0 |
| wgpu-naga-bridge | 30.0.2 | MIT OR Apache-2.0 |
| wgpu-types | 30.0.2 | MIT OR Apache-2.0 |
| winapi-util | 0.1.11 | Unlicense OR MIT |
| windows | 0.62.2 | MIT OR Apache-2.0 |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 |
| windows_x86_64_msvc | 0.53.1 | MIT OR Apache-2.0 |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 |
| windows-core | 0.62.2 | MIT OR Apache-2.0 |
| windows-future | 0.3.2 | MIT OR Apache-2.0 |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 |
| windows-link | 0.101.0 | MIT OR Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 |
| windows-result | 0.4.1 | MIT OR Apache-2.0 |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 |
| windows-sys | 0.60.2 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 |
| windows-targets | 0.53.5 | MIT OR Apache-2.0 |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 |
| winit | 0.30.13 | Apache-2.0 |
| writeable | 0.6.4 | Unicode-3.0 |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT |
| zerotrie | 0.2.5 | Unicode-3.0 |
| zerovec | 0.11.9 | Unicode-3.0 |
| zerovec-derive | 0.11.7 | Unicode-3.0 |
| zip | 9.10.1 | MIT |
| zlib-rs | 0.6.10 | Zlib |
| zmij | 1.0.23 | MIT |
| zopfli | 0.8.4 | Apache-2.0 |
| zstd | 0.14.6 | BSD-3-Clause |
| zstd-safe | 8.5.0 | BSD-3-Clause |
| zstd-sys | 2.2.1+zstd.1.6.0 | BSD-3-Clause AND BSD-2-Clause |

## 6. Development-only tools and components (not distributed)

- **Python 3 + `onnx` + `numpy`** — used by `tools/gen_demo_model.py` to generate the bundled demo model (`crates/vc-neural/assets/demo/model.onnx`), created by this project (MIT). The Python libraries are not redistributed.
- **`hound` 3.5.1** (Apache-2.0) — `dev-dependency` of `vc-rvc` (examples and tests with WAV files).
- **Build dependencies** (`Cargo.lock`: crate compilers, `cc`, `bindgen`, `libloading` etc.) and dependencies for other platforms (Linux/macOS) do not go into the Windows executable.
- **Windows SDK / DirectML headers** — used only to compile the bindings; the `microsoft/DirectML` repository (headers and samples) is MIT.
- **Inno Setup** — used only if the installer is built (`installer/`); not part of the portable release.
- **`git`, GitHub CLI/MCP** — development tools; not distributed.

## 7. MIT license reference text

Applies to VoiceChanger and to the components marked MIT above (where a component is "MIT OR Apache-2.0", MIT is the license chosen for this notice; the Apache-2.0 text ships with each crate):

```
MIT License

Copyright (c) 2026 CowJuice69 (VoiceChanger)
Copyright (c) Microsoft Corporation (ONNX Runtime)
Copyright (c) 2014 John Slegers (emoji-icon-font)
Copyright (c) 2018 Source Foundry Authors (Hack)
and the authors of the crates listed in §5, as stated in their respective notices.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## 8. Maintenance

When adding, removing or updating dependencies or distributed components, update the list in §5 and the native component sections. The tables in §5 can be regenerated by cross-referencing `cargo tree -p vc-app --target x86_64-pc-windows-msvc -e normal --prefix none --format "{p}"` with `cargo metadata --format-version 1`. Licensing questions: open an issue at https://github.com/CowJuice69/VoiceChanger/issues.
