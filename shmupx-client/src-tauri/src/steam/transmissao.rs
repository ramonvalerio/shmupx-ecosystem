//! Match broadcast (spectator mode): viewers receive no video.
//!
//! Player of a ranked match in the ShmupX Emulator: the engine writes the match to `<dir>/stream.bin`
//! (`-shmupx_broadcast_out`: a header, then the inputs of every frame; format in
//! shmupx-engine/docs/BROADCAST.md). Broadcasts are on demand: the Client starts the broadcast on the
//! relay (`shmupx-cast`, Cloud Run), which lists it in the room, and then only sends a heartbeat every
//! few seconds. Once a viewer asks to watch, the heartbeat says so, and the Client uploads the match
//! from its first byte and then what the file grew every 2 s, until the end. All of it runs on its own
//! lowest-priority thread. The engine does nothing for the broadcast beyond copying inputs to memory,
//! so nothing here can touch the player's game: a network or relay failure only leaves the broadcast
//! out.
//!
//! Viewer (double click on the player in the room): reads the room snapshot from public storage; if
//! the match is not in storage yet, asks the relay for it once and waits for it to appear. Then reads
//! the manifest and the segments straight from storage, writes them to a file and opens its own
//! engine as a viewer (`-shmupx_broadcast_in`), which replays the match from the ranked start state
//! with the viewer's ROMs. The recording of a match stays on disk until the next start of the Client,
//! so a submitted run keeps it as its replay (`replay`).

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// ShmupX Engine options (engine patch `0027`). Clients up to 0.1.36 used other names, which the new
/// engine does not know: they never broadcast with it.
pub const OPCAO_ENVIO: &str = "shmupx_broadcast_out";
pub const OPCAO_ASSISTIR: &str = "shmupx_broadcast_in";

/// Broadcast relay. A build may point elsewhere with `SHMUPX_CAST_URL`, and the variable in the
/// Client's environment wins (tests with the local relay).
const RELAY: &str = match option_env!("SHMUPX_CAST_URL") {
    Some(url) => url,
    None => "https://shmupx-cast-230979440400.us-central1.run.app",
};

/// Public storage with the segments, manifests and room snapshots (`SHMUPX_BROADCAST_OBJECTS`).
const OBJECTS: &str = match option_env!("SHMUPX_BROADCAST_OBJECTS") {
    Some(url) => url,
    None => "https://storage.googleapis.com/shmupx-broadcast",
};

fn from_env(name: &str, default: &str) -> String {
    std::env::var(name).ok().filter(|u| u.starts_with("http")).unwrap_or_else(|| default.to_string()).trim_end_matches('/').to_string()
}

fn relay() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| from_env("SHMUPX_CAST_URL", RELAY))
}

fn objects() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| from_env("SHMUPX_BROADCAST_OBJECTS", OBJECTS))
}

/// The Firebase ID token when the broadcast starts.
type Token = Arc<dyn Fn() -> Option<String> + Send + Sync>;

const ARQUIVO: &str = "stream.bin";
const MAGIC: &[u8; 4] = b"SXBR";
const FIXED_HEADER_BYTES: usize = 64;
/// How often the player's Client uploads a segment and viewers look for new ones.
const SEGMENT_PERIOD: Duration = Duration::from_secs(2);
const MAX_SEGMENT_BYTES: usize = 200 << 10;
/// Heartbeats of a match nobody watches yet, unless the relay says otherwise.
const HEARTBEAT_PERIOD: Duration = Duration::from_secs(5);
/// How long a viewer waits for a match to appear in storage after asking for it (a heartbeat, an
/// upload and the manifest's cache).
const WATCH_WAIT: Duration = Duration::from_secs(20);
/// The engine closed (or hung) and the file stopped growing: the broadcast is over.
const STALLED: Duration = Duration::from_secs(8);
/// Segments downloaded at once when a viewer joins late (the whole match is replayed from frame 0).
const PARALLEL_DOWNLOADS: usize = 16;

fn http() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(new_http_client).clone()
}

fn new_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .unwrap_or_default()
}

/// Work folder of the broadcasts (outside the program folder).
fn pasta_base() -> PathBuf {
    crate::pastas::cache().join("transmissao")
}

fn pasta_nova(tipo: &str) -> Option<PathBuf> {
    let mut random = [0u8; 8];
    getrandom::getrandom(&mut random).ok()?;
    let pasta = pasta_base().join(format!("{tipo}-{:016x}", u64::from_le_bytes(random)));
    std::fs::create_dir_all(&pasta).ok()?;
    Some(pasta)
}

/// Leftovers of earlier broadcasts (Client closed in the middle of one).
pub fn limpar_antigas() {
    let _ = std::fs::remove_dir_all(pasta_base());
}

// ---------------------------------------------------------------------------------------------
// Stream header
// ---------------------------------------------------------------------------------------------

/// Size of the header once its first 8 bytes arrived; `Err` if this is not a broadcast stream.
pub(super) fn header_size(data: &[u8]) -> Result<Option<usize>, String> {
    if data.len() < 8 {
        return Ok(None);
    }
    if &data[..4] != MAGIC {
        return Err("not a broadcast stream".into());
    }
    let size = usize::from(u16::from_le_bytes([data[6], data[7]]));
    if size <= FIXED_HEADER_BYTES {
        return Err(format!("header size {size}"));
    }
    Ok(Some(size))
}

