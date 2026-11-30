//! Leva ao ranking online as runs do ranking local que ainda não chegaram ao servidor: as jogadas com
//! ele fora do ar (offline) e as que terminaram mas cujo envio falhou.
//!
//! Roda em segundo plano o tempo todo: a cada [`INTERVALO`], ao entrar na conta e logo depois de uma
//! run ficar pendente. Vão primeiro as de maior placar (a que pode virar recorde chega antes). O
//! servidor fora do ar encerra a rodada (tenta na próxima); uma recusa (ex.: sem fichas) adia só
//! aquela run, cada vez mais espaçado. O envio é idempotente no servidor: uma run que chegou mas
//! cuja resposta se perdeu não é cobrada de novo.

use std::sync::OnceLock;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

use super::{pendentes, ranking_local};
use crate::net::backend::{self, FalhaServidor, SincronizarRunPayload};
use crate::session::SessionState;

/// De quanto em quanto tempo conferir se há runs pendentes (sem pendentes, nenhuma chamada sai).
const INTERVALO: Duration = Duration::from_secs(120);

fn sinal() -> &'static Notify {
    static SINAL: OnceLock<Notify> = OnceLock::new();
    SINAL.get_or_init(Notify::new)
}

/// Pede uma rodada já (run nova pendente, login).
pub fn acordar(_app: &AppHandle) {
    sinal().notify_one();
}

/// Uma run pendente chegou ao ranking online (a tela atualiza o ranking e avisa o jogador).
#[derive(Debug, Clone, Serialize)]
struct RunSincronizada {
    jogo_id: String,
    run_id: String,
    score: i64,
    online: bool,
    position: Option<usize>,
    offline: bool,
}

/// Começa o laço de sincronização (uma vez, no início do Client).
pub fn iniciar(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            sincronizar_agora(&app).await;
            tokio::select! {
                _ = sinal().notified() => {}
                _ = tokio::time::sleep(INTERVALO) => {}
            }
        }
    });
}

fn agora_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

async fn sincronizar_agora(app: &AppHandle) {
    let Some(token) = app.state::<SessionState>().snapshot().token else { return };
    let Some(uid) = pendentes::uid_do_token(&token) else { return };
    let agora = agora_ms();
    for run in ranking_local::pendentes(app, &uid) {
        if run.proxima_tentativa > agora {
            continue;
        }
        let payload = SincronizarRunPayload {
            id_local: &run.run_id,
            offline: run.offline,
            jogo_id: &run.jogo_id,
            modo: run.modo.as_deref(),
            jogada_em_ms: run.quando as i64,
            score_bruto: run.score,
            vidas_perdidas: run.vidas_perdidas,
            continues_usados: run.continues,
            zerou: run.zerou,
            rota: run.rota.as_deref(),
            bombas_usadas: run.bombas,
            nave: run.nave.as_deref(),
            sobrevivencia_ms: run.sobrevivencia_ms,
            estagio: run.estagio,
        };
        match backend::sincronizar_run(&token, &payload).await {
            Ok(resposta) => {
                log::info!("sincronizar: run {} ({}, placar {}) chegou ao servidor; online: {}", run.run_id, run.jogo_id, run.score, resposta.online);
                ranking_local::marcar_sincronizada(app, &run.jogo_id, &run.run_id, resposta.online);
                pendentes::remover(app, &run.run_id);
                let _ = app.emit(
                    "run://sincronizada",
                    RunSincronizada {
                        jogo_id: run.jogo_id.clone(),
                        run_id: run.run_id.clone(),
                        score: run.score,
                        online: resposta.online,
                        position: resposta.posicao,
                        offline: run.offline,
                    },
                );
            }
            Err(FalhaServidor::Indisponivel(erro)) => {
                log::info!("sincronizar: servidor indisponível, tento mais tarde ({erro})");
                return;
            }
            Err(FalhaServidor::Recusado(erro)) => {
                log::warn!("sincronizar: run {} recusada pelo servidor: {erro}", run.run_id);
                ranking_local::adiar(app, &run.jogo_id, &run.run_id, &erro);
            }
        }
    }
}
