use std::sync::Arc;

mod email;

use axum::extract::Path;
use axum::middleware;
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;

use crate::error::AppError;
use crate::firestore::Firestore;
use crate::middleware::firebase::{exigir_usuario_firebase, FirebaseUser};
use crate::services::catalogo::{self, Jogo, JogoEntrada};
use crate::services::denuncias::{self, Denuncia, Resolucao};
use crate::services::eventos::{self, Evento, EventoEntrada};
use crate::services::planos::{self, Plano, PlanoEntrada};
use crate::services::distribuicoes::{self, Distribuicao, DistribuicaoEntrada};
use crate::services::usuarios::{self, Moderacao, ModeracaoEntrada, UsuarioAdmin};
use crate::services::email::{fila, Ses};
use crate::services::notificacoes;
use crate::services::robotx::{self, ConhecimentoEntrada, ItemRobotx};
use crate::services::roms;
use crate::services::versoes::{self, Instalador, Mudanca, OpcoesAgendamento, Portatil, Versao, VersaoEntrada};

/// Rotas do Lab. Exigem ID token do Firebase e, além disso, admin (`ADMIN_EMAILS`): o servidor
/// decide a permissão a cada chamada; o app do Lab não carrega credencial nem segredo.
pub fn router<S>(firestore: Arc<Firestore>, email: Option<Arc<Ses>>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/admin/games", get(listar_jogos))
        .route("/api/admin/games/{id}", post(criar_jogo).put(salvar_jogo).delete(excluir_jogo))
        .route("/api/admin/games/{id}/robotx", get(obter_robotx).put(salvar_robotx))
        .route("/api/admin/releases", get(listar_versoes))
        .route("/api/admin/releases/draft/changes", post(registrar_mudanca))
        .route("/api/admin/releases/{version}", put(salvar_versao))
        .route("/api/admin/releases/{version}/auto/{key}", delete(remover_auto))
        .route("/api/admin/releases/{version}/installer", put(definir_instalador))
        .route("/api/admin/releases/{version}/portable", put(definir_portatil))
        .route("/api/admin/releases/{version}/schedule", post(agendar_versao))
        .route("/api/admin/releases/{version}/cancel", post(cancelar_versao))
        .route("/api/admin/coins/grants", get(listar_distribuicoes).post(criar_distribuicao))
        .route("/api/admin/coins/grants/{id}/cancel", post(cancelar_distribuicao))
        .route("/api/admin/coins/grants/{id}/retry", post(repetir_distribuicao))
        .route("/api/admin/users", get(listar_usuarios))
        .route("/api/admin/users/{uid}/moderation", put(moderar_usuario))
        .route("/api/admin/client/overview", get(painel_do_client))
        .route("/api/admin/reports", get(listar_denuncias))
        .route("/api/admin/reports/{id}/resolve", post(resolver_denuncia))
        .route("/api/admin/plans", get(listar_planos))
        .route("/api/admin/plans/{id}", put(salvar_plano).delete(excluir_plano))
        .route("/api/admin/roms", get(listar_roms))
        .route("/api/admin/roms/{id}", put(salvar_rom).delete(excluir_rom))
        .route("/api/admin/email", get(email::ver_painel))
        .route("/api/admin/email/enabled", put(email::ligar_ou_desligar))
        .route("/api/admin/email/send", post(email::enviar))
        .route("/api/admin/events", get(listar_eventos))
        .route("/api/admin/events/{id}", put(salvar_evento).delete(excluir_evento))
        .route_layer(middleware::from_fn(exigir_usuario_firebase))
        .layer(Extension(firestore))
        .layer(Extension(email))
}

fn exigir_admin(usuario: &FirebaseUser) -> Result<(), AppError> {
    if usuario.e_admin() {
        Ok(())
    } else {
        Err(AppError::forbidden("acesso restrito a administradores"))
    }
}

/// `GET /api/admin/games`: todos os jogos do catálogo, inclusive rascunhos.
async fn listar_jogos(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<Jogo>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(catalogo::listar(&firestore).await?))
}

