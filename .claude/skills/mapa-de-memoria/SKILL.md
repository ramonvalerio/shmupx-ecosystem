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

## Dificuldade (um estado e uma tabela de ranking por nível)

EASY, NORMAL e HARD são estados iniciais diferentes do mesmo jogo e tabelas de ranking separadas. Aero Fighters 2
(`sonicwi2`, soft DIP `LEVEL` em `0x10FD8A`, 1..8, valor = nível − 1): EASY = LEVEL-1, NORMAL = LEVEL-4 (conferido no
`shmupx_ranked.sta` atual), HARD = LEVEL-8.

Conferir o nível gravado num estado Neo Geo: `neogeo_softdip.lua` (desta pasta) imprime nomes e valores dos soft DIPs
e fecha o motor. Rodar numa cópia do estado, com todas as pastas no D:

```sh
E=D:/repos/ShmupX_Services/shmupx-ecosystem/target/release/bin/engine
W=/d/tmp-build/softdip; mkdir -p $W/states/sonicwi2
cp /d/repos/ShmupX_Services/shmupx-engine/states/sonicwi2/shmupx_ranked.sta $W/states/sonicwi2/
cd $W && timeout 90 $E/shmupx-engine.exe sonicwi2 -rompath $E/../../roms -skip_gameinfo -video none -sound none \
  -nothrottle -nvram_directory D:/tmp-build/softdip/nvram -cfg_directory D:/tmp-build/softdip/cfg \
  -state_directory D:/tmp-build/softdip/states -state shmupx_ranked -autoboot_delay 0 \
  -autoboot_script D:/repos/ShmupX_Services/shmupx-ecosystem/.claude/skills/mapa-de-memoria/neogeo_softdip.lua
```

Ainda não existe (o Client mostra EASY e HARD como "em breve", `shmupx-client/src/data/difficulty.ts`): os estados
LEVEL-1 e LEVEL-8, o Client escolher o estado, a run gravar a dificuldade e o backend separar as tabelas. **Antes da
primeira run EASY/HARD**, a dificuldade tem que entrar na chave da tabela em `shmupx-backend/src/services/recordes.rs`:
ele apaga as runs que não são recorde de cada tabela (modo × versão × evento) e apagaria recordes de outra dificuldade.

## Bombas

- Achar o estoque: partida automática que também aperta a bomba em quadros conhecidos (um `.lua` que faz
  `dofile` do `autoplay-dump.lua` e pressiona `P1 B`), com vidas infinitas (`cfg.god`); conferir os ícones de
  bomba nas capturas e procurar o byte que bate com a sequência vista (ex.: 2,1,2,1,0). Aero Fighters 2:
  `0x10e457`.
- Conferir a morte: escrever 5 no estoque antes de morrer. Se o jogo repõe o estoque alguns quadros depois
  (AF2: 2, ~31 quadros), declarar `bomb_refill = { stock = 2, frames = 60 }` no mapa.
- Rodar o motor sem janela com `-plugin shmupx` pede `< /dev/null`: o plugin lê comandos da entrada padrão e o
  processo não sai com ela aberta.

## Replay das runs (ranking)

A run ranked é guardada como replay (controles) e reproduzida no motor de quem assiste: o jogo precisa se
repetir igual a partir do estado inicial. Conferir (AF2 passou, 31 conferências de memória, 0 diferenças):

```sh
python tools/broadcast/guard.py --engine <pasta do motor> --roms <roms> --work D:/tmp-build/broadcast-guard \n  --games <rom> --frames 18000 --parts replay
```

## Aperfeiçoar um mapa

Mudança de campo/condição: repita o passo 4 com o mapa novo e confira que runs antigas continuam batendo. Patch do
motor que muda o save state da placa obriga a gerar de novo o `shmupx_ranked.sta` dela.
