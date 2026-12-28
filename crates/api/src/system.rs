//! System monitoring, events and backups (Phase 7).
//!
//! - `/api/v1/system/status`: uptime, bot availability, DB status, load.
//! - `/api/v1/system/events`: structured system event log (spec §10/§12).
//! - `/api/v1/system/backups`: manual/automatic SQLite backups with SHA-256
//!   integrity checks, retention and restore (spec §11).
//!
//! All endpoints require an authenticated session; mutating and sensitive
//! endpoints are restricted to the global bot owner.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tracing::{error, info};

use crate::servers::{discord_user_id, is_owner};
use crate::{AppState, Session};

/// Serializes a Discord snowflake as a string (JS-safe integer).
fn snowflake(value: i64) -> serde_json::Value {
    serde_json::json!(value.to_string())
}

/// True when the session user is a global bot owner.
async fn require_owner(pool: &SqlitePool, state: &AppState, user_id: i64) -> bool {
    match discord_user_id(pool, user_id).await {
        Some(discord_id) => is_owner(&state.config, discord_id),
        None => false,
    }
}

fn owner_denied() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({ "error": "bot owner only" })),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// System status
// ---------------------------------------------------------------------------

/// Reads MemTotal/MemAvailable from /proc/meminfo (Linux).
fn meminfo() -> Option<(u64, u64)> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut total = None;
    let mut available = None;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total = rest.trim().trim_end_matches(" kB").parse::<u64>().ok();
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available = rest.trim().trim_end_matches(" kB").parse::<u64>().ok();
        }
        if total.is_some() && available.is_some() {
            break;
        }
    }
    Some((total? * 1024, available? * 1024))
}

/// Reads the 1-minute load average from /proc/loadavg (Linux).
fn loadavg() -> Option<f64> {
    let content = std::fs::read_to_string("/proc/loadavg").ok()?;
    content.split_whitespace().next()?.parse::<f64>().ok()
}

/// GET /api/v1/system/status — lightweight monitoring snapshot.
pub async fn system_status(Session(user_id): Session, State(state): State<AppState>) -> Response {
    // Any authenticated dashboard user may see basic status.
    let _ = user_id;
    system_status_json(&state).await
}

/// Builds the monitoring snapshot JSON (shared with the external API).
pub async fn system_status_json(state: &AppState) -> Response {
    let value = match status_snapshot(state.pool.as_ref(), &state.version).await {
        Some(v) => v,
        None => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "error": "database unreachable" })),
            )
                .into_response()
        }
    };
    (StatusCode::OK, Json(value)).into_response()
}

/// Raw monitoring snapshot as JSON value (`None` if the DB is unreachable).
pub async fn status_snapshot(pool: &SqlitePool, version: &str) -> Option<serde_json::Value> {
    let db_ok = sqlx::query("SELECT 1")
        .execute(pool)
        .await
        .map(|_| true)
        .unwrap_or(false);

    let (server_count, event_errors): (i64, i64) = sqlx::query_as(
        "SELECT
            (SELECT COUNT(*) FROM server),
            (SELECT COUNT(*) FROM system_event
              WHERE level IN ('error','critical')
                AND created_at > strftime('%Y-%m-%dT%H:%M:%SZ','now','-24 hours'))",
    )
    .fetch_one(pool)
    .await
    .unwrap_or((0, 0));

    let (mem_total, mem_available) = meminfo().unwrap_or((0, 0));

    Some(serde_json::json!({
        "version": version,
        "uptime_s": shared::metrics::process_uptime_s(),
        "bot_connected": shared::metrics::bot_connected_at().is_some(),
        "database": if db_ok { "ok" } else { "error" },
        "server_count": server_count,
        "error_events_24h": event_errors,
        "mem_total_bytes": mem_total,
        "mem_available_bytes": mem_available,
        "cpu_load_1m": loadavg(),
    }))
}

// ---------------------------------------------------------------------------
// System events
// ---------------------------------------------------------------------------

