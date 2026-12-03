"""Functional test of the relay against a local shmupx-cast (local mode, port 8090 by default).

    $env:SHMUPX_CAST_LOCAL_DIR = "D:\\tmp-build\\cast-objects"; $env:SHMUPX_CAST_LOCAL_GAMES = "ddonpach,ket"
    target\\debug\\shmupx-cast.exe
    python tests/relay_test.py [http://127.0.0.1:8090]

Plays a broadcaster (start, heartbeats, segments once watched, retry, skip, end) and a viewer that asks
to watch and then reads only the public objects; checks the legacy list, the kill switch, the allowed
list and a broadcast whose player went silent (waits 31 s).
"""
import json
import sys
import time
import urllib.error
import urllib.request

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8090"


def call(method, path, body=None, headers=None, base=BASE):
    url = path if path.startswith("http") else base + path
    request = urllib.request.Request(url, data=body, method=method, headers=headers or {})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status, dict(response.headers), response.read()
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read()


def start(uid, game):
    return call("POST", "/v2/broadcasts", json.dumps({"game": game}).encode(),
                {"authorization": f"Bearer test:{uid}", "content-type": "application/json"})


def set_config(enabled, games):
    status, _, _ = call("POST", "/test/config", json.dumps({"enabled": enabled, "games": games}).encode(),
                        {"content-type": "application/json"})
    assert status == 200


def upload(b, n, body):
    return call("PUT", f"/v2/broadcasts/{b['uid']}/segments/{n}?session={b['session']}&key={b['key']}", body)


def heartbeat(b):
    return call("POST", f"/v2/broadcasts/{b['uid']}/heartbeat?session={b['session']}&key={b['key']}", b"")


def watch(uid, session, viewer="viewer1"):
    headers = {"authorization": f"Bearer test:{viewer}"} if viewer else {}
    return call("POST", f"/v2/broadcasts/{uid}/watch?session={session}", b"", headers)


def room_uids(game):
    _, _, room = get_json(f"{BASE}/objects/v1/rooms/{game}.json")
    return [x["uid"] for x in room["broadcasts"]] if room else []


def get_json(url):
    status, headers, body = call("GET", url)
    return status, headers, json.loads(body) if status == 200 else None


def main():
    set_config(True, ["ddonpach", "ket"])

    status, headers, body = call("GET", "/v1/casts?game=ddonpach")
    assert status == 200 and json.loads(body) == {"casts": []}, (status, body)
    assert "max-age" in headers.get("cache-control", ""), headers
    for path in ("/v1/casts/x/watch", "/v1/casts/x/bytes"):
        assert call("GET", path)[0] in (404, 405), path

    assert call("POST", "/v2/broadcasts", b'{"game":"ddonpach"}', {"content-type": "application/json"})[0] == 401
    status, _, body = start("player1", "sonicwi2")
    assert status == 403 and json.loads(body)["error"] == "game_not_allowed", (status, body)

    status, _, body = start("player1", "ddonpach")
    assert status == 200, (status, body)
    b = json.loads(body)
    objects = b["objects"]
    assert b["segmentSeconds"] == 2 and b["heartbeatSeconds"] == 5

    # listed from the start, but nothing goes up until someone asks to watch
    assert room_uids("ddonpach") == ["player1"]
    status, _, body = heartbeat(b)
    assert status == 200 and json.loads(body) == {"watched": False}, (status, body)
    assert get_json(objects + "manifest.json")[0] == 404
    assert watch("player1", b["session"], viewer=None)[0] == 401
    assert watch("player1", "wrong")[0] == 410
    status, _, body = watch("player1", b["session"])
    assert status == 200 and json.loads(body)["objects"] == objects, (status, body)
    assert watch("player1", b["session"], viewer="viewer2")[0] == 200
    status, _, body = heartbeat(b)
    assert json.loads(body) == {"watched": True}, body

    parts = [b"SXBR-header-and-frames-0", b"frames-1", b"frames-2"]
    assert upload(b, 1, parts[1])[0] == 409
    status, _, body = upload(b, 0, parts[0])
    assert status == 200 and json.loads(body)["next"] == 1, body
    status, _, body = upload(b, 0, parts[0])  # the answer got lost: the retry is fine
    assert status == 200 and json.loads(body)["next"] == 1, body
    assert upload(b, 1, parts[1])[0] == 200
    assert call("PUT", f"/v2/broadcasts/player1/segments/2?session={b['session']}&key=wrong", parts[2])[0] == 410
    assert upload(b, 2, b"")[0] == 400
    assert upload(b, 2, parts[2])[0] == 200

    _, headers, room = get_json(f"{BASE}/objects/v1/rooms/ddonpach.json")
    assert any(x["uid"] == "player1" and x["session"] == b["session"] for x in room["broadcasts"]), room
    assert headers["cache-control"] == "public, max-age=5", headers

    _, headers, manifest = get_json(objects + "manifest.json")
    assert manifest["segments"] == 3 and not manifest["ended"] and manifest["bytes"] == sum(map(len, parts)), manifest
    assert headers["cache-control"] == "public, max-age=1"
    stream = b""
    for n in range(manifest["segments"]):
        status, headers, segment = call("GET", f"{objects}{n}.seg")
        assert status == 200 and "immutable" in headers["cache-control"]
        stream += segment
    assert stream == b"".join(parts)

    # a second match ends the first one
    status, _, body = start("player1", "ket")
    assert status == 200
    b2 = json.loads(body)
    _, _, manifest = get_json(objects + "manifest.json")
    assert manifest["ended"], manifest
    assert upload(b, 3, b"late")[0] == 410
    assert room_uids("ddonpach") == [] and room_uids("ket") == ["player1"]
    assert heartbeat(b)[0] == 410

    # the kill switch ends a live broadcast at its next segment or heartbeat
    assert upload(b2, 0, b"SXBR-ket")[0] == 200
    set_config(False, ["ddonpach", "ket"])
    status, _, body = upload(b2, 1, b"more")
    assert status == 410 and json.loads(body)["error"] == "disabled", (status, body)
    _, _, manifest = get_json(b2["objects"] + "manifest.json")
    assert manifest["ended"] and manifest["segments"] == 1, manifest
    assert room_uids("ket") == []
    status, _, body = start("player2", "ket")
    assert status == 403 and json.loads(body)["error"] == "disabled"
    set_config(True, ["ddonpach", "ket"])
    status, _, body = start("player2", "ket")
    b4 = json.loads(body)
    assert heartbeat(b4)[0] == 200
    set_config(True, ["ddonpach"])
    status, _, body = heartbeat(b4)
    assert status == 410 and json.loads(body)["error"] == "disabled", (status, body)
    set_config(True, ["ddonpach", "ket"])

    # the player closes the game
    status, _, body = start("player3", "ket")
    b3 = json.loads(body)
    assert upload(b3, 0, b"SXBR")[0] == 200
    assert call("POST", f"/v2/broadcasts/player3/end?session={b3['session']}&key={b3['key']}", b"")[0] == 200
    _, _, manifest = get_json(b3["objects"] + "manifest.json")
    assert manifest["ended"]
    assert call("GET", "/objects/../Cargo.toml")[0] == 404

    # a player who went silent: over for a viewer who asks, and gone from the room
    status, _, body = start("player5", "ddonpach")
    b5 = json.loads(body)
    assert room_uids("ddonpach") == ["player5"]
    time.sleep(31)
    assert watch("player5", b5["session"])[0] == 410
    assert room_uids("ddonpach") == []
    assert heartbeat(b5)[0] == 410
    print("relay_test: all checks passed")


if __name__ == "__main__":
    main()
