pub mod entity;
pub mod pages;
pub mod render;

use std::path::PathBuf;

use axum::{
    extract::State,
    http::StatusCode,
    response::Redirect,
    routing::{get, MethodRouter},
    Router,
};
use sea_orm::DatabaseConnection;
use tower::Layer;
use tower_http::{
    normalize_path::{NormalizePath, NormalizePathLayer},
    services::ServeDir,
    trace::TraceLayer,
};

#[derive(Clone)]
pub struct AppState {
    pub db: DatabaseConnection,
}

pub struct Dirs {
    pub media: PathBuf,
    pub assets: PathBuf,
}

fn moved(to: &'static str) -> MethodRouter<AppState> {
    get(move || async move { Redirect::permanent(to) })
}

pub type App = NormalizePath<Router>;

pub fn app(db: DatabaseConnection, dirs: Dirs) -> App {
    NormalizePathLayer::trim_trailing_slash().layer(router(db, dirs))
}

fn router(db: DatabaseConnection, dirs: Dirs) -> Router {
    Router::new()
        .route("/", get(pages::index))
        .route("/blog", get(pages::blog))
        .route("/blog/{year}", get(pages::year))
        .route("/blog/{year}/{slug}", get(pages::post))
        .route("/blog/tag/{tag}", get(pages::tag))
        .route("/blog/category/{category}", get(pages::category))
        .route("/blog/page/{n}", moved("/blog/"))
        .route("/projects", moved("/#projects"))
        .route("/projects/{slug}", moved("/#projects"))
        .route("/news", moved("/"))
        .route("/news/{slug}", moved("/"))
        .route("/cv", get(pages::cv))
        .route("/feed.xml", get(pages::feed))
        .route("/sitemap.xml", get(pages::sitemap))
        .route("/static/site.css", get(pages::css))
        .route("/static/photo.jpg", get(pages::photo))
        .route("/highlight.css", get(pages::highlight_css))
        .route("/health", get(health))
        .nest_service("/media", ServeDir::new(dirs.media))
        .nest_service("/assets", ServeDir::new(dirs.assets))
        .fallback(pages::not_found)
        .layer(TraceLayer::new_for_http())
        .with_state(AppState { db })
}

async fn health(State(state): State<AppState>) -> StatusCode {
    match state.db.ping().await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}
