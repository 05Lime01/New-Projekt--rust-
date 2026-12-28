//! Ticket slash commands (Phase 5).
//!
//! Guild-scoped ticket lifecycle via Discord channels: open, claim,
//! priority, notes, escalation, ratings and transcripts. Commands require
//! the guild to be enabled (spec §3) and use the domain crate for all DB
//! access so multi-guild isolation stays in one place.

use std::sync::Arc;

use poise::serenity_prelude as serenity;
// Brings the `execute` method of the serenity Builder trait into scope.
use poise::serenity_prelude::Builder as _;
use sqlx::SqlitePool;
use tokio::time;
use tracing::info;

use shared::error::{AppError, Result};

use crate::{Context, Error};

/// Extracts an i64 from a Discord id.
fn uid(id: u64) -> Result<i64> {
    id.try_into()
        .map_err(|_| AppError::Config("id out of range".into()))
}

/// Ensures the guild is enabled; returns its id.
async fn require_enabled(ctx: Context<'_>) -> std::result::Result<i64, Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| AppError::Config("command must be used in a guild".into()))?
        .get()
        .try_into()
        .map_err(|_| AppError::Config("guild id out of range".into()))?;
    if domain::moderation::is_guild_maintenance(ctx.data().pool.as_ref(), guild_id).await? {
        ctx.say("🔧 Der Server ist aktuell im **Wartungsmodus** – Bot-Befehle sind pausiert.")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
        return Err(AppError::Config("guild in maintenance mode".into()));
    }
    if !domain::moderation::is_guild_enabled(ctx.data().pool.as_ref(), guild_id).await? {
        ctx.say("Dieser Server ist noch nicht aktiviert. Der Bot-Besitzer muss ihn im Dashboard freischalten.")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
        return Err(AppError::Config("guild not enabled".into()));
    }
    Ok(guild_id)
}

/// Loads the ticket for the current channel, or errors.
async fn ticket_for_channel(
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
) -> std::result::Result<domain::tickets::Ticket, Error> {
    sqlx::query_as::<_, domain::tickets::Ticket>(
        "SELECT id, guild_id, category_id, number, channel_id, creator_id, status,
                priority, assigned_to, subject, claimed_at, closed_at, closed_by, rating
         FROM ticket WHERE channel_id = ? AND guild_id = ?",
    )
    .bind(channel_id)
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-channel-lookup", e))?
    .ok_or_else(|| AppError::Config("this channel is not a ticket channel".into()))
}

