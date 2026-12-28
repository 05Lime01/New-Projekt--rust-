//! Temporary voice channel domain logic (Phase 6, part 2).
//!
//! Guild-scoped persistence for temp voice channel configs and the state of
//! currently active temporary channels. All functions take `guild_id` and
//! never touch rows of other guilds (spec §3).

use shared::error::{AppError, Result};
use sqlx::SqlitePool;

/// Voice channel configuration of a guild.
#[derive(Debug, Clone)]
pub struct VoiceConfig {
    /// Channel name template; `%user%` is replaced by the creator's name.
    pub template_name: String,
    /// User limit (0 = unlimited).
    pub user_limit: i64,
    /// Bitrate in bits per second.
    pub bitrate: i64,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            template_name: "🔊 %user%".to_string(),
            user_limit: 0,
            bitrate: 64_000,
        }
    }
}

/// Renders a channel name from the template, stripping characters Discord
/// disallows in channel names.
#[must_use]
pub fn render_channel_name(template: &str, username: &str) -> String {
    let name = template.replace("%user%", username);
    name.chars()
        .filter(|c| {
            !matches!(
                c,
                '@' | '#' | ':' | '"' | '\\' | '`' | '*' | '|' | '~' | '>'
            )
        })
        .collect()
}

/// Loads the voice configuration; defaults when none was saved.
pub async fn load_voice_config(pool: &SqlitePool, guild_id: i64) -> Result<VoiceConfig> {
    let row: Option<(String, i64, i64)> = sqlx::query_as(
        "SELECT template_name, user_limit, bitrate FROM voice_channel_config WHERE guild_id = ?",
    )
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("voice-config-load", e))?;
    Ok(row
        .map(|(template_name, user_limit, bitrate)| VoiceConfig {
            template_name,
            user_limit,
            bitrate,
        })
        .unwrap_or_default())
}

/// Saves (upserts) the voice configuration of a guild.
pub async fn save_voice_config(
    pool: &SqlitePool,
    guild_id: i64,
    template_name: &str,
    user_limit: i64,
    bitrate: i64,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO voice_channel_config (guild_id, template_name, user_limit, bitrate)
        VALUES (?, ?, ?, ?)
        ON CONFLICT (guild_id) DO UPDATE SET
            template_name = excluded.template_name,
            user_limit    = excluded.user_limit,
            bitrate       = excluded.bitrate
        "#,
    )
    .bind(guild_id)
    .bind(template_name)
    .bind(user_limit)
    .bind(bitrate)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("voice-config-save", e))?;
    Ok(())
}

/// Registers a created temporary channel.
pub async fn register_temp_channel(
    pool: &SqlitePool,
    channel_id: i64,
    guild_id: i64,
    owner_id: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO temp_voice_state (channel_id, guild_id, owner_id)
         VALUES (?, ?, ?)",
    )
    .bind(channel_id)
    .bind(guild_id)
    .bind(owner_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("voice-register", e))?;
    Ok(())
}

/// Returns the owner of a temporary channel, if it is one.
pub async fn get_temp_owner(pool: &SqlitePool, channel_id: i64) -> Result<Option<i64>> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT owner_id FROM temp_voice_state WHERE channel_id = ?")
            .bind(channel_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("voice-owner", e))?;
    Ok(row.map(|(owner_id,)| owner_id))
}

/// Removes the temp-channel state (channel deleted).
pub async fn remove_temp_channel(pool: &SqlitePool, channel_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM temp_voice_state WHERE channel_id = ?")
        .bind(channel_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("voice-remove", e))?;
    Ok(())
}

/// Lists every tracked temp channel across all guilds as
/// `(channel_id, guild_id, owner_id)`. Used by the startup reconciliation
/// that removes orphaned rows (spec §5: cleanup after restarts).
pub async fn list_all_temp_channels(pool: &SqlitePool) -> Result<Vec<(i64, i64, i64)>> {
    sqlx::query_as("SELECT channel_id, guild_id, owner_id FROM temp_voice_state")
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::subsystem("voice-list-all", e))
}

