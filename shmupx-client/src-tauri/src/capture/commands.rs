use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::analysis;
use crate::net::backend;
use crate::session::SessionState;

use super::ffmpeg;
use super::pendentes::{self, RunPendente};
use super::state::{AnalysisQueue, RunHandle, RunState};

#[derive(Debug, Clone, Serialize)]
struct RunExpiredPayload {
    jogo_id: String,
    pid: u32,
}

/// Inicia uma corrida. Grava a janela do jogo só quando precisa:
/// - jogo validado pelo vídeo: grava sempre, para a validação; sem "Gravar gameplays", o vídeo é
///   apagado depois que a run é enviada;
/// - "Gravar gameplays" marcado (Configurações › Armazenamento): grava toda run e o vídeo fica;
/// - live: o vídeo fica no YouTube, nunca na pasta (só o temporário da validação, se precisar);
/// - jogo do ShmupX Emulator validado pela memória (`rom` em `jogos-pela-memoria.json`), sem a
///   opção: não grava; a telemetria do motor decide a run.
///
/// Com a gravação confirmada (se houver), debita a ficha no backend (`POST /api/runs/start`) e usa a
/// `max_duration_segundos` devolvida para o timer seguro. Uma gravação que não inicia não custa ficha.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn iniciar_corrida_safe(
    app: AppHandle,
    state: State<'_, RunState>,
    session: State<'_, SessionState>,
    live: State<'_, crate::live::LiveState>,
    jogo_id: String,
    // Processo do jogo (evento `steam://game-launched`) e app_id: ao fechar o jogo, a gravação para.
    jogo_pid: Option<u32>,
    steam_app_id: Option<u32>,
    // Modo escolhido no Play Ranked (`highscore`, `1cc`, `caravan`): vai para a gameplay.
    modo: Option<String>,
    // Evento em que a partida vale (o jogador se inscreveu): o backend confere e grava o `eventId`.
    evento: Option<String>,
    // ROM aberto no ShmupX Emulator (`emulator://game-launched`): decide se a run vale pela memória.
    rom: Option<String>,
) -> Result<InicioDaRun, String> {
    // Uma live no ar só transmite a run ranked do jogo dela (Play Ranked com live): a run sai
    // ligada à live, para o destaque do top 3. Live de outro jogo barra a run.
    let live_broadcast = live.broadcast_para_run(&jogo_id)?;
    let pela_memoria = steam_app_id.is_none()
        && jogo_pid.is_some()
        && rom.as_deref().is_some_and(crate::steam::telemetria::rom_pela_memoria);
    let manter_video = super::destino::gravar_gameplays() && live_broadcast.is_none();
    let gravar = !pela_memoria || manter_video;
    if gravar && !ffmpeg::is_ffmpeg_available() {
        return Err("FFmpeg não encontrado: reinstale o ShmupX Client".into());
    }

    let mut guard = state
        .0
        .try_lock()
        .map_err(|_| "aguarde o processamento da corrida anterior".to_string())?;
    if guard.is_some() {
        return Err("já existe uma corrida em andamento".into());
    }

    let token = session.snapshot().token.ok_or_else(|| {
        "sem sessão: entre com sua conta Google antes de iniciar uma run".to_string()
    })?;

    let (gravacao, video_path, pid) = match jogo_pid.filter(|_| !gravar) {
        Some(jogo_pid) => {
            log::info!("run de {jogo_id} pela memória ({}): sem gravação", rom.as_deref().unwrap_or_default());
            (None, None, jogo_pid)
        }
        None => {
            // Pasta `recordings`, ao lado do Client. Cada run preserva seu vídeo mesmo se outra começar durante a análise. O nome é local (a
            // gravação começa antes de o backend devolver o id da run).
            let data_dir = super::destino::pasta_das_gravacoes()?;
            let carimbo = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or_default();
            let output_path = data_dir.join(format!("shmupx_run_{carimbo}.mp4"));
            let gravacao = match super::gravacao::iniciar_do_jogo(&output_path, jogo_pid, steam_app_id).await {
                Ok(g) => g,
                Err(erro) => {
                    let _ = std::fs::remove_file(&output_path);
                    return Err(erro);
                }
            };
            let Some(pid) = gravacao.pid() else {
                let _ = gravacao.cortar().await;
                let _ = std::fs::remove_file(&output_path);
                return Err("a gravação parou logo depois de começar".into());
            };
            (Some(gravacao), Some(output_path), pid)
        }
    };

    // Débito de ficha + abertura da "ficha ativa" no backend com a gravação já confirmada. Se o
    // backend recusar (sem saldo, jogo não publicado, token inválido), a gravação é descartada.
    let mut offline = false;
    let inicio = match backend::iniciar_run(&token, &jogo_id, modo.as_deref(), live_broadcast.as_deref(), evento.as_deref(), platform_of(steam_app_id)).await {
        Ok(inicio) => inicio,
        // Servidor fora do ar (ou sem internet) num jogo validado pela memória: a partida vale
        // assim mesmo. O placar vem do motor, fica no ranking local e vai para o ranking online
        // quando o servidor voltar (`capture::sincronizar`, que cobra a ficha nessa hora). Live e
        // evento dependem do servidor: sem ele, não começam.
        Err(backend::FalhaServidor::Indisponivel(e)) if pela_memoria && live_broadcast.is_none() && evento.is_none() => {
            log::warn!("run de {jogo_id} offline: o servidor não respondeu ao início ({e})");
            offline = true;
            let sufixo = crate::auth::oauth::aleatorio_base64(16).unwrap_or_else(|_| crate::live::agora_ms().to_string());
            backend::IniciarRunResponse {
                run_id: format!("offline-{sufixo}"),
                server_started_at: String::new(),
                max_duration_segundos: DURACAO_OFFLINE_SEGUNDOS,
                caravan_segundos: None,
            }
        }
        Err(e) => {
            if let Some(gravacao) = gravacao {
                let _ = gravacao.cortar().await;
            }
            if let Some(video) = &video_path {
                let _ = std::fs::remove_file(video);
                let _ = std::fs::remove_file(super::gravacao::caminho_do_log(video));
            }
            return Err(format!("backend recusou iniciar a run: {e}"));
        }
    };
    let run_id = inicio.run_id.clone();
    if live_broadcast.is_some() {
        live.vincular_run(&app, &jogo_id, &run_id);
    }

    *guard = Some(RunHandle {
        gravacao,
        pid,
        jogo_id: jogo_id.clone(),
        run_id: inicio.run_id,
        token: token.clone(),
        video_path,
        manter_video,
        jogo_pid,
        steam_app_id,
        modo: modo.clone(),
        offline,
    });
    drop(guard);

    // `max_duration_segundos` negativo é impossível vindo de um backend correto, mas `as u64`
    // em um `i32` negativo faria um número gigante — `.max(0)` evita essa armadilha.
    let limite = std::time::Duration::from_secs(inicio.max_duration_segundos.max(0) as u64);
    if let Some(jogo_pid) = jogo_pid {
        spawn_game_watcher(app.clone(), state.0.clone(), jogo_id.clone(), run_id.clone(), jogo_pid, steam_app_id);
    }
    // Caravan na Steam: o jogo fecha no tempo do Caravan, como o PARAR JOGO, e o placar feito até
    // ali vale. No ShmupX Emulator o tempo é do motor (contador, pausa e resultado), que avisa o
    // Client; aqui não há timer.
    if let Some(segundos) = inicio.caravan_segundos.filter(|s| *s > 0).filter(|_| steam_app_id.is_some()) {
        log::info!("run {run_id}: Caravan de {segundos}s");
        spawn_caravan_timer(app.clone(), state.0.clone(), run_id.clone(), std::time::Duration::from_secs(segundos as u64));
    }
    spawn_safe_timer(app, state.0.clone(), jogo_id, run_id, limite);

    Ok(InicioDaRun { pid, offline })
}

