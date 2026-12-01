//! shmupx-cast: relay da transmissão da partida (modo telespectador do ShmupX Client).
//!
//! Quem joga manda, em pedaços, o `stream.bin` que o ShmupX Engine grava (`-shmupx_cast_out`):
//! cabeçalho, controles de cada quadro e quadros-chave (ver shmupx-engine/docs/TRANSMISSAO.md). O
//! relay guarda só o fim da transmissão, a partir do penúltimo quadro-chave completo, e entrega a
//! quem assiste: quem entra recebe o cabeçalho e tudo desde o último quadro-chave completo; depois,
//! o que chegar (long-poll). Roda numa instância só (Cloud Run `--max-instances 1`): o estado fica
//! na memória e todo mundo fala com o mesmo processo.
//!
//! Rotas (`/v1`):
//! - `POST /casts` (Authorization: Bearer <ID token do Firebase>, `{"game": "<id>"}`): começa a
//!   transmissão do jogador (substitui a anterior) e devolve a chave de envio e a sessão.
//! - `PUT /casts/{uid}/bytes?key&session&off` + corpo: acrescenta os bytes a partir de `off` (o
//!   primeiro envio, `off=0`, traz o cabeçalho e `x-cast-header: <tamanho>`). `x-cast-marks:
//!   off:quadro,...` marca onde começa cada KEYMARK; `x-cast-ready: quadro,...` avisa que o KEYDATA
//!   desses quadros chegou inteiro. Responde `{"next": n}` (409 se `off` passou do fim).
//! - `POST /casts/{uid}/end?key&session`: quem joga fechou o jogo.
//! - `GET /casts/{uid}/watch[?session&from]`: sem `from`, cabeçalho + desde o último quadro-chave
//!   completo; com `from`, o que houver a partir dali (espera até 25 s). `x-cast-session`,
//!   `x-cast-next` e `x-cast-ended` nas respostas; 410 = sessão nova ou atrás demais (entrar de novo).
//! - `GET /casts?game=<id>`: quem está transmitindo o jogo agora.

mod auth;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Notify;
use tower_http::cors::CorsLayer;

/// Long-poll de quem assiste.
const ESPERA: Duration = Duration::from_secs(25);
/// Sem envio há mais que isso, a transmissão some (quem joga caiu ou fechou o Client).
const SEM_ENVIO: Duration = Duration::from_secs(60);
/// Depois do fim, quem assiste ainda tem este tempo para ler o resto.
const DEPOIS_DO_FIM: Duration = Duration::from_secs(120);
/// Ativa na lista da sala: algum envio nos últimos 30 s.
const ATIVA: Duration = Duration::from_secs(30);
const MAX_ENVIO: usize = 8 << 20;
const MAX_GUARDADO: usize = 24 << 20;
const MAX_TRANSMISSOES: usize = 500;

struct Marca {
    off: u64,
    quadro: u32,
    pronta: bool,
}

struct Transmissao {
    jogo: String,
    chave: String,
    sessao: u64,
    inicio_ms: u64,
    cabecalho: Vec<u8>,
    base: u64,
    dados: Vec<u8>,
    marcas: Vec<Marca>,
    fim: Option<Instant>,
    ultimo_envio: Instant,
    aviso: Arc<Notify>,
}

impl Transmissao {
    fn fim_dos_dados(&self) -> u64 {
        self.base + self.dados.len() as u64
    }

    /// guarda a partir do penúltimo quadro-chave completo (quem assiste perto do fim não perde nada);
    /// passou do limite, só o último
    fn aparar(&mut self) {
        let prontas: Vec<u64> = self.marcas.iter().filter(|m| m.pronta).map(|m| m.off).collect();
        let mut corte = if prontas.len() >= 2 { prontas[prontas.len() - 2] } else { self.base };
        if self.dados.len() > MAX_GUARDADO {
            if let Some(&ultima) = prontas.last() {
                corte = ultima;
            }
        }
        if corte > self.base {
            let n = (corte - self.base) as usize;
            self.dados.drain(..n.min(self.dados.len()));
            self.base = corte;
            self.marcas.retain(|m| m.off >= corte);
        }
    }

    fn ultima_pronta(&self) -> Option<u64> {
        self.marcas.iter().rev().find(|m| m.pronta).map(|m| m.off)
    }
}

