use crate::{
    api::bundles::{
        BundleImportBody, envelope, expect_array, expect_str, validate_envelope, validate_items,
    },
    app_state::AppState,
    config_bundle,
    error::{AppError, AppResult},
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use opendesk_domain::MemoryUsageScope;
use opendesk_storage::repos::memory::{
    self, CreateNoteInput, MemoryAcl, MemoryNamespace, MemoryNote, UpdateNoteInput,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::str::FromStr;
use std::sync::Arc;

#[derive(Debug, Deserialize, Default)]
pub struct MemoryQuery {
    pub workspace_id: Option<String>,
    pub namespace: Option<String>,
    pub agent: Option<String>,
    pub limit: Option<i64>,
    pub q: Option<String>,
    pub usage_scope: Option<String>,
}

fn scope_filter(value: Option<&str>) -> AppResult<Option<MemoryUsageScope>> {
    value
        .map(|raw| {
            MemoryUsageScope::from_str(raw).map_err(|error| AppError::BadRequest(error.to_string()))
        })
        .transpose()
}

async fn workspace(state: &AppState, value: Option<&str>) -> AppResult<String> {
    crate::api::tasks::resolve_workspace_id(state, value).await
}

pub async fn list_namespaces(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
) -> AppResult<Json<Vec<MemoryNamespace>>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    Ok(Json(
        memory::list_namespaces(&state.db, &workspace_id).await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct NamespaceInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

pub async fn create_namespace(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
    Json(input): Json<NamespaceInput>,
) -> AppResult<Json<MemoryNamespace>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    Ok(Json(
        memory::ensure_namespace(
            &state.db,
            &workspace_id,
            &input.name,
            input.description.as_deref(),
        )
        .await?,
    ))
}

pub async fn list_acl(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<MemoryAcl>>> {
    Ok(Json(memory::list_acl(&state.db, &id).await?))
}

#[derive(Debug, Deserialize)]
pub struct AclInput {
    pub agent: String,
    #[serde(default = "default_true")]
    pub can_read: bool,
    #[serde(default)]
    pub can_write: bool,
}

fn default_true() -> bool {
    true
}

pub async fn put_acl(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(input): Json<AclInput>,
) -> AppResult<Json<Value>> {
    memory::set_acl(
        &state.db,
        &id,
        &input.agent,
        input.can_read,
        input.can_write,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_acl(
    State(state): State<Arc<AppState>>,
    Path((id, agent)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    memory::delete_acl(&state.db, &id, &agent).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_notes(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
) -> AppResult<Json<Vec<MemoryNote>>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    Ok(Json(
        memory::list_notes_for(
            &state.db,
            &workspace_id,
            query.namespace.as_deref(),
            query.agent.as_deref(),
            query.limit.unwrap_or(100),
            scope_filter(query.usage_scope.as_deref())?,
        )
        .await?,
    ))
}

pub async fn create_note(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
    Json(mut input): Json<CreateNoteInput>,
) -> AppResult<Json<MemoryNote>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    if input.usage_scope.is_none() {
        input.usage_scope = Some(MemoryUsageScope::Normal.as_str().into());
    }
    if let Some(agent) = query.agent.as_deref()
        && !memory::can_write(&state.db, &workspace_id, &input.namespace, agent).await?
    {
        return Err(crate::error::AppError::Conflict(format!(
            "agente {agent} não pode escrever no namespace {}",
            input.namespace
        )));
    }
    Ok(Json(
        memory::create_note(&state.db, &workspace_id, input).await?,
    ))
}

pub async fn update_note(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(input): Json<UpdateNoteInput>,
) -> AppResult<Json<MemoryNote>> {
    Ok(Json(memory::update_note(&state.db, &id, input).await?))
}

pub async fn delete_note(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    memory::delete_note(&state.db, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn search(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
) -> AppResult<Json<Vec<MemoryNote>>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    Ok(Json(
        memory::search_for(
            &state.db,
            &workspace_id,
            query.q.as_deref().unwrap_or(""),
            query.agent.as_deref(),
            query.limit.unwrap_or(20),
            scope_filter(query.usage_scope.as_deref())?,
        )
        .await?,
    ))
}

pub async fn context(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
) -> AppResult<Json<Value>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    let rendered = memory::render_context_for(
        &state.db,
        &workspace_id,
        query.agent.as_deref().unwrap_or("build"),
        query.q.as_deref().unwrap_or(""),
        query.limit.unwrap_or(8),
        Some(scope_filter(query.usage_scope.as_deref())?.unwrap_or(MemoryUsageScope::Normal)),
    )
    .await?;
    Ok(Json(json!({ "context": rendered })))
}

pub async fn export(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
) -> AppResult<Json<Value>> {
    let workspace_id = workspace(&state, query.workspace_id.as_deref()).await?;
    let namespaces = memory::list_namespaces(&state.db, &workspace_id).await?;
    let notes = memory::list_notes(&state.db, &workspace_id, None, None, 10_000).await?;
    let mut acls = serde_json::Map::new();
    for namespace in &namespaces {
        acls.insert(
            namespace.id.clone(),
            serde_json::to_value(memory::list_acl(&state.db, &namespace.id).await?)?,
        );
    }
    Ok(Json(envelope(
        "structured_memory",
        Some(&workspace_id),
        json!({ "namespaces": namespaces, "notes": notes, "acls": acls }),
    )))
}

pub async fn import(
    State(state): State<Arc<AppState>>,
    Json(body): Json<BundleImportBody>,
) -> AppResult<Json<Value>> {
    let items = validate_envelope(&body.bundle, "structured_memory")?;
    validate_items(&items)?;
    let namespaces = expect_array(&items, "namespaces")?;
    let notes = expect_array(&items, "notes")?;
    if namespaces.len() + notes.len() > crate::api::bundles::MAX_ITEMS {
        return Err(AppError::BadRequest(
            "bundle de memória excede o limite de itens".into(),
        ));
    }
    for namespace in namespaces {
        expect_str(namespace, "name")?;
    }
    for note in notes {
        expect_str(note, "namespace")?;
        expect_str(note, "title")?;
        expect_str(note, "body")?;
    }
    if let Some(acls) = items.get("acls") {
        let map = acls
            .as_object()
            .ok_or_else(|| AppError::BadRequest("items.acls deve ser um objeto".into()))?;
        for entries in map.values() {
            for entry in entries
                .as_array()
                .ok_or_else(|| AppError::BadRequest("ACL deve ser uma lista".into()))?
            {
                expect_str(entry, "agent")?;
            }
        }
    }
    let _: Vec<MemoryNamespace> = serde_json::from_value(items["namespaces"].clone())
        .map_err(|error| AppError::BadRequest(format!("namespace inválido: {error}")))?;
    let _: Vec<MemoryNote> = serde_json::from_value(items["notes"].clone())
        .map_err(|error| AppError::BadRequest(format!("nota inválida: {error}")))?;
    let workspace_id = workspace(&state, body.workspace_id.as_deref()).await?;
    config_bundle::import_memory(&state.db, &workspace_id, &items, body.mode.into()).await?;
    Ok(Json(json!({
        "ok": true,
        "kind": "structured_memory",
        "imported": namespaces.len() + notes.len(),
    })))
}
