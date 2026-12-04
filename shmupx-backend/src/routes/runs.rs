use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware;
use axum::routing::{post, put};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::firestore::valor::{ler_mapa, ler_texto};
use crate::firestore::Firestore;
use crate::middleware::firebase::FirebaseUser;
use crate::middleware::jogador::{exigir_jogador, Origem};
use crate::routes::notificacoes::{sistema_do_client, versao_do_client};
use crate::routes::ranking_publico;
use crate::services::destaques::{self, DepoisDoEnvio};
use crate::services::gameplays::{self, Detalhes, Resultado, RunEncerrada, RunIniciada, RunSubmetida};
use crate::services::youtube::YouTube;
use crate::services::{estatisticas, jogo_aberto, placar, recordes, replays, sincronizacao, titulos, usuarios, versoes};

/// O jogador vem sempre da credencial (`Extension<FirebaseUser>`), nunca do payload: ID token do
/// Firebase (Client de PC) ou token do MiSTer (`middleware::jogador`, ADR 008).
/// `route_layer` escopa a exigência só a estas rotas, sem afetar `/health` após o `.merge()`.
pub fn router<S>(firestore: Arc<Firestore>, youtube: Option<Arc<YouTube>>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/runs/start", post(iniciar_run))
        .route("/api/runs/end", post(encerrar_run))
        .route("/api/runs", post(submeter_run))
        .route("/api/runs/sync", post(sincronizar_run))
        .route("/api/runs/{run_id}/replay", put(upload_replay))
        .route("/api/runs/destaque", post(destaque_enviado))
        .route("/api/mister/playing", post(jogo_aberto_no_mister))
        .route_layer(middleware::from_fn(exigir_jogador))
        .layer(Extension(firestore))
        .layer(Extension(youtube))
}

#[derive(Debug, Deserialize)]
struct IniciarRunPayload {
    jogo_id: String,
    /// `highscore`, `1cc`, `caravan-sprint`, `caravan-classic`. Opcional (Client antigo).
    #[serde(default)]
    modo: Option<String>,
    /// Versão do jogo; o ranking separa versões diferentes do mesmo jogo.
    #[serde(default)]
    versao: Option<String>,
    /// Ranked com live: id da live no YouTube que transmite a partida.
    #[serde(default)]
    live_broadcast_id: Option<String>,
    /// Partida valendo num evento em que o jogador se inscreveu.
    #[serde(default)]
    evento_id: Option<String>,
    /// `steam`, `emulator` or `mister`, chosen before the match.
    #[serde(default)]
    platform: Option<String>,
}

/// `POST /api/runs/start`: debita 1 ficha e abre a gameplay (ver `services::gameplays`). Antes,
/// recusa Clients abaixo de uma versão obrigatória já liberada (sem debitar a ficha).
async fn iniciar_run(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(youtube): Extension<Option<Arc<YouTube>>>,
    Extension(usuario): Extension<FirebaseUser>,
    Extension(Origem(origem)): Extension<Origem>,
    headers: HeaderMap,
    Json(payload): Json<IniciarRunPayload>,
) -> Result<(StatusCode, Json<RunIniciada>), AppError> {
    let versao_do_pc = versao_do_client(&headers);
    let (bloqueio, versao_em_dia) = tokio::join!(usuarios::bloqueio(&firestore, &usuario.uid), async {
        // A versão obrigatória vale para o Client de PC; o MiSTer não manda versão de Client.
        if origem == "pc" { versoes::exigir_versao_em_dia(&firestore, versao_do_pc.as_deref(), sistema_do_client(&headers)).await } else { Ok(()) }
    });
    // Conta banida ou desativada no Users Manager do Lab não gasta ficha nem grava run.
    if let Some(motivo) = bloqueio? {
        return Err(AppError::forbidden(motivo));
    }
    versao_em_dia?;
    let live_broadcast_id = payload.live_broadcast_id.filter(|id| !id.is_empty());
    let evento_id = payload.evento_id.filter(|id| !id.is_empty());
    let detalhes = Detalhes { modo: payload.modo, versao: payload.versao, origem, live_broadcast_id, evento_id, platform: payload.platform };
    // Totais do jogador neste jogo (fichas gastas, tempo de jogo): criados antes da run nova, com o
    // que as gameplays antigas registram, e somados depois que ela começa.
    if gameplays::id_valido(&payload.jogo_id) {
        estatisticas::garantir(&firestore, &usuario.uid, &payload.jogo_id).await;
    }
    let run = gameplays::iniciar(&firestore, &usuario.uid, &payload.jogo_id, &detalhes).await?;
    estatisticas::run_comecou(&firestore, &usuario.uid, &payload.jogo_id, run.server_started_at).await;
    // Live da run: o título com o jogo, o modo e o jogador (vale também para o Client que criou a
    // live com outro título; se já estiver certo, nada muda no YouTube).
    if let (Some(youtube), Some(broadcast)) = (youtube, detalhes.live_broadcast_id.clone()) {
        let live = TituloDaLive { uid: usuario.uid.clone(), jogo_id: payload.jogo_id.clone(), broadcast, modo: detalhes.modo.clone(), resultado: None };
        tokio::spawn(renomear_live(firestore.clone(), youtube, live));
    }
    Ok((StatusCode::CREATED, Json(run)))
}

