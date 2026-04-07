use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::types::{ModDecl, ModulePath};

/// Complete module layout of a single crate after recursive discovery.
pub struct CrateLayout {
    pub name: String,
    pub root_module: ModulePath,
    pub modules: HashMap<ModulePath, PathBuf>,
    pub edition: String,
}

/// Result of discovering all crates in a workspace (or a single crate).
pub struct WorkspaceLayout {
    /// All crates discovered, keyed by package name.
    pub crates: HashMap<String, CrateLayout>,
    /// Workspace-internal dependency edges: (from_crate, to_crate).
    pub crate_deps: Vec<(String, String)>,
}

/// Discover all crates in a workspace (or single crate) and their inter-crate dependencies.
pub fn discover_workspace(manifest_path: &Path) -> Result<WorkspaceLayout> {
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path(manifest_path)
        .exec()?;

    let workspace_members: std::collections::HashSet<&cargo_metadata::PackageId> =
        metadata.workspace_members.iter().collect();

    let workspace_packages: Vec<&cargo_metadata::Package> = metadata
        .packages
        .iter()
        .filter(|p| workspace_members.contains(&p.id))
        .collect();

    // Build name->package mapping for resolving path deps
    let name_set: std::collections::HashSet<String> =
        workspace_packages.iter().map(|p| p.name.clone()).collect();

    let mut crates = HashMap::new();
    let mut crate_deps = Vec::new();

    for package in &workspace_packages {
        let layout = discover_package(package)?;
        crates.insert(package.name.clone(), layout);

        // Track workspace-internal dependencies
        for dep in &package.dependencies {
            if name_set.contains(&dep.name) {
                crate_deps.push((package.name.clone(), dep.name.clone()));
            }
        }
    }

    Ok(WorkspaceLayout { crates, crate_deps })
}

/// Entry point: discover all modules in a crate.
/// `manifest_path` must point to a `Cargo.toml` file.
pub fn discover_crate(manifest_path: &Path) -> Result<CrateLayout> {
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path(manifest_path)
        .exec()?;

    let package = metadata
        .root_package()
        .ok_or_else(|| {
            Error::UnresolvedModule(ModulePath::root())
        })?;

    let layout = discover_package(package)?;
    Ok(layout)
}

/// Discover modules for a single package (used both by `discover_crate` and `discover_workspace`).
fn discover_package(package: &cargo_metadata::Package) -> Result<CrateLayout> {
    let name = package.name.clone();
    let edition = format!("{}", package.edition);

    let src_dir = package
        .manifest_path
        .parent()
        .map(|p| p.join("src"))
        .ok_or_else(|| Error::UnresolvedModule(ModulePath::root()))?;

    let root_file: PathBuf = {
        let lib_rs = src_dir.join("lib.rs");
        let main_rs = src_dir.join("main.rs");
        if lib_rs.exists() {
            lib_rs.into()
        } else {
            main_rs.into()
        }
    };

    let root_module = ModulePath::crate_root(&name);
    let mut modules: HashMap<ModulePath, PathBuf> = HashMap::new();

    modules.insert(root_module.clone(), root_file.clone());
    visit_file(&root_file, &root_module, &mut modules)?;

    Ok(CrateLayout {
        name,
        root_module,
        modules,
        edition,
    })
}

/// Parse `file_path`, extract `mod` declarations, resolve each to a file path,
/// insert into `modules`, and recurse.
fn visit_file(
    file_path: &Path,
    module_path: &ModulePath,
    modules: &mut HashMap<ModulePath, PathBuf>,
) -> Result<()> {
    // Skip files that don't exist (e.g., build-generated modules).
    if !file_path.exists() {
        eprintln!("warning: skipping missing file: {}", file_path.display());
        return Ok(());
    }

    let src = std::fs::read_to_string(file_path).map_err(|e| Error::FileRead {
        path: file_path.to_owned(),
        source: e,
    })?;

    let syntax = syn::parse_file(&src).map_err(|e| Error::Parse {
        path: file_path.to_owned(),
        message: e.to_string(),
    })?;

    let parent_dir = file_path
        .parent()
        .unwrap_or_else(|| Path::new("."));

    for decl in extract_mod_decls(&syntax) {
        if decl.is_inline {
            // Inline modules don't have a backing file; record them with the
            // same file as the parent so callers know where they live.
            let child_path = module_path.child(&decl.name);
            modules
                .entry(child_path)
                .or_insert_with(|| file_path.to_owned());
            // No recursion: inline body was already in this file.
            continue;
        }

        let child_path = module_path.child(&decl.name);

        // Resolve the backing file:
        //   1. `#[path = "..."]` wins.
        //   2. Otherwise try `<name>.rs` then `<name>/mod.rs`.
        let resolved = resolve_mod_file(parent_dir, &decl)?;

        if modules.contains_key(&child_path) {
            continue; // Already visited (cycle guard).
        }

        modules.insert(child_path.clone(), resolved.clone());
        visit_file(&resolved, &child_path, modules)?;
    }

    Ok(())
}

