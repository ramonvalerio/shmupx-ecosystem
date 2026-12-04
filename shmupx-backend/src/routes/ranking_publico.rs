//! Ranking público (somente leitura, sem login): o site e o Client leem daqui. Os dados vêm das
//! gameplays no Firestore (`services::placar`); não depende do PostgreSQL legado.
//!
//! - `GET /api/ranking/jogos`: jogos publicados (id e título), para os filtros do site.
//! - `GET /api/ranking/global?limite=`: Ranking Global (Spec 002).
//! - `GET /api/ranking/jogos/{jogo_id}?modo=&versao=&limite=`: ranking de um jogo, que é também
//!   o ranking da sala (ADR 006: um jogo, uma sala).
//!
//! Entram gameplays `approved` e `needs_review` (estas marcadas `verificada: false`), só de jogos
//! publicados. Cada resposta fica 60 s em memória por instância: a rota é pública e cada consulta
//! lê as gameplays do Firestore.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::AppError;
use crate::firestore::valor::{filtro, ler_booleano, ler_data, ler_inteiro, ler_mapa, ler_texto, texto, texto_igual};
use crate::firestore::{Campos, Firestore};
use crate::services::gameplays::id_valido;
use crate::services::placar::{self, Partida};
use crate::services::replays;

/// Estados de gameplay que contam para o ranking. `approved` ainda não é gravado por nenhum
/// fluxo; quando a revisão existir, basta tirar `needs_review` daqui.
const STATUS_NO_RANKING: [&str; 2] = ["approved", "needs_review"];
/// Teto de gameplays lidas por consulta. Passou disso, a resposta sai com `truncado: true` e é
/// hora de materializar o ranking (ex.: `seasons/{id}/gameRankings`).
const MAX_GAMEPLAYS: usize = 5000;
const VALIDADE_CACHE: Duration = Duration::from_secs(60);
const LIMITE_PADRAO: usize = 100;
const LIMITE_MAXIMO: usize = 500;
const MODOS: [&str; 5] = ["highscore", "1cc", "caravan", "caravan-sprint", "caravan-classic"];

type Publicados = Arc<HashMap<String, String>>;

struct Leitura {
    partidas: Vec<Partida>,
    truncado: bool,
    lido_em: DateTime<Utc>,
}

static RESPOSTAS: LazyLock<Cache> = LazyLock::new(Cache::default);
static LEITURAS: LazyLock<Cache<Arc<Leitura>>> = LazyLock::new(Cache::default);
static PUBLICADOS: LazyLock<Cache<Publicados>> = LazyLock::new(Cache::default);

struct Cache<T = Value>(Mutex<HashMap<String, (Instant, T)>>);

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl<T: Clone> Cache<T> {
    fn ler(&self, chave: &str) -> Option<T> {
        let mapa = self.0.lock().ok()?;
        mapa.get(chave).filter(|(quando, _)| quando.elapsed() < VALIDADE_CACHE).map(|(_, v)| v.clone())
    }

    fn guardar(&self, chave: String, valor: T) {
        if let Ok(mut mapa) = self.0.lock() {
            mapa.retain(|_, (quando, _)| quando.elapsed() < VALIDADE_CACHE);
            mapa.insert(chave, (Instant::now(), valor));
        }
    }

    fn esquecer(&self, apagar: impl Fn(&str) -> bool) {
        if let Ok(mut mapa) = self.0.lock() {
            mapa.retain(|chave, _| !apagar(chave));
        }
    }
}

pub(crate) fn resultado_novo(jogo_id: &str) {
    LEITURAS.esquecer(|chave| chave.is_empty() || chave == jogo_id);
    let prefixo = format!("jogo:{jogo_id}:");
    RESPOSTAS.esquecer(|chave| chave.starts_with("global:") || chave.starts_with(&prefixo));
}

pub fn router<S>(firestore: Arc<Firestore>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/ranking/jogos", get(jogos))
        .route("/api/ranking/global", get(global))
        .route("/api/ranking/jogos/{jogo_id}", get(do_jogo))
        .route("/api/replays/{run_id}", get(replay))
        .layer(Extension(firestore))
}

