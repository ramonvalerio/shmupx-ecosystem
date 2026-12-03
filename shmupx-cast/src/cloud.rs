//! Where the relay keeps things. On Cloud Run: broadcast records and the kill switch in Firestore,
//! stream segments, manifests and room snapshots as public Cloud Storage objects (viewers read those
//! straight from storage, never from the relay). Local mode (`SHMUPX_CAST_LOCAL_DIR`): records in
//! memory and objects on disk, served by the relay itself, for tests and load tests without a
//! Google project.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Map, Value, json};

const METADATA_TOKEN_URL: &str = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// One broadcast: the player's current ranked match. Keyed by the player's uid (one at a time).
#[derive(Clone, Debug, Default)]
pub struct Broadcast {
    pub uid: String,
    pub game: String,
    pub session: String,
    pub key: String,
    pub started_at: u64,
    /// last heartbeat or segment from the player's Client
    pub last_seen_at: u64,
    /// when a viewer first asked to watch (0: nobody yet, so the Client uploads nothing)
    pub wanted_at: u64,
    pub segments: u64,
    pub bytes: u64,
    pub ended: bool,
}

/// `config/broadcast`: the kill switch and the games that may be watched.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub enabled: bool,
    pub games: Vec<String>,
}

impl Config {
    pub fn allows(&self, game: &str) -> bool {
        self.enabled && self.games.iter().any(|g| g == game)
    }
}

pub enum Cache {
    /// segments never change once written
    Immutable,
    /// manifests: viewers poll them
    Manifest,
    /// room snapshots: everyone in the room reads them
    Room,
}

impl Cache {
    pub fn header(&self) -> &'static str {
        match self {
            Cache::Immutable => "public, max-age=31536000, immutable",
            Cache::Manifest => "public, max-age=1",
            Cache::Room => "public, max-age=5",
        }
    }

    pub fn for_path(path: &str) -> Cache {
        if path.ends_with("/manifest.json") {
            Cache::Manifest
        } else if path.starts_with("v1/rooms/") {
            Cache::Room
        } else {
            Cache::Immutable
        }
    }
}

pub enum Cloud {
    Google(Google),
    Local(Local),
}

pub struct Google {
    http: reqwest::Client,
    bucket: String,
    /// `projects/<id>/databases/(default)/documents`
    documents: String,
    token: tokio::sync::Mutex<Option<(String, u64)>>,
}

pub struct Local {
    pub dir: PathBuf,
    config: Mutex<Config>,
    broadcasts: Mutex<HashMap<String, Broadcast>>,
}

#[derive(Debug)]
pub struct CloudError(pub String);

impl std::fmt::Display for CloudError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type Result<T> = std::result::Result<T, CloudError>;

fn err(context: &str, e: impl std::fmt::Display) -> CloudError {
    CloudError(format!("{context}: {e}"))
}