/// Given a `ModDecl` with `is_inline == false`, find the file on disk.
fn resolve_mod_file(parent_dir: &Path, decl: &ModDecl) -> Result<PathBuf> {
    if let Some(ref explicit) = decl.path_attr {
        let candidate = parent_dir.join(explicit);
        return Ok(candidate);
    }

    // Standard resolution: <name>.rs  or  <name>/mod.rs
    let flat = parent_dir.join(format!("{}.rs", decl.name));
    if flat.exists() {
        return Ok(flat);
    }

    let nested = parent_dir.join(&decl.name).join("mod.rs");
    if nested.exists() {
        return Ok(nested);
    }

    // Neither exists — return the flat path anyway so the caller records the
    // intent; a missing-file error would surface later during parsing.
    Ok(flat)
}

/// Extract all `mod` declarations from a parsed `syn::File`.
fn extract_mod_decls(file: &syn::File) -> Vec<ModDecl> {
    file.items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(m) => Some(build_mod_decl(m)),
            _ => None,
        })
        .collect()
}

/// Build a `ModDecl` from a `syn::ItemMod`.
fn build_mod_decl(item: &syn::ItemMod) -> ModDecl {
    let name = item.ident.to_string();
    let is_inline = item.content.is_some();
    let path_attr = extract_path_attr(&item.attrs);
    ModDecl {
        name,
        is_inline,
        path_attr,
    }
}

