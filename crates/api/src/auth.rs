//! User authentication via Discord OAuth2.
//!
//! Implements the authorization-code flow with server-side session
//! management: CSRF-protected state parameter, hashed session tokens in
//! the database, HttpOnly session cookie.

use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use chrono::{Duration, Utc};
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tracing::{info, warn};
use uuid::Uuid;

use secrecy::ExposeSecret;
use shared::config::Config;
use shared::error::{AppError, Result};

use crate::AppState;

/// Resolves the OAuth2 redirect URI.
///
/// The configured `OAUTH2_REDIRECT_URI` takes precedence; otherwise the URI
/// is derived from the request's Host header (`http://<host>/auth/callback`),
/// which is the normal case for a LAN-only dashboard. Discord requires the
/// registered redirect URI to match exactly, so a spoofed Host header cannot
/// complete a login anyway.
fn resolve_redirect_uri(config: &Config, host: Option<&axum::http::HeaderValue>) -> Option<String> {
    if let Some(uri) = config.oauth2_redirect_uri.as_ref() {
        return Some(uri.clone());
    }
    let host = host?.to_str().ok()?;
    if host.is_empty() {
        return None;
    }
    Some(format!("http://{host}/auth/callback"))
}

/// Discord OAuth2 token endpoint response.
#[allow(dead_code)] // Not every field is consumed yet (refresh flow, phase 8).
#[derive(Debug, Deserialize)]
struct DiscordToken {
    access_token: String,
    token_type: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: String,
}

/// Discord user info from `/users/@me`.
#[derive(Debug, Deserialize, Serialize)]
pub struct DiscordUser {
    pub id: String,
    pub username: String,
    pub avatar: Option<String>,
    pub email: Option<String>,
    pub verified: Option<bool>,
}

/// Hashes a token for storage (SHA-256, hex).
#[must_use]
pub fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Generates a random state token for the OAuth2 CSRF check
/// (32 random bytes → 64 hex chars, 256 bits of entropy).
#[must_use]
pub fn generate_state_token() -> String {
    let mut rng = rand::rng();
    (0..32)
        .map(|_| format!("{:02x}", rng.random::<u8>()))
        .collect()
}

/// Builds a JSON error response for auth failures.
fn auth_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// Builds a `401 Unauthorized` JSON rejection (used by the session extractor).
#[must_use]
pub fn unauthorized(message: &str) -> Response {
    auth_error(StatusCode::UNAUTHORIZED, message)
}

/// `GET /auth/login`: redirects to the Discord OAuth2 authorize URL.
pub async fn login(headers: HeaderMap, State(state): State<AppState>) -> Response {
    let Some(client_id) = state.config.oauth2_client_id.as_ref() else {
        warn!("oauth2_client_id not configured");
        return auth_error(StatusCode::SERVICE_UNAVAILABLE, "OAuth2 is not configured");
    };
    let Some(redirect_uri) = resolve_redirect_uri(&state.config, headers.get(header::HOST)) else {
        warn!("redirect URI not configured and not derivable from request");
        return auth_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "OAuth2 redirect URI is not configured",
        );
    };

    let state_token = generate_state_token();
    let cookie = format!("oauth_state={state_token}; HttpOnly; SameSite=Lax; Max-Age=600; Path=/");

    let url = format!(
        "https://discord.com/api/oauth2/authorize?client_id={client_id}&redirect_uri={}&response_type=code&scope=identify&state={state_token}",
        urlencoding::encode(&redirect_uri)
    );

    info!("redirecting to discord oauth2");
    let mut response = Redirect::to(&url).into_response();
    match header::HeaderValue::from_str(&cookie) {
        Ok(value) => {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
        Err(e) => warn!(error = %e, "invalid state cookie value"),
    }
    response
}

