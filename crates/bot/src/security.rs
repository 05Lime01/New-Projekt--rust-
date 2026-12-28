//! Security event handlers (Phase 4, part 2).
//!
//! Detects spam, suspicious links, raids, young accounts and bot joins.
//! Detection state lives in memory ([`SecurityState`]); every finding is
//! persisted via `domain::security` and triggers the configured auto action.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use poise::serenity_prelude as serenity;
use sqlx::SqlitePool;
use tracing::info;

use domain::security;
use shared::error::{AppError, Result};

/// Discord epoch (2015-01-01) used by snowflake timestamps.
const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;

/// In-memory sliding-window counter shared by all event handlers.
#[derive(Default)]
pub struct SecurityState {
    /// key -> event timestamps (auto-pruned on access).
    windows: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl SecurityState {
    /// Creates an empty state.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Registers a hit for `key` and returns the count inside `window`.
    pub fn hit(&self, key: &str, window: Duration) -> usize {
        let now = Instant::now();
        self.hit_at(key, window, now)
    }

    /// Testable core of [`hit`](Self::hit) with injectable clock.
    pub fn hit_at(&self, key: &str, window: Duration, now: Instant) -> usize {
        let mut windows = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        let events = windows.entry(key.to_string()).or_default();
        let cutoff = now.checked_sub(window).unwrap_or_else(Instant::now);
        events.retain(|t| *t > cutoff);
        events.push_back(now);
        events.len()
    }
}

/// Age of a Discord account in days, derived from its snowflake.
#[must_use]
pub fn account_age_days(user_id: u64) -> i64 {
    let epoch_ms = i64::try_from(user_id >> 22).unwrap_or_default() + DISCORD_EPOCH_MS;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or_default())
        .unwrap_or_default();
    (now_ms - epoch_ms) / 86_400_000
}

/// Extracts the lowercase host of the first `http(s)://` URL, if any.
#[must_use]
pub fn first_url_host(content: &str) -> Option<String> {
    // Match the longer scheme first so `https://` is not hit by `http://`.
    let rest = content
        .find("https://")
        .map(|i| &content[i + "https://".len()..])
        .or_else(|| {
            content
                .find("http://")
                .map(|i| &content[i + "http://".len()..])
        })?;
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '>' | '<'))
        .unwrap_or(rest.len());
    let host = &rest[..end];
    let host = host.rsplit('@').next().unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

/// Whether a URL host is allowed (exact match or subdomain of whitelist).
#[must_use]
pub fn host_allowed(host: &str, whitelist: &[String]) -> bool {
    whitelist.iter().any(|allowed| {
        let allowed = allowed.to_ascii_lowercase();
        host == allowed || host.ends_with(&format!(".{allowed}"))
    })
}

/// Known phishing/scam patterns in message content.
const PHISHING_PATTERNS: &[&str] = &[
    "discord-gift",
    "discrod",
    "discorcl",
    "free-nitro",
    "nitro-free",
    "discordapp.co",
    "discordapp.io",
    "discord-gl",
];

