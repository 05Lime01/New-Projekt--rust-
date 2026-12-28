//! Per-guild security configuration endpoints (Phase 4).
//!
//! `GET/PUT /api/v1/servers/{guild_id}/security` expose the anti-spam,
//! anti-raid, link-whitelist and auto-action settings of one server.
//! Editing requires a dashboard role in that guild (owners bypass); the
//! endpoints never touch data of other guilds (spec §3).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use domain::security::{list_whitelist, load_config, save_config};

use crate::servers::ensure_access;
use crate::{AppState, Session};

/// Row shape of `security_event` SELECTs (kept as alias for clippy).
type SecurityEventRow = (i64, String, Option<i64>, Option<String>, String, String);
/// Row shape of `mod_case` SELECTs (kept as alias for clippy).
type ModCaseRow = (
    i64,
    String,
    i64,
    i64,
    Option<String>,
    i64,
    Option<String>,
    String,
);

/// Security configuration payload of one guild.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecuritySettings {
    /// Anti-spam enabled.
    pub antispam_enabled: bool,
    /// Max messages per interval before a violation.
    pub antispam_max_msgs: i64,
    /// Sliding window length in seconds.
    pub antispam_interval_s: i64,
    /// Anti-raid enabled.
    pub antiraid_enabled: bool,
    /// Minimum account age in days (0 = disabled).
    pub min_account_age_days: i64,
    /// Max joins per hour before lockdown (0 = disabled).
    pub max_joins_per_hour: i64,
    /// Whitelisted link domains.
    pub link_whitelist: Vec<String>,
    /// Auto action on violations.
    pub autoaction: String,
}