impl Cloud {
    pub fn google(project: String, bucket: String) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().expect("HTTP client");
        Cloud::Google(Google {
            http,
            bucket,
            documents: format!("projects/{project}/databases/(default)/documents"),
            token: tokio::sync::Mutex::new(None),
        })
    }

    /// Local mode starts with broadcasting on for every game in `games` (tests flip it with `set_config`).
    pub fn local(dir: PathBuf, games: Vec<String>) -> Self {
        Cloud::Local(Local {
            dir,
            config: Mutex::new(Config { enabled: true, games }),
            broadcasts: Mutex::new(HashMap::new()),
        })
    }

    /// Public address of the objects (`<base>/<path>`).
    pub fn objects_base(&self, local_base: &str) -> String {
        match self {
            Cloud::Google(g) => format!("https://storage.googleapis.com/{}", g.bucket),
            Cloud::Local(_) => format!("{local_base}/objects"),
        }
    }

    pub async fn put_object(&self, path: &str, body: Vec<u8>, content_type: &str) -> Result<()> {
        let cache = Cache::for_path(path).header();
        match self {
            Cloud::Google(g) => {
                let token = g.access_token().await?;
                let url = format!("https://storage.googleapis.com/{}/{}", g.bucket, path);
                let response = g
                    .http
                    .put(url)
                    .bearer_auth(token)
                    .header("content-type", content_type)
                    .header("cache-control", cache)
                    .body(body)
                    .send()
                    .await
                    .map_err(|e| err("storage upload", e))?;
                if !response.status().is_success() {
                    return Err(CloudError(format!("storage upload {path}: HTTP {}", response.status())));
                }
                Ok(())
            }
            Cloud::Local(l) => {
                let file = l.dir.join(path);
                if let Some(parent) = file.parent() {
                    tokio::fs::create_dir_all(parent).await.map_err(|e| err("local dir", e))?;
                }
                // write then rename: a reader never sees half a file
                let partial = file.with_extension(format!("{}.partial", uuid::Uuid::new_v4().simple()));
                tokio::fs::write(&partial, body).await.map_err(|e| err("local write", e))?;
                tokio::fs::rename(&partial, &file).await.map_err(|e| err("local rename", e))
            }
        }
    }

    pub async fn config(&self) -> Result<Config> {
        match self {
            Cloud::Google(g) => {
                let Some(fields) = g.get_document("config/broadcast").await? else { return Ok(Config::default()) };
                Ok(Config {
                    enabled: bool_field(&fields, "enabled"),
                    games: fields
                        .get("games")
                        .and_then(|v| v.get("arrayValue"))
                        .and_then(|v| v.get("values"))
                        .and_then(|v| v.as_array())
                        .map(|values| values.iter().filter_map(|v| v.get("stringValue")?.as_str().map(str::to_string)).collect())
                        .unwrap_or_default(),
                })
            }
            Cloud::Local(l) => Ok(l.config.lock().unwrap().clone()),
        }
    }

    /// An object as stored now (authenticated, so no edge cache in between); `None` when missing.
    pub async fn get_object(&self, path: &str) -> Result<Option<Vec<u8>>> {
        match self {
            Cloud::Google(g) => {
                let token = g.access_token().await?;
                let url = format!("https://storage.googleapis.com/{}/{}", g.bucket, path);
                let response = g.http.get(url).bearer_auth(token).send().await.map_err(|e| err("storage read", e))?;
                if response.status() == reqwest::StatusCode::NOT_FOUND {
                    return Ok(None);
                }
                if !response.status().is_success() {
                    return Err(CloudError(format!("storage read {path}: HTTP {}", response.status())));
                }
                Ok(Some(response.bytes().await.map_err(|e| err("storage read", e))?.to_vec()))
            }
            Cloud::Local(l) => Ok(tokio::fs::read(l.dir.join(path)).await.ok()),
        }
    }

    pub fn set_local_config(&self, config: Config) {
        if let Cloud::Local(l) = self {
            *l.config.lock().unwrap() = config;
        }
    }

    pub async fn broadcast(&self, uid: &str) -> Result<Option<Broadcast>> {
        match self {
            Cloud::Google(g) => Ok(g.get_document(&format!("broadcasts/{uid}")).await?.map(|f| broadcast_from(uid, &f))),
            Cloud::Local(l) => Ok(l.broadcasts.lock().unwrap().get(uid).cloned()),
        }
    }

    pub async fn put_broadcast(&self, b: &Broadcast) -> Result<()> {
        match self {
            Cloud::Google(g) => g.patch_document(&format!("broadcasts/{}", b.uid), broadcast_fields(b)).await,
            Cloud::Local(l) => {
                l.broadcasts.lock().unwrap().insert(b.uid.clone(), b.clone());
                Ok(())
            }
        }
    }

    /// Broadcasts not ended yet, in every game (a few dozen at most).
    pub async fn live_broadcasts(&self) -> Result<Vec<Broadcast>> {
        match self {
            Cloud::Google(g) => g.query_live().await,
            Cloud::Local(l) => Ok(l.broadcasts.lock().unwrap().values().filter(|b| !b.ended).cloned().collect()),
        }
    }
}

