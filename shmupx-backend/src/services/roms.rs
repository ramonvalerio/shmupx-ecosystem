//! Catálogo de ROMs: `romCatalog/{id}` no Firestore, editado pelo Lab (menu Roms). É o `roms.json`
//! que o Client usa, só que central: o Client baixa a lista ao abrir (`GET /api/client/roms`) e ela
//! passa por cima da lista embutida e do `roms.json` da pasta do jogador. Assim, um jogo novo ou um
//! endereço trocado chega a todos sem pedir ao jogador que atualize o arquivo.
//!
//! O id é o do jogo cadastrado no Lab (ex.: `aero-fighters-2`) ou o de uma BIOS que os jogos exigem
//! (ex.: `neogeo`, `pgm`). Cada entrada tem o endereço do `.zip` (o nome do arquivo é o nome do ROM),
//! as entradas que ela exige (`require`) e, nos jogos de console, o sistema do MAME (`system`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::firestore::valor::{ler_lista_de_textos, ler_texto, lista_de_textos, texto};
use crate::firestore::{Campos, DocumentoComDatas, Firestore};
use crate::services::gameplays::{campos as campos_de, id_valido};

const COLECAO: &str = "romCatalog";
const ENDERECO_MAXIMO: usize = 500;
const EXIGIDOS_MAXIMOS: usize = 5;
const CAMPOS: [&str; 3] = ["download", "require", "system"];