/// Where a ranked run is played on this PC (a MiSTer run is opened by the MiSTer's own agent).
fn platform_of(steam_app_id: Option<u32>) -> &'static str {
    if steam_app_id.is_some() {
        "steam"
    } else {
        "emulator"
    }
}

/// A run começou: o processo que a identifica na interface e se ela começou sem o servidor (a sala
/// avisa que o placar fica no PC até ele voltar).
#[derive(Debug, Clone, Serialize)]
pub struct InicioDaRun {
    pid: u32,
    offline: bool,
}

/// Fecha a gravação da run (se houver) com o vídeo completo.
async fn parar_gravacao(handle: &mut RunHandle) {
    let Some(gravacao) = handle.gravacao.take() else { return };
    if let Err(error) = gravacao.parar().await {
        log::warn!("capture: falha ao encerrar a gravação da run {}: {error}", handle.run_id);
    }
}

/// Fecha o jogo da run como o X da janela (o ShmupX Engine sai normalmente e a telemetria registra
/// o fim da partida); se não fechar em `PRAZO_PARA_FECHAR`, encerra o processo. Aberto por um
/// launcher que já fechou: fecha o processo que roda da pasta do jogo.
async fn fechar_o_jogo(jogo_pid: Option<u32>, steam_app_id: Option<u32>) {
    let Some(jogo_pid) = jogo_pid else { return };
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let alvo = if crate::steam::detector::processo_vivo(jogo_pid) {
            Some(jogo_pid)
        } else {
            steam_app_id
                .and_then(crate::steam::biblioteca::pasta_do_jogo)
                .and_then(|pasta| crate::steam::detector::processo_na_pasta(&pasta))
        };
        if let Some(pid) = alvo {
            log::info!("fechando o jogo {pid}");
            crate::steam::detector::fechar_jogo(pid, PRAZO_PARA_FECHAR);
        }
    })
    .await;
}

