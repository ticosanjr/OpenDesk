use serde_json::Value;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use super::CANCEL_MESSAGE;
use super::parse::{
    TurnEvent, classify_turn_event, turn_failure, turn_has_idle, turn_has_text, turn_retry_error,
    turn_signature,
};

/// Waits for the current turn to finish before reading the answer. OpenCode's
/// prompt endpoint is asynchronous; reading the message list immediately used
/// to return the previous assistant reply.
///
/// A tool-using turn emits intermediate `assistant` messages that contain only
/// tool calls. Those must never be mistaken for the final answer, so the idle
/// marker is authoritative. Provider/transport failures (including failures
/// that arrive as an empty assistant message) are returned as errors, and a
/// provider that keeps scheduling retries is interrupted after `retry_grace`
/// instead of leaving the user waiting for the global turn timeout.
pub(super) async fn wait_for_turn(
    client: &opendesk_engine::opencode_client::rest_client::RestClient,
    session_id: &str,
    since_ms: i64,
    cancel: &CancellationToken,
    mut events: Option<tokio::sync::mpsc::Receiver<Value>>,
    retry_grace: Duration,
    timeout: Duration,
) -> Result<Value, String> {
    const IDLE_WITHOUT_TEXT_GRACE: Duration = Duration::from_secs(2);
    const TEXT_STABLE_GRACE: Duration = Duration::from_secs(30);
    let mut stable_signature = String::new();
    let mut stable_since: Option<Instant> = None;
    let mut idle_without_text_since: Option<Instant> = None;
    let mut retry_started: Option<Instant> = None;
    let mut retry_message = String::new();
    let deadline = Instant::now() + timeout;

    loop {
        if cancel.is_cancelled() {
            return Err(CANCEL_MESSAGE.into());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "o turno excedeu {} minuto(s) sem resposta final",
                timeout.as_secs() / 60
            ));
        }
        if let Some(started) = retry_started
            && started.elapsed() >= retry_grace
        {
            let _ = client.interrupt(session_id).await;
            return Err(format!(
                "{retry_message} (desisti após {}s de novas tentativas)",
                retry_grace.as_secs()
            ));
        }

        // With an SSE subscription, wait for a terminal event for this session.
        // Without one, keep the historical 500ms polling fallback (used by
        // tests and when the event endpoint is unavailable).
        let polling = if events.is_some() {
            Duration::from_secs(10)
        } else {
            Duration::from_millis(500)
        };
        let wait = match retry_started {
            Some(started) => polling
                .min(retry_grace.saturating_sub(started.elapsed()))
                .max(Duration::from_millis(50)),
            None => polling,
        };
        let mut terminal_event = false;
        let mut closed = false;
        if let Some(receiver) = events.as_mut() {
            tokio::select! {
                _ = cancel.cancelled() => return Err(CANCEL_MESSAGE.into()),
                event = receiver.recv() => match event {
                    Some(event) => {
                        if !opendesk_engine::opencode_client::event_stream::session_matches(
                            &event,
                            session_id,
                        ) {
                            continue;
                        }
                        match classify_turn_event(&event) {
                            Some(TurnEvent::Failed(message)) => {
                                let _ = client.interrupt(session_id).await;
                                return Err(message);
                            }
                            Some(TurnEvent::Interrupted { user, message }) => {
                                if user || cancel.is_cancelled() {
                                    return Err(CANCEL_MESSAGE.into());
                                }
                                return Err(message);
                            }
                            Some(TurnEvent::Retry(message)) => {
                                if retry_started.is_none() {
                                    retry_started = Some(Instant::now());
                                }
                                retry_message = message;
                            }
                            None => {
                                let kind = event
                                    .get("type")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                if matches!(
                                    kind,
                                    "session.idle" | "session.execution.succeeded"
                                ) {
                                    terminal_event = true;
                                }
                            }
                        }
                    }
                    None => closed = true,
                },
                _ = tokio::time::sleep(wait) => {}
            }
        } else {
            tokio::select! {
                _ = cancel.cancelled() => return Err(CANCEL_MESSAGE.into()),
                _ = tokio::time::sleep(wait) => {}
            }
        }
        if closed {
            events = None;
        }

        let value = client
            .messages(session_id)
            .await
            .map_err(|error| format!("could not read session messages: {error:#}"))?;
        if cancel.is_cancelled() {
            return Err(CANCEL_MESSAGE.into());
        }
        if let Some(failure) = turn_failure(&value, since_ms) {
            let _ = client.interrupt(session_id).await;
            return Err(failure);
        }
        if let Some(retry) = turn_retry_error(&value, since_ms) {
            if retry_started.is_none() {
                retry_started = Some(Instant::now());
            }
            retry_message = retry;
        }
        if let Some(started) = retry_started
            && started.elapsed() >= retry_grace
        {
            let _ = client.interrupt(session_id).await;
            return Err(format!(
                "{retry_message} (desisti após {}s de novas tentativas)",
                retry_grace.as_secs()
            ));
        }

        let signature = turn_signature(&value, since_ms);
        let has_text = turn_has_text(&value, since_ms);
        let has_idle = turn_has_idle(&value, since_ms);

        // A terminal SSE event is authoritative even if the message list has
        // not materialized its idle marker yet, as long as the text arrived.
        if has_text && (has_idle || terminal_event) {
            return Ok(value);
        }
        if (has_idle || terminal_event) && !has_text {
            let since = *idle_without_text_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= IDLE_WITHOUT_TEXT_GRACE {
                return Ok(value);
            }
        } else {
            idle_without_text_since = None;
        }

        if !has_text {
            stable_signature.clear();
            stable_since = None;
        } else if signature == stable_signature {
            if stable_since.is_some_and(|since| since.elapsed() >= TEXT_STABLE_GRACE) {
                return Ok(value);
            }
        } else {
            stable_signature = signature;
            stable_since = Some(Instant::now());
        }
    }
}
