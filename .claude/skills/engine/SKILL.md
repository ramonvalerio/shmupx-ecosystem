---
name: engine
description: ShmupX Engine (fork do GroovyMAME, repositório shmupx-engine): patches, plugin shmupx, build no Actions, release windows-latest e como o motor chega ao Client (dev, prod e instalador). Use ao mudar o motor, o plugin de telemetria, opções passadas ao motor, ou ao sincronizar o motor novo com o Client.
---

# ShmupX Engine

Repositório `D:\repos\ShmupX_Services\shmupx-engine` (GPL-2.0+, privado até o lançamento). Não há fonte do
GroovyMAME no PC: o build baixa a tag de `upstream.env` e aplica `patches/` em ordem. Para ler um arquivo do
upstream: `gh api "repos/antonioginer/GroovyMAME/contents/<caminho>?ref=<tag>" -H "Accept: application/vnd.github.raw"`.
Visão geral e estrutura: `README.md`; modo ranking: `docs/RANKED.md`; dupla online: `docs/NETPLAY.md`.

Testar um branch sem publicar: `gh workflow run build-windows.yml --ref <branch>` (artefato `shmupx-engine-windows`;
só a `main` publica a `windows-latest`). Certificar a dupla com ele: skill `validacao-pela-memoria`
(`certificar-dupla.yml -f motor_run=<id>`). Onde o motor gasta tempo: `SHMUPX_PROFILE=1 shmupx-engine <rom> -bench 60`
(linha `SHMUPX_PROFILE` com cada CPU, som de cada chip e tela). Logs e downloads de teste no D:
(`shmupx-engine/dist/...`).

## Do código ao Client

1. Push na `main` do `shmupx-engine` → `.github/workflows/build-windows.yml` compila e publica o zip + `.sha256` na
   release fixa **`windows-latest`** (pública).
2. Client em dev usa `shmupx-engine/dist/teste/shmupx-engine.exe` (ao lado do `shmupx-ecosystem`).
   O `dist/teste` não se atualiza sozinho: motor velho ali faz função nova "não funcionar" só em dev (ex.: controles
   ao vivo). Conferir `dist/teste/VERSION.txt` contra a `main`; atualizar baixando a `windows-latest` numa pasta nova no
   D:, conferindo o SHA-256 e copiando por cima (exe em uso pode ser renomeado).
3. Client em prod/instalador: `shmupx-client/scripts/prepare-bundle.ps1` baixa a `windows-latest` (confere o SHA-256)
   para `src-tauri/bundle/engine/`. Puxar o motor novo: `npm run prod:motor` (`prod.ps1 -Preparar` refaz o bundle).
4. Instaladores (Windows e Linux pelo Wine) levam `engine/`: conferir `engine\shmupx-engine.exe` no pacote (skill `client-release`).

## Replays e versão do motor

- A gravação de uma partida (replay do ranking) só toca na mesma emulação: o id da versão cobre `upstream.env`,
  `src` e `patches`. **Mudar um deles deixa os replays antigos sem poder ser assistidos** (avisar o usuário antes);
  plugin e mapas não. Estado inicial novo invalida só os replays daquele jogo.
- Por isso plugin e mapas nunca escrevem na memória do jogo nem leem endereços com efeito colateral.
- Com outro plugin, quem assiste não confere o placar quadro a quadro (`score_check_off`).
- Mudança em `src/`, `patches/` ou plugin vai por PR: o `broadcast-guard` roda nele (~50 min); depois, merge e a
  `main` publica a `windows-latest`. O motor novo só chega aos jogadores num instalador novo do Client.
- Outros agentes deixam mudanças sem commit na pasta principal: commitar por um worktree no D:
  (`git worktree add -b <branch> D:/tmp-build/<nome> origin/main`) aplicando só os próprios hunks.

## Plugin `shmupx` (`plugins/shmupx/`)

- `init.lua`: telemetria (eventos `SHMUPX {...}` na saída padrão) e comandos pela entrada padrão: `trocar` (jogo novo
  na mesma janela; campos `rom=`, `arg=`, `padrao=<opção>` volta ao padrão, `env=`) e `sair`. Opção desconhecida no
  `padrao` é ignorada. `message<TAB><texto>` mostra uma linha sobre o jogo (`popmessage`).