/// Tempo do Caravan: quando acaba, fecha o jogo e encerra a run como o PARAR JOGO (a análise tira o
/// placar feito até ali). A run que já acabou por outro caminho (PARAR JOGO, o jogo fechado, o
/// limite da ficha) não é tocada.
fn spawn_caravan_timer(app: AppHandle, run_state: std::sync::Arc<tokio::sync::Mutex<Option<RunHandle>>>, run_id: String, tempo: std::time::Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(tempo).await;
        let mut guard = run_state.lock().await;
        if guard.as_ref().is_none_or(|handle| handle.run_id != run_id) {
            return;
        }
        let Some(mut handle) = guard.take() else { return };
        log::info!("Caravan: o tempo da run {run_id} acabou, fechando o jogo");
        fechar_o_jogo(handle.jogo_pid, handle.steam_app_id).await;
        parar_gravacao(&mut handle).await;
        drop(guard);
        let _ = app.emit("run://caravan-fim", GameClosedPayload { jogo_id: handle.jogo_id.clone(), pid: handle.pid });
        encerrar_e_enfileirar(&app, handle).await;
    });
}

/// O motor pausou o jogo e mostrou o resultado (game over ou fim do tempo do Caravan): a partida já
/// foi colhida, então a run se encerra (a análise e o envio seguem) e a janela do jogo continua
/// aberta com o resultado, para o jogador fechar à mão. Devolve `false` se a run ainda não existe.
pub async fn encerrar_run_pelo_resultado(app: &AppHandle, jogo_pid: u32) -> bool {
    let state = app.state::<RunState>();
    let mut guard = state.0.lock().await;
    if guard.as_ref().is_none_or(|handle| handle.jogo_pid != Some(jogo_pid)) {
        return false;
    }
    let Some(mut handle) = guard.take() else { return false };
    drop(guard);
    log::info!("o motor mostrou o resultado: encerrando a run {} sem fechar a janela", handle.run_id);
    parar_gravacao(&mut handle).await;
    encerrar_e_enfileirar(app, handle).await;
    true
}

/// O jogo da run foi trocado por outro no mesmo ShmupX Emulator (mesma janela): a run termina como
/// se o jogo tivesse fechado, já, sem esperar a vigia, para a run do jogo novo poder começar.
pub async fn encerrar_run_do_jogo_trocado(app: &AppHandle, jogo_pid: u32) {
    let state = app.state::<RunState>();
    let mut guard = state.0.lock().await;
    if guard.as_ref().is_none_or(|handle| handle.jogo_pid != Some(jogo_pid)) {
        return;
    }
    let Some(mut handle) = guard.take() else { return };
    drop(guard);
    log::info!("o jogo foi trocado no ShmupX Emulator: encerrando a run {}", handle.run_id);
    let _ = app.emit("run://game-closed", GameClosedPayload { jogo_id: handle.jogo_id.clone(), pid: handle.pid });
    parar_gravacao(&mut handle).await;
    encerrar_e_enfileirar(app, handle).await;
}

/// Quanto o jogo tem para fechar sozinho no PARAR JOGO antes de o processo ser encerrado.
const PRAZO_PARA_FECHAR: std::time::Duration = std::time::Duration::from_secs(5);