async fn publicados_em_cache(fs: &Firestore) -> Result<Publicados, AppError> {
    if let Some(publicados) = PUBLICADOS.ler("") {
        return Ok(publicados);
    }
    let publicados = Arc::new(jogos_publicados(fs).await?);
    PUBLICADOS.guardar(String::new(), publicados.clone());
    Ok(publicados)
}

async fn partidas_em_cache(fs: &Firestore, jogo: Option<&str>, publicados: &HashMap<String, String>) -> Result<Arc<Leitura>, AppError> {
    let chave = jogo.unwrap_or_default().to_string();
    if let Some(leitura) = LEITURAS.ler(&chave) {
        return Ok(leitura);
    }
    let lido_em = Utc::now();
    let (mut partidas, truncado) = consultar_partidas(fs, jogo).await?;
    partidas.retain(|p| publicados.contains_key(&p.jogo));
    let leitura = Arc::new(Leitura { partidas, truncado, lido_em });
    LEITURAS.guardar(chave, leitura.clone());
    Ok(leitura)
}

#[derive(Debug, Deserialize)]
struct Filtros {
    limite: Option<usize>,
    modo: Option<String>,
    versao: Option<String>,
}

/// The controls recording of a run, public like the ranking that lists it.
async fn replay(Extension(firestore): Extension<Arc<Firestore>>, Path(run_id): Path<String>) -> Result<Response, AppError> {
    let bytes = replays::load(&firestore, &run_id).await?.ok_or_else(|| AppError::not_found("recording not found"))?;
    // A run's recording never changes.
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "public, max-age=86400")], bytes).into_response())
}

fn responder(valor: Value) -> Response {
    ([(header::CACHE_CONTROL, "public, max-age=60")], Json(valor)).into_response()
}

/// Jogos publicados, em ordem de título: o site não lê o Firestore direto (as Rules exigem login).
async fn jogos(Extension(firestore): Extension<Arc<Firestore>>) -> Result<Response, AppError> {
    if let Some(valor) = RESPOSTAS.ler("jogos") {
        return Ok(responder(valor));
    }
    let mut lista: Vec<(String, String)> = publicados_em_cache(&firestore).await?.iter().map(|(id, titulo)| (id.clone(), titulo.clone())).collect();
    lista.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    let valor = json!({
        "jogos": lista.into_iter().map(|(id, titulo)| json!({ "jogo_id": id, "titulo": titulo })).collect::<Vec<_>>(),
    });
    RESPOSTAS.guardar("jogos".into(), valor.clone());
    Ok(responder(valor))
}

async fn global(Extension(firestore): Extension<Arc<Firestore>>, Query(filtros): Query<Filtros>) -> Result<Response, AppError> {
    let limite = filtros.limite.unwrap_or(LIMITE_PADRAO).clamp(1, LIMITE_MAXIMO);
    let chave = format!("global:{limite}");
    if let Some(valor) = RESPOSTAS.ler(&chave) {
        return Ok(responder(valor));
    }
    let jogos = publicados_em_cache(&firestore).await?;
    let leitura = partidas_em_cache(&firestore, None, &jogos).await?;
    let mut entradas = placar::ranking_global(&leitura.partidas);
    let total = entradas.len();
    entradas.truncate(limite);
    let nomes = nomes_dos_jogadores(&firestore, entradas.iter().map(|e| e.jogador_id.as_str())).await?;
    for entrada in &mut entradas {
        entrada.nome = nome_ou_padrao(&nomes, &entrada.jogador_id);
        for jogo in &mut entrada.jogos {
            jogo.titulo = jogos.get(&jogo.jogo_id).cloned().unwrap_or_else(|| jogo.jogo_id.clone());
        }
    }
    let valor = json!({
        "total": total,
        "truncado": leitura.truncado,
        "atualizado_em": leitura.lido_em,
        "entradas": entradas,
    });
    RESPOSTAS.guardar(chave, valor.clone());
    Ok(responder(valor))
}

