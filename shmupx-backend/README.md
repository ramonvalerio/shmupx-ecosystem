# shmupx-backend

API nativa em Rust (Axum). O banco da plataforma é o Firestore (ADR 005); o login é o Firebase
Authentication, com o ID token validado em `src/middleware/firebase.rs`. Em produção roda no Cloud Run.

- `src/`: servidor Axum (`routes/`, `models/`, `services/`, `firestore/`). Rotas de perfil, runs,
  fichas, eventos, notificações, MiSTer, YouTube, ranking público e administração (Lab).
- `supabase/migrations/` e `.sqlx/`: legado do PostgreSQL/Supabase. Só `GET /api/jogos` e o ranking
  antigo do portal (`routes/jogos.rs`, `routes/rankings.rs`) ainda leem o Postgres, e só são montados
  quando `DATABASE_URL` existe. O cache `.sqlx/` (gerado via `cargo sqlx prepare`) permite
  `cargo check`/`build` sem um Postgres vivo.

```powershell
# emuladores do Firebase em Docker + backend de dev (ver shmupx-infra/firebase/README.md)
.\scripts\start-dev.ps1
```

Variáveis: modelo em `dev.env.example`. Sem `FIREBASE_PROJECT_ID` (e, em produção,
`GOOGLE_APPLICATION_CREDENTIALS`; no emulador, `FIRESTORE_EMULATOR_HOST`), o processo imprime as
instruções no terminal e sai. `DATABASE_URL` é opcional.
