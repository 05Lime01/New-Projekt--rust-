//! Community slash commands (Phase 6).
//!
//! XP/levels, giveaways, polls, reaction roles and autoroles. All commands
//! require an enabled guild (spec §3) and use the domain crate for DB access.

use std::sync::Arc;

use poise::serenity_prelude as serenity;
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
        .get() as i64;
    if !domain::moderation::is_guild_enabled(ctx.data().pool.as_ref(), guild_id).await? {
        return Err(AppError::Config("server is not enabled".into()));
    }
    Ok(guild_id)
}

// ---------------------------------------------------------------------------
// XP / Level commands
// ---------------------------------------------------------------------------

/// `/rank` – shows the user's XP and level.
#[poise::command(
    slash_command,
    description_localized("de", "Zeigt XP und Level an"),
    description_localized("en-US", "Shows XP and level")
)]
pub async fn rank(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let user_id = uid(ctx.author().id.get())?;

    let profile: Option<domain::community::XpProfile> = sqlx::query_as(
        "SELECT guild_id, user_id, xp, level, last_gain_at FROM xp_profile
         WHERE guild_id = ? AND user_id = ?",
    )
    .bind(guild_id)
    .bind(user_id)
    .fetch_optional(pool.as_ref())
    .await
    .map_err(|e| AppError::subsystem("rank", e))?;

    match profile {
        Some(p) => {
            let next = domain::community::xp_for_level(p.level + 1);
            ctx.say(format!(
                "📊 **{}**\nLevel **{}** · XP **{}** / **{}** (noch {} XP bis Level {})",
                ctx.author().name,
                p.level,
                p.xp,
                next,
                next - p.xp,
                p.level + 1
            ))
            .await
            .map_err(|e| AppError::subsystem("rank", e))?;
        }
        None => {
            ctx.say("Du hast noch keine XP gesammelt.")
                .await
                .map_err(|e| AppError::subsystem("rank", e))?;
        }
    }
    Ok(())
}

/// `/leaderboard` – shows the top 10 users by XP.
#[poise::command(
    slash_command,
    description_localized("de", "Zeigt die Top-10 XP-Rangliste"),
    description_localized("en-US", "Shows the top 10 XP leaderboard")
)]
pub async fn leaderboard(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);

    let entries = domain::community::leaderboard(pool.as_ref(), guild_id, 10).await?;
    if entries.is_empty() {
        ctx.say("Noch keine XP-Daten vorhanden.")
            .await
            .map_err(|e| AppError::subsystem("leaderboard", e))?;
        return Ok(());
    }

    let mut msg = format!("🏆 **XP-Rangliste – Top {}**\n\n", entries.len());
    for (i, (user_id, xp, level)) in entries.iter().enumerate() {
        msg.push_str(&format!(
            "{}. <@{}> – Level **{}**, {} XP\n",
            i + 1,
            user_id,
            level,
            xp
        ));
    }
    ctx.say(msg)
        .await
        .map_err(|e| AppError::subsystem("leaderboard", e))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Giveaway commands
// ---------------------------------------------------------------------------

/// `/giveaway-start` – starts a giveaway with a 🎉 join button.
#[poise::command(
    slash_command,
    description_localized("de", "Startet ein Giveaway"),
    description_localized("en-US", "Starts a giveaway"),
    required_permissions = "MANAGE_MESSAGES"
)]
pub async fn giveaway_start(
    ctx: Context<'_>,
    #[description = "Preis"] prize: String,
    #[description = "Anzahl Gewinner"] winners: u64,
    #[description = "Dauer in Minuten"] duration_min: u64,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_id = uid(ctx.channel_id().get())?;
    let creator_id = uid(ctx.author().id.get())?;

    let mins = i64::try_from(duration_min)
        .map_err(|_| AppError::Config("duration out of range".into()))?;
    let ends_at = chrono::Utc::now()
        + chrono::Duration::try_minutes(mins)
            .ok_or_else(|| AppError::Config("invalid duration".into()))?;
    let ends_str = ends_at.to_rfc3339();

    let gid = domain::community::create_giveaway(
        pool.as_ref(),
        guild_id,
        channel_id,
        &prize,
        i64::try_from(winners).map_err(|_| AppError::Config("winners out of range".into()))?,
        &ends_str,
        creator_id,
    )
    .await?;

    let guild_name = ctx
        .guild()
        .map(|g| g.name.clone())
        .unwrap_or_else(|| "Server".to_string());
    let components: Vec<serenity::CreateActionRow> =
        vec![serenity::CreateActionRow::Buttons(vec![
            serenity::CreateButton::new(format!("gw_enter:{}", gid))
                .label("Teilnehmen")
                .style(serenity::ButtonStyle::Success)
                .emoji('🎉'),
        ])];
    let reply = poise::CreateReply::default()
        .content(format!(
            "🎉 **GIVEAWAY – {}**\n\n🎁 Preis: **{}**\n👥 Gewinner: **{}**\n⏰ Endet: <t:{}:R>\n\nKlicke auf 🎉 um teilzunehmen!",
            guild_name,
            prize,
            winners,
            ends_at.timestamp()
        ))
        .components(components);
    let msg = ctx
        .send(reply)
        .await
        .map_err(|e| AppError::subsystem("giveaway-start", e))?
        .into_message()
        .await
        .map_err(|e| AppError::subsystem("giveaway-start", e))?;

    domain::community::set_giveaway_message(pool.as_ref(), gid, msg.id.get() as i64).await?;
    info!(giveaway_id = gid, "giveaway started");
    Ok(())
}

