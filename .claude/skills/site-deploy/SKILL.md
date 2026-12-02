---
name: site-deploy
description: Publicar o site www.shmupx.com (repositório shmupx-frontend), por exemplo depois de mudar a página de Download. Use quando uma mudança no shmupx-frontend precisar ir ao ar.
---

# Publicar o site (shmupx-frontend)

Repositório separado: `D:\repos\ShmupX_Services\shmupx-frontend`, fluxo por PR na `develop` (merge automático, sem pedir).

```sh
cd D:/repos/ShmupX_Services/shmupx-frontend
git checkout -b feat/<assunto> && git commit ... && git push -u origin feat/<assunto>
gh pr create --base develop --title "..." --body "..."      # fim do corpo: 🤖 Generated with [Claude Code](https://claude.com/claude-code)
gh pr merge <n> --merge && git checkout develop && git pull -q origin develop
python D:/repos/ShmupX_Services/shmupx-ecosystem/.claude/skills/site-deploy/publicar_site.py
```

O script: lê o `VITE_GOOGLE_CLIENT_ID` público do bundle no ar, roda `vite build`, envia `dist/assets` (imutável) e o
`index.html` (`no-cache`) ao S3 e limpa o cache do CloudFront (`E30ZYCLQBY4WFS`). Depois confere que o bundle novo
está no ar. Só `assets` e `index.html` vão: o resto da pasta `dist` (emulador, ícones) fica como está.

## Página de Download

`src/pages/Download/Index.jsx`: Windows e Linux vêm do backend (`/api/client/downloads`, com `FALLBACK` local);
o Android é a constante `ANDROID` (versão própria do Lite). Arquivos grandes (instaladores, APK) vão direto ao S3
em `downloads/`, nunca pelo build do site.
