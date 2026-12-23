//! Multi-bot supervisor: one independent bridge per workspace bot.
//!
//! Each handle owns its own cancellation token and, for Signal, its own
//! `signal-cli` process. A failure only changes the status of that bot.

use crate::{
    app_state::AppState,
    error::{AppError, AppResult},
    integrations::{
        signal::{self as signal_bridge, SignalBridge},
        telegram::{self, bots},
    },
};
use opendesk_channels::{
    signal::SignalConfig,
    telegram::{
        TelegramConfig, TelegramErrorKind, TelegramUpdate, delete_webhook, get_me,
        get_updates_detailed,
    },
};
use opendesk_storage::repos::{channel_bots, settings, workspaces};
use serde_json::json;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::Mutex, task::JoinHandle};
use tokio_util::sync::CancellationToken;

struct BotHandle {
    channel: String,
    cancel: CancellationToken,
    task: JoinHandle<()>,
    signal: Option<Arc<SignalBridge>>,
}

/// Live registry of running bots. Persisted state stays in `channel_bots`.
#[derive(Default)]
pub struct BotSupervisor {
    handles: Mutex<HashMap<String, BotHandle>>,
}

impl BotSupervisor {
    pub async fn is_running(&self, bot_id: &str) -> bool {
        self.handles
            .lock()
            .await
            .get(bot_id)
            .map(|handle| !handle.task.is_finished())
            .unwrap_or(false)
    }

    pub async fn has_running_channel(&self, channel: &str) -> bool {
        self.handles
            .lock()
            .await
            .values()
            .any(|handle| handle.channel == channel && !handle.task.is_finished())
    }

    /// Migrates legacy global Telegram/Signal settings into `channel_bots` and
    /// retires the legacy Telegram keys. Runs on every boot and is idempotent.
    pub async fn seed_legacy(state: &Arc<AppState>) -> AppResult<()> {
        migrate_legacy_telegram(state).await?;
        let has_signal = channel_bots::list_all(&state.db)
            .await?
            .iter()
            .any(|bot| bot.channel == "signal");
        if !has_signal {
            let signal_config = signal_bridge::load(&state.db).await?;
            if signal_config.enabled && !signal_config.account.trim().is_empty() {
                let workspace_id = signal_config
                    .workspace_id
                    .clone()
                    .or(settings::active_workspace_id(&state.db).await?)
                    .unwrap_or_else(|| "default".into());
                let config = serde_json::to_string(&signal_config)
                    .map_err(|error| AppError::Internal(error.to_string()))?;
                channel_bots::create_bot(
                    &state.db,
                    &workspace_id,
                    channel_bots::ChannelBotInput {
                        channel: "signal".into(),
                        name: "Signal principal".into(),
                        enabled: true,
                        config_json: Some(config),
                        allowlist: signal_config.allowlist.clone(),
                        default_agent: Some(signal_config.agent.clone()),
                        ..Default::default()
                    },
                    None,
                )
                .await?;
            }
        }
        Ok(())
    }

    pub async fn start_all(self: &Arc<Self>, state: Arc<AppState>) {
        if let Err(error) = Self::seed_legacy(&state).await {
            tracing::warn!(error = %error, "legacy channel bots were not seeded");
        }
        let bots = match channel_bots::all_enabled(&state.db).await {
            Ok(bots) => bots,
            Err(error) => {
                tracing::warn!(error = %error, "could not list enabled channel bots");
                return;
            }
        };
        for bot in bots {
            if let Err(error) = self.start(state.clone(), bot.clone()).await {
                tracing::warn!(bot_id = %bot.id, error = %error, "channel bot was not started");
            }
        }
    }

