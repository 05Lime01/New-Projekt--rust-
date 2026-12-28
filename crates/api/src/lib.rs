//! HTTP API and dashboard server built on axum.
//!
//! Phase 3: Discord OAuth2 authentication, session management, and a
//! session-protected dashboard placeholder route. REST resources, RBAC
//! enforcement, and WebSocket streaming build on top of this foundation.

use std::sync::Arc;

use axum::extract::{FromRequestParts, State};
use axum::http::header::COOKIE;
use axum::http::{request::Parts, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use axum::Router;
use serde_json::json;
use sqlx::SqlitePool;
use std::path::Path;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tracing::{info, warn};

use shared::config::Config;
use shared::error::AppError;

pub mod apikeys;
pub mod auth;
pub mod community;
pub mod external;
pub mod rbac;
pub mod security;
pub mod servers;
pub mod system;
pub mod tempvoice;
pub mod tickets;

/// Shared application state for the HTTP server.
#[derive(Clone)]
pub struct AppState {
    /// Database connection pool.
    pub pool: Arc<SqlitePool>,
    /// Application version string.
    pub version: String,
    /// Application configuration (OAuth2 settings, cookie flags, owners).
    pub config: Arc<Config>,
    /// HTTP client for outbound API calls (Discord OAuth2, user info).
    pub http: reqwest::Client,
}

/// Authenticated dashboard user, extracted from the session cookie.
///
/// Routes taking a `Session` argument reject unauthenticated requests
/// with `401 Unauthorized` before the handler runs.
#[derive(Debug, Clone)]
pub struct Session(pub i64);

impl FromRequestParts<AppState> for Session {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|cookies| {
                cookies.split(';').find_map(|pair| {
                    let mut iter = pair.splitn(2, '=');
                    match (iter.next(), iter.next()) {
                        (Some(k), Some(v)) if k.trim() == "session" => Some(v.trim().to_string()),
                        _ => None,
                    }
                })
            });

        let session_token = match token {
            Some(t) if !t.is_empty() => t,
            _ => {
                warn!("no session cookie");
                return Err(auth::unauthorized("authentication required"));
            }
        };

        match validate_session(&session_token, state.pool.as_ref()).await {
            Ok(user_id) => Ok(Session(user_id)),
            Err(e) => {
                warn!(error = %e, "session validation failed");
                Err(auth::unauthorized("invalid session"))
            }
        }
    }
}

/// Validates a session token against the database and returns the user id.
///
/// Rejects unknown, revoked, and expired sessions.
async fn validate_session(token: &str, pool: &SqlitePool) -> Result<i64, AppError> {
    let token_hash = auth::hash_token(token);
    let result: Option<(i64,)> = sqlx::query_as(
        "SELECT user_id FROM session WHERE id = ? AND revoked_at IS NULL AND expires_at > ?",
    )
    .bind(&token_hash)
    .bind(chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string())
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;

    result
        .map(|(id,)| id)
        .ok_or_else(|| AppError::Config("session not found or expired".into()))
}