#[derive(Clone)]
struct Estado {
    transmissoes: Arc<Mutex<HashMap<String, Transmissao>>>,
    verificador: Arc<auth::Verificador>,
    proxima_sessao: Arc<Mutex<u64>>,
    /// Testes locais: `Bearer teste:<uid>` vale como login (nunca no Cloud Run).
    sem_login: bool,
}

fn agora_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn erro(status: StatusCode, mensagem: &str) -> Response {
    (status, Json(json!({ "error": mensagem }))).into_response()
}

fn id_valido(texto: &str) -> bool {
    !texto.is_empty() && texto.len() <= 128 && texto.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Deserialize)]
struct Comecar {
    game: String,
}

async fn comecar(State(estado): State<Estado>, cabecalhos: HeaderMap, Json(corpo): Json<Comecar>) -> Response {
    let token = cabecalhos.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    let Some(token) = token else { return erro(StatusCode::UNAUTHORIZED, "token ausente") };
    let uid = match token.strip_prefix("teste:").filter(|_| estado.sem_login) {
        Some(uid) => Some(uid.to_string()),
        None => estado.verificador.uid(token).await,
    };
    let Some(uid) = uid.filter(|uid| id_valido(uid)) else { return erro(StatusCode::UNAUTHORIZED, "token inválido ou expirado") };
    if !id_valido(&corpo.game) {
        return erro(StatusCode::BAD_REQUEST, "jogo inválido");
    }
    let sessao = {
        let mut proxima = estado.proxima_sessao.lock().unwrap();
        *proxima += 1;
        *proxima
    };
    let chave = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let mut transmissoes = estado.transmissoes.lock().unwrap();
    if transmissoes.len() >= MAX_TRANSMISSOES && !transmissoes.contains_key(&uid) {
        return erro(StatusCode::SERVICE_UNAVAILABLE, "transmissões demais agora");
    }
    // a transmissão anterior do jogador (outra partida) acaba: quem assistia entra de novo
    if let Some(anterior) = transmissoes.get(&uid) {
        anterior.aviso.notify_waiters();
    }
    transmissoes.insert(uid.clone(), Transmissao {
        jogo: corpo.game,
        chave: chave.clone(),
        sessao,
        inicio_ms: agora_ms(),
        cabecalho: Vec::new(),
        base: 0,
        dados: Vec::new(),
        marcas: Vec::new(),
        fim: None,
        ultimo_envio: Instant::now(),
        aviso: Arc::new(Notify::new()),
    });
    Json(json!({ "uid": uid, "key": chave, "session": sessao })).into_response()
}

#[derive(Deserialize)]
struct Envio {
    key: String,
    session: u64,
    off: Option<u64>,
}

fn numero_do_cabecalho(cabecalhos: &HeaderMap, nome: &str) -> Option<u64> {
    cabecalhos.get(nome)?.to_str().ok()?.trim().parse().ok()
}