/// Detects suspicious content: phishing patterns or non-whitelisted links.
///
/// Returns a short reason string when suspicious.
#[must_use]
pub fn suspicious_link(content: &str, whitelist: &[String]) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    for pattern in PHISHING_PATTERNS {
        if lower.contains(pattern) {
            return Some(format!("pattern:{pattern}"));
        }
    }
    if let Some(host) = first_url_host(content) {
        if !host_allowed(&host, whitelist) {
            return Some(format!("host:{host}"));
        }
    }
    None
}
/// Applies the configured auto action for a violation.
///
/// `warn` records a moderation case; `timeout` mutes for 10 minutes;
/// `kick`/`ban` act immediately; anything else only logs. Every path
/// persists a `security_event` and never fails silently.
#[allow(clippy::too_many_arguments)]
pub async fn apply_auto_action(
    http: &serenity::Http,
    pool: &SqlitePool,
    guild_id: i64,
    target_user: u64,
    action: &str,
    event_type: &str,
    reason: &str,
    details: serde_json::Value,
) -> Result<()> {
    let taken = match action {
        "warn" => {
            domain::moderation::record_case(
                pool,
                guild_id,
                "warn",
                i64::try_from(target_user).unwrap_or_default(),
                0,
                Some(reason),
                None,
            )
            .await?;
            "warn"
        }
        "timeout" => {
            // 10-minute mute via Discord's communication_disabled_until.
            let until = chrono::Utc::now() + chrono::Duration::minutes(10);
            http.edit_member(
                serenity::GuildId::new(u64::try_from(guild_id).unwrap_or_default()),
                serenity::UserId::new(target_user),
                &serde_json::json!({ "communication_disabled_until": until.to_rfc3339() }),
                Some(reason),
            )
            .await
            .map_err(|e| AppError::subsystem("bot-security-http", e))?;
            "timeout"
        }
        "kick" => {
            http.kick_member(
                serenity::GuildId::new(u64::try_from(guild_id).unwrap_or_default()),
                serenity::UserId::new(target_user),
                Some(reason),
            )
            .await
            .map_err(|e| AppError::subsystem("bot-security-http", e))?;
            "kick"
        }
        "ban" => {
            http.ban_user(
                serenity::GuildId::new(u64::try_from(guild_id).unwrap_or_default()),
                serenity::UserId::new(target_user),
                0,
                Some(reason),
            )
            .await
            .map_err(|e| AppError::subsystem("bot-security-http", e))?;
            "ban"
        }
        _ => "none",
    };

    security::record_event(
        pool,
        guild_id,
        event_type,
        Some(i64::try_from(target_user).unwrap_or_default()),
        Some(taken),
        details,
    )
    .await?;
    info!(guild_id, event_type, taken, "security action applied");
    Ok(())
}

/// Anti-spam + suspicious-link detection for one guild message.
///
/// Called from the framework event handler; errors are logged by the caller
/// and never stop the gateway.
pub async fn on_message(
    state: &SecurityState,
    pool: &SqlitePool,
    http: &serenity::Http,
    msg: &serenity::Message,
) -> Result<()> {
    let Some(guild_id) = msg.guild_id else {
        return Ok(()); // DMs are out of scope
    };
    if msg.author.bot || msg.author.system {
        return Ok(());
    }
    let guild_id = i64::try_from(guild_id.get()).unwrap_or_default();
    if !domain::moderation::is_guild_enabled(pool, guild_id).await? {
        return Ok(());
    }
    let user_id = msg.author.id.get();
    if security::is_whitelisted(pool, guild_id, i64::try_from(user_id).unwrap_or_default()).await? {
        return Ok(());
    }

    let cfg = security::load_config(pool, guild_id).await?;

    // --- Anti-spam: sliding window per (guild, user) -------------------
    if cfg.antispam_enabled && cfg.antispam_interval_s > 0 {
        let window = Duration::from_secs(cfg.antispam_interval_s.unsigned_abs());
        let key = format!("spam:{guild_id}:{user_id}");
        let count = state.hit(&key, window);
        if cfg.antispam_max_msgs > 0 && count as i64 > cfg.antispam_max_msgs {
            let reason = format!(
                "Anti-Spam: {count} Nachrichten in {}s",
                cfg.antispam_interval_s
            );
            apply_auto_action(
                http,
                pool,
                guild_id,
                user_id,
                &cfg.autoaction,
                "antispam",
                &reason,
                serde_json::json!({ "count": count, "window_s": cfg.antispam_interval_s }),
            )
            .await?;
        }
    }

    // --- Suspicious links / phishing -----------------------------------
    if !msg.content.is_empty() {
        if let Some(found) = suspicious_link(&msg.content, &cfg.link_whitelist) {
            apply_auto_action(
                http,
                pool,
                guild_id,
                user_id,
                &cfg.autoaction,
                "phishing",
                &format!("Verdächtiger Link ({found})"),
                serde_json::json!({ "found": found }),
            )
            .await?;
        }
    }

    Ok(())
}