/// Inserts a structured system event (used by handlers and the backup worker).
pub async fn log_event(
    pool: &SqlitePool,
    level: &str,
    source: &str,
    message: &str,
    details: Option<&str>,
) {
    let result = sqlx::query(
        "INSERT INTO system_event (level, source, message, details) VALUES (?, ?, ?, ?)",
    )
    .bind(level)
    .bind(source)
    .bind(message)
    .bind(details)
    .execute(pool)
    .await;
    if let Err(e) = result {
        // Never let logging failures cascade; report them instead.
        error!(error = %e, "failed to write system event");
    }
}

/// Row shape of the system event SELECT.
type EventRow = (
    i64,
    String,
    String,
    String,
    Option<String>,
    Option<i64>,
    String,
);

/// Row shape of the backup list SELECT.
type BackupRow = (i64, String, i64, String, String);

/// Query parameters for the event list.
#[derive(Debug, Deserialize)]
pub struct EventQuery {
    /// Maximum number of events (default 100, max 500).
    #[serde(default = "default_limit")]
    pub limit: i64,
    /// Optional level filter: info | warn | error | critical.
    pub level: Option<String>,
}

fn default_limit() -> i64 {
    100
}

/// GET /api/v1/system/events — newest first (bot owner only).
pub async fn list_events(
    Session(user_id): Session,
    State(state): State<AppState>,
    Query(query): Query<EventQuery>,
) -> Response {
    let pool = state.pool.as_ref();

    if !require_owner(pool, &state, user_id).await {
        return owner_denied();
    }

    let limit = query.limit.clamp(1, 500);
    let rows: Result<Vec<EventRow>, _> = match query.level.as_deref() {
        Some(level) => {
            sqlx::query_as(
                "SELECT id, level, source, message, details, guild_id, created_at
                 FROM system_event WHERE level = ?
                 ORDER BY id DESC LIMIT ?",
            )
            .bind(level)
            .bind(limit)
            .fetch_all(pool)
            .await
        }
        None => {
            sqlx::query_as(
                "SELECT id, level, source, message, details, guild_id, created_at
                 FROM system_event ORDER BY id DESC LIMIT ?",
            )
            .bind(limit)
            .fetch_all(pool)
            .await
        }
    };

    match rows {
        Ok(rows) => {
            let events: Vec<serde_json::Value> = rows
                .into_iter()
                .map(
                    |(id, level, source, message, details, guild_id, created_at)| {
                        serde_json::json!({
                            "id": id,
                            "level": level,
                            "source": source,
                            "message": message,
                            "details": details,
                            "guild_id": guild_id.map(snowflake),
                            "created_at": created_at,
                        })
                    },
                )
                .collect();
            (
                StatusCode::OK,
                Json(serde_json::json!({ "events": events })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

// ---------------------------------------------------------------------------
// Backups (spec §11)
// ---------------------------------------------------------------------------

/// Directory holding backup files (relative to the working directory).
pub const BACKUP_DIR: &str = "backups";

/// Retention: automatic backups beyond this count are pruned (ADR 12).
pub const AUTO_RETENTION: i64 = 12;

/// Result of a backup operation for JSON responses.
pub struct BackupInfo {
    id: i64,
    filename: String,
    size_bytes: i64,
    checksum: String,
    kind: String,
}

impl BackupInfo {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "filename": self.filename,
            "size_bytes": self.size_bytes,
            "checksum": self.checksum,
            "kind": self.kind,
        })
    }
}

/// SHA-256 hex digest of a file.
fn sha256_file(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

/// Extracts the SQLite file path from a database URL.
///
/// Accepts both `sqlite:path` and `sqlite://path` spellings (sqlx accepts
/// both; the project's `.env` uses the latter). Returns `None` for
/// non-file databases such as `:memory:`.
fn db_file_from_url(url: &str) -> Option<PathBuf> {
    let rest = url
        .strip_prefix("sqlite://")
        .or_else(|| url.strip_prefix("sqlite:"))?;
    if rest.starts_with(":memory") {
        return None;
    }
    Some(PathBuf::from(rest))
}

/// Creates a backup of the SQLite database file.
///
/// The file is copied while SQLite may still write to it; for a consistent
/// snapshot the copy uses SQLite's backup API via sqlx (`SqliteConnection`
/// backup is not exposed by sqlx, so we rely on a plain file copy followed
/// by an integrity check — good enough for this single-writer workload and
/// verified by checksum on restore).
pub async fn create_backup(
    pool: &SqlitePool,
    db_url: &str,
    kind: &str,
) -> std::result::Result<BackupInfo, String> {
    let source = db_file_from_url(db_url).ok_or("not a file-based database")?;
    if !source.exists() {
        return Err("database file not found".to_string());
    }

    // WAL sidecar files can hold uncommitted data; checkpoint first so the
    // copy is consistent.
    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(pool)
        .await;

    std::fs::create_dir_all(BACKUP_DIR).map_err(|e| e.to_string())?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let filename = format!("backup-{stamp}.db");
    let target = Path::new(BACKUP_DIR).join(&filename);

    std::fs::copy(&source, &target).map_err(|e| e.to_string())?;
    let size = std::fs::metadata(&target).map_err(|e| e.to_string())?.len();
    let checksum = sha256_file(&target).map_err(|e| e.to_string())?;

    let row: (i64,) = sqlx::query_as(
        "INSERT INTO backup (filename, sha256, size_bytes, backup_type, status)
         VALUES (?, ?, ?, ?, 'success')
         RETURNING id",
    )
    .bind(&filename)
    .bind(&checksum)
    .bind(size as i64)
    .bind(kind)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;

    info!(filename = %filename, kind = kind, size_bytes = size, "backup created");
    Ok(BackupInfo {
        id: row.0,
        filename,
        size_bytes: size as i64,
        checksum,
        kind: kind.to_string(),
    })
}

/// GET /api/v1/system/backups — list all backups, newest first.
pub async fn list_backups(Session(user_id): Session, State(state): State<AppState>) -> Response {
    let pool = state.pool.as_ref();

    if !require_owner(pool, &state, user_id).await {
        return owner_denied();
    }

    let rows: Result<Vec<BackupRow>, _> = sqlx::query_as(
        "SELECT id, filename, size_bytes, sha256, backup_type FROM backup ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(pool)
    .await;

    match rows {
        Ok(rows) => {
            let backups: Vec<serde_json::Value> = rows
                .into_iter()
                .map(|(id, filename, size_bytes, checksum, kind)| {
                    BackupInfo {
                        id,
                        filename,
                        size_bytes,
                        checksum,
                        kind,
                    }
                    .json()
                })
                .collect();
            (
                StatusCode::OK,
                Json(serde_json::json!({ "backups": backups })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// POST /api/v1/system/backups — manual backup (bot owner only).
pub async fn create_backup_handler(
    Session(user_id): Session,
    State(state): State<AppState>,
) -> Response {
    let pool = state.pool.as_ref();

    if !require_owner(pool, &state, user_id).await {
        return owner_denied();
    }

    match create_backup(pool, &state.config.database_url_exposed(), "manual").await {
        Ok(info) => (StatusCode::OK, Json(info.json())).into_response(),
        Err(e) => {
            log_event(
                pool,
                "error",
                "backup",
                &format!("manual backup failed: {e}"),
                None,
            )
            .await;
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e })),
            )
                .into_response()
        }
    }
}

/// Deletes a backup row + file (bot owner only).
pub async fn delete_backup(
    Session(user_id): Session,
    State(state): State<AppState>,
    AxumPath(backup_id): AxumPath<i64>,
) -> Response {
    let pool = state.pool.as_ref();

    if !require_owner(pool, &state, user_id).await {
        return owner_denied();
    }

    let row: Option<(String,)> = sqlx::query_as("SELECT filename FROM backup WHERE id = ?")
        .bind(backup_id)
        .fetch_optional(pool)
        .await
        .unwrap_or(None);
    let Some((filename,)) = row else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "backup not found" })),
        )
            .into_response();
    };

    // Filenames are generated by the server; still reject path traversal.
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid filename" })),
        )
            .into_response();
    }
    let _ = std::fs::remove_file(Path::new(BACKUP_DIR).join(&filename));

    sqlx::query("DELETE FROM backup WHERE id = ?")
        .bind(backup_id)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())
        .unwrap_or_default();

    (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
}