    pub async fn start(
        self: &Arc<Self>,
        state: Arc<AppState>,
        mut bot: channel_bots::ChannelBot,
    ) -> AppResult<()> {
        self.stop(&bot.id).await;
        bot.enabled = true;
        channel_bots::set_enabled(&state.db, &bot.id, true).await?;
        match bot.channel.as_str() {
            "telegram" => self.start_telegram(state, bot).await,
            "signal" => self.start_signal(state, bot).await,
            other => Err(AppError::BadRequest(format!(
                "canal {other} ainda não suporta múltiplos bots"
            ))),
        }
    }

    async fn start_telegram(
        self: &Arc<Self>,
        state: Arc<AppState>,
        bot: channel_bots::ChannelBot,
    ) -> AppResult<()> {
        let token = match bots::bot_token(&state.secrets, &bot.id)? {
            Some(token) => token,
            None => {
                let message = "token do bot não configurado";
                channel_bots::set_status(&state.db, &bot.id, "error", Some(message)).await?;
                return Err(AppError::BadRequest(message.into()));
            }
        };
        if !telegram::valid_token_shape(&token) {
            let message = "token do Telegram inválido; use o formato 123456:ABC…";
            channel_bots::set_status(&state.db, &bot.id, "error", Some(message)).await?;
            return Err(AppError::BadRequest(message.into()));
        }
        let info = match get_me(&token).await {
            Ok(info) => info,
            Err(error) => {
                let text = error.to_string();
                let message =
                    if text.contains("401") || text.to_lowercase().contains("unauthorized") {
                        "token do Telegram inválido ou revogado".to_string()
                    } else {
                        format!("não foi possível validar o token do Telegram: {text}")
                    };
                channel_bots::set_status(&state.db, &bot.id, "error", Some(&message)).await?;
                return Err(AppError::BadRequest(message));
            }
        };
        if let Err(error) = delete_webhook(&token).await {
            let message = format!("não foi possível liberar o long polling: {error}");
            channel_bots::set_status(&state.db, &bot.id, "error", Some(&message)).await?;
            return Err(AppError::Daemon(message));
        }
        bots::remember_identity(&state.db, &bot.id, &info).await?;

        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_telegram(
            state.clone(),
            bot.clone(),
            token,
            cancel.clone(),
        ));
        self.handles.lock().await.insert(
            bot.id.clone(),
            BotHandle {
                channel: "telegram".into(),
                cancel,
                task,
                signal: None,
            },
        );
        channel_bots::set_status(&state.db, &bot.id, "running", None).await?;
        Ok(())
    }

    async fn start_signal(
        self: &Arc<Self>,
        state: Arc<AppState>,
        bot: channel_bots::ChannelBot,
    ) -> AppResult<()> {
        let mut config = serde_json::from_str::<SignalConfig>(&bot.config_json)
            .unwrap_or_else(|_| SignalConfig::default());
        config.enabled = true;
        config.workspace_id = Some(bot.workspace_id.clone());
        config.agent = bot.default_agent.clone();
        config.allowlist = bots::parse_allowlist(&bot.allowlist_json);
        let bridge = Arc::new(SignalBridge::default());
        match bridge
            .start_for_bot(state.clone(), bot.clone(), config)
            .await
        {
            Ok(_) => {
                let cancel = CancellationToken::new();
                let task = tokio::spawn({
                    let cancel = cancel.clone();
                    async move {
                        cancel.cancelled().await;
                    }
                });
                self.handles.lock().await.insert(
                    bot.id.clone(),
                    BotHandle {
                        channel: "signal".into(),
                        cancel,
                        task,
                        signal: Some(bridge),
                    },
                );
                channel_bots::set_status(&state.db, &bot.id, "running", None).await?;
                Ok(())
            }
            Err(error) => {
                channel_bots::set_status(&state.db, &bot.id, "error", Some(&error.to_string()))
                    .await?;
                Err(error)
            }
        }
    }

    pub async fn stop(&self, bot_id: &str) {
        let handle = self.handles.lock().await.remove(bot_id);
        if let Some(handle) = handle {
            handle.cancel.cancel();
            if let Some(signal) = handle.signal {
                signal.stop().await;
            }
            handle.task.abort();
        }
    }

    pub async fn stop_all(&self) {
        let handles = std::mem::take(&mut *self.handles.lock().await);
        for (_, handle) in handles {
            handle.cancel.cancel();
            if let Some(signal) = handle.signal {
                signal.stop().await;
            }
            handle.task.abort();
        }
    }
}

