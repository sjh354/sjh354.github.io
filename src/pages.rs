use askama::Template;
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};
use chrono::{DateTime, Datelike, FixedOffset, Utc};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

use crate::{
    entity::{books, posts, projects},
    render::{markdown, slugify},
    AppState,
};

const PAPER_CATEGORY: &str = "논문읽기";

pub struct AppError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        tracing::error!(error = %self.0, "request failed");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
}

type Result<T> = std::result::Result<T, AppError>;

fn page(t: impl Template) -> Result<Response> {
    Ok(Html(t.render()?).into_response())
}

fn kst(t: &DateTime<FixedOffset>) -> DateTime<FixedOffset> {
    t.with_timezone(&FixedOffset::east_opt(9 * 3600).unwrap())
}

pub struct PostLink {
    pub url: String,
    pub title: String,
    pub date: String,
    pub year: i32,
}

impl PostLink {
    fn new(p: &posts::Model) -> Self {
        let at = kst(p.published_at.as_ref().unwrap());
        Self {
            url: format!("/blog/{}/", p.slug),
            title: p.title.clone(),
            date: at.format("%Y-%m-%d").to_string(),
            year: at.year(),
        }
    }
}

pub struct YearGroup {
    pub year: i32,
    pub posts: Vec<PostLink>,
}

fn by_year(links: Vec<PostLink>) -> Vec<YearGroup> {
    let mut out: Vec<YearGroup> = Vec::new();
    for l in links {
        match out.last_mut() {
            Some(g) if g.year == l.year => g.posts.push(l),
            _ => out.push(YearGroup {
                year: l.year,
                posts: vec![l],
            }),
        }
    }
    out
}

async fn published(state: &AppState) -> Result<Vec<posts::Model>> {
    Ok(posts::Entity::find()
        .filter(posts::Column::PublishedAt.lte(Utc::now()))
        .order_by_desc(posts::Column::PublishedAt)
        .all(&state.db)
        .await?)
}

pub struct ProjectView {
    pub n: usize,
    pub title: String,
    pub url: Option<String>,
    pub repo_url: Option<String>,
    pub description: String,
    pub thumbnail: Option<String>,
    pub fig: usize,
}

#[derive(Template)]
#[template(path = "index.html")]
struct Index {
    today: String,
    columns: [Vec<ProjectView>; 2],
    papers: Vec<PostLink>,
    notes: Vec<PostLink>,
    books: Vec<BookLink>,
}

pub struct BookLink {
    pub url: String,
    pub title: String,
}

pub async fn index(State(state): State<AppState>) -> Result<Response> {
    let rows = projects::Entity::find()
        .order_by_asc(projects::Column::SortOrder)
        .order_by_asc(projects::Column::Id)
        .all(&state.db)
        .await?;
    let mut fig = 1;
    let mut views: Vec<ProjectView> = rows
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            if p.thumbnail.is_some() {
                fig += 1;
            }
            ProjectView {
                n: i + 1,
                title: p.title,
                url: p.url,
                repo_url: p.repo_url,
                description: p.description,
                thumbnail: p.thumbnail,
                fig,
            }
        })
        .collect();
    let weight = |p: &ProjectView| if p.thumbnail.is_some() { 4 } else { 1 };
    let total: usize = views.iter().map(weight).sum();
    let mut acc = 0;
    let split = views
        .iter()
        .position(|p| {
            acc += weight(p);
            acc * 2 >= total
        })
        .map_or(views.len(), |i| i + 1);
    let right = views.split_off(split);

    let (papers, notes): (Vec<_>, Vec<_>) = published(&state)
        .await?
        .into_iter()
        .partition(|p| p.category == PAPER_CATEGORY);
    page(Index {
        today: Utc::now().format("%-d %b %Y").to_string(),
        columns: [views, right],
        papers: papers.iter().map(PostLink::new).collect(),
        notes: notes.iter().map(PostLink::new).collect(),
        books: books::Entity::find()
            .filter(books::Column::SyncedAt.is_not_null())
            .order_by_asc(books::Column::Id)
            .all(&state.db)
            .await?
            .into_iter()
            .map(|b| BookLink {
                url: format!("/books/{}/", b.slug),
                title: b.title,
            })
            .collect(),
    })
}

#[derive(Template)]
#[template(path = "post.html")]
struct Post {
    title: String,
    description: String,
    date: String,
    category: String,
    category_url: String,
    tags: Vec<String>,
    body: String,
    math: bool,
}

