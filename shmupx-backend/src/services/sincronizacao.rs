//! Runs que o Client guardou no ranking local e só depois chegam ao servidor.
//!
//! Dois casos, os dois pela mesma rota (`POST /api/runs/sync`):
//! - **run offline**: o servidor estava fora do ar quando o jogo abriu (`/api/runs/start` falhou), e
//!   o Client deixou a partida valer pela memória do ShmupX Engine. A ficha é debitada agora, na
//!   chegada, e a gameplay nasce já com o resultado (id = o id local da run);
//! - **run paga sem resultado**: o início deu certo (a ficha já foi debitada), mas o fim ou o envio
//!   falharam (o servidor caiu no meio). O resultado entra na gameplay que já existe, mesmo fora da
//!   janela da ficha: o atraso foi do servidor, não do jogador.
//!
//! Cada run local é sincronizada uma única vez: o marcador `runSyncs/{idLocal}` nasce na mesma
//! transação do débito e da gameplay. Um reenvio (a resposta se perdeu na rede) encontra o marcador
//! e responde sucesso sem debitar de novo. O marcador não é podado com as runs abaixo do recorde.

use chrono::{DateTime, Duration as ChronoDuration, Utc};

use crate::error::AppError;
use crate::firestore::valor::{booleano, data, inteiro, ler_booleano, ler_data, ler_inteiro, ler_mapa, ler_texto, mapa, texto};
use crate::firestore::{Campos, Firestore};
use crate::services::catalogo::DURACAO_PADRAO_SEGUNDOS;
use crate::services::gameplays::{
    atualizar, campos, campos_do_resultado, criar, debito_na_carteira, exigir_modo_do_jogo, id_valido, ler_resultado, valid_platform, validar_resultado, Resultado,
    TOLERANCIA_ENVIO_SEGUNDOS,
};

/// Uma run offline vale até este tempo depois de jogada (o Client sincroniza assim que o servidor volta).
const VALIDADE_OFFLINE_DIAS: i64 = 30;
/// Folga para o relógio do PC do jogador adiantado.
const FOLGA_RELOGIO_MINUTOS: i64 = 10;

#[derive(Debug, Clone)]
pub struct RunLocal {
    /// Id da run no ranking local do Client (offline: gerado pelo Client; paga: o id do servidor).
    pub id_local: String,
    /// `true`: jogada sem o servidor (sem ficha debitada no início).
    pub offline: bool,
    pub jogo_id: String,
    pub modo: Option<String>,
    /// `steam` or `emulator`; older Clients do not send it.
    pub platform: Option<String>,
    /// Quando a partida terminou, pelo relógio do PC.
    pub jogada_em: DateTime<Utc>,
    pub resultado: Resultado,
}

/// O que a sincronização fez.
#[derive(Debug, PartialEq)]
pub enum Sincronizada {
    /// Registrada agora: a gameplay `run_id` tem o resultado (offline: ficha debitada).
    Registrada { run_id: String, offline_nova: bool },
    /// Já tinha sido sincronizada antes (reenvio): nada mudou.
    JaSincronizada { run_id: String },
}

impl Sincronizada {
    pub fn run_id(&self) -> &str {
        match self {
            Sincronizada::Registrada { run_id, .. } | Sincronizada::JaSincronizada { run_id } => run_id,
        }
    }
}

pub async fn sincronizar(fs: &Firestore, uid: &str, run: &RunLocal, agora: DateTime<Utc>) -> Result<Sincronizada, AppError> {
    if !id_valido(&run.id_local) || !id_valido(&run.jogo_id) {
        return Err(AppError::bad_request("id da run ou do jogo inválido"));
    }
    validar_resultado(&run.resultado)?;
    valid_platform(run.platform.as_deref())?;
    if run.jogada_em > agora + ChronoDuration::minutes(FOLGA_RELOGIO_MINUTOS) {
        return Err(AppError::bad_request("a data da partida está no futuro: confira o relógio do PC"));
    }
    if run.offline && run.jogada_em < agora - ChronoDuration::days(VALIDADE_OFFLINE_DIAS) {
        return Err(AppError::bad_request("a partida offline passou do prazo para entrar no ranking"));
    }
    let tx = fs.iniciar_transacao().await?;
    let saida = sincronizar_na_transacao(fs, &tx, uid, run, agora).await;
    if matches!(saida, Err(_) | Ok(Sincronizada::JaSincronizada { .. })) {
        fs.desfazer(&tx).await;
    }
    saida
}

fn terminou_no_tempo(captura: &Campos, jogada_em: DateTime<Utc>) -> bool {
    let Some(inicio) = ler_data(captura, "serverStartedAt") else { return false };
    let max_duracao = ler_inteiro(captura, "maxDurationSeconds").unwrap_or(DURACAO_PADRAO_SEGUNDOS);
    jogada_em <= inicio + ChronoDuration::seconds(max_duracao + TOLERANCIA_ENVIO_SEGUNDOS) + ChronoDuration::minutes(FOLGA_RELOGIO_MINUTOS)
}

