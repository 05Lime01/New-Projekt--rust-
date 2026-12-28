//! TempVoice control panel: interactive buttons + modals for channel owners
//! (TempVoice spec §3). Every action is validated server-side: only the
//! registered owner of a temp channel may manage it (spec §6).

use poise::serenity_prelude as serenity;
use sqlx::SqlitePool;
use tracing::info;

use domain::{self, voice::get_temp_owner};
use shared::error::{AppError, Result};

use crate::{Context, Error};

/// Extracts an i64 from a Discord id.
fn uid(id: u64) -> Result<i64> {
    id.try_into()
        .map_err(|_| AppError::Config("id out of range".into()))
}

/// Button custom-id prefix ("tv:<action>:<channel_id>").
const BTN: &str = "tv";
/// Modal custom-id prefix ("tvm:<action>:<channel_id>").
const MODAL: &str = "tvm";

fn btn_id(action: &str, channel_id: i64) -> String {
    format!("{BTN}:{action}:{channel_id}")
}

fn modal_id(action: &str, channel_id: i64) -> String {
    format!("{MODAL}:{action}:{channel_id}")
}

/// Parses "<prefix>:<action>:<channel_id>".
fn parse_id(raw: &str, prefix: &str) -> Option<(String, i64)> {
    let mut parts = raw.split(':');
    if parts.next()? != prefix {
        return None;
    }
    let action = parts.next()?.to_string();
    let channel_id = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((action, channel_id))
}

/// Server-side ownership guard (spec §6): the acting user must own the
/// channel. Returns the guild id on success.
async fn require_owner(pool: &SqlitePool, channel_id: i64, user_id: i64) -> Result<i64> {
    let owner = get_temp_owner(pool, channel_id)
        .await?
        .ok_or_else(|| AppError::Config("unknown temp channel".into()))?;
    if owner != user_id {
        return Err(AppError::Config("not the channel owner".into()));
    }
    let guild_id =
        sqlx::query_as::<_, (i64,)>("SELECT guild_id FROM temp_voice_state WHERE channel_id = ?")
            .bind(channel_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| AppError::subsystem("panel-guild-lookup", e))?
            .map(|(g,)| g)
            .ok_or_else(|| AppError::Config("unknown temp channel".into()))?;
    Ok(guild_id)
}

/// Fetches a cached guild channel.
fn cached_channel(
    ctx: &serenity::Context,
    guild_id: i64,
    channel_id: i64,
) -> Result<serenity::GuildChannel> {
    let gid = serenity::GuildId::new(guild_id as u64);
    ctx.cache
        .guild(gid)
        .and_then(|g| {
            g.channels
                .get(&serenity::ChannelId::new(channel_id as u64))
                .cloned()
        })
        .ok_or_else(|| AppError::Config("channel not cached".into()))
}

/// Builds the control panel component rows for a channel.
fn panel_rows(channel_id: i64) -> Vec<serenity::CreateActionRow> {
    let b = |action: &str, label: &str, emoji: char, style| {
        serenity::CreateButton::new(btn_id(action, channel_id))
            .label(label)
            .emoji(emoji)
            .style(style)
    };
    use serenity::ButtonStyle as S;
    vec![
        serenity::CreateActionRow::Buttons(vec![
            b("rename", "Umbenennen", '✏', S::Primary),
            b("limit", "Limit", '🔢', S::Primary),
            b("lock", "Sperren", '🔒', S::Secondary),
            b("hide", "Verstecken", '👁', S::Secondary),
        ]),
        serenity::CreateActionRow::Buttons(vec![
            b("muteall", "Stumm", '🔇', S::Secondary),
            b("deafenall", "Stumm (Ton)", '🎧', S::Secondary),
            b("transfer", "Besitz", '👑', S::Success),
            b("delete", "Löschen", '🗑', S::Danger),
        ]),
        serenity::CreateActionRow::Buttons(vec![
            b("invite", "Einladen", '➕', S::Success),
            b("blacklist", "Blacklist", '🚫', S::Danger),
            b("unblacklist", "Entblocken", '✅', S::Secondary),
        ]),
    ]
}

