---
name: lite-apk
description: Gerar e disponibilizar o APK do ShmupX Lite (Android, shmupx-mobile): subir a versão, rodar o workflow mobile-android, validar o APK, enviar ao S3 e atualizar o cartão do Android na página de Download. Use quando o usuário pedir APK novo, atualizar o Lite ou o download do Android.
---

# ShmupX Lite (Android)

O Lite é um controle remoto (salas, chat, ranking, Play no PC e no MiSTer); o jogo nunca roda no celular.
Ele importa `shmupx-client/src` pelo alias `@client`: mudanças no Client só chegam ao celular com APK novo.

## 1. Versão (um commit, push na main)

`shmupx-mobile/package.json`, `shmupx-mobile/package-lock.json` (linhas 3 e 9), `shmupx-mobile/src-tauri/tauri.conf.json`,
`shmupx-mobile/src-tauri/Cargo.toml` e o bloco `name = "shmupx-mobile"` do `Cargo.lock` da raiz. Commit `ShmupX Lite 0.1.N`.

## 2. Build (só pelo Actions: este PC não tem SDK do Android)

```sh
gh workflow run mobile-android.yml --ref main          # ~12 min
gh run view <id> --json status,conclusion
gh run rerun <id> --failed                              # HTTP 429 do Maven Central no Gradle: é do runner, rode de novo
gh run download <id> -n shmupx-lite-android -D D:/tmp-build/lite-0.1.N   # vem .apk e .aab
```

## 3. Validar e enviar

```sh
python .claude/skills/lite-apk/validar_apk.py D:/tmp-build/lite-0.1.N/ShmupX-Lite-0.1.N.apk 0.1.N
python .claude/skills/lite-apk/subir_apk.py  D:/tmp-build/lite-0.1.N/ShmupX-Lite-0.1.N.apk 0.1.N
```

O APK é assinado só com v2/v3 (sem `META-INF/*.RSA`): é normal. Chave: OpenBao `shmupx/android`; **nunca gerar outra**
(o Android recusa atualização assinada com chave diferente).

## 4. Site

No `shmupx-frontend`, `src/pages/Download/Index.jsx`: constante `ANDROID` (`version` e `url`). PR na `develop`,
merge e publicação pela skill `site-deploy`. Só publique o site depois do APK no S3 (senão o botão dá 404).

## Armadilhas

- `targetSdk` fica em 36 (`android/assinar.py` baixa no CI): com 37, o Android 17 pede permissão de rede local e as
  conexões com o MiSTer caem em silêncio.
