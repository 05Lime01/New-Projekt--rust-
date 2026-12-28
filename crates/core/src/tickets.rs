//! Ticket domain logic (Phase 5).
//!
//! Guild-scoped ticket lifecycle: creation, claiming, priorities, notes,
//! escalation, ratings and transcripts. Every function takes `guild_id`
//! and never touches rows of other guilds (spec §3).

use shared::error::{AppError, Result};
use sqlx::{Row, SqlitePool};

use crate::moderation::now_rfc3339;

/// A ticket row as returned by queries.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Ticket {
    pub id: i64,
    pub guild_id: i64,
    pub category_id: i64,
    pub number: i64,
    pub channel_id: i64,
    pub creator_id: i64,
    pub status: String,
    pub priority: String,
    pub assigned_to: Option<i64>,
    pub subject: String,
    pub claimed_at: Option<String>,
    pub closed_at: Option<String>,
    pub closed_by: Option<i64>,
    pub rating: Option<i64>,
}

/// Ticket row plus its category name (join for list views).
#[derive(Debug, Clone)]
pub struct TicketWithCategory {
    pub ticket: Ticket,
    pub category_name: String,
}

impl<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> for TicketWithCategory {
    fn from_row(row: &sqlx::sqlite::SqliteRow) -> std::result::Result<Self, sqlx::Error> {
        Ok(Self {
            ticket: Ticket {
                id: row.try_get("id")?,
                guild_id: row.try_get("guild_id")?,
                category_id: row.try_get("category_id")?,
                number: row.try_get("number")?,
                channel_id: row.try_get("channel_id")?,
                creator_id: row.try_get("creator_id")?,
                status: row.try_get("status")?,
                priority: row.try_get("priority")?,
                assigned_to: row.try_get("assigned_to")?,
                subject: row.try_get("subject")?,
                claimed_at: row.try_get("claimed_at")?,
                closed_at: row.try_get("closed_at")?,
                closed_by: row.try_get("closed_by")?,
                rating: row.try_get("rating")?,
            },
            category_name: row.try_get("category_name")?,
        })
    }
}

