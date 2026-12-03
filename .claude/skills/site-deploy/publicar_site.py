"""Publica o shmupx-frontend (rode dentro da pasta dele, na develop atualizada): build com o
VITE_GOOGLE_CLIENT_ID público do site no ar, envia dist/assets e index.html ao S3, limpa o cache do
CloudFront e confere o bundle no ar.
Uso: python publicar_site.py"""
import json, os, re, shutil, subprocess, time, urllib.request

SITE = "https://www.shmupx.com"
BUCKET = "s3://shmupx-frontend-prod-364037626379"


def baixar(url):
    with urllib.request.urlopen(url) as r:
        return r.read().decode("utf-8", "replace")


assert os.path.isfile("package.json") and "Download" in os.listdir("src/pages"), "rode na pasta do shmupx-frontend"
bundle = re.search(r"/assets/index-[A-Za-z0-9_-]+\.js", baixar(SITE + "/")).group(0)
cliente = re.search(r"[0-9]+-[a-z0-9]+\.apps\.googleusercontent\.com", baixar(SITE + bundle)).group(0)
shutil.rmtree("dist", ignore_errors=True)
subprocess.run("npx vite build", shell=True, check=True, env={**os.environ, "VITE_GOOGLE_CLIENT_ID": cliente}, stdout=subprocess.DEVNULL)
novo = re.search(r"/assets/index-[A-Za-z0-9_-]+\.js", open("dist/index.html", encoding="utf-8").read()).group(0)

seg = json.loads(subprocess.run(["bao", "kv", "get", "-format=json", "-mount=shmupx", "infra/aws"], capture_output=True, check=True,
                                env={**os.environ, "BAO_ADDR": os.environ.get("BAO_ADDR", "http://127.0.0.1:8200")}).stdout)["data"]["data"]
env = {**os.environ, "AWS_ACCESS_KEY_ID": seg["AWS_ACCESS_KEY_ID"], "AWS_SECRET_ACCESS_KEY": seg["AWS_SECRET_ACCESS_KEY"], "AWS_DEFAULT_REGION": "us-east-1"}
aws = lambda *a: subprocess.run(["aws", *a], check=True, env=env, capture_output=True, text=True)
aws("s3", "cp", "dist/assets", f"{BUCKET}/assets", "--recursive", "--cache-control", "public,max-age=31536000,immutable", "--only-show-errors")
aws("s3", "cp", "dist/index.html", f"{BUCKET}/index.html", "--content-type", "text/html", "--cache-control", "no-cache", "--only-show-errors")
# Chamado pelo Python (sem o Git Bash no meio), o "/" do caminho não é convertido.
aws("cloudfront", "create-invalidation", "--distribution-id", "E30ZYCLQBY4WFS", "--paths", "/index.html", "/")
print(f"enviado; bundle novo {novo}")
for _ in range(12):
    if novo in baixar(f"{SITE}/?x={time.time()}"):
        print("ok: o site no ar já serve o bundle novo")
        break
    time.sleep(10)
else:
    print("o cache ainda serve o bundle antigo; confira em alguns minutos")
