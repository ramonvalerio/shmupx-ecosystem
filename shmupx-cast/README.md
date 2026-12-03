# shmupx-cast

Relay of the match broadcast (spectator mode of the ShmupX Client). The player's ShmupX Engine writes the
ranked match to `stream.bin` (`-shmupx_broadcast_out`; format in `shmupx-engine/docs/BROADCAST.md`).

Broadcasts are on demand, so a match nobody watches costs next to nothing. The Client starts the
broadcast when the match starts, which lists it in the room, and then only sends a heartbeat every 5 s.
When the first viewer asks to watch, the next heartbeat answers `watched`. From then on the Client
uploads the stream from its first byte, then what the file grew every 2 s, until the match ends. The
relay checks each segment and stores it as a public, immutable Cloud Storage object next to a manifest
with a 1 s cache. Viewers read the room snapshot, the manifest and the segments straight from storage.
Only a viewer who finds nothing in storage yet calls the relay, so the number of viewers costs the relay
nothing. Routes and object layout are documented in `src/main.rs`.

The relay is stateless. Records of live broadcasts are in Firestore (`broadcasts/{uid}`), and the kill
switch and the allowed games are in `config/broadcast` (`enabled`, `games`), which starts disabled. Any
number of instances may run.

Every instance sweeps every 20 s, from a timer and from heartbeats, because Cloud Run gives an idle
instance no CPU. The sweep ends broadcasts whose player went silent for 30 s and checks the room
snapshot of every game with a live broadcast. A snapshot is rewritten only when its list changed. When
the kill switch turns off or a game leaves the list, every live broadcast of that game ends at its next
heartbeat or segment, within 10 s.

## Cost

A match nobody watches makes one heartbeat request every 5 s, with one Firestore read each and one
write every 10 s, and two storage writes in all (the room, at start and end). Most of that fits in the
free tiers. A watched match adds two storage writes every 2 s (segment and manifest), about US$ 0.018 an
hour. Viewers only read public objects.

## Resources

- Cloud Storage bucket `SHMUPX_CAST_BUCKET` (production: `shmupx-broadcast`, `us-central1`): uniform
  access, `allUsers` as object viewer, and a lifecycle rule that deletes `v1/b/` after 1 day.
- The Cloud Run service account needs object admin on the bucket and Datastore user on the project.

## Deploy

```powershell
gcloud run deploy shmupx-cast --source . --region us-central1 --concurrency 200 --timeout 30 --memory 256Mi `
  --max-instances 10 --allow-unauthenticated `
  --set-env-vars FIREBASE_PROJECT_ID=shmupx-project-id,SHMUPX_CAST_BUCKET=shmupx-broadcast --quiet
```

## Test

Local mode keeps records in memory and objects on disk, serves the objects at `/objects/...` with the same
cache headers, accepts `Bearer test:<uid>` and lets tests flip the kill switch (`POST /test/config`). It is
never available on Cloud Run.

```powershell
cargo build --release
$env:SHMUPX_CAST_LOCAL_DIR = "D:\tmp-build\cast-objects"; $env:SHMUPX_CAST_LOCAL_GAMES = "ddonpach,ket"
target\release\shmupx-cast.exe          # port 8090
python tests\relay_test.py
python tests\load_test.py --matches 50 --viewers 1000 --seconds 120
```