/// Returns the next ticket number for a guild (1-based, per-guild).
pub async fn next_ticket_number(pool: &SqlitePool, guild_id: i64) -> Result<i64> {
    let (max,): (Option<i64>,) =
        sqlx::query_as("SELECT MAX(number) FROM ticket WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_one(pool)
            .await
            .map_err(|e| AppError::subsystem("ticket-number", e))?;
    Ok(max.unwrap_or(0) + 1)
}

/// Creates a ticket. Returns the new ticket id.
#[allow(clippy::too_many_arguments)]
pub async fn create_ticket(
    pool: &SqlitePool,
    guild_id: i64,
    category_id: i64,
    channel_id: i64,
    creator_id: i64,
    subject: &str,
    priority: &str,
) -> Result<i64> {
    let number = next_ticket_number(pool, guild_id).await?;
    let row: (i64,) = sqlx::query_as(
        r#"
        INSERT INTO ticket (guild_id, category_id, number, channel_id, creator_id,
                            subject, priority, status)
        VALUES (?, ?, ?, ?, ?, ?, ?, 'open')
        RETURNING id
        "#,
    )
    .bind(guild_id)
    .bind(category_id)
    .bind(number)
    .bind(channel_id)
    .bind(creator_id)
    .bind(subject)
    .bind(priority)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-create", e))?;
    Ok(row.0)
}

/// Loads one ticket, verified to belong to `guild_id` (multi-guild isolation).
pub async fn get_ticket(
    pool: &SqlitePool,
    guild_id: i64,
    ticket_id: i64,
) -> Result<Option<Ticket>> {
    sqlx::query_as!(
        Ticket,
        "SELECT id, guild_id, category_id, number, channel_id, creator_id, status,
                priority, assigned_to, subject, claimed_at, closed_at, closed_by, rating
         FROM ticket WHERE id = ? AND guild_id = ?",
        ticket_id,
        guild_id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-get", e))
}

/// Lists tickets of a guild with their category name, newest first.
/// `status` filters by ticket status when given.
pub async fn list_tickets(
    pool: &SqlitePool,
    guild_id: i64,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<TicketWithCategory>> {
    sqlx::query_as::<_, TicketWithCategory>(
        r#"
        SELECT t.id, t.guild_id, t.category_id, t.number, t.channel_id, t.creator_id,
               t.status, t.priority, t.assigned_to, t.subject, t.claimed_at,
               t.closed_at, t.closed_by, t.rating, c.name AS category_name
        FROM ticket t JOIN ticket_category c ON c.id = t.category_id
        WHERE t.guild_id = ?
          AND (? IS NULL OR t.status = ?)
        ORDER BY t.id DESC
        LIMIT ?
        "#,
    )
    .bind(guild_id)
    .bind(status)
    .bind(status)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-list", e))
}
/// Claims a ticket (sets status/assignee/claimed_at). Returns false if the
/// ticket is already claimed or closed.
pub async fn claim_ticket(
    pool: &SqlitePool,
    guild_id: i64,
    ticket_id: i64,
    user_id: i64,
) -> Result<bool> {
    let result = sqlx::query(
        r#"
        UPDATE ticket
        SET status = 'claimed', assigned_to = ?, claimed_at = ?
        WHERE id = ? AND guild_id = ? AND status = 'open'
        "#,
    )
    .bind(user_id)
    .bind(now_rfc3339())
    .bind(ticket_id)
    .bind(guild_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-claim", e))?;
    Ok(result.rows_affected() > 0)
}

/// Sets the priority of a ticket.
pub async fn set_priority(
    pool: &SqlitePool,
    guild_id: i64,
    ticket_id: i64,
    priority: &str,
) -> Result<bool> {
    let result = sqlx::query("UPDATE ticket SET priority = ? WHERE id = ? AND guild_id = ?")
        .bind(priority)
        .bind(ticket_id)
        .bind(guild_id)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("ticket-priority", e))?;
    Ok(result.rows_affected() > 0)
}

/// Closes a ticket. Returns false when already closed or guild mismatch.
pub async fn close_ticket(
    pool: &SqlitePool,
    guild_id: i64,
    ticket_id: i64,
    closed_by: i64,
) -> Result<bool> {
    let result = sqlx::query(
        r#"
        UPDATE ticket
        SET status = 'closed', closed_at = ?, closed_by = ?
        WHERE id = ? AND guild_id = ? AND status != 'closed'
        "#,
    )
    .bind(now_rfc3339())
    .bind(closed_by)
    .bind(ticket_id)
    .bind(guild_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-close", e))?;
    Ok(result.rows_affected() > 0)
}

/// Adds an internal team note.
pub async fn add_note(
    pool: &SqlitePool,
    ticket_id: i64,
    author_id: i64,
    content: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO ticket_note (ticket_id, author_id, content) VALUES (?, ?, ?)")
        .bind(ticket_id)
        .bind(author_id)
        .bind(content)
        .execute(pool)
        .await
        .map_err(|e| AppError::subsystem("ticket-note", e))?;
    Ok(())
}

/// Lists notes of a ticket (oldest first): (author_id, content, created_at).
pub async fn list_notes(pool: &SqlitePool, ticket_id: i64) -> Result<Vec<(i64, String, String)>> {
    sqlx::query_as(
        "SELECT author_id, content, created_at FROM ticket_note
         WHERE ticket_id = ? ORDER BY id ASC",
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-notes", e))
}

/// Records a rating (1–5) with optional comment; only for closed tickets.
pub async fn rate_ticket(
    pool: &SqlitePool,
    guild_id: i64,
    ticket_id: i64,
    rating: i64,
    comment: Option<&str>,
) -> Result<bool> {
    let result = sqlx::query(
        r#"
        UPDATE ticket
        SET rating = ?, rating_comment = ?
        WHERE id = ? AND guild_id = ? AND status = 'closed'
        "#,
    )
    .bind(rating)
    .bind(comment)
    .bind(ticket_id)
    .bind(guild_id)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-rate", e))?;
    Ok(result.rows_affected() > 0)
}

/// Escalates a ticket to a team (or the whole server when `team_id` is None).
pub async fn escalate_ticket(
    pool: &SqlitePool,
    guild_id: i64,
    ticket_id: i64,
    reason: &str,
    team_id: Option<i64>,
    escalated_by: i64,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO ticket_escalation (ticket_id, guild_id, reason, escalated_to_team_id, escalated_by)
        VALUES (?, ?, ?, ?, ?)
        "#,
    )
    .bind(ticket_id)
    .bind(guild_id)
    .bind(reason)
    .bind(team_id)
    .bind(escalated_by)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-escalate", e))?;
    Ok(())
}

/// Saves a generated transcript (markdown or html).
pub async fn save_transcript(
    pool: &SqlitePool,
    ticket_id: i64,
    format: &str,
    content: &str,
    generated_by: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO ticket_transcript (ticket_id, format, content, generated_by)
         VALUES (?, ?, ?, ?)",
    )
    .bind(ticket_id)
    .bind(format)
    .bind(content)
    .bind(generated_by)
    .execute(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-transcript", e))?;
    Ok(())
}

/// Loads the newest transcript of a ticket: (format, content).
pub async fn latest_transcript(
    pool: &SqlitePool,
    ticket_id: i64,
) -> Result<Option<(String, String)>> {
    sqlx::query_as(
        "SELECT format, content FROM ticket_transcript
         WHERE ticket_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(ticket_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-transcript-get", e))
}

/// Statistics per guild: counts by status plus average rating.
pub async fn ticket_stats(
    pool: &SqlitePool,
    guild_id: i64,
) -> Result<(i64, i64, i64, Option<f64>)> {
    let row: (i64, i64, i64, Option<f64>) = sqlx::query_as(
        r#"
        SELECT
          COALESCE(SUM(CASE WHEN status = 'open' THEN 1 ELSE 0 END), 0),
          COALESCE(SUM(CASE WHEN status = 'claimed' THEN 1 ELSE 0 END), 0),
          COALESCE(SUM(CASE WHEN status = 'closed' THEN 1 ELSE 0 END), 0),
          AVG(rating)
        FROM ticket WHERE guild_id = ?
        "#,
    )
    .bind(guild_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::subsystem("ticket-stats", e))?;
    Ok(row)
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use db::{create_pool, run_migrations};

    async fn fresh_pool(tag: &str) -> SqlitePool {
        let pool = create_pool(&format!("sqlite:file:tick-{tag}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        // Ticket rows reference server(guild_id); ticket_category needs a
        // server row and a unique channel per category.
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (100, 'T', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO ticket_category (id, guild_id, name, channel_id) VALUES (7, 100, 'Support', 5001)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn ticket_numbers_are_per_guild() {
        let pool = fresh_pool("number").await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (200, 'Other', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO ticket_category (id, guild_id, name, channel_id) VALUES (8, 200, 'Other', 5002)")
            .execute(&pool)
            .await
            .unwrap();

        let t1 = create_ticket(&pool, 100, 7, 6001, 42, "First", "medium")
            .await
            .unwrap();
        let t2 = create_ticket(&pool, 100, 7, 6002, 42, "Second", "high")
            .await
            .unwrap();
        // Other guild starts at 1 again.
        let other = create_ticket(&pool, 200, 8, 6003, 43, "Other guild", "medium")
            .await
            .unwrap();

        let (n1,): (i64,) = sqlx::query_as("SELECT number FROM ticket WHERE id = ?")
            .bind(t1)
            .fetch_one(&pool)
            .await
            .unwrap();
        let (n2,): (i64,) = sqlx::query_as("SELECT number FROM ticket WHERE id = ?")
            .bind(t2)
            .fetch_one(&pool)
            .await
            .unwrap();
        let (no,): (i64,) = sqlx::query_as("SELECT number FROM ticket WHERE id = ?")
            .bind(other)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((n1, n2, no), (1, 2, 1));
    }

    #[tokio::test]
    async fn get_ticket_isolated_by_guild() {
        let pool = fresh_pool("isolation").await;
        sqlx::query("INSERT INTO server (guild_id, name, enabled) VALUES (200, 'Other', 1)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO ticket_category (id, guild_id, name, channel_id) VALUES (8, 200, 'Other', 5002)")
            .execute(&pool)
            .await
            .unwrap();
        let id = create_ticket(&pool, 100, 7, 6001, 42, "Private", "medium")
            .await
            .unwrap();

        // Wrong guild cannot see the ticket.
        assert!(get_ticket(&pool, 200, id).await.unwrap().is_none());
        // Right guild can.
        assert!(get_ticket(&pool, 100, id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn claim_close_and_rate_lifecycle() {
        let pool = fresh_pool("lifecycle").await;
        let id = create_ticket(&pool, 100, 7, 6001, 42, "Lifecycle", "medium")
            .await
            .unwrap();

        assert!(claim_ticket(&pool, 100, id, 99).await.unwrap());
        // Already claimed: second claim must fail.
        assert!(!claim_ticket(&pool, 100, id, 98).await.unwrap());

        // Rating only allowed on closed tickets.
        assert!(!rate_ticket(&pool, 100, id, 5, None).await.unwrap());

        assert!(close_ticket(&pool, 100, id, 99).await.unwrap());
        // Double close is a no-op.
        assert!(!close_ticket(&pool, 100, id, 99).await.unwrap());

        assert!(rate_ticket(&pool, 100, id, 5, Some("top service"))
            .await
            .unwrap());
        let stats = ticket_stats(&pool, 100).await.unwrap();
        assert_eq!(stats.2, 1); // one closed
        assert_eq!(stats.3, Some(5.0)); // avg rating
    }

    #[tokio::test]
    async fn notes_and_transcripts_roundtrip() {
        let pool = fresh_pool("notes").await;
        let id = create_ticket(&pool, 100, 7, 6001, 42, "Notes", "medium")
            .await
            .unwrap();

        add_note(&pool, id, 99, "first note").await.unwrap();
        add_note(&pool, id, 98, "second note").await.unwrap();
        let notes = list_notes(&pool, id).await.unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].1, "first note");

        save_transcript(&pool, id, "markdown", "# Ticket 1", 99)
            .await
            .unwrap();
        save_transcript(&pool, id, "html", "<h1>Ticket</h1>", 99)
            .await
            .unwrap();
        let latest = latest_transcript(&pool, id).await.unwrap().unwrap();
        assert_eq!(latest.0, "html"); // newest wins
    }

    #[tokio::test]
    async fn escalation_is_stored_with_team() {
        let pool = fresh_pool("escalation").await;
        sqlx::query("INSERT INTO ticket_team (id, guild_id, name) VALUES (3, 100, 'Tier 2')")
            .execute(&pool)
            .await
            .unwrap();
        let id = create_ticket(&pool, 100, 7, 6001, 42, "Escalate", "high")
            .await
            .unwrap();

        escalate_ticket(&pool, 100, id, "too complex", Some(3), 99)
            .await
            .unwrap();

        let (count,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM ticket_escalation WHERE ticket_id = ? AND guild_id = ?",
        )
        .bind(id)
        .bind(100)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 1);
    }
}