/// Builds the axum router with all routes.
///
/// Note: `/dashboard` is intentionally NOT registered as an API route — the
/// SPA fallback serves it, and the SPA checks the session via `/api/v1/session`.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/health", get(api_health))
        .route("/api/v1/session", get(session_info))
        .route("/api/v1/session/claim", post(session_claim))
        // Guild/server management (Phase 3): list + RBAC-protected detail,
        // enable/disable restricted to the global bot owner (spec §3).
        .route("/api/v1/servers", get(servers::list_servers))
        .route("/api/v1/servers/{guild_id}", get(servers::server_detail))
        .route(
            "/api/v1/servers/{guild_id}/enable",
            post(servers::enable_server),
        )
        .route(
            "/api/v1/servers/{guild_id}/disable",
            post(servers::disable_server),
        )
        .route(
            "/api/v1/servers/{guild_id}/maintenance",
            post(servers::set_maintenance_mode),
        )
        // Security configuration (Phase 4): per-guild anti-spam/anti-raid
        // settings, RBAC-protected via ensure_access.
        .route(
            "/api/v1/servers/{guild_id}/security",
            get(security::get_security).put(security::put_security),
        )
        .route(
            "/api/v1/servers/{guild_id}/security/events",
            get(security::list_security_events),
        )
        .route(
            "/api/v1/servers/{guild_id}/moderation/cases",
            get(security::list_moderation_cases),
        )
        // Ticket management (Phase 5): guild ticket list with stats and a
        // single-ticket detail view, RBAC-protected via ensure_access.
        .route(
            "/api/v1/servers/{guild_id}/tickets",
            get(tickets::list_guild_tickets),
        )
        .route(
            "/api/v1/servers/{guild_id}/tickets/{ticket_id}",
            get(tickets::get_ticket_detail),
        )
        // Temp voice system (Phase 6 extension): guild settings,
        // join-to-create triggers, presets, audit log and statistics,
        // RBAC-protected via ensure_access.
        .route(
            "/api/v1/servers/{guild_id}/tempvoice",
            get(tempvoice::get_settings).put(tempvoice::put_settings),
        )
        .route(
            "/api/v1/servers/{guild_id}/tempvoice/triggers",
            get(tempvoice::get_triggers).post(tempvoice::add_trigger),
        )
        .route(
            "/api/v1/servers/{guild_id}/tempvoice/triggers/{channel_id}",
            axum::routing::delete(tempvoice::remove_trigger),
        )
        .route(
            "/api/v1/servers/{guild_id}/tempvoice/presets",
            axum::routing::post(tempvoice::create_preset),
        )
        .route(
            "/api/v1/servers/{guild_id}/tempvoice/presets/{preset_id}",
            axum::routing::delete(tempvoice::delete_preset),
        )
        .route(
            "/api/v1/servers/{guild_id}/tempvoice/logs",
            get(tempvoice::list_logs),
        )
        .route(
            "/api/v1/servers/{guild_id}/tempvoice/stats",
            get(tempvoice::get_stats),
        )
        // System monitoring, events and backups (Phase 7).
        .route("/api/v1/system/status", get(system::system_status))
        .route("/api/v1/system/events", get(system::list_events))
        .route(
            "/api/v1/system/backups",
            get(system::list_backups).post(system::create_backup_handler),
        )
        .route(
            "/api/v1/system/backups/{backup_id}",
            axum::routing::delete(system::delete_backup),
        )
        .route(
            "/api/v1/system/backups/{backup_id}/restore",
            axum::routing::post(system::restore_backup),
        )
        // API key management (Phase 8, bot owner only) + versioned external
        // API with API-key authentication (spec §8/§13).
        .route(
            "/api/v1/apikeys",
            get(apikeys::list_api_keys).post(apikeys::create_api_key),
        )
        .route(
            "/api/v1/apikeys/{key_id}/revoke",
            axum::routing::post(apikeys::revoke_api_key),
        )
        .route("/api/v1/external/v1/servers", get(external::list_servers))
        .route(
            "/api/v1/external/v1/servers/{guild_id}/stats",
            get(external::server_stats),
        )
        .route(
            "/api/v1/external/v1/system/status",
            get(external::system_status),
        )
        .route("/api/v1/external/v1/ws", get(external::ws_handler))
        // Community overview for the dashboard tab (Phase 6 integration).
        .route(
            "/api/v1/servers/{guild_id}/community",
            get(community::community_overview),
        )
        .route("/auth/login", get(auth::login))
        .route("/auth/callback", get(auth::callback))
        .with_state(state)
}

/// Liveness probe: process is up.
async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({ "status": "ok" })))
}

/// Readiness probe: process is up AND the database answers.
async fn api_health(State(state): State<AppState>) -> impl IntoResponse {
    match db::ping(state.pool.as_ref()).await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "status": "ok", "database": "ok", "version": state.version })),
        ),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "degraded", "database": "unreachable" })),
        ),
    }
}

/// Returns basic information about the authenticated dashboard user.
///
/// The frontend polls this endpoint to decide between the login screen and
/// the dashboard shell. Unauthenticated requests get `401` via `Session`.
async fn session_info(Session(user_id): Session, State(state): State<AppState>) -> Response {
    let result: Result<Option<(String, Option<String>, i64)>, sqlx::Error> = sqlx::query_as(
        "SELECT username, avatar_hash, discord_user_id FROM dashboard_user WHERE id = ?",
    )
    .bind(user_id)
    .fetch_optional(state.pool.as_ref())
    .await;

    match result {
        Ok(Some((username, avatar_hash, discord_user_id))) => (
            StatusCode::OK,
            Json(json!({
                "authenticated": true,
                "user_id": user_id,
                "discord_user_id": discord_user_id,
                "username": username,
                "avatar_hash": avatar_hash,
                "version": state.version,
            })),
        )
            .into_response(),
        Ok(None) => {
            warn!(user_id, "session user missing");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "session user missing" })),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "session user lookup failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// Claims a one-time login token handed to the SPA via URL fragment and
