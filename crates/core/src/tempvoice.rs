//! Professional temp voice system domain logic (Phase 6 extension).
//!
//! Guild-scoped persistence for the full temp voice system: join-to-create
//! trigger channels, presets, blacklists, audit logging and statistics.
//! All functions take `guild_id` and never touch other guilds (spec §3).

use shared::error::{AppError, Result};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

/// Row shape of the extended settings SELECT.
type SettingsRow = (i64, String, i64, Option<i64>, i64, i64, i64, i64);

/// Extended temp voice configuration of a guild.
#[derive(Debug, Clone)]
pub struct TempVoiceSettings {
    /// System enabled/disabled.
    pub enabled: bool,
    /// Default channel name template (`%user%` placeholder).
    pub template_name: String,
    /// Default user limit (0 = unlimited).
    pub user_limit: i64,
    /// Target category for created channels (None = same as trigger).
    pub category_id: Option<i64>,
    /// Delay in seconds before an empty channel is deleted.
    pub delete_delay_s: i64,
    /// AFK timeout in seconds (0 = disabled).
    pub afk_timeout_s: i64,
    /// Cooldown in seconds between channel creations per user.
    pub cooldown_s: i64,
    /// Automatic owner transfer to the next member (1) or delete (0).
    pub auto_transfer: bool,
}

impl Default for TempVoiceSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            template_name: "🔊 %user%".to_string(),
            user_limit: 0,
            category_id: None,
            delete_delay_s: 120,
            afk_timeout_s: 300,
            cooldown_s: 30,
            auto_transfer: true,
        }
    }
}

/// Loads the extended settings; defaults when no row exists yet.
pub async fn load_settings(pool: &SqlitePool, guild_id: i64) -> Result<TempVoiceSettings> {
    let row: Option<SettingsRow> = sqlx::query_as(
        "SELECT enabled, template_name, user_limit, category_id, delete_delay_s,
                afk_timeout_s, cooldown_s, auto_transfer
         FROM voice_channel_config WHERE guild_id = ?",
    )
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-settings-load", e))?;
    Ok(row.map(TempVoiceSettings::from).unwrap_or_default())
}

impl From<SettingsRow> for TempVoiceSettings {
    fn from(
        (enabled, template_name, user_limit, category_id, delay, afk, cooldown, transfer): SettingsRow,
    ) -> Self {
        Self {
            enabled: enabled != 0,
            template_name,
            user_limit,
            category_id,
            delete_delay_s: delay,
            afk_timeout_s: afk,
            cooldown_s: cooldown,
            auto_transfer: transfer != 0,
        }
    }
}

/// Updates the extended settings of a guild (upsert).
#[allow(clippy::too_many_arguments)]
pub async fn save_settings(
    pool: &SqlitePool,
    guild_id: i64,
    enabled: bool,
    template_name: &str,
    user_limit: i64,
    category_id: Option<i64>,
    delete_delay_s: i64,
    afk_timeout_s: i64,
    cooldown_s: i64,
    auto_transfer: bool,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO voice_channel_config
            (guild_id, enabled, template_name, user_limit, category_id,
             delete_delay_s, afk_timeout_s, cooldown_s, auto_transfer)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT (guild_id) DO UPDATE SET
            enabled        = excluded.enabled,
            template_name  = excluded.template_name,
            user_limit     = excluded.user_limit,
            category_id    = excluded.category_id,
            delete_delay_s = excluded.delete_delay_s,
            afk_timeout_s  = excluded.afk_timeout_s,
            cooldown_s     = excluded.cooldown_s,
            auto_transfer  = excluded.auto_transfer
        "#,
    )
    .bind(guild_id)
    .bind(i64::from(enabled))
    .bind(template_name)
    .bind(user_limit)
    .bind(category_id)
    .bind(delete_delay_s)
    .bind(afk_timeout_s)
    .bind(cooldown_s)
    .bind(i64::from(auto_transfer))
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-settings-save", e))?;
    Ok(())
}
// ---------------------------------------------------------------------------
// Trigger channels (several per guild)
// ---------------------------------------------------------------------------

/// A join-to-create trigger channel row.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TriggerChannel {
    pub guild_id: i64,
    pub channel_id: i64,
    pub preset_id: Option<i64>,
    pub sort_order: i64,
}