/// `/tvpanel` – posts the control panel for the caller's temp voice channel.
#[poise::command(
    slash_command,
    rename = "tvpanel",
    guild_only,
    description_localized("de", "Postet das Control-Panel deines Temp-Kanals"),
    description_localized("en-US", "Posts the control panel of your temp channel")
)]
pub async fn panel(ctx: Context<'_>) -> std::result::Result<(), Error> {
    let guild_id = ctx
        .guild_id()
        .ok_or_else(|| AppError::Config("command must be used in a guild".into()))?
        .get() as i64;
    let pool = ctx.data().pool.as_ref();
    let user_id = uid(ctx.author().id.get())?;

    // The caller must be connected to a temp channel they own.
    let gid = serenity::GuildId::new(guild_id as u64);
    let author = serenity::UserId::new(ctx.author().id.get());
    let voice_channel = ctx
        .serenity_context()
        .cache
        .guild(gid)
        .and_then(|g| g.voice_states.get(&author).and_then(|v| v.channel_id))
        .map(|c| c.get() as i64)
        .ok_or_else(|| AppError::Config("join a temp voice channel first".into()))?;
    require_owner(pool, voice_channel, user_id).await?;

    let name = cached_channel(ctx.serenity_context(), guild_id, voice_channel)
        .map(|c| c.name.clone())
        .unwrap_or_else(|_| format!("Kanal {voice_channel}"));

    ctx.send(
        poise::CreateReply::default()
            .content(format!("🎛️ **Control-Panel – {name}**"))
            .components(panel_rows(voice_channel)),
    )
    .await
    .map_err(|e| AppError::subsystem("panel-post", e))?;
    info!(guild_id, channel_id = voice_channel, "control panel posted");
    Ok(())
}

// ---------------------------------------------------------------------------
// Button interactions
// ---------------------------------------------------------------------------

/// Handles all `tv:` button interactions. Unrelated interactions are ignored.
pub async fn on_interaction(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    interaction: &serenity::Interaction,
) -> Result<()> {
    match interaction {
        serenity::Interaction::Component(ci) => {
            let raw = ci.data.custom_id.clone();
            if !raw.starts_with(&format!("{BTN}:")) {
                return Ok(());
            }
            handle_button(ctx, pool, ci, &raw).await
        }
        serenity::Interaction::Modal(mi) => {
            let raw = mi.data.custom_id.clone();
            if !raw.starts_with(&format!("{MODAL}:")) {
                return Ok(());
            }
            handle_modal(ctx, pool, mi, &raw).await
        }
        _ => Ok(()),
    }
}

