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

use super::ranking_local::{self, Sincronizacao};
use super::pendentes;
use crate::net::backend::{self, FalhaServidor, ResultadoRun, SincronizarRunPayload};
use crate::session::SessionState;

/// De quanto em quanto tempo conferir se há runs pendentes (sem pendentes, nenhuma chamada sai).
const INTERVALO: Duration = Duration::from_secs(120);

fn sinal() -> &'static Notify {
    static SINAL: OnceLock<Notify> = OnceLock::new();
    SINAL.get_or_init(Notify::new)
}

/// Pede uma rodada já (run nova pendente, login).
pub fn acordar() {
    sinal().notify_one();
}

/// Uma run pendente chegou ao ranking online (a tela marca a run como enviada).
#[derive(Debug, Clone, Serialize)]
struct RunSincronizada {
    run_id: String,
    online: bool,
    position: Option<usize>,
}

/// Começa o laço de sincronização (uma vez, no início do Client).
pub fn iniciar(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            sincronizar_agora(&app).await;
            crate::steam::replay::send_pending(&app).await;
            tokio::select! {
                _ = sinal().notified() => {}
                _ = tokio::time::sleep(INTERVALO) => {}
            }
        }
    });
}

async fn sincronizar_agora(app: &AppHandle) {
    let Some(token) = app.state::<SessionState>().snapshot().token else { return };
    let Some(uid) = pendentes::uid_do_token(&token) else { return };
    let Ok(lista) = tauri::async_runtime::spawn_blocking(move || ranking_local::pendentes(&uid)).await else { return };
    let agora = crate::live::agora_ms();
    let mut resultados = Vec::new();
    for run in lista.iter().filter(|r| r.proxima_tentativa <= agora) {
        let payload = SincronizarRunPayload {
            id_local: &run.run_id,
            offline: run.offline,
            jogo_id: &run.jogo_id,
            modo: run.modo.as_deref(),
            platform: run.platform.as_deref(),
            jogada_em_ms: run.quando as i64,
            resultado: ResultadoRun {
                score_bruto: run.score,
                vidas_perdidas: run.vidas_perdidas,
                continues_usados: run.continues,
                zerou: Some(run.zerou),
                rota: run.rota.as_deref(),
                bombas_usadas: run.bombas,
                nave: run.nave.as_deref(),
                sobrevivencia_ms: run.sobrevivencia_ms,
                estagio: run.estagio,
            },
        };
        match backend::sincronizar_run(&token, &payload).await {
            Ok(resposta) => {
                log::info!("sincronizar: run {} ({}, placar {}) chegou ao servidor; online: {}", run.run_id, run.jogo_id, run.score, resposta.online);
                if resposta.online {
                    crate::steam::replay::publish(app, &run.run_id);
                }
                let _ = app.emit("run://sincronizada", RunSincronizada { run_id: run.run_id.clone(), online: resposta.online, position: resposta.posicao });
                resultados.push((run.run_id.clone(), Sincronizacao::Feita { online: resposta.online }));
            }
            Err(FalhaServidor::Indisponivel(erro)) => {
                log::info!("sincronizar: servidor indisponível, tento mais tarde ({erro})");
                break;
            }
            Err(FalhaServidor::Recusado(erro)) => {
                log::warn!("sincronizar: run {} recusada pelo servidor: {erro}", run.run_id);
                resultados.push((run.run_id.clone(), Sincronizacao::Adiada { erro }));
            }
        }
    }
    if resultados.is_empty() {
        return;
    }
    // Uma gravação para a rodada toda; a run paga com vídeo sai também de "Não enviada".
    let pagas: Vec<String> = resultados
        .iter()
        .filter(|(id, r)| matches!(r, Sincronizacao::Feita { .. }) && lista.iter().any(|run| &run.run_id == id && !run.offline))
        .map(|(id, _)| id.clone())
        .collect();
    let escritor = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        ranking_local::aplicar_sincronizacao(&escritor, resultados);
        for id in pagas {
            pendentes::remover(&id);
        }
    })
    .await;
}