/// PARAR JOGO de uma run: fecha o jogo (como o X da janela, para o ShmupX Engine registrar o fim
/// da partida), para a gravação, avisa o backend do fim da gameplay e põe a análise na fila.
/// Retorna logo depois: o jogador pode iniciar outra run enquanto esta é analisada.
#[tauri::command]
pub async fn finalizar_corrida_manual(
    app: AppHandle,
    state: State<'_, RunState>,
) -> Result<(), String> {
    let mut guard = state
        .0
        .try_lock()
        .map_err(|_| "aguarde a parada da corrida anterior".to_string())?;
    // Tirar a run do estado antes de fechar o jogo: o vigia do processo vê que ela acabou e não
    // a encerra de novo.
    let mut handle = guard
        .take()
        .ok_or("nenhuma corrida em andamento".to_string())?;
    fechar_o_jogo(handle.jogo_pid, handle.steam_app_id).await;
    parar_gravacao(&mut handle).await;
    // Com a gravação fechada, a próxima run já pode começar.
    drop(guard);
    encerrar_e_enfileirar(&app, handle).await;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
struct RunAnalysisPayload {
    jogo_id: String,
    pid: u32,
    /// Id da run no servidor, quando já existe (análise e envio; "Analisar de novo").
    run_id: Option<String>,
    status: String,
    message: Option<String>,
    /// Placar enviado (`submitted`).
    score: Option<i64>,
    /// Posição da run no ranking do jogo (`submitted`, quando é o melhor placar do jogador).
    position: Option<usize>,
    /// Pódio (top 3 do Hi-Score) do jogo já com esta run (`submitted`): a sala reordena se mudou.
    podium: Option<Vec<backend::LugarNoPodio>>,
    podium_at: Option<String>,
    /// `submitted`: a run ficou no ranking online (é o recorde do jogador); senão, só no local.
    online: Option<bool>,
}

/// Tempo da ficha numa run offline (o padrão do servidor; o motor fecha o Caravan sozinho).
const DURACAO_OFFLINE_SEGUNDOS: i32 = 3600;

fn emit_analysis(app: &AppHandle, jogo_id: &str, pid: u32, status: &str, message: Option<String>) {
    emit_run(app, jogo_id, pid, None, status, message, None);
}

fn emit_run(app: &AppHandle, jogo_id: &str, pid: u32, run_id: Option<&str>, status: &str, message: Option<String>, score: Option<i64>) {
    let _ = app.emit(
        "run://analysis",
        RunAnalysisPayload {
            jogo_id: jogo_id.to_string(),
            pid,
            run_id: run_id.map(str::to_string),
            status: status.into(),
            message,
            score,
            position: None,
            podium: None,
            podium_at: None,
            online: None,
        },
    );
}

/// Placar de uma run (o que vai para o servidor e para o ranking local).
struct Placar {
    score: i64,
    vidas_perdidas: i32,
    continues: i32,
    /// Só pela memória (o vídeo não sabe se o jogo foi zerado).
    zerou: Option<bool>,
    rota: Option<String>,
    bombas_usadas: Option<i32>,
    nave: Option<String>,
    sobrevivencia_ms: Option<i32>,
    estagio: Option<i32>,
}

impl Placar {
    fn resultado(&self) -> backend::ResultadoRun<'_> {
        backend::ResultadoRun {
            score_bruto: self.score,
            vidas_perdidas: self.vidas_perdidas,
            continues_usados: self.continues,
            zerou: self.zerou,
            rota: self.rota.as_deref(),
            bombas_usadas: self.bombas_usadas,
            nave: self.nave.as_deref(),
            sobrevivencia_ms: self.sobrevivencia_ms,
            estagio: self.estagio,
        }
    }
}

/// A linha do ranking local de uma run.
fn entrada_local(job: &AnaliseJob, placar: &Placar, online: bool, pendente: bool) -> super::ranking_local::EntradaLocal {
    super::ranking_local::EntradaLocal {
        run_id: job.run_id.clone(),
        jogo_id: job.jogo_id.clone(),
        uid: pendentes::uid_do_token(&job.token),
        score: placar.score,
        vidas_perdidas: placar.vidas_perdidas,
        continues: placar.continues,
        zerou: placar.zerou.unwrap_or(false),
        rota: placar.rota.clone(),
        bombas: placar.bombas_usadas,
        nave: placar.nave.clone(),
        sobrevivencia_ms: placar.sobrevivencia_ms,
        estagio: placar.estagio,
        modo: job.modo.clone(),
        platform: job.platform.map(str::to_string),
        quando: crate::live::agora_ms(),
        online,
        pendente,
        offline: job.offline,
        ..Default::default()
    }
}

