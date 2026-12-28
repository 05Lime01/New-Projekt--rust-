//! Temporary voice channel commands + automatic creation (Phase 6, part 2).
//!
//! A guild designates a *trigger* voice channel (via `/voice-settings`);
//! when a member joins it, the bot creates a private temporary channel for
//! that member and moves them into it. The channel owner manages it with
//! `/voice-create` and `/voice-delete`. All state is stored via the domain
//! crate (spec §3: guild-scoped).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;

use poise::serenity_prelude as serenity;
// Brings the `execute` method of the serenity Builder trait into scope.
use poise::serenity_prelude::Builder as _;
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tracing::info;

use shared::error::{AppError, Result};

use crate::{Context, Error};

/// Extracts an i64 from a Discord id.
fn uid(id: u64) -> Result<i64> {
    id.try_into()
        .map_err(|_| AppError::Config("id out of range".into()))
}

/// Checks that the guild is enabled and the author holds `perm`.
async fn require(
    ctx: Context<'_>,
    perm: serenity::Permissions,
    perm_label: &str,
) -> std::result::Result<i64, Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| AppError::Config("command must be used in a guild".into()))?
        .get()
        .try_into()
        .map_err(|_| AppError::Config("guild id out of range".into()))?;

    if domain::moderation::is_guild_maintenance(ctx.data().pool.as_ref(), guild_id).await? {
        ctx.say("🔧 Der Server ist aktuell im **Wartungsmodus** – Bot-Befehle sind pausiert.")
            .await
            .map_err(|e| AppError::subsystem("bot-voice", e))?;
        return Err(AppError::Config("guild in maintenance mode".into()));
    }
    if !domain::moderation::is_guild_enabled(ctx.data().pool.as_ref(), guild_id).await? {
        ctx.say("Dieser Server ist noch nicht aktiviert.")
            .await
            .map_err(|e| AppError::subsystem("bot-voice", e))?;
        return Err(AppError::Config("guild not enabled".into()));
    }

    let Some(author) = ctx.author_member().await else {
        return Err(AppError::Config("could not resolve author member".into()));
    };
    let perms = author
        .permissions
        .ok_or_else(|| AppError::Config("permissions unavailable".into()))?;
    if !perms.contains(perm) {
        ctx.say(format!(
            "Dir fehlen die Berechtigungen dafür: **{perm_label}**."
        ))
        .await
        .map_err(|e| AppError::subsystem("bot-voice", e))?;
        return Err(AppError::Config("missing permission".into()));
    }
    Ok(guild_id)
}

/// Finds the member's existing temporary channel in this guild, if any.
async fn member_temp_channel(
    pool: &SqlitePool,
    guild_id: i64,
    user_id: i64,
) -> Result<Option<i64>> {
    Ok(domain::voice::list_temp_channels(pool, guild_id)
        .await?
        .into_iter()
        .find(|(_, owner)| *owner == user_id)
        .map(|(channel_id, _)| channel_id))
}

/// Creates a temporary voice channel named from the guild template and
/// moves `user` into it. Returns the new channel id.
pub async fn create_temp_channel_for(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    guild_id: i64,
    user_id: i64,
    username: &str,
) -> std::result::Result<i64, Error> {
    let cfg = domain::voice::load_voice_config(pool, guild_id).await?;
    let name = domain::voice::render_channel_name(&cfg.template_name, username);

    let guild = serenity::GuildId::new(guild_id as u64);
    let mut builder = serenity::CreateChannel::new(name).kind(serenity::ChannelType::Voice);
    if cfg.user_limit > 0 {
        builder = builder.user_limit(cfg.user_limit as u32);
    }
    if cfg.bitrate > 0 {
        builder = builder.bitrate(cfg.bitrate as u32);
    }
    let channel = builder
        .execute(ctx, guild)
        .await
        .map_err(|e| AppError::subsystem("voice-create", e))?;

    domain::voice::register_temp_channel(pool, uid(channel.id.get())?, guild_id, user_id).await?;

    // Move the user into the fresh channel when we hold MoveMembers.
    if let Ok(member) = guild
        .member(ctx, serenity::UserId::new(user_id as u64))
        .await
    {
        let _ = member.move_to_voice_channel(ctx, channel.id).await;
    }

    info!(
        guild_id,
        channel_id = channel.id.get(),
        "temp voice channel created"
    );
    Ok(channel.id.get() as i64)
}