async fn sincronizar_na_transacao(fs: &Firestore, tx: &str, uid: &str, run: &RunLocal, agora: DateTime<Utc>) -> Result<Sincronizada, AppError> {
    let marcador = format!("runSyncs/{}", run.id_local);
    if let Some(ja) = fs.ler(&marcador, tx).await? {
        if ler_texto(&ja, "ownerId").as_deref() != Some(uid) {
            return Err(AppError::conflict("esta run já pertence a outra conta"));
        }
        let run_id = ler_texto(&ja, "runId").unwrap_or_else(|| run.id_local.clone());
        return Ok(Sincronizada::JaSincronizada { run_id });
    }

    let mut escritas = Vec::new();
    let caminho = format!("gameplays/{}", run.id_local);
    let gameplay = fs.ler(&caminho, tx).await?;
    if let Some(g) = &gameplay {
        if ler_texto(g, "ownerId").as_deref() != Some(uid) || ler_texto(g, "gameId").as_deref() != Some(run.jogo_id.as_str()) {
            return Err(AppError::conflict("a run pertence a outra conta ou a outro jogo"));
        }
    }

    let offline_nova = match (&gameplay, run.offline) {
        // Run paga, ainda sem resultado no servidor: o resultado entra nela.
        (Some(g), false) if matches!(ler_texto(g, "status").as_deref(), Some("recording" | "processing" | "expired")) => {
            let mut captura = ler_mapa(g, "capture").unwrap_or_default();
            if ler_texto(g, "status").as_deref() != Some("processing") && !terminou_no_tempo(&captura, run.jogada_em) {
                return Err(AppError::conflict("a gameplay passou do tempo da ficha; a run expirou"));
            }
            captura.insert("syncedLate".into(), booleano(true));
            escritas.push(atualizar(
                fs,
                &caminho,
                campos(&[
                    ("status", texto("needs_review")),
                    ("updatedAt", data(agora)),
                    ("capture", mapa(captura)),
                    ("result", mapa(campos_do_resultado(&run.resultado, agora))),
                ]),
                Some(&["status", "updatedAt", "capture", "result"]),
            ));
            false
        }
        // Já tem resultado (o envio normal chegou, ou a run é offline e foi criada antes do marcador
        // existir): só o marcador, para os próximos reenvios.
        (Some(g), _) => {
            let mesmo = ler_mapa(g, "result").as_ref().and_then(ler_resultado).is_some_and(|r| r.score_bruto == run.resultado.score_bruto);
            if !mesmo {
                return Err(AppError::conflict("esta run já tem outro resultado no servidor"));
            }
            false
        }
        // Run paga que sumiu do banco: foi podada por estar abaixo do recorde, depois de um envio
        // que deu certo. Só o marcador, para os próximos reenvios.
        (None, false) => false,
        // Run offline: a ficha sai agora e a gameplay nasce com o resultado.
        (None, true) => {
            let jogo = fs
                .ler(&format!("games/{}", run.jogo_id), tx)
                .await?
                .filter(|jogo| ler_booleano(jogo, "published") == Some(true))
                .ok_or_else(|| AppError::not_found("jogo não encontrado"))?;
            exigir_modo_do_jogo(&jogo, run.modo.as_deref())?;
            let carteira = fs.ler(&format!("wallets/{uid}"), tx).await?;
            let (debito, _) = debito_na_carteira(fs, uid, carteira.as_ref(), 1, "run_offline", ("runId", &run.id_local), agora)?;
            escritas.extend(debito);
            let mut campos_gameplay = campos(&[
                ("ownerId", texto(uid)),
                ("gameId", texto(&run.jogo_id)),
                ("source", texto("pc")),
                ("status", texto("needs_review")),
                ("createdAt", data(agora)),
                ("updatedAt", data(agora)),
                ("capture", mapa(campos(&[("offline", booleano(true)), ("playedAt", data(run.jogada_em)), ("maxDurationSeconds", inteiro(3600))]))),
                ("result", mapa(campos_do_resultado(&run.resultado, agora))),
            ]);
            if let Some(modo) = &run.modo {
                campos_gameplay.insert("mode".into(), texto(modo));
            }
            if let Some(platform) = &run.platform {
                campos_gameplay.insert("platform".into(), texto(platform));
            }
            escritas.push(criar(fs, &caminho, campos_gameplay));
            true
        }
    };

    escritas.push(criar(fs, &marcador, campos(&[("ownerId", texto(uid)), ("runId", texto(&run.id_local)), ("createdAt", data(agora))])));
    fs.confirmar(tx, escritas).await?;
    Ok(Sincronizada::Registrada { run_id: run.id_local.clone(), offline_nova })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firestore::valor::ler_inteiro;
    use crate::firestore::Campos;
    use crate::services::gameplays::{self, Detalhes, FICHAS_INICIAIS};

    fn resultado(score: i64) -> Resultado {
        Resultado { score_bruto: score, vidas_perdidas: Some(2), continues_usados: Some(0), rota: None, bombas_usadas: None, nave: None, sobrevivencia_ms: None, estagio: None, zerou: Some(false) }
    }

    async fn saldo(fs: &Firestore, uid: &str) -> Option<i64> {
        fs.ler_documento(&format!("wallets/{uid}")).await.unwrap().and_then(|c| ler_inteiro(&c, "balance"))
    }

    /// Contra o emulador (nunca produção): run offline cobra 1 ficha uma vez só; run paga sem
    /// resultado recebe o resultado mesmo fora da janela, sem cobrar de novo.
    #[tokio::test]
    #[ignore = "exige o emulador do Firestore"]
    async fn sincroniza_offline_e_paga_sem_cobrar_duas_vezes_no_emulador() {
        assert!(std::env::var("FIRESTORE_EMULATOR_HOST").is_ok(), "este teste só roda no emulador");
        // SAFETY: teste isolado com --ignored; nenhuma outra thread lê estas variáveis agora.
        unsafe { std::env::set_var("FIREBASE_PROJECT_ID", "demo-shmupx") };
        let fs = Firestore::do_ambiente().unwrap();
        let sufixo = uuid::Uuid::new_v4().simple().to_string();
        let (jogo, uid) = (format!("jogo-{sufixo}"), format!("uid-{sufixo}"));
        let mut campos_jogo = Campos::new();
        campos_jogo.insert("title".into(), texto("Jogo"));
        campos_jogo.insert("published".into(), booleano(true));
        fs.gravar(&format!("games/{jogo}"), campos_jogo, &["title", "published"]).await.unwrap();
        let agora = Utc::now();

        // Offline: nasce com o resultado e cobra 1 ficha (carteira nova: 50 - 1).
        let offline = RunLocal {
            id_local: format!("off-{sufixo}"),
            offline: true,
            jogo_id: jogo.clone(),
            modo: Some("highscore".into()),
            platform: Some("emulator".into()),
            jogada_em: agora - ChronoDuration::hours(2),
            resultado: resultado(8_077_040),
        };
        let feita = sincronizar(&fs, &uid, &offline, agora).await.unwrap();
        assert_eq!(feita, Sincronizada::Registrada { run_id: offline.id_local.clone(), offline_nova: true });
        assert_eq!(saldo(&fs, &uid).await, Some(FICHAS_INICIAIS - 1));
        let gameplay = fs.ler_documento(&format!("gameplays/{}", offline.id_local)).await.unwrap().unwrap();
        assert_eq!(ler_texto(&gameplay, "status").as_deref(), Some("needs_review"));

        // Reenvio (a resposta se perdeu): não cobra de novo.
        assert!(matches!(sincronizar(&fs, &uid, &offline, agora).await.unwrap(), Sincronizada::JaSincronizada { .. }));
        assert_eq!(saldo(&fs, &uid).await, Some(FICHAS_INICIAIS - 1));

        // Outra conta não sincroniza a run de alguém.
        assert!(sincronizar(&fs, &format!("outro-{sufixo}"), &offline, agora).await.is_err());

        // Paga (ficha já debitada no início) e sem resultado: recebe o resultado, sem cobrar.
        let detalhes = Detalhes { modo: Some("highscore".into()), origem: "pc", ..Default::default() };
        let paga = gameplays::iniciar(&fs, &uid, &jogo, &detalhes).await.unwrap();
        assert_eq!(saldo(&fs, &uid).await, Some(FICHAS_INICIAIS - 2));
        let run = RunLocal { id_local: paga.run_id.clone(), offline: false, resultado: resultado(500), ..offline.clone() };
        assert_eq!(sincronizar(&fs, &uid, &run, agora).await.unwrap(), Sincronizada::Registrada { run_id: paga.run_id.clone(), offline_nova: false });
        assert_eq!(saldo(&fs, &uid).await, Some(FICHAS_INICIAIS - 2));
        let gameplay = fs.ler_documento(&format!("gameplays/{}", paga.run_id)).await.unwrap().unwrap();
        assert_eq!(ler_texto(&gameplay, "status").as_deref(), Some("needs_review"));

        // Relógio do PC no futuro e offline vencida: recusadas sem cobrar.
        let futura = RunLocal { id_local: format!("fut-{sufixo}"), jogada_em: agora + ChronoDuration::hours(1), ..offline.clone() };
        assert!(sincronizar(&fs, &uid, &futura, agora).await.is_err());
        let vencida = RunLocal { id_local: format!("venc-{sufixo}"), jogada_em: agora - ChronoDuration::days(31), ..offline.clone() };
        assert!(sincronizar(&fs, &uid, &vencida, agora).await.is_err());
        assert_eq!(saldo(&fs, &uid).await, Some(FICHAS_INICIAIS - 2));
    }
}
