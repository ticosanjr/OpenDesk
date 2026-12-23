//! Classified Telegram Bot API failures.

use crate::error::AppError;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelegramErrorKind {
    InvalidToken,
    WebhookActive,
    Conflict,
    RateLimited,
    Network,
    Api,
}

#[derive(Debug, Clone)]
pub struct TelegramError {
    pub kind: TelegramErrorKind,
    pub message: String,
    pub retry_after: Option<u64>,
}

impl TelegramError {
    pub fn new(kind: TelegramErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new(TelegramErrorKind::Network, message)
    }

    pub fn is_transient(&self) -> bool {
        matches!(
            self.kind,
            TelegramErrorKind::Network | TelegramErrorKind::RateLimited
        )
    }

    /// Short operational message safe to show in the UI (never includes the
    /// bot token or the Telegram API URL).
    pub fn action_message(&self) -> String {
        match self.kind {
            TelegramErrorKind::InvalidToken => {
                "token do Telegram inválido ou revogado; atualize o token do bot".into()
            }
            TelegramErrorKind::WebhookActive => {
                "há um webhook ativo neste bot impedindo o long polling".into()
            }
            TelegramErrorKind::Conflict => {
                "outro processo está usando este token do Telegram (long polling duplicado)".into()
            }
            TelegramErrorKind::RateLimited => format!(
                "limite de requisições do Telegram; aguardando {}s",
                self.retry_after.unwrap_or(3)
            ),
            TelegramErrorKind::Network => {
                format!("falha de rede ao falar com o Telegram: {}", self.message)
            }
            TelegramErrorKind::Api => self.message.clone(),
        }
    }
}

impl fmt::Display for TelegramError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TelegramError {}

impl From<TelegramError> for AppError {
    fn from(error: TelegramError) -> Self {
        AppError::Daemon(error.message)
    }
}
