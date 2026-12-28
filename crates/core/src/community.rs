//! Community domain logic (Phase 6).
//!
//! XP/levels, giveaways, polls, reaction roles, autoroles and temporary
//! voice channels. All functions are guild-scoped (spec §3) and operate on
//! the tables defined in `migrations/0001_init.sql`.

use shared::error::{AppError, Result};
use sqlx::SqlitePool;

use crate::moderation::now_rfc3339;

// ---------------------------------------------------------------------------
// XP / Level system
// ---------------------------------------------------------------------------

/// XP config for one guild (row of `xp_config`).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct XpConfig {
    pub enabled: bool,
    pub xp_min: i64,
    pub xp_max: i64,
    pub cooldown_s: i64,
    pub voice_xp_enabled: bool,
}

/// XP profile for one (guild, user) pair.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct XpProfile {
    pub guild_id: i64,
    pub user_id: i64,
    pub xp: i64,
    pub level: i64,
    pub last_gain_at: Option<String>,
}

/// Leaderboard entry: (user_id, xp, level).
pub type LeaderboardEntry = (i64, i64, i64);

/// Ensures a guild has an `xp_config` row (default values on first call).
pub async fn ensure_xp_config(pool: &SqlitePool, guild_id: i64) -> Result<XpConfig> {
    sqlx::query("INSERT OR IGNORE INTO xp_config (guild_id) VALUES (?)")
        .bind(guild_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("xp-config", e))?;

    let cfg: XpConfig = sqlx::query_as(
        r#"
        SELECT enabled != 0 AS enabled, xp_min, xp_max, cooldown_s, voice_xp_enabled != 0 AS voice_xp_enabled
        FROM xp_config WHERE guild_id = ?
        "#,
    )
    .bind(guild_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("xp-config-get", e))?;
    Ok(cfg)
}

/// Grants XP to a user (respecting cooldown). Returns (new_xp, new_level,
/// levels_gained) or None when the cooldown is still active / disabled.
pub async fn grant_xp(
    pool: &SqlitePool,
    guild_id: i64,
    user_id: i64,
) -> Result<Option<(i64, i64, i64)>> {
    let cfg = ensure_xp_config(pool, guild_id).await?;
    if !cfg.enabled {
        return Ok(None);
    }

    // Enforce per-user cooldown.
    let profile: Option<XpProfile> = sqlx::query_as!(
        XpProfile,
        "SELECT guild_id, user_id, xp, level, last_gain_at FROM xp_profile
         WHERE guild_id = ? AND user_id = ?",
        guild_id,
        user_id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("xp-get", e))?;

    if let Some(p) = &profile {
        if let Some(last) = &p.last_gain_at {
            if let Ok(last_time) = chrono::DateTime::parse_from_rfc3339(last) {
                let elapsed =
                    (chrono::Utc::now() - last_time.with_timezone(&chrono::Utc)).num_seconds();
                if elapsed < cfg.cooldown_s {
                    return Ok(None);
                }
            }
        }
    }

    // Random XP amount within [xp_min, xp_max].
    use rand::Rng;
    let gain = rand::rng().random_range(cfg.xp_min..=cfg.xp_max);

    let now = now_rfc3339();
    let (new_xp, new_level): (i64, i64) = if let Some(p) = &profile {
        let total = p.xp + gain;
        let level = level_for_xp(total);
        sqlx::query_as(
            r#"
            INSERT INTO xp_profile (guild_id, user_id, xp, level, last_gain_at)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT (guild_id, user_id) DO UPDATE SET
              xp = excluded.xp, level = excluded.level, last_gain_at = excluded.last_gain_at
            RETURNING xp, level
            "#,
        )
        .bind(guild_id)
        .bind(user_id)
        .bind(total)
        .bind(level)
        .bind(&now)
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::subsystem("xp-upsert", e))?
    } else {
        let level = level_for_xp(gain);
        sqlx::query_as(
            r#"
            INSERT INTO xp_profile (guild_id, user_id, xp, level, last_gain_at)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT (guild_id, user_id) DO UPDATE SET
              xp = excluded.xp, level = excluded.level, last_gain_at = excluded.last_gain_at
            RETURNING xp, level
            "#,
        )
        .bind(guild_id)
        .bind(user_id)
        .bind(gain)
        .bind(level)
        .bind(&now)
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::subsystem("xp-upsert", e))?
    };

    let old_level = profile.as_ref().map(|p| p.level).unwrap_or(0);
    let gained = (new_level - old_level).max(0);
    Ok(Some((new_xp, new_level, gained)))
}