pub async fn year_or_post(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Response> {
    match key.parse::<i32>() {
        Ok(year) if key.len() == 4 => {
            list(&state, format!("Writing in {year}"), move |p| {
                PostLink::new(p).year == year
            })
            .await
        }
        _ => post(&state, key).await,
    }
}

async fn post(state: &AppState, slug: String) -> Result<Response> {
    let found = posts::Entity::find()
        .filter(posts::Column::Slug.eq(slug))
        .filter(posts::Column::PublishedAt.lte(Utc::now()))
        .one(&state.db)
        .await?;
    let Some(p) = found else {
        return Ok(not_found().await.into_response());
    };
    let link = PostLink::new(&p);
    let body = markdown(&p.body_md);
    page(Post {
        title: p.title,
        description: p.description,
        date: link.date,
        category_url: format!("/blog/category/{}/", slugify(&p.category)),
        category: p.category,
        tags: p.tags,
        math: body.contains("data-math-style"),
        body,
    })
}

#[derive(Template)]
#[template(path = "list.html")]
struct List {
    heading: String,
    groups: Vec<YearGroup>,
}

async fn list(
    state: &AppState,
    heading: String,
    keep: impl Fn(&posts::Model) -> bool,
) -> Result<Response> {
    let links: Vec<PostLink> = published(state)
        .await?
        .iter()
        .filter(|p| keep(p))
        .map(PostLink::new)
        .collect();
    if links.is_empty() {
        return Ok(not_found().await.into_response());
    }
    page(List {
        heading,
        groups: by_year(links),
    })
}

pub async fn blog(State(state): State<AppState>) -> Result<Response> {
    list(&state, "Writing".into(), |_| true).await
}

pub async fn tag(State(state): State<AppState>, Path(tag): Path<String>) -> Result<Response> {
    let heading = format!("Tag: {tag}");
    list(&state, heading, move |p| p.tags.contains(&tag)).await
}

pub async fn category(State(state): State<AppState>, Path(cat): Path<String>) -> Result<Response> {
    let heading = format!("Category: {cat}");
    list(&state, heading, move |p| slugify(&p.category) == cat).await
}

#[derive(Template)]
#[template(path = "cv.html")]
struct Cv;

pub async fn cv() -> Result<Response> {
    page(Cv)
}

#[derive(Template)]
#[template(path = "404.html")]
struct NotFound;

pub async fn not_found() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Html(NotFound.render().unwrap_or_default()),
    )
}

fn site_url() -> String {
    std::env::var("SITE_URL").unwrap_or_else(|_| "https://sjh354.xyz".into())
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub async fn feed(State(state): State<AppState>) -> Result<Response> {
    let base = site_url();
    let mut items = String::new();
    for p in published(&state).await? {
        let link = PostLink::new(&p);
        items.push_str(&format!(
            "<item><title>{}</title><link>{base}{}</link><guid>{base}{}</guid><pubDate>{}</pubDate><description>{}</description></item>",
            xml(&p.title),
            link.url,
            link.url,
            p.published_at.unwrap().to_rfc2822(),
            xml(&p.description),
        ));
    }
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>Jaehun Song</title><link>{base}/</link><description>Jaehun Song's writing</description>{items}</channel></rss>"#
    );
    Ok((
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        body,
    )
        .into_response())
}

pub async fn sitemap(State(state): State<AppState>) -> Result<Response> {
    let base = site_url();
    let mut urls = vec![
        format!("{base}/"),
        format!("{base}/blog/"),
        format!("{base}/cv/"),
    ];
    for p in published(&state).await? {
        urls.push(format!("{base}{}", PostLink::new(&p).url));
    }
    let body: String = urls
        .iter()
        .map(|u| format!("<url><loc>{}</loc></url>", xml(u)))
        .collect();
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{body}</urlset>"#
    );
    Ok((
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        body,
    )
        .into_response())
}

pub async fn robots() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!(
            "User-agent: *\nDisallow:\n\nSitemap: {}/sitemap.xml\n",
            site_url()
        ),
    )
}

pub async fn admin_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/admin.css"),
    )
}

pub async fn css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/site.css"),
    )
}

pub async fn highlight_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        crate::render::highlight_css(),
    )
}

pub async fn photo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/jpeg")],
        include_bytes!("../static/photo.jpg").as_slice(),
    )
}
