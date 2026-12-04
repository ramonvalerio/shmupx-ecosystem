use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// `shmupx-backend` (Axum). O build de distribuição define `SHMUPX_BACKEND_URL` com o endereço
/// publicado; sem ela, aponta para o backend local de desenvolvimento.
pub const BACKEND_BASE_URL: &str = match option_env!("SHMUPX_BACKEND_URL") {
    Some(url) => url,
    None => "http://localhost:3000",
};

/// Generoso o bastante para uma query de banco lenta, mas finito: uma chamada de rede travada
/// não deve travar o app do jogador indefinidamente (ex.: backend fora do ar).
const TIMEOUT: Duration = Duration::from_secs(10);

/// Versão deste Client, enviada em toda chamada: o backend recusa runs de versões abaixo de uma
/// atualização obrigatória já liberada e mostra a situação da versão no sininho.
pub const VERSAO_CLIENT: &str = env!("CARGO_PKG_VERSION");

fn sistema() -> &'static str {
    match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "macos",
        _ => "windows",
    }
}

fn client() -> Result<reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let mut cabecalhos = reqwest::header::HeaderMap::new();
    cabecalhos.insert(
        "x-shmupx-client-version",
        reqwest::header::HeaderValue::from_static(VERSAO_CLIENT),
    );
    cabecalhos.insert(
        "x-shmupx-platform",
        reqwest::header::HeaderValue::from_static(sistema()),
    );
    let novo = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .default_headers(cabecalhos)
        .build()
        .map_err(|e| format!("falha ao construir cliente HTTP: {e}"))?;
    Ok(CLIENT.get_or_init(|| novo).clone())
}

/// `GET`/`POST`/`PUT` genérico em nome do jogador, devolvendo o JSON do backend como veio (as
/// notificações só passam pelo Rust porque é ele que guarda o token).
pub async fn chamar_json(
    token: &str,
    metodo: reqwest::Method,
    caminho: &str,
    corpo: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let sem_corpo_permitido = metodo == reqwest::Method::GET || metodo == reqwest::Method::DELETE;
    let mut pedido = client()?
        .request(metodo, format!("{BACKEND_BASE_URL}{caminho}"))
        .bearer_auth(token);
    if let Some(corpo) = corpo {
        pedido = pedido.json(&corpo);
    } else if !sem_corpo_permitido {
        // POST/PUT sem corpo: o front do Cloud Run (Google) exige Content-Length (senão, HTTP 411).
        pedido = pedido.header(reqwest::header::CONTENT_LENGTH, 0).body(Vec::<u8>::new());
    }
    let response = pedido
        .send()
        .await
        .map_err(|e| format!("falha de rede com o backend: {e}"))?;
    responder_ou_erro(response).await
}

#[derive(Deserialize)]
struct Transcription {
    #[serde(default)]
    text: String,
}

/// Turns a voice message (16 kHz mono WAV) into text. `Err` carries the HTTP status when the backend
/// answered.
pub async fn transcribe(token: &str, language: &str, wav: Vec<u8>) -> Result<String, (Option<u16>, String)> {
    let response = client()
        .map_err(|e| (None, e))?
        .post(format!("{BACKEND_BASE_URL}/api/voice/transcriptions"))
        .query(&[("language", language)])
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "audio/wav")
        .timeout(Duration::from_secs(30))
        .body(wav)
        .send()
        .await
        .map_err(|e| (None, format!("network failure: {e}")))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err((Some(status.as_u16()), format!("HTTP {status}: {body}")));
    }
    response.json::<Transcription>().await.map(|t| t.text).map_err(|e| (Some(status.as_u16()), e.to_string()))
}

#[derive(Debug, Serialize)]
struct IniciarRunPayload<'a> {
    jogo_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    modo: Option<&'a str>,
    /// Ranked com live: a live que transmite a partida (o destaque do top 3 sai dela).
    #[serde(skip_serializing_if = "Option::is_none")]
    live_broadcast_id: Option<&'a str>,
    /// Partida valendo num evento em que o jogador se inscreveu.
    #[serde(skip_serializing_if = "Option::is_none")]
    evento_id: Option<&'a str>,
    /// `steam` or `emulator`.
    platform: &'a str,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IniciarRunResponse {
    pub run_id: String,
    pub server_started_at: String,
    pub max_duration_segundos: i32,
    /// Partida Caravan: em quantos segundos o jogo fecha (o tempo do Caravan do jogo no Lab).
    #[serde(default)]
    pub caravan_segundos: Option<i32>,
}

