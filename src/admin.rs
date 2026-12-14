use std::path::Path as FsPath;

use askama::Template;
use axum::{
    extract::{Multipart, Path, Query, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Form, Json,
};
use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};
use sea_orm::{
    sea_query::Expr, ActiveModelTrait, ColumnTrait, EntityTrait, NotSet, QueryFilter, QueryOrder,
    Set, TransactionTrait,
};
use serde::Deserialize;

use crate::{
    auth::Admin,
    entity::{post_revisions, posts, projects},
    pages::{not_found, AppError},
    render::slugify,
    AppState,
};

type Result<T> = std::result::Result<T, AppError>;

fn kst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).unwrap()
}

fn page(t: impl Template, status: StatusCode) -> Result<Response> {
    Ok((
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Html(t.render()?),
    )
        .into_response())
}

async fn new_slug(state: &AppState, date: DateTime<FixedOffset>, title: &str) -> Result<String> {
    let base = format!(
        "{}-{}",
        date.with_timezone(&kst()).format("%Y-%m-%d"),
        slugify(title)
    )
    .trim_end_matches('-')
    .to_string();
    for n in 1.. {
        let candidate = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        let taken = posts::Entity::find()
            .filter(posts::Column::Slug.eq(candidate.clone()))
            .one(&state.db)
            .await?;
        if taken.is_none() {
            return Ok(candidate);
        }
    }
    unreachable!()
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

#[derive(Template)]
#[template(path = "admin/index.html")]
struct Index {
    posts: Vec<PostRow>,
    projects: Vec<ProjectRow>,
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
    let posts = posts::Entity::find()
        .order_by_desc(posts::Column::PublishedAt)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|p| PostRow {
            id: p.id,
            status: status(p.published_at.as_ref()),
            title: p.title,
        })
        .collect();
    let projects = projects::Entity::find()
        .order_by_asc(projects::Column::SortOrder)
        .order_by_asc(projects::Column::Id)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|p| ProjectRow {
            id: p.id,
            title: p.title,
        })
        .collect();
    page(Index { posts, projects }, StatusCode::OK)
}

#[derive(Deserialize, Default)]
pub struct PostForm {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub body_md: String,
}

#[derive(Template)]
#[template(path = "admin/post.html")]
struct PostEdit {
    id: Option<i64>,
    form: PostForm,
    error: Option<String>,
    saved: bool,
    public_url: Option<String>,
    choices: Choices,
}

pub struct Choices {
    pub categories: Vec<String>,
    pub tags: Vec<String>,
}

