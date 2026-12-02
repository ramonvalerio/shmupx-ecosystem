"""Acrescenta o AppImage do Linux a uma versão do ShmupX Client já liberada no Windows: envia ao S3 e
grava linuxInstallers em releases/{v}, sem tocar nos outros campos.
Uso: python publicar_linux.py 0.1.N <pasta com ShmupX_<v>_amd64.AppImage e .sig>"""
import json, os, subprocess, sys, urllib.request

RAIZ = "https://firestore.googleapis.com/v1/projects/shmupx-project-id/databases/(default)/documents"
BUCKET, SITE = "shmupx-frontend-prod-364037626379", "https://www.shmupx.com/downloads/"
versao, pasta = sys.argv[1], sys.argv[2]
TOKEN = os.environ.get("T") or subprocess.run(["gcloud", "auth", "print-access-token"], capture_output=True, text=True, check=True, shell=os.name == "nt").stdout.strip()
local = f"{pasta}/ShmupX_{versao}_amd64.AppImage"
nome = f"ShmupX-{versao}.AppImage"
assert os.path.isfile(local) and os.path.isfile(local + ".sig"), f"falta {local} ou a assinatura"


def pedir(metodo, caminho, corpo=None):
    req = urllib.request.Request(f"{RAIZ}/{caminho}", data=json.dumps(corpo).encode() if corpo else None, method=metodo,
                                 headers={"Authorization": f"Bearer {TOKEN}", "Content-Type": "application/json"})
    with urllib.request.urlopen(req) as r:
        return json.loads(r.read() or b"{}")


atual = pedir("GET", f"releases/{versao}")["fields"]
assert atual["status"]["stringValue"] != "draft", f"a {versao} ainda não foi liberada no Windows"
segredo = json.loads(subprocess.run(["bao", "kv", "get", "-format=json", "-mount=shmupx", "infra/aws"], capture_output=True, check=True,
                                    env={**os.environ, "BAO_ADDR": os.environ.get("BAO_ADDR", "http://127.0.0.1:8200")}).stdout)["data"]["data"]
env_aws = {**os.environ, "AWS_ACCESS_KEY_ID": segredo["AWS_ACCESS_KEY_ID"], "AWS_SECRET_ACCESS_KEY": segredo["AWS_SECRET_ACCESS_KEY"], "AWS_DEFAULT_REGION": "us-east-1"}
subprocess.run(["aws", "s3", "cp", local, f"s3://{BUCKET}/downloads/{nome}", "--content-type", "application/octet-stream",
                "--content-disposition", f'attachment; filename="{nome}"', "--cache-control", "public,max-age=31536000,immutable", "--only-show-errors"],
               check=True, env=env_aws)
print("enviado", nome)
sig = open(local + ".sig", encoding="utf-8").read().strip()
campo = {"linuxInstallers": {"mapValue": {"fields": {"appimage": {"mapValue": {"fields": {
    "url": {"stringValue": SITE + nome}, "signature": {"stringValue": sig}, "size": {"integerValue": str(os.path.getsize(local))}}}}}}}}
pedir("PATCH", f"releases/{versao}?updateMask.fieldPaths=linuxInstallers", {"fields": campo})
print(f"ok: AppImage na releases/{versao}")