/// `POST /api/runs/start`: débito atômico de ficha no backend, abre a "ficha ativa" da run.
/// Chamada por `capture::commands::iniciar_corrida_safe` antes de sequer abrir o FFmpeg — se o
/// backend recusar (sem fichas, jogador/jogo inexistente, token inválido), a run nem começa a
/// gravar localmente.
pub async fn iniciar_run(
    token: &str,
    jogo_id: &str,
    modo: Option<&str>,
    live_broadcast_id: Option<&str>,
    evento_id: Option<&str>,
    platform: &str,
) -> Result<IniciarRunResponse, FalhaServidor> {
    let response = client()
        .map_err(FalhaServidor::Indisponivel)?
        .post(format!("{BACKEND_BASE_URL}/api/runs/start"))
        .bearer_auth(token)
        .json(&IniciarRunPayload { jogo_id, modo, live_broadcast_id, evento_id, platform })
        .send()
        .await
        .map_err(|e| FalhaServidor::Indisponivel(format!("falha de rede ao iniciar a run no backend: {e}")))?;
    responder_ou_falha(response).await
}

/// Why sending the replay of a run failed.
#[derive(Debug)]
pub enum ReplayUploadError {
    /// The server will never take it (not the run's owner or record, too late, invalid).
    Rejected(String),
    /// No network, server down or session expired: worth trying again.
    Later(String),
}

/// A replay is up to 900 kB: slow connections need more than [`TIMEOUT`].
const REPLAY_TIMEOUT: Duration = Duration::from_secs(60);

/// `PUT /api/runs/{run_id}/replay`: the controls recording of an online record.
pub async fn upload_replay(token: &str, run_id: &str, replay: Vec<u8>) -> Result<(), ReplayUploadError> {
    let response = client()
        .map_err(ReplayUploadError::Later)?
        .put(format!("{BACKEND_BASE_URL}/api/runs/{run_id}/replay"))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .timeout(REPLAY_TIMEOUT)
        .body(replay)
        .send()
        .await
        .map_err(|e| ReplayUploadError::Later(e.to_string()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let detail = format!("HTTP {status}: {}", response.text().await.unwrap_or_default());
    Err(match status.as_u16() {
        400 | 404 | 409 | 413 => ReplayUploadError::Rejected(detail),
        _ => ReplayUploadError::Later(detail),
    })
}

/// `GET /api/replays/{run_id}` (public). `None`: the run has no recording.
pub async fn download_replay(run_id: &str) -> Result<Option<Vec<u8>>, String> {
    let response = client()?
        .get(format!("{BACKEND_BASE_URL}/api/replays/{run_id}"))
        .timeout(REPLAY_TIMEOUT)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match response.status() {
        status if status.is_success() => response.bytes().await.map(|b| Some(b.to_vec())).map_err(|e| e.to_string()),
        reqwest::StatusCode::NOT_FOUND => Ok(None),
        status => Err(format!("HTTP {status}")),
    }
}

/// Por que uma chamada ao servidor falhou.
#[derive(Debug, Clone)]
pub enum FalhaServidor {
    /// Sem rede ou servidor fora do ar (falha de conexão, tempo esgotado, HTTP 5xx, 408 ou 429): vale
    /// tentar de novo mais tarde. No início da run, a partida pela memória vale offline.
    Indisponivel(String),
    /// O servidor respondeu e recusou (sem fichas, conta bloqueada, versão antiga, dados inválidos).
    Recusado(String),
}

impl std::fmt::Display for FalhaServidor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FalhaServidor::Indisponivel(m) | FalhaServidor::Recusado(m) => f.write_str(m),
        }
    }
}

/// O status HTTP indica servidor indisponível (e não uma recusa do pedido).
pub fn servidor_indisponivel(status: reqwest::StatusCode) -> bool {
    status.is_server_error() || status == reqwest::StatusCode::REQUEST_TIMEOUT || status == reqwest::StatusCode::TOO_MANY_REQUESTS
}