/// XP needed to reach a level (quadratic growth, level 1 = 100 XP).
#[must_use]
pub fn level_for_xp(xp: i64) -> i64 {
    // Inverse of sum(1..=n) * 100 → n = floor((-1 + sqrt(1 + 8*xp/100)) / 2)
    if xp <= 0 {
        return 0;
    }
    let discriminant = 1.0 + 8.0 * xp as f64 / 100.0;
    let n = ((-1.0 + discriminant.sqrt()) / 2.0).floor() as i64;
    n.max(0)
}

/// XP required to reach the given level (n-th triangular number × 100).
#[must_use]
pub fn xp_for_level(level: i64) -> i64 {
    if level <= 0 {
        return 0;
    }
    (level * (level + 1) / 2) * 100
}

/// Top users of a guild by XP (for the leaderboard).
pub async fn leaderboard(
    pool: &SqlitePool,
    guild_id: i64,
    limit: i64,
) -> Result<Vec<LeaderboardEntry>> {
    sqlx::query_as(
        "SELECT user_id, xp, level FROM xp_profile WHERE guild_id = ?
         ORDER BY xp DESC LIMIT ?",
    )
    .bind(guild_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("xp-leaderboard", e))
}

// ---------------------------------------------------------------------------
// Giveaways
// ---------------------------------------------------------------------------

/// A giveaway row (`giveaway` table).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Giveaway {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub prize: String,
    pub winners_count: i64,
    pub ends_at: String,
    pub status: String,
    pub creator_id: i64,
    pub winner_ids: Option<String>,
}

/// Creates a giveaway. Returns its id.
pub async fn create_giveaway(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    prize: &str,
    winners_count: i64,
    ends_at: &str,
    creator_id: i64,
) -> Result<i64> {
    let row: (i64,) = sqlx::query_as(
        r#"
        INSERT INTO giveaway (guild_id, channel_id, prize, winners_count, ends_at, creator_id)
        VALUES (?, ?, ?, ?, ?, ?)
        RETURNING id
        "#,
    )
    .bind(guild_id)
    .bind(channel_id)
    .bind(prize)
    .bind(winners_count)
    .bind(ends_at)
    .bind(creator_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("giveaway-create", e))?;
    Ok(row.0)
}

/// Stores the Discord message id of a giveaway announcement.
pub async fn set_giveaway_message(
    pool: &SqlitePool,
    giveaway_id: i64,
    message_id: i64,
) -> Result<()> {
    sqlx::query("UPDATE giveaway SET message_id = ? WHERE id = ?")
        .bind(message_id)
        .bind(giveaway_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("giveaway-message", e))?;
    Ok(())
}

/// Enters a user into a giveaway (idempotent).
pub async fn enter_giveaway(pool: &SqlitePool, giveaway_id: i64, user_id: i64) -> Result<()> {
    sqlx::query("INSERT OR IGNORE INTO giveaway_entry (giveaway_id, user_id) VALUES (?, ?)")
        .bind(giveaway_id)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("giveaway-enter", e))?;
    Ok(())
}

/// Picks `winners_count` random distinct winners among entrants and marks
/// the giveaway ended. Returns the winner user ids.
pub async fn draw_giveaway(pool: &SqlitePool, guild_id: i64, giveaway_id: i64) -> Result<Vec<i64>> {
    let entries: Vec<(i64,)> =
        sqlx::query_as("SELECT user_id FROM giveaway_entry WHERE giveaway_id = ?")
            .bind(giveaway_id)
            .fetch_all(pool)
            .await
            .map_err(|e| AppError::subsystem("giveaway-entries", e))?;

    let mut ids: Vec<i64> = entries.into_iter().map(|(id,)| id).collect();
    use rand::seq::SliceRandom;
    ids.shuffle(&mut rand::rng());

    let (count,): (i64,) = sqlx::query_as("SELECT winners_count FROM giveaway WHERE id = ?")
        .bind(giveaway_id)
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::subsystem("giveaway-count", e))?;
    let winners: Vec<i64> = ids.into_iter().take(count as usize).collect();

    let winner_json =
        serde_json::to_string(&winners).map_err(|e| AppError::subsystem("giveaway-draw", e))?;
    sqlx::query(
        "UPDATE giveaway SET status = 'ended', winner_ids = ? WHERE id = ? AND guild_id = ?",
    )
    .bind(winner_json)
    .bind(giveaway_id)
    .bind(guild_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("giveaway-end", e))?;
    Ok(winners)
}

// ---------------------------------------------------------------------------
// Polls
// ---------------------------------------------------------------------------

/// A poll row (`poll` table).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Poll {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub question: String,
    pub options: String,
    pub ends_at: Option<String>,
    pub status: String,
    pub creator_id: i64,
    pub anonymous: bool,
}

