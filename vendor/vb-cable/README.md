# VB-CABLE (pacote oficial embutido no VoiceChanger)

Este diretório contém o pacote oficial do VB-CABLE, **sem nenhuma modificação**:

- Arquivo: `VBCABLE_Driver_Pack46.zip`
- Origem: https://vb-audio.com/Cable/ (download direto em `https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip`)
- Versão: Pack46 (novembro/2026)
- SHA-256: `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90`
- Autor: VB-Audio Software (Vincent Burel) — https://www.vb-cable.com

## Licença e atribuição

O VB-CABLE é **donationware** da VB-Audio. Todos os arquivos continuam propriedade
do autor, conforme o EULA em `readme.txt` dentro do próprio zip e a página
https://vb-audio.com/Services/licensing.htm (seção "VB-CABLE Distribution with another product").

Resumo do que fazemos aqui para respeitar a licença:

1. O pacote é distribuído **AS IS**, embutido byte a byte em `crates/vc-cable` (o
   binário é montado com `include_bytes!` a partir deste arquivo). Nada é
   repackageado nem modificado.
2. Atribuição visível no app e nos docs: origem **www.vb-cable.com** e aviso de que
   é **donationware**; link para doar/comprar licença:
   https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
3. A instalação é **sempre iniciada pelo usuário** no app: extraímos o pacote
   oficial para uma pasta temporária e executamos o setup **oficial**
   (`VBCABLE_Setup_x64.exe` / `VBCABLE_Setup.exe`) com a janela dele, elevado via
   UAC. Não fazemos instalação silenciosa nem alteramos o instalador (o
   `readme.txt` do pacote condiciona integração em outro procedimento de
   instalação a acordo com o autor; a página de licenciamento fala em
   instalação silenciosa permitida no modelo donationware — seguimos o caminho
   mais conservador dos dois).
4. Em ambiente profissional (empresas/instituições com usuários que não
   contribuem), o distribuidor deve comprar licenças em volume com a VB-Audio.
5. Os pacotes adicionais VB-CABLE A+B e C+D **não** podem ser distribuídos ou
   embutidos.
6. Se quiser instalação 100% silenciosa no futuro, o caminho é contatar a
   VB-Audio pelo programa de embaixadores/afiliados ou obter o acordo do autor.

Após instalar, o Windows normalmente pede **reinício** para finalizar o driver.
