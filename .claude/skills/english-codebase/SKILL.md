---
name: english-codebase
description: Engineering language standard for the ShmupX repositories shmupx-ecosystem (Client/Tauri, Lab, backend, Lite, site, cast) and shmupx-engine (MAME patches, src/emu, Lua plugin, tools, workflows). Everything implemented is written in English to big-tech industry standards - file and folder names, script names, identifiers, Rust, TypeScript, Lua, C++, Python, PowerShell, shell, comments, logs, commits, branches and PRs. Use before writing, renaming or reviewing any code, script, file, comment, commit or pull request in those repositories.
---

# English codebase standard

All work implemented in `shmupx-ecosystem` and `shmupx-engine` is written in **English**, following the conventions
of large software companies (Google, Microsoft, Meta style guides and each language's official guidelines).
Conversation with the user stays in Portuguese; the code, and everything around it, does not.

## What must be in English

| Area | Examples |
|---|---|
| File and folder names | `match_session.rs`, `InviteDialog.tsx`, `idle_loop.lua`, `tools/determinism/` |
| Script names | `publish-site.py`, `run-tests.sh`, `Build-Installer.ps1` |
| Identifiers | variables, functions, types, modules, enums, constants, Tauri commands, events, JSON fields |
| Source code | Rust, TypeScript/React, Lua, C++, Python, PowerShell, shell, GitHub Actions YAML |
| Comments | line comments, doc comments (`///`, `/** */`, `---@param`), TODOs |
| Logs and technical errors | `log::warn!("netplay: input queue overflow, dropping frame {frame}")` |
| CLI options, env vars, config keys | `-shmupx_cast_out`, `SHMUPX_PROFILE`, `matchTimeoutMs` |
| Tests | test names, fixtures, snapshot files |
| Git | branch names, commit messages, PR titles and descriptions |
| New technical docs | `docs/*.md`, READMEs, ADRs, new skills (folder, scripts, `SKILL.md`) |

## What stays in Portuguese

- **Text the player sees** (UI labels, modals, toasts, the Lite app, the site). That is product copy, not code: it
  goes through the Client's i18n (`shmupx-client/src/i18n.tsx`, `i18nMessages.ts`; pt-BR source string as the key,
  English in `ENGLISH`). Keep using that system; never hard-code player text outside it in new components.
  Player messages stay free of technical terms (the technical part goes to the English log).
- **Chat replies to the user.**
- Existing Portuguese documents edited in small steps: keep one language per document. Translate a document as a
  whole, in its own change, instead of mixing languages inside it.

## Per-language conventions

- **Rust**: Rust API Guidelines; `rustfmt` default style and `cargo clippy` clean. `snake_case` modules, files,
  functions and variables; `UpperCamelCase` types and traits; `SCREAMING_SNAKE_CASE` constants. Public items get
  `///` doc comments; errors carry context (`"failed to open save state {path}: {err}"`).
- **TypeScript / React**: `strict` TypeScript (`tsc` must pass). `camelCase` variables and functions, `PascalCase`
  components, types and component files (`MatchLobby.tsx`), other modules `camelCase.ts` like the existing ones
  (`desktopFeel.ts`). Hooks start with `use`. Booleans read as predicates (`isHost`, `hasInvite`).
- **Lua (MAME plugin)**: `snake_case` locals, functions and files (`maps/<rom>.lua` keeps the ROM name); `local` by
  default; LuaLS annotations (`---@param frame integer`) on public functions.
- **C++ (MAME patches, `src/emu/shmupx_*`)**: follow the surrounding MAME style - tabs, `snake_case`, `m_` prefix
  for members, `shmupx_` prefix for our own files and symbols. New patches: `NNNN-shmupx-<english-kebab-case>.patch`
  (for example `0027-shmupx-idle-loop-skip.patch`).
- **Python**: PEP 8, `snake_case` files and functions, type hints, `argparse` with English help text.
- **PowerShell**: approved `Verb-Noun` function names, `PascalCase` parameters; script files in `kebab-case.ps1`
  like the npm scripts that call them.
- **Shell**: `kebab-case.sh`, `set -euo pipefail`, `snake_case` locals, `UPPER_CASE` environment variables.
- **GitHub Actions**: workflow files, job ids, step names and `inputs` in English (`certify-netplay.yml`,
  `engine_run_id`).

## Comments

- Explain **why**, not what the code already says. Complete sentences, present tense, no filler.
- No commented-out code; delete it (git keeps history).
- `TODO:` / `FIXME:` with a concrete action, and an issue link when there is one.
- Keep emulation facts precise: name the CPU, frame, address or register (`// 68EC020 polls 0x200040 until vblank`).

## Git

- **Branches**: `<type>/<short-kebab-description>` - `feat/netplay-invite-in-chat`, `fix/f3-tilemap-on-load`,
  `perf/es5510-codegen`.
- **Commits**: Conventional Commits, imperative mood, subject up to ~72 characters:
  `feat(netplay): skip Darius Gaiden idle loop on the 68EC020`. Body explains why and lists measurements.
  Keep the author and the `Co-Authored-By` trailer required by the workspace rules.
- **PRs**: English title in the same style; description with *Summary*, *Why*, *Testing* (commands run, results,
  certification runs).

## Domain glossary (Portuguese -> English)

Use these terms so names stay consistent across both repositories:

| Portuguese | English |
|---|---|
| dupla online | netplay (online co-op) |
| anfitrião / convidado | host / guest |
| convite | invite |
| certificar / certificação | certify / certification |
| validação pela memória | memory-based validation |
| mapa de memória | memory map |
| estado, save state | save state |
| estado inicial ranked | ranked start state |
| treino / ranked / ao vivo | training / ranked / live |
| ficha | credit |
| partida | match |
| sala | room |
| jogador | player |
| pontuação / placar | score / leaderboard |
| motor | engine |
| transmissão / telespectador | cast / spectator |
| quadro / quadro refeito | frame / re-simulated frame (rollback) |
| laço de espera | idle loop |
| igualdade (de save states) | determinism check |
| perfil / perfilador | profiling / profiler |
| caravana | caravan |
| trocar (de jogo) / sair | switch game / quit |
| controle | controller |
| instalador / portátil | installer / portable |
| publicar / validar | publish / validate |
| bandeja | system tray |

## Existing Portuguese code

The repositories still have Portuguese names (`chat.rs` is fine, but `bandeja.rs`, `inicio.rs`, `OPCOES_DA_PARTIDA`,
`tools/igualdade`, `certificar.ps1`, `plugins/shmupx/caravana.lua`, the `trocar`/`sair` plugin commands...).

- **New code is always English**, even inside a file that is still Portuguese.
- Rename existing names only in a **dedicated refactor change** (`refactor: rename bandeja module to tray`), never
  mixed with a behavior change, and only when asked or when the file is already being rewritten.
- **Contracts need a migration, not a rename.** Anything another process, version or machine depends on - Tauri
  commands and events, plugin stdin commands and `SHMUPX {...}` telemetry fields, engine CLI options, environment
  variables, backend routes and Firestore fields, persisted JSON/config keys, OpenBao keys, workflow inputs, paths
  used by installers - must accept the old and the new name until every Client in the wild has moved
  (see the `client-release` and `engine` skills), and only then drop the old one.

## Checklist before committing

1. Every new or renamed file, folder, script and identifier is in English and follows the conventions above.
2. Every new comment, log line and technical error message is in English.
3. Player-facing text went through i18n, in plain language.
4. No contract was renamed without accepting the old name.
5. Branch, commit message and PR are in English (Conventional Commits).