/// Returns the security configuration of one guild.
pub async fn get_security(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let cfg = match load_config(pool, guild_id).await {
        Ok(cfg) => cfg,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let whitelist = list_whitelist(pool, guild_id).await.unwrap_or_default();
    let settings = SecuritySettings {
        antispam_enabled: cfg.antispam_enabled,
        antispam_max_msgs: cfg.antispam_max_msgs,
        antispam_interval_s: cfg.antispam_interval_s,
        antiraid_enabled: cfg.antiraid_enabled,
        min_account_age_days: cfg.min_account_age_days,
        max_joins_per_hour: cfg.max_joins_per_hour,
        link_whitelist: cfg.link_whitelist,
        autoaction: cfg.autoaction,
    };

    (
        StatusCode::OK,
        Json(json!({
            "settings": settings,
            "user_whitelist": whitelist.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
        })),
    )
        .into_response()
}

/// Updates the security configuration of one guild.
pub async fn put_security(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let Ok(settings) = serde_json::from_value::<SecuritySettings>(payload) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid settings payload" })),
        )
            .into_response();
    };

    // Server-side sanity limits (spec §8: validate all input).
    if settings.antispam_max_msgs < 1
        || settings.antispam_interval_s < 1
        || settings.min_account_age_days < 0
        || settings.max_joins_per_hour < 0
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "values out of range" })),
        )
            .into_response();
    }
    if !matches!(
        settings.autoaction.as_str(),
        "warn" | "timeout" | "kick" | "ban" | "none"
    ) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unknown autoaction" })),
        )
            .into_response();
    }
    if settings
        .link_whitelist
        .iter()
        .any(|h| h.contains('/') || h.is_empty())
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "whitelist entries must be bare domains" })),
        )
            .into_response();
    }

    match save_config(
        pool,
        guild_id,
        settings.antispam_enabled,
        settings.antispam_max_msgs,
        settings.antispam_interval_s,
        settings.antiraid_enabled,
        settings.min_account_age_days,
        settings.max_joins_per_hour,
        &settings.link_whitelist,
        &settings.autoaction,
    )
    .await
    {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Returns the recent security events of one guild (newest first).
///
/// Read-only view for the dashboard (spec §10). RBAC-protected via
/// `ensure_access`; never exposes data of other guilds.
pub async fn list_security_events(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let result: Result<Vec<SecurityEventRow>, _> = sqlx::query_as(
        "SELECT id, event_type, user_id, action_taken, details, created_at
             FROM security_event
             WHERE guild_id = ?
             ORDER BY id DESC
             LIMIT 100",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await;

    match result {
        Ok(rows) => {
            let events: Vec<serde_json::Value> = rows
                .into_iter()
                .map(
                    |(id, event_type, user_id, action_taken, details, created_at)| {
                        json!({
                            "id": id,
                            "event_type": event_type,
                            "user_id": user_id,
                            "action_taken": action_taken,
                            "details": details,
                            "created_at": created_at,
                        })
                    },
                )
                .collect();
            (StatusCode::OK, Json(json!({ "events": events }))).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, guild_id, "security event query failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "database error" })),
            )
                .into_response()
        }
    }
}

/// Returns the recent moderation cases of one guild (newest first).
///
/// Read-only overview for the dashboard (spec §4). RBAC-protected via
/// `ensure_access`.
pub async fn list_moderation_cases(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let result: Result<Vec<ModCaseRow>, _> = sqlx::query_as(
        "SELECT id, case_type, target_user_id, mod_user_id, reason, active, expires_at, created_at
             FROM mod_case
             WHERE guild_id = ?
             ORDER BY id DESC
             LIMIT 100",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await;

    match result {
        Ok(rows) => {
            let cases: Vec<serde_json::Value> = rows
                .into_iter()
                .map(
                    |(
                        id,
                        case_type,
                        target_user_id,
                        mod_user_id,
                        reason,
                        active,
                        expires_at,
                        created_at,
                    )| {
                        json!({
                            "id": id,
                            "case_type": case_type,
                            "target_user_id": target_user_id,
                            "mod_user_id": mod_user_id,
                            "reason": reason,
                            "active": active == 1,
                            "expires_at": expires_at,
                            "created_at": created_at,
                        })
                    },
                )
                .collect();
            (StatusCode::OK, Json(json!({ "cases": cases }))).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, guild_id, "moderation case query failed");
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
    use axum::http::header::COOKIE;
    use axum::http::{Method, Request};
    use axum::routing::get;
    use axum::Router;
    use db::{create_pool, run_migrations};
    use serde_json::json;
    use shared::config::Config;
    use std::collections::HashMap;
    use tower::ServiceExt;

    async fn test_app(owner_ids: &str) -> (Router, sqlx::SqlitePool) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_DB: AtomicU64 = AtomicU64::new(0);
        let n = NEXT_DB.fetch_add(1, Ordering::SeqCst);
        let pool = create_pool(&format!("sqlite:file:api-sec-{n}?mode=memory&cache=shared"))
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
                .route(
                    "/api/v1/servers/{guild_id}/security",
                    get(get_security).put(put_security),
                )
                .route(
                    "/api/v1/servers/{guild_id}/security/events",
                    get(list_security_events),
                )
                .route(
                    "/api/v1/servers/{guild_id}/moderation/cases",
                    get(list_moderation_cases),
                )
                .with_state(state),
            pool,
        )
    }

    async fn make_user(pool: &sqlx::SqlitePool, discord_id: u64) -> (i64, String) {
        use sqlx::Row;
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

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn request(
        uri: &str,
        token: &str,
        method: Method,
        body: Option<serde_json::Value>,
    ) -> Request<axum::body::Body> {
        let body = match body {
            Some(b) => axum::body::Body::from(serde_json::to_string(&b).unwrap()),
            None => axum::body::Body::empty(),
        };
        Request::builder()
            .method(method)
            .uri(uri)
            .header(COOKIE, format!("session={token}"))
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap()
    }

    #[tokio::test]
    async fn owner_can_read_and_write_security_config() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();

        // GET returns defaults.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/security",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["settings"]["antispam_max_msgs"], 5);
        assert_eq!(body["settings"]["autoaction"], "warn");

        // PUT persists custom values.
        let payload = json!({
            "antispam_enabled": true,
            "antispam_max_msgs": 10,
            "antispam_interval_s": 3,
            "antiraid_enabled": true,
            "min_account_age_days": 30,
            "max_joins_per_hour": 5,
            "link_whitelist": ["youtube.com"],
            "autoaction": "timeout"
        });
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/security",
                &token,
                Method::PUT,
                Some(payload),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let cfg = domain::security::load_config(&pool, 10).await.unwrap();
        assert_eq!(cfg.antispam_max_msgs, 10);
        assert_eq!(cfg.autoaction, "timeout");
        assert_eq!(cfg.min_account_age_days, 30);
        assert!(cfg.link_whitelist.contains(&"youtube.com".to_string()));
    }

    #[tokio::test]
    async fn unknown_server_is_404_and_invalid_payload_400() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/99/security",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/security",
                &token,
                Method::PUT,
                Some(json!({"autoaction": "delete-everything"})),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let res = app
            .oneshot(request(
                "/api/v1/servers/10/security",
                &token,
                Method::PUT,
                Some(json!({
                    "antispam_enabled": true, "antispam_max_msgs": 0,
                    "antispam_interval_s": 5, "antiraid_enabled": true,
                    "min_account_age_days": 0, "max_joins_per_hour": 5,
                    "link_whitelist": [], "autoaction": "warn"
                })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn non_owner_without_role_gets_403() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 222).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .oneshot(request(
                "/api/v1/servers/10/security",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn events_and_cases_lists_return_guild_scoped_data() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (20, 'B', 1)")
            .execute(&pool)
            .await
            .unwrap();
        // Data in guild 10 and guild 20 – only guild 10 rows must appear.
        sqlx::query(
            "INSERT INTO security_event (guild_id, event_type, action_taken, details)
             VALUES (10, 'antispam', 'warn', '{}'), (20, 'antiraid', 'ban', '{}')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO mod_case (guild_id, case_type, target_user_id, mod_user_id, reason)
             VALUES (10, 'ban', 555, 1, 'test'), (20, 'kick', 777, 1, 'other')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/security/events",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let events = body["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["event_type"], "antispam");

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/moderation/cases",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let cases = body["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0]["case_type"], "ban");
        assert_eq!(cases[0]["target_user_id"], 555);
        assert_eq!(cases[0]["active"], true);
    }

    #[tokio::test]
    async fn events_endpoint_requires_auth() {
        let (app, _pool) = test_app("111").await;

        let res = app
            .oneshot(request(
                "/api/v1/servers/10/security/events",
                "invalid",
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