/// ROM name of the stream, once the whole header is there.
pub(super) fn stream_rom(data: &[u8]) -> Option<String> {
    let size = header_size(data).ok()??;
    if data.len() < size {
        return None;
    }
    let length = usize::from(data[FIXED_HEADER_BYTES]);
    let name = data.get(FIXED_HEADER_BYTES + 1..FIXED_HEADER_BYTES + 1 + length)?;
    let name = std::str::from_utf8(name).ok()?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then(|| name.to_string())
}

// ---------------------------------------------------------------------------------------------
// Player: upload to the relay
// ---------------------------------------------------------------------------------------------

/// Folder for the engine to write the ranked match it is about to open.
pub fn preparar_envio() -> Option<PathBuf> {
    pasta_nova("envio")
}

#[derive(Deserialize)]
struct Started {
    uid: String,
    session: String,
    key: String,
    #[serde(default, rename = "heartbeatSeconds")]
    heartbeat_seconds: u64,
}

enum StartError {
    /// broadcasting is off, the game is not allowed, or the sign-in is not valid: no broadcast this match
    Refused(String),
    Failed(String),
}

async fn start_broadcast(http: &reqwest::Client, token: &Token, rom: &str) -> Result<Started, StartError> {
    let token = token().ok_or_else(|| StartError::Refused("not signed in".into()))?;
    let response = http
        .post(format!("{}/v2/broadcasts", relay()))
        .bearer_auth(token)
        .json(&serde_json::json!({ "game": rom }))
        .send()
        .await
        .map_err(|e| StartError::Failed(e.to_string()))?;
    let status = response.status();
    if status.is_success() {
        return response.json::<Started>().await.map_err(|e| StartError::Failed(e.to_string()));
    }
    let code = response.json::<serde_json::Value>().await.ok().and_then(|v| v["error"].as_str().map(str::to_string)).unwrap_or_default();
    if status.is_client_error() {
        return Err(StartError::Refused(format!("{status} {code}")));
    }
    Err(StartError::Failed(format!("{status} {code}")))
}

enum Sent {
    Ok,
    /// the relay ended the broadcast (kill switch, another match, too long)
    Over(String),
    Failed,
}

async fn put_segment(http: &reqwest::Client, s: &Started, n: u64, body: Vec<u8>) -> Sent {
    let response = http
        .put(format!("{}/v2/broadcasts/{}/segments/{n}", relay(), s.uid))
        .query(&[("session", s.session.as_str()), ("key", s.key.as_str())])
        .body(body)
        .send()
        .await;
    let Ok(response) = response else { return Sent::Failed };
    match response.status().as_u16() {
        200..=299 => Sent::Ok,
        400 | 404 | 409 | 410 => {
            let code = response.json::<serde_json::Value>().await.ok().and_then(|v| v["error"].as_str().map(str::to_string));
            Sent::Over(code.unwrap_or_else(|| "rejected".into()))
        }
        _ => Sent::Failed,
    }
}


enum Beat {
    /// `true` once a viewer asked to watch
    Ok(bool),
    Over(String),
    Failed,
}

/// The relay's POSTs that carry nothing (heartbeat, watch, end) send `{}`: Google's front end refuses
/// a POST without a length (HTTP 411).
async fn heartbeat(http: &reqwest::Client, s: &Started) -> Beat {
    let response = http
        .post(format!("{}/v2/broadcasts/{}/heartbeat", relay(), s.uid))
        .query(&[("session", s.session.as_str()), ("key", s.key.as_str())])
        .header(reqwest::header::CONTENT_TYPE, "application/json").body("{}")
        .send()
        .await;
    let Ok(response) = response else { return Beat::Failed };
    match response.status().as_u16() {
        200..=299 => match response.json::<serde_json::Value>().await {
            Ok(v) => Beat::Ok(v["watched"].as_bool().unwrap_or(false)),
            Err(_) => Beat::Failed,
        },
        400 | 404 | 410 => {
            let code = response.json::<serde_json::Value>().await.ok().and_then(|v| v["error"].as_str().map(str::to_string));
            Beat::Over(code.unwrap_or_else(|| "rejected".into()))
        }
        _ => Beat::Failed,
    }
}

/// The upload thread yields to everything else on the player's PC.
fn lower_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

/// Recording folders of this session's ranked matches, by match id.
fn recordings() -> &'static Mutex<HashMap<u32, PathBuf>> {
    static RECORDINGS: OnceLock<Mutex<HashMap<u32, PathBuf>>> = OnceLock::new();
    RECORDINGS.get_or_init(Default::default)
}

/// The file match `match_id` was recorded to, if it was a ranked match of this session.
pub(super) fn recording_of(match_id: u32) -> Option<PathBuf> {
    crate::util::travar(recordings()).get(&match_id).map(|folder| folder.join(ARQUIVO))
}

/// Ranked matches already over (the result screen is up), by match id.
fn finished_matches() -> &'static Mutex<std::collections::HashSet<u32>> {
    static FINISHED: OnceLock<Mutex<std::collections::HashSet<u32>>> = OnceLock::new();
    FINISHED.get_or_init(Default::default)
}

