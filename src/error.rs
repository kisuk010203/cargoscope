use std::path::PathBuf;

use crate::types::ModulePath;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cargo metadata failed: {0}")]
    CargoMetadata(#[from] cargo_metadata::Error),

    #[error("failed to read {path}: {source}")]
    FileRead {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("failed to parse {path}: {message}")]
    Parse { path: PathBuf, message: String },

    #[error("unresolved module: {0}")]
    UnresolvedModule(ModulePath),

    #[error("unresolved import in {module}: {path}")]
    UnresolvedImport { module: ModulePath, path: String },
}

pub type Result<T> = std::result::Result<T, Error>;
