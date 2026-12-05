use crate::{
    app_state::AppState,
    error::{AppError, AppResult},
    governance::{self, AgentGoalInput, AgentProfileInput},
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use opendesk_engine::config_sync::{agents, paths::StudioPaths};
use opendesk_storage::repos::{tasks, workspaces};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

#[derive(Debug, Deserialize, Default)]
pub struct GovernanceQuery {
    pub workspace_id: Option<String>,
}

async fn workspace_id(state: &AppState, query: &GovernanceQuery) -> AppResult<String> {
    crate::api::tasks::resolve_workspace_id(state, query.workspace_id.as_deref()).await
}

pub async fn overview(
    State(state): State<Arc<AppState>>,
    Query(query): Query<GovernanceQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let workspace_id = workspace_id(&state, &query).await?;
    let workspace = workspaces::get(&state.db, &workspace_id).await?;
    let root = PathBuf::from(&workspace.root_path);

    let mut agents: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut merge = |list: Vec<agents::AgentFile>, scope: &str| {
        for agent in list {
            agents.insert(
                agent.id.clone(),
                json!({
                    "id": agent.id,
                    "name": agent.name,
                    "description": agent.description,
                    "mode": agent.mode,
                    "avatar": agent.avatar,
                    "color": agent.color,
                    "model": agent.model,
                    "disabled": agent.disabled,
                    "scope": scope,
                }),
            );
        }
    };
    merge(agents::list(&StudioPaths::new(None), "global")?, "global");
    merge(
        agents::list(&StudioPaths::new(Some(root)), "workspace")?,
        "workspace",
    );

    let profiles = governance::list_profiles(&state.db, &workspace_id).await?;
    let spends = governance::monthly_spend_by_agent(&state.db, &workspace_id).await?;
    let mut profile_rows = Vec::with_capacity(profiles.len());
    for profile in profiles {
        let spent = spends.get(&profile.agent_id).copied().unwrap_or(0.0);
        let limit = profile.monthly_budget_usd;
        profile_rows.push(json!({
            "profile": profile,
            "monthly_spend_usd": spent,
            "budget_remaining_usd": limit.map(|limit| (limit - spent).max(0.0)),
            "budget_percent": limit.filter(|limit| *limit > 0.0).map(|limit| (spent / limit * 100.0).min(100.0)),
        }));
    }

    Ok(Json(json!({
        "agents": agents.into_values().collect::<Vec<_>>(),
        "profiles": profile_rows,
        "goals": governance::list_goals(&state.db, &workspace_id).await?,
        "performance": governance::performance(&state.db, &workspace_id).await?,
    })))
}

pub async fn put_agent(
    State(state): State<Arc<AppState>>,
    Path(agent_id): Path<String>,
    Query(query): Query<GovernanceQuery>,
    Json(input): Json<AgentProfileInput>,
) -> AppResult<Json<governance::AgentProfile>> {
    let workspace_id = workspace_id(&state, &query).await?;
    Ok(Json(
        governance::upsert_profile(&state.db, &workspace_id, &agent_id, input).await?,
    ))
}

pub async fn create_goal(
    State(state): State<Arc<AppState>>,
    Query(query): Query<GovernanceQuery>,
    Json(input): Json<AgentGoalInput>,
) -> AppResult<Json<governance::AgentGoal>> {
    let workspace_id = workspace_id(&state, &query).await?;
    Ok(Json(
        governance::create_goal(&state.db, &workspace_id, input).await?,
    ))
}

pub async fn update_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<GovernanceQuery>,
    Json(input): Json<AgentGoalInput>,
) -> AppResult<Json<governance::AgentGoal>> {
    let workspace_id = workspace_id(&state, &query).await?;
    Ok(Json(
        governance::update_goal(&state.db, &workspace_id, &id, input).await?,
    ))
}

pub async fn delete_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<GovernanceQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let workspace_id = workspace_id(&state, &query).await?;
    governance::delete_goal(&state.db, &workspace_id, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn heartbeat_now(
    State(state): State<Arc<AppState>>,
    Path(agent_id): Path<String>,
    Query(query): Query<GovernanceQuery>,
) -> AppResult<Json<tasks::Task>> {
    let workspace_id = workspace_id(&state, &query).await?;
    let profile = governance::get_profile(&state.db, &workspace_id, &agent_id)
        .await?
        .ok_or_else(|| {
            AppError::BadRequest(format!("agente @{agent_id} sem perfil de governança"))
        })?;
    let task = governance::run_heartbeat(&state, &workspace_id, &agent_id).await?;
    governance::mark_heartbeat(
        &state.db,
        &workspace_id,
        &agent_id,
        profile.heartbeat_minutes,
    )
    .await?;
    Ok(Json(task))
}
