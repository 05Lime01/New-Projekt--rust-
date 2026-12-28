//! Temp voice system endpoints (Phase 6 extension).
//!
//! Dashboard API for the professional temp voice system (spec §7):
//! guild settings, join-to-create triggers, channel presets, audit log
//! and usage statistics. All routes are guild-scoped and RBAC-protected
//! via `ensure_access` (strict multi-guild separation, spec §3).
//!
//! Discord IDs (snowflakes) exceed JavaScript's safe integer range and are
//! therefore transmitted as JSON strings, matching the convention from
//! `servers.rs`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

use crate::servers::ensure_access;
use crate::{AppState, Session};

/// Serializes a Discord snowflake as a string (see module docs).
fn snowflake(value: i64) -> serde_json::Value {
    json!(value.to_string())
}

/// Serializes the extended temp voice settings of a guild.
fn settings_json(settings: &domain::tempvoice::TempVoiceSettings) -> serde_json::Value {
    json!({
        "enabled": settings.enabled,
        "template_name": settings.template_name,
        "user_limit": settings.user_limit,
        "category_id": settings.category_id.map(snowflake),
        "delete_delay_s": settings.delete_delay_s,
        "afk_timeout_s": settings.afk_timeout_s,
        "cooldown_s": settings.cooldown_s,
        "auto_transfer": settings.auto_transfer,
    })
}

/// Rejects a payload with 400 and a human-readable reason.
fn bad_request(message: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
        .into_response()
}

/// Rejects an internal error with 500.
fn internal(error: shared::error::AppError) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": error.to_string() })),
    )
        .into_response()
}

/// Parses an optional snowflake field (`null`/missing = None).
fn optional_snowflake(payload: &serde_json::Value, field: &str) -> Result<Option<i64>, Response> {
    match payload.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => match value.as_str().and_then(|s| s.parse::<i64>().ok()) {
            Some(id) if id > 0 => Ok(Some(id)),
            _ => Err(bad_request(format!("{field} must be a valid channel ID"))),
        },
    }
}

/// Parses a required bounded integer field.
fn bounded_i64(
    payload: &serde_json::Value,
    field: &str,
    min: i64,
    max: i64,
) -> Result<i64, Response> {
    let Some(value) = payload.get(field).and_then(serde_json::Value::as_i64) else {
        return Err(bad_request(format!("{field} (integer) is required")));
    };
    if !(min..=max).contains(&value) {
        return Err(bad_request(format!(
            "{field} must be between {min} and {max}"
        )));
    }
    Ok(value)
}

/// Parses a required non-empty bounded string field.
fn bounded_str(payload: &serde_json::Value, field: &str, max: usize) -> Result<String, Response> {
    let Some(value) = payload.get(field).and_then(serde_json::Value::as_str) else {
        return Err(bad_request(format!("{field} (string) is required")));
    };
    if value.is_empty() || value.len() > max {
        return Err(bad_request(format!("{field} must be 1..{max} characters")));
    }
    Ok(value.to_string())
}

/// Returns the guild temp voice settings (defaults when never configured).
pub async fn get_settings(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    match domain::tempvoice::load_settings(pool, guild_id).await {
        Ok(settings) => (
            StatusCode::OK,
            Json(json!({ "settings": settings_json(&settings) })),
        )
            .into_response(),
        Err(error) => internal(error),
    }
}

/// Validates and saves the guild settings. Out-of-range or missing fields
/// are rejected with 400 before touching the database.
pub async fn put_settings(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let Some(enabled) = payload.get("enabled").and_then(serde_json::Value::as_bool) else {
        return bad_request("enabled (bool) is required");
    };
    let template_name = match bounded_str(&payload, "template_name", 100) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let user_limit = match bounded_i64(&payload, "user_limit", 0, 99) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let category_id = match optional_snowflake(&payload, "category_id") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let delete_delay_s = match bounded_i64(&payload, "delete_delay_s", 10, 3600) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let afk_timeout_s = match bounded_i64(&payload, "afk_timeout_s", 0, 3600) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let cooldown_s = match bounded_i64(&payload, "cooldown_s", 0, 3600) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(auto_transfer) = payload
        .get("auto_transfer")
        .and_then(serde_json::Value::as_bool)
    else {
        return bad_request("auto_transfer (bool) is required");
    };

    if let Err(error) = domain::tempvoice::save_settings(
        pool,
        guild_id,
        enabled,
        &template_name,
        user_limit,
        category_id,
        delete_delay_s,
        afk_timeout_s,
        cooldown_s,
        auto_transfer,
    )
    .await
    {
        return internal(error);
    }

    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// Adds a join-to-create trigger channel (idempotent per channel).
pub async fn add_trigger(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let channel_id = match payload
        .get("channel_id")
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .or_else(|| v.as_i64())
        })
        .filter(|id| *id > 0)
    {
        Some(id) => id,
        None => return bad_request("channel_id (snowflake) is required"),
    };

    let preset_id = match payload.get("preset_id") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => match value
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .or_else(|| value.as_i64())
        {
            Some(id) if id > 0 => Some(id),
            _ => return bad_request("preset_id must be a positive integer"),
        },
    };

    if let Err(error) = domain::tempvoice::add_trigger(pool, guild_id, channel_id, preset_id).await
    {
        return internal(error);
    }

    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// Removes a join-to-create trigger channel.
