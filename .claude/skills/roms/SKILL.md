---
name: roms
description: ROMs do ShmupX Emulator: o roms.json (download e dependências como neogeo/pgm, sistema de console), o catálogo de ROMs do Lab, a pasta de ROMs do jogador e o download automático. Use ao adicionar um jogo de emulador ao catálogo, corrigir um ROM ou mexer na importação/baixa de ROMs.
---

# ROMs do ShmupX Emulator

O motor não traz ROM: o jogador usa os dele (pasta escolhida em Importar jogos › Emulador) ou o Client baixa.

## Arquivos

| Onde | O quê |
|---|---|
| `shmupx-client/src-tauri/roms.json` | lista padrão: `"<id do jogo>": { "download": "<url .zip>", "require": ["neogeo"], "system": "snes" }` |
| `GET /api/client/roms` (backend, público) | catálogo de ROMs do Lab, no mesmo formato (o Lab é a fonte para jogos novos) |
| `<pasta do jogador>/roms.json` | a lista que o jogador tem na pasta (pode faltar; o Client usa a padrão e a do Lab) |
| `src-tauri/src/steam/roms_auto.rs` | leitura tolerante (BOM, vírgula sobrando) e o download |
| `src-tauri/src/steam/commands.rs` | id do jogo → ROM (lista padrão + pasta + Lab) e `emulador_baixar_roms` |
| `src-tauri/src/steam/emulador.rs` | a pasta de ROMs (`pasta_escolhida`, `pasta_padrao_de_roms`) e o `-rompath` |
| `shmupx-client/src/data/gameArt.ts` | tela de título do jogo (`<rom>.png`) |

## Jogo novo de emulador

1. Lab: jogo publicado com plataforma Emulador e o ROM no catálogo (download + `require` da BIOS: Neo Geo `neogeo`,
   PGM `pgm`).
2. Motor: o driver tem de estar em `shmupx-engine/src/shmupx.flt` (só os drivers do catálogo são compilados).
3. Ranked pela memória: mapa + `jogos-pela-memoria.json` (skill `mapa-de-memoria`). Sem isso, a run é validada pelo
   vídeo (gravação) e o MiSTer fica só no Training.
4. Console (cartucho): `system` com o sistema do MAME (`snes`, `genesis`…); abre num processo novo (a troca na mesma
   janela é só para arcade).

ROMs de jogos validados pela memória: o Client só aceita no ranked o ROM mapeado (outra versão do jogo não tem mapa).