impl Google {
    async fn access_token(&self) -> Result<String> {
        let mut cached = self.token.lock().await;
        if let Some((token, expires)) = cached.as_ref() {
            if now_ms() + 60_000 < *expires {
                return Ok(token.clone());
            }
        }
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
            expires_in: u64,
        }
        let token: Token = self
            .http
            .get(METADATA_TOKEN_URL)
            .header("metadata-flavor", "Google")
            .send()
            .await
            .map_err(|e| err("metadata token", e))?
            .json()
            .await
            .map_err(|e| err("metadata token", e))?;
        *cached = Some((token.access_token.clone(), now_ms() + token.expires_in * 1000));
        Ok(token.access_token)
    }

    fn url(&self, path: &str) -> String {
        format!("https://firestore.googleapis.com/v1/{}/{path}", self.documents)
    }

    async fn get_document(&self, path: &str) -> Result<Option<Map<String, Value>>> {
        let token = self.access_token().await?;
        let response = self.http.get(self.url(path)).bearer_auth(token).send().await.map_err(|e| err("firestore get", e))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(CloudError(format!("firestore get {path}: HTTP {}", response.status())));
        }
        let document: Value = response.json().await.map_err(|e| err("firestore get", e))?;
        Ok(Some(document.get("fields").and_then(|f| f.as_object()).cloned().unwrap_or_default()))
    }

    /// replaces the whole document (creates it if missing)
    async fn patch_document(&self, path: &str, fields: Value) -> Result<()> {
        let token = self.access_token().await?;
        let response = self
            .http
            .patch(self.url(path))
            .bearer_auth(token)
            .json(&json!({ "fields": fields }))
            .send()
            .await
            .map_err(|e| err("firestore write", e))?;
        if !response.status().is_success() {
            return Err(CloudError(format!("firestore write {path}: HTTP {}", response.status())));
        }
        Ok(())
    }

    async fn query_live(&self) -> Result<Vec<Broadcast>> {
        let token = self.access_token().await?;
        let query = json!({ "structuredQuery": {
            "from": [{ "collectionId": "broadcasts" }],
            "where": { "fieldFilter": { "field": { "fieldPath": "ended" }, "op": "EQUAL", "value": { "booleanValue": false } } },
            "limit": 1000,
        }});
        let url = format!("https://firestore.googleapis.com/v1/{}:runQuery", self.documents);
        let response = self.http.post(url).bearer_auth(token).json(&query).send().await.map_err(|e| err("firestore query", e))?;
        if !response.status().is_success() {
            return Err(CloudError(format!("firestore query: HTTP {}", response.status())));
        }
        let rows: Vec<Value> = response.json().await.map_err(|e| err("firestore query", e))?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let document = row.get("document")?;
                let uid = document.get("name")?.as_str()?.rsplit('/').next()?.to_string();
                Some(broadcast_from(&uid, document.get("fields")?.as_object()?))
            })
            .collect())
    }
}

fn string_field(fields: &Map<String, Value>, name: &str) -> String {
    fields.get(name).and_then(|v| v.get("stringValue")).and_then(|v| v.as_str()).unwrap_or_default().to_string()
}

fn int_field(fields: &Map<String, Value>, name: &str) -> u64 {
    fields.get(name).and_then(|v| v.get("integerValue")).and_then(|v| v.as_str()).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn bool_field(fields: &Map<String, Value>, name: &str) -> bool {
    fields.get(name).and_then(|v| v.get("booleanValue")).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn broadcast_from(uid: &str, f: &Map<String, Value>) -> Broadcast {
    Broadcast {
        uid: uid.to_string(),
        game: string_field(f, "game"),
        session: string_field(f, "session"),
        key: string_field(f, "key"),
        started_at: int_field(f, "startedAt"),
        last_seen_at: int_field(f, "lastSeenAt"),
        wanted_at: int_field(f, "wantedAt"),
        segments: int_field(f, "segments"),
        bytes: int_field(f, "bytes"),
        ended: bool_field(f, "ended"),
    }
}

fn broadcast_fields(b: &Broadcast) -> Value {
    json!({
        "game": { "stringValue": b.game },
        "session": { "stringValue": b.session },
        "key": { "stringValue": b.key },
        "startedAt": { "integerValue": b.started_at.to_string() },
        "lastSeenAt": { "integerValue": b.last_seen_at.to_string() },
        "wantedAt": { "integerValue": b.wanted_at.to_string() },
        "segments": { "integerValue": b.segments.to_string() },
        "bytes": { "integerValue": b.bytes.to_string() },
        "ended": { "booleanValue": b.ended },
    })
}
