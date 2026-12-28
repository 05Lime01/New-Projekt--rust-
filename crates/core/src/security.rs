//! Security domain logic (Phase 4, part 2).
//!
//! Per-guild security configuration, whitelist management, security event
//! recording and lockdown state. All operations are guild-scoped.

use sqlx::SqlitePool;

use shared::error::{AppError, Result};

/// Effective security configuration for one guild.
///
/// Defaults follow `moderation_config` column defaults; a guild without a
/// config row simply gets the defaults.
#[derive(Debug, Clone)]
pub struct SecurityConfig {
    /// Anti-spam detection enabled.
    pub antispam_enabled: bool,
    /// Max messages per `antispam_interval_s` before action.
    pub antispam_max_msgs: i64,
    /// Sliding window for anti-spam, in seconds.
    pub antispam_interval_s: i64,
    /// Anti-raid detection enabled.
    pub antiraid_enabled: bool,
    /// Members with younger accounts are rejected.
    pub min_account_age_days: i64,
    /// Max joins per hour before raid action.
    pub max_joins_per_hour: i64,
    /// Domains allowed in links (phishing protection whitelist).
    pub link_whitelist: Vec<String>,
    /// Action on violations: `warn`, `timeout`, `kick`, `ban`, `none`.
    pub autoaction: String,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            antispam_enabled: true,
            antispam_max_msgs: 5,
            antispam_interval_s: 5,
            antiraid_enabled: true,
            min_account_age_days: 0,
            max_joins_per_hour: 10,
            link_whitelist: Vec::new(),
            autoaction: "warn".into(),
        }
    }
}

/// Raw database row of the `moderation_config` security columns.
#[derive(sqlx::FromRow)]
struct ConfigRow {
    antispam_enabled: i64,
    antispam_max_msgs: i64,
    antispam_interval_s: i64,
    antiraid_enabled: i64,
    min_account_age_days: i64,
    max_joins_per_hour: i64,
    link_whitelist: String,
    autoaction: String,
}

/// Loads the security configuration of a guild (defaults when absent).
pub async fn load_config(pool: &SqlitePool, guild_id: i64) -> Result<SecurityConfig> {
    let row: Option<ConfigRow> = sqlx::query_as(
        r#"
        SELECT antispam_enabled, antispam_max_msgs, antispam_interval_s,
               antiraid_enabled, min_account_age_days, max_joins_per_hour,
               link_whitelist, autoaction
        FROM moderation_config WHERE guild_id = ?
        "#,
    )
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;

    let Some(row) = row else {
        return Ok(SecurityConfig::default());
    };

    Ok(SecurityConfig {
        antispam_enabled: row.antispam_enabled != 0,
        antispam_max_msgs: row.antispam_max_msgs,
        antispam_interval_s: row.antispam_interval_s,
        antiraid_enabled: row.antiraid_enabled != 0,
        min_account_age_days: row.min_account_age_days,
        max_joins_per_hour: row.max_joins_per_hour,
        link_whitelist: serde_json::from_str(&row.link_whitelist).unwrap_or_default(),
        autoaction: row.autoaction,
    })
}

/// Whether a user is whitelisted in the guild (bypasses security actions).
pub async fn is_whitelisted(pool: &SqlitePool, guild_id: i64, user_id: i64) -> Result<bool> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT user_id FROM whitelist WHERE guild_id = ? AND user_id = ?")
            .bind(guild_id)
            .bind(user_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("db", e))?;
    Ok(row.is_some())
}

/// Adds a user to the guild whitelist.
pub async fn add_to_whitelist(
    pool: &SqlitePool,
    guild_id: i64,
    user_id: i64,
    added_by: Option<i64>,
) -> Result<()> {
    sqlx::query("INSERT OR IGNORE INTO whitelist (guild_id, user_id, added_by) VALUES (?, ?, ?)")
        .bind(guild_id)
        .bind(user_id)
        .bind(added_by)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("db", e))?;
    Ok(())
}