/// `/giveaway-end` – ends a giveaway and picks winners.
#[poise::command(
    slash_command,
    description_localized("de", "Beendet ein Giveaway und zieht Gewinner"),
    description_localized("en-US", "Ends a giveaway and picks winners"),
    required_permissions = "MANAGE_MESSAGES"
)]
pub async fn giveaway_end(
    ctx: Context<'_>,
    #[description = "Giveaway-ID"] giveaway_id: i64,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);

    let winners = domain::community::draw_giveaway(pool.as_ref(), guild_id, giveaway_id).await?;
    if winners.is_empty() {
        ctx.say("Keine Teilnehmer am Giveaway.")
            .await
            .map_err(|e| AppError::subsystem("giveaway-end", e))?;
    } else {
        let names: Vec<String> = winners.iter().map(|id| format!("<@{}>", id)).collect();
        ctx.say(format!(
            "🎉 Giveaway beendet! Gewinner: {}",
            names.join(", ")
        ))
        .await
        .map_err(|e| AppError::subsystem("giveaway-end", e))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Poll commands
// ---------------------------------------------------------------------------

/// `/poll` – creates a poll with up to 5 options.
#[poise::command(
    slash_command,
    description_localized("de", "Erstellt eine Umfrage"),
    description_localized("en-US", "Creates a poll")
)]
pub async fn poll(
    ctx: Context<'_>,
    #[description = "Frage"] question: String,
    #[description = "Option 1"] opt1: String,
    #[description = "Option 2"] opt2: String,
    #[description = "Option 3 (optional)"] opt3: Option<String>,
    #[description = "Option 4 (optional)"] opt4: Option<String>,
    #[description = "Option 5 (optional)"] opt5: Option<String>,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);
    let channel_id = uid(ctx.channel_id().get())?;
    let creator_id = uid(ctx.author().id.get())?;

    let mut options: Vec<String> = vec![opt1, opt2];
    if let Some(o) = opt3 {
        options.push(o);
    }
    if let Some(o) = opt4 {
        options.push(o);
    }
    if let Some(o) = opt5 {
        options.push(o);
    }
    if options.len() < 2 {
        return Err(AppError::Config(
            "mindestens 2 Optionen erforderlich".into(),
        ));
    }
    let options_json =
        serde_json::to_string(&options).map_err(|e| AppError::subsystem("poll", e))?;

    let pid = domain::community::create_poll(
        pool.as_ref(),
        guild_id,
        channel_id,
        &question,
        &options_json,
        None,
        creator_id,
        false,
    )
    .await?;

    let mut msg = format!("📊 **Umfrage: {}**\n\n", question);
    for (i, opt) in options.iter().enumerate() {
        msg.push_str(&format!("{} – {}\n", option_emoji(i), opt));
    }
    msg.push_str(&format!(
        "\nReagiere mit {} bis {} um abzustimmen!\n\n🆔 Umfrage-ID: **{}** (beenden mit `/poll-end {}`)",
        option_emoji(0),
        option_emoji(options.len() - 1),
        pid,
        pid
    ));

    ctx.say(msg)
        .await
        .map_err(|e| AppError::subsystem("poll", e))?;
    info!(poll_id = pid, "poll created");
    Ok(())
}

/// Maps an option index to a number-emoji keycap.
fn option_emoji(i: usize) -> &'static str {
    match i {
        0 => "1️⃣",
        1 => "2️⃣",
        2 => "3️⃣",
        3 => "4️⃣",
        _ => "5️⃣",
    }
}

/// `/poll-end` – ends an active poll.
#[poise::command(
    slash_command,
    description_localized("de", "Beendet eine Umfrage"),
    description_localized("en-US", "Ends a poll"),
    required_permissions = "MANAGE_MESSAGES"
)]
pub async fn poll_end(
    ctx: Context<'_>,
    #[description = "Umfrage-ID"] poll_id: i64,
) -> std::result::Result<(), Error> {
    let guild_id = require_enabled(ctx).await?;
    let pool = Arc::clone(&ctx.data().pool);

    if domain::community::end_poll(pool.as_ref(), guild_id, poll_id).await? {
        ctx.say("📊 Umfrage wurde beendet.")
            .await
            .map_err(|e| AppError::subsystem("poll-end", e))?;
    } else {
        ctx.say("Umfrage nicht gefunden oder bereits beendet.")
            .await
            .map_err(|e| AppError::subsystem("poll-end", e))?;
    }
    Ok(())
}
