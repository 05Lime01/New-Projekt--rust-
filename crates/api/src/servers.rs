//! Guild/server management endpoints (Phase 3).
//!
//! Implements the spec §3 rule that new servers are never auto-activated:
//! the bot registers every guild with `enabled = 0` and only the bot owner
//! (config-driven, `BOT_OWNER_IDS`) may enable or disable a server here.
//! These are also the first route-level RBAC-enforced endpoints: non-owner
//! users only see enabled guilds they hold a dashboard role in.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use sqlx::SqlitePool;

use shared::config::Config;

use crate::rbac::has_guild_role;
use crate::{AppState, Session};

#[cfg(test)]
use axum::routing::{get, post};
#[cfg(test)]
use axum::Router;

/// Returns the Discord user id of a dashboard user.
pub(crate) async fn discord_user_id(pool: &SqlitePool, user_id: i64) -> Option<u64> {
    sqlx::query_as::<_, (u64,)>("SELECT discord_user_id FROM dashboard_user WHERE id = ?")
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .map(|(id,)| id)
}

/// True when the Discord account belongs to a global bot owner.
pub(crate) fn is_owner(config: &Config, discord_user_id: u64) -> bool {
    config.bot_owner_ids.contains(&discord_user_id)
}

/// Shared access check for guild-scoped endpoints.
///
/// Returns `None` when access is granted; otherwise the error response
/// (404 unknown server, 403 no access). Owners bypass, everyone else needs
/// a dashboard role in that guild (strict separation, spec §3).
pub(crate) async fn ensure_access(
    state: &AppState,
    pool: &SqlitePool,
    user_id: i64,
    guild_id: i64,
) -> Option<Response> {
    let exists: Option<(i64,)> = sqlx::query_as("SELECT guild_id FROM server WHERE guild_id = ?")
        .bind(guild_id)
        .fetch_optional(pool)
        .await
        .unwrap_or(None);
    if exists.is_none() {
        return Some(
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "server not found" })),
            )
                .into_response(),
        );
    }

    let discord_id = discord_user_id(pool, user_id).await;
    let allowed = discord_id.is_some_and(|d| is_owner(&state.config, d))
        || has_guild_role(pool, user_id, guild_id)
            .await
            .unwrap_or(false);
    if !allowed {
        return Some(
            (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "no access to this server" })),
            )
                .into_response(),
        );
    }
    None
}

/// Serializes one `server` row.
fn server_json(
    guild_id: i64,
    name: Option<String>,
    enabled: bool,
    language: String,
    maintenance_mode: bool,
    enabled_at: Option<String>,
    created_at: String,
) -> serde_json::Value {
    json!({
        // Snowflakes exceed JS Number.MAX_SAFE_INTEGER; transmit as string.
        "guild_id": guild_id.to_string(),
        "name": name,
        "enabled": enabled,
        "language": language,
        "maintenance_mode": maintenance_mode,
        "enabled_at": enabled_at,
        "created_at": created_at,
    })
}

type ServerRow = (
    i64,
    Option<String>,
    i64,
    String,
    i64,
    Option<String>,
    String,
);

const SERVER_COLUMNS: &str =
    "guild_id, name, enabled, language, maintenance_mode, enabled_at, created_at";

/// Lists servers visible to the authenticated user.
///
/// Owners see every server; everyone else only sees enabled servers in
/// which they hold a dashboard role (strict multi-guild separation, spec §3).
pub async fn list_servers(Session(user_id): Session, State(state): State<AppState>) -> Response {
    let pool = state.pool.as_ref();

    let Some(discord_id) = discord_user_id(pool, user_id).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "session user missing" })),
        )
            .into_response();
    };
    let owner = is_owner(&state.config, discord_id);

    let rows = if owner {
        let query = format!("SELECT {SERVER_COLUMNS} FROM server ORDER BY guild_id");
        sqlx::query_as::<_, ServerRow>(&query).fetch_all(pool).await
    } else {
        // Strict guild isolation: only enabled servers where this user has
        // an explicit dashboard role (joined, never via owner or Discord role).
        let cols = SERVER_COLUMNS.replace(", ", ", s.");
        let query = format!(
            "SELECT DISTINCT s.{cols} FROM server s \
             JOIN dashboard_user_role ur ON ur.guild_id = s.guild_id \
             WHERE s.enabled = 1 AND ur.user_id = ?1 ORDER BY s.guild_id"
        );
        sqlx::query_as::<_, ServerRow>(&query)
            .bind(user_id)
            .fetch_all(pool)
            .await
    };

    match rows {
        Ok(rows) => (
            StatusCode::OK,
            Json(json!({
                "is_owner": owner,
                "servers": rows
                    .into_iter()
                    .map(|(id, name, enabled, language, maint, enabled_at, created)| {
                        server_json(id, name, enabled != 0, language, maint != 0, enabled_at, created)
                    })
                    .collect::<Vec<_>>(),
            })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "server list query failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// Returns one server (403 without access, 404 when unknown).
pub async fn server_detail(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    let row: Option<ServerRow> = sqlx::query_as(&format!(
        "SELECT {SERVER_COLUMNS} FROM server WHERE guild_id = ?"
    ))
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None);

    let Some((id, name, enabled, language, maint, enabled_at, created)) = row else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "server not found" })),
        )
            .into_response();
    };

    // RBAC enforcement: owners bypass, everyone else needs a dashboard role.
    let discord_id = discord_user_id(pool, user_id).await;
    let allowed = discord_id.is_some_and(|d| is_owner(&state.config, d))
        || has_guild_role(pool, user_id, guild_id)
            .await
            .unwrap_or(false);
    if !allowed {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "no access to this server" })),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(server_json(
            id,
            name,
            enabled != 0,
            language,
            maint != 0,
            enabled_at,
            created,
        )),
    )
        .into_response()
}

