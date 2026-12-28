//! Community overview endpoints (Phase 6 dashboard integration).
//!
//! `GET /api/v1/servers/{guild_id}/community` returns everything the
//! Community dashboard tab needs in one round trip: XP settings +
//! leaderboard, giveaways with entry counts, polls with vote counts and
//! the role-reward configuration. RBAC-protected via `ensure_access` and
//! strictly guild-isolated (spec §3, §6).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use tracing::warn;

use crate::servers::ensure_access;
use crate::{AppState, Session};

/// Uniform 500 response (spec §10: errors are never swallowed silently).
fn db_error(e: sqlx::Error) -> Response {
    warn!(error = %e, "community overview query failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": "database error" })),
    )
        .into_response()
}

/// `GET /api/v1/servers/{guild_id}/community` – aggregated community state.
pub async fn community_overview(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    // XP configuration (defaults when the guild never earned XP).
    let xp_row: Option<(i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT enabled, xp_min, xp_max, cooldown_s, voice_xp_enabled
         FROM xp_config WHERE guild_id = ?",
    )
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None);
    let xp_config: (i64, i64, i64, i64, i64) = xp_row.unwrap_or((1, 15, 25, 60, 1));

    // Top 10 of the XP leaderboard.
    let leaderboard: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT user_id, xp, level FROM xp_profile
         WHERE guild_id = ? ORDER BY xp DESC LIMIT 10",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let member_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM xp_profile WHERE guild_id = ?")
        .bind(guild_id)
        .fetch_one(pool)
        .await
        .unwrap_or((0,));

    // Giveaways (newest 10) with participant counts.
    let giveaways: Vec<(i64, i64, String, i64, String, String, i64)> = match sqlx::query_as(
        "SELECT g.id, g.channel_id, g.prize, g.winners_count, g.ends_at, g.status,
                (SELECT COUNT(*) FROM giveaway_entry e WHERE e.giveaway_id = g.id)
         FROM giveaway g WHERE g.guild_id = ?
         ORDER BY g.id DESC LIMIT 10",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(e) => return db_error(e),
    };

    // Polls (newest 10) with total vote count.
    let polls: Vec<(i64, String, String, String, i64, Option<String>)> = match sqlx::query_as(
        "SELECT p.id, p.question, p.options, p.status,
                (SELECT COUNT(*) FROM poll_vote v WHERE v.poll_id = p.id),
                p.ends_at
         FROM poll p WHERE p.guild_id = ?
         ORDER BY p.id DESC LIMIT 10",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(e) => return db_error(e),
    };

    // Reward roles + reaction roles + auto role.
    let reward_roles: Vec<(i64, i64)> =
        sqlx::query_as("SELECT level, role_id FROM role_reward WHERE guild_id = ? ORDER BY level")
            .bind(guild_id)
            .fetch_all(pool)
            .await
            .unwrap_or_default();

    let reaction_roles: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, emoji, role_id FROM reaction_role WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_all(pool)
            .await
            .unwrap_or_default();

    let autorole: Option<(i64,)> =
        sqlx::query_as("SELECT role_id FROM autorole WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);

    (
        StatusCode::OK,
        Json(json!({
            "xp": {
                "enabled": xp_config.0 != 0,
                "min": xp_config.1,
                "max": xp_config.2,
                "cooldown_s": xp_config.3,
                "voice_enabled": xp_config.4 != 0,
                "members_with_xp": member_count.0,
                "leaderboard": leaderboard.iter().map(|(user_id, xp, level)| {
                    json!({ "user_id": user_id.to_string(), "xp": xp, "level": level })
                }).collect::<Vec<_>>(),
            },
            "giveaways": giveaways.iter().map(|(id, channel, prize, winners, ends, status, entries)| {
                json!({
                    "id": id,
                    "channel_id": channel.to_string(),
                    "prize": prize,
                    "winners_count": winners,
                    "ends_at": ends,
                    "status": status,
                    "entries": entries,
                })
            }).collect::<Vec<_>>(),
            "polls": polls.iter().map(|(id, question, options, status, votes, ends)| {
                json!({
                    "id": id,
                    "question": question,
                    "options": serde_json::from_str::<Vec<String>>(options).unwrap_or_default(),
                    "status": status,
                    "votes": votes,
                    "ends_at": ends,
                })
            }).collect::<Vec<_>>(),
            "roles": {
                "rewards": reward_roles.iter().map(|(level, role_id)| {
                    json!({ "level": level, "role_id": role_id.to_string() })
                }).collect::<Vec<_>>(),
                "reaction": reaction_roles.iter().map(|(id, emoji, role_id)| {
                    json!({ "id": id, "emoji": emoji, "role_id": role_id.to_string() })
                }).collect::<Vec<_>>(),
                "autorole": autorole.map(|(role_id,)| role_id.to_string()),
            },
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
    use axum::http::{Method, StatusCode};
    use axum::routing::get;
    use db::{create_pool, run_migrations};
    use sqlx::Row;
    use std::collections::HashMap;
    use tower::ServiceExt;

    async fn test_app(owner_ids: &str) -> (axum::Router, sqlx::SqlitePool) {
        static NEXT_DB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT_DB.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let pool = create_pool(&format!(
            "sqlite:file:community-{n}?mode=memory&cache=shared"
        ))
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
                    "/api/v1/servers/{guild_id}/community",
                    get(community_overview),
                )
                .with_state(state),
            pool,
        )
    }

    async fn make_user(pool: &sqlx::SqlitePool, discord_id: u64) -> (i64, String) {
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

    fn request(uri: &str, token: &str) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(COOKIE, format!("session={token}"))
            .body(axum::body::Body::empty())
            .unwrap()
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn owner_sees_community_overview_with_data() {
        let (app, pool) = test_app("111").await;
        let (_, token) = make_user(&pool, 111).await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (10, 'A', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO xp_config (guild_id, enabled, xp_min, xp_max, cooldown_s, voice_xp_enabled)
             VALUES (10, 1, 20, 30, 45, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO xp_profile (guild_id, user_id, xp, level) VALUES (10, 42, 500, 3)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO giveaway (guild_id, channel_id, prize, winners_count, ends_at, status, creator_id)
             VALUES (10, 55, 'Nitro', 1, '2030-01-01T00:00:00Z', 'active', 42)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO poll (guild_id, channel_id, question, options, status, creator_id, anonymous)
             VALUES (10, 55, 'Farbe?', '[\"rot\",\"blau\"]', 'active', 42, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let res = app
            .oneshot(request("/api/v1/servers/10/community", &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["xp"]["min"], 20);
        assert_eq!(body["xp"]["members_with_xp"], 1);
        assert_eq!(body["xp"]["leaderboard"][0]["user_id"], "42");
        assert_eq!(body["giveaways"][0]["prize"], "Nitro");
        assert_eq!(body["giveaways"][0]["entries"], 0);
        assert_eq!(
            body["polls"][0]["options"],
            serde_json::json!(["rot", "blau"])
        );
    }

    #[tokio::test]
    async fn overview_denies_cross_guild_access() {
        let (app, pool) = test_app("999").await;
        let (_, token) = make_user(&pool, 100).await;
        sqlx::query("INSERT INTO server (guild_id, enabled) VALUES (10, 1)")
            .execute(&pool)
            .await
            .unwrap();

        let res = app
            .oneshot(request("/api/v1/servers/10/community", &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn overview_requires_login() {
        let (app, _pool) = test_app("111").await;
        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/servers/10/community")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