/// `POST /api/admin/games/{id}`: cadastra um jogo novo. ID já usado = `409`, nada é sobrescrito.
async fn criar_jogo(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<JogoEntrada>,
) -> Result<Json<Jogo>, AppError> {
    exigir_admin(&usuario)?;
    let jogo = catalogo::criar(&firestore, &id, entrada).await?;
    println!("catálogo: {} criou o jogo {} (published={})", usuario.uid, jogo.id, jogo.published);
    registrar_no_rascunho(&firestore, None, &jogo).await;
    Ok(Json(jogo))
}

/// `DELETE /api/admin/games/{id}`: tira o jogo do catálogo (some do Client e fecha novas runs).
/// Runs e rankings já gravados com o ID ficam guardados.
async fn excluir_jogo(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    exigir_admin(&usuario)?;
    let jogo = catalogo::excluir(&firestore, &id).await?;
    println!("catálogo: {} excluiu o jogo {} (published={})", usuario.uid, jogo.id, jogo.published);
    // Para os jogadores, excluir um jogo publicado é o mesmo que retirá-lo do catálogo.
    registrar_no_rascunho(&firestore, Some(&jogo), &Jogo { published: false, ..jogo.clone() }).await;
    Ok(Json(serde_json::json!({ "id": jogo.id })))
}

/// A alteração entra no rascunho da próxima versão. Falhar aqui não desfaz o catálogo, que já
/// vale para os jogadores: só fica registrado no log.
async fn registrar_no_rascunho(firestore: &Firestore, antes: Option<&Jogo>, depois: &Jogo) {
    for mudanca in catalogo::mudancas_do_jogo(antes, depois) {
        if let Err(e) = versoes::registrar_mudanca(firestore, mudanca).await {
            eprintln!("versões: falha ao registrar a mudança do jogo {} no rascunho: {e:?}", depois.id);
        }
    }
}

/// `PUT /api/admin/games/{id}`: cria ou atualiza o jogo. `published: true` o torna visível ao
/// Client e liberado para runs; `false` o esconde e bloqueia novas runs.
async fn salvar_jogo(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<JogoEntrada>,
) -> Result<Json<Jogo>, AppError> {
    exigir_admin(&usuario)?;
    let antes = catalogo::obter(&firestore, &id).await?;
    let jogo = catalogo::salvar(&firestore, &id, entrada).await?;
    println!("catálogo: {} salvou o jogo {} (published={})", usuario.uid, jogo.id, jogo.published);
    registrar_no_rascunho(&firestore, antes.as_ref(), &jogo).await;
    Ok(Json(jogo))
}

/// `GET /api/admin/games/{id}/robotx`: perguntas e respostas curadas do RobotX do jogo.
async fn obter_robotx(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ItemRobotx>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(robotx::obter(&firestore, &id).await?))
}

/// `PUT /api/admin/games/{id}/robotx`: substitui as perguntas e respostas do jogo.
async fn salvar_robotx(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<ConhecimentoEntrada>,
) -> Result<Json<Vec<ItemRobotx>>, AppError> {
    exigir_admin(&usuario)?;
    let (antes, depois) = robotx::salvar(&firestore, &id, entrada).await?;
    println!("robotx: {} salvou {} perguntas do jogo {id}", usuario.uid, depois.len());
    if let Some(jogo) = catalogo::obter(&firestore, &id).await.unwrap_or_else(|e| {
        eprintln!("robotx: falha ao ler o jogo {id} para o rascunho: {e:?}");
        None
    }) && let Some(m) = robotx::mudanca(&jogo, &antes, &depois)
        && let Err(e) = versoes::registrar_mudanca(&firestore, m).await
    {
        eprintln!("versões: falha ao registrar o RobotX do jogo {id} no rascunho: {e:?}");
    }
    Ok(Json(depois))
}

/// `POST /api/admin/releases/draft/changes`: alteração feita no Lab fora do catálogo (ex.: script
/// de validação aprovado) entra no rascunho aberto.
async fn registrar_mudanca(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(mudanca): Json<Mudanca>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    let chave = mudanca.key.clone();
    let rascunho = versoes::registrar_mudanca(&firestore, mudanca).await?;
    println!("versões: {} registrou {chave} no rascunho {}", usuario.uid, rascunho.version);
    Ok(Json(rascunho))
}

/// `DELETE /api/admin/releases/{version}/auto/{key}`: tira um item automático do rascunho.
async fn remover_auto(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path((versao, chave)): Path<(String, String)>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(versoes::remover_auto(&firestore, &versao, &chave).await?))
}