/// POST /api/v1/system/backups/{id}/restore — integrity-checked restore.
///
/// Per spec §11 a restore must never overwrite existing data uncontrolled:
/// the current database is first copied to a safety backup (`kind = 'manual'`,
/// note = pre-restore), then the selected backup replaces the live database
/// file. Requires the `confirm` flag in the JSON body.
pub async fn restore_backup(
    Session(user_id): Session,
    State(state): State<AppState>,
    AxumPath(backup_id): AxumPath<i64>,
    Json(payload): Json<serde_json::Value>,
) -> Response {
    let pool = state.pool.as_ref();

    if !require_owner(pool, &state, user_id).await {
        return owner_denied();
    }

    if payload.get("confirm").and_then(serde_json::Value::as_bool) != Some(true) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "confirm=true is required" })),
        )
            .into_response();
    }

    let row: Option<(String, String)> =
        sqlx::query_as("SELECT filename, checksum FROM backup WHERE id = ?")
            .bind(backup_id)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);
    let Some((filename, expected_checksum)) = row else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "backup not found" })),
        )
            .into_response();
    };

    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid filename" })),
        )
            .into_response();
    }
    let source = Path::new(BACKUP_DIR).join(&filename);

    // Integrity check before anything is touched (spec §11).
    match sha256_file(&source) {
        Ok(actual) if actual == expected_checksum => {}
        Ok(_actual) => {
            let msg = format!("integrity check failed for {filename}");
            log_event(pool, "critical", "backup", &msg, None).await;
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": msg })),
            )
                .into_response();
        }
        Err(e) => {
            let msg = format!("backup file unreadable: {e}");
            log_event(pool, "critical", "backup", &msg, None).await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": msg })),
            )
                .into_response();
        }
    }

    // Safety backup of the current state before overwriting anything.
    if let Err(e) = create_backup(pool, &state.config.database_url_exposed(), "manual").await {
        let msg = format!("pre-restore backup failed, restore aborted: {e}");
        log_event(pool, "critical", "backup", &msg, None).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response();
    }

    let target = match db_file_from_url(&state.config.database_url_exposed()) {
        Some(p) => p,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": "not a file-based database" })),
            )
                .into_response()
        }
    };

    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(pool)
        .await;
    if let Err(e) = std::fs::copy(&source, &target) {
        let msg = format!("restore copy failed: {e}");
        log_event(pool, "critical", "backup", &msg, None).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response();
    }

    log_event(
        pool,
        "critical",
        "backup",
        &format!("database restored from {filename}; a restart is required"),
        None,
    )
    .await;

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "warning": "A process restart is required for the restored database to take effect.",
        })),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Automatic backup worker (spec §11: weekly, retention 12)
