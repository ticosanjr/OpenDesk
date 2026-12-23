//! Chats observed by channel bots (safe discovery and per-bot recipients).

use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ChannelSeenChat {
    pub id: String,
    pub bot_id: String,
    pub external_chat_id: String,
    pub chat_type: String,
    pub title: String,
    pub username: Option<String>,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

const SEEN_CHAT_COLUMNS: &str =
    "id, bot_id, external_chat_id, chat_type, title, username, first_seen_at, last_seen_at";

pub async fn upsert_seen_chat(
    pool: &SqlitePool,
    bot_id: &str,
    external_chat_id: &str,
    chat_type: &str,
    title: &str,
    username: Option<&str>,
) -> AppResult<ChannelSeenChat> {
    let id = Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO channel_seen_chats
            (id, bot_id, external_chat_id, chat_type, title, username)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(bot_id, external_chat_id) DO UPDATE SET
            chat_type = excluded.chat_type,
            title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE title END,
            username = COALESCE(excluded.username, username),
            last_seen_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')",
    )
    .bind(&id)
    .bind(bot_id)
    .bind(external_chat_id)
    .bind(chat_type)
    .bind(title)
    .bind(username)
    .execute(pool)
    .await?;
    get_seen_chat(pool, bot_id, external_chat_id)
        .await?
        .ok_or_else(|| AppError::Internal("chat observado não foi persistido".into()))
}

pub async fn get_seen_chat(
    pool: &SqlitePool,
    bot_id: &str,
    external_chat_id: &str,
) -> AppResult<Option<ChannelSeenChat>> {
    let query = format!(
        "SELECT {SEEN_CHAT_COLUMNS} FROM channel_seen_chats
         WHERE bot_id = ? AND external_chat_id = ?"
    );
    Ok(sqlx::query_as::<_, ChannelSeenChat>(&query)
        .bind(bot_id)
        .bind(external_chat_id)
        .fetch_optional(pool)
        .await?)
}

pub async fn list_seen_chats(pool: &SqlitePool, bot_id: &str) -> AppResult<Vec<ChannelSeenChat>> {
    let query = format!(
        "SELECT {SEEN_CHAT_COLUMNS} FROM channel_seen_chats
         WHERE bot_id = ? ORDER BY last_seen_at DESC, title"
    );
    Ok(sqlx::query_as::<_, ChannelSeenChat>(&query)
        .bind(bot_id)
        .fetch_all(pool)
        .await?)
}
