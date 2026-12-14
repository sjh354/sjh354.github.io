pub mod admin;
pub mod auth;
pub mod books;
pub mod entity;
pub mod migration;
pub mod pages;
pub mod render;

use std::{path::PathBuf, sync::Arc};

use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderValue, StatusCode, Uri},
    response::Redirect,
    routing::{get, post, MethodRouter},
    Router,
};
use sea_orm::DatabaseConnection;
use tower::{util::MapRequest, Layer};
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer, trace::TraceLayer};

#[derive(Clone)]
pub struct AppState {
    pub db: DatabaseConnection,
    pub media: PathBuf,
    pub books: PathBuf,
    pub http: reqwest::Client,
    pub github_api: String,
    pub access: Option<Arc<auth::Access>>,
    pub dev_login: Option<String>,
}

pub struct Config {
    pub media: PathBuf,
    pub assets: PathBuf,
    pub books: PathBuf,
    pub github_api: String,
    pub access: Option<auth::AccessConfig>,
    pub dev_login: Option<String>,
}

fn moved(to: &'static str) -> MethodRouter<AppState> {
    get(move || async move { Redirect::permanent(to) })
}

pub type App = MapRequest<Router, fn(Request) -> Request>;

pub fn app(db: DatabaseConnection, config: Config) -> App {
    tower::util::MapRequestLayer::new(trim_trailing_slash as fn(Request) -> Request)
        .layer(router(db, config))
}

fn trim_trailing_slash(mut req: Request) -> Request {
    let path = req.uri().path();
    if path.len() <= 1 || !path.ends_with('/') || path.starts_with("/books/") {
        return req;
    }
    let trimmed = match path.trim_end_matches('/') {
        "" => "/",
        p => p,
    };
    let target = match req.uri().query() {
        Some(q) => format!("{trimmed}?{q}"),
        None => trimmed.to_string(),
    };
    if let Ok(uri) = target.parse::<Uri>() {
        *req.uri_mut() = uri;
    }
    req
}

fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/admin", get(admin::index))
        .route("/admin/logout", post(auth::logout))
        .route("/admin/upload", post(admin::upload))
        .route("/admin/posts", post(admin::create_post))
        .route("/admin/posts/new", get(admin::new_post))
        .route(
            "/admin/posts/{id}",
            get(admin::edit_post).post(admin::update_post),
        )
        .route("/admin/posts/{id}/delete", post(admin::delete_post))
        .route("/admin/projects", post(admin::create_project))
        .route("/admin/projects/new", get(admin::new_project))
        .route("/admin/projects/order", post(admin::reorder_projects))
        .route(
            "/admin/projects/{id}",
            get(admin::edit_project).post(admin::update_project),
        )
        .route("/admin/projects/{id}/delete", post(admin::delete_project))
        .route("/admin/books", post(admin::create_book))
        .route("/admin/books/{id}/sync", post(admin::sync_book))
        .route("/admin/books/{id}/delete", post(admin::delete_book))
        .route("/login", get(auth::login))
        .layer(DefaultBodyLimit::max(12 * 1024 * 1024))
        .layer(SetResponseHeaderLayer::overriding(
            header::HeaderName::from_static("x-robots-tag"),
            HeaderValue::from_static("noindex"),
        ))
}

fn router(db: DatabaseConnection, config: Config) -> Router {
    let state = AppState {
        db,
        media: config.media.clone(),
        books: config.books,
        http: reqwest::Client::builder()
            .user_agent("blog-books")
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(600))
            .build()
            .expect("http client"),
        github_api: config.github_api.trim_end_matches('/').to_string(),
        access: config.access.map(|c| Arc::new(auth::Access::new(c))),
        dev_login: config.dev_login,
    };
    Router::new()
        .merge(admin_routes())
        .route("/", get(pages::index))
        .route("/blog", get(pages::blog))
        .route("/blog/{key}", get(pages::year_or_post))
        .route("/blog/tag/{tag}", get(pages::tag))
        .route("/blog/category/{category}", get(pages::category))
        .route("/blog/page/{n}", moved("/blog/"))
        .route("/projects", moved("/#projects"))
        .route("/projects/{slug}", moved("/#projects"))
        .route("/news", moved("/"))
        .route("/news/{slug}", moved("/"))
        .route("/cv", get(pages::cv))
        .route("/books", get(|| async { Redirect::permanent("/#books") }))
        .route("/books/", get(|| async { Redirect::permanent("/#books") }))
        .route("/books/{*rest}", get(books::serve))
        .route("/feed.xml", get(pages::feed))
        .route("/sitemap.xml", get(pages::sitemap))
        .route("/robots.txt", get(pages::robots))
        .route("/static/site.css", get(pages::css))
        .route("/static/admin.css", get(pages::admin_css))
        .route("/static/photo.jpg", get(pages::photo))
        .route("/highlight.css", get(pages::highlight_css))
        .route("/health", get(health))
        .nest_service("/media", ServeDir::new(config.media))
        .nest_service("/assets", ServeDir::new(config.assets))
        .fallback(pages::not_found)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> StatusCode {
    match state.db.ping().await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}
