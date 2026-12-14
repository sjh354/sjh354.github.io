use std::process::{Command, Stdio};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{body::Body, http::Request, routing::get, Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use blog::auth::AccessConfig;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use sea_orm_migration::MigratorTrait;
use serde_json::json;
use tower::ServiceExt;

fn openssl(args: &[&str], input: Option<&[u8]>) -> Vec<u8> {
    let mut child = Command::new("openssl")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("openssl is needed for this test");
    if let Some(input) = input {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    out.stdout
}

struct Key {
    pem: Vec<u8>,
    jwk: serde_json::Value,
}

fn new_key(kid: &str) -> Key {
    let pem = openssl(&["genrsa", "2048"], None);
    let modulus = String::from_utf8(openssl(&["rsa", "-noout", "-modulus"], Some(&pem))).unwrap();
    let hex = modulus.trim().trim_start_matches("Modulus=");
    let n: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    Key {
        jwk: json!({"kid": kid, "kty": "RSA", "alg": "RS256", "use": "sig",
                    "e": URL_SAFE_NO_PAD.encode([1, 0, 1]), "n": URL_SAFE_NO_PAD.encode(n)}),
        pem,
    }
}

fn token(key: &Key, kid: &str, iss: &str, aud: &str, email: &str, exp_in: i64) -> String {
    let mut header = Header::new(jsonwebtoken::Algorithm::RS256);
    header.kid = Some(kid.into());
    let exp = chrono::Utc::now().timestamp() + exp_in;
    encode(
        &header,
        &json!({"iss": iss, "aud": [aud], "email": email, "exp": exp, "iat": exp - 3600}),
        &EncodingKey::from_rsa_pem(&key.pem).unwrap(),
    )
    .unwrap()
}

struct Res {
    status: u16,
    location: String,
    cookie: String,
    body: String,
}

async fn send(app: &blog::App, req: Request<Body>) -> Res {
    let res = app.clone().oneshot(req).await.unwrap();
    let h = |n: &str| {
        res.headers()
            .get(n)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    };
    let (status, location, cookie) = (res.status().as_u16(), h("location"), h("set-cookie"));
    let body = res.into_body().collect().await.unwrap().to_bytes();
    Res {
        status,
        location,
        cookie,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

fn get_req(path: &str, cookie: &str) -> Request<Body> {
    Request::get(path)
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap()
}

fn form(path: &str, cookie: &str, body: &str) -> Request<Body> {
    Request::post(path)
        .header("cookie", cookie)
        .header("host", "localhost")
        .header("origin", "http://localhost")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn multipart(path: &str, cookie: &str, fields: &[(&str, &[u8])]) -> Request<Body> {
    let mut body = Vec::new();
    for (name, value) in fields {
        let file = if *name == "file" || *name == "thumbnail" {
            "; filename=\"x\""
        } else {
            ""
        };
        body.extend_from_slice(
            format!("--BOUNDARY\r\ncontent-disposition: form-data; name=\"{name}\"{file}\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(value);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--BOUNDARY--\r\n");
    Request::post(path)
        .header("cookie", cookie)
        .header("content-type", "multipart/form-data; boundary=BOUNDARY")
        .body(Body::from(body))
        .unwrap()
}

async fn count(db: &DatabaseConnection, sql: &str) -> i64 {
    let row = db
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            sql,
        ))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

async fn slug_of(db: &DatabaseConnection, id: i64) -> String {
    let row = db
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT slug FROM posts WHERE id = $1",
            [id.into()],
        ))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<String>(0).unwrap()
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

#[tokio::test]
async fn admin_flow() {
    let url =
        std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL for a disposable database");
    let db = Database::connect(url).await.unwrap();
    blog::migration::Migrator::up(&db, None).await.unwrap();
    db.execute_unprepared("TRUNCATE posts, projects, sessions, books RESTART IDENTITY CASCADE;")
        .await
        .unwrap();

    let key = new_key("good");
    let stranger = new_key("good");
    let jwks = json!({"keys": [key.jwk.clone()]});
    let certs = Router::new().route(
        "/cdn-cgi/access/certs",
        get(move || {
            let jwks = jwks.clone();
            async move { Json(jwks) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, certs).await.unwrap() });

    let media: PathBuf =
        std::env::temp_dir().join(format!("blog-admin-test-{}", std::process::id()));
    let app = blog::app(
        db.clone(),
        blog::Config {
            media: media.clone(),
            assets: std::env::temp_dir(),
            books: std::env::temp_dir().join("blog-test-books"),
            github_api: "http://127.0.0.1:9".into(),
            access: Some(AccessConfig {
                certs_url: format!("{issuer}/cdn-cgi/access/certs"),
                issuer: issuer.clone(),
                audience: "aud-tag".into(),
                emails: vec!["me@example.com".into()],
            }),
            dev_login: None,
        },
    );

    assert_eq!(send(&app, get_req("/admin", "")).await.status, 404);
    assert_eq!(send(&app, get_req("/login", "")).await.status, 404);
    let login = |t: String| {
        Request::get("/login")
            .header("cf-access-jwt-assertion", t)
            .body(Body::empty())
            .unwrap()
    };
    for bad in [
        token(&key, "good", &issuer, "other-aud", "me@example.com", 600),
        token(
            &key,
            "good",
            "https://evil.example",
            "aud-tag",
            "me@example.com",
            600,
        ),
        token(&key, "good", &issuer, "aud-tag", "someone@example.com", 600),
        token(&key, "good", &issuer, "aud-tag", "me@example.com", -600),
        token(&stranger, "good", &issuer, "aud-tag", "me@example.com", 600),
        token(&key, "missing", &issuer, "aud-tag", "me@example.com", 600),
    ] {
        let res = send(&app, login(bad)).await;
        assert_eq!((res.status, res.cookie.as_str()), (404, ""));
    }
    assert_eq!(count(&db, "SELECT count(*) FROM sessions").await, 0);

    let res = send(
        &app,
        login(token(
            &key,
            "good",
            &issuer,
            "aud-tag",
            "Me@Example.com",
            600,
        )),
    )
    .await;
    assert_eq!((res.status, res.location.as_str()), (303, "/admin"));
    assert!(
        res.cookie.contains("HttpOnly")
            && res.cookie.contains("SameSite=Lax")
            && res.cookie.contains("Secure")
    );
    let cookie = res.cookie.split(';').next().unwrap().to_string();

    let res = send(&app, get_req("/admin", &cookie)).await;
    assert!(res.status == 200 && res.body.contains("Posts (0)"));
    assert_eq!(
        send(&app, get_req("/login", &cookie)).await.location,
        "/admin"
    );
    assert_eq!(
        send(&app, get_req("/admin/posts/new", &cookie))
            .await
            .status,
        200
    );

    let post = "title=Hello+%3Cworld%3E&slug=ignored&category=%EA%B0%9C%EB%B0%9C&tags=Rust%2C+Web_Dev&description=d&published_at=2026-01-02T09%3A30&body_md=%23+Hi%0D%0A%0D%0Atext";
    let mut evil = form("/admin/posts", &cookie, post);
    evil.headers_mut()
        .insert("origin", "https://evil.example".parse().unwrap());
    assert_eq!(send(&app, evil).await.status, 403);
    assert_eq!(send(&app, form("/admin/posts", "", post)).await.status, 404);

    let res = send(&app, form("/admin/posts", &cookie, post)).await;
    assert_eq!(
        (res.status, res.location.as_str()),
        (303, "/admin/posts/1?saved=1")
    );
    let slug = slug_of(&db, 1).await;
    assert_eq!(slug, "2026-01-02-hello-world");
    let url = format!("/blog/{slug}/");
    let res = send(&app, get_req(&url, "")).await;
    assert!(
        res.status == 200
            && res.body.contains(r#"<h1 id="hi">Hi"#)
            && res.body.contains("Hello &#60;world&#62;")
    );
    assert!(res.body.contains(r#"href="/blog/tag/web-dev/""#));
    assert_eq!(count(&db, "SELECT count(*) FROM post_revisions").await, 1);

    let untitled = send(&app, form("/admin/posts", &cookie, "title=+&body_md=x")).await;
    assert!(untitled.status == 422 && untitled.body.contains("제목을 입력하세요"));
    let same = send(&app, form("/admin/posts", &cookie, post)).await;
    assert_eq!(same.location, "/admin/posts/2?saved=1");
    assert_eq!(slug_of(&db, 2).await, "2026-01-02-hello-world-2");
    let korean = "title=%EB%85%BC%EB%AC%B8+%EB%A6%AC%EB%B7%B0%3F&published_at=2026-03-04T10%3A00";
    send(&app, form("/admin/posts", &cookie, korean)).await;
    assert_eq!(slug_of(&db, 3).await, "2026-03-04-논문-리뷰");
    let res = send(
        &app,
        get_req(
            "/blog/2026-03-04-%EB%85%BC%EB%AC%B8-%EB%A6%AC%EB%B7%B0/",
            "",
        ),
    )
    .await;
    assert_eq!(res.status, 200);
    send(&app, form("/admin/posts/2/delete", &cookie, "")).await;
    send(&app, form("/admin/posts/3/delete", &cookie, "")).await;

    let draft = "title=Hello&slug=changed&published_at=&body_md=changed";
    assert_eq!(
        send(&app, form("/admin/posts/1", &cookie, draft))
            .await
            .status,
        303
    );
    assert_eq!(send(&app, get_req(&url, "")).await.status, 404);
    assert_eq!(slug_of(&db, 1).await, slug);
    assert_eq!(count(&db, "SELECT count(*) FROM post_revisions").await, 2);
    let res = send(&app, get_req("/admin/posts/1?saved=1", &cookie)).await;
    assert!(res.body.contains("저장했습니다") && res.body.contains(">changed</textarea>"));

    let res = send(&app, multipart("/admin/upload", &cookie, &[("file", PNG)])).await;
    assert_eq!(res.status, 200);
    let uploaded: serde_json::Value = serde_json::from_str(&res.body).unwrap();
    let path = uploaded["url"].as_str().unwrap();
    assert!(path.starts_with("/media/uploads/") && path.ends_with(".png"));
    assert!(media.join(path.trim_start_matches("/media/")).exists());
    assert_eq!(send(&app, get_req(path, "")).await.status, 200);
    let svg = send(
        &app,
        multipart(
            "/admin/upload",
            &cookie,
            &[("file", b"<svg onload=alert(1)>")],
        ),
    )
    .await;
    assert_eq!(svg.status, 400);

    let res = send(
        &app,
        multipart(
            "/admin/projects",
            &cookie,
            &[
                ("title", b"Proj <x>"),
                ("url", b"https://example.com"),
                ("repo_url", b"https://github.com/u/proj"),
                ("description", b"plain *text*"),
                ("thumbnail", PNG),
            ],
        ),
    )
    .await;
    assert_eq!(
        (res.status, res.location.as_str()),
        (303, "/admin/projects/1?saved=1")
    );
    let main = send(&app, get_req("/", "")).await.body;
    assert!(
        main.contains("Proj &#60;x&#62;")
            && main.contains("plain *text*")
            && main.contains(r#"<img src="/media/projects/"#)
            && main.contains(r#"<a class="repo" href="https://github.com/u/proj">[code]</a>"#)
    );
    let js = send(
        &app,
        multipart(
            "/admin/projects/1",
            &cookie,
            &[("title", b"P"), ("url", b"javascript:alert(1)")],
        ),
    )
    .await;
    assert_eq!(js.status, 422);
    let js_repo = send(
        &app,
        multipart(
            "/admin/projects/1",
            &cookie,
            &[("title", b"P"), ("repo_url", b"javascript:alert(1)")],
        ),
    )
    .await;
    assert_eq!(js_repo.status, 422);
    let removed = send(
        &app,
        multipart(
            "/admin/projects/1",
            &cookie,
            &[("title", b"P"), ("url", b""), ("remove_thumbnail", b"on")],
        ),
    )
    .await;
    assert_eq!(removed.status, 303);
    assert!(!send(&app, get_req("/", ""))
        .await
        .body
        .contains("/media/projects/"));

    let second = send(
        &app,
        multipart("/admin/projects", &cookie, &[("title", b"Second")]),
    )
    .await;
    assert_eq!(second.location, "/admin/projects/2?saved=1");
    let main = send(&app, get_req("/", "")).await.body;
    assert!(main.find("2.1&nbsp; P").unwrap() < main.find("2.2&nbsp; Second").unwrap());
    let reorder = send(&app, form("/admin/projects/order", &cookie, "ids=2%2C1")).await;
    assert_eq!(reorder.status, 204);
    let main = send(&app, get_req("/", "")).await.body;
    assert!(main.contains("2.1&nbsp; Second") && main.contains("2.2&nbsp; P"));
    let admin = send(&app, get_req("/admin", &cookie)).await.body;
    assert!(admin.find(r#"data-id="2""#).unwrap() < admin.find(r#"data-id="1""#).unwrap());
    assert_eq!(
        send(&app, form("/admin/projects/order", &cookie, "ids=2%2Cx"))
            .await
            .status,
        400
    );
    assert_eq!(
        send(&app, form("/admin/projects/order", "", "ids=1%2C2"))
            .await
            .status,
        404
    );

    assert_eq!(
        send(&app, form("/admin/posts/1/delete", &cookie, ""))
            .await
            .status,
        303
    );
    assert_eq!(count(&db, "SELECT count(*) FROM posts").await, 0);
    assert_eq!(count(&db, "SELECT count(*) FROM post_revisions").await, 0);

    let res = send(&app, form("/admin/logout", &cookie, "")).await;
    assert!(res.status == 303 && res.cookie.contains("Max-Age=0"));
    assert_eq!(send(&app, get_req("/admin", &cookie)).await.status, 404);
    assert_eq!(count(&db, "SELECT count(*) FROM sessions").await, 0);

    let asset: Arc<Mutex<Vec<u8>>> = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let github = format!("http://{}", listener.local_addr().unwrap());
    let served = asset.clone();
    let base = github.clone();
    let fake = Router::new()
        .route(
            "/repos/sjh354/notes/releases/latest",
            get(move || {
                let base = base.clone();
                async move {
                    Json(json!({
                        "tag_name": "v1",
                        "assets": [
                            {"name": "other.zip", "size": 1, "browser_download_url": format!("{base}/nope")},
                            {"name": "book.tar.gz", "size": 10, "browser_download_url": format!("{base}/dl")}
                        ]
                    }))
                }
            }),
        )
        .route(
            "/dl",
            get(move || {
                let bytes = served.lock().unwrap().clone();
                async move { bytes }
            }),
        );
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
    *asset.lock().unwrap() = book_archive(&[
        ("index.html", "<title>My Notes</title>"),
        ("chapters/a.html", "chapter a"),
    ]);

    let books = media.join("books");
    let dev = blog::app(
        db.clone(),
        blog::Config {
            media,
            assets: std::env::temp_dir(),
            books: books.clone(),
            github_api: github,
            access: None,
            dev_login: Some("dev@example.com".into()),
        },
    );
    let res = send(&dev, get_req("/login", "")).await;
    assert_eq!(res.location, "/admin");
    let cookie = res.cookie.split(';').next().unwrap().to_string();

    let res = send(&dev, form("/admin/books", &cookie, "repo=sjh354/missing")).await;
    assert_eq!(res.status, 502);
    assert!(res.body.contains("note err"));
    let res = send(&dev, form("/admin/books", &cookie, "repo=bad%20name")).await;
    assert_eq!(res.status, 422);
    assert_eq!(count(&db, "SELECT count(*) FROM books").await, 0);

    let res = send(&dev, form("/admin/books", &cookie, "repo=sjh354%2Fnotes")).await;
    assert_eq!((res.status, res.location.as_str()), (303, "/admin#books"));
    assert!(send(&dev, get_req("/", ""))
        .await
        .body
        .contains(r#"<h3>4.1&nbsp; <a href="/books/notes/">My Notes</a></h3>"#));
    let res = send(&dev, get_req("/books/notes/", "")).await;
    assert!(res.status == 200 && res.body.contains("My Notes"));
    assert_eq!(
        send(&dev, get_req("/books/notes/chapters/a.html", ""))
            .await
            .body,
        "chapter a"
    );
    assert_eq!(
        send(&dev, get_req("/books/notes", "")).await.location,
        "/books/notes/"
    );
    assert_eq!(
        send(&dev, get_req("/books/.staging/", "")).await.status,
        404
    );
    assert_eq!(send(&dev, get_req("/cv/", "")).await.status, 200);
    assert_eq!(
        send(&dev, form("/admin/books", &cookie, "repo=other%2Fnotes"))
            .await
            .status,
        422
    );

    *asset.lock().unwrap() = book_archive(&[("index.html", "<title>Notes 2</title>")]);
    let res = send(&dev, form("/admin/books/1/sync", &cookie, "")).await;
    assert_eq!(res.status, 303);
    assert!(send(&dev, get_req("/admin", &cookie))
        .await
        .body
        .contains("Notes 2"));
    assert_eq!(
        send(&dev, get_req("/books/notes/chapters/a.html", ""))
            .await
            .status,
        404
    );

    *asset.lock().unwrap() = b"broken".to_vec();
    assert_eq!(
        send(&dev, form("/admin/books/1/sync", &cookie, ""))
            .await
            .status,
        502
    );
    assert!(send(&dev, get_req("/books/notes/", ""))
        .await
        .body
        .contains("Notes 2"));

    let res = send(&dev, form("/admin/books/1/delete", &cookie, "")).await;
    assert_eq!(res.status, 303);
    assert_eq!(count(&db, "SELECT count(*) FROM books").await, 0);
    assert!(!books.join("notes").exists());
    assert!(!send(&dev, get_req("/", "")).await.body.contains("BOOKS"));
}

fn book_archive(files: &[(&str, &str)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, body) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, path, body.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}
