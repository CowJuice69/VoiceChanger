# VoiceChanger

Voice changer open source para **calls e jogos** no Windows: processa o microfone em tempo real, localmente, com baixa latência.

> **Status: Fase 4 — MVP com RVC ONNX em tempo real e modo de latência mínima** (v0.5.0) — DSP completo, presets persistentes, hotkeys globais, microfone virtual via VB-Cable, motor neural ONNX em streaming com **ONNX Runtime + DirectML** e **voz neural real via RVC** (ContentVec + RMVPE + gerador RVC v2) com **overlap-add**, **bloco padrão de 100 ms**, fallback automático para o DSP e botão **"Latência mínima"** (100 ms + DSP neutro → **~0,29 s** de latência total estimada, incluindo buffers do dispositivo e inferência).

## O que já funciona

### Cadeia de processamento (mono, em tempo real)

```
microfone → gate → formant warper → pitch shifter → EQ 3 bandas → drive/robot → reverb → ganho
                                                                                          │
                     estágio neural opcional: modelo de quadro fixo (demo) OU voz RVC ONNX (0,5 s)
                                                                                          │
                                                                                        saída
```

- **Gate** (`NoiseGate`): envelope follower com threshold, attack e release configuráveis.
- **Formant independente** (`FormantWarper`): STFT de 1024 pontos, envelope espectral por cepstrum, warp no eixo de frequência reaplicado sobre a fase original — muda os formants sem mudar o pitch (`pitch +4, formant +2` = tom +4 st, formants +2 st). Bypass exato quando `formant == pitch`.
- **Pitch** (`PitchShifter`): delay-line de dois taps varispeed com crossfade em cosseno, janela de 20 ms (~10 ms de latência média ativo).
- **EQ 3 bandas** (`ToneEq`): low shelf 250 Hz, peak 2,5 kHz (Q 0,9), high shelf 6 kHz (biquads RBJ).
- **Drive/robot** (`DriveRobot`): saturação `tanh` normalizada + ring modulator de 55 Hz.
- **Reverb** (`Reverb`): estilo Freeverb (4 combs + 2 allpass, feedback 0,88); mix 0 é passthrough exato.
- **Ganho** de saída em dB. Parâmetros chegam aos callbacks por átomos (sem locks).

### Motor neural em streaming (`vc-neural` + `vc-ort`)

- Worker thread dedicado + ring buffers lock-free; o callback de áudio só empurra/puxa amostras.
- **Fallback automático para o DSP** em qualquer falha: modelo inválido, erro de inferência, fila cheia (worker lento) ou underruns persistentes — o bloco segue como saída do DSP e a UI mostra o motivo.
- Backends (`backend` no `model.json`): `auto` (DirectML GPU → ONNX Runtime CPU → tract CPU), `directml`, `ort-cpu`, `tract`. Ambiente ONNX Runtime único por processo.
- Modelo demo embutido (`models/demo/`): rede sintética 480 → 8 tanh → 480 que exercita todo o caminho — **não é conversão de voz**.

### Voz neural real — RVC ONNX (`vc-rvc`)

Pipeline (`RvcPipeline::convert`, replicando o pipeline de referência do RVC em ONNX):

```
48 kHz → 16 kHz
  ├─ ContentVec ONNX   source [1,1,n] → embed [1,F,768]   (50 fps)
  │        └─ cada quadro duplicado ×2 (nearest ×2) → phone [1,2F,768] (100 fps)
  └─ RMVPE ONNX        log-mel 128 faixas HTK [1,128,T] → saliência [1,T,360] → f0
           └─ últimos 2F quadros, transpostos por f0_up_key:
              pitch = bins grosseiros 1..255 (f0_to_coarse), pitchf = Hz
gerador ONNX: phone, phone_lengths, pitch, pitchf, ds, rnd → audio [1,1,2F*hop]
  └─ reamostra da taxa do modelo (ex.: 40 kHz) para 48 kHz, corta/estende ao tamanho da entrada
```

