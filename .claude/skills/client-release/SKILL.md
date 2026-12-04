---
name: client-release
description: Gerar e publicar uma versão do ShmupX Client (subir a versão, instalador e Portable do Windows, AppImage do Linux, S3, releases/{v} e aviso no sininho). Use quando o usuário pedir build, instalador, lançar ou publicar uma versão do Client. Sem pedido explícito, não gere nem publique.
---

# Versão do ShmupX Client

Regras do dono: só a versão mais nova é lançada (nunca downgrade); o site mostra só a última; sem pedido, nada de
instalador nem release. Commits como `Ramon Valerio <ramonvalerios@gmail.com>`, direto na `main`, só os seus hunks.
Todos os workflows do repositório são `workflow_dispatch`: push na `main` não dispara build.

## 1. Versão (um commit)

`shmupx-client/src-tauri/tauri.conf.json` (`"version"`), `shmupx-client/src-tauri/Cargo.toml` (`version`) e o
bloco `name = "shmupx-client"` do `Cargo.lock` da raiz. Commit `ShmupX Client 0.1.N` e push.

## 2. Linux (Actions, em paralelo)

```sh
gh workflow run client-linux.yml --ref main         # ~25 min; só AppImage (sem .deb)
gh run download <id> -n shmupx-client-linux -D D:/tmp-build/linux-<v>
```

## 3. Windows (local)

```powershell
pwsh -NoProfile -File .claude/skills/client-release/build-windows.ps1 -Versao 0.1.N   # ~10 min; log no fim
# a cópia principal tem mudanças de outros agentes? versão num worktree e:
#   ... build-windows.ps1 -Versao 0.1.N -Client D:\repos\ShmupX_Services\<worktree>\shmupx-client
```

Instalador assinado + `.sig` em `D:\tmp-build\target-client\release\bundle\nsis`, Portable + `.sha256` em `...\portable`.
Conferir o motor dentro: `"C:\Program Files\7-Zip\7z.exe" l <setup.exe> | findstr shmupx-engine.exe` (a 0.1.13 saiu sem).
Motor novo na versão: extrair `bin\engine\shmupx-engine.exe` do setup e `usr\lib\ShmupX\bin\engine\shmupx-engine.exe` do
AppImage (`7z e`), conferir que o SHA-256 é igual nos dois e procurar no exe uma string do recurso novo
(`grep -c <texto> shmupx-engine.exe`). Os pacotes baixam a `windows-latest` na hora do build: esperar o build da
`main` do shmupx-engine terminar antes.

Tempos medidos (0.1.38): motor na `main` com mudança só em `src/emu` ~8 min; instalador do Windows ~8 min;
AppImage ~10 min (os dois em paralelo). O Windows pode ser publicado antes do Linux ficar pronto.

## 4. Publicar

Notas em JSON (`{"titulo": "...", "features": [...], "fixes": [...]}`), texto para o jogador, sem termos técnicos.

```sh
python .claude/skills/client-release/publicar_windows.py 0.1.N notas.json [--obrigatoria]
python .claude/skills/client-release/publicar_linux.py 0.1.N D:/tmp-build/linux-<v>     # depois do Windows
curl -s https://www.shmupx.com/api/client/downloads                                   # confere o site
```

Os scripts leem o token do Firestore (`gcloud auth print-access-token`) e a AWS do OpenBao (`shmupx/infra/aws`).
A versão só aparece no site e na atualização automática com `installer`/`linuxInstallers` anexados e `notesOnly=false`.

## Armadilhas

- Motor mudou a dupla online (netplay)? Os dois jogadores precisam do mesmo build, e quem fica na versão anterior não
  joga em dupla com quem atualizou: considerar `--obrigatoria` e perguntar ao usuário.
- Jogo novo em `NETPLAY_GAMES` que depende do motor novo vai junto com o instalador, nunca só pela interface
  (`publicar-interface.ps1`).

- Textos do instalador (`src-tauri/windows/*.nsh`) **sem BOM** (o Tauri põe; dois BOMs quebram o makensis).
- C: quase cheio: o script põe `TEMP`/`TMP` e `CARGO_TARGET_DIR` no D:.
- Chave do updater: `shmupx/updater` no OpenBao. Nunca gerar outra (Clients instalados recusariam a atualização).
- OpenBao selado (`503 Vault is sealed`, o script acusa "nada em shmupx/client"): pedir ao usuário para rodar
  `& "$env:USERPROFILE\.openbao\desbloquear.ps1"` (pede a chave dele) antes do build.