/// `GET /auth/callback`: validates state, exchanges the code, creates a session.
pub async fn callback(
    State(state): State<AppState>,
    cookie_header: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let query: std::collections::HashMap<String, String> =
        serde_urlencoded::from_str(query.as_deref().unwrap_or_default()).unwrap_or_default();

    let Some(code) = query.get("code") else {
        // Discord reports failures (e.g. user denial) via an `error` parameter.
        let discord_error = query.get("error").map(String::as_str).unwrap_or("none");
        warn!(discord_error, "oauth callback without code");
        return auth_error(
            StatusCode::BAD_REQUEST,
            &format!("missing code (discord error: {discord_error})"),
        );
    };
    let Some(returned_state) = query.get("state") else {
        return auth_error(StatusCode::BAD_REQUEST, "missing state");
    };

    // CSRF check: the state query parameter must match the oauth_state cookie.
    let expected_state = cookie_header
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|pair| {
                let mut parts = pair.splitn(2, '=');
                match (parts.next(), parts.next()) {
                    (Some(k), Some(v)) if k.trim() == "oauth_state" => Some(v.trim().to_string()),
                    _ => None,
                }
            })
        });

    match &expected_state {
        Some(expected) if expected == returned_state => {}
        _ => {
            warn!("oauth state mismatch (CSRF protection)");
            return auth_error(StatusCode::FORBIDDEN, "invalid state token");
        }
    }

    let Some(redirect_uri) = resolve_redirect_uri(&state.config, cookie_header.get(header::HOST))
    else {
        warn!("redirect URI not configured and not derivable from request");
        return auth_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "OAuth2 redirect URI is not configured",
        );
    };

    let token = match exchange_code(&state, code, &redirect_uri).await {
        Ok(t) => t,
        Err(e) => {
            warn!(error = %e, "token exchange failed");
            return auth_error(StatusCode::UNAUTHORIZED, "token exchange failed");
        }
    };

    let user = match fetch_user(&state, &token.access_token).await {
        Ok(u) => u,
        Err(e) => {
            warn!(error = %e, "user fetch failed");
            return auth_error(StatusCode::UNAUTHORIZED, "user fetch failed");
        }
    };

    let user_id = match upsert_user(&state, &user).await {
        Ok(id) => id,
        Err(e) => {
            warn!(error = %e, "user upsert failed");
            return auth_error(StatusCode::INTERNAL_SERVER_ERROR, "user upsert failed");
        }
    };

    let session_token = match create_session(&state, user_id).await {
        Ok(t) => t,
        Err(e) => {
            warn!(error = %e, "session creation failed");
            return auth_error(StatusCode::INTERNAL_SERVER_ERROR, "session creation failed");
        }
    };

    // Cookies cannot be set reliably in this response: it is the target of a
    // cross-site redirect chain from discord.com, and browsers withhold
    // cookies set in that context. Instead, the session token is handed to
    // the SPA via a URL fragment (never sent to the server, never logged).
    // The SPA then claims it by POSTing to /api/v1/session/claim — a
    // same-origin fetch whose response can set the HttpOnly cookie safely.
    let landing_uri = format!("/#login={session_token}");

    info!(discord_user_id = %user.id, username = %user.username, "user logged in");

    Redirect::to(&landing_uri).into_response()
}

/// Exchanges an authorization code for an access token.
async fn exchange_code(state: &AppState, code: &str, redirect_uri: &str) -> Result<DiscordToken> {
    let client_id = state
        .config
        .oauth2_client_id
        .as_ref()
        .ok_or_else(|| AppError::Config("oauth2_client_id missing".into()))?;

    let client_secret = state
        .config
        .oauth2_client_secret
        .as_ref()
        .ok_or_else(|| AppError::Config("oauth2_client_secret missing".into()))?;

    let resp = state
        .http
        .post("https://discord.com/api/oauth2/token")
        .form(&[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.expose_secret()),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
        ])
        .send()
        .await
        .map_err(|e| AppError::subsystem("discord-oauth", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(AppError::Config(format!(
            "discord token exchange failed: {status} {text}"
        )));
    }

    let token: DiscordToken = resp
        .json()
        .await
        .map_err(|e| AppError::subsystem("discord-oauth", e))?;

    Ok(token)
}

/// Fetches the authenticated user's Discord profile.
async fn fetch_user(state: &AppState, access_token: &str) -> Result<DiscordUser> {
    let resp = state
        .http
        .get("https://discord.com/api/users/@me")
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| AppError::subsystem("discord-api", e))?;

    if !resp.status().is_success() {
        let status = resp.status();
        return Err(AppError::Config(format!(
            "discord user fetch failed: {status}"
        )));
    }

    let user: DiscordUser = resp
        .json()
        .await
        .map_err(|e| AppError::subsystem("discord-api", e))?;

    Ok(user)
}

