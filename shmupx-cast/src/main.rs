//! shmupx-cast: relay of the match broadcast (spectator mode of the ShmupX Client).
//!
//! The ShmupX Engine of the player writes the ranked match to `stream.bin` (`-shmupx_broadcast_out`:
//! a header, then the inputs of every frame; see shmupx-engine/docs/BROADCAST.md). The Client cuts what
//! the file grew into segments and uploads one every couple of seconds. The relay checks them and
//! stores each as a public, immutable Cloud Storage object next to a short-cache manifest. Viewers
//! never talk to the relay: they read the room snapshot, the manifest and the segments straight from
//! storage, so a thousand viewers cost the relay nothing. The relay is stateless (records live in
//! Firestore), so Cloud Run may run any number of instances.
//!
//! Objects (public, under the bucket):
//! - `v1/b/{uid}/{session}/{n}.seg`: segment `n` of the stream file (segment 0 starts with the header)
//! - `v1/b/{uid}/{session}/manifest.json`: `{game, session, segments, bytes, ended, updatedAt}`
//! - `v1/rooms/{game}.json`: `{game, updatedAt, broadcasts: [{uid, session, startedAt, lastUploadAt}]}`
//!
//! Routes:
//! - `POST /v2/broadcasts` (Authorization: Bearer <Firebase ID token>, `{"game": "<id>"}`): starts the
//!   player's broadcast (ends the previous one). 403 `disabled` or `game_not_allowed` by the kill
//!   switch (Firestore `config/broadcast`). Returns `{session, key, objects, segmentSeconds}`.
//! - `PUT /v2/broadcasts/{uid}/segments/{n}?session&key` + body: segment `n`. 200 `{next}`; a segment
//!   already stored answers 200 again (retries are safe); 409 `{next}` when `n` skips ahead; 410 when
//!   the broadcast is over (`session_closed`, `disabled`, `too_long`).
//! - `POST /v2/broadcasts/{uid}/end?session&key`: the player closed the game.
//! - `GET /v1/casts`: always an empty list (Clients up to 0.1.36 ask it; they never broadcast again).

mod auth;
mod cloud;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tower_http::cors::CorsLayer;

use cloud::{Broadcast, Cache, Cloud, Config, now_ms};

/// How often the Client uploads a segment.
const SEGMENT_SECONDS: u64 = 2;
/// A segment holds a couple of seconds of inputs (about 100 bytes a second); anything near this is wrong.
const MAX_SEGMENT_BYTES: usize = 256 << 10;
/// Six hours of segments.
const MAX_SEGMENTS: u64 = 6 * 3600 / SEGMENT_SECONDS;
/// Without an upload for this long the broadcast is over (the player's Client crashed or went offline).
const STALE_MS: u64 = 30_000;
const SWEEP_EVERY: Duration = Duration::from_secs(20);
/// The kill switch is read at most this often per instance: flipping it ends every broadcast within this.
const CONFIG_TTL: Duration = Duration::from_secs(10);

#[derive(Clone)]
struct App {
    cloud: Arc<Cloud>,
    verifier: Arc<auth::Verificador>,
    config: Arc<Mutex<Option<(Config, Instant)>>>,
    /// local tests only: `Bearer test:<uid>` signs in (never on Cloud Run)
    test_login: bool,
    public_base: String,
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "error": code }))).into_response()
}

