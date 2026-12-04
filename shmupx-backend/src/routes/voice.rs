use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query};
use axum::middleware;
use axum::routing::post;
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::firestore::Firestore;
use crate::middleware::firebase::{exigir_usuario_firebase, FirebaseUser};
use crate::services::{speech, usuarios};

/// Voice messages of the online co-op chat (signed-in players).
pub fn router<S>(firestore: Arc<Firestore>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/voice/transcriptions", post(transcribe))
        .route_layer(DefaultBodyLimit::max(speech::MAX_BODY_BYTES))
        .route_layer(middleware::from_fn(exigir_usuario_firebase))
        .layer(Extension(firestore))
}

#[derive(Deserialize)]
struct TranscriptionQuery {
    language: String,
}

#[derive(Serialize)]
struct Transcription {
    text: String,
}

/// `POST /api/voice/transcriptions?language=pt-BR|en-US`, body: the WAV of the message.
async fn transcribe(
    Extension(firestore): Extension<Arc<Firestore>>,
    Extension(user): Extension<FirebaseUser>,
    Query(query): Query<TranscriptionQuery>,
    body: Bytes,
) -> Result<Json<Transcription>, AppError> {
    let language = match query.language.as_str() {
        "pt-BR" | "en-US" => query.language.as_str(),
        _ => return Err(AppError::bad_request("idioma não atendido")),
    };
    let samples = speech::samples_of(&body)?;
    if let Some(reason) = usuarios::bloqueio(&firestore, &user.uid).await? {
        return Err(AppError::forbidden(reason));
    }
    speech::check_quota(&user.uid)?;
    let text = speech::transcribe(samples, language).await?;
    Ok(Json(Transcription { text }))
}
