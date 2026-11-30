//! Ranking local: toda run válida com placar fica neste PC, por conta (`ranking-local.json`, nos dados
//! do app), esteja o servidor no ar ou não. O servidor guarda só o recorde de cada jogador (o ranking
//! online); o histórico das runs fica aqui. Esta tabela não entra em nenhuma comparação: o recorde
//! online é sempre a run atual contra o que está no banco, então apagar ou mexer neste arquivo não
//! muda o ranking online.
//!
//! Run que ainda não chegou ao servidor (jogada com ele fora do ar, ou com o envio falhando) fica aqui
//! marcada `pendente`; `capture::sincronizar` a envia quando o servidor voltar.
//!
//! O arquivo fica nos dados do app (`%APPDATA%\com.shmupx.client`): atualizar ou reinstalar o Client
//! não mexe nele, e desinstalar só o apaga se o jogador marcar "Remover todos os dados" (instalador).
//! A escrita é atômica (arquivo temporário + troca) com a versão anterior em `.bak`; um arquivo
//! ilegível é guardado à parte (`.corrompido-<ms>`) e nunca sobrescrito.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

/// A tabela mudou (a tela recarrega).
pub const EVENTO: &str = "ranking-local://mudou";
/// Runs guardadas por conta (as mais antigas saem primeiro; as pendentes nunca).
const MAXIMO_POR_CONTA: usize = 5000;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EntradaLocal {
    pub run_id: String,
    pub jogo_id: String,
    /// Conta do Firebase dona da run: outra conta no mesmo PC não vê.
    pub uid: Option<String>,
    pub score: i64,
    pub vidas_perdidas: i32,
    pub continues: i32,
    /// O jogador zerou o jogo.
    #[serde(default)]
    pub zerou: bool,
    /// Rota percorrida (letras maiúsculas seguidas) e bombas usadas, nos jogos em que o motor lê.
    #[serde(default)]
    pub rota: Option<String>,
    #[serde(default)]
    pub bombas: Option<i32>,
    /// Nave/personagem escolhido e, no Caravan, o tempo vivido em ms.
    #[serde(default)]
    pub nave: Option<String>,
    #[serde(default)]
    pub sobrevivencia_ms: Option<i32>,
    /// Fase mais longe alcançada.
    #[serde(default)]
    pub estagio: Option<i32>,
    /// `highscore`, `caravan-sprint`...; `None` nas runs sem modo escolhido.
    #[serde(default)]
    pub modo: Option<String>,
    /// Quando a partida terminou (ms desde a época Unix).
    pub quando: u64,
    /// A run ficou no ranking online (era o recorde do jogador quando foi enviada).
    #[serde(default)]
    pub online: bool,
    /// A run ainda não foi aceita pelo servidor (sem internet, backend fora ou envio com erro). Fica
    /// no ranking local mesmo assim; quando a sincronização der certo, a mesma `run_id` é atualizada.
    #[serde(default)]
    pub pendente: bool,
    /// Jogada com o servidor fora do ar: a ficha é cobrada quando a run sincroniza.
    #[serde(default)]
    pub offline: bool,
    /// Sincronizações que falharam e quando tentar de novo (ms), para não insistir sem parar.
    #[serde(default)]
    pub tentativas: u32,
    #[serde(default)]
    pub proxima_tentativa: u64,
    /// Último motivo de recusa do servidor (ex.: sem fichas), para mostrar ao jogador.
    #[serde(default)]
    pub erro_sincronizacao: Option<String>,
}

static ARQUIVO: Mutex<()> = Mutex::new(());

fn caminho(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|pasta| pasta.join("ranking-local.json"))
}

fn com_sufixo(arquivo: &Path, sufixo: &str) -> PathBuf {
    let mut nome = arquivo.file_name().unwrap_or_default().to_os_string();
    nome.push(sufixo);
    arquivo.with_file_name(nome)
}

