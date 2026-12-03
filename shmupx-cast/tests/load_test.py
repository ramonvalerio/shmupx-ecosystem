"""Load test: many matches broadcasting at once and many viewers on one of them.

    python tests/load_test.py [--relay http://127.0.0.1:8090] [--matches 50] [--viewers 1000] [--seconds 120]

Each broadcaster starts a broadcast and sends a heartbeat every 5 s; once a viewer asked to watch, it
uploads the match so far and then one segment every 2 s (the size of a real one: about 100 bytes a
second of inputs). Only the first match has viewers, like most matches in practice have none. Each
viewer asks the relay to watch once, then reads only the public objects, like the Client: the manifest
every 2 s and every new segment. Reports the relay's latency, how far behind the broadcaster viewers
were, how many segments went up (each is two storage writes, what storage bills) and every error. Against Cloud Run, pass one
Firebase ID token per line in --tokens (the relay accepts test logins only in local mode).
"""
from __future__ import annotations

import argparse
import json
import random
import statistics
import threading
import time
import urllib.error
import urllib.request

SEGMENT_SECONDS = 2
HEARTBEAT_SECONDS = 5
BYTES_PER_SECOND = 110


def request(method, url, body=None, headers=None, timeout=30):
    req = urllib.request.Request(url, data=body, method=method, headers=headers or {})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()
    except Exception as e:  # noqa: BLE001 - a load test counts every failure
        return 0, str(e).encode()


class Stats:
    def __init__(self):
        self.lock = threading.Lock()
        self.upload_ms: list[float] = []
        self.heartbeat_ms: list[float] = []
        self.lag_s: list[float] = []
        self.errors: dict[str, int] = {}
        self.viewer_requests = 0
        self.uploaded: dict[str, dict[int, float]] = {}

    def error(self, what):
        with self.lock:
            self.errors[what] = self.errors.get(what, 0) + 1


def broadcaster(args, index, token, stats: Stats, stop: threading.Event, started: list):
    status, body = request("POST", args.relay + "/v2/broadcasts", json.dumps({"game": args.game}).encode(),
                           {"authorization": f"Bearer {token}", "content-type": "application/json"})
    if status != 200:
        stats.error(f"start HTTP {status} {body[:80]!r}")
        return
    b = json.loads(body)
    started[index] = b
    stats.uploaded[b["uid"]] = {}
    n = 0
    backlog = b""
    watched = False
    next_at = time.monotonic()
    while not stop.is_set():
        fresh = (b"SXBR" if n == 0 and not backlog else b"") + random.randbytes(BYTES_PER_SECOND * SEGMENT_SECONDS)
        backlog += fresh
        if not watched:
            # heartbeats only: the match stays on the player's PC
            if time.monotonic() >= next_at:
                t0 = time.perf_counter()
                status, body = request("POST", f"{args.relay}/v2/broadcasts/{b['uid']}/heartbeat?session={b['session']}&key={b['key']}", b"")
                with stats.lock:
                    stats.heartbeat_ms.append((time.perf_counter() - t0) * 1000)
                if status == 200:
                    watched = json.loads(body)["watched"]
                else:
                    stats.error(f"heartbeat HTTP {status}")
                next_at = time.monotonic() + HEARTBEAT_SECONDS
            if not watched:
                stop.wait(SEGMENT_SECONDS)
                continue
        url = f"{args.relay}/v2/broadcasts/{b['uid']}/segments/{n}?session={b['session']}&key={b['key']}"
        t0 = time.perf_counter()
        status, body = request("PUT", url, backlog)
        took = (time.perf_counter() - t0) * 1000
        if status == 200:
            with stats.lock:
                stats.upload_ms.append(took)
                stats.uploaded[b["uid"]][n] = time.time()
            n += 1
            backlog = b""
        else:
            stats.error(f"upload HTTP {status}")
        stop.wait(SEGMENT_SECONDS)
    request("POST", f"{args.relay}/v2/broadcasts/{b['uid']}/end?session={b['session']}&key={b['key']}", b"")


