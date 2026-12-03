"""Confere um APK do ShmupX Lite antes de publicar: zip íntegro, pacote com.shmupx.lite, versão,
assinatura (v2/v3) e arquiteturas.
Uso: python validar_apk.py <arquivo.apk> 0.1.N"""
import sys, zipfile

apk, versao = sys.argv[1], sys.argv[2]
z = zipfile.ZipFile(apk)
problemas = []
if z.testzip() is not None:
    problemas.append("zip corrompido")
nomes = z.namelist()
manifesto = z.read("AndroidManifest.xml") if "AndroidManifest.xml" in nomes else b""
if "com.shmupx.lite".encode("utf-16-le") not in manifesto:
    problemas.append("pacote com.shmupx.lite ausente no manifesto")
if versao.encode("utf-16-le") not in manifesto:
    problemas.append(f"versão {versao} ausente no manifesto")
if b"APK Sig Block 42" not in open(apk, "rb").read():
    problemas.append("sem bloco de assinatura v2/v3")
libs = sorted({n.split("/")[1] for n in nomes if n.startswith("lib/")})
print(f"dex: {sum(n.endswith('.dex') for n in nomes)}; arquiteturas: {libs}")
if problemas:
    sys.exit("APK com problema: " + "; ".join(problemas))
print(f"ok: {apk} é o ShmupX Lite {versao}, assinado")
