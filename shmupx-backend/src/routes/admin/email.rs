//! Menu Email do Lab: interruptor, envio à mão e histórico (`services::email::painel`).

use std::sync::Arc;

use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use super::{exigir_admin, quem};
use crate::error::AppError;
use crate::firestore::Firestore;
use crate::middleware::firebase::FirebaseUser;
use crate::services::email::painel::{self, Envio, Interruptor, Publico, Resultado, MAXIMO_POR_ENVIO};
use crate::services::email::Ses;
use crate::services::notificacoes;

#[derive(Debug, Serialize)]
pub(super) struct Painel {
    #[serde(flatten)]
    interruptor: Interruptor,
    /// O servidor tem SES configurado (sem isso nada sai, nem com o interruptor ligado).
    configured: bool,
    /// Jogadores que aceitam avisos por e-mail (os de "enviar para todos").
    recipients: usize,
    max_per_send: usize,
    history: Vec<Envio>,
}

/// `GET /api/admin/email`: interruptor, quantos recebem e os últimos envios.
pub(super) async fn ver_painel(
    Extension(fs): Extension<Arc<Firestore>>,
    Extension(email): Extension<Option<Arc<Ses>>>,
    Extension(usuario): Extension<FirebaseUser>,
) -> Result<Json<Painel>, AppError> {
    exigir_admin(&usuario)?;
    Ok(Json(Painel {
        interruptor: painel::interruptor(&fs).await?,
        configured: email.is_some(),
        recipients: notificacoes::destinatarios(&fs).await?.len(),
        max_per_send: MAXIMO_POR_ENVIO,
        history: painel::historico(&fs).await?,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LigarPayload {
    enabled: bool,
}

/// `PUT /api/admin/email/enabled`: liga ou desliga todo o disparo (avisos de versão e envio à mão).
pub(super) async fn ligar_ou_desligar(
    Extension(fs): Extension<Arc<Firestore>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(p): Json<LigarPayload>,
) -> Result<Json<Interruptor>, AppError> {
    exigir_admin(&usuario)?;
    let novo = painel::definir_ativo(&fs, p.enabled, &quem(&usuario)).await?;
    println!("email: {} {} o disparo de e-mails", quem(&usuario), if p.enabled { "ligou" } else { "desligou" });
    Ok(Json(novo))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EnviarPayload {
    /// `all`, `users` ou `me`.
    audience: String,
    /// Só para `users`: uids dos jogadores.
    #[serde(default)]
    uids: Vec<String>,
    subject: String,
    body: String,
}

/// `POST /api/admin/email/send`: manda a mensagem para todos, para jogadores escolhidos ou só para você.
pub(super) async fn enviar(
    Extension(fs): Extension<Arc<Firestore>>,
    Extension(email): Extension<Option<Arc<Ses>>>,
    Extension(usuario): Extension<FirebaseUser>,
    Json(p): Json<EnviarPayload>,
) -> Result<Json<Resultado>, AppError> {
    exigir_admin(&usuario)?;
    let publico = match p.audience.as_str() {
        "all" => Publico::Todos,
        "users" if p.uids.is_empty() => return Err(AppError::bad_request("escolha pelo menos um jogador")),
        "users" => Publico::Usuarios(p.uids),
        "me" => Publico::Eu {
            email: usuario
                .email
                .clone()
                .filter(|_| usuario.email_verified)
                .ok_or_else(|| AppError::forbidden("a sua conta precisa de um e-mail verificado para o teste"))?,
        },
        _ => return Err(AppError::bad_request("público inválido (all, users ou me)")),
    };
    let ses = email.ok_or_else(|| AppError::unavailable("envio de e-mail não configurado no servidor"))?;
    let resultado = painel::enviar(&fs, &ses, &publico, &p.subject, &p.body, &quem(&usuario)).await?;
    println!(
        "email: {} enviou \"{}\" ({}): {} enviados, {} falhas, {} pulados",
        quem(&usuario),
        p.subject,
        publico.nome(),
        resultado.sent,
        resultado.failed,
        resultado.skipped.len()
    );
    Ok(Json(resultado))
}
