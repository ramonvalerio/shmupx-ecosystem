//! Painel de e-mails do Lab (menu Email): interruptor geral, envio à mão e histórico.
//!
//! - `settings/email`: `enabled` (desligado por padrão e na falta do documento, ou se a leitura
//!   falhar: na dúvida, nada sai), `updatedAt`, `updatedBy`. Vale para os avisos de versão (a fila
//!   `fila` espera enquanto estiver desligado) e para o envio à mão. O token do MiSTer e o pedido
//!   de troca de nick são transacionais e não passam por aqui.
//! - `emailBroadcasts/{id}`: um registro por envio à mão (quem, para quem, quantos saíram).
//!
//! Quem tirou os avisos por e-mail (`emailUpdates = false`) ou não tem e-mail verificado nunca
//! recebe, nem escolhido a dedo: aparece em "pulados" com o motivo. O envio é feito na própria
//! requisição, em série (o SES limita a taxa), por isso o teto por envio.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::Ses;
use crate::error::AppError;
use crate::firestore::valor::{booleano, data, ler_booleano, ler_data, ler_inteiro, ler_texto, inteiro, texto};
use crate::firestore::{Campos, Firestore};
use crate::services::gameplays::id_valido;
use crate::services::notificacoes::{self, Destinatario};

const CONFIG: &str = "settings/email";
const HISTORICO: &str = "emailBroadcasts";
/// Destinatários por envio: acima disso a requisição passaria de minutos.
pub const MAXIMO_POR_ENVIO: usize = 300;
const FALHAS_SEGUIDAS: usize = 5;
const MAXIMO_NO_HISTORICO: usize = 30;
const ASSUNTO_MAXIMO: usize = 150;
const CORPO_MAXIMO: usize = 20_000;

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Interruptor {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

pub async fn interruptor(fs: &Firestore) -> Result<Interruptor, AppError> {
    let Some(c) = fs.ler_documento(CONFIG).await? else { return Ok(Interruptor::default()) };
    Ok(Interruptor {
        enabled: ler_booleano(&c, "enabled").unwrap_or(false),
        updated_at: ler_data(&c, "updatedAt"),
        updated_by: ler_texto(&c, "updatedBy"),
    })
}

/// Ligado? Qualquer falha de leitura conta como desligado.
pub async fn ativo(fs: &Firestore) -> bool {
    match interruptor(fs).await {
        Ok(i) => i.enabled,
        Err(e) => {
            eprintln!("email: não consegui ler o interruptor ({e:?}); tratando como desligado");
            false
        }
    }
}

pub async fn definir_ativo(fs: &Firestore, ligado: bool, quem: &str) -> Result<Interruptor, AppError> {
    let mut c = Campos::new();
    c.insert("enabled".into(), booleano(ligado));
    c.insert("updatedAt".into(), data(Utc::now()));
    c.insert("updatedBy".into(), texto(quem));
    fs.gravar(CONFIG, c, &["enabled", "updatedAt", "updatedBy"]).await?;
    interruptor(fs).await
}

/// Para quem vai a mensagem.
#[derive(Debug, Clone, PartialEq)]
pub enum Publico {
    /// Todos os que aceitam avisos por e-mail.
    Todos,
    /// Jogadores escolhidos (uid).
    Usuarios(Vec<String>),
    /// Só o e-mail verificado de quem está enviando (teste); vale com o interruptor desligado.
    Eu { email: String },
}

impl Publico {
    pub fn nome(&self) -> &'static str {
        match self {
            Publico::Todos => "all",
            Publico::Usuarios(_) => "users",
            Publico::Eu { .. } => "me",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Pulado {
    pub uid: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Resultado {
    /// Quantos estavam na lista de envio (sem os pulados).
    pub requested: usize,
    pub sent: usize,
    pub failed: usize,
    pub skipped: Vec<Pulado>,
    /// Parou antes do fim por falhas seguidas.
    pub stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Um destinatário a enviar; `descadastro` ausente no teste (não há jogador por trás).
struct Alvo {
    uid: String,
    email: String,
    descadastro: Option<String>,
}

/// Por que um jogador escolhido não recebe, a partir do `players/{uid}`. `None`: pode receber.
fn motivo_de_pular(jogador: Option<&Campos>) -> Option<&'static str> {
    let Some(c) = jogador else { return Some("nunca abriu o Client: sem e-mail registrado") };
    if ler_texto(c, "email").is_none() {
        return Some("sem e-mail registrado");
    }
    if !ler_booleano(c, "emailVerified").unwrap_or(false) {
        return Some("e-mail não verificado");
    }
    if !ler_booleano(c, "emailUpdates").unwrap_or(true) {
        return Some("desligou os avisos por e-mail");
    }
    None
}

async fn alvos_de(fs: &Firestore, publico: &Publico) -> Result<(Vec<Alvo>, Vec<Pulado>), AppError> {
    match publico {
        Publico::Todos => {
            let lista = notificacoes::destinatarios(fs).await?;
            Ok((lista.into_iter().map(alvo_de).collect(), Vec::new()))
        }
        Publico::Eu { email } => Ok((vec![Alvo { uid: "eu".into(), email: email.clone(), descadastro: None }], Vec::new())),
        Publico::Usuarios(uids) => {
            let mut unicos: Vec<String> = Vec::new();
            for uid in uids {
                if !id_valido(uid) {
                    return Err(AppError::bad_request("uid inválido na lista de destinatários"));
                }
                if !unicos.contains(uid) {
                    unicos.push(uid.clone());
                }
            }
            let caminhos: Vec<String> = unicos.iter().map(|u| format!("players/{u}")).collect();
            let lidos: HashMap<String, Campos> = fs.ler_varios(&caminhos).await?;
            let (mut alvos, mut pulados) = (Vec::new(), Vec::new());
            for uid in unicos {
                let jogador = lidos.get(&format!("players/{uid}"));
                if let Some(motivo) = motivo_de_pular(jogador) {
                    pulados.push(Pulado { uid, reason: motivo.into() });
                    continue;
                }
                let c = jogador.expect("motivo_de_pular exige o documento");
                let token = notificacoes::garantir_token(fs, &uid, c).await?;
                let email = ler_texto(c, "email").unwrap_or_default();
                alvos.push(alvo_de(Destinatario { uid, email, token }));
            }
            Ok((alvos, pulados))
        }
    }
}

fn alvo_de(d: Destinatario) -> Alvo {
    let descadastro = Some(super::link_de_descadastro(&d.uid, &d.token));
    Alvo { uid: d.uid, email: d.email, descadastro }
}

fn validar(assunto: &str, corpo: &str) -> Result<(), AppError> {
    let assunto_ok = !assunto.trim().is_empty() && assunto.chars().count() <= ASSUNTO_MAXIMO && !assunto.contains(['\r', '\n']);
    if !assunto_ok {
        return Err(AppError::bad_request(format!("assunto: de 1 a {ASSUNTO_MAXIMO} caracteres, em uma linha")));
    }
    if corpo.trim().is_empty() || corpo.chars().count() > CORPO_MAXIMO {
        return Err(AppError::bad_request(format!("mensagem: de 1 a {CORPO_MAXIMO} caracteres")));
    }
    Ok(())
}

/// Envia a mensagem ao público e registra no histórico. Desligado, só o teste (`Eu`) sai.
pub async fn enviar(
    fs: &Firestore,
    ses: &Ses,
    publico: &Publico,
    assunto: &str,
    corpo: &str,
    quem: &str,
) -> Result<Resultado, AppError> {
    validar(assunto, corpo)?;
    if !matches!(publico, Publico::Eu { .. }) && !ativo(fs).await {
        return Err(AppError::conflict("os e-mails estão desativados: ligue o interruptor do menu Email antes de enviar (o teste para você funciona mesmo desligado)"));
    }
    let (alvos, pulados) = alvos_de(fs, publico).await?;
    if alvos.len() > MAXIMO_POR_ENVIO {
        return Err(AppError::bad_request(format!(
            "{} destinatários passam do limite de {MAXIMO_POR_ENVIO} por envio; escolha usuários específicos",
            alvos.len()
        )));
    }
    let mut r = Resultado { requested: alvos.len(), sent: 0, failed: 0, skipped: pulados, stopped: false, error: None };
    let mut seguidas = 0;
    for alvo in &alvos {
        match ses.enviar_mensagem(&alvo.email, assunto, corpo, alvo.descadastro.as_deref()).await {
            Ok(()) => {
                r.sent += 1;
                seguidas = 0;
            }
            Err(e) => {
                eprintln!("email: falha ao enviar a mensagem do Lab para {}: {e}", alvo.uid);
                r.failed += 1;
                seguidas += 1;
                r.error.get_or_insert(e);
                if seguidas >= FALHAS_SEGUIDAS {
                    r.stopped = true;
                    break;
                }
            }
        }
    }
    if let Err(e) = registrar(fs, publico, assunto, quem, &r).await {
        // O e-mail já saiu: falhar aqui só deixa o histórico sem a linha.
        eprintln!("email: envio feito, mas o histórico não gravou: {e:?}");
    }
    Ok(r)
}

async fn registrar(fs: &Firestore, publico: &Publico, assunto: &str, quem: &str, r: &Resultado) -> Result<(), AppError> {
    let mut c = Campos::new();
    c.insert("subject".into(), texto(assunto));
    c.insert("audience".into(), texto(publico.nome()));
    c.insert("requested".into(), inteiro(r.requested as i64));
    c.insert("sent".into(), inteiro(r.sent as i64));
    c.insert("failed".into(), inteiro(r.failed as i64));
    c.insert("skipped".into(), inteiro(r.skipped.len() as i64));
    c.insert("by".into(), texto(quem));
    c.insert("at".into(), data(Utc::now()));
    if let Some(e) = &r.error {
        c.insert("error".into(), texto(e));
    }
    fs.gravar_novo(&format!("{HISTORICO}/{}", uuid::Uuid::new_v4().simple()), c).await
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Envio {
    pub id: String,
    pub subject: String,
    /// `all`, `users` ou `me`.
    pub audience: String,
    pub requested: i64,
    pub sent: i64,
    pub failed: i64,
    pub skipped: i64,
    pub by: String,
    pub at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Os envios mais recentes primeiro.
pub async fn historico(fs: &Firestore) -> Result<Vec<Envio>, AppError> {
    let mut lista: Vec<Envio> = fs
        .listar_tudo(HISTORICO)
        .await?
        .into_iter()
        .map(|(id, c)| Envio {
            id,
            subject: ler_texto(&c, "subject").unwrap_or_default(),
            audience: ler_texto(&c, "audience").unwrap_or_default(),
            requested: ler_inteiro(&c, "requested").unwrap_or(0),
            sent: ler_inteiro(&c, "sent").unwrap_or(0),
            failed: ler_inteiro(&c, "failed").unwrap_or(0),
            skipped: ler_inteiro(&c, "skipped").unwrap_or(0),
            by: ler_texto(&c, "by").unwrap_or_default(),
            at: ler_data(&c, "at"),
            error: ler_texto(&c, "error"),
        })
        .collect();
    lista.sort_by(|a, b| b.at.cmp(&a.at));
    lista.truncate(MAXIMO_NO_HISTORICO);
    Ok(lista)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firestore::valor::{booleano, texto};

    fn jogador(email: Option<&str>, verificado: bool, avisos: Option<bool>) -> Campos {
        let mut c = Campos::new();
        if let Some(e) = email {
            c.insert("email".into(), texto(e));
        }
        c.insert("emailVerified".into(), booleano(verificado));
        if let Some(a) = avisos {
            c.insert("emailUpdates".into(), booleano(a));
        }
        c
    }

    #[test]
    fn pula_quem_nao_pode_receber_e_diz_o_motivo() {
        assert!(motivo_de_pular(None).is_some());
        assert_eq!(motivo_de_pular(Some(&jogador(None, true, None))), Some("sem e-mail registrado"));
        assert_eq!(motivo_de_pular(Some(&jogador(Some("a@b.c"), false, None))), Some("e-mail não verificado"));
        assert_eq!(motivo_de_pular(Some(&jogador(Some("a@b.c"), true, Some(false)))), Some("desligou os avisos por e-mail"));
        assert_eq!(motivo_de_pular(Some(&jogador(Some("a@b.c"), true, None))), None);
        assert_eq!(motivo_de_pular(Some(&jogador(Some("a@b.c"), true, Some(true)))), None);
    }

    #[test]
    fn valida_assunto_e_mensagem() {
        assert!(validar("Olá", "texto").is_ok());
        assert!(validar("  ", "texto").is_err());
        assert!(validar("duas\nlinhas", "texto").is_err());
        assert!(validar(&"a".repeat(ASSUNTO_MAXIMO + 1), "texto").is_err());
        assert!(validar("Olá", "   ").is_err());
        assert!(validar("Olá", &"a".repeat(CORPO_MAXIMO + 1)).is_err());
    }
}
