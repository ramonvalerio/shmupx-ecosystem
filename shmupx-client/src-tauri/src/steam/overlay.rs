//! What the interface shows and changes over a running game of the ShmupX Emulator (engine plugin
//! `overlay.lua`): controls and monitor changed while playing, the spectator count of a ranked match
//! and the online co-op chat. Commands go through the engine's standard input; the plugin's
//! requests (F1, a chat message, the voice button, a new screen mode or monitor) reach the interface as `engine://overlay`.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::controles::{ControleMapeado, live_controls, preparar_ctrlr};
use super::emulador::Motor;

/// Longest chat line the plugin shows (the interface cuts earlier).
const MAX_TEXT_CHARS: usize = 200;

#[derive(Debug, Clone)]
struct RunningGame {
    match_id: u32,
    netplay: bool,
    /// The controls come from the controller plugged into the MiSTer: this PC's mapping is not used.
    mister_controls: bool,
    /// On a monitor of this PC at its own resolution: it can move and change screen mode while
    /// running. A CRT mode or the MiSTer TV takes effect on the next game.
    live_display: bool,
    data_dir: PathBuf,
}

fn current() -> &'static Mutex<Option<RunningGame>> {
    static CURRENT: OnceLock<Mutex<Option<RunningGame>>> = OnceLock::new();
    CURRENT.get_or_init(Default::default)
}

