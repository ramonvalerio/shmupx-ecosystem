"""Envia o APK do ShmupX Lite ao S3 do site (downloads/ShmupX-Lite-<v>.apk) e confere a URL pública.
Uso: python subir_apk.py <arquivo.apk> 0.1.N"""
import json, os, subprocess, sys, urllib.request

apk, versao = sys.argv[1], sys.argv[2]
nome = f"ShmupX-Lite-{versao}.apk"
segredo = json.loads(subprocess.run(["bao", "kv", "get", "-format=json", "-mount=shmupx", "infra/aws"], capture_output=True, check=True,
                                    env={**os.environ, "BAO_ADDR": os.environ.get("BAO_ADDR", "http://127.0.0.1:8200")}).stdout)["data"]["data"]
env = {**os.environ, "AWS_ACCESS_KEY_ID": segredo["AWS_ACCESS_KEY_ID"], "AWS_SECRET_ACCESS_KEY": segredo["AWS_SECRET_ACCESS_KEY"], "AWS_DEFAULT_REGION": "us-east-1"}
subprocess.run(["aws", "s3", "cp", apk, f"s3://shmupx-frontend-prod-364037626379/downloads/{nome}",
                "--content-type", "application/vnd.android.package-archive", "--cache-control", "public,max-age=31536000,immutable",
                "--only-show-errors"], check=True, env=env)
url = f"https://www.shmupx.com/downloads/{nome}"
with urllib.request.urlopen(urllib.request.Request(url, method="HEAD")) as r:
    print(f"ok: {url} ({r.status})")