pub async fn remove_trigger(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path((guild_id, channel_id)): Path<(i64, i64)>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    match domain::tempvoice::remove_trigger(pool, guild_id, channel_id).await {
        Ok(true) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "trigger channel not found" })),
        )
            .into_response(),
        Err(error) => internal(error),
    }
}

/// Lists trigger channels and presets in one round trip (dashboard load).
pub async fn get_triggers(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let triggers = match domain::tempvoice::list_triggers(pool, guild_id).await {
        Ok(rows) => rows,
        Err(error) => return internal(error),
    };
    let presets = match domain::tempvoice::list_presets(pool, guild_id).await {
        Ok(rows) => rows,
        Err(error) => return internal(error),
    };

    let triggers: Vec<serde_json::Value> = triggers
        .iter()
        .map(|t| {
            json!({
                "channel_id": snowflake(t.channel_id),
                "preset_id": t.preset_id,
                "sort_order": t.sort_order,
            })
        })
        .collect();
    let presets: Vec<serde_json::Value> = presets
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "builtin": p.guild_id.is_none(),
                "name": p.name,
                "template_name": p.template_name,
                "user_limit": p.user_limit,
                "visible": p.visible,
                "description": p.description,
            })
        })
        .collect();

    (
        StatusCode::OK,
        Json(json!({ "triggers": triggers, "presets": presets })),
    )
        .into_response()
}

/// Creates a guild-specific channel preset.
pub async fn create_preset(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let name = match bounded_str(&payload, "name", 50) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let template_name = match bounded_str(&payload, "template_name", 100) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let user_limit = match bounded_i64(&payload, "user_limit", 0, 99) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let category_id = match optional_snowflake(&payload, "category_id") {
        Ok(value) => value,
        Err(response) => return response,
    };
    let visible = payload
        .get("visible")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let description = payload
        .get("description")
        .and_then(serde_json::Value::as_str)
        .filter(|d| !d.is_empty());

    match domain::tempvoice::create_preset(
        pool,
        guild_id,
        &name,
        &template_name,
        user_limit,
        category_id,
        visible,
        description,
    )
    .await
    {
        Ok(id) => (StatusCode::OK, Json(json!({ "id": id }))).into_response(),
        Err(error) => internal(error),
    }
}

/// Deletes a guild-specific preset (built-ins are rejected with 404).
pub async fn delete_preset(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path((guild_id, preset_id)): Path<(i64, i64)>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    match domain::tempvoice::delete_preset(pool, guild_id, preset_id).await {
        Ok(true) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "preset not found or built-in" })),
        )
            .into_response(),
        Err(error) => internal(error),
    }
}

/// Returns the guild audit log (newest first, max 100 entries).
pub async fn list_logs(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    match domain::tempvoice::list_log(pool, guild_id, 100).await {
        Ok(rows) => {
            let logs: Vec<serde_json::Value> = rows
                .into_iter()
                .map(|(id, channel_id, action, actor_id, details, created_at)| {
                    json!({
                        "id": id,
                        "channel_id": snowflake(channel_id),
                        "action": action,
                        "actor_id": snowflake(actor_id),
                        "details": details,
                        "created_at": created_at,
                    })
                })
                .collect();
            (StatusCode::OK, Json(json!({ "logs": logs }))).into_response()
        }
        Err(error) => internal(error),
    }
}