/// Adds a trigger channel (idempotent: re-adding the same channel is a no-op).
pub async fn add_trigger(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    preset_id: Option<i64>,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO voice_trigger_channel (guild_id, channel_id, preset_id)
        VALUES (?, ?, ?)
        ON CONFLICT (guild_id, channel_id) DO UPDATE SET preset_id = excluded.preset_id
        "#,
    )
    .bind(guild_id)
    .bind(channel_id)
    .bind(preset_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-trigger-add", e))?;
    Ok(())
}

/// Removes a trigger channel. Returns true when a row was removed.
pub async fn remove_trigger(pool: &SqlitePool, guild_id: i64, channel_id: i64) -> Result<bool> {
    let result =
        sqlx::query("DELETE FROM voice_trigger_channel WHERE guild_id = ? AND channel_id = ?")
            .bind(guild_id)
            .bind(channel_id)
            .execute(pool)
            .await
            .map_err(|e| AppError::subsystem("tempvoice-trigger-remove", e))?;
    Ok(result.rows_affected() > 0)
}

/// Lists all trigger channels of a guild, sorted by sort order.
pub async fn list_triggers(pool: &SqlitePool, guild_id: i64) -> Result<Vec<TriggerChannel>> {
    sqlx::query_as::<_, TriggerChannel>(
        "SELECT guild_id, channel_id, preset_id, sort_order
         FROM voice_trigger_channel WHERE guild_id = ? ORDER BY sort_order, channel_id",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-trigger-list", e))
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

/// A channel preset (built-ins have `preset_key` set and `guild_id` NULL).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Preset {
    pub id: i64,
    pub guild_id: Option<i64>,
    pub preset_key: Option<String>,
    pub name: String,
    pub template_name: String,
    pub user_limit: i64,
    pub category_id: Option<i64>,
    pub visible: bool,
    pub description: Option<String>,
}

/// Row shape of the preset list SELECT.
type PresetRow = (
    i64,
    Option<i64>,
    Option<String>,
    String,
    String,
    i64,
    Option<i64>,
    i64,
    Option<String>,
);

/// Lists built-in presets plus the guild's own presets.
pub async fn list_presets(pool: &SqlitePool, guild_id: i64) -> Result<Vec<Preset>> {
    let rows: Vec<PresetRow> = sqlx::query_as(
        r#"
            SELECT id, guild_id, preset_key, name, template_name, user_limit,
                   category_id, visible, description
            FROM voice_preset
            WHERE guild_id IS NULL OR guild_id = ?
            ORDER BY (guild_id IS NULL) DESC, name
            "#,
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-presets-list", e))?;
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                guild_id,
                preset_key,
                name,
                template_name,
                user_limit,
                category_id,
                visible,
                description,
            )| Preset {
                id,
                guild_id,
                preset_key,
                name,
                template_name,
                user_limit,
                category_id,
                visible: visible != 0,
                description,
            },
        )
        .collect())
}

/// Creates a guild-specific preset. Returns the new preset id.
#[allow(clippy::too_many_arguments)]
pub async fn create_preset(
    pool: &SqlitePool,
    guild_id: i64,
    name: &str,
    template_name: &str,
    user_limit: i64,
    category_id: Option<i64>,
    visible: bool,
    description: Option<&str>,
) -> Result<i64> {
    let row: (i64,) = sqlx::query_as(
        r#"
        INSERT INTO voice_preset
            (guild_id, name, template_name, user_limit, category_id, visible, description)
        VALUES (?, ?, ?, ?, ?, ?, ?)
        RETURNING id
        "#,
    )
    .bind(guild_id)
    .bind(name)
    .bind(template_name)
    .bind(user_limit)
    .bind(category_id)
    .bind(i64::from(visible))
    .bind(description)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-preset-create", e))?;
    Ok(row.0)
}

/// Deletes a guild preset. Built-ins cannot be deleted (returns false).
pub async fn delete_preset(pool: &SqlitePool, guild_id: i64, preset_id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM voice_preset WHERE id = ? AND guild_id = ?")
        .bind(preset_id)
        .bind(guild_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("tempvoice-preset-delete", e))?;
    Ok(result.rows_affected() > 0)
}

// ---------------------------------------------------------------------------
// Personal blacklist (per channel owner)
// ---------------------------------------------------------------------------

