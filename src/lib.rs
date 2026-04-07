pub mod discovery;
pub mod error;
pub mod parse;
pub mod resolve;
pub mod types;

// Re-export primary workflow types at crate root.
pub use discovery::CrateLayout;
pub use error::{Error, Result};
pub use resolve::ResolvedCrate;
pub use types::{DepKind, Dependency, ExtractionResult, ItemInfo, ItemKind, ModuleInfo, ModulePath};

use std::collections::HashMap;
use std::path::Path;

/// Run the full Phase 1 pipeline: discover modules, parse ASTs, resolve dependencies.
pub fn analyze_crate(manifest_path: &Path) -> Result<ResolvedCrate> {
    let layout = discovery::discover_crate(manifest_path)?;

    let extractions: HashMap<ModulePath, ExtractionResult> = layout
        .modules
        .iter()
        .map(|(mod_path, file_path)| {
            let source = std::fs::read_to_string(file_path).map_err(|e| Error::FileRead {
                path: file_path.clone(),
                source: e,
            })?;
            let result = parse::parse_file(&source, file_path, mod_path)?;
            Ok((mod_path.clone(), result))
        })
        .collect::<Result<_>>()?;

    resolve::resolve(&layout.modules, &extractions)
}
