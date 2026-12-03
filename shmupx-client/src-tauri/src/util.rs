use std::sync::{Mutex, MutexGuard};

pub(crate) fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(windows)]
pub(crate) const SEM_JANELA: u32 = 0x0800_0000;
#[cfg(windows)]
pub(crate) const ABAIXO_DO_NORMAL: u32 = 0x0000_4000;

#[cfg(all(unix, not(target_os = "macos")))]
const VARIAVEIS_DO_APPIMAGE: &[&str] = &[
    "APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_DATA_PREFIX", "GTK_THEME", "GSETTINGS_SCHEMA_DIR",
    "GI_TYPELIB_PATH", "GIO_MODULE_DIR", "GTK_EXE_PREFIX", "GTK_PATH", "GTK_IM_MODULE_FILE",
    "GDK_PIXBUF_MODULE_FILE",
];

#[cfg(all(unix, not(target_os = "macos")))]
const LISTAS_DO_APPIMAGE: &[&str] = &["PATH", "LD_LIBRARY_PATH", "XDG_DATA_DIRS"];

#[cfg(all(unix, not(target_os = "macos")))]
fn appdir() -> Option<&'static std::path::Path> {
    static APPDIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    APPDIR
        .get_or_init(|| {
            std::env::var_os("APPDIR")
                .filter(|d| !d.is_empty())
                .map(std::path::PathBuf::from)
                .filter(|d| std::env::current_exe().is_ok_and(|exe| exe.starts_with(d)))
        })
        .as_deref()
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn appimage() -> Option<std::path::PathBuf> {
    appdir()?;
    std::env::var_os("APPIMAGE").filter(|a| !a.is_empty()).map(std::path::PathBuf::from)
}

pub(crate) fn ambiente_do_sistema(comando: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(appdir) = appdir() {
        for nome in VARIAVEIS_DO_APPIMAGE {
            comando.env_remove(nome);
        }
        for nome in LISTAS_DO_APPIMAGE {
            let Some(valor) = std::env::var_os(nome) else { continue };
            if *nome == "XDG_DATA_DIRS" && valor.as_encoded_bytes().ends_with(b":") {
                comando.env_remove(nome);
                continue;
            }
            let limpas: Vec<_> = std::env::split_paths(&valor)
                .filter(|p| !p.as_os_str().is_empty() && !p.starts_with(appdir))
                .collect();
            if limpas.is_empty() {
                comando.env_remove(nome);
            } else if let Ok(junto) = std::env::join_paths(limpas) {
                comando.env(nome, junto);
            }
        }
    }
    comando
}

pub(crate) fn abrir_solto(comando: &mut std::process::Command) -> std::io::Result<()> {
    let filho = ambiente_do_sistema(comando).spawn()?;
    #[cfg(unix)]
    std::thread::spawn(move || {
        let mut filho = filho;
        let _ = filho.wait();
    });
    #[cfg(not(unix))]
    drop(filho);
    Ok(())
}

pub(crate) fn abrir_pasta(pasta: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(pasta).map_err(|e| e.to_string())?;
    #[cfg(target_os = "windows")]
    let programa = "explorer";
    #[cfg(target_os = "macos")]
    let programa = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let programa = "xdg-open";
    abrir_solto(std::process::Command::new(programa).arg(pasta)).map_err(|e| format!("não foi possível abrir a pasta: {e}"))
}
