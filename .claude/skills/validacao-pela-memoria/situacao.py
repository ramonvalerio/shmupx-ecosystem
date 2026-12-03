"""Situação dos jogos publicados pelo Lab: validação pela memória e treino em dupla online.

Cruza o catálogo público do backend (só jogos publicados) com o que está no código:
  - ROM do jogo (catálogo de ROMs do Lab): jogo de emulador;
  - shmupx-client/src-tauri/jogos-pela-memoria.json: run validada pela memória;
  - shmupx-engine/plugins/shmupx/maps/<rom>.lua e states/<rom>/shmupx_ranked.sta;
  - NETPLAY_GAMES em shmupx-client/src/data/netplay.ts: liberado para a dupla.

    python .claude/skills/validacao-pela-memoria/situacao.py          (rodar na raiz do shmupx-ecosystem)
    python .claude/skills/validacao-pela-memoria/situacao.py --json   (para outros scripts)
"""

import json
import re
import sys
import urllib.request
from pathlib import Path

BACKEND = "https://shmupx-backend-230979440400.us-central1.run.app"
ECO = Path(__file__).resolve().parents[3]
ENGINE = ECO.parent / "shmupx-engine"


def baixar(caminho: str):
    with urllib.request.urlopen(BACKEND + caminho, timeout=30) as r:
        return json.load(r)


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    publicados = baixar("/api/ranking/jogos")["jogos"]
    roms_lab = baixar("/api/client/roms")
    roms_padrao = json.loads((ECO / "shmupx-client/src-tauri/roms.json").read_text(encoding="utf-8-sig"))
    memoria = {m["game"]: m["rom"] for m in json.loads((ECO / "shmupx-client/src-tauri/jogos-pela-memoria.json").read_text(encoding="utf-8-sig"))}
    netplay_ts = (ECO / "shmupx-client/src/data/netplay.ts").read_text(encoding="utf-8")
    m = re.search(r"NETPLAY_GAMES\s*=\s*new Set<string>\(\[([^\]]*)\]", netplay_ts)
    dupla = set(re.findall(r'"([^"]+)"', m.group(1))) if m else set()

    linhas = []
    for jogo in sorted(publicados, key=lambda j: j["titulo"].lower()):
        gid = jogo["jogo_id"]
        rom = memoria.get(gid)
        emulador = gid in roms_lab or gid in roms_padrao
        linhas.append({
            "jogo": gid,
            "titulo": jogo["titulo"],
            "emulador": emulador,
            "rom": rom,
            "memoria": rom is not None,
            "mapa": bool(rom) and (ENGINE / f"plugins/shmupx/maps/{rom}.lua").exists(),
            "estado_ranked": bool(rom) and (ENGINE / f"states/{rom}/shmupx_ranked.sta").exists(),
            "dupla": gid in dupla,
        })

    if "--json" in sys.argv:
        print(json.dumps(linhas, ensure_ascii=False, indent=1))
        return

    sim = lambda v: "sim" if v else "-"
    print(f"{'Jogo':28} {'ROM':10} {'Emul.':6} {'Memória':8} {'Mapa':5} {'.sta':5} {'Dupla':6}")
    for l in linhas:
        print(f"{l['titulo'][:28]:28} {(l['rom'] or '-'):10} {sim(l['emulador']):6} {sim(l['memoria']):8} {sim(l['mapa']):5} {sim(l['estado_ranked']):5} {sim(l['dupla']):6}")
    falta = [l["titulo"] for l in linhas if l["memoria"] and not l["dupla"]]
    print(f"\nPela memória e fora da dupla ({len(falta)}): {', '.join(falta) or 'nenhum'}")
    sem_memoria = [l["titulo"] for l in linhas if l["emulador"] and not l["memoria"]]
    if sem_memoria:
        print(f"De emulador sem validação pela memória: {', '.join(sem_memoria)}")
    print(f"Dupla fora do catálogo publicado: {', '.join(sorted(dupla - {l['jogo'] for l in linhas})) or 'nenhum'}")


if __name__ == "__main__":
    main()