/// `POST /api/mister/playing` (token do MiSTer): o agente avisa que um jogo abriu (e renova a cada
/// minuto) ou que o MiSTer voltou ao menu. Marca ou libera o jogo aberto da conta.
async fn jogo_aberto_no_mister(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(aviso): Json<jogo_aberto::AvisoMister>,
) -> Result<Json<Option<jogo_aberto::JogoAberto>>, AppError> {
    Ok(Json(jogo_aberto::avisar(&firestore, &usuario.uid, aviso).await?))
}

#[derive(Debug, Deserialize)]
struct EncerrarRunPayload {
    run_id: String,
}

/// `POST /api/runs/end`: fim da gameplay (STOP ou corte da ficha). O servidor registra o fim e a
/// análise local pode levar o tempo que precisar antes do envio do resultado.
async fn encerrar_run(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(payload): Json<EncerrarRunPayload>,
) -> Result<Json<RunEncerrada>, AppError> {
    Ok(Json(gameplays::encerrar(&firestore, &usuario.uid, &payload.run_id).await?))
}

/// O resultado de uma run, igual no envio normal e na sincronização.
#[derive(Debug, Deserialize)]
struct ResultadoPayload {
    score_bruto: i64,
    /// Opcionais: o MiSTer só lê o placar.
    #[serde(default)]
    vidas_perdidas: Option<i32>,
    #[serde(default)]
    continues_usados: Option<i32>,
    /// Opcionais: rota (letras maiúsculas seguidas) e bombas usadas, nos jogos com mapa de memória.
    #[serde(default)]
    rota: Option<String>,
    #[serde(default)]
    bombas_usadas: Option<i32>,
    /// Opcionais: nave/personagem escolhido e, no Caravan, o tempo vivido em ms.
    #[serde(default)]
    nave: Option<String>,
    #[serde(default)]
    sobrevivencia_ms: Option<i32>,
    /// Opcional: fase mais longe alcançada (1 = a primeira), a coluna PROGRESSO do Hi-Score.
    #[serde(default)]
    estagio: Option<i32>,
    /// Opcional: o jogo foi zerado (o fim do jogo). Sem ele, a run não entra na tabela 1CC.
    #[serde(default)]
    zerou: Option<bool>,
}

impl From<ResultadoPayload> for Resultado {
    fn from(p: ResultadoPayload) -> Self {
        Resultado {
            score_bruto: p.score_bruto,
            vidas_perdidas: p.vidas_perdidas,
            continues_usados: p.continues_usados,
            rota: p.rota,
            bombas_usadas: p.bombas_usadas,
            nave: p.nave,
            sobrevivencia_ms: p.sobrevivencia_ms,
            estagio: p.estagio,
            zerou: p.zerou,
        }
    }
}

/// A marca da run para comparar no ranking (a mesma regra de 1CC de `recordes`).
fn marca_da_run(resultado: &Resultado, modo: Option<&str>) -> placar::Marca {
    placar::Marca {
        score: resultado.score_bruto,
        sobrevivencia_ms: resultado.sobrevivencia_ms.map(i64::from),
        mortes: resultado.vidas_perdidas.map(i64::from),
        bombas: resultado.bombas_usadas.map(i64::from),
        um_credito: placar::e_um_credito(modo, resultado.zerou == Some(true), resultado.continues_usados.unwrap_or(0).into()),
        estagio: resultado.estagio.map(i64::from),
    }
}

#[derive(Debug, Deserialize)]
struct SubmeterRunPayload {
    run_id: String,
    jogo_id: String,
    #[serde(flatten)]
    resultado: ResultadoPayload,
}

