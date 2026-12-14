use askama::Template;
use axum::{
    extract::{Multipart, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    Form,
};
use chrono::Utc;
use sea_orm::{
    sea_query::Expr, ActiveModelTrait, ColumnTrait, EntityTrait, NotSet, QueryFilter, QueryOrder,
    Set, TransactionTrait,
};
use serde::Deserialize;

use super::{media::save_image, page, Result, Saved};
use crate::{auth::Admin, entity::projects, pages::not_found, AppState};

#[derive(Default)]
pub struct ProjectForm {
    pub title: String,
    pub url: String,
    pub repo_url: String,
    pub description: String,
    pub thumbnail: Option<String>,
}

#[derive(Template)]
#[template(path = "admin/project.html")]
struct ProjectEdit {
    id: Option<i64>,
    form: ProjectForm,
    error: Option<String>,
    saved: bool,
}

pub async fn new_project(_admin: Admin) -> Result<Response> {
    page(
        ProjectEdit {
            id: None,
            form: ProjectForm::default(),
            error: None,
            saved: false,
        },
        StatusCode::OK,
    )
}

pub async fn edit_project(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
    Query(q): Query<Saved>,
) -> Result<Response> {
    let Some(p) = projects::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(not_found().await.into_response());
    };
    page(
        ProjectEdit {
            id: Some(id),
            form: ProjectForm {
                title: p.title,
                url: p.url.unwrap_or_default(),
                repo_url: p.repo_url.unwrap_or_default(),
                description: p.description,
                thumbnail: p.thumbnail,
            },
            error: None,
            saved: q.saved.is_some(),
        },
        StatusCode::OK,
    )
}

struct ProjectInput {
    form: ProjectForm,
    file: Option<Vec<u8>>,
    remove_thumbnail: bool,
}

async fn read_project(mut multipart: Multipart) -> std::result::Result<ProjectInput, String> {
    let mut input = ProjectInput {
        form: ProjectForm::default(),
        file: None,
        remove_thumbnail: false,
    };
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| "요청을 읽지 못했습니다.")?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "thumbnail" {
            let bytes = field
                .bytes()
                .await
                .map_err(|_| "이미지를 읽지 못했습니다.")?;
            if !bytes.is_empty() {
                input.file = Some(bytes.to_vec());
            }
            continue;
        }
        let text = field.text().await.map_err(|_| "요청을 읽지 못했습니다.")?;
        let f = &mut input.form;
        match name.as_str() {
            "title" => f.title = text.trim().to_string(),
            "url" => f.url = text.trim().to_string(),
            "repo_url" => f.repo_url = text.trim().to_string(),
            "description" => f.description = text.trim().replace("\r\n", "\n"),
            "remove_thumbnail" => input.remove_thumbnail = true,
            _ => {}
        }
    }
    Ok(input)
}

async fn save_project(state: &AppState, id: Option<i64>, multipart: Multipart) -> Result<Response> {
    let existing = match id {
        Some(id) => match projects::Entity::find_by_id(id).one(&state.db).await? {
            Some(p) => Some(p),
            None => return Ok(not_found().await.into_response()),
        },
        None => None,
    };
    let input = match read_project(multipart).await {
        Ok(i) => i,
        Err(e) => return Ok((StatusCode::BAD_REQUEST, e).into_response()),
    };
    let mut form = input.form;
    form.thumbnail = existing.as_ref().and_then(|p| p.thumbnail.clone());
    let fail = |form: ProjectForm, error: String| {
        page(
            ProjectEdit {
                id,
                form,
                error: Some(error),
                saved: false,
            },
            StatusCode::UNPROCESSABLE_ENTITY,
        )
    };
    if form.title.is_empty() {
        return fail(form, "제목을 입력하세요.".into());
    }
    if !form.url.is_empty()
        && !form.url.starts_with("https://")
        && !form.url.starts_with("http://")
        && !form.url.starts_with('/')
    {
        return fail(
            form,
            "링크는 http://, https:// 또는 /로 시작해야 합니다.".into(),
        );
    }
    if !form.repo_url.is_empty()
        && !form.repo_url.starts_with("https://")
        && !form.repo_url.starts_with("http://")
    {
        return fail(
            form,
            "레포 주소는 http:// 또는 https://로 시작해야 합니다.".into(),
        );
    }
    if input.remove_thumbnail {
        form.thumbnail = None;
    }
    if let Some(bytes) = input.file {
        match save_image(&state.media, "projects", &bytes).await {
            Ok(url) => form.thumbnail = Some(url),
            Err(e) => return fail(form, e),
        }
    }
    let now = Utc::now();
    let url = (!form.url.is_empty()).then(|| form.url.clone());
    let repo_url = (!form.repo_url.is_empty()).then(|| form.repo_url.clone());
    let saved = match existing {
        Some(p) => {
            let mut m: projects::ActiveModel = p.into();
            m.title = Set(form.title);
            m.url = Set(url);
            m.repo_url = Set(repo_url);
            m.description = Set(form.description);
            m.thumbnail = Set(form.thumbnail);
            m.updated_at = Set(now.into());
            m.update(&state.db).await?
        }
        None => {
            let last = projects::Entity::find()
                .order_by_desc(projects::Column::SortOrder)
                .one(&state.db)
                .await?;
            projects::ActiveModel {
                id: NotSet,
                title: Set(form.title),
                url: Set(url),
                repo_url: Set(repo_url),
                description: Set(form.description),
                thumbnail: Set(form.thumbnail),
                sort_order: Set(last.map_or(0, |p| p.sort_order + 1)),
                created_at: Set(now.into()),
                updated_at: Set(now.into()),
            }
            .insert(&state.db)
            .await?
        }
    };
    Ok(Redirect::to(&format!("/admin/projects/{}?saved=1", saved.id)).into_response())
}

pub async fn create_project(
    State(state): State<AppState>,
    _admin: Admin,
    multipart: Multipart,
) -> Result<Response> {
    save_project(&state, None, multipart).await
}

pub async fn update_project(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
    multipart: Multipart,
) -> Result<Response> {
    save_project(&state, Some(id), multipart).await
}

#[derive(Deserialize)]
pub struct Order {
    ids: String,
}

pub async fn reorder_projects(
    State(state): State<AppState>,
    _admin: Admin,
    Form(order): Form<Order>,
) -> Result<Response> {
    let Ok(ids) = order
        .ids
        .split(',')
        .map(|s| s.trim().parse::<i64>())
        .collect::<std::result::Result<Vec<_>, _>>()
    else {
        return Ok((StatusCode::BAD_REQUEST, "ids 형식이 올바르지 않습니다.").into_response());
    };
    let txn = state.db.begin().await?;
    for (i, id) in ids.into_iter().enumerate() {
        projects::Entity::update_many()
            .col_expr(projects::Column::SortOrder, Expr::value(i as i32))
            .filter(projects::Column::Id.eq(id))
            .exec(&txn)
            .await?;
    }
    txn.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn delete_project(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
) -> Result<Response> {
    projects::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin").into_response())
}
