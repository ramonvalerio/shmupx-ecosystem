//! Bounded context `steam`: descobre qual jogo Steam está rodando.
//! Ver TASKS.md (seção Steam) para a implementação pendente.

pub mod appinfo;
pub mod biblioteca;
pub mod commands;
pub mod controles;
pub mod detector;
pub mod dupla;
pub mod emulador;
pub mod groovy;
pub mod mister;
pub mod mister_ssh;
pub mod monitor;
pub mod overlay;
pub mod replay;
pub mod roms_auto;
pub mod sessao_motor;
pub mod telemetria;
pub mod treino;
pub mod trailer;
pub mod transmissao;
pub mod tv_janela;
pub mod tv_mister;

pub use commands::inicializar_jogo_steam;
pub use detector::is_steam_running;
