//! ShmupX Client — backend Rust (Tauri v2).
//!
//! Domínios (ver docs/adr/001-arquitetura-monorepo-ddd.md):
//! - `steam`   : detecção de processos/jogos Steam em execução.
//! - `capture` : controle do FFmpeg e timer seguro da run.
//! - `input`   : hotkeys globais de joystick/controle em segundo plano.

pub mod analysis;
pub mod auth;
pub mod bandeja;
pub mod capture;
pub mod chat;
pub mod inicio;
pub mod interface;
pub mod live;
pub mod net;
pub mod pastas;
pub mod session;
pub mod steam;
mod util;
pub mod voice;


#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn run() {
    // O que impediria a janela de abrir vira mensagem para o jogador (e o motivo, um arquivo no log).
    inicio::vigiar_panics();
    if let Err(pasta) = pastas::preparar() {
        inicio::pasta_sem_escrita(&pasta);
        return;
    }
    if !inicio::garantir_webview2() {
        return;
    }
    let mut context = tauri::generate_context!();
    pastas::usar_no_tauri(&mut context);
    // A interface baixada (sem instalador) entra no lugar da embutida, na mesma origem.
    interface::instalar(&mut context);
    let builder = tauri::Builder::default();
    // Um Client só: abrir o ShmupX de novo (atalho, menu Iniciar) traz a janela que está na bandeja.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| bandeja::mostrar(app)));
    let app = builder
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(capture::RunState::default())
        .manage(capture::AnalysisQueue::default())
        .manage(session::SessionState::default())
        .manage(live::LiveState::default())
        .manage(steam::controles::CapturaState::default())
        .invoke_handler(tauri::generate_handler![
            app_version,
            bandeja::bandeja_idioma,
            interface::interface_aplicar,
            interface::interface_confirmar,
            interface::interface_versao,
            capture::commands::iniciar_corrida_safe,
            capture::commands::finalizar_corrida_manual,
            capture::commands::runs_pendentes,
            capture::commands::reanalisar_run,
            capture::commands::descartar_run_pendente,
            capture::ranking_local::ranking_local,
            capture::destino::gravacoes_destino,
            capture::destino::gravacoes_definir_gravar,
            capture::destino::gravacoes_abrir_pasta,
            steam::commands::inicializar_jogo_steam,
            steam::commands::inicializar_jogo_emulador,
            steam::dupla::dupla_preparar,
            steam::controles::motor_captura_iniciar,
            steam::controles::motor_captura_parar,
            steam::commands::steam_biblioteca,
            steam::commands::emulador_biblioteca,
            steam::commands::emulador_abrir_pasta_roms,
            steam::commands::emulator_choose_roms_folder,
            steam::commands::emulador_monitores,
            steam::commands::emulador_identificar_monitor,
            steam::commands::salvar_cartao_jogador,
            steam::commands::salvar_posicao_jogador,
            steam::commands::imagem_como_data_url,
            steam::commands::emulador_lista_roms,
            steam::commands::emulador_baixar_roms,
            steam::commands::mister_biblioteca,
            steam::commands::mister_usuarios,
            steam::commands::mister_conectar,
            steam::commands::mister_jogos_do_jogador,
            steam::commands::mister_iniciar,
            steam::commands::mister_alcance,
            steam::commands::registrar_falha,
            steam::commands::mister_parar,
            steam::commands::mister_atualizar_agente,
            steam::commands::mister_sincronizar_menu,
            steam::trailer::steam_trailer,
            steam::commands::mister_procurar,
            steam::treino::treino_parar,
            steam::commands::emulator_show_message,
            steam::commands::emulator_spin_coin,
            steam::overlay::engine_running_match,
            steam::overlay::engine_apply_controls,
            steam::overlay::engine_apply_display,
            steam::overlay::engine_set_spectators,
            steam::overlay::engine_chat_message,
            steam::overlay::engine_chat_voice,
            steam::overlay::engine_chat_note,
            steam::overlay::engine_chat_labels,
            voice::voice_message,
            steam::transmissao::transmissao_assistir,
            steam::transmissao::transmissao_parar_assistir,
            steam::transmissao::transmissao_ativas,
            steam::replay::replay_list,
            steam::replay::replay_watch,
            session::commands::definir_token_autenticacao,
            session::commands::limpar_token_autenticacao,
            session::notificacoes::notificacoes_listar,
            session::eventos::eventos_listar,
            session::eventos::evento_participar,
            session::eventos::evento_abrir_pagina,
            session::notificacoes::notificacoes_obter,
            session::notificacoes::notificacoes_marcar_todas,
            session::notificacoes::notificacoes_preferencia_email,
            session::notificacoes::versao_situacao,
            session::mister::mister_enviar_token,
            session::perfil::perfil_obter,
            session::perfil::perfil_nick_disponivel,
            session::perfil::perfil_trocar_nick,
            session::perfil::perfil_pedir_nick,
            session::perfil::perfil_avatar,
            session::perfil::site_abrir,
            auth::commands::login_google_desktop,
            live::commands::youtube_conexao,
            live::commands::youtube_conectar,
            live::commands::youtube_desconectar,
            live::commands::live_estado,
            live::commands::live_espectadores,
            live::commands::live_iniciar,
            live::commands::live_encerrar,
            live::commands::live_abrir,
            chat::chat_abrir_link,
        ])
        // Fechar a janela principal deixa o ShmupX na bandeja; Sair, no menu do ícone, fecha o app.
        .on_window_event(bandeja::ao_evento_da_janela)
        .setup(|app| {
            // Log do sistema (arquivo na pasta de logs do app): os detalhes técnicos das falhas ficam
            // aqui, e a interface mostra ao jogador só o que ele pode fazer. Na versão instalada, só
            // avisos e erros.
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(if cfg!(debug_assertions) { log::LevelFilter::Info } else { log::LevelFilter::Warn })
                    // The broadcast logs a few lines per match (started, watched, ended, why it stopped):
                    // kept in the installed version, where a failure must leave its one line.
                    .level_for("shmupx_client_lib::steam::transmissao", log::LevelFilter::Info)
                    .build(),
            )?;
            // Window title carries the installed version (tauri.conf.json), e.g. "SHMUPX CLIENT v0.1.36".
            {
                use tauri::Manager;
                if let Some(window) = app.get_webview_window("main") {
                    let title = format!("SHMUPX CLIENT v{}", app.package_info().version);
                    if let Err(e) = window.set_title(&title) {
                        log::warn!("failed to set the window title: {e}");
                    }
                }
            }
            // Treino em dupla: os eventos do motor (`SHMUPX_NETPLAY`) vão para a interface.
            steam::dupla::registrar_app(app.handle());
            // Overlay of the running game: the plugin's chat, voice button and F1 reach the interface.
            steam::overlay::register_app(app.handle());
            // Transmissão da partida: os eventos do motor de quem assiste (`SHMUPX_BROADCAST`) vão para a interface.
            steam::transmissao::registrar_app(app.handle());
            steam::emulador::vigiar_roms(app.handle().clone());
            // Interface nova publicada para esta versão: entra agora (se já baixada) e é procurada.
            interface::iniciar(app.handle());

            let recursos = pastas::recursos(app.handle());
            capture::ffmpeg::usar_empacotado(recursos.clone());
            live::ytdlp::usar_empacotado(recursos);
            // Runs do ranking local que ainda não chegaram ao servidor (jogadas offline ou com o envio
            // falhando): vão para o ranking online quando ele responder.
            capture::sincronizar::iniciar(app.handle().clone());
            // Sem o ícone (falha do sistema), fechar a janela fecha o app, como antes.
            if let Err(e) = bandeja::criar(app.handle()) {
                log::warn!("ícone da bandeja indisponível: {e}");
            }

            inicio::abriu();
            Ok(())
        })
        .build(context);
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            inicio::falha_ao_abrir(&format!("falha ao montar o app: {e}"));
            return;
        }
    };
    app.run(|app, event| {
            // O motor escondido da tela de controles não pode sobrar depois do app fechar.
            if let tauri::RunEvent::Exit = event {
                steam::controles::encerrar(app);
            }
        });
}
