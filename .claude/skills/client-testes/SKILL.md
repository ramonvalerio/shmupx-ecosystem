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

## Interface (`shmupx-client`)

```sh
npx tsc --noEmit -p .      # tipos
npm run test:ui            # node --test tests/ui-state.test.mjs
```

Não há configuração de ESLint no projeto.

## Outros crates

`shmupx-mister-link`: `cargo test` normal (sem Tauri). Ignorados precisam de `SHMUPX_TESTE_MISTER=<ip>`.