/// Sets (or clears with `None`) the guild's trigger voice channel.
pub async fn set_trigger_channel(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: Option<i64>,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO voice_channel_config (guild_id, trigger_channel_id)
        VALUES (?, ?)
        ON CONFLICT (guild_id) DO UPDATE SET trigger_channel_id = excluded.trigger_channel_id
        "#,
    )
    .bind(guild_id)
    .bind(channel_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("voice-trigger-save", e))?;
    Ok(())
}

/// Returns the guild's trigger voice channel, if configured.
pub async fn get_trigger_channel(pool: &SqlitePool, guild_id: i64) -> Result<Option<i64>> {
    let row: Option<(Option<i64>,)> =
        sqlx::query_as("SELECT trigger_channel_id FROM voice_channel_config WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("voice-trigger-load", e))?;
    Ok(row.and_then(|(id,)| id))
}

/// Lists the temporary channels of a guild as (channel_id, owner_id).
pub async fn list_temp_channels(pool: &SqlitePool, guild_id: i64) -> Result<Vec<(i64, i64)>> {
    sqlx::query_as("SELECT channel_id, owner_id FROM temp_voice_state WHERE guild_id = ?")
        .bind(guild_id)
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::subsystem("voice-list", e))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use db::{create_pool, run_migrations};

    async fn fresh_pool(tag: &str) -> SqlitePool {
        let pool = create_pool(&format!("sqlite:file:voice-{tag}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        // voice_channel_config references server(guild_id).
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (100, 'T', 1)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    #[test]
    fn template_renders_username_and_strips_bad_chars() {
        let name = render_channel_name("🔊 %user%'s room", "lime#7");
        assert!(name.contains("lime7"));
        assert!(!name.contains('@'));
        assert!(!name.contains('#'));
    }

    #[tokio::test]
    async fn config_defaults_when_unset() {
        let pool = fresh_pool("defaults").await;
        let cfg = load_voice_config(&pool, 100).await.unwrap();
        assert_eq!(cfg.template_name, "🔊 %user%");
        assert_eq!(cfg.user_limit, 0);
        assert_eq!(cfg.bitrate, 64_000);
    }

    #[tokio::test]
    async fn config_save_and_load_roundtrip() {
        let pool = fresh_pool("roundtrip").await;
        save_voice_config(&pool, 100, "Lobby %user%", 5, 48_000)
            .await
            .unwrap();
        let cfg = load_voice_config(&pool, 100).await.unwrap();
        assert_eq!(cfg.template_name, "Lobby %user%");
        assert_eq!(cfg.user_limit, 5);
        assert_eq!(cfg.bitrate, 48_000);
        // Upsert overwrites, never duplicates.
        save_voice_config(&pool, 100, "X %user%", 1, 32_000)
            .await
            .unwrap();
        assert_eq!(load_voice_config(&pool, 100).await.unwrap().user_limit, 1);
    }

    #[tokio::test]
    async fn temp_channel_state_lifecycle() {
        let pool = fresh_pool("state").await;
        register_temp_channel(&pool, 555, 100, 42).await.unwrap();
        assert_eq!(get_temp_owner(&pool, 555).await.unwrap(), Some(42));
        assert_eq!(
            list_temp_channels(&pool, 100).await.unwrap(),
            vec![(555, 42)]
        );
        remove_temp_channel(&pool, 555).await.unwrap();
        assert_eq!(get_temp_owner(&pool, 555).await.unwrap(), None);
    }

    #[tokio::test]
    async fn temp_state_is_guild_scoped() {
        let pool = fresh_pool("scope").await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (200, 'U', 1)")
            .execute(&pool)
            .await
            .unwrap();
        register_temp_channel(&pool, 777, 200, 42).await.unwrap();
        // Guild 100 must not see guild 200's channels.
        assert!(list_temp_channels(&pool, 100).await.unwrap().is_empty());
        assert_eq!(list_temp_channels(&pool, 200).await.unwrap().len(), 1);
    }
}