fn agora_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `Ok(None)`: o arquivo não existe. `Err`: existe mas não dá para ler (corrompido).
fn ler_arquivo(arquivo: &Path) -> Result<Option<Vec<EntradaLocal>>, String> {
    match std::fs::read(arquivo) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Lê a tabela. Arquivo ilegível: vai para `.corrompido-<ms>` (nunca é sobrescrito) e a leitura
/// segue pela cópia `.bak`, a versão boa anterior.
fn ler_de(arquivo: &Path) -> Vec<EntradaLocal> {
    match ler_arquivo(arquivo) {
        Ok(lista) => return lista.unwrap_or_default(),
        Err(e) => {
            let guardado = com_sufixo(arquivo, &format!(".corrompido-{}", agora_ms()));
            log::error!("ranking local: {} ilegível ({e}); guardado em {}", arquivo.display(), guardado.display());
            if let Err(e) = std::fs::rename(arquivo, &guardado) {
                log::error!("ranking local: não deu para guardar o arquivo ilegível: {e}");
            }
        }
    }
    match ler_arquivo(&com_sufixo(arquivo, ".bak")) {
        Ok(lista) => lista.unwrap_or_default(),
        Err(e) => {
            log::error!("ranking local: a cópia .bak também está ilegível ({e})");
            Vec::new()
        }
    }
}

/// Grava de forma atômica: escreve num temporário, guarda a versão atual em `.bak` e troca.
fn gravar_em(arquivo: &Path, lista: &[EntradaLocal]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(pasta) = arquivo.parent() {
        std::fs::create_dir_all(pasta)?;
    }
    let bytes = serde_json::to_vec(lista).map_err(std::io::Error::other)?;
    let temporario = com_sufixo(arquivo, ".tmp");
    {
        let mut f = std::fs::File::create(&temporario)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    if arquivo.exists() && ler_arquivo(arquivo).is_ok() {
        let _ = std::fs::copy(arquivo, com_sufixo(arquivo, ".bak"));
    }
    std::fs::rename(&temporario, arquivo)
}

/// Acrescenta (ou atualiza, pelo `run_id`) a run e mantém no máximo [`MAXIMO_POR_CONTA`] por conta
/// (as pendentes não saem: ainda não chegaram ao servidor).
fn acrescentar(lista: &mut Vec<EntradaLocal>, entrada: EntradaLocal) {
    lista.retain(|e| e.run_id != entrada.run_id);
    let uid = entrada.uid.clone();
    lista.push(entrada);
    let mut da_conta: Vec<(u64, String)> = lista.iter().filter(|e| e.uid == uid && !e.pendente).map(|e| (e.quando, e.run_id.clone())).collect();
    if da_conta.len() > MAXIMO_POR_CONTA {
        da_conta.sort();
        let sobra = da_conta.len() - MAXIMO_POR_CONTA;
        let sair: std::collections::HashSet<String> = da_conta.into_iter().take(sobra).map(|(_, id)| id).collect();
        lista.retain(|e| !sair.contains(&e.run_id));
    }
}

/// Lê, muda e grava a tabela com a trava; avisa a tela do jogo que mudou.
fn alterar(app: &AppHandle, jogo: &str, mudar: impl FnOnce(&mut Vec<EntradaLocal>) -> bool) {
    let _trava = ARQUIVO.lock().unwrap_or_else(|p| p.into_inner());
    let Some(arquivo) = caminho(app) else { return };
    let mut lista = ler_de(&arquivo);
    if !mudar(&mut lista) {
        return;
    }
    if let Err(e) = gravar_em(&arquivo, &lista) {
        log::error!("ranking local: não foi possível salvar: {e}");
        return;
    }
    let _ = app.emit(EVENTO, jogo.to_string());
}

/// Guarda uma run (aceita pelo servidor ou pendente) no ranking local e avisa a tela.
pub fn registrar(app: &AppHandle, entrada: EntradaLocal) {
    let jogo = entrada.jogo_id.clone();
    alterar(app, &jogo, |lista| {
        acrescentar(lista, entrada);
        true
    });
}

/// Runs da conta que ainda não chegaram ao servidor, do maior placar para o menor.
pub fn pendentes(app: &AppHandle, uid: &str) -> Vec<EntradaLocal> {
    let _trava = ARQUIVO.lock().unwrap_or_else(|p| p.into_inner());
    let Some(arquivo) = caminho(app) else { return Vec::new() };
    let mut lista: Vec<EntradaLocal> = ler_de(&arquivo).into_iter().filter(|e| e.pendente && e.uid.as_deref() == Some(uid)).collect();
    lista.sort_by(|a, b| b.score.cmp(&a.score).then(a.quando.cmp(&b.quando)));
    lista
}

/// A run chegou ao servidor: deixa de ser pendente.
pub fn marcar_sincronizada(app: &AppHandle, jogo: &str, run_id: &str, online: bool) {
    alterar(app, jogo, |lista| {
        let Some(e) = lista.iter_mut().find(|e| e.run_id == run_id) else { return false };
        e.pendente = false;
        e.online = online;
        e.erro_sincronizacao = None;
        true
    });
}

/// O servidor recusou a run: tenta de novo mais tarde, cada vez mais espaçado (até 1 hora).
pub fn adiar(app: &AppHandle, jogo: &str, run_id: &str, erro: &str) {
    alterar(app, jogo, |lista| {
        let Some(e) = lista.iter_mut().find(|e| e.run_id == run_id) else { return false };
        e.tentativas = e.tentativas.saturating_add(1);
        let espera_s = 60u64.saturating_mul(1u64 << e.tentativas.min(6)).min(3600);
        e.proxima_tentativa = agora_ms() + espera_s * 1000;
        e.erro_sincronizacao = Some(erro.chars().take(300).collect());
        true
    });
}

/// Ranking local de um jogo, da conta `uid`: do maior placar para o menor (no empate, a mais antiga).
#[tauri::command]
pub fn ranking_local(app: AppHandle, uid: Option<String>, jogo_id: String) -> Vec<EntradaLocal> {
    let _trava = ARQUIVO.lock().unwrap_or_else(|p| p.into_inner());
    let Some(arquivo) = caminho(&app) else { return Vec::new() };
    let mut lista: Vec<EntradaLocal> = ler_de(&arquivo).into_iter().filter(|e| e.jogo_id == jogo_id && (uid.is_none() || e.uid == uid)).collect();
    lista.sort_by(|a, b| b.score.cmp(&a.score).then(a.quando.cmp(&b.quando)));
    lista
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(run: &str, uid: &str, quando: u64) -> EntradaLocal {
        EntradaLocal { run_id: run.into(), jogo_id: "aero".into(), uid: Some(uid.into()), score: 10, quando, ..Default::default() }
    }

    fn pasta_de_teste(nome: &str) -> PathBuf {
        let pasta = std::env::temp_dir().join(format!("shmupx-ranking-{}-{nome}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pasta);
        std::fs::create_dir_all(&pasta).unwrap();
        pasta
    }

    #[test]
    fn mesma_run_nao_repete() {
        let mut lista = vec![e("r1", "ana", 1)];
        let mut de_novo = e("r1", "ana", 2);
        de_novo.online = true;
        acrescentar(&mut lista, de_novo);
        assert_eq!(lista.len(), 1);
        assert!(lista[0].online);
    }

    #[test]
    fn json_antigo_sem_campos_novos_ainda_le() {
        let json = r#"[{"run_id":"r","jogo_id":"aero","uid":"ana","score":5,"vidas_perdidas":1,"continues":0,"quando":3}]"#;
        let lista: Vec<EntradaLocal> = serde_json::from_str(json).unwrap();
        assert_eq!(lista[0].modo, None);
        assert!(!lista[0].online && !lista[0].pendente && !lista[0].offline);
    }

    #[test]
    fn grava_e_le_de_volta_com_bak_da_versao_anterior() {
        let arquivo = pasta_de_teste("grava").join("ranking-local.json");
        gravar_em(&arquivo, &[e("r1", "ana", 1)]).unwrap();
        gravar_em(&arquivo, &[e("r1", "ana", 1), e("r2", "ana", 2)]).unwrap();
        assert_eq!(ler_de(&arquivo).len(), 2);
        assert_eq!(ler_arquivo(&com_sufixo(&arquivo, ".bak")).unwrap().unwrap().len(), 1);
        assert!(!com_sufixo(&arquivo, ".tmp").exists());
    }

    #[test]
    fn arquivo_corrompido_nao_apaga_o_historico() {
        let pasta = pasta_de_teste("corrompido");
        let arquivo = pasta.join("ranking-local.json");
        gravar_em(&arquivo, &[e("r1", "ana", 1)]).unwrap();
        gravar_em(&arquivo, &[e("r1", "ana", 1), e("r2", "ana", 2)]).unwrap();
        std::fs::write(&arquivo, b"{lixo").unwrap();
        // Lê pela cópia .bak e guarda o ilegível à parte.
        assert_eq!(ler_de(&arquivo).len(), 1);
        let guardados = std::fs::read_dir(&pasta).unwrap().filter_map(|f| f.ok()).filter(|f| f.file_name().to_string_lossy().contains(".corrompido-")).count();
        assert_eq!(guardados, 1);
    }

    #[test]
    fn pendente_nao_sai_pelo_limite() {
        let mut lista: Vec<EntradaLocal> = Vec::new();
        let mut pendente = e("pend", "ana", 0);
        pendente.pendente = true;
        acrescentar(&mut lista, pendente);
        for i in 1..=(MAXIMO_POR_CONTA as u64 + 1) {
            acrescentar(&mut lista, e(&format!("r{i}"), "ana", i));
        }
        assert!(lista.iter().any(|x| x.run_id == "pend"));
    }
}
