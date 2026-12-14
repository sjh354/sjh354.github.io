use axum::{body::Body, http::Request};
use sea_orm::Database;
use sea_orm_migration::MigratorTrait;
use tower::ServiceExt;

#[tokio::test]
async fn health_and_media() {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL for the dev database");
    let db = Database::connect(url).await.unwrap();
    migration::Migrator::up(&db, None).await.unwrap();

    let dir = std::env::temp_dir().join("blog-media-test");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "hi").unwrap();
    let app = blog::router(db, dir);

    let res = app
        .clone()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    let res = app
        .oneshot(Request::get("/media/a.txt").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}