/// Adds a user to the personal blacklist of a temp channel.
pub async fn blacklist_add(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    user_id: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO voice_blacklist (channel_id, guild_id, user_id) VALUES (?, ?, ?)
         ON CONFLICT (channel_id, user_id) DO NOTHING",
    )
    .bind(channel_id)
    .bind(guild_id)
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-blacklist-add", e))?;
    Ok(())
}

/// Removes a user from the blacklist of a channel.
pub async fn blacklist_remove(pool: &SqlitePool, channel_id: i64, user_id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM voice_blacklist WHERE channel_id = ? AND user_id = ?")
        .bind(channel_id)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("tempvoice-blacklist-remove", e))?;
    Ok(result.rows_affected() > 0)
}

/// Lists blacklisted user ids of a channel.
pub async fn blacklist_list(pool: &SqlitePool, channel_id: i64) -> Result<Vec<i64>> {
    sqlx::query_scalar(
        "SELECT user_id FROM voice_blacklist WHERE channel_id = ? ORDER BY created_at",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-blacklist-list", e))
}

/// Checks whether a user is blacklisted in a channel.
pub async fn blacklist_contains(pool: &SqlitePool, channel_id: i64, user_id: i64) -> Result<bool> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT 1 FROM voice_blacklist WHERE channel_id = ? AND user_id = ?")
            .bind(channel_id)
            .bind(user_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("tempvoice-blacklist-check", e))?;
    Ok(row.is_some())
}

// ---------------------------------------------------------------------------
// Audit log
// ---------------------------------------------------------------------------

/// Records a temp voice audit event.
pub async fn log_event(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    action: &str,
    actor_id: i64,
    details: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO voice_log (guild_id, channel_id, action, actor_id, details)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(guild_id)
    .bind(channel_id)
    .bind(action)
    .bind(actor_id)
    .bind(details)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-log", e))?;
    Ok(())
}

/// Lists audit events of a guild, newest first.
#[allow(clippy::type_complexity)]
pub async fn list_log(
    pool: &SqlitePool,
    guild_id: i64,
    limit: i64,
) -> Result<Vec<(i64, i64, String, i64, Option<String>, String)>> {
    sqlx::query_as(
        r#"
        SELECT id, channel_id, action, actor_id, details, created_at
        FROM voice_log WHERE guild_id = ?
        ORDER BY id DESC LIMIT ?
        "#,
    )
    .bind(guild_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-log-list", e))
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

/// Opens a stat entry when a channel is created.
pub async fn stat_open(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    owner_id: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO voice_stat_open (channel_id, guild_id, owner_id)
         VALUES (?, ?, ?)",
    )
    .bind(channel_id)
    .bind(guild_id)
    .bind(owner_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-stat-open", e))?;
    Ok(())
}

/// Closes a stat entry and records the lifetime in seconds.
pub async fn stat_close(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    owner_id: i64,
) -> Result<()> {
    let opened_at: Option<String> =
        sqlx::query_scalar("SELECT created_at FROM voice_stat_open WHERE channel_id = ?")
            .bind(channel_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("tempvoice-stat-close", e))?;

    let duration_s = opened_at
        .and_then(|ts| chrono::DateTime::parse_from_rfc3339(&ts).ok())
        .map(|dt| (chrono::Utc::now() - dt.with_timezone(&chrono::Utc)).num_seconds())
        .unwrap_or(0)
        .max(0);

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AppError::subsystem("tempvoice-stat-close", e))?;
    sqlx::query("DELETE FROM voice_stat_open WHERE channel_id = ?")
        .bind(channel_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::subsystem("tempvoice-stat-close", e))?;
    sqlx::query("INSERT INTO voice_stat_closed (guild_id, owner_id, duration_s) VALUES (?, ?, ?)")
        .bind(guild_id)
        .bind(owner_id)
        .bind(duration_s)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::subsystem("tempvoice-stat-close", e))?;
    tx.commit()
        .await
        .map_err(|e| AppError::subsystem("tempvoice-stat-close", e))?;
    Ok(())
}