/// Anti-raid detection for one guild member join.
///
/// Checks join rate, account age and bot accounts; triggers the configured
/// auto action (and lockdown on heavy raids) when thresholds are exceeded.
pub async fn on_member_add(
    state: &SecurityState,
    pool: &SqlitePool,
    http: &serenity::Http,
    guild_id_raw: u64,
    member: &serenity::Member,
) -> Result<()> {
    let guild_id = i64::try_from(guild_id_raw).unwrap_or_default();
    if !domain::moderation::is_guild_enabled(pool, guild_id).await? {
        return Ok(());
    }
    let user_id = member.user.id.get();
    let uid = i64::try_from(user_id).unwrap_or_default();
    if security::is_whitelisted(pool, guild_id, uid).await? {
        return Ok(());
    }

    let cfg = security::load_config(pool, guild_id).await?;
    if !cfg.antiraid_enabled {
        return Ok(());
    }

    // --- Bot account detection ----------------------------------------
    if member.user.bot {
        return security::record_event(
            pool,
            guild_id,
            "bot_join",
            Some(uid),
            None,
            serde_json::json!({ "username": member.user.name }),
        )
        .await;
    }

    // --- Suspiciously young accounts -----------------------------------
    if cfg.min_account_age_days > 0 {
        let age = account_age_days(user_id);
        if age < cfg.min_account_age_days {
            apply_auto_action(
                http,
                pool,
                guild_id,
                user_id,
                &cfg.autoaction,
                "young_account",
                &format!(
                    "Accountalter {age} Tage < {min} Tage",
                    min = cfg.min_account_age_days
                ),
                serde_json::json!({ "age_days": age, "min_days": cfg.min_account_age_days }),
            )
            .await?;
            return Ok(());
        }
    }

    // --- Join-rate (raid) detection ------------------------------------
    if cfg.max_joins_per_hour > 0 {
        let window = Duration::from_secs(3600);
        let key = format!("joins:{guild_id}");
        let count = state.hit(&key, window);
        if count as i64 > cfg.max_joins_per_hour {
            // Heavy raid: lock the guild down and act on the joiner.
            security::set_lockdown(pool, guild_id, true, None, Some("raid join rate exceeded"))
                .await?;
            apply_auto_action(
                http,
                pool,
                guild_id,
                user_id,
                &cfg.autoaction,
                "raid_join",
                "Anti-Raid: zu viele Beitritte pro Stunde",
                serde_json::json!({ "joins_per_hour": count }),
            )
            .await?;
        }
    }

    Ok(())
}

use crate::{Context, Error};

/// `/whitelist add` – protects a user from security auto actions.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Nutzer von Sicherheitsaktionen ausnehmen"),
    description_localized("en-US", "Exempt a user from security auto actions")
)]
pub async fn whitelist_add(
    ctx: Context<'_>,
    #[description = "Auszunehmender Nutzer"] member: serenity::Member,
) -> std::result::Result<(), Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| Error::Config("guild only".into()))?
        .get();
    domain::security::add_to_whitelist(
        ctx.data().pool.as_ref(),
        i64::try_from(guild_id).unwrap_or_default(),
        i64::try_from(member.user.id.get()).unwrap_or_default(),
        Some(i64::try_from(ctx.author().id.get()).unwrap_or_default()),
    )
    .await?;
    ctx.say(format!(
        "✅ **{}** ist jetzt auf der Whitelist.",
        member.user.name
    ))
    .await
    .map_err(|e| Error::subsystem("bot-security", e))?;
    Ok(())
}

/// `/whitelist remove` – removes a user from the whitelist.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Nutzer von der Whitelist entfernen"),
    description_localized("en-US", "Remove a user from the whitelist")
)]
pub async fn whitelist_remove(
    ctx: Context<'_>,
    #[description = "Nutzer"] member: serenity::Member,
) -> std::result::Result<(), Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| Error::Config("guild only".into()))?
        .get();
    sqlx::query("DELETE FROM whitelist WHERE guild_id = ? AND user_id = ?")
        .bind(i64::try_from(guild_id).unwrap_or_default())
        .bind(i64::try_from(member.user.id.get()).unwrap_or_default())
        .execute(ctx.data().pool.as_ref())
        .await
        .map_err(|e| Error::subsystem("bot-security", e))?;
    ctx.say(format!(
        "🗑️ **{}** von der Whitelist entfernt.",
        member.user.name
    ))
    .await
    .map_err(|e| Error::subsystem("bot-security", e))?;
    Ok(())
}

