//! Ranking local: toda run válida com placar fica neste PC, por conta (`ranking-local.json`, nos dados
//! do app), esteja o servidor no ar ou não. O servidor guarda só o recorde de cada jogador (o ranking
//! online); o histórico das runs fica aqui. Esta tabela não entra em nenhuma comparação: o recorde
//! online é sempre a run atual contra o que está no banco, então apagar ou mexer neste arquivo não
//! muda o ranking online.
//!
//! Run que ainda não chegou ao servidor (jogada com ele fora do ar, ou com o envio falhando) fica aqui
//! marcada `pendente`; `capture::sincronizar` a envia quando o servidor voltar.
//!
//! O arquivo fica em `user-data`, ao lado do Client: atualizar, reinstalar ou desinstalar o Client não
//! mexe nele.
//! A escrita é atômica (arquivo temporário + troca) com a versão anterior em `.bak`; um arquivo
//! ilegível é guardado à parte (`.corrompido-<ms>`) e nunca sobrescrito.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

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
    /// `steam` or `emulator`; unknown for runs of older Clients.
    #[serde(default)]
    pub platform: Option<String>,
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

fn caminho() -> PathBuf {
    crate::pastas::dados().join("ranking-local.json")
}

fn com_sufixo(arquivo: &Path, sufixo: &str) -> PathBuf {
    let mut nome = arquivo.file_name().unwrap_or_default().to_os_string();
    nome.push(sufixo);
    arquivo.with_file_name(nome)
}

enum FalhaDeLeitura {
    Ilegivel(String),
    Io(std::io::Error),
}

/// `Ok(None)`: o arquivo não existe.
fn ler_arquivo(arquivo: &Path) -> Result<Option<Vec<EntradaLocal>>, FalhaDeLeitura> {
    match std::fs::read(arquivo) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| FalhaDeLeitura::Ilegivel(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(FalhaDeLeitura::Io(e)),
    }
}

/// Lê a tabela. Arquivo ilegível: vai para `.corrompido-<ms>` (nunca é sobrescrito) e a leitura
/// segue pela cópia `.bak`, a versão boa anterior. Sem o arquivo (a escrita parou entre as duas
/// trocas de [`gravar_em`]), também vale o `.bak`.
fn ler_de(arquivo: &Path) -> std::io::Result<Vec<EntradaLocal>> {
    match ler_arquivo(arquivo) {
        Ok(Some(lista)) => return Ok(lista),
        Ok(None) => {}
        Err(FalhaDeLeitura::Io(e)) => return Err(e),
        Err(FalhaDeLeitura::Ilegivel(e)) => {
            let guardado = com_sufixo(arquivo, &format!(".corrompido-{}", crate::live::agora_ms()));
            log::error!("ranking local: {} ilegível ({e}); guardado em {}", arquivo.display(), guardado.display());
            if let Err(e) = std::fs::rename(arquivo, &guardado) {
                log::error!("ranking local: não deu para guardar o arquivo ilegível: {e}");
            }
        }
    }
    match ler_arquivo(&com_sufixo(arquivo, ".bak")) {
        Ok(lista) => Ok(lista.unwrap_or_default()),
        Err(FalhaDeLeitura::Io(e)) => Err(e),
        Err(FalhaDeLeitura::Ilegivel(e)) => {
            log::error!("ranking local: a cópia .bak também está ilegível ({e})");
            Ok(Vec::new())
        }
    }
}

/// Grava de forma atômica: escreve num temporário, a versão atual vira o `.bak` e o temporário
/// assume o lugar dela. Quem chama ([`alterar`]) acabou de ler o arquivo: se estivesse ilegível, ele
/// já teria ido para `.corrompido-<ms>`, então o que vira `.bak` é sempre uma versão boa.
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
    if arquivo.exists() {
        std::fs::rename(arquivo, com_sufixo(arquivo, ".bak"))?;
    }
    std::fs::rename(&temporario, arquivo)
}

