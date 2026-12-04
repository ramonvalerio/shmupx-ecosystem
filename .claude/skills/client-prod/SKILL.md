---
name: client-prod
description: Abrir o ShmupX Client em produção neste PC (npm run prod, como o app instalado) para o usuário testar uma mudança, ou trazer a janela do Client para a frente. Use quando o usuário pedir para abrir o Client/Tauri em prod ou testar como produção.
---

# Abrir o ShmupX Client em produção

Validar sempre como produção (`npm run prod`: build release, recursos do instalador, fora do terminal), não só
`dev:prod`. Tudo o que se faz nele (chat, runs, perfil) vale para os jogadores reais.

```powershell
Set-Location D:\repos\ShmupX_Services\shmupx-ecosystem\shmupx-client
Get-Process shmupx-client, shmupx-engine -ErrorAction SilentlyContinue | Stop-Process -Force
npm run prod 2>&1 | Select-Object -Last 3          # compila (1–3 min) e abre
npm run prod:motor                                  # o mesmo, baixando antes o último ShmupX Engine
```

- **Instância única:** com um Client aberto (mesmo na bandeja), abrir outro só traz a janela dele. Para ver um
  build novo, feche o anterior antes (comando acima).
- **Bandeja:** o X esconde a janela; o processo continua. Trazer para a frente sem recompilar:
  `Start-Process D:\repos\ShmupX_Services\shmupx-ecosystem\target\release\shmupx-client.exe`.
- **Log:** `%LOCALAPPDATA%\com.shmupx.client\logs` (no release só avisos e erros; `log::info!` não aparece).
- O build do `npm run prod` trava `target\release` enquanto o Client está aberto: gerar instalador ao mesmo
  tempo usa outra pasta (ver skill `client-release`).
- Mudança só de interface (sem Rust) chega aos jogadores sem instalador: `scripts/publicar-interface.ps1`.
- O `npm run prod` recopia `src-tauri\bundle\engine` por cima de `target\release\bin\engine`: plugin ou mapa
  de teste copiado no motor tem que ser copiado de novo depois (ou vir pelo release do motor, `prod:motor`).
- Configurações (`.env`) vêm do OpenBao (`shmupx/client`), nunca de arquivo; o script já lê.