/// `PUT /api/admin/releases/{version}/installer`: liga o instalador (já enviado ao S3 pelo Lab)
/// e a assinatura do updater ao rascunho.
async fn definir_instalador(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(versao): Path<String>,
    Json(instalador): Json<Instalador>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    let salva = versoes::definir_instalador(&firestore, &versao, instalador).await?;
    println!("versões: {} ligou o instalador de {}", usuario.uid, salva.version);
    Ok(Json(salva))
}

/// `PUT /api/admin/releases/{version}/portable`: liga o ShmupX Portable (já enviado ao S3 pelo Lab)
/// e o SHA-256 dele ao rascunho.
async fn definir_portatil(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(versao): Path<String>,
    Json(portatil): Json<Portatil>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    let salva = versoes::definir_portatil(&firestore, &versao, portatil).await?;
    println!("versões: {} ligou a versão portátil de {}", usuario.uid, salva.version);
    Ok(Json(salva))
}

/// `GET /api/admin/releases`: versões do Client, da mais nova para a mais antiga.
async fn listar_versoes(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<Versao>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(versoes::listar(&firestore).await?))
}

/// `PUT /api/admin/releases/{version}`: cria ou edita o rascunho da versão.
async fn salvar_versao(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(versao): Path<String>,
    Json(entrada): Json<VersaoEntrada>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    let salva = versoes::salvar_rascunho(&firestore, &versao, entrada).await?;
    println!("versões: {} salvou o rascunho {}", usuario.uid, salva.version);
    Ok(Json(salva))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgendarPayload {
    /// `urgent`, `24h`, `48h` ou `7d`.
    lead: String,
    /// Clients baixam e instalam sozinhos ao liberar (exige instalador). Ausente = não.
    #[serde(default)]
    auto_update: bool,
    /// E-mail aos jogadores que aceitam avisos. Ausente = sim (comportamento anterior).
    #[serde(default = "sim")]
    send_email: bool,
}

fn sim() -> bool {
    true
}

/// `POST /api/admin/releases/{version}/schedule`: agenda a versão com a antecedência escolhida,
/// publica o aviso no Client e põe os e-mails na fila (`services::email::fila`).
async fn agendar_versao(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(email): Extension<Option<Arc<Ses>>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(versao): Path<String>,
    Json(payload): Json<AgendarPayload>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    let antecedencia =
        versoes::antecedencia_de(&payload.lead).ok_or_else(|| AppError::bad_request("antecedência inválida (urgent, 24h, 48h ou 7d)"))?;
    let opcoes = OpcoesAgendamento { auto_update: payload.auto_update };
    let agendada = versoes::agendar_com(&firestore, &versao, antecedencia, opcoes).await?;
    println!(
        "versões: {} agendou {} (antecedência {}, auto_update={}, e-mail={})",
        usuario.uid, agendada.version, payload.lead, payload.auto_update, payload.send_email
    );
    if let Err(e) = notificacoes::publicar_versao(&firestore, &agendada).await {
        eprintln!("versões: falha ao publicar o aviso de {}: {e:?}", agendada.version);
        let status = "failed: aviso no Client não publicado; e-mails não enviados";
        if let Err(e) = versoes::registrar_emails(&firestore, &agendada.version, status, 0).await {
            eprintln!("versões: falha ao registrar o envio de e-mails: {e:?}");
        }
        return Err(AppError::unavailable(format!(
            "a versão {} foi agendada, mas o aviso no Client não foi publicado e nenhum e-mail saiu ({e:?}); cancele e agende uma versão nova",
            agendada.version
        )));
    }

    if !payload.send_email {
        versoes::registrar_emails(&firestore, &agendada.version, "skipped", 0).await?;
        return Ok(Json(versoes::obter(&firestore, &agendada.version).await?));
    }
    // Interruptor do menu Email: desligado, o aviso fica só no sininho do Client.
    if !crate::services::email::painel::ativo(&firestore).await {
        versoes::registrar_emails(&firestore, &agendada.version, "paused", 0).await?;
        return Ok(Json(versoes::obter(&firestore, &agendada.version).await?));
    }
    let Some(email) = email else {
        versoes::registrar_emails(&firestore, &agendada.version, "not_configured", 0).await?;
        return Ok(Json(versoes::obter(&firestore, &agendada.version).await?));
    };
    let lista = match notificacoes::destinatarios(&firestore).await {
        Ok(lista) => lista,
        Err(e) => {
            versoes::registrar_emails(&firestore, &agendada.version, &format!("failed: {e:?}"), 0).await?;
            return Ok(Json(versoes::obter(&firestore, &agendada.version).await?));
        }
    };
    if lista.is_empty() {
        versoes::registrar_emails(&firestore, &agendada.version, "sent", 0).await?;
        return Ok(Json(versoes::obter(&firestore, &agendada.version).await?));
    }
    versoes::registrar_emails(&firestore, &agendada.version, "sending", 0).await?;
    if let Err(e) = fila::criar(&firestore, &agendada.version, &lista).await {
        versoes::registrar_emails(&firestore, &agendada.version, &format!("failed: {e:?}"), 0).await?;
        return Ok(Json(versoes::obter(&firestore, &agendada.version).await?));
    }
    println!("versões: {} e-mails de {} na fila", lista.len(), agendada.version);
    if let Err(e) = fila::processar(&firestore, &email, &agendada.version, fila::TEMPO_AO_AGENDAR).await {
        eprintln!("versões: falha no primeiro lote de e-mails de {}: {e:?}", agendada.version);
    }
    Ok(Json(versoes::obter(&firestore, &agendada.version).await?))
}

fn quem(usuario: &FirebaseUser) -> String {
    usuario.email.clone().unwrap_or_else(|| usuario.uid.clone())
}

/// `GET /api/admin/coins/grants`: distribuições de fichas. Antes, credita as que já venceram.
async fn listar_distribuicoes(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<Distribuicao>>, AppError> {
    exigir_admin(&usuario)?;
    if let Err(e) = distribuicoes::processar_vencidas(&firestore).await {
        eprintln!("fichas: falha ao conferir as agendadas ao listar: {e:?}");
    }
    Ok(Json(distribuicoes::listar(&firestore).await?))
}

/// `POST /api/admin/coins/grants`: nova distribuição, para agora (credita na hora) ou agendada.
async fn criar_distribuicao(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(entrada): Json<DistribuicaoEntrada>,
) -> Result<Json<Distribuicao>, AppError> {
    exigir_admin(&usuario)?;
    let criada = distribuicoes::criar(&firestore, entrada, &quem(&usuario)).await?;
    println!(
        "fichas: {} criou a distribuição {} ({} x {} fichas, {}, para {})",
        quem(&usuario), criada.id, criada.target, criada.amount, criada.reason, criada.scheduled_at
    );
    Ok(Json(criada))
}

/// `POST /api/admin/coins/grants/{id}/cancel`: cancela uma distribuição ainda agendada.
async fn cancelar_distribuicao(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<Distribuicao>, AppError> {
    exigir_admin(&usuario)?;
    let cancelada = distribuicoes::cancelar(&firestore, &id).await?;
    println!("fichas: {} cancelou a distribuição {id}", quem(&usuario));
    Ok(Json(cancelada))
}

/// `POST /api/admin/coins/grants/{id}/retry`: roda de novo uma distribuição que falhou.
async fn repetir_distribuicao(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<Distribuicao>, AppError> {
    exigir_admin(&usuario)?;
    println!("fichas: {} repetiu a distribuição {id}", quem(&usuario));
    Ok(Json(distribuicoes::repetir(&firestore, &id).await?))
}

/// `GET /api/admin/users`: todos os jogadores, com situação (online, ausente...) e moderação.
async fn listar_usuarios(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<UsuarioAdmin>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(usuarios::listar(&firestore).await?))
}

/// `PUT /api/admin/users/{uid}/moderation`: banir, mutar, desativar o acesso ou tirar do chat
/// (só os campos enviados mudam).
async fn moderar_usuario(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(uid): Path<String>,
    Json(entrada): Json<ModeracaoEntrada>,
) -> Result<Json<Moderacao>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(usuarios::moderar(&firestore, &uid, entrada, &usuario).await?))
}

/// `GET /api/admin/client/overview`: Client Manager (cliques nos instaladores do site, visitantes
/// anônimos e versões do Client em uso).
async fn painel_do_client(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<crate::services::cliques_download::PainelClient>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(crate::services::cliques_download::painel(&firestore).await?))
}