/// Finds (or creates) the guild's default ticket category.
async fn default_category(pool: &SqlitePool, guild_id: i64) -> std::result::Result<i64, Error> {
    let existing: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM ticket_category WHERE guild_id = ? ORDER BY id LIMIT 1")
            .bind(guild_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("ticket-category", e))?;
    if let Some((id,)) = existing {
        return Ok(id);
    }
    let row: (i64,) = sqlx::query_as(
        "INSERT INTO ticket_category (guild_id, name, channel_id) VALUES (?, 'Support', 0) RETURNING id",
    )
    .bind(guild_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-category-create", e))?;
    Ok(row.0)
}

/// `/ticket open` – creates a private ticket channel for the author.
#[poise::command(
    slash_command,
    rename = "ticket-open",
    guild_only,
    description_localized("de", "Öffnet ein neues Support-Ticket"),
    description_localized("en-US", "Opens a new support ticket")
)]
pub async fn open(
    ctx: Context<'_>,
    #[description = "Betreff / Thema des Tickets"] subject: String,
    #[description = "Priorität"] priority: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let author_id = uid(ctx.author().id.get())?;

    // One open ticket per user per guild.
    let existing: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM ticket WHERE guild_id = ? AND creator_id = ? AND status != 'closed'",
    )
    .bind(guild_id)
    .bind(author_id)
    .fetch_optional(pool.as_ref())
    .await
    .map_err(|e| AppError::subsystem("ticket-open-dup", e))?;
    if existing.is_some() {
        ctx.say(
            "Du hast bereits ein offenes Ticket. Schließe es zuerst, bevor du ein neues erstellst.",
        )
        .await
        .map_err(|e| AppError::subsystem("bot-ticket", e))?;
        return Ok(());
    }

    let category_id = default_category(pool.as_ref(), guild_id).await?;
    let priority = match priority.as_deref() {
        Some("niedrig") | Some("low") => "low",
        Some("hoch") | Some("high") => "high",
        Some("dringend") | Some("urgent") => "urgent",
        _ => "medium",
    };

    // Private channel: visible only to the author and the bot.
    let bot_user_id = ctx.cache().current_user().id.get();
    let visible = serenity::Permissions::VIEW_CHANNEL | serenity::Permissions::SEND_MESSAGES;
    let overwrites = vec![
        serenity::PermissionOverwrite {
            kind: serenity::PermissionOverwriteType::Role(
                serenity::GuildId::new(guild_id as u64).everyone_role(),
            ),
            allow: serenity::Permissions::empty(),
            deny: visible,
        },
        serenity::PermissionOverwrite {
            kind: serenity::PermissionOverwriteType::Member(serenity::UserId::new(bot_user_id)),
            allow: visible,
            deny: serenity::Permissions::empty(),
        },
        serenity::PermissionOverwrite {
            kind: serenity::PermissionOverwriteType::Member(serenity::UserId::new(
                author_id as u64,
            )),
            allow: visible,
            deny: serenity::Permissions::empty(),
        },
    ];

    let channel = serenity::CreateChannel::new(format!("ticket-{subject}"))
        .topic(format!("Ticket von {}", ctx.author().name))
        .permissions(overwrites)
        .execute(
            ctx.serenity_context(),
            serenity::GuildId::new(guild_id as u64),
        )
        .await
        .map_err(|e| AppError::subsystem("bot-ticket-channel", e))?;

    let channel_db_id = uid(channel.id.get())?;
    sqlx::query("UPDATE ticket_category SET channel_id = ? WHERE id = ?")
        .bind(channel_db_id)
        .bind(category_id)
        .execute(pool.as_ref())
        .await
        .map_err(|e| AppError::subsystem("ticket-category-link", e))?;

    let subject = subject.chars().take(100).collect::<String>();
    let number = domain::tickets::next_ticket_number(pool.as_ref(), guild_id).await?;
    domain::tickets::create_ticket(
        pool.as_ref(),
        guild_id,
        category_id,
        channel_db_id,
        author_id,
        &subject,
        priority,
    )
    .await?;

    info!(guild_id, "ticket opened");
    ctx.say(format!(
        "✅ Dein Ticket **#{}** wurde erstellt: {} <#{}>",
        number,
        subject,
        channel.id.get()
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    Ok(())
}

/// `/ticket claim` – claims the ticket in the current channel.
#[poise::command(
    slash_command,
    rename = "ticket-claim",
    guild_only,
    description_localized("de", "Übernimmt das Ticket (Claim)"),
    description_localized("en-US", "Claims the ticket")
)]
pub async fn claim(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let author_id = uid(ctx.author().id.get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    if domain::tickets::claim_ticket(pool.as_ref(), guild_id, ticket.id, author_id).await? {
        ctx.say(format!(
            "🔒 Ticket **#{}** von {} übernommen.",
            ticket.number,
            ctx.author().name
        ))
        .await
        .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    } else {
        ctx.say("Dieses Ticket ist bereits beansprucht oder geschlossen.")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    }
    Ok(())
}

/// Schließt das Ticket inkl. Transkript und Kanal-Löschung.
#[poise::command(
    slash_command,
    rename = "ticket-close",
    guild_only,
    description_localized("de", "Schließt das Ticket inkl. Transkript und Kanal-Löschung"),
    description_localized("en-US", "Closes ticket incl. transcript and channel deletion")
)]
pub async fn close(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let author_id = uid(ctx.author().id.get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    if domain::tickets::close_ticket(pool.as_ref(), guild_id, ticket.id, author_id).await? {
        // Auto-transcript: create one if no transcript exists yet.
        let has_transcript = domain::tickets::latest_transcript(pool.as_ref(), ticket.id).await?;
        if has_transcript.is_none() {
            if let Err(e) =
                store_transcript(&ctx, pool.as_ref(), guild_id, &ticket, author_id).await
            {
                tracing::warn!(%e, "auto transcript failed");
            }
        }

        ctx.say(format!(
            "🔐 Ticket **#{}** wurde geschlossen. 📄 Transkript gesichert. Kanal wird in 5 Sekunden gelöscht…",
            ticket.number
        ))
        .await
        .map_err(|e| AppError::subsystem("bot-ticket", e))?;

        // Delete the ticket channel after a short delay (let message show).
        let channel_id = ctx.channel_id().get();
        let http = ctx.serenity_context().http.clone();
        tokio::spawn(async move {
            time::sleep(std::time::Duration::from_secs(5)).await;
            let _ = http
                .delete_channel(channel_id.into(), Some("Ticket geschlossen"))
                .await;
        });
    } else {
        ctx.say("Dieses Ticket ist bereits geschlossen.")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    }
    Ok(())
}

/// `/ticket priority` – sets the ticket priority.
#[poise::command(
    slash_command,
    rename = "ticket-priority",
    guild_only,
    description_localized("de", "Setzt die Priorität des Tickets"),
    description_localized("en-US", "Sets the ticket priority")
)]
pub async fn priority(
    ctx: Context<'_>,
    #[description = "Neue Priorität"] level: String,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    let level = match level.to_lowercase().as_str() {
        "niedrig" | "low" => "low",
        "mittel" | "medium" | "normal" => "medium",
        "hoch" | "high" => "high",
        "dringend" | "urgent" => "urgent",
        other => {
            ctx.say(format!(
                "Unbekannte Priorität: {other}. Erlaubt: niedrig, mittel, hoch, dringend."
            ))
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
            return Ok(());
        }
    };
    domain::tickets::set_priority(pool.as_ref(), guild_id, ticket.id, level).await?;
    ctx.say(format!(
        "⚑ Priorität von Ticket **#{}** gesetzt auf `{level}`.",
        ticket.number
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    Ok(())
}

/// `/ticket note` – adds an internal team note.
#[poise::command(
    slash_command,
    rename = "ticket-note",
    guild_only,
    description_localized("de", "Fügt eine interne Team-Notiz hinzu"),
    description_localized("en-US", "Adds an internal team note")
)]
pub async fn note(
    ctx: Context<'_>,
    #[description = "Notiz-Inhalt"] content: String,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let author_id = uid(ctx.author().id.get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    domain::tickets::add_note(pool.as_ref(), ticket.id, author_id, &content).await?;
    ctx.say(format!(
        "📝 Interne Notiz zu Ticket **#{}** gespeichert.",
        ticket.number
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    Ok(())
}

/// `/ticket escalate` – escalates the ticket.
#[poise::command(
    slash_command,
    rename = "ticket-escalate",
    guild_only,
    description_localized("de", "Eskaliert das Ticket"),
    description_localized("en-US", "Escalates the ticket")
)]
pub async fn escalate(
    ctx: Context<'_>,
    #[description = "Grund der Eskalation"] reason: String,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let author_id = uid(ctx.author().id.get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    domain::tickets::escalate_ticket(pool.as_ref(), guild_id, ticket.id, &reason, None, author_id)
        .await?;
    ctx.say(format!(
        "🚨 Ticket **#{}** wurde eskaliert: {reason}",
        ticket.number
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    Ok(())
}

/// `/ticket rate` – rates a closed ticket (1–5 stars).
#[poise::command(
    slash_command,
    rename = "ticket-rate",
    guild_only,
    description_localized("de", "Bewertet ein geschlossenes Ticket (1–5)"),
    description_localized("en-US", "Rates a closed ticket (1-5)")
)]
pub async fn rate(
    ctx: Context<'_>,
    #[description = "Sterne (1-5)"] stars: u8,
    #[description = "Kommentar (optional)"] comment: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    if !(1..=5).contains(&stars) {
        ctx.say("Bitte 1 bis 5 Sterne angeben.")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
        return Ok(());
    }
    if domain::tickets::rate_ticket(
        pool.as_ref(),
        guild_id,
        ticket.id,
        i64::from(stars),
        comment.as_deref(),
    )
    .await?
    {
        ctx.say("Danke für deine Bewertung! ⭐")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    } else {
        ctx.say("Nur geschlossene Tickets können bewertet werden.")
            .await
            .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    }
    Ok(())
}

