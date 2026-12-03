"""Libera uma versão do ShmupX Client para Windows: envia ao S3 o instalador e o ShmupX Portable, cria
releases/{v} liberada e o aviso no sininho. O AppImage do Linux entra depois (publicar_linux.py).
Uso: python publicar_windows.py 0.1.N notas.json [--obrigatoria]
notas.json: {"titulo": "...", "features": ["..."], "fixes": ["..."]} (texto para o jogador).
O ShmupX Portable saiu do produto (commit 990e135): só o instalador é publicado; o Portable entra se o
arquivo existir, para versões que voltarem a tê-lo."""
import datetime, hashlib, json, os, subprocess, sys, urllib.error, urllib.request

RAIZ = "https://firestore.googleapis.com/v1/projects/shmupx-project-id/databases/(default)/documents"
BUCKET = "shmupx-frontend-prod-364037626379"
SITE = "https://www.shmupx.com/downloads/"
NSIS = "D:/tmp-build/target-client/release/bundle/nsis"
PORTATIL = "D:/tmp-build/target-client/release/bundle/portable"

versao, arquivo_notas = sys.argv[1], sys.argv[2]
obrigatoria = "--obrigatoria" in sys.argv
notas = json.load(open(arquivo_notas, encoding="utf-8"))
TITULO, FEATURES, FIXES = notas["titulo"], notas.get("features", []), notas.get("fixes", [])
TOKEN = os.environ.get("T") or subprocess.run(["gcloud", "auth", "print-access-token"], capture_output=True, text=True, check=True, shell=os.name == "nt").stdout.strip()

SETUP = f"{NSIS}/ShmupX_{versao}_x64-setup.exe"
PORTABLE = f"{PORTATIL}/ShmupX-Portable-{versao}.exe"
ARQUIVOS = {SETUP: f"ShmupX-Setup-{versao}.exe"}
if os.path.isfile(PORTABLE):
    ARQUIVOS[PORTABLE] = f"ShmupX-Portable-{versao}.exe"


def s(v): return {"stringValue": v}
def b(v): return {"booleanValue": v}
def i(v): return {"integerValue": str(v)}
def t(v): return {"timestampValue": v}
def m(d): return {"mapValue": {"fields": d}}
def lista(xs): return {"arrayValue": {"values": [s(x) for x in xs]}} if xs else {"arrayValue": {}}


def pedir(metodo, caminho, corpo=None):
    req = urllib.request.Request(f"{RAIZ}/{caminho}", data=json.dumps(corpo).encode() if corpo else None, method=metodo,
                                 headers={"Authorization": f"Bearer {TOKEN}", "Content-Type": "application/json"})
    with urllib.request.urlopen(req) as r:
        return json.loads(r.read() or b"{}")


assert os.path.isfile(SETUP) and os.path.isfile(SETUP + ".sig"), "falta o instalador ou a assinatura"
sha_portatil = None
if PORTABLE in ARQUIVOS:
    assert os.path.isfile(PORTABLE + ".sha256"), "falta o SHA-256 do Portable"
    sha_portatil = open(PORTABLE + ".sha256", encoding="utf-8").read().split()[0].lower()
    assert sha_portatil == hashlib.sha256(open(PORTABLE, "rb").read()).hexdigest(), "o SHA-256 do Portable não confere"
try:
    atual = pedir("GET", f"releases/{versao}").get("fields", {})
except urllib.error.HTTPError as e:
    if e.code != 404:
        raise
    atual = {}
assert atual.get("status", {}).get("stringValue", "draft") == "draft", "a versão já foi liberada"

segredo = json.loads(subprocess.run(["bao", "kv", "get", "-format=json", "-mount=shmupx", "infra/aws"], capture_output=True, check=True,
                                    env={**os.environ, "BAO_ADDR": os.environ.get("BAO_ADDR", "http://127.0.0.1:8200")}).stdout)["data"]["data"]
env_aws = {**os.environ, "AWS_ACCESS_KEY_ID": segredo["AWS_ACCESS_KEY_ID"], "AWS_SECRET_ACCESS_KEY": segredo["AWS_SECRET_ACCESS_KEY"], "AWS_DEFAULT_REGION": "us-east-1"}
for local, nome in ARQUIVOS.items():
    subprocess.run(["aws", "s3", "cp", local, f"s3://{BUCKET}/downloads/{nome}", "--content-type", "application/octet-stream",
                    "--content-disposition", f'attachment; filename="{nome}"', "--cache-control", "public,max-age=31536000,immutable",
                    "--only-show-errors"], check=True, env=env_aws)
    print("enviado", nome)

agora = datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")
sig = open(SETUP + ".sig", encoding="utf-8").read().strip()
campos = {
    "version": s(versao), "title": s(TITULO), "mandatory": b(obrigatoria),
    "installer": m({"url": s(SITE + ARQUIVOS[SETUP]), "signature": s(sig), "size": i(os.path.getsize(SETUP))}),
    **({"portable": m({"url": s(SITE + ARQUIVOS[PORTABLE]), "sha256": s(sha_portatil), "size": i(os.path.getsize(PORTABLE))})} if sha_portatil else {}),
    "status": s("scheduled"), "lead": s("urgent"), "scheduledAt": t(agora), "releaseAt": t(agora),
    "features": lista(FEATURES), "fixes": lista(FIXES), "rules": lista([]), "scripts": lista([]),
    "auto": atual.get("auto", m({})), "autoUpdate": b(True), "notesOnly": b(False),
    "emailStatus": s("skipped"), "emailsSent": i(0), "createdAt": atual.get("createdAt", t(agora)), "updatedAt": t(agora),
}
pedir("PATCH", f"releases/{versao}?" + "&".join(f"updateMask.fieldPaths={c}" for c in campos), {"fields": campos})
print(f"ok releases/{versao}")
aviso = {
    "kind": s("release"), "title": s(f"ShmupX Client {versao}: {TITULO}"), "summary": s("Disponível agora."),
    "createdAt": t(agora), "version": s(versao), "mandatory": b(obrigatoria),
    "features": lista(FEATURES), "fixes": lista(FIXES), "rules": lista([]), "scripts": lista([]),
    "hidden": b(False), "releaseAt": t(agora),
}
pedir("PATCH", f"notifications/release-{versao}?" + "&".join(f"updateMask.fieldPaths={c}" for c in aviso), {"fields": aviso})
print(f"ok: {versao} liberada (Windows{', obrigatória' if obrigatoria else ''}) e aviso publicado")