/// Acrescenta (ou atualiza, pelo `run_id`) a run e mantém no máximo [`MAXIMO_POR_CONTA`] por conta
/// (as pendentes não saem: ainda não chegaram ao servidor).
fn acrescentar(lista: &mut Vec<EntradaLocal>, mut entrada: EntradaLocal) {
    if entrada.platform.is_none() {
        entrada.platform = lista.iter().find(|e| e.run_id == entrada.run_id).and_then(|e| e.platform.clone());
    }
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

/// Lê, muda e grava a tabela com a trava; avisa a tela de cada jogo que mudou (`mudar` devolve os
/// jogos alterados; nenhum, nada é gravado).
fn alterar(app: &AppHandle, mudar: impl FnOnce(&mut Vec<EntradaLocal>) -> Vec<String>) {
    let _trava = crate::util::travar(&ARQUIVO);
    let arquivo = caminho();
    let mut leitura = ler_de(&arquivo);
    for _ in 0..3 {
        if leitura.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        leitura = ler_de(&arquivo);
    }
    let mut lista = match leitura {
        Ok(lista) => lista,
        Err(e) => {
            log::error!("ranking local: não foi possível ler {}: {e}", arquivo.display());
            return;
        }
    };
    let mut jogos = mudar(&mut lista);
    if jogos.is_empty() {
        return;
    }
    if let Err(e) = gravar_em(&arquivo, &lista) {
        log::error!("ranking local: não foi possível salvar: {e}");
        return;
    }
    jogos.sort();
    jogos.dedup();
    for jogo in jogos {
        let _ = app.emit(EVENTO, jogo);
    }
}

/// Runs que passam em `filtro`, do maior placar para o menor (no empate, a mais antiga): a ordem do
/// ranking local e a da sincronização (a que pode virar recorde chega antes).
fn ler_filtrado(filtro: impl Fn(&EntradaLocal) -> bool) -> Vec<EntradaLocal> {
    let _trava = crate::util::travar(&ARQUIVO);
    let arquivo = caminho();
    let mut lista: Vec<EntradaLocal> = match ler_de(&arquivo) {
        Ok(lista) => lista.into_iter().filter(|e| filtro(e)).collect(),
        Err(e) => {
            log::warn!("ranking local: não foi possível ler {}: {e}", arquivo.display());
            return Vec::new();
        }
    };
    lista.sort_by(|a, b| b.score.cmp(&a.score).then(a.quando.cmp(&b.quando)));
    lista
}

/// Guarda uma run (aceita pelo servidor ou pendente) no ranking local e avisa a tela.
pub fn registrar(app: &AppHandle, entrada: EntradaLocal) {
    alterar(app, |lista| {
        let jogo = entrada.jogo_id.clone();
        acrescentar(lista, entrada);
        vec![jogo]
    });
}

/// Runs da conta que ainda não chegaram ao servidor.
pub fn pendentes(uid: &str) -> Vec<EntradaLocal> {
    ler_filtrado(|e| e.pendente && e.uid.as_deref() == Some(uid))
}

/// O que aconteceu com uma run pendente na rodada de sincronização.
pub enum Sincronizacao {
    /// Chegou ao servidor: deixa de ser pendente.
    Feita { online: bool },
    /// O servidor recusou: tenta de novo mais tarde, cada vez mais espaçado (até 1 hora).
    Adiada { erro: String },
}

/// Aplica de uma vez (uma leitura e uma gravação) o resultado de uma rodada de sincronização.
pub fn aplicar_sincronizacao(app: &AppHandle, resultados: Vec<(String, Sincronizacao)>) {
    if resultados.is_empty() {
        return;
    }
    alterar(app, |lista| {
        let mut jogos = Vec::new();
        for (run_id, resultado) in resultados {
            let Some(e) = lista.iter_mut().find(|e| e.run_id == run_id) else { continue };
            match resultado {
                Sincronizacao::Feita { online } => {
                    e.pendente = false;
                    e.online = online;
                    e.erro_sincronizacao = None;
                }
                Sincronizacao::Adiada { erro } => {
                    e.tentativas = e.tentativas.saturating_add(1);
                    let espera_s = 60u64.saturating_mul(1u64 << e.tentativas.min(6)).min(3600);
                    e.proxima_tentativa = crate::live::agora_ms() + espera_s * 1000;
                    e.erro_sincronizacao = Some(erro.chars().take(300).collect());
                }
            }
            jogos.push(e.jogo_id.clone());
        }
        jogos
    });
}

/// Ranking local de um jogo, da conta `uid`: do maior placar para o menor (no empate, a mais antiga).
#[tauri::command]
pub fn ranking_local(uid: Option<String>, jogo_id: String) -> Vec<EntradaLocal> {
    ler_filtrado(|e| e.jogo_id == jogo_id && e.uid == uid)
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
        assert_eq!(ler_de(&arquivo).unwrap().len(), 2);
        assert_eq!(ler_arquivo(&com_sufixo(&arquivo, ".bak")).ok().flatten().unwrap().len(), 1);
        assert!(!com_sufixo(&arquivo, ".tmp").exists());
        // Parou entre as duas trocas (só o .bak ficou): a leitura usa o .bak.
        std::fs::remove_file(&arquivo).unwrap();
        assert_eq!(ler_de(&arquivo).unwrap().len(), 1);
    }

    #[test]
    fn arquivo_corrompido_nao_apaga_o_historico() {
        let pasta = pasta_de_teste("corrompido");
        let arquivo = pasta.join("ranking-local.json");
        gravar_em(&arquivo, &[e("r1", "ana", 1)]).unwrap();
        gravar_em(&arquivo, &[e("r1", "ana", 1), e("r2", "ana", 2)]).unwrap();
        std::fs::write(&arquivo, b"{lixo").unwrap();
        // Lê pela cópia .bak e guarda o ilegível à parte.
        assert_eq!(ler_de(&arquivo).unwrap().len(), 1);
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
