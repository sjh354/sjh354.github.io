use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    Form,
};
use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, NotSet, QueryFilter, Set};
use serde::Deserialize;

use super::{render_index, Result};
use crate::{auth::Admin, books, entity, pages::not_found, AppState};

#[derive(Deserialize)]
pub struct BookForm {
    repo: String,
}

fn done() -> Result<Response> {
    Ok(Redirect::to("/admin#books").into_response())
}

pub async fn create_book(
    State(state): State<AppState>,
    _admin: Admin,
    Form(f): Form<BookForm>,
) -> Result<Response> {
    let repo = f.repo.trim().trim_end_matches(".git").to_string();
    let Some(slug) = books::slug_of(&repo) else {
        return render_index(
            &state,
            Some(format!("저장소 이름이 올바르지 않습니다: {repo}")),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    };
    let taken = entity::books::Entity::find()
        .filter(entity::books::Column::Slug.eq(&slug))
        .one(&state.db)
        .await?;
    if taken.is_some() {
        return render_index(
            &state,
            Some(format!("/books/{slug}/ 주소를 쓰는 책이 이미 있습니다.")),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let synced = match books::sync(&state, &repo, &slug).await {
        Ok(s) => s,
        Err(e) => return render_index(&state, Some(e), StatusCode::BAD_GATEWAY).await,
    };
    entity::books::ActiveModel {
        id: NotSet,
        slug: Set(slug),
        repo: Set(repo),
        title: Set(synced.title),
        release_tag: Set(Some(synced.tag)),
        synced_at: Set(Some(Utc::now().fixed_offset())),
        created_at: Set(Utc::now().fixed_offset()),
    }
    .insert(&state.db)
    .await?;
    done()
}

pub async fn sync_book(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(book) = entity::books::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(not_found().await.into_response());
    };
    let synced = match books::sync(&state, &book.repo, &book.slug).await {
        Ok(s) => s,
        Err(e) => return render_index(&state, Some(e), StatusCode::BAD_GATEWAY).await,
    };
    let mut active: entity::books::ActiveModel = book.into();
    active.title = Set(synced.title);
    active.release_tag = Set(Some(synced.tag));
    active.synced_at = Set(Some(Utc::now().fixed_offset()));
    active.update(&state.db).await?;
    done()
}

pub async fn delete_book(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
) -> Result<Response> {
    let Some(book) = entity::books::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(not_found().await.into_response());
    };
    let dir = state.books.clone();
    let slug = book.slug.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || books::remove(&dir, &slug))
        .await
        .unwrap_or_else(|_| Err("책 파일을 지우지 못했습니다.".into()))
    {
        return render_index(&state, Some(e), StatusCode::INTERNAL_SERVER_ERROR).await;
    }
    entity::books::Entity::delete_by_id(book.id)
        .exec(&state.db)
        .await?;
    done()
}
