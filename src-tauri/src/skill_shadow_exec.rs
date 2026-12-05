//! Shell model executor for shadow skill replays.
//!
//! The core never calls a model. This adapter builds a read-only prompt from the
//! skill and case, uses OpenCode's stateless generate endpoint (no tools or
//! session history) and returns text plus estimated usage.

use crate::app_state::AppState;
use async_trait::async_trait;
use opendesk_engine::opencode_client::rest_client::ModelRefDto;
use opendesk_enterprise::eval::shadow::{ShadowExecutor, ShadowOutput};
use std::sync::Arc;

pub struct ShellShadowExecutor {
    pub state: Arc<AppState>,
    pub model: Option<String>,
}

#[async_trait]
impl ShadowExecutor for ShellShadowExecutor {
    async fn execute(
        &self,
        skill: &opendesk_engine::config_sync::skills::SkillFile,
        case: &opendesk_enterprise::eval::cases::SkillEvalCase,
    ) -> opendesk_engine::error::AppResult<ShadowOutput> {
        let client = self.state.daemon.client().await.ok_or_else(|| {
            opendesk_engine::error::AppError::Daemon("OpenCode daemon is not online".into())
        })?;
        let prompt = format!(
            "Você está executando a skill '{}' em modo somente leitura, sem ferramentas e sem \
             alterar arquivos.\n\nDescrição: {}\n\nInstruções da skill:\n{}\n\nTarefa de avaliação:\n{}",
            skill.name,
            skill.description.as_deref().unwrap_or(""),
            skill.body.trim(),
            case.prompt.trim()
        );
        let model = self.model.as_deref().and_then(ModelRefDto::parse);
        let output = client
            .generate_text(&prompt, model)
            .await
            .map_err(|error| opendesk_engine::error::AppError::Daemon(format!("{error:#}")))?;
        let usage = opendesk_engine::token_estimate::estimate_usage(
            self.model.as_deref().unwrap_or("unknown/model"),
            &prompt,
            &output,
        );
        Ok(ShadowOutput {
            output,
            tokens: usage.input_tokens + usage.output_tokens,
            cost_usd: usage.cost_usd,
        })
    }
}