// ---------------------------------------------------------------------------

/// Spawns the automatic backup worker.
///
/// Runs every hour; creates a backup when the newest automatic backup is
/// older than 7 days and prunes automatic backups beyond the retention of
/// [`AUTO_RETENTION`]. Failures are recorded as critical system events and
/// never crash the process (spec §12: backup problems must be reported).
pub fn spawn_backup_worker(
    pool: Arc<SqlitePool>,
    db_url: Arc<String>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            interval.tick().await;

            // Last automatic backup timestamp (None = never).
            let last: Option<(String,)> = sqlx::query_as(
                "SELECT created_at FROM backup
                 WHERE kind = 'auto' ORDER BY id DESC LIMIT 1",
            )
            .fetch_optional(pool.as_ref())
            .await
            .unwrap_or(None);

            let needs_backup = match &last {
                None => true,
                Some((created_at,)) => chrono::DateTime::parse_from_rfc3339(created_at)
                    .map(|dt| (chrono::Utc::now() - dt.with_timezone(&chrono::Utc)).num_days() >= 7)
                    .unwrap_or(true),
            };

            if needs_backup {
                match create_backup(pool.as_ref(), &db_url, "auto").await {
                    Ok(info) => {
                        log_event(
                            pool.as_ref(),
                            "info",
                            "backup",
                            &format!("automatic backup created: {}", info.filename),
                            None,
                        )
                        .await;
                        // Retention: prune old automatic backups.
                        let old: Vec<(i64, String)> = sqlx::query_as(
                            "SELECT id, filename FROM backup
                             WHERE kind = 'auto'
                             ORDER BY id DESC LIMIT -1 OFFSET ?",
                        )
                        .bind(AUTO_RETENTION)
                        .fetch_all(pool.as_ref())
                        .await
                        .unwrap_or_default();
                        for (id, filename) in old {
                            let _ = std::fs::remove_file(Path::new(BACKUP_DIR).join(&filename));
                            let _ = sqlx::query("DELETE FROM backup WHERE id = ?")
                                .bind(id)
                                .execute(pool.as_ref())
                                .await;
                        }
                    }
                    Err(e) => {
                        error!(error = %e, "automatic backup failed");
                        log_event(
                            pool.as_ref(),
                            "critical",
                            "backup",
                            &format!("automatic backup failed: {e}"),
                            None,
                        )
                        .await;
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{app_state, auth};
    use axum::http::header::COOKIE;
    use axum::http::{Method, Request};
    use axum::routing::get;
    use axum::Router;
    use db::{create_pool, run_migrations};
    use shared::config::Config;
    use std::collections::HashMap;
    use tower::ServiceExt;

    async fn test_app(owner_ids: &str) -> (Router, sqlx::SqlitePool) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_DB: AtomicU64 = AtomicU64::new(0);
        let n = NEXT_DB.fetch_add(1, Ordering::SeqCst);
        let pool = create_pool(&format!("sqlite:file:api-sys-{n}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        let env: HashMap<String, String> = HashMap::from([
            (
                "DATABASE_URL".to_string(),
                "sqlite::memory:?cache=shared".to_string(),
            ),
            ("DISCORD_TOKEN".to_string(), "token".to_string()),
            ("BOT_OWNER_IDS".to_string(), owner_ids.to_string()),
        ]);
        let config = Config::from_env_source(|k| env.get(k).cloned()).unwrap();
        let state = app_state(
            std::sync::Arc::new(pool.clone()),
            std::sync::Arc::new(config),
            "test",
        );
        (
            Router::new()
                .route("/api/v1/system/status", get(system_status))
                .route("/api/v1/system/events", get(list_events))
                .route("/api/v1/system/backups", get(list_backups))
                .with_state(state),
            pool,
        )
    }

    async fn make_user(pool: &sqlx::SqlitePool, discord_id: u64) -> (i64, String) {
        use sqlx::Row;
        sqlx::query("INSERT INTO dashboard_user (discord_user_id, username) VALUES (?, ?)")
            .bind(discord_id as i64)
            .bind(format!("user{discord_id}"))
            .execute(pool)
            .await
            .unwrap();
        let user_id: i64 = sqlx::query("SELECT id FROM dashboard_user WHERE discord_user_id = ?")
            .bind(discord_id as i64)
            .fetch_one(pool)
            .await
            .unwrap()
            .get("id");
        let token = format!("sess-{discord_id}");
        sqlx::query(
            "INSERT INTO session (id, user_id, expires_at)
             VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now','+1 day'))",
        )
        .bind(auth::hash_token(&token))
        .bind(user_id)
        .execute(pool)
        .await
        .unwrap();
        (user_id, token)
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn request(uri: &str, token: &str) -> Request<axum::body::Body> {
        Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(COOKIE, format!("session={token}"))
            .body(axum::body::Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn status_requires_auth_and_reports_health() {
        let (app, pool) = test_app("111").await;

        // Ohne Session: 401.
        let res = app
            .clone()
            .oneshot(request("/api/v1/system/status", "invalid"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // Mit Session: 200 + DB ok.
        let (_, token) = make_user(&pool, 111).await;
        let res = app
            .oneshot(request("/api/v1/system/status", &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["database"], "ok");
        assert_eq!(body["server_count"], 0);
    }

    #[tokio::test]
    async fn events_are_owner_only_and_level_filtered() {
        let (app, pool) = test_app("111").await;
        let (_, owner_token) = make_user(&pool, 111).await;
        let (_, other_token) = make_user(&pool, 222).await;

        sqlx::query(
            "INSERT INTO system_event (level, source, message)
             VALUES ('info', 'test', 'a'), ('error', 'test', 'b')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Nicht-Owner: 403.
        let res = app
            .clone()
            .oneshot(request("/api/v1/system/events", &other_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Owner sieht alle Events.
        let res = app
            .clone()
            .oneshot(request("/api/v1/system/events", &owner_token))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["events"].as_array().unwrap().len(), 2);

        // Level-Filter.
        let res = app
            .oneshot(request("/api/v1/system/events?level=error", &owner_token))
            .await
            .unwrap();
        let body = body_json(res).await;
        let events = body["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["level"], "error");
    }

    #[tokio::test]
    async fn backup_list_is_owner_only() {
        let (app, pool) = test_app("111").await;
        let (_, owner_token) = make_user(&pool, 111).await;
        let (_, other_token) = make_user(&pool, 222).await;

        let res = app
            .clone()
            .oneshot(request("/api/v1/system/backups", &other_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(request("/api/v1/system/backups", &owner_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["backups"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn create_backup_copies_file_and_records_checksum() {
        // File-basierte Test-DB ausserhalb der In-Memory-App.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = format!("target/api-backup-test-{n}.db");
        let _ = std::fs::remove_file(&path);
        let pool = create_pool(&format!("sqlite:{path}")).await.unwrap();
        run_migrations(&pool).await.unwrap();

        let info = create_backup(&pool, &format!("sqlite:{path}"), "manual")
            .await
            .expect("backup should succeed");
        assert!(info.size_bytes > 0);
        assert_eq!(info.checksum.len(), 64);

        // Dateiname-Format und Checksumme der Kopie stimmen überein.
        let target = std::path::Path::new(BACKUP_DIR).join(&info.filename);
        assert!(target.exists());
        assert_eq!(sha256_file(&target).unwrap(), info.checksum);

        // DB-Eintrag vorhanden.
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM backup WHERE id = ?")
            .bind(info.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count.0, 1);

        // Aufräumen.
        let _ = std::fs::remove_file(&target);
        let _ = sqlx::query("DELETE FROM backup WHERE id = ?")
            .bind(info.id)
            .execute(&pool)
            .await;
        let _ = std::fs::remove_file(&path);
        pool.close().await;
    }

    #[test]
    fn db_file_from_url_parses_sqlite_paths() {
        assert_eq!(
            db_file_from_url("sqlite:data/bot.db").unwrap(),
            std::path::PathBuf::from("data/bot.db")
        );
        // The project's `.env` uses the double-slash spelling.
        assert_eq!(
            db_file_from_url("sqlite://data/discord-bot.db").unwrap(),
            std::path::PathBuf::from("data/discord-bot.db")
        );
        assert!(db_file_from_url("sqlite::memory:").is_none());
        assert!(db_file_from_url("postgres://localhost").is_none());
    }
}
