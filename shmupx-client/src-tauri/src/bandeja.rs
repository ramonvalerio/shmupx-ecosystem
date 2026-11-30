//! Ícone do ShmupX na bandeja do sistema (área de notificação, ao lado do relógio).
//!
//! Fechar a janela principal só a esconde: o Client continua aberto (salas, gravação, live) e volta
//! pelo ícone. Clique no ícone abre a janela; o botão direito mostra o menu Abrir ShmupX / Sair,
//! no idioma escolhido no Client. Sair é o que fecha o app de verdade.

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Window, WindowEvent, Wry};

const JANELA: &str = "main";
const ABRIR: &str = "bandeja-abrir";
const SAIR: &str = "bandeja-sair";

/// Itens do menu do ícone, para trocar o texto quando o jogador troca o idioma.
pub struct Bandeja {
    abrir: MenuItem<Wry>,
    sair: MenuItem<Wry>,
}

/// Textos do menu: inglês para `en`, português para o resto (o padrão do Client).
fn textos(idioma: &str) -> (&'static str, &'static str) {
    if idioma.trim().to_ascii_lowercase().starts_with("en") {
        ("Open ShmupX", "Exit")
    } else {
        ("Abrir ShmupX", "Sair")
    }
}

/// Cria o ícone da bandeja. Sem ele (falha do sistema), fechar a janela fecha o app, como antes.
pub fn criar(app: &AppHandle) -> tauri::Result<()> {
    // Até a interface informar o idioma escolhido, o do Client por padrão.
    let (abrir_texto, sair_texto) = textos("pt-BR");
    let abrir = MenuItem::with_id(app, ABRIR, abrir_texto, true, None::<&str>)?;
    let sair = MenuItem::with_id(app, SAIR, sair_texto, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&abrir, &sair])?;
    let mut icone = TrayIconBuilder::with_id("shmupx")
        .tooltip("ShmupX")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, evento| match evento.id().as_ref() {
            ABRIR => mostrar(app),
            SAIR => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|icone, evento| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = evento {
                mostrar(icone.app_handle());
            }
        });
    if let Some(imagem) = app.default_window_icon() {
        icone = icone.icon(imagem.clone());
    }
    icone.build(app)?;
    app.manage(Bandeja { abrir, sair });
    Ok(())
}

/// Traz a janela principal de volta: da bandeja, minimizada ou atrás de outras janelas.
pub fn mostrar(app: &AppHandle) {
    if let Some(janela) = app.get_webview_window(JANELA) {
        let _ = janela.show();
        let _ = janela.unminimize();
        let _ = janela.set_focus();
    }
}

/// Fechar a janela principal a esconde na bandeja (só com o ícone criado; sem ele, fecha o app).
pub fn ao_evento_da_janela(janela: &Window, evento: &WindowEvent) {
    if janela.label() != JANELA || janela.app_handle().try_state::<Bandeja>().is_none() {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = evento {
        api.prevent_close();
        let _ = janela.hide();
    }
}

/// Idioma escolhido no Client (`pt-BR`, `en`): o menu do ícone acompanha.
#[tauri::command]
pub fn bandeja_idioma(app: AppHandle, idioma: String) {
    let Some(bandeja) = app.try_state::<Bandeja>() else { return };
    let (abrir, sair) = textos(&idioma);
    let _ = bandeja.abrir.set_text(abrir);
    let _ = bandeja.sair.set_text(sair);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_no_idioma_do_client() {
        assert_eq!(textos("pt-BR"), ("Abrir ShmupX", "Sair"));
        assert_eq!(textos("en"), ("Open ShmupX", "Exit"));
        assert_eq!(textos("EN-us"), ("Open ShmupX", "Exit"));
        assert_eq!(textos(""), ("Abrir ShmupX", "Sair"));
    }
}
