pub mod discovery;
pub mod error;
pub mod export;
pub mod graph;
pub mod metrics;
pub mod parse;
pub mod resolve;
pub mod types;

// Re-export primary workflow types at crate root.
pub use discovery::{CrateLayout, WorkspaceLayout};
pub use error::{Error, Result};
pub use resolve::ResolvedCrate;
pub use types::{DepKind, Dependency, ExtractionResult, ItemInfo, ItemKind, ModuleInfo, ModulePath};

use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Run the full Phase 1 pipeline for a workspace or single crate.
/// Discovers all workspace member crates, parses them, and resolves
/// both intra-crate and cross-crate dependencies.
pub fn analyze_crate(manifest_path: &Path) -> Result<ResolvedCrate> {
    let workspace = discovery::discover_workspace(manifest_path)?;

    // Merge all crate modules into a single flat map for parsing and resolution.
    let mut all_modules: HashMap<ModulePath, std::path::PathBuf> = HashMap::new();
    let mut all_extractions: HashMap<ModulePath, ExtractionResult> = HashMap::new();
    let crate_names: HashSet<String> = workspace.crates.keys().cloned().collect();

    for layout in workspace.crates.values() {
        for (mod_path, file_path) in &layout.modules {
            // Skip files that don't exist (e.g., build-generated modules).
            if !file_path.exists() {
                continue;
            }

            all_modules.insert(mod_path.clone(), file_path.clone());

            let source =
                std::fs::read_to_string(file_path).map_err(|e| Error::FileRead {
                    path: file_path.clone(),
                    source: e,
                })?;
            let result = parse::parse_file(&source, file_path, mod_path)?;
            all_extractions.insert(mod_path.clone(), result);
        }
    }

    resolve::resolve_with_crate_names(&all_modules, &all_extractions, &crate_names)
}