/// Ranked match `match_id` showed its result: the engine pauses there until the player stops, so the
/// broadcast ends now instead of leaving the viewers waiting.
pub(super) fn match_finished(match_id: u32) {
    crate::util::travar(finished_matches()).insert(match_id);
}

fn is_finished(match_id: u32) -> bool {
    crate::util::travar(finished_matches()).contains(&match_id)
}

/// Uploads the match that engine `id` writes in `pasta` until the engine closes the game or the
/// match shows its result, from a thread of its own at the lowest priority.
pub fn iniciar_envio(app: AppHandle, pasta: PathBuf, jogo_id: String, id: u32) {
    crate::util::travar(recordings()).insert(id, pasta.clone());
    // a process id may come back
    crate::util::travar(finished_matches()).remove(&id);
    let token: Token = Arc::new(move || app.state::<crate::session::SessionState>().snapshot().token);
    let spawned = std::thread::Builder::new().name("broadcast-upload".into()).spawn(move || {
        lower_thread_priority();
        match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime.block_on(enviar(&token, &pasta, &jogo_id, id)),
            Err(e) => log::warn!("broadcast: no runtime for the upload ({e})"),
        }
    });
    if let Err(e) = spawned {
        log::warn!("broadcast: no upload thread ({e})");
    }
}

fn heartbeat_period(s: &Started) -> Duration {
    if (1..=60).contains(&s.heartbeat_seconds) { Duration::from_secs(s.heartbeat_seconds) } else { HEARTBEAT_PERIOD }
}

fn backoff(failures: u32) -> Duration {
    Duration::from_secs((1u64 << failures.min(5)).min(30))
}

