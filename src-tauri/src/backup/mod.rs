//! Full workspace backup and restore. Archives include workspace files and
//! native OpenCode configuration, with a manifest, SHA-256 and safe extraction.

mod create;
mod extract;
mod import;
mod manifest;
mod restore;
mod secrets;
mod state;

pub use create::{BackupOptions, create, create_with_options};
pub use import::import_archive;
pub use manifest::MAX_IMPORT_BYTES;
pub use manifest::{BackupIncludes, WorkspaceBackup, delete, get, list};
pub use restore::{RestoreInput, RestoreMode, RestoreReport, restore, restore_as_new};

#[cfg(test)]
mod tests;