/// Upserts a dashboard user from Discord info.
async fn upsert_user(state: &AppState, user: &DiscordUser) -> Result<i64> {
    let discord_id: i64 = user
        .id
        .parse()
        .map_err(|_| AppError::Config(format!("invalid discord user id: {}", user.id)))?;

    // Try to find existing user.
    let existing: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM dashboard_user WHERE discord_user_id = ?")
            .bind(discord_id)
            .fetch_optional(state.pool.as_ref())
            .await
            .map_err(|e| AppError::subsystem("db", e))?;

    if let Some((id,)) = existing {
        // Update username/avatar.
        sqlx::query("UPDATE dashboard_user SET username = ?, avatar_hash = ?, last_login_at = ? WHERE id = ?")
            .bind(&user.username)
            .bind(&user.avatar)
            .bind(Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .bind(id)
            .execute(state.pool.as_ref())
            .await
            .map_err(|e| AppError::subsystem("db", e))?;

        return Ok(id);
    }

    // Insert new user.
    let id: (i64,) = sqlx::query_as(
        "INSERT INTO dashboard_user (discord_user_id, username, avatar_hash) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(discord_id)
    .bind(&user.username)
    .bind(&user.avatar)
    .fetch_one(state.pool.as_ref())
    .await
    .map_err(|e| AppError::subsystem("db", e))?;

    Ok(id.0)
}

/// Creates a new session for the user.
async fn create_session(state: &AppState, user_id: i64) -> Result<String> {
    let session_token = Uuid::new_v4().to_string();
    let token_hash = hash_token(&session_token);
    let expires_at = Utc::now() + Duration::hours(12);

    sqlx::query("INSERT INTO session (id, user_id, expires_at, ip) VALUES (?, ?, ?, ?)")
        .bind(&token_hash)
        .bind(user_id)
        .bind(expires_at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .bind("127.0.0.1") // TODO: extract real IP from request
        .execute(state.pool.as_ref())
        .await
        .map_err(|e| AppError::subsystem("db", e))?;

    Ok(session_token)
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn hash_token_is_deterministic_and_hex() {
        let hash = hash_token("some-session-token");
        assert_eq!(hash, hash_token("some-session-token"));
        assert_eq!(hash.len(), 64); // SHA-256 hex
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn different_tokens_hash_differently() {
        assert_ne!(hash_token("token-a"), hash_token("token-b"));
    }

    #[test]
    fn state_tokens_are_random_and_well_formed() {
        let a = generate_state_token();
        let b = generate_state_token();
        assert_eq!(a.len(), 64); // 32 bytes as hex
        assert_eq!(b.len(), 64);
        assert_ne!(a, b); // 256 bits of randomness: collisions are not expected
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    fn test_config(redirect: Option<String>) -> Config {
        let mut env = std::collections::HashMap::from([
            ("DATABASE_URL".to_string(), "sqlite::memory:".to_string()),
            ("DISCORD_TOKEN".to_string(), "token".to_string()),
        ]);
        if let Some(r) = redirect {
            env.insert("OAUTH2_REDIRECT_URI".to_string(), r);
        }
        Config::from_env_source(|k| env.get(k).cloned()).unwrap()
    }

    #[test]
    fn redirect_uri_prefers_explicit_config() {
        let config = test_config(Some("https://bot.lan/auth/callback".to_string()));
        assert_eq!(
            resolve_redirect_uri(&config, None),
            Some("https://bot.lan/auth/callback".to_string())
        );
    }

    #[test]
    fn redirect_uri_derived_from_host_header() {
        let config = test_config(None);
        let host = axum::http::HeaderValue::from_str("192.168.1.10:8080").unwrap();
        assert_eq!(
            resolve_redirect_uri(&config, Some(&host)),
            Some("http://192.168.1.10:8080/auth/callback".to_string())
        );
    }

    #[test]
    fn redirect_uri_unresolvable_without_host_or_config() {
        let config = test_config(None);
        assert_eq!(resolve_redirect_uri(&config, None), None);

        let empty = axum::http::HeaderValue::from_str("").unwrap();
        assert_eq!(resolve_redirect_uri(&config, Some(&empty)), None);
    }
}
