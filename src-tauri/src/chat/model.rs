use crate::app_state::AppState;
use opendesk_storage::repos::{chat::ChatThread, router};

/// Chat, Telegram and Signal sessions use the thread model when explicitly
/// set, otherwise the workspace router default. Letting OpenCode fall back to
/// its own global default can select a different (or unreachable) provider
/// than the one configured in OpenDesk.
pub(super) async fn resolve_chat_model(state: &AppState, thread: &ChatThread) -> Option<String> {
    if let Some(model) = thread
        .model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(model.to_string());
    }
    router::models(&state.db, &thread.workspace_id)
        .await
        .ok()
        .and_then(|models| models.default_model.or(models.manual_model))
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
}