fn valid_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= 128 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn log_failure(what: &str, e: impl std::fmt::Display) -> Response {
    eprintln!("{what}: {e}");
    error(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
}

impl App {
    async fn config(&self) -> Result<Config, cloud::CloudError> {
        if let Some((config, read)) = self.config.lock().unwrap().as_ref() {
            if read.elapsed() < CONFIG_TTL {
                return Ok(config.clone());
            }
        }
        let config = self.cloud.config().await?;
        *self.config.lock().unwrap() = Some((config.clone(), Instant::now()));
        Ok(config)
    }

    fn prefix(b: &Broadcast) -> String {
        format!("v1/b/{}/{}", b.uid, b.session)
    }

    async fn write_manifest(&self, b: &Broadcast) -> Result<(), cloud::CloudError> {
        let manifest = json!({
            "game": b.game, "session": b.session, "segments": b.segments, "bytes": b.bytes,
            "ended": b.ended, "updatedAt": now_ms(),
        });
        self.cloud.put_object(&format!("{}/manifest.json", Self::prefix(b)), manifest.to_string().into_bytes(), "application/json").await
    }

    /// Rewrites the room snapshot of `game` from the records: broadcasts with at least one segment.
    async fn write_room(&self, game: &str) -> Result<(), cloud::CloudError> {
        let mut live: Vec<Broadcast> = self.cloud.live_broadcasts().await?.into_iter().filter(|b| b.game == game && b.segments > 0).collect();
        live.sort_by_key(|b| b.started_at);
        let list: Vec<_> = live
            .iter()
            .map(|b| json!({ "uid": b.uid, "session": b.session, "startedAt": b.started_at, "lastUploadAt": b.last_upload_at }))
            .collect();
        let room = json!({ "game": game, "updatedAt": now_ms(), "broadcasts": list });
        self.cloud.put_object(&format!("v1/rooms/{game}.json"), room.to_string().into_bytes(), "application/json").await
    }

    async fn finish(&self, b: &mut Broadcast, reason: &str) -> Result<(), cloud::CloudError> {
        if b.ended {
            return Ok(());
        }
        b.ended = true;
        self.cloud.put_broadcast(b).await?;
        if b.segments > 0 {
            self.write_manifest(b).await?;
            self.write_room(&b.game).await?;
        }
        println!("broadcast ended: uid={} game={} session={} segments={} bytes={} reason={reason}", b.uid, b.game, b.session, b.segments, b.bytes);
        Ok(())
    }
}

#[derive(Deserialize)]
struct StartBody {
    game: String,
}

async fn start(State(app): State<App>, headers: HeaderMap, Json(body): Json<StartBody>) -> Response {
    let token = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let Some(token) = token else { return error(StatusCode::UNAUTHORIZED, "missing_token") };
    let uid = match token.strip_prefix("test:").filter(|_| app.test_login) {
        Some(uid) => Some(uid.to_string()),
        None => app.verifier.uid(token).await,
    };
    let Some(uid) = uid.filter(|uid| valid_id(uid)) else { return error(StatusCode::UNAUTHORIZED, "invalid_token") };
    if !valid_id(&body.game) {
        return error(StatusCode::BAD_REQUEST, "invalid_game");
    }
    let config = match app.config().await {
        Ok(config) => config,
        Err(e) => return log_failure("config read", e),
    };
    if !config.enabled {
        return error(StatusCode::FORBIDDEN, "disabled");
    }
    if !config.allows(&body.game) {
        return error(StatusCode::FORBIDDEN, "game_not_allowed");
    }
    match app.cloud.broadcast(&uid).await {
        Ok(Some(mut previous)) => {
            if let Err(e) = app.finish(&mut previous, "new_match").await {
                return log_failure("end previous", e);
            }
        }
        Ok(None) => {}
        Err(e) => return log_failure("broadcast read", e),
    }
    let now = now_ms();
    let b = Broadcast {
        uid: uid.clone(),
        game: body.game,
        session: format!("{now:x}{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
        key: format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()),
        started_at: now,
        last_upload_at: now,
        ..Default::default()
    };
    if let Err(e) = app.cloud.put_broadcast(&b).await {
        return log_failure("broadcast write", e);
    }
    println!("broadcast started: uid={} game={} session={}", b.uid, b.game, b.session);
    Json(json!({
        "uid": b.uid, "session": b.session, "key": b.key, "segmentSeconds": SEGMENT_SECONDS,
        "objects": format!("{}/{}/", app.cloud.objects_base(&app.public_base), App::prefix(&b)),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct Credentials {
    session: String,
    key: String,
}

async fn owned(app: &App, uid: &str, q: &Credentials) -> Result<Broadcast, Response> {
    match app.cloud.broadcast(uid).await {
        Ok(Some(b)) if b.session == q.session && b.key == q.key && !b.ended => Ok(b),
        Ok(_) => Err(error(StatusCode::GONE, "session_closed")),
        Err(e) => Err(log_failure("broadcast read", e)),
    }
}

async fn upload(State(app): State<App>, Path((uid, n)): Path<(String, u64)>, Query(q): Query<Credentials>, body: Bytes) -> Response {
    let mut b = match owned(&app, &uid, &q).await {
        Ok(b) => b,
        Err(response) => return response,
    };
    if n < b.segments {
        return Json(json!({ "next": b.segments })).into_response();
    }
    if n > b.segments {
        return (StatusCode::CONFLICT, Json(json!({ "next": b.segments }))).into_response();
    }
    if body.is_empty() || body.len() > MAX_SEGMENT_BYTES {
        return error(StatusCode::BAD_REQUEST, "invalid_segment");
    }
    let config = match app.config().await {
        Ok(config) => config,
        Err(e) => return log_failure("config read", e),
    };
    let stop = if !config.allows(&b.game) {
        Some("disabled")
    } else if b.segments >= MAX_SEGMENTS {
        Some("too_long")
    } else {
        None
    };
    if let Some(reason) = stop {
        if let Err(e) = app.finish(&mut b, reason).await {
            return log_failure("end", e);
        }
        return error(StatusCode::GONE, reason);
    }
    if let Err(e) = app.cloud.put_object(&format!("{}/{n}.seg", App::prefix(&b)), body.to_vec(), "application/octet-stream").await {
        return log_failure("segment write", e);
    }
    b.segments = n + 1;
    b.bytes += body.len() as u64;
    b.last_upload_at = now_ms();
    if let Err(e) = app.write_manifest(&b).await {
        return log_failure("manifest write", e);
    }
    if let Err(e) = app.cloud.put_broadcast(&b).await {
        return log_failure("broadcast write", e);
    }
    // the first segment carries the header: from now on the broadcast can be watched
    if n == 0 {
        if let Err(e) = app.write_room(&b.game).await {
            return log_failure("room write", e);
        }
    }
    Json(json!({ "next": b.segments })).into_response()
}

async fn end(State(app): State<App>, Path(uid): Path<String>, Query(q): Query<Credentials>) -> Response {
    let mut b = match owned(&app, &uid, &q).await {
        Ok(b) => b,
        Err(response) => return response,
    };
    match app.finish(&mut b, "game_closed").await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => log_failure("end", e),
    }
}

/// Clients up to 0.1.36 list broadcasts here; there are none for them.
async fn legacy_list() -> Response {
    let mut response = Json(json!({ "casts": [] })).into_response();
    response.headers_mut().insert("cache-control", HeaderValue::from_static("public, max-age=300"));
    response
}

async fn health() -> &'static str {
    "ok"
}

/// Local mode: objects served with the same cache headers storage would send.
async fn local_object(State(app): State<App>, Path(path): Path<String>) -> Response {
    let Cloud::Local(local) = app.cloud.as_ref() else { return StatusCode::NOT_FOUND.into_response() };
    if path.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(local.dir.join(&path)).await {
        Ok(bytes) => {
            let mut response = bytes.into_response();
            response.headers_mut().insert("cache-control", HeaderValue::from_static(Cache::for_path(&path).header()));
            response
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct LocalConfig {
    enabled: bool,
    games: Vec<String>,
}

/// Local mode: tests flip the kill switch.
async fn local_config(State(app): State<App>, Json(body): Json<LocalConfig>) -> Response {
    app.cloud.set_local_config(Config { enabled: body.enabled, games: body.games });
    *app.config.lock().unwrap() = None;
    Json(json!({ "ok": true })).into_response()
}

/// Ends broadcasts whose player stopped uploading and rewrites the room of every game with a live
/// broadcast: two room writes racing each other can land out of order, and this bounds how long a
/// snapshot can miss a broadcast. Every instance sweeps; doing it twice is harmless.
async fn sweep(app: App) {
    loop {
        tokio::time::sleep(SWEEP_EVERY).await;
        let live = match app.cloud.live_broadcasts().await {
            Ok(live) => live,
            Err(e) => {
                eprintln!("sweep: {e}");
                continue;
            }
        };
        let now = now_ms();
        let mut games: Vec<String> = Vec::new();
        for mut b in live.into_iter() {
            if now.saturating_sub(b.last_upload_at) > STALE_MS {
                if let Err(e) = app.finish(&mut b, "stale").await {
                    eprintln!("sweep end {}: {e}", b.uid);
                }
            } else if b.segments > 0 && !games.contains(&b.game) {
                games.push(b.game.clone());
            }
        }
        for game in games {
            if let Err(e) = app.write_room(&game).await {
                eprintln!("sweep room {game}: {e}");
            }
        }
    }
}

#[tokio::main]
async fn main() {
    let project = std::env::var("FIREBASE_PROJECT_ID").unwrap_or_else(|_| "shmupx-project-id".to_string());
    let port = std::env::var("PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or(8090);
    let on_cloud_run = std::env::var_os("K_SERVICE").is_some();
    let local_dir = std::env::var("SHMUPX_CAST_LOCAL_DIR").ok().filter(|_| !on_cloud_run);
    let cloud = match &local_dir {
        Some(dir) => {
            let games = std::env::var("SHMUPX_CAST_LOCAL_GAMES").unwrap_or_default().split(',').filter(|g| !g.is_empty()).map(str::to_string).collect();
            println!("LOCAL MODE: objects in {dir}, test logins accepted (Bearer test:<uid>)");
            Cloud::local(dir.into(), games)
        }
        None => {
            let bucket = std::env::var("SHMUPX_CAST_BUCKET").expect("SHMUPX_CAST_BUCKET");
            Cloud::google(project.clone(), bucket)
        }
    };
    let app = App {
        cloud: Arc::new(cloud),
        verifier: Arc::new(auth::Verificador::new(project)),
        config: Arc::new(Mutex::new(None)),
        test_login: local_dir.is_some(),
        public_base: format!("http://127.0.0.1:{port}"),
    };
    tokio::spawn(sweep(app.clone()));
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/v1/casts", get(legacy_list))
        .route("/v2/broadcasts", post(start))
        .route("/v2/broadcasts/{uid}/segments/{n}", put(upload))
        .route("/v2/broadcasts/{uid}/end", post(end));
    if local_dir.is_some() {
        router = router.route("/objects/{*path}", get(local_object)).route("/test/config", post(local_config));
    }
    let router = router.layer(DefaultBodyLimit::max(MAX_SEGMENT_BYTES)).layer(CorsLayer::permissive()).with_state(app);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await.expect("server port");
    println!("shmupx-cast listening on port {port}");
    axum::serve(listener, router).await.expect("server");
}