/// Run com placar que não chegou ao servidor: entra no ranking local mesmo assim. Servidor fora do ar
/// (ou run offline): fica pendente, e a sincronização a leva ao ranking online quando ele voltar.
/// Recusada pelo servidor: fica só no ranking local (tentar de novo não adiantaria).
fn registrar_sem_envio(app: &AppHandle, job: &AnaliseJob, placar: &Placar, falha: &backend::FalhaServidor) {
    let pendente = matches!(falha, backend::FalhaServidor::Indisponivel(_));
    super::ranking_local::registrar(app, entrada_local(job, placar, false, pendente));
    if pendente {
        super::sincronizar::acordar();
    }
}

/// Resultado aceito: guarda a run no ranking local, avisa a interface (placar, posição, pódio e se
/// ficou no ranking online) e decide a live da run: no top 3, vai para o canal oficial da ShmupX.
fn run_enviada(app: &AppHandle, job: &AnaliseJob, placar: Placar, resposta: backend::SubmeterRunResponse) {
    pendentes::remover(&job.run_id);
    super::ranking_local::registrar(app, entrada_local(job, &placar, resposta.online, false));
    if resposta.online {
        crate::steam::replay::publish(app, &job.run_id);
    }
    // Vídeo só para a validação ("Gravar gameplays" desmarcado ou live): sai depois do envio.
    if !job.manter_video {
        if let Some(video) = &job.video_path {
            apagar_video(video);
        }
    }
    let _ = app.emit(
        "run://analysis",
        RunAnalysisPayload {
            jogo_id: job.jogo_id.clone(),
            pid: job.pid,
            run_id: Some(job.run_id.clone()),
            status: "submitted".into(),
            message: None,
            score: Some(placar.score),
            position: resposta.posicao,
            podium: Some(resposta.podio),
            podium_at: resposta.podio_atualizado_em,
            online: Some(resposta.online),
        },
    );
    match resposta.destaque {
        Some(destaque) => crate::live::destaque::enviar(app, &job.jogo_id, &job.run_id, destaque),
        None => crate::live::destaque::descartar(app, &job.run_id),
    }
}

/// O que a análise precisa depois que a captura terminou (sem o processo do FFmpeg).
struct AnaliseJob {
    pid: u32,
    jogo_id: String,
    run_id: String,
    token: String,
    /// `None`: run pela memória, sem vídeo.
    video_path: Option<PathBuf>,
    /// O vídeo fica na pasta ("Gravar gameplays" marcado, fora da live); senão, sai depois do envio.
    manter_video: bool,
    jogo_pid: Option<u32>,
    /// Modo escolhido no Play Ranked (vai para o ranking local).
    modo: Option<String>,
    /// Começou com o servidor fora do ar (`RunHandle::offline`).
    offline: bool,
    /// `steam` or `emulator`; unknown when analysing an older recording again.
    platform: Option<&'static str>,
}

/// O ID token do Firebase vale ~1 h: uma análise longa na fila envia com o token atual da sessão.
fn token_atual(app: &AppHandle, guardado: &str) -> String {
    app.state::<SessionState>()
        .snapshot()
        .token
        .unwrap_or_else(|| guardado.to_string())
}

