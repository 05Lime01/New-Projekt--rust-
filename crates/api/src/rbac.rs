//! Role-Based Access Control (RBAC) helpers.
//!
//! Phase 3 provides the permission-lookup building block. Middleware and
//! route-level enforcement are wired up as guild-scoped REST routes arrive.

use sqlx::SqlitePool;

use shared::error::{AppError, Result};

/// Checks whether a user holds a specific permission in a guild.
///
/// Global bot owners bypass guild roles (enforced at a higher layer, since
/// ownership is config-driven and not a database role).
pub async fn has_permission(
    pool: &SqlitePool,
    user_id: i64,
    guild_id: i64,
    permission_key: &str,
) -> Result<bool> {
    let result: Option<(i64,)> = sqlx::query_as(
        r#"
        SELECT COUNT(*)
        FROM dashboard_user_role ur
        JOIN dashboard_role_permission rp ON ur.role_id = rp.role_id
        WHERE ur.user_id = ? AND ur.guild_id = ? AND rp.permission_key = ?
        "#,
    )
    .bind(user_id)
    .bind(guild_id)
    .bind(permission_key)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;

    Ok(result.map(|(count,)| count > 0).unwrap_or(false))
}

/// Checks whether a user holds any dashboard role in a guild.
///
/// This is the coarse guild-access gate used before fine-grained permission
/// checks: it answers "may this user interact with this guild's dashboard
/// data at all", independent of which permissions the roles grant.
pub async fn has_guild_role(pool: &SqlitePool, user_id: i64, guild_id: i64) -> Result<bool> {
    let result: Option<(i64,)> = sqlx::query_as(
        "SELECT COUNT(*) FROM dashboard_user_role WHERE user_id = ? AND guild_id = ?",
    )
    .bind(user_id)
    .bind(guild_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::subsystem("db", e))?;

    Ok(result.map(|(count,)| count > 0).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    // Unwrapping is idiomatic in tests; production code stays lint-clean.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use db::{create_pool, run_migrations};

    /// Seeds a minimal guild/user/role/permission setup and returns ids.
    async fn seed(pool: &SqlitePool) -> (i64, i64) {
        let guild_id: i64 = 123456789012345678;
        sqlx::query("INSERT INTO server (guild_id, enabled) VALUES (?, 1)")
            .bind(guild_id)
            .execute(pool)
            .await
            .unwrap();

        let user_id: (i64,) = sqlx::query_as(
            "INSERT INTO dashboard_user (discord_user_id, username) VALUES (?, ?) RETURNING id",
        )
        .bind(42i64)
        .bind("tester")
        .fetch_one(pool)
        .await
        .unwrap();

        let role_id: (i64,) = sqlx::query_as(
            "INSERT INTO dashboard_role (guild_id, name) VALUES (?, ?) RETURNING id",
        )
        .bind(guild_id)
        .bind("mods")
        .fetch_one(pool)
        .await
        .unwrap();

        sqlx::query("INSERT INTO dashboard_permission (key, description) VALUES (?, ?)")
            .bind("mod.write")
            .bind("manage moderation")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO dashboard_role_permission (role_id, permission_key) VALUES (?, ?)",
        )
        .bind(role_id.0)
        .bind("mod.write")
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO dashboard_user_role (user_id, role_id, guild_id) VALUES (?, ?, ?)",
        )
        .bind(user_id.0)
        .bind(role_id.0)
        .bind(guild_id)
        .execute(pool)
        .await
        .unwrap();

        (guild_id, user_id.0)
    }

    async fn fresh_pool() -> SqlitePool {
        static NEXT_DB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT_DB.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // Named in-memory DB: unnamed shared-cache DBs are process-global and
        // would leak rows between parallel tests.
        let pool = create_pool(&format!("sqlite:file:rbac-{n}?mode=memory&cache=shared"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn permission_granted_via_role() {
        let pool = fresh_pool().await;
        let (guild_id, user_id) = seed(&pool).await;

        assert!(has_permission(&pool, user_id, guild_id, "mod.write")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn permission_denied_for_unknown_user() {
        let pool = fresh_pool().await;
        let (guild_id, _) = seed(&pool).await;

        assert!(!has_permission(&pool, 999999, guild_id, "mod.write")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn permission_denied_in_wrong_guild() {
        let pool = fresh_pool().await;
        let (_, user_id) = seed(&pool).await;

        // Same user, different guild: no role assignment there.
        assert!(!has_permission(&pool, user_id, 999, "mod.write")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn permission_denied_for_wrong_key() {
        let pool = fresh_pool().await;
        let (guild_id, user_id) = seed(&pool).await;

        sqlx::query("INSERT INTO dashboard_permission (key, description) VALUES (?, ?)")
            .bind("backup.manage")
            .bind("manage backups")
            .execute(&pool)
            .await
            .unwrap();

        assert!(!has_permission(&pool, user_id, guild_id, "backup.manage")
            .await
            .unwrap());
    }
}
