//! Ticket management endpoints (Phase 5).
//!
//! `GET /api/v1/servers/{guild_id}/tickets` lists tickets of one guild with
//! statistics; `GET .../tickets/{ticket_id}` returns one ticket with notes
//! and escalations. All endpoints are RBAC-protected via `ensure_access`
//! and never touch data of other guilds (spec §3, §5).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use domain::tickets::{get_ticket, list_notes, list_tickets, ticket_stats};

use crate::servers::ensure_access;
use crate::{AppState, Session};

/// Optional query parameters for the ticket list.
#[derive(Debug, Deserialize)]
pub struct TicketQuery {
    /// Filter by status: `open`, `claimed` or `closed`.
    pub status: Option<String>,
    /// Maximum number of tickets to return (default 50, max 200).
    pub limit: Option<i64>,
}

/// Lists tickets of one guild plus statistics.
pub async fn list_guild_tickets(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path(guild_id): Path<i64>,
    Query(query): Query<TicketQuery>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let status = query
        .status
        .as_deref()
        .filter(|s| matches!(*s, "open" | "claimed" | "closed"));
    let limit = query.limit.unwrap_or(50).clamp(1, 200);

    let tickets = match list_tickets(pool, guild_id, status, limit).await {
        Ok(tickets) => tickets,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let (open, claimed, closed, avg_rating) = match ticket_stats(pool, guild_id).await {
        Ok(stats) => stats,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let payload = json!({
        "tickets": tickets.iter().map(|row| json!({
            "id": row.ticket.id,
            "guild_id": row.ticket.guild_id,
            "category_id": row.ticket.category_id,
            "number": row.ticket.number,
            "channel_id": row.ticket.channel_id,
            "creator_id": row.ticket.creator_id,
            "status": row.ticket.status,
            "priority": row.ticket.priority,
            "assigned_to": row.ticket.assigned_to,
            "subject": row.ticket.subject,
            "claimed_at": row.ticket.claimed_at,
            "closed_at": row.ticket.closed_at,
            "rating": row.ticket.rating,
            "category_name": row.category_name,
        })).collect::<Vec<_>>(),
        "stats": {
            "open": open,
            "claimed": claimed,
            "closed": closed,
            "average_rating": avg_rating,
        },
    });

    (StatusCode::OK, Json(payload)).into_response()
}

/// Returns one ticket with its notes and open escalations.
pub async fn get_ticket_detail(
    Session(user_id): Session,
    State(state): State<AppState>,
    Path((guild_id, ticket_id)): Path<(i64, i64)>,
) -> Response {
    let pool = state.pool.as_ref();

    if let Some(response) = ensure_access(&state, pool, user_id, guild_id).await {
        return response;
    }

    let ticket = match get_ticket(pool, guild_id, ticket_id).await {
        Ok(Some(ticket)) => ticket,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "ticket not found" })),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let notes = list_notes(pool, ticket_id).await.unwrap_or_default();
    let escalations: Vec<(String, i64, Option<i64>, String)> = sqlx::query_as(
        r#"
        SELECT reason, escalated_by, escalated_to_team_id, created_at
        FROM ticket_escalation
        WHERE ticket_id = ?
        ORDER BY id DESC
        "#,
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let payload = json!({
        "ticket": {
            "id": ticket.id,
            "guild_id": ticket.guild_id,
            "category_id": ticket.category_id,
            "number": ticket.number,
            "channel_id": ticket.channel_id,
            "creator_id": ticket.creator_id,
            "status": ticket.status,
            "priority": ticket.priority,
            "assigned_to": ticket.assigned_to,
            "subject": ticket.subject,
            "claimed_at": ticket.claimed_at,
            "closed_at": ticket.closed_at,
            "closed_by": ticket.closed_by,
            "rating": ticket.rating,
        },
        "notes": notes.iter().map(|(author, content, created)| json!({
            "author_id": author,
            "content": content,
            "created_at": created,
        })).collect::<Vec<_>>(),
        "escalations": escalations.iter().map(|(reason, by, team, created)| json!({
            "reason": reason,
            "escalated_by": by,
            "escalated_to_team_id": team,
            "created_at": created,
        })).collect::<Vec<_>>(),
    });

    (StatusCode::OK, Json(payload)).into_response()
}
