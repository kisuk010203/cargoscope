use std::fmt;
use std::path::PathBuf;

/// Absolute module path, e.g. `["crate", "graph", "builder"]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModulePath(pub Vec<String>);

impl ModulePath {
    pub fn root() -> Self {
        Self(vec!["crate".to_owned()])
    }

    /// Create a root module path for a named crate (used in workspace analysis).
    pub fn crate_root(name: impl Into<String>) -> Self {
        Self(vec![name.into()])
    }

    pub fn child(&self, name: impl Into<String>) -> Self {
        let mut segments = self.0.clone();
        segments.push(name.into());
        Self(segments)
    }

    pub fn parent(&self) -> Option<Self> {
        (self.0.len() > 1).then(|| Self(self.0[..self.0.len() - 1].to_vec()))
    }

    pub fn name(&self) -> &str {
        self.0.last().map_or("crate", |s| s.as_str())
    }

    pub fn segments(&self) -> &[String] {
        &self.0
    }

    pub fn depth(&self) -> usize {
        self.0.len()
    }
}

impl fmt::Display for ModulePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.join("::"))
    }
}

impl From<Vec<String>> for ModulePath {
    fn from(segments: Vec<String>) -> Self {
        Self(segments)
    }
}

impl<const N: usize> From<[&str; N]> for ModulePath {
    fn from(segments: [&str; N]) -> Self {
        Self(segments.iter().map(|s| (*s).to_owned()).collect())
    }
}

/// What kind of dependency edge exists between two modules/items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DepKind {
    /// `use` import
    Use,
    /// Struct/enum field references a foreign type
    FieldRef,
    /// Function param/return type references a foreign type
    ParamRef,
    /// Function call expression
    Calls,
    /// `impl Trait for Type`
    Implements,
}

impl fmt::Display for DepKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Use => write!(f, "use"),
            Self::FieldRef => write!(f, "field_ref"),
            Self::ParamRef => write!(f, "param_ref"),
            Self::Calls => write!(f, "calls"),
            Self::Implements => write!(f, "implements"),
        }
    }
}

/// A single dependency edge extracted from source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Dependency {
    pub from: ModulePath,
    pub to: ModulePath,
    pub kind: DepKind,
    pub item_name: Option<String>,
}

/// Classification of a Rust item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Struct,
    Enum,
    Trait,
    Function,
    Const,
    TypeAlias,
    Macro,
}

/// Visibility level of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Visibility {
    Public,
    PubCrate,
    PubSuper,
    Restricted,
    #[default]
    Private,
}

/// An item defined within a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemInfo {
    pub name: String,
    pub kind: ItemKind,
    pub visibility: Visibility,
    pub defined_in: ModulePath,
}

/// Everything we know about a single module after discovery + parsing.
#[derive(Debug, Clone)]
pub struct ModuleInfo {
    pub path: ModulePath,
    pub file_path: PathBuf,
    pub items: Vec<ItemInfo>,
    pub submodules: Vec<ModulePath>,
    pub dependencies: Vec<Dependency>,
    /// Pairs of item names within this module that reference each other.
    /// Used to compute LCOM4 (cohesion via connected components).
    pub item_connections: Vec<(String, String)>,
}

/// A `use` import as extracted from AST, before resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseImport {
    pub segments: Vec<String>,
    pub alias: Option<String>,
    pub glob: bool,
    pub source_module: ModulePath,
}

/// A `mod` declaration found in source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModDecl {
    pub name: String,
    pub is_inline: bool,
    pub path_attr: Option<String>,
}

/// An `impl` block (trait impl or inherent impl).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplBlock {
    pub self_type: String,
    pub trait_path: Option<Vec<String>>,
    pub methods: Vec<String>,
}

/// A function/method call expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallExpr {
    pub callee: Vec<String>,
    pub in_function: String,
}

/// Aggregated output of all visitors for a single file.
#[derive(Debug, Default)]
pub struct ExtractionResult {
    pub mod_decls: Vec<ModDecl>,
    pub use_imports: Vec<UseImport>,
    pub items: Vec<ItemInfo>,
    pub impl_blocks: Vec<ImplBlock>,
    pub call_exprs: Vec<CallExpr>,
}
