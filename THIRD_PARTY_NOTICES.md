# Avisos de terceiros — VoiceChanger (Third-Party Notices)

Última atualização: 27/12/2026 · versão **0.6.0-beta.1**

O VoiceChanger é distribuído sob a licença **MIT** (veja [`LICENSE`](LICENSE), © 2026 CowJuice69). Este documento reúne os avisos de terceiros exigidos ou recomendados pelas licenças dos componentes usados pelo aplicativo: o que vai dentro do executável, o que é usado ou baixado em tempo de execução e o que existe apenas no ambiente de desenvolvimento. Marcas e nomes citados pertencem aos seus respectivos donos.

## Resumo

| Componente | Onde fica | Licença |
|---|---|---|
| **Pacote oficial VB-CABLE** (VB-Audio Software) | **Embutido byte a byte no executável** (`vendor/vb-cable/VBCABLE_Driver_Pack46.zip`); extraído só quando o usuário inicia a instalação | Donationware proprietário da VB-Audio (EULA do pacote), redistribuído AS IS — ver [§1](#1-vb-cable--vb-audio-software-incluído-no-executável) |
| **ONNX Runtime 1.31.0** (build DirectML) | Linkado estaticamente dentro do `voicechanger.exe` (via `ort`/`ort-sys` 2.0.0-rc.15) | MIT (© Microsoft Corporation) — ver [§2](#2-onnx-runtime-1310--mit) |
| **DirectML** (`DirectML.dll` 1.15.4, Microsoft.AI.DirectML) | Copiado por `ort-sys` para a pasta de saída do build, ao lado do exe; **não** é embutido no executável nem no release portátil — em uso normal o app usa o DirectML do Windows | Termos de Licença de Software da Microsoft para DirectML (proprietário, redistribuível) — ver [§2.1](#21-directml-directmldll-1154--redistribuível-proprietário-da-microsoft) |
| **311 bibliotecas Rust** | Compiladas dentro do executável | MIT, Apache-2.0, ISC, BSD, Unicode-3.0, Zlib, CDLA-Permissive-2.0, Unlicense, BSL-1.0, bzip2-1.0.6 etc. — ver [§5](#5-bibliotecas-rust-no-executável) |
| **Fontes embutidas do egui/epaint** (Ubuntu-Light, NotoEmoji, emoji-icon-font/egui-icons, Hack) | Dentro do executável (fallback quando o Windows não tem Segoe UI) | Ubuntu Font Licence 1.0; SIL OFL 1.1; MIT; Hack/DejaVu/Bitstream Vera — ver [§3](#3-fontes) |
| **Segoe UI / Segoe UI Semibold** | Carregadas em tempo de execução de `C:\Windows\Fonts`; **não redistribuídas** | Licença de fonte do Windows (Microsoft) — ver [§3](#3-fontes) |
| **Modelos base ContentVec e RMVPE** | **Não embutidos**: baixados sob demanda pelo app (SHA-256 fixado) só quando o usuário pede | MIT (conforme declarado nos repositórios de origem) — ver [§4](#4-modelos-baixados-em-tempo-de-execução-não-distribuídos) |
| **Vozes RVC** | Fornecidas pelo usuário; nunca baixadas nem embutidas pelo app | Definida pelo usuário em `rvc.json` (`license` e `consent` obrigatórios) |
| Ferramentas de build/teste (`hound`, Python + onnx + numpy etc.) | Não distribuídas | Ver [§6](#6-ferramentas-e-componentes-apenas-de-desenvolvimento-não-distribuídos) |

## 1. VB-CABLE — VB-Audio Software (incluído no executável)

- **Arquivo:** `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` — pacote oficial **sem nenhuma modificação**, embutido no executável via `include_bytes!` em `crates/vc-cable`.
- **Origem:** https://vb-audio.com/Cable/ (download direto: `https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip`)
- **Versão:** Pack46 · **SHA-256:** `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90`
- **Autor:** VB-Audio Software (Vincent Burel) — https://www.vb-cable.com
- **Licença:** donationware proprietário da VB-Audio. Todos os direitos continuam com o autor, conforme o EULA em `readme.txt` dentro do próprio zip e a página https://vb-audio.com/Services/licensing.htm (seção "VB-CABLE Distribution with another product").
- **O que o VoiceChanger faz:** embute e redistribui o pacote **AS IS**; só o extrai e executa o instalador **oficial** (`VBCABLE_Setup_x64.exe` / `VBCABLE_Setup.exe`) quando o usuário clica em "Instalar microfone virtual (VB-Cable)" e confirma o UAC; não faz instalação silenciosa, não modifica nem repackageia o pacote; exibe atribuição (www.vb-cable.com, donationware) e link para doar/comprar licença: https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
- **Não incluídos:** os pacotes adicionais VB-CABLE A+B e C+D não podem ser embutidos/distribuídos por este projeto.
- **Ambiente profissional:** empresas/instituições com usuários que não contribuem devem comprar licenças em volume com a VB-Audio.
- Mais detalhes: [`vendor/vb-cable/README.md`](vendor/vb-cable/README.md).

## 2. ONNX Runtime 1.31.0 — MIT

- **Uso:** execução dos modelos ONNX do RVC (ContentVec, RMVPE e gerador) na GPU via DirectML e na CPU via ONNX Runtime.
- **Como entra:** crates `ort` 2.0.0-rc.15 / `ort-sys` 2.0.0-rc.15 (MIT OR Apache-2.0, https://github.com/pykeio/ort, © Pyke developers). Com a feature `download-binaries`, o `ort-sys` baixa os binários pré-compilados do ONNX Runtime 1.31.0 (conjunto `x86_64-pc-windows-msvc+directml`, SHA-256 `f99aaef23f12986abb05924c944d8433521263ad756b462df762a5a982c98405`, servidos por `cdn.pyke.io`) e os linka estaticamente no executável.
- **Copyright:** © Microsoft Corporation. Todos os direitos reservados.
- **Licença:** MIT — https://github.com/microsoft/onnxruntime (texto de referência em [§7](#7-texto-de-referência-da-licença-mit)).

### 2.1 DirectML (`DirectML.dll` 1.15.4) — redistribuível proprietário da Microsoft

- **Arquivo:** `DirectML.dll` 1.15.4 (ProductVersion `1.15.4+241025-1615.1.dml-1.15.fac7597`, 18.527.776 bytes, SHA-256 `9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1`), parte do pacote NuGet **Microsoft.AI.DirectML** 1.15.4, © Microsoft Corporation. Todos os direitos reservados.
- **Como entra:** o `ort-sys` (build `x86_64-pc-windows-msvc+directml`) copia o `DirectML.dll` para a pasta de saída do build (`target\<perfil>\`). Ele **não** é embutido no `voicechanger.exe`; o executável portátil do release é distribuído sem esse DLL. Em uso normal o ONNX Runtime carrega o `DirectML.dll` do Windows (componente do DirectX 12 presente em `System32`); se o DirectML não estiver disponível ou falhar, o app cai para o ONNX Runtime na CPU e depois para o `tract`.
- **Licença:** **não é open source**. Regida pelos "MICROSOFT SOFTWARE LICENSE TERMS — MICROSOFT DIRECTX MACHINE LEARNING (DIRECTML)" — https://www.nuget.org/packages/Microsoft.AI.DirectML/1.15.4/license
- **Resumo dos termos (não substitui o texto oficial):** o software é licenciado, não vendido; pode ser instalado e usado apenas no Windows e Xbox; é permitido copiá-lo e distribuí-lo em aplicativos, serviços e jogos desenvolvidos com ferramentas/frameworks de Machine Learning que rodem no Windows e Xbox; é fornecido "como está", sem garantias, com limitação de responsabilidade (danos diretos limitados a US$ 5,00, na medida permitida); há cláusulas de arbitragem obrigatória e renúncia a ações coletivas para residentes/negócios nos EUA; é proibido burlar limitações técnicas ou remover avisos da Microsoft.
- Ao redistribuir o `DirectML.dll` junto com o app, mantenha este aviso e o texto oficial da licença.

## 3. Fontes

- **Carregadas do Windows em tempo de execução (não redistribuídas):** `Segoe UI` (`C:\Windows\Fonts\segoeui.ttf`) e `Segoe UI Semibold` (`seguisb.ttf`). São fontes do sistema operacional, © Microsoft Corporation, usadas pelo app como qualquer outro aplicativo do Windows.
- **Embutidas no executável (via `epaint`/`egui` 0.38.1, MIT OR Apache-2.0):** usadas como fallback quando as fontes do Windows não estão disponíveis (ou para ícones):
  - `Ubuntu-Light.ttf` — © Canonical Ltd., **Ubuntu Font Licence 1.0**.
  - `NotoEmoji-Regular.ttf` — © Google LLC, **SIL Open Font License 1.1**.
  - `emoji-icon-font.ttf` — © 2014 John Slegers, **MIT** (https://github.com/jslegers/emoji-icon-font); o subconjunto `egui-icons.ttf` (5 glifos do egui) também é MIT.
  - `Hack-Regular.ttf` — © 2018 Source Foundry Authors, **MIT**; inclui obras derivadas do DejaVu (domínio público) e Bitstream Vera Sans Mono © 2003 Bitstream Inc. (**Bitstream Vera License**, nomes reservados "Bitstream" e "Vera").
- Os textos completos dessas licenças acompanham o crate `epaint_default_fonts` (arquivos `UFL.txt`, `OFL.txt`, `emoji-icon-font-mit-license.txt`, `Hack-Regular.txt`, `egui-icons.txt`) em https://github.com/emilk/egui.

## 4. Modelos baixados em tempo de execução (não distribuídos)

Nenhum modelo de IA é embutido no executável. Ao pedir "Baixar modelos básicos", o app baixa os seguintes arquivos com tamanho e SHA-256 fixados em `crates/vc-rvc/src/download.rs`:

| Arquivo | Origem (Hugging Face) | Licença declarada |
|---|---|---|
| `contentvec_768.onnx` (ContentVec 768, ~378 MB) | `ozada/onnx_rvc` | MIT |
| `rmvpe.onnx` (RMVPE, ~362 MB) | `ohnoitsaninja/rvc-base-onnx` | MIT |

- **ContentVec** — representação de fala auto-supervisionada para conversão de voz; projeto e pesos originais © autores do ContentVec (licença MIT). Construído sobre **HuBERT** / **fairseq** © Meta Platforms, Inc. (MIT).
- **RMVPE** — estimador de pitch para música/voz; pesos ONNX convertidos do modelo RMVPE original (© autores; licença MIT declarada).
- **RVC (Retrieval-based Voice Conversion)** — projeto de referência © RVC-Project (MIT), usado como referência de pipeline (ContentVec + RMVPE + gerador).
- **Vozes RVC:** o app nunca baixa nem inclui modelos de voz. Cada voz é fornecida pelo usuário em `%APPDATA%\VoiceChanger\models\rvc\<id>\` com `rvc.json`, que exige `license` e `consent`; o modelo `woman_1.onnx` usado em testes locais (repositório `ozada/onnx_rvc`, origem da voz não verificada) não faz parte do repositório nem do release.

## 5. Bibliotecas Rust no executável

- **Escopo:** 311 crates de terceiros alcançados por dependências normais de runtime para `x86_64-pc-windows-msvc` (`cargo tree -p vc-app --target x86_64-pc-windows-msvc -e normal`), além dos crates internos do workspace (`vc-*`, licença MIT deste projeto).
- **Licenças:** conforme declarado no campo `license` do `Cargo.toml` de cada crate no `Cargo.lock` (versão 0.6.0-beta.1), listadas abaixo. Onde há `OR` ou `/`, o crate é oferecido sob qualquer das licenças listadas; onde há `AND`, todas se aplicam. **216 dos 311 crates** usam a escolha dupla MIT/Apache-2.0. Os demais incluem MIT, Apache-2.0 (11 crates, ex.: `cpal`, `winit`, `accesskit_winit`), ISC, BSD-2/3-Clause, Zlib, Unicode-3.0 (crates `icu_*`, `zerovec` etc.), Unlicense (ex.: `byteorder`, `memchr`), BSL-1.0 (`clipboard-win`, `error-code`), CDLA-Permissive-2.0 (`webpki-roots`) e bzip2-1.0.6 (`libbz2-rs-sys`). Um crate oferece a escolha `Apache-2.0 OR GPL-2.0-only` (`self_cell`), da qual se aplica a Apache-2.0. Nenhuma obrigação copyleft se aplica ao executável.
- **Textos completos:** cada crate está publicado em https://crates.io com o respectivo arquivo `LICENSE`; os fontes ficam no cache do Cargo (`%USERPROFILE%\.cargo\registry\src\`). Para o texto da licença MIT aplicável a estes componentes, veja [§7](#7-texto-de-referência-da-licença-mit).

### 5.1 Principais dependências diretas

| Crate | Versão | Licença | Projeto |
|---|---|---|---|
| `eframe`, `egui`, `epaint` | 0.38.1 | MIT OR Apache-2.0 | https://github.com/emilk/egui |
| `cpal` | 0.18.2 | Apache-2.0 | https://github.com/RustAudio/cpal |
| `ringbuf` | 0.6.1 | MIT OR Apache-2.0 | https://github.com/agerasev/ringbuf |
| `rustfft` | 6.4.1 | MIT OR Apache-2.0 | https://github.com/ejmahler/RustFFT |
| `global-hotkey` | 0.11.0 | Apache-2.0 OR MIT | https://github.com/tauri-apps/global-hotkey |
| `zip` | 9.10.1 | MIT | https://github.com/zip-rs/zip2 |
| `sha2` | 0.11.3 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hashes |
| `windows-sys` | 0.60.2 (e transitivas 0.52.0 / 0.59.0 / 0.61.2 / 0.101.0) | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| `ort`, `ort-sys` | 2.0.0-rc.15 | MIT OR Apache-2.0 | https://github.com/pykeio/ort |
| `tract`, `tract-onnx` | 0.23.12 | MIT OR Apache-2.0 | https://github.com/sonos/tract |
| `ndarray` | 0.17.2 | MIT OR Apache-2.0 | https://github.com/rust-ndarray/ndarray |
| `ureq` | 2.12.1 | MIT OR Apache-2.0 | https://github.com/algesten/ureq |
| `serde`, `serde_json` | 1.0.230 / 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | https://github.com/rust-lang/flate2-rs |
| `rustls` / `ring` / `webpki-roots` (TLS do downloader) | 0.23.49 / 0.17.14 / 0.26.11 + 1.0.12 | Apache-2.0 OR ISC OR MIT / Apache-2.0 AND ISC / CDLA-Permissive-2.0 | https://github.com/rustls · https://github.com/briansmith/ring · https://github.com/rustls/webpki-roots |
| `hound` (apenas dev/exemplos — não vai no executável) | 3.5.1 | Apache-2.0 | https://github.com/ruuda/hound |

### 5.2 Lista completa (gerada automaticamente)

| Crate | Versão | Licença |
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

## 6. Ferramentas e componentes apenas de desenvolvimento (não distribuídos)

- **Python 3 + `onnx` + `numpy`** — usados por `tools/gen_demo_model.py` para gerar o modelo de demonstração embutido (`crates/vc-neural/assets/demo/model.onnx`), criado pelo próprio projeto (MIT). As bibliotecas Python não são redistribuídas.
- **`hound` 3.5.1** (Apache-2.0) — `dev-dependency` do `vc-rvc` (exemplos e testes com WAV).
- **Dependências de build** (`Cargo.lock`: compiladores de crates, `cc`, `bindgen`, `libloading` etc.) e dependências de outras plataformas (Linux/macOS) não entram no executável do Windows.
- **Windows SDK / headers do DirectML** — usados apenas na compilação dos bindings; o repositório `microsoft/DirectML` (cabeçalhos e exemplos) é MIT.
- **Inno Setup** — usado apenas se o instalador for gerado (`installer/`); não faz parte do release portátil.
- **`git`, GitHub CLI/MCP** — ferramentas de desenvolvimento; não distribuídas.

## 7. Texto de referência da licença MIT

Aplicável ao VoiceChanger e aos componentes indicados como MIT acima (onde o componente é "MIT OR Apache-2.0", o MIT é a licença escolhida para este aviso; o texto do Apache-2.0 acompanha cada crate):

```
MIT License

Copyright (c) 2026 CowJuice69 (VoiceChanger)
Copyright (c) Microsoft Corporation (ONNX Runtime)
Copyright (c) 2014 John Slegers (emoji-icon-font)
Copyright (c) 2018 Source Foundry Authors (Hack)
e demais autores dos crates listados em §5, conforme seus respectivos avisos.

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

## 8. Manutenção

Ao adicionar, remover ou atualizar dependências ou componentes distribuídos, atualize a lista do §5 e as seções de componentes nativos. As tabelas do §5 podem ser regeneradas cruzando `cargo tree -p vc-app --target x86_64-pc-windows-msvc -e normal --prefix none --format "{p}"` com `cargo metadata --format-version 1`. Dúvidas sobre licenciamento: abra uma issue em https://github.com/CowJuice69/VoiceChanger/issues.
