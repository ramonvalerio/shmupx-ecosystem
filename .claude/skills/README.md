# Skills do ShmupX (Claude Code)

Tarefas de rotina com os comandos exatos, os arquivos-chave e as armadilhas já conhecidas. Cada pasta tem um
`SKILL.md` (carregado quando a tarefa pede) e, quando vale, scripts prontos. A pasta fica no `shmupx-ecosystem` e
aparece também em `D:\repos\ShmupX_Services\.claude\skills` (junção), para as sessões abertas na raiz do workspace;
o mapa do workspace é o `D:\repos\ShmupX_Services\CLAUDE.md`.

| Skill | Para quê | Scripts |
|---|---|---|
| `english-codebase` | padrão de inglês em tudo que é implementado no ecosystem e no engine: nomes, scripts, código, comentários, commits | — |
| `client-testes` | testes Rust (com o manifesto Common Controls 6), tipos e interface | `rodar.sh` |
| `client-prod` | abrir o Client em produção neste PC | — |
| `client-release` | versão, instalador/Portable do Windows, AppImage do Linux, publicação | `build-windows.ps1`, `publicar_windows.py`, `publicar_linux.py` |
| `lite-apk` | APK do ShmupX Lite (Android) e o download dele | `validar_apk.py`, `subir_apk.py` |
| `site-deploy` | publicar o www.shmupx.com (shmupx-frontend) | `publicar_site.py` |
| `engine` | ShmupX Engine: patches, plugin, build, release, levar ao Client | — |
| `roms` | `roms.json`, catálogo de ROMs do Lab, jogo novo de emulador | — |
| `mapa-de-memoria` | runs validadas pela memória: mapa novo ou melhorar um existente | — |
| `validacao-pela-memoria` | situação dos jogos publicados (memória, dupla online) e certificar a dupla | `situacao.py`, `dupla.sh` |
| `ranking-run-fix` | achar uma run no banco pelo placar e corrigir o PROGRESSO (loop, fase, zerou) | `run_progress.py` |
| `mister-groovy` | TV pelo MiSTer (core Groovy): protocolo, destravar, menu, medidas | `destravar.py` |
| `tv-mister-steam` | protótipo de jogo da Steam na TV do MiSTer e o que já foi medido | — |

Ao aprender algo novo numa dessas tarefas (comando, armadilha, medida), atualize a skill: é isso que evita
redescobrir na próxima vez.