/// Resultado registrado, com a posição da run, o pódio da sala e o destaque (top 3 com live).
/// `online`: a run é o recorde do jogador (em alguma tabela) e ficou no ranking online; senão ela
/// vale só no ranking local do Client e saiu do banco.
#[derive(Debug, Serialize)]
struct RespostaEnvio {
    #[serde(flatten)]
    run: RunSubmetida,
    online: bool,
    #[serde(flatten)]
    depois: DepoisDoEnvio,
}

/// `PUT /api/runs/{run_id}/replay`: the controls recording of the player's own run, sent right after a
/// result that entered the online ranking (`services::replays`).
async fn upload_replay(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(run_id): Path<String>,
    body: Bytes,
) -> Result<StatusCode, AppError> {
    if let Some(reason) = usuarios::bloqueio(&firestore, &usuario.uid).await? {
        return Err(AppError::forbidden(reason));
    }
    let game = replays::store(&firestore, &usuario.uid, &run_id, &body).await?;
    ranking_publico::resultado_novo(&game);
    Ok(StatusCode::NO_CONTENT)
}

/// Depois de o resultado entrar numa gameplay (envio normal ou sincronização): só o recorde fica no
/// ranking online (a run atual contra o que está no banco), e a resposta leva a posição, o pódio e o
/// destaque. Run abaixo do recorde: sem registro no ranking, mas com o RANK que o placar teria.
async fn depois_do_resultado(
    fs: &Firestore,
    youtube: Option<&YouTube>,
    uid: &str,
    jogo_id: &str,
    run: RunSubmetida,
    modo: Option<&str>,
    marca: placar::Marca,
) -> RespostaEnvio {
    let online = recordes::manter_so_os_recordes(fs, uid, jogo_id, &run.run_id).await.unwrap_or_else(|e| {
        eprintln!("recordes: run {}: {e:?}", run.run_id);
        true
    });
    ranking_publico::resultado_novo(jogo_id);
    let mut depois = destaques::depois_do_envio(fs, youtube, uid, &run.run_id, jogo_id).await;
    if depois.posicao.is_none() && !online {
        depois.posicao = destaques::posicao_fora_do_recorde(fs, uid, jogo_id, modo, marca).await;
    }
    RespostaEnvio { run, online, depois }
}

/// `POST /api/runs`: registra o resultado do validador offline na run indicada. Reenvio do mesmo
/// resultado é idempotente; a gameplay fica em `needs_review` até a aprovação do backend.
async fn submeter_run(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(youtube): Extension<Option<Arc<YouTube>>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(payload): Json<SubmeterRunPayload>,
) -> Result<Json<RespostaEnvio>, AppError> {
    if let Some(motivo) = usuarios::bloqueio(&firestore, &usuario.uid).await? {
        return Err(AppError::forbidden(motivo));
    }
    let resultado = Resultado::from(payload.resultado);
    let run = gameplays::submeter(&firestore, &usuario.uid, &payload.run_id, &payload.jogo_id, resultado.clone()).await?;
    // O modo e a live da run, lidos antes da poda: uma run abaixo do recorde sai do banco.
    let gameplay = firestore.ler_documento(&format!("gameplays/{}", payload.run_id)).await.ok().flatten();
    let modo = gameplay.as_ref().and_then(|gameplay| ler_texto(gameplay, "mode"));
    let marca = marca_da_run(&resultado, modo.as_deref());
    let broadcast = gameplay.as_ref().and_then(|g| ler_mapa(g, "live")).and_then(|live| ler_texto(&live, "broadcastId"));
    if let (Some(youtube), Some(broadcast)) = (youtube.clone(), broadcast) {
        let vod = TituloDaLive {
            uid: usuario.uid.clone(),
            jogo_id: payload.jogo_id.clone(),
            broadcast,
            modo: modo.clone(),
            resultado: Some((marca.score, marca.um_credito)),
        };
        tokio::spawn(renomear_live(firestore.clone(), youtube, vod));
    }
    Ok(Json(depois_do_resultado(&firestore, youtube.as_deref(), &usuario.uid, &payload.jogo_id, run, modo.as_deref(), marca).await))
}