/// `/voice-settings` – configure temp voice channels (Manage Guild).
#[poise::command(
    slash_command,
    rename = "voice-settings",
    guild_only,
    description_localized("de", "Konfiguriert temporäre Sprachkanäle"),
    description_localized("en-US", "Configures temporary voice channels")
)]
pub async fn settings(
    ctx: Context<'_>,
    #[description = "Namensvorlage, %user% wird ersetzt"] template: Option<String>,
    #[description = "Max. Nutzer (0 = unbegrenzt)"] user_limit: Option<i64>,
    #[description = "Bitrate in Bits/Sekunde"] bitrate: Option<i64>,
    #[description = "Kanal, dessen Beitritt einen Temp-Kanal erstellt"] trigger_channel: Option<
        serenity::GuildChannel,
    >,
) -> std::result::Result<(), Error> {
    let guild_id = require(ctx, serenity::Permissions::MANAGE_GUILD, "Server verwalten").await?;
    let pool = Arc::clone(&ctx.data().pool);

    let current = domain::voice::load_voice_config(pool.as_ref(), guild_id).await?;
    let template = template.unwrap_or(current.template_name);
    let user_limit = user_limit.unwrap_or(current.user_limit).clamp(0, 99);
    let bitrate = bitrate.unwrap_or(current.bitrate).clamp(8_000, 384_000);

    domain::voice::save_voice_config(pool.as_ref(), guild_id, &template, user_limit, bitrate)
        .await?;

    if let Some(channel) = &trigger_channel {
        domain::voice::set_trigger_channel(pool.as_ref(), guild_id, Some(channel.id.get() as i64))
            .await?;
    }

    let trigger_info = trigger_channel
        .as_ref()
        .map(|c| format!(" Trigger: <#{}>", c.id.get()))
        .unwrap_or_default();
    ctx.say(format!(
        "⚙️ Einstellungen gespeichert: Vorlage `{template}`, Nutzerlimit {user_limit}, Bitrate {bitrate}.{trigger_info}"
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-voice", e))?;
    Ok(())
}

/// `/voice-create` – create (or move into) your own temporary channel.
#[poise::command(
    slash_command,
    rename = "voice-create",
    guild_only,
    description_localized("de", "Erstellt deinen persönlichen Sprachkanal"),
    description_localized("en-US", "Creates your personal voice channel")
)]
pub async fn create(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require(ctx, serenity::Permissions::CONNECT, "Verbinden").await?;
    let pool = Arc::clone(&ctx.data().pool);
    let user_id = uid(ctx.author().id.get())?;

    // Reuse an existing temp channel when the member already has one.
    if let Some(channel_id) = member_temp_channel(pool.as_ref(), guild_id, user_id).await? {
        let guild = serenity::GuildId::new(guild_id as u64);
        if let Ok(member) = guild.member(ctx.serenity_context(), ctx.author().id).await {
            let _ = member
                .move_to_voice_channel(
                    ctx.serenity_context(),
                    serenity::ChannelId::new(channel_id as u64),
                )
                .await;
        }
        ctx.say(format!(
            "✅ Du hast bereits einen Kanal: <#{channel_id}> – ich habe dich dorthin verschoben."
        ))
        .await
        .map_err(|e| AppError::subsystem("bot-voice", e))?;
        return Ok(());
    }

    let channel_id = create_temp_channel_for(
        ctx.serenity_context(),
        &pool,
        guild_id,
        user_id,
        &ctx.author().name,
    )
    .await?;
    ctx.say(format!(
        "✅ Dein Sprachkanal wurde erstellt: <#{channel_id}>"
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-voice", e))?;
    Ok(())
}

/// `/voice-delete` – delete the caller's own temporary channel.
#[poise::command(
    slash_command,
    rename = "voice-delete",
    guild_only,
    description_localized("de", "Löscht deinen persönlichen Sprachkanal"),
    description_localized("en-US", "Deletes your personal voice channel")
)]
pub async fn delete(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require(ctx, serenity::Permissions::CONNECT, "Verbinden").await?;
    let pool = Arc::clone(&ctx.data().pool);
    let user_id = uid(ctx.author().id.get())?;

    let Some(channel_id) = member_temp_channel(pool.as_ref(), guild_id, user_id).await? else {
        ctx.say("Du hast keinen Sprachkanal, der gelöscht werden könnte.")
            .await
            .map_err(|e| AppError::subsystem("bot-voice", e))?;
        return Ok(());
    };

    let channel = serenity::ChannelId::new(channel_id as u64);
    channel
        .delete(ctx.serenity_context())
        .await
        .map_err(|e| AppError::subsystem("voice-delete", e))?;
    domain::voice::remove_temp_channel(pool.as_ref(), channel_id).await?;

    info!(guild_id, channel_id, "temp voice channel deleted");
    ctx.say("🗑️ Dein Sprachkanal wurde gelöscht.")
        .await
        .map_err(|e| AppError::subsystem("bot-voice", e))?;
    Ok(())
}

