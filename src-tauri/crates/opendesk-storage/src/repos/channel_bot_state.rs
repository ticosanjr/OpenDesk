//! Mutable fields of channel bots: secrets refs, allowlist, config and status.

use crate::error::{AppError, AppResult};
use sqlx::SqlitePool;

pub async fn set_secret_ref(
    pool: &SqlitePool,
    id: &str,
    secret_ref: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE channel_bots SET secret_ref = ?,
            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?",
    )
    .bind(secret_ref)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_enabled(pool: &SqlitePool, id: &str, enabled: bool) -> AppResult<()> {
    sqlx::query(
        "UPDATE channel_bots SET enabled = ?,
            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?",
    )
    .bind(enabled)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_allowlist(pool: &SqlitePool, id: &str, allowlist: &[String]) -> AppResult<()> {
    let encoded = serde_json::to_string(allowlist)
        .map_err(|error| AppError::Internal(format!("allowlist inválida: {error}")))?;
    sqlx::query(
        "UPDATE channel_bots SET allowlist_json = ?,
            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?",
    )
    .bind(encoded)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_config_json(pool: &SqlitePool, id: &str, config_json: &str) -> AppResult<()> {
    serde_json::from_str::<serde_json::Value>(config_json)
        .map_err(|error| AppError::BadRequest(format!("config_json inválido: {error}")))?;
    sqlx::query(
        "UPDATE channel_bots SET config_json = ?,
            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?",
    )
    .bind(config_json)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn touch_checked(pool: &SqlitePool, id: &str) -> AppResult<()> {
    sqlx::query(
        "UPDATE channel_bots SET
            last_checked_at = strftime('%Y-%m-%dT%H:%M:%fZ','now'),
            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    last_error: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE channel_bots SET status = ?, last_error = ?,
            last_checked_at = strftime('%Y-%m-%dT%H:%M:%fZ','now'),
            updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?",
    )
    .bind(status)
    .bind(last_error)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}