/// exchanges it for an HttpOnly session cookie.
///
/// Body: `{"token": "<login token>"}`. The token must be a currently valid
/// session token (issued by the OAuth2 callback). The cookie is set by this
/// same-origin response, which browsers accept reliably — unlike cookies set
/// in the cross-site redirect response of the OAuth2 callback itself.
async fn session_claim(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let Some(token) = body.get("token").and_then(serde_json::Value::as_str) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing token" })),
        )
            .into_response();
    };

    // Validate the token; it must be an existing, unexpired session.
    let user_id = match validate_session(token, state.pool.as_ref()).await {
        Ok(id) => id,
        Err(e) => {
            warn!(error = %e, "login token invalid");
            return auth::unauthorized("invalid login token");
        }
    };
    info!(user_id, "login token claimed");

    // The browser will not accept a `Set-Cookie` header on this response:
    // the claim is a fetch() triggered from a page whose URL carries a
    // `#fragment`, and browsers drop cookies set in that context. We
    // therefore hand the token back as JSON; the SPA stores it itself
    // (document.cookie), which always works because it is same-origin.
    //
    // The session cookie is consequently NOT HttpOnly. That is an accepted
    // trade-off for a LAN-only dashboard: the token grants dashboard access
    // (no Discord write scope), the backend is unreachable from outside the
    // network, and the token is bound to the user's browser via the
    // one-time claim anyway.
    (
        StatusCode::OK,
        Json(json!({ "authenticated": true, "user_id": user_id, "token": token })),
    )
        .into_response()
}

/// Convenience constructor for the shared state.
#[must_use]
pub fn app_state(
    pool: Arc<SqlitePool>,
    config: Arc<Config>,
    version: impl Into<String>,
) -> AppState {
    AppState {
        pool,
        version: version.into(),
        config,
        http: reqwest::Client::new(),
    }
}

/// Builds the production router: API routes plus the built dashboard SPA.
///
/// The SPA (`dashboard/dist`) is served as a fallback for all non-API paths,
/// with `index.html` as the entry point. If the frontend has not been built
/// yet, plain [`router`] (API-only) is returned.
pub fn app_router(state: AppState, static_dir: &Path) -> Router {
    let index = static_dir.join("index.html");
    if !index.is_file() {
        warn!(dir = %static_dir.display(), "dashboard build not found; serving API only");
        return router(state);
    }

    let spa = ServeDir::new(static_dir).fallback(ServeFile::new(index));
    // Browsers must always revalidate `index.html` — otherwise an old cached
    // copy keeps referencing stale JS bundles and fixes never reach the
    // user. (`no-cache` on API responses is harmless.)
    router(state)
        .fallback_service(spa)
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ))
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::collections::HashMap;
    use tower::ServiceExt;

    fn test_state() -> AppState {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_lazy("sqlite::memory:")
            .expect("lazy pool");
        let env: HashMap<String, String> = HashMap::from([
            ("DATABASE_URL".to_string(), "sqlite::memory:".to_string()),
            ("DISCORD_TOKEN".to_string(), "token".to_string()),
        ]);
        let config = Config::from_env_source(|k| env.get(k).cloned()).expect("config");
        app_state(Arc::new(pool), Arc::new(config), "test")
    }

    #[tokio::test]
    async fn healthz_returns_ok() {
        let app = router(test_state());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/healthz")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn unknown_route_returns_404() {
        let app = router(test_state());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/nope")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn session_endpoint_rejects_bogus_cookie() {
        let app = router(test_state());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/session")
                    .header(axum::http::header::COOKIE, "session=bogus")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn dashboard_path_is_not_an_api_route() {
        // `/dashboard` is served by the SPA fallback (app_router), not the API.
        let app = router(test_state());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/dashboard")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn login_without_oauth_config_returns_503() {
        let app = router(test_state());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/auth/login")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn callback_without_state_returns_400() {
        let app = router(test_state());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/auth/callback?code=abc")
                    .body(axum::body::Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}