async fn do_jogo(
    Extension(firestore): Extension<Arc<Firestore>>,
    Path(jogo_id): Path<String>,
    Query(filtros): Query<Filtros>,
) -> Result<Response, AppError> {
    if !id_valido(&jogo_id) {
        return Err(AppError::bad_request("jogo_id inválido"));
    }
    let modo = filtros.modo.filter(|m| !m.is_empty());
    if modo.as_deref().is_some_and(|m| !MODOS.contains(&m)) {
        return Err(AppError::bad_request("modo inválido: use highscore, 1cc ou caravan"));
    }
    let versao = filtros.versao.filter(|v| !v.is_empty());
    if versao.as_deref().is_some_and(|v| !id_valido(v.replace('.', "_").as_str())) {
        return Err(AppError::bad_request("versão inválida"));
    }
    let limite = filtros.limite.unwrap_or(LIMITE_PADRAO).clamp(1, LIMITE_MAXIMO);
    let chave = format!("jogo:{jogo_id}:{}:{}:{limite}", modo.as_deref().unwrap_or(""), versao.as_deref().unwrap_or(""));
    if let Some(valor) = RESPOSTAS.ler(&chave) {
        return Ok(responder(valor));
    }

    let jogos = publicados_em_cache(&firestore).await?;
    let titulo = jogos.get(&jogo_id).cloned().ok_or_else(|| AppError::not_found("jogo não encontrado"))?;
    let leitura = partidas_em_cache(&firestore, Some(&jogo_id), &jogos).await?;
    let mut entradas = placar::ranking_do_jogo(&leitura.partidas, &jogo_id, modo.as_deref(), versao.as_deref());
    let total = entradas.len();
    entradas.truncate(limite);
    let caminhos: Vec<String> = entradas.iter().map(|e| format!("highlights/{}", e.run_id)).collect();
    let (nomes, destaques) = tokio::try_join!(
        nomes_dos_jogadores(&firestore, entradas.iter().map(|e| e.jogador_id.as_str())),
        firestore.ler_varios(&caminhos),
    )?;
    for entrada in &mut entradas {
        entrada.nome = nome_ou_padrao(&nomes, &entrada.jogador_id);
    }
    // Vídeo do registro: o destaque da run no canal oficial, quando já publicado; senão a live que o
    // jogador transmitiu (no canal dele).
    for entrada in &mut entradas {
        entrada.youtube_url = destaques
            .get(&format!("highlights/{}", entrada.run_id))
            .filter(|d| ler_texto(d, "status").as_deref() == Some("posted"))
            .and_then(|d| ler_texto(d, "videoUrl"))
            .or(entrada.youtube_url.take());
    }
    let valor = json!({
        "jogo_id": jogo_id,
        "titulo": titulo,
        "modo": modo,
        "versao": versao,
        "total": total,
        "truncado": leitura.truncado,
        "atualizado_em": leitura.lido_em,
        "entradas": entradas,
    });
    RESPOSTAS.guardar(chave, valor.clone());
    Ok(responder(valor))
}

/// `games` publicados: id -> título.
pub(crate) async fn jogos_publicados(fs: &Firestore) -> Result<HashMap<String, String>, AppError> {
    Ok(fs
        .listar("games")
        .await?
        .into_iter()
        .filter(|(_, campos)| ler_booleano(campos, "published") == Some(true))
        .map(|(id, campos)| {
            let titulo = ler_texto(&campos, "title").unwrap_or_else(|| id.clone());
            (id, titulo)
        })
        .collect())
}

/// Jogos publicados e as gameplays com resultado nos estados do ranking (de um jogo, ou de todos),
/// só desses jogos.
pub(crate) async fn ler_partidas(
    fs: &Firestore,
    jogo: Option<&str>,
) -> Result<(HashMap<String, String>, Vec<Partida>, bool), AppError> {
    let (publicados, (mut partidas, truncado)) = tokio::try_join!(jogos_publicados(fs), consultar_partidas(fs, jogo))?;
    partidas.retain(|p| publicados.contains_key(&p.jogo));
    Ok((publicados, partidas, truncado))
}

