---
name: ranking-run-fix
description: Find a ranked run in the production database by score and fix its PROGRESS (loop, stage, cleared) shown in the room ranking. Use when the user asks to save or correct the loop, stage, clear or 1CC of a player's run ("o jogador X fez loop", "salvar no banco como 1-2", "a coluna PROGRESSO está em branco").
---

# Fixing the progress of a ranked run

Runs live in Firestore (`shmupx-project-id`, collection `gameplays`, map `result`). The script uses
`gcloud auth print-access-token` and writes only on an explicit `set`. It saves the previous document under
`D:\tmp-build\ranking-run-fix\`.

```sh
python -I .claude/skills/ranking-run-fix/run_progress.py find 10118990
python -I .claude/skills/ranking-run-fix/run_progress.py set <run id> --score 10118990 --loop 1 --cleared yes
```

| What the user means | Flags | PROGRESS shows |
|---|---|---|
| loop 1, reached stage 2 | `--loop 1 --stage 2` | `1-2` |
| cleared the game and went on to `1-2` | `--loop 1 --stage 2 --cleared yes` | `1-2` + 1CC badge |
| cleared the first loop, no further stage | `--loop 1 --cleared yes` | `1-ALL` |
| reached stage 4 of loop 2 | `--loop 2 --stage 4` (`--cleared yes` for the badge) | `2-4` |
| no loops, stage only | `--stage 2` | `Stage 2` |

- `cleared` (the game was finished) with `continuesUsed` 0 means **1CC**: badge in PROGRESS, 1CC emblem in the room
  and an entry in the game's 1CC table. When the user says a run looped, set `--cleared yes` too (that missed
  ramonvalerio's emblem once); if it is unclear whether the game was finished, ask before writing.
- With a loop, the Client shows the stage when there is one, even if cleared. Builds older than this rule show
  `N-ALL` for a cleared run with a stage.
- Platform column ("Emulador", "Steam", "MiSTer"): `--platform emulator|steam|mister`. Clients with the replay
  feature send it at the start of the run (backend `00040`); older runs stay blank until set here.
- No engine memory map reads the loop today, and only some read the stage (`shmupx-engine/plugins/shmupx/maps`,
  `progress`), so runs of the other games show a blank PROGRESS until fixed here or in the map.
- Check the result: `GET https://shmupx-backend-230979440400.us-central1.run.app/api/ranking/jogos/<gameId>?modo=highscore`
  (and `modo=1cc`); the route caches for up to 60 s. `loop` is returned since backend revision `00039`.
