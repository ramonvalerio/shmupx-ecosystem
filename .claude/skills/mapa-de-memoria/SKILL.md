---
name: mapa-de-memoria
description: Runs validadas pela memória: criar o mapa de memória de um jogo novo ou aperfeiçoar um existente (placar, vidas, créditos, game over, nave, fase), o estado inicial ranked e registrar o jogo no Client. Use ao fazer verificação de memória para outro jogo, corrigir a telemetria de um jogo ou liberar o ranked dele pela memória (PC e MiSTer).
---

# Mapas de memória (runs validadas pela memória)

Run pela memória: o plugin `shmupx` do motor lê placar e estado da RAM do jogo e decide a run (sem gravar vídeo).
Situação dos jogos publicados e liberação da dupla online (multiplayer): skill `validacao-pela-memoria`.
Precisa do mapa no motor e do registro no Client. No MiSTer nativo, só jogo validado pela memória vale run.

## Onde está tudo

| Onde | O quê |
|---|---|
| `shmupx-engine/plugins/shmupx/maps/<rom>.lua` | o mapa (formato em `maps/README.md`: `fields`, tipos `u8…bcd32`, `gameover`, `starts`, `playing`, `cleared`, `progress`, `ship`, `extends = "neogeo"`) |
| `shmupx-engine/tools/mapping/README.md` | **o passo a passo** para achar endereços (siga-o; não redescubra) |
| `shmupx-engine/tools/mapping/games/<rom>.lua` | controles, faixa de RAM e tempos da placa para a partida automática |
| `shmupx-engine/states/<rom>/shmupx_ranked.sta` | estado inicial do ranked (start com 1 crédito) |
| `shmupx-client/src-tauri/jogos-pela-memoria.json` | `{ "game": "<id do catálogo>", "rom": "<rom>" }`: liga o jogo à validação pela memória |
| `shmupx-client/src-tauri/src/steam/telemetria.rs` | leitura dos eventos; velocidade aceita 98,5–101,5% |

Já mapeados: `sonicwi2 dariusg zedblade ket grindstm bgaregga cawing ddonpach espgal2 raidendx batsugun samuraia androdun dimahoo ddp3`.

## Jogo novo (resumo do `tools/mapping/README.md`)

1. `games/<rom>.lua` → partida automática com cópias da RAM (`autoplay-dump.lua`, `-video none -nothrottle`).
2. `shots.py` (grade das telas; `ROT=90` nos verticais) → anotar placar, vidas, mortes, game over, demonstração.
3. `find.py` cruza a tela com a RAM: placar (BCD/binário/dígito por byte), vidas (descidas de 1), estado da partida.
4. `maps/<rom>.lua` + partida automática com `-plugin shmupx`: só pode haver eventos dentro das runs de verdade
   (nada no boot, título ou demonstração; o fim bate com continue/game over).
5. `start-state.lua` → `states/<rom>/shmupx_ranked.sta` (rodar com `-video none`; boot longo pede `SHMUPX_STATE_COIN`;
   conferir CREDIT 1 e o som depois de carregar o estado).
6. Nave/variante: `nave-dump.lua` (uma partida por escolha, comparando a RAM) → `ship(v)`.

## Liberar

1. Push no `shmupx-engine` → release `windows-latest` (skill `engine`); o Client pega com `npm run prod:motor`.
2. Acrescentar o par em `jogos-pela-memoria.json` (commit no `shmupx-ecosystem`; chega aos jogadores com Client novo).
3. Testar uma run ranked de verdade pelo Client (skill `client-prod`): start, game over e placar batendo com a tela.
4. MiSTer: o Ranked no MiSTer só abre com o jogo marcado no Lab (`rankedMister`); sem isso, no MiSTer é só Training.

## Aperfeiçoar um mapa

Mudança de campo/condição: repita o passo 4 com o mapa novo e confira que runs antigas continuam batendo. Patch do
motor que muda o save state da placa obriga a gerar de novo o `shmupx_ranked.sta` dela.
