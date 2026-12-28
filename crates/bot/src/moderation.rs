//! Moderation slash commands (Phase 4).
//!
//! All commands are guild-only, require the guild to be enabled by the bot
//! owner (spec §3) and check the Discord permission of the moderator. Every
//! action is recorded as a moderation case via the core crate and written to
//! `mod_log`.

use std::sync::Arc;

use poise::serenity_prelude as serenity;
use sqlx::SqlitePool;
use tracing::info;

use shared::error::{AppError, Result};

use crate::{Context, Error};

/// Checks that the guild is enabled and the author holds `perm`.
///
/// Returns the guild id on success; answers the user with a clear message
/// and returns an error otherwise.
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
        reply(
            ctx,
            "🔧 Der Server ist aktuell im **Wartungsmodus** – Bot-Befehle sind pausiert. Der Bot-Besitzer kann ihn im Dashboard beenden.",
        )
        .await?;
        return Err(AppError::Config("guild in maintenance mode".into()));
    }
    if !domain::moderation::is_guild_enabled(ctx.data().pool.as_ref(), guild_id).await? {
        reply(
            ctx,
            "Dieser Server ist noch nicht aktiviert. Der Bot-Besitzer muss ihn im Dashboard freischalten.",
        )
        .await?;
        return Err(AppError::Config("guild not enabled".into()));
    }

    let Some(author) = ctx.author_member().await else {
        return Err(AppError::Config("could not resolve author member".into()));
    };
    let perms = author
        .permissions
        .ok_or_else(|| AppError::Config("permissions unavailable".into()))?;
    if !perms.contains(perm) {
        reply(
            ctx,
            format!("Dir fehlen die Berechtigungen dafür: **{perm_label}**."),
        )
        .await?;
        return Err(AppError::Config("missing permission".into()));
    }
    Ok(guild_id)
}

/// Sends an informational message back to the channel.
async fn reply(ctx: Context<'_>, text: impl Into<String>) -> std::result::Result<(), Error> {
    ctx.say(text)
        .await
        .map_err(|e| AppError::subsystem("bot-moderation", e))?;
    Ok(())
}

/// Records the action in `mod_log` with JSON details.
async fn log_action(
    pool: &SqlitePool,
    guild_id: i64,
    case_id: i64,
    event_type: &str,
    details: serde_json::Value,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO mod_log (guild_id, case_id, event_type, details)
        VALUES (?, ?, ?, ?)
        "#,
    )
    .bind(guild_id)
    .bind(case_id)
    .bind(event_type)
    .bind(details.to_string())
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("bot-mod-log", e))?;
    Ok(())
}

/// Converts a Discord snowflake to a local i64 id.
fn uid(id: serenity::UserId) -> i64 {
    id.get().try_into().unwrap_or_default()
}

/// `/ban` – bans a member and records the case.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Mitglied vom Server bannen"),
    description_localized("en-US", "Ban a member from the server")
)]
pub async fn ban(
    ctx: Context<'_>,
    #[description = "Zu bannendes Mitglied"] member: serenity::Member,
    #[description = "Begründung (optional)"] reason: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require(ctx, serenity::Permissions::BAN_MEMBERS, "Mitglieder bannen").await?;
    let pool = Arc::clone(&ctx.data().pool);
    let http = ctx.serenity_context().http.clone();

    let case_id = domain::moderation::record_case(
        &pool,
        guild_id,
        "ban",
        uid(member.user.id),
        uid(ctx.author().id),
        reason.as_deref(),
        None,
    )
    .await?;

    member
        .ban_with_reason(
            &http,
            0,
            reason.as_deref().unwrap_or("Kein Grund angegeben"),
        )
        .await
        .map_err(|e| AppError::subsystem("bot-ban", e))?;

    log_action(
        &pool,
        guild_id,
        case_id,
        "ban",
        serde_json::json!({ "target": member.user.id.get(), "case_id": case_id }),
    )
    .await?;
    info!(guild_id, case_id, "member banned");

    reply(ctx, format!("🔨 **{}** wurde gebannt.", member.user.name)).await
}

/// `/kick` – kicks a member and records the case.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Mitglied vom Server kicken"),
    description_localized("en-US", "Kick a member from the server")
)]
pub async fn kick(
    ctx: Context<'_>,
    #[description = "Zu kickendes Mitglied"] member: serenity::Member,
    #[description = "Begründung (optional)"] reason: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require(
        ctx,
        serenity::Permissions::KICK_MEMBERS,
        "Mitglieder kicken",
    )
    .await?;
    let pool = Arc::clone(&ctx.data().pool);

    let case_id = domain::moderation::record_case(
        &pool,
        guild_id,
        "kick",
        uid(member.user.id),
        uid(ctx.author().id),
        reason.as_deref(),
        None,
    )
    .await?;

    member
        .kick_with_reason(
            ctx.serenity_context(),
            reason.as_deref().unwrap_or("Kein Grund angegeben"),
        )
        .await
        .map_err(|e| AppError::subsystem("bot-kick", e))?;

    log_action(
        &pool,
        guild_id,
        case_id,
        "kick",
        serde_json::json!({ "target": member.user.id.get(), "case_id": case_id }),
    )
    .await?;
    info!(guild_id, case_id, "member kicked");

    reply(ctx, format!("👢 **{}** wurde gekickt.", member.user.name)).await
}