/// Registra no servidor o fim da gameplay e agenda a análise. Se o servidor disser que a
/// gameplay passou do tempo da ficha, não há o que analisar; uma falha de rede não impede a
/// análise (o envio ainda cabe na janela da gameplay).
async fn encerrar_e_enfileirar(app: &AppHandle, handle: RunHandle) {
    // Ranked com live: a live termina junto com a run.
    app.state::<crate::live::LiveState>().run_terminou(&handle.run_id);
    let job = AnaliseJob {
        pid: handle.pid,
        jogo_id: handle.jogo_id,
        run_id: handle.run_id,
        token: handle.token,
        video_path: handle.video_path,
        manter_video: handle.manter_video,
        jogo_pid: handle.jogo_pid,
        modo: handle.modo,
        offline: handle.offline,
        platform: Some(platform_of(handle.steam_app_id)),
    };
    // Run offline: não existe no servidor ainda, então não há o que encerrar lá.
    if !job.offline {
        match backend::encerrar_run(&token_atual(app, &job.token), &job.run_id).await {
            Ok(()) => {}
            Err(backend::FalhaEncerramento::Expirada(erro)) => {
                log::warn!("capture: run {} recusada no encerramento: {erro}", job.run_id);
                let mensagem = match &job.video_path {
                    Some(video) if !job.manter_video => {
                        apagar_video(video);
                        format!("a run foi encerrada pelo servidor: {erro}")
                    }
                    Some(_) => format!("vídeo preservado; a run foi encerrada pelo servidor: {erro}"),
                    None => format!("a run foi encerrada pelo servidor: {erro}"),
                };
                emit_analysis(app, &job.jogo_id, job.pid, "failed", Some(mensagem));
                return;
            }
            Err(backend::FalhaEncerramento::Outro(erro)) => {
                log::warn!("capture: aviso de encerramento da run {} falhou: {erro}", job.run_id);
            }
        }
    }
    emit_run(app, &job.jogo_id, job.pid, Some(&job.run_id), "analyzing", None, None);
    let app = app.clone();
    tauri::async_runtime::spawn(async move { analisar_e_enviar(&app, job).await });
}

/// Espera a vez na fila, analisa o vídeo e envia o resultado. Sem prazo para a análise: o limite
/// de tempo é da gameplay, já registrado no encerramento.
async fn analisar_e_enviar(app: &AppHandle, job: AnaliseJob) {
    // Jogo validado pela memória (ShmupX Engine, ex.: Aero Fighters 2): o placar vem da telemetria
    // do motor, exato, sem analisar o vídeo. Partida que a telemetria mostra não valer (fora do
    // modo ranking, velocidade alterada) não é enviada nem pode ser analisada de novo pelo vídeo.
    let memoria = match job.jogo_pid {
        Some(pid) => crate::steam::telemetria::tomar(pid, std::time::Duration::from_secs(5)).await,
        None => None,
    };
    let pela_memoria = match memoria.as_ref().map(crate::steam::telemetria::resultado) {
        Some(Ok(Some(resultado))) => Some(resultado),
        Some(Err(motivo)) => {
            log::warn!("capture: run {} recusada pela telemetria: {motivo}", job.run_id);
            emit_run(app, &job.jogo_id, job.pid, Some(&job.run_id), "failed", Some(format!("a run não vale para o ranking: {motivo}")), None);
            return;
        }
        _ => None,
    };
    if let Some(resultado) = pela_memoria {
        log::info!(
            "capture: run {} pela memória: placar {}, vidas perdidas {}, nave {:?}, {}{}",
            job.run_id,
            resultado.placar,
            resultado.vidas_perdidas,
            resultado.nave,
            if resultado.game_over { "game over" } else { "encerrada antes do game over" },
            if resultado.zerou { ", zerou" } else { "" }
        );
        let placar = Placar { score: resultado.placar, vidas_perdidas: resultado.vidas_perdidas, continues: 0, zerou: Some(resultado.zerou), rota: resultado.rota.clone(), bombas_usadas: resultado.bombas_usadas, nave: resultado.nave.clone(), sobrevivencia_ms: resultado.sobrevivencia_ms, estagio: resultado.estagio };
        // A run contou (a tela de resultado apareceu): primeiro entra no ranking local, pendente (a fila
        // de publicação), e só então vai ao servidor. Se o Client fechar no meio do envio, ela não se
        // perde: a sincronização a publica depois. O servidor só põe no ranking online se for o recorde.
        super::ranking_local::registrar(app, entrada_local(&job, &placar, false, true));
        // The match's controls recording is the proof of the run and what others watch.
        if let Some(match_id) = job.jogo_pid {
            crate::steam::replay::keep(match_id, &job.run_id).await;
        }
        // Offline: a run ainda não existe no servidor; a sincronização leva o placar quando ele voltar.
        let envio = if job.offline {
            Err(backend::FalhaServidor::Indisponivel("a run começou com o servidor fora do ar".into()))
        } else {
            backend::submeter_run(&token_atual(app, &job.token), &job.run_id, &job.jogo_id, placar.resultado()).await
        };
        match envio {
            Ok(resposta) => run_enviada(app, &job, placar, resposta),
            Err(falha) => {
                log::warn!("capture: run {} (memória) não enviada: {falha}", job.run_id);
                registrar_sem_envio(app, &job, &placar, &falha);
                let (status, mensagem) = match falha {
                    backend::FalhaServidor::Indisponivel(_) => ("saved_local", None),
                    backend::FalhaServidor::Recusado(e) => ("failed", Some(format!("a run ficou só no ranking local: {e}"))),
                };
                emit_run(app, &job.jogo_id, job.pid, Some(&job.run_id), status, mensagem, Some(placar.score));
            }
        }
        return;
    }

    // Run pela memória (sem vídeo) cuja telemetria não chegou: não há o que analisar.
    let Some(video_path) = job.video_path.clone() else {
        log::warn!("capture: run {} sem telemetria do motor e sem vídeo", job.run_id);
        emit_run(app, &job.jogo_id, job.pid, Some(&job.run_id), "failed", Some("não foi possível ler o resultado da partida no ShmupX Emulator".into()), None);
        return;
    };
    let fila = app.state::<AnalysisQueue>().0.clone();
    let _vez = fila.lock().await;
    // Falha da análise: não há placar, então a run fica só como "Não enviada" (com o vídeo).
    // Falha do envio: o placar já foi lido, então a run também entra no ranking local.
    let erro = match analysis::analisar_run(app, &video_path, &job.jogo_id).await {
        Err(erro) => erro,
        Ok(result) => {
            let placar = Placar { score: result.score_bruto, vidas_perdidas: result.vidas_perdidas, continues: result.continues_usados, zerou: None, rota: None, bombas_usadas: None, nave: None, sobrevivencia_ms: None, estagio: None };
            match backend::submeter_run(&token_atual(app, &job.token), &job.run_id, &job.jogo_id, placar.resultado()).await {
                Ok(resposta) => return run_enviada(app, &job, placar, resposta),
                Err(falha) => {
                    registrar_sem_envio(app, &job, &placar, &falha);
                    format!("vídeo preservado; falha ao enviar resultado: {falha}")
                }
            }
        }
    };
    log::warn!("capture: run {} não enviada: {erro}", job.run_id);
    // O vídeo fica: o jogador pode analisar de novo (Ranking da sala › Analisar de novo).
    pendentes::guardar(RunPendente {
        run_id: job.run_id.clone(),
        jogo_id: job.jogo_id.clone(),
        uid: pendentes::uid_do_token(&job.token),
        iniciada_em: pendentes::inicio_pelo_video(&video_path),
        encerrada_em: pendentes::fim_pelo_video(&video_path),
        video_path,
        temporario: !job.manter_video,
        erro: erro.clone(),
    });
    emit_run(app, &job.jogo_id, job.pid, Some(&job.run_id), "failed", Some(erro), None);
}