/// Gateway hook: when a member joins the guild's trigger channel, the bot
/// creates a private temporary channel for them (spec §6). Called from the
/// framework event handler; errors are logged upstream, never fatal.
pub async fn on_voice_state_trigger(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    voice_state: &serenity::VoiceState,
) -> Result<()> {
    let (Some(guild), Some(channel)) = (voice_state.guild_id, voice_state.channel_id) else {
        return Ok(());
    };
    // Bots never trigger temp channels.
    let Some(member) = &voice_state.member else {
        return Ok(());
    };
    if member.user.bot {
        return Ok(());
    }

    let guild_id = guild.get() as i64;
    if !domain::moderation::is_guild_enabled(pool, guild_id).await? {
        tracing::debug!(guild_id, "voice trigger ignored: guild not enabled");
        return Ok(());
    }
    // Re-joining a tracked temp channel cancels a pending auto-delete.
    {
        let channel_id = channel.get() as i64;
        if domain::voice::get_temp_owner(pool, channel_id)
            .await
            .ok()
            .flatten()
            .is_some()
        {
            cancel_pending_delete(channel_id).await;
            tracing::debug!(
                channel_id,
                "temp channel re-occupied: auto-delete cancelled"
            );
        }
    }
    // Only act on joining one of the guild's configured trigger channels.
    // Supports both the legacy `voice_channel_config.trigger_channel_id`
    // and the TempVoice `voice_trigger_channel` table (spec §2).
    let mut triggers: Vec<i64> = Vec::new();
    if let Ok(Some(id)) = domain::voice::get_trigger_channel(pool, guild_id).await {
        triggers.push(id);
    }
    triggers.extend(
        domain::tempvoice::list_triggers(pool, guild_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.channel_id),
    );
    if !triggers.contains(&(channel.get() as i64)) {
        tracing::debug!(
            guild_id,
            channel_id = channel.get(),
            ?triggers,
            "voice trigger ignored: not a configured trigger channel"
        );
        return Ok(());
    }

    let user_id = uid(member.user.id.get())?;
    tracing::info!(
        guild_id,
        user_id,
        "voice trigger fired: user joined trigger channel"
    );
    // Never stack channels: reuse an existing temp channel if present.
    if let Some(existing) = member_temp_channel(pool, guild_id, user_id).await? {
        // Self-healing: the tracked channel may have been deleted manually
        // or while the bot was offline. Clean up orphaned rows so the
        // owner can create a fresh channel instead of being stuck.
        let still_exists = ctx
            .cache
            .guild(serenity::GuildId::new(guild_id as u64))
            .and_then(|g| {
                g.channels
                    .get(&serenity::ChannelId::new(existing as u64))
                    .map(|_| ())
            })
            .is_some();
        if still_exists {
            tracing::debug!(
                guild_id,
                user_id,
                "voice trigger ignored: temp channel already exists"
            );
            return Ok(());
        }
        tracing::info!(
            guild_id,
            user_id,
            channel_id = existing,
            "orphaned temp channel row removed"
        );
        domain::voice::remove_temp_channel(pool, existing).await?;
    }

    create_temp_channel_for(ctx, pool, guild_id, user_id, &member.user.name).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Automatic deletion of empty temporary channels (Phase 6)
// ---------------------------------------------------------------------------

/// Scheduled auto-delete tasks, keyed by channel id. Aborted as soon as the
/// channel is re-occupied or deleted manually.
static PENDING_DELETES: OnceLock<Mutex<HashMap<i64, JoinHandle<()>>>> = OnceLock::new();

fn pending_deletes() -> &'static Mutex<HashMap<i64, JoinHandle<()>>> {
    PENDING_DELETES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cancels a scheduled auto-delete for `channel_id`, if any.
async fn cancel_pending_delete(channel_id: i64) {
    if let Some(handle) = pending_deletes().lock().await.remove(&channel_id) {
        handle.abort();
    }
}

/// Number of voice occupants in `channel_id` according to the cache.
/// `None` when the guild is not cached (occupancy then unknown).
fn count_occupants(cache: &serenity::Cache, guild_id: i64, channel_id: i64) -> Option<usize> {
    let ch = serenity::ChannelId::new(channel_id as u64);
    serenity::GuildId::new(guild_id as u64)
        .to_guild_cached(cache)
        .map(|g| {
            g.voice_states
                .values()
                .filter(|v| v.channel_id == Some(ch))
                .count()
        })
}

/// Deletes `channel_id` only when nobody is connected anymore (spec §5:
/// a channel with members is never deleted). DB state and stats are
/// cleaned up in the same step.
///
/// Takes `&Http`/`&Cache` instead of `&Context` because the auto-delete
/// task runs inside `tokio::spawn` and therefore must be `Send`
/// (`Context` is not).
async fn delete_if_empty(
    http: &serenity::Http,
    cache: &serenity::Cache,
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
) -> Result<()> {
    // Not cached or occupied: never delete.
    if count_occupants(cache, guild_id, channel_id) != Some(0) {
        return Ok(());
    }

    let owner = domain::voice::get_temp_owner(pool, channel_id).await?;
    // The channel may already be gone (manual deletion): treat as success.
    let ch = serenity::ChannelId::new(channel_id as u64);
    match ch.delete(http).await {
        Ok(_channel) => {}
        Err(serenity::Error::Http(ref e)) if e.status_code().map(|c| c.as_u16()) == Some(404) => {
            tracing::info!(channel_id, "temp voice channel already gone");
        }
        Err(e) => return Err(AppError::subsystem("voice-auto-delete", e)),
    }

    domain::voice::remove_temp_channel(pool, channel_id).await?;
    if let Some(owner_id) = owner {
        let _ = domain::tempvoice::stat_close(pool, guild_id, channel_id, owner_id).await;
        let _ = domain::tempvoice::log_event(
            pool,
            guild_id,
            channel_id,
            "deleted",
            owner_id,
            Some("auto-delete: channel empty"),
        )
        .await;
    }
    info!(
        guild_id,
        channel_id, "temp voice channel auto-deleted (empty)"
    );
    Ok(())
}

/// Schedules deletion of a temp channel after `delay_s` seconds, but only
/// if it is empty at schedule time. Replaces any earlier schedule for the
/// same channel (so re-joining within the delay cancels the deletion).
async fn schedule_delete_if_empty(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
) -> Result<()> {
    let settings = domain::tempvoice::load_settings(pool, guild_id).await?;
    let delay_s = settings.delete_delay_s;

    // Abort a previous schedule for the same channel, then queue the new one.
    // Occupancy is re-checked again inside the delayed task (`delete_if_empty`),
    // so a stale cache at event time can never silently skip the deletion.
    // Only the Send-able `Http`/`Cache` handles are captured; the
    // `Context` itself must not cross the `tokio::spawn` boundary.
    let http = ctx.http.clone();
    let cache = ctx.cache.clone();
    tracing::debug!(channel_id, delay_s, "temp channel auto-delete scheduled");
    if let Some(old) = pending_deletes().lock().await.insert(
        channel_id,
        tokio::spawn({
            let pool = pool.clone();
            async move {
                tokio::time::sleep(std::time::Duration::from_secs(delay_s.max(0) as u64)).await;
                if let Err(e) = delete_if_empty(&http, &cache, &pool, guild_id, channel_id).await {
                    tracing::warn!(error = %e, channel_id, "temp voice auto-delete failed");
                }
                pending_deletes().lock().await.remove(&channel_id);
            }
        }),
    ) {
        old.abort();
    }
    Ok(())
}

/// Gateway hook for voice state changes: when a user **leaves** a temporary
/// channel (moves away or disconnects) and it becomes empty, schedule its
/// automatic deletion after the configured delay. Called from the framework
/// event handler; errors are logged upstream, never fatal.
pub async fn on_voice_state_leave(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    guild_id: i64,
    old_state: &serenity::VoiceState,
) -> Result<()> {
    let (Some(old_channel),) = (old_state.channel_id,) else {
        return Ok(());
    };
    if !domain::moderation::is_guild_enabled(pool, guild_id).await? {
        return Ok(());
    }
    // Only temp channels we manage are candidates for auto-deletion.
    if domain::voice::get_temp_owner(pool, old_channel.get() as i64)
        .await?
        .is_none()
    {
        return Ok(());
    }
    tracing::debug!(
        guild_id,
        channel_id = old_channel.get(),
        "temp channel vacated: scheduling auto-delete"
    );
    schedule_delete_if_empty(ctx, pool, guild_id, old_channel.get() as i64).await
}
