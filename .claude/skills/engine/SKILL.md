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
3. Client em prod/instalador: `shmupx-client/scripts/prepare-bundle.ps1` baixa a `windows-latest` (confere o SHA-256)
   para `src-tauri/bundle/engine/`. Puxar o motor novo: `npm run prod:motor` (`prod.ps1 -Preparar` refaz o bundle).
4. Instaladores (Windows e Linux pelo Wine) levam `engine/`: conferir `engine\shmupx-engine.exe` no pacote (skill `client-release`).

## Plugin `shmupx` (`plugins/shmupx/`)

- `init.lua`: telemetria (eventos `SHMUPX {...}` na saída padrão) e comandos pela entrada padrão: `trocar` (jogo novo
  na mesma janela; campos `rom=`, `arg=`, `padrao=<opção>` volta ao padrão, `env=`) e `sair`. Opção desconhecida no
  `padrao` é ignorada.
- `maps/<rom>.lua`: mapas de memória (skill `mapa-de-memoria`). `caravana.lua`: modo Caravan.
- No Client: opções que mudam de jogo para jogo ficam em `OPCOES_DA_PARTIDA` (`steam/emulador.rs`); opção nova que
  varia por partida entra lá, senão o valor do jogo anterior fica no jogo trocado.

## Conferir rápido

```sh
D:/repos/ShmupX_Services/shmupx-engine/dist/teste/shmupx-engine.exe -showusage | grep -i <opção>
```

Opções de giro: `-ror -rol -autoror -autorol -flipx -flipy`. Na TV do MiSTer: skill `mister-groovy`.
Ranked trava tudo com prioridade máxima (`emu_options::apply_shmupx_locks`); a troca de jogo desfaz as travas
(`revert_shmupx_locks`, patch 0013).
