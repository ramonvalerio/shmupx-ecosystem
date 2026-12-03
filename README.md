# ShmupX Ecosystem

ShmupX monorepo. Each application keeps its own dependencies and run commands; shared decisions live in `docs/`.
The ShmupX Engine (the emulator) lives in its own repository, `shmupx-engine`.

| Directory | Responsibility |
| --- | --- |
| `shmupx-client/` | Player desktop app: React UI, session, capture and native Tauri/Rust integration. |
| `shmupx-lab/` | Admin tools for memory mapping and preparing analysis resources; `validators/` holds the per-game validation scripts the Client runs. |
| `shmupx-backend/` | Rust API (Axum): persistence, submission rules and rankings. Runs on Cloud Run. |
| `shmupx-mobile/` | ShmupX Lite, Android app (Tauri): rooms, chat, rankings and lives. |
| `shmupx-cast/` | Relay for match casting (the Client's spectator mode). Runs on Cloud Run. |
| `shmupx-mister/` | Agent for the MiSTer FPGA (games on real hardware, on a CRT): reads the score from the core's RAM. Prototype. |
| `shmupx-mister-link/` | Rust library for network access to the MiSTer (FTP and SSH), used by the Client and the Lite. |
| `shmupx-infra/` | Infrastructure and environment configuration (Firebase). |
| `shmupx_offline/` | Old prototype of local video validation (Earthion). The Client uses `shmupx-lab/validators`. |
| `docs/adr/` | Architecture decisions and how they evolved. |
| `docs/specs/` | Contracts and rules between components. |

## Getting started

### Prerequisites

| Tool | Used by |
| --- | --- |
| Rust (`rustup`; the toolchain is pinned in `rust-toolchain.toml`) | Client, Lab, Lite, backend, cast, MiSTer agent |
| Node.js and npm | Client, Lab and Lite UIs (`npm install` in each folder) |
| [OpenBao](https://openbao.org) CLI (`bao`) | configuration for the Client, Lab and backend |
| Docker Desktop | Firebase emulators for local development |
| Python 3.12 | validators (`shmupx-lab/validators`) |
| Google Cloud CLI (`gcloud`) | deploying the backend and the cast relay |

### Configuration (OpenBao)

Configuration and secrets come from OpenBao, mount `shmupx` (paths `client`, `lab`, `backend`, ...), never from
`.env` files in the repository. The scripts read `BAO_ADDR` (default `http://127.0.0.1:8200`).

On the development PC the server starts with the Windows login (`%USERPROFILE%\.openbao\iniciar.ps1`) and comes up
**sealed**. Unseal it before running anything below:

```powershell
& "$env:USERPROFILE\.openbao\desbloquear.ps1"   # asks for the unseal key; or: bao operator unseal
bao status                                       # "Sealed false"
```

### Local stack at a glance

| Service | Start | Address |
| --- | --- | --- |
| Firebase emulators | started by the backend script, or `docker compose up -d` in `shmupx-infra/firebase` | UI http://127.0.0.1:4000, Auth 9099, Firestore 8088 |
| Backend | `%USERPROFILE%\.openbao\backend.ps1` | http://localhost:3000 |
| Client | `npm run dev:local` (or `dev:prod`) in `shmupx-client` | Vite on 1420 |
| Lab | `.\scripts\dev.ps1` in `shmupx-lab` | Vite on 1421 |
| Lite | `npm run dev` in `shmupx-mobile` | Vite on 1430 (HMR 1431) |
| Cast relay | `cargo run` in `shmupx-cast` | http://localhost:8090 |

Usual order for a fully local setup: unseal OpenBao, start the backend (it brings up the emulators), then open the
Client, Lab or Lite.

### Backend (`shmupx-backend`)

```powershell
& "$env:USERPROFILE\.openbao\backend.ps1"                 # development: Firebase emulators (project demo-shmupx)
& "$env:USERPROFILE\.openbao\backend.ps1" -Ambiente prd   # PRODUCTION data and notifications, only on purpose
```

`backend.ps1` reads `shmupx/backend` from OpenBao, writes a temporary env file and service account JSON, runs
`shmupx-backend\scripts\start-dev.ps1` and deletes both when the backend stops. `start-dev.ps1` checks Docker, starts
the Firebase emulators in development mode and runs `cargo run`. Without the required variables (see
`dev.env.example`) the process prints instructions and exits. Details in [shmupx-backend/README.md](shmupx-backend/README.md).

Deploy (Cloud Run):

```powershell
cd shmupx-backend
gcloud run deploy shmupx-backend --source . --region us-central1 --quiet
```

### Client (`shmupx-client`)

```powershell
cd shmupx-client
npm install
npm run dev:local   # Firebase emulators + local backend (start the backend first)
npm run dev:prod    # PRODUCTION data through the Cloud Run backend: everything you do is real for players
npm run prod        # release build, run like the installed app (outside the terminal), to test before an installer
npm run prod:motor  # same as prod, but rebuilds src-tauri\bundle\ with the latest ShmupX Engine
```

`dev:local` and `dev:prod` load `shmupx/client` from OpenBao and run `tauri dev` (hot reload). In dev the Client uses
the engine at `..\shmupx-engine\dist\teste\shmupx-engine.exe`, next to this repository; `prod` uses the engine bundled
in `src-tauri\bundle\engine\` (downloaded from the engine's `windows-latest` release). The app log is in
`user-data\logs`, next to the executable.

Tests: `npm run test:ui`, `npm run build` (type check), and the Rust tests described in
[.claude/skills/client-testes/SKILL.md](.claude/skills/client-testes/SKILL.md). Installers are only built on request
([.claude/skills/client-release/SKILL.md](.claude/skills/client-release/SKILL.md)).

### Lab (`shmupx-lab`)

```powershell
cd shmupx-lab
npm install
.\scripts\dev.ps1
```

Loads `shmupx/lab` from OpenBao (`VITE_BACKEND_URL`, `VITE_SHMUPX_ENV`, ...) and runs `tauri dev`. Without
`VITE_BACKEND_URL` the UI uses `http://localhost:3000`.

### Lite (`shmupx-mobile`)

```powershell
cd shmupx-mobile
npm install
npm run dev   # UI in the browser at http://localhost:1430, against the Firebase emulators and the local backend
```

The Lite imports `shmupx-client/src` through the `@client` alias, so Client UI changes reach phones only with a new
APK. This PC has no Android SDK: the APK is built by the `mobile-android` workflow
([.claude/skills/lite-apk/SKILL.md](.claude/skills/lite-apk/SKILL.md)).

### Cast relay (`shmupx-cast`)

```powershell
cd shmupx-cast
$env:SHMUPX_CAST_SEM_LOGIN = "1"   # accepts "Bearer teste:<uid>" (never on Cloud Run)
cargo run                          # port 8090
python tests\relay_test.py
```

State is in memory, so production runs a single instance. Deploy command in [shmupx-cast/README.md](shmupx-cast/README.md).

### MiSTer agent (`shmupx-mister`)

```powershell
cd shmupx-mister
rustup target add armv7-unknown-linux-musleabihf   # once
cargo test                                         # simulated FPGA, on the PC
.\scripts\implantar.ps1 -Mister 192.168.0.50       # build, copy to /media/fat/shmupx and install on the MiSTer
```

Players install it from the Client (Import games › MiSTer FPGA). Details in [shmupx-mister/README.md](shmupx-mister/README.md).

### Validators (`shmupx-lab/validators`)

```powershell
cd shmupx-lab\validators
py -3.12 -m venv .venv
.\.venv\Scripts\pip install -r requirements.txt
.\.venv\Scripts\Activate.ps1
python analyze.py --list-games
python -m unittest discover -s tests -v
```

### Libraries and prototypes

- `shmupx-mister-link` has no entry point: `cargo test -p shmupx-mister-link` from the repository root.
- `shmupx_offline` is a frozen prototype; see [shmupx_offline/README.md](shmupx_offline/README.md).

The root `Cargo.toml` is a workspace with the Client, Lab, Lite and `shmupx-mister-link`. The backend, the cast relay
and the MiSTer agent are separate Cargo projects, built from their own folders.

## Per-game offline validation

The Client records the video; the game's validator extracts the gameplay data locally. The backend stays responsible
for deciding whether a submission enters the ranking. Score extraction is not complete proof of a match's integrity.

The validators live in `shmupx-lab/validators` (a generic engine and one script per version in
`games/<game>/<version>/`). The Client runs that folder in development and, when installed, the packaged
`shmupx-validator.exe` with the accepted scripts, with no score fallback. See [the current decision](docs/adr/004-validadores-offline-por-jogo.md),
[the contract](docs/specs/003-validadores-offline.md), [the Client integration](docs/specs/004-integracao-offline-client.md)
and [the validator guide](shmupx-lab/validators/README.md).

```powershell
cd shmupx-lab\validators
.\.venv\Scripts\Activate.ps1
python analyze.py --list-games
python analyze.py "D:\videos\earthion.mp4" --game earthion --player "Player" --out result.json
python -m unittest discover -s tests -v
```

Install the dependencies in a virtual environment first, as described in the folder's README. The default flow does
not use the network.

## Development guidelines

- Game-specific rules stay in the game's validator, outside UI components.
- Shared utilities only hold behavior that is truly common.
- Do not commit videos, virtual environments, results or credentials. Use `shmupx_offline/output/` for local results.
- Tests live with the project they cover. There is no single installer or build command for every stack.
- Everything implemented here is written in English (names, code, comments, logs, commits); text shown to players goes
  through the Client's i18n. See [.claude/skills/english-codebase/SKILL.md](.claude/skills/english-codebase/SKILL.md).
- The desktop visual migration is tracked in [LAYOUT-MIGRATION.md](shmupx-client/LAYOUT-MIGRATION.md).

## Platform database: Firebase

Firebase Authentication + Firestore Standard, covering profiles, games, events, gameplays, analyses, credits and
rankings. Local configuration and its tests are in [shmupx-infra/firebase](shmupx-infra/firebase/README.md). The
Client, the Lab, the Lite and the backend use Firebase; Supabase is no longer part of the project. Videos stay local.