/// Removes a user from the guild whitelist.
pub async fn remove_from_whitelist(pool: &SqlitePool, guild_id: i64, user_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM whitelist WHERE guild_id = ? AND user_id = ?")
        .bind(guild_id)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("db", e))?;
    Ok(())
}

/// Lists the guild whitelist (user ids).
pub async fn list_whitelist(pool: &SqlitePool, guild_id: i64) -> Result<Vec<i64>> {
    let rows: Vec<(i64,)> =
        sqlx::query_as("SELECT user_id FROM whitelist WHERE guild_id = ? ORDER BY user_id")
            .bind(guild_id)
            .fetch_all(pool)
            .await
            .map_err(|e| AppError::subsystem("db", e))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Inserts or updates the security configuration of a guild.
#[allow(clippy::too_many_arguments)]
pub async fn save_config(
    pool: &SqlitePool,
    guild_id: i64,
    antispam_enabled: bool,
    antispam_max_msgs: i64,
    antispam_interval_s: i64,
    antiraid_enabled: bool,
    min_account_age_days: i64,
    max_joins_per_hour: i64,
    link_whitelist: &[String],
    autoaction: &str,
) -> Result<()> {
    let whitelist_json = serde_json::to_string(link_whitelist)
        .map_err(|e| AppError::Config(format!("whitelist serialization: {e}")))?;
    sqlx::query(
        r#"
        INSERT INTO moderation_config
            (guild_id, antispam_enabled, antispam_max_msgs, antispam_interval_s,
             antiraid_enabled, min_account_age_days, max_joins_per_hour,
             link_whitelist, autoaction)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT (guild_id) DO UPDATE SET
            antispam_enabled = excluded.antispam_enabled,
            antispam_max_msgs = excluded.antispam_max_msgs,
            antispam_interval_s = excluded.antispam_interval_s,
            antiraid_enabled = excluded.antiraid_enabled,
            min_account_age_days = excluded.min_account_age_days,
            max_joins_per_hour = excluded.max_joins_per_hour,
            link_whitelist = excluded.link_whitelist,
            autoaction = excluded.autoaction
        "#,
    )
    .bind(guild_id)
    .bind(i64::from(antispam_enabled))
    .bind(antispam_max_msgs)
    .bind(antispam_interval_s)
    .bind(i64::from(antiraid_enabled))
    .bind(min_account_age_days)
    .bind(max_joins_per_hour)
    .bind(whitelist_json)
    .bind(autoaction)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;
    Ok(())
}

/// Records a security event (never silently swallowed).
pub async fn record_event(
    pool: &SqlitePool,
    guild_id: i64,
    event_type: &str,
    user_id: Option<i64>,
    action_taken: Option<&str>,
    details: serde_json::Value,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO security_event (guild_id, event_type, user_id, action_taken, details)
        VALUES (?, ?, ?, ?, ?)
        "#,
    )
    .bind(guild_id)
    .bind(event_type)
    .bind(user_id)
    .bind(action_taken)
    .bind(details.to_string())
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;
    Ok(())
}