static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn register_app(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

/// Match `match_id` opened with the settings of `engine`.
pub fn game_launched(match_id: u32, engine: &Motor) {
    *crate::util::travar(current()) = Some(RunningGame {
        match_id,
        netplay: engine.dupla.is_some(),
        mister_controls: engine.video.controle_do_mister(),
        live_display: engine.video.mister().is_none() && engine.video.resolution == "native",
        data_dir: engine.dados.clone(),
    });
}

/// The game the player has open now.
fn running_game() -> Option<RunningGame> {
    let game = crate::util::travar(current()).clone()?;
    (super::sessao_motor::partida_atual(game.match_id) == Some(true)).then_some(game)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningMatch {
    pid: u32,
    netplay: bool,
    live_controls: bool,
    live_display: bool,
}

#[tauri::command]
pub fn engine_running_match() -> Option<RunningMatch> {
    running_game().map(|g| RunningMatch { pid: g.match_id, netplay: g.netplay, live_controls: !g.mister_controls, live_display: g.live_display })
}

/// The mapping changed while a game is open: it applies now. `false`: no game, or one whose controls
/// do not come from this PC.
#[tauri::command]
pub fn engine_apply_controls(controls: Vec<ControleMapeado>) -> bool {
    let Some(game) = running_game().filter(|g| !g.mister_controls) else { return false };
    // the next game opened in the same engine reads the file
    if let Err(e) = preparar_ctrlr(&game.data_dir, &controls, game.netplay) {
        log::warn!("overlay: {e}");
    }
    let mut fields = vec!["controls".to_string()];
    fields.extend(live_controls(&controls, game.netplay));
    super::sessao_motor::send_fields(game.match_id, &fields)
}

/// The monitor or screen mode changed while a game is open. `false`: no game, or one on a CRT or
/// MiSTer monitor, which only changes on the next game.
#[tauri::command]
pub fn engine_apply_display(monitor: String, windowed: bool) -> bool {
    let Some(game) = running_game().filter(|g| g.live_display) else { return false };
    if !monitor.is_empty() && !super::emulador::monitor_valido(&monitor) {
        return false;
    }
    let mode = if windowed { "window" } else { "fullscreen" };
    super::sessao_motor::send_fields(game.match_id, &["display".to_string(), format!("monitor={monitor}"), format!("mode={mode}")])
}

/// How many people are watching ranked match `pid`, shown over the player's game.
#[tauri::command]
pub fn engine_set_spectators(pid: u32, count: u32) -> bool {
    super::sessao_motor::send_fields(pid, &["viewers".to_string(), count.to_string()])
}

fn line_of(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

#[tauri::command]
pub fn engine_chat_message(pid: u32, own: bool, name: String, text: String) -> bool {
    let side = if own { "own" } else { "partner" };
    super::sessao_motor::send_fields(pid, &["chat".to_string(), side.to_string(), line_of(&name), line_of(&text)])
}

/// The microphone is open for `seconds` (0: closed).
#[tauri::command]
pub fn engine_chat_voice(pid: u32, seconds: u32) -> bool {
    super::sessao_motor::send_fields(pid, &["chat_voice".to_string(), seconds.min(60).to_string()])
}

#[tauri::command]
pub fn engine_chat_note(pid: u32, text: String) -> bool {
    super::sessao_motor::send_fields(pid, &["chat_note".to_string(), line_of(&text)])
}

/// Player-facing texts of the chat, in the Client's language.
#[tauri::command]
pub fn engine_chat_labels(pid: u32, hint: String, listening: String) -> bool {
    super::sessao_motor::send_fields(pid, &["chat_labels".to_string(), line_of(&hint), line_of(&listening)])
}

#[derive(Clone, Serialize)]
struct OverlayEvent {
    pid: u32,
    kind: String,
    text: Option<String>,
}

/// Events of the plugin that belong to the overlay; they are not telemetry of the match.
pub fn is_overlay_event(kind: &str) -> bool {
    matches!(kind, "chat" | "voice" | "open_settings" | "display")
}

/// Forwards an overlay event of match `match_id` (a `SHMUPX {...}` line) to the interface.
pub fn forward(match_id: u32, line: &str) {
    let Some(event) = line.strip_prefix("SHMUPX ").and_then(|json| serde_json::from_str::<serde_json::Value>(json.trim()).ok()) else { return };
    let Some(kind) = event["ev"].as_str().filter(|k| is_overlay_event(k)) else { return };
    // only a game on a modern PC monitor changes the screen settings: never a CRT or the MiSTer TV
    if kind == "display" && !running_game().is_some_and(|g| g.match_id == match_id && g.live_display) {
        return;
    }
    let Some(app) = APP.get() else { return };
    if kind == "open_settings" {
        bring_client_to_front(app);
    }
    let _ = app.emit("engine://overlay", OverlayEvent { pid: match_id, kind: kind.to_string(), text: event["text"].as_str().map(line_of) });
}

/// The player pressed F1 in the game: the Client comes above it. Windows only lets the foreground
/// application hand over the focus, so the thread borrows the game's input queue for the call.
fn bring_client_to_front(app: &AppHandle) {
    let handle = app.clone();
    let result = app.run_on_main_thread(move || {
        crate::bandeja::mostrar(&handle);
        #[cfg(windows)]
        {
            use tauri::Manager;
            use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
            use windows::Win32::UI::WindowsAndMessaging::{BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow};
            let Some(hwnd) = handle.get_webview_window("main").and_then(|w| w.hwnd().ok()) else { return };
            let hwnd = windows::Win32::Foundation::HWND(hwnd.0 as _);
            // SAFETY: plain window calls on the main thread; the input queues are detached again.
            unsafe {
                let foreground = GetWindowThreadProcessId(GetForegroundWindow(), None);
                let own = GetCurrentThreadId();
                let attached = foreground != 0 && foreground != own && AttachThreadInput(own, foreground, true).as_bool();
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                if attached {
                    let _ = AttachThreadInput(own, foreground, false);
                }
            }
        }
    });
    if let Err(e) = result {
        log::warn!("overlay: could not bring the Client to the front: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_overlay_events_are_taken_from_the_telemetry() {
        assert!(is_overlay_event("chat") && is_overlay_event("voice") && is_overlay_event("open_settings") && is_overlay_event("display"));
        assert!(!is_overlay_event("result") && !is_overlay_event("start"));
    }
}
