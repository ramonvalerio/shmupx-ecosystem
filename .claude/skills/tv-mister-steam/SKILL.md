---
name: tv-mister-steam
description: Protótipo de jogo de PC/Steam na TV do MiSTer (captura da janela + core Groovy, como o nogpu do ShmupX Emulator), com tudo o que já foi medido (resolução nativa, taxa dos monitores, foco, calibração e fase). Use ao continuar esse protótipo (ex.: Andro Dunos II) ou ao levar jogos de PC para a TV do MiSTer.
---

# Jogo de PC (Steam) na TV do MiSTer — protótipo

Ainda **não ligado à interface**: só testes ignorados em `shmupx-client/src-tauri/src/steam/`:
`groovy.rs` (protocolo, `Modo::crt_15khz`, `Varredura`), `tv_janela.rs` (redução, ritmo, fase, testes de envio) e
`monitor.rs` (taxa dos monitores). Protocolo e operação do MiSTer: skill `mister-groovy`.
MiSTerCast (Shane Lynch) **não tem licença**: só ideias, nada de código; `groovymister` é GPL-2 (não linkar no Client).

## Imagem (resolvida)

- Captura só a janela (Windows Graphics Capture, a mesma da live). Resolução nativa: `pixels_do_jogo` conta os pixels
  repetidos. Andro Dunos II: 320×240 ampliado 3× (janela 960×720). Em tela cheia 1920×1080 não fecha (1080/240 = 4,5).
- `reduzir`: pixel do meio de cada bloco, sem filtro, saída BGR → imagem perfeita na TV (confirmado pelo usuário).

## Ritmo e fase (medido)

1. O jogo precisa estar **em foco**: sem foco cai para ~49 quadros/s.
2. **Todas** as telas numa taxa múltipla de 60 (`monitor::preparar_telas_para_tv`, temporária com `CDS_FULLSCREEN`;
   volta sozinha). O Windows compõe todas as telas no mesmo ritmo: com outra tela a 144 Hz, a captura fica irregular.
   Neste PC: `DISPLAY4` (principal, 1920×1080) e `DISPLAY1` (vertical) vão a 120 Hz → jogo a 59,2 q/s, intervalo
   p50 16,63 ms.
3. Taxa de uma tela: `hz_do_monitor` (QueryDisplayConfig). A da composição pode ser a de outra tela.
4. Ritmo do jogo: período exato da composição (`periodo_da_composicao`, DWM `qpcRefreshPeriod`) × 2 a 120 Hz — a
   ~20 ppm do real. Pelos quadros capturados erra centenas de ppm (degraus de 8,33 ms). Fase: média circular das
   chegadas (`fase_das_chegadas`).
5. Calibração no preto: mede a TV, reabre com a velocidade corrigida na hora calculada (`hora_de_reabrir`) e confere.
   Resultado: fase −0,2 ms do alvo; durante o jogo a fase andou −0,77 ms/min, folga 5–7 ms sem ajuste.

## Pendências

- Escolher o quadro da TV pela **última resposta do MiSTer** (o modelo de 3 s errou ~150 ppm e atrasou quadros por ~2 min).
- Sessão longa: depois de ~2 min, corrigir a velocidade uma vez (reabrindo), num momento sem ação.
- Integração: opção Monitor CRT no MiSTer para jogos da Steam, vigia (`tv_mister`), parar com `CMD_CLOSE`.

## Testes (avise o usuário; ele precisa estar jogando, em foco)

```sh
SHMUPX_TESTE_TELAS=1 SHMUPX_TESTE_ESPERA=20 SHMUPX_TESTE_SEGUNDOS=10 rodar.sh --ignored mede_o_andro_dunos_ii --nocapture   # sem TV
SHMUPX_TESTE_MISTER=<ip> SHMUPX_TESTE_SEGUNDOS=180 rodar.sh --ignored envia_com_fase_alinhada --nocapture
rodar.sh --ignored troca_a_taxa_da_tela --nocapture        # troca a taxa por 3 s (sem TV)
```

(`rodar.sh` = `.claude/skills/client-testes/rodar.sh`.) O teste `envia_o_andro_dunos_ii_ao_mister` tem a trava por
ajuste de velocidade, que dá saltos na TV: não use.
