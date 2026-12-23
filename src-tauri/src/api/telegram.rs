use crate::{
    app_state::AppState,
    error::{AppError, AppResult},
    integrations::telegram::{self, TelegramConfig, TelegramStatus, bots},
};
use axum::{
    Json,
    extract::{Query, State},
};
use opendesk_storage::repos::channel_bots;
use serde::Deserialize;
use std::sync::Arc;

/// Compatibility facade over a workspace's primary Telegram bot. The source of
/// truth is `channel_bots`; this module never stores a second configuration or
/// starts its own poller.

#[derive(Debug, Deserialize, Default)]
pub struct TelegramQuery {
    #[serde(default)]
    pub workspace_id: Option<String>,
}

async fn default_bot(
    state: &Arc<AppState>,
    workspace_id: &str,
) -> AppResult<Option<channel_bots::ChannelBot>> {
    let bots = channel_bots::list_bots(&state.db, workspace_id, Some("telegram")).await?;
    Ok(bots.into_iter().next())
}

async fn build_status(
    state: &Arc<AppState>,
    bot: Option<channel_bots::ChannelBot>,
) -> TelegramStatus {
    let Some(bot) = bot else {
        return TelegramStatus {
            config: TelegramConfig::default(),
            token_configured: false,
            bot_username: None,
            bot_name: None,
            bridge_running: false,
            last_error: None,
        };
    };
    let (username, name) = bots::bot_identity(&bot.config_json);
    let token_configured = bots::bot_token(&state.secrets, &bot.id)
        .ok()
        .flatten()
        .is_some();
    TelegramStatus {
        config: TelegramConfig {
            enabled: bot.enabled,
            allowlist: bots::parse_allowlist(&bot.allowlist_json),
            workspace_id: Some(bot.workspace_id.clone()),
            agent: bot.default_agent.clone(),
        },
        token_configured,
        bot_username: username,
        bot_name: name,
        bridge_running: state.bot_supervisor.is_running(&bot.id).await,
        last_error: bot.last_error,
    }
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TelegramQuery>,
) -> AppResult<Json<TelegramStatus>> {
    let workspace_id =
        crate::api::tasks::resolve_workspace_id(&state, query.workspace_id.as_deref()).await?;
    let bot = default_bot(&state, &workspace_id).await?;
    Ok(Json(build_status(&state, bot).await))
}

#[derive(Debug, Deserialize)]
pub struct TelegramConfigInput {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub clear_token: bool,
    #[serde(default)]
    pub allowlist: Vec<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub agent: String,
}

pub async fn put_config(
    State(state): State<Arc<AppState>>,
    Json(input): Json<TelegramConfigInput>,
) -> AppResult<Json<TelegramStatus>> {
    let workspace_id =
        crate::api::tasks::resolve_workspace_id(&state, input.workspace_id.as_deref()).await?;
    let token = input
        .token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if let Some(token) = token.as_deref()
        && !telegram::valid_token_shape(token)
    {
        return Err(AppError::BadRequest(
            "token do Telegram inválido; use o formato 123456:ABC…".into(),
        ));
    }
    let allowlist = bots::normalize_allowlist(input.allowlist);
    let agent = if input.agent.trim().is_empty() {
        "build".into()
    } else {
        input.agent.trim().to_string()
    };
    let existing = default_bot(&state, &workspace_id).await?;
    let bot = match existing {
        Some(current) => {
            let token_changed = input.clear_token || token.is_some();
            let secret_ref = if input.clear_token {
                state.secrets.delete("channel_bot", &current.id)?;
                Some(None)
            } else if let Some(token) = token.as_deref() {
                state.secrets.set("channel_bot", &current.id, token)?;
                Some(Some(current.id.clone()))
            } else {
                None
            };
            let bot = channel_bots::update_bot(
                &state.db,
                &current.id,
                channel_bots::ChannelBotInput {
                    channel: current.channel.clone(),
                    name: String::new(),
                    enabled: input.enabled,
                    allowlist: allowlist.clone(),
                    default_agent: Some(agent),
                    token: None,
                    clear_token: false,
                    config_json: None,
                },
                secret_ref,
            )
            .await?;
            channel_bots::set_allowlist(&state.db, &bot.id, &allowlist).await?;
            if token_changed {
                let _ = bots::forget_identity(&state.db, &bot.id).await;
                let _ = bots::clear_offset(&state.db, &bot.id).await;
            }
            channel_bots::get_bot(&state.db, &bot.id).await?
        }
        None => {
            let has_token = token.is_some();
            let bot = channel_bots::create_bot(
                &state.db,
                &workspace_id,
                channel_bots::ChannelBotInput {
                    channel: "telegram".into(),
                    name: "Telegram principal".into(),
                    enabled: input.enabled,
                    allowlist,
                    default_agent: Some(agent),
                    ..Default::default()
                },
                has_token.then(String::new),
            )
            .await?;
            if let Some(token) = token.as_deref() {
                state.secrets.set("channel_bot", &bot.id, token)?;
                channel_bots::set_secret_ref(&state.db, &bot.id, Some(&bot.id)).await?;
            }
            channel_bots::get_bot(&state.db, &bot.id).await?
        }
    };
    state.bot_supervisor.stop(&bot.id).await;
    if bot.enabled {
        let _ = state.bot_supervisor.start(state.clone(), bot.clone()).await;
    } else {
        channel_bots::set_status(&state.db, &bot.id, "stopped", None).await?;
    }
    let bot = channel_bots::get_bot(&state.db, &bot.id).await?;
    Ok(Json(build_status(&state, Some(bot)).await))
}

