<div align="center">

# 🎙️ VoiceChanger

### Mude sua voz em chamadas, jogos e gravações — grátis, aberto e 100% no seu PC

[![Licença: MIT](https://img.shields.io/badge/licen%C3%A7a-MIT-38d886?style=for-the-badge)](LICENSE)
[![Versão](https://img.shields.io/badge/vers%C3%A3o-0.6.0--beta.1-38d886?style=for-the-badge)](https://github.com/CowJuice69/VoiceChanger/releases)
[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-2f81f7?style=for-the-badge&logo=windows11&logoColor=white)](#)
[![Sem conta, sem nuvem](https://img.shields.io/badge/sem%20conta%20%C2%B7%20sem%20nuvem-100%25%20local-2f81f7?style=for-the-badge)](#)

<img src="docs/screenshots/tela-inicial.png" alt="Tela inicial do VoiceChanger" width="540">

*Tela inicial: escolha a voz, escolha para onde o som vai e clique em **Ligar VoiceChanger**.*

</div>

---

## ✨ O que é?

O **VoiceChanger** transforma o som do seu microfone em outra voz, em tempo real, no seu próprio computador. Foi feito para ser simples: você **escolhe como quer soar**, **escolhe para onde o som vai** e clica em **um botão**. Sem cadastro, sem assinatura e sem enviar nada para a internet.

Funciona de dois jeitos (dá para usar os dois juntos):

- 🎭 **Efeitos de voz (rápido, sem delay perceptível)** — Robô, Monstro, Chipmunk, Caverna, Rádio, Megafone… mudam seu timbre na hora, direto na saída de áudio. Roda em qualquer PC.
- 🤖 **Voz real com IA** — um modelo de voz neural (RVC) tenta fazer você soar como outra pessoa. Precisa de um tempinho maior de atraso (~0,6 s no modo padrão, ~0,3 s no modo "Latência mínima") e é mais natural com uma placa de vídeo (usa DirectML automaticamente; sem GPU, roda na CPU).

O áudio processado pode ir para o seu **fone/alto-falante** (para você se ouvir) ou para um **microfone virtual** que o Discord, OBS e os jogos enxergam como um microfone de verdade.

## 😍 Por que usar

- **Grátis e de código aberto** (licença MIT) — sem conta, sem nuvem, sem marca d'água, sem limite de uso.
- **Simples de verdade** — tela em 2 passos, um botão grande e nada de configurar servidor.
- **Privacidade total** — o som nunca sai do seu PC; o app só usa a internet para baixar os modelos básicos de IA (e você decide quando).
- **Efeitos sem atraso** — a maior parte dos voice changers só faz efeitos; aqui eles são a base leve e rápida.
- **IA em tempo real** — pipeline RVC (ContentVec + RMVPE + gerador) em ONNX Runtime/DirectML, com **alinhamento SOLA** e contexto à esquerda para as emendas soarem melhores; se a IA não acompanhar, o app cai sozinho para os efeitos.
- **Funciona com qualquer app** — Discord, OBS, jogos ou qualquer programa que aceite um microfone: use o microfone virtual (VB-Cable, grátis).

## ⚠️ Importante: o VB-Cable é necessário para usar como microfone

Para o VoiceChanger aparecer como **microfone** no Discord, OBS ou jogos, é preciso instalar o **VB-Cable** — um "cabo de áudio virtual" gratuito (donationware da VB-Audio). O app já traz o pacote oficial embutido e cuida da instalação para você:

1. Na tela inicial, **Passo 2**, abaixo do cartão **"Usar como microfone no Discord, OBS ou jogos"**, clique em **Instalar microfone virtual (VB-Cable)**.
2. Conclua a janela do instalador oficial da VB-Audio (aceite o administrador). **Reinicie o PC** se o `CABLE Output` não aparecer depois.
3. Pronto: o cabeçalho passa a mostrar **"✓ VB-Cable instalado"** e o cartão de microfone fica selecionável.

**Sem o VB-Cable**, o app continua funcionando normalmente em **"Ouvir no meu fone ou alto-falante"** (efeitos e IA), mas avisa no cabeçalho (**"⚠ VB-Cable não instalado"**) e deixa o cartão de microfone desabilitado com o aviso **"⚠ Requer o VB-Cable (grátis)"**. O executável é portátil e não instala drivers sozinho — a instalação do VB-Cable é sempre iniciada por você, dentro do app.

## 🚀 Comece em 3 passos

1. **Baixe e abra.** Pegue o executável portátil na página de [**Releases**](https://github.com/CowJuice69/VoiceChanger/releases) (`VoiceChanger-0.6.0-beta.1-windows-x64.exe`, ~65 MB, Windows 10/11 x64) e dê dois cliques. Não precisa instalar nada. Se o Windows (SmartScreen) avisar que o app não tem assinatura digital, clique em **"Mais informações" → "Executar assim mesmo"** — o código é aberto.
2. **Escolha como sua voz vai soar.** Na aba **Efeitos de voz**, clique em um preset e experimente. Para IA, vá em **Voz real (IA)**, baixe os modelos básicos uma vez (~740 MB) e escolha uma voz instalada (veja [como adicionar vozes de IA](#-usar-vozes-de-ia-rvc)).
3. **Escolha para onde o som vai e ligue.** Selecione **"Ouvir no meu fone ou alto-falante"** (para testar) ou **"Usar como microfone no Discord, OBS ou jogos"** e clique no botão verde **Ligar VoiceChanger**.

> 🎤 **Para usar no Discord/OBS/jogo:** instale o VB-Cable pelo app (botão no passo 2), depois escolha `CABLE Output (VB-Audio Virtual Cable)` como **microfone** nas configurações de voz do app. Desative "Ajustes de voz"/redução de ruído para ouvir o efeito puro.

<div align="center">

| Tela inicial | Voz IA rodando |
|---|---|
| ![Tela inicial](docs/screenshots/tela-inicial.png) | ![Voz IA ativa](docs/screenshots/voz-ia-ativa.png) |

</div>

## ❓ Perguntas frequentes

- **Preciso de internet para usar?** Só para baixar os modelos básicos de IA uma vez (ou o instalador do VB-Cable, se precisar). Depois de baixados, os efeitos e a IA rodam offline. O pacote do VB-Cable já vem dentro do executável — não é baixado nada dele.
- **Preciso de uma placa de vídeo potente?** Não. Os efeitos rodam em qualquer PC. A IA fica mais rápida com GPU (DirectML automático) e também funciona na CPU.
- **Por que a voz de IA tem ~0,6 s de atraso?** O RVC precisa de contexto (300 ms) para manter a voz estável e coerente entre blocos. Para menos atraso, use o modo **"Latência mínima"** (~0,3 s) ou os efeitos de voz (quase sem atraso). Para jogos competitivos, prefira os efeitos.
- **A voz de IA ainda soa estranha?** A IA está em beta e foi avaliada com métricas objetivas, ainda não com escuta humana extensa. O modo padrão (300 ms, com contexto) soa bem melhor que o modo turbo (100 ms). Vozes de melhor qualidade e mais dados de treino ajudam bastante.
- **Onde coloco minhas vozes de IA?** Em `%APPDATA%\VoiceChanger\models\rvc\<nome-da-voz>\` com `rvc.json` + o arquivo `.onnx` do gerador. O seletor de voz tem os botões **Abrir pasta** e **Atualizar**. Veja [Usar vozes de IA (RVC)](#-usar-vozes-de-ia-rvc).
- **Onde ficam minhas configurações?** Em `%APPDATA%\VoiceChanger\` (`settings.json`, `presets.json`, `models\`). Nada é enviado para servidores.
- **Posso usar qualquer voz?** Use apenas a sua própria voz ou vozes com autorização. O app nunca baixa vozes e exige `license` e `consent` no `rvc.json`.
- **O app é assinado?** Ainda não — por isso o Windows pode mostrar um aviso na primeira vez. O código é aberto (MIT) e você pode conferir ou compilar você mesmo.
- **Funciona no Windows 10?** Sim, Windows 10/11 x64. Testado no Windows 11.

## 🛠️ Problemas comuns

- **Fiquei sem som depois de instalar o VB-Cable.** O instalador da VB-Audio costuma mudar a **saída padrão do Windows para o `CABLE Input`** (e a entrada para o `CABLE Output`), então o som do sistema vai para o cabo virtual e não sai em lugar nenhum. Solução: Configurações de Som → escolha seus alto-falantes/fones como **saída padrão** e o microfone real como **entrada padrão** (ou `Win+R` → `mmsys.cpl` → aba Reprodução/Gravação → "Definir como padrão") e **reinicie o PC**. O app se protege disso: "Ouvir no meu fone" escolhe um alto-falante/fone de verdade se o padrão do Windows for o `CABLE Input` e o motor nunca captura o `CABLE Output`.
- **O Discord/OBS não lista o `CABLE Output`.** Reinicie o PC para concluir a instalação do VB-Cable e confira se o cabeçalho do app mostra **"✓ VB-Cable instalado"**.
- **Apareceu "erro na captura de áudio: A buffer underrun or overrun occurred".** É um engasgo transitório do buffer (comum ao abrir microfones USB), não uma falha do motor. O app continua rodando e conta isso como "engasgos do dispositivo" em "Avançado e diagnóstico".
- **A voz IA soa áspera, picotada ou com cortes.** Use o bloco padrão **300 ms (recomendado)** (300 ms de contexto à esquerda + alinhamento SOLA + crossfade de 40 ms); se ficar pior, teste 400–500 ms. O modo **100 ms (mínima)** é turbo (sem contexto) e prioriza latência. Veja no status se aparece fallback/underrun.
- **A voz IA caiu para os efeitos.** O app mostra o motivo na faixa âmbar do passo 1 — normalmente é GPU ocupada (jogo pesado) ou modelo lento demais. Feche outros apps que usem a GPU ou tente um bloco maior.
- **O Windows avisou que o app é desconhecido.** O executável não tem assinatura de código (custa caro e este é um projeto aberto). Clique em "Mais informações" → "Executar assim mesmo" ou compile você mesmo.

## 🤖 Usar vozes de IA (RVC)

1. Abra o app, vá na aba **Voz real (IA)** (passo 1) e clique em **Baixar modelos básicos (~740 MB)** — o download é verificado por SHA-256 e gravado em `%APPDATA%\VoiceChanger\models\_base\`.
2. Coloque uma voz RVC em `%APPDATA%\VoiceChanger\models\rvc\<id>\` com `rvc.json` + o `.onnx` do gerador (o seletor de voz tem os botões **Abrir pasta** e **Atualizar**). Use só vozes próprias/consentidas.
3. No cartão da voz, ajuste o **Tom (transpose)**, o **Bloco de processamento** (padrão **300 ms — recomendado**; **100 ms — mínima** é o turbo) e, se quiser, o botão **Latência mínima**.
4. No passo 2 escolha **Ouvir no meu fone/alto-falante** (para testar) ou **Usar como microfone…** e clique no botão verde **Ligar VoiceChanger** (~5–8 s para carregar e aquecer o RVC na primeira vez). O app mostra **"✓ Voz IA ativa (DirectML (GPU))"** com as estatísticas; se algo falhar, mostra **"A voz IA caiu para os efeitos: …"** e o áudio segue com os efeitos de voz.

Exemplo de `rvc.json` (os campos `license` e `consent` são obrigatórios):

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

> 🔒 **Nenhuma voz é baixada ou embutida pelo app.** Só os modelos base genéricos (ContentVec e RMVPE, licença MIT) são baixados — e somente quando você pede. Vozes RVC precisam ser fornecidas por você, com licença e consentimento declarados. O modelo de teste `woman_1.onnx` (de `ozada/onnx_rvc`, origem da voz não verificada) é usado apenas em testes locais; não faz parte do repositório nem do release.

## 🧩 O que tem dentro (para curiosos)

- **App desktop** em Rust + egui/eframe: janela 820×944, tema escuro, cartões, abas, seletor de voz, botões grandes; atalhos globais `Ctrl+Alt+1…8` (presets) e `Ctrl+Alt+M` (ligar/desligar saída).
- **Efeitos (DSP puro):** gate, formant warper, pitch shifter, EQ 3 bandas, drive/robot, reverb, ganho — 9 presets embutidos + seus próprios presets salvos.
- **IA (RVC ONNX):** ContentVec + RMVPE + gerador RVC v2, em blocos com contexto à esquerda (300 ms), lookahead de 20–40 ms, busca de alinhamento SOLA (10 ms) e crossfade por correlação; backends DirectML → ONNX Runtime CPU → tract CPU, com fallback automático.
- **VB-Cable:** pacote oficial da VB-Audio embutido AS IS, detecção dos endpoints (inclusive `CABLE In/Out 16ch`) e instalação guiada com a janela oficial.
- **Tudo local:** modelos em `%APPDATA%\VoiceChanger\`; download dos modelos base com tamanho e SHA-256 fixados no código.

---

# 📚 Documentação técnica

> **Status: Fase 4 — pré-lançamento v0.6.0-beta.1 — MVP com RVC ONNX em tempo real e novo visual** — DSP completo, presets persistentes, hotkeys globais, microfone virtual via VB-Cable, motor neural ONNX em streaming com **ONNX Runtime + DirectML** e **voz neural real via RVC** (ContentVec + RMVPE + gerador RVC v2) com **contexto à esquerda (300 ms), alinhamento SOLA e overlap-add**, **bloco padrão de 300 ms** (modo qualidade, ~0,6 s) e botão **"Latência mínima"** (100 ms + DSP neutro, modo turbo, ~0,29 s), com fallback automático para o DSP. Interface redesenhada em cartões (tema escuro, abas com selos, seletor de voz, cartões de saída e botão principal em gradiente).

## Funcionalidades por dentro

### Cadeia de processamento (mono, em tempo real)

```
microfone → gate → formant warper → pitch shifter → EQ 3 bandas → drive/robot → reverb → ganho
                                                                                          │
                     estágio neural opcional: modelo de quadro fixo (demo) OU voz RVC ONNX (bloco padrão de 300 ms)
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
- **Vozes RVC** (`%APPDATA%\VoiceChanger\models\rvc\<id>\`): pasta com `rvc.json` + ONNX do gerador. `license` e `consent` são **obrigatórios** (validados); modelos sem declaração são recusados. **Nenhuma voz é baixada automaticamente** pelo app — só os modelos base genéricos.
- **Streaming com contexto, SOLA e bloco padrão de 300 ms**: bloco configurável no app (100/150/200/250/300/400/500/750/1000 ms) no worker do `vc-neural`. Cada bloco é convertido com **contexto à esquerda** (até 300 ms do áudio anterior, descartado na saída — não custa latência), **lookahead de 20–40 ms** (`bloco/8` limitado a 20–40 ms) e uma busca **SOLA** de até 10 ms pelo melhor alinhamento de fase antes do crossfade. O crossfade usa pesos que dependem da correlação medida entre os dois blocos na região de overlap (equal-gain quando alinhados, equal-power quando não), evitando tanto o "degrau" de amplitude quanto o cancelamento fora de fase. Blocos abaixo de 150 ms rodam em **modo turbo**: sem contexto, sem SOLA e com lookahead de 20 ms (o mínimo). As janelas são sempre múltiplas de 20 ms (o período de quadro do RVC: 100 fps = 2 × 50 fps do ContentVec), então o plano de quadros cobre a janela exata e o fim do buffer convertido não recebe zeros que cairiam na cauda do crossfade. Uma **folga de segurança de 80 ms** de silêncio antes do primeiro bloco real absorve jitter de inferência. O 1º bloco real é aquecido no carregamento do motor (~3 s).

  | Bloco | Lookahead | Contexto | Janela RVC | SOLA |
  |------:|----------:|---------:|-----------:|:----:|
  | 100 ms (turbo) | 20 ms | 0 ms | 120 ms | não |
  | 150 ms | 20 ms | 290 ms | 460 ms | 10 ms |
  | 200 ms | 30 ms | 290 ms | 520 ms | 10 ms |
  | 250 ms | 30 ms | 300 ms | 580 ms | 10 ms |
  | **300 ms (padrão)** | 40 ms | 300 ms | 640 ms | 10 ms |
  | 400 ms | 40 ms | 300 ms | 740 ms | 10 ms |
  | 500 ms | 40 ms | 300 ms | 840 ms | 10 ms |
  | 750 ms | 40 ms | 290 ms | 1080 ms | 10 ms |
  | 1000 ms | 40 ms | 300 ms | 1340 ms | 10 ms |

- **Latência medida** (`probe --rvc`, DirectML, preset Natural / DSP neutro, saída HDMI ~32 ms + entrada ~10 ms, 3 s, 0 fallbacks/underruns): **bloco 300 ms (padrão, qualidade) ≈ 0,56–0,57 s** (bloco 300 + folga 80 + lookahead 40 + inferência ~90–97 ms + callbacks ~3,7 + buffers/dispositivo ~42 ms; + até 10 ms de SOLA → ~0,6 s na prática); **bloco 100 ms (turbo, "Latência mínima") ≈ 0,29 s** (100 + 80 + 20 + ~48 ms de inferência + ~8,6 ms de callbacks + ~32 ms de saída). Com DSP de pitch/formant ativo, some o custo do DSP (~10–31 ms). O caminho só-DSP continua em ~0–31 ms. Detalhes nas [medições](#rvc-real--streaming-em-tempo-real-modo-qualidade--turbo).
- **Transpose**: comprovado offline — com `transpose +12`, a razão mediana de f0 saída/entrada foi **1,96** (≈ uma oitava); com `transpose 0`, **0,99**.
- **Exemplos CLI** (`crates/vc-rvc/examples/`):
  - `convert_wav` — converte um WAV offline e mostra tempos/RMS;
  - `bench_chunks` — mede ms por janela convertida (padrão 0,5 s; aceita a janela em ms) em CPU ou DirectML;
  - `compare_stream` — converte o mesmo WAV inteiro, em blocos no modo antigo, só com contexto e com o modo novo (contexto + SOLA), salva os 4 WAVs e mede a distância espectral contra o inteiro no corpo e nas emendas;
  - `probe_backend` (`vc-neural`) — compara tract / ORT CPU / DirectML no modelo demo.
- **Sonda de áudio** (`vc-audio --example probe`): `--neural` (modelo demo) ou `--rvc <pack_dir> <shared_dir> [transpose_st] [chunk_ms]`.

### App desktop (egui/eframe) e demais recursos

- **Tela inicial amigável (fluxo em 2 passos, redesenho 2026-12)** — janela 820×944, tema escuro (Segoe UI/Segoe UI Semibold do Windows), cartões arredondados, tudo desenhado com `egui::Painter` em `vc-app/src/ui_kit.rs` (sem imagens externas):
  - **Cabeçalho**: logotipo com barras de áudio, nome + tagline, pílulas **"● Desligado/Ligado"** e **"✓ VB-Cable instalado"** (ou **"⚠ VB-Cable não instalado"** em âmbar).
  - **Passo 1 "Escolha como sua voz vai soar"**: abas segmentadas com selo (`Efeitos de voz · rápido` | `Voz real (IA) · ~0,6 s`, aba ativa com sublinhado verde). Em Efeitos: presets em chips, ajustes avançados e "Meus presets" recolhidos. Em Voz real (IA): cartão do seletor de voz (avatar com inicial, nome + selo `IA`, metadados `RVC v2 · 40 kHz · licença … · consentimento declarado`; clique abre a lista de vozes + "Abrir pasta"/"Atualizar" inline), **Tom (transpose)** com slider e pill de valor, **Bloco de processamento** (campo que abre os blocos inline, `300 ms (recomendado)`), dica de contexto + SOLA ao lado do botão **"⚡ Latência mínima"**, faixa de status da IA (verde "✓ Voz IA ativa (DirectML (GPU))" com blocos/inferência/falhas, ou âmbar de fallback) e "Detalhes técnicos do modelo" recolhido.
  - **Passo 2 "Escolha para onde o som vai"**: dois cartões-rádio com ícones (fone/microfone) — **"Ouvir no meu fone ou alto-falante"** (mostra o destino real: escolha explícita, padrão do Windows ou o primeiro alto-falante de verdade quando o padrão é o `CABLE Input`; nunca o cabo virtual) e **"Usar como microfone no Discord, OBS ou jogos"** (mostra "✓ VB-Cable instalado" ou, se faltar, o cartão desabilitado com "⚠ Requer o VB-Cable (grátis)" e o painel âmbar "Para usar como microfone, instale o VB-Cable (grátis) — é obrigatório" com o botão de instalação guiada). Selecionar microfone virtual exibe a faixa verde "Microfone virtual pronto" com o passo a passo do `CABLE Output`.
  - **Botão principal** em gradiente verde (ou vermelho "Desligar VoiceChanger" quando ligado) com ícone de power, e linha de status embaixo: "Tudo pronto · DirectML (GPU) · latência estimada ~0,56 s · a IA leva ~5 s para carregar" (a estimativa acompanha o bloco escolhido; em Efeitos mostra a latência do DSP) ou, ligado, "Capturando … tocando em …".
  - **Rodapé**: **"▸ Avançado e diagnóstico — dispositivos, latência, testes"** que expande um cartão com dispositivo de saída, checkbox de saída, medições (`ui_meters`), modelo neural de teste, atalhos e pasta de dados; atalhos em destaque no canto direito. Layout responsivo (mínimo 660×720; cartões e textos se ajustam).
  - Estados verificados por captura: IA ocioso, menu de vozes aberto, menu de blocos aberto, aba Efeitos, microfone virtual selecionado, avançado expandido, **rodando com RVC** (status verde, blocos convertidos, CTA "Desligar"), janela estreita e estado **sem VB-Cable** (pílula âmbar, cartão de microfone desabilitado e painel de instalação).
- **VB-Cable**: detecção de `CABLE Input`/`CABLE Output` e também dos endpoints multi-canal `CABLE In 16ch`/`CABLE Out 16ch` (o par canônico tem preferência; o `16ch` é reconhecido como cabo virtual e nunca vira "alto-falante real"), instalação guiada pelo instalador oficial da VB-Audio (pacote oficial embutido AS IS), instruções de onboarding e atribuição (www.vb-cable.com, donationware, link para doar).
- **Presets**: 9 embutidos + salvar ajuste atual com nome, sobrescrever, excluir, restaurar padrões.
- **Persistência** em `%APPDATA%\VoiceChanger\` (ou em `VOICECHANGER_DATA_DIR` se definido): `presets.json`, `settings.json` (preset, parâmetros, monitor, saída, modelo neural, voz RVC, transpose), `models/`.
- **Hotkeys globais**: `Ctrl+Alt+1…8` = presets; `Ctrl+Alt+M` = ativar/desativar saída.

### Estrutura

```
crates/
  vc-dsp/      DSP puro (gate, formant STFT, pitch, EQ, drive/robot, reverb) — 22 testes
  vc-presets/  schema JSON, presets embutidos, persistência — 8 testes
  vc-audio/    cpal (captura/saída), dispositivos, ring buffers, latência, estágio neural/RVC — 4 testes
  vc-cable/    VB-Cable: detecção (inclui CABLE In/Out 16ch), pacote oficial embutido, extração e setup elevado — 5 testes
  vc-ort/      ONNX Runtime (ort 2.0): sessões DirectML/CPU e wrapper multi-entrada/saída
  vc-neural/   ONNX em streaming, worker, fallback, demo embutido — 11 testes
  vc-rvc/      RVC ONNX: ContentVec, RMVPE (mel + decode), gerador, streaming com contexto + SOLA + overlap-add, downloader — 22 testes (1 de rede ignorado)
  vc-app/      binário egui/eframe (main.rs + ui_kit.rs: tema, fontes e widgets desenhados)
docs/screenshots/  capturas reais do app usadas no README
tools/gen_demo_model.py   gerador do modelo demo neural (Python + onnx + numpy)
vendor/vb-cable/          pacote oficial VBCABLE_Driver_Pack46.zip (AS IS) + README de licença
installer/                VoiceChanger.iss, INFO-BEFORE.txt e build-installer.ps1 (Inno Setup 6)
test-assets/              artefatos locais de teste (gitignored — ~1 GB de modelos baixados)
```

## Como rodar (desenvolvimento)

Requer Rust estável (testado com 1.100) e toolchain MSVC no Windows.

```powershell
# app
cargo run -p vc-app --release

# testes (unidades e integração leve; não usa os modelos grandes)
# total atual: 72 testes passando (o teste de rede é ignorado por padrão; ele foi executado com --ignored e passou)
cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc

# teste de rede ignorado por padrão (baixa um arquivo pequeno do Hugging Face e valida SHA-256)
cargo test -p vc-rvc -- --ignored download_verified_live_small_file

# comparar backends no modelo demo (tract / ORT CPU / DirectML / auto)
cargo run -q -p vc-neural --example probe_backend --release

# sonda de latência (sem emitir som)
cargo run -q -p vc-audio --example probe --release
cargo run -q -p vc-audio --example probe --release -- --neural
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0          # bloco padrão 300 ms
cargo run -q -p vc-audio --example probe -- --rvc "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" 0.0 100      # turbo (Latência mínima)

# conversão offline com RVC (exemplo; requer os modelos baixados em test-assets\rvc-test)
cargo run -q -p vc-rvc --example convert_wav --release -- --generator "test-assets\rvc-test\woman_1.onnx" --shared "test-assets\rvc-test" --input "test-assets\speech.wav" --output "test-assets\out_woman1.wav" --transpose 0 --sample-rate 40000 --hop 400

# custo de inferência por janela convertida em cada backend (janela em ms; ex.: 640 = bloco 300 + lookahead 40 + contexto 300)
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" cpu 640
cargo run -q -p vc-rvc --example bench_chunks --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" directml 640

# comparar o mesmo WAV inteiro x em blocos (antigo, contexto, contexto + SOLA) e ouvir as emendas
cargo run -q -p vc-rvc --example compare_stream --release -- "test-assets\rvc-test\pack_woman1" "test-assets\rvc-test" "test-assets\speech.wav" --chunk-ms 300 --backend directml
```

### Gerar o instalador (Inno Setup 6)

O instalador do app (que apenas copia `voicechanger.exe`, o pacote oficial do VB-CABLE e a atribuição; **não instala driver nem baixa modelos**) é gerado com:

```powershell
winget install --id JRSoftware.InnoSetup -e   # se ainda não tiver o Inno Setup 6
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

Saída em `dist\VoiceChanger-Setup-0.6.0-beta.1.exe`. O `iscc.exe` não está instalado na máquina de desenvolvimento, então o `.iss` ainda não foi compilado/testado aqui; o pré-lançamento distribui o executável portátil (`voicechanger.exe`).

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

- tract CPU: 0,020 ms/quadro na sonda de áudio (301 quadros em 3 s, 0 underruns, total ~78–102 ms).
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

### RVC real — streaming em tempo real (modo qualidade + turbo)

`bench_chunks` (janela convertida a 48 kHz, 5 iterações). A janela é `contexto + lookahead + bloco`:

```
CPU      : janela 500 ms: bloco 0 = 295 ms; blocos 1..4 = 286/310/289/291 ms   (média 294 ms)
DirectML : janela 500 ms: bloco 0 = 3336 ms (aquecimento/compilação de kernels)
           blocos 1..4 = 180/172/180/173 ms                     (média 176 ms; execução antiga)
```

→ DirectML é ~1,7× mais rápido no regime estável, mas tem aquecimento no 1º bloco (segundos); por isso o `spawn_rvc_stream` **aquece o pipeline no carregamento** com a mesma janela do streaming (o fallback por underrun de startup disparava sem isso).

**Custo de inferência por janela** (release, DirectML, média estável de 4 blocos; ~50–70 ms é o gerador, o resto é ContentVec + RMVPE + mel + resamples):

| Bloco | Janela RVC | Inferência média | Orçamento do bloco | Folga |
|------:|-----------:|-----------------:|-------------------:|------:|
| 100 ms (turbo) | 120 ms | 65 ms | 100 ms | ~35 ms |
| 150 ms | 460 ms | 83 ms | 150 ms | ~67 ms |
| 200 ms | 520 ms | 89 ms | 200 ms | ~111 ms |
| **300 ms (padrão)** | 640 ms | 89 ms (79–101 ms entre execuções) | 300 ms | ~210 ms |
| 500 ms | 840 ms | 87 ms | 500 ms | ~413 ms |

O custo do DirectML cresce pouco com a janela (640 ms de janela custam ~89 ms), então o bloco de 300 ms tem ~3× de folga para o worker. A janela de 1340 ms (bloco 1000 ms) ficou em ~122 ms (build dev). O ganho de qualidade vem do contexto, não de gastar mais tempo de GPU.

**Sonda `--rvc` (DSP neutro, DirectML, monitor desligado, 3 s, saída HDMI):**

| Bloco | neural (bloco + folga + lookahead) | inferência média | total estimado | blocos em 3 s | underruns | fallback |
|------:|----------------------------------:|-----------------:|---------------:|--------------:|----------:|:--------:|
| 100 ms (turbo) | 200 ms | 48,2 ms | 289 ms | 29 | 0 | não |
| 150 ms | 250 ms | 83,8 ms | 382 ms | 19 | 0 | não |
| 200 ms | 310 ms | 72,1 ms | 433 ms | 14 | 0 | não |
| **300 ms (padrão)** | 420 ms | 97,2 ms | 561 ms | 9 | 0 | não |
| 500 ms | 620 ms | 107,0 ms | 767 ms | 5 | 0 | não |

- O valor "neural" já soma bloco + folga de 80 ms + lookahead (20 ms no turbo, 40 ms no modo qualidade). O total = callbacks (~3,5–8,6 ms) + DSP (0) + neural + inferência + buffers/dispositivo (~10 ms entrada + ~32 ms saída HDMI). O SOLA desloca o bloco novo em até 10 ms (média ~5,6 ms no teste offline), então o total real do modo padrão fica em torno de ~0,57 s (a UI arredonda para ~0,6 s).
- **Custo do DSP**: com preset de pitch/formant ativo, some ~31 ms de DSP (o botão **Latência mínima** aplica o preset Natural para zerar isso; um aviso aparece quando o DSP atual adiciona latência).
- **Folga de segurança**: com o overlap-add mas sem cushion, uma execução antiga teve **1 underrun de 480 amostras (~10 ms)** porque o buffer de saída ficava com folga zero entre blocos. A folga de 80 ms antes do primeiro bloco resolveu: **0 underruns** nas cinco configurações acima (inclusive 150 e 200 ms, que agora também usam contexto de 300 ms à esquerda — a inferência de ~72–84 ms cabe no orçamento de 150/200 ms).
- O `--rvc` sem aquecimento falhava como esperado (1,7 s/bloco no 1º uso → fallback automático para DSP em ~3 s).

**Comparação offline com o mesmo WAV** (`compare_stream`, `test-assets\speech.wav`, 6,12 s, DirectML, bloco 300 ms): distância espectral log (dB, FFT 512 com Hann, passos de 5 ms) contra a conversão do arquivo inteiro, depois de desfazer o lookahead e o shift SOLA; "emendas" = quadros cuja janela toca a região de blend de 40 ms. Quanto menor, mais perto do inteiro:

| Variante (bloco 300 ms) | Corpo: mediana / p95 | Emendas: mediana / p95 / pior |
|---|---|---|
| `antigo` (sem contexto, L = 20 ms, sem SOLA) | 10,2 / 17,3 dB | 11,4 / 29,0 / 41,4 dB |
| `contexto` (contexto 300 ms + L = 40 ms, sem SOLA) | 9,5 / 14,2 dB | 9,9 / 16,1 / 18,5 dB |
| `novo` (contexto + SOLA 10 ms + crossfade por correlação) | 9,6 / 13,9 dB | 9,6 / 14,8 / 16,3 dB |

O contexto à esquerda é o que mais aproxima as emendas do corpo; o SOLA reduz a p95 (16,1 → 14,8 dB) e o pior caso (18,5 → 16,3 dB) nas emendas. No turbo (bloco 100 ms, sem contexto/SOLA), o mesmo teste dá 11,5 dB de mediana no corpo e 12,2 dB nas emendas (p95 ~25 dB): a janela de 120 ms piora o RVC como um todo, não só nas emendas — por isso o ponto de partida agora é 300 ms e o turbo virou opção explícita.

WAVs para escutar (mesma voz, mesmo texto): `test-assets\stream-compare\speech_{inteiro,antigo,contexto,novo}.wav` (bloco 300 ms) e `test-assets\stream-compare-100\...` (bloco 100 ms). Esses números são objetivos; naturalidade e timbre finais ainda pedem escuta humana, com atenção às vogais longas.

## Limitações conhecidas

- **RVC em tempo real é MVP**: o modo padrão (bloco 300 ms, preset Natural, DirectML) tem total estimado **~0,56–0,57 s** (bloco 300 + folga 80 + lookahead 40 + inferência ~90–97 ms + ~42 ms de buffers/dispositivo + ~4 ms de callbacks), mais até 10 ms de SOLA. O modo turbo (100 ms, sem contexto) fica em **~0,29 s** (piso: bloco 100 + folga 80 + lookahead 20 + ~48–65 ms de inferência + buffers), mas soa pior de forma global. É adequado para calls; para jogos competitivos, o caminho só-DSP (~0–31 ms) continua sendo o de menor latência. A qualidade da voz **não foi avaliada por escuta humana** até agora — compare os WAVs do `compare_stream` e o status de fallback/underrun no app.
- **RVC — formato suportado**: apenas geradores RVC v2 com `f0` verdadeiro, `content_dim = 768`, taxa de saída múltipla de 100 Hz × hop (`hop_length = sample_rate/100`) e a assinatura ONNX `phone, phone_lengths, pitch, pitchf, ds, rnd → audio`. Modelos v1 (256), sem pitch (nono) e com outros nomes de entrada não são aceitos. **Sem FAISS retrieval index** (o timbre vem só do gerador). Sem fp16. Reamostragem linear (não mastering-grade). O modelo é carregado inteiro (3 sessões ONNX, ~1,1 GB de pesos; ~2 GB de RAM no total).
- **Qualidade do RVC foi avaliada só com métricas**: validei com envelope, f0, centroide e distância espectral contra a conversão do arquivo inteiro (num TTS), não com escuta humana nem com voz real. Escute os WAVs do `compare_stream` para julgar.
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
- **Fase 4 (MVP feito)**: backend ONNX Runtime + DirectML, pipeline RVC ONNX completo (ContentVec + RMVPE + gerador), streaming em blocos com fallback automático — agora com bloco padrão de 300 ms, contexto à esquerda de 300 ms, lookahead de 20–40 ms, SOLA de 10 ms e crossfade por correlação (turbo de 100 ms sem contexto) —, downloader dos modelos base com SHA-256, UI de vozes/transpose/status, exemplos offline, de benchmark e de comparação de streaming.
- **Próximos passos**: escuta humana dos WAVs do `compare_stream` e ajuste fino dos parâmetros (tamanho do contexto, janela SOLA, crossfade); paralelizar ContentVec e RMVPE por bloco; folga adaptativa e blocos <100 ms com modelo causal/streaming para atacar o piso de ~0,29 s; catálogo curado de vozes com licença/consentimento claros (download opcional pelo app); fp16/DirectML e cache de sessões; bandeja do sistema; gerar/validar o instalador; assinatura do app.

### Sobre um driver de microfone próprio

Não há assinatura gratuita de driver kernel novo no Windows (a atestação da Microsoft é grátis, mas exige certificado EV). Um driver próprio aberto derivado do sample **SysVAD** da Microsoft (MS-PL) fica como opção futura, caso haja financiamento para o certificado ou um driver aberto assinado (ex.: `hostmic`, ainda experimental).

## VB-Cable: o que está embutido e por quê

- `vendor/vb-cable/VBCABLE_Driver_Pack46.zip` — pacote oficial da VB-Audio (origem https://vb-audio.com/Cable/), **sem modificação**, SHA-256 `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90` (verificado por teste). O binário embute esses bytes via `include_bytes!`.
- O EULA dentro do pacote permite copiar/difundir AS IS com atribuição, mas condiciona integrar o pacote em outro procedimento de instalação a acordo do autor; a página de licenciamento da VB-Audio permite distribuição AS IS junto com outro app e fala em instalação silenciosa embutida no modelo donationware. Seguimos o caminho conservador: pacote intacto, instalação iniciada pelo usuário e **setup oficial com a janela dele** (sem modo silencioso), com atribuição (www.vb-cable.com, donationware) e link de doação no app, no instalador e no README.
- Em ambiente profissional, o distribuidor deve comprar licenças em volume com a VB-Audio. VB-CABLE A+B e C+D não podem ser embutidos.
- Detalhes completos: [`vendor/vb-cable/README.md`](vendor/vb-cable/README.md).

## Créditos e licenças de terceiros

> 📄 A lista completa de componentes de terceiros, licenças e atribuições — incluindo as **311 bibliotecas Rust** compiladas no executável, ONNX Runtime, DirectML, fontes embutidas, VB-Cable e modelos baixados — está em **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)**.

- [VB-Cable](https://vb-audio.com/Cable/) — VB-Audio Software, donationware. Pacote oficial AS IS em `vendor/vb-cable/`; origem www.vb-cable.com; doe em https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
- **RVC / ContentVec / RMVPE / HuBERT**: RVC-Project (MIT), ContentVec (MIT), RMVPE (MIT), HuBERT/fairseq (MIT). Pesos ONNX usados nos testes/downloader: `ohnoitsaninja/rvc-base-onnx` e `ozada/onnx_rvc` (licença MIT declarada no Hugging Face), com crédito aos autores originais. O modelo de voz `woman_1.onnx` é apenas artefato de teste local.
- [cpal](https://github.com/RustAudio/cpal), [ringbuf](https://github.com/agerasev/ringbuf), [rustfft](https://github.com/ejmahler/RustFFT), [egui/eframe](https://github.com/emilk/egui), [global-hotkey](https://github.com/tauri-apps/global-hotkey), [zip-rs](https://github.com/zip-rs/zip2), [sha2](https://github.com/RustCrypto/hashes), [windows-sys](https://github.com/microsoft/windows-rs), [tract](https://github.com/sonos/tract), [ndarray](https://github.com/rust-ndarray/ndarray), [ort](https://github.com/pykeio/ort) / [ONNX Runtime](https://github.com/microsoft/onnxruntime) (MIT; © Microsoft), [DirectML](https://www.nuget.org/packages/Microsoft.AI.DirectML) (© Microsoft; redistribuível proprietário), [ureq](https://github.com/algesten/ureq), [hound](https://github.com/ruuda/hound) — bibliotecas usadas pelo projeto (detalhes e licenças em [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)).
- Modelo demo neural: gerado pelo próprio projeto (`tools/gen_demo_model.py`), licença MIT.

## Licença

O código próprio deste repositório é distribuído sob a **licença MIT** — veja o arquivo [`LICENSE`](LICENSE) (Copyright © 2026 CowJuice69).

Arquivos e modelos de terceiros mantêm suas próprias licenças: o pacote oficial do VB-CABLE é donationware da VB-Audio (distribuído AS IS; veja `vendor/vb-cable/README.md`), o `DirectML.dll` segue os termos da Microsoft para DirectML, os modelos ONNX baixados sob demanda (ContentVec, RMVPE) e o modelo de teste `woman_1.onnx` seguem as licenças de suas origens, e o modelo demo embutido é MIT (gerado pelo projeto). O uso de modelos de voz exige licença e consentimento declarados no `rvc.json`. A lista completa está em [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
