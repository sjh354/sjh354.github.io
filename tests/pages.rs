use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use sea_orm::{ConnectionTrait, Database};
use sea_orm_migration::MigratorTrait;
use tower::ServiceExt;

async fn get(app: &blog::App, path: &str) -> (u16, String, String) {
    let res = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status().as_u16();
    let location = res
        .headers()
        .get("location")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        location,
        String::from_utf8_lossy(&body).into_owned(),
    )
}

#[tokio::test]
async fn public_pages() {
    let url =
        std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL for a disposable database");
    let db = Database::connect(url).await.unwrap();
    blog::migration::Migrator::up(&db, None).await.unwrap();
    db.execute_unprepared(
        "TRUNCATE posts, projects RESTART IDENTITY CASCADE;
         INSERT INTO posts (slug, title, description, category, tags, body_md, published_at) VALUES
           ('paper-1', 'Paper <One>', 'd', '논문읽기', ARRAY['llm','kv-cache'], E'# Head\n\n$x^2$\n\n```rust\nfn main() {}\n```\n', '2026-05-02 00:00+09'),
           ('note', 'A note', '', '개발', ARRAY['정보'], E'plain <s>html</s>', '2025-01-01 00:00+09'),
           ('draft', 'Draft', '', '개발', '{}', 'x', NULL),
           ('later', 'Later', '', '개발', '{}', 'x', now() + interval '1 day');
         INSERT INTO projects (title, url, description, thumbnail, sort_order) VALUES
           ('Proj A', 'https://example.com/a', 'desc <b>A</b>', '/media/a.png', 0),
           ('Proj B', NULL, 'desc B', NULL, 1);",
    )
    .await
    .unwrap();

    let media = std::env::temp_dir().join("blog-media-test");
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join("a.txt"), "hi").unwrap();
    let app = blog::app(
        db,
        blog::Config {
            media,
            assets: std::env::temp_dir(),
            books: std::env::temp_dir().join("blog-test-books"),
            github_api: "http://127.0.0.1:9".into(),
            access: None,
            dev_login: None,
        },
    );

    assert_eq!(get(&app, "/health").await.0, 200);
    assert_eq!(get(&app, "/media/a.txt").await.0, 200);

    let (status, _, html) = get(&app, "/").await;
    assert_eq!(status, 200);
    assert!(html.contains(r#"<a href="/blog/paper-1/">Paper &#60;One&#62;</a>"#));
    assert!(html.contains(r#"<a href="/blog/note/">A note</a>"#));
    assert!(html.contains("desc &#60;b&#62;A&#60;/b&#62;"));
    assert!(html.contains("<b>Fig. 2.</b> Proj A"));
    assert!(!html.contains("Draft") && !html.contains("Later"));

    let (status, _, html) = get(&app, "/blog/paper-1/").await;
    assert_eq!(status, 200);
    assert!(html.contains(r#"data-math-style="inline""#));
    assert!(html.contains("/assets/math.js"));
    assert!(html.contains(r#"<span class="source rust">"#));
    assert!(html.contains(r#"href="/blog/tag/kv-cache/""#));

    let (_, _, html) = get(&app, "/blog/note").await;
    assert!(html.contains("<s>html</s>") && !html.contains("math.js"));

    assert_eq!(get(&app, "/blog/2025/note/").await.0, 404);
    assert_eq!(get(&app, "/blog/draft/").await.0, 404);
    assert_eq!(get(&app, "/blog/later/").await.0, 404);
    assert_eq!(get(&app, "/nope").await.0, 404);

    let (status, _, html) = get(&app, "/blog/tag/kv-cache/").await;
    assert!(status == 200 && html.contains("Paper &#60;One&#62;") && !html.contains("A note"));
    let (status, _, html) = get(&app, "/blog/category/%EB%85%BC%EB%AC%B8%EC%9D%BD%EA%B8%B0/").await;
    assert!(status == 200 && html.contains("Paper &#60;One&#62;") && !html.contains("A note"));
    let (status, _, html) = get(&app, "/blog/2025/").await;
    assert!(status == 200 && html.contains("A note") && !html.contains("Paper &#60;One"));
    assert_eq!(get(&app, "/blog/tag/none/").await.0, 404);
    let (status, _, html) = get(&app, "/blog/").await;
    assert!(status == 200 && html.contains("A note") && html.contains("Paper &#60;One"));

    assert_eq!(get(&app, "/blog/page/2/").await.1, "/blog/");
    assert_eq!(get(&app, "/projects/door-lock/").await.1, "/#projects");
    assert_eq!(get(&app, "/news/announcement_1/").await.1, "/");
    assert_eq!(get(&app, "/cv/").await.0, 200);

    let (_, _, xml) = get(&app, "/feed.xml").await;
    assert!(xml.contains("<title>Paper &lt;One&gt;</title>") && !xml.contains("Draft"));
    let (_, _, xml) = get(&app, "/sitemap.xml").await;
    assert!(xml.contains("/blog/note/</loc>") && !xml.contains("later"));
    let (status, _, robots) = get(&app, "/robots.txt").await;
    assert!(status == 200 && robots.contains("Sitemap: https://sjh354.xyz/sitemap.xml"));
}