/// Runs "Não enviada" da conta (`uid`, ou a da sessão) com o vídeo ainda no disco.
#[tauri::command]
pub fn runs_pendentes(app: AppHandle, uid: Option<String>) -> Vec<RunPendente> {
    let uid = uid.or_else(|| app.state::<SessionState>().snapshot().token.as_deref().and_then(pendentes::uid_do_token));
    pendentes::listar(uid.as_deref())
}

/// Analisa de novo o vídeo de uma run "Não enviada" e envia o resultado. Entra na mesma fila
/// das análises; o andamento chega pelo evento `run://analysis` com o `run_id`.
#[tauri::command]
pub fn reanalisar_run(app: AppHandle, run_id: String) -> Result<(), String> {
    let run = pendentes::buscar(&run_id).ok_or("run não encontrada entre as não enviadas")?;
    if !run.video_path.is_file() {
        return Err("o vídeo desta run não está mais no disco".into());
    }
    let token = app
        .state::<SessionState>()
        .snapshot()
        .token
        .ok_or("sem sessão: entre com sua conta Google")?;
    let job = AnaliseJob { pid: 0, jogo_id: run.jogo_id, run_id: run.run_id, token, video_path: Some(run.video_path), manter_video: !run.temporario, jogo_pid: None, modo: None, offline: false, platform: None };
    emit_run(&app, &job.jogo_id, job.pid, Some(&job.run_id), "analyzing", None, None);
    tauri::async_runtime::spawn(async move { analisar_e_enviar(&app, job).await });
    Ok(())
}

/// Apaga o vídeo de uma run e o log do FFmpeg ao lado dele.
fn apagar_video(video: &std::path::Path) {
    let _ = std::fs::remove_file(video);
    let _ = std::fs::remove_file(super::gravacao::caminho_do_log(video));
}