async fn enviar(token: &Token, pasta: &Path, jogo_id: &str, id: u32) {
    let path = pasta.join(ARQUIVO);
    let engine_alive = || super::detector::processo_vivo(id);
    let http = new_http_client();
    let opened = Instant::now();
    let mut file = loop {
        match std::fs::File::open(&path) {
            Ok(file) => break file,
            Err(_) if engine_alive() => {
                let wait = if opened.elapsed() < Duration::from_secs(60) { Duration::from_millis(500) } else { SEGMENT_PERIOD };
                tokio::time::sleep(wait).await
            }
            Err(_) => {
                log::info!("broadcast: the engine is not broadcasting {jogo_id} (no {})", path.display());
                return;
            }
        }
    };
    let mut read: u64 = 0;
    let mut waiting: Vec<u8> = Vec::new();
    let mut last_growth = Instant::now();
    let mut session: Option<Started> = None;
    let mut next: u64 = 0;
    // segment `next`, cut once and resent byte for byte: the relay may already hold it
    let mut pending: Option<Vec<u8>> = None;
    let mut out = false;
    let mut retry_at = Instant::now();
    let mut failures = 0u32;
    // nothing goes up until a viewer asks: the match waits in `waiting` (about 100 bytes a second)
    let mut watched = false;
    let mut beat_at = Instant::now();
    // the match showed its result: the stream was closed there and nothing more is read
    let mut sealed = false;
    loop {
        if !sealed && is_finished(id) {
            sealed = true;
            tokio::time::sleep(super::replay::WRITER_SETTLE).await;
            match std::fs::read(&path).ok().and_then(|stream| super::replay::closed_stream(&stream)) {
                Some(closed) if closed.len() as u64 >= read => {
                    if !out {
                        waiting.extend_from_slice(&closed[read as usize..]);
                    }
                    read = closed.len() as u64;
                    log::info!("broadcast: {jogo_id} showed its result, ending the broadcast");
                }
                _ => log::warn!("broadcast: could not close the recording of {jogo_id} at the result"),
            }
        }
        let mut fresh = Vec::new();
        if !sealed && file.seek(SeekFrom::Start(read)).is_ok() && file.read_to_end(&mut fresh).is_ok() && !fresh.is_empty() {
            read += fresh.len() as u64;
            last_growth = Instant::now();
            if !out {
                waiting.extend_from_slice(&fresh);
            }
        }
        let stalled = sealed || (last_growth.elapsed() > STALLED && !engine_alive());

        if !out && session.is_none() && Instant::now() >= retry_at {
            match header_size(&waiting) {
                Err(e) => {
                    log::warn!("broadcast: {e}");
                    out = true;
                }
                // until the relay takes the first segment, `waiting` still starts with the header
                Ok(Some(size)) if waiting.len() >= size => {
                    let rom = stream_rom(&waiting).unwrap_or_default();
                    match start_broadcast(&http, token, &rom).await {
                        Ok(started) => {
                            log::info!("broadcast: {rom} live (session {})", started.session);
                            beat_at = Instant::now() + heartbeat_period(&started);
                            session = Some(started);
                            failures = 0;
                        }
                        Err(StartError::Refused(reason)) => {
                            log::info!("broadcast: not broadcasting {rom} ({reason})");
                            out = true;
                        }
                        Err(StartError::Failed(e)) => {
                            failures += 1;
                            log::info!("broadcast: relay unavailable ({e})");
                            if failures > 6 {
                                out = true;
                            }
                            retry_at = Instant::now() + backoff(failures);
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(s) = session.as_ref().filter(|_| !out && !watched && Instant::now() >= beat_at.max(retry_at)) {
            match heartbeat(&http, s).await {
                Beat::Ok(true) => {
                    log::info!("broadcast: someone is watching, uploading the match");
                    watched = true;
                    failures = 0;
                }
                Beat::Ok(false) => failures = 0,
                Beat::Over(reason) => {
                    log::info!("broadcast: the relay ended the broadcast ({reason})");
                    out = true;
                }
                Beat::Failed => {
                    failures += 1;
                    retry_at = Instant::now() + backoff(failures);
                }
            }
            beat_at = Instant::now() + heartbeat_period(s);
        }

        // a few segments per round catch up after a network hiccup (and carry the match so far)
        for _ in 0..8 {
            let Some(s) = session.as_ref() else { break };
            if out || !watched || Instant::now() < retry_at {
                break;
            }
            if pending.is_none() && !waiting.is_empty() {
                let take = waiting.len().min(MAX_SEGMENT_BYTES);
                pending = Some(waiting.drain(..take).collect());
            }
            let Some(body) = pending.clone() else { break };
            match put_segment(&http, s, next, body).await {
                Sent::Ok => {
                    next += 1;
                    pending = None;
                    failures = 0;
                }
                Sent::Over(reason) => {
                    log::info!("broadcast: the relay ended the broadcast ({reason})");
                    out = true;
                }
                Sent::Failed => {
                    failures += 1;
                    retry_at = Instant::now() + backoff(failures);
                }
            }
        }
        if out {
            waiting.clear();
            pending = None;
        }

        let flushed = !watched || (pending.is_none() && waiting.is_empty());
        if stalled && (flushed || out || session.is_none() || failures > 3) {
            if let Some(s) = session.as_ref().filter(|_| !out) {
                let _ = http
                    .post(format!("{}/v2/broadcasts/{}/end", relay(), s.uid))
                    .query(&[("session", s.session.as_str()), ("key", s.key.as_str())])
                    .header(reqwest::header::CONTENT_TYPE, "application/json").body("{}")
                    .send()
                    .await;
            }
            log::info!("broadcast: {jogo_id} finished ({next} segments)");
            return;
        }
        tokio::time::sleep(SEGMENT_PERIOD).await;
    }
}

// ---------------------------------------------------------------------------------------------
// Viewer
// ---------------------------------------------------------------------------------------------

struct Assistindo {
    pid: u32,
    parar: Arc<AtomicBool>,
}

fn assistindo() -> &'static Mutex<Option<Assistindo>> {
    static ATUAL: OnceLock<Mutex<Option<Assistindo>>> = OnceLock::new();
    ATUAL.get_or_init(|| Mutex::new(None))
}

/// Engine whose viewer has started to play.
static PLAYING: AtomicU32 = AtomicU32::new(0);

/// The viewer in engine `pid` has started to play the match.
pub(super) fn is_playing(pid: u32) -> bool {
    PLAYING.load(Ordering::Relaxed) == pid
}

/// Closes the watched match (engine and download).
pub(super) fn stop_watching() {
    if let Some(atual) = crate::util::travar(assistindo()).take() {
        atual.parar.store(true, Ordering::Relaxed);
        std::thread::spawn(move || super::detector::fechar_jogo(atual.pid, Duration::from_secs(3)));
    }
}

#[derive(Clone, Serialize)]
struct EventoTransmissao {
    pid: u32,
    evento: serde_json::Value,
}

/// `SHMUPX_BROADCAST {...}` line of engine `pid`'s output, forwarded to the interface as
/// `transmissao://evento` (only the viewer's engine matters to the interface).
pub fn repassar_evento(pid: u32, linha: &str) {
    let Some(json) = linha.strip_prefix("SHMUPX_BROADCAST ") else { return };
    let Ok(evento) = serde_json::from_str::<serde_json::Value>(json.trim()) else { return };
    if matches!(evento["event"].as_str(), Some("live" | "catching_up" | "playing")) {
        PLAYING.store(pid, Ordering::Relaxed);
    }
    if let Some(app) = APP.get() {
        let _ = app.emit("transmissao://evento", EventoTransmissao { pid, evento });
    }
}

static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn registrar_app(app: &AppHandle) {
    let _ = APP.set(app.clone());
    limpar_antigas();
}

#[derive(Deserialize)]
struct Room {
    #[serde(default)]
    broadcasts: Vec<RoomEntry>,
}

#[derive(Deserialize, Clone)]
struct RoomEntry {
    uid: String,
    session: String,
}

#[derive(Deserialize)]
struct Manifest {
    segments: u64,
    ended: bool,
    /// When the relay last wrote it (ms since the epoch, relay clock): every upload rewrites it.
    #[serde(default, rename = "updatedAt")]
    updated_at: u64,
    /// Set by `manifest`: no upload for `STALE` by storage's clock, so the player is gone (the relay's
    /// sweep may not have ended it yet while its instance is idle).
    #[serde(skip)]
    stale: bool,
}

/// A broadcast with no upload for this long is over for viewers (the relay ends it after 30 s too).
const STALE: Duration = Duration::from_secs(30);

/// `Date` header (IMF-fixdate, "Wed, 03 Dec 2026 14:37:42 GMT") to ms since the epoch: storage's
/// clock, so a viewer's wrong PC clock cannot make a live broadcast look stale.
fn http_date_ms(value: &str) -> Option<u64> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    let [_, day, month, year, time, "GMT"] = parts.as_slice() else { return None };
    let day: i64 = day.parse().ok()?;
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| m == month)? as i64 + 1;
    let year: i64 = year.parse().ok()?;
    let hms: Vec<i64> = time.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [h, m, s] = hms.as_slice() else { return None };
    // days from the civil date (Howard Hinnant's algorithm)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 86_400) + h * 3600 + m * 60 + s) * 1000).ok()
}

fn valid_rom(rom: &str) -> bool {
    !rom.is_empty() && rom.len() <= 32 && rom.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Live broadcasts of the room's ROMs. `Err` when storage could not be reached at all.
async fn room_entries(roms: &[String]) -> Result<Vec<RoomEntry>, ()> {
    let mut entries = Vec::new();
    let mut reached = false;
    for rom in roms.iter().map(|r| r.trim().to_ascii_lowercase()).filter(|r| valid_rom(r)) {
        let Ok(response) = http().get(format!("{}/v1/rooms/{rom}.json", objects())).timeout(Duration::from_secs(10)).send().await else { continue };
        reached = true;
        if response.status().is_success() {
            if let Ok(room) = response.json::<Room>().await {
                entries.extend(room.broadcasts);
            }
        }
    }
    if reached || roms.is_empty() { Ok(entries) } else { Err(()) }
}

async fn manifest(base: &str) -> Result<Option<Manifest>, String> {
    let response = http().get(format!("{base}manifest.json")).send().await.map_err(|e| e.to_string())?;
    let now = response.headers().get(reqwest::header::DATE).and_then(|d| d.to_str().ok()).and_then(http_date_ms);
    match response.status().as_u16() {
        200 => {
            let mut m = response.json::<Manifest>().await.map_err(|e| e.to_string())?;
            m.stale = !m.ended && m.updated_at > 0 && now.is_some_and(|now| now.saturating_sub(m.updated_at) > STALE.as_millis() as u64);
            Ok(Some(m))
        }
        403 | 404 => Ok(None),
        other => Err(format!("manifest HTTP {other}")),
    }
}

/// Segments `from..to`, in order (fetched a few at a time).
async fn segments(base: &str, from: u64, to: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut n = from;
    while n < to {
        let batch_end = (n + PARALLEL_DOWNLOADS as u64).min(to);
        let mut tasks = tokio::task::JoinSet::new();
        for k in n..batch_end {
            let url = format!("{base}{k}.seg");
            tasks.spawn(async move {
                let response = http().get(url).send().await.map_err(|e| e.to_string())?;
                if !response.status().is_success() {
                    return Err(format!("segment {k} HTTP {}", response.status()));
                }
                response.bytes().await.map(|b| (k, b.to_vec())).map_err(|e| e.to_string())
            });
        }
        let mut batch: Vec<(u64, Vec<u8>)> = Vec::new();
        while let Some(result) = tasks.join_next().await {
            batch.push(result.map_err(|e| e.to_string())??);
        }
        batch.sort_by_key(|(k, _)| *k);
        for (_, bytes) in batch {
            out.extend_from_slice(&bytes);
        }
        n = batch_end;
    }
    Ok(out)
}

async fn ask_to_watch(token: Option<String>, uid: &str, session: &str) -> Result<(), String> {
    let Some(token) = token else {
        log::warn!("watch: not signed in");
        return Err("ASSISTIR_SEM_CONEXAO".into());
    };
    let response = http()
        .post(format!("{}/v2/broadcasts/{uid}/watch", relay()))
        .query(&[("session", session)])
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/json").body("{}")
        .send()
        .await
        .map_err(|e| {
            log::warn!("watch: relay unavailable ({e})");
            "ASSISTIR_SEM_CONEXAO".to_string()
        })?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        404 | 410 => Err("ASSISTIR_NAO_TRANSMITE".into()),
        status => {
            log::warn!("watch: relay answered HTTP {status}");
            Err("ASSISTIR_SEM_CONEXAO".into())
        }
    }
}

/// The match of `uid` so far, from storage: its folder, manifest and every segment. When nobody watched
/// it yet, asks the relay (the player's Client starts uploading at its next heartbeat) and waits.
async fn open_broadcast(token: Option<String>, uid: &str, session: &str) -> Result<(String, Manifest, Vec<u8>), String> {
    let base = format!("{}/v1/b/{uid}/{session}/", objects());
    let offline = |e: String| {
        log::warn!("watch: {e}");
        "ASSISTIR_SEM_CONEXAO".to_string()
    };
    let mut asked = false;
    let deadline = Instant::now() + WATCH_WAIT;
    let m = loop {
        match manifest(&base).await.map_err(offline)? {
            Some(m) if m.ended || m.stale => return Err("ASSISTIR_NAO_TRANSMITE".into()),
            Some(m) if m.segments > 0 => break m,
            _ if !asked => {
                ask_to_watch(token.clone(), uid, session).await?;
                asked = true;
            }
            _ if Instant::now() >= deadline => {
                log::info!("watch: {uid}'s match did not reach storage in {} s", WATCH_WAIT.as_secs());
                return Err("ASSISTIR_COMECANDO".into());
            }
            _ => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    };
    let start = segments(&base, 0, m.segments).await.map_err(offline)?;
    Ok((base, m, start))
}

/// Appends new segments to the file the engine reads, until the match ends or watching stops.
async fn baixar(base: String, mut arquivo: std::fs::File, mut have: u64, parar: Arc<AtomicBool>, pid: u32) {
    let mut failures = 0u32;
    while !parar.load(Ordering::Relaxed) && super::detector::processo_vivo(pid) {
        tokio::time::sleep(SEGMENT_PERIOD).await;
        let m = match manifest(&base).await {
            Ok(Some(m)) => m,
            Ok(None) => return,
            Err(e) => {
                failures += 1;
                log::info!("watch: {e}");
                tokio::time::sleep(backoff(failures.min(3))).await;
                continue;
            }
        };
        if m.segments > have {
            match segments(&base, have, m.segments).await {
                Ok(bytes) => {
                    if arquivo.write_all(&bytes).is_err() || arquivo.flush().is_err() {
                        log::warn!("watch: could not write the broadcast file");
                        return;
                    }
                    have = m.segments;
                    failures = 0;
                }
                Err(e) => {
                    failures += 1;
                    log::info!("watch: {e}");
                    continue;
                }
            }
        }
        if m.ended && have >= m.segments {
            return;
        }
        if m.stale && have >= m.segments {
            // the player is gone without an end record: the engine would wait forever, so the room
            // notice says the match is over (the window stays on the last frame)
            log::info!("watch: no upload for {} s, the broadcast is over", STALE.as_secs());
            if let Some(app) = APP.get() {
                let _ = app.emit("transmissao://evento", EventoTransmissao { pid, evento: serde_json::json!({ "event": "ended", "reason": "stale" }) });
            }
            return;
        }
    }
}

/// Double click on a player of the room in a ranked match: opens the ShmupX Emulator as a viewer, in
/// a window, with that match, and returns the engine's process (its `transmissao://evento` events
/// belong to this match). Errors for the interface: `ASSISTIR_NAO_TRANSMITE` (not broadcasting or
/// over), `ASSISTIR_COMECANDO` (the match has not reached storage yet), `ASSISTIR_SEM_CONEXAO`,
/// `ASSISTIR_SEM_ROM:<rom>`, or the emulator's message.
#[tauri::command]
pub async fn transmissao_assistir(
    app: AppHandle,
    uid: String,
    roms: Vec<String>,
    motor_video: Option<super::emulador::VideoDoMotor>,
) -> Result<u32, String> {
    if uid.is_empty() || uid.len() > 128 || !uid.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("ASSISTIR_NAO_TRANSMITE".into());
    }
    stop_watching();
    let entries = room_entries(&roms).await.map_err(|_| "ASSISTIR_SEM_CONEXAO".to_string())?;
    let Some(entry) = entries.into_iter().find(|e| e.uid == uid) else { return Err("ASSISTIR_NAO_TRANSMITE".into()) };
    if !entry.session.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("ASSISTIR_NAO_TRANSMITE".into());
    }
    let token = app.state::<crate::session::SessionState>().snapshot().token;
    let (base, m, start) = open_broadcast(token, &uid, &entry.session).await?;
    let rom = stream_rom(&start).ok_or("ASSISTIR_COMECANDO")?;
    // the broadcast game must be one of this room's ROMs
    if !roms.iter().any(|r| r.trim().eq_ignore_ascii_case(&rom)) {
        log::warn!("watch: {uid} broadcasts {rom}, not one of the room's ROMs {roms:?}");
        return Err("ASSISTIR_NAO_TRANSMITE".into());
    }
    let Viewer { pid, file, stop, folder } = open_viewer(&app, &rom, &start, motor_video).await?;
    log::info!("watch: {uid} ({rom}) in engine {pid}");
    tauri::async_runtime::spawn(async move {
        baixar(base, file, m.segments, stop, pid).await;
        close_with_engine(pid, folder).await;
    });
    Ok(pid)
}

/// An engine opened as a viewer of a broadcast stream. Whoever opened it appends the rest of the
/// stream to `file` until `stop` is set, then calls [`close_with_engine`].
pub(super) struct Viewer {
    pub pid: u32,
    pub file: std::fs::File,
    pub stop: Arc<AtomicBool>,
    pub folder: PathBuf,
}

/// Opens the ShmupX Emulator, in a window, as a viewer of the stream of `rom` that begins with `start`.
pub(super) async fn open_viewer(app: &AppHandle, rom: &str, start: &[u8], motor_video: Option<super::emulador::VideoDoMotor>) -> Result<Viewer, String> {
    let destino = pasta_nova("assistir").ok_or("não foi possível preparar a pasta da transmissão")?;
    let mut arquivo = std::fs::File::create(destino.join(ARQUIVO)).map_err(|e| format!("não foi possível preparar a transmissão: {e}"))?;
    arquivo.write_all(start).map_err(|e| format!("não foi possível preparar a transmissão: {e}"))?;
    let _ = arquivo.flush();

    let video = super::emulador::VideoDoMotor {
        // the MiSTer TV keeps showing the player's own games, not a watched one: here, the monitor only
        resolution: match motor_video.as_ref().map(|v| v.resolution.as_str()) {
            Some("mister") | None => "native".into(),
            Some(outra) => outra.into(),
        },
        ..motor_video.unwrap_or_default()
    };
    let motor = super::emulador::motor(app).map(|m| super::emulador::Motor { ranking: false, video, assistir: Some(destino.clone()), ..m });
    let roms_do_jogo = vec![rom.to_string()];
    let aberto = tauri::async_runtime::spawn_blocking(move || super::emulador::abrir(&crate::pastas::roms(), &roms_do_jogo, true, motor.as_ref()))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    let aberto = match aberto {
        Ok(aberto) => aberto,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&destino);
            log::warn!("watch: {e}");
            if e.contains("não está nas pastas de ROMs") {
                return Err(format!("ASSISTIR_SEM_ROM:{rom}"));
            }
            return Err(e);
        }
    };
    let pid = aberto.id;
    PLAYING.store(0, Ordering::Relaxed);
    let parar = Arc::new(AtomicBool::new(false));
    *crate::util::travar(assistindo()) = Some(Assistindo { pid, parar: parar.clone() });
    Ok(Viewer { pid, file: arquivo, stop: parar, folder: destino })
}

