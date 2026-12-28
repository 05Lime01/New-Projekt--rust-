//! Discord bot connection built on serenity + poise.
//!
//! Phase 2 provides the connection skeleton with a single `/ping` smoke-test
//! command. Feature commands (moderation, tickets, community) are added in
//! later phases.

pub mod community;
pub mod moderation;
pub mod panel;
pub mod security;
pub mod tickets;
pub mod voice;

use std::sync::Arc;

use poise::serenity_prelude as serenity;
use sqlx::SqlitePool;
use tracing::info;

use shared::error::{AppError, Result};

/// Shared data available to all command handlers.
pub struct Data {
    /// Database connection pool.
    pub pool: Arc<SqlitePool>,
    /// In-memory security detection state (Phase 4).
    pub security: Arc<security::SecurityState>,
}

/// Error type used by poise command handlers.
pub type Error = AppError;

/// Command context shorthand.
pub type Context<'a> = poise::Context<'a, Data, Error>;

/// Smoke-test command verifying the bot connection end to end.
#[poise::command(
    slash_command,
    description_localized("de", "Bot-Erreichbarkeit prüfen"),
    description_localized("en-US", "Check bot responsiveness")
)]
async fn ping(ctx: Context<'_>) -> std::result::Result<(), Error> {
    ctx.say("Pong!")
        .await
        .map_err(|e| AppError::subsystem("bot-ping", e))?;
    Ok(())
}

/// Registers a guild the bot is present in as **inactive**.
///
/// Per spec §3, new servers are never auto-activated: they show up in the
/// dashboard with `enabled = 0` until the bot owner enables them there.
/// Re-registration (e.g. after a bot restart) only refreshes the name and
/// never touches the enabled flag.
pub async fn register_guild(pool: &SqlitePool, guild_id: i64, name: &str) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO server (guild_id, name, enabled)
        VALUES (?, ?, 0)
        ON CONFLICT (guild_id) DO UPDATE SET name = excluded.name
        "#,
    )
    .bind(guild_id)
    .bind(name)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("bot-guild-register", e))?;
    info!(
        guild_id,
        "guild registered (inactive until owner enables it)"
    );
    Ok(())
}

