//! Moderation domain logic (Phase 4).
//!
//! Pure database operations for moderation cases and warnings. Everything is
//! guild-scoped: every function takes a `guild_id` and filters on it, so data
//! of different servers can never mix (spec §3).

use sqlx::SqlitePool;

use shared::error::{AppError, Result};

/// Current UTC timestamp as RFC 3339 text (second precision).
#[must_use]
pub fn now_rfc3339() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A moderation case as stored in `mod_case`.
#[derive(Debug, Clone)]
pub struct ModCase {
    /// Case id (used by `warn.case_id` and `mod_log.case_id`).
    pub id: i64,
    /// One of `ban`, `kick`, `timeout`, `warn`, `note`.
    pub case_type: String,
    /// Discord user id of the moderated user.
    pub target_user_id: i64,
    /// Discord user id of the moderator.
    pub mod_user_id: i64,
    /// Optional human-readable reason.
    pub reason: Option<String>,
    /// Whether the case is still active (timeouts auto-expire logically).
    pub active: bool,
    /// Expiry (timeouts), RFC 3339 text or `None`.
    pub expires_at: Option<String>,
    /// Creation timestamp (RFC 3339 text).
    pub created_at: String,
}

/// A warning row as stored in `warn`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Warn {
    /// Warning id.
    pub id: i64,
    /// Id of the originating moderation case.
    pub case_id: i64,
    /// Moderator's Discord user id.
    pub mod_user_id: i64,
    /// Optional reason.
    pub reason: Option<String>,
    /// Creation timestamp (RFC 3339 text).
    pub created_at: String,
}

/// Whether a guild is enabled (activated by the bot owner, spec §3).
///
/// Moderation commands must refuse to act on inactive guilds.
/// Whether the guild is available for bot use: registered, owner-enabled
/// and not in dashboard maintenance mode (spec §14).
///
/// Maintenance mode therefore blocks *all* command entry points (moderation,
/// tickets, community, voice triggers, security automation) with a single
/// check, while `server.enabled` keeps its pure owner-gate meaning.
pub async fn is_guild_enabled(pool: &SqlitePool, guild_id: i64) -> Result<bool> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT enabled FROM server WHERE guild_id = ? AND maintenance_mode = 0")
            .bind(guild_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("db", e))?;
    Ok(row.is_some_and(|(enabled,)| enabled != 0))
}

/// Whether the guild is in dashboard maintenance mode (spec §14).
pub async fn is_guild_maintenance(pool: &SqlitePool, guild_id: i64) -> Result<bool> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT maintenance_mode FROM server WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("db", e))?;
    Ok(row.is_some_and(|(m,)| m != 0))
}

/// Records a moderation case and, for warnings, the linked `warn` row.
///
/// Returns the new case id. `expires_at` is expected as RFC 3339 text
/// (timeouts only).
#[allow(clippy::too_many_arguments)]
pub async fn record_case(
    pool: &SqlitePool,
    guild_id: i64,
    case_type: &str,
    target_user_id: i64,
    mod_user_id: i64,
    reason: Option<&str>,
    expires_at: Option<&str>,
) -> Result<i64> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AppError::subsystem("db", e))?;

    let case_id: (i64,) = sqlx::query_as(
        r#"
        INSERT INTO mod_case (guild_id, case_type, target_user_id, mod_user_id, reason, expires_at)
        VALUES (?, ?, ?, ?, ?, ?)
        RETURNING id
        "#,
    )
    .bind(guild_id)
    .bind(case_type)
    .bind(target_user_id)
    .bind(mod_user_id)
    .bind(reason)
    .bind(expires_at)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;

    if case_type == "warn" {
        sqlx::query(
            r#"
            INSERT INTO warn (guild_id, case_id, user_id, mod_user_id, reason)
            VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(guild_id)
        .bind(case_id.0)
        .bind(target_user_id)
        .bind(mod_user_id)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::subsystem("db", e))?;
    }

    tx.commit()
        .await
        .map_err(|e| AppError::subsystem("db", e))?;
    Ok(case_id.0)
}

/// Lists warnings of a user in one guild, newest first.
pub async fn list_warnings(pool: &SqlitePool, guild_id: i64, user_id: i64) -> Result<Vec<Warn>> {
    sqlx::query_as::<_, Warn>(
        r#"
        SELECT id, case_id, mod_user_id, reason, created_at
        FROM warn
        WHERE guild_id = ? AND user_id = ?
        ORDER BY created_at DESC, id DESC
        "#,
    )
    .bind(guild_id)
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))
}

/// Counts active warnings of a user in one guild.
pub async fn count_active_warnings(pool: &SqlitePool, guild_id: i64, user_id: i64) -> Result<i64> {
    let row: Option<(i64,)> = sqlx::query_as(
        r#"
        SELECT COUNT(*)
        FROM warn w
        JOIN mod_case c ON c.id = w.case_id
        WHERE w.guild_id = ? AND w.user_id = ? AND c.active = 1
        "#,
    )
    .bind(guild_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;
    Ok(row.map(|(n,)| n).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use db::{create_pool, run_migrations};

    async fn fresh_pool(tag: &str) -> SqlitePool {
        let pool = create_pool(&format!("sqlite:file:mod-{tag}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        // mod_case references server(guild_id), so a guild must exist.
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (100, 'T', 1)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn guild_enabled_reflects_flag() {
        let pool = fresh_pool("enabled").await;
        assert!(is_guild_enabled(&pool, 100).await.unwrap());
        assert!(!is_guild_enabled(&pool, 999).await.unwrap());
    }

    #[tokio::test]
    async fn warn_case_creates_linked_warn_row() {
        let pool = fresh_pool("warn").await;
        let case_id = record_case(&pool, 100, "warn", 42, 7, Some("Spam"), None)
            .await
            .unwrap();
        assert!(case_id > 0);

        let warnings = list_warnings(&pool, 100, 42).await.unwrap();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].case_id, case_id);
        assert_eq!(warnings[0].reason.as_deref(), Some("Spam"));
        assert_eq!(count_active_warnings(&pool, 100, 42).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn non_warn_cases_do_not_create_warn_rows() {
        let pool = fresh_pool("kick").await;
        record_case(&pool, 100, "kick", 42, 7, None, None)
            .await
            .unwrap();
        assert_eq!(list_warnings(&pool, 100, 42).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn warnings_are_guild_isolated() {
        let pool = fresh_pool("isolation").await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (200, 'T2', 1)")
            .execute(&pool)
            .await
            .unwrap();
        record_case(&pool, 100, "warn", 42, 7, None, None)
            .await
            .unwrap();
        // Same user, other guild: no warnings there.
        assert_eq!(list_warnings(&pool, 200, 42).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn deactivated_case_reduces_active_count() {
        let pool = fresh_pool("active").await;
        record_case(&pool, 100, "warn", 42, 7, None, None)
            .await
            .unwrap();
        assert_eq!(count_active_warnings(&pool, 100, 42).await.unwrap(), 1);
        sqlx::query("UPDATE mod_case SET active = 0")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(count_active_warnings(&pool, 100, 42).await.unwrap(), 0);
    }
}
