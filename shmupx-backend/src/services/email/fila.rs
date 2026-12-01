use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration as Tempo, Instant};

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{Ses, FALHAS_SEGUIDAS};
use crate::error::AppError;
use crate::firestore::valor::{data, filtro, inteiro, ler_data, ler_inteiro, ler_lista_de_mapas, ler_texto, lista_de_mapas, texto};
use crate::firestore::{Campos, Firestore};
use crate::services::notificacoes::Destinatario;
use crate::services::versoes::{self, Versao};

const COLECAO: &str = "emailJobs";
const POR_PAGINA: i64 = 200;
const POR_LOTE: i64 = 25;
const TRAVADO_APOS_MINUTOS: i64 = 10;
const INTERVALO_SEGUNDOS: i64 = 15;
const TEMPO_POR_VEZ: Tempo = Tempo::from_secs(5);
pub const TEMPO_AO_AGENDAR: Tempo = Tempo::from_secs(8);

#[derive(Debug, Clone, Default, PartialEq)]
struct Trabalho {
    situacao: String,
    total: i64,
    proximo: i64,
    enviados: i64,
    falhas: i64,
    inicio_do_lote: i64,
    ocupado_em: Option<DateTime<Utc>>,
    erro: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Acao {
    Nada,
    Enviar { inicio: i64, fim: i64 },
    Encerrar,
}

#[derive(Debug, Default, PartialEq)]
struct Resultado {
    enviados: i64,
    falhas: i64,
    erro: Option<String>,
    parar: bool,
}

fn caminho(versao: &str) -> String {
    format!("{COLECAO}/{versao}")
}

fn caminho_da_pagina(versao: &str, pagina: i64) -> String {
    format!("{COLECAO}/{versao}/recipients/{pagina}")
}

fn trabalho_de(c: &Campos) -> Trabalho {
    Trabalho {
        situacao: ler_texto(c, "status").unwrap_or_default(),
        total: ler_inteiro(c, "total").unwrap_or(0),
        proximo: ler_inteiro(c, "next").unwrap_or(0),
        enviados: ler_inteiro(c, "sent").unwrap_or(0),
        falhas: ler_inteiro(c, "failed").unwrap_or(0),
        inicio_do_lote: ler_inteiro(c, "chunkStart").unwrap_or(0),
        ocupado_em: ler_data(c, "claimedAt"),
        erro: ler_texto(c, "error"),
    }
}

fn ocupar_puro(t: &Trabalho, cancelada: bool, agora: DateTime<Utc>) -> (Trabalho, Acao) {
    let mut novo = t.clone();
    match t.situacao.as_str() {
        "pending" => {}
        "running" if t.ocupado_em.is_none_or(|q| q < agora - Duration::minutes(TRAVADO_APOS_MINUTOS)) => {
            let perdidos = (t.proximo - t.inicio_do_lote).max(0);
            if perdidos > 0 {
                novo.falhas += perdidos;
                novo.erro.get_or_insert_with(|| "envio interrompido no meio de um lote".into());
            }
            novo.inicio_do_lote = t.proximo;
        }
        _ => return (novo, Acao::Nada),
    }
    if cancelada && novo.proximo < novo.total {
        novo.falhas += novo.total - novo.proximo;
        novo.proximo = novo.total;
        novo.erro.get_or_insert_with(|| "versão cancelada".into());
    }
    if novo.proximo >= novo.total {
        novo.situacao = "done".into();
        novo.inicio_do_lote = novo.proximo;
        novo.ocupado_em = None;
        return (novo, Acao::Encerrar);
    }
    let inicio = novo.proximo;
    let fim = (inicio + POR_LOTE).min((inicio / POR_PAGINA + 1) * POR_PAGINA).min(novo.total);
    novo.situacao = "running".into();
    novo.ocupado_em = Some(agora);
    novo.inicio_do_lote = inicio;
    novo.proximo = fim;
    (novo, Acao::Enviar { inicio, fim })
}

fn devolver_puro(t: &Trabalho, r: &Resultado) -> Trabalho {
    let mut novo = t.clone();
    novo.proximo = (t.inicio_do_lote + r.enviados + r.falhas).min(t.total);
    novo.enviados += r.enviados;
    novo.falhas += r.falhas;
    if let Some(erro) = &r.erro {
        novo.erro.get_or_insert_with(|| erro.clone());
    }
    if r.parar {
        novo.falhas += novo.total - novo.proximo;
        novo.proximo = novo.total;
    }
    novo.inicio_do_lote = novo.proximo;
    novo.ocupado_em = None;
    novo.situacao = if novo.proximo >= novo.total { "done" } else { "pending" }.into();
    novo
}

fn situacao_do_email(t: &Trabalho) -> String {
    match (t.situacao.as_str(), t.falhas) {
        ("done", 0) => "sent".into(),
        ("done", _) => format!(
            "failed: {} de {} sem envio ({} enviados). {}",
            t.falhas,
            t.total,
            t.enviados,
            t.erro.as_deref().unwrap_or_default()
        )
        .trim_end()
        .chars()
        .take(400)
        .collect(),
        _ => "sending".into(),
    }
}

fn escrita(fs: &Firestore, versao: &str, t: &Trabalho, id_da_vez: Option<&str>) -> Value {
    let mut campos = Campos::new();
    campos.insert("status".into(), texto(&t.situacao));
    campos.insert("next".into(), inteiro(t.proximo));
    campos.insert("sent".into(), inteiro(t.enviados));
    campos.insert("failed".into(), inteiro(t.falhas));
    campos.insert("chunkStart".into(), inteiro(t.inicio_do_lote));
    campos.insert("updatedAt".into(), data(Utc::now()));
    if let Some(erro) = &t.erro {
        campos.insert("error".into(), texto(erro));
    }
    if let Some(quando) = t.ocupado_em {
        campos.insert("claimedAt".into(), data(quando));
    }
    if let Some(id) = id_da_vez {
        campos.insert("claimId".into(), texto(id));
    }
    json!({
        "update": { "name": fs.nome(&caminho(versao)), "fields": campos },
        "updateMask": { "fieldPaths": ["status", "next", "sent", "failed", "chunkStart", "updatedAt", "error", "claimedAt", "claimId"] },
    })
}

pub async fn criar(fs: &Firestore, versao: &str, destinatarios: &[Destinatario]) -> Result<(), AppError> {
    for (n, pagina) in destinatarios.chunks(POR_PAGINA as usize).enumerate() {
        let itens = pagina
            .iter()
            .map(|d| {
                let mut c = Campos::new();
                c.insert("uid".into(), texto(&d.uid));
                c.insert("email".into(), texto(&d.email));
                c.insert("token".into(), texto(&d.token));
                c
            })
            .collect();
        let mut campos = Campos::new();
        campos.insert("items".into(), lista_de_mapas(itens));
        fs.gravar(&caminho_da_pagina(versao, n as i64), campos, &["items"]).await?;
    }
    let mut campos = Campos::new();
    campos.insert("status".into(), texto("pending"));
    campos.insert("total".into(), inteiro(destinatarios.len() as i64));
    campos.insert("next".into(), inteiro(0));
    campos.insert("sent".into(), inteiro(0));
    campos.insert("failed".into(), inteiro(0));
    campos.insert("chunkStart".into(), inteiro(0));
    campos.insert("createdAt".into(), data(Utc::now()));
    fs.gravar_novo(&caminho(versao), campos).await
}

async fn ocupar(fs: &Firestore, versao: &str, cancelada: bool, id_da_vez: &str) -> Result<(Trabalho, Acao), AppError> {
    let tx = fs.iniciar_transacao().await?;
    let resultado: Result<(Trabalho, Acao), AppError> = async {
        let Some(campos) = fs.ler(&caminho(versao), &tx).await? else { return Ok((Trabalho::default(), Acao::Nada)) };
        let (novo, acao) = ocupar_puro(&trabalho_de(&campos), cancelada, Utc::now());
        if acao != Acao::Nada {
            fs.confirmar(&tx, vec![escrita(fs, versao, &novo, matches!(acao, Acao::Enviar { .. }).then_some(id_da_vez))]).await?;
        }
        Ok((novo, acao))
    }
    .await;
    if !matches!(resultado, Ok((_, Acao::Enviar { .. } | Acao::Encerrar))) {
        fs.desfazer(&tx).await;
    }
    resultado
}

async fn devolver(fs: &Firestore, versao: &str, id_da_vez: &str, r: &Resultado) -> Result<Option<Trabalho>, AppError> {
    let tx = fs.iniciar_transacao().await?;
    let resultado: Result<Option<Trabalho>, AppError> = async {
        let Some(campos) = fs.ler(&caminho(versao), &tx).await? else { return Ok(None) };
        if ler_texto(&campos, "claimId").as_deref() != Some(id_da_vez) {
            return Ok(None);
        }
        let novo = devolver_puro(&trabalho_de(&campos), r);
        fs.confirmar(&tx, vec![escrita(fs, versao, &novo, None)]).await?;
        Ok(Some(novo))
    }
    .await;
    if !matches!(resultado, Ok(Some(_))) {
        fs.desfazer(&tx).await;
    }
    resultado
}

async fn enviar_lote(fs: &Firestore, ses: &Ses, versao: &Versao, inicio: i64, fim: i64, prazo: Instant) -> Resultado {
    let mut r = Resultado::default();
    let pagina = inicio / POR_PAGINA;
    let lista = match fs.ler_documento(&caminho_da_pagina(&versao.version, pagina)).await {
        Ok(c) => c.map(|c| ler_lista_de_mapas(&c, "items")).unwrap_or_default(),
        Err(e) => {
            eprintln!("email: falha ao ler os destinatários de {}: {e:?}", versao.version);
            return r;
        }
    };
    let mut seguidas = 0;
    for i in inicio..fim {
        if i > inicio && Instant::now() >= prazo {
            break;
        }
        let destinatario = lista.get((i - pagina * POR_PAGINA) as usize).and_then(|c| {
            Some(Destinatario { uid: ler_texto(c, "uid")?, email: ler_texto(c, "email")?, token: ler_texto(c, "token")? })
        });
        let enviado = match destinatario {
            Some(d) => ses.enviar_aviso_de_versao(&d, versao).await,
            None => Err("destinatário ausente na lista".to_string()),
        };
        match enviado {
            Ok(()) => {
                r.enviados += 1;
                seguidas = 0;
            }
            Err(e) => {
                eprintln!("email: falha num destinatário de {}: {e}", versao.version);
                r.falhas += 1;
                seguidas += 1;
                r.erro.get_or_insert(e);
                if seguidas >= FALHAS_SEGUIDAS {
                    r.parar = true;
                    break;
                }
            }
        }
    }
    r
}

async fn registrar(fs: &Firestore, versao: &str, t: &Trabalho) -> Result<(), AppError> {
    versoes::registrar_emails(fs, versao, &situacao_do_email(t), t.enviados).await
}

pub async fn processar(fs: &Firestore, ses: &Ses, versao: &str, tempo: Tempo) -> Result<(), AppError> {
    let prazo = Instant::now() + tempo;
    while Instant::now() < prazo {
        let atual = versoes::obter(fs, versao).await?;
        let id_da_vez = Uuid::new_v4().to_string();
        let (estado, acao) = ocupar(fs, versao, atual.status == "cancelled", &id_da_vez).await?;
        match acao {
            Acao::Nada => return Ok(()),
            Acao::Encerrar => return registrar(fs, versao, &estado).await,
            Acao::Enviar { inicio, fim } => {
                let r = enviar_lote(fs, ses, &atual, inicio, fim, prazo).await;
                let Some(novo) = devolver(fs, versao, &id_da_vez, &r).await? else { return Ok(()) };
                registrar(fs, versao, &novo).await?;
                if novo.situacao == "done" {
                    println!("versões: e-mails de {versao}: {} enviados, {} sem envio", novo.enviados, novo.falhas);
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

async fn processar_pendentes(fs: &Firestore, ses: &Ses) -> Result<(), AppError> {
    let agora = Utc::now();
    let prazo = Instant::now() + TEMPO_POR_VEZ;
    let pendentes = fs
        .consultar(json!({
            "from": [{ "collectionId": COLECAO }],
            "where": filtro("status", "IN", json!({ "arrayValue": { "values": [texto("pending"), texto("running")] } })),
        }))
        .await?;
    for (versao, campos) in pendentes {
        let restante = prazo.saturating_duration_since(Instant::now());
        if restante.is_zero() {
            break;
        }
        if ocupar_puro(&trabalho_de(&campos), false, agora).1 == Acao::Nada {
            continue;
        }
        if let Err(e) = processar(fs, ses, &versao, restante).await {
            eprintln!("email: fila de {versao}: {e:?}");
        }
    }
    Ok(())
}

pub async fn acordar(fs: Arc<Firestore>, ses: Option<Arc<Ses>>) {
    static ULTIMA: AtomicI64 = AtomicI64::new(0);
    static OCUPADO: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Some(ses) = ses else { return };
    let agora = Utc::now().timestamp();
    let ultima = ULTIMA.load(Ordering::Relaxed);
    if agora - ultima < INTERVALO_SEGUNDOS || ULTIMA.compare_exchange(ultima, agora, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let Ok(_vez) = OCUPADO.try_lock() else { return };
    // Interruptor do menu Email do Lab: desligado, a fila espera (nada se perde; segue ao ligar).
    if !super::painel::ativo(&fs).await {
        return;
    }
    if let Err(e) = processar_pendentes(&fs, &ses).await {
        eprintln!("email: falha ao conferir a fila de e-mails: {e:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trabalho(situacao: &str, total: i64, proximo: i64) -> Trabalho {
        Trabalho { situacao: situacao.into(), total, proximo, inicio_do_lote: proximo, ..Default::default() }
    }

    #[test]
    fn ocupa_um_lote_sem_passar_da_pagina_nem_do_total() {
        let agora = Utc::now();
        let (novo, acao) = ocupar_puro(&trabalho("pending", 1000, 0), false, agora);
        assert_eq!(acao, Acao::Enviar { inicio: 0, fim: POR_LOTE });
        assert_eq!((novo.situacao.as_str(), novo.proximo, novo.inicio_do_lote, novo.ocupado_em), ("running", POR_LOTE, 0, Some(agora)));
        let (_, acao) = ocupar_puro(&trabalho("pending", 1000, POR_PAGINA - 5), false, agora);
        assert_eq!(acao, Acao::Enviar { inicio: POR_PAGINA - 5, fim: POR_PAGINA });
        let (_, acao) = ocupar_puro(&trabalho("pending", 30, 20), false, agora);
        assert_eq!(acao, Acao::Enviar { inicio: 20, fim: 30 });
    }

    #[test]
    fn lote_ocupado_por_outra_instancia_fica_com_ela() {
        let agora = Utc::now();
        let mut t = trabalho("running", 100, 25);
        t.inicio_do_lote = 0;
        t.ocupado_em = Some(agora - Duration::minutes(1));
        assert_eq!(ocupar_puro(&t, false, agora).1, Acao::Nada);
        assert_eq!(ocupar_puro(&trabalho("done", 100, 100), false, agora).1, Acao::Nada);
    }

    #[test]
    fn lote_travado_nao_e_reenviado_e_conta_como_falha() {
        let agora = Utc::now();
        let mut t = trabalho("running", 100, 25);
        t.inicio_do_lote = 0;
        t.enviados = 0;
        t.ocupado_em = Some(agora - Duration::minutes(TRAVADO_APOS_MINUTOS + 1));
        let (novo, acao) = ocupar_puro(&t, false, agora);
        assert_eq!(acao, Acao::Enviar { inicio: 25, fim: 50 });
        assert_eq!(novo.falhas, 25);
        assert!(novo.erro.is_some());
    }

    #[test]
    fn versao_cancelada_encerra_sem_enviar_o_resto() {
        let (novo, acao) = ocupar_puro(&trabalho("pending", 100, 40), true, Utc::now());
        assert_eq!(acao, Acao::Encerrar);
        assert_eq!((novo.situacao.as_str(), novo.proximo, novo.falhas), ("done", 100, 60));
        assert!(situacao_do_email(&novo).starts_with("failed: 60 de 100 sem envio (0 enviados). versão cancelada"));
    }

    #[test]
    fn devolve_o_que_nao_deu_tempo_de_enviar() {
        let (ocupado, _) = ocupar_puro(&trabalho("pending", 100, 50), false, Utc::now());
        let novo = devolver_puro(&ocupado, &Resultado { enviados: 9, falhas: 1, erro: Some("HTTP 400".into()), parar: false });
        assert_eq!((novo.situacao.as_str(), novo.proximo, novo.inicio_do_lote), ("pending", 60, 60));
        assert_eq!((novo.enviados, novo.falhas, novo.ocupado_em), (9, 1, None));
        assert_eq!(situacao_do_email(&novo), "sending");
    }

    #[test]
    fn termina_como_enviado_ou_parcial() {
        let (ocupado, _) = ocupar_puro(&trabalho("pending", 10, 0), false, Utc::now());
        let tudo = devolver_puro(&ocupado, &Resultado { enviados: 10, ..Default::default() });
        assert_eq!((tudo.situacao.as_str(), situacao_do_email(&tudo)), ("done", "sent".to_string()));

        let (ocupado, _) = ocupar_puro(&trabalho("pending", 100, 0), false, Utc::now());
        let parou = devolver_puro(&ocupado, &Resultado { enviados: 3, falhas: 5, erro: Some("SES respondeu HTTP 403".into()), parar: true });
        assert_eq!((parou.situacao.as_str(), parou.proximo, parou.enviados, parou.falhas), ("done", 100, 3, 97));
        assert_eq!(situacao_do_email(&parou), "failed: 97 de 100 sem envio (3 enviados). SES respondeu HTTP 403");
    }
}
