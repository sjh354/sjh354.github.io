use askama::Template;
use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};
use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{EntityTrait, QueryOrder};
use serde::Deserialize;

use crate::{auth::Admin, entity, pages::AppError, AppState};

mod books;
mod media;
mod posts;
mod projects;

pub use books::{create_book, delete_book, sync_book};
pub use media::upload;
pub use posts::{create_post, delete_post, edit_post, new_post, update_post};
pub use projects::{
    create_project, delete_project, edit_project, new_project, reorder_projects, update_project,
};

type Result<T> = std::result::Result<T, AppError>;

pub(super) fn kst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).unwrap()
}

pub(super) fn page(t: impl Template, status: StatusCode) -> Result<Response> {
    Ok((
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Html(t.render()?),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct Saved {
    pub(super) saved: Option<String>,
}

pub struct PostRow {
    pub id: i64,
    pub title: String,
    pub status: String,
}

pub struct ProjectRow {
    pub id: i64,
    pub title: String,
}

pub struct BookRow {
    pub id: i64,
    pub slug: String,
    pub repo: String,
    pub title: String,
    pub release: String,
}

#[derive(Template)]
#[template(path = "admin/index.html")]
struct Index {
    posts: Vec<PostRow>,
    projects: Vec<ProjectRow>,
    books: Vec<BookRow>,
    error: Option<String>,
}

fn status(published_at: Option<&DateTime<FixedOffset>>) -> String {
    match published_at {
        None => "Draft".into(),
        Some(t) if *t > Utc::now() => {
            format!(
                "Scheduled {}",
                t.with_timezone(&kst()).format("%Y-%m-%d %H:%M")
            )
        }
        Some(t) => t.with_timezone(&kst()).format("%Y-%m-%d").to_string(),
    }
}

pub async fn index(State(state): State<AppState>, _admin: Admin) -> Result<Response> {
    render_index(&state, None, StatusCode::OK).await
}

pub(super) async fn render_index(
    state: &AppState,
    error: Option<String>,
    code: StatusCode,
) -> Result<Response> {
    let posts = entity::posts::Entity::find()
        .order_by_desc(entity::posts::Column::PublishedAt)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|p| PostRow {
            id: p.id,
            status: status(p.published_at.as_ref()),
            title: p.title,
        })
        .collect();
    let projects = entity::projects::Entity::find()
        .order_by_asc(entity::projects::Column::SortOrder)
        .order_by_asc(entity::projects::Column::Id)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|p| ProjectRow {
            id: p.id,
            title: p.title,
        })
        .collect();
    let books = entity::books::Entity::find()
        .order_by_asc(entity::books::Column::Id)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|b| BookRow {
            id: b.id,
            release: match (b.release_tag, b.synced_at) {
                (Some(tag), Some(at)) => {
                    format!("{tag} · {}", at.with_timezone(&kst()).format("%Y-%m-%d"))
                }
                _ => String::new(),
            },
            slug: b.slug,
            repo: b.repo,
            title: b.title,
        })
        .collect();
    page(
        Index {
            posts,
            projects,
            books,
            error,
        },
        code,
    )
}