/// Builds the poise framework with all registered commands.
///
/// The database pool is captured by the setup closure and handed to every
/// command invocation via [`Data`].
#[must_use]
pub fn build_framework(pool: Arc<SqlitePool>) -> poise::Framework<Data, Error> {
    let security = security::SecurityState::new();
    poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: vec![
                ping(),
                moderation::ban(),
                moderation::kick(),
                moderation::timeout(),
                moderation::warn(),
                moderation::warns(),
                moderation::note(),
                security::whitelist_add(),
                security::whitelist_remove(),
                security::whitelist_list(),
                security::lockdown(),
                tickets::open(),
                tickets::claim(),
                tickets::close(),
                tickets::priority(),
                tickets::note(),
                tickets::escalate(),
                tickets::rate(),
                tickets::transcript(),
                community::rank(),
                community::leaderboard(),
                community::giveaway_start(),
                community::giveaway_end(),
                community::poll(),
                community::poll_end(),
                voice::settings(),
                voice::create(),
                voice::delete(),
                panel::panel(),
            ],
            event_handler: |_ctx, event| {
                Box::pin(async move {
                    // Data (pool + security state) is reachable via the
                    // framework context, so the handler stays a plain fn.
                    let http = &_ctx.serenity_context.http;
                    let pool = _ctx.user_data.pool.as_ref();
                    let security = _ctx.user_data.security.as_ref();
                    match event {
                        serenity::FullEvent::GuildCreate { guild, .. } => {
                            let guild_id = i64::try_from(guild.id.get())
                                .map_err(|_| AppError::Config("guild id out of range".into()))?;
                            register_guild(pool, guild_id, &guild.name).await?;
                        }
                        serenity::FullEvent::Message { new_message } => {
                            // Security detection must never break the gateway.
                            if let Err(e) =
                                security::on_message(security, pool, http, new_message).await
                            {
                                tracing::error!(error = %e, "message security check failed");
                            }
                        }
                        serenity::FullEvent::GuildMemberAddition { new_member } => {
                            if let Err(e) = security::on_member_add(
                                security,
                                pool,
                                http,
                                new_member.guild_id.get(),
                                new_member,
                            )
                            .await
                            {
                                tracing::error!(error = %e, "member security check failed");
                            }
                        }
                        serenity::FullEvent::VoiceStateUpdate { old, new } => {
                            tracing::debug!(
                                channel_id = new.channel_id.map(|c| c.get()),
                                user_id = new.user_id.get(),
                                "voice state update received"
                            );
                            // Auto-create temp voice channels when a member
                            // joins the guild's trigger channel (Phase 6.2).
                            if let Err(e) =
                                voice::on_voice_state_trigger(_ctx.serenity_context, pool, new)
                                    .await
                            {
                                tracing::error!(error = %e, "voice trigger failed");
                            }
                            // Auto-delete empty temp channels when a member
                            // leaves one (Phase 6).
                            if let Some(old_state) = old.as_ref() {
                                if let Some(old_guild) = old_state.guild_id {
                                    let old_guild_id = old_guild.get() as i64;
                                    if let Err(e) = voice::on_voice_state_leave(
                                        _ctx.serenity_context,
                                        pool,
                                        old_guild_id,
                                        old_state,
                                    )
                                    .await
                                    {
                                        tracing::error!(error = %e, "voice leave check failed");
                                    }
                                }
                            }
                        }
                        serenity::FullEvent::InteractionCreate { interaction } => {
                            // TempVoice control panel buttons + modals.
                            // Failures are logged, never propagated: the
                            // gateway must stay alive (spec: no swallowed
                            // errors, but no crash either).
                            if let Err(e) =
                                panel::on_interaction(_ctx.serenity_context, pool, interaction)
                                    .await
                            {
                                tracing::error!(error = %e, "panel interaction failed");
                            }
                        }
                        _ => {}
                    }
                    Ok(())
                })
            },
            ..Default::default()
        })
        .setup(move |ctx, _ready, framework| {
            let pool = Arc::clone(&pool);
            let security = Arc::clone(&security);
            Box::pin(async move {
                // Publish bot availability for the monitoring endpoint.
                shared::metrics::set_bot_connected();
                poise::builtins::register_globally(ctx, &framework.options().commands)
                    .await
                    .map_err(|e| AppError::subsystem("bot-commands", e))?;
                Ok(Data { pool, security })
            })
        })
        .build()
}

/// Connects to Discord and runs the bot until shutdown.
///
/// Intended to be spawned as a task; errors are returned for the caller
/// (the coordinator) to log and report, never silently swallowed.
pub async fn run(token: &str, pool: Arc<SqlitePool>) -> Result<()> {
    // `non_privileged()` alone would miss voice events; GUILD_VOICE_STATES is
    // required for the join-to-create temp channel trigger (Phase 6.2).
    let intents =
        serenity::GatewayIntents::non_privileged() | serenity::GatewayIntents::GUILD_VOICE_STATES;

    let mut client = serenity::ClientBuilder::new(token, intents)
        .framework(build_framework(pool))
        .await
        .map_err(|e| AppError::subsystem("bot-client", e))?;

    info!("connecting to discord");
    client
        .start()
        .await
        .map_err(|e| AppError::subsystem("bot", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    fn dummy_pool() -> Arc<SqlitePool> {
        // Pool construction is lazy; no connection is opened here.
        Arc::new(
            SqlitePoolOptions::new()
                .max_connections(1)
                .connect_lazy("sqlite::memory:")
                .expect("lazy pool builds without connecting"),
        )
    }

    #[tokio::test]
    async fn framework_builds_with_ping_command() {
        let framework = build_framework(dummy_pool());
        assert_eq!(framework.options().commands.len(), 29);
        assert_eq!(framework.options().commands[0].name, "ping");
    }
}
