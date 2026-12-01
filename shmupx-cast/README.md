# shmupx-cast

Relay da transmissão da partida (modo telespectador do ShmupX Client). Quem joga a ranked no ShmupX
Emulator manda, em pedaços, o `stream.bin` que o motor grava (controles de cada quadro e quadros-chave;
formato em `shmupx-engine/docs/TRANSMISSAO.md`). Quem assiste recebe o cabeçalho e tudo desde o último
quadro-chave completo, e depois o que chegar (long-poll de até 25 s). Rotas na documentação de
`src/main.rs`.

O estado fica na memória: o serviço roda numa instância só (`--max-instances 1`), e todo mundo fala com
o mesmo processo. Cada transmissão guarda a partir do penúltimo quadro-chave completo (alguns MB) e some
60 s depois do último envio ou 2 min depois do fim.

## Publicar

```powershell
gcloud run deploy shmupx-cast --source . --region us-central1 --max-instances 1 --concurrency 1000 `
  --timeout 60 --memory 512Mi --allow-unauthenticated --set-env-vars FIREBASE_PROJECT_ID=shmupx-project-id --quiet
```

Endereço: `https://shmupx-cast-230979440400.us-central1.run.app` (o Client usa esse por padrão; outro
endereço no build com `SHMUPX_CAST_URL`).

## Testar

```powershell
cargo build
$env:SHMUPX_CAST_SEM_LOGIN = "1"   # aceita "Bearer teste:<uid>" (nunca no Cloud Run)
target\debug\shmupx-cast.exe        # porta 8090
python tests\relay_test.py
```