async fn responder_ou_falha<T: for<'de> Deserialize<'de>>(response: reqwest::Response) -> Result<T, FalhaServidor> {
    let status = response.status();
    if !status.is_success() {
        let corpo = response.text().await.unwrap_or_default();
        let detalhe = format!("backend respondeu HTTP {status}: {corpo}");
        return Err(if servidor_indisponivel(status) { FalhaServidor::Indisponivel(detalhe) } else { FalhaServidor::Recusado(detalhe) });
    }
    response.json::<T>().await.map_err(|e| {
        if e.is_decode() {
            FalhaServidor::Recusado(format!("resposta do backend em formato inesperado: {e}"))
        } else {
            FalhaServidor::Indisponivel(format!("falha de rede ao ler a resposta do backend: {e}"))
        }
    })
}

/// O resultado de uma run, igual no envio normal (`POST /api/runs`) e na sincronização.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ResultadoRun<'a> {
    pub score_bruto: i64,
    pub vidas_perdidas: i32,
    pub continues_usados: i32,
    /// O jogo foi zerado (só pela memória); sem ele, a run não entra na tabela 1CC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zerou: Option<bool>,
    /// Rota (letras maiúsculas seguidas) e bombas usadas, quando o motor lê do jogo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rota: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bombas_usadas: Option<i32>,
    /// Nave/personagem escolhido e, no Caravan, o tempo vivido (ms): os campos NAVE / TIPO e SOBREVIVÊNCIA.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nave: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sobrevivencia_ms: Option<i32>,
    /// Fase mais longe alcançada (coluna PROGRESSO do Hi-Score).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estagio: Option<i32>,
}

/// Uma run do ranking local que ainda não chegou ao servidor (`POST /api/runs/sync`).
#[derive(Debug, Serialize)]
pub struct SincronizarRunPayload<'a> {
    pub id_local: &'a str,
    pub offline: bool,
    pub jogo_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modo: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<&'a str>,
    pub jogada_em_ms: i64,
    #[serde(flatten)]
    pub resultado: ResultadoRun<'a>,
}

/// `POST /api/runs/sync`: registra a run local no servidor (offline: debita a ficha agora). Reenviar
/// a mesma run é idempotente no backend (não cobra de novo).
pub async fn sincronizar_run(token: &str, payload: &SincronizarRunPayload<'_>) -> Result<SubmeterRunResponse, FalhaServidor> {
    let response = client()
        .map_err(FalhaServidor::Indisponivel)?
        .post(format!("{BACKEND_BASE_URL}/api/runs/sync"))
        .bearer_auth(token)
        .json(payload)
        .send()
        .await
        .map_err(|e| FalhaServidor::Indisponivel(format!("falha de rede ao sincronizar a run: {e}")))?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(FalhaServidor::Indisponivel("sessão expirada ao sincronizar a run".into()));
    }
    responder_ou_falha(response).await
}

#[derive(Debug, Serialize)]
struct SubmeterRunPayload<'a> {
    run_id: &'a str,
    jogo_id: &'a str,
    #[serde(flatten)]
    resultado: ResultadoRun<'a>,
}

/// `GET /api/client/roms` (público): o catálogo de ROMs do Lab, no formato do `roms.json`.
pub async fn catalogo_de_roms() -> Result<serde_json::Value, FalhaServidor> {
    let response = client()
        .map_err(FalhaServidor::Indisponivel)?
        .get(format!("{BACKEND_BASE_URL}/api/client/roms"))
        .send()
        .await
        .map_err(|e| FalhaServidor::Indisponivel(format!("falha de rede ao buscar o catálogo de ROMs: {e}")))?;
    responder_ou_falha(response).await
}

/// Um dos 3 primeiros do Hi-Score do jogo (o pódio da sala), já com a run enviada.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct LugarNoPodio {
    pub posicao: usize,
    pub jogador_id: String,
    pub nome: String,
    pub score: i64,
}

/// `status` é `needs_review`: o backend registra o resultado, mas a aprovação é posterior. Junto,
/// a posição da run no ranking, o pódio da sala e, no top 3 com live, o destaque no canal oficial.
#[derive(Debug, Clone, Deserialize)]
pub struct SubmeterRunResponse {
    pub run_id: String,
    pub status: String,
    #[serde(default)]
    pub posicao: Option<usize>,
    #[serde(default)]
    pub podio: Vec<LugarNoPodio>,
    #[serde(default)]
    pub podio_atualizado_em: Option<String>,
    #[serde(default)]
    pub destaque: Option<crate::live::destaque::Destaque>,
    /// A run ficou no ranking online (é o recorde do jogador). Backend antigo, sem o campo: sim.
    #[serde(default = "sim")]
    pub online: bool,
}

