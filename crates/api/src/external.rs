//! Versioned external REST API + WebSocket (Phase 8, spec §13).
//!
//! All routes live under `/api/v1/external/v1/*` (versioned and documented
//! in docs/api.md). Authentication is exclusively via API key
//! (`X-API-Key` header or `?key=` query param for WebSocket); each route
//! demands an explicit scope and guild-restricted keys are hard-isolated
//! to their guild (spec §3).

use axum::extract::{State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;

use crate::apikeys::{api_forbidden, authenticate_key};
use crate::system;
use crate::AppState;

// ---------------------------------------------------------------------------
// Simple in-memory rate limiting (spec §8)
// ---------------------------------------------------------------------------

/// Per-key request budget: `LIMIT` requests per `WINDOW_SECS`.
const RL_LIMIT: u32 = 120;
const RL_WINDOW_SECS: u64 = 60;

/// Sliding-ish fixed window counters keyed by API-key id.
static RATE_BUCKETS: std::sync::OnceLock<Mutex<Vec<(i64, u64, u32)>>> = std::sync::OnceLock::new();

/// Consumes one request slot for `key_id`. Returns `true` when allowed.
///
/// Deliberately dependency-free and in-memory: the bot is single-process on
/// one machine (spec §14), so a shared external rate limiter (e.g. Redis)
/// would add complexity without benefit at this scale.
fn rate_limited(key_id: i64) -> bool {
    let buckets = RATE_BUCKETS.get_or_init(|| Mutex::new(Vec::new()));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut guard = buckets.lock().unwrap_or_else(|e| e.into_inner());
    // Drop stale entries while we're here.
    guard.retain(|(_, window_start, _)| now.saturating_sub(*window_start) < RL_WINDOW_SECS);

    if let Some(entry) = guard.iter_mut().find(|(id, _, _)| *id == key_id) {
        if entry.2 >= RL_LIMIT {
            return true;
        }
        entry.2 += 1;
        false
    } else {
        guard.push((key_id, now, 1));
        false
    }
}

/// `429 Too Many Requests` with a Retry-After hint.
fn rate_limited_response() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(axum::http::header::RETRY_AFTER, RL_WINDOW_SECS.to_string())],
        Json(json!({ "error": "rate limit exceeded, retry after 60s" })),
    )
        .into_response()
}

/// Validates the API key **and** applies rate limiting; returns the key id.
async fn auth_and_throttle(
    headers: &HeaderMap,
    scope: &str,
    pool: &sqlx::SqlitePool,
) -> Result<crate::apikeys::KeyInfo, Response> {
    let key = authenticate_key(
        headers.get("x-api-key").and_then(|v| v.to_str().ok()),
        scope,
        pool,
    )
    .await?;
    if rate_limited(key.id) {
        warn!(key_id = key.id, "external API rate limit exceeded");
        return Err(rate_limited_response());
    }
    Ok(key)
}

