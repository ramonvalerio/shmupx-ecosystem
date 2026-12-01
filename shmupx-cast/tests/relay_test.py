"""Teste do relay contra um shmupx-cast local com SHMUPX_CAST_SEM_LOGIN=1 (porta 8090 por padrão).

    python tests/relay_test.py [http://127.0.0.1:8090]

Simula quem joga (cabeçalho, pedaços com KEYMARK/KEYDATA) e quem assiste (entrar, long-poll, fim).
"""
import json
import sys
import threading
import time
import urllib.error
import urllib.request

BASE = (sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8090") + "/v1"


def chamar(metodo, caminho, corpo=None, cabecalhos=None):
    req = urllib.request.Request(BASE + caminho, data=corpo, method=metodo, headers=cabecalhos or {})
    try:
        with urllib.request.urlopen(req, timeout=40) as r:
            return r.status, dict(r.headers), r.read()
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read()


def main():
    status, _, corpo = chamar("POST", "/casts", json.dumps({"game": "ddonpach"}).encode(),
                              {"authorization": "Bearer teste:jogador1", "content-type": "application/json"})
    assert status == 200, (status, corpo)
    c = json.loads(corpo)
    q = f"?key={c['key']}&session={c['session']}"
    cabecalho = b"H" * 30

    # sem quadro-chave completo: quem entra espera (aqui, sem resposta em 25 s seria 204)
    status, _, corpo = chamar("PUT", f"/casts/jogador1/bytes{q}&off=0", cabecalho + b"a" * 10, {"x-cast-header": "30"})
    assert status == 200 and json.loads(corpo)["next"] == 40, (status, corpo)

    resultado = {}

    def entrar():
        resultado["entrar"] = chamar("GET", "/casts/jogador1/watch")

    t = threading.Thread(target=entrar)
    t.start()
    time.sleep(0.5)
    # KEYMARK do quadro 7 no byte 40; KEYDATA completo no envio seguinte
    status, _, corpo = chamar("PUT", f"/casts/jogador1/bytes{q}&off=40", b"K" * 20, {"x-cast-marks": "40:7"})
    assert status == 200 and json.loads(corpo)["next"] == 60
    status, _, corpo = chamar("PUT", f"/casts/jogador1/bytes{q}&off=60", b"D" * 20, {"x-cast-ready": "7"})
    assert status == 200 and json.loads(corpo)["next"] == 80
    t.join()
    status, h, corpo = resultado["entrar"]
    assert status == 200, status
    assert corpo == cabecalho + b"K" * 20 + b"D" * 20, corpo
    assert h["x-cast-next"] == "80" and h["x-cast-start"] == "40", h
    sessao = h["x-cast-session"]

    # reenvio com sobreposição: só entra o que falta
    status, _, corpo = chamar("PUT", f"/casts/jogador1/bytes{q}&off=70", b"D" * 10 + b"e" * 5)
    assert status == 200 and json.loads(corpo)["next"] == 85, corpo
    # buraco: 409 com o próximo offset
    status, _, corpo = chamar("PUT", f"/casts/jogador1/bytes{q}&off=999", b"x")
    assert status == 409 and json.loads(corpo)["next"] == 85

    # long-poll: espera e recebe o próximo pedaço
    def seguir():
        resultado["seguir"] = chamar("GET", f"/casts/jogador1/watch?session={sessao}&from=85")

    t = threading.Thread(target=seguir)
    t.start()
    time.sleep(0.5)
    chamar("PUT", f"/casts/jogador1/bytes{q}&off=85", b"f" * 5)
    t.join()
    status, h, corpo = resultado["seguir"]
    assert status == 200 and corpo == b"f" * 5 and h["x-cast-next"] == "90", (status, corpo, h)

    # lista da sala
    status, _, corpo = chamar("GET", "/casts?game=ddonpach")
    assert [x["uid"] for x in json.loads(corpo)["casts"]] == ["jogador1"], corpo

    # sessão errada: 410
    status, _, _ = chamar("GET", "/casts/jogador1/watch?session=1&from=85")
    assert status == 410

    # fim: quem está no fim recebe x-cast-ended na hora
    chamar("POST", f"/casts/jogador1/end{q}")
    status, h, corpo = chamar("GET", f"/casts/jogador1/watch?session={sessao}&from=90")
    assert status == 200 and h["x-cast-ended"] == "1" and corpo == b"", (status, h)
    status, _, corpo = chamar("GET", "/casts?game=ddonpach")
    assert json.loads(corpo)["casts"] == []
    print("relay ok")


if __name__ == "__main__":
    main()