fn sim() -> bool {
    true
}

/// Por que o encerramento da run falhou.
#[derive(Debug)]
pub enum FalhaEncerramento {
    Expirada(String),
    /// Rede ou outro erro: o resultado ainda pode ser enviado (o backend aplica a janela da gameplay).
    Outro(String),
}

#[derive(Debug, Serialize)]
struct EncerrarRunPayload<'a> {
    run_id: &'a str,
}

/// `POST /api/runs/end`: fim da gameplay (STOP ou corte da ficha). O servidor registra o fim pelo
/// próprio relógio; depois disso a análise local pode levar o tempo que precisar.
pub async fn encerrar_run(token: &str, run_id: &str) -> Result<(), FalhaEncerramento> {
    let response = client()
        .map_err(FalhaEncerramento::Outro)?
        .post(format!("{BACKEND_BASE_URL}/api/runs/end"))
        .bearer_auth(token)
        .json(&EncerrarRunPayload { run_id })
        .send()
        .await
        .map_err(|e| FalhaEncerramento::Outro(format!("falha de rede ao encerrar a run: {e}")))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let corpo = response.text().await.unwrap_or_default();
    let detalhe = format!("backend respondeu HTTP {status}: {corpo}");
    Err(if status == reqwest::StatusCode::CONFLICT && run_expirada(&corpo) {
        FalhaEncerramento::Expirada(detalhe)
    } else {
        FalhaEncerramento::Outro(detalhe)
    })
}

fn run_expirada(corpo: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(corpo).is_ok_and(|v| v.get("code").and_then(|c| c.as_str()) == Some("run_expired"))
}

/// `POST /api/runs`: submete o resultado da run (fim do timer seguro ou parada manual).
///
/// Recebe somente métricas medidas pelo validador offline e aprovadas pelo contrato local.
/// O `run_id` identifica a gameplay aberta em `/api/runs/start`; reenviar o mesmo resultado
/// é idempotente no backend. A falha diz se vale tentar de novo (`Indisponivel`) ou não (`Recusado`).
pub async fn submeter_run(token: &str, run_id: &str, jogo_id: &str, resultado: ResultadoRun<'_>) -> Result<SubmeterRunResponse, FalhaServidor> {
    let response = client()
        .map_err(FalhaServidor::Indisponivel)?
        .post(format!("{BACKEND_BASE_URL}/api/runs"))
        .bearer_auth(token)
        .json(&SubmeterRunPayload { run_id, jogo_id, resultado })
        .send()
        .await
        .map_err(|e| FalhaServidor::Indisponivel(format!("falha de rede ao submeter a run: {e}")))?;
    responder_ou_falha(response).await
}

#[derive(Debug, Serialize)]
struct TrocaCodigoPayload<'a> {
    code: &'a str,
    code_verifier: &'a str,
    redirect_uri: &'a str,
}

#[derive(Debug, Deserialize)]
struct TrocaCodigoResponse {
    id_token: String,
}

/// `POST /api/auth/google/token`: o backend troca o código do login Google pelo `id_token`
/// usando o `client_secret`, que não é distribuído com o app.
pub async fn trocar_codigo_google(
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> Result<String, String> {
    let response = client()?
        .post(format!("{BACKEND_BASE_URL}/api/auth/google/token"))
        .json(&TrocaCodigoPayload {
            code,
            code_verifier,
            redirect_uri,
        })
        .send()
        .await
        .map_err(|e| format!("falha de rede ao concluir o login (backend fora do ar?): {e}"))?;

    responder_ou_erro::<TrocaCodigoResponse>(response)
        .await
        .map(|r| r.id_token)
}

async fn responder_ou_erro<T: for<'de> Deserialize<'de>>(response: reqwest::Response) -> Result<T, String> {
    responder_ou_falha(response).await.map_err(|f| f.to_string())
}

#[cfg(test)]
mod tests {
    use super::run_expirada;

    #[test]
    fn so_o_codigo_de_run_expirada_apaga_o_video() {
        assert!(run_expirada(r#"{"error":"a run expirou","code":"run_expired"}"#));
        assert!(!run_expirada(r#"{"error":"operação concorrente; tente novamente"}"#));
        assert!(!run_expirada("bad gateway"));
    }
}
