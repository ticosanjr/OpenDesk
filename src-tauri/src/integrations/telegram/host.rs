use super::http::handle_callback;
use super::{
    IncomingTelegram, TelegramConfig, TelegramUpdate, allowed, help_text, parse_interaction_reply,
    send_reply, send_text,
};
use crate::{app_state::AppState, chat, error::AppResult};
use opendesk_storage::repos::{channel_bots, chat as chat_db, interactions};
use std::sync::Arc;

/// Per-bot routing data resolved from `channel_chat_contexts`.
pub(crate) struct BotScope {
    pub bot_id: String,
    pub workspace_id: String,
    pub agent: String,
    pub system_context: String,
    pub memory_scope: String,
    pub context_id: String,
    pub opencode_session_id: Option<String>,
}

fn effective_config(bot: &channel_bots::ChannelBot) -> TelegramConfig {
    TelegramConfig {
        enabled: true,
        allowlist: super::bots::parse_allowlist(&bot.allowlist_json),
        workspace_id: Some(bot.workspace_id.clone()),
        agent: bot.default_agent.clone(),
    }
}

fn chat_type_for(chat_id: &str) -> &'static str {
    if chat_id.trim_start().starts_with('-') {
        "group"
    } else {
        "private"
    }
}

/// Routes one update received by a workspace bot, keeping every chat isolated
/// by `(bot_id, external_chat_id)`.
pub async fn handle_bot_update(
    state: &Arc<AppState>,
    bot: &channel_bots::ChannelBot,
    _config: &TelegramConfig,
    token: &str,
    update: TelegramUpdate,
) -> AppResult<()> {
    let current = channel_bots::get_bot(&state.db, &bot.id)
        .await
        .unwrap_or_else(|_| bot.clone());
    let config = effective_config(&current);
    match update {
        TelegramUpdate::Message(message) => {
            let chat_type = chat_type_for(&message.chat_id);
            let title = message
                .chat_title
                .clone()
                .or_else(|| message.username.clone())
                .unwrap_or_else(|| message.chat_id.clone());
            let _ = channel_bots::upsert_seen_chat(
                &state.db,
                &current.id,
                &message.chat_id,
                chat_type,
                &title,
                message.username.as_deref(),
            )
            .await;
            if !allowed(
                &config.allowlist,
                &message.chat_id,
                message.username.as_deref(),
            ) {
                if super::bots::is_discovery_command(&message.text) {
                    let text =
                        super::bots::setup_text(&message.chat_id, message.username.as_deref());
                    if let Err(error) = send_text(token, &message.chat_id, &text).await {
                        tracing::warn!(bot_id = %current.id, error = %error, "Telegram setup reply failed");
                    }
                } else {
                    tracing::warn!(
                        bot_id = %current.id,
                        chat_id = %message.chat_id,
                        username = ?message.username,
                        "Telegram message rejected by allowlist"
                    );
                }
                return Ok(());
            }
            let context = channel_bots::upsert_seen_context(
                &state.db,
                &current,
                &message.chat_id,
                chat_type,
                &title,
            )
            .await?;
            if !context.enabled {
                tracing::debug!(
                    bot_id = %current.id,
                    chat_id = %message.chat_id,
                    "contexto desabilitado: mensagem ignorada"
                );
                return Ok(());
            }
            let scope = BotScope {
                bot_id: current.id.clone(),
                workspace_id: current.workspace_id.clone(),
                agent: context
                    .agent_override
                    .clone()
                    .unwrap_or_else(|| current.default_agent.clone()),
                system_context: context.system_context.clone(),
                memory_scope: context.memory_scope.clone(),
                context_id: context.id.clone(),
                opencode_session_id: context.opencode_session_id.clone(),
            };
            handle_incoming(state, &config, token, message, &scope).await
        }
        TelegramUpdate::Callback(callback) => {
            let chat_type = chat_type_for(&callback.chat_id);
            let _ = channel_bots::upsert_seen_chat(
                &state.db,
                &current.id,
                &callback.chat_id,
                chat_type,
                "",
                callback.username.as_deref(),
            )
            .await;
            handle_callback(state, &config, token, callback).await
        }
    }
}