/// Tira a run da lista de não enviadas. O vídeo continua na pasta das gravações, a não ser que
/// fosse só para a validação ("Gravar gameplays" desmarcado).
#[tauri::command]
pub fn descartar_run_pendente(app: AppHandle, run_id: String) {
    if let Some(run) = pendentes::buscar(&run_id) {
        pendentes::remover(&run_id);
        if run.temporario {
            apagar_video(&run.video_path);
        }
        emit_run(&app, &run.jogo_id, 0, Some(&run_id), "discarded", None, None);
    }
}

/// Intervalo entre as conferências do processo do jogo.
const VIGIA_JOGO: std::time::Duration = std::time::Duration::from_secs(2);
/// Conferências seguidas sem o jogo antes de parar (evita parar num instante de troca de processo).
const AUSENCIAS_PARA_PARAR: u32 = 2;

#[derive(Debug, Clone, Serialize)]
struct GameClosedPayload {
    jogo_id: String,
    pid: u32,
}

/// Fechou a janela do jogo: para a gravação como o STOP (fecha o vídeo, avisa o backend e põe a
/// análise na fila). Se quem abriu foi um launcher que já fechou, passa a vigiar o processo que
/// estiver rodando da pasta do jogo.
fn spawn_game_watcher(
    app: AppHandle,
    run_state: std::sync::Arc<tokio::sync::Mutex<Option<RunHandle>>>,
    jogo_id: String,
    run_id: String,
    jogo_pid: u32,
    steam_app_id: Option<u32>,
) {
    tokio::spawn(async move {
        let pasta = match steam_app_id {
            Some(app_id) => tauri::async_runtime::spawn_blocking(move || crate::steam::biblioteca::pasta_do_jogo(app_id)).await.ok().flatten(),
            None => None,
        };
        let mut vigiado = jogo_pid;
        let mut ausencias = 0;
        loop {
            tokio::time::sleep(VIGIA_JOGO).await;
            // A run acabou por outro caminho (STOP, limite da ficha): nada a fazer.
            if run_state.lock().await.as_ref().is_none_or(|handle| handle.run_id != run_id) {
                return;
            }
            let (pid, pasta_atual) = (vigiado, pasta.clone());
            let encontrado = tauri::async_runtime::spawn_blocking(move || {
                if crate::steam::detector::processo_vivo(pid) {
                    Some(pid)
                } else {
                    pasta_atual.as_deref().and_then(crate::steam::detector::processo_na_pasta)
                }
            })
            .await
            .ok()
            .flatten();
            match encontrado {
                Some(pid) => {
                    vigiado = pid;
                    ausencias = 0;
                }
                None => {
                    ausencias += 1;
                    if ausencias >= AUSENCIAS_PARA_PARAR {
                        break;
                    }
                }
            }
        }

        let mut guard = run_state.lock().await;
        if guard.as_ref().is_none_or(|handle| handle.run_id != run_id) {
            return;
        }
        let Some(mut handle) = guard.take() else { return };
        drop(guard);
        log::info!("o jogo fechou: encerrando a run {run_id}");
        let _ = app.emit("run://game-closed", GameClosedPayload { jogo_id, pid: handle.pid });
        parar_gravacao(&mut handle).await;
        encerrar_e_enfileirar(&app, handle).await;
    });
}

/// O timer pertence a uma run específica, não apenas ao jogo (pode haver outra run depois).
fn spawn_safe_timer(
    app: AppHandle,
    run_state: std::sync::Arc<tokio::sync::Mutex<Option<RunHandle>>>,
    jogo_id: String,
    run_id: String,
    limit: std::time::Duration,
) {
    tokio::spawn(async move {
        tokio::time::sleep(limit).await;
        let mut guard = run_state.lock().await;
        if guard.as_ref().is_none_or(|handle| handle.run_id != run_id) {
            return;
        }
        if let Some(mut handle) = guard.take() {
            drop(guard);
            if let Some(gravacao) = handle.gravacao.take() {
                if let Err(error) = gravacao.cortar().await {
                    log::warn!("capture: falha ao cortar a gravação da run {}: {error}", handle.run_id);
                }
            }
            let _ = app.emit(
                "run://expired",
                RunExpiredPayload {
                    jogo_id,
                    pid: handle.pid,
                },
            );
            encerrar_e_enfileirar(&app, handle).await;
        }
    });
}