/// Enables a server. Bot owner only.
pub async fn enable_server(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    set_enabled(state, user_id, guild_id, true).await
}

/// Disables a server. Bot owner only.
pub async fn disable_server(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    set_enabled(state, user_id, guild_id, false).await
}

async fn set_enabled(state: AppState, user_id: i64, guild_id: i64, enabled: bool) -> Response {
    let pool = state.pool.as_ref();

    let discord_id = discord_user_id(pool, user_id).await;
    if !discord_id.is_some_and(|d| is_owner(&state.config, d)) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "only the bot owner may change server state" })),
        )
            .into_response();
    }

    let query = if enabled {
        "UPDATE server SET enabled = 1, enabled_at = strftime('%Y-%m-%dT%H:%M:%SZ','now')
         WHERE guild_id = ?"
    } else {
        "UPDATE server SET enabled = 0 WHERE guild_id = ?"
    };
    let result = sqlx::query(query).bind(guild_id).execute(pool).await;

    match result {
        Ok(r) if r.rows_affected() == 0 => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "server not found" })),
        )
            .into_response(),
        Ok(_) => {
            tracing::info!(guild_id, enabled, "server state changed by owner");
            (
                StatusCode::OK,
                Json(json!({ "guild_id": guild_id, "enabled": enabled })),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "server state update failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// Toggles dashboard maintenance mode for a server. Bot owner only.
///
/// Maintenance mode suspends *all* bot activity on the guild (commands,
/// tickets, community, voice triggers, security automation) without
/// changing the enabled state (spec §14).
pub async fn set_maintenance_mode(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
    body: axum::Json<MaintenanceBody>,
) -> Response {
    let pool = state.pool.as_ref();

    let discord_id = discord_user_id(pool, user_id).await;
    if !discord_id.is_some_and(|d| is_owner(&state.config, d)) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "only the bot owner may change maintenance mode" })),
        )
            .into_response();
    }

    let result = sqlx::query("UPDATE server SET maintenance_mode = ? WHERE guild_id = ?")
        .bind(i64::from(body.maintenance))
        .bind(guild_id)
        .execute(pool)
        .await;

    match result {
        Ok(r) if r.rows_affected() == 0 => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "server not found" })),
        )
            .into_response(),
        Ok(_) => {
            tracing::info!(
                guild_id,
                maintenance = body.maintenance,
                "maintenance mode changed by owner"
            );
            crate::system::log_event(
                pool,
                if body.maintenance { "warn" } else { "info" },
                "maintenance",
                &format!(
                    "Server {guild_id}: Wartungsmodus {}",
                    if body.maintenance {
                        "aktiviert"
                    } else {
                        "deaktiviert"
                    }
                ),
                None,
            )
            .await;
            (
                StatusCode::OK,
                Json(json!({ "guild_id": guild_id, "maintenance_mode": body.maintenance })),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "maintenance mode update failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// Request body for [`set_maintenance_mode`].
#[derive(serde::Deserialize)]
pub struct MaintenanceBody {
    pub maintenance: bool,
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{app_state, auth};
    use axum::http::header::COOKIE;
    use db::{create_pool, run_migrations};
    use sqlx::Row;
    use std::collections::HashMap;
    use tower::ServiceExt;

    /// App with migrated shared-cache in-memory DB and given owner ids.
    ///
    /// Each app gets a uniquely named in-memory database: `:memory:` URLs
    /// with `cache=shared` are keyed by name, and reusing one name across
    /// parallel tests would leak rows between them.
    async fn test_app(owner_ids: &str) -> (Router, SqlitePool) {
        static NEXT_DB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT_DB.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let pool = create_pool(&format!("sqlite:file:servers-{n}?mode=memory&cache=shared"))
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
        let config = Config::from_env_source(|k| env.get(k).cloned()).unwrap();
        let state = app_state(
            std::sync::Arc::new(pool.clone()),
            std::sync::Arc::new(config),
            "test",
        );
        (
            Router::new()
                .route("/api/v1/servers", get(list_servers))
                .route("/api/v1/servers/{guild_id}", get(server_detail))
                .route("/api/v1/servers/{guild_id}/enable", post(enable_server))
                .route("/api/v1/servers/{guild_id}/disable", post(disable_server))
                .route(
                    "/api/v1/servers/{guild_id}/maintenance",
                    post(set_maintenance_mode),
                )
                .with_state(state),
            pool,
        )
    }

    /// Inserts a dashboard user plus a valid session; returns `(id, token)`.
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

    fn request(uri: &str, token: &str, method: &str) -> axum::http::Request<axum::body::Body> {
        let mut builder = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(COOKIE, format!("session={token}"));
        if method == "POST" {
            builder = builder.header("Content-Length", "0");
        }
        builder.body(axum::body::Body::empty()).unwrap()
    }

    /// Deserializes a JSON response body (axum's `Response` has no `.json()`).
    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn owner_sees_all_servers() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (20, 'B', 0)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(request("/api/v1/servers", &token, "GET"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["is_owner"], true);
        assert_eq!(body["servers"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn non_owner_only_sees_enabled_servers_with_role() {
        let (app, pool) = test_app("999").await;
        let (user_a, token_a) = make_user(&pool, 100).await;
        let (_, token_b) = make_user(&pool, 200).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (20, 'B', 0)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO dashboard_role (guild_id, name) VALUES (10, 'mods')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO dashboard_user_role (user_id, role_id, guild_id) VALUES (?1, ?2, 10)",
        )
        .bind(user_a)
        .bind(1i64)
        .execute(&pool)
        .await
        .unwrap();

        let res = app
            .clone()
            .oneshot(request("/api/v1/servers", &token_a, "GET"))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["is_owner"], false);
        let servers = body["servers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["guild_id"], "10");

        // User B has no role anywhere: sees nothing (strict guild isolation).
        let res = app
            .clone()
            .oneshot(request("/api/v1/servers", &token_b, "GET"))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["servers"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn non_owner_cannot_enable_server() {
        let (app, pool) = test_app("999").await;
        let (_, token) = make_user(&pool, 100).await;
        sqlx::query("INSERT INTO server (guild_id, enabled) VALUES (10, 0)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(request("/api/v1/servers/10/enable", &token, "POST"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn owner_can_enable_and_disable_server() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, enabled) VALUES (10, 0)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(request("/api/v1/servers/10/enable", &token, "POST"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let enabled: (i64,) = sqlx::query_as("SELECT enabled FROM server WHERE guild_id = 10")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(enabled.0, 1);

        let res = app
            .clone()
            .oneshot(request("/api/v1/servers/10/disable", &token, "POST"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let enabled: (i64,) = sqlx::query_as("SELECT enabled FROM server WHERE guild_id = 10")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(enabled.0, 0);
    }

    #[tokio::test]
    async fn detail_denies_cross_guild_access() {
        let (app, pool) = test_app("999").await;
        let (_, token) = make_user(&pool, 100).await;
        sqlx::query("INSERT INTO server (guild_id, enabled) VALUES (10, 1)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(request("/api/v1/servers/10", &token, "GET"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn unauthenticated_list_is_rejected() {
        let (app, _pool) = test_app("111").await;
        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/servers")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    /// POST with a JSON body (the plain `request` helper only supports empty bodies).
    fn json_request(uri: &str, token: &str, body: &str) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method(axum::http::Method::POST)
            .uri(uri)
            .header(COOKIE, format!("session={token}"))
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn owner_can_toggle_maintenance_mode() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(json_request(
                "/api/v1/servers/10/maintenance",
                &token,
                r#"{"maintenance": true}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["maintenance_mode"], true);

        let (mode,): (i64,) =
            sqlx::query_as("SELECT maintenance_mode FROM server WHERE guild_id = 10")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(mode, 1);
        // A system event records the change for the dashboard log.
        let events: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM system_event WHERE source = 'maintenance'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(events.0, 1);
    }

    #[tokio::test]
    async fn maintenance_toggle_is_owner_only() {
        let (app, pool) = test_app("999").await;
        let (_, token) = make_user(&pool, 100).await;
        sqlx::query("INSERT INTO server (guild_id, enabled) VALUES (10, 1)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .oneshot(json_request(
                "/api/v1/servers/10/maintenance",
                &token,
                r#"{"maintenance": true}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn maintenance_toggle_unknown_server_is_404() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        let res = app
            .oneshot(json_request(
                "/api/v1/servers/777/maintenance",
                &token,
                r#"{"maintenance": true}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