async fn enviar(State(estado): State<Estado>, Path(uid): Path<String>, Query(q): Query<Envio>, cabecalhos: HeaderMap, corpo: Bytes) -> Response {
    let mut transmissoes = estado.transmissoes.lock().unwrap();
    let Some(t) = transmissoes.get_mut(&uid) else { return erro(StatusCode::NOT_FOUND, "transmissão não encontrada") };
    if t.chave != q.key || t.sessao != q.session {
        return erro(StatusCode::GONE, "sessão encerrada");
    }
    if t.fim.is_some() {
        return erro(StatusCode::GONE, "transmissão encerrada");
    }
    let off = q.off.unwrap_or(0);
    let mut corpo: &[u8] = &corpo;
    let mut off = off;
    if off == 0 && t.cabecalho.is_empty() {
        let Some(tamanho) = numero_do_cabecalho(&cabecalhos, "x-cast-header").map(|n| n as usize) else {
            return erro(StatusCode::BAD_REQUEST, "primeiro envio sem x-cast-header");
        };
        if tamanho == 0 || tamanho > 4096 || tamanho > corpo.len() {
            return erro(StatusCode::BAD_REQUEST, "cabeçalho inválido");
        }
        t.cabecalho = corpo[..tamanho].to_vec();
        t.base = tamanho as u64;
        corpo = &corpo[tamanho..];
        off = tamanho as u64;
    }
    if t.cabecalho.is_empty() {
        return (StatusCode::CONFLICT, Json(json!({ "next": 0 }))).into_response();
    }
    // os offsets são do arquivo inteiro (o cabeçalho conta): o fim é onde o próximo byte entra
    let fim = t.fim_dos_dados();
    if off > fim {
        return (StatusCode::CONFLICT, Json(json!({ "next": fim }))).into_response();
    }
    // reenvio (a resposta anterior se perdeu): só o que ainda não estava aqui
    let pular = (fim - off) as usize;
    if pular < corpo.len() {
        t.dados.extend_from_slice(&corpo[pular..]);
    }
    if let Some(marcas) = cabecalhos.get("x-cast-marks").and_then(|v| v.to_str().ok()) {
        for item in marcas.split(',') {
            let Some((o, q)) = item.split_once(':') else { continue };
            let (Ok(o), Ok(q)) = (o.trim().parse::<u64>(), q.trim().parse::<u32>()) else { continue };
            if o >= t.base && o < t.fim_dos_dados() && !t.marcas.iter().any(|m| m.off == o) {
                t.marcas.push(Marca { off: o, quadro: q, pronta: false });
            }
        }
        t.marcas.sort_by_key(|m| m.off);
    }
    if let Some(prontas) = cabecalhos.get("x-cast-ready").and_then(|v| v.to_str().ok()) {
        for item in prontas.split(',') {
            if let Ok(q) = item.trim().parse::<u32>() {
                for m in t.marcas.iter_mut().filter(|m| m.quadro == q) {
                    m.pronta = true;
                }
            }
        }
    }
    t.aparar();
    t.ultimo_envio = Instant::now();
    t.aviso.notify_waiters();
    Json(json!({ "next": t.fim_dos_dados() })).into_response()
}

#[derive(Deserialize)]
struct Fim {
    key: String,
    session: u64,
}

async fn encerrar(State(estado): State<Estado>, Path(uid): Path<String>, Query(q): Query<Fim>) -> Response {
    let mut transmissoes = estado.transmissoes.lock().unwrap();
    if let Some(t) = transmissoes.get_mut(&uid) {
        if t.chave == q.key && t.sessao == q.session && t.fim.is_none() {
            t.fim = Some(Instant::now());
            t.aviso.notify_waiters();
        }
    }
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct Assistir {
    session: Option<u64>,
    from: Option<u64>,
}

enum Leitura {
    Pronto(Response),
    Esperar(Arc<Notify>),
}

fn resposta_de_dados(t: &Transmissao, corpo: Vec<u8>) -> Response {
    let mut resposta = corpo.into_response();
    let h = resposta.headers_mut();
    h.insert("content-type", HeaderValue::from_static("application/octet-stream"));
    h.insert("cache-control", HeaderValue::from_static("no-store"));
    h.insert("x-cast-session", HeaderValue::from(t.sessao));
    h.insert("x-cast-next", HeaderValue::from(t.fim_dos_dados()));
    h.insert("x-cast-ended", HeaderValue::from_static(if t.fim.is_some() { "1" } else { "0" }));
    resposta
}

fn ler(estado: &Estado, uid: &str, q: &Assistir, ultima: bool) -> Leitura {
    let transmissoes = estado.transmissoes.lock().unwrap();
    let Some(t) = transmissoes.get(uid) else { return Leitura::Pronto(erro(StatusCode::NOT_FOUND, "não está transmitindo")) };
    match (q.session, q.from) {
        (Some(sessao), Some(from)) => {
            if sessao != t.sessao || from < t.base {
                return Leitura::Pronto(erro(StatusCode::GONE, "entre de novo"));
            }
            let fim = t.fim_dos_dados();
            if from > fim {
                return Leitura::Pronto(erro(StatusCode::GONE, "entre de novo"));
            }
            if from < fim || t.fim.is_some() || ultima {
                let inicio = (from - t.base) as usize;
                return Leitura::Pronto(resposta_de_dados(t, t.dados[inicio..].to_vec()));
            }
            Leitura::Esperar(t.aviso.clone())
        }
        _ => {
            // entrar: cabeçalho + desde o último quadro-chave completo
            match t.ultima_pronta() {
                Some(off) => {
                    let mut corpo = t.cabecalho.clone();
                    corpo.extend_from_slice(&t.dados[(off - t.base) as usize..]);
                    let mut resposta = resposta_de_dados(t, corpo);
                    resposta.headers_mut().insert("x-cast-start", HeaderValue::from(off));
                    Leitura::Pronto(resposta)
                }
                None if t.fim.is_some() || ultima => Leitura::Pronto(StatusCode::NO_CONTENT.into_response()),
                None => Leitura::Esperar(t.aviso.clone()),
            }
        }
    }
}

async fn assistir(State(estado): State<Estado>, Path(uid): Path<String>, Query(q): Query<Assistir>) -> Response {
    let limite = tokio::time::Instant::now() + ESPERA;
    loop {
        let aviso = match ler(&estado, &uid, &q, false) {
            Leitura::Pronto(resposta) => return resposta,
            Leitura::Esperar(aviso) => aviso,
        };
        let espera = aviso.notified();
        tokio::pin!(espera);
        espera.as_mut().enable();
        // chegou algo entre a leitura e o registro da espera
        if let Leitura::Pronto(resposta) = ler(&estado, &uid, &q, false) {
            return resposta;
        }
        if tokio::time::timeout_at(limite, espera).await.is_err() {
            return match ler(&estado, &uid, &q, true) {
                Leitura::Pronto(resposta) => resposta,
                Leitura::Esperar(_) => StatusCode::NO_CONTENT.into_response(),
            };
        }
    }
}

#[derive(Deserialize)]
struct Lista {
    game: String,
}

async fn ativas(State(estado): State<Estado>, Query(q): Query<Lista>) -> Response {
    let transmissoes = estado.transmissoes.lock().unwrap();
    let lista: Vec<_> = transmissoes
        .iter()
        .filter(|(_, t)| t.jogo == q.game && t.fim.is_none() && t.ultimo_envio.elapsed() < ATIVA && t.ultima_pronta().is_some())
        .map(|(uid, t)| json!({ "uid": uid, "startedAt": t.inicio_ms }))
        .collect();
    let mut resposta = Json(json!({ "casts": lista })).into_response();
    resposta.headers_mut().insert("cache-control", HeaderValue::from_static("no-store"));
    resposta
}

async fn saude() -> &'static str {
    "ok"
}