/// Sets or clears the guild lockdown state.
pub async fn set_lockdown(
    pool: &SqlitePool,
    guild_id: i64,
    locked: bool,
    locked_by: Option<i64>,
    reason: Option<&str>,
) -> Result<()> {
    let locked_at = locked.then(crate::moderation::now_rfc3339);
    sqlx::query(
        r#"
        INSERT INTO lockdown_state (guild_id, locked, locked_at, locked_by, reason)
        VALUES (?, ?, ?, ?, ?)
        ON CONFLICT (guild_id) DO UPDATE SET
            locked = excluded.locked,
            locked_at = excluded.locked_at,
            locked_by = excluded.locked_by,
            reason = excluded.reason
        "#,
    )
    .bind(guild_id)
    .bind(i64::from(locked))
    .bind(locked_at)
    .bind(locked_by)
    .bind(reason)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;
    Ok(())
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use db::{create_pool, run_migrations};

    async fn fresh_pool(tag: &str) -> SqlitePool {
        let pool = create_pool(&format!("sqlite:file:sec-{tag}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (100, 'T', 1)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn default_config_without_row() {
        let pool = fresh_pool("defaults").await;
        let cfg = load_config(&pool, 100).await.unwrap();
        assert!(cfg.antispam_enabled);
        assert_eq!(cfg.antispam_max_msgs, 5);
        assert_eq!(cfg.autoaction, "warn");
        assert!(cfg.link_whitelist.is_empty());
    }

    #[tokio::test]
    async fn custom_config_is_read() {
        let pool = fresh_pool("custom").await;
        sqlx::query(
            r#"
            INSERT INTO moderation_config
                (guild_id, antispam_enabled, antispam_max_msgs, antispam_interval_s,
                 antiraid_enabled, min_account_age_days, max_joins_per_hour,
                 link_whitelist, autoaction)
            VALUES (100, 0, 3, 10, 1, 7, 2, '["example.com"]', 'ban')
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        let cfg = load_config(&pool, 100).await.unwrap();
        assert!(!cfg.antispam_enabled);
        assert_eq!(cfg.antispam_max_msgs, 3);
        assert_eq!(cfg.antispam_interval_s, 10);
        assert_eq!(cfg.min_account_age_days, 7);
        assert_eq!(cfg.max_joins_per_hour, 2);
        assert_eq!(cfg.link_whitelist, vec!["example.com".to_string()]);
        assert_eq!(cfg.autoaction, "ban");
    }

    #[tokio::test]
    async fn whitelist_roundtrip_is_guild_scoped() {
        let pool = fresh_pool("whitelist").await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (200, 'T2', 1)")
            .execute(&pool)
            .await
            .unwrap();

        add_to_whitelist(&pool, 100, 42, Some(7)).await.unwrap();
        // Idempotent (INSERT OR IGNORE).
        add_to_whitelist(&pool, 100, 42, Some(7)).await.unwrap();

        assert!(is_whitelisted(&pool, 100, 42).await.unwrap());
        // Strict guild isolation: not whitelisted in guild 200.
        assert!(!is_whitelisted(&pool, 200, 42).await.unwrap());
        assert!(!is_whitelisted(&pool, 100, 43).await.unwrap());
    }

    #[tokio::test]
    async fn security_event_is_recorded_with_details() {
        let pool = fresh_pool("events").await;
        record_event(
            &pool,
            100,
            "antispam",
            Some(42),
            Some("timeout"),
            serde_json::json!({ "count": 6 }),
        )
        .await
        .unwrap();

        let (kind, user, action, details): (String, Option<i64>, Option<String>, String) =
            sqlx::query_as(
                "SELECT event_type, user_id, action_taken, details FROM security_event WHERE guild_id = 100",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(kind, "antispam");
        assert_eq!(user, Some(42));
        assert_eq!(action.as_deref(), Some("timeout"));
        assert!(details.contains("\"count\":6"));
    }

    #[tokio::test]
    async fn lockdown_set_and_clear() {
        let pool = fresh_pool("lockdown").await;
        set_lockdown(&pool, 100, true, Some(7), Some("raid"))
            .await
            .unwrap();
        let (locked, reason): (i64, Option<String>) =
            sqlx::query_as("SELECT locked, reason FROM lockdown_state WHERE guild_id = 100")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(locked, 1);
        assert_eq!(reason.as_deref(), Some("raid"));

        set_lockdown(&pool, 100, false, None, None).await.unwrap();
        let (locked, at): (i64, Option<String>) =
            sqlx::query_as("SELECT locked, locked_at FROM lockdown_state WHERE guild_id = 100")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(locked, 0);
        assert!(at.is_none());
    }
}