/// `GET /api/admin/reports`: denúncias do chat, abertas primeiro.
async fn listar_denuncias(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<Denuncia>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(denuncias::listar(&firestore).await?))
}

/// `POST /api/admin/reports/{id}/resolve`: marca a denúncia como resolvida, dispensada ou reaberta.
async fn resolver_denuncia(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<Resolucao>,
) -> Result<Json<Denuncia>, AppError> {
    exigir_admin(&usuario)?;
    let r = denuncias::resolver(&firestore, &id, entrada, &quem(&usuario)).await?;
    println!("denúncias: {} marcou {id} como {}", quem(&usuario), r.status);
    Ok(Json(r))
}

/// `POST /api/admin/releases/{version}/cancel`: cancela um agendamento ainda não liberado e
/// esconde o aviso no Client.
async fn cancelar_versao(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(versao): Path<String>,
) -> Result<Json<Versao>, AppError> {
    exigir_admin(&usuario)?;
    let cancelada = versoes::cancelar(&firestore, &versao).await?;
    notificacoes::esconder_versao(&firestore, &cancelada.version).await?;
    println!("versões: {} cancelou {}", usuario.uid, cancelada.version);
    Ok(Json(cancelada))
}

/// `GET /api/admin/plans`: os planos de assinatura, na ordem do Lab.
async fn listar_planos(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<Plano>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(planos::listar(&firestore).await?))
}