/// Returns usage statistics and the most active owners (spec §7).
pub async fn get_stats(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let (active, open_total, closed_total, avg_lifetime, unique_owners) =
        match domain::tempvoice::stats_summary(pool, guild_id).await {
            Ok(row) => row,
            Err(error) => return internal(error),
        };
    let top = match domain::tempvoice::top_owners(pool, guild_id, 5).await {
        Ok(rows) => rows,
        Err(error) => return internal(error),
    };

    let top_owners: Vec<serde_json::Value> = top
        .into_iter()
        .map(|(owner_id, total)| json!({ "user_id": snowflake(owner_id), "channels": total }))
        .collect();

    (
        StatusCode::OK,
        Json(json!({
            "active_channels": active,
            "total_created": open_total + closed_total,
            "total_deleted": closed_total,
            "avg_lifetime_s": avg_lifetime,
            "unique_owners": unique_owners,
            "top_owners": top_owners,
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{app_state, auth};
    use axum::http::header::COOKIE;
    use axum::http::{Method, Request};
    use axum::routing::{delete, get, post};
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
        let pool = create_pool(&format!("sqlite:file:api-tv-{n}?mode=memory&cache=shared"))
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
                    "/api/v1/servers/{guild_id}/tempvoice",
                    get(get_settings).put(put_settings),
                )
                .route(
                    "/api/v1/servers/{guild_id}/tempvoice/triggers",
                    get(get_triggers).post(add_trigger),
                )
                .route(
                    "/api/v1/servers/{guild_id}/tempvoice/triggers/{channel_id}",
                    delete(remove_trigger),
                )
                .route(
                    "/api/v1/servers/{guild_id}/tempvoice/presets",
                    post(create_preset),
                )
                .route(
                    "/api/v1/servers/{guild_id}/tempvoice/presets/{preset_id}",
                    delete(delete_preset),
                )
                .route("/api/v1/servers/{guild_id}/tempvoice/logs", get(list_logs))
                .route("/api/v1/servers/{guild_id}/tempvoice/stats", get(get_stats))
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

    fn valid_settings_payload() -> serde_json::Value {
        json!({
            "enabled": true,
            "template_name": "🔊 %user%",
            "user_limit": 5,
            "category_id": null,
            "delete_delay_s": 60,
            "afk_timeout_s": 300,
            "cooldown_s": 30,
            "auto_transfer": true
        })
    }

    #[tokio::test]
    async fn owner_reads_defaults_then_writes_custom_settings() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();

        // GET returns defaults when nothing is configured yet.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["settings"]["enabled"], true);
        assert_eq!(body["settings"]["delete_delay_s"], 120);

        // PUT persists custom values (guild-scoped).
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice",
                &token,
                Method::PUT,
                Some(valid_settings_payload()),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let cfg = domain::tempvoice::load_settings(&pool, 10).await.unwrap();
        assert_eq!(cfg.user_limit, 5);
        assert_eq!(cfg.delete_delay_s, 60);
        assert_eq!(cfg.template_name, "🔊 %user%");
    }

    #[tokio::test]
    async fn invalid_settings_payload_is_rejected() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();

        // Out-of-range user limit.
        let mut payload = valid_settings_payload();
        payload["user_limit"] = json!(200);
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice",
                &token,
                Method::PUT,
                Some(payload),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Missing field.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice",
                &token,
                Method::PUT,
                Some(json!({ "enabled": true })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn trigger_lifecycle_is_guild_scoped() {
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

        // Add trigger to guild 10 (snowflake transmitted as string).
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/triggers",
                &token,
                Method::POST,
                Some(json!({ "channel_id": "1537888774846021782", "preset_id": null })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Guild 10 lists exactly one trigger; guild 20 stays empty.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/triggers",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["triggers"].as_array().unwrap().len(), 1);
        assert_eq!(body["triggers"][0]["channel_id"], "1537888774846021782");

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/20/tempvoice/triggers",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["triggers"].as_array().unwrap().len(), 0);

        // Removing an unknown trigger returns 404, removing the real one 200.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/triggers/999",
                &token,
                Method::DELETE,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/triggers/1537888774846021782",
                &token,
                Method::DELETE,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn presets_list_builtins_and_guild_presets() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();

        // Built-ins are visible (5 from migration 0005).
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/triggers",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["presets"].as_array().unwrap().len(), 5);

        // Create a guild preset, verify it appears and is deletable.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/presets",
                &token,
                Method::POST,
                Some(json!({
                    "name": "Anime-Raum",
                    "template_name": "🎌 %user%",
                    "user_limit": 8,
                    "visible": true
                })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let preset_id = body["id"].as_i64().unwrap();

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/triggers",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["presets"].as_array().unwrap().len(), 6);

        let res = app
            .clone()
            .oneshot(request(
                &format!("/api/v1/servers/10/tempvoice/presets/{preset_id}"),
                &token,
                Method::DELETE,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn logs_and_stats_are_guild_scoped() {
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

        sqlx::query(
            "INSERT INTO voice_log (guild_id, channel_id, action, actor_id, details)
             VALUES (10, 555, 'created', 42, '{}'), (20, 666, 'deleted', 43, '{}')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/logs",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        let logs = body["logs"].as_array().unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0]["action"], "created");
        assert_eq!(logs[0]["channel_id"], "555");

        // Stats: one open channel in guild 10 only.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice/stats",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["active_channels"], 0);
        assert_eq!(body["total_created"], 0);
    }

    #[tokio::test]
    async fn unknown_server_404_and_missing_auth_401() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;

        // Unknown server -> 404.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/99/tempvoice",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Missing/invalid session -> 401.
        let res = app
            .clone()
            .oneshot(request(
                "/api/v1/servers/10/tempvoice",
                "invalid",
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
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
                "/api/v1/servers/10/tempvoice",
                &token,
                Method::GET,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
}
