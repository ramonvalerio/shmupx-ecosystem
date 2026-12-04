---
name: client-testes
description: Rodar os testes do ShmupX Client (Rust do src-tauri, interface e tipos). Use sempre que for compilar ou testar o Client depois de mudar código, ou rodar um teste ignorado que usa hardware deste PC (MiSTer, jogo aberto, monitor).
---

# Testes do ShmupX Client

## Rust (`shmupx-client/src-tauri`)

`cargo test` sozinho fecha com `0xc0000139` (o Tauri pede Common Controls 6 e o exe de teste não tem manifesto).
Use o script, que compila, embute o manifesto e roda o executável:

```sh
.claude/skills/client-testes/rodar.sh                     # todos
.claude/skills/client-testes/rodar.sh groovy tv_janela    # filtro (módulos, nomes)
SHMUPX_TESTE_MISTER=192.168.0.12 .claude/skills/client-testes/rodar.sh --ignored <nome> --nocapture
```

- O caminho do exe fica em `$TMPDIR/shmupx-teste-exe.txt`: para rodar de novo sem recompilar, chame o exe direto.
- Teste longo (MiSTer, captura): rode em segundo plano e leia a saída no fim.
- `rustc` caiu com `STATUS_STACK_BUFFER_OVERRUN` ao recompilar dependências: é passageiro, o script tenta de novo.
- Mudou feature do crate `windows` no `Cargo.toml`: recompila tudo (alguns minutos).
- Testes `#[ignore]` mexem em hardware: avise o usuário antes (ligam o core Groovy na TV, trocam a taxa do monitor).

Replay das runs no motor deste PC (a reprodução toca em velocidade normal, sem avançar nem parar):
`SHMUPX_TEST_ENGINE=<motor> SHMUPX_TEST_ROMS=<roms> SHMUPX_TEST_STREAM=<stream.bin de 60 s ou mais> ... rodar.sh
--ignored replay_plays_at_match_speed --nocapture` (um `stream.bin` sai do `guard.py`, skill `mapa-de-memoria`).
Backend com banco de teste: emulador do Firestore em `~/.cache/firebase/emulators/*.jar`
(`java -jar <jar> --host=127.0.0.1 --port=8097`) e `FIRESTORE_EMULATOR_HOST=127.0.0.1:8097 cargo test -- --ignored`.

## Interface (`shmupx-client`)

```sh
npx tsc --noEmit -p .      # tipos
npm run test:ui            # node --test tests/ui-state.test.mjs
```

Não há configuração de ESLint no projeto.

## Prévia de layout sem abrir o Client

Para conferir alinhamento e larguras (topo, sala): um HTML solto no scratchpad que liga os CSS de
`shmupx-client/src` por `file://` com a marcação mínima (`main.client-shell` > `nav.navigation-rail`,
`header.client-topbar`, `div.client-content` > `.client-workspace` > `.room-stage` > `.room-stage-view` >
`.game-room`), fotografado pelo Edge em várias larguras (1180, 1366, 1920):
`msedge.exe --headless=new --hide-scrollbars --allow-file-access-from-files --user-data-dir=D:/tmp-build/edge-preview --window-size=1366,260 --screenshot=<saida.png> file:///<mock.html>`.

- A Share Tech não carrega por `file://` (o CSS aponta para `/fonts/...`): declare no mock um `@font-face` com o
  caminho completo de `public/fonts/ShareTech-Regular.ttf` e force-o em `*`. Com a fonte de reserva, mais larga, a
  folga entre texto e ícones sai errada.

## Outros crates

`shmupx-mister-link`: `cargo test` normal (sem Tauri). Ignorados precisam de `SHMUPX_TESTE_MISTER=<ip>`.