- **Modelos base compartilhados** (`%APPDATA%\VoiceChanger\models\_base\`): `contentvec_768.onnx` (ContentVec 768, ~378 MB) e `rmvpe.onnx` (RMVPE, ~362 MB), baixados **sob demanda** pelo app com **SHA-256 e tamanho fixados no código** (origem: `ohnoitsaninja/rvc-base-onnx` e `ozada/onnx_rvc`, ambos com licença MIT no Hugging Face; crédito aos autores originais RVC/ContentVec/RMVPE).
- **Vozes RVC** (`%APPDATA%\VoiceChanger\models\rvc\<id>\`): pasta com `rvc.json` + ONNX do gerador. Exemplo de `rvc.json`:

```json
{
  "name": "Minha voz (RVC v2 40k)",
  "description": "Modelo treinado com minha própria voz / voz consentida",
  "license": "CC-BY-4.0 ou licença do modelo",
  "consent": "voz própria, gravada e autorizada por mim",
  "sample_rate": 40000,
  "hop_length": 400,
  "content_dim": 768,
  "speaker_id": 0,
  "f0": true,
  "generator_file": "generator.onnx"
}
```

  `license` e `consent` são **obrigatórios** (validados); modelos sem declaração são recusados. **Nenhuma voz é baixada automaticamente** pelo app — só os modelos base genéricos.
- **Streaming de baixa latência**: bloco padrão de **100 ms** (configurável no app: 100/150/200/250/300/400/500/750/1000 ms) no worker do `vc-neural`, com **overlap-add e lookahead de 20 ms** (crossfade equal-power entre blocos usando amostras reais do bloco seguinte) e uma **folga de segurança de 80 ms** de silêncio antes do primeiro bloco real para absorver jitter de inferência. No DirectML, a inferência média por bloco é ~60 ms (100 ms) a ~70 ms (200 ms). O 1º bloco real é aquecido no carregamento do motor (~3 s).
- **Latência no modo mínimo** (bloco 100 ms, preset Natural / DSP neutro, DirectML): bloco 100 ms + folga 80 ms + inferência ~60 ms + buffers/dispositivo ~42 ms + callbacks ~5 ms ≈ **~286–290 ms estimados** (o lookahead de 20 ms fica ~20 ms acima do exibido). Com DSP de pitch/formant ativo, some o custo do DSP (~10–31 ms). O piso atual vem de inferência (~60 ms) + folga (80 ms) + chunk (100 ms) + buffers do dispositivo; o caminho só-DSP continua em ~0–31 ms.
- **UI**: tela inicial em 2 passos + botão grande **Ligar/Desligar**; o botão **"Latência mínima"** (bloco 100 ms + preset Natural / DSP neutro) fica dentro de "Ajustes da voz (IA)" e um aviso aparece quando o DSP atual adiciona latência.
- **Transpose**: comprovado offline — com `transpose +12`, a razão mediana de f0 saída/entrada foi **1,96** (≈ uma oitava); com `transpose 0`, **0,99**.
- **Exemplos CLI** (`crates/vc-rvc/examples/`):
  - `convert_wav` — converte um WAV offline e mostra tempos/RMS;
  - `bench_chunks` — mede ms por bloco de 0,5 s em CPU ou DirectML;
  - `probe_backend` (`vc-neural`) — compara tract / ORT CPU / DirectML no modelo demo.
- **Sonda de áudio** (`vc-audio --example probe`): `--neural` (modelo demo) ou `--rvc <pack_dir> <shared_dir> [transpose]`.

### App desktop (egui/eframe) e demais recursos

- **Tela inicial amigável (fluxo em 2 passos)**:
  1. **"Escolha como sua voz vai soar"** — abas **Efeitos de voz (rápido)** (presets em botões; ajustes avançados de DSP e "Meus presets" recolhidos) e **Voz real (IA)** (download dos modelos básicos com progresso, seletor de voz, "Ajustes da voz (IA)" com transpose/bloco/"Latência mínima" e detalhes técnicos recolhidos).
  2. **"Escolha para onde o som vai"** — **"Ouvir no meu fone ou alto-falante"** ou **"Usar como microfone no Discord, OBS ou jogos"** (com instalação guiada do VB-Cable em um clique e a instrução do `CABLE Output`).
  - **Botão grande "Ligar VoiceChanger" / "Desligar"**, que sempre ativa a saída ao ligar, e status em linguagem simples ("Voz IA ativa", "A voz IA caiu para os efeitos: …").
  - **"Avançado e diagnóstico"** (recolhido): escolha manual de dispositivo de saída, checkbox de saída, dispositivos/taxas em uso, medidores (callbacks, DSP, neural/RVC, timestamps, total estimado com inferência, pico, xruns), modelo neural de teste (demo) e atalhos/pasta de dados.
- **VB-Cable**: detecção de `CABLE Input`/`CABLE Output`, instalação guiada pelo instalador oficial da VB-Audio (pacote oficial embutido AS IS), instruções de onboarding e atribuição (www.vb-cable.com, donationware, link para doar).
- **Presets**: 9 embutidos + salvar ajuste atual com nome, sobrescrever, excluir, restaurar padrões.
- **Persistência** em `%APPDATA%\VoiceChanger\` (ou em `VOICECHANGER_DATA_DIR` se definido): `presets.json`, `settings.json` (preset, parâmetros, monitor, saída, modelo neural, voz RVC, transpose), `models/`.
- **Hotkeys globais**: `Ctrl+Alt+1…8` = presets; `Ctrl+Alt+M` = ativar/desativar saída.

### Estrutura

```
crates/
  vc-dsp/      DSP puro (gate, formant STFT, pitch, EQ, drive/robot, reverb) — 22 testes
  vc-presets/  schema JSON, presets embutidos, persistência — 8 testes
  vc-audio/    cpal (captura/saída), dispositivos, ring buffers, latência, estágio neural/RVC — 3 testes
  vc-cable/    VB-Cable: detecção, pacote oficial embutido, extração e setup elevado — 4 testes
  vc-ort/      ONNX Runtime (ort 2.0): sessões DirectML/CPU e wrapper multi-entrada/saída
  vc-neural/   ONNX em streaming, worker, fallback, demo embutido — 11 testes
  vc-rvc/      RVC ONNX: ContentVec, RMVPE (mel + decode), gerador, streaming com overlap-add, downloader — 17 testes (1 de rede ignorado)
  vc-app/      binário egui/eframe
tools/gen_demo_model.py   gerador do modelo demo neural (Python + onnx + numpy)
vendor/vb-cable/          pacote oficial VBCABLE_Driver_Pack46.zip (AS IS) + README de licença
installer/                VoiceChanger.iss, INFO-BEFORE.txt e build-installer.ps1 (Inno Setup 6)
test-assets/              artefatos locais de teste (gitignored — ~1 GB de modelos baixados)
```

## Como rodar

Requer Rust estável (testado com 1.100) e toolchain MSVC no Windows.

```powershell
# app
cargo run -p vc-app --release

# testes (unidades e integração leve; não usa os modelos grandes)
# total atual: 66 testes passando (o teste de rede é ignorado por padrão; ele foi executado com --ignored e passou)
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc

# teste de rede ignorado por padrão (baixa um arquivo pequeno do Hugging Face e valida SHA-256)
cargo test -p vc-rvc -- --ignored download_verified_live_small_file

# comparar backends no modelo demo (tract / ORT CPU / DirectML / auto)
cargo run -q -p vc-neural --example probe_backend --release

# sonda de latência (sem emitir som)
cargo run -q -p vc-audio --example probe --release
cargo run -q -p vc-audio --example probe --release -- --neural
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0

# conversão offline com RVC (exemplo; requer os modelos baixados em test-assets\rvc-test)
cargo run -q -p vc-rvc --example convert_wav --release -- --generator "test-assets\rvc-test\woman_1.onnx" --shared "test-assets\rvc-test" --input "test-assets\speech.wav" --output "test-assets\out_woman1.wav" --transpose 0 --sample-rate 40000 --hop 400

# custo por bloco de 0,5 s em cada backend
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" cpu
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" directml
```

### Usar a voz RVC pelo app

1. Abra o app, vá na aba **Voz real (IA)** (passo 1) e clique em **Baixar modelos básicos (~740 MB)** — o download é verificado por SHA-256 e gravado em `%APPDATA%\VoiceChanger\models\_base\`.
2. Coloque uma voz RVC em `%APPDATA%\VoiceChanger\models\rvc\<id>\` com `rvc.json` + o ONNX do gerador (o botão **Abrir pasta** mostra o caminho; depois clique em **Atualizar**). Use só vozes próprias/consentidas (veja a nota sobre o modelo `woman_1` abaixo).
3. Selecione a voz em **Voz**. Em **Ajustes da voz (IA)** ficam o **Tom (transpose)**, o **Bloco de processamento** (padrão 100 ms) e o botão **Latência mínima**.
4. No passo 2 escolha **Ouvir no meu fone/alto-falante** (para testar) ou **Usar como microfone…** e clique no botão verde **Ligar VoiceChanger** (~5–8 s para carregar e aquecer o RVC na primeira vez). O app mostra "✓ Voz IA ativa" com as estatísticas; se algo falhar, mostra "A voz IA caiu para os efeitos: …" e o áudio segue com os efeitos de voz.
5. Para usar em call/jogo, escolha a opção de microfone virtual (VB-Cable) como descrito abaixo.

### Usar como microfone virtual (ex.: Discord)

1. Na seção **Microfone virtual (VB-Cable)**, clique em **Instalar VB-Cable** (se ainda não tiver) e conclua o instalador oficial da VB-Audio; reinicie o PC se os endpoints não aparecerem.
2. Clique em **Usar VB-Cable como saída** (o app seleciona `CABLE Input` e inicia o motor).
3. No Discord: Configurações → Voz e vídeo → Dispositivo de entrada → `CABLE Output (VB-Audio Virtual Cable)`.
4. Escolha o preset e/ou a voz RVC. Se a inferência falhar ou não acompanhar o tempo real, o app cai para o DSP automaticamente e mostra o motivo.

### Problemas comuns

- **"Fiquei sem som depois de instalar o VB-Cable"**: o instalador da VB-Audio costuma mudar a **saída padrão do Windows para o `CABLE Input`** (e a entrada para o `CABLE Output`). Aí o som do sistema vai para o cabo virtual e não sai em lugar nenhum. Solução: Configurações de Som → escolha seus alto-falantes/fones como **saída padrão** e o microfone real como **entrada padrão** (ou `Win+R` → `mmsys.cpl` → aba Reprodução/Gravação → "Definir como padrão"), e **reinicie o PC** para finalizar a instalação do driver. O app agora se protege disso: o botão "Ouvir no meu fone" escolhe um alto-falante/fone de verdade se o padrão do Windows for o `CABLE Input`, mostra "Vai tocar em: …" e o motor nunca captura o `CABLE Output`.
- **"erro na captura de áudio: A buffer underrun or overrun occurred"**: é um `ErrorKind::Xrun` do cpal — um engasgo transitório de buffer (comum no arranque de microfones USB), não uma falha do motor. O stream continua rodando; o app agora **conta como "engasgos do dispositivo"** em "Avançado e diagnóstico" em vez de mostrar erro fatal.
- **Voz IA áspera ou com cortes**: aumente o **Bloco de processamento** em "Ajustes da voz (IA)" (150–200 ms); veja se aparece fallback/underrun no status.

### Gerar o instalador (Inno Setup 6)

O instalador do app (que apenas copia `voicechanger.exe`, o pacote oficial do VB-CABLE e a atribuição; **não instala driver nem baixa modelos**) é gerado com:

```powershell
winget install --id JRSoftware.InnoSetup -e   # se ainda não tiver o Inno Setup 6
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

Saída em `dist\VoiceChanger-Setup-0.5.0.exe`. O `iscc.exe` não estava instalado na máquina de desenvolvimento, então o `.iss` ainda não foi compilado/testado aqui.

## Medições na máquina de desenvolvimento (AMD Ryzen + Radeon RX 7600, 32 GB)

### DSP + saída HDMI (Fases 1–2)

Sonda com `pitch +4 st`, `formant +2 st`, EQ, drive 6 dB, reverb 0,15; microfone USB PnP 48 kHz/2ch/F32; saída `2 - LG ULTRAGEAR (AMD High Definition Audio Device)`:

```
DSP estimado: 31.31 ms
t=0.5s  callbacks=8.76 ms  disp.entrada=10.04 ms  disp.saída=31.75 ms  total≈81.86 ms  xruns=0
Latência mediana dos callbacks: 8.99 ms
```

- DSP = 31,3 ms com pitch e formant independentes ativos (10 ms do pitch + 21,3 ms do warper); saída HDMI reporta ~32 ms de buffer WASAPI compartilhado. Timestamps de dispositivo são estimativa; o total não inclui ADC/DAC nem propagação.

### Modelo demo neural (Fase 3/4)

- tract CPU: 0,020 ms/quadro na sonda de áudio (301 quadros em 3 s, 0 underruns, total ~79–82 ms).
- `probe_backend` no modelo demo (200 iterações): tract **0,251 ms/quadro**; ORT CPU **0,040 ms/quadro**; DirectML **0,235 ms/quadro**; `auto` → DirectML. Nesse modelo minúsculo o DirectML perde para o ORT CPU (overhead de dispatch); a vantagem aparece em modelos grandes como o RVC.
- Sonda `--neural` em release (DirectML): 301 quadros em 3 s, 0,583 ms/quadro, 0 underruns, 0 xruns, total ~79,1 ms.

### RVC real — conversão offline (`convert_wav`, DirectML)

Fala sintetizada por TTS (voz Microsoft David, 48 kHz) de **6,12 s** convertida para o modelo de teste `woman_1.onnx` (RVC v2 **40 kHz**, hop 400; ContentVec 768 + RMVPE):

```
pipeline carregado em 3.32 s — backend do gerador: DirectML (GPU)
convertido em 5.16 s (0.84x tempo real) — 293976 amostras a 48000 Hz
RMS entrada 0.0716 / saída 0.0599 | pico saída 0.705 | NaN/inf: 0
```

- Análise do WAV convertido (mesmo comprimento, 293 976 amostras): **correlação de envelope 0,89** na região ativa (fala alinhada, não é ruído); **f0 mediano 93,3 Hz → 92,8 Hz (razão 0,99)** — pitch preservado; **centroide espectral 1655 Hz → 4010 Hz** — timbre mudou de forma clara.
- Com `--transpose 12`: razão mediana de f0 saída/entrada **1,96** (≈ +1 oitava), sem NaN, pico 0,853.
- Em execuções seguintes (DirectML já aquecido/relógios altos), o mesmo clipe converteu em **2,30 s (0,37× tempo real)**.

### RVC real — streaming em tempo real

`bench_chunks` (bloco de 0,5 s a 48 kHz, 5 iterações):

```
CPU      : bloco 0 = 295 ms; blocos 1..4 = 286/310/289/291 ms   (média 294 ms)
DirectML : bloco 0 = 3336 ms (aquecimento/compilação de kernels)
           blocos 1..4 = 180/172/180/173 ms                     (média 176 ms)
```

→ DirectML é ~1,7× mais rápido no regime estável, mas tem ~3,3 s de aquecimento no 1º bloco; por isso o `spawn_rvc_stream` **aquece o pipeline no carregamento** antes de iniciar o worker (o fallback por underrun de startup disparava sem isso).

**Overlap-add:** cada janela do processador tem `C + 20 ms` (carry do bloco anterior + bloco atual), e a saída de cada chamada é `blend(equal-power da cauda do bloco anterior com o início do bloco atual, 20 ms) + corpo do bloco atual`. O teste `equal_power_fade_curves_are_complementary` cobre as curvas de fade.

**Custo por bloco com `vc-rvc` otimizado** (`bench_chunks`, DirectML, média estável de 5 blocos):

```
bloco 100 ms: 66 ms/bloco  (último bloco: contentvec 17 | mel 3 | rmvpe 20 | gerador 57 | resamples 0,7 ms)  folga ~34 ms
bloco 200 ms: 68 ms/bloco  (último bloco: contentvec 16 | mel 1 | rmvpe 12 | gerador 43 | resamples 0,4 ms)  folga ~132 ms
```

Distribuição de jitter em 25 blocos (mediana / máx, `vc-rvc` antes da otimização de dev, ~15 ms de folga extra no número): 100 ms → 84/123 ms; 150 ms → 101/138 ms; 200 ms → 118/133 ms. Ou seja, **100 ms tem folga média de ~34–40 ms** (sustentou 4 execuções de sonda sem underrun), **150/200 ms são mais conservadores**.

**Sonda `--rvc` — modo de latência mínima (bloco 100 ms, DSP neutro, DirectML, monitor desligado) — 3 execuções consecutivas:**

```
Neural  : Teste — woman_1 (RVC v2 40k) [DirectML (GPU)]
Neural stats: frames=29 inferência_média=60.5 ms / 58.1 ms / 63.9 ms  fallback=não  underruns=0  erro=None
Latência total estimada (callbacks + DSP + bloco/folga neural + inferência + buffers dos dispositivos):
  290 ms / 286 ms / 286 ms   (callbacks ~4,6–5,0 ms; DSP 0 ms; bloco+folga 180 ms; inferência ~60 ms; disp. ~10 + ~32 ms)
```

**Outros blocos testados na mesma sonda (DSP neutro, DirectML):**

```
bloco 150 ms: frames=19  inferência 65,6 ms  fallback=não underruns=0  total estimado ~335 ms
bloco 200 ms: frames=14  inferência 69,6 ms  fallback=não underruns=0  total estimado ~402 ms
bloco 500 ms: frames=5   inferência ~130–170 ms  fallback=não underruns=0  total estimado ~660–790 ms
```

- **Modo mínimo**: ~286–290 ms estimados com **0 underruns, 0 xruns, fallback=não** em 3 execuções seguidas (29 blocos convertidos em 3 s). O total inclui ~42 ms de buffers/dispositivo (HDMI ~32 ms + entrada ~10 ms); com saída analógica/fone tende a ser menor. Não inclui os 20 ms de lookahead (~20 ms acima do exibido) nem os buffers de hardware além dos timestamps.
- **Custo do DSP**: com preset de pitch/formant ativo, some ~31 ms de DSP (o botão **Latência mínima** aplica o preset Natural para zerar isso; um aviso aparece na seção quando o DSP atual adiciona latência).
- **Folga de segurança**: com o overlap-add mas sem cushion, uma execução teve **1 underrun de 480 amostras (~10 ms)** porque o buffer de saída ficava com folga zero entre blocos (qualquer jitter de inferência maior que o do 1º bloco causa underrun). A folga de 80 ms antes do primeiro bloco resolveu: todas as execuções seguintes ficaram com 0 underruns.
- O `--rvc` sem aquecimento falhou como esperado (1,7 s/bloco no 1º uso → fallback automático para DSP em ~3 s, que é o comportamento desejado do fallback).

## Limitações conhecidas

- **RVC em tempo real é MVP**: no modo de latência mínima (bloco 100 ms, preset Natural, DirectML) o total estimado é **~286–290 ms** (piso atual: 100 ms de bloco + 80 ms de folga + ~60 ms de inferência + ~42 ms de buffers/dispositivo + 20 ms de lookahead). É adequado para calls; para jogos competitivos, o caminho só-DSP (~0–31 ms) continua sendo o de menor latência. O bloco de 100 ms tem pouco contexto (janela de 120 ms) e a qualidade da voz nesse modo **não foi avaliada de ouvido** — se soar áspera/instável, aumente o bloco (150–500 ms) no seletor; o modo 500 ms tinha ~0,66 s de total estimado.
- **RVC — formato suportado**: apenas geradores RVC v2 com `f0` verdadeiro, `content_dim = 768`, taxa de saída múltipla de 100 Hz × hop (`hop_length = sample_rate/100`) e a assinatura ONNX `phone, phone_lengths, pitch, pitchf, ds, rnd → audio`. Modelos v1 (256), sem pitch (nono) e com outros nomes de entrada não são aceitos. **Sem FAISS retrieval index** (o timbre vem só do gerador). Sem fp16. Reamostragem linear (não mastering-grade). O modelo é carregado inteiro (3 sessões ONNX, ~1,1 GB de pesos; ~2 GB de RAM no total).
- **Qualidade do RVC não foi avaliada de ouvido**: validei com métricas (envelope, f0, centroide, duração) num TTS sintético, não com escuta humana nem com voz real. Escute `test-assets\out_woman1.wav` / `out_woman1_up12.wav` para julgar.
- **Voz de teste**: `woman_1.onnx` veio de `ozada/onnx_rvc` (repositório com licença MIT, mas a origem/consentimento da voz não é verificada) — usar apenas para testes locais; não é baixada nem embutida pelo app. O app só baixa os modelos base (ContentVec/RMVPE, repositórios com licença MIT); vozes precisam ser fornecidas pelo usuário com `license`/`consent` declarados.
- **Modelo demo neural**: filtro sintético, não é conversão de voz.
- **Qualidade DSP**: formant warper é PoC (pode soar levemente metálico em shifts grandes); pitch shifter delay-line tem artefatos em shifts grandes; reverb mono com decay fixo; processamento mono.
- **VB-Cable**: instalação real do driver não foi exercitada na máquina de desenvolvimento (exigiria UAC, driver e reboot); testados extração do pacote oficial, SHA-256, detecção com os nomes esperados e o app rodando sem VB-Cable.
- **Instalador do app**: script Inno Setup pronto, mas `iscc.exe` não estava instalado; não gerado/testado ainda.
- **Sem ícone de bandeja**: hotkeys funcionam com a janela minimizada, mas fechar a janela encerra o app.
- Entrada e saída em dispositivos diferentes podem derivar (clocks distintos). Testado apenas no Windows 11.

## Roadmap

- **Fase 0 (feito)**: PoC de áudio, UI, primeiros presets, medição de latência.
- **Fase 1 (feito)**: formant independente, EQ, drive/robot, reverb, presets em disco, hotkeys globais, config persistente, latência detalhada.
- **Fase 2 (feito)**: VB-Cable embutido AS IS, detecção, instalação guiada, roteamento para `CABLE Input`, onboarding do `CABLE Output`, instalador Inno Setup (script).
- **Fase 3 (feito)**: motor neural ONNX em streaming com worker e fallback automático, manifesto com licença/consentimento, demo embutido.
- **Fase 4 (MVP feito)**: backend ONNX Runtime + DirectML, pipeline RVC ONNX completo (ContentVec + RMVPE + gerador), streaming em blocos de 0,5 s com fallback automático, downloader dos modelos base com SHA-256, UI de vozes/transpose/status, exemplos offline e de benchmark.
- **Próximos passos**: paralelizar ContentVec e RMVPE por bloco (~15 ms de ganho), folga adaptativa e blocos <100 ms com modelo causal/streaming para atacar o piso de ~0,29 s; catálogo curado de vozes com licença/consentimento claros (download opcional pelo app); fp16/DirectML e cache de sessões; bandeja do sistema; gerar/validar o instalador; assinatura do app.

### Sobre um driver de microfone próprio

Não há assinatura gratuita de driver kernel novo no Windows (a atestação da Microsoft é grátis, mas exige certificado EV). Um driver próprio aberto derivado do sample **SysVAD** da Microsoft (MS-PL) fica como opção futura, caso haja financiamento para o certificado ou um driver aberto assinado (ex.: `hostmic`, ainda experimental).

## VB-Cable: o que está embutido e por quê

- `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` — pacote oficial da VB-Audio (origem https://vb-audio.com/Cable/), **sem modificação**, SHA-256 `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90` (verificado por teste). O binário embute esses bytes via `include_bytes!`.
- O EULA dentro do pacote permite copiar/difundir AS IS com atribuição, mas condiciona integrar o pacote em outro procedimento de instalação a acordo do autor; a página de licenciamento da VB-Audio permite distribuição AS IS junto com outro app e fala em instalação silenciosa embutida no modelo donationware. Seguimos o caminho conservador: pacote intacto, instalação iniciada pelo usuário e **setup oficial com a janela dele** (sem modo silencioso), com atribuição (www.vb-cable.com, donationware) e link de doação no app, no instalador e no README.
- Em ambiente profissional, o distribuidor deve comprar licenças em volume com a VB-Audio. VB-CABLE A+B e C+D não podem ser embutidos.

## Créditos e licenças de terceiros

- [VB-Cable](https://vb-audio.com/Cable/) — VB-Audio Software, donationware. Pacote oficial AS IS em `vendor/vb-cable/`; origem www.vb-cable.com; doe em https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
- **RVC / ContentVec / RMVPE / HuBERT**: RVC-Project (MIT), ContentVec (MIT), RMVPE (MIT), HuBERT/fairseq (MIT). Pesos ONNX usados nos testes/downloader: `ohnoitsaninja/rvc-base-onnx` e `ozada/onnx_rvc` (licença MIT declarada no Hugging Face), com crédito aos autores originais. O modelo de voz `woman_1.onnx` é apenas artefato de teste local.
- [cpal](https://github.com/RustAudio/cpal), [ringbuf](https://github.com/agerasev/ringbuf), [rustfft](https://github.com/ejmahler/RustFFT), [egui/eframe](https://github.com/emilk/egui), [global-hotkey](https://github.com/tauri-apps/global-hotkey), [zip-rs](https://github.com/zip-rs/zip2), [sha2](https://github.com/RustCrypto/hashes), [windows-sys](https://github.com/microsoft/windows-rs), [tract](https://github.com/sonos/tract), [ndarray](https://github.com/rust-ndarray/ndarray), [ort / ONNX Runtime](https://github.com/pykeio/ort) (MIT; ONNX Runtime © Microsoft, MIT), [ureq](https://github.com/algesten/ureq), [hound](https://github.com/ruuda/hound) — bibliotecas open source usadas pelo projeto.
- Modelo demo neural: gerado pelo próprio projeto (`tools/gen_demo_model.py`), licença MIT.

## Licença

O código próprio deste repositório é distribuído sob a **licença MIT** — veja o arquivo [`LICENSE`](LICENSE) (Copyright © 2026 CowJuice69).

Arquivos e modelos de terceiros mantêm suas próprias licenças: o pacote oficial do VB-CABLE é donationware da VB-Audio (distribuído AS IS; veja `vendor/vb-cable/README.md`), os modelos ONNX baixados sob demanda (ContentVec, RMVPE) e o modelo de teste `woman_1.onnx` seguem as licenças de suas origens, e o modelo demo embutido é MIT (gerado pelo projeto). O uso de modelos de voz exige licença e consentimento declarados no `rvc.json`.
