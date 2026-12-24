//! Pure parsing helpers for chat turns.
//!
//! Kept out of `chat.rs` so the orchestration file stays reviewable.

use opendesk_engine::opencode_client::rest_client::ModelRefDto;
use opendesk_storage::repos::runs::RunUsage;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ChatUsage {
    pub tokens_input: i64,
    pub tokens_output: i64,
    pub tokens_reasoning: i64,
    pub tokens_cache_read: i64,
    pub tokens_cache_write: i64,
    pub estimated_cost_usd: f64,
}

pub(crate) fn run_usage(usage: &ChatUsage) -> RunUsage {
    RunUsage {
        tokens_input: usage.tokens_input,
        tokens_output: usage.tokens_output,
        tokens_reasoning: usage.tokens_reasoning,
        tokens_cache_read: usage.tokens_cache_read,
        tokens_cache_write: usage.tokens_cache_write,
        estimated_cost_usd: usage.estimated_cost_usd,
    }
}

fn assistant_model(message: &Value) -> Option<(Option<String>, String)> {
    let nested = message.get("model");
    let model_id = nested
        .and_then(|model| model.get("id"))
        .and_then(Value::as_str)
        .or_else(|| message.get("modelID").and_then(Value::as_str))?;
    let provider = nested
        .and_then(|model| model.get("providerID"))
        .and_then(Value::as_str)
        .or_else(|| message.get("providerID").and_then(Value::as_str))
        .map(str::to_string);
    Some((provider, model_id.to_string()))
}

fn model_label(provider: Option<&str>, id: &str) -> String {
    provider
        .filter(|value| !value.trim().is_empty())
        .map(|value| format!("{value}/{id}"))
        .unwrap_or_else(|| id.to_string())
}

fn truncate_error(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    let mut truncated = value.chars().take(limit).collect::<String>();
    truncated.push('…');
    truncated
}

pub(crate) fn structured_error_message(error: Option<&Value>, model: Option<&str>) -> String {
    let Some(error) = error.filter(|value| value.is_object()) else {
        return "O turno falhou sem detalhes do OpenCode.".into();
    };
    let kind = error.get("type").and_then(Value::as_str).unwrap_or("erro");
    let detail = error
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("sem detalhes");
    if kind == "aborted" || detail.to_lowercase().contains("interrupted") {
        return "O turno foi interrompido.".into();
    }
    let status = error
        .get("status")
        .or_else(|| error.get("statusCode"))
        .and_then(Value::as_i64);
    let status = status
        .map(|status| format!(" [HTTP {status}]"))
        .unwrap_or_default();
    let model = model
        .map(|model| format!(" (modelo {model})"))
        .unwrap_or_default();
    format!(
        "O provedor falhou{model}{status}: {}. Verifique o modelo, a conexão e as credenciais.",
        truncate_error(detail, 320)
    )
}

pub(crate) fn turn_model(value: &Value, since_ms: i64) -> Option<(Option<String>, String)> {
    let messages = value.get("data").and_then(Value::as_array)?;
    for message in messages.iter().rev() {
        if message.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let created = message_created(message).unwrap_or(0);
        if created < since_ms {
            continue;
        }
        if let Some((provider, model)) = assistant_model(message) {
            return Some((provider, model));
        }
    }
    None
}

fn turn_model_label(value: &Value, since_ms: i64) -> Option<String> {
    turn_model(value, since_ms).map(|(provider, id)| model_label(provider.as_deref(), &id))
}

/// Extracts a terminal failure from the session message list. OpenCode marks
/// the final idle message with `outcome = failed|interrupted` and/or attaches
/// `error` to the assistant message; both must beat the "empty response"
/// fallback so the user sees the real provider/network cause.
pub(crate) fn turn_failure(value: &Value, since_ms: i64) -> Option<String> {
    let messages = value.get("data").and_then(Value::as_array)?;
    let model = turn_model_label(value, since_ms);
    for message in messages.iter().rev() {
        let created = message_created(message).unwrap_or(0);
        if created < since_ms {
            continue;
        }
        match message.get("type").and_then(Value::as_str) {
            Some("idle") => match message.get("outcome").and_then(Value::as_str) {
                Some("failed") => {
                    return Some(structured_error_message(
                        message.get("error"),
                        model.as_deref(),
                    ));
                }
                Some("interrupted") => {
                    return Some("O turno foi interrompido.".into());
                }
                _ => {}
            },
            Some("assistant") => {
                let retrying = message.get("retry").is_some_and(|retry| !retry.is_null())
                    && message.get("finish").and_then(Value::as_str) != Some("error")
                    && message.pointer("/time/completed").is_none();
                if !retrying
                    && let Some(error) = message.get("error").filter(|error| !error.is_null())
                {
                    let local_model = assistant_model(message)
                        .map(|(provider, id)| model_label(provider.as_deref(), &id));
                    return Some(structured_error_message(
                        Some(error),
                        local_model.as_deref(),
                    ));
                }
                if !retrying && message.get("finish").and_then(Value::as_str) == Some("error") {
                    return Some("O agente terminou o turno com erro.".into());
                }
            }
            _ => {}
        }
    }
    None
}