/// Creates a poll (options as JSON array). Returns its id.
#[allow(clippy::too_many_arguments)]
pub async fn create_poll(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    question: &str,
    options_json: &str,
    ends_at: Option<&str>,
    creator_id: i64,
    anonymous: bool,
) -> Result<i64> {
    let row: (i64,) = sqlx::query_as(
        r#"
        INSERT INTO poll (guild_id, channel_id, question, options, ends_at, creator_id, anonymous)
        VALUES (?, ?, ?, ?, ?, ?, ?)
        RETURNING id
        "#,
    )
    .bind(guild_id)
    .bind(channel_id)
    .bind(question)
    .bind(options_json)
    .bind(ends_at)
    .bind(creator_id)
    .bind(anonymous)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("poll-create", e))?;
    Ok(row.0)
}

/// Votes in a poll (replaces a previous vote). Returns the vote tally.
pub async fn vote_poll(
    pool: &SqlitePool,
    poll_id: i64,
    user_id: i64,
    option_index: i64,
) -> Result<Vec<i64>> {
    sqlx::query(
        r#"
        INSERT INTO poll_vote (poll_id, user_id, option_index) VALUES (?, ?, ?)
        ON CONFLICT (poll_id, user_id) DO UPDATE SET option_index = excluded.option_index
        "#,
    )
    .bind(poll_id)
    .bind(user_id)
    .bind(option_index)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("poll-vote", e))?;

    let tally: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT option_index, COUNT(*) AS c FROM poll_vote WHERE poll_id = ?
         GROUP BY option_index ORDER BY option_index",
    )
    .bind(poll_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("poll-tally", e))?;
    Ok(tally.into_iter().map(|(_, c)| c).collect())
}

/// Ends a poll.
pub async fn end_poll(pool: &SqlitePool, guild_id: i64, poll_id: i64) -> Result<bool> {
    let result = sqlx::query(
        "UPDATE poll SET status = 'ended' WHERE id = ? AND guild_id = ? AND status = 'active'",
    )
    .bind(poll_id)
    .bind(guild_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("poll-end", e))?;
    Ok(result.rows_affected() > 0)
}

// ---------------------------------------------------------------------------
// Reaction roles / autoroles
// ---------------------------------------------------------------------------

/// Adds a reaction-role mapping.
pub async fn add_reaction_role(
    pool: &SqlitePool,
    guild_id: i64,
    message_id: i64,
    emoji: &str,
    role_id: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO reaction_role (guild_id, message_id, emoji, role_id)
         VALUES (?, ?, ?, ?)",
    )
    .bind(guild_id)
    .bind(message_id)
    .bind(emoji)
    .bind(role_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("reaction-role-add", e))?;
    Ok(())
}

/// Looks up the role for an emoji reaction on a message.
pub async fn reaction_role_for(
    pool: &SqlitePool,
    guild_id: i64,
    message_id: i64,
    emoji: &str,
) -> Result<Option<i64>> {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT role_id FROM reaction_role
         WHERE guild_id = ? AND message_id = ? AND emoji = ?",
    )
    .bind(guild_id)
    .bind(message_id)
    .bind(emoji)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("reaction-role-get", e))?;
    Ok(row.map(|(id,)| id))
}

/// Sets the autorole of a guild.
pub async fn set_autorole(
    pool: &SqlitePool,
    guild_id: i64,
    role_id: i64,
    min_account_age_days: i64,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO autorole (guild_id, role_id, min_account_age_days)
        VALUES (?, ?, ?)
        ON CONFLICT (guild_id) DO UPDATE SET
          role_id = excluded.role_id,
          min_account_age_days = excluded.min_account_age_days
        "#,
    )
    .bind(guild_id)
    .bind(role_id)
    .bind(min_account_age_days)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("autorole-set", e))?;
    Ok(())
}

/// Loads the autorole of a guild: (role_id, min_account_age_days, enabled).
pub async fn get_autorole(pool: &SqlitePool, guild_id: i64) -> Result<Option<(i64, i64, bool)>> {
    sqlx::query_as(
        r#"
        SELECT role_id, min_account_age_days, enabled != 0 AS enabled
        FROM autorole WHERE guild_id = ?
        "#,
    )
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("autorole-get", e))
}

/// Lists active giveaways of a guild.
pub async fn list_active_giveaways(pool: &SqlitePool, guild_id: i64) -> Result<Vec<Giveaway>> {
    sqlx::query_as::<_, Giveaway>(
        "SELECT id, guild_id, channel_id, message_id, prize, winners_count, ends_at,
                status, creator_id, winner_ids
         FROM giveaway WHERE guild_id = ? AND status = 'active'",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("giveaway-list", e))
}
