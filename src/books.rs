use std::{
    path::{Component, Path},
    sync::LazyLock,
};

use axum::{
    extract::{Request, State},
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use regex::Regex;
use serde::Deserialize;
use tower::ServiceExt;
use tower_http::services::ServeDir;

use crate::{pages::not_found, AppState};

pub const ASSET: &str = "book.tar.gz";
const STAGING: &str = ".staging";
const MAX_ARCHIVE: u64 = 200 * 1024 * 1024;
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
const MAX_FILES: usize = 20_000;

static SYNC: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<title>(.*?)</title>").unwrap());

pub fn slug_of(repo: &str) -> Option<String> {
    let (owner, name) = repo.split_once('/')?;
    let valid = |s: &str, extra: &[char]| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || extra.contains(&c))
    };
    (valid(owner, &[]) && valid(name, &['.', '_']) && !name.starts_with('.'))
        .then(|| name.to_ascii_lowercase())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

pub struct Synced {
    pub tag: String,
    pub title: String,
}

pub async fn sync(state: &AppState, repo: &str, slug: &str) -> Result<Synced, String> {
    let _guard = SYNC.lock().await;
    let url = format!("{}/repos/{repo}/releases/latest", state.github_api);
    let res = state
        .http
        .get(&url)
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, repo, "release lookup failed");
            "GitHub에 연결하지 못했습니다.".to_string()
        })?;
    if res.status() == StatusCode::NOT_FOUND {
        return Err(format!("{repo}에 Release가 없습니다."));
    }
    if !res.status().is_success() {
        return Err(format!("GitHub가 {}로 응답했습니다.", res.status()));
    }
    let release: Release = res
        .json()
        .await
        .map_err(|_| "Release 정보를 읽지 못했습니다.".to_string())?;
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == ASSET)
        .ok_or_else(|| format!("Release {}에 {ASSET} 파일이 없습니다.", release.tag_name))?;
    if asset.size > MAX_ARCHIVE {
        return Err(format!("{ASSET} 파일이 200MB를 넘습니다."));
    }
    let staging = state.books.join(STAGING);
    tokio::fs::create_dir_all(&staging).await.map_err(io_err)?;
    let file = staging.join(format!("{slug}-{}.tar.gz", random_suffix()));
    let result = download(state, &asset.browser_download_url, &file).await;
    let title = match result {
        Ok(()) => {
            let books = state.books.clone();
            let target = slug.to_string();
            let archive = file.clone();
            tokio::task::spawn_blocking(move || install(&books, &target, &archive))
                .await
                .unwrap_or_else(|_| Err("압축을 풀지 못했습니다.".to_string()))
        }
        Err(e) => Err(e),
    };
    let _ = tokio::fs::remove_file(&file).await;
    Ok(Synced {
        tag: release.tag_name,
        title: title?,
    })
}

fn io_err(e: std::io::Error) -> String {
    tracing::error!(error = %e, "book install failed");
    "책 파일을 저장하지 못했습니다.".to_string()
}

async fn download(state: &AppState, url: &str, path: &Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let failed = |e: reqwest::Error| {
        tracing::warn!(error = %e, "book download failed");
        format!("{ASSET} 파일을 내려받지 못했습니다.")
    };
    let mut res = state
        .http
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(failed)?;
    let mut out = tokio::fs::File::create(path).await.map_err(io_err)?;
    let mut size = 0u64;
    while let Some(chunk) = res.chunk().await.map_err(failed)? {
        size += chunk.len() as u64;
        if size > MAX_ARCHIVE {
            return Err(format!("{ASSET} 파일이 200MB를 넘습니다."));
        }
        out.write_all(&chunk).await.map_err(io_err)?;
    }
    out.flush().await.map_err(io_err)?;
    Ok(())
}

fn random_suffix() -> String {
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).expect("random");
    hex::encode(bytes)
}

pub fn install(books: &Path, slug: &str, archive: &Path) -> Result<String, String> {
    let staging = books.join(STAGING);
    std::fs::create_dir_all(&staging).map_err(io_err)?;
    let fresh = staging.join(format!("{slug}-{}", random_suffix()));
    let file = std::fs::File::open(archive).map_err(io_err)?;
    let title = match unpack(file, &fresh).and_then(|()| title_of(&fresh, slug)) {
        Ok(t) => t,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&fresh);
            return Err(e);
        }
    };
    let live = books.join(slug);
    let old = staging.join(format!("{slug}-old-{}", random_suffix()));
    let had_old = live.exists();
    if had_old {
        std::fs::rename(&live, &old).map_err(io_err)?;
    }
    if let Err(e) = std::fs::rename(&fresh, &live) {
        if had_old {
            let _ = std::fs::rename(&old, &live);
        }
        let _ = std::fs::remove_dir_all(&fresh);
        return Err(io_err(e));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(title)
}

pub fn remove(books: &Path, slug: &str) -> Result<(), String> {
    let live = books.join(slug);
    if !live.exists() {
        return Ok(());
    }
    let staging = books.join(STAGING);
    std::fs::create_dir_all(&staging).map_err(io_err)?;
    let old = staging.join(format!("{slug}-old-{}", random_suffix()));
    std::fs::rename(&live, &old).map_err(io_err)?;
    std::fs::remove_dir_all(&old).map_err(io_err)
}

