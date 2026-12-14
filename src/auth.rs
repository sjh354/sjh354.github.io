use std::time::{Duration, Instant};

use axum::{
    extract::{FromRequestParts, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use chrono::Utc;
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::{entity::sessions, pages::not_found, AppState};

const COOKIE: &str = "blog_session";
const SESSION_DAYS: i64 = 14;
const JWT_HEADER: &str = "cf-access-jwt-assertion";

pub struct AccessConfig {
    pub issuer: String,
    pub certs_url: String,
    pub audience: String,
    pub emails: Vec<String>,
}

impl AccessConfig {
    pub fn from_env() -> Option<Self> {
        Self::new(
            &std::env::var("CF_ACCESS_TEAM_DOMAIN").ok()?,
            &std::env::var("CF_ACCESS_AUD").ok()?,
            &std::env::var("ADMIN_EMAILS").ok()?,
        )
    }

    fn new(team: &str, audience: &str, emails: &str) -> Option<Self> {
        let team = team.trim().trim_end_matches('/');
        let audience = audience.trim();
        let emails: Vec<String> = emails
            .split(',')
            .map(|e| e.trim().to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        if !team.starts_with("https://") || audience.is_empty() || emails.is_empty() {
            return None;
        }
        Some(Self {
            certs_url: format!("{team}/cdn-cgi/access/certs"),
            issuer: team.to_string(),
            audience: audience.to_string(),
            emails,
        })
    }
}

pub struct Access {
    config: AccessConfig,
    http: reqwest::Client,
    keys: Mutex<Option<(JwkSet, Instant)>>,
}

#[derive(Deserialize)]
struct Claims {
    email: String,
}

impl Access {
    pub fn new(config: AccessConfig) -> Self {
        Self {
            config,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .expect("http client"),
            keys: Mutex::new(None),
        }
    }

    async fn key(&self, kid: &str) -> anyhow::Result<DecodingKey> {
        let mut cached = self.keys.lock().await;
        let fresh = |at: &Instant| at.elapsed() < Duration::from_secs(3600);
        let has_kid = |set: &JwkSet| set.find(kid).is_some();
        let usable = matches!(&*cached, Some((set, at)) if fresh(at) && has_kid(set));
        let recently = matches!(&*cached, Some((_, at)) if at.elapsed() < Duration::from_secs(30));
        if !usable && !recently {
            let set: JwkSet = self
                .http
                .get(&self.config.certs_url)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            *cached = Some((set, Instant::now()));
        }
        let (set, _) = cached.as_ref().ok_or_else(|| anyhow::anyhow!("no keys"))?;
        let jwk = set
            .find(kid)
            .ok_or_else(|| anyhow::anyhow!("unknown key id"))?;
        Ok(DecodingKey::from_jwk(jwk)?)
    }

    pub async fn verify(&self, token: &str) -> anyhow::Result<String> {
        let kid = decode_header(token)?
            .kid
            .ok_or_else(|| anyhow::anyhow!("token without key id"))?;
        let key = self.key(&kid).await?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&self.config.audience]);
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_required_spec_claims(&["exp", "aud", "iss"]);
        let email = decode::<Claims>(token, &key, &validation)?
            .claims
            .email
            .to_lowercase();
        if !self.config.emails.contains(&email) {
            anyhow::bail!("email not allowed");
        }
        Ok(email)
    }
}

fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
}

async fn session_email(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let token = session_token(headers)?;
    sessions::Entity::find_by_id(hash(&token))
        .filter(sessions::Column::ExpiresAt.gt(Utc::now()))
        .one(&state.db)
        .await
        .ok()
        .flatten()
        .map(|s| s.email)
}

fn same_origin(parts: &Parts) -> bool {
    let Some(origin) = parts.headers.get(header::ORIGIN) else {
        return true;
    };
    let host = parts
        .headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok());
    let origin = origin.to_str().ok().and_then(|o| o.split_once("://"));
    matches!((origin, host), (Some((_, o)), Some(h)) if o == h)
}

pub struct Admin {
    pub email: String,
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        if parts.method != Method::GET && parts.method != Method::HEAD && !same_origin(parts) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        match session_email(state, &parts.headers).await {
            Some(email) => Ok(Admin { email }),
            None => Err(not_found().await.into_response()),
        }
    }
}

async fn start_session(state: &AppState, email: String) -> anyhow::Result<Response> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("random: {e}"))?;
    let token = hex::encode(bytes);
    let now = Utc::now();
    sessions::Entity::delete_many()
        .filter(sessions::Column::ExpiresAt.lte(now))
        .exec(&state.db)
        .await?;
    sessions::ActiveModel {
        token_hash: Set(hash(&token)),
        email: Set(email),
        created_at: Set(now.into()),
        expires_at: Set((now + chrono::Duration::days(SESSION_DAYS)).into()),
    }
    .insert(&state.db)
    .await?;
    let cookie = format!(
        "{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={}",
        SESSION_DAYS * 86400
    );
    let mut res = Redirect::to("/admin").into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie)?);
    Ok(res)
}

pub async fn login(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if session_email(&state, &headers).await.is_some() {
        return Redirect::to("/admin").into_response();
    }
    let email = if let Some(email) = state.dev_login.clone() {
        Some(email)
    } else if let (Some(access), Some(token)) = (
        state.access.as_ref(),
        headers.get(JWT_HEADER).and_then(|v| v.to_str().ok()),
    ) {
        match access.verify(token).await {
            Ok(email) => Some(email),
            Err(e) => {
                tracing::warn!(error = %e, "access token rejected");
                None
            }
        }
    } else {
        None
    };
    let Some(email) = email else {
        return not_found().await.into_response();
    };
    match start_session(&state, email).await {
        Ok(res) => res,
        Err(e) => {
            tracing::error!(error = %e, "session start failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn logout(State(state): State<AppState>, _admin: Admin, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers) {
        let _ = sessions::Entity::delete_by_id(hash(&token))
            .exec(&state.db)
            .await;
    }
    let mut res = Redirect::to("/").into_response();
    res.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static(
            "blog_session=; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=0",
        ),
    );
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_partial_settings_disable_login() {
        assert!(AccessConfig::new("", "aud", "me@example.com").is_none());
        assert!(
            AccessConfig::new("https://t.cloudflareaccess.com", "", "me@example.com").is_none()
        );
        assert!(AccessConfig::new("https://t.cloudflareaccess.com", "aud", " , ").is_none());
        assert!(
            AccessConfig::new("http://t.cloudflareaccess.com", "aud", "me@example.com").is_none()
        );
        let c = AccessConfig::new(
            "https://t.cloudflareaccess.com/",
            "aud",
            "Me@Example.com, b@x.io",
        )
        .unwrap();
        assert_eq!(c.issuer, "https://t.cloudflareaccess.com");
        assert_eq!(
            c.certs_url,
            "https://t.cloudflareaccess.com/cdn-cgi/access/certs"
        );
        assert_eq!(c.emails, ["me@example.com", "b@x.io"]);
    }
}