pub async fn start(State(state): State<Arc<AppState>>) -> AppResult<Json<TelegramStatus>> {
    let workspace_id = crate::api::tasks::resolve_workspace_id(&state, None).await?;
    let bot = default_bot(&state, &workspace_id).await?.ok_or_else(|| {
        AppError::BadRequest("configure o token do bot do Telegram primeiro".into())
    })?;
    let bot_id = bot.id.clone();
    state.bot_supervisor.start(state.clone(), bot).await?;
    let bot = channel_bots::get_bot(&state.db, &bot_id).await?;
    Ok(Json(build_status(&state, Some(bot)).await))
}

pub async fn stop(State(state): State<Arc<AppState>>) -> AppResult<Json<TelegramStatus>> {
    let workspace_id = crate::api::tasks::resolve_workspace_id(&state, None).await?;
    if let Some(bot) = default_bot(&state, &workspace_id).await? {
        state.bot_supervisor.stop(&bot.id).await;
        channel_bots::set_enabled(&state.db, &bot.id, false).await?;
        channel_bots::set_status(&state.db, &bot.id, "stopped", None).await?;
        let bot = channel_bots::get_bot(&state.db, &bot.id).await?;
        return Ok(Json(build_status(&state, Some(bot)).await));
    }
    Ok(Json(build_status(&state, None).await))
}

pub async fn test(State(state): State<Arc<AppState>>) -> AppResult<Json<serde_json::Value>> {
    let workspace_id = crate::api::tasks::resolve_workspace_id(&state, None).await?;
    let bot = default_bot(&state, &workspace_id)
        .await?
        .ok_or_else(|| AppError::BadRequest("configure o bot do Telegram primeiro".into()))?;
    let token = bots::bot_token(&state.secrets, &bot.id)?
        .ok_or_else(|| AppError::BadRequest("token do bot não configurado".into()))?;
    let info = telegram::get_me(&token).await?;
    let _ = bots::remember_identity(&state.db, &bot.id, &info).await;
    let allowlist = bots::parse_allowlist(&bot.allowlist_json);
    let targets = bots::resolve_bot_recipients(&state.db, &bot.id, &allowlist).await?;
    if targets.is_empty() {
        return Err(AppError::BadRequest(
            "nenhum chat conhecido na allowlist. Envie /start pelo celular e autorize o chat."
                .into(),
        ));
    }
    let message = "OpenDesk conectado. Envie uma mensagem para conversar com o agente.";
    for target in &targets {
        telegram::send_text(&token, target, message).await?;
    }
    Ok(Json(serde_json::json!({
        "sent": targets.len(),
        "bot": info,
    })))
}