fn unpack(archive: impl std::io::Read, dest: &Path) -> Result<(), String> {
    let bad = |_| "압축 파일을 읽지 못했습니다.".to_string();
    std::fs::create_dir_all(dest).map_err(bad)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let (mut total, mut count) = (0u64, 0usize);
    for entry in tar.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        count += 1;
        if count > MAX_FILES {
            return Err("압축 파일 안의 파일이 너무 많습니다.".into());
        }
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err("압축 파일에는 파일과 폴더만 넣을 수 있습니다.".into());
        }
        let path = entry.path().map_err(bad)?.into_owned();
        if path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(format!(
                "압축 파일 안의 경로가 올바르지 않습니다: {}",
                path.display()
            ));
        }
        total += entry.header().size().map_err(bad)?;
        if total > MAX_UNPACKED {
            return Err("압축을 푼 크기가 1GB를 넘습니다.".into());
        }
        if !entry.unpack_in(dest).map_err(bad)? {
            return Err(format!(
                "압축 파일 안의 경로가 올바르지 않습니다: {}",
                path.display()
            ));
        }
    }
    Ok(())
}

fn title_of(dir: &Path, slug: &str) -> Result<String, String> {
    let html = std::fs::read_to_string(dir.join("index.html"))
        .map_err(|_| "압축 파일 맨 위에 index.html이 없습니다.".to_string())?;
    let title = TITLE
        .captures(&html)
        .map(|c| {
            c[1].trim()
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&")
        })
        .filter(|t| !t.is_empty());
    Ok(title.unwrap_or_else(|| slug.to_string()))
}

pub async fn serve(State(state): State<AppState>, req: Request) -> Response {
    let rest = req
        .uri()
        .path()
        .strip_prefix("/books/")
        .unwrap_or_default()
        .to_string();
    if rest.split('/').any(|seg| seg.starts_with('.')) {
        return not_found().await.into_response();
    }
    if !rest.contains('/') {
        return Redirect::permanent(&format!("/books/{rest}/")).into_response();
    }
    let Ok(uri) = format!("/{rest}").parse::<Uri>() else {
        return not_found().await.into_response();
    };
    let (mut parts, body) = req.into_parts();
    parts.uri = uri;
    let res = ServeDir::new(&state.books)
        .oneshot(Request::from_parts(parts, body))
        .await
        .into_response();
    if res.status() == StatusCode::NOT_FOUND {
        return not_found().await.into_response();
    }
    res
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn archive(dir: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            let name = header.as_gnu_mut().unwrap().name.as_mut();
            name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_cksum();
            tar.append(&header, *data).unwrap();
        }
        let path = dir.join(format!("{}.tar.gz", random_suffix()));
        std::fs::write(&path, tar.into_inner().unwrap().finish().unwrap()).unwrap();
        path
    }

    #[test]
    fn repo_names_become_slugs() {
        assert_eq!(
            slug_of("sjh354/AI-Engineering-Book").as_deref(),
            Some("ai-engineering-book")
        );
        assert_eq!(slug_of("a/b.c_d").as_deref(), Some("b.c_d"));
        for bad in [
            "noslash", "a/", "/b", "a/.git", "a/b/c", "a b/c", "a/..", "a_b/c",
        ] {
            assert_eq!(slug_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn installs_and_replaces_books() {
        let root = std::env::temp_dir().join(format!("blog-books-{}", random_suffix()));
        let books = root.join("books");
        std::fs::create_dir_all(&root).unwrap();
        let first = archive(
            &root,
            &[
                ("./index.html", b"<title>Book &amp; Notes</title>"),
                ("./chapters/a.html", b"a"),
            ],
        );
        assert_eq!(install(&books, "b", &first).unwrap(), "Book & Notes");
        assert!(books.join("b/chapters/a.html").exists());
        let second = archive(&root, &[("index.html", b"<html></html>")]);
        assert_eq!(install(&books, "b", &second).unwrap(), "b");
        assert!(!books.join("b/chapters").exists());
        assert_eq!(std::fs::read_dir(books.join(STAGING)).unwrap().count(), 0);

        let escape = archive(&root, &[("../evil.html", b"x")]);
        assert!(install(&books, "b", &escape).is_err());
        assert!(!books.join("evil.html").exists());
        let no_index = archive(&root, &[("other.html", b"x")]);
        assert!(install(&books, "b", &no_index)
            .unwrap_err()
            .contains("index.html"));
        let junk = root.join("junk.tar.gz");
        std::fs::write(&junk, b"not a tarball").unwrap();
        assert!(install(&books, "b", &junk).is_err());
        assert_eq!(
            std::fs::read_to_string(books.join("b/index.html")).unwrap(),
            "<html></html>"
        );
        assert_eq!(std::fs::read_dir(books.join(STAGING)).unwrap().count(), 0);
        remove(&books, "b").unwrap();
        assert!(!books.join("b").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