async fn handle_incoming(
    state: &Arc<AppState>,
    config: &TelegramConfig,
    token: &str,
    incoming: IncomingTelegram,
    scope: &BotScope,
) -> AppResult<()> {
    let trimmed = incoming.text.trim();
    let lower = trimmed.to_lowercase();
    if matches!(lower.as_str(), "/start" | "/help" | "start" | "ajuda") {
        send_text(token, &incoming.chat_id, &help_text(&config.agent)).await?;
        return Ok(());
    }
    if matches!(lower.as_str(), "/id" | "id") {
        send_reply(
            token,
            &incoming.chat_id,
            incoming.message_id,
            &format!("Chat ID: `{}`", incoming.chat_id),
        )
        .await?;
        return Ok(());
    }

    // Short code for task interactions: #1a2b3c4d 2
    if let Some((short, answer)) = parse_interaction_reply(trimmed)
        && let Some(interaction) = interactions::find_pending_by_prefix(&state.db, short).await?
    {
        let (decision, selected, text) =
            crate::api::interactions::parse_remote_answer(&interaction, answer);
        let message = match crate::api::interactions::resolve_internal(
            state,
            &interaction.id,
            selected,
            text,
            Some(decision),
        )
        .await
        {
            Ok(_) => "Resposta registrada. A tarefa foi retomada.".to_string(),
            Err(error) => format!("Não consegui registrar a resposta: {error}"),
        };
        send_reply(token, &incoming.chat_id, incoming.message_id, &message).await?;
        return Ok(());
    }

    if crate::recipes::hitl::telegram::handle_reply(
        &crate::app_state::recipe_context(state),
        &incoming.chat_id,
        trimmed,
        &[],
        Some(token),
    )
    .await?
    {
        return Ok(());
    }
    if let Some(rest) = lower
        .strip_prefix("aprovar ")
        .or_else(|| lower.strip_prefix("negar "))
    {
        let approve = lower.starts_with("aprovar ");
        let prefix = rest.split_whitespace().next().unwrap_or_default();
        let decision = opendesk_storage::repos::permissions::decide_prefix(
            &state.db,
            prefix,
            if approve { "once" } else { "reject" },
        )
        .await?;
        let message = match decision {
            Some(_) if approve => format!("Permissão {prefix} aprovada."),
            Some(_) => format!("Permissão {prefix} negada."),
            None => format!("Nenhum pedido pendente com o prefixo {prefix}."),
        };
        send_reply(token, &incoming.chat_id, incoming.message_id, &message).await?;
        return Ok(());
    }

    let external_id = format!("telegram:{}:{}", scope.bot_id, incoming.chat_id);
    if matches!(lower.as_str(), "/parar" | "parar" | "/stop" | "stop") {
        let thread =
            chat_db::find_external(&state.db, &scope.workspace_id, "telegram", &external_id)
                .await?;
        let Some(thread) = thread else {
            send_reply(
                token,
                &incoming.chat_id,
                incoming.message_id,
                "Nenhuma execução em andamento.",
            )
            .await?;
            return Ok(());
        };
        if let Some((_turn_id, session_id)) = state.cancel_chat_turn(&thread.id) {
            let session = session_id.or(thread.opencode_session_id);
            if let Some(session) = session
                && let Some(client) = state.daemon.client().await
            {
                let _ = client.interrupt(&session).await;
            }
            send_reply(
                token,
                &incoming.chat_id,
                incoming.message_id,
                "Interrompendo a execução…",
            )
            .await?;
        } else {
            send_reply(
                token,
                &incoming.chat_id,
                incoming.message_id,
                "Nenhuma execução em andamento.",
            )
            .await?;
        }
        return Ok(());
    }

    let workspace_id = scope.workspace_id.clone();
    let thread = chat_db::find_external(&state.db, &workspace_id, "telegram", &external_id).await?;
    let label = incoming
        .chat_title
        .clone()
        .or_else(|| incoming.username.clone())
        .unwrap_or_else(|| incoming.chat_id.clone());
    let thread = match thread {
        Some(thread) => thread,
        None => {
            let thread = chat_db::create_thread(
                &state.db,
                chat_db::CreateThreadInput {
                    workspace_id: workspace_id.clone(),
                    title: Some(format!("Telegram · {label}")),
                    agent: scope.agent.clone(),
                    model: None,
                    source: Some("telegram".into()),
                    external_id: Some(external_id.clone()),
                },
            )
            .await?;
            state
                .events
                .publish(opendesk_storage::events::OpenDeskWsEvent::ChatUpdated {
                    thread_id: thread.id.clone(),
                    workspace_id: thread.workspace_id.clone(),
                });
            thread
        }
    };

    if let Some(session) = scope.opencode_session_id.as_deref()
        && thread.opencode_session_id.as_deref() != Some(session)
    {
        chat_db::update_session(&state.db, &thread.id, session).await?;
    }
    let templates = opendesk_engine::dsh_router::prompt_templates::PromptTemplates::load(
        &state.db,
        Some(&thread.workspace_id),
    )
    .await
    .unwrap_or_default();
    let mut context =
        chat::channel_context_with(&templates, "Telegram", &thread.workspace_id, &thread.id);
    if !scope.system_context.trim().is_empty() {
        context.push_str("\n\n## Contexto deste grupo\n");
        context.push_str(scope.system_context.trim());
    }
    if scope.memory_scope == "none" {
        context.push_str("\n\nEsta conversa não deve usar memória pessoal ou estruturada.");
    }
    let mut content = trimmed.to_string();
    if let Some(file) = &incoming.file {
        match super::reply::save_incoming_file(state, &thread.workspace_id, &incoming, file, token)
            .await
        {
            Ok(path) => {
                if content.is_empty() {
                    content = format!(
                        "Arquivo recebido:\n- `{path}`\n\nConfirme o recebimento em uma linha e diga o que pode fazer com ele."
                    );
                } else {
                    content = format!("{content}\n\nArquivo recebido:\n- `{path}`");
                }
            }
            Err(error) => {
                let message = format!("Não consegui salvar o arquivo: {error}");
                let _ = send_reply(token, &incoming.chat_id, incoming.message_id, &message).await;
                return Ok(());
            }
        }
    }
    if state.active_chat_turn(&thread.id).is_some() {
        send_reply(
            token,
            &incoming.chat_id,
            incoming.message_id,
            "Ainda estou trabalhando nesta conversa. Envie /parar para interromper.",
        )
        .await?;
        return Ok(());
    }

    let background_state = state.clone();
    let bot_token = token.to_string();
    let context_id = Some(scope.context_id.clone());
    let chat_id = incoming.chat_id.clone();
    let message_id = incoming.message_id;
    tokio::spawn(async move {
        super::reply::run_chat_reply(
            background_state,
            super::reply::ReplyRequest {
                token: bot_token,
                chat_id,
                message_id,
                thread,
                content,
                context,
                context_id,
            },
        )
        .await;
    });
    Ok(())
}