/// tira as transmissões paradas e as encerradas há um tempo
async fn limpar(estado: Estado) {
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let mut transmissoes = estado.transmissoes.lock().unwrap();
        transmissoes.retain(|_, t| {
            let fica = match t.fim {
                Some(fim) => fim.elapsed() < DEPOIS_DO_FIM,
                None => t.ultimo_envio.elapsed() < SEM_ENVIO,
            };
            if !fica {
                t.aviso.notify_waiters();
            }
            fica
        });
    }
}

#[tokio::main]
async fn main() {
    let projeto = std::env::var("FIREBASE_PROJECT_ID").unwrap_or_else(|_| "shmupx-project-id".to_string());
    let estado = Estado {
        transmissoes: Arc::new(Mutex::new(HashMap::new())),
        verificador: Arc::new(auth::Verificador::new(projeto)),
        proxima_sessao: Arc::new(Mutex::new(agora_ms())),
        sem_login: std::env::var("SHMUPX_CAST_SEM_LOGIN").as_deref() == Ok("1") && std::env::var_os("K_SERVICE").is_none(),
    };
    if estado.sem_login {
        println!("TESTE: login dispensado (Bearer teste:<uid>)");
    }
    tokio::spawn(limpar(estado.clone()));
    let app = Router::new()
        .route("/health", get(saude))
        .route("/v1/casts", post(comecar).get(ativas))
        .route("/v1/casts/{uid}/bytes", put(enviar))
        .route("/v1/casts/{uid}/end", post(encerrar))
        .route("/v1/casts/{uid}/watch", get(assistir))
        .layer(DefaultBodyLimit::max(MAX_ENVIO))
        .layer(CorsLayer::permissive())
        .with_state(estado);
    let porta = std::env::var("PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or(8090);
    let ouvinte = tokio::net::TcpListener::bind(("0.0.0.0", porta)).await.expect("porta do servidor");
    println!("shmupx-cast na porta {porta}");
    axum::serve(ouvinte, app).await.expect("servidor");
}