/// `/timeout` – times a member out for a number of minutes.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Mitglied für eine Zeit ausstimmen (Timeout)"),
    description_localized("en-US", "Time out a member for a duration")
)]
pub async fn timeout(
    ctx: Context<'_>,
    #[description = "Zu timeoutendes Mitglied"] mut member: serenity::Member,
    #[description = "Dauer in Minuten (max. 40320 = 28 Tage)"] minutes: u16,
    #[description = "Begründung (optional)"] reason: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require(
        ctx,
        serenity::Permissions::MODERATE_MEMBERS,
        "Mitglieder zeitweise ausschließen",
    )
    .await?;
    let pool = Arc::clone(&ctx.data().pool);

    let until = chrono::Utc::now() + chrono::Duration::minutes(i64::from(minutes));
    let expires_at = until.to_rfc3339();

    let case_id = domain::moderation::record_case(
        &pool,
        guild_id,
        "timeout",
        uid(member.user.id),
        uid(ctx.author().id),
        reason.as_deref(),
        Some(&expires_at),
    )
    .await?;

    member
        .edit(
            ctx.serenity_context(),
            serenity::EditMember::default().disable_communication_until(expires_at.clone()),
        )
        .await
        .map_err(|e| AppError::subsystem("bot-timeout", e))?;

    log_action(
        &pool, guild_id, case_id, "timeout",
        serde_json::json!({ "target": member.user.id.get(), "minutes": minutes, "case_id": case_id }),
    )
    .await?;
    info!(guild_id, case_id, minutes, "member timed out");

    reply(
        ctx,
        format!(
            "⏱️ **{}** wurde für **{minutes} Minute(n)** ausgesetzt.",
            member.user.name
        ),
    )
    .await
}

/// `/warn` – warns a member; warnings feed the warn system.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Mitglied verwarnen"),
    description_localized("en-US", "Warn a member")
)]
pub async fn warn(
    ctx: Context<'_>,
    #[description = "Zu verwarnendes Mitglied"] member: serenity::Member,
    #[description = "Begründung (optional)"] reason: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require(
        ctx,
        serenity::Permissions::MODERATE_MEMBERS,
        "Mitglieder verwalten",
    )
    .await?;
    let pool = Arc::clone(&ctx.data().pool);

    let case_id = domain::moderation::record_case(
        &pool,
        guild_id,
        "warn",
        uid(member.user.id),
        uid(ctx.author().id),
        reason.as_deref(),
        None,
    )
    .await?;
    let count =
        domain::moderation::count_active_warnings(&pool, guild_id, uid(member.user.id)).await?;

    log_action(
        &pool,
        guild_id,
        case_id,
        "warn",
        serde_json::json!({ "target": member.user.id.get(), "case_id": case_id }),
    )
    .await?;
    info!(guild_id, case_id, "member warned");

    reply(
        ctx,
        format!(
            "⚠️ **{}** wurde verwarnt ({} aktive Warnungen).",
            member.user.name, count
        ),
    )
    .await
}

/// `/warns` – shows the warnings of a member.
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Warnungen eines Mitglieds anzeigen"),
    description_localized("en-US", "Show a member's warnings")
)]
pub async fn warns(
    ctx: Context<'_>,
    #[description = "Mitglied"] member: serenity::Member,
) -> std::result::Result<(), Error> {
    let guild_id = require(
        ctx,
        serenity::Permissions::MODERATE_MEMBERS,
        "Mitglieder verwalten",
    )
    .await?;
    let warnings =
        domain::moderation::list_warnings(ctx.data().pool.as_ref(), guild_id, uid(member.user.id))
            .await?;

    if warnings.is_empty() {
        return reply(
            ctx,
            format!("✅ **{}** hat keine Verwarnungen.", member.user.name),
        )
        .await;
    }

    let mut text = format!("⚠️ Verwarnungen von **{}**:\n", member.user.name);
    for (n, w) in warnings.iter().enumerate() {
        text.push_str(&format!(
            "{}. [{}] {} – <@{}>\n",
            n + 1,
            w.created_at.get(..10).unwrap_or("?"),
            w.reason.as_deref().unwrap_or("Kein Grund"),
            w.mod_user_id
        ));
    }
    reply(ctx, text).await
}

/// `/note` – stores an internal moderation note (no action taken).
#[poise::command(
    slash_command,
    guild_only,
    description_localized("de", "Interne Notiz zu einem Mitglied speichern"),
    description_localized("en-US", "Save an internal note about a member")
)]
pub async fn note(
    ctx: Context<'_>,
    #[description = "Mitglied"] member: serenity::Member,
    #[description = "Notiztext"] text: String,
) -> std::result::Result<(), Error> {
    let guild_id = require(
        ctx,
        serenity::Permissions::MODERATE_MEMBERS,
        "Mitglieder verwalten",
    )
    .await?;
    let pool = Arc::clone(&ctx.data().pool);

    let case_id = domain::moderation::record_case(
        &pool,
        guild_id,
        "note",
        uid(member.user.id),
        uid(ctx.author().id),
        Some(&text),
        None,
    )
    .await?;

    log_action(
        &pool,
        guild_id,
        case_id,
        "note",
        serde_json::json!({ "target": member.user.id.get(), "case_id": case_id }),
    )
    .await?;
    info!(guild_id, case_id, "note stored");

    reply(
        ctx,
        format!(
            "📝 Notiz zu **{}** gespeichert (Fall #{case_id}).",
            member.user.name
        ),
    )
    .await
}
