//! Curated starter packs: catalog, install plans and workspace templates.

mod bundle;
mod install;
mod plan;
mod registry;
mod transfer;
mod types;
mod workspace;

use include_dir::{Dir, include_dir};

use bundle::{collect_dir, file_name, safe_relative, sha256};

#[cfg(test)]
use opendesk_storage::repos::{schedules, workspaces};
#[cfg(test)]
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(test)]
use crate::app_state::AppState;

#[cfg(test)]
use bundle::{catalog, load_manifest};
#[cfg(test)]
use plan::planned_for;

#[cfg(test)]
pub use bundle::validate_bundle;
pub use install::{install, install_item, preview};
pub use registry::{detail, items, list};
pub use transfer::{
    PackTransfer, export as export_pack, import as import_pack, validate as validate_pack,
};
pub use types::{
    InstallPlan, InstallResult, ItemInstallResult, PackDetail, PackItem, PackManifest,
    UninstallResult, WorkspaceTemplate,
};
pub use workspace::{
    TemplateResult, create_from_template, ensure_default_factory_workspace, install_base_pack,
    templates, uninstall,
};

pub(super) static BUNDLE: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../starter-packs");

/// Pack installed in every newly created workspace. It carries the skill and
/// commands that teach agents to use the `opendesk-control` MCP. MCP bridges
/// themselves are registered for all workspaces by `proposals::ensure_all`.
pub const BASE_PACK_ID: &str = "controle-opendesk";

#[cfg(test)]
#[path = "../starter_packs_tests.rs"]
mod tests;