/// Return the value of `#[path = "..."]` if present.
fn extract_path_attr(attrs: &[syn::Attribute]) -> Option<String> {
    attrs.iter().find_map(|attr| {
        // Match `#[path = "..."]`
        if !attr.path().is_ident("path") {
            return None;
        }
        match &attr.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) => Some(s.value()),
                _ => None,
            },
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use tempfile::TempDir;

    // ---------------------------------------------------------------------------
    // Helpers
    // ---------------------------------------------------------------------------

    fn write_file(dir: &Path, name: &str, contents: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(contents.as_bytes()).unwrap();
        path
    }

    // ---------------------------------------------------------------------------
    // extract_mod_decls
    // ---------------------------------------------------------------------------

    #[test]
    fn test_extract_mod_decls_empty() {
        let src = "fn main() {}";
        let file = syn::parse_file(src).unwrap();
        let decls = extract_mod_decls(&file);
        assert!(decls.is_empty());
    }

    #[test]
    fn test_extract_mod_decls_non_inline() {
        let src = "mod foo;";
        let file = syn::parse_file(src).unwrap();
        let decls = extract_mod_decls(&file);
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "foo");
        assert!(!decls[0].is_inline);
        assert!(decls[0].path_attr.is_none());
    }

    #[test]
    fn test_extract_mod_decls_inline() {
        let src = "mod bar { pub fn baz() {} }";
        let file = syn::parse_file(src).unwrap();
        let decls = extract_mod_decls(&file);
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "bar");
        assert!(decls[0].is_inline);
    }

    #[test]
    fn test_extract_mod_decls_path_attr() {
        let src = r#"#[path = "custom/path.rs"] mod qux;"#;
        let file = syn::parse_file(src).unwrap();
        let decls = extract_mod_decls(&file);
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].name, "qux");
        assert!(!decls[0].is_inline);
        assert_eq!(decls[0].path_attr.as_deref(), Some("custom/path.rs"));
    }

    #[test]
    fn test_extract_mod_decls_multiple() {
        let src = "mod a;\nmod b;\nmod c { fn x() {} }";
        let file = syn::parse_file(src).unwrap();
        let decls = extract_mod_decls(&file);
        assert_eq!(decls.len(), 3);
        let names: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, &["a", "b", "c"]);
        assert!(!decls[0].is_inline);
        assert!(!decls[1].is_inline);
        assert!(decls[2].is_inline);
    }

    // ---------------------------------------------------------------------------
    // resolve_mod_file
    // ---------------------------------------------------------------------------

    #[test]
    fn test_resolve_mod_file_flat() {
        let tmp = TempDir::new().unwrap();
        let foo_rs = write_file(tmp.path(), "foo.rs", "");
        let decl = ModDecl {
            name: "foo".to_owned(),
            is_inline: false,
            path_attr: None,
        };
        let resolved = resolve_mod_file(tmp.path(), &decl).unwrap();
        assert_eq!(resolved, foo_rs);
    }

    #[test]
    fn test_resolve_mod_file_nested_mod_rs() {
        let tmp = TempDir::new().unwrap();
        // Create <name>/mod.rs but NOT <name>.rs — should resolve to nested.
        let mod_rs = write_file(tmp.path(), "bar/mod.rs", "");
        let decl = ModDecl {
            name: "bar".to_owned(),
            is_inline: false,
            path_attr: None,
        };
        let resolved = resolve_mod_file(tmp.path(), &decl).unwrap();
        assert_eq!(resolved, mod_rs);
    }

    #[test]
    fn test_resolve_mod_file_path_attr_wins() {
        let tmp = TempDir::new().unwrap();
        // Even if the default candidates don't exist, path_attr is used verbatim.
        let decl = ModDecl {
            name: "whatever".to_owned(),
            is_inline: false,
            path_attr: Some("special/impl.rs".to_owned()),
        };
        let resolved = resolve_mod_file(tmp.path(), &decl).unwrap();
        assert_eq!(resolved, tmp.path().join("special/impl.rs"));
    }

    // ---------------------------------------------------------------------------
    // visit_file / full module map
    // ---------------------------------------------------------------------------

    #[test]
    fn test_visit_file_single_file_no_mods() {
        let tmp = TempDir::new().unwrap();
        let lib_rs = write_file(tmp.path(), "lib.rs", "pub fn hello() {}");

        let root = ModulePath::root();
        let mut modules = HashMap::new();
        modules.insert(root.clone(), lib_rs.clone());

        visit_file(&lib_rs, &root, &mut modules).unwrap();

        // Only the root should be present.
        assert_eq!(modules.len(), 1);
    }

    #[test]
    fn test_visit_file_with_child_module() {
        let tmp = TempDir::new().unwrap();
        write_file(tmp.path(), "utils.rs", "pub fn helper() {}");
        let lib_rs = write_file(tmp.path(), "lib.rs", "mod utils;");

        let root = ModulePath::root();
        let mut modules = HashMap::new();
        modules.insert(root.clone(), lib_rs.clone());

        visit_file(&lib_rs, &root, &mut modules).unwrap();

        assert_eq!(modules.len(), 2);
        let utils_path = root.child("utils");
        assert!(modules.contains_key(&utils_path));
        assert_eq!(modules[&utils_path], tmp.path().join("utils.rs"));
    }

    #[test]
    fn test_visit_file_inline_module_recorded() {
        let tmp = TempDir::new().unwrap();
        let lib_rs = write_file(tmp.path(), "lib.rs", "mod inner { pub fn f() {} }");

        let root = ModulePath::root();
        let mut modules = HashMap::new();
        modules.insert(root.clone(), lib_rs.clone());

        visit_file(&lib_rs, &root, &mut modules).unwrap();

        // Inline module is recorded with the parent's file path.
        let inner_path = root.child("inner");
        assert!(modules.contains_key(&inner_path));
        assert_eq!(modules[&inner_path], lib_rs);
    }

    #[test]
    fn test_visit_file_recursive_modules() {
        let tmp = TempDir::new().unwrap();
        // lib.rs -> mod a -> mod b
        write_file(tmp.path(), "a/b.rs", "pub struct Leaf;");
        write_file(tmp.path(), "a/mod.rs", "mod b;");
        let lib_rs = write_file(tmp.path(), "lib.rs", "mod a;");

        let root = ModulePath::root();
        let mut modules = HashMap::new();
        modules.insert(root.clone(), lib_rs.clone());

        visit_file(&lib_rs, &root, &mut modules).unwrap();

        assert_eq!(modules.len(), 3); // crate, crate::a, crate::a::b
        let a = root.child("a");
        let b = a.child("b");
        assert!(modules.contains_key(&a));
        assert!(modules.contains_key(&b));
    }
}
