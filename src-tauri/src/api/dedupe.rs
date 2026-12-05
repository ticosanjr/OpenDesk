use crate::{app_state::AppState, error::AppResult};
use axum::{Json, extract::State};
use opendesk_storage::dedupe;
use std::sync::Arc;

pub async fn get(State(state): State<Arc<AppState>>) -> AppResult<Json<dedupe::DedupeSettings>> {
    Ok(Json(dedupe::get_settings(&state.db).await?))
}

pub async fn put(
    State(state): State<Arc<AppState>>,
    Json(settings): Json<dedupe::DedupeSettings>,
) -> AppResult<Json<dedupe::DedupeSettings>> {
    Ok(Json(dedupe::set_settings(&state.db, settings).await?))
}