/// `GET /api/v1/external/v1/servers` — scope `servers:read`.
pub async fn list_servers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let key = match auth_and_throttle(&headers, "servers:read", state.pool.as_ref()).await {
        Ok(k) => k,
        Err(r) => return r,
    };

    // Guild-restricted keys only ever see their own guild.
    let rows = if let Some(guild_id) = key.guild_id {
        sqlx::query_as::<_, (i64, Option<String>, i64, String, i64)>(
            "SELECT guild_id, name, enabled, language, maintenance_mode FROM server WHERE guild_id = ?",
        )
        .bind(guild_id)
        .fetch_all(state.pool.as_ref())
        .await
    } else {
        sqlx::query_as::<_, (i64, Option<String>, i64, String, i64)>(
            "SELECT guild_id, name, enabled, language, maintenance_mode FROM server ORDER BY guild_id",
        )
        .fetch_all(state.pool.as_ref())
        .await
    };

    match rows {
        Ok(rows) => (
            StatusCode::OK,
            Json(json!({
                "version": "v1",
                "servers": rows.iter().map(|(id, name, enabled, lang, maint)| {
                    json!({
                        "guild_id": id.to_string(),
                        "name": name,
                        "enabled": *enabled != 0,
                        "language": lang,
                        "maintenance_mode": *maint != 0,
                    })
                }).collect::<Vec<_>>(),
            })),
        )
            .into_response(),
        Err(e) => {
            warn!(error = %e, "external server listing failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// `GET /api/v1/external/v1/servers/{guild_id}/stats` — scope `stats:read`.
pub async fn server_stats(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(guild_id): axum::extract::Path<i64>,
) -> Response {
    let key = match auth_and_throttle(&headers, "stats:read", state.pool.as_ref()).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    if !key.guild_id.is_none_or(|g| g == guild_id) {
        return api_forbidden("API key is restricted to another guild");
    }

    let pool = state.pool.as_ref();
    let counts: Result<(i64, i64, i64, i64), sqlx::Error> = sqlx::query_as(
        "SELECT
           (SELECT COUNT(*) FROM server WHERE guild_id = ? AND enabled = 1),
           (SELECT COUNT(*) FROM moderation_case WHERE guild_id = ?),
           (SELECT COUNT(*) FROM ticket WHERE guild_id = ?),
           (SELECT COUNT(*) FROM voice_log WHERE guild_id = ?)",
    )
    .bind(guild_id)
    .bind(guild_id)
    .bind(guild_id)
    .bind(guild_id)
    .fetch_one(pool)
    .await;

    match counts {
        Ok((enabled, cases, tickets, voice_events)) => (
            StatusCode::OK,
            Json(json!({
                "version": "v1",
                "guild_id": guild_id.to_string(),
                "enabled": enabled == 1,
                "moderation_cases": cases,
                "tickets": tickets,
                "voice_events": voice_events,
            })),
        )
            .into_response(),
        Err(e) => {
            warn!(error = %e, "external stats failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// `GET /api/v1/external/v1/system/status` — scope `stats:read`.
pub async fn system_status(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    match auth_and_throttle(&headers, "stats:read", state.pool.as_ref()).await {
        Ok(_) => system::system_status_json(&state).await,
        Err(r) => r,
    }
}

// ---------------------------------------------------------------------------
// WebSocket live feed (spec §13)
// ---------------------------------------------------------------------------

/// `GET /api/v1/external/v1/ws?key=<api-key>` — live system snapshot feed.
///
/// Authenticated via API key query parameter (browsers cannot set custom
/// headers on WebSocket upgrades). Requires `stats:read`. The server pushes
/// a monitoring snapshot every 5 seconds; guild-restricted keys receive a
/// compact per-guild payload instead of the global snapshot.
pub async fn ws_handler(
    State(state): State<AppState>,
    ws: WebSocketUpgrade,
    query: axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let key_param = query.get("key").map(String::as_str);
    // Pre-authenticate before upgrading so bad keys get a plain 403.
    let info = match authenticate_key(key_param, "stats:read", state.pool.as_ref()).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    // One connection attempt consumes a rate-limit slot as well, so a
    // client cannot bypass throttling by re-connecting repeatedly.
    if rate_limited(info.id) {
        warn!(key_id = info.id, "WebSocket connection rate limit exceeded");
        return rate_limited_response();
    }

    ws.on_upgrade(move |socket| async move {
        let pool = state.pool.clone();
        let version = state.version.clone();
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        let mut socket = socket;
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let payload =
                        match build_ws_payload(pool.as_ref(), &version, info.guild_id).await {
                            Some(p) => p,
                            None => break,
                        };
                    if socket
                        .send(axum::extract::ws::Message::Text(payload.to_string().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                msg = socket.recv() => {
                    // Client messages (e.g. close) end the loop; anything
                    // else simply keeps the connection alive.
                    match msg {
                        Some(Err(_)) | None => break,
                        Some(Ok(axum::extract::ws::Message::Close(_))) => break,
                        _ => {}
                    }
                }
            }
        }
    })
}

/// Builds one live-feed payload; `None` on database failure (closes feed).
async fn build_ws_payload(
    pool: &sqlx::SqlitePool,
    version: &str,
    guild_id: Option<i64>,
) -> Option<Value> {
    let snapshot = crate::system::status_snapshot(pool, version).await?;
    Some(match guild_id {
        Some(g) => json!({
            "type": "guild",
            "guild_id": g.to_string(),
            "bot_connected": snapshot["bot_connected"],
            "database": snapshot["database"],
        }),
        None => {
            let mut v = snapshot;
            v["type"] = json!("system");
            v
        }
    })
}

#[cfg(test)]
mod rate_limit_tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn allows_up_to_limit_then_blocks() {
        // Isolated key id so parallel tests cannot interfere.
        let key_id = 900_001;
        for i in 0..RL_LIMIT {
            assert!(!rate_limited(key_id), "Anfrage {i} sollte erlaubt sein");
        }
        // One past the budget -> blocked.
        assert!(rate_limited(key_id));
        // Still blocked (window has not elapsed).
        assert!(rate_limited(key_id));
    }

    #[test]
    fn different_keys_have_separate_budgets() {
        let a = 900_002;
        let b = 900_003;
        for _ in 0..RL_LIMIT {
            assert!(!rate_limited(a));
        }
        assert!(rate_limited(a));
        // A fresh key is unaffected by the exhausted one.
        assert!(!rate_limited(b));
    }
}
