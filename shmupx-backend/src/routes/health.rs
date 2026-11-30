use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

/// Endpoint de verificação de integridade: `GET /health` → `{"status": "ok"}`. Genérico sobre `S`:
/// não precisa de estado nenhum e entra com `.merge()` em qualquer roteador.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new().route("/health", get(health))
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}
