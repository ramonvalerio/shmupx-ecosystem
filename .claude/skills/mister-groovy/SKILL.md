---
name: mister-groovy
description: TV ligada no MiSTer pelo core Groovy (nogpu, "Monitor CRT no MiSTer (sem GPU)"): protocolo, abrir e sair do Groovy, destravar o MiSTer, conferir o menu, testes no aparelho e o que já foi medido. Use em qualquer trabalho com o vídeo do ShmupX Engine ou de jogos na TV do MiSTer, ou quando o MiSTer ficar travado no Groovy.
---

# MiSTer pelo core Groovy (nogpu)

Na TV do MiSTer o jogo roda no PC e cada quadro vai pela rede (UDP 32100) ao core Groovy. IP do MiSTer: biblioteca
conectada no Client (`readMisterLibrary().host`; nos logs, ex.: `192.168.0.12`). SSH padrão `root` / `1`.

## Código

| Onde | O quê |
|---|---|
| `shmupx-mister-link/src/ssh.rs` | `abrir_groovy` (exige `[Groovy] main=MiSTer_groovy` no `MiSTer.ini`), `sair_do_groovy` (só se o Groovy está aberto), `VigiaGroovy` (`netstat` da porta 32100) |
| `shmupx-client/src-tauri/src/steam/emulador.rs` | `argumentos_de_video`: `-video mister -mister_ip <ip> -aspect 4:3`; Play on MiSTer → `-joystickprovider mister`, senão `-background_input`; Vertical/Inverter → `-autoror`/`-autorol`/`-flipx -flipy` |
| `shmupx-client/src-tauri/src/steam/tv_mister.rs` | vigia: sair pelo MiSTer fecha o jogo no PC (3 s, 2 conferências); jogo novo `assumir()` a TV antes de fechar o anterior |
| `shmupx-client/src-tauri/src/steam/groovy.rs` | cliente do protocolo em Rust (adaptado do GroovyMAME, BSD-3) |

Na TV do MiSTer cada jogo abre **num motor novo** (`sem_troca`): a troca no mesmo processo manda `CMD_CLOSE` e a
conexão do jogo novo não volta (TV na tela de espera do Groovy).

## Protocolo (UDP 32100)

`CMD_CLOSE=1` · `CMD_INIT=2` (`[2, compressão, taxa do som, canais]`) · `CMD_SWITCHRES=3` (26 bytes: `f64 pclock MHz`,
8×`u16` hactive…vtotal, `u8` entrelaçado) · `CMD_BLIT_VSYNC=6` (`[6, quadro u32, vsync u16]` + pixels em pacotes de
1472, só o último menor). Resposta a cada INIT/quadro: 13 bytes (`quadro_pedido u32, linha_pedida u16, quadro_tv u32,
linha_tv u16, bits u8`). Pixels em **BGR** (azul primeiro, como o GroovyMAME): RGB troca amarelo por azul.
O `vsync` do quadro só volta na resposta (não muda nada na TV).

## Medido no aparelho (dez/2026)

- **Modo novo no meio do jogo = salto de sincronismo visível.** Nunca ajuste a velocidade da TV durante o jogo.
- **A fração fina do PLL (`K`) só vale ao abrir a conexão** (INIT + modo): pedido de ±167 ppm mediu +146/−179 ppm
  reabrindo; sem reabrir, a TV ignora.
- **Ao abrir, a varredura recomeça igual:** quadro 0, linha 241, ~20 ms depois de abrir (quadro 0 começa ~5 ms após
  abrir, ±0,4 ms). Dá para alinhar a fase escolhendo a hora de abrir.
- Relógios do PC e do MiSTer diferem dezenas de ppm. TV de 15 kHz só aceita ~57–61 Hz (`HZ_DA_TV`): 72 Hz = listras.
- Envio de um quadro 320×240 sem compressão: ~1,7 ms; piso da composição do Windows até a TV: ~2,6 ms.

## Operação

```sh
python .claude/skills/mister-groovy/destravar.py 192.168.0.12      # INIT + CLOSE: destrava o Groovy
cd shmupx-mister-link && SHMUPX_TESTE_MISTER=192.168.0.12 cargo test -q -- --ignored groovy_abre_e_volta_ao_menu   # volta ao menu e confere
```

- **Quem envia morreu sem `CMD_CLOSE`** (teste interrompido): o MiSTer pode ficar preso no Groovy e ignorar o
  `load_core` do menu. Rode `destravar.py` e depois o teste do menu. Para parar um teste de envio, prefira deixá-lo
  terminar; se matar o processo, destrave em seguida.
- Testes que ligam o Groovy na TV (`mede_a_velocidade_da_tv`, `velocidade_ao_reconectar` em `groovy.rs`): peça ao
  usuário antes (“pode mandar”).
- Fontes de referência (só leitura, sem copiar código GPL para o Client): GroovyMAME tag do `upstream.env`
  `src/osd/modules/render/drawnogpu.cpp`; `psakhis/Main_MiSTer` `support/groovy/groovy.cpp` e `pll.cpp` (via `gh api`).
- No MiSTer nativo, run só de jogo validado pela memória (skill `mapa-de-memoria`); o resto é Training.
