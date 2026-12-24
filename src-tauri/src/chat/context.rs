/// Operational context prepended to every channel prompt. Telegram, Signal and
/// the desktop chat share one vocabulary so the agent always knows where it is
/// and how to send a workspace file back to the user.
pub fn channel_context_with(
    templates: &opendesk_engine::dsh_router::prompt_templates::PromptTemplates,
    source: &str,
    workspace_id: &str,
    thread_id: &str,
) -> String {
    let external = matches!(source.to_ascii_lowercase().as_str(), "telegram" | "signal");
    let file_hint = if external {
        format!(
            "Para enviar um arquivo do workspace ao usuário, chame a ferramenta MCP `chat_send_file` com thread_id `{thread_id}` e o caminho relativo. Quando o usuário pedir um arquivo, envie-o; não diga que não consegue anexar.\n"
        )
    } else {
        String::new()
    };
    opendesk_engine::dsh_router::prompt_templates::render(
        &templates.chat_channel,
        &[
            ("source", source),
            ("workspace_id", workspace_id),
            ("thread_id", thread_id),
            ("file_hint", &file_hint),
        ],
    )
}
