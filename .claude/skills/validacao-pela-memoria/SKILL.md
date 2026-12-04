---
name: validacao-pela-memoria
description: Validação de gameplay pela memória RAM nos jogos publicados pelo Lab: situação de cada jogo (validado pela memória, mapa, estado ranked, liberado para a dupla online/multiplayer), conferir que a validação de um jogo funciona e certificar jogos validados pela memória para o treino em dupla (SyncTest, teste entre dois motores, correção de desync no motor). Use ao perguntar quais jogos têm validação pela memória ou multiplayer, ao liberar a dupla de um jogo ou ao investigar desync.
---

# Validação de gameplay pela memória RAM

Run validada pela memória: o plugin `shmupx` do motor lê placar e estado da RAM e decide a run, sem gravar vídeo.
Criar ou corrigir o mapa de um jogo é a skill `mapa-de-memoria`; esta cuida da **situação dos jogos publicados** e do
**modo multiplayer** (treino em dupla online) deles.

Só contam os jogos **publicados pelo Lab**. Os de PC/Steam (sem ROM) ficam fora da memória e da dupla.

## 1. Situação (sempre começar por aqui)

```sh
python .claude/skills/validacao-pela-memoria/situacao.py        # na raiz do shmupx-ecosystem; --json para scripts
```

Lê o catálogo público (`GET /api/ranking/jogos` = só publicados; `GET /api/client/roms` = jogos de emulador) e cruza
com `jogos-pela-memoria.json`, `maps/<rom>.lua`, `states/<rom>/shmupx_ranked.sta` e `NETPLAY_GAMES`
(`shmupx-client/src/data/netplay.ts`). Mostra quais estão pela memória e fora da dupla.

## 2. Conferir a validação pela memória de um jogo

1. Partida automática com `-plugin shmupx` (`shmupx-engine/tools/mapping/README.md`, passo 4): só há eventos dentro das
   runs de verdade (nada no boot, título ou demonstração) e o fim bate com o continue/game over.
2. Estado ranked: `-state shmupx_ranked` abre na tela de start com CREDIT 1 e com som (`-str` maior que o tempo do save).
3. Run ranked de verdade pelo Client (skill `client-prod`): placar do resultado igual ao da tela.
4. MiSTer: Ranked só com o jogo validado pela memória e marcado no Lab (`rankedMister`); senão, só Training.

## 3. Multiplayer (treino em dupla online)

A dupla é só treino: o plugin recusa telemetria com `-shmupx_netplay` (`init.lua`), não vale ranking. "Compatível" é
estar em `NETPLAY_GAMES`, e um jogo só entra depois de **certificado** (sem atalho: robustez e zero desync acima de prazo).

```sh
S=.claude/skills/validacao-pela-memoria/dupla.sh
SEG=120 $S triagem    androdun ket raidendx      # SyncTest rápido sem limitar a velocidade (minutos)
        $S certificar androdun ket raidendx      # oficial: SyncTest 600 s + 30 min entre dois motores (~40 min, em paralelo)
```

- A janela de um jogador só fecha quando ele fecha: se o parceiro sai no meio da partida, o motor manda
  `partner_gone` e segue sozinho (`shmupx-engine/docs/NETPLAY.md`). Conferir com dois motores no PC: um com `-str`
  menor que o outro, e um caso matando o processo (o outro segue depois de 15 s).
- Motor: `MOTOR=` (padrão `shmupx-engine/dist/teste`); ROMs: `ROMS=` (padrão `D:\ShmupXClient\roms`). Logs em
  `shmupx-engine/dist/cert/` (o C: vive cheio; o script põe o `%TMP%` lá). Cada jogo usa portas próprias (`-Porta`).
- Aprovação (`tools/netplay/certificar.ps1`): SyncTest `ok`; 0 desync nos dois lados; rollbacks acima de um quadro
  ≤ 1%; p95 do rollback ≤ 60% do quadro. PGM (`ket`, `ddp3`) tem estado de ~8,9 MB: olhar `avg_save_ms`/p95.
- **Fluidez só vale medida com pouca carga.** 7 jogos ao mesmo tempo (14 motores, 12 threads) triplicaram o tempo de
  refazer um quadro e reprovaram todos na fluidez, mesmo com 0 desync. Determinismo (SyncTest, desyncs) pode ir em
  lote; a fluidez, no máximo 2 jogos por vez e com um jogo já certificado junto como base
  (`ARGS="-SegundosSyncTest 30 -MinutosDupla 10" $S certificar sonicwi2 <rom>`).
- Motores de teste **sempre com `-window`** (o script já passa): sem ele, motor antigo em `-video none` prende o
  cursor do usuário no canto superior esquerdo (corrigido no motor pelo `patches/0016`). Com o parceiro em 127.x o
  motor escuta só no loopback e o Windows não mostra o alerta do firewall (motor com o commit da porta local).
- Motor de outro caminho que não o instalado (`dist/teste`, `target/release/engine`...) não tem regra no firewall:
  `pwsh shmupx-client/scripts/firewall-dev.ps1` (pede administrador) libera os de desenvolvimento.

### SyncTest falhou: achar o que vaza da linha do tempo descartada

O `items` da falha lista o que divergiu no save state. A causa costuma ser estado do driver **fora do save state**
que volta para dentro dele (ex.: escrito ao desenhar e aplicado no quadro seguinte a algo salvo).

