use crate::{app_state::AppState, error::AppResult};
use axum::{
    Json,
    extract::{Path, State},
};
use opendesk_engine::queue_scheduler::cron_engine;
use std::sync::Arc;

pub async fn run_schedule_now(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    crate::api::engine::require_engine(&state).await?;
    let result = state.cron.run_now(&id).await?;
    Ok(Json(serde_json::json!({ "ok": true, "result": result })))
}

pub async fn tick_scheduler(
    State(state): State<Arc<AppState>>,
) -> AppResult<Json<cron_engine::CronTickResult>> {
    let result = state.cron.tick_once().await?;
    Ok(Json(result))
}