async fn migrate_legacy_telegram(state: &Arc<AppState>) -> AppResult<()> {
    let legacy_setting = settings::get(&state.db, "telegram_config").await?;
    let legacy_config = telegram::load(&state.db).await?;
    let legacy_token = telegram::token(&state.secrets);
    if legacy_setting.is_none() && legacy_token.is_none() {
        return Ok(());
    }
    let workspace_id = match legacy_config.workspace_id.clone() {
        Some(id) if workspaces::get(&state.db, &id).await.is_ok() => id,
        _ => match settings::active_workspace_id(&state.db).await? {
            Some(id) => id,
            None => match workspaces::list(&state.db).await?.first() {
                Some(workspace) => workspace.id.clone(),
                None => return Ok(()),
            },
        },
    };
    let existing = channel_bots::list_bots(&state.db, &workspace_id, Some("telegram"))
        .await?
        .into_iter()
        .next();
    let bot = match existing {
        Some(bot) => {
            let same_token = match legacy_token.as_deref() {
                Some(token) => bots::bot_token(&state.secrets, &bot.id)?.as_deref() == Some(token),
                None => true,
            };
            if !same_token {
                tracing::warn!(
                    bot_id = %bot.id,
                    "legacy Telegram config differs from existing bot; keeping legacy keys inert"
                );
                return Ok(());
            }
            bot
        }
        None => {
            let bot = channel_bots::create_bot(
                &state.db,
                &workspace_id,
                channel_bots::ChannelBotInput {
                    channel: "telegram".into(),
                    name: "Telegram principal".into(),
                    enabled: legacy_config.enabled,
                    allowlist: legacy_config.allowlist.clone(),
                    default_agent: Some(if legacy_config.agent.trim().is_empty() {
                        "build".into()
                    } else {
                        legacy_config.agent.clone()
                    }),
                    ..Default::default()
                },
                legacy_token.as_ref().map(|_| String::new()),
            )
            .await?;
            if let Some(token) = legacy_token.as_deref() {
                state.secrets.set("channel_bot", &bot.id, token)?;
                channel_bots::set_secret_ref(&state.db, &bot.id, Some(&bot.id)).await?;
            }
            bot
        }
    };
    for chat in telegram::known_chats(&state.db).await {
        let chat_type = if chat.chat_id.starts_with('-') {
            "group"
        } else {
            "private"
        };
        let _ = channel_bots::upsert_seen_chat(
            &state.db,
            &bot.id,
            &chat.chat_id,
            chat_type,
            chat.title.as_deref().unwrap_or(""),
            chat.username.as_deref(),
        )
        .await;
    }
    if let Some(offset) = settings::get(&state.db, telegram::OFFSET_KEY).await?
        && settings::get(&state.db, &bots::offset_key(&bot.id))
            .await?
            .is_none()
    {
        let _ = settings::set(&state.db, &bots::offset_key(&bot.id), &offset).await;
    }
    sqlx::query(
        "DELETE FROM app_settings WHERE key IN
            ('telegram_config', 'telegram_chats', 'telegram_last_update_id')",
    )
    .execute(&state.db)
    .await?;
    let _ = state.secrets.delete("telegram", "bot_token");
    Ok(())
}

