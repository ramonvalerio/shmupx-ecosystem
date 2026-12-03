//! Gravação das gameplays (Configurações › Armazenamento). Os vídeos ficam na pasta `recordings`,
//! ao lado do Client.
//!
//! "Gravar gameplays" vem desmarcado: sem ele, nada fica gravado (os jogos validados pelo vídeo
//! gravam só para a validação e o vídeo é apagado depois; a live fica no YouTube). Marcado, toda
//! gameplay (Ranked e Treino) é gravada e fica na pasta. A escolha fica em
//! `<pasta de dados>/gravacoes.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
struct Config {
    /// Gravar gameplays (desmarcado por padrão).
    #[serde(default)]
    gravar: bool,
}

#[derive(Serialize)]
pub struct Destino {
    /// "Gravar gameplays" marcado.
    pub gravar: bool,
    /// Pasta onde as próximas runs vão ser gravadas.
    pub pasta: String,
    /// Espaço do disco da pasta (bytes), quando o sistema informa.
    pub disco_livre: Option<u64>,
    pub disco_total: Option<u64>,
    /// Vídeos das gameplays (`shmupx_run_*.mp4`, `shmupx_treino_*.mp4`) já nessa pasta: quantos e
    /// quanto ocupam.
    pub gravacoes: u64,
    pub gravacoes_bytes: u64,
}

/// Disco que contém a pasta: o de ponto de montagem mais longo que é prefixo do caminho.
fn espaco_do_disco(pasta: &Path) -> (Option<u64>, Option<u64>) {
    let caminho = pasta.to_string_lossy().to_lowercase();
    let discos = sysinfo::Disks::new_with_refreshed_list();
    discos
        .list()
        .iter()
        .filter(|d| Path::new(&caminho).starts_with(d.mount_point().to_string_lossy().to_lowercase()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| (Some(d.available_space()), Some(d.total_space())))
        .unwrap_or((None, None))
}

fn gravacoes_na_pasta(pasta: &Path) -> (u64, u64) {
    let Ok(entradas) = std::fs::read_dir(pasta) else { return (0, 0) };
    entradas
        .flatten()
        .filter(|e| {
            let nome = e.file_name().to_string_lossy().into_owned();
            (nome.starts_with("shmupx_run_") || nome.starts_with("shmupx_treino_")) && nome.ends_with(".mp4")
        })
        .filter_map(|e| e.metadata().ok())
        .fold((0, 0), |(qtd, bytes), m| (qtd + 1, bytes + m.len()))
}

fn arquivo() -> PathBuf {
    crate::pastas::dados().join("gravacoes.json")
}

fn ler_config() -> Config {
    std::fs::read(arquivo()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn salvar_config(config: &Config) -> Result<(), String> {
    std::fs::write(arquivo(), serde_json::to_vec(config).map_err(|e| e.to_string())?).map_err(|e| format!("não foi possível salvar a escolha: {e}"))
}

/// "Gravar gameplays" está marcado?
pub fn gravar_gameplays() -> bool {
    ler_config().gravar
}

pub fn atual() -> Destino {
    let pasta = crate::pastas::gravacoes();
    let (disco_livre, disco_total) = espaco_do_disco(&pasta);
    let (gravacoes, gravacoes_bytes) = gravacoes_na_pasta(&pasta);
    Destino { gravar: ler_config().gravar, pasta: pasta.to_string_lossy().into_owned(), disco_livre, disco_total, gravacoes, gravacoes_bytes }
}

/// Pasta onde a próxima run grava o vídeo.
pub fn pasta_das_gravacoes() -> Result<PathBuf, String> {
    let pasta = crate::pastas::gravacoes();
    std::fs::create_dir_all(&pasta).map_err(|e| e.to_string())?;
    Ok(pasta)
}

#[tauri::command]
pub fn gravacoes_destino() -> Destino {
    atual()
}

/// Marca ou desmarca "Gravar gameplays".
#[tauri::command]
pub fn gravacoes_definir_gravar(gravar: bool) -> Result<Destino, String> {
    salvar_config(&Config { gravar })?;
    Ok(atual())
}

/// Abre a pasta das gravações no gerenciador de arquivos.
#[tauri::command]
pub fn gravacoes_abrir_pasta() -> Result<(), String> {
    crate::util::abrir_pasta(&crate::pastas::gravacoes())
}
