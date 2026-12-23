pub mod bots;
mod format;
mod host;
mod http;
mod reply;
#[cfg(test)]
mod tests;

pub use format::{notify_permission, notify_task_interaction};
pub use host::handle_bot_update;

pub use opendesk_channels::telegram::{
    IncomingCallback, IncomingTelegram, IncomingTelegramFile, MAX_FILE_BYTES, OFFSET_KEY,
    TelegramConfig, TelegramStatus, TelegramUpdate, allowed, answer_callback_query, clear_buttons,
    download_file, get_me, help_text, known_chats, load, parse_interaction_reply, safe_file_name,
    send_chat_action, send_document, send_reply, send_text, send_text_with_markup, short_id, token,
    truncate, valid_token_shape,
};
