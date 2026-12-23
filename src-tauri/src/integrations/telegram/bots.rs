//! Workspace Telegram bot helpers shared by polling, notifications, HITL and
//! document delivery. `channel_bots` is the single configuration source.

use crate::error::{AppError, AppResult};
use opendesk_channels::telegram::BotInfo;
use opendesk_storage::{repos::channel_bots, secrets::SecretStore};
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct TelegramTarget {
    pub token: String,
    pub chat_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceBotSummary {
    pub token_configured: bool,
    pub configured: bool,
    pub active: bool,
    pub detail: Option<String>,
    pub last_error: Option<String>,
}

pub fn offset_key(bot_id: &str) -> String {
    format!("telegram_bot_offset:{bot_id}")
}

pub async fn clear_offset(pool: &SqlitePool, bot_id: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM app_settings WHERE key = ?")
        .bind(offset_key(bot_id))
        .execute(pool)
        .await?;
    Ok(())
}

pub fn bot_token(secrets: &SecretStore, bot_id: &str) -> AppResult<Option<String>> {
    Ok(secrets
        .get("channel_bot", bot_id)?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty()))
}

pub fn parse_allowlist(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

pub fn normalize_allowlist(entries: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for entry in entries {
        let entry = entry.trim().to_string();
        if entry.is_empty() {
            continue;
        }
        let key = entry.trim_start_matches('@').to_lowercase();
        if seen.insert(key) {
            normalized.push(entry);
        }
    }
    normalized
}

pub fn bot_identity(config_json: &str) -> (Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_str::<Value>(config_json) else {
        return (None, None);
    };
    let username = value
        .get("bot_username")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let name = value
        .get("bot_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    (username, name)
}

/// Persists the identity returned by `getMe` without touching other keys.
pub async fn remember_identity(pool: &SqlitePool, bot_id: &str, info: &BotInfo) -> AppResult<()> {
    let bot = channel_bots::get_bot(pool, bot_id).await?;
    let mut value = serde_json::from_str::<Value>(&bot.config_json)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let map = value
        .as_object_mut()
        .ok_or_else(|| AppError::Internal("config_json do bot não é um objeto".into()))?;
    if let Some(username) = info
        .username
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        map.insert("bot_username".into(), Value::String(username.to_string()));
    }
    if !info.first_name.trim().is_empty() {
        map.insert("bot_name".into(), Value::String(info.first_name.clone()));
    }
    channel_bots::set_config_json(pool, bot_id, &value.to_string()).await?;
    channel_bots::touch_checked(pool, bot_id).await?;
    Ok(())
}

pub async fn forget_identity(pool: &SqlitePool, bot_id: &str) -> AppResult<()> {
    let bot = channel_bots::get_bot(pool, bot_id).await?;
    let Ok(mut value) = serde_json::from_str::<Value>(&bot.config_json) else {
        return Ok(());
    };
    let Some(map) = value.as_object_mut() else {
        return Ok(());
    };
    map.remove("bot_username");
    map.remove("bot_name");
    channel_bots::set_config_json(pool, bot_id, &value.to_string()).await?;
    Ok(())
}

/// Summary used by overview, onboarding and doctor surfaces.
pub async fn workspace_summary(
    pool: &SqlitePool,
    secrets: &SecretStore,
    workspace_id: &str,
) -> AppResult<WorkspaceBotSummary> {
    let bots = channel_bots::list_bots(pool, workspace_id, Some("telegram")).await?;
    if bots.is_empty() {
        return Ok(WorkspaceBotSummary::default());
    }
    let mut summary = WorkspaceBotSummary::default();
    for bot in &bots {
        let Some(_token) = bot_token(secrets, &bot.id)? else {
            continue;
        };
        summary.token_configured = true;
        if bot.enabled {
            summary.configured = true;
            if bot.status == "running" {
                summary.active = true;
            }
        }
        if summary.detail.is_none() {
            let (username, name) = bot_identity(&bot.config_json);
            summary.detail = username
                .map(|username| format!("@{username}"))
                .or(name)
                .or_else(|| Some(bot.name.clone()));
        }
        if summary.last_error.is_none()
            && let Some(error) = bot
                .last_error
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        {
            summary.last_error = Some(error.to_string());
        }
    }
    Ok(summary)
}

/// A token suitable for the doctor probe: prefers an enabled bot with token,
/// falling back to the first configured token (disabled).
pub async fn probe_input(
    pool: &SqlitePool,
    secrets: &SecretStore,
) -> AppResult<Option<(String, bool)>> {
    let bots = channel_bots::list_all(pool).await?;
    let mut disabled = None;
    for bot in bots.into_iter().filter(|bot| bot.channel == "telegram") {
        let Some(token) = bot_token(secrets, &bot.id)? else {
            continue;
        };
        if bot.enabled {
            return Ok(Some((token, true)));
        }
        if disabled.is_none() {
            disabled = Some((token, false));
        }
    }
    Ok(disabled)
}

fn is_chat_id(value: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    !value.is_empty() && value.chars().all(|character| character.is_ascii_digit())
}

fn normalize_username(value: &str) -> String {
    value.trim().trim_start_matches('@').to_lowercase()
}

/// Resolves numeric IDs and `@username` entries against the chats this bot has
/// already seen. Telegram cannot message a private username before `/start`.
pub async fn resolve_bot_recipients(
    pool: &SqlitePool,
    bot_id: &str,
    entries: &[String],
) -> AppResult<Vec<String>> {
    let chats = channel_bots::list_seen_chats(pool, bot_id).await?;
    let mut seen = HashSet::new();
    let mut resolved = Vec::new();
    for entry in entries {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let chat_id = if is_chat_id(entry) {
            Some(entry.to_string())
        } else {
            let username = normalize_username(entry);
            chats
                .iter()
                .find(|chat| {
                    chat.username
                        .as_deref()
                        .map(|value| normalize_username(value) == username)
                        .unwrap_or(false)
                })
                .map(|chat| chat.external_chat_id.clone())
        };
        if let Some(chat_id) = chat_id
            && seen.insert(chat_id.clone())
        {
            resolved.push(chat_id);
        }
    }
    Ok(resolved)
}

/// Recipients for a workspace from its enabled Telegram bots. When `requested`
/// is present it overrides each bot's allowlist.
pub async fn workspace_targets(
    pool: &SqlitePool,
    secrets: &SecretStore,
    workspace_id: &str,
    requested: Option<&[String]>,
) -> AppResult<Vec<TelegramTarget>> {
    let requested = requested.filter(|items| !items.is_empty());
    let bots = channel_bots::list_bots(pool, workspace_id, Some("telegram")).await?;
    let mut targets = Vec::new();
    for bot in bots.into_iter().filter(|bot| bot.enabled) {
        let Some(token) = bot_token(secrets, &bot.id)? else {
            continue;
        };
        let recipients = requested
            .map(|items| items.to_vec())
            .unwrap_or_else(|| parse_allowlist(&bot.allowlist_json));
        if recipients.is_empty() {
            continue;
        }
        let resolved = resolve_bot_recipients(pool, &bot.id, &recipients).await?;
        for chat_id in resolved {
            targets.push(TelegramTarget {
                token: token.clone(),
                chat_id,
            });
        }
    }
    Ok(targets)
}

/// Resolves the token and chat id for a Telegram chat thread. Bot threads use
/// `telegram:<bot_id>:<chat_id>`; legacy threads carried only the chat id.
pub fn thread_target(secrets: &SecretStore, external_id: &str) -> AppResult<(String, String)> {
    let external_id = external_id.trim();
    if let Some(rest) = external_id.strip_prefix("telegram:")
        && let Some((bot_id, chat_id)) = rest.split_once(':')
    {
        let token = bot_token(secrets, bot_id)?.ok_or_else(|| {
            AppError::BadRequest("token do bot do Telegram não configurado".into())
        })?;
        return Ok((token, chat_id.to_string()));
    }
    Err(AppError::BadRequest(
        "thread do Telegram sem bot de origem; envie uma nova mensagem pelo bot".into(),
    ))
}

pub fn is_discovery_command(text: &str) -> bool {
    matches!(
        text.trim().to_lowercase().as_str(),
        "/start" | "/help" | "/id" | "start" | "ajuda" | "id"
    )
}

pub fn setup_text(chat_id: &str, username: Option<&str>) -> String {
    let alias = username
        .map(|username| username.trim().trim_start_matches('@'))
        .filter(|username| !username.is_empty())
        .map(|username| format!(" ou `@{username}`"))
        .unwrap_or_default();
    format!(
        "OpenDesk — bot em modo de configuração.\n\n\
         Seu chat ID é `{chat_id}`{alias}.\n\n\
         Adicione esse ID ou @username à allowlist do bot no OpenDesk. \
         Enquanto isso, somente /start, /help e /id respondem; nenhum agente é executado."
    )
}
