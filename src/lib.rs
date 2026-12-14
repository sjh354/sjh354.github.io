pub mod entity;

use std::path::PathBuf;

use axum::{extract::State, http::StatusCode, routing::get, Router};
use sea_orm::DatabaseConnection;
use tower_http::{services::ServeDir, trace::TraceLayer};

#[derive(Clone)]
pub struct AppState {
    pub db: DatabaseConnection,
}

pub fn router(db: DatabaseConnection, media_dir: PathBuf) -> Router {
    Router::new()
        .route("/health", get(health))
        .nest_service("/media", ServeDir::new(media_dir))
        .layer(TraceLayer::new_for_http())
        .with_state(AppState { db })
}

async fn health(State(state): State<AppState>) -> StatusCode {
    match state.db.ping().await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}