#[derive(Debug, Deserialize)]
struct SincronizarRunPayload {
    /// Id da run no ranking local do Client (offline: gerado pelo Client; paga: o id do servidor).
    id_local: String,
    /// Jogada com o servidor fora do ar (sem ficha debitada no início).
    offline: bool,
    jogo_id: String,
    #[serde(default)]
    modo: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    /// Fim da partida, pelo relógio do PC (ms desde a época Unix).
    jogada_em_ms: i64,
    #[serde(flatten)]
    resultado: ResultadoPayload,
}

/// `POST /api/runs/sync`: uma run do ranking local que ainda não chegou ao servidor (jogada com o
/// servidor fora do ar, ou paga mas sem o resultado). Ver `services::sincronizacao`. Depois, o mesmo
/// que o envio normal.
async fn sincronizar_run(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(youtube): Extension<Option<Arc<YouTube>>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(payload): Json<SincronizarRunPayload>,
) -> Result<Json<RespostaEnvio>, AppError> {
    if let Some(motivo) = usuarios::bloqueio(&firestore, &usuario.uid).await? {
        return Err(AppError::forbidden(motivo));
    }
    let jogada_em = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(payload.jogada_em_ms)
        .ok_or_else(|| AppError::bad_request("jogada_em_ms inválido"))?;
    let run = sincronizacao::RunLocal {
        id_local: payload.id_local,
        offline: payload.offline,
        jogo_id: payload.jogo_id,
        modo: payload.modo.filter(|m| !m.is_empty()),
        platform: payload.platform.filter(|p| !p.is_empty()),
        jogada_em,
        resultado: payload.resultado.into(),
    };
    let marca = marca_da_run(&run.resultado, run.modo.as_deref());
    if run.offline && gameplays::id_valido(&run.jogo_id) {
        estatisticas::garantir(&firestore, &usuario.uid, &run.jogo_id).await;
    }
    let feito = sincronizacao::sincronizar(&firestore, &usuario.uid, &run, chrono::Utc::now()).await?;
    if let sincronizacao::Sincronizada::Registrada { offline_nova: true, .. } = &feito {
        estatisticas::run_comecou(&firestore, &usuario.uid, &run.jogo_id, jogada_em).await;
    }
    let submetida = RunSubmetida { run_id: feito.run_id().to_string(), status: "needs_review" };
    Ok(Json(depois_do_resultado(&firestore, youtube.as_deref(), &usuario.uid, &run.jogo_id, submetida, run.modo.as_deref(), marca).await))
}

/// A live de uma run, no canal do jogador, e o que vai no título dela.
struct TituloDaLive {
    uid: String,
    jogo_id: String,
    broadcast: String,
    modo: Option<String>,
    /// Placar e se zerou com 1 crédito, depois do resultado registrado (o VOD). `None`: a run
    /// começou e a tentativa está em andamento.
    resultado: Option<(i64, bool)>,
}

/// Título da live (`titulos::da_live`) ou do VOD com o resultado (`titulos::do_vod`). Falha vira
/// só log: a run segue valendo.
async fn renomear_live(fs: Arc<Firestore>, youtube: Arc<YouTube>, live: TituloDaLive) {
    let feito = async {
        let jogos = ranking_publico::jogos_publicados(&fs).await?;
        let Some(jogo) = jogos.get(&live.jogo_id) else { return Ok(()) };
        let nomes = ranking_publico::nomes_dos_jogadores(&fs, std::iter::once(live.uid.as_str())).await?;
        let jogador = ranking_publico::nome_ou_padrao(&nomes, &live.uid);
        let titulo = match live.resultado {
            Some((score, um_credito)) => titulos::do_vod(jogo, live.modo.as_deref(), &jogador, score, um_credito),
            None => titulos::da_live(jogo, live.modo.as_deref(), &jogador),
        };
        if youtube.renomear_video(&fs, &live.uid, &live.broadcast, &titulo).await? {
            println!("youtube: live {} de {}: {titulo}", live.broadcast, live.uid);
        }
        Ok::<(), AppError>(())
    };
    if let Err(e) = feito.await {
        eprintln!("youtube: título da live {} de {}: {e:?}", live.broadcast, live.uid);
    }
}

#[derive(Debug, Deserialize)]
struct DestaqueEnviadoPayload {
    run_id: String,
    video_id: String,
}

/// `POST /api/runs/destaque`: o Client terminou de mandar a live do top 3 ao canal oficial.
async fn destaque_enviado(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(payload): Json<DestaqueEnviadoPayload>,
) -> Result<Json<serde_json::Value>, AppError> {
    destaques::registrar_envio(&firestore, &usuario.uid, &payload.run_id, &payload.video_id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