/// Error carried by an in-flight retry. OpenCode exposes `retry` on the
/// assistant message (attempt/at/error) while it backs off before trying
/// again. The waiter uses this only for progress/timeout, not as a final error.
pub(crate) fn turn_retry_error(value: &Value, since_ms: i64) -> Option<String> {
    let messages = value.get("data").and_then(Value::as_array)?;
    let model = turn_model_label(value, since_ms);
    for message in messages.iter().rev() {
        if message.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        if message_created(message).unwrap_or(0) < since_ms {
            continue;
        }
        let Some(retry) = message.get("retry").filter(|retry| !retry.is_null()) else {
            continue;
        };
        let error = retry.get("error").unwrap_or(&Value::Null);
        return Some(structured_error_message(Some(error), model.as_deref()));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnEvent {
    Failed(String),
    Interrupted { user: bool, message: String },
    Retry(String),
}

pub(crate) fn classify_turn_event(event: &Value) -> Option<TurnEvent> {
    let kind = event.get("type").and_then(Value::as_str)?;
    let data = event.get("data");
    match kind {
        "session.execution.failed" => Some(TurnEvent::Failed(structured_error_message(
            data.and_then(|data| data.get("error")),
            None,
        ))),
        "session.step.failed" => Some(TurnEvent::Failed(structured_error_message(
            data.and_then(|data| data.get("error")),
            None,
        ))),
        "session.execution.interrupted" => {
            let reason = data
                .and_then(|data| data.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("desconhecido");
            Some(TurnEvent::Interrupted {
                user: reason == "user",
                message: format!("O turno foi interrompido ({reason})."),
            })
        }
        "session.idle" => match data
            .and_then(|data| data.get("outcome"))
            .and_then(Value::as_str)
        {
            Some("failed") => Some(TurnEvent::Failed(structured_error_message(
                data.and_then(|data| data.get("error")),
                None,
            ))),
            Some("interrupted") => Some(TurnEvent::Interrupted {
                user: false,
                message: "O turno foi interrompido.".into(),
            }),
            _ => None,
        },
        "session.retry.scheduled" => Some(TurnEvent::Retry(structured_error_message(
            data.and_then(|data| data.get("error")),
            None,
        ))),
        _ => None,
    }
}

pub(crate) fn is_missing_session_error(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("404")
        || (lower.contains("session") && (lower.contains("not found") || lower.contains("unknown")))
}

pub(crate) fn parse_model_ref(model: &str) -> Option<ModelRefDto> {
    ModelRefDto::parse(model)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn message_created(message: &Value) -> Option<i64> {
    message
        .pointer("/time/created")
        .and_then(Value::as_i64)
        .or_else(|| message.get("created").and_then(Value::as_i64))
}

pub(crate) fn message_text(message: &Value) -> String {
    message
        .get("content")
        .and_then(Value::as_array)
        .map(|content| {
            content
                .iter()
                .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

pub(crate) fn turn_has_idle(value: &Value, since_ms: i64) -> bool {
    value
        .get("data")
        .and_then(Value::as_array)
        .map(|messages| {
            messages.iter().any(|message| {
                message.get("type").and_then(Value::as_str) == Some("idle")
                    && message_created(message).is_some_and(|created| created >= since_ms)
                    && !matches!(
                        message.get("outcome").and_then(Value::as_str),
                        Some("failed" | "interrupted")
                    )
            })
        })
        .unwrap_or(false)
}

pub(crate) fn turn_has_text(value: &Value, since_ms: i64) -> bool {
    value
        .get("data")
        .and_then(Value::as_array)
        .map(|messages| {
            messages.iter().any(|message| {
                message.get("type").and_then(Value::as_str) == Some("assistant")
                    && message_created(message).is_some_and(|created| created >= since_ms)
                    && !message_text(message).trim().is_empty()
            })
        })
        .unwrap_or(false)
}

pub(crate) fn turn_signature(value: &Value, since_ms: i64) -> String {
    value
        .get("data")
        .and_then(Value::as_array)
        .map(|messages| {
            messages
                .iter()
                .filter(|message| {
                    message.get("type").and_then(Value::as_str) == Some("assistant")
                        && message_created(message).is_some_and(|created| created >= since_ms)
                })
                .map(|message| {
                    let id = message.get("id").and_then(Value::as_str).unwrap_or("");
                    let text = message_text(message);
                    format!("{id}:{}", text.len())
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .unwrap_or_default()
}

pub(crate) fn parse_assistant_since(value: &Value, since_ms: i64) -> (Option<String>, ChatUsage) {
    let mut usage = ChatUsage::default();
    let mut answer = None;
    let Some(messages) = value.get("data").and_then(Value::as_array) else {
        return (answer, usage);
    };
    for message in messages {
        if message.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        if !message_created(message).is_some_and(|created| created >= since_ms) {
            continue;
        }
        if let Some(cost) = message.get("cost").and_then(Value::as_f64) {
            usage.estimated_cost_usd += cost;
        }
        if let Some(tokens) = message.get("tokens") {
            usage.tokens_input += tokens.get("input").and_then(Value::as_i64).unwrap_or(0);
            usage.tokens_output += tokens.get("output").and_then(Value::as_i64).unwrap_or(0);
            usage.tokens_reasoning += tokens.get("reasoning").and_then(Value::as_i64).unwrap_or(0);
            if let Some(cache) = tokens.get("cache") {
                usage.tokens_cache_read += cache.get("read").and_then(Value::as_i64).unwrap_or(0);
                usage.tokens_cache_write += cache.get("write").and_then(Value::as_i64).unwrap_or(0);
            }
        }
        let text = message_text(message);
        if !text.trim().is_empty() {
            answer = Some(text);
        }
    }
    (answer, usage)
}
