"""Finds a ranked run in the production Firestore and fixes its progress (loop, stage, cleared) or platform."""
import argparse
import json
import os
import subprocess
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = "https://firestore.googleapis.com/v1/projects/shmupx-project-id/databases/(default)/documents"
BACKUP_DIR = Path("D:/tmp-build/ranking-run-fix")


def access_token() -> str:
    return subprocess.run(["gcloud", "auth", "print-access-token"], capture_output=True, text=True, check=True,
                          shell=os.name == "nt").stdout.strip()


def call(token: str, url: str, body: dict | None = None, method: str | None = None):
    request = urllib.request.Request(url, data=json.dumps(body).encode() if body else None, method=method,
                                     headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def plain(value: dict):
    if "mapValue" in value:
        return {k: plain(v) for k, v in value["mapValue"].get("fields", {}).items()}
    if "arrayValue" in value:
        return [plain(v) for v in value["arrayValue"].get("values", [])]
    return next(iter(value.values()))


def describe(token: str, document: dict) -> None:
    fields = {k: plain(v) for k, v in document["fields"].items()}
    profile = call(token, f"{ROOT}/publicProfiles/{fields.get('ownerId')}")
    print("run id:", document["name"].rsplit("/", 1)[1])
    print("  player:", plain(profile["fields"]["handle"]))
    for key in ("gameId", "mode", "status", "source", "platform"):
        print(f"  {key}: {fields.get(key)}")
    print("  result:", json.dumps(fields.get("result"), ensure_ascii=False))


def find(token: str, score: int) -> None:
    query = {"structuredQuery": {"from": [{"collectionId": "gameplays"}], "where": {"fieldFilter": {
        "field": {"fieldPath": "result.score"}, "op": "EQUAL", "value": {"integerValue": str(score)}}}, "limit": 10}}
    documents = [row["document"] for row in call(token, f"{ROOT}:runQuery", query) if "document" in row]
    if not documents:
        print("no run with that score")
    for document in documents:
        describe(token, document)


def update(token: str, run_id: str, score: int, changes: dict, platform: str | None) -> None:
    url = f"{ROOT}/gameplays/{run_id}"
    before = call(token, url)
    result = before["fields"]["result"]["mapValue"]["fields"]
    if result["score"] != {"integerValue": str(score)}:
        raise SystemExit(f"run {run_id} has score {result['score']}, expected {score}: nothing written")
    BACKUP_DIR.mkdir(parents=True, exist_ok=True)
    backup = BACKUP_DIR / f"{run_id}-{before['updateTime'].replace(':', '')}.json"
    backup.write_text(json.dumps(before, indent=1), encoding="utf-8")
    fields: dict = {}
    paths = [f"result.{key}" for key in changes]
    if changes:
        fields["result"] = {"mapValue": {"fields": changes}}
    if platform:
        fields["platform"] = {"stringValue": platform}
        paths.append("platform")
    # Only the named fields change; the precondition fails the write if the run changed meanwhile.
    params = urllib.parse.urlencode([("updateMask.fieldPaths", path) for path in paths]
                                    + [("currentDocument.updateTime", before["updateTime"])])
    after = call(token, f"{url}?{params}", {"fields": fields}, "PATCH")
    describe(token, after)
    print("backup:", backup)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("find", help="list runs with a score (read only)").add_argument("score", type=int)
    setter = commands.add_parser("set", help="write the progress or platform of one run")
    setter.add_argument("run_id")
    setter.add_argument("--score", type=int, required=True, help="expected score, as a guard against the wrong run")
    setter.add_argument("--loop", type=int, help="loop the run was in (1 is the first)")
    setter.add_argument("--stage", type=int, help="furthest stage reached, within the loop")
    setter.add_argument("--cleared", choices=("yes", "no"), help="the game or loop was finished")
    setter.add_argument("--platform", choices=("steam", "emulator", "mister"), help="where the run was played")
    args = parser.parse_args()

    token = access_token()
    if args.command == "find":
        find(token, args.score)
        return
    changes = {}
    if args.loop is not None:
        changes["loop"] = {"integerValue": str(args.loop)}
    if args.stage is not None:
        changes["stageReached"] = {"integerValue": str(args.stage)}
    if args.cleared is not None:
        changes["cleared"] = {"booleanValue": args.cleared == "yes"}
    if not changes and not args.platform:
        parser.error("nothing to write: pass --loop, --stage, --cleared or --platform")
    update(token, args.run_id, args.score, changes, args.platform)


if __name__ == "__main__":
    main()
