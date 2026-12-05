//! Path-addressed DAG executor for every recipe: flat flows and branch,
//! parallel, map, loop, switch and sub-recipe groups.
//!
//! Every executable node has a stable path (`plan`, `lote/b0/revisar`,
//! `arquivos/0001/analisar`). Durability is keyed by that path, so a restart
//! resumes at the first node that is not DONE/SKIPPED even when the earlier
//! part of the flow contained concurrent groups.

mod executor;
mod finalize;
mod flow;
mod groups;
mod hitl;
mod lifecycle;
mod map;
mod nodes;
mod parallel;
mod paths;
mod recipe_call;
mod steps;
mod types;

pub use executor::execute;
pub use lifecycle::{resume, start};

#[cfg(test)]
mod lifecycle_tests;

#[cfg(test)]
mod tests;
