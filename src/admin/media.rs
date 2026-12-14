use std::path::Path;

use axum::{
    extract::{Multipart, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;

use crate::{auth::Admin, AppState};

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

pub(super) async fn save_image(
    media: &Path,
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