/// The engine stays on the last frame until the viewer closes the window; the folder goes with it.
pub(super) async fn close_with_engine(pid: u32, folder: PathBuf) {
    while super::detector::processo_vivo(pid) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let _ = std::fs::remove_dir_all(&folder);
    let mut atual = crate::util::travar(assistindo());
    if atual.as_ref().is_some_and(|a| a.pid == pid) {
        *atual = None;
    }
}

/// Closes the watched match.
#[tauri::command]
pub fn transmissao_parar_assistir() {
    stop_watching();
}

/// Who is broadcasting a ranked match of the room's ROMs now (so the room shows who can be watched).
/// Empty while broadcasting is off: the relay ends every broadcast and the snapshots empty out.
#[tauri::command]
pub async fn transmissao_ativas(roms: Vec<String>) -> Vec<String> {
    // a player who is gone leaves the snapshot within a minute (the relay's sweep); watching them before
    // that is refused by the relay
    let mut uids: Vec<String> = room_entries(&roms).await.unwrap_or_default().into_iter().map(|e| e.uid).collect();
    uids.sort();
    uids.dedup();
    uids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(rom: &str) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend_from_slice(MAGIC);
        h.extend_from_slice(&1u16.to_le_bytes());
        let size = FIXED_HEADER_BYTES + 1 + rom.len() + 1;
        h.extend_from_slice(&(size as u16).to_le_bytes());
        h.resize(FIXED_HEADER_BYTES, 0);
        h.push(rom.len() as u8);
        h.extend_from_slice(rom.as_bytes());
        h.push(0); // no real-time clocks
        h
    }

    #[test]
    fn reads_the_rom_once_the_header_is_complete() {
        let h = header("ddonpach");
        assert_eq!(header_size(&h[..7]), Ok(None));
        assert_eq!(header_size(&h), Ok(Some(h.len())));
        assert_eq!(stream_rom(&h[..h.len() - 1]), None);
        assert_eq!(stream_rom(&h).as_deref(), Some("ddonpach"));
        let mut stream = h.clone();
        stream.extend_from_slice(&[1, 0, 0, 0, 0, 1, 0]);
        assert_eq!(stream_rom(&stream).as_deref(), Some("ddonpach"));
    }

    #[test]
    fn reads_storage_dates() {
        assert_eq!(http_date_ms("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(http_date_ms("Thu, 03 Dec 2026 14:37:42 GMT"), Some(1_796_308_662_000));
        assert_eq!(http_date_ms("Tue, 29 Feb 2028 23:59:59 GMT"), Some(1_835_481_599_000));
        assert_eq!(http_date_ms("Thursday, 03-Dec-26 14:37:42 GMT"), None);
        assert_eq!(http_date_ms(""), None);
    }

    /// The production relay behind Google's front end takes the body-less POSTs (a POST without a length
    /// gets HTTP 411 there, never locally): an unknown session must come back as over, not as a failure.
    #[test]
    #[ignore = "calls the production relay"]
    fn relay_takes_heartbeats_through_google_front_end() {
        let s = Started { uid: "nobody".into(), session: "none".into(), key: "none".into(), heartbeat_seconds: 5 };
        let beat = tokio::runtime::Runtime::new().unwrap().block_on(heartbeat(&new_http_client(), &s));
        assert!(matches!(beat, Beat::Over(ref reason) if reason == "session_closed"), "the relay answered the heartbeat");
    }

    #[test]
    fn rejects_other_files() {
        let mut h = header("ket");
        h[0] = b'X';
        assert!(header_size(&h).is_err());
        let mut old = header("ket");
        old[6] = 10;
        old[7] = 0;
        assert!(header_size(&old).is_err());
        assert!(!valid_rom("../x") && valid_rom("ddp3"));
    }

    /// End to end with the local relay (`shmupx-cast` in local mode, which also serves the objects) and
    /// this PC's engine: the player's ranked goes to the relay through `enviar`; the viewer joins late,
    /// downloads through `segments`/`baixar` and replays the match to the end without a desync.
    /// `SHMUPX_CAST_URL=http://127.0.0.1:8090 SHMUPX_BROADCAST_OBJECTS=http://127.0.0.1:8090/objects
    /// SHMUPX_TEST_ENGINE=<engine folder> SHMUPX_TEST_ROMS=<ROM folder> [SHMUPX_TEST_GAME=ddonpach]`.
    #[test]
    #[ignore = "opens this PC's ShmupX Emulator and uses the local relay"]
    fn broadcast_end_to_end() {
        use std::process::{Command, Stdio};
        let engine = PathBuf::from(std::env::var("SHMUPX_TEST_ENGINE").expect("SHMUPX_TEST_ENGINE"));
        let roms = std::env::var("SHMUPX_TEST_ROMS").expect("SHMUPX_TEST_ROMS");
        let game = std::env::var("SHMUPX_TEST_GAME").unwrap_or_else(|_| "ddonpach".into());
        let tmp = std::env::temp_dir().join("shmupx-broadcast-test");
        let _ = std::fs::remove_dir_all(&tmp);
        let (player_dir, viewer_dir, data) = (tmp.join("player"), tmp.join("viewer"), tmp.join("data"));
        for p in [&player_dir, &viewer_dir, &data] {
            std::fs::create_dir_all(p).unwrap();
        }
        let d = data.to_string_lossy().into_owned();
        let common = ["-rompath", &roms, "-cfg_directory", &d, "-nvram_directory", &d, "-inipath", &d, "-skip_gameinfo", "-window", "-plugin", "shmupx", "-video", "none", "-sound", "none"];
        let exe = engine.join("shmupx-engine.exe");
        let mut player = Command::new(&exe)
            .arg(&game).args(common).arg("-shmupx_ranked").arg(format!("-{OPCAO_ENVIO}")).arg(&player_dir)
            .current_dir(&engine).stdin(Stdio::piped()).stdout(std::fs::File::create(tmp.join("player.txt")).unwrap()).stderr(Stdio::null())
            .spawn().expect("player's engine");
        let viewer_out = tmp.join("viewer.txt");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let token: Token = Arc::new(|| Some("test:playertest".to_string()));
            let (folder, pid) = (player_dir.clone(), player.id());
            let upload = tokio::spawn(async move { enviar(&token, &folder, "test", pid).await });
            // the viewer joins in the middle of the match
            tokio::time::sleep(Duration::from_secs(25)).await;
            let entries = room_entries(std::slice::from_ref(&game)).await.expect("room snapshot");
            let entry = entries.into_iter().find(|e| e.uid == "playertest").expect("player listed in the room");
            assert_eq!(transmissao_ativas(vec![game.clone()]).await, vec!["playertest".to_string()], "live broadcast shown in the room");
            let base = format!("{}/v1/b/playertest/{}/", objects(), entry.session);
            assert!(manifest(&base).await.unwrap().is_none(), "nothing uploaded before someone watches");
            let asked = Instant::now();
            let (base, m, start) = open_broadcast(Some("test:viewertest".into()), "playertest", &entry.session).await.expect("open the broadcast");
            println!("the match reached storage {:.1} s after asking", asked.elapsed().as_secs_f32());
            assert_eq!(stream_rom(&start).as_deref(), Some(game.as_str()));
            let mut file = std::fs::File::create(viewer_dir.join(ARQUIVO)).unwrap();
            file.write_all(&start).unwrap();
            let mut viewer = Command::new(&exe)
                .arg(&game).args(common).arg(format!("-{OPCAO_ASSISTIR}")).arg(&viewer_dir)
                .current_dir(&engine).stdin(Stdio::piped()).stdout(std::fs::File::create(&viewer_out).unwrap()).stderr(Stdio::null())
                .spawn().expect("viewer's engine");
            let stop = Arc::new(AtomicBool::new(false));
            let download = tokio::spawn(baixar(base, file, m.segments, stop.clone(), viewer.id()));
            tokio::time::sleep(Duration::from_secs(40)).await;
            // the player closes the game like the Client does (plugin command `sair`)
            player.stdin.as_mut().unwrap().write_all(b"sair\n").unwrap();
            let _ = tokio::task::spawn_blocking(move || player.wait()).await;
            tokio::time::timeout(Duration::from_secs(40), upload).await.expect("the upload ends with the game").unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            while Instant::now() < deadline && !std::fs::read_to_string(&viewer_out).unwrap_or_default().contains("\"ended\"") {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            stop.store(true, Ordering::Relaxed);
            let _ = viewer.kill();
            let _ = download.await;
            assert!(transmissao_ativas(vec![game.clone()]).await.is_empty(), "ended broadcast gone from the room");
        });
        let events = std::fs::read_to_string(&viewer_out).unwrap();
        println!("{events}");
        assert!(events.contains("\"live\""), "the viewer caught up with the match");
        assert!(events.contains("\"ended\""), "the viewer reached the end of the match");
        assert!(!events.contains("\"desync\""), "no desync");
        assert!(!events.contains("\"error\""), "no error");
    }
}