1. Ler o driver na tag de `upstream.env`:
   `gh api "repos/antonioginer/GroovyMAME/contents/src/mame/<pasta>/<arquivo>?ref=<tag>" -H "Accept: application/vnd.github.raw"`.
2. Procurar membros escritos em `screen_update`/`get_sprite_info`/callbacks sem `save_item`, ou derivados sem
   `device_post_load`. Correção: `save_item(NAME(...))` (ou recalcular no `device_post_load`).
3. Patch novo em `shmupx-engine/patches/NNNN-*.patch` (gerar com `git diff` numa cópia do arquivo de upstream; LF) e a
   linha no `patches/README.md`. Compilar num branch: `gh workflow run build-windows.yml --ref <branch>` (só a `main`
   publica a `windows-latest`); baixar o artefato com `gh run download` e rodar a triagem com `MOTOR=<pasta>`.
4. **Patch que muda o save state da placa obriga a gerar de novo o `shmupx_ranked.sta`** de todos os jogos dela
   (`tools/mapping/start-state.lua`, conferir CREDIT 1 e som), no mesmo PR, senão o ranked do jogo quebra.

Casos já resolvidos: Toaplan (Batsugun/Grind Stormer, fila da linha de RESET, `docs/NETPLAY.md`); Taito F3
(`dariusg`, `patches/0015`: tela invertida e banco de sprites escritos ao desenhar).

### Liberar no Client

1. Acrescentar o id do Lab em `NETPLAY_GAMES` (`shmupx-client/src/data/netplay.ts`) — commit no `shmupx-ecosystem`
   (só os seus hunks: outros agentes editam em paralelo). Chega aos jogadores com Client novo (ou
   `scripts/publicar-interface.ps1`, por ser só interface).
2. Atualizar a tabela "Situação dos jogos" do `shmupx-engine/docs/NETPLAY.md` com os números da certificação.
3. O jogador precisa do ROM (`romsFor`) e do motor com o patch (instalador novo, se o patch mudou o motor).

## Situação conhecida (2026-12-01)

Publicados de emulador: 13, todos pela memória. Dupla (`NETPLAY_GAMES`, Client 0.1.36): `sonicwi2 bgaregga cawing
ddonpach batsugun grindstm androdun raidendx samuraia zedblade ket ddp3`. `ket` e `ddp3` só passaram com o motor do
shmupx-engine PR #13 (rollback mais leve), que saiu no instalador 0.1.36. Fora: `dariusg`, em certificação no branch
`dupla/dariusg-fluidez` do motor (2026-12-02): ESP ~1,5x mais rápido (`patches/0021`, teste `tools/es5510`), STOP do
68000 de uma vez (`0022`) e rollback sem guardar de novo o estado recém-carregado. Refazer um quadro caiu de 3,55 para
2,67 ms; rollbacks lentos de 5–13% para 0,7–1,2%, p95 13–14 ms (empata com o `batsugun` da mesma rodada). Numa
segunda rodada caiu numa máquina lenta (3,57 ms) e reprovou (6–9%): ainda falta ~25% para passar em qualquer máquina.

Para achar o que pesa: `SHMUPX_PROFILE=1 shmupx-engine <rom> -bench 60` (por CPU/dispositivo) e
`shmupx-engine/tools/perfil/amostrar.py` (perfil por função, sem administrador; ver o README de lá). Otimização de
emulação tem que dar o mesmo resultado: provar com um teste lado a lado contra o código do upstream (como
`tools/es5510/comparar.sh`) e com o SyncTest dos jogos da placa. O g++ local está em `C:\msys64\mingw64\bin`.

O que já foi tentado e o SyncTest reprovou: tirar da PGM o desenho inteiro (a rolagem é gravada ao desenhar) e tirar o
ESP da F3 do rollback (o 68000 de som lê o ESP). Ver `shmupx-engine/docs/NETPLAY.md`, "Rollback mais leve" e
"Darius Gaiden mais leve".

### Fluidez: medir no GitHub Actions

O Ryzen 7840HS da primeira certificação é o PC Linux do colaborador fulalas (sem acesso daqui). O usuário decidiu
medir no Actions: `shmupx-engine/.github/workflows/certificar-dupla.yml`, uma máquina Windows por jogo, motor da release
`windows-latest`, ROMs do catálogo do Client (~45 min):

```sh
gh workflow run certificar-dupla.yml -R ramonvalerio/shmupx-engine -f jogos="sonicwi2 bgaregga batsugun <roms novos>"
gh run download <id> -R ramonvalerio/shmupx-engine -p 'certificar-*'   # certificar.txt de cada jogo
```

Sempre com bases certificadas junto. A máquina é um pouco mais lenta que o Ryzen: o `batsugun` dá p95 de 12 ms ali
(limite 10 ms). Jogo que empata com uma base certificada vale como aprovado (foi o caso do `samuraia`); dizer isso ao
usuário. Para testar um motor de branch: `gh workflow run build-windows.yml --ref <branch>` e depois
`-f motor_run=<id do run do build>` no certificar-dupla. As máquinas do Actions variam (EPYC 7763 ~30% mais lento
que 9V74/9V45): compare só com as bases da mesma rodada.

Ao aprender algo novo, atualize esta seção e o `NETPLAY.md`.