async fn consultar_partidas(fs: &Firestore, jogo: Option<&str>) -> Result<(Vec<Partida>, bool), AppError> {
    let valores: Vec<Value> = STATUS_NO_RANKING.iter().map(|s| texto(s)).collect();
    let status = filtro("status", "IN", json!({ "arrayValue": { "values": valores } }));
    let onde = match jogo {
        Some(jogo) => json!({ "compositeFilter": { "op": "AND", "filters": [
            status,
            texto_igual("gameId", jogo),
        ] } }),
        None => status,
    };
    let campos_lidos: Vec<Value> = ["ownerId", "gameId", "status", "mode", "gameVersion", "source", "platform", "result", "live", "replay"]
        .iter()
        .map(|c| json!({ "fieldPath": c }))
        .collect();
    let consulta = json!({
        "from": [{ "collectionId": "gameplays" }],
        "where": onde,
        "select": { "fields": campos_lidos },
        "limit": MAX_GAMEPLAYS,
    });
    let documentos = fs.consultar(consulta).await?;
    let truncado = documentos.len() >= MAX_GAMEPLAYS;
    let partidas = documentos
        .into_iter()
        .filter_map(|(id, campos)| partida(id, &campos))
        .collect();
    Ok((partidas, truncado))
}

fn partida(run_id: String, campos: &Campos) -> Option<Partida> {
    let resultado = ler_mapa(campos, "result")?;
    let score = ler_inteiro(&resultado, "score").filter(|s| *s >= 0)?;
    Some(Partida {
        run_id,
        jogador: ler_texto(campos, "ownerId")?,
        jogo: ler_texto(campos, "gameId")?,
        score,
        continues: ler_inteiro(&resultado, "continuesUsed").and_then(|c| c.try_into().ok()).unwrap_or(0),
        vidas_perdidas: ler_inteiro(&resultado, "livesLost").and_then(|v| v.try_into().ok()),
        rota: ler_texto(&resultado, "route"),
        bombas_usadas: ler_inteiro(&resultado, "bombsUsed").and_then(|v| v.try_into().ok()),
        nave: ler_texto(&resultado, "ship"),
        sobrevivencia_ms: ler_inteiro(&resultado, "survivalMs").and_then(|v| v.try_into().ok()),
        estagio: ler_inteiro(&resultado, "stageReached").and_then(|v| v.try_into().ok()),
        loop_number: ler_inteiro(&resultado, "loop").and_then(|v| v.try_into().ok()),
        zerou: ler_booleano(&resultado, "cleared") == Some(true),
        modo: ler_texto(campos, "mode"),
        versao: ler_texto(campos, "gameVersion"),
        origem: ler_texto(campos, "source"),
        platform: ler_texto(campos, "platform")
            .or_else(|| (ler_texto(campos, "source").as_deref() == Some("mister")).then(|| "mister".into())),
        verificada: ler_texto(campos, "status").as_deref() == Some("approved"),
        enviada_em: ler_data(&resultado, "submittedAt"),
        live_url: ler_mapa(campos, "live").and_then(|live| ler_texto(&live, "watchUrl")),
        has_replay: ler_mapa(campos, "replay").is_some(),
    })
}

/// Nome público dos jogadores: só o nick (`publicProfiles/{uid}.handle`), no ranking, no pódio da
/// sala, nos títulos das lives e nos vídeos de destaque. O nome completo da conta
/// (`users/{uid}.displayName`) é para avisos e e-mail e nunca sai aqui: quem ainda não tem nick (nunca
/// abriu um Client que o cria) ganha um agora, sugerido a partir dele (`perfil::garantir`).
pub(crate) async fn nomes_dos_jogadores<'a>(
    fs: &Firestore,
    uids: impl Iterator<Item = &'a str>,
) -> Result<HashMap<String, String>, AppError> {
    let uids: HashSet<&str> = uids.collect();
    if uids.is_empty() {
        return Ok(HashMap::new());
    }
    let caminhos: Vec<String> = uids.iter().map(|uid| format!("publicProfiles/{uid}")).collect();
    let lidos = fs.ler_varios(&caminhos).await?;
    let mut nomes = HashMap::new();
    for uid in uids {
        let nick = lidos.get(&format!("publicProfiles/{uid}")).and_then(|campos| ler_texto(campos, "handle"));
        let nick = match nick {
            Some(nick) => Some(nick),
            None => {
                let nome = fs.ler_documento(&format!("users/{uid}")).await.ok().flatten().and_then(|c| ler_texto(&c, "displayName"));
                crate::services::perfil::garantir(fs, uid, nome.as_deref(), None).await.ok().map(|p| p.handle)
            }
        };
        if let Some(nick) = nick.filter(|n| !n.is_empty()) {
            nomes.insert(uid.to_string(), nick);
        }
    }
    Ok(nomes)
}