/// Campos que o Lab define. O id vem da rota.
#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RomEntrada {
    /// Endereço `https://…/<rom>.zip`.
    pub download: String,
    /// Entradas que precisam estar baixadas antes (ex.: a BIOS `neogeo`).
    #[serde(default)]
    pub require: Vec<String>,
    /// Jogo de console: o sistema do MAME que abre o cartucho (`snes`, `nes`, `genesis`…). Vazio:
    /// jogo de arcade.
    #[serde(default)]
    pub system: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Rom {
    pub id: String,
    pub download: String,
    pub require: Vec<String>,
    pub system: Option<String>,
    /// Nome do ROM, tirado do endereço (`.../sonicwi2.zip` → `sonicwi2`).
    pub rom: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// Uma entrada no formato do `roms.json` do Client.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EntradaRomsJson {
    pub download: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub require: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

/// Nome curto aceito como nome de arquivo de ROM ou de sistema do MAME (as mesmas regras do Client).
fn nome_valido(nome: &str) -> bool {
    !nome.is_empty() && nome.len() <= 32 && nome.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Nome do ROM pelo endereço: o nome do `.zip`, em minúsculas.
pub fn rom_da_url(url: &str) -> Option<String> {
    let caminho = url.split(['?', '#']).next()?;
    let arquivo = caminho.rsplit('/').next()?.to_ascii_lowercase();
    let rom = arquivo.strip_suffix(".zip")?;
    nome_valido(rom).then(|| rom.to_string())
}

fn validar(id: &str, e: &mut RomEntrada) -> Result<(), AppError> {
    if !id_valido(id) || id.len() > 64 {
        return Err(AppError::bad_request("id inválido: use o id do jogo cadastrado ou o da BIOS (letras minúsculas, números e hífen)"));
    }
    e.download = e.download.trim().to_string();
    if !e.download.starts_with("https://") || e.download.chars().count() > ENDERECO_MAXIMO || e.download.chars().any(char::is_whitespace) {
        return Err(AppError::bad_request("o download precisa ser um endereço https:// (sem espaços)"));
    }
    if rom_da_url(&e.download).is_none() {
        return Err(AppError::bad_request("o download precisa terminar no .zip do ROM, com o nome dele (ex.: https://…/sonicwi2.zip)"));
    }
    let mut exigidos: Vec<String> = e.require.iter().map(|r| r.trim().to_ascii_lowercase()).filter(|r| !r.is_empty()).collect();
    let mut vistos = std::collections::HashSet::new();
    exigidos.retain(|r| vistos.insert(r.clone()));
    if exigidos.len() > EXIGIDOS_MAXIMOS || exigidos.iter().any(|r| !id_valido(r) || r == id) {
        return Err(AppError::bad_request(format!("require inválido: até {EXIGIDOS_MAXIMOS} ids, diferentes do próprio")));
    }
    e.require = exigidos;
    e.system = e.system.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
    if e.system.as_deref().is_some_and(|s| !nome_valido(s)) {
        return Err(AppError::bad_request("sistema inválido: letras minúsculas, números e _ (ex.: snes)"));
    }
    Ok(())
}

fn campos(e: &RomEntrada) -> Campos {
    let mut c = campos_de(&[("download", texto(&e.download)), ("require", lista_de_textos(&e.require))]);
    if let Some(sistema) = &e.system {
        c.insert("system".into(), texto(sistema));
    }
    c
}

fn rom(d: DocumentoComDatas) -> Rom {
    let c = &d.campos;
    let download = ler_texto(c, "download").unwrap_or_default();
    Rom {
        rom: rom_da_url(&download).unwrap_or_default(),
        download,
        require: ler_lista_de_textos(c, "require"),
        system: ler_texto(c, "system").filter(|s| !s.is_empty()),
        created_at: d.criado_em,
        updated_at: d.atualizado_em,
        id: d.id,
    }
}

/// Todas as entradas, em ordem de id.
pub async fn listar(fs: &Firestore) -> Result<Vec<Rom>, AppError> {
    let mut roms: Vec<Rom> = fs.listar_com_datas(COLECAO).await?.into_iter().map(rom).collect();
    roms.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(roms)
}

/// O catálogo no formato do `roms.json` (o que o Client baixa).
pub async fn roms_json(fs: &Firestore) -> Result<BTreeMap<String, EntradaRomsJson>, AppError> {
    Ok(listar(fs)
        .await?
        .into_iter()
        .filter(|r| !r.rom.is_empty())
        .map(|r| (r.id, EntradaRomsJson { download: r.download, require: r.require, system: r.system }))
        .collect())
}

/// Cria ou atualiza a entrada (todos os campos; sem `system`, a entrada deixa de ter sistema).
pub async fn salvar(fs: &Firestore, id: &str, mut entrada: RomEntrada) -> Result<Rom, AppError> {
    validar(id, &mut entrada)?;
    let caminho = format!("{COLECAO}/{id}");
    fs.gravar(&caminho, campos(&entrada), &CAMPOS).await?;
    fs.ler_documento_com_datas(&caminho).await?.map(rom).ok_or_else(|| AppError::internal("a entrada não foi gravada"))
}

pub async fn excluir(fs: &Firestore, id: &str) -> Result<(), AppError> {
    if !id_valido(id) {
        return Err(AppError::not_found("entrada não encontrada"));
    }
    fs.apagar(&format!("{COLECAO}/{id}")).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entrada() -> RomEntrada {
        RomEntrada { download: " https://fightcade.download/fbneo/arcade/sonicwi2.zip ".into(), require: vec![" NeoGeo ".into(), "".into()], system: Some("  ".into()) }
    }

    #[test]
    fn valida_e_limpa() {
        let mut e = entrada();
        assert!(validar("aero-fighters-2", &mut e).is_ok());
        assert_eq!(e.download, "https://fightcade.download/fbneo/arcade/sonicwi2.zip");
        assert_eq!(e.require, vec!["neogeo"]);
        assert_eq!(e.system, None);
    }

    #[test]
    fn console_guarda_o_sistema() {
        let mut e = RomEntrada { download: "https://fightcade.download/snes9x/axelayu.zip".into(), require: vec![], system: Some("SNES".into()) };
        assert!(validar("axelay", &mut e).is_ok());
        assert_eq!(e.system.as_deref(), Some("snes"));
    }

    #[test]
    fn recusa_endereco_id_require_e_sistema_invalidos() {
        assert!(validar("jogo", &mut RomEntrada { download: "http://x.com/a.zip".into(), ..entrada() }).is_err());
        assert!(validar("jogo", &mut RomEntrada { download: "https://x.com/a.rar".into(), ..entrada() }).is_err());
        assert!(validar("jogo", &mut RomEntrada { download: "https://x.com/A B.zip".into(), ..entrada() }).is_err());
        assert!(validar("Jogo X", &mut entrada()).is_err());
        assert!(validar("neogeo", &mut entrada()).is_err(), "não pode exigir a si mesmo");
        assert!(validar("jogo", &mut RomEntrada { system: Some("super nintendo".into()), ..entrada() }).is_err());
    }

    #[test]
    fn rom_vem_do_nome_do_zip() {
        assert_eq!(rom_da_url("https://a.b/fbneo/arcade/DDP3.zip?x=1").as_deref(), Some("ddp3"));
        assert_eq!(rom_da_url("https://a.b/x.7z"), None);
    }
}