- Ficha na tela de resultado do ranked (`caravana.lua`): o plugin lê a ficha direto dos dispositivos (a trava só
  esconde do jogo) e manda `insert_coin`; o Client reabre o mesmo jogo pelo estado inicial e gasta outra ficha
  (`data/insertCoin.ts`). Antes de reabrir, o Client manda `coin_spin` (`emulator_spin_coin`): a ficha gira 1,6 s no
  lugar do painel (imagens `caravana/coin_*.png`, geradas por `tools/coin_textures.py`). Com o jogo pausado a tela se
  redesenha a ~30 fps: animação ali precisa de movimento lento o bastante e de tempo por `osd_ticks`.
- Ver a tela de resultado de verdade (fotos da janela, bgfx e gdi): `.claude/skills/engine/result_screen_shots.py`
  (o cabeçalho diz o gancho de teste). `-seconds_to_run` conta o tempo emulado do estado ranked: o jogo fecha na hora.
- Testar o plugin sem janela e sem apertar nada: copiar `dist/teste/plugins` + o `plugins/shmupx` do repo para uma
  pasta de teste em `D:\tmp-build`, acrescentar na cópia um gancho em `emu.register_periodic` e rodar com
  `-pluginspath <cópia> -video none -sound none -shmupx_ranked`, `cwd` em `dist/teste` (para achar `states/`), ROMs
  da pasta `roms` do `target\release` do ecosystem. Apertar um botão:
  `field:set_input_seq('standard', input:seq_from_tokens('NOT KEYCODE_F15'))` (soltar: `'KEYCODE_F15'`). Depois do
  `sair`, fechar a entrada padrão, senão o processo não encerra.
- A ferramenta Bash daqui come uma barra de `\\` em heredoc: script com escapes se grava com a ferramenta Write.
- `maps/<rom>.lua`: mapas de memória (skill `mapa-de-memoria`). `caravana.lua`: modo Caravan.
- No Client: opções que mudam de jogo para jogo ficam em `OPCOES_DA_PARTIDA` (`steam/emulador.rs`); opção nova que
  varia por partida entra lá, senão o valor do jogo anterior fica no jogo trocado.

## Sobre o jogo aberto (overlay, patch 0028 + `plugins/shmupx/overlay.lua`)

- Comandos pela entrada padrão: `viewers`, `controls` (controles ao vivo), `display` (monitor/janela), `chat`,
  `chat_voice`, `chat_note`, `chat_labels`. Eventos: `open_settings` (F1), `chat`, `voice`. No Client:
  `steam/overlay.rs`; controles ao vivo em `controles::live_controls`.
- `machine.osd().update()` **não** processa as mensagens da janela: quem espera num laço no C++ chama
  `input_update(false)` também, senão a janela fica "não respondendo" (era o travamento do telespectador no fim da
  partida e do replay). Fim da transmissão: o motor pausa no último quadro.
- Mudança em `src/`/`patches/` que não mexe na emulação: manter os replays com uma linha em `replay-compat.txt`
  (`<build id novo> <ids antigos>`, ids no log "broadcast build id" do Actions). O arquivo fica fora do hash.
- Testar o plugin do chat sem janela: gancho numa cópia (`netplay = true`, chamar `type_text`) e os comandos pela
  entrada padrão, com `-video none -seconds_to_run`. Comando enviado antes de o jogo carregar se perde no
  `reset`: o Client repete o que precisa persistir (contador de espectadores).
- Gerar um patch novo sem o MAME inteiro: baixar a fonte da release `upstream-<tag>`, extrair no D: só os arquivos
  citados pelos patches (`tar -T`), aplicar os patches num git temporário (`core.autocrlf=false`), editar e
  `git diff`.

## Conferir rápido

```sh
D:/repos/ShmupX_Services/shmupx-engine/dist/teste/shmupx-engine.exe -showusage | grep -i <opção>
```

Opções de giro: `-ror -rol -autoror -autorol -flipx -flipy`. Na TV do MiSTer: skill `mister-groovy`.
Ranked trava tudo com prioridade máxima (`emu_options::apply_shmupx_locks`); a troca de jogo desfaz as travas
(`revert_shmupx_locks`, patch 0013).