async fn handle_button(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    ci: &serenity::ComponentInteraction,
    raw: &str,
) -> Result<()> {
    let (action, channel_id) =
        parse_id(raw, BTN).ok_or_else(|| AppError::Config("malformed button id".into()))?;
    let user_id = uid(ci.user.id.get())?;
    // Server-side ownership check BEFORE any action (spec §6).
    let guild_id = require_owner(pool, channel_id, user_id).await?;

    match action.as_str() {
        // Guild/channel ids are rebuilt per branch from guild_id/channel_id.
        // ---- modal-opening buttons ----
        "rename" | "limit" | "transfer" | "invite" | "blacklist" | "unblacklist" => {
            let (title, label) = match action.as_str() {
                "rename" => ("Kanal umbenennen", "Neuer Kanalname"),
                "limit" => ("Benutzerlimit", "Limit (0–99, 0 = unbegrenzt)"),
                "transfer" => ("Besitz übertragen", "Discord-ID des neuen Besitzers"),
                "invite" => ("Benutzer einladen", "Discord-ID des Benutzers"),
                "blacklist" => ("Blacklist", "Discord-ID des Benutzers"),
                _ => ("Von Blacklist entfernen", "Discord-ID des Benutzers"),
            };
            let modal = serenity::CreateModal::new(modal_id(&action, channel_id), title)
                .components(vec![serenity::CreateActionRow::InputText(
                    serenity::CreateInputText::new(serenity::InputTextStyle::Short, label, "input"),
                )]);
            ci.create_response(ctx, serenity::CreateInteractionResponse::Modal(modal))
                .await
                .map_err(|e| AppError::subsystem("panel-modal", e))?;
            Ok(())
        }
        // ---- direct-action buttons ----
        "lock" => {
            toggle_everyone_deny(ctx, guild_id, channel_id, serenity::Permissions::CONNECT).await?;
            respond(ctx, ci, "🔒 Sperren/Unterspernen angewendet.").await
        }
        "hide" => {
            toggle_everyone_deny(
                ctx,
                guild_id,
                channel_id,
                serenity::Permissions::VIEW_CHANNEL,
            )
            .await?;
            respond(ctx, ci, "👁️ Sichtbarkeit umgeschaltet.").await
        }
        "muteall" => {
            set_voice_state_all(ctx, guild_id, channel_id, user_id, true, false).await?;
            respond(ctx, ci, "🔇 Alle stummgeschaltet.").await
        }
        "deafenall" => {
            set_voice_state_all(ctx, guild_id, channel_id, user_id, false, true).await?;
            respond(ctx, ci, "🎧 Alle taubgeschaltet.").await
        }
        "delete" => {
            delete_channel(ctx, pool, guild_id, channel_id, user_id).await?;
            respond(ctx, ci, "🗑️ Kanal gelöscht.").await
        }
        other => Err(AppError::Config(format!("unknown action {other}"))),
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Ephemeral confirmation for a button interaction.
async fn respond(
    ctx: &serenity::Context,
    ci: &serenity::ComponentInteraction,
    content: &str,
) -> Result<()> {
    ci.create_response(
        ctx,
        serenity::CreateInteractionResponse::Message(
            serenity::CreateInteractionResponseMessage::new()
                .content(content)
                .ephemeral(true),
        ),
    )
    .await
    .map_err(|e| AppError::subsystem("panel-respond", e))
}

/// Ephemeral confirmation for a modal submission.
async fn respond_modal(
    ctx: &serenity::Context,
    mi: &serenity::ModalInteraction,
    content: &str,
) -> Result<()> {
    mi.create_response(
        ctx,
        serenity::CreateInteractionResponse::Message(
            serenity::CreateInteractionResponseMessage::new()
                .content(content)
                .ephemeral(true),
        ),
    )
    .await
    .map_err(|e| AppError::subsystem("panel-modal-respond", e))
}

/// Toggles a deny-bit on the @everyone overwrite of a temp channel
/// (used for lock = CONNECT and hide = VIEW_CHANNEL).
async fn toggle_everyone_deny(
    ctx: &serenity::Context,
    guild_id: i64,
    channel_id: i64,
    perm: serenity::Permissions,
) -> Result<()> {
    let mut channel = cached_channel(ctx, guild_id, channel_id)?;
    let everyone = serenity::GuildId::new(guild_id as u64).everyone_role();
    let current = channel
        .permission_overwrites
        .iter()
        .find(|o| o.kind == serenity::PermissionOverwriteType::Role(everyone))
        .map(|o| o.deny)
        .unwrap_or_default();
    let new_deny = if current.contains(perm) {
        current - perm
    } else {
        current | perm
    };
    channel
        .edit(
            ctx,
            serenity::EditChannel::new().permissions(vec![serenity::PermissionOverwrite {
                allow: serenity::Permissions::empty(),
                deny: new_deny,
                kind: serenity::PermissionOverwriteType::Role(everyone),
            }]),
        )
        .await
        .map_err(|e| AppError::subsystem("panel-perm", e))?;
    Ok(())
}

/// Server-side mute/deafen for every voice occupant of the channel
/// (owner and bots are skipped).
async fn set_voice_state_all(
    ctx: &serenity::Context,
    guild_id: i64,
    channel_id: i64,
    owner_id: i64,
    mute: bool,
    deafen: bool,
) -> Result<()> {
    let gid = serenity::GuildId::new(guild_id as u64);
    let target = serenity::ChannelId::new(channel_id as u64);
    // Collect targets while the cache lock is held, then drop it: the
    // CacheRef is !Send and must not be kept across await points.
    let targets: Vec<serenity::UserId> = ctx
        .cache
        .guild(gid)
        .map(|g| {
            g.voice_states
                .iter()
                .filter(|(user_id, state)| {
                    state.channel_id == Some(target)
                        && user_id.get() as i64 != owner_id
                        && !g.members.get(user_id).map(|m| m.user.bot).unwrap_or(false)
                })
                .map(|(user_id, _)| *user_id)
                .collect()
        })
        .ok_or_else(|| AppError::Config("guild not cached".into()))?;
    for user_id in targets {
        // Best effort: a missing permission must not abort the bulk action.
        let _ = gid
            .edit_member(
                ctx,
                user_id,
                serenity::EditMember::new().mute(mute).deafen(deafen),
            )
            .await;
    }
    Ok(())
}

/// Deletes the channel and cleans up DB state + audit log.
async fn delete_channel(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    guild_id: i64,
    channel_id: i64,
    actor_id: i64,
) -> Result<()> {
    let cid = serenity::ChannelId::new(channel_id as u64);
    cid.delete(&ctx.http)
        .await
        .map_err(|e| AppError::subsystem("panel-delete", e))?;
    domain::voice::remove_temp_channel(pool, channel_id).await?;
    domain::tempvoice::stat_close(pool, guild_id, channel_id, actor_id).await?;
    domain::tempvoice::log_event(
        pool,
        guild_id,
        channel_id,
        "channel_deleted",
        actor_id,
        None,
    )
    .await?;
    info!(
        guild_id,
        channel_id, "temp channel deleted via control panel"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Modal interactions
// ---------------------------------------------------------------------------

async fn handle_modal(
    ctx: &serenity::Context,
    pool: &SqlitePool,
    mi: &serenity::ModalInteraction,
    raw: &str,
) -> Result<()> {
    let (action, channel_id) =
        parse_id(raw, MODAL).ok_or_else(|| AppError::Config("malformed modal id".into()))?;
    let user_id = uid(mi.user.id.get())?;
    let guild_id = require_owner(pool, channel_id, user_id).await?;

    // Read the single text input value.
    let value = mi
        .data
        .components
        .iter()
        .flat_map(|row| row.components.iter())
        .find_map(|c| match c {
            serenity::ActionRowComponent::InputText(t) => t.value.clone(),
            _ => None,
        })
        .unwrap_or_default();
    let value = value.trim().to_string();

    match action.as_str() {
        "rename" => {
            if value.is_empty() || value.chars().count() > 100 {
                return respond_modal(ctx, mi, "❌ Name muss 1–100 Zeichen haben.").await;
            }
            let mut channel = cached_channel(ctx, guild_id, channel_id)?;
            channel
                .edit(ctx, serenity::EditChannel::new().name(&value))
                .await
                .map_err(|e| AppError::subsystem("panel-rename", e))?;
            domain::tempvoice::log_event(
                pool,
                guild_id,
                channel_id,
                "renamed",
                user_id,
                Some(&value),
            )
            .await?;
            respond_modal(ctx, mi, &format!("✏️ Umbenannt zu **{value}**")).await
        }
        "limit" => {
            let limit: u32 = value
                .parse()
                .map_err(|_| AppError::Config("Ungültige Zahl (0–99)".into()))?;
            if limit > 99 {
                return respond_modal(ctx, mi, "❌ Limit muss zwischen 0 und 99 liegen.").await;
            }
            let mut channel = cached_channel(ctx, guild_id, channel_id)?;
            channel
                .edit(ctx, serenity::EditChannel::new().user_limit(limit))
                .await
                .map_err(|e| AppError::subsystem("panel-limit", e))?;
            domain::tempvoice::log_event(
                pool,
                guild_id,
                channel_id,
                "limit_changed",
                user_id,
                Some(&value),
            )
            .await?;
            respond_modal(ctx, mi, &format!("🔢 Benutzerlimit gesetzt: **{limit}**")).await
        }
        "transfer" => {
            let target: u64 = value
                .parse()
                .map_err(|_| AppError::Config("Ungültige Discord-ID".into()))?;
            let gid = serenity::GuildId::new(guild_id as u64);
            // The target must be a member of the guild.
            gid.member(ctx, serenity::UserId::new(target))
                .await
                .map_err(|_| AppError::Config("Benutzer nicht im Server".into()))?;
            domain::voice::register_temp_channel(pool, channel_id, guild_id, target as i64).await?;
            domain::tempvoice::log_event(
                pool,
                guild_id,
                channel_id,
                "owner_transferred",
                user_id,
                Some(&value),
            )
            .await?;
            respond_modal(ctx, mi, &format!("👑 Besitzer übertragen an <@{target}>")).await
        }
        "invite" => {
            let target: u64 = value
                .parse()
                .map_err(|_| AppError::Config("Ungültige Discord-ID".into()))?;
            // Blacklisted users may never be invited (spec §6).
            if domain::tempvoice::blacklist_contains(pool, channel_id, target as i64).await? {
                return respond_modal(ctx, mi, "🚫 Dieser Benutzer ist geblacklistet.").await;
            }
            let mut channel = cached_channel(ctx, guild_id, channel_id)?;
            channel
                .edit(
                    ctx,
                    serenity::EditChannel::new().permissions(vec![serenity::PermissionOverwrite {
                        allow: serenity::Permissions::VIEW_CHANNEL
                            | serenity::Permissions::CONNECT
                            | serenity::Permissions::SPEAK,
                        deny: serenity::Permissions::empty(),
                        kind: serenity::PermissionOverwriteType::Member(serenity::UserId::new(
                            target,
                        )),
                    }]),
                )
                .await
                .map_err(|e| AppError::subsystem("panel-invite", e))?;
            domain::tempvoice::log_event(
                pool,
                guild_id,
                channel_id,
                "user_invited",
                user_id,
                Some(&value),
            )
            .await?;
            respond_modal(ctx, mi, &format!("➕ <@{target}> wurde eingeladen.")).await
        }
        "blacklist" => {
            let target: u64 = value
                .parse()
                .map_err(|_| AppError::Config("Ungültige Discord-ID".into()))?;
            domain::tempvoice::blacklist_add(pool, guild_id, channel_id, target as i64).await?;
            domain::tempvoice::log_event(
                pool,
                guild_id,
                channel_id,
                "user_blacklisted",
                user_id,
                Some(&value),
            )
            .await?;
            respond_modal(ctx, mi, &format!("🚫 <@{target}> wurde geblacklistet.")).await
        }
        _ => {
            // unblacklist
            let target: u64 = value
                .parse()
                .map_err(|_| AppError::Config("Ungültige Discord-ID".into()))?;
            let removed =
                domain::tempvoice::blacklist_remove(pool, channel_id, target as i64).await?;
            domain::tempvoice::log_event(
                pool,
                guild_id,
                channel_id,
                "user_unblacklisted",
                user_id,
                Some(&value),
            )
            .await?;
            let msg = if removed {
                format!("✅ <@{target}> wurde von der Blacklist entfernt.")
            } else {
                format!("ℹ️ <@{target}> war nicht geblacklistet.")
            };
            respond_modal(ctx, mi, &msg).await
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn parses_button_and_modal_ids() {
        let (action, ch) = parse_id("tv:rename:123456", BTN).unwrap();
        assert_eq!(action, "rename");
        assert_eq!(ch, 123456);
        let (action, ch) = parse_id("tvm:limit:789", MODAL).unwrap();
        assert_eq!(action, "limit");
        assert_eq!(ch, 789);
    }

    #[test]
    fn rejects_foreign_and_malformed_ids() {
        // Wrong prefix must not match.
        assert!(parse_id("tvm:rename:1", BTN).is_none());
        assert!(parse_id("tv:rename:1", MODAL).is_none());
        // Malformed shapes.
        assert!(parse_id("tv:rename", BTN).is_none());
        assert!(parse_id("tv:rename:abc", BTN).is_none());
        assert!(parse_id("tv:a:b:c", BTN).is_none());
    }

    #[test]
    fn builds_ids_with_expected_format() {
        assert_eq!(btn_id("lock", 42), "tv:lock:42");
        assert_eq!(modal_id("rename", 42), "tvm:rename:42");
    }

    #[test]
    fn panel_rows_have_three_button_rows() {
        let rows = panel_rows(99);
        assert_eq!(rows.len(), 3);
    }
}