pub(crate) fn nome_ou_padrao(nomes: &HashMap<String, String>, uid: &str) -> String {
    nomes.get(uid).cloned().unwrap_or_else(|| "Jogador".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firestore::valor::{data, inteiro, mapa, texto};

    fn campos(pares: &[(&str, Value)]) -> Campos {
        pares.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn gameplay_com_resultado_vira_partida() {
        let agora = Utc::now();
        let doc = campos(&[
            ("ownerId", texto("ana")),
            ("gameId", texto("earthion")),
            ("status", texto("needs_review")),
            ("mode", texto("1cc")),
            ("result", mapa(campos(&[("score", inteiro(1234)), ("continuesUsed", inteiro(0)), ("submittedAt", data(agora))]))),
        ]);
        let p = partida("run".into(), &doc).expect("partida");
        assert_eq!((p.jogador.as_str(), p.jogo.as_str(), p.score, p.verificada), ("ana", "earthion", 1234, false));
        assert_eq!(p.modo.as_deref(), Some("1cc"));
    }

    #[test]
    fn loop_and_stage_reach_the_public_ranking() {
        let result = campos(&[("score", inteiro(1_158_200)), ("stageReached", inteiro(2)), ("loop", inteiro(1))]);
        let doc = campos(&[("ownerId", texto("ana")), ("gameId", texto("aero-fighters-2")), ("result", mapa(result))]);
        let entry = crate::services::placar::ranking_do_jogo(&[partida("run".into(), &doc).expect("run")], "aero-fighters-2", None, None).remove(0);
        let json = serde_json::to_value(entry).expect("json");
        assert_eq!((json["loop"].as_i64(), json["estagio"].as_i64()), (Some(1), Some(2)));
    }

    #[test]
    fn platform_and_replay_reach_the_public_ranking() {
        let result = campos(&[("score", inteiro(10))]);
        let doc = campos(&[
            ("ownerId", texto("ana")),
            ("gameId", texto("aero-fighters-2")),
            ("platform", texto("emulator")),
            ("replay", mapa(campos(&[("size", inteiro(1))]))),
            ("result", mapa(result.clone())),
        ]);
        let entry = crate::services::placar::ranking_do_jogo(&[partida("run".into(), &doc).expect("run")], "aero-fighters-2", None, None).remove(0);
        let json = serde_json::to_value(entry).expect("json");
        assert_eq!((json["plataforma"].as_str(), json["replay_run_id"].as_str()), (Some("emulator"), Some("run")));
        let mister = campos(&[("ownerId", texto("ana")), ("gameId", texto("x")), ("source", texto("mister")), ("result", mapa(result))]);
        assert_eq!(partida("m".into(), &mister).and_then(|p| p.platform).as_deref(), Some("mister"));
    }

    #[test]
    fn gameplay_sem_resultado_fica_de_fora() {
        let doc = campos(&[("ownerId", texto("ana")), ("gameId", texto("earthion")), ("status", texto("approved"))]);
        assert!(partida("run".into(), &doc).is_none());
    }

    #[test]
    fn cache_devolve_o_valor_guardado() {
        let cache = Cache::default();
        assert!(cache.ler("x").is_none());
        cache.guardar("x".into(), json!({ "ok": true }));
        assert_eq!(cache.ler("x"), Some(json!({ "ok": true })));
    }

    #[test]
    fn resultado_novo_limpa_o_jogo_e_o_global() {
        let leitura = || Arc::new(Leitura { partidas: Vec::new(), truncado: false, lido_em: Utc::now() });
        LEITURAS.guardar("teste-a".into(), leitura());
        LEITURAS.guardar("teste-b".into(), leitura());
        RESPOSTAS.guardar("jogo:teste-a::highscore:100".into(), json!({}));
        RESPOSTAS.guardar("jogo:teste-b::highscore:100".into(), json!({}));
        resultado_novo("teste-a");
        assert!(LEITURAS.ler("teste-a").is_none());
        assert!(LEITURAS.ler("teste-b").is_some());
        assert!(RESPOSTAS.ler("jogo:teste-a::highscore:100").is_none());
        assert!(RESPOSTAS.ler("jogo:teste-b::highscore:100").is_some());
    }
}
