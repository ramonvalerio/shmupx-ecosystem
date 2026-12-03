use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tauri::utils::config::{AppDirectoriesOverride, AppDirectoryOverrides};
use tauri::{AppHandle, Manager};

pub const ROMS: &str = "roms";
pub const GRAVACOES: &str = "recordings";
pub const DADOS: &str = "user-data";
pub const BINARIOS: &str = "bin";

static RAIZ: OnceLock<PathBuf> = OnceLock::new();

fn descobrir_raiz() -> PathBuf {
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(pasta) = crate::util::appimage().and_then(|a| a.parent().map(Path::to_path_buf)) {
        return pasta;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn raiz() -> &'static Path {
    RAIZ.get_or_init(descobrir_raiz)
}

pub fn roms() -> PathBuf {
    raiz().join(ROMS)
}

pub fn gravacoes() -> PathBuf {
    raiz().join(GRAVACOES)
}

pub fn dados() -> PathBuf {
    raiz().join(DADOS)
}

pub fn cache() -> PathBuf {
    dados().join("cache")
}

pub fn logs() -> PathBuf {
    dados().join("logs")
}

pub fn recursos(app: &AppHandle) -> Option<PathBuf> {
    app.path().resource_dir().ok().map(|r| r.join(BINARIOS))
}

fn gravavel(pasta: &Path) -> bool {
    if std::fs::create_dir_all(pasta).is_err() {
        return false;
    }
    let teste = pasta.join(".shmupx-teste");
    let ok = std::fs::write(&teste, b"ok").is_ok();
    let _ = std::fs::remove_file(teste);
    ok
}

pub fn preparar() -> Result<(), PathBuf> {
    let dados = dados();
    if !gravavel(&dados) {
        return Err(dados);
    }
    for pasta in [roms(), gravacoes()] {
        std::fs::create_dir_all(&pasta).map_err(|_| pasta.clone())?;
    }
    Ok(())
}

pub fn usar_no_tauri<R: tauri::Runtime>(context: &mut tauri::Context<R>) {
    let dados = dados();
    context.config_mut().app.app_directories_override = Some(AppDirectoriesOverride::Directories(AppDirectoryOverrides {
        config: Some(dados.clone()),
        data: Some(dados.clone()),
        local_data: Some(dados.join("webview")),
        cache: Some(cache()),
        log: Some(logs()),
    }));
}