/// `PUT /api/admin/plans/{id}`: cria ou atualiza o plano.
async fn salvar_plano(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<PlanoEntrada>,
) -> Result<Json<Plano>, AppError> {
    exigir_admin(&usuario)?;
    let plano = planos::salvar(&firestore, &id, entrada).await?;
    println!("planos: {} salvou o plano {} (active={})", usuario.uid, plano.id, plano.active);
    Ok(Json(plano))
}

/// `DELETE /api/admin/plans/{id}`: apaga o plano.
async fn excluir_plano(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    exigir_admin(&usuario)?;
    planos::excluir(&firestore, &id).await?;
    println!("planos: {} excluiu o plano {id}", usuario.uid);
    Ok(Json(serde_json::json!({ "id": id })))
}

/// `GET /api/admin/roms`: o catálogo de ROMs (o `roms.json` central que o Client baixa).
async fn listar_roms(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<roms::Rom>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(roms::listar(&firestore).await?))
}

/// `PUT /api/admin/roms/{id}`: cria ou atualiza a entrada do jogo (ou da BIOS) `id`.
async fn salvar_rom(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<roms::RomEntrada>,
) -> Result<Json<roms::Rom>, AppError> {
    exigir_admin(&usuario)?;
    let rom = roms::salvar(&firestore, &id, entrada).await?;
    println!("roms: {} salvou a entrada {} ({})", usuario.uid, rom.id, rom.download);
    Ok(Json(rom))
}

/// `DELETE /api/admin/roms/{id}`: tira a entrada do catálogo (os ROMs já baixados ficam nos PCs).
async fn excluir_rom(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    exigir_admin(&usuario)?;
    roms::excluir(&firestore, &id).await?;
    println!("roms: {} excluiu a entrada {id}", usuario.uid);
    Ok(Json(serde_json::json!({ "id": id })))
}

/// `GET /api/admin/events`: todos os eventos, inclusive os não publicados.
async fn listar_eventos(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Vec<Evento>>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(eventos::listar(&firestore).await?))
}

/// `PUT /api/admin/events/{id}`: cria ou atualiza o evento; `published` o mostra no Client.
async fn salvar_evento(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
    Json(entrada): Json<EventoEntrada>,
) -> Result<Json<Evento>, AppError> {
    exigir_admin(&usuario)?;
    let evento = eventos::salvar(&firestore, &id, entrada).await?;
    println!("eventos: {} salvou o evento {} (published={})", usuario.uid, evento.id, evento.published);
    Ok(Json(evento))
}

/// `DELETE /api/admin/events/{id}`: apaga o evento (some do Client).
async fn excluir_evento(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    exigir_admin(&usuario)?;
    eventos::excluir(&firestore, &id).await?;
    println!("eventos: {} excluiu o evento {id}", usuario.uid);
    Ok(Json(serde_json::json!({ "id": id })))
}