fn by_use(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for name in names.filter(|n| !n.is_empty()) {
        match counts.iter_mut().find(|(n, _)| *n == name) {
            Some((_, c)) => *c += 1,
            None => counts.push((name, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts.into_iter().map(|(n, _)| n).collect()
}

async fn choices(state: &AppState) -> Result<Choices> {
    let all = posts::Entity::find().all(&state.db).await?;
    Ok(Choices {
        categories: by_use(all.iter().map(|p| p.category.clone())),
        tags: by_use(all.into_iter().flat_map(|p| p.tags)),
    })
}

#[derive(Deserialize)]
pub struct Saved {
    saved: Option<String>,
}

fn public_url(p: &posts::Model) -> Option<String> {
    let at = p.published_at.as_ref()?;
    (*at <= Utc::now()).then(|| format!("/blog/{}/", p.slug))
}

pub async fn new_post(State(state): State<AppState>, _admin: Admin) -> Result<Response> {
    page(
        PostEdit {
            id: None,
            form: PostForm::default(),
            error: None,
            saved: false,
            public_url: None,
            choices: choices(&state).await?,
        },
        StatusCode::OK,
    )
}

pub async fn edit_post(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
    Query(q): Query<Saved>,
) -> Result<Response> {
    let Some(p) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(not_found().await.into_response());
    };
    page(
        PostEdit {
            id: Some(id),
            public_url: public_url(&p),
            choices: choices(&state).await?,
            form: PostForm {
                published_at: p
                    .published_at
                    .map(|t| t.with_timezone(&kst()).format("%Y-%m-%dT%H:%M").to_string())
                    .unwrap_or_default(),
                tags: p.tags.join(", "),
                title: p.title,
                description: p.description,
                category: p.category,
                body_md: p.body_md,
            },
            error: None,
            saved: q.saved.is_some(),
        },
        StatusCode::OK,
    )
}

struct CleanPost {
    tags: Vec<String>,
    published_at: Option<DateTime<FixedOffset>>,
}

fn check_post(f: &mut PostForm) -> std::result::Result<CleanPost, String> {
    f.title = f.title.trim().to_string();
    f.category = f.category.trim().to_string();
    if f.title.is_empty() {
        return Err("제목을 입력하세요.".into());
    }
    let published_at = match f.published_at.trim() {
        "" => None,
        s => match NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M") {
            Ok(t) => t.and_local_timezone(kst()).single(),
            Err(_) => return Err("공개 시각 형식이 올바르지 않습니다.".into()),
        },
    };
    let mut tags: Vec<String> = Vec::new();
    for t in f
        .tags
        .split([',', ' '])
        .map(slugify)
        .filter(|t| !t.is_empty())
    {
        if !tags.contains(&t) {
            tags.push(t);
        }
    }
    f.body_md = f.body_md.replace("\r\n", "\n");
    Ok(CleanPost { tags, published_at })
}

async fn save_revision(state: &AppState, post_id: i64, f: &PostForm) -> Result<()> {
    post_revisions::ActiveModel {
        id: NotSet,
        post_id: Set(post_id),
        title: Set(f.title.clone()),
        body_md: Set(f.body_md.clone()),
        created_at: Set(Utc::now().into()),
    }
    .insert(&state.db)
    .await?;
    Ok(())
}

pub async fn create_post(
    State(state): State<AppState>,
    _admin: Admin,
    Form(mut f): Form<PostForm>,
) -> Result<Response> {
    let clean = match check_post(&mut f) {
        Ok(c) => c,
        Err(error) => {
            return page(
                PostEdit {
                    id: None,
                    form: f,
                    error: Some(error),
                    saved: false,
                    public_url: None,
                    choices: choices(&state).await?,
                },
                StatusCode::UNPROCESSABLE_ENTITY,
            )
        }
    };
    let now = Utc::now();
    let p = posts::ActiveModel {
        id: NotSet,
        slug: Set(new_slug(&state, clean.published_at.unwrap_or(now.into()), &f.title).await?),
        title: Set(f.title.clone()),
        description: Set(f.description.clone()),
        category: Set(f.category.clone()),
        body_md: Set(f.body_md.clone()),
        tags: Set(clean.tags),
        published_at: Set(clean.published_at),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
    }
    .insert(&state.db)
    .await?;
    save_revision(&state, p.id, &f).await?;
    Ok(Redirect::to(&format!("/admin/posts/{}?saved=1", p.id)).into_response())
}

pub async fn update_post(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
    Form(mut f): Form<PostForm>,
) -> Result<Response> {
    let Some(p) = posts::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(not_found().await.into_response());
    };
    let clean = match check_post(&mut f) {
        Ok(c) => c,
        Err(error) => {
            return page(
                PostEdit {
                    id: Some(id),
                    public_url: public_url(&p),
                    choices: choices(&state).await?,
                    form: f,
                    error: Some(error),
                    saved: false,
                },
                StatusCode::UNPROCESSABLE_ENTITY,
            )
        }
    };
    let changed = p.title != f.title || p.body_md != f.body_md;
    let mut m: posts::ActiveModel = p.into();
    m.title = Set(f.title.clone());
    m.description = Set(f.description.clone());
    m.category = Set(f.category.clone());
    m.body_md = Set(f.body_md.clone());
    m.tags = Set(clean.tags);
    m.published_at = Set(clean.published_at);
    m.updated_at = Set(Utc::now().into());
    m.update(&state.db).await?;
    if changed {
        save_revision(&state, id, &f).await?;
    }
    Ok(Redirect::to(&format!("/admin/posts/{id}?saved=1")).into_response())
}

pub async fn delete_post(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<i64>,
) -> Result<Response> {
    posts::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin").into_response())
}

const MAX_IMAGE: usize = 10 * 1024 * 1024;

fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

async fn save_image(
    media: &FsPath,
    folder: &str,
    bytes: &[u8],
) -> std::result::Result<String, String> {
    if bytes.len() > MAX_IMAGE {
        return Err("이미지는 10MB 이하만 올릴 수 있습니다.".into());
    }
    let ext = image_ext(bytes).ok_or("PNG, JPEG, GIF, WebP 이미지만 올릴 수 있습니다.")?;
    let mut name = [0u8; 12];
    getrandom::fill(&mut name).map_err(|e| e.to_string())?;
    let rel = format!(
        "{folder}/{}/{}.{ext}",
        Utc::now().format("%Y/%m"),
        hex::encode(name)
    );
    let path = media.join(&rel);
    let write = async {
        tokio::fs::create_dir_all(path.parent().unwrap()).await?;
        tokio::fs::write(&path, bytes).await
    };
    write.await.map_err(|e| {
        tracing::error!(error = %e, "image write failed");
        "이미지를 저장하지 못했습니다.".to_string()
    })?;
    Ok(format!("/media/{rel}"))
}

pub async fn upload(
    State(state): State<AppState>,
    _admin: Admin,
    mut multipart: Multipart,
) -> Response {
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() != Some("file") {
            continue;
        }
        let Ok(bytes) = field.bytes().await else {
            return (StatusCode::BAD_REQUEST, "업로드를 읽지 못했습니다.").into_response();
        };
        return match save_image(&state.media, "uploads", &bytes).await {
            Ok(url) => Json(serde_json::json!({ "url": url })).into_response(),
            Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
        };
    }
    (StatusCode::BAD_REQUEST, "file 필드가 없습니다.").into_response()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_image_types() {
        assert_eq!(image_ext(b"\x89PNG\r\n\x1a\nxxxx"), Some("png"));
        assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_ext(b"<svg xmlns="), None);
    }
}