/// Aggregated stats: (active_channels, open_total, closed_total,
/// avg_lifetime_s, distinct_active_owners).
pub async fn stats_summary(
    pool: &SqlitePool,
    guild_id: i64,
) -> Result<(i64, i64, i64, Option<f64>, i64)> {
    let row: (i64, i64, i64, Option<f64>, i64) = sqlx::query_as(
        r#"
        SELECT
          (SELECT COUNT(*) FROM voice_stat_open  WHERE guild_id = ?),
          (SELECT COUNT(*) FROM voice_stat_open  WHERE guild_id = ?),
          (SELECT COUNT(*) FROM voice_stat_closed WHERE guild_id = ?),
          (SELECT AVG(duration_s) FROM voice_stat_closed WHERE guild_id = ?),
          (SELECT COUNT(DISTINCT owner_id) FROM voice_stat_closed WHERE guild_id = ?)
        "#,
    )
    .bind(guild_id)
    .bind(guild_id)
    .bind(guild_id)
    .bind(guild_id)
    .bind(guild_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-stats", e))?;
    Ok(row)
}

/// Most active owners: (owner_id, total_channels).
pub async fn top_owners(pool: &SqlitePool, guild_id: i64, limit: i64) -> Result<Vec<(i64, i64)>> {
    sqlx::query_as(
        r#"
        SELECT owner_id, SUM(cnt) AS total FROM (
            SELECT owner_id, COUNT(*) AS cnt
            FROM voice_stat_open WHERE guild_id = ? GROUP BY owner_id
            UNION ALL
            SELECT owner_id, COUNT(*) AS cnt
            FROM voice_stat_closed WHERE guild_id = ? GROUP BY owner_id
        ) GROUP BY owner_id
        ORDER BY total DESC LIMIT ?
        "#,
    )
    .bind(guild_id)
    .bind(guild_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("tempvoice-top-owners", e))
}

/// Removes stat rows for channels the live cache no longer knows (used for
/// reconciliation after restarts, spec §5). Returns the number of removed
/// entries.
pub async fn reconcile_stats(
    pool: &SqlitePool,
    guild_id: i64,
    known_channel_ids: &[i64],
) -> Result<i64> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AppError::subsystem("tempvoice-reconcile", e))?;

    let mut removed = 0i64;
    for (table, key) in [
        ("voice_stat_open", "channel_id"),
        ("temp_voice_state", "channel_id"),
    ] {
        let known: Vec<(i64,)> = if known_channel_ids.is_empty() {
            Vec::new()
        } else {
            let placeholders = vec!["?"; known_channel_ids.len()].join(",");
            let sql = format!(
                "SELECT {key} FROM {table} WHERE guild_id = ? AND {key} NOT IN ({placeholders})"
            );
            let mut q = sqlx::query_as(&sql).bind(guild_id);
            for id in known_channel_ids {
                q = q.bind(id);
            }
            q.fetch_all(&mut *tx)
                .await
                .map_err(|e| AppError::subsystem("tempvoice-reconcile", e))?
        };
        removed += known.len() as i64;

        if known_channel_ids.is_empty() {
            let sql = format!("DELETE FROM {table} WHERE guild_id = ?");
            sqlx::query(&sql)
                .bind(guild_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::subsystem("tempvoice-reconcile", e))?;
        } else {
            let placeholders = vec!["?"; known_channel_ids.len()].join(",");
            let sql =
                format!("DELETE FROM {table} WHERE guild_id = ? AND {key} NOT IN ({placeholders})");
            let mut q = sqlx::query(&sql).bind(guild_id);
            for id in known_channel_ids {
                q = q.bind(id);
            }
            q.execute(&mut *tx)
                .await
                .map_err(|e| AppError::subsystem("tempvoice-reconcile", e))?;
        }
    }

    tx.commit()
        .await
        .map_err(|e| AppError::subsystem("tempvoice-reconcile", e))?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use db::{create_pool, run_migrations};

    async fn fresh_pool(tag: &str) -> SqlitePool {
        let pool = create_pool(&format!("sqlite:file:tv-{tag}?mode=memory&cache=shared"))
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
    async fn settings_default_and_roundtrip() {
        let pool = fresh_pool("settings").await;
        let s = load_settings(&pool, 100).await.unwrap();
        assert!(s.enabled);
        assert_eq!(s.template_name, "🔊 %user%");
        assert_eq!(s.delete_delay_s, 120);

        save_settings(
            &pool,
            100,
            false,
            "%user% Gaming",
            5,
            Some(9),
            60,
            120,
            15,
            false,
        )
        .await
        .unwrap();
        let s = load_settings(&pool, 100).await.unwrap();
        assert!(!s.enabled);
        assert_eq!(s.user_limit, 5);
        assert_eq!(s.category_id, Some(9));
        assert!(!s.auto_transfer);
    }

    #[tokio::test]
    async fn trigger_channels_are_guild_scoped() {
        let pool = fresh_pool("triggers").await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (200, 'X', 1)")
            .execute(&pool)
            .await
            .unwrap();
        add_trigger(&pool, 100, 11, None).await.unwrap();
        add_trigger(&pool, 100, 11, Some(1)).await.unwrap(); // idempotent
        add_trigger(&pool, 200, 22, None).await.unwrap();

        assert_eq!(list_triggers(&pool, 100).await.unwrap().len(), 1);
        assert_eq!(list_triggers(&pool, 200).await.unwrap().len(), 1);
        assert!(remove_trigger(&pool, 100, 11).await.unwrap());
        assert!(!remove_trigger(&pool, 100, 11).await.unwrap());
        assert!(list_triggers(&pool, 100).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn builtin_presets_exist_and_guild_presets_are_isolated() {
        let pool = fresh_pool("presets").await;
        let builtin = list_presets(&pool, 100).await.unwrap();
        assert!(builtin
            .iter()
            .any(|p| p.preset_key.as_deref() == Some("gaming")));
        assert!(builtin.iter().all(|p| p.guild_id.is_none()));

        let id = create_preset(&pool, 100, "Meins", "🎯 %user%", 3, None, true, None)
            .await
            .unwrap();
        let own = list_presets(&pool, 100).await.unwrap();
        assert!(own.iter().any(|p| p.id == id));
        // Other guild sees only built-ins.
        let other = list_presets(&pool, 200).await.unwrap();
        assert!(other.iter().all(|p| p.guild_id.is_none()));
        // Deleting built-ins is impossible (guild_id IS NULL).
        assert!(!delete_preset(&pool, 100, builtin[0].id).await.unwrap());
        assert!(delete_preset(&pool, 100, id).await.unwrap());
    }

    #[tokio::test]
    async fn blacklist_roundtrip() {
        let pool = fresh_pool("blacklist").await;
        assert!(!blacklist_contains(&pool, 555, 42).await.unwrap());
        blacklist_add(&pool, 100, 555, 42).await.unwrap();
        blacklist_add(&pool, 100, 555, 42).await.unwrap(); // idempotent
        assert!(blacklist_contains(&pool, 555, 42).await.unwrap());
        assert_eq!(blacklist_list(&pool, 555).await.unwrap(), vec![42]);
        assert!(blacklist_remove(&pool, 555, 42).await.unwrap());
        assert!(!blacklist_contains(&pool, 555, 42).await.unwrap());
    }

    #[tokio::test]
    async fn log_and_stats_roundtrip() {
        let pool = fresh_pool("stats").await;
        log_event(&pool, 100, 555, "created", 42, Some("test"))
            .await
            .unwrap();
        let log = list_log(&pool, 100, 10).await.unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].2, "created");

        stat_open(&pool, 100, 555, 42).await.unwrap();
        let (active, _, closed, _, _) = stats_summary(&pool, 100).await.unwrap();
        assert_eq!(active, 1);
        assert_eq!(closed, 0);

        stat_close(&pool, 100, 555, 42).await.unwrap();
        let (active, _, closed, _, _) = stats_summary(&pool, 100).await.unwrap();
        assert_eq!(active, 0);
        assert_eq!(closed, 1);
        assert_eq!(top_owners(&pool, 100, 5).await.unwrap(), vec![(42, 1)]);
    }

    #[tokio::test]
    async fn reconcile_removes_stale_entries() {
        let pool = fresh_pool("reconcile").await;
        stat_open(&pool, 100, 555, 42).await.unwrap();
        stat_open(&pool, 100, 666, 42).await.unwrap();
        sqlx::query(
            "INSERT INTO temp_voice_state (channel_id, guild_id, owner_id) VALUES (555, 100, 42)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let removed = reconcile_stats(&pool, 100, &[666]).await.unwrap();
        // Reconciliation prüft voice_stat_open UND temp_voice_state: je 1 alter Eintrag.
        assert_eq!(removed, 2);
        let open: Vec<(i64,)> =
            sqlx::query_as("SELECT channel_id FROM voice_stat_open WHERE guild_id = 100")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(open, vec![(666,)]);
    }
}
