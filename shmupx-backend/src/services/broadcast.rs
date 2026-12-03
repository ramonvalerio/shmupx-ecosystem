//! Match broadcast kill switch and allowed games (`config/broadcast`), edited from the Lab.
//!
//! - `enabled`: off by default, and when the document is missing. Turning it off ends every live
//!   broadcast within seconds (the shmupx-cast relay refuses the next segment).
//! - `games`: ROM names that may be watched. Only games whose determinism is certified (online co-op
//!   certification) belong here: a viewer replays the player's inputs and must reach the same game.
//!
//! Signed-in players may read the document (the Client hides the watch option while it is off); only
//! the backend writes it (Firestore rules).

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::error::AppError;
use crate::firestore::valor::{booleano, data, ler_booleano, ler_data, ler_lista_de_textos, ler_texto, lista_de_textos, texto};
use crate::firestore::{Campos, Firestore};

const DOCUMENT: &str = "config/broadcast";
pub const MAX_GAMES: usize = 200;

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct BroadcastConfig {
    pub enabled: bool,
    pub games: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

pub async fn read(fs: &Firestore) -> Result<BroadcastConfig, AppError> {
    let Some(c) = fs.ler_documento(DOCUMENT).await? else { return Ok(BroadcastConfig::default()) };
    Ok(BroadcastConfig {
        enabled: ler_booleano(&c, "enabled").unwrap_or(false),
        games: ler_lista_de_textos(&c, "games"),
        updated_at: ler_data(&c, "updatedAt"),
        updated_by: ler_texto(&c, "updatedBy"),
    })
}

/// A ROM name as MAME spells it: lowercase letters, digits and `_`.
pub fn valid_rom(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Trims, drops duplicates and checks every name. `Err` names the first invalid one.
pub fn normalize_games(games: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for game in games {
        let game = game.trim().to_ascii_lowercase();
        if game.is_empty() || out.contains(&game) {
            continue;
        }
        if !valid_rom(&game) {
            return Err(game);
        }
        out.push(game);
    }
    Ok(out)
}

pub async fn write(fs: &Firestore, enabled: bool, games: Vec<String>, by: &str) -> Result<BroadcastConfig, AppError> {
    let mut c = Campos::new();
    c.insert("enabled".into(), booleano(enabled));
    c.insert("games".into(), lista_de_textos(&games));
    c.insert("updatedAt".into(), data(Utc::now()));
    c.insert("updatedBy".into(), texto(by));
    fs.gravar(DOCUMENT, c, &["enabled", "games", "updatedAt", "updatedBy"]).await?;
    read(fs).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_rom_names() {
        let games = vec![" DDonPach ".to_string(), "ket".to_string(), "ket".to_string(), "".to_string()];
        assert_eq!(normalize_games(&games), Ok(vec!["ddonpach".to_string(), "ket".to_string()]));
        assert_eq!(normalize_games(&["dodon pachi".to_string()]), Err("dodon pachi".to_string()));
        assert_eq!(normalize_games(&["../x".to_string()]), Err("../x".to_string()));
    }
}
