//! Lab menu Broadcast: the match broadcast kill switch and the games that may be watched
//! (`services::broadcast`).

use std::sync::Arc;

use axum::{Extension, Json};
use serde::Deserialize;

use super::{exigir_admin, quem};
use crate::error::AppError;
use crate::firestore::Firestore;
use crate::middleware::firebase::FirebaseUser;
use crate::services::broadcast::{self, BroadcastConfig, MAX_GAMES};

/// `GET /api/admin/broadcast`
pub(super) async fn read(
    Extension(fs): Extension<Arc<Firestore>>,
    Extension(user): Extension<FirebaseUser>,
) -> Result<Json<BroadcastConfig>, AppError> {
    exigir_admin(&user)?;
    Ok(Json(broadcast::read(&fs).await?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BroadcastPayload {
    enabled: bool,
    games: Vec<String>,
}

/// `PUT /api/admin/broadcast`: turns broadcasting on or off and sets the allowed ROMs.
pub(super) async fn write(
    Extension(fs): Extension<Arc<Firestore>>,
    Extension(user): Extension<FirebaseUser>,
    Json(p): Json<BroadcastPayload>,
) -> Result<Json<BroadcastConfig>, AppError> {
    exigir_admin(&user)?;
    if p.games.len() > MAX_GAMES {
        return Err(AppError::bad_request(format!("at most {MAX_GAMES} games")));
    }
    let games = broadcast::normalize_games(&p.games).map_err(|name| AppError::bad_request(format!("invalid ROM name: {name}")))?;
    let saved = broadcast::write(&fs, p.enabled, games, &quem(&user)).await?;
    println!("broadcast: {} turned broadcasting {} for {} games", quem(&user), if saved.enabled { "on" } else { "off" }, saved.games.len());
    Ok(Json(saved))
}
