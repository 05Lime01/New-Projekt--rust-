//! API keys for external integrations (Phase 8, spec §8/§13).
//!
//! Keys are stored as SHA-256 hashes only (the plaintext key is shown once
//! at creation). Each key carries a scope list and an optional guild
//! restriction. External endpoints live under `/api/v1/external/*` and
//! authenticate via the `X-API-Key` header.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::Rng;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::servers::{discord_user_id, is_owner};
use crate::{AppState, Session};

/// Valid scopes for API keys. Unknown scopes are rejected at creation.
pub const VALID_SCOPES: &[&str] = &[
    "servers:read",
    "moderation:read",
    "tickets:read",
    "stats:read",
];

/// Hashes a plaintext API key (SHA-256, hex) – same scheme as sessions.
#[must_use]
pub fn hash_api_key(key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(key.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Generates a new plaintext API key: `dbk_` + 32 random bytes (hex).
#[must_use]
pub fn generate_api_key() -> String {
    let mut rng = rand::rng();
    let bytes: [u8; 32] = std::array::from_fn(|_| rng.random::<u8>());
    format!("dbk_{}", hex_encode(&bytes))
}

/// Lowercase hex encoding.
#[must_use]
pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Current UTC timestamp in the project's RFC-3339 format.
#[must_use]
pub fn now_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// `403` response with a JSON error body.
pub(crate) fn api_forbidden(msg: &str) -> Response {
    warn!(error = msg, "api request rejected");
    (StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response()
}

/// Shared owner check.
pub(crate) async fn is_owner_user(state: &AppState, user_id: i64) -> bool {
    discord_user_id(state.pool.as_ref(), user_id)
        .await
        .is_some_and(|d| is_owner(&state.config, d))
}

/// Authenticated API key for external routes.
#[derive(Debug, Clone)]
pub struct KeyInfo {
    pub id: i64,
    pub name: String,
    pub scopes: Vec<String>,
    /// `Some(guild_id)`: key is restricted to a single guild.
    pub guild_id: Option<i64>,
}

/// Validates an `X-API-Key` header value against the database.
///
/// Rejects missing, unknown, revoked and expired keys plus insufficient
/// scopes, and records usage (`last_used_at`) fire-and-forget.
pub async fn authenticate_key(
    header_value: Option<&str>,
    scope: &str,
    pool: &SqlitePool,
) -> Result<KeyInfo, Response> {
    let key = header_value
        .filter(|v| !v.is_empty())
        .ok_or_else(|| api_forbidden("missing X-API-Key header"))?;

    let row: Option<(i64, String, String, Option<i64>)> = sqlx::query_as(
        "SELECT id, name, scopes, guild_id FROM api_key
         WHERE key_hash = ? AND revoked_at IS NULL
           AND (expires_at IS NULL OR expires_at > ?)",
    )
    .bind(hash_api_key(key))
    .bind(now_utc())
    .fetch_optional(pool)
    .await
    .map_err(|e| {
        warn!(error = %e, "api key lookup failed");
        crate::auth::unauthorized("database error")
    })?;

    let Some((id, name, scopes_json, guild_id)) = row else {
        return Err(api_forbidden("invalid or expired API key"));
    };

    let scopes: Vec<String> = scopes_json
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if !scopes.iter().any(|s| s == scope) {
        return Err(api_forbidden(&format!("API key lacks scope '{scope}'")));
    }

    let pool2 = pool.clone();
    tokio::spawn(async move {
        let _ = sqlx::query("UPDATE api_key SET last_used_at = ? WHERE id = ?")
            .bind(now_utc())
            .bind(id)
            .execute(&pool2)
            .await;
    });

    Ok(KeyInfo {
        id,
        name,
        scopes,
        guild_id,
    })
}
/// `GET /api/v1/apikeys` — list all keys (bot owner only, no hashes).
pub async fn list_api_keys(Session(user_id): Session, State(state): State<AppState>) -> Response {
    if !is_owner_user(&state, user_id).await {
        return api_forbidden("only the bot owner may manage API keys");
    }

    let rows = sqlx::query_as::<
        _,
        (
            i64,
            String,
            String,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
        ),
    >(
        "SELECT id, name, scopes, guild_id, expires_at, revoked_at, last_used_at, created_at
         FROM api_key ORDER BY id DESC",
    )
    .fetch_all(state.pool.as_ref())
    .await;

    match rows {
        Ok(rows) => (
            StatusCode::OK,
            Json(json!({
                "keys": rows.iter().map(|(id, name, scopes, guild_id, expires, revoked, last_used, created)| {
                    json!({
                        "id": id,
                        "name": name,
                        "scopes": scopes.split(',').filter(|s| !s.is_empty()).collect::<Vec<_>>(),
                        "guild_id": guild_id.map(|g| g.to_string()),
                        "expires_at": expires,
                        "revoked_at": revoked,
                        "last_used_at": last_used,
                        "created_at": created,
                    })
                }).collect::<Vec<_>>(),
                "valid_scopes": VALID_SCOPES,
            })),
        )
            .into_response(),
        Err(e) => {
            warn!(error = %e, "api key listing failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// `POST /api/v1/apikeys` body (bot owner only).
#[derive(Deserialize)]
pub struct CreateKeyBody {
    pub name: String,
    pub scopes: Vec<String>,
    /// Optional single-guild restriction (snowflake as string).
    pub guild_id: Option<String>,
    /// Optional validity in days (default: unlimited).
    pub expires_in_days: Option<u32>,
}

/// `POST /api/v1/apikeys` — create a key; the plaintext is returned once.
pub async fn create_api_key(
    Session(user_id): Session,
    State(state): State<AppState>,
    body: axum::Json<CreateKeyBody>,
) -> Response {
    if !is_owner_user(&state, user_id).await {
        return api_forbidden("only the bot owner may manage API keys");
    }

    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "name must be 1-100 characters" })),
        )
            .into_response();
    }
    if body.scopes.is_empty()
        || !body
            .scopes
            .iter()
            .all(|s| VALID_SCOPES.contains(&s.as_str()))
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("scopes must be a subset of {VALID_SCOPES:?}") })),
        )
            .into_response();
    }
    let guild_id: Option<i64> = match &body.guild_id {
        Some(g) => match g.parse() {
            Ok(v) => Some(v),
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "guild_id must be a snowflake string" })),
                )
                    .into_response()
            }
        },
        None => None,
    };
    let expires_at = body.expires_in_days.map(|days| {
        let ts = chrono::Utc::now() + chrono::Duration::days(i64::from(days));
        ts.format("%Y-%m-%dT%H:%M:%SZ").to_string()
    });

    let plaintext = generate_api_key();
    let result = sqlx::query(
        "INSERT INTO api_key (name, key_hash, scopes, guild_id, expires_at, created_by)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(name)
    .bind(hash_api_key(&plaintext))
    .bind(body.scopes.join(","))
    .bind(guild_id)
    .bind(expires_at)
    .bind(user_id)
    .execute(state.pool.as_ref())
    .await;

    match result {
        Ok(_) => {
            info!("api key created");
            (
                StatusCode::CREATED,
                Json(json!({
                    "name": name,
                    "key": plaintext,
                    "hint": "store it now – it is never shown again",
                })),
            )
                .into_response()
        }
        Err(e) => {
            warn!(error = %e, "api key creation failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// `POST /api/v1/apikeys/{id}/revoke` — revoke a key (bot owner only).
pub async fn revoke_api_key(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(key_id): Path<i64>,
) -> Response {
    if !is_owner_user(&state, user_id).await {
        return api_forbidden("only the bot owner may manage API keys");
    }

    let result =
        sqlx::query("UPDATE api_key SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
            .bind(now_utc())
            .bind(key_id)
            .execute(state.pool.as_ref())
            .await;

    match result {
        Ok(r) if r.rows_affected() == 0 => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "key not found or already revoked" })),
        )
            .into_response(),
        Ok(_) => {
            info!(key_id, "api key revoked");
            (
                StatusCode::OK,
                Json(json!({ "id": key_id, "revoked": true })),
            )
                .into_response()
        }
        Err(e) => {
            warn!(error = %e, "api key revocation failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{app_state, auth};
    use axum::http::header::{CONTENT_TYPE, COOKIE};
    use axum::http::Method;
    use db::{create_pool, run_migrations};
    use sqlx::Row;
    use std::collections::HashMap;
    use tower::ServiceExt;

    async fn test_app(owner_ids: &str) -> (axum::Router, SqlitePool) {
        static NEXT_DB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT_DB.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let pool = create_pool(&format!("sqlite:file:apikeys-{n}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        let env: HashMap<String, String> = HashMap::from([
            (
                "DATABASE_URL".to_string(),
                "sqlite::memory:?cache=shared".to_string(),
            ),
            ("DISCORD_TOKEN".to_string(), "token".to_string()),
            ("BOT_OWNER_IDS".to_string(), owner_ids.to_string()),
        ]);
        let config = crate::Config::from_env_source(|k| env.get(k).cloned()).unwrap();
        let state = app_state(
            std::sync::Arc::new(pool.clone()),
            std::sync::Arc::new(config),
            "test",
        );
        (
            axum::Router::new()
                .route(
                    "/api/v1/apikeys",
                    axum::routing::get(list_api_keys).post(create_api_key),
                )
                .route(
                    "/api/v1/apikeys/{key_id}/revoke",
                    axum::routing::post(revoke_api_key),
                )
                .with_state(state),
            pool,
        )
    }

    async fn make_user(pool: &SqlitePool, discord_id: u64) -> (i64, String) {
        sqlx::query("INSERT INTO dashboard_user (discord_user_id, username) VALUES (?, ?)")
            .bind(discord_id as i64)
            .bind(format!("user{discord_id}"))
            .execute(pool)
            .await
            .unwrap();
        let user_id: i64 = sqlx::query("SELECT id FROM dashboard_user WHERE discord_user_id = ?")
            .bind(discord_id as i64)
            .fetch_one(pool)
            .await
            .unwrap()
            .get("id");
        let token = format!("sess-{discord_id}");
        sqlx::query(
            "INSERT INTO session (id, user_id, expires_at)
             VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now','+1 day'))",
        )
        .bind(auth::hash_token(&token))
        .bind(user_id)
        .execute(pool)
        .await
        .unwrap();
        (user_id, token)
    }

    fn cookie_req(
        method: Method,
        uri: &str,
        token: &str,
        body: Option<&str>,
    ) -> axum::http::Request<axum::body::Body> {
        let mut b = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(COOKIE, format!("session={token}"));
        if let Some(body) = body {
            b = b.header(CONTENT_TYPE, "application/json");
            b.body(axum::body::Body::from(body.to_string())).unwrap()
        } else {
            b.body(axum::body::Body::empty()).unwrap()
        }
    }

    #[test]
    fn generated_keys_are_unique_and_prefixed() {
        let a = generate_api_key();
        let b = generate_api_key();
        assert_ne!(a, b);
        assert!(a.starts_with("dbk_"));
        assert_eq!(a.len(), 4 + 64);
        assert_eq!(hash_api_key(&a).len(), 64);
    }

    #[tokio::test]
    async fn create_list_revoke_roundtrip() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;

        // Create.
        let res = app
            .clone()
            .oneshot(cookie_req(
                Method::POST,
                "/api/v1/apikeys",
                &token,
                Some(r#"{"name":"bot-a","scopes":["servers:read"],"expires_in_days":30}"#),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let plaintext = body["key"].as_str().unwrap().to_string();
        assert!(plaintext.starts_with("dbk_"));

        // Plaintext must NEVER be stored: only the hash exists.
        let stored: (String,) = sqlx::query_as("SELECT key_hash FROM api_key")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_ne!(stored.0, plaintext);
        assert_eq!(stored.0, hash_api_key(&plaintext));

        // List shows the key without secret material.
        let res = app
            .clone()
            .oneshot(cookie_req(Method::GET, "/api/v1/apikeys", &token, None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let keys = body["keys"].as_array().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0]["name"], "bot-a");
        assert!(body["valid_scopes"].is_array());
        // The list response must never contain the plaintext key.
        let list_text = String::from_utf8_lossy(&bytes).to_string();
        assert!(!list_text.contains(&plaintext));

        // Revoke.
        let res = app
            .clone()
            .oneshot(cookie_req(
                Method::POST,
                &format!("/api/v1/apikeys/{}/revoke", keys[0]["id"]),
                &token,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Second revoke -> 404.
        let res = app
            .oneshot(cookie_req(
                Method::POST,
                &format!("/api/v1/apikeys/{}/revoke", keys[0]["id"]),
                &token,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn invalid_scopes_and_names_are_rejected() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;

        let res = app
            .clone()
            .oneshot(cookie_req(
                Method::POST,
                "/api/v1/apikeys",
                &token,
                Some(r#"{"name":"x","scopes":["root:all"]}"#),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let res = app
            .oneshot(cookie_req(
                Method::POST,
                "/api/v1/apikeys",
                &token,
                Some(r#"{"name":"","scopes":["servers:read"]}"#),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn non_owner_is_forbidden() {
        let (app, pool) = test_app("999").await;
        let (_, token) = make_user(&pool, 100).await;
        let res = app
            .oneshot(cookie_req(Method::GET, "/api/v1/apikeys", &token, None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn authenticate_key_enforces_scopes_and_revocation() {
        let (_app, pool) = test_app("111").await;
        let plaintext = generate_api_key();
        sqlx::query("INSERT INTO api_key (name, key_hash, scopes) VALUES (?, ?, ?)")
            .bind("t")
            .bind(hash_api_key(&plaintext))
            .bind("servers:read")
            .execute(&pool)
            .await
            .unwrap();

        // Correct scope passes.
        let info = authenticate_key(Some(&plaintext), "servers:read", &pool)
            .await
            .unwrap();
        assert_eq!(info.name, "t");

        // Wrong scope -> 403.
        let err = authenticate_key(Some(&plaintext), "stats:read", &pool)
            .await
            .unwrap_err();
        assert_eq!(err.status(), StatusCode::FORBIDDEN);

        // Missing header -> 403.
        let err = authenticate_key(None, "servers:read", &pool)
            .await
            .unwrap_err();
        assert_eq!(err.status(), StatusCode::FORBIDDEN);

        // Revoked -> 403.
        sqlx::query("UPDATE api_key SET revoked_at = ?")
            .bind(now_utc())
            .execute(&pool)
            .await
            .unwrap();
        let err = authenticate_key(Some(&plaintext), "servers:read", &pool)
            .await
            .unwrap_err();
        assert_eq!(err.status(), StatusCode::FORBIDDEN);
    }
}