/// `/whitelist list` – shows the whitelist of this guild.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Whitelist des Servers anzeigen"),
    description_localized("en-US", "Show the guild whitelist")
)]
pub async fn whitelist_list(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| Error::Config("guild only".into()))?
        .get();
    let rows: Vec<(i64,)> =
        sqlx::query_as("SELECT user_id FROM whitelist WHERE guild_id = ? ORDER BY user_id")
            .bind(i64::try_from(guild_id).unwrap_or_default())
            .fetch_all(ctx.data().pool.as_ref())
            .await
            .map_err(|e| Error::subsystem("bot-security", e))?;

    let text = if rows.is_empty() {
        "Whitelist ist leer.".into()
    } else {
        let mut t = "**Whitelist:**\n".to_string();
        for (uid,) in rows {
            t.push_str(&format!("- <@{uid}>\n"));
        }
        t
    };
    ctx.say(text)
        .await
        .map_err(|e| Error::subsystem("bot-security", e))?;
    Ok(())
}

/// `/lockdown` – toggles the guild lockdown (manual raid response).
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Server-Lockdown aktivieren/deaktivieren"),
    description_localized("en-US", "Toggle guild lockdown")
)]
pub async fn lockdown(
    ctx: Context<'_>,
    #[description = "Lockdown aktivieren"] activate: bool,
    #[description = "Begründung (optional)"] reason: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| Error::Config("guild only".into()))?
        .get();
    let guild_id = i64::try_from(guild_id).unwrap_or_default();
    domain::security::set_lockdown(
        ctx.data().pool.as_ref(),
        guild_id,
        activate,
        Some(i64::try_from(ctx.author().id.get()).unwrap_or_default()),
        reason.as_deref(),
    )
    .await?;
    domain::security::record_event(
        ctx.data().pool.as_ref(),
        guild_id,
        if activate {
            "lockdown_on"
        } else {
            "lockdown_off"
        },
        None,
        None,
        serde_json::json!({}),
    )
    .await?;
    let msg = if activate {
        "🔒 Lockdown **aktiviert**.".to_string()
    } else {
        "🔓 Lockdown **deaktiviert**.".to_string()
    };
    ctx.say(msg)
        .await
        .map_err(|e| Error::subsystem("bot-security", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn sliding_window_counts_and_prunes() {
        let state = SecurityState::new();
        let now = Instant::now();
        let window = Duration::from_secs(10);

        // Three hits inside the window -> count 3.
        assert_eq!(state.hit_at("a", window, now), 1);
        assert_eq!(state.hit_at("a", window, now + Duration::from_secs(1)), 2);
        assert_eq!(state.hit_at("a", window, now + Duration::from_secs(2)), 3);

        // A hit outside the old window starts fresh.
        let later = now + Duration::from_secs(20);
        assert_eq!(state.hit_at("a", window, later), 1);
    }

    #[test]
    fn url_host_extraction() {
        assert_eq!(
            first_url_host("schau mal https://Example.com/x?y#z").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            first_url_host("text http://Discord.gg/invite text").as_deref(),
            Some("discord.gg")
        );
        assert_eq!(
            first_url_host("see http://user@evil.com now").as_deref(),
            Some("evil.com")
        );
        assert_eq!(first_url_host("no links here"), None);
        assert_eq!(first_url_host("ftp://example.com/x"), None); // non-http scheme
    }

    #[test]
    fn host_whitelist_matches_subdomains() {
        let wl = vec!["youtube.com".to_string()];
        assert!(host_allowed("youtube.com", &wl));
        assert!(host_allowed("www.youtube.com", &wl));
        assert!(!host_allowed("evil-youtube.com", &wl));
        assert!(!host_allowed("youtube.com.evil.com", &wl));
    }

    #[test]
    fn phishing_patterns_detected() {
        assert!(suspicious_link("hol dir free-nitro hier: https://x.com", &[]).is_some());
        assert!(suspicious_link("https://discordapp.co/gift", &[]).is_some());
        assert!(suspicious_link("https://trusted.org/page", &[]).is_some()); // non-whitelisted host
        assert!(suspicious_link("hello world, nothing here", &[]).is_none());
        assert!(suspicious_link(
            "check https://youtube.com/watch",
            &["youtube.com".to_string()]
        )
        .is_none());
    }

    #[test]
    fn account_age_from_snowflake() {
        // Lime's id 497089779473580042 was created ~2018-10 => several years old.
        let age = account_age_days(497_089_779_473_580_042);
        assert!(age > 2000, "expected an old account, got {age} days");
        // A very new snowflake yields a small age.
        let recent = account_age_days(1_000_000_000_000_000_001);
        assert!(recent >= 0);
    }
}