def viewer(args, b, index, stats: Stats, stop: threading.Event):
    objects = b["objects"]
    have = 0
    stop.wait(random.uniform(0, SEGMENT_SECONDS))
    # like the Client: only a viewer who finds nothing in storage yet asks the relay
    status, _ = request("GET", objects + "manifest.json")
    if status != 200:
        status, body = request("POST", f"{args.relay}/v2/broadcasts/{b['uid']}/watch?session={b['session']}", b"",
                               {"authorization": f"Bearer {args.viewer_token or f'test:viewer{index}'}"})
        if status != 200:
            stats.error(f"watch HTTP {status} {body[:60]!r}")
    while not stop.is_set():
        status, body = request("GET", objects + "manifest.json")
        with stats.lock:
            stats.viewer_requests += 1
        if status != 200:
            if status != 404:
                stats.error(f"manifest HTTP {status}")
            stop.wait(SEGMENT_SECONDS)
            continue
        manifest = json.loads(body)
        while have < manifest["segments"] and not stop.is_set():
            status, _ = request("GET", f"{objects}{have}.seg")
            with stats.lock:
                stats.viewer_requests += 1
            if status != 200:
                stats.error(f"segment HTTP {status}")
                break
            uploaded = stats.uploaded.get(b["uid"], {}).get(have)
            if uploaded:
                with stats.lock:
                    stats.lag_s.append(time.time() - uploaded)
            have += 1
        if manifest["ended"]:
            return
        stop.wait(SEGMENT_SECONDS)


def percentile(values, p):
    if not values:
        return float("nan")
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(p / 100 * len(ordered)))]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--relay", default="http://127.0.0.1:8090")
    parser.add_argument("--game", default="ddonpach")
    parser.add_argument("--matches", type=int, default=50)
    parser.add_argument("--viewers", type=int, default=1000)
    parser.add_argument("--seconds", type=float, default=120)
    parser.add_argument("--tokens", help="file with one Firebase ID token per line (Cloud Run)")
    parser.add_argument("--viewer-token", help="a Firebase ID token for the viewers' watch request (Cloud Run)")
    args = parser.parse_args()

    tokens = open(args.tokens).read().split() if args.tokens else [f"test:load{i}" for i in range(args.matches)]
    stats = Stats()
    stop = threading.Event()
    started: list = [None] * args.matches
    threads = [threading.Thread(target=broadcaster, args=(args, i, tokens[i], stats, stop, started), daemon=True)
               for i in range(args.matches)]
    for t in threads:
        t.start()
    deadline = time.time() + 15
    while started[0] is None and time.time() < deadline:
        time.sleep(0.1)
    if started[0] is None:
        raise SystemExit(f"the first broadcast did not start: {stats.errors}")
    watchers = [threading.Thread(target=viewer, args=(args, started[0], i, stats, stop), daemon=True) for i in range(args.viewers)]
    for t in watchers:
        t.start()
    time.sleep(args.seconds)
    stop.set()
    for t in threads + watchers:
        t.join(timeout=40)

    live = sum(1 for b in started if b)
    segments = len(stats.upload_ms)
    print(f"matches started: {live}/{args.matches}, viewers on one match: {args.viewers}, {args.seconds:.0f} s")
    print(f"heartbeats: {len(stats.heartbeat_ms)}, relay latency p50 {percentile(stats.heartbeat_ms, 50):.1f} ms, "
          f"p99 {percentile(stats.heartbeat_ms, 99):.1f} ms")
    print(f"uploads: {segments} (only the watched match: {2 * segments} storage writes), relay latency p50 {percentile(stats.upload_ms, 50):.1f} ms, "
          f"p99 {percentile(stats.upload_ms, 99):.1f} ms, max {max(stats.upload_ms, default=float('nan')):.1f} ms")
    print(f"viewer requests (to storage, not the relay): {stats.viewer_requests}")
    if stats.lag_s:
        print(f"viewer behind the broadcaster: p50 {percentile(stats.lag_s, 50):.2f} s, p99 {percentile(stats.lag_s, 99):.2f} s, "
              f"mean {statistics.mean(stats.lag_s):.2f} s")
    print(f"errors: {stats.errors or 'none'}")
    raise SystemExit(1 if stats.errors or live < args.matches else 0)


if __name__ == "__main__":
    main()
