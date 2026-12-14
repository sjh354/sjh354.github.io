use askama::Template;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    Form,
};
use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, NotSet, QueryFilter, Set};
use serde::Deserialize;

use super::{kst, page, Result, Saved};
use crate::{
    auth::Admin,
    entity::{post_revisions, posts},
    pages::not_found,
    render::slugify,
    AppState,
};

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