/// Builds a markdown transcript for a ticket and stores it. Shared by the
/// `/ticket-transcript` command and the automatic transcript on close.
async fn store_transcript(
    ctx: &Context<'_>,
    pool: &SqlitePool,
    _guild_id: i64,
    ticket: &domain::tickets::Ticket,
    author_id: i64,
) -> Result<()> {
    let mut md = format!(
        "# Ticket #{} – {}\n\nStatus: {} · Priorität: {} · Erstellt von <@{}>\n\n## Verlauf\n\n",
        ticket.number, ticket.subject, ticket.status, ticket.priority, ticket.creator_id
    );
    if let Some(ch) = ctx.guild_channel().await {
        let messages = ch
            .messages(
                ctx.serenity_context(),
                serenity::GetMessages::default().limit(100),
            )
            .await
            .unwrap_or_default();
        for m in messages.iter().rev() {
            md.push_str(&format!(
                "**{}** ({})\n{}\n\n",
                m.author.name,
                m.timestamp.format("%Y-%m-%d %H:%M"),
                m.content
            ));
        }
    }
    domain::tickets::save_transcript(pool, ticket.id, "markdown", &md, author_id).await
}

/// `/ticket transcript` – generates and stores a markdown transcript.
#[poise::command(
    slash_command,
    rename = "ticket-transcript",
    guild_only,
    description_localized("de", "Erstellt ein Transkript des Tickets"),
    description_localized("en-US", "Generates a ticket transcript")
)]
pub async fn transcript(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_db_id = uid(ctx.channel_id().get())?;
    let author_id = uid(ctx.author().id.get())?;
    let ticket = ticket_for_channel(pool.as_ref(), guild_id, channel_db_id).await?;

    // Build a markdown transcript from recent messages.
    let mut md = format!(
        "# Ticket #{} – {}\n\nStatus: {} · Priorität: {} · Erstellt von <@{}>\n\n## Verlauf\n\n",
        ticket.number, ticket.subject, ticket.status, ticket.priority, ticket.creator_id
    );
    if let Some(ch) = ctx.guild_channel().await {
        let messages = ch
            .messages(
                ctx.serenity_context(),
                serenity::GetMessages::default().limit(100),
            )
            .await
            .unwrap_or_default();
        for m in messages.iter().rev() {
            md.push_str(&format!(
                "**{}** ({})\n{}\n\n",
                m.author.name,
                m.timestamp.format("%Y-%m-%d %H:%M"),
                m.content
            ));
        }
    }

    domain::tickets::save_transcript(pool.as_ref(), ticket.id, "markdown", &md, author_id).await?;
    ctx.say(format!(
        "📄 Transkript für Ticket **#{}** wurde erstellt und gespeichert.",
        ticket.number
    ))
    .await
    .map_err(|e| AppError::subsystem("bot-ticket", e))?;
    Ok(())
}