async fn run_telegram(
    state: Arc<AppState>,
    bot: channel_bots::ChannelBot,
    token: String,
    cancel: CancellationToken,
) {
    let config = TelegramConfig {
        enabled: true,
        allowlist: bots::parse_allowlist(&bot.allowlist_json),
        workspace_id: Some(bot.workspace_id.clone()),
        agent: bot.default_agent.clone(),
    };
    let offset_key = bots::offset_key(&bot.id);
    let mut offset = settings::get(&state.db, &offset_key)
        .await
        .ok()
        .flatten()
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    let mut backoff = 2u64;
    let mut degraded: Option<String> = None;
    loop {
        let result = tokio::select! {
            _ = cancel.cancelled() => return,
            result = get_updates_detailed(&token, offset) => result,
        };
        match result {
            Ok(updates) => {
                backoff = 2;
                if degraded.take().is_some() {
                    let _ = channel_bots::set_status(&state.db, &bot.id, "running", None).await;
                }
                for update in updates {
                    let update_id = match &update {
                        TelegramUpdate::Message(message) => message.update_id,
                        TelegramUpdate::Callback(callback) => callback.update_id,
                    };
                    offset = offset.max(update_id + 1);
                    if let Err(error) =
                        telegram::handle_bot_update(&state, &bot, &config, &token, update).await
                    {
                        tracing::warn!(bot_id = %bot.id, error = %error, "Telegram bot update failed");
                    }
                    let _ = settings::set(&state.db, &offset_key, &json!(offset)).await;
                }
            }
            Err(error) if error.kind == TelegramErrorKind::InvalidToken => {
                let message = error.action_message();
                let _ = channel_bots::set_status(&state.db, &bot.id, "error", Some(&message)).await;
                tracing::error!(bot_id = %bot.id, "Telegram bot polling stopped: {message}");
                return;
            }
            Err(error) if error.kind == TelegramErrorKind::WebhookActive => {
                if delete_webhook(&token).await.is_ok() {
                    degraded = None;
                    let _ = channel_bots::set_status(&state.db, &bot.id, "running", None).await;
                    if !sleep_or_cancel(&cancel, Duration::from_secs(1)).await {
                        return;
                    }
                    continue;
                }
                let message = error.action_message();
                let _ = channel_bots::set_status(&state.db, &bot.id, "error", Some(&message)).await;
                degraded = Some(message);
                if !sleep_or_cancel(&cancel, backoff_duration(backoff.max(15))).await {
                    return;
                }
                backoff = (backoff * 2).min(120);
            }
            Err(error) if error.kind == TelegramErrorKind::Conflict => {
                let message = error.action_message();
                let _ = channel_bots::set_status(&state.db, &bot.id, "error", Some(&message)).await;
                degraded = Some(message);
                if !sleep_or_cancel(&cancel, backoff_duration(backoff.max(15))).await {
                    return;
                }
                backoff = (backoff * 2).min(120);
            }
            Err(error) if error.kind == TelegramErrorKind::RateLimited => {
                let wait = error.retry_after.unwrap_or(3).clamp(1, 300);
                let message = error.action_message();
                if degraded.as_deref() != Some(message.as_str()) {
                    let _ = channel_bots::set_status(&state.db, &bot.id, "running", Some(&message))
                        .await;
                    degraded = Some(message);
                }
                if !sleep_or_cancel(&cancel, Duration::from_secs(wait)).await {
                    return;
                }
            }
            Err(error) => {
                let message = format!("{} — reconectando", error.action_message());
                if degraded.as_deref() != Some(message.as_str()) {
                    let _ = channel_bots::set_status(&state.db, &bot.id, "running", Some(&message))
                        .await;
                    degraded = Some(message);
                }
                if !sleep_or_cancel(&cancel, backoff_duration(backoff)).await {
                    return;
                }
                backoff = (backoff * 2).min(60);
            }
        }
    }
}

fn backoff_duration(base_secs: u64) -> Duration {
    let jitter_ms = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_millis() as u64)
        .unwrap_or(0))
        % 1000;
    Duration::from_secs(base_secs) + Duration::from_millis(jitter_ms)
}

async fn sleep_or_cancel(cancel: &CancellationToken, duration: Duration) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => false,
        _ = tokio::time::sleep(duration) => true,
    }
}
